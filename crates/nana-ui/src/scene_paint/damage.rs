//! Unified partial-damage eligibility, mapping, and backdrop propagation.
//!
//! This module is the single authority combining:
//! - [`UiScene::damage_since`] (world-space UI mutation bounds mapped to
//!   physical target pixels with a 1px AA safety pad),
//! - [`HostTextureRegistry::slot_damage_since`] (mapped source texel deltas),
//! - fixed-point [`BackdropPipeline`] sample-to-dest damage propagation, and
//! - the `< 75%` area threshold and command/group eligibility checks.

use std::collections::HashMap;

use nana_ui_runtime::TextureSlotName;
use nana_ui_scene::{SceneRect, UiScene};

use super::backdrop::{BackdropPipeline, BackdropPipelineTarget};
use super::dest::{GroupSlot, blend_clears_outside, slot_reads_backdrop};
use super::{DrawCommand, ScenePaintViewport};
use crate::HostTextureRegistry;
use crate::geometry::PhysicalRect;
use crate::gpu_view::{intersect_physical, union_physical};

pub(crate) const EMPTY_RECT: PhysicalRect = PhysicalRect {
    x: 0,
    y: 0,
    width: 0,
    height: 0,
};

pub(crate) fn is_empty_rect(rect: PhysicalRect) -> bool {
    rect.width == 0 || rect.height == 0
}

pub(crate) fn full_rect(dest_physical: [u32; 2]) -> PhysicalRect {
    PhysicalRect {
        x: 0,
        y: 0,
        width: dest_physical[0],
        height: dest_physical[1],
    }
}

/// True when `rect` is non-empty and covers strictly less than 75% of
/// `dest_physical`.
pub(crate) fn fits_partial_damage_area(rect: PhysicalRect, dest_physical: [u32; 2]) -> bool {
    let total_px = u64::from(dest_physical[0]) * u64::from(dest_physical[1]);
    let dirty_px = u64::from(rect.width) * u64::from(rect.height);
    rect.width > 0
        && rect.height > 0
        && total_px > 0
        && dirty_px.saturating_mul(4) < total_px.saturating_mul(3)
}

/// Map a logical world-space [`SceneRect`] from [`UiScene::damage_since`] into
/// clamped physical target pixels, adding a 1px AA safety pad on every side.
pub(crate) fn world_to_physical_damage(
    world: SceneRect,
    viewport: ScenePaintViewport,
    dest_physical: [u32; 2],
) -> PhysicalRect {
    if !(world.width > 0.0 && world.height > 0.0)
        || !world.x.is_finite()
        || !world.y.is_finite()
        || !world.width.is_finite()
        || !world.height.is_finite()
        || dest_physical[0] == 0
        || dest_physical[1] == 0
    {
        return EMPTY_RECT;
    }
    let scale = if viewport.scale_factor.is_finite() && viewport.scale_factor > 0.0 {
        viewport.scale_factor
    } else {
        1.0
    };
    let lx0 = (world.x - viewport.scene_origin[0]) * scale - 1.0;
    let ly0 = (world.y - viewport.scene_origin[1]) * scale - 1.0;
    let lx1 = (world.x + world.width - viewport.scene_origin[0]) * scale + 1.0;
    let ly1 = (world.y + world.height - viewport.scene_origin[1]) * scale + 1.0;
    let max_w = dest_physical[0] as f32;
    let max_h = dest_physical[1] as f32;
    if lx1 <= 0.0 || ly1 <= 0.0 || lx0 >= max_w || ly0 >= max_h {
        return EMPTY_RECT;
    }
    let x0 = lx0.floor().clamp(0.0, max_w) as u32;
    let y0 = ly0.floor().clamp(0.0, max_h) as u32;
    let x1 = lx1.ceil().clamp(0.0, max_w) as u32;
    let y1 = ly1.ceil().clamp(0.0, max_h) as u32;
    PhysicalRect {
        x: x0,
        y: y0,
        width: x1.saturating_sub(x0),
        height: y1.saturating_sub(y0),
    }
}

/// True when `commands` and `group_slots` can be soundly scissored and clipped
/// to a partial-damage sub-rectangle without reading outside it or leaving
/// stale destination pixels.
pub(super) fn commands_support_partial_damage(
    commands: &[DrawCommand],
    group_slots: &[GroupSlot],
    viewport_clear: bool,
) -> bool {
    if !viewport_clear {
        return false;
    }
    if group_slots
        .iter()
        .any(|slot| slot_reads_backdrop(slot) || blend_clears_outside(slot.mix_blend))
    {
        return false;
    }
    let mut group_depth = 0usize;
    for command in commands {
        match command {
            DrawCommand::PushGroup { .. } => {
                group_depth = group_depth.saturating_add(1);
            }
            DrawCommand::PopGroup => {
                group_depth = group_depth.saturating_sub(1);
            }
            DrawCommand::Custom { .. } | DrawCommand::PathMask { .. } => {
                return false;
            }
            DrawCommand::Backdrop { .. } | DrawCommand::HostTexture(_) if group_depth > 0 => {
                return false;
            }
            _ => {}
        }
    }
    true
}

/// Expand `initial` to a fixed point over every top-level [`DrawCommand::Backdrop`]
/// whose blur sample region overlaps the dirty area.
///
/// Returns `None` if a referenced backdrop request is unavailable.
pub(super) fn propagate_backdrop_damage(
    initial: PhysicalRect,
    commands: &[DrawCommand],
    backdrop_target: &BackdropPipelineTarget,
    dest_physical: [u32; 2],
) -> Option<PhysicalRect> {
    let mut total = intersect_physical(initial, full_rect(dest_physical));
    if is_empty_rect(total) {
        return Some(EMPTY_RECT);
    }
    let mut backdrop_indices = Vec::new();
    let mut group_depth = 0usize;
    for command in commands {
        match command {
            DrawCommand::PushGroup { .. } => group_depth = group_depth.saturating_add(1),
            DrawCommand::PopGroup => group_depth = group_depth.saturating_sub(1),
            DrawCommand::Backdrop { index } if group_depth == 0 => {
                backdrop_indices.push(*index);
            }
            _ => {}
        }
    }
    if backdrop_indices.is_empty() {
        return Some(total);
    }
    loop {
        let mut grew = false;
        for &bidx in &backdrop_indices {
            let request = BackdropPipeline::request(backdrop_target, bidx)?;
            let sample_rect = request.padded_sample_rect(dest_physical);
            let overlap = intersect_physical(total, sample_rect);
            if !is_empty_rect(overlap) {
                let dest_rect = request.dest_physical_rect(dest_physical);
                // Include `sample_rect` as well as `dest_rect` so pre-backdrop
                // commands repaint the full blur kernel before the backdrop
                // samples `dest.color` (preventing stale post-backdrop layers
                // from the previous frame from leaking into the blur).
                let backdrop_region = union_physical(dest_rect, sample_rect);
                let merged = intersect_physical(
                    union_physical(total, backdrop_region),
                    full_rect(dest_physical),
                );
                if merged != total {
                    total = merged;
                    grew = true;
                }
            }
        }
        if !grew {
            break;
        }
    }
    Some(total)
}

/// Validate, backdrop-propagate, and area-gate a candidate partial-damage rect
/// against the active frame's draw commands.
pub(super) fn resolve_active_damage(
    requested: Option<PhysicalRect>,
    commands: &[DrawCommand],
    group_slots: &[GroupSlot],
    backdrop_target: &BackdropPipelineTarget,
    dest_physical: [u32; 2],
    viewport_clear: bool,
) -> Option<PhysicalRect> {
    let rect = requested?;
    if !commands_support_partial_damage(commands, group_slots, viewport_clear) {
        return None;
    }
    let propagated = propagate_backdrop_damage(rect, commands, backdrop_target, dest_physical)?;
    fits_partial_damage_area(propagated, dest_physical).then_some(propagated)
}

/// Collect mapped `HostTexture` slot damage across `commands` since
/// `last_slot_revs` without mutating `last_slot_revs`.
///
/// Returns `Some((damage_rect, saw_host_texture))` when every `HostTexture`
/// slot has an exact mappable delta (empty rect if unchanged), or `None` when
/// any slot requires a full-frame repaint.
#[cfg(test)]
pub(super) fn collect_host_texture_damage(
    commands: &[DrawCommand],
    host_textures: Option<&HostTextureRegistry>,
    last_slot_revs: &HashMap<TextureSlotName, u64>,
) -> Option<(PhysicalRect, bool)> {
    collect_host_texture_damage_observed(commands, host_textures, last_slot_revs, None)
}

fn collect_host_texture_damage_observed(
    commands: &[DrawCommand],
    host_textures: Option<&HostTextureRegistry>,
    last_slot_revs: &HashMap<TextureSlotName, u64>,
    mut observed: Option<&mut Vec<(TextureSlotName, u64)>>,
) -> Option<(PhysicalRect, bool)> {
    let mut total = EMPTY_RECT;
    let mut saw_host_texture = false;
    if let Some(obs) = observed.as_deref_mut() {
        obs.clear();
    }
    for command in commands {
        let DrawCommand::HostTexture(prepared) = command else {
            continue;
        };
        saw_host_texture = true;
        let registry = host_textures?;
        let prev_rev = last_slot_revs
            .get(&prepared.slot_name)
            .copied()
            .unwrap_or(0);
        let (current_rev, slot_damage) =
            registry.slot_damage_since(&prepared.slot_name, prev_rev)?;
        if let Some(obs) = observed.as_deref_mut()
            && !obs.iter().any(|(slot, _)| *slot == prepared.slot_name)
        {
            obs.push((prepared.slot_name.clone(), current_rev));
        }
        let slot_damage = slot_damage?;
        if !is_empty_rect(slot_damage) {
            let mapped = prepared.map_source_damage(slot_damage)?;
            total = union_physical(total, mapped);
        }
    }
    Some((total, saw_host_texture))
}

/// True when every previously observed `HostTexture` slot still holds the same
/// damage revision (so no concurrent producer published a new frame).
pub(super) fn host_texture_slots_unchanged(
    host_textures: Option<&HostTextureRegistry>,
    observed: &[(TextureSlotName, u64)],
) -> bool {
    if observed.is_empty() {
        return true;
    }
    let Some(registry) = host_textures else {
        return false;
    };
    observed.iter().all(|(slot, rev)| {
        registry
            .slot_damage_since(slot, u64::MAX)
            .is_some_and(|(current, _)| current == *rev)
    })
}

/// Snapshot the current damage revision for every `HostTexture` slot in
/// `commands`.
pub(super) fn snapshot_host_texture_revisions(
    commands: &[DrawCommand],
    host_textures: Option<&HostTextureRegistry>,
    out: &mut HashMap<TextureSlotName, u64>,
) {
    out.clear();
    let Some(registry) = host_textures else {
        return;
    };
    for command in commands {
        if let DrawCommand::HostTexture(prepared) = command
            && let Some((current_rev, _)) =
                registry.slot_damage_since(&prepared.slot_name, u64::MAX)
        {
            out.insert(prepared.slot_name.clone(), current_rev);
        }
    }
}

/// Detailed result from [`compute_raw_incremental_damage_detailed`] so
/// pre-paint damage queries can share `scene_phys` and cached batch checks
/// with [`super::frame_plan::plan_frame_execution`].
#[cfg(any(test, feature = "hosted"))]
pub(super) struct RawIncrementalDamage {
    pub(super) scene_phys: Option<PhysicalRect>,
    pub(super) raw_damage: Option<PhysicalRect>,
    pub(super) observed_slots: Vec<(TextureSlotName, u64)>,
}

/// Compute the raw incremental damage rectangle (`UiScene::damage_since` ∪
/// `HostTextureRegistry::slot_damage_since`) before area gating, propagated
/// across `commands`' top-level `Backdrop` passes.
///
/// Returns:
/// - `None` when a full repaint is required (stream mismatch, unknown scene
///   delta, unsupported command/group, or unmappable host-texture delta).
/// - `Some(EMPTY_RECT)` when neither the scene nor any host texture changed.
/// - `Some(rect)` with the conservative physical-pixel damage rect otherwise.
#[cfg(any(test, feature = "hosted"))]
#[allow(clippy::too_many_arguments)]
pub(super) fn compute_raw_incremental_damage_detailed(
    scene: &UiScene,
    after_stream: u64,
    after_scene_rev: u64,
    viewport: ScenePaintViewport,
    dest_physical: [u32; 2],
    commands: &[DrawCommand],
    group_slots: &[GroupSlot],
    backdrop_target: &BackdropPipelineTarget,
    host_textures: Option<&HostTextureRegistry>,
    slot_revs: &HashMap<TextureSlotName, u64>,
) -> RawIncrementalDamage {
    let Some(scene_world) = scene.damage_since(after_stream, after_scene_rev) else {
        return RawIncrementalDamage {
            scene_phys: None,
            raw_damage: None,
            observed_slots: Vec::new(),
        };
    };
    let scene_phys = world_to_physical_damage(scene_world, viewport, dest_physical);
    let mut observed_slots = Vec::new();
    let raw_damage = compute_raw_incremental_damage_from_scene_phys(
        scene_phys,
        viewport.clear,
        dest_physical,
        commands,
        group_slots,
        backdrop_target,
        host_textures,
        slot_revs,
        Some(&mut observed_slots),
    );
    RawIncrementalDamage {
        scene_phys: Some(scene_phys),
        raw_damage,
        observed_slots,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compute_raw_incremental_damage_from_scene_phys(
    scene_phys: PhysicalRect,
    viewport_clear: bool,
    dest_physical: [u32; 2],
    commands: &[DrawCommand],
    group_slots: &[GroupSlot],
    backdrop_target: &BackdropPipelineTarget,
    host_textures: Option<&HostTextureRegistry>,
    slot_revs: &HashMap<TextureSlotName, u64>,
    observed: Option<&mut Vec<(TextureSlotName, u64)>>,
) -> Option<PhysicalRect> {
    if !commands_support_partial_damage(commands, group_slots, viewport_clear) {
        return None;
    }
    let (slot_phys, _saw_host_texture) =
        collect_host_texture_damage_observed(commands, host_textures, slot_revs, observed)?;
    let combined = union_physical(scene_phys, slot_phys);
    if is_empty_rect(combined) {
        return Some(EMPTY_RECT);
    }
    propagate_backdrop_damage(combined, commands, backdrop_target, dest_physical)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compute_raw_incremental_damage(
    scene: &UiScene,
    after_stream: u64,
    after_scene_rev: u64,
    viewport: ScenePaintViewport,
    dest_physical: [u32; 2],
    commands: &[DrawCommand],
    group_slots: &[GroupSlot],
    backdrop_target: &BackdropPipelineTarget,
    host_textures: Option<&HostTextureRegistry>,
    slot_revs: &HashMap<TextureSlotName, u64>,
) -> Option<PhysicalRect> {
    let scene_world = scene.damage_since(after_stream, after_scene_rev)?;
    let scene_phys = world_to_physical_damage(scene_world, viewport, dest_physical);
    compute_raw_incremental_damage_from_scene_phys(
        scene_phys,
        viewport.clear,
        dest_physical,
        commands,
        group_slots,
        backdrop_target,
        host_textures,
        slot_revs,
        None,
    )
}
