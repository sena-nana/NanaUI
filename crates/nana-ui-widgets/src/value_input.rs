//! Numeric input field and shared value-input interaction helpers.

use std::sync::Arc;

use crate::NumberFieldSpec;
use nana_ui_core::{ControlHeight, ControlSize, ThemeDependencyMask};
use nana_ui_input::CursorIcon;
use nana_ui_runtime::__framework::EditableText;
use nana_ui_runtime::__framework::hooks::{
    A11yBehavior, CapabilityRegistry, FocusBehavior, NumericStepOps, PointerOps,
};
use nana_ui_runtime::__framework::{
    Editable, TextEditorKind, cx_commit_mutations, cx_world, world_component_layout_box,
    world_document_of, world_pointer_capture, world_pointer_layout_position,
};
use nana_ui_runtime::scene_contract::{NumberSteppers, TypeBehavior};
use nana_ui_runtime::{
    AppContext, ComponentView, DocumentId, Entity, FrameworkError, MutationQueue, NodeKind,
    NodePointer, NodePointerHooks, NodeStyle, NumberCancelled, NumberChanged, NumberScrubbing,
    NumberSubmitted, StableNodeId, TextChanged, TextEditOrigin, TextEditorRenderOptions,
    TextInputState, TextInputVisual, UiWorld, ViewContext,
};

use crate::internal::{
    TextFieldProjection, apply_input_recipe, project_text_field, text_field_style,
};
use crate::scrub_field::ScrubDragging;

/// Numeric field: edits numbers with optional bounds, step grid, unit suffix,
/// pointer stepper buttons, and horizontal scrubbing.
#[derive(Debug, Clone, PartialEq)]
pub struct NumberInput {
    pub state: TextInputState,
    pub label: Option<Arc<str>>,
    pub placeholder: Arc<str>,
    pub spec: NumberFieldSpec,
    pub size: ControlSize,
    pub steppers: bool,
    pub unit: Option<Arc<str>>,
    pub disabled: bool,
    pub read_only: bool,
    pub invalid: bool,
    pub scrub: bool,
    pub drag_rate: Option<f64>,
    pub style: NodeStyle,
    pub(crate) scrub_drag: Option<NumberScrub>,
    pub(crate) value: f64,
    pub(crate) requested: f64,
    pub(crate) continuous: bool,
    pub(crate) style_override: bool,
}

impl NumberInput {
    pub fn new(value: f64) -> Self {
        let spec = NumberFieldSpec::default();
        let requested = value;
        let value = spec.snap(value);
        Self {
            state: TextInputState::new(spec.format(value)),
            label: None,
            placeholder: Arc::from(""),
            spec,
            size: ControlSize::Medium,
            steppers: true,
            unit: None,
            disabled: false,
            read_only: false,
            invalid: false,
            scrub: true,
            drag_rate: None,
            style: text_field_style(false),
            scrub_drag: None,
            value,
            requested,
            continuous: false,
            style_override: false,
        }
    }

    pub fn continuous(value: f64) -> Self {
        let mut field = Self::new(0.0);
        field.continuous = true;
        field.assign(value);
        field
    }

    pub fn range(mut self, minimum: f64, maximum: f64) -> Self {
        self.spec.minimum = Some(minimum);
        self.spec.maximum = Some(maximum);
        self.resync();
        self
    }

    pub fn minimum(mut self, minimum: f64) -> Self {
        self.spec.minimum = Some(minimum);
        self.resync();
        self
    }

    pub fn maximum(mut self, maximum: f64) -> Self {
        self.spec.maximum = Some(maximum);
        self.resync();
        self
    }

    pub fn step(mut self, step: f64) -> Self {
        self.spec.step = step;
        self.resync();
        self
    }

    pub fn precision(mut self, precision: u8) -> Self {
        self.spec.precision = precision;
        self.resync();
        self
    }

    pub fn label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<Arc<str>>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self.style
            .set_control_height(Some(ControlHeight::Min(size)));
        self.style.set_control_padding_x(Some(size.into()));
        let layout = Arc::make_mut(&mut self.style.layout);
        layout.font_size = Some(size.text_size());
        layout.theme.control_typography(size);
        layout.line_height = Some(nana_ui_core::LineHeightSpec::Absolute(size.line_height()));
        self
    }

    pub fn unit(mut self, unit: impl Into<Arc<str>>) -> Self {
        self.unit = Some(unit.into());
        self
    }

    pub fn steppers(mut self, steppers: bool) -> Self {
        self.steppers = steppers;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub fn scrub(mut self, scrub: bool) -> Self {
        self.scrub = scrub;
        self
    }

    pub fn drag_rate(mut self, per_pixel: f64) -> Self {
        self.drag_rate = Some(per_pixel);
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self.style_override = true;
        self
    }

    pub const fn value(&self) -> f64 {
        self.value
    }

    pub(crate) fn accepts_input(&self) -> bool {
        !self.disabled && !self.read_only
    }

    pub fn assign(&mut self, value: f64) -> bool {
        if self.scrubbing() {
            self.requested = value;
            return false;
        }
        self.show(value)
    }

    pub fn scrubbing(&self) -> bool {
        self.scrub_drag.is_some_and(|drag| drag.moved)
    }

    pub(crate) fn accepts_scrub(&self) -> bool {
        self.scrub && self.accepts_input()
    }

    pub(crate) fn scrub_rate(&self) -> f64 {
        if let Some(rate) = self
            .drag_rate
            .filter(|rate| rate.is_finite() && *rate > 0.0)
        {
            return rate;
        }
        let step = self.spec.effective_step();
        match (self.spec.minimum, self.spec.maximum) {
            (Some(minimum), Some(maximum))
                if minimum.is_finite() && maximum.is_finite() && maximum > minimum =>
            {
                step.min((maximum - minimum) / SCRUB_SPAN_PX)
            }
            _ => step,
        }
    }

    pub(crate) fn scrub_value(&self, raw: f64) -> f64 {
        if !self.continuous {
            return self.normalize(raw);
        }
        let step = self.spec.effective_step();
        let origin = self
            .spec
            .minimum
            .filter(|minimum| minimum.is_finite())
            .unwrap_or(0.0);
        let snapped = origin + ((raw - origin) / step).round() * step;
        self.spec.clamp((snapped * 1e9).round() / 1e9)
    }

    pub(crate) fn hold_scrub(&mut self, x: f32) {
        self.scrub_drag = Some(NumberScrub {
            origin: x,
            last: x,
            raw: self.value,
            start: self.value,
            moved: false,
        });
    }

    pub(crate) fn drag_scrub(&mut self, x: f32, factor: f64) -> Option<(bool, Option<f64>)> {
        let mut drag = self.scrub_drag?;
        let started = !drag.moved;
        if started {
            if (x - drag.origin).abs() < SCRUB_SLOP {
                return Some((false, None));
            }
            drag.moved = true;
            drag.last = drag.origin;
        }
        drag.raw = self
            .spec
            .clamp(drag.raw + f64::from(x - drag.last) * self.scrub_rate() * factor);
        drag.last = x;
        self.scrub_drag = Some(drag);
        let value = self.scrub_value(drag.raw);
        let shown = (value != self.value).then(|| {
            self.show(value);
            value
        });
        Some((started, shown))
    }

    pub(crate) fn end_scrub(&mut self) -> Option<ScrubEnd> {
        let drag = self.scrub_drag.take()?;
        if !drag.moved {
            return Some(ScrubEnd::Click);
        }
        let value = self.value;
        self.show(drag.start);
        Some(ScrubEnd::Moved {
            start: drag.start,
            value,
        })
    }

    pub(crate) fn cancel_scrub(&mut self) -> Option<f64> {
        let drag = self.scrub_drag.take()?;
        drag.moved.then(|| {
            self.show(drag.start);
            drag.start
        })
    }

    pub(crate) fn show(&mut self, value: f64) -> bool {
        self.requested = value;
        let next = self.normalize(value);
        let text = if self.continuous {
            next.to_string()
        } else {
            self.spec.format(next)
        };
        if next == self.value && self.state.value == text {
            return false;
        }
        self.value = next;
        self.state.replace_value(text);
        true
    }

    pub(crate) fn step_value(&mut self, steps: i32) -> bool {
        let base = self.step_base();
        let next = if self.continuous {
            self.spec
                .clamp(base + f64::from(steps) * self.spec.effective_step())
        } else {
            self.spec.step_by(base, steps)
        };
        if self.normalize(next) == base {
            return false;
        }
        self.assign(next)
    }

    pub(crate) fn step_base(&self) -> f64 {
        NumberFieldSpec::parse_unsnapped(&self.state.value)
            .map_or(self.value, |parsed| self.normalize(parsed))
    }

    pub(crate) fn within_bounds(&self, value: f64) -> bool {
        self.spec.within_bounds(value)
    }

    pub(crate) fn restore_value(&mut self, value: f64) -> bool {
        let value = self.normalize(value);
        self.requested = value;
        if value == self.value {
            return false;
        }
        self.value = value;
        true
    }

    pub(crate) fn publish(&mut self, value: f64) -> bool {
        if self.normalize(value) == self.value {
            return false;
        }
        self.assign(value)
    }

    fn reachable_spec(&self) -> NumberFieldSpec {
        NumberFieldSpec {
            step: if self.continuous {
                self.spec.step
            } else {
                self.spec.display_step()
            },
            minimum: self
                .spec
                .minimum
                .filter(|minimum| minimum.is_finite())
                .map(|minimum| self.normalize(minimum)),
            maximum: self
                .spec
                .maximum
                .filter(|maximum| maximum.is_finite())
                .map(|maximum| self.normalize(maximum)),
            ..self.spec
        }
    }

    fn normalize(&self, value: f64) -> f64 {
        if self.continuous {
            self.spec.clamp(value)
        } else {
            self.spec.snap(value)
        }
    }

    pub(crate) fn commit_draft(&mut self) -> bool {
        match NumberFieldSpec::parse_unsnapped(&self.state.value) {
            Some(parsed) => self.assign(parsed),
            None => self.revert_draft(),
        }
    }

    pub(crate) fn revert_draft(&mut self) -> bool {
        let restored = self.formatted_value();
        if self.state.value == restored {
            return false;
        }
        self.state.replace_value(restored);
        true
    }

    fn resync(&mut self) {
        self.assign(self.requested);
    }

    pub(crate) fn formatted_value(&self) -> String {
        if self.continuous {
            self.value.to_string()
        } else {
            self.spec.format(self.value)
        }
    }

    // -------------------------------------------------------------------------
    // AppContext operations (associated methods; zero impl AppContext)
    // -------------------------------------------------------------------------

    pub fn set_value(
        cx: &mut AppContext,
        entity: Entity<NumberInput>,
        value: f64,
    ) -> Result<bool, FrameworkError> {
        if !value.is_finite() {
            return Err(FrameworkError::InvalidComponentValue(entity.stable_id()));
        }
        Self::write_number(cx, entity, TextEditOrigin::Program, |input| {
            input.publish(value)
        })
    }

    pub(crate) fn set_text(
        cx: &mut AppContext,
        entity: Entity<NumberInput>,
        text: &str,
    ) -> Result<bool, FrameworkError> {
        let Some(requested) = NumberFieldSpec::parse_unsnapped(text) else {
            return Ok(false);
        };
        if nana_ui_runtime::__framework::cx_node_composing(cx, entity.stable_id())
            || !cx.read(entity, |input| {
                input.accepts_input() && input.within_bounds(requested)
            })?
        {
            return Ok(false);
        }
        Self::write_number(cx, entity, TextEditOrigin::Program, |input| {
            input.assign(requested)
        })?;
        Ok(true)
    }

    pub fn step_value_in(
        cx: &mut AppContext,
        entity: Entity<NumberInput>,
        steps: i32,
    ) -> Result<bool, FrameworkError> {
        if !cx.read(entity, NumberInput::accepts_input)?
            || nana_ui_runtime::__framework::cx_node_composing(cx, entity.stable_id())
        {
            return Ok(false);
        }
        Self::write_number(cx, entity, TextEditOrigin::Step, |input| {
            input.step_value(steps)
        })
    }

    pub fn commit(
        cx: &mut AppContext,
        entity: Entity<NumberInput>,
    ) -> Result<bool, FrameworkError> {
        if nana_ui_runtime::__framework::cx_node_composing(cx, entity.stable_id()) {
            return Ok(false);
        }
        Self::write_number(
            cx,
            entity,
            TextEditOrigin::Structural,
            NumberInput::commit_draft,
        )
    }

    fn write_number(
        cx: &mut AppContext,
        entity: Entity<NumberInput>,
        origin: TextEditOrigin,
        write: impl FnOnce(&mut NumberInput) -> bool,
    ) -> Result<bool, FrameworkError> {
        let changed = nana_ui_runtime::__framework::cx_journal_editor_edit(
            cx,
            entity,
            origin,
            |input, cx| write_number_field(input, cx, write),
        )?;
        if origin == TextEditOrigin::Structural {
            nana_ui_runtime::__framework::cx_seal_editor_history(cx, entity.stable_id());
        }
        Ok(changed)
    }

    pub fn step_focused(
        cx: &mut AppContext,
        document: DocumentId,
        steps: i32,
    ) -> Result<bool, FrameworkError> {
        match Self::focused(cx, document) {
            Some(entity) => Self::step_value_in(cx, entity, steps),
            None => Ok(false),
        }
    }

    pub fn commit_focused(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        match Self::focused(cx, document) {
            Some(entity) => Self::commit(cx, entity),
            None => Ok(false),
        }
    }

    pub fn submit_focused(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        let Some(entity) = Self::focused(cx, document) else {
            return Ok(false);
        };
        let id = entity.stable_id();
        if cx_world(cx).ime(id).is_some() || !cx.read(entity, NumberInput::accepts_input)? {
            return Ok(false);
        }
        let committed = Self::commit(cx, entity)?;
        let observed =
            nana_ui_runtime::__framework::cx_has_event_listener::<NumberSubmitted>(cx, id);
        if observed && cx_world(cx).contains(id) {
            cx.update(entity, |input, cx| {
                cx.emit(NumberSubmitted {
                    value: input.value(),
                });
            })?;
            let world = cx_world(cx);
            let focused = world.focused(document);
            let focus_visible = world.focus_visible(document);
            if focused != Some(id) {
                nana_ui_runtime::__framework::cx_sync_interactive_style_nodes(
                    cx,
                    &[Some(id), focused, focus_visible],
                );
            }
        }
        Ok(committed || observed)
    }

    pub(crate) fn cancel_focused(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        let Some(entity) = Self::focused(cx, document) else {
            return Ok(false);
        };
        let id = entity.stable_id();
        if cx_world(cx).ime(id).is_some() || !cx.read(entity, NumberInput::accepts_input)? {
            return Ok(false);
        }
        let reverted = Self::revert_focused(cx, document)?;
        let observed =
            nana_ui_runtime::__framework::cx_has_event_listener::<NumberCancelled>(cx, id);
        if observed && cx_world(cx).contains(id) {
            cx.update(entity, |_, cx| {
                cx.emit(NumberCancelled);
            })?;
            let world = cx_world(cx);
            let focused = world.focused(document);
            let focus_visible = world.focus_visible(document);
            if focused != Some(id) {
                nana_ui_runtime::__framework::cx_sync_interactive_style_nodes(
                    cx,
                    &[Some(id), focused, focus_visible],
                );
            }
        }
        Ok(reverted || observed)
    }

    pub(crate) fn select_focused_on_entry(
        cx: &mut AppContext,
        document: DocumentId,
        node: StableNodeId,
        point: Option<(f32, f32)>,
    ) -> Result<bool, FrameworkError> {
        let Some(entity) = Self::focused(cx, document) else {
            return Ok(false);
        };
        if entity.stable_id() != node {
            return Ok(false);
        }
        if let Some((x, y)) = point {
            let (lx, ly) = layout_point(cx_world(cx), node, x, y);
            if Self::on_stepper(cx, node, lx, ly) {
                return Ok(false);
            }
        }
        if !cx.read(entity, EditableText::accepts_selection)? {
            return Ok(false);
        }
        nana_ui_runtime::__framework::cx_select_all_editable(cx, entity)?;
        Ok(true)
    }

    pub fn revert_focused(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        let Some(entity) = Self::focused(cx, document) else {
            return Ok(false);
        };
        if nana_ui_runtime::__framework::cx_node_composing(cx, entity.stable_id()) {
            return Ok(false);
        }
        Self::write_number(
            cx,
            entity,
            TextEditOrigin::Structural,
            NumberInput::revert_draft,
        )
    }

    pub(crate) fn settle_focused(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        let Some(entity) = Self::focused(cx, document) else {
            return Ok(false);
        };
        if nana_ui_runtime::__framework::cx_node_composing(cx, entity.stable_id()) {
            let mut mutations = MutationQueue::new();
            mutations.set_ime(entity.stable_id(), None);
            cx_commit_mutations(cx, mutations)?;
        }
        Self::commit(cx, entity)
    }

    pub(crate) fn focused(cx: &AppContext, document: DocumentId) -> Option<Entity<NumberInput>> {
        let target = cx_world(cx).focused(document)?;
        cx.view_entity(target)
    }

    pub(crate) fn on_stepper(cx: &AppContext, id: StableNodeId, x: f32, y: f32) -> bool {
        Self::steppers_geom(cx, id).is_some_and(|steppers| steppers.contains(x, y))
    }

    fn steppers_geom(cx: &AppContext, id: StableNodeId) -> Option<NumberSteppers> {
        cx_world(cx).text_input_geometry(id)?.steppers
    }

    pub fn stepper_at(cx: &AppContext, id: StableNodeId, x: f32, y: f32) -> Option<i32> {
        Self::steppers_geom(cx, id)?.step_at(x, y)
    }

    pub fn press_stepper(
        cx: &mut AppContext,
        id: StableNodeId,
        x: f32,
        y: f32,
    ) -> Result<bool, FrameworkError> {
        let Some(steps) = Self::stepper_at(cx, id, x, y) else {
            return Ok(false);
        };
        let Some(entity) = cx.view_entity::<NumberInput>(id) else {
            return Ok(false);
        };
        Self::step_value_in(cx, entity, steps)?;
        Ok(true)
    }

    pub(crate) fn on_unit(cx: &AppContext, id: StableNodeId, x: f32, y: f32) -> bool {
        let world = cx_world(cx);
        let Some(unit) = world
            .text_input_geometry(id)
            .and_then(|geometry| geometry.suffix.as_ref().map(|suffix| suffix.text.bounds))
        else {
            return false;
        };
        let Some(field) = world_component_layout_box(world, id) else {
            return false;
        };
        x >= unit.x - UNIT_REACH
            && x <= field.x + field.width
            && y >= field.y
            && y <= field.y + field.height
            && !Self::on_stepper(cx, id, x, y)
    }

    pub(crate) fn scrub_pressed(
        cx: &mut AppContext,
        entity: Entity<NumberInput>,
        pointer: NodePointer,
    ) -> Result<bool, FrameworkError> {
        let id = entity.stable_id();
        if pointer.button != 0
            || nana_ui_runtime::__framework::cx_node_composing(cx, id)
            || !cx.read(entity, NumberInput::accepts_scrub)?
        {
            return Ok(false);
        }
        let Some(field) = world_component_layout_box(cx_world(cx), id) else {
            return Ok(false);
        };
        let (x, y) = (pointer.x + field.x, pointer.y + field.y);
        if Self::on_stepper(cx, id, x, y) {
            return Ok(false);
        }
        let document =
            world_document_of(cx_world(cx), id).ok_or(FrameworkError::MissingView(id))?;
        if cx_world(cx).focused(document) == Some(id) {
            if !Self::on_unit(cx, id, x, y) {
                return Ok(false);
            }
            Self::commit(cx, entity)?;
        }
        cx.update_component(entity, |input, _| input.hold_scrub(pointer.x))?;
        Ok(true)
    }

    pub(crate) fn scrub_moved(
        cx: &mut AppContext,
        entity: Entity<NumberInput>,
        pointer: NodePointer,
    ) -> Result<bool, FrameworkError> {
        if !pointer.captured {
            return Ok(false);
        }
        let factor = if pointer.modifiers.control || pointer.modifiers.meta {
            SCRUB_FINE
        } else if pointer.modifiers.shift {
            SCRUB_COARSE
        } else {
            1.0
        };
        cx.update_component(entity, |input, view| {
            let Some((started, shown)) = input.drag_scrub(pointer.x, factor) else {
                return false;
            };
            if started && input.scrubbing() {
                view.emit(ScrubDragging { dragging: true });
            }
            if let Some(value) = shown {
                view.emit(NumberScrubbing { value });
            }
            true
        })
    }

    pub(crate) fn scrub_released(
        cx: &mut AppContext,
        entity: Entity<NumberInput>,
        _: NodePointer,
    ) -> Result<bool, FrameworkError> {
        let Some(end) = cx.update_component(entity, |input, _| input.end_scrub())? else {
            return Ok(false);
        };
        let id = entity.stable_id();
        let document =
            world_document_of(cx_world(cx), id).ok_or(FrameworkError::MissingView(id))?;
        match end {
            ScrubEnd::Moved { start, value } => {
                if value != start {
                    Self::write_number(cx, entity, TextEditOrigin::Structural, |input| {
                        input.assign(value)
                    })?;
                }
                cx.update_component(entity, |_, cx| {
                    cx.emit(ScrubDragging { dragging: false });
                })?;
            }
            ScrubEnd::Click => {
                let world = cx_world(cx);
                if world.focused(document) != Some(id) && world.focus_policy(id).allows_pointer() {
                    cx.focus_node_in_place(document, id)?;
                    Self::select_focused_on_entry(cx, document, id, None)?;
                }
            }
        }
        Ok(true)
    }

    pub(crate) fn scrub_left(
        cx: &mut AppContext,
        entity: Entity<NumberInput>,
    ) -> Result<(), FrameworkError> {
        Self::revert_scrub(cx, entity)?;
        Ok(())
    }

    fn revert_scrub(
        cx: &mut AppContext,
        entity: Entity<NumberInput>,
    ) -> Result<bool, FrameworkError> {
        cx.update_component(entity, |input, view| {
            let Some(start) = input.cancel_scrub() else {
                return false;
            };
            view.emit(NumberScrubbing { value: start });
            view.emit(ScrubDragging { dragging: false });
            true
        })
    }

    pub(crate) fn cancel_scrub_on_escape(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        let pointers = nana_ui_runtime::__framework::cx_hook_pointers_for_document(cx, document);
        for pointer in pointers {
            let Some(owner) = world_pointer_capture(cx_world(cx), document, pointer) else {
                continue;
            };
            let Some(entity) = cx.view_entity::<NumberInput>(owner) else {
                continue;
            };
            if !cx.read(entity, NumberInput::scrubbing)? {
                continue;
            }
            Self::revert_scrub(cx, entity)?;
            nana_ui_runtime::__framework::cx_cancel_pointer_hook(cx, document, pointer)?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn scrub_cursor_at(
        cx: &AppContext,
        node: StableNodeId,
        x: f32,
        y: f32,
    ) -> Option<CursorIcon> {
        let entity = cx.view_entity::<NumberInput>(node)?;
        let (accepts, held) = cx
            .read(entity, |input| {
                (input.accepts_scrub(), input.scrub_drag.is_some())
            })
            .ok()?;
        if !accepts {
            return None;
        }
        if held {
            return Some(CursorIcon::EwResize);
        }
        let (x, y) = world_pointer_layout_position(cx_world(cx), node, x, y)?;
        if Self::on_stepper(cx, node, x, y) {
            return None;
        }
        let document = world_document_of(cx_world(cx), node)?;
        let drags = cx_world(cx).focused(document) != Some(node) || Self::on_unit(cx, node, x, y);
        drags.then_some(CursorIcon::EwResize)
    }
}

pub(crate) fn layout_point(world: &UiWorld, target: StableNodeId, x: f32, y: f32) -> (f32, f32) {
    world_pointer_layout_position(world, target, x, y).unwrap_or((x, y))
}

pub(crate) fn holds_capture(world: &UiWorld, target: StableNodeId, pointer_id: u64) -> bool {
    world_document_of(world, target)
        .and_then(|document| world_pointer_capture(world, document, pointer_id))
        == Some(target)
}

fn write_number_field(
    input: &mut NumberInput,
    cx: &mut ViewContext<'_, NumberInput>,
    write: impl FnOnce(&mut NumberInput) -> bool,
) -> bool {
    let before = input.value();
    if !write(input) {
        return false;
    }
    if input.value() != before {
        cx.emit(NumberChanged {
            value: input.value(),
        });
    }
    true
}

fn number_text(text: &str) -> Option<std::borrow::Cow<'_, str>> {
    if !text.chars().any(char::is_control) {
        return Some(std::borrow::Cow::Borrowed(text));
    }
    let kept: String = text.chars().filter(|ch| !ch.is_control()).collect();
    (!kept.is_empty()).then_some(std::borrow::Cow::Owned(kept))
}

impl EditableText for NumberInput {
    type Change = TextChanged;
    const PLAIN: Option<TextEditorKind> = Some(TextEditorKind::Number);

    fn accepts_input(&self) -> bool {
        self.accepts_input()
    }

    fn accepts_selection(&self) -> bool {
        !self.disabled
    }

    fn committed_number(&self) -> Option<f64> {
        Some(self.value())
    }

    fn restore_committed_number(&mut self, number: f64, cx: &mut ViewContext<'_, Self>) {
        if self.restore_value(number) {
            cx.emit(NumberChanged {
                value: self.value(),
            });
        }
    }

    fn replace_selection(&mut self, text: &str) -> bool {
        number_text(text).is_some_and(|text| self.state.replace_selection(&text))
    }

    fn commit_ime_text(&mut self, text: &str) -> bool {
        number_text(text).is_some_and(|text| self.state.replace_primary_selection(&text))
    }

    fn accepts_edit_value(&self, value: &str) -> bool {
        !value.chars().any(char::is_control)
    }

    fn state(&self) -> &TextInputState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut TextInputState {
        &mut self.state
    }

    fn change(&self) -> TextChanged {
        TextChanged {
            value: self.state.value.clone(),
            selection: self.state.selection,
        }
    }
}

pub const SCRUB_SPAN_PX: f64 = 150.0;
const SCRUB_SLOP: f32 = nana_ui_core::space::XXS;
const SCRUB_FINE: f64 = 0.1;
const SCRUB_COARSE: f64 = 10.0;
const UNIT_REACH: f32 = nana_ui_core::space::SM;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScrubEnd {
    Click,
    Moved { start: f64, value: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct NumberScrub {
    pub(crate) origin: f32,
    pub(crate) last: f32,
    pub(crate) raw: f64,
    pub(crate) start: f64,
    pub(crate) moved: bool,
}

pub fn install_number_input_capabilities(caps: &mut CapabilityRegistry) {
    caps.set(NumericStepOps {
        step: NumberInput::step_focused,
        submit: NumberInput::submit_focused,
        on_stepper: NumberInput::on_stepper,
    });
    caps.add_edit_canceller(NumberInput::cancel_focused);
    caps.add_pre_barrier_escape(NumberInput::cancel_scrub_on_escape);
}

static NUMBER_INPUT_POINTER_OPS: PointerOps = PointerOps {
    press: Some(|cx, press| {
        if !press.activation_click
            && NumberInput::press_stepper(cx, press.target, press.x, press.y)?
        {
            cx.release_pointer(press.document, press.pointer_id);
        }
        Ok(())
    }),
    select_on_focus_entry: Some(NumberInput::select_focused_on_entry),
    presses_before_focus: true,
    cursor_at: Some(NumberInput::scrub_cursor_at),
    ..PointerOps::EMPTY
};

static NUMBER_SCRUB_POINTER: NodePointerHooks<NumberInput> = NodePointerHooks {
    moved: NumberInput::scrub_moved,
    left: NumberInput::scrub_left,
    pressed: NumberInput::scrub_pressed,
    released: NumberInput::scrub_released,
    wheel: |_, _, _| Ok(false),
};

static NUMBER_INPUT_A11Y: A11yBehavior = A11yBehavior {
    step: Some(|cx, id, steps| NumberInput::step_value_in(cx, Entity::from_stable_id(id), steps)),
    set_text: Some(|cx, id, text| NumberInput::set_text(cx, Entity::from_stable_id(id), text)),
    activate_context_menu_index: None,
    focus_context_menu_index: None,
    activate_select_option: None,
    adjust_range: None,
    set_expanded: None,
    set_range_value: None,
};

static NUMBER_INPUT_FOCUS: FocusBehavior = FocusBehavior {
    on_blur_settle: Some(NumberInput::settle_focused),
    on_focus_lost: None,
};

impl ComponentView for NumberInput {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::NUMBER_INPUT.type_id);

    fn reconcile(&mut self, mut next: Self) {
        next.scrub_drag = self.scrub_drag.filter(|_| next.accepts_scrub());
        if next.scrubbing() {
            next.value = self.value;
            next.state = self.state.clone();
        }
        *self = next;
    }

    const BEHAVIOR: TypeBehavior<Self> = TypeBehavior {
        capabilities: Some(install_number_input_capabilities),
        editable: Some(&Editable::<Self>::EDITOR_HOOKS),
        pointer_ops: Some(&NUMBER_INPUT_POINTER_OPS),
        pointer: Some(&NUMBER_SCRUB_POINTER),
        a11y: Some(&NUMBER_INPUT_A11Y),
        focus: Some(&NUMBER_INPUT_FOCUS),
        control: Some(&crate::view::controls::control_fields::NumberInput),
        ..TypeBehavior::NONE
    };

    fn share_layouts(&mut self, share: &mut dyn FnMut(&mut Arc<nana_ui_core::LayoutStyle>)) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "number-input".into(),
        }
    }

    fn wants_recipe_reproject() -> bool {
        true
    }

    fn recipe_dependency_mask() -> ThemeDependencyMask {
        ThemeDependencyMask::RECIPE_INPUT
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let visual = TextInputVisual {
            placeholder: Arc::clone(&self.placeholder),
            size: self.size,
            secure: false,
            invalid: self.invalid,
            steppers: self.steppers,
            character_counter: None,
            diagnostics: Arc::from([]),
            matches: Arc::from([]),
            color_swatches: Arc::from([]),
            atoms: Arc::from([]),
            line_numbers: false,
            indent_guides: None,
            folds: Arc::from([]),
            git_marks: Arc::from([]),
            editor_options: TextEditorRenderOptions {
                suffix: self.unit.clone(),
                ..TextEditorRenderOptions::default()
            },
        };
        if nana_ui_runtime::__framework::world_widget_visual_as::<TextInputVisual>(world, id)
            != Some(&visual)
        {
            mutations.set_widget_visual(id, Some(visual));
        }
        let node_theme = world.node_theme(id);
        let mut effective_style = self.style.clone();
        apply_input_recipe(
            &mut effective_style,
            node_theme.recipes().input(),
            false,
            self.invalid,
            self.style_override,
            node_theme,
        );
        if self.scrubbing() {
            effective_style.set_background(Some(nana_ui_core::SemanticColorRole::Hover));
        }
        project_text_field(
            id,
            world,
            mutations,
            TextFieldProjection {
                state: &self.state,
                label: &self.label,
                disabled: self.disabled,
                busy: false,
                editable: self.accepts_input(),
                invalid: self.invalid,
                multiline: false,
                style: &effective_style,
                highlight: None,
                numeric: Some((self.step_base(), self.reachable_spec())),
                description: self.unit.clone(),
            },
        );
    }
}
