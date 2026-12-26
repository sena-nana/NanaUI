//! Which nodes are live, inert or reachable by a pointer, and what lets go of the rest.

use super::*;

impl UiWorld {
    pub(super) fn live_input_target_count(&self) -> usize {
        let mut ids = HashSet::new();
        ids.extend(self.input.focused.values().copied());
        ids.extend(self.input.pointer_hover.values().copied());
        ids.extend(self.input.pointer_press.values().copied());
        ids.extend(self.input.pointer_captures.values().copied());
        ids.len()
    }

    pub(crate) fn presence_live(&self, id: StableNodeId) -> bool {
        // One query: a memo made for it would remember nothing past it, so
        // walk without one rather than fill and drop a table per call.
        self.is_mounted(id)
            && (self.tree.detached_mounted.is_empty() || self.presence_live_walk(id))
    }

    pub(super) fn presence_live_memo(&self, id: StableNodeId, memo: &mut AncestorMemo) -> bool {
        if !self.is_mounted(id) {
            return false;
        }
        // Every detached root is parked, and a mounted node cannot sit under
        // a parked one: nothing to walk.
        if self.tree.detached_mounted.is_empty() {
            debug_assert!(
                self.presence_live_walk(id),
                "{id:?} sits under a detached root"
            );
            return true;
        }
        memo.chain.clear();
        let mut current = Some(id);
        let mut live = true;
        while let Some(node) = current {
            if let Some(&known) = memo.live.get(&node) {
                live = known;
                break;
            }
            memo.chain.push(node);
            if self.tree.detached.contains(&node) {
                live = false;
                break;
            }
            current = self.parent_id(node);
        }
        for node in memo.chain.drain(..) {
            memo.live.insert(node, live);
        }
        live
    }

    /// `presence_live` by the ancestor walk alone.
    pub(super) fn presence_live_walk(&self, id: StableNodeId) -> bool {
        let mut current = Some(id);
        while let Some(node) = current {
            if self.tree.detached.contains(&node) {
                return false;
            }
            current = self.parent_id(node);
        }
        true
    }

    pub(super) fn presence_flags_of(&self, id: StableNodeId) -> PresenceFlags {
        let widget_visual = self.widget_visual_ref(id);
        let record = self.nodes.get(id);
        debug_assert!(
            record.is_none_or(|record| record.style_depends_on_viewport
                == style_depends_on_viewport(&record.resolved_layout)),
            "{id:?}'s cached viewport dependency went stale"
        );
        let triggered = widget_visual.is_some_and(|w| w.triggered_menu_overlay(true).is_some());
        let mut visual_roles = widget_visual.map_or(crate::VisualRole::NONE, |w| w.role());
        if widget_visual.is_some_and(|w| w.lone_trailing_slots().is_some()) {
            visual_roles = visual_roles.union(crate::VisualRole::LONE_TRAILING_SLOTS);
        }
        PresenceFlags {
            visual_roles,
            clip: widget_visual.is_some_and(|w| {
                w.is(crate::VisualRole::CLIPS_DESCENDANTS) || w.is(crate::VisualRole::MODAL_FRAME)
            }),
            z_index: record.is_some_and(|record| record.resolved_layout.z_index.is_some())
                || triggered,
            inert: record.is_some_and(|record| record.style.layout.inert),
            triggered,
            select_menu: widget_visual.is_some_and(|w| w.is(crate::VisualRole::MENU_ROOM)),
            viewport: record.is_some_and(|record| record.style_depends_on_viewport),
        }
    }

    pub(super) fn apply_presence_flags(&mut self, id: Option<StableNodeId>, next: PresenceFlags) {
        let previous = id
            .and_then(|id| self.tree.presence_flags.get(&id).copied())
            .unwrap_or(PresenceFlags::NONE);
        if previous == next {
            return;
        }
        let prev_bits = previous.visual_roles.bits();
        let next_bits = next.visual_roles.bits();
        let mut diff = prev_bits ^ next_bits;
        while diff != 0 {
            let bit = diff.trailing_zeros() as usize;
            diff &= diff - 1;
            let mask = 1u32 << bit;
            bump_presence(
                &mut self.invalidation.visual_role_counts[bit],
                (prev_bits & mask) != 0,
                (next_bits & mask) != 0,
            );
        }
        bump_presence(
            &mut self.invalidation.clip_visuals,
            previous.clip,
            next.clip,
        );
        self.note_z_index_presence(previous.z_index, next.z_index);
        bump_presence(
            &mut self.invalidation.inert_nodes,
            previous.inert,
            next.inert,
        );
        bump_presence(
            &mut self.invalidation.viewport_basis_nodes,
            previous.viewport,
            next.viewport,
        );
        if let Some(id) = id
            && let Some(document) = self.document_of(id)
        {
            if next.viewport {
                self.invalidation
                    .viewport_basis
                    .entry(document)
                    .or_default()
                    .insert(id);
            } else if let Some(ids) = self.invalidation.viewport_basis.get_mut(&document) {
                ids.remove(&id);
                if ids.is_empty() {
                    self.invalidation.viewport_basis.remove(&document);
                }
            }
        }
        if let Some(id) = id
            && previous.triggered != next.triggered
        {
            if next.triggered {
                self.overlays_a11y.triggered_overlays.insert(id);
            } else {
                self.overlays_a11y.triggered_overlays.remove(&id);
            }
        }
        if let Some(id) = id
            && previous.select_menu != next.select_menu
        {
            if next.select_menu {
                self.overlays_a11y.select_menus.insert(id);
            } else {
                self.overlays_a11y.select_menus.remove(&id);
            }
        }
        if let Some(id) = id {
            if next == PresenceFlags::NONE {
                self.tree.presence_flags.remove(&id);
            } else {
                self.tree.presence_flags.insert(id, next);
            }
        }
    }

    pub(super) fn sync_node_presence(&mut self, id: StableNodeId) {
        if !self.nodes.contains(id) {
            return;
        }
        let next = if self.presence_live(id) {
            self.presence_flags_of(id)
        } else {
            PresenceFlags::NONE
        };
        self.apply_presence_flags(Some(id), next);
    }

    pub(super) fn sync_subtree_presence(&mut self, root: StableNodeId) {
        for id in self.subtree_ids(root) {
            self.sync_node_presence(id);
        }
    }

    /// Whether `id` or one of its ancestors is
    /// [`nana_ui_core::LayoutStyle::inert`], read from the styles as they
    /// are now rather than the last resolved ones, so a commit that made a
    /// subtree inert keeps the pointer and focus out of it before the next
    /// frame resolves it.
    pub fn is_inert(&self, id: StableNodeId) -> bool {
        if self.invalidation.inert_nodes == 0 {
            return false;
        }
        let mut current = Some(id);
        while let Some(node) = current {
            let Some(record) = self.nodes.get(node) else {
                return false;
            };
            if record.style.layout.inert {
                return true;
            }
            current = record.hierarchy.parent;
        }
        false
    }

    /// A commit made `root`'s subtree inert. What it held of the pointer
    /// and the focus is let go now, not at the next frame: the focus and
    /// its composition, pointer captures, hovers and presses, and the hit
    /// entries the index keeps until it is built again. Animations keep
    /// running: an inert subtree still paints.
    pub(super) fn release_inert_subtree(&mut self, root: StableNodeId) {
        let subtree = self.subtree_ids(root);
        let document = self.record(root).document;
        if let Some(focused) = self.input.focused.get(&document).copied()
            && subtree.contains(&focused)
        {
            self.input.focused.remove(&document);
            self.release_focus(focused);
            self.input.focus_counters.focus_changes += 1;
        }
        let inside = subtree.iter().copied().collect::<HashSet<_>>();
        let released = self
            .input
            .pointer_captures
            .iter()
            .filter_map(|(&(document, pointer_id), &target)| {
                inside
                    .contains(&target)
                    .then_some((document, pointer_id, target))
            })
            .collect::<Vec<_>>();
        for (document, pointer_id, target) in released {
            self.input.pointer_captures.remove(&(document, pointer_id));
            self.input
                .pending_pointer_capture_changes
                .push(PointerCaptureChange {
                    pointer_id,
                    target,
                    captured: false,
                });
        }
        let mut cleared = Vec::new();
        for (_, target) in self
            .input
            .pointer_hover
            .iter()
            .chain(self.input.pointer_press.iter())
        {
            if inside.contains(target) && !cleared.contains(target) {
                cleared.push(*target);
            }
        }
        self.input
            .pointer_hover
            .retain(|_, target| !inside.contains(target));
        self.input
            .pointer_press
            .retain(|_, target| !inside.contains(target));
        if !cleared.is_empty() {
            self.invalidation.generation = self.invalidation.generation.wrapping_add(1);
            for id in cleared {
                self.mark_interaction_style(id);
            }
        }
        self.withdraw_inert_hits(root);
    }

    pub(super) fn clear_hover_for_pointer_events_none(&mut self, root: StableNodeId) {
        let mut stack = vec![root];
        let mut cleared = Vec::new();
        while let Some(id) = stack.pop() {
            if !self.used_pointer_events(id).hittable() {
                let had_hover = self
                    .input
                    .pointer_hover
                    .values()
                    .any(|target| target == &id);
                let had_press = self
                    .input
                    .pointer_press
                    .values()
                    .any(|target| target == &id);
                self.input.pointer_hover.retain(|_, target| target != &id);
                self.input.pointer_press.retain(|_, target| target != &id);
                if had_hover || had_press {
                    cleared.push(id);
                }
            }
            stack.extend(self.record(id).hierarchy.children.iter().copied());
        }
        if !cleared.is_empty() {
            self.invalidation.generation = self.invalidation.generation.wrapping_add(1);
            for id in cleared {
                self.mark_interaction_style(id);
            }
        }
    }

    /// What a node that just lost focus needs: its composition cancelled and
    /// its focused state and style redrawn.
    pub(super) fn release_focus(&mut self, old: StableNodeId) {
        self.remove_ime(old);
        self.mark(old, DirtyMask::STATE);
        if !self.record(old).style.interaction.focused.is_empty() {
            if self.record(old).hierarchy.children.is_empty() {
                self.mark(old, DirtyMask::STYLE | DirtyMask::RENDER);
            } else {
                self.mark_subtree(old, DirtyMask::STYLE | DirtyMask::RENDER);
            }
        }
        self.mark_focus_changed(old);
    }

    /// Focus left the editor, or it is going away: an unfinished composition
    /// is cancelled and an attached IME detached. The editor presentation was
    /// built with the preedit spliced in, so it is re-derived rather than left
    /// drawing text that is no longer there.
    pub(super) fn remove_ime(&mut self, id: StableNodeId) {
        let Some(editor) = self.nodes.editor_mut(id) else {
            return;
        };
        if editor.ime().is_none() {
            return;
        }
        editor.session.blur();
        editor.empty_preedit = None;
        let _ = editor.session.take_work();
        self.text.pending_edit_work.composition_updates += 1;
        self.nodes
            .invalidate_text(id, crate::text_node::TextDirty::EDIT_STATE);
        self.mark(id, DirtyMask::TEXT | DirtyMask::RENDER);
    }

    pub(super) fn clear_overlay_references(&mut self, removed: StableNodeId) {
        self.clear_overlay_references_for(&[removed]);
    }

    /// Drop references through the reverse index; unrelated hosts are untouched.
    pub(super) fn clear_overlay_references_for(&mut self, removed: &[StableNodeId]) {
        if self.overlays_a11y.overlay_host_nodes.is_empty() || removed.is_empty() {
            return;
        }
        let removed = removed.iter().copied().collect::<HashSet<_>>();
        let hosts = removed
            .iter()
            .filter_map(|id| self.overlays_a11y.overlay_dependents.get(id))
            .flatten()
            .copied()
            .collect::<HashSet<_>>();
        // The overlays closing here: usually the removed root alone.
        let closing = hosts
            .iter()
            .filter(|host| !removed.contains(host))
            .filter_map(|host| self.nodes.overlay_host(*host)?.active)
            .filter(|active| removed.contains(active))
            .collect::<Vec<_>>();
        // Overlays opened from inside it, hosted elsewhere (a dropdown's
        // listbox hosted outside the popover it opened from), and those
        // opened from inside them in turn: focus in any of them belongs to
        // the closing overlay too. The openers are still in the tree here: a
        // despawn takes the root first, and parking keeps the nodes.
        let mut opened_from_closing = Vec::new();
        if !closing.is_empty() {
            let open = self
                .overlays_a11y
                .overlay_host_nodes
                .iter()
                .filter(|host| !removed.contains(host))
                .filter_map(|host| self.nodes.overlay_host(*host))
                .filter_map(|state| {
                    let active = state.active.filter(|active| !removed.contains(active))?;
                    Some((active, state.restore_focus?))
                })
                .collect::<Vec<_>>();
            let mut frontier = closing;
            while let Some(parent) = frontier.pop() {
                for &(active, opener) in &open {
                    if opened_from_closing.contains(&active) {
                        continue;
                    }
                    // Inside the overlay it was opened from; one elsewhere in
                    // the removal (a parked subtree) is unrelated.
                    if self.contains(opener) && self.is_descendant_or_self(opener, parent) {
                        opened_from_closing.push(active);
                        frontier.push(active);
                    }
                }
            }
        }
        // A host inside `removed` goes with it and is skipped.
        let updates = hosts
            .into_iter()
            .filter_map(|host| {
                (!removed.contains(&host))
                    .then(|| self.nodes.overlay_host(host).copied())
                    .flatten()
                    .and_then(|mut state| {
                        let previous = state;
                        let closed = state.active.filter(|active| removed.contains(active));
                        let restore_focus = closed.zip(state.restore_focus);
                        if closed.is_some() {
                            state.active = None;
                            state.restore_focus = None;
                        }
                        if state
                            .restore_focus
                            .is_some_and(|target| removed.contains(&target))
                        {
                            state.restore_focus = None;
                        }
                        (state != previous).then_some((host, state, restore_focus))
                    })
            })
            .collect::<Vec<_>>();
        for (host, state, restore_focus) in updates {
            self.write_overlay_host(host, Some(state));
            self.mark(host, DirtyMask::ACCESSIBILITY);
            let document = self.record(host).document;
            let Some((overlay, restore_focus)) = restore_focus else {
                continue;
            };
            // Focus goes back unless the user moved it to another node, which
            // keeps it, with whatever composition it has going. It is still
            // on the overlay or inside it when a despawn removes the root
            // first, or in an overlay opened from it. An active modal above
            // still keeps it where it is (checked below). A document with no focus gets the opener back too: the
            // removal may have dropped it, or the framework may have (a
            // disabled or hidden editor), and a keyboard or screen-reader user
            // left with nothing focused is worse off than one whose cleared
            // focus comes back to the control that opened the overlay.
            let focused = self.input.focused.get(&document).copied();
            let focus_left = focused.is_none_or(|focused| {
                removed.contains(&focused)
                    || !self.contains(focused)
                    || self.is_descendant_or_self(focused, overlay)
                    || opened_from_closing
                        .iter()
                        .any(|nested| self.is_descendant_or_self(focused, *nested))
            });
            if focus_left
                && self.contains(restore_focus)
                && self.is_mounted(restore_focus)
                && self.record(restore_focus).document == document
                && self.focus_policy(restore_focus).allows_programmatic()
                && self.record(restore_focus).resolved.0.visible
                && !self.is_inert(restore_focus)
                && self.active_modal_allows_focus_now(document, restore_focus)
            {
                // The node focus leaves, if it is still here, loses it as a
                // RequestFocus would take it: composition ended, style redrawn.
                if let Some(old) =
                    focused.filter(|old| *old != restore_focus && self.contains(*old))
                {
                    self.release_focus(old);
                }
                self.input.focused.insert(document, restore_focus);
                self.input.focus_counters.focus_changes += 1;
                self.mark_focus_changed(restore_focus);
            }
        }
    }

    pub(super) fn active_modal_allows_focus_now(
        &self,
        document: DocumentId,
        target: StableNodeId,
    ) -> bool {
        let order = self.document_order(document);
        let top = order
            .iter()
            .enumerate()
            .filter_map(|(host_order, host)| {
                let state = self.overlay_host(*host)?;
                let active = state.active?;
                let node = self.node(active)?;
                if node.parent != Some(*host)
                    || self.surface_closed(active)
                    || !self.is_overlay_reachable(active)
                    || !self
                        .accessibility(active)
                        .is_some_and(|accessibility| accessibility.modal)
                {
                    return None;
                }
                let z = self
                    .node_style(active)
                    .and_then(|style| style.layout.z_index)
                    .unwrap_or_default();
                let active_order = order
                    .iter()
                    .position(|candidate| *candidate == active)
                    .unwrap_or(host_order);
                Some((z, active_order, active))
            })
            .max_by_key(|(z, active_order, _)| (*z, *active_order));
        top.is_none_or(|(_, _, active)| self.has_ancestor_now(target, active))
    }

    pub(super) fn has_ancestor_now(&self, mut id: StableNodeId, candidate: StableNodeId) -> bool {
        let mut visited = HashSet::new();
        loop {
            if id == candidate {
                return true;
            }
            if !visited.insert(id) {
                return false;
            }
            let Some(parent) = self.parent_id(id) else {
                return false;
            };
            id = parent;
        }
    }

    pub(super) fn overlay_branch_active(&self, id: StableNodeId) -> bool {
        if self.overlays_a11y.overlay_host_nodes.is_empty() {
            return true;
        }
        let Some(parent) = self.record(id).hierarchy.parent else {
            return true;
        };
        self.overlay_host(parent)
            .is_none_or(|state| state.active == Some(id))
            || self.is_tooltip_anchor(id)
    }

    /// Whether `id` is what the framework hangs a tooltip under. It is there
    /// for the target itself: neither one of the overlays an overlay host
    /// shows one of, nor among what a closed menu keeps out of the frame.
    pub(in crate::world) fn is_tooltip_anchor(&self, id: StableNodeId) -> bool {
        self.element_tag(id) == Some(crate::framework::TOOLTIP_ANCHOR_TAG)
    }

    /// A closed menu keeps its items in the tree but out of the frame. They
    /// would otherwise stretch the in-flow trigger they hang under.
    pub(super) fn menu_branch_open(&self, id: StableNodeId) -> bool {
        if !self.has_visual_role(crate::VisualRole::MENU_SURFACE) {
            return true;
        }
        let mut child = id;
        for hop in 0..3 {
            let Some(parent) = self.record(child).hierarchy.parent else {
                return true;
            };
            if !self.nodes.contains(parent) {
                return true;
            }
            if let Some(visual) = self.widget_visual_ref(parent) {
                if visual.closed_hides(child) && !self.is_tooltip_anchor(child) {
                    return false;
                }
                if self.record(parent).resolved_layout.overflow_y.scrolls() {
                    child = parent;
                    continue;
                }
                return true;
            }
            if hop == 0 {
                child = parent;
                continue;
            }
            return true;
        }
        true
    }
}

/// Whether a new viewport moves the box or what it paints.
pub(super) fn style_depends_on_viewport(style: &nana_ui_core::LayoutStyle) -> bool {
    style.depends_on_viewport() || style.transform_viewport_axes().any()
}
