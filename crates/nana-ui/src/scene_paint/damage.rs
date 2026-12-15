//! What a surface that kept its pixels lacks of the frame being painted.
//!
//! One question, [`delta_since`], asked of any surface a [`SurfaceCursor`]
//! describes — the painter's retained dest or a preserved backbuffer — and
//! answered from the histories that already exist:
//! - [`UiScene::damage_since`] (world-space UI mutation bounds mapped to
//!   physical target pixels with a 1px AA safety pad),
//! - [`HostTextureRegistry::slot_damage_since`] (mapped source texel deltas),
//! - fixed-point [`BackdropPipeline`] sample-to-dest damage propagation.
//!
//! The `< 75%` area threshold and command/group eligibility checks that
//! decide whether a rect is worth repainting alone live here too.

use std::collections::HashMap;

use nana_ui_runtime::TextureSlotName;
use nana_ui_scene::{SceneRect, UiScene};

use super::backdrop::{BackdropPipeline, BackdropPipelineTarget};
use super::batch_traits::BatchTraits;
use super::surface_cursor::SurfaceCursor;
use super::{BatchView, ScenePaintViewport};
use crate::HostTextureRegistry;
use crate::geometry::PhysicalRect;
use crate::gpu_view::{intersect_physical, union_physical};

pub(super) use crate::gpu_view::{EMPTY_RECT, full_rect, is_empty_rect};

/// True when `rect` is non-empty and covers strictly less than 75% of
/// `dest_physical`.
pub(super) fn fits_partial_damage_area(rect: PhysicalRect, dest_physical: [u32; 2]) -> bool {
    let total_px = u64::from(dest_physical[0]) * u64::from(dest_physical[1]);
    let dirty_px = u64::from(rect.width) * u64::from(rect.height);
    rect.width > 0
        && rect.height > 0
        && total_px > 0
        && dirty_px.saturating_mul(4) < total_px.saturating_mul(3)
}

/// Map a logical world-space [`SceneRect`] from [`UiScene::damage_since`] into
/// clamped physical target pixels, adding a 1px AA safety pad on every side.
pub(super) fn world_to_physical_damage(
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
    let scale = super::frame_key::paint_scale(&viewport);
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

/// Expand `initial` to a fixed point over every top-level [`super::DrawCommand::Backdrop`]
/// whose blur sample region overlaps the dirty area.
///
/// Returns `None` if a referenced backdrop request is unavailable.
pub(super) fn propagate_backdrop_damage(
    initial: PhysicalRect,
    traits: &BatchTraits,
    backdrop_target: Option<&BackdropPipelineTarget>,
    dest_physical: [u32; 2],
) -> Option<PhysicalRect> {
    let mut total = intersect_physical(initial, full_rect(dest_physical));
    if is_empty_rect(total) {
        return Some(EMPTY_RECT);
    }
    let backdrop_indices = &traits.top_level_backdrops;
    if backdrop_indices.is_empty() {
        return Some(total);
    }
    let backdrop_target = backdrop_target?;
    loop {
        let mut grew = false;
        for &bidx in backdrop_indices {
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
/// against the active frame's batch.
pub(super) fn resolve_active_damage(
    rect: PhysicalRect,
    traits: &BatchTraits,
    backdrop_target: Option<&BackdropPipelineTarget>,
    dest_physical: [u32; 2],
    viewport_clear: bool,
) -> Option<PhysicalRect> {
    if !traits.supports_partial_damage(viewport_clear) {
        return None;
    }
    let propagated = propagate_backdrop_damage(rect, traits, backdrop_target, dest_physical)?;
    fits_partial_damage_area(propagated, dest_physical).then_some(propagated)
}

/// What the host textures `batch` draws have changed on the target since
/// each stood at its revision in `since`: every slot's source damage, mapped
/// through the draws that show it.
///
/// `None` when that is not a rect: a slot `since` does not know, one whose
/// history no longer reaches back that far or was invalidated whole, or a
/// draw that source damage cannot be mapped through.
fn host_texture_damage_since(
    batch: BatchView<'_>,
    host_textures: Option<&HostTextureRegistry>,
    since: &HashMap<TextureSlotName, u64>,
) -> Option<PhysicalRect> {
    let mut total = EMPTY_RECT;
    for prepared in batch.host_textures() {
        let then = since.get(&prepared.slot_name).copied()?;
        let (_, slot_damage) = host_textures?.slot_damage_since(&prepared.slot_name, then)?;
        let slot_damage = slot_damage?;
        if !is_empty_rect(slot_damage) {
            total = union_physical(total, prepared.map_source_damage(slot_damage)?);
        }
    }
    Some(total)
}

/// How a surface that `cursor` describes differs from the frame `batch`
/// paints: the scene's damage since the cursor, with that of the host
/// textures the batch draws, spread through its backdrops.
///
/// The caller has established that the surface is a base for this frame
/// ([`SurfaceCursor::continues_into`]). Returns:
/// - `None` when the difference is not a rect to repaint alone: the scene's
///   history does not reach back to the cursor, the commands cannot be
///   confined to a scissor, or a host texture's change is unknown.
/// - `Some(EMPTY_RECT)` when neither the scene nor any host texture changed.
/// - `Some(rect)`, conservative and in physical pixels, otherwise.
pub(super) fn delta_since(
    cursor: &SurfaceCursor,
    scene: &UiScene,
    viewport: ScenePaintViewport,
    dest_physical: [u32; 2],
    batch: BatchView<'_>,
    backdrop_target: Option<&BackdropPipelineTarget>,
    host_textures: Option<&HostTextureRegistry>,
) -> Option<PhysicalRect> {
    if !batch.traits.supports_partial_damage(viewport.clear) {
        return None;
    }
    let (stream, revision) = cursor.scene_position();
    let scene_world = scene.damage_since(stream, revision)?;
    let scene_phys = world_to_physical_damage(scene_world, viewport, dest_physical);
    let slot_phys = host_texture_damage_since(batch, host_textures, cursor.slot_revisions())?;
    let combined = union_physical(scene_phys, slot_phys);
    if is_empty_rect(combined) {
        return Some(EMPTY_RECT);
    }
    propagate_backdrop_damage(combined, batch.traits, backdrop_target, dest_physical)
}
