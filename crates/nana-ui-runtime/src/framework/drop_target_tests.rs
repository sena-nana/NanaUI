//! Where a drop lands: through scrolling and transforms, inside clips, and in
//! paint order.

use std::sync::Arc;

use nana_ui_core::{
    DataTransfer, DropAccepts, DropEffect, DropEffects, DropKind, LayoutStyle, LengthSpec,
    OverflowSpec, PaintTransform, PositionSpec,
};

use crate::{
    AppContext, DocumentId, DropZoneRegistry, Entity, LayoutViewport, MutationQueue, NodeStyle,
    ScrollOffset, StableNodeId, Stack,
};

const KIND: &str = "card";

fn document() -> DocumentId {
    DocumentId::new(1).unwrap()
}

fn sized(width: f32, height: f32, edit: impl FnOnce(&mut LayoutStyle)) -> Stack {
    let mut layout = LayoutStyle {
        width: Some(LengthSpec::Px(width)),
        height: Some(LengthSpec::Px(height)),
        flex_shrink: Some(0.0),
        ..Default::default()
    };
    edit(&mut layout);
    Stack::column(0.0).style(NodeStyle {
        layout: Arc::new(layout),
        ..Default::default()
    })
}

fn child(cx: &mut AppContext, parent: Entity<Stack>, stack: Stack) -> Entity<Stack> {
    let entity = cx.create_component(document(), stack).unwrap();
    cx.append_child(parent, entity).unwrap();
    entity
}

fn layout(cx: &mut AppContext) {
    cx.layout_document(document(), LayoutViewport::new(400.0, 300.0))
        .unwrap();
}

fn accept(cx: &mut AppContext, target: Entity<Stack>) {
    cx.set_drop_target(target, DropAccepts::custom(KIND).effect(DropEffect::Move))
        .unwrap();
}

/// What both ways of asking answer, which have to agree.
fn target_at(cx: &AppContext, x: f32, y: f32) -> Option<StableNodeId> {
    let kind = DropKind::custom(KIND);
    let by_kind = cx.drop_target_at(document(), x, y, &kind);
    let by_transfer = cx.drop_target_for_transfer(
        document(),
        x,
        y,
        &kind,
        &DataTransfer::internal(),
        DropEffects::ALL,
        None,
    );
    assert_eq!(by_kind, by_transfer, "at {x}, {y}");
    by_kind.map(|(id, _)| id)
}

/// A 200x100 list at the window's corner holding four 60 px rows, the root
/// around it a target too.
struct List {
    cx: AppContext,
    root: Entity<Stack>,
    scroller: Entity<Stack>,
    rows: Vec<Entity<Stack>>,
}

fn list() -> List {
    let mut cx = AppContext::new();
    let root = cx
        .create_component(document(), sized(400.0, 300.0, |_| {}))
        .unwrap();
    let scroller = child(
        &mut cx,
        root,
        sized(200.0, 100.0, |layout| {
            layout.overflow_y = OverflowSpec::Scroll;
        }),
    );
    let rows: Vec<_> = (0..4)
        .map(|_| child(&mut cx, scroller, sized(200.0, 60.0, |_| {})))
        .collect();
    layout(&mut cx);
    for &row in &rows {
        accept(&mut cx, row);
    }
    List {
        cx,
        root,
        scroller,
        rows,
    }
}

fn scroll(list: &mut List, y: f32) {
    let mut queue = MutationQueue::new();
    queue.set_scroll_offset(list.scroller.stable_id(), ScrollOffset { x: 0.0, y });
    list.cx.commit_mutations(queue).unwrap();
    layout(&mut list.cx);
}

#[test]
fn a_drop_lands_on_the_row_scrolled_under_the_pointer() {
    let mut list = list();
    assert_eq!(
        target_at(&list.cx, 10.0, 10.0),
        Some(list.rows[0].stable_id())
    );
    scroll(&mut list, 120.0);
    assert_eq!(
        target_at(&list.cx, 10.0, 10.0),
        Some(list.rows[2].stable_id())
    );
    assert_eq!(
        target_at(&list.cx, 10.0, 70.0),
        Some(list.rows[3].stable_id())
    );
}

#[test]
fn a_row_the_list_clips_off_is_no_target() {
    let mut list = list();
    // The second row's box runs on to y 120, the list ends at 100.
    assert_eq!(
        target_at(&list.cx, 10.0, 95.0),
        Some(list.rows[1].stable_id())
    );
    assert_eq!(target_at(&list.cx, 10.0, 110.0), None);
    let root = list.root;
    accept(&mut list.cx, root);
    assert_eq!(target_at(&list.cx, 10.0, 110.0), Some(root.stable_id()));
}

#[test]
fn a_drop_lands_where_a_transform_shows_the_target() {
    let mut cx = AppContext::new();
    let root = cx
        .create_component(document(), sized(400.0, 300.0, |_| {}))
        .unwrap();
    let moved = child(
        &mut cx,
        root,
        sized(100.0, 50.0, |layout| {
            layout.transforms.transform = Some(PaintTransform {
                e: 200.0,
                f: 100.0,
                ..PaintTransform::default()
            });
        }),
    );
    let inner = child(&mut cx, moved, sized(40.0, 20.0, |_| {}));
    layout(&mut cx);
    accept(&mut cx, moved);
    accept(&mut cx, inner);
    assert_eq!(target_at(&cx, 10.0, 10.0), None);
    assert_eq!(target_at(&cx, 210.0, 110.0), Some(inner.stable_id()));
    assert_eq!(target_at(&cx, 290.0, 140.0), Some(moved.stable_id()));
}

#[test]
fn what_is_painted_over_a_target_covers_it_unless_the_pointer_passes_through() {
    let mut list = list();
    let root = list.root;
    let cover = child(
        &mut list.cx,
        root,
        sized(400.0, 300.0, |layout| {
            layout.position = PositionSpec::Fixed;
            layout.offset_left = Some(LengthSpec::Px(0.0));
            layout.offset_top = Some(LengthSpec::Px(0.0));
            layout.z_index = Some(10);
        }),
    );
    layout(&mut list.cx);
    assert_eq!(
        target_at(&list.cx, 10.0, 10.0),
        Some(list.rows[0].stable_id()),
        "a layer that takes no pointer covers nothing"
    );

    let mut queue = MutationQueue::new();
    queue.set_interaction(
        cover.stable_id(),
        crate::InteractionState {
            pointer_events: true,
            ..Default::default()
        },
    );
    list.cx.commit_mutations(queue).unwrap();
    layout(&mut list.cx);
    assert_eq!(target_at(&list.cx, 10.0, 10.0), None);

    // The layer's own target is the front one, though the rows lie deeper.
    accept(&mut list.cx, cover);
    assert_eq!(target_at(&list.cx, 10.0, 10.0), Some(cover.stable_id()));
}

#[test]
fn node_zones_follow_scrolling_and_leave_with_the_clip() {
    use std::time::Duration;

    let mut list = list();
    let mut zones = DropZoneRegistry::default();
    for (at, row) in list.rows.iter().enumerate() {
        zones.register_node(at, row.stable_id(), 0);
    }
    zones.sync_node_bounds(list.cx.world());
    assert_eq!(
        zones.update_pointer((10.0, 10.0), Duration::ZERO).active,
        Some(0)
    );
    assert_eq!(
        zones.update_pointer((10.0, 110.0), Duration::ZERO).active,
        None,
        "past the list's edge"
    );
    scroll(&mut list, 120.0);
    zones.sync_node_bounds(list.cx.world());
    assert_eq!(
        zones.update_pointer((10.0, 10.0), Duration::ZERO).active,
        Some(2)
    );
    scroll(&mut list, 0.0);
    zones.sync_node_bounds(list.cx.world());
    assert_eq!(
        zones.update_pointer((10.0, 10.0), Duration::ZERO).active,
        Some(0),
        "a row scrolled away keeps its zone"
    );
}

#[test]
fn a_layout_outside_a_frame_builds_the_hit_index_when_a_point_is_asked_about() {
    let List {
        mut cx,
        scroller,
        rows,
        ..
    } = list();
    let built = |cx: &AppContext| cx.world().holds_hit_index(document());
    assert!(!built(&cx), "nobody asked yet");
    assert_eq!(target_at(&cx, 10.0, 10.0), Some(rows[0].stable_id()));
    assert!(built(&cx));

    // A change needs no rebuild by hand.
    let mut queue = MutationQueue::new();
    queue.set_scroll_offset(scroller.stable_id(), ScrollOffset { x: 0.0, y: 60.0 });
    cx.commit_mutations(queue).unwrap();
    assert!(!built(&cx));
    assert_eq!(target_at(&cx, 10.0, 10.0), Some(rows[1].stable_id()));

    // An index the caller builds is kept, and the scroll it already holds is
    // not applied to it twice.
    layout(&mut cx);
    cx.rebuild_hit_test(document());
    assert!(built(&cx));
    assert_eq!(target_at(&cx, 10.0, 10.0), Some(rows[1].stable_id()));
}
