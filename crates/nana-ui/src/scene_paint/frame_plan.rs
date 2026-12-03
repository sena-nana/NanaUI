//! Per-target frame cache and 4-stage `paint_recorded` execution pipeline:
//!
//! 1. [`prepare_or_reuse_batch`] — reuse cached CPU draw commands or walk the
//!    scene and upload updated GPU buffers.
//! 2. [`plan_frame_execution`] — choose surface routing, MSAA/ordered mode,
//!    prefix snapshot usage, and partial-damage eligibility.
//! 3. [`encode_frame`] — unify Direct and Retained `EncodeOrdered` setup,
//!    partial clear-rect handling, and MSAA / blit passes.
//! 4. [`commit_frame_cache`] — trim caches, publish GPU work counters, and
//!    update [`TargetFrameCache`].

use std::time::{Duration, Instant};

use nana_gpu::__framework;
use nana_ui_scene::{RenderOperation, ScenePrimitiveKind, UiScene};

use super::backdrop::BackdropPipeline;
use super::clip::{
    self, FragmentClip, LogicalRect, PaintOrigin, intersect_clips, local_rect, paint_transform,
    physical_bounds, physical_scissor, transformed_aabb_projective,
};
use super::dest::{DestPassCounts, DestTarget, GroupSlot, PrefixSplit};
use super::host_texture::HostTexturePipeline;
use super::icon;
use super::mesh::StrokeStyle;
use super::text;
use super::validate::{ResolvedCustomNodes, ScenePaintError};
use super::{
    AlphaEncoding, BLACK, BatchView, DrawCommand, EncodeOrdered, PaintedDest, PainterCore,
    PrefixUse, PreparedBatch, ScenePaintOptions, ScenePaintViewport, ScenePresentationColorSpace,
    ScenePresentationParameters, TargetResources, clear_color_is_extended, clip_dests_cutting,
    clip_dests_into, custom_paint_bounds, encode_glyph_pass_on_view, encode_msaa_geometry_commands,
    encode_ordered, explicit_text_color, group_extents_into, mesh_affine, pack_paint_color,
    painted_bounds, placed_points, polyline_bounds, prefix_split, push_icon, push_mesh_draw,
    push_path_draw, push_quad, push_text_run, quad_painted_bounds, quad_paints_nothing,
    rect_meets_target, restore_dest_viewport, sync_opacity_groups, wrap_drawn_with_clip_dests,
};
use crate::gpu_work::{GpuStageTimings, GpuWorkSink};
use crate::scene_gpu::{SceneGpuNode, SceneGpuPrepareContext, SceneGpuRendererRegistry};
use crate::{HostTextureRegistry, PhysicalRect};

/// Per-target cached batch, rendered dest keys, and streaming-frame streak.
#[derive(Default)]
pub(super) struct TargetFrameCache {
    pub(super) prepared_batch: Option<PreparedBatch>,
    pub(super) painted: Option<PaintedDest>,
    pub(super) retained_dest_key: Option<PaintedDest>,
    pub(super) last_encoded_key: Option<PaintedDest>,
    pub(super) changing_frame_streak: u8,
}

impl TargetFrameCache {
    /// Drop cached rendered pixels and routing streak while keeping the
    /// prepared CPU draw batch.
    pub(super) fn invalidate_pixels(&mut self) {
        self.painted = None;
        self.retained_dest_key = None;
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
    pub(super) painted: PaintedDest,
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
    pub(super) gpu_interleaved: bool,
    pub(super) has_external_pixels: bool,
    pub(super) prefix: PrefixUse,
    pub(super) partial_damage: Option<PhysicalRect>,
    pub(super) clear_rect_color: Option<[f32; 4]>,
    pub(super) dest_passes: DestPassCounts,
}

/// Fast path for stationary frames whose retained dest already matches `frame`.
#[allow(clippy::too_many_arguments)]
pub(super) fn try_blit_cached_dest(
    core: &mut PainterCore,
    target_res: &mut TargetResources,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    frame: &FrameParams,
    gpu_work: &GpuWorkSink,
) -> bool {
    if target_res.cache.painted != Some(frame.painted) || frame.gpu_motion_live {
        return false;
    }
    let Some(dest) = target_res.dest.as_mut() else {
        return false;
    };
    if !dest.has_color()
        || dest.width != frame.dest_physical[0]
        || dest.height != frame.dest_physical[1]
    {
        return false;
    }
    target_res.cache.last_encoded_key = Some(frame.painted);
    target_res.cache.changing_frame_streak = 0;
    dest.release_prefix();
    if target_res
        .cache
        .prepared_batch
        .as_ref()
        .is_none_or(|batch| batch.max_group_depth == 0)
    {
        dest.trim_idle_groups(&core.device, 0, 0, false, Some(gpu_work));
    }
    if !BackdropPipeline::needs_backdrop(&target_res.backdrop) {
        core.backdrop
            .finish_frame(&mut target_res.backdrop, &core.device, Some(gpu_work));
    }
    dest.set_presentation_parameters(&core.queue, frame.presentation_parameters, Some(gpu_work));
    let encode_started = Instant::now();
    let mut dest_passes = DestPassCounts {
        msaa_allocated: dest.msaa_allocated,
        ..DestPassCounts::default()
    };
    dest.blit(
        encoder,
        target,
        frame.blit_origin[0],
        frame.blit_origin[1],
        frame.viewport.physical_size,
        frame.viewport.clear.then_some(frame.surface_clear),
        None,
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
    true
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
            && batch.key == frame.painted
            && batch.resources == resolved.resources
            && batch.renderers == resolved.renderers
            && batch.image_revision == core.image_revision
            && batch.text_placement_epoch == core.text.placement_epoch()
            // The order is about to give back the gaps text that stopped
            // growing left (#230); only a flush does that.
            && !target_res.text.order_settle_due()
        });
    if reused {
        target_res.text.note_reused_frame();
        if let Some(batch) = target_res.cache.prepared_batch.as_ref() {
            for command in &batch.commands {
                if let DrawCommand::HostTexture(prepared) = command {
                    core.host_textures.refresh_binding(
                        &mut target_res.host_textures,
                        prepared,
                        &core.url_cache,
                        &core.device,
                        host_textures,
                    );
                }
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
                            index,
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
                                index,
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
                                    scratch.batching.note_geometry();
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
    scratch.glyph_then_quad = scratch.batching.glyph_then_quad;

    Ok(PreparedFrameBatch {
        reused: false,
        batch_duration,
        upload_duration,
    })
}

/// Stage 2: resolve surface routing, dest target resources, prefix snapshot
/// mode, and partial-damage / clear-rect plan.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_frame_execution(
    core: &PainterCore,
    target_res: &mut TargetResources,
    target: &wgpu::TextureView,
    frame: &FrameParams,
    reused: bool,
    gpu_work: &GpuWorkSink,
) -> Result<FrameExecutionPlan, ScenePaintError> {
    let active_batch = active_batch_view(core, target_res.cache.prepared_batch.as_ref(), reused);

    // The MSAA-geometry then single-sample-glyph optimization is valid only
    // when glyphs form a suffix.
    let gpu_interleaved = active_batch.glyph_then_quad
        || active_batch.commands.iter().any(|command| {
            matches!(
                command,
                DrawCommand::HostTexture(_)
                    | DrawCommand::Custom { .. }
                    | DrawCommand::PushGroup { .. }
                    | DrawCommand::PopGroup
                    | DrawCommand::Backdrop { .. }
            )
        })
        || BackdropPipeline::needs_backdrop(&target_res.backdrop);

    let split = if frame.glyph_live && !frame.motion_live && !frame.gpu_payload_live {
        prefix_split(active_batch.commands, gpu_interleaved, frame.viewport.clear)
    } else {
        None
    };
    let target_format = __framework::format_to_wgpu(core.presentation.target_format);
    let has_external_pixels = active_batch.commands.iter().any(|command| {
        matches!(
            command,
            DrawCommand::HostTexture(_) | DrawCommand::Custom { .. }
        )
    });
    let has_backdrop = BackdropPipeline::needs_backdrop(&target_res.backdrop)
        || active_batch
            .commands
            .iter()
            .any(|command| matches!(command, DrawCommand::Backdrop { .. }));
    let has_reading_blend = active_batch
        .group_slots
        .iter()
        .any(super::dest::slot_reads_backdrop);
    let identity_linear_blit = frame.options.alpha == AlphaEncoding::Linear
        && core.format == target_format
        && !core.presentation.requires_float_working_target()
        && !clear_color_is_extended(frame.clear_color)
        && (core.presentation.is_direct_linear()
            || (core.presentation.color_space == ScenePresentationColorSpace::Srgb
                && core.presentation.target_format.is_srgb()));

    const DIRECT_STREAK_THRESHOLD: u8 = 2;
    match target_res.cache.last_encoded_key {
        Some(prev) if prev == frame.painted => target_res.cache.changing_frame_streak = 0,
        Some(prev) if prev.instance == frame.painted.instance => {
            target_res.cache.changing_frame_streak =
                target_res.cache.changing_frame_streak.saturating_add(1);
        }
        _ => target_res.cache.changing_frame_streak = 0,
    }
    target_res.cache.last_encoded_key = Some(frame.painted);

    let target_extent = target.texture().size();
    let target_matches_dest = target_extent.width == frame.dest_physical[0]
        && target_extent.height == frame.dest_physical[1];
    let can_render_directly = split.is_none()
        && !has_backdrop
        && !has_reading_blend
        && identity_linear_blit
        && frame.viewport.clear
        && frame.blit_origin == [0.0, 0.0]
        && frame.dest_physical == frame.viewport.physical_size
        && target_matches_dest;
    let uncacheable_frame = has_external_pixels || frame.gpu_motion_live;
    let streaming_scene = target_res.cache.changing_frame_streak >= DIRECT_STREAK_THRESHOLD;
    let routing = if can_render_directly && (uncacheable_frame || streaming_scene) {
        SurfaceRouting::Direct
    } else {
        SurfaceRouting::Retained
    };

    let mut dest_passes = DestPassCounts::default();
    let need_dest =
        routing == SurfaceRouting::Retained || !gpu_interleaved || active_batch.max_group_depth > 0;
    let prefix = if need_dest {
        DestTarget::try_ensure(
            &mut target_res.dest,
            core.dest_pipelines.as_ref(),
            &core.device,
            core.format,
            target_format,
            core.presentation,
            frame.dest_physical[0],
            frame.dest_physical[1],
            !gpu_interleaved,
            routing == SurfaceRouting::Retained,
            core.gpu.policy(),
        )?;
        let dest = target_res.dest.as_mut().expect("dest target");
        dest.set_presentation_parameters(
            &core.queue,
            frame.presentation_parameters,
            Some(gpu_work),
        );
        if active_batch.max_group_depth > 0 {
            dest.try_prepare_groups(
                &core.device,
                &core.queue,
                active_batch.max_group_depth,
                active_batch.group_slots,
                frame.corner_exponent,
                Some(gpu_work),
            )?;
        } else {
            dest.trim_idle_groups(&core.device, 0, 0, false, Some(gpu_work));
        }
        dest_passes.msaa_allocated = dest.msaa_allocated;
        if routing == SurfaceRouting::Direct {
            dest.release_prefix();
            PrefixUse::Paint
        } else {
            match split {
                None => {
                    dest.release_prefix();
                    PrefixUse::Paint
                }
                Some(split) if reused && dest.prefix_holds(split) => PrefixUse::Restore(split),
                Some(split) if reused => {
                    dest.reserve_prefix(&core.device);
                    PrefixUse::Store(split)
                }
                Some(_) => {
                    dest.forget_prefix();
                    PrefixUse::Paint
                }
            }
        }
    } else {
        if let Some(dest) = target_res.dest.as_mut() {
            dest.release_prefix();
            dest.release_msaa();
            dest.trim_idle_groups(&core.device, 0, 0, false, Some(gpu_work));
            dest.trim_idle_color();
            dest_passes.msaa_allocated = dest.msaa_allocated;
            if dest.is_idle_empty() {
                target_res.dest = None;
            }
        }
        PrefixUse::Paint
    };

    let (partial_damage, clear_rect_color) = if gpu_interleaved {
        let can_partial = match routing {
            SurfaceRouting::Direct => true,
            SurfaceRouting::Retained => {
                let dest = target_res.dest.as_ref().expect("dest target");
                reused
                    && target_res.cache.retained_dest_key == Some(frame.painted)
                    && dest.has_color()
                    && dest.width == frame.dest_physical[0]
                    && dest.height == frame.dest_physical[1]
                    && frame.blit_origin == [0.0, 0.0]
                    && frame.dest_physical == frame.viewport.physical_size
                    && matches!(prefix, PrefixUse::Paint)
            }
        };
        let load_color = match routing {
            SurfaceRouting::Direct => frame.surface_clear,
            SurfaceRouting::Retained => frame.clear,
        };
        let dmg = if can_partial {
            compute_active_damage(
                frame.options.damage,
                frame.dest_physical,
                frame.viewport.clear,
                has_reading_blend,
                &active_batch,
                load_color,
            )
        } else {
            None
        };
        let clear_rect = dmg.and_then(|rect| {
            let first_replaces = matches!(
                active_batch.commands.first(),
                Some(DrawCommand::HostTexture(prepared))
                    if prepared.can_replace_clear_in(rect, load_color)
            );
            (!first_replaces).then_some([
                load_color.r as f32,
                load_color.g as f32,
                load_color.b as f32,
                load_color.a as f32,
            ])
        });
        (dmg, clear_rect)
    } else {
        (None, None)
    };

    Ok(FrameExecutionPlan {
        routing,
        gpu_interleaved,
        has_external_pixels,
        prefix,
        partial_damage,
        clear_rect_color,
        dest_passes,
    })
}

/// Stage 3: sync motion uniforms, prepare clear-rect uniform if needed, and
/// encode render passes for Direct or Retained routing.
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
    core.last_frame_used_partial_damage = plan.gpu_interleaved && plan.partial_damage.is_some();

    let dest_physical = frame.dest_physical;
    let initial_load = if frame.viewport.clear {
        wgpu::LoadOp::Clear(frame.clear)
    } else {
        wgpu::LoadOp::Load
    };
    let sample_count = if plan.gpu_interleaved { 1 } else { 4 };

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

    if plan.gpu_interleaved {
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
                    wgpu::LoadOp::Clear(frame.surface_clear),
                    commands,
                    &mut plan.dest_passes,
                    plan.partial_damage,
                );
            }
            SurfaceRouting::Retained => {
                let retained_dest = dest.expect("dest target");
                let (load, rest) = match plan.prefix {
                    PrefixUse::Restore(PrefixSplit::Ordered(split)) => {
                        retained_dest.restore_prefix(encoder, &mut plan.dest_passes);
                        (wgpu::LoadOp::Load, &commands[split..])
                    }
                    PrefixUse::Store(PrefixSplit::Ordered(split)) => {
                        encode_ordered(
                            &mut ordered,
                            &mut scratch.encode_stack,
                            &mut scratch.encode_layer_ready,
                            encoder,
                            Some(retained_dest),
                            root_view,
                            dest_physical,
                            initial_load,
                            &commands[..split],
                            &mut plan.dest_passes,
                            None,
                        );
                        retained_dest.store_prefix(encoder, &mut plan.dest_passes);
                        (wgpu::LoadOp::Load, &commands[split..])
                    }
                    _ => (initial_load, commands),
                };
                encode_ordered(
                    &mut ordered,
                    &mut scratch.encode_stack,
                    &mut scratch.encode_layer_ready,
                    encoder,
                    Some(retained_dest),
                    root_view,
                    dest_physical,
                    load,
                    rest,
                    &mut plan.dest_passes,
                    plan.partial_damage,
                );
            }
        }
    } else {
        match plan.routing {
            SurfaceRouting::Direct => {
                let dest = target_res.dest.as_ref().expect("4x MSAA direct dest");
                let mut pass = dest.begin_msaa_pass_with_resolve(
                    encoder,
                    target,
                    frame.surface_clear,
                    &mut plan.dest_passes,
                );
                restore_dest_viewport(&mut pass, dest_physical);
                encode_msaa_geometry_commands(
                    &core.quads,
                    &target_res.quads,
                    &core.meshes,
                    &target_res.meshes,
                    #[cfg(feature = "charts")]
                    core.charts.as_ref(),
                    #[cfg(feature = "charts")]
                    &target_res.charts,
                    &mut pass,
                    commands,
                    sample_count,
                    core.motion.bind_group(),
                    gpu_work,
                );
                drop(pass);
                encode_glyph_pass_on_view(
                    &core.text,
                    &target_res.text,
                    &core.icons,
                    &target_res.icons,
                    core.motion.bind_group(),
                    target,
                    encoder,
                    commands,
                    dest_physical,
                    gpu_work,
                    &mut plan.dest_passes,
                );
            }
            SurfaceRouting::Retained => {
                let dest = target_res.dest.as_ref().expect("dest target");
                if let PrefixUse::Restore(PrefixSplit::Geometry) = plan.prefix {
                    dest.restore_prefix(encoder, &mut plan.dest_passes);
                    encode_glyph_pass_on_view(
                        &core.text,
                        &target_res.text,
                        &core.icons,
                        &target_res.icons,
                        core.motion.bind_group(),
                        dest.color_view(),
                        encoder,
                        commands,
                        dest_physical,
                        gpu_work,
                        &mut plan.dest_passes,
                    );
                } else {
                    let mut pass =
                        dest.begin_msaa_pass(encoder, frame.clear, &mut plan.dest_passes);
                    restore_dest_viewport(&mut pass, dest_physical);
                    encode_msaa_geometry_commands(
                        &core.quads,
                        &target_res.quads,
                        &core.meshes,
                        &target_res.meshes,
                        #[cfg(feature = "charts")]
                        core.charts.as_ref(),
                        #[cfg(feature = "charts")]
                        &target_res.charts,
                        &mut pass,
                        commands,
                        sample_count,
                        core.motion.bind_group(),
                        gpu_work,
                    );
                    drop(pass);
                    if let PrefixUse::Store(PrefixSplit::Geometry) = plan.prefix {
                        dest.store_prefix(encoder, &mut plan.dest_passes);
                    }
                    encode_glyph_pass_on_view(
                        &core.text,
                        &target_res.text,
                        &core.icons,
                        &target_res.icons,
                        core.motion.bind_group(),
                        dest.color_view(),
                        encoder,
                        commands,
                        dest_physical,
                        gpu_work,
                        &mut plan.dest_passes,
                    );
                }
            }
        }
    }

    if plan.routing == SurfaceRouting::Retained {
        let dest = target_res.dest.as_ref().expect("dest target");
        dest.blit(
            encoder,
            target,
            frame.blit_origin[0],
            frame.blit_origin[1],
            frame.viewport.physical_size,
            frame.viewport.clear.then_some(frame.surface_clear),
            plan.partial_damage,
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
        HostTexturePipeline::trim(&mut target_res.host_textures);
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
        .then_some(frame.painted);
    target_res.cache.retained_dest_key = (plan.routing == SurfaceRouting::Retained
        && !frame.gpu_motion_live)
        .then_some(frame.painted);
    if !prepared.reused && resolved.cacheable {
        let scratch = &mut core.encode_scratch;
        let slot = target_res
            .cache
            .prepared_batch
            .get_or_insert_with(|| PreparedBatch {
                key: frame.painted,
                resources: Vec::new(),
                renderers: Vec::new(),
                image_revision: core.image_revision,
                commands: Vec::new(),
                max_group_depth: 0,
                group_slots: Vec::new(),
                group_extents: Vec::new(),
                glyph_then_quad: false,
                text_placement_epoch: 0,
            });
        slot.key = frame.painted;
        slot.resources = resolved.resources;
        slot.renderers = resolved.renderers;
        slot.image_revision = core.image_revision;
        std::mem::swap(&mut slot.commands, &mut scratch.commands);
        slot.max_group_depth = scratch.max_group_depth;
        std::mem::swap(&mut slot.group_slots, &mut scratch.group_slots);
        std::mem::swap(&mut slot.group_extents, &mut scratch.group_extents);
        slot.glyph_then_quad = scratch.glyph_then_quad;
        slot.text_placement_epoch = core.text.placement_epoch();
    }
}

fn active_batch_view<'a>(
    core: &'a PainterCore,
    prepared_batch: Option<&'a PreparedBatch>,
    reused: bool,
) -> BatchView<'a> {
    if reused {
        let cached = prepared_batch.expect("checked reused above");
        BatchView {
            commands: &cached.commands,
            max_group_depth: cached.max_group_depth,
            group_slots: &cached.group_slots,
            glyph_then_quad: cached.glyph_then_quad,
        }
    } else {
        BatchView {
            commands: &core.encode_scratch.commands,
            max_group_depth: core.encode_scratch.max_group_depth,
            group_slots: &core.encode_scratch.group_slots,
            glyph_then_quad: core.encode_scratch.glyph_then_quad,
        }
    }
}

fn compute_active_damage(
    requested_damage: Option<PhysicalRect>,
    dest_physical: [u32; 2],
    viewport_clear: bool,
    has_reading_blend: bool,
    active_batch: &BatchView<'_>,
    _load_color: wgpu::Color,
) -> Option<PhysicalRect> {
    let full_rect = PhysicalRect {
        x: 0,
        y: 0,
        width: dest_physical[0],
        height: dest_physical[1],
    };
    requested_damage.and_then(|rect| {
        let clamped = crate::gpu_view::intersect_physical(rect, full_rect);
        let total_px = u64::from(dest_physical[0]) * u64::from(dest_physical[1]);
        let dirty_px = u64::from(clamped.width) * u64::from(clamped.height);
        let fits_area = clamped.width > 0
            && clamped.height > 0
            && dirty_px.saturating_mul(4) < total_px.saturating_mul(3);
        let supported_commands = !active_batch.commands.iter().any(|command| {
            matches!(
                command,
                DrawCommand::Custom { .. } | DrawCommand::PathMask { .. }
            )
        });
        let no_clearing_group = !active_batch
            .group_slots
            .iter()
            .any(|slot| super::dest::blend_clears_outside(slot.mix_blend));
        (fits_area
            && !has_reading_blend
            && no_clearing_group
            && viewport_clear
            && supported_commands)
            .then_some(clamped)
    })
}
