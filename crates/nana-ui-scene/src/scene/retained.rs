//! The retained primitive table: inserting, retiring and listing a node's
//! primitives.

use super::*;

impl UiScene {
    /// What a frame plan reads out of a primitive beyond its identity.
    fn custom_binding(kind: &ScenePrimitiveKind) -> Option<(Option<&str>, &str)> {
        match kind {
            ScenePrimitiveKind::HostTexture { texture, .. } => Some((None, texture.slot.as_ref())),
            ScenePrimitiveKind::Custom { node, .. } => {
                Some((Some(node.renderer.as_ref()), node.resource.as_ref()))
            }
            _ => None,
        }
    }
}

impl UiScene {
    pub(super) fn remove_node_primitives(&mut self, id: StableNodeId, changes: &mut DeltaChanges) {
        self.glyph_live.remove(&id);
        self.gpu_payload_live.remove(&id);
        self.widget_vector_paint.remove(&id);
        self.glyph_objects.remove(&id);
        self.retire_node_primitives(id, |_| true, changes);
    }

    /// Drop the node's primitives that `doomed` names, and their places in
    /// `ordered`.
    ///
    /// The key comes off the primitive rather than out of a fresh ancestor
    /// walk: a key computed against a node the delta has already replaced
    /// would not match the one this primitive entered `ordered` at, and would
    /// leave it there forever.
    pub(super) fn retire_node_primitives(
        &mut self,
        id: StableNodeId,
        doomed: impl Fn(&RetainedPrimitive) -> bool,
        changes: &mut DeltaChanges,
    ) {
        let slots = self
            .node_primitives(id)
            .filter(|(_, held)| doomed(held))
            .map(|(slot, _)| *slot)
            .collect::<Vec<_>>();
        for slot in slots {
            if let Some(held) = self.primitives.remove(&slot) {
                self.ordered.remove(&held.key);
                changes.structure_changed = true;
                changes.frame_plan_resources_changed |=
                    super::composition::primitive_has_summary_resource(&held.primitive.kind);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn primitives_for_node(
        &self,
        node: StableNodeId,
    ) -> impl Iterator<Item = &ScenePrimitive> {
        self.node_primitives(node).map(|(_, held)| &held.primitive)
    }

    pub(super) fn node_primitive_count(&self, node: StableNodeId) -> usize {
        self.node_primitives(node).count()
    }

    fn node_primitives(
        &self,
        node: StableNodeId,
    ) -> impl Iterator<Item = (&PrimitiveId, &RetainedPrimitive)> {
        self.primitives.range(
            PrimitiveId { node, slot: 0 }..=PrimitiveId {
                node,
                slot: u64::MAX,
            },
        )
    }

    pub(super) fn insert_primitive(
        &mut self,
        primitive: ScenePrimitive,
        changes: &mut DeltaChanges,
    ) {
        let key = paint_order::scene_order_key(
            &self.nodes,
            &self.node_order,
            &self.custom_paint,
            &mut self.rebuild_scratch,
            &primitive,
            self.primitives
                .get(&primitive.id)
                .map(|held| &held.key.stack),
        );
        let build = self.build;
        let inherited_clips = if super::is_triggered_overlay_surface(primitive.id) {
            0
        } else {
            self.current_build_parent_clips
                .filter(|&(node, _)| node == primitive.node)
                .map_or(primitive.clips.len(), |(_, count)| count)
                .min(primitive.clips.len())
        };
        if let Some(held) = self.primitives.get_mut(&primitive.id) {
            // A rebuild usually puts the same primitive back in the same
            // place. Re-entering `ordered` at a key it already holds is the
            // work this avoids.
            let moved = held.key != key;
            // A frame plan names custom nodes by renderer and resource, so one
            // slot swapping which it draws is a structural change even though
            // the slot itself stays.
            changes.structure_changed |=
                Self::custom_binding(&held.primitive.kind) != Self::custom_binding(&primitive.kind);
            changes.frame_plan_resources_changed |=
                super::composition::primitive_has_summary_resource(&held.primitive.kind)
                    || super::composition::primitive_has_summary_resource(&primitive.kind);
            // A primitive kept at another place in the order is a change to
            // the plan with nothing else changing in two cases. A painter
            // moving `draw_default()` to the other side of the children
            // re-keys the same slots (Issue #217). And a box that starts
            // hanging its children from a floating surface, or bounding
            // their stacking, re-keys what is built again under it. Every
            // other re-key comes with a change that reaches the plan by
            // itself: a reorder, a removal, or a group forming or dissolving
            // under a presentation.
            changes.structure_changed |= moved
                && (changes.order_reclassified
                    || (!self.custom_paint.is_empty()
                        && has_custom_paint(&self.nodes, primitive.node)));
            held.primitive = primitive;
            held.build = build;
            held.inherited_clips = inherited_clips;
            if moved {
                let previous = std::mem::replace(&mut held.key, key.clone());
                self.ordered.remove(&previous);
                self.ordered.insert(key);
            }
            return;
        }
        changes.structure_changed = true;
        changes.frame_plan_resources_changed |=
            super::composition::primitive_has_summary_resource(&primitive.kind);
        self.primitives.insert(
            primitive.id,
            RetainedPrimitive {
                primitive,
                key: key.clone(),
                build,
                inherited_clips,
            },
        );
        self.ordered.insert(key);
    }
}
