//! What a change lets a layout pass keep, and how far it reaches.

use super::*;

impl UiWorld {
    /// Typed layout cause queued for `id` and not yet drained.
    ///
    /// The mutation authority already stored it: `reason` and
    /// `changed_inputs` say why the node was marked, `kind` and
    /// `affected_axes` which dependencies the frontier may follow from it. A
    /// write equal in effect stores nothing, so this is
    /// [`LayoutInvalidation::none`].
    pub fn pending_layout_invalidation(&self, id: StableNodeId) -> LayoutInvalidation {
        self.invalidation
            .pending_layout_invalidations
            .get(&id)
            .copied()
            .unwrap_or_else(LayoutInvalidation::none)
    }

    /// Record a typed layout cause at a mutation boundary. The ordinary dirty
    /// bit schedules the entity for the next drain; this pending queue carries
    /// the layout payload consumed by the frame scheduler.
    ///
    /// Recording is the cause plus the node and its ancestor chain up to a
    /// fixed border. It does not walk descendants: the frontier reaches the
    /// ones that depend on this cause when layout runs, and the pass
    /// republishes their results.
    pub(crate) fn record_layout_invalidation(
        &mut self,
        id: StableNodeId,
        invalidation: LayoutInvalidation,
    ) {
        if !self.nodes.contains(id) {
            return;
        }
        if invalidation.is_empty() {
            self.invalidation
                .counters
                .pending_layout_invalidations_counted
                .layout_invalidations_zero_delta += 1;
            return;
        }
        self.invalidation
            .counters
            .pending_layout_invalidations_counted
            .layout_invalidations_created += 1;
        self.invalidation.layout_seeds_created += 1;
        if invalidation.source == LayoutInvalidationSource::Text {
            self.invalidation
                .counters
                .pending_layout_invalidations_counted
                .text_reflow_seeds += 1;
        }
        self.queue_layout_invalidation(id, invalidation);
        // A fixed border box absorbs an inner metric. Drop that box so a
        // changed child placement can be republished, and leave every
        // ancestor result in place when the border box itself did not change.
        let metric_export = LayoutDependencyFootprint::EXPORTS_INTRINSIC_INLINE
            .union(LayoutDependencyFootprint::EXPORTS_INTRINSIC_BLOCK)
            .union(LayoutDependencyFootprint::EXPORTS_BASELINE)
            .union(LayoutDependencyFootprint::DEPENDS_ON_CHILD_METRICS);
        let changes_border = invalidation
            .kind
            .intersects(InvalidationKind::MEASURE.union(InvalidationKind::TOPOLOGY))
            || invalidation.affected_axes.intersects(metric_export);
        self.suppress_layout_result_chain(id, changes_border);
        let _ = self.mark_keeping_render_reason(
            id,
            crate::schedule::DirtyMask::LAYOUT,
            MarkOrigin::General,
            true,
        );
    }

    /// A virtual list's pass cost `rows`.
    pub(crate) fn note_virtual_rows(&mut self, rows: VirtualRowCounts) {
        let pending = &mut self.invalidation.counters.pending_drain_counts;
        pending.virtual_row_metric_updates += rows.metric_updates;
        pending.virtual_prefix_index_updates += rows.prefix_index_updates;
        pending.virtual_rows_remeasured += rows.rows_remeasured;
        pending.virtual_rows_repositioned += rows.rows_repositioned;
        pending.virtual_logical_rows_scanned += rows.logical_rows_scanned;
        pending.virtual_scroll_extent_updates += rows.scroll_extent_updates;
        pending.virtual_rows_materialized_from_layout += rows.rows_materialized;
    }

    /// The layout seeds queued since `before` were a component state
    /// change's.
    pub(crate) fn note_state_seeds(&mut self, before: u64) {
        let seeds = (self.invalidation.layout_seeds_created - before) as usize;
        self.invalidation
            .counters
            .pending_drain_counts
            .component_state_layout_seeds += seeds;
    }

    /// Queue `invalidation` for `id`, merged into a cause already pending:
    /// a narrower typed seed must not hide a later, wider one. Every cause
    /// enters through here; each caller then sets the layout dirty bit
    /// through [`Self::mark_scroll_compatible`], which moves the input epoch
    /// of the full-layout snapshot.
    pub(super) fn queue_layout_invalidation(
        &mut self,
        id: StableNodeId,
        invalidation: LayoutInvalidation,
    ) {
        self.invalidation
            .pending_layout_invalidations
            .entry(id)
            .and_modify(|previous| *previous = previous.merge(invalidation))
            .or_insert(invalidation);
    }

    /// Hands back seeds a pass of another document was given: they stay
    /// pending, merged into what is queued since, for their own document's
    /// next drain. A node that left the world has nothing left to lay out.
    pub(crate) fn requeue_layout_seeds(
        &mut self,
        seeds: impl IntoIterator<Item = crate::LayoutFrontierSeed>,
    ) {
        for seed in seeds {
            if self.nodes.contains(seed.node) {
                self.queue_layout_invalidation(seed.node, seed.invalidation);
            }
        }
    }

    /// Publish the structural layout cause for a retained parent whose child
    /// list changed. The removed child may leave the live document before the
    /// next drain, so the parent is the durable frontier seed.
    pub(crate) fn record_topology_invalidation(&mut self, id: StableNodeId) {
        self.record_layout_invalidation(
            id,
            LayoutInvalidation::new(
                LayoutInvalidationSource::Structure,
                InvalidationReason::TOPOLOGY,
                InvalidationKind::TOPOLOGY
                    .union(InvalidationKind::MEASURE)
                    .union(InvalidationKind::PLACEMENT),
                LayoutStyleChange::FLOW,
                LayoutDependencyFootprint::ALL,
            ),
        );
    }

    /// Publish that `parent`'s child list changed: it re-measures, rebuilds
    /// its placement and exports its metrics. A child that arrives carries a
    /// topology cause of its own and is laid out in full; the children that
    /// stay keep their content, so this is not a forced subtree. Like an
    /// ancestor on a text's export path, `parent` couples none of its own
    /// siblings: when its box did change, its container's placement moves
    /// the ones after it. Its published result goes, and so do its
    /// ancestors' up to the first fixed border box, which may be `parent`
    /// itself: its children changed, not its border box.
    pub(crate) fn record_child_list_invalidation(&mut self, parent: StableNodeId) {
        self.record_layout_invalidation(
            parent,
            LayoutInvalidation::new(
                LayoutInvalidationSource::Structure,
                InvalidationReason::TOPOLOGY,
                InvalidationKind::TOPOLOGY
                    .union(InvalidationKind::MEASURE)
                    .union(InvalidationKind::PLACEMENT),
                LayoutStyleChange::FLOW,
                LayoutDependencyFootprint::intrinsic_container()
                    .union(LayoutDependencyFootprint::EXPORTS_BASELINE),
            ),
        );
        self.clear_layout_result_chain(parent, false);
    }

    /// Drain typed seeds for one document after the coarse system-work drain.
    /// Entries from other documents stay queued for their own layout pass.
    pub(crate) fn take_layout_frontier_seeds(
        &mut self,
        document: DocumentId,
    ) -> Vec<crate::LayoutFrontierSeed> {
        let mut ids = self
            .invalidation
            .pending_layout_invalidations
            .keys()
            .copied()
            .filter(|id| self.document_of(*id) == Some(document))
            .collect::<Vec<_>>();
        ids.sort_unstable();
        let mut seeds = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(invalidation) = self.invalidation.pending_layout_invalidations.remove(&id) {
                seeds.push(crate::LayoutFrontierSeed::new(id, invalidation));
            }
        }
        seeds
    }

    pub(crate) fn clear_layout_frontier_seeds(&mut self, document: DocumentId) {
        let ids = self
            .invalidation
            .pending_layout_invalidations
            .keys()
            .copied()
            .filter(|id| self.document_of(*id) == Some(document))
            .collect::<Vec<_>>();
        for id in ids {
            self.invalidation.pending_layout_invalidations.remove(&id);
        }
    }

    pub(crate) fn restore_layout_frontier_seeds(&mut self, seeds: &[crate::LayoutFrontierSeed]) {
        for seed in seeds {
            if !self.nodes.contains(seed.node) || seed.invalidation.is_empty() {
                continue;
            }
            self.queue_layout_invalidation(seed.node, seed.invalidation);
            self.invalidate_layout_result(seed.node);
            let _ = self.mark_keeping_render_reason(
                seed.node,
                DirtyMask::LAYOUT,
                MarkOrigin::General,
                true,
            );
        }
    }

    /// The parent constraint that runs along `parent`'s line, the axis its
    /// children share out: the inline one for a row, the block one for a
    /// column. A container lays its children on a line along its direction
    /// whatever its `display`, unless it is a grid or an inline formatting
    /// context. Horizontal writing only: elsewhere the physical axes the
    /// constraints name do not follow the direction this simply.
    pub(super) fn line_constraint(
        &self,
        parent: StableNodeId,
        record: &NodeRecord,
    ) -> Option<LayoutDependencyFootprint> {
        let style = record.resolved_layout.as_ref();
        if style
            .display
            .is_some_and(|display| display.is_grid_container() || display.is_inline_level())
            || self.layout_writing(parent).is_vertical()
        {
            return None;
        }
        Some(
            match style
                .direction
                .unwrap_or(nana_ui_core::FlexDirection::Column)
            {
                nana_ui_core::FlexDirection::Row => {
                    LayoutDependencyFootprint::CONSUMES_PARENT_INLINE_CONSTRAINT
                }
                nana_ui_core::FlexDirection::Column => {
                    LayoutDependencyFootprint::CONSUMES_PARENT_BLOCK_CONSTRAINT
                }
            },
        )
    }

    /// Downward footprint of one child under a parent-constraint seed.
    ///
    /// `edge` is what this child consumes, so the frontier measures it.
    /// `pass` is the subset of `changed` that still reaches its descendants.
    /// A definite content box that cannot pass the constraint returns an
    /// empty `pass`. An empty `edge` means the child is not part of this
    /// measure descent.
    pub(super) fn child_constraint_descent(
        child: &nana_ui_core::LayoutStyle,
        parent: &nana_ui_core::LayoutStyle,
        changed: LayoutDependencyFootprint,
        has_wrapping_text: bool,
        is_icon: bool,
        reads_block_extent: bool,
    ) -> (LayoutDependencyFootprint, LayoutDependencyFootprint) {
        let inline_flag = LayoutDependencyFootprint::CONSUMES_PARENT_INLINE_CONSTRAINT;
        let block_flag = LayoutDependencyFootprint::CONSUMES_PARENT_BLOCK_CONSTRAINT;
        let writing_flag = LayoutDependencyFootprint::DEPENDS_ON_WRITING_CONTEXT;
        let inline_changed = changed.intersects(inline_flag);
        let block_changed = changed.intersects(block_flag);
        let writing_changed = changed.intersects(writing_flag);
        if !inline_changed && !block_changed && !writing_changed {
            return (
                LayoutDependencyFootprint::NONE,
                LayoutDependencyFootprint::NONE,
            );
        }

        let tracks = crate::layout_engine::spec_tracks_containing_block;
        let width_auto = matches!(child.width, None | Some(LengthSpec::Auto));
        let inline_stretch = !is_icon && width_auto && child.stretch_fit_inline();
        let padding_tracks = tracks(child.padding)
            || tracks(child.padding_top)
            || tracks(child.padding_right)
            || tracks(child.padding_bottom)
            || tracks(child.padding_left);
        let inline_definite = child.width.is_some()
            && !crate::layout_engine::depends_on_used_basis(child.width)
            && !tracks(child.min_width)
            && !tracks(child.max_width)
            && !inline_stretch;
        let block_definite = child.height.is_some()
            && !crate::layout_engine::depends_on_used_basis(child.height)
            && !tracks(child.min_height)
            && !tracks(child.max_height);
        let content_inline_definite = inline_definite && !padding_tracks;
        let content_block_definite = block_definite && !padding_tracks;

        let parent_flex = parent
            .display
            .is_some_and(nana_ui_core::DisplaySpec::is_flex_container);
        let parent_grid = parent
            .display
            .is_some_and(nana_ui_core::DisplaySpec::is_grid_container);
        let row = parent.direction == Some(nana_ui_core::FlexDirection::Row);
        let mut inline_consumes = inline_changed
            && (tracks(child.width)
                || tracks(child.min_width)
                || tracks(child.max_width)
                || inline_stretch
                || padding_tracks);
        let mut block_consumes = block_changed
            && (tracks(child.height)
                || tracks(child.min_height)
                || tracks(child.max_height)
                || padding_tracks);
        if parent_flex && tracks(child.flex_basis) {
            if row && inline_changed {
                inline_consumes = true;
            } else if !row && block_changed {
                block_consumes = true;
            }
        }

        // Whether the child may read the changed constraint on each axis
        // without a style that says so: per axis, so a width-only change
        // never measures a child for its height.
        let (mut uncertain_inline, mut uncertain_block) = if parent_grid {
            (
                inline_changed && !inline_definite,
                block_changed && !block_definite,
            )
        } else if parent_flex {
            if row {
                (false, block_changed && !block_definite)
            } else {
                (inline_changed && !inline_definite, false)
            }
        } else {
            (false, false)
        };
        if has_wrapping_text && inline_changed && !inline_definite {
            uncertain_inline = true;
        }
        // Something under a child whose height follows its content reads the
        // block extent the child is offered: a percentage or fill height, a
        // column that wraps, a grid (`world/block_reads.rs`). Layout resolves
        // it against that extent, so the child passes it down.
        if reads_block_extent && block_changed && !block_definite {
            uncertain_block = true;
        }
        let aspect = child
            .aspect_ratio
            .is_some_and(|ratio| ratio.is_finite() && ratio > 0.0);
        // An aspect ratio carries a size from one axis to the other.
        if aspect && ((inline_changed && !inline_definite) || (block_changed && !block_definite)) {
            uncertain_inline = true;
            uncertain_block = true;
        }
        if writing_changed && child.has_logical_box_edges() {
            uncertain_inline = true;
            uncertain_block = true;
        }
        let uncertain_inline = uncertain_inline && inline_changed;
        let uncertain_block = uncertain_block && block_changed;

        let mut edge = LayoutDependencyFootprint::NONE;
        let mut pass = LayoutDependencyFootprint::NONE;
        if inline_consumes || uncertain_inline {
            edge = edge.union(inline_flag);
        }
        if block_consumes || uncertain_block {
            edge = edge.union(block_flag);
        }
        if writing_changed {
            edge = edge.union(writing_flag);
            pass = pass.union(writing_flag);
        }
        if (inline_consumes || uncertain_inline) && !content_inline_definite {
            pass = pass.union(inline_flag);
        }
        if (block_consumes || uncertain_block) && !content_block_definite {
            pass = pass.union(block_flag);
        }
        (edge, pass)
    }

    /// Build only the dependency closure needed by typed seeds. Parent links
    /// are walked upward for exported metrics; descendants and formatting
    /// contexts are expanded only when the seed footprint consumes those
    /// dependencies. This keeps frontier scratch independent of unrelated
    /// document branches.
    pub(crate) fn layout_dependency_graph_for_seeds(
        &self,
        document: DocumentId,
        seeds: &[crate::LayoutFrontierSeed],
    ) -> crate::LayoutDependencyGraph {
        use std::collections::VecDeque;

        let mut graph = crate::LayoutDependencyGraph::default();
        let upward = LayoutDependencyFootprint::DEPENDS_ON_CHILD_METRICS
            .union(LayoutDependencyFootprint::EXPORTS_INTRINSIC_INLINE)
            .union(LayoutDependencyFootprint::EXPORTS_INTRINSIC_BLOCK)
            .union(LayoutDependencyFootprint::EXPORTS_BASELINE);
        let downward = LayoutDependencyFootprint::parent_constraints()
            .union(LayoutDependencyFootprint::DEPENDS_ON_CONTAINING_BLOCK)
            .union(LayoutDependencyFootprint::DEPENDS_ON_WRITING_CONTEXT);
        let lateral = LayoutDependencyFootprint::DEPENDS_ON_SIBLING_PREFIX
            .union(LayoutDependencyFootprint::CONTEXT_LOCAL_COUPLING);
        let mut up_seen = NodeSet::default();
        let mut constraint_seen = NodeSet::default();
        let mut context_seen = NodeSet::default();
        let mut context_parents: NodeMap<LayoutDependencyFootprint> = NodeMap::default();
        let mut layout_styles: NodeMap<Arc<nana_ui_core::LayoutStyle>> = NodeMap::default();
        let mut pending = VecDeque::new();

        for seed in seeds {
            if self.document_of(seed.node) != Some(document) {
                continue;
            }
            let axes = seed.invalidation.affected_axes;
            // An unknown cause or a subtree that just arrived: lay out all
            // of it. A parent whose child list changed is not one; it carries
            // a narrower footprint of its own.
            let force_all = axes == LayoutDependencyFootprint::ALL;
            if !force_all && axes.intersects(LayoutDependencyFootprint::parent_constraints()) {
                graph.note_constraint_seed();
            }
            pending.push_back((
                seed.node,
                axes,
                force_all || axes.intersects(downward),
                force_all || axes.intersects(lateral),
                force_all,
            ));
        }

        while let Some((node, axes, expand_down, expand_context, force_all)) = pending.pop_front() {
            if self.document_of(node) != Some(document) {
                continue;
            }
            if self.layout_isolated(node) {
                graph.isolate(node);
            }
            // Every typed seed needs its exported metric path. An isolated
            // node owns its subtree metrics, so its parent edge is a boundary.
            if up_seen.insert(node)
                && !self.layout_isolated(node)
                && let Some(parent) = self.parent_id(node)
                && self.document_of(parent) == Some(document)
            {
                let Some(parent_record) = self.nodes.get(parent) else {
                    continue;
                };
                let parent_display = parent_record.resolved_layout.display;
                // A box whose lines an atom's baseline reads is not fixed
                // to the line it sits on, whatever its size: what it holds
                // moves that baseline.
                let has_definite_size = self.fixed_border(parent, parent_record)
                    && !self.atom_baseline_reads_content_cached(parent, &mut layout_styles);
                // A fixed inline-block is an atomic box. Inner metrics
                // stop at its border; the outer inline formatting
                // context does not reflow.
                let atomic_border = has_definite_size
                    && matches!(
                        parent_display,
                        Some(
                            nana_ui_core::DisplaySpec::InlineFlex
                                | nana_ui_core::DisplaySpec::InlineGrid
                        )
                    );
                let is_formatting_context = !atomic_border
                    && parent_display.is_some_and(|display| {
                        display.is_flex_container()
                            || display.is_grid_container()
                            || display.is_inline_level()
                    });
                // Fixed ordinary boxes stop intrinsic export and keep a
                // lateral edge. Formatting contexts still consume metrics.
                // A forced subtree reaches its ancestors as any metric change
                // does: they re-measure along the path, and only the subtree
                // itself is laid out in full.
                let upward_for_parent = if has_definite_size && !is_formatting_context {
                    lateral
                } else if is_formatting_context {
                    upward.union(lateral)
                } else {
                    upward
                };
                // A free item sizes nothing of its parent: whatever moved
                // inside it, the parent only places it again.
                let free_item = self.is_free_item(node);
                if !upward_for_parent.is_empty() {
                    let follows_metrics =
                        force_all || (!free_item && axes.intersects(upward_for_parent));
                    let edge_structural = !follows_metrics;
                    let edge_upward = if edge_structural {
                        LayoutDependencyFootprint::NONE
                    } else {
                        upward_for_parent
                    };
                    let edge_downward = if edge_structural {
                        LayoutDependencyFootprint::NONE
                    } else {
                        downward
                    };
                    let parent_is_document =
                        matches!(parent_record.kind.as_ref(), NodeKind::Document);
                    let exports_size = force_all || axes.intersects(upward);
                    // Unchanged fixed border: do not replay the parent.
                    let inner_fixed = edge_structural
                        && !exports_size
                        && self.is_fixed_metric_boundary_cached(node, &mut layout_styles);
                    if !inner_fixed
                        && (!edge_structural || (!parent_is_document && !has_definite_size))
                    {
                        graph.add_parent_dependency_split(parent, node, edge_upward, edge_downward);
                    }
                    if !inner_fixed && !edge_structural && !parent_is_document {
                        pending.push_back((
                            parent,
                            upward_for_parent,
                            axes.intersects(lateral) && parent_record.hierarchy.children.len() <= 1,
                            false,
                            false,
                        ));
                    }
                }
            }

            if expand_down {
                let constraint_axes = if force_all {
                    LayoutDependencyFootprint::ALL
                } else {
                    axes.intersection(
                        LayoutDependencyFootprint::parent_constraints()
                            .union(LayoutDependencyFootprint::DEPENDS_ON_WRITING_CONTEXT),
                    )
                };
                // Reached only to be placed again, a node moves as a whole:
                // placing it at a new origin places its subtree, and at the old
                // one its subtree keeps its boxes. Neither needs a descendant in
                // the frontier, where it would only keep the pass from pruning
                // a subtree that did not move -- a splitter drag would place
                // every box of every pane after it.
                if !constraint_axes.is_empty() && constraint_seen.insert(node) {
                    let children = self
                        .nodes
                        .get(node)
                        .map(|record| record.hierarchy.children.clone())
                        .unwrap_or_default();
                    let parent_style = self
                        .nodes
                        .get(node)
                        .map(|record| Arc::clone(&record.resolved_layout));
                    for child in children.iter().copied() {
                        if self.document_of(child) != Some(document) {
                            continue;
                        }
                        if force_all {
                            graph.add_parent_dependency_split(
                                node,
                                child,
                                LayoutDependencyFootprint::ALL,
                                LayoutDependencyFootprint::ALL,
                            );
                            pending.push_back((
                                child,
                                LayoutDependencyFootprint::ALL,
                                true,
                                expand_context,
                                true,
                            ));
                            continue;
                        }
                        let Some(parent_style) = parent_style.as_deref() else {
                            continue;
                        };
                        let is_icon = self
                            .widget_visual_ref(child)
                            .is_some_and(|w| w.is(crate::VisualRole::COMPACT_ICON));
                        let Some(child_record) = self.nodes.get(child) else {
                            continue;
                        };
                        let has_wrapping_text = child_record.resolved_layout.text_wraps()
                            && (matches!(child_record.kind.as_ref(), NodeKind::Text)
                                || child_record.has_text);
                        let (edge, pass) = Self::child_constraint_descent(
                            child_record.resolved_layout.as_ref(),
                            parent_style,
                            constraint_axes,
                            has_wrapping_text,
                            is_icon,
                            child_record.block_reads.reads(),
                        );
                        graph.note_constraint_dependent(!edge.is_empty());
                        if edge.is_empty() {
                            continue;
                        }
                        graph.add_parent_dependency_split(
                            node,
                            child,
                            LayoutDependencyFootprint::NONE,
                            edge,
                        );
                        if !pass.is_empty() {
                            pending.push_back((child, pass, true, false, false));
                        }
                    }
                }
            }

            if expand_context && context_seen.insert(node) {
                // Absolute and fixed boxes do not participate in sibling flow.
                // A content change stays on the positioned child; the containing
                // block reaches it through the parent edge, not through siblings.
                if !force_all && self.positioned_out_of_flow(node) {
                    continue;
                }
                let Some(parent) = self.parent_id(node) else {
                    continue;
                };
                let Some(parent_record) = self.nodes.get(parent) else {
                    continue;
                };
                // A node whose size moved along its parent's line moves what
                // the line leaves its flexible siblings: a splitter's first
                // pane widens and the fill pane beside it narrows. Each such
                // sibling descends that axis as a constraint seed would, so
                // only its children that read the axis measure.
                if !force_all
                    && let Some(line) = self.line_constraint(parent, parent_record)
                    && axes.intersects(line)
                {
                    for &sibling in parent_record.hierarchy.children.iter() {
                        if sibling != node
                            && self.document_of(sibling) == Some(document)
                            && !self.positioned_out_of_flow(sibling)
                            && self.nodes.get(sibling).is_some_and(|record| {
                                flexes_along(record.resolved_layout.as_ref(), line)
                            })
                        {
                            graph.note_constraint_seed();
                            graph.add_context_dependency_forward(node, sibling, line);
                            pending.push_back((sibling, line, true, false, false));
                        }
                    }
                }
                let explicit_context =
                    parent_record
                        .resolved_layout
                        .display
                        .is_some_and(|display| {
                            display.is_flex_container()
                                || display.is_grid_container()
                                || display.is_inline_level()
                        });
                if !explicit_context {
                    // A forced subtree exports its metrics: its parent lays
                    // out again and moves the siblings after it. Only an
                    // isolated one, which exports none, links them.
                    if force_all && !self.layout_isolated(node) {
                        continue;
                    }
                    // Block flow: only later siblings move, each because the
                    // one before it did. Link this node to its next in-flow
                    // sibling and expand that one the same way, so the chain
                    // covers the suffix that moves and nothing before it. A
                    // tail node links nothing, and finding the next sibling
                    // reads the retained index instead of scanning the list.
                    let Some(index) = self.child_index(parent, node) else {
                        continue;
                    };
                    let next = parent_record.hierarchy.children[index + 1..]
                        .iter()
                        .copied()
                        .find(|sibling| !self.positioned_out_of_flow(*sibling));
                    if let Some(next) = next
                        && self.document_of(next) == Some(document)
                    {
                        graph.add_context_dependency_forward(node, next, lateral);
                        pending.push_back((next, lateral, true, true, false));
                    }
                    continue;
                }
                let siblings = parent_record.hierarchy.children.as_ref();
                let filtered;
                let flow_siblings: &[StableNodeId] =
                    if siblings.iter().any(|id| self.positioned_out_of_flow(*id)) {
                        filtered = siblings
                            .iter()
                            .copied()
                            .filter(|id| !self.positioned_out_of_flow(*id))
                            .collect::<Vec<_>>();
                        filtered.as_slice()
                    } else {
                        siblings
                    };
                // A flex, grid or inline context couples its items both ways:
                // its domain is built once, as a chain, since a change reaches
                // the other items through the ones between, and linking every
                // pair is quadratic in a wide container for nothing.
                // A later node of the same domain with footprints the chain
                // lacks widens it; that happens at most once per footprint bit.
                let linked = context_parents.get(&parent).copied();
                if linked.is_some_and(|linked| linked.contains(lateral)) {
                    continue;
                }
                let lateral = linked.map_or(lateral, |linked| linked.union(lateral));
                context_parents.insert(parent, lateral);
                for pair in flow_siblings.windows(2) {
                    graph.add_context_dependency(pair[0], pair[1], lateral);
                }
                // Include the formatting-context siblings as seeds in the
                // local graph; their own parent links let a lateral change
                // reach the shared container without scanning descendants.
                for &sibling in flow_siblings {
                    if sibling != node && self.document_of(sibling) == Some(document) {
                        pending.push_back((sibling, lateral, true, false, false));
                    }
                }
            }
        }
        graph
    }

    /// Out of its siblings' flow: positioned, or a free item its explicit
    /// rect places.
    pub(super) fn positioned_out_of_flow(&self, id: StableNodeId) -> bool {
        self.nodes
            .get(id)
            .is_some_and(|record| record.resolved_layout.position.is_out_of_flow())
            || self.is_free_item(id)
    }

    pub(crate) fn layout_isolated(&self, id: StableNodeId) -> bool {
        self.node_style(id).is_some_and(|node| {
            let style=&node.layout;
            style.layout_isolation
                && matches!(style.width, Some(nana_ui_core::LengthSpec::Px(value)) if value.is_finite() && value>=0.0)
                && matches!(style.height, Some(nana_ui_core::LengthSpec::Px(value)) if value.is_finite() && value>=0.0)
                && style.position==nana_ui_core::PositionSpec::Static
                && !style.display.is_some_and(nana_ui_core::DisplaySpec::is_grid_container)
                && style.min_width.is_none() && style.max_width.is_none()
                && style.min_height.is_none() && style.max_height.is_none()
        })
    }

    pub(super) fn mark_ancestors(&mut self, start: StableNodeId, bits: u16) {
        // Layout propagation is represented by typed frontier seeds. Ancestor
        // dirty masks still carry render/input/accessibility work, but they do
        // not synthesize a second coarse layout channel.
        let mut bits = bits & !DirtyMask::LAYOUT;
        let mut current = Some(start);
        while let Some(id) = current {
            current = self
                .identity_and_parent(id)
                .expect("hierarchy node must exist")
                .1;
            if bits & DirtyMask::INPUT != 0 {
                self.hit_index.non_scroll_hit_dirty.insert(id);
            }
            if !self.mark_keeping_render_reason(id, bits, MarkOrigin::General, true) {
                break;
            }
            if self.layout_isolated(id) {
                bits &= !(DirtyMask::LAYOUT | DirtyMask::RENDER);
                if bits == 0 {
                    break;
                }
            }
        }
    }

    /// Classify `changed`, a write to `id`'s layout, as `id` now stands:
    /// whether its aspect ratio ties its axes, and the line its parent lays
    /// it along, a column unless the parent says otherwise.
    pub(super) fn classify_layout_change(
        &self,
        id: StableNodeId,
        changed: nana_ui_core::LayoutStyleChange,
    ) -> LayoutInvalidation {
        let aspect_ratio = self
            .nodes
            .get(id)
            .is_some_and(|record| record.resolved_layout.aspect_ratio.is_some());
        let parent_line = self
            .parent_id(id)
            .and_then(|parent| self.nodes.get(parent))
            .map(|record| {
                record
                    .resolved_layout
                    .direction
                    .unwrap_or(nana_ui_core::FlexDirection::Column)
            });
        layout_style_invalidation(changed, aspect_ratio, parent_line)
    }

    /// Seeds layout from text whose metrics moved. Returns whether the change
    /// went on to the parent's measurement: a fixed box keeps it.
    pub(super) fn propagate_layout_from_node(&mut self, id: StableNodeId) -> bool {
        let fixed = self.is_fixed_metric_boundary(id);
        let display = self
            .nodes
            .get(id)
            .and_then(|record| record.resolved_layout.display);
        // A fixed box with text of its own -- a fixed-size button's label --
        // exports the same border box whatever the text says, unless it is
        // inline-level or its parent aligns it by baseline: its content lays
        // out again, and nothing above it measures. A fixed inline-block's
        // shaped text does not change the border box the outer line packed
        // either: the seed stays on the atomic, which is only placed again.
        // One whose baseline its text puts is not fixed (see
        // `is_fixed_metric_boundary`): its line aligns again.
        let atomic = matches!(
            display,
            Some(nana_ui_core::DisplaySpec::InlineFlex | nana_ui_core::DisplaySpec::InlineGrid)
        );
        if fixed && (atomic || !display.is_some_and(nana_ui_core::DisplaySpec::is_inline_level)) {
            let (kind, fields) = if atomic {
                (InvalidationKind::PLACEMENT, LayoutStyleChange::TYPOGRAPHY)
            } else {
                (
                    InvalidationKind::MEASURE.union(InvalidationKind::PLACEMENT),
                    LayoutStyleChange::TYPOGRAPHY.union(LayoutStyleChange::INTRINSIC),
                )
            };
            self.record_layout_invalidation(
                id,
                LayoutInvalidation::new(
                    LayoutInvalidationSource::Text,
                    InvalidationReason::TEXT,
                    kind,
                    fields,
                    LayoutDependencyFootprint::NONE,
                ),
            );
            self.mark_keeping_render_reason(id, DirtyMask::RENDER, MarkOrigin::General, true);
            self.bump_last_counters(|counters| counters.record_text_metrics(1, 0, 0));
            return false;
        }
        self.record_layout_invalidation(
            id,
            LayoutInvalidation::new(
                LayoutInvalidationSource::Text,
                InvalidationReason::TEXT,
                InvalidationKind::MEASURE.union(InvalidationKind::PLACEMENT),
                LayoutStyleChange::TYPOGRAPHY.union(LayoutStyleChange::INTRINSIC),
                METRIC_EXPORTS,
            ),
        );
        // Keep the original paint invalidation for the node whose shaped
        // metrics changed; the typed layout cause above remains narrow.
        self.mark_keeping_render_reason(id, DirtyMask::RENDER, MarkOrigin::General, true);
        let mut parent_reflows = 0;
        if let Some(parent) = self.parent_id(id) {
            if self.is_fixed_metric_boundary(parent) {
                self.record_layout_invalidation(
                    parent,
                    LayoutInvalidation::new(
                        LayoutInvalidationSource::Text,
                        InvalidationReason::TEXT,
                        InvalidationKind::PLACEMENT,
                        LayoutStyleChange::FLOW,
                        LayoutDependencyFootprint::NONE,
                    ),
                );
                self.mark_keeping_render_reason(
                    parent,
                    DirtyMask::RENDER,
                    MarkOrigin::General,
                    true,
                );
            } else {
                // The parent measures again for the metrics it reads; whether
                // its own box moved is what that finds out. Like every other
                // ancestor on the text's export path it couples no siblings:
                // when it did grow, its container's placement moves the ones
                // after it. Coupled, it linked every later sibling of a long
                // page into the frontier.
                self.record_layout_invalidation(
                    parent,
                    LayoutInvalidation::new(
                        LayoutInvalidationSource::Text,
                        InvalidationReason::TEXT,
                        InvalidationKind::MEASURE.union(InvalidationKind::PLACEMENT),
                        LayoutStyleChange::INTRINSIC.union(LayoutStyleChange::FLOW),
                        LayoutDependencyFootprint::DEPENDS_ON_CHILD_METRICS,
                    ),
                );
                self.mark_ancestors(parent, DirtyMask::LAYOUT | DirtyMask::RENDER);
                parent_reflows = 1;
            }
        }
        self.bump_last_counters(|counters| counters.record_text_metrics(1, 0, parent_reflows));
        parent_reflows > 0
    }
}
