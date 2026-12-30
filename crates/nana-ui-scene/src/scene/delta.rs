//! Applying an extraction delta: removals, moves, rebases and re-extraction.

use super::change::{self, ChangeSet, ChangeSet as C, reads};
use super::component_text::{AdjacentText, TextOverChildren};
use super::*;

/// The changes whose damage no pair of bounds read before and after says:
/// what they redraw is found from the scene as a whole.
const UNBOUNDED: ChangeSet = C::STACKING.or(C::PAINTER_PRESENCE).or(C::STICKY_GEOMETRY);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SceneDelta {
    /// The records the scene did not hold, in the order they were applied.
    pub added: Vec<StableNodeId>,
    /// The order the scene paints in is another: a reason of the row the
    /// paint order is sorted again for was gathered.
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
    /// The rows of the projection tables the delta makes stale.
    stale: super::rows::StaleRows,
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
    /// Safe shared runs applied this pass and the exact page-space
    /// translation their subtrees' culling bounds take.
    move_run_shifts: Vec<(Arc<MoveRunShared>, [f64; 2])>,
    move_run_member_shifts: Vec<(StableNodeId, [f64; 2])>,
    retired_move_runs: Vec<u64>,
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
            stale: super::rows::StaleRows::default(),
            changed: Vec::new(),
            inherited_roots: HashSet::new(),
            rebind_sticky: Vec::new(),
            subtree_rebuild: Vec::new(),
            reclassified_roots: Vec::new(),
            scroll_translations: Vec::new(),
            layout_moves: Vec::new(),
            move_run_shifts: Vec::new(),
            move_run_member_shifts: Vec::new(),
            retired_move_runs: Vec::new(),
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
pub(super) fn follows_parent(node: &SceneNodeMeta) -> bool {
    node.layout_frame == LayoutFrame::Parent && node.position != nana_ui_core::PositionSpec::Sticky
}

impl Standing {
    fn of(node: &SceneNodeMeta) -> Self {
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

/// Whether replacing `old` with `fresh` changes the coordinate space or
/// clipping handed to its descendants in a way a shared run's relative
/// translation cannot assume across the same delta.
fn run_handed_space_changed(old: &SceneNodeMeta, fresh: &SceneNodeMeta) -> bool {
    let transforms = |node: &SceneNodeMeta| {
        node.transforms().map(|meta| {
            (
                meta.transforms_hash,
                meta.scene_transforms
                    .map(|transform| transform.0.map(f32::to_bits)),
            )
        })
    };
    old.parent != fresh.parent
        || old.layout_frame != fresh.layout_frame
        || old.scroll_offset != fresh.scroll_offset
        || old.position != fresh.position
        || old.overflow != fresh.overflow
        || old.traits != fresh.traits
        || transforms(old) != transforms(fresh)
        || old.sticky_meta().map(|meta| meta.sticky_edges_hash)
            != fresh.sticky_meta().map(|meta| meta.sticky_edges_hash)
        || old.clip_meta().map(|meta| {
            (
                meta.clip_path.as_ref(),
                meta.uniform_border_radius,
                meta.paint_border_radii.as_ref(),
            )
        }) != fresh.clip_meta().map(|meta| {
            (
                meta.clip_path.as_ref(),
                meta.uniform_border_radius,
                meta.paint_border_radii.as_ref(),
            )
        })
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
        self.apply_delta_parts(extracted, moved, [], [], removals)
    }

    /// [`Self::apply_delta_with_moves`] with exact origin-only sibling runs.
    /// Repeated updates of one stable run reuse its retained placement and
    /// only append the new translation.
    pub fn apply_delta_with_move_runs(
        &mut self,
        extracted: impl IntoIterator<Item = ExtractedNode>,
        moved: impl IntoIterator<Item = ExtractedMove>,
        runs: impl IntoIterator<Item = ExtractedMoveRun>,
        retired_runs: impl IntoIterator<Item = u64>,
        removals: impl IntoIterator<Item = StableNodeId>,
    ) -> SceneDelta {
        self.apply_delta_parts(extracted, moved, runs, retired_runs, removals)
    }

    fn apply_delta_parts(
        &mut self,
        extracted: impl IntoIterator<Item = ExtractedNode>,
        moved: impl IntoIterator<Item = ExtractedMove>,
        runs: impl IntoIterator<Item = ExtractedMoveRun>,
        retired_runs: impl IntoIterator<Item = u64>,
        removals: impl IntoIterator<Item = StableNodeId>,
    ) -> SceneDelta {
        let mut carried = self.take_derived().unwrap_or_default();
        #[cfg(debug_assertions)]
        let instance_entered = self.instance;
        #[cfg(any(test, feature = "test-counters"))]
        let entered = super::derived_counts::Entered::of(
            super::derived_counts::Pass::Delta,
            &carried,
            self.change_revision(),
        );
        let removals: Vec<StableNodeId> = removals.into_iter().collect();
        let mut moved: Vec<ExtractedMove> = moved.into_iter().collect();
        let extracted: Vec<ExtractedNode> = extracted.into_iter().collect();
        let runs: Vec<ExtractedMoveRun> = runs.into_iter().collect();
        let retired_runs: Vec<u64> = retired_runs.into_iter().collect();

        let mut pass = DeltaPass::entering(&carried);
        pass.retired_move_runs = retired_runs.clone();
        // What is kept of each, made once: every pass before the records are
        // replaced asks what they will be of the same ones that replace them.
        let fresh: Vec<Arc<SceneNodeMeta>> = extracted
            .iter()
            .map(|node| Arc::new(SceneNodeMeta::from_extracted(node)))
            .collect();
        let (replaced_nodes, tainted_ancestors, origin_changed) =
            self.prepare_move_runs(&removals, &moved, &fresh, &retired_runs);
        let safe_runs =
            self.classify_move_runs(&runs, &mut moved, &replaced_nodes, &tainted_ancestors);
        self.damage_before(&mut pass, &carried, &removals, &moved, &fresh, &safe_runs);
        self.remove_records(&mut pass, removals);
        // Where each record that may move stands before anything in this
        // delta is written, when there are culling bounds to move: a root's
        // shift is measured against it.
        let track_shifts = carried.visibility.is_some();
        let stood = self.stood(&carried, &moved, &extracted);
        self.apply_moves(&mut pass, moved);
        self.apply_safe_move_runs(&mut pass, safe_runs, track_shifts, &origin_changed);
        self.replace_records(&mut pass, &mut carried, fresh);
        self.place_records(&mut pass);
        let settled = self.settle_moves(&mut pass, &stood, track_shifts);
        let sticky_rebound = self.bind_sticky(&mut pass);
        self.settle_inherited(&mut pass);
        let order_rebuilt = pass.seen.intersects(reads::NODE_ORDER);
        if pass.updated_nodes != 0 || pass.removed_nodes != 0 {
            let rebuild = self.rebuild_primitives(
                &mut pass,
                &carried,
                &settled,
                order_rebuilt,
                sticky_rebound,
                &extracted,
            );
            drop(extracted);
            self.void_derived(&mut pass, &mut carried, &rebuild);
            // Whatever names a place was set aside with the plan: the plan,
            // and the culling index made of it.
            if self.primitives.is_sparse()
                && carried.frame_plan.is_none()
                && carried.visibility.is_none()
            {
                self.compact_primitives();
            }
            self.patch_culling(&mut pass, carried, &settled, &rebuild);
        } else {
            self.store_derived(carried);
        }
        self.move_runs.clear_invalidated();
        #[cfg(any(test, feature = "test-counters"))]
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
        fresh: &[Arc<SceneNodeMeta>],
        runs: &[ExtractedMoveRun],
    ) {
        if let Some(pre_vis) = carried.visibility.as_ref() {
            let removed_set: NodeSet = removals
                .iter()
                .copied()
                .filter(|id| self.nodes.contains_key(id))
                .collect();
            let added_set: NodeSet = fresh
                .iter()
                .filter(|node| !self.nodes.contains_key(&node.id))
                .map(|node| node.id)
                .collect();
            for &id in &removed_set {
                if !pass.damage.exact {
                    break;
                }
                let old = &self.nodes[&id];
                if old.flags.contains(NodeMetaFlags::IS_DOCUMENT) || !old.children.is_empty() {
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
                if old.flags.contains(NodeMetaFlags::IS_DOCUMENT) {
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
            for node in fresh {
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
                    if old.flags.contains(NodeMetaFlags::IS_DOCUMENT)
                        || node.flags.contains(NodeMetaFlags::IS_DOCUMENT)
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
                        || old.position != node.position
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
                        let affects_subtree = subtree_inheritance_changed(old, node);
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
                } else if node.flags.contains(NodeMetaFlags::IS_DOCUMENT) {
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
            for run in runs {
                if !pass.damage.exact {
                    break;
                }
                let bounds = pre_vis.origin_run_bounds_before(run.id, &run.members);
                if let Some(bounds) = bounds {
                    pass.damage.rect = damage::union_scene_rect(pass.damage.rect, bounds);
                } else {
                    pass.damage.exact = false;
                }
            }
        } else if !runs.is_empty() {
            pass.damage.exact = false;
        }
    }

    /// Takes the removed records out, with what the scene holds of each.
    fn remove_records(&mut self, pass: &mut DeltaPass, removals: Vec<StableNodeId>) {
        for id in removals {
            if let Some(old) = self.nodes.remove(&id) {
                pass.seen.insert(C::REMOVED);
                pass.stale.under(id);
                // One that stays though what held it went reads no more of it.
                for &child in old.children.iter() {
                    pass.stale.under(child);
                }
                if !old.children.is_empty() {
                    pass.seen.insert(C::HANDS_DOWN.or(C::HANDS_DOWN_TRANSFORM));
                }
                if old.parent.is_some() || !old.children.is_empty() {
                    pass.seen.insert(C::HIERARCHY);
                }
                self.dest_group_candidates -= usize::from(may_be_dest_group(&old));
                if self.turned_away.remove(&id) == Some(true) {
                    // One that stays is no longer in what faces away.
                    pass.changed.extend(old.children.iter().copied());
                    pass.subtree_rebuild.extend(old.children.iter().copied());
                }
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
            node.apply_move(&moved);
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

    /// Fold any run touched by a replacing event back into ordinary node
    /// metadata before the old record is compared or removed. Extracting or
    /// changing a subtree above a run can alter transforms and clips, so all
    /// runs take that conservative path too.
    fn prepare_move_runs(
        &mut self,
        removals: &[StableNodeId],
        moved: &[ExtractedMove],
        fresh: &[Arc<SceneNodeMeta>],
        retired: &[u64],
    ) -> (NodeSet, NodeSet, NodeSet) {
        let mut origin_changed = NodeSet::default();
        for &id in retired {
            self.move_runs.materialize(&mut self.nodes, id);
        }
        for &id in removals {
            let mut cursor = Some(id);
            while let Some(at) = cursor {
                if let Some(run) = self.nodes.get(&at).and_then(|node| node.origin_run_id()) {
                    self.move_runs.materialize(&mut self.nodes, run);
                    break;
                }
                cursor = self.nodes.get(&at).and_then(|node| node.parent);
            }
        }
        for entry in moved {
            if let Some(old) = self.nodes.get(&entry.id)
                && (old.local_layout.x.to_bits() != entry.local_layout.x.to_bits()
                    || old.local_layout.y.to_bits() != entry.local_layout.y.to_bits()
                    || old.layout_frame != entry.layout_frame)
            {
                origin_changed.insert(entry.id);
            }
            let mut cursor = Some(entry.id);
            while let Some(at) = cursor {
                if let Some(run) = self.nodes.get(&at).and_then(|node| node.origin_run_id()) {
                    self.move_runs.materialize(&mut self.nodes, run);
                    break;
                }
                cursor = self.nodes.get(&at).and_then(|node| node.parent);
            }
        }
        // A replaced descendant can change what a run member owns or reads.
        for entry in fresh {
            let mut cursor = Some(entry.id);
            while let Some(id) = cursor {
                if let Some(run) = self.nodes.get(&id).and_then(|node| node.origin_run_id()) {
                    self.move_runs.materialize(&mut self.nodes, run);
                    break;
                }
                cursor = self.nodes.get(&id).and_then(|node| node.parent);
            }
        }
        let mut replaced_nodes = NodeSet::default();
        let mut tainted_ancestors = NodeSet::default();
        let mut altered_ancestors = NodeSet::default();
        for entry in fresh {
            replaced_nodes.insert(entry.id);
            let Some(old) = self.nodes.get(&entry.id) else {
                continue;
            };
            if old.local_layout.x.to_bits() != entry.local_layout.x.to_bits()
                || old.local_layout.y.to_bits() != entry.local_layout.y.to_bits()
                || old.layout_frame != entry.layout_frame
                || old.parent != entry.parent
            {
                origin_changed.insert(entry.id);
            }
            if old.local_layout != entry.local_layout
                || old.layout_frame != entry.layout_frame
                || old.transforms().map(|meta| {
                    (
                        meta.transforms_hash,
                        meta.scene_transforms
                            .map(|transform| transform.0.map(f32::to_bits)),
                    )
                }) != entry.transforms().map(|meta| {
                    (
                        meta.transforms_hash,
                        meta.scene_transforms
                            .map(|transform| transform.0.map(f32::to_bits)),
                    )
                })
                || old.scroll_offset != entry.scroll_offset
                || old.parent != entry.parent
            {
                altered_ancestors.insert(entry.id);
            }
            if run_handed_space_changed(old, entry) {
                let mut cursor = old.parent;
                while let Some(id) = cursor {
                    if !tainted_ancestors.insert(id) {
                        break;
                    }
                    cursor = self.nodes.get(&id).and_then(|node| node.parent);
                }
            }
        }
        let touched: NodeSet = removals
            .iter()
            .copied()
            .chain(moved.iter().map(|entry| entry.id))
            .chain(altered_ancestors)
            .collect();
        let active: Vec<_> = self.move_runs.run_ids().collect();
        for run in active {
            let Some(container) = self.move_runs.shared(run).map(|run| run.container) else {
                continue;
            };
            let mut cursor = Some(container);
            while let Some(id) = cursor {
                if touched.contains(&id) {
                    self.move_runs.materialize(&mut self.nodes, run);
                    break;
                }
                cursor = self.nodes.get(&id).and_then(|node| node.parent);
            }
        }
        (replaced_nodes, tainted_ancestors, origin_changed)
    }

    /// Separate runs that can retain shared placement from those that need
    /// the established per-record `ExtractedMove` path. A frame of several
    /// layout passes sends one run once per pass, in order: a member that
    /// falls back is one move, by all of them.
    fn classify_move_runs(
        &mut self,
        runs: &[ExtractedMoveRun],
        moved: &mut Vec<ExtractedMove>,
        replaced_nodes: &NodeSet,
        tainted_ancestors: &NodeSet,
    ) -> Vec<ExtractedMoveRun> {
        let mut shared = Vec::new();
        // Where each member that fell back stands in `moved`.
        let mut fallen: NodeMap<usize> = NodeMap::default();
        for run in runs {
            if self.move_runs.has_members(run.id, &run.members) {
                shared.push(run.clone());
                continue;
            }
            if self.move_runs.contains(run.id) {
                self.move_runs.materialize(&mut self.nodes, run.id);
            }
            for &member in run.members.iter() {
                self.move_runs.detach_containing(&mut self.nodes, member);
            }
            if self.can_share_move_run(run, replaced_nodes, tainted_ancestors) {
                shared.push(run.clone());
                continue;
            }
            let mut emitted = NodeSet::default();
            for &id in run.members.iter() {
                if !emitted.insert(id) {
                    continue;
                }
                if let Some(&at) = fallen.get(&id) {
                    let local_layout = &mut moved[at].local_layout;
                    local_layout.x += run.delta[0];
                    local_layout.y += run.delta[1];
                    continue;
                }
                let Some(node) = self.nodes.get(&id) else {
                    continue;
                };
                let mut local_layout = node.effective_local_layout();
                local_layout.x += run.delta[0];
                local_layout.y += run.delta[1];
                let mut layout = node.layout;
                layout.width = local_layout.width;
                layout.height = local_layout.height;
                fallen.insert(id, moved.len());
                moved.push(ExtractedMove {
                    id,
                    layout,
                    local_layout,
                    layout_frame: node.layout_frame,
                    extracted_layout: node.extracted_layout,
                });
            }
        }
        shared
    }

    /// Conservative eligibility for the shared placement path. Any record
    /// that rebuilds page-relative geometry, pins a viewport box, sticks,
    /// writes its own primitives or sits under a non-translation transform
    /// stays on the ordinary move path.
    fn can_share_move_run(
        &self,
        run: &ExtractedMoveRun,
        replaced_nodes: &NodeSet,
        tainted_ancestors: &NodeSet,
    ) -> bool {
        if run.members.len() < 2 {
            return false;
        }
        let mut unique = NodeSet::default();
        if run.members.iter().any(|&id| !unique.insert(id)) {
            return false;
        }
        let members: NodeSet = run.members.iter().copied().collect();
        let mut parent = None;
        for &id in run.members.iter() {
            let Some(node) = self.nodes.get(&id) else {
                return false;
            };
            if node.layout_frame != LayoutFrame::Parent
                || node.origin_run_id().is_some()
                || replaced_nodes.contains(&id)
                || record_on_page(node)
                || self.node_primitive_count(id) != 0
                || self.origin_bound.contains(&id)
                || self.offset_bound.contains(&id)
                || self.unfollowing.contains(&id)
                || self.escaped_nodes.contains(&id)
                || node.position == nana_ui_core::PositionSpec::Sticky
                || node.sticky_meta().is_some()
                || parent.is_some_and(|parent| Some(parent) != node.parent)
            {
                return false;
            }
            let mut cursor = node.parent;
            while let Some(at) = cursor {
                if tainted_ancestors.contains(&at) {
                    return false;
                }
                cursor = self.nodes.get(&at).and_then(|node| node.parent);
            }
            parent = node.parent;
            if parent.is_none() {
                return false;
            }
            let fixed = SceneTraits::has(node, SceneTraits::FIXED);
            let state = self.compute_ancestor_state(node, true, fixed).0;
            let context_3d = state.3;
            if context_3d.blocks_3d || context_3d.parent_perspective.is_some() {
                return false;
            }
            let inherited = state.0;
            let [a, b, c, d, _, _] = inherited.0;
            if [a, b, c, d] != [1.0, 0.0, 0.0, 1.0] {
                return false;
            }
        }
        let special = self
            .origin_bound
            .iter()
            .chain(&self.offset_bound)
            .chain(&self.unfollowing)
            .chain(&self.escaped_nodes);
        for &id in special {
            let mut cursor = Some(id);
            for _ in 0..MAX_ANCESTOR_DEPTH {
                let Some(at) = cursor else {
                    break;
                };
                if members.contains(&at) {
                    return false;
                }
                cursor = self.nodes.get(&at).and_then(|node| node.parent);
            }
        }
        true
    }

    fn apply_safe_move_runs(
        &mut self,
        pass: &mut DeltaPass,
        runs: Vec<ExtractedMoveRun>,
        track_shifts: bool,
        origin_changed: &NodeSet,
    ) {
        for run in runs {
            let existing = self.move_runs.shared(run.id).cloned();
            let container = existing
                .as_ref()
                .map(|shared| shared.container)
                .or_else(|| {
                    run.members
                        .first()
                        .and_then(|&id| self.nodes.get(&id))
                        .and_then(|node| node.parent)
                });
            // A zero page-space parent origin makes `fl(0 + local)` exactly
            // `local`. Runtime's origin-only delta is certified as the exact
            // `f32` increment of each member's local box, so the page-origin
            // shift is the same exact `f64` delta without a per-member walk.
            // If this delta changes the container or any ancestor's layout
            // origin, fall back to computing every member's actual origins.
            let zero_parent_origin = track_shifts
                && container.is_some_and(|container| {
                    let mut cursor = Some(container);
                    while let Some(id) = cursor {
                        if origin_changed.contains(&id) {
                            return false;
                        }
                        cursor = self.nodes.get(&id).and_then(|node| node.parent);
                    }
                    self.placed_origin_mut(container) == Some([0.0, 0.0])
                });
            let old_origins = (track_shifts && !zero_parent_origin).then(|| {
                run.members
                    .iter()
                    .map(|&id| (id, self.placed_origin_mut(id)))
                    .collect::<Vec<_>>()
            });
            let outcome = self.move_runs.apply(&mut self.nodes, &run);
            debug_assert_ne!(outcome, MoveRunApply::Fallback);
            let shared = self.move_runs.shared(run.id).cloned().or(existing);
            pass.seen.insert(ChangeSet::MOVED);
            pass.updated_nodes = pass.updated_nodes.saturating_add(run.members.len());
            for &member in run.members.iter() {
                pass.stale.under(member);
            }
            self.placement_live = true;
            if !track_shifts {
                continue;
            }
            if zero_parent_origin {
                pass.move_run_shifts.push((
                    Arc::clone(shared.as_ref().expect("the run")),
                    [f64::from(run.delta[0]), f64::from(run.delta[1])],
                ));
                continue;
            }
            let mut shifts = Vec::with_capacity(run.members.len());
            for (id, old) in old_origins.expect("tracked origins") {
                if let (Some(old), Some(new)) = (old, self.placed_origin_mut(id)) {
                    shifts.push((
                        id,
                        [
                            f64::from(new[0]) - f64::from(old[0]),
                            f64::from(new[1]) - f64::from(old[1]),
                        ],
                    ));
                }
            }
            let first = shifts.first().map(|(_, shift)| *shift);
            if shifts.len() == run.members.len()
                && first.is_some_and(|first| shifts.iter().all(|(_, shift)| *shift == first))
            {
                pass.move_run_shifts.push((
                    Arc::clone(shared.as_ref().expect("the run")),
                    first.expect("shifts"),
                ));
            } else {
                pass.damage.exact = false;
                pass.move_run_member_shifts.extend(shifts);
            }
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
        pass.stale.wrote(id, set);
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
        fresh: Vec<Arc<SceneNodeMeta>>,
    ) {
        for mut node in fresh {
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
            if let Some(old) = previous {
                // An icon under a node with text is placed by that text, and
                // is not extracted again with it.
                if AdjacentText::of(old) != AdjacentText::of(&node) {
                    pass.changed
                        .extend(node.children.iter().copied().filter(|child| {
                            self.nodes.get(child).is_some_and(|child| {
                                child.flags.contains(NodeMetaFlags::ALIGNS_TO_TEXT)
                            })
                        }));
                }
                // Text the parent paints is not painted by the child, which
                // is not extracted again with it either.
                if TextOverChildren::of(old) != TextOverChildren::of(&node) {
                    pass.changed
                        .extend(node.children.iter().copied().filter(|child| {
                            self.nodes.get(child).is_some_and(|child| {
                                child.flags.contains(NodeMetaFlags::IS_TEXT_NODE)
                            })
                        }));
                }
                // What comes out of a box that faces away, or into one, is
                // built again with what it holds.
                if old.parent != node.parent && !self.turned_away.is_empty() {
                    pass.subtree_rebuild.push(node.id);
                }
                Arc::make_mut(&mut node).slot_count = old.slot_count;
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
                    old,
                    old.layout,
                    ctx_3d.blocks_3d,
                    ctx_3d.parent_perspective,
                ));
                if transform.is_projective()
                    || old
                        .transforms()
                        .is_some_and(TransformMeta::has_css_perspective)
                {
                    pass.subtree_rebuild.push(node.id);
                    carried.visibility = None;
                    pass.seen.insert(C::SCROLL_PROJECTIVE);
                } else {
                    let dx = f64::from(old.scroll_offset.x) - f64::from(node.scroll_offset.x);
                    let dy = f64::from(old.scroll_offset.y) - f64::from(node.scroll_offset.y);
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
            #[cfg(debug_assertions)]
            pass.fresh.push(node.id);
            if node.hides_backface() {
                self.turned_away.entry(node.id).or_default();
            } else if self.turned_away.remove(&node.id) == Some(true) {
                pass.subtree_rebuild.push(node.id);
            }
            let candidate = may_be_dest_group(&node);
            self.retain_compositor_requests(&node);
            let replaced = self.nodes.insert(node.id, node);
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
                if node.flags.contains(NodeMetaFlags::IS_DOCUMENT) {
                    continue;
                }
                let placed = placement::placed_origin_live(&self.nodes, self.placement_live, node);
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
            pass.stale.under(id);
            if self
                .nodes
                .get(&id)
                .is_some_and(|node| node.position == nana_ui_core::PositionSpec::Sticky)
            {
                let mut cursor = self.nodes.get(&id).and_then(|node| node.parent);
                let parents: Vec<_> = std::iter::from_fn(|| {
                    let id = cursor?;
                    let node = self.nodes.get(&id)?;
                    cursor = if node.overflow.0.clips()
                        || node.overflow.1.clips()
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

    /// What a kept primitive was built with of the transforms and clips
    /// above it, where that is not derived again when it is drawn: whether
    /// a box above faces away, and how much shows of a text whose
    /// transitions span that. Each is asked again when anything the
    /// projection tables are made of changed, and only what came to another
    /// answer is built again.
    fn settle_inherited(&mut self, pass: &mut DeltaPass) {
        if !pass.seen.intersects(reads::PROJECTION_TABLES)
            || (self.turned_away.is_empty() && self.glyph_live.is_empty())
        {
            return;
        }
        self.rebuild_scratch.begin();
        let turned = self.take_turned();
        pass.changed.extend_from_slice(&turned);
        pass.subtree_rebuild.extend(turned);
        let texts = self.texts_shown_otherwise();
        pass.changed.extend(texts);
        self.rebuild_scratch.end();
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
        extracted: &[ExtractedNode],
    ) -> Vec<StableNodeId> {
        self.compositor.last_store_revision = None;
        self.compositor_projection_dirty =
            self.compositor.has_presentation() && pass.scroll_translations.is_empty();
        if order_rebuilt {
            match self.renumber_document() {
                Renumbered::All => {
                    let node_order = &self.node_order;
                    self.primitives.update_order(|_, held| {
                        if let Some(order) = node_order.get(&held.primitive.node) {
                            held.primitive.document_order = *order;
                        }
                    });
                }
                Renumbered::Nodes(nodes) => {
                    for id in nodes {
                        self.primitives.update_order_of(id, self.node_order[&id]);
                    }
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
        let extracted_map: Option<NodeMap<usize>> = (extracted.len() > 16).then(|| {
            extracted
                .iter()
                .enumerate()
                .map(|(i, n)| (n.id, i))
                .collect()
        });
        let find_extracted = |id: StableNodeId| -> Option<&ExtractedNode> {
            match &extracted_map {
                Some(map) => map.get(&id).map(|&i| &extracted[i]),
                None => extracted.iter().find(|n| n.id == id),
            }
        };
        // `self.nodes` is final by now and nothing below moves it, which
        // is the whole precondition for reusing what a parent projects.
        self.rebuild_scratch.begin();
        for &id in &rebuild {
            // How many primitives a box owns after its rebuild is nothing
            // the projection tables read: of the primitives they hold only
            // the placed clip chains, each under the build of the primitive
            // it was placed for, and a rebuild gives every primitive it
            // writes another.
            pass.rebuilt_primitives += self.rebuild_node_primitives_with_extracted(
                id,
                find_extracted(id),
                &mut pass.changes,
            );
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
                    self.rebuild_node_primitives_with_extracted(
                        id,
                        find_extracted(id),
                        &mut audit_changes
                    ),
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
            carried.retire_projection(std::mem::take(&mut pass.stale));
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
            let invalidated_runs = self.move_runs.take_invalidated();
            for &id in &invalidated_runs {
                visibility.remove_origin_run(id);
            }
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
            for (run, shift) in &pass.move_run_shifts {
                if *shift != [0.0, 0.0] {
                    visibility.translate_origin_run(run.id, &run.members, *shift);
                }
            }
            for &(member, shift) in &pass.move_run_member_shifts {
                if shift != [0.0, 0.0] {
                    visibility.translate_subtree(member, shift);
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
            if !rebuild.is_empty() {
                visibility.invalidate_origin_runs();
            }
            for id in &pass.retired_move_runs {
                visibility.remove_origin_run(*id);
            }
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
                if pass.damage.exact {
                    for (run, shift) in &pass.move_run_shifts {
                        if *shift == [0.0, 0.0] {
                            continue;
                        }
                        let bounds = if invalidated_runs.contains(&run.id) {
                            visibility.origin_run_bounds_before(run.id, &run.members)
                        } else {
                            visibility.origin_run_bounds(run.id, &run.members)
                        };
                        match bounds {
                            Some(bounds) => {
                                pass.damage.rect =
                                    damage::union_scene_rect(pass.damage.rect, bounds);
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
        for (&pid, _) in self.primitives.of_node(id) {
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

fn only_children_changed(old: &SceneNodeMeta, new: &SceneNodeMeta) -> bool {
    old.layout == new.layout
        && old.local_layout == new.local_layout
        && old.layout_frame == new.layout_frame
        && old.extracted_layout == new.extracted_layout
        && old.non_placement_hash == new.non_placement_hash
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
        let hangs_inside = [node.visual_parent(), node.overlay_visual_parent()]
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
pub(super) fn inherited_component_clip(node: &SceneNodeMeta) -> Option<InheritedComponentClip> {
    let widget = node.widget_meta()?;
    if let Some(modal) = widget.modal_frame.as_ref() {
        return Some(InheritedComponentClip::ModalFrame {
            surface: modal.surface,
            body: modal.body,
            body_root: modal.body_root,
        });
    }
    widget
        .role
        .contains(VisualRole::CLIPS_DESCENDANTS)
        .then(|| InheritedComponentClip::Descendants(UiScene::record_box(node)))
}

/// Whether `new` hands its subtree something `old` did not: a box, a
/// style a descendant's projection inherits, a component clip, the branch
/// its children hang from.
pub(super) fn subtree_inheritance_changed(old: &SceneNodeMeta, new: &SceneNodeMeta) -> bool {
    old.layout != new.layout
        || ((!old.children.is_empty() || !new.children.is_empty())
            && old.style_no_opacity_hash != new.style_no_opacity_hash)
        || inherited_component_clip(old) != inherited_component_clip(new)
        || old.visual_parent() != new.visual_parent()
        || old.overlay_visual_parent() != new.overlay_visual_parent()
        || old.traits().contains(SceneTraits::SPLITS_CHILDREN)
            != new.traits().contains(SceneTraits::SPLITS_CHILDREN)
}

/// The opacity this node multiplies into every descendant's primitive.
///
/// A group composites its subtree as one layer, so its own opacity is applied
/// there once and never reaches a descendant's primitive.
pub(super) fn inherited_opacity(nodes: &SceneNodes, node: &SceneNodeMeta) -> f32 {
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
    pub(super) placement: placement::PlacementMemo,
    pub(super) ancestor_state: Option<(AncestorStateKey, AncestorState)>,
    /// The paint-order stack of the node being rebuilt, shared by all of its
    /// primitives.
    pub(super) order_stack: Option<(StableNodeId, GroupPrefix)>,
    /// Every node's paint-order prefix the pass has asked for: siblings share
    /// their parent's, and a node's is its parent's plus its own entry. See
    /// [`group_prefix_memo`].
    pub(super) group_prefixes: PrefixMemo,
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
        debug_assert!(!self.active);
        self.active = true;
        self.placement = placement::PlacementMemo::default();
        self.ancestor_state = None;
        self.order_stack = None;
        self.group_prefixes.clear();
        self.in_rasterized_svg.clear();
        self.in_icon_visual.clear();
        self.handed_down.clear();
    }

    pub(super) fn end(&mut self) {
        self.active = false;
        self.placement = placement::PlacementMemo::default();
        self.ancestor_state = None;
        self.order_stack = None;
        self.group_prefixes = PrefixMemo::default();
        self.in_rasterized_svg = NodeMap::default();
        self.in_icon_visual = NodeMap::default();
        self.walk = Vec::new();
        self.handed_down = NodeMap::default();
    }
}
