//! Audits of retained and moved primitives against a fresh projection.

use super::*;

impl UiScene {
    /// Assert that whatever [`Self::apply_delta`] chose to keep still equals
    /// what recomputing it would produce.
    ///
    /// Retaining the paint order, the frame plan or the visibility index is a
    /// judgement about which style changes can move them, and getting that
    /// wrong paints the right pixels in the wrong order — the kind of bug no
    /// still-frame snapshot catches, because the frame it is wrong on is the
    /// one *after* a mutation. Running the check inside every delta makes the
    /// whole existing suite a test of the invalidation rules, at O(scene) per
    /// delta, which is why it is bounded to the trees unit tests build.
    ///
    /// An index the scroll fast path has shifted skips the visibility half:
    /// it holds bounds moved by an offset instead of re-derived from layout,
    /// and shifts it has not pushed down to its leaves yet, so it answers a
    /// query the same as a fresh build without matching one bit for bit.
    ///
    /// That is a property of the index, and it lasts until something
    /// re-derives the bounds — not of the delta that did the shifting, which
    /// is why the index carries the flag. Order and plan are still checked.
    #[cfg(debug_assertions)]
    pub(super) fn audit_retained_projection(&self) {
        #[cfg(any(test, feature = "test-counters"))]
        let _quiet = super::derived_counts::quiet();
        if self.nodes.len() > RETAINED_AUDIT_LIMIT {
            return;
        }
        #[cfg(test)]
        super::stamps::check::audit(self);
        let mut stacks: HashMap<VisualNode, GroupPrefix> = HashMap::new();
        self.primitives.audit();
        let fresh: BTreeMap<SceneOrderKey, PrimitiveHandle> = self
            .primitives
            .iter()
            .map(|(handle, held)| {
                let primitive = &held.primitive;
                if self.splits_paint(primitive.node) {
                    let key = order_key(&self.nodes, &self.node_order, primitive);
                    return (key, handle);
                }
                let vn = primitive_visual_node(&self.nodes, primitive);
                let stack = stacks.entry(vn).or_insert_with(|| {
                    let prefix: GroupPrefix =
                        group_prefix(&self.nodes, &self.node_order, vn).into();
                    order_stack(&self.nodes, &prefix, vn, primitive)
                });
                (SceneOrderKey::at(Arc::clone(stack), primitive), handle)
            })
            .collect();
        assert!(
            self.ordered == fresh,
            "retained paint order disagrees with a fresh sort"
        );
        // Painted geometry lives only for painted nodes, and every painted
        // primitive has the geometry it was cut from (Issue #217): a node
        // painter's, or the card a dialog's surface painter recorded.
        assert!(
            self.custom_paint.keys().all(|id| self
                .nodes
                .get(id)
                .is_some_and(|node| node.has_custom_paint())),
            "painted geometry held for a node that no longer paints"
        );
        assert!(
            self.primitives.iter().all(|(_, held)| !matches!(
                held.primitive.kind,
                ScenePrimitiveKind::Path { .. }
                    | ScenePrimitiveKind::LayerBegin { .. }
                    | ScenePrimitiveKind::LayerEnd { .. }
            ) || self
                .custom_paint
                .contains_key(&held.primitive.node)
                || self.widget_vector_paint.contains_key(&held.primitive.node)),
            "a painted primitive without its geometry"
        );
        assert!(
            self.primitives
                .iter()
                .all(|(handle, held)| self.ordered.get(&held.key) == Some(&handle)),
            "a retained primitive is filed under a key the order does not hold"
        );
        // The index of what a move above does not carry along is written
        // record by record, and by a move only when it gives the record
        // another frame: whole, it is what the records say.
        assert!(
            self.nodes.iter().all(|(id, node)| {
                self.unfollowing.contains(id) != super::delta::follows_parent(node)
            }) && self
                .unfollowing
                .iter()
                .all(|id| self.nodes.contains_key(id)),
            "the index of the records that do not follow their parent drifted from the node map"
        );
        // The tables a draw reads its place, clips and groups from. Kept
        // across a delta they are a judgement like the others: that nothing
        // the delta changed is in them.
        if let Some(held) = self.held_projection()
            && let Some(table) = held.mismatch(&self.build_projection_tables(), |id| {
                self.primitives.get(&id).map(|held| held.build)
            })
        {
            panic!("retained projection tables disagree with a fresh build in {table}");
        }
        // And the ones set aside, once the rows named stale since are filled
        // again: nothing else of them may be behind.
        if let Some((retired, stale)) = self.retired_projection()
            && let Some(table) = self
                .fill_projection(Some((*retired).clone()), stale)
                .mismatch(&self.build_projection_tables(), |id| {
                    self.primitives.get(&id).map(|held| held.build)
                })
        {
            panic!("projection tables filled again disagree with a fresh build in {table}");
        }
        let Some(plan) = self.derived_frame_plan() else {
            return;
        };
        match self.compile_frame_plan() {
            Ok(fresh) => assert!(
                plan.operations == fresh.operations
                    && plan.handles == fresh.handles
                    && plan.preparations == fresh.preparations
                    && plan.custom_nodes == fresh.custom_nodes
                    && plan.image_urls == fresh.image_urls
                    && plan.host_texture_slots == fresh.host_texture_slots,
                "retained frame plan disagrees with a fresh build"
            ),
            // A plan that no longer compiles is reported by `frame_plan`, not here.
            Err(_) => return,
        }
        if let Some(visibility) = self.derived_visibility() {
            let fresh = VisibilityIndex::new(self, Arc::clone(&plan));
            // A translated index keeps its shifts pending above the leaves:
            // compare what a query reads there.
            let mismatch = if visibility.translated() {
                visibility.placed_mismatch(&fresh)
            } else {
                visibility.mismatch(&fresh)
            };
            if let Some(mismatch) = mismatch {
                panic!("retained visibility index disagrees with a fresh build: {mismatch}");
            }
        }
    }

    /// The cold check of a move: every primitive of a node at or under a
    /// root that moved in this delta draws what a scene that built it again
    /// now draws, to the bit -- the same geometry in the node's own
    /// coordinates, put at the same origin, through the same forward transform
    /// and cut by the same clips. A node whose build read where it stood
    /// ([`Self::origin_bound`], [`Self::offset_bound`]) and was not built
    /// again fails here.
    ///
    /// Inline objects a presentation is moving are written by the presenter
    /// after they are built, and are left out.
    ///
    /// Rebuilds the whole scene, so it runs on the trees unit tests build.
    #[cfg(debug_assertions)]
    pub(super) fn audit_moved_primitives(&self, roots: &[StableNodeId]) {
        #[cfg(any(test, feature = "test-counters"))]
        let _quiet = super::derived_counts::quiet();
        if self.nodes.len() > RETAINED_AUDIT_LIMIT {
            return;
        }
        let mut cold = self.clone();
        let ids: Vec<StableNodeId> = cold.nodes.keys().copied().collect();
        let mut changes = super::DeltaChanges::default();
        for id in ids {
            cold.rebuild_node_primitives(id, &mut changes);
        }
        cold.invalidate_derived_all();
        let under_move =
            |id: StableNodeId| roots.iter().any(|&root| self.node_descends_from(id, root));
        let rect_bits =
            |rect: SceneRect| [rect.x, rect.y, rect.width, rect.height].map(f32::to_bits);
        let transform_bits = |t: AffineTransform| (t.0.map(f32::to_bits), t.1.map(f32::to_bits));
        for (_, held) in self.primitives.iter() {
            let id = held.primitive.id;
            let node = held.primitive.node;
            if self.glyph_objects.contains_key(&node) || !under_move(node) {
                continue;
            }
            let fresh = cold
                .primitives
                .get(&id)
                .unwrap_or_else(|| panic!("{id:?}: kept under a move, a rebuild drops it"));
            let (Some(draw), Some(cold_draw)) = (self.draw_primitive(id), cold.draw_primitive(id))
            else {
                continue;
            };
            assert_eq!(
                draw.origin.map(f32::to_bits),
                cold_draw.origin.map(f32::to_bits),
                "{id:?}: kept under a move, it is put at {:?}, a rebuild at {:?}",
                draw.origin,
                cold_draw.origin
            );
            assert!(
                transform_bits(draw.transform) == transform_bits(cold_draw.transform),
                "{id:?}: kept under a move, it is drawn through {:?}, a rebuild through {:?}",
                draw.transform,
                cold_draw.transform
            );
            assert!(
                draw.clips.len() == cold_draw.clips.len()
                    && draw
                        .clips
                        .iter()
                        .zip(cold_draw.clips.iter())
                        .all(|(clip, cold)| {
                            rect_bits(clip.bounds) == rect_bits(cold.bounds)
                                && transform_bits(clip.transform) == transform_bits(cold.transform)
                        }),
                "{id:?}: kept under a move, it is cut by {:?}, a rebuild by {:?}",
                draw.clips,
                cold_draw.clips
            );
            let mut kept = held.primitive.clone();
            kept.clips = fresh.primitive.clips.clone();
            assert!(
                kept == fresh.primitive,
                "{id:?}: kept under a move, it is not the primitive a rebuild makes:\n\
                 kept {kept:?}\nbuilt {:?}",
                fresh.primitive
            );
        }
        for (_, fresh) in cold.primitives.iter() {
            let id = fresh.primitive.id;
            assert!(
                self.primitives.contains_key(&id) || !under_move(fresh.primitive.node),
                "{id:?}: under a move, a rebuild paints it and the kept scene does not"
            );
        }
    }
}

/// Scene size up to which `apply_delta` re-derives what it retained under
/// `debug_assertions` — [`UiScene::dest_group_candidates`] and, in
/// [`UiScene::audit_retained_projection`], the paint order, the frame plan and
/// the visibility index. Unit-test scenes are a handful of nodes; product
/// scenes are thousands, and auditing those on every delta would slow debug
/// builds without testing anything the small scenes do not.
pub(super) const RETAINED_AUDIT_LIMIT: usize = 512;
