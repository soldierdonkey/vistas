//! Bloom (pass 3, [post-processing](../../docs/features/post-processing.md)):
//! a dual-filter mip chain. The HDR target is downsampled level by level, each
//! half the size of the one before, then upsampled back up, each level added
//! into the next larger one. Level 0 ends up holding the sum, which the
//! composite adds to the scene.
//!
//! The chain is rebuilt whenever the target size, `Bloom::levels` or
//! `Bloom::resolution_scale` change, so the web build can scale it down at
//! runtime.

use bytemuck::{Pod, Zeroable};
use glam::Vec4;

use super::targets::{HDR_FORMAT, Targets};
use crate::params;

/// What the chain was last built for.
#[derive(Clone, Copy, PartialEq)]
struct Key {
    width: u32,
    height: u32,
    levels: u32,
    resolution_scale: f32,
}

/// Must match `Uniforms` in `bloom.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    /// x: upsample radius in source texels.
    params: Vec4,
}

struct Level {
    view: wgpu::TextureView,
    /// Reads the level above (or the HDR target) to fill this one.
    down: wgpu::BindGroup,
    /// Reads this level, to add it into the level below. Unused for level 0.
    up: wgpu::BindGroup,
}

pub struct Bloom {
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    levels: Vec<Level>,
    key: Option<Key>,
}

impl Bloom {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bloom"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/bloom.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bloom"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |label, entry_point, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry_point),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: HDR_FORMAT,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let additive = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let down = pipeline("bloom down", "fs_down", None);
        let up = pipeline(
            "bloom up",
            "fs_up",
            Some(wgpu::BlendState {
                color: additive,
                alpha: additive,
            }),
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("bloom"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bloom uniforms"),
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            down,
            up,
            layout,
            sampler,
            uniforms,
            levels: Vec::new(),
            key: None,
        }
    }

    /// The level sizes for a target of `width`×`height`: the first is
    /// `resolution_scale` of the target, each next one half the one before,
    /// stopping before a level would be under 2 pixels on a side.
    fn level_sizes(width: u32, height: u32, settings: &params::Bloom) -> Vec<(u32, u32)> {
        let scale = settings.resolution_scale.clamp(0.01, 1.0);
        let mut size = (
            ((width as f32 * scale).round() as u32).max(1),
            ((height as f32 * scale).round() as u32).max(1),
        );
        let mut sizes = vec![size];
        while sizes.len() < settings.levels.max(1) as usize && size.0 >= 4 && size.1 >= 4 {
            size = (size.0 / 2, size.1 / 2);
            sizes.push(size);
        }
        sizes
    }

    /// Rebuild the chain if the target or the settings changed, and upload the
    /// settings. Returns true if it was rebuilt: `output()` is then a new view.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        targets: &Targets,
        settings: &params::Bloom,
    ) -> bool {
        queue.write_buffer(
            &self.uniforms,
            0,
            bytemuck::bytes_of(&Uniforms {
                params: Vec4::new(settings.radius, 0.0, 0.0, 0.0),
            }),
        );
        let key = Key {
            width: targets.width,
            height: targets.height,
            levels: settings.levels,
            resolution_scale: settings.resolution_scale,
        };
        if self.key == Some(key) {
            return false;
        }
        self.key = Some(key);

        let sizes = Self::level_sizes(targets.width, targets.height, settings);
        let views: Vec<wgpu::TextureView> = sizes
            .iter()
            .map(|&(width, height)| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("bloom level"),
                        size: wgpu::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: HDR_FORMAT,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                        texture_binding_view_dimension: None,
                    })
                    .create_view(&Default::default())
            })
            .collect();
        let bind_group = |source: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bloom"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(source),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.uniforms.as_entire_binding(),
                    },
                ],
            })
        };
        self.levels = views
            .iter()
            .enumerate()
            .map(|(i, view)| Level {
                view: view.clone(),
                down: bind_group(if i == 0 { &targets.hdr } else { &views[i - 1] }),
                up: bind_group(view),
            })
            .collect();
        true
    }

    /// The targets were recreated: rebuild in the next `prepare`, even if
    /// they are back at the size the chain was built for.
    pub fn invalidate(&mut self) {
        self.key = None;
    }

    /// The finished bloom, at the size of the first level.
    pub fn output(&self) -> &wgpu::TextureView {
        &self.levels[0].view
    }

    /// How many levels were summed into `output()`.
    pub fn level_count(&self) -> u32 {
        self.levels.len() as u32
    }

    pub fn draw(&self, encoder: &mut wgpu::CommandEncoder) {
        fn pass<'e>(
            encoder: &'e mut wgpu::CommandEncoder,
            label: &str,
            target: &wgpu::TextureView,
            load: wgpu::LoadOp<wgpu::Color>,
        ) -> wgpu::RenderPass<'e> {
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            })
        }
        for level in &self.levels {
            let mut p = pass(
                encoder,
                "bloom down",
                &level.view,
                wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            );
            p.set_pipeline(&self.down);
            p.set_bind_group(0, &level.down, &[]);
            p.draw(0..3, 0..1);
        }
        for pair in self.levels.windows(2).rev() {
            let (target, source) = (&pair[0], &pair[1]);
            let mut p = pass(encoder, "bloom up", &target.view, wgpu::LoadOp::Load);
            p.set_pipeline(&self.up);
            p.set_bind_group(0, &source.up, &[]);
            p.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_halve_and_stop_while_still_visible() {
        let settings = params::Bloom {
            levels: 6,
            resolution_scale: 0.5,
            ..Default::default()
        };
        let sizes = Bloom::level_sizes(2560, 1600, &settings);
        assert_eq!(
            sizes,
            vec![(1280, 800), (640, 400), (320, 200), (160, 100), (80, 50), (40, 25)]
        );
        // A tiny target gets fewer levels, never a zero-sized one.
        let sizes = Bloom::level_sizes(20, 10, &settings);
        assert_eq!(sizes, vec![(10, 5), (5, 2)]);
        let sizes = Bloom::level_sizes(1, 1, &params::Bloom { levels: 0, ..settings });
        assert_eq!(sizes, vec![(1, 1)]);
    }
}
