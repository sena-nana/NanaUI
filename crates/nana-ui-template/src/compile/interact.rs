//! `v-model` and `@event`: the two ways a file can do something.

use super::Compiler;
use super::{Attrs, quoted};
use crate::control::BUILTIN_ELEMENTS;
use crate::diagnostic::DiagnosticKind;
use crate::expr::{Node as ExprNode, split_call};
use crate::limits::{MAX_EVENT_ARGS, MAX_EVENT_NAME};
use crate::markup::{RawAttr, RawElement};
use crate::node::{EventBinding, ModelBinding};

impl<'a> Compiler<'a> {
    pub(super) fn interactions(
        &mut self,
        raw: &RawElement,
        attrs: &Attrs<'a>,
    ) -> (Vec<EventBinding>, Option<ModelBinding>) {
        if attrs.events.is_empty() && attrs.model.is_none() {
            return (Vec::new(), None);
        }
        let component = self.component(raw);
        // An unknown element is refused for that; checking what it is given
        // still finds other mistakes.
        let known = component.is_some() || BUILTIN_ELEMENTS.contains(&raw.name.as_str());
        let mut events = Vec::new();
        for (on, attr) in &attrs.events {
            let has = component
                .as_ref()
                .is_some_and(|component| component.events.iter().any(|event| event == on));
            if known && !has {
                self.findings.push(
                    attr.at,
                    DiagnosticKind::Attribute,
                    format!("{} has no event {}", quoted(&raw.name), quoted(on)),
                );
                continue;
            }
            events.extend(self.event(on, attr));
        }
        let model = attrs.model.and_then(|attr| {
            let kind = component.as_ref().and_then(|component| {
                let name = component.model.as_ref()?;
                let bound = component.attrs.iter().find(|attr| attr.name == *name)?;
                Some(bound.kind.clone())
            });
            let Some(kind) = kind else {
                if known {
                    self.findings.push(
                        attr.at,
                        DiagnosticKind::Directive,
                        format!("{} has nothing `v-model` can bind", quoted(&raw.name)),
                    );
                }
                return None;
            };
            let site = self.notes.sites.len();
            let expr = self.expression(attr)?;
            let key = match expr.node {
                ExprNode::Member(of, key) if matches!(*of, ExprNode::State) => key,
                _ => {
                    self.findings.push(
                        attr.at,
                        DiagnosticKind::Directive,
                        "`v-model` takes one name of the local state: `state.name`",
                    );
                    return None;
                }
            };
            Some(ModelBinding { key, kind, site })
        });
        (events, model)
    }

    /// `name` or `name(argument, …)`.
    fn event(&mut self, on: &str, attr: &RawAttr) -> Option<EventBinding> {
        let expected = "expected the event to send: `name` or `name(argument, …)`";
        let Some(range) = attr.value.clone() else {
            self.findings
                .push(attr.at, DiagnosticKind::Directive, expected);
            return None;
        };
        let (name, args) = match split_call(&self.source[range.clone()]) {
            Ok(call) => call,
            Err((at, kind, message)) => {
                self.findings.push(range.start + at, kind, message);
                return None;
            }
        };
        if name.len() > MAX_EVENT_NAME || args.len() > MAX_EVENT_ARGS {
            self.findings.push(
                range.start,
                DiagnosticKind::Limit,
                format!(
                    "an event has a name of at most {MAX_EVENT_NAME} bytes \
                     and at most {MAX_EVENT_ARGS} arguments"
                ),
            );
            return None;
        }
        let site = self.notes.sites.len();
        self.notes.sites.push(range.start);
        // What the control sent stands where the item of an innermost loop
        // would.
        self.loops.push(("$event".to_owned(), None));
        let given: Vec<_> = args
            .into_iter()
            .map(|arg| self.expression_at(range.start + arg.start..range.start + arg.end))
            .collect();
        self.loops.pop();
        let args = given.into_iter().collect::<Option<Vec<_>>>()?;
        self.notes.events.insert(name.clone());
        Some(EventBinding {
            on: on.to_owned(),
            name,
            args,
            site,
        })
    }
}
