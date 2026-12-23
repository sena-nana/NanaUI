//! A checked template: what a file becomes once nothing in it can fail.

use std::sync::Arc;

use serde_json::Value;

use crate::allow::{AttrKind, Component};
use crate::expr::Expr;
use crate::limits::{BINDINGS_PER_NODE, MAX_TEXT_BYTES};
use crate::style::{ClassId, Matched};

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
    /// Classes from `class`, sorted.
    pub classes: Vec<ClassId>,
    /// Classes from `:class`.
    pub bound_class: Option<Expr>,
    pub style: ElementStyle,
    pub events: Vec<EventBinding>,
    pub model: Option<ModelBinding>,
    pub kind: Kind,
}

/// `@on="name(args)"`.
pub(crate) struct EventBinding {
    pub on: String,
    pub name: String,
    pub args: Vec<Expr>,
    /// Stands for the whole attribute in warnings.
    pub site: usize,
}

/// `v-model="state.key"`.
pub(crate) struct ModelBinding {
    pub key: String,
    /// The type of the attribute it binds.
    pub kind: AttrKind,
    pub site: usize,
}

/// How an element finds the rules that apply to it.
pub(crate) enum ElementStyle {
    /// Known from the file alone.
    Fixed(Matched),
    /// Depends on a `:class`, its own or one further out.
    /// Trying them costs as much as `cost` bindings.
    Bound { cost: usize },
}

pub(crate) enum Kind {
    Column(Vec<Node>),
    Row(Vec<Node>),
    Inline(Vec<Piece>),
    /// Scrolls up and down.
    Scroll(Vec<Node>),
    /// `VirtualList`: the loop inside it, and how high each row is.
    Virtual(Arc<Repeat>, f32),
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

/// What something takes of an instance's limits.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cost {
    pub nodes: usize,
    pub bindings: usize,
    /// Bytes shown.
    pub text: usize,
}

impl Cost {
    /// The limits of an instance.
    pub fn limit(nodes: usize, text: usize) -> Self {
        Self {
            nodes,
            bindings: nodes.saturating_mul(BINDINGS_PER_NODE),
            text,
        }
    }

    pub fn within(self, limit: Self) -> bool {
        self.nodes <= limit.nodes && self.bindings <= limit.bindings && self.text <= limit.text
    }

    fn bindings(bindings: usize) -> Self {
        Self {
            bindings,
            ..Self::default()
        }
    }

    /// The larger of each.
    pub fn max(self, other: Self) -> Self {
        self.zip(other, usize::max)
    }

    fn zip(self, other: Self, with: fn(usize, usize) -> usize) -> Self {
        Self {
            nodes: with(self.nodes, other.nodes),
            bindings: with(self.bindings, other.bindings),
            text: with(self.text, other.text),
        }
    }
}

impl std::ops::Sub for Cost {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        self.zip(other, usize::saturating_sub)
    }
}

impl std::ops::Add for Cost {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        self.zip(other, usize::saturating_add)
    }
}

/// The least and the most something costs, whatever the data. `None` when
/// there is no most.
pub(crate) type Span = (Cost, Option<Cost>);

fn both((least, most): Span, (more_least, more_most): Span) -> Span {
    (least + more_least, most.zip(more_most).map(|(a, b)| a + b))
}

/// What a `v-if` chain costs besides the branch shown: its conditions stay,
/// whether one holds or not.
pub(crate) fn choice_cost(branches: &[Branch]) -> Cost {
    let tests = branches.iter().filter_map(|branch| branch.test.as_ref());
    Cost::bindings(1 + tests.map(|test| test.cost).sum::<usize>())
}

impl Repeat {
    /// The loop itself, without rows.
    pub fn own_cost(&self) -> Cost {
        Cost::bindings(1 + self.list.cost)
    }

    /// Each row, without its element.
    pub fn row_cost(&self) -> Cost {
        Cost::bindings(self.key.cost)
    }
}

impl Node {
    fn span(&self) -> Span {
        match self {
            Self::Element(element) => element.span(),
            Self::Choice(branches) => {
                let own = choice_cost(branches);
                let mut least: Option<Cost> = None;
                let mut most = Some(Cost::default());
                for branch in branches.iter() {
                    let (low, high) = branch.element.span();
                    least = Some(least.map_or(low, |least| least.zip(low, usize::min)));
                    most = most.zip(high).map(|(a, b)| a.max(b));
                }
                // Without `v-else` it may show nothing.
                if branches.last().is_none_or(|last| last.test.is_some()) {
                    least = None;
                }
                both((own, Some(own)), (least.unwrap_or_default(), most))
            }
            Self::Repeat(repeat) => (repeat.own_cost(), None),
        }
    }
}

impl TextRun {
    /// Bytes written in the file.
    pub fn literal_bytes(&self) -> usize {
        self.0
            .iter()
            .map(|part| match part {
                TextPart::Literal(text) => text.len(),
                TextPart::Value(_) => 0,
            })
            .sum()
    }

    fn bindings(&self) -> usize {
        self.0
            .iter()
            .map(|part| match part {
                TextPart::Literal(_) => 0,
                TextPart::Value(expr) => expr.cost,
            })
            .sum()
    }

    fn span(&self) -> (usize, usize) {
        let least = self.literal_bytes();
        let varies = |part: &TextPart| matches!(part, TextPart::Value(_));
        let most = if self.0.iter().any(varies) {
            MAX_TEXT_BYTES
        } else {
            least
        };
        (least.min(MAX_TEXT_BYTES), most.min(MAX_TEXT_BYTES))
    }
}

impl AttrValue {
    fn text_span(&self) -> (usize, usize) {
        match (&self.kind, &self.source) {
            (AttrKind::Text, AttrSource::Fixed(value)) => {
                let bytes = value.as_str().map_or(0, str::len);
                (bytes, bytes)
            }
            (AttrKind::Text, AttrSource::Bound(_)) => (0, MAX_TEXT_BYTES),
            _ => (0, 0),
        }
    }
}

impl Element {
    /// What this element takes itself, its children and texts that depend on
    /// data not counted.
    pub fn own_cost(&self) -> Cost {
        let class = self.bound_class.as_ref().map_or(0, |class| class.cost);
        let style = match self.style {
            ElementStyle::Fixed(_) => 0,
            ElementStyle::Bound { cost } => cost,
        };
        let mut cost = Cost {
            nodes: 1,
            bindings: class + style + usize::from(self.model.is_some()),
            text: 0,
        };
        for event in &self.events {
            cost.bindings += 1 + event.args.iter().map(|arg| arg.cost).sum::<usize>();
        }
        match &self.kind {
            Kind::Component(component, attrs) => {
                cost.nodes = component.nodes;
                for attr in attrs {
                    if let AttrSource::Bound(expr) = &attr.source {
                        cost.bindings += expr.cost;
                    }
                }
            }
            Kind::Inline(pieces) => {
                for piece in pieces {
                    match piece {
                        // Inside text a choice or a loop needs a box of its
                        // own.
                        Piece::Node(Node::Choice(_) | Node::Repeat(_)) => cost.nodes += 1,
                        Piece::Node(Node::Element(_)) => {}
                        Piece::Text(run) => cost.bindings += run.bindings(),
                    }
                }
            }
            Kind::Text(run) => cost.bindings += run.bindings(),
            Kind::Virtual(repeat, _) => {
                // The part that scrolls and the list in it.
                cost.nodes += 2;
                cost.bindings += repeat.own_cost().bindings;
            }
            Kind::Column(_) | Kind::Row(_) | Kind::Scroll(_) => {}
        }
        cost
    }

    /// The nodes inside, the rows of a `VirtualList` not among them: how
    /// many it has says nothing about how many there are.
    pub fn children(&self) -> Vec<&Node> {
        match &self.kind {
            Kind::Column(nodes) | Kind::Row(nodes) | Kind::Scroll(nodes) => nodes.iter().collect(),
            Kind::Inline(pieces) => pieces
                .iter()
                .filter_map(|piece| match piece {
                    Piece::Node(node) => Some(node),
                    Piece::Text(_) => None,
                })
                .collect(),
            Kind::Text(_) | Kind::Component(..) | Kind::Virtual(..) => Vec::new(),
        }
    }

    /// The texts this element shows itself.
    pub fn runs(&self) -> Vec<&TextRun> {
        match &self.kind {
            Kind::Text(run) => vec![run],
            Kind::Inline(pieces) => pieces
                .iter()
                .filter_map(|piece| match piece {
                    Piece::Text(run) => Some(&**run),
                    Piece::Node(_) => None,
                })
                .collect(),
            Kind::Column(_)
            | Kind::Row(_)
            | Kind::Scroll(_)
            | Kind::Virtual(..)
            | Kind::Component(..) => Vec::new(),
        }
    }

    pub fn span(&self) -> Span {
        let attrs = match &self.kind {
            Kind::Component(_, attrs) => attrs.as_slice(),
            _ => &[],
        };
        let texts = self.runs().into_iter().map(TextRun::span);
        let (least, most) = texts
            .chain(attrs.iter().map(AttrValue::text_span))
            .fold((0, 0), |(a, b), (least, most)| (a + least, b + most));
        let own = |text| Cost {
            text,
            ..self.own_cost()
        };
        let grows = match &self.kind {
            Kind::Component(component, _) => component.grows.is_some(),
            Kind::Virtual(..) => true,
            _ => false,
        };
        self.children()
            .into_iter()
            .fold((own(least), (!grows).then(|| own(most))), |sum, child| {
                both(sum, child.span())
            })
    }
}
