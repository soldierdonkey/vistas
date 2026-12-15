//! The frozen lake ([scenery](../../docs/features/scenery.md)): a noisy
//! elliptical outline, baked into a signed distance field, the ice grid and
//! the shoreline contour.

use std::f32::consts::TAU;

use glam::{Vec2, Vec3};

use super::Rng;
use crate::gpu::lines::{self, Material, Segment};
use crate::params::Layout;

const OUTLINE_POINTS: usize = 192;
/// Spacing of the SDF's texels, which is also the contour's resolution.
const SDF_TEXEL: f32 = 0.75;
/// How far the SDF reaches past the outline's bounding box.
const SDF_PADDING: f32 = 6.0;

/// Signed distance to the shoreline in metres, negative on the lake, sampled
/// at texel centres over a rectangle of the XZ plane.
#[derive(Clone)]
pub struct Sdf {
    /// The rectangle's corner and size, as (x, z).
    pub origin: Vec2,
    pub size: Vec2,
    pub width: u32,
    pub height: u32,
    /// Rows along +Z, each running along +X.
    pub values: Vec<f32>,
}

impl Sdf {
    fn texel(&self, x: u32, y: u32) -> f32 {
        self.values[(y * self.width + x) as usize]
    }

    fn texel_centre(&self, x: u32, y: u32) -> Vec2 {
        let dims = Vec2::new(self.width as f32, self.height as f32);
        self.origin + (Vec2::new(x as f32, y as f32) + 0.5) / dims * self.size
    }

    /// Bilinear, clamped to the edges; the same as `lake_sample` in `lines.wgsl`.
    pub fn sample(&self, p: Vec2) -> f32 {
        let dims = Vec2::new(self.width as f32, self.height as f32);
        let q = ((p - self.origin) / self.size * dims - 0.5).clamp(Vec2::ZERO, dims - 1.0);
        let (x, y) = (q.x as u32, q.y as u32);
        let (x1, y1) = ((x + 1).min(self.width - 1), (y + 1).min(self.height - 1));
        let f = q - Vec2::new(x as f32, y as f32);
        let a = self.texel(x, y) + (self.texel(x1, y) - self.texel(x, y)) * f.x;
        let b = self.texel(x, y1) + (self.texel(x1, y1) - self.texel(x, y1)) * f.x;
        a + (b - a) * f.y
    }
}

pub struct Lake {
    pub sdf: Sdf,
    /// The shoreline's z at x = 0: toward the camera (+Z) and across the lake (−Z).
    pub near_shore_z: f32,
    pub far_shore_z: f32,
}

impl Lake {
    pub fn new(layout: &Layout) -> Self {
        let half = Vec2::new(layout.lake_width, layout.lake_length) * 0.5;

        // Low harmonics only, each weaker than the last.
        let mut rng = Rng::new(1);
        let waves: Vec<(f32, f32, f32)> = [(2.0, 0.45), (3.0, 0.3), (5.0, 0.15), (7.0, 0.1)]
            .map(|(k, a)| (k, a, rng.range(0.0, TAU)))
            .to_vec();
        let outline: Vec<Vec2> = (0..OUTLINE_POINTS)
            .map(|i| {
                let t = i as f32 / OUTLINE_POINTS as f32 * TAU;
                let n: f32 = waves.iter().map(|&(k, a, phase)| a * (k * t + phase).sin()).sum();
                Vec2::new(t.cos(), t.sin()) * half * (1.0 + layout.shore_noise * n)
            })
            .collect();

        let reach = half * (1.0 + layout.shore_noise) + SDF_PADDING;
        let (origin, size) = (-reach, reach * 2.0);
        let width = (size.x / SDF_TEXEL).ceil() as u32;
        let height = (size.y / SDF_TEXEL).ceil() as u32;
        let mut sdf = Sdf {
            origin,
            size,
            width,
            height,
            values: Vec::with_capacity((width * height) as usize),
        };
        for y in 0..height {
            for x in 0..width {
                sdf.values.push(signed_distance(&outline, sdf.texel_centre(x, y)));
            }
        }

        // March out from the middle until the ice ends.
        let shore = |dir: f32| {
            let mut z = 0.0;
            while sdf.sample(Vec2::new(0.0, z)) < 0.0 {
                z += dir * 0.05;
            }
            z
        };
        let (near_shore_z, far_shore_z) = (shore(1.0), shore(-1.0));
        Self {
            sdf,
            near_shore_z,
            far_shore_z,
        }
    }

    /// The ice grid and the shoreline. `ground` is the snow surface's height,
    /// which the shoreline lies on so the snow never covers it.
    pub fn draw(&self, layout: &Layout, ground: impl Fn(Vec2) -> f32, out: &mut Vec<Segment>) {
        self.draw_grid(layout.ice_cell, layout.ice_step, out);
        self.draw_shoreline(ground, out);
    }

    /// Lines along X and Z, cut into pieces of at most `step` so the ice
    /// heightfield can bend them. The shader fades them at the shoreline.
    fn draw_grid(&self, cell: f32, step: f32, out: &mut Vec<Segment>) {
        let pieces = (cell / step).ceil().max(1.0) as i32;
        let half = -self.sdf.origin;
        let (nx, nz) = ((half.x / cell).ceil() as i32, (half.y / cell).ceil() as i32);
        let mut piece = |a: Vec2, b: Vec2| {
            for k in 0..pieces {
                let (a, b) = (a.lerp(b, k as f32 / pieces as f32), a.lerp(b, (k + 1) as f32 / pieces as f32));
                // Skip pieces that are wholly off the lake.
                if self.sdf.sample(a) < 0.0 || self.sdf.sample(b) < 0.0 {
                    let segment = Segment::new(Vec3::new(a.x, 0.0, a.y), Vec3::new(b.x, 0.0, b.y), Material::Ice);
                    out.push(segment.with_flags(lines::JOINT));
                }
            }
        };
        let at = |i: i32, j: i32| Vec2::new(i as f32, j as f32) * cell;
        for j in -nz..=nz {
            for i in -nx..nx {
                piece(at(i, j), at(i + 1, j));
            }
        }
        for i in -nx..=nx {
            for j in -nz..nz {
                piece(at(i, j), at(i, j + 1));
            }
        }
    }

    /// The SDF's zero contour, by marching squares.
    fn draw_shoreline(&self, ground: impl Fn(Vec2) -> f32, out: &mut Vec<Segment>) {
        let sdf = &self.sdf;
        for y in 0..sdf.height - 1 {
            for x in 0..sdf.width - 1 {
                // The cell's corners, going round.
                let corners = [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)];
                let mut crossings = Vec::with_capacity(4);
                for k in 0..4 {
                    let (a, b) = (corners[k], corners[(k + 1) % 4]);
                    let (da, db) = (sdf.texel(a.0, a.1), sdf.texel(b.0, b.1));
                    if (da < 0.0) != (db < 0.0) {
                        let p = sdf.texel_centre(a.0, a.1).lerp(sdf.texel_centre(b.0, b.1), da / (da - db));
                        crossings.push(Vec3::new(p.x, ground(p), p.y));
                    }
                }
                // Two crossings, or four on a saddle (not on a smooth outline).
                for pair in crossings.chunks_exact(2) {
                    out.push(Segment::new(pair[0], pair[1], Material::Shoreline));
                }
            }
        }
    }
}

/// Distance from `p` to a closed polygon, negative inside it.
fn signed_distance(polygon: &[Vec2], p: Vec2) -> f32 {
    let mut best = f32::INFINITY;
    let mut inside = false;
    for (i, &a) in polygon.iter().enumerate() {
        let b = polygon[(i + 1) % polygon.len()];
        let ab = b - a;
        let t = ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0);
        best = best.min((p - a - ab * t).length_squared());
        // Even-odd rule, with a ray toward +x.
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + ab.x * (p.y - a.y) / ab.y {
            inside = !inside;
        }
    }
    let d = best.sqrt();
    if inside { -d } else { d }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdf_is_negative_on_the_lake() {
        let layout = Layout::default();
        let lake = Lake::new(&layout);
        assert!(lake.sdf.sample(Vec2::ZERO) < -10.0);
        assert!(lake.sdf.sample(Vec2::new(0.0, layout.lake_length)) > 0.0);
        assert!(lake.sdf.sample(Vec2::new(layout.lake_width * 0.5, layout.lake_length * 0.5)) > 0.0);
        // The shores are where the sign changes.
        let near = Vec2::new(0.0, lake.near_shore_z);
        assert!(lake.sdf.sample(near - Vec2::Y) < 0.0 && lake.sdf.sample(near + Vec2::Y) > 0.0);
        let far = Vec2::new(0.0, lake.far_shore_z);
        assert!(lake.sdf.sample(far + Vec2::Y) < 0.0 && lake.sdf.sample(far - Vec2::Y) > 0.0);
    }

    #[test]
    fn square_distance() {
        let square = [Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0)];
        assert!((signed_distance(&square, Vec2::ZERO) + 1.0).abs() < 1e-6);
        assert!((signed_distance(&square, Vec2::new(3.0, 0.0)) - 2.0).abs() < 1e-6);
    }
}
