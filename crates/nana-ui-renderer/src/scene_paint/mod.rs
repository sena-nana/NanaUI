//! Nana-owned WGPU painter for [`UiScene`].
//!
//! This is the product Scene backend. It paints [`UiScene`] through the host GPU.
//! The host owns the [`GpuContext`] and each frame's [`FrameContext`]. HostTexture is sampled in document order
//! inside the current dest (or opacity-group) pass; groups do not open a pass
//! per HostTexture slot.

#[cfg(any(test, not(target_vendor = "apple")))]
mod archive;
mod backdrop;
mod batch_traits;
mod buffer_upload;
#[cfg(feature = "charts")]
mod chart;
mod clip;
mod color;
mod damage;
mod dest;
mod frame_key;
mod frame_plan;
pub(crate) mod host_texture;
mod icon;
pub(crate) mod icon_raster;
mod image_resample;
pub(crate) mod image_url;
mod inline_gpu;
mod material;
mod mesh;
pub(crate) mod motion;
#[cfg(target_vendor = "apple")]
mod msl_precompiled;
#[cfg(any(test, not(any(target_vendor = "apple", target_os = "windows"))))]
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

#[cfg(target_os = "windows")]
pub(crate) fn precompiled_gpu_view(
    program: wgsl::Program,
    device: &wgpu::Device,
    layout: u64,
) -> wgsl::Program {
    program.precompiled(
        &precompiled::GPU_VIEW,
        precompiled::runs_on_device(device),
        || layout,
    )
}

#[cfg(target_os = "windows")]
pub(crate) fn precompiled_transfer(
    program: wgsl::Program,
    device: &wgpu::Device,
    layout: u64,
) -> wgsl::Program {
    program.precompiled(
        &precompiled::TRANSFER,
        precompiled::runs_on_device(device),
        || layout,
    )
}

#[cfg(target_os = "windows")]
pub(crate) fn precompiled_window_output_straight(
    program: wgsl::Program,
    device: &wgpu::Device,
    layout: u64,
) -> wgsl::Program {
    program.precompiled(
        &precompiled::WINDOW_OUTPUT_STRAIGHT,
        precompiled::runs_on_device(device),
        || layout,
    )
}

#[cfg(target_os = "windows")]
pub(crate) fn precompiled_native_content(
    program: wgsl::Program,
    device: &wgpu::Device,
    layout: u64,
) -> wgsl::Program {
    program.precompiled(
        &precompiled::NATIVE_CONTENT,
        precompiled::runs_on_device(device),
        || layout,
    )
}
mod presentation_color;
mod quad;
mod retained_buffer;
mod row_hash;
mod surface_cursor;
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
pub use surface_cursor::SurfaceCursor;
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

mod batching;
mod core;
mod encode;
mod op_marks;
mod presentation;
mod span_cache;

use backdrop::BackdropPipeline;
use batch_traits::BatchTraits;
use clip::{
    FragmentClip, LogicalRect, PaintOrigin, extra_fragment_clips, intersect_physical,
    mesh_extra_fragment_clips, overlaps_physical, paint_origin, physical_bounds, transformed_aabb,
    transformed_aabb_projective, union_physical,
};
pub use color::pack_linear;
pub(crate) use color::pack_paint_color;
use dest::{DestPassCounts, DestTarget, GroupSlot};
use frame_key::{FrameKey, ResourceVersion, TargetConfig};
use host_texture::{GpuTexturePipeline, PreparedHostTexture};
use icon::{IconPipeline, PreparedIcon};
use mesh::{MeshPipeline, MeshRange, PathRange};
use motion::{MotionGpuResources, eval_format_for_gpu};
use quad::QuadPipeline;
use text::{PreparedText, TextPipeline, TextProgram};

pub use self::core::TargetPainted;
use self::core::*;
pub use self::core::{
    AlphaEncoding, PaintOutcome, PaintRequest, RenderTargetId, ScenePaintOptions,
    ScenePaintViewport, SceneWgpuPainter,
};
use batching::*;
use encode::*;
pub use presentation::negotiate_presentation_for_gpu;
use presentation::*;
pub use presentation::{ScenePresentationColorSpace, ScenePresentationProfile};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pipeline_cache_tests;

#[cfg(test)]
mod presentation_tests;

#[cfg(test)]
mod scroll_fade_tests;

#[cfg(test)]
mod kept_frame_tests;

#[cfg(all(test, feature = "rich-text"))]
mod glyph_prefix_tests;
