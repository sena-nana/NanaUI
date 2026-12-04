//! Per-window swapchain backbuffer damage tracking for partial presentation.

use std::collections::HashMap;

use crate::ScenePresentationParameters;
use crate::geometry::PhysicalRect;
use crate::gpu_view::{intersect_physical, union_physical};
use crate::scene_paint::frame_key::FrameKey;
use nana_ui_core::DamageHistory;

/// What a backbuffer was painted to show. Incremental UI and host-texture
/// damage is valid on a preserved backbuffer only between consecutive frames
/// of one scene stream under one configuration; the painter's own retained
/// base asks the same of the same key. The presentation parameters are the
/// window's alone: they are applied when the painted scene is put on the
/// surface, so the painter's base does not depend on them and a backbuffer
/// does.
#[derive(Clone)]
pub(super) struct DamageSceneKey {
    /// Built with the profile the window asks for; the painter keys its own
    /// caches on the one in effect for the frame.
    pub frame: FrameKey,
    pub parameters: ScenePresentationParameters,
}

impl DamageSceneKey {
    fn continues(&self, earlier: &Self) -> bool {
        earlier.frame.same_stream(&self.frame) && earlier.parameters == self.parameters
    }
}

#[derive(Clone)]
pub(super) struct PlannedFrameDamage {
    pub configure_generation: u64,
    pub buffer_index: Option<u32>,
    pub scene_key: DamageSceneKey,
    pub current_frame_damage: Option<PhysicalRect>,
    pub backbuffer_damage: Option<PhysicalRect>,
    pub present_damage: Option<PhysicalRect>,
    pub requested_partial: bool,
    pub next_scene_damage_rev: u64,
    pub next_slot_revisions: HashMap<nana_ui_runtime::TextureSlotName, u64>,
}

#[derive(Default)]
pub(super) struct WindowDamageTracker {
    configure_generation: u64,
    last_scene_key: Option<DamageSceneKey>,
    last_scene_damage_rev: u64,
    slot_revisions: HashMap<nana_ui_runtime::TextureSlotName, u64>,
    history: DamageHistory<PhysicalRect>,
    buffer_last_seq: HashMap<u32, u64>,
}

impl WindowDamageTracker {
    pub(super) fn last_scene_damage_rev(&self) -> u64 {
        self.last_scene_damage_rev
    }

    pub(super) fn slot_revisions(&self) -> &HashMap<nana_ui_runtime::TextureSlotName, u64> {
        &self.slot_revisions
    }

    pub(super) fn reset(&mut self, configure_generation: u64) {
        self.configure_generation = configure_generation;
        self.last_scene_key = None;
        self.last_scene_damage_rev = 0;
        self.slot_revisions.clear();
        self.history.clear();
        self.buffer_last_seq.clear();
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn begin_frame(
        &mut self,
        configure_generation: u64,
        buffer_index: Option<u32>,
        preserved: bool,
        scene_key: DamageSceneKey,
        current_damage: Option<PhysicalRect>,
        next_scene_damage_rev: u64,
        next_slot_revisions: HashMap<nana_ui_runtime::TextureSlotName, u64>,
    ) -> PlannedFrameDamage {
        if self.configure_generation != configure_generation {
            self.reset(configure_generation);
        }

        let physical_size = scene_key.frame.config.viewport.physical_size;
        let viewport_rect = crate::scene_paint::damage::full_rect(physical_size);
        let scene_matches = self
            .last_scene_key
            .as_ref()
            .is_some_and(|last| scene_key.continues(last));
        let current_frame_damage = if scene_matches {
            current_damage.map(|rect| intersect_physical(rect, viewport_rect))
        } else {
            None
        };

        let mut backbuffer_damage = None;
        if preserved
            && let Some(buf_idx) = buffer_index
            && let Some(cur_rect) = current_frame_damage
            && let Some(&prev_seq) = self.buffer_last_seq.get(&buf_idx)
            && let Some(history_rect) = self.history.union_since(
                prev_seq,
                crate::scene_paint::damage::EMPTY_RECT,
                union_physical,
            )
        {
            let combined =
                intersect_physical(union_physical(cur_rect, history_rect), viewport_rect);
            if crate::scene_paint::damage::fits_partial_damage_area(combined, physical_size) {
                backbuffer_damage = Some(combined);
            }
        }

        PlannedFrameDamage {
            configure_generation,
            buffer_index,
            scene_key,
            current_frame_damage,
            backbuffer_damage,
            present_damage: backbuffer_damage,
            requested_partial: backbuffer_damage.is_some(),
            next_scene_damage_rev,
            next_slot_revisions,
        }
    }

    pub(super) fn commit_presented(
        &mut self,
        plan: PlannedFrameDamage,
        direct_presented: bool,
        used_partial: bool,
        used_cached_dest: bool,
    ) {
        if self.configure_generation != plan.configure_generation {
            self.reset(plan.configure_generation);
        }
        let unchanged_frame = plan
            .current_frame_damage
            .is_some_and(crate::scene_paint::damage::is_empty_rect);
        let recorded_delta = if direct_presented
            && (used_partial || !plan.requested_partial || (unchanged_frame && used_cached_dest))
        {
            plan.current_frame_damage
        } else {
            None
        };
        let seq = self.history.record(recorded_delta);

        if let Some(buf_idx) = plan.buffer_index {
            self.buffer_last_seq.insert(buf_idx, seq);
        }
        if direct_presented {
            self.last_scene_key = Some(plan.scene_key);
            self.last_scene_damage_rev = plan.next_scene_damage_rev;
            self.slot_revisions = plan.next_slot_revisions;
        } else {
            self.last_scene_key = None;
            self.last_scene_damage_rev = 0;
            self.slot_revisions.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene_paint::frame_key::{SceneVersion, TargetConfig};
    use crate::{AlphaEncoding, ScenePaintViewport, ScenePresentationProfile};

    fn test_scene_key(width: u32, height: u32, epoch: u64) -> DamageSceneKey {
        let viewport = ScenePaintViewport {
            logical_size: [width as f32, height as f32],
            physical_size: [width, height],
            scale_factor: 1.0,
            scene_origin: [0.0, 0.0],
            target_origin: [0.0, 0.0],
            clear_color: [0.0, 0.0, 0.0, 1.0],
            clear: true,
        };
        let profile = ScenePresentationProfile::new(
            nana_gpu::GpuTextureFormat::BGRA8_UNORM_SRGB,
            crate::ScenePresentationColorSpace::Srgb,
        );
        DamageSceneKey {
            frame: FrameKey {
                config: TargetConfig::new(profile, viewport, AlphaEncoding::Linear, None),
                scene: SceneVersion {
                    stream: 7,
                    instance: 0,
                    presentation_epoch: epoch,
                    damage_rev: 0,
                },
            },
            parameters: ScenePresentationParameters::default(),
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

    fn begin(
        tracker: &mut WindowDamageTracker,
        configure_generation: u64,
        buffer_index: Option<u32>,
        preserved: bool,
        scene_key: DamageSceneKey,
        current_damage: Option<PhysicalRect>,
    ) -> PlannedFrameDamage {
        tracker.begin_frame(
            configure_generation,
            buffer_index,
            preserved,
            scene_key,
            current_damage,
            0,
            HashMap::new(),
        )
    }

    #[test]
    fn tracks_two_and_three_buffer_flip_rings() {
        let mut tracker = WindowDamageTracker::default();
        let key = test_scene_key(1000, 1000, 1);

        // Frame 1 -> buffer 0 (unpreserved initial frame)
        let p1 = begin(
            &mut tracker,
            1,
            Some(0),
            false,
            key.clone(),
            Some(rect(10, 10, 50, 50)),
        );
        assert_eq!(p1.backbuffer_damage, None);
        tracker.commit_presented(p1, true, false, false);

        // Frame 2 -> buffer 1 (unpreserved initial frame, known delta r2)
        let r2 = rect(20, 20, 40, 40);
        let p2 = begin(&mut tracker, 1, Some(1), false, key.clone(), Some(r2));
        assert_eq!(p2.backbuffer_damage, None);
        tracker.commit_presented(p2, true, false, false);

        // Frame 3 -> buffer 2 (unpreserved initial frame on triple buffer, delta r3)
        let r3 = rect(100, 100, 40, 40);
        let p3 = begin(&mut tracker, 1, Some(2), false, key.clone(), Some(r3));
        assert_eq!(p3.backbuffer_damage, None);
        tracker.commit_presented(p3, true, false, false);

        // Frame 4 -> buffer 0 returns (preserved, needs r2 | r3 | r4)
        let r4 = rect(200, 50, 30, 30);
        let p4 = begin(&mut tracker, 1, Some(0), true, key.clone(), Some(r4));
        assert_eq!(p4.backbuffer_damage, Some(rect(20, 20, 210, 120)));
        assert_eq!(p4.present_damage, p4.backbuffer_damage);
        tracker.commit_presented(p4, true, true, false);

        // Frame 5 -> buffer 1 returns (preserved, needs r3 | r4 | r5)
        let r5 = rect(300, 300, 20, 20);
        let p5 = begin(&mut tracker, 1, Some(1), true, key, Some(r5));
        assert_eq!(p5.backbuffer_damage, Some(rect(100, 50, 220, 270)));
    }

    #[test]
    fn resets_on_configure_generation_and_scene_key_change() {
        let mut tracker = WindowDamageTracker::default();
        let key1 = test_scene_key(1000, 1000, 1);

        let p1 = begin(
            &mut tracker,
            1,
            Some(0),
            false,
            key1.clone(),
            Some(rect(10, 10, 20, 20)),
        );
        tracker.commit_presented(p1, true, false, false);
        let p2 = begin(
            &mut tracker,
            1,
            Some(1),
            false,
            key1.clone(),
            Some(rect(30, 30, 20, 20)),
        );
        tracker.commit_presented(p2, true, false, false);

        // Scene key epoch change invalidates partial damage for current frame and breaks ring for buf 0 later.
        let key2 = test_scene_key(1000, 1000, 2);
        let p3 = begin(
            &mut tracker,
            1,
            Some(0),
            true,
            key2.clone(),
            Some(rect(40, 40, 20, 20)),
        );
        assert_eq!(p3.backbuffer_damage, None);
        assert_eq!(p3.current_frame_damage, None);
        tracker.commit_presented(p3, true, false, false);

        // Buffer 1 crosses seq 3 (None), so it must also do a full repaint once.
        let p4 = begin(
            &mut tracker,
            1,
            Some(1),
            true,
            key2.clone(),
            Some(rect(50, 50, 20, 20)),
        );
        assert_eq!(p4.backbuffer_damage, None);
        tracker.commit_presented(p4, true, false, false);

        // Buffer 0 now crosses only seq 4 (Some(r4)) with matching key2 -> partial resumes!
        let p5 = begin(
            &mut tracker,
            1,
            Some(0),
            true,
            key2.clone(),
            Some(rect(60, 60, 20, 20)),
        );
        assert_eq!(p5.backbuffer_damage, Some(rect(50, 50, 30, 30)));
        tracker.commit_presented(p5, true, true, false);

        // Resize bumps configure_generation -> full reset.
        let p6 = begin(
            &mut tracker,
            2,
            Some(0),
            true,
            key2,
            Some(rect(60, 60, 20, 20)),
        );
        assert_eq!(p6.backbuffer_damage, None);
        assert_eq!(tracker.configure_generation, 2);
    }

    #[test]
    fn falls_back_above_area_threshold_and_on_history_overflow() {
        let mut tracker = WindowDamageTracker::default();
        let key = test_scene_key(1000, 1000, 1);

        let p1 = begin(&mut tracker, 1, Some(0), false, key.clone(), None);
        tracker.commit_presented(p1, true, false, false);

        // Large damage >= 75% area falls back cleanly.
        let p2 = begin(
            &mut tracker,
            1,
            Some(0),
            true,
            key.clone(),
            Some(rect(0, 0, 900, 900)),
        );
        assert_eq!(p2.backbuffer_damage, None);
        tracker.commit_presented(p2, true, false, false);

        // Push 35 frames on buffer 1 without touching buffer 0 -> history ring overflows for buffer 0.
        for i in 0..35 {
            let p = begin(
                &mut tracker,
                1,
                Some(1),
                i > 0,
                key.clone(),
                Some(rect(10 + i, 10, 20, 20)),
            );
            let used_partial = p.backbuffer_damage.is_some();
            tracker.commit_presented(p, true, used_partial, false);
        }

        let stale_buf0 = begin(
            &mut tracker,
            1,
            Some(0),
            true,
            key,
            Some(rect(10, 10, 20, 20)),
        );
        assert_eq!(stale_buf0.backbuffer_damage, None);
    }

    #[test]
    fn scene_stream_id_change_invalidates_damage_ring() {
        let mut tracker = WindowDamageTracker::default();
        let mut key_a = test_scene_key(1000, 1000, 1);
        key_a.frame.scene.stream = 101;
        let mut key_b = key_a.clone();
        key_b.frame.scene.stream = 102;

        let p1 = begin(
            &mut tracker,
            1,
            Some(0),
            false,
            key_a.clone(),
            Some(rect(10, 10, 20, 20)),
        );
        tracker.commit_presented(p1, true, false, false);
        let p2 = begin(
            &mut tracker,
            1,
            Some(0),
            true,
            key_a.clone(),
            Some(rect(20, 20, 20, 20)),
        );
        assert_eq!(p2.backbuffer_damage, Some(rect(20, 20, 20, 20)));
        tracker.commit_presented(p2, true, true, false);

        // Switching to a different UiScene stream must invalidate partial damage.
        let p3 = begin(
            &mut tracker,
            1,
            Some(0),
            true,
            key_b,
            Some(rect(30, 30, 20, 20)),
        );
        assert_eq!(p3.backbuffer_damage, None);
    }

    #[test]
    fn commit_presented_advances_and_clears_revision_snapshots() {
        let mut tracker = WindowDamageTracker::default();
        let key = test_scene_key(1000, 1000, 1);
        let slot_a = nana_ui_runtime::TextureSlotName::from("stage");
        let slot_b = nana_ui_runtime::TextureSlotName::from("pip");

        let mut revs1 = HashMap::new();
        revs1.insert(slot_a.clone(), 4);
        let p1 = tracker.begin_frame(1, Some(0), false, key.clone(), None, 10, revs1);
        // Revisions must not advance until commit_presented.
        assert_eq!(tracker.last_scene_damage_rev(), 0);
        assert!(tracker.slot_revisions().is_empty());
        tracker.commit_presented(p1, true, false, false);
        assert_eq!(tracker.last_scene_damage_rev(), 10);
        assert_eq!(tracker.slot_revisions().get(&slot_a), Some(&4));

        // Partial frame with a newly-bound slot advances both scene rev and slots.
        let mut revs2 = HashMap::new();
        revs2.insert(slot_a.clone(), 5);
        revs2.insert(slot_b.clone(), 1);
        let p2 = tracker.begin_frame(
            1,
            Some(0),
            true,
            key.clone(),
            Some(rect(10, 10, 20, 20)),
            12,
            revs2,
        );
        tracker.commit_presented(p2, true, true, false);
        assert_eq!(tracker.last_scene_damage_rev(), 12);
        assert_eq!(tracker.slot_revisions().get(&slot_a), Some(&5));
        assert_eq!(tracker.slot_revisions().get(&slot_b), Some(&1));

        // Non-direct present clears snapshot so next direct frame does a full repaint.
        let p3 = tracker.begin_frame(1, Some(0), true, key, None, 13, HashMap::new());
        tracker.commit_presented(p3, false, false, false);
        assert_eq!(tracker.last_scene_damage_rev(), 0);
        assert!(tracker.slot_revisions().is_empty());
    }

    #[test]
    fn unchanged_frame_with_full_blit_preserves_damage_ring() {
        let mut tracker = WindowDamageTracker::default();
        let key = test_scene_key(1000, 1000, 1);

        // Prime two buffer slots with full presents carrying known scene rects.
        let p1 = begin(
            &mut tracker,
            1,
            Some(0),
            false,
            key.clone(),
            Some(rect(0, 0, 100, 100)),
        );
        tracker.commit_presented(p1, true, false, false);
        let p2 = begin(
            &mut tracker,
            1,
            Some(1),
            false,
            key.clone(),
            Some(rect(0, 0, 100, 100)),
        );
        tracker.commit_presented(p2, true, false, false);

        // Unchanged frame (`EMPTY_RECT`): requested_partial is true, and when the painter
        // ran a full blit from `dest.color` (`used_cached_dest = true`), slot 0 has a
        // complete frame and history must NOT be poisoned with `None`.
        let p3 = begin(
            &mut tracker,
            1,
            Some(0),
            true,
            key.clone(),
            Some(crate::scene_paint::damage::EMPTY_RECT),
        );
        assert!(p3.requested_partial);
        tracker.commit_presented(p3, true, false, true);

        // Subsequent partial edit on slot 1 only needs the new edit rect (no full-window fallback).
        let p4 = begin(
            &mut tracker,
            1,
            Some(1),
            true,
            key,
            Some(rect(10, 10, 20, 20)),
        );
        assert_eq!(p4.backbuffer_damage, Some(rect(10, 10, 20, 20)));
    }

    #[test]
    fn unchanged_frame_with_full_redraw_fallback_invalidates_damage_ring() {
        let mut tracker = WindowDamageTracker::default();
        let key = test_scene_key(1000, 1000, 1);

        let p1 = begin(
            &mut tracker,
            1,
            Some(0),
            false,
            key.clone(),
            Some(rect(0, 0, 100, 100)),
        );
        tracker.commit_presented(p1, true, false, false);
        let p2 = begin(
            &mut tracker,
            1,
            Some(1),
            false,
            key.clone(),
            Some(rect(0, 0, 100, 100)),
        );
        tracker.commit_presented(p2, true, false, false);

        // When `frame_damage_for_scene` returned `EMPTY_RECT` (`requested_partial == true`)
        // yet `paint_recorded` fell back to a full redraw (`used_partial = false`,
        // `used_cached_dest = false`), ring history must record `None` so sibling slot 1
        // falls back to a full repaint instead of assuming `EMPTY_RECT`.
        let p3 = begin(
            &mut tracker,
            1,
            Some(0),
            true,
            key.clone(),
            Some(crate::scene_paint::damage::EMPTY_RECT),
        );
        assert!(p3.requested_partial);
        tracker.commit_presented(p3, true, false, false);

        let p4 = begin(
            &mut tracker,
            1,
            Some(1),
            true,
            key,
            Some(rect(10, 10, 20, 20)),
        );
        assert_eq!(p4.backbuffer_damage, None);
    }
}
