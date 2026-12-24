//! Local state, `v-model` and events.

use std::sync::{Arc, Mutex};

use nana_ui_runtime::view::{IntoView, button, column};
use nana_ui_runtime::{Activate, StableNodeId};
use serde_json::{Value, json};

use super::{Stage, file, host};
use crate::{
    AllowError, AllowList, Attr, Component, Diagnostic, DiagnosticKind, Event, Instance,
    InstanceError, Limits, Template,
};

/// What a host allows a template that may do something.
pub(super) fn active() -> AllowList {
    let mut allow = host();
    for name in ["tab", "q", "n", "on"] {
        allow.state(name).unwrap();
    }
    allow.events();
    allow
        .component(
            // Writes its own name and says so.
            Component::new("Choice", |props| {
                let (model, pick) = (props.model(), props.emitter("pick"));
                let name = props.get("name");
                props
                    .style(button(props.get("name").text()), |button| button)
                    .on_cx(move |_, _: &Activate, cx| {
                        let name = name.with(Value::clone);
                        model.set(name.clone());
                        pick.emit(name, cx);
                    })
                    .into_any()
            })
            .attr(Attr::text("name"))
            .attr(Attr::text("value"))
            .event("pick")
            .model("value"),
        )
        .unwrap();
    allow
}

pub(super) fn parse_active(source: &str) -> Result<Template, Vec<Diagnostic>> {
    Template::parse(source, &Limits::default(), &active())
}

/// A mounted instance and what it sent.
pub(super) struct Shown {
    pub stage: Stage,
    pub instance: Instance,
    pub root: StableNodeId,
    pub sent: Arc<Mutex<Vec<Event>>>,
}

impl Shown {
    pub fn try_new(template: &Template, data: Value, state: &Value) -> Result<Self, InstanceError> {
        let mut stage = Stage::new();
        let sent = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&sent);
        let mut made = None;
        let parent = stage.parent;
        let view = stage
            .document
            .context_mut()
            .mount_view(parent, || {
                let instance = Instance::with_state(template, data, state);
                let view = instance.as_ref().map(|instance| {
                    instance.on_event(move |event, cx| {
                        cx.dispatch_program_all(event.name.clone());
                        log.lock().unwrap().push(event);
                    });
                    instance.view()
                });
                let view = view.unwrap_or_else(|_| ().into_any());
                made = Some(instance);
                column().width(300.0).children((view,))
            })
            .unwrap();
        stage.settle();
        Ok(Self {
            instance: made.unwrap()?,
            root: view.roots()[0],
            stage,
            sent,
        })
    }

    pub fn new(markup: &str, data: Value, state: &Value) -> Self {
        let template =
            parse_active(&file(markup)).unwrap_or_else(|found| panic!("{markup}: {found:?}"));
        Self::try_new(&template, data, state).unwrap()
    }

    pub fn texts(&self) -> Vec<String> {
        let world = self.stage.document.context().world();
        self.stage
            .nodes(self.root)
            .into_iter()
            .filter_map(|id| world.text(id))
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// The node showing `text`.
    pub fn node(&self, text: &str) -> StableNodeId {
        let world = self.stage.document.context().world();
        self.stage
            .nodes(self.root)
            .into_iter()
            .find(|id| world.text(*id) == Some(text))
            .unwrap_or_else(|| panic!("nothing shows {text:?}"))
    }

    pub fn click(&mut self, text: &str) {
        let node = self.node(text);
        self.stage.click(node);
    }

    pub fn sent(&self) -> Vec<(String, Vec<Value>)> {
        std::mem::take(&mut *self.sent.lock().unwrap())
            .into_iter()
            .map(|event| (event.name, event.args))
            .collect()
    }
}

fn sent(name: &str, args: Value) -> (String, Vec<Value>) {
    (name.to_owned(), args.as_array().unwrap().clone())
}

const TABS: &str = "<Column><Choice name=\"a\" v-model=\"state.tab\" \
                    @pick=\"pick($event, state.tab, asset.id)\"/>\
                    <Choice name=\"b\" v-model=\"state.tab\"/>\
                    <Text>tab {{ state.tab }}</Text>\
                    <Text v-if=\"state.tab == 'b'\">second</Text></Column>";

#[test]
fn a_control_writes_state_and_sends_events() {
    let data = json!({ "asset": { "id": 7 } });
    let mut shown = Shown::new(TABS, data, &json!({ "tab": "b", "other": 1 }));
    assert_eq!(shown.texts(), ["a", "b", "tab b", "second"]);
    // Only declared names, each with a value.
    let state = json!({ "tab": "b", "q": null, "n": null, "on": null });
    assert_eq!(*shown.instance.state(), state);

    shown.click("a");
    assert_eq!(shown.texts(), ["a", "b", "tab a"]);
    // The arguments see what was just written.
    assert_eq!(shown.sent(), [sent("pick", json!(["a", "a", 7]))]);
    let messages = shown.stage.document.context_mut().take_program_messages();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].downcast_ref::<String>().unwrap(), "pick");

    // New data leaves the state alone; no event is named on the other one.
    shown
        .instance
        .update(json!({ "asset": { "id": 8 } }))
        .unwrap();
    shown.click("b");
    assert_eq!(shown.texts(), ["a", "b", "tab b", "second"]);
    assert_eq!(shown.sent(), []);

    shown.instance.reset_state(&json!({ "tab": "c" })).unwrap();
    shown.stage.settle();
    assert_eq!(shown.texts(), ["a", "b", "tab c"]);
    assert_eq!(
        shown.instance.reset_state(&json!([])),
        Err(InstanceError::InvalidState)
    );
    shown.click("a");
    assert_eq!(shown.sent(), [sent("pick", json!(["a", "a", 8]))]);
    shown.stage.key("Enter");
    assert_eq!(shown.sent().len(), 1, "from the keyboard as well");
}

#[test]
fn instances_keep_their_own_state() {
    let template = parse_active(&file(TABS)).unwrap();
    assert_eq!(template.state_keys(), ["tab"]);
    assert_eq!(template.event_names(), ["pick"]);
    let data = || json!({ "asset": { "id": 1 } });
    let mut one = Shown::try_new(&template, data(), &Value::Null).unwrap();
    let two = Shown::try_new(&template, data(), &json!({ "tab": "b" })).unwrap();
    one.click("a");
    assert_eq!(one.instance.state()["tab"], "a");
    assert_eq!(two.instance.state()["tab"], "b");
}

#[test]
fn events_in_rows_see_their_row() {
    let markup = "<Column><Choice v-for=\"(item, at) in asset.items\" :key=\"item.id\" \
                  :name=\"item.id\" @pick=\"open(item, at, 'x,)', (at + 1) * 2)\"/></Column>";
    let data = json!({ "asset": { "items": [{ "id": "a" }, { "id": "b" }] } });
    let mut shown = Shown::new(markup, data, &Value::Null);
    shown.click("b");
    let args = json!([{ "id": "b" }, 1, "x,)", 4]);
    assert_eq!(shown.sent(), [sent("open", args)]);
}

/// State that shows too much is not kept, and neither is an event that
/// carries too much sent; both are noted.
#[test]
fn what_controls_do_stays_under_the_limits() {
    let markup = "<Column><Choice name=\"b\" v-model=\"state.tab\" @pick=\"open(asset)\"/>\
                  <Column v-if=\"state.tab == 'b'\"><Text v-for=\"t in asset.t\" :key=\"t\">{{ t }}\
                  </Text></Column></Column>";
    let limits = Limits {
        nodes: 20,
        ..Limits::default()
    };
    let template = Template::parse(&file(markup), &limits, &active()).unwrap();
    let items: Vec<String> = (0..2_000).map(|at| format!("item {at}")).collect();
    let data = json!({ "asset": { "t": items } });
    let mut shown = Shown::try_new(&template, data.clone(), &Value::Null).unwrap();
    shown.click("b");
    assert_eq!(shown.instance.state()["tab"], Value::Null);
    assert_eq!(shown.sent(), []);
    assert_eq!(template.take_warnings().len(), 2);

    let state = json!({ "tab": "b" });
    let over = InstanceError::TooManyNodes { limit: 20 };
    assert_eq!(shown.instance.reset_state(&state), Err(over));
    assert_eq!(Shown::try_new(&template, data, &state).err(), Some(over));

    let large = json!({ "tab": "x".repeat(70_000) });
    assert!(matches!(
        shown.instance.reset_state(&large),
        Err(InstanceError::TooMuchState { .. })
    ));
}

#[test]
fn state_and_handler_go_with_the_scope() {
    let template = parse_active(&file(TABS)).unwrap();
    let mut shown = Shown::try_new(&template, json!({}), &json!({ "tab": "a" })).unwrap();
    let kept = Arc::downgrade(&shown.sent);
    let Shown {
        instance, stage, ..
    } = &mut shown;
    let mounted = stage.mount(&template, json!({}));
    let inner = mounted.instance().clone();
    let probe = Arc::new(());
    let held = Arc::downgrade(&probe);
    inner.on_event(move |_, _| drop(Arc::clone(&probe)));
    stage.unmount(mounted);
    assert!(held.upgrade().is_none(), "the handler outlived the scope");
    assert_eq!(*inner.state(), Value::Null);
    assert_eq!(inner.reset_state(&json!({})), Err(InstanceError::Unmounted));
    inner.on_event(|_, _| {});
    assert_eq!(instance.state()["tab"], "a");
    drop(shown);
    assert!(kept.upgrade().is_none());
}

/// The kind, line 1 and the column of the only finding.
fn refusal(allow: &AllowList, markup: &str) -> (DiagnosticKind, u32) {
    let found = Template::parse(markup, &Limits::default(), allow)
        .err()
        .unwrap_or_else(|| panic!("accepted {markup}"));
    assert_eq!(found.len(), 1, "{markup}: {found:#?}");
    (found[0].kind, found[0].column)
}

#[test]
fn refused_where_the_mistake_is() {
    use DiagnosticKind::{Attribute, Directive, Expression, Limit, UnknownName};
    let allow = active();
    for (markup, kind, at) in [
        ("<Text v-model=\"state.q\">a</Text>", Directive, 6),
        ("<Text @pick=\"a\">a</Text>", Attribute, 6),
        ("<Choice @click=\"a\"/>", Attribute, 8),
        ("<Choice @pick/>", Directive, 8),
        ("<Choice @pick=\"\"/>", Expression, 15),
        ("<Choice @pick=\"a.b\"/>", Expression, 16),
        ("<Choice @pick=\"a(1) b\"/>", Expression, 20),
        ("<Choice @pick=\"a(1\"/>", Expression, 18),
        ("<Choice @pick=\"a(1,)\"/>", Expression, 19),
        ("<Choice @pick=\"a(b)\"/>", UnknownName, 17),
        ("<Choice @pick=\"a(1,2,3,4,5,6,7,8,9)\"/>", Limit, 15),
        ("<Choice @pick=\"state.q = 1\"/>", Expression, 23),
        ("<Choice v-on:pick=\"a\"/>", Directive, 8),
        ("<Choice @pick.once=\"a\"/>", Attribute, 8),
        ("<Choice v-model/>", Expression, 8),
        ("<Choice v-model=\"state\"/>", Directive, 8),
        ("<Choice v-model=\"asset.q\"/>", Directive, 8),
        ("<Choice v-model=\"state.q + 1\"/>", Directive, 8),
        ("<Choice v-model=\"state.q.x\"/>", Directive, 8),
        ("<Choice v-model=\"state.gone\"/>", UnknownName, 23),
        ("<Choice v-model=\"state.q\" value=\"a\"/>", Attribute, 26),
        ("<Text>{{ state.gone }}</Text>", UnknownName, 15),
        ("<Text>{{ state['gone'] }}</Text>", UnknownName, 15),
        ("<Text>{{ state[asset.q] }}</Text>", Expression, 14),
        ("<Text>{{ $event }}</Text>", UnknownName, 9),
    ] {
        let found = refusal(&allow, &file(markup));
        assert_eq!(found, (kind, at + 11), "{markup}");
    }
}

#[test]
fn both_are_off_until_the_host_allows_them() {
    let read_only = host();
    for markup in [
        "<AssetImage @select=\"a\"/>",
        "<AssetImage v-model=\"state.q\"/>",
    ] {
        let found = refusal(&read_only, &file(markup));
        assert_eq!(found, (DiagnosticKind::Directive, 23), "{markup}");
    }
    let found = refusal(&read_only, &file("<Text>{{ state.q }}</Text>"));
    assert_eq!(found, (DiagnosticKind::UnknownName, 20));

    // `state` is an ordinary name without local state, as it was before.
    let mut named = AllowList::new();
    named.data("state").unwrap();
    assert!(named.state("q").is_err());
    let source = file("<Text>{{ state.q }}</Text>");
    assert!(Template::parse(&source, &Limits::default(), &named).is_ok());
    let mut stateful = AllowList::new();
    stateful.state("q").unwrap();
    assert!(stateful.data("state").is_err());
    let full: Result<(), AllowError> =
        (0..70).try_for_each(|at| stateful.state(&format!("k{at}")).map(drop));
    assert!(full.is_err());
}

#[test]
fn events_and_models_count_as_bindings() {
    let arguments = ["asset.a"; 8].join(", ");
    let markup = format!("<Column>{}</Column>", {
        format!("<Choice name=\"a\" v-model=\"state.q\" @pick=\"p({arguments})\"/>").repeat(4)
    });
    let limits = Limits {
        nodes: 8,
        ..Limits::default()
    };
    let found = Template::parse(&file(&markup), &limits, &active())
        .err()
        .unwrap();
    assert_eq!(found[0].kind, DiagnosticKind::Limit, "{found:?}");
}
