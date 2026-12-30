use super::*;
use crate::{
    AppContext, Button, Checkbox, DocumentId, Entity, LayoutViewport, LengthSpec, StableNodeId,
    Stack, Text, TextChanged, TextInput,
};

fn setup() -> (AppContext, DocumentId, StableNodeId) {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let parent = cx.create_component(document, Stack::column(0.0)).unwrap();
    (cx, document, parent.stable_id())
}

fn node<C: crate::ComponentView>(cx: &AppContext, root: StableNodeId, path: &str) -> Entity<C> {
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

fn delta(before: ReactiveStats) -> ReactiveStats {
    let now = reactive_stats();
    ReactiveStats {
        signals: now.signals.wrapping_sub(before.signals),
        effects: now.effects.wrapping_sub(before.effects),
        scopes: now.scopes.wrapping_sub(before.scopes),
        signal_writes: now.signal_writes - before.signal_writes,
        effects_run: now.effects_run - before.effects_run,
        flushes: now.flushes - before.flushes,
        nodes_patched: now.nodes_patched - before.nodes_patched,
        commits: now.commits - before.commits,
        static_deps_mismatches: now.static_deps_mismatches - before.static_deps_mismatches,
    }
}

fn counter() -> impl IntoView {
    let count = signal(0u64);
    column()
        .gap(12.0)
        .children((
            crate::text!("计数 {count}").key("value"),
            button("加一")
                .key("inc")
                .on_activate(move || count.update(|c| *c += 1)),
        ))
        .key("counter")
}

#[test]
fn sfc_source_site_is_exposed_without_changing_rust_locations() {
    let (mut cx, _, parent) = setup();
    let value = signal(String::from("a"));
    static SOURCE: ViewSource = ViewSource {
        element: SourceLocation::new("View.vue", 3, 5),
        fields: &[("value", SourceLocation::new("View.vue", 3, 12))],
    };
    let view = cx
        .mount_view(parent, || text(value).source_site(&SOURCE))
        .unwrap();
    let info = cx.view_bindings(view.roots()[0]).expect("binding info");
    assert_eq!(info.source, Some(SourceLocation::new("View.vue", 3, 5)));
    assert_eq!(
        info.source_fields[0].1,
        SourceLocation::new("View.vue", 3, 12)
    );
    assert_eq!(info.element.file(), file!());
    assert_eq!(info.fields[0].1.file(), file!());
}

#[test]
fn a_click_updates_exactly_the_bound_node_in_one_commit() {
    let (mut cx, _, parent) = setup();
    let view = cx.mount_view(parent, counter).unwrap();
    let root = view.roots()[0];
    let value = node::<Text>(&cx, root, "value");
    let inc = node::<Button>(&cx, root, "inc");
    assert_eq!(text_of(&cx, value), "计数 0");

    let before = reactive_stats();
    cx.activate_button(inc).unwrap();
    cx.flush_reactive().unwrap();
    let delta = delta(before);
    assert_eq!(text_of(&cx, value), "计数 1");
    assert_eq!(delta.nodes_patched, 1);
    assert_eq!(delta.commits, 1);
    assert_eq!(delta.effects_run, 1);
}

#[test]
fn a_frame_flushes_writes_made_outside_input() {
    let (mut cx, _, parent) = setup();
    let count = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let value = signal(1);
            count.set(Some(value));
            text!("{value}").key("value")
        })
        .unwrap();
    let value = Entity::<Text>::from_stable_id(view.roots()[0]);
    count.get().unwrap().set(2);
    assert!(cx.has_pending_reactive());
    cx.take_system_work();
    assert_eq!(text_of(&cx, value), "2");
    assert!(!cx.has_pending_reactive());
}

#[test]
fn a_flush_with_nothing_written_runs_nothing() {
    let (mut cx, _, parent) = setup();
    cx.mount_view(parent, counter).unwrap();
    let before = reactive_stats();
    cx.flush_reactive().unwrap();
    cx.take_system_work();
    assert_eq!(delta(before).effects_run, 0);
}

#[test]
fn constant_props_create_no_effect() {
    let (mut cx, _, parent) = setup();
    let before = reactive_stats();
    cx.mount_view(parent, || {
        column()
            .gap(4.0)
            .children((text("静态"), button("按钮").disabled(true)))
    })
    .unwrap();
    let delta = delta(before);
    assert_eq!(delta.effects, 0);
    assert_eq!(delta.signals, 0);
}

#[test]
fn a_hundred_bound_nodes_commit_once() {
    let (mut cx, _, parent) = setup();
    let shared = std::cell::Cell::new(None);
    cx.mount_view(parent, || {
        let count = signal(0);
        shared.set(Some(count));
        column().children(
            (0..100)
                .map(move |_| text(count.map(|c| c.to_string())))
                .collect::<Vec<_>>(),
        )
    })
    .unwrap();
    let before = reactive_stats();
    shared.get().unwrap().set(7);
    cx.flush_reactive().unwrap();
    let delta = delta(before);
    assert_eq!(delta.nodes_patched, 100);
    assert_eq!(delta.commits, 1);
}

#[test]
fn three_bindings_on_one_node_stage_it_once() {
    let (mut cx, _, parent) = setup();
    let signals = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let label = signal(String::from("保存"));
            let disabled = signal(false);
            let loading = signal(false);
            signals.set(Some((label, disabled, loading)));
            button(label).disabled(disabled).loading(loading)
        })
        .unwrap();
    let (label, disabled, loading) = signals.get().unwrap();
    let before = reactive_stats();
    label.set("保存中".into());
    disabled.set(true);
    loading.set(true);
    cx.flush_reactive().unwrap();
    let delta = delta(before);
    assert_eq!(delta.effects_run, 1, "one merged effect per node");
    assert_eq!(delta.nodes_patched, 1);
    assert_eq!(delta.commits, 1);
    let button = Entity::<Button>::from_stable_id(view.roots()[0]);
    let state = cx
        .read(button, |b| (b.label.clone(), b.disabled, b.loading))
        .unwrap();
    assert_eq!(state, ("保存中".into(), true, true));
}

#[derive(Clone)]
struct Todo {
    id: u32,
    title: Signal<String>,
}

#[test]
fn a_keyed_list_keeps_row_identity_through_insert_remove_and_reorder() {
    let (mut cx, _, parent) = setup();
    let items = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let todos = signal(
                (1..=3)
                    .map(|id| Todo {
                        id,
                        title: signal(format!("任务 {id}")),
                    })
                    .collect::<Vec<_>>(),
            );
            items.set(Some(todos));
            each(todos, |todo| todo.id, |todo| text(todo.title))
        })
        .unwrap();
    let todos = items.get().unwrap();
    let list = parent;
    let initial = children(&cx, list);
    assert_eq!(initial.len(), 3);

    // Reorder: same nodes, new order.
    todos.update(|list| list.reverse());
    cx.flush_reactive().unwrap();
    let reversed = children(&cx, list);
    assert_eq!(reversed, initial.iter().rev().copied().collect::<Vec<_>>());

    // Remove the middle row, insert a new one at the front.
    let fresh = view_scope_signal("任务 9");
    todos.update(|list| {
        list.remove(1);
        list.insert(
            0,
            Todo {
                id: 9,
                title: fresh,
            },
        );
    });
    cx.flush_reactive().unwrap();
    let after = children(&cx, list);
    assert_eq!(after.len(), 3);
    assert_eq!(&after[1..], &[reversed[0], reversed[2]]);
    assert!(
        !cx.world().contains(reversed[1]),
        "removed row is despawned"
    );
    assert_eq!(text_of(&cx, Entity::from_stable_id(after[0])), "任务 9");
}

#[test]
fn a_keyed_list_builds_the_first_item_of_a_repeated_key_and_skips_the_rest() {
    let (mut cx, _, parent) = setup();
    let items = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let list = signal(vec![(1u32, "a"), (2, "b"), (1, "c")]);
            items.set(Some(list));
            each(list, |item| item.0, |item| text(item.1))
        })
        .unwrap();
    let list = parent;
    let label = |cx: &AppContext, id: StableNodeId| text_of(cx, Entity::from_stable_id(id));
    let built = children(&cx, list);
    assert_eq!(
        built.iter().map(|id| label(&cx, *id)).collect::<Vec<_>>(),
        ["a", "b"],
        "the second item keyed 1 is skipped"
    );

    // A repeated key that is new builds once; the built row keeps its node.
    let items = items.get().unwrap();
    items.set(vec![(3, "d"), (1, "e"), (3, "f"), (2, "g")]);
    cx.flush_reactive().unwrap();
    let after = children(&cx, list);
    assert_eq!(after.len(), 3);
    assert_eq!(&after[1..], &[built[0], built[1]]);
    assert_eq!(label(&cx, after[0]), "d");
    assert_eq!(label(&cx, after[1]), "a", "kept rows are not rebuilt");
}

/// A signal owned by no scope, like application state created at startup.
fn view_scope_signal(value: &str) -> Signal<String> {
    signal(value.to_owned())
}

#[test]
fn a_row_field_change_does_not_rerun_the_list() {
    let (mut cx, _, parent) = setup();
    let items = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let todos = signal(
                (1..=200)
                    .map(|id| Todo {
                        id,
                        title: signal(format!("任务 {id}")),
                    })
                    .collect::<Vec<_>>(),
            );
            items.set(Some(todos));
            each(todos, |todo| todo.id, |todo| text(todo.title))
        })
        .unwrap();
    let todos = items.get().unwrap();
    let before = reactive_stats();
    todos.with_untracked(|list| list[57].title.set("改过".into()));
    cx.flush_reactive().unwrap();
    let delta = delta(before);
    assert_eq!(delta.effects_run, 1, "only the row's text binding ran");
    assert_eq!(delta.nodes_patched, 1);
    let row = children(&cx, parent)[57];
    assert_eq!(text_of(&cx, Entity::from_stable_id(row)), "改过");
}

#[test]
fn when_builds_and_drops_its_branch_and_disposes_its_scope() {
    let (mut cx, _, parent) = setup();
    let flag = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let open = signal(false);
            flag.set(Some(open));
            when(open, || {
                let local = signal(1);
                text!("打开 {local}")
            })
            .otherwise(|| text("关闭"))
        })
        .unwrap();
    let open = flag.get().unwrap();
    let block = parent;
    let closed = children(&cx, block);
    assert_eq!(text_of(&cx, Entity::from_stable_id(closed[0])), "关闭");
    let baseline = reactive_stats();

    open.set(true);
    cx.flush_reactive().unwrap();
    let opened = children(&cx, block);
    assert_eq!(opened.len(), 1);
    assert!(!cx.world().contains(closed[0]));
    assert_eq!(text_of(&cx, Entity::from_stable_id(opened[0])), "打开 1");

    open.set(false);
    cx.flush_reactive().unwrap();
    assert!(!cx.world().contains(opened[0]));
    let back = reactive_stats();
    assert_eq!(
        (back.signals, back.effects, back.scopes),
        (baseline.signals, baseline.effects, baseline.scopes),
        "the dropped branch released its signal, effect and scope"
    );
}

#[test]
fn unmount_releases_every_signal_effect_scope_and_handler() {
    let (mut cx, _, parent) = setup();
    let handlers = cx.event_handler_count();
    let before = reactive_stats();
    let view = cx
        .mount_view(parent, || {
            let todos = signal(vec![1u32, 2, 3]);
            let open = signal(true);
            column().children((
                counter(),
                each(todos, |id| *id, |id| text(format!("{id}"))),
                when(open, || text("x")),
            ))
        })
        .unwrap();
    assert!(cx.event_handler_count() > handlers);
    view.unmount(&mut cx).unwrap();
    let after = reactive_stats();
    assert_eq!(
        (after.signals, after.effects, after.scopes),
        (before.signals, before.effects, before.scopes)
    );
    assert_eq!(cx.event_handler_count(), handlers);
    assert!(children(&cx, parent).is_empty());
}

#[test]
fn despawning_a_mounted_root_disposes_the_view() {
    let (mut cx, _, parent) = setup();
    let before = reactive_stats();
    let view = cx.mount_view(parent, counter).unwrap();
    let mut despawn = crate::MutationQueue::new();
    despawn.despawn_subtree(view.roots()[0]);
    cx.commit_mutations(despawn).unwrap();
    let after = reactive_stats();
    assert_eq!(
        (after.signals, after.effects, after.scopes),
        (before.signals, before.effects, before.scopes)
    );
}

#[test]
fn dropping_the_context_releases_its_views() {
    let before = reactive_stats();
    {
        let (mut cx, _, parent) = setup();
        cx.mount_view(parent, counter).unwrap();
        cx.mount_view(parent, || {
            each(signal(vec![1u8, 2]), |n| *n, |n| text(format!("{n}")))
        })
        .unwrap();
    }
    let after = reactive_stats();
    assert_eq!(
        (after.signals, after.effects, after.scopes),
        (before.signals, before.effects, before.scopes)
    );
}

#[test]
fn models_write_back_through_their_signal() {
    let (mut cx, _, parent) = setup();
    let signals = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let name = signal(String::new());
            let agreed = signal(false);
            signals.set(Some((name, agreed)));
            column().children((
                text_input().model(name).key("name"),
                checkbox("同意").model(agreed).key("agreed"),
            ))
        })
        .unwrap();
    let (name, agreed) = signals.get().unwrap();
    let root = view.roots()[0];

    let input = node::<TextInput>(&cx, root, "name");
    cx.update_component(input, |field, cx| {
        field.state.replace_value("小明");
        cx.emit(TextChanged {
            value: field.state.value.clone(),
            selection: field.state.selection,
        });
    })
    .unwrap();
    let before = reactive_stats();
    cx.flush_reactive().unwrap();
    assert_eq!(name.get_untracked(), "小明");
    assert_eq!(
        delta(before).nodes_patched,
        0,
        "echoing the edit back leaves the field alone"
    );

    let check = node::<Checkbox>(&cx, root, "agreed");
    cx.toggle_checkbox(check).unwrap();
    cx.flush_reactive().unwrap();
    assert!(agreed.get_untracked());
}

#[test]
fn visible_takes_a_node_out_of_layout_without_dropping_it() {
    let (mut cx, document, parent) = setup();
    let flag = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let shown = signal(true);
            flag.set(Some(shown));
            column().children((
                widget(Stack::column(0.0).with_layout(|l| l.height = Some(LengthSpec::Px(40.0))))
                    .visible(shown)
                    .key("first"),
                widget(Stack::column(0.0).with_layout(|l| l.height = Some(LengthSpec::Px(40.0))))
                    .key("second"),
            ))
        })
        .unwrap();
    let root = view.roots()[0];
    let first = cx.resolve_assembly_path(root, "first").unwrap();
    let second = cx.resolve_assembly_path(root, "second").unwrap();
    let viewport = LayoutViewport::new(320.0, 240.0);
    cx.layout_document(document, viewport).unwrap();
    let top = cx.world().layout_box(first).unwrap().y;
    assert_eq!(cx.world().layout_box(second).unwrap().y, top + 40.0);

    flag.get().unwrap().set(false);
    cx.flush_reactive().unwrap();
    cx.layout_document(document, viewport).unwrap();
    assert!(cx.world().contains(first));
    assert_eq!(cx.world().layout_box(second).unwrap().y, top);
}

#[test]
fn computed_props_follow_their_inputs() {
    let (mut cx, _, parent) = setup();
    let source = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let items = signal(vec![1, 2, 3]);
            source.set(Some(items));
            let total = computed(move || items.with(|v| v.iter().sum::<i32>()));
            text!("合计 {total}")
        })
        .unwrap();
    let text = Entity::<Text>::from_stable_id(view.roots()[0]);
    assert_eq!(text_of(&cx, text), "合计 6");
    source.get().unwrap().update(|v| v.push(4));
    cx.flush_reactive().unwrap();
    assert_eq!(text_of(&cx, text), "合计 10");
}

#[test]
fn effects_that_requeue_each_other_stop_at_the_round_limit() {
    let (mut cx, _, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            let ping = signal(0u64);
            watch_effect(move || {
                let value = ping.get();
                ping.set(value + 1);
            });
            text("x")
        })
        .unwrap();
    cx.flush_reactive().unwrap();
    assert!(
        !cx.has_pending_reactive(),
        "the rest of the queue was dropped"
    );
    view.unmount(&mut cx).unwrap();
}

#[cfg(feature = "reactive-trace")]
#[test]
fn why_updated_names_the_write_that_caused_a_patch() {
    let (mut cx, _, parent) = setup();
    let view = cx.mount_view(parent, counter).unwrap();
    let root = view.roots()[0];
    let value = node::<Text>(&cx, root, "value");
    let inc = node::<Button>(&cx, root, "inc");
    cx.activate_button(inc).unwrap();
    cx.flush_reactive().unwrap();
    let why = cx
        .why_updated(value.stable_id())
        .expect("value was patched");
    assert_eq!(why.bindings.len(), 1);
    assert_eq!(why.bindings[0].0, "Text.value");
    assert_eq!(why.causes.len(), 1);
    assert_eq!(why.causes[0].written_at.file(), file!());
    assert!(why.causes[0].signal_created.is_some());
}

#[test]
fn a_routed_click_flushes_its_bindings_and_invalidates_the_frame() {
    use nana_ui_input::PointerPhase;

    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let view = cx.mount_view_root(document, counter).unwrap();
    let root = view.roots()[0];
    let value = node::<Text>(&cx, root, "value");
    let inc = node::<Button>(&cx, root, "inc");
    cx.layout_document(document, LayoutViewport::new(320.0, 240.0))
        .unwrap();
    cx.take_system_work();
    cx.rebuild_hit_test(document);
    let target = cx.world().layout_box(inc.stable_id()).unwrap();
    let (x, y) = (
        target.x + target.width / 2.0,
        target.y + target.height / 2.0,
    );

    let mut input = crate::HeadlessInput::bind(&mut cx, document);
    input.pointer(&mut cx, PointerPhase::Down, x, y).unwrap();
    let up = input.pointer(&mut cx, PointerPhase::Up, x, y).unwrap();
    assert_eq!(text_of(&cx, value), "计数 1");
    assert!(up.invalidated_work);
    assert!(!cx.has_pending_reactive());
}

#[test]
fn an_activate_handler_reads_the_modifiers_its_click_held() {
    use nana_ui_input::{InputModifiers, InputPayload, PointerInput, PointerPhase};

    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let press = std::cell::Cell::new(None);
    let sink = std::sync::Arc::clone(&heard);
    cx.mount_view_root(document, || {
        let button_ref = entity_ref::<Button>();
        press.set(Some(button_ref));
        column().children((button("按").entity_ref(button_ref).on_cx(
            move |_: &mut Button, _: &crate::Activate, cx| {
                sink.lock().unwrap().push(cx.modifiers().control);
            },
        ),))
    })
    .unwrap();
    let press = press.get().unwrap().get().unwrap();
    cx.layout_document(document, LayoutViewport::new(320.0, 240.0))
        .unwrap();
    cx.rebuild_hit_test(document);
    let target = cx.world().layout_box(press.stable_id()).unwrap();
    let (x, y) = (
        target.x + target.width / 2.0,
        target.y + target.height / 2.0,
    );
    let mut input = crate::HeadlessInput::bind(&mut cx, document);
    for control in [true, false] {
        for phase in [PointerPhase::Down, PointerPhase::Up] {
            let mut pointer = PointerInput::mouse(phase, x, y);
            pointer.modifiers = InputModifiers {
                control,
                ..InputModifiers::empty()
            };
            input
                .route(&mut cx, InputPayload::Pointer(pointer))
                .unwrap();
        }
    }
    // a press outside routing (an accessibility action) holds none
    cx.activate_button(press).unwrap();
    assert_eq!(*heard.lock().unwrap(), [true, false, false]);
}

/// It waits for bindings and branches alike, keeps the flush pending by
/// itself, and what it writes shows in the same flush.
#[test]
fn after_flush_sees_what_every_earlier_write_changed() {
    let (mut cx, _, parent) = setup();
    let set = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let (open, name) = (signal(false), signal(String::from("旧")));
            set.set(Some((open, name)));
            column().children((text(name), when(open, || text("里面"))))
        })
        .unwrap();
    let column = view.roots()[0];
    let (open, name) = set.get().unwrap();
    let handle = cx.after_flush();
    assert!(!cx.has_pending_reactive());
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = std::rc::Rc::clone(&seen);
    open.set(true);
    name.set("新".into());
    handle.run(move |cx| {
        let children = cx.world().node(column).unwrap().children.to_vec();
        let first = Entity::from_stable_id(children[0]);
        sink.borrow_mut().push((children.len(), text_of(cx, first)));
        name.set("更新".into());
    });
    cx.flush_reactive().unwrap();
    assert_eq!(*seen.borrow(), [(2, "新".to_owned())]);
    let first = cx.world().node(column).unwrap().children[0];
    let first = Entity::from_stable_id(first);
    assert_eq!(text_of(&cx, first), "更新");
    assert!(!cx.has_pending_reactive());

    // Another context's flush leaves it alone; without a write it is due.
    let sink = std::rc::Rc::clone(&seen);
    handle.run(move |_| sink.borrow_mut().clear());
    AppContext::new().flush_reactive().unwrap();
    assert!(cx.has_pending_reactive() && !seen.borrow().is_empty());
    cx.flush_reactive().unwrap();
    assert!(seen.borrow().is_empty());
}

/// Each callback may write and ask again, as a script's `await nextTick()`
/// in a loop does: every write shows, over as many flushes as it takes.
#[test]
fn after_flush_callbacks_that_follow_each_other_lose_no_write() {
    fn next(at: usize, rows: std::rc::Rc<Vec<crate::view::Signal<String>>>, handle: AfterFlush) {
        handle.run(move |_| {
            let Some(row) = rows.get(at) else { return };
            row.set("完成".into());
            next(at + 1, rows, handle);
        });
    }
    let (mut cx, _, parent) = setup();
    let made = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = std::rc::Rc::clone(&made);
    let view = cx
        .mount_view(parent, move || {
            let rows: Vec<_> = (0..100).map(|_| signal(String::from("待办"))).collect();
            sink.borrow_mut().clone_from(&rows);
            column().children(rows.into_iter().map(text).collect::<Vec<_>>())
        })
        .unwrap();
    next(0, std::rc::Rc::new(made.take()), cx.after_flush());
    for _ in 0..4 {
        cx.flush_reactive().unwrap();
    }
    assert!(!cx.has_pending_reactive());
    let column = view.roots()[0];
    for row in children(&cx, column) {
        assert_eq!(text_of(&cx, Entity::from_stable_id(row)), "完成");
    }
}

#[derive(Clone, PartialEq, Debug)]
struct Theme(&'static str);

#[test]
fn provided_values_reach_rows_and_branches_built_later() {
    let (mut cx, _, parent) = setup();
    let source = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            provide(Theme("深色"));
            let rows = signal(vec![1u32]);
            let open = signal(false);
            source.set(Some((rows, open)));
            let label = |tag: &str| {
                let theme = use_context::<Theme>().map_or("无", |theme| theme.0);
                text(format!("{tag} {theme}"))
            };
            column().children((
                each(rows, |n| *n, move |n| label(&format!("行{n}"))),
                when(open, move || {
                    provide(Theme("浅色"));
                    column().children((label("分支"),))
                }),
            ))
        })
        .unwrap();
    let (rows, open) = source.get().unwrap();
    rows.update(|list| list.push(2));
    open.set(true);
    cx.flush_reactive().unwrap();
    let root = view.roots()[0];
    let [row1, row2, branch_col] = children(&cx, root)[..] else {
        panic!("two rows directly in column and the branch column");
    };
    let texts: Vec<String> = [row1, row2]
        .into_iter()
        .map(|id| text_of(&cx, Entity::from_stable_id(id)))
        .collect();
    assert_eq!(
        texts,
        ["行1 深色", "行2 深色"],
        "a row built later still sees the mount's value"
    );
    let branch = children(&cx, branch_col)[0];
    assert_eq!(
        text_of(&cx, Entity::from_stable_id(branch)),
        "分支 浅色",
        "the nearest provider wins"
    );
    assert_eq!(
        use_context::<Theme>(),
        None,
        "outside any scope nothing is provided"
    );
}

#[test]
fn a_context_provides_to_every_view_mounted_on_it() {
    let before = reactive_stats();
    {
        let (mut cx, document, parent) = setup();
        let label = || text(use_context::<Theme>().map_or("无", |theme| theme.0));
        let shown = |cx: &AppContext, view: &crate::MountedView| {
            text_of(cx, Entity::from_stable_id(view.roots()[0]))
        };
        cx.provide(Theme("浅色"));
        cx.provide(Theme("深色"));

        let under = cx.mount_view(parent, label).unwrap();
        let root = cx.mount_view_root(document, label).unwrap();
        let detached = cx.mount_view_detached(document, label).unwrap();
        for view in [&under, &root, &detached] {
            assert_eq!(shown(&cx, view), "深色", "the last value provided");
        }

        let open = std::cell::Cell::new(None);
        cx.mount_view(parent, || {
            let shows = signal(false);
            open.set(Some(shows));
            when(shows, label)
        })
        .unwrap();
        open.get().unwrap().set(true);
        cx.flush_reactive().unwrap();
        let branch = *children(&cx, parent).last().unwrap();
        assert_eq!(text_of(&cx, Entity::from_stable_id(branch)), "深色");

        let own = cx
            .mount_view(parent, || {
                provide(Theme("自带"));
                label()
            })
            .unwrap();
        assert_eq!(shown(&cx, &own), "自带", "the nearest provider wins");

        let (mut other, _, other_parent) = setup();
        let view = other.mount_view(other_parent, label).unwrap();
        assert_eq!(shown(&other, &view), "无", "each context has its own");
        assert_eq!(use_context::<Theme>(), None);
    }
    let after = reactive_stats();
    assert_eq!(
        (after.signals, after.effects, after.scopes),
        (before.signals, before.effects, before.scopes),
        "dropping the context releases what it provided"
    );
}

#[test]
fn a_constant_prop_is_written_once_and_binds_nothing() {
    let (mut cx, _, parent) = setup();
    let before = reactive_stats();
    let view = cx
        .mount_view(parent, || {
            let title = constant(String::from("标题"));
            column().children((text(title), text!("副 {title}")))
        })
        .unwrap();
    let delta = delta(before);
    assert_eq!(delta.signals, 1, "the constant's cell");
    assert_eq!(
        delta.effects, 1,
        "only the interpolation closure, which reads no dependency"
    );
    let root = view.roots()[0];
    let kids = children(&cx, root);
    assert_eq!(text_of(&cx, Entity::from_stable_id(kids[0])), "标题");
    assert_eq!(text_of(&cx, Entity::from_stable_id(kids[1])), "副 标题");
    view.unmount(&mut cx).unwrap();
    assert_eq!(reactive_stats().signals - before.signals, 0);
}

#[cfg(debug_assertions)]
#[test]
fn a_checked_binding_reports_reads_outside_its_declared_dependencies() {
    let (mut cx, _, parent) = setup();
    let signals = std::cell::Cell::new(None);
    cx.mount_view(parent, || {
        let declared = signal(1);
        let hidden = signal(2);
        let doubled = computed(move || declared.get() * 2);
        signals.set(Some((declared, hidden)));
        column().children((
            text(__checked("ok", [declared.dep()], move || {
                declared.get().to_string()
            })),
            text(__checked("wrong", [declared.dep()], move || {
                (declared.get() + hidden.get()).to_string()
            })),
            // Recomputing `doubled` reads `declared` in its own frame.
            text(__checked("computed", [doubled.dep()], move || {
                doubled.get().to_string()
            })),
        ))
    })
    .unwrap();
    let before = reactive_stats();
    let (declared, _) = signals.get().unwrap();
    declared.set(5);
    cx.flush_reactive().unwrap();
    assert_eq!(
        reactive_stats().static_deps_mismatches - before.static_deps_mismatches,
        1,
        "only the binding that read `hidden` is reported"
    );
}

#[test]
fn a_component_key_names_its_root_over_the_root_s_own() {
    let (mut cx, _, parent) = setup();
    let item = |label: &'static str| text(label).key("inner");
    let view = cx
        .mount_view(parent, move || {
            column().children((keyed("a", item("A")), keyed("b", item("B")), text("C")))
        })
        .unwrap();
    let root = view.roots()[0];
    assert_eq!(text_of(&cx, node(&cx, root, "a")), "A");
    assert_eq!(text_of(&cx, node(&cx, root, "b")), "B");
    assert_eq!(children(&cx, root).len(), 3);
    assert!(cx.resolve_assembly_path(root, "inner").is_none());
}

#[test]
fn on_mount_runs_once_the_nodes_are_in_the_tree() {
    use std::sync::{Arc, Mutex};
    let (mut cx, _, parent) = setup();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let shown_flag = std::cell::Cell::new(None);
    let (log, flag) = (Arc::clone(&seen), &shown_flag);
    cx.mount_view(parent, move || {
        let shown = signal(false);
        flag.set(Some(shown));
        let (outer, inner) = (Arc::clone(&log), Arc::clone(&log));
        on_mount(move |_| outer.lock().unwrap().push("mount"));
        column().children(when(shown, move || {
            let inner = Arc::clone(&inner);
            let node = node_ref();
            // The node is built and placed under its container by now.
            on_mount(move |cx| {
                let id = node.get_untracked().expect("the ref is set when built");
                if cx.world().node(id).is_some_and(|n| n.parent.is_some()) {
                    inner.lock().unwrap().push("branch");
                }
            });
            text("shown").node_ref(node)
        }))
    })
    .unwrap();
    assert_eq!(*seen.lock().unwrap(), ["mount"]);
    let shown = shown_flag.get().unwrap();
    shown.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(*seen.lock().unwrap(), ["mount", "branch"]);
    shown.set(false);
    cx.flush_reactive().unwrap();
    shown.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        ["mount", "branch", "branch"],
        "a rebuilt branch mounts again"
    );
}

/// A panel takes the focus as it shows: the first stop under its root that
/// Tab would reach, past what is disabled, each time its branch is built.
#[test]
fn focus_first_in_focuses_the_first_stop_of_a_view_as_it_mounts() {
    let (mut cx, document, parent) = setup();
    let shown_flag = std::cell::Cell::new(None);
    let flag = &shown_flag;
    let (outside, apply) = (node_ref(), node_ref());
    cx.mount_view(parent, move || {
        let shown = signal(false);
        flag.set(Some(shown));
        column().children((
            button("Outside").node_ref(outside),
            when(shown, move || {
                let panel = node_ref();
                focus_first_in(panel);
                column().node_ref(panel).children((
                    text("Layers"),
                    button("Locked").disabled(true),
                    button("Apply").node_ref(apply),
                    button("Cancel"),
                ))
            }),
        ))
    })
    .unwrap();
    let outside = outside.get_untracked().unwrap();
    assert!(cx.focus_node(document, outside).unwrap());

    let shown = shown_flag.get().unwrap();
    shown.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(cx.world().focused(document), apply.get_untracked());

    shown.set(false);
    cx.flush_reactive().unwrap();
    assert!(cx.focus_node(document, outside).unwrap());
    shown.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(
        cx.world().focused(document),
        apply.get_untracked(),
        "a rebuilt branch takes the focus again"
    );
}

#[test]
fn a_checkbox_without_text_still_says_what_it_marks() {
    let (mut cx, _, parent) = setup();
    let named = signal(None::<std::sync::Arc<str>>);
    let view = cx
        .mount_view(parent, move || {
            column().children((
                checkbox("可见文字").accessible_name(named).key("both"),
                checkbox("")
                    .accessible_name(Some(std::sync::Arc::from("选中「塞拉」")))
                    .key("bare"),
            ))
        })
        .unwrap();
    let root = view.roots()[0];
    let spoken = |cx: &AppContext, key| {
        let id = node::<Checkbox>(cx, root, key).stable_id();
        cx.world().accessible_label_arc(id)
    };
    assert_eq!(spoken(&cx, "both").as_deref(), Some("可见文字"));
    assert_eq!(spoken(&cx, "bare").as_deref(), Some("选中「塞拉」"));
    let bare = node::<Checkbox>(&cx, root, "bare").stable_id();
    assert_eq!(cx.world().text(bare), Some(""), "the name is never drawn");

    named.set(Some("另一个名称".into()));
    cx.flush_reactive().unwrap();
    assert_eq!(spoken(&cx, "both").as_deref(), Some("另一个名称"));
}

#[test]
fn table_controls_bind_their_fields_and_model_both_ways() {
    use crate::{Select, SelectChanged, SelectOption, Switch, ToggleChanged};
    let (mut cx, _, parent) = setup();
    let signals = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let on = signal(false);
            let amount = signal(2.0f64);
            let choice: Signal<Option<std::sync::Arc<str>>> = signal(None);
            let activated = signal(0u32);
            signals.set(Some((on, amount, choice, activated)));
            column().children((
                switch("通知").model(on).key("switch"),
                select()
                    .options(vec![
                        SelectOption::new("a", "甲"),
                        SelectOption::new("b", "乙"),
                    ])
                    .model(choice)
                    .key("select"),
                list_item("行")
                    .on_activate(move || activated.update(|n| *n += 1))
                    .key("item"),
                progress(10.0).value(move || amount.get()).key("progress"),
            ))
        })
        .unwrap();
    let root = view.roots()[0];
    let (on, amount, choice, activated) = signals.get().unwrap();

    // signal → field
    on.set(true);
    amount.set(7.0);
    choice.set(Some("b".into()));
    cx.flush_reactive().unwrap();
    assert!(
        cx.read(node::<Switch>(&cx, root, "switch"), |s| s.checked)
            .unwrap()
    );
    assert_eq!(
        cx.read(node::<Select>(&cx, root, "select"), |s| s.value.clone())
            .unwrap()
            .as_deref(),
        Some("b")
    );
    assert_eq!(
        cx.read(node::<crate::Progress>(&cx, root, "progress"), |p| p.value)
            .unwrap(),
        7.0
    );

    // event → signal
    cx.update_component(node::<Switch>(&cx, root, "switch"), |_, cx| {
        cx.emit(ToggleChanged { checked: false })
    })
    .unwrap();
    cx.update_component(node::<Select>(&cx, root, "select"), |_, cx| {
        cx.emit(SelectChanged { value: "a".into() })
    })
    .unwrap();
    cx.activate_node(node::<crate::ListItem>(&cx, root, "item").stable_id())
        .unwrap();
    cx.flush_reactive().unwrap();
    assert!(!on.get_untracked());
    assert_eq!(choice.get_untracked().as_deref(), Some("a"));
    assert_eq!(activated.get_untracked(), 1);
}

/// `on_toggle` hears the select's menu open and close, once each.
#[test]
fn a_select_element_hears_its_menu_open_and_close() {
    use crate::{Select, SelectOption, SelectToggled};
    let (mut cx, _, parent) = setup();
    let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = std::sync::Arc::clone(&heard);
    let view = cx
        .mount_view(parent, move || {
            let sink = std::sync::Arc::clone(&sink);
            column().children((select()
                .options(vec![SelectOption::new("a", "甲")])
                .on_toggle(move |event: &SelectToggled| sink.lock().unwrap().push(event.open))
                .key("select"),))
        })
        .unwrap();
    let select = node::<Select>(&cx, view.roots()[0], "select");
    cx.update_component(select, |select, _| {
        select.toggle_open();
    })
    .unwrap();
    cx.update_component(select, |select, _| select.close())
        .unwrap();
    assert_eq!(*heard.lock().unwrap(), [true, false]);
}

/// The progress element sets its rail and turns indeterminate like any
/// other field: a bare literal for the thickness, roles for the track and
/// the fill, and a signal that makes the bar indeterminate and back.
#[test]
fn a_progress_element_binds_its_rail_and_whether_it_is_indeterminate() {
    use nana_ui_core::SemanticColorRole::{Accent, BorderSoft};
    let (mut cx, _, parent) = setup();
    let unknown = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let busy = signal(true);
            unknown.set(Some(busy));
            column().children(
                progress(1.0)
                    .indeterminate(move || busy.get())
                    .thickness(3.0)
                    .track(BorderSoft)
                    .fill(Accent)
                    .key("progress"),
            )
        })
        .unwrap();
    let bar = node::<crate::Progress>(&cx, view.roots()[0], "progress");
    let read = |cx: &AppContext| {
        cx.read(bar, |bar| {
            (bar.indeterminate, bar.thickness, bar.track, bar.fill)
        })
        .unwrap()
    };
    assert_eq!(read(&cx), (true, Some(3.0), Some(BorderSoft), Some(Accent)));

    unknown.get().unwrap().set(false);
    cx.flush_reactive().unwrap();
    assert!(!read(&cx).0);
}

#[test]
fn value_events_hand_their_handler_the_event_without_annotation() {
    use crate::{Switch, ToggleChanged};
    let (mut cx, _, parent) = setup();
    let seen = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let last = signal(None::<bool>);
            seen.set(Some(last));
            switch("通知")
                .on_change(move |e| last.set(Some(e.checked)))
                .key("switch")
        })
        .unwrap();
    let switch = Entity::<Switch>::from_stable_id(view.roots()[0]);
    cx.update_component(switch, |_, cx| cx.emit(ToggleChanged { checked: true }))
        .unwrap();
    cx.flush_reactive().unwrap();
    assert_eq!(seen.get().unwrap().get_untracked(), Some(true));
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

fn mount_board(cx: &mut AppContext, parent: StableNodeId, n: u64) -> (Store<Board>, StableNodeId) {
    let board = std::cell::Cell::new(None);
    cx.mount_view(parent, || {
        let state = store(Board {
            tasks: (1..=n).map(task).collect(),
        });
        board.set(Some(state));
        state.tasks().keyed(|task| task.id).each(|task| {
            row().gap(4.0).children((
                text(task.title()).key("title"),
                checkbox("").checked(task.done()).key("done"),
            ))
        })
    })
    .unwrap();
    (board.get().unwrap(), parent)
}

#[test]
fn a_store_field_write_reaches_only_the_binding_that_read_it() {
    let (mut cx, _, parent) = setup();
    let (board, list) = mount_board(&mut cx, parent, 200);
    let before = reactive_stats();
    board.tasks().keyed(|task| task.id).at(&57).done().set(true);
    cx.flush_reactive().unwrap();
    let delta = delta(before);
    assert_eq!(delta.effects_run, 1, "only row 57's checkbox binding ran");
    assert_eq!(delta.nodes_patched, 1);
    let row = children(&cx, list)[56];
    let done: Entity<Checkbox> = node(&cx, row, "done");
    assert!(cx.read(done, |checkbox| checkbox.checked).unwrap());
}

#[test]
fn a_model_bound_to_a_store_path_writes_back_through_it() {
    let (mut cx, _, parent) = setup();
    let board = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let state = store(Board {
                tasks: (1..=3).map(task).collect(),
            });
            board.set(Some(state));
            state.tasks().keyed(|task| task.id).each(|task| {
                row().children((
                    text_input().model(task.title()).key("title"),
                    checkbox("").model(task.done()).key("done"),
                ))
            })
        })
        .unwrap();
    let board = board.get().unwrap();
    let list = parent;
    let tasks = board.tasks().keyed(|task| task.id);

    let row = children(&cx, list)[1];
    let done: Entity<Checkbox> = node(&cx, row, "done");
    cx.toggle_checkbox(done).unwrap();
    let before = reactive_stats();
    cx.flush_reactive().unwrap();
    assert!(tasks.at(&2).done().get_untracked());
    assert!(!tasks.at(&1).done().get_untracked());
    assert_eq!(
        delta(before).effects_run,
        1,
        "only row 2's checkbox binding read the written field"
    );

    let input: Entity<TextInput> = node(&cx, row, "title");
    cx.update_component(input, |field, cx| {
        field.state.replace_value("改过的");
        cx.emit(TextChanged {
            value: field.state.value.clone(),
            selection: field.state.selection,
        });
    })
    .unwrap();
    cx.flush_reactive().unwrap();
    assert_eq!(tasks.at(&2).title().get_untracked(), "改过的");

    tasks.at(&2).done().set(false);
    cx.flush_reactive().unwrap();
    assert!(!cx.read(done, |checkbox| checkbox.checked).unwrap());
}

#[test]
fn store_list_operations_move_rows_without_rereading_them() {
    let (mut cx, _, parent) = setup();
    let (board, list) = mount_board(&mut cx, parent, 3);
    let tasks = board.tasks();
    let initial = children(&cx, list);

    let before = reactive_stats();
    tasks.push(task(4));
    cx.flush_reactive().unwrap();
    let pushed = delta(before);
    assert_eq!(
        pushed.effects_run, 3,
        "the list and the new row's two bindings ran; no existing row did"
    );
    assert_eq!(pushed.nodes_patched, 0);
    let after_push = children(&cx, list);
    assert_eq!(&after_push[..3], &initial[..]);
    assert_eq!(after_push.len(), 4);

    // Reverse by key: the same rows, reordered, still reading their items.
    tasks.sort_by_key(|task| std::cmp::Reverse(task.id));
    cx.flush_reactive().unwrap();
    let reversed = children(&cx, list);
    assert_eq!(
        reversed,
        after_push.iter().rev().copied().collect::<Vec<_>>()
    );
    tasks
        .keyed(|task| task.id)
        .at(&1)
        .title()
        .set("第一".into());
    cx.flush_reactive().unwrap();
    let title: Entity<Text> = node(&cx, reversed[3], "title");
    assert_eq!(text_of(&cx, title), "第一");

    tasks.retain(|task| task.id != 2);
    cx.flush_reactive().unwrap();
    let kept = children(&cx, list);
    assert_eq!(kept.len(), 3);
    assert!(!cx.world().contains(reversed[2]), "task 2's row is gone");
}

#[test]
fn whole_value_readers_follow_writes_below_them() {
    let (mut cx, _, _) = setup();
    let board = store(Board {
        tasks: (1..=3).map(task).collect(),
    });
    let done = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = done.clone();
    let _watch = watch_effect(move || {
        seen.set(
            board
                .tasks()
                .with(|tasks| tasks.iter().filter(|task| task.done).count()),
        );
    });
    board.tasks().keyed(|task| task.id).at(&2).done().set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(done.get(), 1);
}

#[test]
fn a_store_creates_triggers_only_for_paths_read_and_drops_those_of_removed_rows() {
    let before = reactive_stats();
    let board = store(Board {
        tasks: (1..=1000).map(task).collect(),
    });
    assert_eq!(delta(before).signals, 1, "one cell, no trigger yet");

    let tasks = board.tasks().keyed(|task| task.id);
    let scope = reactive::create_scope(None);
    reactive::with_scope(scope, || {
        let _watch = watch_effect(move || {
            tasks.at(&5).done().get();
        });
    });
    // The read path's deep trigger only.
    assert_eq!(delta(before).signals, 2);
    board.tasks().retain(|task| task.id != 5);
    assert!(tasks.at(&6).try_with(|_| ()).is_some());
    assert!(tasks.at(&5).try_with(|_| ()).is_none());
    reactive::dispose_scope(scope);
    assert_eq!(
        delta(before).signals,
        1,
        "the removed row's trigger is released; untracked reads make none"
    );
}

fn opacity_at(cx: &AppContext, id: StableNodeId, now: std::time::Duration) -> f32 {
    match cx
        .world()
        .presentation_motion_value(id, crate::AnimatableProperty::Opacity, now)
    {
        Some(crate::MotionValue::Scalar(value)) => value,
        other => panic!("opacity of {id:?}: {other:?}"),
    }
}

fn translate_y_at(cx: &AppContext, id: StableNodeId, now: std::time::Duration) -> f32 {
    match cx
        .world()
        .presentation_motion_value(id, crate::AnimatableProperty::Transform, now)
    {
        Some(crate::MotionValue::Transform(transform)) => transform.f,
        other => panic!("transform of {id:?}: {other:?}"),
    }
}

#[test]
fn a_leaving_branch_never_reads_its_own_signals_again() {
    // The change that takes the branch away also changes what its nodes
    // read: their patches are queued in the same round as the branch, run
    // first, and dispose the scope that owns the signals they read, while
    // the nodes stay to play their leave.
    use std::time::Duration;
    let (mut cx, _document, parent) = setup();
    cx.advance_animations(Duration::from_secs(10));
    let shared = signal(0);
    let flag = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let open = signal(true);
            flag.set(Some(open));
            when(open, move || {
                let own = signal(1);
                text(move || format!("{}", own.get() + shared.get()))
            })
            .transition(Transition::fade(Duration::from_millis(200)))
        })
        .unwrap();
    let container = parent;
    let label = children(&cx, container)[0];

    flag.get().unwrap().set(false);
    shared.set(5);
    cx.flush_reactive().unwrap();
    assert!(cx.world().contains(label), "it stays while it leaves");
    shared.set(6);
    cx.flush_reactive().unwrap();
    cx.advance_animations(Duration::from_secs(11));
    assert!(!cx.world().contains(label), "despawned once the leave ends");
}

#[test]
fn a_transitioned_branch_leaves_before_it_is_despawned_and_the_next_one_enters() {
    use std::time::Duration;
    let (mut cx, document, parent) = setup();
    let start = Duration::from_secs(10);
    cx.advance_animations(start);
    let flag = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let open = signal(true);
            flag.set(Some(open));
            when(open, || text("面板").key("panel"))
                .otherwise(|| text("空").key("empty"))
                .transition(Transition::fade(Duration::from_millis(200)))
        })
        .unwrap();
    let container = parent;
    let panel = children(&cx, container)[0];
    assert_eq!(opacity_at(&cx, panel, start), 1.0, "no enter at mount");

    flag.get().unwrap().set(false);
    cx.flush_reactive().unwrap();
    let now = children(&cx, container);
    assert_eq!(now.len(), 2, "the old branch stays while it leaves");
    assert_eq!(now[0], panel);
    let empty = now[1];
    assert_eq!(
        opacity_at(&cx, empty, start),
        0.0,
        "the new branch enters from 0"
    );
    let halfway = start + Duration::from_millis(100);
    let fading = opacity_at(&cx, panel, halfway);
    assert!(fading > 0.0 && fading < 1.0, "{fading}");

    cx.layout_document(document, LayoutViewport::new(320.0, 240.0))
        .unwrap();
    let bounds = cx.world().layout_box(panel).unwrap();
    let hit = cx
        .world()
        .hit_test(document, bounds.x + 1.0, bounds.y + 1.0);
    assert!(
        hit.is_none_or(|hit| !cx.world().is_descendant_or_self(hit, panel)),
        "a leaving branch takes no pointer input"
    );

    cx.advance_animations(start + Duration::from_millis(250));
    assert!(!cx.world().contains(panel), "despawned once the leave ends");
    assert_eq!(children(&cx, container), vec![empty]);
    assert_eq!(
        opacity_at(&cx, empty, start + Duration::from_millis(250)),
        1.0
    );
}

#[test]
fn a_transitioned_list_keeps_removed_rows_in_place_and_slides_the_rest() {
    use std::time::Duration;
    let (mut cx, document, parent) = setup();
    let start = Duration::from_secs(10);
    cx.advance_animations(start);
    let items = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let list = signal(vec![1u32, 2, 3]);
            items.set(Some(list));
            each(
                list,
                |id| *id,
                |id| {
                    widget(
                        Stack::column(0.0).with_layout(|l| l.height = Some(LengthSpec::Px(20.0))),
                    )
                    .key(format!("r{id}"))
                },
            )
            .transition(
                Transition::fade(Duration::from_millis(200)).moves(Duration::from_millis(200)),
            )
        })
        .unwrap();
    let viewport = LayoutViewport::new(320.0, 240.0);
    cx.layout_document(document, viewport).unwrap();
    let list = parent;
    let rows = children(&cx, list);
    let third_y = cx.world().layout_box(rows[2]).unwrap().y;

    items
        .get()
        .unwrap()
        .update(|list| list.retain(|id| *id != 2));
    cx.flush_reactive().unwrap();
    assert_eq!(children(&cx, list), rows, "row 2 leaves in place");
    cx.layout_document(document, viewport).unwrap();
    assert_eq!(cx.world().layout_box(rows[2]).unwrap().y, third_y);

    // The leave ends: row 2 goes, row 3 moves up 20 px and slides there.
    let ended = start + Duration::from_millis(250);
    cx.advance_animations(ended);
    assert!(!cx.world().contains(rows[1]));
    cx.layout_document(document, viewport).unwrap();
    assert_eq!(cx.world().layout_box(rows[2]).unwrap().y, third_y - 20.0);
    let offset = translate_y_at(&cx, rows[2], ended);
    assert!((offset - 20.0).abs() < 0.5, "starts where it was: {offset}");
    let settled = translate_y_at(&cx, rows[2], ended + Duration::from_millis(250));
    assert!(settled.abs() < 0.01, "{settled}");

    // Reordering slides every row that moved.
    items.get().unwrap().update(|list| list.reverse());
    cx.flush_reactive().unwrap();
    cx.layout_document(document, viewport).unwrap();
    let moved = translate_y_at(&cx, rows[0], ended);
    assert!(moved < -0.5, "row 1 slides down from above: {moved}");
}

#[test]
fn a_node_with_moves_slides_where_layout_moves_it_in_its_parent() {
    use std::time::Duration;
    let (mut cx, document, parent) = setup();
    let start = Duration::from_secs(10);
    cx.advance_animations(start);
    let sizes = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let above = signal(20.0f32);
            let before = signal(0.0f32);
            sizes.set(Some((above, before)));
            let block = |height: Signal<f32>| {
                widget(Stack::column(0.0)).bind(move |stack: &mut Stack| {
                    let height = height.get();
                    *stack =
                        Stack::column(0.0).with_layout(|l| l.height = Some(LengthSpec::Px(height)));
                })
            };
            (
                block(before),
                widget(Stack::column(0.0)).children((
                    block(above),
                    widget(
                        Stack::column(0.0).with_layout(|l| l.height = Some(LengthSpec::Px(20.0))),
                    )
                    .moves(Duration::from_millis(200)),
                )),
            )
        })
        .unwrap();
    let (above, before) = sizes.get().unwrap();
    let viewport = LayoutViewport::new(320.0, 240.0);
    cx.layout_document(document, viewport).unwrap();
    let column = view.roots()[1];
    let row = children(&cx, column)[1];
    assert_eq!(translate_y_at(&cx, row, start), 0.0, "no slide on arrival");

    // What comes before it in its parent grows: it slides down from where it was.
    above.set(40.0);
    cx.flush_reactive().unwrap();
    cx.layout_document(document, viewport).unwrap();
    let offset = translate_y_at(&cx, row, start);
    assert!((offset + 20.0).abs() < 0.5, "starts where it was: {offset}");

    // Moved again halfway: it goes on from where it is shown.
    let halfway = start + Duration::from_millis(100);
    cx.advance_animations(halfway);
    let shown = translate_y_at(&cx, row, halfway);
    assert!(shown < -0.5 && shown > -19.5, "{shown}");
    above.set(60.0);
    cx.flush_reactive().unwrap();
    cx.layout_document(document, viewport).unwrap();
    let resumed = translate_y_at(&cx, row, halfway);
    assert!(
        (resumed - (shown - 20.0)).abs() < 0.5,
        "{resumed} after {shown}"
    );
    let settled = translate_y_at(&cx, row, halfway + Duration::from_millis(250));
    assert!(settled.abs() < 0.01, "{settled}");

    // Its parent moving takes it along: that is not a move.
    let later = halfway + Duration::from_millis(300);
    cx.advance_animations(later);
    before.set(30.0);
    cx.flush_reactive().unwrap();
    cx.layout_document(document, viewport).unwrap();
    assert_eq!(translate_y_at(&cx, row, later), 0.0);
}

#[test]
fn moves_land_at_once_out_of_the_flow_and_under_reduced_motion() {
    use std::time::Duration;
    let (mut cx, document, parent) = setup();
    let start = Duration::from_secs(10);
    cx.advance_animations(start);
    let state = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let above = signal(20.0f32);
            let lifted = signal(false);
            state.set(Some((above, lifted)));
            (
                widget(Stack::column(0.0)).bind(move |stack: &mut Stack| {
                    let height = above.get();
                    *stack =
                        Stack::column(0.0).with_layout(|l| l.height = Some(LengthSpec::Px(height)));
                }),
                widget(Stack::column(0.0))
                    .bind(move |stack: &mut Stack| {
                        let lifted = lifted.get();
                        *stack = Stack::column(0.0).with_layout(|l| {
                            l.height = Some(LengthSpec::Px(20.0));
                            if lifted {
                                l.position = crate::PositionSpec::Absolute;
                                l.offset_top = Some(LengthSpec::Px(0.0));
                            }
                        });
                    })
                    .moves(Duration::from_millis(200)),
            )
        })
        .unwrap();
    let (above, lifted) = state.get().unwrap();
    let viewport = LayoutViewport::new(320.0, 240.0);
    cx.layout_document(document, viewport).unwrap();
    let row = view.roots()[1];

    // Taken out of the flow and put back: it lands where it goes.
    lifted.set(true);
    cx.flush_reactive().unwrap();
    cx.layout_document(document, viewport).unwrap();
    assert_eq!(translate_y_at(&cx, row, start), 0.0);
    lifted.set(false);
    cx.flush_reactive().unwrap();
    cx.layout_document(document, viewport).unwrap();
    assert_eq!(translate_y_at(&cx, row, start), 0.0);

    cx.set_system_reduced_motion(true);
    above.set(40.0);
    cx.flush_reactive().unwrap();
    cx.layout_document(document, viewport).unwrap();
    assert_eq!(cx.world().layout_box(row).unwrap().y, 40.0);
    assert_eq!(translate_y_at(&cx, row, start), 0.0);
}

#[test]
fn a_row_removed_while_it_enters_plays_its_whole_leave() {
    use std::time::Duration;
    let (mut cx, _, parent) = setup();
    let start = Duration::from_secs(10);
    cx.advance_animations(start);
    let items = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let list = signal(vec![1u32]);
            items.set(Some(list));
            each(
                list,
                |id| *id,
                |id| text(format!("{id}")).key(format!("r{id}")),
            )
            .transition(Transition::fade(Duration::from_millis(200)))
        })
        .unwrap();
    let list = parent;
    items.get().unwrap().update(|list| list.push(2));
    cx.flush_reactive().unwrap();
    let entering = children(&cx, list)[1];
    // Halfway through its enter, the row goes again.
    let halfway = start + Duration::from_millis(100);
    cx.advance_animations(halfway);
    items
        .get()
        .unwrap()
        .update(|list| list.retain(|id| *id != 2));
    cx.flush_reactive().unwrap();
    // The enter it cut short is reported, and the row still fades out.
    let frame = cx.advance_animations(halfway);
    assert!(frame.events.iter().any(
        |event| event.target == entering && event.kind == crate::AnimationEventKind::Cancelled
    ));
    assert!(cx.world().contains(entering), "still leaving");
    cx.advance_animations(halfway + Duration::from_millis(100));
    assert!(cx.world().contains(entering), "still leaving");
    cx.advance_animations(halfway + Duration::from_millis(250));
    assert!(!cx.world().contains(entering), "gone once its leave ends");
}

/// Wait for a worker thread's waker to reach this thread's executor.
fn until_woken() {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !has_woken_tasks() {
        assert!(std::time::Instant::now() < deadline, "no task was woken");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn a_resource_loads_off_thread_and_refetches_when_its_source_changes() {
    let (mut cx, _, parent) = setup();
    let wakes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = wakes.clone();
    set_task_wake(move || {
        counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    let (send, receive) = std::sync::mpsc::channel::<String>();
    let receive = std::sync::Arc::new(std::sync::Mutex::new(receive));
    let handles = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let id = signal(1u32);
            let user = resource(
                move || id.get(),
                move |id| {
                    let receive = receive.clone();
                    spawn_blocking(move || {
                        format!("{id}:{}", receive.lock().unwrap().recv().unwrap())
                    })
                },
            );
            handles.set(Some((id, user)));
            text(move || user.get().unwrap_or_else(|| "…".into())).key("name")
        })
        .unwrap();
    let (id, user) = handles.get().unwrap();
    let label = Entity::<Text>::from_stable_id(view.roots()[0]);
    cx.take_system_work();
    assert!(user.loading());
    assert_eq!(text_of(&cx, label), "…");

    send.send("甲".into()).unwrap();
    until_woken();
    assert!(
        wakes.load(std::sync::atomic::Ordering::SeqCst) > 0,
        "the host was woken"
    );
    cx.take_system_work();
    assert_eq!(text_of(&cx, label), "1:甲");
    assert!(!user.loading());

    // A new source replaces the fetch; the old value stays until it lands.
    id.set(2);
    cx.flush_reactive().unwrap();
    cx.take_system_work();
    assert!(user.loading());
    assert_eq!(text_of(&cx, label), "1:甲");
    send.send("乙".into()).unwrap();
    until_woken();
    cx.take_system_work();
    assert_eq!(text_of(&cx, label), "2:乙");

    let before = task_count();
    user.refetch();
    cx.flush_reactive().unwrap();
    assert_eq!(task_count(), before + 1);
    view.unmount(&mut cx).unwrap();
    assert_eq!(task_count(), before, "the fetch is dropped with the view");
    send.send("丙".into()).unwrap();
}

#[test]
fn a_suspense_waits_for_what_loads_by_other_means() {
    let (mut cx, _, parent) = setup();
    let made = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let ready = signal(false);
            made.set(Some(ready));
            suspense(
                || text("加载中"),
                move || {
                    suspend_while(move || !ready.get());
                    text("内容")
                },
            )
        })
        .unwrap();
    let ready = made.get().unwrap();
    // The content, which is there from the start, and then the fallback.
    let shows = |cx: &AppContext| {
        let shown = children(cx, view.roots()[0]);
        let fallback = shown.get(1).copied();
        let shown = fallback.unwrap_or_else(|| children(cx, shown[0])[0]);
        text_of(cx, Entity::from_stable_id(shown))
    };
    cx.flush_reactive().unwrap();
    assert_eq!(shows(&cx), "加载中");
    ready.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(shows(&cx), "内容");
    ready.set(false);
    cx.flush_reactive().unwrap();
    assert_eq!(shows(&cx), "加载中", "as often as it loads");
}

#[test]
fn suspense_shows_its_fallback_until_the_resources_inside_resolve() {
    let (mut cx, _, parent) = setup();
    let gate = std::rc::Rc::new(std::cell::RefCell::new(None::<std::task::Waker>));
    let open = std::rc::Rc::new(std::cell::Cell::new(false));
    let (gate_in, open_in) = (gate.clone(), open.clone());
    let view = cx
        .mount_view(parent, move || {
            suspense(
                || text("加载中").key("fallback"),
                move || {
                    let data = resource(
                        || (),
                        move |()| {
                            let (gate, open) = (gate_in.clone(), open_in.clone());
                            std::future::poll_fn(move |cx| {
                                if open.get() {
                                    std::task::Poll::Ready(42u32)
                                } else {
                                    *gate.borrow_mut() = Some(cx.waker().clone());
                                    std::task::Poll::Pending
                                }
                            })
                        },
                    );
                    text(move || format!("{:?}", data.get())).key("content")
                },
            )
        })
        .unwrap();
    cx.take_system_work();
    let root = view.roots()[0];
    let [wrapper, fallback] = children(&cx, root)[..] else {
        panic!("content wrapper and fallback directly in suspense column");
    };
    let hidden = |cx: &AppContext| {
        cx.world()
            .node_style(wrapper)
            .is_some_and(|style| style.layout.hidden)
    };
    assert!(hidden(&cx), "content is built but hidden");
    assert_eq!(text_of(&cx, Entity::from_stable_id(fallback)), "加载中");

    open.set(true);
    gate.borrow_mut().take().unwrap().wake();
    cx.take_system_work();
    assert!(!hidden(&cx));
    assert_eq!(children(&cx, root), vec![wrapper], "fallback gone");
    let content = children(&cx, wrapper)[0];
    assert_eq!(text_of(&cx, Entity::from_stable_id(content)), "Some(42)");
}

#[test]
fn a_kept_alive_branch_comes_back_with_its_nodes_and_state() {
    let (mut cx, _, parent) = setup();
    let handles = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let open = signal(true);
            handles.set(Some(open));
            when(open, move || {
                let draft = signal(String::from("草稿"));
                text(draft).key("draft")
            })
            .otherwise(|| text("别处"))
            .keep_alive()
        })
        .unwrap();
    let open = handles.get().unwrap();
    let container = parent;
    let draft_node = children(&cx, container)[0];
    let scopes = reactive_stats().scopes;

    open.set(false);
    cx.flush_reactive().unwrap();
    assert!(cx.world().contains(draft_node), "kept, not despawned");
    let shown = children(&cx, container);
    assert_eq!(
        shown.len(),
        1,
        "only the other branch; the kept holder is parked"
    );
    assert!(!shown.contains(&draft_node));

    open.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(
        children(&cx, container)[0],
        draft_node,
        "the same node again"
    );
    assert_eq!(text_of(&cx, Entity::from_stable_id(draft_node)), "草稿");
    // The first branch was never rebuilt, and the second is kept now.
    assert_eq!(reactive_stats().scopes, scopes + 1);

    view.unmount(&mut cx).unwrap();
    assert!(!cx.world().contains(draft_node));
}

#[test]
fn dynamic_keeps_at_most_max_views_alive() {
    let (mut cx, _, parent) = setup();
    let tab = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let current = signal(0u32);
            tab.set(Some(current));
            dynamic(current, |tab: &u32| text(format!("页 {tab}")))
                .keep_alive()
                .max(1)
        })
        .unwrap();
    let tab = tab.get().unwrap();
    let container = parent;
    let first = children(&cx, container)[0];
    tab.set(1);
    cx.flush_reactive().unwrap();
    let second = children(&cx, container)[0];
    tab.set(2);
    cx.flush_reactive().unwrap();
    assert!(
        !cx.world().contains(first),
        "evicted: only one view is kept"
    );
    assert!(cx.world().contains(second));
    tab.set(1);
    cx.flush_reactive().unwrap();
    assert_eq!(children(&cx, container)[0], second);
    assert_eq!(text_of(&cx, Entity::from_stable_id(second)), "页 1");
}

#[test]
fn dynamic_keeps_alive_only_the_keys_that_are_wanted() {
    let (mut cx, _, parent) = setup();
    let made = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let (current, wanted) = (signal(1u32), signal(1u32));
            made.set(Some((current, wanted)));
            let shown = move || {
                wanted.get();
                current.get()
            };
            dynamic(shown, |tab: &u32| text(format!("页 {tab}")))
                .keep_alive_if(move |tab| wanted.get_untracked() == *tab)
        })
        .unwrap();
    let (tab, wanted) = made.get().unwrap();
    let show = |cx: &mut AppContext, page: u32| {
        tab.set(page);
        cx.flush_reactive().unwrap();
        children(cx, parent)[0]
    };
    let first = children(&cx, parent)[0];
    let second = show(&mut cx, 2);
    assert!(cx.world().contains(first));
    assert_eq!(show(&mut cx, 1), first, "the one that was kept");
    assert!(!cx.world().contains(second), "not one to keep");
    // It waits, and is dropped as soon as it is not wanted any more.
    show(&mut cx, 2);
    assert!(cx.world().contains(first));
    wanted.set(3);
    cx.flush_reactive().unwrap();
    assert!(!cx.world().contains(first));
}

#[test]
fn teleported_content_lives_under_the_target_and_dies_with_its_declaration() {
    let (mut cx, _, parent) = setup();
    let handles = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let layer = node_ref();
            let shown = signal(true);
            let target = signal(true);
            handles.set(Some((layer, shown, target)));
            column().children((
                widget(Stack::column(0.0)).node_ref(layer).key("layer"),
                when(shown, move || {
                    teleport(
                        move || target.get().then(|| layer.get()).flatten(),
                        text("浮层"),
                    )
                }),
            ))
        })
        .unwrap();
    let (layer, shown, target) = handles.get().unwrap();
    let layer = layer.get_untracked().unwrap();
    let root = view.roots()[0];
    let content = children(&cx, layer);
    assert_eq!(content.len(), 1, "placed under the layer at mount");
    assert_eq!(text_of(&cx, Entity::from_stable_id(content[0])), "浮层");

    target.set(false);
    cx.flush_reactive().unwrap();
    assert!(children(&cx, layer).is_empty(), "back in place");
    assert_eq!(children(&cx, root), vec![layer, content[0]]);

    target.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(children(&cx, layer), content);
    shown.set(false);
    cx.flush_reactive().unwrap();
    assert!(
        !cx.world().contains(content[0]),
        "gone with where it was declared"
    );
    assert!(children(&cx, layer).is_empty());
}

#[test]
fn an_error_boundary_shows_its_fallback_while_a_view_inside_failed() {
    let (mut cx, _, parent) = setup();
    let handle = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let input = signal(String::from("12"));
            handle.set(Some(input));
            error_boundary(
                |errors| text(format!("出错：{}", errors.join("；"))),
                move || {
                    dynamic(input, |input: &String| {
                        input
                            .parse::<u32>()
                            .map(|n| text(format!("数 {n}")))
                            .map_err(|_| format!("{input} 不是数"))
                    })
                },
            )
        })
        .unwrap();
    let input = handle.get().unwrap();
    let root = view.roots()[0];
    let [content] = children(&cx, root)[..] else {
        panic!("content wrapper without fallback");
    };
    let hidden = |cx: &AppContext| {
        cx.world()
            .node_style(content)
            .is_some_and(|style| style.layout.hidden)
    };
    assert!(!hidden(&cx));

    input.set("abc".into());
    cx.flush_reactive().unwrap();
    assert!(hidden(&cx), "content hidden while the error stands");
    let [_, shown] = children(&cx, root)[..] else {
        panic!("content wrapper and boxless fallback");
    };
    assert_eq!(
        text_of(&cx, Entity::from_stable_id(shown)),
        "出错：abc 不是数"
    );

    input.set("7".into());
    cx.flush_reactive().unwrap();
    assert!(!hidden(&cx), "the failed branch was dropped with its error");
    assert_eq!(children(&cx, root), vec![content]);
}

#[test]
fn a_control_can_be_inspected_and_edited_field_by_field() {
    let (mut cx, _, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            let busy = signal(false);
            button("保存").disabled(busy).key("save")
        })
        .unwrap();
    let save = view.roots()[0];
    let inspection = cx.inspect(save).unwrap();
    assert_eq!(inspection.control, Some("Button"));
    assert!(inspection.element.is_some(), "it has bindings");
    let field = |inspection: &Inspection, name: &str| {
        inspection
            .fields
            .iter()
            .find(|field| field.name == name)
            .cloned()
            .unwrap()
    };
    let label = field(&inspection, "label");
    assert_eq!(label.value, "\"保存\"");
    assert!(label.bound_at.is_none(), "a constant");
    assert!(field(&inspection, "disabled").bound_at.is_some());

    cx.set_field(save, "label", "另存").unwrap();
    cx.set_field(save, "loading", "true").unwrap();
    let edited: Entity<Button> = Entity::from_stable_id(save);
    assert_eq!(
        cx.read(edited, |b| (b.label.clone(), b.loading)).unwrap(),
        ("另存".to_owned(), true)
    );
    assert!(
        cx.set_field(save, "loading", "也许")
            .unwrap_err()
            .contains("not `true`")
    );
    assert!(
        cx.set_field(save, "colour", "x")
            .unwrap_err()
            .contains("no field `colour`")
    );
    assert!(
        cx.set_field(parent, "label", "x").is_err(),
        "a stack is not a control"
    );
}

#[test]
fn a_store_with_history_undoes_one_handler_at_a_time() {
    let (mut cx, _, parent) = setup();
    let board = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let state = store_with_history(
                Board {
                    tasks: (1..=2).map(task).collect(),
                },
                10,
            );
            board.set(Some(state));
            state
                .tasks()
                .keyed(|task| task.id)
                .each(|task| text(task.title()))
        })
        .unwrap();
    let board = board.get().unwrap();
    let list = parent;
    let tasks = board.tasks().keyed(|task| task.id);
    let title =
        |cx: &AppContext, row: usize| text_of(cx, Entity::from_stable_id(children(cx, list)[row]));
    assert!(!board.can_undo());

    // One handler: two writes, one step.
    tasks.at(&1).title().set("甲".into());
    tasks.at(&2).title().set("乙".into());
    cx.flush_reactive().unwrap();
    board.tasks().push(task(3));
    cx.flush_reactive().unwrap();
    assert_eq!(board.steps().len(), 2);
    assert_eq!(children(&cx, list).len(), 3);

    assert!(board.undo());
    cx.flush_reactive().unwrap();
    assert_eq!(children(&cx, list).len(), 2, "the push is undone");
    assert_eq!((title(&cx, 0), title(&cx, 1)), ("甲".into(), "乙".into()));
    assert!(board.undo());
    cx.flush_reactive().unwrap();
    assert_eq!(
        title(&cx, 0),
        "任务 1",
        "both writes of the first step undone"
    );
    assert!(!board.undo());
    assert!(board.can_redo());

    assert_eq!(board.travel(2), 2);
    cx.flush_reactive().unwrap();
    assert_eq!(children(&cx, list).len(), 3);
    // A new write after undoing drops what could be redone.
    board.undo();
    cx.flush_reactive().unwrap();
    tasks.at(&1).done().set(true);
    cx.flush_reactive().unwrap();
    assert!(!board.can_redo());
}

static CARD: StylePatch = StylePatch::new(|layout| {
    layout.opacity = Some(0.8);
    layout.padding = Some(LengthSpec::Px(12.0));
});
static DIM: StylePatch = StylePatch::new(|layout| {
    layout.opacity = Some(0.4);
});
static CARD_SHEET: Sheet = Sheet::new(
    &[
        SheetRule {
            classes: &[0],
            pseudo: 0,
            patch: &CARD,
            query: None,
        },
        SheetRule {
            classes: &[1],
            pseudo: 0,
            patch: &DIM,
            query: None,
        },
    ],
    &[],
);
const CARD_CLASS: Class = Class::new(&CARD_SHEET, 0);
const DIM_CLASS: Class = Class::new(&CARD_SHEET, 1);

#[test]
fn a_class_given_under_two_conditions_applies_while_either_holds() {
    let (mut cx, _, parent) = setup();
    let made = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let (own, given) = (signal(false), signal(true));
            made.set(Some((own, given)));
            widget(Stack::column(0.0))
                .class(CARD_CLASS)
                .class_when(DIM_CLASS, own)
                .class_when(DIM_CLASS, given)
        })
        .unwrap();
    let (own, given) = made.get().unwrap();
    let stack = Entity::<Stack>::from_stable_id(view.roots()[0]);
    let mut opacity = |a: bool, b: bool| {
        own.set(a);
        given.set(b);
        cx.flush_reactive().unwrap();
        cx.read(stack, |stack| stack.style_ref().layout.opacity)
            .unwrap()
    };
    assert_eq!(opacity(false, true), Some(0.4));
    assert_eq!(opacity(true, false), Some(0.4));
    assert_eq!(opacity(false, false), Some(0.8));
    assert_eq!(opacity(true, true), Some(0.4));
}

/// What Vue's `<Transition name>` reads of a stylesheet.
#[test]
fn a_presence_is_what_its_two_classes_say() {
    static FROM: StylePatch = StylePatch::new(|layout| layout.opacity = Some(0.25));
    static ACTIVE: &[Implicit] = &[Implicit::new(
        crate::AnimatableProperty::Opacity,
        std::time::Duration::from_millis(70),
    )];
    static SHEET: Sheet = Sheet::new(
        &[SheetRule {
            classes: &[0],
            pseudo: 0,
            patch: &FROM,
            query: None,
        }],
        &[SheetTransition {
            classes: &[1],
            pseudo: 0,
            animate: ACTIVE,
        }],
    );
    let state = Class::new(&SHEET, 0);
    let presence = Presence::of_classes(state, Some(Class::new(&SHEET, 1)));
    assert_eq!(presence.duration(), std::time::Duration::from_millis(70));
    assert!(presence.plays());
    assert!(
        !Presence::of_classes(state, None).plays(),
        "no time to see it"
    );
}

#[test]
fn compiled_styles_compose_once_per_class_set_and_follow_conditional_classes() {
    let (mut cx, _, parent) = setup();
    let dim = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let dimmed = signal(false);
            dim.set(Some(dimmed));
            column().children(
                (0..3)
                    .map(|_| {
                        widget(Stack::column(0.0))
                            .class(CARD_CLASS)
                            .class_when(DIM_CLASS, dimmed)
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap();
    let rows = children(&cx, view.roots()[0]);
    let layout = |cx: &AppContext, row: StableNodeId| {
        cx.read(Entity::<Stack>::from_stable_id(row), |stack| {
            std::sync::Arc::clone(&stack.style_ref().layout)
        })
        .unwrap()
    };
    let first = layout(&cx, rows[0]);
    assert_eq!(first.opacity, Some(0.8));
    assert_eq!(first.padding, Some(LengthSpec::Px(12.0)));
    assert!(
        std::sync::Arc::ptr_eq(&first, &layout(&cx, rows[2])),
        "every instance holds the one composed layout"
    );

    dim.get().unwrap().set(true);
    cx.flush_reactive().unwrap();
    let dimmed = layout(&cx, rows[1]);
    assert_eq!(dimmed.opacity, Some(0.4), "the later rule wins");
    assert_eq!(dimmed.padding, Some(LengthSpec::Px(12.0)));
}

static QUERY_ROW: StylePatch = StylePatch::new(|layout| {
    layout.height = Some(LengthSpec::Px(20.0));
});
static QUERY_NARROW: StylePatch = StylePatch::new(|layout| {
    layout.height = Some(LengthSpec::Px(40.0));
});
static QUERY_DIM: StylePatch = StylePatch::new(|layout| {
    layout.opacity = Some(0.5);
});
/// `@container card (width < 300px)`.
static NARROW_CARD: SheetQuery = SheetQuery::new(
    Some("card"),
    crate::ResponsiveAxis::Width,
    &[(f32::NEG_INFINITY, 300.0)],
);
static QUERY_SHEET: Sheet = Sheet::new(
    &[
        SheetRule {
            classes: &[0],
            pseudo: 0,
            patch: &QUERY_ROW,
            query: None,
        },
        SheetRule {
            classes: &[0],
            pseudo: 0,
            patch: &QUERY_NARROW,
            query: Some(&NARROW_CARD),
        },
        SheetRule {
            classes: &[1],
            pseudo: 0,
            patch: &QUERY_DIM,
            query: Some(&NARROW_CARD),
        },
    ],
    &[],
);
const QUERY_ROW_CLASS: Class = Class::new(&QUERY_SHEET, 0);
const QUERY_DIM_CLASS: Class = Class::new(&QUERY_SHEET, 1);

/// Classes with `@container` rules give the node a responsive rule in the
/// commit that builds it, and another (or none) when a conditional class
/// changes which rules apply. The rule rides the node's own effect, so it
/// stands beside a locale scope and on the container of a `when`.
#[test]
fn container_classes_give_a_responsive_rule_that_follows_conditional_classes() {
    let (mut cx, _, parent) = setup();
    let dim = std::cell::Cell::new(None);
    let open = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let dimmed = signal(false);
            let shown = signal(true);
            dim.set(Some(dimmed));
            open.set(Some(shown));
            (
                widget(Stack::column(0.0))
                    .class(QUERY_ROW_CLASS)
                    .class_when(QUERY_DIM_CLASS, dimmed)
                    .locale("ar"),
                widget(Stack::column(0.0)).class(QUERY_ROW_CLASS),
                when(shown, || text("开"))
                    .otherwise(|| text("关"))
                    .class_when(QUERY_DIM_CLASS, dimmed),
            )
        })
        .unwrap();
    let roots = view.roots().to_vec();
    let (both, fixed, chain) = (roots[0], roots[1], roots[2]);
    let rule = |cx: &AppContext, id| cx.world().responsive_rule(id).cloned();
    let first = rule(&cx, both).expect("installed with the node");
    assert_eq!(
        first.container(),
        &crate::ResponsiveContainer::Nearest {
            name: Some("card".into())
        }
    );
    assert_eq!(first.axis(), crate::ResponsiveAxis::Width);
    assert_eq!(
        *rule(&cx, fixed).expect("a fixed class"),
        *first,
        "the same rules, the same rule"
    );
    assert!(rule(&cx, chain).is_none(), "no container rule applies yet");
    assert!(
        cx.world()
            .scope_locale(crate::LocaleScope::Node(both))
            .is_some(),
        "the locale scope stands beside it"
    );

    dim.get().unwrap().set(true);
    cx.flush_reactive().unwrap();
    let dimmed = rule(&cx, both).expect("a rule");
    assert_ne!(*dimmed, *first, "the dim class adds its variant");
    assert!(rule(&cx, chain).is_some(), "the chain's container follows");
    open.get().unwrap().set(false);
    cx.flush_reactive().unwrap();
    assert_eq!(children(&cx, chain).len(), 1, "the chain still switches");
    assert!(rule(&cx, chain).is_some());

    dim.get().unwrap().set(false);
    cx.flush_reactive().unwrap();
    assert!(
        std::sync::Arc::ptr_eq(&rule(&cx, both).unwrap(), &first),
        "the rule made for these classes before comes back"
    );
    assert!(rule(&cx, chain).is_none(), "and goes where none applies");
}

/// `css_with` is Layer 2: over the classes, `@container` ones included, and
/// under reactive props. What it stops writing goes back to the classes.
#[test]
fn a_computed_style_sits_between_the_classes_and_the_props() {
    let (mut cx, _, parent) = setup();
    let set = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let dimmed = signal(false);
            let faded = signal(None::<f32>);
            let width = signal(10.0_f32);
            set.set(Some((dimmed, faded, width)));
            let write = move |layout: &mut nana_ui_core::LayoutStyle| {
                if let Some(faded) = faded.get() {
                    layout.opacity = Some(faded);
                }
                layout.width = Some(LengthSpec::Px(1.0));
                layout.height = Some(LengthSpec::Px(2.0));
            };
            (
                widget(Stack::column(0.0))
                    .width(move || Some(LengthSpec::Px(width.get())))
                    .css_with(write)
                    .class(CARD_CLASS)
                    .class_when(DIM_CLASS, dimmed),
                widget(Stack::column(0.0))
                    .class(QUERY_ROW_CLASS)
                    .class_when(QUERY_DIM_CLASS, dimmed)
                    .css_with(write),
                widget(Stack::column(0.0)).css_with(write),
                widget(Stack::column(0.0)).class(CARD_CLASS).css_with(write),
            )
        })
        .unwrap();
    let roots = view.roots().to_vec();
    let (dimmed, faded, width) = set.get().unwrap();
    let look = |cx: &AppContext, at: usize| {
        let layout = &cx.world().node_style(roots[at]).unwrap().layout;
        (layout.opacity, layout.width, layout.height, layout.padding)
    };
    let px = |n: f32| Some(LengthSpec::Px(n));
    assert_eq!(look(&cx, 0), (Some(0.8), px(10.0), px(2.0), px(12.0)));
    assert_eq!(look(&cx, 2), (None, px(1.0), px(2.0), None));
    assert_eq!(look(&cx, 3), (Some(0.8), px(1.0), px(2.0), px(12.0)));

    faded.set(Some(0.25));
    dimmed.set(true);
    cx.flush_reactive().unwrap();
    for at in 0..4 {
        assert_eq!(look(&cx, at).0, Some(0.25), "{at}");
    }
    // The dimmed `@container` rule asks for the same field and loses.
    let rule = cx.world().responsive_rule(roots[1]).cloned();
    faded.set(None);
    width.set(20.0);
    cx.flush_reactive().unwrap();
    assert_ne!(rule, cx.world().responsive_rule(roots[1]).cloned());
    assert_eq!(look(&cx, 0), (Some(0.4), px(20.0), px(2.0), px(12.0)));
    assert_eq!(look(&cx, 2).0, None);
    assert_eq!(look(&cx, 3).0, Some(0.8));
}

#[test]
fn an_implicit_transition_plays_from_the_shown_value_to_the_new_one() {
    use std::time::Duration;
    let (mut cx, _, parent) = setup();
    let start = Duration::from_secs(10);
    cx.advance_animations(start);
    let dim = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let dimmed = signal(false);
            dim.set(Some(dimmed));
            widget(Stack::column(0.0))
                .class(CARD_CLASS)
                .class_when(DIM_CLASS, dimmed)
                .animate([Implicit::new(
                    crate::AnimatableProperty::Opacity,
                    Duration::from_millis(200),
                )])
        })
        .unwrap();
    let node = view.roots()[0];
    dim.get().unwrap().set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(
        opacity_at(&cx, node, start),
        0.8,
        "starts from what was shown"
    );
    let halfway = opacity_at(&cx, node, start + Duration::from_millis(100));
    assert!(halfway < 0.8 && halfway > 0.4, "{halfway}");
    assert_eq!(
        opacity_at(&cx, node, start + Duration::from_millis(300)),
        0.4
    );
}

#[test]
fn a_transition_plays_for_a_computed_style() {
    use std::time::Duration;
    let (mut cx, _, parent) = setup();
    let start = Duration::from_secs(10);
    cx.advance_animations(start);
    let faded = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let opacity = signal(0.8_f32);
            faded.set(Some(opacity));
            widget(Stack::column(0.0))
                .css_with(move |layout| layout.opacity = Some(opacity.get()))
                .animate([Implicit::new(
                    crate::AnimatableProperty::Opacity,
                    Duration::from_millis(200),
                )])
        })
        .unwrap();
    let node = view.roots()[0];
    faded.get().unwrap().set(0.4);
    cx.flush_reactive().unwrap();
    assert_eq!(opacity_at(&cx, node, start), 0.8);
    let halfway = opacity_at(&cx, node, start + Duration::from_millis(100));
    assert!(halfway < 0.8 && halfway > 0.4, "{halfway}");
}

#[test]
fn reduced_motion_lands_an_implicit_transition_at_once_and_still_reports_it() {
    use std::time::Duration;
    let (mut cx, _, parent) = setup();
    let start = Duration::from_secs(10);
    cx.advance_animations(start);
    cx.set_system_reduced_motion(true);
    assert!(cx.reduced_motion());
    let dim = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let dimmed = signal(false);
            dim.set(Some(dimmed));
            widget(Stack::column(0.0))
                .class(CARD_CLASS)
                .class_when(DIM_CLASS, dimmed)
                .animate([Implicit::new(
                    crate::AnimatableProperty::Opacity,
                    Duration::from_millis(200),
                )])
        })
        .unwrap();
    let node = view.roots()[0];
    dim.get().unwrap().set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(opacity_at(&cx, node, start), 0.4, "no transition to watch");
    let frame = cx.advance_animations(start);
    assert!(
        frame
            .events
            .iter()
            .any(|event| event.target == node && event.kind == crate::AnimationEventKind::Finished),
        "a waiter still hears it end: {:?}",
        frame.events
    );

    // The application's own setting wins over the system's, both ways.
    cx.set_reduced_motion(false);
    assert!(!cx.reduced_motion());
    dim.get().unwrap().set(false);
    cx.flush_reactive().unwrap();
    let halfway = opacity_at(&cx, node, start + Duration::from_millis(100));
    assert!(halfway > 0.4 && halfway < 0.8, "{halfway}");
    cx.follow_system_reduced_motion();
    assert!(cx.reduced_motion());
}

#[test]
fn an_application_transition_takes_no_time_under_reduced_motion() {
    use std::time::Duration;
    let (mut cx, _, parent) = setup();
    let duration = Duration::from_millis(180);
    assert_eq!(cx.motion_duration(duration), duration);
    cx.set_reduced_motion(true);
    assert_eq!(cx.motion_duration(duration), Duration::ZERO);
    let start = Duration::from_secs(1);
    cx.advance_animations(start);
    let mut queue = crate::MutationQueue::new();
    queue
        .node(parent, start)
        .transition()
        .opacity(0.5)
        .duration(cx.motion_duration(duration))
        .start();
    cx.commit_mutations(queue).unwrap();
    assert_eq!(opacity_at(&cx, parent, start), 0.5, "lands at once");
    let frame = cx.advance_animations(start);
    assert!(
        frame
            .events
            .iter()
            .any(|event| event.kind == crate::AnimationEventKind::Finished)
    );
}

#[test]
fn reduced_motion_swaps_a_transitioned_branch_without_a_fade() {
    use std::time::Duration;
    let (mut cx, _, parent) = setup();
    let start = Duration::from_secs(10);
    cx.advance_animations(start);
    cx.set_reduced_motion(true);
    let flag = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let open = signal(true);
            flag.set(Some(open));
            when(open, || text("面板").key("panel"))
                .otherwise(|| text("空").key("empty"))
                .transition(Transition::fade(Duration::from_millis(200)))
        })
        .unwrap();
    let container = parent;
    let panel = children(&cx, container)[0];
    flag.get().unwrap().set(false);
    cx.flush_reactive().unwrap();
    let empty = *children(&cx, container).last().unwrap();
    assert_eq!(
        opacity_at(&cx, empty, start),
        1.0,
        "the new branch is just there"
    );
    // The old one is gone with the next advance, at the same instant.
    assert!(cx.next_animation_deadline().is_some_and(|due| due <= start));
    cx.advance_animations(start);
    assert!(!cx.world().contains(panel));
    assert_eq!(children(&cx, container), vec![empty]);
}

/// Kind, text and children of `id`, recursively: what two ways of building
/// the same tree must agree on.
fn shape(cx: &AppContext, id: StableNodeId) -> String {
    let node = cx.world().node(id).unwrap();
    let children: Vec<_> = node.children.iter().map(|&c| shape(cx, c)).collect();
    format!(
        "{:?}{:?}[{}]",
        node.kind,
        cx.world().text(id).unwrap_or(""),
        children.join(",")
    )
}

#[test]
fn keys_inside_a_view_resolve_from_its_root_not_from_the_mount_parent() {
    let (mut cx, _, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            column()
                .key("page")
                .children(column().key("content").children(text("正文").key("body")))
        })
        .unwrap();
    let page = view.roots()[0];
    let body = cx.resolve_assembly_path(page, "content/body").unwrap();
    assert_eq!(text_of(&cx, Entity::from_stable_id(body)), "正文");
    // The root goes in unkeyed, so a later `mount` on the parent, which
    // drops the keys it does not name, cannot take the view with it.
    assert!(cx.resolve_assembly_path(parent, "page").is_none());
    cx.mount(Entity::<Stack>::from_stable_id(parent), |_| Ok(()))
        .unwrap();
    assert!(cx.world().contains(page));
}

/// `each(..).container(element)` builds the rows straight into the element,
/// which keeps its own bindings: the rows are its children, in order, and a
/// kept row keeps its node when the items reorder.
#[test]
fn a_keyed_list_builds_its_rows_straight_into_the_container_it_is_given() {
    let (mut cx, document, _) = setup();
    let state = std::cell::Cell::new(None);
    let (_view, strip) = cx
        .mount_view_root(document, || {
            let items = signal(vec!["a".to_string(), "b".to_string(), "c".to_string()]);
            let shown = signal(true);
            state.set(Some((items, shown)));
            let strip = entity_ref::<Stack>();
            with_refs(
                each(items, |id: &String| id.clone(), |id: String| text(id))
                    .container(widget(Stack::row(4.0)).entity_ref(strip).visible(shown)),
                strip,
            )
        })
        .unwrap();
    let (items, shown) = state.get().unwrap();
    let rows = |cx: &AppContext| {
        children(cx, strip.stable_id())
            .into_iter()
            .map(|row| cx.world().text(row).unwrap_or("?").to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        rows(&cx),
        ["a", "b", "c"],
        "the rows are the element's own children"
    );
    let b = children(&cx, strip.stable_id())[1];

    items.set(vec!["c".to_string(), "b".to_string()]);
    cx.flush_reactive().unwrap();
    assert_eq!(rows(&cx), ["c", "b"]);
    assert_eq!(
        children(&cx, strip.stable_id())[1],
        b,
        "a kept row keeps its node"
    );

    shown.set(false);
    cx.flush_reactive().unwrap();
    assert!(
        cx.world()
            .node_style(strip.stable_id())
            .is_some_and(|style| style.layout.omits_box()),
        "the element's own binding still holds"
    );
}

#[test]
fn entity_refs_and_context_handlers_serve_code_that_works_by_hand() {
    #[derive(Debug, PartialEq)]
    struct Pressed(u32);
    let (mut cx, _, parent) = setup();
    let refs = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let label = entity_ref::<Text>();
            let press = entity_ref::<Button>();
            refs.set(Some((label, press)));
            column().children((
                text("未按").entity_ref(label),
                button("按").entity_ref(press).on_cx(
                    |button: &mut Button, _: &crate::Activate, cx| {
                        button.label = "已按".into();
                        cx.dispatch_program(Pressed(1));
                    },
                ),
            ))
        })
        .unwrap();
    let (label, press) = refs.get().unwrap();
    let (label, press) = (label.get().unwrap(), press.get().unwrap());
    assert_eq!(view.root::<Stack>().unwrap().stable_id(), view.roots()[0]);
    cx.update_component(label, |text, _| text.value = "手动".into())
        .unwrap();
    assert_eq!(text_of(&cx, label), "手动");

    cx.activate_button(press).unwrap();
    assert_eq!(cx.read(press, |b| b.label.clone()).unwrap(), "已按");
    let messages = cx.take_program_messages();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].downcast_ref::<Pressed>(), Some(&Pressed(1)));
}

#[test]
fn an_element_fills_its_entity_ref_and_its_node_refs_alike() {
    let (mut cx, _, parent) = setup();
    let refs = std::cell::Cell::new(None);
    cx.mount_view(parent, || {
        let (entity_first, node_first) = (entity_ref::<Button>(), node_ref());
        let (node_second, entity_second) = (node_ref(), entity_ref::<Text>());
        let anchor = node_ref();
        refs.set(Some((
            entity_first,
            node_first,
            node_second,
            entity_second,
            anchor,
        )));
        column().children((
            button("按").entity_ref(entity_first).node_ref(node_first),
            text("标题")
                .node_ref(node_second)
                .node_ref(anchor)
                .entity_ref(entity_second),
        ))
    })
    .unwrap();
    let (entity_first, node_first, node_second, entity_second, anchor) = refs.get().unwrap();
    let button = entity_first.get().expect("the entity ref").stable_id();
    assert_eq!(node_first.get_untracked(), Some(button));
    let label = entity_second.get().expect("the entity ref").stable_id();
    assert_eq!(node_second.get_untracked(), Some(label));
    assert_eq!(anchor.get_untracked(), Some(label));
    assert_ne!(button, label);
}

#[test]
fn with_refs_hands_back_resolved_entities_or_fails_whole() {
    let (mut cx, document, _) = setup();
    let (view, (label, [first, second])) = cx
        .mount_view_root(document, || {
            let label = entity_ref::<Text>();
            let buttons = [entity_ref::<Button>(), entity_ref::<Button>()];
            with_refs(
                column().children((
                    text("标题").entity_ref(label),
                    button("一").entity_ref(buttons[0]),
                    button("二").entity_ref(buttons[1]),
                )),
                (label, buttons),
            )
        })
        .unwrap();
    assert_eq!(text_of(&cx, label), "标题");
    assert_eq!(cx.read(second, |b| b.label.clone()).unwrap(), "二");
    assert_eq!(
        children(&cx, view.roots()[0]),
        [label.stable_id(), first.stable_id(), second.stable_id()]
    );

    let before = cx.world().len();
    let error = cx
        .mount_view_root(document, || {
            let hidden = entity_ref::<Text>();
            with_refs(
                column().children(when(false, move || text("不在").entity_ref(hidden))),
                hidden,
            )
        })
        .err();
    assert_eq!(error, Some(crate::FrameworkError::InvalidInput));
    assert_eq!(cx.world().len(), before, "a failed mount leaves nothing");
}

/// What a composite's child slot holds keeps the keys it declared, under
/// the composite: `item/leading` finds the list item's leading content.
#[test]
fn a_child_slot_keeps_the_keys_its_view_declared() {
    let (mut cx, _, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            list_item("标题")
                .leading(text("头").key("leading"))
                .trailing(row().key("tools").children(text("尾").key("count")))
        })
        .unwrap();
    let item = view.roots()[0];
    let leading = cx.resolve_assembly_path(item, "leading").unwrap();
    assert_eq!(cx.world().text(leading), Some("头"));
    let count = cx.resolve_assembly_path(item, "tools/count").unwrap();
    assert_eq!(cx.world().text(count), Some("尾"));
}

/// A view mounted before a sibling lands in front of it, its roots in order;
/// a node that is not a child of the parent is refused.
#[test]
fn a_view_mounts_before_a_sibling() {
    let (mut cx, _, parent) = setup();
    let (_, (first, last)) = cx
        .mount_view(parent, || {
            let first = entity_ref::<Text>();
            let last = entity_ref::<Text>();
            with_refs(
                (text("头").entity_ref(first), text("尾").entity_ref(last)),
                (first, last),
            )
        })
        .unwrap();
    let view = cx
        .mount_view_before(parent, last.stable_id(), || (text("一"), text("二")))
        .unwrap();
    let order: Vec<_> = children(&cx, parent)
        .into_iter()
        .map(|id| cx.world().text(id).unwrap_or_default().to_owned())
        .collect();
    assert_eq!(order, ["头", "一", "二", "尾"]);
    assert_eq!(view.roots().len(), 2);
    assert_eq!(
        cx.mount_view_before(first.stable_id(), last.stable_id(), || text("外"))
            .err(),
        Some(crate::FrameworkError::InvalidInput)
    );
}

#[test]
fn list_item_slots_in_a_view_are_the_slots_set_by_hand() {
    use crate::{ListItem, ListItemSlots};
    let (mut cx, document, _) = setup();
    let item = cx
        .create_component(document, ListItem::new("文件"))
        .unwrap();
    let lead = cx.create_component(document, Text::new("▸")).unwrap();
    let tail = cx.create_component(document, Text::new("3")).unwrap();
    cx.set_list_item_slots(
        item,
        ListItemSlots {
            leading: Some(lead.stable_id()),
            content: None,
            trailing: Some(tail.stable_id()),
        },
    )
    .unwrap();
    let view = cx
        .mount_view_root(document, || {
            widget(ListItem::new("文件"))
                .leading(text("▸"))
                .trailing(text("3"))
        })
        .unwrap();
    let viewed = view.roots()[0];
    assert_eq!(shape(&cx, viewed), shape(&cx, item.stable_id()));
    let slots = cx
        .read(Entity::<ListItem>::from_stable_id(viewed), |item| {
            item.slots
        })
        .unwrap();
    assert_eq!(slots.leading, Some(children(&cx, viewed)[0]));
    assert_eq!(slots.trailing, Some(children(&cx, viewed)[1]));
}

#[test]
fn a_detached_view_is_built_and_placed_nowhere_until_something_places_it() {
    let (mut cx, document, _) = setup();
    let (view, (column_ref, spare)) = cx
        .mount_view_root(document, || {
            let column_ref = entity_ref::<Stack>();
            let spare = entity_ref::<Text>();
            let view = column()
                .entity_ref(column_ref)
                .children((text("在树里"), detached(text("备用").entity_ref(spare))));
            with_refs(view, (column_ref, spare))
        })
        .unwrap();
    assert_eq!(view.roots(), [column_ref.stable_id()]);
    assert_eq!(children(&cx, column_ref.stable_id()).len(), 1);
    assert!(cx.world().contains(spare.stable_id()));
    assert!(cx.world().node(spare.stable_id()).unwrap().parent.is_none());
    assert!(
        !cx.world()
            .document_order(document)
            .contains(&spare.stable_id())
    );

    cx.append_child(column_ref, spare).unwrap();
    assert_eq!(children(&cx, column_ref.stable_id())[1], spare.stable_id());
    assert_eq!(text_of(&cx, spare), "备用");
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

fn settle(cx: &mut AppContext, document: DocumentId, viewport: LayoutViewport) {
    for _ in 0..4 {
        cx.layout_document(document, viewport).unwrap();
        cx.flush_reactive().unwrap();
    }
}

/// A callout says what its text says and hides while that is empty; a quiet
/// one has no tint; what trails it keeps its width at the end.
#[test]
fn a_callout_follows_its_text_and_keeps_its_trailing_view() {
    let (mut cx, _, parent) = setup();
    let state = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let note = signal(String::new());
            state.set(Some(note));
            column().children((
                callout(crate::Icons::Add, nana_ui_core::StatusTone::Warning, note)
                    .quiet()
                    .trailing(button("打开")),
                callout(crate::Icons::Add, nana_ui_core::StatusTone::Warning, "固定"),
            ))
        })
        .unwrap();
    let note = state.get().unwrap();
    let [quiet, tinted] = children(&cx, view.roots()[0])[..] else {
        panic!("two callouts");
    };
    let style = |cx: &AppContext, id| cx.world().node_style(id).unwrap().clone();
    assert!(style(&cx, quiet).layout.hidden, "empty text hides it");
    assert!(!style(&cx, tinted).layout.hidden);
    assert!(
        style(&cx, quiet).interaction.base.background_mix.is_none(),
        "a quiet one has no tint"
    );
    assert!(style(&cx, tinted).interaction.base.background_mix.is_some());
    note.set("面捕已暂停".into());
    cx.flush_reactive().unwrap();
    assert!(!style(&cx, quiet).layout.hidden);
    let parts = children(&cx, quiet);
    assert_eq!(parts.len(), 2, "lead (glyph + text) and the trailing view");
    let lead_parts = children(&cx, parts[0]);
    assert_eq!(lead_parts.len(), 2, "glyph and text wrapper");
    let copy = children(&cx, lead_parts[1])[0];
    assert_eq!(text_of(&cx, Entity::from_stable_id(copy)), "面捕已暂停");
    assert_eq!(style(&cx, parts[1]).layout.flex_shrink, Some(0.0));
    assert_eq!(
        style(&cx, parts[1]).layout.margin_left,
        Some(LengthSpec::Auto)
    );
}

/// A callout's title stands above its text, follows its own source and hides
/// with the callout.
#[test]
fn a_callout_with_a_title_puts_it_above_the_text() {
    let (mut cx, _, parent) = setup();
    let state = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let title = signal(String::from("没有保存"));
            state.set(Some(title));
            callout(
                crate::Icons::Add,
                nana_ui_core::StatusTone::Warning,
                "别处改过这一部分",
            )
            .title(title)
        })
        .unwrap();
    state.get().unwrap().set("保存失败".into());
    cx.flush_reactive().unwrap();
    let lead = children(&cx, view.roots()[0])[0];
    let lines = children(&cx, children(&cx, lead)[1]);
    let texts = lines
        .iter()
        .map(|line| text_of(&cx, Entity::from_stable_id(*line)))
        .collect::<Vec<_>>();
    assert_eq!(texts, ["保存失败", "别处改过这一部分"]);
    let color = |line| cx.world().node_style(line).unwrap().foreground_role();
    assert_eq!(
        color(lines[1]),
        Some(nana_ui_core::SemanticColorRole::Muted)
    );
    assert_ne!(color(lines[0]), color(lines[1]));
}

/// A callout keeps a short trailing button inline, wraps the trailing button
/// onto the last line when text wraps or the localized trailing button is too
/// wide, keeps a quiet multi-line icon aligned with the first line, and lays
/// out `.actions(...)` underneath without leaving an empty gap when hidden.
#[test]
fn a_callout_wraps_trailing_when_needed_and_places_actions_below() {
    let (mut cx, document, parent) = setup();
    let actions_shown = std::cell::Cell::new(None);
    let callout_text = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let show_actions = signal(true);
            let action_note = signal(String::from("需要安装组件"));
            actions_shown.set(Some(show_actions));
            callout_text.set(Some(action_note));
            column().width(LengthSpec::Fill).gap(8.0).children((
                callout(
                    crate::Icons::Add,
                    nana_ui_core::StatusTone::Warning,
                    "未开启",
                )
                .quiet()
                .trailing(button("打开")),
                callout(
                    crate::Icons::Add,
                    nana_ui_core::StatusTone::Warning,
                    "現在の環境では複数の出力先が同時に有効になっているため、設定を確認して不要な項目を整理してください",
                )
                .quiet()
                .trailing(button("開く")),
                callout(
                    crate::Icons::Add,
                    nana_ui_core::StatusTone::Warning,
                    "確認が必要です",
                )
                .quiet()
                .trailing(button("NDI Runtime を今すぐダウンロードして確認する")),
                callout(
                    crate::Icons::Add,
                    nana_ui_core::StatusTone::Warning,
                    action_note,
                )
                .quiet()
                .actions(
                    row()
                        .width(LengthSpec::Fill)
                        .gap(8.0)
                        .visible(show_actions)
                        .children((button("安装"), button("再确认"))),
                ),
            ))
        })
        .unwrap();
    let mut policy = nana_text::font::FallbackPolicy::empty();
    policy.set_generic(nana_text::font::GenericFamily::SansSerif, ["Noto Sans SC"]);
    let mut fonts = nana_text::font::FontSystem::with_policy(policy);
    fonts
        .register_file(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../nana-ui-core/assets/fonts/NotoSansSC-Variable.ttf"
            ),
            &nana_text::font::FaceDescriptor::default(),
        )
        .expect("the bundled UI face registers");
    let mut shaper = crate::NanaTextEngineShaper::new(std::sync::Arc::new(std::sync::Mutex::new(
        nana_text::NativeTextEngine::new(fonts),
    )));
    let mut lay_out_with_text = |cx: &mut AppContext| {
        for _ in 0..3 {
            cx.flush_reactive().unwrap();
            let work = cx.take_system_work();
            cx.resolve_styles(&work.style).unwrap();
            cx.shape_text(&work.text, &mut shaper).unwrap();
            cx.layout_document(document, LayoutViewport::new(328.0, 600.0))
                .unwrap();
        }
    };
    lay_out_with_text(&mut cx);
    let [inline, wrapped_copy, wrapped_btn, with_actions] = children(&cx, view.roots()[0])[..]
    else {
        panic!("four callouts");
    };
    let box_of = |cx: &AppContext, id| cx.world().layout_box(id).unwrap();

    // 1. Short text + short trailing button stays on one line.
    let [inline_lead, inline_trail] = children(&cx, inline)[..] else {
        panic!("inline lead + trailing");
    };
    let inline_text = children(&cx, children(&cx, inline_lead)[1])[0];
    let inline_text_box = box_of(&cx, inline_text);
    let inline_trail_box = box_of(&cx, inline_trail);
    assert!(
        inline_trail_box.y < inline_text_box.y + inline_text_box.height,
        "short trailing stays inline: text={inline_text_box:?}, trail={inline_trail_box:?}"
    );
    assert!(
        inline_trail_box.x >= inline_text_box.x + inline_text_box.width - 0.5,
        "short trailing sits to the right of text: text={inline_text_box:?}, trail={inline_trail_box:?}"
    );

    // 2. Long wrapping text + trailing wraps trailing onto the last line and
    //    keeps the quiet icon aligned to the first line.
    let [wrap_lead, wrap_trail] = children(&cx, wrapped_copy)[..] else {
        panic!("wrapped_copy lead + trailing");
    };
    let [wrap_glyph, wrap_text_col] = children(&cx, wrap_lead)[..] else {
        panic!("wrapped_copy glyph + text");
    };
    let wrap_text = children(&cx, wrap_text_col)[0];
    let wrap_glyph_box = box_of(&cx, wrap_glyph);
    let wrap_text_box = box_of(&cx, wrap_text);
    let wrap_trail_box = box_of(&cx, wrap_trail);
    assert!(
        wrap_text_box.width > 240.0,
        "wrapped callout keeps full text width: {wrap_text_box:?}"
    );
    assert!(
        wrap_trail_box.y >= wrap_text_box.y + wrap_text_box.height - 0.5,
        "trailing wraps onto the line below long text: text={wrap_text_box:?}, trail={wrap_trail_box:?}"
    );
    assert!(
        wrap_glyph_box.y < wrap_text_box.y + 12.0,
        "quiet icon stays near the first line: glyph={wrap_glyph_box:?}, text={wrap_text_box:?}"
    );

    // 3. Short text + wide localized trailing button wraps trailing below text
    //    without squishing the text.
    let [wide_lead, wide_trail] = children(&cx, wrapped_btn)[..] else {
        panic!("wrapped_btn lead + trailing");
    };
    let wide_text = children(&cx, children(&cx, wide_lead)[1])[0];
    let wide_text_box = box_of(&cx, wide_text);
    let wide_trail_box = box_of(&cx, wide_trail);
    assert!(
        wide_text_box.width > 240.0,
        "text keeps width instead of squeezing: {wide_text_box:?}"
    );
    assert!(
        wide_trail_box.y >= wide_text_box.y + wide_text_box.height - 0.5,
        "wide trailing wraps below text: text={wide_text_box:?}, trail={wide_trail_box:?}"
    );

    // 4. `.actions(...)` sits below the text, adds no gap when hidden, and hides
    //    together with the callout when text is cleared.
    let [act_row, act_bar] = children(&cx, with_actions)[..] else {
        panic!("actions callout header + actions");
    };
    let act_row_box = box_of(&cx, act_row);
    let act_bar_box = box_of(&cx, act_bar);
    let full_box = box_of(&cx, with_actions);
    assert!(
        act_bar_box.y >= act_row_box.y + act_row_box.height - 0.5,
        "actions sit below callout row: row={act_row_box:?}, actions={act_bar_box:?}"
    );
    assert!(full_box.height > act_row_box.height + 10.0);

    actions_shown.get().unwrap().set(false);
    lay_out_with_text(&mut cx);
    let collapsed_box = box_of(&cx, with_actions);
    let collapsed_row_box = box_of(&cx, act_row);
    assert!(
        (collapsed_box.height - (collapsed_row_box.height + 8.0)).abs() < 1.0,
        "hiding actions leaves no empty gap: card={collapsed_box:?}, row={collapsed_row_box:?}"
    );

    callout_text.get().unwrap().set(String::new());
    cx.flush_reactive().unwrap();
    assert!(
        cx.world().node_style(with_actions).unwrap().layout.hidden,
        "empty text hides callout together with its actions"
    );
}

/// A heading line gives up its title's width before its tools'; the foot
/// fade of a scroll area takes no input.
#[test]
fn a_heading_row_keeps_its_tools_and_a_foot_fade_takes_no_input() {
    let (mut cx, _, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            column().children((
                heading_row(
                    text("很长的分组标题"),
                    heading_tools(widget(crate::IconButton::tool(crate::Icons::Add, "添加"))),
                ),
                scroll_foot_fade(12.0, nana_ui_core::SemanticColorRole::Surface),
            ))
        })
        .unwrap();
    let [row, fade] = children(&cx, view.roots()[0])[..] else {
        panic!("a heading and a fade");
    };
    let [title, tools] = children(&cx, row)[..] else {
        panic!("title and tools");
    };
    let layout = |cx: &AppContext, id| cx.world().node_style(id).unwrap().layout.clone();
    assert_eq!(layout(&cx, title).flex_shrink, Some(1.0));
    assert_eq!(layout(&cx, title).min_width, Some(LengthSpec::Px(0.0)));
    assert_eq!(layout(&cx, tools).flex_shrink, Some(0.0));
    let tool = children(&cx, tools)[0];
    cx.read(
        Entity::<crate::IconButton>::from_stable_id(tool),
        |button| {
            assert!(button.compact);
        },
    )
    .unwrap();
    let fade = layout(&cx, fade);
    assert_eq!(
        fade.pointer_events,
        Some(nana_ui_core::PointerEventsSpec::None)
    );
    assert!(fade.paint.mask.is_some());
}

/// A labelled heading tool, a button or a menu's trigger, is as tall as an
/// icon tool, so either keeps the heading line's height.
#[test]
fn a_labelled_heading_tool_is_as_tall_as_an_icon_tool() {
    let (mut cx, document, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            heading_row(
                text("面捕来源"),
                heading_tools(
                    crate::view::row().children((
                        widget(crate::IconButton::tool(crate::Icons::Close, "关闭")),
                        widget(
                            Button::tool("添加")
                                .icon(crate::Icons::Add)
                                .kind(nana_ui_core::ButtonKind::Primary),
                        ),
                        widget(crate::ActionMenu::new().trigger_tool(
                            crate::Icons::Add,
                            "添加对象",
                            nana_ui_core::ButtonKind::Subtle,
                        )),
                    )),
                ),
            )
        })
        .unwrap();
    cx.layout_document(document, LayoutViewport::new(320.0, 240.0))
        .unwrap();
    let [_, tools] = children(&cx, view.roots()[0])[..] else {
        panic!("title and tools");
    };
    let mut leaves = children(&cx, tools);
    while leaves.len() == 1 {
        leaves = children(&cx, leaves[0]);
    }
    let [icon, labelled, menu] = leaves[..] else {
        panic!("three tools, got {}", leaves.len());
    };
    let menu_id = menu;
    let icon = cx.world().layout_box(icon).unwrap();
    for tool in [labelled, menu] {
        let tool = cx.world().layout_box(tool).unwrap();
        assert_eq!(tool.height, icon.height);
        assert_eq!(tool.y, icon.y);
        assert!(
            tool.width > icon.width,
            "the label shows: {tool:?} vs {icon:?}"
        );
    }
    assert_eq!(
        cx.world().text(menu_id),
        Some("添加对象"),
        "the menu's label is laid out"
    );
}

/// A compact segmented control is as tall as an icon tool, wrapping or not,
/// so a heading choice keeps the heading line's height; its options sit
/// inside its track.
#[test]
fn a_compact_segmented_control_is_as_tall_as_an_icon_tool() {
    let (mut cx, document, parent) = setup();
    let line = cx
        .world()
        .theme()
        .typography()
        .line_height(nana_ui_core::LineRole::Line);
    let choice = |wrap: bool| {
        widget(crate::SegmentedControl::new().compact(true).wrap(wrap)).children((
            segmented_option("优先级").selected(|| true),
            segmented_option("状态"),
        ))
    };
    let view = cx
        .mount_view(parent, move || {
            heading_row(
                text("优先级"),
                heading_tools(crate::view::row().children((
                    widget(crate::IconButton::tool(crate::Icons::Add, "添加")),
                    choice(true),
                    choice(false),
                ))),
            )
        })
        .unwrap();
    cx.layout_document(document, LayoutViewport::new(480.0, 240.0))
        .unwrap();
    let row = view.roots()[0];
    let [_, tools] = children(&cx, row)[..] else {
        panic!("title and tools");
    };
    let mut leaves = children(&cx, tools);
    while leaves.len() == 1 {
        leaves = children(&cx, leaves[0]);
    }
    let [icon, wrapping, single] = leaves[..] else {
        panic!("three tools, got {}", leaves.len());
    };
    let rect = |id| cx.world().layout_box(id).unwrap();
    let tool = rect(icon);
    assert_eq!(tool.height, 24.0);
    assert_eq!(rect(row).height, line, "the heading line keeps its height");
    for control in [wrapping, single] {
        let track = rect(control);
        assert_eq!(track.height, tool.height, "{track:?} beside {tool:?}");
        assert_eq!(track.y, tool.y);
        for option in children(&cx, control) {
            let option = rect(option);
            assert!(
                option.y > track.y && option.y + option.height < track.y + track.height,
                "{option:?} inside {track:?}"
            );
        }
    }
    cx.read(
        Entity::<crate::SegmentedOption>::from_stable_id(children(&cx, single)[0]),
        |option| assert_eq!(option.step(), nana_ui_core::ControlSize::Small),
    )
    .unwrap();
}

/// A keycap is as tall as the installed theme's keycap, so a compact theme
/// shrinks a shortcut with the controls around it.
#[test]
fn a_keycap_follows_the_installed_keycap_height() {
    let (mut cx, document, parent) = setup();
    let view = cx.mount_view(parent, || row().children(kbd("K"))).unwrap();
    let cap = children(&cx, view.roots()[0])[0];
    let viewport = LayoutViewport::new(320.0, 240.0);
    cx.layout_document(document, viewport).unwrap();
    let height = |cx: &AppContext| cx.world().layout_box(cap).unwrap().height;
    assert_eq!(height(&cx), nana_ui_core::KEYCAP_METRICS.height);
    assert!(
        cx.world().layout_box(cap).unwrap().width >= height(&cx),
        "a one-letter cap is at least square"
    );

    let compact = nana_ui_core::COMPACT_METRICS;
    assert!(compact.keycap.height < nana_ui_core::KEYCAP_METRICS.height);
    cx.set_style_tokens(
        nana_ui_core::ThemeAppearance::Dark,
        compact,
        nana_ui_core::SemanticPalette::dark(),
        nana_ui_core::SemanticPalette::dark().surface,
    )
    .unwrap();
    cx.layout_document(document, viewport).unwrap();
    assert_eq!(height(&cx), compact.keycap.height);
}

/// A `Stack` takes a theme-relative wash and border, and a fully round
/// corner that does not need its height, from its own builder.
#[test]
fn a_stack_takes_mixes_and_a_full_radius_from_its_builder() {
    use nana_ui_core::{RadiusTier, SemanticColorMix, SemanticColorRole};
    let (mut cx, _, parent) = setup();
    let wash = SemanticColorMix::alpha(SemanticColorRole::Accent, 0.12);
    let rim = SemanticColorMix::alpha(SemanticColorRole::Accent, 0.4);
    let view = cx
        .mount_view(parent, move || {
            widget(
                Stack::row(0.0)
                    .surface_mix(wash)
                    .border_mix(rim, 1.0)
                    .radius(RadiusTier::Full),
            )
            .key("pill")
        })
        .unwrap();
    let id = view.roots()[0];
    let style = cx.world().node_style(id).unwrap();
    assert_eq!(style.interaction.base.background_mix, Some(wash));
    assert_eq!(style.interaction.base.border_mix, Some(rim));
    assert_eq!(style.layout.border_width, Some(1.0));
    assert_eq!(style.radius_tier(), Some(RadiusTier::Full));
    assert_eq!(
        RadiusTier::Full.resolve(nana_ui_core::UI_METRICS),
        nana_ui_core::FULL_RADIUS
    );
}

/// `.grow()` gives a switching block's container the rest of its parent's
/// main axis, so a branch that fills has room to fill; without it the
/// container takes its content's size.
#[test]
fn a_growing_switch_container_takes_the_space_left() {
    let (mut cx, _, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            column().key("page").children((
                dynamic(signal(0u32), |_: &u32| text("a")).key("plain"),
                dynamic(signal(0u32), |_: &u32| text("b"))
                    .grow()
                    .key("grown"),
                when(signal(true), || text("c")).grow().key("when"),
            ))
        })
        .unwrap();
    let root = view.roots()[0];
    let layout = |cx: &AppContext, path: &str| {
        let id = cx.resolve_assembly_path(root, path).unwrap();
        cx.world().node_style(id).unwrap().layout.clone()
    };
    for path in ["grown", "when"] {
        let grown = layout(&cx, path);
        assert_eq!(grown.flex_grow, Some(1.0), "{path}");
        assert_eq!(grown.flex_basis, Some(LengthSpec::Px(0.0)), "{path}");
        assert_eq!(grown.min_height, Some(LengthSpec::Px(0.0)), "{path}");
    }
    assert_ne!(layout(&cx, "plain").flex_grow, Some(1.0));
}

/// The same outside a virtual list: a `dynamic` at the top of a view, a
/// kept-alive one switching back to a branch it kept, and rows an `each`
/// adds after it was built, each keyed under its container.
#[test]
fn keys_of_branches_and_rows_built_after_mount_resolve_by_path() {
    let (mut cx, _, parent) = setup();
    let signals = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let mode = signal(0u32);
            let items = signal(vec![1u32]);
            signals.set(Some((mode, items)));
            column().key("page").children((
                dynamic(mode, |mode: &u32| text(format!("{mode}")).key("b")).key("switch"),
                dynamic(mode, |mode: &u32| text(format!("{mode}")).key("b"))
                    .keep_alive()
                    .key("kept"),
                each(
                    items,
                    |id| *id,
                    |id| {
                        column()
                            .key(format!("r{id}"))
                            .children(text(format!("行 {id}")).key("title"))
                    },
                )
                .key("list"),
            ))
        })
        .unwrap();
    let (mode, items) = signals.get().unwrap();
    let root = view.roots()[0];
    let at = |cx: &AppContext, path: &str| {
        let id = cx
            .resolve_assembly_path(root, path)
            .unwrap_or_else(|| panic!("{path} resolves"));
        text_of(cx, Entity::from_stable_id(id))
    };
    assert_eq!(at(&cx, "switch/b"), "0");
    mode.set(1);
    items.set(vec![1, 2]);
    cx.flush_reactive().unwrap();
    assert_eq!(at(&cx, "switch/b"), "1");
    assert_eq!(at(&cx, "kept/b"), "1");
    assert_eq!(at(&cx, "list/r2/title"), "行 2", "a row added later");
    assert_eq!(at(&cx, "list/r1/title"), "行 1");
    mode.set(0);
    cx.flush_reactive().unwrap();
    assert_eq!(at(&cx, "kept/b"), "0", "the kept branch, shown again");
    assert_eq!(at(&cx, "switch/b"), "0");
}

#[test]
fn a_scroll_area_told_to_follow_its_end_goes_there() {
    let (mut cx, document, parent) = setup();
    let follow = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let end = signal(false);
            follow.set(Some(end));
            widget(
                crate::ScrollView::new(crate::ScrollAxes::Vertical).with_layout(|l| {
                    l.height = Some(LengthSpec::Px(100.0));
                }),
            )
            .bind(move |scroll| scroll.follow_end = end.get())
            .children(widget(
                Stack::column(0.0).with_layout(|l| l.height = Some(LengthSpec::Px(1_000.0))),
            ))
        })
        .unwrap();
    let scroll = view.roots()[0];
    let viewport = LayoutViewport::new(320.0, 600.0);
    settle(&mut cx, document, viewport);
    assert_eq!(cx.world().scroll_offset(scroll).unwrap_or_default().y, 0.0);

    follow.get().unwrap().set(true);
    cx.flush_reactive().unwrap();
    let max = cx.world().scroll_metrics(scroll).unwrap().max_offset().y;
    assert!(max > 0.0);
    assert_eq!(cx.world().scroll_offset(scroll).unwrap().y, max);
}

#[test]
fn a_form_field_control_and_a_modal_close_action_mount_as_their_setters_place_them() {
    use crate::{Dialog, FormField, ModalSlots};
    let (mut cx, document, _) = setup();
    let field = cx
        .create_component(document, FormField::new("邮箱"))
        .unwrap();
    let input = cx
        .create_detached_component(document, TextInput::new(""))
        .unwrap();
    cx.set_form_field_control(field, Some(input.stable_id()))
        .unwrap();
    let dialog = cx
        .create_component(document, Dialog::new("重命名"))
        .unwrap();
    let body = cx
        .create_detached_component(document, Text::new("正文"))
        .unwrap();
    let close = cx
        .create_detached_component(document, Button::new("关闭"))
        .unwrap();
    cx.set_modal_slots(
        dialog,
        ModalSlots {
            body: Some(body.stable_id()),
            close_action: Some(close.stable_id()),
            ..ModalSlots::default()
        },
    )
    .unwrap();

    let views = cx
        .mount_view_root(document, || {
            (
                widget(FormField::new("邮箱")).control(text_input()),
                widget(Dialog::new("重命名"))
                    .body(text("正文"))
                    .close_action(button("关闭")),
            )
        })
        .unwrap();
    assert_eq!(shape(&cx, views.roots()[0]), shape(&cx, field.stable_id()));
    assert_eq!(shape(&cx, views.roots()[1]), shape(&cx, dialog.stable_id()));
    let viewed = Entity::<FormField>::from_stable_id(views.roots()[0]);
    assert_eq!(
        cx.read(viewed, |field| field.control).unwrap(),
        Some(children(&cx, viewed.stable_id())[0])
    );
}

/// `.model(signal)` on a dialog: the signal opens and closes it, and what
/// the host does on its own (here, closing it) comes back into the signal,
/// so the next `true` opens it again.
#[test]
fn a_dialogs_model_opens_it_and_hears_the_host_close_it() {
    use crate::{Dialog, OverlayHost};
    let (mut cx, document, _) = setup();
    let open = std::cell::Cell::new(None);
    let (_view, (host, dialog)) = cx
        .mount_view_root(document, || {
            let shown = signal(false);
            open.set(Some(shown));
            let (host, dialog) = (entity_ref::<OverlayHost>(), entity_ref::<Dialog>());
            with_refs(
                widget(OverlayHost::new())
                    .entity_ref(host)
                    .children((widget(Dialog::new("导出"))
                        .entity_ref(dialog)
                        .body(text("正文"))
                        .model(shown),)),
                (host, dialog),
            )
        })
        .unwrap();
    let open = open.get().unwrap();
    let active = |cx: &AppContext| cx.world().overlay_host(host.stable_id()).unwrap().active;
    assert_eq!(active(&cx), None);

    open.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(active(&cx), Some(dialog.stable_id()));

    assert!(cx.dismiss_overlay(host).unwrap());
    cx.flush_reactive().unwrap();
    assert!(!open.get_untracked(), "the host closed it");

    open.set(true);
    cx.flush_reactive().unwrap();
    assert!(cx.read(dialog, |dialog| dialog.open).unwrap());
    assert!(!cx.world().surface_closed(dialog.stable_id()), "open again");
}

/// Tabs on one line, wider than the strip they are in: a tab the application
/// chooses comes into view, and stays there when the strip gets narrower.
#[test]
fn a_chosen_option_comes_into_view_in_a_horizontal_strip() {
    use crate::{ScrollAxes, ScrollView, SegmentedControl};
    let (mut cx, document, _) = setup();
    let parts = std::cell::Cell::new(None);
    let _view = cx
        .mount_view_root(document, || {
            let (chosen, strip) = (signal(0), entity_ref::<ScrollView>());
            parts.set(Some((chosen, strip)));
            let tabs = (0..8)
                .map(|at| {
                    segmented_option(format!("Settings page {at}"))
                        .selected(move || chosen.get() == at)
                        .min_width(LengthSpec::Px(120.0))
                        .into_any()
                })
                .collect::<Vec<_>>();
            widget(
                ScrollView::new(ScrollAxes::Horizontal)
                    .with_layout(|layout| layout.width = Some(LengthSpec::Fill)),
            )
            .entity_ref(strip)
            .children(widget(SegmentedControl::new().wrap(false)).children(tabs))
        })
        .unwrap();
    let (chosen, strip) = parts.get().unwrap();
    let strip = strip.get().unwrap().stable_id();
    let tabs = children(&cx, children(&cx, strip)[0]);
    let shown = |cx: &AppContext, tab: usize| {
        let tab = cx.world().layout_box(tabs[tab]).unwrap();
        let view = cx.world().layout_box(strip).unwrap();
        let from = view.x + cx.world().scroll_offset(strip).unwrap_or_default().x;
        tab.x >= from && tab.right() <= from + view.width
    };
    cx.layout_document(document, LayoutViewport::new(400.0, 200.0))
        .unwrap();
    assert!(!shown(&cx, 7), "the tabs are wider than the strip");

    chosen.set(5);
    cx.flush_reactive().unwrap();
    assert!(shown(&cx, 5) && !shown(&cx, 0));

    cx.layout_document(document, LayoutViewport::new(200.0, 200.0))
        .unwrap();
    assert!(shown(&cx, 5), "the narrower strip still shows it");
}

/// A tab far along that is chosen from the start is in view at the first
/// layout.
#[test]
fn an_option_chosen_from_the_start_is_in_view_at_the_first_layout() {
    use crate::{ScrollAxes, ScrollView, SegmentedControl};
    let (mut cx, document, _) = setup();
    let parts = std::cell::Cell::new(None);
    let _view = cx
        .mount_view_root(document, || {
            let strip = entity_ref::<ScrollView>();
            parts.set(Some(strip));
            let tabs = (0..8)
                .map(|at| {
                    segmented_option(format!("Settings page {at}"))
                        .selected(at == 7)
                        .min_width(LengthSpec::Px(120.0))
                        .into_any()
                })
                .collect::<Vec<_>>();
            widget(
                ScrollView::new(ScrollAxes::Horizontal)
                    .with_layout(|layout| layout.width = Some(LengthSpec::Fill)),
            )
            .entity_ref(strip)
            .children(widget(SegmentedControl::new().wrap(false)).children(tabs))
        })
        .unwrap();
    let strip = parts.get().unwrap().get().unwrap().stable_id();
    cx.layout_document(document, LayoutViewport::new(400.0, 200.0))
        .unwrap();
    let last = children(&cx, children(&cx, strip)[0])[7];
    let tab = cx.world().layout_box(last).unwrap();
    let view = cx.world().layout_box(strip).unwrap();
    let from = view.x + cx.world().scroll_offset(strip).unwrap_or_default().x;
    assert!(tab.x >= from && tab.right() <= from + view.width);
}

/// The content of a popover that is only there while it is open goes before
/// `open` reaches the popover; focus in it comes back to the trigger.
#[test]
fn focus_in_a_popovers_removed_content_returns_to_its_trigger() {
    use crate::Popover;
    let (mut cx, document, _) = setup();
    let parts = std::cell::Cell::new(None);
    let _view = cx
        .mount_view_root(document, || {
            let (open, trigger, item) = (signal(true), node_ref(), node_ref());
            parts.set(Some((open, trigger, item)));
            widget(Popover::new().trigger("日期"))
                .node_ref(trigger)
                .bind(move |popover| popover.open = open.get())
                .children(when(
                    move || open.get(),
                    move || button("今天").node_ref(item),
                ))
        })
        .unwrap();
    let (open, trigger, item) = parts.get().unwrap();
    let item = item.get_untracked().unwrap();
    assert!(cx.focus_node(document, item).unwrap());

    open.set(false);
    cx.flush_reactive().unwrap();
    assert!(!cx.world().contains(item));
    assert_eq!(cx.world().focused(document), trigger.get_untracked());
}

/// Focus the application moved elsewhere before it closed the popover stays
/// where it was put.
#[test]
fn focus_moved_away_before_a_popover_closes_stays_there() {
    use crate::Popover;
    let (mut cx, document, _) = setup();
    let parts = std::cell::Cell::new(None);
    let _view = cx
        .mount_view_root(document, || {
            let (open, item, next) = (signal(true), node_ref(), node_ref());
            parts.set(Some((open, item, next)));
            (
                widget(Popover::new().trigger("日期"))
                    .bind(move |popover| popover.open = open.get())
                    .children(when(
                        move || open.get(),
                        move || button("今天").node_ref(item),
                    )),
                button("保存").node_ref(next),
            )
        })
        .unwrap();
    let (open, item, next) = parts.get().unwrap();
    let next = next.get_untracked();
    assert!(
        cx.focus_node(document, item.get_untracked().unwrap())
            .unwrap()
    );
    assert!(cx.focus_node(document, next.unwrap()).unwrap());
    open.set(false);
    cx.flush_reactive().unwrap();
    assert_eq!(cx.world().focused(document), next);
}

/// A menu built from components is opened by its signal like a dialog, and a
/// dialog that opens in its place clears the signal.
#[test]
fn an_anchored_menus_model_opens_it_and_hears_another_overlay_replace_it() {
    use crate::{ActionMenuItem, AnchoredActionMenu, Dialog, OverlayHost};
    let (mut cx, document, _) = setup();
    let signals = std::cell::Cell::new(None);
    let (_view, (host, menu, dialog)) = cx
        .mount_view_root(document, || {
            let (shown, asked) = (signal(false), signal(false));
            signals.set(Some((shown, asked)));
            let refs = (
                entity_ref::<OverlayHost>(),
                entity_ref::<AnchoredActionMenu>(),
                entity_ref::<Dialog>(),
            );
            with_refs(
                widget(OverlayHost::new()).entity_ref(refs.0).children((
                    widget(AnchoredActionMenu::new(20.0, 20.0))
                        .entity_ref(refs.1)
                        .model(shown)
                        .children(widget(ActionMenuItem::new("改名"))),
                    widget(Dialog::new("改名")).entity_ref(refs.2).model(asked),
                )),
                refs,
            )
        })
        .unwrap();
    let (shown, asked) = signals.get().unwrap();
    let active = |cx: &AppContext| cx.world().overlay_host(host.stable_id()).unwrap().active;
    assert_eq!(active(&cx), None);

    shown.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(active(&cx), Some(menu.stable_id()));

    asked.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(active(&cx), Some(dialog.stable_id()));
    assert!(!shown.get_untracked(), "the dialog took its place");

    shown.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(active(&cx), Some(menu.stable_id()));
    assert!(!asked.get_untracked());
}

/// A confirm dialog and a drawer declared open open as soon as their slots
/// are placed: the confirm dialog's buttons are made by its assembler after
/// it is built, and it waits for them.
#[test]
fn a_confirm_dialog_and_a_drawer_declared_open_open_once_their_slots_are_placed() {
    use crate::{ConfirmDialog, Drawer, OverlayHost};
    let (mut cx, document, _) = setup();
    let (_view, (hosts, confirm, drawer)) = cx
        .mount_view_root(document, || {
            let hosts = (entity_ref::<OverlayHost>(), entity_ref::<OverlayHost>());
            let (confirm, drawer) = (entity_ref::<ConfirmDialog>(), entity_ref::<Drawer>());
            with_refs(
                (
                    widget(OverlayHost::new())
                        .entity_ref(hosts.0)
                        .children((widget(ConfirmDialog::new("删除？", "不能撤销"))
                            .entity_ref(confirm)
                            .open(true),)),
                    widget(OverlayHost::new())
                        .entity_ref(hosts.1)
                        .children((widget(Drawer::new("筛选"))
                            .entity_ref(drawer)
                            .body(text("条件"))
                            .open(true),)),
                ),
                (hosts, confirm, drawer),
            )
        })
        .unwrap();
    let active =
        |host: Entity<OverlayHost>| cx.world().overlay_host(host.stable_id()).unwrap().active;
    assert_eq!(active(hosts.0), Some(confirm.stable_id()));
    assert_eq!(active(hosts.1), Some(drawer.stable_id()));
}

#[test]
fn a_title_icon_view_leads_the_header_of_a_dialog_and_a_confirm_dialog() {
    use crate::{ConfirmDialog, Dialog, ModalSurface};
    let (mut cx, document, _) = setup();
    let (_view, (dialog, confirm)) = cx
        .mount_view_root(document, || {
            let (dialog, confirm) = (entity_ref::<Dialog>(), entity_ref::<ConfirmDialog>());
            with_refs(
                (
                    widget(Dialog::new("删除").danger(true))
                        .entity_ref(dialog)
                        .title_icon(text("!"))
                        .body(text("正文")),
                    widget(ConfirmDialog::new("删除？", "不能撤销").danger(true))
                        .entity_ref(confirm)
                        .title_icon(text("!")),
                ),
                (dialog, confirm),
            )
        })
        .unwrap();
    let icon = children(&cx, dialog.stable_id())[0];
    assert_eq!(cx.world().text(icon), Some("!"));
    assert_eq!(
        cx.read(dialog, |dialog| dialog.slots().title_icon).unwrap(),
        Some(icon)
    );
    let icon = children(&cx, confirm.stable_id())[0];
    assert_eq!(cx.world().text(icon), Some("!"));
    assert_eq!(
        cx.read(confirm, |confirm| confirm
            .confirm_slots()
            .and_then(|slots| slots.title_icon))
            .unwrap(),
        Some(icon)
    );
}

#[test]
fn a_title_content_view_stands_between_the_icon_and_the_close_action() {
    use crate::{Dialog, Drawer, ModalSurface};
    let (mut cx, document, _) = setup();
    let (_view, (dialog, drawer)) = cx
        .mount_view_root(document, || {
            let (dialog, drawer) = (entity_ref::<Dialog>(), entity_ref::<Drawer>());
            with_refs(
                (
                    widget(Dialog::new("资源库"))
                        .entity_ref(dialog)
                        .title_icon(text("!"))
                        .title_content(
                            row()
                                .gap(8.0)
                                .children((text("资源库"), status_badge("已同步"))),
                        )
                        .close_action(text("x"))
                        .body(text("正文")),
                    widget(Drawer::new("筛选"))
                        .entity_ref(drawer)
                        .title_content(text("筛选 · 3")),
                ),
                (dialog, drawer),
            )
        })
        .unwrap();
    let [icon, content, body, close] = children(&cx, dialog.stable_id())[..] else {
        panic!("the dialog holds its icon, title content, body and close action")
    };
    assert_eq!(cx.world().text(icon), Some("!"));
    assert_eq!(cx.world().text(close), Some("x"));
    assert_eq!(cx.world().text(body), Some("正文"));
    let slots = cx.read(dialog, |dialog| dialog.slots().clone()).unwrap();
    assert_eq!(
        (slots.title_icon, slots.title_content, slots.close_action),
        (Some(icon), Some(content), Some(close))
    );
    let [name, badge] = children(&cx, content)[..] else {
        panic!("the title content keeps its own children")
    };
    assert_eq!(cx.world().text(name), Some("资源库"));
    assert!(cx.world().accessibility(badge).is_some());
    assert_eq!(
        cx.world()
            .accessibility(dialog.stable_id())
            .and_then(|state| state.label.clone())
            .as_deref(),
        Some("资源库"),
        "the dialog is still named by its title"
    );
    let content = children(&cx, drawer.stable_id())[0];
    assert_eq!(cx.world().text(content), Some("筛选 · 3"));
    assert_eq!(
        cx.read(drawer, |drawer| drawer.slots().title_content)
            .unwrap(),
        Some(content)
    );
}

#[test]
fn a_confirm_dialog_places_the_actions_it_is_given_and_makes_the_rest() {
    use crate::{ConfirmDialog, ConfirmSlots};
    let (mut cx, document, _) = setup();
    let by_hand = cx
        .create_component(document, ConfirmDialog::new("删除？", "不能撤销"))
        .unwrap();
    let parts = [
        cx.create_detached_component(document, Text::new("详情"))
            .unwrap()
            .stable_id(),
        cx.create_detached_component(document, Text::new("不再询问"))
            .unwrap()
            .stable_id(),
        cx.create_detached_component(document, Button::new("关闭"))
            .unwrap()
            .stable_id(),
        cx.create_detached_component(document, Button::new("算了"))
            .unwrap()
            .stable_id(),
        cx.create_detached_component(document, Button::new("稍后"))
            .unwrap()
            .stable_id(),
        cx.create_detached_component(document, Button::new("删掉"))
            .unwrap()
            .stable_id(),
    ];
    cx.set_confirm_slots(
        by_hand,
        ConfirmSlots {
            title_icon: None,
            body: Some(parts[0]),
            footer: Some(parts[1]),
            close_action: Some(parts[2]),
            cancel: parts[3],
            secondary: Some(parts[4]),
            confirm: parts[5],
        },
    )
    .unwrap();

    let (view, (given, partly)) = cx
        .mount_view_root(document, || {
            let (given, partly) = (entity_ref::<ConfirmDialog>(), entity_ref::<ConfirmDialog>());
            with_refs(
                (
                    widget(ConfirmDialog::new("删除？", "不能撤销"))
                        .entity_ref(given)
                        .body(text("详情"))
                        .footer(text("不再询问"))
                        .close_action(button("关闭"))
                        .cancel(button("算了"))
                        .secondary(button("稍后"))
                        .confirm(button("删掉")),
                    widget(
                        ConfirmDialog::new("删除？", "不能撤销")
                            .confirm_label("删除")
                            .cancel_label("保留"),
                    )
                    .entity_ref(partly)
                    .cancel(button("算了")),
                ),
                (given, partly),
            )
        })
        .unwrap();
    assert_eq!(shape(&cx, view.roots()[0]), shape(&cx, by_hand.stable_id()));
    // Only the missing confirm action is made, from the label.
    let labels = children(&cx, partly.stable_id())
        .into_iter()
        .map(|id| {
            cx.read(Entity::<Button>::from_stable_id(id), |button| {
                button.label.clone()
            })
            .unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(labels, ["算了", "删除"]);
    // Reassembly refreshes what it made and leaves the given buttons alone.
    cx.set_confirm_state(given, true, false).unwrap();
    cx.assemble_confirm_dialog(given).unwrap();
    cx.assemble_confirm_dialog(partly).unwrap();
    let cancel = children(&cx, given.stable_id())
        .into_iter()
        .find(|id| {
            cx.read(Entity::<Button>::from_stable_id(*id), |b| b.label == "算了")
                .unwrap_or(false)
        })
        .unwrap();
    assert!(
        !cx.read(Entity::<Button>::from_stable_id(cancel), |b| b.disabled)
            .unwrap()
    );
}

#[test]
fn a_modal_focuses_a_control_it_was_given_in_a_slot() {
    use crate::{ConfirmDialog, ModalInitialFocus};
    let (mut cx, document, _) = setup();
    let (_, (dialog, accept)) = cx
        .mount_view_root(document, || {
            let (dialog, accept) = (entity_ref::<ConfirmDialog>(), entity_ref::<Button>());
            with_refs(
                widget(ConfirmDialog::new("场景已停止", "要退出吗？"))
                    .entity_ref(dialog)
                    .confirm(button("退出").entity_ref(accept))
                    .initial_focus_on(accept),
                (dialog, accept),
            )
        })
        .unwrap();
    assert_eq!(
        cx.read(dialog, |dialog| dialog.behavior().initial_focus)
            .unwrap(),
        ModalInitialFocus::Target(accept.stable_id())
    );
}

/// A container that listens for `SizeChanged` hears the size layout gave it,
/// once per change: its first layout and each resize, not every pass.
#[test]
fn a_listening_container_hears_the_size_layout_gave_it() {
    use std::sync::{Arc, Mutex};
    let (mut cx, document, parent) = setup();
    let sizes = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::clone(&sizes);
    let width = std::cell::Cell::new(None);
    let bound = &width;
    cx.mount_view(parent, move || {
        let two_columns = signal(false);
        bound.set(Some(two_columns));
        column()
            .on(move |event: &crate::SizeChanged| {
                heard.lock().unwrap().push((event.width, event.height));
                two_columns.set(event.width >= 360.0);
            })
            .children(widget(Stack::column(0.0).with_layout(|layout| {
                layout.height = Some(LengthSpec::Px(40.0));
            })))
    })
    .unwrap();
    let two_columns = width.get().unwrap();
    cx.layout_document(document, LayoutViewport::new(400.0, 300.0))
        .unwrap();
    assert_eq!(*sizes.lock().unwrap(), [(400.0, 40.0)]);
    cx.flush_reactive().unwrap();
    assert!(two_columns.get_untracked());
    // The same size again: nothing to hear.
    cx.layout_document(document, LayoutViewport::new(400.0, 300.0))
        .unwrap();
    assert_eq!(sizes.lock().unwrap().len(), 1);
    cx.layout_document(document, LayoutViewport::new(320.0, 300.0))
        .unwrap();
    assert_eq!(*sizes.lock().unwrap(), [(400.0, 40.0), (320.0, 40.0)]);
    cx.flush_reactive().unwrap();
    assert!(!two_columns.get_untracked());
}

/// A resize laid out after an idle period, with no input and no animation
/// wake in between, starts its motion at the frame the host synced to.
#[test]
fn a_motion_started_by_layout_after_an_idle_period_begins_at_the_synced_frame() {
    use crate::{AnimatableProperty, ClipRectValue, MotionValue};
    use std::time::Duration;
    let (mut cx, document, parent) = setup();
    let node_id = std::cell::Cell::new(None);
    let bound = &node_id;
    cx.mount_view(parent, move || {
        let clipped = node_ref();
        bound.set(Some(clipped));
        column()
            .node_ref(clipped)
            .on_cx(|_: &mut Stack, event: &crate::SizeChanged, cx| {
                let clip = |width| ClipRectValue::uniform(0.0, 0.0, width, 40.0, 0.0);
                cx.node()
                    .clip_morph(clip(0.0), clip(event.width))
                    .duration(Duration::from_millis(200))
                    .start();
            })
            .children(widget(Stack::column(0.0).with_layout(|layout| {
                layout.height = Some(LengthSpec::Px(40.0));
            })))
    })
    .unwrap();
    let clipped = node_id.get().unwrap().get_untracked().unwrap();
    let shown = |cx: &AppContext, now| match cx.world().presentation_applied_value(
        clipped,
        AnimatableProperty::Clip,
        now,
    ) {
        Some(MotionValue::Clip(clip)) => Some(clip.width),
        _ => None,
    };
    let _ = cx.advance_animations(Duration::from_secs(1));
    // Five idle seconds later the host opens a frame.
    let frame = Duration::from_secs(6);
    cx.sync_presentation_clock(frame);
    cx.layout_document(document, LayoutViewport::new(400.0, 300.0))
        .unwrap();
    assert_eq!(shown(&cx, frame), Some(0.0), "it begins at this frame");
    let midway = shown(&cx, frame + Duration::from_millis(100)).unwrap();
    assert!(midway > 0.0 && midway < 400.0, "midway it shows {midway}");
}

/// A branch playing its leave hears no more of its size: its scope is gone,
/// so a handler reading the branch's own signals would read disposed ones.
#[test]
fn a_leaving_branch_hears_no_size_changes() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    let (mut cx, document, parent) = setup();
    cx.advance_animations(Duration::from_secs(10));
    let calls = Arc::new(AtomicUsize::new(0));
    let heard = Arc::clone(&calls);
    let flag = std::cell::Cell::new(None);
    let bound = &flag;
    cx.mount_view(parent, move || {
        let open = signal(true);
        bound.set(Some(open));
        when(open, move || {
            let own = signal(1.0f32);
            let heard = Arc::clone(&heard);
            column()
                .on(move |event: &crate::SizeChanged| {
                    heard.fetch_add(1, Ordering::SeqCst);
                    own.set(event.width + own.get());
                })
                .children(widget(Stack::column(0.0).with_layout(|layout| {
                    layout.height = Some(LengthSpec::Px(40.0));
                })))
        })
        .transition(Transition::fade(Duration::from_millis(200)))
    })
    .unwrap();
    cx.layout_document(document, LayoutViewport::new(400.0, 300.0))
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let branch = children(&cx, parent)[0];

    flag.get().unwrap().set(false);
    cx.flush_reactive().unwrap();
    assert!(cx.world().contains(branch), "it stays while it leaves");
    cx.layout_document(document, LayoutViewport::new(320.0, 300.0))
        .unwrap();
    cx.flush_reactive().unwrap();
    assert_eq!(
        cx.world().layout_box(branch).map(|bounds| bounds.width),
        Some(320.0),
        "the leaving branch was resized"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1, "and did not hear it");
    cx.advance_animations(Duration::from_secs(11));
    assert!(!cx.world().contains(branch));
}

/// The fields an application binds beyond the plain setters: named writers,
/// hidden-while-empty, and the rules some fields carry.
mod control_fields {
    use super::*;
    use crate::view::fields::{self, FromString, HiddenWhenEmpty};
    use std::sync::Arc;

    fn hidden(cx: &AppContext, id: StableNodeId) -> bool {
        cx.world().node_style(id).unwrap().layout.hidden
    }

    #[test]
    fn a_field_hidden_while_empty_shows_and_hides_with_its_value() {
        let (mut cx, _, parent) = setup();
        let state = std::cell::Cell::new(None);
        let view = cx
            .mount_view(parent, || {
                let title = signal(String::new());
                let rows = signal(Vec::<crate::SelectOption>::new());
                state.set(Some((title, rows)));
                column().children((
                    text("").prop::<_, HiddenWhenEmpty<fields::text::value>>(title),
                    select().prop::<_, HiddenWhenEmpty<fields::select::options>>(rows),
                    empty_state("").prop::<_, HiddenWhenEmpty<fields::empty_state::title>>(
                        move || Arc::<str>::from(title.get()),
                    ),
                    labeled_value("型号")
                        .prop::<_, HiddenWhenEmpty<FromString<fields::labeled_value::value>>>(
                            title,
                        ),
                ))
            })
            .unwrap();
        let nodes = children(&cx, view.roots()[0]);
        assert!(nodes.iter().all(|node| hidden(&cx, *node)), "all empty");
        let (title, rows) = state.get().unwrap();
        title.set("有了".into());
        rows.set(vec![crate::SelectOption::new("a", "A")]);
        cx.flush_reactive().unwrap();
        assert!(nodes.iter().all(|node| !hidden(&cx, *node)), "all shown");
        assert_eq!(text_of(&cx, Entity::from_stable_id(nodes[0])), "有了");
        title.set(String::new());
        cx.flush_reactive().unwrap();
        assert!(hidden(&cx, nodes[0]) && hidden(&cx, nodes[2]) && hidden(&cx, nodes[3]));
        assert!(!hidden(&cx, nodes[1]), "the select keeps its options");
    }

    #[test]
    fn fields_keep_their_rules() {
        let (mut cx, _, parent) = setup();
        let state = std::cell::Cell::new(None);
        let view = cx
            .mount_view(parent, || {
                let tab = signal(Arc::<str>::from("a"));
                let message = signal(String::new());
                let label = signal(Arc::<str>::from("更多"));
                state.set(Some((tab, message, label)));
                column().children((
                    tabs().selected(tab),
                    empty_state("出错了").prop::<_, fields::empty_state::message>(message),
                    action_menu(label).open(true),
                    button("删除").kind(nana_ui_core::ButtonKind::Danger),
                ))
            })
            .unwrap();
        let nodes = children(&cx, view.roots()[0]);
        let (tab, message, label) = state.get().unwrap();

        tab.set("b".into());
        message.set("网络断开".into());
        label.set("".into());
        cx.flush_reactive().unwrap();

        cx.read(Entity::<crate::Tabs>::from_stable_id(nodes[0]), |strip| {
            assert_eq!(strip.selected.as_deref(), Some("b"));
            assert_eq!(
                strip.focus.as_deref(),
                Some("b"),
                "the strip's focus follows"
            );
        })
        .unwrap();
        cx.read(
            Entity::<crate::EmptyState>::from_stable_id(nodes[1]),
            |state| assert_eq!(state.message.as_deref(), Some("网络断开")),
        )
        .unwrap();
        cx.read(
            Entity::<crate::ActionMenu>::from_stable_id(nodes[2]),
            |menu| {
                assert!(!menu.popover.open, "a menu without a trigger closes");
            },
        )
        .unwrap();
        cx.read(Entity::<Button>::from_stable_id(nodes[3]), |button| {
            assert_eq!(button.kind, nana_ui_core::ButtonKind::Danger)
        })
        .unwrap();

        message.set(String::new());
        cx.flush_reactive().unwrap();
        cx.read(
            Entity::<crate::EmptyState>::from_stable_id(nodes[1]),
            |state| assert_eq!(state.message, None, "an empty message is none"),
        )
        .unwrap();
    }

    #[test]
    fn inspect_and_set_field_reach_the_new_controls() {
        let (mut cx, _, parent) = setup();
        let view = cx
            .mount_view(parent, || {
                action_menu_item("重命名").accessible_name("重命名预设")
            })
            .unwrap();
        let item = view.roots()[0];
        let inspected = cx.inspect(item).unwrap();
        assert_eq!(inspected.control, Some("ActionMenuItem"));
        cx.set_field(item, "disabled", "true").unwrap();
        cx.read(
            Entity::<crate::ActionMenuItem>::from_stable_id(item),
            |item| {
                assert!(item.disabled);
                assert_eq!(&*item.accessible_name, "重命名预设");
            },
        )
        .unwrap();
    }
}

/// A suspense closed while its resource still loads releases its hold
/// without touching the boundary's own state, which goes first.
#[test]
fn a_suspense_closed_while_loading_is_disposed_without_a_fault() {
    let (mut cx, _, parent) = setup();
    let handles = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let open = signal(true);
            handles.set(Some(open));
            when(open, || {
                suspense(
                    || text("加载中"),
                    || {
                        let data = resource(|| (), |()| std::future::pending::<u32>());
                        text(move || format!("{:?}", data.get()))
                    },
                )
            })
        })
        .unwrap();
    cx.take_system_work();
    let tasks = task_count();
    handles.get().unwrap().set(false);
    cx.flush_reactive().unwrap();
    assert_eq!(task_count(), tasks - 1, "the pending fetch is dropped");
    view.unmount(&mut cx).unwrap();
}

/// An aborted future may abort or spawn tasks while it is dropped.
#[test]
fn an_aborted_future_may_use_the_executor_while_it_is_dropped() {
    struct OnDrop(Option<super::task::Task>);
    impl Drop for OnDrop {
        fn drop(&mut self) {
            if let Some(task) = self.0.take() {
                task.abort();
            }
            spawn_local(async {}).abort();
        }
    }
    let inner = spawn_local(std::future::pending());
    let guard = OnDrop(Some(inner));
    let outer = spawn_local(async move {
        let _guard = guard;
        std::future::pending::<()>().await;
    });
    outer.abort();
    assert!(!inner.is_running());
}

/// An effect that reads a signal and a computed of that signal runs once
/// per write.
#[test]
fn an_effect_over_a_signal_and_its_computed_runs_once_per_write() {
    let (mut cx, _, _) = setup();
    let count = signal(1u32);
    let doubled = computed(move || count.get() * 2);
    let tripled = computed(move || count.get() * 3);
    let runs = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let seen = runs.clone();
    let _watch = watch_effect(move || {
        let _ = (count.get(), doubled.get(), tripled.get());
        seen.set(seen.get() + 1);
    });
    assert_eq!(runs.get(), 1);
    count.set(2);
    cx.flush_reactive().unwrap();
    assert_eq!(runs.get(), 2, "one run for one write");
    count.set(3);
    cx.flush_reactive().unwrap();
    assert_eq!(runs.get(), 3);
}

/// A reader of one row, outside the list, follows the row out of the list
/// and back in: its trigger is released with the row, and it is told then.
#[test]
fn a_reader_of_a_removed_row_follows_it_out_and_back() {
    let (mut cx, _, _) = setup();
    let board = store_with_history(
        Board {
            tasks: (1..=3).map(task).collect(),
        },
        8,
    );
    let tasks = board.tasks().keyed(|task| task.id);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
    let shown = seen.clone();
    let _watch = watch_effect(move || {
        *shown.borrow_mut() = tasks.at(&2).title().try_with(Clone::clone);
    });
    assert_eq!(seen.borrow().as_deref(), Some("任务 2"));
    board.tasks().retain(|task| task.id != 2);
    cx.flush_reactive().unwrap();
    assert_eq!(*seen.borrow(), None, "the reader saw the row go");
    reactive::advance_epoch();
    assert!(board.undo());
    cx.flush_reactive().unwrap();
    assert_eq!(seen.borrow().as_deref(), Some("任务 2"), "and come back");
}

/// Removing keyed rows that were read one by one releases their triggers
/// with the removal, not on some later keyed read.
#[test]
fn removing_read_rows_releases_their_triggers_with_the_removal() {
    let board = store(Board {
        tasks: (1..=5_000).map(task).collect(),
    });
    let tasks = board.tasks().keyed(|task| task.id);
    let scope = reactive::create_scope(None);
    reactive::with_scope(scope, || {
        for id in 1..=5_000u64 {
            let _watch = watch_effect(move || {
                tasks.at(&id).done().get();
            });
        }
    });
    let before = reactive_stats();
    board.tasks().retain(|_| false);
    assert_eq!(
        before.signals - reactive_stats().signals,
        5_000,
        "each removed row's trigger is released with the removal"
    );
    reactive::dispose_scope(scope);
}

/// The target going away first does not take the content with it: the
/// content goes back to where it was declared, and to the target again when
/// one comes back.
#[test]
fn teleported_content_outlives_its_target() {
    let (mut cx, _, parent) = setup();
    let handles = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let layer = node_ref();
            let open = signal(true);
            handles.set(Some((layer, open)));
            column().children((
                when(open, move || {
                    widget(Stack::column(0.0)).node_ref(layer).key("layer")
                }),
                teleport(move || layer.get(), text("浮层")),
            ))
        })
        .unwrap();
    let (layer, open) = handles.get().unwrap();
    let first = layer.get_untracked().unwrap();
    let content = children(&cx, first);
    assert_eq!(content.len(), 1, "placed under the layer");

    open.set(false);
    cx.flush_reactive().unwrap();
    assert!(!cx.world().contains(first));
    assert!(cx.world().contains(content[0]), "the content lives on");
    let root = view.roots()[0];
    assert_eq!(children(&cx, root), content, "back where it was declared");

    open.set(true);
    cx.flush_reactive().unwrap();
    let second = layer.get_untracked().unwrap();
    assert_eq!(children(&cx, second), content, "and under the new layer");
}

/// The messages the localized tests say, in English, Chinese and Arabic.
fn catalog() -> std::sync::Arc<crate::MessageTable> {
    std::sync::Arc::new(
        crate::MessageTable::new()
            .with("en", "title", "Files")
            .with(
                "en",
                "files",
                "{count, plural, one {# file} other {# files}}",
            )
            .with("zh-cn", "title", "文件")
            .with("zh-cn", "files", "{count} 个文件")
            .with("ar", "title", "الملفات")
            .with("ar", "files", "{count} ملفات"),
    )
}

/// [`setup`] with [`catalog`] installed and the application in English.
fn localized_setup() -> (AppContext, DocumentId, StableNodeId) {
    let (mut cx, document, parent) = setup();
    cx.set_message_catalog(Some(catalog()));
    cx.set_default_locale(crate::Locale::parse("en"));
    (cx, document, parent)
}

/// What node `id` shows.
fn shown(cx: &AppContext, id: StableNodeId) -> String {
    cx.world().text(id).unwrap_or_default().to_owned()
}

/// `t` takes a constant, a signal or a closure. A binding that gives the
/// message shown again sends nothing; a locale switch resolves every
/// message in the world and runs no binding.
#[test]
fn t_follows_its_message_and_sends_it_only_when_it_changes() {
    let (mut cx, _, parent) = localized_setup();
    let handles = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let count = signal(1u64);
            let title = signal(crate::LocalizedText::new("title"));
            handles.set(Some((count, title)));
            column().children((
                t(crate::LocalizedText::new("title")).key("constant"),
                t(title).key("signal"),
                t(move || crate::LocalizedText::new("files").arg("count", count.get()))
                    .key("closure"),
            ))
        })
        .unwrap();
    let (count, title) = handles.get().unwrap();
    let root = view.roots()[0];
    let at = |path: &str| cx.resolve_assembly_path(root, path).unwrap();
    let (constant, bound, counted) = (at("constant"), at("signal"), at("closure"));
    assert_eq!(shown(&cx, constant), "Files");
    assert_eq!(shown(&cx, bound), "Files");
    assert_eq!(shown(&cx, counted), "1 file");
    assert!(
        cx.view_bindings(constant).is_none(),
        "a constant message binds nothing"
    );

    let before = reactive_stats();
    count.set(1);
    title.set(crate::LocalizedText::new("title"));
    cx.flush_reactive().unwrap();
    let same = delta(before);
    assert_eq!(same.effects_run, 2, "both bindings ran");
    assert_eq!(
        (same.nodes_patched, same.commits),
        (0, 0),
        "an equal message is not sent again"
    );

    let before = reactive_stats();
    count.set(3);
    cx.flush_reactive().unwrap();
    assert_eq!(shown(&cx, counted), "3 files");
    assert_eq!(delta(before).nodes_patched, 1);

    let before = reactive_stats();
    cx.set_default_locale(crate::Locale::parse("zh-cn"));
    cx.flush_reactive().unwrap();
    assert_eq!(shown(&cx, constant), "文件");
    assert_eq!(shown(&cx, bound), "文件");
    assert_eq!(shown(&cx, counted), "3 个文件");
    let switched = delta(before);
    assert_eq!((switched.effects_run, switched.nodes_patched), (0, 0));
}

/// `.locale(..)` makes the element a locale scope: a constant from the
/// commit that creates it, with no effect; a signal moves the scope, and its
/// text resolves again in the world without a binding of it running.
#[test]
fn an_element_with_a_locale_scopes_its_subtree() {
    use crate::{Locale, LocaleScope, LocalizedText};
    let (mut cx, _, parent) = localized_setup();
    let before = reactive_stats();
    let arabic = cx
        .mount_view(parent, || {
            column()
                .locale("ar")
                .children(t(LocalizedText::new("title")).key("text"))
        })
        .unwrap()
        .roots()[0];
    assert_eq!(delta(before).effects, 0, "a constant scope follows nothing");
    let in_arabic = cx.resolve_assembly_path(arabic, "text").unwrap();
    assert_eq!(shown(&cx, in_arabic), "الملفات");
    assert_eq!(
        cx.world().scope_locale(LocaleScope::Node(arabic)),
        Locale::parse("ar").as_ref()
    );
    assert_eq!(
        cx.world().locale_scope(in_arabic),
        Some(LocaleScope::Node(arabic))
    );

    let chosen = std::cell::Cell::new(None);
    let view = cx
        .mount_view(parent, || {
            let locale = signal(None::<Locale>);
            chosen.set(Some(locale));
            column().children((
                column()
                    .key("scope")
                    .locale(locale)
                    .children(t(LocalizedText::new("title")).key("text")),
                t(LocalizedText::new("title")).key("outside"),
            ))
        })
        .unwrap();
    let locale = chosen.get().unwrap();
    let root = view.roots()[0];
    let at = |path: &str| cx.resolve_assembly_path(root, path).unwrap();
    let (scope, inside, outside) = (at("scope"), at("scope/text"), at("outside"));
    assert_eq!(cx.world().scope_locale(LocaleScope::Node(scope)), None);
    assert_eq!(shown(&cx, inside), "Files", "no locale: the scope above");

    let before = reactive_stats();
    locale.set(Locale::parse("zh-cn"));
    cx.flush_reactive().unwrap();
    assert_eq!(shown(&cx, inside), "文件");
    assert_eq!(shown(&cx, outside), "Files");
    assert_eq!(
        delta(before).nodes_patched,
        0,
        "the text resolves in the world: no binding of it runs"
    );

    locale.set(None);
    cx.flush_reactive().unwrap();
    assert_eq!(cx.world().scope_locale(LocaleScope::Node(scope)), None);
    assert_eq!(shown(&cx, inside), "Files");
}

/// The context keeps one structural binding per node: a reactive locale and
/// a reactive caption on one element share it, and each follows its own
/// signal without undoing the other.
#[test]
fn a_reactive_locale_and_caption_on_one_node_both_follow() {
    use crate::{Locale, LocaleScope};
    let (mut cx, _, parent) = localized_setup();
    let handles = std::cell::Cell::new(None);
    cx.mount_view(parent, || {
        let (first, second, field) = (node_ref(), node_ref(), node_ref());
        let later = signal(false);
        let locale = signal(None::<Locale>);
        handles.set(Some((first, second, field, later, locale)));
        column().children((
            text("音量").node_ref(first),
            text("静音").node_ref(second),
            switch("")
                .labelled_by(move || {
                    if later.get() {
                        second.get()
                    } else {
                        first.get()
                    }
                })
                .locale(locale)
                .node_ref(field),
        ))
    })
    .unwrap();
    let (first, second, field, later, locale) = handles.get().unwrap();
    let id = |node: NodeRef| node.get_untracked().unwrap();
    let field = id(field);
    assert_eq!(cx.world().labelled_by(field), Some(id(first)));

    locale.set(Locale::parse("ar"));
    cx.flush_reactive().unwrap();
    assert_eq!(
        cx.world().scope_locale(LocaleScope::Node(field)),
        Locale::parse("ar").as_ref()
    );
    assert_eq!(cx.world().labelled_by(field), Some(id(first)));

    later.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(cx.world().labelled_by(field), Some(id(second)));
    assert_eq!(
        cx.world().scope_locale(LocaleScope::Node(field)),
        Locale::parse("ar").as_ref()
    );
}

#[test]
fn composer_action_slot_keeps_identity_and_occupies_only_reserved_trailing_space() {
    let (mut cx, document, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            widget(
                crate::TextArea::new("hello")
                    .auto_grow(1, 6)
                    .character_counter(40)
                    .submit_on_enter(true),
            )
            .key("input")
            .trailing_action(icon_button(crate::Icons::Close, "Send").key("send"))
        })
        .unwrap();
    let field = view.roots()[0];
    let settle_composer = |cx: &mut AppContext| {
        for _ in 0..4 {
            cx.layout_document(document, LayoutViewport::new(260.0, 400.0))
                .unwrap();
            cx.shape_text(&[field], &mut crate::MeasureTextShaper)
                .unwrap();
        }
    };
    let action = cx.resolve_assembly_path(field, "send").unwrap();
    settle_composer(&mut cx);
    let frame = cx.world().component_layout_box(field).unwrap();
    let action_frame = cx.world().component_layout_box(action).unwrap();
    let counter = cx.world().text_input_character_counter(field).unwrap();
    assert!(
        frame.height == 32.0,
        "short drafts keep the compact single row: {frame:?}"
    );
    assert!(
        action_frame.x >= counter.text.bounds.x + counter.text.bounds.width,
        "frame={frame:?} action={action_frame:?} counter={counter:?}"
    );
    assert!(action_frame.x + action_frame.width <= frame.x + frame.width);
    assert!(counter.editor_bounds.x + counter.editor_bounds.width < counter.text.bounds.x);
    assert!(counter.text.bounds.x + counter.text.bounds.width <= action_frame.x);
    cx.update_component(
        Entity::<crate::TextArea>::from_stable_id(field),
        |area, _| {
            area.state.replace_value("a\nb\nc");
        },
    )
    .unwrap();
    settle_composer(&mut cx);
    let grown = cx.world().component_layout_box(field).unwrap();
    assert!(grown.height > frame.height);
    let counter = cx.world().text_input_character_counter(field).unwrap();
    assert_eq!(counter.text.content.as_ref(), "5/40");
    assert!(counter.text.bounds.y > frame.y + frame.height);
    assert_eq!(cx.resolve_assembly_path(field, "send"), Some(action));
    cx.update_component(
        Entity::<crate::TextArea>::from_stable_id(field),
        |area, _| {
            area.state.replace_value("line\n".repeat(20));
        },
    )
    .unwrap();
    settle_composer(&mut cx);
    let max_height = cx.world().component_layout_box(field).unwrap().height;
    assert_eq!(
        max_height,
        frame.height + 32.0 + 5.0 * nana_ui_core::ControlSize::Medium.line_height()
    );
    cx.update_component(
        Entity::<crate::TextArea>::from_stable_id(field),
        |area, _| {
            area.state.replace_value("");
        },
    )
    .unwrap();
    settle_composer(&mut cx);
    assert_eq!(
        cx.world().component_layout_box(field).unwrap().height,
        frame.height
    );
    assert_eq!(
        cx.world()
            .text_input_character_counter(field)
            .unwrap()
            .text
            .content
            .as_ref(),
        "0/40"
    );
}

#[test]
fn composer_action_slot_is_retained_replaces_content_and_stays_hidden_after_removal() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let action = cx
        .create_detached_component(
            document,
            crate::IconButton::new(crate::Icons::Close, "Send"),
        )
        .unwrap();
    let area = cx
        .create_component(
            document,
            crate::TextArea::new("")
                .auto_grow(1, 6)
                .trailing_action(action.stable_id()),
        )
        .unwrap();
    assert!(cx.assemble_text_area(area).unwrap());
    let slot = cx
        .assembled_slot::<crate::view_components::TextAreaActionSlot>(area.stable_id())
        .unwrap()
        .0;
    let count = cx.world().len();
    assert!(!cx.assemble_text_area(area).unwrap());
    assert_eq!(cx.world().len(), count);
    assert_eq!(cx.world().parent_id(action.stable_id()), Some(slot));
    let replacement = cx
        .create_detached_component(
            document,
            crate::IconButton::new(crate::Icons::Close, "Other"),
        )
        .unwrap();
    cx.update_component(area, |area, _| {
        area.trailing_action = Some(replacement.stable_id())
    })
    .unwrap();
    cx.assemble_text_area(area).unwrap();
    assert_eq!(cx.world().parent_id(action.stable_id()), None);
    assert_eq!(cx.world().parent_id(replacement.stable_id()), Some(slot));
    let mut metrics = nana_ui_core::UI_METRICS;
    metrics.compact_control_height += 4.0;
    metrics.control_height += 8.0;
    cx.set_style_tokens(
        nana_ui_core::ThemeAppearance::Dark,
        metrics,
        nana_ui_core::SemanticPalette::dark(),
        nana_ui_core::SemanticPalette::dark().surface,
    )
    .unwrap();
    assert_eq!(
        cx.world().node_style(slot).unwrap().layout.width,
        Some(LengthSpec::Px(metrics.compact_control_height))
    );
    cx.update_component(area, |area, _| area.trailing_action = None)
        .unwrap();
    cx.assemble_text_area(area).unwrap();
    cx.reproject_component(area).unwrap();
    cx.set_style_tokens(
        nana_ui_core::ThemeAppearance::Light,
        nana_ui_core::UI_METRICS,
        nana_ui_core::SemanticPalette::light(),
        nana_ui_core::SemanticPalette::light().surface,
    )
    .unwrap();
    cx.layout_document(document, LayoutViewport::new(260.0, 400.0))
        .unwrap();
    assert!(cx.world().node_style(slot).unwrap().layout.hidden);
    assert!(!cx.world().is_mounted(action.stable_id()));
    assert!(
        !cx.world()
            .project_accessibility(document)
            .iter()
            .any(|node| node.id == replacement.stable_id())
    );
}

fn fixed(width: Option<f32>, height: f32) -> Stack {
    Stack::column(0.0).with_layout(|l| {
        l.width = Some(width.map_or(LengthSpec::Fill, LengthSpec::Px));
        l.height = Some(LengthSpec::Px(height));
        l.flex_shrink = Some(0.0);
    })
}

/// A row with a description under its name puts its trailing control on the
/// name's line, where a one-line row puts it; a one-line row still centres.
#[test]
fn a_first_line_row_centres_its_trailing_slot_on_its_first_line() {
    let (mut cx, document, parent) = setup();
    let line = cx
        .world()
        .theme()
        .typography()
        .line_height(nana_ui_core::LineRole::Line);
    let view = cx
        .mount_view(parent, || {
            column().children((
                widget(crate::ListItem::new("").auto_height(true))
                    .content(column().children((
                        widget(fixed(None, line)),
                        widget(fixed(None, line)),
                        widget(fixed(None, line)),
                    )))
                    .trailing(widget(fixed(Some(28.0), 28.0)))
                    .key("multi-row"),
                widget(crate::ListItem::new(""))
                    .content(widget(fixed(None, line)))
                    .trailing(widget(fixed(Some(28.0), 28.0)))
                    .key("single-row"),
            ))
        })
        .unwrap();
    let root = view.roots()[0];
    cx.layout_document(document, LayoutViewport::new(320.0, 480.0))
        .unwrap();
    let row = |path: &str| cx.resolve_assembly_path(root, path).unwrap();
    let rect = |id| cx.world().layout_box(id).unwrap();
    let middle = |r: crate::LayoutBox| r.y + r.height / 2.0;
    // Slots in order: content, trailing (in its first-line band).
    let [content, band] = children(&cx, row("multi-row"))[..] else {
        panic!("content and trailing");
    };
    let (name, multi, multi_row) = (
        rect(children(&cx, content)[0]),
        rect(children(&cx, band)[0]),
        rect(row("multi-row")),
    );
    assert!(
        multi_row.height > 3.0 * line,
        "the row grows with its lines"
    );
    assert!(
        (middle(multi) - middle(name)).abs() < 0.5,
        "trailing {multi:?} on the first line {name:?}"
    );
    // The first line sits where a one-line row's line does.
    let single = children(&cx, row("single-row"))[1];
    let (single, single_row) = (rect(single), rect(row("single-row")));
    assert!((middle(single) - middle(single_row)).abs() < 0.5);
    assert!(
        ((name.y - multi_row.y) - (single.y - single_row.y + (28.0 - line) / 2.0)).abs() < 0.5,
        "{name:?} {multi_row:?} {single:?} {single_row:?} {line}"
    );
}

/// Heading tools hang out of their line instead of raising it, unless they
/// are asked to stay inline.
#[test]
fn heading_tools_hang_out_of_the_heading_line() {
    let (mut cx, document, parent) = setup();
    let line = cx
        .world()
        .theme()
        .typography()
        .line_height(nana_ui_core::LineRole::Line);
    let view = cx
        .mount_view(parent, || {
            column().children((
                heading_row(
                    widget(fixed(None, line)),
                    heading_tools(widget(fixed(Some(24.0), 24.0))),
                ),
                heading_row(
                    widget(fixed(None, line)),
                    heading_tools(widget(fixed(Some(24.0), 24.0))).inline(),
                ),
                heading_row(
                    widget(fixed(None, line)),
                    heading_hang(widget(fixed(Some(40.0), 24.0))),
                ),
            ))
        })
        .unwrap();
    let root = view.roots()[0];
    cx.layout_document(document, LayoutViewport::new(320.0, 240.0))
        .unwrap();
    let rect = |id| cx.world().layout_box(id).unwrap();
    let [hung, inline, badge] = children(&cx, root)[..] else {
        panic!("three headings");
    };
    assert_eq!(rect(badge).height, line, "other content hangs the same way");
    let tools = children(&cx, hung)[1];
    let tool = children(&cx, tools)[0];
    let (hung, tool, inline) = (rect(hung), rect(tool), rect(inline));
    assert_eq!(hung.height, line, "the line keeps its height");
    assert_eq!(tool.height, 24.0);
    assert!(
        (tool.y - (hung.y - (24.0 - line) / 2.0)).abs() < 0.5,
        "{tool:?} in {hung:?}"
    );
    assert_eq!(inline.height, 24.0);
}

/// A line hang takes none of the line's height on a line shorter than a
/// heading's line box, where a heading hang would raise it.
#[test]
fn a_line_hang_keeps_a_short_line_short() {
    let (mut cx, document, parent) = setup();
    let short = 13.0;
    let line = |hang: AnyView| {
        widget(Stack::row(0.0).align(crate::AlignSpec::Center))
            .children((widget(fixed(Some(60.0), short)), hang))
    };
    let view = cx
        .mount_view(parent, move || {
            column().children((
                line(line_hang(widget(fixed(Some(24.0), 24.0)))),
                line(heading_hang(widget(fixed(Some(24.0), 24.0)))),
            ))
        })
        .unwrap();
    let root = view.roots()[0];
    cx.layout_document(document, LayoutViewport::new(320.0, 240.0))
        .unwrap();
    let rect = |id| cx.world().layout_box(id).unwrap();
    let [hung, raised] = children(&cx, root)[..] else {
        panic!("two lines");
    };
    let tool = children(&cx, children(&cx, hung)[1])[0];
    let (hung, tool) = (rect(hung), rect(tool));
    assert_eq!(hung.height, short, "the line keeps its height");
    assert_eq!(tool.height, 24.0);
    assert!(
        ((tool.y + 12.0) - (hung.y + short / 2.0)).abs() < 0.5,
        "{tool:?} centred on {hung:?}"
    );
    assert!(rect(raised).height > short, "a heading hang raises it");
}

/// A gutter runs the scrollport and its bar out into the container's margin
/// while the content stays on the content line; heading room reaches up as
/// far as heading tools hang; a content line insets across only.
#[test]
fn a_scroll_gutter_and_a_content_line_keep_content_on_the_line() {
    let (mut cx, document, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            column().children((
                widget(Stack::column(0.0).padding_xy(12.0, 12.0))
                    .children(
                        widget(
                            crate::ScrollView::new(crate::ScrollAxes::Vertical)
                                .gutter(12.0)
                                .heading_room(),
                        )
                        .children(widget(fixed(None, 40.0)).key("content"))
                        .key("scroll"),
                    )
                    .key("card"),
                content_line(widget(fixed(None, 20.0))),
            ))
        })
        .unwrap();
    let root = view.roots()[0];
    cx.layout_document(document, LayoutViewport::new(320.0, 240.0))
        .unwrap();
    let rect = |path: &str| {
        cx.world()
            .layout_box(cx.resolve_assembly_path(root, path).unwrap())
            .unwrap()
    };
    let hang = (24.0
        - cx.world()
            .theme()
            .typography()
            .line_height(nana_ui_core::LineRole::Line))
        / 2.0;
    let (card, scroll, content) = (
        rect("card"),
        rect("card/scroll"),
        rect("card/scroll/content"),
    );
    assert_eq!(scroll.x, card.x, "the scrollport reaches the card's edge");
    assert_eq!(scroll.width, card.width);
    assert_eq!(content.x, card.x + 12.0, "the content stays on the line");
    assert_eq!(content.width, card.width - 24.0);
    assert!((scroll.y - (card.y + 12.0 - hang)).abs() < 0.5);
    assert!((content.y - (card.y + 12.0)).abs() < 0.5);
    let skin = cx
        .world()
        .node_style(cx.resolve_assembly_path(root, "card/scroll").unwrap())
        .unwrap()
        .layout
        .paint
        .scrollbar
        .unwrap();
    assert_eq!(skin.room, Some(12.0));
    let line = children(&cx, root)[1];
    let row = children(&cx, line)[0];
    let (line, row) = (
        cx.world().layout_box(line).unwrap(),
        cx.world().layout_box(row).unwrap(),
    );
    assert_eq!(row.x, line.x + nana_ui_core::space::XXXL);
    assert_eq!(row.y, line.y);
    assert_eq!(line.height, 20.0);
}

/// A divider's step inset rides the theme along its own direction, and a
/// later pixel inset replaces it.
#[test]
fn a_dividers_step_inset_follows_its_direction_and_a_pixel_inset_replaces_it() {
    use nana_ui_core::SpacingStep;
    let stepped = crate::Divider::horizontal().inset_step(SpacingStep::Xl);
    let layout = &stepped.style.layout;
    assert_eq!(
        layout.margin_left,
        Some(LengthSpec::Px(nana_ui_core::space::XL))
    );
    assert!(layout.theme.margin_left.is_some() && layout.theme.margin_right.is_some());
    assert!(layout.theme.margin_top.is_none());
    let replaced = stepped.inset(4.0);
    let layout = &replaced.style.layout;
    assert_eq!(layout.margin_right, Some(LengthSpec::Px(4.0)));
    assert!(layout.theme.margin_left.is_none() && layout.theme.margin_right.is_none());
    let vertical = crate::Divider::vertical().inset_step(SpacingStep::Xl);
    let layout = &vertical.style.layout;
    assert!(layout.theme.margin_top.is_some() && layout.theme.margin_bottom.is_some());
    assert!(layout.theme.margin_left.is_none());
}

/// A first-line row keeps the vertical padding its author gave it, in pixels
/// or as a theme step, and still centres its trailing slot on its first line.
#[test]
fn a_first_line_row_keeps_its_authored_vertical_padding() {
    let (mut cx, document, parent) = setup();
    let line = cx
        .world()
        .theme()
        .typography()
        .line_height(nana_ui_core::LineRole::Line);
    let row = move |theme: bool| {
        let mut item = crate::ListItem::new("").auto_height(true);
        let layout = std::sync::Arc::make_mut(&mut item.style.layout);
        if theme {
            let step = crate::theme_intent::space(nana_ui_core::SpacingStep::PageTight);
            layout.theme.padding_top = Some(step.clone());
            layout.theme.padding_bottom = Some(step);
        } else {
            layout.padding_top = Some(LengthSpec::Px(20.0));
            layout.padding_bottom = Some(LengthSpec::Px(20.0));
        }
        widget(item)
            .content(column().children((widget(fixed(None, line)), widget(fixed(None, line)))))
            .trailing(widget(fixed(Some(28.0), 28.0)))
    };
    let view = cx
        .mount_view(parent, move || {
            column().children((row(false).key("px"), row(true).key("theme")))
        })
        .unwrap();
    let root = view.roots()[0];
    cx.layout_document(document, LayoutViewport::new(320.0, 480.0))
        .unwrap();
    let rect = |id| cx.world().layout_box(id).unwrap();
    let middle = |r: crate::LayoutBox| r.y + r.height / 2.0;
    for path in ["px", "theme"] {
        let id = cx.resolve_assembly_path(root, path).unwrap();
        let [content, band] = children(&cx, id)[..] else {
            panic!("content and trailing");
        };
        let (row, name, trailing) = (
            rect(id),
            rect(children(&cx, content)[0]),
            rect(children(&cx, band)[0]),
        );
        assert_eq!(
            name.y - row.y,
            20.0 + nana_ui_core::HAIRLINE,
            "{path}: the authored padding stays"
        );
        assert_eq!(row.height, 40.0 + 2.0 * line + 2.0 * nana_ui_core::HAIRLINE);
        assert!(
            (middle(trailing) - middle(name)).abs() < 0.5,
            "{path}: trailing {trailing:?} on the first line {name:?}"
        );
    }
}

/// A foot fade beside a guttered scroll area, in the positioned box that
/// holds the area, covers the area's content line and the margin it reaches
/// into, and stops where the scrollbar's lane begins.
#[test]
fn a_foot_fade_clear_of_a_gutter_covers_the_content_line_up_to_the_bar_lane() {
    let (mut cx, document, parent) = setup();
    let gutter = 12.0;
    let view = cx
        .mount_view(parent, move || {
            widget(Stack::column(0.0).padding_xy(gutter, gutter))
                .children(
                    widget(Stack::column(0.0).with_layout(|l| {
                        l.position = nana_ui_core::PositionSpec::Relative;
                        l.height = Some(LengthSpec::Px(200.0));
                    }))
                    .children((
                        widget(
                            crate::ScrollView::new(crate::ScrollAxes::Vertical)
                                .gutter(gutter)
                                .with_layout(|l| l.height = Some(LengthSpec::Fill)),
                        )
                        .children(widget(fixed(None, 800.0)).key("content"))
                        .key("scroll"),
                        scroll_foot_fade(24.0, nana_ui_core::SemanticColorRole::Surface)
                            .clear_of(gutter),
                    ))
                    .key("holder"),
                )
                .key("card")
        })
        .unwrap();
    let root = view.roots()[0];
    cx.layout_document(document, LayoutViewport::new(400.0, 600.0))
        .unwrap();
    let rect = |path: &str| {
        cx.world()
            .layout_box(cx.resolve_assembly_path(root, path).unwrap())
            .unwrap()
    };
    let holder = cx.resolve_assembly_path(root, "holder").unwrap();
    let fade = cx.world().layout_box(children(&cx, holder)[1]).unwrap();
    let (card, scroll, content) = (
        rect(""),
        rect("holder/scroll"),
        rect("holder/scroll/content"),
    );
    let right = |r: crate::LayoutBox| r.x + r.width;
    // The content line, and the bar lane in the card's right margin.
    assert_eq!(
        (content.x, right(content)),
        (card.x + gutter, right(card) - gutter)
    );
    assert_eq!(
        right(scroll) - gutter,
        right(content),
        "the lane starts past the line"
    );
    assert_eq!(
        fade.x, scroll.x,
        "the fade reaches out with the scroll area"
    );
    assert_eq!(
        right(fade),
        right(content),
        "the fade stops at the bar lane"
    );
    assert_eq!(
        fade.y + fade.height,
        scroll.y + scroll.height,
        "on the area's foot"
    );
    assert_eq!(fade.height, 24.0);
}

/// A heading's lead keeps its width, sits a small step before the title and
/// is centred on the heading line.
#[test]
fn a_heading_lead_keeps_its_width_before_the_title() {
    let (mut cx, document, parent) = setup();
    let line = cx
        .world()
        .theme()
        .typography()
        .line_height(nana_ui_core::LineRole::Line);
    let view = cx
        .mount_view(parent, move || {
            heading_row(
                widget(fixed(None, line)),
                heading_tools(widget(fixed(Some(24.0), 24.0))),
            )
            .lead(widget(fixed(Some(20.0), 20.0)))
        })
        .unwrap();
    let root = view.roots()[0];
    cx.layout_document(document, LayoutViewport::new(120.0, 240.0))
        .unwrap();
    let rect = |id| cx.world().layout_box(id).unwrap();
    // The heading holds [lead and title, tools]; the lead sits in its holder.
    let [lead, title] = children(&cx, children(&cx, root)[0])[..] else {
        panic!("lead and title");
    };
    let heading = rect(root);
    let middle = |r: crate::LayoutBox| r.y + r.height / 2.0;
    let (lead, title) = (rect(children(&cx, lead)[0]), rect(title));
    assert_eq!(lead.width, 20.0, "the lead keeps its width");
    assert_eq!(lead.x, heading.x);
    assert_eq!(title.x, lead.x + lead.width + nana_ui_core::space::SM);
    assert!((middle(lead) - middle(title)).abs() < 0.5);
}

/// A row's fixed height holds below the theme's control height and with
/// content taller than itself, and its inset replaces the theme's.
#[test]
fn a_rows_fixed_height_and_inset_replace_the_themes() {
    let (mut cx, document, parent) = setup();
    let view = cx
        .mount_view(parent, || {
            column().children(
                [(20.0, 10.0), (52.0, 80.0)]
                    .map(|(height, content)| {
                        widget(crate::ListItem::new("").fixed_height(height).inset(14.0))
                            .content(widget(fixed(None, content)))
                            .into_any()
                    })
                    .into_iter()
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap();
    cx.layout_document(document, LayoutViewport::new(320.0, 480.0))
        .unwrap();
    let rect = |id| cx.world().layout_box(id).unwrap();
    let rows = children(&cx, view.roots()[0]);
    for (row, height) in rows.into_iter().zip([20.0, 52.0]) {
        let content = rect(children(&cx, row)[0]);
        let row = rect(row);
        assert_eq!(row.height, height);
        assert_eq!(content.x - row.x, 14.0 + nana_ui_core::HAIRLINE);
    }
}

/// The alignment a row is given wins over the one `auto_height` implies: a
/// fixed-height row put on its first line is as tall as a centred one and
/// keeps its slot where the centred one does (so does a one-line
/// auto-height row), and a multi-line row asked to centre centres on the
/// whole row.
#[test]
fn an_explicit_trailing_align_wins_over_auto_height() {
    let (mut cx, document, parent) = setup();
    let line = cx
        .world()
        .theme()
        .typography()
        .line_height(nana_ui_core::LineRole::Line);
    let view = cx
        .mount_view(parent, move || {
            column().children((
                widget(crate::ListItem::new("").trailing_align(crate::TrailingAlign::FirstLine))
                    .content(widget(fixed(None, line)))
                    .trailing(widget(fixed(Some(28.0), 28.0)))
                    .key("first-line"),
                widget(crate::ListItem::new(""))
                    .content(widget(fixed(None, line)))
                    .trailing(widget(fixed(Some(28.0), 28.0)))
                    .key("centre"),
                widget(crate::ListItem::new("").auto_height(true))
                    .content(widget(fixed(None, line)))
                    .trailing(widget(fixed(Some(28.0), 28.0)))
                    .key("auto-one-line"),
                widget(
                    crate::ListItem::new("")
                        .auto_height(true)
                        .trailing_align(crate::TrailingAlign::Center),
                )
                .content(column().children((
                    widget(fixed(None, line)),
                    widget(fixed(None, line)),
                    widget(fixed(None, line)),
                )))
                .trailing(widget(fixed(Some(28.0), 28.0)).key("slot"))
                .key("tall-centre"),
            ))
        })
        .unwrap();
    let root = view.roots()[0];
    cx.layout_document(document, LayoutViewport::new(320.0, 480.0))
        .unwrap();
    let id = |path: &str| cx.resolve_assembly_path(root, path).unwrap();
    let rect = |id| cx.world().layout_box(id).unwrap();
    let middle = |r: crate::LayoutBox| r.y + r.height / 2.0;
    // In its band, the first-line row's slot lands where the centred one does.
    let band = children(&cx, id("first-line"))[1];
    let (first, first_row) = (rect(children(&cx, band)[0]), rect(id("first-line")));
    let (centre, centre_row) = (rect(children(&cx, id("centre"))[1]), rect(id("centre")));
    assert_eq!(
        first_row.height, centre_row.height,
        "the band adds no height"
    );
    assert!(((first.y - first_row.y) - (centre.y - centre_row.y)).abs() < 0.5);
    // So is an auto-height row of one line.
    assert_eq!(rect(id("auto-one-line")).height, centre_row.height);
    // The tall centred row has no band: its slot is centred on the row.
    let tall = id("tall-centre");
    assert_eq!(children(&cx, tall)[1], id("tall-centre/slot"));
    let (slot, row) = (rect(id("tall-centre/slot")), rect(tall));
    assert!(row.height > 3.0 * line);
    assert!((middle(slot) - middle(row)).abs() < 0.5, "{slot:?} {row:?}");
}

/// `depth` columns inside one another around a text, mounted as a document
/// root and laid out; returns how many levels the mounted tree has.
fn mount_nested(depth: usize) -> usize {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let view = cx
        .mount_view_root(document, move || {
            let mut view = text("deepest").into_any();
            for _ in 0..depth {
                view = widget(Stack::column(0.0)).children((view,)).into_any();
            }
            view
        })
        .unwrap();
    cx.layout_document(document, LayoutViewport::new(800.0, 600.0))
        .unwrap();
    let mut levels = 0;
    let mut node = view.roots()[0];
    while let Some(&child) = children(&cx, node).first() {
        node = child;
        levels += 1;
    }
    // Tear the tree down here: dropping it is as deep as building it.
    drop(cx);
    levels
}

#[test]
fn a_view_deeper_than_the_stack_still_mounts() {
    // Unguarded, 400 levels of views need several MiB of stack in a debug
    // build; this thread has the 1 MiB of a Windows main thread.
    let levels = std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(|| mount_nested(400))
        .unwrap()
        .join()
        .expect("mounting the view ran out of stack");
    assert_eq!(levels, 400);
}

#[test]
fn list_item_after_label_places_a_mark_between_name_and_detail_and_updates_copy() {
    use crate::{ListItem, TrailingAlign};
    let (mut cx, document, _) = setup();
    let label = signal("双机直播".to_owned());
    let detail = signal("未开启".to_owned());
    let (view, (mark, tail)) = cx
        .mount_view_root(document, {
            let (label, detail) = (label, detail);
            move || {
                let mark = entity_ref::<Text>();
                let tail = entity_ref::<Text>();
                let view = widget(ListItem::new("").trailing_align(TrailingAlign::FirstLine))
                    .label(move || label.get())
                    .note("LAN")
                    .detail(move || detail.get())
                    .after_label(text("DLC").entity_ref(mark))
                    .trailing(text("开").entity_ref(tail));
                with_refs(view, (mark, tail))
            }
        })
        .unwrap();
    cx.layout_document(document, LayoutViewport::new(320.0, 80.0))
        .unwrap();
    let item = view.roots()[0];
    let (mark, tail) = (mark.stable_id(), tail.stable_id());
    assert_eq!(
        texts_under(&cx, item),
        ["双机直播", "DLC", "LAN", "未开启", "开"]
    );
    assert_eq!(
        cx.world()
            .accessibility(item)
            .and_then(|state| state.label.clone())
            .as_deref(),
        Some("双机直播 LAN  未开启")
    );
    let mark_box = cx.world().layout_box(mark).unwrap();
    let tail_box = cx.world().layout_box(tail).unwrap();
    assert!(
        mark_box.x < 140.0 && tail_box.x > 260.0,
        "mark stays after the name ({mark_box:?}) while trailing stays at the row end ({tail_box:?})"
    );

    label.set("双机接收".to_owned());
    detail.set("已连接".to_owned());
    cx.flush_reactive().unwrap();
    cx.layout_document(document, LayoutViewport::new(320.0, 80.0))
        .unwrap();
    assert_eq!(
        texts_under(&cx, item),
        ["双机接收", "DLC", "LAN", "已连接", "开"]
    );
    assert_eq!(
        cx.world()
            .accessibility(item)
            .and_then(|state| state.label.clone())
            .as_deref(),
        Some("双机接收 LAN  已连接")
    );

    // Long secondary detail shrinks and ellipsizes before the primary label +
    // `after_label` mark, keeping the exact intrinsic width of `label` (no
    // sub-pixel shrink that would trip `text-overflow: ellipsis`).
    label.set("纹理剔除".to_owned());
    detail.set("隐藏用不到的部件，跳过它们的纹理".to_owned());
    cx.flush_reactive().unwrap();
    let work = cx.take_system_work();
    let mut shaper = crate::MeasureTextShaper;
    cx.resolve_styles(&work.style).unwrap();
    cx.shape_text(&work.text, &mut shaper).unwrap();
    cx.layout_document(document, LayoutViewport::new(240.0, 80.0))
        .unwrap();
    let assembled = cx
        .assembled_slot::<crate::view_components::ListItemAssembled>(item)
        .unwrap();
    let label_node = assembled.label_slot.unwrap();
    let detail_node = assembled.detail_slot.unwrap();
    let label_box = cx.world().layout_box(label_node).unwrap();
    let detail_box = cx.world().layout_box(detail_node).unwrap();
    assert!(
        label_box.width >= 48.0 && detail_box.width > 40.0 && detail_box.width < 160.0,
        "primary label keeps its exact full width ({label_box:?}) while long detail shrinks ({detail_box:?})"
    );
}

#[test]
fn list_item_freely_composes_content_and_children_from_start_to_trailing() {
    let (mut cx, document, _) = setup();
    let view = cx
        .mount_view_root(document, || {
            column().children((
                list_item("")
                    .content(
                        widget(Stack::row(4.0).width(LengthSpec::Shrink))
                            .key("content-pair")
                            .children((text("标题"), text("徽标"))),
                    )
                    .trailing(text("右").key("content-tail")),
                list_item("")
                    .children((text("甲").key("first"), text("乙").key("second")))
                    .trailing(text("尾").key("children-tail")),
            ))
        })
        .unwrap();
    cx.layout_document(document, LayoutViewport::new(320.0, 120.0))
        .unwrap();
    let rows = children(&cx, view.roots()[0]);

    let pair = cx.resolve_assembly_path(rows[0], "content-pair").unwrap();
    let content_tail = cx.resolve_assembly_path(rows[0], "content-tail").unwrap();
    assert!(
        cx.world().layout_box(pair).unwrap().x < 24.0,
        "fit-content .content(..) starts from inline-start instead of shoving to the right"
    );
    assert!(
        cx.world().layout_box(content_tail).unwrap().x > 280.0,
        "trailing stays pinned to inline-end"
    );

    let first = cx.resolve_assembly_path(rows[1], "first").unwrap();
    let second = cx.resolve_assembly_path(rows[1], "second").unwrap();
    let children_tail = cx.resolve_assembly_path(rows[1], "children-tail").unwrap();
    let (b1, b2, bt) = (
        cx.world().layout_box(first).unwrap(),
        cx.world().layout_box(second).unwrap(),
        cx.world().layout_box(children_tail).unwrap(),
    );
    assert!(
        b1.x < 24.0 && b2.x > b1.x && b2.x < 120.0 && bt.x > 280.0,
        "arbitrary .children(..) pack in order from inline-start while trailing pins to inline-end: {b1:?}, {b2:?}, {bt:?}"
    );
}

#[test]
fn focused_list_item_moves_muted_descendants_to_focus_text_unless_plated() {
    use nana_ui_core::{ColorOverrides, SemanticColor, SemanticColorRole, SemanticPalette};
    let (mut cx, document, _) = setup();
    let plate_ink = SemanticColor::rgb8(122, 49, 133);
    let (view, (note, seal)) = cx
        .mount_view_root(document, move || {
            let note = entity_ref::<Text>();
            let seal = entity_ref::<Text>();
            let mut plate = Stack::row(0.0).node_style();
            plate.set_background(Some(SemanticColorRole::Subtle));
            let view = list_item("双机直播").children((
                widget(Text::new("说明").color(SemanticColorRole::Muted)).entity_ref(note),
                widget(Stack::row(0.0).style(plate))
                    .theme_colors(move || {
                        ColorOverrides::new()
                            .with(SemanticColorRole::Text, plate_ink)
                            .with(SemanticColorRole::Muted, plate_ink)
                    })
                    .children(
                        widget(Text::new("标").color(SemanticColorRole::Muted)).entity_ref(seal),
                    ),
            ));
            with_refs(view, (note, seal))
        })
        .unwrap();
    let resolve = |cx: &mut AppContext| {
        cx.layout_document(document, LayoutViewport::new(320.0, 80.0))
            .unwrap();
        let work = cx.world_mut().take_system_work();
        cx.world_mut().resolve_styles(&work.style).unwrap();
    };
    resolve(&mut cx);
    let item = view.roots()[0];
    let (note, seal) = (note.stable_id(), seal.stable_id());
    let palette = SemanticPalette::dark();
    let color_of =
        |cx: &AppContext, id: StableNodeId| cx.world().extract_nodes(&[id])[0].style.color;

    assert_eq!(color_of(&cx, note), Some(palette.muted.as_rgba_array()));
    assert_eq!(color_of(&cx, seal), Some(plate_ink.as_rgba_array()));

    assert!(cx.focus_node(document, item).unwrap());
    resolve(&mut cx);
    assert_eq!(
        color_of(&cx, note),
        Some(palette.focus_text.as_rgba_array()),
        "a Muted child directly on the focused row follows FOCUS_SURFACE to focus_text"
    );
    assert_eq!(
        color_of(&cx, seal),
        Some(plate_ink.as_rgba_array()),
        "a child inside its own painted plate keeps its own ink"
    );

    cx.clear_focus(document).unwrap();
    resolve(&mut cx);
    assert_eq!(color_of(&cx, note), Some(palette.muted.as_rgba_array()));
}

#[test]
fn shrinking_store_list_unmounts_rows_before_running_row_computeds_watchers_and_nested_when() {
    let (mut cx, _, parent) = setup();
    let board = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let state = store(Board {
                tasks: (1..=3).map(task).collect(),
            });
            board.set(Some(state));
            state.tasks().keyed(|task| task.id).each(|task| {
                let upper = computed(move || task.title().get().to_uppercase());
                watch_effect(move || {
                    let _ = task.done().get();
                });
                column().children((
                    text(upper).key("title"),
                    when(
                        move || task.done().get(),
                        move || text(move || task.title().get()).key("detail"),
                    ),
                ))
            })
        })
        .unwrap();
    let board = board.get().unwrap();
    let list = parent;
    let tasks = board.tasks().keyed(|task| task.id);

    tasks.at(&2).done().set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(children(&cx, list).len(), 3);

    // Dirty the removed row's computed, watcher, and nested `when` in the same
    // flush round as shrinking the list so structural unmounting must run
    // outermost-first before any removed-item reads occur.
    tasks.at(&2).title().set(String::from("updated"));
    tasks.at(&2).done().set(false);
    board.tasks().update(|list| list.retain(|t| t.id != 2));
    cx.flush_reactive().unwrap();
    assert_eq!(children(&cx, list).len(), 2);
}

#[test]
fn watch_effect_shrinking_derived_store_unmounts_rows_before_queued_node_and_nested_watchers() {
    let (mut cx, _, parent) = setup();
    let lock_cell = std::cell::Cell::new(None);
    let source_cell = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let lock = signal(true);
            let source = store((1..=2).map(task).collect::<Vec<_>>());
            let shown = store(Vec::<Task>::new());
            lock_cell.set(Some(lock));
            source_cell.set(Some(source));
            watch_effect(move || {
                let locked = lock.get();
                let mut next = source.get();
                for item in &mut next {
                    item.done = locked;
                }
                reconcile_keyed(
                    shown,
                    |t: &Task| t.id,
                    next,
                    |_, _| {},
                    |row, _, next| row.set(next),
                );
            });
            shown.keyed(|t| t.id).each(move |row| {
                watch_effect(move || {
                    let _ = lock.get();
                    let _ = row.title().get();
                });
                column().children((
                    button(row.title()).disabled(move || lock.get()),
                    text(move || {
                        let _ = lock.get();
                        row.title().with(Clone::clone)
                    }),
                ))
            })
        })
        .unwrap();
    let lock = lock_cell.get().unwrap();
    let source = source_cell.get().unwrap();
    assert_eq!(children(&cx, parent).len(), 2);

    // Changing `lock` queues the rows' `EffectTarget::Node` bindings in the
    // same round whose `watch_effect` clears `shown`; the newly queued
    // `EachBinding` must unmount the rows before those `Node` patches run.
    lock.set(false);
    source.set(Vec::new());
    cx.flush_reactive().unwrap();
    assert!(children(&cx, parent).is_empty());
}

#[test]
fn chained_watch_effects_shrinking_derived_store_unmount_before_queued_node_patches() {
    let (mut cx, _, parent) = setup();
    let lock_cell = std::cell::Cell::new(None);
    let source_cell = std::cell::Cell::new(None);
    let _view = cx
        .mount_view(parent, || {
            let lock = signal(true);
            let source = store((1..=2).map(task).collect::<Vec<_>>());
            let mid = store(Vec::<Task>::new());
            let shown = store(Vec::<Task>::new());
            lock_cell.set(Some(lock));
            source_cell.set(Some(source));
            watch_effect(move || {
                let next = source.get();
                reconcile_keyed(
                    mid,
                    |t: &Task| t.id,
                    next,
                    |_, _| {},
                    |row, _, next| row.set(next),
                );
            });
            watch_effect(move || {
                let locked = lock.get();
                let mut next = mid.get();
                for item in &mut next {
                    item.done = locked;
                }
                reconcile_keyed(
                    shown,
                    |t: &Task| t.id,
                    next,
                    |_, _| {},
                    |row, _, next| row.set(next),
                );
            });
            shown.keyed(|t| t.id).each(move |row| {
                column().children((
                    button(row.title()).disabled(move || lock.get()),
                    text(move || {
                        let _ = lock.get();
                        row.title().with(Clone::clone)
                    }),
                ))
            })
        })
        .unwrap();
    let lock = lock_cell.get().unwrap();
    let source = source_cell.get().unwrap();
    assert_eq!(children(&cx, parent).len(), 2);

    lock.set(false);
    source.set(Vec::new());
    cx.flush_reactive().unwrap();
    assert!(children(&cx, parent).is_empty());
}

#[test]
fn store_path_removed_item_panic_reports_caller_location() {
    fn assert_caller_panic(f: impl FnOnce() + std::panic::UnwindSafe) {
        let err = std::panic::catch_unwind(f).unwrap_err();
        let msg = err
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| err.downcast_ref::<&'static str>().copied())
            .unwrap_or("");
        assert!(msg.contains("tests.rs:"), "unexpected panic payload: {msg}");
        assert!(
            msg.contains("leads to a removed item"),
            "unexpected panic payload: {msg}"
        );
        assert!(
            !msg.contains("store.rs:"),
            "panic should report caller site instead of store.rs: {msg}"
        );
    }

    let board = store(Board {
        tasks: vec![task(1)],
    });
    let title = board.tasks().keyed(|t| t.id).at(&1).title();
    board.tasks().set(Vec::new());

    assert_caller_panic(|| {
        let _ = title.get();
    });
    assert_caller_panic(|| {
        let _ = title.get_untracked();
    });
}

#[cfg(test)]
mod issue420_boxless_fragments {
    use super::*;
    use nana_ui_core::{DisplaySpec, GridLine, GridPlacement, GridTrack};

    fn text_layout(tag: &'static str, f: impl FnOnce(&mut nana_ui_core::LayoutStyle)) -> El<Text> {
        let mut t = Text::new(tag);
        f(std::sync::Arc::make_mut(&mut t.style.layout));
        widget(t)
    }

    fn fixed_box(w: f32, h: f32, tag: &'static str) -> El<Text> {
        text_layout(tag, move |l| {
            l.width = Some(LengthSpec::Px(w));
            l.height = Some(LengthSpec::Px(h));
        })
    }

    fn boxes_of(cx: &AppContext, ids: &[StableNodeId]) -> Vec<(f32, f32, f32, f32)> {
        ids.iter()
            .map(|&id| {
                let b = cx.world().layout_box(id).unwrap();
                (b.x, b.y, b.width, b.height)
            })
            .collect()
    }

    #[test]
    fn ac1_empty_fragments_take_zero_gap_and_zero_space_and_toggle_cleanly() {
        let (mut cx, document, parent) = setup();
        let state = std::cell::Cell::new(None);
        let layer_ref = std::cell::Cell::new(None);
        let view = cx
            .mount_view(parent, || {
                let show = signal(false);
                let items = signal(Vec::<u32>::new());
                let dyn_key = signal(0u32);
                let teleport_on = signal(true);
                let layer = node_ref();
                state.set(Some((show, items, dyn_key, teleport_on)));
                layer_ref.set(Some(layer));
                let grid = Stack::column(0.0).with_layout(|l| {
                    l.display = Some(DisplaySpec::Grid);
                    l.gap = Some(LengthSpec::Px(12.0));
                    l.grid.columns = Some(vec![GridTrack::Px(50.0), GridTrack::Px(50.0)]);
                });
                column().children((
                    row()
                        .gap(12.0)
                        .children((
                            fixed_box(30.0, 20.0, "r0"),
                            when(show, || fixed_box(30.0, 20.0, "rw")),
                            each(
                                items,
                                |k| *k,
                                |k| fixed_box(30.0, 20.0, if k == 1 { "re1" } else { "re2" }),
                            ),
                            dynamic(dyn_key, |k| match *k {
                                0 => ().into_any(),
                                _ => fixed_box(30.0, 20.0, "rd").into_any(),
                            }),
                            teleport(
                                move || teleport_on.get().then(|| layer.get()).flatten(),
                                fixed_box(30.0, 20.0, "rt"),
                            ),
                            fixed_box(30.0, 20.0, "r1"),
                        ))
                        .key("row"),
                    column()
                        .gap(12.0)
                        .children((
                            fixed_box(30.0, 20.0, "c0"),
                            when(show, || fixed_box(30.0, 20.0, "cw")),
                            each(items, |k| *k, |_| fixed_box(30.0, 20.0, "ce")),
                            fixed_box(30.0, 20.0, "c1"),
                        ))
                        .key("col"),
                    widget(grid)
                        .children((
                            fixed_box(50.0, 20.0, "g0"),
                            when(show, || fixed_box(50.0, 20.0, "gw")),
                            each(items, |k| *k, |_| fixed_box(50.0, 20.0, "ge")),
                            fixed_box(50.0, 20.0, "g1"),
                        ))
                        .key("grid"),
                    widget(Stack::column(0.0)).node_ref(layer),
                ))
            })
            .unwrap();
        let (show, items, dyn_key, teleport_on) = state.get().unwrap();
        let root = view.roots()[0];
        let row_id = cx.resolve_assembly_path(root, "row").unwrap();
        let col_id = cx.resolve_assembly_path(root, "col").unwrap();
        let grid_id = cx.resolve_assembly_path(root, "grid").unwrap();

        let (mut ref_cx, ref_doc, ref_parent) = setup();
        let ref_view = ref_cx
            .mount_view(ref_parent, || {
                let grid = Stack::column(0.0).with_layout(|l| {
                    l.display = Some(DisplaySpec::Grid);
                    l.gap = Some(LengthSpec::Px(12.0));
                    l.grid.columns = Some(vec![GridTrack::Px(50.0), GridTrack::Px(50.0)]);
                });
                column().children((
                    row()
                        .gap(12.0)
                        .children((fixed_box(30.0, 20.0, "r0"), fixed_box(30.0, 20.0, "r1")))
                        .key("row"),
                    column()
                        .gap(12.0)
                        .children((fixed_box(30.0, 20.0, "c0"), fixed_box(30.0, 20.0, "c1")))
                        .key("col"),
                    widget(grid)
                        .children((fixed_box(50.0, 20.0, "g0"), fixed_box(50.0, 20.0, "g1")))
                        .key("grid"),
                ))
            })
            .unwrap();
        let ref_root = ref_view.roots()[0];
        let ref_row = ref_cx.resolve_assembly_path(ref_root, "row").unwrap();
        let ref_col = ref_cx.resolve_assembly_path(ref_root, "col").unwrap();
        let ref_grid = ref_cx.resolve_assembly_path(ref_root, "grid").unwrap();

        let viewport = LayoutViewport::new(400.0, 400.0);
        cx.layout_document(document, viewport).unwrap();
        ref_cx.layout_document(ref_doc, viewport).unwrap();

        assert_eq!(children(&cx, row_id).len(), 2);
        assert_eq!(children(&cx, col_id).len(), 2);
        assert_eq!(children(&cx, grid_id).len(), 2);
        assert_eq!(
            boxes_of(&cx, &children(&cx, row_id)),
            boxes_of(&ref_cx, &children(&ref_cx, ref_row))
        );
        assert_eq!(
            boxes_of(&cx, &children(&cx, col_id)),
            boxes_of(&ref_cx, &children(&ref_cx, ref_col))
        );
        assert_eq!(
            boxes_of(&cx, &children(&cx, grid_id)),
            boxes_of(&ref_cx, &children(&ref_cx, ref_grid))
        );

        // Toggle everything populated (and recall teleport home), then clear again.
        show.set(true);
        items.set(vec![1, 2]);
        dyn_key.set(1);
        teleport_on.set(false);
        cx.flush_reactive().unwrap();
        let row_texts: Vec<_> = children(&cx, row_id)
            .into_iter()
            .filter_map(|id| cx.world().text(id).map(str::to_owned))
            .collect();
        assert_eq!(row_texts, ["r0", "rw", "re1", "re2", "rd", "rt", "r1"]);

        show.set(false);
        items.set(Vec::new());
        dyn_key.set(0);
        teleport_on.set(true);
        cx.flush_reactive().unwrap();
        cx.layout_document(document, viewport).unwrap();
        assert_eq!(children(&cx, row_id).len(), 2);
        assert_eq!(
            boxes_of(&cx, &children(&cx, row_id)),
            boxes_of(&ref_cx, &children(&ref_cx, ref_row))
        );
        assert_eq!(
            boxes_of(&cx, &children(&cx, col_id)),
            boxes_of(&ref_cx, &children(&ref_cx, ref_col))
        );
        assert_eq!(
            boxes_of(&cx, &children(&cx, grid_id)),
            boxes_of(&ref_cx, &children(&ref_cx, ref_grid))
        );
    }

    #[test]
    fn ac2_children_participate_directly_in_parent_flex_and_grid_allocation() {
        let (mut cx, document, parent) = setup();
        let flex_child = |tag: &'static str| {
            text_layout(tag, |l| {
                l.height = Some(LengthSpec::Px(30.0));
                l.flex_grow = Some(1.0);
                l.flex_shrink = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
            })
        };
        let shrink_box = |tag: &'static str| {
            text_layout(tag, |l| {
                l.width = Some(LengthSpec::Px(60.0));
                l.height = Some(LengthSpec::Px(30.0));
                l.flex_shrink = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
            })
        };
        let view = cx
            .mount_view(parent, move || {
                let items = signal(vec![1u32, 2]);
                let grid = Stack::column(10.0).with_layout(|l| {
                    l.display = Some(DisplaySpec::Grid);
                    l.width = Some(LengthSpec::Px(210.0));
                    l.grid.columns = Some(vec![GridTrack::Fr(1.0), GridTrack::Fr(1.0)]);
                });
                let grow_row = Stack::row(10.0).with_layout(|l| {
                    l.width = Some(LengthSpec::Px(340.0));
                });
                let shrink_row = Stack::row(10.0).with_layout(|l| {
                    l.width = Some(LengthSpec::Px(130.0));
                });
                column().children((
                    widget(grow_row)
                        .children((
                            flex_child("a"),
                            when(constant(true), move || flex_child("b")),
                            each(items, |k| *k, move |_| flex_child("c")),
                        ))
                        .key("grow_row"),
                    widget(shrink_row)
                        .children((
                            shrink_box("s0"),
                            when(constant(true), move || shrink_box("s1")),
                            shrink_box("s2"),
                        ))
                        .key("shrink_row"),
                    widget(grid)
                        .children((
                            when(constant(true), || {
                                text_layout("span", |l| {
                                    l.height = Some(LengthSpec::Px(20.0));
                                    l.grid.placement = GridPlacement {
                                        column_start: GridLine::Span(2),
                                        ..GridPlacement::default()
                                    }
                                    .into();
                                })
                            }),
                            each(items, |k| *k, |_| fixed_box(100.0, 30.0, "cell")),
                        ))
                        .key("grid"),
                ))
            })
            .unwrap();
        let viewport = LayoutViewport::new(400.0, 400.0);
        cx.layout_document(document, viewport).unwrap();
        let root = view.roots()[0];

        let grow_row = cx.resolve_assembly_path(root, "grow_row").unwrap();
        let grow_boxes = boxes_of(&cx, &children(&cx, grow_row));
        assert_eq!(grow_boxes.len(), 4);
        assert_eq!(
            grow_boxes,
            vec![
                (0.0, 0.0, 77.5, 30.0),
                (87.5, 0.0, 77.5, 30.0),
                (175.0, 0.0, 77.5, 30.0),
                (262.5, 0.0, 77.5, 30.0),
            ]
        );

        let shrink_row = cx.resolve_assembly_path(root, "shrink_row").unwrap();
        let shrink_boxes = boxes_of(&cx, &children(&cx, shrink_row));
        assert_eq!(shrink_boxes.len(), 3);
        // 130px total - 2*10px gaps = 110px / 3 -> each ~36.6667px directly shrunk in parent row.
        assert!((shrink_boxes[1].2 - shrink_boxes[0].2).abs() < 0.5);
        assert!(shrink_boxes[1].2 < 40.0);
        assert!(shrink_boxes[1].0 > shrink_boxes[0].0 && shrink_boxes[2].0 > shrink_boxes[1].0);

        let grid_id = cx.resolve_assembly_path(root, "grid").unwrap();
        let grid_origin = cx.world().layout_box(grid_id).unwrap();
        let rel_grid: Vec<_> = boxes_of(&cx, &children(&cx, grid_id))
            .into_iter()
            .map(|(x, y, w, h)| (x - grid_origin.x, y - grid_origin.y, w, h))
            .collect();
        assert_eq!(rel_grid.len(), 3);
        assert_eq!(rel_grid[0], (0.0, 0.0, 210.0, 20.0));
        assert_eq!(rel_grid[1], (0.0, 30.0, 100.0, 30.0));
        assert_eq!(rel_grid[2], (110.0, 30.0, 100.0, 30.0));
    }

    #[test]
    fn ac4_incremental_layout_hit_test_and_a11y_match_cold_build() {
        let (mut cx, document, parent) = setup();
        let handles = std::cell::Cell::new(None);
        let fixed_button = |label: &'static str| {
            let mut b = crate::Button::new(label);
            std::sync::Arc::make_mut(&mut b.style.layout).height = Some(LengthSpec::Px(24.0));
            widget(b)
        };
        let build_scene = move |show: Signal<bool>, list: Signal<Vec<(u32, bool)>>| {
            column().gap(6.0).children((
                fixed_button("head"),
                when(show, move || {
                    each(
                        list,
                        |item| *item,
                        move |item| {
                            let label = if item.1 { "leaf_on" } else { "leaf_off" };
                            when(constant(item.1), move || fixed_button(label))
                                .otherwise(move || fixed_box(100.0, 18.0, label))
                        },
                    )
                }),
                fixed_button("tail"),
            ))
        };
        let _inc_view = cx
            .mount_view(parent, || {
                let show = signal(false);
                let list = signal(vec![(1u32, true), (2, false)]);
                handles.set(Some((show, list)));
                build_scene(show, list)
            })
            .unwrap();
        let (show, list) = handles.get().unwrap();
        let viewport = LayoutViewport::new(320.0, 320.0);
        cx.layout_document(document, viewport).unwrap();

        show.set(true);
        cx.flush_reactive().unwrap();
        list.set(vec![(3u32, false), (1, true), (2, false)]);
        cx.flush_reactive().unwrap();
        list.set(vec![(2u32, false), (3, true)]);
        cx.flush_reactive().unwrap();
        cx.layout_document(document, viewport).unwrap();

        let (mut cold_cx, cold_doc, cold_parent) = setup();
        let _cold_view = cold_cx
            .mount_view(cold_parent, || {
                build_scene(signal(true), signal(vec![(2u32, false), (3, true)]))
            })
            .unwrap();
        cold_cx.layout_document(cold_doc, viewport).unwrap();

        let snapshot = |ctx: &AppContext, doc: DocumentId| {
            ctx.world()
                .document_order(doc)
                .into_iter()
                .map(|id| {
                    let node = ctx.world().node(id).unwrap();
                    let lb = ctx.world().layout_box(id).unwrap();
                    (
                        node.kind,
                        ctx.world().text(id).map(str::to_owned),
                        (lb.x, lb.y, lb.width, lb.height),
                    )
                })
                .collect::<Vec<_>>()
        };
        let inc_nodes = snapshot(&cx, document);
        let cold_nodes = snapshot(&cold_cx, cold_doc);
        assert_eq!(inc_nodes, cold_nodes);

        // Hit-test centers match across both trees.
        for (&(_, _, (x, y, w, h)), &(_, _, (cx0, cy0, cw, ch))) in
            inc_nodes.iter().zip(&cold_nodes)
        {
            if w > 4.0 && h > 4.0 {
                let inc_hit = cx
                    .world()
                    .hit_test(document, x + w * 0.5, y + h * 0.5)
                    .and_then(|id| cx.world().text(id).map(str::to_owned));
                let cold_hit = cold_cx
                    .world()
                    .hit_test(cold_doc, cx0 + cw * 0.5, cy0 + ch * 0.5)
                    .and_then(|id| cold_cx.world().text(id).map(str::to_owned));
                assert_eq!(inc_hit, cold_hit);
            }
        }

        // Accessibility tree roles & labels match cold tree sequence.
        let a11y_seq = |ctx: &AppContext, doc: DocumentId| {
            ctx.world()
                .project_accessibility(doc)
                .into_iter()
                .map(|n| (n.role, n.label.map(|l| l.to_string())))
                .collect::<Vec<_>>()
        };
        assert_eq!(a11y_seq(&cx, document), a11y_seq(&cold_cx, cold_doc));
    }

    #[test]
    fn edge_cases_nested_keep_alive_teleport_mount_before_boxed_and_leaks() {
        let (mut cx, document, parent) = setup();
        let baseline = reactive_stats();

        // 1. Sibling fragments + nested `when -> each -> when` without auto-key `#v0` collisions,
        // KeepAlive with nested signal updates while stashed, and Teleport rescue on target despawn.
        let handles = std::cell::Cell::new(None);
        let view = cx
            .mount_view(parent, || {
                let a = signal(false);
                let items = signal(vec![1u32, 2]);
                let b = signal(true);
                let kept_text = signal(String::from("kept"));
                let layer_open = signal(true);
                let layer_ref = node_ref();
                let tele_items = signal(vec![1u32]);
                handles.set(Some((
                    a, items, b, kept_text, layer_open, layer_ref, tele_items,
                )));
                column().children((
                    when(layer_open, move || {
                        widget(Stack::column(0.0)).node_ref(layer_ref).key("layer")
                    }),
                    column()
                        .children((
                            text("s0").key("s0"),
                            when(a, || text("f0")),
                            text("s1"),
                            each(items, |k| *k, |k| text(format!("e{k}"))),
                            text("s2"),
                            when(b, move || {
                                let show_inner = signal(true);
                                when(show_inner, move || text(kept_text).key("kept_label"))
                            })
                            .keep_alive(),
                            teleport(
                                move || layer_ref.get(),
                                each(tele_items, |k| *k, |k| text(format!("t{k}"))),
                            ),
                            text("s3"),
                        ))
                        .key("host"),
                ))
            })
            .unwrap();
        let (a, items, b, kept_text, layer_open, layer_ref, tele_items) = handles.get().unwrap();
        let root = view.roots()[0];
        let col = cx.resolve_assembly_path(root, "host").unwrap();
        let texts_in = |cx: &AppContext, node: StableNodeId| -> Vec<String> {
            children(cx, node)
                .into_iter()
                .filter_map(|id| cx.world().text(id).map(str::to_owned))
                .collect()
        };
        let layer1 = layer_ref.get_untracked().unwrap();
        assert_eq!(
            texts_in(&cx, col),
            ["s0", "s1", "e1", "e2", "s2", "kept", "s3"]
        );
        assert_eq!(texts_in(&cx, layer1), ["t1"]);

        // Dynamic update inside Teleport target + stash KeepAlive branch + update signal while stashed.
        tele_items.set(vec![1, 2]);
        a.set(true);
        items.set(vec![2, 1]);
        b.set(false);
        cx.flush_reactive().unwrap();
        assert_eq!(texts_in(&cx, layer1), ["t1", "t2"]);
        assert_eq!(
            texts_in(&cx, col),
            ["s0", "f0", "s1", "e2", "e1", "s2", "s3"]
        );
        kept_text.set("kept_updated".into());
        cx.flush_reactive().unwrap();

        // Despawn Teleport target while host lives -> rescues into exact slot between `s2` and `s3`!
        layer_open.set(false);
        b.set(true);
        cx.flush_reactive().unwrap();
        assert_eq!(
            texts_in(&cx, col),
            [
                "s0",
                "f0",
                "s1",
                "e2",
                "e1",
                "s2",
                "kept_updated",
                "t1",
                "t2",
                "s3"
            ]
        );

        // 2. `mount_view_before` with boxless `when` between existing children (`before` = `s1`).
        let s1 = children(&cx, col)[2];
        let before_cell = std::cell::Cell::new(None);
        let mounted_before = cx
            .mount_view_before(col, s1, || {
                let before_flag = signal(false);
                before_cell.set(Some(before_flag));
                when(before_flag, || text("inserted_before"))
            })
            .unwrap();
        before_cell.get().unwrap().set(true);
        cx.flush_reactive().unwrap();
        assert_eq!(
            texts_in(&cx, col),
            [
                "s0",
                "f0",
                "inserted_before",
                "s1",
                "e2",
                "e1",
                "s2",
                "kept_updated",
                "t1",
                "t2",
                "s3"
            ]
        );
        mounted_before.unmount(&mut cx).unwrap();
        assert_eq!(
            texts_in(&cx, col),
            [
                "s0",
                "f0",
                "s1",
                "e2",
                "e1",
                "s2",
                "kept_updated",
                "t1",
                "t2",
                "s3"
            ]
        );

        // Unmount outer view and confirm parked KeepAlive holder & teleported scopes leak nothing.
        view.unmount(&mut cx).unwrap();
        let after = reactive_stats();
        assert_eq!(
            (after.signals, after.effects, after.scopes),
            (baseline.signals, baseline.effects, baseline.scopes)
        );

        // 3. Explicit boxed options materialize a structural `Stack`, and `mount_view_root`
        // materializes a single wrapper root.
        let root_view = cx
            .mount_view_root(document, || {
                let items_boxed = signal(vec![1u32]);
                column().children((
                    each(items_boxed, |k| *k, |_| text("gap")).gap(8.0),
                    each(items_boxed, |k| *k, |_| text("row")).horizontal(8.0),
                    when(constant(true), || text("grow")).grow(),
                    when(constant(true), || text("keyed")).key("k"),
                    teleport(constant(None), text("tele_keyed")).key("t"),
                ))
            })
            .unwrap();
        let kids = children(&cx, root_view.roots()[0]);
        assert_eq!(kids.len(), 5);
        for kid in kids {
            assert!(
                cx.read(Entity::<Stack>::from_stable_id(kid), |s| s.is_structural())
                    .unwrap()
            );
        }
        root_view.unmount(&mut cx).unwrap();

        let top_when = cx
            .mount_view_root(document, || when(constant(true), || text("root_when")))
            .unwrap();
        assert_eq!(top_when.roots().len(), 1);
        assert!(
            cx.read(Entity::<Stack>::from_stable_id(top_when.roots()[0]), |s| {
                s.is_structural()
            })
            .unwrap()
        );
        top_when.unmount(&mut cx).unwrap();

        // 4. Despawning declaration host while KeepAlive is stashed & Teleport is placed
        // cleans up external nodes and leaves zero reactive leaks.
        let target_layer = cx
            .create_component(document, Stack::column(0.0))
            .unwrap()
            .stable_id();
        let decl_host = cx
            .create_component(document, Stack::column(0.0))
            .unwrap()
            .stable_id();
        let ka_flag = std::cell::Cell::new(None);
        cx.mount_view(decl_host, || {
            let open = signal(true);
            ka_flag.set(Some(open));
            (
                when(open, || {
                    let s = signal(1u32);
                    text!("ka {s}")
                })
                .keep_alive(),
                teleport(constant(Some(target_layer)), text("in_target")),
            )
        })
        .unwrap();
        assert_eq!(children(&cx, target_layer).len(), 1);
        let tele_node = children(&cx, target_layer)[0];
        ka_flag.get().unwrap().set(false);
        cx.flush_reactive().unwrap();
        let mut despawn = crate::MutationQueue::new();
        despawn.despawn_subtree(decl_host);
        cx.commit_mutations(despawn).unwrap();
        assert!(!cx.world().contains(tele_node));
        assert!(children(&cx, target_layer).is_empty());

        let clean = reactive_stats();
        assert_eq!(
            (clean.signals, clean.effects, clean.scopes),
            (baseline.signals, baseline.effects, baseline.scopes)
        );
    }

    #[test]
    fn icon_and_inline_children_controls_match_canonical_inline_content() {
        use crate::Icons;

        let (mut cx_a, document_a, root_a) = setup();
        let (mut cx_b, document_b, root_b) = setup();
        let suffix = signal("Add".to_owned());

        cx_a.mount_view(root_a, move || {
            column().children((
                icon(Icons::Add).size(14.0),
                button("").inline_children(
                    inline_pieces()
                        .child(icon(Icons::Search).size(14.0))
                        .text(suffix),
                ),
                list_item("").inline_children(inline_pieces().child(icon(Icons::Add)).text("Row")),
                list_item("")
                    .leading(icon(Icons::Search))
                    .inline_children(inline_pieces().child(icon(Icons::Add)).text("Slotted")),
                action_menu_item("")
                    .inline_children(inline_pieces().child(icon(Icons::Add)).text("Open")),
                button("Plain"),
            ))
        })
        .unwrap();

        let btn_icon_ref = node_ref();
        cx_b.mount_view(root_b, || {
            column().children((
                widget(crate::IconGlyph::new(Icons::Add).size(14.0)),
                widget(Button::new("")).child_slot(
                    widget(crate::IconGlyph::new(Icons::Search).size(14.0)).node_ref(btn_icon_ref),
                    |btn, id| {
                        btn.content(
                            crate::InlineContent::builder()
                                .child(id)
                                .text("Add")
                                .build(),
                        )
                    },
                ),
                list_item("").inline_children(inline_pieces().child(icon(Icons::Add)).text("Row")),
                list_item("")
                    .leading(icon(Icons::Search))
                    .inline_children(inline_pieces().child(icon(Icons::Add)).text("Slotted")),
                action_menu_item("")
                    .inline_children(inline_pieces().child(icon(Icons::Add)).text("Open")),
                button("Plain"),
            ))
        })
        .unwrap();

        let mut policy = nana_text::font::FallbackPolicy::empty();
        policy.set_generic(nana_text::font::GenericFamily::SansSerif, ["Noto Sans SC"]);
        let mut fonts = nana_text::font::FontSystem::with_policy(policy);
        fonts
            .register_file(
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../nana-ui-core/assets/fonts/NotoSansSC-Variable.ttf"
                ),
                &nana_text::font::FaceDescriptor::default(),
            )
            .expect("the bundled UI face registers");
        let mut shaper = crate::NanaTextEngineShaper::new(std::sync::Arc::new(
            std::sync::Mutex::new(nana_text::NativeTextEngine::new(fonts)),
        ));
        for _ in 0..3 {
            let work_a = cx_a.take_system_work();
            cx_a.resolve_styles(&work_a.style).unwrap();
            cx_a.shape_text(&work_a.text, &mut shaper).unwrap();
            cx_a.layout_document(document_a, LayoutViewport::new(400.0, 300.0))
                .unwrap();
            cx_a.flush_reactive().unwrap();

            let work_b = cx_b.take_system_work();
            cx_b.resolve_styles(&work_b.style).unwrap();
            cx_b.shape_text(&work_b.text, &mut shaper).unwrap();
            cx_b.layout_document(document_b, LayoutViewport::new(400.0, 300.0))
                .unwrap();
            cx_b.flush_reactive().unwrap();
        }

        let col_a = children(&cx_a, root_a)[0];
        let col_b = children(&cx_b, root_b)[0];
        let kids_a = children(&cx_a, col_a);
        let kids_b = children(&cx_b, col_b);
        assert_eq!(kids_a.len(), 6);
        assert_eq!(
            cx_a.world().inline_content(kids_a[1]),
            cx_b.world().inline_content(kids_b[1])
        );
        assert!(cx_a.world().inline_record(kids_a[2]).is_some());
        assert!(cx_a.world().inline_record(kids_a[3]).is_none());
        assert!(cx_a.world().inline_record(kids_a[4]).is_some());
        // Plain button keeps zero inline records/atoms.
        assert!(cx_a.world().inline_record(kids_a[5]).is_none());
        assert!(
            cx_b.read(Entity::<Button>::from_stable_id(kids_b[5]), |b| b
                .content
                .is_none())
                .unwrap()
        );

        suffix.set("Updated".to_owned());
        cx_a.flush_reactive().unwrap();
        assert_eq!(
            cx_a.world().inline_text(kids_a[1], false).as_deref(),
            Some("Updated")
        );
    }

    #[test]
    fn when_and_transition_group_shared_element_morphs_across_nodes_without_scale() {
        use std::sync::{Arc, Mutex};
        use std::time::Duration;

        let (mut cx, document, parent) = setup();
        let start = Duration::from_secs(5);
        cx.advance_animations(start);

        let show_detail = signal(false);
        let completed = Arc::new(Mutex::new(Vec::new()));
        let completed_cb = Arc::clone(&completed);
        let thumb_ref = node_ref();
        let detail_ref = node_ref();

        let policy = crate::SharedElementTransition::new(Duration::from_millis(160))
            .ease(crate::Easing::Linear)
            .size_mode(crate::SharedElementSizeMode::LayoutSize)
            .cross_fade(true);

        cx.mount_view(parent, move || {
            when(show_detail, move || {
                widget(Stack::column(0.0).with_layout(|l| {
                    l.margin_left = Some(LengthSpec::Px(120.0));
                    l.margin_top = Some(LengthSpec::Px(40.0));
                    l.width = Some(LengthSpec::Px(180.0));
                    l.height = Some(LengthSpec::Px(90.0));
                }))
                .node_ref(detail_ref)
                .shared_element("hero-preview")
                .on_shared_element_complete({
                    let completed_cb = Arc::clone(&completed_cb);
                    move |target, kind| completed_cb.lock().unwrap().push((target, kind))
                })
            })
            .otherwise(move || {
                widget(Stack::column(0.0).with_layout(|l| {
                    l.margin_left = Some(LengthSpec::Px(20.0));
                    l.margin_top = Some(LengthSpec::Px(10.0));
                    l.width = Some(LengthSpec::Px(60.0));
                    l.height = Some(LengthSpec::Px(30.0));
                }))
                .node_ref(thumb_ref)
                .shared_element("hero-preview")
            })
            .transition(Transition::hero(policy))
        })
        .unwrap();

        let viewport = LayoutViewport::new(400.0, 300.0);
        cx.layout_document(document, viewport).unwrap();
        let thumb_id = thumb_ref.get_untracked().unwrap();
        assert_eq!(cx.world().layout_box(thumb_id).unwrap().x, 20.0);

        show_detail.set(true);
        cx.flush_reactive().unwrap();
        cx.layout_document(document, viewport).unwrap();

        assert!(
            !cx.world().contains(thumb_id),
            "unmounted source branch A is gone while its First snapshot hands off to B"
        );
        let detail_id = detail_ref.get_untracked().unwrap();
        let detail_box = cx.world().layout_box(detail_id).unwrap();
        assert_eq!(detail_box.x, 120.0);
        assert_eq!(detail_box.y, 40.0);

        // At start+80ms (halfway): translate-only invert (-50, -15), Layout width=120,
        // no width->scale, opacity=0.5.
        let mid = start + Duration::from_millis(80);
        cx.advance_animations(mid);
        match cx.world().presentation_applied_value(
            detail_id,
            crate::AnimatableProperty::Transform,
            mid,
        ) {
            Some(crate::MotionValue::Transform(t)) => {
                assert_eq!((t.a, t.d), (1.0, 1.0));
                assert!((t.e + 50.0).abs() < 1e-3, "got {}", t.e);
                assert!((t.f + 15.0).abs() < 1e-3, "got {}", t.f);
            }
            other => panic!("expected shared-element transform invert, got {other:?}"),
        }
        match cx.world().layout_style(detail_id).unwrap().width {
            Some(LengthSpec::Px(w)) => assert!((w - 120.0).abs() < 1e-3, "got {w}"),
            other => panic!("expected Layout-class morphed width, got {other:?}"),
        }
        assert!(completed.lock().unwrap().is_empty());

        let end = start + Duration::from_millis(160);
        cx.advance_animations(end);
        assert_eq!(
            *completed.lock().unwrap(),
            vec![(detail_id, crate::AnimationEventKind::Finished)]
        );
    }

    #[test]
    fn transition_group_each_shared_element_morphs_between_removed_and_fresh_row() {
        use std::time::Duration;

        let (mut cx, document, parent) = setup();
        let start = Duration::from_secs(2);
        cx.advance_animations(start);

        let items = signal(vec![("a", 0.0f32, 40.0f32)]);
        let refs = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let refs_cb = std::sync::Arc::clone(&refs);
        let policy = crate::SharedElementTransition::new(Duration::from_millis(200))
            .ease(crate::Easing::Linear);

        cx.mount_view(parent, move || {
            each(
                items,
                |(id, _, _)| *id,
                move |(_id, top, h)| {
                    let r = node_ref();
                    refs_cb.lock().unwrap().push(r);
                    widget(Stack::column(0.0).with_layout(move |l| {
                        l.margin_top = Some(LengthSpec::Px(top));
                        l.width = Some(LengthSpec::Px(80.0));
                        l.height = Some(LengthSpec::Px(h));
                    }))
                    .node_ref(r)
                    .shared_element("row-hero")
                },
            )
            .transition(Transition::hero(policy))
        })
        .unwrap();

        let viewport = LayoutViewport::new(320.0, 240.0);
        cx.layout_document(document, viewport).unwrap();
        let first_id = refs.lock().unwrap()[0].get_untracked().unwrap();
        assert_eq!(cx.world().layout_box(first_id).unwrap().y, 0.0);

        // Replace row "a" with row "b" at y=100 while sharing key "row-hero".
        items.set(vec![("b", 100.0f32, 40.0f32)]);
        cx.flush_reactive().unwrap();
        cx.layout_document(document, viewport).unwrap();

        let second_id = refs.lock().unwrap()[1].get_untracked().unwrap();
        assert_ne!(first_id, second_id);
        assert_eq!(cx.world().layout_box(second_id).unwrap().y, 100.0);
        let mid = start + Duration::from_millis(100);
        cx.advance_animations(mid);
        match cx.world().presentation_applied_value(
            second_id,
            crate::AnimatableProperty::Transform,
            mid,
        ) {
            Some(crate::MotionValue::Transform(t)) => {
                assert_eq!((t.a, t.d), (1.0, 1.0));
                assert!((t.f + 50.0).abs() < 1e-3, "got {}", t.f);
            }
            other => panic!("expected TransitionGroup shared-element invert, got {other:?}"),
        }
    }

    #[test]
    fn path_text_constructor_and_const_props_u16_bind_cleanly() {
        use std::sync::Arc;
        let (mut cx, _document, parent) = setup();
        let path_sig = signal(Arc::<str>::from("/tmp/a.rs"));
        cx.mount_view(parent, move || path_text(path_sig)).unwrap();
        let child = children(&cx, parent)[0];
        let pt: Entity<crate::PathText> = Entity::from_stable_id(child);
        assert_eq!(
            cx.read(pt, |p| p.value.as_ref().to_owned()).unwrap(),
            "/tmp/a.rs"
        );
        path_sig.set(Arc::from("/tmp/b.rs"));
        cx.flush_reactive().unwrap();
        assert_eq!(
            cx.read(pt, |p| p.value.as_ref().to_owned()).unwrap(),
            "/tmp/b.rs"
        );

        fn check_into_prop<T: 'static, P: IntoProp<T>>(prop: P) -> PropSource<T> {
            prop.into_source()
        }
        assert!(matches!(
            check_into_prop::<u16, u16>(42),
            PropSource::Const(42)
        ));
        assert!(matches!(
            check_into_prop::<Option<u16>, u16>(7),
            PropSource::Const(Some(7))
        ));
        assert!(matches!(
            check_into_prop::<Option<u16>, Option<u16>>(None),
            PropSource::Const(None)
        ));
        assert!(matches!(
            check_into_prop::<Option<usize>, usize>(3),
            PropSource::Const(Some(3))
        ));
        assert!(matches!(
            check_into_prop::<Option<bool>, bool>(true),
            PropSource::Const(Some(true))
        ));
        let _ = check_into_prop::<nana_ui_core::CardKind, _>(nana_ui_core::CardKind::Surface);
        let _ = check_into_prop::<crate::ScrollAxes, _>(crate::ScrollAxes::Vertical);
        let _ = check_into_prop::<nana_ui_core::DialogSize, _>(nana_ui_core::DialogSize::Medium);
        let _ = check_into_prop::<nana_ui_core::DrawerSide, _>(nana_ui_core::DrawerSide::Right);
        let _ = check_into_prop::<crate::RowToolsRest, _>(crate::RowToolsRest::default());
        let _ = check_into_prop::<crate::RowToolsPresence, _>(crate::RowToolsPresence::default());
    }
}
