//! Dest-local color target; MSAA is only for frames without GPU nodes.

use std::num::NonZeroU64;

use nana_gpu::{LogicalBinding, LogicalBindingType, ResourceTable, ShaderStage};

use super::clip::FragmentClip;
#[cfg(test)]
use super::util::SHRINK_IDLE_FRAMES;
use super::util::{IdleDecay, ShadowUniform};
use super::{
    AlphaEncoding, ScenePresentationColorSpace, ScenePresentationParameters,
    ScenePresentationProfile,
};
use crate::geometry::PhysicalRect;
use crate::gpu_work::ManagedBuffer;

#[allow(clippy::too_many_arguments)]
fn try_cached_dest_pipeline(
    policy: &nana_gpu::GpuDeviceState,
    shader: &super::wgsl::Program,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    material: u64,
    layout_key: u64,
    vertex: &str,
    fragment: &str,
    constants: &[(&str, f64)],
    build: impl Fn(
        &wgpu::ShaderModule,
        &str,
        &wgpu::ShaderModule,
        &str,
        &[(&str, f64)],
    ) -> wgpu::RenderPipeline,
) -> Result<wgpu::RenderPipeline, super::validate::ScenePaintError> {
    shader.try_cached_pipeline(
        Some(policy),
        |policy| nana_gpu::PipelineKey {
            generation: policy.generation(),
            target_format: nana_gpu::__framework::format_from_wgpu(format),
            sample_count: 1,
            shader: 0x6465_7374_7069_7065,
            layout: layout_key,
            material,
            primitive: 0,
            blend: 1,
            depth: 0,
            vertex_layout: 0,
        },
        device,
        vertex,
        fragment,
        constants,
        build,
    )
}

fn dest_blit_layout_key() -> u64 {
    ResourceTable::new(vec![
        LogicalBinding::new(
            0,
            LogicalBindingType::SampledTexture,
            &[ShaderStage::Fragment],
        ),
        LogicalBinding::new(1, LogicalBindingType::Sampler, &[ShaderStage::Fragment]),
        LogicalBinding::new(
            2,
            LogicalBindingType::UniformBuffer,
            &[ShaderStage::Fragment],
        )
        .min_size(PRESENTATION_UNIFORM_SIZE),
    ])
    .expect("dest blit table")
    .layout_key()
}

fn dest_clear_rect_layout_key() -> u64 {
    ResourceTable::new(vec![
        LogicalBinding::new(
            2,
            LogicalBindingType::UniformBuffer,
            &[ShaderStage::Fragment],
        )
        .min_size(PRESENTATION_UNIFORM_SIZE),
    ])
    .expect("dest clear rect table")
    .layout_key()
}

fn dest_group_layout_key() -> u64 {
    let group = ResourceTable::new(vec![
        LogicalBinding::new(
            0,
            LogicalBindingType::SampledTexture,
            &[ShaderStage::Fragment],
        ),
        LogicalBinding::new(1, LogicalBindingType::Sampler, &[ShaderStage::Fragment]),
        LogicalBinding::new(
            2,
            LogicalBindingType::DynamicBufferSlice,
            &[ShaderStage::Fragment],
        )
        .min_size(GROUP_UNIFORM_SIZE),
    ])
    .expect("dest group table")
    .layout_key();
    group ^ super::motion::motion_layout_key().rotate_left(19)
}

/// The group-blend layout: the group's bindings plus the backdrop copy the
/// blend reads at binding 3.
fn dest_group_blend_layout_key() -> u64 {
    let blend = ResourceTable::new(vec![
        LogicalBinding::new(
            0,
            LogicalBindingType::SampledTexture,
            &[ShaderStage::Fragment],
        ),
        LogicalBinding::new(1, LogicalBindingType::Sampler, &[ShaderStage::Fragment]),
        LogicalBinding::new(
            2,
            LogicalBindingType::DynamicBufferSlice,
            &[ShaderStage::Fragment],
        )
        .min_size(GROUP_UNIFORM_SIZE),
        LogicalBinding::new(
            3,
            LogicalBindingType::SampledTexture,
            &[ShaderStage::Fragment],
        ),
    ])
    .expect("dest group blend table")
    .layout_key();
    blend ^ super::motion::motion_layout_key().rotate_left(19)
}

/// What the precompiled group stages must have been compiled from: the
/// program and its resource layout key, for the group or, with `blend`, the
/// group blend that reads the backdrop.
#[cfg(test)]
pub(super) fn precompiled_inputs(blend: bool) -> (String, u64) {
    if blend {
        (
            super::wgsl::joined(&[
                super::wgsl::COLOR,
                super::wgsl::MOTION,
                super::wgsl::LAYER,
                super::wgsl::LAYER_BLEND,
            ]),
            dest_group_blend_layout_key(),
        )
    } else {
        (
            super::wgsl::joined(&[super::wgsl::COLOR, super::wgsl::MOTION, super::wgsl::LAYER]),
            dest_group_layout_key(),
        )
    }
}

const GROUP_UNIFORM_STRIDE: u64 = 256;
const GROUP_UNIFORM_SLOTS: u64 = 64;
const GROUP_UNIFORM_SIZE: u64 = 224;
const PRESENTATION_UNIFORM_SIZE: u64 = 16;

#[derive(Debug, Clone, Copy)]
pub(super) struct GroupSlot {
    pub opacity: f32,
    pub clip: FragmentClip,
    pub filter: [f32; 3],
    pub filter_hue: f32,
    pub filter_blur: f32,
    pub mix_blend: u32,
    pub drop_shadow_offset: [f32; 2],
    pub drop_shadow_blur: f32,
    pub filter_invert: f32,
    pub drop_shadow_color: [f32; 4],
    /// A scroll edge fade in dest pixels: the top edge, the bottom edge, and
    /// the lengths of the bands the alpha ramps across below and above
    /// them. Zero lengths fade nothing.
    pub edge_fade: [f32; 4],
    /// An open shutter's streak in dest pixels: where the group's content
    /// was at the start of the exposure, relative to now (Issue #323).
    pub motion_streak: [f32; 2],
    /// Taps either side of the centre the element blur samples per axis:
    /// 2 (a 5×5 kernel) up to the 16 px cap, more past it (Issue #314).
    pub filter_blur_taps: f32,
    pub filter_motion_id: u32,
    pub opacity_motion_id: u32,
    pub dest_scale: f32,
    pub max_filter_blur: f32,
    pub filter_opacity: f32,
}

impl GroupSlot {
    /// Whether compositing can put pixels where the group drew none: a blur
    /// or drop shadow spreads them, a colour filter is not relied on to leave
    /// a transparent pixel transparent, and Porter-Duff modes that clear
    /// transparent regions affect the full clip/layer extent.
    pub fn spreads(&self) -> bool {
        self.filter_motion_id != 0
            || self.filter_blur > 0.5
            || self.motion_streak != [0.0, 0.0]
            || self.drop_shadow_color[3] > 0.001
            || self.filter != [1.0, 1.0, 1.0]
            || self.filter_hue.abs() > 0.0001
            || self.filter_invert > 0.0001
            || blend_clears_outside(self.mix_blend)
    }

    pub fn dest(
        opacity: f32,
        filter: [f32; 3],
        filter_hue: f32,
        filter_blur: f32,
        mix_blend: u32,
        clip: FragmentClip,
    ) -> Self {
        Self {
            opacity,
            clip,
            filter,
            filter_hue,
            filter_blur,
            mix_blend,
            drop_shadow_offset: [0.0, 0.0],
            drop_shadow_blur: 0.0,
            filter_invert: 0.0,
            drop_shadow_color: [0.0, 0.0, 0.0, 0.0],
            edge_fade: [0.0; 4],
            motion_streak: [0.0, 0.0],
            filter_blur_taps: 2.0,
            filter_motion_id: 0,
            opacity_motion_id: 0,
            dest_scale: 1.0,
            max_filter_blur: nana_ui_core::ColorFilter::MAX_BLUR_RADIUS,
            filter_opacity: 1.0,
        }
    }

    pub fn clip(clip: FragmentClip) -> Self {
        Self::dest(1.0, [1.0, 1.0, 1.0], 0.0, 0.0, 0, clip)
    }
}

fn pack_polygon(polygon: &[[f32; 2]; 8], count: u8) -> [[f32; 4]; 4] {
    let mut packed = [[0.0; 4]; 4];
    for (index, point) in polygon.iter().enumerate().take(count.min(8) as usize) {
        let slot = index / 2;
        let component = (index % 2) * 2;
        packed[slot][component] = point[0];
        packed[slot][component + 1] = point[1];
    }
    packed
}

fn pack_group_slot(slot: &GroupSlot, corner_exponent: f32) -> [u8; GROUP_UNIFORM_SIZE as usize] {
    let mut bytes = [0u8; GROUP_UNIFORM_SIZE as usize];
    let fields = [
        (0, slot.opacity),
        (4, slot.filter[0]),
        (8, slot.filter[1]),
        (12, slot.filter[2]),
        (16, slot.clip.rect[0]),
        (20, slot.clip.rect[1]),
        (24, slot.clip.rect[2]),
        (28, slot.clip.rect[3]),
        (32, slot.clip.inv_abcd[0]),
        (36, slot.clip.inv_abcd[1]),
        (40, slot.clip.inv_abcd[2]),
        (44, slot.clip.inv_abcd[3]),
        (48, slot.clip.inv_ef[0]),
        (52, slot.clip.inv_ef[1]),
        (56, slot.clip.corner_radius),
    ];
    for (offset, value) in fields {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[60..64].copy_from_slice(&(slot.clip.polygon_count as u32).to_le_bytes());
    let polys = pack_polygon(&slot.clip.polygon, slot.clip.polygon_count);
    for (index, poly) in polys.iter().enumerate() {
        let base = 64 + index * 16;
        for (component, value) in poly.iter().enumerate() {
            let offset = base + component * 4;
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    bytes[128..132].copy_from_slice(&slot.filter_hue.to_le_bytes());
    bytes[132..136].copy_from_slice(&slot.filter_blur.to_le_bytes());
    bytes[136..140].copy_from_slice(&slot.mix_blend.to_le_bytes());
    bytes[140..144].copy_from_slice(&corner_exponent.to_le_bytes());
    bytes[144..148].copy_from_slice(&slot.drop_shadow_offset[0].to_le_bytes());
    bytes[148..152].copy_from_slice(&slot.drop_shadow_offset[1].to_le_bytes());
    bytes[152..156].copy_from_slice(&slot.drop_shadow_blur.to_le_bytes());
    bytes[156..160].copy_from_slice(&slot.filter_invert.to_le_bytes());
    for (index, value) in slot.drop_shadow_color.iter().enumerate() {
        let offset = 160 + index * 4;
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (index, value) in slot.edge_fade.iter().enumerate() {
        let offset = 176 + index * 4;
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[192..196].copy_from_slice(&slot.motion_streak[0].to_le_bytes());
    bytes[196..200].copy_from_slice(&slot.motion_streak[1].to_le_bytes());
    bytes[200..204].copy_from_slice(&slot.filter_blur_taps.to_le_bytes());
    bytes[204..208].copy_from_slice(&slot.filter_motion_id.to_le_bytes());
    bytes[208..212].copy_from_slice(&slot.opacity_motion_id.to_le_bytes());
    bytes[212..216].copy_from_slice(&slot.dest_scale.to_le_bytes());
    bytes[216..220].copy_from_slice(&slot.max_filter_blur.to_le_bytes());
    bytes[220..224].copy_from_slice(&slot.filter_opacity.to_le_bytes());
    bytes
}

/// Taps either side of the centre the element blur of a `logical_blur` px
/// filter samples per axis. Up to [`nana_ui_core::ColorFilter::MAX_BLUR_RADIUS`]
/// it is the 5×5 kernel every group has always used; past it, only a group
/// that opted into the wide cap gets here (Issue #314), and the taps grow so
/// that they stay at most 8 px apart, up to 17×17 at 64 px.
pub(super) fn element_blur_taps(logical_blur: f32) -> f32 {
    if logical_blur <= nana_ui_core::ColorFilter::MAX_BLUR_RADIUS {
        2.0
    } else {
        (logical_blur / 8.0).ceil().clamp(2.0, 8.0)
    }
}

fn blend_multiply() -> wgpu::BlendState {
    wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Dst,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
    }
}

fn blend_screen() -> wgpu::BlendState {
    wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrc,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
    }
}

fn group_layer_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    uniforms: &wgpu::Buffer,
    view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nana-ui.scene.group.bind"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: uniforms,
                    offset: 0,
                    size: NonZeroU64::new(GROUP_UNIFORM_SIZE),
                }),
            },
        ],
    })
}

/// [`nana_ui_core::MixBlendMode::gpu_index`] of the first blend mode the blend
/// unit cannot do.
const FIRST_READING_BLEND: u32 = 3;

/// Internal `GroupSlot::mix_blend` index for a luminance mask layer (`MaskKind::Luminance`).
pub(super) const LUMINANCE_MASK_BLEND: u32 = 26;

pub(super) fn blend_clears_outside(mix_blend: u32) -> bool {
    matches!(mix_blend, 16 | 17 | 20 | 22 | 24 | LUMINANCE_MASK_BLEND)
}

pub(super) fn slot_reads_backdrop(slot: &GroupSlot) -> bool {
    slot.mix_blend >= FIRST_READING_BLEND
}

fn group_blend_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    uniforms: &wgpu::Buffer,
    view: &wgpu::TextureView,
    backdrop: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nana-ui.scene.group.blend.bind"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: uniforms,
                    offset: 0,
                    size: NonZeroU64::new(GROUP_UNIFORM_SIZE),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(backdrop),
            },
        ],
    })
}

/// The pipeline for blend modes that read the backdrop, and its bind group
/// layout. Built the first time a frame has such a group: most apps never do.
pub(super) fn try_reading_blend_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    policy: &nana_gpu::GpuDeviceState,
) -> Result<(wgpu::BindGroupLayout, wgpu::RenderPipeline), super::validate::ScenePaintError> {
    let group_blend_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("nana-ui.scene.group.blend.layout"),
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
                    min_binding_size: NonZeroU64::new(GROUP_UNIFORM_SIZE),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let group_blend_shader = super::wgsl::program_joined!(
        "nana-ui.scene.group.blend.shader",
        [
            super::wgsl::COLOR,
            super::wgsl::MOTION,
            super::wgsl::LAYER,
            super::wgsl::LAYER_BLEND,
        ]
    );
    #[cfg(target_os = "windows")]
    let group_blend_shader = group_blend_shader.precompiled(
        &super::precompiled::GROUP_BLEND,
        super::precompiled::runs_on_device(device),
        dest_group_blend_layout_key,
    );
    let motion_layout = super::motion::motion_bind_layout_for_policy(device, Some(policy));
    let group_blend_pipeline_layout =
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nana-ui.scene.group.blend.pipeline"),
            bind_group_layouts: &[Some(&group_blend_layout), Some(&motion_layout)],
            immediate_size: 0,
        });
    let group_pipeline_blend = try_cached_dest_pipeline(
        policy,
        &group_blend_shader,
        device,
        format,
        6,
        dest_group_blend_layout_key(),
        "vs_main",
        "fs_blend",
        &[],
        |vs_module, vs_ep, fs_module, fs_ep, _| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("nana-ui.scene.group.pipeline.blend"),
                layout: Some(&group_blend_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: vs_module,
                    entry_point: Some(vs_ep),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: fs_module,
                    entry_point: Some(fs_ep),
                    // The shader already composited against the backdrop copy.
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
    )?;
    Ok((group_blend_layout, group_pipeline_blend))
}

#[allow(clippy::too_many_arguments)]
fn build_group_pipeline_desc(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
    label: &'static str,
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct DestPassCounts {
    pub color: u32,
    pub msaa: u32,
    pub blit: u32,
    pub group: u32,
    pub backdrop: u32,
    /// Dest pixels the groups composited over, summed.
    pub composite_pixels: u64,
    /// Copies of the dest's text-free prefix into its snapshot, and back.
    pub prefix_store: u32,
    pub prefix_restore: u32,
    pub msaa_allocated: bool,
}

/// Where a frame's paint stops being what the last frame painted while only
/// per-glyph presentation moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PrefixSplit {
    /// A UI-only frame's geometry pass: everything but its text and icons.
    Geometry,
    /// An ordered frame's commands before this index.
    Ordered(usize),
}

/// The dest as it stood at a [`PrefixSplit`].
struct PrefixSnapshot {
    texture: wgpu::Texture,
    /// What the texture holds; `None` until a frame stores it, and again
    /// once the batch that painted it is gone.
    holds: Option<PrefixSplit>,
}

struct ReadingBlend {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    backdrop: wgpu::Texture,
    backdrop_view: wgpu::TextureView,
}

struct GroupLayer {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
    /// With the backdrop copy bound, for blend modes that read it. Built on
    /// the first frame that needs one.
    blend_bind_group: Option<wgpu::BindGroup>,
}

struct ColorAttachment {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    blit_bind_group: wgpu::BindGroup,
}

fn create_color_attachment(
    device: &wgpu::Device,
    bind_layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    presentation_uniforms: &ShadowUniform<16>,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
) -> ColorAttachment {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("nana-ui.scene.dest.color"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let blit_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nana-ui.scene.dest.blit.bind"),
        layout: bind_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: presentation_uniforms.as_entire_binding(),
            },
        ],
    });
    ColorAttachment {
        texture,
        view,
        blit_bind_group,
    }
}

pub(super) struct DestTarget {
    pub width: u32,
    pub height: u32,
    pub msaa_allocated: bool,
    format: wgpu::TextureFormat,
    target_format: wgpu::TextureFormat,
    presentation: ScenePresentationProfile,
    msaa: Option<wgpu::TextureView>,
    color: Option<ColorAttachment>,
    color_idle: IdleDecay,
    blit_bind_layout: wgpu::BindGroupLayout,
    blit_sampler: wgpu::Sampler,
    blit_pipeline: wgpu::RenderPipeline,
    /// The blit that stores encoded-premultiplied pixels for compositor
    /// surfaces (see [`AlphaEncoding::Gamma`]). Wide-gamut profiles use their
    /// presentation-aware entry point here as well.
    blit_gamma_pipeline: Option<wgpu::RenderPipeline>,
    blit_presentation_pipeline: Option<wgpu::RenderPipeline>,
    /// Replacement variants used when the destination attachment was
    /// cleared for this scene. The scene target already contains its clear
    /// colour, so blending it over the same surface clear would apply alpha
    /// twice (and make a 25% clear become 44%).
    blit_clear_pipeline: wgpu::RenderPipeline,
    blit_clear_gamma_pipeline: Option<wgpu::RenderPipeline>,
    blit_clear_presentation_pipeline: Option<wgpu::RenderPipeline>,
    presentation_uniforms: ShadowUniform<16>,
    group_layers: Vec<GroupLayer>,
    group_idle: IdleDecay,
    group_pipeline: wgpu::RenderPipeline,
    group_pipeline_multiply: wgpu::RenderPipeline,
    group_pipeline_screen: wgpu::RenderPipeline,
    /// CSS blend modes past multiply and screen: read a copy of the parent
    /// target and replace it with the blended result.
    /// Its bind group layout and pipeline, and the parent target, copied
    /// before a reading blend composites onto it. Built on the first frame
    /// that has such a group.
    reading_blend: Option<ReadingBlend>,
    reading_blend_idle: IdleDecay,
    group_bind_layout: wgpu::BindGroupLayout,
    group_sampler: wgpu::Sampler,
    group_uniforms: ManagedBuffer,
    group_uniform_slots: u64,
    group_uniform_bytes: Vec<[u8; GROUP_UNIFORM_SIZE as usize]>,
    group_uniform_idle: IdleDecay,
    slot_blend: Vec<u32>,
    policy: nana_gpu::GpuDeviceState,
    dummy_motion: wgpu::BindGroup,
    /// Kept only while per-glyph presentation plays; see [`PrefixSplit`].
    prefix: Option<PrefixSnapshot>,
}

/// Per-target 16-byte uniform + bind group for scissored partial-damage root
/// clears (`fs_solid_clear` in `blit.wgsl`). Lazily allocated on first use.
#[derive(Default)]
pub(super) struct ClearRectTarget {
    resource: Option<ClearRectResource>,
}

struct ClearRectResource {
    uniform: ShadowUniform<16>,
    bind_group: wgpu::BindGroup,
}

/// What a [`DestTarget`] draws its blits and group composites with: layouts
/// and pipelines, nothing sized. A painter builds its own beside its other
/// pipeline families (see `SceneWgpuPainter::new_with_presentation`), so its
/// first frame, a window's first, has none of them to compile.
#[derive(Clone)]
pub(super) struct DestPipelines {
    format: wgpu::TextureFormat,
    target_format: wgpu::TextureFormat,
    presentation: ScenePresentationProfile,
    pub(super) bind_layout: wgpu::BindGroupLayout,
    blit_pipeline: wgpu::RenderPipeline,
    blit_gamma_pipeline: Option<wgpu::RenderPipeline>,
    blit_presentation_pipeline: Option<wgpu::RenderPipeline>,
    blit_clear_pipeline: wgpu::RenderPipeline,
    blit_clear_gamma_pipeline: Option<wgpu::RenderPipeline>,
    blit_clear_presentation_pipeline: Option<wgpu::RenderPipeline>,
    clear_rect_bind_layout: wgpu::BindGroupLayout,
    clear_rect_pipeline: wgpu::RenderPipeline,
    group_bind_layout: wgpu::BindGroupLayout,
    group_pipeline: wgpu::RenderPipeline,
    group_pipeline_multiply: wgpu::RenderPipeline,
    group_pipeline_screen: wgpu::RenderPipeline,
}

impl DestPipelines {
    pub(super) fn try_new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        target_format: wgpu::TextureFormat,
        presentation: ScenePresentationProfile,
        policy: &nana_gpu::GpuDeviceState,
    ) -> Result<Self, super::validate::ScenePaintError> {
        let bind_layout = if policy.generation().get() != 0 {
            let stages = &[ShaderStage::Fragment];
            let table = ResourceTable::new(vec![
                LogicalBinding::new(0, LogicalBindingType::SampledTexture, stages),
                LogicalBinding::new(1, LogicalBindingType::Sampler, stages),
                LogicalBinding::new(2, LogicalBindingType::UniformBuffer, stages)
                    .min_size(PRESENTATION_UNIFORM_SIZE),
            ])
            .expect("dest blit logical table is valid")
            .for_generation(policy.generation());
            let logical =
                nana_gpu::__framework::logical_layout(device, policy.generation(), &table)
                    .expect("dest blit logical layout matches the device");
            nana_gpu::__framework::resource_layout(&logical).clone()
        } else {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("nana-ui.scene.dest.blit.layout"),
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
                            min_binding_size: NonZeroU64::new(PRESENTATION_UNIFORM_SIZE),
                        },
                        count: None,
                    },
                ],
            })
        };
        let blit_shader =
            super::wgsl::program!("nana-ui.scene.dest.blit.shader", super::wgsl::BLIT);
        let blit_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nana-ui.scene.dest.blit.pipeline"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });
        let make_blit = |material: u64,
                         entry_point: &str,
                         constants: &[(&str, f64)],
                         label: &str,
                         blend: Option<wgpu::BlendState>| {
            try_cached_dest_pipeline(
                policy,
                &blit_shader,
                device,
                target_format,
                material,
                dest_blit_layout_key(),
                "vs_main",
                entry_point,
                constants,
                |vs_module, vs_ep, fs_module, fs_ep, fs_constants| {
                    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some(label),
                        layout: Some(&blit_pipeline_layout),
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
                                format: target_format,
                                blend,
                                write_mask: wgpu::ColorWrites::ALL,
                            })],
                            compilation_options: wgpu::PipelineCompilationOptions {
                                constants: fs_constants,
                                ..Default::default()
                            },
                        }),
                        primitive: wgpu::PrimitiveState::default(),
                        depth_stencil: None,
                        multisample: wgpu::MultisampleState::default(),
                        multiview_mask: None,
                        cache: None,
                    })
                },
            )
        };
        let blit_pipeline = make_blit(
            1,
            "fs_main",
            &[],
            "nana-ui.scene.dest.blit.pipeline",
            Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        )?;
        let blit_clear_pipeline = make_blit(
            0x80,
            "fs_main",
            &[],
            "nana-ui.scene.dest.blit.clear.pipeline",
            None,
        )?;
        // `direct_linear` is the compatibility path used by the public
        // offscreen constructor. It must retain the old raw-linear bytes and
        // therefore must not acquire a presentation pass.
        let direct_srgb =
            !presentation.is_direct_linear() && !presentation.requires_float_working_target();
        let presentation_mode = match (presentation.color_space, presentation.force_float_working) {
            (ScenePresentationColorSpace::Srgb, false) => 0.0,
            (ScenePresentationColorSpace::DisplayP3, false) => 1.0,
            (ScenePresentationColorSpace::ExtendedSrgbLinear, _) => 2.0,
            (ScenePresentationColorSpace::ExtendedSrgb, _) => 3.0,
            (ScenePresentationColorSpace::ExtendedDisplayP3, _) => 4.0,
            (ScenePresentationColorSpace::Srgb, true) => 5.0,
            (ScenePresentationColorSpace::DisplayP3, true) => 6.0,
            (ScenePresentationColorSpace::Bt2100Pq, _) => 7.0,
            (ScenePresentationColorSpace::Bt2100Hlg, _) => 8.0,
        };
        let make_presentation = |gamma: bool, clear: bool| {
            let (entry, constants_buf);
            let constants: &[(&str, f64)] = if direct_srgb && gamma {
                entry = "fs_gamma_premultiplied";
                &[]
            } else {
                entry = "fs_present";
                constants_buf = [
                    ("PRESENT_MODE", presentation_mode),
                    ("GAMMA_ALPHA", if gamma { 1.0 } else { 0.0 }),
                    (
                        "SRGB_TARGET",
                        if target_format.is_srgb() { 1.0 } else { 0.0 },
                    ),
                ];
                &constants_buf
            };
            let material = if clear { 0x180 } else { 0x100 }
                + presentation.color_space as u64
                + (u64::from(presentation.force_float_working) << 4)
                + (u64::from(target_format.is_srgb()) << 5)
                + (u64::from(gamma) << 6);
            let label = if clear {
                "nana-ui.scene.dest.blit.clear.presentation.pipeline"
            } else {
                "nana-ui.scene.dest.blit.presentation.pipeline"
            };
            let blend = (!clear).then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
            make_blit(material, entry, constants, label, blend)
        };
        let blit_gamma_pipeline = if !presentation.is_direct_linear() {
            Some(make_presentation(true, false)?)
        } else {
            None
        };
        let blit_presentation_pipeline = if !presentation.is_direct_linear() && !direct_srgb {
            Some(make_presentation(false, false)?)
        } else {
            None
        };
        let blit_clear_gamma_pipeline = if !presentation.is_direct_linear() {
            Some(make_presentation(true, true)?)
        } else {
            None
        };
        let blit_clear_presentation_pipeline = if !presentation.is_direct_linear() && !direct_srgb {
            Some(make_presentation(false, true)?)
        } else {
            None
        };
        let clear_rect_bind_layout = if policy.generation().get() != 0 {
            let table = ResourceTable::new(vec![
                LogicalBinding::new(
                    2,
                    LogicalBindingType::UniformBuffer,
                    &[ShaderStage::Fragment],
                )
                .min_size(PRESENTATION_UNIFORM_SIZE),
            ])
            .expect("dest clear rect logical table is valid")
            .for_generation(policy.generation());
            let logical =
                nana_gpu::__framework::logical_layout(device, policy.generation(), &table)
                    .expect("dest clear rect logical layout matches the device");
            nana_gpu::__framework::resource_layout(&logical).clone()
        } else {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("nana-ui.scene.dest.clear_rect.layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(PRESENTATION_UNIFORM_SIZE),
                    },
                    count: None,
                }],
            })
        };
        let clear_rect_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("nana-ui.scene.dest.clear_rect.pipeline.layout"),
                bind_group_layouts: &[Some(&clear_rect_bind_layout)],
                immediate_size: 0,
            });
        let clear_rect_pipeline = try_cached_dest_pipeline(
            policy,
            &blit_shader,
            device,
            format,
            7,
            dest_clear_rect_layout_key(),
            "vs_main",
            "fs_solid_clear",
            &[],
            |vs_module, vs_ep, fs_module, fs_ep, _| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("nana-ui.scene.dest.clear_rect.pipeline"),
                    layout: Some(&clear_rect_pipeline_layout),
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
                            blend: Some(wgpu::BlendState::REPLACE),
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
        )?;
        let group_table = ResourceTable::new(vec![
            LogicalBinding::new(
                0,
                LogicalBindingType::SampledTexture,
                &[ShaderStage::Fragment],
            ),
            LogicalBinding::new(1, LogicalBindingType::Sampler, &[ShaderStage::Fragment]),
            LogicalBinding::new(
                2,
                LogicalBindingType::DynamicBufferSlice,
                &[ShaderStage::Fragment],
            )
            .min_size(GROUP_UNIFORM_SIZE),
        ])
        .expect("dest group logical table is valid")
        .for_generation(policy.generation());
        let group_logical =
            nana_gpu::__framework::logical_layout(device, policy.generation(), &group_table)
                .expect("dest group logical layout matches the device");
        let group_bind_layout = nana_gpu::__framework::resource_layout(&group_logical).clone();
        let group_shader = super::wgsl::program_joined!(
            "nana-ui.scene.group.shader",
            [super::wgsl::COLOR, super::wgsl::MOTION, super::wgsl::LAYER]
        );
        #[cfg(target_os = "windows")]
        let group_shader = group_shader.precompiled(
            &super::precompiled::GROUP,
            super::precompiled::runs_on_device(device),
            dest_group_layout_key,
        );
        let motion_layout = super::motion::motion_bind_layout_for_policy(device, Some(policy));
        let group_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("nana-ui.scene.group.pipeline"),
                bind_group_layouts: &[Some(&group_bind_layout), Some(&motion_layout)],
                immediate_size: 0,
            });
        let make_group = |material: u64, blend: wgpu::BlendState, label: &'static str| {
            try_cached_dest_pipeline(
                policy,
                &group_shader,
                device,
                format,
                material,
                dest_group_layout_key(),
                "vs_main",
                "fs_main",
                &[],
                |vs_module, vs_ep, fs_module, fs_ep, _| {
                    build_group_pipeline_desc(
                        device,
                        &group_pipeline_layout,
                        format,
                        blend,
                        label,
                        vs_module,
                        vs_ep,
                        fs_module,
                        fs_ep,
                    )
                },
            )
        };
        let group_pipeline = make_group(
            3,
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            "nana-ui.scene.group.pipeline",
        )?;
        let group_pipeline_multiply =
            make_group(4, blend_multiply(), "nana-ui.scene.group.pipeline.multiply")?;
        let group_pipeline_screen =
            make_group(5, blend_screen(), "nana-ui.scene.group.pipeline.screen")?;
        Ok(Self {
            format,
            target_format,
            presentation,
            bind_layout,
            blit_pipeline,
            blit_gamma_pipeline,
            blit_presentation_pipeline,
            blit_clear_pipeline,
            blit_clear_gamma_pipeline,
            blit_clear_presentation_pipeline,
            clear_rect_bind_layout,
            clear_rect_pipeline,
            group_bind_layout,
            group_pipeline,
            group_pipeline_multiply,
            group_pipeline_screen,
        })
    }

    pub(super) fn working_format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub(super) fn presentation(&self) -> ScenePresentationProfile {
        self.presentation
    }

    pub(super) fn prepare_clear_rect(
        &self,
        target: &mut ClearRectTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        clear_premul: [f32; 4],
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let bytes: &[u8; 16] = bytemuck::cast_ref(&clear_premul);
        let resource = target.resource.get_or_insert_with(|| {
            let uniform = ShadowUniform::<16>::new(device, "nana-ui.scene.dest.clear_rect.uniform");
            if let Some(work) = gpu_work {
                work.record_realloc();
            }
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("nana-ui.scene.dest.clear_rect.bind"),
                layout: &self.clear_rect_bind_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform.as_entire_binding(),
                }],
            });
            ClearRectResource {
                uniform,
                bind_group,
            }
        });
        resource.uniform.write_if_changed(queue, gpu_work, bytes);
    }

    pub(super) fn draw_clear_rect(
        &self,
        target: &ClearRectTarget,
        pass: &mut wgpu::RenderPass<'_>,
        dest_size: [u32; 2],
        scissor: PhysicalRect,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let Some(resource) = target.resource.as_ref() else {
            return;
        };
        if scissor.width == 0 || scissor.height == 0 {
            return;
        }
        pass.set_viewport(
            0.0,
            0.0,
            dest_size[0].max(1) as f32,
            dest_size[1].max(1) as f32,
            0.0,
            1.0,
        );
        pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
        pass.set_pipeline(&self.clear_rect_pipeline);
        pass.set_bind_group(0, &resource.bind_group, &[]);
        pass.draw(0..3, 0..1);
        if let Some(work) = gpu_work {
            work.record_draw_batch();
            work.record_draw_call();
        }
    }

    #[cfg(all(test, target_vendor = "apple"))]
    pub(super) fn prewarm_all_for_msl_regen(
        device: &wgpu::Device,
        policy: &nana_gpu::GpuDeviceState,
    ) {
        let format = wgpu::TextureFormat::Rgba16Float;
        let dest = Self::try_new(
            device,
            format,
            wgpu::TextureFormat::Bgra8UnormSrgb,
            crate::ScenePresentationProfile::sdr(nana_gpu::GpuTextureFormat::BGRA8_UNORM_SRGB),
            policy,
        )
        .expect("prewarm dest pipelines");
        let _ = try_reading_blend_pipeline(device, format, policy).expect("prewarm reading blend");
        let blit = super::wgsl::program!("nana-ui.scene.dest.blit.shader", super::wgsl::BLIT);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nana-ui.scene.dest.blit.regen.pipeline"),
            bind_group_layouts: &[Some(&dest.bind_layout)],
            immediate_size: 0,
        });
        for mode in 0u32..=8 {
            for gamma in [false, true] {
                for srgb_target in [false, true] {
                    let target_format = if srgb_target {
                        wgpu::TextureFormat::Bgra8UnormSrgb
                    } else {
                        wgpu::TextureFormat::Bgra8Unorm
                    };
                    let constants = [
                        ("PRESENT_MODE", f64::from(mode)),
                        ("GAMMA_ALPHA", if gamma { 1.0 } else { 0.0 }),
                        ("SRGB_TARGET", if srgb_target { 1.0 } else { 0.0 }),
                    ];
                    let _ = blit.try_pipeline(
                        device,
                        "vs_main",
                        "fs_present",
                        &constants,
                        |vs_module, vs_ep, fs_module, fs_ep, fs_constants| {
                            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                                label: Some("nana-ui.scene.dest.blit.regen"),
                                layout: Some(&pipeline_layout),
                                vertex: wgpu::VertexState {
                                    module: vs_module,
                                    entry_point: Some(vs_ep),
                                    buffers: &[],
                                    compilation_options: wgpu::PipelineCompilationOptions::default(
                                    ),
                                },
                                fragment: Some(wgpu::FragmentState {
                                    module: fs_module,
                                    entry_point: Some(fs_ep),
                                    targets: &[Some(wgpu::ColorTargetState {
                                        format: target_format,
                                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                                        write_mask: wgpu::ColorWrites::ALL,
                                    })],
                                    compilation_options: wgpu::PipelineCompilationOptions {
                                        constants: fs_constants,
                                        ..Default::default()
                                    },
                                }),
                                primitive: wgpu::PrimitiveState::default(),
                                depth_stencil: None,
                                multisample: wgpu::MultisampleState::default(),
                                multiview_mask: None,
                                cache: None,
                            })
                        },
                    );
                }
            }
        }
    }
}

fn msaa_view(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("nana-ui.scene.dest.msaa"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 4,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TRANSIENT_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

impl DestTarget {
    #[allow(clippy::too_many_arguments)]
    /// `built` is the painter's own [`DestPipelines`], used when they are
    /// for this target's formats.
    #[cfg(test)]
    pub(super) fn ensure(
        current: &mut Option<Self>,
        built: Option<&DestPipelines>,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        target_format: wgpu::TextureFormat,
        presentation: ScenePresentationProfile,
        width: u32,
        height: u32,
        want_msaa: bool,
        want_color: bool,
        policy: &nana_gpu::GpuDeviceState,
    ) {
        Self::try_ensure(
            current,
            built,
            device,
            format,
            target_format,
            presentation,
            width,
            height,
            want_msaa,
            want_color,
            policy,
        )
        .expect("dest target test build");
    }

    #[allow(clippy::too_many_arguments)]
    /// `built` is the painter's own [`DestPipelines`], used when they are
    /// for this target's formats.
    pub(super) fn try_ensure(
        current: &mut Option<Self>,
        built: Option<&DestPipelines>,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        target_format: wgpu::TextureFormat,
        presentation: ScenePresentationProfile,
        width: u32,
        height: u32,
        want_msaa: bool,
        want_color: bool,
        policy: &nana_gpu::GpuDeviceState,
    ) -> Result<(), super::validate::ScenePaintError> {
        if let Some(target) = current.as_mut()
            && target.width == width
            && target.height == height
            && target.format == format
            && target.target_format == target_format
            && target.presentation == presentation
        {
            // Switching between UI-only and ordered GPU composition changes
            // the attachment, not the color target, bindings or pipelines.
            if want_color {
                if target.color.is_none() {
                    target.color = Some(create_color_attachment(
                        device,
                        &target.blit_bind_layout,
                        &target.blit_sampler,
                        &target.presentation_uniforms,
                        format,
                        width.max(1),
                        height.max(1),
                    ));
                }
                target.color_idle.reset();
            } else {
                target.trim_idle_color();
            }
            if target.msaa_allocated != want_msaa {
                target.msaa = want_msaa.then(|| msaa_view(device, format, width, height));
                target.msaa_allocated = want_msaa;
                target.forget_prefix();
            }
            return Ok(());
        }
        *current = Some(Self::try_new(
            built,
            device,
            format,
            target_format,
            presentation,
            width,
            height,
            want_msaa,
            want_color,
            policy,
        )?);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn try_new(
        built: Option<&DestPipelines>,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        target_format: wgpu::TextureFormat,
        presentation: ScenePresentationProfile,
        width: u32,
        height: u32,
        want_msaa: bool,
        want_color: bool,
        policy: &nana_gpu::GpuDeviceState,
    ) -> Result<Self, super::validate::ScenePaintError> {
        let width = width.max(1);
        let height = height.max(1);
        let msaa = want_msaa.then(|| msaa_view(device, format, width, height));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nana-ui.scene.dest.sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let DestPipelines {
            bind_layout,
            blit_pipeline,
            blit_gamma_pipeline,
            blit_presentation_pipeline,
            blit_clear_pipeline,
            blit_clear_gamma_pipeline,
            blit_clear_presentation_pipeline,
            group_bind_layout,
            group_pipeline,
            group_pipeline_multiply,
            group_pipeline_screen,
            ..
        } = match built
            .filter(|built| {
                built.format == format
                    && built.target_format == target_format
                    && built.presentation == presentation
            })
            .cloned()
        {
            Some(built) => built,
            None => DestPipelines::try_new(device, format, target_format, presentation, policy)?,
        };
        let presentation_uniforms =
            ShadowUniform::<16>::new(device, "nana-ui.scene.dest.presentation.uniforms");
        let color = want_color.then(|| {
            create_color_attachment(
                device,
                &bind_layout,
                &sampler,
                &presentation_uniforms,
                format,
                width,
                height,
            )
        });
        let group_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nana-ui.scene.group.sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let group_uniforms = ManagedBuffer::new(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nana-ui.scene.group.uniforms"),
            size: GROUP_UNIFORM_STRIDE * GROUP_UNIFORM_SLOTS,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
        let motion_layout = super::motion::motion_bind_layout_for_policy(device, Some(policy));
        let dummy_motion =
            super::motion::dummy_motion_bind_group(device, &motion_layout, "nana-ui.scene.group");
        Ok(Self {
            width,
            height,
            msaa_allocated: want_msaa,
            format,
            target_format,
            presentation,
            msaa,
            color,
            color_idle: IdleDecay::default(),
            blit_bind_layout: bind_layout,
            blit_sampler: sampler,
            blit_pipeline,
            blit_gamma_pipeline,
            blit_presentation_pipeline,
            blit_clear_pipeline,
            blit_clear_gamma_pipeline,
            blit_clear_presentation_pipeline,
            presentation_uniforms,
            group_layers: Vec::new(),
            group_idle: IdleDecay::default(),
            group_pipeline,
            group_pipeline_multiply,
            group_pipeline_screen,
            reading_blend: None,
            reading_blend_idle: IdleDecay::default(),
            group_bind_layout,
            group_sampler,
            group_uniforms,
            group_uniform_slots: GROUP_UNIFORM_SLOTS,
            group_uniform_bytes: Vec::new(),
            group_uniform_idle: IdleDecay::default(),
            slot_blend: Vec::new(),
            policy: policy.clone(),
            dummy_motion,
            prefix: None,
        })
    }

    /// Whether this target blits and composites with `pipelines`.
    #[cfg(test)]
    pub(super) fn draws_with(&self, pipelines: &DestPipelines) -> bool {
        self.blit_pipeline == pipelines.blit_pipeline
            && self.blit_clear_pipeline == pipelines.blit_clear_pipeline
            && self.group_pipeline == pipelines.group_pipeline
    }

    #[cfg(test)]
    pub(super) fn group_layer_count(&self) -> usize {
        self.group_layers.len()
    }

    #[cfg(test)]
    pub(super) fn has_reading_blend(&self) -> bool {
        self.reading_blend.is_some()
    }

    pub(super) fn has_color(&self) -> bool {
        self.color.is_some()
    }

    pub(super) fn is_idle_empty(&self) -> bool {
        self.color.is_none()
            && self.msaa.is_none()
            && self.group_layers.is_empty()
            && self.reading_blend.is_none()
            && self.prefix.is_none()
    }

    pub(super) fn release_msaa(&mut self) {
        if self.msaa.is_some() || self.msaa_allocated {
            self.msaa = None;
            self.msaa_allocated = false;
            self.forget_prefix();
        }
    }

    pub(super) fn trim_idle_color(&mut self) {
        if self.color.is_some() {
            if self.color_idle.tick() {
                self.color = None;
                self.prefix = None;
            }
        } else {
            self.color_idle.reset();
        }
    }

    pub(super) fn color_view(&self) -> &wgpu::TextureView {
        &self.color.as_ref().expect("retained dest color").view
    }

    /// Whether the snapshot holds the dest as it stood at `split`.
    pub(super) fn prefix_holds(&self, split: PrefixSplit) -> bool {
        self.prefix
            .as_ref()
            .is_some_and(|prefix| prefix.holds == Some(split))
    }

    /// The batch that painted the snapshot is gone; keep its memory for the
    /// next one.
    pub(super) fn forget_prefix(&mut self) {
        if let Some(prefix) = self.prefix.as_mut() {
            prefix.holds = None;
        }
    }

    /// Nothing per-glyph plays any more: give the snapshot's memory back.
    pub(super) fn release_prefix(&mut self) {
        self.prefix = None;
    }

    #[cfg(all(test, feature = "rich-text"))]
    pub(super) fn prefix_allocated(&self) -> bool {
        self.prefix.is_some()
    }

    /// Allocate the snapshot a frame is about to store into.
    pub(super) fn reserve_prefix(&mut self, device: &wgpu::Device) {
        if self.prefix.is_some() {
            return;
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("nana-ui.scene.dest.prefix"),
            size: wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.prefix = Some(PrefixSnapshot {
            texture,
            holds: None,
        });
    }

    /// Copy the dest into the snapshot reserved for it. The snapshot holds
    /// `split` once [`Self::mark_prefix`] says so.
    pub(super) fn store_prefix(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        counts: &mut DestPassCounts,
    ) {
        let Some(prefix) = self.prefix.as_ref() else {
            return;
        };
        counts.prefix_store = counts.prefix_store.saturating_add(1);
        let color = self.color.as_ref().expect("retained dest color");
        encoder.copy_texture_to_texture(
            color.texture.as_image_copy(),
            prefix.texture.as_image_copy(),
            self.extent(),
        );
    }

    pub(super) fn mark_prefix(&mut self, split: PrefixSplit) {
        if let Some(prefix) = self.prefix.as_mut() {
            prefix.holds = Some(split);
        }
    }

    /// Put the snapshot back as the dest's content.
    pub(super) fn restore_prefix(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        counts: &mut DestPassCounts,
    ) {
        let Some(prefix) = self.prefix.as_ref() else {
            return;
        };
        counts.prefix_restore = counts.prefix_restore.saturating_add(1);
        let color = self.color.as_ref().expect("retained dest color");
        encoder.copy_texture_to_texture(
            prefix.texture.as_image_copy(),
            color.texture.as_image_copy(),
            self.extent(),
        );
    }

    fn extent(&self) -> wgpu::Extent3d {
        wgpu::Extent3d {
            width: self.width,
            height: self.height,
            depth_or_array_layers: 1,
        }
    }

    /// Update the presentation parameters without changing the target or any
    /// render pipeline. Display headroom is event-driven and lands here as a
    /// single 16-byte uniform write when it actually changes.
    pub(super) fn set_presentation_parameters(
        &mut self,
        queue: &wgpu::Queue,
        parameters: ScenePresentationParameters,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let uniform = parameters.to_uniform();
        let bytes: &[u8; 16] = bytemuck::cast_ref(&uniform);
        self.presentation_uniforms
            .write_if_changed(queue, gpu_work, bytes);
    }

    pub(super) fn group_view(&self, layer: usize) -> &wgpu::TextureView {
        &self.group_layers[layer].view
    }

    pub(super) fn try_prepare_groups(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layers: usize,
        slots: &[GroupSlot],
        corner_exponent: f32,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) -> Result<(), super::validate::ScenePaintError> {
        while self.group_layers.len() < layers {
            self.push_group_layer(device);
        }
        let needed = (slots.len() as u64).max(1);
        if needed > self.group_uniform_slots {
            self.resize_group_uniforms(device, needed, gpu_work);
        }
        for (index, slot) in slots.iter().enumerate() {
            let bytes = pack_group_slot(slot, corner_exponent);
            if self.group_uniform_bytes.get(index) == Some(&bytes) {
                continue;
            }
            let offset = index as u64 * GROUP_UNIFORM_STRIDE;
            if let Some(work) = gpu_work {
                work.write_buffer(queue, &self.group_uniforms, offset, &bytes);
            } else {
                queue.write_buffer(&self.group_uniforms, offset, &bytes);
            }
            if index < self.group_uniform_bytes.len() {
                self.group_uniform_bytes[index] = bytes;
            } else {
                self.group_uniform_bytes.push(bytes);
            }
        }
        self.group_uniform_bytes.truncate(slots.len());
        self.slot_blend = slots.iter().map(|slot| slot.mix_blend).collect();
        let has_reading_blend = self
            .slot_blend
            .iter()
            .any(|blend| *blend >= FIRST_READING_BLEND);
        if has_reading_blend {
            self.try_prepare_reading_blends(device)?;
        }
        self.trim_idle_groups(device, layers, slots.len(), has_reading_blend, gpu_work);
        Ok(())
    }

    pub(super) fn trim_idle_groups(
        &mut self,
        device: &wgpu::Device,
        active_layers: usize,
        active_slots: usize,
        active_reading_blend: bool,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        if active_layers == 0 {
            self.slot_blend.clear();
        }
        if self.group_layers.len() > active_layers {
            if self.group_idle.tick() {
                self.group_layers.truncate(active_layers);
            }
        } else {
            self.group_idle.reset();
        }

        if self.reading_blend.is_some() && !active_reading_blend {
            if self.reading_blend_idle.tick() {
                self.reading_blend = None;
                for layer in &mut self.group_layers {
                    layer.blend_bind_group = None;
                }
            }
        } else {
            self.reading_blend_idle.reset();
        }

        let target_slots = (active_slots as u64)
            .next_power_of_two()
            .max(GROUP_UNIFORM_SLOTS);
        if self.group_uniform_slots > GROUP_UNIFORM_SLOTS
            && target_slots * 2 <= self.group_uniform_slots
        {
            if self.group_uniform_idle.tick() {
                self.resize_group_uniforms(device, target_slots, gpu_work);
            }
        } else {
            self.group_uniform_idle.reset();
        }
    }

    /// The backdrop copy and a bind group per layer that reads it.
    fn try_prepare_reading_blends(
        &mut self,
        device: &wgpu::Device,
    ) -> Result<(), super::validate::ScenePaintError> {
        if self.reading_blend.is_none() {
            let (layout, pipeline) = try_reading_blend_pipeline(device, self.format, &self.policy)?;
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("nana-ui.scene.group.backdrop"),
                size: wgpu::Extent3d {
                    width: self.width,
                    height: self.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            self.reading_blend = Some(ReadingBlend {
                layout,
                pipeline,
                backdrop: texture,
                backdrop_view: view,
            });
            for layer in &mut self.group_layers {
                layer.blend_bind_group = None;
            }
        }
        let reading = self.reading_blend.as_ref().expect("built above");
        for layer in &mut self.group_layers {
            if layer.blend_bind_group.is_none() {
                layer.blend_bind_group = Some(group_blend_bind_group(
                    device,
                    &reading.layout,
                    &self.group_sampler,
                    &self.group_uniforms,
                    &layer.view,
                    &reading.backdrop_view,
                ));
            }
        }
        Ok(())
    }

    /// Whether `slot` composites with a blend mode that reads the backdrop.
    pub(super) fn reads_backdrop(&self, slot: u32) -> bool {
        self.slot_blend
            .get(slot as usize)
            .is_some_and(|blend| *blend >= FIRST_READING_BLEND)
    }

    /// Whether `slot` clears destination pixels outside the drawn source region
    /// (Porter-Duff `Copy`/`SourceIn`/`SourceOut`/`DestinationIn`/`DestinationAtop`
    /// and alpha/luminance mask layers).
    pub(super) fn clears_outside(&self, slot: u32) -> bool {
        self.slot_blend
            .get(slot as usize)
            .is_some_and(|blend| blend_clears_outside(*blend))
    }

    /// Copy `area` of what a reading blend composites onto — `parent`'s
    /// layer, or the dest itself — into the same place in the backdrop
    /// texture. The composite is scissored to `area`, so nothing else of the
    /// backdrop is read.
    pub(super) fn copy_backdrop(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        parent: Option<usize>,
        area: crate::PhysicalRect,
    ) {
        let Some(ReadingBlend { backdrop, .. }) = self.reading_blend.as_ref() else {
            return;
        };
        let source = match parent {
            Some(layer) => &self.group_layers[layer].texture,
            None => &self.color.as_ref().expect("retained dest color").texture,
        };
        let x = area.x.min(self.width);
        let y = area.y.min(self.height);
        let width = area.width.min(self.width - x);
        let height = area.height.min(self.height - y);
        if width == 0 || height == 0 {
            return;
        }
        let origin = wgpu::Origin3d { x, y, z: 0 };
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                origin,
                ..source.as_image_copy()
            },
            wgpu::TexelCopyTextureInfo {
                origin,
                ..backdrop.as_image_copy()
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }

    fn resize_group_uniforms(
        &mut self,
        device: &wgpu::Device,
        slots: u64,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let slots = slots.max(1);
        let size = GROUP_UNIFORM_STRIDE * slots;
        let usage = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        if let Some(work) = gpu_work {
            work.replace_buffer(
                device,
                &mut self.group_uniforms,
                size,
                usage,
                "nana-ui.scene.group.uniforms",
            );
        } else {
            self.group_uniforms =
                ManagedBuffer::new(device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("nana-ui.scene.group.uniforms"),
                    size,
                    usage,
                    mapped_at_creation: false,
                }));
        }
        self.group_uniform_slots = slots;
        self.group_uniform_bytes.clear();
        // Only the bind groups reference `group_uniforms`. Recreating the layer
        // textures here would throw away full dest-sized attachments that the
        // resize does not touch.
        let rebound = self
            .group_layers
            .iter()
            .map(|layer| {
                group_layer_bind_group(
                    device,
                    &self.group_bind_layout,
                    &self.group_sampler,
                    &self.group_uniforms,
                    &layer.view,
                )
            })
            .collect::<Vec<_>>();
        for (layer, bind_group) in self.group_layers.iter_mut().zip(rebound) {
            layer.bind_group = bind_group;
            layer.blend_bind_group = None;
        }
    }

    fn push_group_layer(&mut self, device: &wgpu::Device) {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("nana-ui.scene.group.color"),
            size: wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = group_layer_bind_group(
            device,
            &self.group_bind_layout,
            &self.group_sampler,
            &self.group_uniforms,
            &view,
        );
        self.group_layers.push(GroupLayer {
            texture,
            view,
            bind_group,
            blend_bind_group: None,
        });
    }

    pub(super) fn begin_group_pass<'a>(
        &'a self,
        encoder: &'a mut wgpu::CommandEncoder,
        layer: usize,
        load: wgpu::LoadOp<wgpu::Color>,
        counts: &mut DestPassCounts,
    ) -> wgpu::RenderPass<'a> {
        counts.group = counts.group.saturating_add(1);
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("nana-ui.scene.group"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.group_layers[layer].view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        })
    }

    pub(super) fn composite_group(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        layer: usize,
        slot: u32,
        motion: Option<&wgpu::BindGroup>,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let max_slot = self.group_uniform_slots.saturating_sub(1) as u32;
        let slot = slot.min(max_slot);
        let offset = (slot as u64 * GROUP_UNIFORM_STRIDE) as u32;
        let blend = self.slot_blend.get(slot as usize).copied().unwrap_or(0);
        let group = &self.group_layers[layer];
        match (
            blend,
            group
                .blend_bind_group
                .as_ref()
                .zip(self.reading_blend.as_ref()),
        ) {
            (1, _) => {
                pass.set_pipeline(&self.group_pipeline_multiply);
                pass.set_bind_group(0, &group.bind_group, &[offset]);
            }
            (2, _) => {
                pass.set_pipeline(&self.group_pipeline_screen);
                pass.set_bind_group(0, &group.bind_group, &[offset]);
            }
            (blend, Some((blend_bind_group, reading))) if blend >= FIRST_READING_BLEND => {
                pass.set_pipeline(&reading.pipeline);
                pass.set_bind_group(0, blend_bind_group, &[offset]);
            }
            _ => {
                pass.set_pipeline(&self.group_pipeline);
                pass.set_bind_group(0, &group.bind_group, &[offset]);
            }
        }
        pass.set_bind_group(1, motion.unwrap_or(&self.dummy_motion), &[]);
        pass.draw(0..3, 0..1);
        if let Some(work) = gpu_work {
            work.record_draw_batch();
            work.record_draw_call();
        }
    }

    pub(super) fn begin_color_pass_on_view<'a>(
        encoder: &'a mut wgpu::CommandEncoder,
        view: &'a wgpu::TextureView,
        load: wgpu::LoadOp<wgpu::Color>,
        counts: &mut DestPassCounts,
    ) -> wgpu::RenderPass<'a> {
        counts.color = counts.color.saturating_add(1);
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("nana-ui.scene.dest.color"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        })
    }

    pub(super) fn begin_msaa_pass<'a>(
        &'a self,
        encoder: &'a mut wgpu::CommandEncoder,
        clear: wgpu::Color,
        counts: &mut DestPassCounts,
    ) -> wgpu::RenderPass<'a> {
        self.begin_msaa_pass_with_resolve(encoder, self.color_view(), clear, counts)
    }

    pub(super) fn begin_msaa_pass_with_resolve<'a>(
        &'a self,
        encoder: &'a mut wgpu::CommandEncoder,
        resolve_target: &'a wgpu::TextureView,
        clear: wgpu::Color,
        counts: &mut DestPassCounts,
    ) -> wgpu::RenderPass<'a> {
        counts.msaa = counts.msaa.saturating_add(1);
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("nana-ui.scene.dest.msaa"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: self.msaa.as_ref().expect("UI-only dest allocates 4x MSAA"),
                depth_slice: None,
                resolve_target: Some(resolve_target),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn blit(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        dest_x: f32,
        dest_y: f32,
        window: [u32; 2],
        clear_window: Option<wgpu::Color>,
        scissor: Option<PhysicalRect>,
        encoding: AlphaEncoding,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
        counts: &mut DestPassCounts,
    ) {
        let x = dest_x.max(0.0);
        let y = dest_y.max(0.0);
        let max_w = window[0] as f32 - x;
        let max_h = window[1] as f32 - y;
        if max_w < 1.0 || max_h < 1.0 {
            if let Some(clear) = clear_window.filter(|_| scissor.is_none()) {
                counts.blit = counts.blit.saturating_add(1);
                let _ = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("nana-ui.scene.dest.blit"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(clear),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
            return;
        }
        let vp_w = (self.width as f32).min(max_w);
        let vp_h = (self.height as f32).min(max_h);
        let clipped_scissor = scissor.map(|rect| {
            let vp_rect = PhysicalRect {
                x: x.floor() as u32,
                y: y.floor() as u32,
                width: vp_w.floor() as u32,
                height: vp_h.floor() as u32,
            };
            crate::gpu_view::intersect_physical(rect, vp_rect)
        });
        if clipped_scissor.is_some_and(|rect| rect.width == 0 || rect.height == 0) {
            return;
        }
        counts.blit = counts.blit.saturating_add(1);
        let use_replace_pipeline = clear_window.is_some() || clipped_scissor.is_some();
        let load = if clipped_scissor.is_some() {
            wgpu::LoadOp::Load
        } else {
            clear_window.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear)
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("nana-ui.scene.dest.blit"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_viewport(x, y, vp_w, vp_h, 0.0, 1.0);
        if let Some(rect) = clipped_scissor {
            pass.set_scissor_rect(rect.x, rect.y, rect.width, rect.height);
        }
        let pipeline = match (encoding, use_replace_pipeline) {
            (AlphaEncoding::Gamma, true) => self.blit_clear_gamma_pipeline.as_ref(),
            (AlphaEncoding::Linear, true) => self.blit_clear_presentation_pipeline.as_ref(),
            (AlphaEncoding::Gamma, false) => self.blit_gamma_pipeline.as_ref(),
            (AlphaEncoding::Linear, false) => self.blit_presentation_pipeline.as_ref(),
        };
        let fallback = if use_replace_pipeline {
            &self.blit_clear_pipeline
        } else {
            &self.blit_pipeline
        };
        pass.set_pipeline(pipeline.unwrap_or(fallback));
        pass.set_bind_group(
            0,
            &self
                .color
                .as_ref()
                .expect("retained dest color")
                .blit_bind_group,
            &[],
        );
        pass.draw(0..3, 0..1);
        drop(pass);
        if let Some(work) = gpu_work {
            work.record_draw_batch();
            work.record_draw_call();
        }
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    use nana_gpu::{__framework, GpuTextureFormat};

    #[test]
    fn dest_reuses_color_and_bindings_when_composition_mode_changes() {
        let gpu = crate::test_gpu::context();
        let device = __framework::device(&gpu);
        let profile = ScenePresentationProfile::sdr(GpuTextureFormat::BGRA8_UNORM_SRGB);
        let format = __framework::format_to_wgpu(profile.working_format());
        let output = wgpu::TextureFormat::Bgra8UnormSrgb;
        let mut current = None;
        let ensure = |current: &mut Option<DestTarget>, width, msaa| {
            DestTarget::ensure(
                current,
                None,
                device,
                format,
                output,
                profile,
                width,
                48,
                msaa,
                true,
                gpu.policy(),
            );
        };
        ensure(&mut current, 64, false);
        let target = current.as_ref().unwrap();
        let attachment = target.color.as_ref().unwrap();
        let color = attachment.texture.clone();
        let binding = attachment.blit_bind_group.clone();
        let pipeline = target.blit_pipeline.clone();
        let group = target.group_pipeline.clone();
        for msaa in [true, false, true, false] {
            ensure(&mut current, 64, msaa);
            let target = current.as_ref().unwrap();
            let attachment = target.color.as_ref().unwrap();
            assert_eq!(
                attachment.texture, color,
                "mode change must preserve the color attachment"
            );
            assert_eq!(attachment.blit_bind_group, binding);
            assert_eq!(target.blit_pipeline, pipeline);
            assert_eq!(target.msaa.is_some(), msaa);
            assert_eq!(target.msaa_allocated, msaa);
        }
        ensure(&mut current, 96, false);
        let resized = current.as_ref().unwrap();
        assert_ne!(
            resized.color.as_ref().unwrap().texture,
            color,
            "size change needs a new color attachment"
        );
        assert_eq!(
            resized.blit_pipeline, pipeline,
            "resize reuses device pipelines"
        );
        assert_eq!(resized.group_pipeline, group);
        assert_eq!(resized.width, 96);
    }

    #[test]
    fn dest_skips_and_reclaims_color_attachment_when_direct() {
        let gpu = crate::test_gpu::context();
        let device = __framework::device(&gpu);
        let profile = ScenePresentationProfile::sdr(GpuTextureFormat::BGRA8_UNORM_SRGB);
        let format = __framework::format_to_wgpu(profile.working_format());
        let output = wgpu::TextureFormat::Bgra8UnormSrgb;
        let mut current = None;

        DestTarget::ensure(
            &mut current,
            None,
            device,
            format,
            output,
            profile,
            64,
            48,
            true,
            false,
            gpu.policy(),
        );
        let direct = current.as_ref().unwrap();
        assert!(!direct.has_color());
        assert!(direct.msaa_allocated);

        DestTarget::ensure(
            &mut current,
            None,
            device,
            format,
            output,
            profile,
            64,
            48,
            true,
            true,
            gpu.policy(),
        );
        assert!(current.as_ref().unwrap().has_color());

        for _ in 0..SHRINK_IDLE_FRAMES {
            DestTarget::ensure(
                &mut current,
                None,
                device,
                format,
                output,
                profile,
                64,
                48,
                false,
                false,
                gpu.policy(),
            );
        }
        let trimmed = current.as_ref().unwrap();
        assert!(!trimmed.has_color());
        assert!(!trimmed.msaa_allocated);
        assert!(trimmed.is_idle_empty());
    }
}
