//! The tripod on the moving ice
//! ([instrument](../../docs/features/instrument.md#from-ice-to-tilt)): a rigid
//! body resting on its three feet, two forward and one back. The plane through
//! the ice heights under them gives the pose it is pulled toward, and each tilt
//! axis follows as a damped spring at a fixed timestep.

use glam::{Affine3A, Quat, Vec2, Vec3};

use super::ice::substeps;
use crate::params;

/// The spring's timestep, in seconds.
const STEP: f32 = 1.0 / 120.0;
/// The steepest slope the tripod can be given, so no hand-edited value topples it.
const MAX_SLOPE: f32 = 0.25;

/// A plane over the model's ground: `height + slope.x · x + slope.y · z`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Plane {
    /// The height at the model's origin.
    pub height: f32,
    /// The rise per metre along X (roll) and along Z (pitch).
    pub slope: Vec2,
}

impl Plane {
    /// The plane through the three feet (model space, on the ground), each
    /// raised to its height.
    pub fn through(feet: [Vec3; 3], heights: [f32; 3]) -> Self {
        let [a, b, c] = std::array::from_fn(|i| feet[i] + Vec3::Y * heights[i]);
        let normal = (b - a).cross(c - a);
        if normal.y.abs() < 1e-6 {
            return Self::default();
        }
        let slope = Vec2::new(-normal.x / normal.y, -normal.z / normal.y);
        Self {
            height: a.y - slope.x * a.x - slope.y * a.z,
            slope,
        }
    }

    pub fn normal(&self) -> Vec3 {
        Vec3::new(-self.slope.x, 1.0, -self.slope.y).normalize()
    }
}

/// The tripod's tilt and height.
#[derive(Debug, Default)]
pub struct Tripod {
    /// The drawn slopes, and their rate of change.
    slope: Vec2,
    rate: Vec2,
    height: f32,
    /// Time not yet stepped.
    left: f32,
}

impl Tripod {
    /// Follow the ice for `dt` seconds. `heights` are the newest read-back ice
    /// heights under `feet`.
    pub fn update(&mut self, feet: [Vec3; 3], heights: [f32; 3], dt: f32, params: &params::Tripod) {
        let ice = Plane::through(feet, heights);
        // The feet ride the ice as it is; only the tilt has the spring's lag.
        self.height = ice.height;
        let target = (ice.slope * params.wobble_exaggeration.clamp(0.0, 20.0))
            .clamp(Vec2::splat(-MAX_SLOPE), Vec2::splat(MAX_SLOPE));
        let omega = std::f32::consts::TAU * params.frequency.clamp(0.05, 5.0);
        let damping = params.damping.clamp(0.0, 3.0);
        for _ in 0..substeps(&mut self.left, dt, STEP) {
            // The damping is implicit, so it can't overshoot the step.
            let pull = (target - self.slope) * omega * omega;
            self.rate = (self.rate + pull * STEP) / (1.0 + 2.0 * damping * omega * STEP);
            self.slope += self.rate * STEP;
        }
    }

    pub fn plane(&self) -> Plane {
        Plane {
            height: self.height,
            slope: self.slope,
        }
    }

    /// The model's pose: `rest`, tilted about the ground point between the feet
    /// and raised with the ice.
    pub fn pose(&self, rest: Affine3A) -> Affine3A {
        let tilt = Quat::from_rotation_arc(Vec3::Y, self.plane().normal());
        Affine3A::from_rotation_translation(tilt, Vec3::from(rest.translation) + Vec3::Y * self.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two feet forward (−Z), one back, as `Level::feet`.
    const FEET: [Vec3; 3] = [
        Vec3::new(-0.866, 0.0, -0.5),
        Vec3::new(0.866, 0.0, -0.5),
        Vec3::new(0.0, 0.0, 1.0),
    ];

    #[test]
    fn the_plane_passes_through_the_three_feet() {
        for heights in [[0.0; 3], [0.3, 0.3, 0.3], [0.1, -0.2, 0.05]] {
            let p = Plane::through(FEET, heights);
            for (foot, h) in FEET.into_iter().zip(heights) {
                let at = p.height + p.slope.x * foot.x + p.slope.y * foot.z;
                assert!((at - h).abs() < 1e-6, "{heights:?}: {at} vs {h}");
                let on_plane = foot + Vec3::Y * h - Vec3::Y * p.height;
                assert!(on_plane.dot(p.normal()).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn a_dropped_front_foot_sways_the_head_but_tips_the_beam_vertically() {
        let mut tripod = Tripod::default();
        for _ in 0..600 {
            tripod.update(FEET, [-0.05, 0.0, 0.0], 1.0 / 60.0, &params::Tripod::default());
        }
        let pose = tripod.pose(Affine3A::IDENTITY);
        let head = pose.transform_point3(Vec3::Y * 2.0);
        assert!(head.x.abs() > 0.02, "the head didn't sway: {head}");
        // An aim slightly upward, as at the vane.
        let aim = Vec3::new(0.0, 0.02, -1.0).normalize();
        let change = pose.transform_vector3(aim) - aim;
        assert!(change.y < -0.005, "the beam didn't tip down: {change}");
        assert!(change.x.abs() < change.y.abs() * 0.1, "the beam swung sideways: {change}");
    }

    #[test]
    fn each_axis_settles_on_its_target_and_overshoots_a_little() {
        let params = params::Tripod {
            wobble_exaggeration: 1.0,
            ..Default::default()
        };
        let slope = Vec2::new(0.02, -0.03);
        let heights = FEET.map(|f| slope.x * f.x + slope.y * f.z);
        let mut tripod = Tripod::default();
        let mut peak = Vec2::ZERO;
        for _ in 0..600 {
            tripod.update(FEET, heights, 1.0 / 60.0, &params);
            peak = peak.max(tripod.plane().slope.abs());
        }
        let end = tripod.plane().slope;
        assert!((end - slope).abs().max_element() < 1e-4, "{end}");
        let over = peak / slope.abs();
        assert!(over.min_element() > 1.05 && over.max_element() < 1.4, "{over}");
        // Both axes are damped equally (decisions: Q25).
        assert!((over.x - over.y).abs() < 1e-3, "{over}");
    }

    #[test]
    fn hand_edited_values_stay_bounded() {
        let params = params::Tripod {
            wobble_exaggeration: 1e9,
            frequency: 1e9,
            damping: 0.0,
            ..Default::default()
        };
        let mut tripod = Tripod::default();
        for _ in 0..600 {
            tripod.update(FEET, [1.5, -1.5, 1.5], 0.05, &params);
        }
        assert!(tripod.plane().slope.abs().max_element() <= MAX_SLOPE * 2.5);
    }
}
