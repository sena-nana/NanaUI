//! One use of a template, over its own data.

use std::cell::Cell;
use std::fmt;
use std::sync::Arc;

use nana_ui_runtime::view::{AnyView, Signal, signal};
use nana_ui_runtime::{AppContext, FrameworkError, MountedView, StableNodeId};
use serde_json::Value;

use crate::env::Env;
use crate::expr::{Expr, Locals, Scope, Val, evaluate};
use crate::node::{Element, Node};
use crate::render;
use crate::template::Template;

/// Why data was not shown. What was shown before stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum InstanceError {
    /// The data would show more nodes than
    /// [`Limits::nodes`](crate::Limits::nodes).
    TooManyNodes { limit: usize },
    /// The view the instance belonged to is gone.
    Unmounted,
}

impl fmt::Display for InstanceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyNodes { limit } => {
                write!(formatter, "the data shows more than {limit} nodes")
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
    data: Signal<Arc<Value>>,
}

impl Instance {
    /// Fails when `data` would show too many nodes.
    #[track_caller]
    pub fn new(template: &Template, data: impl Into<Arc<Value>>) -> Result<Self, InstanceError> {
        let data = data.into();
        template.0.check(&data)?;
        Ok(Self {
            template: template.clone(),
            data: signal(data),
        })
    }

    /// The controls showing the data. Later updates change them in place.
    pub fn view(&self) -> AnyView {
        render::element(
            &self.template.0.root,
            &Env {
                template: Arc::clone(&self.template.0),
                data: self.data,
                row: None,
                classes: None,
            },
        )
    }

    /// Show `data` instead. Only what it changes is touched; equal data
    /// changes nothing.
    pub fn update(&self, data: impl Into<Arc<Value>>) -> Result<(), InstanceError> {
        let data = data.into();
        if self.data.defined_at().is_none() {
            return Err(InstanceError::Unmounted);
        }
        let same = self
            .data
            .with_untracked(|current| Arc::ptr_eq(current, &data) || **current == *data);
        if !same {
            self.template.0.check(&data)?;
            self.data.set(data);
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
    template.0.check(&data)?;
    let mut made = None;
    let view = cx.mount_view(parent, || {
        // The signal has to be made in here to belong to the mounted view.
        let instance = Instance {
            template: template.clone(),
            data: signal(data),
        };
        made.insert(instance).view()
    })?;
    let instance = made.ok_or(FrameworkError::InvalidInput)?;
    Ok(MountedTemplate { instance, view })
}

/// Nodes `root` shows for `data`, stopping once past `limit`: the walk is
/// then bounded by the limit, however long the lists are.
pub(crate) fn count_nodes(root: &Element, data: &Value, limit: usize) -> usize {
    let mut counter = Counter {
        data,
        rows: Vec::new(),
        limit,
        count: 0,
    };
    counter.element(root);
    counter.count
}

struct Counter<'a> {
    data: &'a Value,
    rows: Vec<(&'a Value, usize)>,
    limit: usize,
    count: usize,
}

impl<'a> Counter<'a> {
    fn eval<R>(&self, expr: &'a Expr, use_value: impl FnOnce(Val<'_>) -> R) -> R {
        let scope = Scope {
            data: self.data,
            locals: Locals::Borrowed(&self.rows),
        };
        // Bindings meet the same error and report it.
        use_value(evaluate(&expr.node, scope, &Cell::new(None)))
    }

    fn element(&mut self, element: &'a Element) {
        self.count += element.own_nodes();
        for node in element.children() {
            if self.count > self.limit {
                return;
            }
            match node {
                Node::Element(child) => self.element(child),
                Node::Choice(branches) => {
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
                    let scope = Scope {
                        data: self.data,
                        locals: Locals::Borrowed(&self.rows),
                    };
                    let list = match evaluate(&repeat.list.node, scope, &Cell::new(None)) {
                        Val::Json(Value::Array(items)) => items,
                        _ => continue,
                    };
                    for (index, item) in list.iter().enumerate() {
                        if self.count > self.limit {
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
}
