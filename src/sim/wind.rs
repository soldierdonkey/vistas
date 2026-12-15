//! The wind's CPU side ([wind](../../docs/features/wind.md)): the uniforms of
//! the field in `shaders/common.wgsl`, and the ring of stir impulses. The field
//! itself exists only in WGSL.

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec4};
use wgpu::util::DeviceExt;

use crate::params::Params;
use crate::scene::GroundMap;

pub const IMPULSE_SLOTS: usize = 32;

/// One stir impulse. Must match `Impulse` in `common.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Impulse {
    /// xy: where on the ground (world X, Z); zw: added velocity at its centre.
    pub at_push: Vec4,
    /// x: the time it was dropped, in seconds.
    pub born: Vec4,
}

/// The stir impulses: a fixed ring that recycles the oldest slot.
#[derive(Clone, Debug, Default)]
pub struct ImpulseRing {
    slots: [Impulse; IMPULSE_SLOTS],
    next: usize,
}

impl ImpulseRing {
    pub fn push(&mut self, at: Vec2, push: Vec2, born: f32) {
        self.slots[self.next] = Impulse {
            at_push: Vec4::new(at.x, at.y, push.x, push.y),
            born: Vec4::new(born, 0.0, 0.0, 0.0),
        };
        self.next = (self.next + 1) % IMPULSE_SLOTS;
    }

    pub fn slots(&self) -> &[Impulse; IMPULSE_SLOTS] {
        &self.slots
    }
}

/// Must match `WindUniforms` in `common.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct WindUniforms {
    base: Vec4,
    turbulence: Vec4,
    gust: Vec4,
    stir: Vec4,
    stir_shape: Vec4,
    seed: [u32; 4],
    domain: Vec4,
    terrain: Vec4,
    impulses: [Impulse; IMPULSE_SLOTS],
}

impl WindUniforms {
    /// `domain` is the ground rectangle, min and max as (x, z).
    pub fn new(params: &Params, seed: u32, ring: &ImpulseRing, domain: Vec4) -> Self {
        let (w, s) = (&params.wind, &params.stir);
        let dir = Vec2::from(w.direction).normalize_or(Vec2::X);
        Self {
            base: Vec4::new(dir.x, dir.y, w.speed.max(0.0), 0.0),
            turbulence: Vec4::new(w.turbulence, w.turbulence_size, w.turbulence_change, w.turbulence_vertical),
            gust: Vec4::new(w.gust_strength, w.gust_size, w.gust_speed, 0.0),
            stir: Vec4::new(s.cap, s.radius, s.decay, s.spread),
            stir_shape: Vec4::new(s.height, s.scatter.clamp(0.0, 1.0), 0.0, 0.0),
            seed: [seed, 0, 0, 0],
            domain,
            terrain: Vec4::new(w.terrain_reach, w.canopy_drag, w.canopy_eddies, w.canopy_eddy_size),
            impulses: *ring.slots(),
        }
    }
}

/// The uniform buffer, the ground map and their bind group, group 0 of every shader that
/// includes `common.wgsl`.
pub struct WindBinding {
    buffer: wgpu::Buffer,
    /// The ground map's rectangle: min and max as (x, z).
    pub domain: Vec4,
    pub layout: wgpu::BindGroupLayout,
    pub bind_group: wgpu::BindGroup,
}

impl WindBinding {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, ground: &GroundMap) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wind"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("ground map"),
                size: wgpu::Extent3d {
                    width: ground.width,
                    height: ground.depth,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            bytemuck::cast_slice(&ground.texels),
        );
        let view = texture.create_view(&Default::default());
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wind uniforms"),
            size: size_of::<WindUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wind"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        let max = ground.origin + ground.size;
        Self {
            buffer,
            domain: Vec4::new(ground.origin.x, ground.origin.y, max.x, max.y),
            layout,
            bind_group,
        }
    }

    /// The ground map's rectangle as the corner and size, as (x, z).
    #[cfg(test)]
    pub fn domain_rect(&self) -> Vec4 {
        let d = self.domain;
        Vec4::new(d.x, d.y, d.z - d.x, d.w - d.y)
    }

    pub fn write(&self, queue: &wgpu::Queue, uniforms: &WindUniforms) {
        queue.write_buffer(&self.buffer, 0, bytemuck::bytes_of(uniforms));
    }
}

/// A seed for a run that didn't ask for one.
pub fn random_seed() -> u32 {
    let nanos = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    // SplitMix64's finisher, so nearby times give unrelated seeds.
    let mut z = nanos.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (z ^ (z >> 31)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_recycles_the_oldest_slot() {
        let mut ring = ImpulseRing::default();
        for i in 0..IMPULSE_SLOTS + 3 {
            ring.push(Vec2::new(i as f32, 0.0), Vec2::X, i as f32);
        }
        let born: Vec<f32> = ring.slots().iter().map(|s| s.born.x).collect();
        assert_eq!(&born[..4], &[32.0, 33.0, 34.0, 3.0]);
        assert_eq!(born.iter().copied().fold(f32::INFINITY, f32::min), 3.0);
    }

    #[test]
    fn uniforms_match_the_wgsl_layout() {
        assert_eq!(size_of::<Impulse>(), 32);
        assert_eq!(size_of::<WindUniforms>(), 8 * 16 + IMPULSE_SLOTS * 32);
        assert_eq!(std::mem::offset_of!(WindUniforms, seed), 80);
        assert_eq!(std::mem::offset_of!(WindUniforms, impulses), 128);
        // Uniform buffers need 16-byte multiples.
        assert_eq!(size_of::<WindUniforms>() % 16, 0);
    }

    /// Runs `wind_autonomous` and `wind` from `common.wgsl` at `points`, on the
    /// GPU. `None` when this machine has no adapter.
    fn sample(uniforms: &WindUniforms, ground: &GroundMap, t: f32, points: &[[f32; 4]]) -> Option<Vec<[Vec4; 2]>> {
        use crate::gpu::context::{self, GpuError};

        const PROBE: &str = "
            @group(1) @binding(0) var<storage, read> points: array<vec4<f32>>;
            @group(1) @binding(1) var<storage, read_write> out: array<vec4<f32>>;
            @compute @workgroup_size(64)
            fn probe(@builtin(global_invocation_id) id: vec3<u32>) {
                let i = id.x;
                if (i >= arrayLength(&points)) { return; }
                let p = points[i];
                out[2u * i] = vec4<f32>(wind_autonomous(p.xyz, p.w), 0.0);
                out[2u * i + 1u] = vec4<f32>(wind(p.xyz, p.w), 0.0);
            }";

        let instance = context::new_instance(crate::platform::BACKENDS);
        let (_, device, queue) = match pollster::block_on(context::request_device(&instance, None)) {
            Ok(gpu) => gpu,
            Err(GpuError::NoAdapter(e)) => {
                eprintln!("skipping: no GPU adapter ({e})");
                return None;
            }
            Err(e) => panic!("{e}"),
        };
        let points: Vec<[f32; 4]> = points.iter().map(|p| [p[0], p[1], p[2], t]).collect();
        let binding = WindBinding::new(&device, &queue, ground);
        let mut uniforms = *uniforms;
        uniforms.domain = binding.domain;
        binding.write(&queue, &uniforms);
        let source = format!("{}{PROBE}", include_str!("../../shaders/common.wgsl"));
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wind probe"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[storage(0, true), storage(1, false)],
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(&binding.layout), Some(&layout)],
                immediate_size: 0,
            })),
            module: &module,
            entry_point: Some("probe"),
            compilation_options: Default::default(),
            cache: None,
        });
        let size = (points.len() * 2 * size_of::<Vec4>()) as u64;
        let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&points),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let output = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
        let readback = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: input.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: output.as_entire_binding() },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &binding.bind_group, &[]);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups(points.len().div_ceil(64) as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, size);
        queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let mapped = readback.get_mapped_range(..).expect("mapped");
        let values: &[Vec4] = bytemuck::cast_slice(&mapped);
        Some(values.chunks_exact(2).map(|v| [v[0], v[1]]).collect())
    }

    /// A plane 40 m square, `rise` metres up per metre toward −Z, with trees of
    /// `trees.0` metres and density `trees.1` all over.
    fn ground(rise: f32, trees: (f32, f32)) -> GroundMap {
        let (n, side) = (41u32, 40.0);
        let texels = (0..n * n)
            .map(|i| [rise * (side * 0.5 - (i / n) as f32), 1.0, trees.0, trees.1])
            .collect();
        GroundMap {
            origin: Vec2::splat(-side * 0.5),
            size: Vec2::splat(side),
            width: n,
            depth: n,
            texels,
        }
    }

    fn flat() -> GroundMap {
        ground(0.0, (0.0, 0.0))
    }

    #[test]
    fn the_wind_follows_the_slope_and_slows_in_the_trees() {
        let params = Params::default();
        let uniforms = WindUniforms::new(&params, 7, &ImpulseRing::default(), Vec4::ZERO);
        // 2 m above the ground on the lines z = -4 and z = 4.
        let at = |rise: f32| -> Vec<[f32; 4]> {
            (-8..=8)
                .flat_map(|x| [-4.0, 4.0].map(|z| [x as f32, rise * -z + 2.0, z, 0.0]))
                .collect()
        };
        let mean = |samples: Vec<[Vec4; 2]>| samples.iter().map(|[a, _]| *a).sum::<Vec4>() / samples.len() as f32;
        let t = 12.0;
        let Some(open) = sample(&uniforms, &flat(), t, &at(0.0)) else { return };
        let slope = sample(&uniforms, &ground(0.5, (0.0, 0.0)), t, &at(0.5)).unwrap();
        // The base flow heads toward +Z, which is downhill here.
        for [v, _] in &slope {
            let grade = -0.5 * v.z;
            assert!((v.y - grade).abs() < 1.5, "{v} leaves the slope");
        }
        let (open, slope) = (mean(open), mean(slope));
        assert!(slope.y < open.y - 0.3 * params.wind.speed * 0.5, "{open} vs {slope}");

        let wooded = mean(sample(&uniforms, &ground(0.0, (8.0, 1.0)), t, &at(0.0)).unwrap());
        let speed = |v: Vec4| Vec2::new(v.x, v.z).length();
        assert!(speed(wooded) < 0.6 * speed(open), "{wooded} vs {open}");
        // Above the treetops it blows as in the open.
        let over = sample(&uniforms, &ground(0.0, (1.0, 1.0)), t, &at(0.0)).unwrap();
        assert_eq!(mean(over), open);
    }

    /// Points on a grid over the lake, at a few heights.
    fn points() -> Vec<[f32; 4]> {
        let mut points = Vec::new();
        for x in -5..=5 {
            for z in -5..=5 {
                for y in [0.0, 1.0, 4.0] {
                    points.push([x as f32 * 2.0, y, z as f32 * 2.0, 0.0]);
                }
            }
        }
        points
    }

    #[test]
    fn stirring_is_capped_and_never_calms_the_wind() {
        let params = Params::default();
        let cap = params.stir.cap;
        let downwind = Vec2::from(params.wind.direction).normalize();
        let t = 12.0;
        // Hard pushes all over the sampled patch: against, with and across the wind.
        for push_dir in [-downwind, downwind, downwind.perp()] {
            let mut ring = ImpulseRing::default();
            for i in 0..IMPULSE_SLOTS {
                let at = Vec2::new((i % 6) as f32 * 4.0 - 10.0, (i / 6) as f32 * 4.0 - 10.0);
                ring.push(at, push_dir * 100.0, t - 0.1);
            }
            let Some(samples) = sample(&WindUniforms::new(&params, 7, &ring, Vec4::ZERO), &flat(), t, &points()) else {
                return;
            };
            let mut stirred = 0;
            for [auto, total] in samples {
                let (auto, total) = (auto.truncate(), total.truncate());
                let added = (total - auto).length();
                assert!(added <= cap * auto.length() + 1e-3, "over the cap: {added} on {}", auto.length());
                assert!(total.length() >= auto.length() - 1e-3, "calmed: {auto} → {total}");
                stirred += usize::from(added > 0.1 * auto.length());
            }
            assert!(stirred > 100, "{push_dir}: only {stirred} points felt it");
        }
    }

    #[test]
    fn the_wind_blows_downwind_and_follows_the_seed() {
        let params = Params::default();
        let ring = ImpulseRing::default();
        let mean = |seed, t| {
            let samples = sample(&WindUniforms::new(&params, seed, &ring, Vec4::ZERO), &flat(), t, &points())?;
            // With no impulses, `wind` is the autonomous wind.
            assert!(samples.iter().all(|[a, w]| a == w));
            Some(samples.iter().map(|[a, _]| *a).collect::<Vec<_>>())
        };
        let Some(a) = mean(1, 3.0) else { return };
        let mut sum = Vec4::ZERO;
        for t in 0..8 {
            sum += mean(1, t as f32 * 5.0).unwrap().iter().sum::<Vec4>() / a.len() as f32;
        }
        let avg = sum / 8.0;
        assert!(avg.x > 0.3 * params.wind.speed && avg.z > 0.3 * params.wind.speed, "{avg}");
        assert_eq!(a, mean(1, 3.0).unwrap(), "same seed, same wind");
        assert_ne!(a, mean(2, 3.0).unwrap(), "another seed, another wind");
    }
}
