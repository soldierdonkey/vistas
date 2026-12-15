//! The trees' motion ([scenery](../../docs/features/scenery.md#motion)): which
//! trees a click reaches, how their shake dies away, the snow flecks they shed,
//! and the compute passes that sway them and move the flecks
//! (`shaders/rustle.wgsl`). The vertex shaders (`shaders/sway.wgsl`) read the
//! result, so the tree geometry is never rewritten.

use std::f32::consts::TAU;

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3, Vec4};
use wgpu::util::DeviceExt;

use super::wind::WindBinding;
use crate::gpu::lines::{Material, Segment};
use crate::params;
use crate::scene::Rng;
use crate::scene::camera::Camera;
use crate::scene::trees::{Tree, WHORLS};

const WORKGROUP_SIZE: u32 = 64;
/// Flecks in the air at most; a new one takes the oldest's place.
const FLECKS: u32 = 2048;
/// Rows of the tree map, as `tree_map` in `sway.wgsl` lays them out.
const ROWS: u32 = 4;
/// Time a shake takes to reach its strength, in seconds.
const ATTACK: f32 = 0.08;

/// Must match `Fleck` in `rustle.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Fleck {
    pos: [f32; 3],
    age: f32,
    vel: [f32; 3],
    life: f32,
}

/// Must match `RustleUniforms` in `rustle.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct RustleUniforms {
    step: Vec4,
    sway: Vec4,
    fleck: Vec4,
    counts: [u32; 4],
}

/// The trees a click at `at` (physical pixels) reaches, each with how hard,
/// 0–1: those whose crown shows within `radius` pixels of it.
pub fn pick(trees: &[Tree], camera: &Camera, at: Vec2, radius: f32) -> Vec<(usize, f32)> {
    let radius = radius.max(1.0);
    trees
        .iter()
        .enumerate()
        .filter_map(|(i, tree)| {
            // The crown, as the line up its middle.
            let (a, b) = (camera.project(tree.trunk(0.15)), camera.project(tree.trunk(0.95)));
            let along = ((at - a).dot(b - a) / (b - a).length_squared().max(1e-6)).clamp(0.0, 1.0);
            let off = at.distance(a.lerp(b, along)) / radius;
            (off < 1.0).then_some((i, 1.0 - off * off))
        })
        .collect()
}

/// One click's shake of one tree.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shake {
    start: f32,
    strength: f32,
}

impl Shake {
    /// How hard the tree shakes at `time`, 0–1: a quick start, then dying away
    /// to nothing `duration` seconds after the click.
    pub fn at(&self, time: f32, duration: f32) -> f32 {
        let age = time - self.start;
        let left = 1.0 - age / duration.max(0.05);
        if age < 0.0 || left <= 0.0 {
            return 0.0;
        }
        self.strength * (age / ATTACK).min(1.0) * left * left
    }

    /// Start again from a click: never weaker than a shake still going, and
    /// never stronger than full.
    pub fn restart(&mut self, time: f32, strength: f32, duration: f32) {
        let going = if time - self.start < duration { self.strength } else { 0.0 };
        *self = Self {
            start: time,
            strength: strength.max(going).clamp(0.0, 1.0),
        };
    }
}

pub struct Rustle {
    sway: wgpu::ComputePipeline,
    fall: wgpu::ComputePipeline,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    map: wgpu::Texture,
    view: wgpu::TextureView,
    flecks: wgpu::Buffer,
    segments: wgpu::Buffer,
    shakes: Vec<Shake>,
    /// Row 1 of the tree map, as last uploaded.
    strengths: Vec<[f32; 4]>,
    /// The fleck slot the next one takes.
    next: u32,
    /// When the last fleck in the air is gone.
    until: f32,
    rng: Rng,
}

impl Rustle {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, wind: &WindBinding, trees: &[Tree], seed: u32) -> Self {
        // A texture and a binding can't be empty.
        let width = (trees.len() as u32).max(1);
        let map = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tree map"),
            size: wgpu::Extent3d {
                width,
                height: ROWS,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = map.create_view(&Default::default());
        let mut feet = vec![[0.0; 4]; width as usize];
        let mut forms = vec![[0.0; 4]; width as usize];
        for ((foot, form), tree) in feet.iter_mut().zip(&mut forms).zip(trees) {
            *foot = [tree.base.x, tree.base.y, tree.base.z, tree.height];
            *form = [tree.lean.x, tree.lean.y, tree.radius, 0.0];
        }
        write_row(queue, &map, 2, &feet);
        write_row(queue, &map, 3, &forms);

        let buffer = |label, size: u64, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let feet_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("tree feet"),
            contents: bytemuck::cast_slice(&feet),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let leans = buffer("tree leans", u64::from(width) * 16, wgpu::BufferUsages::STORAGE);
        let flecks = buffer(
            "flecks",
            u64::from(FLECKS) * size_of::<Fleck>() as u64,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        let segments = buffer(
            "fleck segments",
            u64::from(FLECKS) * size_of::<Segment>() as u64,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::VERTEX,
        );
        let uniforms = buffer(
            "rustle uniforms",
            size_of::<RustleUniforms>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );

        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let bound = |ty| wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let read = bound(wgpu::BufferBindingType::Storage { read_only: true });
        let read_write = bound(wgpu::BufferBindingType::Storage { read_only: false });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rustle"),
            entries: &[
                entry(0, bound(wgpu::BufferBindingType::Uniform)),
                entry(1, read),
                entry(2, read_write),
                entry(
                    3,
                    wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba32Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                ),
                entry(4, read_write),
                entry(5, read_write),
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rustle"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: feet_buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: leans.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 4, resource: flecks.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: segments.as_entire_binding() },
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rustle"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("../../shaders/common.wgsl"), include_str!("../../shaders/segment.wgsl"), include_str!("../../shaders/rustle.wgsl")).into(),
            ),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rustle"),
            bind_group_layouts: &[Some(&wind.layout), Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |name| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };

        Self {
            sway: pipeline("sway"),
            fall: pipeline("fall"),
            uniforms,
            bind_group,
            map,
            view,
            flecks,
            segments,
            shakes: vec![Shake::default(); trees.len()],
            strengths: vec![[0.0; 4]; width as usize],
            next: 0,
            until: 0.0,
            rng: Rng::new(u64::from(seed) ^ 0xf1ec_0000_0000),
        }
    }

    /// The tree map, for the line renderer.
    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    /// Shake the `picked` trees from `time` on, and let snow fall from them.
    pub fn click(
        &mut self,
        queue: &wgpu::Queue,
        trees: &[Tree],
        picked: &[(usize, f32)],
        time: f32,
        params: &params::Rustle,
    ) {
        let mut flecks = Vec::new();
        for &(i, strength) in picked {
            let (Some(tree), Some(shake)) = (trees.get(i), self.shakes.get_mut(i)) else {
                continue;
            };
            shake.restart(time, strength, params.time);
            let count = (params.flecks.min(FLECKS) as f32 * strength).round() as u32;
            flecks.extend((0..count).map(|_| shed(tree, params, &mut self.rng)));
        }
        flecks.truncate(FLECKS as usize);
        if flecks.is_empty() {
            return;
        }
        // Into the ring, in two pieces if it wraps.
        let first = flecks.len().min((FLECKS - self.next) as usize);
        let stride = size_of::<Fleck>() as u64;
        queue.write_buffer(&self.flecks, u64::from(self.next) * stride, bytemuck::cast_slice(&flecks[..first]));
        if first < flecks.len() {
            queue.write_buffer(&self.flecks, 0, bytemuck::cast_slice(&flecks[first..]));
        }
        self.next = (self.next + flecks.len() as u32) % FLECKS;
        let longest = flecks.iter().map(|f| f.life - f.age).fold(0.0, f32::max);
        // A little over, so none is left frozen for the next click to wake.
        self.until = self.until.max(time + longest + 0.5);
    }

    /// Upload this frame's shakes and uniforms.
    pub fn update(&mut self, queue: &wgpu::Queue, dt: f32, time: f32, params: &params::Rustle) {
        for (row, shake) in self.strengths.iter_mut().zip(&self.shakes) {
            row[0] = shake.at(time, params.time);
        }
        write_row(queue, &self.map, 1, &self.strengths);
        let uniforms = RustleUniforms {
            step: Vec4::new(dt, time, params.sway, params.sway_smoothing),
            sway: Vec4::new(params.max_sway.max(0.0), params.bob, params.bob_hz[0], params.bob_hz[1]),
            fleck: Vec4::new(params.fleck_fall, params.fleck_drag, 0.0, 0.0),
            counts: [self.shakes.len() as u32, FLECKS, Material::Fleck as u32, 0],
        };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));
    }

    /// Sway the trees and move the flecks; before the line pass in the same encoder.
    pub fn dispatch(&self, encoder: &mut wgpu::CommandEncoder, wind: &WindBinding, time: f32) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("rustle"),
            ..Default::default()
        });
        pass.set_bind_group(0, &wind.bind_group, &[]);
        pass.set_bind_group(1, &self.bind_group, &[]);
        if !self.shakes.is_empty() {
            pass.set_pipeline(&self.sway);
            pass.dispatch_workgroups((self.shakes.len() as u32).div_ceil(WORKGROUP_SIZE), 1, 1);
        }
        if time < self.until {
            pass.set_pipeline(&self.fall);
            pass.dispatch_workgroups(FLECKS.div_ceil(WORKGROUP_SIZE), 1, 1);
        }
    }

    /// The flecks, as line-renderer instances; none while none is in the air.
    pub fn segments(&self, time: f32) -> (&wgpu::Buffer, u32) {
        (&self.segments, if time < self.until { FLECKS } else { 0 })
    }
}

fn write_row(queue: &wgpu::Queue, map: &wgpu::Texture, row: u32, texels: &[[f32; 4]]) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: map,
            mip_level: 0,
            origin: wgpu::Origin3d { x: 0, y: row, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(texels),
        wgpu::TexelCopyBufferLayout::default(),
        wgpu::Extent3d {
            width: texels.len() as u32,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
}

/// A fleck about to drop from one of the tree's branches.
fn shed(tree: &Tree, params: &params::Rustle, rng: &mut Rng) -> Fleck {
    let whorl = (rng.next_u64() % WHORLS as u64) as usize;
    let (apex, rim, reach) = tree.whorl(whorl);
    let angle = rng.range(0.0, TAU);
    let out = Vec3::new(angle.cos(), 0.0, angle.sin());
    // Anywhere along the outer part of a branch.
    let pos = apex.lerp(rim + out * reach, rng.range(0.5, 1.05));
    let vel = out * rng.range(0.2, 1.2) + Vec3::Y * rng.range(-0.3, 0.6);
    Fleck {
        pos: pos.into(),
        // They let go while the shake lasts.
        age: -rng.range(0.0, 0.4 * params.time.max(0.0)),
        vel: vel.into(),
        life: params.fleck_life.max(0.1) * rng.range(0.6, 1.4),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::Layout;
    use crate::scene::Scene;

    #[test]
    fn layouts_match_the_wgsl() {
        assert_eq!(size_of::<Fleck>(), 32);
        assert_eq!(size_of::<RustleUniforms>(), 4 * 16);
    }

    #[test]
    fn a_click_picks_the_crowns_near_it_and_no_others() {
        let scene = Scene::build(&Layout::default());
        let camera = Camera::new(scene.bounds, Vec2::new(1280.0, 800.0));
        let radius = 30.0;
        let at = camera.project(scene.trees[0].trunk(0.5));
        let picked = pick(&scene.trees, &camera, at, radius);
        let hit = picked.iter().find(|p| p.0 == 0).expect("the clicked tree");
        assert!(hit.1 > 0.99, "{hit:?}");
        assert!(picked.len() < scene.trees.len() / 4, "{} trees", picked.len());
        for &(i, strength) in &picked {
            assert!((0.0..=1.0).contains(&strength));
            let crown = camera.project(scene.trees[i].trunk(0.5));
            let reach = camera.project(scene.trees[i].trunk(1.0)).distance(crown) + radius;
            assert!(crown.distance(at) <= reach, "tree {i} is too far");
        }
        // Nothing grows on the lake in front of the tripod.
        let open = camera.project(Vec3::new(0.0, 0.0, 20.0));
        assert!(pick(&scene.trees, &camera, open, radius).is_empty());
    }

    #[test]
    fn a_shake_dies_away_and_restarting_never_adds_up() {
        let mut shake = Shake::default();
        assert_eq!(shake.at(0.5, 1.5), 0.0, "still until clicked");
        shake.restart(10.0, 0.8, 1.5);
        let levels: Vec<f32> = [10.1, 10.5, 11.0, 11.4].iter().map(|&t| shake.at(t, 1.5)).collect();
        assert!(levels.windows(2).all(|w| w[1] < w[0]), "{levels:?}");
        assert!(levels[0] > 0.5 && shake.at(11.5, 1.5) == 0.0);
        // A weaker click while it shakes starts it again, no weaker.
        shake.restart(11.0, 0.3, 1.5);
        assert_eq!(shake, Shake { start: 11.0, strength: 0.8 });
        shake.restart(11.1, 5.0, 1.5);
        assert_eq!(shake.strength, 1.0);
        // Long after, a weak click is just weak.
        shake.restart(20.0, 0.3, 1.5);
        assert_eq!(shake.strength, 0.3);
    }

    #[test]
    fn flecks_start_on_their_tree() {
        let scene = Scene::build(&Layout::default());
        let params = params::Rustle::default();
        let mut rng = Rng::new(3);
        let tree = scene.trees[0];
        for _ in 0..500 {
            let f = shed(&tree, &params, &mut rng);
            let pos = Vec3::from(f.pos);
            let off = Vec2::new(pos.x - tree.base.x, pos.z - tree.base.z).length();
            assert!(off <= tree.radius * 1.2, "{off}");
            assert!(pos.y >= tree.base.y && pos.y <= tree.trunk(1.0).y, "{pos}");
            assert!(f.age <= 0.0 && f.life > 0.0);
        }
    }
}
