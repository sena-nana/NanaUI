//! Ordered GPU render-pass encoding and group/layer isolation.

use super::*;

pub(super) struct EncodeOrdered<'a> {
    pub(super) quads: &'a QuadPipeline,
    pub(super) quad_target: &'a quad::QuadPipelineTarget,
    pub(super) meshes: &'a MeshPipeline,
    pub(super) mesh_target: &'a mesh::MeshPipelineTarget,
    pub(super) inline_gpu: &'a inline_gpu::InlineGpuRegistry,
    pub(super) inline_gpu_target: &'a inline_gpu::InlineGpuTargetState,
    pub(super) icons: &'a IconPipeline,
    pub(super) icon_target: &'a icon::IconPipelineTarget,
    pub(super) text: &'a TextPipeline,
    pub(super) text_target: &'a text::TextPipelineTarget,
    pub(super) host_textures: &'a GpuTexturePipeline,
    pub(super) host_texture_target: &'a host_texture::GpuTextureTarget,
    pub(super) dest_pipelines: &'a dest::DestPipelines,
    pub(super) clear_rect_target: &'a dest::ClearRectTarget,
    pub(super) backdrop: Option<&'a BackdropPipeline>,
    pub(super) backdrop_target: Option<&'a mut backdrop::BackdropPipelineTarget>,
    pub(super) gpu: &'a GpuContext,
    pub(super) format: GpuTextureFormat,
    pub(super) presentation: ScenePresentationProfile,
    pub(super) gpu_work: &'a GpuWorkSink,
    pub(super) motion: &'a wgpu::BindGroup,
    /// What each group can change, by slot ([`group_extents_into`]).
    pub(super) group_extents: &'a [GroupExtent],
    /// The extents hold for this frame: nothing moves on the GPU past the
    /// bounds the CPU encoded (a live transform, glyph or chart motion).
    pub(super) group_extents_exact: bool,
}

/// Which dest pixels a group can change when it composites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GroupExtent {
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

/// What one draw can change of what it draws onto. `batched` yields what each
/// batched command paints, in their order.
fn draw_extent(
    command: &DrawCommand,
    batched: &mut std::slice::Iter<'_, PhysicalRect>,
) -> GroupExtent {
    match command {
        DrawCommand::Quads { .. }
        | DrawCommand::Mesh { .. }
        | DrawCommand::Path { .. }
        | DrawCommand::Text { .. }
        | DrawCommand::Icon { .. }
        | DrawCommand::InlineGpu { .. } => batched
            .next()
            .map_or(GroupExtent::All, |rect| GroupExtent::Rect(*rect)),
        // A mask only takes away from the layer it is applied to.
        DrawCommand::PathMask { .. } => GroupExtent::Empty,
        // A custom renderer may open its own pass, which nothing
        // scissors to the bounds it was given.
        DrawCommand::Custom { .. }
        | DrawCommand::HostTexture(_)
        | DrawCommand::Backdrop { .. }
        | DrawCommand::PushGroup { .. }
        | DrawCommand::PopGroup => GroupExtent::All,
    }
}

/// [`draw_extent`] of each of `commands`.
pub(super) fn draw_extents_into(
    commands: &[DrawCommand],
    painted: &[PhysicalRect],
    extents: &mut Vec<GroupExtent>,
) {
    let mut batched = painted.iter();
    extents.clear();
    extents.extend(
        commands
            .iter()
            .map(|command| draw_extent(command, &mut batched)),
    );
    debug_assert!(batched.next().is_none(), "bounds of no command");
}

/// Each group's extent, by slot: the union of what its commands paint, and
/// the whole target once anything in it has no known bounds or its filter
/// can move pixels past what was drawn.
pub(super) fn group_extents_into(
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
            command => draw_extent(command, &mut batched),
        };
        if let Some((_, extent)) = stack.last_mut() {
            *extent = extent.union(drawn);
        }
    }
}

#[cfg(test)]
pub(super) fn group_extents(
    commands: &[DrawCommand],
    painted: &[PhysicalRect],
    slots: &[GroupSlot],
) -> Vec<GroupExtent> {
    let mut extents = Vec::new();
    let mut stack = Vec::new();
    group_extents_into(commands, painted, slots, &mut extents, &mut stack);
    extents
}

pub(super) struct GroupFrame {
    layer: usize,
    slot: u32,
}

/// What a frame does with the dest's text-free prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PrefixUse {
    /// Paint every command, keep nothing.
    Paint,
    /// Paint every command and keep the prefix before this command index for
    /// the frames after.
    Store(usize),
    /// Put the kept prefix back and paint only from this command index on.
    Restore(usize),
}

#[allow(clippy::too_many_arguments)]
pub(super) fn encode_ordered(
    pipelines: &mut EncodeOrdered<'_>,
    stack: &mut Vec<GroupFrame>,
    layer_ready: &mut Vec<bool>,
    encoder: &mut wgpu::CommandEncoder,
    dest: Option<&DestTarget>,
    root_view: &wgpu::TextureView,
    dest_physical: [u32; 2],
    base_clear: Option<frame_plan::BaseClearAction>,
    commands: &[DrawCommand],
    // What each of `commands` can change.
    extents: &[GroupExtent],
    dest_passes: &mut DestPassCounts,
    partial_damage: Option<PhysicalRect>,
) {
    let mut index = 0;
    let mut pending_base_clear = base_clear;
    let mut skip_quad_index = match base_clear {
        Some(frame_plan::BaseClearAction::FoldFirstQuad {
            skip_quad_index, ..
        }) => Some(skip_quad_index),
        _ => None,
    };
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
                            &mut pending_base_clear,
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
                            &mut pending_base_clear,
                            dest_passes,
                            partial_damage,
                        );
                        DestTarget::begin_color_pass_on_view(
                            encoder,
                            root_view,
                            wgpu::LoadOp::Load,
                            dest_passes,
                        )
                    }
                };
                restore_dest_viewport(&mut pass, dest_physical);
                let area = area.unwrap_or(whole);
                pass.set_scissor_rect(area.x, area.y, area.width, area.height);
                dest_passes.composite_pixels += u64::from(area.width) * u64::from(area.height);
                group_dest.composite_group(
                    pipelines.dest_pipelines,
                    &mut pass,
                    frame.layer,
                    frame.slot,
                    pipelines.motion,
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
                    let Some(request) = pipelines
                        .backdrop
                        .and(pipelines.backdrop_target.as_deref())
                        .and_then(|target| BackdropPipeline::request(target, *backdrop_index))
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
                        &mut pending_base_clear,
                        dest_passes,
                        partial_damage,
                    );
                    if let (Some(backdrop), Some(backdrop_target)) =
                        (pipelines.backdrop, pipelines.backdrop_target.as_deref_mut())
                    {
                        backdrop.encode(
                            backdrop_target,
                            __framework::device(pipelines.gpu),
                            encoder,
                            backdrop_dest.color_view(),
                            backdrop_dest.color_epoch(),
                            dest_physical,
                            backdrop_dest.color_view(),
                            &request,
                            pipelines.quad_target.paint_buffer(),
                            pipelines.quad_target.paint_stops_buffer(),
                            pipelines.quad_target.paint_buffer_generation(),
                            pipelines.motion,
                            Some(pipelines.gpu_work),
                            &mut dest_passes.backdrop,
                            partial_damage.filter(|_| stack.is_empty()),
                        );
                    }
                    index += 1;
                    continue;
                }
                let root_action = if stack.is_empty() {
                    pending_base_clear.take()
                } else {
                    None
                };
                let (pass_load, draw_partial_clear_rect, replace_first_host_texture) = match stack
                    .last()
                {
                    Some(frame) => (group_layer_load(layer_ready, frame.layer), None, false),
                    None => match root_action {
                        None => (wgpu::LoadOp::Load, None, false),
                        Some(frame_plan::BaseClearAction::ReplaceWithFirstHostTexture) => {
                            let load = if partial_damage.is_some() {
                                wgpu::LoadOp::Load
                            } else {
                                // SAFETY: `commands[0]` was verified by `plan_frame_execution`
                                // to be a full-viewport `BlendState::REPLACE` `HostTexture`
                                // whose fragment shader overwrites every pixel of `root_view`.
                                unsafe { wgpu::LoadOp::DontCare(wgpu::LoadOpDontCare::enabled()) }
                            };
                            (load, None, true)
                        }
                        Some(
                            frame_plan::BaseClearAction::Clear { color }
                            | frame_plan::BaseClearAction::FoldFirstQuad { color, .. },
                        ) => match partial_damage {
                            Some(dmg) => (wgpu::LoadOp::Load, Some(dmg), false),
                            None => (wgpu::LoadOp::Clear(color), None, false),
                        },
                    },
                };
                let mut pass = match stack.last() {
                    Some(frame) => dest
                        .expect("dest target present for groups")
                        .begin_group_pass(encoder, frame.layer, pass_load, dest_passes),
                    None => DestTarget::begin_color_pass_on_view(
                        encoder,
                        root_view,
                        pass_load,
                        dest_passes,
                    ),
                };
                restore_dest_viewport(&mut pass, dest_physical);
                if let Some(dmg) = draw_partial_clear_rect {
                    pipelines.dest_pipelines.draw_clear_rect(
                        pipelines.clear_rect_target,
                        &mut pass,
                        dest_physical,
                        dmg,
                        Some(pipelines.gpu_work),
                    );
                    restore_dest_viewport(&mut pass, dest_physical);
                }
                if replace_first_host_texture
                    && let DrawCommand::HostTexture(prepared) = &commands[index]
                {
                    pipelines.host_textures.draw_clipped(
                        pipelines.host_texture_target,
                        prepared,
                        &mut pass,
                        dest_physical,
                        partial_damage,
                        true,
                        pipelines.motion,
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
                // A repaint of part of the dest passes over what draws
                // nothing there, unless it may have moved since.
                let near = root_partial_damage.filter(|_| pipelines.group_extents_exact);
                while index < commands.len() {
                    if let Some(near) = near
                        && let Some(GroupExtent::Rect(rect)) = extents.get(index)
                        && !overlaps_physical(*rect, near)
                    {
                        index += 1;
                        continue;
                    }
                    match &commands[index] {
                        DrawCommand::PushGroup { .. } | DrawCommand::PopGroup => break,
                        DrawCommand::Backdrop { .. } => break,
                        DrawCommand::Quads { range, scissor } => {
                            let draw_range =
                                if stack.is_empty() && skip_quad_index == Some(range.start) {
                                    skip_quad_index = None;
                                    range.start.saturating_add(1)..range.end
                                } else {
                                    range.clone()
                                };
                            if draw_range.start < draw_range.end {
                                let clipped = clip_scissor(*scissor);
                                if clipped.width > 0 && clipped.height > 0 {
                                    pipelines.quads.draw(
                                        pipelines.quad_target,
                                        &mut pass,
                                        draw_range,
                                        clipped,
                                        pipelines.motion,
                                        Some(pipelines.gpu_work),
                                    );
                                }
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
                                    pipelines.motion,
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
                                    pipelines.motion,
                                    Some(pipelines.gpu_work),
                                );
                            }
                        }
                        DrawCommand::InlineGpu {
                            type_id,
                            slot,
                            draw,
                            scissor,
                        } => {
                            let clipped = clip_scissor(*scissor);
                            if clipped.width > 0 && clipped.height > 0 {
                                pipelines.inline_gpu.draw(
                                    *type_id,
                                    pipelines.inline_gpu_target,
                                    &mut pass,
                                    *slot,
                                    *draw,
                                    clipped,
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
                                    pipelines.motion,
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
                                    pipelines.motion,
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
                                    pipelines.motion,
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
                                pipelines.motion,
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
        &mut pending_base_clear,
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
pub(super) fn draw_custom_run(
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
    const INLINE_CAP: usize = 16;
    if capacity <= INLINE_CAP {
        let DrawCommand::Custom {
            node: first_node,
            renderer: first_renderer,
            bounds: first_bounds,
            clip: first_clip,
        } = &commands[start]
        else {
            return 0;
        };
        if !Arc::ptr_eq(renderer, first_renderer)
            || first_node.custom.dedicated_pass
            || first_bounds.width == 0
            || first_bounds.height == 0
        {
            return 0;
        }
        let first_item = SceneGpuBatchNode {
            node: first_node,
            bounds: *first_bounds,
            clip: *first_clip,
        };
        let mut buf = [first_item; INLINE_CAP];
        let mut len = 1usize;
        for command in &commands[start + 1..] {
            if len == capacity {
                break;
            }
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
            {
                break;
            }
            buf[len] = SceneGpuBatchNode {
                node,
                bounds: *bounds,
                clip: *clip,
            };
            len += 1;
        }
        if len < 2 {
            return 0;
        }
        let encoded = renderer.draw_batch_in_pass(
            &buf[..len],
            pass,
            SceneGpuBatchPassContext {
                gpu,
                target_format: format,
                presentation,
                dest_size: pass.dest_size(),
                gpu_work: Some(gpu_work),
            },
        );
        return encoded.min(len);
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
    pending_base_clear: &mut Option<frame_plan::BaseClearAction>,
    dest_passes: &mut DestPassCounts,
    partial_damage: Option<PhysicalRect>,
) {
    let Some(action) = pending_base_clear.take() else {
        return;
    };
    let color = match action {
        frame_plan::BaseClearAction::Clear { color }
        | frame_plan::BaseClearAction::FoldFirstQuad { color, .. } => color,
        frame_plan::BaseClearAction::ReplaceWithFirstHostTexture => return,
    };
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
        let mut pass = DestTarget::begin_color_pass_on_view(
            encoder,
            root_view,
            wgpu::LoadOp::Clear(color),
            dest_passes,
        );
        restore_dest_viewport(&mut pass, dest_physical);
        drop(pass);
    }
}
