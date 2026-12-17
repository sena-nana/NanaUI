//! The compiled `.vue` views, driven headless.

use nana_ui::runtime::view::{
    AnyView, IntoView, Signal, button, column, reactive_stats, row, signal, text,
};
use nana_ui::runtime::{
    AppContext, Button, DocumentId, Entity, StableNodeId, Text, TextChanged, TextInput,
};
use reactive_sfc::views;

fn text_of(cx: &AppContext, id: StableNodeId) -> String {
    cx.read(Entity::<Text>::from_stable_id(id), |t| t.value.clone())
        .unwrap()
}

fn children(cx: &AppContext, id: StableNodeId) -> Vec<StableNodeId> {
    cx.world().node(id).unwrap().children.to_vec()
}

#[test]
fn the_counter_and_the_todo_list_work_as_written() {
    let before = reactive_stats();
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let page = cx.mount_view_root(document, views::app).unwrap().roots()[0];

    // Counter.vue
    let value = cx.resolve_assembly_path(page, "counter/value").unwrap();
    let inc = cx
        .resolve_assembly_entity::<Button>(page, "counter/inc")
        .unwrap();
    let count_before = text_of(&cx, value);
    cx.activate_button(inc).unwrap();
    cx.flush_reactive().unwrap();
    let count_after = text_of(&cx, value);
    assert_ne!(
        count_after, count_before,
        "activating the button changes the count"
    );
    assert!(count_after.contains('1'), "{count_after}");
    // TodoList.vue: type, add, remove.
    let draft = cx
        .resolve_assembly_entity::<TextInput>(page, "todo-section/todos/draft")
        .unwrap();
    let add = cx
        .resolve_assembly_entity::<Button>(page, "todo-section/todos/add")
        .unwrap();
    assert!(cx.read(add, |b| b.disabled).unwrap(), "empty draft");
    // Section.vue's `#header` slot, and TodoList.vue's `on_mount` focus.
    assert_eq!(cx.world().focused(document), Some(draft.stable_id()));
    let todos = cx
        .resolve_assembly_path(page, "todo-section/todos")
        .unwrap();
    let summary_text = |cx: &AppContext| text_of(cx, *children(cx, todos).last().unwrap());
    let row_children = |cx: &AppContext| {
        let all = children(cx, todos);
        all[2..all.len() - 1].to_vec()
    };
    let empty_summary = summary_text(&cx);
    for title in ["买菜", "写代码"] {
        cx.update_component(draft, |field, cx| {
            field.state.replace_value(title);
            cx.emit(TextChanged {
                value: field.state.value.clone(),
                selection: field.state.selection,
            });
        })
        .unwrap();
        cx.flush_reactive().unwrap();
        assert!(!cx.read(add, |b| b.disabled).unwrap());
        cx.activate_button(add).unwrap();
        cx.flush_reactive().unwrap();
    }
    let rows = row_children(&cx);
    assert_eq!(rows.len(), 2);
    let two_summary = summary_text(&cx);
    assert_ne!(two_summary, empty_summary, "the summary follows the list");
    assert!(
        cx.read(add, |b| b.disabled).unwrap(),
        "the draft was cleared"
    );
    let remove = cx
        .resolve_assembly_entity::<Button>(rows[0], "remove")
        .unwrap();
    cx.activate_button(remove).unwrap();
    cx.flush_reactive().unwrap();
    assert_eq!(
        row_children(&cx),
        vec![rows[1]],
        "the other row kept its node"
    );
    assert_ne!(
        summary_text(&cx),
        two_summary,
        "removing a row updates the summary"
    );

    // Every dependency the compiler declared matched what the bindings read.
    if cfg!(debug_assertions) {
        assert_eq!(
            reactive_stats().static_deps_mismatches - before.static_deps_mismatches,
            0
        );
    }
}

/// The same counter written with the function API and no analysis: the
/// button's `加 {step}` reads a live signal, so it needs an effect.
fn counter_by_hand() -> impl IntoView {
    let count = signal(0u64);
    let step = signal(1u64);
    let doubled = nana_ui::runtime::view::computed(move || count.get() * 2);
    row().gap(8.0).children((
        text(move || format!("计数 {count}（双倍 {doubled}）")),
        button(move || format!("加 {step}"))
            .on_activate(move || count.update(|c| *c += step.get())),
    ))
}

#[test]
fn folding_saves_the_effects_constants_would_have_needed() {
    let effects_of = |view: fn() -> nana_ui::runtime::view::AnyView| {
        let mut cx = AppContext::new();
        let before = reactive_stats().effects;
        let _mounted = cx
            .mount_view_root(DocumentId::new(1).unwrap(), view)
            .unwrap();
        reactive_stats().effects - before
    };
    let compiled = effects_of(|| views::counter().into_any());
    let by_hand = effects_of(|| counter_by_hand().into_any());
    assert_eq!((compiled, by_hand), (1, 2));
}

/// A debug build compiles its views in hot mode: static text swaps in the
/// running tree when the view's shape is unchanged, and a change beyond
/// the text is refused.
#[test]
fn static_text_is_swapped_in_the_running_tree() {
    let mut files: Vec<_> = std::fs::read_dir("views")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "vue"))
        .collect();
    files.sort();
    let sources: Vec<(String, String)> = files
        .iter()
        .map(|path| {
            (
                path.display().to_string(),
                std::fs::read_to_string(path).unwrap(),
            )
        })
        .collect();
    let compiler = nana_ui_sfc::Compiler::new("::nana_ui::runtime");
    let hot = compiler.hot_views(&sources).unwrap();
    let list = hot.iter().find(|view| view.name == "TodoList").unwrap();
    let at = list
        .literals
        .iter()
        .position(|text| text == "添加")
        .unwrap();

    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let page = cx.mount_view_root(document, views::app).unwrap().roots()[0];
    let add = cx
        .resolve_assembly_entity::<Button>(page, "todo-section/todos/add")
        .unwrap();
    let mut literals = list.literals.clone();
    literals[at] = "新增".into();
    nana_ui::runtime::view::apply_hot_literals("TodoList", list.shape, literals).unwrap();
    cx.flush_reactive().unwrap();
    assert_eq!(cx.read(add, |b| b.label.clone()).unwrap(), "新增");

    // Editing more than text changes the shape.
    let edited: Vec<(String, String)> = sources
        .iter()
        .map(|(file, text)| {
            (
                file.clone(),
                text.replace("key=\"add\"", "key=\"add\" :disabled=\"true\""),
            )
        })
        .collect();
    let changed = compiler.hot_views(&edited).unwrap();
    let shape = changed
        .iter()
        .find(|view| view.name == "TodoList")
        .unwrap()
        .shape;
    assert_ne!(shape, list.shape);
    assert!(matches!(
        nana_ui::runtime::view::apply_hot_literals("TodoList", shape, list.literals.clone()),
        Err(nana_ui::runtime::view::HotReloadError::ShapeChanged(_))
    ));
}

/// A debug build keeps `<style>` rules replaceable in-process: changing
/// static CSS declarations, removing a property (reverting to base), or
/// adding a rule for an existing template class updates live nodes without
/// rebuilding or losing node IDs, while changing a transition or script
/// changes the shape and returns `ShapeChanged`.
#[test]
fn static_styles_are_swapped_in_the_running_tree() {
    let mut files: Vec<_> = std::fs::read_dir("views")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "vue"))
        .collect();
    files.sort();
    let sources: Vec<(String, String)> = files
        .iter()
        .map(|path| {
            (
                path.display().to_string(),
                std::fs::read_to_string(path).unwrap(),
            )
        })
        .collect();
    let compiler = nana_ui_sfc::Compiler::new("::nana_ui::runtime");
    let hot = compiler.hot_views(&sources).unwrap();
    let list = hot.iter().find(|view| view.name == "TodoList").unwrap();

    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let page = cx.mount_view_root(document, views::app).unwrap().roots()[0];
    let todos = cx
        .resolve_assembly_path(page, "todo-section/todos")
        .unwrap();
    assert_eq!(
        cx.world().node_style(todos).unwrap().layout.opacity,
        Some(0.6)
    );

    let edited: Vec<(String, String)> = sources
        .iter()
        .map(|(file, text)| {
            if file.ends_with("TodoList.vue") {
                (
                    file.clone(),
                    text.replace(
                        ".todos.empty { opacity: 0.6; }",
                        ".todos.empty { opacity: 0.25; padding: 12px; }",
                    ),
                )
            } else {
                (file.clone(), text.clone())
            }
        })
        .collect();
    let updated = compiler.hot_views(&edited).unwrap();
    let updated_list = updated.iter().find(|view| view.name == "TodoList").unwrap();
    assert_eq!(updated_list.shape, list.shape);
    nana_ui::runtime::view::apply_hot_styles(
        "TodoList",
        updated_list.shape,
        updated_list.styles.clone(),
    )
    .unwrap();
    cx.flush_reactive().unwrap();
    let layout = &cx.world().node_style(todos).unwrap().layout;
    assert_eq!(layout.opacity, Some(0.25));
    assert_eq!(layout.padding, Some(nana_ui::runtime::LengthSpec::Px(12.0)));
    assert_eq!(
        cx.resolve_assembly_path(page, "todo-section/todos")
            .unwrap(),
        todos,
        "node identity preserved across style hot reload"
    );

    // Removing padding reverts it back to base (None).
    let reverted: Vec<(String, String)> = sources
        .iter()
        .map(|(file, text)| {
            if file.ends_with("TodoList.vue") {
                (
                    file.clone(),
                    text.replace(
                        ".todos.empty { opacity: 0.6; }",
                        ".todos.empty { opacity: 0.9; }",
                    ),
                )
            } else {
                (file.clone(), text.clone())
            }
        })
        .collect();
    let reverted_hot = compiler.hot_views(&reverted).unwrap();
    let reverted_list = reverted_hot
        .iter()
        .find(|view| view.name == "TodoList")
        .unwrap();
    nana_ui::runtime::view::apply_hot_styles(
        "TodoList",
        reverted_list.shape,
        reverted_list.styles.clone(),
    )
    .unwrap();
    cx.flush_reactive().unwrap();
    let layout = &cx.world().node_style(todos).unwrap().layout;
    assert_eq!(layout.opacity, Some(0.9));
    assert_eq!(layout.padding, None);

    // Changing transition changes the shape.
    let transition_changed: Vec<(String, String)> = sources
        .iter()
        .map(|(file, text)| {
            (
                file.clone(),
                text.replace(
                    "transition: opacity 120ms ease-out;",
                    "transition: opacity 300ms linear;",
                ),
            )
        })
        .collect();
    let changed = compiler.hot_views(&transition_changed).unwrap();
    let changed_list = changed.iter().find(|view| view.name == "TodoList").unwrap();
    assert_ne!(changed_list.shape, list.shape);
    assert!(matches!(
        nana_ui::runtime::view::apply_hot_styles(
            "TodoList",
            changed_list.shape,
            changed_list.styles.clone()
        ),
        Err(nana_ui::runtime::view::HotReloadError::ShapeChanged(_))
    ));
}

/// `<style>` compiled at build time: static classes, a conditional class,
/// and a transition that animates the change.
#[test]
fn view_styles_apply_and_follow_their_classes() {
    use std::time::Duration;
    let start = Duration::from_secs(5);
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    cx.advance_animations(start);
    let page = cx.mount_view_root(document, views::app).unwrap().roots()[0];
    let todos = cx
        .resolve_assembly_path(page, "todo-section/todos")
        .unwrap();
    let opacity = |cx: &AppContext| {
        cx.world()
            .node_style(todos)
            .and_then(|style| style.layout.opacity)
    };
    assert_eq!(
        opacity(&cx),
        Some(0.6),
        "`.todos.empty` while there is none"
    );

    let draft = cx
        .resolve_assembly_entity::<TextInput>(page, "todo-section/todos/draft")
        .unwrap();
    cx.update_component(draft, |field, cx| {
        field.state.replace_value("样式");
        cx.emit(TextChanged {
            value: field.state.value.clone(),
            selection: field.state.selection,
        });
    })
    .unwrap();
    cx.flush_reactive().unwrap();
    let add = cx
        .resolve_assembly_entity::<Button>(page, "todo-section/todos/add")
        .unwrap();
    cx.activate_button(add).unwrap();
    cx.flush_reactive().unwrap();
    assert_eq!(opacity(&cx), Some(1.0), "no longer empty");
    let shown = |at: u64| match cx.world().presentation_motion_value(
        todos,
        nana_ui::runtime::AnimatableProperty::Opacity,
        start + Duration::from_millis(at),
    ) {
        Some(nana_ui::runtime::MotionValue::Scalar(value)) => value,
        other => panic!("{other:?}"),
    };
    let halfway = shown(60);
    assert!(
        halfway > 0.6 && halfway < 1.0,
        "the change animates: {halfway}"
    );
    assert_eq!(shown(200), 1.0);

    // TodoItem.vue's rows take `.item`, their titles `.title`.
    let row = children(&cx, todos)[2];
    let layout = &cx.world().node_style(row).unwrap().layout;
    assert_eq!(
        layout.padding_left,
        Some(nana_ui::runtime::LengthSpec::Px(8.0))
    );
    let title = children(&cx, row)[0];
    assert_eq!(
        cx.world().node_style(title).unwrap().layout.flex_grow,
        Some(1.0)
    );
}

/// Mount `view` and list its nodes in tree order: kind, text, layout.
fn tree(view: impl FnOnce() -> AnyView) -> Vec<String> {
    fn walk(cx: &AppContext, id: StableNodeId, out: &mut Vec<String>) {
        let node = cx.world().node(id).unwrap();
        // CSS `padding` also records which edges were declared physically;
        // `Stack::padding_xy` sets the same edges without that record.
        let mut layout = (*cx.world().node_style(id).unwrap().layout).clone();
        layout = layout.logical_padding(Default::default());
        out.push(format!(
            "{:?} {:?} {layout:?}",
            node.kind,
            cx.world().text(id)
        ));
        for child in node.children {
            walk(cx, child, out);
        }
    }
    let mut cx = AppContext::new();
    let root = cx
        .mount_view_root(DocumentId::new(1).unwrap(), view)
        .unwrap()
        .roots()[0];
    let mut out = Vec::new();
    walk(&cx, root, &mut out);
    out
}

/// `sfc-benchmark` compares the `bench/` views with functions written by
/// hand; its numbers mean something only if they build the same tree.
#[test]
fn the_benchmark_views_build_what_their_hand_written_twins_build() {
    use reactive_sfc::bench::{Item, hot, idiomatic, inline_css, naive, views as bench};

    let rows = |row: fn(usize) -> AnyView| {
        tree(move || {
            column()
                .children((0..3).map(row).collect::<Vec<_>>())
                .into_any()
        })
    };
    let compiled = rows(|i| bench::static_row(i).into_any());
    assert_eq!(compiled, rows(|i| idiomatic::static_row(i).into_any()));
    assert_eq!(compiled, rows(|i| naive::static_row(i).into_any()));

    // Row 1 carries the conditional class.
    let styled = |row: fn(usize, Signal<usize>) -> AnyView| {
        tree(move || {
            let selected = signal(1);
            column()
                .children((0..3).map(|i| row(i, selected)).collect::<Vec<_>>())
                .into_any()
        })
    };
    let compiled = styled(|i, s| bench::styled_row(i, s).into_any());
    assert!(
        compiled
            .iter()
            .any(|node| node.contains("opacity: Some(0.6)"))
    );
    assert_eq!(
        compiled,
        styled(|i, s| idiomatic::styled_row(i, s).into_any())
    );
    assert_eq!(
        compiled,
        styled(|i, s| inline_css::styled_row(i, s).into_any())
    );
    assert_eq!(compiled, styled(|i, s| hot::styled_row(i, s).into_any()));

    let list = |view: fn(Signal<Vec<Item>>) -> AnyView| {
        tree(move || {
            let items = (0..3)
                .map(|id| Item {
                    id,
                    title: signal(format!("任务 {id}")),
                })
                .collect();
            view(signal(items))
        })
    };
    let compiled = list(|l| bench::row_list(l).into_any());
    assert_eq!(compiled, list(|l| idiomatic::row_list(l).into_any()));
    assert_eq!(compiled, list(|l| hot::row_list(l).into_any()));
}

/// `tests/views/`: views the app does not show, compiled as its views are.
mod test_views {
    include!(concat!(env!("OUT_DIR"), "/nana_test_views.rs"));
}

/// `@container` compiled from a `.vue` file (`Cards.vue`): the row under a
/// card 400 px wide keeps its own style, takes the container rule's
/// background and height once the card is 280 px wide, and gives them back.
#[test]
fn a_container_rule_follows_its_card_across_the_breakpoint() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let narrow = std::cell::Cell::new(None);
    let card = cx
        .mount_view_root(document, || {
            let flag = signal(false);
            narrow.set(Some(flag));
            test_views::cards(flag)
        })
        .unwrap()
        .roots()[0];
    let narrow = narrow.get().unwrap();
    let row = cx.resolve_assembly_path(card, "row").unwrap();
    // One product frame, run until the tree settles.
    let frame = |cx: &mut AppContext| {
        let viewport = nana_ui::runtime::LayoutViewport::new(800.0, 600.0);
        cx.begin_frame_profile();
        for _ in 0..6 {
            let work = cx.take_system_work();
            cx.resolve_styles(&work.style).unwrap();
            cx.layout_document(document, viewport).unwrap();
        }
        cx.finish_frame_profile();
    };
    let shown = |cx: &AppContext| {
        (
            cx.world().layout_box(row).unwrap().height,
            cx.world().computed_style(row).unwrap().background,
        )
    };
    let red = Some([1.0, 0.0, 0.0, 1.0]);
    let blue = Some([0.0, 0.0, 1.0, 1.0]);
    frame(&mut cx);
    assert_eq!(shown(&cx), (20.0, red));
    narrow.set(true);
    frame(&mut cx);
    assert_eq!(shown(&cx), (40.0, blue));
    narrow.set(false);
    frame(&mut cx);
    assert_eq!(shown(&cx), (20.0, red));
}

/// `<T>` and `locale=` compiled from a `.vue` file: messages follow their
/// arguments, a scope written as a tag holds its locale, and a scope bound
/// to a signal moves with it.
#[test]
fn localized_text_follows_its_arguments_and_its_scope() {
    use nana_ui::runtime::{Locale, MessageTable};
    let before = reactive_stats();
    let mut cx = AppContext::new();
    cx.set_message_catalog(Some(std::sync::Arc::new(
        MessageTable::new()
            .with("en", "title", "Files")
            .with(
                "en",
                "files",
                "{count, plural, one {# file} other {# files}}",
            )
            .with("en", "owned", "{owner} has {count} files")
            .with("zh-cn", "files", "{count} 个文件")
            .with("ar", "title", "الملفات"),
    )));
    cx.set_default_locale(Locale::parse("en"));
    let document = DocumentId::new(1).unwrap();
    let page = cx
        .mount_view_root(document, || test_views::files("Nana".into()))
        .unwrap()
        .roots()[0];
    let shown = |cx: &AppContext, path: &str| {
        let id = cx.resolve_assembly_path(page, path).unwrap();
        cx.world().text(id).unwrap().to_owned()
    };
    assert_eq!(shown(&cx, "title"), "Files");
    assert_eq!(shown(&cx, "count"), "1 file");
    assert_eq!(shown(&cx, "owned"), "Nana has 7 files");
    assert_eq!(shown(&cx, "arabic/text"), "الملفات");
    assert_eq!(shown(&cx, "chosen/text"), "1 file");

    let more = cx.resolve_assembly_entity::<Button>(page, "more").unwrap();
    cx.activate_button(more).unwrap();
    cx.flush_reactive().unwrap();
    assert_eq!(shown(&cx, "count"), "2 files");
    assert_eq!(shown(&cx, "chosen/text"), "2 files");

    let chinese = cx
        .resolve_assembly_entity::<Button>(page, "chinese")
        .unwrap();
    cx.activate_button(chinese).unwrap();
    cx.flush_reactive().unwrap();
    assert_eq!(shown(&cx, "chosen/text"), "2 个文件");
    assert_eq!(shown(&cx, "count"), "2 files", "outside the scope");

    // The arguments the compiler declared are what the messages read.
    if cfg!(debug_assertions) {
        assert_eq!(
            reactive_stats().static_deps_mismatches - before.static_deps_mismatches,
            0
        );
    }
}

#[test]
fn vue_sfc_component_invokes_from_view_macro_with_defaults_and_events() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let fired = signal(false);
    let count = signal(0u32);

    let root = cx
        .mount_view_root(document, move || {
            nana_ui::runtime::view! {
                <Column padding="12px" gap="6px">
                    <views::ActionBadge
                        key="defaulted"
                        label={"Ping".to_owned()}
                        @trigger={move || fired.set(true)}
                    />
                    <views::ActionBadge
                        key="overridden"
                        label={"Two".to_owned()}
                        detail={"custom".to_owned()}
                        @trigger={move || count.update(|n| *n += 1)}
                    />
                    <views::Section key="sec" header={text("SectionHeader")}>
                        <Text key="sec-body">"Body"</Text>
                    </views::Section>
                </Column>
            }
        })
        .unwrap()
        .roots()[0];

    assert_eq!(
        text_of(
            &cx,
            cx.resolve_assembly_path(root, "defaulted/detail").unwrap()
        ),
        "ok"
    );
    assert_eq!(
        text_of(
            &cx,
            cx.resolve_assembly_path(root, "overridden/detail").unwrap()
        ),
        "custom"
    );
    assert_eq!(
        text_of(&cx, cx.resolve_assembly_path(root, "sec/sec-body").unwrap()),
        "Body"
    );
    assert_eq!(
        cx.world().node_style(root).unwrap().layout.padding,
        Some(nana_ui::runtime::LengthSpec::Px(12.0))
    );
    assert_eq!(
        cx.world().node_style(root).unwrap().layout.gap,
        Some(nana_ui::runtime::LengthSpec::Px(6.0))
    );

    let btn1 = cx
        .resolve_assembly_entity::<Button>(root, "defaulted/trigger")
        .unwrap();
    cx.activate_button(btn1).unwrap();
    assert!(fired.get());

    let btn2 = cx
        .resolve_assembly_entity::<Button>(root, "overridden/trigger")
        .unwrap();
    cx.activate_button(btn2).unwrap();
    assert_eq!(count.get(), 1);
}

#[test]
fn rust_component_invokes_from_vue_sfc_with_defaults_and_events() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let root = cx
        .mount_view_root(document, test_views::rust_host)
        .unwrap()
        .roots()[0];

    let chip_text = cx.resolve_assembly_path(root, "chip/chip-label").unwrap();
    assert_eq!(text_of(&cx, chip_text), "from-vue:7");

    let pings_text = cx.resolve_assembly_path(root, "pings").unwrap();
    assert_eq!(text_of(&cx, pings_text), "0");

    let ping_btn = cx
        .resolve_assembly_entity::<Button>(root, "chip/chip-ping")
        .unwrap();
    cx.activate_button(ping_btn).unwrap();
    cx.flush_reactive().unwrap();
    assert_eq!(text_of(&cx, pings_text), "1");
}

#[test]
fn extended_controls_and_unified_style_attrs_mount_from_view_macro() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let root = cx
        .mount_view_root(document, || {
            nana_ui::runtime::view! {
                <Column width="320px" padding="10px" opacity={0.9}>
                    <Card key="card" padding="8px" elevation={nana_ui::runtime::ElevationRole::Surface}>
                        <ScrollView key="scroll">
                            <FormField key="field" label="Email">
                                <ValidationMessage key="err" message="Invalid email" />
                            </FormField>
                        </ScrollView>
                    </Card>
                    <Skeleton key="skel" width={nana_ui::runtime::LengthSpec::Px(120.0)} height={16.0} />
                    <GpuView key="gpu" slot_id={42} />
                    <LevelMeter key="meter" value={0.5} />
                    <Dialog key="dlg" title="Confirm" />
                </Column>
            }
        })
        .unwrap()
        .roots()[0];

    let root_layout = &cx.world().node_style(root).unwrap().layout;
    assert_eq!(
        root_layout.width,
        Some(nana_ui::runtime::LengthSpec::Px(320.0))
    );
    assert_eq!(
        root_layout.padding,
        Some(nana_ui::runtime::LengthSpec::Px(10.0))
    );
    assert_eq!(root_layout.opacity, Some(0.9));

    assert!(cx.resolve_assembly_path(root, "card").is_some());
    assert!(cx.resolve_assembly_path(root, "card/scroll").is_some());
    assert!(
        cx.resolve_assembly_path(root, "card/scroll/field")
            .is_some()
    );
    assert!(
        cx.resolve_assembly_path(root, "card/scroll/field/err")
            .is_some()
    );
    assert!(cx.resolve_assembly_path(root, "skel").is_some());
    assert!(cx.resolve_assembly_path(root, "gpu").is_some());
    assert!(cx.resolve_assembly_path(root, "meter").is_some());
    assert!(cx.resolve_assembly_path(root, "dlg").is_some());
}

#[test]
fn vue_sfc_mounts_path_text_and_sidebar_row_with_u16_depth() {
    use std::sync::Arc;

    use nana_ui::runtime::{PathText, SidebarRow};

    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let path = signal(Arc::<str>::from("/tmp/initial.rs"));
    let depth = signal(3u16);

    let root = cx
        .mount_view_root(document, move || test_views::authoring_parity(path, depth))
        .unwrap()
        .roots()[0];

    let static_path = cx
        .resolve_assembly_entity::<PathText>(root, "static-path")
        .unwrap();
    let dyn_path = cx
        .resolve_assembly_entity::<PathText>(root, "dyn-path")
        .unwrap();
    let static_row = cx
        .resolve_assembly_entity::<SidebarRow>(root, "static-row")
        .unwrap();
    let dyn_row = cx
        .resolve_assembly_entity::<SidebarRow>(root, "dyn-row")
        .unwrap();

    assert_eq!(
        cx.read(static_path, |p| p.value.as_ref().to_owned())
            .unwrap(),
        "/var/log/nana.log"
    );
    assert_eq!(
        cx.read(dyn_path, |p| p.value.as_ref().to_owned()).unwrap(),
        "/tmp/initial.rs"
    );
    assert_eq!(cx.read(static_row, |r| r.depth).unwrap(), 1);
    assert_eq!(cx.read(dyn_row, |r| r.depth).unwrap(), 3);

    path.set(Arc::from("/opt/reloaded.rs"));
    depth.set(6);
    cx.flush_reactive().unwrap();

    assert_eq!(
        cx.read(dyn_path, |p| p.value.as_ref().to_owned()).unwrap(),
        "/opt/reloaded.rs"
    );
    assert_eq!(cx.read(dyn_row, |r| r.depth).unwrap(), 6);
}
