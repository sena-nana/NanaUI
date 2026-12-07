//! What each classification of a kept record decides, one scenario a read:
//! built cold, and again after a delta that re-extracts only part of the tree.

use nana_ui_runtime::scene_contract::{
    ExtractedLayout, WidgetFloatingOverlay, WidgetFloatingOverlayKind, WidgetModalFrame,
    WidgetPaintOutput,
};

use super::*;

const CLIPPER: SceneRect = SceneRect {
    x: 0.0,
    y: 0.0,
    width: 100.0,
    height: 80.0,
};

fn boxed(value: u64, parent: Option<u64>, children: &[u64], at: [f32; 4]) -> ExtractedNode {
    let mut boxed = node(value, parent, children);
    boxed.layout = LayoutBox {
        x: at[0],
        y: at[1],
        width: at[2],
        height: at[3],
    };
    tinted(boxed, 0.5)
}

fn tinted(mut node: ExtractedNode, red: f32) -> ExtractedNode {
    let layout = Arc::make_mut(&mut node.source_style.layout);
    layout.paint_colors = nana_ui_core::PaintColorSlots {
        background: Some(nana_ui_core::PaintColor::srgb([red, 0.0, 1.0, 1.0])),
        ..Default::default()
    }
    .into();
    node
}

fn clipping(mut node: ExtractedNode) -> ExtractedNode {
    let layout = Arc::make_mut(&mut node.source_style.layout);
    layout.overflow_x = nana_ui_core::OverflowSpec::Hidden;
    layout.overflow_y = nana_ui_core::OverflowSpec::Hidden;
    node
}

fn fixed(mut node: ExtractedNode) -> ExtractedNode {
    Arc::make_mut(&mut node.source_style.layout).position = nana_ui_core::PositionSpec::Fixed;
    node
}

/// A triggered menu: `node` is the trigger, and every child but
/// `trigger_content` is placed by its hanging surface.
fn menu(mut node: ExtractedNode, trigger_content: Option<u64>) -> ExtractedNode {
    node.widget_paint = Some(Arc::new(WidgetPaintOutput {
        floating_overlay: Some(WidgetFloatingOverlay {
            kind: WidgetFloatingOverlayKind::TriggeredSurface,
            overlay_mount: nana_ui_core::OverlayMount::TopLayer,
            trigger_content: trigger_content.map(id),
        }),
        ..Default::default()
    }));
    node
}

/// An absolute box whose clip chain hangs from `clip_parent`, not its parent.
fn hung_from(mut node: ExtractedNode, clip_parent: u64) -> ExtractedNode {
    node.extracted_layout = Some(ExtractedLayout {
        generation: 0,
        clip_parent: Some(id(clip_parent)),
        scroll_metrics: None,
        atomic_inline: false,
        sticky_boxes: nana_ui_runtime::StickyBoxes {
            padding_box: node.layout,
            content_box: node.layout,
            scroll_extent: node.layout,
        },
    });
    node
}

fn prime(scene: &UiScene) {
    let _ = scene
        .visible_operations(SceneRect {
            x: -1_000.0,
            y: -1_000.0,
            width: 3_000.0,
            height: 3_000.0,
        })
        .expect("visibility index");
}

fn scene_of(nodes: impl IntoIterator<Item = ExtractedNode>) -> UiScene {
    let mut scene = UiScene::new();
    scene.apply_delta(nodes, []);
    prime(&scene);
    scene
}

type Drawn = (
    PrimitiveId,
    [u32; 6],
    Vec<([u32; 4], [u32; 6])>,
    u32,
    [u32; 2],
    Vec<StableNodeId>,
);

/// Every primitive as a painter is handed it, in paint order.
fn drawn(scene: &UiScene) -> Vec<Drawn> {
    let bits = |rect: SceneRect| [rect.x, rect.y, rect.width, rect.height].map(f32::to_bits);
    scene
        .primitives()
        .map(|primitive| {
            let draw = scene.draw_primitive(primitive.id).expect("primitive draws");
            let clips = draw
                .clips
                .iter()
                .map(|clip| (bits(clip.bounds), clip.transform.0.map(f32::to_bits)))
                .collect();
            (
                primitive.id,
                draw.transform.0.map(f32::to_bits),
                clips,
                draw.paint_opacity.to_bits(),
                draw.origin.map(f32::to_bits),
                scene
                    .primitive_opacity_groups(primitive)
                    .iter()
                    .map(|group| group.node)
                    .collect(),
            )
        })
        .collect()
}

/// The scene a delta left draws what a scene built from `nodes` draws.
fn assert_draws_like_cold(scene: &UiScene, nodes: impl IntoIterator<Item = ExtractedNode>) {
    assert_eq!(drawn(scene), drawn(&scene_of(nodes)));
}

/// The clips `node`'s own quad is drawn under.
fn draw_clips(scene: &UiScene, node: u64) -> Vec<SceneRect> {
    let primitive = scene
        .primitives()
        .find(|primitive| primitive.node == id(node))
        .expect("the node paints");
    scene
        .draw_primitive(primitive.id)
        .expect("primitive draws")
        .clips
        .iter()
        .map(|clip| clip.bounds)
        .collect()
}

/// The groups `node`'s own quad is composited in, outermost first.
fn groups(scene: &UiScene, node: u64) -> Vec<StableNodeId> {
    let primitive = scene
        .primitives()
        .find(|primitive| primitive.node == id(node))
        .expect("the node paints");
    scene
        .primitive_opacity_groups(primitive)
        .iter()
        .map(|group| group.node)
        .collect()
}

/// The clips `node`'s own quad was built with: its ancestors' and its own.
fn built_clips(scene: &UiScene, node: u64) -> Vec<SceneRect> {
    scene
        .primitives()
        .find(|primitive| primitive.node == id(node))
        .expect("the node paints")
        .clips
        .iter()
        .map(|clip| clip.bounds)
        .collect()
}

/// A menu under a translucent clipping box. Its trigger content, and what
/// that holds, are the trigger's. The item it places is laid out against the
/// viewport and hangs with the surface, with what the item holds.
fn menu_tree(red: f32) -> [ExtractedNode; 7] {
    let mut group = clipping(boxed(2, Some(1), &[3], [0.0, 0.0, 100.0, 80.0]));
    Arc::make_mut(&mut group.source_style.layout).opacity = Some(0.5);
    [
        boxed(1, None, &[2], [0.0, 0.0, 800.0, 600.0]),
        group,
        menu(
            boxed(3, Some(2), &[4, 5], [10.0, 10.0, 50.0, 20.0]),
            Some(4),
        ),
        tinted(boxed(4, Some(3), &[7], [10.0, 10.0, 50.0, 20.0]), red),
        tinted(
            fixed(boxed(5, Some(3), &[6], [300.0, 300.0, 80.0, 30.0])),
            red,
        ),
        tinted(boxed(6, Some(5), &[], [300.0, 300.0, 80.0, 30.0]), red),
        tinted(boxed(7, Some(4), &[], [10.0, 10.0, 50.0, 20.0]), red),
    ]
}

fn assert_only_the_trigger_is_in_the_group(scene: &UiScene) {
    for trigger in [3, 4, 7] {
        assert_eq!(draw_clips(scene, trigger), [CLIPPER], "{trigger} draws");
        assert_eq!(groups(scene, trigger), [id(2)], "{trigger} fades");
    }
    for placed in [5, 6] {
        assert_eq!(draw_clips(scene, placed), [], "{placed} draws");
        assert_eq!(groups(scene, placed), [], "{placed} fades");
    }
}

#[test]
fn what_a_menu_places_is_outside_the_groups_its_trigger_is_in() {
    let mut scene = scene_of(menu_tree(0.5));
    assert_only_the_trigger_is_in_the_group(&scene);

    // Only what the menu holds is extracted again, so each is built from
    // what its parent hands down.
    let [_, _, _, content, item, held, mark] = menu_tree(0.9);
    scene.apply_delta([content, item, held, mark], []);
    assert_only_the_trigger_is_in_the_group(&scene);
    assert_draws_like_cold(&scene, menu_tree(0.9));
}

fn escaping_tree(red: f32) -> [ExtractedNode; 4] {
    [
        boxed(1, None, &[2], [0.0, 0.0, 800.0, 600.0]),
        clipping(boxed(2, Some(1), &[3], [0.0, 0.0, 100.0, 80.0])),
        hung_from(boxed(3, Some(2), &[4], [300.0, 300.0, 50.0, 50.0]), 1),
        tinted(boxed(4, Some(3), &[], [300.0, 300.0, 50.0, 50.0]), red),
    ]
}

#[test]
fn what_an_escaping_box_holds_is_not_cut_by_the_box_it_escaped() {
    let mut scene = scene_of(escaping_tree(0.5));
    for escaped in [3, 4] {
        assert_eq!(draw_clips(&scene, escaped), [], "{escaped} draws");
        assert_eq!(built_clips(&scene, escaped), [], "{escaped} is built");
    }

    let [_, _, _, held] = escaping_tree(0.9);
    scene.apply_delta([held], []);
    for escaped in [3, 4] {
        assert_eq!(draw_clips(&scene, escaped), [], "{escaped} draws");
        assert_eq!(built_clips(&scene, escaped), [], "{escaped} is built");
    }
    assert_draws_like_cold(&scene, escaping_tree(0.9));
}

fn fixed_tree(red: f32) -> [ExtractedNode; 4] {
    [
        boxed(1, None, &[2], [0.0, 0.0, 800.0, 600.0]),
        clipping(boxed(2, Some(1), &[3], [0.0, 0.0, 100.0, 80.0])),
        tinted(
            fixed(boxed(3, Some(2), &[4], [300.0, 300.0, 50.0, 50.0])),
            red,
        ),
        tinted(boxed(4, Some(3), &[], [300.0, 300.0, 50.0, 50.0]), red),
    ]
}

#[test]
fn a_fixed_box_built_again_is_not_cut_by_what_holds_it() {
    let mut scene = scene_of(fixed_tree(0.5));
    for fixed in [3, 4] {
        assert_eq!(draw_clips(&scene, fixed), [], "{fixed} draws");
        assert_eq!(built_clips(&scene, fixed), [], "{fixed} is built");
    }

    let [_, _, fixed, held] = fixed_tree(0.9);
    scene.apply_delta([fixed, held], []);
    for fixed in [3, 4] {
        assert_eq!(draw_clips(&scene, fixed), [], "{fixed} draws");
        assert_eq!(built_clips(&scene, fixed), [], "{fixed} is built");
    }
    assert_draws_like_cold(&scene, fixed_tree(0.9));
}

/// A card turned to show its back, which it hides, holding a fixed box.
fn turned_tree(red: f32) -> [ExtractedNode; 3] {
    let mut stage = boxed(1, None, &[2], [0.0, 0.0, 800.0, 600.0]);
    Arc::make_mut(&mut stage.source_style.layout).transforms = nana_ui_core::TransformStyle {
        css_perspective: Some(800.0),
        ..Default::default()
    }
    .into();
    let mut card = boxed(2, Some(1), &[3], [50.0, 50.0, 100.0, 100.0]);
    Arc::make_mut(&mut card.source_style.layout).transforms = nana_ui_core::TransformStyle {
        transform_3d: Some(nana_ui_core::PaintMat4::rotate_y(180_f32.to_radians())),
        backface_visibility: nana_ui_core::BackfaceVisibility::Hidden,
        ..Default::default()
    }
    .into();
    [
        stage,
        card,
        tinted(
            fixed(boxed(3, Some(2), &[], [300.0, 300.0, 50.0, 50.0])),
            red,
        ),
    ]
}

#[test]
fn a_fixed_box_keeps_painting_when_what_holds_it_turns_its_back() {
    // Layout places a fixed box against the viewport, so it takes none of
    // the 3D context above it: the card is gone, the box is not.
    let paints = |scene: &UiScene, node: u64| scene.primitives().any(|p| p.node == id(node));
    let mut scene = scene_of(turned_tree(0.5));
    assert!(!paints(&scene, 2));
    assert!(paints(&scene, 3));

    let [_, _, fixed] = turned_tree(0.9);
    scene.apply_delta([fixed], []);
    assert!(paints(&scene, 3));
    assert_draws_like_cold(&scene, turned_tree(0.9));
}

#[test]
fn an_inline_overlay_a_menu_places_hangs_from_the_menus_surface() {
    use nana_ui_runtime::scene_contract::VisualParent;
    // A select in a menu: its own floating layer is mounted inline, which is
    // on the surface for an item the menu places and on the trigger for the
    // trigger content.
    let select = |value: u64| {
        let mut select = boxed(value, Some(1), &[], [0.0, 0.0, 40.0, 20.0]);
        select.widget_paint = Some(Arc::new(WidgetPaintOutput {
            floating_overlay: Some(WidgetFloatingOverlay {
                kind: WidgetFloatingOverlayKind::AttachedPopup,
                overlay_mount: nana_ui_core::OverlayMount::Inline,
                trigger_content: None,
            }),
            ..Default::default()
        }));
        select
    };
    let mounts = |places: bool| {
        let host = boxed(1, None, &[2, 3], [0.0, 0.0, 100.0, 80.0]);
        let host = if places { menu(host, Some(2)) } else { host };
        let scene = scene_of([host, select(2), select(3)]);
        [2, 3].map(|value| {
            let select = Arc::clone(scene.nodes.get(&id(value)).unwrap());
            effective_overlay_visual_parent(&scene.nodes, &select)
        })
    };
    assert_eq!(
        mounts(true),
        [VisualParent::Node(id(1)), VisualParent::Overlay(id(1))]
    );
    assert_eq!(mounts(false), [VisualParent::Node(id(1)); 2]);
}

#[test]
fn a_delta_names_the_box_that_starts_or_stops_cutting_each_child() {
    // The two records differ in nothing but the frame: with it the box cuts
    // each child to its surface, so what the delta lists under `clips` is
    // the box either way it turns, and not when it is only extracted again.
    // The box is a stacking context either way, so that the frame does not
    // also change the order of what it holds.
    let host = |frame: bool| {
        let mut host = boxed(2, Some(1), &[3], [20.0, 30.0, 60.0, 40.0]);
        let layout = Arc::make_mut(&mut host.source_style.layout);
        layout.position = nana_ui_core::PositionSpec::Relative;
        layout.z_index = Some(0);
        let surface = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 60.0,
            height: 40.0,
        };
        host.widget_paint = Some(Arc::new(WidgetPaintOutput {
            modal_frame: frame.then_some(WidgetModalFrame {
                surface,
                body: surface,
                body_root: None,
                scrim_slot: None,
            }),
            ..Default::default()
        }));
        host
    };
    let tree = |frame: bool| {
        [
            boxed(1, None, &[2], [0.0, 0.0, 800.0, 600.0]),
            host(frame),
            boxed(3, Some(2), &[], [400.0, 300.0, 80.0, 50.0]),
        ]
    };
    for starts in [true, false] {
        let mut scene = scene_of(tree(!starts));
        let again = scene.apply_delta([host(!starts)], []);
        assert_eq!(again.clips, [], "starts: {starts}, extracted again");
        let turned = scene.apply_delta([host(starts)], []);
        assert_eq!(turned.clips, [id(2)], "starts: {starts}");
        assert_draws_like_cold(&scene, tree(starts));
    }
}
