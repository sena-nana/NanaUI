//! Generic find and replace toolbar.
//!
//! The bar owns only editing chrome and emits [`FindReplaceEvent`] requests.
//! The host remains responsible for searching documents and applying edits.
//! Query and replacement fields are retained `TextInput` children, so IME,
//! selection and accessibility follow the regular input path.

use std::sync::Arc;

use nana_ui_core::{ButtonKind, ControlSize, DisplaySpec, FlexDirection, LengthSpec};

use nana_ui_runtime::__framework::{cx_commit_mutations, view_components::project_common};
use nana_ui_runtime::scene_contract::TypeBehavior;
use nana_ui_runtime::{
    AccessibilityLive, AccessibilityRole, AccessibilityState, Activate, AppContext, Button,
    ComponentView, DocumentId, Entity, FrameworkError, InteractionState, MutationQueue, NodeKind,
    NodeStyle, StableNodeId, Stack, Text, TextChanged, TextInput, UiWorld,
};

/// Requests emitted by [`FindReplaceBar`].
///
/// Search and replacement are host-owned operations. The component emits the
/// current draft for text changes and an intent for each toolbar action; it
/// never reads or mutates a document itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindReplaceEvent {
    QueryChanged(String),
    ReplacementChanged(String),
    Previous,
    Next,
    Replace,
    ReplaceAll,
    Expanded(bool),
}

/// Find-only / find-and-replace toolbar.
///
/// `read_only` keeps navigation available while disabling replacement input
/// and actions. `expanded` controls whether the replacement row is visible.
/// Call [`FindReplaceBar::assemble`] after creation when using a
/// detached component or after manually binding one into an existing node.
#[derive(Debug, Clone, PartialEq, Default)]
struct RetainedChildren {
    toggle: Option<StableNodeId>,
    panel: Option<StableNodeId>,
    query_row: Option<StableNodeId>,
    replacement_row: Option<StableNodeId>,
    query_input: Option<StableNodeId>,
    replacement_input: Option<StableNodeId>,
    feedback: Option<StableNodeId>,
    previous: Option<StableNodeId>,
    next: Option<StableNodeId>,
    replace: Option<StableNodeId>,
    replace_all: Option<StableNodeId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FindReplaceBar {
    pub query: String,
    pub replacement: String,
    pub expanded: bool,
    pub read_only: bool,
    pub disabled: bool,
    pub feedback: Arc<str>,
    /// `None` says the framework's (`find.query`).
    pub query_placeholder: Option<Arc<str>>,
    /// `None` says the framework's (`find.replacement`).
    pub replacement_placeholder: Option<Arc<str>>,
    /// The toolbar's accessible name; `None` says the framework's
    /// (`find.title`).
    pub label: Option<Arc<str>>,
    pub style: NodeStyle,
    retained: RetainedChildren,
}

impl FindReplaceBar {
    pub fn new() -> Self {
        let mut style = NodeStyle::default();
        let layout = Arc::make_mut(&mut style.layout);
        layout.display = Some(DisplaySpec::Flex);
        layout.direction = Some(FlexDirection::Column);
        layout.gap = Some(LengthSpec::Px(nana_ui_core::space::XS));
        layout.width = Some(LengthSpec::Fill);
        layout.min_width = Some(LengthSpec::Px(0.0));
        Self {
            query: String::new(),
            replacement: String::new(),
            expanded: false,
            read_only: false,
            disabled: false,
            feedback: Arc::from(""),
            query_placeholder: None,
            replacement_placeholder: None,
            label: None,
            style,
            retained: RetainedChildren::default(),
        }
    }

    pub fn query(mut self, query: impl Into<String>) -> Self {
        self.query = query.into();
        self
    }

    pub fn replacement(mut self, replacement: impl Into<String>) -> Self {
        self.replacement = replacement.into();
        self
    }

    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn feedback(mut self, feedback: impl Into<Arc<str>>) -> Self {
        self.feedback = feedback.into();
        self
    }

    pub fn query_placeholder(mut self, placeholder: impl Into<Arc<str>>) -> Self {
        self.query_placeholder = Some(placeholder.into());
        self
    }

    pub fn replacement_placeholder(mut self, placeholder: impl Into<Arc<str>>) -> Self {
        self.replacement_placeholder = Some(placeholder.into());
        self
    }

    pub fn label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    pub fn toggle_id(&self) -> Option<StableNodeId> {
        self.retained.toggle
    }

    pub fn query_input_id(&self) -> Option<StableNodeId> {
        self.retained.query_input
    }

    fn toggle_label(&self, strings: &nana_ui_core::FrameworkStrings) -> Arc<str> {
        Arc::clone(if self.expanded {
            &strings.find_collapse
        } else if self.read_only {
            &strings.find_query
        } else {
            &strings.find_title
        })
    }

    /// Idempotently build the bar's retained children and synchronize them.
    pub fn assemble(
        cx: &mut AppContext,
        bar: Entity<FindReplaceBar>,
    ) -> Result<bool, FrameworkError> {
        let document = cx
            .world()
            .node(bar.stable_id())
            .ok_or(FrameworkError::MissingView(bar.stable_id()))?
            .document;
        let snapshot = cx.read(bar, Clone::clone)?;
        let created = snapshot.retained.toggle.is_none();
        let strings = cx.world().framework_strings();
        let toggle_label = snapshot.toggle_label(strings);
        let query_placeholder = snapshot
            .query_placeholder
            .clone()
            .unwrap_or_else(|| Arc::clone(&strings.find_query));
        let replacement_placeholder = snapshot
            .replacement_placeholder
            .clone()
            .unwrap_or_else(|| Arc::clone(&strings.find_replacement));
        let [previous_label, next_label, replace_label, replace_all_label] = [
            &strings.find_previous,
            &strings.find_next,
            &strings.find_replace,
            &strings.find_replace_all,
        ]
        .map(Arc::clone);

        let (toggle, toggle_created) =
            ensure_child(cx, document, snapshot.retained.toggle, || {
                Button::new(toggle_label.as_ref())
                    .kind(ButtonKind::Text)
                    .size(ControlSize::Small)
                    .disabled(snapshot.disabled)
            })?;
        let (panel, panel_created) = ensure_child(cx, document, snapshot.retained.panel, || {
            let mut style = NodeStyle::default();
            let layout = Arc::make_mut(&mut style.layout);
            layout.direction = Some(FlexDirection::Column);
            layout.gap = Some(LengthSpec::Px(nana_ui_core::space::XS));
            layout.width = Some(LengthSpec::Fill);
            layout.min_width = Some(LengthSpec::Px(0.0));
            Stack::from_layout(style.layout.as_ref().clone())
        })?;
        let (query_row, query_row_created) =
            ensure_child(cx, document, snapshot.retained.query_row, || {
                Stack::bar(4.0)
            })?;
        let (replacement_row, replacement_row_created) =
            ensure_child(cx, document, snapshot.retained.replacement_row, || {
                Stack::bar(4.0)
            })?;
        let (query, query_created) =
            ensure_child(cx, document, snapshot.retained.query_input, || {
                search_input(&snapshot.query, &query_placeholder)
                    .label(Arc::clone(&query_placeholder))
            })?;
        let (replacement, replacement_created) =
            ensure_child(cx, document, snapshot.retained.replacement_input, || {
                search_input(&snapshot.replacement, &replacement_placeholder)
                    .label(Arc::clone(&replacement_placeholder))
            })?;
        let (feedback, feedback_created) =
            ensure_child(cx, document, snapshot.retained.feedback, || {
                Text::new(snapshot.feedback.as_ref())
            })?;
        let (previous, previous_created) =
            ensure_button(cx, document, snapshot.retained.previous, &previous_label)?;
        let (next, next_created) =
            ensure_button(cx, document, snapshot.retained.next, &next_label)?;
        let (replace, replace_created) =
            ensure_button(cx, document, snapshot.retained.replace, &replace_label)?;
        let (replace_all, replace_all_created) = ensure_button(
            cx,
            document,
            snapshot.retained.replace_all,
            &replace_all_label,
        )?;

        if query_created {
            cx.observe(query, bar, |bar, event: &TextChanged, cx| {
                let value = event.value.to_string();
                bar.query = value.clone();
                cx.emit(FindReplaceEvent::QueryChanged(value));
            })?;
        }
        if replacement_created {
            cx.observe(replacement, bar, |bar, event: &TextChanged, cx| {
                let value = event.value.to_string();
                bar.replacement = value.clone();
                cx.emit(FindReplaceEvent::ReplacementChanged(value));
            })?;
        }
        if toggle_created {
            cx.observe(toggle, bar, |bar, _: &Activate, cx| {
                if bar.disabled {
                    return;
                }
                bar.expanded = !bar.expanded;
                if let Some(panel) = bar.retained.panel {
                    let parent = cx.entity().stable_id();
                    if bar.expanded {
                        cx.mutations().insert(parent, panel, None);
                    } else {
                        cx.mutations().park_subtree(panel);
                    }
                }
                cx.reassemble();
                cx.emit(FindReplaceEvent::Expanded(bar.expanded));
            })?;
        }
        if previous_created {
            cx.observe(previous, bar, |bar, _: &Activate, cx| {
                if !bar.disabled {
                    cx.emit(FindReplaceEvent::Previous);
                }
            })?;
        }
        if next_created {
            cx.observe(next, bar, |bar, _: &Activate, cx| {
                if !bar.disabled {
                    cx.emit(FindReplaceEvent::Next);
                }
            })?;
        }
        if replace_created {
            cx.observe(replace, bar, |bar, _: &Activate, cx| {
                if !bar.disabled && !bar.read_only {
                    cx.emit(FindReplaceEvent::Replace);
                }
            })?;
        }
        if replace_all_created {
            cx.observe(replace_all, bar, |bar, _: &Activate, cx| {
                if !bar.disabled && !bar.read_only {
                    cx.emit(FindReplaceEvent::ReplaceAll);
                }
            })?;
        }

        cx.update_component(toggle, |button, _| {
            *button = Button::new(toggle_label.as_ref())
                .kind(ButtonKind::Text)
                .size(ControlSize::Small)
                .disabled(snapshot.disabled);
        })?;
        cx.update_component(query, |input, _| {
            if input.state.value.as_ref() != snapshot.query.as_str() {
                input.state.replace_value(snapshot.query.clone());
            }
            input.placeholder = Arc::clone(&query_placeholder);
            input.disabled = snapshot.disabled;
            input.read_only = false;
        })?;
        cx.update_component(replacement, |input, _| {
            if input.state.value.as_ref() != snapshot.replacement.as_str() {
                input.state.replace_value(snapshot.replacement.clone());
            }
            input.placeholder = Arc::clone(&replacement_placeholder);
            input.disabled = snapshot.disabled || snapshot.read_only;
            input.read_only = snapshot.read_only;
        })?;
        for (button, label, disabled) in [
            (previous, &previous_label, snapshot.disabled),
            (next, &next_label, snapshot.disabled),
            (
                replace,
                &replace_label,
                snapshot.disabled || snapshot.read_only,
            ),
            (
                replace_all,
                &replace_all_label,
                snapshot.disabled || snapshot.read_only,
            ),
        ] {
            cx.update_component(button, |button, _| {
                *button = Button::new(label.as_ref())
                    .kind(ButtonKind::Subtle)
                    .size(ControlSize::Small)
                    .disabled(disabled);
            })?;
        }
        cx.update_component(feedback, |text, _| {
            *text = Text::new(snapshot.feedback.as_ref());
        })?;

        cx.update_component(bar, |bar, _| {
            bar.retained = RetainedChildren {
                toggle: Some(toggle.stable_id()),
                panel: Some(panel.stable_id()),
                query_row: Some(query_row.stable_id()),
                replacement_row: Some(replacement_row.stable_id()),
                query_input: Some(query.stable_id()),
                replacement_input: Some(replacement.stable_id()),
                feedback: Some(feedback.stable_id()),
                previous: Some(previous.stable_id()),
                next: Some(next.stable_id()),
                replace: Some(replace.stable_id()),
                replace_all: Some(replace_all.stable_id()),
            };
        })?;

        append_children(
            cx,
            bar.stable_id(),
            &[toggle.stable_id(), panel.stable_id()],
        )?;
        append_children(
            cx,
            panel.stable_id(),
            &[
                query_row.stable_id(),
                replacement_row.stable_id(),
                feedback.stable_id(),
            ],
        )?;
        append_children(
            cx,
            query_row.stable_id(),
            &[query.stable_id(), previous.stable_id(), next.stable_id()],
        )?;
        append_children(
            cx,
            replacement_row.stable_id(),
            &[
                replacement.stable_id(),
                replace.stable_id(),
                replace_all.stable_id(),
            ],
        )?;
        let mut visibility = MutationQueue::new();
        if snapshot.expanded {
            visibility.insert(bar.stable_id(), panel.stable_id(), None);
        } else {
            visibility.park_subtree(panel.stable_id());
        }
        if feedback_created {
            // The result count changes while the focus is in the query field.
            visibility.set_live(feedback.stable_id(), Some(AccessibilityLive::Polite));
        }
        cx_commit_mutations(cx, visibility)?;
        Ok(created
            || toggle_created
            || panel_created
            || query_row_created
            || replacement_row_created
            || query_created
            || replacement_created
            || feedback_created
            || previous_created
            || next_created
            || replace_created
            || replace_all_created)
    }
}

impl Default for FindReplaceBar {
    fn default() -> Self {
        Self::new()
    }
}

/// Short alias for consumers that expose this control as a text search bar.
pub type TextSearchBar = FindReplaceBar;

impl ComponentView for FindReplaceBar {
    const TYPE_ID: Option<&'static str> = Some("nana.find-replace-bar");

    const BEHAVIOR: TypeBehavior<Self> = TypeBehavior {
        assembler: Some(FindReplaceBar::assemble),
        ..TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn reconcile(&mut self, mut next: Self) {
        next.retained = self.retained.clone();
        *self = next;
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "find-replace-bar".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &self.style,
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Toolbar,
                label: Some(
                    self.label
                        .clone()
                        .unwrap_or_else(|| Arc::clone(&world.framework_strings().find_title)),
                ),
                disabled: self.disabled,
                ..AccessibilityState::default()
            },
        );
    }
}

fn ensure_child<C: ComponentView>(
    cx: &mut AppContext,
    document: DocumentId,
    existing: Option<StableNodeId>,
    build: impl FnOnce() -> C,
) -> Result<(Entity<C>, bool), FrameworkError> {
    match existing.filter(|id| cx.world().contains(*id)) {
        Some(id) => Ok((Entity::from_stable_id(id), false)),
        None => Ok((cx.create_detached_component(document, build())?, true)),
    }
}

fn ensure_button(
    cx: &mut AppContext,
    document: DocumentId,
    existing: Option<StableNodeId>,
    label: &str,
) -> Result<(Entity<Button>, bool), FrameworkError> {
    ensure_child(cx, document, existing, || {
        Button::new(label)
            .kind(ButtonKind::Subtle)
            .size(ControlSize::Small)
    })
}

fn append_children(
    cx: &mut AppContext,
    parent: StableNodeId,
    children: &[StableNodeId],
) -> Result<(), FrameworkError> {
    if cx
        .world()
        .node(parent)
        .is_some_and(|node| node.children.as_slice() == children)
    {
        return Ok(());
    }
    let mut mutations = MutationQueue::new();
    for &child in children {
        mutations.insert(parent, child, None);
    }
    cx_commit_mutations(cx, mutations)?;
    Ok(())
}

fn search_input(value: &str, placeholder: &str) -> TextInput {
    let mut input = TextInput::new(value.to_owned()).placeholder(placeholder.to_owned());
    let layout = Arc::make_mut(&mut input.style.layout);
    layout.flex_grow = Some(1.0);
    layout.flex_shrink = Some(1.0);
    layout.min_width = Some(LengthSpec::Px(0.0));
    input
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_runtime::DocumentId;

    #[test]
    fn defaults_to_collapsed_find_only_chrome() {
        let bar = FindReplaceBar::new();
        assert!(!bar.expanded);
        assert!(!bar.read_only);
        assert_eq!(bar.query_placeholder, None, "the framework's, until set");
    }

    #[test]
    fn assembly_retains_children_and_read_only_gates_replacement() {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let bar = context
            .create_component(document, FindReplaceBar::new().read_only(true))
            .unwrap();
        assert!(FindReplaceBar::assemble(&mut context, bar).unwrap());
        let snapshot = context.read(bar, Clone::clone).unwrap();
        assert!(snapshot.retained.panel.is_some());
        assert!(snapshot.retained.replacement_input.is_some());
        assert!(!FindReplaceBar::assemble(&mut context, bar).unwrap());
        let replacement =
            Entity::<TextInput>::from_stable_id(snapshot.retained.replacement_input.unwrap());
        assert!(context.read(replacement, |input| input.disabled).unwrap());
    }

    /// The toggle stays as wide as its label at the start of the bar, whether
    /// the panel under it is open or not; the panel takes the whole width.
    #[test]
    fn the_toggle_keeps_its_own_width_in_a_wide_bar() {
        for expanded in [false, true] {
            let mut context = AppContext::new();
            let document = DocumentId::new(1).unwrap();
            let bar = context
                .create_component(document, FindReplaceBar::new().expanded(expanded))
                .unwrap();
            FindReplaceBar::assemble(&mut context, bar).unwrap();
            context
                .layout_document(document, nana_ui_runtime::LayoutViewport::new(600.0, 300.0))
                .unwrap();
            let retained = context.read(bar, |bar| bar.retained.clone()).unwrap();
            let world = context.world();
            let toggle = world.layout_box(retained.toggle.unwrap()).unwrap();
            assert_eq!(toggle.x, 0.0, "{toggle:?}");
            assert!(toggle.width < 300.0, "{toggle:?}");
            if expanded {
                let panel = world.layout_box(retained.panel.unwrap()).unwrap();
                assert_eq!(panel.width, 600.0);
            }
        }
    }

    #[test]
    fn replacing_a_semantic_snapshot_keeps_retained_children() {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let bar = context
            .create_component(document, FindReplaceBar::new())
            .unwrap();
        FindReplaceBar::assemble(&mut context, bar).unwrap();
        let before = context.read(bar, Clone::clone).unwrap().retained;

        let next = FindReplaceBar::new().query("next");
        context.set_component(bar, next).unwrap();
        let after = context.read(bar, Clone::clone).unwrap().retained;
        assert_eq!(after, before);
    }

    #[test]
    fn partial_child_recreation_rewires_only_the_new_observer() {
        use std::sync::{Arc, Mutex};

        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let bar = context
            .create_component(document, FindReplaceBar::new())
            .unwrap();
        FindReplaceBar::assemble(&mut context, bar).unwrap();
        let events = Arc::new(Mutex::new(Vec::<FindReplaceEvent>::new()));
        let observed = Arc::clone(&events);
        context
            .on(bar, move |_, event: &FindReplaceEvent, _| {
                observed.lock().unwrap().push(event.clone());
            })
            .unwrap();

        let old_query = context
            .read(bar, |bar| bar.retained.query_input)
            .unwrap()
            .unwrap();
        let mut despawn = MutationQueue::new();
        despawn.despawn_subtree(old_query);
        cx_commit_mutations(&mut context, despawn).unwrap();
        FindReplaceBar::assemble(&mut context, bar).unwrap();
        let new_query = context
            .read(bar, |bar| bar.retained.query_input)
            .unwrap()
            .unwrap();
        assert_ne!(old_query, new_query);

        let query = Entity::<TextInput>::from_stable_id(new_query);
        context
            .update_component(query, |input, cx| {
                input.state.replace_value("new");
                cx.emit(TextChanged {
                    value: input.state.value.clone(),
                    selection: input.state.selection,
                });
            })
            .unwrap();
        assert_eq!(context.read(bar, |bar| bar.query.clone()).unwrap(), "new");
        assert_eq!(
            events.lock().unwrap().as_slice(),
            [FindReplaceEvent::QueryChanged("new".to_owned())]
        );
    }

    #[test]
    fn repeated_assembly_does_not_duplicate_observers() {
        use std::sync::{Arc, Mutex};

        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let bar = context
            .create_component(document, FindReplaceBar::new())
            .unwrap();
        FindReplaceBar::assemble(&mut context, bar).unwrap();
        let events = Arc::new(Mutex::new(Vec::<FindReplaceEvent>::new()));
        let observed = Arc::clone(&events);
        context
            .on(bar, move |_, event: &FindReplaceEvent, _| {
                observed.lock().unwrap().push(event.clone());
            })
            .unwrap();
        FindReplaceBar::assemble(&mut context, bar).unwrap();

        let query = Entity::<TextInput>::from_stable_id(
            context
                .read(bar, |bar| bar.retained.query_input)
                .unwrap()
                .unwrap(),
        );
        context
            .update_component(query, |input, cx| {
                input.state.replace_value("once");
                cx.emit(TextChanged {
                    value: input.state.value.clone(),
                    selection: input.state.selection,
                });
            })
            .unwrap();
        assert_eq!(
            events.lock().unwrap().as_slice(),
            [FindReplaceEvent::QueryChanged("once".to_owned())]
        );
    }
}
