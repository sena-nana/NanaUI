use std::sync::Arc;

use nana_ui_runtime::{
    AccessibilityDelta, AppContext, DocumentId, FrameStage, FrameworkError, LayoutViewport,
    StableNodeId, SystemWork, TextShaper,
};

use nana_ui_scene::{SceneDelta, SceneDeltaStats, UiScene};

const MAX_FRAME_PASSES: usize = 8;

/// One backend-neutral retained document and its incrementally extracted scene.
///
/// Canonical hosts call [`Self::flush`] with a viewport and text shaper; this
/// owner guarantees text, layout, hit-test, accessibility, and render
/// extraction are drained in the same bounded frame transaction.
pub struct RuntimeDocument {
    context: AppContext,
    document: DocumentId,
    scene: Arc<UiScene>,
    viewport: Option<LayoutViewport>,
    accessibility_enabled: bool,
    #[cfg(any(test, feature = "layout-verify"))]
    audit_records: nana_ui_scene_ir::NodeMap<nana_ui_scene_ir::ExtractedNode>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeFrameUpdate {
    pub generation: u64,
    /// Canonical layout revision shared by the Scene, hit-test and
    /// accessibility projections for this flush. It is independent from the
    /// world mutation generation above, so paint-only work keeps it stable.
    pub layout_generation: u64,
    pub passes: usize,
    /// Whether this flush applied an authored cursor declaration change.
    pub cursor_changed: bool,
    pub scene: SceneDelta,
    pub accessibility: AccessibilityDelta,
}

impl RuntimeFrameUpdate {
    pub fn is_idle(&self) -> bool {
        self.passes == 0
    }
}

/// Shape-then-relayout rounds a frame runs after its layout before it stops:
/// enough for a wrap to widen a box that widens another wrap, bounded so a
/// layout that never settles cannot hold the frame.
const POST_LAYOUT_SHAPE_PASSES: usize = 4;

impl RuntimeDocument {
    pub fn new(document: DocumentId) -> Self {
        Self::with_context(document, AppContext::new())
    }

    fn with_context(document: DocumentId, context: AppContext) -> Self {
        let mut context = context;
        context.enable_scene_origin_runs();
        Self {
            context,
            document,
            scene: Arc::new(UiScene::new()),
            viewport: None,
            accessibility_enabled: true,
            #[cfg(any(test, feature = "layout-verify"))]
            audit_records: nana_ui_scene_ir::NodeMap::default(),
        }
    }

    pub const fn document(&self) -> DocumentId {
        self.document
    }

    pub const fn accessibility_enabled(&self) -> bool {
        self.accessibility_enabled
    }

    /// Enable or disable per-frame accessibility delta projection.
    ///
    /// Hosted windows keep this `false` until native assistive technology
    /// requests the initial tree; the host triggers a full snapshot once
    /// activated. Headless and test documents default to `true`.
    pub fn set_accessibility_enabled(&mut self, enabled: bool) {
        self.accessibility_enabled = enabled;
    }

    pub fn context(&self) -> &AppContext {
        &self.context
    }

    pub fn context_mut(&mut self) -> &mut AppContext {
        &mut self.context
    }

    pub fn scene(&self) -> &UiScene {
        &self.scene
    }

    /// Immutable frame snapshot shared with a renderer without cloning the
    /// primitive stream. The next mutation uses copy-on-write if still in use.
    pub fn shared_scene(&self) -> Arc<UiScene> {
        Arc::clone(&self.scene)
    }

    /// Lightweight compositor present clock. Does not run style/layout.
    /// `now` is host time; a paused document keeps the time it holds.
    pub fn sync_presentation_clock(&mut self, now: std::time::Duration) {
        self.context.sync_presentation_clock(now);
    }

    /// The visible time-sampled host-texture nodes of this document, with the
    /// slot each samples and the resource time this frame shows (Issue #303).
    /// Read it in `prepare_window_frame`, after the presentation clock is
    /// synced and before the flush, and publish each slot's frame for that
    /// time. Empty when the document has no such node.
    pub fn media_sample_requests(&self) -> Vec<nana_ui_runtime::MediaSampleRequest> {
        self.context
            .world()
            .media_sample_requests(Some(self.document))
    }

    /// Host hook after device/surface generation changes.
    pub fn set_surface_generation(&mut self, generation: u64) {
        Arc::make_mut(&mut self.scene).set_surface_generation(generation);
    }

    /// Whether the compositor has something to show at a later clock. A
    /// document whose presentation time is paused has nothing: its motion,
    /// layer holds and live glyphs all read the time it holds, so it stays
    /// on demand until something else changes (Issue #300).
    pub fn compositor_needs_tick(&self) -> bool {
        self.context.world().presentation_advancing() && self.scene.compositor_needs_tick()
    }

    /// Whether a sliced layout left subtrees out of view to place (see
    /// `AppContext::set_layout_slice_budget`): the host runs another frame,
    /// whose flush continues it.
    pub fn layout_pending(&self) -> bool {
        self.context.layout_pending(self.document)
    }

    /// Drain one Runtime frame: host shaping, framework layout. A viewport
    /// change lays out the roots again and the boxes that consume the axis it
    /// moved on, and reuses every subtree the new size did not reach.
    pub fn flush(
        &mut self,
        viewport: LayoutViewport,
        shaper: &mut impl TextShaper,
    ) -> Result<RuntimeFrameUpdate, FrameworkError> {
        let document = self.document;
        let viewport_changed = self.viewport != Some(viewport);
        // A sliced layout left subtrees to place: this frame continues it,
        // edits or not.
        let pending = self.context.layout_pending(document);
        let mut force_layout = viewport_changed || pending;
        self.context.observe_text_shaper(shaper);
        let update = self.flush_loop(viewport_changed || pending, |context, work| {
            context.reconcile_focus(&work.focus_ime);
            context.shape_text(&work.text, shaper)?;
            // Text shaping can discover an intrinsic metric change and emit a
            // typed seed after the work batch was drained. Merge those seeds
            // before deciding whether this pass needs layout.
            let mut seeds = work.layout_frontier_seeds.clone();
            seeds.extend(context.take_layout_frontier_seeds(document));
            if force_layout || !seeds.is_empty() {
                if viewport_changed && force_layout {
                    context.layout_document_for_viewport(document, viewport, &seeds)?;
                } else {
                    context.layout_document_with_frontier(document, viewport, &seeds)?;
                }
                // Re-shape only the relayout scope: nodes outside it keep
                // shapes that already match their unchanged boxes. A shape
                // that moves layout relays out, and that pass's scope is
                // shaped in turn: text that a relayout widened (a row that
                // stacked) wraps at its new width in this frame. Using
                // `shape_text_for_last_layout_scope` keeps `last_layout_scope`
                // readable after `flush()` for development overlays without
                // cloning it.
                for _ in 0..POST_LAYOUT_SHAPE_PASSES {
                    if !context.shape_text_for_last_layout_scope(shaper)? {
                        break;
                    }
                    // Shaping re-dirtied layout (a wrap that changed a text's
                    // height, empty-state padding, modal presentations). Each
                    // of those queued its own typed cause, and the frontier
                    // from it reaches every box the change moves. Seeding the
                    // whole scope again with an all-dependency cause would
                    // lay out every touched ancestor's subtree a second time.
                    let seeds = context.take_layout_frontier_seeds(document);
                    if seeds.is_empty() {
                        break;
                    }
                    context.layout_document_with_frontier(document, viewport, &seeds)?;
                }
                force_layout = false;
            }
            Ok(())
        })?;
        // Publish the viewport only after the canonical frame settles. A failed
        // frame must retry layout for the same requested viewport.
        self.viewport = Some(viewport);
        Ok(update)
    }

    /// Drain one frame. `run_text_and_layout` may shape dirty text and commit
    /// layout writeback through the public `AppContext` mutation boundary.
    pub fn flush_with(
        &mut self,
        run_text_and_layout: impl FnMut(&mut AppContext, &SystemWork) -> Result<(), FrameworkError>,
    ) -> Result<RuntimeFrameUpdate, FrameworkError> {
        self.flush_loop(false, run_text_and_layout)
    }

    fn flush_loop(
        &mut self,
        mut force_pass: bool,
        mut run_text_and_layout: impl FnMut(&mut AppContext, &SystemWork) -> Result<(), FrameworkError>,
    ) -> Result<RuntimeFrameUpdate, FrameworkError> {
        let mut passes = 0;
        let mut accessibility_dirty = SortedIds::default();
        let mut accessibility_removed = SortedIds::default();
        let mut consumed = Vec::new();
        let mut render_dirty = SortedIds::default();
        let mut render_removed = SortedIds::default();
        let mut hit_dirty: Vec<StableNodeId> = Vec::new();
        let mut hit_scroll_updates: Vec<(StableNodeId, [f32; 2])> = Vec::new();
        let mut hit_origin_only = SortedIds::default();
        let mut hit_origin_blocked = SortedIds::default();
        let mut hit_geometry_changed = false;
        let mut accessibility_subtrees = SortedIds::default();
        let mut accessibility_moved = SortedIds::default();
        let mut accessibility_scrolled = SortedIds::default();
        let mut transform_kept: Vec<StableNodeId> = Vec::new();
        let mut layout_moved: Vec<StableNodeId> = Vec::new();
        let mut layout_reshaped: Vec<StableNodeId> = Vec::new();

        self.context.begin_frame_profile();
        loop {
            let work = self.context.take_system_work_for(self.document);
            if work.is_empty() && !force_pass {
                break;
            }
            force_pass = false;
            if passes == MAX_FRAME_PASSES {
                consumed.push(work);
                restore_work(&mut self.context, consumed);
                self.context.finish_frame_profile();
                // The host reports the failure (rate-limited); count each one.
                nana_diagnostics::metric!(
                    nana_diagnostics::framework::runtime::FLUSH_DID_NOT_SETTLE
                );
                return Err(FrameworkError::FrameDidNotSettle);
            }
            passes += 1;
            if let Err(error) = self.context.resolve_styles(&work.style) {
                consumed.push(work);
                restore_work(&mut self.context, consumed);
                self.context.finish_frame_profile();
                nana_diagnostics::metric!(nana_diagnostics::framework::runtime::FLUSH_FAILED);
                return Err(error);
            }
            if let Err(error) = run_text_and_layout(&mut self.context, &work) {
                consumed.push(work);
                restore_work(&mut self.context, consumed);
                self.context.finish_frame_profile();
                nana_diagnostics::metric!(nana_diagnostics::framework::runtime::FLUSH_FAILED);
                return Err(error);
            }
            // Hit-test work is accumulated and applied once after the loop
            // settles. Text/layout feedback can re-dirty the same nodes across
            // passes, and rebuilding per pass paid for the index N times while
            // only the last result was ever observable.
            hit_scroll_updates.extend(self.context.take_scroll_hit_updates());
            hit_dirty.extend_from_slice(&work.input_hit_test);
            accumulate_hit_origin_only(&mut hit_origin_only, &mut hit_origin_blocked, &work);
            hit_geometry_changed |= self.context.take_style_hit_changed()
                || !work.layout_frontier_seeds.is_empty()
                || !work.transform.is_empty()
                || !work.transform_kept.is_empty()
                || !work.state.is_empty();
            if self.accessibility_enabled {
                // Same seed rule as `project_accessibility_delta`: hit-test and
                // transform subtrees moved in viewport space, scheduled-layout
                // nodes did not. The retained layout writer supplies the exact
                // moved nodes through `WriteLayout`. A box layout only moved with
                // its parent is no subtree seed in the pass that moved it.
                // A box only its own scroll marked keeps what it holds in its
                // scrolled space: of that, only what does not scroll with it
                // projects again.
                // Every list is ascending, so each subset lands already
                // sorted and merges into the frame's sets in linear time.
                let mut moved_now = Vec::new();
                let mut scrolled_now = Vec::new();
                let mut subtree_now = Vec::new();
                for &id in &work.input_hit_test {
                    if work.accessibility_moved.binary_search(&id).is_ok() {
                        moved_now.push(id);
                    } else if work.accessibility_scrolled.binary_search(&id).is_ok() {
                        scrolled_now.push(id);
                    } else {
                        subtree_now.push(id);
                    }
                }
                // A transform that gave what its box holds the same space is no
                // subtree seed: its box is in `accessibility_moved` by its INPUT.
                let transform_now: Vec<_> = work
                    .transform
                    .iter()
                    .filter(|id| work.transform_kept.binary_search(id).is_err())
                    .copied()
                    .collect();
                let subtree_now = union_sorted(&subtree_now, &transform_now);
                accessibility_moved.merge_slice(&moved_now);
                accessibility_scrolled.merge_slice(&scrolled_now);
                accessibility_subtrees.merge_slice(&subtree_now);
                transform_kept.extend_from_slice(&work.transform_kept);
                layout_moved.extend_from_slice(&work.layout_moved);
                layout_reshaped.extend_from_slice(&work.layout_reshaped);

                accessibility_dirty.merge_slice(&work.accessibility);
                accessibility_removed.merge_slice(&work.accessibility_removals);
            }
            render_dirty.merge_slice(&work.render_extraction);
            render_removed.merge_slice(&work.render_removals);
            consumed.push(work);
        }
        let (mut candidate_runs, retired_runs) = self.context.take_scene_origin_runs(self.document);
        if !retired_runs.is_empty() {
            let retired: std::collections::HashSet<_> = retired_runs.iter().copied().collect();
            candidate_runs.retain(|run| !retired.contains(&run.id));
        }
        self.apply_hit_test_work(
            hit_dirty,
            hit_origin_only.as_slice(),
            &candidate_runs,
            hit_scroll_updates,
            hit_geometry_changed,
        );
        let generation = self.context.world().generation();
        let mut accessibility = AccessibilityDelta {
            generation,
            updated: Vec::new(),
            removed: Vec::new(),
        };
        if self.accessibility_enabled
            && (!accessibility_dirty.is_empty()
                || !accessibility_removed.is_empty()
                || !accessibility_subtrees.is_empty()
                || !accessibility_moved.is_empty()
                || !accessibility_scrolled.is_empty())
        {
            let started = std::time::Instant::now();
            // A box one pass moved and another scrolled is neither alone: its
            // subtree projects again.
            let both = intersection_sorted(
                accessibility_moved.as_slice(),
                accessibility_scrolled.as_slice(),
            );
            accessibility_subtrees.merge_slice(&both);
            let work = SystemWork {
                generation,
                accessibility: accessibility_dirty.into_vec(),
                accessibility_removals: accessibility_removed.into_vec(),
                accessibility_moved: difference_sorted(
                    accessibility_moved.as_slice(),
                    accessibility_subtrees.as_slice(),
                ),
                accessibility_scrolled: difference_sorted(
                    accessibility_scrolled.as_slice(),
                    accessibility_subtrees.as_slice(),
                ),
                layout_moved: {
                    layout_moved.sort_unstable();
                    layout_moved.dedup();
                    layout_moved
                },
                layout_reshaped: {
                    layout_reshaped.sort_unstable();
                    layout_reshaped.dedup();
                    layout_reshaped
                },
                transform_kept: {
                    transform_kept.sort_unstable();
                    transform_kept.dedup();
                    transform_kept
                },
                input_hit_test: union_sorted(
                    accessibility_subtrees.as_slice(),
                    &union_sorted(
                        accessibility_moved.as_slice(),
                        accessibility_scrolled.as_slice(),
                    ),
                ),
                hit_origin_only: hit_origin_only.as_slice().to_vec(),
                ..Default::default()
            };
            accessibility = self.context.world().project_accessibility_delta(&work);
            self.context
                .time_stage_duration(FrameStage::Accessibility, started.elapsed());
        }
        // Project only the final retained state, once per node. In particular,
        // do not clone the scene or walk its primitive stream on an idle flush.
        let scene = if render_dirty.is_empty() && render_removed.is_empty() {
            SceneDelta {
                stats: SceneDeltaStats {
                    primitive_count: self.scene.primitive_count(),
                    ..Default::default()
                },
                ..Default::default()
            }
        } else {
            let started = std::time::Instant::now();
            // A node layout only moved keeps the record the scene holds.
            let render_ids = render_dirty.into_vec();
            let mut trusted_runs = Vec::new();
            let mut untrusted_runs = Vec::new();
            let mut skipped_members = Vec::new();
            if !candidate_runs.is_empty() {
                // The run acceptance asks two memberships per member; a
                // dense bitmap answers them without hashing or a hash table
                // allocation, and falls back to a set for sparse ids.
                let render_set = NodeMembership::from_sorted(render_ids.iter().copied());
                let pure_move_members =
                    NodeMembership::from_sorted(hit_origin_only.as_slice().iter().copied());
                for run in candidate_runs {
                    // A retained run handle says only that the membership is
                    // unchanged. Skip a member's extraction only when this
                    // frame still proves that its own record is pure movement.
                    let active = self.scene.move_run_active(run.id)
                        && run.members.iter().all(|member| {
                            pure_move_members.contains(member)
                                && render_set.contains(member)
                                && !render_removed.contains(member)
                        });
                    if active {
                        skipped_members.extend(run.members.iter().copied());
                        trusted_runs.push(run);
                    } else {
                        untrusted_runs.push(run);
                    }
                }
            }
            skipped_members.sort_unstable();
            skipped_members.dedup();
            let held = &self.scene;
            #[cfg(not(any(test, feature = "layout-verify")))]
            let (extracted, moved) = self.context.world().extract_nodes_reusing_skipping(
                &render_ids,
                &skipped_members,
                |id| held.node_reuse_info(id),
            );
            #[cfg(any(test, feature = "layout-verify"))]
            let (extracted, moved) = {
                let audit = &self.audit_records;
                let (extracted, moved) = self.context.world().extract_nodes_reusing_skipping(
                    &render_ids,
                    &skipped_members,
                    |id| {
                        let mut info = held.node_reuse_info(id)?;
                        info.audit_record = audit.get(&id);
                        Some(info)
                    },
                );
                for id in render_removed.as_slice() {
                    self.audit_records.remove(id);
                }
                for m in &moved {
                    if let Some(rec) = self.audit_records.get_mut(&m.id) {
                        rec.local_layout = m.local_layout;
                        rec.layout_frame = m.layout_frame;
                        rec.extracted_layout = m.extracted_layout;
                        rec.layout.width = m.layout.width;
                        rec.layout.height = m.layout.height;
                    }
                }
                for rec in &extracted {
                    self.audit_records.insert(rec.id, rec.clone());
                }
                (extracted, moved)
            };
            self.context.record_extract_reusing(&extracted, &moved);
            let (moved, accepted_runs) = partition_scene_move_runs(
                |member| {
                    self.scene
                        .node_local_layout(member)
                        .map(|layout| [layout.x, layout.y])
                },
                moved,
                untrusted_runs,
            );
            let mut move_runs = trusted_runs;
            move_runs.extend(accepted_runs);
            // Applying the delta to the retained scene is part of Extract, not
            // free: it walks the extracted nodes, rebuilds their primitives,
            // and copy-on-writes the scene when a renderer still holds the
            // previous frame. Timing only `extract_nodes` left that outside
            // every `FrameStage`, so a large reflow frame reported roughly
            // half its real cost to the Issue #8 contract.
            // The installed theme's focus ring is read while primitives are
            // built, so it is in place before this delta; a theme install
            // re-extracts every node, so every ring follows in this frame.
            let focus_ring = self.context.world().theme_metrics().focus_ring;
            let effects = self.context.world().theme().effects();
            let retained = Arc::make_mut(&mut self.scene);
            retained.set_focus_ring(focus_ring);
            retained.set_effects(effects);
            let scene = retained.apply_delta_with_move_runs(
                extracted,
                moved,
                move_runs,
                retired_runs,
                render_removed.into_vec(),
            );
            #[cfg(any(test, feature = "layout-verify"))]
            for &id in &skipped_members {
                if let Some(rec) = self.audit_records.get_mut(&id)
                    && let Some(local) = retained.node_local_layout(id)
                {
                    rec.local_layout = local;
                }
            }
            self.context
                .time_stage_duration(FrameStage::Extract, started.elapsed());
            scene
        };
        // The installed theme shapes every corner and elevation shadow the
        // scene paints. A theme install marks every node for render, so this
        // lands with that delta.
        let corner_shape = self.context.world().theme_metrics().corner_shape;
        if self.scene.corner_shape() != corner_shape {
            Arc::make_mut(&mut self.scene).set_corner_shape(corner_shape);
        }
        let effects = self.context.world().theme().effects();
        if self.scene.effects() != effects {
            Arc::make_mut(&mut self.scene).set_effects(effects);
        }
        {
            let world = self.context.world();
            let presentation = world.presentation_store();
            let descriptors = world.motion_descriptors();
            let now = world.animation_now();
            let frame_interval = world.presentation_frame_interval();
            // Font-axis overlays are the style's, read when it resolves; only
            // compositor ones are the scene's to present.
            if self
                .scene
                .compositor_needs_presentation(presentation, now, Some(descriptors))
            {
                // `context` and `scene` are disjoint: bind compositor overlays
                // from the live stores. Cloning the descriptor slab would copy
                // Occupied boxes / keyframes every compositor-only frame.
                let scene = Arc::make_mut(&mut self.scene);
                scene.set_presentation_frame_interval(frame_interval);
                scene.apply_presentation(presentation, now, Some(descriptors));
            }
        }
        self.context.finish_frame_profile();
        if passes > 0 {
            nana_diagnostics::metric!(
                nana_diagnostics::framework::runtime::FLUSH_PASSES,
                passes as u64
            );
        }
        let cursor_changed = self.context.take_window_cursor_dirty();
        Ok(RuntimeFrameUpdate {
            generation,
            layout_generation: self.context.world().layout_generation(),
            passes,
            cursor_changed,
            scene,
            accessibility,
        })
    }

    /// Bring the hit index up to date once for the settled frame.
    ///
    /// `dirty` is the INPUT set, which layout writeback marks on exactly the
    /// nodes whose box moved. Scheduled-layout nodes are deliberately not used:
    /// layout invalidation propagates to ancestors, so patching from it would
    /// rebuild from the document root for any leaf resize.
    ///
    /// Pure scrolling patches entry transforms in place. Otherwise the changed
    /// subtrees are spliced, and only a structural change the splice cannot
    /// express falls back to a full document rebuild.
    fn apply_hit_test_work(
        &mut self,
        mut dirty: Vec<StableNodeId>,
        origin_only: &[StableNodeId],
        origin_runs: &[nana_ui_scene_ir::ExtractedMoveRun],
        scroll_updates: Vec<(StableNodeId, [f32; 2])>,
        geometry_changed: bool,
    ) {
        if dirty.is_empty() && origin_runs.is_empty() {
            return;
        }
        dirty.sort_unstable();
        dirty.dedup();
        let run_started = std::time::Instant::now();
        let handled = self
            .context
            .apply_hit_origin_runs(self.document, origin_runs, origin_only);
        if !origin_runs.is_empty() {
            self.context
                .time_stage_duration(FrameStage::HitTest, run_started.elapsed());
        }
        if !handled.is_empty() {
            dirty.retain(|id| handled.binary_search(id).is_err());
        }
        if !dirty.is_empty()
            && !geometry_changed
            && self
                .context
                .hit_test_work_is_scroll_only(&dirty, &scroll_updates)
        {
            for (scroller, delta) in scroll_updates {
                self.context
                    .update_hit_test_scroll(self.document, scroller, delta);
            }
        } else if !dirty.is_empty() {
            self.context
                .rebuild_hit_test_for_origin_only(self.document, &dirty, origin_only);
        }
        if !dirty.is_empty() {
            let prune_started = std::time::Instant::now();
            self.context.prune_hit_origin_runs(self.document, &dirty);
            self.context
                .time_stage_duration(FrameStage::HitTest, prune_started.elapsed());
        }
    }
}

fn partition_scene_move_runs(
    local_before: impl Fn(StableNodeId) -> Option<[f32; 2]>,
    mut moved: Vec<nana_ui_scene_ir::ExtractedMove>,
    candidates: Vec<nana_ui_scene_ir::ExtractedMoveRun>,
) -> (
    Vec<nana_ui_scene_ir::ExtractedMove>,
    Vec<nana_ui_scene_ir::ExtractedMoveRun>,
) {
    if candidates.is_empty() {
        return (moved, Vec::new());
    }
    let mut by_id = nana_ui_scene_ir::NodeMap::default();
    for (index, entry) in moved.iter().enumerate() {
        by_id.insert(entry.id, index);
    }
    let valid: Vec<_> = candidates
        .into_iter()
        .filter(|run| {
            let mut unique = nana_ui_scene_ir::NodeSet::default();
            run.members.len() >= 2
                && run.members.iter().all(|&member| unique.insert(member))
                && run.members.iter().all(|&member| {
                    by_id.get(&member).is_some_and(|&index| {
                        moved[index].layout_frame == nana_ui_scene_ir::LayoutFrame::Parent
                    })
                })
        })
        .collect();
    let mut owner = std::collections::HashMap::<StableNodeId, u64>::new();
    let mut members_by_id = std::collections::HashMap::<u64, Arc<[StableNodeId]>>::new();
    let mut conflicts = std::collections::HashSet::<u64>::new();
    for run in &valid {
        if let Some(previous) = members_by_id.get(&run.id) {
            if *previous != run.members {
                conflicts.insert(run.id);
            }
        } else {
            members_by_id.insert(run.id, Arc::clone(&run.members));
        }
        for &member in run.members.iter() {
            if let Some(&previous) = owner.get(&member)
                && previous != run.id
            {
                conflicts.insert(previous);
                conflicts.insert(run.id);
            } else {
                owner.insert(member, run.id);
            }
        }
    }
    // A retired update was already removed before this call. The remaining
    // run must still reach the exact final local box from the Scene's base,
    // in update order. Otherwise a later pass's delta alone would be applied
    // over a Scene that never saw the earlier pass.
    let mut predicted: nana_ui_scene_ir::NodeMap<[f32; 2]> = Default::default();
    for run in &valid {
        if conflicts.contains(&run.id) {
            continue;
        }
        for &member in run.members.iter() {
            let mut current = match predicted.get(&member).copied() {
                Some(current) => current,
                None => match local_before(member) {
                    Some(local) => local,
                    None => {
                        conflicts.insert(run.id);
                        continue;
                    }
                },
            };
            current[0] += run.delta[0];
            current[1] += run.delta[1];
            predicted.insert(member, current);
        }
    }
    for run in &valid {
        if conflicts.contains(&run.id) {
            continue;
        }
        let matches_final = run.members.iter().all(|member| {
            let Some(&index) = by_id.get(member) else {
                return false;
            };
            let final_layout = moved[index].local_layout;
            predicted.get(member).is_some_and(|predicted| {
                predicted[0].to_bits() == final_layout.x.to_bits()
                    && predicted[1].to_bits() == final_layout.y.to_bits()
            })
        });
        if !matches_final {
            conflicts.insert(run.id);
        }
    }
    let mut covered = nana_ui_scene_ir::NodeSet::default();
    let mut accepted = Vec::new();
    for run in valid {
        if conflicts.contains(&run.id) {
            continue;
        }
        covered.extend(run.members.iter().copied());
        accepted.push(run);
    }
    moved.retain(|entry| !covered.contains(&entry.id));
    (moved, accepted)
}

fn restore_work(context: &mut AppContext, consumed: Vec<SystemWork>) {
    for work in consumed {
        context.restore_system_work(work);
    }
}

/// Accumulate move-only evidence across a frame's passes. Once any work names
/// a node for another reason, a later layout pass cannot re-certify it.
fn accumulate_hit_origin_only(
    hit_origin_only: &mut SortedIds,
    blocked: &mut SortedIds,
    work: &SystemWork,
) {
    // Distinct ids this pass named for any reason, ascending: the pass's
    // lists are ascending, so each merges in linear time.
    let mut noted = SortedIds::default();
    for list in [
        &work.style,
        &work.state,
        &work.text,
        &work.transform,
        &work.transform_kept,
        &work.input_hit_test,
        &work.focus_ime,
        &work.accessibility,
        &work.render_extraction,
    ] {
        noted.merge_slice(list);
    }
    // The drain pushes frontier seeds in dirty-id order, then appends its
    // separately sorted leftover seeds, so the concatenation is not sorted.
    let mut seeds: Vec<_> = work
        .layout_frontier_seeds
        .iter()
        .map(|seed| seed.node)
        .collect();
    seeds.sort_unstable();
    seeds.dedup();
    noted.merge_slice(&seeds);
    let mut origin = 0usize;
    for &id in noted.as_slice() {
        while origin < work.hit_origin_only.len() && work.hit_origin_only[origin] < id {
            origin += 1;
        }
        let origin_moved = work.hit_origin_only.get(origin) == Some(&id);
        if blocked.contains(&id) {
            continue;
        }
        if origin_moved {
            hit_origin_only.insert(id);
        } else {
            hit_origin_only.remove(&id);
            blocked.insert(id);
        }
    }
}

/// Ascending, duplicate-free node ids accumulated over a frame's layout
/// passes. Every pass list is ascending, so merging them is linear where a
/// balanced-tree set paid a lookup and a rebalance per id.
#[derive(Default)]
struct SortedIds(Vec<StableNodeId>);

impl SortedIds {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn as_slice(&self) -> &[StableNodeId] {
        &self.0
    }

    fn into_vec(self) -> Vec<StableNodeId> {
        self.0
    }

    fn contains(&self, id: &StableNodeId) -> bool {
        self.0.binary_search(id).is_ok()
    }

    /// Insert one id, keeping the order. Ascending ids append in O(1).
    fn insert(&mut self, id: StableNodeId) {
        match self.0.last().copied() {
            Some(last) if last == id => return,
            Some(last) if last < id => {
                self.0.push(id);
                return;
            }
            _ => {}
        }
        if let Err(index) = self.0.binary_search(&id) {
            self.0.insert(index, id);
        }
    }

    fn remove(&mut self, id: &StableNodeId) {
        if let Ok(index) = self.0.binary_search(id) {
            self.0.remove(index);
        }
    }

    /// Union with another ascending, duplicate-free id list.
    fn merge_slice(&mut self, ids: &[StableNodeId]) {
        if ids.is_empty() {
            return;
        }
        debug_assert!(
            ids.windows(2).all(|pair| pair[0] < pair[1]),
            "pass ids must be ascending and unique"
        );
        if self.0.is_empty() {
            self.0.extend_from_slice(ids);
            return;
        }
        if self.0.last() < ids.first() {
            self.0.extend_from_slice(ids);
            return;
        }
        let mut merged = Vec::with_capacity(self.0.len() + ids.len());
        let (mut left, mut right) = (0usize, 0usize);
        while left < self.0.len() && right < ids.len() {
            match self.0[left].cmp(&ids[right]) {
                std::cmp::Ordering::Less => {
                    merged.push(self.0[left]);
                    left += 1;
                }
                std::cmp::Ordering::Greater => {
                    merged.push(ids[right]);
                    right += 1;
                }
                std::cmp::Ordering::Equal => {
                    merged.push(self.0[left]);
                    left += 1;
                    right += 1;
                }
            }
        }
        merged.extend_from_slice(&self.0[left..]);
        merged.extend_from_slice(&ids[right..]);
        self.0 = merged;
    }
}

/// Ascending union of two ascending, duplicate-free id lists.
fn union_sorted(a: &[StableNodeId], b: &[StableNodeId]) -> Vec<StableNodeId> {
    let mut out = Vec::with_capacity(a.len() + b.len());
    let (mut left, mut right) = (0usize, 0usize);
    while left < a.len() && right < b.len() {
        match a[left].cmp(&b[right]) {
            std::cmp::Ordering::Less => {
                out.push(a[left]);
                left += 1;
            }
            std::cmp::Ordering::Greater => {
                out.push(b[right]);
                right += 1;
            }
            std::cmp::Ordering::Equal => {
                out.push(a[left]);
                left += 1;
                right += 1;
            }
        }
    }
    out.extend_from_slice(&a[left..]);
    out.extend_from_slice(&b[right..]);
    out
}

/// Ascending intersection of two ascending, duplicate-free id lists.
fn intersection_sorted(a: &[StableNodeId], b: &[StableNodeId]) -> Vec<StableNodeId> {
    let mut out = Vec::new();
    let (mut left, mut right) = (0usize, 0usize);
    while left < a.len() && right < b.len() {
        match a[left].cmp(&b[right]) {
            std::cmp::Ordering::Less => left += 1,
            std::cmp::Ordering::Greater => right += 1,
            std::cmp::Ordering::Equal => {
                out.push(a[left]);
                left += 1;
                right += 1;
            }
        }
    }
    out
}

/// Ascending difference `a - b` of two ascending, duplicate-free id lists.
fn difference_sorted(a: &[StableNodeId], b: &[StableNodeId]) -> Vec<StableNodeId> {
    let mut out = Vec::with_capacity(a.len());
    let (mut left, mut right) = (0usize, 0usize);
    while left < a.len() && right < b.len() {
        match a[left].cmp(&b[right]) {
            std::cmp::Ordering::Less => {
                out.push(a[left]);
                left += 1;
            }
            std::cmp::Ordering::Greater => right += 1,
            std::cmp::Ordering::Equal => {
                left += 1;
                right += 1;
            }
        }
    }
    out.extend_from_slice(&a[left..]);
    out
}

/// Dense membership for one frame's ascending node ids: a word per 64 ids,
/// with a hash set fallback for id ranges too sparse to dense-index.
enum NodeMembership {
    Dense(Vec<u64>),
    Sparse(nana_ui_scene_ir::NodeSet),
}

impl NodeMembership {
    /// The same bounded dense span the runtime tables use. Beyond it, ids
    /// stay in the overflow set.
    const DENSE_LIMIT: u64 = 1 << 24;

    fn from_sorted(
        ids: impl DoubleEndedIterator<Item = StableNodeId> + ExactSizeIterator + Clone,
    ) -> Self {
        debug_assert!(ids.clone().is_sorted(), "membership ids must be ascending");
        let entries = ids.len();
        if entries == 0 {
            return Self::Sparse(nana_ui_scene_ir::NodeSet::default());
        }
        let mut probe = ids.clone();
        let highest = probe.next_back().map_or(0, |id| id.get());
        let words = usize::try_from(highest / 64 + 1).ok();
        if highest >= Self::DENSE_LIMIT
            || words.is_none_or(|words| words > entries.saturating_mul(2).saturating_add(64))
        {
            return Self::Sparse(ids.collect());
        }
        let mut words = vec![0u64; words.expect("the dense span was checked above")];
        for id in ids {
            let index = id.get() as usize;
            words[index / 64] |= 1u64 << (index % 64);
        }
        Self::Dense(words)
    }

    fn contains(&self, id: &StableNodeId) -> bool {
        match self {
            Self::Dense(words) => {
                let index = id.get() as usize;
                words
                    .get(index / 64)
                    .is_some_and(|word| word & (1u64 << (index % 64)) != 0)
            }
            Self::Sparse(ids) => ids.contains(id),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use nana_ui_core::motion::{AnimatableProperty, Easing, MotionTo, MotionValue};
    use nana_ui_core::{CursorSpec, LayoutStyle, LengthSpec};
    use nana_ui_runtime::view::{entity_ref, widget, with_refs};
    use nana_ui_runtime::{
        AnimationId, AnimationSpec, Button, ComputedStyle, MotionEvaluatorBackend, MutationQueue,
        NodeKind, NodeStyle, StableNodeId, TextContent, TextMetrics,
    };

    use super::*;

    #[test]
    fn node_membership_only_denses_compact_id_spans() {
        let id = |raw| StableNodeId::new(raw).unwrap();
        let dense_ids: Vec<_> = (1..=16).map(id).collect();
        let dense = NodeMembership::from_sorted(dense_ids.iter().copied());
        assert!(matches!(&dense, NodeMembership::Dense(words) if words.len() == 1));
        assert!(dense_ids.iter().all(|id| dense.contains(id)));

        let sparse_ids = [id(1), id(1 << 20)];
        let sparse = NodeMembership::from_sorted(sparse_ids.iter().copied());
        assert!(matches!(&sparse, NodeMembership::Sparse(_)));
        assert!(sparse_ids.iter().all(|id| sparse.contains(id)));

        let high_ids = [id(1 << 24), id((1 << 24) + 1)];
        let high = NodeMembership::from_sorted(high_ids.iter().copied());
        assert!(matches!(&high, NodeMembership::Sparse(_)));
        assert!(high_ids.iter().all(|id| high.contains(id)));
    }

    #[test]
    fn hit_origin_evidence_is_monotonic_across_passes() {
        let id = |raw| StableNodeId::new(raw).unwrap();
        let moved = id(1);
        let other = id(2);
        let mut evidence = SortedIds::default();
        let mut blocked = SortedIds::default();

        let moved_work = SystemWork {
            input_hit_test: vec![moved],
            hit_origin_only: vec![moved],
            accessibility: vec![moved],
            render_extraction: vec![moved],
            ..SystemWork::default()
        };
        accumulate_hit_origin_only(&mut evidence, &mut blocked, &moved_work);
        assert!(evidence.contains(&moved));

        let semantic_work = SystemWork {
            accessibility: vec![moved],
            ..SystemWork::default()
        };
        accumulate_hit_origin_only(&mut evidence, &mut blocked, &semantic_work);
        assert!(!evidence.contains(&moved));
        assert!(blocked.contains(&moved));

        // A later origin-only pass cannot erase the earlier semantic work.
        accumulate_hit_origin_only(&mut evidence, &mut blocked, &moved_work);
        assert!(!evidence.contains(&moved));

        // The opposite order blocks just as strongly for another node.
        let fresh_semantic = SystemWork {
            accessibility: vec![other],
            ..SystemWork::default()
        };
        let fresh_move = SystemWork {
            input_hit_test: vec![other],
            hit_origin_only: vec![other],
            ..SystemWork::default()
        };
        accumulate_hit_origin_only(&mut evidence, &mut blocked, &fresh_semantic);
        accumulate_hit_origin_only(&mut evidence, &mut blocked, &fresh_move);
        assert!(!evidence.contains(&other));
    }

    #[test]
    fn sorted_id_sets_merge_and_split_in_order() {
        let id = |raw| StableNodeId::new(raw).unwrap();
        let mut ids = SortedIds::default();
        ids.merge_slice(&[id(2), id(5)]);
        ids.merge_slice(&[id(1), id(2), id(4)]);
        assert_eq!(ids.as_slice(), [id(1), id(2), id(4), id(5)]);
        // A later pass whose ids all follow the set appends in place.
        ids.merge_slice(&[id(7)]);
        assert_eq!(ids.as_slice(), [id(1), id(2), id(4), id(5), id(7)]);
        ids.insert(id(8));
        ids.insert(id(8));
        ids.insert(id(3));
        assert_eq!(
            ids.as_slice(),
            [id(1), id(2), id(3), id(4), id(5), id(7), id(8)]
        );
        assert!(ids.contains(&id(4)));
        assert!(ids.contains(&id(3)));
        assert!(!ids.contains(&id(6)));

        let a = [id(1), id(2), id(4), id(5)];
        let b = [id(2), id(3), id(5), id(6)];
        assert_eq!(
            union_sorted(&a, &b),
            [id(1), id(2), id(3), id(4), id(5), id(6)]
        );
        assert_eq!(intersection_sorted(&a, &b), [id(2), id(5)]);
        assert_eq!(difference_sorted(&a, &b), [id(1), id(4)]);
        assert_eq!(difference_sorted(&b, &a), [id(3), id(6)]);
    }

    #[test]
    fn same_run_updates_keep_order_and_conflicting_runs_fall_back_together() {
        let id = |raw| StableNodeId::new(raw).unwrap();
        let moved = || {
            vec![
                nana_ui_scene_ir::ExtractedMove {
                    id: id(2),
                    layout: nana_ui_scene_ir::LayoutBox {
                        x: 0.0,
                        y: 2.0,
                        width: 100.0,
                        height: 20.0,
                    },
                    local_layout: nana_ui_scene_ir::LayoutBox {
                        x: 0.0,
                        y: 2.0,
                        width: 100.0,
                        height: 20.0,
                    },
                    layout_frame: nana_ui_scene_ir::LayoutFrame::Parent,
                    extracted_layout: None,
                },
                nana_ui_scene_ir::ExtractedMove {
                    id: id(3),
                    layout: nana_ui_scene_ir::LayoutBox {
                        x: 0.0,
                        y: 22.0,
                        width: 100.0,
                        height: 20.0,
                    },
                    local_layout: nana_ui_scene_ir::LayoutBox {
                        x: 0.0,
                        y: 22.0,
                        width: 100.0,
                        height: 20.0,
                    },
                    layout_frame: nana_ui_scene_ir::LayoutFrame::Parent,
                    extracted_layout: None,
                },
            ]
        };
        let members: Arc<[StableNodeId]> = [id(2), id(3)].into();
        let same_run = vec![
            nana_ui_scene_ir::ExtractedMoveRun {
                id: 7,
                members: Arc::clone(&members),
                delta: [0.0, 1.0],
            },
            nana_ui_scene_ir::ExtractedMoveRun {
                id: 7,
                members: Arc::clone(&members),
                delta: [0.0, 1.0],
            },
        ];
        let local_before = |member| match member {
            member if member == id(2) => Some([0.0, 0.0]),
            member if member == id(3) => Some([0.0, 20.0]),
            _ => None,
        };
        let (left, runs) = partition_scene_move_runs(local_before, moved(), same_run);
        assert!(left.is_empty());
        assert_eq!(runs.len(), 2);
        assert!(runs.iter().all(|run| run.id == 7));

        let conflicting = vec![
            nana_ui_scene_ir::ExtractedMoveRun {
                id: 8,
                members: Arc::clone(&members),
                delta: [0.0, 1.0],
            },
            nana_ui_scene_ir::ExtractedMoveRun {
                id: 9,
                members,
                delta: [0.0, 1.0],
            },
        ];
        let (left, runs) = partition_scene_move_runs(local_before, moved(), conflicting);
        assert_eq!(left.len(), 2);
        assert!(runs.is_empty());

        let shared_id_different_members = vec![
            nana_ui_scene_ir::ExtractedMoveRun {
                id: 10,
                members: [id(2), id(3)].into(),
                delta: [0.0, 1.0],
            },
            nana_ui_scene_ir::ExtractedMoveRun {
                id: 10,
                members: [id(3), id(2)].into(),
                delta: [0.0, 1.0],
            },
        ];
        let (left, runs) =
            partition_scene_move_runs(local_before, moved(), shared_id_different_members);
        assert_eq!(left.len(), 2);
        assert!(
            runs.is_empty(),
            "one handle cannot identify two member snapshots in a frame"
        );

        let retired_prefix = vec![nana_ui_scene_ir::ExtractedMoveRun {
            id: 11,
            members: [id(2), id(3)].into(),
            delta: [0.0, 1.0],
        }];
        let (left, runs) = partition_scene_move_runs(local_before, moved(), retired_prefix);
        assert_eq!(
            left.len(),
            2,
            "a later pass's delta cannot stand in for a retired earlier update"
        );
        assert!(runs.is_empty());
    }

    #[test]
    fn a_shifted_row_suffix_reuses_one_scene_origin_run() {
        struct EmptyShaper;
        impl nana_ui_runtime::TextShaper for EmptyShaper {
            fn shape(
                &mut self,
                _id: StableNodeId,
                text: &TextContent,
                _style: &ComputedStyle,
                _constraints: nana_ui_runtime::TextShapeConstraints,
            ) -> TextMetrics {
                TextMetrics {
                    width: text.value.len() as f32 * 8.0,
                    height: 18.0,
                    ascent: None,
                }
            }
        }

        let document = DocumentId::new(1).unwrap();
        let id = |raw| StableNodeId::new(raw).unwrap();
        let row_style = |height| NodeStyle {
            layout: Arc::new(LayoutStyle {
                width: Some(LengthSpec::Px(300.0)),
                height: Some(LengthSpec::Px(height)),
                ..LayoutStyle::default()
            }),
            ..NodeStyle::default()
        };
        let mut runtime = RuntimeDocument::new(document);
        let mut queue = MutationQueue::new();
        queue.create(id(1), document, NodeKind::Document);
        queue.create(
            id(2),
            document,
            NodeKind::Element {
                tag: "column".into(),
            },
        );
        queue.insert(id(1), id(2), None);
        queue.set_style(
            id(2),
            NodeStyle {
                layout: Arc::new(LayoutStyle {
                    width: Some(LengthSpec::Px(300.0)),
                    direction: Some(nana_ui_core::FlexDirection::Column),
                    ..LayoutStyle::default()
                }),
                ..NodeStyle::default()
            },
        );
        for row in 0..8u64 {
            queue.create(
                id(3 + row),
                document,
                NodeKind::Element { tag: "row".into() },
            );
            queue.insert(id(2), id(3 + row), None);
            queue.set_style(id(3 + row), row_style(20.0));
            queue.create(id(100 + row), document, NodeKind::Text);
            queue.insert(id(3 + row), id(100 + row), None);
            queue.set_text(
                id(100 + row),
                TextContent {
                    value: format!("row {row}").into(),
                },
            );
        }
        runtime.context_mut().commit_mutations(queue).unwrap();
        let viewport = LayoutViewport::new(300.0, 400.0);
        runtime.flush(viewport, &mut EmptyShaper).unwrap();
        let _ = runtime
            .scene()
            .visible_operations(nana_ui_scene::SceneRect {
                x: 0.0,
                y: 0.0,
                width: 300.0,
                height: 400.0,
            })
            .unwrap();
        let mut shaper = EmptyShaper;
        let mut run_id = None;
        let mut run_creation_extracted = None;

        for step in 0..9 {
            let height = if step % 2 == 0 { 22.0 } else { 20.0 };
            let mut edit = MutationQueue::new();
            edit.set_style(id(3), row_style(height));
            runtime.context_mut().commit_mutations(edit).unwrap();
            runtime.flush(viewport, &mut shaper).unwrap();
            let _ = runtime
                .scene()
                .visible_operations(nana_ui_scene::SceneRect {
                    x: 0.0,
                    y: 0.0,
                    width: 300.0,
                    height: 400.0,
                })
                .unwrap();
            let expected = if step % 2 == 0 { 22.0 } else { 20.0 };
            assert_eq!(
                runtime.scene().node_layout_bounds(id(4)).unwrap().y,
                expected,
                "row 1 remains after the resized row at step {step}"
            );
            assert_eq!(
                runtime.scene().node_local_layout(id(4)).unwrap().y,
                expected,
                "shared run replays the current addition at step {step}"
            );
            if step == 0 {
                run_id = runtime.scene().move_run_ids().into_iter().next();
                assert!(run_id.is_some(), "the shifted sibling suffix is one run");
                run_creation_extracted = Some(
                    runtime
                        .context()
                        .world()
                        .last_work_counters()
                        .render_nodes_extracted,
                );
            } else if step == 1 {
                assert!(
                    run_id.is_some_and(|id| runtime.scene().move_run_active(id)),
                    "a steady update reuses the established run handle"
                );
                assert!(
                    runtime
                        .context()
                        .world()
                        .last_work_counters()
                        .render_nodes_extracted
                        < run_creation_extracted.expect("the run was created"),
                    "a steady run skips extracting its members"
                );
            }
        }
    }

    #[test]
    fn a_member_with_other_work_is_not_skipped_by_an_active_origin_run() {
        struct EmptyShaper;
        impl nana_ui_runtime::TextShaper for EmptyShaper {
            fn shape(
                &mut self,
                _id: StableNodeId,
                text: &TextContent,
                _style: &ComputedStyle,
                _constraints: nana_ui_runtime::TextShapeConstraints,
            ) -> TextMetrics {
                TextMetrics {
                    width: text.value.len() as f32 * 8.0,
                    height: 18.0,
                    ascent: None,
                }
            }
        }
        struct AccentPainter;
        impl nana_ui_runtime::Painter for AccentPainter {
            fn paint(&self, cx: &mut nana_ui_runtime::PaintContext<'_>) {
                let mut path = nana_ui_runtime::PaintPath::new();
                path.rect(cx.bounds());
                cx.fill_path(&path, nana_ui_core::SemanticColorRole::Accent);
            }

            fn paint_key(&self) -> u64 {
                1
            }
        }

        let document = DocumentId::new(1).unwrap();
        let id = |raw| StableNodeId::new(raw).unwrap();
        let row_style = |height| NodeStyle {
            layout: Arc::new(LayoutStyle {
                width: Some(LengthSpec::Px(300.0)),
                height: Some(LengthSpec::Px(height)),
                ..LayoutStyle::default()
            }),
            ..NodeStyle::default()
        };
        let mut runtime = RuntimeDocument::new(document);
        let mut queue = MutationQueue::new();
        queue.create(id(1), document, NodeKind::Document);
        queue.create(
            id(2),
            document,
            NodeKind::Element {
                tag: "column".into(),
            },
        );
        queue.insert(id(1), id(2), None);
        queue.set_style(
            id(2),
            NodeStyle {
                layout: Arc::new(LayoutStyle {
                    width: Some(LengthSpec::Px(300.0)),
                    direction: Some(nana_ui_core::FlexDirection::Column),
                    ..LayoutStyle::default()
                }),
                ..NodeStyle::default()
            },
        );
        for row in 0..8u64 {
            queue.create(
                id(3 + row),
                document,
                NodeKind::Element { tag: "row".into() },
            );
            queue.insert(id(2), id(3 + row), None);
            queue.set_style(id(3 + row), row_style(20.0));
            queue.create(id(100 + row), document, NodeKind::Text);
            queue.insert(id(3 + row), id(100 + row), None);
            queue.set_text(
                id(100 + row),
                TextContent {
                    value: format!("row {row}").into(),
                },
            );
        }
        runtime.context_mut().commit_mutations(queue).unwrap();
        let viewport = LayoutViewport::new(300.0, 400.0);
        let mut shaper = EmptyShaper;
        runtime.flush(viewport, &mut shaper).unwrap();

        let mut grow = MutationQueue::new();
        grow.set_style(id(3), row_style(22.0));
        runtime.context_mut().commit_mutations(grow).unwrap();
        runtime.flush(viewport, &mut shaper).unwrap();
        let run_id = runtime
            .scene()
            .move_run_ids()
            .into_iter()
            .next()
            .expect("the shifted suffix is an active run");
        assert!(runtime.scene().move_run_active(run_id));
        assert!(
            !runtime
                .scene()
                .primitives()
                .any(|primitive| primitive.node == id(4))
        );

        let mut paint = MutationQueue::new();
        paint.set_style(id(3), row_style(20.0));
        paint.set_painter(
            id(4),
            Some(nana_ui_runtime::NodePainter::new(AccentPainter)),
        );
        runtime.context_mut().commit_mutations(paint).unwrap();
        runtime.flush(viewport, &mut shaper).unwrap();

        assert!(
            runtime
                .scene()
                .primitives()
                .any(|primitive| primitive.node == id(4)),
            "a run member with paint work must be extracted instead of translated"
        );
    }

    #[test]
    fn flush_steady_compositor_frames_do_not_rebuild_descriptor_slab() {
        let document_id = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document_id);
        let root = StableNodeId::new(1).unwrap();
        let mut queue = MutationQueue::new();
        queue.create(root, document_id, NodeKind::Document);
        queue.start_animation(
            AnimationSpec::new(
                AnimationId::new(1).unwrap(),
                root,
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Opacity)
            .with_range(
                MotionValue::Scalar(0.0),
                MotionTo::Value(MotionValue::Scalar(1.0)),
            ),
        );
        runtime.context_mut().commit_mutations(queue).unwrap();
        runtime.context_mut().advance_animations(Duration::ZERO);
        runtime.flush_with(|_, _| Ok(())).expect("extract");

        runtime
            .context_mut()
            .advance_animations(Duration::from_millis(16));
        runtime.flush_with(|_, _| Ok(())).expect("promote");
        let layer = runtime
            .scene()
            .compositor_layer(root)
            .expect("compositor layer after promote hold");
        let epoch = runtime
            .context()
            .world()
            .motion_descriptors()
            .structure_epoch();
        let capacity = runtime
            .context()
            .world()
            .motion_descriptors()
            .slot_capacity();
        let generation = layer.bindings[0].generation;
        let identity = layer.id;

        runtime
            .context_mut()
            .advance_animations(Duration::from_millis(32));
        runtime.flush_with(|_, _| Ok(())).expect("steady 32ms");
        runtime
            .context_mut()
            .advance_animations(Duration::from_millis(48));
        runtime.flush_with(|_, _| Ok(())).expect("steady 48ms");

        let descriptors = runtime.context().world().motion_descriptors();
        assert_eq!(descriptors.structure_epoch(), epoch);
        assert_eq!(descriptors.slot_capacity(), capacity);
        let layer = runtime
            .scene()
            .compositor_layer(root)
            .expect("steady layer");
        assert_eq!(layer.id, identity);
        assert_eq!(layer.bindings[0].generation, generation);
    }

    #[test]
    fn compositor_overlay_present_skips_style_layout_and_cpu_sampling() {
        let document_id = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document_id);
        let root = StableNodeId::new(1).unwrap();
        let mut queue = MutationQueue::new();
        queue.create(root, document_id, NodeKind::Document);
        queue.start_animation(
            AnimationSpec::new(
                AnimationId::new(1).unwrap(),
                root,
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Opacity)
            .with_range(
                MotionValue::Scalar(0.0),
                MotionTo::Value(MotionValue::Scalar(1.0)),
            ),
        );
        runtime.context_mut().commit_mutations(queue).unwrap();
        runtime.context_mut().advance_animations(Duration::ZERO);
        runtime.flush_with(|_, _| Ok(())).expect("extract");
        runtime
            .context_mut()
            .advance_animations(Duration::from_millis(16));
        runtime.flush_with(|_, _| Ok(())).expect("promote");
        assert!(runtime.compositor_needs_tick());
        let completion = runtime.context().next_animation_deadline();
        assert_eq!(completion, Some(Duration::from_millis(400)));

        runtime.sync_presentation_clock(Duration::from_millis(48));
        let idle = runtime
            .flush_with(|_, _| Ok(()))
            .expect("compositor present");
        assert!(
            idle.is_idle(),
            "compositor overlay present must not run style/layout passes"
        );
        assert_eq!(runtime.scene().motion_gpu_now(), Duration::from_millis(48));
        assert!(runtime.compositor_needs_tick());
        assert_eq!(
            runtime.context().next_animation_deadline(),
            completion,
            "compositor present must not consume CPU animation deadlines"
        );
        let skipped = runtime
            .context_mut()
            .advance_animations(Duration::from_millis(48));
        assert_eq!(skipped.animation_deadlines_scanned, 0);
        assert!(skipped.samples.is_empty());
        let frame = runtime.context().world().last_motion_frame_counters();
        assert!(
            frame.compositor_steady_is_quiet(),
            "compositor present must not attribute Runtime work: {frame:?}"
        );
        assert_eq!(
            runtime
                .scene()
                .compositor_work_counters()
                .compositor_layers_active,
            1
        );
        let mut inspector = runtime.context().world().inspect_motion();
        runtime.scene().annotate_motion_inspector(&mut inspector);
        let opacity = inspector
            .iter()
            .find(|entry| entry.property == AnimatableProperty::Opacity)
            .expect("opacity");
        assert_eq!(opacity.evaluator, MotionEvaluatorBackend::Gpu);
        assert_eq!(opacity.layer, Some(root.get()));
        assert_eq!(opacity.runtime_samples_this_frame, 0);
        assert!(opacity.format_summary().contains("Class: Compositor"));
        assert!(opacity.format_summary().contains("Layer: #1"));
    }

    /// An infinite pulse inside a hidden subtree (a loaded page's skeletons
    /// behind `v-show`) shows nothing at any later clock, so it asks for no
    /// frames; showing the subtree again resumes them.
    #[test]
    fn motion_inside_a_hidden_subtree_asks_for_no_frames() {
        let document_id = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document_id);
        let id = |raw| StableNodeId::new(raw).unwrap();
        let styled = |hidden: bool| NodeStyle {
            layout: Arc::new(LayoutStyle {
                width: Some(LengthSpec::Px(200.0)),
                height: Some(LengthSpec::Px(50.0)),
                hidden,
                ..LayoutStyle::default()
            }),
            ..NodeStyle::default()
        };
        let mut queue = MutationQueue::new();
        queue.create(id(1), document_id, NodeKind::Document);
        queue.create(id(2), document_id, NodeKind::Element { tag: "div".into() });
        queue.create(id(3), document_id, NodeKind::Element { tag: "div".into() });
        queue.insert(id(1), id(2), None);
        queue.insert(id(2), id(3), None);
        queue.set_style(id(2), styled(true));
        queue.set_style(id(3), styled(false));
        queue.start_animation_with_playback(
            AnimationSpec::new(
                AnimationId::new(1).unwrap(),
                id(3),
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Opacity)
            .with_range(
                MotionValue::Scalar(1.0),
                MotionTo::Value(MotionValue::Scalar(0.5)),
            ),
            nana_ui_runtime::AnimationPlayback {
                iteration_count: nana_ui_runtime::AnimationIteration::INFINITE,
                direction: nana_ui_core::AnimationDirection::Alternate,
                fill_mode: nana_ui_runtime::AnimationFillMode::None,
                play_state: nana_ui_runtime::AnimationPlayState::Running,
                paused_at: None,
            },
        );
        runtime.context_mut().commit_mutations(queue).unwrap();
        for at in [0, 16, 32] {
            runtime
                .context_mut()
                .advance_animations(Duration::from_millis(at));
            runtime.flush_with(|_, _| Ok(())).expect("frame");
        }
        assert!(!runtime.compositor_needs_tick(), "hidden: nothing to show");

        let mut queue = MutationQueue::new();
        queue.set_style(id(2), styled(false));
        runtime.context_mut().commit_mutations(queue).unwrap();
        for at in [48, 64] {
            runtime
                .context_mut()
                .advance_animations(Duration::from_millis(at));
            runtime.flush_with(|_, _| Ok(())).expect("frame");
        }
        assert!(runtime.compositor_needs_tick(), "shown: the pulse runs");
    }

    /// Issue #300: a paused document with a running compositor track asks
    /// for no frames (the host keeps it on demand), presents the time it
    /// holds, and its sibling document keeps its own clock.
    #[test]
    fn a_paused_document_stays_on_demand_and_presents_its_held_time() {
        fn opacity_document(id: u64) -> (RuntimeDocument, StableNodeId) {
            let document_id = DocumentId::new(id).unwrap();
            let mut runtime = RuntimeDocument::new(document_id);
            let root = StableNodeId::new(1).unwrap();
            let mut queue = MutationQueue::new();
            queue.create(root, document_id, NodeKind::Document);
            queue.start_animation(
                AnimationSpec::new(
                    AnimationId::new(1).unwrap(),
                    root,
                    Duration::ZERO,
                    Duration::from_millis(400),
                    Duration::from_millis(16),
                    Easing::Linear,
                )
                .with_property(AnimatableProperty::Opacity)
                .with_range(
                    MotionValue::Scalar(0.0),
                    MotionTo::Value(MotionValue::Scalar(1.0)),
                ),
            );
            runtime.context_mut().commit_mutations(queue).unwrap();
            for at in [0, 16] {
                runtime
                    .context_mut()
                    .advance_animations(Duration::from_millis(at));
                runtime.flush_with(|_, _| Ok(())).expect("frame");
            }
            (runtime, root)
        }
        let (mut paused, _) = opacity_document(1);
        let (mut playing, _) = opacity_document(2);
        assert!(paused.compositor_needs_tick());

        paused
            .context_mut()
            .set_presentation_playback(nana_ui_runtime::PresentationPlayback::Paused);
        paused
            .context_mut()
            .seek_presentation(Duration::from_millis(100));
        assert!(!paused.compositor_needs_tick(), "held: nothing to tick");
        assert_eq!(paused.context().next_animation_deadline(), None);

        for host in [48, 64] {
            for runtime in [&mut paused, &mut playing] {
                runtime.sync_presentation_clock(Duration::from_millis(host));
                runtime.flush_with(|_, _| Ok(())).expect("present");
            }
        }
        assert_eq!(paused.scene().motion_gpu_now(), Duration::from_millis(100));
        assert_eq!(playing.scene().motion_gpu_now(), Duration::from_millis(64));
        assert!(playing.compositor_needs_tick());

        paused
            .context_mut()
            .set_presentation_playback(nana_ui_runtime::PresentationPlayback::REAL_TIME);
        assert!(paused.compositor_needs_tick());
        paused.sync_presentation_clock(Duration::from_millis(500));
        paused.sync_presentation_clock(Duration::from_millis(516));
        assert_eq!(paused.context().animation_now(), Duration::from_millis(116));
    }

    /// A page of `sections` blocks 300 px tall, four rows each, in a 600 px
    /// viewport: the shape a sliced first layout spreads over frames.
    fn sectioned_runtime(sections: u64) -> (RuntimeDocument, Vec<StableNodeId>) {
        let document_id = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document_id);
        let id = |value: u64| StableNodeId::new(value).unwrap();
        let styled = |layout: LayoutStyle| NodeStyle {
            layout: Arc::new(layout),
            ..NodeStyle::default()
        };
        let mut queue = MutationQueue::new();
        queue.create(id(1), document_id, NodeKind::Document);
        queue.create(id(2), document_id, NodeKind::Element { tag: "main".into() });
        queue.insert(id(1), id(2), None);
        queue.set_style(
            id(2),
            styled(LayoutStyle {
                width: Some(LengthSpec::Px(800.0)),
                direction: Some(nana_ui_core::FlexDirection::Column),
                ..LayoutStyle::default()
            }),
        );
        let mut all = vec![id(2)];
        for section in 0..sections {
            let block = id(100 + section * 10);
            queue.create(
                block,
                document_id,
                NodeKind::Element {
                    tag: "section".into(),
                },
            );
            queue.insert(id(2), block, None);
            queue.set_style(
                block,
                styled(LayoutStyle {
                    width: Some(LengthSpec::Px(800.0)),
                    height: Some(LengthSpec::Px(300.0)),
                    direction: Some(nana_ui_core::FlexDirection::Column),
                    ..LayoutStyle::default()
                }),
            );
            all.push(block);
            for row in 0..4 {
                let node = id(101 + section * 10 + row);
                queue.create(node, document_id, NodeKind::Element { tag: "div".into() });
                queue.insert(block, node, None);
                queue.set_style(
                    node,
                    styled(LayoutStyle {
                        width: Some(LengthSpec::Px(200.0)),
                        height: Some(LengthSpec::Px(50.0)),
                        ..LayoutStyle::default()
                    }),
                );
                all.push(node);
            }
        }
        runtime.context_mut().commit_mutations(queue).unwrap();
        (runtime, all)
    }

    /// With a slice budget a frame lays out what is in view and reports the
    /// rest pending; every later flush continues it with no edit, and the
    /// finished page is the one an unsliced frame lays out.
    #[test]
    fn a_sliced_layout_finishes_over_later_flushes() {
        let viewport = LayoutViewport::new(800.0, 600.0);
        let (mut whole, nodes) = sectioned_runtime(16);
        whole
            .flush(viewport, &mut nana_ui_runtime::MeasureTextShaper)
            .unwrap();
        assert!(!whole.layout_pending());
        let (mut sliced, _) = sectioned_runtime(16);
        sliced
            .context_mut()
            .set_layout_slice_budget(Some(nana_ui_runtime::LayoutSliceBudget::placement_nodes(8)));
        // Boxes not yet where the unsliced frame put them.
        let unplaced = |runtime: &RuntimeDocument| {
            nodes
                .iter()
                .filter(|&&node| {
                    runtime.context().world().layout_box(node)
                        != whole.context().world().layout_box(node)
                })
                .count()
        };
        sliced
            .flush(viewport, &mut nana_ui_runtime::MeasureTextShaper)
            .unwrap();
        assert!(sliced.layout_pending());
        let mut left = unplaced(&sliced);
        assert!(left > 0);
        let mut frames = 1;
        while sliced.layout_pending() {
            let update = sliced
                .flush(viewport, &mut nana_ui_runtime::MeasureTextShaper)
                .unwrap();
            assert!(!update.is_idle(), "a pending layout's flush did nothing");
            let now = unplaced(&sliced);
            assert!(now < left, "frame {frames} placed nothing");
            left = now;
            frames += 1;
            assert!(frames < 32, "the sliced layout did not finish");
        }
        assert_eq!(left, 0, "the finished layout differs from an unsliced one");
        let idle = sliced
            .flush(viewport, &mut nana_ui_runtime::MeasureTextShaper)
            .unwrap();
        assert!(idle.is_idle(), "a finished layout keeps flushing");
    }

    #[test]
    fn set_surface_generation_does_not_extract() {
        let document_id = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document_id);
        let root = StableNodeId::new(1).unwrap();
        let mut queue = MutationQueue::new();
        queue.create(root, document_id, NodeKind::Document);
        runtime.context_mut().commit_mutations(queue).unwrap();
        runtime.flush_with(|_, _| Ok(())).expect("extract");
        runtime.set_surface_generation(3);
        assert_eq!(runtime.scene().surface_generation(), 3);
        let idle = runtime.flush_with(|_, _| Ok(())).expect("after generation");
        assert!(idle.is_idle());
    }

    #[test]
    fn flush_reports_cursor_changes_only_for_cursor_mutations() {
        let document_id = DocumentId::new(42).unwrap();
        let mut runtime = RuntimeDocument::new(document_id);
        let root = StableNodeId::new(1).unwrap();
        let mut create = MutationQueue::new();
        create.create(root, document_id, NodeKind::Document);
        runtime.context_mut().commit_mutations(create).unwrap();

        let initial = runtime
            .flush_with(|_, _| Ok(()))
            .expect("initial document flush");
        assert!(!initial.cursor_changed);

        let mut style = NodeStyle::default();
        Arc::make_mut(&mut style.layout).cursor = Some(CursorSpec::Pointer);
        let mut cursor_mutation = MutationQueue::new();
        cursor_mutation.set_style(root, style);
        runtime
            .context_mut()
            .commit_mutations(cursor_mutation)
            .unwrap();
        let cursor_update = runtime
            .flush_with(|_, _| Ok(()))
            .expect("cursor document flush");
        assert!(cursor_update.cursor_changed);

        let idle = runtime
            .flush_with(|_, _| Ok(()))
            .expect("idle document flush");
        assert!(!idle.cursor_changed);
    }

    /// An open HoverCard inside a clipping, stacked pane: its surface and
    /// content paint over the trigger and over a later, higher sibling, and
    /// the pane's clip does not cut the part of the card that hangs out of it.
    #[test]
    fn open_hover_card_paints_above_its_trigger_and_the_page_uncut() {
        use nana_ui_core::{OverflowSpec, PositionSpec, SemanticColorRole};
        use nana_ui_runtime::{
            Button, HoverCard, Icons, MeasureTextShaper, PopoverAlignment, PopoverPlacement, Stack,
        };
        let id = DocumentId::new(92).unwrap();
        let mut document = RuntimeDocument::new(id);
        let cx = document.context_mut();
        let row = cx.create_component(id, Stack::fill_row(0.0)).unwrap();
        let pane = cx
            .create_component(
                id,
                Stack::column(0.0).with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(200.0));
                    layout.height = Some(LengthSpec::Px(400.0));
                    layout.overflow_x = OverflowSpec::Hidden;
                    layout.overflow_y = OverflowSpec::Hidden;
                    layout.position = PositionSpec::Relative;
                    layout.z_index = Some(1);
                }),
            )
            .unwrap();
        let cover = cx
            .create_component(
                id,
                Stack::column(0.0)
                    .surface(SemanticColorRole::Surface)
                    .with_layout(|layout| {
                        layout.width = Some(LengthSpec::Px(400.0));
                        layout.height = Some(LengthSpec::Px(400.0));
                        layout.position = PositionSpec::Relative;
                        layout.z_index = Some(2);
                    }),
            )
            .unwrap();
        let card = cx
            .create_component(
                id,
                HoverCard::new()
                    .trigger_icon(Icons::Add, "账号")
                    .trigger_size(28.0)
                    .width(280.0)
                    .placement(PopoverPlacement::Bottom)
                    .alignment(PopoverAlignment::Start)
                    .open_delay(0),
            )
            .unwrap();
        let button = cx.create_component(id, Button::new("进入空间")).unwrap();
        cx.append_child(card, button).unwrap();
        cx.append_child(pane, card).unwrap();
        cx.append_child(row, pane).unwrap();
        cx.append_child(row, cover).unwrap();
        let viewport = LayoutViewport::new(640.0, 480.0);
        document.flush(viewport, &mut MeasureTextShaper).unwrap();
        document
            .context_mut()
            .set_pointer_hover_at(id, 1, Some(card.stable_id()), Duration::ZERO)
            .unwrap();
        document
            .context_mut()
            .advance_animations(Duration::from_millis(400));
        document.flush(viewport, &mut MeasureTextShaper).unwrap();

        let button_box = document
            .context()
            .world()
            .layout_box(button.stable_id())
            .unwrap();
        assert!(
            button_box.x + button_box.width > 200.0,
            "the card reaches past the pane: {button_box:?}"
        );
        let order: Vec<_> = document.scene().primitives().collect();
        let position = |pick: &dyn Fn(&nana_ui_scene::ScenePrimitive) -> bool| {
            order
                .iter()
                .position(|primitive| pick(primitive))
                .expect("primitive in the scene")
        };
        let surface_at = position(&|p| {
            p.id.node == card.stable_id()
                && p.id.slot == nana_ui_scene_ir::TRIGGERED_OVERLAY_SURFACE_SLOT
        });
        let surface = order[surface_at];
        assert!(
            surface.clips.is_empty(),
            "the pane does not cut the surface"
        );
        let trigger_last = order
            .iter()
            .rposition(|p| p.node == card.stable_id() && p.id.slot != surface.id.slot)
            .expect("trigger paint");
        let cover_last = order
            .iter()
            .rposition(|p| p.node == cover.stable_id())
            .expect("cover paint");
        let button_first = position(&|p| p.node == button.stable_id());
        assert!(
            trigger_last < surface_at && cover_last < surface_at && surface_at < button_first,
            "trigger {trigger_last}, cover {cover_last} < surface {surface_at} < content {button_first}"
        );
        for primitive in order.iter().filter(|p| p.node == button.stable_id()) {
            assert!(
                primitive
                    .clips
                    .iter()
                    .all(|clip| clip.bounds.x <= button_box.x
                        && clip.bounds.x + clip.bounds.width >= button_box.x + button_box.width),
                "the pane's clip does not cut the card content: {:?}",
                primitive.clips
            );
        }
    }

    /// An open Popover or ActionMenu whose trigger sits in a clipping,
    /// stacked pane: its surface paints over a later, higher sibling (not
    /// only its content), and the pointer on the surface — on an item or on
    /// the padding around the items — stays in the menu instead of reaching
    /// the sibling under it.
    fn open_menu_paints_and_hits_above_the_later_page(
        placement: nana_ui_runtime::PopoverPlacement,
        mount: impl FnOnce(
            &mut AppContext,
            DocumentId,
            StableNodeId,
            nana_ui_runtime::PopoverPlacement,
        ) -> (StableNodeId, StableNodeId),
        open: impl FnOnce(&mut AppContext, StableNodeId),
    ) {
        use nana_ui_core::{OverflowSpec, PositionSpec, SemanticColorRole};
        use nana_ui_runtime::{MeasureTextShaper, Stack};
        let id = DocumentId::new(94).unwrap();
        let mut document = RuntimeDocument::new(id);
        let cx = document.context_mut();
        let row = cx.create_component(id, Stack::fill_row(0.0)).unwrap();
        let pane = cx
            .create_component(
                id,
                Stack::column(0.0).with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(200.0));
                    layout.height = Some(LengthSpec::Px(480.0));
                    layout.overflow_x = OverflowSpec::Hidden;
                    layout.overflow_y = OverflowSpec::Hidden;
                    layout.position = PositionSpec::Relative;
                    layout.z_index = Some(1);
                }),
            )
            .unwrap();
        let spacer = cx
            .create_component(
                id,
                Stack::column(0.0).with_layout(|layout| {
                    layout.height = Some(LengthSpec::Px(220.0));
                }),
            )
            .unwrap();
        let cover = cx
            .create_component(
                id,
                Stack::column(0.0)
                    .surface(SemanticColorRole::Surface)
                    .with_layout(|layout| {
                        layout.width = Some(LengthSpec::Px(440.0));
                        layout.height = Some(LengthSpec::Px(480.0));
                        layout.position = PositionSpec::Relative;
                        layout.z_index = Some(2);
                    }),
            )
            .unwrap();
        cx.append_child(row, pane).unwrap();
        cx.append_child(row, cover).unwrap();
        cx.append_child(pane, spacer).unwrap();
        let (menu, item) = mount(cx, id, pane.stable_id(), placement);
        let viewport = LayoutViewport::new(640.0, 480.0);
        document.flush(viewport, &mut MeasureTextShaper).unwrap();
        open(document.context_mut(), menu);
        document.flush(viewport, &mut MeasureTextShaper).unwrap();
        // Past the entrance: the surface and its items paint and hit at full
        // size, not scaled down about the surface's pivot.
        document
            .context_mut()
            .advance_animations(std::time::Duration::from_secs(1));
        document.flush(viewport, &mut MeasureTextShaper).unwrap();

        let world = document.context().world();
        let trigger = world.layout_box(menu).unwrap();
        let item_box = world.layout_box(item).unwrap();
        match placement {
            nana_ui_runtime::PopoverPlacement::Top => assert!(
                item_box.y + item_box.height <= trigger.y,
                "opens above: trigger={trigger:?} item={item_box:?}"
            ),
            _ => assert!(
                item_box.y >= trigger.y + trigger.height,
                "opens below: trigger={trigger:?} item={item_box:?}"
            ),
        }
        let order: Vec<_> = document.scene().primitives().collect();
        let surface_at = order
            .iter()
            .position(|p| {
                p.id.node == menu && p.id.slot == nana_ui_scene_ir::TRIGGERED_OVERLAY_SURFACE_SLOT
            })
            .expect("the open surface paints");
        let surface = order[surface_at].bounds;
        assert!(
            surface.x + surface.width > 200.0,
            "the surface reaches over the later sibling: {surface:?}"
        );
        let cover_last = order
            .iter()
            .rposition(|p| p.node == cover.stable_id())
            .expect("cover paint");
        let item_first = order
            .iter()
            .position(|p| p.node == item)
            .expect("item paint");
        assert!(
            cover_last < surface_at && surface_at < item_first,
            "cover {cover_last} < surface {surface_at} < item {item_first}"
        );

        let cx = document.context();
        let on_item = (
            item_box.x + item_box.width - 4.0,
            item_box.y + item_box.height / 2.0,
        );
        assert!(on_item.0 > 200.0, "the item reaches over the sibling");
        let hit = cx.pointer_target(id, on_item.0, on_item.1).unwrap();
        assert!(
            cx.world().is_descendant_or_self(hit, item),
            "the item takes the pointer over the later sibling, not {hit:?}"
        );
        // The padding strip between the item and the surface's right edge.
        let on_padding = (
            (item_box.x + item_box.width + surface.x + surface.width) / 2.0,
            item_box.y + item_box.height / 2.0,
        );
        assert!(
            on_padding.0 > item_box.x + item_box.width && on_padding.0 < surface.x + surface.width
        );
        assert_eq!(
            cx.pointer_target(id, on_padding.0, on_padding.1),
            Some(menu),
            "the surface, not the sibling under it, takes the pointer"
        );
    }

    fn mount_favourites_popover(
        cx: &mut AppContext,
        _: DocumentId,
        pane: StableNodeId,
        placement: nana_ui_runtime::PopoverPlacement,
    ) -> (StableNodeId, StableNodeId) {
        use nana_ui_runtime::view::{button, row, text};
        use nana_ui_runtime::{Popover, PopoverAlignment};
        let (_, (popover, item)) = cx
            .mount_view(pane, || {
                let popover = entity_ref::<Popover>();
                let item = entity_ref::<Button>();
                let view = widget(
                    Popover::new()
                        .trigger("收藏")
                        .width(280.0)
                        .placement(placement)
                        .alignment(PopoverAlignment::Start),
                )
                .entity_ref(popover)
                .trigger(row().children(text("1800")))
                .children(button("加入收藏夹").entity_ref(item));
                with_refs(view, (popover, item))
            })
            .unwrap();
        (popover.stable_id(), item.stable_id())
    }

    fn open_popover(cx: &mut AppContext, popover: StableNodeId) {
        cx.update_component(
            nana_ui_runtime::Entity::<nana_ui_runtime::Popover>::from_stable_id(popover),
            |popover, _| popover.open = true,
        )
        .unwrap();
    }

    fn mount_more_menu(
        cx: &mut AppContext,
        id: DocumentId,
        pane: StableNodeId,
        placement: nana_ui_runtime::PopoverPlacement,
    ) -> (StableNodeId, StableNodeId) {
        use nana_ui_runtime::{ActionMenu, ActionMenuItem, Entity, Icons, Stack};
        let menu = cx
            .create_component(
                id,
                ActionMenu::new()
                    .trigger_icon(Icons::Add, "更多")
                    .width(280.0)
                    .placement(placement),
            )
            .unwrap();
        let item = cx
            .create_component(id, ActionMenuItem::new("稍后再看"))
            .unwrap();
        cx.append_child(menu, item).unwrap();
        cx.append_child(Entity::<Stack>::from_stable_id(pane), menu)
            .unwrap();
        (menu.stable_id(), item.stable_id())
    }

    fn open_action_menu(cx: &mut AppContext, menu: StableNodeId) {
        cx.update_component(
            nana_ui_runtime::Entity::<nana_ui_runtime::ActionMenu>::from_stable_id(menu),
            |menu, _| menu.popover.open = true,
        )
        .unwrap();
    }

    #[test]
    fn an_open_popover_paints_and_hits_above_the_later_page() {
        use nana_ui_runtime::PopoverPlacement::{Bottom, Top};
        for placement in [Bottom, Top] {
            open_menu_paints_and_hits_above_the_later_page(
                placement,
                mount_favourites_popover,
                open_popover,
            );
        }
    }

    #[test]
    fn an_open_action_menu_paints_and_hits_above_the_later_page() {
        use nana_ui_runtime::PopoverPlacement::{Bottom, Top};
        for placement in [Bottom, Top] {
            open_menu_paints_and_hits_above_the_later_page(
                placement,
                mount_more_menu,
                open_action_menu,
            );
        }
    }

    #[test]
    fn triggered_menu_triggers_stay_visible_after_closing() {
        use nana_ui_runtime::view::{row, text};
        use nana_ui_runtime::{
            ActionMenu, ActionMenuItem, Button, HoverCard, Icons, MeasureTextShaper, Popover,
            Stack, Text,
        };
        let id = DocumentId::new(95).unwrap();
        let mut document = RuntimeDocument::new(id);
        let root = document
            .context_mut()
            .create_component(id, Stack::row(8.0))
            .unwrap();
        let (_, (icon_menu, content_menu, trigger_text, popover, popover_text, hover_card)) =
            document
                .context_mut()
                .mount_view(root.stable_id(), || {
                    let icon_menu = entity_ref::<ActionMenu>();
                    let content_menu = entity_ref::<ActionMenu>();
                    let trigger_text = entity_ref::<Text>();
                    let popover = entity_ref::<Popover>();
                    let popover_text = entity_ref::<Text>();
                    let hover_card = entity_ref::<HoverCard>();
                    with_refs(
                        (
                            widget(ActionMenu::new().trigger_icon(Icons::Add, "More"))
                                .entity_ref(icon_menu)
                                .children(widget(ActionMenuItem::new("Rename"))),
                            widget(ActionMenu::new().trigger("Switch"))
                                .entity_ref(content_menu)
                                .trigger(row().children(text("v").entity_ref(trigger_text)))
                                .children(widget(ActionMenuItem::new("Scene 1"))),
                            widget(Popover::new().trigger("Details").width(180.0))
                                .entity_ref(popover)
                                .trigger(row().children(text("Details").entity_ref(popover_text)))
                                .children(widget(Button::new("Inside"))),
                            widget(
                                HoverCard::new()
                                    .trigger_icon(Icons::Add, "Help")
                                    .trigger_size(28.0)
                                    .width(180.0)
                                    .open_delay(0),
                            )
                            .entity_ref(hover_card)
                            .children(widget(Button::new("Info"))),
                        ),
                        (
                            icon_menu,
                            content_menu,
                            trigger_text,
                            popover,
                            popover_text,
                            hover_card,
                        ),
                    )
                })
                .unwrap();
        let viewport = LayoutViewport::new(640.0, 480.0);
        let mut now = Duration::ZERO;
        document.flush(viewport, &mut MeasureTextShaper).unwrap();

        // Open every triggered menu, settle entrance, then close and finish exit.
        let cx = document.context_mut();
        cx.update_component(icon_menu, |m, _| m.popover.open = true)
            .unwrap();
        cx.update_component(content_menu, |m, _| m.popover.open = true)
            .unwrap();
        cx.update_component(popover, |p, _| p.open = true).unwrap();
        cx.set_pointer_hover_at(id, 1, Some(hover_card.stable_id()), now)
            .unwrap();
        now += Duration::from_secs(1);
        cx.advance_animations(now);
        document.flush(viewport, &mut MeasureTextShaper).unwrap();

        let cx = document.context_mut();
        cx.update_component(icon_menu, |m, _| m.popover.open = false)
            .unwrap();
        cx.update_component(content_menu, |m, _| m.popover.open = false)
            .unwrap();
        cx.update_component(popover, |p, _| p.open = false).unwrap();
        cx.set_pointer_hover_at(id, 1, None, now).unwrap();
        document.flush(viewport, &mut MeasureTextShaper).unwrap();

        now += Duration::from_secs(10);
        document.context_mut().advance_animations(now);
        document.flush(viewport, &mut MeasureTextShaper).unwrap();

        let scene = document.scene();
        for (label, menu_id, content_ids) in [
            (
                "icon_menu",
                icon_menu.stable_id(),
                vec![icon_menu.stable_id()],
            ),
            (
                "content_menu",
                content_menu.stable_id(),
                vec![content_menu.stable_id(), trigger_text.stable_id()],
            ),
            (
                "popover",
                popover.stable_id(),
                vec![popover.stable_id(), popover_text.stable_id()],
            ),
            (
                "hover_card",
                hover_card.stable_id(),
                vec![hover_card.stable_id()],
            ),
        ] {
            assert_eq!(
                scene.compositor_paint_opacity(menu_id, 1.0),
                1.0,
                "{label} trigger opacity collapsed after closing"
            );
            assert_eq!(
                scene.compositor_gpu_motion_ids(menu_id),
                (0, 0),
                "{label} trigger still carries GPU exit motion ids after closing"
            );
            for target_id in content_ids {
                let mut saw_primitive = false;
                for primitive in scene.primitives().filter(|p| p.node == target_id) {
                    saw_primitive = true;
                    assert_eq!(
                        scene.compositor_primitive_opacity(primitive),
                        1.0,
                        "{label} primitive {:?} faded to 0 after closing",
                        primitive.id
                    );
                    let draw = scene.draw_primitive(primitive.id).expect("drawn primitive");
                    assert_eq!(
                        draw.paint_opacity, 1.0,
                        "{label} draw opacity collapsed for {:?}",
                        primitive.id
                    );
                    assert_eq!(
                        draw.transform,
                        nana_ui_scene::AffineTransform::IDENTITY,
                        "{label} draw transform kept closing scale on {:?}",
                        primitive.id
                    );
                }
                assert!(
                    saw_primitive,
                    "{label} expected trigger primitives for {target_id:?}"
                );
            }
        }
    }

    /// A dialog whose body grows after it opened (content that arrived
    /// later) clips and hit-tests at the height it grew to: the content
    /// below the old foot is drawn and can be pressed.
    #[test]
    fn an_open_dialog_whose_body_grows_clips_and_hits_its_new_height() {
        use nana_ui_runtime::{
            Button, Dialog, MeasureTextShaper, ModalSlots, OverlayHost, Stack, Text,
        };
        let id = DocumentId::new(92).unwrap();
        let mut document = RuntimeDocument::new(id);
        let root = document
            .context_mut()
            .create_component(id, Stack::fill_column(0.0))
            .unwrap();
        let page = document
            .context_mut()
            .create_detached_component(id, Stack::fill_column(0.0))
            .unwrap();
        let host = document
            .context_mut()
            .create_detached_component(id, OverlayHost::new())
            .unwrap();
        let dialog = document
            .context_mut()
            .create_detached_component(id, Dialog::new("Queue"))
            .unwrap();
        let body = document
            .context_mut()
            .create_detached_component(id, Stack::column(8.0))
            .unwrap();
        let loading = document
            .context_mut()
            .create_detached_component(id, Text::new("Loading"))
            .unwrap();
        document.context_mut().append_child(body, loading).unwrap();
        document
            .context_mut()
            .set_modal_slots(
                dialog,
                ModalSlots {
                    body: Some(body.stable_id()),
                    ..Default::default()
                },
            )
            .unwrap();
        document.context_mut().append_child(root, page).unwrap();
        document.context_mut().append_child(root, host).unwrap();
        document.context_mut().append_child(host, dialog).unwrap();
        let viewport = LayoutViewport::new(640.0, 480.0);
        let mut clock = std::time::Duration::ZERO;
        let mut settle = |document: &mut RuntimeDocument| {
            document.flush(viewport, &mut MeasureTextShaper).unwrap();
            clock += std::time::Duration::from_secs(1);
            document.context_mut().advance_animations(clock);
            document.flush(viewport, &mut MeasureTextShaper).unwrap();
        };
        document
            .context_mut()
            .activate_overlay(host, dialog)
            .unwrap();
        settle(&mut document);

        // The content arrives: a block, then a button under it.
        let block = document
            .context_mut()
            .create_detached_component(
                id,
                Stack::column(0.0).with_layout(|layout| {
                    layout.height = Some(LengthSpec::Px(160.0));
                }),
            )
            .unwrap();
        let action = document
            .context_mut()
            .create_detached_component(id, Button::new("Retry"))
            .unwrap();
        document.context_mut().append_child(body, block).unwrap();
        document.context_mut().append_child(body, action).unwrap();
        settle(&mut document);

        let world = document.context().world();
        let button = world.layout_box(action.stable_id()).unwrap();
        let (x, y) = (
            button.x + button.width / 2.0,
            button.y + button.height / 2.0,
        );
        assert_eq!(
            world.hit_test(id, x, y),
            Some(action.stable_id()),
            "the button under the grown body takes the press"
        );
        let painted = document
            .scene()
            .primitives()
            .filter(|primitive| primitive.node == action.stable_id())
            .collect::<Vec<_>>();
        assert!(!painted.is_empty());
        for primitive in painted {
            assert!(
                primitive
                    .clips
                    .iter()
                    .all(|clip| clip.bounds.y + clip.bounds.height >= button.y + button.height),
                "no clip cuts the button off at the old height: {:?}",
                primitive.clips
            );
        }
        // The panel itself is drawn at the height it grew to.
        let panel = document
            .scene()
            .primitives()
            .find(|primitive| primitive.node == dialog.stable_id() && primitive.id.slot == 11)
            .expect("the dialog paints its surface");
        assert!(
            panel.bounds.y + panel.bounds.height >= button.y + button.height,
            "panel {:?} ends above the button {button:?}",
            panel.bounds
        );
    }

    /// A popover's trigger content paints with the trigger while the surface
    /// is closed; its items do not until it opens.
    #[test]
    fn a_popover_trigger_content_paints_while_the_items_wait() {
        use nana_ui_runtime::view::{button, entity_ref, row, text, widget, with_refs};
        use nana_ui_runtime::{MeasureTextShaper, Popover, Stack};
        let id = DocumentId::new(93).unwrap();
        let mut document = RuntimeDocument::new(id);
        let root = document
            .context_mut()
            .create_component(id, Stack::column(0.0))
            .unwrap();
        let (_, (popover, mark, item)) = document
            .context_mut()
            .mount_view(root.stable_id(), || {
                let popover = entity_ref::<Popover>();
                let mark = entity_ref::<nana_ui_runtime::Text>();
                let item = entity_ref::<nana_ui_runtime::Button>();
                let view = widget(Popover::new().trigger("收藏"))
                    .entity_ref(popover)
                    .trigger(row().children(text("1800").entity_ref(mark)))
                    .children(button("加入收藏夹").entity_ref(item));
                with_refs(view, (popover, mark, item))
            })
            .unwrap();
        let viewport = LayoutViewport::new(640.0, 480.0);
        document.flush(viewport, &mut MeasureTextShaper).unwrap();
        let painted = |document: &RuntimeDocument, node: nana_ui_runtime::StableNodeId| {
            document.scene().primitives().any(|p| p.node == node)
        };
        assert!(painted(&document, mark.stable_id()));
        assert!(!painted(&document, item.stable_id()));
        document
            .context_mut()
            .update_component(popover, |popover, _| popover.open = true)
            .unwrap();
        document.flush(viewport, &mut MeasureTextShaper).unwrap();
        assert!(painted(&document, mark.stable_id()));
        assert!(painted(&document, item.stable_id()));
    }

    #[test]
    fn closed_modal_live_presence_retires_scene_and_reopening_projects_updates() {
        use nana_ui_runtime::{Dialog, MeasureTextShaper, ModalSlots, OverlayHost, Stack, Text};
        let id = DocumentId::new(91).unwrap();
        let mut document = RuntimeDocument::new(id);
        let root = document
            .context_mut()
            .create_component(id, Stack::fill_column(0.0))
            .unwrap();
        let page = document
            .context_mut()
            .create_detached_component(id, Stack::fill_column(0.0))
            .unwrap();
        let host = document
            .context_mut()
            .create_detached_component(id, OverlayHost::new())
            .unwrap();
        let dialog = document
            .context_mut()
            .create_detached_component(id, Dialog::new("Queue"))
            .unwrap();
        let body = document
            .context_mut()
            .create_detached_component(id, Stack::column(0.0))
            .unwrap();
        let text = document
            .context_mut()
            .create_detached_component(id, Text::new("First item"))
            .unwrap();
        document.context_mut().append_child(body, text).unwrap();
        document
            .context_mut()
            .set_modal_slots(
                dialog,
                ModalSlots {
                    body: Some(body.stable_id()),
                    ..Default::default()
                },
            )
            .unwrap();
        document.context_mut().append_child(root, page).unwrap();
        document.context_mut().append_child(root, host).unwrap();
        document.context_mut().append_child(host, dialog).unwrap();
        let mut clock = std::time::Duration::ZERO;
        let mut settle = |document: &mut RuntimeDocument| {
            let viewport = LayoutViewport::new(640.0, 480.0);
            document.flush(viewport, &mut MeasureTextShaper).unwrap();
            clock += std::time::Duration::from_secs(1);
            document.context_mut().advance_animations(clock);
            document.flush(viewport, &mut MeasureTextShaper).unwrap();
        };
        document
            .context_mut()
            .activate_overlay(host, dialog)
            .unwrap();
        settle(&mut document);
        assert!(
            document
                .scene()
                .primitives()
                .any(|p| p.node == text.stable_id())
        );
        document.context_mut().dismiss_overlay(host).unwrap();
        document
            .context_mut()
            .update_component(text, |text, _| text.value = "Second item".into())
            .unwrap();
        settle(&mut document);
        assert!(
            !document.scene().primitives().any(|p| [
                text.stable_id(),
                body.stable_id(),
                dialog.stable_id()
            ]
            .contains(&p.node))
        );
        document
            .context_mut()
            .activate_overlay(host, dialog)
            .unwrap();
        settle(&mut document);
        assert!(
            document
                .scene()
                .primitives()
                .any(|p| p.node == text.stable_id())
        );
    }

    #[test]
    fn scroll_and_frozen_transform_publish_matching_hit_and_accessibility_in_one_flush() {
        use nana_ui_core::{OverflowSpec, PaintTransform};
        use nana_ui_runtime::{
            AccessibilityRole, AccessibilityState, InteractionState, LayoutBox, MutationQueue,
            NodeKind, NodeStyle, ScrollOffset,
        };
        let document = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let ids = [1, 2, 3].map(|id| StableNodeId::new(id).unwrap());
        let mut queue = MutationQueue::new();
        for id in ids {
            queue.create(id, document, NodeKind::Element { tag: "div".into() });
            queue.write_layout(
                id,
                LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: 100.0,
                    // The frozen row's parent reaches 200 down the 100px
                    // scrollport, so it scrolls the 60 below.
                    height: match id {
                        _ if id == ids[0] => 100.0,
                        _ if id == ids[1] => 200.0,
                        _ => 20.0,
                    },
                },
            );
        }
        queue.insert(ids[0], ids[1], None);
        queue.insert(ids[1], ids[2], None);
        queue.set_style(
            ids[0],
            NodeStyle {
                layout: Arc::new(LayoutStyle {
                    overflow_y: OverflowSpec::Scroll,
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        queue.set_interaction(
            ids[2],
            InteractionState {
                pointer_events: true,
                focusable: true,
            },
        );
        queue.set_accessibility(
            ids[2],
            AccessibilityState {
                role: AccessibilityRole::Button,
                ..Default::default()
            },
        );
        runtime.context_mut().commit_mutations(queue).unwrap();
        runtime.flush_with(|_, _| Ok(())).unwrap();
        let mut change = MutationQueue::new();
        change.set_scroll_offset(ids[0], ScrollOffset { x: 0.0, y: 60.0 });
        let mut layout = LayoutStyle::default();
        layout.transforms.transform = Some(PaintTransform {
            f: 60.0,
            ..Default::default()
        });
        change.set_style(
            ids[1],
            NodeStyle {
                layout: Arc::new(layout),
                ..Default::default()
            },
        );
        runtime.context_mut().commit_mutations(change).unwrap();
        let update = runtime.flush_with(|_, _| Ok(())).unwrap();
        assert_eq!(
            runtime.context().world().hit_test(document, 10.0, 10.0),
            Some(ids[2])
        );
        // The scroll is the scroller's and the frozen move the row's: the
        // button keeps its offset in the row, and the delta hands out the
        // two boxes that changed.
        let updated = |id| {
            update
                .accessibility
                .updated
                .iter()
                .find(|node| node.id == id)
                .cloned()
        };
        assert_eq!(updated(ids[0]).unwrap().scroll, [0.0, 60.0]);
        assert_eq!(updated(ids[1]).unwrap().bounds.y, 60.0);
        let tree = runtime.context().world().project_accessibility(document);
        let accessible = tree.iter().find(|node| node.id == ids[2]).unwrap();
        assert_eq!(accessible.bounds.y, 0.0);
        assert_eq!(
            runtime.scene().draw_node_bounds(ids[2]).unwrap().y,
            accessible.bounds.y
        );
        // Through the scroll and the move, it stands where it is hit.
        let placed = nana_ui_runtime::AccessibilityPlacements::new(&tree)
            .viewport_bounds(ids[2])
            .unwrap();
        assert_eq!(placed.y, 0.0);
    }

    #[test]
    fn retained_overlay_close_preserves_scroll_offset_through_layout() {
        use nana_ui_runtime::{
            Dialog, MeasureTextShaper, ModalSlots, NodeStyle, OverlayHost, ScrollAxes,
            ScrollOffset, ScrollView, Stack, Text,
        };
        use std::time::Duration;

        let document = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let cx = runtime.context_mut();
        let host = cx.create_component(document, OverlayHost::new()).unwrap();
        let dialog = cx
            .create_component(document, Dialog::new("Settings"))
            .unwrap();
        let mut style = NodeStyle::default();
        Arc::make_mut(&mut style.layout).width = Some(LengthSpec::Px(200.0));
        Arc::make_mut(&mut style.layout).height = Some(LengthSpec::Px(120.0));
        let scroll = cx
            .create_component(document, ScrollView::new(ScrollAxes::Vertical).style(style))
            .unwrap();
        let body = cx
            .create_detached_component(document, Stack::column(0.0))
            .unwrap();
        cx.append_child(host, dialog).unwrap();
        cx.append_child(body, scroll).unwrap();
        cx.set_modal_slots(
            dialog,
            ModalSlots {
                body: Some(body.stable_id()),
                ..Default::default()
            },
        )
        .unwrap();
        for index in 0..10 {
            let mut style = NodeStyle::default();
            Arc::make_mut(&mut style.layout).height = Some(LengthSpec::Px(40.0));
            let row = cx
                .create_component(document, Text::new(format!("Row {index}")).style(style))
                .unwrap();
            cx.append_child(scroll, row).unwrap();
        }
        cx.activate_overlay(host, dialog).unwrap();
        cx.advance_animations(Duration::from_secs(1));
        let viewport = LayoutViewport::new(640.0, 480.0);
        let mut shaper = MeasureTextShaper;
        runtime.flush(viewport, &mut shaper).unwrap();
        let offset = ScrollOffset { x: 0.0, y: 80.0 };
        runtime.context_mut().scroll_to(scroll, offset).unwrap();
        runtime.flush(viewport, &mut shaper).unwrap();
        assert_eq!(
            runtime.context().world().scroll_offset(scroll.stable_id()),
            Some(offset)
        );
        runtime.context_mut().dismiss_overlay(host).unwrap();
        runtime
            .context_mut()
            .advance_animations(Duration::from_secs(2));
        runtime.flush(viewport, &mut shaper).unwrap();
        assert_eq!(
            runtime.context().world().scroll_offset(scroll.stable_id()),
            Some(offset)
        );
        runtime
            .context_mut()
            .activate_overlay(host, dialog)
            .unwrap();
        runtime
            .context_mut()
            .advance_animations(Duration::from_secs(3));
        runtime.flush(viewport, &mut shaper).unwrap();
        assert_eq!(
            runtime.context().world().scroll_offset(scroll.stable_id()),
            Some(offset)
        );
    }

    #[test]
    fn retained_overlay_descendants_leave_the_paint_scene_on_close_and_switch() {
        use nana_ui_runtime::{
            Card, Dialog, MeasureTextShaper, ModalSlots, OverlayHost, Stack, Text,
        };
        use std::time::Duration;

        let document = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let cx = runtime.context_mut();
        let host = cx.create_component(document, OverlayHost::new()).unwrap();
        let dialog = cx
            .create_component(document, Dialog::new("Settings"))
            .unwrap();
        let dlg_body = cx
            .create_detached_component(document, Stack::column(0.0))
            .unwrap();
        let title = cx
            .create_component(document, Text::new("Settings title"))
            .unwrap();
        let body = cx.create_component(document, Card::new()).unwrap();
        let action = cx.create_component(document, Button::new("Save")).unwrap();
        let other = cx.create_component(document, Dialog::new("Other")).unwrap();
        let other_body = cx
            .create_detached_component(document, Stack::column(0.0))
            .unwrap();
        let other_action = cx
            .create_component(document, Button::new("Other action"))
            .unwrap();
        cx.append_child(host, dialog).unwrap();
        cx.append_child(dlg_body, title).unwrap();
        cx.append_child(dlg_body, body).unwrap();
        cx.append_child(body, action).unwrap();
        cx.set_modal_slots(
            dialog,
            ModalSlots {
                body: Some(dlg_body.stable_id()),
                ..Default::default()
            },
        )
        .unwrap();
        cx.append_child(host, other).unwrap();
        cx.append_child(other_body, other_action).unwrap();
        cx.set_modal_slots(
            other,
            ModalSlots {
                body: Some(other_body.stable_id()),
                ..Default::default()
            },
        )
        .unwrap();
        // The metrics-only shaper does not emit glyph runs; give the title a
        // background so its scene contribution is still independently tested.
        cx.update_component(title, |text, _| {
            Arc::make_mut(&mut text.style.layout)
                .paint_colors
                .background = Some(nana_ui_core::PaintColor::srgb([0.2, 0.3, 0.4, 1.0]));
        })
        .unwrap();
        // Explicit CSS visibility must not resurrect a retained inactive branch.
        cx.update_component(action, |button, _| {
            Arc::make_mut(&mut button.style.layout).paint.visibility =
                Some(nana_ui_core::VisibilitySpec::Visible);
        })
        .unwrap();
        cx.activate_overlay(host, dialog).unwrap();
        cx.advance_animations(Duration::from_secs(1));
        let viewport = LayoutViewport::new(640.0, 480.0);
        let mut shaper = MeasureTextShaper;
        runtime.flush(viewport, &mut shaper).unwrap();
        let painted = |runtime: &RuntimeDocument, id| {
            runtime
                .scene()
                .primitives()
                .any(|primitive| primitive.id.node == id)
        };
        let branch = [
            dialog.stable_id(),
            title.stable_id(),
            body.stable_id(),
            action.stable_id(),
        ];
        for id in branch {
            assert!(painted(&runtime, id), "open dialog node {id:?} must paint");
        }
        runtime.context_mut().dismiss_overlay(host).unwrap();
        runtime
            .context_mut()
            .advance_animations(Duration::from_secs(2));
        runtime.flush(viewport, &mut shaper).unwrap();
        for id in branch {
            assert!(
                !painted(&runtime, id),
                "closed dialog node {id:?} left paint primitives"
            );
        }
        assert!(runtime.scene().primitives().next().is_none());
        runtime
            .context_mut()
            .activate_overlay(host, dialog)
            .unwrap();
        runtime
            .context_mut()
            .advance_animations(Duration::from_secs(3));
        runtime.flush(viewport, &mut shaper).unwrap();
        for id in branch {
            assert!(
                painted(&runtime, id),
                "reopened dialog node {id:?} must paint"
            );
        }
        runtime.context_mut().activate_overlay(host, other).unwrap();
        runtime
            .context_mut()
            .advance_animations(Duration::from_secs(4));
        runtime.flush(viewport, &mut shaper).unwrap();
        for id in branch {
            assert!(
                !painted(&runtime, id),
                "replaced dialog node {id:?} left paint primitives"
            );
        }
        assert!(painted(&runtime, other_action.stable_id()));
    }

    #[test]
    fn focused_textarea_typing_settles_the_frame() {
        use nana_ui_runtime::{MeasureTextShaper, TextArea, TextSelection};

        let document = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let area = runtime
            .context_mut()
            .mount_view_root(document, || {
                widget(
                    TextArea::new("@fragment\nfn fs_main() {\n  return x;\n}\n")
                        .highlight("wgsl")
                        .line_numbers(true)
                        .code_editor(true),
                )
            })
            .unwrap()
            .root::<TextArea>()
            .unwrap();
        assert!(
            runtime
                .context_mut()
                .focus_node(document, area.stable_id())
                .unwrap()
        );

        let mut shaper = MeasureTextShaper;
        let viewport = LayoutViewport::new(800.0, 600.0);
        runtime.flush(viewport, &mut shaper).unwrap();

        // Place the caret mid-document like a pointer press would.
        let place_caret = std::env::var("SETTLE_CARET").is_ok();
        if place_caret {
            runtime
                .context_mut()
                .update_component(area, |editor: &mut TextArea, _| {
                    editor.state.selection = TextSelection::caret(10);
                })
                .unwrap();
            runtime.flush(viewport, &mut shaper).unwrap();
        }

        // Type one character through the framework editing path.
        if std::env::var("SETTLE_TYPE").is_ok() {
            assert!(
                runtime
                    .context_mut()
                    .replace_text_area_selection(area, "A")
                    .unwrap()
            );
        }

        // The next frames must settle instead of re-dirtying layout forever.
        for pass in 0..6 {
            let update = runtime.flush(viewport, &mut shaper).unwrap();
            let world = runtime.context().world();
            let scroll = world.scroll_offset(area.stable_id());
            let box_layout = world.layout_box(area.stable_id());
            let metrics = world.text_metrics(area.stable_id());
            let counters = runtime.context().last_work_counters();
            println!(
                "pass {pass}: idle={} changed={} prims={} gen={} scroll={:?} layout={:?} metrics={:?}",
                update.is_idle(),
                counters.entities_changed,
                update.scene.primitive_count,
                update.generation,
                scroll,
                box_layout,
                metrics.map(|m| (m.width, m.height)),
            );
            assert!(
                update.is_idle() || counters.entities_changed == 0,
                "frame did not settle: changed={}",
                counters.entities_changed
            );
        }
    }

    #[test]
    fn frame_driver_is_incremental_and_static_documents_are_idle() {
        let document = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let button = runtime
            .context_mut()
            .mount_view_root(document, || widget(Button::new("Build")))
            .unwrap()
            .root::<Button>()
            .unwrap();
        struct TestShaper;
        impl nana_ui_runtime::TextShaper for TestShaper {
            fn shape(
                &mut self,
                _id: StableNodeId,
                text: &TextContent,
                _style: &ComputedStyle,
                constraints: nana_ui_runtime::TextShapeConstraints,
            ) -> TextMetrics {
                let intrinsic = text.value.len() as f32 * 8.0;
                let width = constraints.max_width.unwrap_or(intrinsic).min(intrinsic);
                TextMetrics {
                    width,
                    height: if constraints.wrap && width < intrinsic {
                        36.0
                    } else {
                        18.0
                    },
                    ascent: None,
                }
            }
        }

        let first = runtime
            .flush(LayoutViewport::new(320.0, 180.0), &mut TestShaper)
            .unwrap();
        assert!(!first.is_idle());
        assert_eq!(first.scene.primitive_count, 2);
        let layout = runtime
            .context()
            .world()
            .layout_box(button.stable_id())
            .unwrap();
        assert!(layout.width > 0.0);
        assert_eq!(layout.height, 32.0);
        let generation = first.generation;
        let first_counters = runtime.context().last_work_counters();
        assert!(first_counters.entities_total >= 1);
        assert!(first_counters.entities_changed > 0);
        assert!(first_counters.render_nodes_extracted > 0);
        let first_profile = runtime.context().last_frame_profile().clone();
        assert_eq!(
            first_profile
                .stage(nana_ui_runtime::FrameStage::Style)
                .unwrap()
                .status,
            nana_ui_runtime::StageStatus::Ran
        );
        assert_eq!(
            first_profile
                .stage(nana_ui_runtime::FrameStage::TextShape)
                .unwrap()
                .status,
            nana_ui_runtime::StageStatus::Ran
        );
        assert_eq!(
            first_profile
                .stage(nana_ui_runtime::FrameStage::Extract)
                .unwrap()
                .status,
            nana_ui_runtime::StageStatus::Ran
        );
        assert_eq!(
            first_profile
                .stage(nana_ui_runtime::FrameStage::GpuUpload)
                .unwrap()
                .status,
            nana_ui_runtime::StageStatus::Unsupported
        );

        let idle = runtime
            .flush(LayoutViewport::new(320.0, 180.0), &mut TestShaper)
            .unwrap();
        assert!(idle.is_idle());
        assert_eq!(idle.generation, generation);
        assert_eq!(idle.scene.updated_nodes, 0);
        assert_eq!(runtime.context().last_work_counters(), first_counters);
        assert_eq!(runtime.context().last_frame_profile(), &first_profile);
        assert_eq!(
            runtime
                .context()
                .last_frame_profile()
                .stage(nana_ui_runtime::FrameStage::GpuUpload)
                .unwrap()
                .status,
            nana_ui_runtime::StageStatus::Unsupported
        );

        let full_before_resize = runtime.context().layout_full_invocations();
        let passes_before_resize = runtime.context().layout_invocations();
        let resized = runtime
            .flush(LayoutViewport::new(640.0, 180.0), &mut TestShaper)
            .unwrap();
        assert!(!resized.is_idle());
        assert_eq!(
            runtime.context().layout_invocations() - passes_before_resize,
            1,
            "viewport change must run one layout pass, not a pre-layout plus drain layout"
        );
        assert_eq!(
            runtime.context().layout_full_invocations() - full_before_resize,
            0,
            "a document with no viewport-relative box must resize against the retained cache"
        );
    }

    #[test]
    fn a_viewport_relative_box_follows_a_resize_without_discarding_the_cache() {
        use nana_ui_core::{LayoutStyle, LengthSpec, ViewportAxis};

        struct TestShaper;
        impl nana_ui_runtime::TextShaper for TestShaper {
            fn shape(
                &mut self,
                _id: StableNodeId,
                text: &TextContent,
                _style: &ComputedStyle,
                _constraints: nana_ui_runtime::TextShapeConstraints,
            ) -> TextMetrics {
                TextMetrics {
                    width: text.value.len() as f32 * 8.0,
                    height: 18.0,
                    ascent: None,
                }
            }
        }

        let document = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let half_viewport = LayoutStyle {
            height: Some(LengthSpec::Viewport {
                axis: ViewportAxis::Height,
                value: 50.0,
            }),
            ..Default::default()
        };
        let button = runtime
            .context_mut()
            .mount_view_root(document, || {
                widget(Button::new("Build").layout(Arc::new(half_viewport)))
            })
            .unwrap()
            .root::<Button>()
            .unwrap();
        runtime
            .flush(LayoutViewport::new(320.0, 180.0), &mut TestShaper)
            .unwrap();
        assert_eq!(
            runtime
                .context()
                .world()
                .layout_box(button.stable_id())
                .unwrap()
                .height,
            90.0
        );

        let full_before_resize = runtime.context().layout_full_invocations();
        runtime
            .flush(LayoutViewport::new(320.0, 360.0), &mut TestShaper)
            .unwrap();
        assert_eq!(
            runtime.context().layout_full_invocations() - full_before_resize,
            0,
            "a vh box dirties with the document roots and keeps the retained cache"
        );
        assert_eq!(
            runtime
                .context()
                .world()
                .layout_box(button.stable_id())
                .unwrap()
                .height,
            180.0,
            "the vh box must follow the new viewport"
        );
    }

    #[test]
    fn a_fixed_overlay_follows_a_resize_without_a_full_layout() {
        use nana_ui_core::{LayoutStyle, LengthSpec, PositionSpec};

        struct TestShaper;
        impl nana_ui_runtime::TextShaper for TestShaper {
            fn shape(
                &mut self,
                _id: StableNodeId,
                text: &TextContent,
                _style: &ComputedStyle,
                _constraints: nana_ui_runtime::TextShapeConstraints,
            ) -> TextMetrics {
                TextMetrics {
                    width: text.value.len() as f32 * 8.0,
                    height: 18.0,
                    ascent: None,
                }
            }
        }

        let document = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let overlay = LayoutStyle {
            position: PositionSpec::Fixed,
            width: Some(LengthSpec::Px(40.0)),
            height: Some(LengthSpec::Px(24.0)),
            offset_left: Some(LengthSpec::Px(8.0)),
            offset_top: Some(LengthSpec::Px(8.0)),
            ..Default::default()
        };
        let button = runtime
            .context_mut()
            .mount_view_root(document, || {
                widget(Button::new("Go").layout(Arc::new(overlay)))
            })
            .unwrap()
            .root::<Button>()
            .unwrap();
        runtime
            .flush(LayoutViewport::new(320.0, 180.0), &mut TestShaper)
            .unwrap();
        assert!(
            runtime.context().world().uses_viewport_basis(),
            "position:fixed must register as a viewport-basis box"
        );
        let before = runtime
            .context()
            .world()
            .layout_box(button.stable_id())
            .unwrap();
        assert_eq!((before.width, before.height), (40.0, 24.0));

        let full_before_resize = runtime.context().layout_full_invocations();
        runtime
            .flush(LayoutViewport::new(640.0, 360.0), &mut TestShaper)
            .unwrap();
        assert_eq!(
            runtime.context().layout_full_invocations() - full_before_resize,
            0,
            "fixed overlay presence must not discard the retained layout cache"
        );
        let after = runtime
            .context()
            .world()
            .layout_box(button.stable_id())
            .unwrap();
        assert_eq!((after.width, after.height), (40.0, 24.0));
    }

    #[test]
    fn empty_state_keeps_its_text_block_across_reprojection() {
        use nana_ui_runtime::EmptyState;

        struct TestShaper;
        impl nana_ui_runtime::TextShaper for TestShaper {
            fn shape(
                &mut self,
                _id: StableNodeId,
                text: &TextContent,
                _style: &ComputedStyle,
                constraints: nana_ui_runtime::TextShapeConstraints,
            ) -> TextMetrics {
                let intrinsic = text.value.len() as f32 * 8.0;
                let width = constraints.max_width.unwrap_or(intrinsic).min(intrinsic);
                TextMetrics {
                    width,
                    height: 18.0,
                    ascent: None,
                }
            }
        }

        let document = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let empty = runtime
            .context_mut()
            .mount_view_root(document, || widget(EmptyState::new("Nothing here yet")))
            .unwrap()
            .root::<EmptyState>()
            .unwrap();
        runtime
            .flush(LayoutViewport::new(320.0, 180.0), &mut TestShaper)
            .unwrap();
        let settled = runtime
            .context()
            .world()
            .layout_box(empty.stable_id())
            .unwrap()
            .height;
        assert!(
            settled > 48.0,
            "shaped title must add height on top of the 24px insets, got {settled}"
        );

        // A reprojection of an unchanged component rewrites the style carrying
        // the shaped text block.
        runtime.context_mut().reproject_component(empty).unwrap();
        runtime
            .flush(LayoutViewport::new(320.0, 180.0), &mut TestShaper)
            .unwrap();

        let after = runtime
            .context()
            .world()
            .layout_box(empty.stable_id())
            .unwrap()
            .height;
        assert_eq!(
            after, settled,
            "re-projection collapsed the empty state's text block"
        );

        let idle = runtime
            .flush(LayoutViewport::new(320.0, 180.0), &mut TestShaper)
            .unwrap();
        assert!(
            idle.is_idle(),
            "republishing the shaped block must not keep the document dirty ({} passes)",
            idle.passes
        );
    }

    #[test]
    fn multi_pass_flush_updates_the_hit_index_once() {
        use nana_ui_runtime::{EmptyState, Stack, Text};

        struct TestShaper;
        impl nana_ui_runtime::TextShaper for TestShaper {
            fn shape(
                &mut self,
                _id: StableNodeId,
                text: &TextContent,
                _style: &ComputedStyle,
                constraints: nana_ui_runtime::TextShapeConstraints,
            ) -> TextMetrics {
                let intrinsic = text.value.len() as f32 * 8.0;
                let width = constraints.max_width.unwrap_or(intrinsic).min(intrinsic);
                TextMetrics {
                    width,
                    height: if constraints.wrap && width < intrinsic {
                        36.0
                    } else {
                        18.0
                    },
                    ascent: None,
                }
            }
        }

        let document = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let (_, (inspector, _empty)) = runtime
            .context_mut()
            .mount_view_root(document, || {
                let inspector = entity_ref::<Text>();
                let empty = entity_ref::<EmptyState>();
                let fixed_inspector = nana_ui_runtime::NodeStyle {
                    layout: Arc::new(LayoutStyle {
                        width: Some(LengthSpec::Px(240.0)),
                        height: Some(LengthSpec::Px(60.0)),
                        ..LayoutStyle::default()
                    }),
                    ..Default::default()
                };
                let view = widget(Stack::row(8.0)).children((
                    widget(EmptyState::new("Stage placeholder")).entity_ref(empty),
                    widget(Button::new("Action")),
                    widget(Stack::column(0.0).style(fixed_inspector))
                        .children(widget(Text::new("inspector")).entity_ref(inspector)),
                ));
                with_refs(view, (inspector, empty))
            })
            .unwrap();

        let first = runtime
            .flush(LayoutViewport::new(1280.0, 720.0), &mut TestShaper)
            .unwrap();
        let built = hit_entries_built(&runtime);
        let live = runtime.context().world().len();

        // The settle loop ran several passes. Rebuilding per pass cost the index
        // once per pass while only the last result was ever observable, so the
        // frame's total must stay within a single document's worth of entries.
        assert!(first.passes > 1, "expected a multi-pass settle");
        assert_eq!(first.scene.updated_nodes, runtime.scene().node_count());
        assert_eq!(
            first.scene.rebuilt_primitives,
            runtime.scene().primitive_count()
        );
        assert!(
            built <= live,
            "{} passes built {built} hit entries for {live} nodes",
            first.passes
        );

        // Retyping one leaf must patch only what moved. Layout invalidation
        // propagates to ancestors, so a patch keyed on scheduled layout instead
        // of written boxes lands back at the document root and rebuilds the
        // whole index for a single label.
        let mut retype = nana_ui_runtime::MutationQueue::new();
        retype.set_text(
            inspector.stable_id(),
            TextContent {
                value: "inspector pane".into(),
            },
        );
        runtime.context_mut().commit_mutations(retype).unwrap();
        runtime
            .flush(LayoutViewport::new(1280.0, 720.0), &mut TestShaper)
            .unwrap();
        let edit_built = hit_entries_built(&runtime);
        assert!(
            edit_built < live,
            "one leaf edit built {edit_built} hit entries for {live} nodes; expected a patch, not a rebuild"
        );
    }

    /// Hit entries the last flush built. Frame counters are scoped to the
    /// flush, so this covers every settle pass in it.
    fn hit_entries_built(runtime: &RuntimeDocument) -> usize {
        runtime
            .context()
            .world()
            .last_work_counters()
            .hit_test_nodes_rebuilt
            .unwrap_or_default()
    }

    #[test]
    fn viewport_resize_and_wrapped_text_reflow_without_application_geometry() {
        let document = DocumentId::new(1).unwrap();
        let node = StableNodeId::new(7).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let mut mutations = nana_ui_runtime::MutationQueue::new();
        mutations.create(node, document, nana_ui_runtime::NodeKind::Text);
        mutations.set_text(
            node,
            TextContent {
                value: "a deliberately long line".into(),
            },
        );
        mutations.set_style(
            node,
            nana_ui_runtime::NodeStyle {
                layout: Arc::new(LayoutStyle {
                    width: Some(LengthSpec::Fill),
                    ..LayoutStyle::default()
                }),
                ..nana_ui_runtime::NodeStyle::default()
            },
        );
        runtime.context_mut().commit_mutations(mutations).unwrap();

        struct WrappingShaper;
        impl nana_ui_runtime::TextShaper for WrappingShaper {
            fn shape(
                &mut self,
                _id: StableNodeId,
                _text: &TextContent,
                _style: &ComputedStyle,
                constraints: nana_ui_runtime::TextShapeConstraints,
            ) -> TextMetrics {
                let width = constraints.max_width.unwrap_or(200.0).min(200.0);
                TextMetrics {
                    width,
                    height: if constraints.wrap && width < 200.0 {
                        36.0
                    } else {
                        18.0
                    },
                    ascent: None,
                }
            }
        }

        runtime
            .flush(LayoutViewport::new(100.0, 80.0), &mut WrappingShaper)
            .unwrap();
        let first = runtime.context().world().layout_box(node).unwrap();
        assert_eq!((first.width, first.height), (100.0, 36.0));

        let resized = runtime
            .flush(LayoutViewport::new(60.0, 80.0), &mut WrappingShaper)
            .unwrap();
        assert!(!resized.is_idle());
        let second = runtime.context().world().layout_box(node).unwrap();
        assert_eq!((second.width, second.height), (60.0, 36.0));
    }

    #[test]
    fn failed_frame_restores_dirty_work_and_does_not_publish_a_partial_scene() {
        let document = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        runtime
            .context_mut()
            .mount_view_root(document, || widget(Button::new("Retry")))
            .unwrap();

        struct RetryShaper(bool);
        impl nana_ui_runtime::TextShaper for RetryShaper {
            fn shape(
                &mut self,
                _id: StableNodeId,
                text: &TextContent,
                _style: &ComputedStyle,
                _constraints: nana_ui_runtime::TextShapeConstraints,
            ) -> TextMetrics {
                if !self.0 {
                    self.0 = true;
                    return TextMetrics {
                        width: f32::NAN,
                        height: 18.0,
                        ascent: None,
                    };
                }
                TextMetrics {
                    width: text.value.len() as f32 * 8.0,
                    height: 18.0,
                    ascent: None,
                }
            }
        }

        let mut shaper = RetryShaper(false);
        assert!(
            runtime
                .flush(LayoutViewport::new(320.0, 180.0), &mut shaper)
                .is_err()
        );
        assert!(runtime.scene().is_empty());

        let retried = runtime
            .flush(LayoutViewport::new(320.0, 180.0), &mut shaper)
            .unwrap();
        assert!(!retried.is_idle());
        assert_eq!(retried.scene.primitive_count, 2);
    }

    #[test]
    fn equivalent_layout_recompute_does_not_rebuild_scene_hit_or_accessibility() {
        struct IdleShaper;
        impl nana_ui_runtime::TextShaper for IdleShaper {
            fn shape(
                &mut self,
                _id: StableNodeId,
                _text: &TextContent,
                _style: &ComputedStyle,
                _constraints: nana_ui_runtime::TextShapeConstraints,
            ) -> TextMetrics {
                TextMetrics {
                    width: 0.0,
                    height: 0.0,
                    ascent: None,
                }
            }
        }

        let document = DocumentId::new(1).unwrap();
        let root = StableNodeId::new(1).unwrap();
        let section = StableNodeId::new(2).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let mut queue = MutationQueue::new();
        queue.create(root, document, NodeKind::Document);
        queue.create(
            section,
            document,
            NodeKind::Element {
                tag: "section".into(),
            },
        );
        queue.insert(root, section, None);
        queue.set_style(
            section,
            NodeStyle {
                layout: Arc::new(LayoutStyle {
                    width: Some(LengthSpec::Px(120.0)),
                    height: Some(LengthSpec::Px(32.0)),
                    ..LayoutStyle::default()
                }),
                ..NodeStyle::default()
            },
        );
        queue.set_interaction(
            section,
            nana_ui_runtime::InteractionState {
                pointer_events: true,
                focusable: true,
            },
        );
        runtime.context_mut().commit_mutations(queue).unwrap();
        let mut shaper = IdleShaper;
        let viewport = LayoutViewport::new(200.0, 100.0);
        runtime.flush(viewport, &mut shaper).unwrap();

        let generation = runtime.context().world().layout_generation();
        let before = runtime.context().world().layout_box(section).unwrap();
        assert_eq!(before.width, 120.0);
        assert_eq!(
            runtime
                .scene()
                .node_bounds(section)
                .map(|bounds| bounds.width),
            Some(120.0)
        );
        let inside = (before.x + 4.0, before.y + 4.0);
        let outside = (before.x + before.width + 8.0, before.y + 4.0);
        assert_eq!(
            runtime
                .context()
                .world()
                .hit_test(document, inside.0, inside.1),
            Some(section)
        );
        assert_ne!(
            runtime
                .context()
                .world()
                .hit_test(document, outside.0, outside.1),
            Some(section)
        );

        let mut restyle = runtime
            .context()
            .world()
            .node_style(section)
            .unwrap()
            .clone();
        Arc::make_mut(&mut restyle.layout).min_width = Some(LengthSpec::Px(10.0));
        let mut queue = MutationQueue::new();
        queue.set_style(section, restyle);
        runtime.context_mut().commit_mutations(queue).unwrap();
        let noop = runtime.flush(viewport, &mut shaper).unwrap();
        assert!(
            !noop.is_idle(),
            "the min-width write must still run a layout pass"
        );
        assert_eq!(noop.layout_generation, generation);
        assert_eq!(noop.scene.updated_nodes, 0);
        assert!(noop.accessibility.updated.is_empty());
        assert_eq!(hit_entries_built(&runtime), 0);
        assert_eq!(
            runtime
                .scene()
                .node_bounds(section)
                .map(|bounds| bounds.width),
            Some(120.0)
        );
        assert_eq!(
            runtime
                .context()
                .world()
                .hit_test(document, inside.0, inside.1),
            Some(section)
        );

        let mut paint = runtime
            .context()
            .world()
            .node_style(section)
            .unwrap()
            .clone();
        Arc::make_mut(&mut paint.layout).paint_colors.background =
            Some(nana_ui_core::PaintColor::srgb([0.2, 0.4, 0.8, 1.0]));
        let mut queue = MutationQueue::new();
        queue.set_style(section, paint);
        runtime.context_mut().commit_mutations(queue).unwrap();
        let painted = runtime.flush(viewport, &mut shaper).unwrap();
        assert_eq!(painted.layout_generation, generation);
        assert!(painted.scene.updated_nodes >= 1);
        assert!(painted.accessibility.updated.is_empty());
        assert_eq!(hit_entries_built(&runtime), 0);
        assert_eq!(
            runtime
                .scene()
                .node_bounds(section)
                .map(|bounds| bounds.width),
            Some(120.0)
        );

        let mut focus = MutationQueue::new();
        focus.request_focus(document, Some(section));
        runtime.context_mut().commit_mutations(focus).unwrap();
        let focused = runtime.flush(viewport, &mut shaper).unwrap();
        assert_eq!(focused.layout_generation, generation);
        assert!(focused.scene.updated_nodes >= 1);
        assert!(
            focused
                .accessibility
                .updated
                .iter()
                .any(|node| node.id == section)
        );
        assert_eq!(hit_entries_built(&runtime), 0);

        let mut widen = runtime
            .context()
            .world()
            .node_style(section)
            .unwrap()
            .clone();
        Arc::make_mut(&mut widen.layout).width = Some(LengthSpec::Px(180.0));
        let mut queue = MutationQueue::new();
        queue.set_style(section, widen);
        runtime.context_mut().commit_mutations(queue).unwrap();
        let moved = runtime.flush(viewport, &mut shaper).unwrap();
        assert!(moved.layout_generation > generation);
        assert!(moved.scene.updated_nodes >= 1);
        assert_eq!(
            runtime
                .scene()
                .node_bounds(section)
                .map(|bounds| bounds.width),
            Some(180.0)
        );
        assert!(
            moved
                .accessibility
                .updated
                .iter()
                .any(|node| node.id == section && (node.bounds.width - 180.0).abs() < 0.01)
        );
        assert!(hit_entries_built(&runtime) > 0);
        assert_eq!(
            runtime
                .context()
                .world()
                .hit_test(document, outside.0, outside.1),
            Some(section),
            "the point just past the old edge must hit the widened section"
        );
    }

    #[test]
    fn disabled_accessibility_skips_delta_projection_until_full_snapshot() {
        struct IdleShaper;
        impl TextShaper for IdleShaper {
            fn shape(
                &mut self,
                _id: StableNodeId,
                _text: &TextContent,
                _style: &ComputedStyle,
                _constraints: nana_ui_runtime::TextShapeConstraints,
            ) -> TextMetrics {
                TextMetrics {
                    width: 0.0,
                    height: 0.0,
                    ascent: None,
                }
            }
        }

        let document = DocumentId::new(1).unwrap();
        let section = StableNodeId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        runtime.set_accessibility_enabled(false);
        assert!(!runtime.accessibility_enabled());

        let mut style = NodeStyle::default();
        Arc::make_mut(&mut style.layout).width = Some(LengthSpec::Px(120.0));
        Arc::make_mut(&mut style.layout).height = Some(LengthSpec::Px(40.0));
        let mut queue = MutationQueue::new();
        queue.create(
            section,
            document,
            NodeKind::Element {
                tag: "section".into(),
            },
        );
        queue.set_style(section, style);
        queue.set_accessibility(
            section,
            nana_ui_runtime::AccessibilityState {
                label: Some("Primary section".into()),
                ..Default::default()
            },
        );
        runtime.context_mut().commit_mutations(queue).unwrap();

        let mut shaper = IdleShaper;
        let viewport = LayoutViewport::new(800.0, 600.0);
        let first = runtime.flush(viewport, &mut shaper).unwrap();
        assert!(first.accessibility.updated.is_empty());
        assert!(first.accessibility.removed.is_empty());

        let snapshot = runtime.context().world().project_accessibility(document);
        assert!(
            snapshot
                .iter()
                .any(|node| node.id == section && node.label.as_deref() == Some("Primary section"))
        );

        runtime.set_accessibility_enabled(true);
        let mut rename = MutationQueue::new();
        rename.set_accessibility(
            section,
            nana_ui_runtime::AccessibilityState {
                label: Some("Updated section".into()),
                ..Default::default()
            },
        );
        runtime.context_mut().commit_mutations(rename).unwrap();
        let second = runtime.flush(viewport, &mut shaper).unwrap();
        assert!(
            second
                .accessibility
                .updated
                .iter()
                .any(|node| node.id == section && node.label.as_deref() == Some("Updated section"))
        );
    }

    #[test]
    fn idle_paused_and_finished_holding_compositor_tracks_do_not_clone_shared_scene() {
        use nana_ui_core::motion::{
            AnimationDirection, AnimationFillMode, AnimationIteration, AnimationPlayState,
            AnimationPlayback,
        };

        struct NoopShaper;
        impl TextShaper for NoopShaper {
            fn shape(
                &mut self,
                _id: StableNodeId,
                _text: &TextContent,
                _style: &ComputedStyle,
                _constraints: nana_ui_runtime::TextShapeConstraints,
            ) -> TextMetrics {
                TextMetrics {
                    width: 0.0,
                    height: 0.0,
                    ascent: None,
                }
            }
        }

        let document = DocumentId::new(1).unwrap();
        let node = StableNodeId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let mut queue = MutationQueue::new();
        queue.create(node, document, NodeKind::Document);
        queue.start_animation(
            AnimationSpec::new(
                AnimationId::new(1).unwrap(),
                node,
                Duration::ZERO,
                Duration::from_millis(40),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Opacity)
            .with_playback(AnimationPlayback {
                iteration_count: AnimationIteration::ONCE,
                direction: AnimationDirection::Normal,
                fill_mode: AnimationFillMode::Forwards,
                play_state: AnimationPlayState::Running,
                paused_at: None,
            })
            .with_range(
                MotionValue::Scalar(1.0),
                MotionTo::Value(MotionValue::Scalar(0.5)),
            ),
        );
        runtime.context_mut().commit_mutations(queue).unwrap();
        let mut shaper = NoopShaper;
        let viewport = LayoutViewport::new(200.0, 200.0);

        // Advance past promote hold and completion so the forwards-holding track settles.
        runtime
            .context_mut()
            .advance_animations(Duration::from_millis(16));
        let _ = runtime.flush(viewport, &mut shaper).unwrap();
        runtime
            .context_mut()
            .advance_animations(Duration::from_millis(60));
        let _ = runtime.flush(viewport, &mut shaper).unwrap();
        assert!(!runtime.compositor_needs_tick());

        // Hold an external Arc<UiScene> as the renderer does, then flush idle frames.
        let held_scene = runtime.shared_scene();
        for ms in [80u64, 100, 120] {
            runtime
                .context_mut()
                .advance_animations(Duration::from_millis(ms));
            let _ = runtime.flush(viewport, &mut shaper).unwrap();
            let current = runtime.shared_scene();
            assert!(
                Arc::ptr_eq(&held_scene, &current),
                "finished-holding compositor track cloned shared UiScene at {ms}ms"
            );
        }

        // Start a new track and pause it: once settled, subsequent flushes must not clone.
        let mut queue = MutationQueue::new();
        queue.start_animation(
            AnimationSpec::new(
                AnimationId::new(2).unwrap(),
                node,
                Duration::from_millis(120),
                Duration::from_millis(200),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Opacity)
            .with_range(
                MotionValue::Scalar(0.5),
                MotionTo::Value(MotionValue::Scalar(0.9)),
            ),
        );
        runtime.context_mut().commit_mutations(queue).unwrap();
        let _ = runtime.flush(viewport, &mut shaper).unwrap();
        let mut pause = MutationQueue::new();
        pause.pause_animation(AnimationId::new(2).unwrap());
        runtime.context_mut().commit_mutations(pause).unwrap();
        let _ = runtime.flush(viewport, &mut shaper).unwrap();
        assert!(!runtime.compositor_needs_tick());
        let held_paused = runtime.shared_scene();
        for ms in [140u64, 160] {
            runtime
                .context_mut()
                .advance_animations(Duration::from_millis(ms));
            let _ = runtime.flush(viewport, &mut shaper).unwrap();
            let current = runtime.shared_scene();
            assert!(
                Arc::ptr_eq(&held_paused, &current),
                "paused compositor track cloned shared UiScene at {ms}ms"
            );
        }
    }

    #[test]
    fn list_item_leading_text_renders_in_scene() {
        use nana_ui_core::ControlSize;
        use nana_ui_runtime::{ListItem, MeasureTextShaper, Text};

        let document = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        runtime
            .context_mut()
            .mount_view_root(document, || {
                widget(ListItem::new("src/main.rs").size(ControlSize::Small))
                    .leading(widget(Text::new("M")))
            })
            .unwrap();
        let mut shaper = MeasureTextShaper;
        runtime
            .flush(LayoutViewport::new(320.0, 80.0), &mut shaper)
            .unwrap();

        let texts: Vec<&str> = runtime
            .scene()
            .primitives()
            .filter_map(|p| match &p.kind {
                nana_ui_scene::ScenePrimitiveKind::Text { content, .. } => Some(content.as_str()),
                _ => None,
            })
            .collect();
        assert!(
            texts.contains(&"M"),
            "ListItem::leading(Text) must paint in scene; got texts={texts:?}"
        );
        assert!(
            texts.contains(&"src/main.rs"),
            "ListItem label must paint in scene; got texts={texts:?}"
        );
    }

    #[test]
    fn keep_alive_stash_retires_descendant_primitives_and_restore_repaints() {
        use nana_ui_runtime::MeasureTextShaper;
        use nana_ui_runtime::view::{column, signal, text, when};

        let document = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let show = std::cell::Cell::new(None);
        runtime
            .context_mut()
            .mount_view_root(document, || {
                let flag = signal(true);
                show.set(Some(flag));
                when(flag, || column().children((text("Alpha"), text("Beta"))))
                    .otherwise(|| text("Gamma"))
                    .keep_alive()
            })
            .unwrap();
        let show = show.get().unwrap();
        let mut shaper = MeasureTextShaper;
        let viewport = LayoutViewport::new(320.0, 120.0);
        runtime.flush(viewport, &mut shaper).unwrap();

        let scene_texts = |runtime: &RuntimeDocument| -> Vec<String> {
            runtime
                .scene()
                .primitives()
                .filter_map(|p| match &p.kind {
                    nana_ui_scene::ScenePrimitiveKind::Text { content, .. } => {
                        Some(content.to_string())
                    }
                    _ => None,
                })
                .collect()
        };

        let first = scene_texts(&runtime);
        assert!(first.iter().any(|t| t == "Alpha"), "{first:?}");
        assert!(first.iter().any(|t| t == "Beta"), "{first:?}");
        assert!(!first.iter().any(|t| t == "Gamma"), "{first:?}");

        show.set(false);
        runtime.context_mut().flush_reactive().unwrap();
        runtime.flush(viewport, &mut shaper).unwrap();
        let stashed = scene_texts(&runtime);
        assert!(
            !stashed.iter().any(|t| t == "Alpha" || t == "Beta"),
            "stashed keep_alive descendants must be retired from scene; got {stashed:?}"
        );
        assert!(stashed.iter().any(|t| t == "Gamma"), "{stashed:?}");

        show.set(true);
        runtime.context_mut().flush_reactive().unwrap();
        runtime.flush(viewport, &mut shaper).unwrap();
        let restored = scene_texts(&runtime);
        assert!(restored.iter().any(|t| t == "Alpha"), "{restored:?}");
        assert!(restored.iter().any(|t| t == "Beta"), "{restored:?}");
        assert!(!restored.iter().any(|t| t == "Gamma"), "{restored:?}");
    }
}

#[cfg(test)]
#[path = "runtime_document_clip_chain_tests.rs"]
mod clip_chain_tests;
