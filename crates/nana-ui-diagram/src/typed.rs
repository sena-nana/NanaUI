//! Diagrams built from typed models instead of Mermaid source.
//!
//! A program that already holds its graph as data (states and transitions,
//! say) builds the model here rather than writing Mermaid text and having it
//! parsed back: ids and labels are taken literally, nothing in a label is
//! markup, and a broken reference is an error at the call that made it.
//! Each model's `build` checks it against [`Limits`] and returns the same
//! [`Parsed`] [`crate::parse`] would, so layout, emphasis
//! ([`crate::Emphasis`]), summaries and the runtime's diagram view treat
//! both alike. One model per diagram type, added as a family needs one.

use std::collections::HashSet;

use crate::families::{self, state};
use crate::source::Config;
use crate::text::Label;
use crate::{DiagramError, DiagramKind, LimitKind, Limits, Meta, Parsed};

pub use crate::layout::Direction;

/// What a state is drawn as.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum StateKind {
    /// A rounded box with its label.
    #[default]
    Normal,
    /// A filled dot where the machine starts.
    Start,
    /// A dot in a ring where it ends.
    End,
    /// A diamond: one of several transitions is taken.
    Choice,
    /// A bar that splits into concurrent paths.
    Fork,
    /// A bar where concurrent paths meet.
    Join,
}

/// One state. Its `id` names it to transitions and to [`crate::Emphasis`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StateNode {
    pub id: String,
    /// Shown instead of the id. Ignored by the marks (start, end, choice,
    /// fork, join), which have no text.
    pub label: Option<String>,
    pub kind: StateKind,
}

impl StateNode {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: None,
            kind: StateKind::Normal,
        }
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn kind(mut self, kind: StateKind) -> Self {
        self.kind = kind;
        self
    }
}

/// One transition between two states, by their ids.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StateTransition {
    /// Names the transition to [`crate::Emphasis`]; ids are unique when set.
    pub id: Option<String>,
    pub from: String,
    pub to: String,
    /// Drawn on a chip along the line.
    pub label: Option<String>,
}

impl StateTransition {
    pub fn new(from: impl Into<String>, to: impl Into<String>) -> Self {
        Self {
            id: None,
            from: from.into(),
            to: to.into(),
            label: None,
        }
    }

    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

/// A state diagram: states in the order given, transitions between them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct StateDiagram {
    pub direction: Direction,
    pub states: Vec<StateNode>,
    pub transitions: Vec<StateTransition>,
}

impl StateDiagram {
    pub fn new(direction: Direction) -> Self {
        Self {
            direction,
            ..Self::default()
        }
    }

    pub fn state(mut self, state: StateNode) -> Self {
        self.states.push(state);
        self
    }

    pub fn transition(mut self, transition: StateTransition) -> Self {
        self.transitions.push(transition);
        self
    }

    /// Check the model and make it ready for [`crate::layout`].
    ///
    /// State ids must be unique, as must the transition ids that are set,
    /// and every transition must name states the diagram has.
    pub fn build(&self, limits: &Limits) -> Result<Parsed, DiagramError> {
        limits.check_count(self.states.len(), limits.nodes, LimitKind::Nodes)?;
        limits.check_count(self.transitions.len(), limits.edges, LimitKind::Edges)?;
        let mut index = std::collections::HashMap::with_capacity(self.states.len());
        let mut states = Vec::with_capacity(self.states.len());
        for (i, node) in self.states.iter().enumerate() {
            limits.check_label(&node.id)?;
            if index.insert(node.id.as_str(), i).is_some() {
                return Err(DiagramError::DuplicateId {
                    id: node.id.clone(),
                });
            }
            let label = node
                .label
                .as_deref()
                .map(|label| literal(label, limits))
                .transpose()?;
            states.push(state::State {
                id: node.id.clone(),
                label,
                descriptions: Vec::new(),
                kind: match node.kind {
                    StateKind::Normal => state::Kind::Normal,
                    StateKind::Start => state::Kind::Start,
                    StateKind::End => state::Kind::End,
                    StateKind::Choice => state::Kind::Choice,
                    StateKind::Fork => state::Kind::Fork,
                    StateKind::Join => state::Kind::Join,
                },
                scope: state::Scope::default(),
                composite: None,
                classes: Vec::new(),
                style: Default::default(),
            });
        }
        let mut edge_ids = HashSet::new();
        let mut transitions = Vec::with_capacity(self.transitions.len());
        for t in &self.transitions {
            if let Some(id) = &t.id {
                limits.check_label(id)?;
                if !edge_ids.insert(id.as_str()) {
                    return Err(DiagramError::DuplicateId { id: id.clone() });
                }
            }
            let end = |id: &str| {
                index
                    .get(id)
                    .copied()
                    .ok_or_else(|| DiagramError::UnknownId { id: id.to_string() })
            };
            transitions.push(state::Transition {
                id: t.id.clone(),
                from: end(&t.from)?,
                to: end(&t.to)?,
                label: t
                    .label
                    .as_deref()
                    .map(|label| literal(label, limits))
                    .transpose()?,
            });
        }
        Ok(Parsed {
            kind: DiagramKind::State,
            meta: Meta::default(),
            warnings: Vec::new(),
            config: Config::default(),
            model: families::Model::State(state::Model {
                direction: self.direction,
                states,
                composites: Vec::new(),
                transitions,
                notes: Vec::new(),
            }),
        })
    }
}

fn literal(text: &str, limits: &Limits) -> Result<Label, DiagramError> {
    limits.check_label(text)?;
    Ok(Label::literal(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DiagramMetrics, Emphasis, FixedMeasure, Item, layout_with};

    fn sample() -> StateDiagram {
        StateDiagram::new(Direction::LR)
            .state(StateNode::new("start").kind(StateKind::Start))
            .state(StateNode::new("idle").label("Idle <b>&amp;</b>"))
            .state(StateNode::new("busy").label("Busy"))
            .transition(StateTransition::new("start", "idle"))
            .transition(StateTransition::new("idle", "busy").id("go").label("5 s"))
            .transition(StateTransition::new("busy", "idle").id("back"))
    }

    #[test]
    fn a_typed_model_builds_what_the_parser_would() {
        let parsed = sample().build(&Limits::DEFAULT).unwrap();
        assert_eq!(parsed.kind, DiagramKind::State);
        let summary = parsed.summary();
        assert_eq!((summary.nodes, summary.edges, summary.groups), (3, 3, 0));
    }

    #[test]
    fn labels_are_literal_text() {
        let parsed = sample().build(&Limits::DEFAULT).unwrap();
        let scene = crate::layout(
            &parsed,
            &FixedMeasure,
            &DiagramMetrics::DEFAULT,
            &Limits::DEFAULT,
        )
        .unwrap();
        let texts: String = scene
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Text { text, .. } => Some(text.as_ref()),
                _ => None,
            })
            .collect();
        assert!(texts.contains("<b>&amp;</b>"), "{texts}");
    }

    #[test]
    fn broken_models_are_errors() {
        let limits = Limits::DEFAULT;
        let dangling = sample().transition(StateTransition::new("idle", "gone"));
        assert_eq!(
            dangling.build(&limits).unwrap_err(),
            DiagramError::UnknownId { id: "gone".into() }
        );
        let twice = sample().state(StateNode::new("idle"));
        assert_eq!(
            twice.build(&limits).unwrap_err(),
            DiagramError::DuplicateId { id: "idle".into() }
        );
        let twice = sample().transition(StateTransition::new("busy", "idle").id("go"));
        assert_eq!(
            twice.build(&limits).unwrap_err(),
            DiagramError::DuplicateId { id: "go".into() }
        );
        let small = Limits {
            nodes: 2,
            ..Limits::DEFAULT
        };
        assert_eq!(
            sample().build(&small).unwrap_err(),
            DiagramError::TooLarge(LimitKind::Nodes)
        );
    }

    #[test]
    fn emphasis_changes_only_the_named_elements() {
        let parsed = sample().build(&Limits::DEFAULT).unwrap();
        let lay = |emphasis: &Emphasis| {
            layout_with(
                &parsed,
                &FixedMeasure,
                &DiagramMetrics::DEFAULT,
                &Limits::DEFAULT,
                emphasis,
            )
            .unwrap()
        };
        let plain = lay(&Emphasis::NONE);
        let none = lay(&Emphasis::new().node("missing").edge("missing"));
        assert_eq!(plain, none, "unknown ids change nothing");
        let marked = lay(&Emphasis::new().node("busy").edge("go"));
        assert_eq!(plain.size, marked.size, "emphasis never moves anything");
        assert_eq!(plain.items.len(), marked.items.len());
        let changed = plain
            .items
            .iter()
            .zip(&marked.items)
            .filter(|(a, b)| a != b)
            .count();
        assert!(changed > 0);
        let accent = |item: &Item| match item {
            Item::Shape { stroke, .. } => {
                stroke.is_some_and(|s| s.ink == crate::style::EMPHASIS_LINE)
            }
            _ => false,
        };
        assert_eq!(plain.items.iter().filter(|i| accent(i)).count(), 0);
        // The state's outline, the edge's line and its arrowhead, its chip.
        assert!(marked.items.iter().filter(|i| accent(i)).count() >= 3);
    }
}
