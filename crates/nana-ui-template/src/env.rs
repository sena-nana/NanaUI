//! What the bindings of one instance read from.

use std::cell::Cell;
use std::sync::Arc;

use nana_ui_runtime::view::Computed;
use serde_json::Value;

use crate::expr::{Expr, Local, Locals, Scope, Val, evaluate, text_of};
use crate::instance::Signals;
use crate::limits::MAX_TEXT_BYTES;
use crate::node::{Element, TextPart, TextRun};
use crate::style::{ClassId, Level, Matched};
use crate::template::Compiled;

/// The data, loop rows and classes around one place of one instance. Cheap
/// to clone: every binding holds one.
#[derive(Clone)]
pub(crate) struct Env {
    pub template: Arc<Compiled>,
    pub signals: Signals,
    pub row: Option<Arc<Row>>,
    pub classes: Option<Arc<ClassPath>>,
}

/// One iteration of a `v-for`, inside those around it.
pub(crate) struct Row {
    pub outer: Option<Arc<Row>>,
    pub local: Computed<Local>,
}

/// An element and those around it, for rules that depend on bound classes.
pub(crate) struct ClassPath {
    pub outer: Option<Arc<ClassPath>>,
    pub element: Arc<Element>,
    pub bound: Option<Computed<Vec<ClassId>>>,
}

impl Env {
    /// Evaluate `expr`, tracking only what it reads, and hand its value to
    /// `use_value`. A type error is noted once per place in the file.
    pub fn eval<R>(&self, expr: &Expr, use_value: impl FnOnce(Val<'_>) -> R) -> R {
        self.eval_in(expr, None, use_value)
    }

    /// [`Self::eval`] as seen from `row`, one further in, which has no
    /// [`Row`] yet: its key decides whether it gets one.
    pub fn eval_row<R>(&self, expr: &Expr, row: &Local, use_value: impl FnOnce(Val<'_>) -> R) -> R {
        self.eval_in(expr, Some(row), use_value)
    }

    fn eval_in<R>(
        &self,
        expr: &Expr,
        inner: Option<&Local>,
        use_value: impl FnOnce(Val<'_>) -> R,
    ) -> R {
        // A host may keep a component's attribute longer than the instance.
        if !expr.is_constant() && self.signals.is_gone() {
            return use_value(Val::Null);
        }
        let data = expr.reads_data.then(|| self.signals.data.get());
        let state = expr.reads_state.then(|| self.signals.state.get());
        let mut rows = Vec::new();
        if expr.reads_locals {
            let mut next = self.row.as_ref();
            while let Some(row) = next {
                rows.push(row.local.get());
                next = row.outer.as_ref();
            }
            rows.reverse();
            rows.extend(inner.cloned());
        }
        let mismatch = Cell::new(None);
        let scope = Scope {
            data: data.as_deref().unwrap_or(&Value::Null),
            state: state.as_deref().unwrap_or(&Value::Null),
            locals: Locals::Shared(&rows),
        };
        let value = evaluate(&expr.node, scope, &mismatch);
        if let Some(what) = mismatch.get() {
            self.template.warn(expr, what);
        }
        use_value(value)
    }

    /// The text `run` shows now.
    pub fn text(&self, run: &TextRun) -> String {
        let mut out = String::new();
        for part in &run.0 {
            match part {
                TextPart::Literal(text) => out.push_str(text),
                TextPart::Value(expr) => self.eval(expr, |value| match text_of(&value) {
                    Some(text) => out.push_str(&text),
                    None => self
                        .template
                        .warn(expr, "a list or an object cannot be shown as text"),
                }),
            }
            if out.len() > MAX_TEXT_BYTES {
                if let TextPart::Value(expr) = part {
                    self.template.warn(expr, "text is too long and was cut");
                }
                out.truncate(out.floor_char_boundary(MAX_TEXT_BYTES));
                break;
            }
        }
        out
    }

    /// The classes `expr` gives now.
    pub fn classes(&self, expr: &Expr) -> Vec<ClassId> {
        self.eval(expr, |value| match value {
            Val::Null => Vec::new(),
            Val::Text(names) => {
                let end = names.floor_char_boundary(MAX_TEXT_BYTES);
                let (classes, too_many) = self.template.styles.classes(&names[..end]);
                if too_many || end < names.len() {
                    self.template
                        .warn(expr, "too many classes; the last were left out");
                }
                classes
            }
            _ => {
                self.template.warn(expr, "`:class` needs text");
                Vec::new()
            }
        })
    }

    /// The rules that apply to the innermost element of [`Self::classes`].
    pub fn matched(&self) -> Matched {
        let mut path = Vec::new();
        let mut next = self.classes.as_ref();
        while let Some(element) = next {
            let bound = element.bound.as_ref().map_or_else(Vec::new, Computed::get);
            path.push((element, bound));
            next = element.outer.as_ref();
        }
        path.reverse();
        let levels: Vec<Level<'_>> = path
            .iter()
            .map(|(place, bound)| Level {
                tag: &place.element.tag,
                fixed: &place.element.classes,
                bound,
                any: false,
            })
            .collect();
        self.template.styles.matching(&levels)
    }
}
