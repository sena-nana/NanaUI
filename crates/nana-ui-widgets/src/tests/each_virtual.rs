use crate::VirtualAlignment;
use crate::view::{VirtualItem, each_virtual, virtual_list_ref};
use nana_ui_runtime::view::*;
use nana_ui_runtime::view::{
    IntoView, column, computed, dynamic, node_ref, on_cleanup, reactive_stats, scroll_context,
    signal, store, teleport, text, watch_effect, when, widget,
};
use nana_ui_runtime::{
    AppContext, DocumentId, Entity, LayoutViewport, LengthSpec, ScrollAxes, ScrollView,
    StableNodeId, Stack, Text,
};

fn setup() -> (AppContext, DocumentId, StableNodeId) {
    let mut cx = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let parent = cx.create_component(document, Stack::column(0.0)).unwrap();
    (cx, document, parent.stable_id())
}

fn node<C: nana_ui_runtime::ComponentView>(
    cx: &AppContext,
    root: StableNodeId,
    path: &str,
) -> Entity<C> {
    let id = cx
        .resolve_assembly_path(root, path)
        .unwrap_or_else(|| panic!("no node at {path}"));
    Entity::from_stable_id(id)
}

fn text_of(cx: &AppContext, entity: Entity<Text>) -> String {
    cx.read(entity, |text| text.value.clone()).unwrap()
}

fn children(cx: &AppContext, id: StableNodeId) -> Vec<StableNodeId> {
    cx.world().node(id).unwrap().children.to_vec()
}

#[derive(Clone)]
struct VirtualRow {
    id: u32,
    title: String,
}

/// Rows built under the list, in order.
fn virtual_rows(cx: &AppContext, scroll: StableNodeId) -> Vec<String> {
    let list = children(cx, scroll)[0];
    children(cx, list)
        .into_iter()
        .map(|slot| {
            // placement container → row slot → the row's text
            let row_slot = children(cx, slot)[0];
            let text = children(cx, row_slot)[0];
            text_of(cx, Entity::from_stable_id(text))
        })
        .collect()
}

#[test]
fn each_virtual_builds_only_the_rows_in_view() {
    let (mut cx, document, parent) = setup();
    let items_flag = std::cell::Cell::new(None);
    let before = reactive_stats();
    let view = cx
        .mount_view(parent, || {
            let items = signal(
                (0..10_000)
                    .map(|id| VirtualRow {
                        id,
                        title: format!("行 {id}"),
                    })
                    .collect::<Vec<_>>(),
            );
            items_flag.set(Some(items));
            each_virtual(items, |row| row.id, 20.0, |row| text(row.title))
                .overscan(0.0)
                .height(200.0)
        })
        .unwrap();
    let scroll = view.roots()[0];
    let viewport = LayoutViewport::new(320.0, 600.0);
    // The first layout announces the viewport; the window follows it.
    cx.layout_document(document, viewport).unwrap();
    cx.flush_reactive().unwrap();
    let rows = virtual_rows(&cx, scroll);
    assert_eq!(rows.first().map(String::as_str), Some("行 0"));
    assert!(
        (10..=12).contains(&rows.len()),
        "a 200 px viewport of 20 px rows: {} rows",
        rows.len()
    );
    assert!(
        reactive_stats().scopes - before.scopes < 20,
        "only built rows own scopes"
    );

    cx.layout_document(document, viewport).unwrap();
    cx.scroll_to(
        Entity::from_stable_id(scroll),
        nana_ui_runtime::ScrollOffset { x: 0.0, y: 2_000.0 },
    )
    .unwrap();
    cx.flush_reactive().unwrap();
    let rows = virtual_rows(&cx, scroll);
    assert!(rows.contains(&"行 100".to_owned()), "{rows:?}");
    assert!(
        !rows.contains(&"行 0".to_owned()),
        "scrolled away: {rows:?}"
    );

    // A data change moves the window's rows with it.
    items_flag.get().unwrap().update(|items| {
        items.retain(|row| row.id % 2 == 0);
    });
    cx.flush_reactive().unwrap();
    let rows = virtual_rows(&cx, scroll);
    assert!(
        rows.iter()
            .all(|row| { row.trim_start_matches("行 ").parse::<u32>().unwrap() % 2 == 0 }),
        "{rows:?}"
    );
}

#[test]
fn a_measured_virtual_list_places_rows_at_their_laid_out_heights() {
    let (mut cx, document, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            let items = signal(
                (0..1_000)
                    .map(|id| VirtualRow {
                        id,
                        title: format!("行 {id}"),
                    })
                    .collect::<Vec<_>>(),
            );
            // Rows are 40 px; 20 is only the estimate.
            each_virtual(
                items,
                |row| row.id,
                20.0,
                |row| {
                    widget(
                        Stack::column(0.0).with_layout(|l| l.height = Some(LengthSpec::Px(40.0))),
                    )
                    .children(text(row.title))
                },
            )
            .measured()
            .overscan(0.0)
            .height(200.0)
        })
        .unwrap();
    let scroll = view.roots()[0];
    let viewport = LayoutViewport::new(320.0, 600.0);
    let list = |cx: &AppContext| children(cx, children(cx, scroll)[0]).len();
    // Layout announces the viewport; the estimate fills it with ten rows.
    cx.layout_document(document, viewport).unwrap();
    cx.flush_reactive().unwrap();
    assert!(
        (10..=12).contains(&list(&cx)),
        "{} rows by estimate",
        list(&cx)
    );
    // The next layout measures them at 40 px: half as many fill it.
    for _ in 0..3 {
        cx.layout_document(document, viewport).unwrap();
        cx.flush_reactive().unwrap();
    }
    assert!(
        (5..=7).contains(&list(&cx)),
        "{} rows once measured",
        list(&cx)
    );
}

/// Heights known per item put every row at its place before it is built, so
/// scrolling to a row's offset lands on it; an unusable estimate falls back
/// to the shared one.
#[test]
fn a_virtual_list_places_unbuilt_rows_by_their_own_estimates() {
    let height = |id: u32| 20.0 + (id % 3) as f32 * 30.0;
    let (mut cx, document, parent) = setup();
    let rows = virtual_list_ref::<u32>();
    let handle = rows.clone();
    let view = cx
        .mount_view(parent, move || {
            each_virtual(
                signal((0..1_000).collect::<Vec<u32>>()),
                |id| *id,
                25.0,
                move |id| {
                    widget(Stack::column(0.0).with_layout(move |layout| {
                        layout.height =
                            Some(LengthSpec::Px(if id == 999 { 25.0 } else { height(id) }));
                    }))
                    .children(text(format!("行 {id}")))
                },
            )
            .measured()
            .row_estimate(move |id| if *id == 999 { f32::NAN } else { height(*id) })
            .list_ref(handle)
            .height(200.0)
        })
        .unwrap();
    let scroll = Entity::<ScrollView>::from_stable_id(view.roots()[0]);
    let settle = |cx: &mut AppContext| {
        for _ in 0..3 {
            cx.layout_document(document, LayoutViewport::new(320.0, 600.0))
                .unwrap();
            cx.flush_reactive().unwrap();
        }
    };
    settle(&mut cx);
    let before = (0..500).map(height).sum::<f32>();
    assert_eq!(rows.item(&500).unwrap().offset, before);
    assert_eq!(rows.item(&999).unwrap().extent, 25.0);

    cx.scroll_to(scroll, nana_ui_runtime::ScrollOffset { x: 0.0, y: before })
        .unwrap();
    settle(&mut cx);
    assert_eq!(rows.first_visible().map(|(key, _)| key), Some(500));
}

#[derive(Clone, PartialEq, Debug)]
struct Task {
    id: u64,
    title: String,
    done: bool,
}

#[derive(Clone)]
struct Board {
    tasks: Vec<Task>,
}

/// What `#[derive(Store)]` writes for `Task` and `Board`.
trait TaskFields: StorePath<Value = Task> {
    fn title(self) -> Subfield<Self, String> {
        Subfield::__new(self, 1, |task| &task.title, |task| &mut task.title)
    }
    fn done(self) -> Subfield<Self, bool> {
        Subfield::__new(self, 2, |task| &task.done, |task| &mut task.done)
    }
}
impl<P: StorePath<Value = Task>> TaskFields for P {}

trait BoardFields: StorePath<Value = Board> {
    fn tasks(self) -> Subfield<Self, Vec<Task>> {
        Subfield::__new(self, 0, |board| &board.tasks, |board| &mut board.tasks)
    }
}
impl<P: StorePath<Value = Board>> BoardFields for P {}

fn task(id: u64) -> Task {
    Task {
        id,
        title: format!("任务 {id}"),
        done: false,
    }
}

/// Every text under `id`, in document order.
fn texts_under(cx: &AppContext, id: StableNodeId) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(text) = cx.world().text(id).filter(|text| !text.is_empty()) {
        out.push(text.to_owned());
    }
    for child in children(cx, id) {
        out.extend(texts_under(cx, child));
    }
    out
}

fn virtual_items(n: u32) -> Vec<VirtualRow> {
    (0..n)
        .map(|id| VirtualRow {
            id,
            title: format!("行 {id}"),
        })
        .collect()
}

fn settle(cx: &mut AppContext, document: DocumentId, viewport: LayoutViewport) {
    for _ in 0..4 {
        cx.layout_document(document, viewport).unwrap();
        cx.flush_reactive().unwrap();
    }
}

#[test]
fn a_virtual_list_within_a_page_builds_the_rows_the_page_shows() {
    let (mut cx, document, parent) = setup();
    let header_shown = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let page = node_ref();
            let header = signal(true);
            header_shown.set(Some(header));
            widget(
                nana_ui_runtime::ScrollView::new(nana_ui_runtime::ScrollAxes::Vertical)
                    .with_layout(|l| {
                        l.height = Some(LengthSpec::Px(300.0));
                    }),
            )
            .node_ref(page)
            .children(
                column().key("content").children((
                    widget(
                        Stack::column(0.0).with_layout(|l| l.height = Some(LengthSpec::Px(500.0))),
                    )
                    .visible(header),
                    each_virtual(
                        signal(virtual_items(10_000)),
                        |row| row.id,
                        20.0,
                        |row| text(row.title),
                    )
                    .within(page)
                    .overscan(0.0)
                    .key("rows"),
                )),
            )
        })
        .unwrap();
    let page = view.roots()[0];
    let viewport = LayoutViewport::new(320.0, 600.0);
    settle(&mut cx, document, viewport);
    let list = cx.resolve_assembly_path(page, "content/rows").unwrap();
    assert_eq!(
        cx.world().node(list).unwrap().parent,
        cx.resolve_assembly_path(page, "content"),
        "the list sits in the page's content, not in a scroll area of its own"
    );
    // Below the page's viewport: nothing past the list's first row.
    assert!(
        texts_under(&cx, list).len() <= 1,
        "{:?}",
        texts_under(&cx, list)
    );

    // 600 px down, the list's first 100 px are above the viewport.
    cx.scroll_to(
        Entity::from_stable_id(page),
        nana_ui_runtime::ScrollOffset { x: 0.0, y: 600.0 },
    )
    .unwrap();
    settle(&mut cx, document, viewport);
    let rows = texts_under(&cx, list);
    assert_eq!(rows.first().map(String::as_str), Some("行 5"), "{rows:?}");
    assert!((15..=16).contains(&rows.len()), "{rows:?}");

    // Content above the list goes away with no scroll event: the window
    // follows where the list now sits.
    header_shown.get().unwrap().set(false);
    settle(&mut cx, document, viewport);
    let rows = texts_under(&cx, list);
    assert_eq!(rows.first().map(String::as_str), Some("行 30"), "{rows:?}");
}

#[test]
fn a_virtual_grid_fits_columns_to_its_width() {
    let (mut cx, document, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            each_virtual(
                signal(virtual_items(100)),
                |row| row.id,
                50.0,
                |row| text(row.title),
            )
            .grid(100.0, 10.0)
            .overscan(0.0)
            .height(200.0)
        })
        .unwrap();
    let scroll = view.roots()[0];
    let list = children(&cx, scroll)[0];
    let columns_at = |cx: &mut AppContext, width: f32| {
        settle(cx, document, LayoutViewport::new(width, 600.0));
        let list_width = cx.world().layout_box(list).unwrap().width;
        let expected = (((list_width + 10.0) / 110.0).floor() as usize).max(1);
        let rows = children(cx, list);
        (expected, rows.len(), texts_under(cx, rows[0]))
    };

    let (columns, rows, first) = columns_at(&mut cx, 360.0);
    assert!(columns >= 3, "{columns} columns in 360 px");
    assert_eq!(
        first,
        (0..columns)
            .map(|at| format!("行 {at}"))
            .collect::<Vec<_>>()
    );
    // 60 px a row (50 and the gap) in a 200 px viewport.
    assert!((4..=5).contains(&rows), "{rows} grid rows built");

    let (columns, _, first) = columns_at(&mut cx, 150.0);
    assert_eq!(columns, 1);
    assert_eq!(first, ["行 0"]);
}

/// A measured grid measures each cell at its column's width: a square cell
/// is as tall as the column is wide, and the rows do not overlap.
#[test]
fn a_measured_virtual_grid_measures_cells_at_their_column_width() {
    let (mut cx, document, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            each_virtual(
                signal(virtual_items(40)),
                |row| row.id,
                30.0,
                |_| {
                    widget(Stack::column(0.0).with_layout(|l| {
                        l.width = Some(LengthSpec::Fill);
                        l.aspect_ratio = Some(1.0);
                    }))
                },
            )
            .grid(100.0, 10.0)
            .measured()
            .overscan(0.0)
            .height(400.0)
            .width(340.0)
        })
        .unwrap();
    let scroll = view.roots()[0];
    let list = children(&cx, scroll)[0];
    settle(&mut cx, document, LayoutViewport::new(400.0, 600.0));
    // Three columns of (340 - 2 * 10) / 3 in 340 px.
    let column = (340.0 - 20.0) / 3.0;
    let mut placed = children(&cx, list)
        .into_iter()
        .map(|row| cx.world().layout_box(row).unwrap())
        .collect::<Vec<_>>();
    placed.sort_by(|a, b| a.y.total_cmp(&b.y));
    assert!(placed.len() >= 2, "{placed:?}");
    for pair in placed.windows(2) {
        assert!(
            (pair[0].height - (column + 10.0)).abs() < 0.5,
            "a grid row is a cell tall plus the gap: {placed:?}"
        );
        assert!(
            (pair[1].y - (pair[0].y + pair[0].height)).abs() < 0.5,
            "rows follow each other: {placed:?}"
        );
    }
}

/// A measured row whose content grows after it was measured -- nothing
/// scrolled, the items did not change -- moves the rows below it: the list
/// reads its rows back after every layout pass (Issue #262).
#[test]
fn a_measured_row_that_grows_later_moves_the_rows_below_it() {
    let (mut cx, document, parent) = setup();
    let grown = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let extra = signal(false);
            grown.set(Some(extra));
            each_virtual(
                signal(virtual_items(40)),
                |row| row.id,
                30.0,
                move |row| {
                    let id = row.id;
                    column().children((
                        widget(
                            Stack::column(0.0)
                                .with_layout(|l| l.height = Some(LengthSpec::Px(30.0))),
                        ),
                        when(
                            move || id == 2 && extra.get(),
                            || {
                                widget(
                                    Stack::column(0.0)
                                        .with_layout(|l| l.height = Some(LengthSpec::Px(20.0))),
                                )
                            },
                        ),
                    ))
                },
            )
            .measured()
            .overscan(0.0)
            .height(400.0)
        })
        .unwrap();
    let scroll = view.roots()[0];
    let list = children(&cx, scroll)[0];
    let viewport = LayoutViewport::new(320.0, 600.0);
    settle(&mut cx, document, viewport);
    let rows = |cx: &AppContext| {
        let mut rows = children(cx, list)
            .into_iter()
            .map(|slot| cx.world().layout_box(slot).unwrap())
            .collect::<Vec<_>>();
        rows.sort_by(|a, b| a.y.total_cmp(&b.y));
        rows
    };
    let before = rows(&cx);
    assert!((before[3].y - before[2].y - 30.0).abs() < 0.5, "{before:?}");

    grown.get().unwrap().set(true);
    cx.flush_reactive().unwrap();
    settle(&mut cx, document, viewport);
    let after = rows(&cx);
    assert!((after[2].height - 50.0).abs() < 0.5, "{after:?}");
    assert!(
        (after[3].y - (after[2].y + 50.0)).abs() < 0.5,
        "the row below follows the grown row: {after:?}"
    );
}

/// A measured row is as tall as its content: something in it that fills
/// its parent's height has nothing definite to fill (the row's height is
/// the content's), instead of the list's height, which the rows' heights
/// make, so it grew every pass and the frame never settled.
#[test]
fn a_fill_height_inside_a_measured_row_does_not_feed_back_into_the_list() {
    let (mut cx, document, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            each_virtual(
                signal(virtual_items(40)),
                |row| row.id,
                30.0,
                |_| {
                    column().children((
                        widget(Stack::column(0.0).with_layout(|l| {
                            l.height = Some(LengthSpec::Fill);
                        })),
                        widget(Stack::column(0.0).with_layout(|l| {
                            l.height = Some(LengthSpec::Px(24.0));
                        })),
                    ))
                },
            )
            .grid(100.0, 10.0)
            .measured()
            .overscan(0.0)
            .height(400.0)
            .width(340.0)
        })
        .unwrap();
    let scroll = view.roots()[0];
    let list = children(&cx, scroll)[0];
    let viewport = LayoutViewport::new(400.0, 600.0);
    settle(&mut cx, document, viewport);
    let heights = |cx: &AppContext| {
        children(cx, list)
            .into_iter()
            .map(|row| cx.world().layout_box(row).unwrap().height)
            .collect::<Vec<_>>()
    };
    let settled = heights(&cx);
    assert!(
        settled.iter().all(|height| (*height - 34.0).abs() < 0.5),
        "a cell 24 tall and the gap: {settled:?}"
    );
    settle(&mut cx, document, viewport);
    assert_eq!(heights(&cx), settled, "and it stays that tall");
}

/// A row 40 px tall keyed `row`, holding a text keyed `title`.
fn keyed_row(row: VirtualRow) -> impl IntoView {
    widget(Stack::column(0.0).with_layout(|l| l.height = Some(LengthSpec::Px(40.0))))
        .key("row")
        .children(text(row.title).key("title"))
}

/// A branch a `dynamic` builds when it switches is keyed where the first
/// one was: inside a virtual row, `a/b` resolves to the branch shown, before
/// and after the switch, and after switching back to a kept branch.
#[test]
fn keys_in_a_switched_branch_resolve_by_path_inside_a_virtual_row() {
    let (mut cx, document, parent) = setup();
    let rows = virtual_list_ref::<u32>();
    let list_ref = rows.clone();
    let modes = std::cell::Cell::new(None);
    let shared = &modes;
    cx.mount_view(parent, move || {
        let mode = signal(0u32);
        shared.set(Some(mode));
        each_virtual(
            signal(virtual_items(100)),
            |row| row.id,
            40.0,
            move |row| {
                let title = row.title.clone();
                dynamic(mode, move |mode: &u32| {
                    text(format!("{title} {mode}")).key("b")
                })
                .key("a")
            },
        )
        .overscan(0.0)
        .height(200.0)
        .list_ref(list_ref.clone())
    })
    .unwrap();
    settle(&mut cx, document, LayoutViewport::new(320.0, 600.0));
    let mode = modes.get().unwrap();
    let shown = |cx: &AppContext| {
        let row = rows.row(&0).expect("row 0 is built");
        let id = cx
            .resolve_assembly_path(row, "a/b")
            .expect("a/b resolves in the row");
        text_of(cx, Entity::from_stable_id(id))
    };
    assert_eq!(shown(&cx), "行 0 0");
    mode.set(1);
    cx.flush_reactive().unwrap();
    assert_eq!(shown(&cx), "行 0 1", "the rebuilt branch is keyed too");
    mode.set(2);
    cx.flush_reactive().unwrap();
    assert_eq!(shown(&cx), "行 0 2");
}

/// `.visible` on a virtual list hides its box and keeps it: the scroll area
/// it owns, or the list itself when it scrolls `within` a page.
#[test]
fn a_virtual_list_is_shown_and_hidden_on_its_container() {
    let (mut cx, document, parent) = setup();
    let state = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let (own, within) = (signal(true), signal(true));
            let page = node_ref();
            state.set(Some((own, within)));
            column().children((
                each_virtual(signal(virtual_items(100)), |row| row.id, 40.0, keyed_row)
                    .height(200.0)
                    .visible(own)
                    .key("own"),
                widget(
                    nana_ui_runtime::ScrollView::new(nana_ui_runtime::ScrollAxes::Vertical)
                        .with_layout(|l| l.height = Some(LengthSpec::Px(200.0))),
                )
                .node_ref(page)
                .key("page")
                .children(
                    each_virtual(signal(virtual_items(100)), |row| row.id, 40.0, keyed_row)
                        .within(page)
                        .visible(within)
                        .key("list"),
                ),
            ))
        })
        .unwrap();
    settle(&mut cx, document, LayoutViewport::new(320.0, 600.0));
    let (own, within) = state.get().unwrap();
    let root = view.roots()[0];
    let hidden = |cx: &AppContext, path: &str| {
        let id = cx.resolve_assembly_path(root, path).unwrap();
        nana_ui_runtime::__framework::test_state::layout_hidden(cx.world(), id).unwrap()
    };
    let scroll = cx.resolve_assembly_path(root, "own").unwrap();
    assert!(
        cx.read(
            Entity::<nana_ui_runtime::ScrollView>::from_stable_id(scroll),
            |_| ()
        )
        .is_ok(),
        "the list's own container is its scroll area"
    );
    assert!(!hidden(&cx, "own") && !hidden(&cx, "page/list"));
    own.set(false);
    within.set(false);
    settle(&mut cx, document, LayoutViewport::new(320.0, 600.0));
    assert!(hidden(&cx, "own"), "its own scroll area");
    assert!(hidden(&cx, "page/list"), "the list inside the page");
    assert!(!hidden(&cx, "page"), "the page it scrolls within stays");
    own.set(true);
    settle(&mut cx, document, LayoutViewport::new(320.0, 600.0));
    assert!(!hidden(&cx, "own"));
}

/// The list's ref answers where every item is, built or not, and which node
/// a built item is in: its key scope, where what the row keys is found.
#[test]
fn a_virtual_list_ref_knows_every_item_and_each_built_row() {
    let (mut cx, document, parent) = setup();
    let rows = virtual_list_ref::<u32>();
    let list_ref = rows.clone();
    cx.mount_view(parent, move || {
        each_virtual(signal(virtual_items(1_000)), |row| row.id, 40.0, keyed_row)
            .overscan(0.0)
            .height(200.0)
            .list_ref(list_ref.clone())
    })
    .unwrap();
    settle(&mut cx, document, LayoutViewport::new(320.0, 600.0));
    assert_eq!(
        rows.item(&700),
        Some(VirtualItem {
            offset: 28_000.0,
            extent: 40.0
        }),
        "an item never built is placed by its estimate"
    );
    assert_eq!(rows.item(&1_000), None);
    assert_eq!(rows.row(&700), None, "not built");
    // Every built row is its own key scope: `row/title` is that row's.
    for id in 0..5 {
        let row = rows.row(&id).expect("built");
        let title = cx.resolve_assembly_path(row, "row/title").unwrap();
        assert_eq!(cx.world().text(title), Some(format!("行 {id}").as_str()));
    }
    assert_eq!(rows.first_visible(), Some((0, 0.0)));
}

/// Scrolling to a key builds the rows around it and puts it where asked;
/// the reading position it leaves is the one to come back to.
#[test]
fn a_virtual_list_scrolls_to_an_item_by_key() {
    let (mut cx, document, parent) = setup();
    let rows = virtual_list_ref::<u32>();
    let list_ref = rows.clone();
    let view = cx
        .mount_view(parent, move || {
            each_virtual(signal(virtual_items(1_000)), |row| row.id, 20.0, keyed_row)
                .measured()
                .overscan(0.0)
                .height(200.0)
                .list_ref(list_ref.clone())
        })
        .unwrap();
    let scroll = view.roots()[0];
    let list = children(&cx, scroll)[0];
    let viewport = LayoutViewport::new(320.0, 600.0);
    settle(&mut cx, document, viewport);

    rows.scroll_to(&500, VirtualAlignment::Start);
    settle(&mut cx, document, viewport);
    let shown = texts_under(&cx, list);
    assert_eq!(
        shown.first().map(String::as_str),
        Some("行 500"),
        "{shown:?}"
    );
    assert_eq!(rows.first_visible(), Some((500, 0.0)));
    let row = rows.row(&500).unwrap();
    let offset = cx.world().scroll_offset(scroll).unwrap().y;
    let top = cx.world().layout_box(row).unwrap().y - cx.world().layout_box(scroll).unwrap().y;
    assert!(
        (top - offset).abs() < 0.5,
        "item 500 at the top: {top} vs {offset}"
    );

    rows.scroll_to(&900, VirtualAlignment::End);
    settle(&mut cx, document, viewport);
    let (first, _) = rows.first_visible().unwrap();
    assert!(
        (896..=897).contains(&first),
        "item 900 at the bottom: {first}"
    );

    rows.scroll_to_inset(&500, 10.0);
    settle(&mut cx, document, viewport);
    assert_eq!(rows.first_visible(), Some((500, 10.0)));
}

/// Items inserted above the one at the top of the viewport keep it where
/// it is (loading older messages above a chat), measured or not; items
/// added below do not move anything.
#[test]
fn a_virtual_list_keeps_its_reading_position_when_items_are_inserted_above() {
    for measured in [false, true] {
        let (mut cx, document, parent) = setup();
        let rows = virtual_list_ref::<u32>();
        let list_ref = rows.clone();
        let items = std::cell::Cell::new(None);
        let view = cx
            .mount_view(parent, || {
                let data = signal(
                    (1_000..1_100)
                        .map(|id| VirtualRow {
                            id,
                            title: format!("行 {id}"),
                        })
                        .collect::<Vec<_>>(),
                );
                items.set(Some(data));
                let list = each_virtual(data, |row| row.id, 20.0, keyed_row)
                    .overscan(0.0)
                    .height(200.0)
                    .list_ref(list_ref.clone());
                if measured { list.measured() } else { list }
            })
            .unwrap();
        let scroll = view.roots()[0];
        let viewport = LayoutViewport::new(320.0, 600.0);
        settle(&mut cx, document, viewport);
        rows.scroll_to_inset(&1_050, 7.0);
        settle(&mut cx, document, viewport);
        let on_screen = |cx: &AppContext| {
            let row = rows.row(&1_050).expect("the anchor stays built");
            cx.world().layout_box(row).unwrap().y
                - cx.world().layout_box(scroll).unwrap().y
                - cx.world().scroll_offset(scroll).unwrap().y
        };
        let before = on_screen(&cx);
        assert!((before + 7.0).abs() < 0.5, "{before}");

        // A page of older items arrives above.
        items.get().unwrap().update(|data| {
            let older = (800..1_000).map(|id| VirtualRow {
                id,
                title: format!("行 {id}"),
            });
            data.splice(0..0, older);
        });
        settle(&mut cx, document, viewport);
        assert_eq!(
            rows.first_visible(),
            Some((1_050, 7.0)),
            "measured {measured}"
        );
        assert!((on_screen(&cx) - before).abs() < 0.5, "measured {measured}");

        // Newer items below move nothing.
        let offset = cx.world().scroll_offset(scroll).unwrap().y;
        items.get().unwrap().update(|data| {
            data.extend((1_100..1_110).map(|id| VirtualRow {
                id,
                title: format!("行 {id}"),
            }))
        });
        settle(&mut cx, document, viewport);
        assert_eq!(cx.world().scroll_offset(scroll).unwrap().y, offset);
    }
}

/// Reordering the items moves nothing: the viewport neither follows the
/// item at its top to where it went nor, for a list starting below the top
/// of a page's viewport, scrolls the page to bring the list's first row up
/// (a row dragged above the first in one card of many).
#[test]
fn a_virtual_list_keeps_the_viewport_still_when_its_items_are_reordered() {
    for measured in [false, true] {
        // A list in a page, under a 100 px header.
        let (mut cx, document, parent) = setup();
        let items = std::cell::Cell::new(None);
        let view = cx
            .mount_view(parent, || {
                let page = node_ref();
                let data = signal(virtual_items(40));
                items.set(Some(data));
                let list = each_virtual(data, |row| row.id, 20.0, keyed_row)
                    .within(page)
                    .overscan(0.0);
                let list = if measured { list.measured() } else { list };
                widget(
                    nana_ui_runtime::ScrollView::new(nana_ui_runtime::ScrollAxes::Vertical)
                        .with_layout(|l| {
                            l.height = Some(LengthSpec::Px(300.0));
                        }),
                )
                .node_ref(page)
                .children(column().children((
                    widget(
                        Stack::column(0.0).with_layout(|l| l.height = Some(LengthSpec::Px(100.0))),
                    ),
                    list,
                )))
            })
            .unwrap();
        let page = view.roots()[0];
        let viewport = LayoutViewport::new(320.0, 600.0);
        settle(&mut cx, document, viewport);
        for at in [0.0, 60.0] {
            cx.scroll_to(
                Entity::from_stable_id(page),
                nana_ui_runtime::ScrollOffset { x: 0.0, y: at },
            )
            .unwrap();
            settle(&mut cx, document, viewport);
            // The third row goes first, above the one that was.
            items.get().unwrap().update(|data| {
                let row = data.remove(2);
                data.insert(0, row);
            });
            settle(&mut cx, document, viewport);
            assert_eq!(
                cx.world().scroll_offset(page).unwrap().y,
                at,
                "within, measured {measured}"
            );
        }

        // A list of its own, scrolled into it: the item at the top moves
        // to the end.
        let (mut cx, document, parent) = setup();
        let rows = virtual_list_ref::<u32>();
        let list_ref = rows.clone();
        let items = std::cell::Cell::new(None);
        let view = cx
            .mount_view(parent, || {
                let data = signal(virtual_items(100));
                items.set(Some(data));
                let list = each_virtual(data, |row| row.id, 20.0, keyed_row)
                    .overscan(0.0)
                    .height(200.0)
                    .list_ref(list_ref.clone());
                if measured { list.measured() } else { list }
            })
            .unwrap();
        let scroll = view.roots()[0];
        settle(&mut cx, document, viewport);
        rows.scroll_to_inset(&50, 7.0);
        settle(&mut cx, document, viewport);
        let offset = cx.world().scroll_offset(scroll).unwrap().y;
        assert!(offset > 0.0);
        items.get().unwrap().update(|data| {
            let at = data.iter().position(|row| row.id == 50).unwrap();
            let row = data.remove(at);
            data.push(row);
        });
        settle(&mut cx, document, viewport);
        assert_eq!(
            cx.world().scroll_offset(scroll).unwrap().y,
            offset,
            "own, measured {measured}"
        );
    }
}

/// A list scrolling with an ancestor follows its ref to another scroll
/// area when it moves there (a sidebar list moved between layouts), and
/// lets go of the first.
#[test]
fn a_virtual_list_within_follows_its_ref_to_another_scroll_area() {
    let (mut cx, document, parent) = setup();
    let refs = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let (a, b, page) = (node_ref(), node_ref(), node_ref());
            refs.set(Some((a, b, page)));
            let area = |r| {
                widget(
                    nana_ui_runtime::ScrollView::new(nana_ui_runtime::ScrollAxes::Vertical)
                        .with_layout(|l| l.height = Some(LengthSpec::Px(200.0))),
                )
                .node_ref(r)
                .children(column().key("content"))
            };
            (
                area(a),
                area(b),
                teleport(
                    page,
                    each_virtual(
                        signal(virtual_items(1_000)),
                        |row| row.id,
                        20.0,
                        |row| text(row.title),
                    )
                    .within(page)
                    .overscan(0.0)
                    .key("rows"),
                ),
            )
        })
        .unwrap();
    let (a, b, page) = refs.get().unwrap();
    let viewport = LayoutViewport::new(320.0, 900.0);
    page.set(a.get_untracked());
    settle(&mut cx, document, viewport);
    let area_a = Entity::<nana_ui_runtime::ScrollView>::from_stable_id(a.get_untracked().unwrap());
    let area_b = Entity::<nana_ui_runtime::ScrollView>::from_stable_id(b.get_untracked().unwrap());
    // Teleported, the list is already `view.roots()[2]`.
    let list = view.roots()[2];
    let first = |cx: &AppContext| texts_under(cx, list).first().cloned();
    cx.scroll_to(area_a, nana_ui_runtime::ScrollOffset { x: 0.0, y: 2_000.0 })
        .unwrap();
    settle(&mut cx, document, viewport);
    assert_eq!(first(&cx).as_deref(), Some("行 100"));

    // The list moves to the other area: that one's scrolling moves the
    // window now, and the first area's no longer does.
    page.set(b.get_untracked());
    settle(&mut cx, document, viewport);
    cx.scroll_to(area_b, nana_ui_runtime::ScrollOffset { x: 0.0, y: 400.0 })
        .unwrap();
    settle(&mut cx, document, viewport);
    assert_eq!(first(&cx).as_deref(), Some("行 20"));
    cx.scroll_to(area_a, nana_ui_runtime::ScrollOffset { x: 0.0, y: 0.0 })
        .unwrap();
    settle(&mut cx, document, viewport);
    assert_eq!(
        first(&cx).as_deref(),
        Some("行 20"),
        "the first area is let go of"
    );
}

#[test]
fn a_measured_virtual_list_keeps_measured_heights_when_rows_are_added() {
    let (mut cx, document, parent) = setup();
    let items = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let list = signal(virtual_items(100));
            items.set(Some(list));
            each_virtual(
                list,
                |row| row.id,
                20.0,
                |row| {
                    widget(
                        Stack::column(0.0).with_layout(|l| l.height = Some(LengthSpec::Px(40.0))),
                    )
                    .children(text(row.title))
                },
            )
            .measured()
            .overscan(0.0)
            .height(200.0)
        })
        .unwrap();
    let scroll = view.roots()[0];
    let viewport = LayoutViewport::new(320.0, 600.0);
    let first = |cx: &AppContext| texts_under(cx, children(cx, scroll)[0]).first().cloned();
    settle(&mut cx, document, viewport);
    // Ten 40 px rows down: rows 0–9 were measured and are scrolled away.
    cx.scroll_to(
        Entity::from_stable_id(scroll),
        nana_ui_runtime::ScrollOffset { x: 0.0, y: 400.0 },
    )
    .unwrap();
    settle(&mut cx, document, viewport);
    assert_eq!(first(&cx).as_deref(), Some("行 10"));

    // A page of rows arrives. The rows above keep their measured 40 px, so
    // the same rows stay in view instead of those 400 px of 20 px estimates
    // would reach.
    items
        .get()
        .unwrap()
        .update(|list| list.extend(virtual_items(120).into_iter().skip(100)));
    settle(&mut cx, document, viewport);
    assert_eq!(first(&cx).as_deref(), Some("行 10"));
}

#[test]
fn a_virtual_row_scrolled_away_releases_its_scope() {
    let (mut cx, document, parent) = setup();
    use std::sync::atomic::{AtomicI32, Ordering::SeqCst};
    let live = std::sync::Arc::new(AtomicI32::new(0));
    let rows = std::sync::Arc::clone(&live);
    let view = cx
        .mount_view(parent, move || {
            each_virtual(
                signal(virtual_items(1_000)),
                |row| row.id,
                20.0,
                move |row| {
                    rows.fetch_add(1, SeqCst);
                    let rows = std::sync::Arc::clone(&rows);
                    on_cleanup(move || {
                        rows.fetch_sub(1, SeqCst);
                    });
                    text(row.title)
                },
            )
            .overscan(0.0)
            .height(200.0)
        })
        .unwrap();
    let scroll = view.roots()[0];
    let viewport = LayoutViewport::new(320.0, 600.0);
    settle(&mut cx, document, viewport);
    let list = children(&cx, scroll)[0];
    assert_eq!(
        cx.world().layout_box(list).unwrap().width,
        cx.world().layout_box(scroll).unwrap().width,
        "the list is as wide as its scroll area, so rows wrap to it"
    );
    let built = live.load(SeqCst);
    assert!((10..=12).contains(&built), "{built} rows live");

    cx.scroll_to(
        Entity::from_stable_id(scroll),
        nana_ui_runtime::ScrollOffset {
            x: 0.0,
            y: 10_000.0,
        },
    )
    .unwrap();
    settle(&mut cx, document, viewport);
    assert_eq!(
        live.load(SeqCst),
        texts_under(&cx, list).len() as i32,
        "rows scrolled away were cleaned up, not kept alive"
    );
}

#[test]
fn a_page_scrolled_past_its_list_stays_put_when_its_items_change() {
    let (mut cx, document, parent) = setup();
    let items = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let page = node_ref();
            let list = signal(virtual_items(100));
            items.set(Some(list));
            widget(
                nana_ui_runtime::ScrollView::new(nana_ui_runtime::ScrollAxes::Vertical)
                    .with_layout(|l| {
                        l.height = Some(LengthSpec::Px(300.0));
                    }),
            )
            .node_ref(page)
            .children(
                column().key("content").children((
                    each_virtual(list, |row| row.id, 20.0, |row| text(row.title))
                        .within(page)
                        .overscan(0.0)
                        .key("rows"),
                    // Content after the list: the page scrolls past the list's end.
                    widget(
                        Stack::column(0.0).with_layout(|l| l.height = Some(LengthSpec::Px(120.0))),
                    ),
                )),
            )
        })
        .unwrap();
    let page = view.roots()[0];
    let viewport = LayoutViewport::new(320.0, 600.0);
    settle(&mut cx, document, viewport);
    cx.scroll_to(
        Entity::from_stable_id(page),
        nana_ui_runtime::ScrollOffset {
            x: 0.0,
            y: 1_000_000.0,
        },
    )
    .unwrap();
    settle(&mut cx, document, viewport);
    let bottom = cx.world().scroll_offset(page).unwrap().y;

    // Two rows far above swap places: the list is as long as before and the
    // page scrolled past its end stays where it is.
    items.get().unwrap().update(|list| list.swap(0, 1));
    settle(&mut cx, document, viewport);
    assert_eq!(cx.world().scroll_offset(page).unwrap().y, bottom);
}

/// A row may ask its list where it is while it is built: the ref answers
/// from the last sync and never waits on the sync building the row.
#[test]
fn a_row_reads_its_list_ref_while_it_is_built() {
    let (mut cx, document, parent) = setup();
    let rows = virtual_list_ref::<u32>();
    let list_ref = rows.clone();
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let counted = asked.clone();
    cx.mount_view(parent, move || {
        let (rows, counted) = (list_ref.clone(), counted.clone());
        each_virtual(
            signal(virtual_items(100)),
            |row| row.id,
            40.0,
            move |row: VirtualRow| {
                let _ = rows.item(&row.id);
                counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                keyed_row(row)
            },
        )
        .overscan(0.0)
        .height(200.0)
        .list_ref(list_ref.clone())
    })
    .unwrap();
    settle(&mut cx, document, LayoutViewport::new(320.0, 600.0));
    assert!(
        asked.load(std::sync::atomic::Ordering::Relaxed) > 0,
        "rows were built"
    );
    assert!(rows.row(&0).is_some());
}

/// What node `id` shows.
fn shown(cx: &AppContext, id: StableNodeId) -> String {
    cx.world().text(id).unwrap_or_default().to_owned()
}

#[test]
fn zero_width_virtual_grid_unmounts_removed_store_items_immediately() {
    let (mut cx, document, parent) = setup();
    let board = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let state = store(Board {
                tasks: (1..=4).map(task).collect(),
            });
            board.set(Some(state));
            let tasks = state.tasks().keyed(|task| task.id);
            each_virtual(
                tasks,
                |task| task.id(),
                40.0,
                |task| {
                    let upper = computed(move || task.title().get().to_uppercase());
                    watch_effect(move || {
                        let _ = task.done().get();
                    });
                    text(upper)
                },
            )
            .grid(80.0, 4.0)
            .overscan(0.0)
            .height(200.0)
        })
        .unwrap();
    let board = board.get().unwrap();
    let scroll = view.roots()[0];
    let list = children(&cx, scroll)[0];
    let tasks = board.tasks().keyed(|task| task.id);

    settle(&mut cx, document, LayoutViewport::new(300.0, 300.0));
    assert!(!children(&cx, list).is_empty());

    // Collapse the grid to zero width while rows remain mounted.
    settle(&mut cx, document, LayoutViewport::new(0.0, 300.0));
    assert_eq!(cx.world().layout_box(list).unwrap().width, 0.0);

    // Removing an item while width is still zero must unmount its stale unit
    // immediately rather than leaving row observers alive on the removed item.
    tasks.at(&2).title().set(String::from("updated"));
    tasks.at(&2).done().set(true);
    board.tasks().update(|list| list.retain(|t| t.id != 2));
    cx.flush_reactive().unwrap();

    tasks.at(&1).title().set(String::from("still here"));
    cx.flush_reactive().unwrap();

    board.tasks().set(Vec::new());
    cx.flush_reactive().unwrap();
    assert!(children(&cx, list).is_empty());
}

#[test]
fn within_nearest_scroll_attaches_to_enclosing_scroll_context_and_plain_scroll_view() {
    let document = DocumentId::new(1).unwrap();
    let mut cx = crate::tests::context();
    let items = signal((0..20usize).collect::<Vec<_>>());
    let list_ref = crate::view::virtual_list_ref::<usize>();
    let list_ref_for_view = list_ref.clone();
    cx.mount_view_root(document, move || {
        scroll_context(
            ScrollView::new(ScrollAxes::Vertical).with_layout(|l| {
                l.width = Some(nana_ui_core::LengthSpec::Px(320.0));
                l.height = Some(nana_ui_core::LengthSpec::Px(120.0));
            }),
            each_virtual(items, |i| *i, 24.0, |i| text(format!("row {i}")))
                .gap(4.0)
                .within_nearest_scroll()
                .list_ref(list_ref_for_view),
        )
        .into_any()
    })
    .unwrap();
    cx.flush_reactive().unwrap();
    cx.layout_document(document, LayoutViewport::new(320.0, 120.0))
        .unwrap();
    cx.flush_reactive().unwrap();

    assert_eq!(list_ref.len(), 20);
    let first = list_ref.item(&0).expect("first item geometry");
    let second = list_ref.item(&1).expect("second item geometry");
    assert!(
        (first.extent - 28.0).abs() < 0.5,
        "row height + gap: {}",
        first.extent
    );
    assert!(
        (second.offset - 28.0).abs() < 0.5,
        "second offset: {}",
        second.offset
    );
}

#[test]
fn within_nearest_scroll_falls_back_to_ancestor_scroll_view_without_context() {
    let document = DocumentId::new(1).unwrap();
    let mut cx = crate::tests::context();
    let items = signal((0..10usize).collect::<Vec<_>>());
    let list_ref = crate::view::virtual_list_ref::<usize>();
    let list_ref_for_view = list_ref.clone();
    cx.mount_view_root(document, move || {
        widget(ScrollView::new(ScrollAxes::Vertical).with_layout(|l| {
            l.width = Some(nana_ui_core::LengthSpec::Px(300.0));
            l.height = Some(nana_ui_core::LengthSpec::Px(100.0));
        }))
        .children(
            each_virtual(items, |i| *i, 20.0, |i| text(format!("item {i}")))
                .gap_step(nana_ui_core::SpacingStep::Xs)
                .within_nearest_scroll()
                .list_ref(list_ref_for_view),
        )
        .into_any()
    })
    .unwrap();
    cx.flush_reactive().unwrap();
    cx.layout_document(document, LayoutViewport::new(300.0, 100.0))
        .unwrap();
    cx.flush_reactive().unwrap();

    assert_eq!(list_ref.len(), 10);
    let expected_gap = nana_ui_core::SpacingTokens::DEFAULT.resolve(nana_ui_core::SpacingStep::Xs);
    let first = list_ref.item(&0).expect("first item geometry");
    assert!((first.extent - (20.0 + expected_gap)).abs() < 0.5);
}
