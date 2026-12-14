//! A box that starts or stops being a triggered menu, or a modal frame,
//! changes where everything it holds sorts: a menu's children hang from its
//! floating surface, and a modal frame bounds the stacking of what is in
//! it. What it holds is not extracted again with it, so the scene has to
//! sort the kept records again itself.
//!
//! A component does reclassify a kept node: a popover is a triggered menu
//! only while it has a trigger, and an application gives or takes one with
//! `set_component` at any time. In the frames observed so far the Runtime
//! extracts what the popover holds again with it, because their own visual
//! parents change in the same frame, so the test through the Runtime at the
//! end of this file does not reach the case where the held records are kept.
//! The other deltas do: a runtime's first frame with one record rewritten by
//! hand, which is also what another producer would send.

use std::sync::Arc;

use nana_ui_core::{FlexDirection, LayoutStyle, LengthSpec, PositionSpec, SemanticColorRole};
use nana_ui_runtime::scene_contract::{
    ExtractedNode, WidgetFloatingOverlay, WidgetFloatingOverlayKind, WidgetModalFrame,
    WidgetPaintOutput,
};
use nana_ui_runtime::{
    DocumentId, LayoutBox, LayoutViewport, MeasureTextShaper, MutationQueue, NodeKind, NodeStyle,
    Popover, StableNodeId, Stack,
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
        ..WidgetPaintOutput::with_node_text()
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
        ..WidgetPaintOutput::with_node_text()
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
    host.widget_paint = Some(Arc::new(WidgetPaintOutput::with_node_text()));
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

fn popover(trigger: bool, open: bool) -> Popover {
    let popover = Popover::new().open(open);
    if trigger {
        popover.trigger_icon(nana_ui_core::Icon::Add, "More")
    } else {
        popover
    }
}

/// Whether the record `scene` keeps for `node` publishes a floating surface.
fn places_its_children(scene: &UiScene, node: StableNodeId) -> bool {
    scene
        .extracted_node(node)
        .expect("the popover is kept")
        .widget_paint
        .as_deref()
        .is_some_and(|paint| paint.floating_overlay.is_some())
}

/// A popover holding two boxes, between two others, has its trigger given or
/// taken by `set_component`: the scene the Runtime keeps paints what a scene
/// built cold from the same world, presenting the same motion, paints.
fn assert_a_trigger_given_or_taken_paints_like_cold(had_trigger: bool, open: bool) {
    let document = DocumentId::new(1).unwrap();
    let viewport = LayoutViewport::new(320.0, 240.0);
    let mut runtime = RuntimeDocument::new(document);
    let labelled = |name: &str| Popover::new().trigger_icon(nana_ui_core::Icon::Add, name);
    let context = runtime.context_mut();
    let root = context
        .create_component(document, Stack::column(0.0))
        .unwrap();
    let before = context
        .create_component(document, labelled("Before"))
        .unwrap();
    context.append_child(root, before).unwrap();
    let toggled = context
        .create_component(document, popover(had_trigger, open))
        .unwrap();
    context.append_child(root, toggled).unwrap();
    for name in ["A", "B"] {
        let held = context.create_component(document, labelled(name)).unwrap();
        context.append_child(toggled, held).unwrap();
    }
    let after = context
        .create_component(document, labelled("After"))
        .unwrap();
    context.append_child(root, after).unwrap();
    runtime.flush(viewport, &mut MeasureTextShaper).unwrap();
    let _ = painted(runtime.scene());
    assert_eq!(
        places_its_children(runtime.scene(), toggled.stable_id()),
        had_trigger
    );

    runtime
        .context_mut()
        .set_component(toggled, popover(!had_trigger, open))
        .unwrap();
    runtime.flush(viewport, &mut MeasureTextShaper).unwrap();
    assert_eq!(
        places_its_children(runtime.scene(), toggled.stable_id()),
        !had_trigger,
        "the kept popover was not reclassified"
    );

    // An opening popover fades in, and a fading box is a group: the cold
    // scene presents the same store at the same time, or it would sort what
    // the popover holds outside it.
    let world = runtime.context().world();
    let mut cold = UiScene::new();
    cold.apply_delta(world.extract_document(document), []);
    cold.set_presentation_frame_interval(world.presentation_frame_interval());
    cold.apply_presentation(
        world.presentation_store(),
        world.animation_now(),
        Some(world.motion_descriptors()),
    );
    assert_eq!(painted(runtime.scene()), painted(&cold));
    assert_eq!(drawn(runtime.scene()), drawn(&cold));
}

#[test]
fn a_popover_given_or_taken_its_trigger_paints_like_a_cold_scene() {
    for had_trigger in [true, false] {
        for open in [true, false] {
            assert_a_trigger_given_or_taken_paints_like_cold(had_trigger, open);
        }
    }
}
