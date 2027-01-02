//! Per-node CSS backdrop-filter: sample dest.color, separable blur, composite.
//!
//! `blur(r)` is CSS's: `r` is the gaussian's standard deviation, so the
//! blur reaches three times as far. The kernel reads every texel in that
//! reach; a sparse kernel sums shifted copies of the backdrop and bands. A
//! deviation past [`DENSE_SIGMA`] device pixels is blurred on a copy shrunk
//! by a power of two, averaged block by block, so a window-sized panel at
//! the widest blur still reads a few dozen texels per pixel.

use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, Ordering};

use bytemuck::{Pod, Zeroable};
use nana_ui_core::BackdropFilter;

use super::clip::FragmentClip;
use super::util::{BufferKind, IdleDecay, Realloc};
use crate::geometry::PhysicalRect;
use crate::gpu_work::ManagedBuffer;

#[allow(clippy::too_many_arguments)]
fn fullscreen_pipeline_desc(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
    label: &str,
    vs_module: &wgpu::ShaderModule,
    vs_ep: &str,
    fs_module: &wgpu::ShaderModule,
    fs_ep: &str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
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
                blend: Some(blend),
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
}

fn backdrop_texture_uniform_table(min_binding_size: u64) -> nana_gpu::ResourceTable {
    let stages = &[
        nana_gpu::ShaderStage::Vertex,
        nana_gpu::ShaderStage::Fragment,
    ];
    nana_gpu::ResourceTable::new(vec![
        nana_gpu::LogicalBinding::new(0, nana_gpu::LogicalBindingType::SampledTexture, stages),
        nana_gpu::LogicalBinding::new(1, nana_gpu::LogicalBindingType::Sampler, stages),
        nana_gpu::LogicalBinding::new(2, nana_gpu::LogicalBindingType::DynamicBufferSlice, stages)
            .min_size(min_binding_size),
    ])
    .expect("backdrop logical table is valid")
}

fn backdrop_composite_table() -> nana_gpu::ResourceTable {
    let fragment = &[nana_gpu::ShaderStage::Fragment];
    let vertex_fragment = &[
        nana_gpu::ShaderStage::Vertex,
        nana_gpu::ShaderStage::Fragment,
    ];
    nana_gpu::ResourceTable::new(vec![
        nana_gpu::LogicalBinding::new(0, nana_gpu::LogicalBindingType::SampledTexture, fragment),
        nana_gpu::LogicalBinding::new(1, nana_gpu::LogicalBindingType::Sampler, fragment),
        nana_gpu::LogicalBinding::new(
            2,
            nana_gpu::LogicalBindingType::DynamicBufferSlice,
            vertex_fragment,
        )
        .min_size(COMPOSITE_UNIFORM_SIZE as u64),
        nana_gpu::LogicalBinding::new(
            3,
            nana_gpu::LogicalBindingType::StorageBuffer { read_only: true },
            fragment,
        ),
        nana_gpu::LogicalBinding::new(
            4,
            nana_gpu::LogicalBindingType::StorageBuffer { read_only: true },
            fragment,
        ),
    ])
    .expect("backdrop composite logical table is valid")
}

fn backdrop_copy_layout_key() -> u64 {
    backdrop_texture_uniform_table(std::mem::size_of::<CopyUniforms>() as u64).layout_key()
}

fn backdrop_blur_layout_key() -> u64 {
    backdrop_texture_uniform_table(BLUR_UNIFORM_SLOT_SIZE).layout_key()
}

fn backdrop_composite_layout_key() -> u64 {
    backdrop_composite_table().layout_key() ^ super::motion::motion_layout_key().rotate_left(19)
}

#[cfg(test)]
pub(super) fn precompiled_inputs() -> [(String, u64); 3] {
    [
        (
            super::wgsl::BACKDROP_COPY.to_owned(),
            backdrop_copy_layout_key(),
        ),
        (
            super::wgsl::BACKDROP_BLUR.to_owned(),
            backdrop_blur_layout_key(),
        ),
        (
            super::wgsl::joined(&[
                super::wgsl::COLOR,
                super::wgsl::QUAD_PAINT_DATA,
                super::wgsl::QUAD_PAINT_STOPS,
                super::wgsl::MOTION,
                super::wgsl::BACKDROP_COMPOSITE,
            ]),
            backdrop_composite_layout_key(),
        ),
    ]
}

#[allow(clippy::too_many_arguments)]
fn try_cached_fullscreen_pipeline(
    policy: &nana_gpu::GpuDeviceState,
    format: wgpu::TextureFormat,
    material: u64,
    layout_key: u64,
    shader: &super::wgsl::Program,
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    blend: wgpu::BlendState,
    label: &str,
) -> Result<wgpu::RenderPipeline, super::validate::ScenePaintError> {
    shader.try_cached_pipeline(
        Some(policy),
        |policy| nana_gpu::PipelineKey {
            generation: policy.generation(),
            target_format: nana_gpu::__framework::format_from_wgpu(format),
            sample_count: 1,
            shader: 0x6261_636b_6472_6f70,
            layout: layout_key,
            material,
            primitive: 0,
            blend: 1,
            depth: 0,
            vertex_layout: 0,
        },
        device,
        "vs_main",
        "fs_main",
        &[],
        |vs_module, vs_ep, fs_module, fs_ep, _| {
            fullscreen_pipeline_desc(
                device, layout, format, blend, label, vs_module, vs_ep, fs_module, fs_ep,
            )
        },
    )
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct CopyUniforms {
    src_origin: [f32; 2],
    src_size: [f32; 2],
    dest_size: [f32; 2],
    /// Device pixels per texel of the copy, along each axis.
    downsample: f32,
    _pad: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct BlurUniforms {
    direction: [f32; 2],
    /// Standard deviation in texels of the (shrunk) copy.
    sigma: f32,
    _pad0: f32,
    texel_size: [f32; 2],
    /// The copy's texels this blur writes and reads.
    region_origin: [f32; 2],
    region_size: [f32; 2],
    dest_size: [f32; 2],
}

/// The widest standard deviation, in device pixels, blurred at full
/// resolution. Past it the copy is shrunk until the deviation fits, which
/// keeps the kernel at most 49 texels across.
const DENSE_SIGMA: f32 = 8.0;
/// The most a copy is shrunk: enough for [`BackdropFilter::MAX_BLUR_RADIUS`]
/// at a scale factor of four.
const MAX_DOWNSAMPLE: u32 = 64;

/// How many device pixels, along each axis, one texel of the blurred copy
/// stands for: the least power of two that brings `sigma` within
/// [`DENSE_SIGMA`].
fn blur_downsample(sigma: f32) -> u32 {
    let mut downsample = 1;
    while sigma / downsample as f32 > DENSE_SIGMA && downsample < MAX_DOWNSAMPLE {
        downsample *= 2;
    }
    downsample
}

const BLUR_UNIFORM_SLOT_SIZE: u64 = 48;
const UNIFORM_STRIDE: u64 = 256;
const PASSES_PER_FROST: u64 = 4;
const INITIAL_FROST_SLOTS: u64 = 4;
/// One dynamic-offset uniform slot per pass of each frosted panel, counted
/// in passes.
const UNIFORM_SLAB: BufferKind =
    BufferKind::uniform("nana-ui.scene.backdrop.uniforms", UNIFORM_STRIDE);
const MIN_SCRATCH_EDGE: u32 = 64;

const PASS_COPY: u64 = 0;
const PASS_BLUR_H: u64 = 1;
const PASS_BLUR_V: u64 = 2;
const PASS_COMPOSITE: u64 = 3;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct CompositeUniforms {
    quad_origin: [f32; 2],
    quad_size: [f32; 2],
    corner_radius: [f32; 4],
    padded_origin: [f32; 2],
    padded_size: [f32; 2],
    dest_size: [f32; 2],
    saturate: f32,
    clip_corner_radius: f32,
    clip_rect: [f32; 4],
    clip_inv_abcd: [f32; 4],
    clip_inv_ef: [f32; 2],
    clip_polygon_count: u32,
    _pad_poly: u32,
    clip_poly0: [f32; 4],
    clip_poly1: [f32; 4],
    clip_poly2: [f32; 4],
    clip_poly3: [f32; 4],
    quad_logical_origin: [f32; 2],
    quad_logical_size: [f32; 2],
    quad_abcd: [f32; 4],
    quad_ef: [f32; 2],
    paint_index: u32,
    /// The scene's corner curve exponent ([`nana_ui_core::CornerShape::exponent`]).
    corner_exponent: f32,
    /// Texels of the blurred copy per device pixel: one over its downsample.
    blur_scale: f32,
    /// The surface's paint opacity, which its blurred backdrop takes too.
    opacity: f32,
    clip_motion_id: u32,
    clip_scale: f32,
}

const COMPOSITE_UNIFORM_SIZE: usize = 240;
const _: () = assert!(std::mem::size_of::<CompositeUniforms>() == COMPOSITE_UNIFORM_SIZE);

#[derive(Clone, Copy)]
pub(super) struct BackdropRequest {
    pub uniform_slot: u32,
    pub paint_index: u32,
    pub physical_bounds: [f32; 4],
    pub corner_radius: [f32; 4],
    /// The blur's standard deviation in device pixels.
    pub sigma: f32,
    /// Device pixels per texel of the blurred copy, along each axis.
    pub downsample: u32,
    pub saturate: f32,
    /// The surface's paint opacity: CSS applies an element's `opacity` to
    /// its backdrop-filter image as well as to its background.
    pub opacity: f32,
    pub clip: FragmentClip,
    pub scale: f32,
    pub padded_origin: [f32; 2],
    pub padded_size: [u32; 2],
    pub quad_logical_origin: [f32; 2],
    pub quad_logical_size: [f32; 2],
    pub quad_abcd: [f32; 4],
    pub quad_ef: [f32; 2],
}

impl BackdropRequest {
    /// The padded region in texels of the shrunk copy: origin and size.
    fn blur_region(&self) -> ([u32; 2], [u32; 2]) {
        let downsample = self.downsample.max(1);
        let origin = self.padded_origin.map(|edge| edge as u32 / downsample);
        let size = self
            .padded_size
            .map(|edge| edge.div_ceil(downsample).max(1));
        (origin, size)
    }

    /// Physical dest pixels sampled by this backdrop's blur kernel.
    pub(super) fn padded_sample_rect(&self, dest_physical: [u32; 2]) -> PhysicalRect {
        let target_w = dest_physical[0];
        let target_h = dest_physical[1];
        let x0 = self.padded_origin[0].floor().max(0.0) as u32;
        let y0 = self.padded_origin[1].floor().max(0.0) as u32;
        let x1 = (self.padded_origin[0] + self.padded_size[0] as f32)
            .ceil()
            .max(0.0) as u32;
        let y1 = (self.padded_origin[1] + self.padded_size[1] as f32)
            .ceil()
            .max(0.0) as u32;
        crate::gpu_view::intersect_physical(
            PhysicalRect {
                x: x0.min(target_w),
                y: y0.min(target_h),
                width: x1.saturating_sub(x0),
                height: y1.saturating_sub(y0),
            },
            PhysicalRect {
                x: 0,
                y: 0,
                width: target_w,
                height: target_h,
            },
        )
    }

    /// Physical dest pixels touched by this backdrop's composite quad.
    pub(super) fn dest_physical_rect(&self, dest_physical: [u32; 2]) -> PhysicalRect {
        if dest_physical[0] == 0 || dest_physical[1] == 0 {
            return PhysicalRect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            };
        }
        let [x, y, width, height] = self.physical_bounds;
        let [target_w, target_h] = dest_physical.map(|edge| edge as f32);
        let left = x.floor().clamp(0.0, target_w - 1.0);
        let top = y.floor().clamp(0.0, target_h - 1.0);
        let right = (x + width).ceil().min(target_w).max(left + 1.0);
        let bottom = (y + height).ceil().min(target_h).max(top + 1.0);
        PhysicalRect {
            x: left as u32,
            y: top as u32,
            width: (right - left) as u32,
            height: (bottom - top) as u32,
        }
    }
}

struct PingPong {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}

static NEXT_BACKDROP_PIPELINE_ID: AtomicU64 = AtomicU64::new(1);

pub(super) struct BackdropPipeline {
    id: u64,
    format: wgpu::TextureFormat,
    sampler: wgpu::Sampler,
    copy_pipeline: wgpu::RenderPipeline,
    copy_bind_layout: wgpu::BindGroupLayout,
    blur_pipeline: wgpu::RenderPipeline,
    blur_bind_layout: wgpu::BindGroupLayout,
    composite_pipeline: wgpu::RenderPipeline,
    composite_bind_layout: wgpu::BindGroupLayout,
}

impl BackdropPipeline {
    pub(super) fn try_new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        policy: &nana_gpu::GpuDeviceState,
    ) -> Result<Self, super::validate::ScenePaintError> {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nana-ui.scene.backdrop.sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let copy_bind_layout = Self::texture_uniform_layout(
            device,
            "copy",
            NonZeroU64::new(std::mem::size_of::<CopyUniforms>() as u64),
            Some(policy),
        );
        let blur_bind_layout = Self::texture_uniform_layout(
            device,
            "blur",
            NonZeroU64::new(BLUR_UNIFORM_SLOT_SIZE),
            Some(policy),
        );
        let composite_bind_layout = if policy.generation().get() != 0 {
            let table = backdrop_composite_table().for_generation(policy.generation());
            let logical =
                nana_gpu::__framework::logical_layout(device, policy.generation(), &table)
                    .expect("backdrop composite logical layout matches the device");
            nana_gpu::__framework::resource_layout(&logical).clone()
        } else {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("nana-ui.scene.backdrop.composite.layout"),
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
                        visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: true,
                            min_binding_size: NonZeroU64::new(COMPOSITE_UNIFORM_SIZE as u64),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 4,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                ],
            })
        };
        let copy_shader = super::wgsl::program!(
            "nana-ui.scene.backdrop.copy.shader",
            super::wgsl::BACKDROP_COPY
        );
        #[cfg(target_os = "windows")]
        let copy_shader = copy_shader.precompiled(
            &super::precompiled::BACKDROP_COPY,
            super::precompiled::runs_on_device(device),
            backdrop_copy_layout_key,
        );
        let blur_shader = super::wgsl::program!(
            "nana-ui.scene.backdrop.blur.shader",
            super::wgsl::BACKDROP_BLUR
        );
        #[cfg(target_os = "windows")]
        let blur_shader = blur_shader.precompiled(
            &super::precompiled::BACKDROP_BLUR,
            super::precompiled::runs_on_device(device),
            backdrop_blur_layout_key,
        );
        let composite_shader = super::wgsl::program_joined!(
            "nana-ui.scene.backdrop.composite.shader",
            [
                super::wgsl::COLOR,
                super::wgsl::QUAD_PAINT_DATA,
                super::wgsl::QUAD_PAINT_STOPS,
                super::wgsl::MOTION,
                super::wgsl::BACKDROP_COMPOSITE,
            ]
        );
        #[cfg(target_os = "windows")]
        let composite_shader = composite_shader.precompiled(
            &super::precompiled::BACKDROP_COMPOSITE,
            super::precompiled::runs_on_device(device),
            backdrop_composite_layout_key,
        );
        let copy_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nana-ui.scene.backdrop.copy.pipeline"),
            bind_group_layouts: &[Some(&copy_bind_layout)],
            immediate_size: 0,
        });
        let copy_pipeline = try_cached_fullscreen_pipeline(
            policy,
            format,
            1,
            backdrop_copy_layout_key(),
            &copy_shader,
            device,
            &copy_pipeline_layout,
            wgpu::BlendState::REPLACE,
            "nana-ui.scene.backdrop.copy.pipeline",
        )?;
        let blur_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nana-ui.scene.backdrop.blur.pipeline"),
            bind_group_layouts: &[Some(&blur_bind_layout)],
            immediate_size: 0,
        });
        let blur_pipeline = try_cached_fullscreen_pipeline(
            policy,
            format,
            2,
            backdrop_blur_layout_key(),
            &blur_shader,
            device,
            &blur_pipeline_layout,
            wgpu::BlendState::REPLACE,
            "nana-ui.scene.backdrop.blur.pipeline",
        )?;
        let motion_layout = super::motion::motion_bind_layout_for_policy(device, Some(policy));
        let composite_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("nana-ui.scene.backdrop.composite.pipeline"),
                bind_group_layouts: &[Some(&composite_bind_layout), Some(&motion_layout)],
                immediate_size: 0,
            });
        let composite_pipeline = try_cached_fullscreen_pipeline(
            policy,
            format,
            3,
            backdrop_composite_layout_key(),
            &composite_shader,
            device,
            &composite_pipeline_layout,
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            "nana-ui.scene.backdrop.composite.pipeline",
        )?;
        Ok(Self {
            id: NEXT_BACKDROP_PIPELINE_ID.fetch_add(1, Ordering::Relaxed),
            format,
            sampler,
            copy_pipeline,
            copy_bind_layout,
            blur_pipeline,
            blur_bind_layout,
            composite_pipeline,
            composite_bind_layout,
        })
    }

    fn make_texture(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        label: &str,
    ) -> PingPong {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(&format!("nana-ui.scene.backdrop.{label}")),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        PingPong {
            _texture: texture,
            view,
        }
    }

    pub(super) fn new_target(&self, device: &wgpu::Device) -> BackdropPipelineTarget {
        let initial_passes = INITIAL_FROST_SLOTS * PASSES_PER_FROST;
        BackdropPipelineTarget {
            pipeline_id: self.id,
            format: Some(self.format),
            ping: None,
            pong: None,
            width: 0,
            height: 0,
            idle: IdleDecay::default(),
            shrink: IdleDecay::default(),
            uniform_slab: UNIFORM_SLAB.create(device, initial_passes as usize),
            uniform_slab_passes: initial_passes,
            uploaded_slots: Vec::new(),
            dest_color_epoch: 0,
            paint_buffer_generation: 0,
            copy_bind: None,
            blur_h_bind: None,
            blur_v_bind: None,
            composite_bind: None,
            pending: Vec::new(),
        }
    }

    fn uniform_offset(slot: u32, pass: u64) -> u64 {
        slot as u64 * PASSES_PER_FROST * UNIFORM_STRIDE + pass * UNIFORM_STRIDE
    }

    fn dynamic_uniform_binding(buffer: &wgpu::Buffer, size: u64) -> wgpu::BufferBinding<'_> {
        wgpu::BufferBinding {
            buffer,
            offset: 0,
            size: NonZeroU64::new(size),
        }
    }

    fn ensure_uniform_slab(
        target: &mut BackdropPipelineTarget,
        device: &wgpu::Device,
        frost_count: u64,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let needed_passes = frost_count * PASSES_PER_FROST;
        if needed_passes <= target.uniform_slab_passes {
            return;
        }
        // Doubling, or straight to the need when that is more: not the
        // power-of-two fit of the painter's other scratch buffers.
        let new_passes = needed_passes.max(target.uniform_slab_passes * 2);
        UNIFORM_SLAB.replace(
            device,
            gpu_work,
            &mut target.uniform_slab,
            new_passes as usize,
            Realloc::Unrecorded,
        );
        target.uniform_slab_passes = new_passes;
        target.invalidate_uniform_bindings();
    }

    fn texture_uniform_layout(
        device: &wgpu::Device,
        label: &str,
        min_binding_size: Option<NonZeroU64>,
        policy: Option<&nana_gpu::GpuDeviceState>,
    ) -> wgpu::BindGroupLayout {
        if let Some(policy) = policy {
            let table = backdrop_texture_uniform_table(min_binding_size.map_or(0, NonZeroU64::get))
                .for_generation(policy.generation());
            let logical =
                nana_gpu::__framework::logical_layout(device, policy.generation(), &table)
                    .expect("backdrop logical layout matches the device");
            return nana_gpu::__framework::resource_layout(&logical).clone();
        }
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(&format!("nana-ui.scene.backdrop.{label}.layout")),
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
                        has_dynamic_offset: true,
                        min_binding_size,
                    },
                    count: None,
                },
            ],
        })
    }

    fn scratch_extent(target: &BackdropPipelineTarget, device: &wgpu::Device) -> Option<[u32; 2]> {
        let mut max_w = 0u32;
        let mut max_h = 0u32;
        for request in &target.pending {
            let (_, [w, h]) = request.blur_region();
            max_w = max_w.max(w);
            max_h = max_h.max(h);
        }
        if max_w == 0 || max_h == 0 {
            return None;
        }
        let max_edge = device.limits().max_texture_dimension_2d.max(1);
        let edge = |v: u32| {
            v.max(MIN_SCRATCH_EDGE)
                .checked_next_power_of_two()
                .unwrap_or(max_edge)
                .min(max_edge)
        };
        Some([edge(max_w), edge(max_h)])
    }

    fn ensure_textures(
        &self,
        target: &mut BackdropPipelineTarget,
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) {
        let max_edge = device.limits().max_texture_dimension_2d.max(1);
        let need_w = width
            .max(MIN_SCRATCH_EDGE)
            .checked_next_power_of_two()
            .unwrap_or(max_edge)
            .min(max_edge);
        let need_h = height
            .max(MIN_SCRATCH_EDGE)
            .checked_next_power_of_two()
            .unwrap_or(max_edge)
            .min(max_edge);
        let format_matches = target.format == Some(self.format);
        if target.ping.is_some()
            && format_matches
            && target.width >= need_w
            && target.height >= need_h
        {
            return;
        }
        target.format = Some(self.format);
        target.width = if format_matches {
            target.width.max(need_w)
        } else {
            need_w
        };
        target.height = if format_matches {
            target.height.max(need_h)
        } else {
            need_h
        };
        target.ping = Some(Self::make_texture(
            device,
            self.format,
            target.width,
            target.height,
            "ping",
        ));
        target.pong = Some(Self::make_texture(
            device,
            self.format,
            target.width,
            target.height,
            "pong",
        ));
        target.invalidate_scratch_bindings();
    }

    pub(super) fn finish_frame(
        &self,
        target: &mut BackdropPipelineTarget,
        device: &wgpu::Device,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let Some([need_w, need_h]) = Self::scratch_extent(target, device) else {
            target.shrink.reset();
            if target.ping.is_some()
                || target.uniform_slab_passes > INITIAL_FROST_SLOTS * PASSES_PER_FROST
            {
                if target.idle.tick() {
                    target.ping = None;
                    target.pong = None;
                    target.format = None;
                    target.width = 0;
                    target.height = 0;
                    target.invalidate_scratch_bindings();
                    Self::shrink_uniform_slab(target, device, INITIAL_FROST_SLOTS, gpu_work);
                }
            } else {
                target.idle.reset();
            }
            return;
        };
        target.idle.reset();
        let current_area = u64::from(target.width) * u64::from(target.height);
        let needed_area = u64::from(need_w) * u64::from(need_h);
        if target.ping.is_some() && needed_area.saturating_mul(4) <= current_area {
            if target.shrink.tick() {
                target.format = Some(self.format);
                target.width = need_w;
                target.height = need_h;
                target.ping = Some(Self::make_texture(
                    device,
                    self.format,
                    target.width,
                    target.height,
                    "ping",
                ));
                target.pong = Some(Self::make_texture(
                    device,
                    self.format,
                    target.width,
                    target.height,
                    "pong",
                ));
                target.invalidate_scratch_bindings();
            }
        } else {
            target.shrink.reset();
        }
    }

    fn shrink_uniform_slab(
        target: &mut BackdropPipelineTarget,
        device: &wgpu::Device,
        frost_slots: u64,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let new_passes = frost_slots.max(INITIAL_FROST_SLOTS) * PASSES_PER_FROST;
        if new_passes >= target.uniform_slab_passes {
            return;
        }
        UNIFORM_SLAB.replace(
            device,
            gpu_work,
            &mut target.uniform_slab,
            new_passes as usize,
            Realloc::Unrecorded,
        );
        target.uniform_slab_passes = new_passes;
        target.invalidate_uniform_bindings();
    }

    pub(super) fn begin_frame(target: &mut BackdropPipelineTarget) {
        target.pending.clear();
    }

    pub(super) fn needs_backdrop(target: &BackdropPipelineTarget) -> bool {
        !target.pending.is_empty()
    }

    pub(super) fn push_prepared(
        target: &mut BackdropPipelineTarget,
        mut request: BackdropRequest,
    ) -> u32 {
        let index = target.pending.len() as u32;
        request.uniform_slot = index;
        target.pending.push(request);
        index
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn push(
        target: &mut BackdropPipelineTarget,
        paint_index: u32,
        physical_bounds: [f32; 4],
        corner_radius: [f32; 4],
        filter: BackdropFilter,
        opacity: f32,
        clip: FragmentClip,
        scale: f32,
        dest_physical: [u32; 2],
        logical_bounds: super::clip::LogicalRect,
        affine: [f32; 6],
    ) -> u32 {
        // CSS: the radius is the standard deviation, in CSS px.
        let sigma = filter.blur_radius.max(0.0) * scale;
        let downsample = blur_downsample(sigma);
        // Three deviations reach every texel a pixel of the panel reads;
        // the slack keeps the shrunk copy's blocks whole.
        let pad = (3.0 * sigma).ceil() as u32 + 2 * downsample;
        let x = physical_bounds[0].floor().max(0.0) as u32;
        let y = physical_bounds[1].floor().max(0.0) as u32;
        let w = physical_bounds[2].ceil().max(1.0) as u32;
        let h = physical_bounds[3].ceil().max(1.0) as u32;
        let padded_x = x.saturating_sub(pad) / downsample * downsample;
        let padded_y = y.saturating_sub(pad) / downsample * downsample;
        let padded_w = (x + w + pad - padded_x)
            .min(dest_physical[0].saturating_sub(padded_x))
            .max(1);
        let padded_h = (y + h + pad - padded_y)
            .min(dest_physical[1].saturating_sub(padded_y))
            .max(1);
        let index = target.pending.len() as u32;
        target.pending.push(BackdropRequest {
            uniform_slot: index,
            paint_index,
            physical_bounds,
            corner_radius,
            sigma,
            downsample,
            saturate: filter.saturate,
            opacity: opacity.clamp(0.0, 1.0),
            clip,
            scale,
            padded_origin: [padded_x as f32, padded_y as f32],
            padded_size: [padded_w, padded_h],
            quad_logical_origin: [logical_bounds.x * scale, logical_bounds.y * scale],
            quad_logical_size: [logical_bounds.width * scale, logical_bounds.height * scale],
            quad_abcd: [affine[0], affine[1], affine[2], affine[3]],
            quad_ef: [affine[4] * scale, affine[5] * scale],
        });
        index
    }

    pub(super) fn upload(
        target: &mut BackdropPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        dest_physical: [u32; 2],
        corner_exponent: f32,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let count = target.pending.len();
        if count == 0 {
            target.uploaded_slots.clear();
            return;
        }
        Self::ensure_uniform_slab(target, device, count as u64, gpu_work);
        let texel = [
            1.0 / dest_physical[0].max(1) as f32,
            1.0 / dest_physical[1].max(1) as f32,
        ];
        let dest_size = [dest_physical[0] as f32, dest_physical[1] as f32];
        let write_slice = |offset: u64, bytes: &[u8]| {
            if let Some(work) = gpu_work {
                work.write_buffer(queue, &target.uniform_slab, offset, bytes);
            } else {
                queue.write_buffer(&target.uniform_slab, offset, bytes);
            }
        };
        for request in &target.pending {
            let slot = request.uniform_slot;
            let downsample = request.downsample as f32;
            let copy_uniforms = CopyUniforms {
                src_origin: request.padded_origin,
                src_size: [request.padded_size[0] as f32, request.padded_size[1] as f32],
                dest_size,
                downsample,
                _pad: 0.0,
            };
            let ([region_x, region_y], [region_w, region_h]) = request.blur_region();
            let region_origin = [region_x as f32, region_y as f32];
            let region_size = [region_w as f32, region_h as f32];
            let blur_h_uniforms = BlurUniforms {
                direction: [1.0, 0.0],
                sigma: request.sigma / downsample,
                _pad0: 0.0,
                texel_size: texel,
                region_origin,
                region_size,
                dest_size,
            };
            let blur_v_uniforms = BlurUniforms {
                direction: [0.0, 1.0],
                ..blur_h_uniforms
            };
            let polys =
                super::clip::pack_polygon(&request.clip.polygon, request.clip.polygon_count);
            let composite_uniforms = CompositeUniforms {
                quad_origin: [request.physical_bounds[0], request.physical_bounds[1]],
                quad_size: [request.physical_bounds[2], request.physical_bounds[3]],
                corner_radius: request.corner_radius,
                padded_origin: request.padded_origin,
                padded_size: [request.padded_size[0] as f32, request.padded_size[1] as f32],
                dest_size,
                saturate: request.saturate,
                clip_corner_radius: request.clip.corner_radius,
                clip_rect: request.clip.rect,
                clip_inv_abcd: request.clip.inv_abcd,
                clip_inv_ef: request.clip.inv_ef,
                clip_polygon_count: request.clip.polygon_count as u32,
                _pad_poly: 0,
                clip_poly0: polys[0],
                clip_poly1: polys[1],
                clip_poly2: polys[2],
                clip_poly3: polys[3],
                quad_logical_origin: request.quad_logical_origin,
                quad_logical_size: request.quad_logical_size,
                quad_abcd: request.quad_abcd,
                quad_ef: request.quad_ef,
                paint_index: request.paint_index,
                corner_exponent,
                blur_scale: 1.0 / downsample,
                opacity: request.opacity,
                clip_motion_id: request.clip.motion_id,
                clip_scale: request.scale,
            };
            let uploaded = target.uploaded_slots.get_mut(slot as usize);
            match uploaded {
                Some(prev) => {
                    if prev.copy != copy_uniforms {
                        write_slice(
                            Self::uniform_offset(slot, PASS_COPY),
                            bytemuck::bytes_of(&copy_uniforms),
                        );
                        prev.copy = copy_uniforms;
                    }
                    if prev.blur_h != blur_h_uniforms {
                        write_slice(
                            Self::uniform_offset(slot, PASS_BLUR_H),
                            bytemuck::bytes_of(&blur_h_uniforms),
                        );
                        prev.blur_h = blur_h_uniforms;
                    }
                    if prev.blur_v != blur_v_uniforms {
                        write_slice(
                            Self::uniform_offset(slot, PASS_BLUR_V),
                            bytemuck::bytes_of(&blur_v_uniforms),
                        );
                        prev.blur_v = blur_v_uniforms;
                    }
                    if prev.composite != composite_uniforms {
                        write_slice(
                            Self::uniform_offset(slot, PASS_COMPOSITE),
                            bytemuck::bytes_of(&composite_uniforms),
                        );
                        prev.composite = composite_uniforms;
                    }
                }
                None => {
                    write_slice(
                        Self::uniform_offset(slot, PASS_COPY),
                        bytemuck::bytes_of(&copy_uniforms),
                    );
                    write_slice(
                        Self::uniform_offset(slot, PASS_BLUR_H),
                        bytemuck::bytes_of(&blur_h_uniforms),
                    );
                    write_slice(
                        Self::uniform_offset(slot, PASS_BLUR_V),
                        bytemuck::bytes_of(&blur_v_uniforms),
                    );
                    write_slice(
                        Self::uniform_offset(slot, PASS_COMPOSITE),
                        bytemuck::bytes_of(&composite_uniforms),
                    );
                    target.uploaded_slots.push(UploadedBackdropSlot {
                        copy: copy_uniforms,
                        blur_h: blur_h_uniforms,
                        blur_v: blur_v_uniforms,
                        composite: composite_uniforms,
                    });
                }
            }
        }
        target.uploaded_slots.truncate(count);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode(
        &self,
        target: &mut BackdropPipelineTarget,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        dest_view: &wgpu::TextureView,
        dest_color_epoch: u64,
        dest_physical: [u32; 2],
        target_view: &wgpu::TextureView,
        request: &BackdropRequest,
        paint_buffer: &wgpu::Buffer,
        paint_stops: &wgpu::Buffer,
        paint_buffer_generation: u64,
        motion: &wgpu::BindGroup,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
        backdrop_passes: &mut u32,
        scissor: Option<PhysicalRect>,
    ) {
        let mut composite_rect = request.dest_physical_rect(dest_physical);
        if let Some(dmg) = scissor {
            composite_rect = crate::gpu_view::intersect_physical(composite_rect, dmg);
        }
        if composite_rect.width == 0 || composite_rect.height == 0 {
            return;
        }
        let (_, [region_w, region_h]) = request.blur_region();
        let [scratch_w, scratch_h] =
            Self::scratch_extent(target, device).unwrap_or([region_w, region_h]);
        self.ensure_textures(target, device, scratch_w, scratch_h);
        if target.pipeline_id != self.id {
            target.invalidate_uniform_bindings();
            target.pipeline_id = self.id;
        }
        if target.dest_color_epoch != dest_color_epoch {
            target.copy_bind = None;
            target.dest_color_epoch = dest_color_epoch;
        }
        if target.paint_buffer_generation != paint_buffer_generation {
            target.composite_bind = None;
            target.paint_buffer_generation = paint_buffer_generation;
        }
        let ping = target.ping.as_ref().expect("backdrop ping");
        let pong = target.pong.as_ref().expect("backdrop pong");
        let copy_bind = target.copy_bind.get_or_insert_with(|| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("nana-ui.scene.backdrop.copy.bind"),
                layout: &self.copy_bind_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(dest_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Buffer(Self::dynamic_uniform_binding(
                            &target.uniform_slab,
                            std::mem::size_of::<CopyUniforms>() as u64,
                        )),
                    },
                ],
            })
        });
        let blur_h_bind = target.blur_h_bind.get_or_insert_with(|| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("nana-ui.scene.backdrop.blur.h.bind"),
                layout: &self.blur_bind_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&ping.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Buffer(Self::dynamic_uniform_binding(
                            &target.uniform_slab,
                            BLUR_UNIFORM_SLOT_SIZE,
                        )),
                    },
                ],
            })
        });
        let blur_v_bind = target.blur_v_bind.get_or_insert_with(|| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("nana-ui.scene.backdrop.blur.v.bind"),
                layout: &self.blur_bind_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&pong.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Buffer(Self::dynamic_uniform_binding(
                            &target.uniform_slab,
                            BLUR_UNIFORM_SLOT_SIZE,
                        )),
                    },
                ],
            })
        });
        let composite_bind = target.composite_bind.get_or_insert_with(|| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("nana-ui.scene.backdrop.composite.bind"),
                layout: &self.composite_bind_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&ping.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Buffer(Self::dynamic_uniform_binding(
                            &target.uniform_slab,
                            COMPOSITE_UNIFORM_SIZE as u64,
                        )),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: paint_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: paint_stops.as_entire_binding(),
                    },
                ],
            })
        });

        let slot = request.uniform_slot;
        let copy_offset = Self::uniform_offset(slot, PASS_COPY) as u32;
        *backdrop_passes = backdrop_passes.saturating_add(1);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("nana-ui.scene.backdrop.copy"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &ping.view,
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
            pass.set_viewport(0.0, 0.0, region_w as f32, region_h as f32, 0.0, 1.0);
            pass.set_pipeline(&self.copy_pipeline);
            pass.set_bind_group(0, &*copy_bind, &[copy_offset]);
            pass.draw(0..3, 0..1);
        }

        for (pass_index, bind, dst) in [
            (PASS_BLUR_H, &*blur_h_bind, &pong.view),
            (PASS_BLUR_V, &*blur_v_bind, &ping.view),
        ] {
            let blur_offset = Self::uniform_offset(slot, pass_index) as u32;
            *backdrop_passes = backdrop_passes.saturating_add(1);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("nana-ui.scene.backdrop.blur"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: dst,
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
            pass.set_viewport(0.0, 0.0, region_w as f32, region_h as f32, 0.0, 1.0);
            pass.set_pipeline(&self.blur_pipeline);
            pass.set_bind_group(0, bind, &[blur_offset]);
            pass.draw(0..3, 0..1);
        }

        let composite_offset = Self::uniform_offset(slot, PASS_COMPOSITE) as u32;
        *backdrop_passes = backdrop_passes.saturating_add(1);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("nana-ui.scene.backdrop.composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_viewport(
            0.0,
            0.0,
            dest_physical[0].max(1) as f32,
            dest_physical[1].max(1) as f32,
            0.0,
            1.0,
        );
        pass.set_scissor_rect(
            composite_rect.x,
            composite_rect.y,
            composite_rect.width,
            composite_rect.height,
        );
        pass.set_pipeline(&self.composite_pipeline);
        pass.set_bind_group(0, &*composite_bind, &[composite_offset]);
        pass.set_bind_group(1, motion, &[]);
        pass.draw(0..6, 0..1);
        drop(pass);

        if let Some(work) = gpu_work {
            work.record_draw_batch();
            work.record_draw_call();
        }
    }

    pub(super) fn request(target: &BackdropPipelineTarget, index: u32) -> Option<&BackdropRequest> {
        target.pending.get(index as usize)
    }
}

struct UploadedBackdropSlot {
    copy: CopyUniforms,
    blur_h: BlurUniforms,
    blur_v: BlurUniforms,
    composite: CompositeUniforms,
}

pub(super) struct BackdropPipelineTarget {
    pipeline_id: u64,
    format: Option<wgpu::TextureFormat>,
    ping: Option<PingPong>,
    pong: Option<PingPong>,
    width: u32,
    height: u32,
    idle: IdleDecay,
    shrink: IdleDecay,
    uniform_slab: ManagedBuffer,
    uniform_slab_passes: u64,
    uploaded_slots: Vec<UploadedBackdropSlot>,
    dest_color_epoch: u64,
    /// The quad paint buffer `composite_bind` names, by its generation; zero,
    /// which no buffer is ever at, until one was bound.
    paint_buffer_generation: u64,
    copy_bind: Option<wgpu::BindGroup>,
    blur_h_bind: Option<wgpu::BindGroup>,
    blur_v_bind: Option<wgpu::BindGroup>,
    composite_bind: Option<wgpu::BindGroup>,
    pending: Vec<BackdropRequest>,
}

impl BackdropPipelineTarget {
    pub(super) fn pending_request(&self, index: u32) -> Option<&BackdropRequest> {
        self.pending.get(index as usize)
    }

    fn invalidate_scratch_bindings(&mut self) {
        self.blur_h_bind = None;
        self.blur_v_bind = None;
        self.composite_bind = None;
    }

    fn invalidate_uniform_bindings(&mut self) {
        self.copy_bind = None;
        self.invalidate_scratch_bindings();
        self.uploaded_slots.clear();
    }

    #[cfg(test)]
    pub(super) fn scratch_size(&self) -> Option<[u32; 2]> {
        self.ping.as_ref().map(|_| [self.width, self.height])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_gpu::__framework;

    #[test]
    fn ensure_textures_rebuilds_scratch_when_format_changes_at_same_size() {
        let gpu = crate::test_gpu::context();
        let device = __framework::device(&gpu);
        let sdr =
            BackdropPipeline::try_new(device, wgpu::TextureFormat::Bgra8UnormSrgb, gpu.policy())
                .expect("sdr backdrop pipeline");
        let hdr = BackdropPipeline::try_new(device, wgpu::TextureFormat::Rgba16Float, gpu.policy())
            .expect("hdr backdrop pipeline");

        let mut target = sdr.new_target(device);
        sdr.ensure_textures(&mut target, device, 64, 64);
        let ping_sdr = target.ping.as_ref().unwrap()._texture.clone();
        assert_eq!(target.format, Some(wgpu::TextureFormat::Bgra8UnormSrgb));
        assert_eq!(ping_sdr.format(), wgpu::TextureFormat::Bgra8UnormSrgb);

        hdr.ensure_textures(&mut target, device, 64, 64);
        let ping_hdr = target.ping.as_ref().unwrap()._texture.clone();
        assert_ne!(ping_hdr, ping_sdr);
        assert_eq!(target.format, Some(wgpu::TextureFormat::Rgba16Float));
        assert_eq!(ping_hdr.format(), wgpu::TextureFormat::Rgba16Float);
        assert_eq!(
            target.pong.as_ref().unwrap()._texture.format(),
            wgpu::TextureFormat::Rgba16Float
        );
    }

    #[test]
    fn finish_frame_shrink_syncs_target_format() {
        let gpu = crate::test_gpu::context();
        let device = __framework::device(&gpu);
        let sdr =
            BackdropPipeline::try_new(device, wgpu::TextureFormat::Bgra8UnormSrgb, gpu.policy())
                .expect("sdr backdrop pipeline");
        let hdr = BackdropPipeline::try_new(device, wgpu::TextureFormat::Rgba16Float, gpu.policy())
            .expect("hdr backdrop pipeline");

        let mut target = sdr.new_target(device);
        sdr.ensure_textures(&mut target, device, 512, 512);
        assert_eq!(target.width, 512);
        assert_eq!(target.format, Some(wgpu::TextureFormat::Bgra8UnormSrgb));

        target.pending.push(BackdropRequest {
            uniform_slot: 0,
            paint_index: 0,
            physical_bounds: [0.0, 0.0, 16.0, 16.0],
            corner_radius: [0.0; 4],
            sigma: 2.0,
            downsample: 1,
            saturate: 1.0,
            opacity: 1.0,
            clip: FragmentClip::PASS,
            scale: 1.0,
            padded_origin: [0.0, 0.0],
            padded_size: [16, 16],
            quad_logical_origin: [0.0, 0.0],
            quad_logical_size: [16.0, 16.0],
            quad_abcd: [1.0, 0.0, 0.0, 1.0],
            quad_ef: [0.0, 0.0],
        });

        for _ in 0..256 {
            hdr.finish_frame(&mut target, device, None);
            if target.width == 64 {
                break;
            }
        }
        assert_eq!(target.width, 64);
        assert_eq!(target.height, 64);
        assert_eq!(target.format, Some(wgpu::TextureFormat::Rgba16Float));
        assert_eq!(
            target.ping.as_ref().unwrap()._texture.format(),
            wgpu::TextureFormat::Rgba16Float
        );
        assert_eq!(
            target.pong.as_ref().unwrap()._texture.format(),
            wgpu::TextureFormat::Rgba16Float
        );
    }
}
