//! Work counters, and draining what a frame has to do.

use super::*;

impl UiWorld {
    /// Whether any node still owes system work, i.e. whether the next flush has
    /// anything to do. [`Self::take_system_work`] drains this.
    ///
    /// A host that wrote into a document and wants to know whether that write
    /// actually changed anything asks here: an update that projects no
    /// mutations leaves nothing dirty. Answering it from the outside otherwise
    /// means re-deriving per-field diffs the commit already computed.
    pub fn has_pending_work(&self) -> bool {
        // The removal queues are drained by the same call and are refilled
        // independently of the dirty set when a frame does not settle, so
        // reporting only dirty nodes would answer "clean" while work waits.
        !self.invalidation.dirty_entities.is_empty()
            || !self.invalidation.pending_accessibility_removals.is_empty()
            || !self.invalidation.pending_render_removals.is_empty()
    }

    /// Monotonic revision of work scheduled since world creation. Reading it
    /// is O(1) and has no effect on the frame's pending queues.
    pub fn pending_work_revision(&self) -> u64 {
        self.invalidation.pending_work_revision
    }

    /// Algorithm-level counters from the last non-empty drain, or the current
    /// frame accumulator while a product flush is running. An idle
    /// [`Self::take_system_work`] does not replace this snapshot.
    pub fn last_work_counters(&self) -> WorkCounters {
        let mut counters = self.invalidation.counters.last_counters;
        counters.record_hot_path_allocation(
            self.invalidation.pending_hot_allocations.get(),
            self.invalidation.pending_hot_allocated_bytes.get(),
        );
        add_pending_counts(
            &mut counters,
            self.invalidation
                .counters
                .pending_layout_invalidations_counted,
        );
        add_pending_counts(
            &mut counters,
            self.invalidation.counters.pending_drain_counts,
        );
        counters.scroll_content_extent_recomputes += self.pending_scroll_extent_recomputes();
        counters.i18n.accumulate(self.i18n_gauges());
        counters
    }

    pub fn record_presentation_gpu_work(&mut self, work: Option<nana_ui_core::GpuWorkObservation>) {
        let mut observed = WorkCounters::default();
        if let Some(work) = work {
            observed.record_gpu_work(work);
        }
        self.invalidation.counters.last_counters.batch_rebuilds = observed.batch_rebuilds;
        self.invalidation.counters.last_counters.draw_batches = observed.draw_batches;
        self.invalidation.counters.last_counters.draw_calls = observed.draw_calls;
        self.invalidation.counters.last_counters.gpu_upload_bytes = observed.gpu_upload_bytes;
        self.invalidation
            .counters
            .last_counters
            .gpu_buffer_reallocations = observed.gpu_buffer_reallocations;
    }

    pub fn record_output_work(&mut self, work: nana_ui_core::OutputWorkObservation) {
        let mut observed = WorkCounters::default();
        observed.record_output_work(work);
        macro_rules! replace { ($($field:ident),* $(,)?) => { $(self.invalidation.counters.last_counters.$field = observed.$field;)* }; }
        replace!(
            output_extra_passes,
            output_gpu_copies,
            output_target_recreates,
            output_content_revisions,
            output_idle_reuse_frames,
            output_resolve_count,
            output_gpu_copy_bytes,
            output_gpu_convert_passes,
            output_plan_rebuilds,
            output_ui_renders,
            output_submissions,
            output_cpu_readbacks,
            output_deferred
        );
    }

    /// Start a multi-pass frame accumulator. Idle drains still leave the
    /// previous snapshot in place until a non-empty pass runs.
    pub fn begin_frame(&mut self) {
        self.begin_frame_counters();
    }

    pub fn begin_frame_counters(&mut self) {
        self.begin_responsive_frame();
        self.commit_pending_hot_allocs();
        self.commit_pending_layout_invalidation_counts();
        self.commit_pending_theme_work();
        self.invalidation.counters.frame_counters = WorkCounters::default();
        self.text.text_frame_work = nana_text::TextWorkCounters::default();
        self.invalidation.theme_state.theme_frame_work = ThemeWorkCounters::default();
        self.invalidation.frame_extracted_nodes = 0;
        self.invalidation.frame_extracted_spans = 0;
        self.invalidation.accumulating_frame = true;
    }

    pub fn end_frame(&mut self) {
        self.end_frame_counters();
    }

    pub fn end_frame_counters(&mut self) {
        self.invalidation.accumulating_frame = false;
    }

    /// Record extract output onto the last drained work counters. Draw batches
    /// and GPU upload bytes are omitted; extraction does not measure them.
    pub fn record_extract(&mut self, extracted: &[ExtractedNode]) {
        let spans = extracted.iter().map(|node| node.text_spans.len()).sum();
        self.record_extracted(extracted.len(), spans);
    }

    /// [`Self::record_extract`] for what
    /// [`Self::extract_nodes_reusing`] gave: a move counts as an extracted
    /// node, and its spans are the ones the renderer already holds.
    pub fn record_extract_reusing(&mut self, extracted: &[ExtractedNode], moved: &[ExtractedMove]) {
        let spans = extracted.iter().map(|node| node.text_spans.len()).sum();
        self.record_extracted(extracted.len() + moved.len(), spans);
    }

    pub(super) fn record_extracted(&mut self, nodes: usize, spans: usize) {
        if nodes > 0 {
            nana_diagnostics::metric!(
                nana_diagnostics::framework::runtime::SCENE_NODES_EXTRACTED,
                nodes
            );
        }
        if self.invalidation.accumulating_frame {
            self.invalidation.frame_extracted_nodes = self
                .invalidation
                .frame_extracted_nodes
                .saturating_add(nodes);
            self.invalidation.frame_extracted_spans = self
                .invalidation
                .frame_extracted_spans
                .saturating_add(spans);
            self.invalidation
                .counters
                .last_counters
                .render_nodes_extracted = self.invalidation.frame_extracted_nodes;
            self.invalidation
                .counters
                .last_counters
                .extracted_text_spans = self.invalidation.frame_extracted_spans;
        } else {
            self.invalidation
                .counters
                .last_counters
                .render_nodes_extracted = nodes;
            self.invalidation
                .counters
                .last_counters
                .extracted_text_spans = spans;
        }
    }

    /// Observe a CPU hot-path heap event from a `&self` path (layout inputs,
    /// document order). Folded into [`Self::last_work_counters`].
    pub fn record_hot_path_allocation(&self, count: usize, bytes: usize) {
        if count == 0 && bytes == 0 {
            return;
        }
        self.invalidation.pending_hot_allocations.set(
            self.invalidation
                .pending_hot_allocations
                .get()
                .saturating_add(count),
        );
        self.invalidation.pending_hot_allocated_bytes.set(
            self.invalidation
                .pending_hot_allocated_bytes
                .get()
                .saturating_add(bytes),
        );
    }

    pub(super) fn commit_pending_hot_allocs(&mut self) {
        let count = self.invalidation.pending_hot_allocations.replace(0);
        let bytes = self.invalidation.pending_hot_allocated_bytes.replace(0);
        self.invalidation
            .counters
            .last_counters
            .record_hot_path_allocation(count, bytes);
        if self.invalidation.accumulating_frame {
            self.invalidation
                .counters
                .frame_counters
                .record_hot_path_allocation(count, bytes);
        }
    }

    pub(super) fn commit_pending_layout_invalidation_counts(&mut self) {
        let counted = std::mem::take(
            &mut self
                .invalidation
                .counters
                .pending_layout_invalidations_counted,
        );
        self.bump_last_counters(|counters| add_pending_counts(counters, counted));
    }

    /// Text work (Issue #95) of the last shaping pass, or of every pass of
    /// the last frame [`Self::begin_frame_counters`] accumulated that ran one: nodes
    /// considered, skipped on revision alone, shaped, and what the passes
    /// cloned, hashed and looked up to get there.
    pub fn last_text_work_counters(&self) -> nana_text::TextWorkCounters {
        self.text.text_work
    }

    /// Theme/style work (Issue #101 §4) of the last style pass or theme
    /// install, or of every pass of the last frame
    /// [`Self::begin_frame_counters`] accumulated that ran one: nodes
    /// considered, resolved and skipped, token reads, and what the pass cost
    /// Layout, Text and Paint.
    ///
    /// An idle frame leaves the previous snapshot in place, like
    /// [`Self::last_work_counters`].
    /// Drain whether style resolution touched a hit-test-relevant property (#106).
    pub fn take_style_hit_changed(&mut self) -> bool {
        std::mem::take(&mut self.invalidation.style_hit_changed)
    }

    /// Current per-category theme revisions (#106).
    pub fn theme_generations(&self) -> nana_ui_core::ThemeCategoryGenerations {
        self.invalidation.theme_state.theme_generations
    }

    /// Current computed theme dependency classes for `id` (#106).
    pub fn node_theme_dependency(&self, id: StableNodeId) -> nana_ui_core::ThemeDependencyMask {
        self.nodes.theme_dependency(id)
    }

    pub fn last_theme_work_counters(&self) -> ThemeWorkCounters {
        let mut counters = self.invalidation.theme_state.theme_work;
        counters.accumulate(self.pending_theme_work());
        counters
    }

    /// The theme/style work observed since the last fold, as counters.
    pub(super) fn pending_theme_work(&self) -> ThemeWorkCounters {
        let mut pending = self.invalidation.theme_state.pending_scope_theme_work;
        pending.record_theme_reads(self.invalidation.pending_theme_reads.get());
        pending.record_layout_copy(
            self.invalidation.pending_layout_copies.get(),
            self.invalidation
                .pending_layout_copies
                .get()
                .saturating_mul(size_of::<nana_ui_core::LayoutStyle>()),
        );
        pending
    }

    /// Take that work, leaving nothing behind for the next window.
    pub(super) fn take_pending_theme_work(&mut self) -> ThemeWorkCounters {
        let mut pending =
            std::mem::take(&mut self.invalidation.theme_state.pending_scope_theme_work);
        let reads = self.invalidation.pending_theme_reads.replace(0);
        let copies = self.invalidation.pending_layout_copies.replace(0);
        pending.record_theme_reads(reads);
        pending.record_layout_copy(
            copies,
            copies.saturating_mul(size_of::<nana_ui_core::LayoutStyle>()),
        );
        pending
    }

    pub(crate) fn take_scope_reprojects(
        &mut self,
    ) -> Vec<(StableNodeId, nana_ui_core::ThemeDependencyMask)> {
        std::mem::take(&mut self.invalidation.theme_state.pending_scope_reprojects)
    }

    /// Observe one read of the token authority from a `&self` palette path.
    pub(super) fn record_theme_read(&self) {
        self.invalidation.pending_theme_reads.set(
            self.invalidation
                .pending_theme_reads
                .get()
                .saturating_add(1),
        );
    }

    /// Observe the `LayoutStyle` a style write had to copy to hold the
    /// resolved value beside the authored intent.
    pub(super) fn record_resolved_layout_copy(&self) {
        self.invalidation.pending_layout_copies.set(
            self.invalidation
                .pending_layout_copies
                .get()
                .saturating_add(1),
        );
    }

    /// Close the pending work onto the window it was observed in.
    pub(super) fn commit_pending_theme_work(&mut self) {
        let pending = self.take_pending_theme_work();
        if pending == ThemeWorkCounters::default() {
            return;
        }
        self.invalidation.theme_state.theme_work.accumulate(pending);
        if self.invalidation.accumulating_frame {
            self.invalidation
                .theme_state
                .theme_frame_work
                .accumulate(pending);
        }
    }

    pub(super) fn record_theme_work(&mut self, mut work: ThemeWorkCounters) {
        work.theme_scopes_active = work
            .theme_scopes_active
            .max(self.invalidation.theme_state.theme_scopes.len());
        if work.style_nodes_resolved > 0 {
            nana_diagnostics::metric!(
                nana_diagnostics::framework::runtime::STYLE_NODES_RESOLVED,
                work.style_nodes_resolved
            );
        }
        if work.theme_dependency_skipped > 0 {
            nana_diagnostics::metric!(
                nana_diagnostics::framework::runtime::THEME_DEPENDENCY_SKIPPED,
                work.theme_dependency_skipped
            );
        }
        if work.resolved_style_unchanged > 0 {
            nana_diagnostics::metric!(
                nana_diagnostics::framework::runtime::RESOLVED_STYLE_UNCHANGED,
                work.resolved_style_unchanged
            );
        }
        if work.style_motion_policy_invalidations > 0 {
            nana_diagnostics::metric!(
                nana_diagnostics::framework::runtime::THEME_MOTION_POLICY_INVALIDATIONS,
                work.style_motion_policy_invalidations
            );
        }
        if work.scope_cache_hits > 0 {
            nana_diagnostics::metric!(
                nana_diagnostics::framework::runtime::THEME_SCOPE_CACHE_HITS,
                work.scope_cache_hits
            );
        }
        if work.scope_cache_misses > 0 {
            nana_diagnostics::metric!(
                nana_diagnostics::framework::runtime::THEME_SCOPE_CACHE_MISSES,
                work.scope_cache_misses
            );
        }
        work.accumulate(self.take_pending_theme_work());
        if self.invalidation.accumulating_frame {
            self.invalidation
                .theme_state
                .theme_frame_work
                .accumulate(work);
            self.invalidation.theme_state.theme_work =
                self.invalidation.theme_state.theme_frame_work;
        } else {
            self.invalidation.theme_state.theme_work = work;
        }
    }

    pub(super) fn record_text_work(&mut self, mut work: nana_text::TextWorkCounters) {
        work.accumulate(std::mem::take(&mut self.text.pending_edit_work));
        // The CJK line decision is Dynamic Layout's text side (Issue #211).
        if work.line_opportunities_considered > 0 || work.line_break_comparisons > 0 {
            self.bump_last_counters(|counters| {
                let dynamic = &mut counters.dynamic;
                dynamic.opportunities_considered += work.line_opportunities_considered;
                dynamic.break_comparisons += work.line_break_comparisons;
                dynamic.beam_states = dynamic.beam_states.max(work.line_beam_states);
                dynamic.budget_fallbacks += work.line_budget_fallbacks;
            });
        }
        if self.invalidation.accumulating_frame {
            // Published as the frame goes, so an idle frame (no text pass)
            // leaves the last frame that had one in place, as
            // `last_work_counters` does.
            self.text.text_frame_work.accumulate(work);
            self.text.text_work = self.text.text_frame_work;
        } else {
            self.text.text_work = work;
        }
    }

    pub(super) fn bump_last_counters(&mut self, update: impl Fn(&mut WorkCounters)) {
        update(&mut self.invalidation.counters.last_counters);
        if self.invalidation.accumulating_frame {
            update(&mut self.invalidation.counters.frame_counters);
        }
    }

    pub(crate) fn record_intrinsic_measure_counters(
        &mut self,
        counters: crate::IntrinsicCacheCounters,
    ) {
        self.bump_last_counters(|work| {
            work.record_intrinsic_measure(
                counters.intrinsic_measure_requests,
                counters.intrinsic_measure_cache_hits,
                counters.intrinsic_measure_cache_misses,
                counters.intrinsic_measure_full_subtrees,
                counters.generation_bumps,
                counters.baseline_queries,
                counters.cross_context_hits,
                counters.cross_context_misses,
            );
        });
    }

    /// Fold structural layout-frontier observations from the retained engine
    /// into the same frame counters as the coarse dirty drain.
    pub(crate) fn record_layout_execution(
        &mut self,
        stats: crate::layout_engine::LayoutExecutionStats,
    ) {
        self.bump_last_counters(|counters| {
            counters.record_layout_execution(
                stats.measure_nodes,
                stats.measure_cache_hits,
                stats.measure_cache_misses,
                stats.placement_nodes,
                stats.origin_only_updates,
            );
            counters.record_layout_stack_per_level(
                stats.measure_stack_per_level,
                stats.placement_stack_per_level,
            );
            counters.record_layout_placement_boundaries(stats.placement_boundaries);
            counters.record_layout_slicing(
                stats.placement_boundaries_deferred,
                stats.placement_slices,
                stats.placement_deferrals_cancelled,
            );
            counters.record_layout_plans(
                stats.placement_plans_reused,
                stats.measure_plans_reused,
                stats.suffixes_replayed,
                stats.children_measured,
                stats.containers_uncacheable,
                stats.plan_misses,
                stats.plan_rebuilds,
                stats.local_context_fallbacks,
                stats.retain_sweeps,
            );
            counters.inline_reflows += stats.inline_reflows;
            counters.inline_atomic_measure_requests += stats.inline_atomic_measure_requests;
            counters.dynamic.accumulate(stats.dynamic);
        });
    }

    pub(super) fn note_layout_result_publish(
        &mut self,
        reused: usize,
        changed: usize,
        delta_commits: usize,
        children_visited: usize,
    ) {
        self.bump_last_counters(|counters| {
            counters.record_layout_result_publish(reused, changed, delta_commits, children_visited);
        });
    }

    pub(crate) fn record_layout_frontier(&mut self, stats: crate::LayoutFrontierStats) {
        self.bump_last_counters(|counters| {
            counters.record_constraint_dependents(
                stats.constraint.seeds,
                stats.constraint.considered,
                stats.constraint.remeasured,
                stats.constraint.considered - stats.constraint.remeasured,
            );
            counters.record_layout_frontier(
                stats.seeds,
                stats.seed_merges,
                stats.nodes_measure,
                stats.nodes_placement,
                stats.contexts,
                stats.nodes_writing,
                stats.dependency_edges_visited,
                stats.propagations_stopped,
                stats.local_subtree_fallbacks,
                stats.full_document_fallbacks,
            );
            counters.record_layout_scratch(
                stats.scratch_entries,
                stats
                    .scratch_entries
                    .saturating_mul(crate::LayoutDependencyGraph::ENTRY_BYTES),
            );
        });
    }

    /// A pass a constraint change seeded solved `solves` formatting contexts
    /// from scratch.
    pub(crate) fn record_resize_context_solves(&mut self, solves: usize) {
        if solves > 0 {
            self.bump_last_counters(|counters| {
                counters.resize_context_solves =
                    counters.resize_context_solves.saturating_add(solves);
            });
        }
    }

    pub(super) fn record_id_list_alloc(&self, len: usize) {
        if len == 0 {
            return;
        }
        self.record_hot_path_allocation(1, len.saturating_mul(size_of::<StableNodeId>()));
    }

    pub(super) fn record_string_clone(&self, len: usize) {
        if len == 0 {
            return;
        }
        self.record_hot_path_allocation(1, len);
    }

    pub fn theme_appearance(&self) -> nana_ui_core::ThemeAppearance {
        self.invalidation.style_model.theme_appearance
    }

    pub fn theme_metrics(&self) -> nana_ui_core::ThemeMetrics {
        self.invalidation.style_model.metrics
    }

    pub fn style_model(&self) -> StyleModelRef {
        self.invalidation.style_model
    }

    /// The installed design system.
    ///
    /// Returned by reference: a [`CompiledTheme`](nana_ui_core::CompiledTheme)
    /// is around a kilobyte, and handing one out by value on a read path is
    /// the mistake Issue #101 §1.5 measured with `LayoutStyle`. Callers that
    /// only want a colour or a metric take [`Self::style_model`] instead.
    pub fn theme(&self) -> &nana_ui_core::CompiledTheme {
        &self.invalidation.theme
    }

    /// The design system as installed: [`Self::theme`] without the system
    /// high-contrast overlay.
    pub fn installed_theme(&self) -> &nana_ui_core::CompiledTheme {
        &self.invalidation.installed_theme
    }

    /// Shared installed theme for reactive consumers deriving geometry from it.
    pub fn installed_theme_arc(&self) -> Arc<nana_ui_core::CompiledTheme> {
        Arc::clone(&self.invalidation.installed_theme)
    }

    /// Whether the system high-contrast overlay is on.
    pub fn high_contrast(&self) -> bool {
        self.invalidation.high_contrast
    }

    /// Drain this world's dirty components into deterministic system work.
    ///
    /// This is the low-level world drain and intentionally has the same name
    /// as [`crate::AppContext::take_system_work`]. The `AppContext` method is
    /// the canonical application/frame entry point: it first polls local
    /// tasks and flushes the reactive host, then delegates here. Calling this
    /// method directly is reserved for world-owned tests, benchmarks and
    /// compatibility adapters that already performed those steps themselves.
    /// Calling it on an unchanged world returns an empty work set and performs
    /// no scheduling.
    pub fn take_system_work(&mut self) -> SystemWork {
        self.drain_system_work(None)
    }

    /// [`Self::take_system_work`] for one document's frame: style, text and
    /// the other world-wide work drain as usual, but only `document`'s layout
    /// seeds do. Another document's stay pending for its own frame, which a
    /// pass of this document could only drop.
    pub fn take_system_work_for(&mut self, document: DocumentId) -> SystemWork {
        self.drain_system_work(Some(document))
    }

    pub(super) fn drain_system_work(&mut self, document: Option<DocumentId>) -> SystemWork {
        let ours = |world: &Self, id: StableNodeId| {
            document.is_none_or(|document| world.document_of(id) == Some(document))
        };
        self.invalidation
            .counters
            .pending_drain_counts
            .scroll_content_extent_recomputes += self.take_scroll_extent_recomputes();
        let mut ids = std::mem::take(&mut self.invalidation.dirty_entities)
            .into_iter()
            .collect::<Vec<_>>();
        let origin_only_hit = std::mem::take(&mut self.invalidation.origin_only_hit);
        let origin_only_blocked = std::mem::take(&mut self.invalidation.origin_only_blocked);
        ids.sort_unstable();
        let dirty_len = ids.len();
        let mut work = SystemWork {
            generation: self.invalidation.generation,
            style: Vec::new(),
            state: Vec::new(),
            text: Vec::new(),
            layout_frontier_seeds: Vec::new(),
            transform: Vec::new(),
            transform_kept: Vec::new(),
            input_hit_test: Vec::new(),
            hit_origin_only: Vec::new(),
            focus_ime: Vec::new(),
            accessibility: Vec::new(),
            accessibility_moved: Vec::new(),
            accessibility_scrolled: Vec::new(),
            layout_moved: Vec::new(),
            layout_reshaped: Vec::new(),
            accessibility_removals: sorted_unique(std::mem::take(
                &mut self.invalidation.pending_accessibility_removals,
            )),
            render_extraction: Vec::new(),
            render_removals: sorted_unique(std::mem::take(
                &mut self.invalidation.pending_render_removals,
            )),
            entities_total: self.nodes.len(),
            entities_changed: 0,
            entities_spawned: std::mem::take(&mut self.tree.spawned_since_drain),
            entities_despawned: std::mem::take(&mut self.tree.despawned_since_drain),
            input_targets: self.live_input_target_count(),
            render_nodes_changed: 0,
            render_nodes_extracted: 0,
            extracted_text_spans: 0,
            allocations: 0,
            allocated_bytes: 0,
            text_shaped_runs: 0,
            text_wrap_layouts: 0,
            intrinsic_measure_requests: 0,
            intrinsic_measure_cache_hits: 0,
            intrinsic_measure_cache_misses: 0,
            intrinsic_measure_full_subtrees: 0,
            intrinsic_generation_bumps: 0,
            baseline_queries: 0,
            cross_context_measure_hits: 0,
            cross_context_measure_misses: 0,
            // A drain always follows the commits it drains, so 0 here is an
            // observed "validated nothing", not a missing measurement.
            validation_nodes_scanned: Some(std::mem::take(
                &mut self.invalidation.validation_nodes_scanned,
            )),
        };
        work.render_removals.sort_unstable();
        work.accessibility_removals.sort_unstable();
        for id in work
            .render_removals
            .iter()
            .chain(&work.accessibility_removals)
        {
            self.invalidation.accessibility_cache.get_mut().remove(id);
        }
        for id in ids {
            let bits = self.record_mut(id).dirty.take();
            let move_only_bits = bits
                == (DirtyMask::INPUT
                    | DirtyMask::RENDER
                    | DirtyMask::ACCESSIBILITY
                    | DirtyMask::MOVED
                    | DirtyMask::RESHAPED);
            if !(move_only_bits
                && origin_only_hit.contains(&id)
                && !origin_only_blocked.contains(&id))
            {
                self.invalidation.accessibility_cache.get_mut().remove(&id);
            }
            if !self.presence_live(id) {
                continue;
            }
            // Layout payloads are drained exclusively from the typed side
            // table. The private LAYOUT bit only causes this entity to be
            // visited by the drain.
            if bits & DirtyMask::LAYOUT != 0
                && ours(self, id)
                && let Some(invalidation) =
                    self.invalidation.pending_layout_invalidations.remove(&id)
            {
                work.layout_frontier_seeds
                    .push(crate::LayoutFrontierSeed::new(id, invalidation));
            }
            // An editor bears text with no value yet: its caret line and an
            // IME preedit are shaped from its presentation. Text that went
            // empty is still shaped once, to nothing: the metrics it held
            // sized its box, and a box laid out cold without text has none.
            let has_text = matches!(self.record(id).kind.as_ref(), NodeKind::Text)
                || self.record(id).has_text
                || self.nodes.text_metrics(id) != TextMetrics::default()
                || self.widget_visual_ref(id).is_some_and(|w| {
                    w.is(crate::VisualRole::OWNS_INTRINSIC_TEXT)
                        || w.is(crate::VisualRole::TEXT_INPUT)
                });
            let bits = if has_text {
                bits
            } else {
                // A block with no text of its own still holds a strut when
                // its lines hold atoms: its font changed, or it is new.
                if bits & DirtyMask::TEXT != 0
                    && (!self.record(id).hierarchy.children.is_empty()
                        || self.nodes.block_strut(id).is_some())
                {
                    self.text.strut_candidates.push(id);
                }
                bits & !DirtyMask::TEXT
            };
            if bits != 0 {
                work.entities_changed += 1;
            }
            push_work(&mut work, id, bits);
            if move_only_bits && origin_only_hit.contains(&id) && !origin_only_blocked.contains(&id)
            {
                work.hit_origin_only.push(id);
            }
        }
        let retained_origin_only: Vec<_> = origin_only_hit
            .into_iter()
            .filter(|id| !ours(self, *id) && self.nodes.contains(*id))
            .collect();
        self.invalidation
            .origin_only_hit
            .extend(retained_origin_only);
        let retained_origin_only_blocked: Vec<_> = origin_only_blocked
            .into_iter()
            .filter(|id| !ours(self, *id) && self.nodes.contains(*id))
            .collect();
        self.invalidation
            .origin_only_blocked
            .extend(retained_origin_only_blocked);
        // Retain any typed entry queued by a post-drain authority. Sorting
        // keeps the public work batch deterministic.
        let pending = self
            .invalidation
            .pending_layout_invalidations
            .drain()
            .collect::<Vec<_>>();
        let (pending, theirs): (Vec<_>, Vec<_>) =
            pending.into_iter().partition(|(id, _)| ours(self, *id));
        // Another document's stay for its own drain; a node that has left
        // the world belongs to none and has nothing to lay out.
        let theirs = theirs
            .into_iter()
            .filter(|(id, _)| self.nodes.contains(*id))
            .collect::<Vec<_>>();
        self.invalidation
            .pending_layout_invalidations
            .extend(theirs);
        let mut remaining = pending
            .into_iter()
            .filter(|(id, _)| self.presence_live(*id))
            .map(|(id, invalidation)| crate::LayoutFrontierSeed::new(id, invalidation))
            .collect::<Vec<_>>();
        remaining.compact_sort_by_key(|seed| seed.node);
        work.layout_frontier_seeds.extend(remaining);
        work.render_nodes_changed = work.render_extraction.len();
        work.render_nodes_extracted = work.render_extraction.len();
        if work.render_nodes_changed > 0 {
            nana_diagnostics::metric!(
                nana_diagnostics::framework::runtime::SCENE_NODES_CHANGED,
                work.render_nodes_changed
            );
        }
        let mut drain_allocs = 0usize;
        let mut drain_bytes = 0usize;
        let mut bump_list = |len: usize| {
            if len > 0 {
                drain_allocs = drain_allocs.saturating_add(1);
                drain_bytes =
                    drain_bytes.saturating_add(len.saturating_mul(size_of::<StableNodeId>()));
            }
        };
        bump_list(dirty_len);
        bump_list(work.style.len());
        bump_list(work.state.len());
        bump_list(work.text.len());
        bump_list(work.layout_frontier_seeds.len());
        bump_list(work.transform.len());
        bump_list(work.transform_kept.len());
        bump_list(work.input_hit_test.len());
        bump_list(work.focus_ime.len());
        bump_list(work.accessibility.len());
        bump_list(work.accessibility_removals.len());
        bump_list(work.render_extraction.len());
        bump_list(work.render_removals.len());
        work.record_hot_path_allocation(drain_allocs, drain_bytes);
        if !work.is_empty() {
            self.invalidation.pending_hot_allocations.set(0);
            self.invalidation.pending_hot_allocated_bytes.set(0);
            let mut counters = work.counters();
            let counted = std::mem::take(
                &mut self
                    .invalidation
                    .counters
                    .pending_layout_invalidations_counted,
            );
            add_pending_counts(&mut counters, counted);
            add_pending_counts(
                &mut counters,
                std::mem::take(&mut self.invalidation.counters.pending_drain_counts),
            );
            counters.i18n.accumulate(self.i18n_gauges());
            // Extracted node/span fields are filled by [`Self::record_extract`]
            // on the product path, not by the planned render list.
            counters.render_nodes_extracted = 0;
            counters.extracted_text_spans = 0;
            if self.invalidation.accumulating_frame {
                self.invalidation
                    .counters
                    .frame_counters
                    .accumulate(counters);
                self.invalidation.counters.last_counters =
                    self.invalidation.counters.frame_counters;
                self.invalidation
                    .counters
                    .last_counters
                    .render_nodes_extracted = self.invalidation.frame_extracted_nodes;
                self.invalidation
                    .counters
                    .last_counters
                    .extracted_text_spans = self.invalidation.frame_extracted_spans;
            } else {
                self.invalidation.counters.last_counters = counters;
            }
        } else {
            self.commit_pending_hot_allocs();
            self.commit_pending_layout_invalidation_counts();
            let pending = std::mem::take(&mut self.invalidation.counters.pending_drain_counts);
            self.bump_last_counters(|counters| add_pending_counts(counters, pending));
        }
        work
    }

    /// Count UI frames this world would emit over `ticks` host attempts with no
    /// external vsync. A frame is a non-empty dirty drain ([`Self::take_system_work`]).
    /// Empty drains do not count. Elapsed time and `idle_schedule_ms` are not frames.
    pub fn scheduled_ui_frames(&mut self, ticks: usize) -> usize {
        let mut frames = 0;
        for _ in 0..ticks {
            if self.take_system_work().is_empty() {
                continue;
            }
            frames += 1;
        }
        frames
    }

    /// Restore drained work after a frame-system failure. Derived writes are
    /// idempotent, so retrying the complete transaction is safer than losing
    /// accessibility or render invalidations from an earlier pass.
    pub fn restore_system_work(&mut self, work: SystemWork) {
        self.restore_layout_frontier_seeds(&work.layout_frontier_seeds);
        self.invalidation
            .origin_only_hit
            .extend(work.hit_origin_only.iter().copied());
        let origin_only: NodeSet = work.hit_origin_only.iter().copied().collect();
        for &id in work
            .style
            .iter()
            .chain(&work.state)
            .chain(&work.text)
            .chain(&work.transform)
            .chain(&work.transform_kept)
            .chain(&work.input_hit_test)
            .chain(&work.focus_ime)
            .chain(&work.accessibility)
            .chain(&work.render_extraction)
        {
            if !origin_only.contains(&id) {
                self.invalidation.origin_only_blocked.insert(id);
            }
        }
        for seed in &work.layout_frontier_seeds {
            if !origin_only.contains(&seed.node) {
                self.invalidation.origin_only_blocked.insert(seed.node);
            }
        }
        for (ids, bit) in [
            (work.style, DirtyMask::STYLE),
            (work.state, DirtyMask::STATE),
            (work.text, DirtyMask::TEXT),
            (work.transform, DirtyMask::TRANSFORM),
            (work.transform_kept, DirtyMask::TRANSFORM_KEPT),
            (
                work.input_hit_test,
                DirtyMask::INPUT | DirtyMask::INPUT_ELSEWHERE,
            ),
            (work.focus_ime, DirtyMask::FOCUS_IME),
            (work.accessibility, DirtyMask::ACCESSIBILITY),
            (work.render_extraction, DirtyMask::RENDER),
        ] {
            for id in ids {
                if !self.nodes.contains(id) {
                    continue;
                };
                let epoch = self.invalidation.render_epoch.get();
                let record = self
                    .nodes
                    .get_mut(id)
                    .expect("retained node must have dirty state");
                if bit == DirtyMask::RENDER {
                    // Why it was marked went with the drain.
                    record.render_full_epoch = epoch;
                }
                let changed = record.dirty.insert(bit);
                if changed {
                    self.invalidation.dirty_entities.insert(id);
                    self.invalidation.pending_work_revision =
                        self.invalidation.pending_work_revision.saturating_add(1);
                }
            }
        }
        self.invalidation
            .pending_accessibility_removals
            .extend(work.accessibility_removals);
        self.invalidation
            .pending_accessibility_removals
            .sort_unstable();
        self.invalidation.pending_accessibility_removals.dedup();
        self.invalidation
            .pending_render_removals
            .extend(work.render_removals);
        self.invalidation.pending_render_removals.sort_unstable();
        self.invalidation.pending_render_removals.dedup();
        self.tree.spawned_since_drain = self
            .tree
            .spawned_since_drain
            .saturating_add(work.entities_spawned);
        self.tree.despawned_since_drain = self
            .tree
            .despawned_since_drain
            .saturating_add(work.entities_despawned);
    }
}
