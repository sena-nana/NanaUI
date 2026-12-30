use std::sync::Arc;

use crate::internal::range_field_style;
use nana_ui_runtime::__framework::view_components::{
    format_range_value, project_common, with_unit,
};
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentView, Entity, FrameworkError,
    InteractionState, MutationQueue, NodeKind, NodeStyle, RangeAdjustment, RangeChanged,
    RangeDragging, RangeInput, StableNodeId, TextContent, TextHorizontalAlignment, UiWorld,
};

/// A mark on a [`RangeField`] track. `value` uses the range's own units.
/// An empty `label` draws the mark without a name.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeMarker {
    pub value: f64,
    pub label: Arc<str>,
}

impl RangeMarker {
    pub fn new(value: f64, label: impl Into<Arc<str>>) -> Self {
        Self {
            value,
            label: label.into(),
        }
    }
}

/// Distance from either end of a default [`RangeField`] (with no label, readout,
/// bounds, or reset button) to the start/end of its track.
///
/// Equals the default field horizontal padding plus half the standard thumb
/// diameter (`size.text_size() / 2.0`), matching [`RangeField::track_inset`]
/// for a default normal slider. Applications drawing an external scale or meter
/// alongside a [`RangeField`] can align to [`RangeField::track_inset`].
pub const fn range_track_inset(size: nana_ui_core::ControlSize) -> f32 {
    nana_ui_core::UI_METRICS.field_padding_x + size.text_size() / 2.0
}

/// Which end of a [`RangeField`]'s row its reset button sits at; see
/// [`RangeField::reset_side`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum RangeResetSide {
    /// Before the label, the minimum and the track.
    Start,
    /// After the track, the maximum and the readout.
    #[default]
    End,
}

/// Shape of a passive tick or marker on a [`RangeField`] track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum RangeTickShape {
    /// A short vertical bar across the rail.
    #[default]
    Tick,
    /// A 45-degree rotated square centered on the track.
    Diamond,
    /// A circular dot centered on the track.
    Dot,
    /// A pair of short marks at the control's top and bottom edges, in line
    /// with the value. A value thumb leaves them showing when it stands on
    /// them, so they can mark a value the thumb should be seen to reach.
    Notch,
}

/// A passive tick or marker painted along a [`RangeField`] track.
///
/// Unlike [`RangeMarker`], ticks do not snap pointer drags; they only decorate
/// the track along its true geometry. Values outside `minimum..=maximum` or
/// non-finite values are ignored.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeTick {
    pub value: f64,
    pub shape: RangeTickShape,
    pub filled: bool,
    pub tone: Option<nana_ui_core::SemanticColorRole>,
    pub color: Option<[f32; 4]>,
}

impl RangeTick {
    pub const fn new(value: f64) -> Self {
        Self {
            value,
            shape: RangeTickShape::Tick,
            filled: true,
            tone: None,
            color: None,
        }
    }

    pub const fn tick(value: f64) -> Self {
        Self::new(value)
    }

    pub const fn diamond(value: f64) -> Self {
        Self {
            shape: RangeTickShape::Diamond,
            ..Self::new(value)
        }
    }

    pub const fn dot(value: f64) -> Self {
        Self {
            shape: RangeTickShape::Dot,
            ..Self::new(value)
        }
    }

    pub const fn notch(value: f64) -> Self {
        Self {
            shape: RangeTickShape::Notch,
            ..Self::new(value)
        }
    }

    pub const fn shape(mut self, shape: RangeTickShape) -> Self {
        self.shape = shape;
        self
    }

    pub const fn filled(mut self, filled: bool) -> Self {
        self.filled = filled;
        self
    }

    pub const fn tone(mut self, tone: nana_ui_core::SemanticColorRole) -> Self {
        self.tone = Some(tone);
        self
    }

    pub const fn color(mut self, color: [f32; 4]) -> Self {
        self.color = Some(color);
        self
    }
}

/// Visual representation of a [`RangeTick`] projected onto `0.0..=1.0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeVisualTick {
    pub ratio: f32,
    pub shape: RangeTickShape,
    pub filled: bool,
    pub tone: Option<nana_ui_core::SemanticColorRole>,
    pub color: Option<[f32; 4]>,
}

/// Theme-resolved tick ready for [`RangeVisual::paint_with_geometry`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeGeometryTick {
    pub ratio: f32,
    pub shape: RangeTickShape,
    pub filled: bool,
    pub color: [f32; 4],
}

/// How close a pointer must be, in logical pixels, before a press or drag
/// lands on a marker instead of the proportional position: the same slop a
/// resize handle gives a pointer near it.
const RANGE_MARKER_SNAP_PX: f32 = nana_ui_core::space::SM;

#[derive(Debug, Clone, PartialEq)]
pub struct RangeField {
    pub value: f64,
    pub minimum: f64,
    pub maximum: f64,
    pub step: f64,
    pub page_step: f64,
    /// Marks drawn on the track. A value outside the range is neither drawn
    /// nor hittable. The volume slider leaves this empty.
    pub markers: Arc<[RangeMarker]>,
    /// Passive ticks/markers drawn along the track without pointer snapping.
    pub ticks: Arc<[RangeTick]>,
    /// Read-only live cursor value along the track (paint-only update).
    /// Non-finite values are not drawn; out-of-range values clamp to the ends.
    pub indicator: Option<f64>,
    pub label: Option<Arc<str>>,
    pub unit: Option<Arc<str>>,
    /// When false, the current-value (and unit) readout is omitted so the track
    /// can fill the control. Accessibility still exposes the numeric value.
    pub show_value: bool,
    /// When false, [`Self::label`] names the slider for accessibility only and
    /// the track takes the width the drawn label would have used.
    pub show_label: bool,
    /// Spoken name in place of the visible one (`aria-label`): for a control
    /// drawn without text, or several sharing one visible word. `None` keeps
    /// the visible label.
    pub accessible_name: Option<Arc<str>>,
    /// Said after the name by assistive technology (`aria-description`),
    /// never drawn. `None` says nothing more.
    pub accessible_description: Option<Arc<str>>,
    pub size: nana_ui_core::ControlSize,
    /// `Some(girth)` draws only a rail that thick across the whole box; see
    /// [`Self::rail`].
    pub rail: Option<f32>,
    /// `Some(stops)` paints the track as this gradient; see
    /// [`Self::track_gradient`].
    pub track_gradient: Option<Arc<[nana_ui_core::GradientStop]>>,
    /// `Some(value)`: the track from this value to the maximum is a caution
    /// zone; see [`Self::caution_from`].
    pub caution_from: Option<f64>,
    /// Draw the value inside a wide capsule thumb instead of beside the
    /// track; see [`Self::value_thumb`].
    pub value_thumb: bool,
    /// Write the minimum and the maximum at the ends of the track; see
    /// [`Self::show_bounds`].
    pub show_bounds: bool,
    /// `Some(value)` gives the row a button that puts this value back;
    /// see [`Self::default_value`].
    pub default_value: Option<f64>,
    /// Which end of the row the reset button sits at; see
    /// [`Self::reset_side`].
    pub reset_side: RangeResetSide,
    /// Typing a value: the assembled number field lies over the capsule and
    /// has the focus. Only a value thumb types.
    pub editing: bool,
    /// When true, omit the default horizontal field padding so the track runs
    /// flush with the control's box edges (unless caller style sets its own).
    pub flush_track: bool,
    pub disabled: bool,
    pub invalid: bool,
    pub dragging: Option<RangeDragState>,
    pub style: NodeStyle,
    pub(crate) capsule_width: Option<f32>,
    pub(crate) asked: AskedRange,
}

/// The ends and the value as they were last written, before the ends were put
/// in order and the value held between them. The ends and the value can be
/// bound apart and arrive in any order, one at a time; what is shown is worked
/// out from all of them again, so a value past the old maximum comes back once
/// the new one is in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AskedRange {
    minimum: f64,
    maximum: f64,
    value: f64,
}

/// The children a range assembles: the reset button and the number field a
/// value thumb types in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RangeParts {
    pub(crate) reset: StableNodeId,
    pub(crate) input: StableNodeId,
}

/// `value` as [`AskedRange`] keeps it: one that is not finite is the minimum,
/// wherever that moves.
fn asked_value(value: f64) -> f64 {
    if value.is_finite() {
        value
    } else {
        f64::NEG_INFINITY
    }
}

/// A pointer drag on a range in progress.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeDragState {
    pub pointer_id: u64,
    /// The value a cancel restores.
    pub initial_value: f64,
    /// Where the press landed, in the range's layout space.
    pub(crate) press_x: f32,
    /// The pointer's last position.
    pub(crate) last_x: f32,
    /// The unquantized value the pointer reached last.
    pub(crate) last_raw: f64,
    /// `Some((x, value))`: the drag is relative, the value moving from
    /// `value` by the pointer's travel from `x` (a press on a value thumb,
    /// or once Alt has changed the pace). `None`: the pointer's position
    /// picks the value.
    pub(crate) anchor: Option<(f32, f64)>,
    /// Alt held at the last move: the drag moves at a tenth of the pace.
    pub(crate) fine: bool,
    /// The press landed on the value thumb's capsule.
    pub(crate) on_thumb: bool,
    /// The pointer has travelled past the click slop since the press.
    pub(crate) moved: bool,
}

impl RangeDragState {
    /// A drag by `pointer_id` starting at `initial_value`; the pointer's
    /// position picks the value.
    pub fn new(pointer_id: u64, initial_value: f64) -> Self {
        Self {
            pointer_id,
            initial_value,
            press_x: 0.0,
            last_x: 0.0,
            last_raw: initial_value,
            anchor: None,
            fine: false,
            on_thumb: false,
            moved: false,
        }
    }

    /// Whether Alt (Option) held at the last move slows the drag to a tenth
    /// of its pace. An application with a snap of its own leaves a fine drag
    /// alone, as the markers do.
    pub const fn is_fine(&self) -> bool {
        self.fine
    }
}

impl RangeField {
    /// Builds a range field, repairing inconsistent bounds instead of failing.
    ///
    /// Non-finite or inverted bounds fall back to `0.0..=1.0`; a non-finite or
    /// non-positive `step` falls back to one hundredth of the span; `value` is
    /// clamped into the resulting range and quantized.
    pub fn new(value: f64, minimum: f64, maximum: f64, step: f64) -> Self {
        let (minimum, maximum) = if minimum.is_finite() && maximum.is_finite() && minimum < maximum
        {
            (minimum, maximum)
        } else {
            (0.0, 1.0)
        };
        let step = if step.is_finite() && step > 0.0 {
            step
        } else {
            (maximum - minimum) / 100.0
        };
        let mut field = Self {
            value: minimum,
            minimum,
            maximum,
            step,
            page_step: step * 10.0,
            markers: Arc::from([]),
            ticks: Arc::from([]),
            indicator: None,
            label: None,
            unit: None,
            show_value: true,
            show_label: true,
            accessible_name: None,
            accessible_description: None,
            size: nana_ui_core::ControlSize::Medium,
            rail: None,
            track_gradient: None,
            caution_from: None,
            value_thumb: false,
            show_bounds: false,
            default_value: None,
            reset_side: RangeResetSide::End,
            editing: false,
            flush_track: false,
            disabled: false,
            invalid: false,
            dragging: None,
            style: range_field_style(),
            capsule_width: None,
            asked: AskedRange {
                minimum,
                maximum,
                value: minimum,
            },
        };
        field.place(value);
        field
    }

    /// Shows `value`, and keeps it for when the ends move.
    pub(crate) fn place(&mut self, value: f64) {
        self.asked.value = asked_value(value);
        self.value = self.quantize(self.asked.value);
    }

    /// Whether [`Self::place`] would change anything.
    pub(crate) fn places(&self, value: f64) -> bool {
        self.last_asked().value != asked_value(value)
    }

    /// Moves the minimum. One past the maximum leaves the range empty at the
    /// minimum until the maximum follows; a non-finite one is ignored.
    pub(crate) fn place_minimum(&mut self, minimum: f64) {
        self.place_ends(AskedRange {
            minimum,
            ..self.last_asked()
        });
    }

    /// Moves the maximum; see [`Self::place_minimum`].
    pub(crate) fn place_maximum(&mut self, maximum: f64) {
        self.place_ends(AskedRange {
            maximum,
            ..self.last_asked()
        });
    }

    pub(crate) fn places_minimum(&self, minimum: f64) -> bool {
        minimum.is_finite() && self.last_asked().minimum != minimum
    }

    pub(crate) fn places_maximum(&self, maximum: f64) -> bool {
        maximum.is_finite() && self.last_asked().maximum != maximum
    }

    /// What was last written, by a binding or straight into the fields.
    fn last_asked(&self) -> AskedRange {
        let mut asked = self.asked;
        if self.minimum != asked.minimum || self.maximum != asked.maximum.max(asked.minimum) {
            asked.minimum = self.minimum;
            asked.maximum = self.maximum;
        }
        if self.value != self.quantize(asked.value) {
            asked.value = self.value;
        }
        asked
    }

    fn place_ends(&mut self, asked: AskedRange) {
        if !asked.minimum.is_finite() || !asked.maximum.is_finite() {
            return;
        }
        self.asked = asked;
        self.minimum = asked.minimum;
        self.maximum = asked.maximum.max(asked.minimum);
        self.value = self.quantize(asked.value);
    }

    pub fn markers(mut self, markers: impl Into<Arc<[RangeMarker]>>) -> Self {
        self.markers = markers.into();
        self
    }
    pub fn ticks(mut self, ticks: impl Into<Arc<[RangeTick]>>) -> Self {
        self.ticks = ticks.into();
        self
    }
    pub fn indicator(mut self, indicator: Option<f64>) -> Self {
        self.indicator = indicator;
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
    pub fn show_label(mut self, show_label: bool) -> Self {
        self.show_label = show_label;
        self
    }

    /// See [`Self::accessible_name`](field@Self::accessible_name); an empty
    /// name is none.
    pub fn accessible_name(mut self, name: impl Into<Arc<str>>) -> Self {
        let name = name.into();
        self.accessible_name = (!name.is_empty()).then_some(name);
        self
    }

    /// See [`Self::accessible_description`](field@Self::accessible_description);
    /// an empty description is none.
    pub fn accessible_description(mut self, description: impl Into<Arc<str>>) -> Self {
        let description = description.into();
        self.accessible_description = (!description.is_empty()).then_some(description);
        self
    }
    pub fn show_value(mut self, show_value: bool) -> Self {
        self.show_value = show_value;
        self
    }
    pub fn size(mut self, size: nana_ui_core::ControlSize) -> Self {
        self.size = size;
        Arc::make_mut(&mut self.style.layout)
            .theme
            .control_typography(size);
        self
    }
    /// Draw only a rail `girth` thick, filled up to the value, across the
    /// whole box: no drawn label, value readout or field padding, and no
    /// thumb unless the range has keyboard focus. The box keeps its own
    /// height, so a thin rail can sit in a taller hit area. The label still
    /// names the slider for assistive technology. A girth that is not finite
    /// and positive keeps the regular look.
    pub fn rail(mut self, girth: f32) -> Self {
        self.rail = (girth.is_finite() && girth > 0.0).then_some(girth);
        self
    }
    /// Paint the track as a gradient through `stops`, from the minimum end
    /// to the maximum end, for a scale whose values are colours (a hue or an
    /// opacity strip). The strip has no fill up to the value and no field
    /// padding, and the thumb is a [`nana_ui_runtime::scene_contract::ContrastRing`] so it reads on
    /// any stop. Label, readout, keyboard steps and the slider semantics are
    /// unchanged; pair it with [`Self::show_value`]`(false)` for a bare
    /// strip. Fewer than two stops keep the regular track; the painter reads
    /// the first eight, as it does for any linear gradient. A rail
    /// ([`Self::rail`]) wins over it.
    pub fn track_gradient(mut self, stops: impl Into<Arc<[nana_ui_core::GradientStop]>>) -> Self {
        let stops: Arc<[nana_ui_core::GradientStop]> = stops.into();
        self.track_gradient = (stops.len() >= 2).then_some(stops);
        self
    }
    /// Mark the track from `value` up to the maximum as a caution zone: a
    /// stretch the value may enter but is past what is usual (gain over
    /// 100%). That stretch of the rail and of the fill is painted in the
    /// theme's warning colour; the thumb, the value, the steps and the
    /// slider semantics are unchanged, and nothing stops the value at its
    /// edge (pair it with a marker there for a stop). A value outside the
    /// range marks nothing. A rail ([`Self::rail`]) or a gradient track
    /// ([`Self::track_gradient`]) wins over it.
    pub fn caution_from(mut self, value: f64) -> Self {
        self.caution_from = Some(value);
        self
    }
    /// Draw the value inside the thumb: a wide accent capsule as wide as
    /// the widest value, whose ends stay on the track, over a thin rail
    /// filled up to its centre. No readout is drawn beside the track. A
    /// press on the capsule drags from where the value is instead of
    /// jumping to the pointer; a click on it, or Enter, types a value into
    /// a number field laid over it. A rail ([`Self::rail`]) or a gradient
    /// track ([`Self::track_gradient`]) keeps its own thumb.
    pub fn value_thumb(mut self, value_thumb: bool) -> Self {
        self.value_thumb = value_thumb;
        self
    }
    /// Write the minimum at the start of the track and the maximum, with
    /// the unit, at its end, at the caption size.
    pub fn show_bounds(mut self, show_bounds: bool) -> Self {
        self.show_bounds = show_bounds;
        self
    }
    /// Give the row a compact reset button that sets this value (a
    /// commit, as [`nana_ui_runtime::AppContext::set_range_value`]). The button is
    /// disabled while the range holds it. `None` has no button.
    pub fn default_value(mut self, default_value: Option<f64>) -> Self {
        self.default_value = default_value.filter(|value| value.is_finite());
        self
    }
    /// Put the [`Self::default_value`] reset button at this end of the row:
    /// [`RangeResetSide::End`] (the default) after the track, the maximum
    /// and the readout; [`RangeResetSide::Start`] before the label, the
    /// minimum and the track.
    pub fn reset_side(mut self, side: RangeResetSide) -> Self {
        self.reset_side = side;
        self
    }
    /// Omit the default horizontal field inset so the track runs flush with
    /// the control's edges.
    pub fn flush_track(mut self, flush: bool) -> Self {
        self.flush_track = flush;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }
    /// Whether the value is drawn in the thumb: [`Self::value_thumb`], with
    /// neither a rail nor a gradient track taking the thumb's place.
    pub fn draws_value_thumb(&self) -> bool {
        self.value_thumb && self.rail.is_none() && self.track_gradient.is_none()
    }
    /// The range at its default value, the reset button then disabled.
    pub fn at_default(&self) -> bool {
        self.default_value
            .is_none_or(|default| self.quantize(default) == self.value)
    }
    /// Sets the page step, ignoring a non-finite or non-positive value.
    pub fn page_step(mut self, page_step: f64) -> Self {
        if page_step.is_finite() && page_step > 0.0 {
            self.page_step = page_step;
        }
        self
    }
    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }
    /// Distance from either end of the control (without label, readout, bounds,
    /// or reset button) to the corresponding end of its track, covering normal,
    /// `rail`, `track_gradient`, and `value_thumb` modes.
    pub fn track_inset(&self) -> f32 {
        let padding = self.horizontal_padding_inset();
        if self.rail.is_some() {
            padding
        } else if self.track_gradient.is_some() {
            padding + nana_ui_core::space::XXXL / 2.0
        } else if self.draws_value_thumb() {
            padding
                + self
                    .capsule_width
                    .map_or(nana_ui_core::space::PAGE, |w| w / 2.0)
        } else {
            padding + self.size.text_size() / 2.0
        }
    }

    fn horizontal_padding_inset(&self) -> f32 {
        if let Some(nana_ui_core::LengthSpec::Px(px)) =
            self.style.layout.padding_left.or(self.style.layout.padding)
        {
            return px.max(0.0);
        }
        if self.rail.is_some() || self.track_gradient.is_some() || self.flush_track {
            self.style
                .control_padding_x_step()
                .map_or(0.0, |p| p.resolve(nana_ui_core::UI_METRICS))
        } else {
            self.style
                .control_padding_x_step()
                .unwrap_or(nana_ui_core::ControlPadding::Field)
                .resolve(nana_ui_core::UI_METRICS)
        }
    }

    pub fn ratio(&self) -> f32 {
        let span = self.maximum - self.minimum;
        if span > 0.0 {
            ((self.value - self.minimum) / span) as f32
        } else {
            0.0
        }
    }
    pub fn quantize(&self, value: f64) -> f64 {
        let steps = ((value.clamp(self.minimum, self.maximum) - self.minimum) / self.step).round();
        let quantized = (self.minimum + steps * self.step).clamp(self.minimum, self.maximum);
        if quantized == 0.0 { 0.0 } else { quantized }
    }

    /// Snap `value` to the nearest in-range marker within [`RANGE_MARKER_SNAP_PX`]
    /// along a track `track_width` logical pixels wide.
    pub fn snap_to_marker(&self, track_width: f32, value: f64) -> f64 {
        let span = self.maximum - self.minimum;
        if !(span.is_finite() && span > 0.0 && track_width.is_finite() && track_width > 0.0) {
            return value;
        }
        let mut best: Option<(f32, f64)> = None;
        for marker in self.markers.iter() {
            if !marker.value.is_finite()
                || marker.value < self.minimum
                || marker.value > self.maximum
            {
                continue;
            }
            let distance = (((marker.value - value) / span).abs() as f32) * track_width;
            if distance <= RANGE_MARKER_SNAP_PX
                && best.is_none_or(|(nearest, _)| distance < nearest)
            {
                best = Some((distance, marker.value));
            }
        }
        best.map_or(value, |(_, snapped)| snapped)
    }

    /// The value a pointer at `x` selects. Within [`RANGE_MARKER_SNAP_PX`] of
    /// a marker, that marker wins over the proportional position.
    pub fn value_at(&self, track_x: f32, track_width: f32, x: f32) -> f64 {
        let span = self.maximum - self.minimum;
        let ratio = if track_width > 0.0 {
            ((x - track_x) / track_width).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let proportional = self.minimum + f64::from(ratio) * span;
        self.snap_to_marker(track_width, proportional)
    }

    /// Where the caution zone begins along the track, `0.0..1.0`; none
    /// without one, on a rail or a gradient track, or when it would begin
    /// outside the range or at its very end.
    fn caution_ratio(&self) -> Option<f32> {
        if self.rail.is_some() || self.track_gradient.is_some() {
            return None;
        }
        let from = self.caution_from.filter(|from| from.is_finite())?;
        let span = self.maximum - self.minimum;
        if !(span.is_finite() && span > 0.0) || from < self.minimum || from >= self.maximum {
            return None;
        }
        Some(((from - self.minimum) / span) as f32)
    }

    fn marker_ratios(&self) -> Arc<[f32]> {
        let span = self.maximum - self.minimum;
        if !(span.is_finite() && span > 0.0) {
            return Arc::from([]);
        }
        Arc::from(
            self.markers
                .iter()
                .filter_map(|marker| {
                    if !marker.value.is_finite()
                        || marker.value < self.minimum
                        || marker.value > self.maximum
                    {
                        return None;
                    }
                    let ratio = ((marker.value - self.minimum) / span) as f32;
                    (0.0..=1.0).contains(&ratio).then_some(ratio)
                })
                .collect::<Vec<_>>(),
        )
    }

    fn indicator_ratio(&self) -> Option<f32> {
        let value = self.indicator.filter(|value| value.is_finite())?;
        let span = self.maximum - self.minimum;
        if !(span.is_finite() && span > 0.0) {
            return None;
        }
        Some(((value - self.minimum) / span).clamp(0.0, 1.0) as f32)
    }

    fn tick_visuals(&self) -> Arc<[RangeVisualTick]> {
        let span = self.maximum - self.minimum;
        if !(span.is_finite() && span > 0.0) || self.ticks.is_empty() {
            return Arc::from([]);
        }
        Arc::from(
            self.ticks
                .iter()
                .filter_map(|tick| {
                    if !tick.value.is_finite()
                        || tick.value < self.minimum
                        || tick.value > self.maximum
                    {
                        return None;
                    }
                    let ratio = ((tick.value - self.minimum) / span) as f32;
                    (0.0..=1.0).contains(&ratio).then_some(RangeVisualTick {
                        ratio,
                        shape: tick.shape,
                        filled: tick.filled,
                        tone: tick.tone,
                        color: tick.color,
                    })
                })
                .collect::<Vec<_>>(),
        )
    }
}

static RANGE_DRAG_OPS: nana_ui_runtime::__framework::ActiveDragOps =
    nana_ui_runtime::__framework::ActiveDragOps {
        pre_gesture: false,
        cancel_on_touch_scroll: true,
        cancel_on_escape: true,
        update: |cx, doc, _, ptr, x, y, _| {
            let alt = nana_ui_runtime::__framework::cx_pointer_modifiers(cx, doc, ptr).alt;
            RangeField::update_drag_at(cx, doc, ptr, x, y, alt)
        },
        end: |cx, doc, _, ptr, _, _, _, cancel| RangeField::end_drag(cx, doc, ptr, cancel),
    };

static RANGE_POINTER_OPS: nana_ui_runtime::__framework::hooks::PointerOps =
    nana_ui_runtime::__framework::hooks::PointerOps {
        press: Some(|cx, press| {
            RangeField::begin_drag_at(
                cx,
                press.document,
                press.pointer_id,
                press.target,
                press.x,
                press.y,
            )?;
            Ok(())
        }),
        is_value_range: true,
        cancel_capture: Some(|cx, id, mutations| {
            let entity = Entity::<RangeField>::from_stable_id(id);
            let mut range = cx.read(entity, Clone::clone).ok()?;
            if let Some(dragging) = range.dragging {
                range.place(dragging.initial_value);
            }
            range.dragging = None;
            range.project(id, cx.world(), mutations);
            Some(Box::new(range))
        }),
        end_value_drag: Some(RangeField::end_drag_on),
        ..nana_ui_runtime::__framework::hooks::PointerOps::EMPTY
    };

static RANGE_A11Y: nana_ui_runtime::__framework::hooks::A11yBehavior =
    nana_ui_runtime::__framework::hooks::A11yBehavior {
        adjust_range: Some(|cx, id, adj| RangeField::adjust(cx, Entity::from_stable_id(id), adj)),
        set_range_value: Some(|cx, id, val| {
            RangeField::set_value(cx, Entity::from_stable_id(id), val)
        }),
        activate_context_menu_index: None,
        focus_context_menu_index: None,
        activate_select_option: None,
        step: None,
        set_expanded: None,
        set_text: None,
    };

impl ComponentView for RangeField {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::RANGE_FIELD.type_id);

    const BEHAVIOR: nana_ui_runtime::scene_contract::TypeBehavior<Self> =
        nana_ui_runtime::scene_contract::TypeBehavior {
            capabilities: Some(|caps| {
                caps.add_edit_ender(RangeField::end_focused_edit);
                crate::value_input::install_number_input_capabilities(caps);
            }),
            key: Some(|cx, document, _, key| {
                match nana_ui_runtime::RangeAdjustment::from_key(key) {
                    Some(adjustment) => RangeField::adjust_focused(cx, document, adjustment),
                    None => Ok(false),
                }
            }),
            activation: Some(RangeField::activate),
            assembler: Some(RangeField::assemble),
            pointer_ops: Some(&RANGE_POINTER_OPS),
            a11y: Some(&RANGE_A11Y),
            slot_projector: Some(Self::project_with_slots),
            control: Some(&crate::view::controls::control_fields::RangeField),
            ..nana_ui_runtime::scene_contract::TypeBehavior::NONE
        };

    fn reconcile(&mut self, mut next: Self) {
        // Typing in progress is the user's.
        next.editing = self.editing && !next.disabled && next.draws_value_thumb();
        if next.draws_value_thumb()
            && (
                self.minimum,
                self.maximum,
                self.step,
                self.size,
                self.value_thumb,
            ) == (
                next.minimum,
                next.maximum,
                next.step,
                next.size,
                next.value_thumb,
            )
        {
            next.capsule_width = self.capsule_width;
        }
        *self = next;
    }

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "range-field".into(),
        }
    }

    // Readouts have no ordinary text node to grow their row after a theme install.
    fn wants_metrics_reproject() -> bool {
        true
    }

    fn wants_recipe_reproject() -> bool {
        true
    }

    fn recipe_dependency_mask() -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::RECIPE_RANGE
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        self.project_with_parts(id, world, mutations, false);
    }
}

impl RangeField {
    fn project_with_slots(
        cx: &nana_ui_runtime::AppContext,
        id: StableNodeId,
        view: &Self,
        world: &UiWorld,
        mutations: &mut MutationQueue,
    ) {
        view.project_with_parts(
            id,
            world,
            mutations,
            nana_ui_runtime::__framework::cx_assembled_slot::<RangeParts>(cx, id).is_some(),
        );
    }

    fn project_with_parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        mutations: &mut MutationQueue,
        has_parts: bool,
    ) {
        let value = format_range_value(self.value, self.step);
        let rail = self.rail.filter(|girth| girth.is_finite() && *girth > 0.0);
        let track_gradient = self.track_gradient.clone().filter(|_| rail.is_none());
        let value_thumb = self.draws_value_thumb();
        let show_value = self.show_value && rail.is_none() && !value_thumb;
        let visual = RangeVisual {
            label: self
                .label
                .clone()
                .filter(|_| self.show_label && rail.is_none()),
            value: if show_value {
                Arc::clone(&value)
            } else {
                Arc::from("")
            },
            limits: (show_value || value_thumb).then(|| {
                [
                    format_range_value(self.minimum, self.step),
                    format_range_value(self.maximum, self.step),
                ]
            }),
            unit: if show_value { self.unit.clone() } else { None },
            size: self.size,
            ratio: self.ratio(),
            markers: self.marker_ratios(),
            ticks: self.tick_visuals(),
            indicator: self.indicator_ratio(),
            caution: self.caution_ratio(),
            invalid: self.invalid,
            rail,
            track_gradient: track_gradient.clone(),
            value_thumb: value_thumb.then(|| Arc::clone(&value)),
            editing: value_thumb && self.editing,
            bounds: (self.show_bounds && rail.is_none()).then(|| {
                [
                    format_range_value(self.minimum, self.step),
                    with_unit(
                        format_range_value(self.maximum, self.step),
                        self.unit.as_deref(),
                    ),
                ]
            }),
            reset: (self.default_value.is_some() && rail.is_none()).then_some(self.reset_side),
        };
        if world.widget_visual_as::<RangeVisual>(id) != Some(&visual) {
            mutations.set_widget_visual(id, Some(visual));
        }
        if world.text(id).is_some_and(|text| !text.is_empty()) {
            mutations.set_text(
                id,
                TextContent {
                    value: String::new().into(),
                },
            );
        }
        let mut effective_style = self.style.clone();
        {
            let layout = Arc::make_mut(&mut effective_style.layout);
            if layout.width.is_none() {
                layout.width = Some(nana_ui_core::LengthSpec::Fill);
            }
        }
        if effective_style.layout.height.is_none()
            && effective_style.layout.theme.height.is_none()
            && !matches!(
                effective_style.control_height_step(),
                Some(nana_ui_core::ControlHeight::Exact(_))
            )
        {
            let theme = world.node_theme(id);
            let mut resolved = (*effective_style.layout).clone();
            effective_style.layout.theme.apply(&mut resolved, theme);
            let font = resolved.font_size.unwrap_or(theme.typography().body);
            let line_height =
                resolved
                    .line_height
                    .or(Some(nana_ui_core::LineHeightSpec::Absolute(
                        theme.typography().line,
                    )));
            let line = nana_ui_core::text_line_box_height_px(font, line_height);
            let caption_line = nana_ui_core::text_line_box_height_px(
                self.size.caption_size_in(theme.typography()),
                line_height,
            );
            let thumb = if track_gradient.is_some() {
                theme.spacing().xxxl
            } else if value_thumb {
                nana_ui_runtime::__framework::range_value_thumb_height(
                    self.size,
                    theme.typography(),
                    theme.spacing(),
                )
            } else {
                self.size.text_size_in(theme.typography())
            };
            let padding = resolved.resolved_padding();
            let vertical_padding = effective_style
                .control_padding_y_step()
                .map_or(padding.top + padding.bottom, |padding| {
                    padding.resolve(theme.metrics()) * 2.0
                });
            let border = resolved.resolved_border_edges();
            let minimum =
                line.max(caption_line).max(thumb) + vertical_padding + border.top + border.bottom;
            let control_minimum = effective_style
                .control_height_step()
                .map_or(self.size.height_in(theme.metrics()), |height| {
                    height.resolve(theme.metrics())
                });
            let authored_minimum = match resolved.min_height {
                Some(nana_ui_core::LengthSpec::Px(minimum)) => minimum,
                _ => 0.0,
            };
            effective_style.set_control_height(None);
            let layout = Arc::make_mut(&mut effective_style.layout);
            layout.min_height = Some(nana_ui_core::LengthSpec::Px(
                minimum.max(control_minimum).max(authored_minimum),
            ));
            layout.theme.min_height = None;
        }
        if rail.is_none() && track_gradient.is_none() && !self.flush_track {
            if effective_style.control_padding_x_step().is_none() {
                effective_style.set_control_padding_x(Some(nana_ui_core::ControlPadding::Field));
            }
        }
        if has_parts {
            // The containing block of the reset button and the number field,
            // which lie over the row's parts.
            Arc::make_mut(&mut effective_style.layout).position =
                nana_ui_core::PositionSpec::Relative;
        }
        if self.invalid {
            effective_style.set_border(Some(nana_ui_core::SemanticColorRole::Danger));
            // The default style states its border in the base layer, which
            // paints over the slot.
            effective_style.interaction.base.border = Some(nana_ui_core::SemanticColorRole::Danger);
        }
        match world.node_theme(id).recipes().range().disabled_opacity {
            Some(opacity) => {
                effective_style.interaction.disabled = nana_ui_runtime::SemanticPaint::default();
                if self.disabled {
                    let layout = Arc::make_mut(&mut effective_style.layout);
                    layout.opacity = Some(layout.opacity.unwrap_or(1.0) * opacity);
                }
            }
            None => {
                effective_style.interaction.disabled.foreground =
                    Some(nana_ui_core::SemanticColorRole::Muted);
            }
        }
        project_common(
            id,
            world,
            mutations,
            &effective_style,
            InteractionState {
                pointer_events: !self.disabled,
                focusable: !self.disabled,
            },
            AccessibilityState {
                role: AccessibilityRole::Slider,
                label: self.accessible_name.clone().or_else(|| self.label.clone()),
                description: self.accessible_description.clone(),
                value: Some(match &self.unit {
                    Some(unit) => Arc::from(format!("{} {}", value, unit)),
                    None => value,
                }),
                disabled: self.disabled,
                invalid: self.invalid,
                numeric_minimum: Some(self.minimum),
                numeric_maximum: Some(self.maximum),
                numeric_step: Some(self.step),
                numeric_value: Some(self.value),
                ..AccessibilityState::default()
            },
        );
    }
}

/// Slot used by [`RangeVisual`] for its minimum-bound label, past marker, thumb and focus-ring slots.
pub const RANGE_MINIMUM_SLOT: u64 = 1 << 20;
/// Slot used by [`RangeVisual`] for its maximum-bound label.
pub const RANGE_MAXIMUM_SLOT: u64 = RANGE_MINIMUM_SLOT + 1;
/// Slot used by [`RangeVisual`] for its value-thumb capsule label.
pub const RANGE_THUMB_TEXT_SLOT: u64 = RANGE_MINIMUM_SLOT + 2;
/// Slot used by [`RangeVisual`] for its value readout: past the shape slots,
/// which count up from 5 with the markers and ticks.
pub const RANGE_VALUE_TEXT_SLOT: u64 = RANGE_MINIMUM_SLOT + 3;
/// Slot used by [`RangeVisual`] for its unit, after the value readout.
pub const RANGE_UNIT_TEXT_SLOT: u64 = RANGE_MINIMUM_SLOT + 4;

/// The theme's [`nana_ui_core::RangeRecipe`] resolved for one range. A piece
/// it leaves out is painted by the node's own style.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RangePaint {
    pub filled: Option<[f32; 4]>,
    pub rest: Option<[f32; 4]>,
    pub thumb: Option<[f32; 4]>,
}

/// Page- or node-local derived geometry for a [`RangeVisual`] node.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeGeometry {
    pub label: Option<nana_ui_runtime::scene_contract::ComponentTextRegion>,
    pub value: nana_ui_runtime::scene_contract::ComponentTextRegion,
    pub unit: Option<nana_ui_runtime::scene_contract::ComponentTextRegion>,
    pub track: nana_ui_runtime::LayoutBox,
    /// Theme-resolved thickness of the painted rail inside the thumb band.
    pub track_girth: f32,
    pub border_width: f32,
    /// The ring a gradient track's thumb is drawn as; `None` for the regular filled track.
    pub thumb_ring: Option<nana_ui_runtime::scene_contract::ContrastRing>,
    /// The minimum and the maximum written at the track's ends.
    pub bounds: Option<[nana_ui_runtime::scene_contract::ComponentTextRegion; 2]>,
    /// The capsule a value thumb is drawn as, at the current value.
    pub value_thumb: Option<nana_ui_runtime::RangeValueThumb>,
    /// The caution zone and its theme-resolved colours.
    pub caution: Option<nana_ui_runtime::RangeCaution>,
    /// Theme-resolved live cursor color when [`RangeVisual::indicator`] is set.
    pub indicator_color: Option<[f32; 4]>,
    /// The track's colours the theme's range recipe states.
    pub paint: RangePaint,
    /// Theme-resolved passive ticks along the track.
    pub ticks: Arc<[RangeGeometryTick]>,
    /// The control's top and bottom edges, where [`RangeTickShape::Notch`]
    /// marks stand.
    pub edges: [f32; 2],
}

/// Widget visual projected by [`RangeField`].
#[derive(Debug, Clone, PartialEq)]
pub struct RangeVisual {
    pub label: Option<Arc<str>>,
    pub value: Arc<str>,
    pub limits: Option<[Arc<str>; 2]>,
    pub unit: Option<Arc<str>>,
    pub size: nana_ui_core::ControlSize,
    pub ratio: f32,
    /// Positions along the track, each in `0.0..=1.0`.
    pub markers: Arc<[f32]>,
    /// Passive decorated ticks along the track, each in `0.0..=1.0`.
    pub ticks: Arc<[RangeVisualTick]>,
    /// Read-only live cursor ratio along the track, in `0.0..=1.0`.
    pub indicator: Option<f32>,
    /// `Some(ratio)`: the track from there to its end is a caution zone.
    pub caution: Option<f32>,
    pub invalid: bool,
    /// `Some(girth)`, finite and positive: a rail that thick across the whole content box.
    pub rail: Option<f32>,
    /// `Some(stops)`: the track is this gradient with a [`nana_ui_runtime::scene_contract::ContrastRing`] thumb.
    pub track_gradient: Option<Arc<[nana_ui_core::GradientStop]>>,
    /// `Some(text)`: the thumb is a wide capsule with the value written in it.
    pub value_thumb: Option<Arc<str>>,
    /// The value is being typed: the capsule makes way for the number field laid over it.
    pub editing: bool,
    /// The formatted minimum and maximum written at the ends of the track.
    pub bounds: Option<[Arc<str>; 2]>,
    /// `Some(side)`: the row keeps the reset button's square at that end.
    pub reset: Option<RangeResetSide>,
}

/// A range's text before placement: its label, its bounds, the value's
/// fixed slot and its unit, and the reset button's square, beside a track
/// that takes the rest of the row. Intrinsic measure ([`Self::extent`]),
/// placement ([`range_parts`]) and the track's lane ([`range_track_lane`])
/// all read this one declaration (#384).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RangeInputs {
    /// The label's natural width, when it draws one.
    pub label: Option<f32>,
    /// The value's slot: the wider of the formatted minimum and maximum,
    /// when the readout shows. A value between them always fits, so moving
    /// it never lays anything out.
    pub value: Option<f32>,
    /// The unit's natural width beside the value.
    pub unit: Option<f32>,
    /// The minimum's and the maximum's natural widths, when the range writes
    /// its bounds at the ends of its track.
    pub bounds: Option<[f32; 2]>,
    /// The reset button's square at the start of the row, when it has one
    /// there.
    pub leading: Option<f32>,
    /// The reset button's square at the end of the row, when it has one
    /// there.
    pub trailing: Option<f32>,
    /// Between the label and the track, and the track and the readout.
    pub gap: f32,
}

impl RangeInputs {
    fn readout(&self) -> f32 {
        self.value.unwrap_or(0.0).max(0.0) + self.unit.unwrap_or(0.0).max(0.0)
    }

    /// What the range's text and its gaps take across the row.
    pub fn extent(&self) -> f32 {
        let gap = self.gap.max(0.0);
        let beside = |width: f32| width.max(0.0) + gap;
        self.leading.map_or(0.0, beside)
            + self.label.map_or(0.0, beside)
            + self
                .bounds
                .map_or(0.0, |[minimum, maximum]| beside(minimum) + beside(maximum))
            + if self.readout() > 0.0 {
                beside(self.readout())
            } else {
                0.0
            }
            + self.trailing.map_or(0.0, beside)
    }
}

/// A range's leading reset square and its label at the start of `content`
/// (the label at most 28% of it: a long label is cut short rather than
/// squeezing the track), then its minimum; its maximum, value slot, unit and
/// trailing reset square at the end, each the content box's height; the
/// track's lane is what is left between them.
fn range_parts(
    content: nana_ui_runtime::LayoutBox,
    inputs: RangeInputs,
) -> nana_ui_runtime::__framework::layout_engine::parts::ContentParts {
    use nana_ui_core::{AlignSpec, FlexDirection, JustifySpec};
    use nana_ui_runtime::__framework::layout_engine::Size;
    use nana_ui_runtime::__framework::layout_engine::parts::{FlexPart, content_parts, flex_parts};
    use nana_ui_runtime::LayoutPartKind;
    let gap = inputs.gap.max(0.0);
    let text = |kind, width: Option<f32>, gap_after: f32| {
        width.map(|width| {
            let mut part = FlexPart::new(
                kind,
                Size {
                    width: width.max(0.0),
                    height: content.height,
                },
            );
            part.align = AlignSpec::Stretch;
            part.shrink = 1.0;
            part.gap_after = gap_after;
            part
        })
    };
    let square = |kind, square: f32, gap_after: f32| {
        let mut part = FlexPart::new(
            kind,
            Size {
                width: square.max(0.0),
                height: square.max(0.0).min(content.height),
            },
        );
        part.align = AlignSpec::Center;
        part.gap_after = gap_after;
        part
    };
    let leading = inputs
        .leading
        .map(|width| square(LayoutPartKind::LeadingContent, width, gap));
    let label = inputs.label.map(|width| {
        let mut part = FlexPart::new(
            LayoutPartKind::Label,
            Size {
                width: width.max(0.0).min(content.width * 0.28),
                height: content.height,
            },
        );
        part.align = AlignSpec::Stretch;
        part.gap_after = gap;
        part
    });
    let [minimum, maximum] = inputs.bounds.map_or([None, None], |[minimum, maximum]| {
        [Some(minimum), Some(maximum)]
    });
    let readout = inputs.readout() > 0.0;
    let after_readout = if inputs.trailing.is_some() { gap } else { 0.0 };
    let mut lane = FlexPart::new(LayoutPartKind::ComponentContent, Size::default());
    lane.grow = 1.0;
    lane.gap_after = if maximum.is_some() || readout || inputs.trailing.is_some() {
        gap
    } else {
        0.0
    };
    let [leading, label, minimum, _, maximum, value, unit, trailing] = flex_parts(
        content,
        FlexDirection::Row,
        JustifySpec::Start,
        false,
        [
            leading,
            label,
            text(LayoutPartKind::Minimum, minimum, gap),
            Some(lane),
            text(
                LayoutPartKind::Maximum,
                maximum,
                if readout { gap } else { after_readout },
            ),
            text(
                LayoutPartKind::Value,
                inputs.value,
                if inputs.unit.is_some() {
                    0.0
                } else {
                    after_readout
                },
            ),
            text(LayoutPartKind::Detail, inputs.unit, after_readout),
            inputs
                .trailing
                .map(|width| square(LayoutPartKind::TrailingContent, width, 0.0)),
        ],
    );
    // A range keeps one reset square, at one end: it shares a slot.
    content_parts([leading.or(trailing), label, minimum, maximum, value, unit])
}

/// The lane a range's track runs in: from past its leading reset square,
/// label and minimum (and gap) to before its maximum, readout and trailing
/// reset square (and gap), read from its published `parts`.
fn range_track_lane(
    content: nana_ui_runtime::LayoutBox,
    parts: &nana_ui_runtime::__framework::layout_engine::parts::ContentParts,
    gap: f32,
) -> nana_ui_runtime::LayoutBox {
    use nana_ui_runtime::__framework::layout_engine::parts::part_bounds;
    use nana_ui_runtime::LayoutPartKind;
    let gap = gap.max(0.0);
    let start = [
        LayoutPartKind::LeadingContent,
        LayoutPartKind::Label,
        LayoutPartKind::Minimum,
    ]
    .into_iter()
    .filter_map(|kind| part_bounds(parts, kind))
    .map(|part| part.x + part.width + gap)
    .fold(content.x, f32::max);
    let end = [
        LayoutPartKind::Maximum,
        LayoutPartKind::Value,
        LayoutPartKind::Detail,
        LayoutPartKind::TrailingContent,
    ]
    .into_iter()
    .filter_map(|kind| part_bounds(parts, kind))
    .map(|part| part.x - gap)
    .fold(content.x + content.width, f32::min);
    nana_ui_runtime::LayoutBox {
        x: start,
        width: (end - start).max(0.0),
        ..content
    }
}

impl RangeVisual {
    pub(crate) fn inputs(&self, id: StableNodeId, world: &UiWorld) -> Option<RangeInputs> {
        if self.rail.is_some() {
            return None;
        }
        let style = world.computed_style(id)?;
        let node_theme = world.node_theme(id);
        let typography = node_theme.typography();
        let measure = nana_ui_runtime::__framework::world_chrome_text_measure(world, id);
        let value = self
            .limits
            .as_ref()
            .filter(|_| self.value_thumb.is_none())
            .map(|limits| {
                limits
                    .iter()
                    .map(|limit| measure.tabular_width(limit, style.font_size, style.font_weight))
                    .fold(0.0, f32::max)
            });
        let caption = self.size.caption_size_in(typography);
        Some(RangeInputs {
            label: self
                .label
                .as_ref()
                .map(|label| measure.width(label, style.font_size, style.font_weight)),
            value,
            unit: self
                .unit
                .as_ref()
                .filter(|_| value.is_some())
                .map(|unit| measure.width(unit, caption, Some(typography.regular))),
            bounds: self.bounds.as_ref().map(|bounds| {
                bounds
                    .each_ref()
                    .map(|bound| measure.tabular_width(bound, caption, Some(typography.regular)))
            }),
            leading: (self.reset == Some(RangeResetSide::Start))
                .then_some(node_theme.spacing().page),
            trailing: (self.reset == Some(RangeResetSide::End))
                .then_some(node_theme.spacing().page),
            gap: nana_ui_runtime::__framework::world_range_gap_for(world, id, self.size),
        })
    }

    pub(crate) fn geometry_in(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        content: nana_ui_runtime::LayoutBox,
        style: &nana_ui_runtime::ComputedStyle,
        style_model: nana_ui_core::StyleModelRef,
        secondary: [f32; 4],
    ) -> RangeGeometry {
        let theme = world.node_theme(id);
        let typography = theme.typography();
        let spacing = theme.spacing();
        let text_region = |bounds, content: Arc<str>, muted: bool, size: f32, weight| {
            nana_ui_runtime::scene_contract::ComponentTextRegion {
                bounds,
                content: content.into(),
                color: Some(if muted {
                    secondary.into()
                } else {
                    style.color_in_authored_space().unwrap_or_else(|| {
                        style_model
                            .color(nana_ui_core::SemanticColorRole::Text)
                            .as_rgba_array()
                            .into()
                    })
                }),
                font_size: size,
                font_weight: weight,
            }
        };
        let disabled = world.accessibility(id).is_some_and(|node| node.disabled);
        let recipe = theme.recipes().range();
        let resolve = |mix: Option<nana_ui_core::SemanticColorMix>| {
            mix.map(|mix| mix.resolve(style_model).as_rgba_array())
        };
        let paint = RangePaint {
            filled: resolve(recipe.filled),
            rest: resolve(recipe.rest),
            thumb: resolve(recipe.thumb),
        };
        let indicator_color = self.indicator.map(|_| {
            style_model
                .color(if disabled {
                    nana_ui_core::SemanticColorRole::Faint
                } else {
                    nana_ui_core::SemanticColorRole::Text
                })
                .as_rgba_array()
        });
        let ticks: Arc<[RangeGeometryTick]> = Arc::from(
            self.ticks
                .iter()
                .map(|tick| {
                    let color = if disabled {
                        style_model
                            .color(nana_ui_core::SemanticColorRole::Faint)
                            .as_rgba_array()
                    } else if let Some(rgba) = tick.color {
                        rgba
                    } else if let Some(role) = tick.tone {
                        style_model.color(role).as_rgba_array()
                    } else {
                        style_model
                            .color(nana_ui_core::SemanticColorRole::Muted)
                            .as_rgba_array()
                    };
                    RangeGeometryTick {
                        ratio: tick.ratio,
                        shape: tick.shape,
                        filled: tick.filled,
                        color,
                    }
                })
                .collect::<Vec<_>>(),
        );
        if let Some(girth) = self.rail {
            let thumb_h = self.size.text_size_in(typography).min(content.height);
            return RangeGeometry {
                border_width: theme.border().hairline,
                label: None,
                value: text_region(
                    nana_ui_runtime::LayoutBox {
                        x: content.x + content.width,
                        y: content.y,
                        height: content.height,
                        ..nana_ui_runtime::LayoutBox::default()
                    },
                    Arc::clone(&self.value),
                    false,
                    self.size.text_size_in(typography),
                    Some(typography.medium),
                ),
                unit: None,
                track: nana_ui_runtime::LayoutBox {
                    y: content.y + (content.height - thumb_h) / 2.0,
                    height: thumb_h,
                    ..content
                },
                track_girth: girth.min(content.height),
                thumb_ring: None,
                bounds: None,
                value_thumb: None,
                caution: None,
                indicator_color,
                paint,
                ticks,
                edges: [content.y, content.y + content.height],
            };
        }

        let parts = nana_ui_runtime::__framework::world_component_content_parts(world, id);
        let part =
            |kind| nana_ui_runtime::__framework::layout_engine::parts::part_bounds(&parts, kind);
        let lane = range_track_lane(
            content,
            &parts,
            nana_ui_runtime::__framework::world_range_gap_for(world, id, self.size),
        );
        let thumb = if self.track_gradient.is_some() {
            spacing.xxxl
        } else if self.value_thumb.is_some() {
            nana_ui_runtime::__framework::range_value_thumb_height(self.size, typography, spacing)
        } else {
            self.size.text_size_in(typography)
        }
        .min(content.height);
        let capsule_width = self.value_thumb.as_ref().map(|text| {
            let measure = nana_ui_runtime::__framework::world_chrome_text_measure(world, id);
            let text_width = self
                .limits
                .iter()
                .flatten()
                .chain(std::iter::once(text))
                .map(|text| measure.tabular_width(text, style.font_size, style.font_weight))
                .fold(0.0, f32::max);
            (text_width + spacing.md + spacing.md)
                .max(spacing.page + spacing.page)
                .min(lane.width)
        });
        let travel = capsule_width.unwrap_or(thumb);
        let track = nana_ui_runtime::LayoutBox {
            x: lane.x + travel / 2.0,
            y: content.y + (content.height - thumb) / 2.0,
            width: (lane.width - travel).max(0.0),
            height: thumb.min(content.height),
        };
        let caution = self.caution.map(|from| nana_ui_runtime::RangeCaution {
            from,
            color: style_model
                .color(nana_ui_core::SemanticColorRole::Warning)
                .as_rgba_array(),
            thumb: !disabled && self.ratio >= from,
        });
        let value_thumb = self
            .value_thumb
            .as_ref()
            .zip(capsule_width)
            .map(|(text, width)| {
                let capsule = nana_ui_runtime::LayoutBox {
                    x: track.x + track.width * self.ratio.clamp(0.0, 1.0) - width / 2.0,
                    width,
                    ..track
                };
                let mut text = text_region(
                    capsule,
                    Arc::clone(text),
                    false,
                    style.font_size,
                    style.font_weight,
                );
                if !disabled || recipe.disabled_opacity.is_some() {
                    let on_accent = style_model.color(recipe.thumb_foreground).as_rgba_array();
                    text.color = Some(match caution.filter(|caution| caution.thumb) {
                        Some(nana_ui_runtime::RangeCaution { color: warning, .. }) => {
                            let body = style_model
                                .color(nana_ui_core::SemanticColorRole::Text)
                                .as_rgba_array();
                            if contrast(body, warning) > contrast(on_accent, warning) {
                                body.into()
                            } else {
                                on_accent.into()
                            }
                        }
                        None => on_accent.into(),
                    });
                }
                nana_ui_runtime::RangeValueThumb {
                    capsule,
                    text,
                    gap: spacing.xxs,
                    editing: self.editing,
                }
            });
        RangeGeometry {
            caution,
            border_width: theme.border().hairline,
            label: self
                .label
                .as_ref()
                .zip(part(nana_ui_runtime::LayoutPartKind::Label))
                .map(|(label, bounds)| {
                    text_region(
                        bounds,
                        Arc::clone(label),
                        false,
                        style.font_size,
                        style.font_weight,
                    )
                }),
            value: text_region(
                part(nana_ui_runtime::LayoutPartKind::Value).unwrap_or(
                    nana_ui_runtime::LayoutBox {
                        x: content.x + content.width,
                        y: content.y,
                        height: content.height,
                        ..nana_ui_runtime::LayoutBox::default()
                    },
                ),
                Arc::clone(&self.value),
                false,
                style.font_size,
                style.font_weight,
            ),
            unit: self
                .unit
                .as_ref()
                .zip(part(nana_ui_runtime::LayoutPartKind::Detail))
                .map(|(unit, bounds)| {
                    text_region(
                        bounds,
                        Arc::clone(unit),
                        true,
                        self.size.caption_size_in(typography),
                        Some(typography.regular),
                    )
                }),
            track,
            track_girth: if self.track_gradient.is_some() {
                spacing.xl
            } else {
                spacing.xs
            }
            .min(track.height),
            thumb_ring: self.track_gradient.is_some().then(|| {
                nana_ui_runtime::scene_contract::ContrastRing::from_effects(theme.effects())
            }),
            bounds: self.bounds.as_ref().and_then(|[minimum, maximum]| {
                let caption = self.size.caption_size_in(typography);
                let regular = Some(typography.regular);
                Some([
                    text_region(
                        part(nana_ui_runtime::LayoutPartKind::Minimum)?,
                        Arc::clone(minimum),
                        true,
                        caption,
                        regular,
                    ),
                    text_region(
                        part(nana_ui_runtime::LayoutPartKind::Maximum)?,
                        Arc::clone(maximum),
                        true,
                        caption,
                        regular,
                    ),
                ])
            }),
            value_thumb,
            indicator_color,
            paint,
            ticks,
            edges: [content.y, content.y + content.height],
        }
    }

    #[doc(hidden)]
    pub fn paint_with_geometry(
        &self,
        geometry: &RangeGeometry,
        bounds_width: f32,
        style: &nana_ui_runtime::ComputedStyle,
        focused: bool,
        focus_color: [f32; 4],
        focus_ring: nana_ui_core::FocusRingMetrics,
    ) -> nana_ui_runtime::scene_contract::WidgetPaintOutput {
        let mut out = nana_ui_runtime::scene_contract::WidgetPaintOutput {
            root_paint: nana_ui_runtime::scene_contract::RootSurfacePaint::CssOnly,
            ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
        };
        if let Some(bounds) = &geometry.bounds {
            for (slot, (region, alignment)) in
                [RANGE_MINIMUM_SLOT, RANGE_MAXIMUM_SLOT].into_iter().zip(
                    bounds
                        .iter()
                        .zip([TextHorizontalAlignment::End, TextHorizontalAlignment::Start]),
                )
            {
                let mut text = nana_ui_runtime::__framework::widget_visual::widget_text_region(
                    region, alignment, true,
                );
                text.tabular_nums = true;
                out.push(
                    slot,
                    nana_ui_runtime::scene_contract::WidgetPaintOp::Text(text),
                );
            }
        }
        if let Some(thumb) = geometry.value_thumb.as_ref().filter(|thumb| !thumb.editing) {
            let mut text = nana_ui_runtime::__framework::widget_visual::widget_text_region(
                &thumb.text,
                TextHorizontalAlignment::Center,
                true,
            );
            text.tabular_nums = true;
            out.push(
                RANGE_THUMB_TEXT_SLOT,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Text(text),
            );
        }
        if let Some(label) = &geometry.label {
            out.push(
                2,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
                    nana_ui_runtime::__framework::widget_visual::widget_text_region(
                        label,
                        TextHorizontalAlignment::Start,
                        true,
                    ),
                ),
            );
        }
        if !geometry.value.content.is_empty() {
            out.push(
                RANGE_VALUE_TEXT_SLOT,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
                    nana_ui_runtime::__framework::widget_visual::widget_text_region(
                        &geometry.value,
                        TextHorizontalAlignment::End,
                        true,
                    ),
                ),
            );
        }
        if let Some(unit) = &geometry.unit {
            out.push(
                RANGE_UNIT_TEXT_SLOT,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
                    nana_ui_runtime::__framework::widget_visual::widget_text_region(
                        unit,
                        TextHorizontalAlignment::Start,
                        true,
                    ),
                ),
            );
        }

        let ratio = self.ratio.clamp(0.0, 1.0);
        let value_thumb = geometry.value_thumb.as_ref();
        let track_band = geometry.track;
        let gradient = self
            .track_gradient
            .as_ref()
            .filter(|_| self.rail.is_none())
            .zip(geometry.thumb_ring);
        let thumb_extent = track_band.height.max(0.0).min(bounds_width);
        let girth = geometry.track_girth.min(track_band.height).max(0.0);
        let border_width = geometry.border_width;
        let rail = nana_ui_runtime::LayoutBox {
            x: track_band.x,
            y: track_band.y + (track_band.height - girth) / 2.0,
            width: track_band.width,
            height: girth,
        };
        let rail_radius = girth / 2.0;
        let caution = geometry
            .caution
            .filter(|_| self.rail.is_none() && gradient.is_none());
        let zone_x = caution.map(|caution| rail.x + rail.width * caution.from.clamp(0.0, 1.0));
        let plain_rail = |piece: nana_ui_runtime::LayoutBox| match zone_x {
            Some(zone_x) if zone_x < piece.x + piece.width => (
                nana_ui_runtime::LayoutBox {
                    width: (zone_x - piece.x).max(0.0),
                    ..piece
                },
                [rail_radius, 0.0, 0.0, rail_radius],
            ),
            _ => (piece, [rail_radius; 4]),
        };
        let filled_paint = geometry
            .paint
            .filled
            .map(Into::into)
            .or_else(|| style.background_paint());
        let rest_paint = geometry
            .paint
            .rest
            .map(Into::into)
            .or_else(|| style.border_color_in_authored_space());
        if let Some(thumb) = value_thumb {
            let capsule = thumb.capsule;
            let half = capsule.width / 2.0;
            let lane = nana_ui_runtime::LayoutBox {
                x: rail.x - half,
                width: rail.width + capsule.width,
                ..rail
            };
            let cut = if thumb.editing { 0.0 } else { thumb.gap };
            let before = nana_ui_runtime::LayoutBox {
                width: (capsule.x - cut - lane.x).max(0.0),
                ..lane
            };
            let after_x = capsule.x + capsule.width + cut;
            let after = nana_ui_runtime::LayoutBox {
                x: after_x,
                width: (lane.x + lane.width - after_x).max(0.0),
                ..lane
            };
            let (after, after_radius) = plain_rail(after);
            out.push(
                3,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
                    nana_ui_runtime::scene_contract::WidgetQuad {
                        rect: after,
                        fill: rest_paint,
                        corner_radius: after_radius,
                        ..nana_ui_runtime::scene_contract::WidgetQuad::default()
                    },
                ),
            );
            out.push(
                4,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
                    nana_ui_runtime::scene_contract::WidgetQuad {
                        rect: before,
                        fill: filled_paint,
                        corner_radius: [rail_radius; 4],
                        ..nana_ui_runtime::scene_contract::WidgetQuad::default()
                    },
                ),
            );
        } else if let Some((stops, _)) = gradient {
            out.push(
                3,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
                    nana_ui_runtime::scene_contract::WidgetQuad {
                        rect: rail,
                        corner_radius: [rail_radius; 4],
                        background_image: Some(nana_ui_core::BackgroundImage::Gradient(
                            nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                                angle_deg: 90.0,
                                stops: stops.to_vec(),
                            }),
                        )),
                        ..nana_ui_runtime::scene_contract::WidgetQuad::default()
                    },
                ),
            );
        } else {
            let (plain, plain_radius) = plain_rail(rail);
            out.push(
                3,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
                    nana_ui_runtime::scene_contract::WidgetQuad {
                        rect: plain,
                        fill: rest_paint,
                        corner_radius: plain_radius,
                        ..nana_ui_runtime::scene_contract::WidgetQuad::default()
                    },
                ),
            );
            out.push(
                4,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
                    nana_ui_runtime::scene_contract::WidgetQuad {
                        rect: nana_ui_runtime::LayoutBox {
                            width: rail.width * ratio,
                            ..rail
                        },
                        fill: filled_paint,
                        corner_radius: [rail_radius; 4],
                        ..nana_ui_runtime::scene_contract::WidgetQuad::default()
                    },
                ),
            );
        }
        let caution_slots = if let Some((caution, from)) = caution.zip(zone_x) {
            let (rail_span, fill_end, rail_start) = match value_thumb {
                Some(thumb) => {
                    let capsule = thumb.capsule;
                    let half = capsule.width / 2.0;
                    let cut = if thumb.editing { 0.0 } else { thumb.gap };
                    (
                        (rail.x - half, rail.x + rail.width + half),
                        capsule.x - cut,
                        capsule.x + capsule.width + cut,
                    )
                }
                None => {
                    let at = rail.x + rail.width * ratio;
                    ((rail.x, rail.x + rail.width), at, at)
                }
            };
            let pieces = [
                (5, from.max(rail_start), rail_span.1, true),
                (6, from, fill_end.min(rail_span.1), false),
            ];
            for (slot, start, end, round_end) in pieces {
                if end <= start {
                    continue;
                }
                let round_start = start > from;
                let radius = |round: bool| if round { rail_radius } else { 0.0 };
                out.push(
                    slot,
                    nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
                        nana_ui_runtime::scene_contract::WidgetQuad {
                            rect: nana_ui_runtime::LayoutBox {
                                x: start,
                                width: end - start,
                                ..rail
                            },
                            fill: Some(caution.color.into()),
                            corner_radius: [
                                radius(round_start),
                                radius(round_end),
                                radius(round_end),
                                radius(round_start),
                            ],
                            ..nana_ui_runtime::scene_contract::WidgetQuad::default()
                        },
                    ),
                );
            }
            2
        } else {
            0
        };
        let marker_base = 5 + caution_slots;
        for (index, marker) in self.markers.iter().copied().enumerate() {
            let marker = marker.clamp(0.0, 1.0);
            let tick = nana_ui_runtime::LayoutBox {
                x: track_band.x + track_band.width * marker - girth * 0.375,
                y: rail.y - girth / 2.0,
                width: girth * 0.75,
                height: rail.height + girth,
            };
            let zone_fill = caution
                .filter(|caution| marker >= caution.from)
                .map(|caution| caution.color);
            out.push(
                marker_base + index as u64,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
                    nana_ui_runtime::scene_contract::WidgetQuad {
                        rect: tick,
                        fill: zone_fill.map(Into::into).or(filled_paint),
                        border: style.border_paint().map(|color| (color, border_width)),
                        corner_radius: [border_width; 4],
                        ..nana_ui_runtime::scene_contract::WidgetQuad::default()
                    },
                ),
            );
        }
        let mut tick_slot = marker_base + self.markers.len() as u64;
        let cy = rail.y + rail.height / 2.0;
        let mut diamond_bounds: Option<[f32; 4]> = None;
        let diamond_r = (girth * 0.9)
            .max(3.5)
            .min((track_band.height * 0.45).max(3.5));
        for tick in geometry.ticks.iter() {
            let cx = track_band.x + track_band.width * tick.ratio.clamp(0.0, 1.0);
            match tick.shape {
                RangeTickShape::Tick => {
                    let w = (girth * 0.6).max(1.5);
                    let h = (rail.height + girth).min(track_band.height.max(rail.height));
                    let rect = nana_ui_runtime::LayoutBox {
                        x: cx - w / 2.0,
                        y: cy - h / 2.0,
                        width: w,
                        height: h,
                    };
                    let stroke = border_width.max(1.0);
                    out.push(
                        tick_slot,
                        nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
                            nana_ui_runtime::scene_contract::WidgetQuad {
                                rect,
                                fill: tick.filled.then_some(tick.color.into()),
                                border: (!tick.filled).then_some((tick.color.into(), stroke)),
                                corner_radius: [(w / 2.0).min(border_width); 4],
                                ..nana_ui_runtime::scene_contract::WidgetQuad::default()
                            },
                        ),
                    );
                    tick_slot += 1;
                }
                RangeTickShape::Notch => {
                    let [top, bottom] = geometry.edges;
                    let w = (girth * 0.5).max(1.5);
                    let h = (girth * 1.25).min((bottom - top) / 2.0).max(0.0);
                    for y in [top, bottom - h] {
                        out.push(
                            tick_slot,
                            nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
                                nana_ui_runtime::scene_contract::WidgetQuad {
                                    rect: nana_ui_runtime::LayoutBox {
                                        x: cx - w / 2.0,
                                        y,
                                        width: w,
                                        height: h,
                                    },
                                    fill: Some(tick.color.into()),
                                    corner_radius: [w / 2.0; 4],
                                    ..nana_ui_runtime::scene_contract::WidgetQuad::default()
                                },
                            ),
                        );
                        tick_slot += 1;
                    }
                }
                RangeTickShape::Dot => {
                    let d = (girth * 1.5).max(5.0).min(track_band.height.max(5.0));
                    let rect = nana_ui_runtime::LayoutBox {
                        x: cx - d / 2.0,
                        y: cy - d / 2.0,
                        width: d,
                        height: d,
                    };
                    let stroke = border_width.max(1.0);
                    out.push(
                        tick_slot,
                        nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
                            nana_ui_runtime::scene_contract::WidgetQuad {
                                rect,
                                fill: tick.filled.then_some(tick.color.into()),
                                border: (!tick.filled).then_some((tick.color.into(), stroke)),
                                corner_radius: [d / 2.0; 4],
                                ..nana_ui_runtime::scene_contract::WidgetQuad::default()
                            },
                        ),
                    );
                    tick_slot += 1;
                }
                RangeTickShape::Diamond => {
                    let pad = if tick.filled {
                        0.0
                    } else {
                        border_width.max(1.0)
                    };
                    let min_x = cx - diamond_r - pad;
                    let min_y = cy - diamond_r - pad;
                    let max_x = cx + diamond_r + pad;
                    let max_y = cy + diamond_r + pad;
                    diamond_bounds = Some(match diamond_bounds {
                        Some([bx0, by0, bx1, by1]) => [
                            bx0.min(min_x),
                            by0.min(min_y),
                            bx1.max(max_x),
                            by1.max(max_y),
                        ],
                        None => [min_x, min_y, max_x, max_y],
                    });
                }
            }
        }
        if let Some([bx0, by0, bx1, by1]) = diamond_bounds {
            let vec_bounds = nana_ui_runtime::LayoutBox {
                x: bx0,
                y: by0,
                width: (bx1 - bx0).max(1.0),
                height: (by1 - by0).max(1.0),
            };
            let mut behind = Vec::new();
            for tick in geometry
                .ticks
                .iter()
                .filter(|t| t.shape == RangeTickShape::Diamond)
            {
                let cx = track_band.x + track_band.width * tick.ratio.clamp(0.0, 1.0);
                let lx = cx - vec_bounds.x;
                let ly = cy - vec_bounds.y;
                let mut path = nana_ui_runtime::PaintPath::new();
                path.move_to(lx, ly - diamond_r)
                    .line_to(lx + diamond_r, ly)
                    .line_to(lx, ly + diamond_r)
                    .line_to(lx - diamond_r, ly)
                    .close();
                if tick.filled {
                    behind.push(nana_ui_runtime::PaintOp::FillPath {
                        path: Arc::new(path),
                        paint: nana_ui_runtime::ResolvedPaint::Solid(tick.color),
                    });
                } else {
                    behind.push(nana_ui_runtime::PaintOp::StrokePath {
                        path: Arc::new(path),
                        paint: nana_ui_runtime::ResolvedPaint::Solid(tick.color),
                        stroke: nana_ui_runtime::StrokeStyle::new(border_width.max(1.0))
                            .join(nana_ui_runtime::LineJoin::Miter),
                    });
                }
            }
            out.push(
                tick_slot,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Vector {
                    bounds: vec_bounds,
                    recording: Arc::new(nana_ui_runtime::PaintRecording {
                        behind_children: behind,
                        over_children: Vec::new(),
                    }),
                },
            );
            tick_slot += 1;
        }
        let _ = caution_slots;
        let indicator_quad =
            self.indicator
                .zip(geometry.indicator_color)
                .map(|(ind_ratio, ind_color)| {
                    let dot =
                        nana_ui_core::space::MD.min(track_band.height.max(nana_ui_core::space::XS));
                    let rect = nana_ui_runtime::LayoutBox {
                        x: track_band.x + track_band.width * ind_ratio.clamp(0.0, 1.0) - dot / 2.0,
                        y: cy - dot / 2.0,
                        width: dot,
                        height: dot,
                    };
                    nana_ui_runtime::scene_contract::WidgetQuad {
                        rect,
                        fill: Some(ind_color.into()),
                        corner_radius: [dot / 2.0; 4],
                        ..nana_ui_runtime::scene_contract::WidgetQuad::default()
                    }
                });
        let thumb_slot = if value_thumb.is_some() {
            if let Some(quad) = indicator_quad.clone() {
                out.push(
                    tick_slot,
                    nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(quad),
                );
                tick_slot + 1
            } else {
                tick_slot
            }
        } else {
            tick_slot
        };
        let caution_thumb = caution
            .filter(|caution| caution.thumb)
            .map(|caution| caution.color);
        let thumb_fill = caution_thumb
            .or(geometry.paint.thumb)
            .map(Into::into)
            .or_else(|| style.background_paint());
        let thumb_rect = match value_thumb {
            Some(thumb) => thumb.capsule,
            None => nana_ui_runtime::LayoutBox {
                x: track_band.x + track_band.width * ratio - thumb_extent / 2.0,
                y: track_band.y + (track_band.height - thumb_extent) / 2.0,
                width: thumb_extent,
                height: thumb_extent,
            },
        };
        let after_thumb_slot = if let Some(thumb) = value_thumb {
            if !thumb.editing {
                out.push(
                    thumb_slot,
                    nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
                        nana_ui_runtime::scene_contract::WidgetQuad {
                            rect: thumb_rect,
                            fill: thumb_fill,
                            corner_radius: [thumb_rect.height / 2.0; 4],
                            ..nana_ui_runtime::scene_contract::WidgetQuad::default()
                        },
                    ),
                );
            }
            thumb_slot + 1
        } else if let Some((_, ring)) = gradient {
            nana_ui_runtime::__framework::widget_visual::push_contrast_ring_quads(
                &mut out, thumb_slot, thumb_rect, ring,
            );
            thumb_slot + 3
        } else {
            if self.rail.is_none() || focused {
                out.push(
                    thumb_slot,
                    nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
                        nana_ui_runtime::scene_contract::WidgetQuad {
                            rect: thumb_rect,
                            fill: thumb_fill,
                            border: style.border_paint().map(|color| (color, border_width)),
                            corner_radius: [thumb_extent / 2.0; 4],
                            ..nana_ui_runtime::scene_contract::WidgetQuad::default()
                        },
                    ),
                );
            }
            thumb_slot + 1
        };
        let focus_slot = if value_thumb.is_none() {
            if let Some(quad) = indicator_quad {
                out.push(
                    after_thumb_slot,
                    nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(quad),
                );
                after_thumb_slot + 1
            } else {
                after_thumb_slot
            }
        } else {
            after_thumb_slot
        };
        if focused && !value_thumb.is_some_and(|thumb| thumb.editing) {
            let (width, offset) =
                nana_ui_runtime::__framework::widget_visual::focus_ring_stroke(focus_ring);
            let ring_width = width * border_width;
            let outset = (offset + width) * border_width;
            let ring = nana_ui_runtime::LayoutBox {
                x: thumb_rect.x - outset,
                y: thumb_rect.y - outset,
                width: thumb_rect.width + outset * 2.0,
                height: thumb_rect.height + outset * 2.0,
            };
            out.push(
                focus_slot,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
                    nana_ui_runtime::scene_contract::WidgetQuad {
                        rect: ring,
                        border: Some((focus_color.into(), ring_width)),
                        corner_radius: [ring.width.min(ring.height) / 2.0; 4],
                        ..nana_ui_runtime::scene_contract::WidgetQuad::default()
                    },
                ),
            );
        }
        out
    }
}

#[cfg(test)]
impl RangeVisual {
    pub(crate) fn in_world(world: &UiWorld, id: StableNodeId) -> Option<&Self> {
        world.widget_visual_as::<Self>(id)
    }
}

impl nana_ui_runtime::scene_contract::WidgetVisual for RangeVisual {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn dyn_eq(&self, other: &dyn std::any::Any) -> bool {
        other.downcast_ref::<Self>().is_some_and(|rhs| self == rhs)
    }

    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::COLOR_ANY
            .union(nana_ui_core::ThemeDependencyMask::METRICS)
            .union(nana_ui_core::ThemeDependencyMask::EFFECT)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_FAMILY)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_RANGE)
    }

    fn is_valid(&self) -> bool {
        self.ratio.is_finite()
            && (0.0..=1.0).contains(&self.ratio)
            && self
                .markers
                .iter()
                .all(|marker| marker.is_finite() && (0.0..=1.0).contains(marker))
            && self
                .ticks
                .iter()
                .all(|tick| tick.ratio.is_finite() && (0.0..=1.0).contains(&tick.ratio))
            && self
                .indicator
                .is_none_or(|ratio| ratio.is_finite() && (0.0..=1.0).contains(&ratio))
    }

    fn visual_parts_read_theme(&self) -> bool {
        true
    }

    fn is_document_select_target(&self) -> bool {
        true
    }

    fn content_layout_changed(&self, prev: Option<&dyn std::any::Any>) -> bool {
        prev.and_then(|p| p.downcast_ref::<Self>()).is_none_or(|a| {
            (
                &a.label,
                &a.limits,
                &a.unit,
                a.size,
                a.rail.is_some(),
                a.value_thumb.is_some(),
                &a.bounds,
                a.reset,
            ) != (
                &self.label,
                &self.limits,
                &self.unit,
                self.size,
                self.rail.is_some(),
                self.value_thumb.is_some(),
                &self.bounds,
                self.reset,
            )
        })
    }

    fn clearing_changes_content_layout(&self) -> bool {
        true
    }

    fn intrinsic_chrome_content(
        &self,
        id: StableNodeId,
        world: &UiWorld,
    ) -> nana_ui_runtime::scene_contract::WidgetVisualContent {
        nana_ui_runtime::scene_contract::WidgetVisualContent {
            width: self.inputs(id, world).map_or(0.0, |inputs| inputs.extent()),
            ..nana_ui_runtime::scene_contract::WidgetVisualContent::default()
        }
    }

    fn solve_content_parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        _bounds: nana_ui_runtime::LayoutBox,
        content: nana_ui_runtime::LayoutBox,
        _writing: nana_ui_core::WritingContext,
    ) -> Option<nana_ui_runtime::__framework::layout_engine::parts::ContentParts> {
        Some(self.inputs(id, world).map_or(
            nana_ui_runtime::__framework::layout_engine::parts::NO_CONTENT_PARTS,
            |inputs| range_parts(content, inputs),
        ))
    }

    fn paint(
        &self,
        ctx: &nana_ui_runtime::scene_contract::WidgetPaintCtx<'_>,
    ) -> nana_ui_runtime::scene_contract::WidgetPaintOutput {
        let mut geometry = self.geometry_in(
            ctx.id,
            ctx.world,
            ctx.content,
            ctx.style,
            ctx.style_model,
            ctx.secondary_text_color(),
        );
        let recipe = ctx.theme.recipes().range();
        let disabled = ctx
            .world
            .accessibility(ctx.id)
            .is_some_and(|node| node.disabled);
        let pointed = if disabled {
            None
        } else if ctx.is_pressed() {
            recipe.pressed_thumb.or(recipe.hover_thumb)
        } else if ctx.is_hovered() {
            recipe.hover_thumb
        } else {
            None
        };
        if let Some(mix) = pointed {
            geometry.paint.thumb = Some(mix.resolve(ctx.style_model).as_rgba_array());
        }
        let focus_color = ctx
            .style_model
            .color(
                ctx.theme
                    .recipes()
                    .foreground(nana_ui_core::ComponentRecipeId::Range, false),
            )
            .as_rgba_array();
        self.paint_with_geometry(
            &geometry,
            ctx.bounds.width,
            ctx.style,
            // The ring, and a rail's dot, are for keyboard focus: a press
            // focuses the slider too and shows neither.
            ctx.is_focus_visible(),
            focus_color,
            ctx.theme.metrics().focus_ring,
        )
    }
}

/// The WCAG contrast ratio between two sRGB colours, their alpha ignored.
fn contrast(a: [f32; 4], b: [f32; 4]) -> f32 {
    fn luminance(color: [f32; 4]) -> f32 {
        let linear = |channel: f32| {
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color[0]) + 0.7152 * linear(color[1]) + 0.0722 * linear(color[2])
    }
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

impl RangeField {
    /// Page-space geometry of a [`RangeVisual`] node, matching extraction.
    pub fn geometry(world: &UiWorld, id: StableNodeId) -> Option<RangeGeometry> {
        nana_ui_runtime::__framework::world_query_visual_geometry::<RangeVisual, _>(
            world,
            id,
            true,
            None,
            false,
            |visual, style| {
                let style = style?;
                let content = nana_ui_runtime::__framework::world_component_content_box(world, id)?;
                let style_model = nana_ui_runtime::__framework::world_node_style_model(world, id);
                let secondary = nana_ui_runtime::__framework::world_secondary_text_color(world, id);
                Some(visual.geometry_in(id, world, content, style, style_model, secondary))
            },
        )
    }

    pub fn set_value(
        cx: &mut AppContext,
        entity: Entity<RangeField>,
        value: f64,
    ) -> Result<bool, FrameworkError> {
        Self::write_value(cx, entity, value, true)
    }

    fn write_value(
        cx: &mut AppContext,
        entity: Entity<RangeField>,
        value: f64,
        commit: bool,
    ) -> Result<bool, FrameworkError> {
        if cx.read(entity, |range| range.disabled)? {
            return Ok(false);
        }
        if !value.is_finite() {
            return Err(FrameworkError::InvalidComponentValue(entity.stable_id()));
        }
        cx.update_component(entity, |range, cx| {
            let value = range.quantize(value);
            if range.value == value {
                return false;
            }
            range.place(value);
            cx.emit(RangeInput { value });
            if commit {
                if let Some(drag) = range.dragging.as_mut() {
                    drag.initial_value = value;
                }
                cx.emit(RangeChanged { value });
            }
            true
        })
    }

    pub fn adjust(
        cx: &mut AppContext,
        entity: Entity<RangeField>,
        adjustment: RangeAdjustment,
    ) -> Result<bool, FrameworkError> {
        let value = cx.read(entity, |range| match adjustment {
            RangeAdjustment::Decrement => range.value - range.step,
            RangeAdjustment::Increment => range.value + range.step,
            RangeAdjustment::PageDecrement => range.value - range.page_step,
            RangeAdjustment::PageIncrement => range.value + range.page_step,
            RangeAdjustment::Minimum => range.minimum,
            RangeAdjustment::Maximum => range.maximum,
        })?;
        Self::set_value(cx, entity, value)
    }

    pub fn adjust_focused(
        cx: &mut AppContext,
        document: nana_ui_runtime::DocumentId,
        adjustment: nana_ui_runtime::RangeAdjustment,
    ) -> Result<bool, FrameworkError> {
        let Some(target) = cx.world().focused(document) else {
            return Ok(false);
        };
        if !nana_ui_runtime::__framework::cx_view_is::<RangeField>(cx, target) {
            return Ok(false);
        }
        Self::adjust(cx, Entity::from_stable_id(target), adjustment)
    }

    pub(crate) fn begin_drag_at(
        cx: &mut AppContext,
        document: nana_ui_runtime::DocumentId,
        pointer_id: u64,
        target: StableNodeId,
        x: f32,
        y: f32,
    ) -> Result<bool, FrameworkError> {
        let (x, _) = crate::value_input::layout_point(cx.world(), target, x, y);
        Self::begin_drag(cx, document, pointer_id, target, x)
    }

    pub(crate) fn update_drag_at(
        cx: &mut AppContext,
        document: nana_ui_runtime::DocumentId,
        pointer_id: u64,
        x: f32,
        y: f32,
        fine: bool,
    ) -> Result<bool, FrameworkError> {
        let Some(target) =
            nana_ui_runtime::__framework::world_pointer_capture(cx.world(), document, pointer_id)
        else {
            return Ok(false);
        };
        let (x, _) = crate::value_input::layout_point(cx.world(), target, x, y);
        Self::update_drag_fine(cx, document, pointer_id, x, fine)
    }

    pub fn begin_drag(
        cx: &mut AppContext,
        document: nana_ui_runtime::DocumentId,
        pointer_id: u64,
        target: StableNodeId,
        x: f32,
    ) -> Result<bool, FrameworkError> {
        if !nana_ui_runtime::__framework::cx_view_is::<RangeField>(cx, target) {
            return Ok(false);
        }
        let (disabled, initial_value, value_thumb) = cx
            .read(Entity::<RangeField>::from_stable_id(target), |range| {
                (range.disabled, range.value, range.draws_value_thumb())
            })?;
        if disabled {
            return Ok(false);
        }
        let capsule = Self::geometry(cx.world(), target)
            .filter(|_| value_thumb)
            .and_then(|g| g.value_thumb)
            .map(|thumb| thumb.capsule);
        let on_thumb =
            capsule.is_some_and(|capsule| x >= capsule.x && x <= capsule.x + capsule.width);
        cx.update_component(Entity::<RangeField>::from_stable_id(target), |range, cx| {
            let mut drag = RangeDragState::new(pointer_id, initial_value);
            drag.press_x = x;
            drag.last_x = x;
            drag.on_thumb = on_thumb;
            drag.anchor = on_thumb.then_some((x, initial_value));
            range.dragging = Some(drag);
            cx.mutations().capture_pointer(pointer_id, target);
            cx.emit(RangeDragging { dragging: true });
        })?;
        nana_ui_runtime::__framework::cx_begin_active_drag(
            cx,
            document,
            pointer_id,
            target,
            &RANGE_DRAG_OPS,
        );
        let moved = Self::update_drag(cx, document, pointer_id, x)?;
        if value_thumb && !on_thumb {
            cx.update_component(Entity::<RangeField>::from_stable_id(target), |range, _| {
                if let Some(drag) = range.dragging.as_mut() {
                    drag.anchor = Some((x, drag.last_raw));
                }
            })?;
        }
        Ok(moved)
    }

    pub fn update_drag(
        cx: &mut AppContext,
        document: nana_ui_runtime::DocumentId,
        pointer_id: u64,
        x: f32,
    ) -> Result<bool, FrameworkError> {
        Self::update_drag_fine(cx, document, pointer_id, x, false)
    }

    pub fn update_drag_fine(
        cx: &mut AppContext,
        document: nana_ui_runtime::DocumentId,
        pointer_id: u64,
        x: f32,
        fine: bool,
    ) -> Result<bool, FrameworkError> {
        let Some(target) =
            nana_ui_runtime::__framework::world_pointer_capture(cx.world(), document, pointer_id)
        else {
            return Ok(false);
        };
        if !nana_ui_runtime::__framework::cx_view_is::<RangeField>(cx, target) {
            return Ok(false);
        }
        let Some(geometry) = Self::geometry(cx.world(), target) else {
            return Ok(false);
        };
        let track = geometry.track;
        if track.width <= 0.0 {
            return Ok(false);
        }
        let value =
            cx.update_component(Entity::<RangeField>::from_stable_id(target), |range, _| {
                let span = range.maximum - range.minimum;
                let Some(mut drag) = range.dragging else {
                    return range.value_at(track.x, track.width, x);
                };
                if drag.fine != fine {
                    drag.anchor = Some((drag.last_x, drag.last_raw));
                    drag.fine = fine;
                }
                if (x - drag.press_x).abs() >= nana_ui_core::space::XXS {
                    drag.moved = true;
                }
                let raw = match drag.anchor {
                    Some((anchor_x, anchor_value)) => {
                        let pace = if fine { 0.1 } else { 1.0 };
                        let per_pixel = span / f64::from(track.width) * pace;
                        let proportional = (anchor_value + f64::from(x - anchor_x) * per_pixel)
                            .clamp(range.minimum, range.maximum);
                        if fine {
                            proportional
                        } else {
                            range.snap_to_marker(track.width, proportional)
                        }
                    }
                    None => range.value_at(track.x, track.width, x),
                };
                drag.last_x = x;
                drag.last_raw = raw;
                range.dragging = Some(drag);
                raw
            })?;
        nana_ui_runtime::__framework::cx_value_drag(cx, |cx| {
            Self::write_value(cx, Entity::from_stable_id(target), value, false)
        })
    }

    pub fn end_drag(
        cx: &mut AppContext,
        document: nana_ui_runtime::DocumentId,
        pointer_id: u64,
        cancel: bool,
    ) -> Result<bool, FrameworkError> {
        let Some(target) =
            nana_ui_runtime::__framework::world_pointer_capture(cx.world(), document, pointer_id)
        else {
            return Ok(false);
        };
        Self::end_drag_on(cx, target, pointer_id, cancel)
    }

    pub(crate) fn end_drag_on(
        cx: &mut AppContext,
        target: StableNodeId,
        pointer_id: u64,
        cancel: bool,
    ) -> Result<bool, FrameworkError> {
        if !nana_ui_runtime::__framework::cx_view_is::<RangeField>(cx, target) {
            return Ok(false);
        }
        if let Some(document) = nana_ui_runtime::__framework::world_document_of(cx.world(), target)
        {
            nana_ui_runtime::__framework::cx_clear_active_drag(cx, document, pointer_id, target);
        }
        let held = crate::value_input::holds_capture(cx.world(), target, pointer_id);
        let mut clicked_thumb = false;
        let mut unchanged = false;
        let ended = nana_ui_runtime::__framework::cx_value_drag(cx, |cx| {
            cx.update_component(Entity::<RangeField>::from_stable_id(target), |range, cx| {
                if held {
                    cx.mutations().release_pointer(pointer_id, target);
                }
                let Some(drag) = range.dragging.take() else {
                    return false;
                };
                if range.value != drag.initial_value {
                    if cancel || range.disabled {
                        range.place(drag.initial_value);
                        cx.emit(RangeInput { value: range.value });
                    } else {
                        cx.emit(RangeChanged { value: range.value });
                    }
                }
                cx.emit(RangeDragging { dragging: false });
                unchanged = range.value == drag.initial_value;
                clicked_thumb = !cancel && drag.on_thumb && !drag.moved;
                true
            })
        })?;
        if unchanged {
            nana_ui_runtime::__framework::cx_value_drag_ends_unchanged(cx);
        }
        if clicked_thumb {
            Self::begin_edit_in_place(cx, Entity::from_stable_id(target))?;
        }
        Ok(ended)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use nana_ui_runtime::{DocumentId, LayoutViewport, RangeInput};

    #[test]
    fn range_flush_track_and_caller_padding_are_respected() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let flush = cx
            .create_component(
                document,
                RangeField::new(0.5, 0.0, 1.0, 0.1).flush_track(true),
            )
            .unwrap();
        let custom_style = NodeStyle {
            ..NodeStyle::default()
        }
        .with_control_padding_x(Some(nana_ui_core::ControlPadding::Compact));
        let custom = cx
            .create_component(
                document,
                RangeField::new(0.5, 0.0, 1.0, 0.1).style(custom_style),
            )
            .unwrap();
        let default_field = cx
            .create_component(document, RangeField::new(0.5, 0.0, 1.0, 0.1))
            .unwrap();

        assert_eq!(
            cx.world()
                .node_style(flush.stable_id())
                .unwrap()
                .control_padding_x_step(),
            None
        );
        assert_eq!(
            cx.world()
                .node_style(custom.stable_id())
                .unwrap()
                .control_padding_x_step(),
            Some(nana_ui_core::ControlPadding::Compact)
        );
        assert_eq!(
            cx.world()
                .node_style(default_field.stable_id())
                .unwrap()
                .control_padding_x_step(),
            Some(nana_ui_core::ControlPadding::Field)
        );
    }

    #[test]
    fn relative_anchor_drag_snaps_to_marker_unless_fine_and_deduplicates_input() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let inputs: Arc<Mutex<Vec<f64>>> = Arc::new(Mutex::new(Vec::new()));
        let inputs_cb = Arc::clone(&inputs);
        let field = cx
            .create_component(
                document,
                RangeField::new(0.0, 0.0, 100.0, 1.0)
                    .value_thumb(true)
                    .markers([RangeMarker::new(50.0, "Mid")]),
            )
            .unwrap();
        cx.on(field, move |_, e: &RangeInput, _| {
            inputs_cb.lock().unwrap().push(e.value);
        })
        .unwrap();
        cx.layout_document(document, LayoutViewport::new(300.0, 80.0))
            .unwrap();

        let track = RangeField::geometry(cx.world(), field.stable_id())
            .unwrap()
            .track;
        let thumb_x = track.x;
        // Start relative drag anchored at value 0.0.
        RangeField::begin_drag(&mut cx, document, 1, field.stable_id(), thumb_x).unwrap();
        // Drag to ~49% of track (within RANGE_MARKER_SNAP_PX of 50.0): snaps to 50.0 when !fine.
        let near_mid = thumb_x + track.width * 0.49;
        RangeField::update_drag_fine(&mut cx, document, 1, near_mid, false).unwrap();
        assert_eq!(cx.read(field, |f| f.value).unwrap(), 50.0);
        let count_after_snap = inputs.lock().unwrap().len();
        // Repeated drag staying on same quantized marker emits zero duplicate RangeInput.
        RangeField::update_drag_fine(&mut cx, document, 1, near_mid + 0.5, false).unwrap();
        assert_eq!(inputs.lock().unwrap().len(), count_after_snap);

        // Switching to fine mode disables marker snap so fine adjustments can leave the marker.
        RangeField::update_drag_fine(&mut cx, document, 1, near_mid + 10.0, true).unwrap();
        let fine_val = cx.read(field, |f| f.value).unwrap();
        assert!(fine_val >= 50.0);
        RangeField::end_drag(&mut cx, document, 1, false).unwrap();
    }

    #[test]
    fn range_track_inset_matches_modes_and_matches_true_track_geometry() {
        for size in [
            nana_ui_core::ControlSize::Small,
            nana_ui_core::ControlSize::Medium,
            nana_ui_core::ControlSize::Large,
        ] {
            assert_eq!(
                RangeField::new(0.0, 0.0, 1.0, 0.1).size(size).track_inset(),
                range_track_inset(size)
            );
        }
        assert!(range_track_inset(nana_ui_core::ControlSize::Small) > 0.0);

        // Rail mode has zero inset; track_gradient insets by half the gradient ring;
        // value_thumb without measured capsule falls back to standard inset, and with
        // a measured capsule uses capsule_width * 0.5.
        assert_eq!(
            RangeField::new(0.5, 0.0, 1.0, 0.1).rail(2.0).track_inset(),
            0.0
        );
        let gradient = RangeField::new(0.5, 0.0, 1.0, 0.1).track_gradient(crate::hue_spectrum());
        assert_eq!(gradient.track_inset(), nana_ui_core::space::XXXL / 2.0);

        let mut capsule = RangeField::new(0.5, 0.0, 1.0, 0.1)
            .flush_track(true)
            .value_thumb(true);
        assert_eq!(capsule.track_inset(), nana_ui_core::space::PAGE);
        capsule.capsule_width = Some(54.0);
        assert_eq!(capsule.track_inset(), 27.0);

        // Verify that laid-out RangeGeometry.track matches track_inset on both ends.
        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let field = cx
            .create_component(
                document,
                RangeField::new(50.0, 0.0, 100.0, 1.0)
                    .label("Gain")
                    .show_label(false)
                    .flush_track(true)
                    .value_thumb(true),
            )
            .unwrap();
        cx.layout_document(document, LayoutViewport::new(300.0, 60.0))
            .unwrap();
        let inset = cx.read(field, |f| f.track_inset()).unwrap();
        let bounds = cx.world().layout_box(field.stable_id()).unwrap();
        let geometry = RangeField::geometry(cx.world(), field.stable_id()).unwrap();
        assert!(inset > range_track_inset(nana_ui_core::ControlSize::Medium));
        assert!((geometry.track.x - bounds.x - inset).abs() < 0.01);
        assert!(
            ((bounds.x + bounds.width) - (geometry.track.x + geometry.track.width) - inset).abs()
                < 0.01
        );
    }

    #[test]
    fn indicator_is_paint_only_and_paints_along_true_track() {
        use nana_ui_runtime::__framework::widget_visual::WidgetVisual;

        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let field = cx
            .create_component(
                document,
                RangeField::new(80.0, 0.0, 100.0, 1.0)
                    .label("Level")
                    .show_label(false)
                    .show_value(false)
                    .indicator(Some(25.0)),
            )
            .unwrap();
        cx.layout_document(document, LayoutViewport::new(260.0, 48.0))
            .unwrap();

        let prev_visual = cx
            .world()
            .widget_visual_as::<RangeVisual>(field.stable_id())
            .unwrap()
            .clone();
        assert_eq!(prev_visual.indicator, Some(0.25));
        let geometry = RangeField::geometry(cx.world(), field.stable_id()).unwrap();
        assert!(geometry.indicator_color.is_some());

        let paint = cx.world().widget_paint(field.stable_id()).unwrap();
        let dot = paint
            .ops
            .iter()
            .filter_map(|op| match &op.op {
                nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(q)
                    if op.slot == 6 && q.fill == geometry.indicator_color.map(Into::into) =>
                {
                    Some(q)
                }
                _ => None,
            })
            .next()
            .expect("indicator dot quad at slot 6");
        let expected_x = geometry.track.x + geometry.track.width * 0.25;
        let dot_center_x = dot.rect.x + dot.rect.width * 0.5;
        assert!((dot_center_x - expected_x).abs() < 0.01);

        // Drain system work, then update indicator to 60.0: content layout must stay clean.
        let _ = cx.take_system_work();
        cx.update_component(field, |range, _| {
            range.indicator = Some(60.0);
        })
        .unwrap();
        let next_visual = cx
            .world()
            .widget_visual_as::<RangeVisual>(field.stable_id())
            .unwrap()
            .clone();
        assert_eq!(next_visual.indicator, Some(0.6));
        assert!(!next_visual.content_layout_changed(Some(&prev_visual)));
        let work = cx.take_system_work();
        assert!(
            work.layout_frontier_seeds.is_empty(),
            "indicator update must be paint-only"
        );

        // No-op write leaves visual untouched and does not dirty layout or paint.
        cx.update_component(field, |range, _| {
            range.indicator = Some(60.0);
        })
        .unwrap();
        let idle_work = cx.take_system_work();
        assert!(idle_work.is_empty());
    }

    #[test]
    fn a_notch_stands_at_both_edges_and_shows_past_a_value_thumb_on_it() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let field = cx
            .create_component(
                document,
                RangeField::new(50.0, 0.0, 100.0, 1.0)
                    .value_thumb(true)
                    .size(nana_ui_core::ControlSize::Small)
                    .ticks([RangeTick::notch(50.0)]),
            )
            .unwrap();
        cx.layout_document(document, LayoutViewport::new(260.0, 48.0))
            .unwrap();
        let geometry = RangeField::geometry(cx.world(), field.stable_id()).unwrap();
        let capsule = geometry.value_thumb.as_ref().unwrap().capsule;
        let center = geometry.track.x + geometry.track.width * 0.5;
        let marks: Vec<_> = cx
            .world()
            .widget_paint(field.stable_id())
            .unwrap()
            .ops
            .iter()
            .filter_map(|op| match &op.op {
                nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(quad)
                    if quad.rect.width < 4.0
                        && (quad.rect.x + quad.rect.width / 2.0 - center).abs() < 0.01 =>
                {
                    Some(quad.rect)
                }
                _ => None,
            })
            .collect();
        let [top, bottom] = marks[..] else {
            panic!("a notch is two marks, got {marks:?}");
        };
        assert_eq!(top.y, geometry.edges[0]);
        assert_eq!(bottom.y + bottom.height, geometry.edges[1]);
        assert!(top.y < capsule.y, "clear above the thumb");
        assert!(
            bottom.y + bottom.height > capsule.y + capsule.height,
            "and below it"
        );
    }

    #[test]
    fn ticks_paint_tick_diamond_and_dot_along_track_and_filter_out_of_range() {
        use nana_ui_runtime::__framework::widget_visual::WidgetVisual;

        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let explicit = [0.2, 0.9, 0.3, 1.0];
        let field = cx
            .create_component(
                document,
                RangeField::new(50.0, 0.0, 100.0, 1.0)
                    .label("Timeline")
                    .show_label(false)
                    .show_value(false)
                    .ticks([
                        RangeTick::tick(20.0).tone(nana_ui_core::SemanticColorRole::Warning),
                        RangeTick::diamond(40.0).filled(true).color(explicit),
                        RangeTick::diamond(60.0).filled(false),
                        RangeTick::dot(80.0).filled(false),
                        RangeTick::dot(150.0),
                        RangeTick::tick(f64::NAN),
                    ]),
            )
            .unwrap();
        cx.layout_document(document, LayoutViewport::new(260.0, 48.0))
            .unwrap();

        let visual = cx
            .world()
            .widget_visual_as::<RangeVisual>(field.stable_id())
            .unwrap()
            .clone();
        assert_eq!(visual.ticks.len(), 4, "out-of-range and NaN ticks filtered");
        assert!(visual.is_valid());
        let geometry = RangeField::geometry(cx.world(), field.stable_id()).unwrap();
        assert_eq!(geometry.ticks.len(), 4);
        assert_eq!(geometry.ticks[1].color, explicit);
        assert!((geometry.ticks[0].ratio - 0.2).abs() < 1e-6);

        let paint = cx.world().widget_paint(field.stable_id()).unwrap();
        let vector_paths: usize = paint
            .ops
            .iter()
            .filter_map(|op| match &op.op {
                nana_ui_runtime::scene_contract::WidgetPaintOp::Vector { recording, .. } => {
                    Some(recording.behind_children.len())
                }
                _ => None,
            })
            .sum();
        assert_eq!(vector_paths, 2, "two Diamond ticks emit Vector paths");
        let tick_quads: Vec<_> = paint
            .ops
            .iter()
            .filter_map(|op| match &op.op {
                nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(q)
                    if (5..=6).contains(&op.slot) =>
                {
                    Some(q)
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            tick_quads.len(),
            2,
            "Tick and Dot emit Quad primitives at slots 5..6"
        );
        let expected_tick_0_x = geometry.track.x + geometry.track.width * 0.2;
        assert!(
            (tick_quads[0].rect.x + tick_quads[0].rect.width * 0.5 - expected_tick_0_x).abs()
                < 0.01
        );

        // Changing ticks must remain paint-only (content_layout_changed == false).
        let _ = cx.take_system_work();
        cx.update_component(field, |range, _| {
            range.ticks = Arc::from([RangeTick::dot(50.0)]);
        })
        .unwrap();
        let next = cx
            .world()
            .widget_visual_as::<RangeVisual>(field.stable_id())
            .unwrap()
            .clone();
        assert!(!next.content_layout_changed(Some(&visual)));
        assert!(cx.take_system_work().layout_frontier_seeds.is_empty());
    }
}
