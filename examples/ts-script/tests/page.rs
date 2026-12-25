//! Pages with TypeScript scripts, driven headless.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use nana_ui::NanaTextShaper;
use nana_ui::runtime::{
    Button, Checkbox, DocumentId, Entity, Icon, IconButton, IconData, IconGlyph, Icons,
    LayoutViewport, MountedView, RuntimeDocument, ScrollOffset, ScrollView, Select, StableNodeId,
    Stack, Text, TextChanged, TextInput,
};
use nana_ui_script::{Bundle, Level, Limits, Reloaded, Script, ScriptBuilder};

mod parts {
    include!(concat!(env!("OUT_DIR"), "/test_script.rs"));
}

struct Stage {
    document: RuntimeDocument,
    shaper: NanaTextShaper,
    script: Script,
    said: Rc<RefCell<Vec<(Level, String)>>>,
    _view: MountedView,
}

impl Stage {
    fn new(builder: ScriptBuilder) -> Self {
        let said = Rc::new(RefCell::new(Vec::new()));
        let hear = Rc::clone(&said);
        let script = builder
            .on_message(move |level, text| hear.borrow_mut().push((level, text.to_owned())))
            .start()
            .unwrap();
        let id = DocumentId::allocate();
        let mut document = RuntimeDocument::new(id);
        let view = document
            .context_mut()
            .mount_view_root(id, || script.view())
            .unwrap();
        let mut stage = Self {
            document,
            shaper: NanaTextShaper::default(),
            script,
            said,
            _view: view,
        };
        stage.settle();
        stage
    }

    /// Frames until nothing changes: a load, its rows, their window.
    fn settle(&mut self) {
        for _ in 0..4 {
            self.document
                .flush(LayoutViewport::new(480.0, 640.0), &mut self.shaper)
                .unwrap();
        }
    }

    fn nodes(&self) -> Vec<StableNodeId> {
        let cx = self.document.context();
        let mut nodes = self._view.roots().to_vec();
        let mut at = 0;
        while at < nodes.len() {
            let node = nodes[at];
            at += 1;
            let children = cx.world().node(node).unwrap().children.to_vec();
            nodes.splice(at..at, children);
        }
        nodes
    }

    fn all<C: nana_ui::runtime::ComponentView, R>(
        &self,
        read: impl Fn(&C) -> R,
    ) -> Vec<(Entity<C>, R)> {
        let cx = self.document.context();
        self.nodes()
            .into_iter()
            .filter_map(|id| {
                let entity = Entity::<C>::from_stable_id(id);
                Some((entity, cx.read(entity, &read).ok()?))
            })
            .collect()
    }

    fn texts(&self) -> Vec<String> {
        let texts = self.all(|text: &Text| text.value.clone());
        texts.into_iter().map(|(_, value)| value).collect()
    }

    fn has(&self, wanted: &str) -> bool {
        self.texts().iter().any(|text| text == wanted)
    }

    fn click(&mut self, label: &str) {
        let buttons = self.all(|button: &Button| button.label.to_string());
        let (button, _) = buttons
            .into_iter()
            .find(|(_, name)| name == label)
            .unwrap_or_else(|| panic!("no button {label}"));
        self.document.context_mut().activate_button(button).unwrap();
        self.settle();
    }

    fn inputs(&self) -> Vec<(Entity<TextInput>, String)> {
        self.all(|input: &TextInput| input.state.value.to_string())
    }

    fn type_into(&mut self, at: usize, value: &str) {
        let input = self.inputs()[at].0;
        self.document
            .context_mut()
            .update_component(input, |field, cx| {
                field.state.replace_value(value);
                cx.emit(TextChanged {
                    value: field.state.value.clone(),
                    selection: field.state.selection,
                });
            })
            .unwrap();
        self.settle();
    }

    fn errors(&self) -> Vec<String> {
        let said = self.said.borrow();
        let errors = said.iter().filter(|(level, _)| *level == Level::Error);
        errors.map(|(_, text)| text.clone()).collect()
    }
}

fn page() -> Stage {
    Stage::new(ts_script::builder())
}

/// The part of the page with icons and Rust components.
fn widgets() -> Stage {
    let builder = Script::builder(parts::BUNDLE, parts::CONTROLS).icon("heart", HEART);
    let mut stage = Stage::new(builder);
    stage.click("组件");
    stage
}

fn parts() -> Stage {
    let limits = Limits {
        call: Duration::from_millis(200),
        ..Limits::default()
    };
    Stage::new(Script::builder(parts::BUNDLE, parts::CONTROLS).limits(limits))
}

#[test]
fn a_page_with_pinia_loads_filters_adds_and_removes() {
    let mut page = page();
    assert_eq!(page.errors(), [""; 0]);
    assert!(page.has("共 1000 项，剩 667 项"), "{:?}", page.texts());
    let rows = page.all(|row: &Checkbox| (row.label.to_string(), row.checked));
    assert!(rows.len() < 40, "only the rows in view: {}", rows.len());
    assert_eq!(rows[0].1, ("第 1 件事".into(), false));
    assert_eq!(rows[2].1, ("第 3 件事".into(), true));

    // `v-model` both ways, and `:disabled` from a computed.
    let add = |page: &Stage| {
        let buttons = page.all(|b: &Button| (b.label.to_string(), b.disabled));
        buttons[0].1.clone()
    };
    assert_eq!(add(&page), ("添加".into(), true));
    page.type_into(0, "写原型");
    assert_eq!(add(&page), ("添加".into(), false));
    page.click("添加");
    assert_eq!(page.inputs()[0].1, "", "the draft was cleared");
    let rows = page.all(|row: &Checkbox| row.label.to_string());
    assert_eq!(rows[0].1, "写原型");
    assert!(page.has("共 1001 项，剩 668 项"));

    // A child's events, with and without arguments.
    page.click("查看");
    assert!(page.has("选中第 1001 项"), "{:?}", page.texts());
    page.click("删除");
    assert!(page.has("共 1000 项，剩 667 项"));

    // A row's checkbox writes the store's object.
    let row = page.all(|_: &Checkbox| ())[0].0;
    page.document.context_mut().toggle_checkbox(row).unwrap();
    page.settle();
    assert!(page.has("共 1000 项，剩 666 项"), "{:?}", page.texts());

    page.type_into(1, "999");
    assert_eq!(page.all(|_: &Checkbox| ()).len(), 1);
    page.type_into(1, "没有");
    assert!(page.has("没有匹配的待办"));
    assert_eq!(page.errors(), [""; 0]);
}

#[test]
fn components_slots_models_and_injection_work_as_in_vue() {
    let mut parts = parts();
    assert_eq!(parts.errors(), [""; 0]);
    let texts = parts.texts();
    for wanted in [
        "1",
        "NANA",
        "标题!",
        "0:a",
        "1:b",
        "默认脚注",
        "动态件false",
        "badge mounted",
    ] {
        assert!(
            texts.iter().any(|text| text == wanted),
            "{wanted}: {texts:?}"
        );
    }
    // `defineModel`, a prop's default, `watch` and `nextTick`.
    parts.click("+1");
    parts.click("+1");
    assert!(parts.has("3"));
    assert!(
        parts.has("badge mounted|count 2|count 3"),
        "{:?}",
        parts.texts()
    );
    let step = parts.all(|b: &Button| (b.label.to_string(), b.disabled));
    assert_eq!(step[0].1, ("+1".into(), true), "`max` was reached");
    // The branch that read `user.name` goes before it could run with null.
    parts.click("离开");
    assert!(parts.has("nobody"));
    parts.click("交换");
    assert!(parts.has("0:b") && parts.has("1:a"), "{:?}", parts.texts());
    assert_eq!(parts.errors(), [""; 0]);
}

#[test]
fn values_reach_fields_by_their_type() {
    let mut parts = parts();
    let options = parts.all(|select: &Select| {
        let options = select.options.iter();
        let options: Vec<_> = options
            .map(|option| (option.value.to_string(), option.label.to_string()))
            .collect();
        (options, select.value.as_deref().map(str::to_owned))
    });
    let wanted = vec![("x".into(), "甲".into()), ("y".into(), "y".into())];
    assert_eq!(options[0].1, (wanted, Some("x".into())));
    // `undefined` is the field's own default, for text and for a flag.
    let label = |parts: &Stage| {
        let found = parts.all(|input: &TextInput| (input.label.clone(), input.disabled));
        found[0].1.clone()
    };
    assert_eq!(label(&parts), (None, false));
    parts.click("提示");
    assert_eq!(label(&parts), (Some("提示".into()), true));
}

static HEART_DATA: IconData = IconData {
    name: "heart",
    shapes: &[],
    svg: "<svg/>",
};
/// An icon of the application's own.
const HEART: Icon = Icon::from_data(&HEART_DATA);

#[test]
fn icons_go_by_their_names() {
    let mut page = widgets();
    assert_eq!(page.errors(), [""; 0]);
    let glyphs = |page: &Stage| -> Vec<_> {
        let found = page.all(|glyph: &IconGlyph| (glyph.icon.name(), glyph.size));
        found.into_iter().map(|(_, glyph)| glyph).collect()
    };
    let search = (Icons::Search.name(), 20.0);
    let before = glyphs(&page);
    assert!(before.contains(&search), "{before:?}");
    assert!(before.iter().any(|(name, _)| *name == "heart"));

    // A name a script works out.
    let toggle = |page: &Stage| page.all(|b: &IconButton| b.icon)[0];
    let (button, icon) = toggle(&page);
    assert_eq!(icon, Icons::ChevronRight);
    let cx = page.document.context_mut();
    cx.activate_icon_button(button).unwrap();
    page.settle();
    assert_eq!(toggle(&page), (button, Icons::ChevronDown));
    let settings = page.all(|b: &Button| (b.label.to_string(), b.icon));
    assert!(
        settings
            .iter()
            .any(|(_, b)| *b == ("设置".into(), Some(Icons::Settings)))
    );

    // One no icon has says where it is; the icon stays.
    page.click("写错图标");
    assert_eq!(glyphs(&page), before);
    let errors = page.errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].contains("Widgets.vue:17:") && errors[0].contains("\"herat\" as `icon`"),
        "{errors:?}"
    );
}

#[test]
fn rust_components_take_values_events_models_and_slots() {
    let mut page = widgets();
    assert_eq!(page.errors(), [""; 0]);
    for wanted in [
        "第 1 局",
        "Nana 1分",
        "打开 0 次",
        "未选",
        "乙 9点！",
        "说明",
        "3 星",
    ] {
        assert!(page.has(wanted), "{wanted}: {:?}", page.texts());
    }
    let icons = |page: &Stage| {
        let picks = page.all(|b: &Button| (b.label.to_string(), b.icon));
        let picks = picks.into_iter().filter(|(_, (label, _))| label == "选择");
        picks.map(|(_, (_, icon))| icon).collect::<Vec<_>>()
    };
    // The default, and a name.
    assert_eq!(icons(&page), [Some(Icons::Sparkles), Some(Icons::Search)]);

    // An event with a value of the application's.
    page.click("选择");
    assert!(
        page.has("Nana 1") && page.has("打开 1 次"),
        "{:?}",
        page.texts()
    );
    // What is bound changes in place, its slots with it.
    page.click("得分");
    assert!(
        page.has("Nana 2分") && page.has("第 2 局"),
        "{:?}",
        page.texts()
    );
    assert!(page.has("打开 1 次"), "it was built again");
    // A plain parameter builds it again.
    page.click("换单位");
    assert!(page.has("Nana 2局"), "{:?}", page.texts());
    assert!(!page.has("打开 1 次"));

    page.click("评分 3");
    page.click("评分 4");
    assert!(page.has("5 星"), "{:?}", page.texts());
    assert_eq!(page.errors(), [""; 0]);

    page.click("写错分数");
    assert!(page.has("Nana 2局"), "the last good value stays");
    let errors = page.errors();
    assert!(
        !errors.is_empty()
            && errors
                .iter()
                .all(|e| e.contains("Widgets.vue:21:") && e.contains("as `player`")),
        "{errors:?}"
    );
    page.click("收起卡片");
    assert!(!page.has("Nana 2局") && page.has("乙 9点！"));
}

#[test]
fn timers_failed_calls_errors_and_endless_loops_leave_the_page_running() {
    let mut parts = parts();
    parts.click("失败");
    let log = "badge mounted|the host has no capability `missing`";
    assert!(parts.has(log), "{:?}", parts.texts());
    parts.click("稍后");
    let began = Instant::now();
    while !parts.has(&format!("{log}|later")) {
        assert!(began.elapsed() < Duration::from_secs(5), "no timer");
        std::thread::sleep(Duration::from_millis(2));
        parts.settle();
    }
    assert_eq!(parts.errors(), [""; 0]);
    parts.click("抛错");
    assert!(
        parts.errors()[0].contains("on purpose"),
        "{:?}",
        parts.errors()
    );
    parts.click("死循环");
    assert_eq!(parts.errors().len(), 2, "{:?}", parts.errors());
    parts.click("+1");
    assert!(parts.has("2"));
}

fn edited(bundle: Bundle, from: &str, to: &str, scripts: bool) -> Bundle {
    let edit = |text: &str| {
        assert!(text.contains(from), "{from}");
        text.replace(from, to).into()
    };
    if scripts {
        let scripts = edit(&bundle.scripts);
        Bundle { scripts, ..bundle }
    } else {
        let templates = edit(&bundle.templates);
        Bundle {
            templates,
            ..bundle
        }
    }
}

#[test]
fn a_template_edit_keeps_every_instance_and_a_script_edit_its_data() {
    let mut page = page();
    page.type_into(0, "草稿");
    page.click("查看");
    page.type_into(1, "99");

    let bundle = edited(ts_script::ui::BUNDLE, "选中第 ", "正在看第 ", false);
    assert_eq!(
        page.script.reload(bundle.clone()).unwrap(),
        Reloaded::Templates
    );
    page.settle();
    assert!(page.has("正在看第 1 项"), "{:?}", page.texts());
    assert_eq!(page.inputs()[0].1, "草稿");
    assert_eq!(page.inputs()[1].1, "99");
    assert!(
        page.texts()[0].starts_with("共 19 项"),
        "{:?}",
        page.texts()
    );

    // A changed store: its state, and the page's, are put back.
    let bundle = edited(bundle, "unshift", "push", true);
    assert_eq!(
        page.script.reload(bundle.clone()).unwrap(),
        Reloaded::Scripts
    );
    page.settle();
    assert_eq!(page.inputs()[0].1, "草稿");
    assert!(page.has("正在看第 1 项"), "{:?}", page.texts());
    assert_eq!(
        page.script.reload(bundle.clone()).unwrap(),
        Reloaded::Unchanged
    );

    // A script that does not run leaves the old one.
    let broken = Bundle {
        scripts: "throw new Error('no')".into(),
        ..bundle
    };
    assert!(
        page.script
            .reload(broken)
            .unwrap_err()
            .to_string()
            .contains("no")
    );
    page.type_into(1, "998");
    assert_eq!(page.all(|_: &Checkbox| ()).len(), 1);
    assert_eq!(page.errors(), [""; 0]);
}

/// The page with `edits` made in its styles, as `npm run dev` hands it over.
fn styled(edits: &[(&str, &str)]) -> Bundle {
    let mut styles = include_str!("../dist/manifest.json").to_owned();
    for (from, to) in edits {
        assert!(styles.contains(from), "{from}");
        styles = styles.replacen(from, to, 1);
    }
    Bundle {
        styles: styles.into(),
        ..ts_script::ui::BUNDLE
    }
}

type Look = (String, Option<f32>, String);

/// Every stack's gap, opacity and padding; the first is around the page.
fn stacks(page: &Stage) -> Vec<(Entity<Stack>, Look)> {
    let found = page.all(|_: &Stack| ()).into_iter();
    let look = |entity: Entity<Stack>| {
        let world = page.document.context().world();
        let layout = &world.node_style(entity.stable_id()).unwrap().layout;
        let text = |of: &dyn std::fmt::Debug| format!("{of:?}");
        (text(&layout.gap), layout.opacity, text(&layout.padding))
    };
    found.map(|(entity, ())| (entity, look(entity))).collect()
}

const PAGE: &str = ".page {\\n  gap: 12px;";

#[test]
fn a_style_edit_keeps_elements_and_an_error_the_styles_before() {
    let mut page = page();
    let built = stacks(&page);
    // What `main.rs` does before it shows anything: styles that can change.
    page.script.reload(styled(&[])).unwrap();
    page.settle();
    let before = stacks(&page);
    let looks = |stacks: &[(Entity<Stack>, Look)]| -> Vec<Look> {
        stacks.iter().map(|(_, look)| look.clone()).collect()
    };
    assert_eq!(looks(&built), looks(&before), "the same as the build's");

    page.type_into(0, "草稿");
    let input = page.inputs()[0].0;
    let edit = styled(&[
        (PAGE, ".page {\\n  gap: 30px;"),
        ("opacity: 0.5", "opacity: 0.25"),
    ]);
    let calls = page.script.calls();
    assert_eq!(page.script.reload(edit.clone()).unwrap(), Reloaded::Styles);
    page.settle();
    let after = stacks(&page);
    let ids = |stacks: &[(Entity<Stack>, Look)]| -> Vec<_> {
        stacks.iter().map(|(entity, _)| *entity).collect()
    };
    assert_eq!(ids(&before), ids(&after), "no element was built again");
    assert_eq!(page.inputs()[0], (input, "草稿".into()));
    assert_eq!(page.script.calls(), calls, "JS had no part in it");
    assert!(after[1].1.0.contains("30"), "{:?}", after[1]);
    let faded = |stacks: &[(Entity<Stack>, Look)]| {
        stacks
            .iter()
            .filter(|(_, look)| look.1 == Some(0.25))
            .count()
    };
    assert!(faded(&after) > 0 && faded(&before) == 0);
    assert_eq!(page.script.reload(edit).unwrap(), Reloaded::Unchanged);
    // A class switched on later uses the edited rule.
    let row = page.all(|_: &Checkbox| ())[0].0;
    page.document.context_mut().toggle_checkbox(row).unwrap();
    page.settle();
    assert_eq!(faded(&stacks(&page)), faded(&after) + 1);

    // `App.vue:45`, not the line in the stylesheet.
    let line = include_str!("../ui/App.vue")
        .lines()
        .position(|line| line.contains("gap: 12px"))
        .unwrap()
        + 1;
    let shown = stacks(&page);
    let wrong = styled(&[("gap: 12px;", "gap: calc(1px;")]);
    let error = page.script.reload(wrong).unwrap_err().to_string();
    assert!(error.contains(&format!("App.vue:{line}: ")), "{error}");
    page.settle();
    assert_eq!(shown, stacks(&page));
    assert_eq!(page.errors(), [""; 0]);
}

#[test]
fn new_classes_and_motion_arrive_without_a_build() {
    let mut page = page();
    page.script.reload(styled(&[])).unwrap();
    page.settle();
    page.type_into(0, "草稿");
    page.click("查看");

    // The template and the styles of one save.
    let edits = [
        (
            PAGE,
            ".wide {\\n  gap: 40px;\\n}\\n.page {\\n  gap: 12px;\\n  transition: opacity 1ms;",
        ),
        ("\"page\"", "\"page\", \"wide\""),
        (
            "\"inline\": []",
            "\"inline\": [\"padding: 7px; opacity: 0.75\"]",
        ),
    ];
    let used = [
        (
            "k:[\"page\"]",
            "k:[\"page\"],y:\"padding: 7px; opacity: 0.75\"",
        ),
        ("k:[\"bar\"]", "k:[\"wide\"]"),
    ];
    let mut bundle = styled(&edits);
    for (from, to) in used {
        bundle = edited(bundle, from, to, false);
    }
    assert_eq!(page.script.reload(bundle).unwrap(), Reloaded::Templates);
    page.settle();
    let found = stacks(&page);
    assert!(found[1].1.2.contains('7'), "the attribute wins: {found:?}");
    assert_eq!(found[1].1.1, Some(0.75));
    assert!(found[2].1.0.contains("40"), "{found:?}");
    assert_eq!(page.inputs()[0].1, "草稿");
    assert!(page.has("选中第 1 项"));

    // What the runtime takes as code stays as it was, and says so.
    let query = "@media (min-width: 1px) { .page { gap: 99px; } }\\n.page {\\n  gap: 12px;";
    page.script.reload(styled(&[(PAGE, query)])).unwrap();
    page.settle();
    assert!(!stacks(&page).iter().any(|(_, look)| look.0.contains("99")));
    let said = page.said.borrow();
    let warned = |(level, text): &(Level, String)| {
        *level == Level::Warn && text.contains("App.vue") && text.contains("`@media`")
    };
    assert!(said.iter().any(warned), "{said:?}");
}

#[test]
fn scrolling_calls_js_only_for_rows_that_come_into_view() {
    let mut page = page();
    let lists = page.all(|_: &ScrollView| ());
    let list = lists[0].0;
    let scroll = |page: &mut Stage, y: f32| {
        let before = page.script.calls();
        let cx = page.document.context_mut();
        cx.scroll_to(list, ScrollOffset { x: 0.0, y }).unwrap();
        page.settle();
        page.script.calls() - before
    };
    // One row's height at a time; four rows are built ahead.
    assert_eq!(scroll(&mut page, 1.0), 0);
    scroll(&mut page, 320.0);
    // A row is a block and its component: opened and closed with it.
    let calls = scroll(&mut page, 352.0);
    assert!((1..=6).contains(&calls), "one row out, one in: {calls}");
    assert_eq!(page.errors(), [""; 0]);
}

#[test]
fn unmounting_and_dropping_a_script_leaves_nothing_behind() {
    let before = nana_ui::runtime::view::task_count();
    let page = page();
    drop(page);
    assert_eq!(nana_ui::runtime::view::task_count(), before);
}
