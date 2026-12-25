//! A template's structure, as `js/compile.mjs` writes it (`n:` of a block).

use std::collections::HashMap;
use std::sync::Arc;

use crate::value::Value;

/// Every component's blocks, by its file.
pub(crate) type Templates = HashMap<Arc<str>, Vec<Arc<[Node]>>>;

pub(crate) enum Node {
    Control(Arc<Control>),
    /// `v-if` chain: the slot says which of `sites` shows.
    Choice {
        slot: u32,
        sites: Vec<u32>,
    },
    /// `v-for`: the slot holds the keys.
    Rows {
        slot: u32,
        site: u32,
        window: Option<Window>,
    },
    /// A component or `<slot>`.
    Open {
        site: u32,
    },
}

/// `<Virtual>`'s attributes.
#[derive(Clone, Copy)]
pub(crate) struct Window {
    pub row_height: f32,
    pub height: Option<f32>,
    pub width: Option<f32>,
    pub overscan: Option<f32>,
    pub measured: bool,
    pub grow: bool,
}

#[derive(Default)]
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
    pub css: Option<Arc<str>>,
    /// `:style`.
    pub style_slot: Option<u32>,
    pub show: Option<u32>,
    pub children: Arc<[Node]>,
    /// `<template #name>` of a Rust component.
    pub slots: Vec<(Arc<str>, Arc<[Node]>)>,
}

pub(crate) struct Attr {
    pub name: Arc<str>,
    pub value: Source,
}

/// A literal, or the slot of an expression.
#[derive(Clone)]
pub(crate) enum Source {
    Const(Value),
    Slot(u32),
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
        },
        "$for" => Node::Rows {
            slot: slot()?,
            site: value.get("s").index()?,
            window: window(value.get("w")),
        },
        "$open" => Node::Open {
            site: value.get("s").index()?,
        },
        _ => Node::Control(Arc::new(control(tag, value))),
    })
}

fn window(value: &Value) -> Option<Window> {
    let number = |name: &str| match value.get(name) {
        Value::Text(text) => text.trim().parse().ok(),
        Value::Number(number) => Some(*number as f32),
        _ => None,
    };
    matches!(value, Value::Object(_)).then(|| Window {
        row_height: number("row_height").unwrap_or(32.0),
        height: number("height"),
        width: number("width"),
        overscan: number("overscan"),
        measured: value.get("measured").truthy(),
        grow: value.get("grow").truthy(),
    })
}

fn control(tag: Arc<str>, value: &Value) -> Control {
    let pair = |value: &Value| {
        let [first, second] = value.items() else {
            return None;
        };
        Some((first.clone(), second.index()?))
    };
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
        events: value
            .get("o")
            .items()
            .iter()
            .filter_map(|event| {
                let (name, handler) = pair(event)?;
                Some((text(&name)?, handler))
            })
            .collect(),
        model: pair(value.get("m")).and_then(|(slot, handler)| Some((slot.index()?, handler))),
        classes: value.get("k").items().iter().filter_map(text).collect(),
        class_slot: value.get("kd").index(),
        css: text(value.get("y")),
        style_slot: value.get("yd").index(),
        show: value.get("v").index(),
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
