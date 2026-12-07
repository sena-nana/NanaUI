//! Applying an extraction delta: removals, moves, rebases and re-extraction.

use super::*;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SceneDelta {
    pub added: Vec<StableNodeId>,
    pub removed: Vec<StableNodeId>,
    pub paint: Vec<StableNodeId>,
    pub transforms: Vec<StableNodeId>,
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
    placement_changed: bool,
    projection_changed: bool,
    hierarchy_changed: bool,
    custom_paint_changed: bool,
    stacking_changed: bool,
    any_sticky_geometry_changed: bool,
    inherited_geometry_changed: bool,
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
    /// Boxes that only moved and paint nothing: a rebuild would give them
    /// no primitive again.
    paintless_moves: Vec<StableNodeId>,
    scroll_translations: Vec<(StableNodeId, [f64; 2])>,
    /// A root layout only moved keeps its record, primitives and all, and
    /// so does everything under it: what a record holds is in its node's
    /// own coordinates and is drawn at the node's origin, summed down its
    /// frames when it is drawn (`placement.rs`). Nothing is rebuilt; what
    /// the subtree projects is rebased, and its culling bounds move by the
    /// root's shift.
    layout_moves: Vec<StableNodeId>,
    /// The shadow of this pass ([`change`]): what the delta changed, said
    /// as bits, held against each decision where it is made.
    #[cfg(debug_assertions)]
    seen: change::Seen,
    #[cfg(debug_assertions)]
    attribute_entered: u64,
    /// Said where the culling index is dropped for it, apart from the
    /// bit: the two are held against each other at the end.
    #[cfg(debug_assertions)]
    scrolled_under_projection: bool,
    #[cfg(debug_assertions)]
    fresh: Vec<StableNodeId>,
}

impl DeltaPass {
    fn entering(scene: &UiScene, carried: &SceneDerived) -> Self {
        #[cfg(not(debug_assertions))]
        let _ = scene;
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
            placement_changed: false,
            projection_changed: false,
            hierarchy_changed: false,
            custom_paint_changed: false,
            stacking_changed: false,
            any_sticky_geometry_changed: false,
            inherited_geometry_changed: false,
            changed: Vec::new(),
            inherited_roots: HashSet::new(),
            rebind_sticky: Vec::new(),
            subtree_rebuild: Vec::new(),
            reclassified_roots: Vec::new(),
            paintless_moves: Vec::new(),
            scroll_translations: Vec::new(),
            layout_moves: Vec::new(),
            #[cfg(debug_assertions)]
            seen: change::Seen::default(),
            #[cfg(debug_assertions)]
            attribute_entered: scene.epochs.attribute,
            #[cfg(debug_assertions)]
            scrolled_under_projection: false,
            #[cfg(debug_assertions)]
            fresh: Vec::new(),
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

    /// Apply Runtime's dirty extraction and tombstone stream atomically.
    /// Updating or removing nodes refreshes [`Self::instance_id`]; an empty
    /// no-op keeps the current instance.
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
        #[cfg(test)]
        let entered = super::derived_counts::Entered::of(
            super::derived_counts::Pass::Delta,
            &carried,
            self.epochs.derived_key(),
        );
        let removals: Vec<StableNodeId> = removals.into_iter().collect();
        let moved: Vec<ExtractedMove> = moved.into_iter().collect();
        let extracted: Vec<ExtractedNode> = extracted.into_iter().collect();

        let mut pass = DeltaPass::entering(self, &carried);
        self.damage_before(&mut pass, &carried, &removals, &moved, &extracted);
        self.remove_records(&mut pass, removals);
        // Where each record that may move stands before anything in this
        // delta is written, when there are culling bounds to move: a root's
        // shift is measured against it.
        let track_shifts = carried.visibility.is_some();
        let stood = self.stood(&carried, &moved, &extracted);
        self.apply_moves(&mut pass, moved);
        self.replace_records(&mut pass, &mut carried, extracted);
        self.place_records(&mut pass, &mut carried);
        let settled = self.settle_moves(&mut pass, &stood, track_shifts);
        let sticky_rebound = self.bind_sticky(&mut pass);
        let order_rebuilt = (pass.updated_nodes != 0 || pass.removed_nodes != 0)
            && (pass.hierarchy_changed || self.node_order.len() != self.nodes.len());
        if pass.updated_nodes != 0 || pass.removed_nodes != 0 {
            let rebuild = self.rebuild_primitives(
                &mut pass,
                &carried,
                &settled,
                order_rebuilt,
                sticky_rebound,
            );
            self.void_derived(
                &mut pass,
                &mut carried,
                &rebuild,
                order_rebuilt,
                sticky_rebound,
            );
            self.patch_culling(&mut pass, carried, &settled, &rebuild);
        } else {
            self.store_derived(carried);
        }
        #[cfg(test)]
        entered.left(self);
        #[cfg(debug_assertions)]
        pass.seen.said();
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
        pass.delta.order_changed = order_rebuilt || pass.stacking_changed;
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
            let layout_bits = |layout: &LayoutBox| {
                [layout.x, layout.y, layout.width, layout.height].map(f32::to_bits)
            };
            for m in moved {
                if !pass.damage.exact {
                    break;
                }
                let Some(old) = self.nodes.get(&m.id) else {
                    continue;
                };
                if layout_bits(&old.local_layout) == layout_bits(&m.local_layout)
                    && old.layout_frame == m.layout_frame
                    && old.extracted_layout == m.extracted_layout
                {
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
                pass.placement_changed = true;
                pass.projection_changed = true;
                #[cfg(debug_assertions)]
                {
                    use change::ChangeSet as C;
                    pass.seen.0.insert(C::REMOVED);
                    if !old.children.is_empty() {
                        pass.seen
                            .0
                            .insert(C::HANDS_DOWN.or(C::HANDS_DOWN_TRANSFORM));
                    }
                    if old.parent.is_some() || !old.children.is_empty() {
                        pass.seen.0.insert(C::HIERARCHY);
                    }
                    if self.sticky_nodes.affected(id).into_iter().next().is_some() {
                        pass.seen.0.insert(C::STICKY_BINDING);
                    }
                }
                self.dest_group_candidates -= usize::from(may_be_dest_group(&old));
                pass.delta.removed.push(id);
                self.origin_bound.remove(&id);
                self.offset_bound.remove(&id);
                self.unfollowing.remove(&id);
                pass.rebind_sticky.extend(self.sticky_nodes.affected(id));
                self.sticky_nodes.remove(id);
                self.escaped_nodes.remove(&id);
                if !old.children.is_empty() {
                    self.epochs.attribute = self.epochs.attribute.wrapping_add(1);
                    pass.inherited_roots.insert(id);
                }
                pass.removed_nodes += 1;
                pass.hierarchy_changed |= old.parent.is_some() || !old.children.is_empty();
                self.remove_node_primitives(id, &mut pass.changes);
                self.forget_compositor_node(id);
                if !self.custom_paint.is_empty() {
                    self.custom_paint.remove(&id);
                }
            }
        }
        pass.inherited_geometry_changed = !pass.inherited_roots.is_empty();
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
            let key = self.epochs.derived_key();
            let valid_proj = carried.projection.as_ref().filter(|p| p.key == key);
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
            let bits = |layout: &LayoutBox| {
                [layout.x, layout.y, layout.width, layout.height].map(f32::to_bits)
            };
            let same_result = held.extracted_layout == moved.extracted_layout;
            if bits(&held.local_layout) == bits(&moved.local_layout)
                && held.layout_frame == moved.layout_frame
                && same_result
            {
                continue;
            }
            #[cfg(debug_assertions)]
            pass.seen.0.insert(change::ChangeSet::MOVED);
            if !same_result && self.sticky_nodes.has_dependents(id) {
                pass.any_sticky_geometry_changed = true;
                #[cfg(debug_assertions)]
                pass.seen.0.insert(change::ChangeSet::STICKY_GEOMETRY);
            }
            // A record of another size or result paints other primitives.
            let resized = held.layout.width.to_bits() != moved.layout.width.to_bits()
                || held.layout.height.to_bits() != moved.layout.height.to_bits()
                || !same_result;
            let frame_changed = held.layout_frame != moved.layout_frame;
            // The result names the clip parent, so the record is classified
            // again with it.
            let node = Arc::make_mut(self.nodes.get_mut(&id).expect("held above"));
            node.edit(|node| {
                node.local_layout = moved.local_layout;
                node.layout_frame = moved.layout_frame;
                node.extracted_layout = moved.extracted_layout;
                if resized {
                    node.layout.width = moved.layout.width;
                    node.layout.height = moved.layout.height;
                }
            });
            if resized {
                pass.changed.push(id);
            }
            let follows = node.layout_frame == nana_ui_runtime::LayoutFrame::Parent
                && node.source_style.layout.position != nana_ui_core::PositionSpec::Sticky;
            let escapes = SceneTraits::has(node, SceneTraits::ESCAPES_CLIP);
            // As for a record extracted again: the boxes a scroll derives
            // again are the ones classified as escaping.
            Self::index_escaping(&mut self.escaped_nodes, id, escapes);
            if frame_changed {
                if follows {
                    self.unfollowing.remove(&id);
                } else {
                    self.unfollowing.insert(id);
                }
            }
            self.placement_live = true;
            pass.placement_changed = true;
            pass.projection_changed = true;
            self.epochs.attribute = self.epochs.attribute.wrapping_add(1);
            pass.delta.transforms.push(id);
            pass.delta.clips.push(id);
            pass.delta.paint.push(id);
            pass.layout_moves.push(id);
            pass.updated_nodes += 1;
        }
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
            #[cfg(debug_assertions)]
            let shadow = change::Shadow::of(
                previous.map(|old| &**old),
                &node,
                &change::Context {
                    nodes: change::Nodes::of(&self.nodes),
                    sticky_dependents: self.sticky_nodes.has_dependents(node.id),
                    paints_nothing: self.node_primitive_count(node.id) == 0,
                    group_motion: self.nodes.opacity_motion.contains(&node.id)
                        || self.nodes.filter_motion.contains(&node.id),
                },
            );
            let rebinds = previous.is_none_or(|old| {
                old.parent != node.parent
                    || old.source_style.layout.position != node.source_style.layout.position
                    || old.source_style.layout.overflow_x != node.source_style.layout.overflow_x
                    || old.source_style.layout.overflow_y != node.source_style.layout.overflow_y
            });
            #[cfg(debug_assertions)]
            shadow.agrees(change::ChangeSet::STICKY_BINDING, rebinds);
            if rebinds {
                pass.rebind_sticky
                    .extend(self.sticky_nodes.affected(node.id));
                pass.rebind_sticky.push(node.id);
            }
            // Gaining or losing a painter changes which primitives a node
            // owns without necessarily touching the frame plan, so the
            // retained index's slots for it cannot be trusted. A new
            // recording on the same painter is ordinary: the node is rebuilt
            // below and `VisibilityIndex::update` re-derives its slots from
            // the new primitives, keeping the index for everything else.
            let painter_flipped = previous
                .is_some_and(|old| old.custom_paint.is_some() != node.custom_paint.is_some());
            pass.custom_paint_changed |= painter_flipped;
            #[cfg(debug_assertions)]
            shadow.agrees(change::ChangeSet::PAINTER_PRESENCE, painter_flipped);
            let sticky_geometry_changed = self.sticky_nodes.has_dependents(node.id)
                && previous.is_some_and(|old| {
                    let facts = |node: &ExtractedNode| {
                        node.extracted_layout.map(|layout| layout.sticky_boxes)
                    };
                    facts(old) != facts(&node)
                });
            pass.any_sticky_geometry_changed |= sticky_geometry_changed;
            #[cfg(debug_assertions)]
            shadow.agrees(change::ChangeSet::STICKY_GEOMETRY, sticky_geometry_changed);
            // A node extracted again that only moved keeps its primitives,
            // as a move the runtime sent would: they are in its own
            // coordinates.
            //
            // Either side alone gives this answer: `moved_in_place` compares
            // the two records' widget paint, which is where a record says it
            // is on the page, so a pair that gets past it agrees on the bit.
            // Both are read so that neither rests on what that comparison
            // happens to cover.
            let kept_move = previous
                .filter(|old| {
                    !SceneTraits::has(old, SceneTraits::ON_PAGE)
                        && !SceneTraits::has(&node, SceneTraits::ON_PAGE)
                })
                .is_some_and(|old| moved_in_place(old, &node));
            // Whatever else changed, what it holds and was not extracted moves
            // with it, as under a move the runtime sent.
            if previous.is_some_and(|old| old.layout != node.layout) {
                self.placement_live = true;
                pass.layout_moves.push(node.id);
            }
            let own_projection_layout_changed = previous.is_some_and(|old| {
                sticky_geometry_changed
                    || old.parent != node.parent
                    || clip_link(old) != clip_link(&node)
                    || old.layout != node.layout
                    || old.source_style.layout.position != node.source_style.layout.position
                    || old.source_style.layout.transforms != node.source_style.layout.transforms
                    || transform_pivot_changed(old, &node)
                    || old.visual_parent != node.visual_parent
                    || old.overlay_visual_parent != node.overlay_visual_parent
                    || SceneTraits::differ(old, &node, SceneTraits::SPLITS_CHILDREN)
                    // A record that goes on or off the page is also built
                    // again by the paint comparison below (the other read of
                    // this pair), which is why dropping either one alone
                    // changes no frame. This one moves the node's projection,
                    // that one repaints it: each is its own pass's reason.
                    || SceneTraits::differ(old, &node, SceneTraits::ON_PAGE)
                    || sticky_projection_style_changed(
                        old,
                        &node,
                        self.sticky_nodes.has_dependents(node.id),
                    )
            });
            let inherited_changed = previous.map_or(!node.children.is_empty(), |old| {
                (!old.children.is_empty() || !node.children.is_empty())
                    && (own_projection_layout_changed
                        || subtree_inheritance_changed(old, node.classified()))
            });
            #[cfg(debug_assertions)]
            {
                use change::ChangeSet as C;
                shadow.agrees(C::OWN_PROJECTION, own_projection_layout_changed);
                if let Some(old) = previous {
                    shadow.agrees(
                        C::HANDED,
                        subtree_inheritance_changed(old, node.classified()),
                    );
                }
                shadow.agrees(C::HANDS_DOWN, inherited_changed);
            }
            let mut hands_down_transform = false;
            if inherited_changed {
                // Retained descendants may not be extracted when an ancestor's
                // clip or transform changes. Refresh their inherited projection
                // without rebuilding invertible retained geometry.
                self.epochs.attribute = self.epochs.attribute.wrapping_add(1);
                hands_down_transform = sticky_geometry_changed
                    || (self.sticky_nodes.has_dependents(node.id) && own_projection_layout_changed)
                    || previous.is_none_or(|old| inherited_transform_changed(old, &node));
                pass.inherited_geometry_changed |= hands_down_transform;
                pass.inherited_roots.insert(node.id);
            }
            #[cfg(debug_assertions)]
            shadow.agrees(
                change::ChangeSet::HANDS_DOWN_TRANSFORM,
                hands_down_transform,
            );
            #[cfg(not(debug_assertions))]
            let _ = hands_down_transform;
            if previous.is_none() {
                pass.delta.added.push(node.id);
            }
            if previous.is_none_or(|old| {
                old.layout != node.layout || old.scroll_offset != node.scroll_offset
            }) {
                pass.delta.transforms.push(node.id);
            }
            // Layout/style can affect inherited clips; consumers resolve the
            // changed attribute roots rather than guessing from paint counts.
            let clip_chain_changed = previous.is_none_or(|old| {
                old.parent != node.parent
                    || clip_link(old) != clip_link(&node)
                    || old.layout != node.layout
                    || inherited_layout_changed(&old.source_style.layout, &node.source_style.layout)
                    || inherited_component_clip(old) != inherited_component_clip(&node)
                    || old.focused != node.focused
                    || SceneTraits::differ(old, &node, SceneTraits::ON_PAGE)
                    || SceneTraits::differ(old, &node, SceneTraits::DROPS_PARENT_CLIP)
            });
            if clip_chain_changed {
                pass.delta.clips.push(node.id);
            }
            pass.delta.paint.push(node.id);
            // Where the clip chain hangs a node is part of the culling
            // index's structure: which scrolls move its bounds (#201).
            let hangs_elsewhere = previous.is_none_or(|old| {
                old.parent != node.parent
                    || old.children != node.children
                    || old.source_style.layout.position != node.source_style.layout.position
                    || clip_link(old) != clip_link(&node)
            });
            pass.hierarchy_changed |= hangs_elsewhere;
            #[cfg(debug_assertions)]
            {
                shadow.agrees(change::ChangeSet::CLIP, clip_chain_changed);
                shadow.agrees(change::ChangeSet::HIERARCHY, hangs_elsewhere);
            }
            Self::index_escaping(
                &mut self.escaped_nodes,
                node.id,
                SceneTraits::has(&node, SceneTraits::ESCAPES_CLIP),
            );
            let scroll_changed =
                previous.is_some_and(|old| old.scroll_offset != node.scroll_offset);
            // A node's z_index and whether it opens a group are part of every
            // descendant's paint-order key, and descendants do not have to be
            // re-extracted with it, so such a change costs a full reorder.
            let restacked =
                previous.is_some_and(|old| paint_order_facts(old) != paint_order_facts(&node));
            pass.stacking_changed |= restacked;
            #[cfg(debug_assertions)]
            {
                shadow.agrees(change::ChangeSet::SCROLL, scroll_changed);
                shadow.agrees(change::ChangeSet::STACKING, restacked);
            }
            // Of what a node hands down, its opacity is the one a descendant
            // bakes into its primitive rather than re-deriving at draw time. A
            // group isolates it, so the number that reaches descendants is 1.0
            // until the node stops being a group.
            // Which branch its children hang from, and whether it bounds the
            // stacking of what it holds, are in the paint-order key of
            // everything that hangs under it, and none of that is extracted
            // again with it: built again, each enters the order at the key it
            // has now.
            let reclassified = previous.is_some_and(|old| {
                SceneTraits::differ(old, &node, SceneTraits::SPLITS_CHILDREN)
                    || SceneTraits::differ(old, &node, SceneTraits::STACKING_BOUNDARY)
            });
            if reclassified {
                pass.reclassified_roots.push(node.id);
            }
            let baked_changed = previous.is_some_and(|old| {
                inherited_opacity(&self.nodes, old).to_bits()
                    != inherited_opacity(&self.nodes, &node).to_bits()
                    || old.visual_parent != node.visual_parent
                    || old.overlay_visual_parent != node.overlay_visual_parent
            });
            #[cfg(debug_assertions)]
            {
                shadow.agrees(change::ChangeSet::RECLASSIFIED, reclassified);
                shadow.agrees(change::ChangeSet::BAKED_OPACITY, baked_changed);
            }
            if reclassified || baked_changed {
                pass.subtree_rebuild.push(node.id);
            }
            // What it hands its children is derived from the node map, not
            // from its primitives, and its projection is read only to draw
            // primitives of its own: a box that only moved and has none keeps
            // nothing a rebuild would change.
            let paintless_move = self.node_primitive_count(node.id) == 0
                && previous.is_some_and(|old| moved_only(old, &node));
            if paintless_move {
                pass.paintless_moves.push(node.id);
            } else if !kept_move {
                pass.changed.push(node.id);
            }
            #[cfg(debug_assertions)]
            shadow.agrees(change::ChangeSet::CONTENT, !paintless_move && !kept_move);
            if node.layout_frame == nana_ui_runtime::LayoutFrame::Parent
                && node.source_style.layout.position != nana_ui_core::PositionSpec::Sticky
            {
                self.unfollowing.remove(&node.id);
            } else {
                self.unfollowing.insert(node.id);
            }
            if scroll_changed {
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
                    carried.visibility = None;
                    #[cfg(debug_assertions)]
                    {
                        pass.scrolled_under_projection = true;
                        pass.seen.0.insert(change::ChangeSet::SCROLL_PROJECTIVE);
                    }
                } else {
                    let dx = f64::from(old.scroll_offset.x) - f64::from(node.scroll_offset.x);
                    let dy = f64::from(old.scroll_offset.y) - f64::from(node.scroll_offset.y);
                    let [a, b, c, d, _, _] = transform.0;
                    pass.scroll_translations.push((
                        node.id,
                        [
                            f64::from(a) * dx + f64::from(c) * dy,
                            f64::from(b) * dx + f64::from(d) * dy,
                        ],
                    ));
                }
                self.epochs.attribute = self.epochs.attribute.wrapping_add(1);
            }
            // The primitives stay where they are: every extracted node is
            // rebuilt below, and that rebuild overwrites the slots it still
            // has and retires the ones it does not. Dropping them here would
            // only mean taking each one out of `ordered` and putting it back.
            #[cfg(debug_assertions)]
            pass.fresh.push(node.id);
            let candidate = may_be_dest_group(&node);
            let placed_elsewhere = previous.is_none_or(|old| {
                old.parent != node.parent
                    || old.children != node.children
                    || old.layout != node.layout
                    || old.local_layout != node.local_layout
                    || old.layout_frame != node.layout_frame
                    || old.scroll_offset != node.scroll_offset
            });
            if placed_elsewhere {
                pass.placement_changed = true;
            }
            let old_has_own_clip = previous.is_some_and(|old| {
                old.source_style.layout.overflow_x.clips()
                    || old.source_style.layout.overflow_y.clips()
                    || old.source_style.layout.paint.clip_path.is_some()
            });
            let new_has_own_clip = node.source_style.layout.overflow_x.clips()
                || node.source_style.layout.overflow_y.clips()
                || node.source_style.layout.paint.clip_path.is_some();
            let was_dest_group_candidate = previous.is_some_and(|old| may_be_dest_group(old));
            // What the tables hold of the node beside its place, and what a
            // group draws its edge with: each asked only if nothing before
            // it has already dropped the tables.
            let projected_changed = || {
                previous.is_some_and(|old| {
                    old.source_style.layout.opacity.map(f32::to_bits)
                        != node.source_style.layout.opacity.map(f32::to_bits)
                        || old.focused != node.focused
                        // The other read of the pair above: the projection
                        // comparison names the same change.
                        || SceneTraits::differ(old, &node, SceneTraits::ON_PAGE)
                        || SceneTraits::differ(old, &node, SceneTraits::DROPS_PARENT_CLIP)
                        || old.compositor.request_layer != node.compositor.request_layer
                        || old.compositor.bindings != node.compositor.bindings
                        || old.z_index != node.z_index
                        || old.custom_render.is_some() != node.custom_render.is_some()
                        || old.widget_paint.is_some() != node.widget_paint.is_some()
                        || old.text.as_ref().is_some_and(|t| !t.value.is_empty())
                            != node.text.as_ref().is_some_and(|t| !t.value.is_empty())
                        || ((groups::has_scroll_edge_fade(old)
                            || groups::has_scroll_edge_fade(&node))
                            && old.extracted_layout.and_then(|l| l.scroll_metrics)
                                != node.extracted_layout.and_then(|l| l.scroll_metrics))
                })
            };
            let group_style_changed = || {
                previous.is_some_and(|old| {
                    (candidate
                        || was_dest_group_candidate
                        || self.nodes.opacity_motion.contains(&node.id)
                        || self.nodes.filter_motion.contains(&node.id))
                        && dest_group_style_changed(
                            &old.source_style.layout,
                            &node.source_style.layout,
                        )
                })
            };
            #[cfg(debug_assertions)]
            {
                use change::ChangeSet as C;
                shadow.agrees(C::PLACEMENT, placed_elsewhere);
                shadow.agrees(C::CLIP_PRESENCE, old_has_own_clip != new_has_own_clip);
                shadow.agrees(C::GROUP_CANDIDACY, candidate != was_dest_group_candidate);
                shadow.agrees(C::GROUP_STYLE, group_style_changed());
                shadow.agrees(C::PROJECTED, projected_changed());
                pass.seen.0.insert(shadow.set);
            }
            if pass.placement_changed
                || own_projection_layout_changed
                || inherited_changed
                || pass.custom_paint_changed
                || candidate != was_dest_group_candidate
                || old_has_own_clip != new_has_own_clip
                || projected_changed()
                || group_style_changed()
            {
                pass.projection_changed = true;
            }
            self.retain_compositor_requests(&node);
            let replaced = self.nodes.insert(node.id, Arc::new(node));
            self.dest_group_candidates -=
                usize::from(replaced.is_some_and(|old| may_be_dest_group(&old)));
            self.dest_group_candidates += usize::from(candidate);
            pass.updated_nodes += 1;
        }
    }

    /// Every record is in place: placements read from here on see them.
    fn place_records(&mut self, pass: &mut DeltaPass, carried: &mut SceneDerived) {
        if pass.placement_changed {
            self.epochs.placement = self.epochs.placement.wrapping_add(1);
            carried.projection = None;
        }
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
                    Some((id, [f64::from(x) - f64::from(stood[0]), f64::from(y) - f64::from(stood[1])]))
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
        if pass.stacking_changed
            || pass.custom_paint_changed
            || !settled.unfollowing_moved.is_empty()
            || !pass.scroll_translations.is_empty()
            || sticky_rebound
            || pass.any_sticky_geometry_changed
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
            let before_count = self.node_primitive_count(id);
            let after_count = self.rebuild_node_primitives(id, &mut pass.changes);
            if before_count != after_count
                && self.nodes.get(&id).is_some_and(|node| {
                    node.source_style.layout.overflow_x.clips()
                        || node.source_style.layout.overflow_y.clips()
                        || node.source_style.layout.paint.clip_path.is_some()
                })
            {
                pass.projection_changed = true;
                #[cfg(debug_assertions)]
                pass.seen.0.insert(change::ChangeSet::CLIP_PRIMITIVES);
            }
            pass.rebuilt_primitives += after_count;
        }
        self.rebuild_scratch.end();
        #[cfg(debug_assertions)]
        if self.nodes.len() <= RETAINED_AUDIT_LIMIT {
            let mut audit_changes = DeltaChanges::default();
            for &id in &pass.paintless_moves {
                assert_eq!(
                    self.rebuild_node_primitives(id, &mut audit_changes),
                    0,
                    "{id:?} moved without paint, yet a rebuild paints it"
                );
            }
        }
        // Rebuilt nodes re-enter `ordered` at their own key, so a reorder is
        // only needed when keys the delta did not touch also moved.
        if order_rebuilt || pass.stacking_changed {
            self.sort_primitives();
        }
        rebuild
    }

    /// Sets aside each derived artifact the delta voided.
    fn void_derived(
        &self,
        pass: &mut DeltaPass,
        carried: &mut SceneDerived,
        rebuild: &[StableNodeId],
        order_rebuilt: bool,
        sticky_rebound: bool,
    ) {
        // Each decision below, against the artifact's row of the table.
        #[cfg(debug_assertions)]
        {
            use change::{ChangeSet as C, reads};
            if !rebuild.is_empty() {
                pass.seen.0.insert(C::REBUILT);
            }
            if pass.changes.structure_changed {
                pass.seen.0.insert(C::PRIMITIVE_STRUCTURE);
            }
            let replanned = order_rebuilt
                || pass.stacking_changed
                || pass.removed_nodes != 0
                || pass.changes.structure_changed;
            pass.seen
                .voids("the node order", reads::NODE_ORDER, order_rebuilt);
            pass.seen.voids(
                "the order of the primitives",
                reads::PAINT_ORDER,
                order_rebuilt || pass.stacking_changed,
            );
            pass.seen.voids(
                "the placement epoch",
                reads::PLACEMENT_EPOCH,
                pass.placement_changed,
            );
            pass.seen.voids(
                "the attribute epoch",
                reads::ATTRIBUTE_EPOCH,
                self.epochs.attribute != pass.attribute_entered,
            );
            pass.seen.voids(
                "the extended-colour answer",
                reads::EXTENDED_COLOR,
                !rebuild.is_empty() || pass.removed_nodes != 0,
            );
            pass.seen
                .voids("the frame plan", reads::FRAME_PLAN, replanned);
            pass.seen.voids(
                "the culling index",
                reads::CULLING_INDEX,
                replanned || pass.custom_paint_changed || pass.scrolled_under_projection,
            );
            pass.seen.voids(
                "the projection tables",
                reads::PROJECTION_TABLES,
                pass.placement_changed
                    || pass.projection_changed
                    || order_rebuilt
                    || pass.stacking_changed
                    || sticky_rebound
                    || pass.any_sticky_geometry_changed
                    || pass.inherited_geometry_changed,
            );
            pass.seen
                .voids("the sticky bindings", C::STICKY_BINDING, sticky_rebound);
            pass.seen.voids(
                "the culling bounds under what hands a transform down",
                C::HANDS_DOWN_TRANSFORM,
                pass.inherited_geometry_changed,
            );
        }
        if !rebuild.is_empty() || pass.removed_nodes != 0 {
            carried.extended_color = None;
        }
        if order_rebuilt
            || pass.stacking_changed
            || pass.removed_nodes != 0
            || pass.changes.structure_changed
        {
            carried.frame_plan = None;
            carried.visibility = None;
        } else if pass.changes.frame_plan_resources_changed
            && carried
                .frame_plan
                .as_ref()
                .is_some_and(|plan| !plan.summaries_match(self))
        {
            carried.frame_plan = None;
        }
        if pass.custom_paint_changed {
            carried.visibility = None;
        }
        if pass.placement_changed
            || pass.projection_changed
            || order_rebuilt
            || pass.stacking_changed
            || sticky_rebound
            || pass.any_sticky_geometry_changed
            || pass.inherited_geometry_changed
        {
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
            if pass.inherited_geometry_changed {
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
        self.drawn_content_changed(if pass.damage.exact {
            DrawnExtent::Within(pass.damage.rect)
        } else {
            DrawnExtent::Everything
        });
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

/// Whether re-extracting this node can move a *retained descendant's* projected
/// transform, which is the only way one node's change reaches another node's
/// visibility bound.
///
/// `project_ancestor_state` builds that transform from each ancestor's
/// `position` (where the chain starts), its local scene transform, and whether
/// it closes a 3D context — and nothing else. Everything else a style carries
/// still bumps `attribute_epoch`, because the *clip* chain paint reads is wider
/// than this; it just does not move a bound, so it must not cost a pass over
/// every primitive in the scene. A fade is the case that matters: it rewrites
/// one node's style every frame and moves nothing.
///
/// Where the node stands is not part of it either: a descendant's primitives
/// are drawn at the descendant's own origin, and a box that moved carries its
/// subtree's culling bounds with it (`layout_moves`). Where its transform
/// pivots is, and is compared below.
fn inherited_transform_changed(old: &ExtractedNode, node: &ExtractedNode) -> bool {
    let old_t = &old.source_style.layout.transforms;
    let new_t = &node.source_style.layout.transforms;
    if old.parent != node.parent
        || old.source_style.layout.position != node.source_style.layout.position
        || old.source_style.layout.fails_closed_3d_context()
            != node.source_style.layout.fails_closed_3d_context()
        || old_t.css_perspective != new_t.css_perspective
        || old_t.perspective_origin != new_t.perspective_origin
        || old_t.backface_visibility != new_t.backface_visibility
        || ((old_t.css_perspective.is_some() || new_t.css_perspective.is_some())
            && (old.layout != node.layout))
    {
        return true;
    }
    if node.source_style.layout.position == nana_ui_core::PositionSpec::Sticky {
        let before = &old.source_style.layout;
        let after = &node.source_style.layout;
        // `dir` and `writing_mode` are not among the fields a kept record
        // holds fresh ([`KeptNode`]), and need not be: where the box sticks
        // is resolved with `style.writing_context()`, and a write that
        // changes that hands the node back for its computed style. Read here
        // off the two records, a stale one can only answer that the
        // transform changed once more than it did.
        if sticky_edges_differ(before, after)
            || (before.dir, before.writing_mode, old.style.font_size)
                != (after.dir, after.writing_mode, node.style.font_size)
        {
            return true;
        }
    }
    scene_transform_differs(old, node)
}

/// Whether the two records turn their boxes differently, read either way a
/// 3D context can be closed above them.
fn scene_transform_differs(old: &ExtractedNode, node: &ExtractedNode) -> bool {
    [false, true].into_iter().any(|blocks_3d| {
        node_scene_transform(
            old.source_style.layout.as_ref(),
            old.layout,
            blocks_3d,
            None,
        ) != node_scene_transform(
            node.source_style.layout.as_ref(),
            node.layout,
            blocks_3d,
            None,
        )
    })
}

/// Whether a transform written the same over a box of the same size turns it
/// about another point. A transform about the content box pivots on what the
/// border and the padding leave of the box, and neither is in the box or in
/// the transform. Asked of a box with a transform only, so a box without one
/// pays a test of whether it has any.
fn transform_pivot_changed(old: &ExtractedNode, node: &ExtractedNode) -> bool {
    let transforms = &node.source_style.layout.transforms;
    !transforms.is_shared_default()
        && transforms.transform_box.uses_content_box()
        && scene_transform_differs(old, node)
}

/// What a node's own paint style contributes to the paint-order keys of its
/// subtree — the reason a change to it costs a reorder.
///
/// The *value* of `opacity` is not in it: [`is_opacity_group`] only asks
/// whether the node is translucent at all, so fading a container from 0.35 to
/// 0.37 must not re-sort the scene. Neither is an identity filter, which
/// [`dest_filter_applies`] already reads as no filter.
#[derive(PartialEq)]
pub(super) struct PaintOrderFacts {
    pub(super) z_index: i32,
    pub(super) translucent: bool,
    pub(super) filter: Option<ColorFilter>,
    pub(super) mix_blend: MixBlendMode,
    stacking_context: bool,
    pub(super) custom_paint: bool,
    /// A scroll view whose bars can show opens a group for them.
    scrollbar_chrome: bool,
    pub(super) scroll_edge_fade: bool,
    pub(super) visual_parent: Option<nana_ui_runtime::scene_contract::VisualParent>,
    pub(super) overlay_visual_parent: Option<nana_ui_runtime::scene_contract::VisualParent>,
}

/// [`moved_only`], with the same result: what the node paints is in its own
/// coordinates, so it paints the same primitives wherever it stands.
fn moved_in_place(old: &ExtractedNode, new: &ExtractedNode) -> bool {
    old.extracted_layout == new.extracted_layout && moved_only(old, new)
}

/// Whether `new` is `old` moved: the same node in every respect but where
/// its box stands, at the same size, and the result that publishes it.
fn moved_only(old: &ExtractedNode, new: &ExtractedNode) -> bool {
    // A box that stayed is not a move; one that changed size is more than
    // one. Both are settled before the whole node is compared, which reads
    // a wide container's result placement by placement.
    if old.layout == new.layout
        || old.layout.width.to_bits() != new.layout.width.to_bits()
        || old.layout.height.to_bits() != new.layout.height.to_bits()
    {
        return false;
    }
    new.eq_ignoring_placement(old)
}

fn paint_order_facts(node: &ExtractedNode) -> PaintOrderFacts {
    let paint = &node.source_style.layout.paint;
    PaintOrderFacts {
        z_index: node.z_index,
        translucent: is_translucent(node),
        filter: paint.filter.filter(|filter| !filter.is_identity()),
        mix_blend: paint.mix_blend,
        stacking_context: node.source_style.layout.creates_paint_stacking_context(),
        custom_paint: node.custom_paint.is_some(),
        scrollbar_chrome: has_scrollbar_chrome(node),
        scroll_edge_fade: has_scroll_edge_fade(node),
        visual_parent: node.visual_parent,
        overlay_visual_parent: node.overlay_visual_parent,
    }
}

/// Whether the two styles differ in anything a descendant inherits the
/// *projection* of — the transform it sits under, the clips it is cut by,
/// where the fixed boundary is.
///
/// `opacity` is left out. It does reach descendants, but not through the
/// projection: [`inherited_opacity`] decides whether it moved and asks for the
/// subtree to be rebuilt, and a fade that keeps a container a group does not
/// move anything at all. Bumping the attribute epoch for it would make every
/// descendant re-derive its transform and clips on the next frame's draw.
///
/// Every other field is compared as a whole, so a field added later cannot be
/// forgotten here.
fn sticky_projection_style_changed(
    old: &ExtractedNode,
    new: &ExtractedNode,
    has_sticky_dependents: bool,
) -> bool {
    let o = &old.source_style.layout;
    let n = &new.source_style.layout;
    let sticky_self = o.position == nana_ui_core::PositionSpec::Sticky
        || n.position == nana_ui_core::PositionSpec::Sticky;
    if !sticky_self && !has_sticky_dependents {
        return false;
    }
    let sticky_context_changed = old.style.font_size.to_bits() != new.style.font_size.to_bits()
        || old.style.writing_context() != new.style.writing_context();
    if sticky_self && (sticky_context_changed || sticky_edges_differ(o, n)) {
        return true;
    }
    has_sticky_dependents && sticky_context_changed
}

/// Whether two layout styles differ in what places a sticky box that its
/// box does not already say: the insets it sticks at, the margins that keep
/// it from the edges of what holds it, and the logical spellings of both.
/// These are the fields a kept record holds fresh for a sticky box
/// ([`KeptNode`]).
fn sticky_edges_differ(a: &nana_ui_core::LayoutStyle, b: &nana_ui_core::LayoutStyle) -> bool {
    a.offset_top != b.offset_top
        || a.offset_right != b.offset_right
        || a.offset_bottom != b.offset_bottom
        || a.offset_left != b.offset_left
        || a.margin != b.margin
        || a.margin_top != b.margin_top
        || a.margin_right != b.margin_right
        || a.margin_bottom != b.margin_bottom
        || a.margin_left != b.margin_left
        || a.logical_edges != b.logical_edges
}

fn dest_group_style_changed(
    old: &Arc<nana_ui_core::LayoutStyle>,
    new: &Arc<nana_ui_core::LayoutStyle>,
) -> bool {
    if Arc::ptr_eq(old, new) {
        return false;
    }
    old.overflow_x != new.overflow_x
        || old.overflow_y != new.overflow_y
        || old.border_radius.map(f32::to_bits) != new.border_radius.map(f32::to_bits)
        || old.border_width.map(f32::to_bits) != new.border_width.map(f32::to_bits)
        || old.border_sides != new.border_sides
        || old.paint.border_radii != new.paint.border_radii
        || old.paint.filter != new.paint.filter
        || old.paint.wide_filter_blur != new.paint.wide_filter_blur
        || old.paint.mix_blend != new.paint.mix_blend
        || old.paint.clip_path != new.paint.clip_path
        || old.paint.box_shadows != new.paint.box_shadows
        || old.paint.scroll_edge_fade != new.paint.scroll_edge_fade
}

fn inherited_layout_changed(
    old: &Arc<nana_ui_core::LayoutStyle>,
    new: &Arc<nana_ui_core::LayoutStyle>,
) -> bool {
    !(Arc::ptr_eq(old, new) || old.eq_ignoring_opacity(new))
}

/// Whether `new` hands its subtree something `old` did not: a box, a
/// style a descendant's projection inherits, a component clip, the branch
/// its children hang from.
fn subtree_inheritance_changed(old: &KeptNode, new: Classified<'_>) -> bool {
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
