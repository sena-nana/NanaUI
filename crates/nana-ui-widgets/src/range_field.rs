//! A range's assembled children: the reset button its
//! [`RangeField::default_value`] puts at one end of the row (see
//! [`RangeField::reset_side`]), and the number
//! field a [`RangeField::value_thumb`] types in. Both lie over the range's
//! own parts (#384) as absolutely placed children, so the row's layout stays
//! the range's: its parts reserve the button's square and the capsule's
//! place, and the children are hung there.

use std::sync::Arc;

use nana_ui_core::{ControlPadding, LengthSpec, PositionSpec, ThemeExpr, ThemeToken};
use nana_ui_runtime::Icons;

use crate::range::{RangeParts, RangeResetSide};
use crate::{NumberFieldSpec, NumberInput, RangeField};
use nana_ui_runtime::__framework::view_components::format_range_value;
use nana_ui_runtime::{
    Activate, AppContext, DocumentId, Entity, FocusWithinChanged, FrameworkError, IconButton,
    NumberChanged, RangeChanged, RangeInput,
};

impl RangeField {
    /// Create or refresh `range`'s reset button and number field. A range
    /// with neither a default value nor a value thumb assembles nothing.
    pub fn assemble(
        cx: &mut AppContext,
        range: Entity<RangeField>,
    ) -> Result<bool, FrameworkError> {
        let existing_parts =
            nana_ui_runtime::__framework::cx_assembled_slot::<RangeParts>(cx, range.stable_id())
                .copied();
        let wanted = existing_parts.is_some()
            || cx.read(range, |range| {
                range.default_value.is_some() || range.draws_value_thumb()
            })?;
        if !wanted {
            return Ok(false);
        }
        let document =
            nana_ui_runtime::__framework::world_document_of(cx.world(), range.stable_id())
                .ok_or(FrameworkError::MissingView(range.stable_id()))?;
        let snapshot = cx.read(range, Clone::clone)?;
        let alive = existing_parts.filter(|parts| {
            [parts.reset, parts.input]
                .iter()
                .all(|id| cx.world().contains(*id))
        });
        let created = alive.is_none();
        let reset_label = Arc::clone(&cx.world().framework_strings().range_field_reset);
        let parts = match alive {
            Some(parts) => parts,
            None => {
                let reset = cx.create_detached_component(
                    document,
                    IconButton::tool(Icons::Reset, Arc::clone(&reset_label)),
                )?;
                cx.observe(reset, range, |range, _: &Activate, cx| {
                    let Some(default) = range.default_value else {
                        return;
                    };
                    let value = range.quantize(default);
                    if range.disabled || range.value == value {
                        return;
                    }
                    range.value = value;
                    if let Some(drag) = range.dragging.as_mut() {
                        drag.initial_value = value;
                    }
                    cx.emit(RangeInput { value });
                    cx.emit(RangeChanged { value });
                    cx.reassemble();
                })?;
                let input = cx.create_detached_component(document, NumberInput::continuous(0.0))?;
                cx.observe(input, range, |range, event: &NumberChanged, cx| {
                    if !range.editing || range.disabled {
                        return;
                    }
                    let value = range.quantize(event.value);
                    if value != range.value {
                        range.value = value;
                        cx.emit(RangeInput { value });
                        cx.emit(RangeChanged { value });
                        cx.reassemble();
                    }
                })?;
                cx.on(range, |range, event: &FocusWithinChanged, cx| {
                    if !event.focused && range.editing {
                        range.editing = false;
                        cx.reassemble();
                    }
                })?;
                RangeParts {
                    reset: reset.stable_id(),
                    input: input.stable_id(),
                }
            }
        };
        let reset_shown = snapshot.default_value.is_some() && snapshot.rail.is_none();
        let reset_disabled = snapshot.disabled || snapshot.at_default();
        let reset_side = snapshot.reset_side;
        let half_square = cx.world().theme().spacing().page / 2.0;
        nana_ui_runtime::__framework::cx_append_children(
            cx,
            range.stable_id(),
            &[parts.reset, parts.input],
        )?;
        if created {
            nana_ui_runtime::__framework::cx_set_assembled_slot(cx, range.stable_id(), parts);
            cx.reproject_component(range)?;
        }
        cx.update_component(
            Entity::<IconButton>::from_stable_id(parts.reset),
            |button, _| {
                let layout = Arc::make_mut(&mut button.style.layout);
                button.disabled = reset_disabled;
                button.label = Arc::clone(&reset_label);
                layout.hidden = !reset_shown;
                layout.position = PositionSpec::Absolute;
                let inset = Some(ThemeExpr::token(ThemeToken::ControlPadding(
                    ControlPadding::Field,
                )));
                let (start, end) = match reset_side {
                    RangeResetSide::Start => (inset, None),
                    RangeResetSide::End => (None, inset),
                };
                layout.theme.offset_left = start;
                layout.theme.offset_right = end;
                layout.offset_top = Some(LengthSpec::percent_offset_inline(50.0, -half_square));
            },
        )?;
        let editing = snapshot.editing && snapshot.draws_value_thumb();
        let capsule_width = snapshot.draws_value_thumb().then(|| {
            let id = range.stable_id();
            let spacing = cx.world().theme().spacing();
            let typography =
                nana_ui_runtime::__framework::world_node_theme(cx.world(), id).typography();
            let style = nana_ui_runtime::__framework::world_computed_style(cx.world(), id);
            let font_size = style
                .as_ref()
                .map_or_else(|| snapshot.size.text_size_in(typography), |s| s.font_size);
            let font_weight = style
                .as_ref()
                .map_or(Some(typography.medium), |s| s.font_weight);
            let measure = nana_ui_runtime::__framework::world_chrome_text_measure(cx.world(), id);
            let limits = [
                format_range_value(snapshot.minimum, snapshot.step),
                format_range_value(snapshot.maximum, snapshot.step),
                format_range_value(snapshot.value, snapshot.step),
            ];
            let text_width = limits
                .iter()
                .map(|text| measure.tabular_width(text, font_size, font_weight))
                .fold(0.0, f32::max);
            (text_width + spacing.md + spacing.md).max(spacing.page + spacing.page)
        });
        if snapshot.capsule_width != capsule_width {
            cx.update_component(range, |field, _| {
                field.capsule_width = capsule_width;
            })?;
        }
        let field_height = snapshot.size.height_in(cx.world().theme().metrics());
        let placement = editing.then(|| Self::edit_placement(cx, range)).flatten();
        let spec = NumberFieldSpec {
            minimum: Some(snapshot.minimum),
            maximum: Some(snapshot.maximum),
            step: snapshot.step,
            precision: range_precision(snapshot.step),
        };
        cx.update_component(
            Entity::<NumberInput>::from_stable_id(parts.input),
            |input, _| {
                input.spec = spec;
                input.size = snapshot.size;
                input.steppers = false;
                input.disabled = snapshot.disabled;
                input.label = snapshot
                    .accessible_name
                    .clone()
                    .or_else(|| snapshot.label.clone());
                let layout = Arc::make_mut(&mut input.style.layout);
                layout.hidden = !editing;
                layout.position = PositionSpec::Absolute;
                layout.offset_top =
                    Some(LengthSpec::percent_offset_inline(50.0, -field_height / 2.0));
                if let Some((left, width)) = placement {
                    layout.offset_left = Some(LengthSpec::Px(left));
                    layout.width = Some(LengthSpec::Px(width));
                }
            },
        )?;
        Ok(created)
    }

    fn edit_placement(cx: &AppContext, range: Entity<RangeField>) -> Option<(f32, f32)> {
        let id = range.stable_id();
        let thumb = Self::geometry(cx.world(), id).and_then(|g| g.value_thumb)?;
        let bounds = nana_ui_runtime::__framework::world_component_layout_box(cx.world(), id)?;
        let border = nana_ui_runtime::__framework::world_node_style(cx.world(), id)
            .map_or(0.0, |style| style.layout.resolved_border_width());
        let spacing = cx.world().theme().spacing();
        let width = thumb.capsule.width + spacing.xl + spacing.xl;
        let centre = thumb.capsule.x + thumb.capsule.width / 2.0 - bounds.x - border;
        let room = (bounds.width - border - border).max(width);
        Some(((centre - width / 2.0).clamp(0.0, room - width), width))
    }

    pub fn begin_edit(
        cx: &mut AppContext,
        range: Entity<RangeField>,
    ) -> Result<bool, FrameworkError> {
        Self::begin_edit_focus(cx, range, true)
    }

    pub(crate) fn begin_edit_in_place(
        cx: &mut AppContext,
        range: Entity<RangeField>,
    ) -> Result<bool, FrameworkError> {
        Self::begin_edit_focus(cx, range, false)
    }

    fn begin_edit_focus(
        cx: &mut AppContext,
        range: Entity<RangeField>,
        reveal: bool,
    ) -> Result<bool, FrameworkError> {
        let document =
            nana_ui_runtime::__framework::world_document_of(cx.world(), range.stable_id())
                .ok_or(FrameworkError::MissingView(range.stable_id()))?;
        let Some(value) = cx.update_component(range, |range, _| {
            if range.disabled || range.editing || !range.draws_value_thumb() {
                return None;
            }
            range.editing = true;
            Some(range.value)
        })?
        else {
            return Ok(false);
        };
        let Some(parts) =
            nana_ui_runtime::__framework::cx_assembled_slot::<RangeParts>(cx, range.stable_id())
                .copied()
        else {
            return Ok(false);
        };
        let input = Entity::<NumberInput>::from_stable_id(parts.input);
        cx.update_component(input, |input, _| {
            input.assign(value);
        })?;
        if reveal {
            cx.focus_node(document, parts.input)?;
        } else {
            cx.focus_node_in_place(document, parts.input)?;
        }
        cx.select_all_focused_text(document)?;
        Ok(true)
    }

    pub(crate) fn end_focused_edit(
        cx: &mut AppContext,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        let Some(range) = cx
            .world()
            .focused(document)
            .and_then(|input| cx.world().parent_id(input))
            .and_then(|parent| cx.view_entity::<RangeField>(parent))
        else {
            return Ok(false);
        };
        let editing = cx.update_component(range, |range, _| {
            std::mem::replace(&mut range.editing, false)
        })?;
        if editing {
            cx.focus_node_in_place(document, range.stable_id())?;
        }
        Ok(editing)
    }

    pub(crate) fn activate(
        cx: &mut AppContext,
        range: Entity<RangeField>,
    ) -> Result<bool, FrameworkError> {
        Self::begin_edit(cx, range)
    }
}

/// The decimals a range's values are written with: its step's.
fn range_precision(step: f64) -> u8 {
    format_range_value(step, step)
        .split_once('.')
        .map_or(0, |(_, decimals)| decimals.len() as u8)
}

#[cfg(test)]
mod tests;
