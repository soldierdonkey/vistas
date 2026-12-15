//! The ice ([ice](../../docs/features/ice.md)): the heightfield's GPU passes
//! (`shaders/ice.wgsl`) and the static pressure ridges. The cracks are in
//! `cracks.rs`.

use std::f32::consts::TAU;

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3, Vec4};

use super::wind::WindBinding;
use crate::gpu::lines::{self, Material, Segment};
use crate::params::{self, Layout};
use crate::scene::Rng;
use crate::scene::lake::Sdf;

const WORKGROUP_SIZE: u32 = 8;
// What is tuned is in `params::Ice`. The numbers below keep the simulation
// stable and keep the static features out of the way.

/// Most timesteps one frame runs; a longer frame slows the ice down instead.
const MAX_SUBSTEPS: u32 = 8;
/// Share of the stability limit the wave speed may use.
const COURANT: f32 = 0.8;
/// Most kicks the ice takes in one frame; the rest wait for the next.
pub const MAX_KICKS: usize = 4;

/// Ridges and natural cracks stay this far to each side of the beam's path (x = 0).
const BEAM_CLEARANCE: f32 = 4.0;
/// ...and this far from the tripod.
const TRIPOD_CLEARANCE: f32 = 7.0;
/// ...and this far inside the shoreline. Clicked cracks stop here too.
pub(super) const SHORE_CLEARANCE: f32 = 2.5;

/// Longest straight piece a crack is drawn with, so it bends with the ice.
pub(super) const DRAW_STEP: f32 = 0.8;

/// Whether `p` keeps clear of the beam's path, the tripod and the shore:
/// where ridges and natural cracks may go.
pub(super) fn clear(sdf: &Sdf, tripod: Vec2, p: Vec2) -> bool {
    sdf.sample(p) < -SHORE_CLEARANCE && p.x.abs() > BEAM_CLEARANCE && p.distance(tripod) > TRIPOD_CLEARANCE
}

/// The static pressure ridges, in world space at flat-ice height. The same
/// every launch: they use the scenery's seed (decisions: Q6).
#[derive(Debug, Default)]
pub struct Features {
    /// Each ridge's foot and its jagged crest.
    pub ridges: Vec<[Vec<Vec3>; 2]>,
}

impl Features {
    pub fn generate(layout: &Layout, sdf: &Sdf, tripod: Vec2) -> Self {
        let clear = |p: Vec2| clear(sdf, tripod, p);
        let half = Vec2::new(layout.lake_width, layout.lake_length) * 0.5;
        // A wandering path of `steps` pieces from a random clear spot.
        let walk = |rng: &mut Rng, steps: usize, length: f32, jitter: f32| {
            let start = (0..100)
                .map(|_| Vec2::new(rng.range(-half.x, half.x), rng.range(-half.y, half.y)))
                .find(|&p| clear(p))?;
            let mut heading = rng.range(0.0, TAU);
            let mut path = vec![start];
            let mut p = start;
            for _ in 0..steps {
                heading += rng.range(-0.25, 0.25);
                let angle = heading + rng.range(-jitter, jitter);
                p += Vec2::from_angle(angle) * length * rng.range(0.6, 1.4);
                if !clear(p) {
                    break;
                }
                path.push(p);
            }
            Some(path)
        };
        // The shape of the ridges: how long, jagged and tall.
        // Long enough to read as a line; a few tries each.
        let line = |rng: &mut Rng, steps, length, jitter| {
            (0..12).find_map(|_| walk(rng, steps, length, jitter).filter(|p| p.len() > steps / 2))
        };
        let flat = |p: Vec2, y: f32| Vec3::new(p.x, y, p.y);

        let mut rng = Rng::new(0x1d9e);
        let ridges = (0..layout.ridge_count)
            .filter_map(|_| {
                let foot = line(&mut rng, 14, 1.2, 0.35)?;
                // Broken slabs: the crest zigzags over the foot.
                let crest = foot
                    .iter()
                    .enumerate()
                    .map(|(i, &p)| {
                        let end = i == 0 || i + 1 == foot.len();
                        let peak = if i % 2 == 0 { rng.range(0.1, 0.25) } else { rng.range(0.4, 0.8) };
                        flat(p, if end { 0.0 } else { peak })
                    })
                    .collect();
                Some([foot.iter().map(|&p| flat(p, 0.0)).collect(), crest])
            })
            .collect();

        Self { ridges }
    }

    pub fn draw_ridges(&self, out: &mut Vec<Segment>) {
        for [foot, crest] in &self.ridges {
            polyline(foot, Material::Ridge, 0.6, out);
            polyline(crest, Material::Ridge, 1.0, out);
        }
    }
}

/// The path's segments, each cut short enough to bend with the ice.
pub fn polyline(path: &[Vec3], material: Material, intensity: f32, out: &mut Vec<Segment>) {
    for pair in path.windows(2) {
        let n = (pair[0].distance(pair[1]) / DRAW_STEP).ceil().max(1.0) as u32;
        for k in 0..n {
            let at = |k: u32| pair[0].lerp(pair[1], k as f32 / n as f32);
            let mut segment = Segment::new(at(k), at(k + 1), material).with_flags(lines::JOINT);
            segment.intensity = intensity;
            out.push(segment);
        }
    }
}

/// A push on the heightfield: a ring of downward speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kick {
    /// Where, as world (X, Z).
    pub at: Vec2,
    /// Of `crack_strength`: 1 for a crack's start, `tip_kick` for a tip setting off.
    pub share: f32,
    /// Of `crack_radius`.
    pub ring: f32,
}

impl Kick {
    /// xy where; z the ring's radius, m; w the speed it adds, m/s. As `kicks` in `ice.wgsl`.
    fn packed(&self, params: &params::Ice) -> Vec4 {
        Vec4::new(
            self.at.x,
            self.at.y,
            params.crack_radius * self.ring,
            params.crack_strength * self.share,
        )
    }
}

/// How many whole timesteps fit in the time gathered in `left`, and keep the rest.
pub fn substeps(left: &mut f32, dt: f32, step: f32) -> u32 {
    *left += dt.max(0.0);
    // A hair of slack, so rounding can't turn 2 + 2 into 1 + 3.
    let n = ((*left / step) + 1e-3).floor().max(0.0) as u32;
    *left = (*left - n as f32 * step).max(0.0);
    n.min(MAX_SUBSTEPS)
}

/// Must match `IceUniforms` in `ice.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct IceUniforms {
    lake_map: Vec4,
    wave: Vec4,
    force: Vec4,
    draw: Vec4,
    kicks: [Vec4; MAX_KICKS],
}

/// The heightfield's cells each way.
pub fn resolution(params: &params::Ice) -> u32 {
    (params.resolution.clamp(32, 512) / 2) * 2
}

/// The fixed timestep, kept sane.
fn timestep(params: &params::Ice) -> f32 {
    params.step.clamp(1.0 / 960.0, 1.0 / 30.0)
}

fn uniforms(params: &params::Ice, lake_map: Vec4, time: f32, frame_dt: f32, kicks: &[Kick]) -> IceUniforms {
    let dt = timestep(params);
    let cell = Vec2::new(lake_map.z, lake_map.w) / resolution(params) as f32;
    let inverse = (cell * cell).recip();
    let stiffness = params.stiffness.clamp(0.0, 1.0 / (dt * dt));
    // The explicit step is stable while dt² (4c² Σ1/cell² + stiffness) < 4.
    let limit = COURANT / (dt * (inverse.x + inverse.y).sqrt());
    let speed = params.wave_speed.clamp(0.0, limit);
    let viscosity = params.viscosity.clamp(0.0, COURANT / (2.0 * dt * (inverse.x + inverse.y)));
    let blend = 1.0 - (-frame_dt / params.mean_time.max(0.1)).exp();
    let kicks = &kicks[..kicks.len().min(MAX_KICKS)];
    let mut packed = [Vec4::ZERO; MAX_KICKS];
    for (slot, kick) in packed.iter_mut().zip(kicks) {
        *slot = kick.packed(params);
    }
    IceUniforms {
        lake_map,
        wave: Vec4::new(dt, speed, params.damping.max(0.0), viscosity),
        force: Vec4::new(stiffness, params.pressure, blend, time),
        draw: Vec4::new(
            params.exaggeration.max(0.0),
            params.max_height.clamp(0.0, 10.0),
            kicks.len() as f32,
            params.ring_width.max(0.05),
        ),
        kicks: packed,
    }
}

pub struct Ice {
    force: wgpu::ComputePipeline,
    step: wgpu::ComputePipeline,
    kick: wgpu::ComputePipeline,
    publish: wgpu::ComputePipeline,
    uniforms: wgpu::Buffer,
    /// `bind_groups[i]` reads state `i` and writes the other.
    bind_groups: [wgpu::BindGroup; 2],
    /// The state texture holding the latest step.
    current: usize,
    #[cfg(test)]
    states: [wgpu::Texture; 2],
    height: wgpu::TextureView,
    /// The rectangle covered: xy the corner, zw the size (world X, Z).
    lake_map: Vec4,
    resolution: u32,
    /// Time not yet stepped.
    left: f32,
    /// What this frame's dispatch has to run.
    substeps: u32,
    kicked: bool,
}

impl Ice {
    /// The texture holding the latest step.
    #[cfg(test)]
    pub(crate) fn state_texture(&self) -> &wgpu::Texture {
        &self.states[self.current]
    }

    /// A flat, still heightfield over the lake's rectangle.
    pub fn new(device: &wgpu::Device, wind: &WindBinding, lake_map: Vec4, params: &params::Ice) -> Self {
        let resolution = resolution(params);
        let texture = |label, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: resolution,
                    height: resolution,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING;
        let state = || texture("ice state", wgpu::TextureFormat::Rgba32Float, usage | wgpu::TextureUsages::COPY_SRC);
        let states = [state(), state()];
        let views = [states[0].create_view(&Default::default()), states[1].create_view(&Default::default())];
        let height = texture("ice height", wgpu::TextureFormat::R32Float, usage).create_view(&Default::default());

        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let uniforms = buffer(
            "ice uniforms",
            size_of::<IceUniforms>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let pressure = buffer(
            "ice pressure",
            u64::from(resolution / 2).pow(2) * size_of::<[f32; 2]>() as u64,
            wgpu::BufferUsages::STORAGE,
        );

        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let buffer_type = |ty| wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let storage = |format| wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format,
            view_dimension: wgpu::TextureViewDimension::D2,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ice"),
            entries: &[
                entry(0, buffer_type(wgpu::BufferBindingType::Uniform)),
                entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(2, storage(wgpu::TextureFormat::Rgba32Float)),
                entry(3, buffer_type(wgpu::BufferBindingType::Storage { read_only: false })),
                entry(4, storage(wgpu::TextureFormat::R32Float)),
            ],
        });
        let bind_groups = [0, 1].map(|from: usize| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ice"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[from]) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&views[1 - from]) },
                    wgpu::BindGroupEntry { binding: 3, resource: pressure.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&height) },
                ],
            })
        });

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ice"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("../../shaders/common.wgsl"), include_str!("../../shaders/ice.wgsl")).into(),
            ),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ice"),
            bind_group_layouts: &[Some(&wind.layout), Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };

        Self {
            force: pipeline("force"),
            step: pipeline("step"),
            kick: pipeline("kick"),
            publish: pipeline("publish"),
            uniforms,
            bind_groups,
            current: 0,
            #[cfg(test)]
            states,
            height,
            lake_map,
            resolution,
            left: 0.0,
            substeps: 0,
            kicked: false,
        }
    }

    /// The drawn height, and the rectangle it covers.
    pub fn height(&self) -> (&wgpu::TextureView, Vec4) {
        (&self.height, self.lake_map)
    }

    pub fn resolution(&self) -> u32 {
        self.resolution
    }

    /// Upload this frame's uniforms. `kicks` are this frame's, at most `MAX_KICKS`.
    pub fn update(&mut self, queue: &wgpu::Queue, dt: f32, time: f32, params: &params::Ice, kicks: &[Kick]) {
        self.substeps = substeps(&mut self.left, dt, timestep(params));
        self.kicked = !kicks.is_empty();
        let u = uniforms(params, self.lake_map, time, dt, kicks);
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));
    }

    /// Force, step and publish; after the particles in the same encoder.
    pub fn dispatch(&mut self, encoder: &mut wgpu::CommandEncoder, wind: &WindBinding) {
        let groups = |cells: u32| cells.div_ceil(WORKGROUP_SIZE);
        let (full, half) = (groups(self.resolution), groups(self.resolution / 2));
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("ice"),
            ..Default::default()
        });
        pass.set_bind_group(0, &wind.bind_group, &[]);
        pass.set_bind_group(1, &self.bind_groups[self.current], &[]);
        pass.set_pipeline(&self.force);
        pass.dispatch_workgroups(half, half, 1);
        let kick = std::mem::take(&mut self.kicked).then_some(&self.kick);
        for pipeline in kick.into_iter().chain(std::iter::repeat_n(&self.step, self.substeps as usize)) {
            pass.set_bind_group(1, &self.bind_groups[self.current], &[]);
            pass.set_pipeline(pipeline);
            pass.dispatch_workgroups(full, full, 1);
            self.current = 1 - self.current;
        }
        pass.set_bind_group(1, &self.bind_groups[self.current], &[]);
        pass.set_pipeline(&self.publish);
        pass.dispatch_workgroups(full, full, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::GroundMap;
    use crate::scene::lake::Lake;

    #[test]
    fn substeps_keep_up_with_the_clock() {
        let step = 1.0 / 120.0;
        let mut left = 0.0;
        for _ in 0..600 {
            assert_eq!(substeps(&mut left, 1.0 / 60.0, step), 2);
        }
        // At 144 Hz they alternate, and none of the time is lost.
        let mut left = 0.0;
        let n: u32 = (0..1440).map(|_| substeps(&mut left, 1.0 / 144.0, step)).sum();
        assert!((1199..=1200).contains(&n), "{n}");
        // A long frame is cut short.
        assert_eq!(substeps(&mut 0.0, 1.0, step), MAX_SUBSTEPS);
    }

    #[test]
    fn ridges_are_fixed_and_keep_clear() {
        let layout = Layout::default();
        let lake = Lake::new(&layout);
        let tripod = Vec2::new(0.0, lake.near_shore_z - layout.tripod_inset);
        let a = Features::generate(&layout, &lake.sdf, tripod);
        let b = Features::generate(&layout, &lake.sdf, tripod);
        assert_eq!(a.ridges, b.ridges);
        assert!(a.ridges.len() >= 2, "{}", a.ridges.len());
        for p in a.ridges.iter().flat_map(|r| &r[0]) {
            assert!(clear(&lake.sdf, tripod, Vec2::new(p.x, p.z)), "{p}");
        }
    }

    #[test]
    fn uniforms_match_the_wgsl_size() {
        assert_eq!(size_of::<IceUniforms>(), (4 + MAX_KICKS) * 16);
    }

    /// A round lake of radius 12 m in a square 40 m across.
    fn pond() -> GroundMap {
        let (n, side) = (81u32, 40.0);
        let texels = (0..n * n)
            .map(|i| {
                let p = Vec2::new((i % n) as f32, (i / n) as f32) * 0.5 - side * 0.5;
                [0.0, p.length() - 12.0, 0.0, 0.0]
            })
            .collect();
        GroundMap {
            origin: Vec2::splat(-side * 0.5),
            size: Vec2::splat(side),
            width: n,
            depth: n,
            texels,
        }
    }

    /// Run `frames` of 1/60 s on the GPU and return the simulated heights, row
    /// by row, after each frame listed in `look`. `None` without an adapter.
    fn simulate(
        params: &params::Ice,
        wind: &params::Wind,
        kicks: &[Vec2],
        look: &[u32],
    ) -> Option<Vec<Vec<f32>>> {
        use crate::gpu::context::{self, GpuError};
        use crate::sim::wind::{ImpulseRing, WindUniforms};

        let instance = context::new_instance(crate::platform::BACKENDS);
        let (_, device, queue) = match pollster::block_on(context::request_device(&instance, None)) {
            Ok(gpu) => gpu,
            Err(GpuError::NoAdapter(e)) => {
                eprintln!("skipping: no GPU adapter ({e})");
                return None;
            }
            Err(e) => panic!("{e}"),
        };
        let binding = WindBinding::new(&device, &queue, &pond());
        let all = params::Params {
            wind: *wind,
            ..Default::default()
        };
        let mut ice = Ice::new(&device, &binding, binding.domain_rect(), params);
        let n = ice.resolution;
        // 16 bytes a texel, rows padded to 256.
        let row = (n * 16).div_ceil(256) * 256;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * n),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut out = Vec::new();
        for frame in 1..=*look.last().unwrap() {
            let time = frame as f32 / 60.0;
            binding.write(&queue, &WindUniforms::new(&all, 7, &ImpulseRing::default(), binding.domain));
            let now: Vec<Kick> = kicks
                .iter()
                .filter(|_| frame == 1)
                .map(|&at| Kick { at, share: 1.0, ring: 1.0 })
                .collect();
            ice.update(&queue, 1.0 / 60.0, time, params, &now);
            let mut encoder = device.create_command_encoder(&Default::default());
            ice.dispatch(&mut encoder, &binding);
            if look.contains(&frame) {
                encoder.copy_texture_to_buffer(
                    ice.states[ice.current].as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &buffer,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(row),
                            rows_per_image: Some(n),
                        },
                    },
                    ice.states[0].size(),
                );
            }
            queue.submit([encoder.finish()]);
            if look.contains(&frame) {
                buffer.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
                device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                let mapped = buffer.get_mapped_range(..).expect("mapped");
                let heights = mapped
                    .chunks_exact(row as usize)
                    .flat_map(|line| bytemuck::cast_slice::<u8, [f32; 4]>(&line[..n as usize * 16]))
                    .map(|texel| texel[0])
                    .collect();
                drop(mapped);
                buffer.unmap();
                out.push(heights);
            }
        }
        Some(out)
    }

    /// Each cell's distance from the centre of the pond.
    fn radii(n: usize) -> Vec<f32> {
        (0..n * n)
            .map(|i| ((Vec2::new((i % n) as f32, (i / n) as f32) + 0.5) / n as f32 * 40.0 - 20.0).length())
            .collect()
    }

    fn small() -> params::Ice {
        params::Ice {
            resolution: 128,
            ..Default::default()
        }
    }

    #[test]
    fn an_impulse_spreads_and_decays_and_the_shore_holds() {
        let params = params::Ice {
            pressure: 0.0,
            crack_radius: 1.0,
            ..small()
        };
        let Some(frames) = simulate(&params, &Default::default(), &[Vec2::ZERO], &[6, 60, 600]) else {
            return;
        };
        let radii = radii(128);
        let peak = |h: &[f32], lo: f32, hi: f32| {
            h.iter()
                .zip(&radii)
                .filter(|(_, r)| (lo..hi).contains(r))
                .fold(0.0f32, |m, (v, _)| m.max(v.abs()))
        };
        let (early, later, late) = (&frames[0], &frames[1], &frames[2]);
        assert!(peak(early, 0.0, 3.0) > 0.01);
        assert!(peak(early, 7.0, 12.0) < 1e-4, "arrived at once: {}", peak(early, 7.0, 12.0));
        assert!(peak(later, 6.0, 10.0) > 1e-3, "didn't spread: {}", peak(later, 6.0, 10.0));
        assert!(peak(late, 0.0, 12.0) < 0.2 * peak(early, 0.0, 12.0), "didn't decay");
        for h in &frames {
            assert_eq!(peak(h, 12.01, 30.0), 0.0, "moved off the lake");
        }
    }

    #[test]
    fn every_kick_of_a_frame_lands() {
        let params = params::Ice {
            pressure: 0.0,
            crack_radius: 1.0,
            ..small()
        };
        let spots = [Vec2::new(-6.0, 0.0), Vec2::new(6.0, 0.0), Vec2::new(0.0, -6.0), Vec2::new(0.0, 6.0)];
        let Some(frames) = simulate(&params, &Default::default(), &spots, &[2]) else { return };
        let n = 128;
        let height = |p: Vec2| {
            let cell = ((p + 20.0) / 40.0 * n as f32).as_uvec2();
            frames[0][(cell.y * n + cell.x) as usize]
        };
        // Each ring dips around its own kick, and the centre between them is still.
        for spot in spots {
            let ring = (0..8).map(|i| height(spot + Vec2::from_angle(i as f32 * 0.785) * 1.0)).sum::<f32>() / 8.0;
            assert!(ring < -1e-3, "no dip at {spot}: {ring}");
        }
        assert!(height(Vec2::ZERO).abs() < 1e-4, "{}", height(Vec2::ZERO));
    }

    #[test]
    fn the_strongest_forcing_stays_bounded() {
        // Values a hand-edited file might hold.
        let params = params::Ice {
            pressure: 0.1,
            wave_speed: 1000.0,
            viscosity: 100.0,
            stiffness: 1e9,
            damping: 0.0,
            ..small()
        };
        let wind = params::Wind {
            speed: 60.0,
            gust_strength: 3.0,
            turbulence: 2.0,
            ..Default::default()
        };
        let Some(frames) = simulate(&params, &wind, &[], &[300, 600]) else { return };
        let limit = params.max_height / params.exaggeration;
        assert!(frames.iter().flatten().all(|h| h.is_finite() && h.abs() <= limit * 1.0001));
    }

    #[test]
    fn the_wind_moves_the_ice_within_bounds() {
        let params = small();
        let Some(frames) = simulate(&params, &Default::default(), &[], &[900]) else { return };
        let peak = frames[0].iter().fold(0.0f32, |m, h| m.max(h.abs())) * params.exaggeration;
        println!("peak drawn height {peak} m");
        assert!(peak > 0.05 && peak < 0.8 * params.max_height, "{peak}");
    }
}
