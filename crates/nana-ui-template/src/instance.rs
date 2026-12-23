//! One use of a template, over its own data.

use std::cell::Cell;
use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

use nana_ui_runtime::view::{AnyView, IntoView, Signal, signal};
use nana_ui_runtime::{AppContext, FrameworkError, MountedView, StableNodeId};
use serde_json::Value;

use crate::allow::AttrKind;
use crate::control::grown;
use crate::event::{Event, EventContext, Handler};
use crate::expr::{Expr, Locals, Scope, Val, evaluate, text_of};
use crate::limits::{
    MAX_TEXT_BYTES, MAX_VIRTUAL_ROWS, VIRTUAL_ROWS_BUILT, VIRTUAL_ROWS_PER_BINDING,
};
use crate::node::{AttrSource, Cost, Element, Kind, Node, Repeat, TextPart, TextRun, choice_cost};
use crate::render;
use crate::template::Template;

/// Why data was not shown. What was shown before stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum InstanceError {
    /// The data would show more nodes than
    /// [`Limits::nodes`](crate::Limits::nodes).
    TooManyNodes { limit: usize },
    /// The data would keep more conditions, loops, rows and values bound
    /// than four for each of [`Limits::nodes`](crate::Limits::nodes).
    TooManyBindings { limit: usize },
    /// The data would show more text than
    /// [`Limits::text_bytes`](crate::Limits::text_bytes).
    TooMuchText { limit: usize },
    /// The local state is neither an object nor `null`.
    InvalidState,
    /// The local state takes more than `limit` bytes.
    TooMuchState { limit: usize },
    /// The view the instance belonged to is gone.
    Unmounted,
}

impl fmt::Display for InstanceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyNodes { limit } => {
                write!(formatter, "the data shows more than {limit} nodes")
            }
            Self::TooManyBindings { limit } => {
                write!(formatter, "the data keeps more than {limit} values bound")
            }
            Self::TooMuchText { limit } => {
                write!(formatter, "the data shows more than {limit} bytes of text")
            }
            Self::InvalidState => formatter.write_str("the local state is not an object"),
            Self::TooMuchState { limit } => {
                write!(formatter, "the local state takes more than {limit} bytes")
            }
            Self::Unmounted => formatter.write_str("the template is no longer shown"),
        }
    }
}

impl std::error::Error for InstanceError {}

/// Why a template was not mounted or unmounted.
#[derive(Debug)]
#[non_exhaustive]
pub enum MountError {
    Instance(InstanceError),
    Framework(FrameworkError),
}

impl fmt::Display for MountError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Instance(error) => error.fmt(formatter),
            Self::Framework(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for MountError {}

impl From<InstanceError> for MountError {
    fn from(error: InstanceError) -> Self {
        Self::Instance(error)
    }
}

impl From<FrameworkError> for MountError {
    fn from(error: FrameworkError) -> Self {
        Self::Framework(error)
    }
}

/// A template with data, to place in a view. Make it where the view is
/// built, such as a list's row function: it belongs to that scope and goes
/// with it.
#[derive(Clone)]
pub struct Instance {
    template: Template,
    signals: Signals,
}

/// What an instance shows and where its events go. All of it belongs to the
/// scope the instance was made in.
#[derive(Clone, Copy)]
pub(crate) struct Signals {
    pub data: Signal<Arc<Value>>,
    pub state: Signal<Arc<Value>>,
    pub handler: Signal<Option<Handler>>,
}

impl Signals {
    #[track_caller]
    fn new(data: Arc<Value>, state: Arc<Value>) -> Self {
        Self {
            data: signal(data),
            state: signal(state),
            handler: signal(None),
        }
    }

    pub fn is_gone(&self) -> bool {
        self.data.defined_at().is_none()
    }
}

impl Instance {
    /// Fails when `data` would go over what the template's limits give one
    /// instance. All local state starts as `null`.
    #[track_caller]
    pub fn new(template: &Template, data: impl Into<Arc<Value>>) -> Result<Self, InstanceError> {
        Self::with_state(template, data, &Value::Null)
    }

    /// Like [`Self::new`], with an object to start the local state from. It
    /// takes the names declared with
    /// [`AllowList::state`](crate::AllowList::state): others are left out,
    /// and those `state` does not have start as `null`.
    #[track_caller]
    pub fn with_state(
        template: &Template,
        data: impl Into<Arc<Value>>,
        state: &Value,
    ) -> Result<Self, InstanceError> {
        let data = data.into();
        let state = template.0.state(state)?;
        template.0.check(&data, &state)?;
        Ok(Self {
            template: template.clone(),
            signals: Signals::new(data, state),
        })
    }

    /// Send the template's events to `handler`, in place of any before. The
    /// handler goes with the instance's scope; events nobody handles are
    /// dropped.
    pub fn on_event(&self, handler: impl Fn(Event, &mut EventContext<'_>) + 'static) {
        if !self.signals.is_gone() {
            self.signals.handler.set(Some(Rc::new(handler)));
        }
    }

    /// The local state now, tracked like a signal; `null` once the scope the
    /// instance was made in is gone.
    pub fn state(&self) -> Arc<Value> {
        if self.signals.is_gone() {
            return Arc::default();
        }
        self.signals.state.get()
    }

    /// Replace all of the local state, read as [`Self::with_state`] does.
    pub fn reset_state(&self, state: &Value) -> Result<(), InstanceError> {
        if self.signals.is_gone() {
            return Err(InstanceError::Unmounted);
        }
        let compiled = &self.template.0;
        let state = compiled.state(state)?;
        let data = self.signals.data.with_untracked(Arc::clone);
        compiled.check(&data, &state)?;
        self.signals.state.set_if_changed(state);
        Ok(())
    }

    /// The controls showing the data, in a container that clips them. Later
    /// updates change them in place. Empty once the scope the instance was
    /// made in is gone.
    pub fn view(&self) -> AnyView {
        self.framed(false)
    }

    /// Like [`Instance::view`], but the container takes the whole of the
    /// space the host gives it instead of the height of its content. For a
    /// card whose size the host decides: the template's root can cover it
    /// with `height: 100%`.
    pub fn filling_view(&self) -> AnyView {
        self.framed(true)
    }

    fn framed(&self, fill: bool) -> AnyView {
        if self.signals.is_gone() {
            return ().into_any();
        }
        render::instance(&self.template, self.signals, fill)
    }

    /// Show `data` instead. Only what it changes is touched; equal data
    /// changes nothing, and local state stays.
    pub fn update(&self, data: impl Into<Arc<Value>>) -> Result<(), InstanceError> {
        let data = data.into();
        if self.signals.is_gone() {
            return Err(InstanceError::Unmounted);
        }
        let same = self
            .signals
            .data
            .with_untracked(|current| Arc::ptr_eq(current, &data) || **current == *data);
        if !same {
            let state = self.signals.state.with_untracked(Arc::clone);
            self.template.0.check(&data, &state)?;
            self.signals.data.set(data);
        }
        Ok(())
    }
}

/// A template mounted under a node of its own accord, by
/// [`Template::mount`].
pub struct MountedTemplate {
    instance: Instance,
    view: MountedView,
}

impl MountedTemplate {
    /// See [`Instance::update`].
    pub fn update(&self, data: impl Into<Arc<Value>>) -> Result<(), InstanceError> {
        self.instance.update(data)
    }

    /// The mounted instance, for its state and events.
    pub fn instance(&self) -> &Instance {
        &self.instance
    }

    pub fn roots(&self) -> &[StableNodeId] {
        self.view.roots()
    }

    /// Remove the nodes and everything that updated them.
    pub fn unmount(self, cx: &mut AppContext) -> Result<(), FrameworkError> {
        self.view.unmount(cx)
    }
}

pub(crate) fn mount(
    template: &Template,
    cx: &mut AppContext,
    parent: StableNodeId,
    data: Arc<Value>,
) -> Result<MountedTemplate, MountError> {
    let state = template.0.state(&Value::Null)?;
    template.0.check(&data, &state)?;
    let mut made = None;
    let view = cx.mount_view(parent, || {
        // The signals have to be made in here to belong to the mounted view.
        let instance = Instance {
            template: template.clone(),
            signals: Signals::new(data, state),
        };
        made.insert(instance).view()
    })?;
    let instance = made.ok_or(FrameworkError::InvalidInput)?;
    Ok(MountedTemplate { instance, view })
}

/// What `root` costs for `data` and `state`, stopping once past `limit`: the walk is
/// then bounded by the limit, however long the lists are.
pub(crate) fn cost(root: &Element, data: &Value, state: &Value, limit: Cost) -> Cost {
    let mut counter = Counter {
        data,
        state,
        rows: Vec::new(),
        limit,
        cost: Cost::default(),
    };
    counter.element(root);
    counter.cost
}

struct Counter<'a> {
    data: &'a Value,
    state: &'a Value,
    rows: Vec<(&'a Value, usize)>,
    limit: Cost,
    cost: Cost,
}

impl<'a> Counter<'a> {
    fn eval<R>(&self, expr: &'a Expr, use_value: impl FnOnce(Val<'_>) -> R) -> R {
        let scope = Scope {
            data: self.data,
            state: self.state,
            locals: Locals::Borrowed(&self.rows),
        };
        // Bindings meet the same error and report it.
        use_value(evaluate(&expr.node, scope, &Cell::new(None)))
    }

    /// Count `more`, and say whether there is room to go on.
    fn add(&mut self, more: Cost) -> bool {
        self.cost = self.cost + more;
        self.cost.within(self.limit)
    }

    fn text(&self, run: &'a TextRun) -> usize {
        let parts = run.0.iter().map(|part| match part {
            TextPart::Literal(text) => text.len(),
            TextPart::Value(expr) => self.bytes(expr),
        });
        parts.sum::<usize>().min(MAX_TEXT_BYTES)
    }

    fn bytes(&self, expr: &'a Expr) -> usize {
        self.eval(expr, |value| text_of(&value).map_or(0, |text| text.len()))
    }

    fn element(&mut self, element: &'a Element) {
        // What is over is not worth evaluating.
        if !self.add(element.own_cost()) {
            return;
        }
        let mut text: usize = element.runs().into_iter().map(|run| self.text(run)).sum();
        if let Kind::Component(_, attrs) = &element.kind {
            for attr in attrs.iter().filter(|attr| attr.kind == AttrKind::Text) {
                let bytes = match &attr.source {
                    AttrSource::Fixed(value) => value.as_str().map_or(0, str::len),
                    AttrSource::Bound(expr) => self.bytes(expr),
                };
                text += bytes.min(MAX_TEXT_BYTES);
            }
        }
        let shown = Cost {
            text,
            ..Cost::default()
        };
        if !self.add(shown) {
            return;
        }
        if let Kind::Component(component, attrs) = &element.kind
            && let Some(grows) = component.grows
        {
            let more = grown(grows, self.limit, &mut |name, read| match attrs
                .iter()
                .find(|attr| attr.name == name)
                .map(|a| &a.source)
            {
                Some(AttrSource::Fixed(value)) => read(value),
                Some(AttrSource::Bound(expr)) => self.eval(expr, |value| {
                    if let Val::Json(value) = value {
                        read(value);
                    }
                }),
                None => {}
            });
            if !self.add(more) {
                return;
            }
        }
        if let Kind::Virtual(repeat, _) = &element.kind {
            self.virtual_rows(repeat);
        }
        for node in element.children() {
            if !self.cost.within(self.limit) {
                return;
            }
            self.node(node);
        }
    }

    /// The items `repeat` goes over, for now.
    fn items(&self, repeat: &'a Repeat) -> &'a [Value] {
        let scope = Scope {
            data: self.data,
            state: self.state,
            locals: Locals::Borrowed(&self.rows),
        };
        match evaluate(&repeat.list.node, scope, &Cell::new(None)) {
            Val::Json(Value::Array(items)) => items,
            _ => &[],
        }
    }

    /// The rows of a `VirtualList` count as the most that can exist at a
    /// time, wherever it is scrolled to.
    fn virtual_rows(&mut self, repeat: &'a Repeat) {
        let items = self.items(repeat);
        let items = &items[..items.len().min(MAX_VIRTUAL_ROWS)];
        let kept = Cost {
            bindings: items.len() / VIRTUAL_ROWS_PER_BINDING,
            ..Cost::default()
        };
        if !self.add(kept) {
            return;
        }
        let around = self.cost;
        let mut built = VecDeque::with_capacity(VIRTUAL_ROWS_BUILT);
        let mut now = Cost::default();
        let mut most = Cost::default();
        for (index, item) in items.iter().enumerate() {
            self.cost = Cost::default();
            self.rows.push((item, index));
            self.add(repeat.row_cost());
            self.element(&repeat.element);
            self.rows.pop();
            if built.len() == VIRTUAL_ROWS_BUILT
                && let Some(gone) = built.pop_front()
            {
                now = now - gone;
            }
            built.push_back(self.cost);
            now = now + self.cost;
            most = most.max(now);
            self.cost = around + most;
            if !self.cost.within(self.limit) {
                return;
            }
        }
        self.cost = around + most;
    }

    fn node(&mut self, node: &'a Node) {
        match node {
            Node::Element(child) => self.element(child),
            Node::Choice(branches) => {
                if !self.add(choice_cost(branches)) {
                    return;
                }
                let chosen = branches.iter().find(|branch| {
                    branch
                        .test
                        .as_ref()
                        .is_none_or(|test| self.eval(test, |value| value.truthy()))
                });
                if let Some(branch) = chosen {
                    self.element(&branch.element);
                }
            }
            Node::Repeat(repeat) => {
                if !self.add(repeat.own_cost()) {
                    return;
                }
                for (index, item) in self.items(repeat).iter().enumerate() {
                    if !self.add(repeat.row_cost()) {
                        return;
                    }
                    self.rows.push((item, index));
                    self.element(&repeat.element);
                    self.rows.pop();
                }
            }
        }
    }
}
