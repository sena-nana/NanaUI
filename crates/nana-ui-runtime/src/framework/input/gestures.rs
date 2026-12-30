//! Pointer gestures a view hears without becoming a component: where the
//! pointer is over a node ([`PointerMoved`]) and a press dragged past the
//! slop ([`PointerDragged`]).
//!
//! Both cost nothing until some node listens for them. A drag takes over a
//! press only once it travels past [`DRAG_SLOP`]: until then the press is the
//! ordinary one, focusing and activating what it always did. From the drag's
//! start the press is released, so the control it began on shows no pressed
//! state and the release activates nothing, and the pointer is captured: by
//! the listening node, or, when that node takes no pointer itself (a layout
//! `Stack` that is not hittable), by the node the press landed on, since
//! routing makes the capture owner the hovered node on every sample.
//!
//! Two fingers on one node, or a touchpad pinch over it, are its
//! [`PointerPinched`]. The second finger decides: a press the first one made
//! is taken back and the gesture owns both until one lifts, except that a
//! finger already scrolling or captured by another control keeps what it
//! does. The finger that stays down afterwards means nothing until it lifts.
//!
//! A press as it lands is [`PointerPressed`], and a turn of the wheel is
//! [`WheelTurned`], asked for before anything scrolls.

use std::any::TypeId;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use nana_ui_input::{
    InputDisposition, InputModifiers, PinchInput, PointerInput, PointerPhase, PointerType,
};

use super::super::emit_erased;
use super::super::touch_scroll::TOUCH_SLOP;
use crate::{
    AppContext, DocumentId, FrameworkError, MutationQueue, PointerDragPhase, PointerDragged,
    PointerMoved, PointerPinched, PointerPressed, StableNodeId, WheelTurned,
};

const CONSUMED: InputDisposition = InputDisposition {
    handled: true,
    prevent_default: true,
    claimed: false,
};

/// How far a mouse or pen press travels before it is a drag, in logical px.
/// A finger uses the touch scrolling slop, so a scroller under it still gets
/// the gesture first.
pub const DRAG_SLOP: f32 = nana_ui_core::space::XS;

/// How far a press of `pointer_type` travels before it is a drag: a finger
/// wobbles more than a mouse, so touch gets the scroll slop.
pub(crate) fn drag_slop(pointer_type: PointerType) -> f32 {
    match pointer_type {
        PointerType::Touch => TOUCH_SLOP,
        _ => DRAG_SLOP,
    }
}

/// Which gesture events have ever had a handler.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct GestureListeners {
    pub(crate) moved: bool,
    pub(crate) dragged: bool,
    pub(crate) pressed: bool,
    pub(crate) wheel: bool,
}

/// A primary press on a node listening for [`PointerDragged`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct ViewDrag {
    node: StableNodeId,
    /// What holds the pointer's capture once the drag starts.
    holder: StableNodeId,
    /// The press point, in window coordinates.
    origin: (f32, f32),
    slop: f32,
    started: bool,
}

/// The fingers down and the two-finger gestures they make.
#[derive(Debug, Default)]
pub(crate) struct Pinches {
    /// Where each finger is, in window coordinates.
    touches: HashMap<(DocumentId, u64), (f32, f32)>,
    active: Vec<Pinch>,
    /// Fingers whose gesture is over, until they lift.
    spent: HashSet<(DocumentId, u64)>,
}

#[derive(Debug, Clone, Copy)]
struct Pinch {
    document: DocumentId,
    node: StableNodeId,
    /// The two fingers; a touchpad's one pointer twice.
    pointers: [u64; 2],
    /// Between the fingers when it began, in window coordinates.
    origin: (f32, f32),
    /// Between the fingers now.
    center: (f32, f32),
    /// The fingers' distance when it began.
    spread: f32,
    scale: f32,
}

/// Fingers this close together (logical px) no longer tell a scale.
const MIN_SPREAD: f32 = 1.0;

/// The point between two fingers and their distance.
fn center_and_spread(a: (f32, f32), b: (f32, f32)) -> ((f32, f32), f32) {
    (
        ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5),
        (a.0 - b.0).hypot(a.1 - b.1).max(MIN_SPREAD),
    )
}

impl AppContext {
    /// Note a handler for `event`, so routing starts raising it.
    pub(in crate::framework) fn note_gesture_listener(&mut self, event: TypeId) {
        if event == TypeId::of::<PointerMoved>() {
            self.input.gesture_listeners.moved = true;
        } else if event == TypeId::of::<PointerDragged>() {
            self.input.gesture_listeners.dragged = true;
        } else if event == TypeId::of::<PointerPressed>() {
            self.input.gesture_listeners.pressed = true;
        } else if event == TypeId::of::<WheelTurned>() {
            self.input.gesture_listeners.wheel = true;
        }
    }

    /// `(x, y)` in `id`'s own layout px, its border box's top-left `0, 0`.
    fn node_local(&self, id: StableNodeId, x: f32, y: f32) -> Option<(f32, f32)> {
        let (x, y) = self.world.pointer_layout_position(id, x, y)?;
        let bounds = self.world.component_layout_box(id)?;
        Some((x - bounds.x, y - bounds.y))
    }

    fn emit_to<E: Send + 'static>(
        &mut self,
        id: StableNodeId,
        event: E,
    ) -> Result<(), FrameworkError> {
        let emit = self
            .view_type_id(id)
            .and_then(|type_id| self.store.emitters.get(&type_id))
            .copied();
        match emit {
            Some(emit) => emit_erased(self, emit, id, event),
            None => Ok(()),
        }
    }

    /// Tell the [`PointerMoved`] listeners at and above `target` (the node
    /// the pointer is over, or its capture owner) where it is.
    pub(super) fn emit_pointer_moved(
        &mut self,
        target: Option<StableNodeId>,
        x: f32,
        y: f32,
    ) -> Result<(), FrameworkError> {
        if !self.input.gesture_listeners.moved {
            return Ok(());
        }
        let mut listeners = Vec::new();
        let mut current = target;
        while let Some(id) = current {
            if self
                .lifecycle
                .event_handlers
                .contains_key(&(id, TypeId::of::<PointerMoved>()))
            {
                listeners.push(id);
            }
            current = self.listener_above(id, x, y);
        }
        for id in listeners {
            if let Some((x, y)) = self.node_local(id, x, y) {
                self.emit_to(id, PointerMoved { x, y })?;
            }
        }
        Ok(())
    }

    /// After a primary press was routed: tell the innermost
    /// [`PointerPressed`] listener holding it, unless a control inside that
    /// listener keeps the press.
    pub(super) fn emit_pointer_pressed(
        &mut self,
        document: DocumentId,
        pointer_id: u64,
        x: f32,
        y: f32,
    ) -> Result<(), FrameworkError> {
        if !self.input.gesture_listeners.pressed || self.press_is_taken(document, pointer_id) {
            return Ok(());
        }
        let mut current = self.world.pointer_press(document, pointer_id);
        while let Some(id) = current {
            if self
                .lifecycle
                .event_handlers
                .contains_key(&(id, TypeId::of::<PointerPressed>()))
            {
                let Some(pointer) = self.node_pointer(id, pointer_id, x, y, false, 0) else {
                    return Ok(());
                };
                return self.emit_to(
                    id,
                    PointerPressed {
                        x: pointer.x,
                        y: pointer.y,
                        click_count: pointer.click_count,
                        pointer_type: pointer.pointer_type,
                        modifiers: pointer.modifiers,
                    },
                );
            }
            if self.activates(id) {
                return Ok(());
            }
            current = self.listener_above(id, x, y);
        }
        Ok(())
    }

    /// The node to look for a listener at after `id`: its parent, unless `id`
    /// is an overlay shown at the point. What is over the page is not part of
    /// the node it hangs from or is hosted in, whose own surface lies under
    /// it.
    fn listener_above(&self, id: StableNodeId, x: f32, y: f32) -> Option<StableNodeId> {
        let parent = self.world.parent_id(id)?;
        (self.world.overlay_host(parent).is_none() && !self.world.hangs_surface_at(id, x, y))
            .then_some(parent)
    }

    /// Whether a click on `id` itself does something.
    fn activates(&self, id: StableNodeId) -> bool {
        self.view_type_id(id)
            .is_some_and(|type_id| self.store.activations.contains_key(&type_id))
            || self
                .behavior(id)
                .is_some_and(|behavior| behavior.activate_at.is_some())
    }

    /// Whether a control took the pointer's press for a gesture of its own.
    fn press_is_taken(&self, document: DocumentId, pointer_id: u64) -> bool {
        self.world.pointer_capture(document, pointer_id).is_some()
            || self
                .text_edit
                .document_select_drag
                .is_some_and(|(drag, ..)| drag == pointer_id)
    }

    /// Ask the [`WheelTurned`] listeners at and above `target`, up to the
    /// overlay it is in, innermost first, until one takes the turn. Answers
    /// whether one did.
    pub(super) fn emit_wheel_turned(
        &mut self,
        target: Option<StableNodeId>,
        wheel: &nana_ui_input::WheelInput,
    ) -> Result<bool, FrameworkError> {
        if !self.input.gesture_listeners.wheel {
            return Ok(false);
        }
        let mut listeners = Vec::new();
        let mut current = target;
        while let Some(id) = current {
            if self
                .lifecycle
                .event_handlers
                .contains_key(&(id, TypeId::of::<WheelTurned>()))
            {
                listeners.push(id);
            }
            current = self.listener_above(id, wheel.x, wheel.y);
        }
        let taken = Arc::new(AtomicBool::new(false));
        for id in listeners {
            // A handler before this one may have removed the node.
            let Some((x, y)) = self.node_local(id, wheel.x, wheel.y) else {
                continue;
            };
            self.emit_to(
                id,
                WheelTurned {
                    x,
                    y,
                    delta_x: wheel.delta_x,
                    delta_y: wheel.delta_y,
                    unit: wheel.unit,
                    modifiers: wheel.modifiers,
                    taken: Arc::clone(&taken),
                },
            )?;
            if taken.load(Ordering::Relaxed) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// After a primary press was routed: if it is an ordinary press (no
    /// control captured it or began a text selection with it) inside a node
    /// listening for [`PointerDragged`], the innermost such node may turn it
    /// into a drag.
    pub(super) fn arm_view_drag(
        &mut self,
        document: DocumentId,
        pointer_id: u64,
        pointer_type: PointerType,
        x: f32,
        y: f32,
    ) {
        let key = (document, pointer_id);
        self.input.drags.remove(&key);
        if !self.input.gesture_listeners.dragged || self.press_is_taken(document, pointer_id) {
            return;
        }
        let Some(pressed) = self.world.pointer_press(document, pointer_id) else {
            return;
        };
        let mut current = Some(pressed);
        while let Some(id) = current {
            if self
                .lifecycle
                .event_handlers
                .contains_key(&(id, TypeId::of::<PointerDragged>()))
            {
                let slop = drag_slop(pointer_type);
                self.input.drags.insert(
                    key,
                    ViewDrag {
                        node: id,
                        holder: if self.world.accepts_pointer(document, id) {
                            id
                        } else {
                            pressed
                        },
                        origin: (x, y),
                        slop,
                        started: false,
                    },
                );
                return;
            }
            current = self.listener_above(id, x, y);
        }
    }

    /// A move of a pointer whose press may be a drag. Answers whether the
    /// drag took the sample; a press still within the slop leaves it to the
    /// ordinary move.
    pub(super) fn move_view_drag(
        &mut self,
        document: DocumentId,
        pointer_id: u64,
        x: f32,
        y: f32,
        modifiers: InputModifiers,
        now: std::time::Duration,
    ) -> Result<bool, FrameworkError> {
        let key = (document, pointer_id);
        let Some(drag) = self.input.drags.get(&key).copied() else {
            return Ok(false);
        };
        if drag.started {
            if self.world.pointer_capture(document, pointer_id) != Some(drag.holder) {
                // Something else took the pointer, or the node went away.
                self.input.drags.remove(&key);
                self.emit_drag(drag, PointerDragPhase::Cancelled, x, y, modifiers)?;
                return Ok(false);
            }
            self.emit_drag(drag, PointerDragPhase::Moved, x, y, modifiers)?;
            return Ok(true);
        }
        // Whatever ended or took the press since (a scroller, a cancel, the
        // button let go unseen) leaves nothing to drag.
        if self.input.pressed_buttons.get(&key) != Some(&0)
            || self.world.pointer_press(document, pointer_id).is_none()
            || self.world.pointer_capture(document, pointer_id).is_some()
            || !self.world.contains(drag.node)
            || !self.world.accepts_pointer(document, drag.holder)
        {
            self.input.drags.remove(&key);
            return Ok(false);
        }
        if (x - drag.origin.0).hypot(y - drag.origin.1) <= drag.slop {
            return Ok(false);
        }
        // The press is no longer one: nothing shows pressed, the release
        // activates nothing, and the drag holds the pointer.
        self.release_pointer(document, pointer_id);
        let mut capture = MutationQueue::new();
        capture.capture_pointer(pointer_id, drag.holder);
        self.commit_mutations(capture)?;
        self.set_pointer_hover_at(document, pointer_id, Some(drag.holder), now)?;
        let drag = ViewDrag {
            started: true,
            ..drag
        };
        self.input.drags.insert(key, drag);
        let (ox, oy) = drag.origin;
        self.emit_drag(drag, PointerDragPhase::Started, ox, oy, modifiers)?;
        if self.input.drags.get(&key).is_some_and(|d| d.started) {
            self.emit_drag(drag, PointerDragPhase::Moved, x, y, modifiers)?;
        }
        Ok(true)
    }

    /// A release (`cancelled` false) or cancel of a pointer whose press may
    /// be a drag. Answers whether a drag ended, which consumes the release.
    pub(super) fn end_view_drag(
        &mut self,
        document: DocumentId,
        pointer_id: u64,
        x: f32,
        y: f32,
        modifiers: InputModifiers,
        cancelled: bool,
    ) -> Result<bool, FrameworkError> {
        let Some(drag) = self.input.drags.remove(&(document, pointer_id)) else {
            return Ok(false);
        };
        if !drag.started {
            return Ok(false);
        }
        let held = self.world.pointer_capture(document, pointer_id) == Some(drag.holder);
        if held {
            let mut release = MutationQueue::new();
            release.release_pointer(pointer_id, drag.holder);
            self.commit_mutations(release)?;
        }
        let phase = if cancelled || !held {
            PointerDragPhase::Cancelled
        } else {
            PointerDragPhase::Ended
        };
        self.emit_drag(drag, phase, x, y, modifiers)?;
        Ok(true)
    }

    fn emit_drag(
        &mut self,
        drag: ViewDrag,
        phase: PointerDragPhase,
        x: f32,
        y: f32,
        modifiers: InputModifiers,
    ) -> Result<(), FrameworkError> {
        if !self.world.contains(drag.node) {
            return Ok(());
        }
        let Some((local_x, local_y)) = self.node_local(drag.node, x, y) else {
            return Ok(());
        };
        let (dx, dy) = (x - drag.origin.0, y - drag.origin.1);
        self.emit_to(
            drag.node,
            PointerDragged {
                phase,
                x: local_x,
                y: local_y,
                dx,
                dy,
                window_x: x,
                window_y: y,
                modifiers,
            },
        )
    }

    /// A finger's sample before scrolling and the ordinary pointer path:
    /// `Some` when a two-finger gesture took it.
    pub(super) fn touch_pinch_pointer(
        &mut self,
        document: DocumentId,
        pointer: &PointerInput,
        now: Duration,
        landed: &mut Option<StableNodeId>,
    ) -> Result<Option<InputDisposition>, FrameworkError> {
        let id = pointer.pointer_id.0;
        let key = (document, id);
        let at = (pointer.x, pointer.y);
        let modifiers = pointer.modifiers;
        let active = self.input.pinches.active_with(document, id);
        match pointer.phase {
            PointerPhase::Down => {
                self.forget_lifted_fingers(document);
                let others: Vec<_> = self
                    .input
                    .pinches
                    .touches
                    .iter()
                    .filter(|((owner, other), _)| *owner == document && *other != id)
                    .map(|((_, other), at)| (*other, *at))
                    .collect();
                self.input.pinches.touches.insert(key, at);
                let joins_spent = others.iter().any(|(other, _)| {
                    self.input.pinches.spent.contains(&(document, *other))
                        || self.input.pinches.active_with(document, *other).is_some()
                });
                if joins_spent {
                    // A further finger, or one landing beside what is left of
                    // a gesture, starts nothing.
                    self.input.pinches.spent.insert(key);
                } else if let [(first, first_at)] = others[..] {
                    let Some(node) = self.pinch_target(document, first, first_at, at) else {
                        return Ok(None);
                    };
                    let cancel = PointerInput {
                        phase: PointerPhase::Cancel,
                        pointer_id: nana_ui_input::PointerId(first),
                        x: first_at.0,
                        y: first_at.1,
                        button: -1,
                        buttons: 0,
                        is_primary: true,
                        ..*pointer
                    };
                    self.dispatch_pointer(document, &cancel, now, None, &mut None)?;
                    self.input
                        .pinches
                        .touches
                        .insert((document, first), first_at);
                    let (center, spread) = center_and_spread(first_at, at);
                    let pinch = Pinch {
                        document,
                        node,
                        pointers: [first, id],
                        origin: center,
                        center,
                        spread,
                        scale: 1.0,
                    };
                    self.input.pinches.active.push(pinch);
                    *landed = Some(node);
                    self.emit_pinch(pinch, PointerDragPhase::Started, modifiers)?;
                } else {
                    return Ok(None);
                }
            }
            PointerPhase::Move => {
                if let Some(touch) = self.input.pinches.touches.get_mut(&key) {
                    *touch = at;
                }
                if let Some(index) = active {
                    let pinches = &mut self.input.pinches;
                    let pinch = &mut pinches.active[index];
                    let [a, b] = pinch
                        .pointers
                        .map(|id| pinches.touches.get(&(document, id)).copied().unwrap_or(at));
                    let (center, spread) = center_and_spread(a, b);
                    pinch.center = center;
                    pinch.scale = spread / pinch.spread;
                    let pinch = *pinch;
                    *landed = Some(pinch.node);
                    if self.world.contains(pinch.node) {
                        self.emit_pinch(pinch, PointerDragPhase::Moved, modifiers)?;
                    } else {
                        self.end_pinch(index, PointerDragPhase::Cancelled, modifiers)?;
                    }
                } else if !self.input.pinches.spent.contains(&key) {
                    return Ok(None);
                }
            }
            PointerPhase::Up | PointerPhase::Cancel => {
                self.input.pinches.touches.remove(&key);
                if let Some(index) = active {
                    let phase = if pointer.phase == PointerPhase::Up {
                        PointerDragPhase::Ended
                    } else {
                        PointerDragPhase::Cancelled
                    };
                    *landed = Some(self.input.pinches.active[index].node);
                    self.end_pinch(index, phase, modifiers)?;
                    self.input.pinches.spent.remove(&key);
                } else if !self.input.pinches.spent.remove(&key) {
                    return Ok(None);
                }
            }
        }
        self.set_pointer_location(document, id, Some(at));
        Ok(Some(CONSUMED))
    }

    /// A pinch the platform recognized, over whatever is under its pointer.
    pub(super) fn dispatch_touchpad_pinch(
        &mut self,
        document: DocumentId,
        pointer_id: u64,
        input: &PinchInput,
        landed: &mut Option<StableNodeId>,
    ) -> Result<InputDisposition, FrameworkError> {
        let at = (input.x, input.y);
        let modifiers = input.modifiers;
        if input.phase == PointerPhase::Down {
            // One the platform never ended.
            if let Some(index) = self.input.pinches.active_with(document, pointer_id) {
                self.end_pinch(index, PointerDragPhase::Cancelled, modifiers)?;
            }
            let Some(node) = self.pinch_listener(document, at, None, at) else {
                return Ok(InputDisposition::default());
            };
            let pinch = Pinch {
                document,
                node,
                pointers: [pointer_id; 2],
                origin: at,
                center: at,
                spread: 1.0,
                scale: 1.0,
            };
            self.input.pinches.active.push(pinch);
            self.emit_pinch(pinch, PointerDragPhase::Started, modifiers)?;
        }
        let Some(index) = self.input.pinches.active_with(document, pointer_id) else {
            return Ok(InputDisposition::default());
        };
        let pinch = &mut self.input.pinches.active[index];
        let scale = pinch.scale * input.scale;
        let changed = scale.is_normal() && scale > 0.0 && scale != pinch.scale;
        if changed {
            pinch.scale = scale;
        }
        let pinch = *pinch;
        *landed = Some(pinch.node);
        if !self.world.contains(pinch.node) || input.phase == PointerPhase::Cancel {
            self.end_pinch(index, PointerDragPhase::Cancelled, modifiers)?;
        } else {
            if changed {
                self.emit_pinch(pinch, PointerDragPhase::Moved, modifiers)?;
            }
            if input.phase == PointerPhase::Up
                && let Some(index) = self.input.pinches.active_with(document, pointer_id)
            {
                self.end_pinch(index, PointerDragPhase::Ended, modifiers)?;
            }
        }
        Ok(CONSUMED)
    }

    /// The pointer went away without lifting: its source lost focus or
    /// disconnected.
    pub(super) fn cancel_pinch(
        &mut self,
        document: DocumentId,
        pointer_id: u64,
    ) -> Result<(), FrameworkError> {
        let key = (document, pointer_id);
        self.input.pinches.touches.remove(&key);
        if let Some(index) = self.input.pinches.active_with(document, pointer_id) {
            self.end_pinch(index, PointerDragPhase::Cancelled, InputModifiers::empty())?;
        }
        self.input.pinches.spent.remove(&key);
        Ok(())
    }

    /// End a gesture; fingers still down mean nothing until they lift.
    fn end_pinch(
        &mut self,
        index: usize,
        phase: PointerDragPhase,
        modifiers: InputModifiers,
    ) -> Result<(), FrameworkError> {
        let pinches = &mut self.input.pinches;
        let pinch = pinches.active.remove(index);
        for id in pinch.pointers {
            let key = (pinch.document, id);
            if pinches.touches.contains_key(&key) {
                pinches.spent.insert(key);
            }
        }
        self.emit_pinch(pinch, phase, modifiers)
    }

    /// Fingers whose lift the host never reported have no position any more.
    fn forget_lifted_fingers(&mut self, document: DocumentId) {
        let mut pinches = std::mem::take(&mut self.input.pinches);
        pinches.touches.retain(|(owner, pointer), _| {
            *owner != document || self.pointer_position(document, *pointer).is_some()
        });
        let touches = &pinches.touches;
        pinches.spent.retain(|key| touches.contains_key(key));
        self.input.pinches = pinches;
    }

    /// The node whose gesture two fingers at `first_at` and `second_at`
    /// make, unless the first one is already doing something else.
    fn pinch_target(
        &self,
        document: DocumentId,
        first: u64,
        first_at: (f32, f32),
        second_at: (f32, f32),
    ) -> Option<StableNodeId> {
        if self.touch_scrolls(document, first) {
            return None;
        }
        let node = self.pinch_listener(
            document,
            second_at,
            Some(first_at),
            center_and_spread(first_at, second_at).0,
        )?;
        let free = match self.world.pointer_capture(document, first) {
            None => true,
            // Its own press, or its own drag held by the node pressed.
            Some(owner) => {
                owner == node
                    || self
                        .input
                        .drags
                        .get(&(document, first))
                        .is_some_and(|drag| drag.node == node && drag.holder == owner)
            }
        };
        free.then_some(node)
    }

    /// The innermost node at or above what is hit at `on`, and at `also`,
    /// that listens for a gesture around `at`. An overlay's fingers are not
    /// for the page under it.
    fn pinch_listener(
        &self,
        document: DocumentId,
        on: (f32, f32),
        also: Option<(f32, f32)>,
        at: (f32, f32),
    ) -> Option<StableNodeId> {
        let above = |(x, y): (f32, f32)| {
            std::iter::successors(
                self.peek_overlay_pointer_target(document, None, x, y),
                move |id: &StableNodeId| self.listener_above(*id, x, y),
            )
        };
        above(on).find(|id| {
            let listens = self
                .lifecycle
                .event_handlers
                .contains_key(&(*id, TypeId::of::<PointerPinched>()))
                || self.pinch_ops(*id).is_some_and(|ops| {
                    self.node_local(*id, at.0, at.1)
                        .is_some_and(|(x, y)| (ops.accepts)(self, *id, x, y))
                });
            listens && also.is_none_or(|also| above(also).any(|over| over == *id))
        })
    }

    fn pinch_ops(&self, id: StableNodeId) -> Option<crate::framework::hooks::PinchOps> {
        self.behavior(id)
            .and_then(|behavior| behavior.pointer_ops)
            .and_then(|ops| ops.pinch)
    }

    fn emit_pinch(
        &mut self,
        pinch: Pinch,
        phase: PointerDragPhase,
        modifiers: InputModifiers,
    ) -> Result<(), FrameworkError> {
        if !self.world.contains(pinch.node) {
            return Ok(());
        }
        let Some((x, y)) = self.node_local(pinch.node, pinch.center.0, pinch.center.1) else {
            return Ok(());
        };
        let event = PointerPinched {
            phase,
            x,
            y,
            dx: pinch.center.0 - pinch.origin.0,
            dy: pinch.center.1 - pinch.origin.1,
            scale: pinch.scale,
            modifiers,
        };
        if let Some(ops) = self.pinch_ops(pinch.node) {
            (ops.pinched)(self, pinch.node, &event)?;
        }
        self.emit_to(pinch.node, event)
    }
}

impl Pinches {
    fn active_with(&self, document: DocumentId, pointer_id: u64) -> Option<usize> {
        self.active
            .iter()
            .position(|pinch| pinch.document == document && pinch.pointers.contains(&pointer_id))
    }
}
