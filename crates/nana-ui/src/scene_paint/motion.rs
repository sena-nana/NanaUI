//! GPU MotionDescriptor storage + presentation-time uniform.
//!
//! Product present never reads the evaluated sample back. Tests may use
//! `MotionGpuResources::evaluate_readback`.

#[cfg(test)]
use std::time::Duration;

use nana_ui_core::motion::{
    MOTION_GPU_DESCRIPTOR_SIZE, MOTION_GPU_KEYFRAME_SIZE, MOTION_GPU_TIME_SIZE, MotionGpuTime,
    MotionWorkCounters, motion_gpu_as_bytes,
};
use nana_ui_scene::UiScene;

use super::{
    buffer_upload::upload_changed,
    retained_buffer::RetainedBuffer,
    util::{BufferKind, CapacityPolicy, Realloc, Resize, ShadowUniform, Slack},
};

const DESCRIPTORS: BufferKind = BufferKind::storage(
    "nana-ui.scene.motion.descriptors",
    MOTION_GPU_DESCRIPTOR_SIZE as u64,
);
const KEYFRAMES: BufferKind = BufferKind::storage(
    "nana-ui.scene.motion.keyframes",
    MOTION_GPU_KEYFRAME_SIZE as u64,
);
/// Both tables hold one row from the start, so their bindings are never
/// empty, and only grow.
const TABLE_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: 1,
    slack: Slack::Never,
};
// Whole rows are copied in and out, so any capacity is a copyable size.
const _: () = assert!(
    (MOTION_GPU_DESCRIPTOR_SIZE as u64).is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
        && (MOTION_GPU_KEYFRAME_SIZE as u64).is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
);
/// One row of a table, as the bytes the scene packs it into.
type DescriptorRow = [[u8; 4]; MOTION_GPU_DESCRIPTOR_SIZE / 4];
type KeyframeRow = [[u8; 4]; MOTION_GPU_KEYFRAME_SIZE / 4];

/// Pick a format for the private motion-evaluation target. The target is
/// never presented, so it may use the best float format exposed by the
/// adapter independently of the painter's surface format.
pub(crate) fn eval_format_for_gpu(gpu: &nana_gpu::GpuContext) -> wgpu::TextureFormat {
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
    // The WebGPU guaranteed table lists Rgba32Float as copyable, but does not
    // make it a color target on every backend. Only trust it after the host
    // explicitly enabled adapter-specific format features; otherwise start at
    // the guaranteed Rgba16Float target.
    let formats: &[wgpu::TextureFormat] = if nana_gpu::__framework::device(gpu)
        .features()
        .contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
    {
        &[
            wgpu::TextureFormat::Rgba32Float,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureFormat::Rgba8Unorm,
        ]
    } else {
        &[
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureFormat::Rgba8Unorm,
        ]
    };
    let picked = formats
        .iter()
        .find(|format| {
            nana_gpu::__framework::texture_format_features(gpu, **format)
                .is_some_and(|features| features.allowed_usages.contains(usage))
        })
        .copied()
        .unwrap_or(wgpu::TextureFormat::Rgba8Unorm);
    if picked == wgpu::TextureFormat::Rgba8Unorm {
        nana_diagnostics::event!(nana_diagnostics::framework::gpu::FORMAT_FALLBACK);
    }
    picked
}

/// The eval pipeline and readback serve only the CPU/GPU parity tests, so
/// they are dead outside test builds.
pub(super) struct MotionGpuResources {
    /// Each table's rows are the scene's and then zeroes to the buffer's
    /// capacity, so the whole buffer is what a sync compares and sends.
    descriptors: RetainedBuffer<DescriptorRow>,
    keyframes: RetainedBuffer<KeyframeRow>,
    time: ShadowUniform<MOTION_GPU_TIME_SIZE>,
    follows_in_frame: bool,
    ordered_uploads: bool,
    uploads_invalidated: bool,
    bind_layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    #[allow(dead_code)]
    dummy_bind_group: wgpu::BindGroup,
    /// The parity evaluator, built by the first test readback. Product present
    /// never reads a sample back, so a painter never compiles its eval shader.
    #[cfg(test)]
    eval: Option<Option<MotionEval>>,
    #[allow(dead_code)]
    policy: Option<nana_gpu::GpuDeviceState>,
    /// Format used by the private evaluator target. Rgba32Float is preferred
    /// when the adapter exposes it as a color target; Rgba16Float is the
    /// portable fallback and Rgba8Unorm is the final safety net.
    #[cfg_attr(not(test), allow(dead_code))]
    eval_format: wgpu::TextureFormat,
    /// Hosts share one painter across windows, and each window document has
    /// its own descriptor store whose epochs count independently.
    last_source: u64,
    last_structure_epoch: u64,
    last_surface_generation: u64,
    last_work: MotionWorkCounters,
}

impl MotionGpuResources {
    #[cfg(test)]
    pub(crate) fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> Self {
        // Tests only receive the raw device, not its adapter. Rgba16Float is
        // guaranteed as a renderable/copyable format by WebGPU and avoids
        // constructing an Rgba32Float pipeline on adapters that reject it.
        Self::new_with_policy(device, layout, None, wgpu::TextureFormat::Rgba16Float)
    }

    pub(crate) fn new_with_policy(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        policy: Option<&nana_gpu::GpuDeviceState>,
        eval_format: wgpu::TextureFormat,
    ) -> Self {
        let bind_layout = layout.clone();
        let descriptors =
            RetainedBuffer::new(device, DESCRIPTORS, TABLE_CAPACITY, Realloc::Unrecorded);
        let keyframes = RetainedBuffer::new(device, KEYFRAMES, TABLE_CAPACITY, Realloc::Unrecorded);
        let time = ShadowUniform::new(device, "nana-ui.scene.motion.time");
        let bind_group = motion_bind_group(
            device,
            &bind_layout,
            descriptors.buffer(),
            keyframes.buffer(),
            time.buffer(),
        );
        let dummy_bind_group =
            dummy_motion_bind_group(device, &bind_layout, "nana-ui.scene.motion.dummy");
        Self {
            descriptors,
            keyframes,
            time,
            follows_in_frame: false,
            ordered_uploads: false,
            uploads_invalidated: false,
            bind_layout,
            bind_group,
            dummy_bind_group,
            #[cfg(test)]
            eval: None,
            policy: policy.cloned(),
            eval_format,
            last_source: 0,
            last_structure_epoch: u64::MAX,
            last_surface_generation: 0,
            last_work: MotionWorkCounters::default(),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn bind_layout(&self) -> &wgpu::BindGroupLayout {
        &self.bind_layout
    }

    pub(crate) fn bind_group(&self) -> &wgpu::BindGroup {
        &self.bind_group
    }

    #[allow(dead_code)]
    pub(crate) fn dummy_bind_group(&self) -> &wgpu::BindGroup {
        &self.dummy_bind_group
    }

    pub fn last_work(&self) -> MotionWorkCounters {
        self.last_work
    }

    #[cfg(test)]
    pub(crate) fn sync(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, scene: &UiScene) {
        self.sync_with_work(device, queue, scene, None, None);
    }

    pub(super) fn set_follows_in_frame(&mut self, follows: bool) {
        self.follows_in_frame = follows;
    }

    pub(super) fn take_ordered_uploads(&mut self) -> bool {
        std::mem::take(&mut self.ordered_uploads)
    }

    /// Encoder copies disappear on discard, unlike frame-batch uploads.
    pub(super) fn invalidate_uploads(&mut self) {
        self.uploads_invalidated = true;
        self.descriptors.invalidate();
        self.keyframes.invalidate();
        self.time.mark_dirty();
    }

    pub(crate) fn sync_with_work(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &UiScene,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
        encoder: Option<&mut wgpu::CommandEncoder>,
    ) {
        // Queue/frame-batch writes precede every pass of a submission. Only
        // the first paint may use them for these buffers shared by all targets.
        let mut ordered = encoder.filter(|_| self.follows_in_frame);
        let mut ordered_uploads = false;
        let mut write = |buffer: &wgpu::Buffer, offset: u64, bytes: &[u8]| {
            if let Some(encoder) = ordered.as_deref_mut() {
                use wgpu::util::DeviceExt;
                let staging = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("nana-ui.scene.motion.ordered-upload"),
                    contents: bytes,
                    usage: wgpu::BufferUsages::COPY_SRC,
                });
                encoder.copy_buffer_to_buffer(&staging, 0, buffer, offset, bytes.len() as u64);
                if let Some(work) = gpu_work {
                    work.record_upload(bytes.len());
                }
                ordered_uploads = true;
            } else if let Some(work) = gpu_work {
                work.write_buffer(queue, buffer, offset, bytes);
            } else {
                queue.write_buffer(buffer, offset, bytes);
            }
        };
        self.last_work = MotionWorkCounters::default();
        let surface = scene.surface_generation();
        let epoch = scene.motion_gpu_structure_epoch();
        let source = scene.motion_gpu_source();
        let descriptors = scene.motion_gpu_descriptors();
        let keyframes = scene.motion_gpu_keyframes();
        let lost = surface != self.last_surface_generation;
        if lost {
            self.last_surface_generation = surface;
            self.last_structure_epoch = u64::MAX;
            self.descriptors.invalidate();
            self.keyframes.invalidate();
        }
        let need_descriptors = lost
            || source != self.last_source
            || epoch != self.last_structure_epoch
            || self.uploads_invalidated
            || descriptors.len() > self.descriptors.capacity()
            || keyframes.len() > self.keyframes.capacity();
        if need_descriptors {
            self.ensure_capacity(device, descriptors.len(), keyframes.len(), gpu_work);
            fill_table(&mut self.descriptors, motion_gpu_as_bytes(descriptors));
            fill_table(&mut self.keyframes, motion_gpu_as_bytes(keyframes));
            // A table that holds nothing (new, replaced, rolled back) is
            // sent whole, as one write; otherwise the blocks that changed.
            let uploaded = self.descriptors.upload_with(|rows, held, next| {
                upload_changed(held, next, |offset, bytes| {
                    write(rows.buffer(), offset, bytes)
                })
            });
            self.keyframes.upload_with(|rows, held, next| {
                upload_changed(held, next, |offset, bytes| {
                    write(rows.buffer(), offset, bytes)
                })
            });
            self.last_source = source;
            self.last_structure_epoch = epoch;
            self.uploads_invalidated = false;
            self.last_work.record_descriptor_upload(
                descriptors
                    .iter()
                    .filter(|descriptor| descriptor.is_live())
                    .count(),
                uploaded,
            );
        }
        let time = MotionGpuTime::new(scene.motion_gpu_now());
        let time_bytes: &[u8; MOTION_GPU_TIME_SIZE] =
            motion_gpu_as_bytes(std::slice::from_ref(&time))
                .try_into()
                .expect("MotionGpuTime byte size");
        self.time
            .write_if_changed_with(time_bytes, |buffer, payload| write(buffer, 0, payload));
        self.ordered_uploads |= ordered_uploads;
    }

    /// Test only. Product present must not call this.
    #[cfg(test)]
    pub(crate) fn evaluate_readback(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &UiScene,
        motion_id: u32,
        now: Duration,
    ) -> Option<MotionGpuReadback> {
        self.sync(device, queue, scene);
        let eval = self
            .eval
            .get_or_insert_with(|| MotionEval::new(device, &self.bind_layout, self.eval_format))
            .as_ref()?;
        let time = MotionGpuTime::with_eval(now, motion_id);
        let time_bytes: &[u8; MOTION_GPU_TIME_SIZE] =
            motion_gpu_as_bytes(std::slice::from_ref(&time))
                .try_into()
                .expect("MotionGpuTime byte size");
        self.time.write_if_changed(queue, None, time_bytes);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("nana-ui.scene.motion.eval.target"),
            size: wgpu::Extent3d {
                width: 5,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.eval_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nana-ui.scene.motion.eval"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("nana-ui.scene.motion.eval.pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&eval.pipeline);
            pass.set_bind_group(0, &eval.dummy_group, &[]);
            pass.set_bind_group(1, &self.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        let pixels = readback_motion(device, queue, encoder, &texture, self.eval_format);
        Some(MotionGpuReadback { pixels })
    }

    fn ensure_capacity(
        &mut self,
        device: &wgpu::Device,
        descriptors: usize,
        keyframes: usize,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        // Both, whether or not the first grew.
        let grew = self
            .descriptors
            .resize(device, gpu_work, descriptors, Resize::GrowOnly)
            | self
                .keyframes
                .resize(device, gpu_work, keyframes, Resize::GrowOnly);
        if grew {
            self.bind_group = motion_bind_group(
                device,
                &self.bind_layout,
                self.descriptors.buffer(),
                self.keyframes.buffer(),
                self.time.buffer(),
            );
        }
    }
}

#[cfg(test)]
pub(super) struct MotionGpuReadback {
    pub pixels: [[f32; 4]; 5],
}

pub(super) fn pack_motion_snap(pixel_snap: u32, transform_id: u32, opacity_id: u32) -> u32 {
    (pixel_snap & 1) | ((transform_id & 0x7fff) << 1) | ((opacity_id & 0xffff) << 16)
}

/// Make `bytes`, then zeroes to the buffer's capacity, the frame's rows of
/// `table`. The buffer must already have room for them.
fn fill_table<T: bytemuck::Pod>(table: &mut RetainedBuffer<T>, bytes: &[u8]) {
    table.begin_frame();
    let capacity = table.capacity();
    let rows = table.pending_mut();
    rows.resize(capacity, T::zeroed());
    bytemuck::cast_slice_mut::<T, u8>(rows)[..bytes.len()].copy_from_slice(bytes);
}

#[cfg(test)]
pub(super) fn motion_bind_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    motion_bind_layout_for_policy(device, None)
}

pub(crate) fn motion_bind_layout_for_policy(
    device: &wgpu::Device,
    policy: Option<&nana_gpu::GpuDeviceState>,
) -> wgpu::BindGroupLayout {
    if let Some(policy) = policy {
        let stages = &[
            nana_gpu::ShaderStage::Vertex,
            nana_gpu::ShaderStage::Fragment,
        ];
        let table = nana_gpu::ResourceTable::new(vec![
            nana_gpu::LogicalBinding::new(
                0,
                nana_gpu::LogicalBindingType::StorageBuffer { read_only: true },
                stages,
            ),
            nana_gpu::LogicalBinding::new(
                1,
                nana_gpu::LogicalBindingType::StorageBuffer { read_only: true },
                stages,
            ),
            nana_gpu::LogicalBinding::new(2, nana_gpu::LogicalBindingType::UniformBuffer, stages)
                .min_size(MOTION_GPU_TIME_SIZE as u64),
        ])
        .expect("motion logical table is valid")
        .for_generation(policy.generation());
        let logical = nana_gpu::__framework::logical_layout(device, policy.generation(), &table)
            .expect("motion logical layout matches the device");
        return nana_gpu::__framework::resource_layout(&logical).clone();
    }
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("nana-ui.scene.motion.layout"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(MOTION_GPU_TIME_SIZE as u64),
                },
                count: None,
            },
        ],
    })
}

pub(crate) fn motion_layout_key() -> u64 {
    let stages = &[
        nana_gpu::ShaderStage::Vertex,
        nana_gpu::ShaderStage::Fragment,
    ];
    nana_gpu::ResourceTable::new(vec![
        nana_gpu::LogicalBinding::new(
            0,
            nana_gpu::LogicalBindingType::StorageBuffer { read_only: true },
            stages,
        ),
        nana_gpu::LogicalBinding::new(
            1,
            nana_gpu::LogicalBindingType::StorageBuffer { read_only: true },
            stages,
        ),
        nana_gpu::LogicalBinding::new(2, nana_gpu::LogicalBindingType::UniformBuffer, stages)
            .min_size(MOTION_GPU_TIME_SIZE as u64),
    ])
    .expect("motion logical table is valid")
    .layout_key()
}

pub(crate) fn dummy_motion_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    label_prefix: &str,
) -> wgpu::BindGroup {
    let descriptors = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(&format!("{label_prefix}.descriptors")),
        size: MOTION_GPU_DESCRIPTOR_SIZE as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let keyframes = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(&format!("{label_prefix}.keyframes")),
        size: MOTION_GPU_KEYFRAME_SIZE as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let time = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(&format!("{label_prefix}.time")),
        size: MOTION_GPU_TIME_SIZE as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    motion_bind_group(device, layout, &descriptors, &keyframes, &time)
}

fn motion_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    descriptors: &wgpu::Buffer,
    keyframes: &wgpu::Buffer,
    time: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nana-ui.scene.motion.bind"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: descriptors.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: keyframes.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: time.as_entire_binding(),
            },
        ],
    })
}

/// The readback evaluator: a full-screen pass that writes one motion sample.
#[cfg(test)]
struct MotionEval {
    pipeline: wgpu::RenderPipeline,
    dummy_group: wgpu::BindGroup,
}

#[cfg(test)]
impl MotionEval {
    fn new(
        device: &wgpu::Device,
        motion: &wgpu::BindGroupLayout,
        format: wgpu::TextureFormat,
    ) -> Option<Self> {
        let dummy_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nana-ui.scene.motion.dummy.layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(16),
                },
                count: None,
            }],
        });
        let dummy_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nana-ui.scene.motion.dummy.uniform"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let dummy_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nana-ui.scene.motion.dummy.bind"),
            layout: &dummy_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: dummy_uniform.as_entire_binding(),
            }],
        });
        let pipeline = try_create_eval_pipeline(device, &dummy_layout, motion, format)?;
        Some(Self {
            pipeline,
            dummy_group,
        })
    }
}

#[cfg(test)]
fn try_create_eval_pipeline(
    device: &wgpu::Device,
    dummy: &wgpu::BindGroupLayout,
    motion: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> Option<wgpu::RenderPipeline> {
    let shader = super::wgsl::program_joined!(
        "nana-ui.scene.motion.eval.shader",
        [super::wgsl::MOTION, include_str!("shader/motion_eval.wgsl")]
    );
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("nana-ui.scene.motion.eval.pipeline"),
        bind_group_layouts: &[Some(dummy), Some(motion)],
        immediate_size: 0,
    });
    shader
        .try_pipeline(
            device,
            "motion_eval_vs",
            "motion_eval_fs",
            &[],
            |vs_module, vs_ep, fs_module, fs_ep, _| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("nana-ui.scene.motion.eval"),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: vs_module,
                        entry_point: Some(vs_ep),
                        buffers: &[],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: fs_module,
                        entry_point: Some(fs_ep),
                        targets: &[Some(wgpu::ColorTargetState {
                            format,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
            },
        )
        .ok()
}

#[cfg(test)]
fn readback_motion(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mut encoder: wgpu::CommandEncoder,
    texture: &wgpu::Texture,
    format: wgpu::TextureFormat,
) -> [[f32; 4]; 5] {
    let bytes_per_row = 256u32;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("nana-ui.scene.motion.eval.readback"),
        size: u64::from(bytes_per_row),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(1),
            },
        },
        wgpu::Extent3d {
            width: 5,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    let index = queue.submit(Some(encoder.finish()));
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    let _ = device.poll(wgpu::PollType::Wait {
        submission_index: Some(index),
        timeout: Some(std::time::Duration::from_secs(10)),
    });
    let data = slice
        .get_mapped_range()
        .expect("motion eval readback must be mapped");
    let mut pixels = [[0.0f32; 4]; 5];
    let bytes_per_pixel = match format {
        wgpu::TextureFormat::Rgba32Float => 16,
        wgpu::TextureFormat::Rgba16Float => 8,
        wgpu::TextureFormat::Rgba8Unorm => 4,
        _ => panic!("unsupported motion readback format {format:?}"),
    };
    for (i, pixel) in pixels.iter_mut().enumerate() {
        let offset = i * bytes_per_pixel;
        match format {
            wgpu::TextureFormat::Rgba32Float => {
                let mut words = [0u8; 16];
                words.copy_from_slice(&data[offset..offset + 16]);
                *pixel = bytemuck::cast(words);
            }
            wgpu::TextureFormat::Rgba16Float => {
                for (channel, value) in pixel.iter_mut().enumerate() {
                    let start = offset + channel * 2;
                    let bits = u16::from_le_bytes([data[start], data[start + 1]]);
                    *value = f16_to_f32(bits);
                }
            }
            wgpu::TextureFormat::Rgba8Unorm => {
                for (channel, value) in pixel.iter_mut().enumerate() {
                    *value = f32::from(data[offset + channel]) / 255.0;
                }
            }
            _ => unreachable!(),
        }
    }
    pixels
}

/// Decode an IEEE-754 binary16 value without pulling a float16 dependency into
/// the renderer. Motion values are small, but handling subnormals and infinities
/// keeps this helper correct for every shader result.
#[cfg(test)]
fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits & 0x8000) << 16;
    let exponent = (bits >> 10) & 0x1f;
    let fraction = u32::from(bits & 0x03ff);
    let value = if exponent == 0 {
        if fraction == 0 {
            sign
        } else {
            let mut fraction = fraction;
            let mut exponent = -14i32;
            while fraction & 0x0400 == 0 {
                fraction <<= 1;
                exponent -= 1;
            }
            let mantissa = fraction & 0x03ff;
            sign | (u32::try_from(exponent + 127).unwrap_or(0) << 23) | (mantissa << 13)
        }
    } else if exponent == 0x1f {
        sign | 0x7f80_0000 | (fraction << 13)
    } else {
        sign | (u32::from(exponent) + 112) << 23 | (fraction << 13)
    };
    f32::from_bits(value)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use nana_ui_core::{
        LayoutStyle, PaintMat4, PaintTransform,
        motion::{
            AnimatableProperty, AnimationDirection, AnimationFillMode, AnimationIteration,
            AnimationPlayState, AnimationPlayback, DecayParams, Easing, FilterValue, Keyframe,
            MotionCodecId, MotionCurve, MotionDescriptorStore, MotionHandle, MotionSample,
            MotionTo, MotionTrack, MotionTrackId, MotionValue, SpringParams, StepJump,
            evaluate_track,
        },
    };
    use nana_ui_runtime::scene_contract::ExtractedNode;
    use nana_ui_runtime::{
        AnimationId, AnimationSpec, ComputedStyle, DocumentId, LayoutBox, MutationQueue, NodeKind,
        NodeStyle, StableNodeId, UiWorld,
    };
    use nana_ui_scene::{AffineTransform, UiScene};

    use super::super::{
        ScenePaintViewport, SceneWgpuPainter,
        tests::{paint_scene_rgba, test_device},
    };
    use super::*;

    /// Rgba16Float is the portable evaluator target. Half-float precision is
    /// relative, so retain a small absolute floor and scale the tolerance for
    /// larger transform translations. Adapters with Rgba32Float stay tighter.
    const GPU_CPU_ABS_TOL: f32 = 5e-3;
    const GPU_CPU_REL_TOL: f32 = 1e-3;

    fn gpu_cpu_close(actual: f32, expected: f32) -> bool {
        (actual - expected).abs() <= GPU_CPU_ABS_TOL.max(expected.abs() * GPU_CPU_REL_TOL)
    }

    fn id(value: u64) -> StableNodeId {
        StableNodeId::new(value).unwrap()
    }

    fn projective_motion_fixture_with_target(
        now: Duration,
        target: PaintTransform,
    ) -> (UiWorld, UiScene, UiScene, MotionHandle, MotionValue) {
        let projective = PaintMat4::perspective(800.0)
            .expect("perspective")
            .then(PaintMat4::rotate_y(30_f32.to_radians()));
        projective_motion_fixture_with_target_and_base(now, target, projective)
    }

    fn projective_motion_fixture_with_target_and_base(
        now: Duration,
        target: PaintTransform,
        projective: PaintMat4,
    ) -> (UiWorld, UiScene, UiScene, MotionHandle, MotionValue) {
        projective_motion_fixture_with_range_and_base(
            now,
            PaintTransform::default(),
            target,
            projective,
        )
    }

    fn projective_motion_fixture_with_range_and_base(
        now: Duration,
        from: PaintTransform,
        target: PaintTransform,
        projective: PaintMat4,
    ) -> (UiWorld, UiScene, UiScene, MotionHandle, MotionValue) {
        let parent = id(1);
        let node = id(2);
        let spec = AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            node,
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Transform)
        .with_range(
            MotionValue::Transform(from),
            MotionTo::Value(MotionValue::Transform(target)),
        );
        let mut world = UiWorld::new();
        let mut queue = MutationQueue::new();
        queue.create(parent, DocumentId::new(1).unwrap(), NodeKind::Document);
        queue.create(
            node,
            DocumentId::new(1).unwrap(),
            NodeKind::Element { tag: "div".into() },
        );
        queue.insert(parent, node, None);
        queue.write_layout(
            parent,
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 128.0,
                height: 96.0,
            },
        );
        queue.write_layout(
            node,
            LayoutBox {
                x: 20.0,
                y: 20.0,
                width: 48.0,
                height: 32.0,
            },
        );
        queue.set_style(
            parent,
            NodeStyle {
                layout: std::sync::Arc::new(LayoutStyle {
                    transforms: nana_ui_core::TransformStyle {
                        transform_3d: Some(projective),
                        ..Default::default()
                    }
                    .into(),
                    ..LayoutStyle::default()
                }),
                ..NodeStyle::default()
            },
        );
        queue.set_style(
            node,
            NodeStyle {
                layout: std::sync::Arc::new(
                    LayoutStyle {
                        transforms: nana_ui_core::TransformStyle {
                            origin: Some(nana_ui_core::TransformOrigin {
                                x: nana_ui_core::LengthSpec::Percent(25.0),
                                y: nana_ui_core::LengthSpec::Percent(75.0),
                            }),
                            ..Default::default()
                        }
                        .into(),
                        ..LayoutStyle::default()
                    }
                    .background([1.0, 0.0, 0.0, 1.0]),
                ),
                ..NodeStyle::default()
            },
        );
        queue.start_animation(spec);
        world.commit(queue).unwrap();
        world.advance_animations(Duration::ZERO);
        let mut extracted = world.extract_nodes(&[parent, node]);
        for extracted_node in &mut extracted {
            extracted_node.style = std::sync::Arc::new(ComputedStyle {
                background: (extracted_node.id == node).then_some([1.0, 0.0, 0.0, 1.0]),
                ..ComputedStyle::default()
            });
        }
        let mut scene = UiScene::new();
        scene.apply_delta(extracted.clone(), []);
        scene.apply_presentation(
            world.presentation_store(),
            now,
            Some(world.motion_descriptors()),
        );
        let handle = world
            .motion_descriptors()
            .handle_for(nana_ui_core::motion::MotionTrackId::new(1).unwrap())
            .expect("transform descriptor");
        let value = world
            .motion_descriptors()
            .evaluate(handle, now)
            .expect("transform sample")
            .value;
        let MotionValue::Transform(value) = value else {
            panic!("expected transform sample")
        };

        let mut reference_nodes = extracted;
        let reference = reference_nodes
            .iter_mut()
            .find(|extracted_node| extracted_node.id == node)
            .expect("animated node");
        std::sync::Arc::make_mut(&mut reference.source_style.layout)
            .transforms
            .transform = Some(value);
        let mut reference_scene = UiScene::new();
        reference_scene.apply_delta(reference_nodes, []);
        (
            world,
            scene,
            reference_scene,
            handle,
            MotionValue::Transform(value),
        )
    }

    fn projective_motion_fixture(
        now: Duration,
    ) -> (UiWorld, UiScene, UiScene, MotionHandle, MotionValue) {
        projective_motion_fixture_with_target(
            now,
            PaintTransform {
                a: 1.4,
                b: 0.08,
                c: -0.12,
                d: 0.82,
                e: 12.0,
                f: 5.0,
            },
        )
    }

    fn opacity_spec(curve: MotionCurve, to: MotionTo) -> AnimationSpec {
        AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            id(1),
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_curve(curve)
        .with_range(MotionValue::Scalar(0.0), to)
    }

    fn motion_track_scene(
        spec: AnimationSpec,
        present_at: Duration,
    ) -> (UiWorld, UiScene, MotionHandle, MotionTrack) {
        let track = spec.to_motion_track().expect("valid motion track");
        let track_id = MotionTrackId::new(spec.id.get()).unwrap();
        let mut world = UiWorld::new();
        let node = spec.target;
        let mut queue = MutationQueue::new();
        queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
        queue.start_animation(spec);
        world.commit(queue).unwrap();
        world.advance_animations(Duration::ZERO);
        let mut extracted: Vec<ExtractedNode> = world.extract_nodes(&[node]);
        extracted[0].layout = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 64.0,
            height: 64.0,
        };
        extracted[0].source_style = NodeStyle {
            layout: std::sync::Arc::new(LayoutStyle::default().background([1.0, 0.0, 0.0, 1.0])),
            ..extracted[0].source_style.clone()
        };
        extracted[0].style = std::sync::Arc::new(ComputedStyle {
            background: Some([1.0, 0.0, 0.0, 1.0]),
            ..ComputedStyle::default()
        });
        let mut scene = UiScene::new();
        scene.apply_delta(extracted, []);
        scene.apply_presentation(
            world.presentation_store(),
            present_at,
            Some(world.motion_descriptors()),
        );
        let handle = world
            .motion_descriptors()
            .handle_for(track_id)
            .expect("motion descriptor handle");
        (world, scene, handle, track)
    }

    fn shader_track_scene(
        spec: AnimationSpec,
        present_at: Duration,
    ) -> (MotionDescriptorStore, UiScene, MotionHandle, MotionTrack) {
        let track = spec.to_motion_track().expect("valid motion track");
        let codec = MotionCodecId::for_compositor_property(track.property)
            .expect("GPU shader motion codec");
        let mut store = MotionDescriptorStore::new();
        let handle = store
            .bind_shader(&track, codec)
            .expect("shader motion descriptor handle");
        let mut world = UiWorld::new();
        let node = spec.target;
        let mut queue = MutationQueue::new();
        queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
        world.commit(queue).unwrap();
        let mut extracted: Vec<ExtractedNode> = world.extract_nodes(&[node]);
        extracted[0].layout = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 64.0,
            height: 64.0,
        };
        let mut scene = UiScene::new();
        scene.apply_delta(extracted, []);
        scene.apply_presentation(world.presentation_store(), present_at, Some(&store));
        (store, scene, handle, track)
    }

    fn compositor_motion_scene(
        spec: AnimationSpec,
        present_at: Duration,
    ) -> (UiWorld, UiScene, MotionHandle, MotionTrack) {
        let node = spec.target;
        let (world, scene, handle, track) = motion_track_scene(spec, present_at);
        let layer = scene
            .compositor_layer(node)
            .expect("promoted compositor layer");
        assert_eq!(layer.bindings[0].handle(), handle);
        (world, scene, handle, track)
    }

    fn animated_opacity_scene(now: Duration) -> (UiWorld, UiScene, MotionHandle) {
        let (world, scene, handle, _) = compositor_motion_scene(
            opacity_spec(
                MotionCurve::Easing(Easing::Linear),
                MotionTo::Value(MotionValue::Scalar(1.0)),
            ),
            now,
        );
        (world, scene, handle)
    }

    fn assert_cpu_samples_match(via_desc: &MotionSample, via_track: &MotionSample, label: &str) {
        assert_eq!(
            via_desc.applies, via_track.applies,
            "{label}: evaluate_descriptor applies != evaluate_track"
        );
        assert!(
            gpu_cpu_close(via_desc.progress, via_track.progress),
            "{label}: evaluate_descriptor progress {} != evaluate_track {}",
            via_desc.progress,
            via_track.progress
        );
        match (via_desc.value, via_track.value) {
            (MotionValue::Scalar(left), MotionValue::Scalar(right)) => {
                assert!(
                    gpu_cpu_close(left, right),
                    "{label}: evaluate_descriptor {left} != evaluate_track {right}"
                );
            }
            (MotionValue::Color(left), MotionValue::Color(right)) => {
                for ch in 0..4 {
                    assert!(
                        gpu_cpu_close(left[ch], right[ch]),
                        "{label}: evaluate_descriptor color[{ch}] {} != evaluate_track {}",
                        left[ch],
                        right[ch]
                    );
                }
            }
            (MotionValue::Transform(left), MotionValue::Transform(right)) => {
                for (name, l, r) in [
                    ("a", left.a, right.a),
                    ("b", left.b, right.b),
                    ("c", left.c, right.c),
                    ("d", left.d, right.d),
                    ("e", left.e, right.e),
                    ("f", left.f, right.f),
                ] {
                    assert!(
                        gpu_cpu_close(l, r),
                        "{label}: evaluate_descriptor {name} {l} != evaluate_track {r}"
                    );
                }
            }
            (MotionValue::Filter(left), MotionValue::Filter(right)) => {
                for ch in 0..FilterValue::CHANNELS {
                    assert!(
                        gpu_cpu_close(left.0[ch], right.0[ch]),
                        "{label}: evaluate_descriptor filter[{ch}] {} != evaluate_track {}",
                        left.0[ch],
                        right.0[ch]
                    );
                }
            }
            (left, right) => assert_eq!(left, right, "{label}: CPU value kinds"),
        }
    }

    fn assert_gpu_matches_cpu(cpu: &MotionSample, readback: &MotionGpuReadback, label: &str) {
        match cpu.value {
            MotionValue::Scalar(expected) => {
                assert!(
                    gpu_cpu_close(readback.pixels[0][0], expected),
                    "{label}: cpu scalar {expected} gpu {}",
                    readback.pixels[0][0]
                );
            }
            MotionValue::Color(expected) => {
                for (ch, &want) in expected.iter().enumerate() {
                    assert!(
                        gpu_cpu_close(readback.pixels[0][ch], want),
                        "{label}: cpu color[{ch}] {} gpu {}",
                        want,
                        readback.pixels[0][ch]
                    );
                }
            }
            MotionValue::Transform(expected) => {
                let gpu = [
                    readback.pixels[0][0],
                    readback.pixels[0][1],
                    readback.pixels[0][2],
                    readback.pixels[0][3],
                    readback.pixels[1][0],
                    readback.pixels[1][1],
                ];
                let cpu_channels = [
                    expected.a, expected.b, expected.c, expected.d, expected.e, expected.f,
                ];
                for (name, cpu_v, gpu_v) in ["a", "b", "c", "d", "e", "f"]
                    .into_iter()
                    .zip(cpu_channels)
                    .zip(gpu)
                    .map(|((name, cpu_v), gpu_v)| (name, cpu_v, gpu_v))
                {
                    assert!(
                        gpu_cpu_close(cpu_v, gpu_v),
                        "{label}: cpu {name} {cpu_v} gpu {gpu_v}"
                    );
                }
            }
            MotionValue::Filter(expected) => {
                let gpu = [
                    readback.pixels[0][0],
                    readback.pixels[0][1],
                    readback.pixels[0][2],
                    readback.pixels[0][3],
                    readback.pixels[2][0],
                    readback.pixels[2][1],
                    readback.pixels[2][2],
                    readback.pixels[2][3],
                    readback.pixels[3][0],
                    readback.pixels[3][1],
                    readback.pixels[3][2],
                    readback.pixels[3][3],
                    readback.pixels[4][0],
                    readback.pixels[4][1],
                ];
                for (ch, &want) in expected.0.iter().enumerate() {
                    assert!(
                        gpu_cpu_close(gpu[ch], want),
                        "{label}: cpu filter[{ch}] {} gpu {}",
                        want,
                        gpu[ch]
                    );
                }
            }
            MotionValue::Clip(expected) => {
                let cpu_channels = [
                    expected.x,
                    expected.y,
                    expected.width,
                    expected.height,
                    expected.radii[0],
                    expected.radii[1],
                    expected.radii[2],
                    expected.radii[3],
                ];
                let gpu = [
                    readback.pixels[0][0],
                    readback.pixels[0][1],
                    readback.pixels[0][2],
                    readback.pixels[0][3],
                    readback.pixels[2][0],
                    readback.pixels[2][1],
                    readback.pixels[2][2],
                    readback.pixels[2][3],
                ];
                for (name, cpu_v, gpu_v) in ["x", "y", "width", "height", "r0", "r1", "r2", "r3"]
                    .into_iter()
                    .zip(cpu_channels)
                    .zip(gpu)
                    .map(|((name, cpu_v), gpu_v)| (name, cpu_v, gpu_v))
                {
                    assert!(
                        gpu_cpu_close(gpu_v, cpu_v),
                        "{label}: cpu clip {name} {cpu_v} gpu {gpu_v}"
                    );
                }
            }
            other => panic!("{label}: unsupported CPU value {other:?}"),
        }
        assert!(
            gpu_cpu_close(readback.pixels[1][2], cpu.progress),
            "{label}: cpu progress {} gpu {}",
            cpu.progress,
            readback.pixels[1][2]
        );
        assert_eq!(
            readback.pixels[1][3],
            if cpu.applies { 1.0 } else { 0.0 },
            "{label}: applies"
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "parity fixture: GPU harness plus one descriptor store, track, and timestamps"
    )]
    fn assert_store_cpu_gpu_eval_parity(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        store: &MotionDescriptorStore,
        scene: &UiScene,
        handle: MotionHandle,
        track: &MotionTrack,
        timestamps: &[Duration],
        label: &str,
    ) {
        let mut gpu = MotionGpuResources::new(device, &motion_bind_layout(device));
        for now in timestamps {
            let via_desc = store.evaluate(handle, *now).expect("evaluate_descriptor");
            let via_track = evaluate_track(track, *now);
            let stamp = format!("{label} @{}ms", now.as_millis());
            assert_cpu_samples_match(&via_desc, &via_track, &stamp);
            let readback = gpu
                .evaluate_readback(device, queue, scene, handle.index().saturating_add(1), *now)
                .expect("evaluate_readback");
            assert_gpu_matches_cpu(&via_desc, &readback, &stamp);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "parity fixture: GPU harness plus one track and its timestamps"
    )]
    fn assert_cpu_gpu_eval_parity(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        world: &UiWorld,
        scene: &UiScene,
        handle: MotionHandle,
        track: &MotionTrack,
        timestamps: &[Duration],
        label: &str,
    ) {
        assert_store_cpu_gpu_eval_parity(
            device,
            queue,
            world.motion_descriptors(),
            scene,
            handle,
            track,
            timestamps,
            label,
        );
    }

    fn assert_scalar_not_linear(cpu: &MotionSample, linear: f32, label: &str) {
        let MotionValue::Scalar(value) = cpu.value else {
            panic!("{label}: expected scalar CPU sample");
        };
        assert!(
            (value - linear).abs() > 0.04,
            "{label}: CPU {value} is too close to linear {linear}; this timestamp does not exercise the curve"
        );
    }

    fn paint_once(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        painter: &mut SceneWgpuPainter,
        scene: &UiScene,
    ) {
        let viewport = ScenePaintViewport {
            logical_size: [64.0, 64.0],
            physical_size: [64, 64],
            scale_factor: 1.0,
            scene_origin: [0.0, 0.0],
            target_origin: [0.0, 0.0],
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear: true,
        };
        let view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("nana-ui.motion.paint"),
                size: wgpu::Extent3d {
                    width: 64,
                    height: 64,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nana-ui.motion.paint.encoder"),
        });
        painter
            .paint_encoder(scene, &mut encoder, &view, viewport, None, None)
            .unwrap();
        queue.submit(Some(encoder.finish()));
    }

    #[test]
    fn gpu_evaluate_matches_cpu_after_a_long_epoch() {
        let (device, queue) = test_device();
        let start = Duration::from_secs(5 * 24 * 60 * 60) + Duration::from_millis(950);
        let duration = Duration::from_millis(400);
        let delay = Duration::from_millis(40);
        let spec = AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            id(1),
            start,
            duration,
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_delay(delay)
        .with_range(
            MotionValue::Scalar(0.0),
            MotionTo::Value(MotionValue::Scalar(1.0)),
        );
        let active = start + delay + Duration::from_millis(100);
        let (world, scene, handle, track) = compositor_motion_scene(spec, active);
        assert_cpu_gpu_eval_parity(
            &device,
            &queue,
            &world,
            &scene,
            handle,
            &track,
            &[
                start + Duration::from_millis(20),
                active,
                start + delay + duration,
            ],
            "long-epoch",
        );
    }

    #[test]
    fn gpu_paused_clock_matches_cpu_after_a_long_epoch() {
        let (device, queue) = test_device();
        let start = Duration::from_secs(5 * 24 * 60 * 60) + Duration::from_millis(950);
        let paused_at = start + Duration::from_millis(100);
        let spec = AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            id(1),
            start,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_range(
            MotionValue::Scalar(0.0),
            MotionTo::Value(MotionValue::Scalar(1.0)),
        )
        .with_playback(AnimationPlayback {
            iteration_count: AnimationIteration::ONCE,
            direction: AnimationDirection::Normal,
            fill_mode: AnimationFillMode::None,
            play_state: AnimationPlayState::Paused,
            paused_at: Some(paused_at),
        });
        // A paused track changes at no later clock, so its layer holds the
        // sampled value and no shader id. Its descriptor is packed all the
        // same, and that is what this evaluates.
        let (world, scene, handle, track) = motion_track_scene(spec, paused_at);
        let layer = scene.compositor_layer(id(1)).expect("promoted layer");
        assert_eq!(layer.bindings[0].handle().generation(), 0);
        assert_cpu_gpu_eval_parity(
            &device,
            &queue,
            &world,
            &scene,
            handle,
            &track,
            &[paused_at + Duration::from_secs(2)],
            "long-epoch-paused",
        );
    }

    #[test]
    fn gpu_evaluate_matches_cpu_descriptor() {
        let (device, queue) = test_device();
        let now = Duration::from_millis(200);
        let (world, scene, handle) = animated_opacity_scene(Duration::from_millis(16));
        let cpu = world
            .motion_descriptors()
            .evaluate(handle, now)
            .expect("cpu evaluate");
        let mut gpu = MotionGpuResources::new(&device, &motion_bind_layout(&device));
        let readback = gpu
            .evaluate_readback(
                &device,
                &queue,
                &scene,
                handle.index().saturating_add(1),
                now,
            )
            .expect("gpu evaluate");
        match cpu.value {
            MotionValue::Scalar(expected) => {
                assert!(
                    (readback.pixels[0][0] - expected).abs() < 1e-3,
                    "cpu {expected} gpu {}",
                    readback.pixels[0][0]
                );
            }
            other => panic!("expected scalar, got {other:?}"),
        }
        assert!((readback.pixels[1][2] - cpu.progress).abs() < 1e-3);
        assert_eq!(readback.pixels[1][3], if cpu.applies { 1.0 } else { 0.0 });
    }

    #[test]
    fn gpu_evaluate_matches_cpu_cubic_bezier() {
        let (device, queue) = test_device();
        let (world, scene, handle, track) = compositor_motion_scene(
            opacity_spec(
                MotionCurve::Easing(Easing::CubicBezier([0.2, 0.8, 0.2, 1.0])),
                MotionTo::Value(MotionValue::Scalar(1.0)),
            ),
            Duration::from_millis(16),
        );
        let mid = Duration::from_millis(200);
        let via_desc = world
            .motion_descriptors()
            .evaluate(handle, mid)
            .expect("evaluate_descriptor");
        assert_scalar_not_linear(&via_desc, 0.5, "cubic-bezier @200ms");
        assert_cpu_gpu_eval_parity(
            &device,
            &queue,
            &world,
            &scene,
            handle,
            &track,
            &[Duration::from_millis(100), mid],
            "cubic-bezier",
        );
    }

    #[test]
    fn gpu_evaluate_matches_cpu_steps() {
        let (device, queue) = test_device();
        let (world, scene, handle, track) = compositor_motion_scene(
            opacity_spec(
                MotionCurve::Steps {
                    count: 4,
                    jump: StepJump::End,
                },
                MotionTo::Value(MotionValue::Scalar(1.0)),
            ),
            Duration::from_millis(16),
        );
        let mid = Duration::from_millis(150);
        let via_desc = world
            .motion_descriptors()
            .evaluate(handle, mid)
            .expect("evaluate_descriptor");
        assert_scalar_not_linear(&via_desc, 0.375, "steps @150ms");
        assert_cpu_gpu_eval_parity(
            &device,
            &queue,
            &world,
            &scene,
            handle,
            &track,
            &[Duration::from_millis(50), mid],
            "steps",
        );
    }

    #[test]
    fn gpu_evaluate_matches_cpu_spring() {
        let (device, queue) = test_device();
        // Underdamped so WGSL hits the sin/cos branch (zeta ≈ 0.45).
        let (world, scene, handle, track) = compositor_motion_scene(
            opacity_spec(
                MotionCurve::Spring(SpringParams::new(180.0, 12.0, 1.0)),
                MotionTo::Value(MotionValue::Scalar(1.0)),
            ),
            Duration::from_millis(16),
        );
        let mid = Duration::from_millis(80);
        let via_desc = world
            .motion_descriptors()
            .evaluate(handle, mid)
            .expect("evaluate_descriptor");
        assert_scalar_not_linear(&via_desc, 0.2, "spring @80ms");
        assert_cpu_gpu_eval_parity(
            &device,
            &queue,
            &world,
            &scene,
            handle,
            &track,
            &[mid, Duration::from_millis(120)],
            "spring",
        );
    }

    #[test]
    fn gpu_evaluate_matches_cpu_decay() {
        let (device, queue) = test_device();
        let mut spec = opacity_spec(
            MotionCurve::Decay(DecayParams::new(0.2)),
            MotionTo::Value(MotionValue::Scalar(1.0)),
        );
        spec.velocity = MotionValue::Scalar(5.0);
        let (world, scene, handle, track) =
            compositor_motion_scene(spec, Duration::from_millis(16));
        let mid = Duration::from_millis(60);
        let via_desc = world
            .motion_descriptors()
            .evaluate(handle, mid)
            .expect("evaluate_descriptor");
        assert_scalar_not_linear(&via_desc, 0.15, "decay @60ms");
        assert_cpu_gpu_eval_parity(
            &device,
            &queue,
            &world,
            &scene,
            handle,
            &track,
            &[Duration::from_millis(40), mid],
            "decay",
        );
    }

    #[test]
    fn gpu_evaluate_matches_cpu_keyframes() {
        let (device, queue) = test_device();
        let (world, scene, handle, track) = compositor_motion_scene(
            opacity_spec(
                MotionCurve::Easing(Easing::Linear),
                MotionTo::Keyframes(vec![
                    Keyframe {
                        offset: 0.0,
                        value: MotionValue::Scalar(0.0),
                        easing: None,
                    },
                    Keyframe {
                        offset: 0.4,
                        value: MotionValue::Scalar(0.8),
                        easing: Some(Easing::EaseOutCubic),
                    },
                    Keyframe {
                        offset: 1.0,
                        value: MotionValue::Scalar(0.2),
                        easing: Some(Easing::CubicBezier([0.2, 0.8, 0.2, 1.0])),
                    },
                ]),
            ),
            Duration::from_millis(16),
        );
        let mid = Duration::from_millis(160);
        let via_desc = world
            .motion_descriptors()
            .evaluate(handle, mid)
            .expect("evaluate_descriptor");
        assert_scalar_not_linear(&via_desc, 0.4, "keyframes @160ms");
        assert_cpu_gpu_eval_parity(
            &device,
            &queue,
            &world,
            &scene,
            handle,
            &track,
            &[Duration::from_millis(80), mid],
            "keyframes",
        );
    }

    #[test]
    fn gpu_evaluate_matches_cpu_dense_keyframes() {
        let (device, queue) = test_device();
        let stops = (0..=64)
            .map(|i| Keyframe {
                offset: i as f32 / 64.0,
                value: MotionValue::Scalar(0.5 + 0.4 * (i as f32 * 0.3).sin()),
                easing: Some(Easing::Linear),
            })
            .collect();
        let (world, scene, handle, track) = compositor_motion_scene(
            opacity_spec(
                MotionCurve::Easing(Easing::Linear),
                MotionTo::Keyframes(stops),
            ),
            Duration::from_millis(16),
        );
        let times: Vec<_> = (0..=100).map(|i| Duration::from_millis(i * 4)).collect();
        assert_cpu_gpu_eval_parity(
            &device,
            &queue,
            &world,
            &scene,
            handle,
            &track,
            &times,
            "dense keyframes",
        );
    }

    #[test]
    fn gpu_evaluate_matches_cpu_color_and_background() {
        let (device, queue) = test_device();
        let color_spec = AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            id(1),
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Color)
        .with_curve(MotionCurve::Easing(Easing::CubicBezier([
            0.2, 0.8, 0.2, 1.0,
        ])))
        .with_range(
            MotionValue::Color([0.1, 0.2, 0.9, 0.4]),
            MotionTo::Value(MotionValue::Color([0.9, 0.7, 0.2, 1.0])),
        );
        let (store, scene, handle, track) =
            shader_track_scene(color_spec, Duration::from_millis(16));
        assert_store_cpu_gpu_eval_parity(
            &device,
            &queue,
            &store,
            &scene,
            handle,
            &track,
            &[
                Duration::ZERO,
                Duration::from_millis(100),
                Duration::from_millis(250),
                Duration::from_millis(400),
            ],
            "color-bezier",
        );

        let bg_spec = AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            id(1),
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Background)
        .with_range(
            MotionValue::Color([0.0, 0.2, 0.4, 1.0]),
            MotionTo::Keyframes(vec![
                Keyframe {
                    offset: 0.0,
                    value: MotionValue::Color([0.0, 0.2, 0.4, 1.0]),
                    easing: Some(Easing::EaseOutCubic),
                },
                Keyframe {
                    offset: 0.5,
                    value: MotionValue::Color([0.8, 0.4, 0.1, 0.75]),
                    easing: Some(Easing::EaseInOutCubic),
                },
                Keyframe {
                    offset: 1.0,
                    value: MotionValue::Color([0.2, 0.9, 0.6, 1.0]),
                    easing: None,
                },
            ]),
        );
        let (store, scene, handle, track) = shader_track_scene(bg_spec, Duration::from_millis(16));
        assert_store_cpu_gpu_eval_parity(
            &device,
            &queue,
            &store,
            &scene,
            handle,
            &track,
            &[
                Duration::from_millis(80),
                Duration::from_millis(200),
                Duration::from_millis(320),
                Duration::from_millis(400),
            ],
            "background-keyframes",
        );
    }

    #[test]
    fn gpu_evaluate_matches_cpu_filter() {
        let (device, queue) = test_device();
        let target_filter = FilterValue([
            1.6,   // brightness
            0.4,   // saturate
            1.35,  // contrast
            135.0, // hue_rotate_deg
            0.75,  // invert
            0.65,  // opacity
            12.0,  // blur_radius
            -6.0,  // shadow offset_x
            10.0,  // shadow offset_y
            14.0,  // shadow blur
            0.9,   // shadow r
            0.35,  // shadow g
            0.15,  // shadow b
            0.8,   // shadow a
        ]);
        let mut spring_spec = AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            id(1),
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Filter)
        .with_curve(MotionCurve::Spring(SpringParams::new(180.0, 12.0, 1.0)))
        .with_range(
            MotionValue::Filter(FilterValue::IDENTITY),
            MotionTo::Value(MotionValue::Filter(target_filter)),
        );
        spring_spec.velocity = MotionValue::Filter(FilterValue([0.0; FilterValue::CHANNELS]));
        let (world, scene, handle, track) =
            motion_track_scene(spring_spec, Duration::from_millis(16));
        assert_cpu_gpu_eval_parity(
            &device,
            &queue,
            &world,
            &scene,
            handle,
            &track,
            &[
                Duration::ZERO,
                Duration::from_millis(80),
                Duration::from_millis(160),
                Duration::from_millis(320),
            ],
            "filter-spring",
        );

        let mid_filter = FilterValue([
            0.7, 1.8, 0.85, -45.0, 0.25, 0.9, 6.0, 4.0, -5.0, 8.0, 0.2, 0.8, 0.95, 0.5,
        ]);
        let keyframe_spec = AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            id(1),
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Filter)
        .with_range(
            MotionValue::Filter(FilterValue::IDENTITY),
            MotionTo::Keyframes(vec![
                Keyframe {
                    offset: 0.0,
                    value: MotionValue::Filter(FilterValue::IDENTITY),
                    easing: Some(Easing::EaseOutCubic),
                },
                Keyframe {
                    offset: 0.4,
                    value: MotionValue::Filter(mid_filter),
                    easing: Some(Easing::CubicBezier([0.2, 0.8, 0.2, 1.0])),
                },
                Keyframe {
                    offset: 1.0,
                    value: MotionValue::Filter(target_filter),
                    easing: None,
                },
            ]),
        );
        let (world, scene, handle, track) =
            motion_track_scene(keyframe_spec, Duration::from_millis(16));
        assert_cpu_gpu_eval_parity(
            &device,
            &queue,
            &world,
            &scene,
            handle,
            &track,
            &[
                Duration::from_millis(80),
                Duration::from_millis(160),
                Duration::from_millis(280),
                Duration::from_millis(400),
            ],
            "filter-keyframes",
        );
    }

    #[test]
    fn gpu_evaluate_matches_cpu_transform_bezier() {
        let (device, queue) = test_device();
        let from = PaintTransform::default();
        let to = PaintTransform {
            e: 40.0,
            ..PaintTransform::default()
        };
        let spec = AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            id(1),
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Transform)
        .with_curve(MotionCurve::Easing(Easing::CubicBezier([
            0.2, 0.8, 0.2, 1.0,
        ])))
        .with_range(
            MotionValue::Transform(from),
            MotionTo::Value(MotionValue::Transform(to)),
        );
        let (world, scene, handle, track) =
            compositor_motion_scene(spec, Duration::from_millis(16));
        let now = Duration::from_millis(200);
        let via_desc = world
            .motion_descriptors()
            .evaluate(handle, now)
            .expect("evaluate_descriptor");
        match via_desc.value {
            MotionValue::Transform(value) => {
                assert!(
                    (value.e - 20.0).abs() > 0.04,
                    "transform bezier @200ms e={} is too close to linear 20",
                    value.e
                );
            }
            other => panic!("expected transform, got {other:?}"),
        }
        assert_cpu_gpu_eval_parity(
            &device,
            &queue,
            &world,
            &scene,
            handle,
            &track,
            &[Duration::from_millis(100), now],
            "transform cubic-bezier",
        );
    }

    #[test]
    fn gpu_transform_overlay_scales_around_transform_origin() {
        let node = id(1);
        let spec = AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            node,
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Transform)
        .with_range(
            MotionValue::Transform(PaintTransform {
                a: 0.0,
                ..PaintTransform::default()
            }),
            MotionTo::Value(MotionValue::Transform(PaintTransform::default())),
        );
        let mut world = UiWorld::new();
        let mut queue = MutationQueue::new();
        queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
        queue.start_animation(spec);
        world.commit(queue).unwrap();
        world.advance_animations(Duration::ZERO);
        let mut extracted: Vec<ExtractedNode> = world.extract_nodes(&[node]);
        // The right half of the target, pivoting on its right edge.
        extracted[0].layout = LayoutBox {
            x: 32.0,
            y: 0.0,
            width: 32.0,
            height: 64.0,
        };
        extracted[0].source_style = NodeStyle {
            layout: std::sync::Arc::new(
                LayoutStyle {
                    transforms: nana_ui_core::TransformStyle {
                        origin: Some(nana_ui_core::TransformOrigin {
                            x: nana_ui_core::LengthSpec::Percent(100.0),
                            y: nana_ui_core::LengthSpec::Percent(50.0),
                        }),
                        ..Default::default()
                    }
                    .into(),
                    ..LayoutStyle::default()
                }
                .background([1.0, 0.0, 0.0, 1.0]),
            ),
            ..extracted[0].source_style.clone()
        };
        extracted[0].style = std::sync::Arc::new(ComputedStyle {
            background: Some([1.0, 0.0, 0.0, 1.0]),
            ..ComputedStyle::default()
        });
        let mut scene = UiScene::new();
        scene.apply_delta(extracted, []);
        scene.apply_presentation(
            world.presentation_store(),
            Duration::from_millis(200),
            Some(world.motion_descriptors()),
        );
        assert_ne!(
            scene.compositor_gpu_motion_ids(node).0,
            0,
            "the quad must take the GPU transform path"
        );

        let (device, queue) = test_device();
        let mut painter = SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm);
        let pixels = paint_scene_rgba(
            &device,
            &queue,
            &mut painter,
            &scene,
            [64.0, 64.0],
            [64, 64],
            1.0,
        );
        let red_at = |x: usize| pixels[(32 * 64 + x) * 4] > 128;
        // Half scale around the right edge covers x in [48, 64); around the
        // scene origin it would cover [16, 32).
        assert!(red_at(56), "the collapsed side must grow from the pivot");
        assert!(!red_at(40), "no paint left of the half-scaled box");
        assert!(
            !red_at(24),
            "the overlay must not pivot on the scene origin"
        );
    }

    #[test]
    fn gpu_projective_motion_matches_cpu_homography() {
        let now = Duration::from_millis(200);
        let (world, scene, reference_scene, _handle, MotionValue::Transform(motion)) =
            projective_motion_fixture(now)
        else {
            panic!("expected transform fixture")
        };
        let node = id(2);
        let actual_draw = scene
            .primitives()
            .find(|primitive| {
                primitive.node == node
                    && matches!(
                        primitive.kind,
                        nana_ui_scene::ScenePrimitiveKind::Quad { .. }
                    )
            })
            .and_then(|primitive| scene.draw_primitive(primitive.id))
            .expect("animated quad");
        let reference_draw = reference_scene
            .primitives()
            .find(|primitive| {
                primitive.node == node
                    && matches!(
                        primitive.kind,
                        nana_ui_scene::ScenePrimitiveKind::Quad { .. }
                    )
            })
            .and_then(|primitive| reference_scene.draw_primitive(primitive.id))
            .expect("reference quad");
        let encode = scene.compositor_paint_encode(
            actual_draw.node,
            &actual_draw.kind,
            actual_draw.transform,
            actual_draw.paint_opacity,
        );
        assert_ne!(
            encode.motion_ids.0, 0,
            "the animated quad must use GPU motion"
        );
        assert!(encode.transform.is_projective(), "base must be projective");
        let origin = encode.transform_origin;
        let local_motion = AffineTransform::from_matrix(motion.around_origin(
            20.0,
            20.0,
            origin[0] - 20.0,
            origin[1] - 20.0,
        ));
        let expected = encode.transform.then(local_motion);
        assert_eq!(expected, reference_draw.transform);
        assert_eq!(expected.1, reference_draw.transform.1);

        let (device, queue) = test_device();
        let actual_pixels = paint_scene_rgba(
            &device,
            &queue,
            &mut SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm),
            &scene,
            [128.0, 96.0],
            [128, 96],
            1.0,
        );
        let reference_pixels = paint_scene_rgba(
            &device,
            &queue,
            &mut SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm),
            &reference_scene,
            [128.0, 96.0],
            [128, 96],
            1.0,
        );
        let differing = actual_pixels
            .iter()
            .zip(reference_pixels.iter())
            .filter(|(actual, reference)| actual.abs_diff(**reference) > 3)
            .count();
        assert!(
            differing < 512,
            "GPU projective motion diverged from CPU reference at {differing} bytes"
        );
        assert_eq!(world.presentation_values_cpu_sampled(), 0);
    }

    #[test]
    fn projective_motion_singular_denominator_fails_closed_in_cpu_contract() {
        let base = AffineTransform([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], [0.01, 0.0]);
        let translation = AffineTransform::from_matrix([1.0, 0.0, 0.0, 1.0, -100.0, 0.0]);
        assert_eq!(base.then(translation), AffineTransform::IDENTITY);
    }

    #[test]
    fn gpu_projective_motion_singular_denominator_matches_fail_closed_reference() {
        let mut projective = PaintMat4::IDENTITY;
        projective.m[3] = 0.0052083335;
        let (_, persp) = LayoutStyle {
            transforms: nana_ui_core::TransformStyle {
                transform_3d: Some(projective),
                ..Default::default()
            }
            .into(),
            ..LayoutStyle::default()
        }
        .world_scene_transform(0.0, 0.0, 128.0, 96.0)
        .expect("projective base");
        assert_eq!(persp, [0.007812501, 0.0]);
        let now = Duration::from_millis(200);
        // Both keyframes are singular, so the midpoint keeps k exactly zero
        // in both CPU and WGSL f32 math instead of depending on interpolation
        // rounding at a large translation.
        let singular = PaintTransform {
            e: -128.0,
            ..PaintTransform::default()
        };
        let (_world, scene, reference_scene, _handle, MotionValue::Transform(motion)) =
            projective_motion_fixture_with_range_and_base(now, singular, singular, projective)
        else {
            panic!("expected transform fixture")
        };
        let node = id(2);
        let actual_draw = scene
            .primitives()
            .find(|primitive| primitive.node == node)
            .and_then(|primitive| scene.draw_primitive(primitive.id))
            .expect("animated quad");
        let reference_draw = reference_scene
            .primitives()
            .find(|primitive| primitive.node == node)
            .and_then(|primitive| reference_scene.draw_primitive(primitive.id))
            .expect("reference quad");
        let encode = scene.compositor_paint_encode(
            actual_draw.node,
            &actual_draw.kind,
            actual_draw.transform,
            actual_draw.paint_opacity,
        );
        let origin = encode.transform_origin;
        let local_motion = AffineTransform::from_matrix(motion.around_origin(
            20.0,
            20.0,
            origin[0] - 20.0,
            origin[1] - 20.0,
        ));
        assert_eq!(
            encode.transform.then(local_motion),
            AffineTransform::IDENTITY
        );
        assert_eq!(reference_draw.transform, AffineTransform::IDENTITY);

        // The singular branch intentionally returns the fail-closed identity
        // instead of attempting to rasterize an undefined projective map.
        let (device, queue) = test_device();
        let actual_pixels = paint_scene_rgba(
            &device,
            &queue,
            &mut SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm),
            &scene,
            [128.0, 96.0],
            [128, 96],
            1.0,
        );
        let reference_pixels = paint_scene_rgba(
            &device,
            &queue,
            &mut SceneWgpuPainter::for_test(wgpu::TextureFormat::Rgba8Unorm),
            &reference_scene,
            [128.0, 96.0],
            [128, 96],
            1.0,
        );
        assert_eq!(actual_pixels, reference_pixels);
    }

    /// The evaluator only serves readback, which product present never does:
    /// building a painter, and painting with it, compiles none of it.
    #[test]
    fn a_painter_compiles_the_motion_evaluator_only_for_a_readback() {
        let (device, queue) = test_device();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut painter = SceneWgpuPainter::for_test(format);
        assert!(painter.core.motion.eval.is_none());
        let (_world, scene, handle) = animated_opacity_scene(Duration::from_millis(16));
        paint_once(&device, &queue, &mut painter, &scene);
        assert!(painter.core.motion.eval.is_none());
        painter
            .core
            .motion
            .evaluate_readback(
                &device,
                &queue,
                &scene,
                handle.index() + 1,
                Duration::from_millis(16),
            )
            .expect("readback builds the evaluator");
        assert!(painter.core.motion.eval.is_some());
    }

    #[test]
    fn steady_frames_upload_descriptors_once() {
        let (device, queue) = test_device();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut painter = SceneWgpuPainter::for_test(format);
        let (mut world, mut scene, _) = animated_opacity_scene(Duration::from_millis(16));
        paint_once(&device, &queue, &mut painter, &scene);
        let first = painter.last_motion_work();
        assert!(
            first.motion_descriptors_uploaded > 0,
            "start must upload live descriptors"
        );
        world.advance_animations(Duration::from_millis(32));
        scene.apply_presentation(
            world.presentation_store(),
            world.animation_now(),
            Some(world.motion_descriptors()),
        );
        paint_once(&device, &queue, &mut painter, &scene);
        let second = painter.last_motion_work();
        assert_eq!(
            second.motion_descriptors_uploaded, 0,
            "steady timestamp must not reupload the descriptor table"
        );
        assert_eq!(second.motion_descriptor_bytes_uploaded, 0);
    }

    #[test]
    fn a_scene_without_motion_does_not_upload_unused_tables() {
        let (device, queue) = test_device();
        let layout = motion_bind_layout(&device);
        let mut motion = MotionGpuResources::new(&device, &layout);
        let work = crate::gpu_work::GpuWorkSink::new();
        motion.sync_with_work(&device, &queue, &UiScene::new(), Some(&work), None);
        assert_eq!(work.snapshot().gpu_upload_bytes, MOTION_GPU_TIME_SIZE);
        assert_eq!(motion.last_work().motion_descriptor_bytes_uploaded, 0);
    }

    fn frame_target() -> (wgpu::Texture, nana_gpu::GpuRenderTarget) {
        let gpu = crate::test_gpu::context();
        let (texture, view) = super::super::tests::test_copy_target(
            nana_gpu::__framework::device(&gpu),
            wgpu::TextureFormat::Rgba8Unorm,
            64,
            64,
        );
        let target = nana_gpu::__framework::render_target(
            &gpu,
            view,
            wgpu::TextureFormat::Rgba8Unorm,
            [64, 64],
        );
        (texture, target)
    }

    fn frame_viewport() -> ScenePaintViewport {
        ScenePaintViewport {
            logical_size: [64.0, 64.0],
            physical_size: [64, 64],
            scale_factor: 1.0,
            scene_origin: [0.0; 2],
            target_origin: [0.0; 2],
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear: true,
        }
    }

    fn frame_pixels(texture: &wgpu::Texture) -> Vec<u8> {
        let (device, queue) = test_device();
        super::super::tests::readback_rgba(
            &device,
            &queue,
            device.create_command_encoder(&Default::default()),
            texture,
            64,
            64,
        )
    }

    fn alone_in_frame(scene: &UiScene) -> Vec<u8> {
        let gpu = crate::test_gpu::context();
        let (texture, target) = frame_target();
        let mut painter = SceneWgpuPainter::new_with_presentation(
            &gpu,
            crate::ScenePresentationProfile::raw_linear(nana_gpu::GpuTextureFormat::RGBA8_UNORM),
        );
        let mut frame = gpu.begin_frame("motion reference");
        painter
            .paint(crate::PaintRequest::new(
                scene,
                &mut frame,
                &target,
                frame_viewport(),
            ))
            .unwrap();
        frame.submit();
        frame_pixels(&texture)
    }

    fn assert_same_frame_motion(first: &UiScene, second: &UiScene) {
        let _gpu_guard = crate::test_gpu::lock();
        let expected = [alone_in_frame(first), alone_in_frame(second)];
        assert_ne!(
            expected[0], expected[1],
            "the fixture must distinguish motion"
        );
        let gpu = crate::test_gpu::context();
        let mut painter = SceneWgpuPainter::new_with_presentation(
            &gpu,
            crate::ScenePresentationProfile::raw_linear(nana_gpu::GpuTextureFormat::RGBA8_UNORM),
        );
        let targets = [frame_target(), frame_target(), frame_target()];
        let mut frame = gpu.begin_frame("three motion targets");
        for (index, scene) in [first, second, first].into_iter().enumerate() {
            painter
                .paint(
                    crate::PaintRequest::new(
                        scene,
                        &mut frame,
                        &targets[index].1,
                        frame_viewport(),
                    )
                    .maybe_target_id(
                        (index > 0).then_some(crate::RenderTargetId(index as u64 + 1)),
                    ),
                )
                .unwrap();
        }
        frame.submit();
        for (index, (texture, _)) in targets.iter().enumerate() {
            assert!(
                frame_pixels(texture) == expected[index % 2],
                "target {index} must use its own motion, including A after A/B"
            );
        }
    }

    #[test]
    fn same_frame_targets_keep_each_documents_motion_descriptors() {
        let (_, first, _) = animated_opacity_scene(Duration::from_millis(200));
        let (_, second, _, _) = compositor_motion_scene(
            opacity_spec(
                MotionCurve::Easing(Easing::Linear),
                MotionTo::Value(MotionValue::Scalar(0.25)),
            ),
            Duration::from_millis(200),
        );
        assert_same_frame_motion(&first, &second);
    }

    #[test]
    fn same_frame_targets_keep_each_scenes_motion_clock() {
        let (world, first, _) = animated_opacity_scene(Duration::from_millis(100));
        let mut second = first.clone();
        second.apply_presentation(
            world.presentation_store(),
            Duration::from_millis(300),
            Some(world.motion_descriptors()),
        );
        assert_same_frame_motion(&first, &second);
    }

    #[test]
    fn same_frame_targets_keep_each_documents_motion_keyframes() {
        let scene = |middle| {
            compositor_motion_scene(
                opacity_spec(
                    MotionCurve::Easing(Easing::Linear),
                    MotionTo::Keyframes(vec![
                        Keyframe {
                            offset: 0.0,
                            value: MotionValue::Scalar(0.0),
                            easing: None,
                        },
                        Keyframe {
                            offset: 0.5,
                            value: MotionValue::Scalar(middle),
                            easing: None,
                        },
                        Keyframe {
                            offset: 1.0,
                            value: MotionValue::Scalar(1.0),
                            easing: None,
                        },
                    ]),
                ),
                Duration::from_millis(200),
            )
            .1
        };
        let (first, second) = (scene(0.2), scene(0.8));
        assert_eq!(
            motion_gpu_as_bytes(first.motion_gpu_descriptors()),
            motion_gpu_as_bytes(second.motion_gpu_descriptors()),
            "only the keyframe table differs"
        );
        assert_same_frame_motion(&first, &second);
    }

    #[test]
    fn same_frame_discard_reuploads_the_last_scenes_motion() {
        let _gpu_guard = crate::test_gpu::lock();
        let (_, first, _) = animated_opacity_scene(Duration::from_millis(100));
        let (_, second, _, _) = compositor_motion_scene(
            opacity_spec(
                MotionCurve::Easing(Easing::Linear),
                MotionTo::Value(MotionValue::Scalar(0.25)),
            ),
            Duration::from_millis(300),
        );
        let expected = alone_in_frame(&second);
        let gpu = crate::test_gpu::context();
        let mut painter = SceneWgpuPainter::new_with_presentation(
            &gpu,
            crate::ScenePresentationProfile::raw_linear(nana_gpu::GpuTextureFormat::RGBA8_UNORM),
        );
        let (texture, target) = frame_target();
        let mut frame = gpu.begin_frame("discarded motion");
        for (index, scene) in [&first, &second].into_iter().enumerate() {
            painter
                .paint(
                    crate::PaintRequest::new(scene, &mut frame, &target, frame_viewport())
                        .target_id(crate::RenderTargetId(index as u64 + 1)),
                )
                .unwrap();
        }
        drop(frame);
        let mut frame = gpu.begin_frame("retry last motion");
        painter
            .paint(
                crate::PaintRequest::new(&second, &mut frame, &target, frame_viewport())
                    .target_id(crate::RenderTargetId(2)),
            )
            .unwrap();
        frame.submit();
        assert!(frame_pixels(&texture) == expected);
    }

    /// Scene identity is refreshed by any node change. Keyed on that rather
    /// than on the descriptor source, every scroll, keystroke or hover would
    /// re-pack and re-diff the whole table and report work `last_motion_work`
    /// promises is only there when the table actually changed.
    #[test]
    fn a_scene_mutation_alone_does_not_reupload_the_descriptor_table() {
        let (device, queue) = test_device();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut painter = SceneWgpuPainter::for_test(format);
        let spec = opacity_spec(
            MotionCurve::Easing(Easing::Linear),
            MotionTo::Value(MotionValue::Scalar(1.0)),
        );
        let node = spec.target;
        let (world, mut scene, _, _) = compositor_motion_scene(spec, Duration::from_millis(16));
        paint_once(&device, &queue, &mut painter, &scene);
        assert!(painter.last_motion_work().motion_descriptors_uploaded > 0);

        let instance = scene.instance_id();
        let epoch = scene.motion_gpu_structure_epoch();
        let mut extracted = world.extract_nodes(&[node]);
        extracted[0].layout = LayoutBox {
            x: 0.0,
            y: 8.0,
            width: 64.0,
            height: 64.0,
        };
        scene.apply_delta(extracted, []);
        assert_ne!(scene.instance_id(), instance, "the node change must land");
        assert_eq!(
            scene.motion_gpu_structure_epoch(),
            epoch,
            "moving a box does not restructure motion"
        );

        paint_once(&device, &queue, &mut painter, &scene);
        let work = painter.last_motion_work();
        assert_eq!(work.motion_descriptors_uploaded, 0);
        assert_eq!(work.motion_descriptor_bytes_uploaded, 0);
    }

    #[test]
    fn a_painter_shared_by_windows_uploads_each_documents_descriptors() {
        let (device, queue) = test_device();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut painter = SceneWgpuPainter::for_test(format);
        let now = Duration::from_millis(200);
        // Two window documents with identical structure epochs but different
        // motion: one fades to opaque, the other stays transparent.
        let (world_a, scene_a, handle_a, _) = compositor_motion_scene(
            opacity_spec(
                MotionCurve::Easing(Easing::Linear),
                MotionTo::Value(MotionValue::Scalar(1.0)),
            ),
            Duration::from_millis(16),
        );
        let (world_b, scene_b, handle_b, _) = compositor_motion_scene(
            opacity_spec(
                MotionCurve::Easing(Easing::Linear),
                MotionTo::Value(MotionValue::Scalar(0.0)),
            ),
            Duration::from_millis(16),
        );
        assert_eq!(
            scene_a.motion_gpu_structure_epoch(),
            scene_b.motion_gpu_structure_epoch()
        );
        assert_eq!(handle_a, handle_b);
        paint_once(&device, &queue, &mut painter, &scene_a);
        paint_once(&device, &queue, &mut painter, &scene_b);
        assert!(
            painter.last_motion_work().motion_descriptors_uploaded > 0,
            "another document's table must replace the shared upload"
        );
        for (world, scene, handle) in [
            (&world_a, &scene_a, handle_a),
            (&world_b, &scene_b, handle_b),
        ] {
            let cpu = world
                .motion_descriptors()
                .evaluate(handle, now)
                .expect("cpu evaluate");
            let readback = painter
                .core
                .motion
                .evaluate_readback(&device, &queue, scene, handle.index() + 1, now)
                .expect("gpu evaluate");
            let MotionValue::Scalar(expected) = cpu.value else {
                panic!("expected scalar");
            };
            assert!(
                gpu_cpu_close(readback.pixels[0][0], expected),
                "cpu {expected} gpu {}",
                readback.pixels[0][0]
            );
        }
    }

    #[test]
    fn surface_generation_rebuilds_descriptor_upload() {
        let (device, queue) = test_device();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut painter = SceneWgpuPainter::for_test(format);
        let (world, mut scene, _) = animated_opacity_scene(Duration::from_millis(16));
        paint_once(&device, &queue, &mut painter, &scene);
        scene.set_surface_generation(scene.surface_generation().wrapping_add(1));
        scene.apply_presentation(
            world.presentation_store(),
            Duration::from_millis(16),
            Some(world.motion_descriptors()),
        );
        paint_once(&device, &queue, &mut painter, &scene);
        assert!(
            painter.last_motion_work().motion_descriptors_uploaded > 0,
            "device/surface generation change must reupload descriptors"
        );
    }

    /// What one sync cost the two tables and the clock: every replacement
    /// and write through the sink, in order, then the bytes the sink counted
    /// and the live rows and bytes the sync reported. `ordered` syncs as a
    /// paint that follows another in its frame does, copying in an encoder
    /// that is then dropped, as a discarded frame's is.
    fn motion_sync_events(
        motion: &mut MotionGpuResources,
        scene: &UiScene,
        ordered: bool,
    ) -> String {
        use crate::gpu_work::{BufferEvent, GpuWorkSink};

        let (device, queue) = test_device();
        let work = GpuWorkSink::new();
        let mut encoder = device.create_command_encoder(&Default::default());
        motion.set_follows_in_frame(ordered);
        motion.sync_with_work(&device, &queue, scene, Some(&work), Some(&mut encoder));
        motion.set_follows_in_frame(false);
        let mut events: Vec<String> = work
            .buffer_events()
            .into_iter()
            .map(|event| match event {
                BufferEvent::Replace { label, size } => format!("replace {label} {size}"),
                BufferEvent::Write {
                    usage,
                    size,
                    offset,
                    len,
                } => {
                    let kind = if usage.contains(wgpu::BufferUsages::STORAGE) {
                        "storage"
                    } else {
                        "uniform"
                    };
                    format!("write {kind}/{size} {offset}+{len}")
                }
            })
            .collect();
        let last = motion.last_work();
        events.push(format!(
            "sink {} bytes, {} live rows in {} bytes{}",
            work.snapshot().gpu_upload_bytes,
            last.motion_descriptors_uploaded,
            last.motion_descriptor_bytes_uploaded,
            if motion.take_ordered_uploads() {
                ", in the encoder"
            } else {
                ""
            }
        ));
        events.join("; ")
    }

    /// Every replacement and write the descriptor and keyframe tables cost,
    /// sync by sync: another document's rows, a rollback
    /// ([`MotionGpuResources::invalidate_uploads`]) after which the next sync
    /// writes everything whatever it had sent, a table outgrown, copies made
    /// in a frame's encoder and that frame discarded, a lost surface.
    #[test]
    fn the_motion_tables_are_replaced_and_written_only_as_syncs_need() {
        let (device, _) = test_device();
        let layout = motion_bind_layout(&device);
        let mut motion = MotionGpuResources::new(&device, &layout);
        let now = Duration::from_millis(16);
        let (world, mut first, _) = animated_opacity_scene(now);
        let (_, second, _, _) = compositor_motion_scene(
            opacity_spec(
                MotionCurve::Easing(Easing::Linear),
                MotionTo::Value(MotionValue::Scalar(0.25)),
            ),
            now,
        );
        let (_, keyed, _, _) = compositor_motion_scene(
            opacity_spec(
                MotionCurve::Easing(Easing::Linear),
                MotionTo::Keyframes(
                    [0.0, 0.3, 0.6, 1.0]
                        .into_iter()
                        .map(|offset| Keyframe {
                            offset,
                            value: MotionValue::Scalar(offset),
                            easing: None,
                        })
                        .collect(),
                ),
            ),
            now,
        );
        // Two animated nodes, the second through keyframes: more rows than
        // either table has held.
        let both = {
            let keyed = AnimationSpec::new(
                AnimationId::new(2).unwrap(),
                id(2),
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Opacity)
            .with_range(
                MotionValue::Scalar(0.0),
                MotionTo::Keyframes(
                    [0.0, 0.2, 0.4, 0.6, 0.8, 1.0]
                        .into_iter()
                        .map(|offset| Keyframe {
                            offset,
                            value: MotionValue::Scalar(offset),
                            easing: None,
                        })
                        .collect(),
                ),
            );
            let mut world = UiWorld::new();
            let mut queue = MutationQueue::new();
            queue.create(id(1), DocumentId::new(1).unwrap(), NodeKind::Document);
            queue.create(id(2), DocumentId::new(1).unwrap(), NodeKind::Document);
            queue.start_animation(opacity_spec(
                MotionCurve::Easing(Easing::Linear),
                MotionTo::Value(MotionValue::Scalar(1.0)),
            ));
            queue.start_animation(keyed);
            world.commit(queue).unwrap();
            world.advance_animations(Duration::ZERO);
            let mut scene = UiScene::new();
            scene.apply_delta(world.extract_nodes(&[id(1), id(2)]), []);
            scene.apply_presentation(
                world.presentation_store(),
                now,
                Some(world.motion_descriptors()),
            );
            assert!(scene.motion_gpu_descriptors().len() > 1);
            assert!(scene.motion_gpu_keyframes().len() > 4);
            scene
        };
        let mut trace = Vec::new();
        let mut step = |name: &str, motion: &mut MotionGpuResources, scene: &UiScene, ordered| {
            trace.push(format!(
                "{name}: {}",
                motion_sync_events(motion, scene, ordered)
            ));
        };
        step("first", &mut motion, &first, false);
        step("steady", &mut motion, &first, false);
        step("another document", &mut motion, &second, false);
        step("back", &mut motion, &first, false);
        motion.invalidate_uploads();
        step("rolled back", &mut motion, &first, false);
        step("steady", &mut motion, &first, false);
        step("keyframes", &mut motion, &keyed, false);
        step("back", &mut motion, &first, false);
        step("following in frame", &mut motion, &second, true);
        step("following, steady", &mut motion, &second, true);
        motion.invalidate_uploads();
        step("that frame discarded", &mut motion, &second, false);
        first.set_surface_generation(first.surface_generation().wrapping_add(1));
        first.apply_presentation(
            world.presentation_store(),
            now,
            Some(world.motion_descriptors()),
        );
        step("surface lost", &mut motion, &first, false);
        step("steady", &mut motion, &first, false);
        step("both tables outgrown", &mut motion, &both, false);
        step("steady", &mut motion, &both, false);
        step("back", &mut motion, &first, false);
        assert_eq!(
            trace,
            [
                "first: write storage/384 0+384; write storage/112 0+112; write uniform/16 0+16; sink 512 bytes, 1 live rows in 384 bytes",
                "steady: sink 0 bytes, 0 live rows in 0 bytes",
                "another document: write storage/384 192+64; sink 64 bytes, 1 live rows in 64 bytes",
                "back: write storage/384 192+64; sink 64 bytes, 1 live rows in 64 bytes",
                "rolled back: write storage/384 0+384; write storage/112 0+112; write uniform/16 0+16; sink 512 bytes, 1 live rows in 384 bytes",
                "steady: sink 0 bytes, 0 live rows in 0 bytes",
                "keyframes: replace nana-ui.scene.motion.keyframes 448; write storage/384 320+64; write storage/448 0+448; sink 512 bytes, 1 live rows in 64 bytes",
                "back: write storage/384 320+64; write storage/448 64+384; sink 448 bytes, 1 live rows in 64 bytes",
                "following in frame: sink 64 bytes, 1 live rows in 64 bytes, in the encoder",
                "following, steady: sink 0 bytes, 0 live rows in 0 bytes",
                "that frame discarded: write storage/384 0+384; write storage/448 0+448; write uniform/16 0+16; sink 848 bytes, 1 live rows in 384 bytes",
                "surface lost: write storage/384 0+384; write storage/448 0+448; sink 832 bytes, 1 live rows in 384 bytes",
                "steady: sink 0 bytes, 0 live rows in 0 bytes",
                "both tables outgrown: replace nana-ui.scene.motion.descriptors 768; replace nana-ui.scene.motion.keyframes 896; write storage/768 0+768; write storage/896 0+896; sink 1664 bytes, 2 live rows in 768 bytes",
                "steady: sink 0 bytes, 0 live rows in 0 bytes",
                "back: write storage/768 0+768; write storage/896 0+896; sink 1664 bytes, 1 live rows in 768 bytes",
            ]
        );
    }

    #[test]
    fn gpu_evaluate_matches_cpu_clip_rect_eased_and_spring() {
        use nana_ui_core::motion::ClipRectValue;

        let (device, queue) = test_device();
        let from = ClipRectValue::new(0.0, 0.0, 40.0, 24.0, [4.0, 6.0, 8.0, 10.0]);
        let to = ClipRectValue::new(8.0, 4.0, 160.0, 72.0, [16.0, 12.0, 8.0, 20.0]);

        for (label, curve, start_ms, dur_ms) in [
            (
                "clip_ease_out",
                MotionCurve::Easing(Easing::EaseOutCubic),
                0,
                300,
            ),
            (
                "clip_spring",
                MotionCurve::Spring(SpringParams::new(180.0, 12.0, 1.0)),
                0,
                500,
            ),
        ] {
            let mut spec = AnimationSpec::new(
                AnimationId::new(41).unwrap(),
                id(1),
                Duration::from_millis(start_ms),
                Duration::from_millis(dur_ms),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Clip)
            .with_curve(curve)
            .with_range(
                MotionValue::Clip(from),
                MotionTo::Value(MotionValue::Clip(to)),
            );
            spec.playback.fill_mode = AnimationFillMode::Backwards;
            spec.velocity = MotionValue::Clip(from).zero_velocity();
            let (world, scene, handle, track) = motion_track_scene(spec, Duration::from_millis(20));
            let layer = scene
                .compositor_layer(id(1))
                .expect("promoted compositor clip layer");
            assert!(
                layer
                    .bindings
                    .iter()
                    .any(|binding| binding.handle() == handle),
                "{label}: clip descriptor handle missing from compositor layer bindings"
            );
            assert_cpu_gpu_eval_parity(
                &device,
                &queue,
                &world,
                &scene,
                handle,
                &track,
                &[
                    Duration::from_millis(20),
                    Duration::from_millis(90),
                    Duration::from_millis(180),
                ],
                label,
            );
        }
    }

    #[test]
    fn gpu_clip_rect_morph_renders_crisp_border_clips_children_and_avoids_rebuilds() {
        use super::super::tests::{readback_rgba, test_copy_target};
        use nana_ui_core::OverflowSpec;
        use nana_ui_core::motion::ClipRectValue;
        use nana_ui_runtime::TextContent;

        let _gpu_guard = crate::test_gpu::lock();
        let (device, queue) = test_device();
        let doc = DocumentId::new(1).unwrap();
        let from = ClipRectValue::new(0.0, 0.0, 20.0, 48.0, [4.0, 4.0, 4.0, 4.0]);
        let to = ClipRectValue::new(0.0, 0.0, 56.0, 48.0, [8.0, 8.0, 8.0, 8.0]);

        let mut world = UiWorld::new();
        let mut queue_mut = MutationQueue::new();
        queue_mut.create(id(1), doc, NodeKind::Document);
        queue_mut.create(id(2), doc, NodeKind::Element { tag: "div".into() });
        queue_mut.insert(id(1), id(2), None);
        queue_mut.create(id(3), doc, NodeKind::Text);
        queue_mut.set_text(id(3), TextContent::new("MMMMMM"));
        queue_mut.insert(id(1), id(3), None);

        let mut spec = AnimationSpec::new(
            AnimationId::new(42).unwrap(),
            id(1),
            Duration::ZERO,
            Duration::from_millis(200),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Clip)
        .with_curve(MotionCurve::Easing(Easing::Linear))
        .with_range(
            MotionValue::Clip(from),
            MotionTo::Value(MotionValue::Clip(to)),
        );
        spec.playback.fill_mode = AnimationFillMode::Backwards;
        queue_mut.start_animation(spec);
        world.commit(queue_mut).unwrap();
        world.advance_animations(Duration::ZERO);

        let mut extracted = world.extract_nodes(&[id(1), id(2), id(3)]);
        // Node 1: bordered container (`4, 4, 56x48`), overflow hidden, bright green 1px border.
        extracted[0].layout = LayoutBox {
            x: 4.0,
            y: 4.0,
            width: 56.0,
            height: 48.0,
        };
        {
            let layout = std::sync::Arc::make_mut(&mut extracted[0].source_style.layout);
            layout.overflow_x = OverflowSpec::Hidden;
            layout.overflow_y = OverflowSpec::Hidden;
            layout.border_width = Some(1.0);
        }
        extracted[0].style = std::sync::Arc::new(ComputedStyle {
            background: Some([0.0, 0.0, 1.0, 1.0]),
            border_color: Some([0.0, 1.0, 0.0, 1.0]),
            ..ComputedStyle::default()
        });

        // Node 2: red child quad extending right past midpoint live width (`x=6..56, y=10..22`).
        extracted[1].layout = LayoutBox {
            x: 6.0,
            y: 10.0,
            width: 50.0,
            height: 12.0,
        };
        extracted[1].style = std::sync::Arc::new(ComputedStyle {
            background: Some([1.0, 0.0, 0.0, 1.0]),
            ..ComputedStyle::default()
        });

        // Node 3: white child text extending right past midpoint live width (`x=6..56, y=26..44`).
        extracted[2].layout = LayoutBox {
            x: 6.0,
            y: 26.0,
            width: 50.0,
            height: 18.0,
        };
        {
            let style = std::sync::Arc::make_mut(&mut extracted[2].style);
            let inherited = std::sync::Arc::make_mut(&mut style.inherited);
            inherited.color = Some([1.0, 1.0, 1.0, 1.0]);
            inherited.font_size = 14.0;
        }

        let mut scene = UiScene::new();
        scene.apply_delta(extracted, []);
        scene.apply_presentation(
            world.presentation_store(),
            Duration::from_millis(20),
            Some(world.motion_descriptors()),
        );
        assert!(
            scene.compositor_layer(id(1)).is_some(),
            "ClipRect morph container must promote"
        );

        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut painter = SceneWgpuPainter::for_test(format);
        let paint_at =
            |painter: &mut SceneWgpuPainter, scene: &mut UiScene, ms: u64, scale: f32| {
                scene.apply_presentation(
                    world.presentation_store(),
                    Duration::from_millis(ms),
                    Some(world.motion_descriptors()),
                );
                let w = (64.0 * scale) as u32;
                let h = (64.0 * scale) as u32;
                let (tex, view) = test_copy_target(&device, format, w, h);
                let viewport = ScenePaintViewport {
                    logical_size: [64.0, 64.0],
                    physical_size: [w, h],
                    scale_factor: scale,
                    scene_origin: [0.0, 0.0],
                    target_origin: [0.0, 0.0],
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    clear: true,
                };
                let mut enc = device.create_command_encoder(&Default::default());
                painter
                    .paint_encoder(scene, &mut enc, &view, viewport, None, None)
                    .unwrap();
                let work = painter.last_gpu_work().unwrap();
                let rgba = readback_rgba(&device, &queue, enc, &tex, w, h);
                (rgba, w, work)
            };

        // Warm at t = 20ms, then paint steady promoted frames at 100ms (width = 38 -> right edge x = 42).
        let _ = paint_at(&mut painter, &mut scene, 20, 1.0);
        let (rgba_1x, w_1x, work_100) = paint_at(&mut painter, &mut scene, 100, 1.0);
        assert_eq!(work_100.gpu_buffer_reallocations, 0);
        let (_, _, work_120) = paint_at(&mut painter, &mut scene, 120, 1.0);
        assert_eq!(
            work_120.batch_rebuilds, 0,
            "steady promoted frame must not rebuild batches"
        );
        assert_eq!(work_120.gpu_buffer_reallocations, 0);

        let px = |buf: &[u8], w: u32, x: u32, y: u32| -> [u8; 4] {
            let i = ((y * w + x) * 4) as usize;
            [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
        };

        // Inside live rect: red child quad visible at (20, 16).
        let inside_quad = px(&rgba_1x, w_1x, 20, 16);
        assert!(
            inside_quad[0] > 230 && inside_quad[1] < 20,
            "expected red inside quad, got {inside_quad:?}"
        );

        // Crisp 1px green border at live right edge (x = 41, y = 24), NOT stretched into interior (x = 39).
        let border_px = px(&rgba_1x, w_1x, 41, 24);
        assert!(
            border_px[1] > 180,
            "expected 1px green border at live edge x=41, got {border_px:?}"
        );
        let interior_px = px(&rgba_1x, w_1x, 39, 24);
        assert!(
            interior_px[2] > 200 && interior_px[1] < 40,
            "expected blue interior at x=39 (crisp border), got {interior_px:?}"
        );
        let outside_px = px(&rgba_1x, w_1x, 44, 24);
        assert_eq!(
            outside_px,
            [0, 0, 0, 255],
            "expected black outside live right edge x=44"
        );

        // Clipped child quad outside live right edge (x = 48, y = 16).
        assert_eq!(
            px(&rgba_1x, w_1x, 48, 16),
            [0, 0, 0, 255],
            "child quad outside live rect must be clipped"
        );

        // Clipped child text: white glyphs visible inside (x = 8..36, y = 26..42), clipped outside (x = 45..54, y = 26..42).
        let mut inside_text_max = 0u8;
        for y in 26..42 {
            for x in 8..36 {
                let p = px(&rgba_1x, w_1x, x, y);
                inside_text_max = inside_text_max.max(p[0].min(p[1]));
            }
        }
        assert!(
            inside_text_max > 150,
            "expected white child text inside live rect, peak={inside_text_max}"
        );
        for y in 26..42 {
            for x in 45..54 {
                assert_eq!(
                    px(&rgba_1x, w_1x, x, y),
                    [0, 0, 0, 255],
                    "child text outside live rect at ({x},{y}) must be clipped"
                );
            }
        }

        // 2x HiDPI text clip verification at t = 100ms (`128x128`, live right edge `84`).
        let (rgba_2x, w_2x, _) = paint_at(&mut painter, &mut scene, 100, 2.0);
        let mut inside_2x_max = 0u8;
        for y in 52..84 {
            for x in 16..72 {
                let p = px(&rgba_2x, w_2x, x, y);
                inside_2x_max = inside_2x_max.max(p[0].min(p[1]));
            }
        }
        assert!(
            inside_2x_max > 150,
            "expected 2x child text inside live rect, peak={inside_2x_max}"
        );
        for y in 52..84 {
            for x in 90..108 {
                assert_eq!(
                    px(&rgba_2x, w_2x, x, y),
                    [0, 0, 0, 255],
                    "2x child text outside live rect at ({x},{y}) must be clipped"
                );
            }
        }
    }
}
