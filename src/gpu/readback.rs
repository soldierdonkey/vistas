//! What the CPU reads back from the GPU every frame
//! ([instrument](../../docs/features/instrument.md#readback)): the ice height
//! under the three tripod feet and the wind speed at the tripod. A tiny compute
//! pass (`shaders/readback.wgsl`) writes them, and they are copied into a ring
//! of mappable buffers. Nothing ever waits: the CPU uses the newest result that
//! has arrived.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use bytemuck::{Pod, Zeroable};
use glam::{Vec3, Vec4};

use crate::sim::wind::WindBinding;

/// Staging buffers in flight at most.
const SLOTS: usize = 3;
/// Height above the ice at which the wind is heard, in metres.
const EAR_HEIGHT: f32 = 2.0;
const RESULT_SIZE: u64 = size_of::<[f32; 4]>() as u64;

/// What one buffer's mapping has come to.
const PENDING: u8 = 0;
const MAPPED: u8 = 1;
const FAILED: u8 = 2;

/// Which staging buffers are in flight, and since which frame.
#[derive(Debug)]
pub struct StagingRing<const N: usize> {
    /// The frame each busy slot was filled on.
    slots: [Option<u64>; N],
}

impl<const N: usize> Default for StagingRing<N> {
    fn default() -> Self {
        Self { slots: [None; N] }
    }
}

impl<const N: usize> StagingRing<N> {
    /// A free slot for `frame`'s result, or `None` when all are in flight: that
    /// frame's result is skipped rather than waited for.
    pub fn claim(&mut self, frame: u64) -> Option<usize> {
        let i = self.slots.iter().position(Option::is_none)?;
        self.slots[i] = Some(frame);
        Some(i)
    }

    /// Free every slot that `ready` says has arrived, and return the newest of
    /// them with its frame.
    pub fn collect(&mut self, mut ready: impl FnMut(usize) -> bool) -> (Vec<usize>, Option<(usize, u64)>) {
        let mut freed = Vec::new();
        let mut newest: Option<(usize, u64)> = None;
        for (i, slot) in self.slots.iter_mut().enumerate() {
            let Some(frame) = *slot else { continue };
            if ready(i) {
                *slot = None;
                freed.push(i);
                if newest.is_none_or(|(_, f)| frame > f) {
                    newest = Some((i, frame));
                }
            }
        }
        (freed, newest)
    }
}

/// The newest result to arrive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// Drawn ice height under each foot, in metres, in `Level::feet` order.
    pub feet: [f32; 3],
    /// Wind speed at the tripod, in m/s.
    pub wind: f32,
    /// Frames between the one that was sampled and the one that received it.
    pub delay: u32,
}

/// Must match `ProbeUniforms` in `readback.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ProbeUniforms {
    lake_map: Vec4,
    feet: [Vec4; 3],
    ear: Vec4,
}

struct Staging {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
}

pub struct Readback {
    pipeline: wgpu::ComputePipeline,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    result: wgpu::Buffer,
    staging: [Staging; SLOTS],
    ring: StagingRing<SLOTS>,
    /// The slot this frame's copy went to, to be mapped after the submit.
    copied: Option<usize>,
    frame: u64,
    lake_map: Vec4,
    feet: [Vec3; 3],
    reading: Option<Reading>,
    /// Since the last `take_stats`.
    stats: Stats,
}

/// How the readback has been keeping up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub arrived: u32,
    /// Frames with no free buffer.
    pub skipped: u32,
    pub max_delay: u32,
    pub total_delay: u32,
}

impl Readback {
    pub fn new(
        device: &wgpu::Device,
        wind: &WindBinding,
        ice: (&wgpu::TextureView, Vec4),
        feet: [Vec3; 3],
    ) -> Self {
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let uniforms = buffer(
            "probe uniforms",
            size_of::<ProbeUniforms>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let result = buffer(
            "probe result",
            RESULT_SIZE,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        let staging = std::array::from_fn(|_| Staging {
            buffer: buffer(
                "probe staging",
                RESULT_SIZE,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            ),
            state: Arc::new(AtomicU8::new(PENDING)),
        });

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
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("probe"),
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
                entry(2, buffer_type(wgpu::BufferBindingType::Storage { read_only: false })),
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("probe"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(ice.0) },
                wgpu::BindGroupEntry { binding: 2, resource: result.as_entire_binding() },
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("probe"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("../../shaders/common.wgsl"), include_str!("../../shaders/lake.wgsl"), include_str!("../../shaders/readback.wgsl")).into(),
            ),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("probe"),
            layout: Some(&device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("probe"),
                bind_group_layouts: &[Some(&wind.layout), Some(&layout)],
                immediate_size: 0,
            })),
            module: &module,
            entry_point: Some("probe"),
            compilation_options: Default::default(),
            cache: None,
        });

        Self {
            pipeline,
            uniforms,
            bind_group,
            result,
            staging,
            ring: StagingRing::default(),
            copied: None,
            frame: 0,
            lake_map: ice.1,
            feet,
            reading: None,
            stats: Stats::default(),
        }
    }

    /// Sample and copy; after the ice in the same encoder.
    pub fn dispatch(&mut self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, wind: &WindBinding, time: f32) {
        self.frame += 1;
        let centre = self.feet.iter().sum::<Vec3>() / 3.0;
        let uniforms = ProbeUniforms {
            lake_map: self.lake_map,
            feet: self.feet.map(|f| Vec4::new(f.x, f.z, 0.0, 0.0)),
            ear: (centre + Vec3::Y * EAR_HEIGHT).extend(time),
        };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));
        self.copied = self.ring.claim(self.frame);
        let Some(slot) = self.copied else {
            self.stats.skipped += 1;
            return;
        };
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("probe"),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &wind.bind_group, &[]);
            pass.set_bind_group(1, &self.bind_group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&self.result, 0, &self.staging[slot].buffer, 0, RESULT_SIZE);
    }

    /// After the submit: ask for this frame's copy, and take in whatever has
    /// arrived. Never blocks: the desktop polls the device, and the browser
    /// resolves mappings by itself.
    pub fn collect(&mut self, device: &wgpu::Device) {
        if let Some(slot) = self.copied.take() {
            let staging = &self.staging[slot];
            staging.state.store(PENDING, Ordering::Release);
            let state = staging.state.clone();
            staging.buffer.map_async(wgpu::MapMode::Read, .., move |result| {
                state.store(if result.is_ok() { MAPPED } else { FAILED }, Ordering::Release);
            });
        }
        // An error here means a lost device, which the frame will report.
        let _ = device.poll(wgpu::PollType::Poll);

        let staging = &self.staging;
        let (freed, newest) = self.ring.collect(|i| staging[i].state.load(Ordering::Acquire) != PENDING);
        for i in freed {
            let Staging { buffer, state } = &self.staging[i];
            if state.load(Ordering::Acquire) != MAPPED {
                continue;
            }
            if newest.is_some_and(|(n, _)| n == i)
                && let Ok(mapped) = buffer.get_mapped_range(..)
            {
                let values: [f32; 4] = bytemuck::pod_read_unaligned(&mapped);
                let delay = (self.frame - newest.map_or(self.frame, |(_, f)| f)) as u32;
                self.reading = Some(Reading {
                    feet: [values[0], values[1], values[2]],
                    wind: values[3],
                    delay,
                });
                self.stats.arrived += 1;
                self.stats.max_delay = self.stats.max_delay.max(delay);
                self.stats.total_delay += delay;
            }
            buffer.unmap();
        }
    }

    pub fn reading(&self) -> Option<Reading> {
        self.reading
    }

    pub fn take_stats(&mut self) -> Stats {
        std::mem::take(&mut self.stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_ring_skips_instead_of_blocking() {
        let mut ring = StagingRing::<3>::default();
        assert_eq!([ring.claim(1), ring.claim(2), ring.claim(3)], [Some(0), Some(1), Some(2)]);
        assert_eq!(ring.claim(4), None);
        assert_eq!(ring.collect(|_| false), (vec![], None));
        assert_eq!(ring.claim(5), None);
    }

    #[test]
    fn the_newest_arrival_wins_and_all_are_freed() {
        let mut ring = StagingRing::<3>::default();
        for frame in 1..=3 {
            ring.claim(frame);
        }
        assert_eq!(ring.collect(|i| i < 2), (vec![0, 1], Some((1, 2))));
        // Slot 0 again, now newer than the one still in flight.
        assert_eq!(ring.claim(4), Some(0));
        assert_eq!(ring.collect(|_| true), (vec![0, 2], Some((0, 4))));
        assert_eq!(ring.claim(5), Some(0));
    }

    #[test]
    fn uniforms_match_the_wgsl_size() {
        assert_eq!(size_of::<ProbeUniforms>(), 5 * 16);
    }
}
