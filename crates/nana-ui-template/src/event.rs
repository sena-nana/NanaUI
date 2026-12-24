//! What a template sends and writes when its controls are used.

use std::any::Any;
use std::rc::Rc;
use std::sync::Arc;

use nana_ui_runtime::{DocumentId, InputModifiers, View, ViewContext};
use serde_json::Value;

use crate::env::Env;
use crate::expr::{Local, Val};
use crate::limits::{MAX_EVENT_BYTES, MAX_TEXT_BYTES};
use crate::node::{Element, EventBinding, ModelBinding};
use crate::props::coerce;
use crate::template::check_state;

/// An event a template sent: `open` and the values of its arguments for
/// `@click="open(asset.id)"`.
///
/// The name and the arguments are whatever the file says. A host decides
/// what each name does and checks the arguments it takes.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub name: String,
    pub args: Vec<Value>,
}

pub(crate) type Handler = Rc<dyn Fn(Event, &mut EventContext<'_>)>;

/// The input that made a template send an [`Event`]: what an event handler
/// needs of a [`ViewContext`], whatever control it came from.
pub struct EventContext<'a> {
    document: DocumentId,
    modifiers: InputModifiers,
    dispatch: &'a mut dyn FnMut(Box<dyn Any + Send>),
}

impl EventContext<'_> {
    pub const fn document(&self) -> DocumentId {
        self.document
    }

    /// The keys held: see [`ViewContext::modifiers`].
    pub const fn modifiers(&self) -> InputModifiers {
        self.modifiers
    }

    /// Queue a message for the host's program:
    /// see [`ViewContext::dispatch_program_all`].
    pub fn dispatch_program_all<M: Send + 'static>(&mut self, message: M) {
        (self.dispatch)(Box::new(message));
    }
}

/// Sends one event of a host component to the template, which may have named
/// something to do about it.
#[derive(Clone)]
pub struct Emitter {
    pub(crate) env: Env,
    pub(crate) element: Arc<Element>,
    /// Place among the element's events; `None` when the template does not
    /// ask for this one.
    pub(crate) at: Option<usize>,
}

impl Emitter {
    /// Whether the template asks for the event: a control that only sends it
    /// may show itself as inert otherwise.
    pub fn is_used(&self) -> bool {
        self.at.is_some()
    }

    /// Send the event. The template can pass `value` on as `$event`.
    ///
    /// The arguments are worked out now, after any [`Model::set`] before it.
    /// Ones that are too large are not sent, which is noted.
    pub fn emit<V: View>(&self, value: impl Into<Value>, cx: &mut ViewContext<'_, V>) {
        let Some(event) = self.at.and_then(|at| self.element.events.get(at)) else {
            return;
        };
        let Some((handler, event)) = self.env.event(event, value.into()) else {
            return;
        };
        handler(
            event,
            &mut EventContext {
                document: cx.document(),
                modifiers: cx.modifiers(),
                dispatch: &mut |message| cx.dispatch_program_boxed(message),
            },
        );
    }
}

/// Writes the local state a `v-model` binds a host component to.
#[derive(Clone)]
pub struct Model {
    pub(crate) env: Env,
    pub(crate) element: Arc<Element>,
}

impl Model {
    /// Whether the template binds one.
    pub fn is_used(&self) -> bool {
        self.element.model.is_some()
    }

    /// Write `value`, as the bound attribute's type; everything that reads
    /// the state follows. Does nothing without a `v-model`. What does not
    /// fit the type or the limits is not written, which is noted.
    pub fn set(&self, value: impl Into<Value>) {
        if let Some(model) = &self.element.model {
            self.env.write(model, value.into());
        }
    }
}

impl Env {
    /// What `binding` sends now, and to whom.
    fn event(&self, binding: &EventBinding, value: Value) -> Option<(Handler, Event)> {
        if self.signals.is_gone() {
            return None;
        }
        let handler = self.signals.handler.with_untracked(Option::clone)?;
        let sent = Local {
            item: Arc::new(value),
            index: 0,
        };
        let mut room = MAX_EVENT_BYTES;
        let args = binding
            .args
            .iter()
            .map(|arg| {
                self.eval_row(arg, &sent, |value| {
                    let fits = match &value {
                        Val::Json(value) => fits(value, &mut room),
                        Val::Text(text) => take(&mut room, text.len()),
                        _ => take(&mut room, 8),
                    };
                    fits.then(|| value.into_json())
                })
            })
            .collect::<Option<Vec<_>>>();
        let Some(args) = args else {
            self.template
                .warn_at(binding.site, "the event's arguments are too large to send");
            return None;
        };
        let name = binding.name.clone();
        Some((handler, Event { name, args }))
    }

    fn write(&self, model: &ModelBinding, value: Value) {
        if self.signals.is_gone() {
            return;
        }
        let warn = |message: &str| self.template.warn_at(model.site, message);
        if value
            .as_str()
            .is_some_and(|text| text.len() > MAX_TEXT_BYTES)
        {
            warn("text is too long and was cut");
        }
        let value = if value.is_null() {
            Value::Null
        } else {
            match coerce(&model.kind, Val::of(&value)) {
                Ok(value) => value,
                Err(what) => return warn(what),
            }
        };
        let current = self.signals.state.with_untracked(Arc::clone);
        if current.get(&model.key) == Some(&value) {
            return;
        }
        let mut next = Value::clone(&current);
        next[model.key.as_str()] = value;
        let data = self.signals.data.with_untracked(Arc::clone);
        let checked = check_state(&next).and_then(|()| self.template.check(&data, &next));
        match checked {
            Ok(()) => self.signals.state.set(Arc::new(next)),
            Err(error) => warn(&format!("the change was not kept: {error}")),
        }
    }
}

fn take(room: &mut usize, bytes: usize) -> bool {
    let left = room.checked_sub(bytes);
    *room = left.unwrap_or(0);
    left.is_some()
}

/// Whether `value` takes no more than `room` bytes, roughly as JSON, and
/// takes them. Stops where it no longer does.
pub(crate) fn fits(value: &Value, room: &mut usize) -> bool {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => take(room, 8),
        Value::String(text) => take(room, text.len() + 2),
        Value::Array(items) => take(room, 2) && items.iter().all(|item| fits(item, room)),
        Value::Object(fields) => {
            take(room, 2)
                && fields
                    .iter()
                    .all(|(name, value)| take(room, name.len() + 3) && fits(value, room))
        }
    }
}
