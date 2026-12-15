//! The particles that show the wind ([wind](../../docs/features/wind.md)): their
//! buffers, and the compute pass that advects them and writes their trails as
//! line segments (`shaders/particles.wgsl`).

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec4};
use wgpu::util::DeviceExt;

use super::wind::WindBinding;
use crate::gpu::lines::{self, Material, Segment};
use crate::params::{Palette, Params};
use crate::scene::{GroundMap, Rng};

const WORKGROUP_SIZE: u32 = 64;
/// Kind of a particle that skims the snow and ice.
const SKIMMING: u32 = 1;

/// Must match `Particle` in `particles.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Particle {
    pos: [f32; 3],
    age: f32,
    life: f32,
    kind: u32,
    pad: [u32; 2],
}

/// Must match `ParticleUniforms` in `particles.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ParticleUniforms {
    domain: Vec4,
    step: Vec4,
    life: Vec4,
    shape: Vec4,
    counts: [u32; 4],
    extra: [u32; 4],
    lake_map: Vec4,
}

/// What the buffers are built from: a change to any of these reallocates them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sizes {
    pub count: u32,
    pub trail_length: u32,
}

impl Sizes {
    /// Clamped, so a hand-edited file can't exceed WebGPU's buffer limits.
    pub fn new(params: &Params) -> Self {
        Self {
            count: params.particles.count.min(32_768),
            trail_length: params.particles.trail_length.clamp(2, 64),
        }
    }

    pub fn segments(&self) -> u32 {
        self.count * (self.trail_length - 1)
    }
}

pub struct Particles {
    pipeline: wgpu::ComputePipeline,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    segments: wgpu::Buffer,
    sizes: Sizes,
    /// The ground rectangle: min and max as (x, z).
    domain: Vec4,
    lake_map: Vec4,
    /// The trail ring's newest slot, and the time since it moved on.
    head: u32,
    since_head: f32,
    frame: u32,
}

/// Random starting particles, spread over the whole ground with random ages,
/// and their trails, each collapsed to its particle's position.
fn initial(params: &Params, sizes: Sizes, ground: &GroundMap, seed: u32) -> (Vec<Particle>, Vec<[f32; 4]>) {
    let p = &params.particles;
    let mut rng = Rng::new(u64::from(seed) ^ 0x57a2_7000_0000);
    let (min, max) = (ground.origin, ground.origin + ground.size);
    let mut particles = Vec::with_capacity(sizes.count as usize);
    let mut trails = Vec::with_capacity((sizes.count * sizes.trail_length) as usize);
    for _ in 0..sizes.count {
        let xz = Vec2::new(rng.range(min.x, max.x), rng.range(min.y, max.y));
        let skimming = rng.unit() < p.skim_share;
        let h = rng.unit();
        let y = ground.height(xz) + p.skim_height + if skimming { 0.0 } else { h * h * p.height };
        let life = p.lifetime * rng.range(0.6, 1.4);
        let pos = [xz.x, y, xz.y];
        particles.push(Particle {
            pos,
            age: rng.unit() * life,
            life,
            kind: if skimming { SKIMMING } else { 0 },
            pad: [0; 2],
        });
        trails.extend(std::iter::repeat_n([pos[0], pos[1], pos[2], 1.0], sizes.trail_length as usize));
    }
    (particles, trails)
}

impl Particles {
    pub fn new(
        device: &wgpu::Device,
        wind: &WindBinding,
        ground: &GroundMap,
        params: &Params,
        seed: u32,
        // The ice's drawn height and the rectangle it covers.
        ice: (&wgpu::TextureView, Vec4),
    ) -> Self {
        let sizes = Sizes::new(params);
        let (particles, trails) = initial(params, sizes, ground, seed);

        let storage = |label, contents: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage: wgpu::BufferUsages::STORAGE,
            })
        };
        // Bindings can't be empty, so zero particles still get one slot.
        let particle_buffer = if particles.is_empty() {
            storage("particles", &[0; size_of::<Particle>()])
        } else {
            storage("particles", bytemuck::cast_slice(&particles))
        };
        let trail_buffer = if trails.is_empty() {
            storage("trails", &[0; 16])
        } else {
            storage("trails", bytemuck::cast_slice(&trails))
        };
        let segments = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("trail segments"),
            size: u64::from(sizes.segments().max(1)) * size_of::<Segment>() as u64,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::VERTEX
                // For the soak test to read back.
                | if cfg!(test) { wgpu::BufferUsages::COPY_SRC } else { wgpu::BufferUsages::empty() },
            mapped_at_creation: false,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particle uniforms"),
            size: size_of::<ParticleUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let buffer = |ty| wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let read_write = buffer(wgpu::BufferBindingType::Storage { read_only: false });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particles"),
            entries: &[
                entry(0, buffer(wgpu::BufferBindingType::Uniform)),
                entry(1, read_write),
                entry(2, read_write),
                entry(3, read_write),
                entry(
                    4,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("particles"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: particle_buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: trail_buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: segments.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(ice.0) },
            ],
        });

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("particles"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("../../shaders/common.wgsl"), include_str!("../../shaders/lake.wgsl"), include_str!("../../shaders/segment.wgsl"), include_str!("../../shaders/particles.wgsl")).into(),
            ),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("particles"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("particles"),
                bind_group_layouts: &[Some(&wind.layout), Some(&layout)],
                immediate_size: 0,
            })),
            module: &module,
            entry_point: Some("advect"),
            compilation_options: Default::default(),
            cache: None,
        });

        let max = ground.origin + ground.size;
        Self {
            pipeline,
            uniforms,
            bind_group,
            segments,
            sizes,
            lake_map: ice.1,
            domain: Vec4::new(ground.origin.x, ground.origin.y, max.x, max.y),
            head: 0,
            since_head: 0.0,
            frame: 0,
        }
    }

    pub fn sizes(&self) -> Sizes {
        self.sizes
    }

    /// The trails, as line-renderer instances.
    pub fn segments(&self) -> (&wgpu::Buffer, u32) {
        (&self.segments, self.sizes.segments())
    }

    /// Advance the trail ring and upload this step's uniforms.
    pub fn update(&mut self, queue: &wgpu::Queue, dt: f32, time: f32, seed: u32, params: &Params, palette: &Palette) {
        let p = &params.particles;
        self.since_head += dt;
        let interval = p.trail_interval.max(1e-3);
        if self.since_head >= interval {
            self.since_head = (self.since_head - interval).min(interval);
            self.head = (self.head + 1) % self.sizes.trail_length;
        }
        self.frame = self.frame.wrapping_add(1);
        let uniforms = ParticleUniforms {
            domain: self.domain,
            step: Vec4::new(dt, time, p.height, p.edge_fade),
            life: Vec4::new(p.lifetime.max(0.1), p.fade, palette.trail.fade, palette.trail.gust_glow),
            shape: Vec4::new(p.skim_height, p.skim_hop, p.skim_share, params.particles.ice_hop),
            counts: [self.sizes.count, self.sizes.trail_length, self.head, self.frame],
            extra: [seed, Material::Particle as u32, lines::JOINT, 0],
            lake_map: self.lake_map,
        };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));
    }

    /// Advect and write the trails; before the line pass in the same encoder.
    pub fn dispatch(&self, encoder: &mut wgpu::CommandEncoder, wind: &WindBinding) {
        if self.sizes.count == 0 {
            return;
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("particles"),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &wind.bind_group, &[]);
        pass.set_bind_group(1, &self.bind_group, &[]);
        pass.dispatch_workgroups(self.sizes.count.div_ceil(WORKGROUP_SIZE), 1, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_the_wgsl() {
        assert_eq!(size_of::<Particle>(), 32);
        assert_eq!(size_of::<ParticleUniforms>(), 7 * 16);
    }

    #[test]
    fn hand_edited_sizes_are_clamped() {
        let mut params = Params::default();
        params.particles.count = u32::MAX;
        params.particles.trail_length = 0;
        let sizes = Sizes::new(&params);
        assert_eq!((sizes.count, sizes.trail_length), (32_768, 2));
    }
}
