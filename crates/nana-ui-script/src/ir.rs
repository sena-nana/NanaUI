//! A template's structure, as `js/compile.mjs` writes it (`n:` of a block).

use std::collections::HashMap;
use std::sync::Arc;

use nana_ui_script_engine::Value;

/// Every component's blocks, by its file.
pub(crate) type Templates = HashMap<Arc<str>, Vec<Arc<[Node]>>>;

pub(crate) enum Node {
    Control(Arc<Control>),
    /// One of `sites` at a time: a `v-if` chain, what a `:key` or `:is`
    /// makes another, or what `<slot>` shows. The slot says which.
    Choice {
        slot: u32,
        sites: Vec<u32>,
        /// `<KeepAlive>`: how many stay besides the one shown.
        keep: Option<usize>,
        motion: Option<Arc<Motion>>,
    },
    /// `v-for`: the slot holds the keys.
    Rows {
        slot: u32,
        site: u32,
        window: Option<WindowOf>,
        motion: Option<Arc<Motion>>,
    },
    /// A component, or what is under `v-once`.
    Open {
        site: u32,
    },
}

/// A `<Transition>` or `<TransitionGroup>`. Durations are in milliseconds;
/// those left out are the stylesheet's.
pub(crate) struct Motion {
    pub name: Arc<str>,
    pub enter: Option<f64>,
    pub leave: Option<f64>,
    pub moves: Option<f64>,
    /// Without classes of its name: how far it comes from, and how large.
    pub from: Option<[f32; 3]>,
    /// Where it is, for what is wrong with it.
    pub at: Arc<str>,
}

/// `<Virtual>`'s attributes, by name.
pub(crate) type WindowOf = Arc<[(Arc<str>, Source)]>;

/// What they say.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Window {
    pub row_height: f32,
    pub height: Option<f32>,
    pub width: Option<f32>,
    pub overscan: Option<f32>,
    pub measured: bool,
    pub grow: bool,
}

#[derive(Default, Clone)]
pub(crate) struct Control {
    pub tag: Arc<str>,
    pub at: Arc<str>,
    pub key: Option<Arc<str>>,
    pub attrs: Vec<Attr>,
    /// Event name and handler.
    pub events: Vec<(Arc<str>, u32)>,
    /// `v-model`'s slot and handler.
    pub model: Option<(u32, u32)>,
    pub classes: Vec<Arc<str>>,
    pub class_slot: Option<u32>,
    /// The names its text may have; `None`: any.
    pub class_names: Option<Vec<Arc<str>>>,
    pub css: Option<Arc<str>>,
    /// `:style`.
    pub style_slot: Option<u32>,
    pub show: Option<u32>,
    /// The number of its template ref in the block.
    pub reference: Option<u32>,
    /// What objects and the parent give it: see `given` in `js/components.js`.
    pub spread: Option<u32>,
    pub children: Arc<[Node]>,
    /// `<template #name>` of a Rust component.
    pub slots: Vec<(Arc<str>, Arc<[Node]>)>,
}

#[derive(Clone)]
pub(crate) struct Attr {
    pub name: Arc<str>,
    pub value: Source,
}

/// A literal, the slot of an expression, or an attribute in a spread.
#[derive(Clone)]
pub(crate) enum Source {
    Const(Value),
    Slot(u32),
    Given(u32, Arc<str>),
}

impl Control {
    /// The control with what its spread holds now, whose values stay bound:
    /// an attribute given replaces its own, and both listeners hear.
    pub fn merged(&self, slot: u32, given: &Value) -> Self {
        let Value::Object(attrs) = given.get("a") else {
            return self.clone();
        };
        let named = |name: &str| attrs.iter().any(|(given, _)| **given == *name);
        let own = self.attrs.iter().filter(|attr| !named(&attr.name));
        let given_attrs = attrs.iter().map(|(name, _)| Attr {
            name: Arc::clone(name),
            value: Source::Given(slot, Arc::clone(name)),
        });
        let given_events = given.get("o").items().iter().filter_map(event);
        Self {
            attrs: own.cloned().chain(given_attrs).collect(),
            events: self.events.iter().cloned().chain(given_events).collect(),
            ..self.clone()
        }
    }
}

pub(crate) fn templates(value: &Value) -> Templates {
    let Value::Object(components) = value else {
        return Templates::new();
    };
    components
        .iter()
        .map(|(id, blocks)| {
            let blocks = blocks.items().iter().map(nodes).collect();
            (Arc::clone(id), blocks)
        })
        .collect()
}

fn nodes(value: &Value) -> Arc<[Node]> {
    value.items().iter().filter_map(node).collect()
}

fn text(value: &Value) -> Option<Arc<str>> {
    match value {
        Value::Text(text) => Some(Arc::clone(text)),
        _ => None,
    }
}

fn node(value: &Value) -> Option<Node> {
    let tag = text(value.get("t"))?;
    let slot = || value.get("v").index();
    Some(match &*tag {
        "$if" => Node::Choice {
            slot: slot()?,
            sites: value
                .get("s")
                .items()
                .iter()
                .filter_map(Value::index)
                .collect(),
            keep: value.get("keep").as_f64().map(|keep| keep as usize),
            motion: motion(value.get("tr")),
        },
        "$for" => Node::Rows {
            slot: slot()?,
            site: value.get("s").index()?,
            window: match value.get("w") {
                Value::Object(attrs) => Some(
                    attrs
                        .iter()
                        .filter_map(|(name, value)| Some((Arc::clone(name), source(value)?)))
                        .collect(),
                ),
                _ => None,
            },
            motion: motion(value.get("tr")),
        },
        "$open" => Node::Open {
            site: value.get("s").index()?,
        },
        _ => Node::Control(Arc::new(control(tag, value))),
    })
}

fn motion(value: &Value) -> Option<Arc<Motion>> {
    let ms = |name: &str| value.get(name).as_f64();
    Some(Arc::new(Motion {
        name: text(value.get("n"))?,
        enter: ms("enter"),
        leave: ms("leave"),
        moves: ms("move"),
        from: match value.get("from").items() {
            [x, y, scale] => Some([x, y, scale].map(|one| one.as_f64().unwrap_or(0.0) as f32)),
            _ => None,
        },
        at: text(value.get("at")).unwrap_or_default(),
    }))
}

/// A literal and a slot, one of them left out.
fn source(value: &Value) -> Option<Source> {
    let [literal, slot] = value.items() else {
        return None;
    };
    let constant = || Source::Const(literal.clone());
    Some(slot.index().map_or_else(constant, Source::Slot))
}

impl Window {
    pub fn of(attrs: &[(Arc<str>, Value)]) -> Self {
        let named = |name: &str| {
            let mut attrs = attrs.iter();
            attrs
                .find(|(key, _)| **key == *name)
                .map(|(_, value)| value)
        };
        let number = |name: &str| match named(name)? {
            Value::Text(text) => text.trim().parse().ok(),
            Value::Number(number) => Some(*number as f32),
            _ => None,
        };
        let flag = |name: &str| match named(name) {
            Some(Value::Text(text)) => **text != *"false",
            value => value.is_some_and(Value::truthy),
        };
        Self {
            row_height: number("row_height").unwrap_or(32.0),
            height: number("height"),
            width: number("width"),
            overscan: number("overscan"),
            measured: flag("measured"),
            grow: flag("grow"),
        }
    }
}

fn names(value: &Value) -> Option<Vec<Arc<str>>> {
    match value {
        Value::List(names) => Some(names.iter().filter_map(text).collect()),
        _ => None,
    }
}

fn pair(value: &Value) -> Option<(&Value, u32)> {
    let [first, second] = value.items() else {
        return None;
    };
    Some((first, second.index()?))
}

/// An event's name and handler.
fn event(value: &Value) -> Option<(Arc<str>, u32)> {
    let (name, handler) = pair(value)?;
    Some((text(name)?, handler))
}

fn control(tag: Arc<str>, value: &Value) -> Control {
    Control {
        tag,
        at: text(value.get("at")).unwrap_or_default(),
        key: text(value.get("key")),
        attrs: value
            .get("a")
            .items()
            .iter()
            .filter_map(|attr| {
                let [name, literal, slot] = attr.items() else {
                    return None;
                };
                Some(Attr {
                    name: text(name)?,
                    value: slot
                        .index()
                        .map_or_else(|| Source::Const(literal.clone()), Source::Slot),
                })
            })
            .collect(),
        events: value.get("o").items().iter().filter_map(event).collect(),
        model: pair(value.get("m")).and_then(|(slot, handler)| Some((slot.index()?, handler))),
        classes: value.get("k").items().iter().filter_map(text).collect(),
        class_slot: value.get("kd").index(),
        class_names: names(value.get("kn")),
        css: text(value.get("y")),
        style_slot: value.get("yd").index(),
        show: value.get("v").index(),
        reference: value.get("r").index(),
        spread: value.get("w").index(),
        children: nodes(value.get("c")),
        slots: match value.get("sl") {
            Value::Object(slots) => slots
                .iter()
                .map(|(name, content)| (Arc::clone(name), nodes(content)))
                .collect(),
            _ => Vec::new(),
        },
    }
}
