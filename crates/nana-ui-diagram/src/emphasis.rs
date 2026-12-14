//! Elements a caller draws attention to: a set of node ids and a set of edge
//! ids, the same for every diagram type.
//!
//! Emphasis is a layout input, not a style: the family decides what an
//! emphasised node or edge looks like, always in theme roles (see
//! [`crate::style::Paint::emphasized`] and [`crate::style::emphasized_line`]),
//! so the result follows the installed palette like the rest of the drawing.
//! A family that does not read emphasis yet draws as if the set were empty.
//! Which families read it is listed in `docs/reference/diagram-engine.md`.

use std::collections::BTreeSet;

/// Node ids and edge ids to emphasise. Ids the diagram does not have are
/// ignored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Emphasis {
    nodes: BTreeSet<String>,
    edges: BTreeSet<String>,
}

impl Emphasis {
    /// Nothing emphasised.
    pub const NONE: Self = Self {
        nodes: BTreeSet::new(),
        edges: BTreeSet::new(),
    };

    pub fn new() -> Self {
        Self::default()
    }

    /// Emphasise the node `id`.
    pub fn node(mut self, id: impl Into<String>) -> Self {
        self.nodes.insert(id.into());
        self
    }

    /// Emphasise the edge `id`.
    pub fn edge(mut self, id: impl Into<String>) -> Self {
        self.edges.insert(id.into());
        self
    }

    pub fn insert_node(&mut self, id: impl Into<String>) {
        self.nodes.insert(id.into());
    }

    pub fn insert_edge(&mut self, id: impl Into<String>) {
        self.edges.insert(id.into());
    }

    pub fn has_node(&self, id: &str) -> bool {
        self.nodes.contains(id)
    }

    /// Whether the edge `id` is emphasised. An edge without an id never is.
    pub fn has_edge(&self, id: Option<&str>) -> bool {
        id.is_some_and(|id| self.edges.contains(id))
    }

    pub fn nodes(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().map(String::as_str)
    }

    pub fn edges(&self) -> impl Iterator<Item = &str> {
        self.edges.iter().map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.edges.is_empty()
    }
}
