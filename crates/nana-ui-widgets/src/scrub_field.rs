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
    SemanticColorRole,
};

use crate::{NumberFieldSpec, NumberInput};
use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentView, DocumentId, Entity,
    FocusWithinChanged, FrameworkError, InteractionState, MutationQueue, NodeKind, NodePointer,
    NodePointerHooks, NodeStyle, NodeWheel, StableNodeId, TextContent, UiWorld,
};
use nana_ui_runtime::{NumberChanged, Text};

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

static SCRUB_A11Y: nana_ui_runtime::__framework::hooks::A11yBehavior =
    nana_ui_runtime::__framework::hooks::A11yBehavior {
        step: Some(|cx, id, steps| ScrubField::step_in(cx, Entity::from_stable_id(id), steps)),
        ..nana_ui_runtime::__framework::hooks::A11yBehavior::EMPTY
    };

impl ComponentView for ScrubField {
    const BEHAVIOR: nana_ui_runtime::scene_contract::TypeBehavior<Self> =
        nana_ui_runtime::scene_contract::TypeBehavior {
            capabilities: Some(|caps| {
                caps.add_edit_ender(ScrubField::end_focused_edit);
                crate::value_input::install_number_input_capabilities(caps);
            }),
            key: Some(|cx, document, _, key| {
                match nana_ui_runtime::RangeAdjustment::from_key(key) {
                    Some(adjustment) => ScrubField::adjust_focused(cx, document, adjustment),
                    None => Ok(false),
                }
            }),
            activation: Some(activate_scrub_field),
            assembler: Some(ScrubField::assemble),
            pointer: Some(&SCRUB_POINTER),
            a11y: Some(&SCRUB_A11Y),
            ..nana_ui_runtime::scene_contract::TypeBehavior::NONE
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
    style.interaction = nana_ui_runtime::InteractionStyle {
        hovered: nana_ui_runtime::SemanticPaint {
            border: Some(SemanticColorRole::BorderStrong),
            ..nana_ui_runtime::SemanticPaint::default()
        },
        focused: nana_ui_runtime::SemanticPaint::FOCUS_FIELD,
        disabled: nana_ui_runtime::SemanticPaint {
            foreground: Some(SemanticColorRole::Faint),
            background: Some(SemanticColorRole::Subtle),
            border: Some(SemanticColorRole::Border),
            ..nana_ui_runtime::SemanticPaint::default()
        },
        ..nana_ui_runtime::InteractionStyle::default()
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
        ScrubField::begin_edit_focus(cx, field, false)?;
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
    ScrubField::begin_edit(cx, field)
}

impl ScrubField {
    /// Create or refresh `field`'s label, value text and number input.
    pub fn assemble(
        cx: &mut AppContext,
        field: Entity<ScrubField>,
    ) -> Result<bool, FrameworkError> {
        let document =
            nana_ui_runtime::__framework::world_document_of(cx.world(), field.stable_id())
                .ok_or(FrameworkError::MissingView(field.stable_id()))?;
        let snapshot = cx.read(field, Clone::clone)?;
        let alive =
            nana_ui_runtime::__framework::cx_assembled_slot::<ScrubParts>(cx, field.stable_id())
                .copied()
                .filter(|p| {
                    [p.label, p.value, p.input]
                        .iter()
                        .all(|id| cx.world().contains(*id))
                });
        let created = alive.is_none();
        let parts = match alive {
            Some(parts) => parts,
            None => {
                let label = cx.create_detached_component(document, Text::new(""))?;
                let value = cx.create_detached_component(document, Text::new(""))?;
                let input = cx.create_detached_component(
                    document,
                    NumberInput::continuous(0.0).scrub(false),
                )?;
                cx.observe(input, field, |field, event: &NumberChanged, cx| {
                    let value = field.normalize(event.value);
                    if field.editing && (value != field.value || field.mixed) {
                        field.value = value;
                        field.mixed = false;
                        cx.emit(ScrubChanged { value });
                    }
                })?;
                cx.on(field, |field, event: &FocusWithinChanged, _| {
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
        cx.update_component(Entity::<Text>::from_stable_id(parts.label), |text, _| {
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
        cx.update_component(Entity::<Text>::from_stable_id(parts.value), |text, _| {
            text.value = shown_value;
            Arc::make_mut(&mut text.style.layout).display = shown(!snapshot.editing);
            text.style
                .set_foreground(snapshot.disabled.then_some(SemanticColorRole::Faint));
        })?;
        let spec = snapshot.spec;
        cx.update_component(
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
            nana_ui_runtime::__framework::cx_set_assembled_slot(cx, field.stable_id(), parts);
        }
        nana_ui_runtime::__framework::cx_append_children(
            cx,
            field.stable_id(),
            &[parts.label, parts.value, parts.input],
        )?;
        Ok(created)
    }

    pub fn begin_edit(
        cx: &mut AppContext,
        field: Entity<ScrubField>,
    ) -> Result<bool, FrameworkError> {
        Self::begin_edit_focus(cx, field, true)
    }

    pub(crate) fn begin_edit_focus(
        cx: &mut AppContext,
        field: Entity<ScrubField>,
        reveal: bool,
    ) -> Result<bool, FrameworkError> {
        let document =
            nana_ui_runtime::__framework::world_document_of(cx.world(), field.stable_id())
                .ok_or(FrameworkError::MissingView(field.stable_id()))?;
        let Some((value, mixed)) = cx.update_component(field, |field, _| {
            if field.disabled || field.editing {
                return None;
            }
            field.editing = true;
            Some((field.value, field.mixed))
        })?
        else {
            return Ok(false);
        };
        let Some(parts) =
            nana_ui_runtime::__framework::cx_assembled_slot::<ScrubParts>(cx, field.stable_id())
                .copied()
        else {
            return Ok(false);
        };
        let input = Entity::<NumberInput>::from_stable_id(parts.input);
        cx.update_component(input, |input, _| {
            input.assign(value);
            if mixed {
                input.state.replace_value(String::new());
            }
        })?;
        if reveal {
            cx.focus_node(document, parts.input)?;
        } else {
            cx.focus_node_in_place(document, parts.input)?;
        }
        cx.select_all_focused_text(document)?;
        Ok(true)
    }

    pub(crate) fn step_in(
        cx: &mut AppContext,
        entity: Entity<ScrubField>,
        steps: i32,
    ) -> Result<bool, FrameworkError> {
        let (step, value, continuous) = cx.read(entity, |field| {
            (field.spec.effective_step(), field.value, field.continuous)
        })?;
        let raw = value + step * f64::from(steps.signum());
        let next = if continuous {
            cx.read(entity, |field| field.step_settle(raw, step))?
        } else {
            raw
        };
        if Self::set_value_in(cx, entity, next, false)? {
            let value = cx.read(entity, |field| field.value)?;
            cx.update_component(entity, |_, view| view.emit(ScrubChanged { value }))?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn end_focused_edit(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        let Some(field) = cx
            .world()
            .focused(document)
            .and_then(|input| cx.world().parent_id(input))
            .and_then(|parent| cx.view_entity::<ScrubField>(parent))
        else {
            return Ok(false);
        };
        let editing = cx.update_component(field, |field, _| {
            std::mem::replace(&mut field.editing, false)
        })?;
        if editing {
            cx.focus_node_in_place(document, field.stable_id())?;
        }
        Ok(editing)
    }

    pub(crate) fn adjust_focused(
        cx: &mut AppContext,
        document: DocumentId,
        adjustment: nana_ui_runtime::RangeAdjustment,
    ) -> Result<bool, FrameworkError> {
        let Some(field) = cx
            .world()
            .focused(document)
            .and_then(|id| cx.view_entity::<ScrubField>(id))
        else {
            return Ok(false);
        };
        cx.update_component(field, |field, view| {
            if field.disabled || field.editing {
                return false;
            }
            let step = field.spec.effective_step();
            let value = match adjustment {
                nana_ui_runtime::RangeAdjustment::Increment => {
                    field.step_settle(field.value + step, step)
                }
                nana_ui_runtime::RangeAdjustment::Decrement => {
                    field.step_settle(field.value - step, step)
                }
                nana_ui_runtime::RangeAdjustment::PageIncrement => {
                    field.step_settle(field.value + step * COARSE, step * COARSE)
                }
                nana_ui_runtime::RangeAdjustment::PageDecrement => {
                    field.step_settle(field.value - step * COARSE, step * COARSE)
                }
                nana_ui_runtime::RangeAdjustment::Minimum => match field.spec.minimum {
                    Some(minimum) => field.normalize(minimum),
                    None => return false,
                },
                nana_ui_runtime::RangeAdjustment::Maximum => match field.spec.maximum {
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

    pub fn set_value_in(
        cx: &mut AppContext,
        field: Entity<ScrubField>,
        value: f64,
        mixed: bool,
    ) -> Result<bool, FrameworkError> {
        cx.update_component(field, |field, _| {
            let value = field.normalize(value);
            let changed = field.value != value || field.mixed != mixed;
            field.value = value;
            field.mixed = mixed;
            changed
        })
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
            .create_component(document, nana_ui_runtime::Stack::column(0.0))
            .unwrap();
        context
            .mount_view(root.stable_id(), || {
                widget(ScrubField::new(2.5).precision(1).unit("°"))
            })
            .unwrap();
        let field = context.world().node(root.stable_id()).unwrap().children[0];
        let parts = nana_ui_runtime::__framework::cx_assembled_slot::<ScrubParts>(&context, field)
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
        ScrubField::assemble(&mut cx, continuous).unwrap();
        ScrubField::assemble(&mut cx, discrete).unwrap();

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

        let cont_parts = nana_ui_runtime::__framework::cx_assembled_slot::<ScrubParts>(
            &cx,
            continuous.stable_id(),
        )
        .copied()
        .expect("continuous parts");
        assert_eq!(cx.read(continuous, |f| f.value).unwrap(), 1.2345);
        assert_eq!(cx.world().text(cont_parts.value), Some("1.2"));

        // (a) External assignment: continuous clamps only; discrete rounds via settle.
        ScrubField::set_value_in(&mut cx, continuous, 2.3456, false).unwrap();
        ScrubField::set_value_in(&mut cx, discrete, 2.3456, false).unwrap();
        assert_eq!(cx.read(continuous, |f| f.value).unwrap(), 2.3456);
        assert_eq!(cx.world().text(cont_parts.value), Some("2.3"));
        assert_eq!(cx.read(discrete, |f| f.value).unwrap(), 2.3);
        ScrubField::set_value_in(&mut cx, continuous, 42.0, false).unwrap();
        assert_eq!(cx.read(continuous, |f| f.value).unwrap(), 10.0);

        // Layout before pointer/keyboard routing.
        let root = cx
            .create_component(document, nana_ui_runtime::Stack::fill_column(4.0))
            .unwrap();
        cx.append_child(root, continuous).unwrap();
        cx.append_child(root, discrete).unwrap();
        cx.layout_document(document, nana_ui_runtime::LayoutViewport::new(240.0, 120.0))
            .unwrap();

        let mut input = nana_ui_runtime::HeadlessInput::bind(&mut cx, document);
        let key = |name: &'static str| KeyInput {
            physical: PhysicalKey(name.into()),
            logical: LogicalKey(name.into()),
            state: KeyState::Pressed,
            repeat: false,
            modifiers: InputModifiers::empty(),
        };

        // (b) Typed NumberChanged commit preserves full precision in continuous mode
        // while formatting display_value at precision=1; discrete snaps to precision.
        ScrubField::begin_edit(&mut cx, continuous).unwrap();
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

        let disc_parts = nana_ui_runtime::__framework::cx_assembled_slot::<ScrubParts>(
            &cx,
            discrete.stable_id(),
        )
        .copied()
        .expect("discrete parts");
        ScrubField::begin_edit(&mut cx, discrete).unwrap();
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
        cx.layout_document(document, nana_ui_runtime::LayoutViewport::new(240.0, 120.0))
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
