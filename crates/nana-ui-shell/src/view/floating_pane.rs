//! Draggable, viewport-clamped, resizable floating panel with double-click
//! reset, accessible keyboard resize, and optional compositor-transform drag
//! preview ([`FloatingPane`], [`FloatingResizeHandles`]).

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use nana_ui_core::{
    AlignSpec, CursorSpec, ElevationRole, JustifySpec, LengthSpec, MotionRole, OverflowSpec,
    PaintTransform, PointerEventsSpec, PositionSpec, RadiusTier, SemanticColorRole, SpacingStep,
    WindowResizeEdge,
};
use nana_ui_input::KeyState;
use nana_ui_platform::HorizontalEdge;

use nana_ui_runtime::__framework::hooks::TypeBehavior;
use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::view::{
    AnyView, Computed, Const, FieldWrite, IntoProp, IntoView, NodeBindings, NodeRef, PropSource,
    Signal, StyledComponent, ViewBuilder, node_ref, on_mount, signal, untrack, widget,
};
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, Activate, ComponentView, Entity, FlexDirection,
    InteractionState, LayoutBox, MutationQueue, NodeKind, NodePainter, NodeStyle, PaintColor,
    PaintContext, PaintPath, Painter, PointerDragPhase, PointerDragged, SizeChanged, StableNodeId,
    Stack, StrokeStyle, UiWorld,
};

/// Default proximity threshold (in logical pixels) for magnetic snapping.
pub const DEFAULT_SNAP_THRESHOLD: f32 = 10.0;
/// Default spacing gap (in logical pixels) snapped between sibling envelopes.
pub const DEFAULT_SNAP_GAP: f32 = 12.0;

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

/// Where a floating pane's resize handles sit inside its shell, in logical
/// pixels inward from the shell's bounds.
///
/// Each edge strip has its own inset from its side, and each corner grip
/// its own offset from its corner; an edge runs between the grips at its
/// two ends. By default a corner sits where its two edges' insets meet, so
/// the handles trace an inset rectangle. Placing corners apart lets the
/// handles follow any chromeless silhouette (for example a body whose top
/// edge starts below a raised tab while the tab's own corner stays a grip),
/// with transparent cutouts left pass-through.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ResizeHandleInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
    /// Each corner grip's `[horizontal, vertical]` offset from its own
    /// corner of the shell (northwest, northeast, southwest, southeast);
    /// `None` puts it where the two adjoining edges' insets meet.
    pub corners: [Option<[f32; 2]>; 4],
}

impl ResizeHandleInsets {
    pub const ZERO: Self = Self {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
        corners: [None; 4],
    };

    pub fn new(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self {
            top: clamp_inset(top),
            right: clamp_inset(right),
            bottom: clamp_inset(bottom),
            left: clamp_inset(left),
            corners: [None; 4],
        }
    }

    /// Places the grip of `corner` (a diagonal [`WindowResizeEdge`]) at
    /// `horizontal`, `vertical` inward from that corner of the shell. The two
    /// edges meeting there then start at that grip. Other edges are ignored.
    pub fn with_corner(mut self, corner: WindowResizeEdge, horizontal: f32, vertical: f32) -> Self {
        if let Some(slot) = corner_slot(corner) {
            self.corners[slot] = Some([clamp_inset(horizontal), clamp_inset(vertical)]);
        }
        self
    }

    /// The `[horizontal, vertical]` offset of `corner`'s grip from its
    /// corner of the shell.
    pub fn corner(&self, corner: WindowResizeEdge) -> [f32; 2] {
        let fallback = match corner {
            WindowResizeEdge::NorthWest => [self.left, self.top],
            WindowResizeEdge::NorthEast => [self.right, self.top],
            WindowResizeEdge::SouthWest => [self.left, self.bottom],
            WindowResizeEdge::SouthEast => [self.right, self.bottom],
            _ => return [0.0; 2],
        };
        corner_slot(corner)
            .and_then(|slot| self.corners[slot])
            .unwrap_or(fallback)
    }
}

fn corner_slot(corner: WindowResizeEdge) -> Option<usize> {
    match corner {
        WindowResizeEdge::NorthWest => Some(0),
        WindowResizeEdge::NorthEast => Some(1),
        WindowResizeEdge::SouthWest => Some(2),
        WindowResizeEdge::SouthEast => Some(3),
        _ => None,
    }
}

fn clamp_inset(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

/// Outer margins (in logical pixels) around a [`FloatingPaneRect`] representing
/// exterior attached chrome (for example a floating side capsule) included in
/// safe-area clamping, sibling snap alignment, and guide lines.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EnvelopeInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl EnvelopeInsets {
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

    pub const fn expand_rect(self, rect: FloatingPaneRect) -> FloatingPaneRect {
        FloatingPaneRect {
            x: rect.x - self.left,
            y: rect.y - self.top,
            width: rect.width + self.left + self.right,
            height: rect.height + self.top + self.bottom,
        }
    }

    pub fn shrink_envelope(self, envelope: FloatingPaneRect) -> FloatingPaneRect {
        FloatingPaneRect {
            x: envelope.x + self.left,
            y: envelope.y + self.top,
            width: (envelope.width - self.left - self.right).max(1.0),
            height: (envelope.height - self.top - self.bottom).max(1.0),
        }
    }
}

/// Axis of an active 1px alignment guide line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SnapAxis {
    Vertical,
    Horizontal,
}

/// What kind of alignment produced a [`SnapGuide`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SnapKind {
    SafeAreaEdge,
    FlushAlignment,
    GapSpacing,
}

/// Active 1px alignment guide emitted while dragging or resizing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapGuide {
    pub axis: SnapAxis,
    /// X coordinate for [`SnapAxis::Vertical`], Y coordinate for [`SnapAxis::Horizontal`].
    pub position: f32,
    /// Span start along the orthogonal axis (`y0` for vertical, `x0` for horizontal).
    pub start: f32,
    /// Span end along the orthogonal axis (`y1` for vertical, `x1` for horizontal).
    pub end: f32,
    pub kind: SnapKind,
}

/// Result of clamping and snapping a pane's composite envelope.
#[derive(Debug, Clone, PartialEq)]
pub struct SnapResult {
    pub rect: FloatingPaneRect,
    pub envelope: FloatingPaneRect,
    pub guides: Vec<SnapGuide>,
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

/// Clamp `rect` into `bounds` while keeping `insets.expand_rect(rect)` inside
/// `bounds` whenever space permits, returning `(clamped_rect, composite_envelope)`.
pub fn clamp_rect_with_envelope(
    rect: FloatingPaneRect,
    bounds: LayoutBox,
    min_size: (f32, f32),
    max_size: Option<(f32, f32)>,
    insets: EnvelopeInsets,
) -> (FloatingPaneRect, FloatingPaneRect) {
    let min_w = min_size.0.max(1.0);
    let min_h = min_size.1.max(1.0);
    let bounds_inner_w = (bounds.width - insets.left - insets.right).max(min_w);
    let bounds_inner_h = (bounds.height - insets.top - insets.bottom).max(min_h);
    let max_w = max_size
        .map(|(w, _)| w.max(min_w).min(bounds_inner_w))
        .unwrap_or(bounds_inner_w);
    let max_h = max_size
        .map(|(_, h)| h.max(min_h).min(bounds_inner_h))
        .unwrap_or(bounds_inner_h);
    let width = rect.width.clamp(min_w, max_w);
    let height = rect.height.clamp(min_h, max_h);
    let sized = FloatingPaneRect::new(rect.x, rect.y, width, height);
    let env = insets.expand_rect(sized);
    let max_env_x = (bounds.x + bounds.width - env.width).max(bounds.x);
    let max_env_y = (bounds.y + bounds.height - env.height).max(bounds.y);
    let clamped_env = FloatingPaneRect::new(
        env.x.clamp(bounds.x, max_env_x),
        env.y.clamp(bounds.y, max_env_y),
        env.width,
        env.height,
    );
    let clamped_rect = FloatingPaneRect::new(
        clamped_env.x + insets.left,
        clamped_env.y + insets.top,
        width,
        height,
    );
    (clamped_rect, clamped_env)
}

/// Resizes `rect` to `target_width` while keeping the horizontal edge nearer to
/// `bounds` anchored (expanding inward toward the center), then clamps the
/// envelope into `bounds`.
pub fn resize_anchored_to_nearest_edge(
    rect: FloatingPaneRect,
    target_width: f32,
    bounds: LayoutBox,
    min_size: (f32, f32),
    max_size: Option<(f32, f32)>,
    insets: EnvelopeInsets,
) -> FloatingPaneRect {
    resize_keeping_edge(rect, target_width, bounds, None, min_size, max_size, insets).0
}

/// Resizes `rect` to `target_width` keeping edge `keep`, else the one nearer
/// `bounds`' side so it grows toward the center
/// ([`HorizontalEdge::toward_middle`]), then clamps the envelope into
/// `bounds`. Gives back the edge kept: passed back as `keep`, the old width
/// returns where it was even when growing took the pane across the center.
pub fn resize_keeping_edge(
    rect: FloatingPaneRect,
    target_width: f32,
    bounds: LayoutBox,
    keep: Option<HorizontalEdge>,
    min_size: (f32, f32),
    max_size: Option<(f32, f32)>,
    insets: EnvelopeInsets,
) -> (FloatingPaneRect, HorizontalEdge) {
    let min_w = min_size.0.max(f32::default());
    let max_w = max_size.map_or(bounds.width, |(w, _)| w.max(min_w));
    let next_width = target_width.clamp(min_w, max_w.max(min_w));
    let kept = keep.unwrap_or_else(|| {
        HorizontalEdge::toward_middle(
            f64::from(rect.x),
            f64::from(rect.width),
            (f64::from(bounds.x), f64::from(bounds.width)),
        )
    });
    let next_x = match kept {
        HorizontalEdge::Left => rect.x,
        HorizontalEdge::Right => rect.x + rect.width - next_width,
    };
    let resized = clamp_rect_with_envelope(
        FloatingPaneRect::new(next_x, rect.y, next_width, rect.height),
        bounds,
        min_size,
        max_size,
        insets,
    )
    .0;
    (resized, kept)
}

/// Generic z-order, pin, eviction, and minimized-order stack for a set of
/// floating panes identified by `K`.
///
/// Product policy (such as tear-off whitelists or default caps) remains in the
/// caller; [`FloatingPaneStack`] tracks deterministic bottom-to-top `z_order`,
/// oldest-unpinned eviction when `max_open` is configured, and `minimized_order`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FloatingPaneStack<K: Ord + Clone> {
    z_order: Vec<K>,
    minimized_order: Vec<K>,
    pinned: BTreeSet<K>,
    max_open: Option<usize>,
}

impl<K: Ord + Clone> Default for FloatingPaneStack<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Ord + Clone> FloatingPaneStack<K> {
    /// Creates an unbounded floating-pane stack.
    pub fn new() -> Self {
        Self {
            z_order: Vec::new(),
            minimized_order: Vec::new(),
            pinned: BTreeSet::new(),
            max_open: None,
        }
    }

    /// Creates a stack that evicts oldest unpinned panes once open count
    /// exceeds `max_open`.
    pub fn with_max_open(max_open: Option<usize>) -> Self {
        Self {
            max_open,
            ..Self::new()
        }
    }

    /// Configured open-pane cap, if any.
    pub fn max_open(&self) -> Option<usize> {
        self.max_open
    }

    /// Updates `max_open` and returns any panes evicted (oldest unpinned first).
    pub fn set_max_open(&mut self, max_open: Option<usize>) -> Vec<K> {
        self.max_open = max_open;
        self.enforce_limit_preserving(None)
    }

    /// Opens `key` (or brings it to front if already open), removes it from
    /// `minimized_order`, and evicts oldest unpinned siblings beyond `max_open`.
    /// Returns evicted keys in eviction order.
    pub fn open(&mut self, key: K) -> Vec<K> {
        self.minimized_order.retain(|existing| existing != &key);
        self.z_order.retain(|existing| existing != &key);
        self.z_order.push(key.clone());
        self.enforce_limit_preserving(Some(&key))
    }

    /// Closes `key` from both open and minimized lists. Returns `true` if present.
    pub fn close(&mut self, key: &K) -> bool {
        let before_z = self.z_order.len();
        let before_min = self.minimized_order.len();
        self.z_order.retain(|existing| existing != key);
        self.minimized_order.retain(|existing| existing != key);
        self.z_order.len() != before_z || self.minimized_order.len() != before_min
    }

    /// Moves an already-open `key` to the front (top of `z_order`).
    pub fn bring_to_front(&mut self, key: &K) -> bool {
        let Some(pos) = self.z_order.iter().position(|existing| existing == key) else {
            return false;
        };
        if pos + 1 != self.z_order.len() {
            let item = self.z_order.remove(pos);
            self.z_order.push(item);
        }
        true
    }

    /// Moves `key` out of `z_order` into `minimized_order`. Returns `true` if
    /// `key` was not already in `minimized_order`.
    pub fn minimize(&mut self, key: K) -> bool {
        self.z_order.retain(|existing| existing != &key);
        if self.minimized_order.contains(&key) {
            return false;
        }
        self.minimized_order.push(key);
        true
    }

    /// Restores a minimized `key` back into `z_order`, returning `Some(evicted)`
    /// or `None` if `key` was not minimized.
    pub fn restore_minimized(&mut self, key: &K) -> Option<Vec<K>> {
        if !self.minimized_order.contains(key) {
            return None;
        }
        Some(self.open(key.clone()))
    }

    /// Marks `key` pinned or unpinned (pinned panes are skipped by automatic eviction).
    pub fn set_pinned(&mut self, key: K, pinned: bool) {
        if pinned {
            self.pinned.insert(key);
        } else {
            self.pinned.remove(&key);
        }
    }

    /// Toggles pin state for `key` and returns the new pin state.
    pub fn toggle_pin(&mut self, key: K) -> bool {
        if self.pinned.contains(&key) {
            self.pinned.remove(&key);
            false
        } else {
            self.pinned.insert(key);
            true
        }
    }

    /// Whether `key` is pinned.
    pub fn is_pinned(&self, key: &K) -> bool {
        self.pinned.contains(key)
    }

    /// Whether `key` is currently open in `z_order`.
    pub fn is_open(&self, key: &K) -> bool {
        self.z_order.contains(key)
    }

    /// Whether `key` is currently minimized.
    pub fn is_minimized(&self, key: &K) -> bool {
        self.minimized_order.contains(key)
    }

    /// Front-most (top) open pane.
    pub fn topmost(&self) -> Option<&K> {
        self.z_order.last()
    }

    /// Front-most open pane that is not pinned.
    pub fn topmost_unpinned(&self) -> Option<&K> {
        self.z_order
            .iter()
            .rev()
            .find(|key| !self.pinned.contains(*key))
    }

    /// Open panes ordered bottom-to-top.
    pub fn z_order(&self) -> &[K] {
        &self.z_order
    }

    /// Minimized panes in minimize order.
    pub fn minimized_order(&self) -> &[K] {
        &self.minimized_order
    }

    /// Computes a concrete `z_index` for `key` if open: `base + index * stride`.
    pub fn z_index_for(&self, key: &K, base: i32, stride: i32) -> Option<i32> {
        self.z_order
            .iter()
            .position(|existing| existing == key)
            .map(|idx| base.saturating_add((idx as i32).saturating_mul(stride)))
    }

    fn enforce_limit_preserving(&mut self, keep: Option<&K>) -> Vec<K> {
        let mut evicted = Vec::new();
        let Some(limit) = self.max_open else {
            return evicted;
        };
        while self.z_order.len() > limit {
            let victim = self
                .z_order
                .iter()
                .position(|k| keep != Some(k) && !self.pinned.contains(k));
            let Some(idx) = victim else {
                break;
            };
            evicted.push(self.z_order.remove(idx));
        }
        evicted
    }
}

/// Generic remembered geometry state for one floating pane (dragged position,
/// resized size, and saved pre-edit width when temporarily widened for inline
/// editing).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FloatingPaneGeometryMemory {
    pub rect: Option<FloatingPaneRect>,
    pub remembered_size: Option<(f32, f32)>,
    pub user_positioned: bool,
    pub pre_edit_width: Option<f32>,
    /// The edge [`Self::enter_edit_width`] kept, which
    /// [`Self::exit_edit_width`] keeps too.
    pub edit_kept_edge: Option<HorizontalEdge>,
    /// Where [`Self::enter_edit_width`] found the pane across the stage and
    /// where it put it: widening is held inside the bounds, so the kept edge
    /// alone does not tell where the pane stood.
    pub edit_moved: Option<EditMove>,
}

/// A pane's `x` before it was widened, and its rect after.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditMove {
    pub from: f32,
    pub to: FloatingPaneRect,
}

impl FloatingPaneGeometryMemory {
    /// Records an interactive drag result (marks `user_positioned = true`).
    pub fn record_drag(&mut self, rect: FloatingPaneRect) {
        self.rect = Some(rect);
        self.remembered_size = Some((rect.width, rect.height));
        self.user_positioned = true;
    }

    /// Records an interactive resize result without changing `user_positioned`.
    pub fn record_resize(&mut self, rect: FloatingPaneRect) {
        self.rect = Some(rect);
        self.remembered_size = Some((rect.width, rect.height));
    }

    /// Temporarily widens `current` to at least `edit_width`, keeping the edge
    /// nearer `bounds`' side, saving its pre-edit width and that edge on first
    /// entry so [`Self::exit_edit_width`] can restore it.
    pub fn enter_edit_width(
        &mut self,
        current: FloatingPaneRect,
        edit_width: f32,
        bounds: LayoutBox,
        min_size: (f32, f32),
        max_size: Option<(f32, f32)>,
        insets: EnvelopeInsets,
    ) -> FloatingPaneRect {
        if self.pre_edit_width.is_none() {
            self.pre_edit_width = Some(current.width);
            self.edit_moved = None;
        }
        let from = self.unmoved_from().unwrap_or(current.x);
        let target = current.width.max(edit_width);
        let (next, kept) = resize_keeping_edge(
            current,
            target,
            bounds,
            self.edit_kept_edge,
            min_size,
            max_size,
            insets,
        );
        self.edit_kept_edge = Some(kept);
        self.edit_moved = Some(EditMove { from, to: next });
        self.rect = Some(next);
        next
    }

    /// Where the pane stood across the stage before it was widened, while it
    /// still stands where widening put it.
    fn unmoved_from(&self) -> Option<f32> {
        let (moved, rect) = self.edit_moved.zip(self.rect)?;
        let same = |of: fn(FloatingPaneRect) -> f32| (of(rect) - of(moved.to)).abs() <= 0.5;
        (same(|it| it.x) && same(|it| it.y) && same(|it| it.width)).then_some(moved.from)
    }

    /// `current` as narrow as it was before [`Self::enter_edit_width`], never
    /// wider than it is: where it stood then, or, moved or resized since, along
    /// the edge that was kept. `None` when it is not widened.
    pub fn before_edit(&self, current: FloatingPaneRect) -> Option<FloatingPaneRect> {
        let before = self.pre_edit_width?;
        let width = before.min(current.width);
        let x = match (self.unmoved_from(), self.edit_kept_edge) {
            (Some(x), _) if width == before => x,
            (_, Some(HorizontalEdge::Right)) => current.x + current.width - width,
            _ => current.x,
        };
        Some(FloatingPaneRect {
            x,
            width,
            ..current
        })
    }

    /// Forgets the widening, leaving `rect` as it is.
    pub fn end_edit(&mut self) {
        self.pre_edit_width = None;
        self.edit_kept_edge = None;
        self.edit_moved = None;
    }

    /// Ends the widening: the pane takes [`Self::before_edit`]'s place, held
    /// inside `bounds`.
    pub fn exit_edit_width(
        &mut self,
        current: FloatingPaneRect,
        bounds: LayoutBox,
        min_size: (f32, f32),
        max_size: Option<(f32, f32)>,
        insets: EnvelopeInsets,
    ) -> Option<FloatingPaneRect> {
        let before = self.before_edit(current)?;
        let (next, _) = resize_keeping_edge(
            before,
            before.width,
            bounds,
            self.edit_kept_edge,
            min_size,
            max_size,
            insets,
        );
        self.end_edit();
        self.rect = Some(next);
        Some(next)
    }
}

fn push_snap_guide(guides: &mut Vec<SnapGuide>, guide: SnapGuide) {
    for existing in guides.iter_mut() {
        if existing.axis == guide.axis
            && existing.kind == guide.kind
            && (existing.position - guide.position).abs() < 0.5
        {
            existing.start = existing.start.min(guide.start);
            existing.end = existing.end.max(guide.end);
            return;
        }
    }
    guides.push(guide);
}

#[derive(Clone, Copy)]
struct SnapDeltaCandidate {
    delta: f32,
    priority: u8,
}

fn consider_delta(best: &mut Option<SnapDeltaCandidate>, delta: f32, priority: u8, threshold: f32) {
    let dist = delta.abs();
    if !dist.is_finite() || dist > threshold {
        return;
    }
    let replace = match *best {
        None => true,
        Some(prev) => {
            let prev_dist = prev.delta.abs();
            dist < prev_dist - 0.01
                || ((dist - prev_dist).abs() <= 0.01 && priority < prev.priority)
        }
    };
    if replace {
        *best = Some(SnapDeltaCandidate { delta, priority });
    }
}

fn ortho_ranges_near(a0: f32, a1: f32, b0: f32, b1: f32, margin: f32) -> bool {
    a0 <= b1 + margin && a1 >= b0 - margin
}

/// Clamp and magnetically snap a dragged pane candidate using its composite
/// envelope against `bounds` (four edges/corners) and sibling `targets`
/// (flush alignment + `gap` spacing).
#[allow(clippy::too_many_arguments)]
pub fn snap_dragged_rect(
    candidate: FloatingPaneRect,
    bounds: LayoutBox,
    min_size: (f32, f32),
    max_size: Option<(f32, f32)>,
    insets: EnvelopeInsets,
    targets: &[FloatingPaneRect],
    threshold: f32,
    gap: f32,
) -> SnapResult {
    let (base_rect, base_env) =
        clamp_rect_with_envelope(candidate, bounds, min_size, max_size, insets);
    if !threshold.is_finite() || threshold <= 0.0 {
        return SnapResult {
            rect: base_rect,
            envelope: base_env,
            guides: Vec::new(),
        };
    }
    let gap = if gap.is_finite() && gap > 0.0 {
        gap
    } else {
        0.0
    };
    let bounds_right = bounds.x + bounds.width;
    let bounds_bottom = bounds.y + bounds.height;
    let max_env_x = (bounds_right - base_env.width).max(bounds.x);
    let max_env_y = (bounds_bottom - base_env.height).max(bounds.y);
    let in_x_range = |dx: f32| -> bool {
        (base_env.x + dx) >= bounds.x - 0.01 && (base_env.x + dx) <= max_env_x + 0.01
    };
    let in_y_range = |dy: f32| -> bool {
        (base_env.y + dy) >= bounds.y - 0.01 && (base_env.y + dy) <= max_env_y + 0.01
    };

    let mut best_x = None;
    for dx in [
        bounds.x - base_env.x,
        bounds_right - (base_env.x + base_env.width),
    ] {
        if in_x_range(dx) {
            consider_delta(&mut best_x, dx, 0, threshold);
        }
    }
    for &t in targets {
        let y_near = ortho_ranges_near(
            base_env.y,
            base_env.y + base_env.height,
            t.y,
            t.y + t.height,
            gap,
        );
        for dx in [
            t.x - base_env.x,
            (t.x + t.width) - (base_env.x + base_env.width),
        ] {
            if in_x_range(dx) {
                consider_delta(&mut best_x, dx, 1, threshold);
            }
        }
        if y_near {
            for dx in [
                (t.x + t.width) - base_env.x,
                t.x - (base_env.x + base_env.width),
            ] {
                if in_x_range(dx) {
                    consider_delta(&mut best_x, dx, 1, threshold);
                }
            }
            if gap > 0.0 {
                for dx in [
                    (t.x + t.width + gap) - base_env.x,
                    (t.x - gap) - (base_env.x + base_env.width),
                ] {
                    if in_x_range(dx) {
                        consider_delta(&mut best_x, dx, 2, threshold);
                    }
                }
            }
        }
    }

    let mut best_y = None;
    for dy in [
        bounds.y - base_env.y,
        bounds_bottom - (base_env.y + base_env.height),
    ] {
        if in_y_range(dy) {
            consider_delta(&mut best_y, dy, 0, threshold);
        }
    }
    for &t in targets {
        let x_near = ortho_ranges_near(
            base_env.x,
            base_env.x + base_env.width,
            t.x,
            t.x + t.width,
            gap,
        );
        for dy in [
            t.y - base_env.y,
            (t.y + t.height) - (base_env.y + base_env.height),
        ] {
            if in_y_range(dy) {
                consider_delta(&mut best_y, dy, 1, threshold);
            }
        }
        if x_near {
            for dy in [
                (t.y + t.height) - base_env.y,
                t.y - (base_env.y + base_env.height),
            ] {
                if in_y_range(dy) {
                    consider_delta(&mut best_y, dy, 1, threshold);
                }
            }
            if gap > 0.0 {
                for dy in [
                    (t.y + t.height + gap) - base_env.y,
                    (t.y - gap) - (base_env.y + base_env.height),
                ] {
                    if in_y_range(dy) {
                        consider_delta(&mut best_y, dy, 2, threshold);
                    }
                }
            }
        }
    }

    let snapped_env = FloatingPaneRect::new(
        (base_env.x + best_x.map_or(0.0, |c| c.delta)).clamp(bounds.x, max_env_x),
        (base_env.y + best_y.map_or(0.0, |c| c.delta)).clamp(bounds.y, max_env_y),
        base_env.width,
        base_env.height,
    );
    let snapped_rect = FloatingPaneRect::new(
        snapped_env.x + insets.left,
        snapped_env.y + insets.top,
        base_rect.width,
        base_rect.height,
    );
    let guides =
        collect_alignment_guides(snapped_env, bounds, targets, gap, true, true, true, true);
    SnapResult {
        rect: snapped_rect,
        envelope: snapped_env,
        guides,
    }
}

/// Clamp and magnetically snap the moving edge(s) during a resize drag using the
/// pane's composite envelope. Proportional (`aspect.is_some()`) resizes clamp to
/// the envelope safe area without edge snapping so aspect lock stays exact.
#[allow(clippy::too_many_arguments)]
pub fn snap_resized_rect(
    start: FloatingPaneRect,
    edge: WindowResizeEdge,
    dx: f32,
    dy: f32,
    aspect: Option<f32>,
    bounds: LayoutBox,
    min_size: (f32, f32),
    max_size: Option<(f32, f32)>,
    insets: EnvelopeInsets,
    targets: &[FloatingPaneRect],
    threshold: f32,
    gap: f32,
) -> SnapResult {
    let min_w = min_size.0.max(1.0);
    let min_h = min_size.1.max(1.0);
    let inner_bounds = LayoutBox {
        x: bounds.x + insets.left,
        y: bounds.y + insets.top,
        width: (bounds.width - insets.left - insets.right).max(min_w),
        height: (bounds.height - insets.top - insets.bottom).max(min_h),
    };
    let base = start.resized_edge(edge, dx, dy, aspect, inner_bounds, min_size, max_size);
    let base_env = insets.expand_rect(base);
    if !threshold.is_finite() || threshold <= 0.0 || aspect.is_some() {
        return SnapResult {
            rect: base,
            envelope: base_env,
            guides: Vec::new(),
        };
    }

    let gap = if gap.is_finite() && gap > 0.0 {
        gap
    } else {
        0.0
    };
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

    let bounds_right = bounds.x + bounds.width;
    let bounds_bottom = bounds.y + bounds.height;
    let min_env_w = min_w + insets.left + insets.right;
    let min_env_h = min_h + insets.top + insets.bottom;
    let max_env_w = max_size
        .map(|(w, _)| (w.max(min_w) + insets.left + insets.right).min(bounds.width))
        .unwrap_or(bounds.width)
        .max(min_env_w);
    let max_env_h = max_size
        .map(|(_, h)| (h.max(min_h) + insets.top + insets.bottom).min(bounds.height))
        .unwrap_or(bounds.height)
        .max(min_env_h);

    let mut env = base_env;

    if moves_west {
        let anchor_r = env.x + env.width;
        let min_x = (anchor_r - max_env_w).max(bounds.x);
        let max_x = (anchor_r - min_env_w).max(min_x);
        let valid_x = |nx: f32| nx >= min_x - 0.01 && nx <= max_x + 0.01;
        let mut best = None;
        if valid_x(bounds.x) {
            consider_delta(&mut best, bounds.x - env.x, 0, threshold);
        }
        for &t in targets {
            let y_near = ortho_ranges_near(env.y, env.y + env.height, t.y, t.y + t.height, gap);
            if valid_x(t.x) {
                consider_delta(&mut best, t.x - env.x, 1, threshold);
            }
            if y_near {
                if valid_x(t.x + t.width) {
                    consider_delta(&mut best, (t.x + t.width) - env.x, 1, threshold);
                }
                if gap > 0.0 && valid_x(t.x + t.width + gap) {
                    consider_delta(&mut best, (t.x + t.width + gap) - env.x, 2, threshold);
                }
            }
        }
        if let Some(c) = best {
            let nx = (env.x + c.delta).clamp(min_x, max_x);
            env.width = anchor_r - nx;
            env.x = nx;
        }
    } else if moves_east {
        let anchor_l = env.x;
        let min_r = anchor_l + min_env_w;
        let max_r = (anchor_l + max_env_w).min(bounds_right).max(min_r);
        let valid_r = |nr: f32| nr >= min_r - 0.01 && nr <= max_r + 0.01;
        let cur_r = env.x + env.width;
        let mut best = None;
        if valid_r(bounds_right) {
            consider_delta(&mut best, bounds_right - cur_r, 0, threshold);
        }
        for &t in targets {
            let y_near = ortho_ranges_near(env.y, env.y + env.height, t.y, t.y + t.height, gap);
            if valid_r(t.x + t.width) {
                consider_delta(&mut best, (t.x + t.width) - cur_r, 1, threshold);
            }
            if y_near {
                if valid_r(t.x) {
                    consider_delta(&mut best, t.x - cur_r, 1, threshold);
                }
                if gap > 0.0 && valid_r(t.x - gap) {
                    consider_delta(&mut best, (t.x - gap) - cur_r, 2, threshold);
                }
            }
        }
        if let Some(c) = best {
            let nr = (cur_r + c.delta).clamp(min_r, max_r);
            env.width = nr - anchor_l;
        }
    }

    if moves_north {
        let anchor_b = env.y + env.height;
        let min_y = (anchor_b - max_env_h).max(bounds.y);
        let max_y = (anchor_b - min_env_h).max(min_y);
        let valid_y = |ny: f32| ny >= min_y - 0.01 && ny <= max_y + 0.01;
        let mut best = None;
        if valid_y(bounds.y) {
            consider_delta(&mut best, bounds.y - env.y, 0, threshold);
        }
        for &t in targets {
            let x_near = ortho_ranges_near(env.x, env.x + env.width, t.x, t.x + t.width, gap);
            if valid_y(t.y) {
                consider_delta(&mut best, t.y - env.y, 1, threshold);
            }
            if x_near {
                if valid_y(t.y + t.height) {
                    consider_delta(&mut best, (t.y + t.height) - env.y, 1, threshold);
                }
                if gap > 0.0 && valid_y(t.y + t.height + gap) {
                    consider_delta(&mut best, (t.y + t.height + gap) - env.y, 2, threshold);
                }
            }
        }
        if let Some(c) = best {
            let ny = (env.y + c.delta).clamp(min_y, max_y);
            env.height = anchor_b - ny;
            env.y = ny;
        }
    } else if moves_south {
        let anchor_t = env.y;
        let min_b = anchor_t + min_env_h;
        let max_b = (anchor_t + max_env_h).min(bounds_bottom).max(min_b);
        let valid_b = |nb: f32| nb >= min_b - 0.01 && nb <= max_b + 0.01;
        let cur_b = env.y + env.height;
        let mut best = None;
        if valid_b(bounds_bottom) {
            consider_delta(&mut best, bounds_bottom - cur_b, 0, threshold);
        }
        for &t in targets {
            let x_near = ortho_ranges_near(env.x, env.x + env.width, t.x, t.x + t.width, gap);
            if valid_b(t.y + t.height) {
                consider_delta(&mut best, (t.y + t.height) - cur_b, 1, threshold);
            }
            if x_near {
                if valid_b(t.y) {
                    consider_delta(&mut best, t.y - cur_b, 1, threshold);
                }
                if gap > 0.0 && valid_b(t.y - gap) {
                    consider_delta(&mut best, (t.y - gap) - cur_b, 2, threshold);
                }
            }
        }
        if let Some(c) = best {
            let nb = (cur_b + c.delta).clamp(min_b, max_b);
            env.height = nb - anchor_t;
        }
    }

    let rect = insets.shrink_envelope(env);
    let guides = collect_alignment_guides(
        env,
        bounds,
        targets,
        gap,
        moves_west,
        moves_east,
        moves_north,
        moves_south,
    );
    SnapResult {
        rect,
        envelope: env,
        guides,
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_alignment_guides(
    env: FloatingPaneRect,
    bounds: LayoutBox,
    targets: &[FloatingPaneRect],
    gap: f32,
    check_left: bool,
    check_right: bool,
    check_top: bool,
    check_bottom: bool,
) -> Vec<SnapGuide> {
    let eps = 0.5_f32;
    let mut guides = Vec::new();
    let bounds_right = bounds.x + bounds.width;
    let bounds_bottom = bounds.y + bounds.height;
    let env_right = env.x + env.width;
    let env_bottom = env.y + env.height;

    if check_left && (env.x - bounds.x).abs() < eps {
        push_snap_guide(
            &mut guides,
            SnapGuide {
                axis: SnapAxis::Vertical,
                position: bounds.x,
                start: bounds.y,
                end: bounds_bottom,
                kind: SnapKind::SafeAreaEdge,
            },
        );
    }
    if check_right && (env_right - bounds_right).abs() < eps {
        push_snap_guide(
            &mut guides,
            SnapGuide {
                axis: SnapAxis::Vertical,
                position: bounds_right,
                start: bounds.y,
                end: bounds_bottom,
                kind: SnapKind::SafeAreaEdge,
            },
        );
    }
    if check_top && (env.y - bounds.y).abs() < eps {
        push_snap_guide(
            &mut guides,
            SnapGuide {
                axis: SnapAxis::Horizontal,
                position: bounds.y,
                start: bounds.x,
                end: bounds_right,
                kind: SnapKind::SafeAreaEdge,
            },
        );
    }
    if check_bottom && (env_bottom - bounds_bottom).abs() < eps {
        push_snap_guide(
            &mut guides,
            SnapGuide {
                axis: SnapAxis::Horizontal,
                position: bounds_bottom,
                start: bounds.x,
                end: bounds_right,
                kind: SnapKind::SafeAreaEdge,
            },
        );
    }

    for &t in targets {
        let t_right = t.x + t.width;
        let t_bottom = t.y + t.height;
        let span_y0 = env.y.min(t.y);
        let span_y1 = env_bottom.max(t_bottom);
        let span_x0 = env.x.min(t.x);
        let span_x1 = env_right.max(t_right);
        let y_near = ortho_ranges_near(env.y, env_bottom, t.y, t_bottom, gap);
        let x_near = ortho_ranges_near(env.x, env_right, t.x, t_right, gap);

        if check_left && (env.x - t.x).abs() < eps {
            push_snap_guide(
                &mut guides,
                SnapGuide {
                    axis: SnapAxis::Vertical,
                    position: t.x,
                    start: span_y0,
                    end: span_y1,
                    kind: SnapKind::FlushAlignment,
                },
            );
        }
        if check_right && (env_right - t_right).abs() < eps {
            push_snap_guide(
                &mut guides,
                SnapGuide {
                    axis: SnapAxis::Vertical,
                    position: t_right,
                    start: span_y0,
                    end: span_y1,
                    kind: SnapKind::FlushAlignment,
                },
            );
        }
        if y_near {
            if check_left && (env.x - t_right).abs() < eps {
                push_snap_guide(
                    &mut guides,
                    SnapGuide {
                        axis: SnapAxis::Vertical,
                        position: t_right,
                        start: span_y0,
                        end: span_y1,
                        kind: SnapKind::FlushAlignment,
                    },
                );
            }
            if check_right && (env_right - t.x).abs() < eps {
                push_snap_guide(
                    &mut guides,
                    SnapGuide {
                        axis: SnapAxis::Vertical,
                        position: t.x,
                        start: span_y0,
                        end: span_y1,
                        kind: SnapKind::FlushAlignment,
                    },
                );
            }
            if gap > 0.0 {
                if check_left && (env.x - (t_right + gap)).abs() < eps {
                    push_snap_guide(
                        &mut guides,
                        SnapGuide {
                            axis: SnapAxis::Vertical,
                            position: t_right + gap,
                            start: span_y0,
                            end: span_y1,
                            kind: SnapKind::GapSpacing,
                        },
                    );
                }
                if check_right && (env_right - (t.x - gap)).abs() < eps {
                    push_snap_guide(
                        &mut guides,
                        SnapGuide {
                            axis: SnapAxis::Vertical,
                            position: t.x - gap,
                            start: span_y0,
                            end: span_y1,
                            kind: SnapKind::GapSpacing,
                        },
                    );
                }
            }
        }

        if check_top && (env.y - t.y).abs() < eps {
            push_snap_guide(
                &mut guides,
                SnapGuide {
                    axis: SnapAxis::Horizontal,
                    position: t.y,
                    start: span_x0,
                    end: span_x1,
                    kind: SnapKind::FlushAlignment,
                },
            );
        }
        if check_bottom && (env_bottom - t_bottom).abs() < eps {
            push_snap_guide(
                &mut guides,
                SnapGuide {
                    axis: SnapAxis::Horizontal,
                    position: t_bottom,
                    start: span_x0,
                    end: span_x1,
                    kind: SnapKind::FlushAlignment,
                },
            );
        }
        if x_near {
            if check_top && (env.y - t_bottom).abs() < eps {
                push_snap_guide(
                    &mut guides,
                    SnapGuide {
                        axis: SnapAxis::Horizontal,
                        position: t_bottom,
                        start: span_x0,
                        end: span_x1,
                        kind: SnapKind::FlushAlignment,
                    },
                );
            }
            if check_bottom && (env_bottom - t.y).abs() < eps {
                push_snap_guide(
                    &mut guides,
                    SnapGuide {
                        axis: SnapAxis::Horizontal,
                        position: t.y,
                        start: span_x0,
                        end: span_x1,
                        kind: SnapKind::FlushAlignment,
                    },
                );
            }
            if gap > 0.0 {
                if check_top && (env.y - (t_bottom + gap)).abs() < eps {
                    push_snap_guide(
                        &mut guides,
                        SnapGuide {
                            axis: SnapAxis::Horizontal,
                            position: t_bottom + gap,
                            start: span_x0,
                            end: span_x1,
                            kind: SnapKind::GapSpacing,
                        },
                    );
                }
                if check_bottom && (env_bottom - (t.y - gap)).abs() < eps {
                    push_snap_guide(
                        &mut guides,
                        SnapGuide {
                            axis: SnapAxis::Horizontal,
                            position: t.y - gap,
                            start: span_x0,
                            end: span_x1,
                            kind: SnapKind::GapSpacing,
                        },
                    );
                }
            }
        }
    }

    guides
}

#[derive(Clone, PartialEq)]
struct SnapGuidesPainter {
    guides: Vec<SnapGuide>,
}

impl Painter for SnapGuidesPainter {
    fn paint(&self, cx: &mut PaintContext<'_>) {
        for guide in &self.guides {
            let pos = guide.position.round() + 0.5;
            let start = guide.start.min(guide.end).round();
            let end = guide.start.max(guide.end).round();
            if end <= start {
                continue;
            }
            let mut path = PaintPath::new();
            match guide.axis {
                SnapAxis::Vertical => {
                    path.move_to(pos, start);
                    path.line_to(pos, end);
                }
                SnapAxis::Horizontal => {
                    path.move_to(start, pos);
                    path.line_to(end, pos);
                }
            }
            let stroke = match guide.kind {
                SnapKind::GapSpacing => StrokeStyle::new(1.0).dash([4.0, 3.0], 0.0),
                SnapKind::SafeAreaEdge | SnapKind::FlushAlignment => StrokeStyle::new(1.0),
            };
            cx.stroke_path(&path, stroke, PaintColor::Role(SemanticColorRole::Accent));
        }
    }

    fn paint_key(&self) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325_u64;
        let mix = |h: &mut u64, v: u64| {
            *h ^= v;
            *h = h.wrapping_mul(0x1000_0000_01b3);
        };
        mix(&mut h, self.guides.len() as u64);
        for g in &self.guides {
            mix(&mut h, g.axis as u64);
            mix(&mut h, g.kind as u64);
            mix(&mut h, g.position.to_bits() as u64);
            mix(&mut h, g.start.to_bits() as u64);
            mix(&mut h, g.end.to_bits() as u64);
        }
        h
    }
}

struct SnapGuidesPainterWrite;

impl FieldWrite<Stack, Vec<SnapGuide>> for SnapGuidesPainterWrite {
    const FIELD: &'static str = "SnapGuidesOverlay.guides";

    fn write(target: &mut Stack, guides: Vec<SnapGuide>) {
        target.node_style_mut().painter = Some(NodePainter::new(SnapGuidesPainter { guides }));
    }

    fn differs(target: &Stack, next: &Vec<SnapGuide>) -> bool {
        let style = target.node_style();
        let Some(painter) = style.painter.as_ref() else {
            return true;
        };
        let next_key = SnapGuidesPainter {
            guides: next.clone(),
        }
        .paint_key();
        painter.painter().paint_key() != next_key
    }
}

impl IntoProp<FloatingPaneRect> for FloatingPaneRect {
    fn bind_field<C: 'static, W: FieldWrite<C, FloatingPaneRect> + 'static>(
        self,
        target: &mut C,
        _: &mut NodeBindings<C>,
        _: &'static std::panic::Location<'static>,
    ) {
        W::write(target, self);
    }

    fn into_source(self) -> PropSource<FloatingPaneRect> {
        PropSource::Const(self)
    }
}

impl IntoProp<EnvelopeInsets> for EnvelopeInsets {
    fn bind_field<C: 'static, W: FieldWrite<C, EnvelopeInsets> + 'static>(
        self,
        target: &mut C,
        _: &mut NodeBindings<C>,
        _: &'static std::panic::Location<'static>,
    ) {
        W::write(target, self);
    }

    fn into_source(self) -> PropSource<EnvelopeInsets> {
        PropSource::Const(self)
    }
}

pub trait IntoSnapProp<T: 'static>: Sized {
    #[doc(hidden)]
    fn into_snap_source(self) -> PropSource<T>;
}

impl<T: 'static> IntoSnapProp<T> for PropSource<T> {
    fn into_snap_source(self) -> PropSource<T> {
        self
    }
}

impl<T: Clone + 'static> IntoSnapProp<T> for Signal<T> {
    fn into_snap_source(self) -> PropSource<T> {
        PropSource::Signal(self)
    }
}

impl<T: Clone + 'static> IntoSnapProp<T> for Computed<T> {
    fn into_snap_source(self) -> PropSource<T> {
        PropSource::Computed(self)
    }
}

impl<T: Clone + 'static> IntoSnapProp<T> for Const<T> {
    fn into_snap_source(self) -> PropSource<T> {
        PropSource::Const(self.get())
    }
}

impl<T: Send + 'static, F: Fn() -> T + Send + 'static> IntoSnapProp<T> for F {
    fn into_snap_source(self) -> PropSource<T> {
        PropSource::Dyn(Box::new(self))
    }
}

impl IntoSnapProp<Vec<FloatingPaneRect>> for Vec<FloatingPaneRect> {
    fn into_snap_source(self) -> PropSource<Vec<FloatingPaneRect>> {
        PropSource::Const(self)
    }
}

impl IntoSnapProp<Vec<SnapGuide>> for Vec<SnapGuide> {
    fn into_snap_source(self) -> PropSource<Vec<SnapGuide>> {
        PropSource::Const(self)
    }
}

/// Full-stage pointer-pass-through overlay that renders active 1px alignment
/// guide lines produced by [`FloatingPane::on_snap_guides`].
pub struct SnapGuidesOverlay {
    guides: PropSource<Vec<SnapGuide>>,
}

/// Create a [`SnapGuidesOverlay`] driven by reactive [`SnapGuide`] list.
pub fn snap_guides_overlay(guides: impl IntoSnapProp<Vec<SnapGuide>>) -> SnapGuidesOverlay {
    SnapGuidesOverlay {
        guides: guides.into_snap_source(),
    }
}

impl IntoView for SnapGuidesOverlay {
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
        let guides = self.guides;
        let initial = untrack(|| guides.get());
        let mut layer = Stack::column(f32::default()).with_layout(|l| {
            l.set_absolute_fill();
            l.pointer_events = Some(PointerEventsSpec::None);
        });
        SnapGuidesPainterWrite::write(&mut layer, initial);
        widget(layer)
            .prop::<Vec<SnapGuide>, SnapGuidesPainterWrite>(move || guides.get())
            .build(vb);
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

/// Where a pane's shell stands, and how tall: the rect's height, or (when
/// the height follows the content) whatever layout gives it between the
/// limits.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ShellGeometry {
    rect: FloatingPaneRect,
    content_height: Option<(f32, f32)>,
}

impl ShellGeometry {
    /// `(height, min_height, max_height)` as the shell's layout spells them.
    fn heights(&self) -> [Option<LengthSpec>; 3] {
        match self.content_height {
            Some((min, max)) => [None, Some(LengthSpec::Px(min)), Some(LengthSpec::Px(max))],
            None => [Some(LengthSpec::Px(self.rect.height)), None, None],
        }
    }
}

struct FloatingPaneRectWrite;

impl FieldWrite<Stack, ShellGeometry> for FloatingPaneRectWrite {
    const FIELD: &'static str = "FloatingPane.rect";

    fn write(target: &mut Stack, geometry: ShellGeometry) {
        let rect = geometry.rect;
        let [height, min_height, max_height] = geometry.heights();
        let layout = Arc::make_mut(&mut target.node_style_mut().layout);
        layout.position = PositionSpec::Absolute;
        layout.offset_left = Some(LengthSpec::Px(rect.x));
        layout.offset_top = Some(LengthSpec::Px(rect.y));
        layout.width = Some(LengthSpec::Px(rect.width));
        layout.height = height;
        layout.min_height = min_height;
        layout.max_height = max_height;
    }

    fn differs(target: &Stack, geometry: &ShellGeometry) -> bool {
        let rect = geometry.rect;
        let [height, min_height, max_height] = geometry.heights();
        let layout = &target.node_style().layout;
        layout.offset_left != Some(LengthSpec::Px(rect.x))
            || layout.offset_top != Some(LengthSpec::Px(rect.y))
            || layout.width != Some(LengthSpec::Px(rect.width))
            || layout.height != height
            || layout.min_height != min_height
            || layout.max_height != max_height
    }
}

/// A pane whose height follows its content: whether it does now, and the
/// limits it lays out between while it does.
#[derive(Clone, Copy)]
struct ContentHeight {
    follow: Signal<bool>,
    min: f32,
    max: f32,
}

impl ContentHeight {
    /// The height limits for a pane whose top stands at `top`: its own, and
    /// no taller than the room `bounds` leave below that top inside the
    /// envelope, so layout alone keeps it in bounds.
    fn limits(self, top: f32, bounds: LayoutBox, insets: EnvelopeInsets) -> (f32, f32) {
        let room = bounds.y + bounds.height - insets.bottom - top;
        (self.min, self.max.min(room).max(self.min))
    }
}

/// The user set the height by hand: it stops following the content.
fn release_height(follow: Option<Signal<bool>>) {
    if let Some(follow) = follow
        && follow.get_untracked()
    {
        follow.set(false);
    }
}

/// Back to the default: the height follows the content again.
fn restore_height(follow: Option<Signal<bool>>) {
    if let Some(follow) = follow
        && !follow.get_untracked()
    {
        follow.set(true);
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
        layout.direction = Some(FlexDirection::Row);
        layout.align_items = AlignSpec::Center;
        Self {
            label: label.into(),
            style,
        }
    }
}

impl ComponentView for FloatingDragSurface {
    const TYPE_ID: Option<&'static str> = None;

    const BEHAVIOR: TypeBehavior<Self> = TypeBehavior {
        activation: Some(|cx, entity| {
            cx.update_component(entity, |_, view_cx| {
                view_cx.emit(Activate);
            })?;
            Ok(true)
        }),
        ..TypeBehavior::NONE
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
        project_common(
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
        let corner = |c| insets.corner(c);
        match edge {
            WindowResizeEdge::North => {
                let (nw, ne) = (
                    corner(WindowResizeEdge::NorthWest),
                    corner(WindowResizeEdge::NorthEast),
                );
                layout.offset_top = Some(LengthSpec::Px(insets.top));
                layout.offset_left = Some(LengthSpec::Px(nw[0] + corner_extent));
                layout.offset_right = Some(LengthSpec::Px(ne[0] + corner_extent));
                layout.height = Some(LengthSpec::Px(strip_thickness));
            }
            WindowResizeEdge::South => {
                let (sw, se) = (
                    corner(WindowResizeEdge::SouthWest),
                    corner(WindowResizeEdge::SouthEast),
                );
                layout.offset_bottom = Some(LengthSpec::Px(insets.bottom));
                layout.offset_left = Some(LengthSpec::Px(sw[0] + corner_extent));
                layout.offset_right = Some(LengthSpec::Px(se[0] + corner_extent));
                layout.height = Some(LengthSpec::Px(strip_thickness));
            }
            WindowResizeEdge::West => {
                let (nw, sw) = (
                    corner(WindowResizeEdge::NorthWest),
                    corner(WindowResizeEdge::SouthWest),
                );
                layout.offset_left = Some(LengthSpec::Px(insets.left));
                layout.offset_top = Some(LengthSpec::Px(nw[1] + corner_extent));
                layout.offset_bottom = Some(LengthSpec::Px(sw[1] + corner_extent));
                layout.width = Some(LengthSpec::Px(strip_thickness));
            }
            WindowResizeEdge::East => {
                let (ne, se) = (
                    corner(WindowResizeEdge::NorthEast),
                    corner(WindowResizeEdge::SouthEast),
                );
                layout.offset_right = Some(LengthSpec::Px(insets.right));
                layout.offset_top = Some(LengthSpec::Px(ne[1] + corner_extent));
                layout.offset_bottom = Some(LengthSpec::Px(se[1] + corner_extent));
                layout.width = Some(LengthSpec::Px(strip_thickness));
            }
            WindowResizeEdge::NorthWest
            | WindowResizeEdge::NorthEast
            | WindowResizeEdge::SouthWest
            | WindowResizeEdge::SouthEast => {
                let [h, v] = corner(edge);
                let (h, v) = (Some(LengthSpec::Px(h)), Some(LengthSpec::Px(v)));
                if matches!(
                    edge,
                    WindowResizeEdge::NorthWest | WindowResizeEdge::NorthEast
                ) {
                    layout.offset_top = v;
                } else {
                    layout.offset_bottom = v;
                }
                if matches!(
                    edge,
                    WindowResizeEdge::NorthWest | WindowResizeEdge::SouthWest
                ) {
                    layout.offset_left = h;
                } else {
                    layout.offset_right = h;
                }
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
        project_common(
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
type DragOutCallback = Arc<Mutex<Box<dyn FnMut(FloatingDragOut) + Send + 'static>>>;

/// A header drag that left the area given to [`FloatingPane::on_drag_out`],
/// in the space of the pane's rect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatingDragOut {
    /// Where the pointer is.
    pub pointer: (f32, f32),
    /// Where on the pane it was taken hold of, from the pane's top-left
    /// corner.
    pub grab: (f32, f32),
}

struct DragOut {
    area: PropSource<Option<LayoutBox>>,
    handler: DragOutCallback,
}

impl DragOut {
    /// What to report if this sample of a drag of the pane from `start` has
    /// left the area.
    fn left(&mut self, start: FloatingPaneRect, drag: &PointerDragged) -> Option<FloatingDragOut> {
        let area = untrack(|| self.area.get())?;
        let (x, y) = (drag.window_x, drag.window_y);
        let inside =
            x >= area.x && x <= area.x + area.width && y >= area.y && y <= area.y + area.height;
        (!inside).then_some(FloatingDragOut {
            pointer: (x, y),
            grab: (x - drag.dx - start.x, y - drag.dy - start.y),
        })
    }
}
type SnapGuidesCallback = Arc<Mutex<Box<dyn FnMut(Vec<SnapGuide>) + Send + 'static>>>;
type EnvelopeResolver =
    Arc<dyn Fn(FloatingPaneRect, LayoutBox) -> EnvelopeInsets + Send + Sync + 'static>;

#[derive(Clone)]
struct SnapState {
    enabled: bool,
    targets: Arc<Mutex<PropSource<Vec<FloatingPaneRect>>>>,
    threshold: f32,
    gap: f32,
    insets: Arc<Mutex<PropSource<EnvelopeInsets>>>,
    resolver: Option<EnvelopeResolver>,
    on_guides: Option<SnapGuidesCallback>,
    on_drag_preview: Option<RectChangeCallback>,
}

impl Default for SnapState {
    fn default() -> Self {
        Self {
            enabled: false,
            targets: Arc::new(Mutex::new(PropSource::Const(Vec::new()))),
            threshold: DEFAULT_SNAP_THRESHOLD,
            gap: DEFAULT_SNAP_GAP,
            insets: Arc::new(Mutex::new(PropSource::Const(EnvelopeInsets::ZERO))),
            resolver: None,
            on_guides: None,
            on_drag_preview: None,
        }
    }
}

impl SnapState {
    fn resolve_insets(&self, rect: FloatingPaneRect, bounds: LayoutBox) -> EnvelopeInsets {
        if let Some(resolver) = &self.resolver {
            resolver(rect, bounds)
        } else {
            untrack(|| self.insets.lock().unwrap().get())
        }
    }

    fn emit_guides(&self, guides: Vec<SnapGuide>) {
        if let Some(cb) = &self.on_guides
            && let Ok(mut f) = cb.lock()
        {
            f(guides);
        }
    }

    fn emit_preview(&self, rect: FloatingPaneRect) {
        if let Some(cb) = &self.on_drag_preview
            && let Ok(mut f) = cb.lock()
        {
            f(rect);
        }
    }

    fn clamp_rect(
        &self,
        rect: FloatingPaneRect,
        bounds: LayoutBox,
        min_size: (f32, f32),
        max_size: Option<(f32, f32)>,
    ) -> FloatingPaneRect {
        let insets = self.resolve_insets(rect, bounds);
        clamp_rect_with_envelope(rect, bounds, min_size, max_size, insets).0
    }

    fn snap_drag(
        &self,
        candidate: FloatingPaneRect,
        bounds: LayoutBox,
        min_size: (f32, f32),
        max_size: Option<(f32, f32)>,
    ) -> FloatingPaneRect {
        let insets = self.resolve_insets(candidate, bounds);
        if !self.enabled {
            return clamp_rect_with_envelope(candidate, bounds, min_size, max_size, insets).0;
        }
        let targets = untrack(|| self.targets.lock().unwrap().get());
        let res = snap_dragged_rect(
            candidate,
            bounds,
            min_size,
            max_size,
            insets,
            &targets,
            self.threshold,
            self.gap,
        );
        self.emit_guides(res.guides);
        res.rect
    }

    #[allow(clippy::too_many_arguments)]
    fn snap_resize(
        &self,
        start: FloatingPaneRect,
        edge: WindowResizeEdge,
        dx: f32,
        dy: f32,
        aspect: Option<f32>,
        bounds: LayoutBox,
        min_size: (f32, f32),
        max_size: Option<(f32, f32)>,
    ) -> FloatingPaneRect {
        let raw = start.resized_edge(edge, dx, dy, aspect, bounds, min_size, max_size);
        let insets = self.resolve_insets(raw, bounds);
        if !self.enabled {
            let min_w = min_size.0.max(1.0);
            let min_h = min_size.1.max(1.0);
            let inner_bounds = LayoutBox {
                x: bounds.x + insets.left,
                y: bounds.y + insets.top,
                width: (bounds.width - insets.left - insets.right).max(min_w),
                height: (bounds.height - insets.top - insets.bottom).max(min_h),
            };
            return start.resized_edge(edge, dx, dy, aspect, inner_bounds, min_size, max_size);
        }
        let targets = untrack(|| self.targets.lock().unwrap().get());
        let res = snap_resized_rect(
            start,
            edge,
            dx,
            dy,
            aspect,
            bounds,
            min_size,
            max_size,
            insets,
            &targets,
            self.threshold,
            self.gap,
        );
        self.emit_guides(res.guides);
        res.rect
    }
}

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
    default_rect: Arc<Mutex<PropSource<FloatingPaneRect>>>,
    bounds: Arc<Mutex<BoundsSource>>,
    min_size: (f32, f32),
    max_size: Option<(f32, f32)>,
    aspect_ratio: Option<f32>,
    keyboard_step: f32,
    snap: SnapState,
    height_follow: Option<Signal<bool>>,
    on_change: Option<RectChangeCallback>,
) -> Vec<AnyView> {
    let strip_thickness = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Sm);
    let corner_extent = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Lg);
    let fine_step = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Xs);

    let mut handles = Vec::with_capacity(edges.list().len());
    for &edge in edges.list() {
        let resize_origin: Arc<Mutex<Option<FloatingPaneRect>>> = Arc::new(Mutex::new(None));
        // Whether the height followed the content when this resize began,
        // so a cancelled resize gives it back.
        let follow_origin: Arc<Mutex<Option<bool>>> = Arc::new(Mutex::new(None));
        let resize_cb = on_change.clone();
        let bounds_drag = Arc::clone(&bounds);
        let snap_drag = snap.clone();

        let handle_ref: NodeRef = node_ref();
        let key_bounds = Arc::clone(&bounds);
        let key_default_rect = Arc::clone(&default_rect);
        let key_cb = on_change.clone();
        let snap_key = snap.clone();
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
                    let area = untrack(|| key_bounds.lock().unwrap().resolve());
                    let reset_target = untrack(|| key_default_rect.lock().unwrap().get());
                    let next = snap_key.clamp_rect(reset_target, area, min_size, max_size);
                    snap_key.emit_guides(Vec::new());
                    snap_key.emit_preview(next);
                    restore_height(height_follow);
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
                let area = untrack(|| key_bounds.lock().unwrap().resolve());
                let current = rect.get_untracked();
                let insets = snap_key.resolve_insets(current, area);
                let min_w = min_size.0.max(1.0);
                let min_h = min_size.1.max(1.0);
                let inner_area = LayoutBox {
                    x: area.x + insets.left,
                    y: area.y + insets.top,
                    width: (area.width - insets.left - insets.right).max(min_w),
                    height: (area.height - insets.top - insets.bottom).max(min_h),
                };
                let next = current.resized_edge(
                    edge,
                    dx,
                    dy,
                    aspect_ratio,
                    inner_area,
                    min_size,
                    max_size,
                );
                snap_key.emit_preview(next);
                if next.height != current.height {
                    release_height(height_follow);
                }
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
                let start = rect.get_untracked();
                *resize_origin.lock().unwrap() = Some(start);
                *follow_origin.lock().unwrap() = height_follow.map(|f| f.get_untracked());
                snap_drag.emit_guides(Vec::new());
                snap_drag.emit_preview(start);
            }
            PointerDragPhase::Moved => {
                if let Some(start) = *resize_origin.lock().unwrap() {
                    let area = untrack(|| bounds_drag.lock().unwrap().resolve());
                    let next = snap_drag.snap_resize(
                        start,
                        edge,
                        drag.dx,
                        drag.dy,
                        aspect_ratio,
                        area,
                        min_size,
                        max_size,
                    );
                    snap_drag.emit_preview(next);
                    if next.height != start.height {
                        release_height(height_follow);
                    }
                    publish_rect(rect, &resize_cb, next);
                }
            }
            PointerDragPhase::Ended => {
                *resize_origin.lock().unwrap() = None;
                *follow_origin.lock().unwrap() = None;
                snap_drag.emit_guides(Vec::new());
                snap_drag.emit_preview(rect.get_untracked());
            }
            PointerDragPhase::Cancelled => {
                snap_drag.emit_guides(Vec::new());
                if let (Some(follow), Some(true)) =
                    (height_follow, follow_origin.lock().unwrap().take())
                {
                    follow.set(true);
                }
                if let Some(start) = resize_origin.lock().unwrap().take() {
                    snap_drag.emit_preview(start);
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
    default_rect: PropSource<FloatingPaneRect>,
    bounds: BoundsSource,
    min_size: (f32, f32),
    max_size: Option<(f32, f32)>,
    aspect_ratio: Option<f32>,
    edges: ResizeEdges,
    insets: ResizeHandleInsets,
    show_hover_fill: bool,
    keyboard_step: f32,
    snap: SnapState,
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
        default_rect: PropSource::Const(initial),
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
        snap: SnapState::default(),
        on_change: None,
    }
}

impl FloatingResizeHandles {
    pub fn default_rect(mut self, rect: impl IntoProp<FloatingPaneRect>) -> Self {
        self.default_rect = rect.into_source();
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

    /// Places the grip of `corner` (a diagonal [`WindowResizeEdge`]) apart
    /// from the edge insets (see [`ResizeHandleInsets::with_corner`]); call
    /// after [`Self::resize_handle_insets`].
    pub fn resize_handle_corner(
        mut self,
        corner: WindowResizeEdge,
        horizontal: f32,
        vertical: f32,
    ) -> Self {
        self.insets = self.insets.with_corner(corner, horizontal, vertical);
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

    pub fn snap_enabled(mut self, enabled: bool) -> Self {
        self.snap.enabled = enabled;
        self
    }

    pub fn snap_targets(mut self, targets: impl IntoSnapProp<Vec<FloatingPaneRect>>) -> Self {
        self.snap.enabled = true;
        *self.snap.targets.lock().unwrap() = targets.into_snap_source();
        self
    }

    pub fn snap_threshold(mut self, threshold: f32) -> Self {
        self.snap.enabled = true;
        self.snap.threshold = if threshold.is_finite() {
            threshold.max(0.0)
        } else {
            0.0
        };
        self
    }

    pub fn snap_gap(mut self, gap: f32) -> Self {
        self.snap.enabled = true;
        self.snap.gap = if gap.is_finite() { gap.max(0.0) } else { 0.0 };
        self
    }

    pub fn envelope_insets(mut self, insets: impl IntoProp<EnvelopeInsets>) -> Self {
        self.snap.enabled = true;
        *self.snap.insets.lock().unwrap() = insets.into_source();
        self
    }

    pub fn envelope_for_rect(
        mut self,
        resolver: impl Fn(FloatingPaneRect, LayoutBox) -> EnvelopeInsets + Send + Sync + 'static,
    ) -> Self {
        self.snap.enabled = true;
        self.snap.resolver = Some(Arc::new(resolver));
        self
    }

    pub fn on_snap_guides(mut self, handler: impl FnMut(Vec<SnapGuide>) + Send + 'static) -> Self {
        self.snap.enabled = true;
        self.snap.on_guides = Some(Arc::new(Mutex::new(Box::new(handler))));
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
        let default_rect = Arc::new(Mutex::new(self.default_rect));
        let handles = build_resize_handles(
            self.edges,
            self.insets,
            self.show_hover_fill,
            self.rect,
            default_rect,
            bounds,
            self.min_size,
            self.max_size,
            self.aspect_ratio,
            self.keyboard_step,
            self.snap,
            None,
            self.on_change,
        );
        handles.build(vb);
    }
}

/// Draggable, viewport-clamped, resizable floating panel.
pub struct FloatingPane {
    rect: Signal<FloatingPaneRect>,
    default_rect: PropSource<FloatingPaneRect>,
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
    snap: SnapState,
    header: Option<AnyView>,
    header_trailing: Option<AnyView>,
    header_fill_drag: bool,
    content: AnyView,
    content_height: Option<ContentHeight>,
    on_change: Option<RectChangeCallback>,
    drag_out: Option<DragOut>,
}

/// Create a [`FloatingPane`] driven by `rect` containing `content`.
pub fn floating_pane<V: IntoView>(rect: Signal<FloatingPaneRect>, content: V) -> FloatingPane {
    let initial = rect.get_untracked();
    let default_min = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Page) * 4.0;
    let margin = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Sm);
    let keyboard_step = nana_ui_core::SpacingTokens::DEFAULT.resolve(SpacingStep::Xxxl);
    FloatingPane {
        rect,
        default_rect: PropSource::Const(initial),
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
        snap: SnapState::default(),
        header: None,
        header_trailing: None,
        header_fill_drag: false,
        content: content.into_any(),
        content_height: None,
        on_change: None,
        drag_out: None,
    }
}

impl FloatingPane {
    /// Let a header drag take the pane out of `area`, such as the window's
    /// bounds, both in the space of the pane's rect (the viewport's). The
    /// first sample with the pointer outside it ends the drag: the pane is
    /// left where the drag began, nothing is reported to
    /// [`Self::on_change`], and `handler` is told once, so the application
    /// can carry the gesture on elsewhere. While `area` is `None` the pane
    /// stays clamped to its bounds as usual.
    pub fn on_drag_out(
        mut self,
        area: impl IntoProp<Option<LayoutBox>>,
        handler: impl FnMut(FloatingDragOut) + Send + 'static,
    ) -> Self {
        self.drag_out = Some(DragOut {
            area: area.into_source(),
            handler: Arc::new(Mutex::new(Box::new(handler))),
        });
        self
    }

    /// Default geometry restored when the header is double-clicked or `Home` is
    /// pressed on a focused resize handle.
    pub fn default_rect(mut self, rect: impl IntoProp<FloatingPaneRect>) -> Self {
        self.default_rect = rect.into_source();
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

    /// Places the grip of `corner` (a diagonal [`WindowResizeEdge`]) apart
    /// from the edge insets, so the handles can follow a non-rectangular
    /// silhouette (see [`ResizeHandleInsets::with_corner`]); call after
    /// [`Self::resize_handle_insets`].
    pub fn resize_handle_corner(
        mut self,
        corner: WindowResizeEdge,
        horizontal: f32,
        vertical: f32,
    ) -> Self {
        self.resize_handle_insets = self
            .resize_handle_insets
            .with_corner(corner, horizontal, vertical);
        self
    }

    /// Omit the default rectangular surface, border, shadow, resize-handle
    /// hover wash, and `overflow: hidden` clip so custom-painted silhouettes
    /// render unclipped.
    ///
    /// Without a [`Self::painter`] such a pane draws no surface of its own, so
    /// points its children leave free reach whatever lies behind it.
    pub fn chromeless(mut self, chromeless: bool) -> Self {
        self.chromeless = chromeless;
        self
    }

    /// Attach a custom [`NodePainter`] to the pane's outer shell.
    ///
    /// A pane that draws a surface stops the pointer there, its empty content
    /// area included. On a [`Self::chromeless`] pane the painter decides where
    /// that surface is: [`Painter::hit_painted_outline`] (or
    /// [`Painter::hit_test`]) lets the parts of the rectangle it leaves
    /// unpainted through.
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

    /// Explicitly enable or disable magnetic snap alignment (automatically
    /// enabled by [`Self::snap_targets`], [`Self::snap_threshold`],
    /// [`Self::snap_gap`], [`Self::envelope_insets`],
    /// [`Self::envelope_for_rect`], and [`Self::on_snap_guides`]).
    pub fn snap_enabled(mut self, enabled: bool) -> Self {
        self.snap.enabled = enabled;
        self
    }

    /// Sibling composite envelope rectangles considered for flush alignment and
    /// [`Self::snap_gap`] spacing during drag and resize.
    pub fn snap_targets(mut self, targets: impl IntoSnapProp<Vec<FloatingPaneRect>>) -> Self {
        self.snap.enabled = true;
        *self.snap.targets.lock().unwrap() = targets.into_snap_source();
        self
    }

    /// Proximity distance (logical px) within which edges snap (default `10.0`).
    pub fn snap_threshold(mut self, threshold: f32) -> Self {
        self.snap.enabled = true;
        self.snap.threshold = if threshold.is_finite() {
            threshold.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Sibling separation gap (logical px) snapped to alongside flush edges
    /// (default `12.0`).
    pub fn snap_gap(mut self, gap: f32) -> Self {
        self.snap.enabled = true;
        self.snap.gap = if gap.is_finite() { gap.max(0.0) } else { 0.0 };
        self
    }

    /// Static/reactive exterior margins around the inner rect for composite
    /// clamping, snap alignment, and guide lines.
    pub fn envelope_insets(mut self, insets: impl IntoProp<EnvelopeInsets>) -> Self {
        self.snap.enabled = true;
        *self.snap.insets.lock().unwrap() = insets.into_source();
        self
    }

    /// Dynamic resolver computing exterior [`EnvelopeInsets`] from a candidate
    /// inner rect and current safe-area bounds (for flippable side attachments).
    pub fn envelope_for_rect(
        mut self,
        resolver: impl Fn(FloatingPaneRect, LayoutBox) -> EnvelopeInsets + Send + Sync + 'static,
    ) -> Self {
        self.snap.enabled = true;
        self.snap.resolver = Some(Arc::new(resolver));
        self
    }

    /// Callback receiving currently active 1px alignment guides while dragging
    /// or resizing, and an empty `Vec` on release or cancel.
    pub fn on_snap_guides(mut self, handler: impl FnMut(Vec<SnapGuide>) + Send + 'static) -> Self {
        self.snap.enabled = true;
        self.snap.on_guides = Some(Arc::new(Mutex::new(Box::new(handler))));
        self
    }

    /// Callback invoked on every live preview geometry update (including
    /// transform-preview drag moves before release).
    pub fn on_drag_preview(
        mut self,
        handler: impl FnMut(FloatingPaneRect) + Send + 'static,
    ) -> Self {
        self.snap.on_drag_preview = Some(Arc::new(Mutex::new(Box::new(handler))));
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

    /// Called with each geometry the user gives the pane: a drag, a
    /// resize, a reset to [`Self::default_rect`]. A height that layout gives
    /// a pane following its content ([`Self::height_from_content`]) is
    /// written to `rect` but not reported here.
    pub fn on_change(mut self, handler: impl FnMut(FloatingPaneRect) + Send + 'static) -> Self {
        self.on_change = Some(Arc::new(Mutex::new(Box::new(handler))));
        self
    }

    /// While `follow` is `true`, the pane is as tall as its header and
    /// content lay out, between `min` and `max` (`f32::INFINITY` for no
    /// limit of its own) and no lower than the bounds' bottom: the room
    /// below its top caps it too. Past the cap the content area shrinks, so
    /// a `ScrollView` filling it scrolls (other content is clipped).
    ///
    /// Layout decides that height, not the rect's: `rect`'s height is
    /// written from it, so `rect` stays the box on screen for snapping,
    /// dragging and the application's own hit tests, but these writes are
    /// not reported to [`Self::on_change`]. [`Self::min_size`] and
    /// [`Self::max_size`] keep limiting what the user resizes by hand.
    ///
    /// The explicit size wins once the user resizes the height: a resize
    /// handle that moves the top or bottom edge, by pointer or keyboard,
    /// sets `follow` to `false` (width-only resizes keep it, a cancelled
    /// resize gives it back). Resetting to [`Self::default_rect`] (header
    /// double-click, `Home` on a handle) sets it back to `true`. The
    /// application owns `follow`, so it can keep the choice with the rect.
    pub fn height_from_content(mut self, follow: Signal<bool>, min: f32, max: f32) -> Self {
        let min = if min.is_finite() { min.max(0.0) } else { 0.0 };
        let max = if max.is_nan() {
            f32::INFINITY
        } else {
            max.max(min)
        };
        self.content_height = Some(ContentHeight { follow, min, max });
        self
    }
}

impl IntoView for FloatingPane {
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
        let rect = self.rect;
        let default_rect = Arc::new(Mutex::new(self.default_rect));
        let bounds = Arc::new(Mutex::new(self.bounds));
        let min_size = self.min_size;
        let max_size = self.max_size;
        let aspect_ratio = self.aspect_ratio;
        let on_change = self.on_change;
        let drag_preview_transform = self.drag_preview_transform;
        let drag_preview: Signal<Option<(f32, f32)>> = signal(None);
        let snap = self.snap;
        let content_height = self.content_height;
        let height_follow = content_height.map(|content| content.follow);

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
            let default_rect_reset = Arc::clone(&default_rect);
            let bounds_drag = Arc::clone(&bounds);
            let snap_reset = snap.clone();
            let snap_drag = snap.clone();
            let mut drag_out = self.drag_out;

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
                        let area = untrack(|| bounds_reset.lock().unwrap().resolve());
                        let reset_target = untrack(|| default_rect_reset.lock().unwrap().get());
                        let clamped = snap_reset.clamp_rect(reset_target, area, min_size, max_size);
                        snap_reset.emit_guides(Vec::new());
                        snap_reset.emit_preview(clamped);
                        restore_height(height_follow);
                        publish_rect(rect, &reset_cb, clamped);
                    }
                });

            if self.draggable {
                handle = handle.on(move |drag: &PointerDragged| match drag.phase {
                    PointerDragPhase::Started => {
                        let start = rect.get_untracked();
                        *drag_origin.lock().unwrap() = Some(start);
                        *drag_last.lock().unwrap() = Some(start);
                        snap_drag.emit_guides(Vec::new());
                        snap_drag.emit_preview(start);
                        if drag_preview_transform {
                            drag_preview.set(Some((0.0, 0.0)));
                        }
                    }
                    PointerDragPhase::Moved => {
                        let origin = *drag_origin.lock().unwrap();
                        if let Some(start) = origin {
                            if let Some(out) = drag_out.as_mut()
                                && let Some(left) = out.left(start, drag)
                            {
                                *drag_origin.lock().unwrap() = None;
                                *drag_last.lock().unwrap() = None;
                                snap_drag.emit_guides(Vec::new());
                                snap_drag.emit_preview(start);
                                if drag_preview_transform {
                                    drag_preview.set(None);
                                } else {
                                    publish_rect(rect, &drag_cb, start);
                                }
                                if let Ok(mut handler) = out.handler.lock() {
                                    handler(left);
                                }
                                return;
                            }
                            let area = untrack(|| bounds_drag.lock().unwrap().resolve());
                            let raw = FloatingPaneRect::new(
                                start.x + drag.dx,
                                start.y + drag.dy,
                                start.width,
                                start.height,
                            );
                            let next = snap_drag.snap_drag(raw, area, min_size, max_size);
                            snap_drag.emit_preview(next);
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
                        snap_drag.emit_guides(Vec::new());
                        if drag_preview_transform {
                            drag_preview.set(None);
                            if let Some(next) = final_rect {
                                snap_drag.emit_preview(next);
                                publish_rect(rect, &drag_cb, next);
                            }
                        } else {
                            snap_drag.emit_preview(rect.get_untracked());
                        }
                    }
                    PointerDragPhase::Cancelled => {
                        *drag_last.lock().unwrap() = None;
                        snap_drag.emit_guides(Vec::new());
                        if drag_preview_transform {
                            drag_preview.set(None);
                            if let Some(start) = drag_origin.lock().unwrap().take() {
                                snap_drag.emit_preview(start);
                            }
                        } else if let Some(start) = drag_origin.lock().unwrap().take() {
                            snap_drag.emit_preview(start);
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
                Arc::clone(&bounds),
                min_size,
                max_size,
                aspect_ratio,
                self.keyboard_step,
                snap.clone(),
                height_follow,
                on_change.clone(),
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
        // A drawn surface stops the pointer wherever no child takes it, also
        // when the pane hangs from a pass-through (`pointer-events: none`)
        // layer. A pane that draws nothing lets those points through.
        if !chromeless || self.painter.is_some() {
            shell = shell.hittable().with_layout(|l| {
                l.pointer_events = Some(PointerEventsSpec::Auto);
            });
        }
        if let Some(painter) = self.painter {
            shell.node_style_mut().painter = Some(painter);
        }
        let geometry = {
            let bounds = Arc::clone(&bounds);
            let snap = snap.clone();
            move || {
                let rect = rect.get();
                let content_height =
                    content_height
                        .filter(|content| content.follow.get())
                        .map(|content| {
                            let area = bounds.lock().unwrap().resolve();
                            let insets = snap.resolve_insets(rect, area);
                            content.limits(rect.y, area, insets)
                        });
                ShellGeometry {
                    rect,
                    content_height,
                }
            }
        };
        FloatingPaneRectWrite::write(&mut shell, untrack(&geometry));

        let mut shell_el = widget(shell)
            .prop::<ShellGeometry, FloatingPaneRectWrite>(geometry)
            .children(children);
        if let Some(follow) = height_follow {
            // Layout gave the shell its height: `rect` reads the box on
            // screen. Not a geometry the user gave, so `on_change` hears
            // nothing; layout already kept the box inside the bounds.
            shell_el = shell_el.on(move |size: &SizeChanged| {
                if !follow.get_untracked() || !size.height.is_finite() {
                    return;
                }
                let current = rect.get_untracked();
                if current.height != size.height {
                    rect.set(FloatingPaneRect {
                        height: size.height,
                        ..current
                    });
                }
            });
        }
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
    use nana_ui_runtime::view::text;
    use nana_ui_runtime::{AppContext, DocumentId, LayoutViewport};

    fn new_context() -> AppContext {
        let mut cx = AppContext::new();
        crate::register_builtins(&mut cx);
        cx
    }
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
        let mut cx = new_context();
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
        assert_eq!(shell_style.background_role(), None);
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
        let mut cx = new_context();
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
    fn a_corner_placed_apart_moves_its_grip_and_where_its_edges_start() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        let rect = signal(FloatingPaneRect::new(100.0, 80.0, 320.0, 240.0));
        let view = cx
            .mount_view_root(document, move || {
                let tab = widget(Stack::row(0.0).with_layout(|l| {
                    l.width = Some(LengthSpec::Px(120.0));
                    l.height = Some(LengthSpec::Px(30.0));
                }));
                let trailing = widget(Stack::row(0.0).hittable().with_layout(|l| {
                    l.width = Some(LengthSpec::Px(32.0));
                    l.height = Some(LengthSpec::Px(24.0));
                }));
                let pane = floating_pane(rect, text("Body"))
                    .viewport((800.0, 600.0))
                    .resize_edges(ResizeEdges::All)
                    .resize_handle_insets(30.0, 0.0, 0.0, 0.0)
                    .resize_handle_corner(WindowResizeEdge::NorthWest, 0.0, 0.0)
                    .chromeless(true)
                    .header_parts(tab, trailing)
                    .header_fill_drag(true);
                widget(Stack::fill_column(0.0)).children(pane).into_any()
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document, LayoutViewport::new(800.0, 600.0))
            .unwrap();
        cx.rebuild_hit_test(document);

        let shell = cx.world().node(view.roots()[0]).unwrap().children[0];
        let children = cx.world().node(shell).unwrap().children.clone();
        let handle = |edge: WindowResizeEdge| {
            let label = edge_label(edge);
            children
                .iter()
                .copied()
                .find(|id| {
                    cx.world()
                        .accessibility(*id)
                        .and_then(|a| a.label.as_deref().map(|l| l == label))
                        .unwrap_or(false)
                })
                .unwrap()
        };
        // The northwest grip sits on the tab's top-left corner, over the drag tab.
        assert_eq!(
            cx.pointer_target(document, 103.0, 83.0),
            Some(handle(WindowResizeEdge::NorthWest))
        );
        // The west edge runs up the tab's wall.
        assert_eq!(
            cx.pointer_target(document, 102.0, 95.0),
            Some(handle(WindowResizeEdge::West))
        );
        // The northeast corner stays at the body's top-right, below the shoulder.
        assert_eq!(
            cx.pointer_target(document, 417.0, 113.0),
            Some(handle(WindowResizeEdge::NorthEast))
        );
    }

    /// Fills the pane below its 28px header band and leaves the band empty.
    struct BodyOutlinePainter;

    impl Painter for BodyOutlinePainter {
        fn paint(&self, cx: &mut PaintContext<'_>) {
            let mut body = cx.bounds();
            body.y += 28.0;
            body.height -= 28.0;
            let mut path = PaintPath::new();
            path.rect(body);
            cx.fill_path(&path, PaintColor::Role(SemanticColorRole::Surface));
        }

        fn hit_painted_outline(&self) -> bool {
            true
        }

        fn paint_key(&self) -> u64 {
            1
        }
    }

    #[test]
    fn a_pane_stops_the_pointer_where_it_draws_a_surface() {
        use nana_ui_input::{
            InputModifiers, InputPayload, PointerId, PointerInput, PointerPhase, WheelInput,
            WheelUnit,
        };
        use nana_ui_runtime::HeadlessInput;

        // Empty content below a short text, and the header band's middle gap.
        let blank = (260.0, 240.0);
        let gap = (280.0, 90.0);
        let hits = |configure: fn(FloatingPane) -> FloatingPane| {
            let document = DocumentId::new(1).unwrap();
            let mut cx = new_context();
            let rect = signal(FloatingPaneRect::new(100.0, 80.0, 320.0, 240.0));
            let stage_ref = node_ref();
            let view = cx
                .mount_view_root(document, move || {
                    let stage = widget(Stack::fill_column(0.0).hittable()).node_ref(stage_ref);
                    let tab = widget(Stack::row(0.0).with_layout(|l| {
                        l.width = Some(LengthSpec::Px(90.0));
                        l.height = Some(LengthSpec::Px(28.0));
                    }));
                    let trailing = widget(Stack::row(0.0).with_layout(|l| {
                        l.width = Some(LengthSpec::Px(32.0));
                        l.height = Some(LengthSpec::Px(24.0));
                    }));
                    let pane = configure(
                        floating_pane(rect, text("Body"))
                            .viewport((800.0, 600.0))
                            .header_parts(tab, trailing),
                    );
                    let layer = widget(Stack::column(0.0).with_layout(|l| {
                        l.set_absolute_fill();
                        l.pointer_events = Some(PointerEventsSpec::None);
                    }))
                    .children(pane);
                    widget(Stack::fill_column(0.0))
                        .children((stage, layer))
                        .into_any()
                })
                .unwrap();
            cx.flush_reactive().unwrap();
            cx.layout_document(document, LayoutViewport::new(800.0, 600.0))
                .unwrap();
            cx.rebuild_hit_test(document);

            let stage = stage_ref.get_untracked().unwrap();
            let layer = cx.world().node(view.roots()[0]).unwrap().children[1];
            let shell = cx.world().node(layer).unwrap().children[0];
            let mut input = HeadlessInput::bind(&mut cx, document);
            // Whether the pane, not the stage behind it, gets a wheel turn
            // and a press there.
            let mut stops = |(x, y): (f32, f32)| {
                let mut hit = |payload| {
                    let hit = input.route(&mut cx, payload).unwrap().pointer_hit;
                    assert!(hit == Some(stage) || hit == Some(shell), "hit={hit:?}");
                    hit == Some(shell)
                };
                let wheeled = hit(InputPayload::Wheel(WheelInput {
                    pointer_id: PointerId(1),
                    x,
                    y,
                    delta_x: 0.0,
                    delta_y: -1.0,
                    unit: WheelUnit::Lines,
                    modifiers: InputModifiers::default(),
                }));
                let pressed = hit(InputPayload::Pointer(PointerInput::mouse(
                    PointerPhase::Down,
                    x,
                    y,
                )));
                hit(InputPayload::Pointer(PointerInput::mouse(
                    PointerPhase::Up,
                    x,
                    y,
                )));
                assert_eq!(wheeled, pressed);
                pressed
            };
            (stops(blank), stops(gap))
        };

        // The default rectangular surface covers the whole pane.
        assert_eq!(hits(|pane| pane), (true, true));
        // A painted silhouette covers what it paints; its cutout passes through.
        assert_eq!(
            hits(|pane| pane
                .chromeless(true)
                .painter(NodePainter::new(BodyOutlinePainter))),
            (true, false)
        );
        // Nothing drawn, nothing stopped.
        assert_eq!(hits(|pane| pane.chromeless(true)), (false, false));
    }

    #[test]
    fn header_fill_drag_routes_middle_gap_to_drag_surface_while_keeping_trailing_outside() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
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
    fn a_header_drag_that_leaves_the_drag_out_area_is_handed_over_once() {
        use nana_ui_input::PointerPhase;
        use nana_ui_runtime::HeadlessInput;

        for preview in [true, false] {
            let document = DocumentId::new(1).unwrap();
            let mut cx = new_context();
            let initial = FloatingPaneRect::new(400.0, 200.0, 340.0, 280.0);
            let rect = signal(initial);
            let enabled = signal(false);
            let reported = Arc::new(Mutex::new(Vec::new()));
            let left = Arc::new(Mutex::new(Vec::new()));
            let (on_change, on_drag_out) = (Arc::clone(&reported), Arc::clone(&left));
            cx.mount_view_root(document, move || {
                let pane = floating_pane(rect, text("Body"))
                    .viewport((1280.0, 800.0))
                    .min_size(220.0, 180.0)
                    .chromeless(true)
                    .drag_preview_transform(preview)
                    .on_change(move |next| on_change.lock().unwrap().push(next))
                    .on_drag_out(
                        move || {
                            enabled.get().then_some(LayoutBox {
                                x: 0.0,
                                y: 0.0,
                                width: 1280.0,
                                height: 800.0,
                            })
                        },
                        move |out| on_drag_out.lock().unwrap().push(out),
                    )
                    .header_parts(
                        widget(Stack::row(0.0).with_layout(|l| {
                            l.width = Some(LengthSpec::Px(110.0));
                            l.height = Some(LengthSpec::Px(30.0));
                        })),
                        widget(Stack::row(0.0)),
                    )
                    .header_fill_drag(true);
                widget(Stack::fill_column(0.0)).children(pane).into_any()
            })
            .unwrap();
            let drag = |cx: &mut AppContext, to: (f32, f32)| {
                cx.flush_reactive().unwrap();
                cx.layout_document(document, LayoutViewport::new(1280.0, 800.0))
                    .unwrap();
                cx.rebuild_hit_test(document);
                let at = rect.get_untracked();
                let press = (at.x + 60.0, at.y + 12.0);
                let mut input = HeadlessInput::bind(cx, document);
                input
                    .pointer(cx, PointerPhase::Down, press.0, press.1)
                    .unwrap();
                input.pointer(cx, PointerPhase::Move, to.0, to.1).unwrap();
                input
                    .pointer(cx, PointerPhase::Move, to.0 - 20.0, to.1)
                    .unwrap();
                input
                    .pointer(cx, PointerPhase::Up, to.0 - 20.0, to.1)
                    .unwrap();
                cx.flush_reactive().unwrap();
            };

            // Without an area the pane is clamped as usual.
            drag(&mut cx, (-30.0, 300.0));
            assert!(left.lock().unwrap().is_empty());
            assert!(
                rect.get_untracked().x < initial.x,
                "preview={preview} rect={:?}",
                rect.get_untracked()
            );

            rect.set(initial);
            reported.lock().unwrap().clear();
            enabled.set(true);
            drag(&mut cx, (-30.0, 300.0));
            assert_eq!(
                left.lock().unwrap().as_slice(),
                &[FloatingDragOut {
                    pointer: (-30.0, 300.0),
                    grab: (60.0, 12.0),
                }],
                "preview={preview}"
            );
            assert_eq!(rect.get_untracked(), initial, "preview={preview}");
            assert!(
                reported.lock().unwrap().iter().all(|next| *next == initial),
                "preview={preview}"
            );
        }
    }

    #[test]
    fn floating_pane_under_pointer_events_none_layer_drags_and_resizes_all_edges() {
        use nana_ui_input::PointerPhase;
        use nana_ui_runtime::HeadlessInput;

        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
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

        let r_se = drag_edge(
            r_s.x + r_s.width - 4.0,
            r_s.y + r_s.height - 4.0,
            30.0,
            20.0,
        );
        assert!((r_se.width - 480.0).abs() < 0.5, "se resize={r_se:?}");
        assert!((r_se.height - 370.0).abs() < 0.5, "se resize={r_se:?}");
    }

    #[test]
    fn snap_dragged_rect_enforces_envelope_insets_and_emits_safe_area_and_sibling_guides() {
        let bounds = LayoutBox {
            x: 12.0,
            y: 12.0,
            width: 1256.0,
            height: 776.0,
        };
        let min = (200.0, 160.0);
        // Side capsule attached on the left adds 48px outer inset.
        let insets = EnvelopeInsets::new(0.0, 0.0, 0.0, 48.0);
        let sibling = FloatingPaneRect::new(600.0, 200.0, 300.0, 260.0);

        // 1. Safe-area top-left corner snap (with envelope included: rect.x snaps to 12 + 48 = 60).
        let corner_cand = FloatingPaneRect::new(66.0, 18.0, 280.0, 220.0);
        let corner_snap = snap_dragged_rect(
            corner_cand,
            bounds,
            min,
            None,
            insets,
            &[sibling],
            DEFAULT_SNAP_THRESHOLD,
            DEFAULT_SNAP_GAP,
        );
        assert!((corner_snap.rect.x - 60.0).abs() < 0.01, "{corner_snap:?}");
        assert!((corner_snap.rect.y - 12.0).abs() < 0.01, "{corner_snap:?}");
        assert!((corner_snap.envelope.x - 12.0).abs() < 0.01);
        assert!(
            corner_snap
                .guides
                .iter()
                .any(|g| g.axis == SnapAxis::Vertical && g.kind == SnapKind::SafeAreaEdge),
            "expected vertical safe-area guide: {:?}",
            corner_snap.guides
        );
        assert!(
            corner_snap
                .guides
                .iter()
                .any(|g| g.axis == SnapAxis::Horizontal && g.kind == SnapKind::SafeAreaEdge),
            "expected horizontal safe-area guide: {:?}",
            corner_snap.guides
        );

        // 2. Sibling 12px gap snap + top flush alignment.
        // Sibling ends at 900; gap = 12 -> snapped envelope.x = 912 -> rect.x = 960.
        let gap_cand = FloatingPaneRect::new(965.0, 204.0, 240.0, 200.0);
        let gap_snap = snap_dragged_rect(
            gap_cand,
            bounds,
            min,
            None,
            insets,
            &[sibling],
            DEFAULT_SNAP_THRESHOLD,
            DEFAULT_SNAP_GAP,
        );
        assert!((gap_snap.rect.x - 960.0).abs() < 0.01, "{gap_snap:?}");
        assert!((gap_snap.rect.y - 200.0).abs() < 0.01, "{gap_snap:?}");
        assert!(
            gap_snap.guides.iter().any(|g| g.axis == SnapAxis::Vertical
                && g.kind == SnapKind::GapSpacing
                && (g.position - 912.0).abs() < 0.5),
            "expected 12px gap guide at x=912: {:?}",
            gap_snap.guides
        );
        assert!(
            gap_snap
                .guides
                .iter()
                .any(|g| g.axis == SnapAxis::Horizontal
                    && g.kind == SnapKind::FlushAlignment
                    && (g.position - 200.0).abs() < 0.5),
            "expected flush horizontal guide at y=200: {:?}",
            gap_snap.guides
        );
    }

    #[test]
    fn snap_resized_rect_snaps_moving_edge_to_sibling_gap() {
        let bounds = LayoutBox {
            x: 12.0,
            y: 12.0,
            width: 1256.0,
            height: 776.0,
        };
        let min = (180.0, 140.0);
        let start = FloatingPaneRect::new(100.0, 100.0, 260.0, 220.0);
        let sibling = FloatingPaneRect::new(500.0, 100.0, 280.0, 220.0);
        // Dragging East edge from x=360 by +124 -> x=484 (within 10px of 500 - 12 = 488).
        let res = snap_resized_rect(
            start,
            WindowResizeEdge::East,
            124.0,
            0.0,
            None,
            bounds,
            min,
            None,
            EnvelopeInsets::ZERO,
            &[sibling],
            DEFAULT_SNAP_THRESHOLD,
            DEFAULT_SNAP_GAP,
        );
        assert!((res.rect.width - 388.0).abs() < 0.01, "{res:?}");
        assert!(
            res.guides.iter().any(|g| g.axis == SnapAxis::Vertical
                && g.kind == SnapKind::GapSpacing
                && (g.position - 488.0).abs() < 0.5),
            "expected gap guide at x=488: {:?}",
            res.guides
        );
    }

    #[test]
    fn floating_pane_drag_preview_emits_and_clears_snap_guides_and_flips_dynamic_envelope() {
        use nana_ui_input::PointerPhase;
        use nana_ui_runtime::HeadlessInput;

        let mut cx = new_context();
        let document = DocumentId::new(1).unwrap();
        let rect = signal(FloatingPaneRect::new(180.0, 120.0, 280.0, 220.0));
        let bounds = LayoutBox {
            x: 12.0,
            y: 12.0,
            width: 1256.0,
            height: 776.0,
        };
        let guides: Signal<Vec<SnapGuide>> = signal(Vec::new());
        let targets = vec![FloatingPaneRect::new(600.0, 120.0, 240.0, 200.0)];
        let live_sides: Arc<Mutex<Vec<bool>>> = Arc::new(Mutex::new(Vec::new()));
        let live_sides_cb = Arc::clone(&live_sides);

        let _view = cx
            .mount_view_root(document, {
                let guides_cb = guides;
                let guides_view = guides;
                move || {
                    widget(Stack::fill_column(0.0)).children((
                        floating_pane(rect, widget(Stack::column(0.0)).children(text("Snap Body")))
                            .safe_area(bounds)
                            .min_size(200.0, 160.0)
                            .drag_preview_transform(true)
                            .header(widget(Stack::row(0.0).with_layout(|l| {
                                l.width = Some(LengthSpec::Px(280.0));
                                l.height = Some(LengthSpec::Px(30.0));
                            })))
                            .snap_targets(targets.clone())
                            .envelope_for_rect(|r, b| {
                                // Flip exterior 48px wing to right if left edge doesn't fit it.
                                if r.x - b.x < 48.0 {
                                    EnvelopeInsets::new(0.0, 48.0, 0.0, 0.0)
                                } else {
                                    EnvelopeInsets::new(0.0, 0.0, 0.0, 48.0)
                                }
                            })
                            .on_drag_preview(move |preview_rect| {
                                live_sides_cb
                                    .lock()
                                    .unwrap()
                                    .push(preview_rect.x - bounds.x < 48.0);
                            })
                            .on_snap_guides(move |next| {
                                guides_cb.set(next);
                            }),
                        snap_guides_overlay(guides_view),
                    ))
                }
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document, LayoutViewport::new(1280.0, 800.0))
            .unwrap();
        cx.rebuild_hit_test(document);

        let mut input = HeadlessInput::bind(&mut cx, document);
        // Drag near sibling flush-top & 12px-left (sibling left=600, gap=12 -> right edge=588 -> rect.x=308).
        let x0 = 190.0;
        let y0 = 128.0;
        input.pointer(&mut cx, PointerPhase::Down, x0, y0).unwrap();
        input
            .pointer(&mut cx, PointerPhase::Move, x0 + 123.0, y0 + 2.0)
            .unwrap();
        cx.flush_reactive().unwrap();
        assert!(
            !guides.get_untracked().is_empty(),
            "snap guides must be active mid-drag"
        );
        // Now drag far left so left wing flips right and rect.x snaps to bounds.x (12).
        input
            .pointer(&mut cx, PointerPhase::Move, x0 - 166.0, y0 + 2.0)
            .unwrap();
        cx.flush_reactive().unwrap();
        assert!(
            live_sides.lock().unwrap().iter().any(|&flipped| flipped),
            "dynamic envelope resolver must allow left->right flip near left safe edge"
        );
        input
            .pointer(&mut cx, PointerPhase::Up, x0 - 166.0, y0 + 2.0)
            .unwrap();
        cx.flush_reactive().unwrap();

        assert!(
            guides.get_untracked().is_empty(),
            "snap guides must clear on pointer release"
        );
        assert!((rect.get_untracked().x - 12.0).abs() < 0.01);
        assert!((rect.get_untracked().y - 120.0).abs() < 0.01);
    }

    #[test]
    fn floating_pane_reactive_default_rect_updates_home_and_header_double_click_reset() {
        use nana_ui_input::PointerPhase;
        use nana_ui_runtime::HeadlessInput;

        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        let rect = signal(FloatingPaneRect::new(220.0, 180.0, 320.0, 240.0));
        let first_default = FloatingPaneRect::new(20.0, 300.0, 368.0, 400.0);
        let second_default = FloatingPaneRect::new(892.0, 420.0, 368.0, 280.0);
        let default_rect = signal(first_default);
        let safe = LayoutBox {
            x: 20.0,
            y: 48.0,
            width: 1240.0,
            height: 698.0,
        };
        let view = cx
            .mount_view_root(document, move || {
                floating_pane(rect, text("Body"))
                    .default_rect(default_rect)
                    .safe_area(safe)
                    .min_size(180.0, 140.0)
                    .max_size(640.0, 600.0)
                    .resize_edges(ResizeEdges::All)
                    .header(widget(Stack::row(0.0).with_layout(|l| {
                        l.width = Some(LengthSpec::Fill);
                        l.height = Some(LengthSpec::Px(28.0));
                    })))
                    .into_any()
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document, LayoutViewport::new(1280.0, 800.0))
            .unwrap();

        let shell_id = view.roots()[0];
        let shell_children = cx.world().node(shell_id).unwrap().children.clone();
        let drag_surface = shell_children[0];
        let se_handle = *shell_children.last().unwrap();

        // Update the reactive default_rect after mount and verify Home resets to the new rect.
        default_rect.set(second_default);
        cx.flush_reactive().unwrap();
        cx.focus_node(document, se_handle).unwrap();
        let home = KeyInput::named("Home", "Home", KeyState::Pressed, InputModifiers::default());
        assert!(cx.dispatch_focused_key(document, &home));
        assert_eq!(rect.get_untracked(), second_default);

        // Move rect away, switch default_rect back to first_default, and verify header double-click resets.
        rect.set(FloatingPaneRect::new(340.0, 160.0, 410.0, 300.0));
        default_rect.set(first_default);
        cx.flush_reactive().unwrap();
        cx.layout_document(document, LayoutViewport::new(1280.0, 800.0))
            .unwrap();
        cx.rebuild_hit_test(document);
        let header_box = cx.world().layout_box(drag_surface).unwrap();
        let hx = header_box.x + header_box.width * 0.5;
        let hy = header_box.y + header_box.height * 0.5;
        let mut input = HeadlessInput::bind(&mut cx, document);
        for _ in 0..2 {
            input.pointer(&mut cx, PointerPhase::Down, hx, hy).unwrap();
            input.pointer(&mut cx, PointerPhase::Up, hx, hy).unwrap();
        }
        assert_eq!(rect.get_untracked(), first_default);
    }

    /// What a following pane's test reads back.
    struct Following {
        rect: Signal<FloatingPaneRect>,
        follow: Signal<bool>,
        count: Signal<usize>,
        reported: Arc<Mutex<Vec<FloatingPaneRect>>>,
        shell: StableNodeId,
    }

    /// A pane whose height follows its content, inside a 960×`height` stage
    /// that is also its bounds: a 28px header over a scroll view of `count`
    /// 40px rows (up to 10), following between 60 and 300 while the user
    /// may resize it up to 600.
    fn following_pane(
        cx: &mut AppContext,
        document: DocumentId,
        start: FloatingPaneRect,
        count: usize,
        height: f32,
    ) -> Following {
        use nana_ui_runtime::{ScrollAxes, ScrollView};
        let rect = signal(start);
        let follow = signal(true);
        let count = signal(count);
        let reported = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&reported);
        let safe = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 960.0,
            height,
        };
        let view = cx
            .mount_view_root(document, move || {
                let rows: Vec<AnyView> = (0..10)
                    .map(|at| {
                        widget(Stack::column(0.0).with_layout(|l| {
                            l.width = Some(LengthSpec::Fill);
                            l.height = Some(LengthSpec::Px(40.0));
                        }))
                        .visible(move || count.get() > at)
                        .into_any()
                    })
                    .collect();
                // Fills the pane the usual way: inside a box whose height
                // comes from its content, `Fill` reads as the content.
                let body = widget(ScrollView::new(ScrollAxes::Vertical).with_layout(|l| {
                    l.width = Some(LengthSpec::Fill);
                    l.height = Some(LengthSpec::Fill);
                    l.flex_grow = Some(1.0);
                    l.min_height = Some(LengthSpec::Px(0.0));
                }))
                .children(widget(Stack::column(0.0).width(LengthSpec::Fill)).children(rows));
                let pane = floating_pane(rect, body)
                    .safe_area(safe)
                    .min_size(180.0, 60.0)
                    .max_size(640.0, 600.0)
                    .resize_edges(ResizeEdges::All)
                    .header(widget(Stack::row(0.0).with_layout(|l| {
                        l.width = Some(LengthSpec::Fill);
                        l.height = Some(LengthSpec::Px(28.0));
                    })))
                    .height_from_content(follow, 60.0, 300.0)
                    .on_change(move |next| heard.lock().unwrap().push(next));
                widget(Stack::column(0.0).with_layout(move |l| {
                    l.width = Some(LengthSpec::Px(960.0));
                    l.height = Some(LengthSpec::Px(height));
                }))
                .children(pane)
                .into_any()
            })
            .unwrap();
        let stage = view.roots()[0];
        let shell = cx.world().node(stage).unwrap().children[0];
        settle(cx, document);
        Following {
            rect,
            follow,
            count,
            reported,
            shell,
        }
    }

    /// Lays out until the rect stops taking the height layout gave.
    fn settle(cx: &mut AppContext, document: DocumentId) {
        for _ in 0..4 {
            cx.flush_reactive().unwrap();
            cx.layout_document(document, LayoutViewport::new(960.0, 720.0))
                .unwrap();
        }
        cx.flush_reactive().unwrap();
    }

    #[test]
    fn a_following_pane_is_as_tall_as_its_content_and_scrolls_past_its_max() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        // Taller than one row needs: the content, not this, decides.
        let start = FloatingPaneRect::new(100.0, 80.0, 300.0, 240.0);
        let pane = following_pane(&mut cx, document, start, 1, 720.0);
        let shell_box = |cx: &AppContext| cx.world().layout_box(pane.shell).unwrap();

        // One row: header and row inside the hairline, nothing under them;
        // `rect` reads the box on screen.
        assert_eq!(shell_box(&cx).height, 70.0);
        assert_eq!(
            pane.rect.get_untracked(),
            FloatingPaneRect {
                height: 70.0,
                ..start
            }
        );

        // More rows: taller, in place.
        pane.count.set(4);
        settle(&mut cx, document);
        assert_eq!(shell_box(&cx).height, 190.0);
        assert_eq!(shell_box(&cx).y, 80.0);
        assert_eq!(pane.rect.get_untracked().height, 190.0);

        // Past its own max (not the larger one the user may resize to):
        // the pane stops there and its scroll view scrolls.
        pane.count.set(10);
        settle(&mut cx, document);
        assert_eq!(shell_box(&cx).height, 300.0);
        let content = cx.world().node(pane.shell).unwrap().children[1];
        let scroll = cx.world().node(content).unwrap().children[0];
        assert_eq!(cx.world().layout_box(scroll).unwrap().height, 270.0);

        // Fewer again: it shrinks back.
        pane.count.set(2);
        settle(&mut cx, document);
        assert_eq!(pane.rect.get_untracked().height, 110.0);

        // None of that was the user's doing.
        assert!(pane.reported.lock().unwrap().is_empty());
    }

    #[test]
    fn a_following_pane_low_in_its_bounds_stops_at_their_bottom() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        let start = FloatingPaneRect::new(100.0, 300.0, 300.0, 70.0);
        let pane = following_pane(&mut cx, document, start, 1, 400.0);
        assert_eq!(cx.world().layout_box(pane.shell).unwrap().height, 70.0);

        // Five rows want 230; 100 are left below its top. Laid out there,
        // in the same pass: it stays put and scrolls.
        pane.count.set(5);
        cx.flush_reactive().unwrap();
        cx.layout_document(document, LayoutViewport::new(960.0, 720.0))
            .unwrap();
        let shell = cx.world().layout_box(pane.shell).unwrap();
        assert_eq!((shell.y, shell.height), (300.0, 100.0));
        settle(&mut cx, document);
        assert_eq!(
            pane.rect.get_untracked(),
            FloatingPaneRect {
                height: 100.0,
                ..start
            }
        );
    }

    #[test]
    fn resizing_the_height_by_hand_stops_it_following_and_reset_restores_it() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = new_context();
        let start = FloatingPaneRect::new(100.0, 80.0, 300.0, 240.0);
        let pane = following_pane(&mut cx, document, start, 2, 720.0);
        assert_eq!(pane.rect.get_untracked().height, 110.0);
        let handles = cx.world().node(pane.shell).unwrap().children.clone();
        // `ResizeEdges::All` lists N, S, W, E, then the corners.
        let handle = |edge: WindowResizeEdge| {
            let at = ResizeEdges::All
                .list()
                .iter()
                .position(|&listed| listed == edge)
                .unwrap();
            handles[2 + at]
        };
        let key = |name: &'static str| {
            KeyInput::named(name, name, KeyState::Pressed, InputModifiers::default())
        };

        // Wider: the height still follows, and the user's width is reported.
        cx.focus_node(document, handle(WindowResizeEdge::East))
            .unwrap();
        assert!(cx.dispatch_focused_key(document, &key("ArrowRight")));
        assert!(pane.follow.get_untracked());
        settle(&mut cx, document);
        assert_eq!(pane.rect.get_untracked().height, 110.0);
        assert_eq!(
            *pane.reported.lock().unwrap(),
            [FloatingPaneRect {
                width: 316.0,
                height: 110.0,
                ..start
            }]
        );

        // Taller by hand: the size the user gave wins over the content.
        cx.focus_node(document, handle(WindowResizeEdge::South))
            .unwrap();
        assert!(cx.dispatch_focused_key(document, &key("ArrowDown")));
        assert!(!pane.follow.get_untracked());
        settle(&mut cx, document);
        let explicit = pane.rect.get_untracked().height;
        assert_eq!(explicit, 126.0);
        assert_eq!(cx.world().layout_box(pane.shell).unwrap().height, explicit);
        pane.count.set(5);
        settle(&mut cx, document);
        assert_eq!(pane.rect.get_untracked().height, explicit);
        assert_eq!(cx.world().layout_box(pane.shell).unwrap().height, explicit);

        // Reset: back to following.
        assert!(cx.dispatch_focused_key(document, &key("Home")));
        assert!(pane.follow.get_untracked());
        settle(&mut cx, document);
        assert_eq!(pane.rect.get_untracked().height, 230.0);
    }

    #[test]
    fn floating_pane_stack_manages_z_order_pins_eviction_and_minimize() {
        let mut stack = FloatingPaneStack::with_max_open(Some(2));
        assert!(stack.open("a").is_empty());
        assert!(stack.open("b").is_empty());
        assert_eq!(stack.z_order(), &["a", "b"]);
        assert_eq!(stack.z_index_for(&"a", 100, 10), Some(100));
        assert_eq!(stack.z_index_for(&"b", 100, 10), Some(110));

        // Pin `"a"`, bring `"a"` or open `"c"` -> `"b"` is evicted instead of `"a"`.
        stack.set_pinned("a", true);
        let evicted = stack.open("c");
        assert_eq!(evicted, vec!["b"]);
        assert_eq!(stack.z_order(), &["a", "c"]);
        assert_eq!(stack.topmost(), Some(&"c"));
        assert_eq!(stack.topmost_unpinned(), Some(&"c"));

        // Minimize `"c"` and restore it.
        assert!(stack.minimize("c"));
        assert_eq!(stack.minimized_order(), &["c"]);
        assert!(!stack.is_open(&"c"));
        assert!(stack.is_minimized(&"c"));
        assert_eq!(stack.topmost_unpinned(), None);

        assert_eq!(stack.restore_minimized(&"c"), Some(vec![]));
        assert_eq!(stack.z_order(), &["a", "c"]);
        assert!(!stack.is_minimized(&"c"));
    }

    #[test]
    fn geometry_memory_expands_and_restores_anchored_edit_width() {
        let bounds = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 1000.0,
            height: 700.0,
        };
        let insets = EnvelopeInsets::default();
        let initial = FloatingPaneRect::new(660.0, 80.0, 300.0, 420.0);
        let mut mem = FloatingPaneGeometryMemory::default();
        mem.record_drag(initial);
        assert!(mem.user_positioned);

        // Right-side pane anchors its right edge (`960.0`) when widening to `440.0`.
        let widened = mem.enter_edit_width(initial, 440.0, bounds, (240.0, 160.0), None, insets);
        assert_eq!(widened.width, 440.0);
        assert_eq!(widened.x + widened.width, 960.0);

        let restored = mem
            .exit_edit_width(widened, bounds, (240.0, 160.0), None, insets)
            .unwrap();
        assert_eq!(restored.width, 300.0);
        assert_eq!(restored.x, 660.0);
    }

    #[test]
    fn geometry_memory_restores_along_the_edge_it_kept_across_the_center() {
        let bounds = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 1000.0,
            height: 700.0,
        };
        let insets = EnvelopeInsets::default();
        // Left of the center, it keeps its left edge; widened, its center
        // lies right of the center, yet it narrows back to where it was.
        let initial = FloatingPaneRect::new(300.0, 80.0, 300.0, 420.0);
        let mut mem = FloatingPaneGeometryMemory::default();
        let widened = mem.enter_edit_width(initial, 600.0, bounds, (0.0, 0.0), None, insets);
        assert_eq!((widened.x, widened.width), (300.0, 600.0));
        assert_eq!(mem.edit_kept_edge, Some(HorizontalEdge::Left));
        let restored = mem
            .exit_edit_width(widened, bounds, (0.0, 0.0), None, insets)
            .unwrap();
        assert_eq!((restored.x, restored.width), (300.0, 300.0));
        assert_eq!(mem.edit_kept_edge, None);

        // Narrowed by hand while widened, closing never widens it.
        mem.enter_edit_width(initial, 600.0, bounds, (0.0, 0.0), None, insets);
        let narrowed = FloatingPaneRect::new(300.0, 80.0, 250.0, 420.0);
        let restored = mem
            .exit_edit_width(narrowed, bounds, (0.0, 0.0), None, insets)
            .unwrap();
        assert_eq!(restored.width, 250.0);
    }

    /// Too wide for the side it grows to, a pane is pushed back over its kept
    /// edge; narrowed, it stands where it stood, unless it was moved since.
    #[test]
    fn a_pane_pushed_back_as_it_widened_returns_where_it_stood() {
        let bounds = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 1000.0,
            height: 700.0,
        };
        let (none, insets) = ((0.0, 0.0), EnvelopeInsets::default());
        let initial = FloatingPaneRect::new(300.0, 80.0, 300.0, 420.0);
        let mut mem = FloatingPaneGeometryMemory::default();
        let widened = mem.enter_edit_width(initial, 800.0, bounds, none, None, insets);
        assert_eq!((widened.x, widened.width), (200.0, 800.0));
        // Wider still, it remembers the first place.
        let widened = mem.enter_edit_width(widened, 900.0, bounds, none, None, insets);
        assert_eq!((widened.x, widened.width), (100.0, 900.0));
        assert_eq!(mem.before_edit(widened), Some(initial));
        let restored = mem.exit_edit_width(widened, bounds, none, None, insets);
        assert_eq!(restored, Some(initial));
        assert_eq!((mem.edit_moved, mem.before_edit(initial)), (None, None));

        let widened = mem.enter_edit_width(initial, 800.0, bounds, none, None, insets);
        let moved = FloatingPaneRect {
            x: 150.0,
            ..widened
        };
        mem.record_drag(moved);
        let restored = mem.exit_edit_width(moved, bounds, none, None, insets);
        assert_eq!(
            restored.map(|rect| (rect.x, rect.width)),
            Some((150.0, 300.0))
        );
    }
}
