//! The fixed isometric orthographic camera ([app-shell](../../docs/features/app-shell.md)).
//!
//! World axes: right-handed, Y up, the ground (ice) plane is `y = 0`. The camera
//! looks down along `(1, -1, -1)`, which puts world +X (the wind) bottom-left →
//! top-right on screen and world −Z (toward the far shore) bottom-right → top-left.
//!
//! The camera never moves. On resize it re-fits its orthographic extent so the
//! whole scene bounds stay visible at any aspect ratio; black fills the slack.

use glam::camera::rh::{proj::directx, view};
use glam::{Mat4, Vec2, Vec3, Vec3Swizzles};

/// An axis-aligned box in world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    pub fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }

    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    pub fn corners(&self) -> [Vec3; 8] {
        let (a, b) = (self.min, self.max);
        [
            Vec3::new(a.x, a.y, a.z),
            Vec3::new(b.x, a.y, a.z),
            Vec3::new(a.x, b.y, a.z),
            Vec3::new(b.x, b.y, a.z),
            Vec3::new(a.x, a.y, b.z),
            Vec3::new(b.x, a.y, b.z),
            Vec3::new(a.x, b.y, b.z),
            Vec3::new(b.x, b.y, b.z),
        ]
    }
}

/// Direction the camera looks in: true isometric, so its pitch below the
/// horizon is `asin(1/√3)` ≈ 35.26° (decisions: Q13).
pub fn view_direction() -> Vec3 {
    Vec3::new(1.0, -1.0, -1.0).normalize()
}

#[derive(Clone, Debug)]
pub struct Camera {
    bounds: Aabb,
    viewport_px: Vec2,
    px_per_metre: f32,
    /// 1 is the fitted, locked view; more is closer (the entry screen).
    zoom: f32,
    view_proj: Mat4,
    inv_view_proj: Mat4,
}

impl Camera {
    /// A camera framing `bounds` in a viewport of `viewport_px` physical pixels.
    pub fn new(bounds: Aabb, viewport_px: Vec2) -> Self {
        let mut camera = Self {
            bounds,
            viewport_px: Vec2::ONE,
            px_per_metre: 1.0,
            zoom: 1.0,
            view_proj: Mat4::IDENTITY,
            inv_view_proj: Mat4::IDENTITY,
        };
        camera.resize(viewport_px);
        camera
    }

    /// Re-fit the orthographic extent to the scene bounds for a new viewport.
    pub fn resize(&mut self, viewport_px: Vec2) {
        self.viewport_px = viewport_px.max(Vec2::ONE);
        let aspect = self.viewport_px.x / self.viewport_px.y;

        let center = self.bounds.center();
        let radius = (self.bounds.max - self.bounds.min).length() * 0.5;
        let forward = view_direction();
        // Back the eye off far enough that the whole box is in front of it.
        let distance = radius * 2.0 + 1.0;
        let eye = center - forward * distance;
        let view = view::look_to_mat4(eye, forward, Vec3::Y);

        // The box's extent in view space.
        let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        for corner in self.bounds.corners() {
            let v = view.transform_point3(corner);
            lo = lo.min(v);
            hi = hi.max(v);
        }
        let mid = (lo.xy() + hi.xy()) * 0.5;
        let half = ((hi.xy() - lo.xy()) * 0.5).max(Vec2::splat(f32::EPSILON));

        // Grow whichever half-extent has slack so the box fits at this aspect.
        let half = if half.x / half.y > aspect {
            Vec2::new(half.x, half.x / aspect)
        } else {
            Vec2::new(half.y * aspect, half.y)
        };

        self.px_per_metre = self.viewport_px.y / (2.0 * half.y);

        // View space looks down −Z, so depth runs from −hi.z (nearest) to −lo.z.
        let near = -hi.z - 1.0;
        let far = -lo.z + 1.0;
        // WebGPU's NDC: depth 0..1, Y up.
        let proj = directx::orthographic(
            mid.x - half.x,
            mid.x + half.x,
            mid.y - half.y,
            mid.y + half.y,
            near,
            far,
        );

        // Scaling the clip space about its centre magnifies the fitted view.
        let zoom = Mat4::from_scale(Vec3::new(self.zoom, self.zoom, 1.0));
        self.px_per_metre *= self.zoom;
        self.view_proj = zoom * proj * view;
        self.inv_view_proj = self.view_proj.inverse();
    }

    /// Magnify the fitted view about its centre; 1 restores it.
    pub fn set_zoom(&mut self, zoom: f32) {
        if zoom != self.zoom {
            self.zoom = zoom;
            self.resize(self.viewport_px);
        }
    }

    pub fn view_proj(&self) -> Mat4 {
        self.view_proj
    }

    pub fn viewport_px(&self) -> Vec2 {
        self.viewport_px
    }

    /// Physical pixels per metre across the screen.
    pub fn px_per_metre(&self) -> f32 {
        self.px_per_metre
    }

    /// Where a world point lands, in physical pixels from the top-left corner.
    pub fn project(&self, world: Vec3) -> Vec2 {
        let ndc = self.view_proj.project_point3(world);
        Vec2::new((ndc.x + 1.0) * 0.5, (1.0 - ndc.y) * 0.5) * self.viewport_px
    }

    /// The point on the ground plane (`y = 0`) under a cursor position given in
    /// physical pixels from the top-left corner.
    ///
    /// Every pixel of an orthographic camera is a parallel ray, so this is an
    /// exact ray–plane intersection. The isometric view direction is never
    /// parallel to the ground, so it only fails on a degenerate matrix.
    pub fn unproject_to_ground(&self, cursor_px: Vec2) -> Option<Vec3> {
        let uv = cursor_px / self.viewport_px;
        let ndc = Vec2::new(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
        let near = self.inv_view_proj.project_point3(ndc.extend(0.0));
        let far = self.inv_view_proj.project_point3(ndc.extend(1.0));
        let dir = far - near;
        if dir.y.abs() < f32::EPSILON {
            return None;
        }
        let t = -near.y / dir.y;
        let mut hit = near + dir * t;
        hit.y = 0.0;
        hit.is_finite().then_some(hit)
    }

    /// The point under the cursor on a surface `height(x, z)` above the ground
    /// plane, nowhere higher than `top`: where the pixel's ray first meets it.
    pub fn unproject_to_surface(&self, cursor_px: Vec2, top: f32, height: impl Fn(Vec2) -> f32) -> Option<Vec3> {
        let flat = self.unproject_to_ground(cursor_px)?;
        let forward = view_direction();
        // `s` metres back up the ray from where it meets `y = 0`.
        let at = |s: f32| flat - forward * s;
        let under = |p: Vec3| p.y <= height(p.xz());
        let far = top.max(0.0) / -forward.y;
        let steps = (far / SURFACE_STEP).ceil() as u32;
        let mut clear = far;
        for i in (0..steps).rev() {
            let s = far * i as f32 / steps as f32;
            if under(at(s)) {
                // Bisect between the last clear point and this one.
                let mut inside = s;
                for _ in 0..16 {
                    let mid = 0.5 * (clear + inside);
                    if under(at(mid)) {
                        inside = mid;
                    } else {
                        clear = mid;
                    }
                }
                return Some(at(inside));
            }
            clear = s;
        }
        Some(flat)
    }
}

/// Stride of the march along the cursor's ray, in metres.
const SURFACE_STEP: f32 = 0.5;

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds() -> Aabb {
        Aabb::new(Vec3::new(-40.0, 0.0, -60.0), Vec3::new(40.0, 12.0, 20.0))
    }

    const VIEWPORTS: [Vec2; 5] = [
        Vec2::new(1920.0, 1080.0),
        Vec2::new(1080.0, 1920.0),
        Vec2::new(800.0, 800.0),
        Vec2::new(3840.0, 1200.0),
        Vec2::new(300.0, 1400.0),
    ];

    #[test]
    fn pitch_is_true_isometric() {
        let pitch = (-view_direction().y).asin().to_degrees();
        assert!((pitch - 35.264).abs() < 0.01, "pitch {pitch}");
    }

    #[test]
    fn axes_land_where_the_composition_needs_them() {
        let cam = Camera::new(bounds(), Vec2::new(1600.0, 900.0));
        let o = cam.project(Vec3::ZERO);
        // Screen y grows downward.
        let wind = cam.project(Vec3::X) - o;
        assert!(wind.x > 0.0 && wind.y < 0.0, "+X should go up-right, got {wind}");
        let far_shore = cam.project(-Vec3::Z) - o;
        assert!(far_shore.x < 0.0 && far_shore.y < 0.0, "−Z should go up-left, got {far_shore}");
        let up = cam.project(Vec3::Y) - o;
        assert!(up.x.abs() < 1e-3 && up.y < 0.0, "+Y should go straight up, got {up}");
    }

    #[test]
    fn fit_keeps_every_corner_on_screen_and_is_tight() {
        for vp in VIEWPORTS {
            let cam = Camera::new(bounds(), vp);
            let (mut lo, mut hi) = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
            for corner in bounds().corners() {
                let ndc = cam.view_proj().project_point3(corner);
                assert!(ndc.x.abs() <= 1.0 + 1e-4 && ndc.y.abs() <= 1.0 + 1e-4, "{vp}: {ndc}");
                assert!((0.0..=1.0).contains(&ndc.z), "{vp}: depth {}", ndc.z);
                lo = lo.min(ndc.truncate());
                hi = hi.max(ndc.truncate());
            }
            // Centred, and touching the edges along at least one axis: no crop, no extra margin.
            assert!(((lo + hi) * 0.5).abs().max_element() < 1e-4, "{vp}: off centre");
            let touches_x = (lo.x + 1.0).abs() < 1e-4 && (hi.x - 1.0).abs() < 1e-4;
            let touches_y = (lo.y + 1.0).abs() < 1e-4 && (hi.y - 1.0).abs() < 1e-4;
            assert!(touches_x || touches_y, "{vp}: not tight ({lo}, {hi})");
        }
    }

    #[test]
    fn zoom_magnifies_about_the_centre_and_restores() {
        let mut cam = Camera::new(bounds(), Vec2::new(1280.0, 720.0));
        let p = Vec3::new(13.5, 0.0, -7.25);
        let (before, scale) = (cam.project(p), cam.px_per_metre());
        let centre = Vec2::new(640.0, 360.0);
        cam.set_zoom(1.5);
        assert!((cam.project(p) - (centre + (before - centre) * 1.5)).length() < 1e-2);
        assert!((cam.px_per_metre() - scale * 1.5).abs() < 1e-3);
        cam.set_zoom(1.0);
        assert_eq!((cam.project(p), cam.px_per_metre()), (before, scale));
    }

    #[test]
    fn world_units_are_square_on_screen() {
        // The same world length along X and along −Z covers the same pixels.
        for vp in VIEWPORTS {
            let cam = Camera::new(bounds(), vp);
            let o = cam.project(Vec3::ZERO);
            let x = (cam.project(Vec3::X * 10.0) - o).length();
            let z = (cam.project(Vec3::Z * 10.0) - o).length();
            assert!((x - z).abs() < 1e-3 * x, "{vp}: {x} vs {z}");
        }
    }

    #[test]
    fn unproject_inverts_project_on_the_ground() {
        for vp in VIEWPORTS {
            let cam = Camera::new(bounds(), vp);
            for p in [
                Vec3::ZERO,
                Vec3::new(-40.0, 0.0, -60.0),
                Vec3::new(40.0, 0.0, 20.0),
                Vec3::new(13.5, 0.0, -7.25),
                // Off the scene bounds but still on the plane.
                Vec3::new(120.0, 0.0, 90.0),
            ] {
                let px = cam.project(p);
                let back = cam.unproject_to_ground(px).expect("ray hits the ground");
                assert!((back - p).length() < 1e-2, "{vp}: {p} → {px} → {back}");
                assert_eq!(back.y, 0.0);
            }
        }
    }

    #[test]
    fn unproject_to_surface_hits_the_slope() {
        let cam = Camera::new(bounds(), Vec2::new(1280.0, 720.0));
        // A hillside rising toward −Z from z = 0, at most 20 m up.
        let slope = |p: Vec2| (-p.y * 0.8).clamp(0.0, 20.0);
        for p in [Vec3::new(3.0, 8.0, -10.0), Vec3::new(-12.0, 16.0, -20.0), Vec3::new(5.0, 0.0, 9.0)] {
            let px = cam.project(p);
            let hit = cam.unproject_to_surface(px, 20.0, slope).unwrap();
            assert!((hit - p).length() < 1e-2, "{p} → {hit}");
        }
    }

    #[test]
    fn unprojected_point_is_under_the_cursor() {
        let cam = Camera::new(bounds(), Vec2::new(1280.0, 720.0));
        for px in [Vec2::ZERO, Vec2::new(640.0, 360.0), Vec2::new(1279.0, 3.0)] {
            let hit = cam.unproject_to_ground(px).unwrap();
            assert!((cam.project(hit) - px).length() < 1e-2, "{px} → {hit}");
        }
    }
}
