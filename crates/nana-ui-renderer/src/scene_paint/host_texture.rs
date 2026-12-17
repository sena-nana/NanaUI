//! GPU pipeline, bind-group ring, and scene-level preparation/encoding for
//! `HostTexture` layers.

use std::{collections::HashMap, sync::Arc};

use nana_gpu::{
    __framework, GpuContext, LogicalBinding, LogicalBindingType, ResourceTable, ShaderStage,
};

use super::clip::{self, LogicalRect as PaintLogicalRect, physical_scissor};
use super::pack_paint_color;
use super::url_texture_cache::UrlTextureCache;
use super::util::ShadowUniform;
use crate::geometry::{LogicalRect, PhysicalRect};
#[cfg(test)]
use crate::gpu_texture::HostTexture;
use crate::gpu_texture::{HostTextureLifetime, HostTextureSnapshot};
use crate::gpu_view::{EMPTY_RECT, full_rect, is_empty_rect};
use crate::gpu_view::{RenderSlot, contains_physical, intersect_physical, slot_for_bounds};
use crate::{HostTextureAlphaMode, HostTextureBinding};

const HOST_TEXTURE_FRAGMENT: &[ShaderStage] = &[ShaderStage::Fragment];
const HOST_TEXTURE_VERTEX_FRAGMENT: &[ShaderStage] = &[ShaderStage::Vertex, ShaderStage::Fragment];
const BIND_GROUP_RING_CAPACITY: usize = 4;
const LAYER_UNIFORM_SIZE: usize = std::mem::size_of::<LayerUniform>();

/// The host texture bind group: source, sampler, layer uniform and mask.
fn host_texture_table() -> ResourceTable {
    ResourceTable::new(
        [
            LogicalBinding::new(0, LogicalBindingType::SampledTexture, HOST_TEXTURE_FRAGMENT),
            LogicalBinding::new(1, LogicalBindingType::Sampler, HOST_TEXTURE_FRAGMENT),
            LogicalBinding::new(
                2,
                LogicalBindingType::UniformBuffer,
                HOST_TEXTURE_VERTEX_FRAGMENT,
            )
            .min_size(LAYER_UNIFORM_SIZE as u64),
            LogicalBinding::new(3, LogicalBindingType::SampledTexture, HOST_TEXTURE_FRAGMENT),
        ]
        .to_vec(),
    )
    .expect("host texture binding layout is valid")
}

/// What the precompiled host texture stages must have been compiled from:
/// the program and the layout key a painter's pipelines have.
#[cfg(test)]
pub(crate) fn precompiled_inputs() -> (String, u64) {
    (
        super::wgsl::joined(&[
            super::wgsl::COLOR,
            super::wgsl::QUAD_PAINT_DATA,
            super::wgsl::MOTION,
            super::wgsl::HOST_TEXTURE,
        ]),
        host_texture_table().layout_key() ^ super::motion::motion_layout_key().rotate_left(19),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HostTextureDrawMode {
    Full,
    SimpleBlend,
    SimpleReplace,
}

#[doc(hidden)]
pub struct GpuTexturePipeline {
    pipeline: wgpu::RenderPipeline,
    simple_blend_pipeline: wgpu::RenderPipeline,
    simple_replace_pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Trilinear, for nodes that ask for `ImageSampling::Mipmap`.
    mip_sampler: wgpu::Sampler,
    nearest_sampler: wgpu::Sampler,
    mask_fallback: wgpu::TextureView,
    /// The scene's corner curve exponent, set each frame before prepare.
    corner_exponent: f32,
}

impl GpuTexturePipeline {
    /// Pin the exact revisions cached in the bind groups until this frame
    /// completes. This also covers cached paints with no new preparation.
    pub(super) fn keep_alive_until_complete(
        target: &GpuTextureTarget,
        frame: &mut nana_gpu::FrameContext,
    ) {
        for prepared in target.textures.values() {
            if let Some(lifetime) = &prepared.lifetime {
                frame.keep_alive_until_complete(Arc::clone(lifetime));
            }
        }
    }

    /// Drop target-local host texture bindings after a URL mask becomes ready.
    /// The next preparation recreates the bind group with the uploaded mask.
    pub(super) fn invalidate_target_image_bindings(target: &mut GpuTextureTarget) {
        target.textures.clear();
    }

    /// The bind groups `target` holds for the textures it prepared.
    #[cfg(test)]
    pub(super) fn target_image_bindings(target: &GpuTextureTarget) -> Vec<wgpu::BindGroup> {
        target
            .textures
            .values()
            .map(|prepared| prepared.bind_group.clone())
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Self {
        Self::try_new_with_policy(device, queue, format, None, None)
            .expect("host texture test pipeline")
    }

    pub(super) fn try_new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        policy: &nana_gpu::GpuDeviceState,
        gpu: &nana_gpu::GpuContext,
    ) -> Result<Self, super::validate::ScenePaintError> {
        Self::try_new_with_policy(device, queue, format, Some(policy), Some(gpu))
    }

    pub(super) fn set_corner_exponent(&mut self, exponent: f32) {
        self.corner_exponent = if exponent.is_finite() {
            exponent.max(2.0)
        } else {
            2.0
        };
    }

    pub(crate) fn try_new_with_policy(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        policy: Option<&nana_gpu::GpuDeviceState>,
        gpu: Option<&GpuContext>,
    ) -> Result<Self, super::ScenePaintError> {
        let shader = super::wgsl::program_joined!(
            "nana-ui host texture shader",
            [
                super::wgsl::COLOR,
                super::wgsl::QUAD_PAINT_DATA,
                super::wgsl::MOTION,
                super::wgsl::HOST_TEXTURE,
            ]
        );
        let logical_layout = gpu.map(|gpu| {
            gpu.create_resource_layout(&host_texture_table())
                .expect("host texture logical layout matches this device")
        });
        let bind_group_layout = logical_layout
            .as_ref()
            .map(|layout| __framework::resource_layout(layout).clone())
            .unwrap_or_else(|| {
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("nana-ui host texture bind group layout"),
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
                                has_dynamic_offset: false,
                                min_binding_size: None,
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
                })
            });
        let motion_layout = super::motion::motion_bind_layout_for_policy(device, policy);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nana-ui host texture pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout), Some(&motion_layout)],
            immediate_size: 0,
        });
        let layout_key = logical_layout
            .as_ref()
            .map(|layout| layout.key())
            .unwrap_or(7)
            ^ super::motion::motion_layout_key().rotate_left(19);
        #[cfg(target_os = "windows")]
        let shader = super::precompiled_host_texture(shader, device, layout_key);
        let build_pipeline = |label: &'static str,
                              vs_entry: &'static str,
                              fs_entry: &'static str,
                              blend: wgpu::BlendState,
                              material: u64,
                              blend_key: u64| {
            shader.try_cached_pipeline(
                policy,
                |policy| nana_gpu::PipelineKey {
                    generation: policy.generation(),
                    target_format: nana_gpu::__framework::format_from_wgpu(format),
                    sample_count: 1,
                    shader: 0x686f_7374_7465_7874,
                    layout: layout_key,
                    material,
                    primitive: 0,
                    blend: blend_key,
                    depth: 0,
                    vertex_layout: 0,
                },
                device,
                vs_entry,
                fs_entry,
                &[],
                |vs_module, vs_ep, fs_module, fs_ep, _| {
                    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some(label),
                        layout: Some(&pipeline_layout),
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
                },
            )
        };
        let pipeline = build_pipeline(
            "nana-ui host texture pipeline",
            "vertex_main",
            "fragment_main",
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            0,
            2,
        )?;
        let simple_blend_pipeline = build_pipeline(
            "nana-ui host texture simple blend pipeline",
            "vertex_main_simple",
            "fragment_simple_blend",
            wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            1,
            2,
        )?;
        let simple_replace_pipeline = build_pipeline(
            "nana-ui host texture simple replace pipeline",
            "vertex_main_simple",
            "fragment_simple_replace",
            wgpu::BlendState::REPLACE,
            2,
            0,
        )?;
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nana-ui host texture sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let mip_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nana-ui host texture mip sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let nearest_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nana-ui host texture nearest sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..wgpu::SamplerDescriptor::default()
        });

        let mask_fallback = white_mask_fallback(device, queue);

        Ok(Self {
            pipeline,
            simple_blend_pipeline,
            simple_replace_pipeline,
            bind_group_layout,
            sampler,
            mip_sampler,
            nearest_sampler,
            mask_fallback,
            corner_exponent: 2.0,
        })
    }

    /// 1-frame bounded retention policy: [`PreparedTexture`] entries hold
    /// [`HostTextureLifetime`] producer leases, so unreferenced entries are
    /// dropped after one non-reused frame rather than waiting for 120 idle
    /// frames via [`super::util::IdleDecay`], which would pin host video or
    /// surface frames for seconds after leaving the scene.
    pub(super) fn trim(target: &mut GpuTextureTarget) {
        trim_unused(&mut target.textures, |texture| &mut texture.used);
    }

    fn sampler_for(&self, sampling: nana_ui_core::ImageSampling) -> &wgpu::Sampler {
        match sampling {
            nana_ui_core::ImageSampling::Resample => &self.sampler,
            nana_ui_core::ImageSampling::Mipmap => &self.mip_sampler,
            nana_ui_core::ImageSampling::Nearest => &self.nearest_sampler,
        }
    }
}

#[derive(Default)]
pub(super) struct GpuTextureTarget {
    textures: HashMap<TextureKey, PreparedTexture>,
}

#[cfg(test)]
#[allow(dead_code)]
#[derive(Debug, Clone)]
struct HostTextureLayer {
    texture: HostTexture,
    opacity: f32,
    corner_radii: [f32; 4],
    clip: Option<LogicalRect>,
    fragment_clip_rect: [f32; 4],
    fragment_clip_inv_abcd: [f32; 4],
    fragment_clip_inv_ef: [f32; 2],
    fragment_clip_corner_radius: f32,
    alpha_mode: Option<HostTextureAlphaMode>,
    mask: Option<nana_ui_core::MaskImage>,
    checkerboard: bool,
    zoom: f32,
    sampling: nana_ui_core::ImageSampling,
    corner_exponent: f32,
    motion_ids: [u32; 2],
    clip_motion_id: u32,
    motion_origin: [f32; 2],
}

#[cfg(test)]
impl HostTextureLayer {
    const PASS_CLIP_RECT: [f32; 4] = [-1.0e7, -1.0e7, 2.0e7, 2.0e7];
    const PASS_CLIP_INV_ABCD: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
    const PASS_CLIP_INV_EF: [f32; 2] = [0.0, 0.0];

    fn from_binding(binding: HostTextureBinding) -> Self {
        Self {
            texture: binding.texture,
            opacity: 1.0,
            corner_radii: [0.0; 4],
            clip: None,
            fragment_clip_rect: Self::PASS_CLIP_RECT,
            fragment_clip_inv_abcd: Self::PASS_CLIP_INV_ABCD,
            fragment_clip_inv_ef: Self::PASS_CLIP_INV_EF,
            fragment_clip_corner_radius: 0.0,
            alpha_mode: Some(binding.alpha_mode),
            checkerboard: false,
            zoom: 1.0,
            mask: None,
            sampling: nana_ui_core::ImageSampling::Resample,
            corner_exponent: 2.0,
            motion_ids: [0, 0],
            clip_motion_id: 0,
            motion_origin: [0.0, 0.0],
        }
    }

    fn with_corner_radius(self, radius: f32) -> Self {
        Self {
            corner_radii: [radius.max(0.0); 4],
            ..self
        }
    }

    fn with_clip(mut self, clip: LogicalRect) -> Self {
        self.clip = Some(clip);
        self
    }

    fn with_mask(mut self, mask: Option<nana_ui_core::MaskImage>) -> Self {
        self.mask = mask;
        self
    }

    const fn with_checkerboard(mut self, checkerboard: bool) -> Self {
        self.checkerboard = checkerboard;
        self
    }

    const fn with_zoom(mut self, zoom: f32) -> Self {
        self.zoom = zoom;
        self
    }
}

#[derive(Clone)]
pub(super) struct PreparedHostTexture {
    key: TextureKey,
    pub(super) slot_name: nana_ui_runtime::TextureSlotName,
    pub(super) src_size: [u32; 2],
    /// Dest AABB in physical target pixels when axis-aligned (`affine[1] == 0`,
    /// `affine[2] == 0`, `persp == [0, 0]`), used to project slot damage rects.
    pub(super) aligned_dest_px: Option<[f32; 4]>,
    pub(super) clip: PhysicalRect,
    /// Conservative interior inside an axis-aligned `fragment_clip` where
    /// coverage is uniformly `1.0`, allowing `SimpleReplace` clear elision.
    fragment_clip_interior: Option<PhysicalRect>,
    /// 这一帧这张宿主纹理实际覆盖的设备像素范围(变换后 AABB × 缩放)。
    /// 消费方据此知道该按多少像素准备内容,不必从布局盒自己反推。
    pub(super) painted: [u32; 2],
    simple: bool,
    opaque_full_alpha: bool,
    clear_premul: [f32; 4],
}

impl PreparedHostTexture {
    /// True when this axis-aligned layer covers `region` cleanly and can
    /// replace an initial `LoadOp::Clear(load_color)` with `BlendState::REPLACE`
    /// inside `region` without reading back prior pixels.
    pub(super) fn can_replace_clear_in(
        &self,
        region: PhysicalRect,
        load_color: wgpu::Color,
    ) -> bool {
        let region_simple = self.simple
            || self
                .fragment_clip_interior
                .is_some_and(|safe| contains_physical(safe, region));
        if !region_simple || !contains_physical(self.clip, region) {
            return false;
        }
        if self.opaque_full_alpha {
            return true;
        }
        const EPS: f32 = 1.0e-5;
        (self.clear_premul[0] - load_color.r as f32).abs() <= EPS
            && (self.clear_premul[1] - load_color.g as f32).abs() <= EPS
            && (self.clear_premul[2] - load_color.b as f32).abs() <= EPS
            && (self.clear_premul[3] - load_color.a as f32).abs() <= EPS
    }

    /// True when this full-viewport axis-aligned layer can replace the pass's
    /// initial `LoadOp::Clear(load_color)` with `LoadOp::DontCare` + `BlendState::REPLACE`.
    pub(super) fn can_replace_clear(
        &self,
        dest_physical: [u32; 2],
        load_color: wgpu::Color,
    ) -> bool {
        self.clip == full_rect(dest_physical) && self.can_replace_clear_in(self.clip, load_color)
    }

    /// Maps a source texel damage rectangle to clamped physical target pixels,
    /// or returns `None` if the mapping is non-axis-aligned.
    pub(super) fn map_source_damage(&self, damage: PhysicalRect) -> Option<PhysicalRect> {
        if is_empty_rect(damage) {
            return Some(EMPTY_RECT);
        }
        let [dx, dy, dw, dh] = self.aligned_dest_px?;
        let src_w = self.src_size[0].max(1) as f32;
        let src_h = self.src_size[1].max(1) as f32;
        let sx0 = (damage.x as f32 / src_w) * dw + dx;
        let sy0 = (damage.y as f32 / src_h) * dh + dy;
        let sx1 = ((damage.x.saturating_add(damage.width)) as f32 / src_w) * dw + dx;
        let sy1 = ((damage.y.saturating_add(damage.height)) as f32 / src_h) * dh + dy;
        // 1px safety pad covers bilinear sampling fringes when scaled.
        let pad = if self.painted == self.src_size && self.simple {
            0.0
        } else {
            1.0
        };
        let x0 = (sx0 - pad).floor().max(0.0) as u32;
        let y0 = (sy0 - pad).floor().max(0.0) as u32;
        let x1 = (sx1 + pad).ceil().max(0.0) as u32;
        let y1 = (sy1 + pad).ceil().max(0.0) as u32;
        Some(intersect_physical(
            PhysicalRect {
                x: x0,
                y: y0,
                width: x1.saturating_sub(x0),
                height: y1.saturating_sub(y0),
            },
            self.clip,
        ))
    }
}

struct LayerUniformSpec<'a> {
    bounds: LogicalRect,
    affine: [f32; 6],
    persp: [f32; 2],
    scale_factor: f32,
    dest_size: [u32; 2],
    opacity: f32,
    corner_exponent: f32,
    alpha_mode: HostTextureAlphaMode,
    rounded_clip: Option<LogicalRect>,
    corner_radii: [f32; 4],
    fragment_clip_rect: [f32; 4],
    fragment_clip_inv_abcd: [f32; 4],
    fragment_clip_inv_ef: [f32; 2],
    fragment_clip_corner_radius: f32,
    mask: Option<&'a nana_ui_core::MaskImage>,
    url_mask_loaded: bool,
    checkerboard: bool,
    zoom: f32,
    clear_premul: [f32; 4],
    motion_ids: [u32; 2],
    clip_motion_id: u32,
    motion_origin: [f32; 2],
}

fn pack_layer_uniform(spec: LayerUniformSpec<'_>) -> LayerUniform {
    let scale = if spec.scale_factor.is_finite() && spec.scale_factor > 0.0 {
        spec.scale_factor
    } else {
        1.0
    };
    let clip = spec.rounded_clip.unwrap_or(spec.bounds);
    let mask = pack_layer_mask(spec.mask, spec.url_mask_loaded, spec.bounds);
    LayerUniform {
        params: [
            spec.opacity,
            spec.corner_exponent,
            spec.bounds.width.max(0.0),
            spec.bounds.height.max(0.0),
        ],
        source: [
            if spec.alpha_mode == HostTextureAlphaMode::Opaque {
                1.0
            } else {
                0.0
            },
            scale,
            spec.dest_size[0].max(1) as f32,
            spec.dest_size[1].max(1) as f32,
        ],
        affine: [
            spec.affine[0],
            spec.affine[1],
            spec.affine[2],
            spec.affine[3],
        ],
        origin: [spec.affine[4], spec.affine[5], spec.bounds.x, spec.bounds.y],
        persp: [spec.persp[0], spec.persp[1], 0.0, 0.0],
        clip: [clip.x, clip.y, clip.width.max(0.0), clip.height.max(0.0)],
        clip_rect: spec.fragment_clip_rect,
        clip_inv_abcd: spec.fragment_clip_inv_abcd,
        clip_inv_ef: [
            spec.fragment_clip_inv_ef[0],
            spec.fragment_clip_inv_ef[1],
            spec.fragment_clip_corner_radius,
            0.0,
        ],
        mask_meta: mask.meta,
        mask_center: mask.center,
        mask_alpha: mask.alpha,
        mask_alpha2: mask.alpha2,
        mask_pos: mask.pos,
        mask_pos2: mask.pos2,
        editor: [
            if spec.checkerboard { 1.0 } else { 0.0 },
            spec.zoom,
            8.0,
            0.0,
        ],
        corners: spec.corner_radii,
        clear_premul: spec.clear_premul,
        motion_meta: [
            spec.motion_ids[0],
            spec.motion_ids[1],
            spec.clip_motion_id,
            0,
        ],
        motion_origin: [spec.motion_origin[0], spec.motion_origin[1], 0.0, 0.0],
    }
}

impl GpuTexturePipeline {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare(
        &self,
        target: &mut GpuTextureTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        url_cache: &mut UrlTextureCache,
        binding: HostTextureBinding,
        node: u64,
        slot: u64,
        bounds: PaintLogicalRect,
        affine: [f32; 6],
        persp: [f32; 2],
        motion_ids: (u32, u32),
        motion_origin: [f32; 2],
        clip: PhysicalRect,
        opacity: f32,
        corner_radii: [f32; 4],
        rounded_clip: PaintLogicalRect,
        fragment_clip: super::clip::FragmentClip,
        physical_size: [u32; 2],
        scale_factor: f32,
        mask: Option<nana_ui_core::MaskImage>,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
        checkerboard: bool,
        zoom: f32,
        sampling: nana_ui_core::ImageSampling,
        clear_premul: [f32; 4],
    ) -> PreparedHostTexture {
        let slot_name = binding.slot;
        let binding_size = [binding.width, binding.height];
        let opaque_full_alpha = motion_ids.1 == 0
            && binding.alpha_mode == HostTextureAlphaMode::Opaque
            && opacity >= 1.0 - 1.0e-6;
        let logical_bounds = LogicalRect::new(bounds.x, bounds.y, bounds.width, bounds.height);
        let presentation = PresentationIdentity::Scene { node, slot };
        // A HostTexture is already a texture on this painter's device (its
        // generation is validated); there is nothing to realize.
        let texture = binding.texture.snapshot();
        let key = TextureKey::new(presentation, texture.id);
        let (render_slot, viewport_rect) =
            slot_for_bounds(texture.id, logical_bounds, scale_factor);
        let clean_opacity = finite_opacity(opacity);
        let clean_radii = corner_radii.map(|radius| {
            if radius.is_finite() {
                radius.max(0.0)
            } else {
                0.0
            }
        });
        let clean_frag_radius = if fragment_clip.corner_radius.is_finite() {
            fragment_clip.corner_radius.max(0.0)
        } else {
            0.0
        };
        let logical_rounded_clip = LogicalRect::new(
            rounded_clip.x,
            rounded_clip.y,
            rounded_clip.width,
            rounded_clip.height,
        );
        // `layer.clip` is pre-affine (same space as dest / the sibling Quad).
        // The pass scissor is paint-space; scrolling would otherwise place
        // this rect below the target and the draw would scissor to nothing.
        // Skip the rest-space scissor when GPU transform motion moves the layer.
        let layer_clip = (motion_ids.0 == 0).then(|| {
            clip_pixels(
                texture.id,
                logical_rounded_clip,
                affine,
                persp,
                scale_factor,
            )
        });
        let mask_url = match mask.as_ref() {
            Some(nana_ui_core::MaskImage::Url(url))
                if url_cache
                    .load_with_work(device, queue, url, gpu_work)
                    .is_some() =>
            {
                Some(url.clone())
            }
            _ => None,
        };
        let mask_changed = target
            .textures
            .get(&key)
            .is_none_or(|prepared| prepared.mask_url != mask_url || prepared.sampling != sampling);
        let needs_rebind = texture_needs_rebind(
            target.textures.get(&key).map(PreparedTexture::fingerprint),
            &texture,
        ) || mask_changed;

        let layer_uniform_value = pack_layer_uniform(LayerUniformSpec {
            bounds: logical_bounds,
            affine,
            persp,
            scale_factor,
            dest_size: physical_size,
            opacity: clean_opacity,
            corner_exponent: self.corner_exponent,
            alpha_mode: binding.alpha_mode,
            rounded_clip: Some(logical_rounded_clip),
            corner_radii: clean_radii,
            fragment_clip_rect: fragment_clip.rect,
            fragment_clip_inv_abcd: fragment_clip.inv_abcd,
            fragment_clip_inv_ef: fragment_clip.inv_ef,
            fragment_clip_corner_radius: clean_frag_radius,
            mask: mask.as_ref(),
            url_mask_loaded: mask_url.is_some(),
            checkerboard,
            zoom,
            clear_premul,
            motion_ids: [motion_ids.0, motion_ids.1],
            clip_motion_id: fragment_clip.motion_id,
            motion_origin,
        });
        let uniform_bytes: &[u8; LAYER_UNIFORM_SIZE] = bytemuck::cast_ref(&layer_uniform_value);
        let mask_view = mask_url
            .as_deref()
            .and_then(|url| url_cache.get_retained(url))
            .and_then(Option::as_ref)
            .map(|cached| &cached.view)
            .unwrap_or(&self.mask_fallback);

        if needs_rebind {
            let sampler = self.sampler_for(sampling);
            let layout = &self.bind_group_layout;
            if let Some(prepared) = target.textures.get_mut(&key) {
                prepared
                    .layer_uniform
                    .write_if_changed(queue, gpu_work, uniform_bytes);
                if mask_changed {
                    prepared.bind_group_ring.clear();
                    prepared.mask_url = mask_url;
                    prepared.sampling = sampling;
                }
                prepared.bind_to_snapshot(device, layout, sampler, mask_view, &texture);
                prepared.slot = render_slot;
                prepared.viewport = viewport_rect;
                prepared.clip = layer_clip;
                prepared.used = true;
            } else {
                let mut layer_uniform = ShadowUniform::<LAYER_UNIFORM_SIZE>::new(
                    device,
                    "nana-ui host texture layer uniform",
                );
                layer_uniform.write_if_changed(queue, gpu_work, uniform_bytes);
                if let Some(work) = gpu_work {
                    work.record_realloc();
                }
                let bind_group = build_host_bind_group(
                    device,
                    layout,
                    sampler,
                    &layer_uniform,
                    &texture.view,
                    mask_view,
                );
                let bind_group_ring = vec![CachedBindGroup {
                    gpu_texture: texture.gpu_texture.clone(),
                    bind_group: bind_group.clone(),
                }];
                target.textures.insert(
                    key,
                    PreparedTexture {
                        instance_identity: texture.instance_identity,
                        generation: texture.generation,
                        bind_group,
                        bind_group_ring,
                        slot: render_slot,
                        viewport: viewport_rect,
                        clip: layer_clip,
                        layer_uniform,
                        mask_url,
                        sampling,
                        used: true,
                        lifetime: texture.lifetime,
                    },
                );
            }
        } else if let Some(prepared) = target.textures.get_mut(&key) {
            prepared
                .layer_uniform
                .write_if_changed(queue, gpu_work, uniform_bytes);
            prepared.slot = render_slot;
            prepared.viewport = viewport_rect;
            prepared.clip = layer_clip;
            prepared.used = true;
        }

        let world = if clip::is_translation_projective(affine, persp) {
            clip::translated_on_grid(bounds, affine, scale_factor)
        } else {
            clip::transformed_aabb_projective(bounds, affine, persp)
        };
        let painted = [
            physical_extent(world.width, scale_factor),
            physical_extent(world.height, scale_factor),
        ];
        let clip = if motion_ids.0 != 0 {
            clip
        } else {
            physical_scissor(world, scale_factor, physical_size)
                .map(|world| intersect_physical(world, clip))
                .unwrap_or(EMPTY_RECT)
        };
        let (simple, fragment_clip_interior) =
            if motion_ids == (0, 0) && fragment_clip.motion_id == 0 {
                classify_simple_host_texture(
                    bounds,
                    affine,
                    persp,
                    clip,
                    corner_radii,
                    rounded_clip,
                    &fragment_clip,
                    scale_factor,
                    mask.as_ref(),
                    checkerboard,
                    zoom,
                    sampling,
                    binding_size,
                    painted,
                )
            } else {
                (false, None)
            };
        let aligned_dest_px = (motion_ids.0 == 0
            && affine[1].abs() <= 1.0e-6
            && affine[2].abs() <= 1.0e-6
            && affine[0] > 0.0
            && affine[3] > 0.0
            && persp[0].abs() <= 1.0e-6
            && persp[1].abs() <= 1.0e-6
            && scale_factor.is_finite()
            && scale_factor > 0.0)
            .then(|| {
                [
                    (affine[0] * bounds.x + affine[4]) * scale_factor,
                    (affine[3] * bounds.y + affine[5]) * scale_factor,
                    affine[0] * bounds.width * scale_factor,
                    affine[3] * bounds.height * scale_factor,
                ]
            });
        PreparedHostTexture {
            key,
            slot_name,
            src_size: binding_size,
            aligned_dest_px,
            clip,
            fragment_clip_interior,
            painted,
            simple,
            opaque_full_alpha,
            clear_premul,
        }
    }

    pub(super) fn refresh_binding(
        &self,
        target: &mut GpuTextureTarget,
        prepared: &PreparedHostTexture,
        url_cache: &UrlTextureCache,
        device: &wgpu::Device,
        registry: Option<&crate::HostTextureRegistry>,
    ) {
        let Some(binding) = registry.and_then(|registry| registry.get(prepared.slot_name.as_ref()))
        else {
            return;
        };
        let Some(entry) = target.textures.get_mut(&prepared.key) else {
            return;
        };
        let snapshot = binding.texture.snapshot();
        entry.used = true;
        if entry.instance_identity == snapshot.instance_identity
            && entry.generation == snapshot.generation
        {
            entry.lifetime = snapshot.lifetime;
            return;
        }
        let mask_view = entry
            .mask_url
            .as_deref()
            .and_then(|url| url_cache.get(url))
            .and_then(Option::as_ref)
            .map(|cached| &cached.view)
            .unwrap_or(&self.mask_fallback);
        let sampler = self.sampler_for(entry.sampling);
        entry.bind_to_snapshot(
            device,
            &self.bind_group_layout,
            sampler,
            mask_view,
            &snapshot,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_clipped(
        &self,
        target: &GpuTextureTarget,
        prepared: &PreparedHostTexture,
        pass: &mut wgpu::RenderPass<'_>,
        dest_size: [u32; 2],
        scissor: Option<PhysicalRect>,
        replace: bool,
        motion: &wgpu::BindGroup,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let mode = if replace {
            HostTextureDrawMode::SimpleReplace
        } else if prepared.simple {
            HostTextureDrawMode::SimpleBlend
        } else {
            HostTextureDrawMode::Full
        };
        let clip_bounds = match scissor {
            Some(rect) => intersect_physical(prepared.clip, rect),
            None => prepared.clip,
        };
        let Some(texture) = target.textures.get(&prepared.key) else {
            return;
        };
        let layer_bounds = texture
            .clip
            .map_or(clip_bounds, |clip| intersect_physical(clip_bounds, clip));
        if is_empty_rect(layer_bounds) {
            return;
        }
        let render_pipeline = match mode {
            HostTextureDrawMode::Full => &self.pipeline,
            HostTextureDrawMode::SimpleBlend => &self.simple_blend_pipeline,
            HostTextureDrawMode::SimpleReplace => &self.simple_replace_pipeline,
        };
        let _ = texture.viewport;
        pass.set_viewport(
            0.0,
            0.0,
            dest_size[0].max(1) as f32,
            dest_size[1].max(1) as f32,
            0.0,
            1.0,
        );
        pass.set_scissor_rect(
            layer_bounds.x,
            layer_bounds.y,
            layer_bounds.width,
            layer_bounds.height,
        );
        pass.set_pipeline(render_pipeline);
        pass.set_bind_group(0, &texture.bind_group, &[]);
        pass.set_bind_group(1, motion, &[]);
        pass.draw(0..6, 0..1);
        if let Some(work) = gpu_work {
            work.record_draw_batch();
            work.record_draw_call();
        }
    }
}

struct CachedBindGroup {
    gpu_texture: nana_gpu::__framework::GpuTextureWeak,
    bind_group: wgpu::BindGroup,
}

fn build_host_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    layer_uniform: &ShadowUniform<LAYER_UNIFORM_SIZE>,
    texture_view: &wgpu::TextureView,
    mask_view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nana-ui host texture bind group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(texture_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: layer_uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(mask_view),
            },
        ],
    })
}

struct PreparedTexture {
    instance_identity: u64,
    generation: u64,
    bind_group: wgpu::BindGroup,
    bind_group_ring: Vec<CachedBindGroup>,
    slot: RenderSlot,
    viewport: [f32; 4],
    clip: Option<PhysicalRect>,
    layer_uniform: ShadowUniform<LAYER_UNIFORM_SIZE>,
    mask_url: Option<String>,
    sampling: nana_ui_core::ImageSampling,
    used: bool,
    lifetime: Option<HostTextureLifetime>,
}

impl PreparedTexture {
    const fn fingerprint(&self) -> TextureFingerprint {
        TextureFingerprint {
            instance_identity: self.instance_identity,
            generation: self.generation,
        }
    }

    fn bind_to_snapshot(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        mask_view: &wgpu::TextureView,
        snapshot: &HostTextureSnapshot,
    ) {
        self.bind_group_ring
            .retain(|entry| entry.gpu_texture.is_alive());
        let gpu_texture_id = snapshot.gpu_texture.identity();
        if let Some(pos) = self
            .bind_group_ring
            .iter()
            .position(|entry| entry.gpu_texture.identity() == gpu_texture_id)
        {
            let entry = self.bind_group_ring.remove(pos);
            self.bind_group = entry.bind_group.clone();
            self.bind_group_ring.push(entry);
        } else {
            let bind_group = build_host_bind_group(
                device,
                layout,
                sampler,
                &self.layer_uniform,
                &snapshot.view,
                mask_view,
            );
            if self.bind_group_ring.len() >= BIND_GROUP_RING_CAPACITY {
                self.bind_group_ring.remove(0);
            }
            self.bind_group = bind_group.clone();
            self.bind_group_ring.push(CachedBindGroup {
                gpu_texture: snapshot.gpu_texture.clone(),
                bind_group,
            });
        }
        self.instance_identity = snapshot.instance_identity;
        self.generation = snapshot.generation;
        self.lifetime = snapshot.lifetime.clone();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TextureFingerprint {
    instance_identity: u64,
    generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum PresentationIdentity {
    Scene { node: u64, slot: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct TextureKey {
    presentation: PresentationIdentity,
    texture_id: u64,
}

impl TextureKey {
    const fn new(presentation: PresentationIdentity, texture_id: u64) -> Self {
        Self {
            presentation,
            texture_id,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LayerUniform {
    params: [f32; 4],
    source: [f32; 4],
    affine: [f32; 4],
    origin: [f32; 4],
    persp: [f32; 4],
    clip: [f32; 4],
    clip_rect: [f32; 4],
    clip_inv_abcd: [f32; 4],
    clip_inv_ef: [f32; 4],
    mask_meta: [f32; 4],
    mask_center: [f32; 4],
    mask_alpha: [f32; 4],
    mask_alpha2: [f32; 4],
    mask_pos: [f32; 4],
    mask_pos2: [f32; 4],
    editor: [f32; 4],
    corners: [f32; 4],
    clear_premul: [f32; 4],
    motion_meta: [u32; 4],
    motion_origin: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<LayerUniform>() == 320);

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn make_layer_uniform(
    layer: &HostTextureLayer,
    bounds: LogicalRect,
    affine: [f32; 6],
    persp: [f32; 2],
    scale_factor: f32,
    dest_size: [u32; 2],
    url_mask_loaded: bool,
    clear_premul: [f32; 4],
) -> LayerUniform {
    pack_layer_uniform(LayerUniformSpec {
        bounds,
        affine,
        persp,
        scale_factor,
        dest_size,
        opacity: layer.opacity,
        corner_exponent: layer.corner_exponent,
        alpha_mode: layer
            .alpha_mode
            .unwrap_or(HostTextureAlphaMode::Premultiplied),
        rounded_clip: layer.clip,
        corner_radii: layer.corner_radii,
        fragment_clip_rect: layer.fragment_clip_rect,
        fragment_clip_inv_abcd: layer.fragment_clip_inv_abcd,
        fragment_clip_inv_ef: layer.fragment_clip_inv_ef,
        fragment_clip_corner_radius: layer.fragment_clip_corner_radius,
        mask: layer.mask.as_ref(),
        url_mask_loaded,
        checkerboard: layer.checkerboard,
        zoom: layer.zoom,
        clear_premul,
        motion_ids: layer.motion_ids,
        clip_motion_id: layer.clip_motion_id,
        motion_origin: layer.motion_origin,
    })
}

struct PackedLayerMask {
    meta: [f32; 4],
    center: [f32; 4],
    alpha: [f32; 4],
    alpha2: [f32; 4],
    pos: [f32; 4],
    pos2: [f32; 4],
}

fn pack_layer_mask(
    mask: Option<&nana_ui_core::MaskImage>,
    url_loaded: bool,
    bounds: LogicalRect,
) -> PackedLayerMask {
    let mut packed = PackedLayerMask {
        meta: [0.0; 4],
        center: [0.0; 4],
        alpha: [0.0; 4],
        alpha2: [0.0; 4],
        pos: [0.0; 4],
        pos2: [0.0; 4],
    };
    let Some(mask) = mask else {
        return packed;
    };
    let (kind, angle, center, circle, stops) = match mask {
        nana_ui_core::MaskImage::Gradient(nana_ui_core::CssGradient::Linear(linear)) => (
            1.0,
            linear.angle_deg,
            [0.5, 0.5],
            0.0,
            linear.stops.as_slice(),
        ),
        nana_ui_core::MaskImage::Gradient(nana_ui_core::CssGradient::Radial(radial)) => {
            let Some(center) = radial.resolved_center(bounds.width, bounds.height) else {
                return packed;
            };
            (
                2.0,
                0.0,
                center,
                if radial.circle { 0.0 } else { 1.0 },
                radial.stops.as_slice(),
            )
        }
        nana_ui_core::MaskImage::Url(_) if url_loaded => {
            packed.meta = [3.0, 0.0, 0.0, 0.0];
            return packed;
        }
        nana_ui_core::MaskImage::Url(_) => return packed,
    };
    let count = stops.len().min(8);
    packed.meta = [kind, count as f32, angle, circle];
    packed.center = [center[0], center[1], 0.0, 0.0];
    for (index, stop) in stops.iter().take(8).enumerate() {
        let alpha = pack_paint_color(stop.color)[3];
        if index < 4 {
            packed.alpha[index] = alpha;
            packed.pos[index] = stop.position;
        } else {
            packed.alpha2[index - 4] = alpha;
            packed.pos2[index - 4] = stop.position;
        }
    }
    packed
}

fn white_mask_fallback(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("nana-ui host texture mask fallback"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &[255, 255, 255, 255],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    texture.create_view(&Default::default())
}

fn texture_needs_rebind(
    prepared: Option<TextureFingerprint>,
    texture: &HostTextureSnapshot,
) -> bool {
    prepared.is_none_or(|prepared| {
        prepared.instance_identity != texture.instance_identity
            || prepared.generation != texture.generation
    })
}

fn trim_unused<K: Eq + std::hash::Hash, V>(
    entries: &mut HashMap<K, V>,
    mut used: impl FnMut(&mut V) -> &mut bool,
) {
    entries.retain(|_, entry| {
        let used = used(entry);
        let retain = *used;
        *used = false;
        retain
    });
}

fn finite_opacity(opacity: f32) -> f32 {
    if opacity.is_finite() {
        opacity.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// The device pixels `clip` covers under `affine`; under a translation, cut
/// on the painter's grid the way its own scissors are (`scene_paint::on_grid`).
fn clip_pixels(
    id: u64,
    clip: LogicalRect,
    affine: [f32; 6],
    persp: [f32; 2],
    scale_factor: f32,
) -> PhysicalRect {
    if !super::is_translation_projective(affine, persp)
        || !scale_factor.is_finite()
        || scale_factor <= 0.0
    {
        return RenderSlot::new(id, affine_aabb(clip, affine, persp), scale_factor).physical;
    }
    let x = super::on_grid(clip.x, affine[4], scale_factor);
    let y = super::on_grid(clip.y, affine[5], scale_factor);
    let (left, right) = super::covered_span(x * scale_factor, (x + clip.width) * scale_factor);
    let (top, bottom) = super::covered_span(y * scale_factor, (y + clip.height) * scale_factor);
    let [left, top] = [left.max(0.0), top.max(0.0)];
    PhysicalRect {
        x: left as u32,
        y: top as u32,
        width: (right.max(left) - left) as u32,
        height: (bottom.max(top) - top) as u32,
    }
}

/// Axis-aligned bounds of a pre-affine rect after the paint transform.
fn affine_aabb(rect: LogicalRect, affine: [f32; 6], persp: [f32; 2]) -> LogicalRect {
    let map = |x: f32, y: f32| {
        let xp = affine[0] * x + affine[2] * y + affine[4];
        let yp = affine[1] * x + affine[3] * y + affine[5];
        let w = persp[0] * x + persp[1] * y + 1.0;
        if w.abs() >= 1e-8 {
            (xp / w, yp / w)
        } else {
            (xp, yp)
        }
    };
    let corners = [
        map(rect.x, rect.y),
        map(rect.x + rect.width, rect.y),
        map(rect.x, rect.y + rect.height),
        map(rect.x + rect.width, rect.y + rect.height),
    ];
    let min_x = corners.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let min_y = corners.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let max_x = corners
        .iter()
        .map(|p| p.0)
        .fold(f32::NEG_INFINITY, f32::max);
    let max_y = corners
        .iter()
        .map(|p| p.1)
        .fold(f32::NEG_INFINITY, f32::max);
    LogicalRect::new(
        min_x,
        min_y,
        (max_x - min_x).max(0.0),
        (max_y - min_y).max(0.0),
    )
}

#[allow(clippy::too_many_arguments)]
fn classify_simple_host_texture(
    bounds: PaintLogicalRect,
    affine: [f32; 6],
    persp: [f32; 2],
    clip: PhysicalRect,
    corner_radii: [f32; 4],
    rounded_clip: PaintLogicalRect,
    fragment_clip: &super::clip::FragmentClip,
    scale_factor: f32,
    mask: Option<&nana_ui_core::MaskImage>,
    checkerboard: bool,
    zoom: f32,
    sampling: nana_ui_core::ImageSampling,
    binding_size: [u32; 2],
    painted: [u32; 2],
) -> (bool, Option<PhysicalRect>) {
    const EPS: f32 = 1.0e-4;
    const PX_EPS: f32 = 1.0e-3;
    if affine[1].abs() > 1.0e-6
        || affine[2].abs() > 1.0e-6
        || affine[0] <= 0.0
        || affine[3] <= 0.0
        || persp[0].abs() > 1.0e-6
        || persp[1].abs() > 1.0e-6
        || !scale_factor.is_finite()
        || scale_factor <= 0.0
        || bounds.width <= 0.0
        || bounds.height <= 0.0
        || clip.width == 0
        || clip.height == 0
        || !corner_radii.iter().all(|&r| r <= 0.0)
        || rounded_clip.x > bounds.x + EPS
        || rounded_clip.y > bounds.y + EPS
        || rounded_clip.x + rounded_clip.width < bounds.x + bounds.width - EPS
        || rounded_clip.y + rounded_clip.height < bounds.y + bounds.height - EPS
        || fragment_clip.polygon_count != 0
        || fragment_clip.motion_id != 0
        || mask.is_some()
        || checkerboard
        || zoom > 1.0
        || sampling != nana_ui_core::ImageSampling::Resample
        || binding_size[0] == 0
        || binding_size[1] == 0
        || painted[0] < binding_size[0]
        || painted[1] < binding_size[1]
    {
        return (false, None);
    }
    let x0 = (affine[0] * bounds.x + affine[4]) * scale_factor;
    let y0 = (affine[3] * bounds.y + affine[5]) * scale_factor;
    let x1 = (affine[0] * (bounds.x + bounds.width) + affine[4]) * scale_factor;
    let y1 = (affine[3] * (bounds.y + bounds.height) + affine[5]) * scale_factor;
    if (x0 - x0.round()).abs() > PX_EPS
        || (y0 - y0.round()).abs() > PX_EPS
        || (x1 - x1.round()).abs() > PX_EPS
        || (y1 - y1.round()).abs() > PX_EPS
    {
        return (false, None);
    }
    let qx0 = x0.round() as i64;
    let qy0 = y0.round() as i64;
    let qx1 = x1.round() as i64;
    let cy0 = i64::from(clip.y);
    let qy1 = y1.round() as i64;
    let cx0 = i64::from(clip.x);
    let cx1 = cx0 + i64::from(clip.width);
    let cy1 = cy0 + i64::from(clip.height);
    if !(qx1 > qx0 && qy1 > qy0 && cx0 >= qx0 && cy0 >= qy0 && cx1 <= qx1 && cy1 <= qy1) {
        return (false, None);
    }
    if fragment_clip.rect[2] >= 1.0e7 && fragment_clip.rect[3] >= 1.0e7 {
        return (true, None);
    }
    let axis_aligned = (fragment_clip.inv_abcd[0] - 1.0).abs() <= 1.0e-5
        && (fragment_clip.inv_abcd[3] - 1.0).abs() <= 1.0e-5
        && fragment_clip.inv_abcd[1].abs() <= 1.0e-5
        && fragment_clip.inv_abcd[2].abs() <= 1.0e-5;
    if !axis_aligned {
        return (false, None);
    }
    let inset = fragment_clip.corner_radius.max(0.0) + 1.0 / scale_factor;
    let min_x = fragment_clip.rect[0] - fragment_clip.inv_ef[0] + inset;
    let min_y = fragment_clip.rect[1] - fragment_clip.inv_ef[1] + inset;
    let max_x = fragment_clip.rect[0] + fragment_clip.rect[2] - fragment_clip.inv_ef[0] - inset;
    let max_y = fragment_clip.rect[1] + fragment_clip.rect[3] - fragment_clip.inv_ef[1] - inset;
    if max_x <= min_x || max_y <= min_y {
        return (false, None);
    }
    let sx0 = (min_x * scale_factor + 1.0e-2).ceil().max(0.0) as u32;
    let sy0 = (min_y * scale_factor + 1.0e-2).ceil().max(0.0) as u32;
    let sx1 = (max_x * scale_factor - 1.0e-2).floor().max(0.0) as u32;
    let sy1 = (max_y * scale_factor - 1.0e-2).floor().max(0.0) as u32;
    let safe = intersect_physical(
        PhysicalRect {
            x: sx0,
            y: sy0,
            width: sx1.saturating_sub(sx0),
            height: sy1.saturating_sub(sy0),
        },
        clip,
    );
    (false, (!is_empty_rect(safe)).then_some(safe))
}

/// 逻辑长度换成设备像素。非有限值与负值当作 0——没画到就是没画到,
/// 让消费方拿到一个「无」而不是一个巨大的假尺寸。
fn physical_extent(logical: f32, scale_factor: f32) -> u32 {
    let pixels = logical * scale_factor;
    if !pixels.is_finite() || pixels <= 0.0 {
        return 0;
    }
    pixels.round() as u32
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{
        GpuTexturePipeline, HostTextureLayer, PresentationIdentity, TextureFingerprint, TextureKey,
        affine_aabb, clip_pixels, make_layer_uniform, texture_needs_rebind, trim_unused,
    };
    use crate::geometry::LogicalRect;
    use crate::gpu_texture::{HostTexture, HostTextureAlphaMode, HostTextureRegistry};
    use crate::gpu_view::RenderSlot;

    #[test]
    fn a_texture_clip_moves_by_the_scrolls_whole_pixels() {
        let scale = 1.2;
        let clip = LogicalRect::new(0.0, 40_000.0, 50.0, 50.0);
        let pixels = |offset: f32| {
            let snapped = (-offset * scale).round() / scale;
            let rect = clip_pixels(1, clip, [1.0, 0.0, 0.0, 1.0, 0.0, snapped], [0.0; 2], scale);
            (rect.y as f32, rect.height, (snapped * scale).round())
        };
        let (top, height, from) = pixels(39_800.0);
        for step in 1..300 {
            let (moved, moved_height, to) = pixels(39_800.0 + step as f32 * 0.37);
            assert_eq!((moved, moved_height), (top + to - from, height));
        }
    }

    #[test]
    fn scrolled_pre_affine_clip_scissors_in_paint_space() {
        let clip = LogicalRect::new(0.0, 384.0, 96.0, 96.0);
        let scrolled = affine_aabb(clip, [1.0, 0.0, 0.0, 1.0, 0.0, -384.0], [0.0, 0.0]);
        assert_eq!(scrolled, LogicalRect::new(0.0, 0.0, 96.0, 96.0));
        let physical = RenderSlot::new(1, scrolled, 1.0).physical;
        assert_eq!(physical.y, 0);
        assert_eq!(physical.height, 96);
        let untransformed = RenderSlot::new(1, clip, 1.0).physical;
        assert!(
            untransformed.y >= 96,
            "content-space clip must not be used as a pass scissor after scroll"
        );
    }

    #[test]
    fn scene_identity_is_stable_across_frames_and_distinct_across_primitives() {
        let first_frame = TextureKey::new(PresentationIdentity::Scene { node: 9, slot: 2 }, 7);
        let next_frame = TextureKey::new(PresentationIdentity::Scene { node: 9, slot: 2 }, 7);
        let sibling = TextureKey::new(PresentationIdentity::Scene { node: 10, slot: 2 }, 7);

        assert_eq!(first_frame, next_frame);
        assert_ne!(first_frame, sibling);
    }

    #[test]
    fn a_replacement_handle_is_a_new_cache_identity_and_always_rebinds() {
        let old = HostTexture::new(&test_texture());
        let old_snapshot = old.snapshot();
        let old_fingerprint = TextureFingerprint {
            instance_identity: old_snapshot.instance_identity,
            generation: old_snapshot.generation,
        };
        drop(old);

        let replacement = HostTexture::new(&test_texture());
        let replacement_snapshot = replacement.snapshot();
        assert_ne!(old_snapshot.id, replacement_snapshot.id);
        assert_eq!(
            replacement_snapshot.id,
            replacement_snapshot.instance_identity
        );
        assert_eq!(old_snapshot.generation, replacement_snapshot.generation);

        let presentation = PresentationIdentity::Scene { node: 9, slot: 2 };
        assert_ne!(
            TextureKey::new(presentation, old_snapshot.id),
            TextureKey::new(presentation, replacement_snapshot.id)
        );
        assert!(texture_needs_rebind(
            Some(old_fingerprint),
            &replacement_snapshot
        ));
    }

    #[test]
    fn trim_keeps_only_entries_used_in_the_previous_frame_and_resets_them() {
        let mut entries = HashMap::from([(1, true), (2, false)]);
        trim_unused(&mut entries, |used| used);
        assert_eq!(entries, HashMap::from([(1, false)]));
        trim_unused(&mut entries, |used| used);
        assert!(entries.is_empty());
    }

    #[test]
    fn alpha_mode_is_per_binding_and_exact_reregistration_is_a_noop() {
        let texture = test_host_texture();
        let registry = HostTextureRegistry::new();
        let premultiplied = registry.register(
            "premultiplied",
            texture.clone(),
            320,
            180,
            HostTextureAlphaMode::Premultiplied,
        );
        let opaque = registry.register(
            "opaque",
            texture.clone(),
            320,
            180,
            HostTextureAlphaMode::Opaque,
        );
        let revision = registry.revision();
        registry.register(
            "premultiplied",
            texture.clone(),
            320,
            180,
            HostTextureAlphaMode::Premultiplied,
        );
        assert_eq!(registry.revision(), revision);

        let bounds = LogicalRect::new(0.0, 0.0, 320.0, 180.0);
        let identity = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let premultiplied_uniform = make_layer_uniform(
            &HostTextureLayer::from_binding(premultiplied.clone()),
            bounds,
            identity,
            [0.0, 0.0],
            1.0,
            [320, 180],
            false,
            [0.0; 4],
        );
        let opaque_uniform = make_layer_uniform(
            &HostTextureLayer::from_binding(opaque),
            LogicalRect::new(0.0, 0.0, 320.0, 180.0),
            identity,
            [0.0, 0.0],
            1.0,
            [320, 180],
            false,
            [0.0; 4],
        );
        assert_eq!(premultiplied_uniform.source[0], 0.0);
        assert_eq!(opaque_uniform.source[0], 1.0);

        let rounded = make_layer_uniform(
            &HostTextureLayer::from_binding(premultiplied.clone()).with_corner_radius(8.0),
            bounds,
            identity,
            [0.0, 0.0],
            1.0,
            [320, 180],
            false,
            [0.0; 4],
        );
        assert_eq!(rounded.corners, [8.0; 4]);
        assert_eq!(rounded.clip, [0.0, 0.0, 320.0, 180.0]);

        let contain_dest = LogicalRect::new(0.0, 40.0, 320.0, 100.0);
        let rounded_clip = make_layer_uniform(
            &HostTextureLayer::from_binding(premultiplied)
                .with_corner_radius(32.0)
                .with_clip(bounds),
            contain_dest,
            identity,
            [0.0, 0.0],
            1.0,
            [320, 180],
            false,
            [0.0; 4],
        );
        assert_eq!(rounded_clip.corners, [32.0; 4]);
        assert_eq!(rounded_clip.params[2], 320.0);
        assert_eq!(rounded_clip.params[3], 100.0);
        assert_eq!(rounded_clip.origin[2], 0.0);
        assert_eq!(rounded_clip.origin[3], 40.0);
        assert_eq!(rounded_clip.clip, [0.0, 0.0, 320.0, 180.0]);
        assert_eq!(rounded_clip.mask_meta[0], 0.0);
    }

    #[test]
    fn layer_uniform_carries_checkerboard_and_zoom() {
        let texture = test_host_texture();
        let registry = HostTextureRegistry::new();
        let binding = registry.register(
            "editor",
            texture,
            32,
            16,
            HostTextureAlphaMode::Premultiplied,
        );
        let layer = HostTextureLayer::from_binding(binding)
            .with_checkerboard(true)
            .with_zoom(2.0);
        assert!(layer.checkerboard);
        assert_eq!(layer.zoom, 2.0);
        let uniform = make_layer_uniform(
            &layer,
            LogicalRect {
                x: 0.0,
                y: 0.0,
                width: 64.0,
                height: 32.0,
            },
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0],
            1.0,
            [320, 180],
            false,
            [0.0; 4],
        );
        assert_eq!(uniform.editor[0], 1.0);
        assert_eq!(uniform.editor[1], 2.0);
        assert_eq!(uniform.editor[2], 8.0);
    }

    #[test]
    fn layer_uniform_defaults_keep_plain_texture() {
        let texture = test_host_texture();
        let registry = HostTextureRegistry::new();
        let binding = registry.register(
            "plain",
            texture,
            32,
            16,
            HostTextureAlphaMode::Premultiplied,
        );
        let layer = HostTextureLayer::from_binding(binding);
        assert!(!layer.checkerboard);
        assert_eq!(layer.zoom, 1.0);
        let uniform = make_layer_uniform(
            &layer,
            LogicalRect {
                x: 0.0,
                y: 0.0,
                width: 64.0,
                height: 32.0,
            },
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0],
            1.0,
            [320, 180],
            false,
            [0.0; 4],
        );
        assert_eq!(uniform.editor[0], 0.0);
        assert_eq!(uniform.editor[1], 1.0);
    }

    #[test]
    fn layer_uniform_packs_linear_mask_stops() {
        let texture = test_host_texture();
        let registry = HostTextureRegistry::new();
        let binding = registry.register(
            "masked",
            texture,
            64,
            64,
            HostTextureAlphaMode::Premultiplied,
        );
        let mask = nana_ui_core::MaskImage::Gradient(nana_ui_core::CssGradient::Linear(
            nana_ui_core::LinearGradient {
                angle_deg: 90.0,
                stops: vec![
                    nana_ui_core::GradientStop {
                        position: 0.0,
                        color: [1.0, 1.0, 1.0, 1.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 1.0,
                        color: [1.0, 1.0, 1.0, 0.0].into(),
                    },
                ],
            },
        ));
        let uniform = make_layer_uniform(
            &HostTextureLayer::from_binding(binding).with_mask(Some(mask)),
            LogicalRect::new(0.0, 0.0, 64.0, 64.0),
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0],
            1.0,
            [64, 64],
            false,
            [0.0; 4],
        );
        assert_eq!(uniform.mask_meta[0], 1.0);
        assert_eq!(uniform.mask_meta[1], 2.0);
        assert_eq!(uniform.mask_meta[2], 90.0);
        assert_eq!(uniform.mask_alpha[0], 1.0);
        assert_eq!(uniform.mask_alpha[1], 0.0);
        assert_eq!(uniform.mask_pos[0], 0.0);
        assert_eq!(uniform.mask_pos[1], 1.0);
    }

    #[test]
    fn layer_uniform_takes_mask_alpha_from_the_explicit_stop_color() {
        let texture = test_host_texture();
        let registry = HostTextureRegistry::new();
        let binding = registry.register(
            "masked-oklch",
            texture,
            64,
            64,
            HostTextureAlphaMode::Premultiplied,
        );
        let stop = nana_ui_core::PaintColor::Oklch {
            l: 0.72,
            c: 0.16,
            h: Some(210.0),
            alpha: 0.8,
        };
        let mask = nana_ui_core::MaskImage::Gradient(nana_ui_core::CssGradient::Linear(
            nana_ui_core::LinearGradient {
                angle_deg: 90.0,
                stops: vec![nana_ui_core::GradientStop {
                    position: 0.0,
                    color: stop,
                }],
            },
        ));
        let uniform = make_layer_uniform(
            &HostTextureLayer::from_binding(binding).with_mask(Some(mask)),
            LogicalRect::new(0.0, 0.0, 64.0, 64.0),
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0],
            1.0,
            [64, 64],
            false,
            [0.0; 4],
        );
        assert_eq!(uniform.mask_alpha[0], 0.8);
    }

    #[test]
    fn layer_uniform_packs_url_mask_kind_only_when_loaded() {
        let texture = test_host_texture();
        let registry = HostTextureRegistry::new();
        let binding = registry.register(
            "masked-url",
            texture,
            64,
            64,
            HostTextureAlphaMode::Premultiplied,
        );
        let mask = nana_ui_core::MaskImage::Url("fade.png".into());
        let loaded = make_layer_uniform(
            &HostTextureLayer::from_binding(binding.clone()).with_mask(Some(mask.clone())),
            LogicalRect::new(0.0, 0.0, 64.0, 64.0),
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0],
            1.0,
            [64, 64],
            true,
            [0.0; 4],
        );
        assert_eq!(loaded.mask_meta[0], 3.0);
        let ignored = make_layer_uniform(
            &HostTextureLayer::from_binding(binding).with_mask(Some(mask)),
            LogicalRect::new(0.0, 0.0, 64.0, 64.0),
            [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0],
            1.0,
            [64, 64],
            false,
            [0.0; 4],
        );
        assert_eq!(ignored.mask_meta[0], 0.0);
    }

    #[test]
    fn opaque_shader_pipeline_builds_on_the_host_device() {
        let (device, queue) = test_device();
        let _pipeline = GpuTexturePipeline::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
    }

    fn test_host_texture() -> HostTexture {
        HostTexture::new(&test_texture())
    }

    fn test_texture() -> nana_gpu::GpuTexture {
        crate::test_gpu::texture(1, 1)
    }

    fn test_device() -> (wgpu::Device, wgpu::Queue) {
        crate::test_gpu::device()
    }
}
