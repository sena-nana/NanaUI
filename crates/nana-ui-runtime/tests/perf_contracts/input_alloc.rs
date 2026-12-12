//! Steady pointer input allocates nothing on the routing path.
//!
//! The counting allocator counts per thread, so each test sees only its own
//! allocations. Each case warms up first (hit scratch, pointer
//! identity, hover and cursor slots), then counts a steady run of moves:
//!
//! - uncaptured moves across a flat column, hover changing every event;
//! - the same inside a scroll viewport, where hit testing orders candidates
//!   by paint;
//! - the same over a box that paints out of tree order;
//! - moves while a node holds the pointer's capture;
//! - moves that cross rows, changing hover on every event.
//!
//! Each uncaptured move also costs exactly one hit query and a captured one
//! none, read from the world's own count. A thousand moves on a warm
//! document schedule no layout frontier and no scene extract.

use crate::{ALLOCATIONS, COUNTING};
use std::cell::Cell;

use nana_ui_core::{LengthSpec, OverflowSpec, PositionSpec};
use nana_ui_input::{InputPayload, PointerInput, PointerPhase};
use nana_ui_runtime::view::widget;
use nana_ui_runtime::{
    AppContext, DocumentId, HeadlessInput, InteractionState, LayoutViewport, MeasureTextShaper,
    MutationQueue, StableNodeId, Stack, SystemWork, Text,
};

const ROWS: usize = 60;
const ROW_HEIGHT: f32 = 20.0;
const WIDTH: f32 = 400.0;
const HEIGHT: f32 = 300.0;

/// A column of rows, laid out and indexed; inside a scrolling box when
/// `scrolled`.
fn column(scrolled: bool) -> (AppContext, DocumentId) {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    context
        .mount_view_root(document, || {
            let mut root = Stack::column(0.0);
            if scrolled {
                root = root.with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(WIDTH));
                    layout.height = Some(LengthSpec::Px(HEIGHT));
                    layout.overflow_y = OverflowSpec::Scroll;
                });
            }
            let rows = (0..ROWS).map(|row| {
                // A hittable row, so every move lands on a node and hover
                // changes as the pointer crosses rows.
                let row_stack = Stack::row(0.0).hittable().with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(WIDTH));
                    layout.height = Some(LengthSpec::Px(ROW_HEIGHT));
                });
                widget(row_stack).children(widget(Text::new(format!("Row {row}"))))
            });
            widget(root).children(rows.collect::<Vec<_>>())
        })
        .unwrap();
    let nodes = context.world().document_order(document);
    context.resolve_styles(&nodes).unwrap();
    context.shape_text(&nodes, &mut MeasureTextShaper).unwrap();
    context
        .layout_document(document, LayoutViewport::new(WIDTH, HEIGHT))
        .unwrap();
    context.rebuild_hit_test(document);
    (context, document)
}

fn row_center(row: usize) -> (f32, f32) {
    (WIDTH / 2.0, row as f32 * ROW_HEIGHT + ROW_HEIGHT / 2.0)
}

/// A point on `row`, `step` pixels along it.
fn on_row(row: usize, step: usize) -> (f32, f32) {
    (
        20.0 + (step % 200) as f32,
        row as f32 * ROW_HEIGHT + ROW_HEIGHT / 2.0,
    )
}

/// Where move `index` goes: along one row, or down a row every move.
fn target(index: usize, across: bool) -> (f32, f32) {
    if across {
        row_center(index % 12)
    } else {
        on_row(2, index)
    }
}

fn moves(
    input: &mut HeadlessInput,
    context: &mut AppContext,
    from: usize,
    count: usize,
    across: bool,
) {
    for index in from..from + count {
        let (x, y) = target(index, across);
        input
            .route(
                context,
                InputPayload::Pointer(PointerInput::mouse(PointerPhase::Move, x, y)),
            )
            .unwrap();
    }
}

fn counted(run: impl FnOnce()) -> u64 {
    ALLOCATIONS.with(|allocations| allocations.set(0));
    COUNTING.with(|counting| counting.set(true));
    run();
    COUNTING.with(|counting| counting.set(false));
    ALLOCATIONS.with(Cell::get)
}

/// Work scheduled by `count` moves after the mount and the first hover have
/// already been drained.
fn moves_after_warmup(
    context: &mut AppContext,
    document: DocumentId,
    count: usize,
    across: bool,
) -> SystemWork {
    let mut input = HeadlessInput::bind(context, document);
    moves(&mut input, context, 0, 48, across);
    let _ = context.take_system_work();
    moves(&mut input, context, 48, count, across);
    context.take_system_work()
}

fn assert_no_frame_work(work: &SystemWork) {
    assert!(
        work.is_empty(),
        "style {} text {} layout {} hit {} focus {} a11y {} extract {} removals {}",
        work.style.len(),
        work.text.len(),
        work.layout_frontier_seeds.len(),
        work.input_hit_test.len(),
        work.focus_ime.len(),
        work.accessibility.len(),
        work.render_extraction.len(),
        work.render_removals.len(),
    );
}

/// Puts the text of `row` on a level of its own, spread over the rows after
/// it, under a column-wide cover that comes later: the tree meets the cover
/// first, and paint order the text.
fn raise_text(context: &mut AppContext, document: DocumentId, row: usize) -> StableNodeId {
    let world = context.world();
    let root = world.document_order(document)[0];
    let rows = world.node(root).unwrap().children.clone();
    let text = world.node(rows[row]).unwrap().children[0];
    let cover = *rows.last().unwrap();
    let place = |context: &AppContext, node, z_index| {
        let mut style = context.world().node_style(node).unwrap().clone();
        let layout = std::sync::Arc::make_mut(&mut style.layout);
        layout.position = PositionSpec::Absolute;
        layout.offset_left = Some(LengthSpec::Px(0.0));
        layout.offset_top = Some(LengthSpec::Px(0.0));
        layout.width = Some(LengthSpec::Px(WIDTH));
        layout.height = Some(LengthSpec::Px(HEIGHT));
        layout.z_index = z_index;
        style
    };
    let mut queue = MutationQueue::new();
    queue.set_style(text, place(context, text, Some(1)));
    queue.set_style(cover, place(context, cover, None));
    queue.set_interaction(
        text,
        InteractionState {
            pointer_events: true,
            focusable: false,
        },
    );
    context.commit_mutations(queue).unwrap();
    let nodes = context.world().document_order(document);
    context.resolve_styles(&nodes).unwrap();
    context
        .layout_document(document, LayoutViewport::new(WIDTH, HEIGHT))
        .unwrap();
    context.rebuild_hit_test(document);
    text
}

/// Allocations and hit queries a run of `count` moves along one row costs,
/// after a warm-up.
fn steady_moves(context: &mut AppContext, document: DocumentId, count: usize) -> (u64, u64) {
    let mut input = HeadlessInput::bind(context, document);
    steady_moves_on(&mut input, context, count)
}

fn steady_moves_on(
    input: &mut HeadlessInput,
    context: &mut AppContext,
    count: usize,
) -> (u64, u64) {
    moves(input, context, 0, 48, false);
    let queries = context.world().hit_test_queries();
    let allocations = counted(|| moves(input, context, 48, count, false));
    (allocations, context.world().hit_test_queries() - queries)
}

#[test]
fn steady_pointer_moves_allocate_nothing_and_hit_test_once() {
    let (mut context, document) = column(false);
    assert_eq!(
        steady_moves(&mut context, document, 240),
        (0, 240),
        "uncaptured moves over a column: (allocations, hit queries)"
    );

    let (mut context, document) = column(true);
    assert_eq!(
        steady_moves(&mut context, document, 240),
        (0, 240),
        "uncaptured moves in a scroll viewport: (allocations, hit queries)"
    );

    let (mut context, document) = column(false);
    let raised = raise_text(&mut context, document, 2);
    assert_eq!(
        steady_moves(&mut context, document, 240),
        (0, 240),
        "uncaptured moves over a raised box: (allocations, hit queries)"
    );
    assert_eq!(context.world().pointer_hover(document, 1), Some(raised));

    let (mut context, document) = column(false);
    // Hold the row the pointer rests on, as a press on it would.
    let mut probe = HeadlessInput::bind(&mut context, document);
    let (x, y) = row_center(2);
    probe
        .route(
            &mut context,
            InputPayload::Pointer(PointerInput::mouse(PointerPhase::Move, x, y)),
        )
        .unwrap();
    let held = context
        .world()
        .pointer_hover(document, 1)
        .expect("the pointer rests on a row");
    let mut capture = MutationQueue::new();
    capture.capture_pointer(1, held);
    context.commit_mutations(capture).unwrap();
    assert_eq!(
        context.world().pointer_capture(document, 1),
        Some::<StableNodeId>(held)
    );
    assert_eq!(
        steady_moves_on(&mut probe, &mut context, 240),
        (0, 0),
        "captured moves: (allocations, hit queries)"
    );
}

/// 1000 synthetic moves. Same row: no state and no frame work. Crossing rows
/// changes hover, and that still schedules no frame work.
#[test]
fn a_thousand_pointer_moves_schedule_no_layout_or_scene_extract() {
    let (mut context, document) = column(false);
    let steady = moves_after_warmup(&mut context, document, 1000, false);
    assert!(steady.state.is_empty());
    assert_no_frame_work(&steady);

    let (mut context, document) = column(false);
    let crossing = moves_after_warmup(&mut context, document, 1000, true);
    assert_no_frame_work(&crossing);
}

/// Crossing rows changes hover on every move: hover state, the tooltip,
/// hover card and sidebar bookkeeping all run, and still allocate nothing.
#[test]
fn moves_that_change_hover_allocate_nothing() {
    let (mut context, document) = column(false);
    let mut input = HeadlessInput::bind(&mut context, document);
    moves(&mut input, &mut context, 0, 48, true);
    let hover_changes = context.input_counters().hover_changes;
    let allocations = counted(|| moves(&mut input, &mut context, 48, 240, true));
    assert_eq!(context.input_counters().hover_changes - hover_changes, 240);
    assert_eq!(allocations, 0);
}

/// Static frames and pointer-only frames pay zero focus-navigation or spatial
/// index build work.
#[test]
fn static_frames_and_pointer_moves_do_zero_focus_navigation_work() {
    let (mut context, document) = column(false);
    let mut input = HeadlessInput::bind(&mut context, document);
    moves(&mut input, &mut context, 0, 120, true);
    let _ = context.take_system_work();
    let counters = context.focus_counters();
    assert_eq!(counters.navigation_queries, 0);
    assert_eq!(counters.navigation_candidates_considered, 0);
    assert_eq!(counters.spatial_index_builds, 0);
}

/// A 32x32 (1,024 focusable nodes) grid builds the spatial focus index once
/// and reuses it across directional steps while pruning distant cells.
#[test]
fn thousand_node_grid_reuses_spatial_index_and_prunes_candidates() {
    use std::sync::Arc;

    use nana_ui_core::LayoutStyle;
    use nana_ui_runtime::view::{column, entity_ref, row, with_refs};
    use nana_ui_runtime::{Button, DirectionalFocusScope, FocusDirection};

    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let btn_layout = Arc::new(LayoutStyle {
        width: Some(LengthSpec::Px(32.0)),
        height: Some(LengthSpec::Px(24.0)),
        ..Default::default()
    });
    let (_, origin) = context
        .mount_view_root(document, || {
            let origin = entity_ref::<Button>();
            let mut rows = Vec::with_capacity(32);
            for r in 0..32 {
                let mut cols = Vec::with_capacity(32);
                for c in 0..32 {
                    let mut b = widget(Button::new("x").layout(Arc::clone(&btn_layout)));
                    if r == 0 && c == 0 {
                        b = b.entity_ref(origin);
                    }
                    cols.push(b);
                }
                rows.push(row().gap(4.0).children(cols));
            }
            with_refs(
                column()
                    .gap(4.0)
                    .directional_focus(DirectionalFocusScope::new())
                    .children(rows),
                origin,
            )
        })
        .unwrap();
    let nodes = context.world().document_order(document);
    context.resolve_styles(&nodes).unwrap();
    context.shape_text(&nodes, &mut MeasureTextShaper).unwrap();
    context
        .layout_document(document, LayoutViewport::new(1400.0, 1000.0))
        .unwrap();
    context.rebuild_hit_test(document);

    assert!(context.focus_node(document, origin.stable_id()).unwrap());
    assert!(
        context
            .navigate_directional_focus(document, FocusDirection::Right)
            .unwrap()
    );
    let after_first = context.focus_counters();
    assert_eq!(after_first.spatial_index_builds, 1);
    assert_eq!(after_first.navigation_queries, 1);

    for step in 0..20 {
        let dir = if step % 2 == 0 {
            FocusDirection::Down
        } else {
            FocusDirection::Right
        };
        assert!(context.navigate_directional_focus(document, dir).unwrap());
    }
    let after_all = context.focus_counters();
    assert_eq!(
        after_all.spatial_index_builds, 1,
        "steady directional moves must reuse the spatial focus index without rebuilding"
    );
    assert_eq!(after_all.navigation_queries, 21);
    assert!(
        after_all.navigation_candidates_considered < 21 * 120,
        "spatial grid pruning must avoid scanning all 1024 nodes per step (got {} across 21 queries)",
        after_all.navigation_candidates_considered
    );
}
