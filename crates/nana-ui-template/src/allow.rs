//! What a host lets a template use: data names, formatters, style variables
//! and its own components, attribute by attribute.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use nana_ui_core::Icon;
use nana_ui_css::ComponentValue;
use nana_ui_runtime::view::AnyView;
use serde_json::Value;

use crate::control::{BUILTIN_ELEMENTS, Grows, Icons};
use crate::expr::{Formatter, STATE};
use crate::limits::MAX_STATE_KEYS;
use crate::props::Props;
use crate::style;

/// What templates of one kind may use. [`Self::new`] has the elements that
/// only show something (`Column`, `Row`, `Inline`, `Text`, `Scroll`,
/// `VirtualList`, `Table`, `Progress`) and nothing else. The ones that take
/// input (`Button`, `TextInput`, `TextArea`, `Switch`, `Select`, `Segmented`,
/// `Slider`) come with [`Self::events`] or [`Self::state`].
#[derive(Clone, Default)]
pub struct AllowList {
    pub(crate) data: BTreeSet<String>,
    pub(crate) formatters: BTreeMap<String, Formatter>,
    pub(crate) components: BTreeMap<String, Arc<Component>>,
    pub(crate) variables: BTreeMap<String, Vec<ComponentValue>>,
    pub(crate) state: BTreeSet<String>,
    pub(crate) events: bool,
    pub(crate) icons: Icons,
}

/// A registration the host got wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowError(String);

impl fmt::Display for AllowError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for AllowError {}

impl AllowList {
    pub fn new() -> Self {
        Self::default()
    }

    /// Name a top-level field of the data, such as `asset`.
    pub fn data(&mut self, name: &str) -> Result<&mut Self, AllowError> {
        self.free_name(name)?;
        self.data.insert(name.to_owned());
        Ok(self)
    }

    /// Add `name(value, …)` to expressions. The formatter answers `None` for
    /// arguments it cannot format, and is not called when the first one is
    /// `null`.
    pub fn formatter(
        &mut self,
        name: &str,
        format: impl Fn(&[Value]) -> Option<String> + Send + Sync + 'static,
    ) -> Result<&mut Self, AllowError> {
        self.free_name(name)?;
        self.formatters.insert(name.to_owned(), Arc::new(format));
        Ok(self)
    }

    /// Give the style variable `name` (`--text`) a value. A value that names
    /// the theme, such as `theme(text)` or `theme(radius-sm)`, follows theme
    /// switches; colours and plain lengths work too.
    pub fn variable(&mut self, name: &str, value: &str) -> Result<&mut Self, AllowError> {
        if name.len() < 3 || !name.starts_with("--") {
            return Err(AllowError(format!("`{name}` is not a variable name")));
        }
        let value = style::variable_value(value)
            .map_err(|reason| AllowError(format!("value of `{name}`: {reason}")))?;
        self.variables.insert(name.to_owned(), value);
        Ok(self)
    }

    /// Name an icon for the `icon` of buttons.
    pub fn icon(&mut self, name: &str, icon: Icon) -> Result<&mut Self, AllowError> {
        let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
        if name.is_empty() || !name.chars().all(valid) {
            return Err(AllowError(format!("`{name}` is not an icon name")));
        }
        self.icons.insert(name.to_owned(), icon);
        Ok(self)
    }

    /// Add a component of the host's own.
    pub fn component(&mut self, component: Component) -> Result<&mut Self, AllowError> {
        let name = component.name.clone();
        if !name.starts_with(|c: char| c.is_ascii_uppercase())
            || !name.chars().all(|c| c.is_ascii_alphanumeric())
        {
            return Err(AllowError(format!("`{name}` is not a component name")));
        }
        if BUILTIN_ELEMENTS.contains(&name.as_str()) || self.components.contains_key(&name) {
            return Err(AllowError(format!("`{name}` is already an element")));
        }
        self.components.insert(name, Arc::new(component));
        Ok(self)
    }

    /// Declare a name of the local state each instance keeps, such as the
    /// open tab. Templates read it as `state.name` and write it with
    /// `v-model="state.name"`, nothing else. Without any, both are refused.
    /// [`Instance::with_state`](crate::Instance::with_state) gives the
    /// values to start from.
    pub fn state(&mut self, name: &str) -> Result<&mut Self, AllowError> {
        if !is_name(name) {
            return Err(AllowError(format!("`{name}` cannot be a name")));
        }
        if self.state.is_empty() {
            self.free_name(STATE)?;
        }
        if self.state.len() == MAX_STATE_KEYS && !self.state.contains(name) {
            return Err(AllowError(format!(
                "there can be at most {MAX_STATE_KEYS} names of local state"
            )));
        }
        self.state.insert(name.to_owned());
        Ok(self)
    }

    /// Let templates name events: `@click="open(asset.id)"`. What they send
    /// goes to [`Instance::on_event`](crate::Instance::on_event). Without
    /// this, a file with an event is refused.
    pub fn events(&mut self) -> &mut Self {
        self.events = true;
        self
    }

    fn free_name(&self, name: &str) -> Result<(), AllowError> {
        if !is_name(name) || matches!(name, "true" | "false" | "null" | "undefined") {
            return Err(AllowError(format!("`{name}` cannot be a name")));
        }
        if self.data.contains(name)
            || self.formatters.contains_key(name)
            || (name == STATE && !self.state.is_empty())
        {
            return Err(AllowError(format!("`{name}` is already in use")));
        }
        Ok(())
    }
}

/// Whether `name` reads as one name in an expression.
pub(crate) fn is_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '$'))
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
}

pub(crate) type Build = dyn Fn(&Props) -> AnyView + Send + Sync;

/// A host component a template can name. It takes attributes, no children.
pub struct Component {
    pub(crate) name: String,
    pub(crate) attrs: Vec<Attr>,
    pub(crate) events: Vec<String>,
    /// The attribute `v-model` binds.
    pub(crate) model: Option<String>,
    pub(crate) nodes: usize,
    pub(crate) grows: Option<Grows>,
    pub(crate) build: Box<Build>,
}

impl Component {
    /// `build` runs once per place the component appears in and must build
    /// one root. Values that change arrive through [`Props`], not by building
    /// again.
    pub fn new(
        name: impl Into<String>,
        build: impl Fn(&Props) -> AnyView + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            attrs: Vec::new(),
            events: Vec::new(),
            model: None,
            nodes: 1,
            grows: None,
            build: Box::new(build),
        }
    }

    pub fn attr(mut self, attr: Attr) -> Self {
        self.attrs.retain(|known| known.name != attr.name);
        self.attrs.push(attr);
        self
    }

    /// Let a template name an event here: `@select="…"` for `select`. The
    /// component sends it with [`Props::emitter`].
    pub fn event(mut self, name: &str) -> Self {
        if !self.events.iter().any(|known| known == name) {
            self.events.push(name.to_owned());
        }
        self
    }

    /// Let `v-model` bind the attribute `name`: it then shows the local
    /// state, and the component writes with [`Props::model`].
    pub fn model(mut self, name: &str) -> Self {
        self.model = Some(name.to_owned());
        self
    }

    /// How many nodes one of it counts as against
    /// [`Limits::nodes`](crate::Limits::nodes): 1 unless set.
    pub fn nodes(mut self, nodes: usize) -> Self {
        self.nodes = nodes.max(1);
        self
    }

    pub(crate) fn grows(mut self, grows: Grows) -> Self {
        self.grows = Some(grows);
        self
    }
}

/// An attribute of a [`Component`]: its name, type and default.
#[derive(Debug, Clone)]
pub struct Attr {
    pub(crate) name: String,
    pub(crate) kind: AttrKind,
    pub(crate) default: Value,
    pub(crate) reads: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AttrKind {
    Text,
    Number,
    Bool,
    OneOf(Vec<String>),
    Json,
    /// What a `Select` or `Segmented` offers. Unlike [`Self::Json`] it can be
    /// written in the file, as JSON.
    Options,
    /// The columns of a `Table`, likewise.
    Columns,
}

impl AttrKind {
    /// Whether the attribute takes data as it is.
    pub fn is_data(&self) -> bool {
        matches!(self, Self::Json | Self::Options | Self::Columns)
    }
}

impl Attr {
    pub(crate) fn of(name: &str, kind: AttrKind) -> Self {
        Self::new(name, kind, Value::Null)
    }

    fn new(name: &str, kind: AttrKind, default: Value) -> Self {
        Self {
            name: name.to_owned(),
            kind,
            default,
            reads: None,
        }
    }

    /// Text; empty by default. Numbers and booleans become text.
    pub fn text(name: &str) -> Self {
        Self::new(name, AttrKind::Text, Value::from(""))
    }

    /// A number; 0 by default.
    pub fn number(name: &str) -> Self {
        Self::new(name, AttrKind::Number, Value::from(0))
    }

    /// `true` or `false`; `false` by default.
    pub fn bool(name: &str) -> Self {
        Self::new(name, AttrKind::Bool, Value::from(false))
    }

    /// One of `values`; the first by default.
    pub fn one_of<'a>(name: &str, values: impl IntoIterator<Item = &'a str>) -> Self {
        let values: Vec<String> = values.into_iter().map(str::to_owned).collect();
        let default = values.first().cloned().map_or(Value::Null, Value::from);
        Self::new(name, AttrKind::OneOf(values), default)
    }

    /// Any value, objects and lists included, as `:name="…"`; `null` by
    /// default.
    pub fn json(name: &str) -> Self {
        Self::new(name, AttrKind::Json, Value::Null)
    }

    /// Replace the default: used when the attribute is absent, `null` or of
    /// the wrong type.
    pub fn default_value(mut self, value: impl Into<Value>) -> Self {
        self.default = value.into();
        self
    }

    /// The fields of a [`Self::json`] value the component looks at. Without
    /// them, a template passing `asset` counts as reading all of it.
    pub fn reads<'a>(mut self, fields: impl IntoIterator<Item = &'a str>) -> Self {
        self.reads = Some(fields.into_iter().map(str::to_owned).collect());
        self
    }
}
