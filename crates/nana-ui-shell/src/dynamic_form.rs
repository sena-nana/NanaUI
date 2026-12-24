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

use nana_ui_core::{
    ButtonKind, ControlHeight, ControlSize, DropdownEvent, FlexDirection, LengthSpec,
    SemanticColorRole, TextWeight,
};

use nana_ui_runtime::__framework::hooks::TypeBehavior;
use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::view::InteractiveIdle;
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, Activate, AppContext, AssemblyScope, Button, Checkbox,
    ComponentView, DocumentId, Dropdown, DropdownOption, Entity, FocusWithinChanged,
    FrameworkError, IconButton, Icons, InteractionState, MutationQueue, NodeKind, NodeStyle,
    Select, SelectChanged, SelectOption, StableNodeId, Stack, Switch, Text, TextArea, TextChanged,
    TextInput, TextSubmitted, ToggleChanged, UiWorld, ValidationIntent, ValidationMessage,
    ViewContext,
};
use nana_ui_widgets::{
    ColorChanged, ColorField, ColorInput, NumberFieldSpec, ScrubChanged, ScrubField, ScrubInput,
};

use crate::settings::{
    CollapsibleHeaderChrome, DisclosurePlacement, HintPlacement, SettingsCard,
    SettingsCollapsibleCard, SettingsRow,
};

/// How a [`DynamicForm`] lays its rows out. The fields, their ids and the
/// events are the same in both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DynamicFormPresentation {
    /// A settings page: the name on the left with its hint under it, the
    /// control pushed to the right edge, and the control under the name when
    /// the row is narrow.
    #[default]
    Settings,
    /// A tool's property panel: names in one column the whole form shares
    /// ([`DynamicForm::label_column`]), each control growing from the
    /// column's edge to the row's end, rows only as tall as a small control
    /// and close together. A toggle is a [`Checkbox`], a choice a [`Select`],
    /// and a hint goes behind a help button after the name.
    Inspector,
}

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
    /// The user folded or unfolded a
    /// [collapsible](DynamicFormField::collapsible) section. One whose
    /// descriptor [says which](DynamicFormField::expanded) stays as that
    /// says until the owner writes the new value.
    SectionToggled {
        section: Arc<str>,
        expanded: bool,
    },
    /// The user opened or closed a section's
    /// [description](DynamicFormField::description). One whose descriptor
    /// [says which](DynamicFormField::description_open) stays as that says
    /// until the owner writes the new value.
    DescriptionToggled {
        section: Arc<str>,
        open: bool,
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
        /// The section folds away under its title band.
        collapsible: bool,
        /// Whether a collapsible section is unfolded, as the owner says.
        /// `None` leaves it to the form: unfolded until the user folds it.
        expanded: Option<bool>,
        /// A collapsible section's text in its title band while it is
        /// folded: what it holds, in a few words.
        summary: Option<Arc<str>>,
        /// What a collapsible section is for: text above its rows, shown by
        /// the help button in its title band.
        description: Option<Arc<str>>,
        /// Whether the description shows, as the owner says. `None` leaves
        /// it to the form: closed until the user opens it.
        description_open: Option<bool>,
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
        /// The control under the name, as wide as the row.
        stacked: bool,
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
        /// The control under the name, as wide as the row.
        stacked: bool,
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
        /// The control under the name, as wide as the row.
        stacked: bool,
    },
    /// An RGBA colour in `0..=1`, picked in a [`ColorField`].
    Color {
        id: Arc<str>,
        label: Arc<str>,
        value: [f32; 4],
        disabled: bool,
        hint: Option<Arc<str>>,
        /// The control under the name, as wide as the row.
        stacked: bool,
    },
    /// A labelled value the user reads and cannot change.
    Readout {
        id: Arc<str>,
        label: Arc<str>,
        value: Arc<str>,
        hint: Option<Arc<str>>,
        /// The value under the name, as wide as the row.
        stacked: bool,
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
            collapsible: false,
            expanded: None,
            summary: None,
            description: None,
            description_open: None,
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
            stacked: false,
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
            stacked: false,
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
            stacked: false,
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
            stacked: false,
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
            stacked: false,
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

    /// For a field with a name and a control: put the control under the
    /// name, as wide as the row, whatever the row's width.
    pub fn stacked(mut self, stacked: bool) -> Self {
        match &mut self {
            Self::Choice {
                stacked: current, ..
            }
            | Self::Field {
                stacked: current, ..
            }
            | Self::Number {
                stacked: current, ..
            }
            | Self::Color {
                stacked: current, ..
            }
            | Self::Readout {
                stacked: current, ..
            } => *current = stacked,
            _ => {}
        }
        self
    }

    /// For a section: fold away under a title band the user presses. The
    /// form keeps whether it is folded, starting unfolded, unless
    /// [`Self::expanded`] says.
    pub fn collapsible(mut self, collapsible: bool) -> Self {
        if let Self::Section {
            collapsible: current,
            ..
        } = &mut self
        {
            *current = collapsible;
        }
        self
    }

    /// For a section: collapsible, and unfolded or folded as the owner says.
    /// A press on the title band reports
    /// [`DynamicFormEvent::SectionToggled`] and changes nothing until the
    /// owner writes the new value here.
    pub fn expanded(mut self, expanded: bool) -> Self {
        if let Self::Section {
            collapsible,
            expanded: current,
            ..
        } = &mut self
        {
            *collapsible = true;
            *current = Some(expanded);
        }
        self
    }

    /// For a collapsible section: the text its title band shows while it is
    /// folded. An empty summary is none.
    pub fn summary(mut self, summary: impl Into<Arc<str>>) -> Self {
        if let Self::Section {
            summary: current, ..
        } = &mut self
        {
            let summary = summary.into();
            *current = (!summary.is_empty()).then_some(summary);
        }
        self
    }

    /// For a collapsible section: what it is for, above its rows, shown and
    /// hidden by a help button in its title band. An empty description is
    /// none.
    pub fn description(mut self, description: impl Into<Arc<str>>) -> Self {
        if let Self::Section {
            description: current,
            ..
        } = &mut self
        {
            let description = description.into();
            *current = (!description.is_empty()).then_some(description);
        }
        self
    }

    /// For a section with a [`Self::description`]: shown or hidden as the
    /// owner says. A press on the help button reports
    /// [`DynamicFormEvent::DescriptionToggled`] and changes nothing until
    /// the owner writes the new value here.
    pub fn description_open(mut self, open: bool) -> Self {
        if let Self::Section {
            description_open: current,
            ..
        } = &mut self
        {
            *current = Some(open);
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
    pub presentation: DynamicFormPresentation,
    /// The width of the names' column in logical pixels, for
    /// [`DynamicFormPresentation::Inspector`]: every row of the form shares
    /// it, so the controls line up section after section.
    pub label_column: f32,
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
    /// Sections the user folded, of those the form keeps the state of.
    #[doc(hidden)]
    pub(crate) folded: Vec<Arc<str>>,
    /// Sections whose description the user opened, likewise.
    #[doc(hidden)]
    pub(crate) described: Vec<Arc<str>>,
    /// The title bands and help buttons already observed.
    #[doc(hidden)]
    pub(crate) chrome_nodes: Vec<StableNodeId>,
}

/// The names' column of [`DynamicFormPresentation::Inspector`] until
/// [`DynamicForm::label_column`] says otherwise: a
/// [`PropertyGrid`](nana_ui_widgets::PropertyGrid)'s.
const LABEL_COLUMN: f32 = 96.0;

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
            presentation: DynamicFormPresentation::default(),
            label_column: LABEL_COLUMN,
            style,
            field_nodes: Vec::new(),
            control_nodes: Vec::new(),
            editor_identities: HashMap::new(),
            drafts: Vec::new(),
            settling: Vec::new(),
            folded: Vec::new(),
            described: Vec::new(),
            chrome_nodes: Vec::new(),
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

    pub fn presentation(mut self, presentation: DynamicFormPresentation) -> Self {
        self.presentation = presentation;
        self
    }

    /// The width of the names' column in
    /// [`DynamicFormPresentation::Inspector`]. A width that is not a
    /// positive number keeps the one there is.
    pub fn label_column(mut self, width: f32) -> Self {
        if width.is_finite() && width > 0.0 {
            self.label_column = width;
        }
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
    /// read-only `Text`; in [`DynamicFormPresentation::Inspector`] a toggle's
    /// is a `Checkbox` and a choice's a `Select`. `None` for a section, a
    /// text or an error row, and before the first assembly.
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

    /// Whether `section` is unfolded and whether its description shows: what
    /// its descriptor says, else what the user left. `None` when there is no
    /// such collapsible section.
    fn section_state(&self, section: &str) -> Option<SectionState> {
        self.fields.iter().find_map(|field| match field {
            DynamicFormField::Section {
                id,
                collapsible: true,
                expanded,
                description,
                description_open,
                ..
            } if id.as_ref() == section => Some(SectionState {
                expanded: expanded.unwrap_or_else(|| !holds(&self.folded, id)),
                owns_expanded: expanded.is_none(),
                described: description.is_some()
                    && description_open.unwrap_or_else(|| holds(&self.described, id)),
                owns_described: description_open.is_none(),
            }),
            _ => None,
        })
    }
}

fn holds(list: &[Arc<str>], id: &str) -> bool {
    list.iter().any(|held| held.as_ref() == id)
}

/// Put `id` in `list` or take it out.
fn hold(list: &mut Vec<Arc<str>>, id: &Arc<str>, held: bool) {
    list.retain(|other| other != id);
    if held {
        list.push(Arc::clone(id));
    }
}

#[derive(Clone, Copy)]
struct SectionState {
    expanded: bool,
    /// The form keeps `expanded`: the descriptor does not say.
    owns_expanded: bool,
    described: bool,
    owns_described: bool,
}

/// What the form's presentation gives every row.
#[derive(Clone, Copy)]
struct Look {
    presentation: DynamicFormPresentation,
    label_column: f32,
}

impl Look {
    fn inspector(self) -> bool {
        self.presentation == DynamicFormPresentation::Inspector
    }

    /// The gap between a section's rows.
    fn row_gap(self) -> f32 {
        if self.inspector() {
            nana_ui_core::space::XXS
        } else {
            nana_ui_core::space::SM
        }
    }
}

impl Default for DynamicForm {
    fn default() -> Self {
        Self::new([])
    }
}

impl ComponentView for DynamicForm {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::DYNAMIC_FORM.type_id);

    const BEHAVIOR: TypeBehavior<Self> = TypeBehavior {
        capabilities: Some(|caps| {
            // The first canceller to answer takes Escape, and a number field
            // of the form reverts itself before its draft is dropped. The form
            // exists before its fields, so it installs theirs first.
            nana_ui_widgets::install_number_input_capabilities(caps);
            caps.add_edit_canceller(DynamicForm::cancel_focused_draft);
        }),
        assembler: Some(DynamicForm::assemble),
        ..TypeBehavior::NONE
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
        self.presentation = next.presentation;
        self.label_column = next.label_column;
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
    Check(Entity<Checkbox>),
    Choice(Entity<Dropdown>),
    Pick(Entity<Select>),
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
            Self::Check(entity) => entity.stable_id(),
            Self::Choice(entity) => entity.stable_id(),
            Self::Pick(entity) => entity.stable_id(),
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

impl DynamicForm {
    /// Reconcile a form's keyed controls and relay their generic events to the
    /// form node. The method is public for hosts that create components by hand;
    /// normal view mounting invokes it through [`DynamicForm::BEHAVIOR`].
    pub fn assemble(
        cx: &mut AppContext,
        form: Entity<DynamicForm>,
    ) -> Result<bool, FrameworkError> {
        let snapshot = cx.read(form, Clone::clone)?;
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
                Some((Arc::clone(field), Self::editor_text(cx, node)?))
            })
            .collect();
        let live = Self::live_values(cx, &snapshot);
        // A row carries what its own assembly and its card's wrote into it.
        // Building on that, a row whose descriptor did not change is the
        // row it already was, and neither it nor its card is done again.
        let rows: HashMap<Arc<str>, SettingsRow> = previous_nodes
            .iter()
            .filter_map(|(field, root)| {
                let row = cx.view_entity::<SettingsRow>(*root)?;
                Some((Arc::clone(field), cx.read(row, Clone::clone).ok()?))
            })
            .collect();
        // So does a collapsible section's card.
        let cards: HashMap<Arc<str>, SettingsCollapsibleCard> = previous_nodes
            .iter()
            .filter_map(|(section, root)| {
                let card = cx.view_entity::<SettingsCollapsibleCard>(*root)?;
                Some((Arc::clone(section), cx.read(card, Clone::clone).ok()?))
            })
            .collect();
        // A row moves its control into a slot of its own when it has a
        // label column, and a title band its title, help button and rows
        // into its header and body. They are still this assembly's keyed
        // children, placed there: say so, or the mount below would pull
        // them back under the parent they were declared in.
        let placed: Vec<StableNodeId> = previous_controls
            .iter()
            .map(|(_, control)| *control)
            .chain(
                cards
                    .values()
                    .flat_map(|card| [card.summary, card.details, card.accessory])
                    .flatten(),
            )
            .collect();
        for node in placed {
            if let Some(parent) = cx.world().parent_id(node) {
                cx.place_assembled(node, parent)?;
            }
        }
        let look = Look {
            presentation: snapshot.presentation,
            label_column: snapshot.label_column,
        };
        let retained = |field: &DynamicFormField| Retained {
            live: live.get(field.id()),
            row: rows.get(field.id()),
            look,
        };
        let mut nodes = Vec::new();
        let mut controls = Vec::new();
        let mut identities = HashMap::new();
        let mut rows_to_assemble = Vec::new();
        let mut bands = Vec::new();

        let mut index = 0;
        cx.mount(form, |scope| {
            while index < snapshot.fields.len() {
                if let DynamicFormField::Section {
                    id,
                    label,
                    summary,
                    description,
                    ..
                } = &snapshot.fields[index]
                {
                    validate_key(id)?;
                    let start = index + 1;
                    let end = snapshot.fields[start..]
                        .iter()
                        .position(|field| matches!(field, DynamicFormField::Section { .. }))
                        .map(|offset| start + offset)
                        .unwrap_or(snapshot.fields.len());
                    let mut mounted = Vec::new();
                    let rows = |body: &mut AssemblyScope<'_>| {
                        for field in &snapshot.fields[start..end] {
                            mounted.push(mount_dynamic_field(body, field, retained(field))?);
                        }
                        Ok(())
                    };
                    let root = match snapshot.section_state(id) {
                        Some(state) => {
                            let band = mount_band(
                                scope,
                                BandText {
                                    id,
                                    label,
                                    summary: summary.as_ref(),
                                    description: description.as_ref(),
                                },
                                state,
                                look,
                                cards.get(id),
                                rows,
                            )?;
                            let root = band.card.stable_id();
                            bands.push(band);
                            root
                        }
                        None => scope
                            .with_child(id, SettingsCard::new(Arc::clone(label)), |section| {
                                section.with_child("body", Stack::column(look.row_gap()), rows)?;
                                Ok(())
                            })?
                            .stable_id(),
                    };
                    nodes.push((Arc::clone(id), root));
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
            cx.update_component(Entity::<SettingsRow>::from_stable_id(row), |row, _| {
                row.control = Some(control);
            })?;
            SettingsRow::assemble(cx, Entity::<SettingsRow>::from_stable_id(row))?;
        }

        // A title band takes its slots, and is observed once.
        let observed: std::collections::HashSet<StableNodeId> =
            snapshot.chrome_nodes.iter().copied().collect();
        let mut chrome = Vec::new();
        for band in &bands {
            let help = band.help.map(|help| help.stable_id());
            if !band.settled {
                cx.update_component(band.card, |card, _| {
                    card.summary = Some(band.summary);
                    card.details = Some(band.details);
                    card.accessory = help;
                })?;
                SettingsCollapsibleCard::assemble(cx, band.card)?;
            }
            chrome.push(band.card.stable_id());
            if !observed.contains(&band.card.stable_id()) {
                observe_band(cx, band.card, form, Arc::clone(&band.section))?;
            }
            if let Some(button) = band.help {
                chrome.push(button.stable_id());
                if !observed.contains(&button.stable_id()) {
                    observe_help(cx, button, form, Arc::clone(&band.section))?;
                }
            }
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
                    ScrubField::assemble(cx, scrub)?;
                }
                FormControl::Color(color) => {
                    ColorField::assemble(cx, color)?;
                }
                _ => {}
            }
            let field = Arc::clone(field);
            let observer = form;
            install_dynamic_observer(cx, *control, observer, field)?;
        }

        for (field, control, identity) in &controls {
            if control.is_editor()
                && previous_identities
                    .get(field)
                    .is_some_and(|previous| previous != identity)
            {
                cx.clear_text_history(control.node())?;
            }
        }

        let next_controls: Vec<(Arc<str>, StableNodeId)> = controls
            .iter()
            .map(|(field, control, _)| (Arc::clone(field), control.node()))
            .collect();
        let changed = previous_nodes != nodes || previous_controls != next_controls;
        cx.update_component(form, |form, cx| {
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
            // What the user left belongs to a section that is still there
            // and still leaves it to the form.
            let folded = std::mem::take(&mut form.folded);
            form.folded = folded
                .into_iter()
                .filter(|section| {
                    form.section_state(section)
                        .is_some_and(|state| state.owns_expanded)
                })
                .collect();
            let described = std::mem::take(&mut form.described);
            form.described = described
                .into_iter()
                .filter(|section| {
                    form.section_state(section)
                        .is_some_and(|state| state.owns_described)
                })
                .collect();
            form.chrome_nodes = chrome;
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
    pub fn cancel_focused_draft(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        let Some(focused) = cx.world().focused(document) else {
            return Ok(false);
        };
        let mut ancestor = cx.world().parent_id(focused);
        let form = loop {
            let Some(node) = ancestor else {
                return Ok(false);
            };
            if let Some(form) = cx.view_entity::<DynamicForm>(node) {
                break form;
            }
            ancestor = cx.world().parent_id(node);
        };
        let reverted = cx.update_component(form, |form, _| {
            let field = form
                .control_nodes
                .iter()
                .find(|(_, node)| *node == focused)
                .map(|(field, _)| Arc::clone(field));
            field.is_some_and(|field| form.drop_draft(&field))
        })?;
        if reverted {
            Self::assemble(cx, form)?;
        }
        Ok(reverted)
    }

    /// The text a `TextInput` or `TextArea` holds now.
    fn editor_text(cx: &AppContext, node: StableNodeId) -> Option<String> {
        if let Some(input) = cx.view_entity::<TextInput>(node) {
            return cx.read(input, |input| input.state.value.to_string()).ok();
        }
        let area = cx.view_entity::<TextArea>(node)?;
        cx.read(area, |area| area.state.value.to_string()).ok()
    }

    /// The value of every control the user is in the middle of changing.
    fn live_values(cx: &AppContext, form: &DynamicForm) -> HashMap<Arc<str>, LiveValue> {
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
                } if form.has_draft(id) => Self::editor_text(cx, node).map(LiveValue::Text),
                DynamicFormField::Number { .. } => cx
                    .view_entity::<ScrubField>(node)
                    .and_then(|scrub| {
                        cx.read(scrub, |scrub| (!scrub.is_idle()).then_some(scrub.value))
                            .ok()
                            .flatten()
                    })
                    .map(LiveValue::Number),
                DynamicFormField::Color { .. } => cx
                    .view_entity::<ColorField>(node)
                    .and_then(|color| {
                        cx.read(color, |color| color.opened.then_some(color.value))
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
    look: Look,
}

/// What a collapsible section's title band says.
#[derive(Clone, Copy)]
struct BandText<'a> {
    id: &'a Arc<str>,
    label: &'a Arc<str>,
    summary: Option<&'a Arc<str>>,
    description: Option<&'a Arc<str>>,
}

/// A collapsible section as one assembly mounted it.
struct Band {
    section: Arc<str>,
    card: Entity<SettingsCollapsibleCard>,
    summary: StableNodeId,
    details: StableNodeId,
    help: Option<Entity<IconButton>>,
    /// The card is as the last assembly left it, slots included.
    settled: bool,
}

/// A collapsible section: the card, in its title band the title, the summary
/// while folded and the help button, and under the band the description
/// while shown and the rows `rows` mounts.
fn mount_band(
    scope: &mut AssemblyScope<'_>,
    text: BandText<'_>,
    state: SectionState,
    look: Look,
    existing: Option<&SettingsCollapsibleCard>,
    rows: impl FnOnce(&mut AssemblyScope<'_>) -> Result<(), FrameworkError>,
) -> Result<Band, FrameworkError> {
    // The card's own assembly wrote its header and body into it: build on
    // those, as a row is built on its slots.
    let mut next = existing
        .cloned()
        .unwrap_or_else(|| SettingsCollapsibleCard::new(state.expanded));
    next.expanded = state.expanded;
    next.header_chrome = CollapsibleHeaderChrome::Band;
    next.disclosure_placement = DisclosurePlacement::Leading;
    next.size = if look.inspector() {
        ControlSize::Small
    } else {
        ControlSize::Medium
    };
    next.accessible_name = Some(Arc::clone(text.label));
    if text.description.is_none() {
        next.accessory = None;
    }
    let unchanged = existing.is_some_and(|existing| *existing == next);
    let about = Arc::clone(&scope.framework_strings().dynamic_form_about);
    let mut slots = None;
    let card = scope.with_child(text.id, next, |section| {
        // The card gives its summary slot the header's width and its text
        // colour, and hides its details while folded: say the same here, so
        // neither writes over the other.
        let mut style = Stack::bar(nana_ui_core::space::SM).node_style();
        style.set_foreground(Some(SemanticColorRole::Text));
        let layout = Arc::make_mut(&mut style.layout);
        layout.width = Some(LengthSpec::Fill);
        layout.flex_grow = Some(1.0);
        let bar = Stack::bar(nana_ui_core::space::SM).style(style);
        let mut under = Stack::column(look.row_gap());
        under.layout_mut().hidden = !state.expanded;
        let summary = section.with_child("summary", bar, |band| {
            band.child(
                "title",
                Text::new(text.label.to_string()).text_weight(TextWeight::Medium),
            )?;
            if let Some(summary) = text.summary {
                let mut note = Text::new(summary.to_string());
                note.style.set_foreground(Some(SemanticColorRole::Muted));
                Arc::make_mut(&mut note.style.layout).hidden = state.expanded;
                band.child("note", note)?;
            }
            Ok(())
        })?;
        let help = match text.description {
            Some(_) => Some(
                section.child(
                    "help",
                    IconButton::new(Icons::HelpCircle, about)
                        .compact(true)
                        .selected(state.described),
                )?,
            ),
            None => None,
        };
        let details = section.with_child("details", under, |details| {
            if let Some(description) = text.description {
                let mut about = Text::new(description.to_string());
                about.style.set_foreground(Some(SemanticColorRole::Muted));
                Arc::make_mut(&mut about.style.layout).hidden = !state.described;
                details.child("description", about)?;
            }
            details.with_child("body", Stack::column(look.row_gap()), rows)?;
            Ok(())
        })?;
        slots = Some((summary.stable_id(), details.stable_id(), help));
        Ok(())
    })?;
    let (summary, details, help) = slots.ok_or(FrameworkError::InvalidInput)?;
    let settled = unchanged
        && existing.is_some_and(|existing| {
            existing.summary == Some(summary)
                && existing.details == Some(details)
                && existing.accessory == help.map(|help| help.stable_id())
        });
    Ok(Band {
        section: Arc::clone(text.id),
        card,
        summary,
        details,
        help,
        settled,
    })
}

/// A press on a section's title band: the form keeps the new state when the
/// descriptor leaves it to the form, and the band then shows what holds.
fn observe_band(
    context: &mut AppContext,
    card: Entity<SettingsCollapsibleCard>,
    observer: Entity<DynamicForm>,
    section: Arc<str>,
) -> Result<(), FrameworkError> {
    context.observe(
        card,
        observer,
        move |form: &mut DynamicForm,
              event: &ToggleChanged,
              cx: &mut ViewContext<'_, DynamicForm>| {
            if form
                .section_state(&section)
                .is_some_and(|state| state.owns_expanded)
            {
                hold(&mut form.folded, &section, !event.checked);
            }
            cx.emit(DynamicFormEvent::SectionToggled {
                section: section.clone(),
                expanded: event.checked,
            });
            cx.reassemble();
        },
    )
}

/// A press on a section's help button, likewise for its description.
fn observe_help(
    context: &mut AppContext,
    button: Entity<IconButton>,
    observer: Entity<DynamicForm>,
    section: Arc<str>,
) -> Result<(), FrameworkError> {
    context.observe(
        button,
        observer,
        move |form: &mut DynamicForm, _: &Activate, cx: &mut ViewContext<'_, DynamicForm>| {
            let Some(state) = form.section_state(&section) else {
                return;
            };
            let open = !state.described;
            if state.owns_described {
                hold(&mut form.described, &section, open);
            }
            cx.emit(DynamicFormEvent::DescriptionToggled {
                section: section.clone(),
                open,
            });
            cx.reassemble();
        },
    )
}

fn mount_dynamic_field(
    scope: &mut AssemblyScope<'_>,
    field: &DynamicFormField,
    retained: Retained<'_>,
) -> Result<MountedField, FrameworkError> {
    let Retained { live, look, .. } = retained;
    let small = look.inspector().then_some(ControlSize::Small);
    validate_key(field.id())?;
    let id = field.id().clone();
    match field {
        DynamicFormField::Toggle {
            label,
            checked,
            disabled,
            ..
        } => {
            if look.inspector() {
                // The row names it, as it names every other control.
                let check = Checkbox::new("", *checked)
                    .size(ControlSize::Small)
                    .disabled(*disabled);
                return mount_settings_control(
                    scope,
                    id,
                    RowText {
                        label,
                        hint: &None,
                        stacked: false,
                    },
                    None,
                    retained,
                    check,
                    FormControl::Check,
                );
            }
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
            let mut button = Button::new(label.to_string())
                .kind(kind)
                .disabled(!*enabled);
            if let Some(size) = small {
                button = button.size(size);
            }
            let view = scope.child(&id, button)?;
            Ok(MountedField::interactive(id, FormControl::Action(view)))
        }
        DynamicFormField::Choice {
            label,
            selected,
            options,
            disabled,
            hint,
            stacked,
            ..
        } => {
            let text = RowText {
                label,
                hint,
                stacked: *stacked,
            };
            let auto = Arc::clone(&scope.framework_strings().dynamic_form_auto);
            if look.inspector() {
                let mut select = Select::new(Some(selected.clone()))
                    .options(options.iter().map(|option| {
                        SelectOption::new(option.value.clone(), option.label.clone())
                            .disabled(option.disabled)
                    }))
                    .size(ControlSize::Small)
                    .disabled(*disabled)
                    .placeholder(auto);
                fill(&mut select.style);
                return mount_settings_control(
                    scope,
                    id,
                    text,
                    None,
                    retained,
                    select,
                    FormControl::Pick,
                );
            }
            let dropdown = Dropdown::single(Some(selected.clone()))
                .options(options.iter().map(|option| {
                    DropdownOption::new(option.value.clone(), option.label.clone())
                        .disabled(option.disabled)
                }))
                .disabled(*disabled)
                .placeholder(auto);
            mount_settings_control(
                scope,
                id,
                text,
                None,
                retained,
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
            stacked,
            ..
        } => {
            let text = RowText {
                label,
                hint,
                stacked: *stacked,
            };
            let value = match live {
                Some(LiveValue::Text(draft)) => draft,
                _ => value,
            };
            if *multiline {
                let editor = TextArea::new(value.clone()).disabled(*disabled);
                mount_settings_control(
                    scope,
                    id,
                    text,
                    identity.clone(),
                    retained,
                    editor,
                    FormControl::Multiline,
                )
            } else {
                let mut editor = TextInput::new(value.clone())
                    .secure(*secure)
                    .disabled(*disabled);
                if let Some(size) = small {
                    editor = editor.size(size);
                    fill(&mut editor.style);
                }
                mount_settings_control(
                    scope,
                    id,
                    text,
                    identity.clone(),
                    retained,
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
            stacked,
            ..
        } => {
            let mut scrub = ScrubField::new(0.0)
                .with_continuous(*continuous)
                .disabled(*disabled);
            if let Some(size) = small {
                scrub = scrub.size(size);
                fill(&mut scrub.style);
            }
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
                RowText {
                    label,
                    hint,
                    stacked: *stacked,
                },
                None,
                retained,
                scrub,
                FormControl::Number,
            )
        }
        DynamicFormField::Color {
            label,
            value,
            disabled,
            hint,
            stacked,
            ..
        } => {
            let value = match live {
                // An open picker keeps the colour it reached.
                Some(LiveValue::Color(value)) => *value,
                _ => *value,
            };
            let mut color = ColorField::new(value)
                .label(label.clone())
                .disabled(*disabled);
            if let Some(size) = small {
                color = color.size(size);
                fill(&mut color.style);
            }
            mount_settings_control(
                scope,
                id,
                RowText {
                    label,
                    hint,
                    stacked: *stacked,
                },
                None,
                retained,
                color,
                FormControl::Color,
            )
        }
        DynamicFormField::Readout {
            label,
            value,
            hint,
            stacked,
            ..
        } => {
            let mut text = Text::new(value.to_string());
            if look.inspector() {
                fill(&mut text.style);
            }
            mount_settings_control(
                scope,
                id,
                RowText {
                    label,
                    hint,
                    stacked: *stacked,
                },
                None,
                retained,
                text,
                FormControl::Readout,
            )
        }
        DynamicFormField::Section { .. } => Err(FrameworkError::InvalidInput),
    }
}

/// A control that reaches the end of its row: it grows from nothing into the
/// room the row leaves, and stretches when it is stacked under its name.
fn fill(style: &mut NodeStyle) {
    let layout = Arc::make_mut(&mut style.layout);
    layout.width = None;
    layout.min_width = Some(LengthSpec::Px(0.0));
    layout.flex_basis = Some(LengthSpec::Px(0.0));
    layout.flex_grow = Some(1.0);
    layout.flex_shrink = Some(1.0);
    layout.align_self = Some(nana_ui_core::AlignSpec::Stretch);
}

/// What a row says and whether its control goes under its name.
#[derive(Clone, Copy)]
struct RowText<'a> {
    label: &'a Arc<str>,
    hint: &'a Option<Arc<str>>,
    stacked: bool,
}

fn mount_settings_control<C: ComponentView>(
    scope: &mut AssemblyScope<'_>,
    id: Arc<str>,
    text: RowText<'_>,
    identity: Option<Arc<str>>,
    retained: Retained<'_>,
    editor: C,
    control: fn(Entity<C>) -> FormControl,
) -> Result<MountedField, FrameworkError> {
    let existing = retained.row;
    let mut described = SettingsRow::new(text.label.clone());
    described.stacked = text.stacked;
    if retained.look.inspector() {
        // No hint, no line for one: the row is only as tall as its control.
        described.hint = text.hint.clone().filter(|hint| !hint.is_empty());
        // An inspector's row: the names in the form's column, a hint behind
        // its help button, and never shorter than a small control.
        described.label_column = Some(retained.look.label_column);
        described.hint_placement = Some(HintPlacement::Help);
        described
            .style
            .set_control_height(Some(ControlHeight::Min(ControlSize::Small)));
    } else {
        // A settings row keeps its hint's line, with a hint or without.
        described.hint = Some(text.hint.clone().unwrap_or_default());
        described.stack_below = Some(900.0);
    }
    let next = match existing {
        Some(existing) => {
            let mut next = existing.clone();
            next.label = described.label;
            next.hint = described.hint;
            next.hint_placement = described.hint_placement;
            next.stacked = described.stacked;
            next.stack_below = described.stack_below;
            next.auto_stack = described.auto_stack;
            next.label_column = described.label_column;
            next.style = described.style;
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
        FormControl::Check(source) => {
            context.observe(source, observer, move |_, event: &ToggleChanged, cx| {
                cx.emit(DynamicFormEvent::Toggle {
                    field: field.clone(),
                    checked: event.checked,
                });
            })
        }
        FormControl::Pick(source) => {
            context.observe(source, observer, move |_, event: &SelectChanged, cx| {
                cx.emit(DynamicFormEvent::Select {
                    field: field.clone(),
                    value: event.value.clone(),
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
    use nana_ui_runtime::{HeadlessInput, LayoutBox, LayoutViewport};

    fn new_context() -> AppContext {
        let mut context = AppContext::new();
        crate::register_builtins(&mut context);
        context
    }

    struct Mounted {
        context: AppContext,
        document: DocumentId,
        form: Entity<DynamicForm>,
        events: Arc<Mutex<Vec<DynamicFormEvent>>>,
    }

    impl Mounted {
        fn new(fields: impl IntoIterator<Item = DynamicFormField>) -> Self {
            Self::with(DynamicForm::new(fields))
        }

        fn with(form: DynamicForm) -> Self {
            let mut context = new_context();
            let document = DocumentId::new(1).unwrap();
            let root = context
                .create_component(document, Stack::fill_column(4.0))
                .unwrap();
            let form = context.create_component(document, form).unwrap();
            context.append_child(root, form).unwrap();
            DynamicForm::assemble(&mut context, form).unwrap();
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
            self.set_form(DynamicForm::new(fields));
        }

        fn set_form(&mut self, form: DynamicForm) {
            self.context.set_component(self.form, form).unwrap();
        }

        /// The node `id` names in the descriptors: a field's row, or the
        /// control of a field that has no row, or a section's card.
        fn root(&self, id: &str) -> StableNodeId {
            self.context
                .read(self.form, |form| {
                    form.field_nodes()
                        .iter()
                        .find(|(field, _)| field.as_ref() == id)
                        .map(|(_, node)| *node)
                })
                .unwrap()
                .unwrap_or_else(|| panic!("no node for {id}"))
        }

        fn bounds(&self, node: StableNodeId) -> LayoutBox {
            self.context.world().layout_box(node).unwrap()
        }

        fn band(&self, section: &str) -> Entity<SettingsCollapsibleCard> {
            Entity::from_stable_id(self.root(section))
        }

        fn unfolded(&self, section: &str) -> bool {
            self.context
                .read(self.band(section), |card| card.expanded)
                .unwrap()
        }

        /// A part of a section's band by its keys from the card down, and
        /// whether it is laid out.
        fn band_part(&self, section: &str, path: &[&str]) -> Option<(StableNodeId, bool)> {
            let mut node = self.root(section);
            for key in path {
                node = self.context.assembled_child(node, key)?;
            }
            let hidden = self.context.world().node_style(node)?.layout.hidden;
            Some((node, !hidden))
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
            DynamicForm::editor_text(&self.context, self.control(field)).unwrap()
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
        let mut context = new_context();
        let document = DocumentId::new(1).unwrap();
        let form = context
            .create_component(
                document,
                DynamicForm::new([DynamicFormField::field("name", "名称", "old")]),
            )
            .unwrap();
        DynamicForm::assemble(&mut context, form).unwrap();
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
        ScrubField::begin_edit(&mut form.context, scrub).unwrap();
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
        // The same fields as an inspector, in sections that fold.
        fn build(count: usize, changed: f64, inspector: bool) -> DynamicForm {
            if !inspector {
                return DynamicForm::new(fields(count, changed));
            }
            DynamicForm::new(fields(count, changed).map(|field| {
                match field {
                    section @ DynamicFormField::Section { .. } => section
                        .collapsible(true)
                        .summary("二十项")
                        .description("这一组是什么"),
                    field => field,
                }
            }))
            .presentation(DynamicFormPresentation::Inspector)
        }
        // How many nodes one changed number touches in a form of `count`.
        fn touched(count: usize, inspector: bool) -> usize {
            let mut form = Mounted::with(build(count, 76.0, inspector));
            let total = form.context.take_system_work().counters().entities_total;
            assert!(total > 4 * count, "{count} fields are {total} nodes");

            // the same descriptors again: nothing to do
            form.set_form(build(count, 76.0, inspector));
            form.layout();
            let idle = form.context.take_system_work();
            assert_eq!(idle.counters().entities_changed, 0);

            form.set_form(build(count, 80.0, inspector));
            form.layout();
            assert_eq!(form.number_of("f76"), 80.0);
            form.context.take_system_work().counters().entities_changed
        }

        for inspector in [false, true] {
            let small = touched(100, inspector);
            let large = touched(400, inspector);
            // the field, the parts that show its value, and their ancestors
            assert!((1..=12).contains(&small), "{small} nodes changed");
            assert_eq!(large, small, "the cost does not grow with the form");
        }
    }

    fn every_kind() -> Vec<DynamicFormField> {
        vec![
            DynamicFormField::section("group", "分组"),
            DynamicFormField::toggle("on", "启用", true),
            DynamicFormField::choice(
                "mode",
                "模式",
                "a",
                [
                    DynamicFormOption::new("a", "甲"),
                    DynamicFormOption::new("b", "乙"),
                ],
            ),
            DynamicFormField::field("name", "名称", "x"),
            DynamicFormField::number("count", "数量", 1.0),
            DynamicFormField::color("tint", "颜色", [1.0, 0.0, 0.0, 1.0]),
            DynamicFormField::readout("size", "大小", "12 KB"),
            DynamicFormField::action("go", "执行"),
        ]
    }

    fn inspector(fields: impl IntoIterator<Item = DynamicFormField>) -> DynamicForm {
        DynamicForm::new(fields).presentation(DynamicFormPresentation::Inspector)
    }

    #[test]
    fn the_presentation_picks_the_controls_and_keeps_the_ids_and_the_events() {
        const IDS: [&str; 7] = ["on", "mode", "name", "count", "tint", "size", "go"];
        let mut form = Mounted::new(every_kind());
        let is = |form: &Mounted, field: &str| {
            let node = form.control(field);
            let cx = &form.context;
            (
                cx.view_entity::<Switch>(node).is_some(),
                cx.view_entity::<Checkbox>(node).is_some(),
                cx.view_entity::<Dropdown>(node).is_some(),
                cx.view_entity::<Select>(node).is_some(),
            )
        };
        assert_eq!(is(&form, "on"), (true, false, false, false));
        assert_eq!(is(&form, "mode"), (false, false, true, false));
        // a switch is its own row; every other control has one
        assert_eq!(form.root("on"), form.control("on"));

        form.set_form(inspector(every_kind()));
        form.layout();
        assert_eq!(is(&form, "on"), (false, true, false, false));
        assert_eq!(is(&form, "mode"), (false, false, false, true));
        let cx = &form.context;
        for field in IDS {
            form.control(field);
        }
        // the row names the checkbox, which says nothing itself
        assert!(cx.world().labelled_by(form.control("on")).is_some());
        let small = ControlSize::Small;
        let input = Entity::<TextInput>::from_stable_id(form.control("name"));
        assert_eq!(cx.read(input, |input| input.size).unwrap(), small);
        let scrub = Entity::<ScrubField>::from_stable_id(form.control("count"));
        assert_eq!(cx.read(scrub, |scrub| scrub.size).unwrap(), small);
        let color = Entity::<ColorField>::from_stable_id(form.control("tint"));
        assert_eq!(cx.read(color, |color| color.size).unwrap(), small);
        let button = Entity::<Button>::from_stable_id(form.control("go"));
        assert_eq!(cx.read(button, |button| button.size).unwrap(), small);

        // the same events from the other controls
        let check = Entity::<Checkbox>::from_stable_id(form.control("on"));
        let select = Entity::<Select>::from_stable_id(form.control("mode"));
        form.context.activate_node(check.stable_id()).unwrap();
        form.context
            .update_component(select, |_, view| {
                view.emit(SelectChanged { value: "b".into() });
            })
            .unwrap();
        assert_eq!(
            form.heard(),
            [
                DynamicFormEvent::Toggle {
                    field: "on".into(),
                    checked: false,
                },
                DynamicFormEvent::Select {
                    field: "mode".into(),
                    value: "b".into(),
                },
            ]
        );

        form.set(every_kind());
        assert_eq!(is(&form, "on"), (true, false, false, false));
        assert_eq!(is(&form, "mode"), (false, false, true, false));
    }

    #[test]
    fn inspector_rows_share_the_label_column_and_a_small_controls_height() {
        let fields = || {
            [
                DynamicFormField::section("group", "分组"),
                DynamicFormField::number("count", "数量", 1.0),
                DynamicFormField::field("name", "一个长得放不下的名称", "x"),
                DynamicFormField::readout("size", "大小", "12 KB"),
                DynamicFormField::field("note", "备注", "x").stacked(true),
            ]
        };
        let mut form = Mounted::with(inspector(fields()));
        let lefts =
            |form: &Mounted| ["count", "name", "size"].map(|f| form.bounds(form.control(f)).x);
        let before = lefts(&form);
        assert_eq!(before[0], before[1]);
        assert_eq!(before[0], before[2]);

        // an update that changes no row leaves every control where it was
        form.set_form(inspector(fields()).label("同一份"));
        form.layout();
        assert_eq!(lefts(&form), before);

        // a row is as tall as its small control, and one of text no shorter
        let count = form.bounds(form.control("count"));
        assert_eq!(form.bounds(form.root("count")).height, count.height);
        assert_eq!(form.bounds(form.root("size")).height, count.height);
        // the names' column ends where the controls begin
        let row = form.bounds(form.root("count"));
        assert!(count.x - row.x >= LABEL_COLUMN);
        assert_eq!(count.x + count.width, row.x + row.width);

        // stacked: under its name, from the row's left edge to its right
        let note = form.bounds(form.control("note"));
        let note_row = form.bounds(form.root("note"));
        assert_eq!(note.x, note_row.x);
        assert_eq!(note.width, note_row.width);
        assert!(note.y > note_row.y);

        form.set_form(inspector(fields()).label_column(LABEL_COLUMN + 40.0));
        form.layout();
        let after = lefts(&form);
        for (before, after) in before.into_iter().zip(after) {
            assert_eq!(after - before, 40.0);
        }
    }

    fn folds(told: Option<bool>) -> [DynamicFormField; 4] {
        let mut section = DynamicFormField::section("told", "听应用的").collapsible(true);
        if let Some(expanded) = told {
            section = section.expanded(expanded);
        }
        [
            DynamicFormField::section("own", "自己记着")
                .collapsible(true)
                .summary("一项"),
            DynamicFormField::number("a", "甲", 1.0),
            section,
            DynamicFormField::number("b", "乙", 2.0),
        ]
    }

    fn toggled(section: &str, expanded: bool) -> DynamicFormEvent {
        DynamicFormEvent::SectionToggled {
            section: section.into(),
            expanded,
        }
    }

    #[test]
    fn a_section_folds_as_its_descriptor_says_or_else_as_the_user_left_it() {
        let mut form = Mounted::new(folds(Some(true)));
        let controls = ["a", "b"].map(|field| form.control(field));
        assert!(form.unfolded("own") && form.unfolded("told"));
        // the summary is for the folded band
        let note = |form: &Mounted| form.band_part("own", &["summary", "note"]).unwrap().1;
        assert!(!note(&form));

        // told by the descriptor: a press asks, and nothing changes
        let told = form.band("told");
        SettingsCollapsibleCard::activate(&mut form.context, told).unwrap();
        assert_eq!(form.heard(), [toggled("told", false)]);
        assert!(form.unfolded("told"));
        form.set(folds(Some(false)));
        assert!(!form.unfolded("told"));
        assert_eq!(form.heard(), []);

        // left to the form: a press folds it, and an update leaves it folded
        let own = form.band("own");
        SettingsCollapsibleCard::activate(&mut form.context, own).unwrap();
        assert_eq!(form.heard(), [toggled("own", false)]);
        assert!(!form.unfolded("own"));
        assert!(note(&form));
        form.set(folds(Some(false)));
        assert!(!form.unfolded("own"));
        SettingsCollapsibleCard::activate(&mut form.context, own).unwrap();
        assert_eq!(form.heard(), [toggled("own", true)]);
        assert!(form.unfolded("own"));
        assert!(!note(&form));

        // a section the descriptor stops telling starts unfolded again
        form.set(folds(None));
        assert!(form.unfolded("told"));
        // through all of it the band kept its title and the body its rows
        let card = form.context.read(own, Clone::clone).unwrap();
        let parent = |node: Option<StableNodeId>| form.context.world().parent_id(node.unwrap());
        assert_eq!(parent(card.summary), card.header);
        assert_eq!(parent(card.details), card.body);
        // folding never replaced a control
        assert_eq!(["a", "b"].map(|field| form.control(field)), controls);
        assert_eq!(form.band("own"), own);
    }

    #[test]
    fn a_folded_sections_fields_take_no_focus() {
        let fields = |expanded: bool| {
            [
                DynamicFormField::section("first", "一").expanded(expanded),
                DynamicFormField::field("inside", "里面", "x"),
                DynamicFormField::section("second", "二"),
                DynamicFormField::field("outside", "外面", "y"),
            ]
        };
        // Every node Tab reaches, going round once.
        fn reached(form: &mut Mounted) -> Vec<StableNodeId> {
            let mut input = HeadlessInput::bind(&mut form.context, form.document);
            let mut reached = Vec::new();
            for _ in 0..8 {
                input
                    .press(&mut form.context, key("Tab"), None, None)
                    .unwrap();
                reached.extend(form.context.world().focused(form.document));
            }
            reached
        }
        let mut form = Mounted::with(inspector(fields(true)));
        let (inside, outside) = (form.control("inside"), form.control("outside"));
        let open = reached(&mut form);
        assert!(open.contains(&inside) && open.contains(&outside));

        form.set_form(inspector(fields(false)));
        form.layout();
        let folded = reached(&mut form);
        assert!(!folded.contains(&inside));
        assert!(folded.contains(&outside));
        // the band itself stays reachable, to unfold it
        assert!(folded.contains(&form.root("first")));
    }

    #[test]
    fn a_sections_description_opens_and_closes_under_its_help_button() {
        let fields = |told: Option<bool>, described: bool| {
            let mut section = DynamicFormField::section("group", "分组").collapsible(true);
            if described {
                section = section.description("这一组是做什么的");
            }
            if let Some(open) = told {
                section = section.description_open(open);
            }
            [section, DynamicFormField::number("a", "甲", 1.0)]
        };
        let described = |open: bool| DynamicFormEvent::DescriptionToggled {
            section: "group".into(),
            open,
        };
        let shown = |form: &Mounted| {
            form.band_part("group", &["details", "description"])
                .unwrap()
                .1
        };
        let press = |form: &mut Mounted| {
            let (help, _) = form.band_part("group", &["help"]).unwrap();
            form.context
                .activate_icon_button(Entity::from_stable_id(help))
                .unwrap();
        };

        // left to the form: closed, and each press flips it
        let mut form = Mounted::new(fields(None, true));
        assert!(!shown(&form));
        press(&mut form);
        assert_eq!(form.heard(), [described(true)]);
        assert!(shown(&form));
        form.set(fields(None, true));
        assert!(shown(&form), "an update keeps it open");
        // the help button is not the band: the section did not fold
        assert!(form.unfolded("group"));
        press(&mut form);
        assert_eq!(form.heard(), [described(false)]);
        assert!(!shown(&form));

        // told by the descriptor: a press asks, and nothing changes
        form.set(fields(Some(false), true));
        press(&mut form);
        assert_eq!(form.heard(), [described(true)]);
        assert!(!shown(&form));
        form.set(fields(Some(true), true));
        assert!(shown(&form));

        // no description, no help button
        form.set(fields(None, false));
        assert!(form.band_part("group", &["help"]).is_none());
        assert!(
            form.band_part("group", &["details", "description"])
                .is_none()
        );
        let accessory = form
            .context
            .read(form.band("group"), |card| card.accessory)
            .unwrap();
        assert_eq!(accessory, None);
    }
}
