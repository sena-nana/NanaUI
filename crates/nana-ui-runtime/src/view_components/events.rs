use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::{RovingEdge, ScrollOffset, StableNodeId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activate;

/// Asks the window host to run a window action: minimize, maximize or
/// restore, close, or drag the window this node's document is in.
///
/// An [`crate::AppContext`] keeps what is emitted until the host takes it
/// ([`crate::AppContext::take_window_chrome_requests`]), so a control needs no
/// window handle. The custom buttons of a title bar emit it on [`Activate`];
/// an application's own button does the same from its handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowChromeRequested(pub nana_ui_core::WindowChromeAction);

/// A request for a node's context menu: a secondary (right) pointer press,
/// or its keyboard equivalent, delivered to the nearest handler at or above
/// the target.
///
/// The framework opens nothing: whether a menu appears, and what is in it, is
/// the application's call. For a pointer press `target` is the node actually
/// hit, which may be a descendant of the handler's own node, and `x` / `y`
/// are the window point.
///
/// The keyboard raises it on the focused node, with `keyboard` set and `x` /
/// `y` at the centre of that node's box: the `ContextMenu` key or Shift+F10
/// on any focused node, and ArrowUp / ArrowDown on a focused popup trigger
/// ([`AccessibilityState::has_popup`]), whenever the focused control did not
/// claim the key itself. An application that opens a menu for a keyboard
/// request moves focus into it; one opened by the pointer leaves focus where
/// it is.
///
/// `focus` says where that focus goes when the key named it, after the
/// WAI-ARIA menu button: ArrowDown asks for the first item
/// ([`RovingEdge::Start`]), ArrowUp for the last ([`RovingEdge::End`]). The
/// `ContextMenu` key, Shift+F10 and a host's own gesture leave it `None` and
/// the application picks (usually the first item); a pointer press always
/// leaves it `None`. [`crate::AppContext::focus_roving_edge`] focuses that
/// end of the menu's [`crate::RovingFocusGroup`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SecondaryPress {
    pub target: StableNodeId,
    pub x: f32,
    pub y: f32,
    /// Raised by the keyboard rather than a pointer button.
    pub keyboard: bool,
    /// The end of the menu the key asked to focus: `Start` for ArrowDown,
    /// `End` for ArrowUp on a popup trigger; `None` otherwise.
    pub focus: Option<RovingEdge>,
}

/// The pointer entered (`hovered`) or left this node's subtree.
///
/// Only nodes with a handler for it receive it, innermost first, so a row can
/// reveal its own tools on hover without becoming a component. Moving between
/// two descendants of the same node does not repeat it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointerHoverChanged {
    pub hovered: bool,
}

/// The pointer moved over this node's subtree, at `x` / `y` in the node's
/// own layout px (its border box's top-left is `0, 0`).
///
/// Only nodes with a handler for it receive it, innermost first, the same
/// nodes [`PointerHoverChanged`] calls hovered; leaving is told by that event
/// alone. A move on something that floats over the page (an open menu, a
/// dialog in an overlay host) goes to nodes inside it only. While a node
/// holds the pointer's capture (a drag), the nodes enclosing it keep hearing
/// moves, and the point may lie outside them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerMoved {
    pub x: f32,
    pub y: f32,
}

/// Where a [`PointerDragged`] gesture is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PointerDragPhase {
    /// The press moved past the slop: the node holds the pointer's capture
    /// (or, when the node takes no pointer itself, the control the press
    /// landed on does), and that control is no longer pressed and will not
    /// activate. Carries the press point, with no delta.
    Started,
    /// The pointer moved while the drag holds it.
    Moved,
    /// The button was released.
    Ended,
    /// The press was cancelled or the node lost the capture; nothing the
    /// drag did should be kept as if it were finished.
    Cancelled,
}

/// A primary-button drag that began in this node's subtree.
///
/// Only the innermost node with a handler for it under the press hears it. A
/// press that never travels past the slop is an ordinary press: it focuses,
/// activates and opens what it always did, and raises nothing. One that does
/// becomes this node's drag: `Started`, a `Moved` per sample (the crossing
/// sample included), then `Ended` on release or `Cancelled`. A press another
/// control already took for a gesture of its own (a slider, a text caret, a
/// scrollbar) does not become a drag.
///
/// `x` / `y` are in the node's own layout px and may lie outside it while the
/// drag holds the pointer; `dx` / `dy` are the travel from the press point
/// in logical px as the window measures it, so a node that moves while it is
/// dragged (a handle following its value) does not change them.
/// `window_x` / `window_y` are the pointer in the window's logical px, for
/// asking where on the window it is rather than how far it went.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerDragged {
    pub phase: PointerDragPhase,
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
    pub window_x: f32,
    pub window_y: f32,
    pub modifiers: nana_ui_input::InputModifiers,
}

/// The primary button, or a finger, pressed this node's subtree, at `x` / `y`
/// in the node's own layout px.
///
/// Raised as the press lands, before it is known whether it becomes a drag,
/// a scroll or a click. Only the innermost node with a handler hears it, and
/// only a press that is its to have: a control between the pressed node and
/// this one that activates (a button, a menu trigger) keeps its own, as does
/// one that took the press for a gesture (a slider, a text caret, a
/// scrollbar). A press that closed a floating overlay, or that only brought
/// the window to the front, reaches nothing.
///
/// `click_count` counts presses in quick succession at about the same spot,
/// this one included: 1 for a single press, 2 for the second of a double
/// click. Both are raised, so a single click's work is undone or held back by
/// the application when a double click means something else.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerPressed {
    pub x: f32,
    pub y: f32,
    pub click_count: u8,
    pub pointer_type: nana_ui_input::PointerType,
    pub modifiers: nana_ui_input::InputModifiers,
}

/// The wheel turned, or two fingers slid on a touchpad, over this node's
/// subtree, at `x` / `y` in the node's own layout px.
///
/// Nodes with a handler are asked innermost first, before anything scrolls.
/// One that uses the turn calls [`Self::take`]: no node further out hears it
/// and nothing scrolls. A turn nobody takes scrolls as if there were no
/// handler, so a view that zooms only while Control is held takes only those.
/// A control that uses the wheel itself (a chart, an open menu) comes first
/// and is not asked for it.
#[derive(Debug, Clone)]
pub struct WheelTurned {
    pub x: f32,
    pub y: f32,
    /// In `unit`, as the host reports it: positive when the content would
    /// move right / down. The system's lines per notch are not applied, they
    /// are for scrolling.
    pub delta_x: f32,
    pub delta_y: f32,
    /// `Lines` for a wheel's notches, `Pixels` for a touchpad or a precise
    /// wheel.
    pub unit: nana_ui_input::WheelUnit,
    pub modifiers: nana_ui_input::InputModifiers,
    pub(crate) taken: Arc<AtomicBool>,
}

impl WheelTurned {
    /// Uses this turn up: nothing scrolls and no node further out hears it.
    pub fn take(&self) {
        self.taken.store(true, Ordering::Relaxed);
    }
}

/// Two fingers moving over this node's subtree, or a touchpad pinch over it:
/// a pan and a zoom in one.
///
/// Only the innermost node with a handler for it that holds both fingers
/// hears it: `Started` when the second finger lands, a `Moved` per sample,
/// then `Ended` when either finger lifts, or `Cancelled`. From `Started` the
/// first finger's press is over and activates nothing, and what is left of
/// the touch after `Ended` presses, drags and scrolls nothing. A finger that
/// already scrolls, or that another control took (a slider, a scrollbar),
/// keeps doing that, and the second one makes no gesture.
///
/// `x` / `y` are the point between the fingers in the node's own layout px;
/// a touchpad's is the pointer. `dx` / `dy` are that point's travel since
/// `Started` in logical px as the window measures it, always 0 on a
/// touchpad, whose pan arrives as wheel deltas. `scale` is relative to
/// `Started`: 2 when the fingers are twice as far apart.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerPinched {
    pub phase: PointerDragPhase,
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
    pub scale: f32,
    pub modifiers: nana_ui_input::InputModifiers,
}

/// Keyboard focus entered (`focused`) or left this node's subtree.
///
/// Only nodes with a handler for it receive it, innermost first. Moving focus
/// between two descendants of the same node does not repeat it. A row that
/// reveals its tools on [`PointerHoverChanged`] reveals them on this too, so
/// Tab can reach them. A listener being updated when focus moves hears it
/// once its update finishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusWithinChanged {
    pub focused: bool,
}

/// Platform file drag resolved onto a registered drop target.
///
/// The framework picks the innermost accepting node and paints hover chrome.
/// Opening, attaching, or rejecting the paths stays the application's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileDropEvent {
    Hovered {
        paths: Arc<[PathBuf]>,
        effect: nana_ui_core::DropEffect,
    },
    Dropped {
        paths: Arc<[PathBuf]>,
        effect: nana_ui_core::DropEffect,
    },
    Left,
}

/// Typed drag-and-drop lifecycle event emitted on a registered drop target for
/// both internal (`DragSource` / `DropKind::Custom`) and external sessions
/// (`FileDrag` / `DropKind::Files`, `DataDrag` / `DropKind::Data`).
///
/// A data drag's `transfer` only lists the offered formats until `Dropped`,
/// whose `transfer` holds the bytes of those that arrived.
#[derive(Debug, Clone)]
pub enum DragDropEvent {
    Entered {
        session: nana_ui_core::DragSessionId,
        kind: nana_ui_core::DropKind,
        transfer: nana_ui_core::DataTransfer,
        effect: nana_ui_core::DropEffect,
        x: f32,
        y: f32,
        modifiers: nana_ui_input::InputModifiers,
    },
    Moved {
        session: nana_ui_core::DragSessionId,
        kind: nana_ui_core::DropKind,
        transfer: nana_ui_core::DataTransfer,
        effect: nana_ui_core::DropEffect,
        x: f32,
        y: f32,
        modifiers: nana_ui_input::InputModifiers,
    },
    Left {
        session: nana_ui_core::DragSessionId,
    },
    Dropped {
        session: nana_ui_core::DragSessionId,
        kind: nana_ui_core::DropKind,
        transfer: nana_ui_core::DataTransfer,
        effect: nana_ui_core::DropEffect,
        x: f32,
        y: f32,
        modifiers: nana_ui_input::InputModifiers,
    },
}

/// Typed drag lifecycle event emitted on the originating `DragSource` node.
#[derive(Debug, Clone)]
pub enum DragSourceEvent {
    Started {
        session: nana_ui_core::DragSessionId,
        kind: nana_ui_core::DropKind,
        allowed_effects: nana_ui_core::DropEffects,
    },
    Updated {
        session: nana_ui_core::DragSessionId,
        target: Option<StableNodeId>,
        effect: Option<nana_ui_core::DropEffect>,
        x: f32,
        y: f32,
    },
    Finished {
        session: nana_ui_core::DragSessionId,
        target: StableNodeId,
        effect: nana_ui_core::DropEffect,
    },
    Cancelled {
        session: nana_ui_core::DragSessionId,
        reason: nana_ui_core::DragCancelReason,
    },
}

/// Enter submission from an editable single-line input, excluding IME preedit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSubmitted {
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextChanged {
    pub value: crate::TextValue,
    pub selection: crate::TextSelection,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableCellFocused {
    pub row: usize,
    pub column: usize,
    pub cell: StableNodeId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToggleChanged {
    pub checked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollAxes {
    Horizontal,
    Vertical,
    Both,
}

impl ScrollAxes {
    pub fn horizontal(self) -> bool {
        matches!(self, Self::Horizontal | Self::Both)
    }

    pub fn vertical(self) -> bool {
        matches!(self, Self::Vertical | Self::Both)
    }

    pub fn covers(self, axis: nana_ui_core::ScrollbarAxis) -> bool {
        match axis {
            nana_ui_core::ScrollbarAxis::Horizontal => self.horizontal(),
            nana_ui_core::ScrollbarAxis::Vertical => self.vertical(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollChanged {
    pub offset: crate::ScrollOffset,
}

/// A layout pass finished a `ScrollView` that asked to be told (rows that
/// measure themselves read their laid-out heights now).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollLaidOut;

/// A `Text` with a line clamp now shows all of its lines (`false`) or cut
/// some (`true`): a "more" control appears only while the text is clamped.
/// Sent after text shaping, when the answer changes, and only to texts that
/// listen for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextClamped {
    pub clamped: bool,
}

/// A node's laid-out box changed size: its first layout, a window resize, a
/// sibling that grew. Sent after the layout pass, only when the size changed,
/// and only to nodes that listen for it — the width a container was actually
/// given, for picking a two-column or a stacked arrangement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SizeChanged {
    pub width: f32,
    pub height: f32,
}

/// A layout pass gave a `ScrollView` a viewport of a new size: the first
/// layout, a window resize. Virtualized content widens or narrows its window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollViewportChanged {
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayChanged {
    pub active: Option<StableNodeId>,
}

/// Logical dismissal starts now; the host retains this root until its exit finishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayClosing {
    pub root: StableNodeId,
}

/// The user asked a modal surface to close: Escape, a press outside it, or
/// its close button (`trigger`). Emitted on the `Dialog`, `ConfirmDialog` or
/// `Drawer` itself, before its `close_policy` is applied. A policy that lets
/// that gesture close it closes it right after, and its host emits
/// [`OverlayClosing`]; one that does not leaves it open, for the application
/// to close or keep. [`nana_ui_core::DialogClosePolicy::requests_only`] leaves
/// every gesture to the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialogCloseRequested {
    pub trigger: nana_ui_core::DialogCloseTrigger,
}

/// The host opened or closed a modal surface, and its `open` now says so.
/// Emitted on the `Dialog`, `ConfirmDialog` or `Drawer` itself when the
/// host made the change, not the application's own write of `open`: a close
/// gesture its policy allows, `dismiss_overlay`, `activate_overlay`, another
/// overlay of the host opening in its place, or the surface being parked. A
/// view's `.model(signal)` writes it back into the signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialogToggled {
    pub open: bool,
}

/// Reported after the committed numeric value changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumberChanged {
    pub value: f64,
}

/// The value a drag across a [`crate::NumberInput`] shows while it lasts:
/// a preview, not a commit. The drag ends with one [`NumberChanged`] when
/// it moved the value, or with this event carrying the value it started
/// from when Escape or a lost pointer cancelled it. Its start and end are
/// [`crate::ScrubDragging`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumberScrubbing {
    pub value: f64,
}

/// Every value the range shows, including a drag or keyboard step in flight.
/// Observe this for live previews.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeInput {
    pub value: f64,
}

/// A pointer drag on the range began (`true`) or ended (`false`), after the
/// [`RangeChanged`] a release commits, or the [`RangeInput`] a cancel
/// restores. Keyboard and accessibility steps are not drags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeDragging {
    pub dragging: bool,
}

/// A committed value: pointer release, a keyboard step, an accessibility
/// `SetValue` or [`crate::AppContext::set_range_value`]. A drag emits it once,
/// on release, and only when the value moved; a cancelled drag never does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeChanged {
    pub value: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeAdjustment {
    Decrement,
    Increment,
    PageDecrement,
    PageIncrement,
    Minimum,
    Maximum,
}

impl RangeAdjustment {
    /// The step a key asks of a focused value control: the arrows, Page Up /
    /// Down, Home and End.
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "ArrowLeft" | "ArrowDown" => Some(Self::Decrement),
            "ArrowRight" | "ArrowUp" => Some(Self::Increment),
            "PageDown" => Some(Self::PageDecrement),
            "PageUp" => Some(Self::PageIncrement),
            "Home" => Some(Self::Minimum),
            "End" => Some(Self::Maximum),
            _ => None,
        }
    }
}

/// A scroll offset changed through wheel or scrollbar input, never layout
/// clamping, anchoring, or programmatic scrolling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UserScroll {
    pub offset: ScrollOffset,
    /// Within two logical pixels of the vertical end in the current layout.
    pub at_end: bool,
}

/// A press on a list item or a selection key while focus is inside a
/// selection-active [`crate::List`] asked for the selection to change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListSelectionRequested {
    pub item: StableNodeId,
    pub gesture: nana_ui_core::SelectionGesture,
    pub step: Option<nana_ui_core::SelectionStep>,
}
