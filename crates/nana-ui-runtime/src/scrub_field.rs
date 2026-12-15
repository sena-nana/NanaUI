//! Drag-to-scrub number field (#338): the dense value field of professional
//! tools' property panels. Pressing on it and dragging sideways changes the
//! value — Ctrl (Cmd) finer, Shift coarser — with [`ScrubInput`] while the
//! drag lasts and one [`ScrubChanged`] when it ends, so an application keeps
//! only the commit in its undo history. A press that does not move, Enter or
//! Space switch the field to typing: an assembled [`NumberInput`] takes the
//! focus with its text selected; Enter or leaving commits, Escape reverts.
//! Arrow keys step a focused field. A field showing values that differ across
//! several objects is [`ScrubField::mixed`]: it shows a dash until a drag,
//! a step or a typed number sets them all.

use std::sync::Arc;

use nana_ui_core::{
    AlignSpec, ControlSize, CursorSpec, DisplaySpec, FlexDirection, JustifySpec, LengthSpec,
    NumberFieldSpec, SemanticColorRole,
};

use crate::view_components::{NumberChanged, NumberInput, Text, project_common};
use crate::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentView, DocumentId, Entity,
    FocusWithinChanged, FrameworkError, InteractionState, MutationQueue, NodeKind, NodePointer,
    NodePointerHooks, NodeStyle, NodeWheel, RangeAdjustment, StableNodeId, TextContent, UiWorld,
};

/// A press that moves less than this is a click, px.
const CLICK_SLOP: f32 = nana_ui_core::space::XXS;
/// Ctrl (Cmd) drags this much finer, Shift this much coarser.
const FINE: f64 = 0.1;
const COARSE: f64 = 10.0;
/// What a mixed field shows.
const MIXED: &str = "—";

/// The value while a drag is in progress.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrubInput {
    pub value: f64,
}

/// A committed value: the end of a drag, a step, or a typed number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrubChanged {
    pub value: f64,
}

/// A drag started (`true`) or ended (`false`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrubDragging {
    pub dragging: bool,
}

/// A press held on the field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ScrubDrag {
    origin: f32,
    last: f32,
    /// The unrounded value the drag has reached.
    raw: f64,
    start: f64,
    moved: bool,
}

/// The assembled parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScrubParts {
    pub(crate) label: StableNodeId,
    pub(crate) value: StableNodeId,
    pub(crate) input: StableNodeId,
}

/// A number field changed by dragging across it; see the module docs.
#[derive(Debug, Clone, PartialEq)]
pub struct ScrubField {
    pub value: f64,
    /// Showing several differing values: a dash until the next change.
    pub mixed: bool,
    /// Bounds and display precision; `step` is what an arrow key moves.
    pub spec: NumberFieldSpec,
    /// Value change per pixel dragged; `None` moves one `step` per pixel.
    pub drag_rate: Option<f64>,
    /// Text before the value, e.g. `X`.
    pub label: Option<Arc<str>>,
    /// Text after the value, e.g. `px` or `°`.
    pub unit: Option<Arc<str>>,
    pub size: ControlSize,
    pub disabled: bool,
    /// Typing a value: the assembled number input is shown and focused.
    pub editing: bool,
    /// Continuous numeric mode: committed values are clamped to bounds without
    /// snapping to display `precision`, while [`Self::display_value`] still
    /// formats at `precision`.
    pub continuous: bool,
    pub style: NodeStyle,
    pub(crate) drag: Option<ScrubDrag>,
}

impl ScrubField {
    pub fn new(value: f64) -> Self {
        Self {
            value,
            mixed: false,
            spec: NumberFieldSpec::default(),
            drag_rate: None,
            label: None,
            unit: None,
            size: ControlSize::Medium,
            disabled: false,
            editing: false,
            continuous: false,
            style: field_style(ControlSize::Medium),
            drag: None,
        }
    }

    /// A continuous scrub field. Committed values are clamped to bounds
    /// without rounding to display `precision`; [`Self::display_value`] still
    /// formats at `precision`, and fine drags keep sub-display increments.
    pub fn continuous(value: f64) -> Self {
        let mut field = Self::new(0.0);
        field.continuous = true;
        field.value = field.normalize(value);
        field
    }

    /// Toggle [`Self::continuous`] mode.
    pub fn with_continuous(mut self, continuous: bool) -> Self {
        self.continuous = continuous;
        self
    }

    /// Replaces the node style wholesale.
    ///
    /// Builders that derive layout from other props (such as `size`) overwrite
    /// only the fields they own, so call those after this one.
    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    pub fn range(mut self, minimum: f64, maximum: f64) -> Self {
        self.spec.minimum = Some(minimum);
        self.spec.maximum = Some(maximum);
        if self.continuous {
            self.value = self.normalize(self.value);
        }
        self
    }

    pub fn step(mut self, step: f64) -> Self {
        self.spec.step = step;
        self
    }

    pub fn precision(mut self, precision: u8) -> Self {
        self.spec.precision = precision;
        self
    }

    pub fn drag_rate(mut self, per_pixel: f64) -> Self {
        self.drag_rate = Some(per_pixel);
        self
    }

    pub fn label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn unit(mut self, unit: impl Into<Arc<str>>) -> Self {
        self.unit = Some(unit.into());
        self
    }

    pub fn mixed(mut self, mixed: bool) -> Self {
        self.mixed = mixed;
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self.style = field_style(size);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// `value` within the bounds at the display precision.
    pub fn settle(&self, value: f64) -> f64 {
        let unit = 10f64.powi(i32::from(self.spec.precision));
        let settled = self.spec.clamp((value * unit).round() / unit);
        if settled == 0.0 { 0.0 } else { settled }
    }

    /// `value` normalized for this field: clamped to bounds when `continuous`,
    /// otherwise settled at the display precision.
    pub fn normalize(&self, value: f64) -> f64 {
        if self.continuous {
            let clamped = self.spec.clamp(value);
            if clamped == 0.0 { 0.0 } else { clamped }
        } else {
            self.settle(value)
        }
    }

    fn clean_continuous_delta(&self, value: f64, quantum: f64) -> f64 {
        let clamped = self.spec.clamp(value);
        let scale = 1e9;
        let cleaned =
            if quantum.is_finite() && quantum.abs() >= 1e-8 && (clamped * scale).abs() < 4.5e15 {
                (clamped * scale).round() / scale
            } else {
                clamped
            };
        self.normalize(cleaned)
    }

    fn scrub_settle(&self, raw: f64, rate: f64) -> f64 {
        if self.continuous {
            self.clean_continuous_delta(raw, rate)
        } else {
            self.settle(raw)
        }
    }

    fn step_settle(&self, target: f64, step: f64) -> f64 {
        if self.continuous {
            self.clean_continuous_delta(target, step)
        } else {
            self.settle(target)
        }
    }

    /// The value as shown: a dash when mixed, else the number and the unit.
    pub fn display_value(&self) -> String {
        if self.mixed {
            return MIXED.to_owned();
        }
        let number = self.spec.format(self.value);
        match &self.unit {
            Some(unit) => format!("{number} {unit}"),
            None => number,
        }
    }

    fn rate(&self, pointer: &NodePointer) -> f64 {
        let base = self.drag_rate.unwrap_or(self.spec.step);
        if pointer.modifiers.control || pointer.modifiers.meta {
            base * FINE
        } else if pointer.modifiers.shift {
            base * COARSE
        } else {
            base
        }
    }

    fn effective_style(&self, recipe: &nana_ui_core::InputRecipe) -> NodeStyle {
        let mut style = self.style.clone();
        style.interaction.focused.border = Some(recipe.field.focus_border);
        style.interaction.focused.background_mix = Some(recipe.field.focus_background_mix);
        {
            let layout = Arc::make_mut(&mut style.layout);
            layout.direction = Some(FlexDirection::Row);
            layout.align_items = AlignSpec::Center;
            layout.justify_content = JustifySpec::SpaceBetween;
            layout.gap = Some(LengthSpec::Px(nana_ui_core::space::SM));
            if self.editing {
                // the number input brings its own frame and fills the field
                layout.padding_left = Some(LengthSpec::Px(0.0));
                layout.padding_right = Some(LengthSpec::Px(0.0));
                layout.border_width = Some(0.0);
            }
            layout.cursor = Some(if self.disabled {
                CursorSpec::NotAllowed
            } else if self.editing {
                CursorSpec::Text
            } else {
                CursorSpec::EwResize
            });
        }
        if self.drag.is_some_and(|d| d.moved) {
            style.set_background(Some(SemanticColorRole::Hover));
        }
        style.set_control_height(Some(nana_ui_core::ControlHeight::Min(self.size)));
        style
    }
}

static SCRUB_A11Y: crate::framework::A11yBehavior = crate::framework::A11yBehavior {
    step: Some(|cx, id, steps| cx.step_scrub_field(Entity::from_stable_id(id), steps)),
    ..crate::framework::A11yBehavior::EMPTY
};

impl ComponentView for ScrubField {
    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        capabilities: Some(|caps| {
            caps.add_edit_ender(AppContext::end_focused_scrub_edit);
            crate::view_components::install_number_input_capabilities(caps);
        }),
        key: Some(
            |cx, document, _, key| match crate::RangeAdjustment::from_key(key) {
                Some(adjustment) => cx.adjust_focused_scrub_field(document, adjustment),
                None => Ok(false),
            },
        ),
        activation: Some(activate_scrub_field),
        assembler: Some(AppContext::assemble_scrub_field),
        pointer: Some(&SCRUB_POINTER),
        a11y: Some(&SCRUB_A11Y),
        ..crate::TypeBehavior::NONE
    };

    fn wants_recipe_reproject() -> bool {
        true
    }

    fn recipe_dependency_mask() -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::RECIPE_INPUT
    }

    fn share_layouts(&mut self, share: &mut dyn FnMut(&mut Arc<nana_ui_core::LayoutStyle>)) {
        share(&mut self.style.layout);
    }

    fn reconcile(&mut self, mut next: Self) {
        // A drag or typing in progress is the field's own.
        next.drag = self.drag;
        next.editing = self.editing && !next.disabled;
        *self = next;
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "scrub-field".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        if world.text(id) != Some("") {
            mutations.set_text(
                id,
                TextContent {
                    value: String::new().into(),
                },
            );
        }
        let recipe = world.node_theme(id).recipes().input();
        project_common(
            id,
            world,
            mutations,
            &self.effective_style(recipe),
            InteractionState {
                pointer_events: !self.disabled,
                focusable: !self.disabled && !self.editing,
            },
            AccessibilityState {
                role: AccessibilityRole::Slider,
                label: self.label.clone(),
                value: Some(Arc::from(self.display_value())),
                disabled: self.disabled,
                numeric_minimum: self.spec.minimum,
                numeric_maximum: self.spec.maximum,
                numeric_step: Some(self.spec.step),
                numeric_value: (!self.mixed).then_some(self.value),
                ..AccessibilityState::default()
            },
        );
    }
}

fn field_style(size: ControlSize) -> NodeStyle {
    let mut style = NodeStyle::default();
    style.set_background(Some(SemanticColorRole::Subtle));
    style.set_border(Some(SemanticColorRole::Border));
    {
        let layout = Arc::make_mut(&mut style.layout);
        layout.padding_left = Some(LengthSpec::Px(nana_ui_core::space::SM));
        layout.padding_right = Some(LengthSpec::Px(nana_ui_core::space::SM));
        layout.border_width = Some(nana_ui_core::HAIRLINE);
        layout.width = Some(LengthSpec::Fill);
    }
    style.set_shape(Some(nana_ui_core::ShapeRole::Field));
    style.set_control_height(Some(nana_ui_core::ControlHeight::Min(size)));
    // the text fields' states (hover border, focused fill + neutral border, disabled)
    style.interaction = crate::InteractionStyle {
        hovered: crate::SemanticPaint {
            border: Some(SemanticColorRole::BorderStrong),
            ..crate::SemanticPaint::default()
        },
        focused: crate::SemanticPaint::FOCUS_FIELD,
        disabled: crate::SemanticPaint {
            foreground: Some(SemanticColorRole::Faint),
            background: Some(SemanticColorRole::Subtle),
            border: Some(SemanticColorRole::Border),
            ..crate::SemanticPaint::default()
        },
        ..crate::InteractionStyle::default()
    }
    .into();
    style
}

fn shown(display: bool) -> Option<DisplaySpec> {
    (!display).then_some(DisplaySpec::None)
}

pub(crate) const SCRUB_POINTER: NodePointerHooks<ScrubField> = NodePointerHooks {
    moved: scrub_moved,
    left: scrub_left,
    pressed: scrub_pressed,
    released: scrub_released,
    wheel: scrub_wheel,
};

fn scrub_pressed(
    cx: &mut AppContext,
    field: Entity<ScrubField>,
    pointer: NodePointer,
) -> Result<bool, FrameworkError> {
    if pointer.button != 0 {
        return Ok(false);
    }
    cx.update_component(field, |field, _| {
        if field.disabled || field.editing {
            return false;
        }
        field.drag = Some(ScrubDrag {
            origin: pointer.x,
            last: pointer.x,
            raw: field.value,
            start: field.value,
            moved: false,
        });
        true
    })
}

fn scrub_moved(
    cx: &mut AppContext,
    field: Entity<ScrubField>,
    pointer: NodePointer,
) -> Result<bool, FrameworkError> {
    if !pointer.captured {
        return Ok(false);
    }
    cx.update_component(field, |field, view| {
        let Some(mut drag) = field.drag else {
            return false;
        };
        if !drag.moved && (pointer.x - drag.origin).abs() < CLICK_SLOP {
            return true;
        }
        if !drag.moved {
            drag.moved = true;
            // the slop is not lost: the drag measures from the press
            drag.last = drag.origin;
            view.emit(ScrubDragging { dragging: true });
        }
        let rate = field.rate(&pointer);
        drag.raw = field
            .spec
            .clamp(drag.raw + f64::from(pointer.x - drag.last) * rate);
        drag.last = pointer.x;
        field.drag = Some(drag);
        let value = field.scrub_settle(drag.raw, rate);
        if value != field.value || field.mixed {
            field.value = value;
            field.mixed = false;
            view.emit(ScrubInput { value });
        }
        true
    })
}

fn scrub_released(
    cx: &mut AppContext,
    field: Entity<ScrubField>,
    _: NodePointer,
) -> Result<bool, FrameworkError> {
    let Some(drag) = cx.update_component(field, |field, view| {
        let drag = field.drag.take()?;
        if drag.moved {
            view.emit(ScrubDragging { dragging: false });
            if field.value != drag.start {
                view.emit(ScrubChanged { value: field.value });
            }
        }
        Some(drag)
    })?
    else {
        return Ok(false);
    };
    if !drag.moved {
        cx.begin_scrub_edit_focus(field, false)?;
    }
    Ok(true)
}

fn scrub_left(cx: &mut AppContext, field: Entity<ScrubField>) -> Result<(), FrameworkError> {
    // a cancelled press: back to where the drag started
    cx.update_component(field, |field, view| {
        if let Some(drag) = field.drag.take()
            && drag.moved
        {
            field.value = drag.start;
            view.emit(ScrubInput { value: drag.start });
            view.emit(ScrubDragging { dragging: false });
        }
    })
}

fn scrub_wheel(
    _: &mut AppContext,
    _: Entity<ScrubField>,
    _: NodeWheel,
) -> Result<bool, FrameworkError> {
    // the wheel scrolls the panel the field sits in
    Ok(false)
}

fn activate_scrub_field(
    cx: &mut AppContext,
    field: Entity<ScrubField>,
) -> Result<bool, FrameworkError> {
    cx.begin_scrub_edit(field)
}

impl AppContext {
    /// Create or refresh `field`'s label, value text and number input.
    pub fn assemble_scrub_field(
        &mut self,
        field: Entity<ScrubField>,
    ) -> Result<bool, FrameworkError> {
        let document = self.document_of_node(field.stable_id())?;
        let snapshot = self.read(field, Clone::clone)?;
        let alive = self
            .assembled_slot::<ScrubParts>(field.stable_id())
            .copied()
            .filter(|p| {
                [p.label, p.value, p.input]
                    .iter()
                    .all(|id| self.world().contains(*id))
            });
        let created = alive.is_none();
        let parts = match alive {
            Some(parts) => parts,
            None => {
                let label = self.create_detached_component(document, Text::new(""))?;
                let value = self.create_detached_component(document, Text::new(""))?;
                let input = self.create_detached_component(
                    document,
                    // the field itself is what drags
                    NumberInput::continuous(0.0).scrub(false),
                )?;
                self.observe(input, field, |field, event: &NumberChanged, cx| {
                    let value = field.normalize(event.value);
                    if field.editing && (value != field.value || field.mixed) {
                        field.value = value;
                        field.mixed = false;
                        cx.emit(ScrubChanged { value });
                    }
                })?;
                // typing ends when the focus leaves the field
                self.on(field, |field, event: &FocusWithinChanged, _| {
                    if !event.focused {
                        field.editing = false;
                    }
                })?;
                ScrubParts {
                    label: label.stable_id(),
                    value: value.stable_id(),
                    input: input.stable_id(),
                }
            }
        };
        let label = snapshot.label.clone();
        self.update_component(Entity::<Text>::from_stable_id(parts.label), |text, _| {
            text.value = label.as_deref().unwrap_or("").to_owned();
            Arc::make_mut(&mut text.style.layout).display =
                shown(label.is_some() && !snapshot.editing);
            text.style.set_foreground(Some(if snapshot.disabled {
                SemanticColorRole::Faint
            } else {
                SemanticColorRole::Muted
            }));
        })?;
        let shown_value = snapshot.display_value();
        self.update_component(Entity::<Text>::from_stable_id(parts.value), |text, _| {
            text.value = shown_value;
            Arc::make_mut(&mut text.style.layout).display = shown(!snapshot.editing);
            text.style
                .set_foreground(snapshot.disabled.then_some(SemanticColorRole::Faint));
        })?;
        let spec = snapshot.spec;
        self.update_component(
            Entity::<NumberInput>::from_stable_id(parts.input),
            |input, _| {
                input.spec = spec;
                input.size = snapshot.size;
                input.disabled = snapshot.disabled;
                let layout = Arc::make_mut(&mut input.style.layout);
                layout.display = shown(snapshot.editing);
                layout.width = Some(LengthSpec::Fill);
            },
        )?;
        if created {
            self.set_assembled_slot(field.stable_id(), parts);
        }
        self.append_children(field.stable_id(), &[parts.label, parts.value, parts.input])?;
        Ok(created)
    }

    /// Switch `field` to typing: the input shows the value, selected, with
    /// the focus.
    pub fn begin_scrub_edit(&mut self, field: Entity<ScrubField>) -> Result<bool, FrameworkError> {
        self.begin_scrub_edit_focus(field, true)
    }

    fn begin_scrub_edit_focus(
        &mut self,
        field: Entity<ScrubField>,
        reveal: bool,
    ) -> Result<bool, FrameworkError> {
        let document = self.document_of_node(field.stable_id())?;
        let Some((value, mixed)) = self.update_component(field, |field, _| {
            if field.disabled || field.editing {
                return None;
            }
            field.editing = true;
            Some((field.value, field.mixed))
        })?
        else {
            return Ok(false);
        };
        let Some(parts) = self
            .assembled_slot::<ScrubParts>(field.stable_id())
            .copied()
        else {
            return Ok(false);
        };
        let input = Entity::<NumberInput>::from_stable_id(parts.input);
        self.update_component(input, |input, _| {
            input.assign(value);
            if mixed {
                input.state.replace_value(String::new());
            }
        })?;
        if reveal {
            self.focus_node(document, parts.input)?;
        } else {
            self.focus_node_in_place(document, parts.input)?;
        }
        self.select_all_focused_text(document)?;
        Ok(true)
    }

    /// One step up or down by an assistive action, announced as a drag's
    /// change is.
    pub(crate) fn step_scrub_field(
        &mut self,
        entity: Entity<ScrubField>,
        steps: i32,
    ) -> Result<bool, FrameworkError> {
        let (step, value, continuous) = self.read(entity, |field| {
            (field.spec.effective_step(), field.value, field.continuous)
        })?;
        let raw = value + step * f64::from(steps.signum());
        let next = if continuous {
            self.read(entity, |field| field.step_settle(raw, step))?
        } else {
            raw
        };
        if self.set_scrub_field_value(entity, next, false)? {
            let value = self.read(entity, |field| field.value)?;
            self.update_component(entity, |_, view| view.emit(crate::ScrubChanged { value }))?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Leave typing on the field whose input has the focus (Enter committed
    /// or Escape reverted it): the field takes the focus back.
    pub(crate) fn end_focused_scrub_edit(
        &mut self,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        let Some(field) = self
            .world()
            .focused(document)
            .and_then(|input| self.world().parent_id(input))
            .and_then(|parent| self.view_entity::<ScrubField>(parent))
        else {
            return Ok(false);
        };
        let editing = self.update_component(field, |field, _| {
            std::mem::replace(&mut field.editing, false)
        })?;
        if editing {
            self.focus_node_in_place(document, field.stable_id())?;
        }
        Ok(editing)
    }

    /// Step the focused field (arrow keys): a commit.
    pub(crate) fn adjust_focused_scrub_field(
        &mut self,
        document: DocumentId,
        adjustment: RangeAdjustment,
    ) -> Result<bool, FrameworkError> {
        let Some(field) = self
            .world()
            .focused(document)
            .and_then(|id| self.view_entity::<ScrubField>(id))
        else {
            return Ok(false);
        };
        self.update_component(field, |field, view| {
            if field.disabled || field.editing {
                return false;
            }
            let step = field.spec.effective_step();
            let value = match adjustment {
                RangeAdjustment::Increment => field.step_settle(field.value + step, step),
                RangeAdjustment::Decrement => field.step_settle(field.value - step, step),
                RangeAdjustment::PageIncrement => {
                    field.step_settle(field.value + step * COARSE, step * COARSE)
                }
                RangeAdjustment::PageDecrement => {
                    field.step_settle(field.value - step * COARSE, step * COARSE)
                }
                RangeAdjustment::Minimum => match field.spec.minimum {
                    Some(minimum) => field.normalize(minimum),
                    None => return false,
                },
                RangeAdjustment::Maximum => match field.spec.maximum {
                    Some(maximum) => field.normalize(maximum),
                    None => return false,
                },
            };
            if value == field.value && !field.mixed {
                return true;
            }
            field.value = value;
            field.mixed = false;
            view.emit(ScrubChanged { value });
            true
        })
    }

    /// Set the committed value from the application.
    pub fn set_scrub_field_value(
        &mut self,
        field: Entity<ScrubField>,
        value: f64,
        mixed: bool,
    ) -> Result<bool, FrameworkError> {
        self.update_component(field, |field, _| {
            let value = field.normalize(value);
            let changed = field.value != value || field.mixed != mixed;
            field.value = value;
            field.mixed = mixed;
            changed
        })
    }

    pub(crate) fn document_of_node(&self, id: StableNodeId) -> Result<DocumentId, FrameworkError> {
        Ok(self
            .world()
            .node(id)
            .ok_or(FrameworkError::MissingView(id))?
            .document)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field built by a view gets its parts without the view assembling it.
    #[test]
    fn a_view_field_assembles_itself() {
        use crate::view::widget;
        let document = DocumentId::new(1).unwrap();
        let mut context = AppContext::new();
        let root = context
            .create_component(document, crate::Stack::column(0.0))
            .unwrap();
        context
            .mount_view(root.stable_id(), || {
                widget(ScrubField::new(2.5).precision(1).unit("°"))
            })
            .unwrap();
        let field = context.world().node(root.stable_id()).unwrap().children[0];
        let parts = context
            .assembled_slot::<ScrubParts>(field)
            .copied()
            .expect("assembled");
        assert_eq!(context.world().text(parts.value), Some("2.5 °"));
    }

    #[test]
    fn settle_rounds_to_the_precision_within_the_bounds() {
        let field = ScrubField::new(0.0).range(-1.0, 1.0).precision(2);
        assert_eq!(field.settle(0.123_4), 0.12);
        assert_eq!(field.settle(7.0), 1.0);
        assert_eq!(field.settle(f64::NAN), -1.0);
        assert_eq!(ScrubField::new(0.0).mixed(true).display_value(), "—");
    }

    #[test]
    fn continuous_mode_unifies_external_typing_drag_and_step() {
        use nana_ui_input::{
            InputModifiers, InputPayload, KeyInput, KeyState, LogicalKey, PhysicalKey,
            PointerInput, PointerPhase,
        };
        use std::sync::{Arc, Mutex};

        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let continuous = cx
            .create_component(
                document,
                ScrubField::continuous(1.2345)
                    .range(0.0, 10.0)
                    .step(0.1)
                    .drag_rate(0.1)
                    .precision(1),
            )
            .unwrap();
        let discrete = cx
            .create_component(
                document,
                ScrubField::new(1.2345)
                    .range(0.0, 10.0)
                    .step(0.1)
                    .drag_rate(0.1)
                    .precision(1),
            )
            .unwrap();
        cx.assemble_scrub_field(continuous).unwrap();
        cx.assemble_scrub_field(discrete).unwrap();

        let cont_inputs: Arc<Mutex<Vec<f64>>> = Arc::new(Mutex::new(Vec::new()));
        let cont_commits: Arc<Mutex<Vec<f64>>> = Arc::new(Mutex::new(Vec::new()));
        let disc_commits: Arc<Mutex<Vec<f64>>> = Arc::new(Mutex::new(Vec::new()));
        let cont_inputs_cb = Arc::clone(&cont_inputs);
        let cont_commits_cb = Arc::clone(&cont_commits);
        let disc_commits_cb = Arc::clone(&disc_commits);
        cx.on(continuous, move |_, e: &ScrubInput, _| {
            cont_inputs_cb.lock().unwrap().push(e.value);
        })
        .unwrap();
        cx.on(continuous, move |_, e: &ScrubChanged, _| {
            cont_commits_cb.lock().unwrap().push(e.value);
        })
        .unwrap();
        cx.on(discrete, move |_, e: &ScrubChanged, _| {
            disc_commits_cb.lock().unwrap().push(e.value);
        })
        .unwrap();

        let cont_parts = cx
            .assembled_slot::<ScrubParts>(continuous.stable_id())
            .copied()
            .expect("continuous parts");
        assert_eq!(cx.read(continuous, |f| f.value).unwrap(), 1.2345);
        assert_eq!(cx.world().text(cont_parts.value), Some("1.2"));

        // (a) External assignment: continuous clamps only; discrete rounds via settle.
        cx.set_scrub_field_value(continuous, 2.3456, false).unwrap();
        cx.set_scrub_field_value(discrete, 2.3456, false).unwrap();
        assert_eq!(cx.read(continuous, |f| f.value).unwrap(), 2.3456);
        assert_eq!(cx.world().text(cont_parts.value), Some("2.3"));
        assert_eq!(cx.read(discrete, |f| f.value).unwrap(), 2.3);
        cx.set_scrub_field_value(continuous, 42.0, false).unwrap();
        assert_eq!(cx.read(continuous, |f| f.value).unwrap(), 10.0);

        // Layout before pointer/keyboard routing.
        let root = cx
            .create_component(document, crate::Stack::fill_column(4.0))
            .unwrap();
        cx.append_child(root, continuous).unwrap();
        cx.append_child(root, discrete).unwrap();
        cx.layout_document(document, crate::LayoutViewport::new(240.0, 120.0))
            .unwrap();

        let mut input = crate::HeadlessInput::bind(&mut cx, document);
        let key = |name: &'static str| KeyInput {
            physical: PhysicalKey(name.into()),
            logical: LogicalKey(name.into()),
            state: KeyState::Pressed,
            repeat: false,
            modifiers: InputModifiers::empty(),
        };

        // (b) Typed NumberChanged commit preserves full precision in continuous mode
        // while formatting display_value at precision=1; discrete snaps to precision.
        cx.begin_scrub_edit(continuous).unwrap();
        cx.update_component(
            Entity::<crate::NumberInput>::from_stable_id(cont_parts.input),
            |number, _| {
                number.state.replace_value("2.375".to_owned());
            },
        )
        .unwrap();
        input.press(&mut cx, key("Enter"), None, None).unwrap();
        assert_eq!(cont_commits.lock().unwrap().as_slice(), &[2.375]);
        assert_eq!(cx.read(continuous, |f| f.value).unwrap(), 2.375);
        assert_eq!(cx.world().text(cont_parts.value), Some("2.4"));

        let disc_parts = cx
            .assembled_slot::<ScrubParts>(discrete.stable_id())
            .copied()
            .expect("discrete parts");
        cx.begin_scrub_edit(discrete).unwrap();
        cx.update_component(
            Entity::<crate::NumberInput>::from_stable_id(disc_parts.input),
            |number, _| {
                number.state.replace_value("2.375".to_owned());
            },
        )
        .unwrap();
        input.press(&mut cx, key("Enter"), None, None).unwrap();
        assert_eq!(disc_commits.lock().unwrap().as_slice(), &[2.4]);
        assert_eq!(cx.read(discrete, |f| f.value).unwrap(), 2.4);

        // (c) Ctrl/Cmd fine drag in continuous mode retains sub-precision changes cleanly.
        cx.layout_document(document, crate::LayoutViewport::new(240.0, 120.0))
            .unwrap();
        cx.rebuild_hit_test(document);
        let bounds = cx.world().layout_box(continuous.stable_id()).unwrap();
        assert!(bounds.width > 20.0 && bounds.height > 10.0);
        let x0 = bounds.x + bounds.width * 0.5;
        let y0 = bounds.y + bounds.height * 0.5;
        let mut fine_move = PointerInput::mouse(PointerPhase::Move, x0 + 5.0, y0);
        fine_move.buttons = 1;
        fine_move.modifiers = InputModifiers::primary();
        input.pointer(&mut cx, PointerPhase::Down, x0, y0).unwrap();
        input
            .route(&mut cx, InputPayload::Pointer(fine_move))
            .unwrap();
        // +5px * drag_rate(0.1) * fine(0.1) = +0.05 -> 2.375 + 0.05 = 2.425 (exact, not 2.4).
        assert_eq!(cx.read(continuous, |f| f.value).unwrap(), 2.425);
        assert_eq!(cont_inputs.lock().unwrap().last().copied(), Some(2.425));
        input
            .pointer(&mut cx, PointerPhase::Up, x0 + 5.0, y0)
            .unwrap();
        assert_eq!(cont_commits.lock().unwrap().last().copied(), Some(2.425));

        // Discrete fine drag +6px from 2.4 -> 2.46 snaps at precision=1 (2.5).
        let d_bounds = cx.world().layout_box(discrete.stable_id()).unwrap();
        let dx0 = d_bounds.x + d_bounds.width * 0.5;
        let dy0 = d_bounds.y + d_bounds.height * 0.5;
        let mut disc_fine = PointerInput::mouse(PointerPhase::Move, dx0 + 6.0, dy0);
        disc_fine.buttons = 1;
        disc_fine.modifiers = InputModifiers::primary();
        input
            .pointer(&mut cx, PointerPhase::Down, dx0, dy0)
            .unwrap();
        input
            .route(&mut cx, InputPayload::Pointer(disc_fine))
            .unwrap();
        assert_eq!(cx.read(discrete, |f| f.value).unwrap(), 2.5);
        input
            .pointer(&mut cx, PointerPhase::Up, dx0 + 6.0, dy0)
            .unwrap();

        // (d) Arrow key stepping preserves sub-precision fraction without IEEE noise.
        cx.focus_node(document, continuous.stable_id()).unwrap();
        input.press(&mut cx, key("ArrowUp"), None, None).unwrap();
        assert_eq!(cx.read(continuous, |f| f.value).unwrap(), 2.525);
        assert_eq!(cont_commits.lock().unwrap().last().copied(), Some(2.525));
        input.press(&mut cx, key("ArrowDown"), None, None).unwrap();
        assert_eq!(cx.read(continuous, |f| f.value).unwrap(), 2.425);
        assert_eq!(cont_commits.lock().unwrap().last().copied(), Some(2.425));
    }
}
