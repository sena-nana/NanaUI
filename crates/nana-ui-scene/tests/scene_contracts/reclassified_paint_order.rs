//! A box that starts or stops being a triggered menu, or a modal frame,
//! changes where everything it holds sorts: a menu's children hang from its
//! floating surface, and a modal frame bounds the stacking of what is in
//! it. What it holds is not extracted again with it, so the scene has to
//! sort the kept records again itself.
//!
//! No component does this today: a popover publishes its floating surface
//! and a dialog its frame for as long as the node lives, and no frame of
//! this harness's runtime-driven tests reclassifies a kept node. The deltas
//! here are a runtime's first frame with one record rewritten by hand, which
//! is what another producer, or a component that swapped its visual, would
//! send.

use std::sync::Arc;

use nana_ui_core::{FlexDirection, LayoutStyle, LengthSpec, PositionSpec, SemanticColorRole};
use nana_ui_runtime::scene_contract::{
    ExtractedNode, WidgetFloatingOverlay, WidgetFloatingOverlayKind, WidgetModalFrame,
    WidgetPaintOutput,
};
use nana_ui_runtime::{
    DocumentId, LayoutBox, LayoutViewport, MeasureTextShaper, MutationQueue, NodeKind, NodeStyle,
    StableNodeId,
};
use nana_ui_scene::{RenderOperation, RuntimeDocument, SceneRect, UiScene};

const ROOT: u64 = 1;
const HOST: u64 = 2;
const HELD: u64 = 3;
const LATER: u64 = 4;
const GROUP: u64 = 5;

fn id(raw: u64) -> StableNodeId {
    StableNodeId::new(raw).unwrap()
}

fn px(value: f32) -> Option<LengthSpec> {
    Some(LengthSpec::Px(value))
}

/// A positioned box. `Fixed` puts it at the same place whatever holds it,
/// and the host is at the page's corner, so the boxes compared overlap.
fn positioned(position: PositionSpec, z_index: i32, background: SemanticColorRole) -> NodeStyle {
    NodeStyle {
        layout: Arc::new(LayoutStyle {
            position,
            offset_top: px(0.0),
            offset_left: px(0.0),
            width: px(60.0),
            height: px(40.0),
            z_index: Some(z_index),
            ..LayoutStyle::default()
        }),
        background: Some(background),
        ..NodeStyle::default()
    }
}

/// How the boxes of a page are styled: `HELD`'s position and z-index,
/// `LATER`'s z-index, and `GROUP`'s opacity.
type Boxes = (PositionSpec, i32, i32, Option<f32>);

/// The records of a page: a box (`GROUP`) holding a plain box (`HOST`) that
/// holds a positioned box (`HELD`), and a fixed box after them (`LATER`).
fn records((held, held_z, later_z, opacity): Boxes) -> Vec<ExtractedNode> {
    let document = DocumentId::new(1).unwrap();
    let mut runtime = RuntimeDocument::new(document);
    let mut queue = MutationQueue::new();
    queue.create(id(ROOT), document, NodeKind::Document);
    for (node, parent, style) in [
        (
            GROUP,
            ROOT,
            NodeStyle {
                layout: Arc::new(LayoutStyle {
                    width: px(200.0),
                    height: px(100.0),
                    direction: Some(FlexDirection::Column),
                    opacity,
                    ..LayoutStyle::default()
                }),
                ..NodeStyle::default()
            },
        ),
        (
            HOST,
            GROUP,
            NodeStyle {
                layout: Arc::new(LayoutStyle {
                    width: px(200.0),
                    height: px(100.0),
                    direction: Some(FlexDirection::Column),
                    ..LayoutStyle::default()
                }),
                background: Some(SemanticColorRole::Surface),
                ..NodeStyle::default()
            },
        ),
        (
            HELD,
            HOST,
            positioned(held, held_z, SemanticColorRole::Accent),
        ),
        (
            LATER,
            ROOT,
            positioned(PositionSpec::Fixed, later_z, SemanticColorRole::Danger),
        ),
    ] {
        queue.create(id(node), document, NodeKind::Element { tag: "div".into() });
        queue.insert(id(parent), id(node), None);
        queue.set_style(id(node), style);
    }
    runtime.context_mut().commit_mutations(queue).unwrap();
    runtime
        .flush(LayoutViewport::new(300.0, 300.0), &mut MeasureTextShaper)
        .unwrap();
    runtime.context().world().extract_document(document)
}

fn host(records: &[ExtractedNode]) -> ExtractedNode {
    records
        .iter()
        .find(|node| node.id == id(HOST))
        .cloned()
        .expect("the host is extracted")
}

/// `host` as a triggered menu placing every child it has.
fn as_menu(mut host: ExtractedNode) -> ExtractedNode {
    host.widget_paint = Some(Arc::new(WidgetPaintOutput {
        floating_overlay: Some(WidgetFloatingOverlay {
            kind: WidgetFloatingOverlayKind::TriggeredSurface,
            overlay_mount: nana_ui_core::OverlayMount::TopLayer,
            trigger_content: None,
        }),
        ..Default::default()
    }));
    host
}

/// `host` as a modal frame whose surface and body are its whole box.
fn as_modal_frame(mut host: ExtractedNode) -> ExtractedNode {
    let whole = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: host.layout.width,
        height: host.layout.height,
    };
    host.widget_paint = Some(Arc::new(WidgetPaintOutput {
        modal_frame: Some(WidgetModalFrame {
            surface: whole,
            body: whole,
            body_root: None,
            scrim_slot: None,
        }),
        ..Default::default()
    }));
    host
}

fn painted(scene: &UiScene) -> Vec<RenderOperation> {
    scene
        .visible_operations(SceneRect {
            x: -1_000.0,
            y: -1_000.0,
            width: 3_000.0,
            height: 3_000.0,
        })
        .unwrap()
}

/// How each primitive is drawn: where, cut by what, in which groups.
fn drawn(scene: &UiScene) -> Vec<String> {
    let mut drawn: Vec<_> = scene
        .primitives()
        .map(|primitive| {
            let draw = scene.draw_primitive(primitive.id).unwrap();
            let groups = scene.primitive_opacity_groups(draw.primitive);
            (
                primitive.id,
                format!(
                    "{:?} at {:?} by {:?}, cut by {:?}, at opacity {}, in {groups:?}",
                    primitive.id, draw.origin, draw.transform, draw.clips, draw.paint_opacity
                ),
            )
        })
        .collect();
    drawn.sort_by_key(|(id, _)| *id);
    drawn.into_iter().map(|(_, drawn)| drawn).collect()
}

/// Whether `HELD` is painted over `LATER`.
fn held_is_on_top(operations: &[RenderOperation]) -> bool {
    let first = |node: u64| {
        operations
            .iter()
            .position(|operation| {
                matches!(operation, RenderOperation::Draw(primitive) if primitive.node == id(node))
            })
            .unwrap_or_else(|| panic!("node {node} is painted"))
    };
    first(HELD) > first(LATER)
}

/// A scene holding `records`, and painted once so that it keeps its order,
/// its frame plan and its culling index.
fn scene_of(records: Vec<ExtractedNode>) -> (UiScene, Vec<RenderOperation>) {
    let mut scene = UiScene::new();
    scene.apply_delta(records, []);
    let operations = painted(&scene);
    (scene, operations)
}

/// The host alone is handed to the scene as `to` makes it, from a scene
/// built with it as `from` makes it: what it holds paints as in a scene
/// built that way from the start.
fn assert_repaints_like_cold(
    case: &str,
    boxes: Boxes,
    from: fn(ExtractedNode) -> ExtractedNode,
    to: fn(ExtractedNode) -> ExtractedNode,
    on_top: (bool, bool),
) {
    let with = |make: fn(ExtractedNode) -> ExtractedNode| {
        let mut records = records(boxes);
        for node in &mut records {
            if node.id == id(HOST) {
                *node = make(node.clone());
            }
        }
        records
    };
    let (mut scene, before) = scene_of(with(from));
    assert_eq!(held_is_on_top(&before), on_top.0, "{case}: before");

    scene.apply_delta([to(host(&records(boxes)))], []);

    let (cold_scene, cold) = scene_of(with(to));
    assert_eq!(held_is_on_top(&cold), on_top.1, "{case}: in a cold scene");
    assert_eq!(
        painted(&scene),
        cold,
        "{case}: the scene paints in another order than one built cold"
    );
    assert_eq!(
        drawn(&scene),
        drawn(&cold_scene),
        "{case}: the scene draws its primitives otherwise than one built cold"
    );
}

/// `host` as a widget that is neither: only what it is changes between the
/// two records, not whether a widget paints it.
fn plain(mut host: ExtractedNode) -> ExtractedNode {
    host.widget_paint = Some(Arc::new(WidgetPaintOutput::default()));
    host
}

#[test]
fn what_a_box_holds_hangs_from_its_surface_once_it_is_a_menu_and_not_after() {
    // At the same z-index the later box is on top, until the box before it
    // hangs from a menu's floating surface. A menu's items are fixed.
    // The box holding the menu is translucent: what the menu places is in
    // none of the groups its trigger is in.
    let boxes = (PositionSpec::Fixed, 0, 0, Some(0.5));
    assert_repaints_like_cold("starts placing", boxes, plain, as_menu, (false, true));
    assert_repaints_like_cold("stops placing", boxes, as_menu, plain, (true, false));
}

#[test]
fn what_a_box_holds_stacks_inside_it_once_it_is_a_modal_frame_and_not_after() {
    // A higher z-index puts the held box on top, until the frame that holds
    // it bounds its stacking: the frame is below the later box. (A fixed
    // box is bound by nothing above it, so the held box is in the flow.)
    let boxes = (PositionSpec::Relative, 5, 3, None);
    assert_repaints_like_cold(
        "starts bounding",
        boxes,
        plain,
        as_modal_frame,
        (true, false),
    );
    assert_repaints_like_cold(
        "stops bounding",
        boxes,
        as_modal_frame,
        plain,
        (false, true),
    );
}
