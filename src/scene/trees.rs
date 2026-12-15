//! Procedural conifers on the far shore and up the slope
//! ([scenery](../../docs/features/scenery.md#trees-and-target)).

use std::f32::consts::TAU;

use glam::{Vec2, Vec3};

use super::Rng;
use super::camera::view_direction;
use super::lake::Lake;
use super::level::Level;
use super::shore::Ground;
use super::target::Staff;
use crate::gpu::lines::{Material, OccluderMesh, Segment, TREE_SHIFT};
use crate::params::Layout;

/// Spacing of the jittered grid the trees are drawn from.
const SPOT_SPACING: f32 = 2.4;
/// Trees keep this far back from the water.
const SHORE_CLEARANCE: f32 = 2.0;
/// Free room around the sightline to the staff and around the beam's path.
const CLEARANCE: f32 = 1.5;
pub const WHORLS: usize = 6;
const BRANCHES: usize = 7;
/// Occluder vertices in each tree; `TREE_VERTICES` in `shaders/sway.wgsl`.
pub const TREE_VERTICES: usize = WHORLS * (1 + 2 * BRANCHES);

#[derive(Clone, Copy, Debug)]
pub struct Tree {
    /// The foot of the trunk.
    pub base: Vec3,
    pub height: f32,
    /// Reach of the lowest branches.
    pub radius: f32,
    /// Offset of the tip from straight above the foot.
    pub lean: Vec2,
    /// Turns the whorls, so no two trees show the same pattern.
    pub turn: f32,
}

impl Tree {
    pub fn trunk(&self, t: f32) -> Vec3 {
        self.base + Vec3::new(self.lean.x * t, self.height * t, self.lean.y * t)
    }

    /// Whorl `k`, from the bottom: the cone's apex, the centre of its rim, and
    /// the rim's radius. Canopies reach low (decisions: Q24).
    pub fn whorl(&self, k: usize) -> (Vec3, Vec3, f32) {
        let t = k as f32 / WHORLS as f32;
        (self.trunk(0.32 + 0.68 * t), self.trunk(0.08 + 0.74 * t), self.radius * (1.0 - 0.82 * t))
    }

    /// Trunk and whorls. Each whorl is a shallow cone: its branches lie on the
    /// surface, so the near ones show and the far ones are hidden.
    ///
    /// The segments carry `index`, and the occluder vertices go in the order
    /// of the trees, so the shaders know which tree to move.
    pub fn draw(&self, index: usize, out: &mut Vec<Segment>, occluders: &mut OccluderMesh) {
        let first = out.len();
        out.push(Segment::new(self.base, self.trunk(1.0), Material::Tree));
        for k in 0..WHORLS {
            let (apex, rim, reach) = self.whorl(k);
            let turn = self.turn + k as f32 * 2.4;
            let tip = |i: f32, r: f32, drop: f32| {
                let a = turn + i / BRANCHES as f32 * TAU;
                rim + Vec3::new(a.cos() * reach * r, drop, a.sin() * reach * r)
            };
            let base = occluders.vertices.len() as u32;
            occluders.vertices.push(apex.into());
            for i in 0..BRANCHES {
                let end = tip(i as f32, 1.0, 0.0);
                out.push(Segment::new(apex, end, Material::Tree));
                // A ragged skirt between neighbouring branches.
                let notch = tip(i as f32 + 0.5, 0.7, 0.12 * reach);
                out.push(Segment::new(end, notch, Material::Tree));
                out.push(Segment::new(notch, tip(i as f32 + 1.0, 1.0, 0.0), Material::Tree));
                occluders.vertices.push(end.into());
                occluders.vertices.push(notch.into());
            }
            let n = 2 * BRANCHES as u32;
            for i in 0..n {
                occluders.indices.extend([base, base + 1 + i, base + 1 + (i + 1) % n]);
            }
        }
        for segment in &mut out[first..] {
            segment.flags |= (index as u32 + 1) << TREE_SHIFT;
        }
    }
}

/// A point as the camera sees it: right and up on screen, and depth away from it.
fn on_screen(p: Vec3) -> (Vec2, f32) {
    let forward = view_direction();
    let right = forward.cross(Vec3::Y).normalize();
    let up = right.cross(forward);
    (Vec2::new(p.dot(right), p.dot(up)), p.dot(forward))
}

/// Whether the tree would stand between the camera and the staff.
fn hides_staff(tree: &Tree, staff: &Staff) -> bool {
    let half_width = staff.vane_radius.max(staff.width);
    let (foot, _) = on_screen(staff.base);
    let (top, _) = on_screen(staff.top());
    let (tree_foot, tree_depth) = on_screen(tree.base);
    let (tree_top, _) = on_screen(tree.trunk(1.0));
    let (_, staff_depth) = on_screen(staff.vane_centre);
    tree_depth < staff_depth
        && (tree_foot.x - foot.x).abs() < tree.radius + half_width + CLEARANCE
        // The lowest branches hang below the foot on screen.
        && tree_foot.y - tree.radius < top.y + CLEARANCE
        && tree_top.y > foot.y - CLEARANCE
}

/// Whether the tree reaches into the straight line from the lens to the vane.
fn blocks_beam(tree: &Tree, lens: Vec3, vane: Vec3) -> bool {
    let (a, b) = (Vec2::new(lens.x, lens.z), Vec2::new(vane.x, vane.z));
    let p = Vec2::new(tree.base.x, tree.base.z);
    let t = ((p - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
    p.distance(a.lerp(b, t)) < tree.radius + CLEARANCE
}

pub fn plant(layout: &Layout, lake: &Lake, ground: &Ground, staff: &Staff, level: &Level) -> Vec<Tree> {
    let mut rng = Rng::new(2);
    let (min, max) = (ground.min(), ground.max());
    // Only the far side of the lake is wooded.
    let front = (lake.far_shore_z * 0.7).min(max.y);
    let mut spots = Vec::new();
    let mut z = min.y + 1.0;
    while z < front {
        let mut x = min.x + 1.0;
        while x < max.x - 1.0 {
            let p = Vec2::new(x, z) + Vec2::new(rng.range(-0.9, 0.9), rng.range(-0.9, 0.9));
            let height = layout.tree_height * rng.range(0.65, 1.3);
            let tree = Tree {
                base: Vec3::new(p.x, ground.height(p), p.y),
                height,
                radius: height * rng.range(0.2, 0.27),
                lean: Vec2::new(rng.range(-0.03, 0.03), rng.range(-0.03, 0.03)) * height,
                turn: rng.range(0.0, TAU),
            };
            if lake.sdf.sample(p) > SHORE_CLEARANCE
                && !hides_staff(&tree, staff)
                && !blocks_beam(&tree, level.lens(), staff.vane_centre)
                // Room for the staff itself.
                && p.distance(Vec2::new(staff.base.x, staff.base.z)) > tree.radius + CLEARANCE
            {
                spots.push(tree);
            }
            x += SPOT_SPACING;
        }
        z += SPOT_SPACING;
    }
    // A random selection, evenly spread over the wood.
    for i in (1..spots.len()).rev() {
        spots.swap(i, (rng.next_u64() % (i as u64 + 1)) as usize);
    }
    spots.truncate(layout.tree_count as usize);
    spots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shaders_can_tell_the_trees_apart() {
        let scene = crate::scene::Scene::build(&Layout::default());
        assert_eq!(scene.tree_occluders.vertices.len(), scene.trees.len() * TREE_VERTICES);
        assert!(include_str!("../../shaders/sway.wgsl").contains(&format!("TREE_VERTICES: u32 = {TREE_VERTICES}u;")));
        let mut counts = vec![0; scene.trees.len()];
        for s in &scene.segments {
            if let Some(tree) = (s.flags >> TREE_SHIFT).checked_sub(1) {
                counts[tree as usize] += 1;
            }
        }
        assert!(counts.iter().all(|&n| n == 1 + WHORLS * 3 * BRANCHES), "{counts:?}");
    }

    #[test]
    fn placement_is_deterministic_and_clear_of_the_beam() {
        let layout = Layout::default();
        let lake = Lake::new(&layout);
        let ground = Ground::new(&layout, &lake);
        let staff = Staff::new(&layout, &lake, &ground);
        let level = Level::new(&layout, &lake, staff.vane_centre);
        let trees = plant(&layout, &lake, &ground, &staff, &level);
        let again = plant(&layout, &lake, &ground, &staff, &level);
        assert_eq!(trees.len(), layout.tree_count as usize);
        assert!(trees.iter().zip(&again).all(|(a, b)| a.base == b.base && a.height == b.height));
        for tree in &trees {
            assert!(!blocks_beam(tree, level.lens(), staff.vane_centre), "{tree:?}");
            assert!(!hides_staff(tree, &staff), "{tree:?}");
            assert!(lake.sdf.sample(Vec2::new(tree.base.x, tree.base.z)) > 0.0, "{tree:?} is on the lake");
        }
    }
}
