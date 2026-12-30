//! The retained primitive table: inserting, retiring and listing a node's
//! primitives.

use super::*;

impl UiScene {
    /// What a frame plan reads out of a primitive beyond its identity.
    fn custom_binding(kind: &ScenePrimitiveKind) -> Option<(Option<&str>, &str)> {
        match kind {
            ScenePrimitiveKind::HostTexture { texture, .. } => Some((None, texture.slot.as_ref())),
            ScenePrimitiveKind::Custom { node, .. } => {
                Some((Some(node.renderer_id.as_ref()), node.resource.as_ref()))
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
        self.suppressed_primitives.remove(&id);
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
        self.nodes.get(&node).map_or_else(
            || self.node_primitives(node).count(),
            |m| usize::from(m.slot_count),
        )
    }

    pub(super) fn node_primitives(
        &self,
        node: StableNodeId,
    ) -> impl Iterator<Item = (&PrimitiveId, &RetainedPrimitive)> {
        self.primitives.of_node(node)
    }

    pub(super) fn insert_primitive(
        &mut self,
        primitive: ScenePrimitive,
        changes: &mut DeltaChanges,
    ) {
        self.insert_primitive_with_reproject(primitive, PrimitiveReproject::default(), changes);
    }

    pub(super) fn insert_primitive_with_reproject(
        &mut self,
        primitive: ScenePrimitive,
        mut reproject: PrimitiveReproject,
        changes: &mut DeltaChanges,
    ) {
        reproject.is_node_text = self.emitting_node_text;
        // How many of the primitive's clips are its parent's: a reprojection
        // replaces exactly that prefix, so a primitive held while its node is
        // hidden must say so too, or the parent chain it was built under is
        // kept as its own and the next one is put in front of it.
        let inherited_clips = if super::is_triggered_overlay_surface(primitive.id) {
            0
        } else {
            self.current_build_parent_clips
                .filter(|&(node, _)| node == primitive.node)
                .map_or(primitive.clips.len(), |(_, count)| count)
                .min(primitive.clips.len())
        };
        if self.suppressed_build_target == Some(primitive.node) {
            self.suppressed_primitives
                .entry(primitive.node)
                .or_default()
                .primitives
                .push(RetainedPrimitive {
                    primitive,
                    key: SceneOrderKey::default_for_suppressed(),
                    build: self.build,
                    inherited_clips,
                    reproject,
                });
            return;
        }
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
        if let Some(handle) = self.primitives.handle_of(&primitive.id)
            && let Some(held) = self.primitives.at(handle)
        {
            let moved = held.key != key;
            changes.structure_changed |=
                Self::custom_binding(&held.primitive.kind) != Self::custom_binding(&primitive.kind);
            changes.frame_plan_resources_changed |=
                super::composition::primitive_has_summary_resource(&held.primitive.kind)
                    || super::composition::primitive_has_summary_resource(&primitive.kind);
            changes.structure_changed |= moved
                && (changes.order_reclassified
                    || (!self.custom_paint.is_empty()
                        && has_custom_paint(&self.nodes, primitive.node)));
            if moved {
                self.ordered.remove(&held.key);
                self.ordered.insert(key.clone(), handle);
            }
            self.primitives.update(handle, |held| {
                *held = RetainedPrimitive {
                    primitive,
                    key,
                    build,
                    inherited_clips,
                    reproject,
                };
            });
            return;
        }
        changes.structure_changed = true;
        changes.frame_plan_resources_changed |=
            super::composition::primitive_has_summary_resource(&primitive.kind);
        let handle = self.primitives.insert(RetainedPrimitive {
            primitive,
            key: key.clone(),
            build,
            inherited_clips,
            reproject,
        });
        self.ordered.insert(key, handle);
    }
}
