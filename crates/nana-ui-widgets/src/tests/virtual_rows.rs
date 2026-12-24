use crate::virtualize_retained::{VirtualListItems, VirtualTableItems, VirtualTreeItems};
use crate::{
    VirtualList, VirtualListLayout, VirtualTable, VirtualTableLayout, VirtualTree,
    VirtualTreeLayout,
};
use nana_ui_input::{InputModifiers, InputPayload, PointerId, WheelInput, WheelUnit};
use nana_ui_runtime::{
    AnimationFrame, AppContext, DocumentId, Entity, FrameworkError, HeadlessInput, LayoutBox, List,
    MutationQueue, ScrollAxes, ScrollOffset, ScrollView, Table, TableCell, TableRow, Text,
};
use std::time::Duration;

#[test]
fn virtual_list_materializes_only_visible_items_and_reuses_overlap() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let list = context.create_component(document, List::new()).unwrap();
    let layout = VirtualListLayout::new(std::iter::repeat_n(20.0, 10_000));
    let mut items = VirtualListItems::<usize, Text>::default();

    let first = VirtualList::materialize_retained_in(
        &mut context,
        list,
        &mut items,
        &layout,
        crate::VirtualViewport {
            offset: [0.0, 0.0],
            extent: [200.0, 100.0],
            overscan: [0.0, 20.0],
        },
        &[],
        |index| index,
        |key| Some(*key),
        |index, _| Text::new(format!("row {index}")),
    )
    .unwrap();
    assert!(first.range.len() < 10);
    assert_eq!(
        context
            .world()
            .node(list.stable_id())
            .unwrap()
            .children
            .len(),
        first.range.len()
    );
    let overlap_key = first.range.end - 1;
    let overlap_entity = items.entity(&overlap_key).unwrap();
    let removed_key = first.range.start;
    let removed_entity = items.entity(&removed_key).unwrap();

    let next = VirtualList::materialize_retained_in(
        &mut context,
        list,
        &mut items,
        &layout,
        crate::VirtualViewport {
            offset: [0.0, 80.0],
            extent: [200.0, 100.0],
            overscan: [0.0, 20.0],
        },
        &[],
        |index| index,
        |key| Some(*key),
        |index, _| Text::new(format!("row {index}")),
    )
    .unwrap();
    assert!(next.range.contains(&overlap_key));
    assert_eq!(items.entity(&overlap_key), Some(overlap_entity));
    assert!(!context.world().contains(removed_entity.stable_id()));
    assert_eq!(items.mounted_keys(), next.range.clone().collect::<Vec<_>>());
    let generation = context.world().generation();

    VirtualList::materialize_retained_in(
        &mut context,
        list,
        &mut items,
        &layout,
        crate::VirtualViewport {
            offset: [0.0, 80.0],
            extent: [200.0, 100.0],
            overscan: [0.0, 20.0],
        },
        &[],
        |index| index,
        |key| Some(*key),
        |index, _| Text::new(format!("row {index}")),
    )
    .unwrap();
    assert_eq!(context.world().generation(), generation);
}

#[test]
fn virtual_list_rejects_foreign_item_ownership_without_mutating() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let list = context.create_component(document, List::new()).unwrap();
    let other_list = context.create_component(document, List::new()).unwrap();
    let layout = VirtualListLayout::new(std::iter::repeat_n(20.0, 100));
    let mut items = VirtualListItems::<usize, Text>::default();

    let first = VirtualList::materialize_retained_in(
        &mut context,
        list,
        &mut items,
        &layout,
        crate::VirtualViewport {
            offset: [0.0, 0.0],
            extent: [200.0, 100.0],
            overscan: [0.0, 0.0],
        },
        &[],
        |index| index,
        |key| Some(*key),
        |index, _| Text::new(format!("row {index}")),
    )
    .unwrap();
    let moved = items.entity(&first.range.start).unwrap();
    context.append_child(other_list, moved).unwrap();
    let generation = context.world().generation();

    assert_eq!(
        VirtualList::materialize_retained_in(
            &mut context,
            list,
            &mut items,
            &layout,
            crate::VirtualViewport {
                offset: [0.0, 200.0],
                extent: [200.0, 100.0],
                overscan: [0.0, 0.0],
            },
            &[],
            |index| index,
            |key| Some(*key),
            |index, _| Text::new(format!("row {index}")),
        ),
        Err(FrameworkError::InvalidVirtualization)
    );
    assert_eq!(context.world().generation(), generation);
    assert_eq!(
        context.world().node(moved.stable_id()).unwrap().parent,
        Some(other_list.stable_id())
    );
    assert!(context.world().contains(moved.stable_id()));
}

#[test]
fn virtual_table_materializes_a_bounded_grid_and_reuses_both_axes() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let table = context.create_component(document, Table::new()).unwrap();
    let layout = VirtualTableLayout::new(
        std::iter::repeat_n(20.0, 10_000),
        (0..100).map(|index| crate::TableColumn::new(index.to_string(), 80.0)),
    );
    let mut items = VirtualTableItems::<usize, usize>::default();

    let first = VirtualTable::materialize_retained_in(
        &mut context,
        table,
        &mut items,
        &layout,
        crate::VirtualViewport {
            offset: [0.0, 0.0],
            extent: [160.0, 100.0],
            overscan: [0.0, 20.0],
        },
        [0, 0],
        &[],
        |index| index,
        |key| Some(*key),
        |index| index,
        |key| Some(*key),
        |_index, _| TableRow::new(),
        |row, _, column, _| TableCell::new(format!("{row}:{column}")),
    )
    .unwrap();
    assert!(first.rows.range.len() < 10);
    assert!(first.columns.range.len() < 5);
    let overlap_row = first.rows.range.end - 1;
    let overlap_column = first.columns.range.end - 1;
    let overlap_row_entity = items.row_entity(&overlap_row).unwrap();
    let overlap_cell_entity = items.cell_entity(&overlap_row, &overlap_column).unwrap();
    let removed_row = first.rows.range.start;
    let removed_cell = items
        .cell_entity(&removed_row, &first.columns.range.start)
        .unwrap();

    let next = VirtualTable::materialize_retained_in(
        &mut context,
        table,
        &mut items,
        &layout,
        crate::VirtualViewport {
            offset: [80.0, 40.0],
            extent: [160.0, 100.0],
            overscan: [0.0, 20.0],
        },
        [0, 0],
        &[],
        |index| index,
        |key| Some(*key),
        |index| index,
        |key| Some(*key),
        |_index, _| TableRow::new(),
        |row, _, column, _| TableCell::new(format!("{row}:{column}")),
    )
    .unwrap();
    assert_eq!(items.row_entity(&overlap_row), Some(overlap_row_entity));
    assert_eq!(
        items.cell_entity(&overlap_row, &overlap_column),
        Some(overlap_cell_entity)
    );
    assert!(!context.world().contains(removed_cell.stable_id()));
    assert_eq!(
        items.mounted_rows(),
        next.rows.range.clone().collect::<Vec<_>>()
    );
    assert_eq!(
        items.mounted_columns(),
        next.columns.range.clone().collect::<Vec<_>>()
    );
    let retained_cells = next.rows.range.len() * next.columns.range.len();
    assert_eq!(
        next.rows
            .range
            .clone()
            .map(|row| context
                .world()
                .node(items.row_entity(&row).unwrap().stable_id())
                .unwrap()
                .children
                .len())
            .sum::<usize>(),
        retained_cells
    );
    let generation = context.world().generation();
    VirtualTable::materialize_retained_in(
        &mut context,
        table,
        &mut items,
        &layout,
        crate::VirtualViewport {
            offset: [80.0, 40.0],
            extent: [160.0, 100.0],
            overscan: [0.0, 20.0],
        },
        [0, 0],
        &[],
        |index| index,
        |key| Some(*key),
        |index| index,
        |key| Some(*key),
        |_index, _| TableRow::new(),
        |row, _, column, _| TableCell::new(format!("{row}:{column}")),
    )
    .unwrap();
    assert_eq!(context.world().generation(), generation);
}

#[test]
fn virtual_table_rejects_foreign_row_ownership_without_mutating() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let table = context.create_component(document, Table::new()).unwrap();
    let other_table = context.create_component(document, Table::new()).unwrap();
    let layout = VirtualTableLayout::new(
        std::iter::repeat_n(20.0, 100),
        (0..10).map(|index| crate::TableColumn::new(index.to_string(), 80.0)),
    );
    let mut items = VirtualTableItems::<usize, usize>::default();
    let window = VirtualTable::materialize_retained_in(
        &mut context,
        table,
        &mut items,
        &layout,
        crate::VirtualViewport {
            offset: [0.0, 0.0],
            extent: [160.0, 100.0],
            overscan: [0.0, 0.0],
        },
        [0, 0],
        &[],
        |index| index,
        |key| Some(*key),
        |index| index,
        |key| Some(*key),
        |_index, _| TableRow::new(),
        |row, _, column, _| TableCell::new(format!("{row}:{column}")),
    )
    .unwrap();
    let moved = items.row_entity(&window.rows.range.start).unwrap();
    context.append_child(other_table, moved).unwrap();
    let generation = context.world().generation();

    assert_eq!(
        VirtualTable::materialize_retained_in(
            &mut context,
            table,
            &mut items,
            &layout,
            crate::VirtualViewport {
                offset: [0.0, 200.0],
                extent: [160.0, 100.0],
                overscan: [0.0, 0.0],
            },
            [0, 0],
            &[],
            |index| index,
            |key| Some(*key),
            |index| index,
            |key| Some(*key),
            |_index, _| TableRow::new(),
            |row, _, column, _| TableCell::new(format!("{row}:{column}")),
        ),
        Err(FrameworkError::InvalidVirtualization)
    );
    assert_eq!(context.world().generation(), generation);
    assert_eq!(
        context.world().node(moved.stable_id()).unwrap().parent,
        Some(other_table.stable_id())
    );
}

#[test]
fn virtual_tree_materializes_only_visible_rows_and_reuses_overlap_on_scroll_and_expand() {
    const ROW: f32 = 20.0;
    const VIEWPORT: f32 = 100.0;
    const OVERSCAN: f32 = 20.0;
    let cap = VirtualListLayout::uniform_window_item_cap(VIEWPORT, OVERSCAN, ROW);
    assert!(cap < 10_000);

    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let tree = context.create_component(document, List::new()).unwrap();
    let mut keys = (0..10_000).collect::<Vec<_>>();
    let mut layout = VirtualTreeLayout::uniform(ROW, std::iter::repeat_n(0, keys.len()));
    let mut items = VirtualTreeItems::<usize, Text>::default();
    let key_index = |keys: &[usize], target: &usize| keys.iter().position(|key| key == target);

    let first = VirtualTree::materialize_retained_in(
        &mut context,
        tree,
        &mut items,
        &layout,
        crate::VirtualViewport {
            offset: [0.0, 0.0],
            extent: [200.0, VIEWPORT],
            overscan: [0.0, OVERSCAN],
        },
        &[],
        |index| keys[index],
        |key| key_index(&keys, key),
        |index, _| Text::new(format!("row {index}")),
    )
    .unwrap();
    assert!(first.range.len() <= cap);
    assert_eq!(
        context
            .world()
            .node(tree.stable_id())
            .unwrap()
            .children
            .len(),
        first.range.len()
    );
    let overlap_key = keys[first.range.end - 1];
    let overlap_entity = items.entity(&overlap_key).unwrap();
    let removed_key = keys[first.range.start];
    let removed_entity = items.entity(&removed_key).unwrap();

    let next = VirtualTree::materialize_retained_in(
        &mut context,
        tree,
        &mut items,
        &layout,
        crate::VirtualViewport {
            offset: [0.0, 80.0],
            extent: [200.0, VIEWPORT],
            overscan: [0.0, OVERSCAN],
        },
        &[],
        |index| keys[index],
        |key| key_index(&keys, key),
        |index, _| Text::new(format!("row {index}")),
    )
    .unwrap();
    assert!(next.range.len() <= cap);
    assert!(items.mounted_keys().contains(&overlap_key));
    assert_eq!(items.entity(&overlap_key), Some(overlap_entity));
    assert!(!context.world().contains(removed_entity.stable_id()));
    assert_eq!(
        items.mounted_keys(),
        next.range
            .clone()
            .map(|index| keys[index])
            .collect::<Vec<_>>()
    );

    let parent = keys.iter().position(|key| *key == overlap_key).unwrap();
    let child_keys = [1_000_000usize, 1_000_001];
    assert!(layout.expand(
        parent,
        child_keys.map(|_| crate::VirtualTreeRow {
            extent: ROW,
            descendant_count: 0,
        })
    ));
    keys.splice(parent + 1..parent + 1, child_keys);
    let expanded = VirtualTree::materialize_retained_in(
        &mut context,
        tree,
        &mut items,
        &layout,
        crate::VirtualViewport {
            offset: [0.0, 80.0],
            extent: [200.0, VIEWPORT],
            overscan: [0.0, OVERSCAN],
        },
        &[],
        |index| keys[index],
        |key| key_index(&keys, key),
        |index, _| Text::new(format!("row {index}")),
    )
    .unwrap();
    assert!(expanded.range.len() <= cap);
    assert_eq!(items.entity(&overlap_key), Some(overlap_entity));
    assert!(
        context
            .world()
            .node(tree.stable_id())
            .unwrap()
            .children
            .len()
            <= cap
    );
    assert!(items.entity(&child_keys[0]).is_some());
    let generation = context.world().generation();
    VirtualTree::materialize_retained_in(
        &mut context,
        tree,
        &mut items,
        &layout,
        crate::VirtualViewport {
            offset: [0.0, 80.0],
            extent: [200.0, VIEWPORT],
            overscan: [0.0, OVERSCAN],
        },
        &[],
        |index| keys[index],
        |key| key_index(&keys, key),
        |index, _| Text::new(format!("row {index}")),
    )
    .unwrap();
    assert_eq!(context.world().generation(), generation);
}

#[test]
fn virtual_tree_expand_keeps_live_children_below_geometric_cap() {
    const ROW: f32 = 20.0;
    const VIEWPORT: f32 = 100.0;
    const OVERSCAN: f32 = 20.0;
    const DESCENDANTS: usize = 10_000;
    let cap = VirtualListLayout::uniform_window_item_cap(VIEWPORT, OVERSCAN, ROW);
    assert!(cap < DESCENDANTS);

    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let tree = context.create_component(document, List::new()).unwrap();
    let mut keys = vec![0usize, 1, 2];
    let mut layout = VirtualTreeLayout::uniform(ROW, [0, 0, 0]);
    let mut items = VirtualTreeItems::<usize, Text>::default();
    let key_index = |keys: &[usize], target: &usize| keys.iter().position(|key| key == target);

    VirtualTree::materialize_retained_in(
        &mut context,
        tree,
        &mut items,
        &layout,
        crate::VirtualViewport {
            offset: [0.0, 0.0],
            extent: [200.0, VIEWPORT],
            overscan: [0.0, OVERSCAN],
        },
        &[],
        |index| keys[index],
        |key| key_index(&keys, key),
        |index, _| Text::new(format!("row {index}")),
    )
    .unwrap();

    let child_keys = (1_000_000..1_000_000 + DESCENDANTS).collect::<Vec<_>>();
    assert!(layout.expand(
        0,
        child_keys.iter().map(|_| crate::VirtualTreeRow {
            extent: ROW,
            descendant_count: 0,
        })
    ));
    keys.splice(1..1, child_keys);
    let descendant_count = layout
        .descendant_count(0)
        .expect("expanded parent keeps a descendant count");
    assert_eq!(descendant_count, DESCENDANTS);

    VirtualTree::materialize_retained_in(
        &mut context,
        tree,
        &mut items,
        &layout,
        crate::VirtualViewport {
            offset: [0.0, 0.0],
            extent: [200.0, VIEWPORT],
            overscan: [0.0, OVERSCAN],
        },
        &[],
        |index| keys[index],
        |key| key_index(&keys, key),
        |index, _| Text::new(format!("row {index}")),
    )
    .unwrap();
    let live = context
        .world()
        .node(tree.stable_id())
        .unwrap()
        .children
        .len();
    assert!(
        live <= cap,
        "live List children {live} exceed geometric cap {cap}"
    );
    assert!(
        live < descendant_count,
        "live List children {live} mounted every expanded descendant ({descendant_count})"
    );
}

fn doc() -> DocumentId {
    DocumentId::new(1).unwrap()
}

fn offset(cx: &AppContext, scroll: Entity<ScrollView>) -> ScrollOffset {
    cx.world().scroll_offset(scroll.stable_id()).unwrap()
}

fn wheel(cx: &mut AppContext, input: &mut HeadlessInput, unit: WheelUnit, x: f32, y: f32) -> bool {
    input
        .route(
            cx,
            InputPayload::Wheel(WheelInput {
                pointer_id: PointerId(1),
                x: 10.0,
                y: 10.0,
                delta_x: x,
                delta_y: y,
                unit,
                modifiers: InputModifiers::default(),
            }),
        )
        .unwrap()
        .handled
}

fn fixture() -> (AppContext, Entity<ScrollView>, HeadlessInput) {
    let mut cx = crate::tests::context();
    let scroll = cx
        .create_component(
            doc(),
            ScrollView::new(ScrollAxes::Both).scrollbars(nana_ui_core::ScrollbarVisibility::Hidden),
        )
        .unwrap();
    let tail = cx.create_component(doc(), Text::new("tail")).unwrap();
    cx.append_child(scroll, tail).unwrap();
    let mut q = MutationQueue::new();
    q.write_layout(
        scroll.stable_id(),
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        },
    );
    q.write_layout(
        tail.stable_id(),
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 1000.0,
            height: 1000.0,
        },
    );
    cx.commit_mutations(q).unwrap();
    cx.take_system_work();
    cx.rebuild_hit_test(doc());
    let input = HeadlessInput::bind(&mut cx, doc());
    (cx, scroll, input)
}

fn advance(cx: &mut AppContext, millis: u64) -> AnimationFrame {
    cx.advance_animations(Duration::from_millis(millis))
}

#[test]
fn virtual_list_windows_follow_each_sample_instead_of_the_pending_destination() {
    let (mut cx, scroll, mut input) = fixture();
    let list = cx.create_component(doc(), List::new()).unwrap();
    cx.append_child(scroll, list).unwrap();
    let layout = crate::VirtualListLayout::new(std::iter::repeat_n(20.0, 100));
    let mut items = crate::virtualize_retained::VirtualListItems::<usize, Text>::default();
    wheel(&mut cx, &mut input, WheelUnit::Lines, 0.0, -2.0);
    for time in [30, 90, 180] {
        advance(&mut cx, time);
        let actual = offset(&cx, scroll).y;
        let expected = layout.window(actual, 100.0, 0.0);
        let window = VirtualList::sync_retained_in(
            &mut cx,
            scroll,
            list,
            &mut items,
            &layout,
            0.0,
            0,
            &[],
            |index| index,
            |key| Some(*key),
            |index, _| Text::new(format!("row {index}")),
        )
        .unwrap();
        assert_eq!(window.range, expected.range);
        assert_eq!(items.mounted_keys().first(), Some(&window.range.start));
    }
    assert_eq!(cx.next_animation_deadline(), None);
}
