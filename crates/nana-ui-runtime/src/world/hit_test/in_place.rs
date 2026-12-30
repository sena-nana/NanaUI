//! Rebuilding moved entries in place, and the scoped rebuild that chooses
//! between that and a patch.

use super::*;
use crate::world::page_origins::DIRECT_DEPTH;

impl UiWorld {
    /// Apply exact origin-only runs to already-proven plain hit entries.
    /// Returns the members handled here so the caller can omit them from the
    /// generic dirty rebuild. `origin_only` is ascending and duplicate-free:
    /// the frame's move-only evidence, which the member checks binary-search.
    #[doc(hidden)]
    pub fn apply_hit_origin_runs(
        &mut self,
        document: DocumentId,
        runs: &[nana_ui_scene_ir::ExtractedMoveRun],
        origin_only: &[StableNodeId],
    ) -> Vec<StableNodeId> {
        struct Batch<'a> {
            run: &'a nana_ui_scene_ir::ExtractedMoveRun,
            deltas: Vec<[f32; 2]>,
        }
        let mut conflicting = std::collections::HashSet::<u64>::new();
        if runs.len() > 1 {
            let mut members_by_id =
                std::collections::HashMap::<u64, std::sync::Arc<[StableNodeId]>>::new();
            let mut owner = std::collections::HashMap::<StableNodeId, u64>::new();
            for run in runs {
                if let Some(previous) = members_by_id.get(&run.id) {
                    if *previous != run.members {
                        conflicting.insert(run.id);
                    }
                } else {
                    members_by_id.insert(run.id, std::sync::Arc::clone(&run.members));
                }
                for &member in run.members.iter() {
                    if let Some(&previous) = owner.get(&member)
                        && previous != run.id
                    {
                        conflicting.insert(previous);
                        conflicting.insert(run.id);
                    } else {
                        owner.insert(member, run.id);
                    }
                }
            }
        }
        let mut batches: Vec<Batch<'_>> = Vec::new();
        for run in runs {
            if conflicting.contains(&run.id) {
                continue;
            }
            if let Some(batch) = batches
                .iter_mut()
                .find(|batch| batch.run.id == run.id && batch.run.members == run.members)
            {
                batch.deltas.push(run.delta);
            } else {
                batches.push(Batch {
                    run,
                    deltas: vec![run.delta],
                });
            }
        }
        let apply_deltas = |mut origin: [f32; 2], deltas: &[[f32; 2]]| {
            for &delta in deltas {
                origin[0] += delta[0];
                origin[1] += delta[1];
            }
            origin
        };
        let mut handled = Vec::new();
        for batch in batches {
            let run = batch.run;
            if run.members.len() < 4 || !members_all_in_origin_only(&run.members, origin_only) {
                continue;
            }
            let known = self
                .hit_index
                .hit_test_index
                .get(&document)
                .and_then(|index| index.origin_runs.get(&run.id))
                .is_some_and(|held| held.members == run.members);
            if !known {
                let mut parent = None;
                let mut valid = true;
                let Some(index) = self.hit_index.hit_test_index.get(&document) else {
                    continue;
                };
                let mut seen = crate::NodeSet::default();
                for &member in run.members.iter() {
                    if !seen.insert(member) {
                        valid = false;
                        break;
                    }
                    let Some(hit) = index.entries.get(&member) else {
                        valid = false;
                        break;
                    };
                    let Some(current) = self.plain_hit_origin_of(member, hit) else {
                        valid = false;
                        break;
                    };
                    let expected = apply_deltas(hit.entry.origin, &batch.deltas);
                    let Some(hit_parent) = hit.parent else {
                        valid = false;
                        break;
                    };
                    if expected.map(f32::to_bits) != current.map(f32::to_bits)
                        || parent.is_some_and(|parent| parent != hit_parent)
                    {
                        valid = false;
                        break;
                    }
                    parent = Some(hit_parent);
                }
                let Some(_parent) = parent.filter(|_| valid) else {
                    if let Some(index) = self.hit_index.hit_test_index.get_mut(&document) {
                        index.remove_origin_run(run.id);
                    }
                    continue;
                };
                let Some(index) = self.hit_index.hit_test_index.get_mut(&document) else {
                    continue;
                };
                index.origin_runs.insert(
                    run.id,
                    HitOriginRun {
                        members: std::sync::Arc::clone(&run.members),
                    },
                );
            }
            let Some(index) = self.hit_index.hit_test_index.get_mut(&document) else {
                continue;
            };
            if run
                .members
                .iter()
                .any(|member| !index.entries.contains_key(member))
            {
                index.remove_origin_run(run.id);
                continue;
            }
            for &member in run.members.iter() {
                let hit = index.entries.get_mut(&member).expect("checked members");
                hit.entry.origin = apply_deltas(hit.entry.origin, &batch.deltas);
                hit.origin_run = Some(run.id);
            }
            index.refresh_shifted_bounds(&run.members);
            handled.extend(run.members.iter().copied());
        }
        if !handled.is_empty() {
            if !handled.is_sorted() {
                handled.sort_unstable();
            }
            handled.dedup();
            self.bump_last_counters(|counters| {
                counters.hit_test_entries_moved = counters
                    .hit_test_entries_moved
                    .saturating_add(handled.len());
            });
        }
        handled
    }

    /// Forget cached run eligibility when ordinary hit work touched one of
    /// its members. Structural changes clear runs at the patch site.
    #[doc(hidden)]
    pub fn prune_hit_origin_runs(&mut self, document: DocumentId, dirty: &[StableNodeId]) {
        if dirty.is_empty() {
            return;
        }
        let Some(index) = self.hit_index.hit_test_index.get_mut(&document) else {
            return;
        };
        let mut stale = Vec::new();
        for &id in dirty {
            if let Some(run) = index.entries.get(&id).and_then(|hit| hit.origin_run)
                && index.origin_runs.contains_key(&run)
            {
                stale.push(run);
            }
        }
        if !stale.is_empty() {
            stale.sort_unstable();
            stale.dedup();
            for id in stale {
                index.remove_origin_run(id);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn hit_origin_run_count(&self, document: DocumentId) -> usize {
        self.hit_index
            .hit_test_index
            .get(&document)
            .map_or(0, |index| index.origin_runs.len())
    }

    #[cfg(test)]
    pub(crate) fn hit_origin_run_parent(
        &self,
        document: DocumentId,
        id: u64,
    ) -> Option<StableNodeId> {
        let index = self.hit_index.hit_test_index.get(&document)?;
        let run = index.origin_runs.get(&id)?;
        let first = *run.members.first()?;
        index.entries.get(&first).and_then(|hit| hit.parent)
    }

    #[cfg(test)]
    pub(crate) fn check_moved_hit_entries_for_test(
        &self,
        document: DocumentId,
        moved: &[StableNodeId],
    ) {
        self.check_moved_hit_entries(document, moved);
    }

    /// `id`'s entry built again on its own, when it hands its children what
    /// the one held does: the same transform and scroll, no perspective or
    /// 3D context, over the same children, from its tree parent. Such an
    /// entry hands its children nothing a change of it could alter, so they
    /// keep theirs; anything else patches the subtree. An entry that hands
    /// its children its own layout coordinates ([`HitEntry::local_children`])
    /// hands them its scroll alone, so its transform may change too.
    ///
    /// It is built as [`Self::patch_hit_branch`] would build it -- from the
    /// parent's live transform and scroll, brought back into the space the
    /// index holds it in by the scroll shifts above it -- so under a scroll
    /// that space is not the live one, and the transform is compared there.
    ///
    /// `skips` carries the unshifted entries above deep parents from one
    /// entry to the next ([`HitIndex::inherited_shift_skipping`]).
    ///
    /// `scrolled`: nothing but a scroll changed since the entry was held
    /// (a sticky box a scroll moves), so nothing above it changed in that
    /// space either. The transform built against the live scroll and
    /// brought back by the shifts is then the held one up to their
    /// rounding: the held one stays, with the clips taken with it, so that
    /// what the entry holds keeps the space it was built in.
    pub(super) fn rebuilt_hit_entry_in_place(
        &self,
        document: DocumentId,
        id: StableNodeId,
        scrolled: bool,
        skips: &mut ShiftSkips,
    ) -> Option<HitEntry> {
        let fresh = self.rebuilt_hit_entry(document, id, scrolled, skips)?;
        let held = &self.hit_index.hit_test_index[&document].entries[&id].entry;
        Arc::ptr_eq(&fresh.source_children, &held.source_children).then_some(fresh)
    }

    /// The children to build under `id`, whose child list changed and whose
    /// entry [`Self::rebuilt_hit_entry`] built again: those without an entry.
    /// `None` when the ones it holds are not all still its own, or when
    /// taking the new ones in one at a time costs more than the whole branch.
    fn hit_children_to_add(
        &self,
        document: DocumentId,
        id: StableNodeId,
        fresh: &HitEntry,
    ) -> Option<Vec<StableNodeId>> {
        let index = self.hit_index.hit_test_index.get(&document)?;
        let held = &index.entries.get(&id)?.children;
        if held
            .iter()
            .flatten()
            .any(|&child| self.parent_id(child) != Some(id))
        {
            return None;
        }
        let mut added = Vec::new();
        for &child in fresh.source_children.iter() {
            match index.entries.get(&child) {
                Some(hit) if hit.parent == Some(id) => {}
                // Hangs from the viewport, from a clip parent or still from
                // the parent it left.
                Some(_) => return None,
                None if self.node_has_hit_box(child) => {
                    if added.len() == MAX_ADDED_HIT_CHILDREN {
                        return None;
                    }
                    added.push(child);
                }
                None => {}
            }
        }
        Some(added)
    }

    /// [`Self::rebuilt_hit_entry_in_place`], whatever became of the child
    /// list: an entry whose children differ hands the ones it keeps what it
    /// handed them.
    fn rebuilt_hit_entry(
        &self,
        document: DocumentId,
        id: StableNodeId,
        scrolled: bool,
        skips: &mut ShiftSkips,
    ) -> Option<HitEntry> {
        let index = self.hit_index.hit_test_index.get(&document)?;
        let hit = index.entries.get(&id)?;
        let held = &hit.entry;
        // A build seeded at a box does not look for the clip parent it
        // escapes to (#201): the branch patch hangs it there.
        // Under a scale, rotation or skew an entry's bounds are the box
        // around turned corners, merged with its children's: built again
        // over children kept from another build they come out an ulp from a
        // fresh one. Such branches patch whole, as they did.
        // An entry that hands its children its own layout coordinates hands
        // them nothing of its transform, which may then be anything 2D.
        if held.escaped
            || held.persp != [0.0, 0.0]
            || (!held.local_children && held.transform[..4] != [1.0, 0.0, 0.0, 1.0])
            || hit.parent != self.parent_id(id)
            || self.clip_escape(id).is_some()
        {
            return None;
        }
        // What the parent hands its children, live: its entry's transform
        // with the scroll shifts above it (or, when it hands them its own
        // coordinates, nothing of it), then its own scroll; and the shift
        // the index holds them at.
        let (seed, offset) = match hit.parent {
            Some(parent) => {
                if index.entries.get(&parent)?.entry.persp != [0.0, 0.0] {
                    return None;
                }
                let record = self.record(parent);
                // A shallow walk up costs less than remembering it.
                let skips = (record.depth > DIRECT_DEPTH).then_some(&mut *skips);
                index.live_child_seed(parent, self.nodes.scroll_offset(parent), skips)?
            }
            None => (IDENTITY_AFFINE, [0.0, 0.0]),
        };
        // A 3D context changes what the children are built from without
        // showing in this entry; the seed does not carry one either.
        if self.record(id).space.depth() {
            return None;
        }
        let (mut built, deferred) =
            self.build_hit_entries_reaching(vec![(id, seed, hit.parent)], false);
        if !deferred.is_empty() || built.len() != 1 {
            return None;
        }
        let mut fresh = built.pop()?.entry;
        // Into the space the index holds the entry in, as `insert_tree`
        // takes a patched branch there.
        fresh.transform[4] -= offset[0];
        fresh.transform[5] -= offset[1];
        for (_, transform) in fresh
            .self_clips
            .iter_mut()
            .chain(fresh.child_clips.iter_mut())
        {
            transform[4] -= offset[0];
            transform[5] -= offset[1];
        }
        if scrolled && !held.local_children && fresh.transform[..4] == held.transform[..4] {
            let back = [
                held.transform[4] - fresh.transform[4],
                held.transform[5] - fresh.transform[5],
            ];
            if back != [0.0, 0.0] {
                fresh.transform = held.transform;
                for (_, transform) in fresh
                    .self_clips
                    .iter_mut()
                    .chain(fresh.child_clips.iter_mut())
                {
                    transform[4] += back[0];
                    transform[5] += back[1];
                }
            }
        }
        // A box that turns fixed hangs from the viewport, one whose stacking
        // moved takes another place among its siblings, and one that opens
        // or ends a stacking context holds or frees the levels of its
        // children ([`HitIndex::raised`]): all are structural, for the
        // subtree patch.
        if fresh.escaped
            || fresh.persp != [0.0, 0.0]
            || fresh.local_children != held.local_children
            || (!held.local_children && fresh.transform != held.transform)
            || fresh.scroll != held.scroll
            || fresh.z_index != held.z_index
            || fresh.stacking != held.stacking
            || self
                .layout_style(id)
                .is_none_or(|style| style.position == PositionSpec::Fixed)
        {
            return None;
        }
        fresh.order = held.order;
        Some(fresh)
    }

    /// Put the entries built again on their own (see
    /// [`Self::rebuilt_hit_entry_in_place`]) in place over their children, and
    /// refresh the bounds above them once each. An entry that only moved
    /// takes a new origin this way; what hangs below it keeps its own.
    pub(super) fn replace_hit_entries_in_place(
        &mut self,
        document: DocumentId,
        rebuilt: Vec<(StableNodeId, HitEntry)>,
    ) -> Vec<StableNodeId> {
        if rebuilt.is_empty() {
            return Vec::new();
        }
        let Some(index) = self.hit_index.hit_test_index.get_mut(&document) else {
            return Vec::new();
        };
        let mut touched: Vec<StableNodeId> = Vec::with_capacity(rebuilt.len());
        let mut invalidated_runs = Vec::new();
        let mut moved = 0usize;
        let built = rebuilt.len();
        for (id, mut entry) in rebuilt {
            if let Some(hit) = index.entries.get_mut(&id) {
                if entry.origin != hit.entry.origin {
                    moved += 1;
                }
                if entry.pinned {
                    index.pinned.insert(id);
                }
                if entry.tip {
                    index.tips.insert(id);
                } else {
                    index.tips.remove(&id);
                }
                if let Some(run) = hit.origin_run.take() {
                    invalidated_runs.push(run);
                }
                entry.children = std::mem::take(&mut hit.entry.children);
                hit.entry = entry;
                touched.push(id);
            }
        }
        for run in invalidated_runs {
            index.remove_origin_run(run);
        }
        index.refresh_shifted_bounds(&touched);
        self.bump_last_counters(|counters| counters.hit_test_entries_moved += moved);
        self.record_hit_test_nodes_built(built);
        touched
    }

    /// The pinned entries ([`HitEntry::pinned`]) below a node of `dirty`
    /// and not in it: they read geometry a change above them can move,
    /// so they are built again although nothing marked them.
    pub(super) fn pinned_hit_entries_under(
        &mut self,
        document: DocumentId,
        dirty: &[StableNodeId],
    ) -> Vec<StableNodeId> {
        let Some(index) = self.hit_index.hit_test_index.get_mut(&document) else {
            return Vec::new();
        };
        let HitIndex {
            pinned, entries, ..
        } = index;
        pinned.retain(|id| entries.get(id).is_some_and(|hit| hit.entry.pinned));
        if pinned.is_empty() {
            return Vec::new();
        }
        let dirty: crate::NodeSet = dirty.iter().copied().collect();
        let index = &self.hit_index.hit_test_index[&document];
        index
            .pinned
            .iter()
            .copied()
            .filter(|&id| {
                !dirty.contains(&id)
                    && self.contains(id)
                    && std::iter::successors(self.parent_id(id), |&at| self.parent_id(at))
                        .any(|at| dirty.contains(&at))
            })
            .collect()
    }

    /// Rebuild only the subtrees covering `dirty` instead of the whole document.
    ///
    /// Returns `false` when the change cannot be expressed as a local splice and
    /// the caller must fall back to [`Self::rebuild_hit_test`]. Structural cases
    /// that escalate: no existing index for the document, a dirty node whose
    /// parent chain is not represented in the index while still being live, and
    /// a dirty document root that changed root membership.
    pub fn rebuild_hit_test_scoped(
        &mut self,
        document: DocumentId,
        dirty: &[StableNodeId],
    ) -> bool {
        self.rebuild_hit_test_scoped_origin_only(document, dirty, None)
    }

    /// `origin_only`, when given, is ascending and duplicate-free.
    #[doc(hidden)]
    pub fn rebuild_hit_test_scoped_origin_only(
        &mut self,
        document: DocumentId,
        dirty: &[StableNodeId],
        origin_only: Option<&[StableNodeId]>,
    ) -> bool {
        // Styles stay as they are while the index is patched: the pointer
        // events each deep node uses are remembered for the whole rebuild.
        let previous = self
            .hit_index
            .pointer_events_memo
            .replace(Some(NodeMap::default()));
        let rebuilt = self.rebuild_hit_test_scoped_remembering(document, dirty, origin_only);
        self.hit_index.pointer_events_memo.replace(previous);
        rebuilt
    }

    fn rebuild_hit_test_scoped_remembering(
        &mut self,
        document: DocumentId,
        dirty: &[StableNodeId],
        origin_only: Option<&[StableNodeId]>,
    ) -> bool {
        if dirty.is_empty() {
            return true;
        }
        if !self.hit_index.hit_test_index.contains_key(&document) {
            return false;
        }
        // An entry that hands its children what it handed them is built
        // again on its own, in place; the rest patch the subtrees over them.
        // Entries below a dirty one keep theirs, being in their own boxes'
        // coordinates, but for the pinned. One whose child list changed
        // keeps the children it had and has the new ones built.
        let mut rest = self.pinned_hit_entries_under(document, dirty);
        let mut rebuilt = Vec::new();
        let mut shifted = Vec::new();
        // Entries whose child list changed around children they keep.
        let mut relisted = Vec::new();
        let dirty_ancestors: crate::NodeSet = dirty.iter().copied().collect();
        let plain_origins: crate::NodeMap<[f32; 2]> = dirty
            .iter()
            .filter(|id| {
                origin_only.is_some_and(|origin_only| origin_only.binary_search(id).is_ok())
            })
            .filter_map(|&id| {
                self.plain_hit_origin_for_move(document, id)
                    .map(|origin| (id, origin))
            })
            .collect();
        let mut in_place = crate::NodeSet::default();
        let mut skips = ShiftSkips::default();
        // Rebuilding a node in place preserves its children's handed space.
        for &id in dirty {
            if plain_origins.contains_key(&id) {
                continue;
            }
            let Some(entry) = self.rebuilt_hit_entry(document, id, false, &mut skips) else {
                rest.push(id);
                continue;
            };
            let same_children = Arc::ptr_eq(
                &entry.source_children,
                &self.hit_index.hit_test_index[&document].entries[&id]
                    .entry
                    .source_children,
            );
            if !same_children {
                let Some(added) = self.hit_children_to_add(document, id, &entry) else {
                    rest.push(id);
                    continue;
                };
                rest.extend(added);
                relisted.push(id);
            }
            in_place.insert(id);
            rebuilt.push((id, entry));
        }
        // What a patched subtree builds: every entry under its root. A child
        // added to or taken from a long list patches the list, and moves each
        // child after it; those are not built here to be built again there.
        let patched: crate::NodeSet = rest.iter().copied().collect();
        for &id in dirty {
            let Some(&origin) = plain_origins.get(&id) else {
                continue;
            };
            let mut ancestors_safe = true;
            let mut covered = false;
            for ancestor in std::iter::successors(self.parent_id(id), |&at| self.parent_id(at)) {
                if patched.contains(&ancestor) {
                    covered = true;
                    break;
                }
                ancestors_safe &= !dirty_ancestors.contains(&ancestor)
                    || in_place.contains(&ancestor)
                    || plain_origins.contains_key(&ancestor);
            }
            if covered {
                continue;
            }
            if ancestors_safe {
                shifted.push((id, origin));
            } else if let Some(entry) =
                self.rebuilt_hit_entry_in_place(document, id, false, &mut skips)
            {
                rebuilt.push((id, entry));
            } else {
                rest.push(id);
            }
        }
        self.replace_shifted_hit_origins(document, &shifted);
        let _replaced = self.replace_hit_entries_in_place(document, rebuilt);
        if let Some(index) = self.hit_index.hit_test_index.get_mut(&document) {
            for &id in &relisted {
                index.relist_children(id);
            }
        }
        let Some(roots) = self.minimal_hit_patch_roots(document, &rest) else {
            return false;
        };
        self.withdraw_moved_hit_entries(document, &rest, &roots);
        for root in roots {
            if !self.patch_hit_subtree(document, root) {
                return false;
            }
        }
        if !relisted.is_empty() {
            // A child gone may have been a region of the window.
            self.hit_index.region_epoch = self.hit_index.region_epoch.wrapping_add(1);
        }
        if !(rest.is_empty() && relisted.is_empty())
            && let Some(index) = self.hit_index.hit_test_index.get_mut(&document)
        {
            index.origin_runs.clear();
        }
        // Each entry of `dirty` and the pinned ones was built again, in
        // place or under a patched root.
        self.settle_non_scroll_hit_dirty(dirty.iter().chain(&rest).copied());
        // Once every patch is in: an entry replaced early sits over others
        // the patches after it build again.
        // The checks walk every entry in full; the walks the rebuild took
        // are what `deep_walk_tests` counts.
        // The eligibility audit exists under `debug_assertions` alone, as at
        // its other sites: a release test build checks the moved entries.
        #[cfg(test)]
        crate::world::page_origins::steps::uncounted(|| {
            self.check_moved_hit_entries(document, &_replaced);
            #[cfg(debug_assertions)]
            self.audit_hit_eligibility("scoped rebuild");
        });
        #[cfg(all(not(test), feature = "layout-verify"))]
        self.check_moved_hit_entries(document, &_replaced);
        #[cfg(all(not(test), debug_assertions))]
        self.audit_hit_eligibility("scoped rebuild");
        true
    }

    /// The new parent-relative origin of an untouched plain entry. Its
    /// style, clips, pointer policy, transform and stacking are all part of
    /// the held entry and the system work proved no other dirty reason.
    fn plain_hit_origin_for_move(
        &self,
        document: DocumentId,
        id: StableNodeId,
    ) -> Option<[f32; 2]> {
        let hit = self
            .hit_index
            .hit_test_index
            .get(&document)?
            .entries
            .get(&id)?;
        self.plain_hit_origin_of(id, hit)
    }

    fn plain_hit_origin_of(&self, id: StableNodeId, hit: &IndexedHit) -> Option<[f32; 2]> {
        let entry = &hit.entry;
        if entry.escaped
            || entry.pinned
            || entry.persp != [0.0, 0.0]
            || entry.transform != IDENTITY_AFFINE
            || entry.local_children
            || entry.scroll != [0.0, 0.0]
            || !entry.self_clips.is_empty()
            || !entry.child_clips.is_empty()
            || !entry.path_clips.is_empty()
            || entry.menu.is_some()
            || entry.painter.is_some()
            || entry.z_index != 0
            || hit.parent != self.parent_id(id)
        {
            return None;
        }
        if self.nodes.layout_frame(id) != crate::LayoutFrame::Parent || hit.parent.is_none() {
            return None;
        }
        let layout = self.nodes.local_layout(id);
        Some([layout.x, layout.y])
    }

    fn replace_shifted_hit_origins(
        &mut self,
        document: DocumentId,
        shifted: &[(StableNodeId, [f32; 2])],
    ) {
        if shifted.is_empty() {
            return;
        }
        let Some(index) = self.hit_index.hit_test_index.get_mut(&document) else {
            return;
        };
        let mut touched = Vec::with_capacity(shifted.len());
        for &(id, origin) in shifted {
            if let Some(hit) = index.entries.get_mut(&id) {
                hit.entry.origin = origin;
                touched.push(id);
            }
        }
        index.refresh_shifted_bounds(&touched);
        self.bump_last_counters(|counters| {
            counters.hit_test_entries_moved = counters
                .hit_test_entries_moved
                .saturating_add(touched.len());
        });
    }
}

/// Most children one entry takes in one at a time. Each sorts and indexes the
/// whole list again, at about a tenth of what building the list takes.
const MAX_ADDED_HIT_CHILDREN: usize = 8;

/// Whether every member is in the ascending, duplicate-free `origin_only`
/// list. Consecutive sibling runs are usually ascending too, so walk both
/// lists together; unsorted run members keep the binary-search fallback.
fn members_all_in_origin_only(members: &[StableNodeId], origin_only: &[StableNodeId]) -> bool {
    if members.len() > origin_only.len() {
        return false;
    }
    if !members.is_sorted() {
        return members
            .iter()
            .all(|member| origin_only.binary_search(member).is_ok());
    }
    let Some(first) = members.first() else {
        return true;
    };
    let Ok(mut origin) = origin_only.binary_search(first) else {
        return false;
    };
    for &member in members {
        while origin < origin_only.len() && origin_only[origin] < member {
            origin += 1;
        }
        if origin_only.get(origin) != Some(&member) {
            return false;
        }
    }
    true
}
