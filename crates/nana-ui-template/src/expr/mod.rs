//! Template expressions: reading data, literals, comparison, logic and
//! arithmetic. There is no assignment and no call except of formatters the
//! host registered, so an expression cannot do anything but give a value.

mod eval;
mod parse;
mod token;

use std::sync::Arc;

use serde_json::Value;

use crate::paths::DataPath;

pub(crate) use eval::{Local, Locals, Scope, Val, evaluate, text_of};
pub(crate) use parse::{Names, STATE, parse, split_call};

/// A host function that turns values into text. `None` for arguments it
/// cannot format.
pub(crate) type Formatter = Arc<dyn Fn(&[Value]) -> Option<String> + Send + Sync>;

/// A parsed expression and what it reads.
pub(crate) struct Expr {
    pub node: Node,
    /// Reads the instance's data.
    pub reads_data: bool,
    /// Reads a `v-for` variable.
    pub reads_locals: bool,
    /// Reads the instance's local state.
    pub reads_state: bool,
    /// Which names of it, until the template has noted them.
    pub state_keys: Vec<String>,
    /// Bindings it counts as: long ones cost more to keep and to run.
    pub cost: usize,
    /// Its place in the template's table of run-time warnings.
    pub site: usize,
}

impl Expr {
    /// Stands in for an expression that was refused, so what is around it
    /// can still be checked.
    pub fn refused() -> Self {
        Self {
            node: Node::Null,
            reads_data: false,
            reads_locals: false,
            reads_state: false,
            state_keys: Vec::new(),
            cost: 1,
            site: 0,
        }
    }

    /// `state.key`, noted as the expression numbered `site`.
    pub fn state(key: &str, site: usize) -> Self {
        Self {
            node: Node::Member(Box::new(Node::State), key.to_owned()),
            reads_state: true,
            site,
            ..Self::refused()
        }
    }

    /// Gives the same value for every instance.
    pub fn is_constant(&self) -> bool {
        !self.reads_data && !self.reads_locals && !self.reads_state
    }
}

pub(crate) enum Node {
    Null,
    Bool(bool),
    Number(f64),
    Text(Arc<str>),
    /// A top-level name of the data.
    Data(String),
    /// The instance's local state.
    State,
    /// The item of the `v-for` this many frames from the outermost.
    Item(usize),
    /// Its index.
    Index(usize),
    Member(Box<Node>, String),
    At(Box<Node>, Box<Node>),
    Not(Box<Node>),
    Negate(Box<Node>),
    Binary(Binary, Box<Node>, Box<Node>),
    Conditional(Box<Node>, Box<Node>, Box<Node>),
    Format(Formatter, Vec<Node>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Binary {
    Or,
    And,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Add,
    Subtract,
    Multiply,
    Divide,
}

impl Node {
    fn children(&self) -> Vec<&Node> {
        match self {
            Self::Null
            | Self::Bool(_)
            | Self::Number(_)
            | Self::Text(_)
            | Self::Data(_)
            | Self::State
            | Self::Item(_)
            | Self::Index(_) => Vec::new(),
            Self::Member(of, _) | Self::Not(of) | Self::Negate(of) => vec![of],
            Self::At(left, right) | Self::Binary(_, left, right) => vec![left, right],
            Self::Conditional(test, then, otherwise) => vec![test, then, otherwise],
            Self::Format(_, arguments) => arguments.iter().collect(),
        }
    }

    /// The data path this node names, when it is nothing but one:
    /// `asset.fields["a"]`.
    pub fn data_path(&self) -> Option<DataPath> {
        match self {
            Self::Data(name) => Some(DataPath::new(vec![name.clone()])),
            Self::Member(of, name) => Some(of.data_path()?.join(name)),
            Self::At(of, index) => match &**index {
                Self::Text(name) => Some(of.data_path()?.join(name)),
                _ => None,
            },
            _ => None,
        }
    }

    /// Add the data paths this node reads. A `v-for` variable adds none: the
    /// list it walks is already read whole by the `v-for` itself.
    pub fn collect_paths(&self, paths: &mut Vec<DataPath>) {
        // `list.length` needs the list, not a field of it.
        if let Self::Member(of, name) = self
            && name == "length"
        {
            return of.collect_paths(paths);
        }
        if let Some(path) = self.data_path() {
            paths.push(path);
            return;
        }
        for child in self.children() {
            child.collect_paths(paths);
        }
    }
}
