use std::sync::Arc;

use nana_ui_core::{ControlSize, LengthSpec, SemanticColorRole, StyleModelRef};

use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::scene_contract::{
    ContrastRing, WidgetPaintCtx, WidgetPaintOp, WidgetPaintOutput, WidgetQuad, WidgetRootSurface,
    WidgetVisual,
};
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, CompiledTheme, ComponentView, ComputedStyle,
    InteractionState, InteractionStyle, LayoutBox, MutationQueue, NodeKind, NodePainter, NodeStyle,
    Painter, SemanticPaint, StableNodeId, UiWorld,
};
use nana_ui_runtime::{PaintOp, PaintPath, PaintRecording, ResolvedPaint, StrokeStyle};

pub use nana_ui_core::{XYPadEvent, XYPadValue};

/// Heights for the two-axis pad surface. Wider than single-line controls.
pub const fn xy_pad_height(size: ControlSize) -> f32 {
    match size {
        ControlSize::Small => 40.0,
        ControlSize::Medium => 48.0,
        ControlSize::Large => 64.0,
    }
}

/// Interactive 2D domain shape for an [`XYPad`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum XYPadDomain {
    /// Axis-aligned rectangular domain `[x_min, x_max] × [y_min, y_max]`.
    #[default]
    Rect,
    /// Inscribed ellipse (or disk when square) centered in the range box.
    /// Points outside are radially projected onto the ellipse boundary.
    Ellipse,
}

/// Shape drawn for a read-only [`XYPadMarker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum XYPadMarkerShape {
    #[default]
    Dot,
    Diamond,
    Crosshair,
    Ring,
}

/// Read-only reference marker placed in domain coordinates on an [`XYPad`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct XYPadMarker {
    pub position: XYPadValue,
    pub shape: XYPadMarkerShape,
    pub tone: Option<SemanticColorRole>,
    pub color: Option<[f32; 4]>,
}

impl XYPadMarker {
    pub fn new(position: XYPadValue) -> Self {
        Self {
            position,
            shape: XYPadMarkerShape::Dot,
            tone: None,
            color: None,
        }
    }

    pub fn shape(mut self, shape: XYPadMarkerShape) -> Self {
        self.shape = shape;
        self
    }

    pub fn tone(mut self, tone: impl Into<Option<SemanticColorRole>>) -> Self {
        self.tone = tone.into();
        self
    }

    pub fn color(mut self, color: impl Into<Option<[f32; 4]>>) -> Self {
        self.color = color.into();
        self
    }
}

/// Resolved marker position (relative to `pad`) and RGBA color in [`XYPadLayout`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct XYPadMarkerPaint {
    pub x: f32,
    pub y: f32,
    pub shape: XYPadMarkerShape,
    pub color: [f32; 4],
}

/// What the pad's surface is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum XYPadSurface {
    /// A neutral field (`Subtle` unless the style names a fill) with centre
    /// axes and an accent dot for the value.
    #[default]
    Plain,
    /// The pad's own paint — its style's background colour and background
    /// image layers — is the picture the value is picked from, such as a
    /// colour picker's saturation/value square. No axes are drawn, the value
    /// is marked by a [`nana_ui_runtime::scene_contract::ContrastRing`] that reads on any colour, and
    /// the frame is stroked again above the paint so hover, focus and
    /// `invalid` stay visible on every edge.
    Picture,
}

/// Shift-drag lock: first dominant axis wins (`|dx| >= |dy|` is horizontal).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XYPadAxisLock {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct XYPadDragState {
    pub pointer_id: u64,
    pub origin_x: f32,
    pub origin_y: f32,
    pub axis_lock: Option<XYPadAxisLock>,
    pub initial: XYPadValue,
}

/// Keyboard steps after the pad is focused. Commits [`XYPadEvent::Change`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XYPadAdjustment {
    Left,
    Right,
    Up,
    Down,
}

/// Backend-neutral two-axis pad. Pointer down/move emits [`XYPadEvent::Input`];
/// release and focused arrow keys emit [`XYPadEvent::Change`].
#[derive(Debug, Clone, PartialEq)]
pub struct XYPad {
    pub value: XYPadValue,
    pub x_min: f32,
    pub x_max: f32,
    pub y_min: f32,
    pub y_max: f32,
    pub step: f32,
    pub size: ControlSize,
    pub disabled: bool,
    pub loading: bool,
    pub invalid: bool,
    pub label: Option<Arc<str>>,
    pub dragging: Option<XYPadDragState>,
    pub surface: XYPadSurface,
    pub domain: XYPadDomain,
    pub backdrop_painter: Option<NodePainter>,
    pub markers: Arc<[XYPadMarker]>,
    pub snap_radius: Option<f32>,
    /// Height in logical px instead of the size's; see [`XYPad::height`].
    pub height: Option<f32>,
    pub style: NodeStyle,
}

impl XYPad {
    pub fn new(value: XYPadValue) -> Self {
        let mut pad = Self {
            value,
            x_min: 0.0,
            x_max: 1.0,
            y_min: 0.0,
            y_max: 1.0,
            step: 0.0,
            size: ControlSize::Medium,
            disabled: false,
            loading: false,
            invalid: false,
            label: None,
            dragging: None,
            surface: XYPadSurface::Plain,
            domain: XYPadDomain::Rect,
            backdrop_painter: None,
            markers: Arc::from([]),
            snap_radius: None,
            height: None,
            style: field_style(ControlSize::Medium),
        };
        pad.value = pad.sanitized(value);
        pad
    }

    pub fn x_range(mut self, min: f32, max: f32) -> Self {
        (self.x_min, self.x_max) = valid_range(min, max);
        self.value = self.sanitized(self.value);
        self
    }

    pub fn y_range(mut self, min: f32, max: f32) -> Self {
        (self.y_min, self.y_max) = valid_range(min, max);
        self.value = self.sanitized(self.value);
        self
    }

    pub fn step(mut self, step: f32) -> Self {
        self.step = if step.is_finite() && step > 0.0 {
            step
        } else {
            0.0
        };
        self.value = self.sanitized(self.value);
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        Arc::make_mut(&mut self.style.layout).height = Some(LengthSpec::Px(xy_pad_height(size)));
        self
    }

    /// A height other than the size's, for a pad that is a picture to pick
    /// from rather than a control in a row. Ignored unless finite and
    /// positive.
    pub fn height(mut self, height: f32) -> Self {
        self.height = (height.is_finite() && height > 0.0).then_some(height);
        self
    }

    /// See [`XYPadSurface`].
    pub fn surface(mut self, surface: XYPadSurface) -> Self {
        self.surface = surface;
        self
    }

    /// Sets the 2D domain geometry (`Rect` or `Ellipse`). Re-sanitizes the current value.
    pub fn domain(mut self, domain: XYPadDomain) -> Self {
        self.domain = domain;
        self.value = self.sanitized(self.value);
        self
    }

    /// Attaches a custom backdrop painter rendered between the pad background
    /// and the center axes / markers / value reticle.
    pub fn backdrop_painter(mut self, painter: impl Painter + 'static) -> Self {
        self.backdrop_painter = Some(NodePainter::new(painter));
        self
    }

    /// Sets read-only reference markers rendered inside the plot area.
    pub fn markers(mut self, markers: impl Into<Arc<[XYPadMarker]>>) -> Self {
        self.markers = markers.into();
        self
    }

    /// Enables snapping to in-domain [`Self::markers`] within `radius` logical px.
    /// Non-finite or non-positive values disable snapping.
    pub fn snap_radius(mut self, radius: impl Into<Option<f32>>) -> Self {
        self.snap_radius = radius
            .into()
            .filter(|radius| radius.is_finite() && *radius > 0.0);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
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

    pub fn inactive(&self) -> bool {
        self.disabled || self.loading
    }

    /// Single-source-of-truth interactive and painted plot rectangle within `bounds`.
    #[must_use]
    pub fn plot_rect(bounds: LayoutBox) -> LayoutBox {
        LayoutBox {
            x: bounds.x,
            y: bounds.y,
            width: if bounds.width.is_finite() && bounds.width > 0.0 {
                bounds.width
            } else {
                0.0
            },
            height: if bounds.height.is_finite() && bounds.height > 0.0 {
                bounds.height
            } else {
                0.0
            },
        }
    }

    /// Maps a domain `value` into `[x, y]` coordinates within `bounds` using [`Self::plot_rect`].
    #[must_use]
    pub fn value_to_point(&self, value: XYPadValue, bounds: LayoutBox) -> [f32; 2] {
        let plot = Self::plot_rect(bounds);
        let clamped = self.clamp_to_domain(value);
        let (nx, ny) = normalize_value(clamped, self.x_min, self.x_max, self.y_min, self.y_max);
        [plot.x + nx * plot.width, plot.y + ny * plot.height]
    }

    /// Maps a point in the coordinate space of `bounds` to a domain value,
    /// applying domain projection, step quantization, and optional marker snapping.
    #[must_use]
    pub fn point_to_value(&self, point: [f32; 2], bounds: LayoutBox) -> XYPadValue {
        let plot = Self::plot_rect(bounds);
        self.value_at(
            point[0] - plot.x,
            point[1] - plot.y,
            plot.width,
            plot.height,
            None,
        )
    }

    fn in_domain(&self, value: XYPadValue) -> bool {
        in_domain_bounds(
            value,
            self.domain,
            self.x_min,
            self.x_max,
            self.y_min,
            self.y_max,
        )
    }

    fn clamp_to_domain(&self, value: XYPadValue) -> XYPadValue {
        match self.domain {
            XYPadDomain::Rect => XYPadValue {
                x: finite_or(value.x, self.x_min).clamp(self.x_min, self.x_max),
                y: finite_or(value.y, self.y_min).clamp(self.y_min, self.y_max),
            },
            XYPadDomain::Ellipse => {
                let cx = 0.5 * (self.x_min + self.x_max);
                let cy = 0.5 * (self.y_min + self.y_max);
                let rx = 0.5 * (self.x_max - self.x_min);
                let ry = 0.5 * (self.y_max - self.y_min);
                let x = finite_or(value.x, cx);
                let y = finite_or(value.y, cy);
                let u = f64::from(x - cx) / f64::from(rx);
                let v = f64::from(y - cy) / f64::from(ry);
                let r2 = u * u + v * v;
                if r2 > 1.0 + 1e-6 {
                    let r = r2.sqrt();
                    XYPadValue {
                        x: (f64::from(cx) + (u / r) * f64::from(rx)) as f32,
                        y: (f64::from(cy) + (v / r) * f64::from(ry)) as f32,
                    }
                } else {
                    XYPadValue {
                        x: x.clamp(self.x_min, self.x_max),
                        y: y.clamp(self.y_min, self.y_max),
                    }
                }
            }
        }
    }

    pub fn sanitized(&self, value: XYPadValue) -> XYPadValue {
        let clamped = self.clamp_to_domain(value);
        if self.step <= 0.0 || self.step.is_nan() {
            return clamped;
        }
        let qx = quantize(clamped.x, self.x_min, self.x_max, self.step);
        let qy = quantize(clamped.y, self.y_min, self.y_max, self.step);
        let quantized = XYPadValue::new(qx, qy);
        if self.domain == XYPadDomain::Rect || self.in_domain(quantized) {
            return quantized;
        }
        // Step rounding near an ellipse boundary can push one axis outside the
        // disk; pick the closest in-ellipse grid point from the 4 surrounding
        // step cells.
        let cx = 0.5 * (self.x_min + self.x_max);
        let cy = 0.5 * (self.y_min + self.y_max);
        let step_down_x = quantize_floor(clamped.x, self.x_min, self.x_max, self.step);
        let step_up_x = quantize_ceil(clamped.x, self.x_min, self.x_max, self.step);
        let step_down_y = quantize_floor(clamped.y, self.y_min, self.y_max, self.step);
        let step_up_y = quantize_ceil(clamped.y, self.y_min, self.y_max, self.step);
        let mut best: Option<(f32, XYPadValue)> = None;
        for cand_x in [step_down_x, step_up_x] {
            for cand_y in [step_down_y, step_up_y] {
                let candidate = XYPadValue::new(cand_x, cand_y);
                if self.in_domain(candidate) {
                    let dx = cand_x - clamped.x;
                    let dy = cand_y - clamped.y;
                    let dist2 = dx * dx + dy * dy;
                    if best.is_none_or(|(best_d2, _)| dist2 < best_d2) {
                        best = Some((dist2, candidate));
                    }
                }
            }
        }
        best.map(|(_, val)| val).unwrap_or_else(|| {
            XYPadValue::new(
                quantize(cx, self.x_min, self.x_max, self.step),
                quantize(cy, self.y_min, self.y_max, self.step),
            )
        })
    }

    pub fn value_at(
        &self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        locked: Option<(XYPadAxisLock, XYPadValue)>,
    ) -> XYPadValue {
        let nx = if width > 0.0 && x.is_finite() {
            x / width
        } else {
            0.5
        };
        let ny = if height > 0.0 && y.is_finite() {
            y / height
        } else {
            0.5
        };
        let mut value = match (self.domain, locked) {
            (XYPadDomain::Rect, locked) => {
                let nx = nx.clamp(0.0, 1.0);
                let ny = ny.clamp(0.0, 1.0);
                let mut val = XYPadValue {
                    x: quantize(
                        self.x_min + nx * (self.x_max - self.x_min),
                        self.x_min,
                        self.x_max,
                        self.step,
                    ),
                    y: quantize(
                        self.y_max - ny * (self.y_max - self.y_min),
                        self.y_min,
                        self.y_max,
                        self.step,
                    ),
                };
                if let Some((axis, previous)) = locked {
                    match axis {
                        XYPadAxisLock::Horizontal => val.y = previous.y,
                        XYPadAxisLock::Vertical => val.x = previous.x,
                    }
                }
                val
            }
            (XYPadDomain::Ellipse, None) => {
                let cx = 0.5 * (self.x_min + self.x_max);
                let cy = 0.5 * (self.y_min + self.y_max);
                let rx = 0.5 * (self.x_max - self.x_min);
                let ry = 0.5 * (self.y_max - self.y_min);
                let u = 2.0 * nx - 1.0;
                let v = 1.0 - 2.0 * ny;
                self.sanitized(XYPadValue::new(cx + u * rx, cy + v * ry))
            }
            (XYPadDomain::Ellipse, Some((axis, previous))) => {
                let prev = self.sanitized(previous);
                let cx = 0.5 * (self.x_min + self.x_max);
                let cy = 0.5 * (self.y_min + self.y_max);
                let rx = 0.5 * (self.x_max - self.x_min);
                let ry = 0.5 * (self.y_max - self.y_min);
                match axis {
                    XYPadAxisLock::Horizontal => {
                        let v = ((prev.y - cy) / ry).clamp(-1.0, 1.0);
                        let u_limit = (1.0 - v * v).max(0.0).sqrt();
                        let u = (2.0 * nx - 1.0).clamp(-u_limit, u_limit);
                        let min_x = cx - u_limit * rx;
                        let max_x = cx + u_limit * rx;
                        let raw_x = (cx + u * rx).clamp(min_x, max_x);
                        let qx = if self.step > 0.0 {
                            let q = quantize(raw_x, self.x_min, self.x_max, self.step);
                            if self.in_domain(XYPadValue::new(q, prev.y)) {
                                q
                            } else {
                                prev.x
                            }
                        } else {
                            raw_x
                        };
                        XYPadValue::new(qx, prev.y)
                    }
                    XYPadAxisLock::Vertical => {
                        let u = ((prev.x - cx) / rx).clamp(-1.0, 1.0);
                        let v_limit = (1.0 - u * u).max(0.0).sqrt();
                        let v = (1.0 - 2.0 * ny).clamp(-v_limit, v_limit);
                        let min_y = cy - v_limit * ry;
                        let max_y = cy + v_limit * ry;
                        let raw_y = (cy + v * ry).clamp(min_y, max_y);
                        let qy = if self.step > 0.0 {
                            let q = quantize(raw_y, self.y_min, self.y_max, self.step);
                            if self.in_domain(XYPadValue::new(prev.x, q)) {
                                q
                            } else {
                                prev.y
                            }
                        } else {
                            raw_y
                        };
                        XYPadValue::new(prev.x, qy)
                    }
                }
            }
        };

        if let Some(radius) = self.snap_radius
            && width > 0.0
            && height > 0.0
            && x.is_finite()
            && y.is_finite()
        {
            let mut best: Option<(f32, XYPadValue)> = None;
            for marker in self.markers.iter() {
                if !self.in_domain(marker.position) {
                    continue;
                }
                if let Some((axis, previous)) = locked {
                    let matches_locked = match axis {
                        XYPadAxisLock::Horizontal => (marker.position.y - previous.y).abs() <= 1e-5,
                        XYPadAxisLock::Vertical => (marker.position.x - previous.x).abs() <= 1e-5,
                    };
                    if !matches_locked {
                        continue;
                    }
                }
                let (mx, my) = normalize_value(
                    marker.position,
                    self.x_min,
                    self.x_max,
                    self.y_min,
                    self.y_max,
                );
                let dist = (x - mx * width).hypot(y - my * height);
                if dist <= radius && best.is_none_or(|(best_dist, _)| dist < best_dist) {
                    best = Some((dist, marker.position));
                }
            }
            if let Some((_, snapped)) = best {
                value = snapped;
            }
        }
        value
    }

    pub fn value_from_point(
        &self,
        x: f32,
        y: f32,
        bounds: LayoutBox,
        locked: Option<(XYPadAxisLock, XYPadValue)>,
    ) -> XYPadValue {
        let plot = Self::plot_rect(bounds);
        self.value_at(x - plot.x, y - plot.y, plot.width, plot.height, locked)
    }

    pub fn keyboard_value(&self, value: XYPadValue, adjustment: XYPadAdjustment) -> XYPadValue {
        let delta = if self.step > 0.0 {
            self.step
        } else {
            (self.x_max - self.x_min)
                .max(self.y_max - self.y_min)
                .max(1.0)
                / 100.0
        };
        let mut next = value;
        match adjustment {
            XYPadAdjustment::Left => next.x -= delta,
            XYPadAdjustment::Right => next.x += delta,
            XYPadAdjustment::Up => next.y += delta,
            XYPadAdjustment::Down => next.y -= delta,
        }
        self.sanitized(next)
    }

    fn effective_style(&self, recipe: &nana_ui_core::InputRecipe) -> NodeStyle {
        let mut style = self.style.clone();
        let layout = Arc::make_mut(&mut style.layout);
        if layout.width.is_none() {
            layout.width = Some(LengthSpec::Fill);
        }
        layout.height = Some(LengthSpec::Px(
            self.height.unwrap_or_else(|| xy_pad_height(self.size)),
        ));
        if layout.border_width.is_none() {
            layout.border_width = Some(nana_ui_core::HAIRLINE);
        }
        if self.domain == XYPadDomain::Ellipse {
            if layout.paint.clip_path.is_none() {
                layout.paint.clip_path =
                    Some(nana_ui_core::ClipPath::Ellipse(nana_ui_core::ClipEllipse {
                        rx: nana_ui_core::ClipShapeRadius::ClosestSide,
                        ry: nana_ui_core::ClipShapeRadius::ClosestSide,
                        cx: LengthSpec::Percent(50.0),
                        cy: LengthSpec::Percent(50.0),
                    }));
            }
        } else if layout.border_radius.is_none() {
            style.set_radius(Some(nana_ui_core::RadiusTier::Sm));
        }
        if style.layout.paint_colors.background.is_none() {
            style.set_background(Some(SemanticColorRole::Subtle));
        }
        if style.layout.paint_colors.border.is_none() {
            style.set_border(Some(SemanticColorRole::Border));
        }
        if style.interaction.hovered.border.is_none() {
            style.interaction.hovered.border = Some(recipe.field.hover_border);
        }
        if !self.invalid {
            style.interaction.focused.border = Some(recipe.field.focus_border);
            style.interaction.focused.background_mix = Some(recipe.field.focus_background_mix);
        } else {
            style.set_border(Some(recipe.field.invalid_border));
            style.interaction.hovered.border = Some(recipe.field.invalid_border);
            style.interaction.focused.border = Some(recipe.field.invalid_border);
        }
        style
    }
}

static XY_PAD_DRAG_OPS: nana_ui_runtime::__framework::ActiveDragOps =
    nana_ui_runtime::__framework::ActiveDragOps {
        pre_gesture: false,
        cancel_on_touch_scroll: false,
        cancel_on_escape: true,
        update: |cx, doc, _, ptr, x, y, _| {
            let shift = nana_ui_runtime::__framework::cx_pointer_modifiers(cx, doc, ptr).shift;
            XYPad::update_drag(cx, doc, ptr, x, y, shift)
        },
        end: |cx, doc, _, ptr, _, _, _, cancel| XYPad::end_drag(cx, doc, ptr, cancel),
    };

static XY_PAD_POINTER_OPS: nana_ui_runtime::__framework::hooks::PointerOps =
    nana_ui_runtime::__framework::hooks::PointerOps {
        press: Some(|cx, press| {
            XYPad::begin_drag(
                cx,
                press.document,
                press.pointer_id,
                press.target,
                press.x,
                press.y,
            )?;
            Ok(())
        }),
        end_value_drag: Some(XYPad::end_drag_on),
        ..nana_ui_runtime::__framework::hooks::PointerOps::EMPTY
    };

impl ComponentView for XYPad {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::X_Y_PAD.type_id);

    const BEHAVIOR: nana_ui_runtime::scene_contract::TypeBehavior<Self> =
        nana_ui_runtime::scene_contract::TypeBehavior {
            key: Some(|cx, document, _, key| {
                let adjustment = match key {
                    "ArrowLeft" => XYPadAdjustment::Left,
                    "ArrowRight" => XYPadAdjustment::Right,
                    "ArrowUp" => XYPadAdjustment::Up,
                    "ArrowDown" => XYPadAdjustment::Down,
                    _ => return Ok(false),
                };
                XYPad::adjust_focused(cx, document, adjustment)
            }),
            pointer_ops: Some(&XY_PAD_POINTER_OPS),
            ..nana_ui_runtime::scene_contract::TypeBehavior::NONE
        };

    fn wants_recipe_reproject() -> bool {
        true
    }

    fn recipe_dependency_mask() -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::RECIPE_INPUT
    }

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "xy-pad".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let inactive = self.inactive();
        let (nx, ny) = normalize_value(self.value, self.x_min, self.x_max, self.y_min, self.y_max);
        let visual = XYPadVisual {
            value: self.value,
            nx,
            ny,
            x_min: self.x_min,
            x_max: self.x_max,
            y_min: self.y_min,
            y_max: self.y_max,
            size: self.size,
            invalid: self.invalid,
            disabled: inactive,
            picture: self.surface == XYPadSurface::Picture,
            domain: self.domain,
            backdrop_painter: self.backdrop_painter.clone(),
            markers: Arc::clone(&self.markers),
        };
        if world.widget_visual_as::<XYPadVisual>(id) != Some(&visual) {
            mutations.set_widget_visual(id, Some(visual));
        }
        let description = match self.domain {
            XYPadDomain::Rect => None,
            XYPadDomain::Ellipse => Some(Arc::from(format!(
                "elliptical 2D domain, x {}..={}, y {}..={}",
                self.x_min, self.x_max, self.y_min, self.y_max
            ))),
        };
        let recipe = world.node_theme(id).recipes().input();
        project_common(
            id,
            world,
            mutations,
            &self.effective_style(recipe),
            InteractionState {
                pointer_events: !inactive,
                focusable: !inactive,
            },
            AccessibilityState {
                role: AccessibilityRole::Slider,
                label: self.label.clone(),
                value: Some(Arc::from(format!("{}, {}", self.value.x, self.value.y))),
                description,
                disabled: inactive,
                busy: self.loading,
                invalid: self.invalid,
                numeric_value: Some(f64::from(self.value.x)),
                numeric_minimum: Some(f64::from(self.x_min)),
                numeric_maximum: Some(f64::from(self.x_max)),
                numeric_step: (self.step > 0.0).then_some(f64::from(self.step)),
                ..AccessibilityState::default()
            },
        );
    }
}

/// Resolved geometry and surface colors for a mounted [`XYPad`].
#[derive(Debug, Clone, PartialEq)]
pub struct XYPadLayout {
    pub pad: LayoutBox,
    pub thumb: LayoutBox,
    /// The centre axes; `None` on a picture pad.
    pub h_axis: Option<LayoutBox>,
    pub v_axis: Option<LayoutBox>,
    /// `Some` on a picture pad: the thumb is this ring, not a dot in
    /// `thumb_color`, and the frame is stroked again above the pad's paint.
    pub thumb_ring: Option<ContrastRing>,
    pub background: Option<[f32; 4]>,
    pub border: Option<[f32; 4]>,
    pub border_width: f32,
    pub thumb_color: [f32; 4],
    pub axis_color: [f32; 4],
    pub domain: XYPadDomain,
    pub backdrop_paint: Option<Arc<PaintRecording>>,
    pub markers: Vec<XYPadMarkerPaint>,
}

impl XYPadLayout {
    /// Lowers this resolved layout into node-local widget paint operations.
    #[must_use]
    pub fn to_widget_paint(
        &self,
        style: &ComputedStyle,
        source_style: &NodeStyle,
    ) -> WidgetPaintOutput {
        let mut out = WidgetPaintOutput::with_node_text();
        if self.domain == XYPadDomain::Ellipse {
            out.root_surface = Some(WidgetRootSurface {
                border_width: Some(0.0),
                ..WidgetRootSurface::default()
            });
        }

        if let Some(backdrop) = &self.backdrop_paint {
            out.push(
                1,
                WidgetPaintOp::Vector {
                    bounds: self.pad,
                    recording: Arc::clone(backdrop),
                },
            );
        }

        // Past the backdrop and the node text's own slot, in paint order.
        let (h_slot, v_slot, marker_slot, frame_slot, thumb_slot) = (3, 4, 5, 6, 7);

        for (slot, axis) in [(h_slot, self.h_axis), (v_slot, self.v_axis)] {
            if let Some(axis) = axis {
                out.push(
                    slot,
                    WidgetPaintOp::Quad(WidgetQuad {
                        rect: axis,
                        fill: Some(self.axis_color.into()),
                        ..WidgetQuad::default()
                    }),
                );
            }
        }

        if let Some(markers_recording) = build_markers_recording(self.pad, &self.markers) {
            out.push(
                marker_slot,
                WidgetPaintOp::Vector {
                    bounds: self.pad,
                    recording: markers_recording,
                },
            );
        }

        let needs_frame_over_paint = self.thumb_ring.is_some()
            || self.backdrop_paint.is_some()
            || self.domain == XYPadDomain::Ellipse;
        if needs_frame_over_paint
            && let Some(color) = style.border_color.or(self.border)
            && self.border_width > 0.0
        {
            match self.domain {
                XYPadDomain::Rect => {
                    let frame = self.pad;
                    let mut corner_radius = source_style
                        .layout
                        .resolved_border_radii(frame.width, frame.height);
                    if let Some(nana_ui_core::ClipPath::Inset(inset)) =
                        source_style.layout.paint.clip_path.as_ref()
                    {
                        let round = inset.resolve_round(frame.width, frame.height);
                        if round > 0.0 {
                            corner_radius = corner_radius.map(|radius| radius.max(round));
                        }
                    }
                    out.push(
                        frame_slot,
                        WidgetPaintOp::Quad(WidgetQuad {
                            rect: frame,
                            fill: None,
                            border: Some((
                                style
                                    .border_color_in_authored_space()
                                    .unwrap_or_else(|| color.into()),
                                self.border_width,
                            )),
                            corner_radius,
                            ..WidgetQuad::default()
                        }),
                    );
                }
                XYPadDomain::Ellipse => {
                    if let Some(frame_recording) =
                        build_ellipse_frame_recording(self.pad, color, self.border_width)
                    {
                        out.push(
                            frame_slot,
                            WidgetPaintOp::Vector {
                                bounds: self.pad,
                                recording: frame_recording,
                            },
                        );
                    }
                }
            }
        }

        let thumb_start = out.ops.len();
        match self.thumb_ring {
            Some(ring) => {
                nana_ui_runtime::__framework::widget_visual::push_contrast_ring_quads(
                    &mut out, thumb_slot, self.thumb, ring,
                );
            }
            None => out.push(
                thumb_slot,
                WidgetPaintOp::Quad(WidgetQuad {
                    rect: self.thumb,
                    fill: Some(self.thumb_color.into()),
                    corner_radius: [999.0; 4],
                    ..WidgetQuad::default()
                }),
            ),
        }
        if self.domain == XYPadDomain::Ellipse {
            for tagged in &mut out.ops[thumb_start..] {
                tagged.use_parent_clips = true;
            }
        }
        out
    }
}

/// Widget visual projected by [`XYPad`].
#[derive(Debug, Clone, PartialEq)]
pub struct XYPadVisual {
    pub value: XYPadValue,
    pub nx: f32,
    pub ny: f32,
    pub x_min: f32,
    pub x_max: f32,
    pub y_min: f32,
    pub y_max: f32,
    pub size: ControlSize,
    pub invalid: bool,
    pub disabled: bool,
    /// The pad's own paint is the picture (`XYPadSurface::Picture`): no
    /// axes, a [`ContrastRing`] thumb, the frame stroked above the paint.
    pub picture: bool,
    pub domain: XYPadDomain,
    pub backdrop_painter: Option<NodePainter>,
    pub markers: Arc<[XYPadMarker]>,
}

impl XYPadVisual {
    pub fn layout_at(
        &self,
        bounds: LayoutBox,
        style: &ComputedStyle,
        border_width: f32,
        style_model: StyleModelRef,
        theme: &CompiledTheme,
    ) -> XYPadLayout {
        self.layout_at_in(bounds, style, border_width, style_model, theme, None)
    }

    pub(crate) fn layout_at_in(
        &self,
        bounds: LayoutBox,
        style: &ComputedStyle,
        border_width: f32,
        style_model: StyleModelRef,
        theme: &CompiledTheme,
        world_node: Option<(&UiWorld, StableNodeId)>,
    ) -> XYPadLayout {
        let pad = XYPad::plot_rect(bounds);
        // A ring has to be wide enough to stay open around the colour
        // it marks; a dot only has to be seen.
        let thumb = if self.picture {
            theme.spacing().xxl
        } else {
            theme.spacing().md
        };
        let nx = self.nx.clamp(0.0, 1.0);
        let ny = self.ny.clamp(0.0, 1.0);
        let backdrop_paint = match (self.backdrop_painter.as_ref(), world_node) {
            (Some(painter), Some((world, id))) => Some(
                nana_ui_runtime::__framework::world_xy_pad_backdrop_paint(world, id, painter, pad),
            ),
            (None, Some((world, id))) => {
                nana_ui_runtime::__framework::world_clear_xy_pad_backdrop_paint(world, id);
                None
            }
            _ => None,
        };
        let markers = self
            .markers
            .iter()
            .filter(|marker| {
                in_domain_bounds(
                    marker.position,
                    self.domain,
                    self.x_min,
                    self.x_max,
                    self.y_min,
                    self.y_max,
                )
            })
            .map(|marker| {
                let (mx, my) = normalize_value(
                    marker.position,
                    self.x_min,
                    self.x_max,
                    self.y_min,
                    self.y_max,
                );
                let color = marker
                    .color
                    .or_else(|| {
                        marker
                            .tone
                            .map(|role| style_model.color(role).as_rgba_array())
                    })
                    .unwrap_or_else(|| style_model.color(SemanticColorRole::Muted).as_rgba_array());
                XYPadMarkerPaint {
                    x: mx * pad.width,
                    y: my * pad.height,
                    shape: marker.shape,
                    color,
                }
            })
            .collect();
        XYPadLayout {
            pad,
            thumb: LayoutBox {
                x: pad.x + nx * pad.width - thumb / 2.0,
                y: pad.y + ny * pad.height - thumb / 2.0,
                width: thumb,
                height: thumb,
            },
            h_axis: (!self.picture).then_some(LayoutBox {
                x: pad.x,
                y: pad.y + pad.height / 2.0 - nana_ui_core::HAIRLINE / 2.0,
                width: pad.width,
                height: nana_ui_core::HAIRLINE,
            }),
            v_axis: (!self.picture).then_some(LayoutBox {
                x: pad.x + pad.width / 2.0 - nana_ui_core::HAIRLINE / 2.0,
                y: pad.y,
                width: nana_ui_core::HAIRLINE,
                height: pad.height,
            }),
            thumb_ring: self
                .picture
                .then(|| ContrastRing::from_effects(theme.effects())),
            background: style.background,
            border: style.border_color,
            border_width,
            thumb_color: style_model.color(SemanticColorRole::Accent).as_rgba_array(),
            axis_color: style_model.color(SemanticColorRole::Border).as_rgba_array(),
            domain: self.domain,
            backdrop_paint,
            markers,
        }
    }
}

impl WidgetVisual for XYPadVisual {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn dyn_eq(&self, other: &dyn std::any::Any) -> bool {
        other.downcast_ref::<Self>() == Some(self)
    }

    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::COLOR_ANY
            .union(nana_ui_core::ThemeDependencyMask::METRICS)
    }

    fn paint(&self, ctx: &WidgetPaintCtx<'_>) -> WidgetPaintOutput {
        let border_width = if ctx.style.border_color.is_some() {
            ctx.source_style.layout.resolved_border_width()
        } else {
            0.0
        };
        let layout = self.layout_at_in(
            ctx.bounds,
            ctx.style,
            border_width,
            ctx.style_model,
            ctx.theme,
            Some((ctx.world, ctx.id)),
        );
        layout.to_widget_paint(ctx.style, ctx.source_style)
    }
}

impl XYPad {
    /// Resolves `id`'s two-axis pad geometry and surface colors when mounted as an [`XYPad`].
    #[must_use]
    pub fn layout(world: &UiWorld, id: StableNodeId) -> Option<XYPadLayout> {
        let visual =
            nana_ui_runtime::__framework::world_widget_visual_as::<XYPadVisual>(world, id)?;
        let bounds = nana_ui_runtime::__framework::world_component_layout_box(world, id)?;
        let style = nana_ui_runtime::__framework::world_computed_style(world, id)?;
        let border_width = if style.border_color.is_some() {
            nana_ui_runtime::__framework::world_node_style(world, id)
                .map_or(0.0, |s| s.layout.resolved_border_width())
        } else {
            0.0
        };
        let style_model = nana_ui_runtime::__framework::world_node_style_model(world, id);
        Some(visual.layout_at_in(
            bounds,
            style,
            border_width,
            style_model,
            nana_ui_runtime::__framework::world_node_theme(world, id),
            Some((world, id)),
        ))
    }

    /// Focused arrow keys commit [`XYPadEvent::Change`]. No-op unless an
    /// active pad owns document focus.
    pub fn adjust_focused(
        cx: &mut nana_ui_runtime::AppContext,
        document: nana_ui_runtime::DocumentId,
        adjustment: XYPadAdjustment,
    ) -> Result<bool, nana_ui_runtime::FrameworkError> {
        let Some(target) = cx.world().focused(document) else {
            return Ok(false);
        };
        if !nana_ui_runtime::__framework::cx_view_is::<XYPad>(cx, target) {
            return Ok(false);
        }
        let entity = nana_ui_runtime::Entity::<XYPad>::from_stable_id(target);
        if cx.read(entity, XYPad::inactive)? {
            return Ok(false);
        }
        cx.update_component(entity, |pad, cx| {
            let next = pad.keyboard_value(pad.value, adjustment);
            if pad.value != next {
                pad.value = next;
                cx.emit(XYPadEvent::Change(next));
            }
            true
        })
    }

    pub fn begin_drag(
        cx: &mut nana_ui_runtime::AppContext,
        document: nana_ui_runtime::DocumentId,
        pointer_id: u64,
        target: StableNodeId,
        x: f32,
        y: f32,
    ) -> Result<bool, nana_ui_runtime::FrameworkError> {
        if !nana_ui_runtime::__framework::cx_view_is::<XYPad>(cx, target) {
            return Ok(false);
        }
        if cx.read(
            nana_ui_runtime::Entity::<XYPad>::from_stable_id(target),
            XYPad::inactive,
        )? {
            return Ok(false);
        }
        let Some(bounds) =
            nana_ui_runtime::__framework::world_component_layout_box(cx.world(), target)
        else {
            return Ok(false);
        };
        let plot = XYPad::plot_rect(bounds);
        let (local_x, local_y) = crate::value_input::layout_point(cx.world(), target, x, y);
        cx.update_component(
            nana_ui_runtime::Entity::<XYPad>::from_stable_id(target),
            |pad, cx| {
                pad.dragging = Some(XYPadDragState {
                    pointer_id,
                    origin_x: local_x - plot.x,
                    origin_y: local_y - plot.y,
                    axis_lock: None,
                    initial: pad.value,
                });
                cx.mutations().capture_pointer(pointer_id, target);
            },
        )?;
        nana_ui_runtime::__framework::cx_begin_active_drag(
            cx,
            document,
            pointer_id,
            target,
            &XY_PAD_DRAG_OPS,
        );
        Self::update_drag(cx, document, pointer_id, x, y, false)
    }

    pub fn update_drag(
        cx: &mut nana_ui_runtime::AppContext,
        document: nana_ui_runtime::DocumentId,
        pointer_id: u64,
        x: f32,
        y: f32,
        shift: bool,
    ) -> Result<bool, nana_ui_runtime::FrameworkError> {
        let Some(target) =
            nana_ui_runtime::__framework::world_pointer_capture(cx.world(), document, pointer_id)
        else {
            return Ok(false);
        };
        if !nana_ui_runtime::__framework::cx_view_is::<XYPad>(cx, target) {
            return Ok(false);
        }
        let Some(bounds) =
            nana_ui_runtime::__framework::world_component_layout_box(cx.world(), target)
        else {
            return Ok(false);
        };
        let plot = XYPad::plot_rect(bounds);
        let (x, y) = crate::value_input::layout_point(cx.world(), target, x, y);
        nana_ui_runtime::__framework::cx_value_drag(cx, |cx| {
            cx.update_component(
                nana_ui_runtime::Entity::<XYPad>::from_stable_id(target),
                |pad, cx| {
                    if pad.inactive() {
                        return false;
                    }
                    if let Some(drag) = pad.dragging.as_mut() {
                        if shift && drag.axis_lock.is_none() {
                            let local_x = x - plot.x;
                            let local_y = y - plot.y;
                            let dx = (local_x - drag.origin_x).abs() / plot.width.max(1.0);
                            let dy = (local_y - drag.origin_y).abs() / plot.height.max(1.0);
                            drag.axis_lock = Some(if dx >= dy {
                                XYPadAxisLock::Horizontal
                            } else {
                                XYPadAxisLock::Vertical
                            });
                        } else if !shift {
                            drag.axis_lock = None;
                        }
                    } else {
                        return false;
                    }
                    let locked = pad
                        .dragging
                        .and_then(|drag| drag.axis_lock.map(|axis| (axis, pad.value)));
                    let value = pad.value_from_point(x, y, bounds, locked);
                    pad.value = value;
                    cx.emit(XYPadEvent::Input(value));
                    true
                },
            )
        })
    }

    pub fn end_drag(
        cx: &mut nana_ui_runtime::AppContext,
        document: nana_ui_runtime::DocumentId,
        pointer_id: u64,
        cancel: bool,
    ) -> Result<bool, nana_ui_runtime::FrameworkError> {
        let Some(target) =
            nana_ui_runtime::__framework::world_pointer_capture(cx.world(), document, pointer_id)
        else {
            return Ok(false);
        };
        Self::end_drag_on(cx, target, pointer_id, cancel)
    }

    pub(crate) fn end_drag_on(
        cx: &mut nana_ui_runtime::AppContext,
        target: StableNodeId,
        pointer_id: u64,
        cancel: bool,
    ) -> Result<bool, nana_ui_runtime::FrameworkError> {
        if !nana_ui_runtime::__framework::cx_view_is::<XYPad>(cx, target) {
            return Ok(false);
        }
        if let Some(document) = nana_ui_runtime::__framework::world_document_of(cx.world(), target)
        {
            nana_ui_runtime::__framework::cx_clear_active_drag(cx, document, pointer_id, target);
        }
        let held = crate::value_input::holds_capture(cx.world(), target, pointer_id);
        let initial = cx.read(
            nana_ui_runtime::Entity::<XYPad>::from_stable_id(target),
            |pad| pad.dragging.map(|drag| drag.initial),
        )?;
        let unchanged = nana_ui_runtime::__framework::cx_value_drag(cx, |cx| {
            cx.update_component(
                nana_ui_runtime::Entity::<XYPad>::from_stable_id(target),
                |pad, cx| {
                    if cancel {
                        if let Some(value) = initial
                            && pad.value != value
                        {
                            pad.value = value;
                            cx.emit(XYPadEvent::Input(value));
                        }
                    } else if initial.is_some() {
                        cx.emit(XYPadEvent::Change(pad.value));
                    }
                    pad.dragging = None;
                    if held {
                        cx.mutations().release_pointer(pointer_id, target);
                    }
                    initial == Some(pad.value)
                },
            )
        })?;
        if unchanged {
            nana_ui_runtime::__framework::cx_value_drag_ends_unchanged(cx);
        }
        Ok(initial.is_some())
    }
}

fn field_style(size: ControlSize) -> NodeStyle {
    NodeStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            width: Some(LengthSpec::Fill),
            height: Some(LengthSpec::Px(xy_pad_height(size))),
            border_width: Some(nana_ui_core::HAIRLINE),
            ..nana_ui_core::LayoutStyle::default()
        }),
        interaction: InteractionStyle {
            hovered: SemanticPaint {
                border: Some(SemanticColorRole::BorderStrong),
                ..SemanticPaint::default()
            },
            focused: SemanticPaint::FOCUS_FIELD,
            disabled: SemanticPaint {
                foreground: Some(SemanticColorRole::Faint),
                background: Some(SemanticColorRole::Subtle),
                border: Some(SemanticColorRole::Border),
                ..SemanticPaint::default()
            },
            ..InteractionStyle::default()
        }
        .into(),
        ..NodeStyle::default()
    }
    .with_radius(Some(nana_ui_core::RadiusTier::Sm))
    .with_background(Some(SemanticColorRole::Subtle))
    .with_border_role(Some(SemanticColorRole::Border))
}

fn valid_range(min: f32, max: f32) -> (f32, f32) {
    if min.is_finite() && max.is_finite() && max > min {
        (min, max)
    } else {
        (0.0, 1.0)
    }
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

fn quantize(value: f32, min: f32, max: f32, step: f32) -> f32 {
    let value = value.clamp(min, max);
    if step <= 0.0 || step.is_nan() {
        return value;
    }
    let stepped = ((value - min) / step).round() * step + min;
    ((stepped * 1_000_000.0).round() / 1_000_000.0).clamp(min, max)
}

fn quantize_floor(value: f32, min: f32, max: f32, step: f32) -> f32 {
    let value = value.clamp(min, max);
    let stepped = ((value - min) / step).floor() * step + min;
    ((stepped * 1_000_000.0).round() / 1_000_000.0).clamp(min, max)
}

fn quantize_ceil(value: f32, min: f32, max: f32, step: f32) -> f32 {
    let value = value.clamp(min, max);
    let stepped = ((value - min) / step).ceil() * step + min;
    ((stepped * 1_000_000.0).round() / 1_000_000.0).clamp(min, max)
}

fn normalize_value(
    value: XYPadValue,
    x_min: f32,
    x_max: f32,
    y_min: f32,
    y_max: f32,
) -> (f32, f32) {
    let x_span = (x_max - x_min).max(f32::EPSILON);
    let y_span = (y_max - y_min).max(f32::EPSILON);
    (
        ((value.x - x_min) / x_span).clamp(0.0, 1.0),
        (1.0 - (value.y - y_min) / y_span).clamp(0.0, 1.0),
    )
}

fn in_domain_bounds(
    value: XYPadValue,
    domain: XYPadDomain,
    x_min: f32,
    x_max: f32,
    y_min: f32,
    y_max: f32,
) -> bool {
    if !value.x.is_finite() || !value.y.is_finite() {
        return false;
    }
    if value.x < x_min || value.x > x_max || value.y < y_min || value.y > y_max {
        return false;
    }
    match domain {
        XYPadDomain::Rect => true,
        XYPadDomain::Ellipse => {
            let cx = 0.5 * (x_min + x_max);
            let cy = 0.5 * (y_min + y_max);
            let rx = 0.5 * (x_max - x_min);
            let ry = 0.5 * (y_max - y_min);
            let u = f64::from(value.x - cx) / f64::from(rx);
            let v = f64::from(value.y - cy) / f64::from(ry);
            u * u + v * v <= 1.0 + 1e-5
        }
    }
}

fn build_markers_recording(
    pad: LayoutBox,
    markers: &[XYPadMarkerPaint],
) -> Option<Arc<PaintRecording>> {
    if markers.is_empty() || pad.width <= 0.0 || pad.height <= 0.0 {
        return None;
    }
    let mut ops = Vec::with_capacity(markers.len());
    for marker in markers {
        if !marker.x.is_finite() || !marker.y.is_finite() {
            continue;
        }
        let paint = ResolvedPaint::Solid(marker.color);
        match marker.shape {
            XYPadMarkerShape::Dot => {
                let r = 3.5_f32;
                let mut path = PaintPath::new();
                path.ellipse(LayoutBox {
                    x: marker.x - r,
                    y: marker.y - r,
                    width: r * 2.0,
                    height: r * 2.0,
                });
                ops.push(PaintOp::FillPath {
                    path: Arc::new(path),
                    paint,
                });
            }
            XYPadMarkerShape::Diamond => {
                let r = 4.5_f32;
                let mut path = PaintPath::new();
                path.move_to(marker.x, marker.y - r)
                    .line_to(marker.x + r, marker.y)
                    .line_to(marker.x, marker.y + r)
                    .line_to(marker.x - r, marker.y)
                    .close();
                ops.push(PaintOp::FillPath {
                    path: Arc::new(path),
                    paint,
                });
            }
            XYPadMarkerShape::Crosshair => {
                let r = 4.5_f32;
                let mut path = PaintPath::new();
                path.move_to(marker.x - r, marker.y)
                    .line_to(marker.x + r, marker.y)
                    .move_to(marker.x, marker.y - r)
                    .line_to(marker.x, marker.y + r);
                ops.push(PaintOp::StrokePath {
                    path: Arc::new(path),
                    paint,
                    stroke: StrokeStyle::new(1.5),
                });
            }
            XYPadMarkerShape::Ring => {
                let r = 4.0_f32;
                let mut path = PaintPath::new();
                path.ellipse(LayoutBox {
                    x: marker.x - r,
                    y: marker.y - r,
                    width: r * 2.0,
                    height: r * 2.0,
                });
                ops.push(PaintOp::StrokePath {
                    path: Arc::new(path),
                    paint,
                    stroke: StrokeStyle::new(1.5),
                });
            }
        }
    }
    (!ops.is_empty()).then(|| {
        Arc::new(PaintRecording {
            behind_children: ops,
            over_children: Vec::new(),
        })
    })
}

fn build_ellipse_frame_recording(
    pad: LayoutBox,
    color: [f32; 4],
    border_width: f32,
) -> Option<Arc<PaintRecording>> {
    let inset = border_width * 0.5;
    let w = pad.width - border_width;
    let h = pad.height - border_width;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let mut path = PaintPath::new();
    path.ellipse(LayoutBox {
        x: inset,
        y: inset,
        width: w,
        height: h,
    });
    Some(Arc::new(PaintRecording {
        behind_children: vec![PaintOp::StrokePath {
            path: Arc::new(path),
            paint: ResolvedPaint::Solid(color),
            stroke: StrokeStyle::new(border_width),
        }],
        over_children: Vec::new(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_runtime::{AppContext, DocumentId, MutationQueue};
    use std::sync::{Arc, Mutex};

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    fn layout(context: &mut AppContext, id: nana_ui_runtime::StableNodeId) {
        let mut mutations = MutationQueue::new();
        mutations.write_layout(
            id,
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            },
        );
        context.commit_mutations(mutations).unwrap();
    }

    fn collect_events(
        context: &mut AppContext,
        pad: nana_ui_runtime::Entity<XYPad>,
    ) -> Arc<Mutex<Vec<XYPadEvent>>> {
        let events = Arc::new(Mutex::new(Vec::new()));
        let observed = Arc::clone(&events);
        context
            .on(pad, move |_pad, event: &XYPadEvent, _cx| {
                observed.lock().unwrap().push(*event);
            })
            .unwrap();
        events
    }

    #[test]
    fn construct_clamps_ranges_and_quantizes_step() {
        let pad = XYPad::new(XYPadValue::new(4.0, f32::NAN));
        assert_eq!(pad.value, XYPadValue::new(1.0, 0.0));
        assert_eq!(xy_pad_height(ControlSize::Small), 40.0);
        assert_eq!(xy_pad_height(ControlSize::Medium), 48.0);
        assert_eq!(xy_pad_height(ControlSize::Large), 64.0);

        let invalid_range = XYPad::new(XYPadValue::new(0.25, 0.25)).x_range(1.0, 0.0);
        assert_eq!((invalid_range.x_min, invalid_range.x_max), (0.0, 1.0));

        let pad = XYPad::new(XYPadValue::new(0.33, 0.4))
            .x_range(-1.0, 1.0)
            .y_range(0.0, 10.0)
            .step(0.25);
        assert_eq!(pad.value, XYPadValue::new(0.25, 0.5));
        assert_eq!(
            pad.value_at(75.0, 25.0, 100.0, 100.0, None),
            XYPadValue::new(0.5, 7.5)
        );
        assert_eq!(
            pad.value_at(200.0, -10.0, 100.0, 100.0, None),
            XYPadValue::new(1.0, 10.0)
        );
        assert_eq!(
            pad.keyboard_value(XYPadValue::new(0.9, 0.0), XYPadAdjustment::Right),
            XYPadValue::new(1.0, 0.0)
        );
        assert_eq!(
            pad.keyboard_value(XYPadValue::new(0.5, 0.5), XYPadAdjustment::Up),
            XYPadValue::new(0.5, 0.75)
        );
    }

    #[test]
    fn a_cancelled_drag_previews_the_value_it_goes_back_to() {
        let mut context = AppContext::new();
        let start = XYPadValue::new(0.25, 0.25);
        let pad = context
            .create_component(document(), XYPad::new(start))
            .unwrap();
        layout(&mut context, pad.stable_id());
        let events = collect_events(&mut context, pad);
        let drags = crate::tests::unchanged_drags(&mut context);
        assert!(
            XYPad::begin_drag(&mut context, document(), 1, pad.stable_id(), 75.0, 25.0).unwrap()
        );
        events.lock().unwrap().clear();
        assert!(XYPad::end_drag(&mut context, document(), 1, true).unwrap());
        assert_eq!(context.read(pad, |pad| pad.value).unwrap(), start);
        assert_eq!(*events.lock().unwrap(), [XYPadEvent::Input(start)]);
        assert_eq!(drags.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn pointer_emits_input_then_change_on_release() {
        let mut context = AppContext::new();
        let pad = context
            .create_component(
                document(),
                XYPad::new(XYPadValue::default())
                    .x_range(-1.0, 1.0)
                    .y_range(0.0, 10.0)
                    .step(0.25),
            )
            .unwrap();
        layout(&mut context, pad.stable_id());
        let events = collect_events(&mut context, pad);

        assert!(
            XYPad::begin_drag(&mut context, document(), 1, pad.stable_id(), 75.0, 25.0).unwrap()
        );
        assert_eq!(
            context.read(pad, |pad| pad.value).unwrap(),
            XYPadValue::new(0.5, 7.5)
        );
        assert!(XYPad::update_drag(&mut context, document(), 1, 200.0, -10.0, false).unwrap());
        assert_eq!(
            context.read(pad, |pad| pad.value).unwrap(),
            XYPadValue::new(1.0, 10.0)
        );
        assert!(XYPad::end_drag(&mut context, document(), 1, false).unwrap());
        assert_eq!(
            *events.lock().unwrap(),
            [
                XYPadEvent::Input(XYPadValue::new(0.5, 7.5)),
                XYPadEvent::Input(XYPadValue::new(1.0, 10.0)),
                XYPadEvent::Change(XYPadValue::new(1.0, 10.0)),
            ]
        );
        assert!(context.world().pointer_capture(document(), 1).is_none());
    }

    #[test]
    fn keyboard_arrows_commit_change_after_focus() {
        let mut context = AppContext::new();
        let pad = context
            .create_component(document(), XYPad::new(XYPadValue::new(0.5, 0.5)).step(0.25))
            .unwrap();
        let events = collect_events(&mut context, pad);
        assert!(context.focus_node(document(), pad.stable_id()).unwrap());
        assert!(XYPad::adjust_focused(&mut context, document(), XYPadAdjustment::Up).unwrap());
        assert_eq!(
            context.read(pad, |pad| pad.value).unwrap(),
            XYPadValue::new(0.5, 0.75)
        );
        assert!(XYPad::adjust_focused(&mut context, document(), XYPadAdjustment::Left).unwrap());
        assert_eq!(
            *events.lock().unwrap(),
            [
                XYPadEvent::Change(XYPadValue::new(0.5, 0.75)),
                XYPadEvent::Change(XYPadValue::new(0.25, 0.75)),
            ]
        );
    }

    #[test]
    fn disabled_and_loading_ignore_pointer_and_keyboard() {
        for inactive in [
            XYPad::new(XYPadValue::new(0.2, 0.2)).disabled(true),
            XYPad::new(XYPadValue::new(0.2, 0.2)).loading(true),
        ] {
            let mut context = AppContext::new();
            let pad = context.create_component(document(), inactive).unwrap();
            layout(&mut context, pad.stable_id());
            let events = collect_events(&mut context, pad);
            assert!(!context.focus_node(document(), pad.stable_id()).unwrap());
            assert!(
                !XYPad::begin_drag(&mut context, document(), 1, pad.stable_id(), 80.0, 20.0)
                    .unwrap()
            );
            assert!(
                !XYPad::adjust_focused(&mut context, document(), XYPadAdjustment::Right).unwrap()
            );
            assert_eq!(
                context.read(pad, |pad| pad.value).unwrap(),
                XYPadValue::new(0.2, 0.2)
            );
            assert!(events.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn invalid_projects_danger_border_role() {
        let mut context = AppContext::new();
        let pad = context
            .create_component(
                document(),
                XYPad::new(XYPadValue::default()).invalid(true).label("Pan"),
            )
            .unwrap();
        let style = context.world().node_style(pad.stable_id()).unwrap();
        assert_eq!(style.border_role(), Some(SemanticColorRole::Danger));
        assert_eq!(
            style.interaction.hovered.border,
            Some(SemanticColorRole::Danger)
        );
        assert_eq!(
            style.interaction.focused.border,
            Some(SemanticColorRole::Danger)
        );
        assert_ne!(
            style.interaction.focused.border,
            Some(SemanticColorRole::Accent)
        );
        assert_eq!(style.layout.height, Some(LengthSpec::Px(48.0)));
        assert_eq!(style.layout.width, Some(LengthSpec::Fill));
        assert_eq!(style.layout.border_width, Some(1.0));
        let accessibility = context.world().accessibility(pad.stable_id()).unwrap();
        assert!(accessibility.invalid);
        assert_eq!(accessibility.label.as_deref(), Some("Pan"));
        assert_eq!(accessibility.role, AccessibilityRole::Slider);
        assert!(matches!(
            context
                .world()
                .widget_visual_as::<XYPadVisual>(pad.stable_id()),
            Some(XYPadVisual { invalid: true, .. })
        ));
    }

    #[test]
    fn a_picture_pad_drops_the_axes_and_rings_the_value() {
        let mut context = AppContext::new();
        let root = context
            .create_component(document(), nana_ui_runtime::Stack::column(0.0))
            .unwrap();
        let plain = context
            .create_component(document(), XYPad::new(XYPadValue::new(0.25, 0.75)))
            .unwrap();
        let picture = context
            .create_component(
                document(),
                XYPad::new(XYPadValue::new(0.25, 0.75))
                    .surface(XYPadSurface::Picture)
                    .height(120.0),
            )
            .unwrap();
        context.append_child(root, plain).unwrap();
        context.append_child(root, picture).unwrap();
        context
            .layout_document(
                document(),
                nana_ui_runtime::LayoutViewport::new(200.0, 400.0),
            )
            .unwrap();
        let world = context.world();

        let Some(XYPadLayout {
            h_axis,
            v_axis,
            thumb_ring,
            ..
        }) = XYPad::layout(world, plain.stable_id())
        else {
            panic!("plain pad geometry");
        };
        assert!(
            h_axis.is_some() && v_axis.is_some(),
            "a plain pad keeps its axes"
        );
        assert!(thumb_ring.is_none(), "and its accent dot");
        assert!(matches!(
            world.widget_visual_as::<XYPadVisual>(plain.stable_id()),
            Some(XYPadVisual { picture: false, .. })
        ));

        let bounds = world.layout_box(picture.stable_id()).unwrap();
        assert_eq!(bounds.height, 120.0, "the height overrides the size's");
        let Some(XYPadLayout {
            thumb,
            h_axis,
            v_axis,
            thumb_ring,
            ..
        }) = XYPad::layout(world, picture.stable_id())
        else {
            panic!("picture pad geometry");
        };
        assert!(h_axis.is_none() && v_axis.is_none(), "no crosshair");
        assert_eq!(
            thumb_ring,
            Some(nana_ui_runtime::scene_contract::ContrastRing::from_effects(
                world.theme().effects()
            ))
        );
        assert_eq!(thumb.width, nana_ui_core::space::XXL);
        // Centred on the value: x across, y up.
        assert!((thumb.x + thumb.width / 2.0 - (bounds.x + bounds.width * 0.25)).abs() < 0.01);
        assert!((thumb.y + thumb.height / 2.0 - (bounds.y + bounds.height * 0.25)).abs() < 0.01);
        assert!(matches!(
            world.widget_visual_as::<XYPadVisual>(picture.stable_id()),
            Some(XYPadVisual { picture: true, .. })
        ));
        // Still the same slider for assistive technology.
        assert_eq!(
            world.accessibility(picture.stable_id()).unwrap().role,
            AccessibilityRole::Slider
        );
        // A height that is not finite and positive keeps the size's.
        assert_eq!(
            XYPad::new(XYPadValue::default()).height(f32::NAN).height,
            None
        );
    }

    #[test]
    fn shift_locks_the_first_dominant_axis() {
        let mut context = AppContext::new();
        let pad = context
            .create_component(
                document(),
                XYPad::new(XYPadValue::default())
                    .x_range(-1.0, 1.0)
                    .y_range(0.0, 10.0),
            )
            .unwrap();
        layout(&mut context, pad.stable_id());

        assert!(
            XYPad::begin_drag(&mut context, document(), 3, pad.stable_id(), 50.0, 50.0).unwrap()
        );
        assert_eq!(
            context.read(pad, |pad| pad.value).unwrap(),
            XYPadValue::new(0.0, 5.0)
        );
        assert!(XYPad::update_drag(&mut context, document(), 3, 80.0, 55.0, true).unwrap());
        let locked = context.read(pad, |pad| pad.value).unwrap();
        assert_eq!(locked, XYPadValue::new(0.6, 5.0));
        assert_eq!(
            context
                .read(pad, |pad| pad.dragging.unwrap().axis_lock)
                .unwrap(),
            Some(XYPadAxisLock::Horizontal)
        );
        assert!(XYPad::update_drag(&mut context, document(), 3, 80.0, 10.0, true).unwrap());
        assert_eq!(
            context.read(pad, |pad| pad.value).unwrap(),
            XYPadValue::new(0.6, 5.0)
        );
        assert!(XYPad::update_drag(&mut context, document(), 3, 80.0, 10.0, false).unwrap());
        assert_eq!(
            context.read(pad, |pad| pad.value).unwrap(),
            XYPadValue::new(0.6, 9.0)
        );
    }

    #[test]
    fn ellipse_domain_radially_projects_sanitizes_locks_and_steps() {
        let pad = XYPad::new(XYPadValue::new(1.0, 1.0))
            .x_range(-1.0, 1.0)
            .y_range(-1.0, 1.0)
            .domain(XYPadDomain::Ellipse);
        let inv_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;
        assert!((pad.value.x - inv_sqrt2).abs() < 1e-5);
        assert!((pad.value.y - inv_sqrt2).abs() < 1e-5);
        // Idempotent sanitization.
        assert_eq!(pad.sanitized(pad.value), pad.value);

        // Unclamped radial projection from outside corner preserves true angle.
        // At (200, 0) on a 100x100 pad: nx=2.0 -> u=3.0, ny=0.0 -> v=1.0.
        let projected = pad.value_at(200.0, 0.0, 100.0, 100.0, None);
        let expected_r = (3.0_f32 * 3.0 + 1.0).sqrt();
        assert!((projected.x - 3.0 / expected_r).abs() < 1e-5);
        assert!((projected.y - 1.0 / expected_r).abs() < 1e-5);

        // Shift horizontal axis-lock clamps x to the horizontal chord at y = 0.6.
        let locked = pad.value_at(
            100.0,
            50.0,
            100.0,
            100.0,
            Some((XYPadAxisLock::Horizontal, XYPadValue::new(0.0, 0.6))),
        );
        assert!((locked.y - 0.6).abs() < 1e-6);
        assert!((locked.x - 0.8).abs() < 1e-5);

        // Arrow key step from top pole slides along the ellipse boundary instead of sticking.
        let pole = XYPadValue::new(0.0, 1.0);
        let stepped = pad.keyboard_value(pole, XYPadAdjustment::Right);
        assert!(stepped.x > 0.0);
        assert!(stepped.x * stepped.x + stepped.y * stepped.y <= 1.0 + 1e-5);

        // Step quantization stays strictly inside the ellipse.
        let stepped_pad = XYPad::new(XYPadValue::new(1.0, 1.0))
            .x_range(-1.0, 1.0)
            .y_range(-1.0, 1.0)
            .step(0.25)
            .domain(XYPadDomain::Ellipse);
        assert!(
            stepped_pad.value.x * stepped_pad.value.x + stepped_pad.value.y * stepped_pad.value.y
                <= 1.0 + 1e-5
        );
    }

    #[test]
    fn ellipse_domain_sets_clip_path_parent_clips_thumb_and_a11y_description() {
        let mut context = AppContext::new();
        let pad = context
            .create_component(
                document(),
                XYPad::new(XYPadValue::new(1.0, 0.0))
                    .x_range(-1.0, 1.0)
                    .y_range(-1.0, 1.0)
                    .domain(XYPadDomain::Ellipse)
                    .label("Direction"),
            )
            .unwrap();
        layout(&mut context, pad.stable_id());

        let style = context.world().node_style(pad.stable_id()).unwrap();
        assert!(matches!(
            style.layout.paint.clip_path,
            Some(nana_ui_core::ClipPath::Ellipse(_))
        ));
        let a11y = context.world().accessibility(pad.stable_id()).unwrap();
        assert!(
            a11y.description
                .as_deref()
                .is_some_and(|desc| desc.contains("elliptical")),
            "expected elliptical a11y description, got {:?}",
            a11y.description
        );

        let extracted = context.world().extract_nodes(&[pad.stable_id()]);
        let paint = extracted[0]
            .widget_paint
            .as_ref()
            .expect("xy pad widget paint");
        assert_eq!(
            paint.root_surface.as_ref().and_then(|s| s.border_width),
            Some(0.0)
        );
        // Ellipse border is emitted as a Vector op and thumb uses parent_clips.
        assert!(
            paint
                .ops
                .iter()
                .any(|op| matches!(op.op, WidgetPaintOp::Vector { .. }))
        );
        assert!(paint.ops.last().is_some_and(|op| op.use_parent_clips));
    }

    #[test]
    fn coordinate_helpers_round_trip_and_snap_to_markers() {
        let bounds = LayoutBox {
            x: 20.0,
            y: 40.0,
            width: 200.0,
            height: 100.0,
        };
        let plot = XYPad::plot_rect(bounds);
        assert_eq!(plot, bounds);

        let marker = XYPadMarker::new(XYPadValue::new(0.0, 0.0))
            .shape(XYPadMarkerShape::Diamond)
            .tone(SemanticColorRole::Accent);
        let pad = XYPad::new(XYPadValue::default())
            .x_range(-1.0, 1.0)
            .y_range(-1.0, 1.0)
            .markers([marker])
            .snap_radius(8.0);

        let sample = XYPadValue::new(0.5, -0.5);
        let pt = pad.value_to_point(sample, bounds);
        assert_eq!(pt, [20.0 + 150.0, 40.0 + 75.0]);
        assert_eq!(pad.point_to_value(pt, bounds), sample);

        // Point within 8px of center marker (120, 90) snaps to (0, 0).
        assert_eq!(
            pad.point_to_value([124.0, 93.0], bounds),
            XYPadValue::new(0.0, 0.0)
        );
        // Point outside snap_radius (15px away) does not snap.
        let unsnapped = pad.point_to_value([135.0, 90.0], bounds);
        assert!((unsnapped.x - 0.15).abs() < 1e-5);
    }

    #[test]
    fn backdrop_painter_honors_paint_key_and_renders_between_surface_and_reticle() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingBackdrop {
            key: u64,
            calls: Arc<AtomicUsize>,
        }

        impl Painter for CountingBackdrop {
            fn paint(&self, cx: &mut nana_ui_runtime::PaintContext<'_>) {
                self.calls.fetch_add(1, Ordering::SeqCst);
                let mut path = PaintPath::new();
                path.rect(cx.bounds());
                cx.fill_path(&path, SemanticColorRole::Header);
            }

            fn paint_key(&self) -> u64 {
                self.key
            }
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let mut context = AppContext::new();
        let pad = context
            .create_component(
                document(),
                XYPad::new(XYPadValue::new(0.25, 0.25))
                    .backdrop_painter(CountingBackdrop {
                        key: 1,
                        calls: Arc::clone(&calls),
                    })
                    .markers([XYPadMarker::new(XYPadValue::new(0.5, 0.5))
                        .shape(XYPadMarkerShape::Crosshair)
                        .color([1.0, 0.5, 0.0, 1.0])]),
            )
            .unwrap();
        layout(&mut context, pad.stable_id());

        let extracted_1 = context.world().extract_nodes(&[pad.stable_id()]);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let paint_1 = extracted_1[0].widget_paint.as_ref().unwrap();
        // After the node's own text, slot 1 must be the backdrop Vector op,
        // before axes (3, 4), markers (5), frame (6), thumb (7).
        assert!(matches!(paint_1.ops[0].op, WidgetPaintOp::NodeText(_)));
        assert_eq!(paint_1.ops[1].slot, 1);
        assert!(matches!(paint_1.ops[1].op, WidgetPaintOp::Vector { .. }));
        assert_eq!(paint_1.ops.last().unwrap().slot, 7);

        // Changing XYPad.value (drag) while keeping the same paint_key must NOT re-invoke backdrop paint.
        context
            .update_component(pad, |p, _| {
                p.value = XYPadValue::new(0.75, 0.75);
                p.backdrop_painter = Some(NodePainter::new(CountingBackdrop {
                    key: 1,
                    calls: Arc::clone(&calls),
                }));
            })
            .unwrap();
        let _ = context.world().extract_nodes(&[pad.stable_id()]);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Changing paint_key MUST re-record the backdrop painter.
        context
            .update_component(pad, |p, _| {
                p.backdrop_painter = Some(NodePainter::new(CountingBackdrop {
                    key: 2,
                    calls: Arc::clone(&calls),
                }));
            })
            .unwrap();
        let _ = context.world().extract_nodes(&[pad.stable_id()]);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}
