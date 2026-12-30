//! Documents, parents and children: linking, numbering, mounting and retiring subtrees.

use super::*;

impl UiWorld {
    /// Whether a live retained root currently belongs to this document.
    /// Host service requests use this as the document lifetime authority.
    pub fn has_document(&self, document: DocumentId) -> bool {
        self.tree
            .live_document_roots
            .get(&document)
            .is_some_and(|roots| !roots.is_empty())
    }

    pub(crate) fn has_document_roots(&self, document: DocumentId) -> bool {
        self.has_document(document)
    }

    pub(crate) fn document_roots(&self, document: DocumentId) -> Vec<StableNodeId> {
        let mut roots = self
            .tree
            .live_document_roots
            .get(&document)
            .map(|set| set.iter().copied().collect::<Vec<_>>())
            .unwrap_or_default();
        roots.sort_unstable();
        roots
    }

    pub(super) fn refresh_root_membership(&mut self, id: StableNodeId) {
        if !self.nodes.contains(id) {
            return;
        }
        let node = self.record(id);
        let document = node.document;
        let parent = node.hierarchy.parent;
        let live_root = parent.is_none() && self.presence_live(id);
        let moved = if live_root {
            self.tree
                .live_document_roots
                .entry(document)
                .or_default()
                .insert(id)
        } else {
            self.remove_document_root(document, id)
        };
        // A window's right-to-left locale sits on its roots.
        if moved && self.locale_sets_direction() {
            self.restyle(id, None);
        }
    }

    /// Returns whether `id` was one of `document`'s roots.
    pub(super) fn remove_document_root(&mut self, document: DocumentId, id: StableNodeId) -> bool {
        let Some(roots) = self.tree.live_document_roots.get_mut(&document) else {
            return false;
        };
        let removed = roots.remove(&id);
        if roots.is_empty() {
            self.tree.live_document_roots.remove(&document);
        }
        removed
    }

    pub fn document_order(&self, document: DocumentId) -> Vec<StableNodeId> {
        let roots = self.document_roots(document);
        let mut order = Vec::new();
        let mut stack = roots.into_iter().rev().collect::<Vec<_>>();
        while let Some(id) = stack.pop() {
            order.push(id);
            stack.extend(self.record(id).hierarchy.children.iter().rev().copied());
        }
        self.record_id_list_alloc(order.len());
        order
    }

    pub(super) fn hierarchy_mut(&mut self, id: StableNodeId) -> &mut Hierarchy {
        &mut self.record_mut(id).hierarchy
    }

    /// Number `parent`'s children again after an edit of its list that left
    /// the first `head` and the last `tail` of them alone.
    ///
    /// A child records its place counted from a number its parent keeps
    /// ([`Hierarchy::children_base`]), so the children an edit shifted as one
    /// block need not be written: moving the base renumbers all of them. The
    /// longer of the two sides the edit left alone keeps its numbers and the
    /// rest is written, so a row put first among 100,000 writes one number
    /// where it wrote 100,000, and an edit in the middle at most half.
    ///
    /// While a commit is being applied the numbering waits for its last
    /// mutation: a commit that moves many children of one parent (a list
    /// reversed, rows filled in between others) numbered the rest of the
    /// list after every one of them, and reversing 16,000 rows took 0.6 s.
    /// An index that is behind in the meantime is found out and scanned
    /// for ([`Self::child_index`]), so nothing reads a wrong one.
    pub(crate) fn renumber_children_between(
        &mut self,
        parent: StableNodeId,
        head: usize,
        tail: usize,
    ) {
        if let Some(later) = &mut self.tree.renumber_later {
            later
                .entry(parent)
                .and_modify(|kept| *kept = (kept.0.min(head), kept.1.min(tail)))
                .or_insert((head, tail));
            return;
        }
        self.renumber_children_now(parent, head, tail);
    }

    /// Numbers the children the commit just applied left behind.
    pub(crate) fn renumber_children_left(&mut self) {
        for (parent, (head, tail)) in self.tree.renumber_later.take().into_iter().flatten() {
            self.renumber_children_now(parent, head, tail);
        }
    }

    pub(super) fn renumber_children_now(&mut self, parent: StableNodeId, head: usize, tail: usize) {
        let Some((children, base)) = self.nodes.get(parent).map(|record| {
            (
                Arc::clone(&record.hierarchy.children),
                record.hierarchy.children_base,
            )
        }) else {
            return;
        };
        let head = head.min(children.len());
        let tail = tail.min(children.len() - head);
        let edited_end = children.len() - tail;
        // What the base has to be for the children after the edit to be
        // numbered as they already are.
        let tail_base = children[edited_end..]
            .first()
            .and_then(|first| self.nodes.get(*first))
            .map(|record| {
                record
                    .hierarchy
                    .index_in_parent
                    .wrapping_sub(child_number(edited_end))
            });
        let (base, written) = match tail_base {
            // The list is as long as it was: both sides keep their numbers.
            Some(tail_base) if head > 0 && tail_base == base => (base, head..edited_end),
            Some(tail_base) if tail > head => (tail_base, 0..edited_end),
            _ if head > 0 => (base, head..children.len()),
            _ => (0, 0..children.len()),
        };
        #[cfg(test)]
        {
            self.tree.child_list_steps += written.len() as u64;
            self.tree.children_numbered += written.len() as u64;
        }
        for index in written {
            if let Some(record) = self.nodes.get_mut(children[index]) {
                record.hierarchy.index_in_parent = base.wrapping_add(child_number(index));
            }
        }
        if let Some(record) = self.nodes.get_mut(parent) {
            record.hierarchy.children_base = base;
        }
    }

    /// Take `child` out of `parent`'s children and renumber the ones after
    /// it, unless a run of removals already did.
    pub(super) fn remove_child(&mut self, parent: StableNodeId, child: StableNodeId) {
        if !self.tree.unlinked_ahead.is_empty() && self.tree.unlinked_ahead.remove(&child) {
            return;
        }
        let Some(index) = self.child_index(parent, child) else {
            return;
        };
        self.link_block_extent_reads(parent, child, false);
        let hierarchy = self.hierarchy_mut(parent);
        Arc::make_mut(&mut hierarchy.children).remove(index);
        let after = hierarchy.children.len() - index;
        intern_empty_children(&mut hierarchy.children);
        #[cfg(test)]
        {
            self.tree.child_list_steps += after as u64;
        }
        self.renumber_children_between(parent, index, after);
    }

    pub(super) fn mark_subtree(&mut self, root: StableNodeId, bits: u16) {
        // Layout invalidation is a typed frontier seed. Keep the ordinary
        // dirty bit on the root only: the frontier expands its dependency
        // closure to descendants, while marking every descendant here would
        // synthesize broad Runtime/UNKNOWN seeds and defeat retained plans.
        let subtree_bits = bits & !DirtyMask::LAYOUT;
        let root_layout = bits & DirtyMask::LAYOUT;
        if self.record(root).hierarchy.children.is_empty() {
            // A leaf, as most nodes a build mounts are: no walk.
            let _ = self.mark(root, subtree_bits | root_layout);
            return;
        }
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let children = Arc::clone(&self.record(id).hierarchy.children);
            stack.extend(children.iter().rev().copied());
            let _ = self.mark(id, subtree_bits | if id == root { root_layout } else { 0 });
        }
    }

    pub(super) fn subtree_ids(&self, root: StableNodeId) -> Vec<StableNodeId> {
        // Most subtrees a build parks or mounts are one node: no walk.
        let children = &self.record(root).hierarchy.children;
        if children.is_empty() {
            return vec![root];
        }
        let mut ids = Vec::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            stack.extend(self.record(id).hierarchy.children.iter().rev().copied());
            ids.push(id);
        }
        ids
    }

    pub(super) fn set_subtree_mount_state(&mut self, root: StableNodeId, state: MountState) {
        if self.record(root).hierarchy.children.is_empty() {
            self.record_mut(root).mount = state;
        } else {
            for id in self.subtree_ids(root) {
                self.record_mut(id).mount = state;
            }
        }
        if state == MountState::Mounted {
            self.mark_subtree(root, DirtyMask::ALL);
        }
    }

    /// Gives `root` depth `depth` and its descendants theirs below it; see
    /// [`crate::store::NodeRecord::depth`]. Walks the subtree on the heap.
    pub(super) fn set_subtree_depth(&mut self, root: StableNodeId, depth: u16) {
        let record = self.record_mut(root);
        if record.hierarchy.children.is_empty() {
            record.depth = depth;
            return;
        }
        let mut open = vec![(root, depth)];
        while let Some((id, depth)) = open.pop() {
            let record = self.record_mut(id);
            if record.depth == depth && id != root {
                // Moved with the rest of its subtree before: already right.
                continue;
            }
            record.depth = depth;
            let below = depth.saturating_add(1);
            open.extend(
                record
                    .hierarchy
                    .children
                    .iter()
                    .map(|&child| (child, below)),
            );
        }
    }

    /// Levels from the root down to `id`, counting it.
    pub(super) fn node_depth(&self, id: StableNodeId) -> Option<usize> {
        let depth = usize::from(self.nodes.get(id)?.depth);
        #[cfg(test)]
        {
            // Every test checks the kept depth against the walk it replaces.
            let mut walked = 1;
            let mut cursor = self.nodes.get(id)?.hierarchy.parent;
            while let Some(ancestor) = cursor {
                walked += 1;
                cursor = self.nodes.get(ancestor)?.hierarchy.parent;
            }
            assert_eq!(depth, walked, "kept depth of {id:?} is stale");
        }
        Some(depth)
    }

    pub(super) fn unlink_from_parent(&mut self, id: StableNodeId) -> bool {
        let Some(parent) = self.record(id).hierarchy.parent else {
            return false;
        };
        // Removing a child changes the parent's flow and exported metrics even
        // when the removed subtree itself is no longer live. Keep the live
        // parent in the typed frontier so the retained layout cannot preserve
        // the old child placement.
        self.record_child_list_invalidation(parent);
        let framed_above = self.boxes_framed_above(id);
        self.remove_child(parent, id);
        self.hierarchy_mut(id).parent = None;
        self.reframe_boxes_left(id, framed_above);
        self.set_subtree_depth(id, 1);
        self.mark_ancestors(
            parent,
            DirtyMask::LAYOUT | DirtyMask::RENDER | DirtyMask::ACCESSIBILITY,
        );
        self.note_structural_change(parent);
        // A rule that read the parent, and localized text that read a scope
        // above it, read what is above them now.
        self.responsive_reparented(id);
        self.i18n_reparented(id, Some(parent));
        true
    }

    pub(super) fn leave_live_document(&mut self, root: StableNodeId) {
        if self.record(root).hierarchy.children.is_empty() {
            self.retire_subtree_from_document(std::slice::from_ref(&root));
        } else {
            let subtree = self.subtree_ids(root);
            self.retire_subtree_from_document(&subtree);
        }
        self.tree.detached.insert(root);
        if self.mount_state(root) == Some(MountState::Parked) {
            self.tree.detached_mounted.remove(&root);
        } else {
            self.tree.detached_mounted.insert(root);
        }
        self.sync_subtree_presence(root);
    }

    /// Take `subtree` out of what its document projects: the hit index, the
    /// scene and the accessibility tree.
    pub(super) fn withdraw_subtree_projections(&mut self, subtree: &[StableNodeId]) {
        for &id in subtree {
            let document = self.record(id).document;
            if let Some(index) = self.hit_index.hit_test_index.get_mut(&document) {
                retain_hit_tree(index, id);
            }
            self.invalidation.pending_render_removals.push(id);
            self.invalidation.pending_accessibility_removals.push(id);
        }
    }

    pub(super) fn retire_subtree_from_document(&mut self, subtree: &[StableNodeId]) {
        for &id in subtree {
            let document = self.record(id).document;
            if self.input.focused.get(&document) == Some(&id) {
                self.input.focused.remove(&document);
            }
            self.remove_ime(id);
        }
        self.withdraw_subtree_projections(subtree);

        // Pointer state and animations to release: none in a page being
        // built, whose every node parks once on creation.
        if !(self.input.pointer_captures.is_empty()
            && self.input.pointer_hover.is_empty()
            && self.input.pointer_press.is_empty()
            && self.motion.animations.is_empty())
        {
            self.release_pointers_and_animations_of(subtree);
        }

        for &id in subtree {
            self.remove_surface_presence(id);
            self.motion.hover_transitions.remove(&id);
            if self.overlay_host(id).is_some() {
                self.write_overlay_host(id, Some(OverlayHostState::default()));
            }
        }
        self.clear_overlay_references_for(subtree);
        // Sorted and deduplicated once, when system work takes them: doing
        // it here, once per removed subtree, made dropping n rows O(n² log n).
    }

    /// Release the pointer captures, hovers and presses on `subtree`'s
    /// nodes and cancel their non-overlay animations.
    pub(super) fn release_pointers_and_animations_of(&mut self, subtree: &[StableNodeId]) {
        let parked = subtree.iter().copied().collect::<HashSet<_>>();
        let released = self
            .input
            .pointer_captures
            .iter()
            .filter_map(|(&(document, pointer_id), &target)| {
                parked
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
        self.input
            .pointer_hover
            .retain(|_, target| !parked.contains(target));
        self.input
            .pointer_press
            .retain(|_, target| !parked.contains(target));
        self.drop_non_overlay_animations_for_parked(&parked);
    }
}
