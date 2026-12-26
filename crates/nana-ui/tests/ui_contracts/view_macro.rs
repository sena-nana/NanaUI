//! `view!` expands to the function API: a template and its hand-written
//! equivalent mount the same retained tree and update it the same way.
use nana_ui::runtime::view::__ext::*;
use nana_ui::runtime::view::{
    EachExt, IntoView, Signal, WhenExt, button, checkbox, column, each, row, signal, slider, text,
    text_input, when, widget,
};
use nana_ui::runtime::{
    AppContext, DocumentId, Entity, RangeChanged, StableNodeId, Stack, Text, view,
};

/// A mounted page's signals and its tree.
trait Probe {
    fn tree(&self) -> nana_ui::runtime::view::AnyView;
    fn poke(&self);
}

/// Every node under `root`: kind, text, children, in document order.
fn dump(cx: &AppContext, root: StableNodeId) -> String {
    fn walk(cx: &AppContext, id: StableNodeId, depth: usize, out: &mut String) {
        let node = cx.world().node(id).unwrap();
        out.push_str(&"  ".repeat(depth));
        out.push_str(&format!("{:?}", node.kind));
        if let Some(text) = cx.world().text(id) {
            out.push_str(&format!(" {text:?}"));
        }
        out.push('\n');
        for child in node.children.iter() {
            walk(cx, *child, depth + 1, out);
        }
    }
    let mut out = String::new();
    walk(cx, root, 0, &mut out);
    out
}

fn assert_same(template: &dyn Fn() -> Box<dyn Probe>, functions: &dyn Fn() -> Box<dyn Probe>) {
    let mut cx_t = AppContext::new();
    let mut cx_f = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let mut probes = Vec::new();
    let t = cx_t
        .mount_view_root(document, || {
            let probe = template();
            let tree = probe.tree();
            probes.push(probe);
            tree
        })
        .unwrap();
    let f = cx_f
        .mount_view_root(document, || {
            let probe = functions();
            let tree = probe.tree();
            probes.push(probe);
            tree
        })
        .unwrap();
    let before = dump(&cx_t, t.roots()[0]);
    assert_eq!(before, dump(&cx_f, f.roots()[0]));
    for probe in &probes {
        probe.poke();
    }
    cx_t.flush_reactive().unwrap();
    cx_f.flush_reactive().unwrap();
    let after = dump(&cx_t, t.roots()[0]);
    assert_eq!(after, dump(&cx_f, f.roots()[0]));
    assert_ne!(before, after, "poking changed something");
}

#[derive(Clone)]
struct Todo {
    id: u32,
    title: &'static str,
}

#[view::component]
fn todo_row(todo: Todo, done: bool) -> impl IntoView {
    row()
        .gap(4.0)
        .children((text(todo.title), checkbox("完成").checked(done)))
}

struct Page {
    count: Signal<u64>,
    loading: Signal<bool>,
    mode: Signal<u8>,
    todos: Signal<Vec<Todo>>,
    volume: Signal<f64>,
    shown: Signal<bool>,
    form: Form,
}

/// The three ways to write the page.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    Template,
    /// Function calls with tuple children.
    Tuple,
    /// Function calls in their block, data-first spelling.
    Block,
}

impl Page {
    fn new(form: Form) -> Self {
        Self {
            count: signal(0),
            loading: signal(true),
            mode: signal(0),
            todos: signal(vec![
                Todo {
                    id: 1, title: "一"
                },
                Todo {
                    id: 2, title: "二"
                },
            ]),
            volume: signal(0.5),
            shown: signal(true),
            form,
        }
    }
}

impl Probe for Page {
    fn tree(&self) -> nana_ui::runtime::view::AnyView {
        let Page {
            count,
            loading,
            mode,
            todos,
            volume,
            shown,
            ..
        } = *self;
        if self.form == Form::Block {
            return column()
                .gap(12)
                .with(|c| {
                    c.add(nana_ui::runtime::text!("计数 {count}"));
                    c.add(
                        button("加一")
                            .on_activate(move || count.update(|c| *c += 1))
                            .disabled(loading),
                    );
                    c.add(loading.then_show(|| text("加载中")).otherwise(move || {
                        (move || mode.get() == 1)
                            .then_show(|| text("模式一"))
                            .otherwise(|| text("完成"))
                    }));
                    c.add(
                        slider(0.0, 1.0, 0.05)
                            .label("音量")
                            .model(volume)
                            .on::<RangeChanged>(|_: &RangeChanged| {}),
                    );
                    c.add(
                        text_input()
                            .label("名字")
                            .placeholder("名字")
                            .visible(shown)
                            .key("name"),
                    );
                    c.add(todos.each(|t| t.id, |t| todo_row(t, false)));
                    c.add(widget(Stack::row(2.0)).with(|r| {
                        let first = "a";
                        r.add(text(first));
                        r.add(text(move || format!("b{}", count.get())));
                    }));
                    c.add(text("尾"));
                })
                .into_any();
        }
        if self.form == Form::Template {
            view! {
                <Column gap=12>
                    <Text>"计数 {count}"</Text>
                    <Button @activate={count.update(|c| *c += 1)} disabled={loading}>"加一"</Button>
                    <Text v-if={loading}>"加载中"</Text>
                    <Text v-else-if={mode.get() == 1}>"模式一"</Text>
                    <Text v-else>"完成"</Text>
                    <Slider min=0 max=1 step=0.05 label="音量" v-model={volume} on:RangeChanged={|_: &RangeChanged| {}} />
                    <TextInput label="名字" placeholder="名字" v-show={shown} key="name" />
                    <TodoRow v-for={t in todos} key={t.id} todo={t} done={false} />
                    <Widget of={Stack::row(2.0)}>
                        <Text>"a"</Text>
                        <Text>{format!("b{}", count.get())}</Text>
                    </Widget>
                    {text("尾")}
                </Column>
            }
            .into_any()
        } else {
            column()
                .gap(12.0)
                .children((
                    nana_ui::runtime::text!("计数 {count}"),
                    button("加一")
                        .on_activate(move || {
                            count.update(|c| *c += 1);
                        })
                        .disabled(loading),
                    when(loading, move || text("加载中")).otherwise(move || {
                        when(move || mode.get() == 1, move || text("模式一"))
                            .otherwise(move || text("完成"))
                    }),
                    slider(0.0, 1.0, 0.05)
                        .label("音量")
                        .model(volume)
                        .on::<RangeChanged>(|_: &RangeChanged| {}),
                    text_input()
                        .label("名字")
                        .placeholder("名字")
                        .visible(shown)
                        .key("name"),
                    each(todos, move |t: &Todo| t.id, move |t| todo_row(t, false)),
                    widget(Stack::row(2.0))
                        .children((text("a"), text(move || format!("b{}", count.get())))),
                    text("尾"),
                ))
                .into_any()
        }
    }

    fn poke(&self) {
        self.count.set(3);
        self.loading.set(false);
        self.mode.set(1);
        self.todos.update(|list| {
            list.reverse();
            list.push(Todo {
                id: 3, title: "三"
            });
        });
        self.volume.set(0.25);
        self.shown.set(false);
    }
}

#[test]
fn a_template_mounts_and_updates_exactly_like_its_function_calls() {
    assert_same(&|| Box::new(Page::new(Form::Template)), &|| {
        Box::new(Page::new(Form::Tuple))
    });
}

#[test]
fn the_block_spelling_mounts_and_updates_like_the_template() {
    assert_same(&|| Box::new(Page::new(Form::Template)), &|| {
        Box::new(Page::new(Form::Block))
    });
}

/// Named slots: `<template #name>` in a template is `.name(view)` in Rust.
struct Slots {
    checked: Signal<bool>,
    template: bool,
}

impl Probe for Slots {
    fn tree(&self) -> nana_ui::runtime::view::AnyView {
        use nana_ui::runtime::DesktopShell;
        use nana_ui::runtime::view::{settings_row, switch};
        /// A settings row a template can name by tag.
        mod rows {
            use nana_ui::runtime::SettingsRow;
            use nana_ui::runtime::view::{El, component};

            #[component]
            pub fn settings_row(label: &'static str) -> El<SettingsRow> {
                nana_ui::runtime::view::settings_row(label)
            }
        }
        let checked = self.checked;
        if self.template {
            return view! {
                <Widget of={DesktopShell::new().title("T")}>
                    <template #title-trailing>
                        <Row gap=6><Text>"搜索"</Text></Row>
                    </template>
                    <template #navigation><Text>"导航"</Text></template>
                    <template #primary>
                        <rows::SettingsRow label="高亮">
                            <template #control><Switch label="开关" checked={checked} /></template>
                        </rows::SettingsRow>
                    </template>
                </Widget>
            }
            .into_any();
        }
        widget(DesktopShell::new().title("T"))
            .title_trailing(row().gap(6).children(text("搜索")))
            .navigation(text("导航"))
            .primary(settings_row("高亮").control(switch("开关").checked(checked)))
            .into_any()
    }

    fn poke(&self) {
        self.checked.set(true);
    }
}

#[test]
fn named_slots_mount_like_their_methods() {
    let mut cx_t = AppContext::new();
    let mut cx_f = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let t = cx_t
        .mount_view_root(document, || {
            Slots {
                checked: signal(false),
                template: true,
            }
            .tree()
        })
        .unwrap();
    let f = cx_f
        .mount_view_root(document, || {
            Slots {
                checked: signal(false),
                template: false,
            }
            .tree()
        })
        .unwrap();
    let dump_t = dump(&cx_t, t.roots()[0]);
    assert_eq!(dump_t, dump(&cx_f, f.roots()[0]));
    for needle in ["搜索", "导航", "高亮"] {
        assert!(dump_t.contains(needle), "{needle}: {dump_t}");
    }
}

#[test]
fn more_than_twelve_children_nest_into_tuples() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let view = cx
        .mount_view_root(document, || {
            view! {
                <Column>
                    "1" "2" "3" "4" "5" "6" "7" "8" "9" "10" "11" "12" "13" "14"
                </Column>
            }
        })
        .unwrap();
    let texts: Vec<String> = cx
        .world()
        .node(view.roots()[0])
        .unwrap()
        .children
        .iter()
        .map(|id| {
            cx.read(Entity::<Text>::from_stable_id(*id), |t| t.value.clone())
                .unwrap()
        })
        .collect();
    assert_eq!(texts, (1..=14).map(|n| n.to_string()).collect::<Vec<_>>());
}

#[derive(Clone)]
struct Item {
    id: u32,
    title: String,
}

#[view::component]
fn item_row(item: Item, list: Signal<Vec<Item>>) -> impl IntoView {
    let id = item.id;
    view! {
        <Row gap=8>
            <Text>{item.title}</Text>
            <Button key="remove" @activate={list.update(|list| list.retain(|t| t.id != id))}>"删除"</Button>
        </Row>
    }
}

#[test]
fn a_template_page_adds_and_removes_rows_through_its_handlers() {
    use nana_ui::runtime::Button;

    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let state = std::cell::Cell::new(None);
    let view = cx
        .mount_view_root(document, || {
            let list: Signal<Vec<Item>> = signal(Vec::new());
            let next = signal(1u32);
            state.set(Some(list));
            let add = move || {
                let id = next.get_untracked();
                next.set(id + 1);
                list.update(|list| {
                    list.push(Item {
                        id,
                        title: format!("任务 {id}"),
                    })
                });
            };
            view! {
                <Column>
                    <Button key="add" @activate={add}>"添加"</Button>
                    <ItemRow v-for={item in list} key={item.id} item={item} list={list} />
                    <Text v-if={list.with(Vec::is_empty)}>"空"</Text>
                    <Text v-else>{format!("共 {} 项", list.with(Vec::len))}</Text>
                </Column>
            }
        })
        .unwrap();
    let root = view.roots()[0];
    let add = cx.resolve_assembly_entity::<Button>(root, "add").unwrap();
    let parts = |cx: &AppContext| cx.world().node(root).unwrap().children.to_vec();
    let text_of = |cx: &AppContext, id: StableNodeId| {
        cx.read(Entity::<Text>::from_stable_id(id), |t| t.value.clone())
            .unwrap()
    };
    let summary = |cx: &AppContext| text_of(cx, *parts(cx).last().unwrap());
    let rows_of = |cx: &AppContext| {
        let all = parts(cx);
        all[1..all.len() - 1].to_vec()
    };
    assert_eq!(summary(&cx), "空");
    cx.activate_button(add).unwrap();
    cx.activate_button(add).unwrap();
    cx.flush_reactive().unwrap();
    let rows = rows_of(&cx);
    assert_eq!(rows.len(), 2);
    assert_eq!(summary(&cx), "共 2 项");
    let first_title = cx.world().node(rows[0]).unwrap().children[0];
    assert_eq!(text_of(&cx, first_title), "任务 1");
    let remove = cx
        .resolve_assembly_entity::<Button>(rows[0], "remove")
        .unwrap();
    cx.activate_button(remove).unwrap();
    cx.flush_reactive().unwrap();
    let rows_after = rows_of(&cx);
    assert_eq!(rows_after, vec![rows[1]], "the other row kept its node");
    assert_eq!(summary(&cx), "共 1 项");
    assert_eq!(state.get().unwrap().with_untracked(Vec::len), 1);
}

#[test]
fn table_controls_take_their_attributes_in_templates() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let parent = cx.create_component(document, Stack::column(0.0)).unwrap();
    let flags = std::cell::Cell::new(None);
    let mounted = cx
        .mount_view(parent.stable_id(), || {
            let on = signal(true);
            let amount = signal(4.0f64);
            flags.set(Some(amount));
            view! {
                <Column gap=4>
                    <Switch v-model={on} key="switch">"通知"</Switch>
                    <NumberInput v-model={amount} label="数量" placeholder={"数量"} key="number" />
                    <Progress max=10 value={amount.get()} label="进度" key="progress" />
                    <Divider />
                </Column>
            }
        })
        .unwrap();
    let root = mounted.roots()[0];
    let amount = flags.get().unwrap();
    amount.set(6.0);
    cx.flush_reactive().unwrap();
    let progress = cx
        .resolve_assembly_entity::<nana_ui::runtime::Progress>(root, "progress")
        .unwrap();
    assert_eq!(
        cx.read(progress, |p| (p.value, p.max)).unwrap(),
        (6.0, 10.0)
    );
    let switch = cx
        .resolve_assembly_entity::<nana_ui::runtime::Switch>(root, "switch")
        .unwrap();
    assert_eq!(
        cx.read(switch, |s| (s.checked, s.label.clone())).unwrap(),
        (true, "通知".to_owned())
    );
}

#[test]
fn menus_tabs_and_value_rows_are_template_tags() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let parent = cx.create_component(document, Stack::column(0.0)).unwrap();
    let mounted = cx
        .mount_view(parent.stable_id(), || {
            let chosen = signal(std::sync::Arc::<str>::from("b"));
            view! {
                <Column>
                    <Widget of={nana_ui::runtime::ActionMenu::new().trigger("文件")} key="menu">
                        <ActionMenuItem danger=true accessible_name="删除这一项" key="delete">"删除"</ActionMenuItem>
                    </Widget>
                    <Tabs selected={chosen} key="tabs" />
                    <LabeledValue value="Live2D" key="row">"类型"</LabeledValue>
                </Column>
            }
        })
        .unwrap();
    let root = mounted.roots()[0];
    let menu = cx
        .resolve_assembly_entity::<nana_ui::runtime::ActionMenu>(root, "menu")
        .unwrap();
    assert_eq!(
        cx.read(menu, |m| m.popover.trigger.clone()).unwrap(),
        std::sync::Arc::<str>::from("文件")
    );
    let items = cx.world().node(menu.stable_id()).unwrap().children.to_vec();
    assert_eq!(items.len(), 1, "the item is the menu's child");
    let item = items[0];
    assert!(
        cx.read(
            Entity::<nana_ui::runtime::ActionMenuItem>::from_stable_id(item),
            |i| (i.danger, i.label.clone(), i.accessible_name.clone())
        )
        .unwrap()
            == (true, "删除".into(), "删除这一项".into())
    );
    let tabs = cx
        .resolve_assembly_entity::<nana_ui::runtime::Tabs>(root, "tabs")
        .unwrap();
    assert_eq!(
        cx.read(tabs, |t| t.selected.clone()).unwrap(),
        Some("b".into())
    );
    let row = cx
        .resolve_assembly_entity::<nana_ui::runtime::LabeledValue>(root, "row")
        .unwrap();
    assert_eq!(
        cx.read(row, |r| (r.label.clone(), r.value.clone()))
            .unwrap(),
        ("类型".into(), "Live2D".into())
    );
}

#[test]
fn v_virtual_in_a_template_mounts_a_virtual_list() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let parent = cx.create_component(document, Stack::column(0.0)).unwrap();
    let mounted = cx
        .mount_view(parent.stable_id(), || {
            let rows: Signal<Vec<u32>> = signal((0..10_000).collect());
            view! {
                <Text v-for={n in rows} key={*n} v-virtual={20}>"行 {n}"</Text>
            }
        })
        .unwrap();
    let scroll = mounted.roots()[0];
    assert!(
        cx.read(
            Entity::<nana_ui::runtime::ScrollView>::from_stable_id(scroll),
            |_| ()
        )
        .is_ok(),
        "the rows live in a ScrollView"
    );
}

#[test]
fn a_virtual_element_in_a_template_sizes_its_scroll_area() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let parent = cx.create_component(document, Stack::column(0.0)).unwrap();
    let mounted = cx
        .mount_view(parent.stable_id(), || {
            let rows: Signal<Vec<u32>> = signal((0..10_000).collect());
            view! {
                <Virtual row_height=20 height=200 measured>
                    <Text v-for={n in rows} key={*n}>"行 {n}"</Text>
                </Virtual>
            }
        })
        .unwrap();
    let scroll = mounted.roots()[0];
    cx.layout_document(
        document,
        nana_ui::runtime::LayoutViewport::new(320.0, 600.0),
    )
    .unwrap();
    assert_eq!(cx.world().layout_box(scroll).unwrap().height, 200.0);
}

#[test]
fn a_virtual_grid_in_a_template_scrolls_with_its_page() {
    use nana_ui::runtime::view::node_ref;
    use nana_ui::runtime::{ScrollAxes, ScrollView};
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let parent = cx.create_component(document, Stack::column(0.0)).unwrap();
    let mounted = cx
        .mount_view(parent.stable_id(), || {
            let rows: Signal<Vec<u32>> = signal((0..10_000).collect());
            let page = node_ref();
            let scroll = ScrollView::new(ScrollAxes::Vertical)
                .with_layout(|l| l.height = Some(nana_ui::runtime::LengthSpec::Px(200.0)));
            view! {
                <Widget of={scroll} ref={page}>
                    <Virtual row_height=40 within={page} grid=100 gap=10 overscan=0 key="rows">
                        <Text v-for={n in rows} key={*n}>"格 {n}"</Text>
                    </Virtual>
                </Widget>
            }
        })
        .unwrap();
    let page = mounted.roots()[0];
    for _ in 0..4 {
        cx.layout_document(
            document,
            nana_ui::runtime::LayoutViewport::new(320.0, 600.0),
        )
        .unwrap();
        cx.flush_reactive().unwrap();
    }
    let list = cx.resolve_assembly_path(page, "rows").unwrap();
    assert_eq!(cx.world().node(list).unwrap().parent, Some(page));
    let rows = cx.world().node(list).unwrap().children.len();
    // 50 px grid rows (40 and the gap) in the page's 200 px viewport.
    assert!((4..=5).contains(&rows), "{rows} grid rows built");
}

/// `list-ref` on `<Virtual>` hands the list's ref to the template's list.
#[test]
fn a_virtual_element_takes_a_list_ref() {
    use nana_ui::runtime::view::virtual_list_ref;
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let parent = cx.create_component(document, Stack::column(0.0)).unwrap();
    let rows = virtual_list_ref::<u32>();
    let list_ref = rows.clone();
    cx.mount_view(parent.stable_id(), move || {
        let items: Signal<Vec<u32>> = signal((0..1_000).collect());
        view! {
            <Virtual row_height=20 height=100 list_ref={list_ref.clone()}>
                <Text v-for={n in items} key={*n}>"行 {n}"</Text>
            </Virtual>
        }
    })
    .unwrap();
    for _ in 0..3 {
        cx.layout_document(
            document,
            nana_ui::runtime::LayoutViewport::new(320.0, 600.0),
        )
        .unwrap();
        cx.flush_reactive().unwrap();
    }
    assert_eq!(rows.item(&50).map(|item| item.offset), Some(1_000.0));
    assert!(rows.row(&0).is_some() && rows.row(&50).is_none());
}

/// `v-show` on `<Virtual>` shows and hides the list's scroll area.
#[test]
fn a_virtual_element_takes_v_show() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let parent = cx.create_component(document, Stack::column(0.0)).unwrap();
    let shown = std::cell::Cell::new(None);
    let mounted = cx
        .mount_view(parent.stable_id(), || {
            let items: Signal<Vec<u32>> = signal((0..100).collect());
            let visible = signal(true);
            shown.set(Some(visible));
            view! {
                <Virtual row_height=20 height=100 v-show={visible}>
                    <Text v-for={n in items} key={*n}>"行 {n}"</Text>
                </Virtual>
            }
        })
        .unwrap();
    let visible = shown.get().unwrap();
    let list = Entity::<nana_ui::runtime::ScrollView>::from_stable_id(mounted.roots()[0]);
    let hidden = |cx: &AppContext| cx.read(list, |scroll| scroll.style.layout.hidden).unwrap();
    assert!(!hidden(&cx));
    visible.set(false);
    cx.flush_reactive().unwrap();
    assert!(hidden(&cx));
}

#[test]
fn media_controls_and_theme_roles_bind_from_a_template() {
    use nana_ui::runtime::view::{Signal, signal};
    use nana_ui::runtime::{EmptyState, IconButton, Icons, SemanticColorRole, Thumbnail};
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let parent = cx.create_component(document, Stack::column(0.0)).unwrap();
    let state = std::cell::Cell::new(None);
    let mounted = cx
        .mount_view(parent.stable_id(), || {
            let cover: Signal<nana_ui::runtime::TextureSlotName> = signal("".into());
            let liked = signal(false);
            let likes = signal(0u32);
            state.set(Some((cover, liked, likes)));
            view! {
                <Column background={SemanticColorRole::Subtle} key="card">
                    <Thumbnail resource={cover} aspect=1.5 key="cover" />
                    <IconButton icon={Icons::Add} selected={liked} key="like"
                        @activate={likes.update(|n| *n += 1)}>"点赞"</IconButton>
                    <Text foreground={liked.get().then_some(SemanticColorRole::Accent)} key="count">
                        "{likes}"
                    </Text>
                    <EmptyState key="empty" message="稍后再试">
                        "加载失败"
                        <template #action><Button key="retry">"重试"</Button></template>
                    </EmptyState>
                </Column>
            }
        })
        .unwrap();
    let card = mounted.roots()[0];
    let at = |cx: &AppContext, path: &str| cx.resolve_assembly_path(card, path).unwrap();
    let (cover, liked, likes) = state.get().unwrap();

    cover.set("cover:1".into());
    liked.set(true);
    cx.flush_reactive().unwrap();
    let thumbnail = Entity::<Thumbnail>::from_stable_id(at(&cx, "cover"));
    assert_eq!(
        cx.read(thumbnail, |t| (t.resource.clone(), t.aspect))
            .unwrap(),
        ("cover:1".into(), 1.5)
    );
    let like = Entity::<IconButton>::from_stable_id(at(&cx, "like"));
    assert!(cx.read(like, |b| b.selected).unwrap());
    assert_eq!(
        cx.read(Entity::<Text>::from_stable_id(at(&cx, "count")), |t| t
            .style
            .foreground_role())
            .unwrap(),
        Some(SemanticColorRole::Accent)
    );
    assert_eq!(
        cx.read(Entity::<Stack>::from_stable_id(card), |s| {
            nana_ui::runtime::view::StyledComponent::node_style(s).background_role()
        })
        .unwrap(),
        Some(SemanticColorRole::Subtle)
    );

    cx.activate_node(like.stable_id()).unwrap();
    cx.flush_reactive().unwrap();
    assert_eq!(likes.get_untracked(), 1);

    let empty = Entity::<EmptyState>::from_stable_id(at(&cx, "empty"));
    let action = cx
        .read(empty, |e| e.action)
        .unwrap()
        .expect("the action slot");
    assert_eq!(
        cx.world().node(action).unwrap().parent,
        Some(empty.stable_id())
    );
    assert_eq!(
        cx.read(empty, |e| (e.title.clone(), e.message.clone()))
            .unwrap(),
        ("加载失败".into(), Some("稍后再试".into()))
    );
}

#[test]
fn rows_dialogs_and_the_transport_bar_place_their_slots() {
    use nana_ui::runtime::{Dialog, ListItem, MediaTransportBar};
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let parent = cx.create_component(document, Stack::column(0.0)).unwrap();
    let mounted = cx
        .mount_view(parent.stable_id(), || {
            view! {
                <Column>
                    <ListItem label="视频" key="row">
                        <template #leading><Text key="cover">"封面"</Text></template>
                        <template #content><Text key="title">"标题"</Text></template>
                        <template #trailing><Button key="more">"更多"</Button></template>
                    </ListItem>
                    <Widget of={Dialog::new("投币")} key="dialog">
                        <template #body><Text key="body">"投几枚？"</Text></template>
                        <template #footer><Button key="confirm">"确认"</Button></template>
                    </Widget>
                    <Widget of={MediaTransportBar::new()} key="bar">
                        <template #leading><Button key="next">"下一P"</Button></template>
                        <template #secondary><Text key="danmaku">"弹幕"</Text></template>
                        <template #settings>
                            <Column key="menu">
                                <Button key="theatre">"剧场"</Button>
                                <Button key="stop">"停止播放"</Button>
                            </Column>
                        </template>
                    </Widget>
                </Column>
            }
        })
        .unwrap();
    cx.flush_reactive().unwrap();
    let root = mounted.roots()[0];
    let world = |cx: &AppContext, id| cx.world().node(id).unwrap().clone();
    let named = |cx: &AppContext, path: &str| cx.resolve_assembly_path(root, path).unwrap();

    let row = Entity::<ListItem>::from_stable_id(named(&cx, "row"));
    let children = world(&cx, row.stable_id()).children;
    assert_eq!(children.len(), 3, "leading, content and trailing, in order");
    assert_eq!(cx.world().text(children[1]), Some("标题"));

    let dialog = named(&cx, "dialog");
    let placed = world(&cx, dialog).children;
    assert_eq!(placed.len(), 2, "body and footer");
    assert_eq!(cx.world().text(placed[0]), Some("投几枚？"));

    let bar = Entity::<MediaTransportBar>::from_stable_id(named(&cx, "bar"));
    let (leading, secondary) = cx
        .read(bar, |bar| {
            (bar.leading().unwrap(), bar.secondary().unwrap())
        })
        .unwrap();
    let next = world(&cx, leading.stable_id()).children;
    assert_eq!(next.len(), 1, "the application's control sits after play");
    let row = world(&cx, secondary.stable_id()).children;
    assert!(
        row.iter().any(|id| cx.world().text(*id) == Some("弹幕")),
        "the second row holds the application's content"
    );
    let settings = cx.read(bar, |bar| bar.settings().unwrap()).unwrap();
    let items = world(&cx, settings.stable_id()).children;
    assert_eq!(
        items.len(),
        1,
        "the settings menu holds the application's items"
    );
    assert_eq!(world(&cx, items[0]).children.len(), 2);
}

mod store_derive {
    use nana_ui::runtime::view::{Store, StoreList, StorePath, reactive_stats, store, text};
    use nana_ui::runtime::{
        AppContext, DocumentId, Entity, Stack, Text, TextChanged, TextInput, view,
    };

    #[derive(Clone, Store)]
    struct Todo {
        id: u64,
        title: String,
    }

    #[derive(Store)]
    struct App {
        todos: Vec<Todo>,
        heading: String,
    }

    #[test]
    fn derived_accessors_track_each_field() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let parent = cx
            .create_component(document, Stack::column(0.0))
            .unwrap()
            .stable_id();
        let app = std::cell::Cell::new(None);
        let _view = cx
            .mount_view(parent, || {
                let state = store(App {
                    todos: vec![
                        Todo {
                            id: 1,
                            title: "一".into(),
                        },
                        Todo {
                            id: 2,
                            title: "二".into(),
                        },
                    ],
                    heading: "标题".into(),
                });
                app.set(Some(state));
                state
                    .todos()
                    .keyed(|todo| todo.id)
                    .each(|todo| text(todo.title()))
            })
            .unwrap();
        let app = app.get().unwrap();

        let before = reactive_stats();
        app.heading().set("新标题".into());
        app.todos()
            .keyed(|todo| todo.id)
            .at(&2)
            .title()
            .set("贰".into());
        cx.flush_reactive().unwrap();
        let after = reactive_stats();
        assert_eq!(after.effects_run - before.effects_run, 1);
        let rows = cx.world().node(parent).unwrap().children.to_vec();
        assert_eq!(rows.len(), 2);
        let second: Entity<Text> = Entity::from_stable_id(rows[1]);
        assert_eq!(cx.read(second, |text| text.value.clone()).unwrap(), "贰");
        assert_eq!(app.heading().get_untracked(), "新标题");
        assert_eq!(app.todos().len(), 2);
    }

    #[test]
    fn v_model_takes_a_store_field() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let parent = cx
            .create_component(document, Stack::column(0.0))
            .unwrap()
            .stable_id();
        let app = std::cell::Cell::new(None);
        let view = cx
            .mount_view(parent, || {
                let state = store(App {
                    todos: Vec::new(),
                    heading: "标题".into(),
                });
                app.set(Some(state));
                view! { <TextInput label="标题" v-model={state.heading()} /> }
            })
            .unwrap();
        let app = app.get().unwrap();
        let input: Entity<TextInput> = Entity::from_stable_id(view.roots()[0]);
        assert_eq!(
            cx.read(input, |field| field.state.value.clone()).unwrap(),
            "标题"
        );

        cx.update_component(input, |field, cx| {
            field.state.replace_value("新标题");
            cx.emit(TextChanged {
                value: field.state.value.clone(),
                selection: field.state.selection,
            });
        })
        .unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(app.heading().get_untracked(), "新标题");
    }

    trait Label {
        fn label(&self) -> String;
    }

    impl Label for u32 {
        fn label(&self) -> String {
            format!("#{self}")
        }
    }

    /// Lifetimes, bounds inline and in a where clause, and a const
    /// parameter with a default.
    #[derive(Clone, Store)]
    struct Page<'a, T: Label + Clone, const N: usize = 2>
    where
        T: Default,
    {
        title: &'a str,
        items: Vec<T>,
        marks: [u8; N],
    }

    #[derive(Clone, Store)]
    enum Load<T> {
        Idle,
        Loading { progress: f32 },
        Ready(T),
        Failed { error: String, retries: u32 },
        Pair(u8, u16),
        Type(u8),
    }

    fn counter() -> (
        std::rc::Rc<std::cell::Cell<u32>>,
        std::rc::Rc<std::cell::Cell<u32>>,
    ) {
        let runs = std::rc::Rc::new(std::cell::Cell::new(0));
        (runs.clone(), runs)
    }

    #[test]
    fn generic_structs_keep_their_parameters() {
        let mut cx = AppContext::new();
        let page: Store<Page<'static, u32>> = store(Page {
            title: "页",
            items: vec![1, 2],
            marks: [0; 2],
        });
        let (runs, seen) = counter();
        let _watch = nana_ui::runtime::view::watch_effect(move || {
            page.items()
                .with(|items| items.iter().map(Label::label).count());
            seen.set(seen.get() + 1);
        });
        page.title().set("新页");
        page.marks().update(|marks| marks[1] = 7);
        cx.flush_reactive().unwrap();
        assert_eq!(
            runs.get(),
            1,
            "writes beside `items` leave its reader alone"
        );
        page.items().push(3);
        cx.flush_reactive().unwrap();
        assert_eq!(runs.get(), 2);
        assert_eq!(page.title().get_untracked(), "新页");
        assert_eq!(page.marks().get_untracked(), [0, 7]);

        let wide: Store<Page<'static, u32, 3>> = store(Page {
            title: "宽",
            items: Vec::new(),
            marks: [1; 3],
        });
        assert_eq!(wide.marks().get_untracked().len(), 3);
    }

    #[test]
    fn enum_variants_project_guarded_paths() {
        let mut cx = AppContext::new();
        let state: Store<Load<Todo>> = store(Load::Loading { progress: 0.0 });
        let (is_runs, seen) = counter();
        let _variant = nana_ui::runtime::view::watch_effect(move || {
            state.is_ready();
            state.is_loading();
            seen.set(seen.get() + 1);
        });
        let (progress_runs, seen) = counter();
        let _progress = nana_ui::runtime::view::watch_effect(move || {
            state.loading_progress().try_with(|progress| *progress);
            seen.set(seen.get() + 1);
        });
        assert!(state.is_loading() && !state.is_ready() && !state.is_idle());
        assert_eq!(state.loading_progress().try_with(|p| *p), Some(0.0));
        assert_eq!(state.ready().try_with(|todo| todo.id), None);

        // A write inside the variant reaches its readers, not the variant's.
        state.loading_progress().set(0.5);
        cx.flush_reactive().unwrap();
        assert_eq!((is_runs.get(), progress_runs.get()), (1, 2));
        assert_eq!(state.loading_progress().get_untracked(), 0.5);

        // Writing another variant's field does nothing.
        state.ready().set(Todo {
            id: 9,
            title: "九".into(),
        });
        state.failed_retries().update(|retries| *retries += 1);
        cx.flush_reactive().unwrap();
        assert_eq!((is_runs.get(), progress_runs.get()), (1, 2));
        assert!(state.is_loading());

        // Replacing the value may change the variant: both readers run.
        state.set(Load::Ready(Todo {
            id: 1,
            title: "一".into(),
        }));
        cx.flush_reactive().unwrap();
        assert_eq!((is_runs.get(), progress_runs.get()), (2, 3));
        assert!(state.is_ready());
        assert_eq!(state.loading_progress().try_with(|p| *p), None);
        assert_eq!(state.ready().title().get_untracked(), "一");

        // The payload's own accessors reach through the variant.
        state.ready().title().set("壹".into());
        cx.flush_reactive().unwrap();
        assert_eq!(
            is_runs.get(),
            2,
            "a write inside the payload keeps the variant"
        );
        assert_eq!(state.ready().title().get_untracked(), "壹");

        state.set(Load::Failed {
            error: "断开".into(),
            retries: 1,
        });
        state.failed_retries().update(|retries| *retries += 1);
        assert_eq!(state.failed_error().get_untracked(), "断开");
        assert_eq!(state.failed_retries().get_untracked(), 2);
        state.set(Load::Pair(1, 2));
        assert_eq!(
            (
                state.pair_0().get_untracked(),
                state.pair_1().get_untracked()
            ),
            (1, 2)
        );
        state.set(Load::Type(3));
        assert!(state.is_type());
        assert_eq!(state.r#type().get_untracked(), 3);
        state.set(Load::Idle);
        assert!(state.is_idle());
        assert_eq!(state.r#type().try_with(|t| *t), None);
    }
}

mod transition_block {
    use std::time::Duration;

    use nana_ui::runtime::view::signal;
    use nana_ui::runtime::{AppContext, DocumentId, Stack, view};

    #[test]
    fn a_transition_element_is_the_function_api_with_a_transition() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let parent = cx
            .create_component(document, Stack::column(0.0))
            .unwrap()
            .stable_id();
        cx.advance_animations(Duration::from_secs(1));
        let flag = std::cell::Cell::new(None);
        let view = cx
            .mount_view(parent, || {
                let open = signal(true);
                let items = signal(vec![1u32, 2]);
                flag.set(Some(open));
                view! {
                    <Column>
                        <Transition name="fade" duration=200>
                            <Text v-if={open}>"开"</Text>
                            <Text v-else>"关"</Text>
                        </Transition>
                        <TransitionGroup move=200>
                            <Text v-for={n in items} key={*n}>{n.to_string()}</Text>
                        </TransitionGroup>
                    </Column>
                }
            })
            .unwrap();
        let column = view.roots()[0];
        assert_eq!(cx.world().node(column).unwrap().children.len(), 3);
        flag.get().unwrap().set(false);
        cx.flush_reactive().unwrap();
        assert_eq!(
            cx.world().node(column).unwrap().children.len(),
            4,
            "the old branch leaves while the new one enters"
        );
        cx.advance_animations(Duration::from_secs(2));
        assert_eq!(cx.world().node(column).unwrap().children.len(), 3);
    }
}

mod suspense_block {
    use nana_ui::runtime::view::{poll_tasks, resource, text};
    use nana_ui::runtime::{AppContext, DocumentId, Stack, view};

    #[test]
    fn a_suspense_element_shows_content_once_it_resolves() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let parent = cx
            .create_component(document, Stack::column(0.0))
            .unwrap()
            .stable_id();
        let view = cx
            .mount_view(parent, || {
                view! {
                    <Suspense fallback={text("加载中")}>
                        {{
                            let data = resource(|| (), |()| std::future::ready(7u32));
                            text(move || format!("{:?}", data.get()))
                        }}
                    </Suspense>
                }
            })
            .unwrap();
        poll_tasks();
        cx.take_system_work();
        let root = view.roots()[0];
        let children = cx.world().node(root).unwrap().children.to_vec();
        assert_eq!(children.len(), 1, "resolved on the first poll");
    }
}

mod styles {
    use nana_ui::runtime::view::{IntoView, column, signal, text, widget};
    use nana_ui::runtime::{AppContext, DocumentId, LengthSpec, Stack, css, stylesheet, view};

    stylesheet! {
        mod panel_styles;
        .panel { padding: 6px; transition: opacity 150ms; }
        .panel.open { opacity: 0.5; }
        .title { flex-grow: 1; font-size: "1.5em"; }
    }

    /// The same sheet as a template's `<style>` and as `stylesheet!`, the
    /// same classes as attributes and as calls: the same layouts, before
    /// and after the conditional class turns on.
    #[test]
    fn a_stylesheet_styles_rust_elements_as_style_does_a_template() {
        let document = DocumentId::new(1).unwrap();
        let mount = |template: bool| {
            let mut cx = AppContext::new();
            let flag = std::cell::Cell::new(None);
            let view = cx
                .mount_view_root(document, || {
                    let open = signal(false);
                    flag.set(Some(open));
                    if template {
                        view! {
                            <style>
                                .panel { padding: 6px; transition: opacity 150ms; }
                                .panel.open { opacity: 0.5; }
                                .title { flex-grow: 1; font-size: "1.5em"; }
                            </style>
                            <Column class="panel" class:open={open}>
                                <Text class="title">"x"</Text>
                            </Column>
                        }
                        .into_any()
                    } else {
                        column()
                            .class(panel_styles::panel)
                            .class_when(panel_styles::open, open)
                            .children(text("x").class(panel_styles::title))
                            .into_any()
                    }
                })
                .unwrap();
            (cx, view, flag.get().unwrap())
        };
        let layouts = |cx: &AppContext, root| {
            let child = cx.world().node(root).unwrap().children[0];
            (layout_of(cx, root), layout_of(cx, child))
        };
        let (mut template, t, t_open) = mount(true);
        let (mut rust, r, r_open) = mount(false);
        let before = layouts(&template, t.roots()[0]);
        assert_eq!(before, layouts(&rust, r.roots()[0]));
        assert_eq!(before.0.padding, Some(LengthSpec::Px(6.0)));
        assert_eq!(before.1.flex_grow, Some(1.0));
        t_open.set(true);
        r_open.set(true);
        template.flush_reactive().unwrap();
        rust.flush_reactive().unwrap();
        let after = layouts(&template, t.roots()[0]);
        assert_eq!(after, layouts(&rust, r.roots()[0]));
        assert_eq!(after.0.opacity, Some(0.5));
    }

    fn layout_of(cx: &AppContext, id: nana_ui::runtime::StableNodeId) -> nana_ui_core::LayoutStyle {
        (*cx.world().node_style(id).unwrap().layout).clone()
    }

    #[test]
    fn a_template_style_and_css_compile_at_build_time() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let parent = cx
            .create_component(document, Stack::column(0.0))
            .unwrap()
            .stable_id();
        let flag = std::cell::Cell::new(None);
        let view = cx
            .mount_view(parent, || {
                let open = signal(false);
                flag.set(Some(open));
                view! {
                    <style>
                        .panel { padding: 6px; }
                        .panel.open { opacity: 0.5; }
                    </style>
                    <Column class="panel" class:open={open}>
                        {widget(Stack::row(0.0)).css(css! { margin: 3px; opacity: 0.25 }).into_any()}
                        <Text>"x"</Text>
                    </Column>
                }
            })
            .unwrap();
        let panel = view.roots()[0];
        assert_eq!(layout_of(&cx, panel).padding, Some(LengthSpec::Px(6.0)));
        assert_eq!(layout_of(&cx, panel).opacity, None);
        flag.get().unwrap().set(true);
        cx.flush_reactive().unwrap();
        assert_eq!(layout_of(&cx, panel).opacity, Some(0.5));
        let inline = cx.world().node(panel).unwrap().children[0];
        assert_eq!(layout_of(&cx, inline).margin, Some(LengthSpec::Px(3.0)));
        assert_eq!(layout_of(&cx, inline).opacity, Some(0.25));
        let _ = text("");
    }

    stylesheet! {
        mod reset_styles;
        .reset { align-items: flex-start; height: auto; width: 50%; }
    }

    /// A declaration writing the value the default layout has still
    /// writes it: a row is built centered and a column hugs its content,
    /// and a class resets both. A length of another kind replaces the
    /// built one whole.
    #[test]
    fn a_class_writes_a_default_value_over_what_the_element_was_built_with() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let view = cx
            .mount_view_root(document, || {
                (
                    widget(Stack::row(0.0).width(LengthSpec::Px(100.0))).class(reset_styles::reset),
                    column().class(reset_styles::reset),
                )
            })
            .unwrap();
        let (row, column) = (view.roots()[0], view.roots()[1]);
        let row = layout_of(&cx, row);
        assert_eq!(row.align_items, nana_ui_core::AlignSpec::Start);
        assert_eq!(row.width, Some(LengthSpec::Percent(50.0)));
        let column = layout_of(&cx, column);
        assert_eq!(column.align_items, nana_ui_core::AlignSpec::Start);
        assert_eq!(column.height, Some(LengthSpec::Auto));
    }

    stylesheet! {
        mod block_styles;
        .strip { flex-direction: row; gap: 4px; width: auto; }
        .quiet { opacity: 0.5; }
    }

    /// `class` on `<Block>` (and on the other blocks) styles the container
    /// the list or the chain is built in, as `.class` on `each` / `when` /
    /// `each_virtual` does; the rows and branches keep theirs.
    #[test]
    fn a_block_class_styles_the_container_of_a_list_or_a_chain() {
        use nana_ui::runtime::view::{each, each_virtual, when};
        let document = DocumentId::new(1).unwrap();
        let mount = |template: bool| {
            let mut cx = AppContext::new();
            let flag = std::cell::Cell::new(None);
            let view = cx
                .mount_view_root(document, || {
                    let items = signal(vec![1u32, 2, 3]);
                    let open = signal(true);
                    flag.set(Some(open));
                    if template {
                        view! {
                            <style>
                                .strip { flex-direction: row; gap: 4px; width: auto; }
                                .quiet { opacity: 0.5; }
                            </style>
                            <Block class="strip">
                                <Text v-for={n in items} key={*n} class="quiet">{n.to_string()}</Text>
                            </Block>
                            <Block class="strip" class:quiet={open}>
                                <Text v-if={open}>"开"</Text>
                                <Text v-else>"关"</Text>
                            </Block>
                            <Virtual row_height=20 height=100 class="quiet">
                                <Text v-for={n in items} key={*n}>{n.to_string()}</Text>
                            </Virtual>
                        }
                        .into_any()
                    } else {
                        (
                            each(items, |n| *n, |n| text(n.to_string()).class(block_styles::quiet))
                                .class(block_styles::strip),
                            when(open, || text("开"))
                                .otherwise(|| text("关"))
                                .class(block_styles::strip)
                                .class_when(block_styles::quiet, open),
                            each_virtual(items, |n| *n, 20.0, |n| text(n.to_string()))
                                .height(100.0)
                                .class(block_styles::quiet),
                        )
                            .into_any()
                    }
                })
                .unwrap();
            (cx, view, flag.get().unwrap())
        };
        let (mut template, t, t_open) = mount(true);
        let (mut rust, r, r_open) = mount(false);
        let layouts = |cx: &AppContext, roots: &[nana_ui::runtime::StableNodeId]| {
            roots
                .iter()
                .map(|root| {
                    let rows = cx.world().node(*root).unwrap().children.to_vec();
                    (
                        layout_of(cx, *root),
                        rows.iter()
                            .map(|row| layout_of(cx, *row))
                            .collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let before = layouts(&template, t.roots());
        assert_eq!(before, layouts(&rust, r.roots()));
        let (list, rows) = &before[0];
        assert_eq!(list.direction, Some(nana_ui_core::FlexDirection::Row));
        assert_eq!(list.gap, Some(LengthSpec::Px(4.0)));
        assert_eq!(list.width, Some(LengthSpec::Auto));
        assert!(rows.iter().all(|row| row.opacity == Some(0.5)), "{rows:?}");
        assert_eq!(before[1].0.opacity, Some(0.5));
        assert_eq!(
            before[1].1[0].opacity, None,
            "the branch keeps its own style"
        );
        assert_eq!(
            before[2].0.opacity,
            Some(0.5),
            "the virtual list's scroll area"
        );
        assert_eq!(before[2].0.height, Some(LengthSpec::Px(100.0)));
        t_open.set(false);
        r_open.set(false);
        template.flush_reactive().unwrap();
        rust.flush_reactive().unwrap();
        let after = layouts(&template, t.roots());
        assert_eq!(after, layouts(&rust, r.roots()));
        assert_eq!(after[1].0.opacity, None);
        assert_eq!(after[1].0.direction, Some(nana_ui_core::FlexDirection::Row));
    }

    stylesheet! {
        mod teleport_styles;
        .fill { height: 100%; flex-grow: 1; }
    }

    /// `class` on `<Teleport>` and `.class` / `.css` on `teleport` style the
    /// anchor its content is built in, which it stays in without a target.
    #[test]
    fn a_teleport_class_styles_its_anchor() {
        use nana_ui::runtime::view::{node_ref, teleport};
        let document = DocumentId::new(1).unwrap();
        let mount = |spelling: u8| {
            let mut cx = AppContext::new();
            let view = cx
                .mount_view_root(document, || {
                    let nowhere = node_ref();
                    match spelling {
                        0 => view! {
                            <style>.fill { height: 100%; flex-grow: 1; }</style>
                            <Teleport to={nowhere} class="fill"><Text>"浮层"</Text></Teleport>
                        }
                        .into_any(),
                        1 => teleport(nowhere, text("浮层"))
                            .class(teleport_styles::fill)
                            .into_any(),
                        _ => teleport(nowhere, text("浮层"))
                            .css(css! { height: 100%; flex-grow: 1; })
                            .into_any(),
                    }
                })
                .unwrap();
            (cx, view)
        };
        let anchors = (0..3)
            .map(|spelling| {
                let (cx, view) = mount(spelling);
                let anchor = view.roots()[0];
                assert_eq!(cx.world().node(anchor).unwrap().children.len(), 1);
                layout_of(&cx, anchor)
            })
            .collect::<Vec<_>>();
        assert_eq!(anchors[0], anchors[1]);
        assert_eq!(anchors[0].height, Some(LengthSpec::Fill));
        assert_eq!(anchors[0].flex_grow, Some(1.0));
        assert_eq!(anchors[2].height, Some(LengthSpec::Fill));
        assert_eq!(anchors[2].flex_grow, Some(1.0));
    }

    /// A callout's row takes `.css` like an element: centring it puts a
    /// one-line note level with a taller button. A `.visible` joins the
    /// callout's own rule (hidden while its text is empty).
    #[test]
    fn a_callout_row_takes_css_and_visible() {
        use nana_ui::runtime::Icons;
        use nana_ui::runtime::view::{button, callout};
        use nana_ui_core::{AlignSpec, StatusTone};
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let shown = std::cell::Cell::new(None);
        let view = cx
            .mount_view_root(document, || {
                let open = signal(true);
                let note = signal(String::from("未开启"));
                shown.set(Some((open, note)));
                column().children((
                    callout(Icons::Add, StatusTone::Warning, note)
                        .trailing(button("帮我开启"))
                        .css(css! { align-items: center; })
                        .visible(open),
                    callout(Icons::Add, StatusTone::Warning, "默认").trailing(button("打开")),
                ))
            })
            .unwrap();
        let (open, note) = shown.get().unwrap();
        let rows = cx.world().node(view.roots()[0]).unwrap().children.clone();
        let (centred, plain) = (rows[0], rows[1]);
        assert_eq!(layout_of(&cx, centred).align_items, AlignSpec::Center);
        assert_eq!(layout_of(&cx, plain).align_items, AlignSpec::Start);
        assert!(!layout_of(&cx, centred).hidden);
        open.set(false);
        cx.flush_reactive().unwrap();
        assert!(layout_of(&cx, centred).hidden, "its own .visible hides it");
        open.set(true);
        note.set(String::new());
        cx.flush_reactive().unwrap();
        assert!(layout_of(&cx, centred).hidden, "empty text still hides it");
        note.set("又有了".into());
        cx.flush_reactive().unwrap();
        assert!(!layout_of(&cx, centred).hidden);
        assert_eq!(layout_of(&cx, centred).align_items, AlignSpec::Center);
    }

    /// A heading line, its tools and a settings group style their own
    /// container from `.css` and `.visible`, over the layout they build.
    #[test]
    fn heading_rows_tools_and_settings_groups_take_css_and_visible() {
        use nana_ui::runtime::view::{group_row, heading_row, heading_tools, settings_group};
        use nana_ui_core::AlignSpec;
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let shown = std::cell::Cell::new(None);
        let view = cx
            .mount_view_root(document, || {
                let open = signal(true);
                shown.set(Some(open));
                column().children((
                    heading_row(
                        text("标题"),
                        heading_tools(text("工具")).css(css! { align-items: flex-end; }),
                    )
                    .css(css! { align-items: flex-start; }),
                    settings_group(Some("分组".into()), vec![group_row(text("一行"))])
                        .css(css! { align-items: center; })
                        .visible(open),
                    heading_row(text("默认"), heading_tools(text("工具"))),
                ))
            })
            .unwrap();
        let open = shown.get().unwrap();
        let roots = cx.world().node(view.roots()[0]).unwrap().children.clone();
        let (heading, group, plain) = (roots[0], roots[1], roots[2]);
        let tools = cx.world().node(heading).unwrap().children[1];
        assert_eq!(layout_of(&cx, heading).align_items, AlignSpec::Start);
        assert_eq!(layout_of(&cx, tools).align_items, AlignSpec::End);
        assert_eq!(layout_of(&cx, group).align_items, AlignSpec::Center);
        assert_eq!(layout_of(&cx, plain).align_items, AlignSpec::Center);
        let plain_tools = cx.world().node(plain).unwrap().children[1];
        assert_eq!(layout_of(&cx, plain_tools).align_items, AlignSpec::Center);
        assert!(!layout_of(&cx, group).hidden);
        open.set(false);
        cx.flush_reactive().unwrap();
        assert!(layout_of(&cx, group).hidden);
    }

    /// The space in `.panel .open` is a descendant combinator (matching an
    /// `.open` descendant of `.panel`, not `<Column class="panel" class:open={open}>`);
    /// without the space, `.panel.open` matches `<Column>` itself.
    #[test]
    fn style_tokens_keep_the_space_between_selectors() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let parent = cx
            .create_component(document, Stack::column(0.0))
            .unwrap()
            .stable_id();
        let flag = std::cell::Cell::new(None);
        let view = cx
            .mount_view(parent, || {
                let open = signal(false);
                flag.set(Some(open));
                view! {
                    <style>
                        .panel .open { opacity: 0.5; }
                        .panel.open { padding: "2px"; }
                    </style>
                    <Column class="panel" class:open={open}>
                        <Text>"x"</Text>
                    </Column>
                }
            })
            .unwrap();
        let panel = view.roots()[0];
        flag.get().unwrap().set(true);
        cx.flush_reactive().unwrap();
        assert_eq!(layout_of(&cx, panel).padding, Some(LengthSpec::Px(2.0)));
        assert_eq!(layout_of(&cx, panel).opacity, None);
    }

    stylesheet! {
        mod card_styles;
        .card { container-type: inline-size; container-name: card; width: 400px; height: 300px; }
        .card.narrow { width: 280px; }
        .row { height: 20px; background: red; }
        @container card (max-width: 300px) { .row { background: blue; height: 40px; } }
    }

    /// One product frame, run until the tree settles: work drained, styles
    /// resolved, the document laid out. A container a layout resizes reads
    /// its rules at the end of that commit; the bucket that changes is the
    /// next round's style and layout. The frame bounds that (a rule does not
    /// return to a bucket it left in the same frame), as a host's does.
    fn frames(cx: &mut AppContext, document: DocumentId) {
        let viewport = nana_ui::runtime::LayoutViewport::new(800.0, 600.0);
        cx.begin_frame_profile();
        for _ in 0..6 {
            let work = cx.take_system_work();
            cx.resolve_styles(&work.style).unwrap();
            cx.layout_document(document, viewport).unwrap();
        }
        cx.finish_frame_profile();
    }

    /// `@container card (max-width: 300px)` in a template's `<style>` and in
    /// `stylesheet!`: the row under a card 400 px wide keeps its own style;
    /// once the card is 280 px wide the row takes the container rule's
    /// background and height, and gives them back at 400. Both spellings
    /// give the row the same responsive rule.
    #[test]
    fn a_container_rule_follows_its_container_across_the_breakpoint() {
        let document = DocumentId::new(1).unwrap();
        let red = [1.0, 0.0, 0.0, 1.0];
        let blue = [0.0, 0.0, 1.0, 1.0];
        let mut rules = Vec::new();
        for template in [true, false] {
            let mut cx = AppContext::new();
            let flag = std::cell::Cell::new(None);
            let view = cx
                .mount_view_root(document, || {
                    let narrow = signal(false);
                    flag.set(Some(narrow));
                    if template {
                        view! {
                            <style>
                                .card { container-type: inline-size; container-name: card; width: 400px; height: 300px; }
                                .card.narrow { width: 280px; }
                                .row { height: 20px; background: red; }
                                @container card (max-width: 300px) { .row { background: blue; height: 40px; } }
                            </style>
                            <Column class="card" class:narrow={narrow}>
                                <Column class="row" />
                            </Column>
                        }
                        .into_any()
                    } else {
                        column()
                            .class(card_styles::card)
                            .class_when(card_styles::narrow, narrow)
                            .children(column().class(card_styles::row))
                            .into_any()
                    }
                })
                .unwrap();
            let card = view.roots()[0];
            let row = cx.world().node(card).unwrap().children[0];
            let shown = |cx: &AppContext| {
                (
                    cx.world().layout_box(row).unwrap().height,
                    cx.world().computed_style(row).unwrap().background,
                )
            };
            rules.push(cx.world().responsive_rule(row).cloned().expect("a rule"));
            assert_eq!(
                layout_of(&cx, card).container.container_type,
                nana_ui_core::ContainerType::InlineSize
            );
            frames(&mut cx, document);
            assert_eq!(shown(&cx), (20.0, Some(red)), "400 px wide");
            flag.get().unwrap().set(true);
            frames(&mut cx, document);
            assert_eq!(cx.world().layout_box(card).unwrap().width, 280.0);
            assert_eq!(shown(&cx), (40.0, Some(blue)), "280 px wide");
            assert_eq!(
                layout_of(&cx, row).height,
                Some(LengthSpec::Px(20.0)),
                "the authored style stays"
            );
            flag.get().unwrap().set(false);
            frames(&mut cx, document);
            assert_eq!(shown(&cx), (20.0, Some(red)), "back at 400 px");
        }
        assert_eq!(*rules[0], *rules[1], "a template and a stylesheet! agree");
    }

    stylesheet! {
        mod dynamic_theme_styles;
        :root { --card-bg: #102030; }
        :root[data-theme="dark"] { --card-bg: #aabbcc; }
        .surface { background: var(--nana-surface); color: accent; }
        .mixed { background: light-dark(#ffffff, #112233); border-color: color-mix(in srgb, var(--nana-accent) 50%, var(--nana-surface)); border-width: 1px; }
        .mixed.open { opacity: 0.9; }
        .var-card { background: var(--card-bg); }
    }

    #[test]
    fn dynamic_theme_colors_update_on_theme_switch_and_theme_scope() {
        use nana_ui_core::{
            ColorOverrides, PaintColor, SemanticColor, SemanticColorRole, StyleModelRef,
            ThemeAppearance,
        };
        let override_bg = SemanticColor {
            r: 0.25,
            g: 0.5,
            b: 0.75,
            a: 1.0,
        };
        let document = DocumentId::new(1).unwrap();
        for use_template in [true, false] {
            let mut cx = AppContext::new();
            cx.set_preset_theme(ThemeAppearance::Light).unwrap();
            let flag = std::cell::Cell::new(None);
            let mounted = cx
                .mount_view_root(document, || {
                    let open = signal(false);
                    flag.set(Some(open));
                    let overrides = ColorOverrides::new().with(SemanticColorRole::Surface, override_bg);
                    if use_template {
                        column()
                            .children((
                                view! {
                                    <style>
                                        :root { --card-bg: #102030; }
                                        :root[data-theme="dark"] { --card-bg: #aabbcc; }
                                        .surface { background: var(--nana-surface); color: accent; }
                                        .mixed { background: light-dark(#ffffff, #112233); border-color: color-mix(in srgb, var(--nana-accent) 50%, var(--nana-surface)); border-width: 1px; }
                                        .mixed.open { opacity: 0.9; }
                                        .var-card { background: var(--card-bg); }
                                    </style>
                                    <Column>
                                        <Column class="surface"><Text>"a"</Text></Column>
                                        <Column class="mixed" class:open={open} />
                                        <Column class="var-card" />
                                    </Column>
                                }
                                .into_any(),
                                column()
                                    .theme_colors(overrides)
                                    .children(view! {
                                        <style>
                                            .scoped { background: var(--nana-surface); }
                                        </style>
                                        <Column class="scoped" />
                                    })
                                    .into_any(),
                            ))
                            .into_any()
                    } else {
                        column()
                            .children((
                                column()
                                    .children((
                                        column().class(dynamic_theme_styles::surface).children(text("a")),
                                        column().class(dynamic_theme_styles::mixed).class_when(dynamic_theme_styles::open, open),
                                        column().class(dynamic_theme_styles::var_card),
                                    ))
                                    .into_any(),
                                column()
                                    .theme_colors(overrides)
                                    .children(column().class(dynamic_theme_styles::surface))
                                    .into_any(),
                            ))
                            .into_any()
                    }
                })
                .unwrap();

            frames(&mut cx, document);
            let root = mounted.roots()[0];
            let wrapper_a = cx.world().node(root).unwrap().children[0];
            let a_children = cx.world().node(wrapper_a).unwrap().children.clone();
            let (surface_node, mixed_node, var_node) =
                (a_children[0], a_children[1], a_children[2]);
            let scoped_wrap = cx.world().node(root).unwrap().children[1];
            let scoped_node = cx.world().node(scoped_wrap).unwrap().children[0];

            let light_model = StyleModelRef::new(ThemeAppearance::Light);
            let dark_model = StyleModelRef::new(ThemeAppearance::Dark);
            let light_surface = light_model
                .color(SemanticColorRole::Surface)
                .as_rgba_array();
            let dark_surface = dark_model.color(SemanticColorRole::Surface).as_rgba_array();
            let light_accent = light_model.color(SemanticColorRole::Accent).as_rgba_array();
            let dark_accent = dark_model.color(SemanticColorRole::Accent).as_rgba_array();
            let light_mix = PaintColor::ThemeMix(nana_ui_core::SemanticColorMix::new(
                SemanticColorRole::Accent,
                SemanticColorRole::Surface,
                0.5,
            ))
            .resolve_srgb(light_model);
            let dark_mix = PaintColor::ThemeMix(nana_ui_core::SemanticColorMix::new(
                SemanticColorRole::Accent,
                SemanticColorRole::Surface,
                0.5,
            ))
            .resolve_srgb(dark_model);

            let approx = |actual: Option<[f32; 4]>, expected: [f32; 4], label: &str| {
                let actual = actual.unwrap_or_else(|| panic!("{label}: missing color"));
                for i in 0..4 {
                    assert!(
                        (actual[i] - expected[i]).abs() < 1e-3,
                        "{label}[{i}]: got {actual:?}, expected {expected:?}"
                    );
                }
            };

            approx(
                cx.world().computed_style(surface_node).unwrap().background,
                light_surface,
                "light surface",
            );
            approx(
                cx.world()
                    .computed_style(surface_node)
                    .unwrap()
                    .inherited
                    .color,
                light_accent,
                "light accent text",
            );
            approx(
                cx.world().computed_style(mixed_node).unwrap().background,
                [1.0, 1.0, 1.0, 1.0],
                "light light-dark",
            );
            approx(
                cx.world().computed_style(mixed_node).unwrap().border_color,
                light_mix,
                "light color-mix",
            );
            approx(
                cx.world().computed_style(scoped_node).unwrap().background,
                override_bg.as_rgba_array(),
                "ThemeScope override",
            );
            let extracted_light = cx.world().extract_document(document);
            let ex_surface = extracted_light
                .iter()
                .find(|n| n.id == surface_node)
                .unwrap();
            let ex_var = extracted_light.iter().find(|n| n.id == var_node).unwrap();
            let ex_scoped = extracted_light
                .iter()
                .find(|n| n.id == scoped_node)
                .unwrap();
            approx(
                ex_surface.style.background,
                light_surface,
                "extracted light surface",
            );
            approx(
                ex_var.style.background,
                [
                    0x10 as f32 / 255.0,
                    0x20 as f32 / 255.0,
                    0x30 as f32 / 255.0,
                    1.0,
                ],
                "extracted light :root var",
            );
            approx(
                ex_scoped.style.background,
                override_bg.as_rgba_array(),
                "extracted ThemeScope",
            );

            // Palette-only `set_preset_theme(Dark)` updates extracted scene styles immediately without re-running style resolution.
            cx.set_preset_theme(ThemeAppearance::Dark).unwrap();
            let extracted_dark = cx.world().extract_document(document);
            let ex_surface_dark = extracted_dark
                .iter()
                .find(|n| n.id == surface_node)
                .unwrap();
            let ex_mixed_dark = extracted_dark.iter().find(|n| n.id == mixed_node).unwrap();
            let ex_var_dark = extracted_dark.iter().find(|n| n.id == var_node).unwrap();
            approx(
                ex_surface_dark.style.background,
                dark_surface,
                "extracted dark surface",
            );
            approx(
                ex_surface_dark.style.inherited.color,
                dark_accent,
                "extracted dark accent",
            );
            approx(
                ex_mixed_dark.style.background,
                [
                    0x11 as f32 / 255.0,
                    0x22 as f32 / 255.0,
                    0x33 as f32 / 255.0,
                    1.0,
                ],
                "extracted dark light-dark",
            );
            approx(
                ex_mixed_dark.style.border_color,
                dark_mix,
                "extracted dark color-mix",
            );
            approx(
                ex_var_dark.style.background,
                [
                    0xaa as f32 / 255.0,
                    0xbb as f32 / 255.0,
                    0xcc as f32 / 255.0,
                    1.0,
                ],
                "extracted dark :root var",
            );

            // A style resolution pass while Dark is active also updates stored `ComputedStyle`.
            flag.get().unwrap().set(true);
            cx.flush_reactive().unwrap();
            frames(&mut cx, document);
            approx(
                cx.world().computed_style(mixed_node).unwrap().background,
                [
                    0x11 as f32 / 255.0,
                    0x22 as f32 / 255.0,
                    0x33 as f32 / 255.0,
                    1.0,
                ],
                "dark light-dark",
            );
            approx(
                cx.world().computed_style(mixed_node).unwrap().border_color,
                dark_mix,
                "dark color-mix",
            );

            cx.set_preset_theme(ThemeAppearance::Light).unwrap();
            let extracted_restored = cx.world().extract_document(document);
            let ex_restored = extracted_restored
                .iter()
                .find(|n| n.id == surface_node)
                .unwrap();
            approx(
                ex_restored.style.background,
                light_surface,
                "restored light surface",
            );
        }
    }

    stylesheet! {
        mod layering_styles;
        .box_a { align-items: flex-start; padding: 8px; opacity: 0.5; width: 120px; }
        .box_a.active { padding: 14px; opacity: 0.9; width: 240px; height: 48px; }
        .box_a:hover { opacity: 0.85; width: 260px; height: 64px; }
    }

    #[test]
    fn four_layer_css_builder_and_reactive_precedence_survives_class_when_and_hover() {
        use nana_ui::runtime::view::row;
        use nana_ui_core::{AlignSpec, PaintTransform};
        use std::time::Duration;

        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let active = signal(false);
        let op_sig = signal(0.35_f32);
        let tx = PaintTransform {
            e: 8.0,
            f: -6.0,
            ..PaintTransform::IDENTITY
        };
        let tx_sig = signal(Some(tx));
        let width_sig = signal(Some(LengthSpec::Px(320.0)));

        let mounted = cx
            .mount_view_root(document, move || {
                column().children((
                    row()
                        .css(css! { padding: 20px; })
                        .class(layering_styles::box_a),
                    row()
                        .class(layering_styles::box_a)
                        .css(css! { padding: 20px; }),
                    row().padding(20.0).class(layering_styles::box_a),
                    row()
                        .hittable()
                        .padding(20.0)
                        .class(layering_styles::box_a)
                        .class_when(layering_styles::active, active)
                        .paint_opacity(op_sig)
                        .transform(tx_sig)
                        .width(width_sig),
                    column().css(css! {
                        backface-visibility: hidden;
                        dominant-baseline: central;
                        hyphens: auto;
                    }),
                ))
            })
            .unwrap();
        let kids = cx
            .world()
            .node(mounted.roots()[0])
            .unwrap()
            .children
            .clone();
        let (css_before, class_before, static_pad, reactive_node, patch_reexports) =
            (kids[0], kids[1], kids[2], kids[3], kids[4]);

        // Both `.css().class()` and `.class().css()` let `.css()` win on padding
        // while inheriting non-overlapping `.class()` opacity and overriding row() defaults.
        for id in [css_before, class_before, static_pad] {
            let layout = layout_of(&cx, id);
            assert_eq!(layout.padding, Some(LengthSpec::Px(20.0)));
            assert_eq!(layout.opacity, Some(0.5));
            assert_eq!(layout.align_items, AlignSpec::Start);
        }

        // `__patch` re-exports compile and apply for backface-visibility, dominant-baseline, hyphens.
        let reexport_layout = layout_of(&cx, patch_reexports);
        assert_eq!(
            reexport_layout.transforms.backface_visibility,
            nana_ui_core::BackfaceVisibility::Hidden
        );
        assert_eq!(
            reexport_layout.text_ext.dominant_baseline,
            Some(nana_ui_core::DominantBaselineSpec::Central)
        );
        assert_eq!(
            reexport_layout.text_ext.hyphens,
            Some(nana_ui_core::HyphensSpec::Auto)
        );

        frames(&mut cx, document);
        cx.rebuild_hit_test(document);

        let assert_layer3_intact = |cx: &AppContext, expected_height: Option<LengthSpec>| {
            let layout = layout_of(cx, reactive_node);
            assert_eq!(layout.padding, Some(LengthSpec::Px(20.0)));
            assert_eq!(layout.opacity, Some(0.35));
            assert_eq!(layout.transforms.transform, Some(tx));
            assert_eq!(layout.width, Some(LengthSpec::Px(320.0)));
            assert_eq!(layout.height, expected_height);
        };
        assert_layer3_intact(&cx, None);

        // Toggle `.class_when()` -> non-overlapping height updates; Layer 2 & 3 stay intact!
        active.set(true);
        cx.flush_reactive().unwrap();
        assert_layer3_intact(&cx, Some(LengthSpec::Px(48.0)));

        // Trigger `:hover` -> non-overlapping height updates; Layer 2 & 3 stay intact!
        cx.set_pointer_hover_at(document, 1, Some(reactive_node), Duration::from_millis(10))
            .unwrap();
        cx.flush_reactive().unwrap();
        assert_layer3_intact(&cx, Some(LengthSpec::Px(64.0)));

        // Clear `:hover` and `.class_when()` -> Layer 2 & 3 remain intact!
        cx.set_pointer_hover_at(document, 1, None, Duration::from_millis(20))
            .unwrap();
        active.set(false);
        cx.flush_reactive().unwrap();
        assert_layer3_intact(&cx, None);
    }

    #[test]
    fn dynamic_paint_only_theme_colors_invalidate_and_repaint_on_theme_switch() {
        use nana_ui_core::{
            BackgroundImage, PaintColor, SemanticColorRole, StyleModelRef, ThemeAppearance,
        };

        let mut cx = AppContext::new();
        cx.set_preset_theme(ThemeAppearance::Light).unwrap();
        let document = DocumentId::new(1).unwrap();
        let mounted = cx
            .mount_view_root(document, || {
                column().children((
                    column().css(css! {
                        width: 100px;
                        height: 40px;
                        box-shadow: 0 2px 6px var(--nana-accent);
                    }),
                    column().css(css! {
                        width: 100px;
                        height: 40px;
                        background-image: linear-gradient(90deg, var(--nana-surface), var(--nana-accent));
                    }),
                ))
            })
            .unwrap();
        let kids = cx
            .world()
            .node(mounted.roots()[0])
            .unwrap()
            .children
            .clone();
        let (shadow_node, grad_node) = (kids[0], kids[1]);

        frames(&mut cx, document);
        // Drain any initial work before switching theme.
        let _ = cx.take_system_work();

        cx.set_preset_theme(ThemeAppearance::Dark).unwrap();
        let work = cx.take_system_work();
        assert!(
            work.style.contains(&shadow_node),
            "shadow_node with dynamic paint box_shadow must be scheduled for style resolution on theme switch"
        );
        assert!(
            work.style.contains(&grad_node),
            "grad_node with dynamic paint gradient must be scheduled for style resolution on theme switch"
        );
        cx.resolve_styles(&work.style).unwrap();
        let after_style = cx.take_system_work();
        assert!(
            after_style.render_extraction.contains(&shadow_node),
            "shadow_node must be marked DirtyMask::RENDER on theme switch"
        );
        assert!(
            after_style.render_extraction.contains(&grad_node),
            "grad_node must be marked DirtyMask::RENDER on theme switch"
        );

        let dark_model = StyleModelRef::new(ThemeAppearance::Dark);
        let dark_accent = dark_model.color(SemanticColorRole::Accent).as_rgba_array();
        let dark_surface = dark_model.color(SemanticColorRole::Surface).as_rgba_array();

        let extracted = cx.world().extract_document(document);
        let ex_shadow = extracted.iter().find(|n| n.id == shadow_node).unwrap();
        assert_eq!(
            ex_shadow.source_style.layout.paint.box_shadows[0].color,
            PaintColor::Srgb { rgba: dark_accent }
        );
        let ex_grad = extracted.iter().find(|n| n.id == grad_node).unwrap();
        match &ex_grad.source_style.layout.paint.background_layers[0] {
            BackgroundImage::Gradient(g) => {
                assert_eq!(g.stops()[0].color, PaintColor::Srgb { rgba: dark_surface });
                assert_eq!(g.stops()[1].color, PaintColor::Srgb { rgba: dark_accent });
            }
            other => panic!("expected gradient, got {other:?}"),
        }
    }

    #[test]
    fn interactive_pseudo_classes_follow_hover_active_focus_and_focus_visible() {
        use nana_ui::runtime::HeadlessInput;
        use nana_ui_input::PointerPhase;
        use std::time::Duration;

        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let mounted = cx
            .mount_view_root(document, || {
                view! {
                    <style>
                        .card { width: 200px; height: 80px; opacity: 1; }
                        .card:hover { opacity: 0.75; }
                        .btn { width: 120px; height: 32px; opacity: 1; background: #0000ff; }
                        .btn:hover { opacity: 0.85; }
                        .btn:active { background: #ff0000; }
                        .btn:focus { opacity: 0.6; }
                        .btn:focus-visible { opacity: 0.3; }
                    </style>
                    <Column class="card">
                        <Button class="btn">"press"</Button>
                    </Column>
                }
            })
            .unwrap();
        let card = mounted.roots()[0];
        let btn = cx.world().node(card).unwrap().children[0];
        frames(&mut cx, document);
        cx.rebuild_hit_test(document);

        // Hovering descendant propagates `:hover` onto `.card` and `.btn`.
        cx.set_pointer_hover_at(document, 1, Some(btn), Duration::from_millis(10))
            .unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(layout_of(&cx, card).opacity, Some(0.75));
        assert_eq!(layout_of(&cx, btn).opacity, Some(0.85));

        // Pressing activates `:active` on `.btn`.
        cx.press_pointer(document, 1, btn).unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(
            layout_of(&cx, btn).background_srgb(),
            Some([1.0, 0.0, 0.0, 1.0])
        );
        cx.release_pointer(document, 1);
        cx.set_pointer_hover_at(document, 1, None, Duration::from_millis(20))
            .unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(layout_of(&cx, card).opacity, Some(1.0));
        assert_eq!(
            layout_of(&cx, btn).background_srgb(),
            Some([0.0, 0.0, 1.0, 1.0])
        );

        // Pointer click focuses `.btn` without `focus-visible`: `:focus` applies, `:focus-visible` does not.
        let btn_box = cx.world().layout_box(btn).unwrap();
        let (px, py) = (btn_box.x + 10.0, btn_box.y + 10.0);
        let mut input = HeadlessInput::bind(&mut cx, document);
        input.set_now(Duration::from_millis(30));
        input.pointer(&mut cx, PointerPhase::Move, px, py).unwrap();
        input.advance(Duration::from_millis(5));
        input.pointer(&mut cx, PointerPhase::Down, px, py).unwrap();
        input.advance(Duration::from_millis(5));
        input.pointer(&mut cx, PointerPhase::Up, px, py).unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(cx.world().focused(document), Some(btn));
        assert_eq!(cx.world().focus_visible(document), None);
        assert_eq!(layout_of(&cx, btn).opacity, Some(0.6));

        // Move pointer off `btn`, clear focus, then navigate via keyboard Tab for `:focus-visible`.
        input.advance(Duration::from_millis(5));
        input
            .pointer(&mut cx, PointerPhase::Move, -10.0, -10.0)
            .unwrap();
        cx.clear_focus(document).unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(layout_of(&cx, btn).opacity, Some(1.0));
        input.advance(Duration::from_millis(5));
        input
            .press(
                &mut cx,
                nana_ui_input::KeyInput::named(
                    "Tab",
                    "Tab",
                    nana_ui_input::KeyState::Pressed,
                    nana_ui_input::InputModifiers::default(),
                ),
                None,
                None,
            )
            .unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(cx.world().focus_visible(document), Some(btn));
        assert_eq!(layout_of(&cx, btn).opacity, Some(0.3));
    }

    #[test]
    fn delayed_conditional_transitions_and_keyframe_animations_run_on_motion_track() {
        use nana_ui_core::{
            AnimatableProperty, MotionValue, SemanticColorRole, StyleModelRef, ThemeAppearance,
        };
        use std::time::Duration;

        let t0 = Duration::from_secs(1);
        let mut cx = AppContext::new();
        cx.advance_animations(t0);
        let document = DocumentId::new(1).unwrap();
        let flags = std::cell::Cell::new(None);
        let mounted = cx
            .mount_view_root(document, || {
                let open = signal(false);
                let paused = signal(false);
                flags.set(Some((open, paused)));
                view! {
                    <style>
                        .box { opacity: 1; background: transparent; }
                        .box.open { opacity: 0.2; background: #0000ff; transition: opacity 200ms 100ms linear, background 200ms linear; }
                        @keyframes pulse {
                            from { opacity: 0.2; background: var(--nana-surface); }
                            to { opacity: 1.0; background: var(--nana-accent); }
                        }
                        .anim { animation: pulse 200ms linear infinite; }
                        .anim.paused { animation-play-state: paused; }
                    </style>
                    <Column>
                        <Column class="box" class:open={open} />
                        <Column class="anim" class:paused={paused} />
                    </Column>
                }
            })
            .unwrap();
        let root = mounted.roots()[0];
        let trans_node = cx.world().node(root).unwrap().children[0];
        let anim_node = cx.world().node(root).unwrap().children[1];
        let (open, paused) = flags.get().unwrap();

        // Trigger conditional transition with delay at `t0`.
        open.set(true);
        cx.flush_reactive().unwrap();

        // Inside the 100ms delay: opacity holds 1.0 via Backwards fill while background already interpolates.
        let t_delay = t0 + Duration::from_millis(50);
        cx.advance_animations(t_delay);
        let op_delay = match cx
            .world()
            .presentation_motion_value(trans_node, AnimatableProperty::Opacity, t_delay)
            .unwrap()
        {
            MotionValue::Scalar(v) => v,
            other => panic!("expected scalar opacity, got {other:?}"),
        };
        assert!(
            (op_delay - 1.0).abs() < 1e-3,
            "opacity during delay: {op_delay}"
        );
        let bg_delay = match cx
            .world()
            .presentation_motion_value(trans_node, AnimatableProperty::Background, t_delay)
            .unwrap()
        {
            MotionValue::Color(c) => c,
            other => panic!("expected color background, got {other:?}"),
        };
        assert!(
            (bg_delay[2] - 0.25).abs() < 0.05,
            "background at 50ms/200ms: {bg_delay:?}"
        );

        // Halfway through opacity duration (t0 + 100ms delay + 100ms half = t0 + 200ms).
        let t_mid = t0 + Duration::from_millis(200);
        cx.advance_animations(t_mid);
        let op_mid = match cx
            .world()
            .presentation_motion_value(trans_node, AnimatableProperty::Opacity, t_mid)
            .unwrap()
        {
            MotionValue::Scalar(v) => v,
            other => panic!("expected scalar opacity, got {other:?}"),
        };
        assert!((op_mid - 0.6).abs() < 1e-2, "opacity midpoint: {op_mid}");

        // Settle transitions.
        let t1 = t0 + Duration::from_millis(350);
        cx.advance_animations(t1);

        // `@keyframes pulse` has 200ms linear infinite started at `t0`; at t0 + 100ms it is at 0.6.
        let anim_at_100 = match cx
            .world()
            .presentation_motion_value(
                anim_node,
                AnimatableProperty::Opacity,
                t0 + Duration::from_millis(100),
            )
            .unwrap()
        {
            MotionValue::Scalar(v) => v,
            other => panic!("expected scalar opacity, got {other:?}"),
        };
        assert!(
            (anim_at_100 - 0.6).abs() < 1e-2,
            "keyframe at 100ms: {anim_at_100}"
        );

        // Pause in place at t1 (elapsed=350ms -> 150ms in 200ms cycle -> opacity = 0.2 + 0.8*0.75 = 0.8).
        paused.set(true);
        cx.flush_reactive().unwrap();
        let paused_val = match cx
            .world()
            .presentation_motion_value(anim_node, AnimatableProperty::Opacity, t1)
            .unwrap()
        {
            MotionValue::Scalar(v) => v,
            other => panic!("expected scalar opacity, got {other:?}"),
        };
        let t_later = t1 + Duration::from_millis(80);
        cx.advance_animations(t_later);
        let still_paused = match cx
            .world()
            .presentation_motion_value(anim_node, AnimatableProperty::Opacity, t_later)
            .unwrap()
        {
            MotionValue::Scalar(v) => v,
            other => panic!("expected scalar opacity, got {other:?}"),
        };
        assert!(
            (still_paused - paused_val).abs() < 1e-3,
            "paused animation should freeze in place: before={paused_val}, after={still_paused}"
        );

        // Resume and verify theme switch re-resolves dynamic color keyframes on `#87 MotionTrack`.
        paused.set(false);
        cx.flush_reactive().unwrap();
        cx.set_preset_theme(ThemeAppearance::Dark).unwrap();
        cx.advance_animations(t_later + Duration::from_millis(50));
        let dark_model = StyleModelRef::new(ThemeAppearance::Dark);
        let dark_surface = dark_model.color(SemanticColorRole::Surface).as_rgba_array();
        let dark_accent = dark_model.color(SemanticColorRole::Accent).as_rgba_array();
        let dark_bg = match cx
            .world()
            .presentation_motion_value(
                anim_node,
                AnimatableProperty::Background,
                t_later + Duration::from_millis(50),
            )
            .unwrap()
        {
            MotionValue::Color(c) => c,
            other => panic!("expected color keyframe, got {other:?}"),
        };
        let lo = dark_surface[0].min(dark_accent[0]) - 1e-3;
        let hi = dark_surface[0].max(dark_accent[0]) + 1e-3;
        assert!(
            (lo..=hi).contains(&dark_bg[0]),
            "dark keyframe bg {dark_bg:?} should lie in dark Surface..Accent range {dark_surface:?}..{dark_accent:?}"
        );

        // `reduced_motion(true)` stops infinite CSS keyframe tracks.
        cx.set_reduced_motion(true);
        assert!(
            cx.world().motion_work_counters().motion_tracks_active == 0,
            "reduced_motion should stop infinite CSS keyframe tracks"
        );
    }

    #[test]
    fn filter_keyframes_and_transitions_run_as_whole_filter_tracks() {
        use nana_ui_core::{AnimatableProperty, MotionValue};
        use std::time::Duration;

        let t0 = Duration::from_secs(1);
        let mut cx = AppContext::new();
        cx.advance_animations(t0);
        let document = DocumentId::new(1).unwrap();
        let flag = std::cell::Cell::new(None);
        let mounted = cx
            .mount_view_root(document, || {
                let dim = signal(false);
                flag.set(Some(dim));
                view! {
                    <style>
                        .box { filter: none; transition: filter 200ms linear; }
                        .box.dim { filter: saturate(0); }
                        @keyframes glow {
                            from { filter: brightness(1); }
                            to { filter: brightness(0.5) blur(4px) drop-shadow(0 2px 6px #ff0000); }
                        }
                        .anim { animation: glow 200ms linear infinite; }
                    </style>
                    <Column>
                        <Column class="box" class:dim={dim} />
                        <Column class="anim" />
                    </Column>
                }
            })
            .unwrap();
        let root = mounted.roots()[0];
        let trans_node = cx.world().node(root).unwrap().children[0];
        let anim_node = cx.world().node(root).unwrap().children[1];
        let filter_at = |cx: &AppContext, node, at| match cx
            .world()
            .presentation_motion_value(node, AnimatableProperty::Filter, at)
            .unwrap()
        {
            MotionValue::Filter(filter) => filter.to_color_filter(),
            other => panic!("expected a filter, got {other:?}"),
        };

        // Halfway through the keyframes every channel is halfway, the
        // drop shadow included, as one track.
        let mid = t0 + Duration::from_millis(100);
        cx.advance_animations(mid);
        let pulse = filter_at(&cx, anim_node, mid);
        assert!((pulse.brightness - 0.75).abs() < 1e-2, "{pulse:?}");
        assert!((pulse.blur_radius - 2.0).abs() < 1e-2, "{pulse:?}");
        let shadow = pulse.drop_shadow.expect("half-faded shadow");
        assert!((shadow.offset_y - 1.0).abs() < 1e-2, "{shadow:?}");
        assert!((shadow.blur_radius - 3.0).abs() < 1e-2, "{shadow:?}");
        assert!((shadow.color.to_srgb()[3] - 0.5).abs() < 1e-2, "{shadow:?}");

        // `transition: filter` follows a class change from `none`.
        let dim = flag.get().unwrap();
        dim.set(true);
        cx.flush_reactive().unwrap();
        let half = mid + Duration::from_millis(100);
        cx.advance_animations(half);
        let dimming = filter_at(&cx, trans_node, half);
        assert!((dimming.saturate - 0.5).abs() < 1e-2, "{dimming:?}");
        assert!((dimming.brightness - 1.0).abs() < 1e-3, "{dimming:?}");
    }

    /// Lengths in `transform` are of the box or the window, in a class, through its
    /// transition and in `@keyframes`, and follow it when it is resized.
    #[test]
    fn transform_percentages_follow_the_box_through_transitions_and_keyframes() {
        use nana_ui_core::{AnimatableProperty, MotionValue};
        use std::time::Duration;

        let t0 = Duration::from_secs(1);
        let mut cx = AppContext::new();
        cx.advance_animations(t0);
        let document = DocumentId::new(1).unwrap();
        let flags = std::cell::Cell::new(None);
        let mounted = cx
            .mount_view_root(document, || {
                let (open, wide) = (signal(false), signal(false));
                flags.set(Some((open, wide)));
                view! {
                    <style>
                        .box { width: 100px; height: 40px; }
                        .box.wide { width: 200px; }
                        .drawer { transform: translateX(-100%); transition: transform 200ms linear; }
                        .drawer.open { transform: translateX(calc(-50% + 10px)); }
                        @keyframes slide {
                            from { transform: translate(0, 0); }
                            to { transform: translate(-50%, min(100%, 10vh)); }
                        }
                        .anim { animation: slide 200ms linear infinite; }
                    </style>
                    <Column>
                        <Column class="box drawer" class:open={open} class:wide={wide} />
                        <Column class="box anim" class:wide={wide} />
                    </Column>
                }
            })
            .unwrap();
        let root = mounted.roots()[0];
        let drawer = cx.world().node(root).unwrap().children[0];
        let anim = cx.world().node(root).unwrap().children[1];
        let frame = |cx: &mut AppContext| {
            let work = cx.take_system_work();
            cx.resolve_styles(&work.style).unwrap();
            cx.layout_document(document, nana_ui_runtime::LayoutViewport::new(800.0, 600.0))
                .unwrap();
        };
        let moved = |cx: &AppContext, node, at| match cx
            .world()
            .presentation_motion_value(node, AnimatableProperty::Transform, at)
            .unwrap()
        {
            MotionValue::Transform(t) => [t.e, t.f],
            other => panic!("expected a transform, got {other:?}"),
        };
        let near = |[x, y]: [f32; 2], [ex, ey]: [f32; 2]| {
            assert!(
                (x - ex).abs() < 0.05 && (y - ey).abs() < 0.05,
                "{x},{y} is not {ex},{ey}"
            );
        };
        frame(&mut cx);
        near(moved(&cx, drawer, t0), [-100.0, 0.0]);

        // The keyframes started before the box had a size.
        let mid = t0 + Duration::from_millis(100);
        cx.advance_animations(mid);
        near(moved(&cx, anim, mid), [-25.0, 20.0]);

        let (open, wide) = flags.get().unwrap();
        open.set(true);
        cx.flush_reactive().unwrap();
        frame(&mut cx);
        near(moved(&cx, drawer, mid), [-100.0, 0.0]);
        let half = mid + Duration::from_millis(100);
        near(moved(&cx, drawer, half), [-70.0, 0.0]);

        // Both ends of the transition, and the keyframes, take the new width.
        wide.set(true);
        cx.flush_reactive().unwrap();
        frame(&mut cx);
        near(moved(&cx, drawer, half), [-145.0, 0.0]);
        near(moved(&cx, anim, mid), [-50.0, 20.0]);
        let end = mid + Duration::from_millis(250);
        cx.advance_animations(end);
        near(moved(&cx, drawer, end), [-90.0, 0.0]);
    }

    #[test]
    fn static_child_and_descendant_combinators_support_conditional_ancestors_and_subject_pseudos() {
        use std::time::Duration;

        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let open_cell = std::cell::Cell::new(None);
        let mounted = cx
            .mount_view_root(document, || {
                let open = signal(false);
                open_cell.set(Some(open));
                view! {
                    <style>
                        .card > .title { padding: 10px; }
                        .card .badge { padding: 4px; }
                        .card.open > .btn { opacity: 0.5; }
                        .card.open > .btn:hover { opacity: 0.8; }
                    </style>
                    <Column class="card" class:open={open}>
                        <Text class="title">"direct"</Text>
                        <Button class="btn">"action"</Button>
                        <Row>
                            <Text class="title">"nested"</Text>
                            <Text class="badge">"desc"</Text>
                        </Row>
                    </Column>
                }
            })
            .unwrap();
        let card = mounted.roots()[0];
        let children = cx.world().node(card).unwrap().children.clone();
        let (direct_title, btn, row) = (children[0], children[1], children[2]);
        let row_children = cx.world().node(row).unwrap().children.clone();
        let (nested_title, badge) = (row_children[0], row_children[1]);
        let open = open_cell.get().unwrap();

        assert_eq!(
            layout_of(&cx, direct_title).padding,
            Some(LengthSpec::Px(10.0))
        );
        assert_eq!(
            layout_of(&cx, nested_title).padding,
            None,
            "grandchild must not match `>`"
        );
        assert_eq!(
            layout_of(&cx, badge).padding,
            Some(LengthSpec::Px(4.0)),
            "descendant matches ` `"
        );
        assert_eq!(layout_of(&cx, btn).opacity, None);

        open.set(true);
        cx.flush_reactive().unwrap();
        assert_eq!(layout_of(&cx, btn).opacity, Some(0.5));

        cx.set_pointer_hover_at(document, 1, Some(btn), Duration::from_millis(10))
            .unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(layout_of(&cx, btn).opacity, Some(0.8));

        open.set(false);
        cx.flush_reactive().unwrap();
        assert_eq!(layout_of(&cx, btn).opacity, None);
    }

    #[test]
    fn layer_cascade_ordering_and_important_reversal() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let mounted = cx
            .mount_view_root(document, || {
                view! {
                    <style>
                        @layer base, overrides;
                        @layer overrides {
                            .card { padding: 20px; margin: 16px; opacity: 0.2 !important; }
                        }
                        @layer base {
                            .card { padding: 8px; margin: 4px; opacity: 0.9 !important; }
                        }
                        .card { padding: 12px; }
                    </style>
                    <Column class="card" />
                }
            })
            .unwrap();
        let layout = layout_of(&cx, mounted.roots()[0]);
        assert_eq!(
            layout.padding,
            Some(LengthSpec::Px(12.0)),
            "unlayered normal rule beats layered normal rules"
        );
        assert_eq!(
            layout.margin,
            Some(LengthSpec::Px(16.0)),
            "later declared layer beats earlier layer for normal declarations"
        );
        assert_eq!(
            layout.opacity,
            Some(0.9),
            "earlier declared layer beats later layer under !important"
        );
    }

    #[test]
    fn inline_style_attr_beats_class_layer_and_preserves_span_style() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let mounted = cx
            .mount_view_root(document, || {
                view! {
                    <style>
                        .card { padding: 8px; opacity: 0.4; }
                    </style>
                    <Column class="card" style="padding: 24px;">
                        <Text style="opacity: 0.75;">
                            "hi "<Span style={nana_ui_core::RichSpanStyle::new().size(18.0)}>"big"</Span>
                        </Text>
                    </Column>
                }
            })
            .unwrap();
        let card = mounted.roots()[0];
        let text_id = cx.world().node(card).unwrap().children[0];
        assert_eq!(
            layout_of(&cx, card).padding,
            Some(LengthSpec::Px(24.0)),
            "inline style (Layer 2) beats .class (Layer 1)"
        );
        assert_eq!(layout_of(&cx, card).opacity, Some(0.4));
        assert_eq!(layout_of(&cx, text_id).opacity, Some(0.75));
        assert!(
            cx.world().rich_text(text_id).is_some(),
            "<Span style={{RichSpanStyle}}> remains intact"
        );

        // Inline `style="..."` also works without any `<style>` block at all.
        let standalone = cx
            .mount_view_root(document, || {
                view! { <Column style="margin: 14px; opacity: 0.6;" /> }
            })
            .unwrap();
        let st_layout = layout_of(&cx, standalone.roots()[0]);
        assert_eq!(st_layout.margin, Some(LengthSpec::Px(14.0)));
        assert_eq!(st_layout.opacity, Some(0.6));
    }

    #[test]
    fn pseudo_elements_placeholder_selection_and_merged_scrollbar_skin() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let mounted = cx
            .mount_view_root(document, || {
                view! {
                    <style>
                        .field::placeholder { color: "#ff0000"; opacity: 0.6; }
                        .field::selection { background: "#00ff00"; color: "#0000ff"; }
                        .scroller::-webkit-scrollbar { width: 10px; }
                        .scroller::-webkit-scrollbar-thumb { background: "#ff0000"; }
                        .scroller::-webkit-scrollbar-track { background: "#0000ff"; }
                    </style>
                    <Column class="scroller">
                        <TextInput label="name" class="field" />
                    </Column>
                }
            })
            .unwrap();
        let scroller = mounted.roots()[0];
        let field = cx.world().node(scroller).unwrap().children[0];
        let field_layout = layout_of(&cx, field);
        assert_eq!(
            field_layout
                .paint_colors
                .placeholder_color
                .map(|c| c.to_srgb()),
            Some([1.0, 0.0, 0.0, 1.0])
        );
        assert_eq!(field_layout.text_ext.placeholder_opacity, Some(0.6));
        assert_eq!(
            field_layout
                .paint_colors
                .selection_background
                .map(|c| c.to_srgb()),
            Some([0.0, 1.0, 0.0, 1.0])
        );
        assert_eq!(
            field_layout
                .paint_colors
                .selection_color
                .map(|c| c.to_srgb()),
            Some([0.0, 0.0, 1.0, 1.0])
        );
        let skin = layout_of(&cx, scroller)
            .paint
            .scrollbar
            .expect("merged ScrollbarSkin");
        assert_eq!(skin.thickness, Some(10.0));
        assert_eq!(skin.thumb_color, Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(skin.track_color, Some([0.0, 0.0, 1.0, 1.0]));
    }

    #[test]
    fn font_face_registers_on_world_via_root_sheet() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let _mounted = cx
            .mount_view_root(document, || {
                view! {
                    <style>
                        @font-face {
                            font-family: "Wave3Sans";
                            src: local("Wave3Sans");
                            font-weight: 400 700;
                        }
                    </style>
                    <Column>
                        <Text>"hello"</Text>
                    </Column>
                }
            })
            .unwrap();
        let faces = cx.world().registered_font_faces();
        assert!(
            faces.iter().any(|f| f.family == "Wave3Sans"
                && f.weight == Some(400)
                && f.weight_end == Some(700)),
            "expected Wave3Sans @font-face to register automatically on mount: {faces:?}"
        );
    }

    #[test]
    fn element_scoped_custom_properties_inherit_and_isolate_siblings() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let mounted = cx
            .mount_view_root(document, || {
                view! {
                    <style>
                        :root { --bg: "#ffffff"; }
                        .dark-card { --bg: "#111111"; }
                        .title { color: var(--bg); }
                        .dark-card .sub { background: var(--bg); }
                    </style>
                    <Column>
                        <Text class="title">"root"</Text>
                        <Column class="dark-card">
                            <Text class="title">"dark"</Text>
                            <Text class="sub">"sub"</Text>
                        </Column>
                        <Column style="--bg: #00ff00;">
                            <Text class="title">"inline-scoped"</Text>
                        </Column>
                    </Column>
                }
            })
            .unwrap();
        let root = mounted.roots()[0];
        let kids = cx.world().node(root).unwrap().children.clone();
        let root_title = kids[0];
        let dark_kids = cx.world().node(kids[1]).unwrap().children.clone();
        let inline_kid = cx.world().node(kids[2]).unwrap().children[0];

        assert_eq!(
            layout_of(&cx, root_title).color_srgb(),
            Some([1.0, 1.0, 1.0, 1.0])
        );
        let dark_c = layout_of(&cx, dark_kids[0]).color_srgb().unwrap();
        assert!(
            dark_c[0] < 0.1 && dark_c[1] < 0.1 && dark_c[2] < 0.1,
            "{dark_c:?}"
        );
        assert_eq!(layout_of(&cx, dark_kids[1]).background_srgb(), Some(dark_c));
        assert_eq!(
            layout_of(&cx, inline_kid).color_srgb(),
            Some([0.0, 1.0, 0.0, 1.0])
        );
    }

    #[test]
    fn media_queries_react_to_viewport_and_color_scheme_changes() {
        use nana_ui_core::{MediaColorScheme, MediaEnv};

        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        cx.set_media_env(MediaEnv {
            width: 500.0,
            height: 400.0,
            color_scheme: MediaColorScheme::Light,
            ..MediaEnv::default()
        });
        let mounted = cx
            .mount_view_root(document, || {
                view! {
                    <style>
                        .box { padding: 8px; opacity: 1; }
                        @media (min-width: 800px) { .box { padding: 32px; } }
                        @media (prefers-color-scheme: dark) { .box { opacity: 0.5; } }
                    </style>
                    <Column class="box" />
                }
            })
            .unwrap();
        let node = mounted.roots()[0];
        assert_eq!(layout_of(&cx, node).padding, Some(LengthSpec::Px(8.0)));
        assert_eq!(layout_of(&cx, node).opacity, Some(1.0));

        cx.set_media_viewport(1024.0, 768.0);
        cx.flush_reactive().unwrap();
        assert_eq!(layout_of(&cx, node).padding, Some(LengthSpec::Px(32.0)));
        assert_eq!(layout_of(&cx, node).opacity, Some(1.0));

        cx.update_media_env(|env| {
            env.color_scheme = MediaColorScheme::Dark;
        });
        cx.flush_reactive().unwrap();
        assert_eq!(layout_of(&cx, node).padding, Some(LengthSpec::Px(32.0)));
        assert_eq!(layout_of(&cx, node).opacity, Some(0.5));
    }

    #[test]
    fn ancestor_interactive_selectors_drive_descendant_styles_live() {
        use std::time::Duration;

        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let mounted = cx
            .mount_view_root(document, || {
                view! {
                    <style>
                        .card .icon { opacity: 0.4; }
                        .card:hover .icon { opacity: 0.9; }
                        .card:active .icon { padding: 12px; }
                    </style>
                    <Column>
                        <Column class="card">
                            <Text class="icon">"first"</Text>
                        </Column>
                        <Column class="card">
                            <Text class="icon">"second"</Text>
                        </Column>
                    </Column>
                }
            })
            .unwrap();
        let root = mounted.roots()[0];
        let cards = cx.world().node(root).unwrap().children.clone();
        let icon0 = cx.world().node(cards[0]).unwrap().children[0];
        let icon1 = cx.world().node(cards[1]).unwrap().children[0];

        assert_eq!(layout_of(&cx, icon0).opacity, Some(0.4));
        assert_eq!(layout_of(&cx, icon1).opacity, Some(0.4));

        // Hovering card 0 highlights ONLY icon 0, not sibling card 1's icon!
        cx.set_pointer_hover_at(document, 1, Some(cards[0]), Duration::from_millis(10))
            .unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(layout_of(&cx, icon0).opacity, Some(0.9));
        assert_eq!(layout_of(&cx, icon1).opacity, Some(0.4));

        // Pressing card 0 activates `.card:active .icon` on icon 0.
        cx.press_pointer(document, 1, cards[0]).unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(layout_of(&cx, icon0).padding, Some(LengthSpec::Px(12.0)));
        assert_eq!(layout_of(&cx, icon1).padding, None);

        cx.release_pointer(document, 1);
        cx.set_pointer_hover_at(document, 1, None, Duration::from_millis(20))
            .unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(layout_of(&cx, icon0).opacity, Some(0.4));
        assert_eq!(layout_of(&cx, icon0).padding, None);
    }

    stylesheet! {
        mod raw_styles;
        r#"
        .raw-card { padding: 14px; color: #ff0000; }
        "#
    }

    #[test]
    fn hyphenated_class_bool_literal_closure_and_raw_string_macros_work_end_to_end() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let flag_cell = std::cell::Cell::new(None);
        let mounted = cx
            .mount_view_root(document, || {
                let flag = signal(false);
                flag_cell.set(Some(flag));
                view! {
                    <style>
                        r#"
                        .item { padding: 4px; }
                        .item.is-active { opacity: 0.7; }
                        .item.pinned { margin: 6px; }
                        .item.dyn-on { padding: 16px; }
                        "#
                    </style>
                    <Column>
                        <Text
                            class="item"
                            class:is-active={flag}
                            class:pinned=true
                            class:dyn-on={move || flag.get()}
                        >"item"</Text>
                        {column().class(raw_styles::raw_card).css(css!(r#"opacity: 0.85; color: #00ff00;"#))}
                    </Column>
                }
            })
            .unwrap();
        let kids = cx
            .world()
            .node(mounted.roots()[0])
            .unwrap()
            .children
            .clone();
        let item = kids[0];
        let raw_box = kids[1];
        let flag = flag_cell.get().unwrap();

        assert_eq!(layout_of(&cx, item).padding, Some(LengthSpec::Px(4.0)));
        assert_eq!(layout_of(&cx, item).margin, Some(LengthSpec::Px(6.0)));
        assert_eq!(layout_of(&cx, item).opacity, None);

        flag.set(true);
        cx.flush_reactive().unwrap();
        assert_eq!(layout_of(&cx, item).opacity, Some(0.7));
        assert_eq!(layout_of(&cx, item).padding, Some(LengthSpec::Px(16.0)));

        let raw_layout = layout_of(&cx, raw_box);
        assert_eq!(raw_layout.padding, Some(LengthSpec::Px(14.0)));
        assert_eq!(raw_layout.opacity, Some(0.85));
        assert_eq!(
            raw_layout.color_srgb(),
            Some([0.0, 1.0, 0.0, 1.0]),
            "css!(r#...#) Layer 2 beats stylesheet!(r#...#) Layer 1"
        );
    }

    #[test]
    fn grid_template_areas_and_font_features_preserve_quotes_in_token_mode() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let mounted = cx
            .mount_view_root(document, || {
                view! {
                    <style>
                        .shell {
                            display: grid;
                            grid-template-areas: "header header" "sidebar main";
                            font-feature-settings: "tnum" 1;
                            font-family: "Inter", sans-serif;
                        }
                    </style>
                    <Column class="shell" />
                }
            })
            .unwrap();
        let layout = layout_of(&cx, mounted.roots()[0]);
        let areas = layout
            .grid
            .template_areas
            .as_ref()
            .expect("grid-template-areas parsed with quotes intact");
        assert!(areas.lookup("header").is_some());
        assert!(areas.lookup("sidebar").is_some());
        assert!(areas.lookup("main").is_some());
        assert!(
            layout
                .text_ext
                .font_features
                .as_ref()
                .is_some_and(|f| !f.is_empty())
        );
        assert!(layout.text_ext.font_family.is_some());
    }
}

/// Each block written as a template and in Rust mounts the same tree and
/// changes it the same way.
mod blocks_mirror {
    use std::sync::Arc;
    use std::time::Duration;

    use nana_ui::runtime::view::{
        AnyView, EachExt, IntoView, NodeRef, Signal, Transition, WhenExt, column, each_virtual,
        error_boundary, node_ref, signal, suspense, teleport, text, widget,
    };
    use nana_ui::runtime::{AppContext, DocumentId, Stack, view};

    use super::dump;

    /// `make` creates the signals inside the mount; `poke` changes them.
    fn mirror<S: Copy + 'static>(
        make: impl Fn() -> S,
        template: impl Fn(S) -> AnyView,
        rust: impl Fn(S) -> AnyView,
        poke: impl Fn(S),
    ) {
        let run = |form: &dyn Fn(S) -> AnyView| {
            let mut cx = AppContext::new();
            cx.advance_animations(Duration::from_secs(1));
            let document = DocumentId::new(1).unwrap();
            let state = std::cell::Cell::new(None);
            let view = cx
                .mount_view_root(document, || {
                    let s = make();
                    state.set(Some(s));
                    form(s)
                })
                .unwrap();
            let root = view.roots()[0];
            let before = dump(&cx, root);
            poke(state.get().unwrap());
            cx.flush_reactive().unwrap();
            (before, dump(&cx, root))
        };
        let (template_before, template_after) = run(&template);
        let (rust_before, rust_after) = run(&rust);
        assert_eq!(template_before, rust_before);
        assert_eq!(template_after, rust_after);
    }

    #[test]
    fn transitions() {
        mirror(
            || (signal(true), signal(vec![1u32, 2])),
            |(open, items): (Signal<bool>, Signal<Vec<u32>>)| {
                view! {
                    <Column>
                        <Transition name="slide-up" duration=200>
                            <Text v-if={open}>"开"</Text>
                            <Text v-else>"关"</Text>
                        </Transition>
                        <TransitionGroup move=200>
                            <Text v-for={n in items} key={*n}>{n.to_string()}</Text>
                        </TransitionGroup>
                    </Column>
                }
                .into_any()
            },
            |(open, items)| {
                let ms = Duration::from_millis;
                column()
                    .children((
                        open.then_show(|| text("开"))
                            .otherwise(|| text("关"))
                            .transition(Transition::slide(0.0, 12.0, ms(200))),
                        items
                            .each(|n| *n, |n| text(n.to_string()))
                            .transition(Transition::fade(ms(150)).moves(ms(200))),
                    ))
                    .into_any()
            },
            |(open, items)| {
                open.set(false);
                items.update(|list| list.insert(0, 3));
            },
        );
    }

    #[test]
    fn keep_alive() {
        mirror(
            || signal(true),
            |a: Signal<bool>| {
                view! {
                    <Column>
                        <KeepAlive>
                            <Text v-if={a}>"甲"</Text>
                            <Text v-else>"乙"</Text>
                        </KeepAlive>
                    </Column>
                }
                .into_any()
            },
            |a| {
                column()
                    .children(
                        a.then_show(|| text("甲"))
                            .otherwise(|| text("乙"))
                            .keep_alive(),
                    )
                    .into_any()
            },
            |a| a.set(false),
        );
    }

    #[test]
    fn suspense_with_a_fallback_slot() {
        mirror(
            || signal(0u32),
            |n: Signal<u32>| {
                view! {
                    <Column>
                        <Suspense>
                            <template #fallback><Text>"加载中"</Text></template>
                            <Text>"第 {n} 次"</Text>
                        </Suspense>
                    </Column>
                }
                .into_any()
            },
            |n| {
                column()
                    .children(suspense(
                        || text("加载中"),
                        move || nana_ui::runtime::text!("第 {n} 次"),
                    ))
                    .into_any()
            },
            |n| n.set(1),
        );
    }

    #[test]
    fn teleport_to_a_node_of_the_view() {
        mirror(
            || (node_ref(), signal(0u32)),
            |(target, n): (NodeRef, Signal<u32>)| {
                view! {
                    <Column>
                        {widget(Stack::column(0.0)).node_ref(target)}
                        <Teleport to={target}><Text>"浮层 {n}"</Text></Teleport>
                    </Column>
                }
                .into_any()
            },
            |(target, n)| {
                column()
                    .children((
                        widget(Stack::column(0.0)).node_ref(target),
                        teleport(target, nana_ui::runtime::text!("浮层 {n}")),
                    ))
                    .into_any()
            },
            |(_, n)| n.set(1),
        );
    }

    #[test]
    fn error_boundary_and_its_fallback() {
        mirror(
            || signal(0u32),
            |n: Signal<u32>| {
                view! {
                    <Column>
                        <ErrorBoundary fallback={|errors: Vec<Arc<str>>| text(errors.len().to_string())}>
                            <Text>"正常 {n}"</Text>
                        </ErrorBoundary>
                    </Column>
                }
                .into_any()
            },
            |n| {
                column()
                    .children(error_boundary(
                        |errors: Vec<Arc<str>>| text(errors.len().to_string()),
                        move || nana_ui::runtime::text!("正常 {n}"),
                    ))
                    .into_any()
            },
            |n| n.set(1),
        );
    }

    #[test]
    fn virtual_rows() {
        mirror(
            || signal((0..50u32).collect::<Vec<_>>()),
            |rows: Signal<Vec<u32>>| {
                view! {
                    <Column>
                        <Virtual row_height=20 height=200 measured>
                            <Text v-for={n in rows} key={*n}>"行 {n}"</Text>
                        </Virtual>
                    </Column>
                }
                .into_any()
            },
            |rows| {
                column()
                    .children(
                        each_virtual(rows, |n| *n, 20.0, |n| nana_ui::runtime::text!("行 {n}"))
                            .measured()
                            .height(200.0),
                    )
                    .into_any()
            },
            |rows| rows.update(|list| list.insert(0, 99)),
        );
    }
}

/// `on:Event={|component, event, cx| …}` is `.on_cx`: the handler gets the
/// component and its context, as in Rust.
#[test]
fn a_three_argument_handler_gets_the_component_and_its_context() {
    use nana_ui::runtime::{Activate, Button};
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let view = cx
        .mount_view_root(document, || {
            view! {
                <Button on:Activate={|button: &mut Button, _: &Activate, cx| {
                    button.label = "已按".into();
                    cx.dispatch_program(7u32);
                }}>"按"</Button>
            }
        })
        .unwrap();
    let button = view.root::<Button>().unwrap();
    cx.activate_button(button).unwrap();
    assert_eq!(cx.read(button, |b| b.label.clone()).unwrap(), "已按");
    let messages = cx.take_program_messages();
    assert_eq!(messages[0].downcast_ref::<u32>(), Some(&7));
}

/// An application's own `EmptyState`, named like the built-in one.
mod kit {
    use nana_ui::runtime::view::{IntoView, column, component, text};

    #[component]
    pub fn empty_state(title: &'static str) -> impl IntoView {
        column().children(text(title))
    }
}

#[test]
fn a_tag_with_a_path_calls_its_function_even_when_the_name_is_built_in() {
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let mounted = cx
        .mount_view_root(document, || {
            view! {
                <Column>
                    <kit::EmptyState title={"自己的"}></kit::EmptyState>
                    <EmptyState title="内置" />
                </Column>
            }
        })
        .unwrap();
    let tree = dump(&cx, mounted.roots()[0]);
    let mut lines = tree.lines().skip(1);
    // The path picks the application's function: a column around a text.
    assert!(lines.next().unwrap().contains("stack"), "{tree}");
    assert!(lines.next().unwrap().contains("\"自己的\""), "{tree}");
    // The bare tag is the built-in control.
    assert!(lines.next().unwrap().contains("empty-state"), "{tree}");
}

/// Components a template fills by property name.
mod props {
    use nana_ui::runtime::view::{IntoProp, IntoView, checkbox, column, component, row, text};

    /// Concrete, `impl Trait` and closure properties; three with defaults.
    #[component]
    pub fn labelled_check(
        label: impl IntoProp<String>,
        #[prop(default = "")] hint: &'static str,
        #[prop(default = false)] checked: impl IntoProp<bool>,
        #[prop(default = || true)] shown: impl Fn() -> bool + Send + 'static,
        gap: f32,
    ) -> impl IntoView {
        row()
            .gap(gap)
            .visible(shown)
            .children((checkbox(label).checked(checked), text(hint)))
    }

    /// A flag left off by default.
    #[component]
    pub fn flag(#[prop(default)] on: bool) -> impl IntoView {
        text(if on { "开" } else { "关" })
    }

    /// A property typed by the function's own generic, and children.
    #[component]
    pub fn titled<T, V>(title: T, #[prop(default)] count: usize, children: V) -> impl IntoView
    where
        T: IntoProp<String>,
        V: IntoView,
    {
        column().children((text(title), text(format!("{count}")), children))
    }
}

#[test]
fn a_component_takes_its_properties_by_name_in_any_order_and_defaults_the_rest() {
    let shown = signal(true);
    let checked = signal(false);
    let title = signal(String::from("甲"));
    let render = |template: bool| {
        move || {
            if template {
                view! {
                    <Column>
                        <props::LabelledCheck gap=8.0 checked={checked} label={title}
                            shown={move || shown.get()} />
                        <props::LabelledCheck label="乙" gap=4.0 hint="说明" />
                        <props::Titled count=2 title="标题"><Text>"内容"</Text></props::Titled>
                        <props::Titled title={String::from("无数")}><Text>"空"</Text></props::Titled>
                    </Column>
                }
                .into_any()
            } else {
                column()
                    .children((
                        props::labelled_check(title, "", checked, move || shown.get(), 8.0),
                        props::labelled_check("乙", "说明", false, || true, 4.0),
                        props::titled("标题", 2, text("内容")),
                        props::titled(String::from("无数"), 0, text("空")),
                    ))
                    .into_any()
            }
        }
    };
    let mut trees = Vec::new();
    for template in [true, false] {
        let mut cx = AppContext::new();
        let mounted = cx
            .mount_view_root(DocumentId::new(1).unwrap(), render(template))
            .unwrap();
        let before = dump(&cx, mounted.roots()[0]);
        checked.set(true);
        shown.set(false);
        title.set(String::from("丙"));
        cx.flush_reactive().unwrap();
        trees.push((before, dump(&cx, mounted.roots()[0])));
        checked.set(false);
        shown.set(true);
        title.set(String::from("甲"));
    }
    assert_eq!(trees[0], trees[1]);
    assert!(trees[0].0.contains("\"说明\""), "{}", trees[0].0);
    assert!(
        trees[0].0.contains("\"2\"") && trees[0].0.contains("\"0\""),
        "{}",
        trees[0].0
    );
    assert_ne!(trees[0].0, trees[0].1, "the bound properties stay bound");
}

#[test]
fn a_bare_attribute_on_a_component_is_true() {
    let mut cx = AppContext::new();
    let mounted = cx
        .mount_view_root(DocumentId::new(1).unwrap(), || {
            view! {
                <Column>
                    <props::Flag on />
                    <props::Flag />
                </Column>
            }
        })
        .unwrap();
    let tree = dump(&cx, mounted.roots()[0]);
    let on = tree.find("\"开\"").expect(&tree);
    let off = tree.find("\"关\"").expect(&tree);
    assert!(on < off, "{tree}");
}

/// `<RangeSpan>`: both thumbs bound as one `(low, high)` pair, the indicator
/// as a plain prop, and keys on a thumb written back through `v-model`.
#[test]
fn a_range_span_binds_its_pair_both_ways_and_its_indicator_one_way() {
    use nana_ui::runtime::{RangeSpanField, RangeSpanOrientation, RangeSpanThumb};
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let span = signal((0.2_f64, 0.6_f64));
    let live = signal(Some(0.4_f64));
    let mounted = cx
        .mount_view_root(document, || {
            view! {
                <RangeSpan min=0 max=1 step=0.1 orientation={RangeSpanOrientation::Vertical}
                    low_label="输入下限" high_label="输入上限" indicator={live} v-model={span} />
            }
        })
        .unwrap();
    let field = mounted.root::<RangeSpanField>().unwrap();
    let read = |cx: &AppContext| {
        cx.read(field, |field| {
            (field.low, field.high, field.indicator, field.orientation)
        })
        .unwrap()
    };
    assert_eq!(
        read(&cx),
        (0.2, 0.6, Some(0.4), RangeSpanOrientation::Vertical)
    );
    let low = cx
        .read(field, |field| field.thumb_node(RangeSpanThumb::Low))
        .unwrap()
        .expect("the view assembles the thumbs");
    assert_eq!(
        cx.world().accessibility(low).unwrap().label.as_deref(),
        Some("输入下限")
    );

    span.set((0.9, 0.3));
    live.set(Some(0.5));
    cx.flush_reactive().unwrap();
    assert_eq!(
        read(&cx),
        (0.3, 0.9, Some(0.5), RangeSpanOrientation::Vertical)
    );

    RangeSpanField::adjust(
        &mut cx,
        field,
        RangeSpanThumb::Low,
        nana_ui::runtime::RangeAdjustment::Increment,
    )
    .unwrap();
    cx.flush_reactive().unwrap();
    assert_eq!(span.get(), (0.4, 0.9));
}

/// `<Curve>`: the heights bound both ways through `v-model`, a new count
/// reassembling the points, and keys on a point written back.
#[test]
fn a_curve_binds_its_heights_both_ways() {
    use nana_ui::runtime::CurveField;
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let heights = signal(vec![0.25_f64, 0.5, 0.75]);
    let mounted = cx
        .mount_view_root(document, || {
            view! {
                <Curve step=0.05 ends={Some((0.0, 1.0))} label="曲线"
                    point_labels={vec!["点 1".into(), "点 2".into(), "点 3".into()]}
                    v-model={heights} />
            }
        })
        .unwrap();
    let field = mounted.root::<CurveField>().unwrap();
    let read = |cx: &AppContext| {
        cx.read(field, |field| (field.values.clone(), field.ends))
            .unwrap()
    };
    assert_eq!(read(&cx), (vec![0.25, 0.5, 0.75], Some((0.0, 1.0))));
    let second = cx
        .read(field, |field| field.point_node(1))
        .unwrap()
        .expect("the view assembles the points");
    assert_eq!(
        cx.world().accessibility(second).unwrap().label.as_deref(),
        Some("点 2")
    );

    heights.set(vec![0.1, 0.33, 0.9, 1.0]);
    cx.flush_reactive().unwrap();
    assert_eq!(read(&cx).0, vec![0.1, 0.35, 0.9, 1.0]);
    assert_eq!(
        cx.world().node(field.stable_id()).unwrap().children.len(),
        4
    );

    CurveField::adjust_point(
        &mut cx,
        field,
        0,
        nana_ui::runtime::RangeAdjustment::Increment,
    )
    .unwrap();
    cx.flush_reactive().unwrap();
    assert_eq!(heights.get(), vec![0.15, 0.35, 0.9, 1.0]);
}

/// A template names a control without drawing a caption for it: `label` on
/// a select (`aria-label`), `labelled_by` naming the caption's `ref`
/// (`aria-labelledby`) on any control, and `show_label={false}` on a slider
/// whose label is only its name.
#[test]
fn a_template_names_controls_by_label_and_by_caption() {
    use nana_ui::runtime::view::node_ref;
    use nana_ui::runtime::{LayoutViewport, RangeField, Select, SelectOption};
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let refs = std::cell::Cell::new(None);
    let mounted = cx
        .mount_view_root(document, || {
            let (caption, by_caption, by_label) = (node_ref(), node_ref(), node_ref());
            let (bare, volume) = (node_ref(), node_ref());
            refs.set(Some((by_caption, by_label, bare, volume)));
            let options = vec![
                SelectOption::new("asc", "升序"),
                SelectOption::new("desc", "降序"),
            ];
            let (options_a, options_b) = (options.clone(), options);
            let asc = Some(std::sync::Arc::<str>::from("asc"));
            let (asc_a, asc_b) = (asc.clone(), asc);
            view! {
                <Column>
                    <Text ref={caption}>"排序方向"</Text>
                    <Select options={options_a} value={asc_a} labelled_by={caption} ref={by_caption} />
                    <Select options={options_b} value={asc_b} label="排序方向" ref={by_label} />
                    <Switch labelled_by="caption" ref={bare} />
                    <Slider min=0 max=1 step=0.1 label="音量" show_label={false} ref={volume} />
                </Column>
            }
        })
        .unwrap();
    cx.layout_document(document, LayoutViewport::new(800.0, 600.0))
        .unwrap();
    let (by_caption, by_label, bare, volume) = refs.get().unwrap();
    let spoken = |node: nana_ui::runtime::view::NodeRef| {
        let id = node.get_untracked().unwrap();
        cx.world()
            .project_accessibility(document)
            .into_iter()
            .find(|projected| projected.id == id)
            .map(|projected| {
                (
                    projected.label.as_deref().map(str::to_owned),
                    projected.value.as_deref().map(str::to_owned),
                )
            })
            .unwrap()
    };
    let named = (Some("排序方向".to_owned()), Some("升序".to_owned()));
    assert_eq!(spoken(by_caption), named);
    assert_eq!(spoken(by_label), named);
    assert_eq!(spoken(bare).0.as_deref(), Some("排序方向"));
    assert_eq!(spoken(volume).0.as_deref(), Some("音量"));
    let read_select = |node: nana_ui::runtime::view::NodeRef| {
        cx.read(
            Entity::<Select>::from_stable_id(node.get_untracked().unwrap()),
            |select| select.label.clone(),
        )
        .unwrap()
    };
    assert_eq!(read_select(by_label).as_deref(), Some("排序方向"));
    assert_eq!(read_select(by_caption), None);
    let slider = Entity::<RangeField>::from_stable_id(volume.get_untracked().unwrap());
    assert!(!cx.read(slider, |slider| slider.show_label).unwrap());
    assert_eq!(mounted.roots().len(), 1);
}

/// `fit_options` is a select's attribute in a template as on `select()`.
#[test]
fn a_template_sizes_a_select_to_its_options() {
    use nana_ui::runtime::view::node_ref;
    use nana_ui::runtime::{Select, SelectOption};
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let refs = std::cell::Cell::new(None);
    cx.mount_view_root(document, || {
        let (fitted, plain) = (node_ref(), node_ref());
        refs.set(Some((fitted, plain)));
        let options = vec![SelectOption::new("a", "A"), SelectOption::new("b", "B")];
        let (options_a, options_b) = (options.clone(), options);
        view! {
            <Column>
                <Select options={options_a} fit_options={true} ref={fitted} />
                <Select options={options_b} ref={plain} />
            </Column>
        }
    })
    .unwrap();
    let (fitted, plain) = refs.get().unwrap();
    let fits = |node: nana_ui::runtime::view::NodeRef| {
        cx.read(
            Entity::<Select>::from_stable_id(node.get_untracked().unwrap()),
            |select| select.fit_options,
        )
        .unwrap()
    };
    assert!(fits(fitted));
    assert!(!fits(plain));
}

/// `@toggle` hears a select's menu open and close.
#[test]
fn a_template_hears_a_select_menu_open_and_close() {
    use nana_ui::runtime::view::node_ref;
    use nana_ui::runtime::{Select, SelectOption, SelectToggled};
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let field = std::cell::Cell::new(None);
    let sink = std::sync::Arc::clone(&heard);
    cx.mount_view_root(document, || {
        let select = node_ref();
        field.set(Some(select));
        let options = vec![SelectOption::new("a", "A")];
        let record = move |event: &SelectToggled| sink.lock().unwrap().push(event.open);
        view! {
            <Column>
                <Select options={options} @toggle={record} ref={select} />
            </Column>
        }
    })
    .unwrap();
    let select = Entity::<Select>::from_stable_id(field.get().unwrap().get_untracked().unwrap());
    cx.update_component(select, |select, _| {
        select.toggle_open();
    })
    .unwrap();
    cx.update_component(select, |select, _| select.close())
        .unwrap();
    assert_eq!(*heard.lock().unwrap(), [true, false]);
}

/// `<T id=… name=…/>` is `t(LocalizedText::new(id).arg(name, …))` and
/// `locale=` is `.locale(..)`: a template and its function calls mount the
/// same localized tree, and follow the same writes and the same switch.
#[test]
fn localized_text_and_locale_scopes_mount_like_their_function_calls() {
    use nana_ui::runtime::view::t;
    use nana_ui::runtime::{Locale, LocalizedText, MessageTable};
    let document = DocumentId::new(1).unwrap();
    let mount = |template: bool| {
        let mut cx = AppContext::new();
        cx.set_message_catalog(Some(std::sync::Arc::new(
            MessageTable::new()
                .with("en", "title", "Files")
                .with(
                    "en",
                    "files",
                    "{count, plural, one {# file} other {# files}}",
                )
                .with("en", "hello", "Hello, {name}")
                .with("zh-cn", "title", "文件")
                .with("zh-cn", "files", "{count} 个文件")
                .with("zh-cn", "hello", "你好，{name}")
                .with("ar", "title", "الملفات")
                .with("ar", "files", "{count} ملفات")
                .with("ar", "hello", "مرحبا {name}"),
        )));
        cx.set_default_locale(Locale::parse("en"));
        let mut signals = None;
        let mounted = cx
            .mount_view_root(document, || {
                let count = signal(1u64);
                let chosen = signal(None::<Locale>);
                signals = Some((count, chosen));
                let name = "Nana";
                if template {
                    view! {
                        <Column>
                            <T id="title" />
                            <T id="files" count={count.get()} />
                            <T id="hello" name={name} />
                            <Column locale="ar"><T id="title" /></Column>
                            <Column locale={chosen}><T id="files" count={count.get()} /></Column>
                        </Column>
                    }
                    .into_any()
                } else {
                    column()
                        .children((
                            t(LocalizedText::new("title")),
                            t(move || LocalizedText::new("files").arg("count", count.get())),
                            t(move || LocalizedText::new("hello").arg("name", name)),
                            column()
                                .children(t(LocalizedText::new("title")))
                                .locale("ar"),
                            column()
                                .children(t(move || {
                                    LocalizedText::new("files").arg("count", count.get())
                                }))
                                .locale(chosen),
                        ))
                        .into_any()
                }
            })
            .unwrap();
        let (count, chosen) = signals.unwrap();
        (cx, mounted.roots()[0], count, chosen)
    };
    let (mut cx_t, root_t, count_t, chosen_t) = mount(true);
    let (mut cx_f, root_f, count_f, chosen_f) = mount(false);
    let before = dump(&cx_t, root_t);
    assert_eq!(before, dump(&cx_f, root_f));
    for shown in ["\"Files\"", "\"1 file\"", "\"Hello, Nana\"", "\"الملفات\""] {
        assert!(before.contains(shown), "{shown} in {before}");
    }

    for (count, chosen) in [(count_t, chosen_t), (count_f, chosen_f)] {
        count.set(2);
        chosen.set(Locale::parse("zh-cn"));
    }
    cx_t.flush_reactive().unwrap();
    cx_f.flush_reactive().unwrap();
    let after = dump(&cx_t, root_t);
    assert_eq!(after, dump(&cx_f, root_f));
    assert!(after.contains("\"2 files\""), "{after}");
    assert!(after.contains("\"2 个文件\""), "the scope moved: {after}");

    cx_t.set_default_locale(Locale::parse("zh-cn"));
    cx_f.set_default_locale(Locale::parse("zh-cn"));
    let switched = dump(&cx_t, root_t);
    assert_eq!(switched, dump(&cx_f, root_f));
    assert!(switched.contains("\"你好，Nana\""), "{switched}");
    assert!(
        switched.contains("\"الملفات\""),
        "a scope of its own keeps it: {switched}"
    );
}

/// Layout authoring has one canonical contract. The Rust preset, the
/// template facade, `Stack::from_layout` with the preset's intent and CSS
/// written from an empty layout state the same intent and produce the same
/// context, participation and layout results, at a wide offer and at one
/// narrower than the content (so the intrinsic contributions take part, not
/// only the final boxes). CSS spells the presets' content-sized length as
/// `shrink`; `fit-content` is a different length that clamps to the offer.
#[test]
fn issue204_row_column_and_css_share_structured_layout_results() {
    use nana_ui::runtime::{
        FormattingContextKind, LayoutStyle, LayoutViewport, MeasureTextShaper, ParticipationKind,
        css,
    };
    use nana_ui_core::{AlignSpec, DisplaySpec, FlexDirection, LengthSpec};
    let preset_intent = |column: bool| {
        let flex = |direction, align, width| LayoutStyle {
            display: Some(DisplaySpec::Flex),
            direction: Some(direction),
            gap: Some(LengthSpec::Px(8.0)),
            align_items: align,
            width: Some(width),
            ..LayoutStyle::default()
        };
        if column {
            LayoutStyle {
                height: Some(LengthSpec::Shrink),
                min_width: Some(LengthSpec::Px(0.0)),
                allow_shrink: true,
                flex_grow: Some(0.0),
                flex_shrink: Some(0.0),
                ..flex(FlexDirection::Column, AlignSpec::Stretch, LengthSpec::Fill)
            }
        } else {
            flex(FlexDirection::Row, AlignSpec::Center, LengthSpec::Shrink)
        }
    };
    let document = DocumentId::new(1).unwrap();
    for column in [false, true] {
        for width in [800.0, 40.0] {
            let mut outputs = Vec::new();
            for author in 0..4 {
                let mut cx = AppContext::new();
                let _mounted = cx
                    .mount_view_root(document, || {
                        let children = (text("first"), text("second"));
                        match (column, author) {
                            (false, 0) => widget(Stack::row(8.0)).children(children).into_any(),
                            (true, 0) => widget(Stack::column(8.0)).children(children).into_any(),
                            (false, 1) => {
                                view! { <Row gap=8><Text>"first"</Text><Text>"second"</Text></Row> }
                                    .into_any()
                            }
                            (true, 1) => {
                                view! { <Column gap=8><Text>"first"</Text><Text>"second"</Text></Column> }
                                    .into_any()
                            }
                            (_, 2) => widget(Stack::from_layout(preset_intent(column)))
                                .children(children)
                                .into_any(),
                            // CSS from an empty layout: nothing comes from a preset.
                            (false, _) => widget(Stack::from_layout(LayoutStyle::default()))
                                .css(css! {display:flex;flex-direction:row;gap:8px;align-items:center;width:shrink;})
                                .children(children)
                                .into_any(),
                            (true, _) => widget(Stack::from_layout(LayoutStyle::default()))
                                .css(css! {display:flex;flex-direction:column;gap:8px;align-items:stretch;width:100%;height:shrink;min-width:0;flex-grow:0;flex-shrink:0;})
                                .children(children)
                                .into_any(),
                        }
                    })
                    .unwrap();
                for _ in 0..4 {
                    let work = cx.take_system_work();
                    cx.resolve_styles(&work.style).unwrap();
                    cx.shape_text(&work.text, &mut MeasureTextShaper).unwrap();
                    cx.layout_document(document, LayoutViewport::new(width, 600.0))
                        .unwrap();
                }
                let world = cx.world();
                let order = world.document_order(document);
                let snapshot: Vec<_> = order
                    .iter()
                    .map(|&id| {
                        let node = world.layout_node(id).unwrap();
                        let result = world.layout_result(id).unwrap();
                        (
                            node.established,
                            node.participation,
                            result.bounds,
                            result.first_baseline,
                            result.last_baseline,
                            result.overflow,
                            result.formatting_context,
                            result.fragments.clone(),
                        )
                    })
                    .collect();
                assert_eq!(snapshot[0].0, Some(FormattingContextKind::Flex));
                assert_eq!(snapshot[1].1, Some(ParticipationKind::FlexItem));
                let intent = world.layout_node(order[0]).unwrap().intent;
                outputs.push((snapshot, intent));
            }
            let at = format!("column {column}, width {width}");
            let (preset, preset_intent) = &outputs[0];
            for (author, (snapshot, intent)) in outputs.iter().enumerate().skip(1) {
                assert_eq!(snapshot, preset, "author {author} ({at})");
                assert!(
                    preset_intent.changed_fields(intent).is_empty(),
                    "author {author} intent ({at}): {:?}",
                    preset_intent.changed_fields(intent)
                );
            }
        }
    }
}

#[test]
fn issue204_grid_css_and_rust_share_tracks_participation_and_fragments() {
    use nana_ui::runtime::{
        FormattingContextKind, LayoutStyle, LayoutViewport, MeasureTextShaper, ParticipationKind,
        css,
    };
    use nana_ui_core::{DisplaySpec, GridTrack, LengthSpec};
    let document = DocumentId::new(1).unwrap();
    let mut outputs = Vec::new();
    for css_path in [false, true] {
        let mut cx = AppContext::new();
        let _view=cx.mount_view_root(document,|| {
            let grid=if css_path {
                widget(Stack::from_layout(LayoutStyle::default())).css(css! {display:grid;grid-template-columns:80px 120px;width:240px;align-items:flex-start;flex-direction:column;})
            } else {
                let mut layout = LayoutStyle {
                    display: Some(DisplaySpec::Grid),
                    width: Some(LengthSpec::Px(240.0)),
                    ..Default::default()
                };
                layout.grid.columns = Some(vec![GridTrack::Px(80.0), GridTrack::Px(120.0)]);
                widget(Stack::from_layout(layout))
            };
            grid.children((text("first"),text("second"))).into_any()
        }).unwrap();
        for _ in 0..4 {
            let work = cx.take_system_work();
            cx.resolve_styles(&work.style).unwrap();
            cx.shape_text(&work.text, &mut MeasureTextShaper).unwrap();
            cx.layout_document(document, LayoutViewport::new(800.0, 600.0))
                .unwrap();
        }
        let world = cx.world();
        let snapshot: Vec<_> = world
            .document_order(document)
            .into_iter()
            .map(|id| {
                let node = world.layout_node(id).unwrap();
                let result = world.layout_result(id).unwrap();
                (
                    node.intent,
                    node.established,
                    node.participation,
                    result.bounds,
                    result.first_baseline,
                    result.last_baseline,
                    result.overflow,
                    result.fragments.clone(),
                )
            })
            .collect();
        assert_eq!(snapshot[0].1, Some(FormattingContextKind::Grid));
        assert_eq!(snapshot[1].2, Some(ParticipationKind::GridItem));
        outputs.push(snapshot);
    }
    for (rust, css) in outputs[0].iter().zip(&outputs[1]) {
        // The style authority treats an omitted direction as Column.
        assert!(
            rust.0.changed_fields(&css.0).is_empty(),
            "grid intent differs"
        );
        assert_eq!(
            (
                &rust.1, &rust.2, &rust.3, &rust.4, &rust.5, &rust.6, &rust.7
            ),
            (&css.1, &css.2, &css.3, &css.4, &css.5, &css.6, &css.7),
            "grid result differs"
        );
    }
}

/// Position and scroll are projections of Foundation capabilities, not
/// layout universes of their own. A ScrollView, a plain box with `overflow`
/// in Rust and the same box in CSS give one scrollport. In each, a sticky
/// header, an absolutely positioned badge and flow content state the same
/// intent and get the same participation, containing block, clip, scroll
/// extent and fragments.
#[test]
fn issue204_position_and_scroll_css_and_rust_share_structured_results() {
    use nana_ui::runtime::view::El;
    use nana_ui::runtime::{
        LayoutStyle, LayoutViewport, MeasureTextShaper, ParticipationKind, ScrollAxes, ScrollView,
        css,
    };
    use nana_ui_core::{LengthSpec, OverflowSpec, PositionSpec};
    let px = |v: f32| Some(LengthSpec::Px(v));
    let scrollport = || LayoutStyle {
        width: px(300.0),
        height: px(200.0),
        ..LayoutStyle::default()
    };
    let content = || LayoutStyle {
        position: PositionSpec::Relative,
        height: px(600.0),
        ..LayoutStyle::default()
    };
    let header = || LayoutStyle {
        position: PositionSpec::Sticky,
        offset_top: px(0.0),
        height: px(24.0),
        ..LayoutStyle::default()
    };
    let badge = || LayoutStyle {
        position: PositionSpec::Absolute,
        offset_top: px(10.0),
        offset_left: px(20.0),
        width: px(50.0),
        height: px(30.0),
        ..LayoutStyle::default()
    };
    let document = DocumentId::new(1).unwrap();
    let mut outputs = Vec::new();
    for author in 0..3 {
        let mut cx = AppContext::new();
        let _mounted = cx
            .mount_view_root(document, || {
                let inner = |content: El<Stack>, header: El<Stack>, badge: El<Stack>| {
                    content.children((header, text("body"), badge))
                };
                match author {
                    0 => widget(ScrollView::new(ScrollAxes::Vertical).with_layout(|l| {
                        *l = scrollport();
                    }))
                    .children(inner(
                        widget(Stack::from_layout(content())),
                        widget(Stack::from_layout(header())),
                        widget(Stack::from_layout(badge())),
                    ))
                    .into_any(),
                    1 => widget(Stack::from_layout(LayoutStyle {
                        overflow_y: OverflowSpec::Scroll,
                        ..scrollport()
                    }))
                    .children(inner(
                        widget(Stack::from_layout(content())),
                        widget(Stack::from_layout(header())),
                        widget(Stack::from_layout(badge())),
                    ))
                    .into_any(),
                    // CSS from empty layouts throughout.
                    _ => widget(Stack::from_layout(LayoutStyle::default()))
                        .css(css! {width:300px;height:200px;overflow-y:scroll;})
                        .children(inner(
                            widget(Stack::from_layout(LayoutStyle::default()))
                                .css(css! {position:relative;height:600px;}),
                            widget(Stack::from_layout(LayoutStyle::default()))
                                .css(css! {position:sticky;top:0;height:24px;}),
                            widget(Stack::from_layout(LayoutStyle::default())).css(
                                css! {position:absolute;top:10px;left:20px;width:50px;height:30px;},
                            ),
                        ))
                        .into_any(),
                }
            })
            .unwrap();
        for _ in 0..4 {
            let work = cx.take_system_work();
            cx.resolve_styles(&work.style).unwrap();
            cx.shape_text(&work.text, &mut MeasureTextShaper).unwrap();
            cx.layout_document(document, LayoutViewport::new(800.0, 600.0))
                .unwrap();
        }
        let world = cx.world();
        let order = world.document_order(document);
        let snapshot: Vec<_> = order
            .iter()
            .map(|&id| {
                let node = world.layout_node(id).unwrap();
                let result = world.layout_result(id).unwrap();
                // Ids differ between mounts only by position in this order.
                let index = |other: Option<StableNodeId>| {
                    other.map(|other| order.iter().position(|id| *id == other))
                };
                (
                    (node.established, node.participation),
                    (result.bounds, result.content_box, result.overflow),
                    (result.scroll_extent, result.scroll_offset),
                    (index(result.clip), index(result.containing_block)),
                    result.formatting_context,
                    result.fragments.clone(),
                )
            })
            .collect();
        let intents: Vec<_> = order
            .iter()
            .map(|&id| world.layout_node(id).unwrap().intent)
            .collect();
        // scrollport, content, header, body, badge
        let part = |i: usize| snapshot[i].0.1;
        assert_eq!(part(2), Some(ParticipationKind::FlexItem));
        assert_eq!(part(4), Some(ParticipationKind::Absolute));
        assert_eq!(
            snapshot[0].2.0.height, 600.0,
            "content scrolls past the port"
        );
        outputs.push((snapshot, intents));
    }
    let (expected, expected_intents) = &outputs[0];
    for (author, (snapshot, intents)) in outputs.iter().enumerate().skip(1) {
        assert_eq!(snapshot, expected, "author {author}");
        for (node, (want, got)) in expected_intents.iter().zip(intents).enumerate() {
            assert!(
                want.changed_fields(got).is_empty(),
                "author {author}, node {node}: {:?}",
                want.changed_fields(got)
            );
        }
    }
}

#[test]
fn issue204_layers_css_and_rust_share_one_overlay_context() {
    use nana_ui::runtime::{
        FormattingContextKind, LayoutStyle, LayoutViewport, MeasureTextShaper, ParticipationKind,
        css,
    };
    use nana_ui_core::{AlignSpec, JustifySpec, LengthSpec};
    let document = DocumentId::new(1).unwrap();
    let mut outputs = Vec::new();
    for css_path in [false, true] {
        let mut cx = AppContext::new();
        let _view = cx
            .mount_view_root(document, || {
                let layers = if css_path {
                    widget(Stack::from_layout(LayoutStyle::default())).css(
                        css! {display:layers;width:240px;justify-items:center;align-items:end;},
                    )
                } else {
                    widget(
                        Stack::layers()
                            .width(LengthSpec::Px(240.0))
                            .justify(JustifySpec::Center)
                            .align(AlignSpec::End),
                    )
                };
                layers
                    .children((text("first"), text("a longer second layer")))
                    .into_any()
            })
            .unwrap();
        for _ in 0..4 {
            let work = cx.take_system_work();
            cx.resolve_styles(&work.style).unwrap();
            cx.shape_text(&work.text, &mut MeasureTextShaper).unwrap();
            cx.layout_document(document, LayoutViewport::new(800.0, 600.0))
                .unwrap();
        }
        let world = cx.world();
        let snapshot: Vec<_> = world
            .document_order(document)
            .into_iter()
            .map(|id| {
                let node = world.layout_node(id).unwrap();
                let result = world.layout_result(id).unwrap();
                (
                    node.established,
                    node.participation,
                    result.bounds,
                    result.overflow,
                    result.fragments.clone(),
                )
            })
            .collect();
        assert_eq!(snapshot[0].0, Some(FormattingContextKind::Layers));
        assert_eq!(snapshot[1].1, Some(ParticipationKind::LayerItem));
        assert_eq!(snapshot[2].1, Some(ParticipationKind::LayerItem));
        // Both layers share the stack's area, each centred across it.
        let (stack, first, second) = (snapshot[0].2, snapshot[1].2, snapshot[2].2);
        assert_eq!(stack.width, 240.0);
        assert!(first.width < second.width);
        for layer in [first, second] {
            assert!((layer.x + layer.width / 2.0 - (stack.x + 120.0)).abs() < 0.01);
            assert!((layer.y + layer.height - (stack.y + stack.height)).abs() < 0.01);
        }
        outputs.push(snapshot);
    }
    assert_eq!(outputs[0], outputs[1], "Rust/CSS parity");
}

#[test]
fn inline_template_and_rust_project_one_paragraph_without_text_wrappers() {
    fn mount(template: bool) -> (AppContext, nana_ui::runtime::MountedView, Signal<String>) {
        let mut cx = AppContext::new();
        let mut state = None;
        let mount = cx
            .mount_view_root(DocumentId::new(1).unwrap(), || {
                let suffix = signal("suffix".to_owned());
                state = Some(suffix);
                if template {
                    view! {<Inline>"prefix " <Button>"Details"</Button> {suffix}</Inline>}
                        .into_any()
                } else {
                    nana_ui::runtime::view::inline()
                        .text("prefix ")
                        .child(button("Details"))
                        .text(suffix)
                        .into_any()
                }
            })
            .unwrap();
        (cx, mount, state.unwrap())
    }
    let (mut a, ma, sa) = mount(true);
    let (mut b, mb, sb) = mount(false);
    let root = ma.roots()[0];
    assert_eq!(dump(&a, root), dump(&b, mb.roots()[0]));
    assert_eq!(a.world().len(), 2);
    let child = a.world().node(root).unwrap().children[0];
    assert_eq!(
        a.world().inline_content(root).unwrap().atoms()[0].node,
        child
    );
    sa.set("changed".to_owned());
    sb.set("changed".to_owned());
    a.flush_reactive().unwrap();
    b.flush_reactive().unwrap();
    assert_eq!(dump(&a, root), dump(&b, mb.roots()[0]));
    assert_eq!(a.world().node(root).unwrap().children[0], child);
    assert_eq!(
        a.world().inline_text(root, false).as_deref(),
        Some("prefix Detailschanged")
    );
}

#[test]
fn inline_spans_are_lightweight_and_static_atomic_entries_stay_in_source_order() {
    let mut cx = AppContext::new();
    let mut text_state = None;
    let mounted=cx.mount_view_root(DocumentId::new(1).unwrap(),|| {
        let suffix=signal("styled".to_owned());text_state=Some(suffix);
        view! {<Inline>"before " <Span style={nana_ui_core::RichSpanStyle::new().size(20.0)}>{suffix}</Span> <Button>"one"</Button>" after " <Button>"two"</Button></Inline>}
    }).unwrap();
    let paragraph = mounted.roots()[0];
    assert_eq!(cx.world().len(), 3);
    assert_eq!(
        cx.world().inline_content(paragraph).unwrap().atoms().len(),
        2
    );
    text_state.unwrap().set("updated".into());
    cx.flush_reactive().unwrap();
    assert!(
        cx.world()
            .inline_text(paragraph, false)
            .unwrap()
            .contains("updatedone after two")
    );
    let second = cx
        .mount_view_root(DocumentId::new(2).unwrap(), || {
            nana_ui::runtime::view::inline()
                .text("a")
                .child(button("one"))
                .text("b")
                .child(button("two"))
        })
        .unwrap();
    assert_eq!(
        cx.world()
            .inline_content(second.roots()[0])
            .unwrap()
            .atoms()
            .iter()
            .map(|atom| atom.offset)
            .collect::<Vec<_>>(),
        vec![1, 5]
    );
}

#[test]
fn a_pickable_thumbnail_binds_from_a_template() {
    use nana_ui::runtime::{Thumbnail, ThumbnailPick};
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let parent = cx.create_component(document, Stack::column(0.0)).unwrap();
    let picks = std::sync::Arc::new(std::sync::Mutex::new(Vec::<ThumbnailPick>::new()));
    let sink = std::sync::Arc::clone(&picks);
    let mounted = cx
        .mount_view(parent.stable_id(), move || {
            let sink = std::sync::Arc::clone(&sink);
            view! {
                <Thumbnail resource="sheet:0" pickable=true intrinsic_size={Some((512, 256))}
                    @pick={move |pick: &ThumbnailPick| sink.lock().unwrap().push(*pick)} />
            }
        })
        .unwrap();
    let thumbnail = Entity::<Thumbnail>::from_stable_id(mounted.roots()[0]);
    assert_eq!(
        cx.read(thumbnail, |t| (t.pickable, t.intrinsic_size))
            .unwrap(),
        (true, Some((512, 256)))
    );
    assert!(
        cx.world()
            .interaction(thumbnail.stable_id())
            .unwrap()
            .pointer_events
    );
    assert!(picks.lock().unwrap().is_empty());
    // the hand-written form takes the same fields
    let _ = nana_ui::runtime::view::thumbnail()
        .resource("sheet:0")
        .pickable(true)
        .intrinsic_size(Some((512, 256)))
        .on_pick(|_: &ThumbnailPick| {});
}

#[test]
fn builtin_icon_and_inline_content_controls_match_hand_written_builders() {
    use nana_ui::runtime::Icons;
    use nana_ui::runtime::view::{action_menu_item, chip, icon, inline_pieces, list_item};

    let (mut cx_t, doc) = (AppContext::new(), DocumentId::new(1).unwrap());
    let mut cx_f = AppContext::new();
    let label = signal("Add".to_owned());
    let t = cx_t
        .mount_view_root(doc, move || {
            view! {
                <Column>
                    <Icon icon={Icons::Add} size={14.0} />
                    <Button><Icon icon={Icons::Search} size={14.0} />{label}</Button>
                    <Text>"hi "<Span style={nana_ui_core::RichSpanStyle::new().size(18.0)}>"big"</Span></Text>
                    <Chip><Icon icon={Icons::Close} />"Tag"</Chip>
                    <ListItem><Icon icon={Icons::Add} />"Row"</ListItem>
                    <ActionMenuItem><Icon icon={Icons::Add} />"Open"</ActionMenuItem>
                    <Button>"Plain"</Button>
                </Column>
            }
        })
        .unwrap();
    let f = cx_f
        .mount_view_root(doc, || {
            column().children((
                icon(Icons::Add).size(14.0),
                button("").inline_children(
                    inline_pieces()
                        .child(icon(Icons::Search).size(14.0))
                        .text("Add"),
                ),
                text("").inline_children(
                    inline_pieces()
                        .text("hi ")
                        .span("big", nana_ui_core::RichSpanStyle::new().size(18.0)),
                ),
                chip("").inline_children(inline_pieces().child(icon(Icons::Close)).text("Tag")),
                list_item("").inline_children(inline_pieces().child(icon(Icons::Add)).text("Row")),
                action_menu_item("")
                    .inline_children(inline_pieces().child(icon(Icons::Add)).text("Open")),
                button("Plain"),
            ))
        })
        .unwrap();
    assert_eq!(dump(&cx_t, t.roots()[0]), dump(&cx_f, f.roots()[0]));
    let kids = &cx_t.world().node(t.roots()[0]).unwrap().children;
    assert!(
        cx_t.world()
            .inline_content(kids[1])
            .is_some_and(|content| !content.atoms().is_empty())
    );
    assert!(cx_t.world().rich_text(kids[2]).is_some());
    assert!(matches!(
        cx_t.world().inline_content(kids[6]),
        Some(nana_ui::runtime::InlineContent::PlainText(_))
    ));
}

#[test]
fn path_text_and_sidebar_row_depth_match_hand_written_builders() {
    use std::sync::Arc;

    use nana_ui::runtime::view::{IntoProp, PropSource, path_text, sidebar_row};
    use nana_ui::runtime::{PathText, SidebarRow};

    let _: fn(u16) -> PropSource<u16> = <u16 as IntoProp<u16>>::into_source;
    let _: fn(u16) -> PropSource<Option<u16>> = <u16 as IntoProp<Option<u16>>>::into_source;
    let _: fn(Option<u16>) -> PropSource<Option<u16>> =
        <Option<u16> as IntoProp<Option<u16>>>::into_source;

    let path_sig = signal(Arc::<str>::from("/tmp/initial/file.rs"));
    let depth_sig = signal(3u16);

    let (mut cx_t, doc) = (AppContext::new(), DocumentId::new(1).unwrap());
    let mut cx_f = AppContext::new();
    let t = cx_t
        .mount_view_root(doc, move || {
            view! {
                <Column>
                    <PathText value="/var/log/nana.log" />
                    <PathText value={path_sig} />
                    <SidebarRow label="Workspace" depth=2 />
                    <SidebarRow label="Nested" depth={depth_sig} />
                </Column>
            }
        })
        .unwrap();
    let f = cx_f
        .mount_view_root(doc, move || {
            column().children((
                path_text("/var/log/nana.log"),
                path_text(path_sig),
                sidebar_row("Workspace").depth(2u16),
                sidebar_row("Nested").depth(depth_sig),
            ))
        })
        .unwrap();

    assert_eq!(dump(&cx_t, t.roots()[0]), dump(&cx_f, f.roots()[0]));

    let kids = cx_t.world().node(t.roots()[0]).unwrap().children.clone();
    let static_path = Entity::<PathText>::from_stable_id(kids[0]);
    let dyn_path = Entity::<PathText>::from_stable_id(kids[1]);
    let static_row = Entity::<SidebarRow>::from_stable_id(kids[2]);
    let dyn_row = Entity::<SidebarRow>::from_stable_id(kids[3]);

    assert_eq!(
        cx_t.read(static_path, |p| p.value.as_ref().to_owned())
            .unwrap(),
        "/var/log/nana.log"
    );
    assert_eq!(
        cx_t.read(dyn_path, |p| p.value.as_ref().to_owned())
            .unwrap(),
        "/tmp/initial/file.rs"
    );
    assert_eq!(cx_t.read(static_row, |r| r.depth).unwrap(), 2);
    assert_eq!(cx_t.read(dyn_row, |r| r.depth).unwrap(), 3);

    path_sig.set(Arc::from("/opt/updated/view.rs"));
    depth_sig.set(5);
    cx_t.flush_reactive().unwrap();
    cx_f.flush_reactive().unwrap();

    assert_eq!(dump(&cx_t, t.roots()[0]), dump(&cx_f, f.roots()[0]));
    assert_eq!(
        cx_t.read(dyn_path, |p| p.value.as_ref().to_owned())
            .unwrap(),
        "/opt/updated/view.rs"
    );
    assert_eq!(cx_t.read(dyn_row, |r| r.depth).unwrap(), 5);
}

#[test]
fn builtin_component_resolves_extracted_code_editor_and_shell_descriptors() {
    use nana_ui::runtime::component_descriptors::builtin_component;

    let rich =
        builtin_component("rich-text-editor").expect("rich-text-editor descriptor should resolve");
    assert_eq!(rich.type_id, "nana.rich-text-editor");
    assert!(rich.compiled);

    let find =
        builtin_component("find-replace-bar").expect("find-replace-bar descriptor should resolve");
    assert_eq!(find.type_id, "nana.find-replace-bar");
    assert!(find.compiled);

    let area = builtin_component("area-layout").expect("area-layout descriptor should resolve");
    assert_eq!(area.type_id, "nana.area-layout");
    assert_eq!(area.required_feature, Some("area-layout"));
    assert_eq!(area.compiled, cfg!(feature = "area-layout"));

    let mut cx = AppContext::new();
    nana_ui::runtime::register_builtins(&mut cx);
    assert_eq!(
        cx.resolve_component_tag("rich-text-editor")
            .map(nana_ui::runtime::ComponentTypeId::as_str),
        Some("nana.rich-text-editor")
    );
    assert_eq!(
        cx.resolve_component_tag("find-replace-bar")
            .map(nana_ui::runtime::ComponentTypeId::as_str),
        Some("nana.find-replace-bar")
    );
    assert_eq!(
        cx.resolve_component_tag("area-layout")
            .map(nana_ui::runtime::ComponentTypeId::as_str),
        cfg!(feature = "area-layout").then_some("nana.area-layout")
    );
}

/// `secure` follows a signal, as the "show password" example in
/// `docs/components/text-input.md` writes it.
#[test]
fn a_show_password_button_switches_the_masked_field() {
    use nana_ui::runtime::TextInput;

    let shown = signal(false);
    let password = signal(String::from("密码"));
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let view = cx
        .mount_view_root(document, move || {
            view! {
                <TextInput label="密码" secure={!shown.get()} v-model={password} />
                <Button @activate={shown.update(|on| *on = !*on)}>"显示密码"</Button>
            }
        })
        .unwrap();
    let input: Entity<TextInput> = Entity::from_stable_id(view.roots()[0]);
    let button = Entity::<nana_ui::runtime::Button>::from_stable_id(view.roots()[1]);
    assert!(cx.read(input, |input| input.secure).unwrap());
    cx.activate_button(button).unwrap();
    cx.flush_reactive().unwrap();
    assert!(!cx.read(input, |input| input.secure).unwrap());
    assert_eq!(password.get_untracked(), "密码");
}
