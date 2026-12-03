//! Nana-owned WGPU painter for [`UiScene`].
//!
//! This is the product Scene backend. It paints [`UiScene`] through the host GPU.
//! The host owns the [`GpuContext`] and each frame's [`FrameContext`]. HostTexture is sampled in document order
//! inside the current dest (or opacity-group) pass; groups do not open a pass
//! per HostTexture slot.

mod backdrop;
mod buffer_upload;
#[cfg(feature = "charts")]
mod chart;
mod clip;
mod color;
mod dest;
mod frame_plan;
pub(crate) mod host_texture;
mod icon;
pub(crate) mod icon_raster;
mod image_resample;
pub(crate) mod image_url;
mod material;
mod mesh;
pub(crate) mod motion;
#[cfg(target_vendor = "apple")]
mod msl_precompiled;
#[cfg(any(test, not(target_vendor = "apple")))]
mod naga_ir;
mod natural_sizes;
// Only a Windows build loads the stages. The others compile the module for
// its freshness checks, which run wherever the tests do.
#[cfg_attr(not(target_os = "windows"), allow(dead_code, unused_imports))]
mod precompiled;

/// The host texture program, loading its precompiled stages on a device that
/// runs them while they were compiled from it laid out as `layout`.
#[cfg(target_os = "windows")]
pub(crate) fn precompiled_host_texture(
    program: wgsl::Program,
    device: &wgpu::Device,
    layout: u64,
) -> wgsl::Program {
    program.precompiled(
        &precompiled::HOST_TEXTURE,
        precompiled::runs_on_device(device),
        || layout,
    )
}
mod presentation_color;
mod quad;
mod text;

pub use self::material::{MaterialPolicy, set_material_policy};
pub use self::natural_sizes::{ImageNaturalSize, commit_image_natural_sizes};
pub use self::text::SubpixelOrder;
pub use self::text::TextGlyphCounters;
pub(crate) mod url_texture_cache;
mod util;
mod validate;
pub(crate) mod wgsl;

/// What a painter's image caches hold, beside the glyph atlas that
/// [`TextGlyphCounters`] reports. Bytes are texels as allocated by the
/// painter, without driver padding or alignment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScenePainterResourceCounters {
    /// Icon atlases: one per render target, the painter's own included, that
    /// has drawn an icon. A target without icons holds none.
    pub icon_atlases: u64,
    pub icon_atlas_bytes: u64,
    /// Uploaded `url(...)` textures, one per URL and source encoding.
    pub url_textures: u64,
    /// Bytes uploaded for them, every mip level.
    pub url_texture_gpu_bytes: u64,
    /// Decoded levels waiting for upload and source bytes kept for refits.
    pub url_texture_cpu_bytes: u64,
    /// Fetches and decodes still running.
    pub url_pending: u64,
    /// Custom-paint path meshes kept on the GPU, node-local, so that frames
    /// which only move or scale them write no vertex.
    pub path_meshes: u64,
    /// Bytes the vertex and index arenas holding them allocate.
    pub path_mesh_bytes: u64,
}

pub(crate) use clip::{covered_span, is_translation_projective, on_grid};

use std::{sync::Arc, time::Instant};

use nana_gpu::{
    __framework, FrameContext, GpuContext, GpuRenderTarget, GpuSubmission, GpuTextureFormat,
    RetainedWrites,
};
use nana_ui_platform::SharedFetchHost;
use nana_ui_scene::{ScenePrimitiveKind, UiScene};
pub(crate) use url_texture_cache::UrlTextureCache;
use url_texture_cache::egress_of;

use crate::{
    GpuWorkObservation, HostTextureRegistry, PhysicalRect,
    gpu_work::{GpuStageTimings, GpuWorkSink},
    scene_gpu::{
        SceneGpuBatchNode, SceneGpuBatchPassContext, SceneGpuNode, SceneGpuPassContext,
        SceneGpuRenderContext, SceneGpuRenderer, SceneGpuRendererRegistry, ScenePass,
    },
};

pub use image_url::{
    resolve_background_image_url, resolved_resource_is_allowed, set_background_image_url_base,
};
pub use presentation_color::{
    BT709_TO_BT2020, ScenePresentationParameters, hlg_decode, hlg_encode, hlg_eotf, hlg_oetf,
    linear_sc_rgb_to_bt2020, pq_decode, pq_decode_nits, pq_encode, pq_encode_nits, pq_eotf,
    pq_oetf, tone_map_headroom_rgb,
};
pub use validate::ScenePaintError;
#[allow(dead_code)]
pub type ScenePainterError = ScenePaintError;
use validate::validate_scene;

/// The colour a text run takes in its own space: one that is not plain sRGB.
/// Plain sRGB text goes through the glyph runs' 8-bit sRGB colour, as every
/// resolved theme colour does.
fn explicit_text_color(
    color: Option<nana_ui_core::PaintColor>,
) -> Option<nana_ui_core::PaintColor> {
    color.filter(|color| !matches!(color, nana_ui_core::PaintColor::Srgb { .. }))
}

/// What a text, icon or spinner with no colour of its own paints.
const BLACK: nana_ui_core::PaintColor = nana_ui_core::PaintColor::srgb([0.0, 0.0, 0.0, 1.0]);

/// Final surface encoding for the linear-scRGB Scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScenePresentationColorSpace {
    Srgb,
    DisplayP3,
    ExtendedSrgbLinear,
    ExtendedSrgb,
    ExtendedDisplayP3,
    /// BT.2100 HDR10 signal: BT.2020 primaries with absolute PQ encoding.
    Bt2100Pq,
    /// BT.2100 HLG signal: BT.2020 primaries with relative HLG encoding.
    Bt2100Hlg,
}

/// Host-resolved target profile. Scene primitives are always composed as
/// premultiplied linear scRGB; this describes only the output boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScenePresentationProfile {
    pub target_format: GpuTextureFormat,
    pub color_space: ScenePresentationColorSpace,
    /// Keep a linear fp16 working target when a requested HDR profile fell
    /// back to SDR, so the final pass can still apply its highlight shoulder.
    pub force_float_working: bool,
    /// Compatibility mode for offscreen/test callers that historically pass
    /// a non-sRGB unorm target and expect the linear Scene bytes directly.
    direct_linear: bool,
}

/// Keep the clear used for the linear working target and the clear used for
/// the presentation target identical, even when a public viewport was built
/// from malformed input. RGB remains extended (negative and over-white are
/// valid scRGB values), while alpha is a finite coverage value.
fn normalize_clear_color(mut color: [f32; 4]) -> [f32; 4] {
    for channel in &mut color {
        if !channel.is_finite() {
            *channel = 0.0;
        }
    }
    color[3] = color[3].clamp(0.0, 1.0);
    color
}

fn clear_color_is_extended(color: [f32; 4]) -> bool {
    const EPS: f32 = 1.0e-3;
    if color[3].is_finite() && color[3] <= 0.0 {
        return false;
    }
    color[..3]
        .iter()
        .any(|c| c.is_finite() && (*c < -EPS || *c > 1.0 + EPS))
}

fn scene_uses_float_host_texture(
    scene: &UiScene,
    host_textures: Option<&HostTextureRegistry>,
) -> bool {
    let Some(host_textures) = host_textures else {
        return false;
    };
    let Ok(plan) = scene.frame_plan() else {
        return false;
    };
    plan.custom_nodes.iter().any(|id| {
        scene
            .primitive(*id)
            .and_then(|primitive| match &primitive.kind {
                ScenePrimitiveKind::Custom { node, .. }
                    if node.renderer.as_ref() == "nana.host-texture" =>
                {
                    host_textures.get(node.resource.as_ref())
                }
                _ => None,
            })
            .is_some_and(|binding| binding.texture.format() == GpuTextureFormat::RGBA16_FLOAT)
    })
}

impl ScenePresentationProfile {
    pub(crate) fn effective_for_frame(
        self,
        scene: &UiScene,
        clear_color: [f32; 4],
        host_textures: Option<&HostTextureRegistry>,
    ) -> Self {
        if self.is_direct_linear() || self.requires_float_working_target() {
            return self;
        }
        if scene.has_extended_color()
            || clear_color_is_extended(clear_color)
            || scene_uses_float_host_texture(scene, host_textures)
        {
            self.with_force_float_working()
        } else {
            self
        }
    }

    /// Construct a host presentation profile. Scene composition stays in
    /// linear scRGB; the selected colour space is applied exactly once at the
    /// surface boundary. For a native surface, pass the format/colour-space
    /// pair returned by its capability table; offscreen callers may choose an
    /// untyped target when they want the painter to own the transfer function.
    /// BT.2100 PQ/HLG profiles should use an untyped target; the surface
    /// resolver only negotiates those encodings on untyped formats.
    pub const fn new(
        target_format: GpuTextureFormat,
        color_space: ScenePresentationColorSpace,
    ) -> Self {
        Self {
            target_format,
            color_space,
            force_float_working: false,
            direct_linear: false,
        }
    }

    pub const fn sdr(target_format: GpuTextureFormat) -> Self {
        Self {
            target_format,
            color_space: ScenePresentationColorSpace::Srgb,
            force_float_working: false,
            direct_linear: false,
        }
    }

    pub(crate) fn legacy_linear(target_format: GpuTextureFormat) -> Self {
        Self {
            target_format,
            color_space: ScenePresentationColorSpace::Srgb,
            force_float_working: false,
            direct_linear: !target_format.is_srgb(),
        }
    }

    pub(crate) const fn is_direct_linear(self) -> bool {
        self.direct_linear
    }

    pub const fn with_force_float_working(self) -> Self {
        Self {
            force_float_working: true,
            ..self
        }
    }

    pub(crate) fn requires_float_working_target(self) -> bool {
        !self.direct_linear
            && (self.force_float_working
                || !matches!(
                    (self.color_space, self.target_format.is_srgb()),
                    (ScenePresentationColorSpace::Srgb, true)
                ))
    }

    pub fn working_format(self) -> GpuTextureFormat {
        if self.requires_float_working_target() {
            GpuTextureFormat::RGBA16_FLOAT
        } else {
            self.target_format
        }
    }
}

/// Validate `requested` against `gpu`'s renderable, blendable, and filterable
/// format capabilities before any pipeline or render target is created.
///
/// When an optional float working target (`RGBA16_FLOAT`) is requested or
/// auto-promoted on a device that cannot render, blend, and filter `Rgba16Float`,
/// this cleanly falls back to a direct target profile when `target_format` is
/// blendable+filterable and emits `gpu.format.fallback`. If `target_format`
/// itself is unrenderable, returns `Err(ScenePaintError::UnsupportedFormat)`.
pub(crate) fn negotiate_presentation_for_gpu(
    gpu: &GpuContext,
    requested: ScenePresentationProfile,
) -> Result<ScenePresentationProfile, ScenePaintError> {
    let target_raw = __framework::format_to_wgpu(requested.target_format);
    if !__framework::supports_renderable_format(gpu, target_raw, false, false) {
        return Err(ScenePaintError::UnsupportedFormat {
            format: requested.target_format,
            detail: String::from("target format does not support RENDER_ATTACHMENT on this device"),
        });
    }
    let working = requested.working_format();
    let working_raw = __framework::format_to_wgpu(working);
    if __framework::supports_renderable_format(gpu, working_raw, true, true) {
        return Ok(requested);
    }
    if working != requested.target_format
        && __framework::supports_renderable_format(gpu, target_raw, true, true)
    {
        nana_diagnostics::event!(nana_diagnostics::framework::gpu::FORMAT_FALLBACK);
        return Ok(if requested.target_format.is_srgb() {
            ScenePresentationProfile::sdr(requested.target_format)
        } else {
            ScenePresentationProfile::legacy_linear(requested.target_format)
        });
    }
    Err(ScenePaintError::UnsupportedFormat {
        format: working,
        detail: String::from(
            "working format does not support renderable, blendable, filterable attachments on this device",
        ),
    })
}

impl ScenePresentationProfile {
    /// Surface clear matching the final presentation transfer.  The dynamic
    /// HDR parameters are deliberately supplied separately from the profile:
    /// changing display headroom must not invalidate a painter/pipeline cache
    /// keyed by [`ScenePresentationProfile`].
    #[allow(clippy::excessive_precision)]
    pub(crate) fn surface_clear_with_parameters(
        self,
        color: [f32; 4],
        encoding: AlphaEncoding,
        parameters: ScenePresentationParameters,
    ) -> wgpu::Color {
        let color = normalize_clear_color(color);
        if self.is_direct_linear() {
            return wgpu::Color {
                r: (color[0] * color[3]) as f64,
                g: (color[1] * color[3]) as f64,
                b: (color[2] * color[3]) as f64,
                a: color[3] as f64,
            };
        }
        let alpha = color[3].clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return wgpu::Color::TRANSPARENT;
        }
        let mut rgb = [color[0], color[1], color[2]];
        let sdr_space = matches!(
            self.color_space,
            ScenePresentationColorSpace::Srgb | ScenePresentationColorSpace::DisplayP3
        );
        let headroom = if self.force_float_working || sdr_space {
            1.0
        } else {
            parameters.headroom()
        };
        let gamut_transform = self.force_float_working || sdr_space;
        let encode = |value: f32| {
            let sign = value.signum();
            let absolute = value.abs();
            sign * if absolute <= 0.0031308 {
                absolute * 12.92
            } else {
                1.055 * absolute.powf(1.0 / 2.4) - 0.055
            }
        };
        let decode = |value: f32| {
            let sign = value.signum();
            let absolute = value.abs();
            sign * if absolute <= 0.04045 {
                absolute / 12.92
            } else {
                ((absolute + 0.055) / 1.055).powf(2.4)
            }
        };
        if matches!(self.color_space, ScenePresentationColorSpace::Srgb)
            && !self.force_float_working
            && encoding == AlphaEncoding::Linear
            && self.target_format.is_srgb()
            && !clear_color_is_extended(color)
        {
            return wgpu::Color {
                r: (color[0] * alpha) as f64,
                g: (color[1] * alpha) as f64,
                b: (color[2] * alpha) as f64,
                a: alpha as f64,
            };
        }
        if self.force_float_working || sdr_space {
            // SDR output has no room above white whatever the display reports:
            // scale over-white highlights as a whole to preserve hue.
            rgb = tone_map_headroom_rgb(rgb, 1.0);
        } else if matches!(
            self.color_space,
            ScenePresentationColorSpace::ExtendedSrgbLinear
                | ScenePresentationColorSpace::ExtendedSrgb
                | ScenePresentationColorSpace::ExtendedDisplayP3
                | ScenePresentationColorSpace::Bt2100Pq
                | ScenePresentationColorSpace::Bt2100Hlg
        ) {
            // All HDR profiles share the same scene-linear shoulder.  The
            // extended-scRGB targets keep their linear intermediate, while
            // PQ/HLG then apply their transfer function below.  Keeping this
            // mapping here makes headroom=1 the SDR-limit behaviour for every
            // HDR output contract.
            rgb = tone_map_headroom_rgb(rgb, headroom);
        }
        if matches!(
            self.color_space,
            ScenePresentationColorSpace::DisplayP3 | ScenePresentationColorSpace::ExtendedDisplayP3
        ) {
            rgb = presentation_color::linear_srgb_to_p3(rgb);
        }
        if gamut_transform {
            rgb = presentation_color::gamut_map_rgb(rgb);
        }
        if matches!(
            self.color_space,
            ScenePresentationColorSpace::ExtendedSrgbLinear
        ) {
            let white = parameters.extended_linear_white();
            rgb = rgb.map(|value| value * white);
        }
        let encoded = match self.color_space {
            ScenePresentationColorSpace::ExtendedSrgbLinear => rgb,
            ScenePresentationColorSpace::Bt2100Pq => {
                let rgb = presentation_color::gamut_map_bt2020_rgb(linear_sc_rgb_to_bt2020(rgb));
                rgb.map(|value| pq_encode_nits(value * parameters.reference_white_nits()))
            }
            ScenePresentationColorSpace::Bt2100Hlg => {
                let rgb = presentation_color::gamut_map_bt2020_rgb(linear_sc_rgb_to_bt2020(rgb));
                presentation_color::hlg_encode_display(
                    rgb.map(|value| value * parameters.reference_white_nits() / 1_000.0),
                )
            }
            _ => rgb.map(encode),
        };
        let linear_premult = rgb.map(|value| value * alpha);
        let encoded_premult = encoded.map(|value| value * alpha);
        let output = if matches!(
            self.color_space,
            ScenePresentationColorSpace::ExtendedSrgbLinear
        ) {
            // Extended-linear targets own no transfer function. Keep the
            // tone-mapped scene value linear, including for gamma alpha;
            // shader mode 2 follows this same raw-linear contract.
            linear_premult
        } else if matches!(
            self.color_space,
            ScenePresentationColorSpace::Bt2100Pq | ScenePresentationColorSpace::Bt2100Hlg
        ) {
            // BT.2100 surfaces carry the transfer-encoded signal directly.
            // They are normally untyped RGB10A2/FP16; applying an sRGB
            // attachment transfer to a PQ/HLG code would be incorrect. If a
            // caller constructs an invalid typed-sRGB combination manually,
            // pre-decode the clear so the attachment's OETF still produces
            // the requested BT.2100 code.
            if self.target_format.is_srgb() {
                encoded_premult.map(decode)
            } else {
                encoded_premult
            }
        } else if self.target_format.is_srgb() && encoding == AlphaEncoding::Gamma {
            // A typed sRGB attachment applies its OETF in hardware. Gamma
            // alpha therefore stores the encoded-straight colour multiplied
            // by alpha, and the CPU clear must provide the corresponding
            // linear attachment value.
            encoded_premult.map(decode)
        } else if self.target_format.is_srgb() {
            // Linear alpha stores OETF(linear * alpha) in the typed target;
            // its hardware transfer performs that OETF after the clear.
            linear_premult
        } else if encoding == AlphaEncoding::Gamma {
            encoded_premult
        } else {
            // Unorm P3/extended targets have no hardware transfer. Match the
            // presentation shader's Linear path: encode the premultiplied
            // linear value, rather than encoding straight colour first.
            linear_premult.map(encode)
        };
        wgpu::Color {
            r: output[0] as f64,
            g: output[1] as f64,
            b: output[2] as f64,
            a: alpha as f64,
        }
    }
}

use backdrop::BackdropPipeline;
use clip::{
    FragmentClip, LogicalRect, PaintOrigin, extra_fragment_clips, intersect_physical,
    mesh_extra_fragment_clips, overlaps_physical, paint_origin, physical_bounds, transformed_aabb,
    transformed_aabb_projective, union_physical,
};
pub(crate) use color::{pack_linear, pack_paint_color};
use dest::{DestPassCounts, DestTarget, GroupSlot, PrefixSplit};
use host_texture::{HostTexturePipeline, PreparedHostTexture};
use icon::{IconPipeline, PreparedIcon};
use mesh::{MeshPipeline, MeshRange, PathRange};
use motion::{MotionGpuResources, eval_format_for_gpu};
use quad::QuadPipeline;
use text::{PreparedText, TextPipeline, TextProgram};

#[derive(Clone, Copy, PartialEq)]
pub struct ScenePaintViewport {
    /// Scene dest rect size in logical pixels.
    pub logical_size: [f32; 2],
    /// Full target texture size in physical pixels.
    pub physical_size: [u32; 2],
    pub scale_factor: f32,
    pub scene_origin: [f32; 2],
    /// Logical position of scene (0, 0) on the target.
    pub target_origin: [f32; 2],
    /// Straight linear RGBA used to clear the scene. A theme colour is sRGB
    /// and has to be converted first; the painter premultiplies it for the
    /// internal render target.
    pub clear_color: [f32; 4],
    /// Clear the whole target; otherwise keep existing pixels (`LoadOp::Load`).
    pub clear: bool,
}

/// Paints [`UiScene`]s into the host's targets.
///
/// One painter can serve every presentation profile on its device. What a
/// profile does not change is its core and is shared: the text engine with
/// its shape and raster caches and glyph atlas, the URL images (bucketed by
/// source encoding), the motion resources and every target's retained state,
/// which includes an icon atlas of its own. What a working format changes is
/// a pipeline set, built on first use and kept while the format is painted.
///
/// Targets painted into one frame read the shared glyph atlas and motion
/// buffers when that frame is submitted, so every paint after the first
/// records their uploads in the encoder, behind the passes before it.
/// Shared device/format pipelines, caches, and transient encode scratch for
/// [`SceneWgpuPainter`], separated from `targets` so `paint_recorded` can
/// borrow both disjointly.
struct PainterCore {
    gpu: GpuContext,
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Surface format. Scene pipelines use `working_format` for wide/HDR
    /// profiles and write the final encoding only in the presentation pass.
    format: wgpu::TextureFormat,
    working_format: wgpu::TextureFormat,
    configured_presentation: ScenePresentationProfile,
    presentation: ScenePresentationProfile,
    // The active `PipelineSet` is spread over `quads`, `meshes`, the
    // programs inside `icons` and `text`, `host_textures`, `backdrop` and
    // `charts`; the atlases beside those programs are core.
    quads: QuadPipeline,
    motion: MotionGpuResources,
    meshes: MeshPipeline,
    icons: IconPipeline,
    text: TextPipeline,
    host_textures: HostTexturePipeline,
    /// `url(...)` images for quads and HostTexture masks alike: a URL both
    /// use is fetched, decoded, uploaded and retained once per painter.
    /// Shared by every target; target-local bindings follow `image_revision`.
    url_cache: UrlTextureCache,
    backdrop: BackdropPipeline,
    /// Built on the first chart this painter draws.
    #[cfg(feature = "charts")]
    charts: Option<chart::ChartPipeline>,
    /// Built with the other pipeline families, for the dest of this
    /// painter's own profile.
    dest_pipelines: Option<dest::DestPipelines>,
    last_gpu_work: Option<GpuWorkObservation>,
    last_gpu_timings: Option<GpuStageTimings>,
    last_dest_pass_counts: Option<DestPassCounts>,
    /// The frame the last paint was recorded in. A paint into the same one
    /// copies its shared atlas/motion uploads in order, not ahead of the frame.
    last_frame: Option<nana_gpu::FrameId>,
    /// A stroke's points put at its node's origin, reused every stroke.
    placed_points: Vec<[f32; 2]>,
    encode_scratch: EncodeScratch,
    image_revision: u64,
    material_revision: u64,
    /// The host's waker, counting into `materials_ready` first; see
    /// [`SceneWgpuPainter::set_material_waker`].
    material_waker: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Material pipelines this painter waited for that are ready, and how
    /// many of them it has painted since.
    materials_ready: Arc<std::sync::atomic::AtomicU64>,
    materials_painted: u64,
    /// Egress for `url(...)` loads of the scenes painted next.
    fetch_host: Option<SharedFetchHost>,
    /// True when the most recent encoded `paint` / `paint_target` used partial-
    /// damage incremental rendering (`LoadOp::Load` + scissored commands).
    last_frame_used_partial_damage: bool,
}

impl PainterCore {
    fn new_target_resources(&self) -> TargetResources {
        TargetResources {
            cache: frame_plan::TargetFrameCache::default(),
            quads: self.quads.new_target(&self.device),
            meshes: self.meshes.new_target(&self.device),
            icons: self.icons.new_target(&self.device),
            text: self.text.new_target(&self.device),
            backdrop: self.backdrop.new_target(&self.device),
            #[cfg(feature = "charts")]
            charts: chart::ChartPipelineTarget::default(),
            host_textures: host_texture::GpuTextureTarget::default(),
            clear_rect: dest::ClearRectTarget::default(),
            dest: None,
            painted_demand: Default::default(),
            natural_sizes: Default::default(),
            image_revision: self.image_revision,
            material_revision: self.material_revision,
            bound_fetch_host: None,
        }
    }

    fn adopt_material_waker(&mut self) {
        if let Some(wake) = &self.material_waker {
            self.quads.set_material_waker(Arc::clone(wake));
            self.text.set_material_waker(Arc::clone(wake));
        }
    }

    fn refresh_image_resources(&mut self) -> bool {
        // A material compiled since the last paint: the batch drew natively
        // where it now shades, so neither it nor the painted dest is current.
        let ready = self
            .materials_ready
            .load(std::sync::atomic::Ordering::Acquire);
        let materials = ready != self.materials_painted;
        if materials {
            self.materials_painted = ready;
            self.material_revision = self.material_revision.wrapping_add(1);
            self.image_revision = self.image_revision.wrapping_add(1);
        }
        if !self.url_cache.poll() {
            return materials;
        }
        self.image_revision = self.image_revision.wrapping_add(1);
        true
    }
}

pub struct SceneWgpuPainter {
    core: PainterCore,
    targets: std::collections::HashMap<RenderTargetId, TargetResources>,
    /// The pipeline sets of the working formats not painted right now.
    pipeline_sets: std::collections::HashMap<PipelineSetKey, PipelineSet>,
    /// Targets whose retained GPU state was recorded into a frame that was
    /// later dropped instead of submitted; rebuilt before their next paint.
    /// Keyed by [`RenderTargetId`].
    retained_targets: RetainedWrites,
    /// The same for [`DEFAULT_TARGET_ID`], in a ledger of its own so no host id
    /// can alias it.
    retained_default: RetainedWrites,
    /// Shared atlas/motion uploads copied in a frame's encoder. A dropped
    /// frame invalidates the corresponding CPU upload cache.
    retained_shared: RetainedWrites,
    #[cfg(test)]
    _test_gpu_guard: Option<crate::test_gpu::GpuTestGuard>,
}

/// How a paint stores its premultiplied pixels. Blending is linear either
/// way; a window compositor, though, reads a surface as `enc(color) * alpha`
/// and shows the linear `enc(color * alpha)` too bright wherever alpha is low.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AlphaEncoding {
    /// `enc(color * alpha)`: for offscreen readers and opaque surfaces.
    #[default]
    Linear,
    /// `enc(color) * alpha`: for a surface a compositor blends. Opaque pixels
    /// match [`Self::Linear`]; a target that is not sRGB keeps that too.
    Gamma,
}

/// Immutable per-paint options replacing global mutable painter setters.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScenePaintOptions {
    pub alpha: AlphaEncoding,
    pub text_aa: Option<SubpixelOrder>,
    pub damage: Option<PhysicalRect>,
    pub presentation: ScenePresentationParameters,
}

#[derive(Clone, Copy, PartialEq)]
struct PaintedDest {
    instance: u64,
    presentation_epoch: u64,
    /// What [`SceneWgpuPainter::paint`]'s own state was painted for; a target
    /// of [`SceneWgpuPainter::paint_target`] keeps one profile for life.
    presentation: ScenePresentationProfile,
    viewport: ScenePaintViewport,
    size: [u32; 2],
    alpha: AlphaEncoding,
    text_aa: Option<SubpixelOrder>,
}

/// Host-owned identity for a window or offscreen presentation target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RenderTargetId(pub u64);

/// Target id behind [`SceneWgpuPainter::paint`]; tracked in
/// [`SceneWgpuPainter::retained_default`] so no caller target id can alias it.
pub(crate) const DEFAULT_TARGET_ID: RenderTargetId = RenderTargetId(u64::MAX);
const DEFAULT_TARGET: u64 = 0;
const SHARED_ATLAS: u64 = 0;
const SHARED_MOTION: u64 = 1;

struct TargetResources {
    cache: frame_plan::TargetFrameCache,
    quads: quad::QuadPipelineTarget,
    meshes: mesh::MeshPipelineTarget,
    icons: icon::IconPipelineTarget,
    text: text::TextPipelineTarget,
    backdrop: backdrop::BackdropPipelineTarget,
    #[cfg(feature = "charts")]
    charts: chart::ChartPipelineTarget,
    host_textures: host_texture::GpuTextureTarget,
    clear_rect: dest::ClearRectTarget,
    dest: Option<DestTarget>,
    painted_demand: crate::painted_demand::PaintedChannel,
    natural_sizes: natural_sizes::NaturalSizes,
    image_revision: u64,
    material_revision: u64,
    bound_fetch_host: Option<SharedFetchHost>,
}

#[derive(Default)]
struct EncodeScratch {
    commands: Vec<DrawCommand>,
    group_stack: Vec<nana_ui_scene::OpacityGroup>,
    group_slots: Vec<dest::GroupSlot>,
    group_extents: Vec<GroupExtent>,
    painter_layers: Vec<nana_ui_runtime::StableNodeId>,
    batching: Batching,
    clip_dests: Vec<FragmentClip>,
    drained_commands: Vec<DrawCommand>,
    group_extent_stack: Vec<(u32, GroupExtent)>,
    encode_stack: Vec<GroupFrame>,
    encode_layer_ready: Vec<bool>,
    max_group_depth: usize,
    glyph_then_quad: bool,
}

impl EncodeScratch {
    fn begin_build(&mut self) {
        self.commands.clear();
        self.group_stack.clear();
        self.group_slots.clear();
        self.group_extents.clear();
        self.painter_layers.clear();
        self.batching.clear();
        self.max_group_depth = 0;
        self.glyph_then_quad = false;
    }
}

struct BatchView<'a> {
    commands: &'a [DrawCommand],
    max_group_depth: usize,
    group_slots: &'a [dest::GroupSlot],
    glyph_then_quad: bool,
}

/// What a [`PipelineSet`] is compiled for: the working format, and whether
/// the `url(...)` textures its bindings name are uploaded as sRGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct PipelineSetKey {
    working_format: wgpu::TextureFormat,
    srgb_source: bool,
}

impl PipelineSetKey {
    fn of(presentation: ScenePresentationProfile) -> Self {
        Self {
            working_format: __framework::format_to_wgpu(presentation.working_format()),
            srgb_source: !presentation.is_direct_linear(),
        }
    }
}

/// Every pipeline family compiled for one working format. Pipelines come
/// from the device's registry, so a second set of a format another painter
/// already built compiles nothing.
struct PipelineSet {
    quads: QuadPipeline,
    meshes: MeshPipeline,
    icons: wgpu::RenderPipeline,
    text: TextProgram,
    host_textures: HostTexturePipeline,
    backdrop: BackdropPipeline,
    #[cfg(feature = "charts")]
    charts: Option<chart::ChartPipeline>,
}

struct PreparedBatch {
    key: PaintedDest,
    resources: Vec<TextureBindingKey>,
    renderers: Vec<(usize, u64)>,
    image_revision: u64,
    commands: Vec<DrawCommand>,
    max_group_depth: usize,
    group_slots: Vec<dest::GroupSlot>,
    group_extents: Vec<GroupExtent>,
    /// Read off the document order that built `commands`; it cannot be
    /// recovered from the merged list.
    glyph_then_quad: bool,
    /// Text instances name atlas rectangles. Reusing them after the atlas has
    /// evicted or relocated a glyph would sample whatever now owns that
    /// rectangle, so a changed epoch forces the batch to be rebuilt.
    text_placement_epoch: u64,
}

#[derive(Debug, PartialEq, Eq)]
struct TextureBindingKey {
    slot: nana_ui_runtime::TextureSlotName,
    width: u32,
    height: u32,
    alpha: crate::HostTextureAlphaMode,
}

enum DrawCommand {
    Quads {
        range: std::ops::Range<u32>,
        scissor: PhysicalRect,
    },
    Mesh {
        range: MeshRange,
        scissor: PhysicalRect,
    },
    Path {
        range: PathRange,
        scissor: PhysicalRect,
    },
    /// Draw `draw` of the chart in batch slot `slot`.
    #[cfg(feature = "charts")]
    Chart {
        slot: u32,
        draw: u32,
        scissor: PhysicalRect,
    },
    /// A painter layer's mask, applied to the open group before it pops.
    PathMask {
        range: PathRange,
        scissor: PhysicalRect,
        mode: nana_ui_scene::LayerMaskMode,
    },
    Text {
        prepared: PreparedText,
        scissor: PhysicalRect,
    },
    Icon {
        first: usize,
        count: usize,
        scissor: PhysicalRect,
    },
    HostTexture(PreparedHostTexture),
    Custom {
        node: SceneGpuNode,
        renderer: Arc<dyn SceneGpuRenderer>,
        bounds: PhysicalRect,
        clip: PhysicalRect,
    },
    Backdrop {
        index: u32,
    },
    PushGroup {
        layer: usize,
        slot: u32,
    },
    PopGroup,
}

/// Runs `$build` on a scoped thread of its own, or right here when no
/// thread can be started (a target without threads, or none left).
macro_rules! beside {
    ($scope:expr, $name:literal, $build:expr) => {
        match std::thread::Builder::new()
            .name($name.into())
            .spawn_scoped($scope, || $build)
        {
            Ok(handle) => Beside::Thread(handle),
            Err(_) => Beside::Built($build),
        }
    };
}

/// A pipeline family being built by [`beside!`].
enum Beside<'scope, T> {
    Thread(std::thread::ScopedJoinHandle<'scope, T>),
    Built(T),
}

impl<T> Beside<'_, T> {
    /// The family, re-raising a panic from its thread as this thread's own.
    fn join(self) -> T {
        match self {
            Self::Thread(handle) => handle
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Self::Built(value) => value,
        }
    }
}

impl SceneWgpuPainter {
    /// A painter for targets of `format` on `gpu`. Every frame it paints must
    /// come from the same device.
    pub fn try_new(gpu: &GpuContext, format: GpuTextureFormat) -> Result<Self, ScenePaintError> {
        Self::try_new_with_presentation(gpu, ScenePresentationProfile::legacy_linear(format))
    }

    pub fn try_new_with_presentation(
        gpu: &GpuContext,
        presentation: ScenePresentationProfile,
    ) -> Result<Self, ScenePaintError> {
        let presentation = negotiate_presentation_for_gpu(gpu, presentation)?;
        let device = __framework::device(gpu);
        let queue = __framework::queue(gpu);
        let format = __framework::format_to_wgpu(presentation.working_format());
        let policy = gpu.policy();
        // Lazy archive scope: 0 decompressions on warm SharedPipelineRegistry hits,
        // and at most 1 shared decompression across all worker threads when cold.
        #[cfg(target_vendor = "apple")]
        let _msl_scope = msl_precompiled::ArchiveScope::new();
        let precompiled = precompiled::runs_on(gpu, device);
        let (quads, meshes, icons, text, host_textures, backdrop, dest_pipelines) =
            std::thread::scope(|scope| {
                let meshes = beside!(scope, "nana-paint-mesh", {
                    MeshPipeline::try_new_with_policy(device, format, Some(policy), precompiled)
                });
                let icons = beside!(scope, "nana-paint-icon", {
                    IconPipeline::try_new_with_policy(device, format, Some(policy))
                });
                let text = beside!(scope, "nana-paint-text", {
                    (|| -> Result<_, ScenePaintError> {
                        let mut text = TextPipeline::try_new_with_policy(
                            device,
                            queue,
                            format,
                            policy,
                            precompiled,
                        )?;
                        text.try_prewarm_subpixel(device)?;
                        Ok(text)
                    })()
                });
                let dest = beside!(scope, "nana-paint-dest", {
                    dest::DestPipelines::try_new(
                        device,
                        format,
                        __framework::format_to_wgpu(presentation.target_format),
                        presentation,
                        policy,
                    )
                });
                let host_textures = beside!(scope, "nana-paint-host-texture", {
                    HostTexturePipeline::try_new(device, queue, format, policy, gpu)
                });
                let backdrop = beside!(scope, "nana-paint-backdrop", {
                    BackdropPipeline::try_new(device, format, policy)
                });
                let quads =
                    QuadPipeline::try_new_with_policy(device, format, Some(policy), precompiled);
                (
                    quads,
                    meshes.join(),
                    icons.join(),
                    text.join(),
                    host_textures.join(),
                    backdrop.join(),
                    dest.join(),
                )
            });
        let quads = quads?;
        let meshes = meshes?;
        let icons = icons?;
        let text = text?;
        let host_textures = host_textures?;
        let backdrop = backdrop?;
        let dest_pipelines = dest_pipelines?;
        let motion = MotionGpuResources::new_with_policy(
            device,
            quads.motion_layout(),
            Some(policy),
            eval_format_for_gpu(gpu),
        );
        Ok(Self {
            core: PainterCore {
                gpu: gpu.clone(),
                device: device.clone(),
                queue: queue.clone(),
                format,
                working_format: format,
                configured_presentation: presentation,
                presentation,
                quads,
                motion,
                meshes,
                icons,
                text,
                host_textures,
                url_cache: {
                    let mut cache = UrlTextureCache::default();
                    cache.set_srgb_source(!presentation.is_direct_linear());
                    cache.rebind_device(gpu.generation());
                    cache
                },
                backdrop,
                #[cfg(feature = "charts")]
                charts: None,
                dest_pipelines: Some(dest_pipelines),
                last_gpu_work: None,
                last_gpu_timings: None,
                last_dest_pass_counts: None,
                last_frame: None,
                placed_points: Vec::new(),
                encode_scratch: EncodeScratch::default(),
                image_revision: 0,
                material_revision: 0,
                material_waker: None,
                materials_ready: Arc::default(),
                materials_painted: 0,
                fetch_host: None,
                last_frame_used_partial_damage: false,
            },
            targets: std::collections::HashMap::new(),
            pipeline_sets: std::collections::HashMap::new(),
            retained_targets: RetainedWrites::new(),
            retained_default: RetainedWrites::new(),
            retained_shared: RetainedWrites::new(),
            #[cfg(test)]
            _test_gpu_guard: None,
        })
    }

    /// A painter for targets of `format` on `gpu`. Every frame it paints must
    /// come from the same device.
    pub fn new(gpu: &GpuContext, format: GpuTextureFormat) -> Self {
        Self::try_new(gpu, format).expect("built-in scene painter pipelines initialize")
    }

    pub fn new_with_presentation(gpu: &GpuContext, presentation: ScenePresentationProfile) -> Self {
        Self::try_new_with_presentation(gpu, presentation)
            .expect("built-in scene painter pipelines initialize")
    }

    /// Format of the surface/target view passed to [`Self::paint`]. Wide and
    /// HDR profiles may use a different internal [`Self::working_format`].
    pub fn format(&self) -> GpuTextureFormat {
        self.core.configured_presentation.target_format
    }

    /// Format used by Scene primitives and custom GPU nodes while composing.
    /// It is `RGBA16_FLOAT` for wide-gamut/HDR profiles and equals
    /// [`Self::format`] on the ordinary SDR path.
    pub fn working_format(&self) -> GpuTextureFormat {
        __framework::format_from_wgpu(self.core.working_format)
    }

    #[allow(clippy::misnamed_getters)]
    pub fn presentation(&self) -> ScenePresentationProfile {
        self.core.configured_presentation
    }

    /// Paint the next targets for `presentation`. A target keeps the profile
    /// it was first painted with; another profile is another target.
    ///
    /// A profile of the working format in use changes only the final
    /// transfer. One of another format swaps that format's [`PipelineSet`]
    /// in, building it on first use; atlases and caches carry over.
    pub(crate) fn try_select_presentation(
        &mut self,
        presentation: ScenePresentationProfile,
    ) -> Result<(), ScenePaintError> {
        let presentation = negotiate_presentation_for_gpu(&self.core.gpu, presentation)?;
        self.core.configured_presentation = presentation;
        self.try_apply_presentation(presentation)
    }

    #[cfg(test)]
    pub(crate) fn select_presentation(&mut self, presentation: ScenePresentationProfile) {
        self.try_select_presentation(presentation)
            .expect("select presentation pipelines");
    }

    fn try_apply_presentation(
        &mut self,
        presentation: ScenePresentationProfile,
    ) -> Result<(), ScenePaintError> {
        let presentation = negotiate_presentation_for_gpu(&self.core.gpu, presentation)?;
        if presentation == self.core.presentation {
            return Ok(());
        }
        let current = PipelineSetKey::of(self.core.presentation);
        let next = PipelineSetKey::of(presentation);
        if next != current {
            let mut set = match self.pipeline_sets.remove(&next) {
                Some(set) => set,
                None => self.try_build_pipeline_set(next.working_format)?,
            };
            self.swap_pipeline_set(&mut set);
            self.pipeline_sets.insert(current, set);
            self.core.adopt_material_waker();
            self.core.format = next.working_format;
            self.core.working_format = next.working_format;
            self.core.url_cache.set_srgb_source(next.srgb_source);
        }
        if self.core.dest_pipelines.as_ref().is_none_or(|dest| {
            dest.working_format() != self.core.format || dest.presentation() != presentation
        }) {
            let target_format = __framework::format_to_wgpu(presentation.target_format);
            self.core.dest_pipelines = Some(dest::DestPipelines::try_new(
                &self.core.device,
                self.core.format,
                target_format,
                presentation,
                self.core.gpu.policy(),
            )?);
        }
        self.core.presentation = presentation;
        Ok(())
    }

    fn try_sync_effective_presentation(
        &mut self,
        scene: &UiScene,
        viewport: &ScenePaintViewport,
        host_textures: Option<&HostTextureRegistry>,
    ) -> Result<(), ScenePaintError> {
        let effective = self.core.configured_presentation.effective_for_frame(
            scene,
            viewport.clear_color,
            host_textures,
        );
        self.try_apply_presentation(effective)
    }

    /// The pipeline families for targets of `format`, over this painter's
    /// atlases, compiled side by side as [`Self::try_new_with_presentation`] does.
    fn try_build_pipeline_set(
        &self,
        format: wgpu::TextureFormat,
    ) -> Result<PipelineSet, ScenePaintError> {
        let device = &self.core.device;
        let queue = &self.core.queue;
        let gpu = &self.core.gpu;
        let policy = gpu.policy();
        let atlas_layout = self.core.text.atlas_layout();
        #[cfg(target_vendor = "apple")]
        let _msl_scope = msl_precompiled::ArchiveScope::new();
        let precompiled = precompiled::runs_on(gpu, device);
        let (quads, meshes, icons, text, host_textures, backdrop) = std::thread::scope(|scope| {
            let meshes = beside!(scope, "nana-paint-mesh", {
                MeshPipeline::try_new_with_policy(device, format, Some(policy), precompiled)
            });
            let text = beside!(scope, "nana-paint-text", {
                TextProgram::try_new(device, format, atlas_layout, policy, precompiled)
            });
            let host_textures = beside!(scope, "nana-paint-host-texture", {
                HostTexturePipeline::try_new(device, queue, format, policy, gpu)
            });
            let backdrop = beside!(scope, "nana-paint-backdrop", {
                BackdropPipeline::try_new(device, format, policy)
            });
            let quads =
                QuadPipeline::try_new_with_policy(device, format, Some(policy), precompiled);
            let icons = self
                .core
                .icons
                .try_pipeline_for(device, format, Some(policy));
            (
                quads,
                meshes.join(),
                icons,
                text.join(),
                host_textures.join(),
                backdrop.join(),
            )
        });
        Ok(PipelineSet {
            quads: quads?,
            meshes: meshes?,
            icons: icons?,
            text: text?,
            host_textures: host_textures?,
            backdrop: backdrop?,
            #[cfg(feature = "charts")]
            charts: None,
        })
    }

    /// Exchange the active pipeline families with `set`.
    fn swap_pipeline_set(&mut self, set: &mut PipelineSet) {
        std::mem::swap(&mut self.core.quads, &mut set.quads);
        std::mem::swap(&mut self.core.meshes, &mut set.meshes);
        self.core.icons.swap_pipeline(&mut set.icons);
        self.core.text.swap_program(&mut set.text);
        std::mem::swap(&mut self.core.host_textures, &mut set.host_textures);
        std::mem::swap(&mut self.core.backdrop, &mut set.backdrop);
        #[cfg(feature = "charts")]
        std::mem::swap(&mut self.core.charts, &mut set.charts);
    }

    /// Keep only the pipeline sets some of `presentations` paints with.
    pub(crate) fn retain_presentations(&mut self, presentations: &[ScenePresentationProfile]) {
        self.pipeline_sets.retain(|key, _| {
            presentations
                .iter()
                .any(|presentation| PipelineSetKey::of(*presentation) == *key)
        });
    }

    /// The device this painter records on.
    pub fn gpu(&self) -> &GpuContext {
        &self.core.gpu
    }

    /// Compile skin materials off the painting thread, and call `wake` when
    /// one is ready. Until then the text or surface it shades paints natively;
    /// the next paint after `wake` uses it, and bumps
    /// [`Self::image_revision`] so retained outputs are recorded again.
    ///
    /// Without a waker nothing would paint again for a pipeline compiled in
    /// the background, so a painter without one (offscreen snapshots) compiles
    /// in place, on the frame that first draws the material.
    pub fn set_material_waker(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        let ready = Arc::clone(&self.core.materials_ready);
        self.core.material_waker = Some(Arc::new(move || {
            ready.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            wake();
        }));
        self.core.adopt_material_waker();
    }

    /// Wake the owning event loop when an asynchronous URL image completes.
    pub fn set_image_waker(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        let keyed: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |_| wake());
        self.set_image_update_waker(keyed);
    }

    /// Wake the owning host with the URL/resource key that completed.
    /// Hosts can use this to redraw only targets that reference the resource.
    pub fn set_image_update_waker(&mut self, wake: Arc<dyn Fn(&str) + Send + Sync>) {
        self.core.url_cache.set_wake(wake);
    }

    /// Policy-gated egress for the `http(s)` `url(...)` images of the scenes
    /// painted next. `None` refuses remote images; `data:`, `file:` and jailed
    /// paths are unaffected.
    ///
    /// A shared painter is given each document's host before painting it, and
    /// caches results per host, so no document sees an image another
    /// document's policy admitted. Identity is the `Arc`: pass clones of one
    /// host, or images are refetched on every change.
    pub fn set_resource_fetch_host(&mut self, host: Option<SharedFetchHost>) {
        self.core.url_cache.set_fetch_host(host.clone());
        self.core.fetch_host = host;
    }

    /// The exclusive owner changed egress for every target of this painter.
    /// Cancel the old requests even if no future batch rebuild will trim them.
    pub(crate) fn retire_resource_fetch_host(&mut self, host: &SharedFetchHost) {
        self.core.url_cache.release_fetch_host(host);
    }

    pub fn has_image_updates(&self) -> bool {
        self.core.url_cache.has_updates()
    }

    /// Offscreen hosts can await completion and paint again without polling pixels.
    pub fn has_pending_images(&self) -> bool {
        self.core.url_cache.has_pending()
    }

    /// Drain completed image resources before deciding whether a retained
    /// target can be reused. Polling only while painting would leave a static
    /// target permanently displaying its pre-decode pixels.
    pub(crate) fn refresh_image_resources(&mut self) -> bool {
        self.core.refresh_image_resources()
    }

    /// Completion generation, used by layered snapshot hosts to repaint earlier layers.
    pub fn image_revision(&self) -> u64 {
        self.core.image_revision
    }

    /// Detach the retained [`UrlTextureCache`] across device replacement so
    /// decoded CPU sources and natural sizes survive onto the new device.
    pub(crate) fn take_url_cache(&mut self) -> UrlTextureCache {
        std::mem::take(&mut self.core.url_cache)
    }

    /// Restore a retained [`UrlTextureCache`] onto this painter's device,
    /// dropping any stale GPU views and queuing recovery from CPU sources.
    pub(crate) fn restore_url_cache(&mut self, mut cache: UrlTextureCache) {
        cache.set_srgb_source(!self.core.presentation.is_direct_linear());
        cache.set_fetch_host(self.core.fetch_host.clone());
        cache.rebind_device(self.core.gpu.generation());
        self.core.url_cache = cache;
        self.core.image_revision = self.core.image_revision.wrapping_add(1);
    }

    /// Development/devtools hook to explicitly invalidate a local image URL
    /// without steady-state filesystem polling.
    pub fn invalidate_local_url(&mut self, url: &str) -> bool {
        if self.core.url_cache.invalidate_url(url) {
            self.core.image_revision = self.core.image_revision.wrapping_add(1);
            true
        } else {
            false
        }
    }

    /// The natural sizes of `url(...)` content images that `target` drew
    /// since the last call (`None` is the target of [`Self::paint`]): an
    /// image it started showing or that decoded at another size, and one it
    /// drew into a box with no area yet. A box whose width or height is auto
    /// takes that size once the document has it.
    ///
    /// Take them after presenting and hand them to the document painted, with
    /// [`commit_image_natural_sizes`]; the built-in host does. Painting never
    /// writes the document. Nothing new costs nothing.
    pub fn take_image_natural_sizes(
        &mut self,
        target: Option<RenderTargetId>,
    ) -> Vec<ImageNaturalSize> {
        let key = target.unwrap_or(DEFAULT_TARGET_ID);
        self.targets
            .get_mut(&key)
            .map(|state| state.natural_sizes.take())
            .unwrap_or_default()
    }

    /// GPU counters from the last `paint` that encoded a real command buffer.
    /// `None` if this painter has not encoded, or the last `paint` was skipped.
    pub fn last_gpu_work(&self) -> Option<GpuWorkObservation> {
        self.core.last_gpu_work
    }

    /// Descriptor upload counters from the last encoded `paint`. Steady
    /// timestamp frames keep `motion_descriptors_uploaded` at zero.
    pub fn last_motion_work(&self) -> nana_ui_core::MotionWorkCounters {
        self.core.motion.last_work()
    }

    /// Batch / upload / encode timings from the last encoded `paint`. Submit is
    /// filled only after the host calls [`Self::record_submit`].
    pub fn last_gpu_timings(&self) -> Option<GpuStageTimings> {
        self.core.last_gpu_timings
    }

    /// Whether the most recent `paint` / `paint_target` rendered only the
    /// requested damage rectangle on top of preserved target contents.
    pub fn last_frame_used_partial_damage(&self) -> bool {
        self.core.last_frame_used_partial_damage
    }

    /// Synchronizes `last_slot_revs` to current `host_textures` damage revisions
    /// and returns the union of mapped physical-pixel damage rectangles when
    /// `target_id` holds a matching cached batch eligible for partial-damage
    /// incremental repaint.
    pub(crate) fn host_texture_damage_for_cached_scene(
        &self,
        target_id: Option<RenderTargetId>,
        scene: &UiScene,
        viewport: ScenePaintViewport,
        presentation: ScenePresentationProfile,
        host_textures: Option<&HostTextureRegistry>,
        last_slot_revs: &mut std::collections::HashMap<nana_ui_runtime::TextureSlotName, u64>,
    ) -> Option<PhysicalRect> {
        let state = self.targets.get(&target_id.unwrap_or(DEFAULT_TARGET_ID))?;
        let batch = state.cache.prepared_batch.as_ref()?;
        let registry = host_textures?;
        let mut eligible = batch.key.instance == scene.instance_id()
            && batch.key.presentation_epoch == scene.presentation_epoch()
            && batch.key.viewport == viewport
            && batch.key.presentation == presentation
            && batch.image_revision == self.core.image_revision
            && batch.text_placement_epoch == self.core.text.placement_epoch()
            && !state.text.order_settle_due()
            && batch.group_slots.iter().all(|slot| {
                !dest::slot_reads_backdrop(slot) && !dest::blend_clears_outside(slot.mix_blend)
            });
        let mut total_damage = PhysicalRect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
        let mut saw_host_texture = false;
        let mut group_depth = 0usize;
        let mut backdrop_indices = Vec::new();
        for command in &batch.commands {
            match command {
                DrawCommand::PushGroup { .. } => {
                    group_depth = group_depth.saturating_add(1);
                }
                DrawCommand::PopGroup => {
                    group_depth = group_depth.saturating_sub(1);
                }
                DrawCommand::Custom { .. } | DrawCommand::PathMask { .. } => {
                    eligible = false;
                }
                DrawCommand::Backdrop { index } => {
                    if group_depth > 0 {
                        eligible = false;
                    } else {
                        backdrop_indices.push(*index);
                    }
                }
                DrawCommand::HostTexture(prepared) => {
                    saw_host_texture = true;
                    if group_depth > 0 {
                        eligible = false;
                    }
                    let prev_rev = last_slot_revs
                        .get(&prepared.slot_name)
                        .copied()
                        .unwrap_or(0);
                    match registry.slot_damage_since(&prepared.slot_name, prev_rev) {
                        Some((current_rev, Some(slot_damage))) => {
                            last_slot_revs.insert(prepared.slot_name.clone(), current_rev);
                            if slot_damage.width > 0 && slot_damage.height > 0 {
                                match prepared.map_source_damage(slot_damage) {
                                    Some(mapped) => {
                                        total_damage =
                                            crate::gpu_view::union_physical(total_damage, mapped);
                                    }
                                    None => eligible = false,
                                }
                            }
                        }
                        Some((current_rev, None)) => {
                            last_slot_revs.insert(prepared.slot_name.clone(), current_rev);
                            eligible = false;
                        }
                        None => {
                            last_slot_revs.remove(&prepared.slot_name);
                            eligible = false;
                        }
                    }
                }
                _ => {}
            }
        }
        if !eligible || !saw_host_texture {
            return None;
        }
        if !backdrop_indices.is_empty() && total_damage.width > 0 && total_damage.height > 0 {
            let dest_physical = batch.key.size;
            loop {
                let mut grew = false;
                for &bidx in &backdrop_indices {
                    let Some(request) = BackdropPipeline::request(&state.backdrop, bidx) else {
                        return None;
                    };
                    let sample_rect = request.padded_sample_rect(dest_physical);
                    let overlap = crate::gpu_view::intersect_physical(total_damage, sample_rect);
                    if overlap.width > 0 && overlap.height > 0 {
                        let dest_rect = request.dest_physical_rect(dest_physical);
                        let merged = crate::gpu_view::union_physical(total_damage, dest_rect);
                        if merged != total_damage {
                            total_damage = merged;
                            grew = true;
                        }
                    }
                }
                if !grew {
                    break;
                }
            }
        }
        Some(total_damage)
    }

    /// Records the current `damage_rev` for each `HostTexture` in `target_id`'s
    /// prepared batch after a full-frame paint so subsequent frames can compute
    /// incremental slot damage deltas.
    pub(crate) fn sync_host_texture_revisions(
        &self,
        target_id: Option<RenderTargetId>,
        host_textures: Option<&HostTextureRegistry>,
        last_slot_revs: &mut std::collections::HashMap<nana_ui_runtime::TextureSlotName, u64>,
    ) {
        let Some(registry) = host_textures else {
            last_slot_revs.clear();
            return;
        };
        let Some(batch) = self
            .targets
            .get(&target_id.unwrap_or(DEFAULT_TARGET_ID))
            .and_then(|state| state.cache.prepared_batch.as_ref())
        else {
            return;
        };
        for command in &batch.commands {
            if let DrawCommand::HostTexture(prepared) = command
                && let Some((current_rev, _)) =
                    registry.slot_damage_since(&prepared.slot_name, u64::MAX)
            {
                last_slot_revs.insert(prepared.slot_name.clone(), current_rev);
            }
        }
    }

    /// Text shape-cache counters from the last `paint`: (hits, misses,
    /// evictions). Tests use this to pin the reshaping-skip contract.
    pub fn text_shape_cache_stats(&self) -> (usize, usize, usize) {
        self.core.text.shape_cache_stats()
    }

    /// Native glyph renderer counters: resolve, raster cache, atlas, upload
    /// and draw. Tests pin the cache and atlas contracts through these.
    ///
    /// Summed over every render target this painter serves, so a second
    /// window painted through [`Self::paint_target`] counts too.
    pub fn text_glyph_counters(&self) -> TextGlyphCounters {
        self.core
            .text
            .glyph_counters_across(self.targets.values().map(|state| &state.text))
    }

    /// What the icon atlases and the URL texture cache hold, beside the
    /// glyph atlas of [`Self::text_glyph_counters`]. Summed the same way.
    pub fn resource_counters(&self) -> ScenePainterResourceCounters {
        let (icon_atlases, icon_atlas_bytes) =
            IconPipeline::atlas_counters_across(self.targets.values().map(|state| &state.icons));
        let url = self.core.url_cache.counters();
        let (path_meshes, path_mesh_bytes) = self
            .targets
            .values()
            .map(|state| state.meshes.path_counters())
            .fold((0, 0), |(meshes, bytes), (m, b)| (meshes + m, bytes + b));
        ScenePainterResourceCounters {
            icon_atlases,
            icon_atlas_bytes,
            url_textures: url.textures,
            url_texture_gpu_bytes: url.gpu_bytes,
            url_texture_cpu_bytes: url.cpu_bytes,
            url_pending: url.pending,
            path_meshes,
            path_mesh_bytes,
        }
    }

    /// Render targets with retained state, and pipeline sets kept for
    /// profiles other than the selected one.
    #[cfg(test)]
    pub(crate) fn retained_shape(&self) -> (usize, usize) {
        let named = self
            .targets
            .keys()
            .filter(|id| **id != DEFAULT_TARGET_ID)
            .count();
        (named, self.pipeline_sets.len())
    }

    /// Replace the glyph atlas with one `page_edge` page within
    /// `byte_budget`, for tests that need eviction within a few labels.
    #[cfg(test)]
    pub(crate) fn use_small_text_atlas(&mut self, page_edge: u32, byte_budget: usize) {
        self.core.text = TextPipeline::with_atlas_budget(
            &self.core.device,
            self.core.working_format,
            page_edge,
            byte_budget,
            self.core.gpu.policy(),
        );
        let core = &mut self.core;
        for state in self.targets.values_mut() {
            state.text = core.text.new_target(&core.device);
            state.cache.invalidate_all();
        }
    }

    /// Record the submit of the frame this painter last encoded into.
    pub fn record_submit(&mut self, submission: &GpuSubmission) {
        if let Some(timings) = &mut self.core.last_gpu_timings {
            timings.submit = timings.submit.saturating_add(submission.cpu_duration());
        }
    }

    /// Release target-owned textures when a host closes a window or viewport.
    ///
    /// A fetch host no remaining target uses goes with it, cancelling its
    /// image requests now: URL caches only expire entries on frames that
    /// rebuild a batch, which static windows never do.
    pub fn remove_target(&mut self, id: RenderTargetId) {
        let Some(state) = self.targets.remove(&id) else {
            return;
        };
        self.core.url_cache.retire_demand(state.painted_demand.id());
        self.core.text.close_target(state.text);
        let Some(host) = state.bound_fetch_host else {
            return;
        };
        let closed = egress_of(Some(&host));
        if self
            .targets
            .values()
            .any(|state| egress_of(state.bound_fetch_host.as_ref()) == closed)
        {
            return;
        }
        if egress_of(self.core.fetch_host.as_ref()) == closed {
            self.set_resource_fetch_host(None);
        }
        self.core.url_cache.release_fetch_host(&host);
    }

    /// Paint with isolated target state while sharing device pipelines/caches.
    ///
    /// The same `frame` contract as [`Self::paint`]. Targets may share one
    /// frame; a painter records into one frame at a time and the host submits
    /// or drops it before painting into the next, because frames submitted
    /// out of order would land one's glyph-atlas writes under another's passes.
    #[allow(clippy::too_many_arguments)]
    pub fn paint_target(
        &mut self,
        id: RenderTargetId,
        scene: &UiScene,
        frame: &mut FrameContext,
        target: &GpuRenderTarget,
        viewport: ScenePaintViewport,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) -> Result<(), ScenePaintError> {
        self.paint_target_with_options(
            id,
            scene,
            frame,
            target,
            viewport,
            ScenePaintOptions::default(),
            host_textures,
            gpu_renderers,
        )
    }

    /// Paint `scene` into an identified offscreen or multi-window target with explicit per-paint options.
    #[allow(clippy::too_many_arguments)]
    pub fn paint_target_with_options(
        &mut self,
        id: RenderTargetId,
        scene: &UiScene,
        frame: &mut FrameContext,
        target: &GpuRenderTarget,
        viewport: ScenePaintViewport,
        options: ScenePaintOptions,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) -> Result<(), ScenePaintError> {
        self.begin_frame(Some(id), frame, target)?;
        self.try_sync_effective_presentation(scene, &viewport, host_textures)?;
        let link = crate::gpu_work::FrameLink::of(frame);
        let result = self.paint_recorded(
            id,
            scene,
            __framework::encoder(frame),
            __framework::target_view(target),
            viewport,
            options,
            host_textures,
            gpu_renderers,
            Some(link),
        );
        self.record_ordered_shared_writes(frame);
        if result.is_ok() {
            if let Some(state) = self.targets.get(&id) {
                HostTexturePipeline::keep_alive_until_complete(&state.host_textures, frame);
            }
            frame.record_retained_writes(&self.retained_targets, id.0);
        }
        result
    }

    /// Refuse a frame or target from another device, refuse to record on top
    /// of writes an unsubmitted frame still holds, and rebuild targets whose
    /// retained writes were rolled back by a dropped frame. `None` is the
    /// state behind [`Self::paint`].
    fn begin_frame(
        &mut self,
        target_id: Option<RenderTargetId>,
        frame: &FrameContext,
        target: &GpuRenderTarget,
    ) -> Result<(), ScenePaintError> {
        // A rejected frame must not report a previous target's successful work.
        self.core.last_frame_used_partial_damage = false;
        self.core.last_gpu_work = None;
        self.core.last_gpu_timings = None;
        self.core.last_dest_pass_counts = None;
        let expected = self.core.gpu.generation();
        for found in [frame.generation(), target.generation()] {
            if found != expected {
                return Err(ScenePaintError::DeviceMismatch { expected, found });
            }
        }
        // Before the drain: a frame dropped on another thread in between
        // releases the key and records its rollback in one step, so checking
        // in this order never paints over a rollback the drain missed.
        let in_flight = match target_id {
            Some(id) => self.retained_targets.in_flight(id.0, frame.id()),
            None => self.retained_default.in_flight(DEFAULT_TARGET, frame.id()),
        };
        if in_flight {
            return Err(ScenePaintError::TargetInFlight(target_id));
        }
        if self.retained_shared.has_rolled_back() {
            self.retained_shared.drain_rolled_back(|key| match key {
                SHARED_ATLAS => self.core.text.forget_atlas_placements(),
                SHARED_MOTION => self.core.motion.invalidate_uploads(),
                _ => unreachable!("shared upload ledger key"),
            });
        }
        // Atlas/motion buffers are shared by every target, and this frame's
        // queue writes land ahead of every pass; see `text/upload.rs`.
        let follows = self.core.last_frame == Some(frame.id());
        self.core.last_frame = Some(frame.id());
        self.core.text.set_follows_in_frame(follows);
        self.core.motion.set_follows_in_frame(follows);
        if self.retained_default.has_rolled_back() {
            self.retained_default.drain_rolled_back(|_| {});
            if let Some(state) = self.targets.remove(&DEFAULT_TARGET_ID) {
                self.core.text.close_target(state.text);
            }
        }
        if self.retained_targets.has_rolled_back() {
            let mut rolled_back = Vec::new();
            self.retained_targets
                .drain_rolled_back(|key| rolled_back.push(RenderTargetId(key)));
            for id in rolled_back {
                // Not `remove_target`: the window is still open, so its fetch
                // host and image caches stay.
                if let Some(state) = self.targets.remove(&id) {
                    self.core.text.close_target(state.text);
                }
            }
        }
        Ok(())
    }

    /// Encode `scene` into `frame`, drawing into `target`.
    ///
    /// The painter keeps geometry on the GPU between frames and records part
    /// of each frame's writes to it as copies in the frame's encoder — text
    /// blocks and the text draw order (#224) — then treats them as done. A
    /// frame dropped instead of submitted rolls that back: the next paint of
    /// the target rebuilds it. Painting a target again while an earlier frame
    /// that painted it is still unsubmitted is refused with
    /// [`ScenePaintError::TargetInFlight`], since the two could be submitted
    /// out of order. On `Err` nothing was recorded.
    pub fn paint(
        &mut self,
        scene: &UiScene,
        frame: &mut FrameContext,
        target: &GpuRenderTarget,
        viewport: ScenePaintViewport,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) -> Result<(), ScenePaintError> {
        self.paint_with_options(
            scene,
            frame,
            target,
            viewport,
            ScenePaintOptions::default(),
            host_textures,
            gpu_renderers,
        )
    }

    /// Paint `scene` into the default render target with explicit per-paint options.
    #[allow(clippy::too_many_arguments)]
    pub fn paint_with_options(
        &mut self,
        scene: &UiScene,
        frame: &mut FrameContext,
        target: &GpuRenderTarget,
        viewport: ScenePaintViewport,
        options: ScenePaintOptions,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) -> Result<(), ScenePaintError> {
        self.begin_frame(None, frame, target)?;
        self.try_sync_effective_presentation(scene, &viewport, host_textures)?;
        let link = crate::gpu_work::FrameLink::of(frame);
        let result = self.paint_recorded(
            DEFAULT_TARGET_ID,
            scene,
            __framework::encoder(frame),
            __framework::target_view(target),
            viewport,
            options,
            host_textures,
            gpu_renderers,
            Some(link),
        );
        self.record_ordered_shared_writes(frame);
        if result.is_ok() {
            if let Some(state) = self.targets.get(&DEFAULT_TARGET_ID) {
                HostTexturePipeline::keep_alive_until_complete(&state.host_textures, frame);
            }
            frame.record_retained_writes(&self.retained_default, DEFAULT_TARGET);
        }
        result
    }

    /// Recorded whether or not the paint succeeded: the copies are in the
    /// frame's encoder either way, and a frame that is dropped loses them.
    fn record_ordered_shared_writes(&mut self, frame: &mut FrameContext) {
        if self.core.text.take_ordered_flush() {
            frame.record_retained_writes(&self.retained_shared, SHARED_ATLAS);
        }
        if self.core.motion.take_ordered_uploads() {
            frame.record_retained_writes(&self.retained_shared, SHARED_MOTION);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_recorded(
        &mut self,
        id: RenderTargetId,
        scene: &UiScene,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport: ScenePaintViewport,
        options: ScenePaintOptions,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
        frame: Option<crate::gpu_work::FrameLink>,
    ) -> Result<(), ScenePaintError> {
        let presentation_parameters = options.presentation.normalized();
        let core = &mut self.core;
        // A rejected frame must not report a previous target's successful work.
        core.last_frame_used_partial_damage = false;
        core.last_gpu_work = None;
        core.last_gpu_timings = None;
        core.last_dest_pass_counts = None;
        core.refresh_image_resources();
        let target_res = self
            .targets
            .entry(id)
            .or_insert_with(|| core.new_target_resources());
        if target_res.image_revision != core.image_revision {
            target_res.image_revision = core.image_revision;
            target_res.cache.invalidate_pixels();
            target_res.quads.invalidate_image_bindings();
            target_res.meshes.invalidate_image_bindings();
            HostTexturePipeline::invalidate_target_image_bindings(&mut target_res.host_textures);
        }
        if target_res.material_revision != core.material_revision {
            target_res.material_revision = core.material_revision;
            target_res.cache.invalidate_all();
        }
        // URL bindings and a cached dest are keyed by URL alone, so ones built
        // through another document's egress must not be reused under this one.
        if egress_of(core.fetch_host.as_ref()) != egress_of(target_res.bound_fetch_host.as_ref()) {
            target_res.bound_fetch_host = core.fetch_host.clone();
            target_res.cache.invalidate_all();
            target_res.quads.invalidate_image_bindings();
            target_res.meshes.invalidate_image_bindings();
            HostTexturePipeline::invalidate_target_image_bindings(&mut target_res.host_textures);
        }
        target_res.text.set_subpixel(&core.device, options.text_aa);
        let instance = scene.instance_id();
        let corner_exponent = scene.corner_shape().exponent();
        let resolved = validate_scene(scene, host_textures, gpu_renderers, core.gpu.generation())?;
        if viewport.physical_size[0] == 0 || viewport.physical_size[1] == 0 {
            core.last_gpu_work = None;
            core.last_gpu_timings = None;
            core.last_dest_pass_counts = None;
            target_res.cache.invalidate_pixels();
            // Nothing of this target is visible: withdraw its demand.
            target_res.painted_demand.begin();
            target_res.painted_demand.commit(host_textures);
            core.url_cache.retire_demand(target_res.painted_demand.id());
            return Ok(());
        }

        let scale = if viewport.scale_factor.is_finite() && viewport.scale_factor > 0.0 {
            viewport.scale_factor
        } else {
            1.0
        };
        let dest_physical = [
            (viewport.logical_size[0] * scale).round().max(1.0) as u32,
            (viewport.logical_size[1] * scale).round().max(1.0) as u32,
        ];
        let blit_origin = [
            viewport.target_origin[0] * scale,
            viewport.target_origin[1] * scale,
        ];
        let origin = PaintOrigin::new(paint_origin([0.0, 0.0], viewport.scene_origin), scale);
        let viewport_clip = LogicalRect::viewport([0.0, 0.0], viewport.logical_size);
        let gpu_work = GpuWorkSink::with_frame(&core.gpu, frame);
        let clear_color = normalize_clear_color(viewport.clear_color);
        let clear = wgpu::Color {
            r: (clear_color[0] * clear_color[3]) as f64,
            g: (clear_color[1] * clear_color[3]) as f64,
            b: (clear_color[2] * clear_color[3]) as f64,
            a: clear_color[3] as f64,
        };
        let surface_clear = core.presentation.surface_clear_with_parameters(
            clear_color,
            options.alpha,
            presentation_parameters,
        );
        let painted = PaintedDest {
            instance,
            presentation_epoch: scene.presentation_epoch(),
            presentation: core.presentation,
            viewport,
            size: dest_physical,
            alpha: options.alpha,
            text_aa: options.text_aa,
        };
        let motion_live = scene
            .motion_gpu_descriptors()
            .iter()
            .any(|descriptor| descriptor.is_live());
        let glyph_live = scene.glyph_presentation_live();
        let gpu_payload_live = scene.gpu_payload_live();
        let gpu_motion_live = motion_live || glyph_live || gpu_payload_live;
        let frame_params = frame_plan::FrameParams {
            viewport,
            options,
            presentation_parameters,
            scale,
            dest_physical,
            blit_origin,
            origin,
            viewport_clip,
            corner_exponent,
            clear_color,
            clear,
            surface_clear,
            painted,
            motion_live,
            glyph_live,
            gpu_payload_live,
            gpu_motion_live,
        };
        core.text.write_motion(
            &mut target_res.text,
            &core.queue,
            scene.motion_gpu_now(),
            Some(&gpu_work),
        );
        if frame_plan::try_blit_cached_dest(
            core,
            target_res,
            encoder,
            target,
            &frame_params,
            &gpu_work,
        ) {
            return Ok(());
        }

        let prepared = frame_plan::prepare_or_reuse_batch(
            core,
            target_res,
            scene,
            encoder,
            &frame_params,
            &resolved,
            host_textures,
            gpu_renderers,
            &gpu_work,
        )?;
        let encode_started = Instant::now();
        let mut plan = frame_plan::plan_frame_execution(
            core,
            target_res,
            target,
            &frame_params,
            prepared.reused,
            &gpu_work,
        )?;
        frame_plan::encode_frame(
            core,
            target_res,
            scene,
            encoder,
            target,
            &frame_params,
            prepared.reused,
            &mut plan,
            &gpu_work,
        );
        let encode_duration = encode_started.elapsed();
        frame_plan::commit_frame_cache(
            core,
            target_res,
            &frame_params,
            prepared,
            resolved,
            plan,
            encode_duration,
            &gpu_work,
        );
        Ok(())
    }
}

/// Stroke/spinner cannot take a homography without a new mesh pipeline.
/// Planar 3D paints identity here so we do not squash like `scaleX(cos)`.
fn mesh_affine(affine: [f32; 6], persp: [f32; 2]) -> [f32; 6] {
    if persp[0].abs() > 1e-8 || persp[1].abs() > 1e-8 {
        clip::IDENTITY_AFFINE
    } else {
        affine
    }
}

/// Non-HostTexture custom renderers have no projective VS. Identity dest
/// when `(g,h)` is live; 2D affine still maps the AABB.
fn custom_paint_bounds(
    bounds: LogicalRect,
    affine: [f32; 6],
    persp: [f32; 2],
    scale: f32,
) -> LogicalRect {
    if persp[0].abs() > 1e-8 || persp[1].abs() > 1e-8 {
        bounds
    } else if clip::is_translation_projective(affine, persp) {
        clip::translated_on_grid(bounds, affine, scale)
    } else {
        transformed_aabb(bounds, affine)
    }
}

/// `points`, a stroke's in its node's coordinates, put at `origin`: one add
/// per coordinate, into `buffer` unless there is nothing to add.
fn placed_points<'a>(
    buffer: &'a mut Vec<[f32; 2]>,
    points: &'a [[f32; 2]],
    [x, y]: [f32; 2],
) -> &'a [[f32; 2]] {
    if [x, y] == [0.0, 0.0] {
        return points;
    }
    buffer.clear();
    buffer.extend(points.iter().map(|&[px, py]| [x + px, y + py]));
    buffer
}

fn clip_dests_into(
    kind: &ScenePrimitiveKind,
    clips: &[nana_ui_scene::ClipRegion],
    origin: PaintOrigin,
    out: &mut Vec<FragmentClip>,
) {
    out.clear();
    // Custom has no vertex clip so wrap every clip the scissor cannot express;
    // built-ins wrap extras only.
    let keep_innermost = matches!(
        kind,
        ScenePrimitiveKind::Custom { node: custom, .. }
            if custom.renderer.as_ref() != "nana.host-texture" && custom.payload.is_none()
    );
    if keep_innermost {
        *out = clip::all_fragment_clips(clips, origin);
    } else if matches!(
        kind,
        ScenePrimitiveKind::Text { .. }
            | ScenePrimitiveKind::Stroke { .. }
            | ScenePrimitiveKind::Spinner { .. }
            | ScenePrimitiveKind::Path { .. }
    ) || matches!(
        kind,
        ScenePrimitiveKind::Custom { node: custom, .. } if custom.payload.is_some()
    ) {
        // Their shaders test the innermost polygon or ellipse themselves.
        *out = mesh_extra_fragment_clips(clips, origin);
    } else {
        *out = extra_fragment_clips(clips, origin);
    }
}

#[cfg(test)]
fn clip_dests_for(
    kind: &ScenePrimitiveKind,
    clips: &[nana_ui_scene::ClipRegion],
    origin: PaintOrigin,
) -> Vec<FragmentClip> {
    let mut out = Vec::new();
    clip_dests_into(kind, clips, origin, &mut out);
    out
}

/// The clip dests that still cut into what a primitive drew. `drawn` are the
/// commands it emitted and `painted` their dest-pixel bounds: every batched
/// command records one, and those bounds never under-cover what the GPU
/// paints. A rounded clip the drawing stays clear of the corners of keeps all
/// of it, so it needs no group; a nested rounded clip around content well
/// inside it (an input's text inside a rounded card) is the common case.
/// Anything else drawn — GPU nodes, masks, groups — keeps every clip.
fn clip_dests_cutting(
    clip_dests: &mut Vec<FragmentClip>,
    drawn: &[DrawCommand],
    painted: &[PhysicalRect],
    scale: f32,
) {
    if clip_dests.is_empty() || drawn.len() != painted.len() {
        return;
    }
    let all_batched = drawn.iter().all(|command| {
        let batched = matches!(
            command,
            DrawCommand::Quads { .. }
                | DrawCommand::Mesh { .. }
                | DrawCommand::Path { .. }
                | DrawCommand::Text { .. }
                | DrawCommand::Icon { .. }
        );
        #[cfg(feature = "charts")]
        let batched = batched || matches!(command, DrawCommand::Chart { .. });
        batched
    });
    let Some(area) = painted.iter().copied().reduce(union_physical) else {
        return;
    };
    if all_batched {
        clip_dests.retain(|clip| !clip::keeps_all_of(clip.for_physical_pixels(scale), area));
    }
}

#[allow(clippy::too_many_arguments)]
fn wrap_drawn_with_clip_dests(
    commands: &mut Vec<DrawCommand>,
    start: usize,
    depth: &mut usize,
    slots: &mut u32,
    max_depth: &mut usize,
    uniforms: &mut Vec<GroupSlot>,
    clips: &[FragmentClip],
    drained: &mut Vec<DrawCommand>,
    scale: f32,
) -> bool {
    if clips.is_empty() || commands.len() == start {
        return false;
    }
    drained.clear();
    drained.extend(commands.drain(start..));
    for clip in clips {
        let layer = *depth;
        let slot = *slots;
        *slots = slots.saturating_add(1);
        *depth = depth.saturating_add(1);
        *max_depth = (*max_depth).max(*depth);
        uniforms.push(GroupSlot::clip(clip.for_physical_pixels(scale)));
        commands.push(DrawCommand::PushGroup { layer, slot });
    }
    commands.extend(drained.drain(..));
    for _ in clips {
        *depth = depth.saturating_sub(1);
        commands.push(DrawCommand::PopGroup);
    }
    true
}

#[expect(
    clippy::too_many_arguments,
    reason = "Explicit fields of the host or GPU projection contract"
)]
///
/// Reports whether a `PushGroup` or `PopGroup` is now in the list; no batch may
/// span one. A group that opened and closed with nothing inside takes its own
/// `PushGroup` back out, and since nothing was emitted while it was open, no
/// batch can name a command at or past it.
fn sync_opacity_groups(
    commands: &mut Vec<DrawCommand>,
    stack: &mut Vec<nana_ui_scene::OpacityGroup>,
    depth: &mut usize,
    slots: &mut u32,
    max_depth: &mut usize,
    uniforms: &mut Vec<GroupSlot>,
    needed: &[nana_ui_scene::OpacityGroup],
    scene: &nana_ui_scene::UiScene,
    origin: PaintOrigin,
    scale: f32,
) -> bool {
    // Retain the scene's stacking/culling boundary for terminal holds without
    // keeping an identity composition pass alive once the card is opaque.
    // A scroll view keeps its group at either end of its content, where
    // neither edge fade band shows.
    let needed = needed.iter().filter(|group| !group.is_identity());
    // A triggered menu's trigger composites its menu's logical opacity while
    // the hanging surface fades: one node, two groups. A scroll view's bars
    // composite without the edge fade its content has.
    let common = stack
        .iter()
        .zip(needed.clone())
        .take_while(|(open, want)| {
            open.node == want.node
                && open.opacity == want.opacity
                && open.filter == want.filter
                && open.filter_motion_id == want.filter_motion_id
                && open.opacity_motion_id == want.opacity_motion_id
                && open.edge_fade == want.edge_fade
                && open.motion_streak == want.motion_streak
        })
        .count();
    let mut emitted = false;
    while stack.len() > common {
        emitted |= pop_opacity_group(commands, stack, depth, slots, uniforms);
    }
    for group in needed.skip(common) {
        let layer = *depth;
        let slot = *slots;
        *slots = slots.saturating_add(1);
        *depth = depth.saturating_add(1);
        *max_depth = (*max_depth).max(*depth);
        uniforms.push(dest_group_slot(group, scene, origin, scale));
        commands.push(DrawCommand::PushGroup { layer, slot });
        stack.push(*group);
        emitted = true;
    }
    emitted
}

fn dest_group_slot(
    group: &nana_ui_scene::OpacityGroup,
    scene: &nana_ui_scene::UiScene,
    origin: PaintOrigin,
    scale: f32,
) -> GroupSlot {
    let filter = group.filter;
    let [streak_x, streak_y] = group.motion_streak;
    let max_filter_blur = scene.max_filter_blur_cap(group.node);
    // A streak reaches back along its own length; an animated GPU filter can
    // blur/shadow up to its track's extreme extent; the clip grows to keep both.
    let pad = filter
        .dest_extent_pad()
        .max(scene.gpu_filter_motion_extent_pad(group.filter_motion_id, max_filter_blur))
        .max(streak_x.hypot(streak_y));
    let clip = if pad > 0.0 {
        scene
            .draw_node_bounds(group.node)
            .map(|bounds| {
                clip::FragmentClip {
                    rect: [
                        bounds.x + origin.offset[0] - pad,
                        bounds.y + origin.offset[1] - pad,
                        (bounds.width + pad * 2.0).max(0.0),
                        (bounds.height + pad * 2.0).max(0.0),
                    ],
                    inv_abcd: [1.0, 0.0, 0.0, 1.0],
                    inv_ef: [0.0, 0.0],
                    corner_radius: 0.0,
                    polygon_count: 0,
                    polygon: [[0.0; 2]; 8],
                }
                .for_physical_pixels(scale)
            })
            .unwrap_or(clip::FragmentClip::PASS)
    } else {
        clip::FragmentClip::PASS
    };
    let physical_blur = if scale.is_finite() && scale > 0.0 {
        filter.blur_radius * scale
    } else {
        filter.blur_radius
    };
    let physical = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let mut slot = GroupSlot::dest(
        group.opacity,
        [filter.brightness, filter.saturate, filter.contrast],
        filter.hue_rotate_deg,
        physical_blur,
        group.mix_blend.gpu_index(),
        clip,
    );
    slot.filter_motion_id = group.filter_motion_id;
    slot.opacity_motion_id = group.opacity_motion_id;
    slot.dest_scale = physical;
    slot.max_filter_blur = max_filter_blur;
    slot.filter_opacity = if group.filter_motion_id != 0 {
        1.0
    } else {
        filter.opacity
    };
    slot.filter_invert = filter.invert;
    slot.filter_blur_taps = dest::element_blur_taps(
        filter
            .blur_radius
            .max(filter.drop_shadow.map_or(0.0, |shadow| shadow.blur_radius)),
    );
    slot.motion_streak = [streak_x * physical, streak_y * physical];
    if let Some(shadow) = filter.drop_shadow {
        let (ox, oy, blur) = if scale.is_finite() && scale > 0.0 {
            (
                shadow.offset_x * scale,
                shadow.offset_y * scale,
                shadow.blur_radius * scale,
            )
        } else {
            (shadow.offset_x, shadow.offset_y, shadow.blur_radius)
        };
        slot.drop_shadow_offset = [ox, oy];
        slot.drop_shadow_blur = blur;
        slot.drop_shadow_color = pack_paint_color(shadow.color);
    }
    if let Some(fade) = group
        .edge_fade
        .filter(nana_ui_scene::EdgeFadeMask::is_visible)
        && let Some(port) = scene.draw_node_rect(group.node, fade.bounds)
    {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        // The bands stretch with the scrollport under a scaling transform.
        let along = if fade.bounds.height > 0.0 {
            port.height / fade.bounds.height
        } else {
            1.0
        };
        let top = port.y + origin.offset[1];
        slot.edge_fade = [
            top * scale,
            (top + port.height) * scale,
            fade.top * along * scale,
            fade.bottom * along * scale,
        ];
    }
    slot
}

fn pop_opacity_group(
    commands: &mut Vec<DrawCommand>,
    stack: &mut Vec<nana_ui_scene::OpacityGroup>,
    depth: &mut usize,
    slots: &mut u32,
    uniforms: &mut Vec<GroupSlot>,
) -> bool {
    stack.pop();
    *depth = depth.saturating_sub(1);
    if matches!(commands.last(), Some(DrawCommand::PushGroup { .. })) {
        commands.pop();
        uniforms.pop();
        *slots = slots.saturating_sub(1);
        return false;
    }
    commands.push(DrawCommand::PopGroup);
    true
}

/// A draw command later primitives may still be folded into.
struct OpenBatch {
    /// Position of the command in the display list.
    command: usize,
    /// Its place in [`Batching::painted`].
    ordinal: usize,
    /// Union of the dest-pixel bounds of everything already in it.
    painted: PhysicalRect,
}

/// Display-list batching state.
///
/// A primitive may join a batch that is not the newest one, which draws it
/// earlier than its document position. That is sound exactly when it covers no
/// pixel of anything emitted after that batch — and everything emitted after it
/// is still open, because every command whose place in the list is part of the
/// GPU contract (`HostTexture`, `Custom`, `Backdrop`, `PushGroup`, `PopGroup`)
/// closes all of them. Overlapping primitives therefore keep painter's-algorithm
/// order to the pixel, and GPU content never moves.
#[derive(Default)]
struct Batching {
    open: Vec<OpenBatch>,
    saw_glyph: bool,
    /// A quad or mesh followed a glyph in **document order**. Read from the
    /// emit order rather than from the merged list, because folding a quad into
    /// an earlier batch can leave glyphs at the end and that must not turn a
    /// single-sampled frame into a 4x MSAA one.
    glyph_then_quad: bool,
    /// Dest-pixel bounds of every batched command (quads, meshes, paths,
    /// text, icons), in list order. Indexed by order among those commands
    /// rather than list position: clip dests wrap drawn commands in groups
    /// after the fact, which moves them but never reorders them.
    painted: Vec<PhysicalRect>,
}

impl Batching {
    fn clear(&mut self) {
        self.open.clear();
        self.saw_glyph = false;
        self.glyph_then_quad = false;
        self.painted.clear();
    }

    /// Close every batch. Required around anything that fixes a command's
    /// position or moves commands within the list.
    fn close_all(&mut self) {
        self.open.clear();
    }

    fn note_glyph(&mut self) {
        self.saw_glyph = true;
    }

    fn note_geometry(&mut self) {
        self.glyph_then_quad |= self.saw_glyph;
    }

    /// Position in `commands` of the batch this primitive may join. The
    /// candidate is identified by `extendable`, which reads the command itself
    /// — including its scissor — so a batch stores no copy of either.
    fn target(
        &mut self,
        commands: &[DrawCommand],
        painted: PhysicalRect,
        extendable: impl Fn(&DrawCommand) -> bool,
    ) -> Option<usize> {
        let position = self
            .open
            .iter()
            .rposition(|batch| extendable(&commands[batch.command]))?;
        if self.open[position + 1..]
            .iter()
            .any(|later| overlaps_physical(painted, later.painted))
        {
            return None;
        }
        let batch = &mut self.open[position];
        batch.painted = union_physical(batch.painted, painted);
        self.painted[batch.ordinal] = batch.painted;
        Some(batch.command)
    }

    fn open(&mut self, command: usize, painted: PhysicalRect) {
        self.open.push(OpenBatch {
            command,
            ordinal: self.painted.len(),
            painted,
        });
        self.painted.push(painted);
    }
}

/// Dest-pixel bounds a primitive can paint, used only to decide whether folding
/// it into an earlier batch would cross something. It must never under-cover
/// what the GPU paints, so callers pass the outset their paint adds (shadow,
/// outline, stroke half-width) before the transform.
fn painted_bounds(
    local: LogicalRect,
    outset: f32,
    affine: [f32; 6],
    persp: [f32; 2],
    scale: f32,
    scissor: PhysicalRect,
) -> PhysicalRect {
    let padded = LogicalRect::from_xywh(
        local.x - outset,
        local.y - outset,
        local.width + outset * 2.0,
        local.height + outset * 2.0,
    );
    physical_bounds(
        transformed_aabb_projective(padded, affine, persp),
        scale,
        scissor,
    )
}

/// AABB of a polyline in its own local space. `None` when it has no finite
/// point, which is also when the mesh pipeline refuses it.
fn polyline_bounds(points: &[[f32; 2]]) -> Option<LogicalRect> {
    let mut min = [f32::INFINITY; 2];
    let mut max = [f32::NEG_INFINITY; 2];
    for point in points {
        if !point[0].is_finite() || !point[1].is_finite() {
            return None;
        }
        min = [min[0].min(point[0]), min[1].min(point[1])];
        max = [max[0].max(point[0]), max[1].max(point[1])];
    }
    (min[0] <= max[0])
        .then(|| LogicalRect::from_xywh(min[0], min[1], max[0] - min[0], max[1] - min[1]))
}

/// [`painted_bounds`] for a quad: its box grown by the largest outer shadow and
/// the outline. The antialiased edge needs no margin of its own — the box is
/// rounded outwards to whole pixels when it is put in dest space. A filtered
/// surface has no rectangular reach, so it takes the whole dest and can then
/// neither join a batch nor be jumped over.
#[allow(clippy::too_many_arguments)]
fn quad_painted_bounds(
    local: LogicalRect,
    shadow: Option<&nana_ui_runtime::scene_contract::ComponentElevation>,
    surface: &nana_ui_scene::QuadSurfacePaint,
    affine: [f32; 6],
    persp: [f32; 2],
    scale: f32,
    scissor: PhysicalRect,
    dest_physical: [u32; 2],
) -> PhysicalRect {
    if surface.filter.is_some() || surface.backdrop_filter.is_some() {
        return PhysicalRect {
            x: 0,
            y: 0,
            width: dest_physical[0],
            height: dest_physical[1],
        };
    }
    let outset = shadow
        .into_iter()
        .chain(surface.extra_shadows.iter())
        .filter(|shadow| !shadow.inset)
        .map(|shadow| {
            shadow.offset_x.abs().max(shadow.offset_y.abs())
                + shadow.blur_radius * 3.0
                + shadow.spread_radius.max(0.0)
        })
        .fold(surface.outline_width.max(0.0) + 1.0, f32::max);
    painted_bounds(local, outset, affine, persp, scale, scissor)
}

/// Extend an open icon batch when the new slot shares its atlas, scissor and
/// vertex adjacency.
fn push_icon(
    commands: &mut Vec<DrawCommand>,
    batching: &mut Batching,
    icons: &icon::IconPipelineTarget,
    prepared: PreparedIcon,
    scissor: PhysicalRect,
    painted: PhysicalRect,
) {
    batching.note_glyph();
    let slot = prepared.index;
    if let Some(target) = batching.target(commands, painted, |command| {
        matches!(command, DrawCommand::Icon { first, count, scissor: open }
            if *open == scissor && icon::IconPipeline::can_extend_run(icons, *first, *count, slot))
    }) {
        let DrawCommand::Icon { count, .. } = &mut commands[target] else {
            unreachable!("an icon batch names an icon command")
        };
        *count += 1;
        return;
    }
    batching.open(commands.len(), painted);
    commands.push(DrawCommand::Icon {
        first: slot,
        count: 1,
        scissor,
    });
}

/// Fold a prepared text into an open text run.
fn push_text_run(
    commands: &mut Vec<DrawCommand>,
    batching: &mut Batching,
    text: &mut text::TextPipelineTarget,
    prepared: PreparedText,
    scissor: PhysicalRect,
    painted: PhysicalRect,
) {
    batching.note_glyph();
    text.set_painted(
        &prepared,
        u64::from(painted.width) * u64::from(painted.height),
    );
    if let Some(target) = batching.target(commands, painted, |command| {
        matches!(command, DrawCommand::Text { prepared: previous, scissor: open }
            if *open == scissor && text.can_merge_runs(previous, &prepared))
    }) {
        let DrawCommand::Text {
            prepared: previous, ..
        } = &commands[target]
        else {
            unreachable!("a text batch names a text command")
        };
        text.merge_runs(previous, &prepared);
        return;
    }
    batching.open(commands.len(), painted);
    commands.push(DrawCommand::Text { prepared, scissor });
}

fn push_quad(
    commands: &mut Vec<DrawCommand>,
    batching: &mut Batching,
    index: u32,
    scissor: PhysicalRect,
    painted: PhysicalRect,
) {
    batching.note_geometry();
    if let Some(target) = batching.target(commands, painted, |command| {
        matches!(command, DrawCommand::Quads { range, scissor: open }
            if *open == scissor && range.end == index)
    }) {
        let DrawCommand::Quads { range, .. } = &mut commands[target] else {
            unreachable!("a quad batch names a quad command")
        };
        range.end = index + 1;
        return;
    }
    batching.open(commands.len(), painted);
    commands.push(DrawCommand::Quads {
        range: index..index + 1,
        scissor,
    });
}

fn push_mesh_draw(
    commands: &mut Vec<DrawCommand>,
    batching: &mut Batching,
    range: MeshRange,
    scissor: PhysicalRect,
    painted: PhysicalRect,
) {
    batching.note_geometry();
    if let Some(target) = batching.target(commands, painted, |command| {
        matches!(command, DrawCommand::Mesh { range: previous, scissor: open }
            if *open == scissor
                && previous.first_instance + previous.instance_count == range.first_instance)
    }) {
        let DrawCommand::Mesh {
            range: previous, ..
        } = &mut commands[target]
        else {
            unreachable!("a mesh batch names a mesh command")
        };
        previous.instance_count += range.instance_count;
        return;
    }
    batching.open(commands.len(), painted);
    commands.push(DrawCommand::Mesh { range, scissor });
}

fn push_path_draw(
    commands: &mut Vec<DrawCommand>,
    batching: &mut Batching,
    range: PathRange,
    scissor: PhysicalRect,
    painted: PhysicalRect,
) {
    batching.note_geometry();
    if let Some(target) = batching.target(commands, painted, |command| {
        matches!(command, DrawCommand::Path { range: previous, scissor: open }
            if *open == scissor
                && previous.instance == range.instance
                && previous.first_index + previous.index_count == range.first_index)
    }) {
        let DrawCommand::Path {
            range: previous, ..
        } = &mut commands[target]
        else {
            unreachable!("a path batch names a path command")
        };
        previous.index_count += range.index_count;
        return;
    }
    batching.open(commands.len(), painted);
    commands.push(DrawCommand::Path { range, scissor });
}

struct EncodeOrdered<'a> {
    quads: &'a QuadPipeline,
    quad_target: &'a quad::QuadPipelineTarget,
    meshes: &'a MeshPipeline,
    mesh_target: &'a mesh::MeshPipelineTarget,
    #[cfg(feature = "charts")]
    charts: Option<&'a chart::ChartPipeline>,
    #[cfg(feature = "charts")]
    chart_target: &'a chart::ChartPipelineTarget,
    icons: &'a IconPipeline,
    icon_target: &'a icon::IconPipelineTarget,
    text: &'a TextPipeline,
    text_target: &'a text::TextPipelineTarget,
    host_textures: &'a HostTexturePipeline,
    host_texture_target: &'a host_texture::GpuTextureTarget,
    dest_pipelines: &'a dest::DestPipelines,
    clear_rect_target: &'a dest::ClearRectTarget,
    backdrop: &'a BackdropPipeline,
    backdrop_target: &'a mut backdrop::BackdropPipelineTarget,
    gpu: &'a GpuContext,
    format: GpuTextureFormat,
    presentation: ScenePresentationProfile,
    gpu_work: &'a GpuWorkSink,
    motion: &'a wgpu::BindGroup,
    /// What each group can change, by slot ([`group_extents_into`]).
    group_extents: &'a [GroupExtent],
    /// The extents hold for this frame: nothing moves on the GPU past the
    /// bounds the CPU encoded (a live transform, glyph or chart motion).
    group_extents_exact: bool,
}

/// Which dest pixels a group can change when it composites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GroupExtent {
    /// It drew nothing.
    Empty,
    Rect(PhysicalRect),
    /// Not known to be less than the whole target.
    All,
}

impl GroupExtent {
    fn union(self, other: Self) -> Self {
        match (self, other) {
            (Self::All, _) | (_, Self::All) => Self::All,
            (Self::Empty, other) | (other, Self::Empty) => other,
            (Self::Rect(a), Self::Rect(b)) => Self::Rect(union_physical(a, b)),
        }
    }
}

/// Each group's extent, by slot: the union of what its commands paint, and
/// the whole target once anything in it has no known bounds or its filter
/// can move pixels past what was drawn.
fn group_extents_into(
    commands: &[DrawCommand],
    painted: &[PhysicalRect],
    slots: &[GroupSlot],
    extents: &mut Vec<GroupExtent>,
    stack: &mut Vec<(u32, GroupExtent)>,
) {
    extents.clear();
    extents.resize(slots.len(), GroupExtent::All);
    if slots.is_empty() {
        return;
    }
    stack.clear();
    let mut batched = painted.iter();
    for command in commands {
        let drawn = match command {
            DrawCommand::Quads { .. }
            | DrawCommand::Mesh { .. }
            | DrawCommand::Path { .. }
            | DrawCommand::Text { .. }
            | DrawCommand::Icon { .. } => batched
                .next()
                .map_or(GroupExtent::All, |rect| GroupExtent::Rect(*rect)),
            #[cfg(feature = "charts")]
            DrawCommand::Chart { .. } => batched
                .next()
                .map_or(GroupExtent::All, |rect| GroupExtent::Rect(*rect)),
            // A mask only takes away from the layer it is applied to.
            DrawCommand::PathMask { .. } => GroupExtent::Empty,
            // A custom renderer may open its own pass, which nothing
            // scissors to the bounds it was given.
            DrawCommand::Custom { .. }
            | DrawCommand::HostTexture(_)
            | DrawCommand::Backdrop { .. } => GroupExtent::All,
            DrawCommand::PushGroup { slot, .. } => {
                stack.push((*slot, GroupExtent::Empty));
                continue;
            }
            DrawCommand::PopGroup => {
                let Some((slot, extent)) = stack.pop() else {
                    continue;
                };
                let extent = match slots.get(slot as usize) {
                    Some(group) if !group.spreads() => extent,
                    _ => GroupExtent::All,
                };
                if let Some(held) = extents.get_mut(slot as usize) {
                    *held = extent;
                }
                extent
            }
        };
        if let Some((_, extent)) = stack.last_mut() {
            *extent = extent.union(drawn);
        }
    }
}

#[cfg(test)]
fn group_extents(
    commands: &[DrawCommand],
    painted: &[PhysicalRect],
    slots: &[GroupSlot],
) -> Vec<GroupExtent> {
    let mut extents = Vec::new();
    let mut stack = Vec::new();
    group_extents_into(commands, painted, slots, &mut extents, &mut stack);
    extents
}

struct GroupFrame {
    layer: usize,
    slot: u32,
}

/// What a frame does with the dest's text-free prefix ([`PrefixSplit`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrefixUse {
    /// Paint every command, keep nothing.
    Paint,
    /// Paint every command and keep the prefix for the frames after.
    Store(PrefixSplit),
    /// Put the kept prefix back and paint only what follows it.
    Restore(PrefixSplit),
}

/// Where per-glyph presentation, which moves text alone, starts changing a
/// frame's pixels. A UI-only frame draws all its geometry before any glyph.
/// An ordered frame changes from its first text draw on, or from the group
/// that holds it; a GPU node before it draws pixels the scene does not
/// describe, so a frame with one there keeps no prefix. So does an ordered
/// frame that loads the dest rather than clearing it, as its prefix then
/// depends on what was there.
fn prefix_split(commands: &[DrawCommand], ordered: bool, clears: bool) -> Option<PrefixSplit> {
    if !ordered {
        return Some(PrefixSplit::Geometry);
    }
    if !clears {
        return None;
    }
    let mut depth = 0usize;
    let mut top = 0usize;
    for (index, command) in commands.iter().enumerate() {
        if depth == 0 {
            top = index;
        }
        match command {
            DrawCommand::Text { .. } => return (top > 0).then_some(PrefixSplit::Ordered(top)),
            DrawCommand::HostTexture(_) | DrawCommand::Custom { .. } => return None,
            DrawCommand::PushGroup { .. } => depth += 1,
            DrawCommand::PopGroup => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn encode_msaa_geometry_commands<'a>(
    quads: &'a QuadPipeline,
    quad_target: &'a quad::QuadPipelineTarget,
    meshes: &'a MeshPipeline,
    mesh_target: &'a mesh::MeshPipelineTarget,
    #[cfg(feature = "charts")] charts: Option<&'a chart::ChartPipeline>,
    #[cfg(feature = "charts")] chart_target: &'a chart::ChartPipelineTarget,
    pass: &mut wgpu::RenderPass<'a>,
    commands: &'a [DrawCommand],
    sample_count: u32,
    motion: &'a wgpu::BindGroup,
    gpu_work: &GpuWorkSink,
) {
    for command in commands {
        match command {
            DrawCommand::Quads { range, scissor } => {
                quads.draw(
                    quad_target,
                    pass,
                    range.clone(),
                    *scissor,
                    sample_count,
                    motion,
                    Some(gpu_work),
                );
            }
            DrawCommand::Mesh { range, scissor } => {
                meshes.draw(
                    mesh_target,
                    pass,
                    range,
                    *scissor,
                    sample_count,
                    Some(motion),
                    Some(gpu_work),
                );
            }
            DrawCommand::Path { range, scissor } => {
                meshes.draw_path(
                    mesh_target,
                    pass,
                    range,
                    *scissor,
                    sample_count,
                    Some(motion),
                    Some(gpu_work),
                );
            }
            #[cfg(feature = "charts")]
            DrawCommand::Chart {
                slot,
                draw,
                scissor,
            } => {
                if let Some(pipeline) = charts {
                    chart_target.draw(
                        pipeline,
                        pass,
                        *slot,
                        *draw,
                        *scissor,
                        sample_count,
                        motion,
                        Some(gpu_work),
                    );
                }
            }
            // A mask only ever sits inside a group, and a frame with
            // groups is encoded in order, not here.
            DrawCommand::PathMask { .. } => {}
            DrawCommand::Text { .. }
            | DrawCommand::Icon { .. }
            | DrawCommand::HostTexture(_)
            | DrawCommand::Backdrop { .. }
            | DrawCommand::Custom { .. }
            | DrawCommand::PushGroup { .. }
            | DrawCommand::PopGroup => {}
        }
    }
}

/// A UI-only frame's glyphs and icons, over its geometry.
#[allow(clippy::too_many_arguments)]
fn encode_glyph_pass_on_view(
    text: &TextPipeline,
    text_target: &text::TextPipelineTarget,
    icons: &IconPipeline,
    icon_target: &icon::IconPipelineTarget,
    motion: &wgpu::BindGroup,
    root_view: &wgpu::TextureView,
    encoder: &mut wgpu::CommandEncoder,
    commands: &[DrawCommand],
    dest_physical: [u32; 2],
    gpu_work: &GpuWorkSink,
    dest_passes: &mut DestPassCounts,
) {
    if !commands
        .iter()
        .any(|command| matches!(command, DrawCommand::Text { .. } | DrawCommand::Icon { .. }))
    {
        return;
    }
    let mut pass =
        DestTarget::begin_color_pass_on_view(encoder, root_view, wgpu::LoadOp::Load, dest_passes);
    restore_dest_viewport(&mut pass, dest_physical);
    for command in commands {
        match command {
            DrawCommand::Text { prepared, scissor } => {
                text.draw(
                    text_target,
                    &mut pass,
                    prepared,
                    *scissor,
                    Some(motion),
                    Some(gpu_work),
                );
            }
            DrawCommand::Icon {
                first,
                count,
                scissor,
            } => {
                icons.draw(
                    icon_target,
                    &mut pass,
                    *first,
                    *count,
                    *scissor,
                    Some(motion),
                    Some(gpu_work),
                );
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn encode_ordered(
    pipelines: &mut EncodeOrdered<'_>,
    stack: &mut Vec<GroupFrame>,
    layer_ready: &mut Vec<bool>,
    encoder: &mut wgpu::CommandEncoder,
    dest: Option<&DestTarget>,
    root_view: &wgpu::TextureView,
    dest_physical: [u32; 2],
    initial_load: wgpu::LoadOp<wgpu::Color>,
    commands: &[DrawCommand],
    dest_passes: &mut DestPassCounts,
    partial_damage: Option<PhysicalRect>,
) {
    const SAMPLE_COUNT: u32 = 1;
    let mut index = 0;
    let mut dest_load = initial_load;
    stack.clear();
    layer_ready.clear();
    while index < commands.len() {
        match &commands[index] {
            DrawCommand::PushGroup { layer, slot } => {
                if stack.is_empty()
                    && let Some(dmg) = partial_damage
                    && pipelines.group_extents_exact
                    && !dest
                        .expect("dest target present for groups")
                        .clears_outside(*slot)
                {
                    let disjoint = match pipelines.group_extents.get(*slot as usize) {
                        Some(GroupExtent::Empty) => true,
                        Some(GroupExtent::Rect(rect)) => {
                            let hit = intersect_physical(*rect, dmg);
                            hit.width == 0 || hit.height == 0
                        }
                        Some(GroupExtent::All) | None => false,
                    };
                    if disjoint {
                        let mut nested = 1usize;
                        index += 1;
                        while index < commands.len() && nested > 0 {
                            match &commands[index] {
                                DrawCommand::PushGroup { .. } => nested += 1,
                                DrawCommand::PopGroup => nested -= 1,
                                _ => {}
                            }
                            index += 1;
                        }
                        continue;
                    }
                }
                if *layer >= layer_ready.len() {
                    layer_ready.resize(*layer + 1, false);
                }
                layer_ready[*layer] = false;
                stack.push(GroupFrame {
                    layer: *layer,
                    slot: *slot,
                });
                index += 1;
            }
            DrawCommand::PopGroup => {
                let Some(frame) = stack.pop() else {
                    index += 1;
                    continue;
                };
                let group_dest = dest.expect("dest target present for groups");
                let clears_outside = group_dest.clears_outside(frame.slot);
                if !layer_ready.get(frame.layer).copied().unwrap_or(false) {
                    if !clears_outside {
                        // Nothing drew into the layer, so it was never cleared:
                        // it still holds whatever last used that depth. An empty
                        // group composites to nothing, filters and blends alike.
                        index += 1;
                        continue;
                    }
                    // Porter-Duff operators that clear or mask out destination pixels
                    // (Copy, SourceIn, SourceOut, DestinationIn, DestinationAtop, and
                    // PushMask) must still run with a transparent source layer.
                    let pass = group_dest.begin_group_pass(
                        encoder,
                        frame.layer,
                        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        dest_passes,
                    );
                    drop(pass);
                    layer_ready[frame.layer] = true;
                }
                // Where the group can change its parent. Outside it the layer
                // is still transparent, which no blend composites into a
                // change: a small group composites only there instead of over
                // the whole dest. A blend that reads the backdrop also copies
                // only there. While something moves on the GPU the extents are
                // the encoded bounds, not where it is now, so only the
                // backdrop copy — which needs them — is limited.
                let reads_backdrop = group_dest.reads_backdrop(frame.slot);
                let whole = PhysicalRect {
                    x: 0,
                    y: 0,
                    width: dest_physical[0],
                    height: dest_physical[1],
                };
                let mut area = None;
                if clears_outside {
                    area = Some(whole);
                } else if reads_backdrop || pipelines.group_extents_exact {
                    let region = match pipelines.group_extents.get(frame.slot as usize) {
                        Some(GroupExtent::Empty) => {
                            // Nothing drawn: every blend of a transparent
                            // source leaves the backdrop as it was.
                            index += 1;
                            continue;
                        }
                        Some(GroupExtent::Rect(rect)) => intersect_physical(*rect, whole),
                        Some(GroupExtent::All) | None => whole,
                    };
                    if region.width == 0 || region.height == 0 {
                        index += 1;
                        continue;
                    }
                    area = Some(region);
                }
                if let Some(dmg) = partial_damage.filter(|_| stack.is_empty()) {
                    let clipped = intersect_physical(area.unwrap_or(whole), dmg);
                    if clipped.width == 0 || clipped.height == 0 {
                        index += 1;
                        continue;
                    }
                    area = Some(clipped);
                }
                if let Some(region) = area.filter(|_| reads_backdrop) {
                    let group_dest = dest.expect("dest target present for reading blend");
                    // The blend reads what it lands on: bring the parent up
                    // to date — a first use still has to clear it — and copy
                    // it before compositing over it.
                    let parent = stack.last().map(|parent| parent.layer);
                    match parent {
                        Some(layer) => {
                            if let wgpu::LoadOp::Clear(_) = group_layer_load(layer_ready, layer) {
                                let mut pass = group_dest.begin_group_pass(
                                    encoder,
                                    layer,
                                    wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                    dest_passes,
                                );
                                restore_dest_viewport(&mut pass, dest_physical);
                            }
                        }
                        None => ensure_root_partial_clear(
                            pipelines,
                            root_view,
                            encoder,
                            dest_physical,
                            &mut dest_load,
                            dest_passes,
                            partial_damage,
                        ),
                    }
                    group_dest.copy_backdrop(encoder, parent, region);
                }
                let group_dest = dest.expect("dest target present for groups");
                let mut pass = match stack.last() {
                    Some(parent) => {
                        let load = group_layer_load(layer_ready, parent.layer);
                        group_dest.begin_group_pass(encoder, parent.layer, load, dest_passes)
                    }
                    None => {
                        ensure_root_partial_clear(
                            pipelines,
                            root_view,
                            encoder,
                            dest_physical,
                            &mut dest_load,
                            dest_passes,
                            partial_damage,
                        );
                        let pass = DestTarget::begin_color_pass_on_view(
                            encoder,
                            root_view,
                            dest_load,
                            dest_passes,
                        );
                        dest_load = wgpu::LoadOp::Load;
                        pass
                    }
                };
                restore_dest_viewport(&mut pass, dest_physical);
                let area = area.unwrap_or(whole);
                pass.set_scissor_rect(area.x, area.y, area.width, area.height);
                dest_passes.composite_pixels += u64::from(area.width) * u64::from(area.height);
                group_dest.composite_group(
                    &mut pass,
                    frame.layer,
                    frame.slot,
                    Some(pipelines.motion),
                    Some(pipelines.gpu_work),
                );
                drop(pass);
                index += 1;
            }
            _ => {
                if let DrawCommand::Backdrop {
                    index: backdrop_index,
                } = &commands[index]
                {
                    let Some(request) =
                        BackdropPipeline::request(pipelines.backdrop_target, *backdrop_index)
                            .copied()
                    else {
                        index += 1;
                        continue;
                    };
                    if let Some(dmg) = partial_damage.filter(|_| stack.is_empty()) {
                        let dest_hit =
                            intersect_physical(request.dest_physical_rect(dest_physical), dmg);
                        let sample_hit =
                            intersect_physical(request.padded_sample_rect(dest_physical), dmg);
                        if (dest_hit.width == 0 || dest_hit.height == 0)
                            && (sample_hit.width == 0 || sample_hit.height == 0)
                        {
                            index += 1;
                            continue;
                        }
                    }
                    let backdrop_dest = dest.expect("dest target present for backdrop");
                    ensure_root_partial_clear(
                        pipelines,
                        root_view,
                        encoder,
                        dest_physical,
                        &mut dest_load,
                        dest_passes,
                        partial_damage,
                    );
                    pipelines.backdrop.encode(
                        pipelines.backdrop_target,
                        __framework::device(pipelines.gpu),
                        encoder,
                        backdrop_dest.color_view(),
                        dest_physical,
                        backdrop_dest.color_view(),
                        &request,
                        pipelines.quad_target.paint_buffer(),
                        Some(pipelines.gpu_work),
                        &mut dest_passes.backdrop,
                        partial_damage.filter(|_| stack.is_empty()),
                    );
                    dest_load = wgpu::LoadOp::Load;
                    index += 1;
                    continue;
                }
                let mut replaced_first_clear = false;
                let partial_first_replace = partial_damage.filter(|damage| {
                    stack.is_empty()
                        && index == 0
                        && matches!(
                            (&dest_load, &commands[index]),
                            (wgpu::LoadOp::Clear(load_color), DrawCommand::HostTexture(prepared))
                                if prepared.can_replace_clear_in(*damage, *load_color)
                        )
                });
                let needs_partial_clear_quad = partial_damage.filter(|_| {
                    stack.is_empty()
                        && matches!(dest_load, wgpu::LoadOp::Clear(_))
                        && partial_first_replace.is_none()
                });
                let pass_load =
                    if partial_first_replace.is_some() || needs_partial_clear_quad.is_some() {
                        replaced_first_clear = partial_first_replace.is_some();
                        wgpu::LoadOp::Load
                    } else if stack.is_empty()
                        && let wgpu::LoadOp::Clear(load_color) = dest_load
                        && let DrawCommand::HostTexture(prepared) = &commands[index]
                        && prepared.can_replace_clear(dest_physical, load_color)
                    {
                        replaced_first_clear = true;
                        // SAFETY: `commands[index]` is a full-viewport `BlendState::REPLACE`
                        // `HostTexture` whose fragment shader overwrites every pixel of `root_view`.
                        unsafe { wgpu::LoadOp::DontCare(wgpu::LoadOpDontCare::enabled()) }
                    } else {
                        match stack.last() {
                            Some(frame) => group_layer_load(layer_ready, frame.layer),
                            None => dest_load,
                        }
                    };
                let mut pass = match stack.last() {
                    Some(frame) => dest
                        .expect("dest target present for groups")
                        .begin_group_pass(encoder, frame.layer, pass_load, dest_passes),
                    None => {
                        let pass = DestTarget::begin_color_pass_on_view(
                            encoder,
                            root_view,
                            pass_load,
                            dest_passes,
                        );
                        dest_load = wgpu::LoadOp::Load;
                        pass
                    }
                };
                restore_dest_viewport(&mut pass, dest_physical);
                if let Some(dmg) = needs_partial_clear_quad {
                    pipelines.dest_pipelines.draw_clear_rect(
                        pipelines.clear_rect_target,
                        &mut pass,
                        dest_physical,
                        dmg,
                        Some(pipelines.gpu_work),
                    );
                    restore_dest_viewport(&mut pass, dest_physical);
                }
                if replaced_first_clear && let DrawCommand::HostTexture(prepared) = &commands[index]
                {
                    pipelines.host_textures.draw_clipped(
                        pipelines.host_texture_target,
                        prepared,
                        &mut pass,
                        dest_physical,
                        partial_first_replace,
                        true,
                        Some(pipelines.motion),
                        Some(pipelines.gpu_work),
                    );
                    restore_dest_viewport(&mut pass, dest_physical);
                    index += 1;
                }
                let root_partial_damage = partial_damage.filter(|_| stack.is_empty());
                let clip_scissor = |scissor: PhysicalRect| match root_partial_damage {
                    Some(dmg) => crate::gpu_view::intersect_physical(scissor, dmg),
                    None => scissor,
                };
                while index < commands.len() {
                    match &commands[index] {
                        DrawCommand::PushGroup { .. } | DrawCommand::PopGroup => break,
                        DrawCommand::Backdrop { .. } => break,
                        DrawCommand::Quads { range, scissor } => {
                            let clipped = clip_scissor(*scissor);
                            if clipped.width > 0 && clipped.height > 0 {
                                pipelines.quads.draw(
                                    pipelines.quad_target,
                                    &mut pass,
                                    range.clone(),
                                    clipped,
                                    SAMPLE_COUNT,
                                    pipelines.motion,
                                    Some(pipelines.gpu_work),
                                );
                            }
                        }
                        DrawCommand::Mesh { range, scissor } => {
                            let clipped = clip_scissor(*scissor);
                            if clipped.width > 0 && clipped.height > 0 {
                                pipelines.meshes.draw(
                                    pipelines.mesh_target,
                                    &mut pass,
                                    range,
                                    clipped,
                                    SAMPLE_COUNT,
                                    Some(pipelines.motion),
                                    Some(pipelines.gpu_work),
                                );
                            }
                        }
                        DrawCommand::Path { range, scissor } => {
                            let clipped = clip_scissor(*scissor);
                            if clipped.width > 0 && clipped.height > 0 {
                                pipelines.meshes.draw_path(
                                    pipelines.mesh_target,
                                    &mut pass,
                                    range,
                                    clipped,
                                    SAMPLE_COUNT,
                                    Some(pipelines.motion),
                                    Some(pipelines.gpu_work),
                                );
                            }
                        }
                        #[cfg(feature = "charts")]
                        DrawCommand::Chart {
                            slot,
                            draw,
                            scissor,
                        } => {
                            let clipped = clip_scissor(*scissor);
                            if clipped.width > 0
                                && clipped.height > 0
                                && let Some(pipeline) = pipelines.charts
                            {
                                pipelines.chart_target.draw(
                                    pipeline,
                                    &mut pass,
                                    *slot,
                                    *draw,
                                    clipped,
                                    SAMPLE_COUNT,
                                    pipelines.motion,
                                    Some(pipelines.gpu_work),
                                );
                            }
                        }
                        DrawCommand::PathMask {
                            range,
                            scissor,
                            mode,
                        } => {
                            let clipped = clip_scissor(*scissor);
                            if clipped.width > 0 && clipped.height > 0 {
                                pipelines.meshes.draw_mask(
                                    pipelines.mesh_target,
                                    &mut pass,
                                    range,
                                    clipped,
                                    *mode,
                                    Some(pipelines.motion),
                                    Some(pipelines.gpu_work),
                                );
                            }
                        }
                        DrawCommand::Text { prepared, scissor } => {
                            let clipped = clip_scissor(*scissor);
                            if clipped.width > 0 && clipped.height > 0 {
                                pipelines.text.draw(
                                    pipelines.text_target,
                                    &mut pass,
                                    prepared,
                                    clipped,
                                    Some(pipelines.motion),
                                    Some(pipelines.gpu_work),
                                );
                            }
                        }
                        DrawCommand::Icon {
                            first,
                            count,
                            scissor,
                        } => {
                            let clipped = clip_scissor(*scissor);
                            if clipped.width > 0 && clipped.height > 0 {
                                pipelines.icons.draw(
                                    pipelines.icon_target,
                                    &mut pass,
                                    *first,
                                    *count,
                                    clipped,
                                    Some(pipelines.motion),
                                    Some(pipelines.gpu_work),
                                );
                            }
                        }
                        DrawCommand::HostTexture(prepared) => {
                            pipelines.host_textures.draw_clipped(
                                pipelines.host_texture_target,
                                prepared,
                                &mut pass,
                                dest_physical,
                                root_partial_damage,
                                false,
                                Some(pipelines.motion),
                                Some(pipelines.gpu_work),
                            );
                            restore_dest_viewport(&mut pass, dest_physical);
                        }
                        DrawCommand::Custom {
                            node,
                            renderer,
                            bounds,
                            clip,
                        } if bounds.width > 0 && bounds.height > 0 => {
                            if !node.custom.dedicated_pass {
                                let encoded = draw_custom_run(
                                    commands,
                                    index,
                                    renderer,
                                    &mut ScenePass::new(&mut pass, dest_physical),
                                    pipelines.gpu,
                                    pipelines.format,
                                    pipelines.presentation,
                                    pipelines.gpu_work,
                                );
                                if encoded > 0 {
                                    restore_dest_viewport(&mut pass, dest_physical);
                                    index += encoded;
                                    continue;
                                }
                                if renderer.draw_in_pass(
                                    node,
                                    &mut ScenePass::new(&mut pass, dest_physical),
                                    SceneGpuPassContext {
                                        gpu: pipelines.gpu,
                                        target_format: pipelines.format,
                                        presentation: pipelines.presentation,
                                        bounds: *bounds,
                                        clip: *clip,
                                        dest_size: dest_physical,
                                        gpu_work: Some(pipelines.gpu_work),
                                    },
                                ) {
                                    restore_dest_viewport(&mut pass, dest_physical);
                                    index += 1;
                                    continue;
                                }
                            }
                            break;
                        }
                        DrawCommand::Custom { .. } => {}
                    }
                    index += 1;
                }
                drop(pass);
                if let Some(DrawCommand::Custom {
                    node,
                    renderer,
                    bounds,
                    clip,
                }) = commands.get(index)
                {
                    if bounds.width > 0 && bounds.height > 0 {
                        let target = match stack.last() {
                            Some(frame) => dest
                                .expect("dest target present for groups")
                                .group_view(frame.layer),
                            None => root_view,
                        };
                        renderer.render(
                            node,
                            SceneGpuRenderContext::new(
                                pipelines.gpu,
                                pipelines.format,
                                pipelines.presentation,
                                *bounds,
                                *clip,
                                dest_physical,
                                Some(pipelines.gpu_work),
                                encoder,
                                target,
                            ),
                        );
                    }
                    index += 1;
                }
            }
        }
    }
    // Every command may have been an empty group, skipped: the dest still
    // owes its clear.
    ensure_root_partial_clear(
        pipelines,
        root_view,
        encoder,
        dest_physical,
        &mut dest_load,
        dest_passes,
        partial_damage,
    );
}

/// Offer the renderer the run of `Custom` commands starting at `start` that
/// share its renderer instance and want no dedicated pass.
///
/// The run is a contiguous slice of the display list, so any other command
/// between two custom nodes ends it and document order is untouched. Returns
/// how many commands the renderer encoded; `0` means it declined and the caller
/// falls back to the single-node path.
#[allow(clippy::too_many_arguments)]
fn draw_custom_run(
    commands: &[DrawCommand],
    start: usize,
    renderer: &Arc<dyn SceneGpuRenderer>,
    pass: &mut ScenePass<'_, '_>,
    gpu: &GpuContext,
    format: GpuTextureFormat,
    presentation: ScenePresentationProfile,
    gpu_work: &GpuWorkSink,
) -> usize {
    let capacity = renderer.batch_capacity();
    if capacity <= 1 {
        return 0;
    }
    let mut run: Vec<SceneGpuBatchNode<'_>> = Vec::new();
    for command in &commands[start..] {
        let DrawCommand::Custom {
            node,
            renderer: candidate,
            bounds,
            clip,
        } = command
        else {
            break;
        };
        if !Arc::ptr_eq(renderer, candidate)
            || node.custom.dedicated_pass
            || bounds.width == 0
            || bounds.height == 0
            || run.len() == capacity
        {
            break;
        }
        run.push(SceneGpuBatchNode {
            node,
            bounds: *bounds,
            clip: *clip,
        });
    }
    if run.len() < 2 {
        return 0;
    }
    let encoded = renderer.draw_batch_in_pass(
        &run,
        pass,
        SceneGpuBatchPassContext {
            gpu,
            target_format: format,
            presentation,
            dest_size: pass.dest_size(),
            gpu_work: Some(gpu_work),
        },
    );
    encoded.min(run.len())
}

fn group_layer_load(ready: &mut Vec<bool>, layer: usize) -> wgpu::LoadOp<wgpu::Color> {
    if layer >= ready.len() {
        ready.resize(layer + 1, false);
    }
    if ready[layer] {
        wgpu::LoadOp::Load
    } else {
        ready[layer] = true;
        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
    }
}

fn restore_dest_viewport(pass: &mut wgpu::RenderPass<'_>, dest_physical: [u32; 2]) {
    pass.set_viewport(
        0.0,
        0.0,
        dest_physical[0].max(1) as f32,
        dest_physical[1].max(1) as f32,
        0.0,
        1.0,
    );
}

fn ensure_root_partial_clear(
    pipelines: &EncodeOrdered<'_>,
    root_view: &wgpu::TextureView,
    encoder: &mut wgpu::CommandEncoder,
    dest_physical: [u32; 2],
    dest_load: &mut wgpu::LoadOp<wgpu::Color>,
    dest_passes: &mut DestPassCounts,
    partial_damage: Option<PhysicalRect>,
) {
    if matches!(*dest_load, wgpu::LoadOp::Clear(_)) {
        if let Some(dmg) = partial_damage {
            let mut pass = DestTarget::begin_color_pass_on_view(
                encoder,
                root_view,
                wgpu::LoadOp::Load,
                dest_passes,
            );
            restore_dest_viewport(&mut pass, dest_physical);
            pipelines.dest_pipelines.draw_clear_rect(
                pipelines.clear_rect_target,
                &mut pass,
                dest_physical,
                dmg,
                Some(pipelines.gpu_work),
            );
            drop(pass);
        } else {
            let mut pass =
                DestTarget::begin_color_pass_on_view(encoder, root_view, *dest_load, dest_passes);
            restore_dest_viewport(&mut pass, dest_physical);
            drop(pass);
        }
        *dest_load = wgpu::LoadOp::Load;
    }
}

/// Whether a quad paints no pixel at all: no fill, no visible edge, outline
/// or shadow, no image, material or backdrop. Such boxes still lay out, hit
/// and clip; they only have nothing to draw.
fn quad_paints_nothing(
    background: Option<nana_ui_core::PaintColor>,
    border_color: Option<nana_ui_core::PaintColor>,
    border_width: f32,
    shadow: Option<&nana_ui_runtime::scene_contract::ComponentElevation>,
    surface: &nana_ui_scene::QuadSurfacePaint,
) -> bool {
    let edge = (border_width > 0.0 && border_color.is_some())
        || surface
            .border_widths
            .iter()
            .zip(&surface.border_colors)
            .any(|(width, color)| *width > 0.0 && (color.is_some() || border_color.is_some()));
    background.is_none()
        && !edge
        && shadow.is_none()
        && surface.extra_shadows.is_empty()
        && surface.border_image.is_none()
        && !(surface.outline_width > 0.0 && surface.outline_color.is_some())
        && surface.background_material.is_none()
        && surface.border_material.is_none()
        && surface.background_image.is_none()
        && surface.background_layers.is_empty()
        && surface.content_image.is_none()
        && surface
            .backdrop_filter
            .is_none_or(|filter| !filter.is_active())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pipeline_cache_tests;

#[cfg(test)]
mod presentation_tests;

#[cfg(test)]
mod scroll_fade_tests;

#[cfg(all(test, feature = "rich-text"))]
mod glyph_prefix_tests;

/// Whether `rect` (layout space), under `affine` into logical target space,
/// reaches the `size` physical-pixel target.
fn rect_meets_target(
    rect: nana_ui_scene::SceneRect,
    affine: [f32; 6],
    scale: f32,
    size: [u32; 2],
) -> bool {
    let corners = [
        [rect.x, rect.y],
        [rect.x + rect.width, rect.y],
        [rect.x, rect.y + rect.height],
        [rect.x + rect.width, rect.y + rect.height],
    ]
    .map(|[x, y]| clip::transform_point(affine, x, y));
    let (mut min, mut max) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for corner in corners {
        for axis in 0..2 {
            min[axis] = min[axis].min(corner[axis] * scale);
            max[axis] = max[axis].max(corner[axis] * scale);
        }
    }
    // One pixel of slack for the clip's anti-aliased edge; NaN fails closed
    // to drawing.
    !(max[0] < -1.0
        || max[1] < -1.0
        || min[0] > size[0] as f32 + 1.0
        || min[1] > size[1] as f32 + 1.0)
}

/// Painter tests record into encoders and targets of the shared test device
/// directly; the frame contract has tests of its own.
#[cfg(test)]
impl SceneWgpuPainter {
    pub(crate) fn for_test(format: wgpu::TextureFormat) -> Self {
        let guard = crate::test_gpu::lock();
        let mut painter = Self::new(
            &crate::test_gpu::context(),
            __framework::format_from_wgpu(format),
        );
        painter._test_gpu_guard = Some(guard);
        painter
    }

    pub(crate) fn paint_encoder(
        &mut self,
        scene: &UiScene,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport: ScenePaintViewport,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) -> Result<(), ScenePaintError> {
        self.paint_encoder_with_options(
            scene,
            encoder,
            target,
            viewport,
            ScenePaintOptions::default(),
            host_textures,
            gpu_renderers,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_encoder_with_options(
        &mut self,
        scene: &UiScene,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport: ScenePaintViewport,
        options: ScenePaintOptions,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) -> Result<(), ScenePaintError> {
        self.outside_frames();
        self.try_sync_effective_presentation(scene, &viewport, host_textures)?;
        self.paint_recorded(
            DEFAULT_TARGET_ID,
            scene,
            encoder,
            target,
            viewport,
            options,
            host_textures,
            gpu_renderers,
            None,
        )
    }

    /// An encoder of the caller's own is submitted on its own: its queue
    /// writes land ahead of its passes alone, as the first paint's do.
    fn outside_frames(&mut self) {
        self.core.last_frame = None;
        self.core.text.set_follows_in_frame(false);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_target_encoder(
        &mut self,
        id: RenderTargetId,
        scene: &UiScene,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport: ScenePaintViewport,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) -> Result<(), ScenePaintError> {
        self.paint_target_encoder_with_options(
            id,
            scene,
            encoder,
            target,
            viewport,
            ScenePaintOptions::default(),
            host_textures,
            gpu_renderers,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_target_encoder_with_options(
        &mut self,
        id: RenderTargetId,
        scene: &UiScene,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport: ScenePaintViewport,
        options: ScenePaintOptions,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) -> Result<(), ScenePaintError> {
        self.outside_frames();
        self.try_sync_effective_presentation(scene, &viewport, host_textures)?;
        self.paint_recorded(
            id,
            scene,
            encoder,
            target,
            viewport,
            options,
            host_textures,
            gpu_renderers,
            None,
        )
    }

    fn default_target(&self) -> Option<&TargetResources> {
        self.targets.get(&DEFAULT_TARGET_ID)
    }

    fn default_target_mut(&mut self) -> &mut TargetResources {
        let core = &self.core;
        self.targets
            .entry(DEFAULT_TARGET_ID)
            .or_insert_with(|| core.new_target_resources())
    }
}
