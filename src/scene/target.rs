//! The levelling staff on the far shore and its aim mark, the quartered vane
//! ([scenery](../../docs/features/scenery.md#trees-and-target)). Both face the
//! instrument, toward +Z.

use std::f32::consts::{FRAC_PI_2, TAU};

use glam::{Vec2, Vec3};

use super::lake::Lake;
use super::shore::Ground;
use crate::gpu::lines::{Material, OccluderMesh, Segment};
use crate::params::Layout;

/// Life-size dimensions in metres, before `staff_scale` and `vane_scale`.
const STAFF_HEIGHT: f32 = 3.2;
const STAFF_WIDTH: f32 = 0.11;
const STAFF_DEPTH: f32 = 0.05;
const VANE_RADIUS: f32 = 0.12;
/// Distance between the staff's graduations, in scaled metres.
const TICK_SPACING: f32 = 0.5;
const CIRCLE_SEGMENTS: usize = 40;
/// Hatch lines across each quadrant's radius.
const HATCHES: usize = 5;

#[derive(Clone, Copy, Debug)]
pub struct Staff {
    /// Middle of the foot.
    pub base: Vec3,
    pub height: f32,
    pub width: f32,
    depth: f32,
    /// The exact point the instrument aims at, just in front of the rod.
    pub vane_centre: Vec3,
    pub vane_radius: f32,
}

impl Staff {
    pub fn new(layout: &Layout, lake: &Lake, ground: &Ground) -> Self {
        let z = lake.far_shore_z - layout.staff_setback;
        let base = Vec3::new(0.0, ground.height(Vec2::new(0.0, z)), z);
        let depth = STAFF_DEPTH * layout.staff_scale;
        Self {
            base,
            height: STAFF_HEIGHT * layout.staff_scale,
            width: STAFF_WIDTH * layout.staff_scale,
            depth,
            vane_centre: base + Vec3::new(0.0, layout.vane_height, depth),
            vane_radius: VANE_RADIUS * layout.vane_scale,
        }
    }

    pub fn top(&self) -> Vec3 {
        self.base + Vec3::Y * self.height
    }

    /// The rod's box: its least and greatest corners.
    pub fn rod(&self) -> (Vec3, Vec3) {
        let half = Vec3::new(self.width, 0.0, self.depth) * 0.5;
        (self.base - half, self.base + half + Vec3::Y * self.height)
    }

    pub fn draw(&self, out: &mut Vec<Segment>, occluders: &mut OccluderMesh) {
        let half = self.width * 0.5;
        let face = self.base + Vec3::Z * (self.depth * 0.5);
        let mut line = |a: Vec3, b: Vec3, m: Material| out.push(Segment::new(a, b, m));

        // The rod's outline, then graduations: long ones every other mark.
        let corner = |x: f32, y: f32| face + Vec3::new(x, y, 0.0);
        line(corner(-half, 0.0), corner(-half, self.height), Material::Staff);
        line(corner(half, 0.0), corner(half, self.height), Material::Staff);
        line(corner(-half, self.height), corner(half, self.height), Material::Staff);
        let ticks = (self.height / TICK_SPACING) as usize;
        for i in 1..ticks {
            let y = i as f32 * TICK_SPACING;
            let to = if i % 2 == 0 { half } else { 0.0 };
            line(corner(-half, y), corner(to, y), Material::Staff);
        }

        // The vane: outline, the two diameters, and hatched quadrants in turn
        // red and white (decisions: Q20).
        let c = self.vane_centre + Vec3::Z * 0.02;
        let r = self.vane_radius;
        let at = |x: f32, y: f32| c + Vec3::new(x, y, 0.0);
        let rim = |a: f32| at(a.cos() * r, a.sin() * r);
        for i in 0..CIRCLE_SEGMENTS {
            let a = i as f32 / CIRCLE_SEGMENTS as f32 * TAU;
            let b = (i + 1) as f32 / CIRCLE_SEGMENTS as f32 * TAU;
            line(rim(a), rim(b), Material::VaneWhite);
        }
        line(at(-r, 0.0), at(r, 0.0), Material::VaneWhite);
        line(at(0.0, -r), at(0.0, r), Material::VaneWhite);
        for quadrant in 0..4 {
            let material = if quadrant % 2 == 0 { Material::VaneRed } else { Material::VaneWhite };
            let turn = Vec2::from_angle(quadrant as f32 * FRAC_PI_2);
            for i in 0..HATCHES {
                let x = (i as f32 + 0.5) / HATCHES as f32 * r;
                let y = (r * r - x * x).sqrt();
                let (a, b) = (turn.rotate(Vec2::new(x, 0.0)), turn.rotate(Vec2::new(x, y)));
                line(at(a.x, a.y), at(b.x, b.y), material);
            }
        }

        // Occluders: the rod and the disc. Their surfaces are just behind their lines.
        occluders.add_box(
            self.base + Vec3::new(-half, 0.0, -self.depth * 0.5),
            face + Vec3::new(half, self.height, -0.01),
        );
        let base = occluders.vertices.len() as u32;
        let back = self.vane_centre;
        occluders.vertices.push(back.into());
        for i in 0..CIRCLE_SEGMENTS {
            let a = i as f32 / CIRCLE_SEGMENTS as f32 * TAU;
            occluders.vertices.push((back + Vec3::new(a.cos() * r, a.sin() * r, 0.0)).into());
        }
        let n = CIRCLE_SEGMENTS as u32;
        for i in 0..n {
            occluders.indices.extend([base, base + 1 + i, base + 1 + (i + 1) % n]);
        }
    }
}
