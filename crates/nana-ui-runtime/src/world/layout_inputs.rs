//! What a layout pass reads of a node: styles as presented, content, metrics and participation.

use super::*;

impl UiWorld {
    pub fn layout_inputs(&self, ids: &[StableNodeId]) -> Result<Vec<LayoutInput>, UiWorldError> {
        if !ids.is_empty() {
            self.record_hot_path_allocation(1, ids.len().saturating_mul(size_of::<LayoutInput>()));
        }
        ids.iter().map(|&id| self.layout_input(id)).collect()
    }

    /// Whether `id` is a modal frame, whose children are placed by the modal
    /// slot contract (the Overlay formatting context).
    pub(crate) fn places_modal_slots(&self, id: StableNodeId) -> bool {
        self.has_visual_role(crate::VisualRole::MODAL_FRAME)
            && self
                .widget_visual_ref(id)
                .is_some_and(|w| w.is(crate::VisualRole::MODAL_FRAME))
    }

    /// Project a single layout input without allocating a batch container.
    pub(crate) fn layout_input(&self, id: StableNodeId) -> Result<LayoutInput, UiWorldError> {
        let parent = self
            .nodes
            .get(id)
            .ok_or(UiWorldError::MissingNode(id))?
            .hierarchy
            .parent;
        let view =
            self.layout_input_view(id, |style| crate::layout_engine::StyleFacts::of(style))?;
        Ok(LayoutInput {
            id,
            parent,
            children: Arc::clone(view.children),
            style: view.style.to_arc(),
            writing: view.writing,
            containing_writing: view.containing_writing,
            text_metrics: view.text_metrics,
            modal: self.modal_layout_input(id),
        })
    }

    /// What a modal frame's slots lay out from: its kind, slots and the
    /// metrics of its texts. `None` for every other node.
    pub(crate) fn modal_layout_input(&self, id: StableNodeId) -> Option<crate::ModalLayoutInput> {
        if !self.has_visual_role(crate::VisualRole::MODAL_FRAME) {
            return None;
        }
        self.widget_visual_ref(id)?.modal_layout_input(id, self)
    }

    /// [`Self::layout_input`] as a view of the record: the child list and,
    /// for an ordinary mounted box in a world without overlays, motion or
    /// length tracks, the layout style are borrowed from the record rather
    /// than cloned, so a pass that reads every node does not take and drop
    /// two references per node.
    pub(crate) fn layout_input_view(
        &self,
        id: StableNodeId,
        facts_of: impl FnOnce(&Arc<nana_ui_core::LayoutStyle>) -> crate::layout_engine::StyleFacts,
    ) -> Result<LayoutInputView<'_>, UiWorldError> {
        let plain_world = !self.has_layout_length_overlays()
            && self.overlays_a11y.overlay_host_nodes.is_empty()
            && self.invalidation.z_index_nodes == 0
            && self.tree.detached_mounted.is_empty()
            && !self.nodes.has_widget_visuals()
            && !self.has_visual_role(
                crate::VisualRole::MODAL_FRAME
                    .union(crate::VisualRole::MENU_SURFACE)
                    .union(crate::VisualRole::LONE_TRAILING_SLOTS),
            );
        let record = self.nodes.get(id).ok_or(UiWorldError::MissingNode(id))?;
        let has_text = matches!(record.kind.as_ref(), NodeKind::Text) || record.has_text;
        // Header block space is already represented by Card's title band.
        // Its text still contributes preferred inline width, not body height.
        let text_metrics = has_text
            .then(|| self.nodes.text_metrics(id))
            .map(|mut metrics| {
                if self
                    .widget_visual_ref(id)
                    .is_some_and(|w| w.is(crate::VisualRole::TITLE_TEXT))
                {
                    metrics.height = 0.0;
                }
                metrics
            });
        let resolved_layout = &record.resolved_layout;
        let style = if plain_world
            && record.mount == MountState::Mounted
            && !resolved_layout.omits_box()
            && !resolved_layout.has_logical_box_edges()
        {
            LayoutStyleRef::Borrowed(resolved_layout)
        } else {
            LayoutStyleRef::Owned(self.hit_motion_layout(id))
        };
        Ok(LayoutInputView {
            children: &record.hierarchy.children,
            // An owned style (motion, overlays, a hidden box) is decided
            // when a measurement asks: most such nodes are only placed.
            facts: match &style {
                LayoutStyleRef::Borrowed(style) => facts_of(style),
                LayoutStyleRef::Owned(_) => crate::layout_engine::StyleFacts::UNKNOWN,
            },
            style,
            writing: record_writing(record),
            containing_writing: record_containing_writing(record),
            text_metrics,
        })
    }

    /// While set, a commit leaves the results of the boxes it writes to the
    /// publish of the layout pass scope that follows it.
    pub(crate) fn set_pass_publishes_written_boxes(&mut self, deferred: bool) {
        self.invalidation.pass_publishes_written_boxes = deferred;
    }

    pub(crate) fn pass_publishes_written_boxes(&self) -> bool {
        self.invalidation.pass_publishes_written_boxes
    }

    pub(crate) fn write_layout_padding(
        &mut self,
        id: StableNodeId,
        padding: nana_ui_core::PaddingSpec,
    ) -> bool {
        let changed = self.nodes.layout_padding(id) != Some(padding);
        self.nodes.set_layout_padding(id, padding);
        if changed {
            self.nodes
                .invalidate_text(id, crate::text_node::TextDirty::CONSTRAINT);
            // Rules read the content box, which padding moves.
            self.note_responsive_resize(id);
        }
        changed
    }

    /// The padding record layout last wrote for `id`, if any.
    pub(crate) fn stored_layout_padding(
        &self,
        id: StableNodeId,
    ) -> Option<nana_ui_core::PaddingSpec> {
        self.nodes.layout_padding(id)
    }

    /// The formatting context record layout last gave `id`'s children.
    pub(crate) fn stored_layout_context(
        &self,
        id: StableNodeId,
    ) -> Option<crate::FormattingContextKind> {
        self.nodes.get(id).and_then(|record| record.layout_context)
    }

    /// Record what one layout pass's writeback carried: shared origin runs,
    /// the members they moved, and the per-box records left over.
    pub(crate) fn record_layout_writeback(
        &mut self,
        runs: usize,
        members: usize,
        placements: usize,
    ) {
        self.bump_last_counters(|counters| {
            counters.record_layout_writeback(runs, members, placements);
        });
    }

    /// A published result that stayed valid because a shared origin run
    /// moved the node: counted with the other result reuses.
    pub(crate) fn record_origin_run_result_reuse(&mut self, count: usize) {
        if count != 0 {
            self.note_layout_result_publish(count, 0, 0, 0);
        }
    }

    /// Record which page axes layout placed `id`'s children from the far
    /// end. Returns whether that changed, which moves the scroll origin.
    pub(crate) fn write_layout_far_start(&mut self, id: StableNodeId, far: [bool; 2]) -> bool {
        let changed = self.nodes.layout_far_start(id) != Some(far);
        self.nodes.set_layout_far_start(id, far);
        changed
    }

    pub(crate) fn layout_far_start(&self, id: StableNodeId) -> Option<[bool; 2]> {
        self.nodes
            .contains(id)
            .then(|| self.nodes.layout_far_start(id))
            .flatten()
    }

    #[inline]
    pub(crate) fn auto_view_slot(&self, id: StableNodeId) -> Option<u16> {
        self.nodes.auto_view_slot(id)
    }

    #[inline]
    pub(crate) fn set_auto_view_slot(&mut self, id: StableNodeId, slot: Option<u16>) {
        self.nodes.set_auto_view_slot(id, slot);
    }

    #[inline]
    pub(crate) fn is_elided_view(&self, id: StableNodeId) -> bool {
        self.nodes.is_elided_view(id)
    }

    #[inline]
    pub(crate) fn elided_view_type_id(&self, id: StableNodeId) -> Option<std::any::TypeId> {
        self.nodes
            .elided_view_info(id)
            .map(|(elision, _)| elision.type_id)
    }

    #[inline]
    pub(crate) fn set_elided_view(
        &mut self,
        id: StableNodeId,
        value: Option<(crate::framework::ErasedInlineElision, u8)>,
    ) {
        self.nodes.set_elided_view(id, value);
    }

    pub(crate) fn elided_view(&self, id: StableNodeId) -> Option<Box<dyn std::any::Any + Send>> {
        let (elision, flags) = self.nodes.elided_view_info(id)?;
        let record = self.nodes.get(id)?;
        let style = self
            .overlays_a11y
            .responsive
            .authored(id)
            .map(|authored| Arc::new(authored.clone()))
            .unwrap_or_else(|| Arc::clone(&record.style));
        Some((elision.reconstruct)(style, flags))
    }

    /// Record the formatting context layout ran for `id`'s children, or
    /// none for a node layout now gives no box (#392). A different context
    /// than the recorded one is a transition: the record and its generation
    /// move, and the children keep their identity. The next result publish
    /// rebuilds the node's fragments under the new kind. Returns whether a
    /// child holds a result that says how it took part under the previous
    /// one: an inline whose children were its container's (it had no box, and
    /// so no context) has such children when it gets its first context.
    pub(crate) fn write_formatting_context(
        &mut self,
        id: StableNodeId,
        context: Option<crate::FormattingContextKind>,
    ) -> bool {
        let Some(record) = self.nodes.get_mut(id) else {
            return false;
        };
        let previous = std::mem::replace(&mut record.layout_context, context);
        if previous == context {
            return false;
        }
        self.nodes.bump_layout_context_generation(id);
        if previous.is_some() && context.is_some() {
            self.bump_last_counters(|counters| counters.record_layout_context_transitions(1));
        }
        previous.is_some()
            || (self.nodes.has_published_layouts()
                && self
                    .child_ids(id)
                    .iter()
                    .any(|&child| self.has_local_layout_result(child)))
    }

    pub(super) fn layout_node_participation(
        &self,
        id: StableNodeId,
    ) -> Option<crate::ParticipationKind> {
        let node = self.nodes.get(id)?;
        let content = self.layout_content_kind(id)?;
        let parent = node
            .hierarchy
            .parent
            .and_then(|parent| self.nodes.get(parent));
        let parent_context = parent.and_then(|parent| parent.layout_context);
        match parent {
            None => Some(crate::ParticipationKind::Root),
            Some(_) => parent_context.map(|context| {
                if self.inline_parent(id).is_some() && !node.resolved_layout.omits_box() {
                    crate::ParticipationKind::AtomicInline
                } else {
                    crate::ParticipationKind::classify(context, &node.resolved_layout, content)
                }
            }),
        }
    }

    /// The explicit rect `id` was given ([`crate::MutationQueue::set_explicit_rect`]):
    /// where a `display: free` parent places it, in logical pixels of the
    /// parent's padding box. It is kept whatever the parent's display, and
    /// read only while the parent is a free container.
    pub fn explicit_rect(&self, id: StableNodeId) -> Option<crate::ExplicitRect> {
        self.nodes.explicit_rect(id).copied()
    }

    /// A border box nothing inside can change: a fixed width and height, or
    /// a free item's explicit rect.
    pub(super) fn fixed_border(&self, id: StableNodeId, record: &NodeRecord) -> bool {
        definite_fixed_border(record.resolved_layout.as_ref())
            || (self.nodes.explicit_rect(id).is_some() && self.is_free_item(id))
    }

    /// Whether a `display: free` parent places `id` by its explicit rect.
    pub(crate) fn is_free_item(&self, id: StableNodeId) -> bool {
        let Some(record) = self.nodes.get(id) else {
            return false;
        };
        let parent = record
            .hierarchy
            .parent
            .and_then(|parent| self.nodes.get(parent));
        crate::layout_node::is_free_item(
            parent.map(|parent| parent.resolved_layout.as_ref()),
            record.resolved_layout.as_ref(),
        )
    }

    /// Store `rect` for `id` and seed only what it moves. Origin only: the
    /// node is placed again where its parent's padding box puts it, nothing
    /// measures. A new size also lays out what is inside it. A free item
    /// sizes nothing of its parent and couples no sibling, so nothing beside
    /// it or outside the free container is measured.
    pub(crate) fn apply_explicit_rect(
        &mut self,
        id: StableNodeId,
        rect: Option<crate::ExplicitRect>,
    ) {
        let previous = self.nodes.explicit_rect(id).copied();
        if previous == rect {
            return;
        }
        self.nodes.set_explicit_rect(id, rect);
        if !self.is_free_item(id) || !self.presence_live(id) {
            return;
        }
        use nana_ui_core::LayoutStyleChange as Change;
        let mut changed = Change::POSITION;
        match (previous, rect) {
            (Some(previous), Some(rect)) => {
                if previous.width.to_bits() != rect.width.to_bits() {
                    changed = changed.union(Change::WIDTH);
                }
                if previous.height.to_bits() != rect.height.to_bits() {
                    changed = changed.union(Change::HEIGHT);
                }
            }
            // To or from the shrink-to-fit size.
            _ => changed = changed.union(Change::WIDTH).union(Change::HEIGHT),
        }
        // Classified as the same write to `left` / `top` / `width` /
        // `height` would be; the frontier keeps it off the siblings and the
        // parent's measure because the node is a free item.
        let invalidation = self.classify_layout_change(id, changed);
        self.record_layout_invalidation(id, invalidation);
    }

    /// The layout view of `id` (Issue #197): its resolved intent, content,
    /// the context it establishes, and how it takes part in its parent's.
    /// Built from the records on each call; nothing is retained for it.
    pub fn layout_node(&self, id: StableNodeId) -> Option<crate::LayoutNode> {
        let node = self.nodes.get(id)?;
        let content = self.layout_content_kind(id)?;
        let parent = node
            .hierarchy
            .parent
            .and_then(|parent| self.nodes.get(parent));
        let parent_context = parent.and_then(|parent| parent.layout_context);
        let participation = match parent {
            None => Some(crate::ParticipationKind::Root),
            Some(_) => parent_context.map(|context| {
                if self.inline_parent(id).is_some() && !node.resolved_layout.omits_box() {
                    crate::ParticipationKind::AtomicInline
                } else {
                    crate::ParticipationKind::classify(context, &node.resolved_layout, content)
                }
            }),
        };
        Some(crate::LayoutNode {
            id,
            intent: Arc::clone(&node.resolved_layout),
            content,
            established: established_context(node),
            parent_context,
            participation,
            context_generation: self.nodes.layout_context_generation(id),
            result_generation: self.published_layout_meta(id).map(|meta| meta.generation),
        })
    }

    pub(crate) fn layout_content_kind(&self, id: StableNodeId) -> Option<crate::LayoutContentKind> {
        let node = self.nodes.get(id)?;
        Some(if !node.hierarchy.children.is_empty() {
            crate::LayoutContentKind::Children
        } else if self.shows_replaced_content(id) {
            crate::LayoutContentKind::Replaced
        } else if record_has_text(node) {
            crate::LayoutContentKind::Text
        } else {
            crate::LayoutContentKind::Empty
        })
    }

    pub(crate) fn established_layout_context(
        &self,
        id: StableNodeId,
    ) -> Option<crate::FormattingContextKind> {
        self.nodes.get(id).and_then(established_context)
    }

    /// Padding resolved by the layout pass, including its containing block and font.
    pub(crate) fn used_layout_padding(&self, id: StableNodeId) -> nana_ui_core::PaddingSpec {
        if let Some(px) = self
            .presentation_length_overlay(id)
            .and_then(|overlay| overlay.padding())
        {
            return nana_ui_core::PaddingSpec::uniform(px);
        }
        let record = self.record(id);
        self.nodes.layout_padding(id).unwrap_or_else(|| {
            // Intent (radius / control height / padding) lives on
            // `resolved_layout`. Falling back to the authored box would
            // report 0 for every control that named its inset instead of
            // spending the token.
            record.resolved_layout.resolved_padding_against_fonts(
                Some(self.nodes.local_layout(id).width),
                self.edge_viewport_for(id, &record.resolved_layout),
                record.resolved_layout.font_size_context(16.0),
            )
        })
    }

    /// Layout-facing style without assembling a [`LayoutInput`].
    ///
    /// Parked, detached, and inactive-overlay nodes match [`Self::layout_inputs`]:
    /// the returned style reports [`nana_ui_core::LayoutStyle::omits_box`].
    pub(crate) fn layout_style(&self, id: StableNodeId) -> Option<Arc<nana_ui_core::LayoutStyle>> {
        let record = self.nodes.get(id)?;
        Some(self.presented_layout_style(id, record))
    }

    /// [`Self::layout_style`] memoized for one read-only layout pass.
    pub(super) fn layout_style_cached(
        &self,
        id: StableNodeId,
        cache: &mut NodeMap<Arc<nana_ui_core::LayoutStyle>>,
    ) -> Option<Arc<nana_ui_core::LayoutStyle>> {
        use std::collections::hash_map::Entry;

        match cache.entry(id) {
            Entry::Occupied(entry) => Some(Arc::clone(entry.get())),
            Entry::Vacant(entry) => {
                let style = self.layout_style(id)?;
                entry.insert(Arc::clone(&style));
                Some(style)
            }
        }
    }

    /// Use an ancestor style already in `cache`, without retaining a miss.
    pub(super) fn layout_style_reusing_cache(
        &self,
        id: StableNodeId,
        cache: &NodeMap<Arc<nana_ui_core::LayoutStyle>>,
    ) -> Option<Arc<nana_ui_core::LayoutStyle>> {
        cache
            .get(&id)
            .map(Arc::clone)
            .or_else(|| self.layout_style(id))
    }

    /// Layout style after presence, overlay, menu and motion presentation.
    ///
    /// An ordinary mounted box in a world without any of the features that
    /// can alter a layout style is already its own effective presentation:
    /// its resolved style has no logical edges to re-land, overlays cannot
    /// hide it or rewrite its flow, and no length track can change its
    /// lengths. Returning the shared handle avoids assembling every such
    /// style through the slow path.
    pub(super) fn presented_layout_style(
        &self,
        id: StableNodeId,
        record: &NodeRecord,
    ) -> Arc<nana_ui_core::LayoutStyle> {
        if !self.has_layout_length_overlays()
            && self.overlays_a11y.overlay_host_nodes.is_empty()
            && self.invalidation.z_index_nodes == 0
            && self.tree.detached_mounted.is_empty()
            && !self.nodes.has_widget_visuals()
            && self.overlays_a11y.triggered_overlays.is_empty()
            && !self.has_visual_role(
                crate::VisualRole::MENU_SURFACE
                    .union(crate::VisualRole::MODAL_FRAME)
                    .union(crate::VisualRole::LONE_TRAILING_SLOTS),
            )
            && record.mount == crate::MountState::Mounted
            && !record.resolved_layout.omits_box()
            && !record.resolved_layout.has_logical_box_edges()
        {
            return Arc::clone(&record.resolved_layout);
        }
        self.motion_layout(id, &self.effective_layout_style(id, record))
    }

    /// True when `effective_layout_style` for `parent`'s children reduces to
    /// each child's own `style.layout`, with no adjustment derived from an
    /// ancestor.
    ///
    /// The scoped layout engine reuses a container's cached child placement
    /// when nothing in the change closure altered it. That is only sound if a
    /// child's layout style cannot change without the child itself being
    /// marked LAYOUT-dirty -- and `set_style` guarantees exactly that (it
    /// marks the subtree when layout semantics change). The two escapes are
    /// the adjustments below, each derived from an ancestor and so able to
    /// move without touching the child:
    ///
    /// - `overlay_branch_active`, when the parent is an overlay host;
    /// - `menu_branch_open` / `parent_triggered_overlay`, when the parent is a
    ///   menu surface.
    ///
    /// `presence_live` is ancestor-derived as well, but it never differs
    /// between a parent and its children: only an unlinked root is ever
    /// `detached`, a child in `parent`'s list shares its mount state, and a
    /// subtree that comes back is inserted with all of it marked dirty. A
    /// parked node elsewhere in the world does not disable the plans.
    ///
    /// Logical edges landed in an inherited writing context are derived from
    /// an ancestor too, but they do not escape: changing an ancestor's
    /// `writing-mode` or `direction` marks its whole subtree LAYOUT-dirty.
    ///
    /// Reporting false is always safe: it only costs the caller its fast path.
    pub(crate) fn children_layout_style_is_local(&self, parent: StableNodeId) -> bool {
        (self.overlays_a11y.overlay_host_nodes.is_empty() || self.overlay_host(parent).is_none())
            && (!self.has_visual_role(crate::VisualRole::MENU_SURFACE)
                || (!self
                    .widget_visual_ref(parent)
                    .is_some_and(|w| w.is(crate::VisualRole::MENU_SURFACE))
                    && !self.record(parent).hierarchy.parent.is_some_and(|grand| {
                        self.widget_visual_ref(grand)
                            .is_some_and(|w| w.is(crate::VisualRole::MENU_SURFACE))
                    })))
    }

    /// Whether `id` lays out with no box of its own: its style omits one, or
    /// it is parked, in an overlay branch that is not active, or an item of a
    /// closed menu. [`Self::effective_layout_style`] reports it hidden.
    pub(super) fn omits_layout_box(&self, id: StableNodeId) -> bool {
        self.record(id).resolved_layout.omits_box()
            || !self.presence_live(id)
            || !self.overlay_branch_active(id)
            || !self.menu_branch_open(id)
    }

    pub(super) fn effective_layout_style(
        &self,
        id: StableNodeId,
        record: &NodeRecord,
    ) -> Arc<nana_ui_core::LayoutStyle> {
        let mut style = Arc::clone(&record.resolved_layout);
        if self.omits_layout_box(id) {
            Arc::make_mut(&mut style).hidden = true;
            return style;
        }
        // A box that inherits its writing mode or direction resolved its
        // logical edges against its own declarations; land them against the
        // context it actually lays out in. The context comparison goes first:
        // it reads the record and two style fields, where the logical edges
        // sit on three other cache lines of a 4.8 KB style.
        let writing = record_writing(record);
        if writing != style.writing_context() && style.has_logical_box_edges() {
            Arc::make_mut(&mut style).resolve_logical_box_edges_in(writing);
        }
        if self.lone_list_trailing(id, &style) {
            Arc::make_mut(&mut style).justify_content = nana_ui_core::JustifySpec::End;
        }
        if let Some(overlay) = self.parent_triggered_overlay(id) {
            apply_triggered_overlay(Arc::make_mut(&mut style), overlay);
            self.set_menu_scroll_radius(id, overlay.padding, &mut style);
        }
        self.apply_menu_scroll_gap(id, &mut style);
        if self.groups_action_menu_items(id, &style) {
            // A keyed list or a conditional block of commands (directly under
            // the menu or moved into its internal scroll container): its items
            // are spaced as the menu spaces its own.
            let menu_theme = self.node_theme(id);
            let item_gap = menu_theme
                .spacing()
                .resolve(menu_theme.recipes().menu().item_gap);
            Arc::make_mut(&mut style).gap = Some(LengthSpec::Px(item_gap));
        }
        style
    }

    /// Whether `id` is a list row that spreads its leading and trailing
    /// slots to its two ends while the leading slot (and a content slot)
    /// lays out no box. The row then lays out as one with no leading slot:
    /// its trailing slot stays at the end rather than becoming the only item
    /// `SpaceBetween` puts at the start (#333). A slot's visibility is its
    /// own style, so the row's projection cannot see it change.
    pub(super) fn lone_list_trailing(
        &self,
        id: StableNodeId,
        style: &nana_ui_core::LayoutStyle,
    ) -> bool {
        if style.justify_content != nana_ui_core::JustifySpec::SpaceBetween {
            return false;
        }
        let Some((leading, content)) = self
            .widget_visual_ref(id)
            .and_then(crate::WidgetVisualHandle::lone_trailing_slots)
        else {
            return false;
        };
        let no_box = |slot: StableNodeId| !self.contains(slot) || self.omits_layout_box(slot);
        no_box(leading) && content.is_none_or(no_box)
    }

    /// Whether `id`, a child of an open action menu (or its internal scroll
    /// container), is a plain column that holds menu items rather than an item
    /// of its own.
    pub(super) fn groups_action_menu_items(
        &self,
        id: StableNodeId,
        style: &nana_ui_core::LayoutStyle,
    ) -> bool {
        if self.widget_visual_ref(id).is_some()
            || !matches!(style.direction, Some(nana_ui_core::FlexDirection::Column))
        {
            return false;
        }
        let Some(parent) = self.record(id).hierarchy.parent else {
            return false;
        };
        if self
            .widget_visual_ref(parent)
            .is_some_and(crate::WidgetVisualHandle::is_open_action_menu)
        {
            return true;
        }
        self.record(parent).resolved_layout.overflow_y.scrolls()
            && self.parent_triggered_overlay(parent).is_some()
            && self.record(parent).hierarchy.parent.is_some_and(|menu| {
                self.widget_visual_ref(menu)
                    .is_some_and(crate::WidgetVisualHandle::is_open_action_menu)
            })
    }

    pub(super) fn set_menu_scroll_radius(
        &self,
        id: StableNodeId,
        padding: f32,
        layout: &mut Arc<nana_ui_core::LayoutStyle>,
    ) {
        if !layout.overflow_y.scrolls() || layout.border_radius.is_some() {
            return;
        }
        let menu_theme = self.node_theme(id);
        let surface_radius = menu_theme
            .recipes()
            .menu()
            .surface_radius
            .resolve(self.theme_metrics());
        Arc::make_mut(layout).border_radius = Some((surface_radius - padding).max(0.0));
    }

    pub(super) fn apply_menu_scroll_gap(
        &self,
        id: StableNodeId,
        layout: &mut Arc<nana_ui_core::LayoutStyle>,
    ) {
        if !self.has_visual_role(crate::VisualRole::MENU_SURFACE) || !layout.overflow_y.scrolls() {
            return;
        }
        let Some(parent) = self.record(id).hierarchy.parent else {
            return;
        };
        if !self.nodes.contains(parent) {
            return;
        }
        let Some(menu_visual) = self.widget_visual_as::<crate::MenuSurfaceVisual>(parent) else {
            return;
        };
        if !menu_visual.open {
            return;
        }
        if layout.gap.is_none()
            && !matches!(layout.direction, Some(nana_ui_core::FlexDirection::Row))
        {
            let menu_theme = self.node_theme(id);
            let gap = if menu_visual.kind == crate::MenuSurfaceKind::ActionMenu {
                menu_theme
                    .spacing()
                    .resolve(menu_theme.recipes().menu().item_gap)
            } else {
                menu_theme.spacing().xxs
            };
            Arc::make_mut(layout).gap = Some(LengthSpec::Px(gap));
        }
        if menu_visual.overlay.is_none() && layout.border_radius.is_none() {
            let menu_theme = self.node_theme(parent);
            let padding = self
                .node_style(parent)
                .and_then(|style| style.layout.padding.or(style.layout.padding_top))
                .and_then(|spec| {
                    spec.resolve_with(
                        None,
                        self.document_viewport_of(parent)
                            .and_then(crate::LayoutViewport::lengths),
                    )
                })
                .unwrap_or_else(|| {
                    menu_theme
                        .spacing()
                        .resolve(menu_theme.recipes().menu().surface_padding)
                });
            self.set_menu_scroll_radius(id, padding, layout);
        }
    }

    /// The content of an open triggered menu (Popover, ActionMenu,
    /// HoverCard) as layout, hit testing and paint all see it: a
    /// viewport-fixed surface above the page. Extraction reads the resolved
    /// style, so it folds this in the same way `effective_layout_style` does.
    pub(super) fn triggered_overlay_layout(
        &self,
        id: StableNodeId,
        layout: &mut Arc<nana_ui_core::LayoutStyle>,
    ) {
        self.apply_menu_scroll_gap(id, layout);
        // Open triggered menus count among the z-index nodes; with none of
        // those there is no overlay content to find.
        if self.invalidation.z_index_nodes == 0 {
            return;
        }
        if let Some(overlay) = self.parent_triggered_overlay(id) {
            apply_triggered_overlay(Arc::make_mut(layout), overlay);
            self.set_menu_scroll_radius(id, overlay.padding, layout);
        }
    }

    pub(super) fn parent_triggered_overlay(
        &self,
        id: StableNodeId,
    ) -> Option<crate::TriggeredMenuOverlay> {
        let parent = self.record(id).hierarchy.parent?;
        let overlay = self
            .widget_visual_ref(parent)
            .and_then(|v| v.triggered_menu_overlay(true))?;
        (overlay.trigger_content != Some(id)).then_some(overlay)
    }

    /// The menus of `document` whose surface hangs off their trigger now.
    pub(crate) fn open_triggered_menus(
        &self,
        document: DocumentId,
    ) -> impl Iterator<Item = StableNodeId> + '_ {
        let open = self.overlays_a11y.triggered_overlays.iter().copied();
        open.filter(move |id| self.document_of(*id) == Some(document) && self.is_mounted(*id))
    }

    pub(crate) fn parent_triggered_overlay_id(&self, id: StableNodeId) -> Option<StableNodeId> {
        if self.overlays_a11y.triggered_overlays.is_empty() {
            return None;
        }
        let parent = self.record(id).hierarchy.parent?;
        let overlay = self
            .widget_visual_ref(parent)
            .and_then(|v| v.triggered_menu_overlay(true))?;
        (overlay.trigger_content != Some(id)).then_some(parent)
    }

    /// Whether `id` hangs from the viewport rather than sitting in its
    /// ancestors: a viewport-fixed box, an item an open triggered menu
    /// places, or that menu itself where `at` is on the surface it hangs
    /// (elsewhere the menu's box is its in-flow trigger). The clips, scroll
    /// and scrollbars of its ancestors do not reach it.
    pub(crate) fn hangs_from_viewport(&self, id: StableNodeId, at: Option<(f32, f32)>) -> bool {
        if !self.nodes.contains(id) {
            return false;
        }
        self.node_style(id)
            .is_some_and(|style| style.layout.position == PositionSpec::Fixed)
            || self.parent_triggered_overlay_id(id).is_some()
            || at.is_some_and(|(x, y)| {
                self.overlays_a11y.triggered_overlays.contains(&id)
                    && self.hanging_surface_contains(id, x, y)
            })
    }

    pub(crate) fn resolve_overlay_mount(
        &self,
        id: StableNodeId,
        mount: nana_ui_core::OverlayMount,
    ) -> crate::VisualParent {
        match mount {
            nana_ui_core::OverlayMount::TopLayer => crate::VisualParent::TopLayer,
            nana_ui_core::OverlayMount::NearestModal => {
                let mut cursor = self.record(id).hierarchy.parent;
                while let Some(ancestor) = cursor {
                    if self
                        .widget_visual_ref(ancestor)
                        .is_some_and(|w| w.is(crate::VisualRole::MODAL_FRAME))
                    {
                        return crate::VisualParent::Modal(ancestor);
                    }
                    cursor = self
                        .nodes
                        .get(ancestor)
                        .and_then(|record| record.hierarchy.parent);
                }
                crate::VisualParent::Root
            }
            nana_ui_core::OverlayMount::Inline => {
                if let Some(menu_id) = self.parent_triggered_overlay_id(id) {
                    crate::VisualParent::Overlay(menu_id)
                } else if let Some(parent) = self.record(id).hierarchy.parent {
                    crate::VisualParent::Node(parent)
                } else {
                    crate::VisualParent::Root
                }
            }
        }
    }

    pub(crate) fn flex_row_main_gap(&self, id: StableNodeId, width: f32, height: f32) -> f32 {
        self.nodes.get(id).map_or(0.0, |node| {
            node.resolved_layout.main_gap_against(
                nana_ui_core::FlexDirection::Row,
                nana_ui_core::ParentBox::from_viewport(width, height),
            )
        })
    }
}
