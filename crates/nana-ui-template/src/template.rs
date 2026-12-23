//! A parsed file, shared by everything that shows it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use nana_ui_runtime::{AppContext, StableNodeId};
use serde_json::Value;

use crate::allow::AllowList;
use crate::compile::{Notes, compile};
use crate::diagnostic::{Diagnostic, DiagnosticKind, Findings, Positions};
use crate::expr::Expr;
use crate::instance::{InstanceError, MountError, MountedTemplate, cost, mount};
use crate::limits::Limits;
use crate::markup;
use crate::node::{Cost, Element, ElementStyle, Kind, Node, Piece};
use crate::paths::{DataPath, collapse};
use crate::style::Styles;

/// What instances read of a template.
pub(crate) struct Compiled {
    pub root: Arc<Element>,
    pub styles: Styles,
    /// Whether any element's rules depend on a `:class`.
    pub follows_classes: bool,
    paths: Vec<DataPath>,
    limit: Cost,
    /// Whether an instance may go over `limit`, given the data for it.
    may_exceed: bool,
    sites: Vec<Site>,
    warnings: Mutex<Vec<Diagnostic>>,
}

/// An expression's place in the file, and whether it was warned about.
struct Site {
    line: u32,
    column: u32,
    warned: AtomicBool,
}

impl Compiled {
    /// Note that `expr` met data it cannot use. Only the first time counts:
    /// a template shown a thousand times over wrong data is one mistake.
    pub fn warn(&self, expr: &Expr, message: &str) {
        let Some(site) = self.sites.get(expr.site) else {
            return;
        };
        if !site.warned.swap(true, Ordering::Relaxed) {
            self.warnings
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(Diagnostic {
                    kind: DiagnosticKind::Type,
                    line: site.line,
                    column: site.column,
                    message: message.to_owned(),
                });
        }
    }

    /// Refuse data that would cost more than an instance may.
    pub fn check(&self, data: &Value) -> Result<(), InstanceError> {
        if !self.may_exceed {
            return Ok(());
        }
        match exceeded(cost(&self.root, data, self.limit), self.limit) {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

/// The first limit `cost` goes over.
fn exceeded(cost: Cost, limit: Cost) -> Option<InstanceError> {
    if cost.nodes > limit.nodes {
        Some(InstanceError::TooManyNodes { limit: limit.nodes })
    } else if cost.bindings > limit.bindings {
        let limit = limit.bindings;
        Some(InstanceError::TooManyBindings { limit })
    } else if cost.text > limit.text {
        Some(InstanceError::TooMuchText { limit: limit.text })
    } else {
        None
    }
}

/// A template ready to show. Cloning shares it; what it holds, styles
/// included, is freed with the last clone and the last instance.
#[derive(Clone)]
pub struct Template(pub(crate) Arc<Compiled>);

impl Template {
    /// Read and check `source`. A template either comes out whole or not at
    /// all; the diagnostics name every problem found, in file order.
    ///
    /// Safe on input nobody checked: time and memory are bounded by
    /// `limits`, and no input panics or exhausts the stack.
    pub fn parse(
        source: &str,
        limits: &Limits,
        allow: &AllowList,
    ) -> Result<Self, Vec<Diagnostic>> {
        let limits = limits.bounded();
        let mut findings = Findings::default();
        if source.len() > limits.source_bytes {
            let limit = limits.source_bytes;
            findings.push(
                0,
                DiagnosticKind::Limit,
                format!("the file is larger than {limit} bytes"),
            );
            return Err(findings.finish(source));
        }
        let Some(blocks) = markup::read(source, &limits, &mut findings) else {
            return Err(findings.finish(source));
        };
        let styles = Styles::parse(source, &blocks.styles, allow, &limits, &mut findings);
        let (root, Notes { paths, sites }) = compile(
            source,
            &blocks.template,
            allow,
            &limits,
            &styles,
            &mut findings,
        );
        let limit = Cost::limit(limits.nodes, limits.text_bytes);
        let (least, most) = root
            .as_ref()
            .map_or_else(Default::default, |root| root.span());
        if let Some(error) = exceeded(least, limit) {
            findings.push(
                0,
                DiagnosticKind::Limit,
                format!("no data can fit the template: {error}"),
            );
        }
        let root = match root {
            Some(root) if findings.is_empty() => root,
            _ => return Err(findings.finish(source)),
        };
        Ok(Self(Arc::new(Compiled {
            follows_classes: follows_classes(&root),
            root,
            styles,
            paths: collapse(paths),
            limit,
            may_exceed: most.is_none_or(|most| !most.within(limit)),
            sites: place(source, &sites),
            warnings: Mutex::default(),
        })))
    }

    /// The data the template reads, sorted, none inside another. Data that
    /// is equal at every one of these shows the same.
    pub fn data_paths(&self) -> &[DataPath] {
        &self.0.paths
    }

    /// Type errors met while showing data, each place in the file once.
    /// Taking them does not make a place report again.
    pub fn take_warnings(&self) -> Vec<Diagnostic> {
        std::mem::take(
            &mut *self
                .0
                .warnings
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    /// How many nodes `data` would show, counted up to one more than the
    /// template's limit.
    pub fn node_count(&self, data: &Value) -> usize {
        let limit = Cost {
            nodes: self.0.limit.nodes,
            bindings: usize::MAX,
            text: usize::MAX,
        };
        cost(&self.0.root, data, limit).nodes
    }

    /// Show `data` as the last child of `parent`. Inside a view, make an
    /// [`Instance`](crate::Instance) instead.
    pub fn mount(
        &self,
        cx: &mut AppContext,
        parent: StableNodeId,
        data: impl Into<Arc<Value>>,
    ) -> Result<MountedTemplate, MountError> {
        mount(self, cx, parent, data.into())
    }
}

impl std::fmt::Debug for Template {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Template")
            .field("root", &self.0.root.tag)
            .field("data_paths", &self.0.paths)
            .finish_non_exhaustive()
    }
}

/// Whether anything in `element` waits for a `:class` to know its rules.
fn follows_classes(element: &Element) -> bool {
    let inside = |node: &Node| match node {
        Node::Element(child) => follows_classes(child),
        Node::Choice(branches) => branches
            .iter()
            .any(|branch| follows_classes(&branch.element)),
        Node::Repeat(repeat) => follows_classes(&repeat.element),
    };
    matches!(element.style, ElementStyle::Bound { .. })
        || match &element.kind {
            Kind::Column(nodes) | Kind::Row(nodes) => nodes.iter().any(inside),
            Kind::Inline(pieces) => pieces
                .iter()
                .any(|piece| matches!(piece, Piece::Node(node) if inside(node))),
            Kind::Text(_) | Kind::Component(..) => false,
        }
}

/// Lines and columns of `offsets`, which are not in file order: a loop's
/// key is read before the attributes written ahead of it.
fn place(source: &str, offsets: &[usize]) -> Vec<Site> {
    let mut order: Vec<usize> = (0..offsets.len()).collect();
    order.sort_by_key(|at| offsets[*at]);
    let mut positions = Positions::new(source);
    let mut placed = vec![(1, 1); offsets.len()];
    for at in order {
        placed[at] = positions.at(offsets[at]);
    }
    placed
        .into_iter()
        .map(|(line, column)| Site {
            line,
            column,
            warned: AtomicBool::new(false),
        })
        .collect()
}
