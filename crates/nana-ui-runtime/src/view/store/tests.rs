//! Keyed lists whose keys collide on their 64-bit hash.

use std::hash::{Hash, Hasher};

use super::super::{checkbox, column, row, text};
use super::*;
use crate::view::reactive::{ReactiveStats, reactive_stats};
use crate::{AppContext, Checkbox, DocumentId, Entity, StableNodeId, Stack, Text};

/// A key whose every value hashes alike: `Eq` alone tells two apart.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Clash(u64);

impl Hash for Clash {
    fn hash<H: Hasher>(&self, state: &mut H) {
        0u8.hash(state);
    }
}

#[derive(Clone)]
struct Task {
    id: u64,
    title: String,
    done: bool,
}

#[derive(Clone)]
struct Board {
    tasks: Vec<Task>,
}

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

fn clash(task: &Task) -> Clash {
    Clash(task.id)
}

fn effects_run_since(before: ReactiveStats) -> u64 {
    reactive_stats().effects_run - before.effects_run
}

/// A list of `ids` keyed by [`Clash`], a row per task: its title and a
/// checkbox bound both ways to `done`.
fn mount(ids: &[u64]) -> (AppContext, Store<Board>, StableNodeId) {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let parent = cx
        .create_component(document, Stack::column(0.0))
        .unwrap()
        .stable_id();
    let board = std::cell::Cell::new(None);
    cx.mount_view(parent, || {
        let state = store(Board {
            tasks: ids.iter().copied().map(task).collect(),
        });
        board.set(Some(state));
        state.tasks().keyed(clash).each(|task| {
            row().children((
                text(task.title()).key("title"),
                checkbox("").model(task.done()).key("done"),
            ))
        })
    })
    .unwrap();
    (cx, board.get().unwrap(), parent)
}

fn rows(cx: &AppContext, list: StableNodeId) -> Vec<StableNodeId> {
    cx.world().node(list).unwrap().children.to_vec()
}

/// Each row's title and whether its checkbox is checked, in order.
fn shown(cx: &AppContext, list: StableNodeId) -> Vec<(String, bool)> {
    rows(cx, list)
        .into_iter()
        .map(|row| {
            let title: Entity<Text> =
                Entity::from_stable_id(cx.resolve_assembly_path(row, "title").unwrap());
            let done: Entity<Checkbox> =
                Entity::from_stable_id(cx.resolve_assembly_path(row, "done").unwrap());
            (
                cx.read(title, |text| text.value.clone()).unwrap(),
                cx.read(done, |checkbox| checkbox.checked).unwrap(),
            )
        })
        .collect()
}

fn row_of(cx: &AppContext, list: StableNodeId, title: &str) -> StableNodeId {
    let at = shown(cx, list)
        .iter()
        .position(|(shown, _)| shown == title)
        .unwrap_or_else(|| panic!("no row {title}"));
    rows(cx, list)[at]
}

#[test]
fn colliding_keys_keep_rows_of_their_own_through_insert_reorder_and_remove() {
    let (mut cx, board, list) = mount(&[1, 2, 3]);
    let tasks = board.tasks().keyed(clash);
    assert_eq!(
        shown(&cx, list),
        [
            ("任务 1".into(), false),
            ("任务 2".into(), false),
            ("任务 3".into(), false),
        ],
        "three keys with one hash are three rows"
    );
    let ids: Vec<u64> = tasks.items().iter().map(Item::id).collect();
    assert_eq!(ids[0], key_hash(&Clash(1)), "the first key keeps its hash");
    assert_eq!(
        ids.iter().collect::<hashbrown::HashSet<_>>().len(),
        3,
        "and the others get ids of their own"
    );

    // State the row holds: a checkbox ticked through the row's own binding.
    let row_two = rows(&cx, list)[1];
    let done: Entity<Checkbox> =
        Entity::from_stable_id(cx.resolve_assembly_path(row_two, "done").unwrap());
    cx.toggle_checkbox(done).unwrap();
    cx.flush_reactive().unwrap();
    assert!(tasks.at(&Clash(2)).done().get_untracked());
    assert!(!tasks.at(&Clash(1)).done().get_untracked());

    // A colliding key inserted ahead of every row: no row changes hands.
    let before = rows(&cx, list);
    board.tasks().insert(0, task(4));
    cx.flush_reactive().unwrap();
    assert_eq!(&rows(&cx, list)[1..], &before[..]);
    assert_eq!(
        shown(&cx, list),
        [
            ("任务 4".into(), false),
            ("任务 1".into(), false),
            ("任务 2".into(), true),
            ("任务 3".into(), false),
        ]
    );

    // A write through one key reaches that key's row only.
    let stats = reactive_stats();
    tasks.at(&Clash(3)).title().set("第三".into());
    cx.flush_reactive().unwrap();
    assert_eq!(
        effects_run_since(stats),
        1,
        "only row 3's title binding ran"
    );
    assert_eq!(shown(&cx, list)[3], ("第三".into(), false));

    // Reordering moves the rows with their items.
    let by_title: Vec<_> = ["任务 4", "任务 1", "任务 2", "第三"]
        .iter()
        .map(|title| row_of(&cx, list, title))
        .collect();
    board.tasks().sort_by_key(|task| std::cmp::Reverse(task.id));
    cx.flush_reactive().unwrap();
    assert_eq!(
        rows(&cx, list),
        [by_title[0], by_title[3], by_title[2], by_title[1]]
    );
    assert_eq!(
        shown(&cx, list),
        [
            ("任务 4".into(), false),
            ("第三".into(), false),
            ("任务 2".into(), true),
            ("任务 1".into(), false),
        ]
    );

    // Removing the key that had the plain hash leaves the others where
    // they are, and a key added later gets a row of its own.
    board.tasks().retain(|task| task.id != 1);
    board.tasks().push(task(5));
    cx.flush_reactive().unwrap();
    assert!(!cx.world().contains(by_title[1]), "task 1's row is gone");
    assert_eq!(
        &rows(&cx, list)[..3],
        [by_title[0], by_title[3], by_title[2]]
    );
    assert_eq!(
        shown(&cx, list),
        [
            ("任务 4".into(), false),
            ("第三".into(), false),
            ("任务 2".into(), true),
            ("任务 5".into(), false),
        ]
    );
    assert!(tasks.at(&Clash(1)).try_with(|_| ()).is_none());
    assert_eq!(tasks.at(&Clash(5)).title().get_untracked(), "任务 5");

    // Replacing the whole list keeps the rows of the keys it still has.
    let kept = row_of(&cx, list, "任务 2");
    board.tasks().set(vec![task(6), task(2)]);
    cx.flush_reactive().unwrap();
    assert_eq!(rows(&cx, list)[1], kept);
    assert_eq!(
        shown(&cx, list),
        [("任务 6".into(), false), ("任务 2".into(), false)],
        "task 2 came back from the new value"
    );
}

#[test]
fn a_repeated_key_still_builds_its_first_item_only() {
    let (mut cx, board, list) = mount(&[1, 2]);
    board.tasks().push(Task {
        id: 1,
        title: "又一个 1".into(),
        done: true,
    });
    cx.flush_reactive().unwrap();
    assert_eq!(
        shown(&cx, list),
        [("任务 1".into(), false), ("任务 2".into(), false)]
    );
}

#[test]
fn a_handle_for_a_colliding_key_not_in_the_list_reaches_no_other_row() {
    let (mut cx, board, _) = mount(&[1, 2]);
    let tasks = board.tasks().keyed(clash);
    let waiting = tasks.at(&Clash(7));
    assert_eq!(waiting.try_with(|task| task.id), None);
    board.tasks().push(task(7));
    cx.flush_reactive().unwrap();
    assert_eq!(
        waiting.try_with(|task| task.id),
        Some(7),
        "the key, once added, is the one it reaches"
    );
    assert_eq!(tasks.at(&Clash(7)).id(), waiting.id());
    assert_eq!(tasks.at(&Clash(1)).title().get_untracked(), "任务 1");
    assert_eq!(tasks.at(&Clash(2)).title().get_untracked(), "任务 2");
}

thread_local! {
    static KEYS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn counted_id(task: &Task) -> u64 {
    KEYS_READ.set(KEYS_READ.get() + 1);
    task.id
}

#[test]
fn a_key_not_in_the_list_is_looked_for_once_per_write() {
    let board = store(Board {
        tasks: (0..100).map(task).collect(),
    });
    let tasks = board.tasks().keyed(counted_id);
    let gone: Vec<_> = (50..100).map(|id| tasks.at(&id)).collect();
    board.tasks().retain(|task| task.id < 50);

    KEYS_READ.set(0);
    for row in &gone {
        assert_eq!(row.title().try_with(String::clone), None);
    }
    for id in 200..250 {
        assert_eq!(tasks.at(&id).try_with(|task| task.id), None);
    }
    assert!(
        KEYS_READ.get() <= 50,
        "at most one pass over the 50 tasks, not {} keys",
        KEYS_READ.get()
    );

    // Every kind of write may bring a key: one of the list, of a value
    // above it, and of an item's own key.
    board.tasks().push(task(60));
    assert_eq!(gone[10].try_with(|task| task.id), Some(60));
    assert_eq!(gone[20].try_with(|task| task.id), None);
    board.update(|board| board.tasks.insert(0, task(70)));
    assert_eq!(gone[20].try_with(|task| task.id), Some(70));
    assert_eq!(gone[30].try_with(|task| task.id), None);
    tasks.at(&3).update(|task| task.id = 80);
    assert_eq!(gone[30].try_with(|task| task.id), Some(80));
    assert_eq!(tasks.at(&3).try_with(|task| task.id), None);
}

/// An effect that takes rows out of the list follows the same signal as
/// every row: the rows gone read once more before they unmount, which must
/// not index the list once each.
#[test]
fn rows_taken_out_during_a_flush_do_not_index_the_list_once_each() {
    const ROWS: usize = 200;
    let mut cx = AppContext::new();
    let parent = cx
        .create_component(DocumentId::new(1).unwrap(), Stack::column(0.0))
        .unwrap()
        .stable_id();
    let made = std::cell::Cell::new(None);
    cx.mount_view(parent, || {
        let folded = crate::view::signal(false);
        let state = store(Board {
            tasks: (0..ROWS as u64).map(task).collect(),
        });
        made.set(Some(folded));
        crate::view::watch_effect(move || {
            if folded.get() {
                state.tasks().retain(|task| task.id < ROWS as u64 / 2);
            }
        });
        state.tasks().keyed(counted_id).each(move |task| {
            text(move || {
                let title = task.title().try_with(String::clone).unwrap_or_default();
                format!("{title} {}", folded.get())
            })
        })
    })
    .unwrap();
    let folded = made.get().unwrap();
    KEYS_READ.set(0);
    folded.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(rows(&cx, parent).len(), ROWS / 2);
    assert!(
        KEYS_READ.get() < 5 * ROWS,
        "a few passes over the list, not one per row gone: {} keys",
        KEYS_READ.get()
    );
}

#[derive(Clone, Debug, PartialEq, nana_ui_view_macros::Store)]
struct ReconcileRow {
    id: u64,
    label: String,
    live: u32,
}

#[derive(Clone, nana_ui_view_macros::Store)]
#[allow(dead_code)]
struct PartialEqStructWithOpaque {
    title: String,
    count: u32,
    on_press: std::sync::Arc<dyn Fn() + Send + Sync>,
}

#[derive(Clone, nana_ui_view_macros::Store)]
#[allow(dead_code)]
enum PhaseWithOpaque {
    Idle,
    Active { label: String, progress: u8 },
    Tuple(u32, String),
    Opaque(std::sync::Arc<dyn Fn() + Send + Sync>),
}

#[test]
fn derive_store_reconcile_writes_only_changed_fields_and_supports_non_eq_fields() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let parent = cx
        .create_component(document, Stack::column(0.0))
        .unwrap()
        .stable_id();
    let title_reads = Arc::new(AtomicUsize::new(0));
    let count_reads = Arc::new(AtomicUsize::new(0));
    let active_reads = Arc::new(AtomicUsize::new(0));
    let label_reads = Arc::new(AtomicUsize::new(0));

    let s_cell = std::cell::Cell::new(None);
    let partial_cell = std::cell::Cell::new(None);
    let phase_cell = std::cell::Cell::new(None);

    cx.mount_view(parent, || {
        let s = store(ReconcileRow {
            id: 1,
            label: "初始".into(),
            live: 10,
        });
        let partial = store(PartialEqStructWithOpaque {
            title: "标题".into(),
            count: 1,
            on_press: Arc::new(|| {}),
        });
        let phase = store(PhaseWithOpaque::Active {
            label: "第一步".into(),
            progress: 20,
        });
        s_cell.set(Some(s));
        partial_cell.set(Some(partial));
        phase_cell.set(Some(phase));
        let tr = Arc::clone(&title_reads);
        let cr = Arc::clone(&count_reads);
        let ar = Arc::clone(&active_reads);
        let lr = Arc::clone(&label_reads);
        column().children((
            text(move || {
                tr.fetch_add(1, Ordering::Relaxed);
                partial.title().get()
            }),
            text(move || {
                cr.fetch_add(1, Ordering::Relaxed);
                partial.count().get().to_string()
            }),
            text(move || {
                ar.fetch_add(1, Ordering::Relaxed);
                phase.is_active().to_string()
            }),
            text(move || {
                lr.fetch_add(1, Ordering::Relaxed);
                phase
                    .active_label()
                    .try_with(Clone::clone)
                    .unwrap_or_default()
            }),
        ))
    })
    .unwrap();
    let s = s_cell.get().unwrap();
    let partial = partial_cell.get().unwrap();
    let phase = phase_cell.get().unwrap();
    cx.flush_reactive().unwrap();

    assert_eq!(title_reads.load(Ordering::Relaxed), 1);
    assert_eq!(count_reads.load(Ordering::Relaxed), 1);
    assert_eq!(active_reads.load(Ordering::Relaxed), 1);
    assert_eq!(label_reads.load(Ordering::Relaxed), 1);

    assert!(!s.reconcile(ReconcileRow {
        id: 1,
        label: "初始".into(),
        live: 10,
    }));
    assert!(s.reconcile(ReconcileRow {
        id: 1,
        label: "改了".into(),
        live: 10,
    }));
    assert_eq!(s.label().get_untracked(), "改了");

    // Non-PartialEq field prevents full `.reconcile`, yet per-field `reconcile_*` works.
    assert!(!partial.reconcile_title("标题".into()));
    assert!(partial.reconcile_count(2));
    cx.flush_reactive().unwrap();
    assert_eq!(title_reads.load(Ordering::Relaxed), 1);
    assert_eq!(count_reads.load(Ordering::Relaxed), 2);

    // Enum per-variant field reconcile does not trigger `is_active()` tag readers.
    assert!(!phase.reconcile_active_label("第一步".into()));
    assert!(phase.reconcile_active_progress(80));
    cx.flush_reactive().unwrap();
    assert_eq!(active_reads.load(Ordering::Relaxed), 1);
    assert_eq!(label_reads.load(Ordering::Relaxed), 1);

    assert!(phase.reconcile_active_label("第二步".into()));
    cx.flush_reactive().unwrap();
    assert_eq!(active_reads.load(Ordering::Relaxed), 1);
    assert_eq!(label_reads.load(Ordering::Relaxed), 2);

    // Variant change replaces enum and notifies `is_active`.
    phase.set(PhaseWithOpaque::Tuple(1, "tup".into()));
    assert!(phase.reconcile_tuple_0(99));
    assert!(!phase.reconcile_tuple_0(99));
    phase.set(PhaseWithOpaque::Opaque(Arc::new(|| {})));
    phase.set(PhaseWithOpaque::Idle);
    cx.flush_reactive().unwrap();
    assert_eq!(active_reads.load(Ordering::Relaxed), 2);
}

#[derive(Clone, Debug, PartialEq, nana_ui_view_macros::Store)]
enum PureEqPhase {
    Idle,
    Running { step: String, pct: u8 },
    Done(u32, bool),
}

#[test]
fn enum_reconcile_and_reconcile_keyed_preserve_live_fields() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let parent = cx
        .create_component(document, Stack::column(0.0))
        .unwrap()
        .stable_id();
    let step_reads = Arc::new(AtomicUsize::new(0));
    let running_tag_reads = Arc::new(AtomicUsize::new(0));
    let row_reads = Arc::new(AtomicUsize::new(0));

    let phase_cell = std::cell::Cell::new(None);
    let list_cell = std::cell::Cell::new(None);

    cx.mount_view(parent, || {
        let phase = store(PureEqPhase::Running {
            step: "初始化".into(),
            pct: 10,
        });
        let list = store(vec![
            ReconcileRow {
                id: 1,
                label: "一".into(),
                live: 42,
            },
            ReconcileRow {
                id: 2,
                label: "二".into(),
                live: 99,
            },
        ]);
        phase_cell.set(Some(phase));
        list_cell.set(Some(list));
        let keyed = list.keyed(|item| item.id);
        let sr = Arc::clone(&step_reads);
        let tr = Arc::clone(&running_tag_reads);
        let rr = Arc::clone(&row_reads);
        column().children((
            text(move || {
                tr.fetch_add(1, Ordering::Relaxed);
                phase.is_running().to_string()
            }),
            text(move || {
                sr.fetch_add(1, Ordering::Relaxed);
                phase
                    .running_step()
                    .try_with(Clone::clone)
                    .unwrap_or_default()
            }),
            text(move || {
                rr.fetch_add(1, Ordering::Relaxed);
                keyed
                    .at(&1)
                    .label()
                    .try_with(Clone::clone)
                    .unwrap_or_default()
            }),
        ))
    })
    .unwrap();
    let phase = phase_cell.get().unwrap();
    let list = list_cell.get().unwrap();
    let keyed = list.keyed(|item| item.id);
    cx.flush_reactive().unwrap();

    // Same enum value: zero writes.
    assert!(!phase.reconcile(PureEqPhase::Running {
        step: "初始化".into(),
        pct: 10,
    }));
    // Same variant, only `pct` changes: neither `is_running` nor `step` fires.
    assert!(phase.reconcile(PureEqPhase::Running {
        step: "初始化".into(),
        pct: 50,
    }));
    cx.flush_reactive().unwrap();
    assert_eq!(running_tag_reads.load(Ordering::Relaxed), 1);
    assert_eq!(step_reads.load(Ordering::Relaxed), 1);

    // Different variant: replaces value and notifies `is_running`.
    assert!(phase.reconcile(PureEqPhase::Done(3, true)));
    cx.flush_reactive().unwrap();
    assert_eq!(running_tag_reads.load(Ordering::Relaxed), 2);
    assert!(!phase.reconcile(PureEqPhase::Done(3, true)));
    assert!(phase.reconcile(PureEqPhase::Done(4, true)));
    assert_eq!(phase.done_0().get_untracked(), 4);
    assert!(phase.reconcile(PureEqPhase::Idle));
    assert!(!phase.reconcile(PureEqPhase::Idle));

    // `reconcile_keyed` carries live fields and skips untouched rows.
    let changes = reconcile_keyed(
        list,
        |r| r.id,
        vec![
            ReconcileRow {
                id: 2,
                label: "二改".into(),
                live: 0,
            },
            ReconcileRow {
                id: 1,
                label: "一".into(),
                live: 0,
            },
        ],
        |stored, next| next.live = stored.live,
        |handle, _stored, next| {
            handle.reconcile(next);
        },
    );
    assert_eq!(changes.updated, 1);
    assert!(changes.reordered);
    assert_eq!(changes.inserted, 0);
    assert_eq!(changes.removed, 0);
    cx.flush_reactive().unwrap();
    assert_eq!(row_reads.load(Ordering::Relaxed), 1);
    assert_eq!(keyed.at(&1).live().get_untracked(), 42);
    assert_eq!(keyed.at(&2).live().get_untracked(), 99);
    assert_eq!(keyed.at(&2).label().get_untracked(), "二改");
}

#[derive(Clone, Debug, PartialEq, nana_ui_view_macros::Store)]
struct GenericStorePair<T, U> {
    eq_field: T,
    other: U,
}

#[test]
fn store_set_if_changed_reconcile_keyed_edges_and_generic_partial_eq() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Clone)]
    struct OpaqueNoEq(u32);

    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let parent = cx
        .create_component(document, Stack::column(0.0))
        .unwrap()
        .stable_id();
    let label_reads = Arc::new(AtomicUsize::new(0));
    let generic_reads = Arc::new(AtomicUsize::new(0));
    let item_reads = Arc::new(AtomicUsize::new(0));

    let row_cell = std::cell::Cell::new(None);
    let generic_partial_cell = std::cell::Cell::new(None);
    let generic_full_cell = std::cell::Cell::new(None);
    let list_cell = std::cell::Cell::new(None);

    cx.mount_view(parent, || {
        let row = store(ReconcileRow {
            id: 1,
            label: "初始".into(),
            live: 5,
        });
        let generic_partial = store(GenericStorePair {
            eq_field: String::from("a"),
            other: OpaqueNoEq(1),
        });
        let generic_full = store(GenericStorePair {
            eq_field: String::from("x"),
            other: 7u32,
        });
        let list = store(Vec::<ReconcileRow>::new());

        row_cell.set(Some(row));
        generic_partial_cell.set(Some(generic_partial));
        generic_full_cell.set(Some(generic_full));
        list_cell.set(Some(list));

        let lr = Arc::clone(&label_reads);
        let gr = Arc::clone(&generic_reads);
        let ir = Arc::clone(&item_reads);
        let keyed = list.keyed(|r| r.id);
        column().children((
            text(move || {
                lr.fetch_add(1, Ordering::Relaxed);
                row.label().get()
            }),
            text(move || {
                gr.fetch_add(1, Ordering::Relaxed);
                generic_partial.eq_field().get()
            }),
            text(move || {
                ir.fetch_add(1, Ordering::Relaxed);
                keyed
                    .at(&10)
                    .label()
                    .try_with(Clone::clone)
                    .unwrap_or_default()
            }),
        ))
    })
    .unwrap();
    let row = row_cell.get().unwrap();
    let generic_partial = generic_partial_cell.get().unwrap();
    let generic_full = generic_full_cell.get().unwrap();
    let list = list_cell.get().unwrap();
    cx.flush_reactive().unwrap();

    // `StorePath::set_if_changed` and free `view::set_if_changed`:
    assert!(!row.label().set_if_changed("初始".into()));
    assert!(!crate::view::set_if_changed(row.label(), "初始".into()));
    cx.flush_reactive().unwrap();
    assert_eq!(label_reads.load(Ordering::Relaxed), 1);

    assert!(row.label().set_if_changed("第一次".into()));
    cx.flush_reactive().unwrap();
    assert_eq!(label_reads.load(Ordering::Relaxed), 2);

    assert!(crate::view::set_if_changed(row.label(), "第二次".into()));
    cx.flush_reactive().unwrap();
    assert_eq!(label_reads.load(Ordering::Relaxed), 3);

    // Generic `#[derive(Store)]`: per-field reconcile compiles even when `U` is non-PartialEq.
    assert_eq!(generic_partial.other().with(|o| o.0), 1);
    assert!(!generic_partial.reconcile_eq_field("a".into()));
    assert!(generic_partial.reconcile_eq_field("b".into()));
    cx.flush_reactive().unwrap();
    assert_eq!(generic_reads.load(Ordering::Relaxed), 2);
    // And full `.reconcile` works when both type params implement `PartialEq`.
    assert!(!generic_full.reconcile(GenericStorePair {
        eq_field: "x".into(),
        other: 7,
    }));
    assert!(generic_full.reconcile(GenericStorePair {
        eq_field: "y".into(),
        other: 7,
    }));
    assert_eq!(generic_full.eq_field().get_untracked(), "y");

    // `reconcile_keyed`: empty -> empty is a no-op (`!any()`).
    let noop = reconcile_keyed(list, |r| r.id, vec![], |_, _| {}, |_, _, _| {});
    assert_eq!(noop, ListChanges::default());
    assert!(!noop.any());

    // `reconcile_keyed`: empty -> non-empty uses `replaced` path.
    let initial = reconcile_keyed(
        list,
        |r| r.id,
        vec![
            ReconcileRow {
                id: 10,
                label: "十".into(),
                live: 1,
            },
            ReconcileRow {
                id: 20,
                label: "二十".into(),
                live: 2,
            },
        ],
        |_, _| {},
        |_, _, _| {},
    );
    assert!(initial.replaced);
    assert_eq!(initial.inserted, 2);
    assert!(initial.any());

    // `reconcile_keyed`: identical list produces zero changes (`!any()`).
    let steady = reconcile_keyed(
        list,
        |r| r.id,
        vec![
            ReconcileRow {
                id: 10,
                label: "十".into(),
                live: 99,
            },
            ReconcileRow {
                id: 20,
                label: "二十".into(),
                live: 99,
            },
        ],
        |stored, next| next.live = stored.live,
        |h, _, next| {
            h.reconcile(next);
        },
    );
    assert!(!steady.any());

    // `reconcile_keyed`: remove key 20 + insert key 30.
    let mod_changes = reconcile_keyed(
        list,
        |r| r.id,
        vec![
            ReconcileRow {
                id: 10,
                label: "十".into(),
                live: 0,
            },
            ReconcileRow {
                id: 30,
                label: "三十".into(),
                live: 3,
            },
        ],
        |stored, next| next.live = stored.live,
        |h, _, next| {
            h.reconcile(next);
        },
    );
    assert_eq!(mod_changes.removed, 1);
    assert_eq!(mod_changes.inserted, 1);
    assert_eq!(mod_changes.updated, 0);
    assert!(!mod_changes.reordered);
    assert!(!mod_changes.replaced);
    assert!(mod_changes.any());

    // Writing to a removed keyed item returns `false`.
    let removed_handle = list.keyed(|r| r.id).at(&20);
    assert!(!removed_handle.label().set_if_changed("不会写".into()));

    // `reconcile_keyed`: duplicate keys trigger `replaced` path, carrying stored live fields.
    let dup_changes = reconcile_keyed(
        list,
        |r| r.id,
        vec![
            ReconcileRow {
                id: 10,
                label: "十".into(),
                live: 0,
            },
            ReconcileRow {
                id: 10,
                label: "重复十".into(),
                live: 0,
            },
        ],
        |stored, next| next.live = stored.live,
        |_, _, _| {},
    );
    assert!(dup_changes.replaced);
    assert_eq!(dup_changes.inserted, 2);
    assert!(dup_changes.any());
    assert_eq!(list.with(|v| v[0].live), 1);

    // Repeating identical duplicate-key snapshot is a no-op (`!any()`).
    let dup_noop = reconcile_keyed(
        list,
        |r| r.id,
        vec![
            ReconcileRow {
                id: 10,
                label: "十".into(),
                live: 0,
            },
            ReconcileRow {
                id: 10,
                label: "重复十".into(),
                live: 0,
            },
        ],
        |stored, next| next.live = stored.live,
        |_, _, _| {},
    );
    assert!(!dup_noop.any());
}
