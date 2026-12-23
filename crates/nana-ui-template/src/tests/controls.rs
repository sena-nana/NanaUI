//! The controls that take input, scroll or show many rows.

use nana_ui_input::PointerPhase;
use nana_ui_runtime::{
    Button, ComponentView, Entity, Icons, Select, StableNodeId, Switch, Table, TableRow, TextArea,
    TextInput,
};
use nana_ui_widgets::RangeField;
use serde_json::{Value, json};

use super::interactions::{Shown, active, parse_active};
use super::{Stage, file, host, refused_at};
use crate::limits::{MAX_TEXT_BYTES, VIRTUAL_ROWS_BUILT};
use crate::{DiagnosticKind, InstanceError, Limits, Template};

impl Shown {
    fn all<C: ComponentView>(&self) -> Vec<Entity<C>> {
        let context = self.stage.document.context();
        self.stage
            .nodes(self.root)
            .into_iter()
            .map(Entity::<C>::from_stable_id)
            .filter(|entity| context.read(*entity, |_| ()).is_ok())
            .collect()
    }

    fn one<C: ComponentView>(&self) -> Entity<C> {
        match self.all::<C>().as_slice() {
            [one] => *one,
            all => panic!("{} of them", all.len()),
        }
    }

    fn read<C: ComponentView, R>(&self, read: impl FnOnce(&C) -> R) -> R {
        let context = self.stage.document.context();
        context.read(self.one::<C>(), read).unwrap()
    }

    fn press(&mut self, id: StableNodeId) {
        self.stage.click(id);
    }

    fn warnings(&self, template: &Template) -> Vec<String> {
        let found = template.take_warnings();
        found.into_iter().map(|one| one.message).collect()
    }
}

fn sent(name: &str, args: Value) -> Vec<(String, Vec<Value>)> {
    vec![(name.to_owned(), args.as_array().unwrap().clone())]
}

#[test]
fn a_button_has_an_icon_and_can_be_off() {
    let mut allow = active();
    allow.icon("play", Icons::Close).unwrap();
    let parse = |markup: &str| Template::parse(&file(markup), &Limits::default(), &allow);
    let template = parse(
        "<Button label=\"Go\" :icon=\"asset.icon\" kind=\"primary\" :disabled=\"asset.off\" \
         @click=\"open(asset.id)\"/>",
    )
    .unwrap();
    let data = |icon: &str, off: bool| json!({ "asset": { "id": 7, "icon": icon, "off": off } });
    let mut shown = Shown::try_new(&template, data("play", false), &json!({})).unwrap();
    assert!(shown.read(|button: &Button| button.icon == Some(Icons::Close)));
    let button = shown.one::<Button>().stable_id();
    shown.press(button);
    assert_eq!(shown.sent(), sent("open", json!([7])));

    shown.instance.update(data("nope", true)).unwrap();
    shown.stage.settle();
    assert!(shown.read(|button: &Button| button.icon.is_none() && button.disabled));
    shown.press(button);
    assert!(shown.sent().is_empty());
    assert_eq!(shown.warnings(&template).len(), 1);

    for wrong in [
        "<Button icon=\"nope\"/>",
        "<Button kind=\"loud\"/>",
        "<Button>Go</Button>",
        "<Button @change=\"open\"/>",
        "<Button v-model=\"state.on\"/>",
    ] {
        assert_eq!(
            parse(wrong).err().map(|found| found.len()),
            Some(1),
            "{wrong}"
        );
    }
    assert!(allow.icon("a b", Icons::Close).is_err());
}

#[test]
fn text_goes_to_the_state_and_no_further_than_fits() {
    let mut shown = Shown::new(
        "<Column><TextInput v-model=\"state.q\" placeholder=\"Find\" label=\"Find\" \
         @change=\"filter(state.q, $event)\" @submit=\"open($event)\"/>\
         <Text>{{ state.q }}</Text></Column>",
        json!({}),
        &json!({ "q": "a" }),
    );
    let input = shown.one::<TextInput>().stable_id();
    shown.press(input);
    shown.stage.key("End");
    shown.stage.type_text("b");
    assert_eq!(shown.instance.state()["q"], "ab");
    assert_eq!(shown.sent(), sent("filter", json!(["ab", "ab"])));
    shown.stage.key("Enter");
    assert_eq!(shown.sent(), sent("open", json!(["ab"])));

    // What the state cannot hold does not stay in the field either, also
    // when nothing of it could be kept.
    for _ in 0..2 {
        shown.stage.type_text(&"é".repeat(MAX_TEXT_BYTES));
        let kept = shown.instance.state()["q"].as_str().unwrap().to_owned();
        assert!(kept.len() <= MAX_TEXT_BYTES && kept.len() > MAX_TEXT_BYTES - 2);
        assert_eq!(
            shown.read(|input: &TextInput| input.state.value.to_string()),
            kept
        );
    }
    shown.instance.reset_state(&json!({ "q": 5 })).unwrap();
    shown.stage.settle();
    assert_eq!(
        shown.read(|input: &TextInput| input.state.value.to_string()),
        "5"
    );
}

#[test]
fn enter_in_a_text_area_submits_only_where_asked() {
    for (submit, value) in [("", "x\n"), ("@submit=\"open($event)\"", "x")] {
        let mut shown = Shown::new(
            &format!("<TextArea v-model=\"state.q\" {submit}/>"),
            json!({}),
            &json!({}),
        );
        let area = shown.one::<TextArea>().stable_id();
        shown.press(area);
        shown.stage.type_text("x");
        shown.stage.key("Enter");
        assert_eq!(shown.instance.state()["q"], value);
        assert_eq!(shown.sent().len(), usize::from(!submit.is_empty()));
    }
}

#[test]
fn switches_and_choices_write_the_state() {
    let mut shown = Shown::new(
        "<Column><Switch label=\"On\" v-model=\"state.on\" @change=\"flip($event)\"/>\
         <Segmented :options=\"asset.tabs\" v-model=\"state.tab\" @change=\"pick(state.tab)\"/>\
         </Column>",
        json!({ "asset": { "tabs": [
            { "value": "a", "label": "First" }, "b", 3, { "value": "d", "disabled": true }
        ] } }),
        &json!({ "tab": "a", "on": false }),
    );
    let switch = shown.one::<Switch>().stable_id();
    shown.press(switch);
    assert_eq!(shown.instance.state()["on"], true);
    assert_eq!(shown.sent(), sent("flip", json!([true])));
    shown.click("b");
    assert_eq!(shown.sent(), sent("pick", json!(["b"])));
    shown.click("3");
    assert_eq!(shown.instance.state()["tab"], "3");
    shown.sent();
    shown.click("d");
    assert!(shown.sent().is_empty());
    // Other options.
    let data = json!({ "asset": { "tabs": ["x", "3"] } });
    shown.instance.update(data).unwrap();
    shown.stage.settle();
    shown.click("x");
    assert_eq!(shown.instance.state()["tab"], "x");
}

#[test]
fn a_select_offers_what_the_file_or_the_data_says() {
    let mut shown = Shown::new(
        "<Select options='[\"a\", { \"value\": \"b\", \"label\": \"Bee\" }]' \
         v-model=\"state.tab\" placeholder=\"Pick\" @change=\"pick($event)\"/>",
        json!({}),
        &json!({}),
    );
    let select = shown.one::<Select>().stable_id();
    let labels = shown.read(|select: &Select| {
        assert!(select.value.is_none());
        let labels = select.options.iter().map(|option| option.label.to_string());
        labels.collect::<Vec<_>>()
    });
    assert_eq!(labels, ["a", "Bee"]);
    shown.press(select);
    shown.stage.key("ArrowDown");
    shown.stage.key("End");
    shown.stage.key("Enter");
    assert_eq!(shown.instance.state()["tab"], "b");
    assert_eq!(shown.sent(), sent("pick", json!(["b"])));
    assert_eq!(
        shown
            .read(|select: &Select| select.value.clone())
            .as_deref(),
        Some("b")
    );
}

#[test]
fn a_slider_writes_while_dragged_and_tells_when_done() {
    let mut shown = Shown::new(
        "<Slider v-model=\"state.n\" min=\"0\" :max=\"asset.max\" step=\"10\" label=\"Size\" \
         @change=\"size($event)\"/>",
        json!({ "asset": { "max": 100 } }),
        &json!({ "n": 20 }),
    );
    let value = |shown: &Shown| shown.read(|slider: &RangeField| slider.value);
    assert_eq!(value(&shown), 20.0);
    let slider = shown.one::<RangeField>().stable_id();
    let at = shown
        .stage
        .document
        .context()
        .world()
        .layout_box(slider)
        .unwrap();
    let y = at.y + at.height - 8.0;
    shown
        .stage
        .pointer(PointerPhase::Down, at.x + at.width / 2.0, y);
    shown
        .stage
        .pointer(PointerPhase::Move, at.x + at.width - 1.0, y);
    let live = shown.instance.state()["n"].as_f64().unwrap();
    assert!(live > 50.0 && live == value(&shown), "{live}");
    assert!(shown.sent().is_empty());
    shown
        .stage
        .pointer(PointerPhase::Up, at.x + at.width - 1.0, y);
    assert_eq!(shown.sent(), sent("size", json!([live])));
    // The value is held inside bounds that come after it.
    let data = json!({ "asset": { "max": 30 } });
    shown.instance.update(data).unwrap();
    shown.stage.settle();
    assert_eq!(value(&shown), 30.0);
}

#[test]
fn a_table_shows_fields_and_sends_its_rows() {
    let markup = "<Table columns='[{ \"key\": \"name\", \"label\": \"Name\" }, \
                  { \"key\": \"size\", \"width\": 80, \"align\": \"end\" }]' \
                  :rows=\"asset.files\" @click=\"open($event.name)\"/>";
    let mut shown = Shown::new(
        markup,
        json!({ "asset": { "files": [{ "name": "a", "size": 1 }, { "name": "b" }] } }),
        &json!({}),
    );
    assert_eq!(shown.texts(), ["Name", "size", "a", "1", "b"]);
    let boxed = |text| {
        let world = shown.stage.document.context().world();
        world.layout_box(shown.node(text)).unwrap()
    };
    let (name, size, a, one) = (boxed("Name"), boxed("size"), boxed("a"), boxed("1"));
    assert_eq!((name.x, size.x, a.y), (a.x, one.x, one.y));
    assert_eq!((name.width, one.width), (220.0, 80.0));
    assert!(a.y >= name.y + 32.0);
    shown.click("Name");
    assert!(shown.sent().is_empty());
    shown.click("b");
    assert_eq!(shown.sent(), sent("open", json!(["b"])));
    let table = shown.one::<Table>();
    // Same number of rows: the cells follow, nothing is built again.
    for (files, same) in [
        (json!([{ "name": "c" }, { "name": "d", "size": 2 }]), true),
        (json!([{ "name": "e" }]), false),
    ] {
        let data = json!({ "asset": { "files": files } });
        shown.instance.update(data).unwrap();
        shown.stage.settle();
        assert_eq!(shown.one::<Table>() == table, same);
        assert_eq!(shown.all::<TableRow>().len(), if same { 3 } else { 2 });
    }
    assert_eq!(shown.texts(), ["Name", "size", "e"]);
}

const LIST: &str = "<VirtualList row-height=\"20\" class=\"list\">\
                    <Text v-for=\"(n, at) in asset.rows\" :key=\"n\">{{ at }}:{{ n }}</Text>\
                    </VirtualList>";

fn styled(markup: &str, css: &str) -> Template {
    let source = format!("{}<style>{css}</style>", file(markup));
    parse_active(&source).unwrap_or_else(|found| panic!("{source}: {found:?}"))
}

#[test]
fn a_virtual_list_builds_what_is_in_view() {
    let rows =
        |from: usize| json!({ "asset": { "rows": (from..from + 5_000).collect::<Vec<_>>() } });
    let template = styled(LIST, ".list { height: 200px }");
    let mut shown = Shown::try_new(&template, rows(0), &json!({})).unwrap();
    let texts = shown.texts();
    assert_eq!(texts[0], "0:0");
    assert!((10..=20).contains(&texts.len()), "{}", texts.len());
    shown.instance.update(rows(7)).unwrap();
    shown.stage.settle();
    assert_eq!(shown.texts()[0], "0:7");

    // However high it is made, or if nothing gives it a height, it ends.
    for css in [
        "",
        ".list { height: 2000px }",
        ".list { flex: none; height: auto }",
    ] {
        for markup in [
            LIST.to_owned(),
            format!("<Scroll>{LIST}</Scroll>"),
            format!("<Column><Row>{LIST}</Row></Column>"),
        ] {
            let template = styled(&markup, css);
            let shown = Shown::try_new(&template, rows(0), &json!({})).unwrap();
            let built = shown.texts().len();
            assert!(
                (1..=VIRTUAL_ROWS_BUILT).contains(&built),
                "{css} {markup}: {built}"
            );
        }
    }
}

#[test]
fn rows_of_a_virtual_list_count_as_many_as_there_can_be() {
    let row = |cells: usize| {
        format!(
            "<VirtualList row-height=\"40\"><Row v-for=\"r in asset.rows\" :key=\"r.id\">\
             <Text v-for=\"n in r.cells\" :key=\"n\">x</Text>{}</Row></VirtualList>",
            "<Text>y</Text>".repeat(cells)
        )
    };
    let template = |markup: &str| parse_active(&file(markup)).unwrap();
    let data = |wide: usize| {
        let rows: Vec<_> = (0..5_000)
            .map(|id| {
                // One heavy stretch in the middle.
                let cells = if (2_000..2_000 + wide).contains(&id) {
                    90
                } else {
                    1
                };
                json!({ "id": id, "cells": (0..cells).collect::<Vec<_>>() })
            })
            .collect();
        json!({ "asset": { "rows": rows } })
    };
    let few = template(&row(1));
    assert!(Shown::try_new(&few, data(10), &json!({})).is_ok());
    assert!(few.node_count(&data(0)) < 1_000);
    let over = Shown::try_new(&few, data(100), &json!({})).err();
    assert_eq!(over, Some(InstanceError::TooManyNodes { limit: 5_000 }));
    let over = Shown::try_new(&template(&row(60)), data(0), &json!({})).err();
    assert_eq!(over, Some(InstanceError::TooManyNodes { limit: 5_000 }));
}

#[test]
fn scroll_holds_a_page_of_things() {
    let template = styled(
        "<Scroll class=\"p\"><Text v-for=\"n in asset.rows\" :key=\"n\">{{ n }}</Text></Scroll>",
        ".p { height: 100px; gap: 4px }",
    );
    let data = json!({ "asset": { "rows": (0..50).collect::<Vec<_>>() } });
    let shown = Shown::try_new(&template, data, &json!({})).unwrap();
    assert_eq!(shown.texts().len(), 50);
    let world = shown.stage.document.context().world();
    let frame = world.layout_box(shown.root).unwrap();
    assert_eq!(frame.height, 100.0);
}

#[test]
fn controls_are_refused_where_nothing_can_come_of_them() {
    for name in [
        "Button",
        "TextInput",
        "TextArea",
        "Switch",
        "Select",
        "Segmented",
        "Slider",
    ] {
        let source = file(&format!("<Column>\n<{name}/></Column>"));
        refused_at(&source, DiagnosticKind::UnknownElement, 2, 1);
        assert!(parse_active(&source).is_ok(), "{name}");
    }
    let mut allow = host();
    let clash = crate::Component::new("Table", |_| unreachable!());
    assert!(allow.component(clash).is_err());
}

#[test]
fn malformed_controls_are_refused_once_and_in_place() {
    use DiagnosticKind::{Attribute, Syntax};
    let many = format!("<Select options='{}'/>", json!(vec!["a"; 501]));
    let deep = format!("<Select options='{}'/>", "[".repeat(5_000));
    for (markup, kind, column) in [
        ("<Select options=\"a, b\"/>", Attribute, 9),
        ("<Select options='{\"a\":1}'/>", Attribute, 9),
        ("<Select options='[null]'/>", Attribute, 9),
        ("<Select options='[\"a\",\"a\"]'/>", Attribute, 9),
        (many.as_str(), Attribute, 9),
        (deep.as_str(), Attribute, 9),
        ("<Table columns='[{\"label\":\"a\"}]'/>", Attribute, 8),
        (
            "<Table columns='[{\"key\":\"a\",\"width\":-1}]'/>",
            Attribute,
            8,
        ),
        (
            "<Table columns='[{\"key\":\"a\",\"align\":\"up\"}]'/>",
            Attribute,
            8,
        ),
        ("<Table rows=\"[]\"/>", Attribute, 8),
        ("<Slider min=\"low\"/>", Attribute, 9),
        (
            "<VirtualList><Text v-for=\"n in asset\" :key=\"n\"/></VirtualList>",
            Attribute,
            1,
        ),
        ("<VirtualList row-height=\"20\"/>", Syntax, 1),
        (
            "<VirtualList row-height=\"20\"><Text>a</Text></VirtualList>",
            Syntax,
            1,
        ),
        (
            "<VirtualList row-height=\"2\"><Text v-for=\"n in asset\" :key=\"n\"/></VirtualList>",
            Attribute,
            14,
        ),
        (
            "<VirtualList row-height=\"1e999\"><Text v-for=\"n in asset\" :key=\"n\"/></VirtualList>",
            Attribute,
            14,
        ),
        (
            "<VirtualList :row-height=\"asset\"><Text v-for=\"n in asset\" :key=\"n\"/></VirtualList>",
            Attribute,
            14,
        ),
        ("<Scroll row-height=\"20\"/>", Attribute, 9),
        ("<Inline>a<Button/></Inline>", Syntax, 10),
        ("<Inline>a<Scroll/></Inline>", Syntax, 10),
    ] {
        let found = match parse_active(&format!("<template>\n{markup}</template>")) {
            Ok(_) => panic!("accepted: {markup}"),
            Err(found) => found,
        };
        assert!(
            matches!(found.as_slice(), [one]
                if one.kind == kind && (one.line, one.column) == (2, column)),
            "{markup}: {found:#?}"
        );
    }
}

/// Data no control asked for, in every place one takes data.
#[test]
fn hostile_data_shows_something_and_is_noted() {
    let odd = [
        json!(null),
        json!(true),
        json!(-1),
        json!(1e308),
        json!("x"),
        json!("x".repeat(50_000)),
        json!({}),
        json!({ "key": [] }),
        json!([]),
        json!([null, 1, [], {}, "a", "a"]),
        json!([{ "value": {}, "label": 1 }, { "value": "v", "label": [] }, { "value": "" }]),
        json!([{ "key": 1 }, { "key": "k", "width": 1e300 }, { "key": "", "label": null }]),
        json!([{ "k": { "a": 1 }, "": "x".repeat(9_000) }]),
        json!(vec!["a"; 2_000]),
        json!((0..2_000).collect::<Vec<_>>()),
    ];
    let template = parse_active(&file(
        "<Column><Button :label=\"asset.a\" :icon=\"asset.a\" :kind=\"asset.a\" :disabled=\"asset.a\"/>\
         <TextInput :value=\"asset.a\" :placeholder=\"asset.a\" :label=\"asset.a\"/>\
         <TextArea :value=\"asset.a\" :disabled=\"asset.a\"/>\
         <Switch :checked=\"asset.a\" :label=\"asset.a\"/>\
         <Select :options=\"asset.a\" :value=\"asset.b\"/>\
         <Segmented :options=\"asset.a\" :value=\"asset.b\" :label=\"asset.b\"/>\
         <Slider :value=\"asset.a\" :min=\"asset.b\" :max=\"asset.a\" :step=\"asset.b\"/>\
         <Table :columns=\"asset.a\" :rows=\"asset.b\" :label=\"asset.a\"/>\
         <VirtualList row-height=\"20\"><Text v-for=\"r in asset.a\" :key=\"r\">{{ r }}</Text>\
         </VirtualList></Column>",
    ))
    .unwrap();
    let mut stage = Stage::new();
    let (mut shown, mut refused) = (0, 0);
    let mounted = stage.mount(&template, json!({}));
    for a in &odd {
        for b in &odd {
            match mounted.update(json!({ "asset": { "a": a, "b": b } })) {
                Ok(()) => shown += 1,
                Err(_) => refused += 1,
            }
            stage.settle();
        }
    }
    assert!(
        shown > 100 && refused > 0,
        "{shown} shown, {refused} refused"
    );
    assert!(template.take_warnings().len() > 10);
}

/// The example of the README.
#[test]
fn a_page_of_controls() {
    let mut shown = Shown::new(
        "<Column><Segmented v-model=\"state.tab\" :options=\"asset.tabs\" />\
         <TextInput v-model=\"state.q\" placeholder=\"Search\" @submit=\"filter($event)\" />\
         <VirtualList row-height=\"32\" class=\"list\">\
         <Row v-for=\"item in asset.items\" :key=\"item.id\"><Text>{{ item.name }}</Text>\
         <Button label=\"Open\" @click=\"open(item.id)\" /></Row></VirtualList></Column>",
        json!({ "asset": { "tabs": ["all"], "items": [
            { "id": 1, "name": "one" }, { "id": 2, "name": "two" }
        ] } }),
        &json!({ "tab": "all" }),
    );
    let buttons = shown.all::<Button>();
    shown.press(buttons[1].stable_id());
    assert_eq!(shown.sent(), sent("open", json!([2])));
    // Moving an item moves its row, which still knows which one it is.
    let data = json!({ "asset": { "items": [{ "id": 2 }, { "id": 1 }] } });
    shown.instance.update(data).unwrap();
    shown.stage.settle();
    shown.press(buttons[1].stable_id());
    assert_eq!(shown.sent(), sent("open", json!([2])));
}
