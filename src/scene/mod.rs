//! The static scene and the camera ([scenery](../../docs/features/scenery.md)).
//! `Scene::build` turns `Params::layout` into line segments, occluders, the
//! lake's SDF and the camera's bounds.

pub mod camera;
pub mod lake;
pub mod level;
pub mod shore;
pub mod target;
pub mod trees;

use glam::{IVec2, Vec2, Vec3};

use crate::gpu::lines::{OccluderMesh, Segment};
use crate::params::Layout;
use crate::sim::ice::Features;
use camera::Aabb;
use lake::{Lake, Sdf};

/// The scenery's own seed, apart from the wind's per-run seed, so the
/// composition is the same every launch (decisions: Q16).
const SEED: u64 = 0x1ce_1a4e;

/// A small deterministic random generator (SplitMix64).
pub struct Rng(u64);

impl Rng {
    /// A separate stream per `purpose`, so adding draws to one part of the
    /// scene doesn't reshuffle the others.
    pub fn new(purpose: u64) -> Self {
        Self(SEED ^ purpose.wrapping_mul(0xa076_1d64_78bd_642f))
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in `[0, 1)`.
    pub fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
}

/// Smooth value noise in `[0, 1]` over the plane.
pub fn noise(p: Vec2) -> f32 {
    let lattice = |x: i32, y: i32| {
        let key = (u64::from(x as u32) << 32) | u64::from(y as u32);
        Rng::new(key).unit()
    };
    let cell = p.floor();
    let f = p - cell;
    let w = f * f * (Vec2::splat(3.0) - 2.0 * f);
    let (x, y) = (cell.x as i32, cell.y as i32);
    let a = lattice(x, y) + (lattice(x + 1, y) - lattice(x, y)) * w.x;
    let b = lattice(x, y + 1) + (lattice(x + 1, y + 1) - lattice(x, y + 1)) * w.x;
    a + (b - a) * w.y
}

pub fn smoothstep(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Keep a layout edited by hand from panicking or running out of memory.
fn sanitized(layout: &Layout) -> Layout {
    let mut l = *layout;
    l.lake_width = l.lake_width.clamp(10.0, 400.0);
    l.lake_length = l.lake_length.clamp(20.0, 600.0);
    l.shore_noise = l.shore_noise.clamp(0.0, 0.3);
    l.side_margin = l.side_margin.clamp(2.0, 100.0);
    l.near_margin = l.near_margin.clamp(2.0, 100.0);
    l.far_margin = l.far_margin.clamp(10.0, 200.0);
    l.ice_cell = l.ice_cell.clamp(0.5, 20.0);
    l.snow_cell = l.snow_cell.clamp(1.0, 20.0);
    l.ice_step = l.ice_step.clamp(0.25, 20.0);
    l.ridge_count = l.ridge_count.min(32);
    l.tree_count = l.tree_count.min(2000);
    l.tree_height = l.tree_height.clamp(1.0, 40.0);
    l
}

/// Spacing of the ground map's texels, in metres.
const GROUND_TEXEL: f32 = 1.0;
/// How far past its lowest branches a tree still counts as forest, in metres.
const CANOPY_SPREAD: f32 = 1.5;

/// The ground as the wind sees it: the surface height (the same triangles as
/// the occluder), the signed distance to the shoreline and the forest, on a
/// grid whose outer texels sit on the edges of the ground rectangle.
pub struct GroundMap {
    /// The rectangle's corner and size, as (x, z).
    pub origin: Vec2,
    pub size: Vec2,
    pub width: u32,
    pub depth: u32,
    /// Rows along +Z, each running along +X:
    /// `[height, shore distance, treetop height, wooded 0–1]`.
    pub texels: Vec<[f32; 4]>,
}

impl GroundMap {
    fn new(ground: &shore::Ground, lake: &Lake, trees: &[trees::Tree]) -> Self {
        let (origin, size) = (ground.min(), ground.max() - ground.min());
        let width = (size.x / GROUND_TEXEL).ceil() as u32 + 1;
        let depth = (size.y / GROUND_TEXEL).ceil() as u32 + 1;
        let step = size / Vec2::new((width - 1) as f32, (depth - 1) as f32);
        let texels = (0..depth)
            .flat_map(|j| (0..width).map(move |i| origin + Vec2::new(i as f32, j as f32) * step))
            .map(|p| [ground.height(p), lake.sdf.sample(p), 0.0, 0.0])
            .collect::<Vec<_>>();
        let mut texels = texels;
        let last = IVec2::new(width as i32 - 1, depth as i32 - 1);
        for tree in trees {
            let foot = Vec2::new(tree.base.x, tree.base.z);
            let reach = tree.radius + CANOPY_SPREAD;
            let lo = ((foot - reach - origin) / step).floor().as_ivec2().max(IVec2::ZERO);
            let hi = ((foot + reach - origin) / step).ceil().as_ivec2().min(last);
            for j in lo.y..=hi.y {
                for i in lo.x..=hi.x {
                    let p = origin + Vec2::new(i as f32, j as f32) * step;
                    let cover = 1.0 - smoothstep(tree.radius * 0.7, reach, p.distance(foot));
                    if cover > 0.0 {
                        let texel = &mut texels[(j as u32 * width + i as u32) as usize];
                        texel[2] = texel[2].max(tree.height);
                        // Neighbouring crowns add up to a closed canopy.
                        texel[3] = 1.0 - (1.0 - texel[3]) * (1.0 - cover);
                    }
                }
            }
        }
        Self {
            origin,
            size,
            width,
            depth,
            texels,
        }
    }

    /// The surface height at (x, z), bilinear and clamped to the rectangle's
    /// edges, like `ground_at` in `common.wgsl`: past the border the ground
    /// carries on at the height of its edge.
    pub fn height(&self, p: Vec2) -> f32 {
        let last = Vec2::new((self.width - 1) as f32, (self.depth - 1) as f32);
        let q = ((p - self.origin) / self.size * last).clamp(Vec2::ZERO, last);
        let (i, j) = (q.x as u32, q.y as u32);
        let (i1, j1) = ((i + 1).min(self.width - 1), (j + 1).min(self.depth - 1));
        let f = q - Vec2::new(i as f32, j as f32);
        let h = |i: u32, j: u32| self.texels[(j * self.width + i) as usize][0];
        let near = h(i, j) + (h(i1, j) - h(i, j)) * f.x;
        let far = h(i, j1) + (h(i1, j1) - h(i, j1)) * f.x;
        near + (far - near) * f.y
    }

    pub fn top(&self) -> f32 {
        self.texels.iter().map(|t| t[0]).fold(0.0, f32::max)
    }
}

pub struct Scene {
    pub segments: Vec<Segment>,
    pub occluders: OccluderMesh,
    /// The trees' own, which sway and shake, in the order of `trees`.
    pub tree_occluders: OccluderMesh,
    /// The surface of the snow and ice: an occluder that moves with the ice.
    pub surface: OccluderMesh,
    /// Where the tripod's three feet rest, in world space.
    pub feet: [Vec3; 3],
    /// The tripod and level, drawn every frame as the ice moves them.
    pub level: level::Level,
    pub staff: target::Staff,
    pub trees: Vec<trees::Tree>,
    pub sdf: Sdf,
    pub ground: GroundMap,
    pub bounds: Aabb,
}

impl Scene {
    pub fn build(layout: &Layout) -> Self {
        let layout = sanitized(layout);
        let lake = Lake::new(&layout);
        let ground = shore::Ground::new(&layout, &lake);
        let staff = target::Staff::new(&layout, &lake, &ground);
        let level = level::Level::new(&layout, &lake, staff.vane_centre);
        let trees = trees::plant(&layout, &lake, &ground, &staff, &level);

        let mut segments = Vec::new();
        let mut occluders = OccluderMesh::default();
        lake.draw(&layout, |p| ground.height(p), &mut segments);
        let mut surface = OccluderMesh::default();
        ground.draw(&lake, &mut segments, &mut surface);
        let feet = level.feet.map(|f| level.transform.transform_point3(f));
        let stand = level.transform.transform_point3(Vec3::ZERO);
        let features = Features::generate(&layout, &lake.sdf, Vec2::new(stand.x, stand.z));
        features.draw_ridges(&mut segments);
        let mut tree_occluders = OccluderMesh::default();
        for (i, tree) in trees.iter().enumerate() {
            tree.draw(i, &mut segments, &mut tree_occluders);
        }
        staff.draw(&mut segments, &mut occluders);

        let top = occluders
            .vertices
            .iter()
            .chain(&tree_occluders.vertices)
            .chain(&surface.vertices)
            .map(|v| v[1])
            .fold(staff.top().y, f32::max);
        let (min, max) = (ground.min(), ground.max());
        let bounds = Aabb::new(Vec3::new(min.x, 0.0, min.y), Vec3::new(max.x, top, max.y));

        let ground = GroundMap::new(&ground, &lake, &trees);

        Self {
            segments,
            occluders,
            tree_occluders,
            surface,
            feet,
            level,
            staff,
            trees,
            ground,
            sdf: lake.sdf,
            bounds,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scene_is_the_same_every_time() {
        let a = Scene::build(&Layout::default());
        let b = Scene::build(&Layout::default());
        assert_eq!(a.occluders.vertices, b.occluders.vertices);
        assert_eq!(a.segments.len(), b.segments.len());
        assert!(a.segments.iter().zip(&b.segments).all(|(x, y)| x.a == y.a && x.b == y.b));
    }

    /// Rays from the lens a few degrees above and below the vane must all be
    /// stopped by the ground, even between the trees.
    #[test]
    fn the_slope_backstops_the_beam() {
        let layout = Layout::default();
        let lake = Lake::new(&layout);
        let ground = shore::Ground::new(&layout, &lake);
        let staff = target::Staff::new(&layout, &lake, &ground);
        let level = level::Level::new(&layout, &lake, staff.vane_centre);
        let lens = level.lens();
        let aim = staff.vane_centre - lens;
        let pitch = aim.y.atan2(aim.z.abs());
        for tenth in -50..=50 {
            let angle = pitch + (tenth as f32 / 10.0).to_radians();
            let dir = Vec3::new(0.0, angle.sin(), -angle.cos());
            let hit = (0..4000)
                .map(|i| lens + dir * (i as f32 * 0.1))
                .take_while(|p| p.z >= ground.min().y)
                .any(|p| p.y <= ground.height(Vec2::new(p.x, p.z)));
            assert!(hit, "{} tenths of a degree from the vane clears the slope", tenth);
        }
    }
}
