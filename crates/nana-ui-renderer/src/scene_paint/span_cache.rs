//! Incremental static/dynamic bucketed batch cache for [`super::SceneWgpuPainter`].
//!
//! Instead of discarding all GPU buffers and walking every primitive when 1–3
//! live widgets change in a dense window, operations from `visible_operations`
//! are partitioned along `StableNodeId` boundaries into small retained buckets.
//! Unchanged buckets reuse their existing [`BufferSpan`] slots across `Quad`,
//! `Icon`, `Mesh`, and `Path` buffers, while `Text` skips shaping/preparation
//! (and skips GPU upload altogether when no text or text-adjacency boundary
//! changed). Mutated buckets stage their replacement geometry and commit in-place
//! into `SpanArena`s whenever capacity suffices.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use nana_ui_runtime::StableNodeId;
use nana_ui_scene::{
    AffineTransform, ClipRegion, ClipShape, LayerMaskMode, OpacityGroup, QuadSurfacePaint,
    RenderOperation, SceneDraw, ScenePrimitiveKind, UiScene,
};

use super::HostTextureRegistry;
use super::backdrop::{BackdropPipeline, BackdropRequest};
use super::batching::{
    push_cached_text_head, push_icon_run, push_mesh_draw, push_path_draw, push_quad_range,
    push_text_run, sync_opacity_groups,
};
use super::core::{
    DrawCommand, EncodeScratch, OpaqueCoverQuad, PainterCore, TargetResources, TextureBindingKey,
};
use super::dest::GroupSlot;
use super::encode::group_extents_into;
use super::frame_key::{ResourceVersion, TargetConfig};
use super::frame_plan::{EmitLoopState, FrameParams, PreparedFrameBatch, emit_single_operation};
use super::host_texture::PreparedHostTexture;
use super::icon::{IconBucketSpan, IconPipeline};
use super::mesh::{MeshBucketSpan, MeshRange, PathRange};
use super::natural_sizes::RetainedNaturalQuad;
use super::quad::{QuadBucketSpan, remap_stage_paint};
use super::retained_buffer::BufferSpan;
use super::text::{CachedTextRun, PreparedText, TextPipeline, UNTRACKED_REVISION};
use super::url_texture_cache::RetainedUrlUse;
use super::validate::{ResolvedCustomNodes, ScenePaintError};
use crate::PhysicalRect;
use crate::gpu_work::GpuWorkSink;
use crate::scene_gpu::{SceneGpuNode, SceneGpuRenderer, SceneGpuRendererRegistry};

/// Maximum operations grouped into one incremental bucket when crossing node boundaries.
const BUCKET_MAX_OPS: usize = 8;

#[derive(Clone, PartialEq)]
struct RootKey {
    config: TargetConfig,
    corner_exponent_bits: u32,
    resource_version: ResourceVersion,
    resources: Vec<TextureBindingKey>,
    gpu_motion_live: bool,
    icon_atlas_epoch: u64,
}

impl RootKey {
    fn of(
        core: &PainterCore,
        target_res: &TargetResources,
        frame: &FrameParams,
        resolved: &ResolvedCustomNodes,
    ) -> Self {
        Self {
            config: frame.key.config,
            corner_exponent_bits: frame.corner_exponent.to_bits(),
            resource_version: core.resource_version(),
            resources: resolved.resources.clone(),
            gpu_motion_live: frame.gpu_motion_live,
            icon_atlas_epoch: IconPipeline::atlas_epoch(&target_res.icons),
        }
    }
}

/// Fast two-lane 64-bit FNV-1a hasher for collision-resistant op fingerprinting.
#[derive(Clone, Copy)]
struct DualHash(u64, u64);

impl DualHash {
    const fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325, 0x1000_0000_01b3_9e37)
    }

    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.0 ^= v;
        self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        self.1 = self.1.rotate_left(13) ^ v.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.1 = self.1.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    }

    #[inline]
    fn write_u32(&mut self, v: u32) {
        self.write_u64(u64::from(v));
    }

    #[inline]
    fn write_f32(&mut self, v: f32) {
        self.write_u32(v.to_bits());
    }

    #[inline]
    fn write_bytes(&mut self, bytes: &[u8]) {
        self.write_u64(bytes.len() as u64);
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            self.write_u64(u64::from_le_bytes(chunk.try_into().expect("8-byte chunk")));
        }
        let rem = chunks.remainder();
        if !rem.is_empty() {
            let mut tail = [0u8; 8];
            tail[..rem.len()].copy_from_slice(rem);
            self.write_u64(u64::from_le_bytes(tail));
        }
    }

    #[inline]
    fn finish(self) -> u128 {
        (u128::from(self.0) << 64) | u128::from(self.1)
    }
}

#[derive(Clone)]
struct OpFingerprint {
    hash: u128,
    node: StableNodeId,
    revision: u64,
    clips: Arc<[ClipRegion]>,
    opacity_groups: Arc<[OpacityGroup]>,
    complex_surface: Option<Box<QuadSurfacePaint>>,
}

impl OpFingerprint {
    fn same(&self, other: &Self) -> bool {
        if self.hash != other.hash || self.node != other.node || self.revision != other.revision {
            return false;
        }
        let clips_same =
            Arc::ptr_eq(&self.clips, &other.clips) || self.clips.as_ref() == other.clips.as_ref();
        if !clips_same {
            return false;
        }
        let groups_same = Arc::ptr_eq(&self.opacity_groups, &other.opacity_groups)
            || self.opacity_groups.as_ref() == other.opacity_groups.as_ref();
        if !groups_same {
            return false;
        }
        match (&self.complex_surface, &other.complex_surface) {
            (None, None) => true,
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }
}

#[derive(Clone)]
enum RecordedCmd {
    PushGroup(GroupSlot),
    PopGroup,
    Quads {
        range: Range<u32>,
        scissor: PhysicalRect,
        painted: PhysicalRect,
        opaque_cover: Option<(PhysicalRect, [f32; 4])>,
    },
    Icon {
        first: usize,
        count: usize,
        scissor: PhysicalRect,
        painted: PhysicalRect,
    },
    Mesh {
        range: MeshRange,
        scissor: PhysicalRect,
        painted: PhysicalRect,
    },
    Path {
        range: PathRange,
        scissor: PhysicalRect,
        painted: PhysicalRect,
    },
    PathMask {
        range: PathRange,
        scissor: PhysicalRect,
        mode: LayerMaskMode,
    },
    Text {
        prepared: PreparedText,
        cached: Option<CachedTextRun>,
        scissor: PhysicalRect,
        painted: PhysicalRect,
        opaque_backdrop: bool,
    },
    Backdrop(BackdropRequest),
    HostTexture {
        slot: Arc<str>,
        prepared: PreparedHostTexture,
    },
    InlineGpu {
        type_id: std::any::TypeId,
        slot: u32,
        draw: u32,
        scissor: PhysicalRect,
    },
    Custom {
        node: SceneGpuNode,
        renderer: Arc<dyn SceneGpuRenderer>,
        bounds: PhysicalRect,
        clip: PhysicalRect,
    },
}

#[derive(Clone)]
struct RecordedOp {
    op: RenderOperation,
    fp: OpFingerprint,
    prefix_pops: usize,
    opacity_groups: Arc<[OpacityGroup]>,
    painter_opaque_backdrop: bool,
    pending_text_emit: bool,
    cmds: Vec<RecordedCmd>,
}

struct PlannedBucket {
    anchor_node: StableNodeId,
    ops_range: Range<usize>,
    fps: Vec<OpFingerprint>,
    bucket_hash: u64,
    has_text: bool,
    has_inline_gpu: bool,
    is_volatile: bool,
}

impl PlannedBucket {
    fn matches(&self, cached: &CachedBucket) -> bool {
        if self.is_volatile
            || cached.is_volatile
            || self.bucket_hash != cached.bucket_hash
            || self.anchor_node != cached.anchor_node
            || self.fps.len() != cached.ops.len()
        {
            return false;
        }
        self.fps
            .iter()
            .zip(cached.ops.iter())
            .all(|(a, b)| a.same(&b.fp))
    }
}

struct CachedBucket {
    anchor_node: StableNodeId,
    bucket_hash: u64,
    has_text: bool,
    has_inline_gpu: bool,
    is_volatile: bool,
    quad_span: QuadBucketSpan,
    icon_span: IconBucketSpan,
    mesh_span: MeshBucketSpan,
    url_uses: Vec<RetainedUrlUse>,
    natural_quads: Vec<RetainedNaturalQuad>,
    ops: Vec<RecordedOp>,
    trailing_pops: usize,
}

impl CachedBucket {
    /// Whether this bucket emits any non-text draw/group command that breaks text merging.
    fn text_topology_bits(&self) -> (usize, bool) {
        let mut text_count = 0usize;
        let mut has_breaker = false;
        for op in &self.ops {
            if op.prefix_pops > 0 {
                has_breaker = true;
            }
            for cmd in &op.cmds {
                if matches!(cmd, RecordedCmd::Text { .. }) {
                    text_count += 1;
                } else {
                    has_breaker = true;
                }
            }
        }
        if self.trailing_pops > 0 {
            has_breaker = true;
        }
        (text_count, has_breaker)
    }
}

#[derive(Default)]
pub(super) struct BucketedBatchCache {
    root: Option<RootKey>,
    text_atlas_epoch: u64,
    text_topology_sig: u64,
    buckets: Vec<CachedBucket>,
    op_scratch: EncodeScratch,
}

fn feed_paint_color(h: &mut DualHash, c: nana_ui_core::PaintColor) {
    match c {
        nana_ui_core::PaintColor::Srgb { rgba } => {
            h.write_u32(1);
            for v in rgba {
                h.write_f32(v);
            }
        }
        nana_ui_core::PaintColor::Oklch {
            l,
            c,
            h: hue,
            alpha,
        } => {
            h.write_u32(2);
            h.write_f32(l);
            h.write_f32(c);
            h.write_u32(hue.map_or(0, f32::to_bits));
            h.write_u32(u32::from(hue.is_some()));
            h.write_f32(alpha);
        }
        nana_ui_core::PaintColor::Hsv {
            h: hue,
            s,
            v,
            alpha,
        } => {
            h.write_u32(3);
            h.write_f32(hue);
            h.write_f32(s);
            h.write_f32(v);
            h.write_f32(alpha);
        }
        nana_ui_core::PaintColor::LinearScRgb { channels, alpha } => {
            h.write_u32(4);
            for v in channels {
                h.write_f32(v);
            }
            h.write_f32(alpha);
        }
        nana_ui_core::PaintColor::ThemeRole { role } => {
            h.write_u32(5);
            h.write_u32(role as u32);
        }
        nana_ui_core::PaintColor::ThemeMix(mix) => {
            let (first, second, weight) = mix.parts();
            h.write_u32(6);
            h.write_u32(first as u32);
            h.write_u32(second.map_or(u32::MAX, |r| r as u32));
            h.write_u32(u32::from(weight));
        }
        nana_ui_core::PaintColor::ThemePair(pair) => {
            h.write_u32(7);
            feed_paint_color(h, pair.light());
            feed_paint_color(h, pair.dark());
        }
    }
}

fn feed_opt_paint_color(h: &mut DualHash, c: Option<nana_ui_core::PaintColor>) {
    match c {
        Some(c) => {
            h.write_u32(1);
            feed_paint_color(h, c);
        }
        None => h.write_u32(0),
    }
}

fn feed_affine(h: &mut DualHash, t: AffineTransform) {
    for v in t.0 {
        h.write_f32(v);
    }
    h.write_f32(t.1[0]);
    h.write_f32(t.1[1]);
}

fn feed_rect(h: &mut DualHash, r: nana_ui_scene::SceneRect) {
    h.write_f32(r.x);
    h.write_f32(r.y);
    h.write_f32(r.width);
    h.write_f32(r.height);
}

fn feed_clips(h: &mut DualHash, clips: &[ClipRegion]) {
    h.write_u64(clips.len() as u64);
    for c in clips {
        feed_rect(h, c.bounds);
        feed_affine(h, c.transform);
        h.write_u32(c.motion_id);
        match &c.shape {
            ClipShape::Rect => h.write_u32(0),
            ClipShape::Rounded(r) => {
                h.write_u32(1);
                h.write_f32(*r);
            }
            ClipShape::Ellipse => h.write_u32(2),
            ClipShape::Polygon(pts) => {
                h.write_u32(3);
                h.write_u64(pts.len() as u64);
                for p in pts {
                    h.write_f32(p[0]);
                    h.write_f32(p[1]);
                }
            }
        }
    }
}

fn feed_opacity_groups(h: &mut DualHash, groups: &[OpacityGroup]) {
    h.write_u64(groups.len() as u64);
    for g in groups {
        h.write_u64(g.node.get());
        h.write_f32(g.opacity);
        h.write_f32(g.filter.brightness);
        h.write_f32(g.filter.saturate);
        h.write_f32(g.filter.contrast);
        h.write_f32(g.filter.hue_rotate_deg);
        h.write_f32(g.filter.invert);
        h.write_f32(g.filter.opacity);
        h.write_f32(g.filter.blur_radius);
        h.write_u32(u32::from(g.filter.drop_shadow.is_some()));
        h.write_u32(g.mix_blend.gpu_index());
        h.write_u32(u32::from(g.inset_shadow.is_some()));
        h.write_u32(u32::from(g.edge_fade.is_some()));
        if let Some(fade) = g.edge_fade {
            feed_rect(h, fade.bounds);
            h.write_f32(fade.top);
            h.write_f32(fade.bottom);
        }
        h.write_f32(g.motion_streak[0]);
        h.write_f32(g.motion_streak[1]);
        h.write_u32(g.filter_motion_id);
        h.write_u32(g.opacity_motion_id);
    }
}

fn feed_elevation(
    h: &mut DualHash,
    shadow: Option<&nana_ui_runtime::scene_contract::ComponentElevation>,
) {
    match shadow {
        None => h.write_u32(0),
        Some(s) => {
            h.write_u32(1);
            feed_paint_color(h, s.color);
            h.write_f32(s.offset_x);
            h.write_f32(s.offset_y);
            h.write_f32(s.blur_radius);
            h.write_f32(s.spread_radius);
        }
    }
}

fn fingerprint_operation(
    op: RenderOperation,
    primitive: &SceneDraw<'_>,
    scene: &UiScene,
    gpu_renderers: Option<&SceneGpuRendererRegistry>,
) -> (OpFingerprint, bool, bool, bool) {
    let mut h = DualHash::new();
    let op_tag = match op {
        RenderOperation::Draw(_) => 1u32,
        RenderOperation::InvokeCustom(_) => 2u32,
    };
    h.write_u32(op_tag);
    h.write_u64(primitive.primitive.id.node.get());
    h.write_u64(primitive.primitive.id.slot);
    h.write_u64(primitive.node.get());
    h.write_u64(primitive.revision);
    h.write_f32(primitive.origin[0]);
    h.write_f32(primitive.origin[1]);
    feed_affine(&mut h, primitive.transform);
    h.write_f32(primitive.paint_opacity);
    h.write_u32(u32::from(primitive.primitive.outside_own_layer));
    feed_rect(&mut h, primitive.primitive.bounds);

    let encode = scene.compositor_primitive_encode(
        primitive.primitive,
        primitive.transform,
        primitive.paint_opacity,
    );
    h.write_f32(encode.opacity);
    feed_affine(&mut h, encode.transform);
    h.write_u32(encode.motion_ids.0);
    h.write_u32(encode.motion_ids.1);
    h.write_u32(encode.bounds_motion_id);
    h.write_f32(encode.transform_origin[0]);
    h.write_f32(encode.transform_origin[1]);
    if let Some(cb) = encode.clip_bounds {
        h.write_u32(1);
        h.write_f32(cb.x);
        h.write_f32(cb.y);
        h.write_f32(cb.width);
        h.write_f32(cb.height);
        for r in cb.radii {
            h.write_f32(r);
        }
    } else {
        h.write_u32(0);
    }

    let opacity_groups = scene.primitive_opacity_groups(primitive.primitive);
    feed_clips(&mut h, &primitive.clips);
    feed_opacity_groups(&mut h, &opacity_groups);

    let mut has_text = false;
    let mut has_inline_gpu = false;
    let mut is_volatile = primitive.revision == UNTRACKED_REVISION;
    let mut complex_surface = None;

    match &primitive.primitive.kind {
        ScenePrimitiveKind::Quad {
            background,
            border_color,
            border_width,
            corner_radius,
            shadow,
            surface,
        } => {
            h.write_u32(10);
            feed_opt_paint_color(&mut h, *background);
            feed_opt_paint_color(&mut h, *border_color);
            h.write_f32(*border_width);
            for r in *corner_radius {
                h.write_f32(r);
            }
            feed_elevation(&mut h, shadow.as_ref());
            h.write_u32(u32::from(surface.subpixel_position));
            if !surface.is_plain_solid_surface() {
                h.write_u32(1);
                h.write_f32(surface.outline_width);
                feed_opt_paint_color(&mut h, surface.outline_color);
                for w in surface.border_widths {
                    h.write_f32(w);
                }
                for c in surface.border_colors {
                    feed_opt_paint_color(&mut h, c);
                }
                for s in surface.border_styles {
                    h.write_u32(u32::from(s));
                }
                h.write_u32(u32::from(surface.shadow_solid));
                h.write_u32(surface.mix_blend.gpu_index());
                if primitive.revision == 0 {
                    complex_surface = Some(surface.clone());
                }
            } else {
                h.write_u32(0);
            }
        }
        ScenePrimitiveKind::QuadBatch {
            bounds,
            background,
            border_color,
            border_width,
            corner_radius,
            shadow,
            surface,
        } => {
            h.write_u32(11);
            h.write_u64(bounds.len() as u64);
            for r in bounds {
                feed_rect(&mut h, *r);
            }
            feed_opt_paint_color(&mut h, *background);
            feed_opt_paint_color(&mut h, *border_color);
            h.write_f32(*border_width);
            for r in *corner_radius {
                h.write_f32(r);
            }
            feed_elevation(&mut h, shadow.as_ref());
            h.write_u32(u32::from(surface.subpixel_position));
            if !surface.is_plain_solid_surface() && primitive.revision == 0 {
                complex_surface = Some(surface.clone());
            }
        }
        ScenePrimitiveKind::QuadColorBatch {
            bounds,
            colors,
            border_color,
            border_width,
            corner_radius,
        } => {
            h.write_u32(12);
            h.write_u64(bounds.len() as u64);
            for r in bounds {
                feed_rect(&mut h, *r);
            }
            h.write_u64(colors.len() as u64);
            for c in colors {
                for v in *c {
                    h.write_f32(v);
                }
            }
            feed_opt_paint_color(&mut h, *border_color);
            h.write_f32(*border_width);
            for r in *corner_radius {
                h.write_f32(r);
            }
        }
        ScenePrimitiveKind::Text {
            content,
            color,
            vertical_alignment,
            spans,
            layout,
            fallback,
            rich,
            presentation,
        } => {
            has_text = true;
            h.write_u32(13);
            h.write_bytes(content.as_str().as_bytes());
            feed_opt_paint_color(&mut h, *color);
            h.write_u32(*vertical_alignment as u32);
            h.write_u64(spans.len() as u64);
            for span in spans {
                h.write_u64(span.start as u64);
                h.write_u64(span.end as u64);
                feed_paint_color(&mut h, span.color);
            }
            h.write_u32(u32::from(layout.is_some()));
            if let Some(l) = layout {
                h.write_u32(l.id.index());
                h.write_u32(l.id.generation());
                h.write_u64(Arc::as_ptr(&l.layout) as usize as u64);
            }
            if let Some(fb) = fallback {
                h.write_u32(1);
                h.write_f32(fb.size);
                h.write_u32(u32::from(fb.wrap));
                h.write_u32(u32::from(fb.ellipsis));
            } else {
                h.write_u32(0);
            }
            h.write_u64(rich.as_ref().map_or(0, |r| Arc::as_ptr(r) as usize as u64));
            h.write_u64(
                presentation
                    .as_ref()
                    .map_or(0, |p| Arc::as_ptr(p) as usize as u64),
            );
        }
        ScenePrimitiveKind::Icon { icon, color } => {
            h.write_u32(14);
            h.write_u64(icon.as_ptr() as usize as u64);
            feed_opt_paint_color(&mut h, *color);
        }
        ScenePrimitiveKind::IconBatch {
            bounds,
            icon,
            color,
        } => {
            h.write_u32(15);
            h.write_u64(bounds.len() as u64);
            for r in bounds {
                feed_rect(&mut h, *r);
            }
            h.write_u64(icon.as_ptr() as usize as u64);
            feed_opt_paint_color(&mut h, *color);
        }
        ScenePrimitiveKind::Spinner { phase, color } => {
            h.write_u32(16);
            h.write_u32(u32::from(*phase));
            feed_opt_paint_color(&mut h, *color);
        }
        ScenePrimitiveKind::Stroke {
            points,
            width,
            color,
            widths,
            cap,
            pattern,
        } => {
            h.write_u32(17);
            h.write_u64(points.len() as u64);
            for p in points {
                h.write_f32(p[0]);
                h.write_f32(p[1]);
            }
            h.write_f32(*width);
            feed_paint_color(&mut h, *color);
            h.write_u64(widths.len() as u64);
            for w in widths {
                h.write_f32(*w);
            }
            h.write_u32(*cap as u32);
            h.write_u32(u32::from(pattern.is_some()));
            if let Some(pat) = pattern {
                h.write_f32(pat.dash_offset);
                h.write_f32(pat.path_length);
                h.write_u64(pat.dash.len() as u64);
                h.write_u64(pat.colors.len() as u64);
                for d in &pat.dash {
                    h.write_f32(*d);
                }
                for c in &pat.colors {
                    for v in *c {
                        h.write_f32(v);
                    }
                }
            }
        }
        ScenePrimitiveKind::HostTexture {
            texture,
            mask,
            corner_radius,
        } => {
            h.write_u32(18);
            h.write_bytes(texture.slot.as_bytes());
            h.write_u64(texture.revision);
            h.write_u32(texture.fit as u32);
            h.write_u32(texture.sampling as u32);
            h.write_u32(u32::from(texture.checkerboard));
            h.write_f32(texture.zoom);
            h.write_u32(u32::from(mask.is_some()));
            for r in *corner_radius {
                h.write_f32(r);
            }
        }
        ScenePrimitiveKind::InlineGpu { node } => {
            has_inline_gpu = true;
            is_volatile = true;
            h.write_u32(19);
            h.write_u64(Arc::as_ptr(&node.payload) as *const () as usize as u64);
        }
        ScenePrimitiveKind::Custom { node: custom, mask } => {
            h.write_u32(20);
            h.write_bytes(custom.renderer_id.as_bytes());
            h.write_bytes(custom.resource.as_bytes());
            h.write_u64(custom.revision);
            h.write_u32(custom.fit as u32);
            h.write_u32(u32::from(custom.dedicated_pass));
            h.write_u32(u32::from(custom.covers_subtree));
            if let Some(params) = custom.params.as_ref() {
                h.write_u64(params.len() as u64);
                for v in params.iter() {
                    h.write_f32(*v);
                }
            } else {
                h.write_u64(0);
            }
            h.write_u32(u32::from(mask.is_some()));
            let renderer = gpu_renderers.and_then(|r| r.get(custom.renderer_id.as_ref()));
            if let Some(renderer) = renderer {
                h.write_u64(Arc::as_ptr(&renderer) as *const () as usize as u64);
                if let Some(ver) = renderer.preparation_version(custom) {
                    h.write_u32(1);
                    h.write_u64(ver);
                } else {
                    is_volatile = true;
                    h.write_u32(0);
                }
            }
        }
        ScenePrimitiveKind::Path {
            mesh,
            origin,
            node_mask,
        } => {
            h.write_u32(21);
            h.write_u64(Arc::as_ptr(mesh) as usize as u64);
            h.write_u64(mesh.vertices.len() as u64);
            h.write_u64(mesh.indices.len() as u64);
            h.write_f32(origin[0]);
            h.write_f32(origin[1]);
            h.write_u64(
                node_mask
                    .as_ref()
                    .map_or(0, |m| Arc::as_ptr(m) as usize as u64),
            );
        }
        ScenePrimitiveKind::LayerBegin {
            opacity,
            blend,
            clip,
            mask,
        } => {
            h.write_u32(22);
            h.write_f32(*opacity);
            h.write_u32(blend.gpu_index());
            h.write_u32(u32::from(clip.is_some()));
            if let Some(r) = clip {
                feed_rect(&mut h, *r);
            }
            h.write_u32(mask.map_or(0, |m| m as u32 + 1));
        }
        ScenePrimitiveKind::LayerEnd { mask } => {
            h.write_u32(23);
            if let Some(m) = mask {
                h.write_u32(1);
                h.write_u64(Arc::as_ptr(&m.mesh) as usize as u64);
                h.write_f32(m.origin[0]);
                h.write_f32(m.origin[1]);
                h.write_u32(m.mode as u32);
                h.write_u64(
                    m.node_mask
                        .as_ref()
                        .map_or(0, |nm| Arc::as_ptr(nm) as usize as u64),
                );
            } else {
                h.write_u32(0);
            }
        }
    }

    let fp = OpFingerprint {
        hash: h.finish(),
        node: primitive.node,
        revision: primitive.revision,
        clips: Arc::clone(&primitive.clips),
        opacity_groups,
        complex_surface,
    };
    (fp, has_text, has_inline_gpu, is_volatile)
}

fn partition_operations(
    scene: &UiScene,
    operations: &[RenderOperation],
    gpu_renderers: Option<&SceneGpuRendererRegistry>,
) -> Vec<PlannedBucket> {
    let mut planned = Vec::new();
    let mut cur_start = 0usize;
    let mut cur_node: Option<StableNodeId> = None;
    let mut cur_fps: Vec<OpFingerprint> = Vec::new();
    let mut cur_has_text = false;
    let mut cur_has_inline_gpu = false;
    let mut cur_volatile = false;

    for (idx, op) in operations.iter().enumerate() {
        let id = match op {
            RenderOperation::Draw(id) | RenderOperation::InvokeCustom(id) => *id,
        };
        let Some(primitive) = scene.draw_primitive(id) else {
            continue;
        };
        let (fp, op_text, op_inline, op_volatile) =
            fingerprint_operation(op.clone(), &primitive, scene, gpu_renderers);
        if cur_fps.is_empty() {
            cur_start = idx;
            cur_node = Some(primitive.node);
            cur_fps.push(fp);
            cur_has_text = op_text;
            cur_has_inline_gpu = op_inline;
            cur_volatile = op_volatile;
            continue;
        }
        let same_node = Some(primitive.node) == cur_node;
        let boundary =
            !same_node && (cur_fps.len() >= BUCKET_MAX_OPS || cur_volatile || op_volatile);
        if boundary {
            planned.push(seal_planned_bucket(
                cur_start..idx,
                std::mem::take(&mut cur_fps),
                cur_has_text,
                cur_has_inline_gpu,
                cur_volatile,
            ));
            cur_start = idx;
            cur_node = Some(primitive.node);
            cur_fps.push(fp);
            cur_has_text = op_text;
            cur_has_inline_gpu = op_inline;
            cur_volatile = op_volatile;
        } else {
            cur_node = Some(primitive.node);
            cur_fps.push(fp);
            cur_has_text |= op_text;
            cur_has_inline_gpu |= op_inline;
            cur_volatile |= op_volatile;
        }
    }
    if !cur_fps.is_empty() {
        planned.push(seal_planned_bucket(
            cur_start..operations.len(),
            cur_fps,
            cur_has_text,
            cur_has_inline_gpu,
            cur_volatile,
        ));
    }
    planned
}

fn seal_planned_bucket(
    ops_range: Range<usize>,
    fps: Vec<OpFingerprint>,
    has_text: bool,
    has_inline_gpu: bool,
    is_volatile: bool,
) -> PlannedBucket {
    let anchor_node = fps[0].node;
    let mut bucket_hash = 0xcbf2_9ce4_8422_2325_u64;
    for fp in &fps {
        bucket_hash ^= (fp.hash as u64) ^ ((fp.hash >> 64) as u64);
        bucket_hash = bucket_hash.wrapping_mul(0x0100_0000_01b3);
    }
    PlannedBucket {
        anchor_node,
        ops_range,
        fps,
        bucket_hash,
        has_text,
        has_inline_gpu,
        is_volatile,
    }
}

fn compute_text_topology_sig(buckets: &[CachedBucket]) -> u64 {
    let mut sig = 0x517c_c1b7_2722_0a95_u64;
    for b in buckets {
        let (text_count, has_breaker) = b.text_topology_bits();
        if text_count > 0 || has_breaker {
            sig ^= (text_count as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ u64::from(has_breaker);
            sig = sig.rotate_left(7).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        }
    }
    sig
}

fn convert_op_scratch_to_recorded_cmds(
    op_scratch: &mut EncodeScratch,
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    host_slot: Option<Arc<str>>,
    pop_backdrop: bool,
) -> Vec<RecordedCmd> {
    let mut out = Vec::with_capacity(op_scratch.commands.len());
    let mut painted_cursor = 0usize;
    let cover_quad = op_scratch.opaque_cover_quad;
    for cmd in op_scratch.commands.drain(..) {
        match cmd {
            DrawCommand::PushGroup { slot, .. } => {
                let group_slot = op_scratch.group_slots[slot as usize];
                out.push(RecordedCmd::PushGroup(group_slot));
            }
            DrawCommand::PopGroup => {
                out.push(RecordedCmd::PopGroup);
            }
            DrawCommand::Quads { range, scissor } => {
                let painted = op_scratch.batching.painted[painted_cursor];
                painted_cursor += 1;
                let opaque_cover = cover_quad
                    .filter(|c| range.len() == 1 && c.quad_index == range.start)
                    .map(|c| (c.covered_rect, c.linear_color));
                out.push(RecordedCmd::Quads {
                    range,
                    scissor,
                    painted,
                    opaque_cover,
                });
            }
            DrawCommand::Icon {
                first,
                count,
                scissor,
            } => {
                let painted = op_scratch.batching.painted[painted_cursor];
                painted_cursor += 1;
                out.push(RecordedCmd::Icon {
                    first,
                    count,
                    scissor,
                    painted,
                });
            }
            DrawCommand::Mesh { range, scissor } => {
                let painted = op_scratch.batching.painted[painted_cursor];
                painted_cursor += 1;
                out.push(RecordedCmd::Mesh {
                    range,
                    scissor,
                    painted,
                });
            }
            DrawCommand::Path { range, scissor } => {
                let painted = op_scratch.batching.painted[painted_cursor];
                painted_cursor += 1;
                out.push(RecordedCmd::Path {
                    range,
                    scissor,
                    painted,
                });
            }
            DrawCommand::PathMask {
                range,
                scissor,
                mode,
            } => {
                out.push(RecordedCmd::PathMask {
                    range,
                    scissor,
                    mode,
                });
            }
            DrawCommand::Text { prepared, scissor } => {
                let painted = op_scratch.batching.painted[painted_cursor];
                painted_cursor += 1;
                let cached = core.text.take_cached_run(&mut target_res.text);
                let opaque_backdrop = op_scratch.painter_layers.is_empty();
                out.push(RecordedCmd::Text {
                    prepared,
                    cached,
                    scissor,
                    painted,
                    opaque_backdrop,
                });
            }
            DrawCommand::Backdrop { index } => {
                if let Some(backdrop) = target_res.backdrop.as_ref()
                    && let Some(&req) = backdrop.pending_request(index)
                {
                    out.push(RecordedCmd::Backdrop(req));
                }
            }
            DrawCommand::HostTexture(prepared) => {
                let slot = host_slot.clone().unwrap_or_else(|| Arc::from(""));
                out.push(RecordedCmd::HostTexture { slot, prepared });
            }
            DrawCommand::InlineGpu {
                type_id,
                slot,
                draw,
                scissor,
            } => {
                out.push(RecordedCmd::InlineGpu {
                    type_id,
                    slot,
                    draw,
                    scissor,
                });
            }
            DrawCommand::Custom {
                node,
                renderer,
                bounds,
                clip,
            } => {
                out.push(RecordedCmd::Custom {
                    node,
                    renderer,
                    bounds,
                    clip,
                });
            }
        }
    }
    if pop_backdrop && let Some(backdrop) = target_res.backdrop.as_mut() {
        BackdropPipeline::begin_frame(backdrop);
    }
    out
}

fn stitch_buckets(
    buckets: &mut [CachedBucket],
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    scene: &UiScene,
    frame: &FrameParams,
    host_textures: Option<&HostTextureRegistry>,
    rebuild_text: bool,
    gpu_work: &GpuWorkSink,
) -> bool {
    let origin = frame.origin;
    let scale = frame.scale;
    let scratch = &mut core.encode_scratch;
    scratch.begin_build();
    target_res.painted_demand.begin();
    if let Some(backdrop) = target_res.backdrop.as_mut() {
        BackdropPipeline::begin_frame(backdrop);
    }
    let mut group_depth = 0usize;
    let mut group_slots = 0u32;
    let mut unfolded_split = false;

    for bucket in buckets.iter_mut() {
        for op in bucket.ops.iter_mut() {
            if op.prefix_pops > 0 {
                scratch.batching.close_all();
                for _ in 0..op.prefix_pops {
                    group_depth = group_depth.saturating_sub(1);
                    scratch.commands.push(DrawCommand::PopGroup);
                }
            }
            if sync_opacity_groups(
                &mut scratch.commands,
                &mut scratch.group_stack,
                &mut group_depth,
                &mut group_slots,
                &mut scratch.max_group_depth,
                &mut scratch.group_slots,
                &op.opacity_groups,
                scene,
                origin,
                scale,
            ) {
                scratch.batching.close_all();
            }
            for cmd in op.cmds.iter() {
                match cmd {
                    RecordedCmd::PushGroup(group_slot) => {
                        scratch.batching.close_all();
                        let layer = group_depth;
                        let slot = group_slots;
                        group_slots = group_slots.saturating_add(1);
                        group_depth = group_depth.saturating_add(1);
                        scratch.max_group_depth = scratch.max_group_depth.max(group_depth);
                        scratch.group_slots.push(*group_slot);
                        scratch
                            .commands
                            .push(DrawCommand::PushGroup { layer, slot });
                    }
                    RecordedCmd::PopGroup => {
                        scratch.batching.close_all();
                        group_depth = group_depth.saturating_sub(1);
                        scratch.commands.push(DrawCommand::PopGroup);
                    }
                    RecordedCmd::Quads {
                        range,
                        scissor,
                        painted,
                        opaque_cover,
                    } => {
                        let was_empty = scratch.commands.is_empty() && group_depth == 0;
                        push_quad_range(
                            &mut scratch.commands,
                            &mut scratch.batching,
                            range.clone(),
                            *scissor,
                            *painted,
                        );
                        if was_empty
                            && let Some((covered_rect, linear_color)) = *opaque_cover
                            && scratch.commands.len() == 1
                        {
                            scratch.opaque_cover_quad = Some(OpaqueCoverQuad {
                                covered_rect,
                                linear_color,
                                quad_index: range.start,
                            });
                        }
                    }
                    RecordedCmd::Icon {
                        first,
                        count,
                        scissor,
                        painted,
                    } => {
                        push_icon_run(
                            &mut scratch.commands,
                            &mut scratch.batching,
                            &target_res.icons,
                            *first,
                            *count,
                            *scissor,
                            *painted,
                        );
                    }
                    RecordedCmd::Mesh {
                        range,
                        scissor,
                        painted,
                    } => {
                        push_mesh_draw(
                            &mut scratch.commands,
                            &mut scratch.batching,
                            *range,
                            *scissor,
                            *painted,
                        );
                    }
                    RecordedCmd::Path {
                        range,
                        scissor,
                        painted,
                    } => {
                        push_path_draw(
                            &mut scratch.commands,
                            &mut scratch.batching,
                            range.clone(),
                            *scissor,
                            *painted,
                        );
                    }
                    RecordedCmd::PathMask {
                        range,
                        scissor,
                        mode,
                    } => {
                        scratch.commands.push(DrawCommand::PathMask {
                            range: range.clone(),
                            scissor: *scissor,
                            mode: *mode,
                        });
                    }
                    RecordedCmd::Text {
                        prepared,
                        scissor,
                        painted,
                        ..
                    } => {
                        if rebuild_text {
                            push_text_run(
                                &mut scratch.commands,
                                &mut scratch.batching,
                                &mut target_res.text,
                                *prepared,
                                *scissor,
                                *painted,
                            );
                        } else {
                            if push_cached_text_head(
                                &mut scratch.commands,
                                &mut scratch.batching,
                                &target_res.text,
                                *prepared,
                                *scissor,
                                *painted,
                            ) {
                                unfolded_split = true;
                            }
                        }
                    }
                    RecordedCmd::Backdrop(req) => {
                        if let Some(backdrop) = target_res.backdrop.as_mut() {
                            let index = BackdropPipeline::push_prepared(backdrop, *req);
                            scratch.batching.close_all();
                            scratch.commands.push(DrawCommand::Backdrop { index });
                        }
                    }
                    RecordedCmd::HostTexture { slot, prepared } => {
                        core.host_textures.refresh_binding(
                            &mut target_res.host_textures,
                            prepared,
                            &core.url_cache,
                            &core.device,
                            host_textures,
                        );
                        target_res.painted_demand.note(slot, prepared.painted);
                        scratch.batching.close_all();
                        scratch
                            .commands
                            .push(DrawCommand::HostTexture(prepared.clone()));
                    }
                    RecordedCmd::InlineGpu {
                        type_id,
                        slot,
                        draw,
                        scissor,
                    } => {
                        scratch.batching.close_all();
                        scratch.commands.push(DrawCommand::InlineGpu {
                            type_id: *type_id,
                            slot: *slot,
                            draw: *draw,
                            scissor: *scissor,
                        });
                    }
                    RecordedCmd::Custom {
                        node,
                        renderer,
                        bounds,
                        clip,
                    } => {
                        scratch.batching.close_all();
                        scratch.commands.push(DrawCommand::Custom {
                            node: node.clone(),
                            renderer: Arc::clone(renderer),
                            bounds: *bounds,
                            clip: *clip,
                        });
                    }
                }
            }
        }
        if bucket.trailing_pops > 0 {
            scratch.batching.close_all();
            for _ in 0..bucket.trailing_pops {
                group_depth = group_depth.saturating_sub(1);
                scratch.commands.push(DrawCommand::PopGroup);
            }
        }
    }
    if sync_opacity_groups(
        &mut scratch.commands,
        &mut scratch.group_stack,
        &mut group_depth,
        &mut group_slots,
        &mut scratch.max_group_depth,
        &mut scratch.group_slots,
        &[],
        scene,
        origin,
        scale,
    ) {
        scratch.batching.close_all();
    }
    let _ = gpu_work;
    unfolded_split
}

#[allow(clippy::too_many_arguments)]
fn build_bucket_ops(
    planned: &PlannedBucket,
    bucket_index: usize,
    operations: &[RenderOperation],
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    scene: &UiScene,
    frame: &FrameParams,
    host_textures: Option<&HostTextureRegistry>,
    gpu_renderers: Option<&SceneGpuRendererRegistry>,
    gpu_work: &GpuWorkSink,
    op_scratch: &mut EncodeScratch,
    staged: bool,
    prev_spans: Option<(QuadBucketSpan, IconBucketSpan, MeshBucketSpan)>,
    allow_opaque_cover_root: bool,
    skip_text: bool,
) -> Result<CachedBucket, ScenePaintError> {
    core.url_cache.begin_bucket_capture();
    target_res.natural_sizes.begin_bucket_capture();
    op_scratch.painter_layers.clear();
    let mut skipped_layer: Option<(StableNodeId, usize)> = None;
    let mut recorded_ops = Vec::with_capacity(planned.ops_range.len());

    let (q_start, iv_start, is_start, m_start, p_start) = if staged {
        target_res.quads.begin_stage();
        IconPipeline::begin_stage(&mut target_res.icons, frame.dest_physical);
        target_res.meshes.begin_stage();
        if let Some(backdrop) = target_res.backdrop.as_mut() {
            BackdropPipeline::begin_frame(backdrop);
        }
        (0, 0, 0, 0, 0)
    } else {
        target_res.meshes.mark_bucket_boundary();
        (
            target_res.quads.pending_len(),
            IconPipeline::vertex_len(&target_res.icons),
            IconPipeline::slot_len(&target_res.icons),
            target_res.meshes.pending_len(),
            target_res.meshes.path_instance_len(),
        )
    };

    let mut emitted_any_cmd = false;
    for (local_i, op) in operations[planned.ops_range.clone()].iter().enumerate() {
        let mut loop_state = EmitLoopState {
            group_depth: 0,
            group_slots: 0,
            skipped_layer,
            allow_opaque_cover: allow_opaque_cover_root && !emitted_any_cmd && bucket_index == 0,
            extra_layer_depth: 0,
            skip_text,
        };
        let meta = emit_single_operation(
            op.clone(),
            core,
            target_res,
            scene,
            frame,
            host_textures,
            gpu_renderers,
            gpu_work,
            op_scratch,
            &mut loop_state,
        )?;
        skipped_layer = loop_state.skipped_layer;
        let Some(meta) = meta else {
            continue;
        };
        let painter_opaque_backdrop = op_scratch.painter_layers.is_empty();
        let mut cmds = convert_op_scratch_to_recorded_cmds(
            op_scratch,
            core,
            target_res,
            meta.host_slot,
            staged,
        );
        // Set exact `opaque_backdrop` on recorded text runs (including enclosing opacity groups).
        let base_opacity_depth = meta
            .opacity_groups
            .iter()
            .filter(|g| !g.is_identity())
            .count();
        for cmd in &mut cmds {
            if let RecordedCmd::Text {
                opaque_backdrop, ..
            } = cmd
            {
                *opaque_backdrop &= base_opacity_depth == 0;
            }
        }
        if meta.prefix_pops > 0 || !cmds.is_empty() || meta.skipped_text {
            emitted_any_cmd = true;
        }
        let fp = planned
            .fps
            .get(local_i)
            .cloned()
            .unwrap_or_else(|| planned.fps[0].clone());
        recorded_ops.push(RecordedOp {
            op: op.clone(),
            fp,
            prefix_pops: meta.prefix_pops,
            opacity_groups: meta.opacity_groups,
            painter_opaque_backdrop,
            pending_text_emit: meta.skipped_text,
            cmds,
        });
    }
    let trailing_pops = op_scratch.painter_layers.len();
    op_scratch.painter_layers.clear();
    let url_uses = core.url_cache.end_bucket_capture();
    let natural_quads = target_res.natural_sizes.end_bucket_capture();

    let (quad_span, icon_span, mesh_span) = if staged {
        let (prev_q, prev_i, prev_m) = prev_spans.unwrap_or_default();
        let quad_span = target_res.quads.commit_stage(prev_q);
        let icon_span = IconPipeline::commit_stage(&mut target_res.icons, prev_i);
        let mesh_span = target_res.meshes.commit_stage(prev_m);
        for op in &mut recorded_ops {
            for cmd in &mut op.cmds {
                match cmd {
                    RecordedCmd::Quads { range, .. } => {
                        range.start += quad_span.instances.start;
                        range.end += quad_span.instances.start;
                    }
                    RecordedCmd::Backdrop(req) => {
                        req.paint_index = remap_stage_paint(req.paint_index, quad_span);
                    }
                    RecordedCmd::Icon { first, .. } => {
                        *first += icon_span.slots.start as usize;
                    }
                    RecordedCmd::Mesh { range, .. } => {
                        range.first_instance += mesh_span.instances.start;
                    }
                    RecordedCmd::Path { range, .. } | RecordedCmd::PathMask { range, .. } => {
                        range.instance += mesh_span.path_instances.start;
                    }
                    _ => {}
                }
            }
        }
        (quad_span, icon_span, mesh_span)
    } else {
        let q_end = target_res.quads.pending_len();
        let iv_end = IconPipeline::vertex_len(&target_res.icons);
        let is_end = IconPipeline::slot_len(&target_res.icons);
        let m_end = target_res.meshes.pending_len();
        let p_end = target_res.meshes.path_instance_len();
        (
            QuadBucketSpan {
                instances: BufferSpan::contiguous(q_start, q_end.saturating_sub(q_start)),
                paint: BufferSpan::default(),
            },
            IconBucketSpan {
                vertices: BufferSpan::contiguous(iv_start, iv_end.saturating_sub(iv_start)),
                slots: BufferSpan::contiguous(is_start, is_end.saturating_sub(is_start)),
            },
            MeshBucketSpan {
                instances: BufferSpan::contiguous(m_start, m_end.saturating_sub(m_start)),
                clips: BufferSpan::default(),
                path_instances: BufferSpan::contiguous(p_start, p_end.saturating_sub(p_start)),
                path_gradients: BufferSpan::default(),
            },
        )
    };

    Ok(CachedBucket {
        anchor_node: planned.anchor_node,
        bucket_hash: planned.bucket_hash,
        has_text: planned.has_text,
        has_inline_gpu: planned.has_inline_gpu,
        is_volatile: planned.is_volatile,
        quad_span,
        icon_span,
        mesh_span,
        url_uses,
        natural_quads,
        ops: recorded_ops,
        trailing_pops,
    })
}

#[allow(clippy::too_many_arguments)]
fn replay_bucket_text(
    bucket: &mut CachedBucket,
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    scene: &UiScene,
    frame: &FrameParams,
    host_textures: Option<&HostTextureRegistry>,
    gpu_renderers: Option<&SceneGpuRendererRegistry>,
    gpu_work: &GpuWorkSink,
    op_scratch: &mut EncodeScratch,
) -> Result<(), ScenePaintError> {
    for rec_op in &mut bucket.ops {
        if rec_op.pending_text_emit {
            let mut loop_state = EmitLoopState {
                group_depth: 0,
                group_slots: 0,
                skipped_layer: None,
                allow_opaque_cover: false,
                extra_layer_depth: usize::from(!rec_op.painter_opaque_backdrop),
                skip_text: false,
            };
            op_scratch.painter_layers.clear();
            let meta = emit_single_operation(
                rec_op.op.clone(),
                core,
                target_res,
                scene,
                frame,
                host_textures,
                gpu_renderers,
                gpu_work,
                op_scratch,
                &mut loop_state,
            )?;
            let mut cmds = if let Some(meta) = meta {
                let mut cmds = convert_op_scratch_to_recorded_cmds(
                    op_scratch,
                    core,
                    target_res,
                    meta.host_slot,
                    true,
                );
                let base_opacity_depth = meta
                    .opacity_groups
                    .iter()
                    .filter(|g| !g.is_identity())
                    .count();
                for cmd in &mut cmds {
                    if let RecordedCmd::Text {
                        opaque_backdrop, ..
                    } = cmd
                    {
                        *opaque_backdrop &= base_opacity_depth == 0;
                    }
                }
                cmds
            } else {
                Vec::new()
            };
            rec_op.cmds.clear();
            rec_op.cmds.append(&mut cmds);
            rec_op.pending_text_emit = false;
            continue;
        }
        let mut fallback_needed = false;
        let mut fallback_opaque = true;
        for cmd in &mut rec_op.cmds {
            if let RecordedCmd::Text {
                prepared,
                cached,
                opaque_backdrop,
                ..
            } = cmd
            {
                if let Some(c) = cached.as_ref()
                    && let Some(new_prep) =
                        core.text
                            .replay_cached(&mut target_res.text, c, *opaque_backdrop)
                {
                    *prepared = new_prep;
                } else {
                    fallback_needed = true;
                    fallback_opaque = *opaque_backdrop;
                }
            }
        }
        if fallback_needed {
            let mut loop_state = EmitLoopState {
                group_depth: 0,
                group_slots: 0,
                skipped_layer: None,
                allow_opaque_cover: false,
                extra_layer_depth: usize::from(!fallback_opaque),
                skip_text: false,
            };
            op_scratch.painter_layers.clear();
            let _ = emit_single_operation(
                rec_op.op.clone(),
                core,
                target_res,
                scene,
                frame,
                host_textures,
                gpu_renderers,
                gpu_work,
                op_scratch,
                &mut loop_state,
            )?;
            let mut cursor = 0usize;
            let mut painted_idx = 0usize;
            for cmd in op_scratch.commands.drain(..) {
                let has_painted = matches!(
                    cmd,
                    DrawCommand::Quads { .. }
                        | DrawCommand::Icon { .. }
                        | DrawCommand::Mesh { .. }
                        | DrawCommand::Path { .. }
                        | DrawCommand::Text { .. }
                );
                let cmd_painted = if has_painted {
                    let p = op_scratch
                        .batching
                        .painted
                        .get(painted_idx)
                        .copied()
                        .unwrap_or(PhysicalRect {
                            x: 0,
                            y: 0,
                            width: 0,
                            height: 0,
                        });
                    painted_idx += 1;
                    p
                } else {
                    PhysicalRect {
                        x: 0,
                        y: 0,
                        width: 0,
                        height: 0,
                    }
                };
                if let DrawCommand::Text { prepared, scissor } = cmd {
                    let new_cached = core.text.take_cached_run(&mut target_res.text);
                    while cursor < rec_op.cmds.len() {
                        if let RecordedCmd::Text {
                            prepared: dst_prep,
                            cached: dst_cached,
                            scissor: dst_scissor,
                            painted: dst_painted,
                            ..
                        } = &mut rec_op.cmds[cursor]
                        {
                            *dst_prep = prepared;
                            *dst_cached = new_cached;
                            *dst_scissor = scissor;
                            *dst_painted = cmd_painted;
                            cursor += 1;
                            break;
                        }
                        cursor += 1;
                    }
                }
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn prepare_incremental_or_cold(
    cache: &mut BucketedBatchCache,
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    scene: &UiScene,
    encoder: &mut wgpu::CommandEncoder,
    frame: &FrameParams,
    resolved: &ResolvedCustomNodes,
    host_textures: Option<&HostTextureRegistry>,
    gpu_renderers: Option<&SceneGpuRendererRegistry>,
    gpu_work: &GpuWorkSink,
) -> Result<PreparedFrameBatch, ScenePaintError> {
    let scale = frame.scale;
    let viewport = frame.viewport;
    let edge_padding = 1.0 / scale;
    let operations = scene
        .visible_operations(nana_ui_scene::SceneRect {
            x: viewport.scene_origin[0] - edge_padding,
            y: viewport.scene_origin[1] - edge_padding,
            width: viewport.logical_size[0] + edge_padding * 2.0,
            height: viewport.logical_size[1] + edge_padding * 2.0,
        })
        .map_err(|error| ScenePaintError::InvalidFramePlan(error.to_string()))?;

    let root_key = RootKey::of(core, target_res, frame, resolved);
    let can_incremental = cache.root.as_ref().is_some_and(|prev| *prev == root_key)
        && !core.text.font_generation_changed()
        && !target_res.quads.needs_compact()
        && !IconPipeline::needs_compact(&target_res.icons)
        && !target_res.meshes.needs_compact();

    let batch_started = std::time::Instant::now();
    if can_incremental {
        let planned = partition_operations(scene, &operations, gpu_renderers);
        if let Some(batch) = try_incremental(
            cache,
            core,
            target_res,
            scene,
            encoder,
            frame,
            &operations,
            &planned,
            host_textures,
            gpu_renderers,
            gpu_work,
            batch_started,
        )? {
            return Ok(batch);
        }
    }

    build_cold(
        cache,
        core,
        target_res,
        scene,
        encoder,
        frame,
        root_key,
        &operations,
        gpu_renderers,
        host_textures,
        gpu_work,
        batch_started,
    )
}

#[allow(clippy::too_many_arguments)]
fn try_incremental(
    cache: &mut BucketedBatchCache,
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    scene: &UiScene,
    encoder: &mut wgpu::CommandEncoder,
    frame: &FrameParams,
    operations: &[RenderOperation],
    planned: &[PlannedBucket],
    host_textures: Option<&HostTextureRegistry>,
    gpu_renderers: Option<&SceneGpuRendererRegistry>,
    gpu_work: &GpuWorkSink,
    batch_started: std::time::Instant,
) -> Result<Option<PreparedFrameBatch>, ScenePaintError> {
    let scale = frame.scale;
    let dest_physical = frame.dest_physical;
    let corner_exponent = frame.corner_exponent;
    let mut prev_buckets = std::mem::take(&mut cache.buckets);

    // Build O(1) linked index by `anchor_node` over `prev_buckets` to match surviving
    // static buckets across insertions/removals without shifting buffers.
    let mut head_by_node: HashMap<StableNodeId, usize> = HashMap::with_capacity(prev_buckets.len());
    let mut next_by_node = vec![usize::MAX; prev_buckets.len()];
    for (idx, prev) in prev_buckets.iter().enumerate().rev() {
        next_by_node[idx] = head_by_node
            .insert(prev.anchor_node, idx)
            .unwrap_or(usize::MAX);
    }

    let mut matched: Vec<Option<usize>> = vec![None; planned.len()];
    let mut claimed = vec![false; prev_buckets.len()];
    for (pi, plan) in planned.iter().enumerate() {
        let mut cur = head_by_node
            .get(&plan.anchor_node)
            .copied()
            .unwrap_or(usize::MAX);
        while cur != usize::MAX {
            if !claimed[cur] && plan.matches(&prev_buckets[cur]) {
                matched[pi] = Some(cur);
                claimed[cur] = true;
                break;
            }
            cur = next_by_node[cur];
        }
    }

    // Second pass: pair dirty buckets sharing `anchor_node` with an unclaimed old bucket
    // so `SpanArena::commit` overwrites their slots in-place without moving neighbors.
    let mut paired_prev: Vec<Option<usize>> = vec![None; planned.len()];
    for (pi, plan) in planned.iter().enumerate() {
        if matched[pi].is_some() {
            continue;
        }
        let mut cur = head_by_node
            .get(&plan.anchor_node)
            .copied()
            .unwrap_or(usize::MAX);
        while cur != usize::MAX {
            if !claimed[cur] {
                paired_prev[pi] = Some(cur);
                claimed[cur] = true;
                break;
            }
            cur = next_by_node[cur];
        }
    }

    // Determine whether Text pipeline needs rebuilding on this incremental frame.
    let any_text_dirty = planned
        .iter()
        .enumerate()
        .any(|(pi, plan)| matched[pi].is_none() && plan.has_text);
    let any_text_removed = prev_buckets
        .iter()
        .enumerate()
        .any(|(oi, prev)| !claimed[oi] && prev.has_text);
    let any_inline_gpu = planned.iter().any(|p| p.has_inline_gpu);
    let text_atlas_moved = core.text.placement_epoch() != cache.text_atlas_epoch;
    let rebuild_text = any_text_dirty
        || any_text_removed
        || text_atlas_moved
        || TextPipeline::order_settle_due(&target_res.text);

    // Release truly deleted old buckets before staging new ones to maximize free-list reuse.
    for (oi, prev) in prev_buckets.iter().enumerate() {
        if !claimed[oi] {
            target_res.quads.release_bucket(prev.quad_span);
            IconPipeline::release_bucket(&mut target_res.icons, prev.icon_span);
            target_res.meshes.release_bucket(prev.mesh_span);
        }
    }

    core.url_cache.begin_frame();
    target_res.natural_sizes.begin_pass();
    target_res.quads.set_corner_exponent(corner_exponent);
    target_res.meshes.set_corner_exponent(corner_exponent);
    target_res.meshes.begin_incremental_frame();
    core.host_textures.set_corner_exponent(corner_exponent);
    if any_inline_gpu {
        core.inline_gpu.begin_frame(&mut target_res.inline_gpu);
    }

    let mut op_scratch = std::mem::take(&mut cache.op_scratch);
    let mut new_buckets = Vec::with_capacity(planned.len());
    let mut prev_slots: Vec<Option<CachedBucket>> = prev_buckets.drain(..).map(Some).collect();

    for (pi, plan) in planned.iter().enumerate() {
        if let Some(oi) = matched[pi] {
            let bucket = prev_slots[oi].take().expect("matched bucket");
            core.url_cache.replay_bucket_uses(&bucket.url_uses);
            target_res
                .natural_sizes
                .replay_bucket(&core.url_cache, &bucket.natural_quads);
            new_buckets.push(bucket);
        } else {
            let prev_spans = paired_prev[pi].and_then(|oi| {
                prev_slots[oi]
                    .as_ref()
                    .map(|b| (b.quad_span, b.icon_span, b.mesh_span))
            });
            let bucket = build_bucket_ops(
                plan,
                pi,
                operations,
                core,
                target_res,
                scene,
                frame,
                host_textures,
                gpu_renderers,
                gpu_work,
                &mut op_scratch,
                true,
                prev_spans,
                true,
                rebuild_text,
            )?;
            new_buckets.push(bucket);
        }
    }

    // If an incremental dirty icon repacked the icon atlas, UV entries across static
    // buckets shifted; fall back to one clean cold pass rather than serving stale UVs.
    // Checking before `core.text.begin_frame` avoids double-ticking the text pipeline.
    if IconPipeline::atlas_epoch(&target_res.icons)
        != cache.root.as_ref().map_or(0, |r| r.icon_atlas_epoch)
    {
        cache.op_scratch = op_scratch;
        cache.buckets.clear();
        cache.root = None;
        return Ok(None);
    }

    let mut new_sig = compute_text_topology_sig(&new_buckets);
    let mut final_rebuild_text = rebuild_text || new_sig != cache.text_topology_sig;
    let stitched = if final_rebuild_text {
        false
    } else {
        let unfolded_split = stitch_buckets(
            &mut new_buckets,
            core,
            target_res,
            scene,
            frame,
            host_textures,
            false,
            gpu_work,
        );
        if unfolded_split {
            final_rebuild_text = true;
            false
        } else {
            true
        }
    };

    if final_rebuild_text {
        core.text.begin_frame(&mut target_res.text, dest_physical);
        target_res.text.set_corner_exponent(corner_exponent);
        for bucket in &mut new_buckets {
            if bucket.has_text {
                replay_bucket_text(
                    bucket,
                    core,
                    target_res,
                    scene,
                    frame,
                    host_textures,
                    gpu_renderers,
                    gpu_work,
                    &mut op_scratch,
                )?;
            }
        }
        new_sig = compute_text_topology_sig(&new_buckets);
    }
    cache.op_scratch = op_scratch;

    if !stitched {
        let _ = stitch_buckets(
            &mut new_buckets,
            core,
            target_res,
            scene,
            frame,
            host_textures,
            final_rebuild_text,
            gpu_work,
        );
    }

    if final_rebuild_text {
        core.text.flush_runs(&mut target_res.text);
        cache.text_atlas_epoch = core.text.placement_epoch();
    } else {
        TextPipeline::note_reused_frame_target(&mut target_res.text);
        for bucket in &new_buckets {
            if !bucket.has_text {
                continue;
            }
            for op in &bucket.ops {
                for cmd in &op.cmds {
                    if let RecordedCmd::Text {
                        cached: Some(cached),
                        ..
                    } = cmd
                    {
                        core.text
                            .note_bucket_text_reused(&mut target_res.text, cached);
                    }
                }
            }
        }
    }
    if any_inline_gpu {
        core.inline_gpu.finish_frame(&mut target_res.inline_gpu);
    }
    target_res.painted_demand.commit(host_textures);
    core.url_cache.commit_demand(target_res.painted_demand.id());
    target_res.natural_sizes.end_pass();
    let batch_duration = batch_started.elapsed();

    let upload_started = std::time::Instant::now();
    core.quads.upload_incremental(
        &mut target_res.quads,
        &core.device,
        &core.queue,
        &core.url_cache,
        dest_physical,
        scale,
        Some(gpu_work),
    );
    core.meshes.upload_incremental(
        &mut target_res.meshes,
        &core.device,
        &core.queue,
        &core.url_cache,
        dest_physical,
        scale,
        Some(gpu_work),
    );
    core.icons.upload_incremental(
        &mut target_res.icons,
        &core.device,
        &core.queue,
        corner_exponent,
        Some(gpu_work),
    );
    if final_rebuild_text {
        core.text.upload_with(
            &mut target_res.text,
            &core.device,
            &core.queue,
            encoder,
            Some(gpu_work),
        );
        gpu_work.record_batch_rebuild();
    }
    if let Some(target) = target_res.backdrop.as_mut() {
        BackdropPipeline::upload(
            target,
            &core.device,
            &core.queue,
            dest_physical,
            corner_exponent,
            Some(gpu_work),
        );
    }
    let upload_duration = upload_started.elapsed();

    let scratch = &mut core.encode_scratch;
    group_extents_into(
        &scratch.commands,
        &scratch.batching.painted,
        &scratch.group_slots,
        &mut scratch.group_extents,
        &mut scratch.group_extent_stack,
    );
    scratch
        .traits
        .derive(&scratch.commands, &scratch.group_slots);

    cache.text_topology_sig = new_sig;
    cache.buckets = new_buckets;

    Ok(Some(PreparedFrameBatch {
        reused: false,
        batch_duration,
        upload_duration,
    }))
}

#[allow(clippy::too_many_arguments)]
fn build_cold(
    cache: &mut BucketedBatchCache,
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    scene: &UiScene,
    encoder: &mut wgpu::CommandEncoder,
    frame: &FrameParams,
    mut root_key: RootKey,
    operations: &[RenderOperation],
    gpu_renderers: Option<&SceneGpuRendererRegistry>,
    host_textures: Option<&HostTextureRegistry>,
    gpu_work: &GpuWorkSink,
    batch_started: std::time::Instant,
) -> Result<PreparedFrameBatch, ScenePaintError> {
    let scale = frame.scale;
    let dest_physical = frame.dest_physical;
    let corner_exponent = frame.corner_exponent;

    core.url_cache.begin_frame();
    target_res.natural_sizes.begin_pass();
    target_res.quads.begin_frame(scale);
    target_res.painted_demand.begin();
    target_res.meshes.begin_frame();
    IconPipeline::begin_frame(&mut target_res.icons, dest_physical);
    core.text.begin_frame(&mut target_res.text, dest_physical);
    if let Some(target) = target_res.backdrop.as_mut() {
        BackdropPipeline::begin_frame(target);
    }
    core.inline_gpu.begin_frame(&mut target_res.inline_gpu);
    target_res.quads.set_corner_exponent(corner_exponent);
    target_res.meshes.set_corner_exponent(corner_exponent);
    target_res.text.set_corner_exponent(corner_exponent);
    core.host_textures.set_corner_exponent(corner_exponent);

    let planned = partition_operations(scene, operations, gpu_renderers);
    let mut op_scratch = std::mem::take(&mut cache.op_scratch);
    let mut buckets = Vec::with_capacity(planned.len());
    for (pi, plan) in planned.iter().enumerate() {
        let bucket = build_bucket_ops(
            plan,
            pi,
            operations,
            core,
            target_res,
            scene,
            frame,
            host_textures,
            gpu_renderers,
            gpu_work,
            &mut op_scratch,
            false,
            None,
            true,
            false,
        )?;
        buckets.push(bucket);
    }
    cache.op_scratch = op_scratch;

    target_res.quads.finish_cold_build();
    IconPipeline::finish_cold_build(&mut target_res.icons);
    target_res.meshes.finish_cold_build();

    // Note: in cold build `BackdropPipeline::push` already pushed requests linearly during
    // `build_bucket_ops`, so `stitch_buckets` cleanly clears & pushes them in exact scene order.
    let _ = stitch_buckets(
        &mut buckets,
        core,
        target_res,
        scene,
        frame,
        host_textures,
        true,
        gpu_work,
    );

    core.text.flush_runs(&mut target_res.text);
    core.inline_gpu.finish_frame(&mut target_res.inline_gpu);
    target_res.painted_demand.commit(host_textures);
    core.url_cache.commit_demand(target_res.painted_demand.id());
    target_res.natural_sizes.end_pass();
    let batch_duration = batch_started.elapsed();

    let upload_started = std::time::Instant::now();
    core.quads.upload(
        &mut target_res.quads,
        &core.device,
        &core.queue,
        &core.url_cache,
        dest_physical,
        scale,
        Some(gpu_work),
    );
    core.meshes.upload(
        &mut target_res.meshes,
        &core.device,
        &core.queue,
        &core.url_cache,
        dest_physical,
        scale,
        Some(gpu_work),
    );
    core.icons.upload(
        &mut target_res.icons,
        &core.device,
        &core.queue,
        corner_exponent,
        Some(gpu_work),
    );
    core.text.upload_with(
        &mut target_res.text,
        &core.device,
        &core.queue,
        encoder,
        Some(gpu_work),
    );
    if let Some(target) = target_res.backdrop.as_mut() {
        BackdropPipeline::upload(
            target,
            &core.device,
            &core.queue,
            dest_physical,
            corner_exponent,
            Some(gpu_work),
        );
    }
    let upload_duration = upload_started.elapsed();

    let scratch = &mut core.encode_scratch;
    group_extents_into(
        &scratch.commands,
        &scratch.batching.painted,
        &scratch.group_slots,
        &mut scratch.group_extents,
        &mut scratch.group_extent_stack,
    );
    scratch
        .traits
        .derive(&scratch.commands, &scratch.group_slots);

    root_key.icon_atlas_epoch = IconPipeline::atlas_epoch(&target_res.icons);
    cache.root = Some(root_key);
    cache.text_atlas_epoch = core.text.placement_epoch();
    cache.text_topology_sig = compute_text_topology_sig(&buckets);
    cache.buckets = buckets;

    Ok(PreparedFrameBatch {
        reused: false,
        batch_duration,
        upload_duration,
    })
}
