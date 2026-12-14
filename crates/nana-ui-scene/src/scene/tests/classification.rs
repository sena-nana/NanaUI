//! What each classification of a kept record decides, one scenario a read:
//! built cold, and again after a delta that re-extracts only part of the tree.

use nana_ui_runtime::scene_contract::{
    ExtractedLayout, VisualParent, WidgetFloatingOverlay, WidgetFloatingOverlayKind,
    WidgetModalFrame, WidgetPaintOutput,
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
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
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
            ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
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
fn a_box_that_starts_or_stops_cutting_each_child_cuts_it_in_that_delta() {
    // The two records differ in nothing but the frame: with it the box cuts
    // each child to its surface, so the child is cut by something else
    // either way the box turns, and not when it is only extracted again.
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
            ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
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
        let cut = draw_clips(&scene, 3);
        scene.apply_delta([host(!starts)], []);
        assert_eq!(
            draw_clips(&scene, 3),
            cut,
            "starts: {starts}, extracted again"
        );
        scene.apply_delta([host(starts)], []);
        assert_ne!(draw_clips(&scene, 3), cut, "starts: {starts}");
        assert_draws_like_cold(&scene, tree(starts));
    }
}

/// `rows` rows under one root, each a chain `depth` deep: nothing in it
/// leaves its parent, so every box is a plain child.
fn plain_tree(rows: u64, depth: u64, red: f32) -> Vec<ExtractedNode> {
    let row_root = |row: u64| 2 + row * depth;
    let mut nodes = vec![boxed(
        1,
        None,
        &(0..rows).map(row_root).collect::<Vec<_>>(),
        [0.0, 0.0, 800.0, 600.0],
    )];
    for row in 0..rows {
        for level in 0..depth {
            let value = row_root(row) + level;
            let parent = if level == 0 { 1 } else { value - 1 };
            let children: &[u64] = if level + 1 < depth { &[value + 1] } else { &[] };
            nodes.push(tinted(
                boxed(value, Some(parent), children, [0.0, row as f32, 10.0, 1.0]),
                red,
            ));
        }
    }
    nodes
}

/// The whole chains folded while `work` runs on this thread.
fn chain_folds(work: impl FnOnce()) -> usize {
    use super::super::ancestors::CHAIN_FOLDS;
    let before = CHAIN_FOLDS.with(std::cell::Cell::get);
    work();
    CHAIN_FOLDS.with(std::cell::Cell::get) - before
}

#[test]
fn plain_children_take_what_their_parent_hands_down_instead_of_folding_their_chain() {
    // Past the size the debug audits rebuild a scene at, so that what is
    // counted is the scene's own work. A plain child is handed its state in
    // one step, whatever is above it: building the tree, projecting it and
    // rebuilding all of it fold no more chains for four times the boxes.
    let folds = |rows: u64| {
        let nodes = plain_tree(rows, 40, 0.5);
        assert!(nodes.len() > super::super::RETAINED_AUDIT_LIMIT);
        let mut scene = UiScene::new();
        let build = chain_folds(|| {
            scene.apply_delta(nodes, []);
        });
        let project = chain_folds(|| {
            let first = scene.primitives().next().expect("a primitive").id;
            scene.draw_primitive(first).expect("the projection builds");
        });
        let rebuild = chain_folds(|| {
            scene.apply_delta(plain_tree(rows, 40, 0.9).into_iter().skip(1), []);
        });
        let project_again = chain_folds(|| {
            let first = scene.primitives().next().expect("a primitive").id;
            scene.draw_primitive(first).expect("the projection builds");
        });
        [build, project, rebuild, project_again]
    };
    let small = folds(30);
    assert_eq!(small, folds(120), "folds grow with the tree");
    assert!(
        small.iter().all(|&folds| folds <= 2),
        "a tree of plain children folds whole chains: {small:?}"
    );
}

#[test]
fn a_sticky_box_is_bound_to_nothing_above_the_fixed_box_that_holds_it() {
    // Layout places the fixed box against the viewport, so nothing above it
    // moves what sticks inside it: a scroll of the outer box has no sticky
    // branch to derive again.
    let mut sticky = boxed(3, Some(2), &[], [300.0, 320.0, 40.0, 20.0]);
    let layout = Arc::make_mut(&mut sticky.source_style.layout);
    layout.position = nana_ui_core::PositionSpec::Sticky;
    layout.offset_top = Some(nana_ui_core::LengthSpec::Px(10.0));
    let scene = scene_of([
        clipping(boxed(1, None, &[2], [0.0, 0.0, 800.0, 600.0])),
        fixed(boxed(2, Some(1), &[3], [300.0, 300.0, 100.0, 100.0])),
        sticky,
    ]);
    assert!(scene.sticky_nodes.has_dependents(id(2)));
    assert!(!scene.sticky_nodes.has_dependents(id(1)));
}

/// A scroller holding a box whose clip chain hangs from the scroller, or
/// from the root past it.
fn scrolled_tree(clip_parent: u64, scroll: f32) -> [ExtractedNode; 3] {
    let mut scroller = clipping(boxed(2, Some(1), &[3], [0.0, 0.0, 100.0, 80.0]));
    scroller.scroll_offset.y = scroll;
    [
        boxed(1, None, &[2], [0.0, 0.0, 800.0, 600.0]),
        scroller,
        hung_from(
            boxed(3, Some(2), &[], [10.0, 40.0, 20.0, 20.0]),
            clip_parent,
        ),
    ]
}

/// What a painter culling to each thin strip of the page draws, in the scene
/// a delta left and in one built from `nodes`.
fn assert_culls_like_cold(scene: &UiScene, nodes: impl IntoIterator<Item = ExtractedNode>) {
    let cold = scene_of(nodes);
    for row in -8..20 {
        let strip = SceneRect {
            x: 0.0,
            y: row as f32 * 5.0,
            width: 800.0,
            height: 5.0,
        };
        assert_eq!(
            scene.visible_operations(strip).unwrap(),
            cold.visible_operations(strip).unwrap(),
            "a painter culling to {strip:?} draws other primitives than in a cold scene"
        );
    }
}

#[test]
fn a_box_a_move_lets_out_of_its_scroller_stays_put_when_the_scroller_scrolls() {
    let escapes = |scene: &UiScene| {
        let kept = SceneTraits::has(scene.nodes.get(&id(3)).unwrap(), SceneTraits::ESCAPES_CLIP);
        assert_eq!(
            scene.escaped_nodes.contains(&id(3)),
            kept,
            "the boxes a scroll derives again are the ones classified as escaping"
        );
        kept
    };
    for lets_out in [true, false] {
        let (before, after) = if lets_out { (2, 1) } else { (1, 2) };
        let mut scene = scene_of(scrolled_tree(before, 0.0));
        assert_eq!(escapes(&scene), !lets_out);

        // The move only gives the kept record another layout result, which
        // names another clip parent: nothing is extracted again. Such a move
        // has only been made by hand, here: where a style change gives a
        // box another clip parent (relative to static, say) the runtime
        // extracts the box again rather than moving it.
        let [_, _, held] = scrolled_tree(after, 0.0);
        scene.apply_delta_with_moves(
            [],
            [nana_ui_runtime::scene_contract::ExtractedMove {
                id: held.id,
                layout: held.layout,
                // Measured from the page, as the record's frame says.
                local_layout: held.layout,
                layout_frame: held.layout_frame,
                extracted_layout: held.extracted_layout,
            }],
            [],
        );
        assert_eq!(escapes(&scene), lets_out);
        prime(&scene);

        let [_, scroller, _] = scrolled_tree(after, 30.0);
        scene.apply_delta([scroller], []);
        assert_draws_like_cold(&scene, scrolled_tree(after, 30.0));
        assert_culls_like_cold(&scene, scrolled_tree(after, 30.0));
    }
}

/// `nodes`, each measured from its parent's origin as layout publishes a
/// box in flow; a root and a `fixed` box are measured from the page.
fn framed<const N: usize>(mut nodes: [ExtractedNode; N]) -> [ExtractedNode; N] {
    let origins: Vec<(StableNodeId, [f32; 2])> = nodes
        .iter()
        .map(|node| (node.id, [node.layout.x, node.layout.y]))
        .collect();
    for node in &mut nodes {
        let from = node
            .parent
            .filter(|_| node.source_style.layout.position != nana_ui_core::PositionSpec::Fixed)
            .and_then(|parent| origins.iter().find(|(id, _)| *id == parent));
        node.local_layout = node.layout;
        node.layout_frame = match from {
            Some((_, origin)) => {
                node.local_layout.x -= origin[0];
                node.local_layout.y -= origin[1];
                nana_ui_runtime::LayoutFrame::Parent
            }
            None => nana_ui_runtime::LayoutFrame::Page,
        };
    }
    nodes
}

/// A box (2) holding a box (3) that holds a box (4) with a box of its own
/// (5): 2 stands `outer` down the page, 4 stands `inner` down the box that
/// holds it. `holder_fixed` and `inner_fixed` take 3 and 4 out of the flow.
fn nested_tree(
    outer: f32,
    inner: f32,
    holder_fixed: bool,
    inner_fixed: bool,
) -> [ExtractedNode; 5] {
    // A `fixed` box stays where it is when the box that holds it moves.
    let holder_at = 10.0 + if holder_fixed { 0.0 } else { outer };
    let inner_at = if inner_fixed { 15.0 } else { holder_at + 5.0 } + inner;
    let holder = boxed(3, Some(2), &[4], [20.0, holder_at, 60.0, 40.0]);
    let innermost = boxed(4, Some(3), &[5], [30.0, inner_at, 20.0, 10.0]);
    framed([
        boxed(1, None, &[2], [0.0, 0.0, 800.0, 600.0]),
        boxed(2, Some(1), &[3], [0.0, outer, 100.0, 60.0]),
        if holder_fixed { fixed(holder) } else { holder },
        if inner_fixed {
            fixed(innermost)
        } else {
            innermost
        },
        // A moved root's own bounds are derived again; what it holds is
        // what its shift carries.
        boxed(5, Some(4), &[], [32.0, inner_at + 2.0, 6.0, 6.0]),
    ])
}

#[test]
fn a_box_moved_under_a_moved_box_is_culled_where_both_moves_leave_it() {
    // A move shifts the culling bounds of everything that follows its root,
    // so a root moved under another is shifted by its own move alone: by
    // what the two leave it at, less what the root above already moved it.
    // What stands between them is whatever the flow, or a `fixed` box that
    // follows no root, puts there.
    //
    // The two `fixed` shapes pass whether or not the walk for the root above
    // stops at a `fixed` box. That rests on the runtime's contract that a
    // `fixed` box is measured from the page (`framed` lays them out so): it
    // is then one of the boxes that follow no root, and every bound under it
    // is derived again after the shifts. Only for a `fixed` box a producer
    // measures from its parent does stopping the walk decide the answer,
    // and no test here builds one.
    for (holder_fixed, inner_fixed) in [(false, false), (true, false), (false, true)] {
        let mut scene = scene_of(nested_tree(0.0, 0.0, holder_fixed, inner_fixed));
        let after = || nested_tree(15.0, 5.0, holder_fixed, inner_fixed);
        let [_, outer, _, inner, _] = after();
        scene.apply_delta_with_moves(
            [],
            [outer, inner].map(|node| nana_ui_runtime::scene_contract::ExtractedMove {
                id: node.id,
                layout: node.layout,
                local_layout: node.local_layout,
                layout_frame: node.layout_frame,
                extracted_layout: node.extracted_layout,
            }),
            [],
        );
        assert_draws_like_cold(&scene, after());
        assert_culls_like_cold(&scene, after());
    }
}

fn raised(mut node: ExtractedNode, z_index: i32) -> ExtractedNode {
    let layout = Arc::make_mut(&mut node.source_style.layout);
    layout.position = nana_ui_core::PositionSpec::Relative;
    layout.z_index = Some(z_index);
    node.z_index = z_index;
    node
}

fn nearest_modal_menu(mut node: ExtractedNode) -> ExtractedNode {
    node.widget_paint = Some(Arc::new(WidgetPaintOutput {
        floating_overlay: Some(WidgetFloatingOverlay {
            kind: WidgetFloatingOverlayKind::TriggeredSurface,
            overlay_mount: nana_ui_core::OverlayMount::NearestModal,
            trigger_content: None,
        }),
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
    }));
    node
}

/// What the host of [`hung_tree`] is: its widget paint is there either way,
/// so only what it says changes.
#[derive(Clone, Copy, PartialEq)]
enum Host {
    Plain,
    ModalFrame,
    Menu,
}

/// How the box outside the host of [`hung_tree`] hangs from it: by its own
/// visual parent, or as a menu whose floating surface, with the box it
/// places, mounts there.
#[derive(Clone, Copy)]
enum Hung {
    Itself(VisualParent),
    ItsSurface(VisualParent),
}

/// A host (2) holding a box (3) that holds a raised one (7), beside a raised
/// sibling (5) that overlaps them, and a raised box (6) that is not under the
/// host in the tree and hangs from it as `hung` says. One more (9) hangs from
/// that box, from outside it as well. The host also holds a menu (10) whose
/// surface mounts in the nearest modal frame: the host, while it is one.
fn hung_tree(host: Host, hung: Hung) -> Vec<ExtractedNode> {
    let surface = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 60.0,
        height: 40.0,
    };
    let mut frame = boxed(2, Some(1), &[3, 10], [20.0, 30.0, 60.0, 40.0]);
    frame.widget_paint = Some(Arc::new(WidgetPaintOutput {
        modal_frame: (host == Host::ModalFrame).then_some(WidgetModalFrame {
            surface,
            body: surface,
            body_root: None,
            scrim_slot: None,
        }),
        floating_overlay: (host == Host::Menu).then_some(WidgetFloatingOverlay {
            kind: WidgetFloatingOverlayKind::TriggeredSurface,
            overlay_mount: nana_ui_core::OverlayMount::TopLayer,
            trigger_content: None,
        }),
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
    }));
    let outside = raised(
        tinted(boxed(6, Some(1), &[8], [22.0, 32.0, 30.0, 20.0]), 0.7),
        3,
    );
    let outside = match hung {
        Hung::Itself(parent) => ExtractedNode {
            visual_parent: Some(parent),
            ..outside
        },
        Hung::ItsSurface(parent) => ExtractedNode {
            overlay_visual_parent: Some(parent),
            ..menu(outside, None)
        },
    };
    vec![
        boxed(1, None, &[2, 5, 6, 9], [0.0, 0.0, 800.0, 600.0]),
        frame,
        tinted(boxed(3, Some(2), &[7], [25.0, 35.0, 30.0, 20.0]), 0.5),
        raised(
            tinted(boxed(5, Some(1), &[], [20.0, 30.0, 60.0, 40.0]), 0.1),
            1,
        ),
        outside,
        ExtractedNode {
            visual_parent: Some(VisualParent::Node(id(6))),
            ..raised(
                tinted(boxed(9, Some(1), &[], [23.0, 33.0, 10.0, 10.0]), 0.2),
                4,
            )
        },
        raised(
            tinted(boxed(7, Some(3), &[], [26.0, 36.0, 10.0, 10.0]), 0.3),
            5,
        ),
        raised(
            tinted(boxed(8, Some(6), &[], [24.0, 34.0, 10.0, 10.0]), 0.4),
            2,
        ),
        nearest_modal_menu(boxed(10, Some(2), &[], [21.0, 31.0, 10.0, 10.0])),
    ]
}

/// A box hung from a host by a visual parent of its own is keyed through the
/// host like what the host holds, without being under it in the tree: when
/// only the host is extracted again, as a modal frame or a menu or no longer
/// one, the box and what it holds are sorted where a cold scene sorts them.
#[test]
fn what_hangs_from_a_box_from_outside_it_is_sorted_again_when_the_box_is_reclassified() {
    let cases = [
        (Host::ModalFrame, Hung::Itself(VisualParent::Node(id(2)))),
        (Host::ModalFrame, Hung::Itself(VisualParent::Modal(id(2)))),
        (Host::ModalFrame, Hung::Itself(VisualParent::Node(id(3)))),
        (
            Host::ModalFrame,
            Hung::ItsSurface(VisualParent::Modal(id(2))),
        ),
        (
            Host::ModalFrame,
            Hung::Itself(VisualParent::Overlay(id(10))),
        ),
        (Host::Menu, Hung::Itself(VisualParent::Node(id(3)))),
        (Host::Menu, Hung::Itself(VisualParent::Node(id(7)))),
    ];
    for (becomes, hung) in cases {
        for (before, after) in [(Host::Plain, becomes), (becomes, Host::Plain)] {
            let mut scene = scene_of(hung_tree(before, hung));
            let host = hung_tree(after, hung).remove(1);
            scene.apply_delta([host], []);
            assert_draws_like_cold(&scene, hung_tree(after, hung));
            assert_culls_like_cold(&scene, hung_tree(after, hung));
        }
    }
}
