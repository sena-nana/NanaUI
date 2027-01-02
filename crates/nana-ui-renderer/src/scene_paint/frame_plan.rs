//! Per-target frame cache and 4-stage `paint_recorded` execution pipeline:
//!
//! 1. [`prepare_or_reuse_batch`] — reuse cached CPU draw commands or walk the
//!    scene and upload updated GPU buffers.
//! 2. [`plan_frame_execution`] — choose surface routing, prefix snapshot
//!    usage, and partial-damage eligibility.
//! 3. [`encode_frame`] — unify Direct and Retained single-sampled ordered
//!    encoding, partial clear-rect handling, and blit passes.
//! 4. [`commit_frame_cache`] — trim caches, publish GPU work counters, and
//!    update [`TargetFrameCache`].
//!
//! Two surfaces can hold an earlier frame for this one to be repainted onto:
//! the dest ([`DestHeld`]) and the target itself, when its owner kept its
//! pixels and passes back the [`SurfaceCursor`] of the frame last painted
//! there. Both are asked the same question, [`damage::delta_since`], of the
//! batch that paints this frame: the one just prepared, or for a frame the
//! dest already shows, the one kept from when it was painted.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use nana_gpu::__framework;
use nana_ui_runtime::TextureSlotName;
use nana_ui_scene::{RenderOperation, ScenePrimitiveKind, UiScene};

use super::backdrop::{BackdropPipeline, BackdropPipelineTarget};
use super::batch_traits::BatchTraits;
use super::clip::{
    self, FragmentClip, LogicalRect, PaintOrigin, intersect_clips, local_rect, paint_transform,
    physical_bounds, physical_scissor, transformed_aabb_projective,
};
use super::damage;
use super::dest::{DestPassCounts, DestTarget, GroupSlot};
use super::frame_key::{FrameKey, ResourceVersion};
use super::host_texture::GpuTexturePipeline;
use super::mesh::StrokeStyle;
use super::surface_cursor::{SurfaceCursor, SurfaceKind, next_lineage};
use super::text;
use super::validate::{ResolvedCustomNodes, ScenePaintError};
use super::{
    AlphaEncoding, BLACK, BatchView, DrawCommand, EncodeOrdered, EncodeScratch, OpaqueCoverQuad,
    PainterCore, PrefixUse, PreparedBatch, ScenePaintOptions, ScenePaintViewport,
    ScenePresentationColorSpace, ScenePresentationParameters, TargetResources,
    clear_color_is_extended, clip_dests_cutting, clip_dests_into, custom_paint_bounds,
    encode_ordered, explicit_text_color, mesh_affine, pack_paint_color, painted_bounds,
    placed_points, polyline_bounds, push_icon, push_mesh_draw, push_path_draw, push_quad,
    push_text_run, quad_painted_bounds, quad_paints_nothing, rect_meets_target,
    sync_opacity_groups, wrap_drawn_with_clip_dests,
};
use crate::gpu_view::{contains_physical, intersect_physical};
use crate::gpu_work::{GpuStageTimings, GpuWorkSink};
use crate::scene_gpu::{SceneGpuNode, SceneGpuPrepareContext, SceneGpuRendererRegistry};
use crate::{HostTextureRegistry, PhysicalRect};

/// How the root pass clears or initializes its pixels on command 0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum BaseClearAction {
    /// Clear the root target (or partial-damage rect) to `color`.
    Clear { color: wgpu::Color },
    /// Fold command 0's opaque full-cover solid `Quad` into the root clear
    /// (`LoadOp::Clear` or scissored `draw_clear_rect`) and skip drawing
    /// `skip_quad_index`.
    FoldFirstQuad {
        color: wgpu::Color,
        skip_quad_index: u32,
    },
    /// Elide the initial clear because command 0 is an axis-aligned
    /// `HostTexture` covering the active region with `BlendState::REPLACE`.
    ReplaceWithFirstHostTexture,
}

/// What `dest.color` holds.
pub(super) struct DestHeld {
    pub(super) cursor: SurfaceCursor,
    /// Every pixel follows from the scene alone: the frame drew no host
    /// texture and no custom GPU node, whose pixels can change while the
    /// scene stands still. Only then can the dest be shown again as it is.
    pub(super) scene_alone: bool,
}

/// Per-target cached batch, what the dest holds, and streaming-frame streak.
pub(super) struct TargetFrameCache {
    pub(super) prepared_batch: Option<PreparedBatch>,
    /// Whether `prepared_batch` is of the last frame that was built.
    pub(super) batch_stands: bool,
    pub(super) span_cache: Option<Box<super::span_cache::BucketedBatchCache>>,
    pub(super) dest: Option<DestHeld>,
    pub(super) last_encoded_key: Option<FrameKey>,
    pub(super) changing_frame_streak: u8,
    /// Renewed whenever the target's kept pixels stop being a base for
    /// reasons no damage describes; a [`SurfaceCursor`] from before then
    /// continues into nothing, wherever it is held.
    pub(super) lineage: u64,
}

impl Default for TargetFrameCache {
    fn default() -> Self {
        Self {
            prepared_batch: None,
            batch_stands: false,
            span_cache: None,
            dest: None,
            last_encoded_key: None,
            changing_frame_streak: 0,
            lineage: next_lineage(),
        }
    }
}

impl TargetFrameCache {
    /// Drop cached rendered pixels and routing streak while keeping the
    /// prepared CPU draw batch. Pixels this target painted elsewhere, onto
    /// surfaces whose cursors a host holds, stop being a base with them.
    pub(super) fn invalidate_pixels(&mut self) {
        self.dest = None;
        self.last_encoded_key = None;
        self.changing_frame_streak = 0;
        self.lineage = next_lineage();
    }

    /// Drop both cached rendered pixels and the prepared CPU draw batch.
    pub(super) fn invalidate_all(&mut self) {
        self.invalidate_pixels();
        self.prepared_batch = None;
        self.span_cache = None;
    }
}

pub(super) struct FrameParams {
    pub(super) viewport: ScenePaintViewport,
    pub(super) options: ScenePaintOptions,
    pub(super) presentation_parameters: ScenePresentationParameters,
    pub(super) scale: f32,
    pub(super) dest_physical: [u32; 2],
    pub(super) blit_origin: [f32; 2],
    pub(super) origin: PaintOrigin,
    pub(super) viewport_clip: LogicalRect,
    pub(super) corner_exponent: f32,
    pub(super) clear_color: [f32; 4],
    pub(super) clear: wgpu::Color,
    pub(super) surface_clear: wgpu::Color,
    /// What this paint shows; see [`FrameKey`] for what each cache asks of it.
    pub(super) key: FrameKey,
    pub(super) motion_live: bool,
    pub(super) glyph_live: bool,
    pub(super) gpu_payload_live: bool,
    pub(super) gpu_motion_live: bool,
}

pub(super) struct PreparedFrameBatch {
    pub(super) reused: bool,
    pub(super) batch_duration: Duration,
    pub(super) upload_duration: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SurfaceRouting {
    Direct,
    Retained,
}

pub(super) struct FrameExecutionPlan {
    pub(super) routing: SurfaceRouting,
    pub(super) has_external_pixels: bool,
    pub(super) prefix: PrefixUse,
    /// Partial-damage scissor applied when encoding into `root_view`
    /// (`target` for `Direct`, `dest.color` for `Retained`).
    pub(super) dest_damage: Option<PhysicalRect>,
    /// Partial-damage scissor applied when blitting `dest.color` onto a
    /// preserved `target` in `Retained` mode. Always `None` when nothing is
    /// known of what the target holds.
    pub(super) blit_damage: Option<PhysicalRect>,
    /// Something was known of what the target holds: the caller said which
    /// part differs, or the frame it still showed was a base.
    pub(super) target_known: bool,
    pub(super) base_clear: Option<BaseClearAction>,
    pub(super) clear_rect_color: Option<[f32; 4]>,
    pub(super) dest_passes: DestPassCounts,
}

impl FrameExecutionPlan {
    /// The only part of the target this frame writes, when it leaves the
    /// rest as it was.
    pub(super) fn target_damage(&self) -> Option<PhysicalRect> {
        match self.routing {
            SurfaceRouting::Direct => self.dest_damage,
            SurfaceRouting::Retained => self.blit_damage,
        }
    }

    pub(super) fn outcome(&self) -> super::PaintOutcome {
        let used_partial_damage = if self.target_known {
            self.target_damage().is_some()
        } else {
            self.dest_damage.is_some()
        };
        super::PaintOutcome {
            used_partial_damage,
            used_cached_dest: false,
            used_direct_routing: self.routing == SurfaceRouting::Direct,
        }
    }
}

/// Whether the pixels `cursor` describes are a base for `frame`: see
/// [`SurfaceCursor::continues_into`]. Nothing is while the GPU moves pixels
/// between frames, or while the scene's rect is not the whole viewport.
fn continues(
    cursor: &SurfaceCursor,
    kind: SurfaceKind,
    frame: &FrameParams,
    resources: ResourceVersion,
    lineage: u64,
) -> bool {
    !frame.gpu_motion_live
        && frame.fills_target()
        && cursor.continues_into(
            kind,
            &frame.key,
            resources,
            lineage,
            frame.presentation_parameters,
        )
}

/// The part of the target that differs from this frame, as far as anyone
/// knows: what the caller says does, or else what has changed since the
/// frame the target still holds was painted, when that is small enough to
/// be worth repainting alone. `None` when the whole target has to be
/// written. `batch` is the batch this frame paints, if there is one to ask.
fn ensure_backdrop<'a>(
    backdrop: &mut Option<BackdropPipeline>,
    target: &'a mut Option<BackdropPipelineTarget>,
    gpu: &nana_gpu::GpuContext,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> Result<&'a mut BackdropPipelineTarget, ScenePaintError> {
    let pipeline = match backdrop.as_ref() {
        Some(pipeline) => pipeline,
        None => {
            #[cfg(target_vendor = "apple")]
            let _msl_scope = super::msl_precompiled::ArchiveScope::new();
            #[cfg(target_os = "windows")]
            let _dxil_scope = super::precompiled::ArchiveScope::new();
            #[cfg(not(any(target_vendor = "apple", target_os = "windows")))]
            let _naga_scope = super::naga_ir::ArchiveScope::new();
            let built = BackdropPipeline::try_new(device, format, gpu.policy())?;
            backdrop.insert(built)
        }
    };
    Ok(target.get_or_insert_with(|| pipeline.new_target(device)))
}

fn target_request(
    core: &PainterCore,
    target_res: &TargetResources,
    scene: &UiScene,
    host_textures: Option<&HostTextureRegistry>,
    frame: &FrameParams,
    held: Option<&SurfaceCursor>,
    batch: Option<BatchView<'_>>,
) -> Option<PhysicalRect> {
    if let Some(requested) = frame.options.damage {
        return Some(requested);
    }
    let held = held.filter(|held| {
        continues(
            held,
            SurfaceKind::Target,
            frame,
            core.resource_version(),
            target_res.cache.lineage,
        )
    })?;
    let delta = damage::delta_since(
        held,
        scene,
        frame.viewport,
        frame.dest_physical,
        batch?,
        target_res.backdrop.as_ref(),
        host_textures,
    )?;
    damage::fits_partial_damage_area(delta, frame.dest_physical).then_some(delta)
}

/// Fast path for stationary frames whose retained dest already shows `frame`.
///
/// Returns what the target was left holding when the dest was blitted as it
/// is, or `None` when a normal prepare/encode pass is needed.
#[allow(clippy::too_many_arguments)]
pub(super) fn try_blit_cached_dest(
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    scene: &UiScene,
    host_textures: Option<&HostTextureRegistry>,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    frame: &FrameParams,
    held: Option<&SurfaceCursor>,
    gpu_work: &GpuWorkSink,
) -> Option<super::TargetPainted> {
    if frame.gpu_motion_live
        || (super::material::has_policy()
            && (core.quads.has_materials(&target_res.quads) || core.text.has_materials()))
    {
        return None;
    }
    let shown = target_res
        .cache
        .dest
        .as_ref()
        .filter(|dest| dest.scene_alone && dest.cursor.shows(&frame.key))?
        .cursor
        .presented_under(frame.presentation_parameters);
    let dest_pipelines = core.dest_pipelines.as_ref()?;
    let usable = target_res.dest.as_ref().is_some_and(|dest| {
        dest.has_color()
            && dest.is_compatible_with(
                dest_pipelines,
                frame.dest_physical[0],
                frame.dest_physical[1],
            )
            && dest.is_layout_compatible(dest_pipelines)
    });
    if !usable {
        return None;
    }
    // The batch that painted the dest, if it was kept and would be painted
    // again as it is.
    let batch = target_res
        .cache
        .prepared_batch
        .as_ref()
        .filter(|batch| {
            batch.key.same_content(&frame.key) && batch.resource_version == core.resource_version()
        })
        .map(PreparedBatch::view);
    // The dest is whole, so the blit needs no more than the rect itself:
    // nothing is repainted that could read outside it.
    let blit_damage = target_request(core, target_res, scene, host_textures, frame, held, batch)
        .and_then(|requested| {
            if !frame.viewport.clear || !frame.fills_target() {
                return None;
            }
            let clamped =
                intersect_physical(requested, damage::full_rect(frame.viewport.physical_size));
            damage::fits_partial_damage_area(clamped, frame.viewport.physical_size)
                .then_some(clamped)
        });

    let dest = target_res.dest.as_mut()?;
    target_res.cache.last_encoded_key = Some(frame.key);
    target_res.cache.changing_frame_streak = 0;
    dest.release_prefix();
    if target_res
        .cache
        .prepared_batch
        .as_ref()
        .is_none_or(|batch| batch.max_group_depth == 0)
    {
        dest.trim_idle_groups(dest_pipelines, &core.device, 0, 0, false, Some(gpu_work));
    }
    if !target_res
        .backdrop
        .as_ref()
        .is_some_and(BackdropPipeline::needs_backdrop)
        && let (Some(pipeline), Some(target)) =
            (core.backdrop.as_ref(), target_res.backdrop.as_mut())
    {
        pipeline.finish_frame(target, &core.device, Some(gpu_work));
    }
    dest.set_presentation_parameters(&core.queue, frame.presentation_parameters, Some(gpu_work));
    let encode_started = Instant::now();
    let mut dest_passes = DestPassCounts::default();
    dest.blit(
        dest_pipelines,
        encoder,
        target,
        frame.blit_origin[0],
        frame.blit_origin[1],
        frame.viewport.physical_size,
        frame.viewport.clear.then_some(frame.surface_clear),
        blit_damage,
        frame.options.alpha,
        Some(gpu_work),
        &mut dest_passes,
    );
    core.last_gpu_work = Some(gpu_work.snapshot());
    core.last_gpu_timings = Some(GpuStageTimings {
        batch: Duration::ZERO,
        gpu_upload: Duration::ZERO,
        encode: encode_started.elapsed(),
        submit: Duration::ZERO,
    });
    core.last_dest_pass_counts = Some(dest_passes);
    Some(super::TargetPainted {
        damage: blit_damage,
        cursor: Some(shown),
    })
}

/// Stage 1: reuse `target_res.cache.prepared_batch` when still valid, or walk
/// the visible scene operations and upload GPU buffers into `core.encode_scratch`.
#[allow(clippy::too_many_arguments)]
pub(super) fn prepare_or_reuse_batch(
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
    let reused = target_res
        .cache
        .prepared_batch
        .as_ref()
        .is_some_and(|batch| {
            resolved.cacheable
            && batch.key.same_content(&frame.key)
            && batch.resources == resolved.resources
            && batch.renderers == resolved.renderers
            && batch.resource_version == core.resource_version()
            // The order is about to give back the gaps text that stopped
            // growing left (#230); only a flush does that.
            && !target_res.text.order_settle_due()
        });
    if reused {
        target_res.text.note_reused_frame();
        if let Some(batch) = target_res.cache.prepared_batch.as_ref() {
            for prepared in batch.view().host_textures() {
                core.host_textures.refresh_binding(
                    &mut target_res.host_textures,
                    prepared,
                    &core.url_cache,
                    &core.device,
                    host_textures,
                );
            }
        }
        return Ok(PreparedFrameBatch {
            reused: true,
            batch_duration: Duration::ZERO,
            upload_duration: Duration::ZERO,
        });
    }

    let mut cache = target_res.cache.span_cache.take().unwrap_or_default();
    // Until this frame's is committed.
    cache.batch_stands = std::mem::take(&mut target_res.cache.batch_stands);
    let result = super::span_cache::prepare_incremental_or_cold(
        &mut cache,
        core,
        target_res,
        scene,
        encoder,
        frame,
        resolved,
        host_textures,
        gpu_renderers,
        gpu_work,
    );
    target_res.cache.span_cache = Some(cache);
    result
}

pub(super) struct EmitLoopState {
    pub(super) group_depth: usize,
    pub(super) group_slots: u32,
    pub(super) skipped_layer: Option<(nana_ui_runtime::StableNodeId, usize)>,
    pub(super) allow_opaque_cover: bool,
    pub(super) extra_layer_depth: usize,
    pub(super) skip_text: bool,
}

pub(super) struct EmittedOpMeta {
    pub(super) prefix_pops: usize,
    pub(super) opacity_groups: Arc<[nana_ui_scene::OpacityGroup]>,
    pub(super) host_slot: Option<Arc<str>>,
    pub(super) skipped_text: bool,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_single_operation(
    operation: &nana_ui_scene::RenderOperation,
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    scene: &UiScene,
    frame: &FrameParams,
    host_textures: Option<&HostTextureRegistry>,
    gpu_renderers: Option<&SceneGpuRendererRegistry>,
    gpu_work: &GpuWorkSink,
    scratch: &mut EncodeScratch,
    state: &mut EmitLoopState,
) -> Result<Option<EmittedOpMeta>, ScenePaintError> {
    emit_operation_core::<false>(
        operation,
        core,
        target_res,
        scene,
        frame,
        host_textures,
        gpu_renderers,
        gpu_work,
        scratch,
        state,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_operations_direct(
    operations: &[nana_ui_scene::RenderOperation],
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    scene: &UiScene,
    frame: &FrameParams,
    host_textures: Option<&HostTextureRegistry>,
    gpu_renderers: Option<&SceneGpuRendererRegistry>,
    gpu_work: &GpuWorkSink,
) -> Result<(), ScenePaintError> {
    let origin = frame.origin;
    let scale = frame.scale;
    let mut scratch = std::mem::take(&mut core.encode_scratch);
    scratch.begin_build();
    let mut state = EmitLoopState {
        group_depth: 0,
        group_slots: 0,
        skipped_layer: None,
        allow_opaque_cover: true,
        extra_layer_depth: 0,
        skip_text: false,
    };
    let mut result = Ok(());
    for operation in operations {
        if let Err(err) = emit_operation_core::<true>(
            operation,
            core,
            target_res,
            scene,
            frame,
            host_textures,
            gpu_renderers,
            gpu_work,
            &mut scratch,
            &mut state,
        ) {
            result = Err(err);
            break;
        }
    }
    if result.is_ok() {
        if !scratch.painter_layers.is_empty() {
            scratch.batching.close_all();
            while scratch.painter_layers.pop().is_some() {
                state.group_depth = state.group_depth.saturating_sub(1);
                scratch.commands.push(DrawCommand::PopGroup);
            }
        }
        if sync_opacity_groups(
            &mut scratch.commands,
            &mut scratch.group_stack,
            &mut state.group_depth,
            &mut state.group_slots,
            &mut scratch.max_group_depth,
            &mut scratch.group_slots,
            &[],
            scene,
            origin,
            scale,
        ) {
            scratch.batching.close_all();
        }
    }
    core.encode_scratch = scratch;
    result
}

#[allow(clippy::too_many_arguments)]
fn emit_operation_core<const DIRECT: bool>(
    operation: &nana_ui_scene::RenderOperation,
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    scene: &UiScene,
    frame: &FrameParams,
    host_textures: Option<&HostTextureRegistry>,
    gpu_renderers: Option<&SceneGpuRendererRegistry>,
    gpu_work: &GpuWorkSink,
    scratch: &mut EncodeScratch,
    state: &mut EmitLoopState,
) -> Result<Option<EmittedOpMeta>, ScenePaintError> {
    let viewport = frame.viewport;
    let scale = frame.scale;
    let dest_physical = frame.dest_physical;
    let origin = frame.origin;
    let viewport_clip = frame.viewport_clip;
    let corner_exponent = frame.corner_exponent;
    let clear = frame.clear;
    let allow_opaque_cover = state.allow_opaque_cover;
    let whole_dest = PhysicalRect {
        x: 0,
        y: 0,
        width: dest_physical[0],
        height: dest_physical[1],
    };

    if !DIRECT {
        scratch.commands.clear();
        scratch.batching.clear();
        scratch.group_slots.clear();
        scratch.opaque_cover_quad = None;
        scratch.max_group_depth = 0;
    }

    let id = match *operation {
        RenderOperation::Draw(id) | RenderOperation::InvokeCustom(id) => id,
    };
    let Some(primitive) = scene.draw_primitive(id) else {
        return Ok(None);
    };
    if let Some((node, depth)) = &mut state.skipped_layer {
        if *node == primitive.node {
            match primitive.kind {
                ScenePrimitiveKind::LayerBegin { .. } => *depth += 1,
                ScenePrimitiveKind::LayerEnd { .. } => {
                    *depth -= 1;
                    if *depth == 0 {
                        state.skipped_layer = None;
                    }
                }
                _ => {}
            }
            return Ok(None);
        }
        state.skipped_layer = None;
    }
    let encode = scene.compositor_primitive_encode(
        primitive.primitive,
        primitive.transform,
        primitive.paint_opacity,
    );
    let opacity = encode.opacity;
    let encode_transform = encode.transform;
    target_res
        .quads
        .set_motion(encode.motion_ids, encode.transform_origin);
    target_res.quads.set_bounds_motion(encode.bounds_motion_id);
    target_res
        .meshes
        .set_motion(encode.motion_ids, encode.transform_origin);
    core.text
        .set_motion(encode.motion_ids, encode.transform_origin);

    // A layer never outlives the node that opened it.
    let mut prefix_pops = 0usize;
    if scratch
        .painter_layers
        .last()
        .is_some_and(|node| *node != primitive.node)
    {
        if DIRECT {
            scratch.batching.close_all();
            while scratch.painter_layers.pop().is_some() {
                state.group_depth = state.group_depth.saturating_sub(1);
                scratch.commands.push(DrawCommand::PopGroup);
            }
        } else {
            while scratch.painter_layers.pop().is_some() {
                prefix_pops += 1;
            }
        }
    }

    let opacity_groups = scene.primitive_opacity_groups(primitive.primitive);
    let opacity_depth = opacity_groups
        .iter()
        .filter(|group| !group.is_identity())
        .count();
    target_res.quads.set_filtering_groups(
        opacity_groups
            .iter()
            .filter(|group| {
                !group.is_identity() && (!group.filter.is_identity() || group.filter_motion_id != 0)
            })
            .count(),
    );
    let host_slot = match &primitive.kind {
        ScenePrimitiveKind::HostTexture { texture, .. } => Some(Arc::clone(&texture.slot)),
        _ => None,
    };

    if DIRECT
        && sync_opacity_groups(
            &mut scratch.commands,
            &mut scratch.group_stack,
            &mut state.group_depth,
            &mut state.group_slots,
            &mut scratch.max_group_depth,
            &mut scratch.group_slots,
            &opacity_groups,
            scene,
            origin,
            scale,
        )
    {
        scratch.batching.close_all();
    }

    let mut group_depth = if DIRECT {
        state.group_depth
    } else {
        opacity_depth + scratch.painter_layers.len() + state.extra_layer_depth
    };
    let mut group_slots = if DIRECT { state.group_slots } else { 0u32 };
    let mut skipped_layer = state.skipped_layer;
    let skipped_text = state.skip_text && matches!(primitive.kind, ScenePrimitiveKind::Text { .. });
    if !skipped_text {
        for _once in [()] {
            // Both ends of a painter layer reach here whatever they
            // cover, so no culling below can leave one open.
            match &primitive.kind {
                ScenePrimitiveKind::LayerBegin {
                    opacity: layer_opacity,
                    blend,
                    clip: layer_clip,
                    mask,
                } => {
                    let layer_clip = layer_clip.map(|rect| primitive.place(rect));
                    if let Some(rect) = layer_clip
                        && !encode_transform.is_projective()
                        && !rect_meets_target(
                            rect,
                            clip::paint_affine(encode_transform.0, origin),
                            scale,
                            dest_physical,
                        )
                    {
                        skipped_layer = Some((primitive.node, 1));
                        continue;
                    }
                    scratch.batching.close_all();
                    let frag = layer_clip
                        .map(|rect| {
                            clip::local_rect_clip(rect, encode_transform, origin)
                                .for_physical_pixels(scale)
                        })
                        .unwrap_or(FragmentClip::PASS);
                    let layer = group_depth;
                    let slot = group_slots;
                    group_slots = group_slots.saturating_add(1);
                    group_depth = group_depth.saturating_add(1);
                    scratch.max_group_depth = scratch.max_group_depth.max(group_depth);
                    let blend_index = match mask {
                        None => blend.gpu_index(),
                        Some(nana_ui_core::MaskKind::Alpha) => {
                            nana_ui_core::MixBlendMode::DestinationIn.gpu_index()
                        }
                        Some(nana_ui_core::MaskKind::Luminance) => {
                            super::dest::LUMINANCE_MASK_BLEND
                        }
                    };
                    let mut group_slot = GroupSlot::dest(
                        *layer_opacity,
                        [1.0, 1.0, 1.0],
                        0.0,
                        0.0,
                        blend_index,
                        frag,
                    );
                    group_slot.clip_scale = if scale.is_finite() && scale > 0.0 {
                        scale
                    } else {
                        1.0
                    };
                    scratch.group_slots.push(group_slot);
                    scratch
                        .commands
                        .push(DrawCommand::PushGroup { layer, slot });
                    scratch.painter_layers.push(primitive.node);
                    continue;
                }
                ScenePrimitiveKind::LayerEnd { mask } => {
                    scratch.batching.close_all();
                    if scratch.painter_layers.pop().is_none() {
                        continue;
                    }
                    if let Some(mask) = mask {
                        let (affine, persp) =
                            paint_transform(encode_transform.0, encode_transform.1, origin);
                        if let Some(range) = target_res.meshes.push_path(
                            &mask.mesh,
                            [
                                primitive.origin[0] + mask.origin[0],
                                primitive.origin[1] + mask.origin[1],
                            ],
                            mesh_affine(affine, persp),
                            1.0,
                            FragmentClip::PASS,
                            mask.node_mask.as_ref(),
                            (mask.mode == nana_ui_scene::LayerMaskMode::Tint).then_some((
                                &core.device,
                                &core.queue,
                                &mut core.url_cache,
                                Some(gpu_work),
                            )),
                        ) {
                            scratch.commands.push(DrawCommand::PathMask {
                                range,
                                scissor: whole_dest,
                                mode: mask.mode,
                            });
                        }
                    }
                    group_depth = group_depth.saturating_sub(1);
                    scratch.commands.push(DrawCommand::PopGroup);
                    continue;
                }
                _ => {}
            }
            let Some(clip) = intersect_clips(viewport_clip, &primitive.clips, origin) else {
                continue;
            };
            let Some(scissor) = physical_scissor(clip, scale, dest_physical) else {
                continue;
            };
            let clips = match &primitive.kind {
                ScenePrimitiveKind::Quad { surface, .. } => match &surface.polygon_clip {
                    Some(own) => clip::without_own_polygon(
                        &primitive.clips,
                        primitive.placed_bounds(),
                        primitive.transform,
                        own,
                    ),
                    None => &primitive.clips[..],
                },
                _ => &primitive.clips[..],
            };
            let frag_clip = clip::fragment_clip(clips, origin);
            // Quads, icons and host textures test no polygon or ellipse:
            // an innermost one dest-wraps them with its rectangle
            // (`clip_dests_for`), which must not ramp in their own shader
            // as well, or an edge the two share would fade twice.
            let vertex_clip = if frag_clip.polygon_count > 0 {
                FragmentClip::PASS
            } else {
                frag_clip
            };
            let (affine, persp) = paint_transform(encode_transform.0, encode_transform.1, origin);
            // The geometry is in its node's coordinates: put it where the
            // node stands first, one add per coordinate, as a box laid out
            // there is. Only then does the transform -- and the grid it
            // snaps a translation to -- apply, so a box that moved paints
            // what one laid out where it now stands does.
            let bounds = local_rect(primitive.placed_bounds());
            // Wrapping drains and re-inserts this primitive's commands
            // behind a `PushGroup`, so no batch may span the edit.
            clip_dests_into(&primitive.kind, clips, origin, &mut scratch.clip_dests);
            if !scratch.clip_dests.is_empty() {
                scratch.batching.close_all();
            }
            let command_start = scratch.commands.len();
            let painted_start = scratch.batching.painted.len();
            match &primitive.kind {
                ScenePrimitiveKind::Quad {
                    background,
                    border_color,
                    border_width,
                    corner_radius,
                    shadow,
                    surface,
                } if quad_paints_nothing(
                    *background,
                    *border_color,
                    *border_width,
                    shadow.as_ref(),
                    surface,
                ) =>
                {
                    // A box with no fill, edge, shadow or image draws no
                    // pixel. Shading it anyway costs its whole area: a
                    // window-sized rounded container on every frame.
                    target_res
                        .natural_sizes
                        .note_quad(&core.url_cache, id, bounds, surface);
                }
                ScenePrimitiveKind::Quad {
                    background,
                    border_color,
                    border_width,
                    corner_radius,
                    shadow,
                    surface,
                } => {
                    let (quad_bounds, quad_radii) = if let Some(cb) = encode.clip_bounds {
                        (
                            LogicalRect {
                                x: bounds.x + cb.x,
                                y: bounds.y + cb.y,
                                width: cb.width.max(0.0),
                                height: cb.height.max(0.0),
                            },
                            cb.radii.map(|r| r.max(0.0)),
                        )
                    } else {
                        (bounds, *corner_radius)
                    };
                    let painted = if encode.bounds_motion_id != 0 {
                        scissor
                    } else {
                        quad_painted_bounds(
                            quad_bounds,
                            shadow.as_ref(),
                            surface,
                            affine,
                            persp,
                            scale,
                            scissor,
                            dest_physical,
                        )
                    };
                    if let Some(index) = core.quads.push_with_work(
                        &mut target_res.quads,
                        &core.device,
                        &core.queue,
                        &mut core.url_cache,
                        quad_bounds,
                        clip,
                        vertex_clip,
                        affine,
                        persp,
                        *background,
                        *border_color,
                        *border_width,
                        quad_radii,
                        *shadow,
                        opacity,
                        surface,
                        Some(gpu_work),
                    ) {
                        // The blurred backdrop is part of the surface's
                        // paint and takes its opacity, as CSS's does: a
                        // fully transparent surface shows none of it.
                        if let Some(filter) = surface
                            .backdrop_filter
                            .filter(|f| f.is_active() && opacity > 0.0)
                        {
                            let world_bounds = transformed_aabb_projective(bounds, affine, persp);
                            let phys = physical_bounds(world_bounds, scale, scissor);
                            let radii = corner_radius.map(|r| r * scale);
                            let backdrop_target = ensure_backdrop(
                                &mut core.backdrop,
                                &mut target_res.backdrop,
                                &core.gpu,
                                &core.device,
                                core.format,
                            )?;
                            let bidx = BackdropPipeline::push(
                                backdrop_target,
                                target_res.quads.last_surface_paint_index(),
                                [
                                    phys.x as f32,
                                    phys.y as f32,
                                    phys.width as f32,
                                    phys.height as f32,
                                ],
                                radii,
                                filter,
                                opacity,
                                frag_clip.for_physical_pixels(scale),
                                scale,
                                dest_physical,
                                bounds,
                                affine,
                            );
                            scratch.batching.close_all();
                            scratch.commands.push(DrawCommand::Backdrop { index: bidx });
                        }
                        let first_root_quad = allow_opaque_cover
                            && group_depth == 0
                            && scratch.commands.is_empty()
                            && scratch.clip_dests.is_empty()
                            && vertex_clip == FragmentClip::PASS
                            && frag_clip == FragmentClip::PASS
                            && encode.motion_ids == (0, 0)
                            && encode.bounds_motion_id == 0
                            && encode.clip_bounds.is_none()
                            && clip::is_translation_projective(affine, persp);
                        for quad_index in index..target_res.quads.pending_len() {
                            push_quad(
                                &mut scratch.commands,
                                &mut scratch.batching,
                                quad_index,
                                scissor,
                                painted,
                            );
                        }
                        if first_root_quad
                            && target_res.quads.pending_len() == index + 1
                            && scratch.commands.len() == 1
                            && let Some(bg) = primitive.kind.opaque_solid_cover_color(opacity)
                        {
                            let linear = pack_paint_color(bg);
                            if linear[3] >= 1.0 && linear[..3].iter().all(|c| c.is_finite()) {
                                let pos_x = clip::on_grid(bounds.x, affine[4], scale);
                                let pos_y = clip::on_grid(bounds.y, affine[5], scale);
                                let max_w = dest_physical[0] as f32;
                                let max_h = dest_physical[1] as f32;
                                // Conservative interior coverage: every pixel center inside
                                // `quad_rect` must have `fill_alpha == 1.0` in `quad_solid.wgsl`
                                // (no fractional-edge AA blending over `clear_color`).
                                let px0 = (pos_x * scale - 1e-4).ceil().clamp(0.0, max_w) as u32;
                                let py0 = (pos_y * scale - 1e-4).ceil().clamp(0.0, max_h) as u32;
                                let px1 = ((pos_x + bounds.width) * scale + 1e-4)
                                    .floor()
                                    .clamp(0.0, max_w)
                                    as u32;
                                let py1 = ((pos_y + bounds.height) * scale + 1e-4)
                                    .floor()
                                    .clamp(0.0, max_h)
                                    as u32;
                                let quad_rect = PhysicalRect {
                                    x: px0,
                                    y: py0,
                                    width: px1.saturating_sub(px0),
                                    height: py1.saturating_sub(py0),
                                };
                                let covered_rect = intersect_physical(quad_rect, scissor);
                                if covered_rect.width > 0 && covered_rect.height > 0 {
                                    scratch.opaque_cover_quad = Some(OpaqueCoverQuad {
                                        covered_rect,
                                        linear_color: [linear[0], linear[1], linear[2], 1.0],
                                        quad_index: index,
                                    });
                                }
                            }
                        }
                    }
                    target_res
                        .natural_sizes
                        .note_quad(&core.url_cache, id, bounds, surface);
                }
                ScenePrimitiveKind::QuadBatch {
                    bounds: batch,
                    background,
                    border_color,
                    border_width,
                    corner_radius,
                    shadow,
                    surface,
                } => {
                    for item in batch {
                        let item_bounds = local_rect(primitive.place(*item));
                        let painted = quad_painted_bounds(
                            item_bounds,
                            shadow.as_ref(),
                            surface,
                            affine,
                            persp,
                            scale,
                            scissor,
                            dest_physical,
                        );
                        if let Some(index) = core.quads.push_with_work(
                            &mut target_res.quads,
                            &core.device,
                            &core.queue,
                            &mut core.url_cache,
                            item_bounds,
                            clip,
                            vertex_clip,
                            affine,
                            persp,
                            *background,
                            *border_color,
                            *border_width,
                            *corner_radius,
                            *shadow,
                            opacity,
                            surface,
                            Some(gpu_work),
                        ) {
                            if let Some(filter) = surface
                                .backdrop_filter
                                .filter(|f| f.is_active() && opacity > 0.0)
                            {
                                let world_bounds =
                                    transformed_aabb_projective(item_bounds, affine, persp);
                                let phys = physical_bounds(world_bounds, scale, scissor);
                                let radii = corner_radius.map(|r| r * scale);
                                let backdrop_target = ensure_backdrop(
                                    &mut core.backdrop,
                                    &mut target_res.backdrop,
                                    &core.gpu,
                                    &core.device,
                                    core.format,
                                )?;
                                let bidx = BackdropPipeline::push(
                                    backdrop_target,
                                    target_res.quads.last_surface_paint_index(),
                                    [
                                        phys.x as f32,
                                        phys.y as f32,
                                        phys.width as f32,
                                        phys.height as f32,
                                    ],
                                    radii,
                                    filter,
                                    opacity,
                                    frag_clip.for_physical_pixels(scale),
                                    scale,
                                    dest_physical,
                                    item_bounds,
                                    affine,
                                );
                                scratch.batching.close_all();
                                scratch.commands.push(DrawCommand::Backdrop { index: bidx });
                            }
                            for quad_index in index..target_res.quads.pending_len() {
                                push_quad(
                                    &mut scratch.commands,
                                    &mut scratch.batching,
                                    quad_index,
                                    scissor,
                                    painted,
                                );
                            }
                        }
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
                    let node = primitive.node.get();
                    let slot = id.slot;
                    let mut pass = 0u32;
                    let opaque_backdrop = group_depth == 0;
                    core.text.set_effects(rich.as_ref());
                    core.text.set_glyph_presentation(presentation.as_ref());
                    let mut push_text =
                    |commands: &mut Vec<DrawCommand>,
                     batching: &mut super::Batching,
                     extra_offset: [f32; 2],
                     color_override: Option<[f32; 4]>,
                     linear_color_override: Option<[f32; 4]>,
                     paint_color_override: Option<nana_ui_core::PaintColor>| {
                        core.text.set_linear_color_override(linear_color_override);
                        core.text.set_paint_color_override(paint_color_override);
                        let prepared = core.text.prepare(
                            &mut target_res.text,
                            &core.device,
                            super::text::TextRequest {
                                bounds,
                                clip,
                                scale_factor: scale,
                                content,
                                color: color_override
                                    .or(color.map(nana_ui_core::PaintColor::to_srgb)),
                                vertical: *vertical_alignment,
                                spans,
                                fallback: fallback.as_deref(),
                                affine,
                                persp,
                                fragment_clip: frag_clip,
                                opacity,
                                paint_offset: extra_offset,
                                entry_key: text::EntryKey { node, slot, pass },
                                revision: primitive.revision,
                                text_layout: layout.as_ref(),
                                opaque_backdrop,
                            },
                        );
                        pass += 1;
                        if let Some(prepared) = prepared {
                            let painted =
                                painted_bounds(prepared.ink, 0.0, affine, persp, scale, scissor);
                            push_text_run(
                                commands,
                                batching,
                                &mut target_res.text,
                                prepared,
                                scissor,
                                painted,
                            );
                        }
                    };
                    push_text(
                        &mut scratch.commands,
                        &mut scratch.batching,
                        [0.0, 0.0],
                        None,
                        explicit_text_color(*color).map(pack_paint_color),
                        explicit_text_color(*color),
                    );
                }
                ScenePrimitiveKind::QuadColorBatch {
                    bounds: batch,
                    colors,
                    border_color,
                    border_width,
                    corner_radius,
                } => {
                    let no_shadow: Option<nana_ui_runtime::scene_contract::ComponentElevation> =
                        None;
                    let default_surface = nana_ui_scene::QuadSurfacePaint::default();
                    for (item, color) in batch.iter().zip(colors.iter()) {
                        let item_bounds = local_rect(primitive.place(*item));
                        let painted = quad_painted_bounds(
                            item_bounds,
                            None,
                            &default_surface,
                            affine,
                            persp,
                            scale,
                            scissor,
                            dest_physical,
                        );
                        if let Some(index) = core.quads.push_with_work(
                            &mut target_res.quads,
                            &core.device,
                            &core.queue,
                            &mut core.url_cache,
                            item_bounds,
                            clip,
                            vertex_clip,
                            affine,
                            persp,
                            Some(nana_ui_core::PaintColor::srgb(*color)),
                            *border_color,
                            *border_width,
                            *corner_radius,
                            no_shadow,
                            opacity,
                            &default_surface,
                            Some(gpu_work),
                        ) {
                            for quad_index in index..target_res.quads.pending_len() {
                                push_quad(
                                    &mut scratch.commands,
                                    &mut scratch.batching,
                                    quad_index,
                                    scissor,
                                    painted,
                                );
                            }
                        }
                    }
                }
                ScenePrimitiveKind::Icon { icon, color } => {
                    if let Some(prepared) = core.icons.prepare_with_work(
                        &mut target_res.icons,
                        &core.device,
                        &core.queue,
                        bounds,
                        affine,
                        persp,
                        encode.motion_ids,
                        encode.transform_origin,
                        scale,
                        *icon,
                        color.unwrap_or(BLACK),
                        opacity,
                        vertex_clip,
                        Some(gpu_work),
                    ) {
                        push_icon(
                            &mut scratch.commands,
                            &mut scratch.batching,
                            &target_res.icons,
                            prepared,
                            scissor,
                            painted_bounds(bounds, 0.0, affine, persp, scale, scissor),
                        );
                    }
                }
                ScenePrimitiveKind::IconBatch {
                    bounds: batch,
                    icon,
                    color,
                } => {
                    for item in batch {
                        let item_bounds = local_rect(primitive.place(*item));
                        if let Some(prepared) = core.icons.prepare_with_work(
                            &mut target_res.icons,
                            &core.device,
                            &core.queue,
                            item_bounds,
                            affine,
                            persp,
                            encode.motion_ids,
                            encode.transform_origin,
                            scale,
                            *icon,
                            color.unwrap_or(nana_ui_core::PaintColor::srgb([0.0, 0.0, 0.0, 1.0])),
                            opacity,
                            vertex_clip,
                            Some(gpu_work),
                        ) {
                            push_icon(
                                &mut scratch.commands,
                                &mut scratch.batching,
                                &target_res.icons,
                                prepared,
                                scissor,
                                painted_bounds(item_bounds, 0.0, affine, persp, scale, scissor),
                            );
                        }
                    }
                }
                ScenePrimitiveKind::Spinner { phase, color } => {
                    if let Some(range) = target_res.meshes.push_spinner(
                        bounds,
                        mesh_affine(affine, persp),
                        *phase,
                        color.unwrap_or(BLACK),
                        opacity,
                        frag_clip,
                    ) {
                        push_mesh_draw(
                            &mut scratch.commands,
                            &mut scratch.batching,
                            range,
                            scissor,
                            painted_bounds(
                                bounds,
                                0.0,
                                mesh_affine(affine, persp),
                                [0.0, 0.0],
                                scale,
                                scissor,
                            ),
                        );
                    }
                }
                ScenePrimitiveKind::Stroke {
                    points,
                    width,
                    color,
                    widths,
                    cap,
                    pattern,
                } => {
                    let (dash, dash_offset, colors, path_length) = match pattern.as_deref() {
                        Some(pattern) => (
                            pattern.dash.as_slice(),
                            pattern.dash_offset,
                            pattern.colors.as_slice(),
                            pattern.path_length,
                        ),
                        None => ([].as_slice(), 0.0, [].as_slice(), 0.0),
                    };
                    let points = placed_points(&mut core.placed_points, points, primitive.origin);
                    if let Some(range) = target_res.meshes.push_stroke_with_path_length(
                        points,
                        StrokeStyle {
                            width: *width,
                            widths,
                            cap: *cap,
                            dash,
                            dash_offset,
                            colors,
                        },
                        mesh_affine(affine, persp),
                        // A stroke is packed from sRGB like its per-point
                        // colours, which keeps values outside `[0, 1]` unclamped
                        // on the way to linear; an authoring-space colour is
                        // projected onto sRGB first.
                        color.to_srgb(),
                        opacity,
                        frag_clip,
                        path_length,
                    ) {
                        let reach = widths.iter().copied().fold(*width, f32::max).max(0.0) + 1.0;
                        push_mesh_draw(
                            &mut scratch.commands,
                            &mut scratch.batching,
                            range,
                            scissor,
                            painted_bounds(
                                polyline_bounds(points).unwrap_or(bounds),
                                reach,
                                mesh_affine(affine, persp),
                                [0.0, 0.0],
                                scale,
                                scissor,
                            ),
                        );
                    }
                }
                ScenePrimitiveKind::LayerBegin { .. } | ScenePrimitiveKind::LayerEnd { .. } => {
                    unreachable!("painter layers are handled before culling")
                }
                ScenePrimitiveKind::Path {
                    mesh,
                    origin,
                    node_mask,
                } => {
                    let path_affine = mesh_affine(affine, persp);
                    if let Some(range) = target_res.meshes.push_path(
                        mesh,
                        [
                            primitive.origin[0] + origin[0],
                            primitive.origin[1] + origin[1],
                        ],
                        path_affine,
                        opacity,
                        frag_clip,
                        node_mask.as_ref(),
                        Some((
                            &core.device,
                            &core.queue,
                            &mut core.url_cache,
                            Some(gpu_work),
                        )),
                    ) {
                        let drawn = transformed_aabb_projective(bounds, path_affine, [0.0, 0.0]);
                        let fringe = 5.0 / scale;
                        push_path_draw(
                            &mut scratch.commands,
                            &mut scratch.batching,
                            range,
                            scissor,
                            physical_bounds(
                                LogicalRect::from_xywh(
                                    drawn.x - fringe,
                                    drawn.y - fringe,
                                    drawn.width + fringe * 2.0,
                                    drawn.height + fringe * 2.0,
                                ),
                                scale,
                                scissor,
                            ),
                        );
                    }
                }
                ScenePrimitiveKind::HostTexture {
                    texture,
                    mask,
                    corner_radius,
                } => {
                    let Some(binding) =
                        host_textures.and_then(|registry| registry.get(texture.slot.as_ref()))
                    else {
                        continue;
                    };
                    let dest = nana_ui_core::LogicalRect::new(
                        bounds.x,
                        bounds.y,
                        bounds.width,
                        bounds.height,
                    )
                    .fitted(
                        binding.width as f32,
                        binding.height as f32,
                        texture.fit,
                    );
                    scratch.batching.close_all();
                    let clear_premul = if viewport.clear {
                        [
                            clear.r as f32,
                            clear.g as f32,
                            clear.b as f32,
                            clear.a as f32,
                        ]
                    } else {
                        [0.0; 4]
                    };
                    let prepared = core.host_textures.prepare(
                        &mut target_res.host_textures,
                        &core.device,
                        &core.queue,
                        &mut core.url_cache,
                        binding,
                        primitive.id.node.get(),
                        primitive.id.slot,
                        LogicalRect::from_xywh(dest.x, dest.y, dest.width, dest.height),
                        affine,
                        persp,
                        encode.motion_ids,
                        encode.transform_origin,
                        scissor,
                        opacity,
                        *corner_radius,
                        bounds,
                        vertex_clip,
                        dest_physical,
                        scale,
                        mask.clone(),
                        Some(gpu_work),
                        texture.checkerboard,
                        texture.zoom,
                        texture.sampling,
                        clear_premul,
                    );
                    target_res
                        .painted_demand
                        .note(&texture.slot, prepared.painted);
                    scratch.commands.push(DrawCommand::HostTexture(prepared));
                }
                ScenePrimitiveKind::InlineGpu { node } => {
                    let type_id = node.payload_type_id();
                    let chart_affine = mesh_affine(affine, persp);
                    if let Some(prepared) = core.inline_gpu.prepare(
                        type_id,
                        &mut target_res.inline_gpu,
                        super::inline_gpu::InlineGpuPrepareArgs {
                            device: &core.device,
                            queue: &core.queue,
                            format: core.format,
                            motion_layout: core.quads.motion_layout(),
                            gpu_policy: Some(core.gpu.policy()),
                            id: primitive.id,
                            payload: &*node.payload,
                            bounds,
                            origin: primitive.origin,
                            affine: chart_affine,
                            opacity,
                            frag_clip,
                            corner_exponent,
                            dest_physical,
                            scale,
                            scissor,
                            gpu_work,
                        },
                    )? {
                        for draw in 0..prepared.draws {
                            scratch
                                .batching
                                .open(scratch.commands.len(), prepared.painted);
                            scratch.commands.push(DrawCommand::InlineGpu {
                                type_id,
                                slot: prepared.slot,
                                draw,
                                scissor,
                            });
                        }
                    }
                }
                ScenePrimitiveKind::Custom { node: custom, .. } => {
                    let Some(renderer) = gpu_renderers
                        .and_then(|registry| registry.get(custom.renderer_id.as_ref()))
                    else {
                        continue;
                    };
                    let node = SceneGpuNode {
                        id: primitive.id,
                        custom: custom.clone(),
                        opacity,
                    };
                    let custom_bounds = custom_paint_bounds(bounds, affine, persp, scale);
                    renderer.prepare(
                        &node,
                        SceneGpuPrepareContext {
                            gpu: &core.gpu,
                            target_format: __framework::format_from_wgpu(core.format),
                            presentation: core.presentation,
                            bounds: custom_bounds.to_core(),
                            scale_factor: scale,
                            dest_size: dest_physical,
                            gpu_work: Some(gpu_work),
                        },
                    );
                    scratch.batching.close_all();
                    scratch.commands.push(DrawCommand::Custom {
                        node,
                        renderer,
                        bounds: physical_bounds(custom_bounds, scale, scissor),
                        clip: scissor,
                    });
                }
            }
            clip_dests_cutting(
                &mut scratch.clip_dests,
                &scratch.commands[command_start..],
                &scratch.batching.painted[painted_start..],
                scale,
            );
            if !scratch.clip_dests.is_empty()
                && wrap_drawn_with_clip_dests(
                    &mut scratch.commands,
                    command_start,
                    &mut group_depth,
                    &mut group_slots,
                    &mut scratch.max_group_depth,
                    &mut scratch.group_slots,
                    &scratch.clip_dests,
                    &mut scratch.drained_commands,
                    scale,
                )
            {
                scratch.batching.close_all();
            }
        }
    }
    state.skipped_layer = skipped_layer;
    state.group_depth = group_depth;
    state.group_slots = group_slots;
    if DIRECT {
        return Ok(None);
    }
    Ok(Some(EmittedOpMeta {
        prefix_pops,
        opacity_groups,
        host_slot,
        skipped_text,
    }))
}

/// A scene re-presented this many frames running, as compositor motion does
/// by restarting its presentation each tick, is painted straight onto a
/// target that can take it: a kept copy of pixels the next frame replaces
/// costs a blit and saves nothing.
const DIRECT_STREAK_THRESHOLD: u8 = 2;

impl TargetFrameCache {
    /// Count the frame being planned and return the length of the run it
    /// extends: frames in a row between which the scene drew what it drew
    /// (no `SceneChanges::DRAWN`) while its presentation restarted or the
    /// configuration changed. A repeat of the last frame ends the run, and
    /// so does the scene drawing anything else.
    fn note_encoded_frame(&mut self, key: &FrameKey) -> u8 {
        self.changing_frame_streak = match self.last_encoded_key {
            Some(prev) if prev.same_content(key) => 0,
            Some(prev) if prev.same_drawing(key) => self.changing_frame_streak.saturating_add(1),
            _ => 0,
        };
        self.last_encoded_key = Some(*key);
        self.changing_frame_streak
    }
}

impl FrameParams {
    /// The scene's rect is the whole viewport, at the target's origin.
    fn fills_target(&self) -> bool {
        self.blit_origin == [0.0, 0.0] && self.dest_physical == self.viewport.physical_size
    }
}

/// What an earlier frame left in the dest for this one to build on. The two
/// kinds never meet: a prefix is kept only while per-glyph presentation
/// moves text every frame, and a whole frame is a base only while nothing
/// on the GPU moves.
#[derive(Debug, Clone, Copy, PartialEq)]
enum RetainedBase {
    /// Nothing usable: every command is painted onto a cleared base.
    None,
    /// Only the commands from this index on move from frame to frame, so
    /// the pixels of the ones before can be kept apart and put back. Whether
    /// this frame stores them, restores them or has to let them go is
    /// [`prepare_dest`]'s to settle; see [`PrefixUse`].
    Prefix(usize),
    /// `dest.color` holds an earlier frame of this scene stream, and all
    /// that differs from this frame lies inside `delta` (possibly empty).
    Frame { delta: PhysicalRect },
}

impl RetainedBase {
    fn prefix(self) -> Option<usize> {
        match self {
            Self::Prefix(split) => Some(split),
            _ => None,
        }
    }

    fn delta(self) -> Option<PhysicalRect> {
        match self {
            Self::Frame { delta } => Some(delta),
            _ => None,
        }
    }

    /// The delta, when repainting it alone is worth more than repainting
    /// the dest.
    fn small_delta(self, dest_physical: [u32; 2]) -> Option<PhysicalRect> {
        self.delta()
            .filter(|&delta| damage::fits_partial_damage_area(delta, dest_physical))
    }
}

/// What the dest holds that this frame can repaint onto.
fn retained_base(
    core: &PainterCore,
    target_res: &TargetResources,
    scene: &UiScene,
    host_textures: Option<&HostTextureRegistry>,
    frame: &FrameParams,
    batch: BatchView<'_>,
) -> RetainedBase {
    if frame.glyph_live
        && !frame.motion_live
        && !frame.gpu_payload_live
        && let Some(split) = batch.traits.prefix_split(frame.viewport.clear)
    {
        return RetainedBase::Prefix(split);
    }
    // Is `dest.color` an earlier frame of this scene stream? Then a small
    // update repaints its damage there, instead of the whole frame.
    let dest_usable = target_res.dest.as_ref().is_some_and(|dest| {
        dest.has_color()
            && core.dest_pipelines.as_ref().is_some_and(|pipelines| {
                dest.is_compatible_with(pipelines, frame.dest_physical[0], frame.dest_physical[1])
            })
    });
    let held = target_res.cache.dest.as_ref().filter(|held| {
        dest_usable
            && continues(
                &held.cursor,
                SurfaceKind::Dest,
                frame,
                core.resource_version(),
                target_res.cache.lineage,
            )
    });
    held.and_then(|held| {
        damage::delta_since(
            &held.cursor,
            scene,
            frame.viewport,
            frame.dest_physical,
            batch,
            target_res.backdrop.as_ref(),
            host_textures,
        )
    })
    .map_or(RetainedBase::None, |delta| RetainedBase::Frame { delta })
}

/// Everything the choice between painting onto the target and painting into
/// the dest depends on.
#[derive(Debug, Clone, Copy)]
struct RoutingFacts {
    /// The frame has a text-free prefix to keep, which lives in the dest.
    keeps_prefix: bool,
    /// A backdrop or a reading blend samples what is painted so far, which
    /// only the dest can be read back from.
    reads_painted_pixels: bool,
    /// Blitting the dest onto the target would change no pixel's encoding,
    /// so drawing onto the target shows the same thing.
    identity_blit: bool,
    /// The viewport clears, the scene fills the target, and the target is
    /// exactly the dest's size.
    owns_whole_target: bool,
    /// The frame shows pixels the scene does not describe or motion the GPU
    /// drives, so its finished pixels are not worth keeping.
    uncacheable: bool,
    /// See [`DIRECT_STREAK_THRESHOLD`].
    streaming: bool,
    /// Nothing is known of what the target holds and the dest needs only a
    /// small repaint: cheaper than a whole frame onto the target.
    small_retained_repaint: bool,
}

/// Paint straight onto the target only when that shows the same pixels and
/// a kept copy would not pay for itself.
fn choose_routing(facts: RoutingFacts) -> SurfaceRouting {
    let can_render_directly = !facts.keeps_prefix
        && !facts.reads_painted_pixels
        && facts.identity_blit
        && facts.owns_whole_target;
    if can_render_directly
        && !facts.small_retained_repaint
        && (facts.uncacheable || facts.streaming)
    {
        SurfaceRouting::Direct
    } else {
        SurfaceRouting::Retained
    }
}

/// Bring the dest to what `routing` and the batch's groups need, or let an
/// unused one go, and settle what the frame does with its prefix.
#[allow(clippy::too_many_arguments)]
fn prepare_dest(
    core: &PainterCore,
    dest_slot: &mut Option<DestTarget>,
    frame: &FrameParams,
    batch: BatchView<'_>,
    routing: SurfaceRouting,
    split: Option<usize>,
    reused: bool,
    gpu_work: &GpuWorkSink,
) -> Result<PrefixUse, ScenePaintError> {
    let need_dest = routing == SurfaceRouting::Retained || batch.max_group_depth > 0;
    if !need_dest {
        if let Some(dest) = dest_slot.as_mut() {
            dest.release_prefix();
            if let Some(dest_pipelines) = core.dest_pipelines.as_ref() {
                dest.trim_idle_groups(dest_pipelines, &core.device, 0, 0, false, Some(gpu_work));
            }
            dest.trim_idle_color();
            if dest.is_idle_empty() {
                *dest_slot = None;
            }
        }
        return Ok(PrefixUse::Paint);
    }
    let dest_pipelines = core.dest_pipelines.as_ref().expect("dest pipelines");
    DestTarget::try_ensure(
        dest_slot,
        dest_pipelines,
        &core.device,
        frame.dest_physical[0],
        frame.dest_physical[1],
        routing == SurfaceRouting::Retained,
        core.gpu.policy(),
    );
    let dest = dest_slot.as_mut().expect("dest target");
    dest.set_presentation_parameters(&core.queue, frame.presentation_parameters, Some(gpu_work));
    if batch.max_group_depth > 0 {
        dest.try_prepare_groups(
            dest_pipelines,
            &core.device,
            &core.queue,
            batch.max_group_depth,
            batch.group_slots,
            frame.corner_exponent,
            Some(gpu_work),
        )?;
    } else {
        dest.trim_idle_groups(dest_pipelines, &core.device, 0, 0, false, Some(gpu_work));
    }
    Ok(match split {
        // A prefix lives in the dest's own color, so a frame painted onto
        // the target has none; `choose_routing` never sends one with a split
        // there.
        Some(split) if routing == SurfaceRouting::Retained => {
            if !reused {
                // A batch built this frame may have moved the split or what
                // is before it.
                dest.forget_prefix();
                PrefixUse::Paint
            } else if dest.prefix_holds(split) {
                PrefixUse::Restore(split)
            } else {
                dest.reserve_prefix(&core.device);
                PrefixUse::Store(split)
            }
        }
        _ => {
            dest.release_prefix();
            PrefixUse::Paint
        }
    })
}

/// The part of the target known to differ from this frame, and what it
/// takes to repaint that alone.
#[derive(Debug, Clone, Copy, PartialEq)]
struct TargetDelta {
    /// What differs, within the dest.
    known: PhysicalRect,
    /// `known` once it has passed the commands and spread through the
    /// backdrops, when the result is small enough to repaint alone.
    spread: Option<PhysicalRect>,
}

impl TargetDelta {
    fn new(
        frame: &FrameParams,
        traits: &BatchTraits,
        backdrop: Option<&BackdropPipelineTarget>,
        requested: PhysicalRect,
    ) -> Self {
        Self {
            known: intersect_physical(requested, damage::full_rect(frame.dest_physical)),
            spread: damage::resolve_active_damage(
                requested,
                traits,
                backdrop,
                frame.dest_physical,
                frame.viewport.clear,
            ),
        }
    }

    /// The rect the target may be confined to. A caller that names the rect
    /// itself presents with it, so damage that spread through a backdrop
    /// past it cannot be honoured: the frame writes the whole target and
    /// says so. A rect worked out from the target's cursor has spread
    /// already and stays where it is.
    fn confined(self) -> Option<PhysicalRect> {
        self.spread
            .filter(|&spread| contains_physical(self.known, spread))
    }
}

/// The rects a retained frame repaints in the dest and then blits onto its
/// target: what the dest lacks, and what the target does.
fn retained_damage(
    frame: &FrameParams,
    base: RetainedBase,
    target: Option<TargetDelta>,
) -> (Option<PhysicalRect>, Option<PhysicalRect>) {
    let Some(delta) = base.delta() else {
        return (None, None);
    };
    let Some(target) = target else {
        // The target is written whole; only the dest is spared.
        return (base.small_delta(frame.dest_physical), None);
    };
    if damage::is_empty_rect(delta) {
        // The dest already shows this frame and the target does not. An
        // empty repaint cannot be encoded, so the dest repaints what the
        // target takes.
        return (target.spread, target.confined());
    }
    // A target holds a frame no newer than the dest's, so what it lacks
    // covers what the dest does. A caller's own rect that does not is not
    // trusted with a partial blit.
    let dest_damage = base.small_delta(frame.dest_physical);
    let blit_damage = target
        .confined()
        .filter(|_| dest_damage.is_some_and(|dest| contains_physical(target.known, dest)));
    (dest_damage, blit_damage)
}

/// How the root pass gets its first pixels, and the colour of the scissored
/// clear rect when only `dest_damage` is repainted.
fn choose_base_clear(
    frame: &FrameParams,
    batch: BatchView<'_>,
    routing: SurfaceRouting,
    prefix: PrefixUse,
    dest_damage: Option<PhysicalRect>,
    float_working_target: bool,
) -> (Option<BaseClearAction>, Option<[f32; 4]>) {
    if matches!(prefix, PrefixUse::Restore(_)) {
        // The restored prefix is the base.
        return (None, None);
    }
    if !frame.viewport.clear {
        return match routing {
            // The target's own pixels are the base.
            SurfaceRouting::Direct => (None, None),
            // The dest is composited over a target that keeps its pixels, so
            // it starts transparent rather than with what an earlier layer
            // or attempt left in it.
            SurfaceRouting::Retained => (
                Some(BaseClearAction::Clear {
                    color: wgpu::Color::TRANSPARENT,
                }),
                None,
            ),
        };
    }
    let load_color = match routing {
        SurfaceRouting::Direct => frame.surface_clear,
        SurfaceRouting::Retained => frame.clear,
    };
    let active_region = dest_damage.unwrap_or_else(|| damage::full_rect(frame.dest_physical));
    let first_host_replaces = matches!(
        batch.commands.first(),
        Some(DrawCommand::HostTexture(prepared))
            if match dest_damage {
                Some(dmg) => prepared.can_replace_clear_in(dmg, load_color),
                None => prepared.can_replace_clear(frame.dest_physical, load_color),
            }
    );
    if first_host_replaces {
        return (Some(BaseClearAction::ReplaceWithFirstHostTexture), None);
    }
    let folded_quad = batch.opaque_cover_quad.filter(|cover| {
        contains_physical(cover.covered_rect, active_region)
            && (float_working_target
                || cover.linear_color[..3]
                    .iter()
                    .all(|&c| (0.0..=1.0).contains(&c)))
    });
    if let Some(cover) = folded_quad {
        let color = wgpu::Color {
            r: f64::from(cover.linear_color[0]),
            g: f64::from(cover.linear_color[1]),
            b: f64::from(cover.linear_color[2]),
            a: 1.0,
        };
        return (
            Some(BaseClearAction::FoldFirstQuad {
                color,
                skip_quad_index: cover.quad_index,
            }),
            dest_damage.map(|_| cover.linear_color),
        );
    }
    (
        Some(BaseClearAction::Clear { color: load_color }),
        dest_damage.map(|_| {
            [
                load_color.r as f32,
                load_color.g as f32,
                load_color.b as f32,
                load_color.a as f32,
            ]
        }),
    )
}

/// Stage 2: decide what the dest's kept pixels are worth to this frame,
/// where the frame is painted, which part of it, and onto what first pixels.
/// Each decision is its own function above; this one only orders them.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_frame_execution(
    core: &PainterCore,
    target_res: &mut TargetResources,
    scene: &UiScene,
    host_textures: Option<&HostTextureRegistry>,
    target: &wgpu::TextureView,
    frame: &FrameParams,
    held: Option<&SurfaceCursor>,
    reused: bool,
    gpu_work: &GpuWorkSink,
) -> Result<FrameExecutionPlan, ScenePaintError> {
    let streaming = target_res.cache.note_encoded_frame(&frame.key) >= DIRECT_STREAK_THRESHOLD;

    let batch = active_batch_view(core, target_res.cache.prepared_batch.as_ref(), reused);
    let traits = batch.traits;
    let base = retained_base(core, target_res, scene, host_textures, frame, batch);
    let requested = target_request(
        core,
        target_res,
        scene,
        host_textures,
        frame,
        held,
        Some(batch),
    );

    let target_format = __framework::format_to_wgpu(core.presentation.target_format);
    let target_extent = target.texture().size();
    let routing = choose_routing(RoutingFacts {
        keeps_prefix: base.prefix().is_some(),
        reads_painted_pixels: target_res
            .backdrop
            .as_ref()
            .is_some_and(BackdropPipeline::needs_backdrop)
            || traits.has_backdrop
            || traits.has_reading_blend,
        identity_blit: frame.options.alpha == AlphaEncoding::Linear
            && core.format == target_format
            && !core.presentation.requires_float_working_target()
            && !clear_color_is_extended(frame.clear_color)
            && (core.presentation.is_direct_linear()
                || (core.presentation.color_space == ScenePresentationColorSpace::Srgb
                    && core.presentation.target_format.is_srgb())),
        owns_whole_target: frame.viewport.clear
            && frame.fills_target()
            && target_extent.width == frame.dest_physical[0]
            && target_extent.height == frame.dest_physical[1],
        uncacheable: traits.has_external_pixels || frame.gpu_motion_live,
        streaming,
        small_retained_repaint: requested.is_none()
            && base.small_delta(frame.dest_physical).is_some(),
    });

    let prefix = prepare_dest(
        core,
        &mut target_res.dest,
        frame,
        batch,
        routing,
        base.prefix(),
        reused,
        gpu_work,
    )?;

    let target_delta = requested
        .map(|requested| TargetDelta::new(frame, traits, target_res.backdrop.as_ref(), requested));
    let (dest_damage, blit_damage) = match routing {
        SurfaceRouting::Direct => (target_delta.and_then(TargetDelta::confined), None),
        SurfaceRouting::Retained => retained_damage(frame, base, target_delta),
    };
    let (base_clear, clear_rect_color) = choose_base_clear(
        frame,
        batch,
        routing,
        prefix,
        dest_damage,
        core.presentation.requires_float_working_target(),
    );

    Ok(FrameExecutionPlan {
        routing,
        has_external_pixels: traits.has_external_pixels,
        prefix,
        dest_damage,
        blit_damage,
        target_known: requested.is_some(),
        base_clear,
        clear_rect_color,
        dest_passes: DestPassCounts::default(),
    })
}

/// Stage 3: sync motion uniforms, prepare clear-rect uniform if needed, and
/// encode single-sampled ordered render passes for Direct or Retained routing.
#[allow(clippy::too_many_arguments)]
pub(super) fn encode_frame(
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    scene: &UiScene,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    frame: &FrameParams,
    reused: bool,
    plan: &mut FrameExecutionPlan,
    gpu_work: &GpuWorkSink,
) {
    core.motion.sync_with_work(
        &core.device,
        &core.queue,
        scene,
        Some(gpu_work),
        Some(encoder),
    );
    if let Some(clear_premul) = plan.clear_rect_color {
        let dest_pipelines = core.dest_pipelines.as_ref().expect("dest pipelines");
        dest_pipelines.prepare_clear_rect(
            &mut target_res.clear_rect,
            &core.device,
            &core.queue,
            clear_premul,
            Some(gpu_work),
        );
    }

    let dest_physical = frame.dest_physical;

    let scratch = &mut core.encode_scratch;
    let (commands, max_group_depth, group_extents, extents) = if reused {
        let cached = target_res
            .cache
            .prepared_batch
            .as_ref()
            .expect("checked reused above");
        (
            cached.commands.as_slice(),
            cached.max_group_depth,
            cached.group_extents.as_slice(),
            cached.traits.draw_extents.as_slice(),
        )
    } else {
        (
            scratch.commands.as_slice(),
            scratch.max_group_depth,
            scratch.group_extents.as_slice(),
            scratch.traits.draw_extents.as_slice(),
        )
    };

    let dest_pipelines = core.dest_pipelines.as_ref().expect("dest pipelines");
    let dest = match plan.routing {
        SurfaceRouting::Direct => {
            (max_group_depth > 0).then(|| target_res.dest.as_ref().expect("dest target"))
        }
        SurfaceRouting::Retained => Some(target_res.dest.as_ref().expect("dest target")),
    };
    let root_view = match plan.routing {
        SurfaceRouting::Direct => target,
        SurfaceRouting::Retained => dest.expect("dest target").color_view(),
    };
    let mut ordered = EncodeOrdered {
        quads: &core.quads,
        quad_target: &target_res.quads,
        meshes: &core.meshes,
        mesh_target: &target_res.meshes,
        inline_gpu: &core.inline_gpu,
        inline_gpu_target: &target_res.inline_gpu,
        icons: &core.icons,
        icon_target: &target_res.icons,
        text: &core.text,
        text_target: &target_res.text,
        host_textures: &core.host_textures,
        host_texture_target: &target_res.host_textures,
        dest_pipelines,
        clear_rect_target: &target_res.clear_rect,
        backdrop: core.backdrop.as_ref(),
        backdrop_target: target_res.backdrop.as_mut(),
        gpu: &core.gpu,
        format: __framework::format_from_wgpu(core.format),
        presentation: core.presentation,
        gpu_work,
        motion: core.motion.bind_group(),
        group_extents,
        group_extents_exact: !frame.gpu_motion_live,
    };
    match plan.routing {
        SurfaceRouting::Direct => {
            encode_ordered(
                &mut ordered,
                &mut scratch.encode_stack,
                &mut scratch.encode_layer_ready,
                encoder,
                dest,
                root_view,
                dest_physical,
                plan.base_clear,
                commands,
                extents,
                &mut plan.dest_passes,
                plan.dest_damage,
            );
        }
        SurfaceRouting::Retained => {
            let retained_dest = dest.expect("dest target");
            let (rest_clear, rest, rest_extents) = match plan.prefix {
                PrefixUse::Restore(split) => {
                    retained_dest.restore_prefix(encoder, &mut plan.dest_passes);
                    (None, &commands[split..], &extents[split..])
                }
                PrefixUse::Store(split) => {
                    encode_ordered(
                        &mut ordered,
                        &mut scratch.encode_stack,
                        &mut scratch.encode_layer_ready,
                        encoder,
                        Some(retained_dest),
                        root_view,
                        dest_physical,
                        plan.base_clear,
                        &commands[..split],
                        &extents[..split],
                        &mut plan.dest_passes,
                        None,
                    );
                    retained_dest.store_prefix(encoder, &mut plan.dest_passes);
                    (None, &commands[split..], &extents[split..])
                }
                PrefixUse::Paint => (plan.base_clear, commands, extents),
            };
            encode_ordered(
                &mut ordered,
                &mut scratch.encode_stack,
                &mut scratch.encode_layer_ready,
                encoder,
                Some(retained_dest),
                root_view,
                dest_physical,
                rest_clear,
                rest,
                rest_extents,
                &mut plan.dest_passes,
                plan.dest_damage,
            );
        }
    }

    if plan.routing == SurfaceRouting::Retained {
        let dest = target_res.dest.as_ref().expect("dest target");
        dest.blit(
            dest_pipelines,
            encoder,
            target,
            frame.blit_origin[0],
            frame.blit_origin[1],
            frame.viewport.physical_size,
            frame.viewport.clear.then_some(frame.surface_clear),
            plan.blit_damage,
            frame.options.alpha,
            Some(gpu_work),
            &mut plan.dest_passes,
        );
        if let PrefixUse::Store(split) = plan.prefix {
            target_res
                .dest
                .as_mut()
                .expect("dest target")
                .mark_prefix(split);
        }
    }
}

/// Stage 4: trim idle per-frame caches, publish GPU diagnostics/timings, and
/// commit the prepared batch and what the dest now holds into
/// [`TargetFrameCache`]. Returns what the target was left showing, for the
/// next frame painted onto the same pixels; `slot_revisions` is where every
/// host texture slot stood before this frame sampled any.
#[allow(clippy::too_many_arguments)]
pub(super) fn commit_frame_cache(
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    frame: &FrameParams,
    prepared: PreparedFrameBatch,
    resolved: ResolvedCustomNodes,
    plan: FrameExecutionPlan,
    slot_revisions: HashMap<TextureSlotName, u64>,
    encode_duration: Duration,
    gpu_work: &GpuWorkSink,
) -> Option<SurfaceCursor> {
    if let (Some(pipeline), Some(target)) = (core.backdrop.as_ref(), target_res.backdrop.as_mut()) {
        pipeline.finish_frame(target, &core.device, Some(gpu_work));
    }
    if !prepared.reused {
        core.url_cache.trim();
        core.quads
            .finish_frame(&mut target_res.quads, &core.url_cache);
        GpuTexturePipeline::trim(&mut target_res.host_textures);
    }
    for _ in 0..target_res.text.take_frame_gpu_allocations() {
        gpu_work.record_realloc();
    }
    core.last_gpu_work = Some(gpu_work.snapshot());
    core.last_gpu_timings = Some(GpuStageTimings {
        batch: prepared.batch_duration,
        gpu_upload: prepared.upload_duration,
        encode: encode_duration,
        submit: Duration::ZERO,
    });
    core.last_dest_pass_counts = Some(plan.dest_passes);
    // Read after the build: placing this batch's glyphs may have moved it.
    let resource_version = core.resource_version();
    if !prepared.reused && resolved.cacheable {
        let scratch = &mut core.encode_scratch;
        let slot = target_res
            .cache
            .prepared_batch
            .get_or_insert_with(|| PreparedBatch {
                key: frame.key,
                resource_version,
                resources: Vec::new(),
                renderers: Vec::new(),
                commands: Vec::new(),
                max_group_depth: 0,
                group_slots: Vec::new(),
                group_extents: Vec::new(),
                opaque_cover_quad: None,
                traits: Default::default(),
            });
        slot.key = frame.key;
        slot.resource_version = resource_version;
        slot.resources = resolved.resources;
        slot.renderers = resolved.renderers;
        std::mem::swap(&mut slot.commands, &mut scratch.commands);
        slot.max_group_depth = scratch.max_group_depth;
        std::mem::swap(&mut slot.group_slots, &mut scratch.group_slots);
        std::mem::swap(&mut slot.group_extents, &mut scratch.group_extents);
        slot.opaque_cover_quad = scratch.opaque_cover_quad;
        std::mem::swap(&mut slot.traits, &mut scratch.traits);
        target_res.cache.batch_stands = true;
    }
    // Pixels the GPU moves between frames are described by no cursor: what
    // comes after them is not their damage away.
    let cursor = (!frame.gpu_motion_live).then(|| {
        SurfaceCursor::new(
            frame.key,
            resource_version,
            slot_revisions,
            target_res.cache.lineage,
            frame.presentation_parameters,
        )
    });
    // A `Direct` frame does not paint `dest.color`, which is then a frame
    // behind the target.
    target_res.cache.dest = cursor
        .clone()
        .filter(|_| plan.routing == SurfaceRouting::Retained)
        .map(|cursor| DestHeld {
            cursor,
            scene_alone: !plan.has_external_pixels,
        });
    cursor
}

fn active_batch_view<'a>(
    core: &'a PainterCore,
    prepared_batch: Option<&'a PreparedBatch>,
    reused: bool,
) -> BatchView<'a> {
    if reused {
        prepared_batch.expect("checked reused above").view()
    } else {
        BatchView {
            commands: &core.encode_scratch.commands,
            max_group_depth: core.encode_scratch.max_group_depth,
            group_slots: &core.encode_scratch.group_slots,
            opaque_cover_quad: core.encode_scratch.opaque_cover_quad,
            traits: &core.encode_scratch.traits,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::frame_key::{SceneAt, SceneVersion, TargetConfig};
    use super::super::{ScenePresentationProfile, SubpixelOrder};
    use super::*;

    const DEST: [u32; 2] = [400, 300];

    fn viewport(clear: bool) -> ScenePaintViewport {
        ScenePaintViewport {
            logical_size: [400.0, 300.0],
            physical_size: DEST,
            scale_factor: 1.0,
            scene_origin: [0.0, 0.0],
            target_origin: [0.0, 0.0],
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear,
        }
    }

    fn key(instance: u64, text_aa: Option<SubpixelOrder>) -> FrameKey {
        FrameKey {
            config: TargetConfig::new(
                ScenePresentationProfile::sdr(nana_gpu::GpuTextureFormat::BGRA8_UNORM_SRGB),
                viewport(true),
                AlphaEncoding::Linear,
                text_aa,
            ),
            scene: SceneVersion {
                stream: 1,
                at: SceneAt::Counted {
                    drawn: instance,
                    presented: 0,
                },
                damage_rev: 0,
            },
        }
    }

    fn frame(clear: bool) -> FrameParams {
        FrameParams {
            viewport: viewport(clear),
            options: ScenePaintOptions::default(),
            presentation_parameters: ScenePresentationParameters::default(),
            scale: 1.0,
            dest_physical: DEST,
            blit_origin: [0.0, 0.0],
            origin: PaintOrigin::new([0.0, 0.0], 1.0),
            viewport_clip: LogicalRect::from_xywh(0.0, 0.0, 400.0, 300.0),
            corner_exponent: 2.0,
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear: wgpu::Color::RED,
            surface_clear: wgpu::Color::BLUE,
            key: key(1, None),
            motion_live: false,
            glyph_live: false,
            gpu_payload_live: false,
            gpu_motion_live: false,
        }
    }

    fn rect(x: u32, y: u32, width: u32, height: u32) -> PhysicalRect {
        PhysicalRect {
            x,
            y,
            width,
            height,
        }
    }

    /// A frame that could be painted straight onto its target and has a
    /// reason to be.
    fn direct_facts() -> RoutingFacts {
        RoutingFacts {
            keeps_prefix: false,
            reads_painted_pixels: false,
            identity_blit: true,
            owns_whole_target: true,
            uncacheable: true,
            streaming: false,
            small_retained_repaint: false,
        }
    }

    #[test]
    fn a_frame_goes_direct_only_when_it_can_and_a_kept_copy_would_not_pay() {
        assert_eq!(choose_routing(direct_facts()), SurfaceRouting::Direct);
        let streaming = RoutingFacts {
            uncacheable: false,
            streaming: true,
            ..direct_facts()
        };
        assert_eq!(choose_routing(streaming), SurfaceRouting::Direct);

        let retained = [
            RoutingFacts {
                keeps_prefix: true,
                ..direct_facts()
            },
            RoutingFacts {
                reads_painted_pixels: true,
                ..direct_facts()
            },
            RoutingFacts {
                identity_blit: false,
                ..direct_facts()
            },
            RoutingFacts {
                owns_whole_target: false,
                ..direct_facts()
            },
            // Nothing says the finished pixels are not worth keeping.
            RoutingFacts {
                uncacheable: false,
                ..direct_facts()
            },
            // A small repaint of the kept frame beats a whole one.
            RoutingFacts {
                small_retained_repaint: true,
                ..direct_facts()
            },
            RoutingFacts {
                small_retained_repaint: true,
                ..streaming
            },
        ];
        for facts in retained {
            assert_eq!(choose_routing(facts), SurfaceRouting::Retained, "{facts:?}");
        }
    }

    #[test]
    fn the_streak_counts_one_instance_under_a_moving_configuration() {
        let mut cache = TargetFrameCache::default();
        assert_eq!(cache.note_encoded_frame(&key(1, None)), 0);
        // The same instance, a different configuration each time.
        assert_eq!(
            cache.note_encoded_frame(&key(1, Some(SubpixelOrder::Rgb))),
            1
        );
        assert_eq!(cache.note_encoded_frame(&key(1, None)), 2);
        // The frame before, again.
        assert_eq!(cache.note_encoded_frame(&key(1, None)), 0);
        assert_eq!(
            cache.note_encoded_frame(&key(1, Some(SubpixelOrder::Rgb))),
            1
        );
        // New content.
        assert_eq!(cache.note_encoded_frame(&key(2, None)), 0);
        assert!(
            cache
                .last_encoded_key
                .is_some_and(|last| last.same_content(&key(2, None)))
        );
    }

    #[test]
    fn a_retained_base_is_a_prefix_or_a_frame_and_only_a_small_delta_is_small() {
        assert_eq!(RetainedBase::None.prefix(), None);
        assert_eq!(RetainedBase::None.small_delta(DEST), None);
        assert_eq!(RetainedBase::Prefix(3).prefix(), Some(3));
        assert_eq!(RetainedBase::Prefix(3).delta(), None);

        let small = rect(10, 10, 20, 20);
        let base = RetainedBase::Frame { delta: small };
        assert_eq!(base.prefix(), None);
        assert_eq!(base.small_delta(DEST), Some(small));
        let whole = RetainedBase::Frame {
            delta: damage::full_rect(DEST),
        };
        assert_eq!(whole.delta(), Some(damage::full_rect(DEST)));
        assert_eq!(whole.small_delta(DEST), None);
    }

    const RESOURCES: ResourceVersion = ResourceVersion {
        image: 0,
        text_placement: 0,
    };

    fn cursor_of(frame: &FrameParams, lineage: u64) -> SurfaceCursor {
        SurfaceCursor::new(
            frame.key,
            RESOURCES,
            HashMap::new(),
            lineage,
            frame.presentation_parameters,
        )
    }

    #[test]
    fn kept_pixels_are_no_base_while_the_gpu_moves_them_or_the_scene_is_inset() {
        let still = frame(true);
        let cursor = cursor_of(&still, 5);
        let mut moving = frame(true);
        moving.gpu_motion_live = true;
        let mut inset = frame(true);
        inset.blit_origin = [4.0, 0.0];
        for kind in [SurfaceKind::Dest, SurfaceKind::Target] {
            assert!(continues(&cursor, kind, &still, RESOURCES, 5));
            // Something cut the target's pixel lineage since.
            assert!(!continues(&cursor, kind, &still, RESOURCES, 6));
            assert!(!continues(&cursor, kind, &moving, RESOURCES, 5));
            assert!(!continues(&cursor, kind, &inset, RESOURCES, 5));
        }
    }

    #[test]
    fn invalidated_pixels_end_every_cursor_of_the_target() {
        let mut cache = TargetFrameCache::default();
        let other = TargetFrameCache::default();
        assert_ne!(cache.lineage, other.lineage);

        let frame = frame(true);
        let cursor = cursor_of(&frame, cache.lineage);
        cache.dest = Some(DestHeld {
            cursor: cursor.clone(),
            scene_alone: true,
        });
        assert!(continues(
            &cursor,
            SurfaceKind::Target,
            &frame,
            RESOURCES,
            cache.lineage
        ));
        cache.invalidate_pixels();
        assert!(cache.dest.is_none());
        assert!(!continues(
            &cursor,
            SurfaceKind::Target,
            &frame,
            RESOURCES,
            cache.lineage
        ));
    }

    #[test]
    fn a_retained_frame_repaints_what_the_dest_lacks_and_blits_what_the_target_does() {
        let frame = frame(true);
        let small = rect(10, 10, 20, 20);
        let wider = rect(0, 0, 100, 100);
        let whole = damage::full_rect(DEST);
        let lacks = |known, spread| Some(TargetDelta { known, spread });
        let dest_lacks = |delta| RetainedBase::Frame { delta };

        // No frame in the dest to repaint onto: everything is written.
        for base in [RetainedBase::None, RetainedBase::Prefix(2)] {
            assert_eq!(
                retained_damage(&frame, base, lacks(wider, Some(wider))),
                (None, None)
            );
        }
        // Nothing known of the target: only the dest is spared.
        assert_eq!(
            retained_damage(&frame, dest_lacks(small), None),
            (Some(small), None)
        );
        assert_eq!(
            retained_damage(&frame, dest_lacks(whole), None),
            (None, None)
        );
        // A target some frames behind the dest takes more than the dest
        // repaints.
        assert_eq!(
            retained_damage(&frame, dest_lacks(small), lacks(wider, Some(wider))),
            (Some(small), Some(wider))
        );
        // The dest already shows the frame: it repaints what the target
        // takes, as an empty repaint is none.
        assert_eq!(
            retained_damage(
                &frame,
                dest_lacks(damage::EMPTY_RECT),
                lacks(wider, Some(wider))
            ),
            (Some(wider), Some(wider))
        );
        // A rect a caller named, which a backdrop spread past: the target
        // is written whole.
        assert_eq!(
            retained_damage(
                &frame,
                dest_lacks(damage::EMPTY_RECT),
                lacks(small, Some(wider))
            ),
            (Some(wider), None)
        );
        assert_eq!(
            retained_damage(&frame, dest_lacks(small), lacks(small, Some(wider))),
            (Some(small), None)
        );
        // A rect that does not cover what the dest repaints is not trusted.
        assert_eq!(
            retained_damage(&frame, dest_lacks(wider), lacks(small, Some(small))),
            (Some(wider), None)
        );
        // What the target lacks cannot be repainted alone.
        assert_eq!(
            retained_damage(&frame, dest_lacks(small), lacks(wider, None)),
            (Some(small), None)
        );
        assert_eq!(
            retained_damage(&frame, dest_lacks(damage::EMPTY_RECT), lacks(wider, None)),
            (None, None)
        );
    }

    #[test]
    fn a_plan_reports_the_part_of_the_target_it_wrote() {
        let small = rect(10, 10, 20, 20);
        let wider = rect(0, 0, 100, 100);
        let plan = |routing, dest_damage, blit_damage, target_known| FrameExecutionPlan {
            routing,
            has_external_pixels: false,
            prefix: PrefixUse::Paint,
            dest_damage,
            blit_damage,
            target_known,
            base_clear: None,
            clear_rect_color: None,
            dest_passes: DestPassCounts::default(),
        };
        // Painted straight onto the target, the repaint is what was written.
        let direct = plan(SurfaceRouting::Direct, Some(small), None, true);
        assert_eq!(direct.target_damage(), Some(small));
        assert!(direct.outcome().used_partial_damage && direct.outcome().used_direct_routing);
        // Through the dest, the blit is.
        let retained = plan(SurfaceRouting::Retained, Some(small), Some(wider), true);
        assert_eq!(retained.target_damage(), Some(wider));
        assert!(retained.outcome().used_partial_damage);
        let whole_blit = plan(SurfaceRouting::Retained, Some(small), None, true);
        assert_eq!(whole_blit.target_damage(), None);
        assert!(!whole_blit.outcome().used_partial_damage);
        // With nothing known of the target it is written whole; the frame
        // is still partial for what it spared the dest.
        let unknown = plan(SurfaceRouting::Retained, Some(small), None, false);
        assert_eq!(unknown.target_damage(), None);
        assert!(unknown.outcome().used_partial_damage);
        assert!(
            !plan(SurfaceRouting::Retained, None, None, false)
                .outcome()
                .used_partial_damage
        );
    }

    fn base_clear(
        frame: &FrameParams,
        cover: Option<OpaqueCoverQuad>,
        routing: SurfaceRouting,
        prefix: PrefixUse,
        dest_damage: Option<PhysicalRect>,
        float_working_target: bool,
    ) -> (Option<BaseClearAction>, Option<[f32; 4]>) {
        let traits = BatchTraits::default();
        let batch = BatchView {
            commands: &[],
            max_group_depth: 0,
            group_slots: &[],
            opaque_cover_quad: cover,
            traits: &traits,
        };
        choose_base_clear(
            frame,
            batch,
            routing,
            prefix,
            dest_damage,
            float_working_target,
        )
    }

    #[test]
    fn a_frame_with_its_base_already_there_clears_nothing() {
        use SurfaceRouting::{Direct, Retained};
        let restored = base_clear(
            &frame(true),
            None,
            Retained,
            PrefixUse::Restore(2),
            None,
            false,
        );
        assert_eq!(restored, (None, None));
        // A target that keeps its pixels is the base of a direct frame; the
        // dest composited over it starts transparent.
        let kept = frame(false);
        assert_eq!(
            base_clear(&kept, None, Direct, PrefixUse::Paint, None, false),
            (None, None)
        );
        assert_eq!(
            base_clear(&kept, None, Retained, PrefixUse::Paint, None, false),
            (
                Some(BaseClearAction::Clear {
                    color: wgpu::Color::TRANSPARENT
                }),
                None
            )
        );
    }

    #[test]
    fn a_clearing_frame_clears_to_the_colour_of_where_it_paints() {
        use SurfaceRouting::{Direct, Retained};
        let frame = frame(true);
        assert_eq!(
            base_clear(&frame, None, Direct, PrefixUse::Paint, None, false),
            (
                Some(BaseClearAction::Clear {
                    color: wgpu::Color::BLUE
                }),
                None
            )
        );
        // Only a partial repaint needs the colour as a drawn rect.
        let damage = rect(10, 10, 20, 20);
        assert_eq!(
            base_clear(
                &frame,
                None,
                Retained,
                PrefixUse::Store(2),
                Some(damage),
                false
            ),
            (
                Some(BaseClearAction::Clear {
                    color: wgpu::Color::RED
                }),
                Some([1.0, 0.0, 0.0, 1.0])
            )
        );
    }

    #[test]
    fn an_opaque_first_quad_over_the_repainted_region_becomes_the_clear() {
        use SurfaceRouting::Retained;
        let frame = frame(true);
        let cover = |covered_rect, linear_color| OpaqueCoverQuad {
            covered_rect,
            linear_color,
            quad_index: 7,
        };
        let grey = [0.5, 0.5, 0.5, 1.0];
        let folded = Some(BaseClearAction::FoldFirstQuad {
            color: wgpu::Color {
                r: 0.5,
                g: 0.5,
                b: 0.5,
                a: 1.0,
            },
            skip_quad_index: 7,
        });
        let whole = cover(damage::full_rect(DEST), grey);
        assert_eq!(
            base_clear(&frame, Some(whole), Retained, PrefixUse::Paint, None, false),
            (folded, None)
        );
        // A quad over part of the dest covers a repaint inside it, and
        // nothing wider.
        let part = cover(rect(0, 0, 100, 100), grey);
        let inside = rect(10, 10, 20, 20);
        assert_eq!(
            base_clear(
                &frame,
                Some(part),
                Retained,
                PrefixUse::Paint,
                Some(inside),
                false
            ),
            (folded, Some(grey))
        );
        let plain = Some(BaseClearAction::Clear {
            color: wgpu::Color::RED,
        });
        assert_eq!(
            base_clear(&frame, Some(part), Retained, PrefixUse::Paint, None, false).0,
            plain
        );
        let outside = rect(90, 90, 20, 20);
        assert_eq!(
            base_clear(
                &frame,
                Some(part),
                Retained,
                PrefixUse::Paint,
                Some(outside),
                false
            )
            .0,
            plain
        );
        // A colour a unorm target would clamp folds only into a float one.
        let bright = cover(damage::full_rect(DEST), [1.5, 0.5, 0.5, 1.0]);
        assert_eq!(
            base_clear(
                &frame,
                Some(bright),
                Retained,
                PrefixUse::Paint,
                None,
                false
            )
            .0,
            plain
        );
        assert!(matches!(
            base_clear(&frame, Some(bright), Retained, PrefixUse::Paint, None, true).0,
            Some(BaseClearAction::FoldFirstQuad { .. })
        ));
    }
}
