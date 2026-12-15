//! The beam ([beam](../../docs/features/beam.md)): a straight ray from the
//! objective lens, capped softly upward (and, if `forbidden_factor` asks for
//! it, held outside the forbidden radius), cast to where it first lands, with the flare and sparks there.

use std::f32::consts::{PI, TAU};

use glam::{Affine3A, Vec2, Vec3, Vec3Swizzles};

use crate::gpu::lines::{self, Material, Segment};
use crate::params::{self, Impact};
use crate::scene::camera::view_direction;
use crate::scene::level::Level;
use crate::scene::target::Staff;
use crate::scene::trees::{Tree, WHORLS};
use crate::scene::{GroundMap, Rng};

// The look of the flare and sparks is in `Palette::impact`. The numbers here
// are the ray cast's, match the scene's geometry, or are limits.

/// Radius of a trunk, as a share of the tree's height.
const TRUNK_RADIUS: f32 = 0.014;
/// Stride of the march along the ray over the ground, in metres.
const GROUND_STEP: f32 = 0.25;
/// The furthest the ray is followed, in metres.
const REACH: f32 = 400.0;
/// The least and greatest soft cap, in degrees: clear of the forbidden circle's
/// top, and short of the top of the wooded slope.
const UP_LIMITS: [f32; 2] = [1.6, 4.0];
/// How far the flare and sparks are drawn toward the camera, in metres, so the
/// surface they come from doesn't hide half of them.
const FLARE_LIFT: f32 = 1.2;
const MAX_SPARKS: usize = 128;

/// `dir` with its rise above `rest` (an elevation, in radians) saturating at
/// `limit` radians. Below `rest` it is unchanged.
fn soft_cap(dir: Vec3, rest: f32, limit: f32) -> Vec3 {
    let level = dir.xz().length();
    let elevation = dir.y.atan2(level);
    if elevation <= rest || level < 1e-6 {
        return dir;
    }
    let capped = rest + limit * ((elevation - rest) / limit).tanh();
    let flat = dir.xz() / level * capped.cos();
    Vec3::new(flat.x, capped.sin(), flat.y)
}

/// The never-hit push (decisions: Q22). It keeps the direction it last pushed
/// in, and turns it only as fast as a miss far enough from the centre allows,
/// so the aim never jumps, even when the miss crosses the centre. Until it has
/// come round, the beam stays near the circle's edge.
#[derive(Debug)]
pub struct Push {
    /// The angle around the aim mark's centre, in radians.
    angle: f32,
}

impl Default for Push {
    fn default() -> Self {
        // Over the top of the mark.
        Self { angle: PI / 2.0 }
    }
}

impl Push {
    /// Where the beam goes for a miss of `q` from the mark's centre, in the
    /// plane of the mark: never within `radius`.
    pub fn apply(&mut self, q: Vec2, radius: f32, rate: f32, dt: f32) -> Vec2 {
        let distance = q.length();
        let mut behind = 0.0;
        if distance > 1e-6 {
            let turn = (q.y.atan2(q.x) - self.angle + PI).rem_euclid(TAU) - PI;
            let near = distance / radius.max(1e-6);
            let most = rate.max(0.0) * (near * near).min(2.0) * dt;
            let turned = turn.clamp(-most, most);
            self.angle = (self.angle + turned).rem_euclid(TAU);
            behind = turn - turned;
        }
        // The miss beyond the circle counts only as far as the push points at
        // it, so the way round is along the edge, not out to the side.
        let along = behind.cos().max(0.0).powi(2);
        Vec2::from_angle(self.angle) * (radius + (distance - radius).max(0.0) * along)
    }
}

/// Everything the beam can land on.
pub struct World<'a> {
    pub ground: &'a GroundMap,
    pub staff: &'a Staff,
    pub trees: &'a [Tree],
}

/// The distance along the ray to the plane at `z` (facing +Z), if ahead.
fn plane_z(origin: Vec3, dir: Vec3, z: f32) -> Option<f32> {
    (dir.z < -1e-6).then(|| (z - origin.z) / dir.z).filter(|&t| t > 0.0)
}

/// Where the ray meets the disc of `radius` around `centre`, facing +Z.
fn disc(origin: Vec3, dir: Vec3, centre: Vec3, radius: f32) -> Option<f32> {
    plane_z(origin, dir, centre.z).filter(|&t| (origin + dir * t - centre).length() <= radius)
}

/// Where the ray enters a box.
fn cuboid(origin: Vec3, dir: Vec3, (min, max): (Vec3, Vec3)) -> Option<f32> {
    let inverse = dir.recip();
    let (a, b) = ((min - origin) * inverse, (max - origin) * inverse);
    let enter = a.min(b).max_element();
    let leave = a.max(b).min_element();
    (enter > 0.0 && enter <= leave).then_some(enter)
}

/// The nearest root ahead of `a t² + b t + c` that `keep` accepts.
fn nearest_root(a: f32, b: f32, c: f32, keep: impl Fn(f32) -> bool) -> Option<f32> {
    let roots = if a.abs() < 1e-9 {
        let t = -c / b;
        [t, t]
    } else {
        let d = b * b - 4.0 * a * c;
        if d < 0.0 {
            return None;
        }
        let (p, q) = ((-b - d.sqrt()) / (2.0 * a), (-b + d.sqrt()) / (2.0 * a));
        [p.min(q), p.max(q)]
    };
    roots.into_iter().find(|&t| t > 0.0 && t.is_finite() && keep(t))
}

/// Where the ray meets the side of an upright cylinder.
fn cylinder(origin: Vec3, dir: Vec3, base: Vec3, height: f32, radius: f32) -> Option<f32> {
    let (o, d) = (origin.xz() - base.xz(), dir.xz());
    nearest_root(d.length_squared(), 2.0 * o.dot(d), o.length_squared() - radius * radius, |t| {
        let y = origin.y + dir.y * t;
        y >= base.y && y <= base.y + height
    })
}

/// Where the ray meets the side of an upright cone: the apex `rise` above the
/// rim of `radius`, whose centre is `rim`.
fn cone(origin: Vec3, dir: Vec3, rim: Vec3, rise: f32, radius: f32) -> Option<f32> {
    let k = (radius / rise.max(1e-3)).powi(2);
    let (o, d) = (origin.xz() - rim.xz(), dir.xz());
    // Below the apex, where the cone's radius is zero.
    let below = rim.y + rise - origin.y;
    let a = d.length_squared() - k * dir.y * dir.y;
    let b = 2.0 * (o.dot(d) + k * below * dir.y);
    let c = o.length_squared() - k * below * below;
    nearest_root(a, b, c, |t| {
        let y = origin.y + dir.y * t;
        y >= rim.y && y <= rim.y + rise
    })
}

impl World<'_> {
    /// Where the ray meets the snow or the ice, on the ground rectangle: a
    /// march, then a bisection.
    fn terrain(&self, origin: Vec3, dir: Vec3) -> Option<f32> {
        let (min, max) = (self.ground.origin, self.ground.origin + self.ground.size);
        let inside = |p: Vec3| p.x >= min.x && p.x <= max.x && p.z >= min.y && p.z <= max.y;
        let under = |t: f32| {
            let p = origin + dir * t;
            p.y <= self.ground.height(p.xz())
        };
        let mut clear = 0.0;
        let mut t = GROUND_STEP;
        while t < REACH && inside(origin + dir * t) {
            if under(t) {
                let mut below = t;
                for _ in 0..16 {
                    let mid = 0.5 * (clear + below);
                    if under(mid) {
                        below = mid;
                    } else {
                        clear = mid;
                    }
                }
                return Some(below);
            }
            clear = t;
            t += GROUND_STEP;
        }
        None
    }

    fn tree(tree: &Tree, origin: Vec3, dir: Vec3) -> Option<f32> {
        // Pass by trees the ray's line never comes near.
        let off = tree.base.xz() - origin.xz();
        let along = dir.xz().normalize_or_zero();
        if along.perp_dot(off).abs() > tree.radius + tree.lean.length() {
            return None;
        }
        let trunk = cylinder(origin, dir, tree.base, tree.height, tree.height * TRUNK_RADIUS);
        let whorls = (0..WHORLS).filter_map(|k| {
            let (apex, rim, reach) = tree.whorl(k);
            cone(origin, dir, rim, apex.y - rim.y, reach)
        });
        trunk.into_iter().chain(whorls).reduce(f32::min)
    }

    /// The first thing the ray from `origin` along the unit `dir` meets.
    pub fn cast(&self, origin: Vec3, dir: Vec3) -> Option<Vec3> {
        let fixed = [
            self.terrain(origin, dir),
            cuboid(origin, dir, self.staff.rod()),
            disc(origin, dir, self.staff.vane_centre, self.staff.vane_radius),
        ];
        fixed
            .into_iter()
            .flatten()
            .chain(self.trees.iter().filter_map(|t| Self::tree(t, origin, dir)))
            .reduce(f32::min)
            .map(|t| origin + dir * t)
    }
}

/// Where the instrument points this frame.
#[derive(Clone, Copy, Debug)]
pub struct Aim {
    /// The objective lens, in world space.
    pub lens: Vec3,
    /// The beam's direction, in world space.
    pub dir: Vec3,
    /// The telescope's axis, in model space, for drawing it.
    pub axis: Vec3,
    /// The telescope's pitch above its pitch at rest, in radians.
    pub pitch: f32,
}

/// The telescope on a tripod posed by `pose`: its axis capped upward, then, if
/// there is a forbidden circle around the aim mark, pushed out of it.
pub fn aim(level: &Level, pose: Affine3A, staff: &Staff, push: &mut Push, params: &params::Beam, dt: f32) -> Aim {
    let elevation = |d: Vec3| d.y.atan2(d.xz().length());
    let rest = elevation(level.transform.transform_vector3(level.axis));
    let limit = params.up_limit.clamp(UP_LIMITS[0], UP_LIMITS[1]).to_radians();
    let pivot = pose.transform_point3(level.pivot);
    let mut dir = soft_cap(pose.transform_vector3(level.axis).normalize(), rest, limit);
    // The pivot, the lens and the landing point are on one line, so the push is
    // worked out from the pivot.
    if params.forbidden_factor > 0.0
        && let Some(t) = plane_z(pivot, dir, staff.vane_centre.z)
    {
        let q = (pivot + dir * t - staff.vane_centre).xy();
        let radius = staff.vane_radius * params.forbidden_factor.clamp(1.0, 2.0);
        let pushed = push.apply(q, radius, params.push_rate, dt);
        dir = (staff.vane_centre + pushed.extend(0.0) - pivot).normalize();
    }
    Aim {
        lens: pivot + dir * level.lens_offset(),
        dir,
        axis: pose.inverse().transform_vector3(dir).normalize(),
        pitch: elevation(dir) - rest,
    }
}

struct Spark {
    at: Vec3,
    velocity: Vec3,
    age: f32,
    life: f32,
}

/// The sparks and the flare at the landing point.
pub struct Sparks {
    sparks: Vec<Spark>,
    rng: Rng,
    /// Sparks owed.
    due: f32,
}

impl Sparks {
    pub fn new(seed: u32) -> Self {
        Self {
            sparks: Vec::new(),
            rng: Rng::new(u64::from(seed) ^ 0x5fa2_0000_0000),
            due: 0.0,
        }
    }

    /// Move the sparks on, and throw new ones from `landing`, back toward where
    /// the beam came from.
    pub fn update(&mut self, landing: Option<Vec3>, dir: Vec3, dt: f32, impact: &Impact) {
        for s in &mut self.sparks {
            s.age += dt;
            s.velocity.y -= impact.spark_gravity * dt;
            s.at += s.velocity * dt;
        }
        self.sparks.retain(|s| s.age < s.life);
        let Some(at) = landing else { return };
        self.due = (self.due + impact.spark_rate.clamp(0.0, 1000.0) * dt).min(8.0);
        while self.due >= 1.0 && self.sparks.len() < MAX_SPARKS {
            self.due -= 1.0;
            let rng = &mut self.rng;
            let scatter = Vec3::new(rng.range(-1.0, 1.0), rng.range(-0.3, 1.0), rng.range(-1.0, 1.0));
            let velocity = (scatter - dir * 0.6).normalize_or_zero() * impact.spark_speed * rng.range(0.3, 1.0);
            self.sparks.push(Spark {
                at,
                velocity,
                age: 0.0,
                life: impact.spark_life.max(0.05) * rng.range(0.4, 1.0),
            });
        }
    }

    /// The sparks, as short streaks, and the flare: rays around the landing
    /// point, facing the camera.
    pub fn draw(&self, landing: Option<Vec3>, time: f32, impact: &Impact, out: &mut Vec<Segment>) {
        let forward = view_direction();
        let toward_camera = -forward * FLARE_LIFT;
        for s in &self.sparks {
            let head = s.at + toward_camera;
            let mut streak = Segment::new(head, head - s.velocity * impact.spark_streak, Material::Spark);
            streak.intensity = 1.0 - s.age / s.life;
            out.push(streak);
        }
        let Some(at) = landing else { return };
        let centre = at + toward_camera;
        let right = forward.cross(Vec3::Y).normalize();
        let up = right.cross(forward);
        let mut core = Segment::dot(centre, Material::Beam);
        core.width = impact.flare_core;
        out.push(core);
        // Each ray swivels and flickers out of step with the others.
        let rays = impact.flare_rays.min(64);
        let flicker_share = impact.flare_flicker.clamp(0.0, 1.0);
        for i in 0..rays {
            let phase = i as f32 * 2.4;
            let angle = i as f32 / rays as f32 * TAU + 0.15 * (time * 1.7 + phase).sin();
            let flicker = 1.0 - flicker_share + flicker_share * (time * 13.0 + phase * 3.0).sin();
            let length = impact.flare_size * flicker * if i % 2 == 0 { 1.0 } else { 0.55 };
            let ray = right * angle.cos() + up * angle.sin();
            let mut segment = Segment::new(centre + ray * length * 0.25, centre + ray * length, Material::Beam);
            segment.width = impact.flare_width;
            segment.intensity = impact.flare_intensity * flicker;
            out.push(segment);
        }
    }
}

/// The beam's two lines: the halo and, inside it, the core.
pub fn draw(from: Vec3, to: Vec3, out: &mut Vec<Segment>) {
    // Cut at both ends, so the wide halo doesn't end in a round blob.
    out.push(Segment::new(from, to, Material::BeamHalo).with_flags(lines::JOINT));
    out.push(Segment::new(from, to, Material::Beam));
}

#[cfg(test)]
mod tests {
    use glam::Affine3A;

    use super::*;
    use crate::params::Layout;
    use crate::scene::Scene;
    use crate::sim::tripod::{Plane, Tripod};

    fn close(a: Option<f32>, b: f32) {
        assert!(a.is_some_and(|a| (a - b).abs() < 1e-4), "{a:?} vs {b}");
    }

    #[test]
    fn ray_meets_each_shape() {
        let forward = Vec3::NEG_Z;
        close(disc(Vec3::ZERO, forward, Vec3::new(0.5, 0.0, -10.0), 1.0), 10.0);
        assert_eq!(disc(Vec3::ZERO, forward, Vec3::new(1.5, 0.0, -10.0), 1.0), None);
        close(cuboid(Vec3::ZERO, forward, (Vec3::new(-1.0, -1.0, -12.0), Vec3::new(1.0, 1.0, -10.0))), 10.0);
        assert_eq!(cuboid(Vec3::ZERO, forward, (Vec3::new(1.0, -1.0, -12.0), Vec3::new(2.0, 1.0, -10.0))), None);
        close(cylinder(Vec3::ZERO, forward, Vec3::new(0.0, -1.0, -10.0), 2.0, 0.5), 9.5);
        assert_eq!(cylinder(Vec3::Y * 2.0, forward, Vec3::new(0.0, -1.0, -10.0), 2.0, 0.5), None);
        // Halfway up a cone 4 high and 2 across its rim, its radius is 1.
        close(cone(Vec3::ZERO, forward, Vec3::new(0.0, -2.0, -10.0), 4.0, 2.0), 9.0);
        assert_eq!(cone(Vec3::Y * 2.5, forward, Vec3::new(0.0, -2.0, -10.0), 4.0, 2.0), None);
        // Straight down onto the cone's flank.
        close(cone(Vec3::new(1.0, 10.0, -10.0), Vec3::NEG_Y, Vec3::new(0.0, 0.0, -10.0), 4.0, 2.0), 8.0);
    }

    /// The aim with the never-hit circle on.
    fn guarded() -> params::Beam {
        params::Beam {
            forbidden_factor: 1.5,
            ..Default::default()
        }
    }

    struct Fixture {
        scene: Scene,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                scene: Scene::build(&Layout::default()),
            }
        }

        fn world(&self) -> World<'_> {
            World {
                ground: &self.scene.ground,
                staff: &self.scene.staff,
                trees: &self.scene.trees,
            }
        }

        /// The pose for a tripod whose feet are on the given plane.
        fn pose(&self, height: f32, slope: Vec2) -> Affine3A {
            let level = &self.scene.level;
            let heights = level.feet.map(|f| height + slope.x * f.x + slope.y * f.z);
            let mut tripod = Tripod::default();
            // No spring: far longer than it takes to settle.
            let params = params::Tripod {
                damping: 1.0,
                wobble_exaggeration: 1.0,
                ..Default::default()
            };
            for _ in 0..200 {
                tripod.update(level.feet, heights, 0.05, &params);
            }
            assert!((Plane::through(level.feet, heights).slope - slope).length() < 1e-4);
            tripod.pose(level.transform)
        }

        fn aim(&self, pose: Affine3A, push: &mut Push) -> Aim {
            aim(&self.scene.level, pose, &self.scene.staff, push, &guarded(), 1.0 / 60.0)
        }

        /// The aim once the never-hit push has caught up with this pose.
        fn settled(&self, pose: Affine3A, params: &params::Beam) -> Aim {
            let mut push = Push::default();
            let mut aim_once = || aim(&self.scene.level, pose, &self.scene.staff, &mut push, params, 1.0 / 60.0);
            for _ in 0..240 {
                aim_once();
            }
            aim_once()
        }

        /// How far from the mark's centre the beam crosses the mark's plane.
        fn miss(&self, a: &Aim) -> Option<f32> {
            let centre = self.scene.staff.vane_centre;
            plane_z(a.lens, a.dir, centre.z).map(|t| (a.lens + a.dir * t - centre).length())
        }

        fn radius(&self) -> f32 {
            self.scene.staff.vane_radius * guarded().forbidden_factor
        }
    }

    /// A tilt within ±`most`, mostly small, where the never-hit zone is.
    fn tilt(rng: &mut Rng, most: f32) -> Vec2 {
        let scale = most * rng.unit().powi(2);
        Vec2::new(rng.range(-scale, scale), rng.range(-scale, scale))
    }

    #[test]
    fn the_beam_never_lands_inside_the_forbidden_radius() {
        let f = Fixture::new();
        let level = &f.scene.level;
        let mut rng = Rng::new(77);
        let mut push = Push::default();
        let centre = f.scene.staff.vane_centre;
        for i in 0..100_000 {
            let slope = tilt(&mut rng, 0.2);
            let tilted = glam::Quat::from_rotation_arc(Vec3::Y, Plane { height: 0.0, slope }.normal());
            let at = Vec3::from(level.transform.translation) + Vec3::Y * rng.range(-1.5, 1.5);
            let a = f.aim(Affine3A::from_rotation_translation(tilted, at), &mut push);
            let miss = f.miss(&a).expect("the beam points across the lake");
            assert!(miss > f.radius() - 1e-3, "tilt {slope}: {miss}");
            // The cast itself, on some of them.
            if i % 50 == 0 {
                let p = f.world().cast(a.lens, a.dir).expect("it lands");
                if (p.z - centre.z).abs() < 0.5 {
                    assert!((p - centre).xy().length() > f.radius() - 0.05, "{p}");
                }
            }
        }
    }

    #[test]
    fn with_no_forbidden_circle_a_level_tripod_hits_the_mark() {
        let f = Fixture::new();
        let a = f.settled(f.scene.level.transform, &params::Beam::default());
        assert!(f.miss(&a).unwrap() < 1e-3);
        let p = f.world().cast(a.lens, a.dir).expect("it lands");
        assert!((p - f.scene.staff.vane_centre).length() < 0.05, "{p}");
    }

    #[test]
    fn a_small_change_of_tilt_is_a_small_change_of_aim() {
        let f = Fixture::new();
        // Along a path that wanders through the never-hit zone and out again,
        // at about the ice's pace.
        let mut push = Push::default();
        let mut last: Option<Vec3> = None;
        for i in 0..6000 {
            let t = i as f32 / 60.0;
            let slope = Vec2::new((t * 1.9).sin() * 0.012, (t * 2.3).sin() * 0.03 + (t * 0.37).sin() * 0.01);
            let a = f.aim(f.pose(0.0, slope), &mut push);
            if let Some(last) = last {
                // Under half a metre at the far shore per frame.
                assert!(a.dir.distance(last) < 0.008, "frame {i}: jumped {}", a.dir.distance(last));
            }
            last = Some(a.dir);
        }
    }

    #[test]
    fn a_miss_crossing_the_centre_keeps_its_push_direction() {
        let mut push = Push::default();
        let above = push.apply(Vec2::new(0.0, 0.01), 1.0, 4.0, 1.0 / 60.0);
        let below = push.apply(Vec2::new(0.0, -0.01), 1.0, 4.0, 1.0 / 60.0);
        assert!(above.distance(below) < 1e-3, "{above} {below}");
        // Held there long enough and far enough out, it comes round.
        let mut q = above;
        for _ in 0..120 {
            q = push.apply(Vec2::new(0.0, -0.9), 1.0, 4.0, 1.0 / 60.0);
        }
        assert!(q.distance(Vec2::new(0.0, -1.0)) < 1e-3, "{q}");
        // While it comes round, it stays on the edge.
        let mut push = Push::default();
        assert!((push.apply(Vec2::new(0.0, -3.0), 1.0, 4.0, 1.0 / 60.0).length() - 1.0).abs() < 1e-6);
        for _ in 0..120 {
            push.apply(Vec2::new(0.3, -2.0), 1.0, 4.0, 1.0 / 60.0);
        }
        // Outside the circle, once round, it changes nothing.
        let out = push.apply(Vec2::new(0.3, -2.0), 1.0, 4.0, 0.1);
        assert!(out.distance(Vec2::new(0.3, -2.0)) < 1e-3, "{out}");
    }

    #[test]
    fn a_low_beam_lands_on_the_snow_or_the_ice() {
        let f = Fixture::new();
        for pitch in [0.1, 0.15, 0.25] {
            let a = f.settled(f.pose(0.0, Vec2::new(0.0, pitch)), &params::Beam::default());
            assert!(a.dir.y < 0.0);
            let p = f.world().cast(a.lens, a.dir).expect("it lands");
            assert!((p.y - f.scene.ground.height(p.xz())).abs() < 0.05, "tilt {pitch}: {p}");
        }
        // Steeply down, it is the ice, short of the far shore.
        let a = f.settled(f.pose(0.0, Vec2::new(0.0, 0.25)), &params::Beam::default());
        let p = f.world().cast(a.lens, a.dir).unwrap();
        assert!(p.y.abs() < 1e-3 && f.scene.sdf.sample(p.xz()) < 0.0, "{p}");
    }

    #[test]
    fn no_tilt_sends_the_beam_over_the_backstop() {
        let f = Fixture::new();
        let limit = params::Beam { up_limit: 90.0, ..Default::default() };
        for pitch in [-0.01, -0.05, -0.1, -0.25] {
            for roll in [-0.25, 0.0, 0.25] {
                for height in [-1.5, 1.5] {
                    let pose = f.pose(height, Vec2::new(roll, pitch));
                    let a = f.settled(pose, &limit);
                    assert!(a.pitch < UP_LIMITS[1].to_radians() + 1e-3, "{}", a.pitch.to_degrees());
                    let hit = f.world().cast(a.lens, a.dir);
                    assert!(hit.is_some(), "tilt {roll} {pitch} at {height}: sky");
                    // Over bare slope too, without the trees.
                    let bare = World { trees: &[], ..f.world() };
                    assert!(bare.cast(a.lens, a.dir).is_some(), "tilt {roll} {pitch} at {height}: over the slope, {:?} {:?}", a.lens, a.dir);
                }
            }
        }
    }

    #[test]
    fn the_soft_cap_is_smooth_and_leaves_downward_aim_alone() {
        let at = |e: f32| {
            let d = soft_cap(Vec3::new(0.0, e.sin(), -e.cos()), 0.02, 0.05);
            d.y.asin()
        };
        assert!((at(-0.1) + 0.1).abs() < 1e-6);
        // Slope one where it starts, then flattening to the limit.
        assert!(((at(0.021) - at(0.019)) / 0.002 - 1.0).abs() < 0.01);
        assert!(at(1.0) <= 0.07 + 1e-6 && at(1.0) > 0.069);
        assert!(at(0.06) < 0.06 && at(0.08) > at(0.06));
    }
}
