//! Keyed, data-driven form surface.
//!
//! [`DynamicForm`] is the small amount of form assembly that tends to be
//! repeated by settings, extension and approval surfaces.  The descriptors
//! carry values and presentation metadata only; application state, validation
//! and actions stay in the consumer.  Fields are assembled by their stable
//! `id`, so changing a value keeps the editor (and its focus/undo history)
//! alive while inserting or removing a neighbouring field.
//!
//! A value the user is in the middle of changing is the control's: a number
//! being dragged or typed, a colour whose picker is open, and the unsubmitted
//! text of a [`DynamicFormField::commit_on_submit`] field survive a descriptor
//! update that does not agree with them. Once that ends (the commit event),
//! the descriptor is the value again, whether or not the owner took the
//! change.

use std::collections::HashMap;
use std::sync::Arc;

use nana_ui_core::{ButtonKind, DropdownEvent, FlexDirection, LengthSpec, NumberFieldSpec};

use crate::framework::AssemblyScope;
use crate::view_components::project_common;
use crate::{
    AccessibilityRole, AccessibilityState, Activate, AppContext, Button, ColorChanged, ColorField,
    ColorInput, ComponentView, DocumentId, Dropdown, DropdownOption, Entity, FocusWithinChanged,
    FrameworkError, InteractionState, MutationQueue, NodeKind, NodeStyle, ScrubChanged, ScrubField,
    ScrubInput, SettingsCard, SettingsRow, StableNodeId, Stack, Switch, Text, TextArea,
    TextChanged, TextInput, TextSubmitted, ToggleChanged, UiWorld, ValidationIntent,
    ValidationMessage, ViewContext,
};

/// Whether a value event is one of many while the user is still changing the
/// value, or the one that ends the change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DynamicFormPhase {
    /// The value while a drag lasts. An owner may show it; it is not yet the
    /// user's answer.
    Preview,
    /// The value the user settled on: a drag released, a step, a typed number.
    Commit,
}

/// A value-independent event emitted by a [`DynamicForm`] child.
///
/// The field id is the descriptor's stable key.  The form never interprets
/// the value or performs an application action; an owner listens to this event
/// and updates its own state before writing a new descriptor snapshot.
#[derive(Debug, Clone, PartialEq)]
pub enum DynamicFormEvent {
    Activate {
        field: Arc<str>,
    },
    Toggle {
        field: Arc<str>,
        checked: bool,
    },
    Select {
        field: Arc<str>,
        value: Arc<str>,
    },
    /// Every edit of a text field. A field that
    /// [commits on submit](DynamicFormField::commit_on_submit) reports
    /// [`Self::Submit`] in its place.
    Input {
        field: Arc<str>,
        value: String,
    },
    /// The text of a [`DynamicFormField::commit_on_submit`] field when Enter
    /// is pressed in it, or when focus leaves it with text not yet submitted.
    Submit {
        field: Arc<str>,
        value: String,
    },
    /// A number field's value: every step of a drag as
    /// [`DynamicFormPhase::Preview`], then one [`DynamicFormPhase::Commit`].
    /// A typed number or an arrow-key step is a commit alone.
    Number {
        field: Arc<str>,
        value: f64,
        phase: DynamicFormPhase,
    },
    /// A colour field's RGBA in `0..=1`, in the same two phases.
    Color {
        field: Arc<str>,
        value: [f32; 4],
        phase: DynamicFormPhase,
    },
}

/// Descriptor for one row of a [`DynamicForm`].
///
/// `Section` starts a titled group; following descriptors belong to that group
/// until the next section.  IDs are application-owned, but must be non-empty
/// and must not contain `/` because they are used as retained assembly keys.
#[derive(Debug, Clone, PartialEq)]
pub enum DynamicFormField {
    Section {
        id: Arc<str>,
        label: Arc<str>,
    },
    Toggle {
        id: Arc<str>,
        label: Arc<str>,
        checked: bool,
        disabled: bool,
    },
    Choice {
        id: Arc<str>,
        label: Arc<str>,
        selected: Arc<str>,
        options: Vec<DynamicFormOption>,
        disabled: bool,
        hint: Option<Arc<str>>,
    },
    Field {
        id: Arc<str>,
        label: Arc<str>,
        value: String,
        multiline: bool,
        secure: bool,
        disabled: bool,
        identity: Option<Arc<str>>,
        hint: Option<Arc<str>>,
        /// Report [`DynamicFormEvent::Submit`] when the text is submitted
        /// instead of [`DynamicFormEvent::Input`] on every edit.
        commit_on_submit: bool,
    },
    /// A number, dragged or typed in a [`ScrubField`].
    Number {
        id: Arc<str>,
        label: Arc<str>,
        value: f64,
        /// Bounds, arrow-key step and decimal places shown. The default is a
        /// whole number with no bounds.
        spec: NumberFieldSpec,
        unit: Option<Arc<str>>,
        /// Keep the value as dragged or typed instead of rounding it to the
        /// decimal places shown.
        continuous: bool,
        disabled: bool,
        hint: Option<Arc<str>>,
    },
    /// An RGBA colour in `0..=1`, picked in a [`ColorField`].
    Color {
        id: Arc<str>,
        label: Arc<str>,
        value: [f32; 4],
        disabled: bool,
        hint: Option<Arc<str>>,
    },
    /// A labelled value the user reads and cannot change.
    Readout {
        id: Arc<str>,
        label: Arc<str>,
        value: Arc<str>,
        hint: Option<Arc<str>>,
    },
    Text {
        id: Arc<str>,
        value: Arc<str>,
    },
    Error {
        id: Arc<str>,
        value: Arc<str>,
    },
    Action {
        id: Arc<str>,
        label: Arc<str>,
        enabled: bool,
        danger: bool,
    },
}

/// One option for [`DynamicFormField::Choice`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicFormOption {
    pub value: Arc<str>,
    pub label: Arc<str>,
    pub disabled: bool,
}

impl DynamicFormOption {
    pub fn new(value: impl Into<Arc<str>>, label: impl Into<Arc<str>>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            disabled: false,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl DynamicFormField {
    pub fn section(id: impl Into<Arc<str>>, label: impl Into<Arc<str>>) -> Self {
        Self::Section {
            id: id.into(),
            label: label.into(),
        }
    }

    pub fn toggle(id: impl Into<Arc<str>>, label: impl Into<Arc<str>>, checked: bool) -> Self {
        Self::Toggle {
            id: id.into(),
            label: label.into(),
            checked,
            disabled: false,
        }
    }

    pub fn choice(
        id: impl Into<Arc<str>>,
        label: impl Into<Arc<str>>,
        selected: impl Into<Arc<str>>,
        options: impl IntoIterator<Item = DynamicFormOption>,
    ) -> Self {
        Self::Choice {
            id: id.into(),
            label: label.into(),
            selected: selected.into(),
            options: options.into_iter().collect(),
            disabled: false,
            hint: None,
        }
    }

    pub fn field(
        id: impl Into<Arc<str>>,
        label: impl Into<Arc<str>>,
        value: impl Into<String>,
    ) -> Self {
        Self::Field {
            id: id.into(),
            label: label.into(),
            value: value.into(),
            multiline: false,
            secure: false,
            disabled: false,
            identity: None,
            hint: None,
            commit_on_submit: false,
        }
    }

    /// A number field: a whole number with no bounds until
    /// [`Self::range`], [`Self::step`] and [`Self::precision`] say otherwise.
    pub fn number(id: impl Into<Arc<str>>, label: impl Into<Arc<str>>, value: f64) -> Self {
        Self::Number {
            id: id.into(),
            label: label.into(),
            value,
            spec: NumberFieldSpec::default(),
            unit: None,
            continuous: false,
            disabled: false,
            hint: None,
        }
    }

    /// A colour field holding RGBA in `0..=1`.
    pub fn color(id: impl Into<Arc<str>>, label: impl Into<Arc<str>>, value: [f32; 4]) -> Self {
        Self::Color {
            id: id.into(),
            label: label.into(),
            value,
            disabled: false,
            hint: None,
        }
    }

    /// A labelled value that is only read.
    pub fn readout(
        id: impl Into<Arc<str>>,
        label: impl Into<Arc<str>>,
        value: impl Into<Arc<str>>,
    ) -> Self {
        Self::Readout {
            id: id.into(),
            label: label.into(),
            value: value.into(),
            hint: None,
        }
    }

    pub fn text(id: impl Into<Arc<str>>, value: impl Into<Arc<str>>) -> Self {
        Self::Text {
            id: id.into(),
            value: value.into(),
        }
    }

    pub fn error(id: impl Into<Arc<str>>, value: impl Into<Arc<str>>) -> Self {
        Self::Error {
            id: id.into(),
            value: value.into(),
        }
    }

    pub fn action(id: impl Into<Arc<str>>, label: impl Into<Arc<str>>) -> Self {
        Self::Action {
            id: id.into(),
            label: label.into(),
            enabled: true,
            danger: false,
        }
    }

    pub fn id(&self) -> &Arc<str> {
        match self {
            Self::Section { id, .. }
            | Self::Toggle { id, .. }
            | Self::Choice { id, .. }
            | Self::Field { id, .. }
            | Self::Number { id, .. }
            | Self::Color { id, .. }
            | Self::Readout { id, .. }
            | Self::Text { id, .. }
            | Self::Error { id, .. }
            | Self::Action { id, .. } => id,
        }
    }

    pub fn hint(mut self, hint: impl Into<Arc<str>>) -> Self {
        let hint = Some(hint.into());
        match &mut self {
            Self::Choice { hint: current, .. }
            | Self::Field { hint: current, .. }
            | Self::Number { hint: current, .. }
            | Self::Color { hint: current, .. }
            | Self::Readout { hint: current, .. } => *current = hint,
            _ => {}
        }
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        match &mut self {
            Self::Toggle {
                disabled: current, ..
            }
            | Self::Choice {
                disabled: current, ..
            }
            | Self::Field {
                disabled: current, ..
            }
            | Self::Number {
                disabled: current, ..
            }
            | Self::Color {
                disabled: current, ..
            } => *current = disabled,
            _ => {}
        }
        self
    }

    /// For a text field: report [`DynamicFormEvent::Submit`] when Enter is
    /// pressed or focus leaves, instead of [`DynamicFormEvent::Input`] on
    /// every edit. Until then the text being typed is the field's own, kept
    /// through descriptor updates, and Escape puts the descriptor's value
    /// back.
    pub fn commit_on_submit(mut self, commit_on_submit: bool) -> Self {
        if let Self::Field {
            commit_on_submit: current,
            ..
        } = &mut self
        {
            *current = commit_on_submit;
        }
        self
    }

    /// For a number field: the least and the greatest value.
    pub fn range(mut self, minimum: f64, maximum: f64) -> Self {
        if let Self::Number { spec, .. } = &mut self {
            spec.minimum = Some(minimum);
            spec.maximum = Some(maximum);
        }
        self
    }

    /// For a number field: what an arrow key moves the value by, and one
    /// pixel of a drag.
    pub fn step(mut self, step: f64) -> Self {
        if let Self::Number { spec, .. } = &mut self {
            spec.step = step;
        }
        self
    }

    /// For a number field: the decimal places shown, and unless the field is
    /// [`Self::continuous`] the places a value is rounded to. Zero, the
    /// default, is a whole number.
    pub fn precision(mut self, precision: u8) -> Self {
        if let Self::Number { spec, .. } = &mut self {
            spec.precision = precision;
        }
        self
    }

    /// For a number field: the text after the value, such as `px` or `°`.
    pub fn unit(mut self, unit: impl Into<Arc<str>>) -> Self {
        if let Self::Number { unit: current, .. } = &mut self {
            *current = Some(unit.into());
        }
        self
    }

    /// For a number field: keep the value as dragged or typed, within the
    /// bounds, instead of rounding it to [`Self::precision`].
    pub fn continuous(mut self, continuous: bool) -> Self {
        if let Self::Number {
            continuous: current,
            ..
        } = &mut self
        {
            *current = continuous;
        }
        self
    }

    pub fn multiline(mut self, multiline: bool) -> Self {
        if let Self::Field {
            multiline: current, ..
        } = &mut self
        {
            *current = multiline;
        }
        self
    }

    pub fn secure(mut self, secure: bool) -> Self {
        if let Self::Field {
            secure: current, ..
        } = &mut self
        {
            *current = secure;
        }
        self
    }

    pub fn binding_identity(mut self, identity: impl Into<Arc<str>>) -> Self {
        if let Self::Field {
            identity: current, ..
        } = &mut self
        {
            *current = Some(identity.into());
        }
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        if let Self::Action {
            enabled: current, ..
        } = &mut self
        {
            *current = enabled;
        }
        self
    }

    pub fn danger(mut self, danger: bool) -> Self {
        if let Self::Action {
            danger: current, ..
        } = &mut self
        {
            *current = danger;
        }
        self
    }
}

/// A retained form assembled from stable field descriptors.
#[derive(Debug, Clone, PartialEq)]
pub struct DynamicForm {
    pub fields: Vec<DynamicFormField>,
    pub label: Option<Arc<str>>,
    pub style: NodeStyle,
    /// Root nodes in descriptor order. This is public so a host can inspect or
    /// attach additional chrome without reaching into Runtime storage.
    pub(crate) field_nodes: Vec<(Arc<str>, StableNodeId)>,
    /// Each field's control, by field id: the ones already observed, and
    /// where a value still being changed is read from.
    #[doc(hidden)]
    pub(crate) control_nodes: Vec<(Arc<str>, StableNodeId)>,
    #[doc(hidden)]
    pub(crate) editor_identities: HashMap<Arc<str>, Option<Arc<str>>>,
    /// Commit-on-submit text fields typed in and not yet submitted.
    #[doc(hidden)]
    pub(crate) drafts: Vec<Arc<str>>,
    /// Drafts whose editor lost the focus: the next assembly submits them.
    #[doc(hidden)]
    pub(crate) settling: Vec<Arc<str>>,
}

impl DynamicForm {
    pub fn new(fields: impl IntoIterator<Item = DynamicFormField>) -> Self {
        let mut style = NodeStyle::default();
        let layout = Arc::make_mut(&mut style.layout);
        layout.width = Some(LengthSpec::Fill);
        layout.direction = Some(FlexDirection::Column);
        layout.gap = Some(LengthSpec::Px(nana_ui_core::space::SM));
        Self {
            fields: fields.into_iter().collect(),
            label: None,
            style,
            field_nodes: Vec::new(),
            control_nodes: Vec::new(),
            editor_identities: HashMap::new(),
            drafts: Vec::new(),
            settling: Vec::new(),
        }
    }

    pub fn fields(mut self, fields: impl IntoIterator<Item = DynamicFormField>) -> Self {
        self.fields = fields.into_iter().collect();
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

    /// Current descriptor-root mapping. IDs remain stable while a descriptor
    /// of the same kind is updated.
    pub fn field_nodes(&self) -> &[(Arc<str>, StableNodeId)] {
        &self.field_nodes
    }

    /// The control assembled for `field`: the `Switch`, `Dropdown`,
    /// `TextInput`, `TextArea`, `ScrubField`, `ColorField`, `Button` or
    /// read-only `Text`. `None` for a section, a text or an error row, and
    /// before the first assembly.
    pub fn control_node(&self, field: &str) -> Option<StableNodeId> {
        self.control_nodes
            .iter()
            .find(|(id, _)| id.as_ref() == field)
            .map(|(_, node)| *node)
    }

    fn commits_on_submit(&self, field: &str) -> bool {
        self.fields.iter().any(|candidate| {
            matches!(
                candidate,
                DynamicFormField::Field {
                    id,
                    commit_on_submit: true,
                    ..
                } if id.as_ref() == field
            )
        })
    }

    fn has_draft(&self, field: &str) -> bool {
        self.drafts.iter().any(|draft| draft.as_ref() == field)
    }

    fn drop_draft(&mut self, field: &str) -> bool {
        let before = self.drafts.len();
        self.drafts.retain(|draft| draft.as_ref() != field);
        self.drafts.len() != before
    }
}

impl Default for DynamicForm {
    fn default() -> Self {
        Self::new([])
    }
}

impl ComponentView for DynamicForm {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::DYNAMIC_FORM.type_id);

    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        capabilities: Some(|caps| {
            caps.add_edit_canceller(AppContext::cancel_focused_dynamic_form_draft);
        }),
        assembler: Some(AppContext::assemble_dynamic_form),
        ..crate::TypeBehavior::NONE
    };

    fn share_layouts(&mut self, share: &mut dyn FnMut(&mut Arc<nana_ui_core::LayoutStyle>)) {
        share(&mut self.style.layout);
    }

    fn reconcile(&mut self, next: Self) {
        // The descriptor snapshot is declarative, while the node tables, the
        // identity journal and the drafts are retained assembly state.
        // Replacing them on every host update would duplicate observers,
        // discard the journal and forget what the user is typing.
        self.fields = next.fields;
        self.label = next.label;
        self.style = next.style;
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "dynamic-form".into(),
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
                role: AccessibilityRole::Form,
                label: self.label.clone(),
                ..AccessibilityState::default()
            },
        );
    }
}

#[derive(Clone, Copy)]
enum FormControl {
    Toggle(Entity<Switch>),
    Choice(Entity<Dropdown>),
    Input(Entity<TextInput>),
    Multiline(Entity<TextArea>),
    Number(Entity<ScrubField>),
    Color(Entity<ColorField>),
    Readout(Entity<Text>),
    Action(Entity<Button>),
}

/// What a control holds while the user is changing it, read before an
/// assembly so the descriptor does not replace it.
enum LiveValue {
    Text(String),
    Number(f64),
    Color([f32; 4]),
}

impl FormControl {
    fn node(self) -> StableNodeId {
        match self {
            Self::Toggle(entity) => entity.stable_id(),
            Self::Choice(entity) => entity.stable_id(),
            Self::Input(entity) => entity.stable_id(),
            Self::Multiline(entity) => entity.stable_id(),
            Self::Number(entity) => entity.stable_id(),
            Self::Color(entity) => entity.stable_id(),
            Self::Readout(entity) => entity.stable_id(),
            Self::Action(entity) => entity.stable_id(),
        }
    }

    fn is_editor(self) -> bool {
        matches!(self, Self::Input(_) | Self::Multiline(_))
    }
}

struct MountedField {
    id: Arc<str>,
    root: StableNodeId,
    control: Option<FormControl>,
    identity: Option<Arc<str>>,
    /// The row is as the last assembly left it, control included.
    settled: bool,
}

impl MountedField {
    fn new(id: Arc<str>, root: StableNodeId) -> Self {
        Self {
            id,
            root,
            control: None,
            identity: None,
            settled: false,
        }
    }

    fn interactive(id: Arc<str>, control: FormControl) -> Self {
        Self {
            control: Some(control),
            ..Self::new(id, control.node())
        }
    }
}

impl AppContext {
    /// Reconcile a form's keyed controls and relay their generic events to the
    /// form node. The method is public for hosts that create components by hand;
    /// normal view mounting invokes it through [`DynamicForm::BEHAVIOR`].
    pub fn assemble_dynamic_form(
        &mut self,
        form: Entity<DynamicForm>,
    ) -> Result<bool, FrameworkError> {
        let snapshot = self.read(form, Clone::clone)?;
        let previous_nodes = snapshot.field_nodes.clone();
        let previous_controls = snapshot.control_nodes.clone();
        let previous_identities = snapshot.editor_identities.clone();
        // A draft whose editor lost the focus is submitted as it stands,
        // before the descriptor's value takes its place.
        let submitted: Vec<(Arc<str>, String)> = snapshot
            .settling
            .iter()
            .filter_map(|field| {
                let node = snapshot.control_node(field)?;
                Some((Arc::clone(field), self.editor_text(node)?))
            })
            .collect();
        let live = self.dynamic_form_live_values(&snapshot);
        // A row carries what its own assembly and its card's wrote into it.
        // Building on that, a row whose descriptor did not change is the
        // row it already was, and neither it nor its card is done again.
        let rows: HashMap<Arc<str>, SettingsRow> = previous_nodes
            .iter()
            .filter_map(|(field, root)| {
                let row = self.view_entity::<SettingsRow>(*root)?;
                Some((Arc::clone(field), self.read(row, Clone::clone).ok()?))
            })
            .collect();
        let retained = |field: &DynamicFormField| Retained {
            live: live.get(field.id()),
            row: rows.get(field.id()),
        };
        let mut nodes = Vec::new();
        let mut controls = Vec::new();
        let mut identities = HashMap::new();
        let mut rows_to_assemble = Vec::new();

        let mut index = 0;
        self.mount(form, |scope| {
            while index < snapshot.fields.len() {
                if let DynamicFormField::Section { id, label } = &snapshot.fields[index] {
                    validate_key(id)?;
                    let section_id = id.to_string();
                    let title = Arc::clone(label);
                    let start = index + 1;
                    let end = snapshot.fields[start..]
                        .iter()
                        .position(|field| matches!(field, DynamicFormField::Section { .. }))
                        .map(|offset| start + offset)
                        .unwrap_or(snapshot.fields.len());
                    let mut mounted = Vec::new();
                    let card =
                        scope.with_child(section_id, SettingsCard::new(title), |section| {
                            section.with_child(
                                "body",
                                Stack::column(nana_ui_core::space::SM),
                                |body| {
                                    for field in &snapshot.fields[start..end] {
                                        let mounted_field =
                                            mount_dynamic_field(body, field, retained(field))?;
                                        mounted.push(mounted_field);
                                    }
                                    Ok(())
                                },
                            )?;
                            Ok(())
                        })?;
                    nodes.push((Arc::clone(id), card.stable_id()));
                    for mounted_field in mounted {
                        nodes.push((mounted_field.id.clone(), mounted_field.root));
                        collect_mounted(
                            &mut controls,
                            &mut identities,
                            &mut rows_to_assemble,
                            mounted_field,
                        );
                    }
                    index = end;
                } else {
                    let field = &snapshot.fields[index];
                    let mounted_field = mount_dynamic_field(scope, field, retained(field))?;
                    nodes.push((Arc::clone(snapshot.fields[index].id()), mounted_field.root));
                    collect_mounted(
                        &mut controls,
                        &mut identities,
                        &mut rows_to_assemble,
                        mounted_field,
                    );
                    index += 1;
                }
            }
            Ok(())
        })?;

        for (row, control) in rows_to_assemble {
            self.update_component(Entity::<SettingsRow>::from_stable_id(row), |row, _| {
                row.control = Some(control);
            })?;
            self.assemble_settings_row(Entity::<SettingsRow>::from_stable_id(row))?;
        }

        // `AssemblyScope` nested under a section returns only the card as a
        // root; controls are already retained under its body. Wire each newly
        // created control once. Despawning an old keyed subtree drops observers.
        let wired: std::collections::HashSet<StableNodeId> =
            previous_controls.iter().map(|(_, node)| *node).collect();
        for (field, control, _) in &controls {
            if wired.contains(&control.node()) {
                continue;
            }
            // A composite's assembler otherwise runs only after a write, so
            // one that was just created has no parts yet.
            match *control {
                FormControl::Number(scrub) => {
                    self.assemble_scrub_field(scrub)?;
                }
                FormControl::Color(color) => {
                    self.assemble_color_field(color)?;
                }
                _ => {}
            }
            let field = Arc::clone(field);
            let observer = form;
            install_dynamic_observer(self, *control, observer, field)?;
        }

        for (field, control, identity) in &controls {
            if control.is_editor()
                && previous_identities
                    .get(field)
                    .is_some_and(|previous| previous != identity)
            {
                self.clear_text_history(control.node())?;
            }
        }

        let next_controls: Vec<(Arc<str>, StableNodeId)> = controls
            .iter()
            .map(|(field, control, _)| (Arc::clone(field), control.node()))
            .collect();
        let changed = previous_nodes != nodes || previous_controls != next_controls;
        self.update_component(form, |form, cx| {
            // A draft belongs to a field that is still there and still
            // commits on submit.
            let drafts = std::mem::take(&mut form.drafts);
            form.drafts = drafts
                .into_iter()
                .filter(|field| {
                    form.commits_on_submit(field) && next_controls.iter().any(|(id, _)| id == field)
                })
                .collect();
            form.settling.clear();
            form.field_nodes = nodes;
            form.control_nodes = next_controls;
            form.editor_identities = identities;
            for (field, value) in submitted {
                cx.emit(DynamicFormEvent::Submit { field, value });
            }
        })?;
        Ok(changed)
    }

    /// Escape in a [`DynamicFormField::commit_on_submit`] field with text not
    /// yet submitted: the descriptor's value comes back.
    pub(crate) fn cancel_focused_dynamic_form_draft(
        &mut self,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        let Some(focused) = self.world().focused(document) else {
            return Ok(false);
        };
        let mut ancestor = self.world().parent_id(focused);
        let form = loop {
            let Some(node) = ancestor else {
                return Ok(false);
            };
            if let Some(form) = self.view_entity::<DynamicForm>(node) {
                break form;
            }
            ancestor = self.world().parent_id(node);
        };
        let reverted = self.update_component(form, |form, _| {
            let field = form
                .control_nodes
                .iter()
                .find(|(_, node)| *node == focused)
                .map(|(field, _)| Arc::clone(field));
            field.is_some_and(|field| form.drop_draft(&field))
        })?;
        if reverted {
            self.assemble_dynamic_form(form)?;
        }
        Ok(reverted)
    }

    /// The text a `TextInput` or `TextArea` holds now.
    fn editor_text(&self, node: StableNodeId) -> Option<String> {
        if let Some(input) = self.view_entity::<TextInput>(node) {
            return self.read(input, |input| input.state.value.to_string()).ok();
        }
        let area = self.view_entity::<TextArea>(node)?;
        self.read(area, |area| area.state.value.to_string()).ok()
    }

    /// The value of every control the user is in the middle of changing.
    fn dynamic_form_live_values(&self, form: &DynamicForm) -> HashMap<Arc<str>, LiveValue> {
        let mut live = HashMap::new();
        let controls: HashMap<&str, StableNodeId> = form
            .control_nodes
            .iter()
            .map(|(field, node)| (field.as_ref(), *node))
            .collect();
        for field in &form.fields {
            let id = field.id();
            let Some(&node) = controls.get(id.as_ref()) else {
                continue;
            };
            let value = match field {
                DynamicFormField::Field {
                    commit_on_submit: true,
                    ..
                } if form.has_draft(id) => self.editor_text(node).map(LiveValue::Text),
                DynamicFormField::Number { .. } => self
                    .view_entity::<ScrubField>(node)
                    .and_then(|scrub| {
                        self.read(scrub, |scrub| {
                            (scrub.drag.is_some() || scrub.editing).then_some(scrub.value)
                        })
                        .ok()
                        .flatten()
                    })
                    .map(LiveValue::Number),
                DynamicFormField::Color { .. } => self
                    .view_entity::<ColorField>(node)
                    .and_then(|color| {
                        self.read(color, |color| color.opened.then_some(color.value))
                            .ok()
                            .flatten()
                    })
                    .map(LiveValue::Color),
                _ => None,
            };
            if let Some(value) = value {
                live.insert(Arc::clone(id), value);
            }
        }
        live
    }
}

fn validate_key(id: &Arc<str>) -> Result<(), FrameworkError> {
    (!id.is_empty() && !id.contains('/'))
        .then_some(())
        .ok_or(FrameworkError::InvalidInput)
}

fn collect_mounted(
    controls: &mut Vec<(Arc<str>, FormControl, Option<Arc<str>>)>,
    identities: &mut HashMap<Arc<str>, Option<Arc<str>>>,
    rows_to_assemble: &mut Vec<(StableNodeId, StableNodeId)>,
    mounted: MountedField,
) {
    if let Some(control) = mounted.control {
        if mounted.root != control.node() && !mounted.settled {
            rows_to_assemble.push((mounted.root, control.node()));
        }
        identities.insert(mounted.id.clone(), mounted.identity.clone());
        controls.push((mounted.id, control, mounted.identity));
    }
}

/// What a field's last assembly left that this one builds on.
#[derive(Clone, Copy)]
struct Retained<'a> {
    live: Option<&'a LiveValue>,
    row: Option<&'a SettingsRow>,
}

fn mount_dynamic_field(
    scope: &mut AssemblyScope<'_>,
    field: &DynamicFormField,
    retained: Retained<'_>,
) -> Result<MountedField, FrameworkError> {
    let Retained { live, row } = retained;
    validate_key(field.id())?;
    let id = field.id().clone();
    match field {
        DynamicFormField::Toggle {
            label,
            checked,
            disabled,
            ..
        } => {
            let view = scope.child(
                &id,
                Switch::new(label.to_string(), *checked).disabled(*disabled),
            )?;
            Ok(MountedField::interactive(id, FormControl::Toggle(view)))
        }
        DynamicFormField::Text { value, .. } => {
            let view = scope.child(&id, Text::new(value.to_string()))?;
            Ok(MountedField::new(id, view.stable_id()))
        }
        DynamicFormField::Error { value, .. } => {
            let view = scope.child(
                &id,
                ValidationMessage::new(value.to_string(), ValidationIntent::Danger),
            )?;
            Ok(MountedField::new(id, view.stable_id()))
        }
        DynamicFormField::Action {
            label,
            enabled,
            danger,
            ..
        } => {
            let kind = if *danger {
                ButtonKind::Danger
            } else {
                ButtonKind::Subtle
            };
            let view = scope.child(
                &id,
                Button::new(label.to_string())
                    .kind(kind)
                    .disabled(!*enabled),
            )?;
            Ok(MountedField::interactive(id, FormControl::Action(view)))
        }
        DynamicFormField::Choice {
            label,
            selected,
            options,
            disabled,
            hint,
            ..
        } => {
            let dropdown = Dropdown::single(Some(selected.clone()))
                .options(options.iter().map(|option| {
                    DropdownOption::new(option.value.clone(), option.label.clone())
                        .disabled(option.disabled)
                }))
                .disabled(*disabled)
                .placeholder(Arc::clone(&scope.framework_strings().dynamic_form_auto));
            mount_settings_control(
                scope,
                id,
                label,
                hint,
                None,
                row,
                dropdown,
                FormControl::Choice,
            )
        }
        DynamicFormField::Field {
            label,
            value,
            multiline,
            secure,
            disabled,
            identity,
            hint,
            ..
        } => {
            let value = match live {
                Some(LiveValue::Text(draft)) => draft,
                _ => value,
            };
            if *multiline {
                let editor = TextArea::new(value.clone()).disabled(*disabled);
                mount_settings_control(
                    scope,
                    id,
                    label,
                    hint,
                    identity.clone(),
                    row,
                    editor,
                    FormControl::Multiline,
                )
            } else {
                let editor = TextInput::new(value.clone())
                    .secure(*secure)
                    .disabled(*disabled);
                mount_settings_control(
                    scope,
                    id,
                    label,
                    hint,
                    identity.clone(),
                    row,
                    editor,
                    FormControl::Input,
                )
            }
        }
        DynamicFormField::Number {
            label,
            value,
            spec,
            unit,
            continuous,
            disabled,
            hint,
            ..
        } => {
            let mut scrub = ScrubField::new(0.0)
                .with_continuous(*continuous)
                .disabled(*disabled);
            scrub.spec = *spec;
            scrub.unit = unit.clone();
            scrub.value = match live {
                // A drag or typing in progress keeps the value it reached.
                Some(LiveValue::Number(value)) => *value,
                _ => scrub.normalize(*value),
            };
            mount_settings_control(
                scope,
                id,
                label,
                hint,
                None,
                row,
                scrub,
                FormControl::Number,
            )
        }
        DynamicFormField::Color {
            label,
            value,
            disabled,
            hint,
            ..
        } => {
            let value = match live {
                // An open picker keeps the colour it reached.
                Some(LiveValue::Color(value)) => *value,
                _ => *value,
            };
            let color = ColorField::new(value)
                .label(label.clone())
                .disabled(*disabled);
            mount_settings_control(scope, id, label, hint, None, row, color, FormControl::Color)
        }
        DynamicFormField::Readout {
            label, value, hint, ..
        } => mount_settings_control(
            scope,
            id,
            label,
            hint,
            None,
            row,
            Text::new(value.to_string()),
            FormControl::Readout,
        ),
        DynamicFormField::Section { .. } => Err(FrameworkError::InvalidInput),
    }
}

fn mount_settings_control<C: ComponentView>(
    scope: &mut AssemblyScope<'_>,
    id: Arc<str>,
    label: &Arc<str>,
    hint: &Option<Arc<str>>,
    identity: Option<Arc<str>>,
    existing: Option<&SettingsRow>,
    editor: C,
    control: fn(Entity<C>) -> FormControl,
) -> Result<MountedField, FrameworkError> {
    let described = SettingsRow::new(label.clone())
        .hint(hint.clone().unwrap_or_default())
        .stack_below(900.0);
    let next = match existing {
        Some(existing) => {
            let mut next = existing.clone();
            next.label = described.label;
            next.hint = described.hint;
            next.stacked = described.stacked;
            next.stack_below = described.stack_below;
            next.auto_stack = described.auto_stack;
            next
        }
        None => described,
    };
    let unchanged = existing.is_some_and(|existing| *existing == next);
    let mut mounted = None;
    let row = scope.with_child(&id, next, |row| {
        mounted = Some(control(row.child("control", editor)?));
        Ok(())
    })?;
    let control = mounted.ok_or(FrameworkError::InvalidInput)?;
    Ok(MountedField {
        id,
        root: row.stable_id(),
        control: Some(control),
        identity,
        settled: unchanged
            && existing.is_some_and(|existing| existing.control == Some(control.node())),
    })
}

fn install_dynamic_observer(
    context: &mut AppContext,
    source: FormControl,
    observer: Entity<DynamicForm>,
    field: Arc<str>,
) -> Result<(), FrameworkError> {
    match source {
        FormControl::Toggle(source) => {
            context.observe(source, observer, move |_, event: &ToggleChanged, cx| {
                cx.emit(DynamicFormEvent::Toggle {
                    field: field.clone(),
                    checked: event.checked,
                });
            })
        }
        FormControl::Choice(source) => context.observe(
            source,
            observer,
            move |_, event: &DropdownEvent<Arc<str>>, cx| {
                if let DropdownEvent::Select(value) = event {
                    cx.emit(DynamicFormEvent::Select {
                        field: field.clone(),
                        value: value.clone(),
                    });
                }
            },
        ),
        FormControl::Input(source) => observe_editor(context, source, observer, field),
        FormControl::Multiline(source) => observe_editor(context, source, observer, field),
        FormControl::Number(source) => {
            let previewed = field.clone();
            context.observe(source, observer, move |_, event: &ScrubInput, cx| {
                cx.emit(DynamicFormEvent::Number {
                    field: previewed.clone(),
                    value: event.value,
                    phase: DynamicFormPhase::Preview,
                });
            })?;
            context.observe(source, observer, move |_, event: &ScrubChanged, cx| {
                cx.emit(DynamicFormEvent::Number {
                    field: field.clone(),
                    value: event.value,
                    phase: DynamicFormPhase::Commit,
                });
                // The change is over: the descriptor is the value again.
                cx.reassemble();
            })
        }
        FormControl::Color(source) => {
            let previewed = field.clone();
            context.observe(source, observer, move |_, event: &ColorInput, cx| {
                cx.emit(DynamicFormEvent::Color {
                    field: previewed.clone(),
                    value: event.value,
                    phase: DynamicFormPhase::Preview,
                });
            })?;
            context.observe(source, observer, move |_, event: &ColorChanged, cx| {
                cx.emit(DynamicFormEvent::Color {
                    field: field.clone(),
                    value: event.value,
                    phase: DynamicFormPhase::Commit,
                });
                cx.reassemble();
            })
        }
        FormControl::Readout(_) => Ok(()),
        FormControl::Action(source) => {
            context.observe(source, observer, move |_, _: &Activate, cx| {
                cx.emit(DynamicFormEvent::Activate {
                    field: field.clone(),
                });
            })
        }
    }
}

/// A text editor's edits, its Enter and its loss of focus, as the field's
/// mode at the time of each says.
fn observe_editor<C: ComponentView>(
    context: &mut AppContext,
    source: Entity<C>,
    observer: Entity<DynamicForm>,
    field: Arc<str>,
) -> Result<(), FrameworkError> {
    let edited = field.clone();
    context.observe(
        source,
        observer,
        move |form: &mut DynamicForm,
              event: &TextChanged,
              cx: &mut ViewContext<'_, DynamicForm>| {
            if !form.commits_on_submit(&edited) {
                cx.emit(DynamicFormEvent::Input {
                    field: edited.clone(),
                    value: event.value.to_string(),
                });
            } else if !form.has_draft(&edited) {
                form.drafts.push(edited.clone());
            }
        },
    )?;
    let submitted = field.clone();
    context.observe(
        source,
        observer,
        move |form: &mut DynamicForm,
              event: &TextSubmitted,
              cx: &mut ViewContext<'_, DynamicForm>| {
            if form.commits_on_submit(&submitted) {
                form.drop_draft(&submitted);
                cx.emit(DynamicFormEvent::Submit {
                    field: submitted.clone(),
                    value: event.value.clone(),
                });
                // Submitted: the descriptor is the value again.
                cx.reassemble();
            }
        },
    )?;
    context.observe(
        source,
        observer,
        move |form: &mut DynamicForm,
              event: &FocusWithinChanged,
              cx: &mut ViewContext<'_, DynamicForm>| {
            if !event.focused && form.drop_draft(&field) {
                // The assembly reads the editor and submits what it holds.
                form.settling.push(field.clone());
                cx.reassemble();
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use nana_ui_input::{InputModifiers, KeyInput, KeyState, LogicalKey, PhysicalKey};

    use super::*;
    use crate::{HeadlessInput, LayoutViewport};

    struct Mounted {
        context: AppContext,
        document: DocumentId,
        form: Entity<DynamicForm>,
        events: Arc<Mutex<Vec<DynamicFormEvent>>>,
    }

    impl Mounted {
        fn new(fields: impl IntoIterator<Item = DynamicFormField>) -> Self {
            let mut context = AppContext::new();
            let document = DocumentId::new(1).unwrap();
            let root = context
                .create_component(document, Stack::fill_column(4.0))
                .unwrap();
            let form = context
                .create_component(document, DynamicForm::new(fields))
                .unwrap();
            context.append_child(root, form).unwrap();
            context.assemble_dynamic_form(form).unwrap();
            let events = Arc::new(Mutex::new(Vec::new()));
            let heard = Arc::clone(&events);
            context
                .on(form, move |_, event: &DynamicFormEvent, _| {
                    heard.lock().unwrap().push(event.clone());
                })
                .unwrap();
            let mut mounted = Self {
                context,
                document,
                form,
                events,
            };
            mounted.layout();
            mounted
        }

        fn layout(&mut self) {
            self.context
                .layout_document(self.document, LayoutViewport::new(480.0, 640.0))
                .unwrap();
        }

        fn set(&mut self, fields: impl IntoIterator<Item = DynamicFormField>) {
            self.context
                .set_component(self.form, DynamicForm::new(fields))
                .unwrap();
        }

        fn control(&self, field: &str) -> StableNodeId {
            self.context
                .read(self.form, |form| form.control_node(field))
                .unwrap()
                .unwrap_or_else(|| panic!("no control for {field}"))
        }

        fn heard(&self) -> Vec<DynamicFormEvent> {
            std::mem::take(&mut *self.events.lock().unwrap())
        }

        fn text_of(&self, field: &str) -> String {
            self.context.editor_text(self.control(field)).unwrap()
        }

        fn number_of(&self, field: &str) -> f64 {
            let scrub = Entity::<ScrubField>::from_stable_id(self.control(field));
            self.context.read(scrub, |scrub| scrub.value).unwrap()
        }
    }

    fn key(name: &'static str) -> KeyInput {
        KeyInput {
            physical: PhysicalKey(name.into()),
            logical: LogicalKey(name.into()),
            state: KeyState::Pressed,
            repeat: false,
            modifiers: InputModifiers::empty(),
        }
    }

    fn number(field: &str, value: f64, phase: DynamicFormPhase) -> DynamicFormEvent {
        DynamicFormEvent::Number {
            field: field.into(),
            value,
            phase,
        }
    }

    fn submit(field: &str, value: &str) -> DynamicFormEvent {
        DynamicFormEvent::Submit {
            field: field.into(),
            value: value.into(),
        }
    }

    #[test]
    fn keyed_editors_survive_descriptor_updates() {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let form = context
            .create_component(
                document,
                DynamicForm::new([DynamicFormField::field("name", "名称", "old")]),
            )
            .unwrap();
        context.assemble_dynamic_form(form).unwrap();
        let before = context.read(form, |form| form.field_nodes()[0].1).unwrap();

        context
            .set_component(
                form,
                DynamicForm::new([DynamicFormField::field("name", "名称", "new")]),
            )
            .unwrap();
        let after = context.read(form, |form| form.field_nodes()[0].1).unwrap();

        assert_eq!(before, after);
    }

    #[test]
    fn number_color_and_readout_fields_keep_their_controls_through_updates() {
        let fields = |count: f64, tint: [f32; 4], size: &str| {
            [
                DynamicFormField::section("item", "条目"),
                DynamicFormField::number("count", "数量", count)
                    .range(0.0, 10.0)
                    .unit("个"),
                DynamicFormField::number("ratio", "比例", 0.126)
                    .precision(2)
                    .step(0.01),
                DynamicFormField::color("tint", "颜色", tint),
                DynamicFormField::readout("size", "大小", size.to_owned()),
            ]
        };
        let mut form = Mounted::new(fields(3.0, [1.0, 0.0, 0.0, 1.0], "12 KB"));
        let controls = ["count", "ratio", "tint", "size"].map(|field| form.control(field));
        assert!(
            form.context
                .view_entity::<ScrubField>(controls[0])
                .is_some()
        );
        assert!(
            form.context
                .view_entity::<ColorField>(controls[2])
                .is_some()
        );
        assert!(form.context.view_entity::<Text>(controls[3]).is_some());
        // a control that was just created already has its parts
        for control in [controls[0], controls[2]] {
            let node = form.context.world().node(control).unwrap();
            assert!(!node.children.is_empty());
        }
        assert_eq!(form.number_of("count"), 3.0);
        // rounded to the places shown, as the field would round a typed value
        assert_eq!(form.number_of("ratio"), 0.13);
        let unit = form
            .context
            .read(Entity::<ScrubField>::from_stable_id(controls[0]), |scrub| {
                scrub.unit.clone()
            })
            .unwrap();
        assert_eq!(unit.as_deref(), Some("个"));
        // the row names the read-only value for assistive technology
        assert!(form.context.world().labelled_by(controls[3]).is_some());

        form.set(fields(42.0, [0.0, 0.0, 1.0, 1.0], "13 KB"));
        assert_eq!(
            ["count", "ratio", "tint", "size"].map(|field| form.control(field)),
            controls
        );
        assert_eq!(form.number_of("count"), 10.0, "clamped to the range");
        let tint = form
            .context
            .read(Entity::<ColorField>::from_stable_id(controls[2]), |color| {
                color.value
            })
            .unwrap();
        assert_eq!(tint, [0.0, 0.0, 1.0, 1.0]);
        let size = form
            .context
            .read(Entity::<Text>::from_stable_id(controls[3]), |text| {
                text.value.to_string()
            })
            .unwrap();
        assert_eq!(size, "13 KB");
        assert!(
            form.heard().is_empty(),
            "a descriptor update is not an edit"
        );
    }

    #[test]
    fn numbers_and_colours_report_previews_and_then_one_commit() {
        let mut form = Mounted::new([
            DynamicFormField::number("count", "数量", 3.0).range(0.0, 10.0),
            DynamicFormField::color("tint", "颜色", [1.0, 0.0, 0.0, 1.0]),
        ]);
        let scrub = Entity::<ScrubField>::from_stable_id(form.control("count"));
        let color = Entity::<ColorField>::from_stable_id(form.control("tint"));

        // a drag: what the field emits while it lasts and when it ends
        form.context
            .update_component(scrub, |_, view| {
                view.emit(ScrubInput { value: 4.0 });
                view.emit(ScrubInput { value: 5.0 });
                view.emit(ScrubChanged { value: 5.0 });
            })
            .unwrap();
        assert_eq!(
            form.heard(),
            [
                number("count", 4.0, DynamicFormPhase::Preview),
                number("count", 5.0, DynamicFormPhase::Preview),
                number("count", 5.0, DynamicFormPhase::Commit),
            ]
        );

        // an arrow key is a commit alone
        form.context
            .focus_node(form.document, scrub.stable_id())
            .unwrap();
        let mut input = HeadlessInput::bind(&mut form.context, form.document);
        input
            .press(&mut form.context, key("ArrowUp"), None, None)
            .unwrap();
        assert_eq!(
            form.heard(),
            [number("count", 4.0, DynamicFormPhase::Commit)]
        );

        let green = [0.0, 1.0, 0.0, 1.0];
        form.context
            .update_component(color, |_, view| {
                view.emit(ColorInput { value: green });
                view.emit(ColorChanged { value: green });
            })
            .unwrap();
        assert_eq!(
            form.heard(),
            [
                DynamicFormEvent::Color {
                    field: "tint".into(),
                    value: green,
                    phase: DynamicFormPhase::Preview,
                },
                DynamicFormEvent::Color {
                    field: "tint".into(),
                    value: green,
                    phase: DynamicFormPhase::Commit,
                },
            ]
        );
    }

    #[test]
    fn a_value_being_changed_is_the_controls_until_it_is_committed() {
        let fields = |count: f64, tint: [f32; 4], note: &str| {
            [
                DynamicFormField::number("count", "数量", count).range(0.0, 10.0),
                DynamicFormField::color("tint", "颜色", tint),
                DynamicFormField::field("note", "备注", note),
            ]
        };
        let red = [1.0, 0.0, 0.0, 1.0];
        let green = [0.0, 1.0, 0.0, 1.0];
        let blue = [0.0, 0.0, 1.0, 1.0];
        let mut form = Mounted::new(fields(3.0, red, "a"));
        let scrub = Entity::<ScrubField>::from_stable_id(form.control("count"));
        let color = Entity::<ColorField>::from_stable_id(form.control("tint"));

        // typing in the number, and a picker open on a colour not yet taken
        form.context.begin_scrub_edit(scrub).unwrap();
        form.context
            .update_component(color, |color, _| {
                color.opened = true;
                color.value = green;
            })
            .unwrap();
        // the owner writes other values meanwhile
        form.set(fields(9.0, blue, "b"));
        assert_eq!(form.number_of("count"), 3.0);
        assert!(form.context.read(scrub, |scrub| scrub.editing).unwrap());
        assert_eq!(
            form.context.read(color, |color| color.value).unwrap(),
            green
        );
        assert!(form.context.read(color, |color| color.opened).unwrap());
        assert_eq!(form.text_of("note"), "b", "an idle field takes the value");

        // the number is committed and the owner does not take it: the
        // descriptor is the value again
        form.context
            .update_component(scrub, |scrub, view| {
                scrub.editing = false;
                scrub.value = 6.0;
                view.emit(ScrubChanged { value: 6.0 });
            })
            .unwrap();
        assert_eq!(
            form.heard(),
            [number("count", 6.0, DynamicFormPhase::Commit)]
        );
        assert_eq!(form.number_of("count"), 9.0);

        // the picker closes: the next update is the owner's colour
        form.context
            .update_component(color, |color, _| color.opened = false)
            .unwrap();
        form.set(fields(9.0, blue, "c"));
        assert_eq!(form.context.read(color, |color| color.value).unwrap(), blue);
    }

    #[test]
    fn commit_on_submit_text_keeps_its_draft_and_reports_only_the_submission() {
        let fields = |other: &str| {
            [
                DynamicFormField::field("name", "名称", "old").commit_on_submit(true),
                DynamicFormField::field("other", "其他", other),
            ]
        };
        let mut form = Mounted::new(fields("x"));
        let name = form.control("name");
        let other = form.control("other");
        let mut input = HeadlessInput::bind(&mut form.context, form.document);

        // typing reports nothing, and survives the owner's next descriptor
        form.context.focus_node(form.document, name).unwrap();
        input.text(&mut form.context, "!").unwrap();
        let draft = form.text_of("name");
        assert_ne!(draft, "old");
        assert!(form.heard().is_empty());
        form.set(fields("y"));
        assert_eq!(form.text_of("name"), draft);
        assert_eq!(form.control("name"), name);
        assert_eq!(form.text_of("other"), "y");

        // Enter submits it; the owner did not take it, so the descriptor's
        // value comes back
        input
            .press(&mut form.context, key("Enter"), None, None)
            .unwrap();
        assert_eq!(form.heard(), [submit("name", &draft)]);
        assert_eq!(form.text_of("name"), "old");

        // Escape puts the descriptor's value back and reports nothing
        input.text(&mut form.context, "?").unwrap();
        assert_ne!(form.text_of("name"), "old");
        input
            .press(&mut form.context, key("Escape"), None, None)
            .unwrap();
        assert_eq!(form.text_of("name"), "old");
        assert!(form.heard().is_empty());

        // leaving the field with a draft submits it
        input.text(&mut form.context, "#").unwrap();
        let draft = form.text_of("name");
        form.context.focus_node(form.document, other).unwrap();
        assert_eq!(form.heard(), [submit("name", &draft)]);
        assert_eq!(form.text_of("name"), "old");
        // and leaving it untouched does not
        form.context.focus_node(form.document, name).unwrap();
        form.context.focus_node(form.document, other).unwrap();
        assert!(form.heard().is_empty());

        // a field that does not commit on submit reports every edit
        input.text(&mut form.context, "z").unwrap();
        let typed = form.text_of("other");
        assert_eq!(
            form.heard(),
            [DynamicFormEvent::Input {
                field: "other".into(),
                value: typed,
            }]
        );
    }

    #[test]
    fn changing_one_value_changes_no_other_field() {
        // Fields in sections of twenty; `f76` is a number.
        fn fields(count: usize, changed: f64) -> impl Iterator<Item = DynamicFormField> {
            (0..count).flat_map(move |index| {
                let section = (index % 20 == 0).then(|| {
                    DynamicFormField::section(format!("section-{index}"), format!("分组 {index}"))
                });
                let id = format!("f{index}");
                let field = match index % 4 {
                    0 => DynamicFormField::number(
                        id,
                        "数值",
                        if index == 76 { changed } else { index as f64 },
                    ),
                    1 => DynamicFormField::field(id, "文本", "text"),
                    2 => DynamicFormField::toggle(id, "开关", true),
                    _ => DynamicFormField::color(id, "颜色", [0.5, 0.5, 0.5, 1.0]),
                };
                section.into_iter().chain([field])
            })
        }
        // How many nodes one changed number touches in a form of `count`.
        fn touched(count: usize) -> usize {
            let mut form = Mounted::new(fields(count, 76.0));
            let total = form
                .context
                .world_mut()
                .take_system_work()
                .counters()
                .entities_total;
            assert!(total > 4 * count, "{count} fields are {total} nodes");

            // the same descriptors again: nothing to do
            form.set(fields(count, 76.0));
            form.layout();
            let idle = form.context.world_mut().take_system_work();
            assert_eq!(idle.counters().entities_changed, 0);

            form.set(fields(count, 80.0));
            form.layout();
            assert_eq!(form.number_of("f76"), 80.0);
            form.context
                .world_mut()
                .take_system_work()
                .counters()
                .entities_changed
        }

        let small = touched(100);
        let large = touched(400);
        // the field, the parts that show its value, and their ancestors
        assert!((1..=12).contains(&small), "{small} nodes changed");
        assert_eq!(large, small, "the cost does not grow with the form");
    }
}
