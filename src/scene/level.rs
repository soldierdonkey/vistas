//! The tripod and the late-1800s level on it
//! ([instrument](../../docs/features/instrument.md)).
//!
//! The model is built around the origin, the point on the ice under the head,
//! with −Z toward the far shore, and placed by one transform: at rest
//! `Level::transform`, and each frame the pose the ice tilts it into
//! (`sim::tripod`). The telescope can also turn on its own, about its pivot
//! (`sim::beam`).

use std::f32::consts::TAU;

use glam::{Affine3A, Vec3};

use super::lake::Lake;
use crate::gpu::lines::{Material, OccluderMesh, Segment};
use crate::params::Layout;

// Life-size dimensions in metres, before `instrument_scale`. The fittings are
// drawn a little stout so they read at this distance.
const HEAD_HEIGHT: f32 = 1.2;
const HEAD_RADIUS: f32 = 0.10;
const STANCE_RADIUS: f32 = 0.52;
const LEG_TOP_HALF: f32 = 0.038;
const LEG_BOTTOM_HALF: f32 = 0.018;
const FOOT_LENGTH: f32 = 0.11;
const PLATE_RADIUS: f32 = 0.11;
/// The levelling plate's top and the telescope's axis, above the head.
const PLATE_LIFT: f32 = 0.09;
const AXIS_LIFT: f32 = 0.21;
const TUBE_LENGTH: f32 = 0.56;
const TUBE_RADIUS: f32 = 0.058;
/// Half the vial's and the bubble's lengths, as shares of the telescope's.
const VIAL_HALF: f32 = 0.36;
const BUBBLE_HALF: f32 = 0.05;

const SIDES: usize = 10;

/// Azimuths of the legs, from +X toward +Z: two forward, one back.
const LEGS: [f32; 3] = [TAU * 7.0 / 12.0, TAU * 11.0 / 12.0, TAU * 3.0 / 12.0];

pub struct Level {
    /// Model space to world space, at rest.
    pub transform: Affine3A,
    /// The points of the feet on the ice, in model space: what M4 reads the
    /// ice height under.
    pub feet: [Vec3; 3],
    /// Where the telescope turns, and where it points at rest, in model space.
    pub pivot: Vec3,
    pub axis: Vec3,
    scale: f32,
}

impl Level {
    /// A level on the ice just off the near shore, aimed at `target`.
    pub fn new(layout: &Layout, lake: &Lake, target: Vec3) -> Self {
        let scale = layout.instrument_scale;
        let at = Vec3::new(0.0, 0.0, lake.near_shore_z - layout.tripod_inset);
        let transform = Affine3A::from_translation(at);
        let feet = LEGS.map(|a| Vec3::new(a.cos(), 0.0, a.sin()) * STANCE_RADIUS * scale);
        let pivot = Vec3::Y * (HEAD_HEIGHT + AXIS_LIFT) * scale;
        let axis = (transform.inverse().transform_point3(target) - pivot).normalize();
        Self {
            transform,
            feet,
            pivot,
            axis,
            scale,
        }
    }

    /// The distance from the pivot to the objective lens, along the axis.
    pub fn lens_offset(&self) -> f32 {
        TUBE_LENGTH * 0.5 * self.scale
    }

    /// The centre of the objective lens at rest, in world space.
    pub fn lens(&self) -> Vec3 {
        self.transform
            .transform_point3(self.pivot + self.axis * self.lens_offset())
    }

    /// The model placed by `pose`, the telescope pointing along `axis` (in
    /// model space), its spirit bubble `bubble` tube lengths toward the lens
    /// from the vial's middle.
    pub fn draw(&self, pose: Affine3A, axis: Vec3, bubble: f32, out: &mut Vec<Segment>, occluders: &mut OccluderMesh) {
        let mut b = Builder {
            transform: pose,
            out,
            occluders,
        };
        let s = self.scale;
        let head = Vec3::Y * HEAD_HEIGHT * s;

        for foot in self.feet {
            let outward = foot.normalize();
            let side = outward.cross(Vec3::Y);
            let top = head + outward * HEAD_RADIUS * 0.7 * s;
            let ankle = foot.lerp(top, FOOT_LENGTH / HEAD_HEIGHT);
            // A square, tapered leg.
            let across = (top - ankle).normalize().cross(side);
            let square = |centre: Vec3, half: f32| {
                [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)]
                    .map(|(u, v)| centre + (side * u + across * v) * half * s)
            };
            let (low, high) = (square(ankle, LEG_BOTTOM_HALF), square(top, LEG_TOP_HALF));
            b.frustum(low, high, Material::Wood);
            // Two strokes of grain on each side face.
            for k in 0..4 {
                let n = (k + 1) % 4;
                for (u, from, to) in [(0.33, 0.06, 0.55), (0.66, 0.40, 0.94)] {
                    let a = low[k].lerp(low[n], u);
                    let c = high[k].lerp(high[n], u);
                    b.line(a.lerp(c, from), a.lerp(c, to), Material::Grain);
                }
            }
            // Brass clamps, and a pointed iron foot.
            for t in [0.3, 0.72] {
                let half = (LEG_BOTTOM_HALF + (LEG_TOP_HALF - LEG_BOTTOM_HALF) * t) * 1.25;
                b.ring(&square(ankle.lerp(top, t), half), Material::Brass);
            }
            for corner in low {
                b.line(corner, foot, Material::Iron);
            }
        }

        // The head, the levelling screws and the plate they carry.
        let plate = head + Vec3::Y * PLATE_LIFT * s;
        b.drum(head - Vec3::Y * 0.04 * s, head, HEAD_RADIUS * s, Material::Brass);
        for k in 0..4 {
            let a = TAU * (k as f32 + 0.5) / 4.0;
            let off = Vec3::new(a.cos(), 0.0, a.sin()) * PLATE_RADIUS * 0.8 * s;
            b.line(head + off, plate + off, Material::Brass);
            let wheel = head + off + Vec3::Y * 0.025 * s;
            b.ring(&circle(wheel, Vec3::X, Vec3::Z, 0.028 * s), Material::Brass);
        }
        b.drum(plate - Vec3::Y * 0.02 * s, plate, PLATE_RADIUS * s, Material::Brass);

        // The telescope: a wooden tube bound in brass, on two uprights.
        let pivot = self.pivot;
        let side = axis.cross(Vec3::Y).normalize();
        let up = side.cross(axis);
        let along = |t: f32| pivot + axis * (t * TUBE_LENGTH * s);
        let ring_at = |t: f32, r: f32| circle(along(t), side, up, r * s);
        for t in [-0.32, 0.32] {
            let under = along(t) - up * TUBE_RADIUS * s;
            for dx in [-0.03, 0.03] {
                b.line(plate + side * dx * s, under, Material::Brass);
            }
        }
        let (rear, front) = (ring_at(-0.5, TUBE_RADIUS), ring_at(0.5, TUBE_RADIUS));
        for k in [1, 3, 6, 8] {
            b.line(rear[k], front[k], Material::Wood);
        }
        b.tube(&rear, &front);
        for t in [-0.5, -0.18, 0.18] {
            b.ring(&ring_at(t, TUBE_RADIUS), Material::Brass);
        }
        // Objective ring and eyepiece.
        b.ring(&ring_at(0.5, TUBE_RADIUS * 1.25), Material::Brass);
        b.ring(&ring_at(0.5, TUBE_RADIUS * 0.6), Material::Brass);
        let eye = [ring_at(-0.5, TUBE_RADIUS * 0.5), ring_at(-0.64, TUBE_RADIUS * 0.5)];
        b.ring(&eye[1], Material::Brass);
        for k in [1, 6] {
            b.line(eye[0][k], eye[1][k], Material::Brass);
        }

        // The spirit vial, carried clear of the tube so it reads at this
        // distance. Its bubble drifts with the pitch.
        let vial = |t: f32, lift: f32| along(t) + up * (TUBE_RADIUS + lift) * s;
        for lift in [0.07, 0.13] {
            b.line(vial(-VIAL_HALF, lift), vial(VIAL_HALF, lift), Material::Brass);
        }
        for t in [-VIAL_HALF, VIAL_HALF] {
            b.line(vial(t, 0.07), vial(t, 0.13), Material::Brass);
            b.line(vial(t * 0.8, 0.0), vial(t * 0.8, 0.07), Material::Brass);
        }
        let reach = VIAL_HALF - BUBBLE_HALF;
        let bubble = bubble.clamp(-reach, reach);
        let mut glint = Segment::new(
            pose.transform_point3(vial(bubble - BUBBLE_HALF, 0.1)),
            pose.transform_point3(vial(bubble + BUBBLE_HALF, 0.1)),
            Material::VaneWhite,
        );
        glint.width = 3.0;
        glint.intensity = 2.0;
        b.out.push(glint);
    }
}

fn circle(centre: Vec3, x: Vec3, y: Vec3, radius: f32) -> [Vec3; SIDES] {
    std::array::from_fn(|i| {
        let a = i as f32 / SIDES as f32 * TAU;
        centre + (x * a.cos() + y * a.sin()) * radius
    })
}

/// Adds model-space geometry to the scene through the model's transform.
struct Builder<'a> {
    transform: Affine3A,
    out: &'a mut Vec<Segment>,
    occluders: &'a mut OccluderMesh,
}

impl Builder<'_> {
    fn line(&mut self, a: Vec3, b: Vec3, material: Material) {
        let t = |p| self.transform.transform_point3(p);
        self.out.push(Segment::new(t(a), t(b), material));
    }

    fn ring(&mut self, points: &[Vec3], material: Material) {
        for (i, &p) in points.iter().enumerate() {
            self.line(p, points[(i + 1) % points.len()], material);
        }
    }

    /// The occluder surface between two rings with the same number of points.
    fn tube(&mut self, a: &[Vec3], b: &[Vec3]) {
        let base = self.occluders.vertices.len() as u32;
        let n = a.len() as u32;
        for &p in a.iter().chain(b) {
            self.occluders.vertices.push(self.transform.transform_point3(p).into());
        }
        for i in 0..n {
            let j = (i + 1) % n;
            self.occluders
                .indices
                .extend([base + i, base + j, base + n + j, base + i, base + n + j, base + n + i]);
        }
    }

    /// A tapered box: its edges and its sides.
    fn frustum(&mut self, low: [Vec3; 4], high: [Vec3; 4], material: Material) {
        self.ring(&low, material);
        self.ring(&high, material);
        for k in 0..4 {
            self.line(low[k], high[k], material);
        }
        self.tube(&low, &high);
    }

    /// A short upright cylinder: two rings and the surface between them.
    fn drum(&mut self, bottom: Vec3, top: Vec3, radius: f32, material: Material) {
        let (a, b) = (circle(bottom, Vec3::X, Vec3::Z, radius), circle(top, Vec3::X, Vec3::Z, radius));
        self.ring(&a, material);
        self.ring(&b, material);
        self.tube(&a, &b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nominal_aim_points_at_the_vane() {
        let layout = Layout::default();
        let lake = Lake::new(&layout);
        let target = Vec3::new(0.0, 5.6, lake.far_shore_z - 3.0);
        let level = Level::new(&layout, &lake, target);
        let lens = level.lens();
        let pivot = level.transform.transform_point3(level.pivot);
        // Pivot, lens and target are on one straight line.
        let miss = (target - lens).normalize().cross((lens - pivot).normalize()).length();
        assert!(miss < 1e-5, "{miss}");
        assert!((target - lens).dot(lens - pivot) > 0.0);
    }

    #[test]
    fn the_tripod_stands_on_the_ice_two_legs_forward() {
        let layout = Layout::default();
        let lake = Lake::new(&layout);
        let level = Level::new(&layout, &lake, Vec3::new(0.0, 5.0, -40.0));
        for foot in level.feet {
            let p = level.transform.transform_point3(foot);
            assert_eq!(p.y, 0.0);
            assert!(lake.sdf.sample(glam::Vec2::new(p.x, p.z)) < 0.0, "foot off the ice: {p}");
        }
        assert_eq!(level.feet.iter().filter(|f| f.z < 0.0).count(), 2);
    }
}
