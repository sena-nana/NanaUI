//! Public AccessKit projection for hosts that own their platform adapter
//! wiring (e.g. Android via `accesskit_android`, headless tree dumps):
//! converts Runtime's backend-neutral accessibility nodes into AccessKit
//! `TreeUpdate`s with the same projector desktop hosts use.

use accesskit::{ActionRequest, TreeUpdate};
use nana_ui_runtime::{AccessibilityDelta, AccessibilityNode, AccessibilityUpdate};

use crate::projector::AccessibilityProjector;

/// Stateful Runtime -> AccessKit tree projector.
pub struct AccessTreeProjector(AccessibilityProjector);

impl AccessTreeProjector {
    /// Retain `nodes`; call `full_update` when the adapter needs its initial tree.
    pub fn new(nodes: Vec<AccessibilityNode>, interactive: bool, scale_factor: f32) -> Self {
        Self(AccessibilityProjector::retain(
            nodes,
            interactive,
            scale_factor,
            None,
            false,
        ))
    }

    /// Create an empty projector with zero initial node retention.
    pub fn new_empty(interactive: bool, scale_factor: f32) -> Self {
        Self(AccessibilityProjector::new_empty(
            interactive,
            scale_factor,
            false,
        ))
    }

    /// Replace the cached tree with `nodes` and produce a full update.
    pub fn synchronize_full(
        &mut self,
        nodes: Vec<AccessibilityNode>,
        scale_factor: f32,
    ) -> Option<TreeUpdate> {
        self.0.synchronize_full(nodes, scale_factor, None)
    }

    /// Synchronize either a full snapshot or an incremental delta.
    pub fn synchronize(
        &mut self,
        update: AccessibilityUpdate,
        scale_factor: f32,
    ) -> Option<TreeUpdate> {
        self.0.synchronize_update(update, scale_factor)
    }

    /// Apply one incremental transaction; `None` when it is stale.
    pub fn apply_delta(&mut self, delta: AccessibilityDelta) -> Option<TreeUpdate> {
        self.0.apply_delta(delta)
    }

    /// Rebuild the full tree update from the cached nodes.
    pub fn full_update(&self) -> TreeUpdate {
        self.0.full_update()
    }

    /// Drop retained node state when accessibility is deactivated or torn down.
    pub fn reset(&mut self) {
        self.0.reset();
    }

    /// Current physical-pixel scale factor used when projecting bounds.
    pub fn scale_factor(&self) -> f32 {
        self.0.scale_factor()
    }

    /// Latest retained generation, if any.
    pub fn generation(&self) -> Option<u64> {
        self.0.generation()
    }

    /// Translate a platform AccessKit action into Nana's backend-neutral
    /// request using the same capability and text-selection validation as the
    /// desktop adapter. Hosts that own their AccessKit integration (Android,
    /// embedded shells) can enqueue the returned request for Runtime.
    pub fn project_action(
        &self,
        request: ActionRequest,
    ) -> Option<nana_ui_runtime::AccessibilityActionRequest> {
        self.0.project_action_request(request)
    }
}

#[cfg(test)]
mod tests {
    use accesskit::{Action, ActionRequest, NodeId, Role, TreeId};
    use nana_ui_runtime::{
        AccessibilityAction, AccessibilityDelta, AccessibilityNode, AccessibilityRole,
        AccessibilityUpdate, LayoutBox, StableNodeId,
    };

    use super::AccessTreeProjector;

    fn node(id: u64, parent: Option<u64>, children: &[u64]) -> AccessibilityNode {
        AccessibilityNode {
            id: StableNodeId::new(id).unwrap(),
            parent: parent.and_then(StableNodeId::new),
            children: children
                .iter()
                .copied()
                .filter_map(StableNodeId::new)
                .collect(),
            role: AccessibilityRole::Generic,
            secure: false,
            label: None,
            value: None,
            description: None,
            role_description: None,
            disabled: false,
            display_only: false,
            inert: false,
            checked: None,
            mixed: false,
            orientation: None,
            selected: None,
            level: None,
            expanded: None,
            active_descendant: None,
            position_in_set: None,
            set_size: None,
            multiselectable: false,
            has_popup: false,
            multiline: false,
            editable: false,
            selection: None,
            modal: false,
            busy: false,
            invalid: false,
            live: None,
            numeric_minimum: None,
            numeric_maximum: None,
            numeric_step: None,
            numeric_value: None,
            scroll_x: None,
            scroll_y: None,
            focused: false,
            bounds: LayoutBox::default(),
            transform: None,
            scroll: [0.0, 0.0],
            clip: None,
            writing: Default::default(),
        }
    }

    #[test]
    fn empty_projector_synchronizes_snapshot_deltas_and_resets() {
        let mut projector = AccessTreeProjector::new_empty(true, 2.0);
        assert_eq!(projector.scale_factor(), 2.0);
        assert_eq!(projector.generation(), None);

        let mut button = node(2, Some(1), &[]);
        button.role = AccessibilityRole::Button;
        button.label = Some("Save".into());
        let snapshot = AccessibilityUpdate::Full {
            generation: Some(4),
            nodes: vec![node(1, None, &[2]), button.clone()],
        };
        let initial = projector.synchronize(snapshot, 2.0).expect("initial tree");
        assert_eq!(projector.generation(), Some(4));
        assert_eq!(initial.tree.as_ref().unwrap().root, NodeId(1));

        button.label = Some("Saved".into());
        let delta = AccessibilityUpdate::Delta(AccessibilityDelta {
            generation: 5,
            updated: vec![button],
            removed: Vec::new(),
        });
        let updated = projector.synchronize(delta, 2.0).expect("delta update");
        assert!(updated.tree.is_none());
        assert_eq!(updated.nodes.len(), 1);
        assert_eq!(updated.nodes[0].1.role(), Role::Button);
        assert_eq!(updated.nodes[0].1.label(), Some("Saved"));

        let action = projector
            .project_action(ActionRequest {
                action: Action::Click,
                target_tree: TreeId::ROOT,
                target_node: NodeId(2),
                data: None,
            })
            .expect("projected click");
        assert_eq!(action.action, AccessibilityAction::Click);

        projector.reset();
        assert_eq!(projector.generation(), None);
        assert!(
            projector
                .project_action(ActionRequest {
                    action: Action::Click,
                    target_tree: TreeId::ROOT,
                    target_node: NodeId(2),
                    data: None,
                })
                .is_none()
        );
    }
}
