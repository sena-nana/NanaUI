//! Per-type behavior and lazy capabilities.
//!
//! A type registers its node-level behavior (`PointerOps`, `A11yBehavior`,
//! `OverlayBehavior`, `FocusBehavior`, `post_layout`, `animation_sample`)
//! and context-level [`CapabilityRegistry`] hooks (`TypeBehavior::capabilities`) once
//! when its first node is created (or via `ExtensionRegistrar`), so feature-gated or
//! unused controls link none of their code until instantiated.

use std::any::{Any, TypeId};
use std::time::Duration;

use nana_ui_input::{
    CompositionInput, HostServices, InputDisposition, InputModifiers, PointerInput, PointerPhase,
    PointerType, TextInputContext,
};

use super::*;
#[allow(unused_imports)]
use crate::*;
use nana_ui_core::sort::CompactSort as _;

type Handled = Result<bool, FrameworkError>;
/// [`TypeBehavior::key`]: the document, the node of this type on the focus
/// chain, and the key's name.
pub type KeyHook = fn(&mut AppContext, DocumentId, StableNodeId, &str) -> Handled;
pub type NearHit =
    fn(&AppContext, DocumentId, f32, f32, Option<StableNodeId>) -> Option<StableNodeId>;

/// Drag lifecycle callbacks registered on `InputState::active_drags` when a
/// pointer down begins (or arms) a drag, allowing `O(1)` Move/Up/Cancel dispatch.
#[derive(Clone, Copy)]
pub struct ActiveDragOps {
    pub pre_gesture: bool,
    pub cancel_on_touch_scroll: bool,
    /// Escape cancels this drag before anything else hears the key, and the
    /// rest of the gesture does nothing.
    pub cancel_on_escape: bool,
    pub update: fn(&mut AppContext, DocumentId, StableNodeId, u64, f32, f32, Duration) -> Handled,
    pub end:
        fn(&mut AppContext, DocumentId, StableNodeId, u64, f32, f32, Duration, bool) -> Handled,
}

/// One in-flight or armed pointer drag.
#[derive(Clone, Copy)]
pub struct ActiveDrag {
    pub document: DocumentId,
    pub pointer_id: u64,
    pub node: StableNodeId,
    pub ops: &'static ActiveDragOps,
}

impl std::fmt::Debug for ActiveDrag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActiveDrag")
            .field("document", &self.document)
            .field("pointer_id", &self.pointer_id)
            .field("node", &self.node)
            .finish()
    }
}

type EntityFn<C, R = bool> = fn(&mut AppContext, Entity<C>) -> Result<R, FrameworkError>;

/// The pointer over, pressed on or captured by a node, in the node's own
/// layout px (its border box's top-left is `0, 0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodePointer {
    pub pointer_id: u64,
    pub x: f32,
    pub y: f32,
    /// The node holds the pointer's capture (a drag it started).
    pub captured: bool,
    pub shift: bool,
    /// The button this press or release is about, numbered like DOM
    /// `PointerEvent.button`: 0 primary, 1 middle, 2 secondary, 3 back,
    /// 4 forward. `-1` when no button changed (moves, leaves).
    pub button: i16,
    /// The buttons held, as DOM `PointerEvent.buttons` bits: 1 primary,
    /// 2 secondary, 4 middle, 8 back, 16 forward.
    pub buttons: u16,
    /// All modifier keys held (`shift` repeats `modifiers.shift`).
    pub modifiers: InputModifiers,
    pub pointer_type: PointerType,
    /// Pen or touch pressure in `0..=1`; a mouse reports 0.5 while a button
    /// is held and 0 otherwise.
    pub pressure: f32,
    /// Pen tilt in degrees, `-90..=90`, 0 for a mouse.
    pub tilt_x: i16,
    pub tilt_y: i16,
    /// Presses of the same button in quick succession at about the same
    /// spot, counting this one: 1 for a single press, 2 for a double click.
    /// Carried by the press and the moves and release after it.
    pub click_count: u8,
}

/// The latest sample's details for a pointer: what [`NodePointer`] carries
/// beyond its position.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PointerDetail {
    buttons: u16,
    pub(super) modifiers: InputModifiers,
    pointer_type: PointerType,
    pressure: f32,
    tilt_x: i16,
    tilt_y: i16,
    click_count: u8,
    /// The last press: when, where and which button (for `click_count`).
    last_press: Option<(Duration, f32, f32, i16)>,
}

/// Presses this close in time and space count as one multi-click.
const MULTI_CLICK_WINDOW: Duration = Duration::from_millis(500);
const MULTI_CLICK_SLOP: f32 = 4.0;

/// A wheel turn over a node, in the node's own layout px. Deltas are px,
/// positive when the content would move up / left (the wheel's own sign).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodeWheel {
    pub pointer_id: u64,
    pub x: f32,
    pub y: f32,
    pub delta_x: f32,
    pub delta_y: f32,
    /// The wheel turned in notches (lines), not by a touchpad's or a
    /// precise wheel's px. A notch is a jump a scroller may glide through;
    /// px already arrive as smooth as the hand made them.
    pub lines: bool,
    /// Control or Meta held (the zoom modifier).
    pub ctrl: bool,
    /// All modifier keys held.
    pub modifiers: InputModifiers,
}

/// Pointer handling a component owns over its whole box: hover tracking,
/// drags it captures and wheel turns. Built-ins install it through
/// [`TypeBehavior::pointer`], extensions through
/// `ExtensionRegistrar::register_pointer`.
pub struct NodePointerHooks<C: View> {
    /// The pointer moved over the node, or anywhere while the node holds
    /// its capture.
    pub moved: fn(&mut AppContext, Entity<C>, NodePointer) -> Handled,
    /// The pointer left the node, or the node stopped being reachable, or a
    /// press it captured was cancelled before its release.
    pub left: EntityFn<C, ()>,
    /// A press of the primary, middle or secondary button on the node
    /// ([`NodePointer::button`]). `Ok(true)` captures the pointer for the
    /// node until that button's release and consumes the press; a hook
    /// that only handles the primary button returns `Ok(false)` for the
    /// others.
    pub pressed: fn(&mut AppContext, Entity<C>, NodePointer) -> Handled,
    /// The release of the button whose press the node captured.
    pub released: fn(&mut AppContext, Entity<C>, NodePointer) -> Handled,
    /// A wheel turn over the node. `Ok(false)` lets it scroll whatever is
    /// under the node.
    pub wheel: fn(&mut AppContext, Entity<C>, NodeWheel) -> Handled,
}

/// [`NodePointerHooks`] without its type.
pub(crate) trait ErasedPointer: Sync {
    fn moved(&self, cx: &mut AppContext, id: StableNodeId, pointer: NodePointer) -> Handled;
    fn left(&self, cx: &mut AppContext, id: StableNodeId) -> Result<(), FrameworkError>;
    fn pressed(&self, cx: &mut AppContext, id: StableNodeId, pointer: NodePointer) -> Handled;
    fn released(&self, cx: &mut AppContext, id: StableNodeId, pointer: NodePointer) -> Handled;
    fn wheel(&self, cx: &mut AppContext, id: StableNodeId, wheel: NodeWheel) -> Handled;
}

impl<C: View> ErasedPointer for NodePointerHooks<C> {
    fn moved(&self, cx: &mut AppContext, id: StableNodeId, pointer: NodePointer) -> Handled {
        (self.moved)(cx, Entity::from_stable_id(id), pointer)
    }

    fn left(&self, cx: &mut AppContext, id: StableNodeId) -> Result<(), FrameworkError> {
        (self.left)(cx, Entity::from_stable_id(id))
    }

    fn pressed(&self, cx: &mut AppContext, id: StableNodeId, pointer: NodePointer) -> Handled {
        (self.pressed)(cx, Entity::from_stable_id(id), pointer)
    }

    fn released(&self, cx: &mut AppContext, id: StableNodeId, pointer: NodePointer) -> Handled {
        (self.released)(cx, Entity::from_stable_id(id), pointer)
    }

    fn wheel(&self, cx: &mut AppContext, id: StableNodeId, wheel: NodeWheel) -> Handled {
        (self.wheel)(cx, Entity::from_stable_id(id), wheel)
    }
}

pub struct InlineElisionOps<C: View> {
    pub flags: fn(&C) -> u8,
    pub reconstruct: fn(std::sync::Arc<crate::NodeStyle>, u8) -> C,
}

impl<C: View> Clone for InlineElisionOps<C> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<C: View> Copy for InlineElisionOps<C> {}

#[derive(Clone, Copy)]
pub(crate) struct ErasedInlineElision {
    pub(crate) type_id: TypeId,
    pub(crate) flags: fn(&dyn Any) -> u8,
    pub(crate) reconstruct: fn(std::sync::Arc<crate::NodeStyle>, u8) -> Box<dyn Any + Send>,
    pub(crate) eq: fn(&dyn Any, &dyn Any) -> bool,
}

/// What a built-in type brings with its first node
/// ([`ComponentView::BEHAVIOR`]), so a program links only that of the types
/// it creates.
#[doc(hidden)]
pub struct TypeBehavior<C: View> {
    /// Activation: pointer release, Enter, Space. Plugins register theirs
    /// with `ExtensionRegistrar::register_activation`.
    pub activation: Option<EntityFn<C>>,
    /// Assembler of a leaf composite whose children follow purely from its
    /// own props, run after each write. Shell / Workspace / Dock / SplitPane
    /// / PaneSection must not have one: they reconcile application-owned
    /// slots, and assembling on every write would break "an idle projection
    /// does not dirty the world". Callers run their `assemble_*` instead.
    pub assembler: Option<EntityFn<C>>,
    /// Assembler of a composite that places application-owned slots (a
    /// shell's regions). The view layer runs it after it builds such a node
    /// and after a binding changes one, so a view never calls `assemble_*`;
    /// other writes leave it to the caller, as for [`Self::assembler`].
    pub slot_assembler: Option<EntityFn<C>>,
    /// Activation at a point inside inner geometry: an open list's option,
    /// a tree row.
    pub activate_at: Option<fn(&mut AppContext, Entity<C>, f32, f32) -> Handled>,
    /// Close detached options (Escape, a press elsewhere), keeping the
    /// value; answers whether anything closed.
    pub close_options: Option<EntityFn<C>>,
    /// Upkeep after each create or write: a tab strip's options, a
    /// terminal's rows, a workspace's transition.
    pub lifecycle: Option<EntityFn<C, ()>>,
    /// Context-level lazy capabilities registered once when the first node of this type is created.
    pub capabilities: Option<fn(&mut CapabilityRegistry)>,
    /// Text editing, for an editor or a composite with a search field.
    pub editable: Option<&'static super::text_edit::EditableHooks>,
    /// Hover, drags and wheel over the whole node.
    pub pointer: Option<&'static NodePointerHooks<C>>,
    /// Node-level pointer/scroll dispatch table.
    pub pointer_ops: Option<&'static PointerOps>,
    /// Node-level accessibility action dispatch table.
    pub a11y: Option<&'static A11yBehavior>,
    /// Node-level modal/menu/tooltip/hover-card overlay behavior.
    pub overlay: Option<&'static OverlayBehavior>,
    /// Node-level focus settlement/loss behavior.
    pub focus: Option<&'static FocusBehavior>,
    /// Post-layout adjustment hook for instances of this type.
    pub post_layout: Option<fn(&mut AppContext, StableNodeId) -> Handled>,
    /// Animation sample / expiry hook for instances of this type.
    pub animation_sample:
        Option<fn(&mut AppContext, StableNodeId, &crate::AnimationSample, Duration) -> bool>,
    /// A key that is not text and not a shortcut, while focus is on the node
    /// or inside it. The focused node's type is asked first, then each
    /// ancestor's, so a control inside a viewer keeps its own arrows.
    pub key: Option<KeyHook>,
    /// The tooltip the node shows on hover and focus, read from its view.
    pub tooltip: Option<fn(&C) -> Option<crate::IconButtonTooltip>>,
    /// The loading animation the node runs while its view says so.
    pub loading: Option<fn(&C) -> Option<super::LoadingComponent>>,
    /// Drops what a parked view must not keep: a drag in progress, a hover,
    /// a selection. Answers whether the view changed and must be projected
    /// again.
    pub park: Option<fn(&mut C) -> bool>,
    /// Extra projection over framework-owned assembled slots stored on `AppContext`.
    #[doc(hidden)]
    pub slot_projector: Option<fn(&AppContext, StableNodeId, &C, &UiWorld, &mut MutationQueue)>,
    /// Inline compact storage for layout-wrapper views elided out of `AppContext::views`.
    pub inline_elision: Option<InlineElisionOps<C>>,
    /// Whether this node currently holds an open popup/overlay/picker that locks
    /// auto-hidden overlays open (`overlay_visibility.rs`).
    pub is_overlay_open: Option<fn(&C) -> bool>,
    /// Secondary press fallback inside a node whose child surfaces are pointer-transparent.
    pub secondary_press_at: Option<fn(&mut AppContext, StableNodeId, f32, f32) -> Handled>,
    /// The control's bindable fields as text, for [`AppContext::inspect`] and
    /// [`AppContext::set_field`]. The runtime's own controls are found through
    /// its control table instead.
    pub control: Option<&'static ControlFields>,
}

impl<C: View> TypeBehavior<C> {
    pub const NONE: Self = Self {
        activation: None,
        assembler: None,
        slot_assembler: None,
        activate_at: None,
        close_options: None,
        lifecycle: None,
        capabilities: None,
        editable: None,
        pointer: None,
        pointer_ops: None,
        a11y: None,
        overlay: None,
        focus: None,
        post_layout: None,
        animation_sample: None,
        key: None,
        tooltip: None,
        loading: None,
        park: None,
        slot_projector: None,
        inline_elision: None,
        is_overlay_open: None,
        secondary_press_at: None,
        control: None,
    };
}

/// [`TypeBehavior`] without its type, per type created so far.
#[derive(Clone, Copy)]
pub(crate) struct ErasedBehavior {
    pub(crate) assembler: Option<fn(&mut AppContext, StableNodeId) -> Handled>,
    pub(crate) slot_assembler: Option<fn(&mut AppContext, StableNodeId) -> Handled>,
    pub(crate) activate_at: Option<fn(&mut AppContext, StableNodeId, f32, f32) -> Handled>,
    pub(crate) close_options: Option<fn(&mut AppContext, StableNodeId) -> Handled>,
    pub(crate) lifecycle: Option<fn(&mut AppContext, StableNodeId) -> Result<(), FrameworkError>>,
    pub(crate) editable: Option<&'static super::text_edit::EditableHooks>,
    pub(crate) pointer: Option<&'static dyn ErasedPointer>,
    pub(crate) pointer_ops: Option<&'static PointerOps>,
    pub(crate) a11y: Option<&'static A11yBehavior>,
    pub(crate) overlay: Option<&'static OverlayBehavior>,
    pub(crate) focus: Option<&'static FocusBehavior>,
    pub(crate) post_layout: Option<fn(&mut AppContext, StableNodeId) -> Handled>,
    pub(crate) animation_sample:
        Option<fn(&mut AppContext, StableNodeId, &crate::AnimationSample, Duration) -> bool>,
    pub(crate) key: Option<KeyHook>,
    pub(crate) tooltip: Option<fn(&AppContext, StableNodeId) -> Option<crate::IconButtonTooltip>>,
    pub(crate) loading: Option<fn(&AppContext, StableNodeId) -> Option<super::LoadingComponent>>,
    pub(crate) park: Option<fn(&mut AppContext, StableNodeId) -> bool>,
    pub(crate) inline_elision: Option<ErasedInlineElision>,
    pub(crate) is_overlay_open: Option<fn(&AppContext, StableNodeId) -> bool>,
    pub(crate) secondary_press_at: Option<fn(&mut AppContext, StableNodeId, f32, f32) -> Handled>,
    pub(crate) control: Option<&'static ControlFields>,
}

impl ErasedBehavior {
    pub(crate) fn of<C: ComponentView>() -> Self {
        let behavior = &C::BEHAVIOR;
        Self {
            assembler: behavior.assembler.map(|_| {
                (|cx: &mut AppContext, node| {
                    (C::BEHAVIOR.assembler.unwrap())(cx, Entity::from_stable_id(node))
                }) as _
            }),
            slot_assembler: behavior.slot_assembler.map(|_| {
                (|cx: &mut AppContext, node| {
                    (C::BEHAVIOR.slot_assembler.unwrap())(cx, Entity::from_stable_id(node))
                }) as _
            }),
            activate_at: behavior.activate_at.map(|_| {
                (|cx: &mut AppContext, node, x, y| {
                    (C::BEHAVIOR.activate_at.unwrap())(cx, Entity::from_stable_id(node), x, y)
                }) as _
            }),
            close_options: behavior.close_options.map(|_| {
                (|cx: &mut AppContext, node| {
                    (C::BEHAVIOR.close_options.unwrap())(cx, Entity::from_stable_id(node))
                }) as _
            }),
            lifecycle: behavior.lifecycle.map(|_| {
                (|cx: &mut AppContext, node| {
                    (C::BEHAVIOR.lifecycle.unwrap())(cx, Entity::from_stable_id(node))
                }) as _
            }),
            editable: behavior.editable,
            pointer: behavior
                .pointer
                .map(|hooks| hooks as &'static dyn ErasedPointer),
            pointer_ops: behavior.pointer_ops,
            a11y: behavior.a11y,
            overlay: behavior.overlay,
            focus: behavior.focus,
            post_layout: behavior.post_layout,
            animation_sample: behavior.animation_sample,
            key: behavior.key,
            tooltip: behavior.tooltip.map(|_| {
                (|cx: &AppContext, node| {
                    let view = cx.store.views.get(&node)?.downcast_ref::<C>()?;
                    (C::BEHAVIOR.tooltip.unwrap())(view)
                }) as _
            }),
            loading: behavior.loading.map(|_| {
                (|cx: &AppContext, node| {
                    let view = cx.store.views.get(&node)?.downcast_ref::<C>()?;
                    (C::BEHAVIOR.loading.unwrap())(view)
                }) as _
            }),
            park: behavior.park.map(|_| {
                (|cx: &mut AppContext, node| {
                    cx.store
                        .views
                        .get_mut(&node)
                        .and_then(|view| view.downcast_mut::<C>())
                        .is_some_and(C::BEHAVIOR.park.unwrap())
                }) as _
            }),
            inline_elision: behavior.inline_elision.map(|_| ErasedInlineElision {
                type_id: TypeId::of::<C>(),
                flags: |view: &dyn Any| {
                    let flags = C::BEHAVIOR
                        .inline_elision
                        .expect("inline elision flags")
                        .flags;
                    view.downcast_ref::<C>().map_or(0, flags)
                },
                reconstruct: |style, flags| {
                    let reconstruct = C::BEHAVIOR
                        .inline_elision
                        .expect("inline elision reconstruct")
                        .reconstruct;
                    Box::new(reconstruct(style, flags))
                },
                eq: |a, b| a.downcast_ref::<C>() == b.downcast_ref::<C>(),
            }),
            is_overlay_open: behavior.is_overlay_open.map(|_| {
                (|cx: &AppContext, node| {
                    cx.store
                        .views
                        .get(&node)
                        .and_then(|view| view.downcast_ref::<C>())
                        .is_some_and(C::BEHAVIOR.is_overlay_open.unwrap())
                }) as _
            }),
            secondary_press_at: behavior.secondary_press_at,
            control: behavior.control,
        }
    }
}

impl AppContext {
    /// The behavior of the node's type, if the node has a view.
    pub(crate) fn behavior(&self, id: StableNodeId) -> Option<ErasedBehavior> {
        let type_id = self.view_type_id(id)?;
        self.store.behaviors.get(&type_id).copied()
    }

    /// Offer `key` along the focus chain: to the focused node's type, then
    /// to each ancestor's, until one takes it ([`TypeBehavior::key`]).
    pub(crate) fn focus_chain_key(&mut self, document: DocumentId, key: &str) -> Handled {
        let mut current = self.world().focused(document);
        while let Some(id) = current {
            if let Some(hook) = self.behavior(id).and_then(|behavior| behavior.key)
                && hook(self, document, id, key)?
            {
                return Ok(true);
            }
            current = self.world().parent_id(id);
        }
        Ok(false)
    }

    /// Offer a primary press to the hit node's ancestors, nearest first
    /// ([`PointerOps::press_within`]).
    pub(crate) fn press_within_ancestors(&mut self, press: &Press) -> Handled {
        let mut current = Some(press.target);
        while let Some(id) = current {
            if let Some(hook) = self.pointer_ops_of(id).and_then(|ops| ops.press_within)
                && hook(self, press, id)?
            {
                return Ok(true);
            }
            current = self.world().parent_id(id);
        }
        Ok(false)
    }

    /// The node's pointer hooks: its type's, a registered capability hook, or an extension's.
    pub(crate) fn pointer_hooks(&self, id: StableNodeId) -> Option<&'static dyn ErasedPointer> {
        let type_id = self.view_type_id(id)?;
        self.store
            .behaviors
            .get(&type_id)
            .and_then(|behavior| behavior.pointer)
            .or_else(|| self.capabilities.pointer_hooks_for(type_id))
            .or_else(|| self.store.pointer_extensions.get(&type_id).copied())
    }

    /// Record a pointer sample's details for the [`NodePointer`]s built
    /// from it and after it; a press counts towards `click_count`.
    pub(super) fn note_pointer_detail(
        &mut self,
        document: DocumentId,
        pointer: &PointerInput,
        now: Duration,
    ) {
        let detail = self
            .input
            .pointer_details
            .entry((document, pointer.pointer_id.0))
            .or_insert(PointerDetail {
                buttons: 0,
                modifiers: InputModifiers::empty(),
                pointer_type: pointer.pointer_type,
                pressure: 0.0,
                tilt_x: 0,
                tilt_y: 0,
                click_count: 0,
                last_press: None,
            });
        if pointer.phase == PointerPhase::Down {
            let repeat = detail.last_press.is_some_and(|(at, x, y, button)| {
                button == pointer.button
                    && now.saturating_sub(at) <= MULTI_CLICK_WINDOW
                    && (x - pointer.x).abs() < MULTI_CLICK_SLOP
                    && (y - pointer.y).abs() < MULTI_CLICK_SLOP
            });
            detail.click_count = if repeat {
                detail.click_count.saturating_add(1)
            } else {
                1
            };
            detail.last_press = Some((now, pointer.x, pointer.y, pointer.button));
        }
        detail.buttons = pointer.buttons;
        detail.modifiers = pointer.modifiers;
        detail.pointer_type = pointer.pointer_type;
        detail.pressure = pointer.pressure;
        detail.tilt_x = pointer.tilt_x;
        detail.tilt_y = pointer.tilt_y;
    }

    /// The pointer at `(x, y)` in `id`'s own layout px. `button` is the
    /// button the event is about, `-1` for none.
    pub(crate) fn node_pointer(
        &self,
        id: StableNodeId,
        pointer_id: u64,
        x: f32,
        y: f32,
        shift: bool,
        button: i16,
    ) -> Option<NodePointer> {
        let (x, y) = self.world.pointer_layout_position(id, x, y)?;
        let bounds = self.world.component_layout_box(id)?;
        let document = self.world.document_of(id)?;
        let detail = self.input.pointer_details.get(&(document, pointer_id));
        Some(NodePointer {
            pointer_id,
            x: x - bounds.x,
            y: y - bounds.y,
            captured: self.world.pointer_capture(document, pointer_id) == Some(id),
            shift,
            button,
            buttons: detail.map_or(0, |d| d.buttons),
            modifiers: detail.map_or(
                InputModifiers {
                    shift,
                    ..InputModifiers::empty()
                },
                |d| d.modifiers,
            ),
            pointer_type: detail.map_or(PointerType::Mouse, |d| d.pointer_type),
            pressure: detail.map_or(0.0, |d| d.pressure),
            tilt_x: detail.map_or(0, |d| d.tilt_x),
            tilt_y: detail.map_or(0, |d| d.tilt_y),
            click_count: detail.map_or(0, |d| d.click_count),
        })
    }

    /// A press of `button` on `target`: its pointer hooks may take it, and
    /// with it the pointer's capture until that button's release.
    pub(super) fn press_pointer_hook(
        &mut self,
        pointer_id: u64,
        target: StableNodeId,
        x: f32,
        y: f32,
        shift: bool,
        button: i16,
    ) -> Handled {
        let Some(hooks) = self.pointer_hooks(target) else {
            return Ok(false);
        };
        let Some(pointer) = self.node_pointer(target, pointer_id, x, y, shift, button) else {
            return Ok(false);
        };
        if !hooks.pressed(self, target, pointer)? {
            return Ok(false);
        }
        if let Some(document) = self.world.document_of(target) {
            self.input
                .hook_buttons
                .insert((document, pointer_id), button);
        }
        let mut mutations = MutationQueue::new();
        mutations.capture_pointer(pointer_id, target);
        self.commit_mutations(mutations)?;
        Ok(true)
    }

    /// A cancelled pointer whose press a node with pointer hooks captured:
    /// the capture ends with no release, and the node hears the pointer
    /// leave once the hover is cleared.
    pub(crate) fn cancel_pointer_hook(&mut self, document: DocumentId, pointer_id: u64) -> Handled {
        let Some(owner) = self.world.pointer_capture(document, pointer_id) else {
            return Ok(false);
        };
        if self.pointer_hooks(owner).is_none() {
            return Ok(false);
        }
        self.input.hook_buttons.remove(&(document, pointer_id));
        let mut mutations = MutationQueue::new();
        mutations.release_pointer(pointer_id, owner);
        self.commit_mutations(mutations)?;
        Ok(true)
    }

    /// The release of `button` when a node with pointer hooks captured its
    /// press. Another button's release leaves the capture alone.
    pub(super) fn release_pointer_hook(
        &mut self,
        document: DocumentId,
        pointer_id: u64,
        x: f32,
        y: f32,
        shift: bool,
        button: i16,
    ) -> Handled {
        let Some(owner) = self.world.pointer_capture(document, pointer_id) else {
            return Ok(false);
        };
        let Some(hooks) = self.pointer_hooks(owner) else {
            return Ok(false);
        };
        let key = (document, pointer_id);
        if self
            .input
            .hook_buttons
            .get(&key)
            .is_some_and(|b| *b != button)
        {
            return Ok(false);
        }
        self.input.hook_buttons.remove(&key);
        let pointer = self.node_pointer(owner, pointer_id, x, y, shift, button);
        let handled = match pointer {
            Some(pointer) => hooks.released(self, owner, pointer)?,
            None => false,
        };
        let mut mutations = MutationQueue::new();
        mutations.release_pointer(pointer_id, owner);
        self.commit_mutations(mutations)?;
        Ok(handled || pointer.is_some())
    }

    /// Hover moved from `previous` to `target`: the one left hears it, and
    /// whichever node now has the pointer (or its capture) hears where.
    pub(super) fn sync_pointer_hooks(
        &mut self,
        document: DocumentId,
        pointer_id: u64,
        previous: Option<StableNodeId>,
        target: Option<StableNodeId>,
    ) -> Result<(), FrameworkError> {
        if previous != target
            && let Some(previous) = previous
            && let Some(hooks) = self.pointer_hooks(previous)
            && self.world.pointer_capture(document, pointer_id) != Some(previous)
        {
            hooks.left(self, previous)?;
        }
        let owner = self
            .world
            .pointer_capture(document, pointer_id)
            .filter(|owner| self.pointer_hooks(*owner).is_some())
            .or(target);
        let Some(owner) = owner else {
            return Ok(());
        };
        let Some(hooks) = self.pointer_hooks(owner) else {
            return Ok(());
        };
        let Some(&(x, y)) = self
            .component_lifecycle
            .pointer_positions
            .get(&(document, pointer_id))
        else {
            return Ok(());
        };
        let shift = self
            .input
            .pointer_details
            .get(&(document, pointer_id))
            .is_some_and(|d| d.modifiers.shift);
        if let Some(pointer) = self.node_pointer(owner, pointer_id, x, y, shift, -1) {
            hooks.moved(self, owner, pointer)?;
        }
        Ok(())
    }
}

/// One pointer press, as the press hooks see it.
#[derive(Clone, Copy, Debug)]
pub struct Press {
    pub document: DocumentId,
    /// The node that was hit.
    pub target: StableNodeId,
    pub pointer_id: u64,
    pub button: i16,
    pub x: f32,
    pub y: f32,
    /// The click that only brought the window forward.
    pub activation_click: bool,
}

/// What [`PointerOps::press_early`] did with a press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressOutcome {
    /// Not this node's press: it goes on as if there were no hook.
    Pass,
    /// The node owns the pointer from here; nothing else hears the press
    /// and no node becomes pressed.
    Claimed,
    /// As [`Self::Claimed`], and the event is reported consumed.
    Consumed,
}

/// A component's own two-finger gesture ([`crate::PointerPinched`]).
#[derive(Clone, Copy)]
pub struct PinchOps {
    /// Whether the node answers a gesture that begins at this point of its
    /// own layout px. Asked before the fingers' presses are taken back;
    /// `false` leaves the gesture to an ancestor.
    pub accepts: fn(&AppContext, StableNodeId, f32, f32) -> bool,
    pub pinched:
        fn(&mut AppContext, StableNodeId, &crate::PointerPinched) -> Result<(), FrameworkError>,
}

/// Per-node pointer, scroll, drag-end and focus-entry dispatch behavior.
#[derive(Clone, Copy, Default)]
pub struct PointerOps {
    /// Asked of the hit node before the press becomes the document's
    /// pressed node, for any button. What it returns says how the press
    /// goes on ([`PressOutcome`]).
    pub press_early: Option<fn(&mut AppContext, &Press) -> Result<PressOutcome, FrameworkError>>,
    /// Asked of the hit node's ancestors, nearest first, when the hit node
    /// did not claim a primary press: a container that drags its rows by
    /// whatever was pressed inside them. `true` claims the press.
    pub press_within: Option<fn(&mut AppContext, &Press, StableNodeId) -> Handled>,
    /// A primary press that has become the document's pressed node: start
    /// the drag the control owns. A hook that wants the release to do
    /// nothing more releases the pointer itself.
    pub press: Option<fn(&mut AppContext, &Press) -> Result<(), FrameworkError>>,
    /// The node's pointer hooks hear a primary press before it moves the
    /// focus or the caret, and taking it leaves both alone: a press that
    /// may yet become a drag (a numeric field's scrub) decides on release.
    pub presses_before_focus: bool,
    pub corner_press: Option<fn(&mut AppContext, u64, StableNodeId, f32, f32) -> Handled>,
    pub prepare_context_menu:
        Option<fn(&mut AppContext, StableNodeId, f32, f32) -> Result<(), FrameworkError>>,
    pub select_on_focus_entry:
        Option<fn(&mut AppContext, DocumentId, StableNodeId, Option<(f32, f32)>) -> Handled>,
    pub column_edge_at: Option<fn(&AppContext, StableNodeId, f32, f32) -> bool>,
    pub cursor_at:
        Option<fn(&AppContext, StableNodeId, f32, f32) -> Option<nana_ui_input::CursorIcon>>,
    pub wheel_pre_overlay: Option<fn(&mut AppContext, StableNodeId, f32, f32, f32) -> Handled>,
    pub wheel_post_overlay:
        Option<fn(&mut AppContext, DocumentId, StableNodeId, f32, f32, f32, bool) -> Handled>,
    pub is_value_range: bool,
    pub cancel_capture:
        Option<fn(&AppContext, StableNodeId, &mut MutationQueue) -> Option<Box<dyn Any + Send>>>,
    pub end_value_drag: Option<fn(&mut AppContext, StableNodeId, u64, bool) -> Handled>,
    pub is_segmented_option: bool,
    pub segmented_option_tab_stop: Option<fn(&AppContext, StableNodeId) -> bool>,
    pub focus_segmented_option: Option<fn(&mut AppContext, DocumentId, StableNodeId) -> Handled>,
    pub is_scrollable_editor: bool,
    pub apply_scroll: Option<fn(&mut AppContext, StableNodeId, ScrollOffset) -> Handled>,
    pub note_scroll:
        Option<fn(&mut AppContext, StableNodeId, ScrollOffset) -> Result<(), FrameworkError>>,
    pub hold_scrollbars: Option<fn(&mut AppContext, StableNodeId) -> Result<(), FrameworkError>>,
    pub minimap_navigate: Option<
        fn(
            &mut AppContext,
            StableNodeId,
            super::text_edit::TextEditorKind,
            u64,
            ScrollOffset,
        ) -> Handled,
    >,
    pub close_text_atom: Option<fn(&mut AppContext, DocumentId, &str) -> Handled>,
    pub pinch: Option<PinchOps>,
}

impl PointerOps {
    pub const EMPTY: Self = Self {
        press_early: None,
        press_within: None,
        press: None,
        presses_before_focus: false,
        corner_press: None,
        prepare_context_menu: None,
        select_on_focus_entry: None,
        column_edge_at: None,
        cursor_at: None,
        wheel_pre_overlay: None,
        wheel_post_overlay: None,
        is_value_range: false,
        cancel_capture: None,
        end_value_drag: None,
        is_segmented_option: false,
        segmented_option_tab_stop: None,
        focus_segmented_option: None,
        is_scrollable_editor: false,
        apply_scroll: None,
        note_scroll: None,
        hold_scrollbars: None,
        minimap_navigate: None,
        close_text_atom: None,
        pinch: None,
    };
}

/// Per-node accessibility action dispatch behavior.
#[derive(Clone, Copy, Default)]
pub struct A11yBehavior {
    pub activate_context_menu_index: Option<fn(&mut AppContext, StableNodeId, usize) -> Handled>,
    pub focus_context_menu_index: Option<fn(&mut AppContext, StableNodeId, usize) -> Handled>,
    pub activate_select_option:
        Option<fn(&mut AppContext, StableNodeId, u16) -> Result<Option<bool>, FrameworkError>>,
    pub adjust_range: Option<fn(&mut AppContext, StableNodeId, RangeAdjustment) -> Handled>,
    pub step: Option<fn(&mut AppContext, StableNodeId, i32) -> Handled>,
    pub set_expanded: Option<fn(&mut AppContext, StableNodeId, bool) -> Handled>,
    pub set_text: Option<fn(&mut AppContext, StableNodeId, &str) -> Handled>,
    pub set_range_value: Option<fn(&mut AppContext, StableNodeId, f64) -> Handled>,
}

impl A11yBehavior {
    pub const EMPTY: Self = Self {
        activate_context_menu_index: None,
        focus_context_menu_index: None,
        activate_select_option: None,
        adjust_range: None,
        step: None,
        set_expanded: None,
        set_text: None,
        set_range_value: None,
    };
}

/// Per-node overlay/modal/menu/tooltip behavior.
#[derive(Clone, Copy, Default)]
pub struct OverlayBehavior {
    /// Write what the host shows into the surface's `open`.
    pub note_open: Option<fn(&mut AppContext, StableNodeId, bool) -> Result<(), FrameworkError>>,
    /// Make the host show what the surface's `open` says.
    pub sync_open: Option<fn(&mut AppContext, StableNodeId) -> Result<(), FrameworkError>>,
    pub announce_close_request: Option<
        fn(
            &mut AppContext,
            StableNodeId,
            nana_ui_core::DialogCloseTrigger,
        ) -> Result<(), FrameworkError>,
    >,
    pub announce_confirm_intent: Option<
        fn(&mut AppContext, StableNodeId, crate::ConfirmIntent) -> Result<(), FrameworkError>,
    >,
    pub dismiss_context_menu: Option<fn(&mut AppContext, StableNodeId) -> Handled>,
    pub note_tooltip: Option<fn(&mut AppContext, StableNodeId, bool) -> Result<(), FrameworkError>>,
    pub open_hover_card: Option<fn(&mut AppContext, StableNodeId) -> Handled>,
    pub close_hover_card: Option<fn(&mut AppContext, StableNodeId) -> Handled>,
    /// Whether this overlay panel claims focus when opened (default `true` for modals,
    /// `None` for non-panel overlays).
    pub focus_on_open: Option<fn(&AppContext, StableNodeId) -> bool>,
    /// Whether Escape dismisses this overlay panel.
    pub close_on_escape: Option<fn(&AppContext, StableNodeId) -> bool>,
    /// The node is a modal surface: what may close it, and its actions.
    pub modal: Option<&'static ModalOps>,
}

/// What a modal surface tells the overlay stack about itself.
pub struct ModalOps {
    /// Whether `trigger` may close the surface now.
    pub allows_close: fn(&AppContext, StableNodeId, nana_ui_core::DialogCloseTrigger) -> bool,
    /// The surface's part in activating the node `within` it. `None` for a
    /// surface with no action slots: the search goes on to its ancestors.
    pub actions: Option<fn(&AppContext, StableNodeId, StableNodeId) -> Option<ModalAction>>,
    /// Where focus lands on opening, and the action slots in order.
    pub initial_focus: Option<
        fn(&AppContext, StableNodeId) -> Option<(crate::ModalInitialFocus, Vec<StableNodeId>)>,
    >,
    /// The children the surface must have, in order, once assembled.
    pub expected_slots:
        Option<fn(&AppContext, StableNodeId) -> Result<Vec<StableNodeId>, FrameworkError>>,
}

impl ModalOps {
    /// A surface with slots ([`crate::ModalSurface`]).
    pub const fn surface<T: crate::ModalSurface>() -> Self {
        Self {
            allows_close: AppContext::modal_allows_close::<T>,
            actions: Some(AppContext::modal_action::<T>),
            initial_focus: Some(AppContext::modal_focus_policy::<T>),
            expected_slots: Some(AppContext::modal_expected_slots::<T>),
        }
    }

    /// A modal with no slots, closed by whatever `allows_close` says.
    pub const fn bare(
        allows_close: fn(&AppContext, StableNodeId, nana_ui_core::DialogCloseTrigger) -> bool,
    ) -> Self {
        Self {
            allows_close,
            actions: None,
            initial_focus: None,
            expected_slots: None,
        }
    }
}

/// A node inside a modal surface, as the surface sees it.
#[derive(Clone, Copy, Debug)]
pub struct ModalAction {
    pub root: StableNodeId,
    /// The surface's close button, when the node is in it.
    pub close_action: Option<StableNodeId>,
    /// The surface is busy and the node is one of its actions.
    pub busy: bool,
    pub intent: Option<crate::ConfirmIntent>,
}

impl OverlayBehavior {
    pub const EMPTY: Self = Self {
        note_open: None,
        sync_open: None,
        announce_close_request: None,
        announce_confirm_intent: None,
        dismiss_context_menu: None,
        note_tooltip: None,
        open_hover_card: None,
        close_hover_card: None,
        focus_on_open: None,
        close_on_escape: None,
        modal: None,
    };

    /// A surface whose `open` and its host follow each other.
    pub const fn opens<T: crate::OpenSurface>() -> Self {
        Self {
            note_open: Some(AppContext::note_open::<T>),
            sync_open: Some(AppContext::sync_open::<T>),
            ..Self::EMPTY
        }
    }
}

/// Per-node focus change/settle behavior.
#[derive(Clone, Copy, Default)]
pub struct FocusBehavior {
    pub on_blur_settle: Option<fn(&mut AppContext, DocumentId) -> Handled>,
    pub on_focus_lost: Option<fn(&mut AppContext, StableNodeId) -> Handled>,
}

/// One kind of resize handle: the bar between two panes of a split, of a
/// dock, or beside a workspace region. The router knows handles only through
/// this table, so a press near one, the cursor over it and the arrow keys on
/// it are routed the same way for every kind.
pub struct ResizeHandleOps {
    /// Which kind answers first where two are within reach of one point;
    /// lower first. The cursor and the press ask in the same order.
    pub rank: u8,
    /// The component type these handles resize: a handle's nearest ancestor
    /// of this type is the container its slop may reach into.
    pub owner_type: &'static str,
    /// The handle at a point or within slop of it; the last argument is what
    /// was hit there.
    pub near_hit: NearHit,
    pub is_handle: fn(&AppContext, StableNodeId) -> bool,
    /// Start dragging the handle with this pointer.
    pub begin: fn(&mut AppContext, DocumentId, u64, StableNodeId, f32, f32, Duration) -> Handled,
    /// Move the focused handle one keyboard step; the sign is the direction.
    pub adjust_focused: Option<fn(&mut AppContext, DocumentId, f32) -> Handled>,
}

/// Generic pointer-active overlay chrome lane (e.g. scrollbars).
#[derive(Clone, Copy)]
pub struct ChromeLaneOps {
    pub near_hit: fn(
        &AppContext,
        f32,
        f32,
        Option<StableNodeId>,
    ) -> Option<(StableNodeId, nana_ui_core::ScrollbarAxis)>,
    pub hot_sync: fn(
        &mut AppContext,
        DocumentId,
        u64,
        Option<(StableNodeId, nana_ui_core::ScrollbarAxis)>,
    ) -> Result<(), FrameworkError>,
    pub begin_drag:
        fn(&mut AppContext, u64, StableNodeId, nana_ui_core::ScrollbarAxis, f32, f32) -> Handled,
}

/// Pre-capture pointer intercept for direct surface editors/terminals.
#[derive(Clone, Copy)]
pub struct PreCapturePointerHook {
    pub rank: u8,
    pub skip_activation_click: bool,
    pub handle: fn(
        &mut AppContext,
        DocumentId,
        Option<StableNodeId>,
        u64,
        u8,
        f32,
        f32,
        bool,
        Duration,
    ) -> Handled,
}

/// Outside-press dismissal hook run at pointer down.
#[derive(Clone, Copy)]
pub struct OutsidePressHook {
    pub rank: u8,
    pub consume_on_dismiss: bool,
    pub handle: fn(&mut AppContext, Option<StableNodeId>) -> Handled,
}

/// Drag-source hit probe for container-managed draggable items (e.g. dock tabs).
#[derive(Clone, Copy)]
pub struct PressDragSourceOps {
    pub near_source:
        fn(&AppContext, DocumentId, f32, f32, Option<StableNodeId>, bool) -> Option<StableNodeId>,
    pub begin_drag: fn(&mut AppContext, DocumentId, u64, StableNodeId, f32, f32) -> Handled,
}

/// Secondary press reaction hook (e.g. list selection updates on press).
#[derive(Clone, Copy)]
pub struct PressListenerHook(pub fn(&mut AppContext, StableNodeId, InputModifiers) -> Handled);

/// Cheap key summarizing a [`CustomInputSurfaceOps`]'s text-input/IME state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CustomTextInputKey {
    pub kind_tag: u8,
    pub blinks_caret: bool,
    pub node: Option<StableNodeId>,
    pub bounds: Option<LayoutBox>,
    pub revision: u64,
}

/// Open custom text/IME/key input surface contract (used by host surfaces,
/// terminals, rich editors, or external editor crates).
#[derive(Clone, Copy)]
pub struct CustomInputSurfaceOps {
    pub rank: u8,
    pub text_input_key: Option<fn(&AppContext, DocumentId) -> Option<CustomTextInputKey>>,
    pub text_input_context: Option<fn(&AppContext, DocumentId) -> Option<TextInputContext>>,
    pub pointer_move: Option<
        fn(&mut AppContext, DocumentId, StableNodeId, u64, f32, f32, InputModifiers) -> Handled,
    >,
    pub pre_press_text: Option<fn(&mut AppContext, DocumentId, &str) -> Handled>,
    pub pre_press_canonical_key: Option<
        fn(
            &mut AppContext,
            DocumentId,
            &nana_ui_input::KeyInput,
        ) -> Result<Option<InputDisposition>, FrameworkError>,
    >,
    pub press_keystroke: Option<
        fn(
            &mut AppContext,
            DocumentId,
            &str,
            Option<&str>,
            InputModifiers,
            &mut dyn HostServices,
        ) -> Result<Option<InputDisposition>, FrameworkError>,
    >,
    pub edit_action: Option<
        fn(
            &mut AppContext,
            DocumentId,
            &str,
            InputModifiers,
            &mut dyn HostServices,
        ) -> Result<Option<bool>, FrameworkError>,
    >,
    pub composition: Option<
        fn(
            &mut AppContext,
            DocumentId,
            &CompositionInput,
        ) -> Result<Option<InputDisposition>, FrameworkError>,
    >,
}

/// Key intercept before blocking overlays / sequential focus (e.g. menu bar shortcuts).
#[derive(Clone, Copy)]
pub struct PreBarrierKeyOps {
    pub toggle_keyboard: fn(&mut AppContext, StableNodeId) -> Handled,
    pub route_key: fn(&mut AppContext, DocumentId, &str, bool, bool, InputModifiers) -> Handled,
}

/// Pre-barrier Escape cancel hook (e.g. active reorder drag cancel).
#[derive(Clone, Copy)]
pub struct PreBarrierEscapeHook(pub fn(&mut AppContext, DocumentId) -> Handled);

/// Fallback Escape dismiss hook when no runtime modal overlay consumed Escape.
#[derive(Clone, Copy)]
pub struct OverlayEscapeHook(pub fn(&mut AppContext) -> Handled);

/// Dismissal filter for non-modal floating overlay surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayDismissPolicy {
    OnEscape,
    OnOutsidePress,
    Any,
}

/// Scope-bounded floating overlay dismiss hook.
#[derive(Clone, Copy)]
pub struct OverlayScopeDismissOps(
    pub  fn(
        &mut AppContext,
        Option<StableNodeId>,
        Option<StableNodeId>,
        OverlayDismissPolicy,
    ) -> Handled,
);

/// Active inline edit commit/cancel hook on Enter/Escape.
#[derive(Clone, Copy)]
pub struct InlineEditKeyHook(pub fn(&mut AppContext, DocumentId, bool) -> Handled);

/// Collection keyboard navigation & multi-selection handler (`rank`: lower runs first).
#[derive(Clone, Copy)]
pub struct CollectionNavOps {
    pub rank: u8,
    pub fallback_on_plain_navigation: bool,
    pub navigate: Option<fn(&mut AppContext, DocumentId, &str, bool, usize) -> Handled>,
    pub selection_key:
        Option<fn(&mut AppContext, DocumentId, &str, nana_ui_core::SelectionModifiers) -> Handled>,
}

/// Alt+Arrow modifier reorder hook.
#[derive(Clone, Copy)]
pub struct ModifierReorderKeyHook(pub fn(&mut AppContext, DocumentId, &str) -> Handled);

/// Hierarchy/tree navigation & F2 focused action hook.
#[derive(Clone, Copy)]
pub struct HierarchyKeyOps {
    pub f2_action:
        Option<fn(&mut AppContext, DocumentId, &str, nana_ui_core::SelectionModifiers) -> Handled>,
    pub navigate: Option<fn(&mut AppContext, DocumentId, crate::TreeNavigation) -> Handled>,
}

/// Roving-group directional navigation hook (e.g. segmented controls / tabs).
#[derive(Clone, Copy)]
pub struct RovingNavHook(pub fn(&mut AppContext, DocumentId, RovingFocusIntent) -> Handled);

/// Open key/choice adjustment hook for dropdown/select-like controls.
#[derive(Clone, Copy)]
pub struct ChoiceKeyHooks {
    pub adjust: fn(&mut AppContext, DocumentId, i32) -> Handled,
    pub commit: fn(&mut AppContext, DocumentId) -> Handled,
    pub commit_on_space: bool,
}

/// Virtual accessibility child action dispatcher.
#[derive(Clone, Copy)]
pub struct VirtualA11yActionHook(
    pub fn(&mut AppContext, DocumentId, StableNodeId, &crate::AccessibilityAction) -> Handled,
);

/// Value/range/curve accessibility action dispatcher.
#[derive(Clone, Copy)]
pub struct ValueControlA11yOps {
    pub is_value_target: fn(&AppContext, StableNodeId) -> bool,
    pub try_adjust: fn(&mut AppContext, StableNodeId, RangeAdjustment) -> Handled,
    pub try_set_text: fn(&mut AppContext, StableNodeId, &str) -> Handled,
}

/// Auto-overlay driver singleton capability.
#[derive(Clone, Copy)]
pub struct AutoOverlayDriver(pub fn(&mut AppContext, StableNodeId, Option<bool>) -> Handled);

/// Hover-card closer singleton capability.
#[derive(Clone, Copy)]
pub struct HoverCardCloser(pub fn(&mut AppContext, StableNodeId) -> Handled);

/// Window maximize/restore title-bar sync listener.
#[derive(Clone, Copy)]
pub struct WindowChromeSync(pub fn(&mut AppContext, DocumentId, bool));

/// Numeric input arrow-step & Enter-submit singleton capability.
#[derive(Clone, Copy)]
pub struct NumericStepOps {
    pub step: fn(&mut AppContext, DocumentId, i32) -> Handled,
    pub submit: fn(&mut AppContext, DocumentId) -> Handled,
    pub on_stepper: fn(&AppContext, StableNodeId, f32, f32) -> bool,
}

/// Menu-bar keyboard/aim singleton capability registered by `nana-ui-shell` (`MenuBar`).
#[derive(Clone, Copy)]
pub struct MenuBarOps {
    pub menu_aim_deadline: fn(&AppContext) -> Option<Duration>,
    pub is_menu_bar_node: fn(&AppContext, StableNodeId) -> bool,
    pub cancel_alt: fn(&mut AppContext),
}

/// Editing commands of a multiline editor, installed with the first [`crate::TextArea`].
#[derive(Clone, Copy)]
pub struct CodeEditorOps {
    pub update_diagnostic_hover_hit: fn(
        &mut AppContext,
        DocumentId,
        f32,
        f32,
        Option<StableNodeId>,
    ) -> Result<(), FrameworkError>,
    pub preserves_hover_card_editor_focus: fn(&AppContext, StableNodeId) -> bool,
    pub cancel_focused_selection_drag: fn(&mut AppContext, DocumentId) -> bool,
    pub cancel_focused_snippet: fn(&mut AppContext, DocumentId) -> Result<bool, FrameworkError>,
    pub focused_signature_showing: fn(&AppContext, DocumentId) -> bool,
    pub dismiss_focused_completion: fn(&mut AppContext, DocumentId) -> Result<bool, FrameworkError>,
    pub collapse_focused_selections:
        fn(&mut AppContext, DocumentId) -> Result<bool, FrameworkError>,
    pub advance_focused_snippet:
        fn(&mut AppContext, DocumentId, bool) -> Result<bool, FrameworkError>,
    pub focused_completion_active: fn(&AppContext, DocumentId) -> bool,
    pub move_focused_completion:
        fn(&mut AppContext, DocumentId, bool) -> Result<(), FrameworkError>,
    pub accept_focused_completion:
        fn(&mut AppContext, DocumentId, Option<usize>) -> Result<bool, FrameworkError>,
    pub toggle_comment: fn(&mut AppContext, DocumentId) -> Result<bool, FrameworkError>,
    pub indent: fn(&mut AppContext, DocumentId, bool) -> Result<bool, FrameworkError>,
    pub code_edit_typed: fn(&mut AppContext, DocumentId, char) -> Result<bool, FrameworkError>,
    pub sync_hover_card_focus: fn(&mut AppContext, StableNodeId),
    pub scroll_text_overlay_at: fn(&mut AppContext, DocumentId, f32, f32, isize) -> Handled,
    pub set_node_text_fold: fn(&mut AppContext, StableNodeId, crate::TextCodeFold, bool) -> Handled,
    pub unfold_text_folds_containing:
        fn(&mut AppContext, StableNodeId, &[usize]) -> Result<(), FrameworkError>,
    pub add_focused_text_cursor:
        fn(&mut AppContext, DocumentId, bool, Option<&mut dyn crate::TextShaper>) -> Handled,
    pub duplicate_focused_text_lines: fn(&mut AppContext, DocumentId) -> Handled,
    pub move_focused_text_lines:
        fn(&mut AppContext, DocumentId, crate::TextLineDirection) -> Handled,
    pub select_focused_text_occurrence: fn(&mut AppContext, DocumentId, bool) -> Handled,
    pub delete_focused_text_lines: fn(&mut AppContext, DocumentId) -> Handled,
    pub join_focused_text_lines: fn(&mut AppContext, DocumentId) -> Handled,
    pub prepare_snippet_edit: fn(&UiWorld, StableNodeId) -> Option<Box<dyn Any + Send>>,
    pub apply_snippet_edit: fn(
        Box<dyn Any + Send>,
        &str,
        &str,
        crate::TextSelection,
    ) -> Option<(
        String,
        crate::TextSelection,
        Box<dyn crate::mutation::TextEditorOverlayCmd>,
    )>,
}

/// Rich-text editor singleton capability registered by `nana-ui-code-editor`.
#[derive(Clone, Copy)]
pub struct RichEditorOps {
    pub focused_composing: fn(&AppContext, DocumentId) -> bool,
    pub edit_action_enabled:
        fn(&AppContext, StableNodeId, super::input::TextEditAction) -> Option<bool>,
    pub drag_deadline: fn(&AppContext) -> Option<Duration>,
}

/// Rich-text measurement & selection singleton capability registered by `nana-ui-widgets`.
#[derive(Clone, Copy)]
pub struct RichTextMeasureOps {
    pub text_selection_bounds: fn(&UiWorld, StableNodeId) -> Option<crate::LayoutBox>,
    pub focused_selected_text: fn(&AppContext, StableNodeId) -> Option<String>,
}

/// Auto-hide overlay driver capability registered by `nana-ui-widgets` (`MediaTransportBar`).
#[derive(Clone, Copy)]
pub struct AutoOverlayOps {
    pub has_active: fn(&AppContext) -> bool,
    pub deadline: fn(&AppContext) -> Option<Duration>,
    pub route: fn(&mut AppContext, DocumentId, super::auto_overlay::OverlayActivity),
}

/// Color picker eyedropper driver capability registered by `nana-ui-widgets` (`ColorField`).
#[derive(Clone, Copy)]
pub struct ColorPickerOps {
    pub event_type: TypeId,
    pub is_active: fn(&AppContext, StableNodeId) -> bool,
    pub on_eyedropper_changed: fn(&mut AppContext, bool),
    pub complete_color_pick: fn(&mut AppContext, StableNodeId, Option<[f32; 3]>) -> bool,
}

/// Toast dismiss-timer and stack membership capability registered by `nana-ui-widgets` (`Toast`, `ToastStack`).
#[derive(Clone, Copy)]
pub struct ToastOps {
    pub sync_node_timer: fn(&mut AppContext, StableNodeId) -> Result<(), FrameworkError>,
    pub stop_timer: fn(&mut AppContext, StableNodeId) -> Result<(), FrameworkError>,
    pub start_timer: fn(&mut AppContext, StableNodeId) -> Result<(), FrameworkError>,
    pub in_toast_stack: fn(&AppContext, StableNodeId) -> bool,
}

#[derive(Clone, Copy)]
pub struct NoteRichEditorScrollHook(
    pub fn(&mut AppContext, StableNodeId, ScrollOffset) -> Result<(), FrameworkError>,
);

/// Touch-scroll cancellation hook for selectable rich-text pointer drags.
#[derive(Clone, Copy)]
pub struct TouchTextDragOps {
    pub has_drag: fn(&AppContext, DocumentId, u64, StableNodeId) -> bool,
    pub end_drag: fn(&mut AppContext, DocumentId, u64, f32, f32, bool) -> Handled,
}

#[derive(Default)]
struct PointerHookExtensions(hashbrown::HashMap<TypeId, &'static dyn ErasedPointer>);

#[derive(Default)]
struct PointerOpsExtensions(hashbrown::HashMap<TypeId, &'static PointerOps>);

/// A control type's tag and its `(field, value)` pairs, or `None` for a view
/// of another type.
pub type InspectControlFn = fn(&dyn Any) -> Option<(&'static str, Vec<(&'static str, String)>)>;
/// Writes one field of the control at a node from text, or `None` when the
/// node holds another type.
pub type EditControlFn =
    fn(&mut AppContext, StableNodeId, &str, &str) -> Option<Result<(), String>>;

/// Reading and writing one control type's bindable fields as text
/// ([`TypeBehavior::control`]).
#[derive(Clone, Copy)]
pub struct ControlFields {
    pub inspect: InspectControlFn,
    pub edit: EditControlFn,
}

pub type HoverMoveFn =
    fn(&mut AppContext, DocumentId, Option<StableNodeId>, f32, f32, Duration) -> Handled;
pub type HoverClearFn = fn(&mut AppContext, DocumentId) -> Handled;
pub type PostLayoutDocFn = fn(&mut AppContext, DocumentId) -> Result<(), FrameworkError>;
pub type FrameTickFn = fn(&mut AppContext, Duration) -> Vec<StableNodeId>;
pub type OpenMenuKeyFn = fn(&mut AppContext, DocumentId, &str, bool) -> Handled;
pub type EditCancellerFn = fn(&mut AppContext, DocumentId) -> Handled;
pub type EditEnderFn = fn(&mut AppContext, DocumentId) -> Handled;

#[derive(Clone, Copy)]
pub struct HoverMoveHook(pub HoverMoveFn);
#[derive(Clone, Copy)]
pub struct HoverClearHook(pub HoverClearFn);
#[derive(Clone, Copy)]
pub struct PostLayoutDocHook(pub PostLayoutDocFn);
#[derive(Clone, Copy)]
pub struct FrameTickHook(pub FrameTickFn);
#[derive(Clone, Copy)]
pub struct OpenMenuKeyHook(pub OpenMenuKeyFn);
#[derive(Clone, Copy)]
pub struct EditCancellerHook(pub EditCancellerFn);
#[derive(Clone, Copy)]
pub struct EditEnderHook(pub EditEnderFn);

/// Open `TypeId`-indexed capability registry replacing the closed `Capabilities` struct.
#[derive(Default)]
pub struct CapabilityRegistry {
    singletons: hashbrown::HashMap<TypeId, Box<dyn Any + Send + Sync>>,
    channels: hashbrown::HashMap<TypeId, Box<dyn Any + Send + Sync>>,
}

impl CapabilityRegistry {
    /// Registers or replaces a typed singleton capability slot.
    pub fn set<T: Send + Sync + 'static>(&mut self, capability: T) {
        self.singletons
            .insert(TypeId::of::<T>(), Box::new(capability));
    }

    /// Reads a registered singleton capability slot.
    #[inline]
    pub fn get<T: 'static>(&self) -> Option<&T> {
        self.singletons
            .get(&TypeId::of::<T>())
            .and_then(|boxed| boxed.downcast_ref::<T>())
    }

    /// Appends `item` to the open multi-handler channel `T` if not already present.
    pub fn push_unique<T: Send + Sync + 'static>(&mut self, item: T, eq: fn(&T, &T) -> bool) {
        let entry = self
            .channels
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(Vec::<T>::new()));
        let list = entry
            .downcast_mut::<Vec<T>>()
            .expect("CapabilityRegistry channel type mismatch");
        if !list.iter().any(|existing| eq(existing, &item)) {
            list.push(item);
        }
    }

    /// Appends `item` to channel `T` if absent and keeps the channel sorted by `key`.
    pub fn push_unique_sorted<T: Send + Sync + 'static, K: Ord>(
        &mut self,
        item: T,
        eq: fn(&T, &T) -> bool,
        key: fn(&T) -> K,
    ) {
        self.push_unique(item, eq);
        if let Some(list) = self
            .channels
            .get_mut(&TypeId::of::<T>())
            .and_then(|entry| entry.downcast_mut::<Vec<T>>())
        {
            list.compact_sort_by_key(key);
        }
    }

    /// Reads all handlers registered on channel `T`.
    #[inline]
    pub fn handlers<T: 'static>(&self) -> &[T] {
        self.channels
            .get(&TypeId::of::<T>())
            .and_then(|entry| entry.downcast_ref::<Vec<T>>())
            .map_or(&[], Vec::as_slice)
    }

    /// Reads the `Copy` handler at `index` on channel `T`, allowing re-entrant `&mut AppContext` calls.
    #[inline]
    pub fn handler_at<T: Copy + 'static>(&self, index: usize) -> Option<T> {
        self.handlers::<T>().get(index).copied()
    }

    pub fn add_resize_handles(&mut self, ops: &'static ResizeHandleOps) {
        self.push_unique_sorted(ops, |a, b| std::ptr::eq(*a, *b), |ops| ops.rank);
    }

    pub fn add_hover_move(&mut self, f: HoverMoveFn) {
        self.push_unique(HoverMoveHook(f), |a, b| a.0 as usize == b.0 as usize);
    }

    pub fn add_hover_clear(&mut self, f: HoverClearFn) {
        self.push_unique(HoverClearHook(f), |a, b| a.0 as usize == b.0 as usize);
    }

    pub fn add_post_layout_doc(&mut self, f: PostLayoutDocFn) {
        self.push_unique(PostLayoutDocHook(f), |a, b| a.0 as usize == b.0 as usize);
    }

    pub fn add_frame_ticker(&mut self, f: FrameTickFn) {
        self.push_unique(FrameTickHook(f), |a, b| a.0 as usize == b.0 as usize);
    }

    pub fn add_open_menu_navigator(&mut self, f: OpenMenuKeyFn) {
        self.push_unique(OpenMenuKeyHook(f), |a, b| a.0 as usize == b.0 as usize);
    }

    pub fn add_choice_hook(&mut self, hook: &'static ChoiceKeyHooks) {
        self.push_unique(hook, |a, b| std::ptr::eq(*a, *b));
    }

    pub fn add_edit_canceller(&mut self, f: EditCancellerFn) {
        self.push_unique(EditCancellerHook(f), |a, b| a.0 as usize == b.0 as usize);
    }

    /// [`Self::add_edit_canceller`] for a live pointer drag: Escape ends the
    /// drag before it reverts a focused field's draft, whichever of the two
    /// components was created first.
    pub(crate) fn add_drag_canceller(&mut self, f: EditCancellerFn) {
        self.add_edit_canceller(f);
        if let Some(list) = self
            .channels
            .get_mut(&TypeId::of::<EditCancellerHook>())
            .and_then(|entry| entry.downcast_mut::<Vec<EditCancellerHook>>())
            && let Some(at) = list.iter().position(|hook| hook.0 as usize == f as usize)
        {
            list[..=at].rotate_right(1);
        }
    }

    pub fn add_edit_ender(&mut self, f: EditEnderFn) {
        self.push_unique(EditEnderHook(f), |a, b| a.0 as usize == b.0 as usize);
    }

    pub fn add_roving_navigator(
        &mut self,
        f: fn(&mut AppContext, DocumentId, RovingFocusIntent) -> Handled,
    ) {
        self.push_unique(RovingNavHook(f), |a, b| a.0 as usize == b.0 as usize);
    }

    pub fn add_chrome_lane(&mut self, ops: &'static ChromeLaneOps) {
        self.push_unique(ops, |a, b| std::ptr::eq(*a, *b));
    }

    pub fn add_pre_capture_pointer(&mut self, hook: &'static PreCapturePointerHook) {
        self.push_unique_sorted(hook, |a, b| std::ptr::eq(*a, *b), |h| h.rank);
    }

    pub fn add_outside_press(&mut self, hook: &'static OutsidePressHook) {
        self.push_unique_sorted(hook, |a, b| std::ptr::eq(*a, *b), |h| h.rank);
    }

    pub fn add_press_drag_source(&mut self, ops: &'static PressDragSourceOps) {
        self.push_unique(ops, |a, b| std::ptr::eq(*a, *b));
    }

    pub fn add_press_listener(
        &mut self,
        hook: fn(&mut AppContext, StableNodeId, InputModifiers) -> Handled,
    ) {
        self.push_unique(PressListenerHook(hook), |a, b| a.0 as usize == b.0 as usize);
    }

    pub fn add_input_surface(&mut self, ops: &'static CustomInputSurfaceOps) {
        self.push_unique_sorted(ops, |a, b| std::ptr::eq(*a, *b), |ops| ops.rank);
    }

    pub fn add_pre_barrier_key(&mut self, ops: &'static PreBarrierKeyOps) {
        self.push_unique(ops, |a, b| std::ptr::eq(*a, *b));
    }

    pub fn add_pre_barrier_escape(&mut self, f: fn(&mut AppContext, DocumentId) -> Handled) {
        self.push_unique(PreBarrierEscapeHook(f), |a, b| a.0 as usize == b.0 as usize);
    }

    pub fn add_overlay_escape(&mut self, f: fn(&mut AppContext) -> Handled) {
        self.push_unique(OverlayEscapeHook(f), |a, b| a.0 as usize == b.0 as usize);
    }

    pub fn set_overlay_scope_dismiss(
        &mut self,
        f: fn(
            &mut AppContext,
            Option<StableNodeId>,
            Option<StableNodeId>,
            OverlayDismissPolicy,
        ) -> Handled,
    ) {
        self.set(OverlayScopeDismissOps(f));
    }

    pub fn add_inline_edit_key(&mut self, f: fn(&mut AppContext, DocumentId, bool) -> Handled) {
        self.push_unique(InlineEditKeyHook(f), |a, b| a.0 as usize == b.0 as usize);
    }

    pub fn add_collection_nav(&mut self, ops: &'static CollectionNavOps) {
        self.push_unique_sorted(ops, |a, b| std::ptr::eq(*a, *b), |ops| ops.rank);
    }

    pub fn add_modifier_reorder_key(
        &mut self,
        f: fn(&mut AppContext, DocumentId, &str) -> Handled,
    ) {
        self.push_unique(ModifierReorderKeyHook(f), |a, b| {
            a.0 as usize == b.0 as usize
        });
    }

    pub fn add_hierarchy_key(&mut self, ops: &'static HierarchyKeyOps) {
        self.push_unique(ops, |a, b| std::ptr::eq(*a, *b));
    }

    pub fn add_virtual_a11y(
        &mut self,
        f: fn(&mut AppContext, DocumentId, StableNodeId, &crate::AccessibilityAction) -> Handled,
    ) {
        self.push_unique(VirtualA11yActionHook(f), |a, b| {
            a.0 as usize == b.0 as usize
        });
    }

    pub fn add_value_control_a11y(&mut self, ops: &'static ValueControlA11yOps) {
        self.push_unique(ops, |a, b| std::ptr::eq(*a, *b));
    }

    pub fn set_code_editor_ops(&mut self, ops: &'static CodeEditorOps) {
        self.set(*ops);
    }

    pub fn set_rich_editor_ops(&mut self, ops: &'static RichEditorOps) {
        self.set(*ops);
    }

    pub fn set_rich_text_measure_ops(&mut self, ops: &'static RichTextMeasureOps) {
        crate::world::presentation::register_rich_text_selection_bounds(ops.text_selection_bounds);
        self.set(*ops);
    }

    pub fn set_auto_overlay_ops(&mut self, ops: &'static AutoOverlayOps) {
        self.set(*ops);
    }

    pub fn set_color_picker_ops(&mut self, ops: ColorPickerOps) {
        self.set(ops);
    }

    pub fn set_toast_ops(&mut self, ops: ToastOps) {
        self.set(ops);
    }

    pub fn set_note_rich_editor_scroll(
        &mut self,
        f: fn(&mut AppContext, StableNodeId, ScrollOffset) -> Result<(), FrameworkError>,
    ) {
        self.set(NoteRichEditorScrollHook(f));
    }

    pub fn set_touch_text_drag_ops(&mut self, ops: TouchTextDragOps) {
        self.set(ops);
    }

    pub fn set_menu_bar_ops(&mut self, ops: &'static MenuBarOps) {
        self.set(*ops);
    }

    pub fn add_pointer_hooks<C: View>(&mut self, hooks: &'static NodePointerHooks<C>) {
        if let Some(table) = self
            .singletons
            .get_mut(&TypeId::of::<PointerHookExtensions>())
            .and_then(|b| b.downcast_mut::<PointerHookExtensions>())
        {
            table.0.insert(TypeId::of::<C>(), hooks);
        } else {
            let mut table = PointerHookExtensions::default();
            table.0.insert(TypeId::of::<C>(), hooks);
            self.set(table);
        }
    }

    pub(crate) fn pointer_hooks_for(&self, type_id: TypeId) -> Option<&'static dyn ErasedPointer> {
        self.get::<PointerHookExtensions>()
            .and_then(|table| table.0.get(&type_id).copied())
    }

    pub fn add_pointer_ops<C: View>(&mut self, ops: &'static PointerOps) {
        if let Some(table) = self
            .singletons
            .get_mut(&TypeId::of::<PointerOpsExtensions>())
            .and_then(|b| b.downcast_mut::<PointerOpsExtensions>())
        {
            table.0.insert(TypeId::of::<C>(), ops);
        } else {
            let mut table = PointerOpsExtensions::default();
            table.0.insert(TypeId::of::<C>(), ops);
            self.set(table);
        }
    }

    pub(crate) fn pointer_ops_for(&self, type_id: TypeId) -> Option<&'static PointerOps> {
        self.get::<PointerOpsExtensions>()
            .and_then(|table| table.0.get(&type_id).copied())
    }
}
