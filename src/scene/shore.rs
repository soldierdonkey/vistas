//! The ground around the lake ([scenery](../../docs/features/scenery.md)): both
//! snow shores with drifts, the wooded slope behind the far one, and the
//! occluder surface over snow and ice alike.

use glam::{Vec2, Vec3};

use super::lake::Lake;
use super::{noise, smoothstep};
use crate::gpu::lines::{Material, OccluderMesh, Segment};
use crate::params::Layout;

/// Distance from the shoreline over which the drifts build up.
const DRIFT_TAPER: f32 = 9.0;
/// Width over which the snow grid fades out at the ground's sides and near edge.
const EDGE_FADE: f32 = 7.0;
/// Longest side of the surface's triangles, in metres.
const SURFACE_STEP: f32 = 0.8;

/// A height grid over the whole ground rectangle. The snow lines run along its
/// edges and the occluder is its surface, so lines and surface always agree.
pub struct Ground {
    min: Vec2,
    cell: Vec2,
    nx: usize,
    nz: usize,
    /// Rows along +Z, each running along +X; `(nx + 1) × (nz + 1)` vertices.
    heights: Vec<f32>,
}

impl Ground {
    pub fn new(layout: &Layout, lake: &Lake) -> Self {
        let half = Vec2::new(layout.lake_width, layout.lake_length) * 0.5;
        let min = Vec2::new(-half.x - layout.side_margin, -half.y - layout.far_margin);
        let max = Vec2::new(half.x + layout.side_margin, half.y + layout.near_margin);
        let nx = ((max.x - min.x) / layout.snow_cell).round().max(1.0) as usize;
        let nz = ((max.y - min.y) / layout.snow_cell).round().max(1.0) as usize;
        let cell = (max - min) / Vec2::new(nx as f32, nz as f32);

        let slope_foot = -lake.far_shore_z + layout.slope_start;
        let slope_top = -min.y;
        let mut heights = Vec::with_capacity((nx + 1) * (nz + 1));
        for j in 0..=nz {
            for i in 0..=nx {
                let p = min + Vec2::new(i as f32, j as f32) * cell;
                // Zero on the lake, so the ice stays flat.
                let inland = smoothstep(0.0, DRIFT_TAPER, lake.sdf.sample(p));
                let drift = noise(p / 9.0) * 0.7 + noise(p / 3.5) * 0.3;
                // Squared: mostly low ground with a few proud drifts.
                let drift = drift * drift * layout.drift_height;
                let rise = smoothstep(slope_foot, slope_top.max(slope_foot + 1.0), -p.y);
                // An uneven hillside rather than a smooth ramp.
                let bumps = 0.85 + 0.3 * noise(p / 13.0);
                heights.push(inland * (drift + rise * layout.slope_height * bumps.max(1.0)));
            }
        }
        Self {
            min,
            cell,
            nx,
            nz,
            heights,
        }
    }

    /// The ground rectangle's corners, as (x, z).
    pub fn min(&self) -> Vec2 {
        self.min
    }

    pub fn max(&self) -> Vec2 {
        self.min + self.cell * Vec2::new(self.nx as f32, self.nz as f32)
    }

    fn vertex(&self, i: usize, j: usize) -> Vec3 {
        let p = self.min + Vec2::new(i as f32, j as f32) * self.cell;
        Vec3::new(p.x, self.heights[j * (self.nx + 1) + i], p.y)
    }

    /// Height of the surface at (x, z), on the same triangles as the occluder.
    pub fn height(&self, p: Vec2) -> f32 {
        let q = ((p - self.min) / self.cell).clamp(Vec2::ZERO, Vec2::new(self.nx as f32, self.nz as f32));
        let i = (q.x as usize).min(self.nx - 1);
        let j = (q.y as usize).min(self.nz - 1);
        let (u, v) = (q.x - i as f32, q.y - j as f32);
        let h = |di: usize, dj: usize| self.vertex(i + di, j + dj).y;
        if u >= v {
            h(0, 0) + (h(1, 0) - h(0, 0)) * u + (h(1, 1) - h(1, 0)) * v
        } else {
            h(0, 0) + (h(1, 1) - h(0, 1)) * u + (h(0, 1) - h(0, 0)) * v
        }
    }

    /// Fade toward the sides and the near edge, so the snow doesn't end in a hard line.
    fn edge_fade(&self, p: Vec3) -> f32 {
        let (min, max) = (self.min, self.max());
        let to_edge = (p.x - min.x).min(max.x - p.x).min(max.y - p.z);
        0.15 + 0.85 * smoothstep(0.0, EDGE_FADE, to_edge)
    }

    /// The snow lines, and the surface under snow and ice alike. The surface is
    /// cut finer than the height grid, so the ice can bend it (`occluder.wgsl`).
    pub fn draw(&self, lake: &Lake, out: &mut Vec<Segment>, surface: &mut OccluderMesh) {
        // Snow only: cut each edge where it runs onto the lake.
        let mut edge = |a: Vec3, b: Vec3| {
            let (da, db) = (lake.sdf.sample(Vec2::new(a.x, a.z)), lake.sdf.sample(Vec2::new(b.x, b.z)));
            if da < 0.0 && db < 0.0 {
                return;
            }
            let cut = |from: Vec3, to: Vec3, d_from: f32, d_to: f32| {
                if d_from < 0.0 { from.lerp(to, d_from / (d_from - d_to)) } else { from }
            };
            let (a, b) = (cut(a, b, da, db), cut(b, a, db, da));
            let mut segment = Segment::new(a, b, Material::Snow);
            segment.intensity = self.edge_fade((a + b) * 0.5);
            out.push(segment);
        };
        for j in 0..=self.nz {
            for i in 0..=self.nx {
                if i < self.nx {
                    edge(self.vertex(i, j), self.vertex(i + 1, j));
                }
                if j < self.nz {
                    edge(self.vertex(i, j), self.vertex(i, j + 1));
                }
            }
        }

        // Each cell in `k × k`, split along the same diagonal, so every small
        // triangle lies on one of the grid's own.
        let k = (self.cell.max_element() / SURFACE_STEP).ceil().max(1.0) as usize;
        let (nx, nz) = (self.nx * k, self.nz * k);
        let fine = self.cell / k as f32;
        let base = surface.vertices.len() as u32;
        for j in 0..=nz {
            for i in 0..=nx {
                let p = self.min + Vec2::new(i as f32, j as f32) * fine;
                surface.vertices.push([p.x, self.height(p), p.y]);
            }
        }
        let row = nx as u32 + 1;
        for j in 0..nz as u32 {
            for i in 0..nx as u32 {
                let a = base + j * row + i;
                surface.indices.extend([a, a + 1, a + row + 1, a, a + row + 1, a + row]);
            }
        }
    }
}
