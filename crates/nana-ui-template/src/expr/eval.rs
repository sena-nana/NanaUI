//! Evaluates an expression over JSON.
//!
//! Nothing gives nothing: a missing field, an index out of range and
//! arithmetic or ordering with `null` are all `null`, which shows as empty
//! text and counts as false. Values of the wrong type also give `null`, but
//! are noted so the author hears of them.

use std::borrow::Cow;
use std::cell::Cell;
use std::sync::Arc;

use serde_json::{Number, Value};

use super::{Binary, Node};
use crate::limits::MAX_TEXT_BYTES;

/// The row a `v-for` variable stands for.
#[derive(Clone)]
pub(crate) struct Local {
    pub item: Arc<Value>,
    pub index: usize,
}

impl PartialEq for Local {
    /// Rows keep the same allocation while their item is equal, so an
    /// unchanged row compares without a walk over it.
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
            && (Arc::ptr_eq(&self.item, &other.item) || self.item == other.item)
    }
}

/// The rows of the enclosing `v-for`s, outermost first.
#[derive(Clone, Copy)]
pub(crate) enum Locals<'a, 'r> {
    Shared(&'a [Local]),
    /// For a walk that never outlives the data, such as counting nodes.
    Borrowed(&'r [(&'a Value, usize)]),
}

impl<'a> Locals<'a, '_> {
    fn get(self, depth: usize) -> Option<(&'a Value, usize)> {
        match self {
            Self::Shared(rows) => rows.get(depth).map(|row| (&*row.item, row.index)),
            Self::Borrowed(rows) => rows.get(depth).copied(),
        }
    }
}

/// What names stand for during one evaluation.
#[derive(Clone, Copy)]
pub(crate) struct Scope<'a, 'r> {
    pub data: &'a Value,
    pub state: &'a Value,
    pub locals: Locals<'a, 'r>,
}

/// A value during evaluation. Data stays borrowed: showing a field copies
/// nothing until it becomes text.
#[derive(Debug, Clone)]
pub(crate) enum Val<'a> {
    Null,
    Bool(bool),
    Number(f64),
    Text(Cow<'a, str>),
    Json(&'a Value),
}

impl<'a> Val<'a> {
    /// `value` with its scalars out of JSON. Numbers stay there, where large
    /// integers are exact.
    pub fn of(value: &'a Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(value) => Self::Bool(*value),
            Value::String(text) => Self::Text(Cow::Borrowed(text)),
            Value::Number(_) | Value::Array(_) | Value::Object(_) => Self::Json(value),
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            Self::Json(value) => value.as_f64(),
            _ => None,
        }
    }

    /// As a condition: `null`, `false`, `0` and `""` are false.
    pub fn truthy(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(value) => *value,
            Self::Text(text) => !text.is_empty(),
            Self::Number(_) | Self::Json(_) => self.as_number() != Some(0.0),
        }
    }

    pub fn into_json(self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(value) => Value::Bool(value),
            Self::Number(value) => json_number(value),
            Self::Text(text) => Value::String(text.into_owned()),
            Self::Json(value) => value.clone(),
        }
    }
}

/// An integer where `value` is one, so `date(asset.time / 1000)` gives its
/// formatter the same kind of number the data would.
fn json_number(value: f64) -> Value {
    const EXACT: f64 = 9_007_199_254_740_992.0;
    if value.fract() == 0.0 && value.abs() <= EXACT {
        Value::from(value as i64)
    } else {
        Number::from_f64(value).map_or(Value::Null, Value::Number)
    }
}

/// `value` as shown text; `None` for a list or an object.
pub(crate) fn text_of<'a>(value: &Val<'a>) -> Option<Cow<'a, str>> {
    Some(match value {
        Val::Null => Cow::Borrowed(""),
        Val::Bool(true) => Cow::Borrowed("true"),
        Val::Bool(false) => Cow::Borrowed("false"),
        Val::Text(text) => text.clone(),
        Val::Number(value) => Cow::Owned(json_number(*value).to_string()),
        Val::Json(Value::Number(number)) => Cow::Owned(number.to_string()),
        Val::Json(_) => return None,
    })
}

/// The value of `node`. `mismatch` receives the first type error met.
pub(crate) fn evaluate<'a>(
    node: &'a Node,
    scope: Scope<'a, '_>,
    mismatch: &Cell<Option<&'static str>>,
) -> Val<'a> {
    let eval = |node| evaluate(node, scope, mismatch);
    let wrong = |what| {
        if mismatch.get().is_none() {
            mismatch.set(Some(what));
        }
        Val::Null
    };
    match node {
        Node::Null => Val::Null,
        Node::Bool(value) => Val::Bool(*value),
        Node::Number(value) => Val::Number(*value),
        Node::Text(text) => Val::Text(Cow::Borrowed(text)),
        Node::Data(name) => scope.data.get(name).map_or(Val::Null, Val::of),
        Node::State => Val::of(scope.state),
        Node::Item(depth) => scope
            .locals
            .get(*depth)
            .map_or(Val::Null, |(item, _)| Val::of(item)),
        Node::Index(depth) => scope
            .locals
            .get(*depth)
            .map_or(Val::Null, |(_, index)| Val::Number(index as f64)),
        Node::Member(of, name) => match eval(of) {
            Val::Null => Val::Null,
            Val::Json(Value::Object(fields)) => fields.get(name).map_or(Val::Null, Val::of),
            Val::Json(Value::Array(items)) if name == "length" => Val::Number(items.len() as f64),
            Val::Text(text) if name == "length" => Val::Number(text.chars().count() as f64),
            _ => wrong("a field is read from a value that has none"),
        },
        Node::At(of, index) => match (eval(of), eval(index)) {
            (Val::Null, _) | (_, Val::Null) => Val::Null,
            (Val::Json(Value::Object(fields)), Val::Text(name)) => {
                fields.get(&*name).map_or(Val::Null, Val::of)
            }
            (Val::Json(Value::Array(items)), index) => match index.as_number() {
                Some(at) if at >= 0.0 && at.fract() == 0.0 => {
                    items.get(at as usize).map_or(Val::Null, Val::of)
                }
                Some(_) => Val::Null,
                None => wrong("a list is indexed by something other than a number"),
            },
            _ => wrong("`[ ]` is used on a value it does not apply to"),
        },
        Node::Not(of) => Val::Bool(!eval(of).truthy()),
        Node::Negate(of) => match eval(of) {
            Val::Null => Val::Null,
            value => match value.as_number() {
                Some(value) => Val::Number(-value),
                None => wrong("`-` needs a number"),
            },
        },
        Node::Conditional(test, then, otherwise) => {
            if eval(test).truthy() {
                eval(then)
            } else {
                eval(otherwise)
            }
        }
        Node::Binary(Binary::And, left, right) => match eval(left) {
            left if left.truthy() => eval(right),
            left => left,
        },
        Node::Binary(Binary::Or, left, right) => match eval(left) {
            left if left.truthy() => left,
            _ => eval(right),
        },
        Node::Binary(operator, left, right) => {
            binary(*operator, eval(left), eval(right)).unwrap_or_else(wrong)
        }
        Node::Format(formatter, arguments) => {
            let arguments: Vec<Value> = arguments
                .iter()
                .map(|argument| eval(argument).into_json())
                .collect();
            // Nothing formats as nothing, whatever the formatter.
            if arguments.first().is_some_and(Value::is_null) {
                return Val::Null;
            }
            match formatter(&arguments) {
                Some(text) => Val::Text(Cow::Owned(text)),
                None => wrong("a formatter does not take this value"),
            }
        }
    }
}

/// An operator over two values already evaluated.
fn binary<'a>(operator: Binary, left: Val<'a>, right: Val<'a>) -> Result<Val<'a>, &'static str> {
    if matches!(operator, Binary::Equal | Binary::NotEqual) {
        return Ok(Val::Bool(
            equal(&left, &right) == (operator == Binary::Equal),
        ));
    }
    if left.is_null() || right.is_null() {
        return Ok(Val::Null);
    }
    if let (Some(left), Some(right)) = (left.as_number(), right.as_number()) {
        return Ok(match operator {
            Binary::Less => Val::Bool(left < right),
            Binary::LessEqual => Val::Bool(left <= right),
            Binary::Greater => Val::Bool(left > right),
            Binary::GreaterEqual => Val::Bool(left >= right),
            Binary::Add => finite(left + right),
            Binary::Subtract => finite(left - right),
            Binary::Multiply => finite(left * right),
            Binary::Divide => finite(left / right),
            Binary::Or | Binary::And | Binary::Equal | Binary::NotEqual => Val::Null,
        });
    }
    if let (Val::Text(left), Val::Text(right)) = (&left, &right) {
        match operator {
            Binary::Less => return Ok(Val::Bool(left < right)),
            Binary::LessEqual => return Ok(Val::Bool(left <= right)),
            Binary::Greater => return Ok(Val::Bool(left > right)),
            Binary::GreaterEqual => return Ok(Val::Bool(left >= right)),
            _ => {}
        }
    }
    if operator == Binary::Add
        && (matches!(left, Val::Text(_)) || matches!(right, Val::Text(_)))
        && let (Some(left), Some(right)) = (text_of(&left), text_of(&right))
    {
        if left.len() + right.len() > MAX_TEXT_BYTES {
            return Err("joined text is too long");
        }
        return Ok(Val::Text(Cow::Owned(left.into_owned() + &right)));
    }
    Err(match operator {
        Binary::Add => "`+` needs numbers or text",
        Binary::Subtract | Binary::Multiply | Binary::Divide => "arithmetic needs numbers",
        _ => "values of different types have no order",
    })
}

/// Dividing by zero gives nothing rather than infinity.
fn finite<'a>(value: f64) -> Val<'a> {
    if value.is_finite() {
        Val::Number(value)
    } else {
        Val::Null
    }
}

/// Equality without conversion: `1 == "1"` is false.
fn equal(left: &Val<'_>, right: &Val<'_>) -> bool {
    if let (Some(left), Some(right)) = (left.as_number(), right.as_number()) {
        return left == right;
    }
    match (left, right) {
        (Val::Null, Val::Null) => true,
        (Val::Bool(left), Val::Bool(right)) => left == right,
        (Val::Text(left), Val::Text(right)) => left == right,
        (Val::Json(left), Val::Json(right)) => left == right,
        _ => false,
    }
}
