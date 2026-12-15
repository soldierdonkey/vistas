//! One frame of the scene, independent of where it ends up: the window's
//! surface or the headless run's texture ([app-shell](../../docs/features/app-shell.md)).
//! The passes are those of the [frame pipeline](../../docs/architecture.md#frame-pipeline).

use std::f32::consts::TAU;

use glam::{Vec2, Vec3, Vec3Swizzles, Vec4};

use super::bloom::Bloom;
use super::composite::Composite;
use super::lines::{self, LineRenderer, Material, OccluderMesh, Segment};
use super::readback::{Readback, Reading, Stats};
use super::targets::Targets;
use crate::audio::{Strike, StrikeKind, Tip};
use crate::entry::EntryScreen;
use crate::input::Stirrer;
use crate::params::{self, Params, Tunables};
use crate::scene::camera::Camera;
use crate::scene::level::Level;
use crate::scene::target::Staff;
use crate::scene::trees::Tree;
use crate::scene::{GroundMap, Scene};
use crate::sim::beam::{self, Push, Sparks, World};
use crate::sim::cracks::{Cracks, Sound};
use crate::sim::ice::{Ice, MAX_KICKS, resolution};
use crate::sim::particles::{Particles, Sizes};
use crate::sim::rustle::{self, Rustle};
use crate::sim::tripod::Tripod;
use crate::sim::wind::{ImpulseRing, WindBinding, WindUniforms};

/// Pieces of the cursor ring.
const RING_PIECES: u32 = 48;
/// Height of the debug markers at the feet, in metres.
const MARKER_HEIGHT: f32 = 1.0;

/// The rectangle the lake textures and the heightfield cover.
fn lake_map(scene: &Scene) -> Vec4 {
    let sdf = &scene.sdf;
    Vec4::new(sdf.origin.x, sdf.origin.y, sdf.size.x, sdf.size.y)
}

/// No cracks yet, on the scene's lake.
fn cracks(scene: &Scene, seed: u32) -> Cracks {
    let stand = scene.level.transform.transform_point3(Vec3::ZERO).xz();
    Cracks::new(scene.sdf.clone(), stand, seed)
}

/// Seconds simulated. Summed in `f64`: an `f32` sum drifts, and after a few
/// days a frame's step would round away altogether. The sims and shaders get
/// `f32`, which is coarse by then (8 ms after a day) but keeps up with the sum.
#[derive(Default)]
struct Clock(f64);

impl Clock {
    fn advance(&mut self, dt: f32) {
        self.0 += f64::from(dt);
    }

    fn seconds(&self) -> f32 {
        self.0 as f32
    }
}

pub struct Renderer {
    targets: Targets,
    lines: LineRenderer,
    bloom: Bloom,
    composite: Composite,
    camera: Camera,
    /// The layout the scene was built from.
    params: Params,
    ground: GroundMap,
    wind: WindBinding,
    particles: Particles,
    ice: Ice,
    cracks: Cracks,
    readback: Readback,
    /// Where the tripod's feet rest.
    feet: [Vec3; 3],
    level: Level,
    staff: Staff,
    trees: Vec<Tree>,
    /// How those trees sway and shake, and the snow they shed.
    rustle: Rustle,
    tripod: Tripod,
    push: Push,
    sparks: Sparks,
    /// The one-off sounds of the ice and the trees not yet taken by the audio.
    strikes: Vec<Strike>,
    /// The arms growing this frame, for the audio.
    tips: Vec<Tip>,
    /// Debug builds: mark the read-back ice height at each foot.
    pub foot_markers: bool,
    stirrer: Stirrer,
    impulses: ImpulseRing,
    /// The wind's seed: `Params::seed`, or else `fallback_seed`.
    seed: u32,
    fallback_seed: u32,
    clock: Clock,
    /// Frames drawn, for the grain.
    frame: u32,
}

impl Renderer {
    /// `output_format` is the format of the views passed to `render`;
    /// `width` and `height` are in physical pixels. `fallback_seed` is the
    /// wind's seed when `params` doesn't set one.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        params: &Params,
        fallback_seed: u32,
    ) -> Self {
        let targets = Targets::new(device, width, height);
        let scene = Scene::build(&params.layout);
        let camera = Camera::new(
            scene.bounds,
            Vec2::new(targets.width as f32, targets.height as f32),
        );
        let seed = params.seed.unwrap_or(fallback_seed);
        log::info!("wind seed: {seed}");
        let wind = WindBinding::new(device, queue, &scene.ground);
        let ice = Ice::new(device, &wind, lake_map(&scene), &params.ice);
        let rustle = Rustle::new(device, queue, &wind, &scene.trees, seed);
        let lines = LineRenderer::new(device, queue, &scene, ice.height().0, rustle.view());
        let particles = Particles::new(device, &wind, &scene.ground, params, seed, ice.height());
        let readback = Readback::new(device, &wind, ice.height(), scene.feet);
        let cracks = cracks(&scene, seed);
        Self {
            ice,
            cracks,
            readback,
            feet: scene.feet,
            level: scene.level,
            staff: scene.staff,
            trees: scene.trees,
            rustle,
            tripod: Tripod::default(),
            push: Push::default(),
            sparks: Sparks::new(seed),
            strikes: Vec::new(),
            tips: Vec::new(),
            foot_markers: false,
            ground: scene.ground,
            wind,
            particles,
            stirrer: Stirrer::default(),
            impulses: ImpulseRing::default(),
            seed,
            fallback_seed,
            clock: Clock::default(),
            targets,
            lines,
            bloom: Bloom::new(device),
            composite: Composite::new(device, output_format),
            camera,
            params: params.clone(),
            frame: 0,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.targets.width, self.targets.height)
    }

    /// The bloom and the composite pick up the new targets in `render`.
    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if (width.max(1), height.max(1)) == self.size() {
            return;
        }
        self.targets = Targets::new(device, width, height);
        self.bloom.invalidate();
        self.camera
            .resize(Vec2::new(self.targets.width as f32, self.targets.height as f32));
    }

    /// The pointer jumped (a finger landed or lifted): don't read it as movement.
    pub fn reset_stir(&mut self) {
        self.stirrer.reset();
    }

    /// Rebuild whatever a change of `params` outdated.
    fn apply_params(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, params: &Params) {
        if *params == self.params {
            return;
        }
        let seed = params.seed.unwrap_or(self.fallback_seed);
        let seed_changed = seed != self.seed;
        if seed_changed {
            log::info!("wind seed: {seed}");
        }
        self.seed = seed;
        let layout_changed = params.layout != self.params.layout;
        let ice_changed = layout_changed || resolution(&params.ice) != self.ice.resolution();
        if ice_changed {
            // The ice starts again flat, and everything bound to it with it.
            let scene = Scene::build(&params.layout);
            if layout_changed {
                self.camera = Camera::new(scene.bounds, self.camera.viewport_px());
                self.wind = WindBinding::new(device, queue, &scene.ground);
                self.stirrer.reset();
            }
            self.ice = Ice::new(device, &self.wind, lake_map(&scene), &params.ice);
            self.rustle = Rustle::new(device, queue, &self.wind, &scene.trees, seed);
            self.lines.set_scene(device, queue, &scene, self.ice.height().0, self.rustle.view());
            self.readback = Readback::new(device, &self.wind, self.ice.height(), scene.feet);
            self.cracks = cracks(&scene, seed);
            self.feet = scene.feet;
            self.level = scene.level;
            self.staff = scene.staff;
            self.trees = scene.trees;
            // The ice is flat again, and so is the tripod.
            self.tripod = Tripod::default();
            self.ground = scene.ground;
        } else if seed_changed {
            self.cracks.reseed(seed);
        }
        if seed_changed {
            self.sparks = Sparks::new(seed);
        }
        if ice_changed || seed_changed || Sizes::new(params) != self.particles.sizes() {
            self.particles = Particles::new(device, &self.wind, &self.ground, params, seed, self.ice.height());
        }
        self.params = params.clone();
    }

    /// Step the simulation by `dt` seconds, draw one frame into `output` and
    /// submit it. `cursor_px` and `clicks_px` are in physical pixels from the top-left;
    /// `scale_factor` converts logical to physical pixels. `entry` is the entry
    /// screen, while any of it is left.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output: &wgpu::TextureView,
        cursor_px: Option<Vec2>,
        clicks_px: &[Vec2],
        scale_factor: f32,
        dt: f32,
        tunables: &Tunables,
        entry: Option<&EntryScreen>,
    ) {
        self.apply_params(device, queue, &tunables.params);
        let palette = &tunables.palette;
        let params = &self.params;
        let look = &palette.entry;
        self.camera.set_zoom(entry.map_or(1.0, |e| e.zoom(look)));
        let zoom = self.camera.px_per_metre() / scale_factor;
        let fit = (zoom / palette.full_width_zoom.max(1e-3)).clamp(0.3, 1.0);

        self.clock.advance(dt);
        let time = self.clock.seconds();
        let ground = &self.ground;
        let cursor = cursor_px.and_then(|c| {
            self.camera
                .unproject_to_surface(c, ground.top(), |p| ground.height(p))
        });
        self.stirrer
            .update(cursor.map(|p| p.xz()), dt, time, &params.stir, &mut self.impulses);
        self.wind
            .write(queue, &WindUniforms::new(params, self.seed, &self.impulses, self.wind.domain));
        self.particles.update(queue, dt, time, self.seed, params, palette);

        // A click on the ice cracks it; one off it rustles the trees near it.
        let mut rustled = Vec::new();
        for &px in clicks_px {
            let at = self.camera.unproject_to_surface(px, ground.top(), |p| ground.height(p));
            if at.is_some_and(|at| self.cracks.click(at.xz(), time, &params.ice)) {
                continue;
            }
            let reach = (params.rustle.radius * self.camera.px_per_metre())
                .max(params.rustle.min_radius * scale_factor);
            let picked = rustle::pick(&self.trees, &self.camera, px, reach);
            if picked.is_empty() {
                continue;
            }
            self.rustle.click(queue, &self.trees, &picked, time, &params.rustle);
            // Heard from the middle of the clump, as loud as its hardest shake.
            let weight: f32 = picked.iter().map(|p| p.1).sum();
            let centre = picked.iter().map(|&(i, w)| self.trees[i].base * w).sum::<Vec3>() / weight.max(1e-6);
            rustled.push((centre, picked.iter().map(|p| p.1).fold(0.0, f32::max)));
        }
        self.rustle.update(queue, dt, time, &params.rustle);
        self.cracks.update(time, &params.ice, &params.audio);
        let kicks = self.cracks.take_kicks(MAX_KICKS);
        self.ice.update(queue, dt, time, &params.ice, &kicks);
        // Heard from the tripod, and panned to where it shows on screen.
        let tripod = self.feet.iter().sum::<Vec3>() / 3.0;
        let view_proj = self.camera.view_proj();
        let heard = |at: glam::Vec2| {
            let pan = view_proj.project_point3(Vec3::new(at.x, 0.0, at.y)).x;
            (pan, at.distance(tripod.xz()))
        };
        for (at, hardest) in rustled {
            let (pan, distance) = heard(at.xz());
            let strength = 0.5 + 0.5 * hardest;
            self.strikes.push(Strike { kind: StrikeKind::Rustle, pan, distance, strength });
        }
        let strength = params.ice.crack_strength / params::Ice::default().crack_strength;
        self.strikes.extend(self.cracks.take_sounds().into_iter().map(|sound| {
            let (at, kind) = match sound {
                Sound::Groan { at, breaks } => (at, StrikeKind::Groan { breaks }),
                Sound::Snap { at } => (at, StrikeKind::Snap),
            };
            let (pan, distance) = heard(at);
            Strike { kind, pan, distance, strength }
        }));
        self.tips.clear();
        self.tips.extend(self.cracks.running(time, &params.ice).map(|arm| {
            let (pan, distance) = heard(arm.at);
            Tip {
                id: arm.id,
                pan,
                distance,
                speed: arm.speed,
                legs: arm.legs,
                spread: arm.spread,
                runs: arm.runs,
            }
        }));

        // The cursor's ring, over everything: snow drifts would hide parts of it,
        // and it can be outside the depth range fitted to the scene.
        let mut dynamic: Vec<Segment> = cursor.map_or_else(Vec::new, |centre| {
            let at = |i: u32| {
                let angle = i as f32 / RING_PIECES as f32 * TAU;
                let mut p = centre + Vec3::new(angle.cos(), 0.0, angle.sin()) * params.stir.radius;
                // Draped over the ground.
                p.y = ground.height(p.xz());
                p
            };
            (0..RING_PIECES)
                .map(|i| {
                    Segment::new(at(i), at(i + 1), Material::Cursor).with_flags(lines::OVERLAY | lines::JOINT)
                })
                .collect()
        });
        self.cracks.draw(time, palette, &params.ice, &mut dynamic);
        // The newest foot heights tilt the tripod, the tripod aims the beam.
        if let Some(reading) = self.readback.reading() {
            let feet = self.level.feet;
            self.tripod.update(feet, reading.feet, dt, &params.tripod);
        }
        let pose = self.tripod.pose(self.level.transform);
        let aim = beam::aim(&self.level, pose, &self.staff, &mut self.push, &params.beam, dt);
        let world = World {
            ground,
            staff: &self.staff,
            trees: &self.trees,
        };
        let landing = world.cast(aim.lens, aim.dir);
        let bubble = aim.pitch.to_degrees() * params.tripod.bubble_travel;
        let mut moving = OccluderMesh::default();
        self.level.draw(pose, aim.axis, bubble, &mut dynamic, &mut moving);
        self.lines.set_moving(device, queue, &moving);
        if let Some(to) = landing {
            beam::draw(aim.lens, to, &mut dynamic);
        }
        self.sparks.update(landing, aim.dir, dt, &palette.impact);
        self.sparks.draw(landing, time, &palette.impact, &mut dynamic);
        if self.foot_markers
            && let Some(reading) = self.readback.reading()
        {
            for (foot, height) in self.feet.into_iter().zip(reading.feet) {
                let at = foot + Vec3::Y * height;
                dynamic.push(Segment::new(at, at + Vec3::Y * MARKER_HEIGHT, Material::VaneRed).with_flags(lines::OVERLAY));
                dynamic.push(Segment::new(at - Vec3::X * 0.4, at + Vec3::X * 0.4, Material::VaneRed).with_flags(lines::OVERLAY));
            }
        }
        // Last, so it is over the scene.
        if let Some(entry) = entry {
            entry.draw(self.camera.viewport_px() / scale_factor, look, &mut dynamic);
        }
        self.lines.set_dynamic(device, queue, &dynamic);
        self.lines.update(
            queue,
            self.camera.view_proj(),
            self.camera.viewport_px(),
            scale_factor,
            fit,
            params.ice.line_lift,
            landing,
            entry.map_or(1.0, |e| e.scene_brightness(look)),
            Vec3::new(time, params.rustle.shake, params.rustle.shake_hz),
            palette,
        );
        if self.bloom.prepare(device, queue, &self.targets, &palette.bloom) {
            self.composite.bind(device, &self.targets, self.bloom.output());
        }
        self.composite
            .update(queue, palette, self.bloom.level_count(), self.frame);
        self.frame = self.frame.wrapping_add(1);

        let mut encoder = device.create_command_encoder(&Default::default());
        self.particles.dispatch(&mut encoder, &self.wind);
        self.ice.dispatch(&mut encoder, &self.wind);
        self.readback.dispatch(queue, &mut encoder, &self.wind, time);
        self.rustle.dispatch(&mut encoder, &self.wind, time);
        self.lines.draw(&mut encoder, &self.targets, self.particles.segments(), self.rustle.segments(time));
        self.bloom.draw(&mut encoder);
        self.composite.draw(&mut encoder, output);
        queue.submit([encoder.finish()]);
        self.readback.collect(device);
    }

    /// Seconds simulated.
    pub fn seconds(&self) -> f32 {
        self.clock.seconds()
    }

    /// The arms growing in the last frame, as the ear gets them.
    pub fn tips(&self) -> &[Tip] {
        &self.tips
    }

    /// The one-off sounds of the ice and the trees since the last call.
    pub fn take_strikes(&mut self) -> Vec<Strike> {
        std::mem::take(&mut self.strikes)
    }

    /// The newest ice heights and wind speed to reach the CPU.
    pub fn reading(&self) -> Option<Reading> {
        self.readback.reading()
    }

    /// How the readback has kept up since the last call.
    pub fn take_readback_stats(&mut self) -> Stats {
        self.readback.take_stats()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::context::{self, GpuError};

    /// A buffer's contents, copied back to the CPU by `copy`.
    fn read(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: u64,
        copy: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::Buffer),
    ) -> Vec<u8> {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("soak readback"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        copy(&mut encoder, &buffer);
        queue.submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        buffer.get_mapped_range(..).expect("range").to_vec()
    }

    /// An hour of frames, stirred and clicked: nothing turns into NaN, grows
    /// without limit or drifts. Takes minutes, so it is run by hand:
    /// `cargo test --release soak -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn an_hour_long_soak() {
        const MINUTE: u32 = 60 * 60;
        let instance = context::new_instance(crate::platform::BACKENDS);
        let (device, queue) = match pollster::block_on(context::request_device(&instance, None)) {
            Ok((_, device, queue)) => (device, queue),
            Err(GpuError::NoAdapter(e)) => return eprintln!("skipping: no GPU adapter ({e})"),
            Err(e) => panic!("{e}"),
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let (width, height) = (640, 400);
        let output = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("soak output"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = output.create_view(&Default::default());
        let tunables = Tunables::default();
        let mut renderer = Renderer::new(&device, &queue, format, width, height, &tunables.params, 1);
        // Per five minutes: the wind's mean speed, and the ice's highest point.
        let (mut winds, mut peaks) = (Vec::new(), Vec::new());
        let (mut wind, mut peak) = (0.0, 0.0f32);
        for frame in 1..=60 * MINUTE {
            let t = frame as f32 / 60.0;
            let cursor = Vec2::new(320.0 + 200.0 * (t * 0.7).sin(), 250.0 + 90.0 * (t * 1.1).cos());
            let clicks: &[Vec2] = match frame % 1200 {
                0 => &[Vec2::new(380.0, 260.0)],
                600 => &[Vec2::new(200.0, 130.0)],
                _ => &[],
            };
            renderer.render(&device, &queue, &view, Some(cursor), clicks, 1.0, 1.0 / 60.0, &tunables, None);
            renderer.take_strikes();
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            if let Some(r) = renderer.reading() {
                assert!(r.wind.is_finite() && r.feet.iter().all(|f| f.is_finite()), "frame {frame}: {r:?}");
                wind += f64::from(r.wind);
            }
            if frame % MINUTE != 0 {
                continue;
            }

            let ice = renderer.ice.state_texture();
            let side = ice.width();
            let state = read(&device, &queue, u64::from(side * side) * 16, |encoder, buffer| {
                encoder.copy_texture_to_buffer(
                    ice.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(side * 16),
                            rows_per_image: Some(side),
                        },
                    },
                    ice.size(),
                );
            });
            let state: Vec<f32> = bytemuck::pod_collect_to_vec(&state);
            assert!(state.iter().all(|v| v.is_finite()), "frame {frame}: the ice has a NaN");
            let heights = state.chunks_exact(4).map(|texel| texel[0]);
            let highest = heights.clone().fold(0.0f32, |m, h| m.max(h.abs()));
            let mean = heights.map(f64::from).sum::<f64>() / f64::from(side * side);
            peak = peak.max(highest);

            let trails = renderer.particles.segments().0;
            let bytes = read(&device, &queue, trails.size(), |encoder, buffer| {
                encoder.copy_buffer_to_buffer(trails, 0, buffer, 0, trails.size());
            });
            let segments: Vec<Segment> = bytemuck::pod_collect_to_vec(&bytes);
            assert!(
                segments.iter().all(|s| s.a.iter().chain(&s.b).all(|v| v.is_finite())),
                "frame {frame}: a trail has a NaN"
            );

            if frame % (5 * MINUTE) == 0 {
                let rss = std::process::Command::new("ps")
                    .args(["-o", "rss=", "-p", &std::process::id().to_string()])
                    .output()
                    .expect("ps");
                winds.push(wind / f64::from(5 * MINUTE));
                peaks.push(peak);
                eprintln!(
                    "min {}: wind {:.2} m/s, ice highest {peak:.3} mean {mean:.4}, rss {} kB",
                    frame / MINUTE,
                    winds[winds.len() - 1],
                    String::from_utf8_lossy(&rss.stdout).trim(),
                );
                (wind, peak) = (0.0, 0.0);
            }
        }
        // The last quarter hour looks like the first.
        let early = |v: &[f32]| v[..3].iter().copied().fold(0.0, f32::max);
        assert!(early(&peaks[9..]) < 2.0 * early(&peaks), "the ice grew: {peaks:?}");
        let average = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let ratio = average(&winds[9..]) / average(&winds[..3]);
        assert!((0.7..1.4).contains(&ratio), "the wind drifted: {winds:?}");
    }

    #[test]
    fn the_clock_still_advances_after_a_week() {
        let week = 7.0 * 24.0 * 3600.0;
        let mut clock = Clock(week);
        for _ in 0..60 * 60 {
            clock.advance(1.0 / 60.0);
        }
        // A minute of frames is a minute, to well within a frame.
        assert!((clock.0 - week - 60.0).abs() < 1e-3, "{}", clock.0 - week);
        assert!((clock.seconds() - week as f32 - 60.0).abs() < 0.1);
    }
}
