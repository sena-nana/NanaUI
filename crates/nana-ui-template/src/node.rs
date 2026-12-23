//! A checked template: what a file becomes once nothing in it can fail.

use std::sync::Arc;

use serde_json::Value;

use crate::allow::{AttrKind, Component};
use crate::expr::Expr;
use crate::style::Matched;

pub(crate) enum Node {
    Element(Arc<Element>),
    /// `v-if` and the `v-else-if`s and `v-else` after it.
    Choice(Arc<[Branch]>),
    Repeat(Arc<Repeat>),
}

pub(crate) struct Branch {
    /// `None` for `v-else`.
    pub test: Option<Expr>,
    pub element: Arc<Element>,
}

pub(crate) struct Repeat {
    pub list: Expr,
    pub key: Expr,
    pub element: Arc<Element>,
}

pub(crate) struct Element {
    pub tag: String,
    /// Classes from `class`.
    pub classes: Vec<String>,
    /// Classes from `:class`.
    pub bound_class: Option<Expr>,
    pub style: ElementStyle,
    pub kind: Kind,
}

/// How an element finds the rules that apply to it.
pub(crate) enum ElementStyle {
    /// Known from the file alone.
    Fixed(Matched),
    /// Depends on a `:class`, its own or one further out.
    Bound,
}

pub(crate) enum Kind {
    Column(Vec<Node>),
    Row(Vec<Node>),
    Inline(Vec<Piece>),
    Text(Arc<TextRun>),
    Component(Arc<Component>, Vec<AttrValue>),
}

/// A part of an `Inline`.
pub(crate) enum Piece {
    Text(Arc<TextRun>),
    Node(Node),
}

/// Text with `{{ }}` in it.
#[derive(Default)]
pub(crate) struct TextRun(pub Vec<TextPart>);

pub(crate) enum TextPart {
    Literal(String),
    Value(Expr),
}

impl TextRun {
    pub fn is_constant(&self) -> bool {
        self.0.iter().all(|part| match part {
            TextPart::Literal(_) => true,
            TextPart::Value(expr) => expr.is_constant(),
        })
    }
}

/// An attribute of one element, in the order its component declares them.
pub(crate) struct AttrValue {
    pub name: String,
    pub kind: AttrKind,
    pub default: Value,
    pub source: AttrSource,
}

pub(crate) enum AttrSource {
    Fixed(Value),
    Bound(Expr),
}

impl Node {
    /// The most nodes this can become, or `None` when that is up to the
    /// data.
    pub fn most(&self) -> Option<usize> {
        match self {
            Self::Element(element) => element.most(),
            Self::Choice(branches) => branches
                .iter()
                .map(|branch| branch.element.most())
                .try_fold(0, |most, branch| Some(most.max(branch?))),
            Self::Repeat(_) => None,
        }
    }
}

impl Element {
    /// Nodes this element is itself, its children not counted.
    pub fn own_nodes(&self) -> usize {
        match &self.kind {
            Kind::Component(component, _) => component.nodes,
            Kind::Inline(pieces) => {
                // Inside text a choice or a loop needs a box of its own.
                1 + pieces
                    .iter()
                    .filter(|piece| matches!(piece, Piece::Node(Node::Choice(_) | Node::Repeat(_))))
                    .count()
            }
            Kind::Column(_) | Kind::Row(_) | Kind::Text(_) => 1,
        }
    }

    /// The nodes inside.
    pub fn children(&self) -> Vec<&Node> {
        match &self.kind {
            Kind::Column(nodes) | Kind::Row(nodes) => nodes.iter().collect(),
            Kind::Inline(pieces) => pieces
                .iter()
                .filter_map(|piece| match piece {
                    Piece::Node(node) => Some(node),
                    Piece::Text(_) => None,
                })
                .collect(),
            Kind::Text(_) | Kind::Component(..) => Vec::new(),
        }
    }

    pub fn most(&self) -> Option<usize> {
        self.children()
            .into_iter()
            .try_fold(self.own_nodes(), |sum, child| Some(sum + child.most()?))
    }
}
