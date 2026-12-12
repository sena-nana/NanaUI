//! An element's `z-index` places it, with everything it holds, among the
//! boxes of the stacking context it sits in. It never reorders what it holds
//! among themselves (CSS 2.1 Appendix E): inside, a box with `z-index: auto`
//! is on level 0 and a box with `z-index: 1` paints, and takes the pointer,
//! above it, whatever `z-index` the holder has.
//!
//! The holder here is a full-size layer holding a content box and a small
//! box over the content's corner, the way a floating pane holds its body and
//! its resize handles.

use std::sync::Arc;

use nana_ui_core::{LayoutStyle, LengthSpec, PositionSpec, SemanticColorRole};
use nana_ui_runtime::{
    DocumentId, InteractionState, LayoutViewport, MeasureTextShaper, MutationQueue, NodeKind,
    NodeStyle, StableNodeId,
};
use nana_ui_scene::{RenderOperation, RuntimeDocument, SceneRect, UiScene};

const ROOT: u64 = 1;
const LAYER: u64 = 2;
const CONTENT: u64 = 3;
const HANDLE: u64 = 4;

fn id(raw: u64) -> StableNodeId {
    StableNodeId::new(raw).unwrap()
}

fn px(value: f32) -> Option<LengthSpec> {
    Some(LengthSpec::Px(value))
}

fn document() -> DocumentId {
    DocumentId::new(1).unwrap()
}

/// An absolutely placed box at the layer's corner.
fn corner_box(size: (f32, f32), z_index: Option<i32>, background: SemanticColorRole) -> NodeStyle {
    NodeStyle {
        layout: Arc::new(LayoutStyle {
            position: PositionSpec::Absolute,
            offset_top: px(0.0),
            offset_left: px(0.0),
            width: px(size.0),
            height: px(size.1),
            z_index,
            ..LayoutStyle::default()
        }),
        background: Some(background),
        ..NodeStyle::default()
    }
}

/// A page whose layer is placed by `position` with `z_index`, holding the
/// content and, after it, the handle with `z-index: 1`.
fn page(position: PositionSpec, z_index: Option<i32>) -> RuntimeDocument {
    let mut runtime = RuntimeDocument::new(document());
    let mut queue = MutationQueue::new();
    queue.create(id(ROOT), document(), NodeKind::Document);
    let layer = NodeStyle {
        layout: Arc::new(LayoutStyle {
            position,
            width: px(300.0),
            height: px(200.0),
            z_index,
            ..LayoutStyle::default()
        }),
        ..NodeStyle::default()
    };
    for (node, parent, style) in [
        (LAYER, ROOT, layer),
        (
            CONTENT,
            LAYER,
            corner_box((200.0, 100.0), None, SemanticColorRole::Surface),
        ),
        (
            HANDLE,
            LAYER,
            corner_box((20.0, 20.0), Some(1), SemanticColorRole::Accent),
        ),
    ] {
        queue.create(
            id(node),
            document(),
            NodeKind::Element { tag: "div".into() },
        );
        queue.insert(id(parent), id(node), None);
        queue.set_style(id(node), style);
        queue.set_interaction(
            id(node),
            InteractionState {
                pointer_events: node != LAYER,
                focusable: false,
            },
        );
    }
    runtime.context_mut().commit_mutations(queue).unwrap();
    runtime
        .flush(LayoutViewport::new(400.0, 300.0), &mut MeasureTextShaper)
        .unwrap();
    runtime.context_mut().rebuild_hit_test(document());
    runtime
}

/// Whether the handle is painted after (over) the content.
fn handle_paints_over_content(runtime: &RuntimeDocument) -> bool {
    let mut scene = UiScene::new();
    scene.apply_delta(runtime.context().world().extract_document(document()), []);
    let operations = scene
        .visible_operations(SceneRect {
            x: -1_000.0,
            y: -1_000.0,
            width: 3_000.0,
            height: 3_000.0,
        })
        .unwrap();
    let first = |node: u64| {
        operations
            .iter()
            .position(|operation| {
                matches!(operation, RenderOperation::Draw(primitive) if primitive.node == id(node))
            })
            .unwrap_or_else(|| panic!("node {node} is painted"))
    };
    first(HANDLE) > first(CONTENT)
}

#[test]
fn a_holders_z_index_never_reorders_what_it_holds() {
    for (case, position, z_index) in [
        ("no z-index", PositionSpec::Absolute, None),
        ("positioned, z-index 11", PositionSpec::Absolute, Some(11)),
        ("positioned, z-index -3", PositionSpec::Absolute, Some(-3)),
        ("positioned, z-index 1", PositionSpec::Absolute, Some(1)),
        // A flex item with a z-index is a stacking context too (CSS Flexbox
        // §9.3), positioned or not.
        ("flex item, z-index 11", PositionSpec::Static, Some(11)),
    ] {
        let runtime = page(position, z_index);
        assert!(
            handle_paints_over_content(&runtime),
            "{case}: the handle paints under the content"
        );
        let world = runtime.context().world();
        assert_eq!(
            world.hit_test(document(), 10.0, 10.0),
            Some(id(HANDLE)),
            "{case}: the content takes the pointer over the handle"
        );
        assert_eq!(
            world.hit_test_candidates(document(), 10.0, 10.0).first(),
            Some(&id(HANDLE)),
            "{case}: the candidates rank the content over the handle"
        );
        // Off the handle, the content still takes the pointer.
        assert_eq!(
            world.hit_test(document(), 100.0, 50.0),
            Some(id(CONTENT)),
            "{case}: the content"
        );
    }
}
