//! A box with a `z-index` sits at that level in the stacking context around
//! it, however many boxes that open none stand between the two (CSS 2.1
//! Appendix E): it paints over the later siblings of its parent, or, below
//! zero, under the parent itself. The pointer takes boxes in that same order.
//!
//! The hit index holds each box under its parent, so its walk alone reaches
//! such a box in its parent's place; these cases hold the two orders equal.

use std::sync::Arc;

use nana_ui_core::{
    LayoutStyle, LengthSpec, OverflowSpec, PositionSpec, ScrollEdgeFade, SemanticColorRole,
};
use nana_ui_runtime::{
    DocumentId, InteractionState, LayoutViewport, MeasureTextShaper, MutationQueue, NodeKind,
    NodeStyle, PaintContext, Painter, StableNodeId,
};
use nana_ui_scene::{RenderOperation, RuntimeDocument, SceneRect, UiScene};

const ROOT: u64 = 1;
const PARENT: u64 = 2;
const INNER: u64 = 3;
const LATER: u64 = 4;
const MIDDLE: u64 = 5;
const EARLIER: u64 = 6;

fn id(raw: u64) -> StableNodeId {
    StableNodeId::new(raw).unwrap()
}

fn document() -> DocumentId {
    DocumentId::new(1).unwrap()
}

/// What the theme paints, recorded by a painter of its own.
struct Themed;

impl Painter for Themed {
    fn paint(&self, cx: &mut PaintContext<'_>) {
        cx.draw_default();
    }

    fn paint_key(&self) -> u64 {
        0
    }
}

/// A painted box at its parent's corner, `size` square.
fn square(size: f32, edit: impl FnOnce(&mut LayoutStyle)) -> NodeStyle {
    let px = |value| Some(LengthSpec::Px(value));
    let mut layout = LayoutStyle {
        position: PositionSpec::Absolute,
        offset_top: px(0.0),
        offset_left: px(0.0),
        width: px(size),
        height: px(size),
        ..LayoutStyle::default()
    };
    edit(&mut layout);
    NodeStyle {
        layout: Arc::new(layout),
        background: Some(SemanticColorRole::Surface),
        ..NodeStyle::default()
    }
}

fn level(z_index: i32) -> impl FnOnce(&mut LayoutStyle) {
    move |layout| layout.z_index = Some(z_index)
}

fn auto(_: &mut LayoutStyle) {}

/// `(node, parent, style)` of each box, in document order.
type Boxes = Vec<(u64, u64, NodeStyle)>;

fn page(boxes: Boxes) -> RuntimeDocument {
    let mut runtime = RuntimeDocument::new(document());
    let mut queue = MutationQueue::new();
    queue.create(id(ROOT), document(), NodeKind::Document);
    for (node, parent, style) in boxes {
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
                pointer_events: true,
                focusable: false,
            },
        );
    }
    runtime.context_mut().commit_mutations(queue).unwrap();
    flush(&mut runtime);
    runtime
}

fn flush(runtime: &mut RuntimeDocument) {
    runtime
        .flush(LayoutViewport::new(400.0, 300.0), &mut MeasureTextShaper)
        .unwrap();
}

/// The boxes as a fresh scene paints them, topmost first.
fn painted_topmost_first(runtime: &RuntimeDocument) -> Vec<StableNodeId> {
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
    let mut order = Vec::new();
    for operation in operations {
        if let RenderOperation::Draw(primitive) = operation
            && !order.contains(&primitive.node)
        {
            order.push(primitive.node);
        }
    }
    order.reverse();
    order
}

/// At a point every box covers, the pointer takes them in paint order, and
/// that order is `expected`.
fn assert_order(case: &str, runtime: &RuntimeDocument, expected: &[u64]) {
    let expected: Vec<_> = expected.iter().copied().map(id).collect();
    assert_eq!(painted_topmost_first(runtime), expected, "{case}: paint");
    let world = runtime.context().world();
    assert_eq!(
        world.hit_test_candidates(document(), 5.0, 5.0),
        expected,
        "{case}: candidates"
    );
    assert_eq!(
        world.hit_test(document(), 5.0, 5.0),
        expected.first().copied(),
        "{case}: topmost hit"
    );
}

/// The parent holding a small box, and a later box over both.
fn overlapped(parent: NodeStyle, inner: NodeStyle) -> Boxes {
    vec![
        (PARENT, ROOT, parent),
        (INNER, PARENT, inner),
        (LATER, ROOT, square(100.0, auto)),
    ]
}

#[test]
fn the_pointer_takes_a_box_at_its_level_in_the_context_around_it() {
    let cases: Vec<(&str, Boxes, &[u64])> = vec![
        (
            "no level",
            overlapped(square(100.0, auto), square(20.0, auto)),
            &[LATER, INNER, PARENT],
        ),
        (
            "over the parent's later sibling",
            overlapped(square(100.0, auto), square(20.0, level(5))),
            &[INNER, LATER, PARENT],
        ),
        (
            "under the parent",
            overlapped(square(100.0, auto), square(20.0, level(-1))),
            &[LATER, PARENT, INNER],
        ),
        (
            "inside a parent with a z-index",
            overlapped(square(100.0, level(0)), square(20.0, level(5))),
            &[LATER, INNER, PARENT],
        ),
        (
            "inside an isolated parent",
            overlapped(
                square(100.0, |layout| layout.isolation = true),
                square(20.0, level(5)),
            ),
            &[LATER, INNER, PARENT],
        ),
        (
            "inside a parent with a painter",
            overlapped(square(100.0, auto).painter(Themed), square(20.0, level(5))),
            &[LATER, INNER, PARENT],
        ),
        (
            "inside a parent that fades its edges",
            overlapped(
                square(100.0, |layout| {
                    layout.overflow_y = OverflowSpec::Scroll;
                    layout.paint.scroll_edge_fade = Some(ScrollEdgeFade::new(8.0, 8.0));
                }),
                square(20.0, level(5)),
            ),
            &[LATER, INNER, PARENT],
        ),
        (
            "through two parents",
            vec![
                (PARENT, ROOT, square(100.0, auto)),
                (MIDDLE, PARENT, square(60.0, auto)),
                (INNER, MIDDLE, square(20.0, level(5))),
                (LATER, ROOT, square(100.0, auto)),
            ],
            &[INNER, LATER, MIDDLE, PARENT],
        ),
        (
            "out of the parent, not of the context around it",
            vec![
                (PARENT, ROOT, square(100.0, level(1))),
                (MIDDLE, PARENT, square(60.0, auto)),
                (INNER, MIDDLE, square(20.0, level(5))),
                (EARLIER, PARENT, square(60.0, auto)),
                (LATER, ROOT, square(100.0, level(2))),
            ],
            &[LATER, INNER, EARLIER, MIDDLE, PARENT],
        ),
        (
            "over an earlier box on its level",
            vec![
                (EARLIER, ROOT, square(100.0, level(5))),
                (PARENT, ROOT, square(100.0, auto)),
                (INNER, PARENT, square(20.0, level(5))),
            ],
            &[INNER, EARLIER, PARENT],
        ),
        (
            "under an earlier box on a higher level",
            vec![
                (EARLIER, ROOT, square(100.0, level(6))),
                (PARENT, ROOT, square(100.0, auto)),
                (INNER, PARENT, square(20.0, level(5))),
                (LATER, ROOT, square(100.0, auto)),
            ],
            &[EARLIER, INNER, LATER, PARENT],
        ),
        (
            "two parents' boxes by level",
            vec![
                (PARENT, ROOT, square(100.0, auto)),
                (INNER, PARENT, square(20.0, level(9))),
                (LATER, ROOT, square(100.0, auto)),
                (MIDDLE, LATER, square(20.0, level(5))),
            ],
            &[INNER, MIDDLE, LATER, PARENT],
        ),
    ];
    for (case, boxes, expected) in cases {
        assert_order(case, &page(boxes), expected);
    }
}

/// The order follows the styles as the retained index is patched, with no
/// rebuild of the document.
#[test]
fn a_restyled_box_takes_the_pointer_where_it_now_paints() {
    let mut runtime = page(overlapped(square(100.0, auto), square(20.0, auto)));
    let mut restyle = |case: &str, edits: Vec<(u64, NodeStyle)>, expected: &[u64]| {
        let mut queue = MutationQueue::new();
        for (node, style) in edits {
            queue.set_style(id(node), style);
        }
        runtime.context_mut().commit_mutations(queue).unwrap();
        flush(&mut runtime);
        assert_order(case, &runtime, expected);
    };
    let inner_over: &[u64] = &[INNER, LATER, PARENT];
    let in_tree: &[u64] = &[LATER, INNER, PARENT];
    restyle(
        "the box gets a level",
        vec![(INNER, square(20.0, level(5)))],
        inner_over,
    );
    restyle(
        "the parent is isolated",
        vec![(PARENT, square(100.0, |layout| layout.isolation = true))],
        in_tree,
    );
    restyle(
        "the parent is isolated no more",
        vec![(PARENT, square(100.0, auto))],
        inner_over,
    );
    restyle(
        "the parent gets a painter",
        vec![(PARENT, square(100.0, auto).painter(Themed))],
        in_tree,
    );
    restyle(
        "the parent loses its painter and grows",
        vec![(PARENT, square(120.0, auto))],
        inner_over,
    );
    restyle(
        "the box loses its level",
        vec![(INNER, square(20.0, auto))],
        in_tree,
    );
}
