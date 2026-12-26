//! Rust components (`#[component]`) inside templates with TypeScript
//! scripts: what the bindings `nana-ui-script-build` generates call.

use std::sync::{Arc, Mutex, PoisonError};

use nana_ui_runtime::InputModifiers;
use nana_ui_runtime::view::{AnyView, IntoView, PropSource, dynamic, keyed};

use crate::bind::{Element, FromScript, refuse, say, sender};
use crate::ir::{Attr, Control, Node, Source};
use crate::render::{self, Scope};
use nana_ui_script_engine::Value;

/// The names a component's function has.
pub struct Shape {
    /// Properties it takes as values: a new value builds it again.
    pub once: &'static [&'static str],
    /// Properties that follow their value (`impl IntoProp<T>`).
    pub bound: &'static [&'static str],
    /// Those of `bound` it cannot be shown without.
    pub needed: &'static [&'static str],
    pub events: &'static [&'static str],
    pub slots: &'static [&'static str],
}

/// A Rust component in a template, for as long as it is shown.
pub struct Component {
    scope: Scope,
    control: Arc<Control>,
}

impl Element<'_> {
    /// Show what `build` makes, or nothing while it answers `None`.
    pub fn component(
        &self,
        shape: &'static Shape,
        build: impl Fn(&Component) -> Option<AnyView> + Send + 'static,
    ) -> AnyView {
        let component = Component {
            scope: self.scope.clone(),
            control: Arc::clone(self.control),
        };
        component.check(shape);
        let key = self.control.key.as_ref().map(ToString::to_string);
        let keyed = |view: AnyView| match key {
            Some(key) => keyed(key, view).into_any(),
            None => view,
        };
        // The values it is built for, and whether those it cannot do without
        // are there.
        let slot = |name: &&'static str| component.scope.bound(&component.source(name)?);
        let once: Vec<_> = shape.once.iter().filter_map(slot).collect();
        let needed: Vec<_> = shape.needed.iter().filter_map(slot).collect();
        if once.is_empty() && needed.is_empty() {
            return keyed(build(&component).into_any());
        }
        let key = move || {
            let values = once.iter().map(|slot| slot.get());
            let given = needed
                .iter()
                .map(|slot| slot.with(|value| Value::Bool(*value != Value::Null)));
            values.chain(given).collect::<Vec<_>>()
        };
        let view = dynamic(PropSource::Dyn(Box::new(key)), move |_: &Vec<Value>| {
            build(&component)
        });
        keyed(view.into_any())
    }
}

impl Component {
    /// Say what an edited template has that this build does not.
    fn check(&self, shape: &Shape) {
        let control = &*self.control;
        let missing = |kind: &str, name: &str| {
            let what = format!("has no {kind} `{name}` in this build");
            say(&self.scope, control, &what);
        };
        let given = control.spread.and_then(|at| self.scope.slot(at));
        let given = given.is_some_and(|given| {
            given.with_untracked(|given| {
                let looks = given.get("k").items().iter();
                let mut names = looks.map(|look| look.items()[1].as_str().unwrap_or_default());
                names.any(|names| !names.is_empty())
                    || ["y", "v"]
                        .iter()
                        .any(|part| *given.get(part) != Value::Null)
            })
        });
        let styled = given || !control.classes.is_empty() || control.class_slot.is_some();
        if styled || control.css.is_some() || control.style_slot.is_some() || control.show.is_some()
        {
            let what = "takes no `class`, `style` or `v-show`";
            say(&self.scope, control, what);
        }
        for Attr { name, .. } in &control.attrs {
            let known = |names: &[&str]| names.contains(&&**name);
            if !known(shape.once) && !known(shape.bound) && !name.starts_with('$') {
                missing("property", name);
            }
        }
        for (name, _) in &control.events {
            if !shape.events.contains(&&**name) {
                missing("event", name);
            }
        }
        for (name, _) in &control.slots {
            if !shape.slots.contains(&&**name) {
                missing("slot", name);
            }
        }
    }

    fn source(&self, name: &str) -> Option<Source> {
        if let ("model_value", Some((slot, _))) = (name, self.control.model) {
            return Some(Source::Slot(slot));
        }
        let mut attrs = self.control.attrs.iter();
        Some(attrs.find(|attr| &*attr.name == name)?.value.clone())
    }

    fn read<T: FromScript>(&self, name: &str, value: &Value) -> Option<T> {
        let read = T::from_script(value);
        if read.is_none() && *value != Value::Null {
            refuse(&self.scope, &self.control, name, value);
        }
        read
    }

    /// A property as it is now. `None`: the component cannot be shown.
    pub fn value<T: FromScript>(&self, name: &str) -> Option<T> {
        let value = match self.source(name) {
            Some(Source::Const(value)) => value,
            Some(source) => self.scope.bound(&source)?.get(),
            None => Value::Null,
        };
        self.read(name, &value)
    }

    /// [`Self::value`] of a property that has a default, which `undefined`
    /// means as well.
    pub fn value_or<T: FromScript>(&self, name: &str, default: impl FnOnce() -> T) -> T {
        self.value::<Option<T>>(name)
            .flatten()
            .unwrap_or_else(default)
    }

    /// A property that follows its value. While that is not a `T` it stays
    /// what it was, or is `default`.
    pub fn bound<T: FromScript + Clone + Send + 'static>(
        &self,
        name: &'static str,
        default: Option<PropSource<T>>,
    ) -> Option<PropSource<T>> {
        let source = self.source(name);
        let slot = match source.as_ref().and_then(|source| self.scope.bound(source)) {
            Some(bound) => bound,
            // Written in the template, or left out.
            None => {
                let left_out = source.is_none() && default.is_some();
                let value = if left_out { None } else { self.value(name) };
                return value.map(PropSource::Const).or(default);
            }
        };
        let this = Self {
            scope: self.scope.clone(),
            control: Arc::clone(&self.control),
        };
        let with_default = default.is_some();
        let given = move || {
            slot.with(|value| match value {
                // The default, also for an `Option`.
                Value::Null if with_default => None,
                value => this.read(name, value),
            })
        };
        let last = Mutex::new(match &default {
            Some(_) => None,
            None => Some(given()?),
        });
        Some(PropSource::Dyn(Box::new(move || {
            let given = given();
            if let Some(default) = &default {
                return given.unwrap_or_else(|| default.get());
            }
            let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
            if given.is_some() {
                *last = given;
            }
            last.clone().expect("it started with a value")
        })))
    }

    /// Tells the script; does nothing when it does not listen.
    pub fn event(&self, name: &str) -> impl Fn(Value) + Copy + Send + Sync + 'static {
        let mut events = self.control.events.iter();
        let handler = match (name, self.control.model) {
            ("update_model_value", Some((_, handler))) => Some(handler),
            _ => events.find(|(on, _)| &**on == name).map(|(_, at)| *at),
        };
        let send = handler.map(|handler| sender(&self.scope, handler));
        move |payload| {
            if let Some(send) = send {
                send(payload, InputModifiers::default());
            }
        }
    }

    /// [`Self::slot`] for a slot the component fills again and again, each
    /// time with a value: `<template #row="…">`.
    pub fn scoped(&self, name: &'static str) -> impl Fn(Value) -> AnyView + Send + Sync + 'static {
        let (scope, control) = (self.scope.clone(), Arc::clone(&self.control));
        move |given| {
            let this = Self {
                scope: scope.clone(),
                control: Arc::clone(&control),
            };
            let view = this.filled(name, given);
            view.unwrap_or_else(|| ().into_any())
        }
    }

    /// What the template puts into the slot `name`; `children` is what is
    /// between the component's tags.
    pub fn slot(&self, name: &str) -> Option<AnyView> {
        self.filled(name, Value::Null)
    }

    fn filled(&self, name: &str, given: Value) -> Option<AnyView> {
        let control = &*self.control;
        if name != "children" {
            let (_, content) = control.slots.iter().find(|(slot, _)| &**slot == name)?;
            return Some(render::slotted(&self.scope, content, given).into_any());
        }
        if !control.children.is_empty() {
            return Some(render::slotted(&self.scope, &control.children, given).into_any());
        }
        let text = control.attrs.iter().find(|attr| &*attr.name == "$text")?;
        let text = Control {
            tag: "Text".into(),
            at: Arc::clone(&control.at),
            attrs: vec![Attr {
                name: Arc::clone(&text.name),
                value: text.value.clone(),
            }],
            ..Control::default()
        };
        Some(render::build(&self.scope, &[Node::Control(Arc::new(text))]).into_any())
    }
}
