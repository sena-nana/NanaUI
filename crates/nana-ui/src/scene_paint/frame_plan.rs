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

use std::collections::HashMap;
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
use super::icon;
use super::mesh::StrokeStyle;
use super::text;
use super::validate::{ResolvedCustomNodes, ScenePaintError};
use super::{
    AlphaEncoding, BLACK, BatchView, DrawCommand, EncodeOrdered, OpaqueCoverQuad, PainterCore,
    PrefixUse, PreparedBatch, ScenePaintOptions, ScenePaintViewport, ScenePresentationColorSpace,
    ScenePresentationParameters, TargetResources, clear_color_is_extended, clip_dests_cutting,
    clip_dests_into, custom_paint_bounds, encode_ordered, explicit_text_color, group_extents_into,
    mesh_affine, pack_paint_color, painted_bounds, placed_points, polyline_bounds, push_icon,
    push_mesh_draw, push_path_draw, push_quad, push_text_run, quad_painted_bounds,
    quad_paints_nothing, rect_meets_target, sync_opacity_groups, wrap_drawn_with_clip_dests,
};
use crate::gpu_view::{contains_physical, intersect_physical, union_physical};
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

/// What `dest.color` holds, as the base for incremental partial-damage
/// repaint: the frame it was painted for, the resources its draws named, and
/// each host texture slot's revision then.
pub(super) struct RetainedDestState {
    pub(super) key: FrameKey,
    pub(super) resource_version: ResourceVersion,
    pub(super) slot_revisions: HashMap<TextureSlotName, u64>,
}

/// Pre-paint incremental damage query cached by [`super::SceneWgpuPainter::frame_damage_for_scene`]
/// so [`plan_frame_execution`] does not repeat `compute_raw_incremental_damage`
/// or `propagate_backdrop_damage` in the same frame.
pub(super) struct CachedFrameDamage {
    /// The frame the query was answered for, under the cached batch's own
    /// paint options.
    pub(super) key: FrameKey,
    pub(super) resource_version: ResourceVersion,
    pub(super) after_scene_rev: u64,
    pub(super) after_slot_revs: HashMap<TextureSlotName, u64>,
    pub(super) observed_slots: Vec<(TextureSlotName, u64)>,
    pub(super) scene_phys: Option<PhysicalRect>,
    pub(super) raw_damage: Option<PhysicalRect>,
}

/// Per-target cached batch, rendered dest keys, and streaming-frame streak.
#[derive(Default)]
pub(super) struct TargetFrameCache {
    pub(super) prepared_batch: Option<PreparedBatch>,
    /// The frame whose finished pixels `dest.color` holds and may be blitted
    /// again as they are.
    pub(super) painted: Option<FrameKey>,
    pub(super) retained_dest: Option<RetainedDestState>,
    pub(super) cached_frame_damage: Option<CachedFrameDamage>,
    pub(super) last_encoded_key: Option<FrameKey>,
    pub(super) changing_frame_streak: u8,
}

impl TargetFrameCache {
    /// Drop cached rendered pixels and routing streak while keeping the
    /// prepared CPU draw batch.
    pub(super) fn invalidate_pixels(&mut self) {
        self.painted = None;
        self.retained_dest = None;
        self.cached_frame_damage = None;
        self.last_encoded_key = None;
        self.changing_frame_streak = 0;
    }

    /// Drop both cached rendered pixels and the prepared CPU draw batch.
    pub(super) fn invalidate_all(&mut self) {
        self.invalidate_pixels();
        self.prepared_batch = None;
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
    /// preserved `target` in `Retained` mode. Always `None` when
    /// `options.damage` is `None`.
    pub(super) blit_damage: Option<PhysicalRect>,
    pub(super) base_clear: Option<BaseClearAction>,
    pub(super) clear_rect_color: Option<[f32; 4]>,
    pub(super) dest_passes: DestPassCounts,
}

impl FrameExecutionPlan {
    pub(super) fn outcome(&self, frame: &FrameParams) -> super::PaintOutcome {
        let used_partial_damage = if frame.options.damage.is_some() {
            match self.routing {
                SurfaceRouting::Direct => self.dest_damage.is_some(),
                SurfaceRouting::Retained => self.blit_damage.is_some(),
            }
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

/// Fast path for stationary frames whose retained dest already matches `frame`.
///
/// Returns `Some(used_partial_damage)` when the cached dest was blitted, or
/// `None` when a normal prepare/encode pass is needed.
#[allow(clippy::too_many_arguments)]
pub(super) fn try_blit_cached_dest(
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    frame: &FrameParams,
    gpu_work: &GpuWorkSink,
) -> Option<bool> {
    if frame.gpu_motion_live
        || !target_res
            .cache
            .painted
            .is_some_and(|painted| painted.same_content(&frame.key))
    {
        return None;
    }
    let Some(dest) = target_res.dest.as_mut() else {
        return None;
    };
    let Some(dest_pipelines) = core.dest_pipelines.as_ref() else {
        return None;
    };
    if !dest.has_color()
        || !dest.is_compatible_with(
            dest_pipelines,
            frame.dest_physical[0],
            frame.dest_physical[1],
        )
        || !dest.is_layout_compatible(dest_pipelines)
    {
        return None;
    }
    target_res.cache.last_encoded_key = Some(frame.key);
    target_res.cache.changing_frame_streak = 0;
    dest.release_prefix();
    if target_res
        .cache
        .prepared_batch
        .as_ref()
        .is_none_or(|batch| batch.max_group_depth == 0)
        && let Some(dest_pipelines) = core.dest_pipelines.as_ref()
    {
        dest.trim_idle_groups(dest_pipelines, &core.device, 0, 0, false, Some(gpu_work));
    }
    if !BackdropPipeline::needs_backdrop(&target_res.backdrop) {
        core.backdrop
            .finish_frame(&mut target_res.backdrop, &core.device, Some(gpu_work));
    }
    dest.set_presentation_parameters(&core.queue, frame.presentation_parameters, Some(gpu_work));
    let blit_damage = frame.options.damage.and_then(|dmg| {
        if !frame.viewport.clear || !frame.fills_target() {
            return None;
        }
        let clamped = intersect_physical(dmg, damage::full_rect(frame.viewport.physical_size));
        damage::fits_partial_damage_area(clamped, frame.viewport.physical_size).then_some(clamped)
    });
    let encode_started = Instant::now();
    let mut dest_passes = DestPassCounts::default();
    let dest_pipelines = core.dest_pipelines.as_ref().expect("dest pipelines");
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
    Some(blit_damage.is_some())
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

    let scratch = &mut core.encode_scratch;
    let scale = frame.scale;
    let dest_physical = frame.dest_physical;
    let origin = frame.origin;
    let viewport_clip = frame.viewport_clip;
    let corner_exponent = frame.corner_exponent;
    let viewport = frame.viewport;
    let clear = frame.clear;

    let batch_started = Instant::now();
    core.url_cache.begin_frame();
    target_res.natural_sizes.begin_pass();
    target_res.quads.begin_frame(scale);
    target_res.painted_demand.begin();
    target_res.meshes.begin_frame();
    icon::IconPipeline::begin_frame(&mut target_res.icons, dest_physical);
    core.text.begin_frame(&mut target_res.text, dest_physical);
    BackdropPipeline::begin_frame(&mut target_res.backdrop);
    #[cfg(feature = "charts")]
    target_res.charts.begin_frame();
    target_res.quads.set_corner_exponent(corner_exponent);
    target_res.meshes.set_corner_exponent(corner_exponent);
    target_res.text.set_corner_exponent(corner_exponent);
    core.host_textures.set_corner_exponent(corner_exponent);

    scratch.begin_build();
    let mut group_depth = 0usize;
    let mut group_slots = 0u32;
    // A clipped painter layer wholly outside the target, skipped
    // with everything in it: its node and how deep in it we are.
    // Culling cannot drop the pair itself, as its contents are
    // bounded by the layer's clip, not by their own bounds.
    let mut skipped_layer: Option<(nana_ui_runtime::StableNodeId, usize)> = None;
    let whole_dest = PhysicalRect {
        x: 0,
        y: 0,
        width: dest_physical[0],
        height: dest_physical[1],
    };
    // Scissors/text clips round to physical pixels. Include their
    // possible edge coverage even at fractional origins/low DPI.
    let edge_padding = 1.0 / scale;
    let operations = scene
        .visible_operations(nana_ui_scene::SceneRect {
            x: viewport.scene_origin[0] - edge_padding,
            y: viewport.scene_origin[1] - edge_padding,
            width: viewport.logical_size[0] + edge_padding * 2.0,
            height: viewport.logical_size[1] + edge_padding * 2.0,
        })
        .map_err(|error| ScenePaintError::InvalidRenderGraph(error.to_string()))?;
    for operation in operations.iter() {
        let id = match operation {
            RenderOperation::PrepareExternal(_) => continue,
            RenderOperation::Draw(id) | RenderOperation::InvokeCustom(id) => *id,
        };
        let Some(primitive) = scene.draw_primitive(id) else {
            continue;
        };
        if let Some((node, depth)) = &mut skipped_layer {
            if *node == primitive.node {
                match primitive.kind {
                    ScenePrimitiveKind::LayerBegin { .. } => *depth += 1,
                    ScenePrimitiveKind::LayerEnd { .. } => {
                        *depth -= 1;
                        if *depth == 0 {
                            skipped_layer = None;
                        }
                    }
                    _ => {}
                }
                continue;
            }
            skipped_layer = None;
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
        target_res
            .meshes
            .set_motion(encode.motion_ids, encode.transform_origin);
        core.text
            .set_motion(encode.motion_ids, encode.transform_origin);
        // A layer never outlives the node that opened it.
        if scratch
            .painter_layers
            .last()
            .is_some_and(|node| *node != primitive.node)
        {
            scratch.batching.close_all();
            while scratch.painter_layers.pop().is_some() {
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
            &scene.primitive_opacity_groups(primitive.primitive),
            scene,
            origin,
            scale,
        ) {
            scratch.batching.close_all();
        }
        target_res.quads.set_filtering_groups(
            scratch
                .group_stack
                .iter()
                .filter(|group| !group.filter.is_identity() || group.filter_motion_id != 0)
                .count(),
        );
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
                    Some(nana_ui_core::MaskKind::Luminance) => super::dest::LUMINANCE_MASK_BLEND,
                };
                scratch.group_slots.push(GroupSlot::dest(
                    *layer_opacity,
                    [1.0, 1.0, 1.0],
                    0.0,
                    0.0,
                    blend_index,
                    frag,
                ));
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
                let painted = quad_painted_bounds(
                    bounds,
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
                    bounds,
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
                        let bidx = BackdropPipeline::push(
                            &mut target_res.backdrop,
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
                    let first_root_quad = group_depth == 0
                        && scratch.commands.is_empty()
                        && scratch.clip_dests.is_empty()
                        && vertex_clip == FragmentClip::PASS
                        && frag_clip == FragmentClip::PASS
                        && encode.motion_ids == (0, 0)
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
                                .clamp(0.0, max_w) as u32;
                            let py1 = ((pos_y + bounds.height) * scale + 1e-4)
                                .floor()
                                .clamp(0.0, max_h) as u32;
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
                            let bidx = BackdropPipeline::push(
                                &mut target_res.backdrop,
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
                size,
                weight,
                family,
                line_height,
                wrap,
                ellipsis,
                max_lines,
                shaping,
                horizontal_alignment,
                vertical_alignment,
                spans,
                letter_spacing,
                text_shadow,
                underline: _,
                line_through: _,
                font_features,
                italic,
                wrap_break,
                opentype,
                layout,
                rich,
                presentation,
            } => {
                let node = primitive.node.get();
                let slot = id.slot;
                let mut pass = 0u32;
                let opaque_backdrop = group_depth == 0;
                core.text.set_effects(rich.as_ref(), *text_shadow);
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
                            bounds,
                            clip,
                            scale,
                            content,
                            color_override.or(color.map(nana_ui_core::PaintColor::to_srgb)),
                            *size,
                            *weight,
                            family.as_deref(),
                            *line_height,
                            *wrap,
                            *wrap_break,
                            *italic,
                            *ellipsis,
                            *max_lines,
                            *shaping,
                            *horizontal_alignment,
                            *vertical_alignment,
                            spans,
                            *letter_spacing,
                            font_features,
                            opentype,
                            affine,
                            persp,
                            frag_clip,
                            opacity,
                            extra_offset,
                            text::EntryKey { node, slot, pass },
                            primitive.revision,
                            layout.as_ref(),
                            opaque_backdrop,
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
                let no_shadow: Option<nana_ui_runtime::scene_contract::ComponentElevation> = None;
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
                        border_color.map(nana_ui_core::PaintColor::srgb),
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
                        nana_ui_core::PaintColor::srgb(color.unwrap_or([0.0, 0.0, 0.0, 1.0])),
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
                    *color,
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
            ScenePrimitiveKind::Custom {
                node: custom,
                mask,
                corner_radius,
            } => {
                let handled_builtin = {
                    #[cfg(feature = "charts")]
                    if custom.renderer.as_ref() == nana_ui_runtime::scene_contract::CHART_RENDERER {
                        if let Some(payload) = custom
                            .payload
                            .as_ref()
                            .and_then(|p| p.downcast_ref::<nana_ui_charts::ChartGpuPayload>())
                        {
                            let chart_origin = [
                                primitive.origin[0] + payload.origin[0],
                                primitive.origin[1] + payload.origin[1],
                            ];
                            let pipeline = match core.charts.as_mut() {
                                Some(pipeline) => pipeline,
                                None => {
                                    let built = super::chart::ChartPipeline::try_new(
                                        &core.device,
                                        core.format,
                                        core.quads.motion_layout(),
                                        Some(core.gpu.policy()),
                                    )?;
                                    core.charts.insert(built)
                                }
                            };
                            let chart_affine = mesh_affine(affine, persp);
                            if let Some(slot) = target_res.charts.push(
                                pipeline,
                                &core.device,
                                &core.queue,
                                primitive.id,
                                super::chart::ChartPlacement {
                                    marks: &payload.marks,
                                    origin: chart_origin,
                                    hover: &payload.hover,
                                    affine: chart_affine,
                                    opacity,
                                    clip: frag_clip,
                                    viewport_scale: scale,
                                },
                                corner_exponent,
                                dest_physical,
                                Some(gpu_work),
                            ) {
                                let drawn =
                                    payload.marks.extent.map_or(bounds, |[x0, y0, x1, y1]| {
                                        LogicalRect::from_xywh(
                                            chart_origin[0] + x0,
                                            chart_origin[1] + y0,
                                            x1 - x0,
                                            y1 - y0,
                                        )
                                    });
                                let painted = painted_bounds(
                                    drawn,
                                    payload.hover.growth + 2.0,
                                    chart_affine,
                                    [0.0, 0.0],
                                    scale,
                                    scissor,
                                );
                                for draw in 0..target_res.charts.draw_count(slot) {
                                    scratch.batching.open(scratch.commands.len(), painted);
                                    scratch.commands.push(DrawCommand::Chart {
                                        slot,
                                        draw,
                                        scissor,
                                    });
                                }
                            }
                        }
                        true
                    } else {
                        false
                    }
                    #[cfg(not(feature = "charts"))]
                    {
                        false
                    }
                };
                if handled_builtin {
                    // Built-in inline GPU payload already emitted into batch.
                } else if custom.renderer.as_ref() == "nana.host-texture" {
                    let Some(binding) =
                        host_textures.and_then(|registry| registry.get(custom.resource.as_ref()))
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
                        custom.fit,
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
                        custom.checkerboard,
                        custom.zoom,
                        custom.sampling,
                        clear_premul,
                    );
                    target_res
                        .painted_demand
                        .note(&custom.resource, prepared.painted);
                    scratch.commands.push(DrawCommand::HostTexture(prepared));
                } else if let Some(renderer) =
                    gpu_renderers.and_then(|registry| registry.get(custom.renderer.as_ref()))
                {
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
                } else if custom.payload.is_some() {
                    return Err(ScenePaintError::UnsupportedCustomRenderer(primitive.id));
                } else {
                    continue;
                }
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
    if !scratch.painter_layers.is_empty() {
        scratch.batching.close_all();
        while scratch.painter_layers.pop().is_some() {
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
        &[],
        scene,
        origin,
        scale,
    ) {
        scratch.batching.close_all();
    }
    core.text.flush_runs(&mut target_res.text);
    #[cfg(feature = "charts")]
    target_res.charts.finish_frame();
    target_res.painted_demand.commit(host_textures);
    core.url_cache.commit_demand(target_res.painted_demand.id());
    target_res.natural_sizes.end_pass();
    let batch_duration = batch_started.elapsed();

    let upload_started = Instant::now();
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
    BackdropPipeline::upload(
        &mut target_res.backdrop,
        &core.device,
        &core.queue,
        dest_physical,
        corner_exponent,
        Some(gpu_work),
    );
    let upload_duration = upload_started.elapsed();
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

    Ok(PreparedFrameBatch {
        reused: false,
        batch_duration,
        upload_duration,
    })
}

/// A scene re-presented this many frames running, as compositor motion does
/// by moving its presentation epoch each tick, is painted straight onto a
/// target that can take it: a kept copy of pixels the next frame replaces
/// costs a blit and saves nothing.
const DIRECT_STREAK_THRESHOLD: u8 = 2;

impl TargetFrameCache {
    /// Count the frame being planned and return the length of the run it
    /// extends: frames in a row that showed one scene instance under a
    /// presentation epoch or configuration that kept moving. A repeat of the
    /// last frame ends the run, and so does a new instance.
    fn note_encoded_frame(&mut self, key: &FrameKey) -> u8 {
        self.changing_frame_streak = match self.last_encoded_key {
            Some(prev) if prev.same_content(key) => 0,
            Some(prev) if prev.scene.instance == key.scene.instance => {
                self.changing_frame_streak.saturating_add(1)
            }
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

/// The pre-paint damage query a frame can lean on, with whether its answer
/// was worked out from the very batch and slot contents this frame paints.
#[derive(Clone, Copy)]
struct DamageQuery<'a> {
    cached: Option<&'a CachedFrameDamage>,
    current: bool,
}

impl<'a> DamageQuery<'a> {
    fn new(
        cached: Option<&'a CachedFrameDamage>,
        frame: &FrameParams,
        reused: bool,
        resource_version: ResourceVersion,
        host_textures: Option<&HostTextureRegistry>,
    ) -> Self {
        // The query was answered from the batch this frame reuses, so its
        // key carries this frame's own paint options.
        let current = reused
            && cached.is_some_and(|cached| {
                cached.key.same_revision(&frame.key)
                    && cached.resource_version == resource_version
                    && damage::host_texture_slots_unchanged(host_textures, &cached.observed_slots)
            });
        Self { cached, current }
    }

    /// The query already validated exactly `rect` against this frame's
    /// commands and backdrops.
    fn validated(&self, rect: PhysicalRect) -> bool {
        self.current
            && self
                .cached
                .is_some_and(|cached| cached.raw_damage == Some(rect))
    }
}

/// What the dest holds that this frame can repaint onto.
#[allow(clippy::too_many_arguments)]
fn retained_base(
    core: &PainterCore,
    target_res: &TargetResources,
    scene: &UiScene,
    host_textures: Option<&HostTextureRegistry>,
    frame: &FrameParams,
    batch: BatchView<'_>,
    query: DamageQuery<'_>,
    resource_version: ResourceVersion,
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
    let dest_holds_frame = !frame.gpu_motion_live
        && frame.fills_target()
        && target_res.dest.as_ref().is_some_and(|dest| {
            dest.has_color()
                && core.dest_pipelines.as_ref().is_some_and(|pipelines| {
                    dest.is_compatible_with(
                        pipelines,
                        frame.dest_physical[0],
                        frame.dest_physical[1],
                    )
                })
        });
    let Some(retained) = target_res.cache.retained_dest.as_ref().filter(|retained| {
        dest_holds_frame
            && retained.key.same_stream(&frame.key)
            && retained.resource_version == resource_version
    }) else {
        return RetainedBase::None;
    };

    let exact = query.cached.filter(|cached| {
        query.current
            && cached.after_scene_rev == retained.key.scene.damage_rev
            && cached.after_slot_revs == retained.slot_revisions
    });
    let delta = if let Some(cached) = exact {
        cached.raw_damage
    } else if let Some(cached) = query.cached.filter(|cached| {
        // All `scene_phys` depends on: the stream's damage between the two
        // revisions, mapped through this viewport onto this dest.
        cached.key.scene.stream == retained.key.scene.stream
            && cached.key.scene.damage_rev == frame.key.scene.damage_rev
            && cached.key.config.viewport == frame.viewport
            && cached.key.config.size == frame.dest_physical
            && cached.after_scene_rev == retained.key.scene.damage_rev
    }) {
        cached.scene_phys.and_then(|scene_phys| {
            damage::compute_raw_incremental_damage_from_scene_phys(
                scene_phys,
                frame.viewport.clear,
                frame.dest_physical,
                batch,
                &target_res.backdrop,
                host_textures,
                &retained.slot_revisions,
                None,
            )
        })
    } else {
        damage::compute_raw_incremental_damage(
            scene,
            retained.key.scene.stream,
            retained.key.scene.damage_rev,
            frame.viewport,
            frame.dest_physical,
            batch,
            &target_res.backdrop,
            host_textures,
            &retained.slot_revisions,
        )
    };
    delta.map_or(RetainedBase::None, |delta| RetainedBase::Frame { delta })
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
    /// The caller tracks no target damage and the dest needs only a small
    /// repaint: cheaper than a whole frame onto the target.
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

/// The rect a frame painted straight onto its target may be scissored to.
fn direct_damage(
    frame: &FrameParams,
    traits: &BatchTraits,
    backdrop: &BackdropPipelineTarget,
    query: DamageQuery<'_>,
) -> Option<PhysicalRect> {
    let requested = frame.options.damage?;
    let clamped = intersect_physical(requested, damage::full_rect(frame.dest_physical));
    if query.validated(requested) {
        return (requested == clamped
            && damage::fits_partial_damage_area(clamped, frame.dest_physical))
        .then_some(clamped);
    }
    damage::resolve_active_damage(
        Some(requested),
        traits,
        backdrop,
        frame.dest_physical,
        frame.viewport.clear,
    )
    // The caller recorded `requested` as what this frame changes on its
    // target before painting. Damage that spread through a backdrop past it
    // cannot be honoured, so the frame repaints in full and says so.
    .filter(|&spread| contains_physical(clamped, spread))
}

/// The rects a retained frame repaints in the dest and then blits onto its
/// target, given the frame the dest already holds.
fn retained_damage(
    frame: &FrameParams,
    traits: &BatchTraits,
    backdrop: &BackdropPipelineTarget,
    base: RetainedBase,
    query: DamageQuery<'_>,
) -> (Option<PhysicalRect>, Option<PhysicalRect>) {
    let Some(delta) = base.delta() else {
        return (None, None);
    };
    let Some(requested) = frame.options.damage else {
        // The target is repainted whole; only the dest is spared.
        return (base.small_delta(frame.dest_physical), None);
    };
    let clamped = intersect_physical(requested, damage::full_rect(frame.dest_physical));
    if damage::is_empty_rect(delta) {
        // The dest already shows this frame. The target does not: what the
        // caller asks for still has to pass the commands and spread through
        // the backdrops before it is repainted and blitted alone.
        let dest_damage = if query.validated(requested) {
            (requested == clamped && damage::fits_partial_damage_area(clamped, frame.dest_physical))
                .then_some(clamped)
        } else {
            damage::resolve_active_damage(
                Some(requested),
                traits,
                backdrop,
                frame.dest_physical,
                frame.viewport.clear,
            )
        };
        let blit_damage = dest_damage.filter(|&dest| contains_physical(clamped, dest));
        return (dest_damage, blit_damage);
    }
    // `delta` already passed the commands and spread through the backdrops
    // when it was worked out.
    let dest_damage = base.small_delta(frame.dest_physical);
    let blit_damage = dest_damage
        .filter(|&dest| contains_physical(clamped, dest))
        .and_then(|dest| {
            if contains_physical(dest, clamped) {
                Some(dest)
            } else {
                damage::propagate_backdrop_damage(
                    union_physical(dest, requested),
                    traits,
                    backdrop,
                    frame.dest_physical,
                )
                .filter(|&blit| {
                    damage::fits_partial_damage_area(blit, frame.dest_physical)
                        && contains_physical(clamped, blit)
                })
            }
        });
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
    reused: bool,
    gpu_work: &GpuWorkSink,
) -> Result<FrameExecutionPlan, ScenePaintError> {
    let streaming = target_res.cache.note_encoded_frame(&frame.key) >= DIRECT_STREAK_THRESHOLD;
    let cached_damage = target_res.cache.cached_frame_damage.take();

    let batch = active_batch_view(core, target_res.cache.prepared_batch.as_ref(), reused);
    let traits = batch.traits;
    let resource_version = core.resource_version();
    let query = DamageQuery::new(
        cached_damage.as_ref(),
        frame,
        reused,
        resource_version,
        host_textures,
    );
    let base = retained_base(
        core,
        target_res,
        scene,
        host_textures,
        frame,
        batch,
        query,
        resource_version,
    );

    let target_format = __framework::format_to_wgpu(core.presentation.target_format);
    let target_extent = target.texture().size();
    let routing = choose_routing(RoutingFacts {
        keeps_prefix: base.prefix().is_some(),
        reads_painted_pixels: BackdropPipeline::needs_backdrop(&target_res.backdrop)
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
        small_retained_repaint: frame.options.damage.is_none()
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

    let (dest_damage, blit_damage) = match routing {
        SurfaceRouting::Direct => (
            direct_damage(frame, traits, &target_res.backdrop, query),
            None,
        ),
        SurfaceRouting::Retained => {
            retained_damage(frame, traits, &target_res.backdrop, base, query)
        }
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
    let (commands, max_group_depth, group_extents) = if reused {
        let cached = target_res
            .cache
            .prepared_batch
            .as_ref()
            .expect("checked reused above");
        (
            cached.commands.as_slice(),
            cached.max_group_depth,
            cached.group_extents.as_slice(),
        )
    } else {
        (
            scratch.commands.as_slice(),
            scratch.max_group_depth,
            scratch.group_extents.as_slice(),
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
        #[cfg(feature = "charts")]
        charts: core.charts.as_ref(),
        #[cfg(feature = "charts")]
        chart_target: &target_res.charts,
        icons: &core.icons,
        icon_target: &target_res.icons,
        text: &core.text,
        text_target: &target_res.text,
        host_textures: &core.host_textures,
        host_texture_target: &target_res.host_textures,
        dest_pipelines,
        clear_rect_target: &target_res.clear_rect,
        backdrop: &core.backdrop,
        backdrop_target: &mut target_res.backdrop,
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
                &mut plan.dest_passes,
                plan.dest_damage,
            );
        }
        SurfaceRouting::Retained => {
            let retained_dest = dest.expect("dest target");
            let (rest_clear, rest) = match plan.prefix {
                PrefixUse::Restore(split) => {
                    retained_dest.restore_prefix(encoder, &mut plan.dest_passes);
                    (None, &commands[split..])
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
                        &mut plan.dest_passes,
                        None,
                    );
                    retained_dest.store_prefix(encoder, &mut plan.dest_passes);
                    (None, &commands[split..])
                }
                PrefixUse::Paint => (plan.base_clear, commands),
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
/// commit the rendered frame keys and prepared batch into [`TargetFrameCache`].
#[allow(clippy::too_many_arguments)]
pub(super) fn commit_frame_cache(
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    host_textures: Option<&HostTextureRegistry>,
    frame: &FrameParams,
    prepared: PreparedFrameBatch,
    resolved: ResolvedCustomNodes,
    plan: FrameExecutionPlan,
    encode_duration: Duration,
    gpu_work: &GpuWorkSink,
) {
    core.backdrop
        .finish_frame(&mut target_res.backdrop, &core.device, Some(gpu_work));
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
    // Host-driven or GPU-animated pixels can change while the scene
    // stands still, and `Direct` frames do not paint `dest.color`, so
    // only stationary `Retained` frames may reuse the cached dest.
    target_res.cache.painted = (plan.routing == SurfaceRouting::Retained
        && !plan.has_external_pixels
        && !frame.gpu_motion_live)
        .then_some(frame.key);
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
    }
    if plan.routing == SurfaceRouting::Retained && !frame.gpu_motion_live {
        // A batch that was kept moved into the cache, traits and all; one
        // that was not is still in the scratch it was built in.
        let painted_batch = if prepared.reused || resolved.cacheable {
            target_res
                .cache
                .prepared_batch
                .as_ref()
                .map(PreparedBatch::view)
        } else {
            Some(active_batch_view(core, None, false))
        };
        let mut slot_revisions = target_res
            .cache
            .retained_dest
            .take()
            .map(|state| state.slot_revisions)
            .unwrap_or_default();
        damage::snapshot_host_texture_revisions(painted_batch, host_textures, &mut slot_revisions);
        target_res.cache.retained_dest = Some(RetainedDestState {
            key: frame.key,
            resource_version,
            slot_revisions,
        });
    } else {
        target_res.cache.retained_dest = None;
    }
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
    use super::super::frame_key::{SceneVersion, TargetConfig};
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
                instance,
                presentation_epoch: 0,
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
                .is_some_and(|last| last.same_revision(&key(2, None)))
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
