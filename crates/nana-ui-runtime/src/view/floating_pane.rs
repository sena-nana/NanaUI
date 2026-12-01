//! Draggable, viewport-clamped, resizable floating panel with double-click
//! reset, accessible keyboard resize, and optional compositor-transform drag
//! preview ([`FloatingPane`], [`FloatingResizeHandles`]).

use std::sync::{Arc, Mutex};
use std::time::Instant;

use nana_ui_core::{
    AlignSpec, CursorSpec, ElevationRole, JustifySpec, LengthSpec, MotionRole, OverflowSpec,
    PaintTransform, PointerEventsSpec, PositionSpec, RadiusTier, SemanticColorRole, SpacingStep,
    WindowResizeEdge,
};
use nana_ui_input::KeyState;

use super::controls::StyledComponent;
use super::node::{AnyView, IntoView, NodeRef, ViewBuilder, node_ref, widget};
use super::prop::{FieldWrite, IntoProp, PropSource};
use super::reactive::{Signal, on_mount, signal};
use crate::{
    AccessibilityRole, AccessibilityState, Activate, ComponentView, Entity, InteractionState,
    LayoutBox, MutationQueue, NodeKind, NodePainter, NodeStyle, PointerDragPhase, PointerDragged,
    StableNodeId, Stack, UiWorld,
};

/// Logical position and size of a [`FloatingPane`] inside its viewport.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatingPaneRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Lower corner handle used to resize a [`FloatingPane`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResizeCorner {
    BottomLeft,
    BottomRight,
}

impl From<ResizeCorner> for WindowResizeEdge {
    fn from(corner: ResizeCorner) -> Self {
        match corner {
            ResizeCorner::BottomLeft => Self::SouthWest,
            ResizeCorner::BottomRight => Self::SouthEast,
        }
    }
}

/// Edge insets (in logical pixels) offsetting resize handles inward from the
/// outer shell bounds.
///
/// Useful on non-rectangular chromeless panes (for example a pane whose main
/// body starts below a raised top tab) so edge and corner handles align to the
/// true body silhouette while transparent cutouts remain pass-through.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ResizeHandleInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl ResizeHandleInsets {
    pub const ZERO: Self = Self {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    };

    pub fn new(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        let clamp = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
        Self {
            top: clamp(top),
            right: clamp(right),
            bottom: clamp(bottom),
            left: clamp(left),
        }
    }
}

/// Which resize edges and corners a [`FloatingPane`] or [`FloatingResizeHandles`]
/// exposes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ResizeEdges {
    /// Bottom-left and bottom-right corner grips only (legacy default).
    #[default]
    BottomCorners,
    /// All four edges and all four corners.
    All,
}

impl ResizeEdges {
    fn list(self) -> &'static [WindowResizeEdge] {
        match self {
            Self::BottomCorners => &[WindowResizeEdge::SouthWest, WindowResizeEdge::SouthEast],
            Self::All => &[
                WindowResizeEdge::North,
                WindowResizeEdge::South,
                WindowResizeEdge::West,
                WindowResizeEdge::East,
                WindowResizeEdge::NorthWest,
                WindowResizeEdge::NorthEast,
                WindowResizeEdge::SouthWest,
                WindowResizeEdge::SouthEast,
            ],
        }
    }
}

fn viewport_safe_area(viewport: (f32, f32), margin: f32) -> LayoutBox {
    let margin = margin.max(f32::default());
    LayoutBox {
        x: margin,
        y: margin,
        width: (viewport.0 - margin * 2.0).max(f32::default()),
        height: (viewport.1 - margin * 2.0).max(f32::default()),
    }
}

impl FloatingPaneRect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Clamp size and position so the pane stays inside `bounds` and within
    /// `min_size`..=`max_size`.
    pub fn clamp_to_bounds(
        self,
        bounds: LayoutBox,
        min_size: (f32, f32),
        max_size: Option<(f32, f32)>,
    ) -> Self {
        let min_w = min_size.0.max(1.0);
        let min_h = min_size.1.max(1.0);
        let bounds_max_w = bounds.width.max(min_w);
        let bounds_max_h = bounds.height.max(min_h);
        let max_w = max_size
            .map(|(w, _)| w.max(min_w).min(bounds_max_w))
            .unwrap_or(bounds_max_w);
        let max_h = max_size
            .map(|(_, h)| h.max(min_h).min(bounds_max_h))
            .unwrap_or(bounds_max_h);
        let width = self.width.clamp(min_w, max_w);
        let height = self.height.clamp(min_h, max_h);
        let max_x = (bounds.x + bounds.width - width).max(bounds.x);
        let max_y = (bounds.y + bounds.height - height).max(bounds.y);
        Self {
            x: self.x.clamp(bounds.x, max_x),
            y: self.y.clamp(bounds.y, max_y),
            width,
            height,
        }
    }

    /// Clamp size and position so the pane stays inside `viewport` with at
    /// least `margin` logical pixels from every edge and at least `min_size`.
    pub fn clamp_to_viewport(
        self,
        viewport: (f32, f32),
        min_size: (f32, f32),
        margin: f32,
    ) -> Self {
        self.clamp_to_bounds(viewport_safe_area(viewport, margin), min_size, None)
    }

    /// Translate by `(dx, dy)` and clamp inside `bounds`.
    pub fn dragged_in_bounds(
        self,
        dx: f32,
        dy: f32,
        bounds: LayoutBox,
        min_size: (f32, f32),
        max_size: Option<(f32, f32)>,
    ) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
        .clamp_to_bounds(bounds, min_size, max_size)
    }

    /// Translate by `(dx, dy)` and clamp inside `viewport`.
    pub fn dragged(
        self,
        dx: f32,
        dy: f32,
        viewport: (f32, f32),
        min_size: (f32, f32),
        margin: f32,
    ) -> Self {
        self.dragged_in_bounds(dx, dy, viewport_safe_area(viewport, margin), min_size, None)
    }

    /// Resize from any of the eight edges or corners by `(dx, dy)` while
    /// anchoring the opposite edge(s), optionally locking `width / height ==
    /// aspect` and clamping inside `bounds` and `min_size`..=`max_size`.
    #[allow(clippy::too_many_arguments)]
    pub fn resized_edge(
        self,
        edge: WindowResizeEdge,
        dx: f32,
        dy: f32,
        aspect: Option<f32>,
        bounds: LayoutBox,
        min_size: (f32, f32),
        max_size: Option<(f32, f32)>,
    ) -> Self {
        let min_w = min_size.0.max(1.0);
        let min_h = min_size.1.max(1.0);
        let bounds_right = bounds.x + bounds.width;
        let bounds_bottom = bounds.y + bounds.height;
        let right = self.x + self.width;
        let bottom = self.y + self.height;

        let moves_west = matches!(
            edge,
            WindowResizeEdge::West | WindowResizeEdge::NorthWest | WindowResizeEdge::SouthWest
        );
        let moves_east = matches!(
            edge,
            WindowResizeEdge::East | WindowResizeEdge::NorthEast | WindowResizeEdge::SouthEast
        );
        let moves_north = matches!(
            edge,
            WindowResizeEdge::North | WindowResizeEdge::NorthWest | WindowResizeEdge::NorthEast
        );
        let moves_south = matches!(
            edge,
            WindowResizeEdge::South | WindowResizeEdge::SouthWest | WindowResizeEdge::SouthEast
        );

        let avail_w = if moves_west {
            (right - bounds.x).max(min_w)
        } else {
            (bounds_right - self.x).max(min_w)
        };
        let avail_h = if moves_north {
            (bottom - bounds.y).max(min_h)
        } else {
            (bounds_bottom - self.y).max(min_h)
        };
        let max_w = max_size
            .map(|(w, _)| w.max(min_w).min(avail_w))
            .unwrap_or(avail_w);
        let max_h = max_size
            .map(|(_, h)| h.max(min_h).min(avail_h))
            .unwrap_or(avail_h);

        let raw_w = if moves_east {
            self.width + dx
        } else if moves_west {
            self.width - dx
        } else {
            self.width
        };
        let raw_h = if moves_south {
            self.height + dy
        } else if moves_north {
            self.height - dy
        } else {
            self.height
        };

        let (width, height) = if let Some(ratio) = aspect.filter(|r| r.is_finite() && *r > 0.0) {
            let eff_min_w = min_w.max(min_h * ratio);
            let eff_max_w = max_w.min(max_h * ratio).max(eff_min_w);
            let candidate_w = match (moves_west || moves_east, moves_north || moves_south) {
                (true, false) => raw_w,
                (false, true) => raw_h * ratio,
                _ => {
                    if dx.abs() >= dy.abs() {
                        raw_w
                    } else {
                        raw_h * ratio
                    }
                }
            };
            let w = candidate_w.clamp(eff_min_w, eff_max_w);
            (w, (w / ratio).clamp(min_h, max_h))
        } else {
            (raw_w.clamp(min_w, max_w), raw_h.clamp(min_h, max_h))
        };

        let x = if moves_west { right - width } else { self.x };
        let y = if moves_north { bottom - height } else { self.y };
        Self {
            x,
            y,
            width,
            height,
        }
        .clamp_to_bounds(bounds, min_size, max_size)
    }

    /// Resize from `corner` by `(dx, dy)` while anchoring the opposite corner,
    /// optionally locking `width / height == aspect` and clamping inside
    /// `viewport`.
    #[allow(clippy::too_many_arguments)]
    pub fn resized_corner(
        self,
        corner: ResizeCorner,
        dx: f32,
        dy: f32,
        aspect: Option<f32>,
        viewport: (f32, f32),
        min_size: (f32, f32),
        margin: f32,
    ) -> Self {
        self.resized_edge(
            corner.into(),
            dx,
            dy,
            aspect,
            viewport_safe_area(viewport, margin),
            min_size,
            None,
        )
    }
}

fn edge_cursor(edge: WindowResizeEdge) -> CursorSpec {
    match edge {
        WindowResizeEdge::East | WindowResizeEdge::West => CursorSpec::EwResize,
        WindowResizeEdge::North | WindowResizeEdge::South => CursorSpec::NsResize,
        WindowResizeEdge::NorthEast | WindowResizeEdge::SouthWest => CursorSpec::NeswResize,
        WindowResizeEdge::NorthWest | WindowResizeEdge::SouthEast => CursorSpec::NwseResize,
    }
}

fn edge_label(edge: WindowResizeEdge) -> &'static str {
    match edge {
        WindowResizeEdge::North => "Resize north edge",
        WindowResizeEdge::South => "Resize south edge",
        WindowResizeEdge::East => "Resize east edge",
        WindowResizeEdge::West => "Resize west edge",
        WindowResizeEdge::NorthEast => "Resize northeast corner",
        WindowResizeEdge::NorthWest => "Resize northwest corner",
        WindowResizeEdge::SouthEast => "Resize southeast corner",
        WindowResizeEdge::SouthWest => "Resize southwest corner",
    }
}

fn keyboard_delta_for_edge(edge: WindowResizeEdge, key: &str, step: f32) -> Option<(f32, f32)> {
    let allow_x = !matches!(edge, WindowResizeEdge::North | WindowResizeEdge::South);
    let allow_y = !matches!(edge, WindowResizeEdge::East | WindowResizeEdge::West);
    match key {
        "ArrowLeft" if allow_x => Some((-step, 0.0)),
        "ArrowRight" if allow_x => Some((step, 0.0)),
        "ArrowUp" if allow_y => Some((0.0, -step)),
        "ArrowDown" if allow_y => Some((0.0, step)),
        _ => None,
    }
}

struct FloatingPaneRectWrite;

impl FieldWrite<Stack, FloatingPaneRect> for FloatingPaneRectWrite {
    const FIELD: &'static str = "FloatingPane.rect";

    fn write(target: &mut Stack, rect: FloatingPaneRect) {
        let layout = Arc::make_mut(&mut target.node_style_mut().layout);
        layout.position = PositionSpec::Absolute;
        layout.offset_left = Some(LengthSpec::Px(rect.x));
        layout.offset_top = Some(LengthSpec::Px(rect.y));
        layout.width = Some(LengthSpec::Px(rect.width));
        layout.height = Some(LengthSpec::Px(rect.height));
    }

    fn differs(target: &Stack, rect: &FloatingPaneRect) -> bool {
        let layout = &target.node_style().layout;
        layout.offset_left != Some(LengthSpec::Px(rect.x))
            || layout.offset_top != Some(LengthSpec::Px(rect.y))
            || layout.width != Some(LengthSpec::Px(rect.width))
            || layout.height != Some(LengthSpec::Px(rect.height))
    }
}

struct FloatingDragPreviewWrite;

impl FieldWrite<Stack, Option<(f32, f32)>> for FloatingDragPreviewWrite {
    const FIELD: &'static str = "FloatingPane.drag_preview";

    fn write(target: &mut Stack, offset: Option<(f32, f32)>) {
        let layout = Arc::make_mut(&mut target.node_style_mut().layout);
        layout.transforms.transform = offset.map(|(dx, dy)| PaintTransform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: dx,
            f: dy,
        });
    }

    fn differs(target: &Stack, offset: &Option<(f32, f32)>) -> bool {
        let desired = offset.map(|(dx, dy)| PaintTransform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: dx,
            f: dy,
        });
        target.node_style().layout.transforms.transform != desired
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragSurfaceSizing {
    FullBar,
    ShrinkWrap,
    FlexFill,
}

#[derive(Debug, Clone, PartialEq)]
struct FloatingDragSurface {
    label: Arc<str>,
    style: NodeStyle,
}

impl FloatingDragSurface {
    fn new(label: impl Into<Arc<str>>, sizing: DragSurfaceSizing) -> Self {
        let mut style = NodeStyle::default();
        let layout = Arc::make_mut(&mut style.layout);
        layout.pointer_events = Some(PointerEventsSpec::Auto);
        match sizing {
            DragSurfaceSizing::FullBar => {
                layout.width = Some(LengthSpec::Fill);
                layout.justify_content = JustifySpec::SpaceBetween;
            }
            DragSurfaceSizing::ShrinkWrap => {
                layout.flex_shrink = Some(0.0);
            }
            DragSurfaceSizing::FlexFill => {
                layout.flex_grow = Some(1.0);
                layout.min_width = Some(LengthSpec::Px(f32::default()));
            }
        }
        layout.direction = Some(crate::FlexDirection::Row);
        layout.align_items = AlignSpec::Center;
        Self {
            label: label.into(),
            style,
        }
    }
}

impl ComponentView for FloatingDragSurface {
    const TYPE_ID: Option<&'static str> = None;

    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        activation: Some(|cx, entity| {
            cx.update_component(entity, |_, view_cx| {
                view_cx.emit(Activate);
            })?;
            Ok(true)
        }),
        ..crate::TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "floating-pane-drag-handle".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        crate::view_components::project_common(
            id,
            world,
            mutations,
            &self.style,
            InteractionState {
                pointer_events: true,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                label: Some(Arc::clone(&self.label)),
                ..AccessibilityState::default()
            },
        );
    }
}

#[derive(Debug, Clone, PartialEq)]
struct FloatingResizeHandle {
    edge: WindowResizeEdge,
    label: Arc<str>,
    style: NodeStyle,
}

impl FloatingResizeHandle {
    fn new(
        edge: WindowResizeEdge,
        strip_thickness: f32,
        corner_extent: f32,
        insets: ResizeHandleInsets,
        show_hover_fill: bool,
    ) -> Self {
        let mut style = NodeStyle::default();
        if show_hover_fill {
            style.interaction.hovered.background = Some(SemanticColorRole::Hover);
        }
        let layout = Arc::make_mut(&mut style.layout);
        layout.position = PositionSpec::Absolute;
        layout.pointer_events = Some(PointerEventsSpec::Auto);
        layout.z_index = Some(1);
        layout.cursor = Some(edge_cursor(edge));
        match edge {
            WindowResizeEdge::North => {
                layout.offset_top = Some(LengthSpec::Px(insets.top));
                layout.offset_left = Some(LengthSpec::Px(insets.left + corner_extent));
                layout.offset_right = Some(LengthSpec::Px(insets.right + corner_extent));
                layout.height = Some(LengthSpec::Px(strip_thickness));
            }
            WindowResizeEdge::South => {
                layout.offset_bottom = Some(LengthSpec::Px(insets.bottom));
                layout.offset_left = Some(LengthSpec::Px(insets.left + corner_extent));
                layout.offset_right = Some(LengthSpec::Px(insets.right + corner_extent));
                layout.height = Some(LengthSpec::Px(strip_thickness));
            }
            WindowResizeEdge::West => {
                layout.offset_left = Some(LengthSpec::Px(insets.left));
                layout.offset_top = Some(LengthSpec::Px(insets.top + corner_extent));
                layout.offset_bottom = Some(LengthSpec::Px(insets.bottom + corner_extent));
                layout.width = Some(LengthSpec::Px(strip_thickness));
            }
            WindowResizeEdge::East => {
                layout.offset_right = Some(LengthSpec::Px(insets.right));
                layout.offset_top = Some(LengthSpec::Px(insets.top + corner_extent));
                layout.offset_bottom = Some(LengthSpec::Px(insets.bottom + corner_extent));
                layout.width = Some(LengthSpec::Px(strip_thickness));
            }
            WindowResizeEdge::NorthWest => {
                layout.offset_top = Some(LengthSpec::Px(insets.top));
                layout.offset_left = Some(LengthSpec::Px(insets.left));
                layout.width = Some(LengthSpec::Px(corner_extent));
                layout.height = Some(LengthSpec::Px(corner_extent));
            }
            WindowResizeEdge::NorthEast => {
                layout.offset_top = Some(LengthSpec::Px(insets.top));
                layout.offset_right = Some(LengthSpec::Px(insets.right));
                layout.width = Some(LengthSpec::Px(corner_extent));
                layout.height = Some(LengthSpec::Px(corner_extent));
            }
            WindowResizeEdge::SouthWest => {
                layout.offset_bottom = Some(LengthSpec::Px(insets.bottom));
                layout.offset_left = Some(LengthSpec::Px(insets.left));
                layout.width = Some(LengthSpec::Px(corner_extent));
                layout.height = Some(LengthSpec::Px(corner_extent));
            }
            WindowResizeEdge::SouthEast => {
                layout.offset_bottom = Some(LengthSpec::Px(insets.bottom));
                layout.offset_right = Some(LengthSpec::Px(insets.right));
                layout.width = Some(LengthSpec::Px(corner_extent));
                layout.height = Some(LengthSpec::Px(corner_extent));
            }
        }
        Self {
            edge,
            label: Arc::from(edge_label(edge)),
            style,
        }
    }
}

impl ComponentView for FloatingResizeHandle {
    const TYPE_ID: Option<&'static str> = None;

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "floating-pane-resize-handle".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        crate::view_components::project_common(
            id,
            world,
            mutations,
            &self.style,
            InteractionState {
                pointer_events: true,
                focusable: true,
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                label: Some(Arc::clone(&self.label)),
                ..AccessibilityState::default()
            },
        );
    }
}

enum BoundsSource {
    Viewport {
        viewport: PropSource<(f32, f32)>,
        margin: f32,
    },
    SafeArea(PropSource<LayoutBox>),
}

impl BoundsSource {
    fn resolve(&mut self) -> LayoutBox {
        match self {
            Self::Viewport { viewport, margin } => viewport_safe_area(viewport.get(), *margin),
            Self::SafeArea(area) => area.get(),
        }
    }
}

type RectChangeCallback = Arc<Mutex<Box<dyn FnMut(FloatingPaneRect) + Send + 'static>>>;

fn publish_rect(
    rect: Signal<FloatingPaneRect>,
    cb: &Option<RectChangeCallback>,
    next: FloatingPaneRect,
) {
    rect.set(next);
    if let Some(cb) = cb
        && let Ok(mut f) = cb.lock()
    {
        f(next);
    }
}

#[allow(clippy::too_many_arguments)]
fn build_resize_handles(
    edges: ResizeEdges,
    insets: ResizeHandleInsets,
    show_hover_fill: bool,
    rect: Signal<FloatingPaneRect>,
    default_rect: FloatingPaneRect,
    bounds: Arc<Mutex<BoundsSource>>,
    min_size: (f32, f32),
    max_size: Option<(f32, f32)>,
    aspect_ratio: Option<f32>,
    keyboard_step: f32,
    on_change: Option<RectChangeCallback>,
) -> Vec<AnyView> {
    let strip_thickness = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Sm);
    let corner_extent = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Lg);
    let fine_step = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Xs);

    let mut handles = Vec::with_capacity(edges.list().len());
    for &edge in edges.list() {
        let resize_origin: Arc<Mutex<Option<FloatingPaneRect>>> = Arc::new(Mutex::new(None));
        let resize_cb = on_change.clone();
        let bounds_drag = Arc::clone(&bounds);

        let handle_ref: NodeRef = node_ref();
        let key_bounds = Arc::clone(&bounds);
        let key_cb = on_change.clone();
        on_mount(move |cx| {
            let Some(id) = handle_ref.get_untracked() else {
                return;
            };
            let entity = Entity::<FloatingResizeHandle>::from_stable_id(id);
            let _ = cx.on_key(entity, move |key| {
                if key.state != KeyState::Pressed {
                    return false;
                }
                let logical = key.logical.0.as_ref();
                if logical == "Home" {
                    let area = super::untrack(|| key_bounds.lock().unwrap().resolve());
                    let next = default_rect.clamp_to_bounds(area, min_size, max_size);
                    publish_rect(rect, &key_cb, next);
                    return true;
                }
                let step = if key.modifiers.shift {
                    fine_step.min(keyboard_step)
                } else {
                    keyboard_step
                };
                let Some((dx, dy)) = keyboard_delta_for_edge(edge, logical, step) else {
                    return false;
                };
                let area = super::untrack(|| key_bounds.lock().unwrap().resolve());
                let current = rect.get_untracked();
                let next =
                    current.resized_edge(edge, dx, dy, aspect_ratio, area, min_size, max_size);
                publish_rect(rect, &key_cb, next);
                true
            });
        });

        let handle_view = widget(FloatingResizeHandle::new(
            edge,
            strip_thickness,
            corner_extent,
            insets,
            show_hover_fill,
        ))
        .node_ref(handle_ref)
        .on(move |drag: &PointerDragged| match drag.phase {
            PointerDragPhase::Started => {
                *resize_origin.lock().unwrap() = Some(rect.get_untracked());
            }
            PointerDragPhase::Moved => {
                if let Some(start) = *resize_origin.lock().unwrap() {
                    let area = super::untrack(|| bounds_drag.lock().unwrap().resolve());
                    let next = start.resized_edge(
                        edge,
                        drag.dx,
                        drag.dy,
                        aspect_ratio,
                        area,
                        min_size,
                        max_size,
                    );
                    publish_rect(rect, &resize_cb, next);
                }
            }
            PointerDragPhase::Ended => {
                *resize_origin.lock().unwrap() = None;
            }
            PointerDragPhase::Cancelled => {
                if let Some(start) = resize_origin.lock().unwrap().take() {
                    publish_rect(rect, &resize_cb, start);
                }
            }
        })
        .into_any();
        handles.push(handle_view);
    }
    handles
}

/// Standalone composable resize handles for custom-chrome floating panes.
///
/// Mount as children of a `PositionSpec::Relative` or `PositionSpec::Absolute`
/// floating shell to attach pointer and keyboard resize handles along the
/// configured [`ResizeEdges`].
pub struct FloatingResizeHandles {
    rect: Signal<FloatingPaneRect>,
    default_rect: FloatingPaneRect,
    bounds: BoundsSource,
    min_size: (f32, f32),
    max_size: Option<(f32, f32)>,
    aspect_ratio: Option<f32>,
    edges: ResizeEdges,
    insets: ResizeHandleInsets,
    show_hover_fill: bool,
    keyboard_step: f32,
    on_change: Option<RectChangeCallback>,
}

/// Create standalone [`FloatingResizeHandles`] driving `rect`.
pub fn floating_resize_handles(rect: Signal<FloatingPaneRect>) -> FloatingResizeHandles {
    let initial = rect.get_untracked();
    let default_min = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Page) * 4.0;
    let margin = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Sm);
    let keyboard_step = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Xxxl);
    FloatingResizeHandles {
        rect,
        default_rect: initial,
        bounds: BoundsSource::Viewport {
            viewport: PropSource::Const((initial.x + initial.width, initial.y + initial.height)),
            margin,
        },
        min_size: (default_min, default_min),
        max_size: None,
        aspect_ratio: None,
        edges: ResizeEdges::All,
        insets: ResizeHandleInsets::ZERO,
        show_hover_fill: false,
        keyboard_step,
        on_change: None,
    }
}

impl FloatingResizeHandles {
    pub fn default_rect(mut self, rect: FloatingPaneRect) -> Self {
        self.default_rect = rect;
        self
    }

    pub fn viewport(mut self, viewport: impl IntoProp<(f32, f32)>) -> Self {
        let margin = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Sm);
        self.bounds = BoundsSource::Viewport {
            viewport: viewport.into_source(),
            margin,
        };
        self
    }

    /// Asymmetric safe-area bounds used to clamp resizes.
    pub fn safe_area(mut self, bounds: impl IntoProp<LayoutBox>) -> Self {
        self.bounds = BoundsSource::SafeArea(bounds.into_source());
        self
    }

    pub fn min_size(mut self, width: f32, height: f32) -> Self {
        self.min_size = (width.max(1.0), height.max(1.0));
        self
    }

    pub fn max_size(mut self, width: f32, height: f32) -> Self {
        self.max_size = Some((width.max(1.0), height.max(1.0)));
        self
    }

    pub fn aspect_ratio(mut self, ratio: Option<f32>) -> Self {
        self.aspect_ratio = ratio.filter(|r| r.is_finite() && *r > 0.0);
        self
    }

    pub fn edges(mut self, edges: ResizeEdges) -> Self {
        self.edges = edges;
        self
    }

    /// Offset resize handles inward from the shell edges `(top, right, bottom,
    /// left)` so handles align with a non-rectangular body silhouette.
    pub fn resize_handle_insets(mut self, top: f32, right: f32, bottom: f32, left: f32) -> Self {
        self.insets = ResizeHandleInsets::new(top, right, bottom, left);
        self
    }

    /// Toggle whether hovering a handle paints a hover wash (`false` by default
    /// for standalone chromeless handles).
    pub fn show_hover_fill(mut self, show: bool) -> Self {
        self.show_hover_fill = show;
        self
    }

    pub fn keyboard_resize_step(mut self, step: f32) -> Self {
        if step.is_finite() && step > 0.0 {
            self.keyboard_step = step;
        }
        self
    }

    pub fn on_change(mut self, handler: impl FnMut(FloatingPaneRect) + Send + 'static) -> Self {
        self.on_change = Some(Arc::new(Mutex::new(Box::new(handler))));
        self
    }
}

impl IntoView for FloatingResizeHandles {
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
        let bounds = Arc::new(Mutex::new(self.bounds));
        let handles = build_resize_handles(
            self.edges,
            self.insets,
            self.show_hover_fill,
            self.rect,
            self.default_rect,
            bounds,
            self.min_size,
            self.max_size,
            self.aspect_ratio,
            self.keyboard_step,
            self.on_change,
        );
        handles.build(vb);
    }
}

/// Draggable, viewport-clamped, resizable floating panel.
pub struct FloatingPane {
    rect: Signal<FloatingPaneRect>,
    default_rect: FloatingPaneRect,
    bounds: BoundsSource,
    min_size: (f32, f32),
    max_size: Option<(f32, f32)>,
    aspect_ratio: Option<f32>,
    draggable: bool,
    resizable: bool,
    resize_edges: ResizeEdges,
    resize_handle_insets: ResizeHandleInsets,
    chromeless: bool,
    painter: Option<NodePainter>,
    drag_preview_transform: bool,
    keyboard_step: f32,
    header: Option<AnyView>,
    header_trailing: Option<AnyView>,
    header_fill_drag: bool,
    content: AnyView,
    on_change: Option<RectChangeCallback>,
}

/// Create a [`FloatingPane`] driven by `rect` containing `content`.
pub fn floating_pane<V: IntoView>(rect: Signal<FloatingPaneRect>, content: V) -> FloatingPane {
    let initial = rect.get_untracked();
    let default_min = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Page) * 4.0;
    let margin = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Sm);
    let keyboard_step = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Xxxl);
    FloatingPane {
        rect,
        default_rect: initial,
        bounds: BoundsSource::Viewport {
            viewport: PropSource::Const((initial.x + initial.width, initial.y + initial.height)),
            margin,
        },
        min_size: (default_min, default_min),
        max_size: None,
        aspect_ratio: None,
        draggable: true,
        resizable: true,
        resize_edges: ResizeEdges::BottomCorners,
        resize_handle_insets: ResizeHandleInsets::ZERO,
        chromeless: false,
        painter: None,
        drag_preview_transform: false,
        keyboard_step,
        header: None,
        header_trailing: None,
        header_fill_drag: false,
        content: content.into_any(),
        on_change: None,
    }
}

impl FloatingPane {
    /// Default geometry restored when the header is double-clicked or `Home` is
    /// pressed on a focused resize handle.
    pub fn default_rect(mut self, rect: FloatingPaneRect) -> Self {
        self.default_rect = rect;
        self
    }

    /// Enclosing viewport `(width, height)` used to clamp drags and resizes.
    pub fn viewport(mut self, viewport: impl IntoProp<(f32, f32)>) -> Self {
        let margin = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Sm);
        self.bounds = BoundsSource::Viewport {
            viewport: viewport.into_source(),
            margin,
        };
        self
    }

    /// Explicit asymmetric safe-area rectangle used to clamp drags and resizes.
    pub fn safe_area(mut self, bounds: impl IntoProp<LayoutBox>) -> Self {
        self.bounds = BoundsSource::SafeArea(bounds.into_source());
        self
    }

    pub fn min_size(mut self, width: f32, height: f32) -> Self {
        self.min_size = (width.max(1.0), height.max(1.0));
        self
    }

    pub fn max_size(mut self, width: f32, height: f32) -> Self {
        self.max_size = Some((width.max(1.0), height.max(1.0)));
        self
    }

    /// Lock proportional resizing to `width / height == ratio` when `Some`.
    pub fn aspect_ratio(mut self, ratio: Option<f32>) -> Self {
        self.aspect_ratio = ratio.filter(|r| r.is_finite() && *r > 0.0);
        self
    }

    pub fn draggable(mut self, draggable: bool) -> Self {
        self.draggable = draggable;
        self
    }

    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Choose which resize edges and corners are active when `resizable(true)`.
    pub fn resize_edges(mut self, edges: ResizeEdges) -> Self {
        self.resize_edges = edges;
        self
    }

    /// Offset resize handles inward from the shell edges `(top, right, bottom,
    /// left)` so handles align with a non-rectangular body silhouette while
    /// keeping transparent cutouts pass-through.
    pub fn resize_handle_insets(mut self, top: f32, right: f32, bottom: f32, left: f32) -> Self {
        self.resize_handle_insets = ResizeHandleInsets::new(top, right, bottom, left);
        self
    }

    /// Omit the default rectangular surface, border, shadow, resize-handle
    /// hover wash, and `overflow: hidden` clip so custom-painted silhouettes
    /// render unclipped.
    pub fn chromeless(mut self, chromeless: bool) -> Self {
        self.chromeless = chromeless;
        self
    }

    /// Attach a custom [`NodePainter`] to the pane's outer shell.
    pub fn painter(mut self, painter: impl Into<NodePainter>) -> Self {
        self.painter = Some(painter.into());
        self
    }

    /// When true, dragging moves the pane via a compositor `PaintTransform`
    /// preview and commits the clamped [`FloatingPaneRect`] once on release,
    /// avoiding per-frame layout work during drag-move.
    pub fn drag_preview_transform(mut self, enabled: bool) -> Self {
        self.drag_preview_transform = enabled;
        self
    }

    /// Logical-pixel increment applied when resizing with arrow keys on a
    /// focused resize handle (holding `Shift` applies a finer step).
    pub fn keyboard_resize_step(mut self, step: f32) -> Self {
        if step.is_finite() && step > 0.0 {
            self.keyboard_step = step;
        }
        self
    }

    pub fn header<V: IntoView>(mut self, header: V) -> Self {
        self.header = Some(header.into_any());
        self
    }

    /// Trailing header controls paired with a shrink-wrapped leading drag
    /// handle in a `PointerEventsSpec::None` split header row, leaving the
    /// transparent space between them pass-through to content behind the pane.
    pub fn header_trailing<V: IntoView>(mut self, trailing: V) -> Self {
        self.header_trailing = Some(trailing.into_any());
        self
    }

    /// Convenience setter for a split pass-through header: `drag_handle`
    /// receives drag-move and double-click reset, `trailing` stays interactive
    /// at the trailing edge, and the gap between them passes pointer events
    /// through (unless [`Self::header_fill_drag`] is enabled).
    pub fn header_parts<D: IntoView, T: IntoView>(mut self, drag_handle: D, trailing: T) -> Self {
        self.header = Some(drag_handle.into_any());
        self.header_trailing = Some(trailing.into_any());
        self
    }

    /// When `true` on a split header (`header_trailing` / `header_parts`),
    /// expand the leading drag surface across the middle gap up to the
    /// trailing controls while keeping `trailing` outside the drag surface.
    pub fn header_fill_drag(mut self, fill: bool) -> Self {
        self.header_fill_drag = fill;
        self
    }

    pub fn on_change(mut self, handler: impl FnMut(FloatingPaneRect) + Send + 'static) -> Self {
        self.on_change = Some(Arc::new(Mutex::new(Box::new(handler))));
        self
    }
}

impl IntoView for FloatingPane {
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
        let rect = self.rect;
        let default_rect = self.default_rect;
        let bounds = Arc::new(Mutex::new(self.bounds));
        let min_size = self.min_size;
        let max_size = self.max_size;
        let aspect_ratio = self.aspect_ratio;
        let on_change = self.on_change;
        let drag_preview_transform = self.drag_preview_transform;
        let drag_preview: Signal<Option<(f32, f32)>> = signal(None);

        let mut children: Vec<AnyView> = Vec::new();

        // Drag / double-click-reset header bar (when draggable or header supplied).
        if self.draggable || self.header.is_some() || self.header_trailing.is_some() {
            let split_header = self.header_trailing.is_some();
            let drag_origin: Arc<Mutex<Option<FloatingPaneRect>>> = Arc::new(Mutex::new(None));
            let drag_last: Arc<Mutex<Option<FloatingPaneRect>>> = Arc::new(Mutex::new(None));
            let last_click: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
            let double_click_window =
                nana_ui_core::MotionTokens::DEFAULT.duration(MotionRole::SidebarCollapse) * 2;
            let drag_cb = on_change.clone();
            let reset_cb = on_change.clone();
            let bounds_reset = Arc::clone(&bounds);
            let bounds_drag = Arc::clone(&bounds);

            let drag_sizing = if !split_header {
                DragSurfaceSizing::FullBar
            } else if self.header_fill_drag {
                DragSurfaceSizing::FlexFill
            } else {
                DragSurfaceSizing::ShrinkWrap
            };
            let mut handle = widget(FloatingDragSurface::new("Move floating pane", drag_sizing))
                .on(move |_: &Activate| {
                    let now = Instant::now();
                    let is_double = {
                        let mut guard = last_click.lock().unwrap();
                        let double = guard.is_some_and(|prev| {
                            now.saturating_duration_since(prev) <= double_click_window
                        });
                        *guard = if double { None } else { Some(now) };
                        double
                    };
                    if is_double {
                        let area = super::untrack(|| bounds_reset.lock().unwrap().resolve());
                        let clamped = default_rect.clamp_to_bounds(area, min_size, max_size);
                        publish_rect(rect, &reset_cb, clamped);
                    }
                });

            if self.draggable {
                handle = handle.on(move |drag: &PointerDragged| match drag.phase {
                    PointerDragPhase::Started => {
                        let start = rect.get_untracked();
                        *drag_origin.lock().unwrap() = Some(start);
                        *drag_last.lock().unwrap() = Some(start);
                        if drag_preview_transform {
                            drag_preview.set(Some((0.0, 0.0)));
                        }
                    }
                    PointerDragPhase::Moved => {
                        if let Some(start) = *drag_origin.lock().unwrap() {
                            let area = super::untrack(|| bounds_drag.lock().unwrap().resolve());
                            let next =
                                start.dragged_in_bounds(drag.dx, drag.dy, area, min_size, max_size);
                            if drag_preview_transform {
                                *drag_last.lock().unwrap() = Some(next);
                                drag_preview.set(Some((next.x - start.x, next.y - start.y)));
                            } else {
                                publish_rect(rect, &drag_cb, next);
                            }
                        }
                    }
                    PointerDragPhase::Ended => {
                        *drag_origin.lock().unwrap() = None;
                        let final_rect = drag_last.lock().unwrap().take();
                        if drag_preview_transform {
                            drag_preview.set(None);
                            if let Some(next) = final_rect {
                                publish_rect(rect, &drag_cb, next);
                            }
                        }
                    }
                    PointerDragPhase::Cancelled => {
                        *drag_last.lock().unwrap() = None;
                        if drag_preview_transform {
                            drag_preview.set(None);
                            *drag_origin.lock().unwrap() = None;
                        } else if let Some(start) = drag_origin.lock().unwrap().take() {
                            publish_rect(rect, &drag_cb, start);
                        }
                    }
                });
            }

            let handle_view = if let Some(header) = self.header {
                handle.children(header).into_any()
            } else {
                handle.into_any()
            };
            if let Some(trailing) = self.header_trailing {
                let trailing_wrap = widget(Stack::row(f32::default()).with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.flex_shrink = Some(0.0);
                    l.pointer_events = Some(PointerEventsSpec::Auto);
                }))
                .children(trailing)
                .into_any();
                let split_row = widget(
                    Stack::row(f32::default())
                        .width(LengthSpec::Fill)
                        .justify(JustifySpec::SpaceBetween)
                        .align(AlignSpec::Center)
                        .with_layout(|l| {
                            l.pointer_events = Some(PointerEventsSpec::None);
                        }),
                )
                .children((handle_view, trailing_wrap))
                .into_any();
                children.push(split_row);
            } else {
                children.push(handle_view);
            }
        }

        // Main content area.
        let chromeless = self.chromeless;
        children.push(
            widget(
                Stack::column(f32::default())
                    .width(LengthSpec::Fill)
                    .with_layout(|l| {
                        l.flex_grow = Some(1.0);
                        l.min_height = Some(LengthSpec::Px(f32::default()));
                        l.pointer_events = Some(PointerEventsSpec::Auto);
                        if !chromeless {
                            l.overflow_x = OverflowSpec::Hidden;
                            l.overflow_y = OverflowSpec::Hidden;
                        }
                    }),
            )
            .children(self.content)
            .into_any(),
        );

        // Resize handles.
        if self.resizable {
            children.extend(build_resize_handles(
                self.resize_edges,
                self.resize_handle_insets,
                !chromeless,
                rect,
                default_rect,
                bounds,
                min_size,
                max_size,
                aspect_ratio,
                self.keyboard_step,
                on_change,
            ));
        }

        let mut shell = if chromeless {
            Stack::column(f32::default()).with_layout(|l| {
                l.position = PositionSpec::Absolute;
            })
        } else {
            Stack::column(f32::default())
                .radius(RadiusTier::Md)
                .surface(SemanticColorRole::Surface)
                .border(SemanticColorRole::BorderSoft, nana_ui_core::HAIRLINE)
                .with_layout(|l| {
                    l.position = PositionSpec::Absolute;
                    l.overflow_x = OverflowSpec::Hidden;
                    l.overflow_y = OverflowSpec::Hidden;
                    l.paint.elevation = Some(ElevationRole::Overlay);
                })
        };
        if let Some(painter) = self.painter {
            shell.node_style_mut().painter = Some(painter);
        }
        let initial = rect.get_untracked();
        FloatingPaneRectWrite::write(&mut shell, initial);

        let mut shell_el = widget(shell)
            .prop::<FloatingPaneRect, FloatingPaneRectWrite>(move || rect.get())
            .children(children);
        if drag_preview_transform {
            shell_el = shell_el
                .prop::<Option<(f32, f32)>, FloatingDragPreviewWrite>(move || drag_preview.get());
        }
        shell_el.build(vb);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::text;
    use crate::{AppContext, DocumentId, LayoutViewport};
    use nana_ui_input::{InputModifiers, KeyInput};

    #[test]
    fn floating_pane_drag_and_dual_corner_proportional_resize_clamp_to_viewport() {
        let vp = (800.0, 600.0);
        let min = (120.0, 90.0);
        let start = FloatingPaneRect::new(100.0, 80.0, 200.0, 100.0);

        // Dragging past left/top edge clamps to margin.
        let dragged = start.dragged(-500.0, -500.0, vp, min, 8.0);
        assert_eq!(dragged.x, 8.0);
        assert_eq!(dragged.y, 8.0);
        assert_eq!((dragged.width, dragged.height), (200.0, 100.0));

        // Proportional resize from bottom-right keeps 2:1 aspect ratio.
        let br = start.resized_corner(
            ResizeCorner::BottomRight,
            100.0,
            10.0,
            Some(2.0),
            vp,
            min,
            8.0,
        );
        assert_eq!(br.x, 100.0);
        assert!((br.width - 300.0).abs() < 0.01);
        assert!((br.height - 150.0).abs() < 0.01);

        // Proportional resize from bottom-left anchors right edge (300.0) and keeps 2:1 ratio.
        let bl = start.resized_corner(
            ResizeCorner::BottomLeft,
            -60.0,
            0.0,
            Some(2.0),
            vp,
            min,
            8.0,
        );
        assert!((bl.x + bl.width - 300.0).abs() < 0.01);
        assert!((bl.width - 260.0).abs() < 0.01);
        assert!((bl.height - 130.0).abs() < 0.01);
    }

    #[test]
    fn eight_way_resize_respects_asymmetric_safe_area_and_max_size() {
        let safe = LayoutBox {
            x: 16.0,
            y: 48.0,
            width: 760.0,
            height: 500.0,
        };
        let min = (160.0, 120.0);
        let max = Some((480.0, 360.0));
        let start = FloatingPaneRect::new(200.0, 160.0, 240.0, 180.0);

        // North edge anchors bottom (340.0) and clamps to safe.y (48.0).
        let north = start.resized_edge(WindowResizeEdge::North, 0.0, -200.0, None, safe, min, max);
        assert_eq!(north.y, 48.0);
        assert_eq!(north.y + north.height, 340.0);
        assert_eq!(north.width, 240.0);

        // West edge anchors right (440.0) and clamps width to max_size.0 (480 -> limited by 440-16=424).
        let west = start.resized_edge(WindowResizeEdge::West, -300.0, 0.0, None, safe, min, max);
        assert_eq!(west.x, 16.0);
        assert_eq!(west.x + west.width, 440.0);

        // NorthEast corner anchors bottom-left (200, 340) and clamps to max_size.
        let ne = start.resized_edge(
            WindowResizeEdge::NorthEast,
            400.0,
            -300.0,
            None,
            safe,
            min,
            max,
        );
        assert_eq!(ne.x, 200.0);
        assert_eq!(ne.width, 480.0);
        assert_eq!(ne.y + ne.height, 340.0);
        assert_eq!(ne.y, 48.0);

        // SouthEast respects max_size on both axes.
        let se = start.resized_edge(
            WindowResizeEdge::SouthEast,
            400.0,
            400.0,
            None,
            safe,
            min,
            max,
        );
        assert_eq!((se.x, se.y), (200.0, 160.0));
        assert_eq!((se.width, se.height), (480.0, 360.0));
    }

    #[test]
    fn floating_pane_all_edges_mounts_diagonal_cursors_and_supports_keyboard_resize() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let rect = signal(FloatingPaneRect::new(120.0, 100.0, 300.0, 220.0));
        let default_rect = rect.get_untracked();
        let safe = LayoutBox {
            x: 12.0,
            y: 40.0,
            width: 900.0,
            height: 600.0,
        };
        let view = cx
            .mount_view_root(document, move || {
                floating_pane(rect, text("Body"))
                    .default_rect(default_rect)
                    .safe_area(safe)
                    .min_size(180.0, 140.0)
                    .max_size(640.0, 480.0)
                    .resize_edges(ResizeEdges::All)
                    .chromeless(true)
                    .drag_preview_transform(true)
                    .into_any()
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document, LayoutViewport::new(960.0, 720.0))
            .unwrap();

        let shell_id = view.roots()[0];
        let shell_children = cx.world().node(shell_id).unwrap().children.clone();
        // Header + content + 8 resize handles.
        assert_eq!(shell_children.len(), 10);

        // Chromeless shell has no clipping overflow and no default border/background.
        let shell_style = cx.world().node_style(shell_id).unwrap();
        assert_eq!(shell_style.background, None);
        assert_eq!(shell_style.layout.overflow_x, OverflowSpec::Visible);

        // Verify diagonal and axial resize cursors are projected on handles.
        let cursors: Vec<Option<CursorSpec>> = shell_children[2..]
            .iter()
            .map(|&id| cx.world().node_style(id).unwrap().layout.cursor.clone())
            .collect();
        assert!(cursors.contains(&Some(CursorSpec::NsResize)));
        assert!(cursors.contains(&Some(CursorSpec::EwResize)));
        assert!(cursors.contains(&Some(CursorSpec::NwseResize)));
        assert!(cursors.contains(&Some(CursorSpec::NeswResize)));

        // Focus the SouthEast handle (last handle) and resize via keyboard arrows + Shift + Home.
        let se_handle = *shell_children.last().unwrap();
        assert!(cx.world().interaction(se_handle).unwrap().focusable);
        cx.focus_node(document, se_handle).unwrap();

        let right = KeyInput::named(
            "ArrowRight",
            "ArrowRight",
            KeyState::Pressed,
            InputModifiers::default(),
        );
        assert!(cx.dispatch_focused_key(document, &right));
        assert_eq!(rect.get_untracked().width, 316.0);

        let mut shift = InputModifiers::default();
        shift.shift = true;
        let down_fine = KeyInput::named("ArrowDown", "ArrowDown", KeyState::Pressed, shift);
        assert!(cx.dispatch_focused_key(document, &down_fine));
        assert_eq!(rect.get_untracked().height, 224.0);

        let home = KeyInput::named("Home", "Home", KeyState::Pressed, InputModifiers::default());
        assert!(cx.dispatch_focused_key(document, &home));
        assert_eq!(rect.get_untracked(), default_rect);
    }

    #[test]
    fn chromeless_split_header_and_inset_handles_pass_through_cutout_without_hover_wash() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let rect = signal(FloatingPaneRect::new(100.0, 80.0, 320.0, 240.0));
        let stage_ref = node_ref();
        let tab_ref = node_ref();
        let trailing_ref = node_ref();
        let s_ref = stage_ref;
        let t_ref = tab_ref;
        let r_ref = trailing_ref;

        let view = cx
            .mount_view_root(document, move || {
                let stage = widget(Stack::fill_column(0.0).hittable()).node_ref(s_ref);
                let drag_tab = widget(Stack::row(0.0).with_layout(|l| {
                    l.width = Some(LengthSpec::Px(90.0));
                    l.height = Some(LengthSpec::Px(28.0));
                }))
                .node_ref(t_ref);
                let trailing_btn = widget(Stack::row(0.0).hittable().with_layout(|l| {
                    l.width = Some(LengthSpec::Px(32.0));
                    l.height = Some(LengthSpec::Px(24.0));
                }))
                .node_ref(r_ref);
                let pane = floating_pane(rect, text("Body"))
                    .viewport((800.0, 600.0))
                    .resize_edges(ResizeEdges::All)
                    .resize_handle_insets(28.0, 0.0, 0.0, 0.0)
                    .chromeless(true)
                    .header_parts(drag_tab, trailing_btn);
                widget(Stack::fill_column(0.0))
                    .children((stage, pane))
                    .into_any()
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document, LayoutViewport::new(800.0, 600.0))
            .unwrap();
        cx.rebuild_hit_test(document);

        let stage_id = stage_ref.get_untracked().unwrap();
        let trailing_id = trailing_ref.get_untracked().unwrap();
        let root_children = cx.world().node(view.roots()[0]).unwrap().children.clone();
        let pane_shell = root_children[1];
        let pane_children = cx.world().node(pane_shell).unwrap().children.clone();
        // Split header + content + 8 resize handles.
        assert_eq!(pane_children.len(), 10);

        // 1. Chromeless resize handles have no hover background wash.
        for &handle_id in &pane_children[2..] {
            let style = cx.world().node_style(handle_id).unwrap();
            assert_eq!(style.interaction.hovered.background, None);
        }

        // 2. Leading drag tab is hittable (hits FloatingDragSurface).
        let split_header = pane_children[0];
        let drag_surface = cx.world().node(split_header).unwrap().children[0];
        assert_eq!(cx.pointer_target(document, 130.0, 94.0), Some(drag_surface));

        // 3. Empty middle gap between leading drag tab (x=100..190) and trailing control (x=388..420)
        //    AND above the inset North resize strip (y=80..108) passes straight through to stage!
        assert_eq!(cx.pointer_target(document, 280.0, 82.0), Some(stage_id));
        assert_eq!(cx.pointer_target(document, 280.0, 94.0), Some(stage_id));

        // 4. Trailing shoulder control stays interactive.
        assert_eq!(cx.pointer_target(document, 404.0, 94.0), Some(trailing_id));

        // 5. Inset North resize strip sits at y = 80 + 28 = 108..114 and intercepts there.
        let north_handle = pane_children[2];
        assert_eq!(
            cx.pointer_target(document, 260.0, 110.0),
            Some(north_handle)
        );
    }

    #[test]
    fn header_fill_drag_routes_middle_gap_to_drag_surface_while_keeping_trailing_outside() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let rect = signal(FloatingPaneRect::new(100.0, 80.0, 320.0, 240.0));
        let stage_ref = node_ref();
        let trailing_ref = node_ref();
        let s_ref = stage_ref;
        let r_ref = trailing_ref;

        let view = cx
            .mount_view_root(document, move || {
                let stage = widget(Stack::fill_column(0.0).hittable()).node_ref(s_ref);
                let drag_tab = widget(Stack::row(0.0).with_layout(|l| {
                    l.width = Some(LengthSpec::Px(90.0));
                    l.height = Some(LengthSpec::Px(28.0));
                }));
                let trailing_btn = widget(Stack::row(0.0).hittable().with_layout(|l| {
                    l.width = Some(LengthSpec::Px(32.0));
                    l.height = Some(LengthSpec::Px(24.0));
                }))
                .node_ref(r_ref);
                let pane = floating_pane(rect, text("Body"))
                    .viewport((800.0, 600.0))
                    .resize_edges(ResizeEdges::All)
                    .resize_handle_insets(28.0, 0.0, 0.0, 0.0)
                    .chromeless(true)
                    .header_parts(drag_tab, trailing_btn)
                    .header_fill_drag(true);
                widget(Stack::fill_column(0.0))
                    .children((stage, pane))
                    .into_any()
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document, LayoutViewport::new(800.0, 600.0))
            .unwrap();
        cx.rebuild_hit_test(document);

        let trailing_id = trailing_ref.get_untracked().unwrap();
        let root_children = cx.world().node(view.roots()[0]).unwrap().children.clone();
        let pane_shell = root_children[1];
        let split_header = cx.world().node(pane_shell).unwrap().children[0];
        let split_children = cx.world().node(split_header).unwrap().children.clone();
        let drag_surface = split_children[0];
        let trailing_wrap = split_children[1];

        // Leading tab and middle gap (x=100..388) both hit FloatingDragSurface.
        assert_eq!(cx.pointer_target(document, 130.0, 94.0), Some(drag_surface));
        assert_eq!(cx.pointer_target(document, 280.0, 94.0), Some(drag_surface));

        // Trailing button stays independently hittable and lives outside FloatingDragSurface.
        assert_eq!(cx.pointer_target(document, 404.0, 94.0), Some(trailing_id));
        assert_ne!(drag_surface, trailing_wrap);
        assert_eq!(cx.world().parent_id(trailing_id), Some(trailing_wrap));
    }

    #[test]
    fn floating_pane_under_pointer_events_none_layer_drags_and_resizes_all_edges() {
        use crate::HeadlessInput;
        use nana_ui_input::PointerPhase;

        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let initial = FloatingPaneRect::new(400.0, 200.0, 340.0, 280.0);
        let rect = signal(initial);
        let stage_ref = node_ref();
        let s_ref = stage_ref;

        let view = cx
            .mount_view_root(document, move || {
                let stage = widget(Stack::fill_column(0.0).hittable()).node_ref(s_ref);
                let drag_tab = widget(Stack::row(0.0).with_layout(|l| {
                    l.width = Some(LengthSpec::Px(110.0));
                    l.height = Some(LengthSpec::Px(30.0));
                }));
                let trailing_btn = widget(Stack::row(0.0).hittable().with_layout(|l| {
                    l.width = Some(LengthSpec::Px(32.0));
                    l.height = Some(LengthSpec::Px(24.0));
                }));
                let pane = floating_pane(rect, text("Body"))
                    .default_rect(initial)
                    .viewport((1280.0, 800.0))
                    .min_size(220.0, 180.0)
                    .max_size(900.0, 640.0)
                    .resize_edges(ResizeEdges::All)
                    .resize_handle_insets(30.0, 0.0, 0.0, 0.0)
                    .chromeless(true)
                    .drag_preview_transform(true)
                    .header_parts(drag_tab, trailing_btn)
                    .header_fill_drag(true);
                let host_layer = widget(Stack::column(0.0).with_layout(|l| {
                    l.set_absolute_fill();
                    l.pointer_events = Some(PointerEventsSpec::None);
                }))
                .children(pane);
                widget(Stack::fill_column(0.0))
                    .children((stage, host_layer))
                    .into_any()
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document, LayoutViewport::new(1280.0, 800.0))
            .unwrap();
        cx.rebuild_hit_test(document);

        let stage_id = stage_ref.get_untracked().unwrap();
        let root_children = cx.world().node(view.roots()[0]).unwrap().children.clone();
        let host_layer_id = root_children[1];
        let pane_shell = cx.world().node(host_layer_id).unwrap().children[0];
        let pane_children = cx.world().node(pane_shell).unwrap().children.clone();
        assert_eq!(pane_children.len(), 10);

        // Verify all 8 resize handles are hittable under the `PointerEventsSpec::None` wrapper layer.
        let r = rect.get_untracked();
        let probes = [
            ("N", r.x + r.width * 0.5, r.y + 32.0),
            ("S", r.x + r.width * 0.5, r.y + r.height - 2.0),
            ("W", r.x + 2.0, r.y + r.height * 0.5),
            ("E", r.x + r.width - 2.0, r.y + r.height * 0.5),
            ("NW", r.x + 4.0, r.y + 34.0),
            ("NE", r.x + r.width - 4.0, r.y + 34.0),
            ("SW", r.x + 4.0, r.y + r.height - 4.0),
            ("SE", r.x + r.width - 4.0, r.y + r.height - 4.0),
        ];
        for (name, px, py) in probes {
            let hit = cx.pointer_target(document, px, py);
            assert!(
                hit.is_some() && hit != Some(stage_id),
                "resize handle {name} at ({px},{py}) must be hittable under None layer (hit={hit:?})"
            );
        }

        let mut input = HeadlessInput::bind(&mut cx, document);

        // 1. Real drag-move via middle header gap.
        let drag_x = r.x + 150.0;
        let drag_y = r.y + 15.0;
        input
            .pointer(&mut cx, PointerPhase::Down, drag_x, drag_y)
            .unwrap();
        input
            .pointer(&mut cx, PointerPhase::Move, drag_x - 80.0, drag_y - 40.0)
            .unwrap();
        input
            .pointer(&mut cx, PointerPhase::Up, drag_x - 80.0, drag_y - 40.0)
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document, LayoutViewport::new(1280.0, 800.0))
            .unwrap();
        cx.rebuild_hit_test(document);
        let moved = rect.get_untracked();
        assert!((moved.x - 320.0).abs() < 0.5, "moved={moved:?}");
        assert!((moved.y - 160.0).abs() < 0.5, "moved={moved:?}");

        // Helper for dragging a point `(x0, y0)` by `(dx, dy)` using real `HeadlessInput`.
        let mut drag_edge = |x0: f32, y0: f32, dx: f32, dy: f32| {
            input.pointer(&mut cx, PointerPhase::Down, x0, y0).unwrap();
            input
                .pointer(&mut cx, PointerPhase::Move, x0 + dx * 0.5, y0 + dy * 0.5)
                .unwrap();
            input
                .pointer(&mut cx, PointerPhase::Move, x0 + dx, y0 + dy)
                .unwrap();
            input
                .pointer(&mut cx, PointerPhase::Up, x0 + dx, y0 + dy)
                .unwrap();
            cx.flush_reactive().unwrap();
            cx.layout_document(document, LayoutViewport::new(1280.0, 800.0))
                .unwrap();
            cx.rebuild_hit_test(document);
            rect.get_untracked()
        };

        // 2. Real West resize drag.
        let r_w = drag_edge(moved.x + 2.0, moved.y + moved.height * 0.5, -60.0, 0.0);
        assert!((r_w.width - 400.0).abs() < 0.5, "west resize={r_w:?}");
        assert!((r_w.x - 260.0).abs() < 0.5, "west resize={r_w:?}");

        // 3. Real East resize drag.
        let r_e = drag_edge(r_w.x + r_w.width - 2.0, r_w.y + r_w.height * 0.5, 50.0, 0.0);
        assert!((r_e.width - 450.0).abs() < 0.5, "east resize={r_e:?}");

        // 4. Real North resize drag (at top inset = 30.0).
        let r_n = drag_edge(r_e.x + r_e.width * 0.5, r_e.y + 32.0, 0.0, -30.0);
        assert!((r_n.height - 310.0).abs() < 0.5, "north resize={r_n:?}");
        assert!((r_n.y - 130.0).abs() < 0.5, "north resize={r_n:?}");

        // 5. Real South + SouthEast resize drags.
        let r_s = drag_edge(r_n.x + r_n.width * 0.5, r_n.y + r_n.height - 2.0, 0.0, 40.0);
        assert!((r_s.height - 350.0).abs() < 0.5, "south resize={r_s:?}");

        let r_se = drag_edge(r_s.x + r_s.width - 4.0, r_s.y + r_s.height - 4.0, 30.0, 20.0);
        assert!((r_se.width - 480.0).abs() < 0.5, "se resize={r_se:?}");
        assert!((r_se.height - 370.0).abs() < 0.5, "se resize={r_se:?}");
    }
}
