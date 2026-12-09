//! Applying an extraction delta: removals, moves, rebases and re-extraction.

use super::change::{self, ChangeSet, ChangeSet as C, reads};
use super::*;

/// The changes whose damage no pair of bounds read before and after says:
/// what they redraw is found from the scene as a whole.
const UNBOUNDED: ChangeSet = C::STACKING.or(C::PAINTER_PRESENCE).or(C::STICKY_GEOMETRY);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SceneDelta {
    pub added: Vec<StableNodeId>,
    pub removed: Vec<StableNodeId>,
    pub paint: Vec<StableNodeId>,
    /// The records that stand or scroll somewhere else: one the scene did
    /// not hold, one whose box or scroll offset is another, and one the
    /// runtime sent as moved.
    ///
    /// Nothing in this repository reads which records are in it but
    /// tests: no painter and no host. One tool reads its length:
    /// `perf/micro/stack-depth` prints it under `PRINT_COUNTERS`.
    pub transforms: Vec<StableNodeId>,
    /// The records whose clip chain is made from something else
    /// (`ChangeSet::CLIP`, which says who reads it).
    pub clips: Vec<StableNodeId>,
    pub order_changed: bool,
    pub stats: SceneDeltaStats,
}

impl std::ops::Deref for SceneDelta {
    type Target = SceneDeltaStats;

    fn deref(&self) -> &Self::Target {
        &self.stats
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SceneDeltaStats {
    pub updated_nodes: usize,
    pub removed_nodes: usize,
    pub rebuilt_primitives: usize,
    pub order_rebuilt: bool,
    pub primitive_count: usize,
}

#[derive(Debug, Default)]
pub(super) struct DeltaChanges {
    pub(super) structure_changed: bool,
    pub(super) frame_plan_resources_changed: bool,
    /// A kept box started or stopped hanging its children from a floating
    /// surface, or bounding their stacking, in this delta: what is built
    /// again under it may enter the order somewhere else with nothing else
    /// of it changing.
    pub(super) order_reclassified: bool,
}

/// What the check of the records kept without paint says of one a rebuild
/// paints, after the record's id: the test that holds the check reads it
/// from here.
#[cfg(debug_assertions)]
pub(super) const KEPT_UNPAINTED_PAINTS: &str = "moved without paint, yet a rebuild paints it";

/// The damage of a delta while it is being worked out: exact as long as
/// every bound it needs can be read.
struct Damage {
    exact: bool,
    rect: SceneRect,
    post_nodes: Vec<StableNodeId>,
    post_subtrees: Vec<StableNodeId>,
    post_nodes_set: NodeSet,
    post_subtrees_set: NodeSet,
    children_only: NodeSet,
}

fn push_once(id: StableNodeId, vec: &mut Vec<StableNodeId>, set: &mut NodeSet) {
    if set.insert(id) {
        vec.push(id);
    }
}

/// What one stage of [`UiScene::apply_delta_with_moves`] leaves the next.
struct DeltaPass {
    delta: SceneDelta,
    changes: DeltaChanges,
    damage: Damage,
    removed_nodes: usize,
    updated_nodes: usize,
    rebuilt_primitives: usize,
    /// What the delta changed, as far as it has got: each record's set as
    /// it is classified, and what a stage found. Every decision about a
    /// derived artifact reads it through the artifact's row of the table
    /// ([`change::reads`]).
    seen: ChangeSet,
    /// The records to build again.
    changed: Vec<StableNodeId>,
    inherited_roots: HashSet<StableNodeId>,
    rebind_sticky: Vec<StableNodeId>,
    /// Roots whose retained descendants have to be rebuilt because what
    /// they inherit changed. A scrolled projective subtree cannot be
    /// re-projected, and a group that stops isolating hands its opacity
    /// down to primitives that baked it.
    subtree_rebuild: Vec<StableNodeId>,
    /// The ones among them whose own classification moved keys: what
    /// hangs from their subtrees from outside it is found from these.
    reclassified_roots: Vec<StableNodeId>,
    scroll_translations: Vec<(StableNodeId, [f64; 2])>,
    /// A root layout only moved keeps its record, primitives and all, and
    /// so does everything under it: what a record holds is in its node's
    /// own coordinates and is drawn at the node's origin, summed down its
    /// frames when it is drawn (`placement.rs`). Nothing is rebuilt; what
    /// the subtree projects is rebased, and its culling bounds move by the
    /// root's shift.
    layout_moves: Vec<StableNodeId>,
    #[cfg(debug_assertions)]
    fresh: Vec<StableNodeId>,
    /// The records kept as they were that own no primitive: a rebuild
    /// would give them none again, which a debug build holds it to for
    /// each the delta does not build again anyway.
    #[cfg(debug_assertions)]
    kept_unpainted: Vec<StableNodeId>,
}

impl DeltaPass {
    fn entering(carried: &SceneDerived) -> Self {
        Self {
            delta: SceneDelta::default(),
            changes: DeltaChanges::default(),
            // Capture conservative pre-mutation expanded world AABBs before
            // any node or primitive is modified or removed.
            damage: Damage {
                exact: carried.visibility.is_some(),
                rect: damage::EMPTY_SCENE_RECT,
                post_nodes: Vec::new(),
                post_subtrees: Vec::new(),
                post_nodes_set: NodeSet::default(),
                post_subtrees_set: NodeSet::default(),
                children_only: NodeSet::default(),
            },
            removed_nodes: 0,
            updated_nodes: 0,
            rebuilt_primitives: 0,
            seen: ChangeSet::EMPTY,
            changed: Vec::new(),
            inherited_roots: HashSet::new(),
            rebind_sticky: Vec::new(),
            subtree_rebuild: Vec::new(),
            reclassified_roots: Vec::new(),
            scroll_translations: Vec::new(),
            layout_moves: Vec::new(),
            #[cfg(debug_assertions)]
            fresh: Vec::new(),
            #[cfg(debug_assertions)]
            kept_unpainted: Vec::new(),
        }
    }
}

/// Where a record the delta wrote stands among the others, as the scene's
/// indexes of that keep it.
#[derive(Clone, Copy)]
struct Standing {
    /// It is measured from its parent and does not stick: it moves by
    /// what its parent moves by.
    follows: bool,
    /// [`SceneTraits::ESCAPES_CLIP`].
    escapes: bool,
}

/// Whether a record is measured from its parent and does not stick:
/// what [`UiScene::unfollowing`] is the index of, said once.
pub(super) fn follows_parent(node: &ExtractedNode) -> bool {
    node.layout_frame == nana_ui_runtime::LayoutFrame::Parent
        && node.source_style.layout.position != nana_ui_core::PositionSpec::Sticky
}

impl Standing {
    fn of(node: &KeptNode) -> Self {
        Self {
            follows: follows_parent(node),
            escapes: SceneTraits::has(node, SceneTraits::ESCAPES_CLIP),
        }
    }
}

/// What the moves of a delta come to once its records are in place.
struct Settled {
    /// The boxes under a moved root that do not follow it.
    unfollowing_moved: Vec<StableNodeId>,
    /// How far each root moved, less what the nearest moved root above it
    /// already moves it by in the culling index; none under a projection.
    layout_shifts: Vec<(StableNodeId, Option<[f64; 2]>)>,
}

impl UiScene {
    /// Keeps [`Self::escaped_nodes`] the index of the kept records
    /// classified [`SceneTraits::ESCAPES_CLIP`]: every write of a kept
    /// record, extracted again or edited by a move, ends here.
    fn index_escaping(escaped: &mut NodeSet, id: StableNodeId, escapes: bool) {
        if escapes {
            escaped.insert(id);
        } else {
            escaped.remove(&id);
        }
    }

    /// Keeps [`Self::unfollowing`] the index of the kept records that do
    /// not follow their parent: a record extracted again is put where it
    /// says, and a record a move gives another frame.
    fn index_following(unfollowing: &mut NodeSet, id: StableNodeId, follows: bool) {
        if follows {
            unfollowing.remove(&id);
        } else {
            unfollowing.insert(id);
        }
    }

    /// Apply Runtime's dirty extraction and tombstone stream atomically.
    /// Updating or removing nodes refreshes [`Self::instance_id`]; an empty
    /// no-op keeps the current instance.
    ///
    /// The opacity a record's primitives bake from the records above it
    /// (one of nothing leaves it no primitive) is asked again when one of
    /// those records says another thing, not when the record is hung from
    /// another parent. A caller that gives a record another
    /// parent sends it and everything under it extracted again, as the
    /// Runtime does (it marks the whole subtree on such an insert). A
    /// record under it that is left out, or sent as it was but for where
    /// it stands, keeps the paint it had under the old parent; a debug
    /// build catches the second where the record owned none.
    pub fn apply_delta(
        &mut self,
        extracted: impl IntoIterator<Item = ExtractedNode>,
        removals: impl IntoIterator<Item = StableNodeId>,
    ) -> SceneDelta {
        self.apply_delta_with_moves(extracted, std::iter::empty(), removals)
    }

    /// [`Self::apply_delta`] with the nodes layout only moved
    /// (`UiWorld::extract_nodes_reusing`): each keeps the record the scene
    /// holds, given its new box and result.
    pub fn apply_delta_with_moves(
        &mut self,
        extracted: impl IntoIterator<Item = ExtractedNode>,
        moved: impl IntoIterator<Item = ExtractedMove>,
        removals: impl IntoIterator<Item = StableNodeId>,
    ) -> SceneDelta {
        let mut carried = self.take_derived().unwrap_or_default();
        #[cfg(debug_assertions)]
        let instance_entered = self.instance;
        #[cfg(test)]
        let entered = super::derived_counts::Entered::of(
            super::derived_counts::Pass::Delta,
            &carried,
            self.change_revision(),
        );
        let removals: Vec<StableNodeId> = removals.into_iter().collect();
        let moved: Vec<ExtractedMove> = moved.into_iter().collect();
        let extracted: Vec<ExtractedNode> = extracted.into_iter().collect();

        let mut pass = DeltaPass::entering(&carried);
        self.damage_before(&mut pass, &carried, &removals, &moved, &extracted);
        self.remove_records(&mut pass, removals);
        // Where each record that may move stands before anything in this
        // delta is written, when there are culling bounds to move: a root's
        // shift is measured against it.
        let track_shifts = carried.visibility.is_some();
        let stood = self.stood(&carried, &moved, &extracted);
        self.apply_moves(&mut pass, moved);
        self.replace_records(&mut pass, &mut carried, extracted);
        self.place_records(&mut pass);
        let settled = self.settle_moves(&mut pass, &stood, track_shifts);
        let sticky_rebound = self.bind_sticky(&mut pass);
        let order_rebuilt = pass.seen.intersects(reads::NODE_ORDER);
        if pass.updated_nodes != 0 || pass.removed_nodes != 0 {
            let rebuild = self.rebuild_primitives(
                &mut pass,
                &carried,
                &settled,
                order_rebuilt,
                sticky_rebound,
            );
            self.void_derived(&mut pass, &mut carried, &rebuild);
            self.patch_culling(&mut pass, carried, &settled, &rebuild);
        } else {
            self.store_derived(carried);
        }
        #[cfg(test)]
        entered.left(self);
        #[cfg(test)]
        change::said(pass.seen);
        // What an answer derived from the scene's projection stays valid
        // for ([`SceneChanges::PROJECTION`]) moves with every delta that
        // wrote or removed a record, whatever the record changed: it is
        // the scene's instance that says so, not the attribute epoch.
        #[cfg(debug_assertions)]
        debug_assert!(
            (pass.updated_nodes == 0 && pass.removed_nodes == 0)
                || self.instance != instance_entered,
            "a delta wrote a record and published no new instance of the scene"
        );
        #[cfg(debug_assertions)]
        if !pass.layout_moves.is_empty() {
            self.audit_moved_primitives(&pass.layout_moves);
        }
        #[cfg(debug_assertions)]
        self.audit_retained_projection();
        // The counter is what lets `opacity_groups` answer without touching the
        // node map, so a path that edits it without maintaining the counter
        // would drop isolation groups from paint and show nothing else. There
        // are two such paths today; this catches a third being added.
        // Rescanning is linear in the scene, so it is bounded to the small
        // trees unit tests build — a new mutation site will be reached by one
        // of those long before it is reached by a scene big enough for the
        // bound to matter.
        debug_assert!(
            self.nodes.len() > RETAINED_AUDIT_LIMIT
                || self.dest_group_candidates
                    == self
                        .nodes
                        .iter()
                        .filter(|(_, node)| may_be_dest_group(node))
                        .count(),
            "dest_group_candidates drifted from the node map"
        );
        pass.delta.order_changed = pass.seen.intersects(reads::PAINT_ORDER);
        pass.delta.stats = SceneDeltaStats {
            updated_nodes: pass.updated_nodes,
            removed_nodes: pass.removed_nodes,
            rebuilt_primitives: pass.rebuilt_primitives,
            order_rebuilt,
            primitive_count: self.primitives.len(),
        };
        pass.delta
    }

    /// The damage of what the delta removes, moves and replaces, read off
    /// the culling index before anything is written: the bounds each stood
    /// at, and which nodes to read again afterwards.
    fn damage_before(
        &self,
        pass: &mut DeltaPass,
        carried: &SceneDerived,
        removals: &[StableNodeId],
        moved: &[ExtractedMove],
        extracted: &[ExtractedNode],
    ) {
        if let Some(pre_vis) = carried.visibility.as_ref() {
            let removed_set: NodeSet = removals
                .iter()
                .copied()
                .filter(|id| self.nodes.contains_key(id))
                .collect();
            let added_set: NodeSet = extracted
                .iter()
                .filter(|node| !self.nodes.contains_key(&node.id))
                .map(|node| node.id)
                .collect();
            for &id in &removed_set {
                if !pass.damage.exact {
                    break;
                }
                let old = &self.nodes[&id];
                if matches!(*old.kind, NodeKind::Document) || !old.children.is_empty() {
                    pass.damage.exact = false;
                } else if let Some(rect) = pre_vis.subtree_bounds(id) {
                    pass.damage.rect = damage::union_scene_rect(pass.damage.rect, rect);
                } else {
                    pass.damage.exact = false;
                }
            }
            for m in moved {
                if !pass.damage.exact {
                    break;
                }
                let Some(old) = self.nodes.get(&m.id) else {
                    continue;
                };
                if change::Read::of(old).stands_at(m) {
                    continue;
                }
                if matches!(*old.kind, NodeKind::Document) {
                    pass.damage.exact = false;
                } else if let Some(rect) = pre_vis.subtree_bounds(m.id) {
                    pass.damage.rect = damage::union_scene_rect(pass.damage.rect, rect);
                    push_once(
                        m.id,
                        &mut pass.damage.post_subtrees,
                        &mut pass.damage.post_subtrees_set,
                    );
                } else {
                    pass.damage.exact = false;
                }
            }
            for node in extracted {
                if !pass.damage.exact {
                    break;
                }
                if let Some(old) = self.nodes.get(&node.id) {
                    let children_changed = old.children != node.children;
                    let safe_children_edit = !children_changed
                        || children_only_add_remove(
                            &old.children,
                            &node.children,
                            &removed_set,
                            &added_set,
                        );
                    if matches!(*old.kind, NodeKind::Document)
                        || matches!(*node.kind, NodeKind::Document)
                    {
                        if children_changed
                            && safe_children_edit
                            && only_children_changed(old, node)
                        {
                            pass.damage.children_only.insert(node.id);
                        } else {
                            pass.damage.exact = false;
                        }
                    } else if old.parent != node.parent
                        || old.scroll_offset != node.scroll_offset
                        || old.source_style.layout.position != node.source_style.layout.position
                        || clip_link(old) != clip_link(node)
                        || !safe_children_edit
                    {
                        pass.damage.exact = false;
                    } else if children_changed && only_children_changed(old, node) {
                        // Container's own visual/layout is unchanged; only child
                        // membership added/removed leaf nodes already tracked.
                        pass.damage.children_only.insert(node.id);
                    } else {
                        // Not kept yet, so asked what it will be.
                        let affects_subtree =
                            subtree_inheritance_changed(old, Classified::of(node));
                        let bounds = if affects_subtree {
                            push_once(
                                node.id,
                                &mut pass.damage.post_subtrees,
                                &mut pass.damage.post_subtrees_set,
                            );
                            pre_vis.subtree_bounds(node.id)
                        } else {
                            push_once(
                                node.id,
                                &mut pass.damage.post_nodes,
                                &mut pass.damage.post_nodes_set,
                            );
                            pre_vis.node_bounds(node.id)
                        };
                        if let Some(rect) = bounds {
                            pass.damage.rect = damage::union_scene_rect(pass.damage.rect, rect);
                        } else {
                            pass.damage.exact = false;
                        }
                    }
                } else if matches!(*node.kind, NodeKind::Document) {
                    pass.damage.exact = false;
                } else if !node.children.is_empty() {
                    push_once(
                        node.id,
                        &mut pass.damage.post_subtrees,
                        &mut pass.damage.post_subtrees_set,
                    );
                } else {
                    push_once(
                        node.id,
                        &mut pass.damage.post_nodes,
                        &mut pass.damage.post_nodes_set,
                    );
                }
            }
        }
    }

    /// Takes the removed records out, with what the scene holds of each.
    fn remove_records(&mut self, pass: &mut DeltaPass, removals: Vec<StableNodeId>) {
        for id in removals {
            if let Some(old) = self.nodes.remove(&id) {
                pass.seen.insert(C::REMOVED);
                if !old.children.is_empty() {
                    pass.seen.insert(C::HANDS_DOWN.or(C::HANDS_DOWN_TRANSFORM));
                }
                if old.parent.is_some() || !old.children.is_empty() {
                    pass.seen.insert(C::HIERARCHY);
                }
                self.dest_group_candidates -= usize::from(may_be_dest_group(&old));
                pass.delta.removed.push(id);
                self.origin_bound.remove(&id);
                self.offset_bound.remove(&id);
                self.unfollowing.remove(&id);
                let bound = pass.rebind_sticky.len();
                pass.rebind_sticky.extend(self.sticky_nodes.affected(id));
                if pass.rebind_sticky.len() != bound {
                    pass.seen.insert(C::STICKY_BINDING);
                }
                self.sticky_nodes.remove(id);
                self.escaped_nodes.remove(&id);
                if !old.children.is_empty() {
                    pass.inherited_roots.insert(id);
                }
                pass.removed_nodes += 1;
                self.remove_node_primitives(id, &mut pass.changes);
                self.forget_compositor_node(id);
                if !self.custom_paint.is_empty() {
                    self.custom_paint.remove(&id);
                }
            }
        }
    }

    /// Where each record that may move stands before anything in this
    /// delta is written, when there are culling bounds to move: a root's
    /// shift is measured against it.
    fn stood(
        &self,
        carried: &SceneDerived,
        moved: &[ExtractedMove],
        extracted: &[ExtractedNode],
    ) -> NodeMap<[f32; 2]> {
        if let Some(visibility) = carried.visibility.as_ref() {
            let valid_proj = carried.projection.as_ref();
            moved
                .iter()
                .map(|moved| moved.id)
                .chain(extracted.iter().filter_map(|node| {
                    let old = self.nodes.get(&node.id)?;
                    (old.layout != node.layout).then_some(node.id)
                }))
                .filter(|&id| visibility.paints_under(id))
                .filter_map(|id| {
                    let origin = if !self.placement_live {
                        let node = self.nodes.get(&id)?;
                        [node.layout.x, node.layout.y]
                    } else if let Some(origin) = valid_proj.and_then(|p| p.placed_origin(id)) {
                        origin
                    } else {
                        super::placement::placed_origin_uncached(&self.nodes, self.nodes.get(&id)?)
                    };
                    Some((id, origin))
                })
                .collect()
        } else {
            NodeMap::default()
        }
    }

    /// Gives the records layout only moved their new boxes and results.
    fn apply_moves(&mut self, pass: &mut DeltaPass, moved: Vec<ExtractedMove>) {
        for moved in moved {
            let id = moved.id;
            let Some(held) = self.nodes.get(&id) else {
                debug_assert!(false, "{id:?} moved, but the scene holds no record of it");
                continue;
            };
            let set = ChangeSet::moved(
                change::Read::of(held),
                &moved,
                &change::Context::of(self, id),
            );
            debug_assert!(
                !set.intersects(C::STAGES),
                "a move says nothing of what a stage finds"
            );
            if set == ChangeSet::EMPTY {
                continue;
            }
            #[cfg(test)]
            change::said_of(id, set);
            // A move gives the record another frame or leaves it the one
            // it had, and nothing else `Standing::follows` reads: its
            // style is the one held. Every write of a kept record leaves
            // `unfollowing` saying what the record says, so a record moved
            // under the frame it had is in the set, or out of it, already.
            let reframed = held.layout_frame != moved.layout_frame;
            // The result names the clip parent, so the record is classified
            // again with it.
            let node = Arc::make_mut(self.nodes.get_mut(&id).expect("held above"));
            node.edit(|node| {
                node.local_layout = moved.local_layout;
                node.layout_frame = moved.layout_frame;
                node.extracted_layout = moved.extracted_layout;
                // The size it has unless the move gives it another.
                node.layout.width = moved.layout.width;
                node.layout.height = moved.layout.height;
            });
            let standing = Standing::of(node);
            self.record_changed(pass, id, set, true, standing);
            if reframed {
                Self::index_following(&mut self.unfollowing, id, standing.follows);
            }
            debug_assert_eq!(
                self.unfollowing.contains(&id),
                !standing.follows,
                "{id:?} moved under the frame it had, and the index of what does not follow says otherwise"
            );
        }
    }

    /// What a delta does for a record it wrote, beside writing it, read
    /// off the record's set: the same whether the record was extracted
    /// again or sent where it moved. `stands_elsewhere` if the scene held
    /// it and its box is another, or the runtime sent it as moved.
    // Inlined for what `apply_moves` costs a move: out of line, a page of
    // 2000 moves ran 5-16e4 instructions an edit over 0843f77ce (lldb
    // stage readings, reviewer-read-after-codegen.md, 2026-12-08).
    #[inline(always)]
    fn record_changed(
        &mut self,
        pass: &mut DeltaPass,
        id: StableNodeId,
        set: ChangeSet,
        stands_elsewhere: bool,
        standing: Standing,
    ) {
        pass.seen.insert(set);
        if set.intersects(C::STICKY_BINDING) {
            pass.rebind_sticky.extend(self.sticky_nodes.affected(id));
            pass.rebind_sticky.push(id);
        }
        // Whatever else changed, what it holds and was not extracted moves
        // with it.
        if stands_elsewhere {
            self.placement_live = true;
            pass.layout_moves.push(id);
        }
        if set.intersects(C::HANDS_DOWN) {
            // Retained descendants may not be extracted when an ancestor's
            // clip or transform changes. Refresh their inherited projection
            // without rebuilding invertible retained geometry.
            pass.inherited_roots.insert(id);
        }
        if set.intersects(C::ADDED) {
            pass.delta.added.push(id);
        }
        if stands_elsewhere || set.intersects(C::ADDED.or(C::SCROLL)) {
            pass.delta.transforms.push(id);
        }
        // Layout/style can affect inherited clips; consumers resolve the
        // changed attribute roots rather than guessing from paint counts.
        if set.intersects(C::CLIP) {
            pass.delta.clips.push(id);
        }
        pass.delta.paint.push(id);
        // Every write of a kept record ends here: the boxes a scroll
        // derives again are the ones classified as escaping.
        Self::index_escaping(&mut self.escaped_nodes, id, standing.escapes);
        // Of what a node hands down, its opacity is the one a descendant
        // bakes into its primitive rather than re-deriving at draw time. A
        // group isolates it, so the number that reaches descendants is 1.0
        // until the node stops being a group.
        // Which branch its children hang from, and whether it bounds the
        // stacking of what it holds, are in the paint-order key of
        // everything that hangs under it, and none of that is extracted
        // again with it: built again, each enters the order at the key it
        // has now.
        if set.intersects(C::RECLASSIFIED) {
            pass.reclassified_roots.push(id);
        }
        if set.intersects(C::RECLASSIFIED.or(C::BAKED_OPACITY)) {
            pass.subtree_rebuild.push(id);
        }
        // A record that only moved keeps its primitives, whichever way it
        // came: they are in its own coordinates. And what a box hands its
        // children is derived from the node map, not from its primitives,
        // and its projection is read only to draw primitives of its own: a
        // box that only moved and has none keeps nothing a rebuild would
        // change.
        if set.intersects(C::CONTENT) {
            pass.changed.push(id);
        }
        pass.updated_nodes += 1;
    }

    /// Classifies each extracted record against the one held for it and
    /// puts it in its place.
    fn replace_records(
        &mut self,
        pass: &mut DeltaPass,
        carried: &mut SceneDerived,
        extracted: Vec<ExtractedNode>,
    ) {
        for node in extracted {
            // Classified as it goes in, one record at a time: it compares
            // with the record held for it by the same bits, and the records
            // the delta was handed are never held twice over.
            let node = KeptNode::new(node);
            let previous = self.nodes.get(&node.id);
            // What changed, said once: everything below that depends on how
            // the record differs from the one held reads it here.
            let set = match previous {
                Some(old) => ChangeSet::between(
                    change::Read::of(old),
                    change::Read::of(&node),
                    &change::Context::of(self, node.id)
                        .after_baking(pass.seen.intersects(C::BAKED_OPACITY)),
                ),
                None => ChangeSet::added(change::Read::of(&node)),
            };
            #[cfg(test)]
            change::said_of(node.id, set);
            debug_assert!(
                !set.intersects(C::STAGES),
                "a pair of records says nothing of what a stage finds"
            );
            #[cfg(debug_assertions)]
            if !set.intersects(C::CONTENT) && self.node_primitive_count(node.id) == 0 {
                pass.kept_unpainted.push(node.id);
            }
            let stands_elsewhere = previous.is_some_and(|old| old.layout != node.layout);
            let standing = Standing::of(&node);
            self.record_changed(pass, node.id, set, stands_elsewhere, standing);
            Self::index_following(&mut self.unfollowing, node.id, standing.follows);
            if set.intersects(C::SCROLL) {
                pass.inherited_roots.insert(node.id);
                let old = self.nodes.get(&node.id).expect("scrolling retained node");
                let fixed = SceneTraits::has(old, SceneTraits::FIXED);
                let (parent, _, _, ctx_3d) = self.compute_ancestor_state(old, false, fixed).0;
                let transform = parent.then(node_scene_transform(
                    &old.source_style.layout,
                    old.layout,
                    ctx_3d.blocks_3d,
                    ctx_3d.parent_perspective,
                ));
                if transform.is_projective() || old.source_style.layout.has_css_perspective() {
                    pass.subtree_rebuild.push(node.id);
                    // Dropped here and again by the row, which reads the bit
                    // set beside it ([`C::SCROLL_PROJECTIVE`]).
                    carried.visibility = None;
                    pass.seen.insert(C::SCROLL_PROJECTIVE);
                    // This drop and one term of `damage_before` cover for
                    // each other: `old.scroll_offset != node.scroll_offset`
                    // there has already made the damage of this delta
                    // inexact, so neither reader of the damage gets to the
                    // index between here and the row. Without this drop,
                    // or without that term, every delta of the suite gives
                    // what it gives now; without both, the damage of a
                    // scroll under a perspective is read off bounds no
                    // offset moved. `a_scroll_under_a_perspective_drops_
                    // the_culling_index` (`tests::change`) holds the two
                    // together, by the damage it reads, and neither alone.
                } else {
                    let dx = f64::from(old.scroll_offset.x) - f64::from(node.scroll_offset.x);
                    let dy = f64::from(old.scroll_offset.y) - f64::from(node.scroll_offset.y);
                    // The bounds to move are of what is drawn: through the
                    // transform a layer presents, of this box or of one
                    // above it, where it is not the style's.
                    let drawn = if self.compositor.has_presentation() {
                        let (parent, _, _, ctx_3d) =
                            self.compute_ancestor_state(old, true, fixed).0;
                        parent.then(self.resolved_page_transform_at(
                            old,
                            old.layout,
                            ctx_3d.blocks_3d,
                            ctx_3d.parent_perspective,
                            None,
                        ))
                    } else {
                        transform
                    };
                    let [a, b, c, d, _, _] = drawn.0;
                    pass.scroll_translations.push((
                        node.id,
                        [
                            f64::from(a) * dx + f64::from(c) * dy,
                            f64::from(b) * dx + f64::from(d) * dy,
                        ],
                    ));
                }
            }
            // The primitives stay where they are: every extracted node is
            // rebuilt below, and that rebuild overwrites the slots it still
            // has and retires the ones it does not. Dropping them here would
            // only mean taking each one out of `ordered` and putting it back.
            #[cfg(debug_assertions)]
            pass.fresh.push(node.id);
            let candidate = may_be_dest_group(&node);
            self.retain_compositor_requests(&node);
            let replaced = self.nodes.insert(node.id, Arc::new(node));
            self.dest_group_candidates -=
                usize::from(replaced.is_some_and(|old| may_be_dest_group(&old)));
            self.dest_group_candidates += usize::from(candidate);
        }
    }

    /// Every record is in place: placements read from here on see them.
    fn place_records(
        &mut self,
        #[cfg_attr(not(debug_assertions), allow(unused_variables))] pass: &mut DeltaPass,
    ) {
        // The tables that entered the delta are in `carried`, and no read
        // builds others before this: tables built from records half
        // written would be held for the rest of the pass, and nothing
        // voids them.
        #[cfg(debug_assertions)]
        debug_assert!(
            self.held_projection().is_none(),
            "projection tables were built before the delta's records were in place"
        );
        // A fresh record stands where its frames place it, to the bit, or a
        // move kept above it would place it off by the difference.
        #[cfg(debug_assertions)]
        if self.placement_live && self.nodes.len() <= RETAINED_AUDIT_LIMIT {
            for id in std::mem::take(&mut pass.fresh) {
                let node = self.nodes.get(&id).expect("inserted above");
                // The document is the page: its origin is the page's.
                if matches!(node.kind.as_ref(), NodeKind::Document) {
                    continue;
                }
                let placed = self.placed_origin(node);
                assert_eq!(
                    placed.map(f32::to_bits),
                    [node.layout.x, node.layout.y].map(f32::to_bits),
                    "{id:?}: a fresh record is not where its frames place it"
                );
            }
        }
    }

    /// What follows from the moves once the records are in place: what is
    /// built again where it stands now, and how far the culling bounds
    /// under each root move.
    fn settle_moves(
        &mut self,
        pass: &mut DeltaPass,
        stood: &NodeMap<[f32; 2]>,
        track_shifts: bool,
    ) -> Settled {
        // What a move does not carry: a node that built from where it stands
        // is built again where it stands now, and the culling bounds of what
        // does not follow its root are derived again.
        let moved_set: NodeSet = pass.layout_moves.iter().copied().collect();
        let under_move = |nodes: &SceneNodes, id: StableNodeId, inclusive: bool| {
            let mut cursor = if inclusive {
                Some(id)
            } else {
                nodes.get(&id).and_then(|node| node.parent)
            };
            let mut depth = 0;
            while let Some(at) = cursor {
                if moved_set.contains(&at) {
                    return true;
                }
                depth += 1;
                if depth > MAX_ANCESTOR_DEPTH {
                    return false;
                }
                cursor = nodes.get(&at).and_then(|node| node.parent);
            }
            false
        };
        if !moved_set.is_empty() {
            for &id in &self.origin_bound {
                if under_move(&self.nodes, id, true) {
                    pass.changed.push(id);
                }
            }
            if !self.offset_bound.is_empty() {
                pass.changed.extend(
                    pass.layout_moves
                        .iter()
                        .copied()
                        .filter(|id| self.offset_bound.contains(id)),
                );
            }
        }
        let unfollowing_moved: Vec<StableNodeId> = if moved_set.is_empty() || !track_shifts {
            Vec::new()
        } else {
            self.unfollowing
                .iter()
                .copied()
                .filter(|&id| under_move(&self.nodes, id, false))
                .collect()
        };
        // How far each root moved, less what the nearest moved root above it
        // already moves it by in the culling index.
        let layout_shifts: Vec<(StableNodeId, Option<[f64; 2]>)> = {
            let total: NodeMap<[f64; 2]> = stood
                .iter()
                .filter_map(|(&id, &stood)| {
                    let [x, y] = self.placed_origin_mut(id)?;
                    Some((
                        id,
                        [
                            f64::from(x) - f64::from(stood[0]),
                            f64::from(y) - f64::from(stood[1]),
                        ],
                    ))
                })
                .collect();
            total
                .iter()
                .map(|(&id, &[dx, dy])| {
                    // A fixed box stands where no root above it moves it.
                    // The index gives the same answer without asking, for a
                    // box the runtime laid out: a fixed box is measured from
                    // the page, so it is in `unfollowing`; under a moved
                    // root it is in `unfollowing_moved`, and every bound
                    // under it is derived again after the shifts, whatever
                    // a root below it was shifted by. The walk stops here so
                    // that a fixed box a producer measures from its parent
                    // is not shifted with the root above it.
                    let mut cursor = self.nodes.get(&id).and_then(|node| {
                        (!SceneTraits::has(node, SceneTraits::FIXED))
                            .then_some(node.parent)
                            .flatten()
                    });
                    let mut above = [0.0f64, 0.0];
                    while let Some(at) = cursor {
                        if let Some(&shift) = total.get(&at) {
                            above = shift;
                            break;
                        }
                        cursor = self.nodes.get(&at).and_then(|node| {
                            (!SceneTraits::has(node, SceneTraits::FIXED))
                                .then_some(node.parent)
                                .flatten()
                        });
                    }
                    // The shift is on the page, before the transforms above
                    // the root: its subtree's drawn bounds move by it
                    // through their linear part. A root's own transform is
                    // about where it stands, so it moves with it and does
                    // not take part. Under a projection the bounds do not
                    // move by any one offset: they are derived again.
                    let (dx, dy) = (dx - above[0], dy - above[1]);
                    let inherited = self
                        .nodes
                        .get(&id)
                        .map_or(AffineTransform::IDENTITY, |node| {
                            let fixed = SceneTraits::has(node, SceneTraits::FIXED);
                            self.compute_ancestor_state(node, true, fixed).0.0
                        });
                    if inherited.is_projective() {
                        return (id, None);
                    }
                    let [a, b, c, d, _, _] = inherited.0;
                    let shift = if [a, b, c, d] == [1.0, 0.0, 0.0, 1.0] {
                        [dx, dy]
                    } else {
                        [
                            f64::from(a) * dx + f64::from(c) * dy,
                            f64::from(b) * dx + f64::from(d) * dy,
                        ]
                    };
                    (id, Some(shift))
                })
                .collect()
        };
        Settled {
            unfollowing_moved,
            layout_shifts,
        }
    }

    /// Binds each sticky box whose scrollers may have changed again.
    /// Whether there was any.
    fn bind_sticky(&mut self, pass: &mut DeltaPass) -> bool {
        pass.rebind_sticky.sort_unstable();
        pass.rebind_sticky.dedup();
        let sticky_rebound = !pass.rebind_sticky.is_empty();
        for id in std::mem::take(&mut pass.rebind_sticky) {
            if self.nodes.get(&id).is_some_and(|node| {
                node.source_style.layout.position == nana_ui_core::PositionSpec::Sticky
            }) {
                let mut cursor = self.nodes.get(&id).and_then(|node| node.parent);
                let parents: Vec<_> = std::iter::from_fn(|| {
                    let id = cursor?;
                    let node = self.nodes.get(&id)?;
                    let style = &node.source_style.layout;
                    cursor = if style.overflow_x.clips()
                        || style.overflow_y.clips()
                        || SceneTraits::has(node, SceneTraits::FIXED)
                    {
                        None
                    } else {
                        node.parent
                    };
                    Some(id)
                })
                .collect();
                self.sticky_nodes.bind(id, parents.into_iter());
            } else {
                self.sticky_nodes.remove(id);
            }
        }
        sticky_rebound
    }

    /// Puts the node order right, builds the primitives of what changed
    /// again and sorts them. What was built again, in order.
    fn rebuild_primitives(
        &mut self,
        pass: &mut DeltaPass,
        carried: &SceneDerived,
        settled: &Settled,
        order_rebuilt: bool,
        sticky_rebound: bool,
    ) -> Vec<StableNodeId> {
        self.compositor.last_store_revision = None;
        self.compositor_projection_dirty =
            self.compositor.has_presentation() && pass.scroll_translations.is_empty();
        if order_rebuilt {
            self.rebuild_document_order();
            for held in self.primitives.values_mut() {
                if let Some(order) = self.node_order.get(&held.primitive.node) {
                    held.primitive.document_order = *order;
                }
            }
        }
        let mut rebuild = std::mem::take(&mut pass.changed);
        if !pass.reclassified_roots.is_empty() {
            pass.changes.order_reclassified = true;
            // Not extracted in this delta, or it would not be kept as it
            // was: each is built again itself, and so is what it holds.
            let hung = pass.subtree_rebuild.len();
            collect_visual_dependents(
                &self.nodes,
                &pass.reclassified_roots,
                &mut pass.subtree_rebuild,
            );
            rebuild.extend_from_slice(&pass.subtree_rebuild[hung..]);
        }
        if !pass.subtree_rebuild.is_empty() {
            if pass.damage.exact {
                if let Some(pre_vis) = carried.visibility.as_ref() {
                    for &root in &pass.subtree_rebuild {
                        match pre_vis.subtree_bounds(root) {
                            Some(rect) => {
                                pass.damage.rect = damage::union_scene_rect(pass.damage.rect, rect);
                                push_once(
                                    root,
                                    &mut pass.damage.post_subtrees,
                                    &mut pass.damage.post_subtrees_set,
                                );
                            }
                            None => {
                                pass.damage.exact = false;
                                break;
                            }
                        }
                    }
                } else {
                    pass.damage.exact = false;
                }
            }
            let extracted: NodeSet = rebuild.iter().copied().collect();
            for root in std::mem::take(&mut pass.subtree_rebuild) {
                collect_unextracted_descendants(&self.nodes, root, &extracted, &mut rebuild);
            }
        }
        let mut rebuilding: HashSet<_> = rebuild.iter().copied().collect();
        rebuild.retain(|id| rebuilding.remove(id));
        if pass.seen.intersects(UNBOUNDED)
            || !settled.unfollowing_moved.is_empty()
            || !pass.scroll_translations.is_empty()
            || sticky_rebound
        {
            pass.damage.exact = false;
        }
        if pass.damage.exact
            && let Some(pre_vis) = carried.visibility.as_ref()
        {
            pass.damage.post_nodes.reserve(rebuild.len());
            for &id in &rebuild {
                if !pass.damage.children_only.contains(&id)
                    && !pass.damage.post_nodes_set.contains(&id)
                    && !pass.damage.post_subtrees_set.contains(&id)
                {
                    match pre_vis.node_bounds(id) {
                        Some(rect) => {
                            pass.damage.rect = damage::union_scene_rect(pass.damage.rect, rect);
                            // `rebuild` is already deduplicated above and nothing reads
                            // `post_nodes_set` after this loop.
                            pass.damage.post_nodes.push(id);
                        }
                        None => {
                            pass.damage.exact = false;
                            break;
                        }
                    }
                }
            }
        }
        // `self.nodes` is final by now and nothing below moves it, which
        // is the whole precondition for reusing what a parent projects.
        self.rebuild_scratch.begin();
        for &id in &rebuild {
            // How many primitives a box owns after its rebuild is nothing
            // the projection tables read: of the primitives they hold only
            // the placed clip chains, each under the build of the primitive
            // it was placed for, and a rebuild gives every primitive it
            // writes another.
            pass.rebuilt_primitives += self.rebuild_node_primitives(id, &mut pass.changes);
        }
        self.rebuild_scratch.end();
        #[cfg(debug_assertions)]
        if self.nodes.len() <= RETAINED_AUDIT_LIMIT {
            let mut audit_changes = DeltaChanges::default();
            // One this delta named to build again is not kept as it was,
            // and what it painted was its to change: a box above it that
            // bakes another opacity gives it paint. What it came to is
            // what the build above wrote. Under a move that is held by
            // `audit_moved_primitives`, against every node built again,
            // and anywhere by the tests that compare a scene with one
            // built cold. The rest are held here.
            let rebuilt: HashSet<_> = rebuild.iter().copied().collect();
            for &id in &pass.kept_unpainted {
                if rebuilt.contains(&id) {
                    continue;
                }
                assert_eq!(
                    self.rebuild_node_primitives(id, &mut audit_changes),
                    0,
                    "{id:?} {KEPT_UNPAINTED_PAINTS}"
                );
            }
        }
        // Rebuilt nodes re-enter `ordered` at their own key, so a reorder is
        // only needed when keys the delta did not touch also moved.
        if pass.seen.intersects(reads::PAINT_ORDER) {
            self.sort_primitives();
        }
        rebuild
    }

    /// Sets aside each derived artifact the delta voided: the artifact's
    /// row of the table ([`change::reads`]) against what the delta changed.
    fn void_derived(
        &self,
        pass: &mut DeltaPass,
        carried: &mut SceneDerived,
        rebuild: &[StableNodeId],
    ) {
        if !rebuild.is_empty() {
            pass.seen.insert(C::REBUILT);
        }
        if pass.changes.structure_changed {
            pass.seen.insert(C::PRIMITIVE_STRUCTURE);
        }
        let seen = pass.seen;
        if seen.intersects(reads::EXTENDED_COLOR) {
            carried.extended_color = None;
        }
        if seen.intersects(reads::FRAME_PLAN) {
            carried.frame_plan = None;
        } else if pass.changes.frame_plan_resources_changed
            && carried
                .frame_plan
                .as_ref()
                .is_some_and(|plan| !plan.summaries_match(self))
        {
            // Not a row of the table: the plan is the same shape, and is
            // set aside only if a resource it names is another.
            carried.frame_plan = None;
        }
        if seen.intersects(reads::CULLING_INDEX) {
            carried.visibility = None;
        }
        if seen.intersects(reads::PROJECTION_TABLES) {
            carried.projection = None;
        }
    }

    /// Stores what is left of the artifacts, with the culling index
    /// patched for what moved and what was built again, and reports the
    /// damage.
    fn patch_culling(
        &mut self,
        pass: &mut DeltaPass,
        mut carried: SceneDerived,
        settled: &Settled,
        rebuild: &[StableNodeId],
    ) {
        if let Some(mut visibility_arc) = carried.visibility.take() {
            // Make sure retained frame_plan / extended_color are in `self.derived`
            // while visibility refreshes bounds via `derived_projection()`.
            self.store_derived(carried);
            let visibility = Arc::make_mut(&mut visibility_arc);
            // Every translation goes in before any bound is derived again:
            // a derived bound is already where it stands, and a shift
            // after it would move it twice.
            //
            // A moved subtree's bounds move with its root, less what a
            // moved root above it already moved them by.
            for &(root, shift) in &settled.layout_shifts {
                if let Some(shift) = shift
                    && shift != [0.0, 0.0]
                {
                    visibility.translate_subtree(root, shift);
                }
            }
            for &(root, offset) in &pass.scroll_translations {
                visibility.translate_subtree(root, offset);
            }
            // Sticky branches do not follow the ancestor's uniform shift.
            // Refresh their retained culling bounds, leaving unrelated
            // primitives and the compiled frame plan in place.
            for &(root, _) in &pass.scroll_translations {
                for id in self.sticky_nodes.affected(root) {
                    visibility.update(self, &[id]);
                    visibility.refresh_subtree(self, id);
                }
                // Nor do boxes that escape the scroller (#201).
                for &id in &self.escaped_nodes {
                    if id != root && self.node_descends_from(id, root) {
                        visibility.update(self, &[id]);
                        visibility.refresh_subtree(self, id);
                    }
                }
            }
            // A moved root's own primitives are not under it, and what is
            // under it measured from a frame above it (or sticking to a
            // scroller above it) did not move with it.
            if !pass.layout_moves.is_empty() {
                visibility.update(self, &pass.layout_moves);
                for &id in &settled.unfollowing_moved {
                    visibility.update(self, &[id]);
                    visibility.refresh_subtree(self, id);
                }
            }
            for &(root, shift) in &settled.layout_shifts {
                if shift.is_none() {
                    visibility.refresh_subtree(self, root);
                }
            }
            if pass.seen.intersects(C::HANDS_DOWN_TRANSFORM) {
                // An ancestor's projection moved, and its retained
                // descendants are not in `rebuild`, so their bounds have to
                // be re-derived — but only under the roots that moved, and
                // from the plan this index already holds rather than a new
                // one. Which primitives sit under those roots did not
                // change, and that is the half rebuilding would pay for
                // again.
                for &root in &pass.inherited_roots {
                    visibility.refresh_subtree(self, root);
                }
            }
            visibility.update(self, rebuild);
            if pass.damage.exact {
                for &id in &pass.damage.post_nodes {
                    match visibility.node_bounds(id) {
                        Some(rect) => {
                            pass.damage.rect = damage::union_scene_rect(pass.damage.rect, rect)
                        }
                        None => {
                            pass.damage.exact = false;
                            break;
                        }
                    }
                }
                if pass.damage.exact {
                    for &root in &pass.damage.post_subtrees {
                        match visibility.subtree_bounds(root) {
                            Some(rect) => {
                                pass.damage.rect = damage::union_scene_rect(pass.damage.rect, rect);
                            }
                            None => {
                                pass.damage.exact = false;
                                break;
                            }
                        }
                    }
                }
            }
            self.set_derived_visibility(visibility_arc);
        } else {
            self.store_derived(carried);
            if pass.damage.exact {
                for &id in &pass.damage.post_nodes {
                    match self.node_primitive_bounds_exact(id) {
                        Some(rect) => {
                            pass.damage.rect = damage::union_scene_rect(pass.damage.rect, rect)
                        }
                        None => {
                            pass.damage.exact = false;
                            break;
                        }
                    }
                }
                if pass.damage.exact {
                    for &root in &pass.damage.post_subtrees {
                        match self.subtree_primitive_bounds_exact(root) {
                            Some(rect) => {
                                pass.damage.rect = damage::union_scene_rect(pass.damage.rect, rect);
                            }
                            None => {
                                pass.damage.exact = false;
                                break;
                            }
                        }
                    }
                }
            }
        }
        // What the delta gathered is what a reader outside is told changed.
        self.drawn_content_changed(
            if pass.damage.exact {
                DrawnExtent::Within(pass.damage.rect)
            } else {
                DrawnExtent::Everything
            },
            pass.seen,
        );
    }

    fn node_primitive_bounds_exact(&self, id: StableNodeId) -> Option<SceneRect> {
        let mut combined = damage::EMPTY_SCENE_RECT;
        let start = PrimitiveId { node: id, slot: 0 };
        let end = PrimitiveId {
            node: id,
            slot: u64::MAX,
        };
        for (&pid, _) in self.primitives.range(start..=end) {
            let rect = visibility::exact_primitive_rect(self, pid)?;
            combined = damage::union_scene_rect(combined, rect);
        }
        Some(combined)
    }

    fn subtree_primitive_bounds_exact(&self, root: StableNodeId) -> Option<SceneRect> {
        let mut combined = damage::EMPTY_SCENE_RECT;
        let mut stack = vec![root];
        let mut visited = NodeSet::default();
        while let Some(id) = stack.pop() {
            if !visited.insert(id) {
                continue;
            }
            combined = damage::union_scene_rect(combined, self.node_primitive_bounds_exact(id)?);
            if let Some(node) = self.nodes.get(&id) {
                stack.extend(node.children.iter().copied());
            }
        }
        Some(combined)
    }
}

fn children_only_add_remove(
    old: &[StableNodeId],
    new: &[StableNodeId],
    removed: &NodeSet,
    added: &NodeSet,
) -> bool {
    let mut old_kept = old.iter().copied().filter(|id| !removed.contains(id));
    let mut new_kept = new.iter().copied().filter(|id| !added.contains(id));
    loop {
        match (old_kept.next(), new_kept.next()) {
            (Some(a), Some(b)) if a == b => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

fn only_children_changed(old: &ExtractedNode, new: &ExtractedNode) -> bool {
    new.eq_ignoring_children(old)
}

fn collect_unextracted_descendants(
    nodes: &SceneNodes,
    root: StableNodeId,
    extracted: &NodeSet,
    out: &mut Vec<StableNodeId>,
) {
    let Some(node) = nodes.get(&root) else {
        return;
    };
    for &child in node.children.iter() {
        if !extracted.contains(&child) {
            out.push(child);
        }
        collect_unextracted_descendants(nodes, child, extracted, out);
    }
}

/// The kept boxes outside the subtrees of `roots` that hang, by a visual
/// parent of their own, from somewhere inside one: `VisualParent::Modal` of a
/// frame, a node or an overlay under it. Their paint-order keys run through
/// the same boxes as the keys of what the subtrees hold.
///
/// One pass over the node table and, for each box that names a visual parent,
/// one walk up its visual ancestors: the table size plus the named links times
/// their depth. It runs only in a delta that reclassified a kept box, so a
/// delta that did not pays nothing for it.
fn collect_visual_dependents(
    nodes: &SceneNodes,
    roots: &[StableNodeId],
    out: &mut Vec<StableNodeId>,
) {
    let mut inside = NodeSet::default();
    let mut pending = roots.to_vec();
    while let Some(id) = pending.pop() {
        if inside.insert(id)
            && let Some(node) = nodes.get(&id)
        {
            pending.extend(node.children.iter().copied());
        }
    }
    for (&id, node) in nodes.iter() {
        if inside.contains(&id) {
            continue;
        }
        let hangs_inside = [node.visual_parent, node.overlay_visual_parent]
            .into_iter()
            .flatten()
            .filter_map(visual_parent_to_node)
            .any(|start| {
                visual_ancestor_nodes(nodes, start).any(|(vn, _)| inside.contains(&vn.node_id()))
            });
        if hangs_inside {
            out.push(id);
        }
    }
}

#[derive(PartialEq)]
pub(super) enum InheritedComponentClip {
    Descendants(LayoutBox),
    ModalFrame {
        surface: LayoutBox,
        body: LayoutBox,
        body_root: Option<StableNodeId>,
    },
}

/// The clip `node`'s component cuts what it holds to. A record with a modal
/// frame is the one classified as clipping each child differently
/// ([`SceneTraits::of`]), so the frame is asked of the record itself.
pub(super) fn inherited_component_clip(node: &ExtractedNode) -> Option<InheritedComponentClip> {
    if let Some(modal) = node
        .widget_paint
        .as_deref()
        .and_then(|w| w.modal_frame.as_ref())
    {
        return Some(InheritedComponentClip::ModalFrame {
            surface: modal.surface,
            body: modal.body,
            body_root: modal.body_root,
        });
    }
    node.widget_paint
        .as_deref()
        .is_some_and(|w| w.clips_descendants)
        .then(|| InheritedComponentClip::Descendants(UiScene::record_box(node)))
}

pub(super) fn inherited_layout_changed(
    old: &Arc<nana_ui_core::LayoutStyle>,
    new: &Arc<nana_ui_core::LayoutStyle>,
) -> bool {
    !(Arc::ptr_eq(old, new) || old.eq_ignoring_opacity(new))
}

/// Whether `new` hands its subtree something `old` did not: a box, a
/// style a descendant's projection inherits, a component clip, the branch
/// its children hang from.
pub(super) fn subtree_inheritance_changed(old: &KeptNode, new: Classified<'_>) -> bool {
    old.layout != new.layout
        || inherited_layout_changed(&old.source_style.layout, &new.source_style.layout)
        || inherited_component_clip(old) != inherited_component_clip(&new)
        || old.visual_parent != new.visual_parent
        || old.overlay_visual_parent != new.overlay_visual_parent
        || old.traits().contains(SceneTraits::SPLITS_CHILDREN)
            != new.traits().contains(SceneTraits::SPLITS_CHILDREN)
}

/// The opacity this node multiplies into every descendant's primitive.
///
/// A group composites its subtree as one layer, so its own opacity is applied
/// there once and never reaches a descendant's primitive.
pub(super) fn inherited_opacity(nodes: &SceneNodes, node: &KeptNode) -> f32 {
    if is_opacity_group(nodes, node) {
        1.0
    } else {
        local_opacity(node)
    }
}

/// Two answers the primitive-rebuild pass keeps asking for: what a node
/// inherits from the chain above it, and where that chain puts it in paint
/// order. A container style change rebuilds every descendant, and a node owns
/// several primitives, so both are asked many times for the same parent.
///
/// The answers about one node are single entries: the pass walks the subtree
/// in order, so the next question almost always has the same answer as the
/// last, and comparing two words beats hashing. The answers about the chain
/// above a node are kept per ancestor instead, because a chain of only
/// children asks a different parent every time and a one-entry cache would
/// walk the whole chain again for each of them.
///
/// Deliberately not stamped and not always on. It is filled only while
/// `apply_delta` rebuilds primitives — where `self.nodes` and `self.node_order`
/// are already final and cannot move under it — and emptied on the way out.
#[derive(Default, Debug)]
pub(super) struct RebuildScratch {
    pub(super) active: bool,
    pub(super) ancestor_state: Option<(AncestorStateKey, AncestorState)>,
    /// The paint-order stack of the node being rebuilt, shared by all of its
    /// primitives.
    pub(super) order_stack: Option<(StableNodeId, GroupPrefix)>,
    /// Every node's paint-order prefix the pass has asked for: siblings share
    /// their parent's, and a node's is its parent's plus its own entry. See
    /// [`group_prefix_memo`].
    pub(super) group_prefixes: HashMap<VisualNode, GroupPrefix>,
    /// Whether a node is inside a rasterized SVG, or in flow inside an icon,
    /// for every node the pass has walked through. See [`ancestor_answer`].
    pub(super) in_rasterized_svg: NodeMap<bool>,
    pub(super) in_icon_visual: NodeMap<bool>,
    /// The nodes an [`ancestor_answer`] walk passed, reused across walks.
    pub(super) walk: Vec<StableNodeId>,
    /// What each parent hands a plain child (logical build pass). See
    /// [`UiScene::handed_down_mut`].
    pub(super) handed_down: NodeMap<Option<AncestorState>>,
}

impl RebuildScratch {
    pub(super) fn begin(&mut self) {
        self.active = true;
        self.ancestor_state = None;
        self.order_stack = None;
        self.group_prefixes.clear();
        self.in_rasterized_svg.clear();
        self.in_icon_visual.clear();
        self.handed_down.clear();
    }

    pub(super) fn end(&mut self) {
        self.active = false;
        self.ancestor_state = None;
        self.order_stack = None;
        self.group_prefixes = HashMap::default();
        self.in_rasterized_svg = NodeMap::default();
        self.in_icon_visual = NodeMap::default();
        self.walk = Vec::new();
        self.handed_down = NodeMap::default();
    }
}
