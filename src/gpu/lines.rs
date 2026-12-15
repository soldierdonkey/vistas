//! The line renderer ([line-renderer](../../docs/features/line-renderer.md)):
//! passes 1 and 2 of the frame. Solid geometry is drawn black, depth only,
//! then every line is drawn as an instanced screen-space quad with a glowing
//! core, added into the HDR target and depth-tested against the occluders.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3, Vec4};
use wgpu::util::DeviceExt;

use super::targets::{DEPTH_FORMAT, HDR_FORMAT, Targets};
use crate::params::{LineMaterial, Palette};
use crate::scene::Scene;

/// The line categories. Each is a slot in the material uniform array, filled
/// from `Palette::lines`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    Ice,
    Snow,
    Shoreline,
    Tree,
    Wood,
    Grain,
    Brass,
    Iron,
    Staff,
    VaneRed,
    VaneWhite,
    Cursor,
    Particle,
    Ridge,
    Crack,
    Beam,
    BeamHalo,
    Spark,
    Text,
    Fleck,
}

impl Material {
    pub const COUNT: usize = 20;
}

/// Material flag: endpoints ride the ice heightfield.
const ICE_DISPLACE: u32 = 1;
/// Material flag: fragments fade out at the shoreline.
const SHORE_FADE: u32 = 2;
/// Material flag: no halo of its own, only the bloom's. For the many thin
/// trail segments, whose quads would otherwise be mostly halo.
const NO_HALO: u32 = 4;

/// Each material's flags, in `Material` order.
fn material_flags(index: usize) -> u32 {
    if index == Material::Ice as usize {
        ICE_DISPLACE | SHORE_FADE
    } else if index == Material::Shoreline as usize || index == Material::Ridge as usize || index == Material::Crack as usize {
        ICE_DISPLACE
    } else if index == Material::Particle as usize || index == Material::Fleck as usize {
        NO_HALO
    } else {
        0
    }
}

/// Slots in the uniform, with room to spare. Must match `lines.wgsl`.
const MAX_MATERIALS: usize = 24;
const _: () = assert!(Material::COUNT <= MAX_MATERIALS);

fn materials(palette: &Palette) -> [LineMaterial; Material::COUNT] {
    let l = &palette.lines;
    // In `Material` order.
    [l.ice, l.snow, l.shoreline, l.tree, l.wood, l.grain, l.brass, l.iron, l.staff, l.vane_red, l.vane_white, l.cursor, l.particle, l.ridge, l.crack, l.beam, l.beam_halo, l.spark, l.text, l.fleck]
}

/// `Segment::flags`: drawn at the near plane, over everything, even outside
/// the depth range fitted to the scene (the cursor ring).
pub const OVERLAY: u32 = 1;
/// `Segment::flags`: one piece of a polyline, cut square at both ends, so
/// additive blending doesn't brighten the joints.
pub const JOINT: u32 = 2;
/// `Segment::flags`: `a` and `b` are x, y in logical pixels from the top-left
/// of the view (z is unused), drawn over everything and never dimmed (the
/// entry screen's text).
pub const SCREEN: u32 = 4;
/// `Segment::flags` from this bit up: 1 + the tree the segment moves with, or 0.
pub const TREE_SHIFT: u32 = 8;

/// One line segment: one instance of the line pass.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Segment {
    pub a: [f32; 3],
    pub material: u32,
    pub b: [f32; 3],
    pub flags: u32,
    /// Multiplies the material's intensity.
    pub intensity: f32,
    /// Multiplies the material's width.
    pub width: f32,
}

impl Segment {
    pub fn new(a: Vec3, b: Vec3, material: Material) -> Self {
        Self {
            a: a.into(),
            material: material as u32,
            b: b.into(),
            flags: 0,
            intensity: 1.0,
            width: 1.0,
        }
    }

    /// A zero-length segment: a round dot as wide as the material.
    pub fn dot(at: Vec3, material: Material) -> Self {
        Self::new(at, at, material)
    }

    pub fn with_flags(mut self, flags: u32) -> Self {
        self.flags |= flags;
        self
    }
}

/// Solid geometry for the occluder pass: triangles, counter-clockwise or not
/// (no culling).
#[derive(Clone, Debug, Default)]
pub struct OccluderMesh {
    pub vertices: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl OccluderMesh {
    /// Add a closed box.
    pub fn add_box(&mut self, min: Vec3, max: Vec3) {
        let base = self.vertices.len() as u32;
        for i in 0..8 {
            let pick = |bit, lo: f32, hi: f32| if i & bit == 0 { lo } else { hi };
            self.vertices
                .push([pick(1, min.x, max.x), pick(2, min.y, max.y), pick(4, min.z, max.z)]);
        }
        // Two triangles per face; corner i has x from bit 0, y from bit 1, z from bit 2.
        const FACES: [[u32; 4]; 6] = [
            [0, 2, 6, 4], // −X
            [1, 5, 7, 3], // +X
            [0, 4, 5, 1], // −Y
            [2, 3, 7, 6], // +Y
            [0, 1, 3, 2], // −Z
            [4, 6, 7, 5], // +Z
        ];
        for [a, b, c, d] in FACES {
            self.indices.extend([a, b, c, a, c, d].map(|i| base + i));
        }
    }
}

/// How far the occluders are pushed back in NDC depth, so lines lying on a
/// solid surface (edges on a face, the ice grid on the ground) stay in front
/// of it. NDC depth spans the scene's fitted near–far range, which is a few
/// hundred units, so this is a few hundredths of a unit. Not a look setting.
const OCCLUDER_DEPTH_BIAS: f32 = 1.0e-4;

fn texture_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuMaterial {
    /// rgb: colour × intensity; a: core width in logical pixels.
    colour_width: Vec4,
    /// x: material flags.
    flags: [u32; 4],
}

/// Must match `Uniforms` in `lines.wgsl` and `occluder.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    view_proj: Mat4,
    /// x, y: viewport in physical pixels; z: scale factor (physical per logical);
    /// w: occluder depth bias.
    viewport: Vec4,
    /// x: glow radius in logical pixels; y: glow strength; z: shoreline fade in metres;
    /// w: how far lines on the ice are lifted off it, in metres.
    glow: Vec4,
    /// World XZ → the lake textures' UV: xy the corner, zw the size in metres.
    lake_map: Vec4,
    /// The impact light: xyz the landing point, w its strength (0: off).
    impact_point: Vec4,
    /// rgb its colour, w its falloff radius.
    impact_colour: Vec4,
    /// x: brightness of the scene, everything but screen-space segments;
    /// yzw: the trees' shake (time, reach in metres, per second).
    scene: Vec4,
    materials: [GpuMaterial; MAX_MATERIALS],
}

/// A buffer of segments that can be rewritten every frame, growing as needed.
struct SegmentBuffer {
    buffer: wgpu::Buffer,
    capacity: usize,
    count: u32,
    label: &'static str,
}

impl SegmentBuffer {
    fn new(device: &wgpu::Device, label: &'static str, capacity: usize) -> Self {
        Self {
            buffer: Self::create(device, label, capacity.max(1)),
            capacity: capacity.max(1),
            count: 0,
            label,
        }
    }

    fn create(device: &wgpu::Device, label: &str, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: (capacity * size_of::<Segment>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn write(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, segments: &[Segment]) {
        if segments.len() > self.capacity {
            self.capacity = segments.len().next_power_of_two();
            self.buffer = Self::create(device, self.label, self.capacity);
        }
        if !segments.is_empty() {
            queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(segments));
        }
        self.count = segments.len() as u32;
    }
}

/// A float texture over the lake, read with `textureLoad` (the SDF).
fn lake_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    size: (u32, u32),
    texels: &[f32],
) -> wgpu::TextureView {
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        bytemuck::cast_slice(texels),
    );
    texture.create_view(&Default::default())
}

/// The fixed geometry: what `LineRenderer` draws every frame until the layout changes.
struct SceneBuffers {
    bind_group: wgpu::BindGroup,
    lake_map: Vec4,
    fixed: SegmentBuffer,
    /// Occluders that stand still, and the snow and ice surface.
    occluders: Mesh,
    trees: Mesh,
    surface: Mesh,
}

struct Mesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
}

/// The occluders that move (the tripod and level), rewritten every frame.
struct MovingMesh {
    mesh: Mesh,
    /// Vertices and indices the buffers hold.
    capacity: (usize, usize),
}

impl MovingMesh {
    fn new(device: &wgpu::Device, vertices: usize, indices: usize) -> Self {
        let buffer = |label, size: usize, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Self {
            mesh: Mesh {
                vertices: buffer("moving vertices", vertices * size_of::<[f32; 3]>(), wgpu::BufferUsages::VERTEX),
                indices: buffer("moving indices", indices * size_of::<u32>(), wgpu::BufferUsages::INDEX),
                index_count: 0,
            },
            capacity: (vertices, indices),
        }
    }

    fn write(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, mesh: &OccluderMesh) {
        if mesh.vertices.len() > self.capacity.0 || mesh.indices.len() > self.capacity.1 {
            *self = Self::new(
                device,
                mesh.vertices.len().next_power_of_two(),
                mesh.indices.len().next_power_of_two(),
            );
        }
        if !mesh.indices.is_empty() {
            queue.write_buffer(&self.mesh.vertices, 0, bytemuck::cast_slice(&mesh.vertices));
            queue.write_buffer(&self.mesh.indices, 0, bytemuck::cast_slice(&mesh.indices));
        }
        self.mesh.index_count = mesh.indices.len() as u32;
    }
}

impl Mesh {
    fn new(device: &wgpu::Device, mesh: &OccluderMesh) -> Self {
        // Index buffers can't be empty.
        let (vertices, indices) = if mesh.indices.is_empty() {
            (vec![[0.0; 3]], vec![0, 0, 0])
        } else {
            (mesh.vertices.clone(), mesh.indices.clone())
        };
        let buffer = |label, contents: &[u8], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            })
        };
        Self {
            vertices: buffer("occluder vertices", bytemuck::cast_slice(&vertices), wgpu::BufferUsages::VERTEX),
            indices: buffer("occluder indices", bytemuck::cast_slice(&indices), wgpu::BufferUsages::INDEX),
            index_count: mesh.indices.len() as u32,
        }
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.index_count > 0 {
            pass.set_vertex_buffer(0, self.vertices.slice(..));
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..self.index_count, 0, 0..1);
        }
    }
}

impl SceneBuffers {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        scene: &Scene,
        ice_height: &wgpu::TextureView,
        tree_map: &wgpu::TextureView,
    ) -> Self {
        let sdf = &scene.sdf;
        let sdf_view = lake_texture(device, queue, "lake sdf", (sdf.width, sdf.height), &sdf.values);
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lines"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&sdf_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(ice_height),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(tree_map),
                },
            ],
        });

        let mut fixed = SegmentBuffer::new(device, "fixed segments", scene.segments.len());
        fixed.write(device, queue, &scene.segments);

        Self {
            bind_group,
            lake_map: Vec4::new(sdf.origin.x, sdf.origin.y, sdf.size.x, sdf.size.y),
            fixed,
            occluders: Mesh::new(device, &scene.occluders),
            trees: Mesh::new(device, &scene.tree_occluders),
            surface: Mesh::new(device, &scene.surface),
        }
    }
}

pub struct LineRenderer {
    lines: wgpu::RenderPipeline,
    occluder: wgpu::RenderPipeline,
    /// The same, moved by the ice.
    surface: wgpu::RenderPipeline,
    /// The same, moved as the trees are.
    trees: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    scene: SceneBuffers,
    /// Segments rewritten every frame (the cursor ring, the instrument, the beam).
    dynamic: SegmentBuffer,
    moving: MovingMesh,
}

impl LineRenderer {
    /// `ice_height` is the drawn height of the ice over the lake textures'
    /// rectangle, and `tree_map` how each tree stands (`Rustle::view`).
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        ice_height: &wgpu::TextureView,
        tree_map: &wgpu::TextureView,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lines"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture_entry(1, wgpu::ShaderStages::FRAGMENT),
                texture_entry(2, wgpu::ShaderStages::VERTEX),
                texture_entry(3, wgpu::ShaderStages::VERTEX),
            ],
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lines uniforms"),
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lines"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let lines_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lines"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("../../shaders/lake.wgsl"), include_str!("../../shaders/lines.wgsl"), include_str!("../../shaders/sway.wgsl")).into(),
            ),
        });
        let additive = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let lines = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lines"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &lines_module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Segment>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3, // a
                        1 => Uint32,    // material
                        2 => Float32x3, // b
                        3 => Uint32,    // flags
                        4 => Float32,   // intensity
                        5 => Float32,   // width
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &lines_module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: HDR_FORMAT,
                    blend: Some(wgpu::BlendState {
                        color: additive,
                        alpha: additive,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let occluder_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("occluder"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("../../shaders/lake.wgsl"), include_str!("../../shaders/occluder.wgsl"), include_str!("../../shaders/sway.wgsl")).into(),
            ),
        });
        let occluder_pipeline = |entry| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("occluder"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &occluder_module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<[f32; 3]>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            // Pure black, replacing whatever is there.
            fragment: Some(wgpu::FragmentState {
                module: &occluder_module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(HDR_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let (occluder, surface) = (occluder_pipeline("vs_main"), occluder_pipeline("vs_surface"));
        let trees = occluder_pipeline("vs_tree");

        let scene = SceneBuffers::new(device, queue, &layout, &uniforms, scene, ice_height, tree_map);
        let dynamic = SegmentBuffer::new(device, "dynamic segments", 16);

        Self {
            lines,
            occluder,
            surface,
            trees,
            uniforms,
            layout,
            scene,
            dynamic,
            moving: MovingMesh::new(device, 256, 1024),
        }
    }

    /// Replace the fixed geometry and the lake textures.
    pub fn set_scene(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        ice_height: &wgpu::TextureView,
        tree_map: &wgpu::TextureView,
    ) {
        self.scene = SceneBuffers::new(device, queue, &self.layout, &self.uniforms, scene, ice_height, tree_map);
    }

    /// Replace this frame's dynamic segments.
    pub fn set_dynamic(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, segments: &[Segment]) {
        self.dynamic.write(device, queue, segments);
    }

    /// Replace this frame's moving occluders.
    pub fn set_moving(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, mesh: &OccluderMesh) {
        self.moving.write(device, queue, mesh);
    }

    /// Upload this frame's camera, viewport and materials.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &self,
        queue: &wgpu::Queue,
        view_proj: Mat4,
        viewport_px: Vec2,
        scale_factor: f32,
        // Thins the scene's lines and halos in a small view; 1 at full size.
        fit: f32,
        line_lift: f32,
        // Where the beam lands, if it does.
        impact: Option<Vec3>,
        // 1, except while the entry screen dims the scene.
        brightness: f32,
        // The trees' shake: time, reach in metres, per second.
        shake: Vec3,
        palette: &Palette,
    ) {
        let mut gpu_materials = [GpuMaterial::zeroed(); MAX_MATERIALS];
        for (i, (gpu, m)) in gpu_materials.iter_mut().zip(materials(palette)).enumerate() {
            // The cursor marker and the text aren't part of the scene, so they keep their size.
            let own_size = i == Material::Cursor as usize || i == Material::Text as usize;
            let thin = if own_size { 1.0 } else { fit };
            gpu.colour_width = (Vec3::from(m.colour) * m.intensity).extend(m.width * thin);
            gpu.flags[0] = material_flags(i);
        }
        let uniforms = Uniforms {
            view_proj,
            viewport: Vec4::new(viewport_px.x, viewport_px.y, scale_factor, OCCLUDER_DEPTH_BIAS),
            glow: Vec4::new(palette.glow.radius * fit, palette.glow.strength, palette.shore_fade, line_lift),
            lake_map: self.scene.lake_map,
            impact_point: impact.map_or(Vec4::ZERO, |p| p.extend(palette.impact.intensity)),
            impact_colour: Vec3::from(palette.impact.colour).extend(palette.impact.radius),
            scene: Vec4::new(brightness, shake.x, shake.y, shake.z),
            materials: gpu_materials,
        };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));
    }

    /// Passes 1 and 2: clear the targets, draw the occluders, then the lines.
    /// `trails` and `flecks` are buffers of `Segment`s written on the GPU, and
    /// their numbers.
    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        targets: &Targets,
        trails: (&wgpu::Buffer, u32),
        flecks: (&wgpu::Buffer, u32),
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("occluders and lines"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &targets.hdr,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &targets.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &self.scene.bind_group, &[]);

        pass.set_pipeline(&self.occluder);
        self.scene.occluders.draw(&mut pass);
        self.moving.mesh.draw(&mut pass);
        pass.set_pipeline(&self.trees);
        self.scene.trees.draw(&mut pass);
        pass.set_pipeline(&self.surface);
        self.scene.surface.draw(&mut pass);

        pass.set_pipeline(&self.lines);
        let batches = [
            (&self.scene.fixed.buffer, self.scene.fixed.count),
            trails,
            flecks,
            (&self.dynamic.buffer, self.dynamic.count),
        ];
        for (buffer, count) in batches {
            if count > 0 {
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..4, 0..count);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_layout_matches_the_vertex_attributes() {
        assert_eq!(size_of::<Segment>(), 40);
        assert_eq!(std::mem::offset_of!(Segment, material), 12);
        assert_eq!(std::mem::offset_of!(Segment, b), 16);
        assert_eq!(std::mem::offset_of!(Segment, flags), 28);
        assert_eq!(std::mem::offset_of!(Segment, intensity), 32);
        assert_eq!(std::mem::offset_of!(Segment, width), 36);
    }

    #[test]
    fn uniforms_match_the_wgsl_size() {
        // mat4 + 6 vec4 + the materials, 2 vec4 each.
        assert_eq!(size_of::<Uniforms>(), 64 + 6 * 16 + MAX_MATERIALS * 32);
    }

    #[test]
    fn box_is_closed() {
        let mut mesh = OccluderMesh::default();
        mesh.add_box(Vec3::ZERO, Vec3::ONE);
        assert_eq!(mesh.vertices.len(), 8);
        assert_eq!(mesh.indices.len(), 36);
        // Every edge of a closed mesh is shared by exactly two triangles.
        let mut edges = std::collections::HashMap::new();
        for tri in mesh.indices.chunks(3) {
            for k in 0..3 {
                let (a, b) = (tri[k], tri[(k + 1) % 3]);
                *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
            }
        }
        assert!(edges.values().all(|&n| n == 2), "{edges:?}");
    }
}
