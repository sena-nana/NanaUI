//! SDF quad, rich paint packing, border-image 9-slice, and material pipelines.

use std::collections::{HashMap, HashSet};

use bytemuck::{Pod, Zeroable};
use nana_gpu::{__framework, LogicalBinding, LogicalBindingType, ResourceTable, ShaderStage};
use nana_ui_core::{
    BackgroundImage, BackgroundImageFit, BackgroundRepeat, BorderImageSpec, BorderImageTile,
    CssGradient, LengthSpec, LinearGradient, MAX_BACKGROUND_LAYERS, MaskImage,
};
use nana_ui_runtime::scene_contract::ComponentElevation;
use nana_ui_scene::QuadSurfacePaint;

use super::{
    clip::{FragmentClip, LogicalRect},
    color::{
        orthographic, pack_css_stop_arrays, pack_paint_color, sample_css_gradient_stops,
        stops_interpolate_in_srgb,
    },
    retained_buffer::{BufferSpan, RetainedBuffer, SpanArena},
    url_texture_cache::{Demand, LayerDemand, UrlTextureCache, cache_key},
    util::{BufferKind, CapacityPolicy, Realloc, Resize, ShadowUniform, Slack},
};
use crate::{PhysicalRect, scene_paint};

/// The quad program, joined from its files.
#[cfg(any(test, feature = "runtime-wgsl"))]
pub(in crate::scene_paint) fn quad_shader() -> String {
    super::wgsl::joined(&[
        super::wgsl::MOTION,
        super::wgsl::COLOR,
        super::wgsl::QUAD,
        super::wgsl::VERTEX,
        super::wgsl::QUAD_PAINT_DATA,
        super::wgsl::QUAD_PAINT_STOPS,
        super::wgsl::QUAD_PAINT_ROWS,
        super::wgsl::QUAD_PAINT,
        super::wgsl::QUAD_SOLID,
    ])
}

pub(super) const INITIAL_INSTANCES: usize = 256;
pub(super) const INITIAL_PAINT_CAPACITY: usize = 16;
pub(super) const INSTANCES: BufferKind = BufferKind::vertex(
    "nana-ui.scene.quad.instances",
    std::mem::size_of::<SolidInstance>() as u64,
);
pub(super) const PAINT: BufferKind = BufferKind::storage(
    "nana-ui.scene.quad.paint",
    std::mem::size_of::<GpuQuadPaint>() as u64,
);
pub(super) const PAINT_STOPS: BufferKind = BufferKind::storage(
    "nana-ui.scene.quad.paint_stops",
    std::mem::size_of::<f32>() as u64,
);
pub(super) const PAINT_ROWS: BufferKind = BufferKind::storage(
    "nana-ui.scene.quad.paint_rows",
    std::mem::size_of::<[f32; 4]>() as u64,
);
pub(super) const FRAGMENTS: BufferKind = BufferKind::storage(
    "nana-ui.scene.quad.fragments",
    std::mem::size_of::<GpuQuadFragment>() as u64,
);
/// The instance buffer and the three paint tables share one shrink window,
/// counted while any is oversized. When it elapses they are snapped to their
/// fits, those inside their slack included.
const INSTANCE_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_INSTANCES,
    slack: Slack::AtLeast(4),
};
pub(super) const PAINT_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_PAINT_CAPACITY,
    slack: Slack::AtLeast(4),
};
pub(super) const INITIAL_PAINT_STOPS: usize = 16;
pub(super) const PAINT_STOP_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_PAINT_STOPS,
    slack: Slack::AtLeast(4),
};
pub(super) const INITIAL_PAINT_ROWS: usize = 4;
pub(super) const PAINT_ROW_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_PAINT_ROWS,
    slack: Slack::AtLeast(4),
};
pub(super) const INITIAL_FRAGMENTS: usize = 4;
pub(super) const FRAGMENT_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_FRAGMENTS,
    slack: Slack::AtLeast(4),
};
pub(super) const PAINT_GRADIENT: u32 = 1;
pub(super) const PAINT_MASK: u32 = 2;
pub(super) const PAINT_URL: u32 = 4;
pub(super) const PAINT_FILTER: u32 = 8;
pub(super) const PAINT_POLYGON: u32 = 16;
pub(super) const PAINT_RADIAL: u32 = 32;
pub(super) const PAINT_MASK_RADIAL: u32 = 64;
pub(super) const PAINT_SHADOW_INSET: u32 = 128;
pub(super) const PAINT_MASK_URL: u32 = 256;
/// The URL binding contains generated linear-premultiplied data rather than
/// a decoded straight-alpha sRGB image. Border-image gradients use this bit so
/// the fragment path does not multiply alpha a second time.
pub(super) const PAINT_URL_PREMULT: u32 = 512;
/// The gradient stops are premultiplied sRGB, interpolated as a browser
/// blends plain sRGB colours and decoded once in the shader.
pub(super) const PAINT_GRADIENT_SRGB: u32 = 1024;
pub(super) const PAINT_SHADOW_SOLID: u32 = 2048;
pub(super) const PAINT_PRESENTATION_MASK: u32 = 4096;
pub(super) const QUAD_VERTEX_FRAGMENT: &[ShaderStage] =
    &[ShaderStage::Vertex, ShaderStage::Fragment];
pub(super) const QUAD_FRAGMENT: &[ShaderStage] = &[ShaderStage::Fragment];
/// What the precompiled quad stages must have been compiled from: the
/// program, its resource layout key, and the instance attributes its vertex
/// stage reads.
#[cfg(test)]
pub(in crate::scene_paint) fn precompiled_inputs() -> (String, u64, usize) {
    (quad_shader(), quad_layout_key(), SOLID_ATTRIBUTES.len())
}

pub(super) fn quad_layout_key() -> u64 {
    ResourceTable::new(vec![
        LogicalBinding::new(0, LogicalBindingType::UniformBuffer, QUAD_VERTEX_FRAGMENT)
            .min_size(std::mem::size_of::<Uniforms>() as u64),
        LogicalBinding::new(
            1,
            LogicalBindingType::StorageBuffer { read_only: true },
            QUAD_FRAGMENT,
        ),
        LogicalBinding::new(2, LogicalBindingType::SampledTexture, QUAD_FRAGMENT),
        LogicalBinding::new(3, LogicalBindingType::Sampler, QUAD_FRAGMENT),
        LogicalBinding::new(
            4,
            LogicalBindingType::StorageBuffer { read_only: true },
            QUAD_FRAGMENT,
        ),
        LogicalBinding::new(
            5,
            LogicalBindingType::StorageBuffer { read_only: true },
            QUAD_FRAGMENT,
        ),
        LogicalBinding::new(
            6,
            LogicalBindingType::StorageBuffer { read_only: true },
            QUAD_FRAGMENT,
        )
        .min_size(std::mem::size_of::<GpuQuadFragment>() as u64),
    ])
    .expect("quad table")
    .layout_key()
}

const STAGE_PAINT_BIT: u32 = 1 << 31;
const STAGE_FRAGMENT_BIT: u32 = 1 << 31;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::scene_paint) struct QuadBucketSpan {
    pub(super) instances: BufferSpan,
    pub(super) paint: BufferSpan,
    pub(super) paint_stops: BufferSpan,
    pub(super) paint_rows: BufferSpan,
    pub(super) fragments: BufferSpan,
}

#[derive(Default)]
pub(super) struct QuadStage {
    pub(super) active: bool,
    pub(super) instances: Vec<SolidInstance>,
    pub(super) urls: Vec<Option<String>>,
    pub(super) materials: Vec<(u64, u64, bool)>,
    pub(super) paints: Vec<QuadPaintData>,
    pub(super) paint_intern: HashMap<PaintInternKey, u32>,
    pub(super) fragments: Vec<GpuQuadFragment>,
    pub(super) fragment_intern: HashMap<QuadFragmentKey, u32>,
    pub(super) paint_rows: Vec<[f32; 4]>,
}

pub(in crate::scene_paint) fn remap_stage_paint(paint_index: u32, span: QuadBucketSpan) -> u32 {
    if (paint_index & STAGE_PAINT_BIT) != 0 {
        span.paint.start + (paint_index & !STAGE_PAINT_BIT)
    } else {
        paint_index
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(super) struct Uniforms {
    pub(super) transform: [f32; 16],
    pub(super) scale: f32,
    /// The scene's corner curve exponent ([`nana_ui_core::CornerShape::exponent`]).
    pub(super) corner_exponent: f32,
    pub(super) _padding: [f32; 2],
}

pub(in crate::scene_paint) struct QuadPipeline {
    pub(super) material_device: std::sync::Arc<super::material::MaterialDevice>,
    /// See [`super::SceneWgpuPainter::set_material_waker`].
    pub(super) material_waker: Option<super::material::MaterialWaker>,
    pub(super) material_bindings: HashMap<u64, std::sync::Arc<super::material::MaterialBinding>>,
    pub(super) material_refs: HashMap<u64, std::sync::Weak<nana_ui_core::MaterialInstance>>,
    pub(super) material_pipelines: HashMap<(u64, u64, bool), Option<wgpu::RenderPipeline>>,
    pub(super) format: wgpu::TextureFormat,
    pub(super) pipeline: wgpu::RenderPipeline,
    pub(super) bind_layout: wgpu::BindGroupLayout,
    pub(super) url_view: wgpu::TextureView,
    pub(super) url_sampler: wgpu::Sampler,
    pub(super) url_sampler_nearest: wgpu::Sampler,
    pub(super) motion_layout: wgpu::BindGroupLayout,
}

impl QuadPipeline {
    #[cfg(test)]
    pub(in crate::scene_paint) fn cached_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.pipeline
    }
    #[cfg(test)]
    pub(in crate::scene_paint) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self::try_new_with_policy(device, format, None, false).expect("quad test pipeline")
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(in crate::scene_paint) fn new_with_policy(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        policy: Option<&nana_gpu::GpuDeviceState>,
        precompiled: bool,
    ) -> Self {
        Self::try_new_with_policy(device, format, policy, precompiled).expect("quad test pipeline")
    }

    /// `precompiled`: the device runs [`super::precompiled`] stages, which
    /// spare it compiling the family's WGSL when they are still current.
    pub(in crate::scene_paint) fn try_new_with_policy(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        policy: Option<&nana_gpu::GpuDeviceState>,
        precompiled: bool,
    ) -> Result<Self, super::validate::ScenePaintError> {
        // Parsed only when a pipeline compiles from WGSL after all.
        let program = super::wgsl::program_joined!(
            "nana-ui.scene.quad.solid.shader",
            [
                super::wgsl::MOTION,
                super::wgsl::COLOR,
                super::wgsl::QUAD,
                super::wgsl::VERTEX,
                super::wgsl::QUAD_PAINT_DATA,
                super::wgsl::QUAD_PAINT_STOPS,
                super::wgsl::QUAD_PAINT_ROWS,
                super::wgsl::QUAD_PAINT,
                super::wgsl::QUAD_SOLID,
            ]
        );
        #[cfg(target_os = "windows")]
        let program = program.precompiled(&super::precompiled::QUAD, precompiled, quad_layout_key);
        #[cfg(not(target_os = "windows"))]
        let _ = precompiled;
        // Trilinear. A default (`ImageSampling::Resample`) texture has one
        // level at its painted size, so this is plain bilinear for it; only an
        // `ImageSampling::Mipmap` texture has levels to blend.
        let url_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nana-ui.scene.quad.url.sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let url_sampler_nearest = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nana-ui.scene.quad.url.sampler.nearest"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let url_view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("nana-ui.scene.quad.url.fallback"),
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
            })
            .create_view(&Default::default());
        let bind_layout = if let Some(policy) = policy {
            let table = ResourceTable::new(vec![
                LogicalBinding::new(0, LogicalBindingType::UniformBuffer, QUAD_VERTEX_FRAGMENT)
                    .min_size(std::mem::size_of::<Uniforms>() as u64),
                LogicalBinding::new(
                    1,
                    LogicalBindingType::StorageBuffer { read_only: true },
                    QUAD_FRAGMENT,
                ),
                LogicalBinding::new(2, LogicalBindingType::SampledTexture, QUAD_FRAGMENT),
                LogicalBinding::new(3, LogicalBindingType::Sampler, QUAD_FRAGMENT),
                LogicalBinding::new(
                    4,
                    LogicalBindingType::StorageBuffer { read_only: true },
                    QUAD_FRAGMENT,
                ),
                LogicalBinding::new(
                    5,
                    LogicalBindingType::StorageBuffer { read_only: true },
                    QUAD_FRAGMENT,
                ),
                LogicalBinding::new(
                    6,
                    LogicalBindingType::StorageBuffer { read_only: true },
                    QUAD_FRAGMENT,
                )
                .min_size(std::mem::size_of::<GpuQuadFragment>() as u64),
            ])
            .expect("quad logical resource table is valid")
            .for_generation(policy.generation());
            let logical = __framework::logical_layout(device, policy.generation(), &table)
                .expect("quad logical layout matches the device");
            __framework::resource_layout(&logical).clone()
        } else {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("nana-ui.scene.quad.layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(
                                std::mem::size_of::<Uniforms>() as u64,
                            ),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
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
                    wgpu::BindGroupLayoutEntry {
                        binding: 5,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 6,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<
                                GpuQuadFragment,
                            >()
                                as u64),
                        },
                        count: None,
                    },
                ],
            })
        };
        let motion_layout = super::motion::motion_bind_layout_for_policy(device, policy);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nana-ui.scene.quad.solid.pipeline"),
            bind_group_layouts: &[Some(&bind_layout), Some(&motion_layout)],
            immediate_size: 0,
        });
        let pipeline = try_cached_solid_pipeline(policy, device, &program, &layout, format, 1)?;
        Ok(Self {
            material_device: super::material::MaterialDevice::shared(device, policy),
            material_waker: None,
            material_bindings: Default::default(),
            material_refs: Default::default(),
            material_pipelines: Default::default(),
            format,
            pipeline,
            bind_layout,
            url_view,
            url_sampler,
            url_sampler_nearest,
            motion_layout,
        })
    }

    pub(in crate::scene_paint) fn new_target(&self, device: &wgpu::Device) -> QuadPipelineTarget {
        let uniforms = ShadowUniform::new(device, "nana.target.quad.uniforms");
        let paint = RetainedBuffer::new(device, PAINT, PAINT_CAPACITY, Realloc::Recorded);
        let paint_stops =
            RetainedBuffer::new(device, PAINT_STOPS, PAINT_STOP_CAPACITY, Realloc::Recorded);
        let paint_rows =
            RetainedBuffer::new(device, PAINT_ROWS, PAINT_ROW_CAPACITY, Realloc::Recorded);
        let fragments =
            RetainedBuffer::new(device, FRAGMENTS, FRAGMENT_CAPACITY, Realloc::Recorded);
        let instances =
            RetainedBuffer::new(device, INSTANCES, INSTANCE_CAPACITY, Realloc::Recorded);
        let fallback_bind_group = Some(self.create_url_bind_group_with(
            device,
            uniforms.buffer(),
            paint.buffer(),
            paint_stops.buffer(),
            paint_rows.buffer(),
            fragments.buffer(),
            &self.url_view,
            &self.url_sampler,
        ));
        QuadPipelineTarget {
            uniforms,
            bound_paint: 1,
            paint,
            paint_stops,
            paint_rows,
            fragments,
            fallback_bind_group,
            url_bind_groups: HashMap::new(),
            instances,
            binding_generation: 1,
            paint_intern: HashMap::new(),
            pending_urls: Vec::new(),
            pending_materials: Vec::new(),
            last_surface_paint_index: 0,
            instance_arena: SpanArena::default(),
            paint_arena: SpanArena::default(),
            paint_stop_arena: SpanArena::default(),
            paint_row_arena: SpanArena::default(),
            static_paint_end: 1,
            fragment_intern: HashMap::new(),
            fragment_arena: SpanArena::default(),
            static_fragment_end: 0,
            stage: QuadStage::default(),
            scratch_paint_headers: Vec::new(),
            scratch_paint_stops: Vec::new(),
            scratch_paint_rows: Vec::new(),
            urls_dirty: true,
            motion_ids: (0, 0),
            bounds_motion_id: 0,
            motion_origin: [0.0, 0.0],
            filter_room: true,
            grid_scale: 1.0,
            corner_exponent: 2.0,
        }
    }

    pub(in crate::scene_paint) fn motion_layout(&self) -> &wgpu::BindGroupLayout {
        &self.motion_layout
    }

    /// Drop bindings to URL textures `url_cache` no longer retains, and prune
    /// dead material bindings after this frame's quads have bound any shared
    /// textures; run after the painter trims `url_cache`.
    pub(in crate::scene_paint) fn finish_frame(
        &mut self,
        target: &mut QuadPipelineTarget,
        url_cache: &UrlTextureCache,
    ) {
        target
            .url_bind_groups
            .retain(|key, _| url_cache.contains_retained(key));
        self.prune_materials();
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::scene_paint) fn push(
        &mut self,
        target: &mut QuadPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        url_cache: &mut UrlTextureCache,
        bounds: LogicalRect,
        clip: LogicalRect,
        fragment_clip: super::clip::FragmentClip,
        affine: [f32; 6],
        persp: [f32; 2],
        background: Option<nana_ui_core::PaintColor>,
        border_color: Option<nana_ui_core::PaintColor>,
        border_width: f32,
        corner_radius: [f32; 4],
        shadow: Option<ComponentElevation>,
        opacity: f32,
        surface: &QuadSurfacePaint,
    ) -> Option<u32> {
        self.push_with_work(
            target,
            device,
            queue,
            url_cache,
            bounds,
            clip,
            fragment_clip,
            affine,
            persp,
            background,
            border_color,
            border_width,
            corner_radius,
            shadow,
            opacity,
            surface,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::scene_paint) fn push_with_work(
        &mut self,
        target: &mut QuadPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        url_cache: &mut UrlTextureCache,
        bounds: LogicalRect,
        clip: LogicalRect,
        fragment_clip: super::clip::FragmentClip,
        affine: [f32; 6],
        persp: [f32; 2],
        background: Option<nana_ui_core::PaintColor>,
        border_color: Option<nana_ui_core::PaintColor>,
        border_width: f32,
        corner_radius: [f32; 4],
        shadow: Option<ComponentElevation>,
        opacity: f32,
        surface: &QuadSurfacePaint,
        work: Option<&crate::gpu_work::GpuWorkSink>,
    ) -> Option<u32> {
        let unfiltered;
        let surface = if !target.filter_room && surface.filter.is_some_and(|f| !f.is_identity()) {
            unfiltered = QuadSurfacePaint {
                filter: None,
                ..surface.clone()
            };
            &unfiltered
        } else {
            surface
        };
        if target.bounds_motion_id == 0 && (bounds.width <= 0.0 || bounds.height <= 0.0) {
            // A replaced box with no area may be waiting for its image's
            // natural size to get one (Issue #263): start the image where
            // the box sits, though nothing is drawn.
            if let Some(BackgroundImage::Url { url, sampling, .. }) = surface.content_image.as_ref()
                && (target.motion_ids.0 != 0
                    || super::clip::transformed_aabb_projective(bounds, affine, persp)
                        .touches(clip))
            {
                url_cache.load_image(device, queue, url, *sampling, Demand::Waiting, work);
            }
            return None;
        }
        if target.motion_ids.0 == 0 && target.bounds_motion_id == 0 {
            let world = super::clip::transformed_aabb_projective(bounds, affine, persp);
            let _ = world.intersection(clip)?;
        } else {
            let _ = clip;
        }
        let translation = super::clip::is_translation_projective(affine, persp)
            && !surface.subpixel_position
            && target.motion_ids.0 == 0
            && target.bounds_motion_id == 0;
        let (position, instance_affine, instance_persp, pixel_snap) = if translation {
            (
                [
                    super::clip::on_grid(bounds.x, affine[4], target.grid_scale),
                    super::clip::on_grid(bounds.y, affine[5], target.grid_scale),
                ],
                super::clip::IDENTITY_AFFINE,
                [0.0, 0.0],
                1u32,
            )
        } else {
            ([bounds.x, bounds.y], affine, persp, 0u32)
        };
        let snap =
            super::motion::pack_motion_snap(pixel_snap, target.motion_ids.0, target.motion_ids.1);
        let index = target.current_instance_len() as u32;
        let shadows = collect_shadows(shadow, surface);
        let split_shadows = shadows.len() > 1 || shadows.iter().any(|layer| layer.inset);
        let outsets = shadows
            .iter()
            .copied()
            .filter(|layer| !layer.inset)
            .collect::<Vec<_>>();
        let insets = shadows
            .iter()
            .copied()
            .filter(|layer| layer.inset)
            .collect::<Vec<_>>();
        let fill_shadow = if split_shadows {
            None
        } else {
            outsets.first().copied()
        };
        let (mut edge_widths, edge_colors) =
            resolved_instance_border(border_color, border_width, surface);
        let zero_widths = [0.0f32; 4];
        let zero_colors = [None; 4];
        let image_scale = image_device_scale(affine, target.grid_scale);
        let mut layers = surface_paint_layers(surface);
        let content_layer = if surface.content_image.is_some() {
            layers.pop()
        } else {
            None
        };
        let mut border_tiles = prepare_border_image_tiles(
            device,
            queue,
            url_cache,
            surface.border_image.as_ref(),
            bounds.width,
            bounds.height,
            work,
        );
        if let Some((_, tiles, _)) = border_tiles.as_mut() {
            edge_widths = zero_widths;
            if pixel_snap == 0 {
                seal_border_image_seams(
                    tiles,
                    position,
                    [bounds.width, bounds.height],
                    affine,
                    persp,
                    target.grid_scale,
                );
            }
        }
        let motion_origin = target.motion_origin;
        if split_shadows {
            for layer in outsets.iter().rev() {
                push_solid_instance(
                    target,
                    shadow_only_paint(false, surface.shadow_solid),
                    None,
                    false,
                    position,
                    [bounds.width, bounds.height],
                    None,
                    zero_colors,
                    zero_widths,
                    corner_radius,
                    Some(*layer),
                    opacity,
                    snap,
                    motion_origin,
                    instance_affine,
                    instance_persp,
                    fragment_clip,
                );
            }
        }
        let material_index = target.current_instance_len();
        let masked = !surface.presentation_masks.is_empty();
        let first = surface
            .presentation_masks
            .first()
            .map(|s| &s.mask.material)
            .or(surface.background_material.as_ref());
        let second = surface
            .presentation_masks
            .get(1)
            .map(|s| &s.mask.material)
            .or(surface.border_material.as_ref());
        let pair = (
            first.map_or(0, |m| m.key()),
            second.map_or(0, |m| m.key()),
            masked,
        );
        if pair.0 != 0 || pair.1 != 0 {
            for m in [first, second].into_iter().flatten() {
                self.material_refs.insert(m.key(), m.downgrade());
                if !self.material_bindings.contains_key(&m.key())
                    && let Some(binding) = self.material_device.prepare(device, queue, m, work)
                {
                    self.material_bindings.insert(m.key(), binding);
                }
            }
            self.prepare_material_pipeline(device, first, second, masked);
        }
        let has_material = masked || pair.0 != 0 || pair.1 != 0;
        if layers.is_empty() {
            let mut paint = pack_shared(
                device,
                queue,
                url_cache,
                surface,
                bounds.width,
                bounds.height,
                image_scale,
                None,
                work,
            );
            let mask_url = packed_mask_url(&paint, surface);
            if masked {
                apply_presentation_masks(&mut paint, &surface.presentation_masks);
            }
            push_solid_instance(
                target,
                paint,
                mask_url,
                has_material,
                position,
                [bounds.width, bounds.height],
                background,
                edge_colors,
                edge_widths,
                corner_radius,
                fill_shadow,
                opacity,
                snap,
                motion_origin,
                instance_affine,
                instance_persp,
                fragment_clip,
            );
        } else {
            for (layer_index, layer) in layers.iter().enumerate() {
                let (mut paint, paint_url) = pack_layer(
                    device,
                    queue,
                    url_cache,
                    surface,
                    layer,
                    bounds.width,
                    bounds.height,
                    image_scale,
                    work,
                );
                let first_layer = layer_index == 0;
                if masked {
                    apply_presentation_masks(&mut paint, &surface.presentation_masks);
                }
                push_solid_instance(
                    target,
                    paint,
                    paint_url,
                    masked || (first_layer && has_material),
                    position,
                    [bounds.width, bounds.height],
                    if first_layer { background } else { None },
                    if first_layer {
                        edge_colors
                    } else {
                        zero_colors
                    },
                    if first_layer {
                        edge_widths
                    } else {
                        zero_widths
                    },
                    corner_radius,
                    if first_layer { fill_shadow } else { None },
                    opacity,
                    snap,
                    motion_origin,
                    instance_affine,
                    instance_persp,
                    fragment_clip,
                );
            }
        }
        if let Some((paint_url, tiles, premultiplied)) = border_tiles.as_ref() {
            for tile in tiles {
                let mut paint = QuadPaintData {
                    flags: PAINT_URL | if *premultiplied { PAINT_URL_PREMULT } else { 0 },
                    url_dest: url_dest_for_uv(tile.u0, tile.v0, tile.u1, tile.v1),
                    ..Default::default()
                };
                if masked {
                    apply_presentation_masks(&mut paint, &surface.presentation_masks);
                }
                push_solid_instance(
                    target,
                    paint,
                    Some(paint_url.clone()),
                    masked,
                    [position[0] + tile.dest_x, position[1] + tile.dest_y],
                    [tile.dest_w, tile.dest_h],
                    None,
                    zero_colors,
                    zero_widths,
                    [0.0; 4],
                    None,
                    opacity,
                    snap,
                    motion_origin,
                    instance_affine,
                    instance_persp,
                    fragment_clip,
                );
            }
        }
        if let Some(layer) = content_layer {
            if let Some(insets) = surface.content_nine_slice
                && let BackgroundImage::Url { url, sampling, .. } = layer
            {
                if let Some((tex_w, tex_h)) =
                    url_cache.load_image(device, queue, url, *sampling, Demand::Waiting, work)
                {
                    let tex_wf = tex_w.max(1) as f32;
                    let tex_hf = tex_h.max(1) as f32;
                    let (su0, sv0, su1, sv1) = match surface.content_src_rect {
                        Some(sr) => {
                            let u0 = (sr.x / tex_wf).clamp(0.0, 1.0);
                            let v0 = (sr.y / tex_hf).clamp(0.0, 1.0);
                            let u1 = ((sr.x + sr.width) / tex_wf).clamp(u0, 1.0);
                            let v1 = ((sr.y + sr.height) / tex_hf).clamp(v0, 1.0);
                            (u0, v0, u1, v1)
                        }
                        None => (0.0, 0.0, 1.0, 1.0),
                    };
                    let sdu = (su1 - su0).max(1.0e-6);
                    let sdv = (sv1 - sv0).max(1.0e-6);
                    let src_w = (sdu * tex_wf).max(1.0);
                    let src_h = (sdv * tex_hf).max(1.0);
                    let spec = BorderImageSpec {
                        source: (*layer).clone(),
                        slice: insets.map(nana_ui_core::BorderImageSlice::Number),
                        fill: surface.content_nine_slice_fill,
                    };
                    let mut tiles = spec.tiles(src_w, src_h, bounds.width, bounds.height);
                    if !tiles.is_empty() {
                        if pixel_snap == 0 {
                            seal_border_image_seams(
                                &mut tiles,
                                position,
                                [bounds.width, bounds.height],
                                affine,
                                persp,
                                target.grid_scale,
                            );
                        }
                        let cache_k = cache_key(url, *sampling).into_owned();
                        for tile in tiles {
                            let u0 = su0 + tile.u0 * sdu;
                            let v0 = sv0 + tile.v0 * sdv;
                            let u1 = su0 + tile.u1 * sdu;
                            let v1 = sv0 + tile.v1 * sdv;
                            let mut paint = QuadPaintData {
                                flags: PAINT_URL,
                                url_dest: [0.0, 0.0, 1.0, 1.0],
                                url_src_uv: [u0, v0, (u1 - u0).max(1.0e-6), (v1 - v0).max(1.0e-6)],
                                ..Default::default()
                            };
                            if masked {
                                apply_presentation_masks(&mut paint, &surface.presentation_masks);
                            }
                            push_solid_instance(
                                target,
                                paint,
                                Some(cache_k.clone()),
                                masked,
                                [position[0] + tile.dest_x, position[1] + tile.dest_y],
                                [tile.dest_w, tile.dest_h],
                                None,
                                zero_colors,
                                zero_widths,
                                [0.0; 4],
                                None,
                                opacity,
                                snap,
                                motion_origin,
                                instance_affine,
                                instance_persp,
                                fragment_clip,
                            );
                        }
                    }
                }
            } else {
                let (mut paint, paint_url) = pack_layer(
                    device,
                    queue,
                    url_cache,
                    surface,
                    layer,
                    bounds.width,
                    bounds.height,
                    image_scale,
                    work,
                );
                if masked {
                    apply_presentation_masks(&mut paint, &surface.presentation_masks);
                }
                push_solid_instance(
                    target,
                    paint,
                    paint_url,
                    masked,
                    position,
                    [bounds.width, bounds.height],
                    None,
                    zero_colors,
                    zero_widths,
                    corner_radius,
                    None,
                    opacity,
                    snap,
                    motion_origin,
                    instance_affine,
                    instance_persp,
                    fragment_clip,
                );
            }
        }
        if split_shadows {
            for layer in insets.iter().rev() {
                let mut paint = shadow_only_paint(true, false);
                if masked {
                    apply_presentation_masks(&mut paint, &surface.presentation_masks);
                }
                push_solid_instance(
                    target,
                    paint,
                    None,
                    masked,
                    position,
                    [bounds.width, bounds.height],
                    None,
                    zero_colors,
                    zero_widths,
                    corner_radius,
                    Some(*layer),
                    opacity,
                    snap,
                    motion_origin,
                    instance_affine,
                    instance_persp,
                    fragment_clip,
                );
            }
        }
        target.record_material(material_index, pair, masked);
        Some(index)
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::scene_paint) fn upload(
        &self,
        target: &mut QuadPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        url_cache: &UrlTextureCache,
        physical_size: [u32; 2],
        scale_factor: f32,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let uniforms = Uniforms {
            transform: orthographic(physical_size[0], physical_size[1]),
            scale: scale_factor,
            corner_exponent: target.corner_exponent,
            _padding: [0.0; 2],
        };
        // A write has a fixed cost far above these bytes; the size rarely changes.
        let uniform_bytes: &[u8; std::mem::size_of::<Uniforms>()] = bytemuck::bytes_of(&uniforms)
            .try_into()
            .expect("Uniforms byte size");
        target
            .uniforms
            .write_if_changed(queue, gpu_work, uniform_bytes);
        // The instance buffer keeps the shrink window the paint tables share.
        if target.instances.is_empty() {
            // A target drawing no quad is fitted as one needing no row of any
            // paint table, whatever rows are still pending.
            if target.instances.tick_idle(
                target.paint.above_floor()
                    || target.paint_stops.above_floor()
                    || target.paint_rows.above_floor()
                    || target.fragments.above_floor(),
            ) {
                target.resize_buffers(device, 0, 0, Resize::SnapToFit, gpu_work);
                self.rebuild_url_bind_groups(target, device, url_cache);
            }
            return;
        }
        let (instances, paint) = (target.instances.len(), target.paint.len());
        let resize = if target.instances.tick_shrink(
            target.paint.oversized()
                || target.paint_stops.oversized()
                || target.paint_rows.oversized()
                || target.fragments.oversized(),
        ) {
            Resize::SnapToFit
        } else {
            Resize::GrowOnly
        };
        target.resize_buffers(device, instances, paint, resize, gpu_work);
        target.instances.upload(queue, gpu_work);
        if target.paint.pending() != target.paint.uploaded() {
            target.paint.upload(queue, gpu_work);
        }
        if target.paint_stops.pending() != target.paint_stops.uploaded() {
            target.paint_stops.upload(queue, gpu_work);
        }
        if target.paint_rows.pending() != target.paint_rows.uploaded() {
            target.paint_rows.upload(queue, gpu_work);
        }
        if target.fragments.pending() != target.fragments.uploaded() {
            target.fragments.upload(queue, gpu_work);
        }
        self.rebuild_url_bind_groups(target, device, url_cache);
        if let Some(work) = gpu_work {
            work.record_batch_rebuild();
        }
    }

    /// Upload only dirty incremental quad/paint sub-ranges without shrinking or invalidating
    /// retained static spans.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::scene_paint) fn upload_incremental(
        &self,
        target: &mut QuadPipelineTarget,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        url_cache: &UrlTextureCache,
        physical_size: [u32; 2],
        scale_factor: f32,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        let uniforms = Uniforms {
            transform: orthographic(physical_size[0], physical_size[1]),
            scale: scale_factor,
            corner_exponent: target.corner_exponent,
            _padding: [0.0; 2],
        };
        let uniform_bytes: &[u8; std::mem::size_of::<Uniforms>()] = bytemuck::bytes_of(&uniforms)
            .try_into()
            .expect("Uniforms byte size");
        target
            .uniforms
            .write_if_changed(queue, gpu_work, uniform_bytes);
        if !target.instances.is_empty() {
            let (instances, paint) = (target.instances.len(), target.paint.len());
            target.resize_buffers(device, instances, paint, Resize::GrowOnly, gpu_work);
        }
        let inst_dirty = !target.instances.is_current();
        let paint_dirty = !target.paint.is_current();
        let stops_dirty = !target.paint_stops.is_current();
        let rows_dirty = !target.paint_rows.is_current();
        let fragments_dirty = !target.fragments.is_current();
        if inst_dirty {
            target.instances.upload(queue, gpu_work);
        }
        if paint_dirty {
            target.paint.upload(queue, gpu_work);
        }
        if stops_dirty {
            target.paint_stops.upload(queue, gpu_work);
        }
        if rows_dirty {
            target.paint_rows.upload(queue, gpu_work);
        }
        if fragments_dirty {
            target.fragments.upload(queue, gpu_work);
        }
        if target.urls_dirty || target.bound_paint != target.binding_generation {
            self.rebuild_url_bind_groups(target, device, url_cache);
            target.urls_dirty = false;
        }
        if (inst_dirty || paint_dirty || stops_dirty || rows_dirty || fragments_dirty)
            && let Some(work) = gpu_work
        {
            work.record_batch_rebuild();
        }
    }

    pub(in crate::scene_paint) fn draw(
        &self,
        target: &QuadPipelineTarget,
        pass: &mut wgpu::RenderPass<'_>,
        range: std::ops::Range<u32>,
        scissor: PhysicalRect,
        motion: &wgpu::BindGroup,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        if range.start >= range.end {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, target.instances.buffer().slice(..));
        pass.set_bind_group(1, motion, &[]);
        pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
        let start = range.start as usize;
        let end = range.end as usize;
        let mut index = start;
        while index < end {
            let url = target.pending_urls.get(index).and_then(Option::as_deref);
            let material = target
                .pending_materials
                .get(index)
                .copied()
                .unwrap_or((0, 0, false));
            let batch_start = index;
            index += 1;
            while index < end
                && target.pending_urls.get(index).and_then(Option::as_deref) == url
                && target
                    .pending_materials
                    .get(index)
                    .copied()
                    .unwrap_or((0, 0, false))
                    == material
            {
                index += 1;
            }
            let bind_group = url
                .and_then(|key| target.url_bind_groups.get(key))
                .or(target.fallback_bind_group.as_ref())
                .expect("quad url bind groups must be rebuilt in upload");
            let bg = self
                .material_refs
                .get(&material.0)
                .and_then(nana_ui_core::MaterialRef::upgrade);
            let border = self
                .material_refs
                .get(&material.1)
                .and_then(nana_ui_core::MaterialRef::upgrade);
            let key = (
                bg.as_ref().map_or(0, |m| m.program().key()),
                border.as_ref().map_or(0, |m| m.program().key()),
                material.2,
            );
            let binding = self
                .material_bindings
                .get(&material.0)
                .or_else(|| self.material_bindings.get(&material.1));
            // Two material instances use separate parameter/texture groups.
            if let (Some(pipeline), Some(binding), true) = (
                self.material_pipelines.get(&key).and_then(Option::as_ref),
                binding,
                self.admitted(key.0, key.1),
            ) {
                // The batch's area in device pixels, at most its scissor.
                let scale = f64::from(target.grid_scale);
                let area: f64 = target.instances.pending()[batch_start..index]
                    .iter()
                    .map(|q| f64::from(q.size[0]) * f64::from(q.size[1]) * scale * scale)
                    .sum();
                let pixels =
                    (area as u64).min(u64::from(scissor.width) * u64::from(scissor.height));
                for program in [key.0, key.1] {
                    if program != 0 {
                        self.material_device.charge(program, pixels);
                    }
                }
                pass.set_pipeline(pipeline);
                pass.set_bind_group(2, &binding.group, &[]);
                if let Some(border) = self
                    .material_bindings
                    .get(&material.1)
                    .or_else(|| self.material_bindings.get(&material.0))
                {
                    pass.set_bind_group(3, &border.group, &[]);
                }
            } else {
                pass.set_pipeline(&self.pipeline);
            }
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..6, batch_start as u32..index as u32);
            if let Some(work) = gpu_work {
                work.record_draw_batch();
                work.record_draw_call();
            }
        }
    }
}

pub(in crate::scene_paint) struct QuadPipelineTarget {
    pub(super) uniforms: ShadowUniform<{ std::mem::size_of::<Uniforms>() }>,
    pub(super) paint: RetainedBuffer<GpuQuadPaint>,
    pub(super) paint_stops: RetainedBuffer<f32>,
    pub(super) paint_rows: RetainedBuffer<[f32; 4]>,
    pub(super) fragments: RetainedBuffer<GpuQuadFragment>,
    pub(super) fallback_bind_group: Option<wgpu::BindGroup>,
    pub(super) url_bind_groups: HashMap<String, wgpu::BindGroup>,
    /// The generation of the paint tables those bind groups name.
    pub(super) bound_paint: u64,
    /// Keeps the shrink window it shares with `paint`.
    pub(super) instances: RetainedBuffer<SolidInstance>,
    binding_generation: u64,
    pub(super) paint_intern: HashMap<PaintInternKey, u32>,
    pub(super) fragment_intern: HashMap<QuadFragmentKey, u32>,
    pub(super) pending_urls: Vec<Option<String>>,
    pub(super) pending_materials: Vec<(u64, u64, bool)>,
    pub(super) last_surface_paint_index: u32,
    pub(super) instance_arena: SpanArena,
    pub(super) paint_arena: SpanArena,
    pub(super) paint_stop_arena: SpanArena,
    pub(super) paint_row_arena: SpanArena,
    pub(super) static_paint_end: u32,
    pub(super) fragment_arena: SpanArena,
    pub(super) static_fragment_end: u32,
    pub(super) stage: QuadStage,
    scratch_paint_headers: Vec<GpuQuadPaint>,
    scratch_paint_stops: Vec<f32>,
    scratch_paint_rows: Vec<[f32; 4]>,
    pub(super) urls_dirty: bool,
    pub(super) motion_ids: (u32, u32),
    pub(super) bounds_motion_id: u32,
    pub(super) motion_origin: [f32; 2],
    /// Whether the groups open around the next quad leave room for its own
    /// filter on the ancestor chain (Issue #324); set per primitive.
    pub(super) filter_room: bool,
    /// Physical px per logical px this frame: the grid a translated quad's
    /// position is put on (`clip::on_grid`).
    pub(super) grid_scale: f32,
    /// The scene's corner curve exponent, set each frame before upload.
    pub(super) corner_exponent: f32,
}

impl QuadPipelineTarget {
    /// The scene's corner curve exponent, for the corners and clips of the
    /// quads pushed this frame.
    pub(in crate::scene_paint) fn set_corner_exponent(&mut self, exponent: f32) {
        self.corner_exponent = exponent;
    }

    pub(in crate::scene_paint) fn begin_frame(&mut self, scale: f32) {
        self.grid_scale = scale;
        self.instances.begin_frame();
        self.paint.begin_frame();
        self.paint_stops.begin_frame();
        self.paint_rows.begin_frame();
        self.fragments.begin_frame();
        self.paint.push(GpuQuadPaint::zeroed());
        self.paint_intern.clear();
        self.fragment_intern.clear();
        self.pending_urls.clear();
        self.pending_materials.clear();
        self.last_surface_paint_index = 0;
        self.instance_arena.reset();
        self.paint_arena.reset();
        self.paint_stop_arena.reset();
        self.paint_row_arena.reset();
        self.fragment_arena.reset();
        self.static_paint_end = 1;
        self.static_fragment_end = 0;
        self.stage.active = false;
        self.stage.instances.clear();
        self.stage.urls.clear();
        self.stage.materials.clear();
        self.stage.paints.clear();
        self.stage.paint_intern.clear();
        self.stage.fragments.clear();
        self.stage.fragment_intern.clear();
        self.stage.paint_rows.clear();
        self.urls_dirty = true;
        self.motion_ids = (0, 0);
        self.bounds_motion_id = 0;
        self.motion_origin = [0.0, 0.0];
        self.filter_room = true;
    }

    pub(in crate::scene_paint) fn finish_cold_build(&mut self) {
        self.instance_arena.reset();
        self.paint_arena.reset();
        self.paint_stop_arena.reset();
        self.paint_row_arena.reset();
        self.fragment_arena.reset();
        self.static_paint_end = self.paint.len() as u32;
        self.static_fragment_end = self.fragments.len() as u32;
        self.urls_dirty = true;
    }

    pub(in crate::scene_paint) fn begin_stage(&mut self) {
        self.stage.active = true;
        self.stage.instances.clear();
        self.stage.urls.clear();
        self.stage.materials.clear();
        self.stage.paints.clear();
        self.stage.paint_intern.clear();
        self.stage.fragments.clear();
        self.stage.fragment_intern.clear();
        self.stage.paint_rows.clear();
        self.last_surface_paint_index = 0;
    }

    pub(in crate::scene_paint) fn commit_stage(&mut self, prev: QuadBucketSpan) -> QuadBucketSpan {
        self.stage.active = false;
        self.scratch_paint_stops.clear();
        self.scratch_paint_rows.clear();
        self.scratch_paint_headers.clear();
        for paint in &self.stage.paints {
            self.scratch_paint_headers.push(push_gpu_paint(
                paint,
                &mut self.scratch_paint_stops,
                &mut self.scratch_paint_rows,
            ));
        }
        let paint_row_span = self.paint_row_arena.commit(
            self.paint_rows.pending_mut(),
            [0.0; 4],
            prev.paint_rows,
            &self.scratch_paint_rows,
        );
        let paint_stop_span = self.paint_stop_arena.commit(
            self.paint_stops.pending_mut(),
            0.0,
            prev.paint_stops,
            &self.scratch_paint_stops,
        );
        for paint in &mut self.scratch_paint_headers {
            if paint.flags & PAINT_PRESENTATION_MASK != 0 {
                let mask_start = paint.url_tex_index >> 3;
                paint.url_tex_index =
                    (paint.url_tex_index & 7) | ((paint_row_span.start + mask_start) << 3);
            }
            let polygon_count = paint.polygon_count & 0x0f;
            if polygon_count >= 3 {
                let polygon_start = paint.polygon_count >> 4;
                paint.polygon_count = ((paint_row_span.start + polygon_start) << 4) | polygon_count;
            }
            if paint.grad_stop_count != 0 {
                paint.grad_stop_start = (paint.grad_stop_start & 0x7fff_ffff)
                    + paint_stop_span.start
                    | (paint.grad_stop_start & 0x8000_0000);
            }
            if paint.mask_stop_count != 0 {
                paint.mask_stop_start = (paint.mask_stop_start & 0x7fff_ffff)
                    + paint_stop_span.start
                    | (paint.mask_stop_start & 0x8000_0000);
            }
        }
        let paint_span = self.paint_arena.commit(
            self.paint.pending_mut(),
            GpuQuadPaint::zeroed(),
            prev.paint,
            &self.scratch_paint_headers,
        );
        let fragment_span = self.fragment_arena.commit(
            self.fragments.pending_mut(),
            GpuQuadFragment::zeroed(),
            prev.fragments,
            &self.stage.fragments,
        );
        for inst in &mut self.stage.instances {
            if (inst.snap_paint[1] & STAGE_PAINT_BIT) != 0 {
                inst.snap_paint[1] = paint_span.start + (inst.snap_paint[1] & !STAGE_PAINT_BIT);
            }
            if (inst.fragment_index & STAGE_FRAGMENT_BIT) != 0 {
                inst.fragment_index =
                    fragment_span.start + (inst.fragment_index & !STAGE_FRAGMENT_BIT);
            }
        }
        let had_prev_urls = prev.instances.range().any(|idx| {
            self.pending_urls
                .get(idx as usize)
                .is_some_and(Option::is_some)
        });
        let has_new_urls = self.stage.urls.iter().any(Option::is_some);
        if had_prev_urls || has_new_urls {
            self.urls_dirty = true;
        }
        let inst_span = self.instance_arena.commit(
            self.instances.pending_mut(),
            SolidInstance::zeroed(),
            prev.instances,
            &self.stage.instances,
        );
        let new_len = self.instances.len();
        if self.pending_urls.len() < new_len {
            self.pending_urls.resize(new_len, None);
            self.pending_materials.resize(new_len, (0, 0, false));
        }
        let start = inst_span.start as usize;
        let end = start + inst_span.cap as usize;
        if !prev.instances.is_empty()
            && (prev.instances.start != inst_span.start || inst_span.is_empty())
        {
            for idx in prev.instances.range() {
                if let Some(slot) = self.pending_urls.get_mut(idx as usize) {
                    *slot = None;
                }
                if let Some(slot) = self.pending_materials.get_mut(idx as usize) {
                    *slot = (0, 0, false);
                }
            }
        }
        let copy_len = self.stage.urls.len();
        for (dst, src) in self.pending_urls[start..start + copy_len]
            .iter_mut()
            .zip(self.stage.urls.drain(..))
        {
            *dst = src;
        }
        self.pending_urls[start + copy_len..end].fill(None);
        if self.stage.materials.len() < copy_len {
            self.stage.materials.resize(copy_len, (0, 0, false));
        }
        self.pending_materials[start..start + copy_len]
            .copy_from_slice(&self.stage.materials[..copy_len]);
        self.pending_materials[start + copy_len..end].fill((0, 0, false));
        self.stage.instances.clear();
        self.stage.materials.clear();
        self.stage.paints.clear();
        self.stage.paint_intern.clear();
        self.stage.fragments.clear();
        self.stage.fragment_intern.clear();
        self.stage.paint_rows.clear();
        self.last_surface_paint_index = remap_stage_paint(
            self.last_surface_paint_index,
            QuadBucketSpan {
                instances: inst_span,
                paint: paint_span,
                paint_stops: paint_stop_span,
                paint_rows: paint_row_span,
                fragments: fragment_span,
            },
        );
        QuadBucketSpan {
            instances: inst_span,
            paint: paint_span,
            paint_stops: paint_stop_span,
            paint_rows: paint_row_span,
            fragments: fragment_span,
        }
    }

    pub(in crate::scene_paint) fn release_bucket(&mut self, span: QuadBucketSpan) {
        if !span.instances.is_empty() {
            for idx in span.instances.range() {
                if let Some(slot) = self.pending_urls.get_mut(idx as usize)
                    && slot.take().is_some()
                {
                    self.urls_dirty = true;
                }
                if let Some(slot) = self.pending_materials.get_mut(idx as usize) {
                    *slot = (0, 0, false);
                }
            }
            self.instance_arena.release(span.instances);
        }
        self.paint_arena.release(span.paint);
        self.paint_stop_arena.release(span.paint_stops);
        self.paint_row_arena.release(span.paint_rows);
        self.fragment_arena.release(span.fragments);
    }

    pub(in crate::scene_paint) fn needs_compact(&self) -> bool {
        self.instance_arena.needs_compact(self.instances.len())
            || self.paint_arena.needs_compact(self.paint.len())
            || self.paint_stop_arena.needs_compact(self.paint_stops.len())
            || self.paint_row_arena.needs_compact(self.paint_rows.len())
            || self.fragment_arena.needs_compact(self.fragments.len())
    }

    pub(super) fn current_instance_len(&self) -> usize {
        if self.stage.active {
            self.stage.instances.len()
        } else {
            self.instances.len()
        }
    }

    pub(super) fn intern_fragment_slot(&mut self, fragment: GpuQuadFragment) -> u32 {
        let bits = bytemuck::cast::<GpuQuadFragment, QuadFragmentKey>(fragment);
        if self.stage.active {
            if let Some(&idx) = self.fragment_intern.get(&bits)
                && idx < self.static_fragment_end
            {
                return idx;
            }
            if let Some(&local) = self.stage.fragment_intern.get(&bits) {
                return STAGE_FRAGMENT_BIT | local;
            }
            let local = self.stage.fragments.len() as u32;
            self.stage.fragments.push(fragment);
            self.stage.fragment_intern.insert(bits, local);
            STAGE_FRAGMENT_BIT | local
        } else {
            if let Some(&idx) = self.fragment_intern.get(&bits) {
                return idx;
            }
            let idx = self.fragments.pending().len() as u32;
            self.fragments.pending_mut().push(fragment);
            self.fragment_intern.insert(bits, idx);
            idx
        }
    }

    pub(super) fn intern_paint_slot(&mut self, paint: QuadPaintData) -> u32 {
        if self.stage.active {
            let bits = bytemuck::cast::<QuadPaintData, PaintInternKey>(paint);
            if let Some(&idx) = self.paint_intern.get(&bits)
                && idx < self.static_paint_end
            {
                return idx;
            }
            if let Some(&local_idx) = self.stage.paint_intern.get(&bits) {
                return STAGE_PAINT_BIT | local_idx;
            }
            let local_idx = self.stage.paints.len() as u32;
            self.stage.paints.push(paint);
            self.stage.paint_intern.insert(bits, local_idx);
            STAGE_PAINT_BIT | local_idx
        } else {
            solid::intern_paint(
                self.paint.pending_mut(),
                self.paint_stops.pending_mut(),
                self.paint_rows.pending_mut(),
                &mut self.paint_intern,
                paint,
            )
        }
    }

    pub(super) fn push_instance_row(&mut self, url: Option<String>, instance: SolidInstance) {
        if self.stage.active {
            self.stage.urls.push(url);
            self.stage.instances.push(instance);
        } else {
            self.pending_urls.push(url);
            self.instances.push(instance);
        }
    }

    pub(super) fn record_material(
        &mut self,
        material_index: usize,
        pair: (u64, u64, bool),
        masked: bool,
    ) {
        if self.stage.active {
            let len = self.stage.instances.len();
            self.stage.materials.resize(len, (0, 0, false));
            self.last_surface_paint_index = self
                .stage
                .instances
                .get(material_index)
                .map_or(0, |instance| instance.snap_paint[1]);
            if masked {
                self.stage.materials[material_index..].fill(pair);
            } else if let Some(slot) = self.stage.materials.get_mut(material_index) {
                *slot = pair;
            }
        } else {
            self.pending_materials
                .resize(self.instances.len(), (0, 0, false));
            self.last_surface_paint_index = self.paint_index_of(material_index as u32);
            if masked {
                self.pending_materials[material_index..].fill(pair);
            } else if let Some(slot) = self.pending_materials.get_mut(material_index) {
                *slot = pair;
            }
        }
    }

    /// GPU motion ids `(transform, opacity)` and the transform overlay pivot
    /// for the primitives pushed next.
    pub(in crate::scene_paint) fn set_motion(&mut self, ids: (u32, u32), origin: [f32; 2]) {
        self.motion_ids = ids;
        self.motion_origin = origin;
    }

    /// GPU `ClipRectValue` motion descriptor id driving live box bounds & radii
    /// for subsequent quads pushed on this node.
    pub(in crate::scene_paint) fn set_bounds_motion(&mut self, id: u32) {
        self.bounds_motion_id = id;
    }

    /// `filtering` groups composite a filter around the next quad. At
    /// [`nana_ui_core::ColorFilter::MAX_CHAIN_DEPTH`] its own filter is one
    /// layer too many and it draws unfiltered (Issue #324).
    pub(in crate::scene_paint) fn set_filtering_groups(&mut self, filtering: usize) {
        self.filter_room = filtering < nana_ui_core::ColorFilter::MAX_CHAIN_DEPTH;
    }

    /// Drop target-local URL bindings after the shared cache publishes a new
    /// image. Bind groups capture a texture view, so retaining them would keep
    /// a target sampling the fallback or a previous resource generation.
    ///
    /// The other thing they capture is the paint buffer: a replaced one is
    /// seen where they are built, by its generation, and takes the fallback
    /// with them.
    pub(in crate::scene_paint) fn invalidate_image_bindings(&mut self) {
        self.url_bind_groups.clear();
        self.urls_dirty = true;
    }

    /// The bind groups held for images by name.
    #[cfg(test)]
    pub(in crate::scene_paint) fn image_bindings(&self) -> Vec<wgpu::BindGroup> {
        self.url_bind_groups.values().cloned().collect()
    }

    pub(in crate::scene_paint) fn pending_len(&self) -> u32 {
        self.current_instance_len() as u32
    }

    pub(in crate::scene_paint) fn paint_index_of(&self, quad_index: u32) -> u32 {
        self.instances
            .pending()
            .get(quad_index as usize)
            .map_or(0, |instance| instance.snap_paint[1])
    }

    pub(in crate::scene_paint) const fn last_surface_paint_index(&self) -> u32 {
        self.last_surface_paint_index
    }

    pub(in crate::scene_paint) fn paint_buffer(&self) -> &wgpu::Buffer {
        self.paint.buffer()
    }

    pub(in crate::scene_paint) fn paint_stops_buffer(&self) -> &wgpu::Buffer {
        self.paint_stops.buffer()
    }

    /// Which allocation [`Self::paint_buffer`] is: what a binding built
    /// against it remembers. No other buffer in the process is ever given
    /// the same one, a rebuilt target's included.
    pub(in crate::scene_paint) fn paint_buffer_generation(&self) -> u64 {
        self.binding_generation
    }

    /// Bring each buffer to what a frame needing `instances` and the pending
    /// paint-table rows is given under `resize`. On a snap, the room the
    /// vectors beside each buffer hold past its new capacity goes with it.
    pub(super) fn resize_buffers(
        &mut self,
        device: &wgpu::Device,
        instances: usize,
        paint: usize,
        resize: Resize,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
    ) {
        if self.instances.resize(device, gpu_work, instances, resize) && resize == Resize::SnapToFit
        {
            let capacity = self.instances.capacity();
            self.pending_urls.shrink_to(capacity);
            self.pending_materials.shrink_to(capacity);
        }
        let paint_replaced = self.paint.resize(device, gpu_work, paint, resize);
        let paint_stops = self.paint_stops.len();
        let stops_replaced = self
            .paint_stops
            .resize(device, gpu_work, paint_stops, resize);
        let paint_rows = self.paint_rows.len();
        let rows_replaced = self.paint_rows.resize(device, gpu_work, paint_rows, resize);
        let fragments = self.fragments.len();
        let fragments_replaced = self.fragments.resize(device, gpu_work, fragments, resize);
        if paint_replaced || stops_replaced || rows_replaced || fragments_replaced {
            self.binding_generation = self.binding_generation.wrapping_add(1).max(1);
        }
        if paint_replaced && resize == Resize::SnapToFit {
            self.paint_intern.clear();
            self.paint_intern.shrink_to(self.paint.capacity());
        }
    }
}

mod border_image;
mod material;
mod paint_pack;
mod solid;

#[cfg(test)]
mod tests;

use border_image::{prepare_border_image_tiles, seal_border_image_seams};
pub(in crate::scene_paint) use paint_pack::url_dest_rect;
use paint_pack::{
    GpuQuadPaint, PaintInternKey, QuadPaintData, image_device_scale, pack_layer, pack_shared,
    packed_mask_url, push_gpu_paint, surface_paint_layers, url_dest_for_uv,
};
#[cfg(test)]
use solid::SOLID_ATTRIBUTES;
#[cfg(feature = "runtime-wgsl")]
use solid::try_solid_pipeline;
use solid::{
    GpuQuadFragment, QuadFragmentKey, SolidInstance, apply_presentation_masks, collect_shadows,
    pack_border_styles, push_solid_instance, resolved_instance_border, shadow_only_paint,
    try_cached_solid_pipeline,
};
