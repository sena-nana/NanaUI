//! Layout and input identity for host-composited native content.
use crate::view_components::project_common;
use crate::{
    AccessibilityRole, AccessibilityState, ComponentView, CustomPassNode, InteractionState,
    MutationQueue, NodeKind, NodeStyle, SceneGpuNode, StableNodeId, UiWorld,
};
use nana_ui_core::{LengthSpec, OverflowSpec, SemanticColorRole};
use std::sync::Arc;

pub use nana_ui_scene_ir::NATIVE_CONTENT_RENDERER;

/// The host binds `resource` and `generation` to a native surface. Scene owns
/// visibility and clipping; platform handles never enter the retained tree.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeContent {
    pub resource: Arc<str>,
    pub generation: u64,
    pub attached: bool,
    pub style: NodeStyle,
}

impl NativeContent {
    pub fn new(resource: impl Into<Arc<str>>) -> Self {
        let mut style = NodeStyle::default().surface(SemanticColorRole::Surface);
        let layout = Arc::make_mut(&mut style.layout);
        layout.width = Some(LengthSpec::Fill);
        layout.height = Some(LengthSpec::Fill);
        layout.flex_grow = Some(1.0);
        layout.flex_shrink = Some(1.0);
        layout.min_width = Some(LengthSpec::Px(0.0));
        layout.min_height = Some(LengthSpec::Px(0.0));
        layout.overflow_x = OverflowSpec::Hidden;
        layout.overflow_y = OverflowSpec::Hidden;
        Self {
            resource: resource.into(),
            generation: 0,
            attached: true,
            style,
        }
    }

    pub fn generation(mut self, generation: u64) -> Self {
        self.generation = generation;
        self
    }
    pub fn attached(mut self, attached: bool) -> Self {
        self.attached = attached;
        self
    }
    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }
}

impl ComponentView for NativeContent {
    const TYPE_ID: Option<&'static str> =
        Some(crate::component_descriptors::NATIVE_CONTENT.type_id);

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "native-content".into(),
        }
    }
    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let custom = Some(SceneGpuNode::CustomPass(
            CustomPassNode::new(
                NATIVE_CONTENT_RENDERER,
                Arc::clone(&self.resource),
                self.generation,
            )
            .with_params([if self.attached { 1.0 } else { 0.0 }]),
        ));
        if world.custom_render(id) != custom.as_ref() {
            mutations.set_custom_render(id, custom);
        }
        project_common(
            id,
            world,
            mutations,
            &self.style,
            InteractionState {
                pointer_events: true,
                focusable: true,
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                ..Default::default()
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_content_projects_generation_without_changing_identity() {
        let mut context = crate::AppContext::new();
        let document = crate::DocumentId::new(1).unwrap();
        let view = context
            .create_component(document, NativeContent::new("task/tab"))
            .unwrap();
        assert!(context.focus_node(document, view.stable_id()).unwrap());
        context
            .update_component(view, |view, _| view.generation = 2)
            .unwrap();
        let custom = context.world().custom_render(view.stable_id()).unwrap();
        let pass = custom.as_custom_pass().expect("custom pass node");
        assert_eq!(pass.resource.as_ref(), "task/tab");
        assert_eq!(pass.revision, 2);
        assert_eq!(pass.renderer_id.as_ref(), NATIVE_CONTENT_RENDERER);
    }
}
