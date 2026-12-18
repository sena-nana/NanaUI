//! Primitive batching, clip-dest tracking, and opacity/filter group stack.

use super::*;

/// Stroke/spinner cannot take a homography without a new mesh pipeline.
/// Planar 3D paints identity here so we do not squash like `scaleX(cos)`.
pub(super) fn mesh_affine(affine: [f32; 6], persp: [f32; 2]) -> [f32; 6] {
    if persp[0].abs() > 1e-8 || persp[1].abs() > 1e-8 {
        clip::IDENTITY_AFFINE
    } else {
        affine
    }
}

/// Non-HostTexture custom renderers have no projective VS. Identity dest
/// when `(g,h)` is live; 2D affine still maps the AABB.
pub(super) fn custom_paint_bounds(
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
pub(super) fn placed_points<'a>(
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

pub(super) fn clip_dests_into(
    kind: &ScenePrimitiveKind,
    clips: &[nana_ui_scene::ClipRegion],
    origin: PaintOrigin,
    out: &mut Vec<FragmentClip>,
) {
    out.clear();
    *out = match kind {
        // An extension renderer has no vertex clip, so wrap every clip the
        // scissor cannot express; built-ins wrap extras only.
        ScenePrimitiveKind::Custom { .. } => clip::all_fragment_clips(clips, origin),
        // Their shaders test the innermost polygon or ellipse themselves.
        ScenePrimitiveKind::Text { .. }
        | ScenePrimitiveKind::Stroke { .. }
        | ScenePrimitiveKind::Spinner { .. }
        | ScenePrimitiveKind::Path { .. }
        | ScenePrimitiveKind::InlineGpu { .. } => mesh_extra_fragment_clips(clips, origin),
        _ => extra_fragment_clips(clips, origin),
    };
}

#[cfg(test)]
pub(super) fn clip_dests_for(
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
pub(super) fn clip_dests_cutting(
    clip_dests: &mut Vec<FragmentClip>,
    drawn: &[DrawCommand],
    painted: &[PhysicalRect],
    scale: f32,
) {
    if clip_dests.is_empty() || drawn.len() != painted.len() {
        return;
    }
    let all_batched = drawn.iter().all(|command| {
        matches!(
            command,
            DrawCommand::Quads { .. }
                | DrawCommand::Mesh { .. }
                | DrawCommand::Path { .. }
                | DrawCommand::Text { .. }
                | DrawCommand::Icon { .. }
                | DrawCommand::InlineGpu { .. }
        )
    });
    let Some(area) = painted.iter().copied().reduce(union_physical) else {
        return;
    };
    if all_batched {
        clip_dests.retain(|clip| !clip::keeps_all_of(clip.for_physical_pixels(scale), area));
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn wrap_drawn_with_clip_dests(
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
    let clip_scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    for clip in clips {
        let layer = *depth;
        let slot = *slots;
        *slots = slots.saturating_add(1);
        *depth = depth.saturating_add(1);
        *max_depth = (*max_depth).max(*depth);
        let mut group_slot = GroupSlot::clip(clip.for_physical_pixels(scale));
        group_slot.clip_scale = clip_scale;
        uniforms.push(group_slot);
        commands.push(DrawCommand::PushGroup { layer, slot });
    }
    commands.append(drained);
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
pub(super) fn sync_opacity_groups(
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

pub(super) fn dest_group_slot(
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
                    motion_id: 0,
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
    slot.clip_scale = physical;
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

pub(super) fn pop_opacity_group(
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
pub(super) struct OpenBatch {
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
pub(super) struct Batching {
    pub(super) open: Vec<OpenBatch>,
    /// Dest-pixel bounds of every batched command (quads, meshes, paths,
    /// text, icons), in list order. Indexed by order among those commands
    /// rather than list position: clip dests wrap drawn commands in groups
    /// after the fact, which moves them but never reorders them.
    pub(super) painted: Vec<PhysicalRect>,
}

impl Batching {
    pub(super) fn clear(&mut self) {
        self.open.clear();
        self.painted.clear();
    }

    /// Close every batch. Required around anything that fixes a command's
    /// position or moves commands within the list.
    pub(super) fn close_all(&mut self) {
        self.open.clear();
    }

    /// Position in `commands` of the batch this primitive may join. The
    /// candidate is identified by `extendable`, which reads the command itself
    /// — including its scissor — so a batch stores no copy of either.
    pub(super) fn target(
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

    pub(super) fn open(&mut self, command: usize, painted: PhysicalRect) {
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
pub(super) fn painted_bounds(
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
pub(super) fn polyline_bounds(points: &[[f32; 2]]) -> Option<LogicalRect> {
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
pub(super) fn quad_painted_bounds(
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

/// Extend an open icon batch when the new run shares its atlas, scissor and
/// instance adjacency.
pub(super) fn push_icon_run(
    commands: &mut Vec<DrawCommand>,
    batching: &mut Batching,
    icons: &icon::IconPipelineTarget,
    first: usize,
    count: usize,
    scissor: PhysicalRect,
    painted: PhysicalRect,
) {
    if count == 0 {
        return;
    }
    if icon::IconPipeline::slots_are_contiguous_instances(icons, first, count)
        && let Some(target) = batching.target(commands, painted, |command| {
            matches!(command, DrawCommand::Icon { first: prev_first, count: prev_count, scissor: open }
                if *open == scissor
                    && *prev_first + *prev_count == first
                    && icon::IconPipeline::can_extend_run(icons, *prev_first, *prev_count, first))
        })
    {
        let DrawCommand::Icon { count: open_count, .. } = &mut commands[target] else {
            unreachable!("an icon batch names an icon command")
        };
        *open_count += count;
        return;
    }
    batching.open(commands.len(), painted);
    commands.push(DrawCommand::Icon {
        first,
        count,
        scissor,
    });
}

/// Extend an open icon batch when the new slot shares its atlas, scissor and
/// instance adjacency.
pub(super) fn push_icon(
    commands: &mut Vec<DrawCommand>,
    batching: &mut Batching,
    icons: &icon::IconPipelineTarget,
    prepared: PreparedIcon,
    scissor: PhysicalRect,
    painted: PhysicalRect,
) {
    push_icon_run(
        commands,
        batching,
        icons,
        prepared.index,
        1,
        scissor,
        painted,
    );
}

/// Fold a prepared text into an open text run.
pub(super) fn push_text_run(
    commands: &mut Vec<DrawCommand>,
    batching: &mut Batching,
    text: &mut text::TextPipelineTarget,
    prepared: PreparedText,
    scissor: PhysicalRect,
    painted: PhysicalRect,
) {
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

/// Replay a cached text run when [`text::TextPipeline`] was not rebuilt this
/// frame: folded continuation runs extend the head's painted bounds cleanly if
/// their chain head is still an open mergeable command; returning `true` when
/// an intervening draw split a previously-folded run so the caller rebuilds
/// un-folded text commands instead of dropping the folded tail's segments.
pub(super) fn push_cached_text_head(
    commands: &mut Vec<DrawCommand>,
    batching: &mut Batching,
    text: &text::TextPipelineTarget,
    prepared: PreparedText,
    scissor: PhysicalRect,
    painted: PhysicalRect,
) -> bool {
    if let Some(head_idx) = text::TextPipeline::folded_head(text, prepared.index) {
        if batching
            .target(commands, painted, |command| {
                matches!(
                    command,
                    DrawCommand::Text {
                        prepared: prev,
                        scissor: open,
                    } if prev.index == head_idx && *open == scissor
                )
            })
            .is_some()
        {
            return false;
        }
        return true;
    }
    batching.open(commands.len(), painted);
    commands.push(DrawCommand::Text { prepared, scissor });
    false
}

pub(super) fn push_quad_range(
    commands: &mut Vec<DrawCommand>,
    batching: &mut Batching,
    add_range: std::ops::Range<u32>,
    scissor: PhysicalRect,
    painted: PhysicalRect,
) {
    if add_range.is_empty() {
        return;
    }
    if let Some(target) = batching.target(commands, painted, |command| {
        matches!(command, DrawCommand::Quads { range, scissor: open }
            if *open == scissor && range.end == add_range.start)
    }) {
        let DrawCommand::Quads { range, .. } = &mut commands[target] else {
            unreachable!("a quad batch names a quad command")
        };
        range.end = add_range.end;
        return;
    }
    batching.open(commands.len(), painted);
    commands.push(DrawCommand::Quads {
        range: add_range,
        scissor,
    });
}

pub(super) fn push_quad(
    commands: &mut Vec<DrawCommand>,
    batching: &mut Batching,
    index: u32,
    scissor: PhysicalRect,
    painted: PhysicalRect,
) {
    push_quad_range(commands, batching, index..index + 1, scissor, painted);
}

pub(super) fn push_mesh_draw(
    commands: &mut Vec<DrawCommand>,
    batching: &mut Batching,
    range: MeshRange,
    scissor: PhysicalRect,
    painted: PhysicalRect,
) {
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

pub(super) fn push_path_draw(
    commands: &mut Vec<DrawCommand>,
    batching: &mut Batching,
    range: PathRange,
    scissor: PhysicalRect,
    painted: PhysicalRect,
) {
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

/// Whether a quad paints no pixel at all: no fill, no visible edge, outline
/// or shadow, no image, material or backdrop. Such boxes still lay out, hit
/// and clip; they only have nothing to draw.
pub(super) fn quad_paints_nothing(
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

/// Whether `rect` (layout space), under `affine` into logical target space,
/// reaches the `size` physical-pixel target.
pub(super) fn rect_meets_target(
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
