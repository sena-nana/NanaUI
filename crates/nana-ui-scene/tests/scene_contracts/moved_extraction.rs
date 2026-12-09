//! A node layout only moved reuses the record the scene holds for it
//! (`UiWorld::extract_nodes_reusing`). Whatever else changed in the same
//! frame -- its colour, its text, the theme -- must still reach the scene:
//! after every frame, each record the scene holds is what a cold
//! extraction gives.

use std::sync::Arc;

use nana_ui_core::{FlexDirection, LayoutStyle, LengthSpec, SemanticColorRole, ThemeAppearance};
use nana_ui_runtime::{
    DocumentId, LayoutViewport, MeasureTextShaper, MutationQueue, NodeKind, NodeStyle,
    StableNodeId, TextContent,
};
use nana_ui_scene::{AffineTransform, RuntimeDocument, SceneRect, UiScene};

const ROWS: usize = 8;
const ROOT: u64 = 1;
const COLUMN: u64 = 2;

fn id(raw: u64) -> StableNodeId {
    StableNodeId::new(raw).unwrap()
}

fn row_id(row: usize) -> StableNodeId {
    id(10 + row as u64 * 3)
}

fn label_id(row: usize) -> StableNodeId {
    id(11 + row as u64 * 3)
}

fn chip_id(row: usize) -> StableNodeId {
    id(12 + row as u64 * 3)
}

fn column_style(padding: f32) -> NodeStyle {
    NodeStyle {
        layout: Arc::new(LayoutStyle {
            width: Some(LengthSpec::Px(300.0)),
            height: Some(LengthSpec::Fill),
            direction: Some(FlexDirection::Column),
            padding_top: Some(LengthSpec::Px(padding)),
            ..LayoutStyle::default()
        }),
        ..NodeStyle::default()
    }
}

fn row_style() -> Arc<LayoutStyle> {
    Arc::new(LayoutStyle {
        width: Some(LengthSpec::Px(300.0)),
        height: Some(LengthSpec::Px(20.0)),
        direction: Some(FlexDirection::Row),
        ..LayoutStyle::default()
    })
}

fn label_style(foreground: SemanticColorRole) -> NodeStyle {
    NodeStyle {
        foreground: Some(foreground),
        ..NodeStyle::default()
    }
}

fn chip_style(background: SemanticColorRole) -> NodeStyle {
    NodeStyle {
        layout: Arc::new(LayoutStyle {
            width: Some(LengthSpec::Px(12.0)),
            height: Some(LengthSpec::Px(12.0)),
            ..LayoutStyle::default()
        }),
        background: Some(background),
        ..NodeStyle::default()
    }
}

/// Root → column → rows × (row → label, chip). Moving the column's
/// padding moves every row, and every label and chip with its row.
fn document() -> RuntimeDocument {
    let document = DocumentId::new(1).unwrap();
    let mut runtime = RuntimeDocument::new(document);
    let mut queue = MutationQueue::new();
    queue.create(id(ROOT), document, NodeKind::Document);
    queue.create(
        id(COLUMN),
        document,
        NodeKind::Element { tag: "div".into() },
    );
    queue.insert(id(ROOT), id(COLUMN), None);
    queue.set_style(id(COLUMN), column_style(0.0));
    for row in 0..ROWS {
        queue.create(
            row_id(row),
            document,
            NodeKind::Element { tag: "div".into() },
        );
        queue.create(label_id(row), document, NodeKind::Text);
        queue.create(
            chip_id(row),
            document,
            NodeKind::Element { tag: "div".into() },
        );
        queue.insert(id(COLUMN), row_id(row), None);
        queue.insert(row_id(row), label_id(row), None);
        queue.insert(row_id(row), chip_id(row), None);
        queue.set_text(
            label_id(row),
            TextContent {
                value: format!("row {row}").into(),
            },
        );
        queue.set_style(
            row_id(row),
            NodeStyle {
                layout: row_style(),
                ..NodeStyle::default()
            },
        );
        queue.set_style(label_id(row), label_style(SemanticColorRole::Text));
        queue.set_style(chip_id(row), chip_style(SemanticColorRole::Accent));
    }
    runtime.context_mut().commit_mutations(queue).unwrap();
    runtime
}

fn flush(runtime: &mut RuntimeDocument) {
    runtime
        .flush(LayoutViewport::new(300.0, 800.0), &mut MeasureTextShaper)
        .unwrap();
}

/// `rect` through `transform`, as its bounding box.
fn drawn(rect: SceneRect, transform: AffineTransform) -> [f32; 4] {
    let [a, b, c, d, e, f] = transform.0;
    let corners = [
        (rect.x, rect.y),
        (rect.x + rect.width, rect.y),
        (rect.x, rect.y + rect.height),
        (rect.x + rect.width, rect.y + rect.height),
    ]
    .map(|(x, y)| (a * x + c * y + e, b * x + d * y + f));
    let left = corners.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let top = corners.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let right = corners
        .iter()
        .map(|p| p.0)
        .fold(f32::NEG_INFINITY, f32::max);
    let bottom = corners
        .iter()
        .map(|p| p.1)
        .fold(f32::NEG_INFINITY, f32::max);
    [left, top, right, bottom]
}

fn near(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1e-3)
}

/// Every record the scene holds is a cold extraction of its node, and it
/// paints what a scene built from a cold extraction paints, to the bit.
///
/// A record a layout move kept -- the root of the moved subtree and every
/// record under it -- is in its node's own coordinates, as a cold one is, and
/// is drawn at its node's origin, summed down its frames. So every primitive
/// is the cold one, put at the cold origin, through the cold transform, cut
/// by the cold clips: a painter that snaps the transform's translation and
/// takes text phase from where the geometry lands draws the cold pixels.
///
/// The culling half holds with a popover open too: its trigger is outside
/// the fade its hanging surface opens with, so the retained index bounds the
/// trigger as a cold one does.
fn assert_scene_is_cold(runtime: &RuntimeDocument, frame: &str) {
    let world = runtime.context().world();
    let document = DocumentId::new(1).unwrap();
    let scene = runtime.scene();
    let mut cold = UiScene::new();
    cold.apply_delta(world.extract_document(document), []);
    let ids: Vec<_> = scene.primitives().map(|primitive| primitive.id).collect();
    let cold_ids: Vec<_> = cold.primitives().map(|primitive| primitive.id).collect();
    assert_eq!(
        ids, cold_ids,
        "{frame}: the scene paints other primitives than a cold one"
    );
    let rect_bits = |rect: SceneRect| [rect.x, rect.y, rect.width, rect.height].map(f32::to_bits);
    let transform_bits =
        |transform: AffineTransform| (transform.0.map(f32::to_bits), transform.1.map(f32::to_bits));
    for (held, fresh) in scene.primitives().zip(cold.primitives()) {
        let (draw, cold_draw) = (
            scene.draw_primitive(held.id).unwrap(),
            cold.draw_primitive(fresh.id).unwrap(),
        );
        assert!(
            near(
                drawn(draw.placed_bounds(), draw.transform),
                drawn(cold_draw.placed_bounds(), cold_draw.transform)
            ),
            "{frame}: {:?} draws at {:?}, a cold scene at {:?}",
            held.id,
            drawn(draw.placed_bounds(), draw.transform),
            drawn(cold_draw.placed_bounds(), cold_draw.transform),
        );
        assert_eq!(
            draw.origin.map(f32::to_bits),
            cold_draw.origin.map(f32::to_bits),
            "{frame}: {:?} is put at {:?}, a cold one at {:?}",
            held.id,
            draw.origin,
            cold_draw.origin
        );
        // Forward projection composes the exact same transform as a cold scene,
        // bit for bit.
        assert_eq!(
            transform_bits(draw.transform),
            transform_bits(cold_draw.transform),
            "{frame}: {:?} is drawn through {:?}, a cold one through {:?}",
            held.id,
            draw.transform,
            cold_draw.transform
        );
        assert_eq!(
            draw.clips.len(),
            cold_draw.clips.len(),
            "{frame}: {:?} clips",
            held.id
        );
        for (clip, cold_clip) in draw.clips.iter().zip(cold_draw.clips.iter()) {
            assert_eq!(
                rect_bits(clip.bounds),
                rect_bits(cold_clip.bounds),
                "{frame}: {:?} is cut by {clip:?}, a cold one by {cold_clip:?}",
                held.id
            );
            assert_eq!(
                transform_bits(clip.transform),
                transform_bits(cold_clip.transform),
                "{frame}: {:?} clip transform {clip:?} vs {cold_clip:?}",
                held.id
            );
        }
        // Where it draws and what cuts it are checked above: a move or a
        // scroll composes forward without rebuilding the primitive.
        let mut held = held.clone();
        held.clips = fresh.clips.clone();
        assert_eq!(
            &held, fresh,
            "{frame}: {:?} is not a cold primitive",
            held.id
        );
    }
    // What a painter culls to: a scene that keeps its culling bounds through
    // moves (it built them on the first frame, below) answers what a fresh
    // one does, at the viewport edges included.
    for viewport in [
        SceneRect {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 800.0,
        },
        SceneRect {
            x: 0.0,
            y: 60.0,
            width: 300.0,
            height: 40.0,
        },
        SceneRect {
            x: 40.0,
            y: 133.0,
            width: 20.0,
            height: 7.0,
        },
    ] {
        assert_eq!(
            scene.visible_operations(viewport).unwrap(),
            cold.visible_operations(viewport).unwrap(),
            "{frame}: a painter culling to {viewport:?} draws other primitives than in a cold scene"
        );
    }
    for node in world.document_order(document) {
        let cold = world.extract_nodes(&[node]);
        let (Some(held), Some(cold)) = (scene.extracted_node(node), cold.first()) else {
            assert_eq!(
                scene.extracted_node(node).is_some(),
                !cold.is_empty(),
                "{frame}: {node:?} is extracted in one scene only"
            );
            continue;
        };
        let placed = scene.node_layout_bounds(node).unwrap();
        assert_eq!(
            [placed.x, placed.y, placed.width, placed.height].map(f32::to_bits),
            [
                cold.layout.x,
                cold.layout.y,
                cold.layout.width,
                cold.layout.height
            ]
            .map(f32::to_bits),
            "{frame}: {node:?} stands other than where a cold extraction does"
        );
        let mut held = held.clone();
        held.layout = cold.layout;
        held.source_style.layout =
            with_what_a_scene_reads(&cold.source_style.layout, &held.source_style.layout);
        assert_eq!(
            &held, cold,
            "{frame}: the scene's record for {node:?} is not a cold extraction"
        );
    }
}

/// `cold` with the layout fields a scene reads off a kept record taken from
/// `held`: the position, the overflow, whether the display is inline, the
/// physical padding, and of a sticky box its insets, margins and logical
/// edges. A kept record holds those as a cold extraction does; every other
/// field only layout resolves it may hold as it was before the last write
/// (`ExtractedNode::source_style`), so comparing the result with the cold
/// record compares exactly the fields that have to agree.
fn with_what_a_scene_reads(cold: &Arc<LayoutStyle>, held: &Arc<LayoutStyle>) -> Arc<LayoutStyle> {
    use nana_ui_core::{DisplaySpec, PositionSpec};
    let inline = |layout: &LayoutStyle| layout.display == Some(DisplaySpec::Inline);
    let mut read = LayoutStyle::clone(cold);
    read.position = held.position;
    read.overflow_x = held.overflow_x;
    read.overflow_y = held.overflow_y;
    if inline(held) != inline(cold) {
        read.display = held.display;
    }
    read.padding = held.padding;
    read.padding_top = held.padding_top;
    read.padding_right = held.padding_right;
    read.padding_bottom = held.padding_bottom;
    read.padding_left = held.padding_left;
    if held.position == PositionSpec::Sticky || cold.position == PositionSpec::Sticky {
        read.offset_top = held.offset_top;
        read.offset_right = held.offset_right;
        read.offset_bottom = held.offset_bottom;
        read.offset_left = held.offset_left;
        read.margin = held.margin;
        read.margin_top = held.margin_top;
        read.margin_right = held.margin_right;
        read.margin_bottom = held.margin_bottom;
        read.margin_left = held.margin_left;
        read.logical_edges = held.logical_edges.clone();
    }
    Arc::new(read)
}

#[test]
fn a_moved_node_changed_in_the_same_frame_reaches_the_scene() {
    type Edit = (&'static str, fn(&mut MutationQueue, bool));
    let edits: [Edit; 5] = [
        ("move only", |_, _| {}),
        ("label colour", |queue, on| {
            let role = if on {
                SemanticColorRole::Accent
            } else {
                SemanticColorRole::Text
            };
            queue.set_style(label_id(2), label_style(role));
        }),
        ("chip fill", |queue, on| {
            let role = if on {
                SemanticColorRole::Danger
            } else {
                SemanticColorRole::Accent
            };
            queue.set_style(chip_id(5), chip_style(role));
        }),
        ("same-length text", |queue, on| {
            let value = if on { "wor 3" } else { "row 3" };
            queue.set_text(
                label_id(3),
                TextContent {
                    value: value.into(),
                },
            );
        }),
        ("theme", |queue, on| {
            queue.set_preset_theme(if on {
                ThemeAppearance::Dark
            } else {
                ThemeAppearance::Light
            });
        }),
    ];
    let mut runtime = document();
    flush(&mut runtime);
    assert_scene_is_cold(&runtime, "first frame");
    let mut padding = 0.0;
    for (name, edit) in edits {
        for on in [true, false] {
            padding += 3.0;
            let mut queue = MutationQueue::new();
            queue.set_style(id(COLUMN), column_style(padding));
            edit(&mut queue, on);
            runtime.context_mut().commit_mutations(queue).unwrap();
            flush(&mut runtime);
            assert_scene_is_cold(&runtime, name);
        }
    }
}

/// A button below a list moves when a row is inserted above it: its label
/// must move with its plate.
#[test]
fn a_button_moved_by_an_inserted_row_paints_like_a_cold_scene() {
    use nana_ui_runtime::Button;
    let document = DocumentId::new(1).unwrap();
    let mut runtime = self::document();
    let button = runtime
        .context_mut()
        .create_detached_component(document, Button::new("选择范围"))
        .unwrap()
        .stable_id();
    // `actions_side_by_side`: a wrapping row of filling width, inside another.
    let wrap_row = || NodeStyle {
        layout: Arc::new(LayoutStyle {
            width: Some(LengthSpec::Fill),
            direction: Some(FlexDirection::Row),
            flex_wrap: nana_ui_core::FlexWrap::Wrap,
            align_items: nana_ui_core::AlignSpec::Center,
            ..LayoutStyle::default()
        }),
        ..NodeStyle::default()
    };
    let mut queue = MutationQueue::new();
    for (bar, parent) in [(id(800), id(COLUMN)), (id(801), id(800))] {
        queue.create(bar, document, NodeKind::Element { tag: "div".into() });
        queue.insert(parent, bar, None);
        queue.set_style(bar, wrap_row());
    }
    queue.insert(id(801), button, None);
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);
    assert_scene_is_cold(&runtime, "first frame");
    for extra in 0..3u64 {
        let row = id(900 + extra);
        let mut queue = MutationQueue::new();
        queue.create(row, document, NodeKind::Element { tag: "div".into() });
        queue.insert(id(COLUMN), row, Some(row_id(0)));
        queue.set_style(
            row,
            NodeStyle {
                layout: Arc::new(LayoutStyle {
                    width: Some(LengthSpec::Px(300.0)),
                    height: Some(LengthSpec::Px(20.0)),
                    ..LayoutStyle::default()
                }),
                background: Some(SemanticColorRole::Accent),
                ..NodeStyle::default()
            },
        );
        runtime.context_mut().commit_mutations(queue).unwrap();
        flush(&mut runtime);
        assert_scene_is_cold(&runtime, "row inserted");
    }
}

fn boxed(layout: LayoutStyle, background: Option<SemanticColorRole>) -> NodeStyle {
    NodeStyle {
        layout: Arc::new(layout),
        background,
        ..NodeStyle::default()
    }
}

fn px(value: f32) -> Option<LengthSpec> {
    Some(LengthSpec::Px(value))
}

/// The rows below the column's padding move under a transformed column, and
/// what they hold reads more than its own offset: a `fixed` box and an
/// absolute one whose containing block is the page stay where they are, an
/// absolute one measured from its row's grandparent frame moves with it, a
/// scrolled container and the sticky box in it move with their row, and so
/// do a text field and a button. After every frame the scene paints what a
/// cold one does.
#[test]
fn a_moved_subtree_that_reads_the_page_paints_like_a_cold_scene() {
    use nana_ui_core::{OverflowSpec, PaintTransform, PositionSpec};
    use nana_ui_runtime::{Button, ScrollOffset, TextInput};
    let document_id = DocumentId::new(1).unwrap();
    let mut runtime = document();
    let mut queue = MutationQueue::new();
    let element = |queue: &mut MutationQueue, node: u64, parent: StableNodeId, style| {
        queue.create(
            id(node),
            document_id,
            NodeKind::Element { tag: "div".into() },
        );
        queue.insert(parent, id(node), None);
        queue.set_style(id(node), style);
    };
    let column_style = |padding: f32| {
        let mut style = self::column_style(padding);
        let layout = Arc::make_mut(&mut style.layout);
        layout.transforms.transform = Some(PaintTransform {
            a: 0.9,
            b: 0.1,
            c: -0.1,
            d: 0.9,
            e: 4.0,
            f: 2.0,
        });
        style
    };
    queue.set_style(id(COLUMN), column_style(0.0));
    element(
        &mut queue,
        700,
        row_id(4),
        boxed(
            LayoutStyle {
                position: PositionSpec::Fixed,
                offset_top: px(5.0),
                offset_left: px(200.0),
                width: px(10.0),
                height: px(10.0),
                ..LayoutStyle::default()
            },
            Some(SemanticColorRole::Danger),
        ),
    );
    element(
        &mut queue,
        701,
        row_id(4),
        boxed(
            LayoutStyle {
                position: PositionSpec::Absolute,
                offset_top: px(300.0),
                offset_left: px(220.0),
                width: px(10.0),
                height: px(10.0),
                ..LayoutStyle::default()
            },
            Some(SemanticColorRole::Accent),
        ),
    );
    // Row 5 is the containing block of a box inside a static wrapper.
    let mut relative = (*row_style()).clone();
    relative.position = PositionSpec::Relative;
    queue.set_style(row_id(5), boxed(relative, None));
    element(
        &mut queue,
        702,
        row_id(5),
        boxed(
            LayoutStyle {
                width: px(30.0),
                height: px(10.0),
                ..LayoutStyle::default()
            },
            None,
        ),
    );
    element(
        &mut queue,
        703,
        id(702),
        boxed(
            LayoutStyle {
                position: PositionSpec::Absolute,
                offset_top: px(2.0),
                offset_left: px(150.0),
                width: px(8.0),
                height: px(8.0),
                ..LayoutStyle::default()
            },
            Some(SemanticColorRole::Accent),
        ),
    );
    // A scrolled container in row 6, with a sticky box in it.
    element(
        &mut queue,
        704,
        row_id(6),
        boxed(
            LayoutStyle {
                width: px(60.0),
                height: px(16.0),
                direction: Some(FlexDirection::Column),
                overflow_y: OverflowSpec::Auto,
                ..LayoutStyle::default()
            },
            Some(SemanticColorRole::Text),
        ),
    );
    element(
        &mut queue,
        705,
        id(704),
        boxed(
            LayoutStyle {
                position: PositionSpec::Sticky,
                offset_top: px(0.0),
                width: px(40.0),
                height: px(4.0),
                ..LayoutStyle::default()
            },
            Some(SemanticColorRole::Danger),
        ),
    );
    element(
        &mut queue,
        706,
        id(704),
        boxed(
            LayoutStyle {
                width: px(50.0),
                height: px(60.0),
                ..LayoutStyle::default()
            },
            Some(SemanticColorRole::Accent),
        ),
    );
    runtime.context_mut().commit_mutations(queue).unwrap();
    let field = runtime
        .context_mut()
        .create_detached_component(document_id, TextInput::new("moved text"))
        .unwrap()
        .stable_id();
    let button = runtime
        .context_mut()
        .create_detached_component(document_id, Button::new("Go"))
        .unwrap()
        .stable_id();
    let mut queue = MutationQueue::new();
    queue.insert(row_id(7), field, None);
    queue.insert(row_id(7), button, None);
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);
    let mut queue = MutationQueue::new();
    queue.set_scroll_offset(id(704), ScrollOffset { x: 0.0, y: 7.0 });
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);
    assert_scene_is_cold(&runtime, "first frame");
    for (frame, padding, scroll) in [
        ("moved", 3.0, None),
        ("moved again", 7.5, None),
        ("moved and scrolled", 2.25, Some(12.0)),
        ("back", 0.0, Some(0.0)),
    ] {
        let mut queue = MutationQueue::new();
        queue.set_style(id(COLUMN), column_style(padding));
        if let Some(y) = scroll {
            queue.set_scroll_offset(id(704), ScrollOffset { x: 0.0, y });
        }
        runtime.context_mut().commit_mutations(queue).unwrap();
        flush(&mut runtime);
        assert_scene_is_cold(&runtime, frame);
    }
}

/// What a painter culls to, strip by strip across the viewport: thin strips
/// are the point, since a viewport covering everything returns every
/// operation whatever the retained bounds say.
fn assert_scene_culls_like_cold(runtime: &RuntimeDocument, frame: &str) {
    let mut cold = UiScene::new();
    cold.apply_delta(
        runtime
            .context()
            .world()
            .extract_document(DocumentId::new(1).unwrap()),
        [],
    );
    let scene = runtime.scene();
    let strips = (0..80)
        .map(|row| SceneRect {
            x: 0.0,
            y: row as f32 * 10.0,
            width: 300.0,
            height: 10.0,
        })
        .chain((0..30).map(|column| SceneRect {
            x: column as f32 * 10.0,
            y: 0.0,
            width: 10.0,
            height: 800.0,
        }));
    for strip in strips {
        assert_eq!(
            scene.visible_operations(strip).unwrap(),
            cold.visible_operations(strip).unwrap(),
            "{frame}: a painter culling to {strip:?} draws other primitives than in a cold scene"
        );
    }
}

/// A `fixed` box under a scaled column whose rows move. The box holds a
/// block and a chip in it, none of them extracted again by a move. The box
/// stays put while the rows move; it moves on its own while they move too,
/// by another distance; the block in it moves while the box does not; and
/// the box scrolls the block. Each time the culling bounds of what the box
/// holds move by the box's own distance on the page: not by the rows', and
/// not through the column's scale.
#[test]
fn what_a_fixed_box_holds_is_culled_where_a_cold_scene_culls_it_through_moves() {
    use nana_ui_core::{OverflowSpec, PaintTransform, PositionSpec};
    use nana_ui_runtime::ScrollOffset;
    let document_id = DocumentId::new(1).unwrap();
    let mut runtime = document();
    let column_style = |padding: f32| {
        let mut style = self::column_style(padding);
        Arc::make_mut(&mut style.layout).transforms.transform = Some(PaintTransform {
            a: 1.5,
            d: 1.5,
            ..PaintTransform::default()
        });
        style
    };
    // The box is painted another colour whenever it moves, so that it is
    // extracted again: only a full record carries its new offsets.
    let fixed_style = |top: f32, padding: f32| {
        let background = if (top + padding) % 20.0 == 0.0 {
            SemanticColorRole::Danger
        } else {
            SemanticColorRole::Accent
        };
        boxed(
            LayoutStyle {
                position: PositionSpec::Fixed,
                offset_top: px(top),
                offset_left: px(40.0),
                width: px(120.0),
                height: px(100.0),
                direction: Some(FlexDirection::Column),
                overflow_y: OverflowSpec::Scroll,
                padding_top: px(padding),
                ..LayoutStyle::default()
            },
            Some(background),
        )
    };
    let mut queue = MutationQueue::new();
    queue.set_style(id(COLUMN), column_style(0.0));
    for (node, parent, style) in [
        (700, row_id(2), fixed_style(200.0, 0.0)),
        (
            701,
            id(700),
            boxed(
                LayoutStyle {
                    width: px(60.0),
                    height: px(300.0),
                    ..LayoutStyle::default()
                },
                Some(SemanticColorRole::Accent),
            ),
        ),
        (702, id(701), chip_style(SemanticColorRole::Danger)),
    ] {
        queue.create(
            id(node),
            document_id,
            NodeKind::Element { tag: "div".into() },
        );
        queue.insert(parent, id(node), None);
        queue.set_style(id(node), style);
    }
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);
    assert_scene_is_cold(&runtime, "first frame");
    assert_scene_culls_like_cold(&runtime, "first frame");
    for (frame, padding, top, inner, scroll) in [
        ("the rows moved", 30.0, 200.0, 0.0, 0.0),
        ("the rows and the box moved", 50.0, 250.0, 0.0, 0.0),
        ("the box scrolled", 50.0, 250.0, 0.0, 40.0),
        (
            "the rows and the block in the box moved",
            70.0,
            250.0,
            20.0,
            40.0,
        ),
        ("the box moved and scrolled", 70.0, 300.0, 20.0, 90.0),
        ("the block in the box moved", 70.0, 300.0, 50.0, 90.0),
        ("back", 0.0, 200.0, 0.0, 0.0),
    ] {
        let mut queue = MutationQueue::new();
        queue.set_style(id(COLUMN), column_style(padding));
        queue.set_style(id(700), fixed_style(top, inner));
        queue.set_scroll_offset(id(700), ScrollOffset { x: 0.0, y: scroll });
        runtime.context_mut().commit_mutations(queue).unwrap();
        flush(&mut runtime);
        assert_scene_is_cold(&runtime, frame);
        assert_scene_culls_like_cold(&runtime, frame);
    }
}

/// Controls whose geometry reads little of the page move with their rows and
/// keep everything: a closed select (its menu, fitted to the viewport, is
/// the part that reads the page), a closed popover (its items are placed on
/// the page), an icon centred on its parent's text (it reads its offset in
/// its parent's coordinates) and, with rich text, a Markdown document with
/// a diagram. A pure move rebuilds no primitive, and after every frame the
/// scene paints what a cold one does -- the select and the popover opened,
/// their records on the page and extracted again under every move, too.
#[test]
fn moved_controls_that_read_little_of_the_page_keep_what_they_built() {
    use nana_ui_core::Icon;
    use nana_ui_runtime::{Popover, Select, SelectOption};
    let document_id = DocumentId::new(1).unwrap();
    let mut runtime = document();
    let mut select = Select::new(Some("a"));
    select.options = vec![
        SelectOption::new("a", "Alpha"),
        SelectOption::new("b", "Beta"),
    ];
    let select = runtime
        .context_mut()
        .create_detached_component(document_id, select)
        .unwrap();
    let popover = runtime
        .context_mut()
        .create_detached_component(document_id, Popover::new().trigger("More"))
        .unwrap();
    let mut queue = MutationQueue::new();
    queue.insert(row_id(1), select.stable_id(), None);
    queue.insert(row_id(2), popover.stable_id(), None);
    // A row of text with a leading icon its own size, centred on that text.
    let (host, icon) = (id(710), id(711));
    for node in [host, icon] {
        queue.create(node, document_id, NodeKind::Element { tag: "div".into() });
    }
    queue.insert(row_id(3), host, None);
    queue.insert(host, icon, None);
    queue.set_text(host, TextContent { value: "Ab".into() });
    let host_style = |padding: f32| {
        boxed(
            LayoutStyle {
                width: px(120.0),
                height: px(18.0),
                padding_left: px(3.25),
                padding_top: px(padding),
                ..LayoutStyle::default()
            },
            None,
        )
    };
    queue.set_style(host, host_style(2.5));
    queue.set_style(
        icon,
        boxed(
            LayoutStyle {
                width: px(12.0),
                height: px(12.0),
                ..LayoutStyle::default()
            },
            None,
        ),
    );
    queue.set_widget_visual(
        icon,
        Some(nana_ui_runtime::IconVisual {
            icon: Icon::Add,
            size: 12.0,
            tooltip: None,
        }),
    );
    runtime.context_mut().commit_mutations(queue).unwrap();
    #[cfg(feature = "rich-text")]
    {
        let markdown = runtime
            .context_mut()
            .create_detached_component(
                document_id,
                nana_ui_runtime::NativeMarkdown::from_source(
                    "# Title\n\nSome *body* text.\n\n```mermaid\ngraph LR\n  A --> B\n```\n",
                ),
            )
            .unwrap();
        let mut queue = MutationQueue::new();
        queue.insert(row_id(6), markdown.stable_id(), None);
        runtime.context_mut().commit_mutations(queue).unwrap();
    }
    flush(&mut runtime);
    assert_scene_is_cold(&runtime, "first frame");
    let mut padding = 0.0;
    let mut step = |runtime: &mut RuntimeDocument, frame: &str| {
        padding += 1.37;
        let mut queue = MutationQueue::new();
        queue.set_style(id(COLUMN), column_style(padding));
        runtime.context_mut().commit_mutations(queue).unwrap();
        let update = runtime
            .flush(LayoutViewport::new(300.0, 800.0), &mut MeasureTextShaper)
            .unwrap();
        assert_scene_is_cold(runtime, frame);
        update.scene.stats
    };
    for frame in ["moved", "moved again", "moved a third time"] {
        let stats = step(&mut runtime, frame);
        assert_eq!(
            stats.rebuilt_primitives, 0,
            "{frame}: a pure move rebuilt primitives ({stats:?})"
        );
    }
    // The icon itself moves, inside its row: it is built again, where it
    // now stands from its parent's text.
    let mut queue = MutationQueue::new();
    queue.set_style(host, host_style(1.75));
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);
    assert_scene_is_cold(&runtime, "icon moved in its row");
    runtime.context_mut().toggle_select(select).unwrap();
    runtime
        .context_mut()
        .update_component(popover, |popover, _| popover.open = true)
        .unwrap();
    flush(&mut runtime);
    assert_scene_is_cold(&runtime, "opened");
    for frame in ["opened and moved", "opened and moved again"] {
        step(&mut runtime, frame);
    }
}

/// The rows stand in a scroller scrolled by an uneven amount, and the first
/// row grows by an uneven step again and again: the rows below move inside
/// the scroll, between scrolls of their own and with one in the same
/// frame. A move rebuilds no primitive, and after every frame the scene
/// paints, and culls, what a cold one does.
#[test]
fn rows_moved_in_a_scrolled_column_paint_like_a_cold_scene() {
    use nana_ui_core::OverflowSpec;
    use nana_ui_runtime::ScrollOffset;
    let scroller = |padding: f32| {
        let mut style = column_style(padding);
        let layout = Arc::make_mut(&mut style.layout);
        layout.height = Some(LengthSpec::Px(90.0));
        layout.overflow_y = OverflowSpec::Auto;
        style
    };
    let mut runtime = document();
    let mut queue = MutationQueue::new();
    queue.set_style(id(COLUMN), scroller(0.0));
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);
    assert_scene_is_cold(&runtime, "first frame");
    let mut scroll = 30.37;
    let commit = |runtime: &mut RuntimeDocument, queue: MutationQueue| {
        runtime.context_mut().commit_mutations(queue).unwrap();
        runtime
            .flush(LayoutViewport::new(300.0, 800.0), &mut MeasureTextShaper)
            .unwrap()
            .scene
            .stats
    };
    let mut queue = MutationQueue::new();
    queue.set_scroll_offset(id(COLUMN), ScrollOffset { x: 0.0, y: scroll });
    commit(&mut runtime, queue);
    assert_scene_is_cold(&runtime, "scrolled");
    let mut height = 20.0;
    let grow = |queue: &mut MutationQueue, height: f32| {
        let mut layout = (*row_style()).clone();
        layout.height = Some(LengthSpec::Px(height));
        queue.set_style(
            row_id(0),
            NodeStyle {
                layout: Arc::new(layout),
                ..NodeStyle::default()
            },
        );
    };
    for round in 0..2 {
        for step in 0..4 {
            height += 1.37;
            let frame = format!("round {round}, step {step}");
            let mut queue = MutationQueue::new();
            grow(&mut queue, height);
            let stats = commit(&mut runtime, queue);
            assert_eq!(
                stats.rebuilt_primitives, 0,
                "{frame}: a pure move rebuilt primitives ({stats:?})"
            );
            assert_scene_is_cold(&runtime, &frame);
        }
        scroll += 11.13;
        let mut queue = MutationQueue::new();
        queue.set_scroll_offset(id(COLUMN), ScrollOffset { x: 0.0, y: scroll });
        commit(&mut runtime, queue);
        assert_scene_is_cold(&runtime, &format!("round {round}: scrolled"));
        scroll -= 5.29;
        height += 1.37;
        let mut queue = MutationQueue::new();
        queue.set_scroll_offset(id(COLUMN), ScrollOffset { x: 0.0, y: scroll });
        grow(&mut queue, height);
        commit(&mut runtime, queue);
        assert_scene_is_cold(&runtime, &format!("round {round}: scrolled and moved"));
    }
}

/// The same rows move inside the scroll while an opacity animation keeps the
/// compositor presenting. The rows were built before the scroll, so they are
/// drawn rebased onto the scrolled projection, and every primitive draws
/// where a cold scene puts it: through the scroll once, not twice.
#[test]
fn rows_moved_in_a_scrolled_column_while_presenting_paint_like_a_cold_scene() {
    use std::time::Duration;

    use nana_ui_core::OverflowSpec;
    use nana_ui_runtime::{
        AnimatableProperty, AnimationId, AnimationSpec, Easing, MotionTo, MotionValue, ScrollOffset,
    };
    let mut runtime = document();
    let mut queue = MutationQueue::new();
    let mut scroller = column_style(0.0);
    let layout = Arc::make_mut(&mut scroller.layout);
    layout.height = Some(LengthSpec::Px(90.0));
    layout.overflow_y = OverflowSpec::Auto;
    queue.set_style(id(COLUMN), scroller);
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);
    let mut queue = MutationQueue::new();
    queue.set_scroll_offset(id(COLUMN), ScrollOffset { x: 0.0, y: 30.37 });
    queue.start_animation(
        AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            chip_id(0),
            Duration::ZERO,
            Duration::from_secs(10),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_range(
            MotionValue::Scalar(1.0),
            MotionTo::Value(MotionValue::Scalar(0.0)),
        ),
    );
    runtime.context_mut().commit_mutations(queue).unwrap();
    runtime.context_mut().advance_animations(Duration::ZERO);
    flush(&mut runtime);
    let mut height = 20.0;
    for step in 0..4 {
        height += 1.37;
        let mut layout = (*row_style()).clone();
        layout.height = Some(LengthSpec::Px(height));
        let mut queue = MutationQueue::new();
        queue.set_style(
            row_id(0),
            NodeStyle {
                layout: Arc::new(layout),
                ..NodeStyle::default()
            },
        );
        runtime.context_mut().commit_mutations(queue).unwrap();
        runtime
            .context_mut()
            .advance_animations(Duration::from_millis(16 * (step + 1)));
        flush(&mut runtime);
        let world = runtime.context().world();
        let scene = runtime.scene();
        let mut cold = UiScene::new();
        cold.apply_delta(world.extract_document(DocumentId::new(1).unwrap()), []);
        let ids: Vec<_> = scene.primitives().map(|primitive| primitive.id).collect();
        let cold_ids: Vec<_> = cold.primitives().map(|primitive| primitive.id).collect();
        assert_eq!(
            ids, cold_ids,
            "step {step}: other primitives than a cold scene"
        );
        for id in ids {
            let (draw, cold_draw) = (
                scene.draw_primitive(id).unwrap(),
                cold.draw_primitive(id).unwrap(),
            );
            assert!(
                near(
                    drawn(draw.placed_bounds(), draw.transform),
                    drawn(cold_draw.placed_bounds(), cold_draw.transform)
                ),
                "step {step}: {id:?} draws at {:?}, a cold scene at {:?}",
                drawn(draw.placed_bounds(), draw.transform),
                drawn(cold_draw.placed_bounds(), cold_draw.transform),
            );
        }
    }
}

/// An open select below a row that grows by an uneven step, again and again,
/// in a scroller that cuts the room its menu opens into. While its menu opens
/// the same way, uncapped, its record is kept: the menu stands where it stood
/// in the field's own coordinates. The field moves down until the menu no
/// longer fits below and flips above, and back up until it flips down again;
/// between the moves the scroller scrolls and the field's row is resized.
/// After every frame the scene paints what a cold one does. The field is
/// itself a moved box (a child of the column), and then a box under one (in
/// a wrapper the column moves).
#[test]
fn an_open_select_moved_keeps_its_menu_until_it_flips() {
    open_select_moved(false);
    open_select_moved(true);
}

fn open_select_moved(wrapped: bool) {
    use nana_ui_core::OverflowSpec;
    use nana_ui_runtime::{ScrollOffset, Select, SelectOption};
    let document_id = DocumentId::new(1).unwrap();
    let scroller = |height: f32| {
        let mut style = column_style(0.0);
        let layout = Arc::make_mut(&mut style.layout);
        layout.height = Some(LengthSpec::Px(height));
        layout.overflow_y = OverflowSpec::Auto;
        style
    };
    let mut runtime = document();
    let mut select = Select::new(Some("a"));
    select.options = ["Alpha", "Beta", "Gamma"]
        .iter()
        .map(|label| SelectOption::new(label.to_lowercase(), *label))
        .collect();
    let select = runtime
        .context_mut()
        .create_detached_component(document_id, select)
        .unwrap();
    let mut queue = MutationQueue::new();
    if wrapped {
        let wrapper = id(720);
        queue.create(
            wrapper,
            document_id,
            NodeKind::Element { tag: "div".into() },
        );
        queue.set_style(
            wrapper,
            boxed(
                LayoutStyle {
                    width: px(300.0),
                    padding_top: px(0.5),
                    direction: Some(FlexDirection::Column),
                    ..LayoutStyle::default()
                },
                None,
            ),
        );
        queue.insert(id(COLUMN), wrapper, Some(row_id(6)));
        queue.insert(wrapper, select.stable_id(), None);
    } else {
        queue.insert(id(COLUMN), select.stable_id(), Some(row_id(6)));
    }
    queue.set_style(id(COLUMN), scroller(400.0));
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);
    runtime.context_mut().toggle_select(select).unwrap();
    flush(&mut runtime);
    // The field's box and its menu's surface on the page.
    let menu = |runtime: &RuntimeDocument| {
        let world = runtime.context().world();
        let field = world.layout_box(select.stable_id()).unwrap();
        match world.select_geometry(select.stable_id()) {
            Some(nana_ui_runtime::SelectGeometry {
                menu: Some(menu), ..
            }) => (field, menu.surface),
            other => panic!("expected an open menu, got {other:?}"),
        }
    };
    let (field, surface) = menu(&runtime);
    assert!(surface.y > field.y, "the menu opens down first");
    let natural = surface.height;
    // A scroller that ends 6 px below the menu: four more steps and it
    // no longer fits below; above, the rows leave it room.
    let bottom = surface.y + surface.height + 6.0;
    let mut queue = MutationQueue::new();
    queue.set_style(id(COLUMN), scroller(bottom));
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);
    assert_scene_is_cold(&runtime, "first frame");
    let commit = |runtime: &mut RuntimeDocument, queue: MutationQueue| {
        runtime.context_mut().commit_mutations(queue).unwrap();
        runtime
            .flush(LayoutViewport::new(300.0, 800.0), &mut MeasureTextShaper)
            .unwrap()
            .scene
            .stats
    };
    let grow = |queue: &mut MutationQueue, height: f32| {
        let mut layout = (*row_style()).clone();
        layout.height = Some(LengthSpec::Px(height));
        queue.set_style(
            row_id(0),
            NodeStyle {
                layout: Arc::new(layout),
                ..NodeStyle::default()
            },
        );
    };
    let mut height = 20.0;
    let mut scroll = 0.0;
    let (mut kept, mut flips) = (0, 0);
    let mut opened_down = true;
    for round in 0..3 {
        // Down past the flip, then back up past it.
        for (leg, step) in [(0, 1.37), (1, -1.37)] {
            for index in 0..7 {
                height += step;
                let frame = format!("wrapped {wrapped}, round {round}, leg {leg}, step {index}");
                let mut queue = MutationQueue::new();
                grow(&mut queue, height);
                let stats = commit(&mut runtime, queue);
                assert_scene_is_cold(&runtime, &frame);
                let (field, surface) = menu(&runtime);
                let down = surface.y > field.y;
                // Fits one way or the other: never capped.
                assert_eq!(surface.height, natural, "{frame}: capped");
                if down == opened_down {
                    assert_eq!(
                        stats.rebuilt_primitives, 0,
                        "{frame}: a move that keeps the menu's side rebuilt primitives ({stats:?})"
                    );
                    kept += 1;
                } else {
                    assert!(
                        stats.rebuilt_primitives > 0,
                        "{frame}: the menu flipped and nothing was built"
                    );
                    flips += 1;
                }
                opened_down = down;
            }
        }
        // A scroll moves the room: the menu is fitted again.
        scroll += 0.83;
        let mut queue = MutationQueue::new();
        queue.set_scroll_offset(id(COLUMN), ScrollOffset { x: 0.0, y: scroll });
        commit(&mut runtime, queue);
        assert_scene_is_cold(
            &runtime,
            &format!("wrapped {wrapped}, round {round}: scrolled"),
        );
        // The field's row is resized with a move in the same frame.
        let mut queue = MutationQueue::new();
        queue.set_style(
            row_id(5),
            NodeStyle {
                layout: Arc::new(LayoutStyle {
                    width: px(290.0 - round as f32 * 3.1),
                    ..(*row_style()).clone()
                }),
                ..NodeStyle::default()
            },
        );
        height += 1.37;
        grow(&mut queue, height);
        commit(&mut runtime, queue);
        assert_scene_is_cold(
            &runtime,
            &format!("wrapped {wrapped}, round {round}: resized and moved"),
        );
        height -= 1.37;
        let mut queue = MutationQueue::new();
        grow(&mut queue, height);
        commit(&mut runtime, queue);
        assert_scene_is_cold(
            &runtime,
            &format!("wrapped {wrapped}, round {round}: moved back"),
        );
        opened_down = {
            let (field, surface) = menu(&runtime);
            surface.y > field.y
        };
    }
    assert!(flips >= 6, "the menu flipped {flips} times");
    assert!(kept >= 24, "kept the menu {kept} times");
}

fn bundled_text_engine() -> nana_text::SharedTextEngine {
    use nana_text::font::{FaceDescriptor, FallbackPolicy, FontSystem, GenericFamily, font_blob};
    let mut policy = FallbackPolicy::empty();
    policy.set_generic(GenericFamily::SansSerif, ["Noto Sans SC"]);
    let mut fonts = FontSystem::with_policy(policy);
    fonts
        .register_bytes(
            font_blob(nana_ui_core::fonts::UI_FONT_REGULAR),
            &FaceDescriptor::default(),
        )
        .expect("the bundled UI face registers");
    Arc::new(std::sync::Mutex::new(nana_text::NativeTextEngine::new(
        fonts,
    )))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AnimationFrameWork {
    layout_measure_nodes: usize,
    layout_placement_nodes: usize,
    layout_full_document_fallbacks: usize,
    layout_local_subtree_fallbacks: usize,
    hit_test_nodes_rebuilt: Option<usize>,
    render_nodes_extracted: usize,
    render_nodes_changed: usize,
    accessibility_updated: usize,
    text_constraint_relayouts: usize,
    text_shaped_runs: usize,
}

#[test]
fn layout_length_animation_inside_fixed_boundary_has_constant_work_counters() {
    use nana_ui_runtime::{
        AnimatableProperty, AnimationId, AnimationSpec, Easing, MotionTo, MotionValue,
        NanaTextEngineShaper,
    };
    use std::time::Duration;

    let run = |sibling_count: usize, prop: AnimatableProperty| {
        let document = DocumentId::new(1).unwrap();
        let mut runtime = RuntimeDocument::new(document);
        let mut queue = MutationQueue::new();
        let fixed_boundary = id(2);
        let animated_panel = id(3);
        let wrapping_text = id(4);
        let fixed_text = id(5);
        queue.create(id(ROOT), document, NodeKind::Document);
        queue.create(
            id(10),
            document,
            NodeKind::Element {
                tag: "column".into(),
            },
        );
        queue.insert(id(ROOT), id(10), None);
        queue.set_style(
            id(10),
            NodeStyle {
                layout: Arc::new(LayoutStyle {
                    width: Some(LengthSpec::Px(600.0)),
                    height: Some(LengthSpec::Px(800.0)),
                    direction: Some(FlexDirection::Column),
                    ..LayoutStyle::default()
                }),
                ..NodeStyle::default()
            },
        );
        queue.create(
            fixed_boundary,
            document,
            NodeKind::Element {
                tag: "boundary".into(),
            },
        );
        queue.insert(id(10), fixed_boundary, None);
        queue.set_style(
            fixed_boundary,
            NodeStyle {
                layout: Arc::new(LayoutStyle {
                    width: Some(LengthSpec::Px(300.0)),
                    height: Some(LengthSpec::Px(200.0)),
                    direction: Some(FlexDirection::Column),
                    ..LayoutStyle::default()
                }),
                ..NodeStyle::default()
            },
        );
        queue.create(
            animated_panel,
            document,
            NodeKind::Element {
                tag: "panel".into(),
            },
        );
        queue.insert(fixed_boundary, animated_panel, None);
        queue.set_style(
            animated_panel,
            NodeStyle {
                layout: Arc::new(LayoutStyle {
                    width: Some(LengthSpec::Px(240.0)),
                    height: Some(LengthSpec::Px(120.0)),
                    direction: Some(FlexDirection::Column),
                    ..LayoutStyle::default()
                }),
                background: Some(SemanticColorRole::Surface),
                ..NodeStyle::default()
            },
        );
        queue.create(wrapping_text, document, NodeKind::Text);
        queue.insert(animated_panel, wrapping_text, None);
        queue.set_text(
            wrapping_text,
            TextContent {
                value: "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda".into(),
            },
        );
        queue.set_style(
            wrapping_text,
            NodeStyle {
                layout: Arc::new(LayoutStyle {
                    width: Some(LengthSpec::Fill),
                    ..LayoutStyle::default()
                }),
                foreground: Some(SemanticColorRole::Text),
                ..NodeStyle::default()
            },
        );
        queue.create(fixed_text, document, NodeKind::Text);
        queue.insert(animated_panel, fixed_text, None);
        queue.set_text(
            fixed_text,
            TextContent {
                value: "short".into(),
            },
        );
        queue.set_style(
            fixed_text,
            NodeStyle {
                layout: Arc::new(LayoutStyle {
                    width: Some(LengthSpec::Px(60.0)),
                    height: Some(LengthSpec::Px(20.0)),
                    ..LayoutStyle::default()
                }),
                foreground: Some(SemanticColorRole::Text),
                ..NodeStyle::default()
            },
        );
        for index in 0..sibling_count {
            let card = id(100 + index as u64 * 2);
            let label = id(101 + index as u64 * 2);
            queue.create(card, document, NodeKind::Element { tag: "card".into() });
            queue.create(label, document, NodeKind::Text);
            queue.insert(id(10), card, None);
            queue.insert(card, label, None);
            queue.set_style(
                card,
                NodeStyle {
                    layout: Arc::new(LayoutStyle {
                        width: Some(LengthSpec::Px(200.0)),
                        height: Some(LengthSpec::Px(24.0)),
                        ..LayoutStyle::default()
                    }),
                    ..NodeStyle::default()
                },
            );
            queue.set_text(
                label,
                TextContent {
                    value: format!("card {index}").into(),
                },
            );
            queue.set_style(label, label_style(SemanticColorRole::Text));
        }
        runtime.context_mut().commit_mutations(queue).unwrap();
        let mut shaper = NanaTextEngineShaper::new(bundled_text_engine());
        let viewport = LayoutViewport::new(600.0, 800.0);
        runtime.flush(viewport, &mut shaper).unwrap();
        let initial_lines = runtime
            .context()
            .world()
            .text_layout(wrapping_text)
            .unwrap()
            .1
            .lines
            .len();

        let (from, to) = match prop {
            AnimatableProperty::Width => (240.0, 80.0),
            AnimatableProperty::Height => (120.0, 60.0),
            AnimatableProperty::Padding => (0.0, 24.0),
            AnimatableProperty::Margin => (0.0, 18.0),
            other => unreachable!("{other:?}"),
        };
        let mut anim = MutationQueue::new();
        anim.start_animation(
            AnimationSpec::new(
                AnimationId::new(1).unwrap(),
                animated_panel,
                Duration::ZERO,
                Duration::from_millis(100),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(prop)
            .with_range(
                MotionValue::Scalar(from),
                MotionTo::Value(MotionValue::Scalar(to)),
            ),
        );
        runtime.context_mut().commit_mutations(anim).unwrap();
        runtime.context_mut().advance_animations(Duration::ZERO);
        runtime.flush(viewport, &mut shaper).unwrap();

        let mut last_work = None;
        for ms in [23, 51, 83] {
            runtime
                .context_mut()
                .advance_animations(Duration::from_millis(ms));
            let update = runtime.flush(viewport, &mut shaper).unwrap();
            assert_scene_is_cold(&runtime, &format!("{prop:?} N={sibling_count} at {ms}ms"));
            let c = runtime.context().last_work_counters();
            assert_eq!(c.layout_full_document_fallbacks, 0);
            assert_eq!(c.layout_local_subtree_fallbacks, 0);
            last_work = Some(AnimationFrameWork {
                layout_measure_nodes: c.layout_measure_nodes,
                layout_placement_nodes: c.layout_placement_nodes,
                layout_full_document_fallbacks: c.layout_full_document_fallbacks,
                layout_local_subtree_fallbacks: c.layout_local_subtree_fallbacks,
                hit_test_nodes_rebuilt: c.hit_test_nodes_rebuilt,
                render_nodes_extracted: c.render_nodes_extracted,
                render_nodes_changed: c.render_nodes_changed,
                accessibility_updated: update.accessibility.updated.len(),
                text_constraint_relayouts: c.text_constraint_relayouts,
                text_shaped_runs: c.text_shaped_runs,
            });
        }
        let final_lines = runtime
            .context()
            .world()
            .text_layout(wrapping_text)
            .unwrap()
            .1
            .lines
            .len();
        (last_work.unwrap(), initial_lines, final_lines)
    };

    for prop in [
        AnimatableProperty::Width,
        AnimatableProperty::Height,
        AnimatableProperty::Padding,
        AnimatableProperty::Margin,
    ] {
        let (small, small_init_lines, small_final_lines) = run(32, prop);
        let (large, _, _) = run(256, prop);
        assert_eq!(
            small, large,
            "{prop:?}: structural work inside fixed boundary must be O(1) w.r.t. sibling count"
        );
        match prop {
            AnimatableProperty::Width => {
                assert!(small.text_constraint_relayouts >= 1);
                assert_eq!(small.text_shaped_runs, 0);
                assert!(small_final_lines > small_init_lines);
            }
            AnimatableProperty::Height => {
                assert_eq!(small.text_constraint_relayouts, 0);
                assert_eq!(small.text_shaped_runs, 0);
                assert_eq!(small_final_lines, small_init_lines);
            }
            AnimatableProperty::Padding => {
                assert!(small.text_constraint_relayouts >= 1);
                assert_eq!(small.text_shaped_runs, 0);
            }
            AnimatableProperty::Margin => {
                assert_eq!(small.text_constraint_relayouts, 0);
                assert_eq!(small.text_shaped_runs, 0);
                assert_eq!(small_final_lines, small_init_lines);
            }
            _ => {}
        }
    }
}

#[test]
fn layout_length_animation_moving_subtree_keeps_descendants_cold_and_constant() {
    use nana_ui_runtime::{
        AnimatableProperty, AnimationId, AnimationSpec, Easing, MotionTo, MotionValue, PositionSpec,
    };
    use std::collections::BTreeMap;
    use std::time::Duration;

    let build_and_sample =
        |descendant_count: usize, use_margin: bool, ms: u64, cold_value: Option<f32>| {
            let document = DocumentId::new(1).unwrap();
            let mut runtime = RuntimeDocument::new(document);
            let mut queue = MutationQueue::new();
            let col = id(2);
            let mover = id(3);
            let container = id(4);
            let pin_fixed = id(5);
            queue.create(id(ROOT), document, NodeKind::Document);
            queue.create(col, document, NodeKind::Element { tag: "col".into() });
            queue.insert(id(ROOT), col, None);
            queue.set_style(
                col,
                NodeStyle {
                    layout: Arc::new(LayoutStyle {
                        width: Some(LengthSpec::Px(300.0)),
                        height: Some(LengthSpec::Px(800.0)),
                        direction: Some(FlexDirection::Column),
                        ..LayoutStyle::default()
                    }),
                    ..NodeStyle::default()
                },
            );
            queue.create(
                mover,
                document,
                NodeKind::Element {
                    tag: "mover".into(),
                },
            );
            queue.insert(col, mover, None);
            queue.set_style(
                mover,
                NodeStyle {
                    layout: Arc::new(LayoutStyle {
                        width: Some(LengthSpec::Px(260.0)),
                        height: Some(LengthSpec::Px(if use_margin {
                            40.0
                        } else {
                            cold_value.unwrap_or(20.0)
                        })),
                        margin: use_margin.then(|| LengthSpec::Px(cold_value.unwrap_or(0.0))),
                        ..LayoutStyle::default()
                    }),
                    ..NodeStyle::default()
                },
            );
            queue.create(
                container,
                document,
                NodeKind::Element {
                    tag: "container".into(),
                },
            );
            queue.insert(col, container, None);
            queue.set_style(
                container,
                NodeStyle {
                    layout: Arc::new(LayoutStyle {
                        width: Some(LengthSpec::Px(260.0)),
                        height: Some(LengthSpec::Px(400.0)),
                        direction: Some(FlexDirection::Column),
                        ..LayoutStyle::default()
                    }),
                    ..NodeStyle::default()
                },
            );
            for index in 0..descendant_count {
                let item = id(100 + index as u64 * 2);
                let label = id(101 + index as u64 * 2);
                queue.create(item, document, NodeKind::Element { tag: "item".into() });
                queue.create(label, document, NodeKind::Text);
                queue.insert(container, item, None);
                queue.insert(item, label, None);
                queue.set_style(
                    item,
                    NodeStyle {
                        layout: Arc::new(LayoutStyle {
                            width: Some(LengthSpec::Px(200.0)),
                            height: Some(LengthSpec::Px(10.0)),
                            ..LayoutStyle::default()
                        }),
                        ..NodeStyle::default()
                    },
                );
                queue.set_text(
                    label,
                    TextContent {
                        value: format!("item {index}").into(),
                    },
                );
                queue.set_style(label, label_style(SemanticColorRole::Text));
            }
            queue.create(pin_fixed, document, NodeKind::Element { tag: "pin".into() });
            queue.insert(container, pin_fixed, None);
            queue.set_style(
                pin_fixed,
                NodeStyle {
                    layout: Arc::new(LayoutStyle {
                        position: PositionSpec::Fixed,
                        offset_top: Some(LengthSpec::Px(12.0)),
                        offset_left: Some(LengthSpec::Px(12.0)),
                        width: Some(LengthSpec::Px(40.0)),
                        height: Some(LengthSpec::Px(16.0)),
                        ..LayoutStyle::default()
                    }),
                    ..NodeStyle::default()
                },
            );
            runtime.context_mut().commit_mutations(queue).unwrap();
            flush(&mut runtime);

            if cold_value.is_none() {
                let (prop, from, to) = if use_margin {
                    (AnimatableProperty::Margin, 0.0, 27.4)
                } else {
                    (AnimatableProperty::Height, 20.0, 47.4)
                };
                let mut anim = MutationQueue::new();
                anim.start_animation(
                    AnimationSpec::new(
                        AnimationId::new(1).unwrap(),
                        mover,
                        Duration::ZERO,
                        Duration::from_millis(100),
                        Duration::from_millis(16),
                        Easing::Linear,
                    )
                    .with_property(prop)
                    .with_range(
                        MotionValue::Scalar(from),
                        MotionTo::Value(MotionValue::Scalar(to)),
                    ),
                );
                runtime.context_mut().commit_mutations(anim).unwrap();
                runtime.context_mut().advance_animations(Duration::ZERO);
                let _ = runtime
                    .flush(LayoutViewport::new(300.0, 800.0), &mut MeasureTextShaper)
                    .unwrap();
                runtime
                    .context_mut()
                    .advance_animations(Duration::from_millis(ms));
            }
            let update = runtime
                .flush(LayoutViewport::new(300.0, 800.0), &mut MeasureTextShaper)
                .unwrap();
            (runtime, update)
        };

    for use_margin in [false, true] {
        let ms = 37;
        let cold_val = if use_margin {
            27.4 * 0.37
        } else {
            20.0 + 27.4 * 0.37
        };
        let (small_rt, small_upd) = build_and_sample(16, use_margin, ms, None);
        let small_c = small_rt.context().last_work_counters();
        let (large_rt, large_upd) = build_and_sample(128, use_margin, ms, None);
        let large_c = large_rt.context().last_work_counters();

        assert_eq!(
            small_c.layout_placement_nodes,
            large_c.layout_placement_nodes
        );
        assert_eq!(
            small_c.hit_test_nodes_rebuilt,
            large_c.hit_test_nodes_rebuilt
        );
        assert_eq!(
            small_c.render_nodes_extracted,
            large_c.render_nodes_extracted
        );
        assert_eq!(small_c.render_nodes_changed, large_c.render_nodes_changed);
        assert_eq!(
            small_upd.accessibility.updated.len(),
            large_upd.accessibility.updated.len()
        );
        assert!(small_c.render_nodes_extracted <= 4);

        // Twin-page cold parity check on the small tree (hit-test grid, a11y, scene).
        assert_scene_is_cold(&small_rt, "moved subtree cold scene");
        let (mut twin_rt, _) = build_and_sample(16, use_margin, ms, Some(cold_val));
        twin_rt
            .context_mut()
            .rebuild_hit_test(DocumentId::new(1).unwrap());
        let doc = DocumentId::new(1).unwrap();
        for row in 0..40 {
            let y = row as f32 * 13.7 + 0.31;
            for col in 0..20 {
                let x = col as f32 * 14.3 + 0.27;
                assert_eq!(
                    small_rt.context().world().hit_test_candidates(doc, x, y),
                    twin_rt.context().world().hit_test_candidates(doc, x, y),
                    "hit test candidates mismatch at ({x}, {y})"
                );
            }
        }
        let incremental_a11y: BTreeMap<_, _> = small_rt
            .context()
            .world()
            .project_accessibility(doc)
            .into_iter()
            .map(|n| (n.id, n))
            .collect();
        let cold_a11y: BTreeMap<_, _> = twin_rt
            .context()
            .world()
            .project_accessibility(doc)
            .into_iter()
            .map(|n| (n.id, n))
            .collect();
        assert_eq!(incremental_a11y, cold_a11y);
    }
}

/// A scroller, scrolled by `scroll`, holding a box 200 tall between a short
/// box and a tall one; the first thing in that box sticks to the scroller's
/// top, as far down as the box that holds it reaches (to 230, less the
/// sticking box's own height and bottom margin). `sticky(step)` is the
/// sticking box's style at one step of `edit`.
fn sticky_page(
    scroll: f32,
    edit: impl Fn(&mut LayoutStyle, usize) + Copy,
) -> (RuntimeDocument, impl Fn(usize) -> NodeStyle) {
    sticky_page_holding(scroll, edit, true)
}

/// [`sticky_page`], whose sticky box holds a chip or, without `chip`, nothing:
/// a box that hands nothing down is refreshed for what it draws itself only.
fn sticky_page_holding(
    scroll: f32,
    edit: impl Fn(&mut LayoutStyle, usize) + Copy,
    chip: bool,
) -> (RuntimeDocument, impl Fn(usize) -> NodeStyle) {
    use nana_ui_core::{OverflowSpec, PositionSpec};
    let document_id = DocumentId::new(1).unwrap();
    let mut runtime = document();
    let filler = |height: f32| {
        boxed(
            LayoutStyle {
                width: px(50.0),
                height: px(height),
                ..LayoutStyle::default()
            },
            Some(SemanticColorRole::Danger),
        )
    };
    let sticky = move |step: usize| {
        let mut layout = LayoutStyle {
            position: PositionSpec::Sticky,
            offset_top: px(0.0),
            width: px(120.0),
            height: px(20.0),
            ..LayoutStyle::default()
        };
        edit(&mut layout, step);
        boxed(layout, Some(SemanticColorRole::Accent))
    };
    let mut queue = MutationQueue::new();
    for (node, parent, style) in [
        (
            800,
            COLUMN,
            boxed(
                LayoutStyle {
                    width: px(200.0),
                    height: px(100.0),
                    direction: Some(FlexDirection::Column),
                    overflow_y: OverflowSpec::Scroll,
                    ..LayoutStyle::default()
                },
                Some(SemanticColorRole::Surface),
            ),
        ),
        (801, 800, filler(30.0)),
        (
            805,
            800,
            boxed(
                LayoutStyle {
                    width: px(150.0),
                    height: px(200.0),
                    direction: Some(FlexDirection::Column),
                    ..LayoutStyle::default()
                },
                None,
            ),
        ),
        (802, 805, sticky(0)),
        (804, 802, chip_style(SemanticColorRole::Danger)),
        (803, 800, filler(600.0)),
    ] {
        if node == 804 && !chip {
            continue;
        }
        queue.create(
            id(node),
            document_id,
            NodeKind::Element { tag: "div".into() },
        );
        queue.insert(id(parent), id(node), None);
        queue.set_style(id(node), style);
    }
    queue.set_scroll_offset(id(800), nana_ui_runtime::ScrollOffset { x: 0.0, y: scroll });
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);
    assert_scene_is_cold(&runtime, "scrolled");
    (runtime, sticky)
}

fn write_sticky(runtime: &mut RuntimeDocument, style: NodeStyle, frame: &str) {
    let mut queue = MutationQueue::new();
    queue.set_style(id(802), style);
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(runtime);
    assert_scene_is_cold(runtime, frame);
    assert_scene_culls_like_cold(runtime, frame);
}

/// Where a sticky box sticks is read off its record by the scene, not
/// resolved into its box by layout: a write of its inset alone, or of the
/// margin that keeps it from the end of what holds it (scrolled to where
/// that end is what stops it), moves nothing layout places, and the box and
/// what it holds still paint where a cold scene paints them.
#[test]
fn a_sticky_box_given_another_inset_or_margin_paints_like_a_cold_scene() {
    let (mut runtime, sticky) = sticky_page(60.0, |layout, step| {
        layout.offset_top = px([0.0, 12.0, 30.0][step])
    });
    write_sticky(&mut runtime, sticky(1), "inset 12");
    write_sticky(&mut runtime, sticky(2), "inset 30");
    write_sticky(&mut runtime, sticky(0), "inset 0");

    let (mut runtime, sticky) = sticky_page(200.0, |layout, step| {
        layout.margin_bottom = px([0.0, 12.0, 30.0][step])
    });
    let top = |runtime: &RuntimeDocument| {
        let chrome = nana_ui_scene::PrimitiveId {
            node: id(802),
            slot: 0,
        };
        let draw = runtime.scene().draw_primitive(chrome).unwrap();
        drawn(draw.placed_bounds(), draw.transform)[1]
    };
    let unpushed = top(&runtime);
    write_sticky(&mut runtime, sticky(1), "margin 12");
    assert!(
        top(&runtime) < unpushed,
        "the margin did not push the box up, so nothing here reads it"
    );
    write_sticky(&mut runtime, sticky(2), "margin 30");
}

/// A box of a set size turned a quarter about its content box, and written
/// each of `styles` in turn: every frame paints and culls as a cold scene
/// does, holding a chip or nothing, and every write turns the box about
/// another point than the first style did.
fn turned_about_its_content_box(what: &str, styles: [&dyn Fn(&mut LayoutStyle); 3]) {
    use nana_ui_core::{PaintTransform, TransformBox};
    let turned = |edit: &dyn Fn(&mut LayoutStyle)| {
        let mut layout = LayoutStyle {
            width: px(120.0),
            height: px(40.0),
            ..LayoutStyle::default()
        };
        layout.transforms.transform = Some(PaintTransform {
            a: 0.0,
            b: 1.0,
            c: -1.0,
            d: 0.0,
            e: 0.0,
            f: 0.0,
        });
        layout.transforms.transform_box = TransformBox::ContentBox;
        edit(&mut layout);
        boxed(layout, Some(SemanticColorRole::Accent))
    };
    for holds_a_chip in [false, true] {
        let document_id = DocumentId::new(1).unwrap();
        let mut runtime = document();
        let mut queue = MutationQueue::new();
        let mut create = |node: u64, parent: u64, style: NodeStyle| {
            queue.create(
                id(node),
                document_id,
                NodeKind::Element { tag: "div".into() },
            );
            queue.insert(id(parent), id(node), None);
            queue.set_style(id(node), style);
        };
        create(800, COLUMN, turned(styles[0]));
        if holds_a_chip {
            create(801, 800, chip_style(SemanticColorRole::Danger));
        }
        runtime.context_mut().commit_mutations(queue).unwrap();
        flush(&mut runtime);
        assert_scene_is_cold(&runtime, "first frame");
        let chrome = nana_ui_scene::PrimitiveId {
            node: id(800),
            slot: 0,
        };
        let at = |runtime: &RuntimeDocument| {
            let draw = runtime.scene().draw_primitive(chrome).unwrap();
            drawn(draw.placed_bounds(), draw.transform)
        };
        let first = at(&runtime);
        for (step, style) in styles[1..].iter().enumerate() {
            let frame = format!("{what} {step}, chip {holds_a_chip}");
            let mut queue = MutationQueue::new();
            queue.set_style(id(800), turned(*style));
            runtime.context_mut().commit_mutations(queue).unwrap();
            flush(&mut runtime);
            assert_scene_is_cold(&runtime, &frame);
            assert_scene_culls_like_cold(&runtime, &frame);
            assert!(
                !near(at(&runtime), first),
                "{frame}: the box turns about the point it did, so nothing here reads the {what}"
            );
        }
    }
}

/// A transform about the content box pivots on what the border and the
/// padding leave of the box. A write of the padding alone, in a box whose
/// size is set, moves no box and leaves the transform as written, and still
/// turns the box about another point: with nothing under it to hand that to,
/// the box's own place is what has to be derived again.
#[test]
fn a_box_turned_about_its_content_box_given_other_padding_paints_like_a_cold_scene() {
    let padded = |pad: f32| {
        move |layout: &mut LayoutStyle| {
            layout.padding_left = px(pad);
            layout.padding_top = px(pad / 2.0);
        }
    };
    turned_about_its_content_box("padding", [&padded(0.0), &padded(30.0), &padded(8.0)]);
}

/// The border takes from the content box as the padding does.
#[test]
fn a_box_turned_about_its_content_box_given_another_border_paints_like_a_cold_scene() {
    let bordered = |width: f32| {
        move |layout: &mut LayoutStyle| {
            layout.border_width = Some(2.0);
            layout.border_sides.left_width = Some(width);
        }
    };
    turned_about_its_content_box("border", [&bordered(2.0), &bordered(30.0), &bordered(8.0)]);
}

/// A padding in `em` is as wide as the box's font size makes it.
#[test]
fn a_box_turned_about_its_content_box_given_another_font_size_paints_like_a_cold_scene() {
    let sized = |font: f32| {
        move |layout: &mut LayoutStyle| {
            layout.padding_left = Some(LengthSpec::Em(1.0));
            layout.font_size = Some(font);
        }
    };
    turned_about_its_content_box("font size", [&sized(10.0), &sized(30.0), &sized(14.0)]);
}

/// Where the sticky box itself draws.
fn sticky_top(runtime: &RuntimeDocument) -> f32 {
    let chrome = nana_ui_scene::PrimitiveId {
        node: id(802),
        slot: 0,
    };
    let draw = runtime.scene().draw_primitive(chrome).unwrap();
    drawn(draw.placed_bounds(), draw.transform)[1]
}

/// A sticky box that holds nothing hands nothing down, so nothing under it
/// asks for its place again: the margin that stops it is what says its own
/// place changed.
#[test]
fn a_sticky_box_holding_nothing_given_another_margin_paints_like_a_cold_scene() {
    let (mut runtime, sticky) = sticky_page_holding(
        200.0,
        |layout, step| layout.margin_bottom = px([0.0, 12.0, 30.0][step]),
        false,
    );
    let unpushed = sticky_top(&runtime);
    write_sticky(&mut runtime, sticky(1), "margin 12");
    assert!(
        sticky_top(&runtime) < unpushed,
        "the margin did not push the box up, so nothing here reads it"
    );
    write_sticky(&mut runtime, sticky(2), "margin 30");
    write_sticky(&mut runtime, sticky(0), "margin 0");
}

/// An inset written by its logical name is not among the physical ones: it
/// is resolved where the box is placed, and a write of it alone moves the
/// box and what it holds as a write of `top` does.
#[test]
fn a_sticky_box_given_another_logical_inset_paints_like_a_cold_scene() {
    use nana_ui_core::LogicalEdge;
    for chip in [true, false] {
        let (mut runtime, sticky) = sticky_page_holding(
            60.0,
            |layout, step| {
                layout.offset_top = None;
                layout
                    .logical_edges
                    .inset
                    .set(LogicalEdge::BlockStart, px([0.0, 12.0, 30.0][step]));
            },
            chip,
        );
        let stuck = sticky_top(&runtime);
        write_sticky(&mut runtime, sticky(1), "inset-block-start 12");
        assert!(
            sticky_top(&runtime) > stuck,
            "the logical inset did not move the box, so nothing here reads it"
        );
        write_sticky(&mut runtime, sticky(2), "inset-block-start 30");
        write_sticky(&mut runtime, sticky(0), "inset-block-start 0");
    }
}

/// A box that becomes sticky is read with the inset it has then, one that
/// stops being sticky is placed by layout alone whatever its inset becomes,
/// and sticky again it is read with the inset written in between.
#[test]
fn a_box_that_starts_and_stops_sticking_paints_like_a_cold_scene() {
    use nana_ui_core::PositionSpec;
    let (mut runtime, sticky) = sticky_page(60.0, |layout, step| {
        layout.position = [
            PositionSpec::Relative,
            PositionSpec::Sticky,
            PositionSpec::Relative,
            PositionSpec::Sticky,
        ][step];
        layout.offset_top = px([0.0, 0.0, 14.0, 14.0][step]);
    });
    write_sticky(&mut runtime, sticky(1), "sticky");
    write_sticky(&mut runtime, sticky(2), "relative with an inset");
    write_sticky(&mut runtime, sticky(3), "sticky again");
}

/// A box that is not sticky is where layout put it, inset and all, so a
/// write of its inset alone comes to the scene as a move: the record the
/// scene keeps holds the inset as it was, and everything a scene reads off
/// it, and where the box and what it holds paint, are a cold scene's.
#[test]
fn a_fixed_box_moved_by_its_inset_paints_like_a_cold_scene() {
    use nana_ui_core::PositionSpec;
    let document_id = DocumentId::new(1).unwrap();
    let mut runtime = document();
    let style = |top: f32| {
        boxed(
            LayoutStyle {
                position: PositionSpec::Fixed,
                offset_top: px(top),
                offset_left: px(10.0),
                width: px(80.0),
                height: px(40.0),
                ..LayoutStyle::default()
            },
            Some(SemanticColorRole::Accent),
        )
    };
    let mut queue = MutationQueue::new();
    for (node, parent, style) in [
        (800, COLUMN, style(10.0)),
        (801, 800, chip_style(SemanticColorRole::Danger)),
    ] {
        queue.create(
            id(node),
            document_id,
            NodeKind::Element { tag: "div".into() },
        );
        queue.insert(id(parent), id(node), None);
        queue.set_style(id(node), style);
    }
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);
    assert_scene_is_cold(&runtime, "first frame");
    for (frame, top) in [("moved", 40.0), ("moved back", 5.0)] {
        let mut queue = MutationQueue::new();
        queue.set_style(id(800), style(top));
        runtime.context_mut().commit_mutations(queue).unwrap();
        flush(&mut runtime);
        let held = runtime.scene().extracted_node(id(800)).unwrap();
        assert_ne!(
            held.source_style.layout.offset_top,
            px(top),
            "{frame}: the box was extracted again, so this is not a kept record"
        );
        assert_scene_is_cold(&runtime, frame);
        assert_scene_culls_like_cold(&runtime, frame);
    }
}

/// A box that holds a sticking box is moved by layout inside the scroller
/// the box sticks to, by the box before it growing and shrinking, in the
/// frame the sticking box is given another height (the last one taller
/// than the box that holds it): the scene keeps the holder's record and is
/// sent where it moved. What sticks in it is bound through it, and still
/// paints, and is culled, where a cold scene has it: not stuck at all,
/// stuck to the scroller's top, or held by the end of the box that moved.
#[test]
fn a_box_moved_with_what_sticks_in_it_paints_like_a_cold_scene() {
    let before = |height: f32| {
        boxed(
            LayoutStyle {
                width: px(50.0),
                height: px(height),
                ..LayoutStyle::default()
            },
            Some(SemanticColorRole::Danger),
        )
    };
    for scroll in [0.0, 47.5, 215.0] {
        let (mut runtime, sticky) = sticky_page(scroll, |layout, step| {
            layout.height = px([20.0, 26.5, 20.0, 31.0, 240.0][step]);
        });
        for (step, height) in [42.5, 17.25, 64.0, 30.0].into_iter().enumerate() {
            let frame = format!("scrolled {scroll}, the box before it {height} tall");
            let stood = runtime
                .scene()
                .extracted_node(id(805))
                .unwrap()
                .local_layout;
            let mut queue = MutationQueue::new();
            queue.set_style(id(801), before(height));
            queue.set_style(id(802), sticky(step + 1));
            runtime.context_mut().commit_mutations(queue).unwrap();
            flush(&mut runtime);
            let held = runtime.scene().extracted_node(id(805)).unwrap();
            assert_ne!(held.local_layout, stood, "{frame}: the box did not move");
            assert_scene_is_cold(&runtime, &frame);
            assert_scene_culls_like_cold(&runtime, &frame);
        }
    }
}

/// The column scrolls while a layer presents it at half its size. What it
/// holds is drawn through that scale, so that is what the scroll moves its
/// culling bounds through: strip by strip down the window, the scene draws
/// what a scene built now from the same records and the same presentation
/// draws.
#[test]
fn a_column_scrolled_while_it_presents_a_scale_is_culled_like_a_cold_scene() {
    use std::time::Duration;

    use nana_ui_core::{OverflowSpec, PaintTransform};
    use nana_ui_runtime::{
        AnimatableProperty, AnimationId, AnimationSpec, Easing, MotionTo, MotionValue, ScrollOffset,
    };
    let window = SceneRect {
        x: 0.0,
        y: 0.0,
        width: 300.0,
        height: 800.0,
    };
    let mut runtime = document();
    let mut queue = MutationQueue::new();
    let mut scroller = column_style(0.0);
    let layout = Arc::make_mut(&mut scroller.layout);
    layout.height = Some(LengthSpec::Px(90.0));
    layout.overflow_y = OverflowSpec::Auto;
    queue.set_style(id(COLUMN), scroller);
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);
    let scale = |by: f32| {
        MotionValue::Transform(PaintTransform {
            a: by,
            b: 0.0,
            c: 0.0,
            d: by,
            e: 0.0,
            f: 0.0,
        })
    };
    let mut queue = MutationQueue::new();
    queue.start_animation(
        AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            id(COLUMN),
            Duration::ZERO,
            Duration::from_secs(10),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Transform)
        .with_range(scale(1.0), MotionTo::Value(scale(0.0))),
    );
    runtime.context_mut().commit_mutations(queue).unwrap();
    for ms in [0, 16, 400, 5000] {
        runtime
            .context_mut()
            .advance_animations(Duration::from_millis(ms));
        flush(&mut runtime);
    }
    assert!(runtime.scene().compositor_layer(id(COLUMN)).is_some());
    // The index the scroll will move is the one the frame culls with.
    runtime.scene().visible_operations(window).unwrap();
    for step in 1..=6u8 {
        let mut queue = MutationQueue::new();
        queue.set_scroll_offset(
            id(COLUMN),
            ScrollOffset {
                x: 0.0,
                y: f32::from(step) * 11.0,
            },
        );
        runtime.context_mut().commit_mutations(queue).unwrap();
        // The clock stands still: no sample moves, and nothing but the
        // scroll derives the bounds again.
        flush(&mut runtime);
        let world = runtime.context().world();
        let scene = runtime.scene();
        let mut cold = UiScene::new();
        cold.apply_delta(world.extract_document(DocumentId::new(1).unwrap()), []);
        cold.apply_presentation(
            world.presentation_store(),
            world.animation_now(),
            Some(world.motion_descriptors()),
        );
        for top in 0..100u8 {
            let strip = SceneRect {
                x: 0.0,
                y: f32::from(top),
                width: 300.0,
                height: 1.0,
            };
            assert_eq!(
                scene.visible_operations(strip).unwrap(),
                cold.visible_operations(strip).unwrap(),
                "step {step}: the strip at {top}"
            );
        }
    }
}

/// A row is given a glyph that paints over what it holds, and it is taken
/// away again. Its label and its chip were not extracted either time: they
/// lose their paint and get it back because of the row, as in a cold scene.
#[test]
fn a_row_given_a_glyph_over_what_it_holds_paints_like_a_cold_scene() {
    use nana_ui_runtime::IconVisual;
    let mut runtime = document();
    flush(&mut runtime);
    for (step, over) in [true, false, true].into_iter().enumerate() {
        let mut queue = MutationQueue::new();
        queue.set_widget_visual(
            row_id(0),
            over.then_some(IconVisual {
                icon: nana_ui_core::Icon::Close,
                size: 12.0,
                tooltip: None,
            }),
        );
        runtime.context_mut().commit_mutations(queue).unwrap();
        flush(&mut runtime);
        let world = runtime.context().world();
        let scene = runtime.scene();
        let mut cold = UiScene::new();
        cold.apply_delta(world.extract_document(DocumentId::new(1).unwrap()), []);
        let ids: Vec<_> = scene.primitives().map(|primitive| primitive.id).collect();
        let cold_ids: Vec<_> = cold.primitives().map(|primitive| primitive.id).collect();
        assert_eq!(
            ids, cold_ids,
            "step {step}: other primitives than a cold scene"
        );
        let chip = scene
            .primitives()
            .filter(|primitive| primitive.node == chip_id(0))
            .count();
        assert_eq!(chip, usize::from(!over), "step {step}: the chip's paint");
    }
}

/// The column fades its scroll edges and starts to fade out. For the frames
/// before a layer is promoted for it the scene holds the same groups, and
/// the column's is no longer only an edge fade: what it holds is drawn
/// wherever the window is, as a scene built now from the same records and
/// the same presentation draws it.
#[test]
fn a_fading_column_that_starts_to_fade_out_is_culled_like_a_cold_scene() {
    use std::time::Duration;

    use nana_ui_core::{OverflowSpec, ScrollEdgeFade};
    use nana_ui_runtime::{
        AnimatableProperty, AnimationId, AnimationSpec, Easing, MotionTo, MotionValue,
    };
    // Below everything the column holds.
    let away = SceneRect {
        x: 0.0,
        y: 600.0,
        width: 300.0,
        height: 10.0,
    };
    let mut runtime = document();
    let mut queue = MutationQueue::new();
    let mut scroller = column_style(0.0);
    let layout = Arc::make_mut(&mut scroller.layout);
    layout.height = Some(LengthSpec::Px(90.0));
    layout.overflow_y = OverflowSpec::Auto;
    layout.paint.scroll_edge_fade = Some(ScrollEdgeFade::new(8.0, 8.0));
    queue.set_style(id(COLUMN), scroller);
    queue.start_animation(
        AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            id(COLUMN),
            Duration::ZERO,
            Duration::from_secs(1),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_range(
            MotionValue::Scalar(1.0),
            MotionTo::Value(MotionValue::Scalar(0.0)),
        ),
    );
    runtime.context_mut().commit_mutations(queue).unwrap();
    let mut drawn = Vec::new();
    for ms in [0, 4, 8] {
        runtime
            .context_mut()
            .advance_animations(Duration::from_millis(ms));
        flush(&mut runtime);
        let world = runtime.context().world();
        let scene = runtime.scene();
        assert!(
            scene.compositor_layer(id(COLUMN)).is_none(),
            "{ms} ms: a layer is promoted already"
        );
        let mut cold = UiScene::new();
        cold.apply_delta(world.extract_document(DocumentId::new(1).unwrap()), []);
        cold.apply_presentation(
            world.presentation_store(),
            world.animation_now(),
            Some(world.motion_descriptors()),
        );
        let visible = scene.visible_operations(away).unwrap();
        assert_eq!(
            visible,
            cold.visible_operations(away).unwrap(),
            "{ms} ms: away from the column"
        );
        drawn.push(visible.len());
    }
    assert!(
        drawn[0] < drawn[1] && drawn[1] == drawn[2],
        "the first sample is the value the fade starts from, and culls: {drawn:?}"
    );
}

/// The column bakes an opacity of nothing, so nothing under it paints. One
/// frame takes the opacity away, moves the rows, and writes a label the
/// text it had: the label comes as a record that says only that it moved,
/// owning no paint, and is built again with everything else under the
/// column. It paints from then, as in a scene built now.
#[test]
fn a_label_kept_unpainted_under_a_column_that_stops_hiding_it_paints_like_a_cold_scene() {
    let hidden = |opacity: Option<f32>, padding: f32| {
        let mut style = column_style(padding);
        Arc::make_mut(&mut style.layout).opacity = opacity;
        style
    };
    let mut runtime = document();
    flush(&mut runtime);
    let mut queue = MutationQueue::new();
    queue.set_style(id(COLUMN), hidden(Some(0.0), 0.0));
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);
    assert_eq!(
        runtime.scene().primitives().count(),
        0,
        "the column hides nothing"
    );

    let mut queue = MutationQueue::new();
    queue.set_style(id(COLUMN), hidden(None, 10.0));
    queue.set_text(
        label_id(1),
        TextContent {
            value: "row 1".into(),
        },
    );
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);
    assert!(
        runtime
            .scene()
            .primitives()
            .any(|primitive| primitive.node == label_id(1)),
        "the label the frame wrote paints nothing"
    );
    assert_scene_is_cold(&runtime, "the column shown");
}

/// The column fades its scroll edges and scrolls, so what it holds is
/// culled. Its style is given an opacity of nothing, and then none: with no
/// animation and no layer, each frame draws in a window away from the column
/// what a scene built now draws there.
#[test]
fn a_fading_column_given_an_opacity_of_nothing_is_culled_like_a_cold_scene() {
    use nana_ui_core::{OverflowSpec, ScrollEdgeFade};
    // Below everything the column holds.
    let away = SceneRect {
        x: 0.0,
        y: 600.0,
        width: 300.0,
        height: 10.0,
    };
    let fading = |opacity: Option<f32>| {
        let mut scroller = column_style(0.0);
        let layout = Arc::make_mut(&mut scroller.layout);
        layout.height = Some(LengthSpec::Px(90.0));
        layout.overflow_y = OverflowSpec::Auto;
        layout.paint.scroll_edge_fade = Some(ScrollEdgeFade::new(8.0, 8.0));
        layout.opacity = opacity;
        scroller
    };
    let mut runtime = document();
    let mut drawn = Vec::new();
    for (frame, opacity) in [None, Some(0.0), None, Some(1.0), Some(0.0)]
        .into_iter()
        .enumerate()
    {
        let mut queue = MutationQueue::new();
        queue.set_style(id(COLUMN), fading(opacity));
        runtime.context_mut().commit_mutations(queue).unwrap();
        flush(&mut runtime);
        let world = runtime.context().world();
        let mut cold = UiScene::new();
        cold.apply_delta(world.extract_document(DocumentId::new(1).unwrap()), []);
        let visible = runtime.scene().visible_operations(away).unwrap();
        assert_eq!(
            visible,
            cold.visible_operations(away).unwrap(),
            "frame {frame}, opacity {opacity:?}: a cold scene draws something else"
        );
        drawn.push(visible.len());
    }
    assert!(
        drawn[0] < drawn[1] && drawn[2] == drawn[0] && drawn[3] == drawn[0] && drawn[4] == drawn[1],
        "the frames draw {drawn:?}"
    );
}
