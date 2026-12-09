use std::collections::{HashMap, HashSet};

use bytemuck::{Pod, Zeroable};
use nana_gpu::{__framework, LogicalBinding, LogicalBindingType, ResourceTable, ShaderStage};
use nana_ui_core::{
    BackgroundImage, BackgroundImageFit, BackgroundRepeat, BorderImageSpec, BorderImageTile,
    CssGradient, GradientStop, LengthSpec, LinearGradient, MAX_BACKGROUND_LAYERS, MaskImage,
};
use nana_ui_runtime::scene_contract::ComponentElevation;
use nana_ui_scene::QuadSurfacePaint;

use super::{
    clip::LogicalRect,
    color::{orthographic, pack_linear, pack_paint_color},
    retained_buffer::RetainedBuffer,
    url_texture_cache::{Demand, LayerDemand, UrlTextureCache, cache_key},
    util::{BufferKind, CapacityPolicy, Realloc, Resize, ShadowUniform, Slack},
};
use crate::PhysicalRect;

/// The quad program, joined from its files.
#[cfg(any(test, feature = "runtime-wgsl"))]
pub(super) fn quad_shader() -> String {
    super::wgsl::joined(&[
        super::wgsl::MOTION,
        super::wgsl::COLOR,
        super::wgsl::QUAD,
        super::wgsl::VERTEX,
        super::wgsl::QUAD_PAINT_DATA,
        super::wgsl::QUAD_PAINT,
        super::wgsl::QUAD_SOLID,
    ])
}

const INITIAL_INSTANCES: usize = 256;
const INITIAL_PAINT_CAPACITY: usize = 16;
const INSTANCES: BufferKind = BufferKind::vertex(
    "nana-ui.scene.quad.instances",
    std::mem::size_of::<SolidInstance>() as u64,
);
const PAINT: BufferKind = BufferKind::storage(
    "nana-ui.scene.quad.paint",
    std::mem::size_of::<QuadPaintData>() as u64,
);
/// Both buffers share one shrink window, counted while either is at least
/// four times its fit. When it elapses both are snapped to their fit, the
/// one inside its slack included.
const INSTANCE_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_INSTANCES,
    slack: Slack::AtLeast(4),
};
const PAINT_CAPACITY: CapacityPolicy = CapacityPolicy {
    floor: INITIAL_PAINT_CAPACITY,
    slack: Slack::AtLeast(4),
};
const PAINT_GRADIENT: u32 = 1;
const PAINT_MASK: u32 = 2;
const PAINT_URL: u32 = 4;
const PAINT_FILTER: u32 = 8;
const PAINT_POLYGON: u32 = 16;
const PAINT_RADIAL: u32 = 32;
const PAINT_MASK_RADIAL: u32 = 64;
const PAINT_SHADOW_INSET: u32 = 128;
const PAINT_MASK_URL: u32 = 256;
/// The URL binding contains generated linear-premultiplied data rather than
/// a decoded straight-alpha sRGB image. Border-image gradients use this bit so
/// the fragment path does not multiply alpha a second time.
const PAINT_URL_PREMULT: u32 = 512;
/// The gradient stops are premultiplied sRGB, interpolated as a browser
/// blends plain sRGB colours and decoded once in the shader.
const PAINT_GRADIENT_SRGB: u32 = 1024;
const PAINT_SHADOW_SOLID: u32 = 2048;
const QUAD_VERTEX_FRAGMENT: &[ShaderStage] = &[ShaderStage::Vertex, ShaderStage::Fragment];
const QUAD_FRAGMENT: &[ShaderStage] = &[ShaderStage::Fragment];
/// What the precompiled quad stages must have been compiled from: the
/// program, its resource layout key, and the instance attributes its vertex
/// stage reads.
#[cfg(test)]
pub(super) fn precompiled_inputs() -> (String, u64, usize) {
    (quad_shader(), quad_layout_key(), SOLID_ATTRIBUTES.len())
}

fn quad_layout_key() -> u64 {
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
    ])
    .expect("quad table")
    .layout_key()
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct SolidInstance {
    color: [f32; 4],
    position: [f32; 2],
    size: [f32; 2],
    border_color: [f32; 4],
    border_radius: [f32; 4],
    border_widths: [f32; 4],
    shadow_color: [f32; 4],
    shadow_offset: [f32; 2],
    shadow_blur_radius: f32,
    /// Outline width plus the spread, negated for an inset shadow.
    shadow_spread_radius: f32,
    /// Scene-space pivot of the GPU transform overlay.
    motion_origin: [f32; 2],
    /// Pixel snap and transform id in `[0]` (with inset shadow bit in the high
    /// half), and the `QuadPaintData` slot index in `[1]` (`0` = plain quad).
    snap_paint: [u32; 2],
    affine_abcd: [f32; 4],
    affine_ef: [f32; 4],
    clip_rect: [f32; 4],
    clip_inv_abcd: [f32; 4],
    clip_inv_ef: [f32; 3],
}

const _: () = assert!(std::mem::size_of::<SolidInstance>() == 204);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct QuadPaintData {
    flags: u32,
    grad_angle: f32,
    grad_stop_count: u32,
    mask_stop_count: u32,
    mask_angle: f32,
    polygon_count: u32,
    url_tex_index: u32,
    url_fit: u32,
    filter_b: f32,
    filter_s: f32,
    filter_c: f32,
    filter_hue: f32,
    grad_stops0: [f32; 4],
    grad_stops1: [f32; 4],
    grad_stops2: [f32; 4],
    grad_stops3: [f32; 4],
    grad_pos: [f32; 4],
    grad_pos2: [f32; 4],
    // The mask stops' alpha, which is all a gradient mask reads.
    mask_alpha: [f32; 4],
    mask_alpha2: [f32; 4],
    mask_pos: [f32; 4],
    poly0: [f32; 4],
    poly1: [f32; 4],
    poly2: [f32; 4],
    poly3: [f32; 4],
    grad_stops4: [f32; 4],
    grad_stops5: [f32; 4],
    grad_stops6: [f32; 4],
    grad_stops7: [f32; 4],
    mask_pos2: [f32; 4],
    grad_center_x: f32,
    grad_center_y: f32,
    grad_radial_shape: u32,
    clip_motion_id: u32,
    mask_center_x: f32,
    mask_center_y: f32,
    mask_radial_shape: u32,
    _pad_tail1: u32,
    url_dest: [f32; 4],
    outline_width: f32,
    border_styles: u32,
    filter_invert: f32,
    filter_opacity: f32,
    outline_color: [f32; 4],
    border_color_right: [f32; 4],
    border_color_bottom: [f32; 4],
    border_color_left: [f32; 4],
    presentation0: [f32; 4],
    presentation1: [f32; 4],
    target0: [f32; 4],
    target1: [f32; 4],
    url_src_uv: [f32; 4],
}

type PaintInternKey = [u32; 136];
const _: () = assert!(std::mem::size_of::<QuadPaintData>() == 544);
const _: () = assert!(std::mem::align_of::<QuadPaintData>() == 4);
const _: () =
    assert!(std::mem::size_of::<PaintInternKey>() == std::mem::size_of::<QuadPaintData>());

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct Uniforms {
    transform: [f32; 16],
    scale: f32,
    /// The scene's corner curve exponent ([`nana_ui_core::CornerShape::exponent`]).
    corner_exponent: f32,
    _padding: [f32; 2],
}

pub(super) struct QuadPipeline {
    material_device: std::sync::Arc<super::material::MaterialDevice>,
    /// See [`super::SceneWgpuPainter::set_material_waker`].
    material_waker: Option<super::material::MaterialWaker>,
    material_bindings: HashMap<u64, std::sync::Arc<super::material::MaterialBinding>>,
    material_refs: HashMap<u64, std::sync::Weak<nana_ui_core::MaterialInstance>>,
    material_pipelines: HashMap<(u64, u64, bool), Option<wgpu::RenderPipeline>>,
    format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    bind_layout: wgpu::BindGroupLayout,
    url_view: wgpu::TextureView,
    url_sampler: wgpu::Sampler,
    url_sampler_nearest: wgpu::Sampler,
    motion_layout: wgpu::BindGroupLayout,
}

impl QuadPipeline {
    #[cfg(test)]
    pub(super) fn cached_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.pipeline
    }
    #[cfg(test)]
    pub(super) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self::try_new_with_policy(device, format, None, false).expect("quad test pipeline")
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub(super) fn new_with_policy(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        policy: Option<&nana_gpu::GpuDeviceState>,
        precompiled: bool,
    ) -> Self {
        Self::try_new_with_policy(device, format, policy, precompiled).expect("quad test pipeline")
    }

    /// `precompiled`: the device runs [`super::precompiled`] stages, which
    /// spare it compiling the family's WGSL when they are still current.
    pub(super) fn try_new_with_policy(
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

    fn prepare_material_pipeline(
        &mut self,
        device: &wgpu::Device,
        background: Option<&nana_ui_core::MaterialRef>,
        border: Option<&nana_ui_core::MaterialRef>,
        masked: bool,
    ) {
        let bg = background.map_or(0, |m| m.program().key());
        let br = border.map_or(0, |m| m.program().key());
        // A refused program is never compiled, and nothing is cached for it,
        // so it compiles once the host admits it again.
        if !self.admitted(bg, br) {
            return;
        }
        let key = (bg, br, masked);
        if self.material_pipelines.contains_key(&key) {
            return;
        }
        let background = background.map(|m| std::sync::Arc::clone(m.program()));
        let border = border.map(|m| std::sync::Arc::clone(m.program()));
        let programs = background.iter().chain(&border).collect::<Vec<_>>();
        #[cfg(feature = "runtime-wgsl")]
        let built = {
            let layouts = [
                self.bind_layout.clone(),
                self.motion_layout.clone(),
                self.material_device.layout.clone(),
            ];
            let (worker, format) = (device.clone(), self.format);
            let (background, border) = (background.clone(), border.clone());
            self.material_device.pipeline((if masked{21}else{1}, format, 1, bg, br), &programs, device, self.material_waker.as_ref(), move || {
                let device = worker;
                if background.as_ref().is_some_and(|m| m.source.len()>65536) || border.as_ref().is_some_and(|m| m.source.len()>65536) { return None; }
                let mut source = quad_shader();
                if let Some(material) = background.as_ref().filter(|_|!masked) {
                    let author = super::material::program_source(material, "nm_bg_", 2)?;
                    source.push_str(&author);
                    source = source.replace("var mixed_color: vec4<f32> = compose_quad_fill(input.color, local_uv, paint);", "var mixed_color: vec4<f32> = compose_quad_fill(input.color, local_uv, paint); let nm_bg = nm_bg_material(nm_bg_MaterialInput((input.local_pos - input.pos) / globals.scale, local_uv, input.scale / globals.scale, vec2<f32>(0.), vec4<f32>(mixed_color.rgb / max(mixed_color.a, 0.00001), 1.), 1., vec2<f32>(0.), input.scale / globals.scale)); mixed_color = vec4<f32>(nm_bg.rgb * clamp(nm_bg.a, 0., 1.), clamp(nm_bg.a, 0., 1.)) * mixed_color.a;");
                }
                if let Some(material) = border.as_ref().filter(|_|!masked) {
                    let author = super::material::program_source(material, "nm_br_", 3)?;
                    source.push_str(&author);
                    source = source.replace("var cover = clamp(0.5 + inner_dist, 0.0, 1.0);", "let nm_br = nm_br_material(nm_br_MaterialInput((input.local_pos - input.pos) / globals.scale, local_uv, input.scale / globals.scale, vec2<f32>(0.), vec4<f32>(edge_color.rgb / max(edge_color.a, 0.00001), 1.), 1., vec2<f32>(0.), input.scale / globals.scale)); edge_color = vec4<f32>(nm_br.rgb * clamp(nm_br.a, 0., 1.), clamp(nm_br.a, 0., 1.)) * edge_color.a; var cover = clamp(0.5 + inner_dist, 0.0, 1.0);");
                }
                if masked {
                    let mut expression=String::from("1.");
                    for (i,m) in [&background,&border].into_iter().enumerate() {
                        if let Some(m)=m {
                            let prefix=format!("nm_mask{i}_");
                            source.push_str(&super::material::program_source(m,&prefix,2+i as u32)?);
                            expression.push_str(&format!(" * clamp(nm_mask{i}_material(nm_mask{i}_MaterialInput(select(mask_local,mask_local-paint.target{i}.xy,paint.presentation{i}.y>0.),select(local_uv,(mask_local-paint.target{i}.xy)/max(paint.target{i}.zw,vec2<f32>(1.)),paint.presentation{i}.y>0.),select(input.scale/globals.scale,paint.target{i}.zw,paint.presentation{i}.y>0.),local_uv,vec4<f32>(1.),paint.presentation{i}.x,mask_local-paint.target{i}.xy,paint.target{i}.zw)).a,0.,1.)"));
                        }
                    }
                    source=source.replace("let paint = paint_buffer.items[input.paint_index];",&format!("let paint = paint_buffer.items[input.paint_index]; let mask_local=(input.local_pos-input.pos)/globals.scale; let local_uv=(input.local_pos-input.pos)/max(input.scale,vec2<f32>(0.0001)); let presentation_mask={expression};"));
                    // The original shader also declares local_uv; keep one declaration.
                    source=source.replace("    let local_uv = (input.local_pos - input.pos) / max(input.scale, vec2(0.0001));","");
                    source=source.replace("return quad_color * fade;","return quad_color * fade * presentation_mask;")
                        .replace("under * shadow_alpha * polygon_cover) * fade;","under * shadow_alpha * polygon_cover) * fade * presentation_mask;");
                }
                // Keep both resource groups in the adapter layout, even when a
                // material only uses one slot; bind a live instance to the other.
                let [bind, motion, material] = &layouts;
                let layout=device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label:Some("surface material"), bind_group_layouts:&[Some(bind), Some(motion), Some(material), Some(material)], immediate_size:0 });
                let program = super::wgsl::Program::material("surface material", source);
                try_solid_pipeline(&device, &program, &layout, format).ok()
            })
        };
        #[cfg(not(feature = "runtime-wgsl"))]
        let built = self.material_device.pipeline(
            (if masked { 21 } else { 1 }, self.format, 1, bg, br),
            &programs,
            device,
            self.material_waker.as_ref(),
            || None,
        );
        // Still compiling: paint natively and ask again next frame.
        if let super::material::MaterialPipeline::Ready(pipeline) = built {
            self.material_pipelines.insert(key, pipeline);
        }
    }

    pub(super) fn set_material_waker(&mut self, wake: super::material::MaterialWaker) {
        self.material_waker = Some(wake);
    }

    /// Whether the host's material policy lets both programs (0: none) run.
    fn admitted(&self, background: u64, border: u64) -> bool {
        [background, border]
            .into_iter()
            .all(|program| program == 0 || self.material_device.admit(program))
    }

    pub(super) fn new_target(&self, device: &wgpu::Device) -> QuadPipelineTarget {
        let uniforms = ShadowUniform::new(device, "nana.target.quad.uniforms");
        let paint = RetainedBuffer::new(device, PAINT, PAINT_CAPACITY, Realloc::Recorded);
        let instances =
            RetainedBuffer::new(device, INSTANCES, INSTANCE_CAPACITY, Realloc::Recorded);
        let fallback_bind_group = Some(self.create_url_bind_group_with(
            device,
            uniforms.buffer(),
            paint.buffer(),
            &self.url_view,
            &self.url_sampler,
        ));
        QuadPipelineTarget {
            uniforms,
            bound_paint: paint.generation(),
            paint,
            fallback_bind_group,
            url_bind_groups: HashMap::new(),
            instances,
            paint_intern: HashMap::new(),
            pending_urls: Vec::new(),
            pending_materials: Vec::new(),
            last_surface_paint_index: 0,
            motion_ids: (0, 0),
            bounds_motion_id: 0,
            motion_origin: [0.0, 0.0],
            filter_room: true,
            grid_scale: 1.0,
            corner_exponent: 2.0,
        }
    }

    fn prune_materials(&mut self) {
        if self.material_refs.is_empty()
            && self.material_bindings.is_empty()
            && self.material_pipelines.is_empty()
        {
            return;
        }
        let before = self.material_refs.len();
        self.material_refs
            .retain(|_, value| value.strong_count() > 0);
        self.material_bindings
            .retain(|key, _| self.material_refs.contains_key(key));
        let programs: HashSet<_> = self
            .material_refs
            .values()
            .filter_map(nana_ui_core::MaterialRef::upgrade)
            .map(|m| m.program().key())
            .collect();
        self.material_pipelines.retain(|(a, b, _), _| {
            (*a == 0 || programs.contains(a)) && (*b == 0 || programs.contains(b))
        });
        if self.material_refs.len() < before {
            self.material_device.trim();
        }
    }

    pub(super) fn motion_layout(&self) -> &wgpu::BindGroupLayout {
        &self.motion_layout
    }

    /// Drop bindings to URL textures `url_cache` no longer retains, and prune
    /// dead material bindings after this frame's quads have bound any shared
    /// textures; run after the painter trims `url_cache`.
    pub(super) fn finish_frame(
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
    pub(super) fn push(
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
    pub(super) fn push_with_work(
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
        let index = target.instances.len() as u32;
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
        let material_index = target.instances.len();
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
        target
            .pending_materials
            .resize(target.instances.len(), (0, 0, false));
        target.last_surface_paint_index = target.paint_index_of(material_index as u32);
        if masked {
            target.pending_materials[material_index..].fill(pair);
        } else if let Some(slot) = target.pending_materials.get_mut(material_index) {
            *slot = pair;
        }
        Some(index)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn upload(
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
        // The instance buffer keeps the shrink window the two share.
        if target.instances.is_empty() {
            // A target drawing no quad is fitted as one needing no row of
            // either buffer, whatever paint rows are still pending.
            if target.instances.tick_idle(target.paint.above_floor()) {
                target.resize_buffers(device, 0, 0, Resize::SnapToFit, gpu_work);
                self.rebuild_url_bind_groups(target, device, url_cache);
            }
            return;
        }
        let (instances, paint) = (target.instances.len(), target.paint.len());
        let resize = if target.instances.tick_shrink(target.paint.oversized()) {
            Resize::SnapToFit
        } else {
            Resize::GrowOnly
        };
        target.resize_buffers(device, instances, paint, resize, gpu_work);
        target.instances.upload(queue, gpu_work);
        target.paint.upload(queue, gpu_work);
        self.rebuild_url_bind_groups(target, device, url_cache);
        if let Some(work) = gpu_work {
            work.record_batch_rebuild();
        }
    }

    fn rebuild_url_bind_groups(
        &self,
        target: &mut QuadPipelineTarget,
        device: &wgpu::Device,
        url_cache: &UrlTextureCache,
    ) {
        // Every image bind group names the paint buffer, so none outlives it.
        let paint = target.paint.generation();
        if target.bound_paint != paint {
            target.bound_paint = paint;
            target.fallback_bind_group = None;
            target.url_bind_groups.clear();
        }
        if target.fallback_bind_group.is_none() {
            target.fallback_bind_group =
                Some(self.create_url_bind_group(target, device, url_cache, None));
        }
        for url in target.pending_urls.iter().flatten() {
            if target.url_bind_groups.contains_key(url.as_str()) {
                continue;
            }
            let bind_group =
                self.create_url_bind_group(target, device, url_cache, Some(url.as_str()));
            target.url_bind_groups.insert(url.clone(), bind_group);
        }
    }

    fn create_url_bind_group(
        &self,
        target: &QuadPipelineTarget,
        device: &wgpu::Device,
        url_cache: &UrlTextureCache,
        url: Option<&str>,
    ) -> wgpu::BindGroup {
        let url_view = url
            .and_then(|key| url_cache.get(key))
            .and_then(|cached| cached.as_ref())
            .map(|cached| &cached.view)
            .unwrap_or(&self.url_view);
        let sampler = if url.is_some_and(super::url_texture_cache::is_nearest_key) {
            &self.url_sampler_nearest
        } else {
            &self.url_sampler
        };
        self.create_url_bind_group_with(
            device,
            target.uniforms.buffer(),
            target.paint.buffer(),
            url_view,
            sampler,
        )
    }

    fn create_url_bind_group_with(
        &self,
        device: &wgpu::Device,
        uniforms: &wgpu::Buffer,
        paint_buffer: &wgpu::Buffer,
        url_view: &wgpu::TextureView,
        url_sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nana-ui.scene.quad.bind_group"),
            layout: &self.bind_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: paint_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(url_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(url_sampler),
                },
            ],
        })
    }

    pub(super) fn draw(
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

/// Device px per logical px along an image's own x and y axes: the scale
/// factor times the length of each transformed axis. A perspective term is
/// left out; it only foreshortens part of the quad.
fn image_device_scale(affine: [f32; 6], scale_factor: f32) -> [f32; 2] {
    let axis = |x: f32, y: f32| {
        let length = x.hypot(y) * scale_factor;
        if length.is_finite() && length > 0.0 {
            length
        } else {
            scale_factor
        }
    };
    [axis(affine[0], affine[1]), axis(affine[2], affine[3])]
}

fn collect_shadows(
    primary: Option<ComponentElevation>,
    surface: &QuadSurfacePaint,
) -> Vec<ComponentElevation> {
    let mut shadows = Vec::new();
    if let Some(shadow) = primary {
        shadows.push(shadow);
    }
    shadows.extend(surface.extra_shadows.iter().copied());
    shadows.truncate(nana_ui_core::MAX_BOX_SHADOWS);
    shadows
}

/// A blurred outer shadow thinner than its blur never reaches full strength:
/// a Gaussian over a strip `t` wide peaks at `erf(t / (√2·blur))`, as the
/// Path shadow fades it.
fn shadow_peak(size: [f32; 2], shadow: &ComponentElevation) -> f32 {
    if shadow.inset || shadow.blur_radius <= 0.0 {
        return 1.0;
    }
    let t = (size[0].min(size[1]) + shadow.spread_radius * 2.0).max(0.0);
    let x = t / (std::f32::consts::SQRT_2 * shadow.blur_radius);
    // erf(x) for x >= 0, to 5e-4 (Abramowitz and Stegun 7.1.27).
    1.0 - (1.0 + x * (0.278_393 + x * (0.230_389 + x * (0.000_972 + x * 0.078_108)))).powi(-4)
}

fn shadow_only_paint(inset: bool, solid: bool) -> QuadPaintData {
    let mut paint = QuadPaintData::default();
    if solid {
        paint.flags |= PAINT_SHADOW_SOLID;
    }
    if inset {
        paint.flags |= PAINT_SHADOW_INSET;
    }
    paint
}

fn apply_presentation_masks(
    paint: &mut QuadPaintData,
    masks: &[nana_ui_core::PresentationMaskSample],
) {
    for (i, sample) in masks.iter().take(2).enumerate() {
        let params = [
            sample.progress,
            f32::from(sample.mask.space == nana_ui_core::PresentationMaskSpace::Target),
            0.0,
            0.0,
        ];
        let target_rect = [
            sample.target.x,
            sample.target.y,
            sample.target.width,
            sample.target.height,
        ];
        if i == 0 {
            paint.presentation0 = params;
            paint.target0 = target_rect;
        } else {
            paint.presentation1 = params;
            paint.target1 = target_rect;
        }
    }
}

fn intern_paint(
    pending_paint: &mut Vec<QuadPaintData>,
    paint_intern: &mut HashMap<PaintInternKey, u32>,
    paint: QuadPaintData,
) -> u32 {
    if pending_paint.is_empty() {
        pending_paint.push(QuadPaintData::zeroed());
    }
    match paint_intern.entry(bytemuck::cast(paint)) {
        std::collections::hash_map::Entry::Occupied(slot) => *slot.get(),
        std::collections::hash_map::Entry::Vacant(slot) => {
            let index = pending_paint.len() as u32;
            pending_paint.push(paint);
            *slot.insert(index)
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Explicit fields of the host or GPU projection contract"
)]
fn push_solid_instance(
    target: &mut QuadPipelineTarget,
    mut paint: QuadPaintData,
    paint_url: Option<String>,
    force_non_zero_paint: bool,
    position: [f32; 2],
    size: [f32; 2],
    background: Option<nana_ui_core::PaintColor>,
    border_colors: [Option<nana_ui_core::PaintColor>; 4],
    border_widths: [f32; 4],
    corner_radius: [f32; 4],
    shadow: Option<ComponentElevation>,
    opacity: f32,
    snap: u32,
    motion_origin: [f32; 2],
    instance_affine: [f32; 6],
    instance_persp: [f32; 2],
    fragment_clip: super::clip::FragmentClip,
) {
    let border_top = pack_color(border_colors[0], opacity);
    let border_right = pack_color(border_colors[1], opacity);
    let border_bottom = pack_color(border_colors[2], opacity);
    let border_left = pack_color(border_colors[3], opacity);
    let uniform_border_color = bytemuck::bytes_of(&border_right) == bytemuck::bytes_of(&border_top)
        && bytemuck::bytes_of(&border_bottom) == bytemuck::bytes_of(&border_top)
        && bytemuck::bytes_of(&border_left) == bytemuck::bytes_of(&border_top);
    paint.border_color_right = border_right;
    paint.border_color_bottom = border_bottom;
    paint.border_color_left = border_left;
    paint.clip_motion_id = fragment_clip.motion_id;
    paint._pad_tail1 = snap >> 16;
    let is_plain = !force_non_zero_paint
        && uniform_border_color
        && paint.flags == 0
        && paint.outline_width == 0.0
        && paint.border_styles == 0
        && paint.clip_motion_id == 0
        && paint._pad_tail1 == 0;
    let paint_index = if is_plain {
        0
    } else {
        intern_paint(target.paint.pending_mut(), &mut target.paint_intern, paint)
    };
    target.pending_urls.push(paint_url);
    target.instances.push(SolidInstance {
        color: pack_color(background, opacity),
        position,
        size,
        border_color: border_top,
        border_radius: corner_radius,
        border_widths,
        shadow_color: if let Some(shadow) = shadow {
            let alpha_scale = shadow_peak(size, &shadow);
            pack_color(Some(shadow.color), alpha_scale * opacity)
        } else {
            [0.0; 4]
        },
        shadow_offset: [
            shadow.map(|shadow| shadow.offset_x).unwrap_or(0.0),
            shadow.map(|shadow| shadow.offset_y).unwrap_or(0.0),
        ],
        shadow_blur_radius: shadow.map(|shadow| shadow.blur_radius).unwrap_or(0.0),
        // An inset spread shrinks the shape instead of growing it.
        shadow_spread_radius: shadow.map_or(0.0, |shadow| match paint.flags & PAINT_SHADOW_INSET {
            0 => shadow.spread_radius,
            _ => -shadow.spread_radius,
        }) + paint.outline_width.max(0.0),
        motion_origin,
        snap_paint: [
            (snap & 0xffff)
                | ((target.bounds_motion_id & 0x7fff) << 16)
                | (u32::from((paint.flags & PAINT_SHADOW_INSET) != 0) << 31),
            paint_index,
        ],
        affine_abcd: [
            instance_affine[0],
            instance_affine[1],
            instance_affine[2],
            instance_affine[3],
        ],
        affine_ef: [
            instance_affine[4],
            instance_affine[5],
            instance_persp[0],
            instance_persp[1],
        ],
        clip_rect: fragment_clip.rect,
        clip_inv_abcd: fragment_clip.inv_abcd,
        clip_inv_ef: [
            fragment_clip.inv_ef[0],
            fragment_clip.inv_ef[1],
            fragment_clip.corner_radius,
        ],
    });
}

/// One slot's colour in the instance ABI: linear scRGB, straight alpha times
/// `opacity`, converted from the space it was authored in. No colour is clear.
fn pack_color(color: Option<nana_ui_core::PaintColor>, opacity: f32) -> [f32; 4] {
    color.map_or([0.0; 4], |color| {
        let [r, g, b, a] = pack_paint_color(color);
        [r, g, b, a * opacity]
    })
}

fn pack_border_styles(codes: [u8; 4]) -> u32 {
    (u32::from(codes[0]) & 3)
        | ((u32::from(codes[1]) & 3) << 2)
        | ((u32::from(codes[2]) & 3) << 4)
        | ((u32::from(codes[3]) & 3) << 6)
}

/// The quad's four border widths and colours. Per-side widths come with
/// per-side colours, each falling back to the quad's colour; without them,
/// every side strokes `border_width` in the quad's colour.
fn resolved_instance_border(
    border_color: Option<nana_ui_core::PaintColor>,
    border_width: f32,
    surface: &QuadSurfacePaint,
) -> ([f32; 4], [Option<nana_ui_core::PaintColor>; 4]) {
    if surface
        .border_widths
        .iter()
        .copied()
        .any(|width| width > 0.0)
    {
        (
            surface.border_widths,
            surface.border_colors.map(|side| side.or(border_color)),
        )
    } else {
        ([border_width.max(0.0); 4], [border_color; 4])
    }
}

fn surface_paint_layers(surface: &QuadSurfacePaint) -> Vec<&BackgroundImage> {
    let mut layers = Vec::new();
    for layer in surface.background_layers.iter().rev() {
        layers.push(layer);
    }
    if let Some(image) = surface.background_image.as_ref() {
        layers.push(image);
    }
    let cap = if surface.content_image.is_some() {
        MAX_BACKGROUND_LAYERS.saturating_sub(1)
    } else {
        MAX_BACKGROUND_LAYERS
    };
    if layers.len() > cap {
        let skip = layers.len() - cap;
        layers.drain(..skip);
    }
    if let Some(image) = surface.content_image.as_ref() {
        layers.push(image);
    }
    layers
}

#[cfg(test)]
fn pack_paint(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut UrlTextureCache,
    surface: &QuadSurfacePaint,
    width: f32,
    height: f32,
) -> QuadPaintData {
    let layers = surface_paint_layers(surface);
    pack_shared(
        device,
        queue,
        cache,
        surface,
        width,
        height,
        [1.0, 1.0],
        layers.first().copied(),
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn pack_layer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut UrlTextureCache,
    surface: &QuadSurfacePaint,
    layer: &BackgroundImage,
    width: f32,
    height: f32,
    image_scale: [f32; 2],
    work: Option<&crate::gpu_work::GpuWorkSink>,
) -> (QuadPaintData, Option<String>) {
    let paint = pack_shared(
        device,
        queue,
        cache,
        surface,
        width,
        height,
        image_scale,
        Some(layer),
        work,
    );
    let paint_url = if paint.flags & PAINT_URL != 0 {
        match layer {
            BackgroundImage::Url { url, sampling, .. } => {
                Some(cache_key(url, *sampling).into_owned())
            }
            BackgroundImage::Gradient(_) => None,
        }
    } else {
        packed_mask_url(&paint, surface)
    };
    (paint, paint_url)
}

fn packed_mask_url(paint: &QuadPaintData, surface: &QuadSurfacePaint) -> Option<String> {
    if paint.flags & PAINT_MASK_URL != 0 {
        surface
            .mask
            .as_ref()
            .and_then(|mask| mask.url_str().map(str::to_string))
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn pack_shared(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut UrlTextureCache,
    surface: &QuadSurfacePaint,
    width: f32,
    height: f32,
    image_scale: [f32; 2],
    layer: Option<&BackgroundImage>,
    work: Option<&crate::gpu_work::GpuWorkSink>,
) -> QuadPaintData {
    let mut paint = QuadPaintData::default();
    if surface.shadow_solid {
        paint.flags |= PAINT_SHADOW_SOLID;
    }
    if let Some(BackgroundImage::Gradient(grad)) = layer {
        match grad {
            CssGradient::Linear(linear) => {
                paint.flags |= PAINT_GRADIENT;
                paint.grad_angle = linear.angle_deg;
                pack_gradient_stops(&mut paint, &linear.stops);
            }
            CssGradient::Radial(radial) => {
                if let Some(center) = radial.resolved_center(width, height) {
                    paint.flags |= PAINT_GRADIENT | PAINT_RADIAL;
                    paint.grad_center_x = center[0];
                    paint.grad_center_y = center[1];
                    paint.grad_radial_shape = if radial.circle { 0 } else { 1 };
                    pack_gradient_stops(&mut paint, &radial.stops);
                }
            }
        }
    }
    if let Some(mask) = surface.mask.as_ref() {
        match mask {
            MaskImage::Gradient(CssGradient::Linear(linear)) => {
                paint.flags |= PAINT_MASK;
                paint.mask_angle = linear.angle_deg;
                pack_mask_stops(&mut paint, &linear.stops);
            }
            MaskImage::Gradient(CssGradient::Radial(radial)) => {
                if let Some(center) = radial.resolved_center(width, height) {
                    paint.flags |= PAINT_MASK | PAINT_MASK_RADIAL;
                    paint.mask_center_x = center[0];
                    paint.mask_center_y = center[1];
                    paint.mask_radial_shape = if radial.circle { 0 } else { 1 };
                    pack_mask_stops(&mut paint, &radial.stops);
                }
            }
            MaskImage::Url(_) => {}
        }
    }
    if let Some(filter) = surface.filter
        && !filter.is_identity()
    {
        paint.flags |= PAINT_FILTER;
        paint.filter_b = filter.brightness;
        paint.filter_s = filter.saturate;
        paint.filter_c = filter.contrast;
        paint.filter_hue = filter.hue_rotate_deg;
        paint.filter_invert = filter.invert;
        paint.filter_opacity = filter.opacity;
    }
    if surface.outline_width > 0.0 {
        paint.outline_width = surface.outline_width;
        paint.outline_color = surface
            .outline_color
            .map_or([0.0, 0.0, 0.0, 1.0], pack_paint_color);
    }
    paint.border_styles = pack_border_styles(surface.border_styles);
    if let Some(points) = surface.polygon_clip.as_ref()
        && points.len() >= 3
    {
        paint.flags |= PAINT_POLYGON;
        let count = points.len().min(8);
        paint.polygon_count = count as u32;
        let mut flat = [[0.0f32; 2]; 8];
        for (index, point) in points.iter().take(count).enumerate() {
            flat[index] = [point[0] / width.max(1.0), point[1] / height.max(1.0)];
        }
        let [poly0, poly1, poly2, poly3] = super::clip::pack_polygon(&flat, count as u8);
        paint.poly0 = poly0;
        paint.poly1 = poly1;
        paint.poly2 = poly2;
        paint.poly3 = poly3;
    }
    if let Some(
        src_layer @ BackgroundImage::Url {
            url,
            fit,
            size_width,
            size_height,
            position,
            repeat,
            sampling,
        },
    ) = layer
        && let Some((tex_w, tex_h)) = cache.load_image(
            device,
            queue,
            url,
            *sampling,
            Demand::Layer(LayerDemand {
                fit: *fit,
                size_width: *size_width,
                size_height: *size_height,
                position: *position,
                repeat: *repeat,
                box_size: [width, height],
                scale: image_scale,
            }),
            work,
        )
        && let Some(bits) = repeat_bits(*repeat)
    {
        paint.flags |= PAINT_URL;
        paint.url_tex_index = bits;
        paint.url_fit = match fit {
            BackgroundImageFit::Cover => 0,
            BackgroundImageFit::Contain => 1,
            BackgroundImageFit::Stretch => 2,
            BackgroundImageFit::Auto => 3,
            BackgroundImageFit::Length => 4,
            BackgroundImageFit::ScaleDown => 5,
        };
        let is_content = surface
            .content_image
            .as_ref()
            .is_some_and(|c| std::ptr::eq(c, src_layer));
        let (eff_w, eff_h) = if is_content && let Some(sr) = surface.content_src_rect {
            let tw = tex_w.max(1) as f32;
            let th = tex_h.max(1) as f32;
            let u0 = (sr.x / tw).clamp(0.0, 1.0);
            let v0 = (sr.y / th).clamp(0.0, 1.0);
            let u1 = ((sr.x + sr.width) / tw).clamp(u0, 1.0);
            let v1 = ((sr.y + sr.height) / th).clamp(v0, 1.0);
            let du = (u1 - u0).max(1.0e-6);
            let dv = (v1 - v0).max(1.0e-6);
            paint.url_src_uv = [u0, v0, du, dv];
            ((du * tw).max(1.0), (dv * th).max(1.0))
        } else {
            (tex_w as f32, tex_h as f32)
        };
        paint.url_dest = url_dest_rect(
            *fit,
            *size_width,
            *size_height,
            *position,
            *repeat,
            width,
            height,
            eff_w,
            eff_h,
        );
    }
    if paint.flags & PAINT_URL == 0
        && let Some(MaskImage::Url(url)) = surface.mask.as_ref()
        && cache.load_with_work(device, queue, url, work).is_some()
    {
        paint.flags |= PAINT_MASK | PAINT_MASK_URL;
    }
    paint
}

/// Whether every stop is a plain sRGB colour. CSS interpolates those in
/// sRGB; a stop in a colour space of its own keeps the whole gradient in
/// linear scRGB, which also preserves extended values.
fn stops_interpolate_in_srgb(stops: &[GradientStop]) -> bool {
    stops
        .iter()
        .all(|stop| matches!(stop.color, nana_ui_core::PaintColor::Srgb { .. }))
}

/// A plain stop's straight sRGB colour.
fn gradient_stop_srgb(stop: &GradientStop) -> [f32; 4] {
    stop.color.to_srgb()
}

fn pack_stop_arrays(
    stops: &[nana_ui_core::GradientStop],
    srgb: bool,
) -> (u32, [[f32; 4]; 8], [f32; 8]) {
    let count = stops.len().min(8) as u32;
    let mut colors = [[0.0; 4]; 8];
    let mut positions = [0.0; 8];
    for (index, stop) in stops.iter().take(8).enumerate() {
        let [r, g, b, a] = if srgb {
            gradient_stop_srgb(stop)
        } else {
            gradient_stop_linear_color(stop)
        };
        // Premultiplied, so a stop fading through transparency leaves no
        // colour fringe.
        colors[index] = [r * a, g * a, b * a, a];
        positions[index] = stop.position;
    }
    (count, colors, positions)
}

fn pack_gradient_stops(paint: &mut QuadPaintData, stops: &[nana_ui_core::GradientStop]) {
    let srgb = stops_interpolate_in_srgb(stops);
    if srgb {
        paint.flags |= PAINT_GRADIENT_SRGB;
    }
    let (count, colors, positions) = pack_stop_arrays(stops, srgb);
    paint.grad_stop_count = count;
    paint.grad_stops0 = colors[0];
    paint.grad_stops1 = colors[1];
    paint.grad_stops2 = colors[2];
    paint.grad_stops3 = colors[3];
    paint.grad_stops4 = colors[4];
    paint.grad_stops5 = colors[5];
    paint.grad_stops6 = colors[6];
    paint.grad_stops7 = colors[7];
    paint.grad_pos = [positions[0], positions[1], positions[2], positions[3]];
    paint.grad_pos2 = [positions[4], positions[5], positions[6], positions[7]];
}

fn pack_mask_stops(paint: &mut QuadPaintData, stops: &[nana_ui_core::GradientStop]) {
    let (count, colors, positions) = pack_stop_arrays(stops, false);
    let alpha = colors.map(|color| color[3]);
    paint.mask_stop_count = count;
    paint.mask_alpha = [alpha[0], alpha[1], alpha[2], alpha[3]];
    paint.mask_alpha2 = [alpha[4], alpha[5], alpha[6], alpha[7]];
    paint.mask_pos = [positions[0], positions[1], positions[2], positions[3]];
    paint.mask_pos2 = [positions[4], positions[5], positions[6], positions[7]];
}

const BORDER_IMAGE_LINEAR_SIZE: u32 = 64;

fn prepare_border_image_tiles(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut UrlTextureCache,
    spec: Option<&BorderImageSpec>,
    box_w: f32,
    box_h: f32,
    work: Option<&crate::gpu_work::GpuWorkSink>,
) -> Option<(String, Vec<BorderImageTile>, bool)> {
    let spec = spec.filter(|spec| spec.paints_linear_or_url())?;
    let (key, image_w, image_h, premultiplied) = match &spec.source {
        BackgroundImage::Url { url, .. } => {
            if url.is_empty() {
                return None;
            }
            let (tex_w, tex_h) = cache.load_with_work(device, queue, url, work)?;
            (url.clone(), tex_w as f32, tex_h as f32, false)
        }
        BackgroundImage::Gradient(CssGradient::Linear(linear)) => {
            let key = linear_gradient_cache_key(linear);
            if !cache.contains_key(&key) {
                let rgba = rasterize_linear_gradient(linear, BORDER_IMAGE_LINEAR_SIZE);
                insert_linear_texture(
                    device,
                    queue,
                    cache,
                    &key,
                    BORDER_IMAGE_LINEAR_SIZE,
                    BORDER_IMAGE_LINEAR_SIZE,
                    &rgba,
                    work,
                );
            } else if cache.get(&key).is_some_and(Option::is_none) {
                return None;
            }
            (key, box_w, box_h, true)
        }
        BackgroundImage::Gradient(CssGradient::Radial(_)) => return None,
    };
    let tiles = spec.tiles(image_w, image_h, box_w, box_h);
    if tiles.is_empty() {
        None
    } else {
        Some((key, tiles, premultiplied))
    }
}

/// Closes the seams between the tiles of a nine-slice whose quads the vertex
/// stage does not snap (a scaled, rotated or animated box).
///
/// Each tile is a quad of its own and ramps every edge over one device pixel.
/// Where two tiles meet inside a pixel both cover it only in part, and the
/// two partial covers leave up to a quarter of the backdrop showing: a hairline
/// along every slice line.
///
/// Under a scale and a translation the slice lines move onto device pixel
/// boundaries, at most half a pixel away, so no pixel is shared and each
/// keeps exactly one tile. Under any other transform a slice line crosses
/// pixels wherever it is put; there each tile grows half a device pixel past
/// it instead, its image continuing, so the two together cover the line
/// (twice for a translucent image, which is a fainter mark than the gap).
fn seal_border_image_seams(
    tiles: &mut Vec<BorderImageTile>,
    origin: [f32; 2],
    size: [f32; 2],
    affine: [f32; 6],
    persp: [f32; 2],
    scale: f32,
) {
    const EDGE: f32 = 1.0e-3;
    let [a, b, c, d, e, f] = affine;
    let axis_aligned = b.abs() <= 1.0e-6
        && c.abs() <= 1.0e-6
        && persp[0].abs() <= 1.0e-8
        && persp[1].abs() <= 1.0e-8
        && a.abs() > 1.0e-6
        && d.abs() > 1.0e-6
        && scale > 0.0;
    let device = image_device_scale(affine, scale);
    for axis in 0..2 {
        let (gain, shift) = if axis == 0 { (a, e) } else { (d, f) };
        let extent = size[axis];
        let interior = |at: f32| at > EDGE && at < extent - EDGE;
        // A slice line, in the box, on the nearest device pixel boundary.
        let on_grid = |at: f32| {
            let pixel = ((gain * (origin[axis] + at) + shift) * scale).round();
            ((pixel / scale - shift) / gain - origin[axis]).clamp(0.0, extent)
        };
        let overlap = 0.5 / device[axis];
        for tile in tiles.iter_mut() {
            let (start, length, uv0, uv1) = if axis == 0 {
                (tile.dest_x, tile.dest_w, tile.u0, tile.u1)
            } else {
                (tile.dest_y, tile.dest_h, tile.v0, tile.v1)
            };
            let end = start + length;
            let per_px = (uv1 - uv0) / length.max(1.0e-6);
            let (mut new_start, mut new_end, mut new_uv0, mut new_uv1) = (start, end, uv0, uv1);
            if interior(start) {
                if axis_aligned {
                    new_start = on_grid(start);
                } else {
                    new_start = start - overlap;
                    new_uv0 = (uv0 - overlap * per_px).clamp(0.0, 1.0);
                }
            }
            if interior(end) {
                if axis_aligned {
                    new_end = on_grid(end);
                } else {
                    new_end = end + overlap;
                    new_uv1 = (uv1 + overlap * per_px).clamp(0.0, 1.0);
                }
            }
            let new_length = (new_end - new_start).max(0.0);
            if axis == 0 {
                (tile.dest_x, tile.dest_w, tile.u0, tile.u1) =
                    (new_start, new_length, new_uv0, new_uv1);
            } else {
                (tile.dest_y, tile.dest_h, tile.v0, tile.v1) =
                    (new_start, new_length, new_uv0, new_uv1);
            }
        }
    }
    // A slice thinner than half a device pixel has no pixel left to paint.
    tiles.retain(|tile| tile.dest_w > 1.0e-4 && tile.dest_h > 1.0e-4);
}

#[allow(clippy::too_many_arguments)]
fn insert_linear_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    cache: &mut UrlTextureCache,
    key: &str,
    width: u32,
    height: u32,
    rgba: &[[f32; 4]],
    work: Option<&crate::gpu_work::GpuWorkSink>,
) {
    let texture = super::url_texture_cache::upload_generated_linear_with_work(
        device,
        queue,
        (width, height, rgba),
        work,
    );
    cache.insert(key.to_string(), texture);
}

fn linear_gradient_cache_key(linear: &LinearGradient) -> String {
    // Border-image gradients are rasterized from every stop, even when a
    // caller supplies more than the usual eight-stop CSS shape. Include the
    // complete resolved input in the key so a later stop cannot reuse a stale
    // fp16 texture from an otherwise identical prefix.
    let mut key = format!(
        "nana:border-image-linear:{:08x}:{}",
        linear.angle_deg.to_bits(),
        linear.stops.len()
    );
    for stop in &linear.stops {
        let color = gradient_stop_linear_color(stop);
        key.push_str(&format!(
            ":{:08x},{:08x},{:08x},{:08x},{:08x}",
            stop.position.to_bits(),
            color[0].to_bits(),
            color[1].to_bits(),
            color[2].to_bits(),
            color[3].to_bits()
        ));
    }
    key
}

fn rasterize_linear_gradient(linear: &LinearGradient, size: u32) -> Vec<[f32; 4]> {
    let mut rgba = vec![[0.0; 4]; (size * size) as usize];
    let size_f = size as f32;
    for y in 0..size {
        for x in 0..size {
            let t = cpu_gradient_t(
                (x as f32 + 0.5) / size_f,
                (y as f32 + 0.5) / size_f,
                linear.angle_deg,
            );
            let color = cpu_sample_stops(t, &linear.stops);
            // Keep premultiplied linear scRGB values here. The generated
            // border texture is uploaded as Rgba16Float below; converting to
            // RGBA8 would lose negative channels and highlights above 1
            // before composition.
            rgba[(y * size + x) as usize] =
                [color[0], color[1], color[2], color[3].clamp(0.0, 1.0)];
        }
    }
    rgba
}

fn cpu_gradient_t(lx: f32, ly: f32, angle_deg: f32) -> f32 {
    let rad = angle_deg * 0.017453292;
    let axis_x = rad.sin();
    let axis_y = -rad.cos();
    let denom = axis_x.abs() + axis_y.abs();
    if denom <= 0.0001 {
        return 0.5;
    }
    ((lx - 0.5) * axis_x / denom + (ly - 0.5) * axis_y / denom + 0.5).clamp(0.0, 1.0)
}

fn cpu_sample_stops(t: f32, stops: &[GradientStop]) -> [f32; 4] {
    if stops_interpolate_in_srgb(stops) {
        let [r, g, b, a] = cpu_interpolate_stops(t, stops, gradient_stop_srgb);
        if a <= 0.0 {
            return [0.0; 4];
        }
        let [r, g, b, _] = pack_linear([r / a, g / a, b / a, a]);
        return [r * a, g * a, b * a, a];
    }
    cpu_interpolate_stops(t, stops, gradient_stop_linear_color)
}

/// Premultiplied colour at `t`, interpolating the stops' `color_of` values.
fn cpu_interpolate_stops(
    t: f32,
    stops: &[GradientStop],
    color_of: fn(&GradientStop) -> [f32; 4],
) -> [f32; 4] {
    let premultiply = |[r, g, b, a]: [f32; 4]| [r * a, g * a, b * a, a];
    if stops.is_empty() {
        return [0.0, 0.0, 0.0, 0.0];
    }
    if stops.len() == 1 || t <= stops[0].position {
        return premultiply(color_of(&stops[0]));
    }
    if t >= stops[stops.len() - 1].position {
        return premultiply(color_of(&stops[stops.len() - 1]));
    }
    for window in stops.windows(2) {
        let a = window[0];
        let b = window[1];
        if t >= a.position && t <= b.position {
            let mix = (t - a.position) / (b.position - a.position).max(0.0001);
            let a = premultiply(color_of(&a));
            let b = premultiply(color_of(&b));
            return [
                a[0] + (b[0] - a[0]) * mix,
                a[1] + (b[1] - a[1]) * mix,
                a[2] + (b[2] - a[2]) * mix,
                a[3] + (b[3] - a[3]) * mix,
            ];
        }
    }
    premultiply(color_of(&stops[0]))
}

/// Resolve a gradient stop into the same linear scRGB upload space used by
/// analytic quad gradients.
fn gradient_stop_linear_color(stop: &GradientStop) -> [f32; 4] {
    super::color::pack_paint_color(stop.color)
}

fn url_dest_for_uv(u0: f32, v0: f32, u1: f32, v1: f32) -> [f32; 4] {
    let du = (u1 - u0).max(1.0e-6);
    let dv = (v1 - v0).max(1.0e-6);
    [-u0 / du, -v0 / dv, 1.0 / du, 1.0 / dv]
}

fn repeat_bits(repeat: BackgroundRepeat) -> Option<u32> {
    match repeat {
        BackgroundRepeat::NoRepeat => Some(0),
        BackgroundRepeat::Repeat | BackgroundRepeat::Round => Some(1 | 2),
        BackgroundRepeat::RepeatX | BackgroundRepeat::RoundX => Some(1),
        BackgroundRepeat::RepeatY | BackgroundRepeat::RoundY => Some(2),
        BackgroundRepeat::Unsupported => None,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Explicit fields of the host or GPU projection contract"
)]
pub(super) fn url_dest_rect(
    fit: BackgroundImageFit,
    size_width: Option<LengthSpec>,
    size_height: Option<LengthSpec>,
    position: nana_ui_core::BackgroundPosition,
    repeat: BackgroundRepeat,
    box_w: f32,
    box_h: f32,
    tex_w: f32,
    tex_h: f32,
) -> [f32; 4] {
    // `object-fit` and the `background-size` keywords are the one replaced
    // content fit (Issue #202); only explicit lengths are background's own.
    let (mut drawn_w, mut drawn_h) = match fit.object_fit() {
        Some(fit) => fit.fitted_size(box_w, box_h, tex_w, tex_h),
        None => resolve_explicit_size(size_width, size_height, box_w, box_h, tex_w, tex_h),
    };
    match repeat {
        BackgroundRepeat::Round | BackgroundRepeat::RoundX => {
            drawn_w = round_tile_len(box_w, drawn_w);
        }
        _ => {}
    }
    match repeat {
        BackgroundRepeat::Round | BackgroundRepeat::RoundY => {
            drawn_h = round_tile_len(box_h, drawn_h);
        }
        _ => {}
    }
    let origin_x = position_origin(position.x, box_w, drawn_w);
    let origin_y = position_origin(position.y, box_h, drawn_h);
    [
        origin_x / box_w.max(1.0),
        origin_y / box_h.max(1.0),
        drawn_w / box_w.max(1.0),
        drawn_h / box_h.max(1.0),
    ]
}

fn round_tile_len(box_len: f32, image_len: f32) -> f32 {
    if image_len <= 0.0 || box_len <= 0.0 {
        return image_len;
    }
    let n = (box_len / image_len).round().max(1.0);
    box_len / n
}

fn resolve_explicit_size(
    size_width: Option<LengthSpec>,
    size_height: Option<LengthSpec>,
    box_w: f32,
    box_h: f32,
    tex_w: f32,
    tex_h: f32,
) -> (f32, f32) {
    let width = size_width.and_then(|spec| resolve_size_len(spec, box_w));
    let height = size_height.and_then(|spec| resolve_size_len(spec, box_h));
    match (width, height) {
        (Some(width), Some(height)) => (width, height),
        (Some(width), None) => (width, width * tex_h / tex_w.max(1.0)),
        (None, Some(height)) => (height * tex_w / tex_h.max(1.0), height),
        (None, None) => (tex_w, tex_h),
    }
}

fn resolve_size_len(spec: LengthSpec, box_len: f32) -> Option<f32> {
    match spec {
        LengthSpec::Auto | LengthSpec::Fill | LengthSpec::Shrink => None,
        other => other.resolve_px(Some(box_len)),
    }
}

fn position_origin(spec: LengthSpec, box_len: f32, image_len: f32) -> f32 {
    match spec {
        LengthSpec::Percent(percent) => (box_len - image_len) * (percent / 100.0),
        LengthSpec::Px(value) => value,
        other => other.resolve_px(Some(box_len)).unwrap_or(0.0),
    }
}

fn try_cached_solid_pipeline(
    policy: Option<&nana_gpu::GpuDeviceState>,
    device: &wgpu::Device,
    program: &super::wgsl::Program,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    material: u64,
) -> Result<wgpu::RenderPipeline, super::validate::ScenePaintError> {
    program.try_cached_pipeline(
        policy,
        |policy| nana_gpu::PipelineKey {
            generation: policy.generation(),
            target_format: nana_gpu::__framework::format_from_wgpu(format),
            sample_count: 1,
            shader: 0x7175_6164_736f_6c69,
            layout: quad_layout_key(),
            material,
            primitive: 0,
            blend: 1,
            depth: 0,
            vertex_layout: std::mem::size_of::<SolidInstance>() as u64,
        },
        device,
        "solid_vs_main",
        "solid_fs_main",
        &[],
        |vertex, vs_ep, fragment, fs_ep, _| {
            solid_pipeline_from(device, vertex, vs_ep, fragment, fs_ep, layout, format)
        },
    )
}

#[cfg(feature = "runtime-wgsl")]
fn try_solid_pipeline(
    device: &wgpu::Device,
    program: &super::wgsl::Program,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> Result<wgpu::RenderPipeline, super::validate::ScenePaintError> {
    program.try_pipeline(
        device,
        "solid_vs_main",
        "solid_fs_main",
        &[],
        |vertex, vs_ep, fragment, fs_ep, _| {
            solid_pipeline_from(device, vertex, vs_ep, fragment, fs_ep, layout, format)
        },
    )
}

/// One [`SolidInstance`], as the solid vertex stage reads it.
const SOLID_ATTRIBUTES: [wgpu::VertexAttribute; 16] = wgpu::vertex_attr_array!(
    0 => Float32x4,
    1 => Float32x2,
    2 => Float32x2,
    3 => Float32x4,
    4 => Float32x4,
    5 => Float32x4,
    6 => Float32x4,
    7 => Float32x2,
    8 => Float32x2,
    9 => Float32x2,
    10 => Uint32x2,
    11 => Float32x4,
    12 => Float32x4,
    13 => Float32x4,
    14 => Float32x4,
    15 => Float32x3,
);

/// [`solid_pipeline`] with its vertex and fragment stages in modules of their
/// own, as precompiled stages come.
#[allow(clippy::too_many_arguments)]
fn solid_pipeline_from(
    device: &wgpu::Device,
    vertex: &wgpu::ShaderModule,
    vertex_entry: &str,
    fragment: &wgpu::ShaderModule,
    fragment_entry: &str,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("nana-ui.scene.quad.solid.pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: vertex,
            entry_point: Some(vertex_entry),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<SolidInstance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &SOLID_ATTRIBUTES,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: fragment,
            entry_point: Some(fragment_entry),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: wgpu::FrontFace::Cw,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
fn quad_paint_test_device() -> (wgpu::Device, wgpu::Queue) {
    crate::test_gpu::device()
}

#[cfg(test)]
#[test]
fn stable_frames_reuse_bind_groups_and_storage_growth_rebinds() {
    let (device, queue) = quad_paint_test_device();
    let pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let url_cache = UrlTextureCache::default();
    let initial = target.fallback_bind_group.as_ref().unwrap().clone();
    for _ in 0..3 {
        target.begin_frame(1.0);
        target.instances.push(SolidInstance::zeroed());
        target.paint.push(QuadPaintData::zeroed());
        target.pending_urls.push(None);
        pipeline.upload(
            &mut target,
            &device,
            &queue,
            &url_cache,
            [64, 64],
            1.0,
            None,
        );
        assert_eq!(target.fallback_bind_group.as_ref(), Some(&initial));
    }
    target.begin_frame(1.0);
    let count = target.paint.capacity() + 1;
    target
        .instances
        .pending_mut()
        .resize(count, SolidInstance::zeroed());
    target
        .paint
        .pending_mut()
        .resize(count, QuadPaintData::zeroed());
    target.pending_urls.resize(count, None);
    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &url_cache,
        [64, 64],
        1.0,
        None,
    );
    assert_ne!(target.fallback_bind_group.as_ref(), Some(&initial));
}

/// One frame of `plain` solid quads, then `gradients` quads each with a
/// paint row of its own, uploaded through a sink; returns what the sink was
/// asked to do to the target's buffers, in order. `tinted` gives one plain
/// quad another color (one instance changes), `turned` gives one gradient
/// another angle (one paint row changes).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn quad_buffer_events(
    pipeline: &mut QuadPipeline,
    target: &mut QuadPipelineTarget,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    plain: usize,
    gradients: usize,
    tinted: Option<usize>,
    turned: Option<usize>,
) -> Vec<String> {
    use crate::gpu_work::{BufferEvent, GpuWorkSink};
    use nana_ui_core::{CssGradient, GradientStop, LinearGradient, PaintColor};

    let mut url_cache = UrlTextureCache::default();
    let clip = LogicalRect::from_xywh(0.0, 0.0, 4096.0, 4096.0);
    target.begin_frame(1.0);
    for index in 0..plain + gradients {
        let bounds = LogicalRect::from_xywh(
            (index % 64) as f32 * 8.0,
            (index / 64) as f32 * 8.0,
            6.0,
            6.0,
        );
        let gradient = index.checked_sub(plain);
        let surface =
            gradient.map_or_else(QuadSurfacePaint::default, |gradient| QuadSurfacePaint {
                background_image: Some(BackgroundImage::Gradient(CssGradient::Linear(
                    LinearGradient {
                        angle_deg: gradient as f32
                            + if turned == Some(gradient) { 0.5 } else { 0.0 },
                        stops: vec![
                            GradientStop {
                                position: 0.0,
                                color: [1.0, 0.0, 0.0, 1.0].into(),
                            },
                            GradientStop {
                                position: 1.0,
                                color: [0.0, 0.0, 1.0, 1.0].into(),
                            },
                        ],
                    },
                ))),
                ..Default::default()
            });
        let blue = if tinted == Some(index) { 0.1 } else { 0.8 };
        let background = gradient
            .is_none()
            .then(|| PaintColor::srgb([0.2, 0.4, blue, 1.0]));
        pipeline
            .push(
                target,
                device,
                queue,
                &mut url_cache,
                bounds,
                clip,
                super::clip::FragmentClip::PASS,
                super::clip::IDENTITY_AFFINE,
                [0.0, 0.0],
                background,
                None,
                0.0,
                [0.0; 4],
                None,
                1.0,
                &surface,
            )
            .expect("quad pushed");
    }
    let sink = GpuWorkSink::new();
    pipeline.upload(
        target,
        device,
        queue,
        &url_cache,
        [4096, 4096],
        1.0,
        Some(&sink),
    );
    sink.buffer_events()
        .into_iter()
        .map(|event| match event {
            BufferEvent::Replace { label, size } => format!("replace {label} {size}"),
            BufferEvent::Write {
                usage,
                size,
                offset,
                len,
            } => {
                let buffer = if usage.contains(wgpu::BufferUsages::VERTEX) {
                    "instances"
                } else if usage.contains(wgpu::BufferUsages::STORAGE) {
                    "paint"
                } else {
                    "uniforms"
                };
                format!("write {buffer}/{size} {offset}+{len}")
            }
        })
        .collect()
}

/// Every replacement and write the two buffers cost, frame by frame, across
/// growth, both shrink windows and frames that change one row. The offsets
/// and lengths are the record: two writes are not one write of their sum.
#[cfg(test)]
#[test]
fn the_instance_and_paint_buffers_are_replaced_and_written_only_as_frames_need() {
    use super::util::SHRINK_IDLE_FRAMES;

    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let mut frame = |plain, gradients, tinted, turned| {
        quad_buffer_events(
            &mut pipeline,
            &mut target,
            &device,
            &queue,
            plain,
            gradients,
            tinted,
            turned,
        )
    };
    let nothing: [&str; 0] = [];
    let mut log = Vec::new();
    let mut step = |name: &str, events: Vec<String>| {
        log.push(format!("{name}: {}", events.join("; ")));
    };

    step("first", frame(10, 3, None, None));
    step("same", frame(10, 3, None, None));
    step("one instance", frame(10, 3, Some(5), None));
    step("one paint row", frame(10, 3, Some(5), Some(1)));
    step("empty", frame(0, 0, None, None));
    step("after empty", frame(10, 3, Some(5), Some(1)));
    step("instances grow", frame(300, 3, None, None));
    step("paint grows", frame(300, 20, None, None));
    step("both grow", frame(2000, 40, None, None));
    // 2048 instances are oversized for 103; 64 paint rows are oversized for
    // 21 only from 128 up. The window is the pair's.
    step("smaller", frame(100, 20, None, None));
    for idle in 2..SHRINK_IDLE_FRAMES {
        assert_eq!(
            frame(100, 20, None, None),
            nothing,
            "oversized frame {idle}"
        );
    }
    step("window elapsed", frame(100, 20, None, None));
    step("settled", frame(100, 20, None, None));
    for _ in 0..2 * SHRINK_IDLE_FRAMES {
        assert_eq!(frame(100, 20, None, None), nothing);
    }
    // A target that stops drawing: instances above their floor, paint rows
    // above theirs.
    step("grown again", frame(300, 20, None, None));
    for idle in 1..SHRINK_IDLE_FRAMES {
        assert_eq!(frame(0, 0, None, None), nothing, "idle frame {idle}");
    }
    step("idle window elapsed", frame(0, 0, None, None));
    for _ in 0..2 * SHRINK_IDLE_FRAMES {
        assert_eq!(frame(0, 0, None, None), nothing);
    }
    step("after idle", frame(10, 3, None, None));

    // One window for the pair: sixty frames in which only the instances are
    // oversized, then sixty in which only the paint rows are, and it elapses.
    step("both grow again", frame(2000, 40, None, None));
    step("instances oversized", frame(100, 40, None, None));
    for _ in 1..SHRINK_IDLE_FRAMES / 2 {
        assert_eq!(frame(100, 40, None, None), nothing);
    }
    step("paint oversized", frame(1500, 3, None, None));
    for _ in 2..SHRINK_IDLE_FRAMES / 2 {
        assert_eq!(frame(1500, 3, None, None), nothing);
    }
    step("shared window elapsed", frame(1500, 3, None, None));
    // And one idle window: the instances settled at their floor, the paint
    // rows above theirs.
    step("paint grows alone", frame(10, 20, None, None));
    for _ in 2..SHRINK_IDLE_FRAMES {
        assert_eq!(frame(10, 20, None, None), nothing);
    }
    step("instances settle", frame(10, 20, None, None));
    for _ in 1..SHRINK_IDLE_FRAMES {
        assert_eq!(frame(0, 0, None, None), nothing);
    }
    step("shared idle window elapsed", frame(0, 0, None, None));

    // 204-byte instances in buffers of 256, 512 and 2048; 544-byte paint
    // rows in buffers of 16, 32 and 64, the first row the reserved one.
    let expected = [
        "first: write uniforms/80 0+80; write instances/52224 0+2652; write paint/8704 0+2176",
        "same: ",
        "one instance: write instances/52224 1024+64",
        "one paint row: write paint/8704 1088+64",
        // A frame without quads writes nothing and forgets nothing.
        "empty: ",
        "after empty: ",
        "instances grow: replace nana-ui.scene.quad.instances 104448; \
         write instances/104448 0+61812; write paint/8704 1088+64",
        "paint grows: replace nana-ui.scene.quad.paint 17408; \
         write instances/104448 61760+3520; write paint/17408 0+11424",
        "both grow: replace nana-ui.scene.quad.instances 417792; \
         replace nana-ui.scene.quad.paint 34816; \
         write instances/417792 0+416160; write paint/34816 0+22304",
        "smaller: write instances/417792 20352+4096",
        // Both are brought to their fit: the paint buffer too, which at 64
        // rows for 21 was inside its slack.
        "window elapsed: replace nana-ui.scene.quad.instances 52224; \
         replace nana-ui.scene.quad.paint 17408; \
         write instances/52224 0+24480; write paint/17408 0+11424",
        "settled: ",
        "grown again: replace nana-ui.scene.quad.instances 104448; \
         write instances/104448 0+65280",
        // Back to both floors, without a write.
        "idle window elapsed: replace nana-ui.scene.quad.instances 52224; \
         replace nana-ui.scene.quad.paint 8704",
        "after idle: write instances/52224 0+2652; write paint/8704 0+2176",
        "both grow again: replace nana-ui.scene.quad.instances 417792; \
         replace nana-ui.scene.quad.paint 34816; \
         write instances/417792 0+416160; write paint/34816 0+22304",
        "instances oversized: write instances/417792 20352+8192",
        "paint oversized: write instances/417792 20352+286260",
        // Only the paint buffer is off its fit by now, and it was the
        // instances that started the count.
        "shared window elapsed: replace nana-ui.scene.quad.paint 8704; \
         write paint/8704 0+2176",
        "paint grows alone: replace nana-ui.scene.quad.paint 17408; \
         write instances/417792 1984+4096; write paint/17408 0+11424",
        "instances settle: replace nana-ui.scene.quad.instances 52224; \
         write instances/52224 0+6120",
        "shared idle window elapsed: replace nana-ui.scene.quad.paint 8704",
    ];
    assert_eq!(log, expected, "\n{}\n", log.join("\n"));
}

/// A target drawing no quad still learns its size: the uniforms are written
/// before the frame is found empty, and nothing else is.
#[cfg(test)]
#[test]
fn an_empty_frame_at_a_new_size_writes_the_uniforms_alone() {
    use crate::gpu_work::{BufferEvent, GpuWorkSink};

    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let first = quad_buffer_events(
        &mut pipeline,
        &mut target,
        &device,
        &queue,
        4,
        0,
        None,
        None,
    );
    assert_eq!(first.len(), 3, "{first:?}");
    let url_cache = UrlTextureCache::default();
    let mut empty_frame = |size: [u32; 2]| {
        target.begin_frame(1.0);
        let sink = GpuWorkSink::new();
        pipeline.upload(
            &mut target,
            &device,
            &queue,
            &url_cache,
            size,
            1.0,
            Some(&sink),
        );
        sink.buffer_events()
    };
    assert_eq!(empty_frame([4096, 4096]), []);
    let resized = empty_frame([640, 480]);
    assert!(
        matches!(
            resized[..],
            [BufferEvent::Write {
                usage,
                offset: 0,
                len,
                ..
            }] if usage.contains(wgpu::BufferUsages::UNIFORM)
                && len == std::mem::size_of::<Uniforms>()
        ),
        "{resized:?}"
    );
    assert_eq!(empty_frame([640, 480]), []);
}

/// What sits beside each buffer is sized by the busiest frame too: the
/// per-instance vectors, and the table that interns paint rows. A snap that
/// replaces a buffer gives their room back with it, and not before.
#[cfg(test)]
#[test]
fn a_snap_gives_back_the_room_beside_each_buffer() {
    use super::util::SHRINK_IDLE_FRAMES;

    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let mut frame = |target: &mut QuadPipelineTarget, plain, gradients| {
        quad_buffer_events(
            &mut pipeline,
            target,
            &device,
            &queue,
            plain,
            gradients,
            None,
            None,
        )
    };
    // A buffer that grows leaves them the room they have.
    frame(&mut target, 100, 0);
    target.pending_urls.reserve(5000);
    frame(&mut target, 2000, 100);
    assert!(target.pending_urls.capacity() >= 5000);
    target.pending_materials.reserve(2000);
    let interned = target.paint_intern.capacity();
    assert!(interned >= 100);
    for _ in 1..SHRINK_IDLE_FRAMES {
        frame(&mut target, 100, 3);
        assert!(target.pending_urls.capacity() >= 2000);
        assert!(target.pending_materials.capacity() >= 2000);
        assert_eq!(target.paint_intern.capacity(), interned);
        assert_eq!(target.paint_intern.len(), 3);
    }
    // The window elapses: 256 instances, 16 paint rows.
    let snapped = frame(&mut target, 100, 3);
    assert_eq!(
        snapped
            .iter()
            .filter(|event| event.starts_with("replace"))
            .count(),
        2
    );
    assert_eq!(target.pending_urls.capacity(), 256);
    assert_eq!(target.pending_materials.capacity(), 256);
    assert!(target.paint_intern.is_empty());
    assert!(target.paint_intern.capacity() < interned);
}

/// The bind groups a target keeps per image name its paint buffer and the
/// image's view: they go when either is replaced, and stay otherwise.
#[cfg(test)]
#[test]
fn image_bind_groups_follow_the_paint_buffer_and_the_published_images() {
    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let url_cache = UrlTextureCache::default();
    let mut frame = |target: &mut QuadPipelineTarget, gradients: usize| {
        quad_buffer_events(
            &mut pipeline,
            target,
            &device,
            &queue,
            1,
            gradients,
            None,
            None,
        );
        // Name an image on the frame's first quad and bind it.
        target.pending_urls[0] = Some("tile.png".to_string());
        pipeline.upload(target, &device, &queue, &url_cache, [4096, 4096], 1.0, None);
        (
            target.url_bind_groups["tile.png"].clone(),
            target.fallback_bind_group.clone().expect("fallback bound"),
        )
    };
    let first = frame(&mut target, 3);
    assert_eq!(
        frame(&mut target, 3),
        first,
        "a stable frame keeps its bindings"
    );

    target.invalidate_image_bindings();
    let republished = frame(&mut target, 3);
    assert_ne!(republished.0, first.0, "a published image is bound anew");
    assert_eq!(republished.1, first.1, "the fallback names no image");

    // Seventeen paint rows outgrow the first sixteen.
    let grown = frame(&mut target, 20);
    assert_ne!(
        grown.0, republished.0,
        "the image binding names the new paint buffer"
    );
    assert_ne!(grown.1, republished.1, "and so does the fallback");
    assert_eq!(frame(&mut target, 20), grown);
}

/// When a target's image bind groups are dropped and built again, frame by
/// frame: with the paint buffer they name or the image they sample, and
/// with nothing else.
#[cfg(test)]
#[test]
fn image_bind_groups_are_rebuilt_only_with_the_paint_buffer_or_a_published_image() {
    use crate::scene_paint::util::SHRINK_IDLE_FRAMES;

    let idle = SHRINK_IDLE_FRAMES as usize;
    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let url_cache = UrlTextureCache::default();
    let mut held: (Option<wgpu::BindGroup>, Option<wgpu::BindGroup>) = (None, None);
    // (name, plain quads, gradients, an image was published first, frames)
    let steps = [
        ("first", 1, 3, false, 2),
        ("published", 1, 3, true, 1),
        ("after it", 1, 3, false, 1),
        ("grown", 1, 200, false, 2),
        ("fewer", 1, 3, false, idle + 1),
        ("grown again", 1, 200, false, 2),
        ("no image", 0, 0, false, idle + 1),
        ("published, no image", 0, 0, true, 1),
        ("again", 1, 3, false, 2),
    ];
    let mut trace: Vec<String> = Vec::new();
    for (name, plain, gradients, published, frames) in steps {
        let mut last: Option<(String, usize)> = None;
        for _ in 0..frames {
            if published {
                target.invalidate_image_bindings();
            }
            quad_buffer_events(
                &mut pipeline,
                &mut target,
                &device,
                &queue,
                plain,
                gradients,
                None,
                None,
            );
            if plain + gradients > 0 {
                // Name an image on the frame's first quad and bind it.
                target.pending_urls[0] = Some("tile.png".to_string());
                pipeline.upload(
                    &mut target,
                    &device,
                    &queue,
                    &url_cache,
                    [4096, 4096],
                    1.0,
                    None,
                );
            }
            let now = (
                target.fallback_bind_group.clone(),
                target.url_bind_groups.get("tile.png").cloned(),
            );
            let say = |was: &Option<wgpu::BindGroup>, is: &Option<wgpu::BindGroup>| match (was, is)
            {
                (_, None) => "none",
                (Some(was), Some(is)) if was == is => "kept",
                _ => "new",
            };
            let line = format!(
                "fallback {}, image {}",
                say(&held.0, &now.0),
                say(&held.1, &now.1)
            );
            held = now;
            match &mut last {
                Some((same, count)) if *same == line => *count += 1,
                _ => {
                    if let Some((line, count)) = last.take() {
                        trace.push(format!("{name} x{count}: {line}"));
                    }
                    last = Some((line, 1));
                }
            }
        }
        if let Some((line, count)) = last {
            trace.push(format!("{name} x{count}: {line}"));
        }
    }
    assert_eq!(
        trace,
        [
            "first x1: fallback new, image new",
            "first x1: fallback kept, image kept",
            "published x1: fallback kept, image new",
            "after it x1: fallback kept, image kept",
            "grown x1: fallback new, image new",
            "grown x1: fallback kept, image kept",
            "fewer x59: fallback kept, image kept",
            "fewer x1: fallback new, image new",
            "fewer x61: fallback kept, image kept",
            "grown again x1: fallback new, image new",
            "grown again x1: fallback kept, image kept",
            "no image x119: fallback kept, image kept",
            "no image x1: fallback new, image none",
            "no image x1: fallback kept, image none",
            "published, no image x1: fallback kept, image none",
            "again x1: fallback kept, image new",
            "again x1: fallback kept, image kept",
        ]
    );
}

#[cfg(test)]
#[test]
fn plain_rounded_uniform_border_and_outer_shadow_quads_share_slot_zero() {
    use nana_ui_core::PaintColor;

    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let mut url_cache = UrlTextureCache::default();
    assert_eq!(target.paint.capacity(), INITIAL_PAINT_CAPACITY);

    target.begin_frame(1.0);
    for i in 0..1000u32 {
        // Transform motion id is vertex-only and must not force a QuadPaintData slot.
        target.set_motion((if i % 2 == 0 { 0 } else { 3 }, 0), [10.0, 10.0]);
        let color = PaintColor::srgb([(i % 7) as f32 / 6.0, 0.3, 0.7, 1.0]);
        let border = PaintColor::srgb([0.1, 0.2, 0.3, 1.0]);
        let idx = pipeline
            .push(
                &mut target,
                &device,
                &queue,
                &mut url_cache,
                LogicalRect {
                    x: (i % 20) as f32 * 4.0,
                    y: (i / 20) as f32 * 4.0,
                    width: 32.0,
                    height: 24.0,
                },
                LogicalRect {
                    x: 0.0,
                    y: 0.0,
                    width: 400.0,
                    height: 400.0,
                },
                super::clip::FragmentClip::PASS,
                super::clip::IDENTITY_AFFINE,
                [0.0, 0.0],
                Some(color),
                Some(border),
                2.0,
                [6.0; 4],
                Some(ComponentElevation {
                    offset_x: 1.0,
                    offset_y: 2.0,
                    blur_radius: 4.0,
                    spread_radius: 1.0,
                    color: PaintColor::srgb([0.0, 0.0, 0.0, 0.5]),
                    inset: false,
                }),
                1.0,
                &QuadSurfacePaint::default(),
            )
            .expect("plain quad pushed");
        assert_eq!(idx, i);
        assert_eq!(target.paint_index_of(idx), 0);
    }
    assert_eq!(target.pending_len(), 1000);
    assert_eq!(target.paint.len(), 1);
    pipeline.upload(
        &mut target,
        &device,
        &queue,
        &url_cache,
        [400, 400],
        1.0,
        None,
    );
    assert_eq!(target.paint.capacity(), INITIAL_PAINT_CAPACITY);
}

#[cfg(test)]
#[test]
fn identical_extended_quads_intern_and_materials_never_use_slot_zero() {
    use nana_ui_core::{
        CssGradient, GradientStop, LinearGradient, MaterialProgram, MaterialRef, PaintColor,
        PresentationMask, PresentationMaskSample, PresentationMaskSpace,
    };

    let (device, queue) = quad_paint_test_device();
    let mut pipeline = QuadPipeline::new(&device, wgpu::TextureFormat::Rgba8Unorm);
    let mut target = pipeline.new_target(&device);
    let mut url_cache = UrlTextureCache::default();
    let clip = LogicalRect {
        x: 0.0,
        y: 0.0,
        width: 256.0,
        height: 256.0,
    };
    let bounds = LogicalRect {
        x: 8.0,
        y: 8.0,
        width: 48.0,
        height: 32.0,
    };
    let grad_surface = QuadSurfacePaint {
        background_image: Some(BackgroundImage::Gradient(CssGradient::Linear(
            LinearGradient {
                angle_deg: 90.0,
                stops: vec![
                    GradientStop {
                        position: 0.0,
                        color: [1.0, 0.0, 0.0, 1.0].into(),
                    },
                    GradientStop {
                        position: 1.0,
                        color: [0.0, 0.0, 1.0, 1.0].into(),
                    },
                ],
            },
        ))),
        ..Default::default()
    };

    target.begin_frame(1.0);
    for _ in 0..10 {
        let idx = pipeline
            .push(
                &mut target,
                &device,
                &queue,
                &mut url_cache,
                bounds,
                clip,
                super::clip::FragmentClip::PASS,
                super::clip::IDENTITY_AFFINE,
                [0.0, 0.0],
                None,
                None,
                0.0,
                [0.0; 4],
                None,
                1.0,
                &grad_surface,
            )
            .unwrap();
        assert_eq!(target.paint_index_of(idx), 1);
    }
    assert_eq!(target.paint.len(), 2);

    let dashed_surface = QuadSurfacePaint {
        border_styles: [1, 1, 1, 1],
        ..Default::default()
    };
    for _ in 0..5 {
        let idx = pipeline
            .push(
                &mut target,
                &device,
                &queue,
                &mut url_cache,
                bounds,
                clip,
                super::clip::FragmentClip::PASS,
                super::clip::IDENTITY_AFFINE,
                [0.0, 0.0],
                None,
                Some(PaintColor::srgb([1.0, 1.0, 1.0, 1.0])),
                2.0,
                [0.0; 4],
                None,
                1.0,
                &dashed_surface,
            )
            .unwrap();
        assert_eq!(target.paint_index_of(idx), 2);
    }
    assert_eq!(target.paint.len(), 3);

    // Per-side border colors, outline, and motion opacity must allocate non-zero slots.
    let per_side_surface = QuadSurfacePaint {
        border_widths: [2.0; 4],
        border_colors: [
            Some([1.0, 0.0, 0.0, 1.0].into()),
            Some([0.0, 1.0, 0.0, 1.0].into()),
            Some([0.0, 0.0, 1.0, 1.0].into()),
            Some([1.0, 1.0, 0.0, 1.0].into()),
        ],
        ..Default::default()
    };
    let per_side_idx = pipeline
        .push(
            &mut target,
            &device,
            &queue,
            &mut url_cache,
            bounds,
            clip,
            super::clip::FragmentClip::PASS,
            super::clip::IDENTITY_AFFINE,
            [0.0, 0.0],
            None,
            None,
            0.0,
            [0.0; 4],
            None,
            1.0,
            &per_side_surface,
        )
        .unwrap();
    assert_ne!(target.paint_index_of(per_side_idx), 0);

    let outline_surface = QuadSurfacePaint {
        outline_width: 2.0,
        outline_color: Some([1.0, 1.0, 0.0, 1.0].into()),
        ..Default::default()
    };
    let outline_idx = pipeline
        .push(
            &mut target,
            &device,
            &queue,
            &mut url_cache,
            bounds,
            clip,
            super::clip::FragmentClip::PASS,
            super::clip::IDENTITY_AFFINE,
            [0.0, 0.0],
            None,
            None,
            0.0,
            [0.0; 4],
            None,
            1.0,
            &outline_surface,
        )
        .unwrap();
    assert_ne!(target.paint_index_of(outline_idx), 0);

    target.set_motion((0, 7), [0.0, 0.0]);
    let opacity_idx = pipeline
        .push(
            &mut target,
            &device,
            &queue,
            &mut url_cache,
            bounds,
            clip,
            super::clip::FragmentClip::PASS,
            super::clip::IDENTITY_AFFINE,
            [0.0, 0.0],
            Some(PaintColor::srgb([1.0, 1.0, 1.0, 1.0])),
            None,
            0.0,
            [0.0; 4],
            None,
            1.0,
            &QuadSurfacePaint::default(),
        )
        .unwrap();
    target.set_motion((0, 0), [0.0, 0.0]);
    let opacity_paint = target.paint_index_of(opacity_idx);
    assert_ne!(opacity_paint, 0);
    assert_eq!(target.paint.pending()[opacity_paint as usize]._pad_tail1, 7);

    // Custom background_material, border_material, and presentation_masks must never use slot 0.
    let mat = MaterialRef::new(MaterialProgram::new(
        "// slot_check\nfn material(i:MaterialInput)->vec4<f32>{return vec4<f32>(0.,1.,0.,1.);}",
    ));
    let bg_mat_idx = pipeline
        .push(
            &mut target,
            &device,
            &queue,
            &mut url_cache,
            bounds,
            clip,
            super::clip::FragmentClip::PASS,
            super::clip::IDENTITY_AFFINE,
            [0.0, 0.0],
            Some(PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
            None,
            0.0,
            [0.0; 4],
            None,
            1.0,
            &QuadSurfacePaint {
                background_material: Some(mat.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_ne!(target.paint_index_of(bg_mat_idx), 0);

    let br_mat_idx = pipeline
        .push(
            &mut target,
            &device,
            &queue,
            &mut url_cache,
            bounds,
            clip,
            super::clip::FragmentClip::PASS,
            super::clip::IDENTITY_AFFINE,
            [0.0, 0.0],
            None,
            Some(PaintColor::srgb([1.0, 1.0, 1.0, 1.0])),
            2.0,
            [0.0; 4],
            None,
            1.0,
            &QuadSurfacePaint {
                border_material: Some(mat.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_ne!(target.paint_index_of(br_mat_idx), 0);

    let masked_surface = QuadSurfacePaint {
        presentation_masks: vec![PresentationMaskSample {
            mask: PresentationMask {
                material: mat,
                space: PresentationMaskSpace::Target,
                start: std::time::Duration::ZERO,
                duration: std::time::Duration::from_secs(1),
            },
            progress: 0.4,
            target: nana_ui_core::LogicalRect::new(4.0, 4.0, 40.0, 24.0),
        }],
        ..Default::default()
    };
    let masked_a = pipeline
        .push(
            &mut target,
            &device,
            &queue,
            &mut url_cache,
            bounds,
            clip,
            super::clip::FragmentClip::PASS,
            super::clip::IDENTITY_AFFINE,
            [0.0, 0.0],
            Some(PaintColor::srgb([0.2, 0.4, 0.8, 1.0])),
            None,
            0.0,
            [0.0; 4],
            None,
            1.0,
            &masked_surface,
        )
        .unwrap();
    let masked_b = pipeline
        .push(
            &mut target,
            &device,
            &queue,
            &mut url_cache,
            bounds,
            clip,
            super::clip::FragmentClip::PASS,
            super::clip::IDENTITY_AFFINE,
            [0.0, 0.0],
            Some(PaintColor::srgb([0.2, 0.4, 0.8, 1.0])),
            None,
            0.0,
            [0.0; 4],
            None,
            1.0,
            &masked_surface,
        )
        .unwrap();
    let masked_paint = target.paint_index_of(masked_a);
    assert_ne!(masked_paint, 0);
    assert_eq!(target.paint_index_of(masked_b), masked_paint);
    assert_eq!(
        target.paint.pending()[masked_paint as usize].presentation0,
        [0.4, 1.0, 0.0, 0.0]
    );
    assert_eq!(
        target.paint.pending()[masked_paint as usize].target0,
        [4.0, 4.0, 40.0, 24.0]
    );
}

#[cfg(test)]
#[test]
fn plain_fast_path_matches_extended_path_pixel_for_pixel() {
    use nana_ui_core::PaintColor;

    let (device, queue) = quad_paint_test_device();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut pipeline = QuadPipeline::new(&device, format);
    let url_cache = UrlTextureCache::default();
    let motion = super::motion::MotionGpuResources::new(&device, pipeline.motion_layout());
    let mut render_with_paint_index = |force_extended: bool| -> Vec<u8> {
        let mut target = pipeline.new_target(&device);
        let mut cache = UrlTextureCache::default();
        target.begin_frame(1.0);
        let idx = pipeline
            .push(
                &mut target,
                &device,
                &queue,
                &mut cache,
                LogicalRect {
                    x: 12.0,
                    y: 12.0,
                    width: 40.0,
                    height: 36.0,
                },
                LogicalRect {
                    x: 0.0,
                    y: 0.0,
                    width: 64.0,
                    height: 64.0,
                },
                super::clip::FragmentClip::PASS,
                super::clip::IDENTITY_AFFINE,
                [0.0, 0.0],
                Some(PaintColor::srgb([0.2, 0.5, 0.9, 0.85])),
                Some(PaintColor::srgb([0.9, 0.2, 0.3, 1.0])),
                3.0,
                [8.0, 12.0, 4.0, 10.0],
                Some(ComponentElevation {
                    offset_x: 2.0,
                    offset_y: 3.0,
                    blur_radius: 5.0,
                    spread_radius: 1.0,
                    color: PaintColor::srgb([0.0, 0.0, 0.0, 0.6]),
                    inset: false,
                }),
                0.9,
                &QuadSurfacePaint::default(),
            )
            .unwrap();
        assert_eq!(target.paint_index_of(idx), 0);
        if force_extended {
            let border = pack_color(Some(PaintColor::srgb([0.9, 0.2, 0.3, 1.0])), 0.9);
            let slot = QuadPaintData {
                border_color_right: border,
                border_color_bottom: border,
                border_color_left: border,
                ..Default::default()
            };
            let paint_idx =
                intern_paint(target.paint.pending_mut(), &mut target.paint_intern, slot);
            assert_eq!(paint_idx, 1);
            target.instances.pending_mut()[idx as usize].snap_paint[1] = paint_idx;
        }
        pipeline.upload(
            &mut target,
            &device,
            &queue,
            &url_cache,
            [64, 64],
            1.0,
            None,
        );
        let (tex, view) = super::tests::test_copy_target(&device, format, 64, 64);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("quad fast vs extended"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pipeline.draw(
                &target,
                &mut pass,
                0..target.pending_len(),
                PhysicalRect {
                    x: 0,
                    y: 0,
                    width: 64,
                    height: 64,
                },
                motion.dummy_bind_group(),
                None,
            );
        }
        super::tests::readback_rgba(&device, &queue, encoder, &tex, 64, 64)
    };
    let fast_px = render_with_paint_index(false);
    let extended_px = render_with_paint_index(true);
    assert_eq!(fast_px, extended_px);
}

#[cfg(test)]
#[test]
fn pack_paint_sets_mask_flag() {
    use nana_ui_core::{CssGradient, GradientStop, LinearGradient};
    use nana_ui_scene::QuadSurfacePaint;

    let (device, queue) = quad_paint_test_device();
    let surface = QuadSurfacePaint {
        mask: Some(MaskImage::Gradient(CssGradient::Linear(LinearGradient {
            angle_deg: 90.0,
            stops: vec![
                GradientStop {
                    position: 0.0,
                    color: [1.0, 1.0, 1.0, 1.0].into(),
                },
                GradientStop {
                    position: 1.0,
                    color: [1.0, 1.0, 1.0, 0.0].into(),
                },
            ],
        }))),
        ..Default::default()
    };
    let paint = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        64.0,
        64.0,
    );
    assert_ne!(paint.flags & PAINT_MASK, 0, "flags={}", paint.flags);
    assert_eq!(paint.mask_stop_count, 2);
}

#[test]
fn analytic_gradient_stops_are_premultiplied_linear_sc_rgb() {
    use nana_ui_core::{GradientStop, PaintColor};

    let stops = [
        GradientStop {
            position: 0.0,
            color: PaintColor::Srgb {
                rgba: [0.5, 0.25, 0.0, 0.5],
            },
        },
        GradientStop {
            position: 1.0,
            color: PaintColor::LinearScRgb {
                channels: [2.0, -1.0, 0.5],
                alpha: 0.25,
            },
        },
    ];
    let (_, colors, _) = pack_stop_arrays(&stops, stops_interpolate_in_srgb(&stops));
    let first = super::color::pack_paint_color(stops[0].color);
    assert_eq!(
        colors[0],
        [
            first[0] * first[3],
            first[1] * first[3],
            first[2] * first[3],
            first[3],
        ]
    );
    assert_eq!(colors[1], [0.5, -0.25, 0.125, 0.25]);
}

#[test]
fn border_image_gradient_uses_explicit_stop_color_space() {
    use nana_ui_core::{GradientStop, PaintColor};

    let explicit = GradientStop {
        position: 0.0,
        color: PaintColor::Oklch {
            l: 0.72,
            c: 0.19,
            h: Some(42.0),
            alpha: 0.65,
        },
    };
    let expected = super::color::pack_paint_color(explicit.color);
    let resolved = gradient_stop_linear_color(&explicit);
    for (actual, expected) in resolved.into_iter().zip(expected) {
        assert!((actual - expected).abs() <= 1.0e-6);
    }

    let srgb = GradientStop {
        position: 0.0,
        color: [0.5, 0.5, 0.5, 1.0].into(),
    };
    let srgb_expected = pack_linear(srgb.color.to_srgb());
    assert_eq!(gradient_stop_linear_color(&srgb), srgb_expected);
}

#[test]
fn border_image_linear_gradient_keeps_extended_channels_until_upload() {
    use nana_ui_core::{GradientStop, LinearGradient, PaintColor};

    let gradient = LinearGradient {
        angle_deg: 90.0,
        stops: vec![
            GradientStop {
                position: 0.0,
                color: PaintColor::LinearScRgb {
                    channels: [-1.5, 8.0, 0.25],
                    alpha: 0.25,
                },
            },
            GradientStop {
                position: 1.0,
                color: PaintColor::LinearScRgb {
                    channels: [-0.5, 4.0, 1.5],
                    alpha: 1.5,
                },
            },
        ],
    };
    let pixels = rasterize_linear_gradient(&gradient, 2);
    assert_eq!(pixels.len(), 4);
    assert!(pixels.iter().all(|pixel| pixel[0] < 0.0));
    assert!(pixels.iter().all(|pixel| pixel[1] > 1.0));
    assert!(pixels.iter().all(|pixel| pixel[3] <= 1.0));
    assert!(pixels.iter().any(|pixel| pixel[3] < 1.0));
}

#[test]
fn border_image_gradient_cache_key_tracks_explicit_stop_values() {
    use nana_ui_core::{GradientStop, LinearGradient, PaintColor};

    let mut first = LinearGradient {
        angle_deg: 90.0,
        stops: vec![GradientStop {
            position: 0.0,
            color: PaintColor::Oklch {
                l: 0.7,
                c: 0.18,
                h: Some(35.0),
                alpha: 1.0,
            },
        }],
    };
    let first_key = linear_gradient_cache_key(&first);
    first.stops[0].color = PaintColor::Oklch {
        l: 0.7,
        c: 0.18,
        h: Some(36.0),
        alpha: 1.0,
    };
    assert_ne!(first_key, linear_gradient_cache_key(&first));
}

#[test]
fn border_image_gradient_cache_key_includes_all_rasterized_stops() {
    use nana_ui_core::{GradientStop, LinearGradient};

    let mut first = LinearGradient {
        angle_deg: 90.0,
        stops: (0..9)
            .map(|index| GradientStop {
                position: index as f32 / 8.0,
                color: [index as f32 / 8.0, 0.25, 0.5, 1.0].into(),
            })
            .collect(),
    };
    let first_key = linear_gradient_cache_key(&first);
    first.stops[8].color = [0.75, 0.25, 0.5, 1.0].into();
    assert_ne!(first_key, linear_gradient_cache_key(&first));
}

#[cfg(test)]
#[test]
fn pack_paint_resolves_radial_mask_px_center_against_used_box() {
    use nana_ui_core::{CssGradient, GradientStop, LengthSpec, RadialGradient};
    use nana_ui_scene::QuadSurfacePaint;

    let (device, queue) = quad_paint_test_device();
    let surface = QuadSurfacePaint {
        mask: Some(MaskImage::Gradient(CssGradient::Radial(RadialGradient {
            circle: true,
            center: [LengthSpec::Px(10.0), LengthSpec::Px(20.0)],
            stops: vec![
                GradientStop {
                    position: 0.0,
                    color: [1.0, 1.0, 1.0, 1.0].into(),
                },
                GradientStop {
                    position: 1.0,
                    color: [1.0, 1.0, 1.0, 0.0].into(),
                },
            ],
        }))),
        ..Default::default()
    };
    let paint = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        200.0,
        100.0,
    );
    assert_ne!(paint.flags & PAINT_MASK_RADIAL, 0, "flags={}", paint.flags);
    assert!((paint.mask_center_x - 0.05).abs() < 1e-5);
    assert!((paint.mask_center_y - 0.20).abs() < 1e-5);
    let missing = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        0.0,
        100.0,
    );
    assert_eq!(missing.flags & PAINT_MASK, 0, "zero width must fail closed");
}

#[cfg(test)]
#[test]
fn pack_paint_sets_hue_rotate() {
    use nana_ui_core::ColorFilter;
    use nana_ui_scene::QuadSurfacePaint;

    let (device, queue) = quad_paint_test_device();
    let surface = QuadSurfacePaint {
        filter: Some(ColorFilter {
            hue_rotate_deg: 90.0,
            ..Default::default()
        }),
        ..Default::default()
    };
    let paint = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        64.0,
        64.0,
    );
    assert_ne!(paint.flags & PAINT_FILTER, 0, "flags={}", paint.flags);
    assert!((paint.filter_hue - 90.0).abs() < 0.01);
}

#[cfg(test)]
#[test]
fn pack_paint_sets_invert_and_opacity() {
    use nana_ui_core::ColorFilter;
    use nana_ui_scene::QuadSurfacePaint;

    let (device, queue) = quad_paint_test_device();
    let surface = QuadSurfacePaint {
        filter: Some(ColorFilter {
            invert: 1.0,
            opacity: 0.5,
            ..Default::default()
        }),
        ..Default::default()
    };
    let paint = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        64.0,
        64.0,
    );
    assert_ne!(paint.flags & PAINT_FILTER, 0);
    assert!((paint.filter_invert - 1.0).abs() < 0.01);
    assert!((paint.filter_opacity - 0.5).abs() < 0.01);
}

#[cfg(test)]
#[test]
fn pack_paint_packs_dashed_border_styles() {
    use nana_ui_scene::QuadSurfacePaint;

    let (device, queue) = quad_paint_test_device();
    let surface = QuadSurfacePaint {
        border_styles: [1, 2, 1, 0],
        ..Default::default()
    };
    let paint = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        64.0,
        64.0,
    );
    assert_eq!(paint.border_styles, 1 | (2 << 2) | (1 << 4));
}

#[cfg(test)]
#[test]
fn url_dest_for_uv_maps_source_slice() {
    let dest = url_dest_for_uv(0.25, 0.0, 0.75, 0.5);
    let uv0_x = (0.0 - dest[0]) / dest[2];
    let uv1_x = (1.0 - dest[0]) / dest[2];
    let uv0_y = (0.0 - dest[1]) / dest[3];
    let uv1_y = (1.0 - dest[1]) / dest[3];
    assert!((uv0_x - 0.25).abs() < 1.0e-5);
    assert!((uv1_x - 0.75).abs() < 1.0e-5);
    assert!((uv0_y - 0.0).abs() < 1.0e-5);
    assert!((uv1_y - 0.5).abs() < 1.0e-5);
}

#[cfg(test)]
#[test]
fn pack_paint_sets_mask_url_flag_from_png_alpha() {
    use nana_ui_core::MaskImage;
    use nana_ui_scene::QuadSurfacePaint;

    let (device, queue) = quad_paint_test_device();
    let url = alpha_split_png_data_url();
    let surface = QuadSurfacePaint {
        mask: Some(MaskImage::Url(url)),
        ..Default::default()
    };
    let paint = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        64.0,
        64.0,
    );
    assert_ne!(paint.flags & PAINT_MASK, 0, "flags={}", paint.flags);
    assert_ne!(paint.flags & PAINT_MASK_URL, 0, "flags={}", paint.flags);
}

#[cfg(test)]
#[test]
fn pack_paint_ignores_unloadable_mask_url() {
    use nana_ui_core::MaskImage;
    use nana_ui_scene::QuadSurfacePaint;

    let (device, queue) = quad_paint_test_device();
    let surface = QuadSurfacePaint {
        mask: Some(MaskImage::Url("nana-missing-mask-image-xyz.png".into())),
        ..Default::default()
    };
    let paint = pack_paint(
        &device,
        &queue,
        &mut UrlTextureCache::default(),
        &surface,
        64.0,
        64.0,
    );
    assert_eq!(
        paint.flags & PAINT_MASK,
        0,
        "unloadable url must not fake a mask"
    );
    assert_eq!(paint.flags & PAINT_MASK_URL, 0);
}

#[cfg(test)]
fn alpha_split_png_data_url() -> String {
    let mut img = image::RgbaImage::new(64, 64);
    for y in 0..64 {
        for x in 0..64 {
            let a = if x < 32 { 255 } else { 0 };
            img.put_pixel(x, y, image::Rgba([255, 255, 255, a]));
        }
    }
    let mut bytes = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut bytes),
        image::ImageFormat::Png,
    )
    .expect("encode mask png");
    use base64::Engine as _;
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

pub(super) struct QuadPipelineTarget {
    uniforms: ShadowUniform<{ std::mem::size_of::<Uniforms>() }>,
    paint: RetainedBuffer<QuadPaintData>,
    fallback_bind_group: Option<wgpu::BindGroup>,
    url_bind_groups: HashMap<String, wgpu::BindGroup>,
    /// The generation of the paint buffer those bind groups name.
    bound_paint: u64,
    /// Keeps the shrink window it shares with `paint`.
    instances: RetainedBuffer<SolidInstance>,
    paint_intern: HashMap<PaintInternKey, u32>,
    pending_urls: Vec<Option<String>>,
    pending_materials: Vec<(u64, u64, bool)>,
    last_surface_paint_index: u32,
    motion_ids: (u32, u32),
    bounds_motion_id: u32,
    motion_origin: [f32; 2],
    /// Whether the groups open around the next quad leave room for its own
    /// filter on the ancestor chain (Issue #324); set per primitive.
    filter_room: bool,
    /// Physical px per logical px this frame: the grid a translated quad's
    /// position is put on (`clip::on_grid`).
    grid_scale: f32,
    /// The scene's corner curve exponent, set each frame before upload.
    corner_exponent: f32,
}

impl QuadPipelineTarget {
    /// The scene's corner curve exponent, for the corners and clips of the
    /// quads pushed this frame.
    pub(super) fn set_corner_exponent(&mut self, exponent: f32) {
        self.corner_exponent = exponent;
    }

    pub(super) fn begin_frame(&mut self, scale: f32) {
        self.grid_scale = scale;
        self.instances.begin_frame();
        self.paint.begin_frame();
        self.paint.push(QuadPaintData::zeroed());
        self.paint_intern.clear();
        self.pending_urls.clear();
        self.pending_materials.clear();
        self.last_surface_paint_index = 0;
        self.motion_ids = (0, 0);
        self.bounds_motion_id = 0;
        self.motion_origin = [0.0, 0.0];
        self.filter_room = true;
    }

    /// GPU motion ids `(transform, opacity)` and the transform overlay pivot
    /// for the primitives pushed next.
    pub(super) fn set_motion(&mut self, ids: (u32, u32), origin: [f32; 2]) {
        self.motion_ids = ids;
        self.motion_origin = origin;
    }

    /// GPU `ClipRectValue` motion descriptor id driving live box bounds & radii
    /// for subsequent quads pushed on this node.
    pub(super) fn set_bounds_motion(&mut self, id: u32) {
        self.bounds_motion_id = id;
    }

    /// `filtering` groups composite a filter around the next quad. At
    /// [`nana_ui_core::ColorFilter::MAX_CHAIN_DEPTH`] its own filter is one
    /// layer too many and it draws unfiltered (Issue #324).
    pub(super) fn set_filtering_groups(&mut self, filtering: usize) {
        self.filter_room = filtering < nana_ui_core::ColorFilter::MAX_CHAIN_DEPTH;
    }

    /// Drop target-local URL bindings after the shared cache publishes a new
    /// image. Bind groups capture a texture view, so retaining them would keep
    /// a target sampling the fallback or a previous resource generation.
    ///
    /// The other thing they capture is the paint buffer: a replaced one is
    /// seen where they are built, by its generation, and takes the fallback
    /// with them.
    pub(super) fn invalidate_image_bindings(&mut self) {
        self.url_bind_groups.clear();
    }

    /// The bind groups held for images by name.
    #[cfg(test)]
    pub(super) fn image_bindings(&self) -> Vec<wgpu::BindGroup> {
        self.url_bind_groups.values().cloned().collect()
    }

    pub(super) fn pending_len(&self) -> u32 {
        self.instances.len() as u32
    }

    pub(super) fn paint_index_of(&self, quad_index: u32) -> u32 {
        self.instances
            .pending()
            .get(quad_index as usize)
            .map_or(0, |instance| instance.snap_paint[1])
    }

    pub(super) const fn last_surface_paint_index(&self) -> u32 {
        self.last_surface_paint_index
    }

    pub(super) fn paint_buffer(&self) -> &wgpu::Buffer {
        self.paint.buffer()
    }

    /// Which allocation [`Self::paint_buffer`] is: what a binding built
    /// against it remembers. No other buffer in the process is ever given
    /// the same one, a rebuilt target's included.
    pub(super) fn paint_buffer_generation(&self) -> u64 {
        self.paint.generation()
    }

    /// Bring each buffer to what a frame needing `instances` and `paint`
    /// rows is given under `resize`. On a snap, the room the vectors beside
    /// each buffer hold past its new capacity goes with it.
    fn resize_buffers(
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
        if self.paint.resize(device, gpu_work, paint, resize) && resize == Resize::SnapToFit {
            self.paint_intern.clear();
            self.paint_intern.shrink_to(self.paint.capacity());
        }
    }
}
