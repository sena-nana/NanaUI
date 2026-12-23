//! The lists controls take: what can be chosen, and the columns of a table.
//! They come from data, so anything may be in them.

use std::collections::HashSet;
use std::sync::Arc;

use nana_ui_runtime::TextHorizontalAlignment;
use serde_json::Value;

use crate::expr::{Val, text_of};
use crate::limits::{MAX_COLUMNS, MAX_OPTIONS, MAX_TEXT_BYTES};

/// One thing a `Select` or `Segmented` offers.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Choice {
    pub value: Arc<str>,
    pub label: Arc<str>,
    pub disabled: bool,
}

/// One column of a `Table`.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Column {
    /// The field of a row it shows.
    pub key: String,
    pub label: Arc<str>,
    /// In px; without one the columns share what is left.
    pub width: Option<f32>,
    pub align: TextHorizontalAlignment,
}

/// What could be read of a list, and what was wrong with the rest.
pub(super) type Read<T> = (Vec<T>, Option<&'static str>);

/// `value` as text a control shows, cut where one text ends.
pub(crate) fn cell_text(value: &Value) -> Option<Arc<str>> {
    let text = text_of(&Val::of(value))?;
    Some(Arc::from(&text[..text.floor_char_boundary(MAX_TEXT_BYTES)]))
}

/// `[{ "value": …, "label": …, "disabled": … }]`, or a list of texts.
pub(super) fn choices(value: &Value) -> Read<Choice> {
    let mut seen = HashSet::new();
    read(value, MAX_OPTIONS, |item| {
        let (value, label, disabled) = match item {
            Value::Object(fields) => (
                fields.get("value").unwrap_or(&Value::Null),
                fields.get("label").filter(|label| !label.is_null()),
                fields.get("disabled").and_then(Value::as_bool) == Some(true),
            ),
            item => (item, None, false),
        };
        // No value can be told from an empty one, so it has to be there.
        let value = match value {
            Value::Null => None,
            value => cell_text(value),
        }
        .ok_or("an option is text or has a `value`")?;
        let label = match label {
            Some(label) => cell_text(label).ok_or("the `label` of an option is text")?,
            None => Arc::clone(&value),
        };
        if !seen.insert(Arc::clone(&value)) {
            return Err("two options have the same value; one is not shown");
        }
        Ok(Choice {
            value,
            label,
            disabled,
        })
    })
}

/// `[{ "key": …, "label": …, "width": …, "align": … }]`, or a list of keys.
pub(super) fn columns(value: &Value) -> Read<Column> {
    read(value, MAX_COLUMNS, |item| {
        let missing = "a column is the name of a field or has a `key`";
        let (key, fields) = match item {
            Value::String(key) => (key, None),
            Value::Object(fields) => match fields.get("key") {
                Some(Value::String(key)) => (key, Some(fields)),
                _ => return Err(missing),
            },
            _ => return Err(missing),
        };
        let field = |name| {
            fields
                .and_then(|fields| fields.get(name))
                .filter(|value| !value.is_null())
        };
        let label = match field("label") {
            Some(label) => cell_text(label).ok_or("the `label` of a column is text")?,
            None => cell_text(&Value::from(key.as_str())).unwrap_or_default(),
        };
        let width = match field("width").map(Value::as_f64) {
            None => None,
            Some(Some(width)) if (1.0..=4_000.0).contains(&width) => Some(width as f32),
            Some(_) => return Err("the `width` of a column is a number of px from 1 to 4000"),
        };
        let align = match field("align").map(Value::as_str) {
            None | Some(Some("start")) => TextHorizontalAlignment::Start,
            Some(Some("center")) => TextHorizontalAlignment::Center,
            Some(Some("end")) => TextHorizontalAlignment::End,
            Some(_) => return Err("the `align` of a column is `start`, `center` or `end`"),
        };
        Ok(Column {
            key: key.clone(),
            label,
            width,
            align,
        })
    })
}

/// Every item of a list `one` can read, up to `most`. `null` is an empty
/// list.
fn read<T>(
    value: &Value,
    most: usize,
    mut one: impl FnMut(&Value) -> Result<T, &'static str>,
) -> Read<T> {
    let items = match value {
        Value::Null => return (Vec::new(), None),
        Value::Array(items) => items,
        _ => return (Vec::new(), Some("the attribute takes a list")),
    };
    let mut problem = (items.len() > most).then_some("the list is too long; its end is left out");
    let mut out = Vec::new();
    for item in items.iter().take(most) {
        match one(item) {
            Ok(item) => out.push(item),
            Err(what) => problem = problem.or(Some(what)),
        }
    }
    (out, problem)
}
