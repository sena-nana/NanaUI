//! A reorder list's live drag on the presentation layer: the carried rows
//! follow the pointer and the rows between make room where they would land.
//! Layout, hit testing of the drop and the rows' logical style stay as they
//! are; only compositor tracks move, and they all go when the drag ends.
use super::*;
use crate::component_animation_kinds::{REORDER_HIDE, REORDER_PREVIEW, REORDER_SHIFT};
use nana_ui_core::PaintTransform;

/// Stacking `z-index` for rows carried in a live reorder preview drag.
pub const REORDER_PREVIEW_Z_INDEX: i32 = 100;

/// Backend-neutral drag motion plan passed to [`UiWorld::sync_reorder_preview_motion`].
pub struct ReorderMotionDrag {
    pub carried: Option<std::ops::RangeInclusive<usize>>,
    pub live_gap: bool,
    pub hide_carried: bool,
    pub preview_offset: [f32; 2],
    pub rows: usize,
    pub shifts: Vec<[f32; 2]>,
}

#[derive(Default)]
struct ReorderPreviewMap(HashMap<StableNodeId, StableNodeId, BuildIdHasher>);

impl super::subsystems::MotionAttachment for ReorderPreviewMap {
    fn forget_node(&mut self, id: StableNodeId) {
        self.0.retain(|row, list| *row != id && *list != id);
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

impl UiWorld {
    /// The `z-index` a carried row of a previewed drag stacks at.
    pub(super) fn reorder_preview_z_index(&self, id: StableNodeId) -> Option<i32> {
        self.motion_attachment::<ReorderPreviewMap>()?
            .0
            .contains_key(&id)
            .then_some(REORDER_PREVIEW_Z_INDEX)
    }

    /// Start, move or end list `id`'s drag tracks as its preview state changes.
    /// Called before the new visual is stored.
    pub fn sync_reorder_preview_motion(
        &mut self,
        id: StableNodeId,
        had_preview: bool,
        make_drag: impl FnOnce(Option<LayoutBox>, &[LayoutBox]) -> Option<ReorderMotionDrag>,
    ) {
        let rows = self
            .nodes
            .get(id)
            .map(|node| node.hierarchy.children.to_vec())
            .unwrap_or_default();
        let boxes: Option<Vec<LayoutBox>> = rows
            .iter()
            .map(|row| self.component_layout_box(*row))
            .collect();
        let list_bounds = self.component_layout_box(id);
        let drag = boxes.as_deref().and_then(|boxes| {
            let drag = make_drag(list_bounds, boxes)?;
            (boxes.len() == drag.rows
                && drag
                    .carried
                    .as_ref()
                    .map_or(drag.live_gap, |carried| *carried.end() < boxes.len()))
            .then_some(drag)
        });
        if !had_preview && drag.is_none() {
            return;
        }
        let carried = drag.as_ref().and_then(|drag| drag.carried.clone());
        let is_carried = |index: usize| carried.as_ref().is_some_and(|c| c.contains(&index));
        self.sync_reorder_previews(id, &rows, is_carried);
        let Some(drag) = drag else {
            for row in rows {
                self.cancel_component_track(row, REORDER_PREVIEW);
                self.cancel_component_track(row, REORDER_SHIFT);
                self.cancel_component_track(row, REORDER_HIDE);
            }
            return;
        };
        let [dx, dy] = drag.preview_offset;
        let shifts = drag.shifts;
        let node_theme = self.node_theme(id);
        let duration = if self.motion.reduced_motion {
            Duration::ZERO
        } else {
            node_theme.duration(nana_ui_core::MotionRole::OverlayFade)
        };
        let easing = node_theme
            .motion()
            .easing(nana_ui_core::EasingRole::Standard);
        // A track holds its end value until the drag ends and cancels it.
        let hold = crate::AnimationPlayback::running(
            crate::AnimationIteration::ONCE,
            crate::AnimationDirection::Normal,
            crate::AnimationFillMode::Forwards,
        );
        for (index, &row) in rows.iter().enumerate() {
            let logical = self.logical_row_transform(row);
            if carried.as_ref().is_some_and(|c| c.contains(&index)) {
                self.cancel_component_track(row, REORDER_SHIFT);
                let value = crate::MotionValue::Transform(translated(logical, dx, dy));
                // Direct manipulation, not motion: it follows the pointer
                // under reduced motion too. From and to are equal, so the
                // curve never shows.
                self.start_component_track(
                    row,
                    REORDER_PREVIEW,
                    Duration::from_nanos(1),
                    easing,
                    crate::AnimatableProperty::Transform,
                    value,
                    value,
                    crate::MotionInterrupt::Replace,
                    Some(hold),
                );
                if drag.hide_carried {
                    // The host draws what follows the pointer; the row
                    // keeps its box (and the drag's capture) unpainted.
                    let hidden = crate::MotionValue::Scalar(0.0);
                    self.start_component_track(
                        row,
                        REORDER_HIDE,
                        Duration::from_nanos(1),
                        easing,
                        crate::AnimatableProperty::Opacity,
                        hidden,
                        hidden,
                        crate::MotionInterrupt::Replace,
                        Some(hold),
                    );
                }
                continue;
            }
            self.cancel_component_track(row, REORDER_PREVIEW);
            self.cancel_component_track(row, REORDER_HIDE);
            let [sx, sy] = shifts.get(index).copied().unwrap_or([0.0, 0.0]);
            let [tx, ty] = self.reorder_shift_target(row, logical);
            if (tx - sx).abs() <= 1e-3 && (ty - sy).abs() <= 1e-3 {
                continue;
            }
            self.start_component_track(
                row,
                REORDER_SHIFT,
                duration,
                easing,
                crate::AnimatableProperty::Transform,
                crate::MotionValue::Transform(logical),
                crate::MotionValue::Transform(translated(logical, sx, sy)),
                crate::MotionInterrupt::Retarget,
                Some(hold),
            );
        }
    }

    /// Record which of `rows` of a list stack as its preview, and re-extract
    /// the rows whose stacking changes: their subtrees take the level with
    /// them, for paint and hit testing alike. Once when a drag starts and
    /// once when it ends; pointer moves change nothing here.
    fn sync_reorder_previews(
        &mut self,
        list: StableNodeId,
        rows: &[StableNodeId],
        is_carried: impl Fn(usize) -> bool,
    ) {
        let mut changed = Vec::new();
        {
            let previews = self.motion_attachment_mut::<ReorderPreviewMap>();
            previews.0.retain(|row, owner| {
                let keep = *owner != list
                    || rows
                        .iter()
                        .position(|candidate| candidate == row)
                        .is_some_and(&is_carried);
                if !keep {
                    changed.push(*row);
                }
                keep
            });
            for (index, &row) in rows.iter().enumerate() {
                if is_carried(index) && previews.0.insert(row, list).is_none() {
                    changed.push(row);
                }
            }
        }
        for row in changed {
            if self.nodes.contains(row) {
                self.mark_subtree(row, DirtyMask::RENDER | DirtyMask::INPUT);
            }
        }
    }

    /// Where a row's shift track is heading, as `[dx, dy]` from its logical
    /// transform: `[0.0, 0.0]` without one.
    fn reorder_shift_target(&self, row: StableNodeId, logical: PaintTransform) -> [f32; 2] {
        crate::component_animation_id(REORDER_SHIFT, row)
            .and_then(|id| self.motion.presentation.get(id.track_id()))
            .and_then(|overlay| match overlay.track.to {
                crate::MotionTo::Value(crate::MotionValue::Transform(to)) => {
                    Some([to.e - logical.e, to.f - logical.f])
                }
                _ => None,
            })
            .unwrap_or([0.0, 0.0])
    }

    fn logical_row_transform(&self, row: StableNodeId) -> PaintTransform {
        match self.logical_motion_value(row, crate::AnimatableProperty::Transform) {
            Some(crate::MotionValue::Transform(transform)) => transform,
            _ => PaintTransform::default(),
        }
    }

    fn cancel_component_track(&mut self, target: StableNodeId, kind: u64) {
        if let Some(id) = crate::component_animation_id(kind, target) {
            self.cancel_animation(id);
        }
    }
}

/// `transform`, moved by `(dx, dy)` in the space it lands in.
fn translated(transform: PaintTransform, dx: f32, dy: f32) -> PaintTransform {
    PaintTransform {
        e: transform.e + dx,
        f: transform.f + dy,
        ..transform
    }
}
