//! Publishing layout results, and reading them back in page or local coordinates.

use super::*;

impl UiWorld {
    /// Revision of the last published canonical layout snapshot. Unlike the
    /// world mutation generation this does not advance for paint, hover,
    /// transform or input-only work.
    pub fn layout_generation(&self) -> u64 {
        self.invalidation.layout_generation
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn layout_publishes(&self) -> u64 {
        self.invalidation.layout_publish_seq
    }

    pub(crate) fn published_layout_meta(&self, id: StableNodeId) -> Option<&PublishedLayoutMeta> {
        self.nodes.published_layout(id)
    }

    pub(crate) fn has_local_layout_result(&self, id: StableNodeId) -> bool {
        self.published_layout_meta(id).is_some()
    }

    pub(crate) fn sticky_boxes(&self, id: StableNodeId) -> Option<crate::StickyBoxes> {
        self.published_layout_meta(id)
            .map(PublishedLayoutMeta::sticky_boxes)
    }

    pub(crate) fn extracted_layout(&self, id: StableNodeId) -> Option<crate::ExtractedLayout> {
        let scroll_metrics = self.nodes.scroll_metrics(id).copied();
        self.published_layout_meta(id)
            .map(|meta| crate::ExtractedLayout {
                sticky_viewport: self
                    .sticky_reads_viewport(id)
                    .then(|| self.document_viewport_of(id)?.lengths())
                    .flatten(),
                ..meta.extracted_layout(scroll_metrics)
            })
    }

    /// Canonical geometry for `id`, if the node has been laid out, on the
    /// page: its result placed where its box stands. [`Self::local_layout_result`]
    /// is the result in `id`'s own coordinates.
    pub fn layout_result(&self, id: StableNodeId) -> Option<Arc<crate::LayoutResult>> {
        let meta = self.published_layout_meta(id)?;
        let origin = self.layout_origin(id)?;
        let local = self.reconstruct_local_layout_result(id, meta);
        Some(Arc::new(
            self.place_layout_result_on_page(id, local, origin),
        ))
    }

    /// `id`'s published result in its own coordinates: its border box at the
    /// origin. A box that only moved keeps it.
    pub fn local_layout_result(&self, id: StableNodeId) -> Option<Arc<crate::LayoutResult>> {
        let meta = self.published_layout_meta(id)?;
        Some(Arc::new(self.reconstruct_local_layout_result(id, meta)))
    }

    pub(super) fn reconstruct_local_layout_result(
        &self,
        id: StableNodeId,
        meta: &PublishedLayoutMeta,
    ) -> crate::LayoutResult {
        let bounds = meta.bounds();
        let scroll_offset = self.nodes.scroll_offset(id);
        let scroll_metrics = self.nodes.scroll_metrics(id).copied();
        let (last_baseline, scroll_extent, fragments, parts) = if let Some(ext) = meta.ext.as_ref()
        {
            (
                ext.last_baseline,
                ext.scroll_extent,
                Arc::clone(&ext.fragments),
                Arc::clone(&ext.parts),
            )
        } else if meta.single_text_source != TEXT_SOURCE_NONE_SENTINEL {
            let text_box = meta.inline_text_box();
            let source = meta.single_text_range();
            let first_baseline = meta.first_baseline();
            let mut line =
                crate::LayoutFragment::new(crate::LayoutFragmentKind::TextLine, text_box);
            line.first_baseline = first_baseline;
            line.last_baseline = first_baseline;
            line.source = source.clone();
            let mut run = crate::LayoutFragment::new(crate::LayoutFragmentKind::TextRun, text_box);
            run.first_baseline = first_baseline;
            run.last_baseline = first_baseline;
            run.source = source;
            (
                first_baseline,
                meta.overflow_box(),
                Arc::from([line, run]),
                Arc::from([
                    crate::LayoutPart::new(crate::LayoutPartKind::TextContent, text_box),
                    crate::LayoutPart::new(
                        crate::LayoutPartKind::ComponentContent,
                        meta.content_box,
                    ),
                ]),
            )
        } else {
            (
                meta.first_baseline(),
                meta.overflow_box(),
                Arc::default(),
                Arc::from([crate::LayoutPart::new(
                    crate::LayoutPartKind::ComponentContent,
                    meta.content_box,
                )]),
            )
        };
        let mut deps = Vec::new();
        if let Some(node) = self.nodes.get(id) {
            deps.extend_from_slice(&node.hierarchy.children);
        }
        let clip = meta.clip();
        let clip_parent = meta.clip_parent();
        let containing_block = meta.containing_block();
        if let Some(clip) = clip {
            deps.push(clip);
        }
        if let Some(cb) = containing_block {
            deps.push(cb);
        }
        deps.sort_unstable();
        deps.dedup();
        crate::LayoutResult {
            bounds,
            border_box: bounds,
            padding_box: meta.padding_box(),
            content_box: meta.content_box,
            first_baseline: meta.first_baseline(),
            last_baseline,
            overflow: meta.overflow_box(),
            scroll_extent,
            scroll_offset,
            scroll_metrics,
            fragments,
            parts,
            clip,
            clip_parent,
            containing_block,
            dependencies: shared_slice(&deps),
            formatting_context: meta.formatting_context,
            participation: meta.participation,
            dependency_generation: meta.generation,
            generation: meta.generation,
            source: meta.source,
        }
    }

    /// Where each of `id`'s children sits in `id`'s formatting context, in
    /// child order and on the page: each child's box where its frame
    /// stands. `None` when `id` has no published result.
    ///
    /// A result does not hold these (a child's box is the child's, and a
    /// parent holding a copy was rebuilt for every child that moved); they
    /// are read from the children when asked, so asking costs a walk of
    /// `id`'s children.
    pub fn layout_child_placements(
        &self,
        id: StableNodeId,
    ) -> Option<Vec<crate::LayoutChildPlacement>> {
        if !self.has_local_layout_result(id) {
            return None;
        }
        let origin = self.layout_origin(id)?;
        Some(
            self.child_layout_boxes(id, Some(origin))
                .map(|(index, node, bounds)| crate::LayoutChildPlacement {
                    node,
                    bounds,
                    index,
                })
                .collect(),
        )
    }

    /// [`Self::layout_child_placements`] from `id`'s border-box origin: each
    /// child's local box, measured from its frame.
    pub fn local_layout_child_placements(
        &self,
        id: StableNodeId,
    ) -> Option<Vec<crate::LayoutChildPlacement>> {
        if !self.has_local_layout_result(id) {
            return None;
        }
        Some(
            self.child_layout_boxes(id, None)
                .map(|(index, node, bounds)| crate::LayoutChildPlacement {
                    node,
                    bounds,
                    index,
                })
                .collect(),
        )
    }

    /// One fragment for each of `id`'s children, on the page: the child's
    /// box as a fragment of the kind `id`'s context gives its children
    /// (Issue #197), with the source bytes of an inline atom. `None` when
    /// `id` has no published result. Read from the children when asked, as
    /// [`Self::layout_child_placements`] is.
    pub fn layout_child_fragments(&self, id: StableNodeId) -> Option<Vec<crate::LayoutFragment>> {
        if !self.has_local_layout_result(id) {
            return None;
        }
        let origin = self.layout_origin(id)?;
        Some(self.child_fragments(id, Some(origin)))
    }

    /// [`Self::layout_child_fragments`] from `id`'s border-box origin.
    pub fn local_layout_child_fragments(
        &self,
        id: StableNodeId,
    ) -> Option<Vec<crate::LayoutFragment>> {
        if !self.has_local_layout_result(id) {
            return None;
        }
        Some(self.child_fragments(id, None))
    }

    pub(super) fn child_fragments(
        &self,
        id: StableNodeId,
        origin: Option<[f32; 2]>,
    ) -> Vec<crate::LayoutFragment> {
        let Some(node) = self.nodes.get(id) else {
            return Vec::new();
        };
        let kind = child_fragment_kind(node);
        let atoms = self.inline_record(id).map(|content| &content.atoms);
        self.child_layout_boxes(id, origin)
            .map(|(index, child, bounds)| {
                let mut fragment = crate::LayoutFragment::for_node(kind, child, bounds);
                fragment.index = index;
                fragment.source = atoms.and_then(|atoms| {
                    atoms
                        .iter()
                        .find(|atom| atom.node == child)
                        .map(|atom| atom.offset..atom.offset + '\u{fffc}'.len_utf8())
                });
                fragment
            })
            .collect()
    }

    /// `id`'s children with their index among its children and their box:
    /// as measured from their frame when `origin` is `None`, and on the
    /// page with `id`'s border box at `origin` otherwise.
    pub(super) fn child_layout_boxes(
        &self,
        id: StableNodeId,
        origin: Option<[f32; 2]>,
    ) -> impl Iterator<Item = (usize, StableNodeId, LayoutBox)> + '_ {
        let children = self
            .nodes
            .get(id)
            .map_or(&[][..], |node| node.hierarchy.children.as_ref());
        children
            .iter()
            .enumerate()
            .filter_map(move |(index, &child)| {
                let record = self.nodes.get(child)?;
                let local = self.nodes.local_layout(child);
                let bounds = match origin {
                    None => local,
                    Some(origin) => {
                        let frame = self.nodes.layout_frame(child);
                        let at = if frame == crate::LayoutFrame::Parent {
                            origin
                        } else {
                            self.frame_origin_of(record, frame)
                        };
                        crate::layout_result::place_box(at, local)
                    }
                };
                Some((index, child, bounds))
            })
    }

    pub(super) fn place_layout_result_on_page(
        &self,
        id: StableNodeId,
        mut local: crate::LayoutResult,
        origin: [f32; 2],
    ) -> crate::LayoutResult {
        let local_has_scroll_metrics = local.scroll_metrics.is_some();
        let local_fragments = std::mem::take(&mut local.fragments);
        let local_parts = std::mem::take(&mut local.parts);
        let mut result = local.placed_frame(origin);
        result.bounds.x = origin[0];
        result.bounds.y = origin[1];
        result.border_box.x = origin[0];
        result.border_box.y = origin[1];
        let mut escaping = None;
        let node = self.nodes.get(id);
        let joins_every_child = node.is_some_and(|node| !node.resolved_layout.clips_overflow())
            && !local_has_scroll_metrics;
        for &child in node.map_or(&[][..], |node| node.hierarchy.children.as_ref()) {
            let Some(record) = self.nodes.get(child) else {
                continue;
            };
            let frame = self.nodes.layout_frame(child);
            if frame == crate::LayoutFrame::Parent || record.style.layout.omits_box() {
                continue;
            }
            if joins_every_child || self.clip_parent_of(child) == Some(id) {
                let at = self.frame_origin_of(record, frame);
                let bounds = crate::layout_result::place_box(at, self.nodes.local_layout(child));
                escaping = Some(escaping.map_or(bounds, |all| union_layout_boxes(all, bounds)));
            }
        }
        result.fragments = local_fragments
            .iter()
            .map(|fragment| crate::LayoutResult::place_fragment(origin, fragment))
            .collect();
        result.parts = local_parts
            .iter()
            .map(|part| crate::LayoutResult::place_part(origin, part))
            .collect();
        if let Some(escaping) = escaping {
            result.overflow = union_layout_boxes(result.overflow, escaping);
            if !local_has_scroll_metrics {
                result.scroll_extent = result.overflow;
            }
        }
        result
    }

    /// `child`'s box measured from `owner`'s origin: its local box when it is
    /// measured from there, and otherwise the two apart on the page.
    pub(crate) fn layout_box_from(
        &self,
        owner: StableNodeId,
        child: StableNodeId,
    ) -> Option<LayoutBox> {
        let record = self.nodes.get(child)?;
        let local = self.nodes.local_layout(child);
        let from_owner = match self.nodes.layout_frame(child) {
            crate::LayoutFrame::Parent => record.hierarchy.parent == Some(owner),
            crate::LayoutFrame::Block(block) => block == owner,
            crate::LayoutFrame::Page => false,
        };
        if from_owner {
            return Some(local);
        }
        let [x, y] = self.record_layout_origin(child, record);
        let [owner_x, owner_y] = self.layout_origin(owner)?;
        Some(LayoutBox {
            x: x - owner_x,
            y: y - owner_y,
            ..local
        })
    }

    /// `child`'s box in its parent and the parent's size, or `None` when it
    /// is laid out somewhere else. Reads nothing of the page.
    pub(crate) fn placement_in_parent(
        &self,
        child: StableNodeId,
    ) -> Option<(LayoutBox, StableNodeId, [f32; 2])> {
        let parent = self.nodes.get(child)?.hierarchy.parent?;
        let placed = match self.nodes.layout_frame(child) {
            crate::LayoutFrame::Parent => true,
            crate::LayoutFrame::Block(block) => block == parent,
            crate::LayoutFrame::Page => false,
        };
        placed.then(|| {
            let outer = self.nodes.local_layout(parent);
            (
                self.nodes.local_layout(child),
                parent,
                [outer.width, outer.height],
            )
        })
    }

    pub(crate) fn clear_layout_results_subtree(&mut self, root: StableNodeId) {
        if !self.nodes.has_published_layouts() {
            return;
        }
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let children = self
                .nodes
                .get(id)
                .map(|node| node.hierarchy.children.clone())
                .unwrap_or_default();
            self.nodes.clear_published_layout(id);
            stack.extend(children.iter().copied());
        }
    }

    /// Drop `start` and ancestors whose placement depends on it.
    pub(super) fn clear_layout_result_chain(
        &mut self,
        start: StableNodeId,
        start_changes_border: bool,
    ) {
        if !self.nodes.has_published_layouts() {
            return;
        }
        self.walk_layout_result_chain(start, start_changes_border, ResultChainWalk::Clear);
    }

    /// Walk from `start` up its ancestors, applying `walk` to each, to the
    /// first that absorbs the change: a fixed metric boundary
    /// ([`Self::is_fixed_metric_boundary`]), past `start` itself when
    /// `start_changes_border`.
    pub(super) fn walk_layout_result_chain(
        &mut self,
        start: StableNodeId,
        start_changes_border: bool,
        walk: ResultChainWalk,
    ) {
        let mut current = Some(start);
        while let Some(node) = current {
            let boundary = self.is_fixed_metric_boundary(node);
            match walk {
                ResultChainWalk::Clear => self.nodes.clear_published_layout(node),
                ResultChainWalk::Suppress => self.suppress_layout_result(node),
            }
            let absorbs = boundary && !(node == start && start_changes_border);
            if absorbs {
                break;
            }
            current = self.parent_id(node);
        }
    }

    /// A px border box with no min/max does not export a child's intrinsic
    /// size. Baseline alignment is the exception: the parent's line still
    /// moves when the child's baseline moves -- under `align-items:
    /// baseline`, and for an atom on a line of an ordinary block.
    pub(super) fn is_fixed_metric_boundary(&self, id: StableNodeId) -> bool {
        self.is_fixed_metric_boundary_from(id, &mut |node| self.atom_baseline_reads_content(node))
    }

    pub(super) fn is_fixed_metric_boundary_cached(
        &self,
        id: StableNodeId,
        cache: &mut NodeMap<Arc<nana_ui_core::LayoutStyle>>,
    ) -> bool {
        self.is_fixed_metric_boundary_from(id, &mut |node| {
            self.atom_baseline_reads_content_reusing_cache(node, cache)
        })
    }

    pub(super) fn is_fixed_metric_boundary_from(
        &self,
        id: StableNodeId,
        atom_baseline_reads_content: &mut impl FnMut(StableNodeId) -> bool,
    ) -> bool {
        let Some(record) = self.nodes.get(id) else {
            return false;
        };
        if !self.fixed_border(id, record) || atom_baseline_reads_content(id) {
            return false;
        }
        if let Some(parent) = record.hierarchy.parent
            && let Some(parent_record) = self.nodes.get(parent)
        {
            let align = record
                .resolved_layout
                .resolved_align_self(parent_record.resolved_layout.child_align_items());
            if align == nana_ui_core::AlignSpec::Baseline {
                return false;
            }
        }
        true
    }

    pub(super) fn suppress_layout_result(&mut self, id: StableNodeId) {
        self.nodes.suppress_published_layout(id);
    }

    pub(crate) fn suppress_layout_results_subtree(&mut self, root: StableNodeId) {
        if !self.nodes.has_published_layouts() {
            return;
        }
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let children = self
                .nodes
                .get(id)
                .map(|node| node.hierarchy.children.clone())
                .unwrap_or_default();
            self.suppress_layout_result(id);
            stack.extend(children.iter().copied());
        }
    }

    pub(crate) fn suppress_layout_result_chain(
        &mut self,
        start: StableNodeId,
        start_changes_border: bool,
    ) {
        if !self.nodes.has_published_layouts() {
            return;
        }
        self.walk_layout_result_chain(start, start_changes_border, ResultChainWalk::Suppress);
    }

    /// Invalidate a node's result and every result whose placement or clip
    /// chain depends on it. The next layout commit publishes a fresh batch.
    pub(crate) fn invalidate_layout_result(&mut self, id: StableNodeId) {
        self.clear_layout_results_subtree(id);
        self.clear_layout_result_chain(id, true);
    }

    /// Hand the layout pass's exact origin-only runs to the frame extractor.
    pub(crate) fn note_origin_runs(
        &mut self,
        document: DocumentId,
        runs: &[crate::layout_engine::OriginRun],
        retired: &[u64],
    ) {
        if !self.invalidation.scene_origin_runs {
            return;
        }
        let pending = self
            .invalidation
            .pending_origin_runs
            .entry(document)
            .or_default();
        pending.extend(runs.iter().map(|run| nana_ui_scene_ir::ExtractedMoveRun {
            id: run.id,
            members: std::sync::Arc::clone(&run.members),
            delta: run.delta,
        }));
        self.invalidation
            .pending_origin_run_retirements
            .extend(retired.iter().map(|&id| (document, id)));
    }

    /// Enable capturing origin runs for a frame owner that drains them every
    /// flush.
    pub(crate) fn enable_scene_origin_runs(&mut self) {
        self.invalidation.scene_origin_runs = true;
    }

    /// Take movement-run updates and retirements accumulated by layout for
    /// the next scene extraction.
    #[doc(hidden)]
    pub fn take_scene_origin_runs(
        &mut self,
        document: DocumentId,
    ) -> (Vec<nana_ui_scene_ir::ExtractedMoveRun>, Vec<u64>) {
        if self.invalidation.pending_origin_runs.is_empty()
            && self.invalidation.pending_origin_run_retirements.is_empty()
        {
            return (Vec::new(), Vec::new());
        }
        let runs = self
            .invalidation
            .pending_origin_runs
            .remove(&document)
            .unwrap_or_default();
        let retired = self
            .invalidation
            .pending_origin_run_retirements
            .iter()
            .filter_map(|&(doc, id)| (doc == document).then_some(id))
            .collect();
        self.invalidation
            .pending_origin_run_retirements
            .retain(|&(doc, _)| doc != document);
        (runs, retired)
    }

    /// Publish a coherent batch of layout results after all box writes in a
    /// pass have committed. The batch gets one shared generation so callers
    /// can correlate render, input and accessibility projections.
    pub(crate) fn publish_layout_results(
        &mut self,
        ids: &[StableNodeId],
        source: crate::LayoutResultSource,
    ) {
        if ids.is_empty() && self.invalidation.layout_anchor_roots.is_empty() {
            // Nothing to publish, nothing anchored: the walk below would
            // record no counts and mark nothing.
            return;
        }
        let origin_only = std::mem::take(&mut self.invalidation.origin_only_layout);
        let mut filtered = Vec::new();
        let mut origin_reused = 0usize;
        let ids = if origin_only.is_empty() {
            ids
        } else {
            filtered.reserve(ids.len().saturating_sub(origin_only.len()));
            for &id in ids {
                if origin_only.contains(&id) && self.nodes.published_layout(id).is_some() {
                    origin_reused += 1;
                } else {
                    filtered.push(id);
                }
            }
            &filtered
        };
        // A first publish builds every result, and each settles its pair in
        // the memo. A later one rebuilds few of the nodes it covers.
        let mut memo = crate::NodeMap::default();
        if !self.nodes.has_published_layouts() {
            memo.reserve(ids.len());
        }
        *self.invalidation.anchor_memo.get_mut() = Some(memo);
        self.publish_layout_results_anchored(ids, source);
        *self.invalidation.anchor_memo.get_mut() = None;
        if origin_reused != 0 {
            self.note_layout_result_publish(origin_reused, 0, 0, 0);
        }
    }

    pub(super) fn publish_layout_results_anchored(
        &mut self,
        ids: &[StableNodeId],
        source: crate::LayoutResultSource,
    ) {
        let anchored = self.take_moved_layout_anchors();
        let ids: Vec<StableNodeId> = if anchored.is_empty() {
            ids.to_vec()
        } else {
            ids.iter().copied().chain(anchored).collect()
        };
        let ids = ids.as_slice();
        let mut seen: NodeSet = ids.iter().copied().collect();
        let mut unique: Vec<StableNodeId> = ids.to_vec();
        for &id in ids {
            let mut ancestor = self.parent_id(id);
            while let Some(parent) = ancestor {
                if !seen.insert(parent) {
                    break;
                }
                unique.push(parent);
                ancestor = self.parent_id(parent);
            }
        }
        unique.sort_unstable();
        unique.dedup();
        let boxless = self.boxless_nodes(&unique);
        let mut requested = ids.to_vec();
        requested.sort_unstable();
        requested.dedup();
        let first_publish = !self.nodes.has_published_layouts();
        let mut children_visited = if first_publish {
            unique
                .iter()
                .filter(|&&id| self.parent_id(id).is_some())
                .count()
        } else {
            0
        };
        #[cfg(feature = "benchmark")]
        let mut phase = crate::layout_engine::plan_stats::PhaseClock::start();
        let mut built = Vec::with_capacity(unique.len());
        let mut scratch = ResultScratch::default();
        let mut reused = 0usize;
        for &id in &unique {
            if boxless.contains(&id) {
                self.nodes.clear_published_layout(id);
                continue;
            }
            children_visited = children_visited.saturating_add(
                self.nodes
                    .get(id)
                    .map_or(0, |node| node.hierarchy.children.len()),
            );
            if let Some(result) = self.build_layout_result(id, source, &mut scratch) {
                built.push((id, result));
            }
        }
        #[cfg(feature = "benchmark")]
        phase.lap(8);
        let mut published = built;
        // Nothing held to compare a first publish's results with.
        published.retain(|(id, result)| {
            if first_publish {
                return true;
            }
            if self
                .nodes
                .geometry_entry(*id)
                .and_then(|g| g.published.as_ref())
                .is_some_and(|previous| previous.geometry_eq(result))
            {
                self.nodes.note_text_fragments(*id);
                self.nodes.unsuppress_published_layout(*id);
                reused = reused.saturating_add(1);
                return false;
            }
            true
        });
        if published.is_empty() {
            self.note_layout_result_publish(reused, 0, 0, children_visited);
            return;
        }
        let changed = published.len();
        if let Some(&(highest, _)) = published.last() {
            self.nodes
                .reserve_geometry_through(highest, self.nodes.len() + changed);
        }
        self.note_layout_result_publish(reused, changed, 1, children_visited);
        self.invalidation.layout_generation = self.invalidation.layout_generation.wrapping_add(1);
        let generation = self.invalidation.layout_generation;
        let mut requested = requested.iter().peekable();
        for (id, mut meta) in published {
            while requested.next_if(|requested| **requested < id).is_some() {}
            let requested_here = requested.peek() == Some(&&id);
            let (part_budget_changed, sticky_changed, project, reshaped) = {
                let previous = self
                    .nodes
                    .geometry_entry(id)
                    .and_then(|g| g.published.as_ref());
                let part_budget_changed = self
                    .nodes
                    .widget_visual(id)
                    .is_some_and(crate::WidgetVisualHandle::tracks_text_content_part_budget)
                    && previous.is_none_or(|previous| {
                        text_content_part_width(previous) != text_content_part_width(&meta)
                    });
                let sticky_changed = self.overlays_a11y.sticky_nodes.has_dependents(id)
                    && previous
                        .is_none_or(|previous| previous.sticky_boxes() != meta.sticky_boxes());
                // With no result to compare with, nothing says the box is as
                // its projections hold it. That goes for an ancestor only
                // published along with what is under it too: this publish
                // stores a result, so the next one finds nothing changed.
                let project = previous.is_none_or(|previous| {
                    requested_here && layout_result_projects_new_geometry(previous, &meta)
                });
                let reshaped = project
                    && previous.is_none_or(|previous| layout_result_reshapes(previous, &meta));
                (part_budget_changed, sticky_changed, project, reshaped)
            };
            meta.generation = generation;
            meta.suppressed = false;
            #[cfg(any(test, feature = "test-support"))]
            {
                self.invalidation.layout_publish_seq =
                    self.invalidation.layout_publish_seq.wrapping_add(1);
            }
            #[cfg(test)]
            {
                meta.publish_seq = self.invalidation.layout_publish_seq;
            }
            self.nodes.publish_layout(id, meta);
            self.nodes.note_text_fragments(id);
            if part_budget_changed {
                self.nodes
                    .invalidate_text(id, crate::text_node::TextDirty::CONSTRAINT);
                self.mark(id, DirtyMask::TEXT);
            }
            if project {
                let mut bits = DirtyMask::INPUT | DirtyMask::RENDER | DirtyMask::ACCESSIBILITY;
                if reshaped {
                    bits |= DirtyMask::RESHAPED;
                }
                self.mark_moved_by_layout(id, bits, false);
            } else {
                // A result rebuilt with nothing new of its own to project
                // (its dependencies or its stamp changed) still replaces the
                // one the record extraction made of it holds: extract it
                // again, or a renderer keeps the old one -- and keeps it under
                // a later move of an ancestor.
                self.mark(id, DirtyMask::RENDER);
            }
            if sticky_changed {
                self.mark(id, DirtyMask::RENDER);
                for sticky in self.overlays_a11y.sticky_nodes.affected(id) {
                    self.mark(
                        sticky,
                        DirtyMask::INPUT | DirtyMask::RENDER | DirtyMask::ACCESSIBILITY,
                    );
                }
            }
        }
        self.input.focus_nav_epoch = self.input.focus_nav_epoch.wrapping_add(1);
        #[cfg(feature = "benchmark")]
        phase.lap(9);
    }

    pub(super) fn mark_moved_by_layout(&mut self, id: StableNodeId, bits: u16, moved: bool) {
        if moved {
            self.mark_moved(id, bits);
        } else {
            self.mark_with_origin(id, bits, MarkOrigin::LayoutMove);
        }
    }

    /// Marks `id`'s own scroll: its INPUT mark is the scroll's
    /// ([`SystemWork::accessibility_scrolled`]) unless something else marks
    /// INPUT on it too.
    pub(super) fn mark_scrolled(&mut self, id: StableNodeId) {
        let _ = self.mark_keeping_render_reason(
            id,
            DirtyMask::INPUT | DirtyMask::RENDER,
            MarkOrigin::Scroll,
            true,
        );
    }

    /// Mark `id`, whose own 2D transform changed while what it hands its
    /// children did not ([`SystemWork::transform_kept`]). Its INPUT mark is
    /// no subtree seed for accessibility, as a layout move's is not, unless
    /// something else marks INPUT on it too.
    pub(super) fn mark_transform_kept(&mut self, id: StableNodeId) {
        self.mark_with_origin(
            id,
            DirtyMask::TRANSFORM | DirtyMask::TRANSFORM_KEPT | DirtyMask::INPUT | DirtyMask::RENDER,
            MarkOrigin::LayoutMove,
        );
    }

    /// The nodes of `batch` with no box: ones layout sees hidden (see
    /// [`Self::omits_layout_box`]), and what is inside them. They publish no
    /// result, as a cold layout gives them none, and whatever result one
    /// held before goes (#386). `batch` holds every ancestor of its nodes,
    /// so the walk up stays inside it, and a batch with no node omitting its
    /// own box has none.
    pub(super) fn boxless_nodes(&self, batch: &[StableNodeId]) -> NodeSet {
        let omits = |id: StableNodeId| self.nodes.contains(id) && self.omits_layout_box(id);
        if !batch.iter().any(|&id| omits(id)) {
            return NodeSet::default();
        }
        let mut memo: NodeMap<bool> = NodeMap::default();
        let mut chain = Vec::new();
        for &id in batch {
            let mut current = Some(id);
            let mut boxless = false;
            while let Some(node) = current {
                if let Some(&known) = memo.get(&node) {
                    boxless = known;
                    break;
                }
                chain.push(node);
                if omits(node) {
                    boxless = true;
                    break;
                }
                current = self.parent_id(node);
            }
            for node in chain.drain(..) {
                memo.insert(node, boxless);
            }
        }
        memo.into_iter()
            .filter_map(|(id, boxless)| boxless.then_some(id))
            .collect()
    }

    pub(super) fn build_layout_result(
        &self,
        id: StableNodeId,
        source: crate::LayoutResultSource,
        scratch: &mut ResultScratch,
    ) -> Option<PublishedLayoutMeta> {
        let local = self.build_own_layout_result(id, source, scratch)?;
        self.join_layout_children(id, local, scratch)
    }

    /// `id`'s own geometry with its border box at the origin: the boxes,
    /// text fragments, parts and baselines it derives from its own box,
    /// which a move of the box leaves exactly as they were. Nothing here
    /// reads where another box stands; [`Self::join_layout_children`] joins
    /// the children.
    pub(super) fn build_own_layout_result(
        &self,
        id: StableNodeId,
        source: crate::LayoutResultSource,
        scratch: &mut ResultScratch,
    ) -> Option<OwnLayoutBuild> {
        scratch.clear();
        let ResultScratch {
            own_parts: parts,
            own_fragments: fragments,
            dependencies,
            ..
        } = scratch;
        let node = self.nodes.get(id)?;
        let local = self.nodes.local_layout(id);
        let bounds = LayoutBox {
            x: 0.0,
            y: 0.0,
            ..local
        };
        let padding = self.used_layout_padding(id);
        let border = node.resolved_layout.resolved_border_edges();
        let mut result = crate::LayoutResult::from_box(bounds, padding, border);
        let component_parts = self.solve_content_parts_at(id, result.content_box, bounds);
        let text_box =
            crate::layout_engine::parts::primary_text_box(&component_parts, result.content_box);
        result.source = source;
        result.scroll_offset = self.nodes.scroll_offset(id);
        result.formatting_context = established_context(node);
        result.participation = self.layout_node_participation(id);
        let scroll_metrics = self.scroll_metrics(id);
        let fixed = node.resolved_layout.position == nana_ui_core::PositionSpec::Fixed;
        let clips = node.resolved_layout.clips_overflow();
        let mut single_text_source = TEXT_SOURCE_NONE_SENTINEL;
        if record_has_text(node) && self.needs_native_text_fragments(id) {
            let (native, first, last) = self.native_text_fragments(id, text_box)?;
            fragments.extend(native);
            result.first_baseline = first;
            result.last_baseline = last;
            parts.push(crate::LayoutPart::new(
                crate::LayoutPartKind::TextContent,
                text_box,
            ));
        } else if matches!(node.kind.as_ref(), NodeKind::Text) || node.has_text {
            let baseline = self.single_text_baseline(id, text_box);
            let source = self
                .text_layout(id)
                .map(|_| 0..self.nodes.text_content(id).value.len());
            single_text_source = match &source {
                None => TEXT_SOURCE_MISSING,
                Some(range) if range.len() <= TEXT_SOURCE_MAX_LEN => range.len() as u32,
                Some(_) => TEXT_SOURCE_NONE_SENTINEL,
            };
            let mut line =
                crate::LayoutFragment::new(crate::LayoutFragmentKind::TextLine, text_box);
            line.first_baseline = baseline;
            line.last_baseline = baseline;
            line.source = source.clone();
            fragments.push(line);
            let mut run = crate::LayoutFragment::new(crate::LayoutFragmentKind::TextRun, text_box);
            run.first_baseline = baseline;
            run.last_baseline = baseline;
            run.source = source;
            fragments.push(run);
            result.first_baseline = baseline;
            result.last_baseline = baseline;
            parts.push(crate::LayoutPart::new(
                crate::LayoutPartKind::TextContent,
                text_box,
            ));
        }
        // The content-box part follows from the box; the placement puts it
        // in (`content_part_index`).
        // Fixed-position branches are viewport overlays in the retained
        // projection. Keep that semantic part alongside the ordinary
        // content box so Scene, hit testing and accessibility can share
        // the same classification without reopening component geometry.
        if fixed {
            fragments.push(crate::LayoutFragment::new(
                crate::LayoutFragmentKind::Overlay,
                result.bounds,
            ));
            parts.push(crate::LayoutPart::new(
                crate::LayoutPartKind::Overlay,
                result.bounds,
            ));
        }
        if clips {
            fragments.push(crate::LayoutFragment::new(
                crate::LayoutFragmentKind::ScrollViewport,
                result.padding_box,
            ));
            parts.push(crate::LayoutPart::new(
                crate::LayoutPartKind::ScrollViewport,
                result.padding_box,
            ));
        }
        let anchors = self.layout_anchors(id);
        dependencies.extend_from_slice(&node.hierarchy.children);
        if let Some(clip) = anchors.clip {
            dependencies.push(clip);
        }
        if let Some(containing_block) = anchors.containing_block {
            dependencies.push(containing_block);
        }
        dependencies.sort_unstable();
        dependencies.dedup();
        let deps_hash = hash_dependencies(dependencies);
        let extra_start = parts.len();
        parts.extend(
            component_parts
                .into_iter()
                .flatten()
                .filter(|part| part.kind != crate::LayoutPartKind::TextContent),
        );
        let has_extra_parts = parts.len() > extra_start;
        result.scroll_metrics = scroll_metrics;
        result.clip = anchors.clip;
        result.clip_parent = anchors.clip_parent;
        result.containing_block = anchors.containing_block;
        Some(OwnLayoutBuild {
            result,
            deps_hash,
            single_text_source,
            text_box,
            has_extra_parts,
            fixed_or_clips: fixed || clips,
        })
    }

    /// `local`, `id`'s own geometry, joined with its children: the overflow
    /// and scroll extent their boxes make, from `id`'s origin, and its own
    /// fragments and parts. A child measured from another frame counts in
    /// the overflow on the page only ([`Self::layout_result`]): from here it
    /// would move with every box between the two. Where each child sits is
    /// the child's ([`Self::layout_child_placements`]).
    pub(super) fn join_layout_children(
        &self,
        id: StableNodeId,
        own: OwnLayoutBuild,
        scratch: &mut ResultScratch,
    ) -> Option<PublishedLayoutMeta> {
        let ResultScratch {
            parts,
            own_fragments,
            own_parts,
            shared_parts,
            shared_fragments,
            ..
        } = scratch;
        let OwnLayoutBuild {
            mut result,
            deps_hash,
            single_text_source,
            text_box,
            has_extra_parts,
            fixed_or_clips,
        } = own;
        parts.clear();
        let node = self.nodes.get(id)?;
        let mut overflow = result.bounds;
        // A box that clips or scrolls counts in its overflow only the
        // children its clip and scroll reach: not a `fixed` child, nor an
        // `absolute` one whose containing block is above it (#201). The
        // range of the boxes under them is the content index's, which
        // follows the same chain. Elsewhere overflow joins every child.
        // A child that generates no box counts nowhere, as in the content
        // index: what it still holds is no place it stands at.
        let joins_every_child =
            !node.resolved_layout.clips_overflow() && result.scroll_metrics.is_none();
        for &child in node.hierarchy.children.iter() {
            if self
                .nodes
                .get(child)
                .is_some_and(|child| !child.style.layout.omits_box())
                && self.nodes.layout_frame(child) == crate::LayoutFrame::Parent
                && (joins_every_child || self.clip_parent_of(child) == Some(id))
            {
                overflow = union_layout_boxes(overflow, self.nodes.local_layout(child));
            }
        }
        let content = content_part_index(own_parts.as_slice());
        parts.extend(own_parts[..content].iter().copied());
        parts.push(crate::LayoutPart::new(
            crate::LayoutPartKind::ComponentContent,
            result.content_box,
        ));
        parts.extend(own_parts[content..].iter().copied());
        // Only scroll containers need the retained descendant index. Avoid
        // materializing that index for ordinary nodes while still publishing
        // the full scroll extent where a consumer can actually use it.
        if result.scroll_metrics.is_some() {
            let content_extent = self.scroll_content_extent_local(id);
            if content_extent.left.is_finite()
                && content_extent.top.is_finite()
                && content_extent.right.is_finite()
                && content_extent.bottom.is_finite()
            {
                overflow = union_layout_boxes(
                    overflow,
                    LayoutBox {
                        x: content_extent.left,
                        y: content_extent.top,
                        width: (content_extent.right - content_extent.left).max(0.0),
                        height: (content_extent.bottom - content_extent.top).max(0.0),
                    },
                );
            }
        }
        result.overflow = overflow;
        if let Some(metrics) = result.scroll_metrics {
            let scroll_area = LayoutBox {
                x: result.content_box.x + metrics.origin_x.min(0.0),
                y: result.content_box.y + metrics.origin_y.min(0.0),
                width: metrics.content_width.max(result.content_box.width),
                height: metrics.content_height.max(result.content_box.height),
            };
            result.scroll_extent = union_layout_boxes(overflow, scroll_area);
        } else {
            result.scroll_extent = overflow;
        }
        let compact_non_text = single_text_source == TEXT_SOURCE_NONE_SENTINEL
            && own_fragments.is_empty()
            && parts.len() == 1
            && parts[0].kind == crate::LayoutPartKind::ComponentContent
            && parts[0].bounds == result.content_box;
        let text_box_eq_content = text_box == result.content_box;
        let overflow_eq_bounds = result.overflow == result.bounds;
        let compact_single_text = single_text_source != TEXT_SOURCE_NONE_SENTINEL
            && (text_box_eq_content || overflow_eq_bounds)
            && own_fragments.len() == 2
            && parts.len() == 2;
        let can_inline = !has_extra_parts
            && !fixed_or_clips
            && result.last_baseline == result.first_baseline
            && result.scroll_extent == result.overflow
            && (compact_non_text || compact_single_text);
        let (single_text_source, ext, overflow, overflow_is_text_box) = if can_inline {
            let overflow_is_text_box =
                single_text_source != TEXT_SOURCE_NONE_SENTINEL && !text_box_eq_content;
            let overflow = if overflow_is_text_box {
                text_box
            } else {
                result.overflow
            };
            (single_text_source, None, overflow, overflow_is_text_box)
        } else {
            (
                TEXT_SOURCE_NONE_SENTINEL,
                Some(Box::new(PublishedLayoutExt {
                    last_baseline: result.last_baseline,
                    scroll_extent: result.scroll_extent,
                    fragments: shared_fragments.share(own_fragments),
                    parts: shared_parts.share(parts),
                })),
                result.overflow,
                false,
            )
        };
        let rare = (result.padding_box != result.bounds
            || result.clip.is_some()
            || result.clip_parent.is_some()
            || result.containing_block.is_some())
        .then(|| {
            Box::new(PublishedRareGeometry {
                padding_box: result.padding_box,
                clip: result.clip,
                clip_parent: result.clip_parent,
                containing_block: result.containing_block,
            })
        });
        let first_baseline_raw = result
            .first_baseline
            .filter(|value| !value.is_nan())
            .unwrap_or(f32::NAN);
        Some(PublishedLayoutMeta {
            generation: 0,
            deps_hash,
            width: result.bounds.width,
            height: result.bounds.height,
            content_box: result.content_box,
            overflow,
            first_baseline_raw,
            single_text_source,
            rare,
            ext,
            formatting_context: result.formatting_context,
            participation: result.participation,
            source: result.source,
            suppressed: false,
            overflow_is_text_box,
            #[cfg(test)]
            publish_seq: 0,
        })
    }

    /// Notes a node whose resolved layout went from `previous` to `next`
    /// when it started or stopped being a containing block or a clip.
    pub(crate) fn note_layout_anchor_change(
        &mut self,
        id: StableNodeId,
        previous: &nana_ui_core::LayoutStyle,
        next: &nana_ui_core::LayoutStyle,
    ) {
        self.nodes.note_node_space(id);
        // Whether a block holds a strut reads its children's display, and
        // which strut its own face (`resolve_block_struts`).
        let text_ext_diff = !previous.text_ext.ptr_eq(&next.text_ext);
        if previous.display != next.display
            || previous.position != next.position
            || previous.font_weight != next.font_weight
            || previous.font_italic != next.font_italic
            || (text_ext_diff
                && (previous.text_ext.font_family != next.text_ext.font_family
                    || previous.text_ext.font_variation_settings
                        != next.text_ext.font_variation_settings))
        {
            self.text.strut_candidates.push(id);
            if let Some(parent) = self.parent_id(id) {
                self.text.strut_candidates.push(parent);
            }
        }
        // The clip chain reads which of absolute, fixed and in-flow a box
        // is, not only whether it is positioned (#201).
        if previous.position != next.position || previous.clips_overflow() != next.clips_overflow()
        {
            self.invalidation.layout_anchor_roots.insert(id);
            // The scrollable range follows the same chain: the box may move
            // between its parent's area and its containing block's, and the
            // boxes it carries may land here or pass on.
            self.invalidate_scroll_content(id);
            if previous.position.establishes_containing_block()
                != next.position.establishes_containing_block()
            {
                self.scroll.content_bounds.borrow_mut().reland(self, id);
            }
            self.invalidation.layout_reframe_roots.push(id);
            self.scroll.layout_touched = true;
        }
        // So does how it takes part in its parent's context: an inline-block
        // turned block-level is a flow item where its box stays put, and its
        // result, not republished for a box that did not move, would say it
        // is still atomic.
        if previous.display != next.display {
            self.invalidation.layout_anchor_roots.insert(id);
        }
    }

    /// The nodes under a noted anchor change whose published result records
    /// an anchor that is no longer the one above them.
    pub(super) fn take_moved_layout_anchors(&mut self) -> Vec<StableNodeId> {
        if self.invalidation.layout_anchor_roots.is_empty() {
            return Vec::new();
        }
        let mut roots: Vec<StableNodeId> = self.invalidation.layout_anchor_roots.drain().collect();
        roots.sort_unstable();
        let mut moved = Vec::new();
        let mut stack = Vec::new();
        for root in roots {
            // The root itself: its own clip chain moves with its position,
            // and its own fragments say whether it is a scroll viewport or
            // an overlay.
            if self
                .nodes
                .geometry_entry(root)
                .is_some_and(|g| g.published.is_some())
            {
                moved.push(root);
            }
            stack.extend(
                self.nodes
                    .get(root)
                    .map(|node| node.hierarchy.children.iter().copied())
                    .into_iter()
                    .flatten(),
            );
            while let Some(id) = stack.pop() {
                let Some(node) = self.nodes.get(id) else {
                    continue;
                };
                if let Some(meta) = self
                    .nodes
                    .geometry_entry(id)
                    .and_then(|g| g.published.as_ref())
                    && !self.layout_anchors(id).recorded_in_meta(meta)
                {
                    moved.push(id);
                }
                stack.extend(node.hierarchy.children.iter().copied());
            }
        }
        moved
    }

    /// What `id`'s result records about the boxes around it: the nearest
    /// positioned ancestor, and its clip chain (#201).
    pub(super) fn layout_anchors(&self, id: StableNodeId) -> LayoutAnchors {
        let AnchorPair {
            clip,
            containing_block,
        } = match self.invalidation.anchor_memo.borrow_mut().as_mut() {
            Some(memo) => self.anchor_pair_memo(id, memo),
            None => AnchorPair {
                clip: self.overflow_clip_of(id),
                containing_block: self.containing_block_of(id),
            },
        };
        LayoutAnchors {
            clip,
            clip_parent: self.clip_parent_of(id),
            containing_block,
        }
    }

    /// The nearest ancestor that establishes a containing block for `id`.
    pub(super) fn containing_block_of(&self, id: StableNodeId) -> Option<StableNodeId> {
        let mut ancestor = self.parent_id(id);
        while let Some(candidate) = ancestor {
            let record = self.nodes.get(candidate)?;
            if record
                .resolved_layout
                .position
                .establishes_containing_block()
            {
                return Some(candidate);
            }
            ancestor = record.hierarchy.parent;
        }
        None
    }

    /// `id`'s [`AnchorPair`], from `memo` where its ancestors' pairs are.
    ///
    /// Every box in `memo` has its ancestors there too, so the walk up stops
    /// at the first box it finds and settles the rest on the way down, each
    /// from its parent (the containing block) and its clip parent, an
    /// ancestor (the clip).
    pub(super) fn anchor_pair_memo(
        &self,
        id: StableNodeId,
        memo: &mut crate::NodeMap<AnchorPair>,
    ) -> AnchorPair {
        // `id` itself is held apart from the chain above it, so a node whose
        // parent is settled (every node of a publish walked top-down)
        // collects nothing.
        let mut first = None;
        let mut unsettled = Vec::new();
        let mut cursor = Some(id);
        while let Some(node) = cursor {
            if memo.contains_key(&node) || !self.contains(node) {
                break;
            }
            match first {
                None => first = Some(node),
                Some(_) => unsettled.push(node),
            }
            cursor = self.parent_id(node);
        }
        for node in unsettled.into_iter().rev().chain(first) {
            let containing_block = self.parent_id(node).and_then(|parent| {
                let establishes = self
                    .nodes
                    .get(parent)?
                    .resolved_layout
                    .position
                    .establishes_containing_block();
                if establishes {
                    Some(parent)
                } else {
                    memo.get(&parent).and_then(|pair| pair.containing_block)
                }
            });
            let clip = self.clip_parent_of(node).and_then(|parent| {
                if self.clips_overflow(parent) {
                    Some(parent)
                } else {
                    match memo.get(&parent) {
                        Some(pair) => pair.clip,
                        None => self.overflow_clip_of(parent),
                    }
                }
            });
            memo.insert(
                node,
                AnchorPair {
                    clip,
                    containing_block,
                },
            );
        }
        // Lazily: evaluated eagerly, this fallback walked the whole chain
        // above `id` twice on every call, memo or not.
        memo.get(&id).copied().unwrap_or_else(|| AnchorPair {
            clip: self.overflow_clip_of(id),
            containing_block: self.containing_block_of(id),
        })
    }
}
