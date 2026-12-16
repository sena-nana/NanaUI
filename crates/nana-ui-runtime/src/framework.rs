/// Evaluate `$body` with `$C` naming the component type behind a plain
/// editor kind, so each generic editor operation dispatches in one place.
#[cfg(feature = "charts")]
mod charts;
#[cfg(feature = "charts")]
pub(crate) use charts::CHART_POINTER;
mod choice;
mod events;
pub(crate) use events::ErasedOn;
mod frame;
mod input;
pub use input::{
    ActiveDragSession, DragSource, HeadlessInput, InputBindError, InputCounters, InputProbe,
    InputRouteError, InputRouteOutcome, RoutedEvent, TextEditAction,
};
pub(crate) use input::{DRAG_SLOP, LINE_SCROLL_EXTENT, logical_rect, surrounding_window};
mod hooks;
mod keyboard;
mod lifecycle;
mod menu_bar_aim;
mod menu_bar_keys;
mod modal;
mod registry;
mod roving_focus;
pub(crate) use hooks::ActiveDragOps;
pub(crate) use hooks::ErasedInlineElision;
#[allow(unused_imports)]
pub use hooks::{
    A11yBehavior, AutoOverlayDriver, CapabilityRegistry, ChoiceKeyHooks, ChromeLaneOps,
    CollectionNavOps, CustomInputSurfaceOps, CustomTextInputKey, EditCancellerFn,
    EditCancellerHook, EditEnderFn, EditEnderHook, FocusBehavior, FrameTickFn, FrameTickHook,
    HierarchyKeyOps, HoverCardCloser, HoverClearFn, HoverClearHook, HoverMoveFn, HoverMoveHook,
    InlineEditKeyHook, KeyHook, ModalAction, ModalOps, ModifierReorderKeyHook, NumericStepOps,
    OpenMenuKeyFn, OpenMenuKeyHook, OutsidePressHook, OverlayBehavior, OverlayDismissPolicy,
    OverlayEscapeHook, OverlayScopeDismissOps, PointerOps, PostLayoutDocFn, PostLayoutDocHook,
    PreBarrierEscapeHook, PreBarrierKeyOps, PreCapturePointerHook, Press, PressDragSourceOps,
    PressListenerHook, PressOutcome, ResizeHandleOps, RovingNavHook, ValueControlA11yOps,
    VirtualA11yActionHook, WindowChromeSync,
};
pub use hooks::{InlineElisionOps, NodePointer, NodePointerHooks, NodeWheel, TypeBehavior};
pub(crate) use lifecycle::{TOOLTIP_ANCHOR_TAG, lifecycle_hooks};
pub(crate) use text_edit::Editable;
pub use text_edit::EditableHooks;
mod scroll;
mod select_menu;
mod smooth_scroll;
mod touch_scroll;
pub(crate) use select_menu::{
    DROPDOWN_MENU_POINTER, SEARCH_DROPDOWN_MENU_POINTER, SELECT_MENU_POINTER,
};
pub use touch_scroll::ScrollPhysics;
mod selection;
pub use selection::FormValidity;
#[cfg(feature = "rich-text")]
mod rich_text_input;
#[cfg(feature = "rich-text")]
pub(crate) use rich_text_input::RICH_TEXT_POINTER_OPS;
mod text_area_resize;
mod text_input;
mod value_input;
mod virtualize;
mod virtualize_retained;
use nana_ui_core::sort::CompactSort as _;
use std::{
    any::{Any, TypeId},
    collections::{HashMap, HashSet, VecDeque},
    fmt,
    future::Future,
    hash::Hash,
    marker::PhantomData,
    ops::Range,
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};

use nana_ui_core::{
    ActionId, ActionPickerNavigation, CommandPaletteEvent, ContextPredicate, KeyContext,
    LengthSpec, ThemeAppearance, TooltipConfig, TooltipPlacement, VirtualListLayout,
    VirtualListMaterializer, VirtualListWindow, VirtualTableLayout, VirtualTableMaterializer,
    VirtualTableWindow, VirtualTreeLayout,
};

#[cfg(test)]
use crate::Dialog;
use crate::{
    AccessibilityAction, AccessibilityActionRequest, ActionMenu, ActionMenuItem, Activate,
    AnimationFrame, Button, Checkbox, Chip, CodeEditing, CommandPalette, ComponentView,
    ContextMenu, ContextMenuEvent, DocumentId, Dropdown, EmptyState, FocusWithinChanged, FormField,
    FrameProfile, FrameProfiler, FrameStage, HoverCard, IconButton, LabeledValue, List, ListItem,
    ListItemSlots, ModalSlots, ModalSurface, MountState, MutationQueue, NodeKind, NumberChanged,
    NumberInput, OverlayChanged, OverlayHost, PointerHoverChanged, Popover, PopoverClosed,
    PopoverToggled, Progress, ProgressCancelled, RangeAdjustment, RangeChanged, RangeDragging,
    RangeField, RangeInput, RovingFocusIntent, ScrollAxes, ScrollChanged, ScrollLaidOut,
    ScrollMetrics, ScrollOffset, ScrollView, ScrollViewportChanged, SearchDropdown,
    SearchDropdownEvent, SecondaryPress, SegmentedControl, SegmentedOption,
    SegmentedSelectionRequested, Select, SettingsCollapsibleCard, SidebarFooterButton, SidebarRow,
    SidebarSection, SizeChanged, StableNodeId, Switch, Table, TableCell, TableRow, Tabs, TextArea,
    TextChanged, TextClamped, TextInput, TextInputState, TextPresenter, TextSelection,
    ToggleChanged, Tooltip, TreeView, UiWorld, UiWorldError, Workspace, XYPad, XYPadDragState,
    XYPadEvent,
    component_registry::{ComponentRegistry, ComponentTypeId, RegisterableComponent},
};

mod assemble;
mod auto_overlay;
pub(crate) use auto_overlay::OverlayActivity;
mod build;
pub(crate) use assemble::{AssembledKey, AssemblyKey};
mod directional_focus;
mod document_text;
mod overlay;
mod reactive;
pub(crate) mod text_edit;
mod text_history;
pub use assemble::AssemblyScope;
pub(crate) use assemble::reconcile_child_order;
pub(crate) use build::UiBuilder;
pub(crate) use overlay::overlay_kind_for_role;
pub use overlay::{
    ActiveRuntimeOverlay, OverlayKey, OverlayPointerDecision, OverlayPointerPhase,
    RuntimeOverlayKind,
};
pub use reactive::MountedView;
pub(crate) use reactive::{bound_view, stage_bound_node};
pub use text_edit::{TextDeleteKind, TextFindScope};
pub use text_history::TextEditOrigin;

const MAX_EVENTS_PER_UPDATE: usize = 16_384;

/// Joins assembly keys into a path ([`AppContext::assembly_path`]). Keys may
/// not contain it, so every keyed node stays reachable by path.
pub const ASSEMBLY_PATH_SEPARATOR: &str = "/";

/// Whether `key` may name a keyed child: non-empty and free of the path
/// separator.
pub(crate) fn valid_assembly_key(key: &str) -> bool {
    !key.is_empty() && !key.contains(ASSEMBLY_PATH_SEPARATOR)
}
pub(crate) const COMPONENT_FRAME_INTERVAL: Duration = Duration::from_millis(16);

pub trait View: Send + 'static {}

impl<T: Send + 'static> View for T {}

pub(crate) trait EditableText: ComponentView {
    type Change: Send + 'static;
    /// Which plain editor this is; `None` for a composite's search field.
    const PLAIN: Option<text_edit::TextEditorKind> = None;
    fn accepts_input(&self) -> bool;
    fn accepts_selection(&self) -> bool {
        self.accepts_input()
    }
    /// Replace the text of every active selection (single cursor replaces its
    /// own selection; multiple cursors each receive an insertion).
    fn replace_selection(&mut self, text: &str) -> bool;
    fn text_atoms(&self) -> &[crate::TextAtomSpan] {
        &[]
    }
    /// Whether a whole-value edit may land. `TextInput` enforces its length
    /// limit here; editors without a limit accept every value.
    fn accepts_edit_value(&self, _value: &str) -> bool {
        true
    }
    /// The committed number behind the text, for an editor that keeps one
    /// (`NumberInput`). The undo journal records it with the text.
    fn committed_number(&self) -> Option<f64> {
        None
    }
    /// Put back a committed number the undo journal recorded, announcing the
    /// move in the editor's own terms.
    fn restore_committed_number(&mut self, _number: f64, _cx: &mut ViewContext<'_, Self>)
    where
        Self: Sized,
    {
    }
    /// IME commit path: replace only the primary selection's text. This is
    /// the documented multi-cursor IME restriction — composition commits to
    /// the primary cursor alone and other cursors survive via offset
    /// remapping.
    fn commit_ime_text(&mut self, text: &str) -> bool {
        self.state_mut().replace_primary_selection(text)
    }
    /// `composing`: a preedit stands in for the selection, which is kept.
    fn delete_surrounding(
        &mut self,
        before_bytes: usize,
        after_bytes: usize,
        composing: bool,
    ) -> bool {
        self.state_mut()
            .delete_ime_surrounding(before_bytes, after_bytes, composing)
    }
    fn state(&self) -> &TextInputState;
    fn state_mut(&mut self) -> &mut TextInputState;
    fn change(&self) -> Self::Change;
    /// Whether the value lays out across multiple lines.
    fn is_multiline(&self) -> bool {
        false
    }
    /// Code-editor behaviors when the component opted in.
    fn code_editing(&self) -> Option<&CodeEditing> {
        None
    }
    fn set_value(&mut self, value: String) -> bool {
        if self.state().value == value {
            return false;
        }
        self.state_mut().replace_value(value);
        true
    }
}

fn text_changed(state: &TextInputState) -> TextChanged {
    TextChanged {
        value: state.value.clone(),
        selection: state.selection,
    }
}

/// Build a scroll offset that moves one axis and holds the other.
fn scroll_offset_on(axis: nana_ui_core::ScrollbarAxis, offset: f32, hold: f32) -> ScrollOffset {
    match axis {
        nana_ui_core::ScrollbarAxis::Horizontal => ScrollOffset { x: offset, y: hold },
        nana_ui_core::ScrollbarAxis::Vertical => ScrollOffset { x: hold, y: offset },
    }
}

impl EditableText for TextInput {
    type Change = TextChanged;
    const PLAIN: Option<text_edit::TextEditorKind> = Some(text_edit::TextEditorKind::Field);

    fn accepts_input(&self) -> bool {
        !self.disabled && !self.loading && !self.read_only
    }
    fn accepts_selection(&self) -> bool {
        !self.disabled && !self.loading
    }

    fn replace_selection(&mut self, text: &str) -> bool {
        self.replace_selection(text)
    }

    fn commit_ime_text(&mut self, text: &str) -> bool {
        self.commit_limited_ime(text)
    }

    fn accepts_edit_value(&self, value: &str) -> bool {
        TextInput::accepts_edit_value(self, value)
    }

    fn state(&self) -> &TextInputState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut TextInputState {
        &mut self.state
    }

    fn change(&self) -> TextChanged {
        text_changed(&self.state)
    }
}

impl EditableText for NumberInput {
    type Change = TextChanged;
    const PLAIN: Option<text_edit::TextEditorKind> = Some(text_edit::TextEditorKind::Number);

    fn accepts_input(&self) -> bool {
        self.accepts_input()
    }
    /// A read-only field's draft still selects, so its text can be copied.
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

    /// Whole-value edits (find and replace, transforms) are refused when
    /// they would put a control character in the draft.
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
        text_changed(&self.state)
    }
}

/// What of `text` a number draft takes. A number never holds control
/// characters: the newline or tab a host reports with Enter or Tab, an IME
/// commit ending in one, or a pasted cell's line break is dropped and the
/// rest kept. `None` when nothing but control characters was offered.
fn number_text(text: &str) -> Option<std::borrow::Cow<'_, str>> {
    if !text.chars().any(char::is_control) {
        return Some(std::borrow::Cow::Borrowed(text));
    }
    let kept: String = text
        .chars()
        .filter(|character| !character.is_control())
        .collect();
    (!kept.is_empty()).then_some(std::borrow::Cow::Owned(kept))
}

impl EditableText for TextArea {
    type Change = TextChanged;
    const PLAIN: Option<text_edit::TextEditorKind> = Some(text_edit::TextEditorKind::Area);

    fn accepts_input(&self) -> bool {
        !self.disabled && !self.read_only
    }
    fn accepts_selection(&self) -> bool {
        !self.disabled
    }

    fn is_multiline(&self) -> bool {
        true
    }

    fn code_editing(&self) -> Option<&CodeEditing> {
        self.code_editing.as_ref()
    }

    fn replace_selection(&mut self, text: &str) -> bool {
        self.replace_selection(text)
    }

    fn text_atoms(&self) -> &[crate::TextAtomSpan] {
        &self.atom_spans
    }

    fn state(&self) -> &TextInputState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut TextInputState {
        &mut self.state
    }

    fn change(&self) -> TextChanged {
        text_changed(&self.state)
    }
}

impl EditableText for SearchDropdown {
    type Change = SearchDropdownEvent;

    fn accepts_input(&self) -> bool {
        self.menu.opened && !self.inactive()
    }

    fn replace_selection(&mut self, text: &str) -> bool {
        self.replace_selection(text)
    }

    fn commit_ime_text(&mut self, text: &str) -> bool {
        // Composite search surfaces are single-selection and keep the
        // retained text state synchronized through their own replace path.
        self.replace_selection(text)
    }

    fn delete_surrounding(
        &mut self,
        before_bytes: usize,
        after_bytes: usize,
        composing: bool,
    ) -> bool {
        self.delete_surrounding(before_bytes, after_bytes, composing)
    }

    fn state(&self) -> &TextInputState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut TextInputState {
        &mut self.state
    }

    fn change(&self) -> SearchDropdownEvent {
        SearchDropdownEvent::Search(self.query_text().to_owned())
    }

    fn set_value(&mut self, value: String) -> bool {
        if self.query_text() == value {
            return false;
        }
        let _ = self.set_query(value);
        true
    }
}

impl EditableText for ContextMenu {
    type Change = ContextMenuEvent;

    fn accepts_input(&self) -> bool {
        self.open && self.searchable
    }

    fn replace_selection(&mut self, text: &str) -> bool {
        if !self.state.replace_selection(text) {
            return false;
        }
        self.apply_anchor();
        true
    }

    fn commit_ime_text(&mut self, text: &str) -> bool {
        // Searchable menus keep the committed text state synchronized through
        // their own replace path.
        self.replace_selection(text)
    }

    fn delete_surrounding(
        &mut self,
        before_bytes: usize,
        after_bytes: usize,
        composing: bool,
    ) -> bool {
        if !self
            .state
            .delete_ime_surrounding(before_bytes, after_bytes, composing)
        {
            return false;
        }
        self.apply_anchor();
        true
    }

    fn state(&self) -> &TextInputState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut TextInputState {
        &mut self.state
    }

    fn change(&self) -> ContextMenuEvent {
        ContextMenuEvent::Search(Arc::from(self.query_text()))
    }

    fn set_value(&mut self, value: String) -> bool {
        if self.query_text() == value {
            return false;
        }
        self.set_query(value);
        true
    }
}

impl EditableText for CommandPalette {
    type Change = CommandPaletteEvent;

    fn accepts_input(&self) -> bool {
        true
    }

    fn replace_selection(&mut self, text: &str) -> bool {
        self.replace_selection(text)
    }

    fn commit_ime_text(&mut self, text: &str) -> bool {
        // Composite palettes are single-selection and keep the retained text
        // state synchronized through their own replace path.
        self.replace_selection(text)
    }

    fn delete_surrounding(
        &mut self,
        before_bytes: usize,
        after_bytes: usize,
        composing: bool,
    ) -> bool {
        self.delete_surrounding(before_bytes, after_bytes, composing)
    }

    fn state(&self) -> &TextInputState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut TextInputState {
        &mut self.state
    }

    fn change(&self) -> CommandPaletteEvent {
        CommandPaletteEvent::Search(self.query_text().to_owned())
    }

    fn set_value(&mut self, value: String) -> bool {
        if self.query_text() == value {
            return false;
        }
        let _ = self.set_query(value);
        true
    }
}

#[derive(Debug, PartialEq, Eq, Hash)]
pub struct Entity<V: View> {
    id: StableNodeId,
    marker: PhantomData<fn() -> V>,
}

/// A typed handle is also the node's stable id.
///
/// Slots on composites (`ListItemSlots`, `DesktopShell`'s regions, ...) hold
/// `StableNodeId` because a slot is heterogeneous — a leading slot may carry an
/// icon, an avatar or a thumbnail. This conversion lets callers hand over an
/// `Entity` directly instead of spelling `.stable_id()` at every assignment.
impl<V: View> From<Entity<V>> for StableNodeId {
    fn from(entity: Entity<V>) -> Self {
        entity.id
    }
}

impl<V: View> Copy for Entity<V> {}

impl<V: View> Clone for Entity<V> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<V: View> Entity<V> {
    pub const fn from_stable_id(id: StableNodeId) -> Self {
        Self {
            id,
            marker: PhantomData,
        }
    }

    pub const fn stable_id(self) -> StableNodeId {
        self.id
    }
}

type BoxedEvent = (StableNodeId, TypeId, Box<dyn Any + Send>);
type ProgramMessage = Box<dyn Any + Send>;
/// A typed event handler behind one signature: the observer's id, its view,
/// the event, and the update's queues. Returns whether the handler asked for
/// its observer's assembler ([`ViewContext::reassemble`]).
type ErasedEventHandler = Box<
    dyn FnMut(
            DocumentId,
            StableNodeId,
            &mut dyn Any,
            &dyn Any,
            &mut MutationQueue,
            &mut VecDeque<BoxedEvent>,
            &mut Vec<ProgramMessage>,
            Duration,
            nana_ui_input::InputModifiers,
        ) -> bool
        + Send,
>;
struct EventHandler {
    key: Option<String>,
    observer: StableNodeId,
    callback: ErasedEventHandler,
}
type ActionHandler = Box<dyn FnMut(&mut AppContext) -> Result<(), FrameworkError> + Send>;

struct RegisteredAction {
    when: ContextPredicate,
    handler: ActionHandler,
}

/// Which loading animation a node runs ([`TypeBehavior::loading`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadingComponent {
    Button,
    Switch,
    Card,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct TooltipLifecycle {
    /// The overlay host the tooltip hangs under: the target itself, or for
    /// a target with children of its own (a [`crate::ListItem`]'s slots) a
    /// zero-size anchor under it, since a host shows only its active child.
    host: StableNodeId,
    overlay: StableNodeId,
    show_at: Option<Duration>,
    open: bool,
    /// Kept showing whatever the pointer does, until unpinned: a help
    /// button's hint, opened by pressing the button. Anchored on its target
    /// rather than the pointer, so it holds still.
    pinned: bool,
}

/// Timer state for a hover-triggered surface ([`crate::HoverCard`]). The
/// surface's own node is the lifecycle key; no overlay node is allocated —
/// the card content rides the trigger's subtree.
#[derive(Debug, Clone, Copy, Default)]
struct HoverCardLifecycle {
    preserve_editor_focus: bool,
    restore_focus: Option<StableNodeId>,
    show_at: Option<Duration>,
    close_at: Option<Duration>,
    open: bool,
    hover_opened: bool,
    hover_suppressed: bool,
}

pub(crate) trait DespawnTable: Send {
    fn forget_nodes(&mut self, removed: &HashSet<StableNodeId>);
    #[cfg(test)]
    fn any_present(&self, gone: &dyn Fn(&StableNodeId) -> bool) -> bool;
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

pub(crate) struct NodeSideMap<V>(pub(crate) HashMap<StableNodeId, V, crate::BuildIdHasher>);

impl<V> Default for NodeSideMap<V> {
    fn default() -> Self {
        Self(HashMap::default())
    }
}

impl<V> std::ops::Deref for NodeSideMap<V> {
    type Target = HashMap<StableNodeId, V, crate::BuildIdHasher>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<V> std::ops::DerefMut for NodeSideMap<V> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<V: Send + 'static> DespawnTable for NodeSideMap<V> {
    fn forget_nodes(&mut self, removed: &HashSet<StableNodeId>) {
        forget_nodes(&mut self.0, removed);
    }

    #[cfg(test)]
    fn any_present(&self, gone: &dyn Fn(&StableNodeId) -> bool) -> bool {
        self.0.keys().any(gone)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

pub(crate) struct NodeSideBTree<V>(pub(crate) std::collections::BTreeMap<StableNodeId, V>);

impl<V> Default for NodeSideBTree<V> {
    fn default() -> Self {
        Self(std::collections::BTreeMap::new())
    }
}

impl<V> std::ops::Deref for NodeSideBTree<V> {
    type Target = std::collections::BTreeMap<StableNodeId, V>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<V> std::ops::DerefMut for NodeSideBTree<V> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<V: Send + 'static> DespawnTable for NodeSideBTree<V> {
    fn forget_nodes(&mut self, removed: &HashSet<StableNodeId>) {
        if self.0.len() <= removed.len() {
            self.0.retain(|id, _| !removed.contains(id));
        } else {
            for id in removed {
                self.0.remove(id);
            }
        }
    }

    #[cfg(test)]
    fn any_present(&self, gone: &dyn Fn(&StableNodeId) -> bool) -> bool {
        self.0.keys().any(gone)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

pub(crate) struct PointerNodeTable<Tag: Send + 'static>(
    pub(crate) HashMap<(DocumentId, u64), StableNodeId, crate::BuildIdHasher>,
    std::marker::PhantomData<fn() -> Tag>,
);

impl<Tag: Send + 'static> Default for PointerNodeTable<Tag> {
    fn default() -> Self {
        Self(HashMap::default(), std::marker::PhantomData)
    }
}

impl<Tag: Send + 'static> std::ops::Deref for PointerNodeTable<Tag> {
    type Target = HashMap<(DocumentId, u64), StableNodeId, crate::BuildIdHasher>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<Tag: Send + 'static> std::ops::DerefMut for PointerNodeTable<Tag> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<Tag: Send + 'static> DespawnTable for PointerNodeTable<Tag> {
    fn forget_nodes(&mut self, removed: &HashSet<StableNodeId>) {
        self.0.retain(|_, target| !removed.contains(target));
    }

    #[cfg(test)]
    fn any_present(&self, gone: &dyn Fn(&StableNodeId) -> bool) -> bool {
        self.0.values().any(gone)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg_attr(not(feature = "charts"), allow(dead_code))]
pub(crate) struct NodePairTable<Tag: Send + 'static>(
    pub(crate) HashMap<StableNodeId, StableNodeId, crate::BuildIdHasher>,
    std::marker::PhantomData<fn() -> Tag>,
);

impl<Tag: Send + 'static> Default for NodePairTable<Tag> {
    fn default() -> Self {
        Self(HashMap::default(), std::marker::PhantomData)
    }
}

impl<Tag: Send + 'static> std::ops::Deref for NodePairTable<Tag> {
    type Target = HashMap<StableNodeId, StableNodeId, crate::BuildIdHasher>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<Tag: Send + 'static> std::ops::DerefMut for NodePairTable<Tag> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<Tag: Send + 'static> DespawnTable for NodePairTable<Tag> {
    fn forget_nodes(&mut self, removed: &HashSet<StableNodeId>) {
        self.0
            .retain(|owner, target| !removed.contains(owner) && !removed.contains(target));
    }

    #[cfg(test)]
    fn any_present(&self, gone: &dyn Fn(&StableNodeId) -> bool) -> bool {
        self.0.iter().any(|(k, v)| gone(k) || gone(v))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[derive(Default)]
pub(crate) struct TooltipTable {
    pub(crate) tooltips: HashMap<StableNodeId, TooltipLifecycle, crate::BuildIdHasher>,
    pub(crate) parts: HashMap<StableNodeId, StableNodeId, crate::BuildIdHasher>,
}

impl TooltipTable {
    pub(crate) fn insert_tooltip(&mut self, target: StableNodeId, tooltip: TooltipLifecycle) {
        self.remove_tooltip(target);
        if tooltip.host != target {
            self.parts.insert(tooltip.host, target);
        }
        self.parts.insert(tooltip.overlay, target);
        self.tooltips.insert(target, tooltip);
    }

    pub(crate) fn remove_tooltip(&mut self, target: StableNodeId) -> Option<TooltipLifecycle> {
        let tooltip = self.tooltips.remove(&target)?;
        self.parts.remove(&tooltip.host);
        self.parts.remove(&tooltip.overlay);
        Some(tooltip)
    }
}

impl DespawnTable for TooltipTable {
    fn forget_nodes(&mut self, removed: &HashSet<StableNodeId>) {
        for &id in removed {
            self.remove_tooltip(id);
            if let Some(target) = self.parts.get(&id).copied() {
                self.remove_tooltip(target);
            }
        }
    }

    #[cfg(test)]
    fn any_present(&self, gone: &dyn Fn(&StableNodeId) -> bool) -> bool {
        self.tooltips
            .iter()
            .any(|(target, tooltip)| gone(target) || gone(&tooltip.overlay) || gone(&tooltip.host))
            || self.parts.keys().any(gone)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[derive(Default)]
pub(crate) struct ToastStackTable(
    pub(crate) HashMap<StableNodeId, crate::toast_stack::StackState, crate::BuildIdHasher>,
);

impl DespawnTable for ToastStackTable {
    fn forget_nodes(&mut self, removed: &HashSet<StableNodeId>) {
        self.0.retain(|stack, _| !removed.contains(stack));
        for state in self.0.values_mut() {
            let mut orphans = Vec::new();
            state.entries.retain(|entry| {
                if removed.contains(&entry.slot) {
                    return false;
                }
                if removed.contains(&entry.toast) {
                    orphans.push(entry.slot);
                    return false;
                }
                true
            });
            state.orphans.extend(orphans);
        }
    }

    #[cfg(test)]
    fn any_present(&self, gone: &dyn Fn(&StableNodeId) -> bool) -> bool {
        self.0.iter().any(|(stack, state)| {
            gone(stack)
                || state
                    .entries
                    .iter()
                    .any(|entry| gone(&entry.slot) || gone(&entry.toast))
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

pub(crate) struct OverlayActivationToken(pub(crate) u64);
pub(crate) struct PaneTreeSlots(pub(crate) HashMap<Arc<str>, StableNodeId>);
pub(crate) struct ScrollbarHold(pub(crate) Duration);
pub(crate) struct MenuAim(pub(crate) Duration);
pub(crate) struct MediaBoundBar(pub(crate) Option<f64>);
pub(crate) struct RichTextPressTag;

impl ComponentLifecycle {
    pub(crate) fn table<T: DespawnTable + 'static>(&self) -> Option<&T> {
        self.side_tables
            .get(&TypeId::of::<T>())
            .and_then(|table| table.as_any().downcast_ref::<T>())
    }

    pub(crate) fn table_mut<T: DespawnTable + Default + 'static>(&mut self) -> &mut T {
        self.side_tables
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(T::default()))
            .as_any_mut()
            .downcast_mut::<T>()
            .expect("DespawnTable type mismatch")
    }

    pub(crate) fn forget_nodes(&mut self, removed: &HashSet<StableNodeId>) {
        for table in self.side_tables.values_mut() {
            table.forget_nodes(removed);
        }
    }

    /// Records `target`'s tooltip, in place of any it had.
    fn insert_tooltip(&mut self, target: StableNodeId, tooltip: TooltipLifecycle) {
        self.table_mut::<TooltipTable>()
            .insert_tooltip(target, tooltip);
    }

    /// Forgets `target`'s tooltip and what led back to it.
    fn remove_tooltip(&mut self, target: StableNodeId) -> Option<TooltipLifecycle> {
        self.table_mut::<TooltipTable>().remove_tooltip(target)
    }

    fn tooltips(&self) -> Option<&TooltipTable> {
        self.table::<TooltipTable>()
    }

    fn tooltips_mut(&mut self) -> &mut TooltipTable {
        self.table_mut::<TooltipTable>()
    }
}

#[derive(Default)]
struct ComponentLifecycle {
    now: Duration,
    pointer_positions: HashMap<(DocumentId, u64), (f32, f32), crate::BuildIdHasher>,
    pointer_velocities:
        HashMap<(DocumentId, u64), ((f32, f32), Duration, f32), crate::BuildIdHasher>,
    loading: HashMap<StableNodeId, LoadingComponent, crate::BuildIdHasher>,
    overlay_pointer_sequences: HashSet<(DocumentId, u64), crate::BuildIdHasher>,
    overlay_outside_presses: HashMap<(DocumentId, u64), (StableNodeId, u64), crate::BuildIdHasher>,
    next_overlay_activation_token: u64,
    split_hover_probe_last: HashMap<DocumentId, Duration, crate::BuildIdHasher>,
    wheel_scrolls: HashMap<StableNodeId, smooth_scroll::WheelScroll, crate::BuildIdHasher>,
    /// Where a wheel turn over a node goes on when nothing inside it takes
    /// it, in place of the node's parent ([`AppContext::set_wheel_target`]).
    wheel_targets: HashMap<StableNodeId, StableNodeId, crate::BuildIdHasher>,
    /// Reused across samples; callbacks may mutate wheel_scrolls while we walk.
    wheel_scroll_due: Vec<StableNodeId>,
    /// Touch gestures in flight, flings and bounces, and the physics they use.
    touch_scroll: touch_scroll::TouchScrolls,
    /// The scrollbar lane each pointer is on: the scroll view and the axis.
    scrollbar_hot: HashMap<
        (DocumentId, u64),
        (StableNodeId, nana_ui_core::ScrollbarAxis),
        crate::BuildIdHasher,
    >,
    /// Typed per-node / per-pointer side tables cleaned automatically on despawn.
    side_tables: hashbrown::HashMap<TypeId, Box<dyn DespawnTable>>,
}

impl ComponentLifecycle {
    fn begin_split_hover_probe(&mut self, document: DocumentId, now: Duration) -> bool {
        const HOVER_PROBE_INTERVAL: Duration = Duration::from_millis(8);
        if let Some(last) = self.split_hover_probe_last.get(&document)
            && now.saturating_sub(*last) < HOVER_PROBE_INTERVAL
        {
            return false;
        }
        self.split_hover_probe_last.insert(document, now);
        true
    }
}

type ActivationFn =
    Arc<dyn Fn(&mut AppContext, StableNodeId) -> Result<bool, FrameworkError> + Send + Sync>;

/// A toast's dismiss timer. The lifecycle clock can be stale when a toast
/// mounts or resumes after an idle stretch, so the timer first arms with a
/// one-frame timeline and only counts from the frame that wakes for it.
///
/// `Arming → Counting ⇄ Paused` (a pause from `Arming` keeps all of it), and
/// `Counting → Expired` once, when [`crate::ToastDismissed`] is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToastTimer {
    /// Waiting for the frame `remaining` counts from.
    Arming { remaining: Duration },
    /// `remaining` left at `started` on the lifecycle clock.
    Counting {
        started: Duration,
        remaining: Duration,
    },
    /// Held with `remaining` left.
    Paused { remaining: Duration },
    /// Ran out and asked for dismissal; it does not count again.
    Expired,
}

/// Reproject a component view whose concrete type the scheduler no longer
/// knows, via the typed `update_component` pipeline captured at stamp time.
type ChildReprojectFn = fn(&mut AppContext, StableNodeId) -> Result<(), FrameworkError>;

#[derive(Default)]
pub struct ExtensionRegistrar {
    actions: HashMap<ActionId, RegisteredAction>,
    presenters: Vec<Box<dyn TextPresenter>>,
    components: ComponentRegistry,
    activations: HashMap<TypeId, ActivationFn>,
    pointers: HashMap<TypeId, &'static dyn hooks::ErasedPointer>,
    view_types: HashMap<TypeId, registry::ViewType>,
    capability_ops: Vec<Box<dyn FnOnce(&mut hooks::CapabilityRegistry) + Send>>,
}

impl ExtensionRegistrar {
    pub fn register_action(
        &mut self,
        id: impl Into<ActionId>,
        when: ContextPredicate,
        handler: impl FnMut(&mut AppContext) -> Result<(), FrameworkError> + Send + 'static,
    ) -> Result<(), FrameworkError> {
        insert_action(&mut self.actions, id, when, handler)
    }

    pub fn register_presenter(
        &mut self,
        presenter: Box<dyn TextPresenter>,
    ) -> Result<(), FrameworkError> {
        let name = presenter.name().trim();
        if name.is_empty() {
            return Err(FrameworkError::InvalidPresenter);
        }
        if self
            .presenters
            .iter()
            .any(|existing| existing.name() == name)
        {
            return Err(FrameworkError::DuplicatePresenter(name.to_owned()));
        }
        self.presenters.push(presenter);
        Ok(())
    }

    pub fn register_component<C: RegisterableComponent>(&mut self) -> Result<(), FrameworkError> {
        self.components.register::<C>()
    }

    /// Register pointer/keyboard activation for `C`.
    ///
    /// Plugins call this from [`UiExtension::install`] instead of adding a
    /// type branch to [`AppContext::activate_node`].
    pub fn register_activation<C: View>(
        &mut self,
        handler: fn(&mut AppContext, Entity<C>) -> Result<bool, FrameworkError>,
    ) -> Result<(), FrameworkError> {
        let type_id = TypeId::of::<C>();
        if self.activations.contains_key(&type_id) {
            return Err(FrameworkError::DuplicateActivation);
        }
        self.activations.insert(
            type_id,
            Arc::new(move |context, id| handler(context, Entity::from_stable_id(id))),
        );
        Ok(())
    }

    /// Register hover, drag and wheel handling over every node of `C`, as a
    /// built-in installs it with [`TypeBehavior::pointer`].
    pub fn register_pointer<C: View>(
        &mut self,
        hooks: &'static NodePointerHooks<C>,
    ) -> Result<(), FrameworkError> {
        let type_id = TypeId::of::<C>();
        if self.pointers.contains_key(&type_id) {
            return Err(FrameworkError::DuplicateActivation);
        }
        self.pointers.insert(type_id, hooks);
        Ok(())
    }

    /// Registers `C`'s full [`ComponentView::BEHAVIOR`], reprojectors, and capability installer
    /// symmetrically with built-in components.
    pub fn register_behavior<C: ComponentView>(&mut self) -> Result<(), FrameworkError> {
        let type_id = TypeId::of::<C>();
        if self.view_types.contains_key(&type_id) {
            return Err(FrameworkError::DuplicateComponentType(
                std::any::type_name::<C>().to_owned(),
            ));
        }
        if let Some(activation) = C::BEHAVIOR.activation {
            self.register_activation(activation)?;
        }
        self.view_types
            .insert(type_id, registry::ViewType::of::<C>());
        Ok(())
    }

    /// Registers a singleton capability slot on the [`AppContext`].
    pub fn register_capability<T: Send + Sync + 'static>(&mut self, capability: T) {
        self.capability_ops
            .push(Box::new(move |caps| caps.set(capability)));
    }

    /// Registers an open handler on capability channel `T`.
    pub fn add_capability_handler<T: Send + Sync + 'static>(
        &mut self,
        handler: T,
        eq: fn(&T, &T) -> bool,
    ) {
        self.capability_ops
            .push(Box::new(move |caps| caps.push_unique(handler, eq)));
    }

    /// Registers a rank/key-sorted open handler on capability channel `T`.
    pub fn add_sorted_capability_handler<T: Send + Sync + 'static, K: Ord + 'static>(
        &mut self,
        handler: T,
        eq: fn(&T, &T) -> bool,
        key: fn(&T) -> K,
    ) {
        self.capability_ops.push(Box::new(move |caps| {
            caps.push_unique_sorted(handler, eq, key)
        }));
    }

    /// Registers resize-handle ops on the open resize-handle channel.
    pub fn add_resize_handles(&mut self, ops: &'static hooks::ResizeHandleOps) {
        self.capability_ops
            .push(Box::new(move |caps| caps.add_resize_handles(ops)));
    }

    /// Registers a frame ticker callback.
    pub fn add_frame_ticker(&mut self, hook: hooks::FrameTickFn) {
        self.capability_ops
            .push(Box::new(move |caps| caps.add_frame_ticker(hook)));
    }

    /// Registers a post-layout document callback.
    pub fn add_post_layout_doc(&mut self, hook: hooks::PostLayoutDocFn) {
        self.capability_ops
            .push(Box::new(move |caps| caps.add_post_layout_doc(hook)));
    }

    pub fn register_tags(
        &mut self,
        type_id: &'static str,
        tags: &'static [&'static str],
    ) -> Result<(), FrameworkError> {
        self.components.register_tags(type_id, tags)
    }
}

pub struct ViewContext<'a, V: View> {
    document: DocumentId,
    entity: Entity<V>,
    mutations: &'a mut MutationQueue,
    events: &'a mut VecDeque<BoxedEvent>,
    program_messages: &'a mut Vec<ProgramMessage>,
    now: Duration,
    modifiers: nana_ui_input::InputModifiers,
    reassemble: bool,
}

impl<V: View> ViewContext<'_, V> {
    /// From an `observe` handler that changed what a composite derives its
    /// children from: run the observer's assembler once the update delivering
    /// this event commits, as an `update_component` write would. Elsewhere the
    /// update already reassembles its own component and this does nothing.
    pub fn reassemble(&mut self) {
        self.reassemble = true;
    }

    pub const fn document(&self) -> DocumentId {
        self.document
    }

    /// Clear focus in this view's document (e.g., on Enter submit).
    pub fn blur(&mut self) {
        self.mutations.request_focus(self.document, None);
    }

    pub const fn entity(&self) -> Entity<V> {
        self.entity
    }

    /// The document's current animation clock sample for starting tracks.
    pub const fn now(&self) -> Duration {
        self.now
    }

    /// The modifier keys held by the pointer, wheel or key input whose
    /// routing raised this update: a Ctrl+click on a button reads `control`
    /// in its [`crate::Activate`] handler. Empty for whatever no such input
    /// raised (an accessibility action, a programmatic update, a timer).
    pub const fn modifiers(&self) -> nana_ui_input::InputModifiers {
        self.modifiers
    }

    pub fn mutations(&mut self) -> &mut MutationQueue {
        self.mutations
    }

    /// L3 motion handle for this view. Compiles to Motion IR.
    pub fn node(&mut self) -> crate::NodeMotion<'_> {
        self.mutations.node(self.entity.id, self.now)
    }

    pub fn transition(&mut self) -> crate::TransitionBuilder<'_> {
        self.node().transition()
    }

    pub fn emit<E: Send + 'static>(&mut self, event: E) {
        self.emit_boxed(TypeId::of::<E>(), Box::new(event));
    }

    /// [`Self::emit`] for an event already boxed with its `TypeId`.
    pub(crate) fn emit_boxed(&mut self, type_id: TypeId, event: Box<dyn Any + Send>) {
        self.events.push_back((self.entity.id, type_id, event));
    }

    /// Queue a `RuntimeProgram::Message` for the Scene host, keeping only the
    /// latest value of each message type.
    ///
    /// The host delivers the queued messages on the next frame
    /// (`RuntimeProgram::update`), not during the current input handler.
    ///
    /// Coalescing is by Rust type, so it is only what you want when the message
    /// type carries a *state* that supersedes its predecessor — a resize, a
    /// "theme changed", a redraw request. An application whose messages are one
    /// `enum` (the idiomatic shape) has a single type for everything, so two
    /// dispatches in the same frame would collapse into one and the first user
    /// action would be silently lost. Use [`Self::dispatch_program_all`] there.
    pub fn dispatch_program<M: Send + 'static>(&mut self, message: M) {
        let type_id = TypeId::of::<M>();
        self.program_messages
            .retain(|queued| queued.as_ref().type_id() != type_id);
        self.program_messages.push(Box::new(message));
    }

    /// Queue a `RuntimeProgram::Message` without dropping earlier ones.
    ///
    /// Every dispatched message reaches `RuntimeProgram::update` next frame, in
    /// dispatch order. This is the right entry point when one message type
    /// carries distinct user actions — typically a single application `enum`,
    /// where [`Self::dispatch_program`] would keep only the last of them.
    pub fn dispatch_program_all<M: Send + 'static>(&mut self, message: M) {
        self.program_messages.push(Box::new(message));
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameworkError {
    World(UiWorldError),
    /// A theme definition failed validation, so nothing was installed.
    ThemeCompile(nana_ui_core::ThemeCompileError),
    MissingView(StableNodeId),
    ViewType(StableNodeId),
    DuplicateAction(ActionId),
    InvalidAction,
    MissingAction(ActionId),
    ActionUnavailable(ActionId),
    DuplicateExtension(String),
    DuplicatePresenter(String),
    DuplicateComponentType(String),
    DuplicateComponentTag(String),
    MissingComponentType(String),
    InvalidComponentType,
    InvalidExtension,
    InvalidPresenter,
    InvalidInput,
    InvalidVirtualization,
    EventOverflow(StableNodeId),
    InvalidComponentValue(StableNodeId),
    InvalidComponentHierarchy {
        parent: StableNodeId,
        child: StableNodeId,
    },
    InvalidListItemSlots {
        item: StableNodeId,
        slot: Option<StableNodeId>,
    },
    InvalidFeedbackSlots {
        parent: StableNodeId,
        slot: Option<StableNodeId>,
    },
    InvalidModalSlots {
        parent: StableNodeId,
        slot: Option<StableNodeId>,
    },
    OverlayActivationTokenExhausted(StableNodeId),
    FrameDidNotSettle,
    DuplicateAssemblyKey {
        parent: StableNodeId,
        key: String,
    },
    DuplicateActivation,
}

impl fmt::Display for FrameworkError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::World(error) => error.fmt(formatter),
            Self::ThemeCompile(error) => error.fmt(formatter),
            Self::MissingView(id) => write!(formatter, "view {} does not exist", id.get()),
            Self::ViewType(id) => write!(formatter, "view {} has a different type", id.get()),
            Self::DuplicateAction(id) => write!(formatter, "action `{id}` is already registered"),
            Self::InvalidAction => formatter.write_str("action id must not be empty"),
            Self::MissingAction(id) => write!(formatter, "action `{id}` is not registered"),
            Self::ActionUnavailable(id) => {
                write!(formatter, "action `{id}` is unavailable in this context")
            }
            Self::DuplicateExtension(name) => {
                write!(formatter, "extension `{name}` is already installed")
            }
            Self::DuplicatePresenter(name) => {
                write!(formatter, "presenter `{name}` is already registered")
            }
            Self::DuplicateComponentType(name) => {
                write!(formatter, "component type `{name}` is already registered")
            }
            Self::DuplicateComponentTag(tag) => {
                write!(formatter, "component tag `{tag}` is already registered")
            }
            Self::MissingComponentType(name) => {
                write!(formatter, "component type `{name}` is not registered")
            }
            Self::InvalidComponentType => {
                formatter.write_str("component type id must not be empty")
            }
            Self::InvalidExtension => formatter.write_str("extension name must not be empty"),
            Self::InvalidPresenter => formatter.write_str("presenter name must not be empty"),
            Self::InvalidInput => formatter.write_str("input contains a non-finite coordinate"),
            Self::InvalidVirtualization => {
                formatter.write_str("virtualized component state is inconsistent")
            }
            Self::EventOverflow(id) => {
                write!(
                    formatter,
                    "view {} emitted too many events in one update",
                    id.get()
                )
            }
            Self::InvalidComponentValue(id) => {
                write!(
                    formatter,
                    "view {} received an invalid component value",
                    id.get()
                )
            }
            Self::InvalidComponentHierarchy { parent, child } => write!(
                formatter,
                "view {} is not a valid child of component {}",
                child.get(),
                parent.get()
            ),
            Self::InvalidListItemSlots { item, slot } => match slot {
                Some(slot) => write!(
                    formatter,
                    "view {} has an invalid list-item slot {}",
                    item.get(),
                    slot.get()
                ),
                None => write!(
                    formatter,
                    "view {} has duplicate list-item slots",
                    item.get()
                ),
            },
            Self::InvalidFeedbackSlots { parent, slot } => match slot {
                Some(slot) => write!(
                    formatter,
                    "view {} has an invalid feedback child slot {}",
                    parent.get(),
                    slot.get()
                ),
                None => write!(
                    formatter,
                    "view {} has duplicate feedback child slots",
                    parent.get()
                ),
            },
            Self::InvalidModalSlots { parent, slot } => match slot {
                Some(slot) => write!(
                    formatter,
                    "view {} has an invalid modal child slot {}",
                    parent.get(),
                    slot.get()
                ),
                None => write!(
                    formatter,
                    "view {} has duplicate modal child slots",
                    parent.get()
                ),
            },
            Self::OverlayActivationTokenExhausted(host) => write!(
                formatter,
                "overlay activation identity for host {} is exhausted",
                host.get()
            ),
            Self::FrameDidNotSettle => {
                formatter.write_str("runtime frame did not settle within the bounded pass limit")
            }
            Self::DuplicateAssemblyKey { parent, key } => write!(
                formatter,
                "assembly key `{key}` is duplicated under view {}",
                parent.get()
            ),
            Self::DuplicateActivation => {
                formatter.write_str("an activation handler is already registered for this type")
            }
        }
    }
}

impl std::error::Error for FrameworkError {}

impl From<UiWorldError> for FrameworkError {
    fn from(value: UiWorldError) -> Self {
        Self::World(value)
    }
}

/// Its message, so `?` reaches a host callback whose error is text
/// (`RuntimeProgram::Error = String`).
impl From<FrameworkError> for String {
    fn from(value: FrameworkError) -> Self {
        value.to_string()
    }
}

/// Stored view instances, type-erased dispatch registries, reproject triggers,
/// and framework-assembled child slot tables.
struct ComponentStore {
    views: crate::NodeMap<Box<dyn Any + Send>>,
    /// Opt-in reproject entry points keyed by node, registered from
    /// [`ComponentView::wants_child_reproject`] when a component view is
    /// stamped. The stored function reprojects through the typed
    /// `update_component` pipeline.
    child_reproject_views: HashMap<StableNodeId, ChildReprojectFn, crate::BuildIdHasher>,
    /// Opt-in reproject when installed metrics change, keyed by component type.
    metrics_reproject_types: HashMap<TypeId, ChildReprojectFn, crate::BuildIdHasher>,
    /// Opt-in reproject when the installed component recipes change, keyed by type.
    recipe_reproject_types: HashMap<
        TypeId,
        (ChildReprojectFn, nana_ui_core::ThemeDependencyMask),
        crate::BuildIdHasher,
    >,
    /// Opt-in reproject when the reduce-motion preference changes, keyed by type.
    reduced_motion_reproject_types: HashMap<TypeId, ChildReprojectFn, crate::BuildIdHasher>,
    /// Opt-in reproject when the host's text backend changes, keyed by type.
    text_backend_reproject_types: HashMap<TypeId, ChildReprojectFn, crate::BuildIdHasher>,
    /// Nodes whose children another view's projection reads, and that view:
    /// a child-structure change under the node reprojects it as well
    /// ([`AppContext::watch_child_structure`]).
    child_structure_owners: HashMap<StableNodeId, StableNodeId, crate::BuildIdHasher>,
    /// Nodes queued for one child-structure reproject; deduplicated per drain.
    pending_child_reprojects: Vec<StableNodeId>,
    /// Guards reentrant drains while a reproject commits its own mutations.
    draining_child_reprojects: bool,
    components: ComponentRegistry,
    activations: HashMap<TypeId, ActivationFn, crate::BuildIdHasher>,
    /// Pointer hooks extensions registered ([`ExtensionRegistrar::register_pointer`]).
    pointer_extensions: HashMap<TypeId, &'static dyn hooks::ErasedPointer, crate::BuildIdHasher>,
    /// [`update_erased`] per component type stamped through this context:
    /// emits the secondary-press, hover, focus-within and file-drop events on
    /// a node whose concrete type the router no longer knows.
    emitters: HashMap<TypeId, UpdateErasedFn, crate::BuildIdHasher>,
    /// [`update_erased`] per component type created through this context.
    reprojectors: HashMap<TypeId, UpdateErasedFn, crate::BuildIdHasher>,
    /// [`ComponentView::BEHAVIOR`] per component type created through this
    /// context.
    behaviors: HashMap<TypeId, hooks::ErasedBehavior, crate::BuildIdHasher>,
    assembled: HashMap<StableNodeId, assemble::ParentAssembly, crate::BuildIdHasher>,
    /// Reverse of `assembled`: a keyed child's declared parent and key when
    /// not kept inline on `NodeRecord::auto_view_slot`. The declared parent is
    /// identity; the world parent is placement, and the two differ only for
    /// nodes in `placed_assembled`.
    assembled_parent:
        HashMap<StableNodeId, (StableNodeId, assemble::AssemblyKey), crate::BuildIdHasher>,
    /// Keyed children [`AppContext::place_assembled`] moved out from under their
    /// declared parent. Reassembling that parent leaves them where they are;
    /// despawning it despawns them.
    placed_assembled: HashSet<StableNodeId, crate::BuildIdHasher>,
    /// Framework-assembled internal slot IDs and composite chrome bookkeeping,
    /// stored outside `ComponentView` values so caller writes cannot clobber
    /// them and views stay pure value descriptions.
    assembled_slots: HashMap<StableNodeId, Box<dyn Any + Send>, crate::BuildIdHasher>,
    /// The key a slot's root was declared with (`El::slot`): the composite
    /// places it, not the assembly, so it is no keyed child of anything, but
    /// [`AppContext::assembly_path`] still names it by that key.
    slot_keys: HashMap<StableNodeId, assemble::AssemblyKey, crate::BuildIdHasher>,
    /// Components whose assembler is running, so the `update_component` calls
    /// an assembler makes do not re-enter it.
    assembling: HashSet<StableNodeId, crate::BuildIdHasher>,
    next_id: u64,
}

impl Default for ComponentStore {
    fn default() -> Self {
        Self {
            views: crate::NodeMap::default(),
            child_reproject_views: HashMap::default(),
            metrics_reproject_types: HashMap::default(),
            recipe_reproject_types: HashMap::default(),
            reduced_motion_reproject_types: HashMap::default(),
            text_backend_reproject_types: HashMap::default(),
            child_structure_owners: HashMap::default(),
            pending_child_reprojects: Vec::new(),
            draining_child_reprojects: false,
            components: ComponentRegistry::with_builtins(),
            activations: HashMap::default(),
            pointer_extensions: HashMap::default(),
            emitters: HashMap::default(),
            reprojectors: HashMap::default(),
            behaviors: HashMap::default(),
            assembled: HashMap::default(),
            assembled_parent: HashMap::default(),
            placed_assembled: HashSet::default(),
            assembled_slots: HashMap::default(),
            slot_keys: HashMap::default(),
            assembling: HashSet::default(),
            next_id: 1,
        }
    }
}

/// Cross-frame layout memo, slice budget, and layout/frame profiling state.
#[derive(Default)]
struct LayoutDriver {
    frame_profiler: FrameProfiler,
    last_profile: FrameProfile,
    profiling: bool,
    /// How much placement a frame may do before it leaves what is out of
    /// view to later frames; `None` places everything. See
    /// [`AppContext::set_layout_slice_budget`].
    layout_slice_budget: Option<crate::LayoutSliceBudget>,
    /// Boxes this frame's layout passes placed, and when its first began:
    /// what the slice budget is spent against.
    frame_layout_spent: (usize, Option<Instant>),
    /// Cross-frame layout memo for [`AppContext::layout_document_with_frontier`].
    layout_cache: crate::RetainedLayoutCache,
    /// Nodes recomputed by the last layout pass (relayout + shape scope).
    last_layout_scope: Vec<StableNodeId>,
    /// Full (`force_full`) [`AppContext::layout_document`] calls on this context.
    layout_full_invocations: usize,
    /// Layout passes on this context, scoped and full.
    layout_invocations: usize,
    /// Cumulative wall time of the four `layout_document_observed` sub-stages
    /// (tooltip positioning, engine, writeback + commit, scroll metrics) over
    /// every layout pass since the last drain. Attribution inside the Layout
    /// stage, which the 13 `FrameStage`s report as one number.
    #[cfg(feature = "benchmark")]
    layout_substage_totals: [Duration; 4],
}

/// Event listeners, actions, extensions, focus-within, layout/size/clamp
/// observers, modal sync queues, and environment requests.
#[derive(Default)]
struct LifecycleHub {
    /// Modal surfaces whose declared `open` met a host or surface in the
    /// middle of its own update; they ask again once both are back
    /// (`drain_modal_syncs`).
    pending_modal_syncs: Vec<StableNodeId>,
    event_handlers: HashMap<(StableNodeId, TypeId), Vec<EventHandler>, crate::BuildIdHasher>,
    key_handlers: HashMap<StableNodeId, keyboard::KeyHandler, crate::BuildIdHasher>,
    /// Containers whose items the arrow keys walk ([`crate::RovingFocusGroup`]).
    roving_focus_groups:
        HashMap<StableNodeId, roving_focus::RovingGroupEntry, crate::BuildIdHasher>,
    event_dependencies:
        HashMap<StableNodeId, HashSet<(StableNodeId, TypeId)>, crate::BuildIdHasher>,
    actions: HashMap<ActionId, RegisteredAction>,
    extensions: HashSet<String>,
    /// Per document, the focused node the focus-within listeners last heard
    /// about and the listeners told it is inside them.
    focus_within: HashMap<DocumentId, (StableNodeId, Vec<StableNodeId>)>,
    /// Focus-within notices not yet delivered, some to a listener that is
    /// out being updated.
    pending_focus_within: Vec<(StableNodeId, bool)>,
    draining_focus_within: bool,
    /// ScrollViews to send [`ScrollLaidOut`] after the next layout pass.
    laid_out_notices: HashSet<StableNodeId, crate::BuildIdHasher>,
    /// Texts listening for [`TextClamped`], with the answer last sent.
    clamp_watchers: HashMap<StableNodeId, Option<bool>, crate::BuildIdHasher>,
    /// Nodes listening for [`SizeChanged`], with the size last sent.
    size_watchers: HashMap<StableNodeId, events::SizeWatch, crate::BuildIdHasher>,
    program_messages: Vec<ProgramMessage>,
    /// The system's reduce-motion preference as the host last reported it.
    system_reduced_motion: bool,
    /// The application's own choice, which wins over the system's.
    reduced_motion_override: Option<bool>,
    /// Lines one wheel notch scrolls, `[horizontal, vertical]`, as the host
    /// last reported them; `None` is one line.
    system_wheel_scroll_lines: Option<[f32; 2]>,
    /// The application's own lines per notch, which win over the system's.
    wheel_scroll_lines_override: Option<[f32; 2]>,
    /// `ColorField` nodes waiting for the host to launch a native screen color sampler.
    color_pick_requests: Vec<StableNodeId>,
}

/// Owns typed view state while [`UiWorld`] remains the retained UI authority.
pub struct AppContext {
    pub(crate) theme_signals: Vec<crate::view::Signal<Arc<nana_ui_core::CompiledTheme>>>,
    pub(crate) i18n_signals: Vec<crate::view::Signal<Arc<crate::i18n::LocalizedResolver>>>,
    pub(crate) media_env_signals: Vec<crate::view::Signal<nana_ui_core::MediaEnv>>,
    /// Boxed: the world is about 15 KiB, four fifths of the context, and
    /// held inline every move of a context (construction, `RuntimeDocument`)
    /// copied it through a frame over the 16 KiB stack budget. One pointer
    /// away costs the hot paths nothing measurable; see
    /// `docs/reference/resource-budgets.md`.
    world: Box<UiWorld>,
    store: ComponentStore,
    layout: LayoutDriver,
    lifecycle: LifecycleHub,
    component_lifecycle: ComponentLifecycle,
    /// Context-level capabilities registered lazily by the types created so far.
    pub(crate) capabilities: hooks::CapabilityRegistry,
    text_edit: text_edit::TextEditSession,
    /// Undo journals, one per editor node.
    text_histories: text_history::TextHistories,
    /// Input sources bound to this context and what routing keeps per
    /// source.
    input: input::InputState,
    /// Bindings, keyed lists and scopes of views mounted with
    /// [`Self::mount_view`].
    reactive: reactive::ReactiveHost,
}

/// Bookkeeping for multi-click selection inside a text editor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TextPointerClick {
    pub pointer_id: u64,
    pub node: StableNodeId,
    pub at: std::time::Duration,
    pub x: f32,
    pub y: f32,
    pub count: u8,
}

/// Published list gate state for retained sync.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct VirtualListPublished {
    range: Range<usize>,
    len: usize,
    total_extent: f32,
    activity: HashSet<StableNodeId>,
    fingerprint: u64,
}

/// Published table gate state for retained sync.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct VirtualTablePublished {
    rows: Range<usize>,
    columns: Range<usize>,
    frozen_rows: Range<usize>,
    frozen_columns: Range<usize>,
    row_len: usize,
    column_len: usize,
    row_extent: f32,
    column_extent: f32,
    layout_revision: u64,
    activity: HashSet<StableNodeId>,
    fingerprint: u64,
}

/// Application-owned mapping between visible data keys and retained component
/// entities. Positioned materialization also keeps explicitly retained and active
/// editing items, each under a bounded placement container.
#[derive(Debug)]
pub struct VirtualListItems<K, C: ComponentView> {
    materializer: VirtualListMaterializer<K>,
    entities: HashMap<K, Entity<C>>,
    containers: HashMap<K, Entity<crate::Stack>>,
    ime_owner: Option<StableNodeId>,
    published: Option<VirtualListPublished>,
    /// Rows size to their content; see [`Self::measured`].
    measured: bool,
    /// Rows were mounted or moved since the last measurement.
    pending_measure: bool,
    /// Bumped each time a measurement changed the layout's extents.
    measurements: u64,
    /// The data fingerprint and row count the mounted rows were placed
    /// under. While both hold, the indices they were placed at are current
    /// and a pass looks none of their keys up again.
    placed_under: Option<(u64, usize)>,
    /// The layout's row index writes already counted (Issue #262).
    index_writes_seen: u64,
}

/// Application-owned visible row/cell identities for a virtual Table. The
/// retained tree contains only the cross-product of the current row and column
/// windows.
#[derive(Debug)]
pub struct VirtualTableItems<R, C> {
    materializer: VirtualTableMaterializer<R, C>,
    rows: HashMap<R, Entity<TableRow>>,
    cells: HashMap<(R, C), Entity<TableCell>>,
    frozen_rows: Vec<Entity<TableRow>>,
    frozen_cells: Vec<Entity<TableCell>>,
    pin_mutations: MutationQueue,
    ime_owner: Option<StableNodeId>,
    published: Option<VirtualTablePublished>,
}

impl<R, C> Default for VirtualTableItems<R, C> {
    fn default() -> Self {
        Self {
            materializer: VirtualTableMaterializer::default(),
            rows: HashMap::new(),
            cells: HashMap::new(),
            frozen_rows: Vec::new(),
            frozen_cells: Vec::new(),
            pin_mutations: MutationQueue::new(),
            ime_owner: None,
            published: None,
        }
    }
}

impl<R, C> VirtualTableItems<R, C>
where
    R: Clone + Eq + Hash,
    C: Clone + Eq + Hash,
{
    pub fn mounted_rows(&self) -> &[R] {
        self.materializer.mounted_rows()
    }

    pub fn mounted_columns(&self) -> &[C] {
        self.materializer.mounted_columns()
    }

    pub fn row_entity(&self, key: &R) -> Option<Entity<TableRow>> {
        self.rows.get(key).copied()
    }

    /// The mounted rows, by key, in no particular order.
    pub(crate) fn rows(&self) -> impl Iterator<Item = (&R, &Entity<TableRow>)> {
        self.rows.iter()
    }

    pub fn cell_entity(&self, row: &R, column: &C) -> Option<Entity<TableCell>> {
        self.cells.get(&(row.clone(), column.clone())).copied()
    }

    pub(crate) fn publish_table(
        &mut self,
        layout: &VirtualTableLayout,
        pane: &nana_ui_core::VirtualTableFrozenWindow,
        activity: HashSet<StableNodeId>,
        fingerprint: u64,
    ) {
        self.published = Some(VirtualTablePublished {
            rows: pane.rows.body.range.clone(),
            columns: pane.columns.body.range.clone(),
            frozen_rows: pane.rows.frozen.clone(),
            frozen_columns: pane.columns.frozen.clone(),
            row_len: layout.row_count(),
            column_len: layout.column_count(),
            row_extent: layout.row_layout().total_extent(),
            column_extent: layout.column_layout().total_extent(),
            layout_revision: layout.revision(),
            activity,
            fingerprint,
        });
    }

    pub(crate) fn table_range_unchanged(
        &self,
        layout: &VirtualTableLayout,
        pane: &nana_ui_core::VirtualTableFrozenWindow,
        activity: &HashSet<StableNodeId>,
        fingerprint: u64,
    ) -> bool {
        self.published.as_ref().is_some_and(|published| {
            published.rows == pane.rows.body.range
                && published.columns == pane.columns.body.range
                && published.frozen_rows == pane.rows.frozen
                && published.frozen_columns == pane.columns.frozen
                && published.row_len == layout.row_count()
                && published.column_len == layout.column_count()
                && published.row_extent == layout.row_layout().total_extent()
                && published.column_extent == layout.column_layout().total_extent()
                && published.layout_revision == layout.revision()
                && published.activity == *activity
                && published.fingerprint == fingerprint
        })
    }
}

/// Application-owned mapping between visible flattened tree keys and retained
/// row entities. Collapsed descendants are not kept in the Runtime tree.
#[derive(Debug)]
pub struct VirtualTreeItems<K, C: ComponentView> {
    items: VirtualListItems<K, C>,
}

impl<K, C: ComponentView> Default for VirtualTreeItems<K, C> {
    fn default() -> Self {
        Self {
            items: VirtualListItems::default(),
        }
    }
}

impl<K, C> VirtualTreeItems<K, C>
where
    K: Clone + Eq + Hash,
    C: ComponentView,
{
    pub fn mounted_keys(&self) -> &[K] {
        self.items.mounted_keys()
    }

    pub fn entity(&self, key: &K) -> Option<Entity<C>> {
        self.items.entity(key)
    }
}

impl<K, C: ComponentView> Default for VirtualListItems<K, C> {
    fn default() -> Self {
        Self {
            materializer: VirtualListMaterializer::default(),
            entities: HashMap::new(),
            containers: HashMap::new(),
            ime_owner: None,
            published: None,
            measured: false,
            pending_measure: false,
            measurements: 0,
            placed_under: None,
            index_writes_seen: 0,
        }
    }
}

impl<K, C> VirtualListItems<K, C>
where
    K: Clone + Eq + Hash,
    C: ComponentView,
{
    /// Items whose rows take their content's height instead of the layout
    /// extent. The layout's extents are estimates until
    /// [`AppContext::sync_virtual_list_measured_with`] reads each mounted row
    /// back from the last layout pass; rows whose content wraps, clamps or
    /// expands need no height model in the application.
    pub fn measured() -> Self {
        Self {
            measured: true,
            ..Self::default()
        }
    }

    /// Whether rows were mounted or repositioned since they were last
    /// measured. Request another frame while this holds so the measuring sync
    /// sees their laid-out height.
    pub fn pending_measure(&self) -> bool {
        self.pending_measure
    }

    /// How many measuring syncs changed the layout's extents: equal before
    /// and after a sync, the layout is as it was.
    pub fn measurements(&self) -> u64 {
        self.measurements
    }

    pub fn mounted_keys(&self) -> &[K] {
        self.materializer.mounted()
    }

    pub fn entity(&self, key: &K) -> Option<Entity<C>> {
        self.entities.get(key).copied()
    }

    pub(crate) fn publish_list(
        &mut self,
        layout: &VirtualListLayout,
        window: &VirtualListWindow,
        activity: HashSet<StableNodeId>,
        fingerprint: u64,
    ) {
        self.published = Some(VirtualListPublished {
            range: window.range.clone(),
            len: layout.len(),
            total_extent: layout.total_extent(),
            activity,
            fingerprint,
        });
    }

    pub(crate) fn list_range_unchanged(
        &self,
        layout: &VirtualListLayout,
        window: &VirtualListWindow,
        activity: &HashSet<StableNodeId>,
        fingerprint: u64,
    ) -> bool {
        self.published.as_ref().is_some_and(|published| {
            published.range == window.range
                && published.len == layout.len()
                && published.total_extent == layout.total_extent()
                && published.activity == *activity
                && published.fingerprint == fingerprint
        })
    }
}

impl Default for AppContext {
    fn default() -> Self {
        Self::new()
    }
}

impl AppContext {
    pub fn new() -> Self {
        Self::from_world(UiWorld::new())
    }

    /// Wrap an existing retained tree.
    ///
    /// Hosts that already own node identity create nodes on a [`UiWorld`]
    /// then adopt it here. The component ID allocator still starts at 1 and
    /// skips live or retired IDs; do not treat allocated chrome IDs as host
    /// tree identities.
    pub fn from_world(world: UiWorld) -> Self {
        #[allow(unused_mut)]
        let mut context = Self {
            theme_signals: Vec::new(),
            i18n_signals: Vec::new(),
            media_env_signals: Vec::new(),
            world: Box::new(world),
            store: ComponentStore::default(),
            layout: LayoutDriver::default(),
            lifecycle: LifecycleHub::default(),
            component_lifecycle: ComponentLifecycle::default(),
            capabilities: hooks::CapabilityRegistry::default(),
            text_edit: text_edit::TextEditSession::default(),
            text_histories: text_history::TextHistories::default(),
            input: input::InputState::default(),
            reactive: reactive::ReactiveHost::default(),
        };
        #[cfg(feature = "syntax-highlighting")]
        {
            context
                .install(&crate::HighlightPresentation)
                .expect("default highlight presenter");
        }
        context
    }

    pub fn world(&self) -> &UiWorld {
        &self.world
    }

    /// The application's language: the one every node shapes its text in
    /// unless it, or a node above it, names its own
    /// ([`crate::MutationQueue::set_language`]). Only text whose language
    /// moves is shaped again.
    pub fn set_default_language(&mut self, language: Option<crate::LanguageTag>) {
        self.world.set_default_language(language);
    }

    /// Set the application's typography scale: an accessibility text size or
    /// a content size level. Text inherits it unless its window
    /// ([`Self::set_document_text_scale`]) or a scope above it
    /// ([`crate::MutationQueue::set_text_scale`]) sets its own. Only the text
    /// that inherits it lays out again, and layout follows only the metrics
    /// that moved. A scale that is not a positive finite number is ignored.
    pub fn set_default_text_scale(&mut self, scale: f32) {
        self.world.set_default_text_scale(scale);
    }

    /// Set one window's typography scale over the application's; `None`
    /// follows the application's again. Other windows are not visited.
    pub fn set_document_text_scale(&mut self, document: DocumentId, scale: Option<f32>) {
        self.world.set_document_text_scale(document, scale);
    }

    /// Install the catalog localized text resolves from; see
    /// [`crate::UiWorld::set_message_catalog`].
    pub fn set_message_catalog(&mut self, catalog: Option<Arc<dyn crate::MessageCatalog>>) {
        self.world.set_message_catalog(catalog);
        self.notify_i18n_signals();
    }

    /// Incrementally update `changed` messages in the active catalog; see
    /// [`crate::UiWorld::update_message_catalog`].
    pub fn update_message_catalog(
        &mut self,
        catalog: Arc<dyn crate::MessageCatalog>,
        changed: &[crate::MessageId],
    ) {
        self.world.update_message_catalog(catalog, changed);
        self.notify_i18n_signals();
    }

    /// Install the locale formatter; see [`crate::UiWorld::set_locale_formatter`].
    pub fn set_locale_formatter(&mut self, formatter: Arc<dyn crate::LocaleFormatter>) {
        self.world.set_locale_formatter(formatter);
        self.notify_i18n_signals();
    }

    /// Set the final fallback locale; see [`crate::UiWorld::set_fallback_locale`].
    pub fn set_fallback_locale(&mut self, locale: Option<nana_text::font::LanguageTag>) {
        self.world.set_fallback_locale(locale);
        self.notify_i18n_signals();
    }

    /// Set the missing-message policy; see [`crate::UiWorld::set_missing_message`].
    pub fn set_missing_message(&mut self, policy: crate::MissingMessage) {
        self.world.set_missing_message(policy);
        self.notify_i18n_signals();
    }

    /// Switch the application's locale. Every window without its own takes
    /// it in one transaction: the next frame shows all of it or none of it.
    pub fn set_default_locale(&mut self, locale: Option<crate::Locale>) {
        self.world.set_default_locale(locale);
        self.notify_i18n_signals();
    }

    /// Switch one window's locale; other windows are not visited.
    pub fn set_document_locale(&mut self, document: DocumentId, locale: Option<crate::Locale>) {
        self.world.set_document_locale(document, locale);
        self.notify_i18n_signals();
    }

    fn notify_i18n_signals(&mut self) {
        if self.i18n_signals.is_empty() {
            return;
        }
        let resolver = self.world.localized_resolver();
        self.i18n_signals.retain(|signal| {
            if signal.defined_at().is_none() {
                return false;
            }
            signal.set_if_changed(Arc::clone(&resolver));
            true
        });
    }

    pub(crate) fn notify_media_env_signals(&mut self) {
        if self.media_env_signals.is_empty() {
            return;
        }
        let env = self.world.media_env();
        self.media_env_signals.retain(|signal| {
            if signal.defined_at().is_none() {
                return false;
            }
            signal.set_if_changed(env);
            true
        });
    }

    /// Current live `@media` evaluation environment.
    pub fn media_env(&self) -> nana_ui_core::MediaEnv {
        self.world.media_env()
    }

    /// Replace the live `@media` evaluation environment and notify reactive
    /// `@media` subscribers when any field changes.
    pub fn set_media_env(&mut self, env: nana_ui_core::MediaEnv) -> bool {
        if !self.world.set_media_env(env) {
            return false;
        }
        self.notify_media_env_signals();
        true
    }

    /// Mutate the live `@media` evaluation environment in place and notify
    /// reactive `@media` subscribers when any field changes.
    pub fn update_media_env(&mut self, f: impl FnOnce(&mut nana_ui_core::MediaEnv)) -> bool {
        let mut next = self.world.media_env();
        f(&mut next);
        self.set_media_env(next)
    }

    /// Update the logical viewport dimensions carried by [`Self::media_env`]
    /// and notify reactive `@media` subscribers when either dimension changes.
    pub fn set_media_viewport(&mut self, width: f32, height: f32) -> bool {
        if !self.world.set_media_viewport(width, height) {
            return false;
        }
        self.notify_media_env_signals();
        true
    }

    /// Update the display scale factor (`resolution_dppx`) carried by
    /// [`Self::media_env`] and notify reactive `@media` subscribers when it
    /// changes.
    pub fn set_scale_factor(&mut self, scale_factor: f32) -> bool {
        if !self.world.set_scale_factor(scale_factor) {
            return false;
        }
        self.notify_media_env_signals();
        true
    }

    /// Register `@font-face` rules on the underlying [`UiWorld`] for host
    /// ingestion. Returns the number of newly queued rules.
    pub fn register_font_faces(&mut self, rules: &[nana_ui_core::FontFaceRule]) -> usize {
        self.world.register_font_faces(rules)
    }

    /// Drain newly registered `@font-face` rules waiting for host ingestion.
    pub fn take_pending_font_faces(&mut self) -> Vec<nana_ui_core::FontFaceRule> {
        self.world.take_pending_font_faces()
    }

    /// Whether view-layer motion is reduced: implicit property transitions
    /// ([`crate::view::Implicit`], `El::animate`), the enter, leave and move
    /// of [`crate::view::Transition`], and [`crate::PresenceLifecycle`] then
    /// land at once. Their logical values are committed as usual and every
    /// `Finished` they would have reported still arrives, on the next
    /// advance, so whatever waits for one moves on. The application's
    /// [`Self::set_reduced_motion`] wins; otherwise this follows the system
    /// preference the host reports.
    pub fn reduced_motion(&self) -> bool {
        self.lifecycle
            .reduced_motion_override
            .unwrap_or(self.lifecycle.system_reduced_motion)
    }

    /// The application's own choice, over the system preference (a
    /// "reduce motion" setting of its own). [`Self::follow_system_reduced_motion`]
    /// drops it.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.lifecycle.reduced_motion_override = Some(reduced);
        self.apply_reduced_motion();
    }

    /// Follow the system preference again.
    pub fn follow_system_reduced_motion(&mut self) {
        self.lifecycle.reduced_motion_override = None;
        self.apply_reduced_motion();
    }

    /// The system's reduce-motion preference. The hosted runtime reports it
    /// when a window's document is created and whenever it changes; an
    /// embedding host calls this itself.
    pub fn set_system_reduced_motion(&mut self, reduced: bool) {
        self.lifecycle.system_reduced_motion = reduced;
        self.apply_reduced_motion();
    }

    /// The system preference last reported through
    /// [`Self::set_system_reduced_motion`], whatever the application chose.
    pub fn system_reduced_motion(&self) -> bool {
        self.lifecycle.system_reduced_motion
    }

    /// The system's wheel scroll amount: how many lines one wheel notch
    /// scrolls, `[horizontal, vertical]`. A line wheel delta counts notches;
    /// scrolling multiplies it by [`Self::wheel_scroll_lines`], while wheel
    /// hooks (zoom, value steps) take the notches as they are. The hosted
    /// runtime reports it when a window's document is created and whenever
    /// it changes; an embedding host calls this itself. A negative or
    /// non-finite count is ignored.
    pub fn set_system_wheel_scroll_lines(&mut self, lines: [f32; 2]) {
        if valid_wheel_scroll_lines(lines) {
            self.lifecycle.system_wheel_scroll_lines = Some(lines);
        }
    }

    /// The application's own lines per notch, over the system's (a fixed
    /// scroll distance of its own). [`Self::follow_system_wheel_scroll_lines`]
    /// drops it. A negative or non-finite count is ignored.
    pub fn set_wheel_scroll_lines(&mut self, lines: [f32; 2]) {
        if valid_wheel_scroll_lines(lines) {
            self.lifecycle.wheel_scroll_lines_override = Some(lines);
        }
    }

    /// Scroll by the system's lines per notch again (the default).
    pub fn follow_system_wheel_scroll_lines(&mut self) {
        self.lifecycle.wheel_scroll_lines_override = None;
    }

    /// The lines one wheel notch scrolls, `[horizontal, vertical]`: the
    /// application's [`Self::set_wheel_scroll_lines`], else the system's,
    /// else one each.
    pub fn wheel_scroll_lines(&self) -> [f32; 2] {
        self.lifecycle
            .wheel_scroll_lines_override
            .or(self.lifecycle.system_wheel_scroll_lines)
            .unwrap_or([1.0, 1.0])
    }

    /// Hand the effective preference to the world and, when it moved, to
    /// the views that start or stop a timeline by it
    /// ([`ComponentView::wants_reduced_motion_reproject`]).
    fn apply_reduced_motion(&mut self) {
        let reduced = self.reduced_motion();
        if self.world.reduced_motion() == reduced {
            return;
        }
        self.world.set_reduced_motion(reduced);
        self.notify_media_env_signals();
        if reduced {
            self.finish_wheel_scrolls();
            self.finish_menu_wheel_glides();
            self.finish_touch_scrolls();
        }
        for (id, reproject) in
            self.collect_reproject_targets(&self.store.reduced_motion_reproject_types)
        {
            if !self.store.views.contains_key(&id) {
                continue;
            }
            // A view that cannot project now (one mid-update) reads the
            // preference on its next projection.
            let _ = reproject(self, id);
        }
        let _ = self.sync_keyframe_animations(true);
    }

    /// Updates whether the active host provides screen color picking, reassembling existing
    /// [`crate::ColorField`] popovers when availability changes.
    pub fn set_eyedropper_supported(&mut self, supported: bool) {
        if !self.world.set_eyedropper_supported(supported) {
            return;
        }
        if !supported {
            self.lifecycle.color_pick_requests.clear();
        }
        let ids: Vec<StableNodeId> = self
            .store
            .views
            .iter()
            .filter_map(|(&id, view)| view.is::<crate::ColorField>().then_some(id))
            .collect();
        for id in ids {
            if !supported {
                let _ = self.complete_color_pick(id, None);
            }
            let _ = self.reproject_component(Entity::<crate::ColorField>::from_stable_id(id));
        }
    }

    pub(crate) fn request_color_pick(&mut self, id: StableNodeId) {
        if !self.lifecycle.color_pick_requests.contains(&id) {
            self.lifecycle.color_pick_requests.push(id);
        }
    }

    /// Returns whether `id` refers to a live, enabled [`crate::ColorField`]
    /// currently in screen color sampling mode while the host supports it.
    pub fn color_pick_active(&self, id: StableNodeId) -> bool {
        self.world.eyedropper_supported()
            && self
                .store
                .views
                .get(&id)
                .and_then(|view| view.downcast_ref::<crate::ColorField>())
                .is_some_and(|field| field.sampling && !field.disabled && field.eyedropper)
    }

    /// Takes queued [`crate::ColorField`] node ids requesting native screen color sampling.
    pub fn take_color_pick_requests(&mut self) -> Vec<StableNodeId> {
        let requests = std::mem::take(&mut self.lifecycle.color_pick_requests);
        requests
            .into_iter()
            .filter(|&id| self.color_pick_active(id))
            .collect()
    }

    /// Whether the last layout pass dropped lines of this text to honour its
    /// `line_clamp` or height: the content is longer than what is shown, so
    /// an "expand" affordance has something to reveal. `None` until the text
    /// has been laid out (or when it is empty or an editor's).
    pub fn text_truncated<C: ComponentView>(&self, text: Entity<C>) -> Option<bool> {
        self.world.text_layout(text.id).map(|(_, layout)| {
            layout
                .overflow
                .contains(nana_text::OverflowFlags::TRUNCATED_LINES)
        })
    }

    /// The key `child` was created under by [`Self::build`] or [`Self::mount`],
    /// when `parent` is the parent it was declared under.
    ///
    /// The assembly key is this framework's author-facing stable-identity
    /// contract — [`FrameworkError::DuplicateAssemblyKey`] names it — so reading
    /// it back gives tooling a handle that survives relayout, reconciliation
    /// and [`Self::place_assembled`]. Nodes created directly with
    /// `create_component` were never keyed and have none; callers must have a
    /// second way to address those.
    pub fn assembly_key(&self, parent: StableNodeId, child: StableNodeId) -> Option<&str> {
        if let Some((declared, key)) = self.store.assembled_parent.get(&child) {
            return (*declared == parent).then_some(key.as_str());
        }
        (self.world.parent_id(child) == Some(parent))
            .then(|| {
                self.world
                    .auto_view_slot(child)
                    .map(assemble::auto_view_key_str)
            })
            .flatten()
    }

    fn declared_assembly_parent(
        &self,
        child: StableNodeId,
    ) -> Option<(StableNodeId, assemble::AssemblyKey)> {
        if let Some((declared, key)) = self.store.assembled_parent.get(&child) {
            return Some((*declared, key.clone()));
        }
        let declared = self.world.parent_id(child)?;
        let slot = self.world.auto_view_slot(child)?;
        Some((declared, assemble::AssemblyKey::auto_view(slot as usize)))
    }

    fn promote_auto_view_slot(&mut self, id: StableNodeId) {
        if self.store.assembled_parent.contains_key(&id) {
            return;
        }
        if let (Some(declared), Some(slot)) =
            (self.world.parent_id(id), self.world.auto_view_slot(id))
        {
            self.world.set_auto_view_slot(id, None);
            self.store.assembled_parent.insert(
                id,
                (declared, assemble::AssemblyKey::auto_view(slot as usize)),
            );
        }
    }

    /// `/`-joined assembly keys from the outermost keyed ancestor down to `id`.
    ///
    /// Keyed nodes contribute their key and continue at the parent they were
    /// declared under, wherever they are placed; unkeyed nodes continue at
    /// their world parent. The root of a slot (`El::slot`), which the
    /// composite places itself, contributes the key it was declared with and
    /// continues at its world parent, so a control keeps its name inside the
    /// row or region that holds it. `None` when no ancestor keyed this node.
    pub fn assembly_path(&self, id: StableNodeId) -> Option<String> {
        let mut segments: Vec<std::borrow::Cow<'_, str>> = Vec::new();
        let mut cursor = Some(id);
        let mut steps = 0usize;
        while let Some(node) = cursor {
            cursor = match self.store.assembled_parent.get(&node) {
                Some((parent, key)) => {
                    segments.push(std::borrow::Cow::Borrowed(key.as_str()));
                    Some(*parent)
                }
                None => {
                    if let Some(slot) = self.world.auto_view_slot(node) {
                        segments.push(std::borrow::Cow::Owned(format!("#v{slot}")));
                    } else if let Some(key) = self.store.slot_keys.get(&node) {
                        segments.push(std::borrow::Cow::Borrowed(key.as_str()));
                    }
                    self.world.parent_id(node)
                }
            };
            // Declared and world parents are each acyclic; a malformed mix
            // must still not hang.
            steps += 1;
            if steps > self.world.len() + 1 {
                break;
            }
        }
        if segments.is_empty() {
            return None;
        }
        segments.reverse();
        Some(segments.join(ASSEMBLY_PATH_SEPARATOR))
    }

    /// The node `path` names below `root`: each `/`-separated segment is the
    /// assembly key of a child declared under the previous node. An empty
    /// path is `root` itself.
    pub fn resolve_assembly_path(&self, root: StableNodeId, path: &str) -> Option<StableNodeId> {
        if !self.world.contains(root) {
            return None;
        }
        if path.is_empty() {
            return Some(root);
        }
        path.split(ASSEMBLY_PATH_SEPARATOR)
            .try_fold(root, |parent, key| {
                self.store
                    .assembled
                    .get(&parent)?
                    .get(key)
                    .map(|child| child.id)
            })
    }

    /// [`Self::resolve_assembly_path`] as a typed handle: fails with
    /// [`FrameworkError::MissingView`] naming `root` when nothing is at
    /// `path`, and with [`FrameworkError::ViewType`] when the node there is
    /// another component.
    pub fn resolve_assembly_entity<C: ComponentView>(
        &self,
        root: StableNodeId,
        path: &str,
    ) -> Result<Entity<C>, FrameworkError> {
        let id = self
            .resolve_assembly_path(root, path)
            .ok_or(FrameworkError::MissingView(root))?;
        let entity = Entity::from_stable_id(id);
        self.read(entity, |_| ())?;
        Ok(entity)
    }

    /// Move a keyed node to `parent` without changing its identity.
    ///
    /// The node keeps its key under the parent it was declared under, so
    /// [`Self::assembly_path`] and [`Self::assembled_child`] still find it, and
    /// reassembling that parent neither pulls it back nor duplicates it.
    /// Despawning the declared parent despawns the node wherever it is.
    /// Placing it back under its declared parent ends the arrangement.
    ///
    /// Unkeyed nodes, dead nodes or parents, cycles and cross-document moves
    /// fail before anything changes.
    pub fn place_assembled(
        &mut self,
        node: StableNodeId,
        parent: StableNodeId,
    ) -> Result<(), FrameworkError> {
        let declared = self
            .declared_assembly_parent(node)
            .map(|(declared, _)| declared)
            .ok_or(FrameworkError::InvalidInput)?;
        let snapshot = self
            .world
            .node(node)
            .ok_or(FrameworkError::MissingView(node))?;
        let target = self
            .world
            .node(parent)
            .ok_or(FrameworkError::MissingView(parent))?;
        let cycle = std::iter::successors(Some(parent), |id| self.world.parent_id(*id))
            .any(|ancestor| ancestor == node);
        if cycle || target.document != snapshot.document {
            return Err(FrameworkError::InvalidComponentHierarchy {
                parent,
                child: node,
            });
        }
        if snapshot.parent != Some(parent) {
            let mut mutations = MutationQueue::new();
            mutations.insert(parent, node, None);
            self.commit_mutations(mutations)?;
        }
        if parent == declared {
            self.store.placed_assembled.remove(&node);
        } else {
            self.promote_auto_view_slot(node);
            self.store.placed_assembled.insert(node);
        }
        Ok(())
    }

    /// Replace `parent`'s keyed children and keep the reverse index in step.
    pub(super) fn store_assembled(
        &mut self,
        parent: StableNodeId,
        slots: assemble::ParentAssembly,
    ) {
        if let Some(previous) = self.store.assembled.remove(&parent) {
            for child in previous.values() {
                if self
                    .store
                    .assembled_parent
                    .get(&child.id)
                    .is_some_and(|(declared, _)| *declared == parent)
                {
                    self.store.assembled_parent.remove(&child.id);
                } else if self.world.parent_id(child.id) == Some(parent)
                    && self.world.auto_view_slot(child.id).is_some()
                {
                    self.world.set_auto_view_slot(child.id, None);
                }
            }
        }
        if slots.is_empty() {
            return;
        }
        for (key, child) in slots.iter() {
            if let Some(slot) = assemble::AssemblyKey::parse_auto_view(key.as_str())
                && self.world.parent_id(child.id) == Some(parent)
                && !self.store.placed_assembled.contains(&child.id)
            {
                self.store.assembled_parent.remove(&child.id);
                self.world.set_auto_view_slot(child.id, Some(slot as u16));
            } else {
                self.world.set_auto_view_slot(child.id, None);
                self.store.assembled_parent.insert(child.id, (parent, key));
            }
        }
        self.store.assembled.insert(parent, slots);
    }

    /// The key `child` holds under `parent`, to put back with
    /// [`Self::rekey_assembled`] after another node took it.
    pub(crate) fn assembled_key(
        &self,
        parent: StableNodeId,
        child: StableNodeId,
    ) -> Option<AssembledKey> {
        let (declared, key) = self.declared_assembly_parent(child)?;
        let entry = self.store.assembled.get(&declared)?.get(key.as_str())?;
        (declared == parent && entry.id == child).then_some(AssembledKey { key, child: *entry })
    }

    /// Key `key.child` under `parent` again, displacing whichever node holds
    /// that key now: a kept-alive branch shown again takes its key back from
    /// the branch it replaces.
    pub(crate) fn rekey_assembled(&mut self, parent: StableNodeId, key: AssembledKey) {
        if !self.world.contains(parent) || !self.world.contains(key.child.id) {
            return;
        }
        let slots = self.store.assembled.entry(parent).or_default();
        if let Some(previous) = slots.insert(key.key.clone(), key.child)
            && previous.id != key.child.id
        {
            if self
                .store
                .assembled_parent
                .get(&previous.id)
                .is_some_and(|(declared, held)| *declared == parent && *held == key.key)
            {
                self.store.assembled_parent.remove(&previous.id);
            } else if self.world.parent_id(previous.id) == Some(parent)
                && self.world.auto_view_slot(previous.id).is_some_and(|slot| {
                    assemble::AssemblyKey::parse_auto_view(key.key.as_str())
                        == Some(u32::from(slot))
                })
            {
                self.world.set_auto_view_slot(previous.id, None);
            }
        }
        if let Some(slot) = assemble::AssemblyKey::parse_auto_view(key.key.as_str())
            && self.world.parent_id(key.child.id) == Some(parent)
            && !self.store.placed_assembled.contains(&key.child.id)
        {
            self.store.assembled_parent.remove(&key.child.id);
            self.world
                .set_auto_view_slot(key.child.id, Some(slot as u16));
        } else {
            self.world.set_auto_view_slot(key.child.id, None);
            self.store
                .assembled_parent
                .insert(key.child.id, (parent, key.key));
        }
    }

    /// Whether `id` is a keyed child placed away from its declared parent.
    pub(super) fn is_placed_elsewhere(&self, id: StableNodeId) -> bool {
        self.store.placed_assembled.contains(&id)
    }

    /// Messages queued by [`ViewContext::dispatch_program`] since the last take.
    /// The Scene host drains these into `RuntimeProgram::update` on the next frame.
    pub fn take_program_messages(&mut self) -> Vec<Box<dyn Any + Send>> {
        std::mem::take(&mut self.lifecycle.program_messages)
    }

    pub fn has_program_messages(&self) -> bool {
        !self.lifecycle.program_messages.is_empty()
    }

    /// Resolve a retained node only when it currently owns the requested view type.
    pub fn view_entity<C: View>(&self, id: StableNodeId) -> Option<Entity<C>> {
        let matches = self.store.views.get(&id).is_some_and(|view| view.is::<C>())
            || self.world.elided_view_type_id(id) == Some(TypeId::of::<C>());
        matches.then(|| Entity::from_stable_id(id))
    }

    #[inline]
    pub(crate) fn view_type_id(&self, id: StableNodeId) -> Option<TypeId> {
        self.store
            .views
            .get(&id)
            .map(|view| view.as_ref().type_id())
            .or_else(|| self.world.elided_view_type_id(id))
    }

    pub(super) fn store_component_view(
        &mut self,
        id: StableNodeId,
        component: Box<dyn Any + Send>,
    ) {
        let type_id = (*component).type_id();
        if let Some(elision) = self
            .store
            .behaviors
            .get(&type_id)
            .and_then(|b| b.inline_elision)
        {
            let flags = (elision.flags)(component.as_ref());
            self.store.views.remove(&id);
            self.world.set_elided_view(id, Some((elision, flags)));
        } else {
            self.world.set_elided_view(id, None);
            self.store.views.insert(id, component);
        }
    }

    fn collect_reproject_targets(
        &self,
        types: &HashMap<TypeId, ChildReprojectFn, crate::BuildIdHasher>,
    ) -> Vec<(StableNodeId, ChildReprojectFn)> {
        if types.is_empty() {
            return Vec::new();
        }
        self.store
            .views
            .iter()
            .filter_map(|(&id, view)| {
                types
                    .get(&view.as_ref().type_id())
                    .copied()
                    .map(|reproject| (id, reproject))
            })
            .collect()
    }

    fn focused_editor<C: EditableText>(&self, document: DocumentId) -> Option<Entity<C>> {
        let (target, _) = self.world.focused_text_input(document)?;
        self.view_entity(target)
    }

    /// The focused text input's node and its editor type's editing table.
    fn focused_editable(
        &self,
        document: DocumentId,
    ) -> Option<(StableNodeId, &'static text_edit::EditableHooks)> {
        let (target, _) = self.world.focused_text_input(document)?;
        Some((target, self.editable_hooks(target)?))
    }

    /// Internal mutable access to the underlying `UiWorld` for runtime tests.
    #[cfg(test)]
    pub(crate) fn world_mut(&mut self) -> &mut UiWorld {
        &mut self.world
    }

    /// Commit one validated batch without exposing mutable access to the
    /// retained authority. Compatibility adapters and frame drivers use this
    /// for layout writeback and platform state projection.
    pub fn commit_mutations(
        &mut self,
        mutations: MutationQueue,
    ) -> Result<crate::CommitReport, FrameworkError> {
        self.commit_batch(mutations, &[])
    }

    /// Commit a layout pass's writeback: the boxes it moved, as one batch.
    /// The same commit as [`Self::commit_mutations`] of those boxes queued as
    /// [`crate::UiMutation::PlaceLayout`], without a queue to hold them.
    pub(crate) fn commit_layout_placements(
        &mut self,
        placements: &[crate::mutation::LayoutPlacement],
    ) -> Result<crate::CommitReport, FrameworkError> {
        self.commit_batch(MutationQueue::new(), placements)
    }

    /// One batch: `mutations`, or a layout pass's `placements` with an empty
    /// queue. Everything below that reads the batch looks for mutations a
    /// placement is none of (focus, surfaces, removals, text), so it reads
    /// the queue alone.
    fn commit_batch(
        &mut self,
        mut mutations: MutationQueue,
        placements: &[crate::mutation::LayoutPlacement],
    ) -> Result<crate::CommitReport, FrameworkError> {
        let wheel_writes: Vec<_> = if self.component_lifecycle.wheel_scrolls.is_empty() {
            Vec::new()
        } else {
            mutations
                .as_slice()
                .iter()
                .filter_map(|mutation| match mutation {
                    crate::UiMutation::SetScrollOffset { id, .. }
                    | crate::UiMutation::SetTextInput { id, .. }
                    | crate::UiMutation::SetTextSelection { id, .. }
                    | crate::UiMutation::SetRichText { id, .. }
                    | crate::UiMutation::SetRichEditorMarks { id, .. }
                    | crate::UiMutation::ReplaceTextSelection { id, .. } => Some(*id),
                    _ => None,
                })
                .collect()
        };
        // Re-appending or re-parking what is already in place: the world
        // skips it, and there is no focus, surface or lifecycle to follow.
        // A structural no-op only matches nodes that exist in a consistent
        // relation, so there is nothing to validate either.
        if !mutations.is_empty() && self.world.is_noop_batch(&mutations) {
            for id in wheel_writes {
                self.component_lifecycle.wheel_scrolls.remove(&id);
            }
            self.collect_child_reprojects();
            self.drain_child_reprojects()?;
            return Ok(crate::CommitReport::unchanged(
                self.world.generation(),
                mutations.len(),
            ));
        }
        self.prepare_surface_closing(&mut mutations);
        if let Some(rescued) = self.despawn_or_rescue_out_of_host_fragments(&mut mutations) {
            // Before placed-children rescue and subtree collection read the world.
            self.commit_mutations(rescued)?;
        }
        if let Some(rescued) = self.despawn_placed_with_declared_parents(&mut mutations) {
            // Before the batch reads which subtrees it despawns.
            self.commit_mutations(rescued)?;
        }
        let previous_focus = mutations
            .as_slice()
            .iter()
            .filter_map(|mutation| match mutation {
                crate::UiMutation::RequestFocus { document, .. } => Some(*document),
                crate::UiMutation::RestoreFocusWithin { root }
                | crate::UiMutation::ParkSubtree { root }
                | crate::UiMutation::DespawnSubtree { root }
                | crate::UiMutation::Detach { id: root }
                | crate::UiMutation::Insert { child: root, .. }
                | crate::UiMutation::SetInteraction { id: root, .. }
                | crate::UiMutation::SetWidgetVisual { id: root, .. }
                | crate::UiMutation::SetStyle { id: root, .. }
                | crate::UiMutation::SetOverlayHost { host: root, .. }
                | crate::UiMutation::SetSurfaceOpen { id: root, .. } => {
                    self.world.document_of(*root)
                }
                _ => None,
            })
            .filter_map(|document| self.world.focused(document).map(|node| (document, node)))
            .collect::<HashMap<_, _>>();
        let hover_restore = self.hover_card_focus_before_commit(&mutations, &previous_focus);
        let retired_documents = mutations
            .as_slice()
            .iter()
            .filter_map(|mutation| match mutation {
                crate::UiMutation::ParkSubtree { root }
                | crate::UiMutation::DespawnSubtree { root }
                | crate::UiMutation::Detach { id: root } => self.world.document_of(*root),
                _ => None,
            })
            .collect::<HashSet<_>>();
        let despawned = mutations
            .as_slice()
            .iter()
            .filter_map(|mutation| match mutation {
                crate::UiMutation::DespawnSubtree { root } => Some(*root),
                _ => None,
            })
            .flat_map(|root| self.retained_subtree(root))
            .collect::<HashSet<_>>();
        let deleted_layout_nodes = despawned
            .iter()
            .filter_map(|&id| self.world.document_of(id).map(|document| (document, id)))
            .collect::<HashSet<_>>();
        let menu_focus = if despawned.is_empty() {
            Vec::new()
        } else {
            self.menu_focus_before_removal(&previous_focus, &despawned)
        };
        let mut promoted_auto_slots = Vec::new();
        for mutation in mutations.as_slice() {
            let target = match mutation {
                crate::UiMutation::ParkSubtree { root }
                | crate::UiMutation::DespawnSubtree { root }
                | crate::UiMutation::Detach { id: root } => Some(*root),
                crate::UiMutation::Insert { parent, child, .. }
                    if self.world.parent_id(*child) != Some(*parent) =>
                {
                    Some(*child)
                }
                _ => None,
            };
            if let Some(id) = target
                && !self.store.assembled_parent.contains_key(&id)
                && let (Some(declared), Some(slot)) =
                    (self.world.parent_id(id), self.world.auto_view_slot(id))
            {
                promoted_auto_slots.push((id, declared, slot));
            }
        }
        let written_editors = self.text_histories_written_by(&mutations);
        let selected_style_targets: Vec<Option<StableNodeId>> = mutations
            .as_slice()
            .iter()
            .filter_map(|mutation| match mutation {
                crate::UiMutation::SetAccessibility { id, .. }
                | crate::UiMutation::SetSelected { id, .. }
                    if self.has_selected_interactive_node(*id) =>
                {
                    Some(Some(*id))
                }
                _ => None,
            })
            .collect();
        let captures_before = self.world.pointer_capture_change_count();
        let hovered_tooltips = self.hovered_tooltips();
        let (report, parked, inserted) = self
            .world
            .commit_with_mount_lifecycle(mutations, placements)
            .map_err(FrameworkError::from)?;
        for (id, declared, slot) in promoted_auto_slots {
            if self.world.contains(id) {
                self.world.set_auto_view_slot(id, None);
            }
            self.store
                .assembled_parent
                .entry(id)
                .or_insert_with(|| (declared, assemble::AssemblyKey::auto_view(slot as usize)));
        }
        let lost_captures: Vec<_> = self
            .world
            .pointer_captures_released_since(captures_before)
            .collect();
        for id in wheel_writes {
            self.component_lifecycle.wheel_scrolls.remove(&id);
        }
        self.component_lifecycle
            .wheel_scrolls
            .retain(|id, _| self.world.is_mounted(*id));
        // Kept while both nodes exist, mounted or not: a redirect is often
        // set up on a detached subtree before it is shown.
        self.component_lifecycle
            .wheel_targets
            .retain(|id, target| self.world.contains(*id) && self.world.contains(*target));
        self.verify_text_histories(written_editors);
        for (document, root, previous, restore) in hover_restore {
            // Other focus owners (including overlay and scope restoration) win.
            if self
                .world
                .focused(document)
                .is_some_and(|focus| focus != previous)
                || self.hover_card_focus_reachable(root, previous)
            {
                continue;
            }
            if let Some(restore) = restore.filter(|focus| {
                self.overlay_focus_candidate(document, *focus)
                    && self.world.is_overlay_reachable(*focus)
                    && !self.world.motion_blocks_input(*focus)
            }) {
                // Validate against the committed tree: the same batch may have
                // hidden, disabled or removed the previous editor.
                if self.focus_node(document, restore).is_err() {
                    self.clear_focus(document)?;
                }
            } else {
                self.clear_focus(document)?;
            }
        }
        for (document, previous) in previous_focus {
            if let Some(focus) = self.world.focused(document) {
                self.remember_hover_card_entry(document, previous, focus);
            }
            self.seal_blurred_editor_history(document, Some(previous));
        }
        for (document, id) in deleted_layout_nodes {
            self.layout.layout_cache.remove_node(document, id);
        }
        // Views, handlers and assembly records of despawned nodes go with
        // them whichever path queued the despawn.
        if !despawned.is_empty() {
            self.forget_subtree(&despawned);
        }
        for document in retired_documents {
            self.release_empty_document_layout(document);
        }
        // A failed reprojection must not leave the rest unsuspended.
        let mut suspended = Ok(());
        for id in parked {
            // A parked surface has lost its host (the world let go of it),
            // and its own `open` says so, as when the host closes it.
            suspended = suspended.and(self.suspend(id));
            if let Some(note) = self
                .behavior(id)
                .and_then(|b| b.overlay)
                .and_then(|o| o.note_modal_open)
            {
                suspended = suspended.and(note(self, id, false));
            }
        }
        for id in inserted {
            if self.world.is_mounted(id) {
                self.resume_component_lifecycle(id)?;
            }
        }
        self.collect_child_reprojects();
        self.drain_child_reprojects()?;
        self.drain_scope_reprojects()?;
        self.drain_modal_syncs()?;
        if !menu_focus.is_empty() {
            self.hand_over_menu_focus(menu_focus)?;
        }
        suspended?;
        self.end_drags_that_lost_their_capture(&lost_captures)?;
        self.leave_tooltips_that_lost_their_hover(&hovered_tooltips)?;
        if !selected_style_targets.is_empty() {
            self.sync_interactive_style_nodes(&selected_style_targets);
        }
        self.sync_focus_within_listeners()?;
        Ok(report)
    }

    /// Queue opt-in parents whose child structure just changed, and the
    /// views watching it ([`Self::watch_child_structure`]), for one
    /// reproject through the `update_component` pipeline.
    fn collect_child_reprojects(&mut self) {
        for parent in self.world.take_structural_change_parents() {
            let owner = self.store.child_structure_owners.get(&parent).copied();
            for id in std::iter::once(parent).chain(owner) {
                if self.store.child_reproject_views.contains_key(&id)
                    && !self.store.pending_child_reprojects.contains(&id)
                {
                    self.store.pending_child_reprojects.push(id);
                }
            }
        }
    }

    /// Reproject `owner` whenever the children of `node` change (or one of
    /// them is shown or hidden), as if they were its own: its projection
    /// reads them. `owner` must reproject on child changes
    /// ([`ComponentView::wants_child_reproject`]). One node per owner; `None`
    /// stops watching.
    pub(crate) fn watch_child_structure(
        &mut self,
        owner: StableNodeId,
        node: Option<StableNodeId>,
    ) {
        self.watch_child_structures(owner, node.as_slice());
    }

    /// [`Self::watch_child_structure`] for several nodes at once: `owner`
    /// reprojects when the children of any of `nodes` change, and stops
    /// watching the nodes it watched before that are not in `nodes`.
    pub(crate) fn watch_child_structures(&mut self, owner: StableNodeId, nodes: &[StableNodeId]) {
        self.store
            .child_structure_owners
            .retain(|watched, watcher| *watcher != owner || nodes.contains(watched));
        for node in nodes {
            self.store.child_structure_owners.insert(*node, owner);
        }
    }

    /// Run queued reprojects. Reentrant commits made by a reproject append to
    /// the queue and are consumed by the same drain; nodes whose view is
    /// temporarily absent (mid-update or not yet installed by a build) wait
    /// for the next commit instead.
    fn reproject_metrics_views(&mut self) -> Result<(), FrameworkError> {
        for (id, reproject) in self.collect_reproject_targets(&self.store.metrics_reproject_types) {
            if self.store.views.contains_key(&id)
                && !self
                    .world
                    .document_of(id)
                    .is_some_and(|doc| self.world.has_document_theme(doc))
            {
                reproject(self, id)?;
            }
        }
        Ok(())
    }

    /// Reprojects [`ComponentView::wants_text_backend_reproject`] views if the
    /// last text pass saw a new backend. Returns whether any did, since their
    /// projection can move layout the pass already measured against.
    pub(crate) fn reproject_text_backend_views(&mut self) -> Result<bool, FrameworkError> {
        if !self.world.take_text_backend_changed()
            || self.store.text_backend_reproject_types.is_empty()
        {
            return Ok(false);
        }
        let mut ran = false;
        for (id, reproject) in
            self.collect_reproject_targets(&self.store.text_backend_reproject_types)
        {
            if self.store.views.contains_key(&id) {
                reproject(self, id)?;
                ran = true;
            }
        }
        Ok(ran)
    }

    /// Reproject metrics/recipe views queued by `ThemeScope` or per-document theme changes (#104).
    fn drain_scope_reprojects(&mut self) -> Result<(), FrameworkError> {
        let targets = self.world.take_scope_reprojects();
        if targets.is_empty()
            || (self.store.metrics_reproject_types.is_empty()
                && self.store.recipe_reproject_types.is_empty())
        {
            return Ok(());
        }
        for (id, changed) in targets {
            let Some(type_id) = self
                .store
                .views
                .get(&id)
                .map(|view| view.as_ref().type_id())
            else {
                continue;
            };
            let metrics_hit = changed.intersects(
                nana_ui_core::ThemeDependencyMask::METRICS
                    .union(nana_ui_core::ThemeDependencyMask::TYPOGRAPHY_ANY),
            );
            if metrics_hit
                && let Some(&reproject) = self.store.metrics_reproject_types.get(&type_id)
            {
                reproject(self, id)?;
                continue;
            }
            if let Some(&(reproject, mask)) = self.store.recipe_reproject_types.get(&type_id)
                && (mask.is_empty() || mask.intersects(changed))
            {
                reproject(self, id)?;
            }
        }
        Ok(())
    }

    fn reproject_recipe_views_for(
        &mut self,
        changed: nana_ui_core::ThemeDependencyMask,
    ) -> Result<(), FrameworkError> {
        if self.store.recipe_reproject_types.is_empty() || changed.is_empty() {
            return Ok(());
        }
        let targets: Vec<(StableNodeId, ChildReprojectFn)> = self
            .store
            .views
            .iter()
            .filter(|(id, _)| {
                !self
                    .world
                    .document_of(**id)
                    .is_some_and(|doc| self.world.has_document_theme(doc))
            })
            .filter_map(|(&id, view)| {
                self.store
                    .recipe_reproject_types
                    .get(&view.as_ref().type_id())
                    .filter(|(_, mask)| mask.is_empty() || mask.intersects(changed))
                    .map(|&(reproject, _)| (id, reproject))
            })
            .collect();
        for (id, reproject) in targets {
            if self.store.views.contains_key(&id) {
                reproject(self, id)?;
            }
        }
        Ok(())
    }

    fn drain_child_reprojects(&mut self) -> Result<(), FrameworkError> {
        if self.store.draining_child_reprojects {
            return Ok(());
        }
        self.store.draining_child_reprojects = true;
        let result = self.drain_child_reprojects_inner();
        self.store.draining_child_reprojects = false;
        result
    }

    fn drain_child_reprojects_inner(&mut self) -> Result<(), FrameworkError> {
        loop {
            let pending = std::mem::take(&mut self.store.pending_child_reprojects);
            if pending.is_empty() {
                return Ok(());
            }
            let mut deferred = Vec::new();
            let mut progressed = false;
            for id in pending {
                let Some(reproject) = self.store.child_reproject_views.get(&id).copied() else {
                    continue;
                };
                if !self.store.views.contains_key(&id) && !self.world.is_elided_view(id) {
                    deferred.push(id);
                    continue;
                }
                progressed = true;
                reproject(self, id)?;
            }
            self.store.pending_child_reprojects = deferred;
            if !progressed {
                // Every entry is waiting on a view no reproject created; leave
                // them pending for a later drain instead of spinning forever.
                return Ok(());
            }
        }
    }

    pub fn focused_text_input(
        &self,
        document: DocumentId,
    ) -> Option<(StableNodeId, crate::TextInputView<'_>)> {
        self.world.focused_text_input(document)
    }

    /// Change the retained theme once and invalidate only computed paint.
    /// Re-applying the active mode defaults is a true no-op.
    ///
    /// Resets palette alphas. Hosts that apply window backdrop follow with
    /// [`Self::set_style_tokens`].
    pub fn set_preset_theme(&mut self, mode: ThemeAppearance) -> Result<bool, FrameworkError> {
        self.install_theme(nana_ui_core::builtin_theme_arc(mode))
    }

    /// Compile, validate and install a design system.
    ///
    /// This is the primary theme entry point. A definition that fails
    /// validation — a negative radius, a font size of zero, a recipe slot the
    /// author forgot — is rejected here and nothing is installed. Issue #102
    /// §6 calls that fail-closed; the practical version is that a broken theme
    /// produces one error with a token name in it instead of a screen that is
    /// subtly wrong in one corner.
    /// Replace what the framework's own controls say (see
    /// [`nana_ui_core::FrameworkStrings`]). Set it before building: controls
    /// read the table when they are assembled or projected. Views already
    /// built are projected and assembled again so they say the new strings;
    /// a label the application gave a control itself stays.
    pub fn set_framework_strings(
        &mut self,
        strings: impl Into<Arc<nana_ui_core::FrameworkStrings>>,
    ) -> Result<(), FrameworkError> {
        let strings = strings.into();
        if *self.world.framework_strings() == *strings {
            return Ok(());
        }
        self.world.set_framework_strings(strings);
        let ids: Vec<_> = self.store.views.keys().copied().collect();
        for id in ids {
            if !self.world.contains(id) {
                continue;
            }
            if let Some(type_id) = self
                .store
                .views
                .get(&id)
                .map(|view| view.as_ref().type_id())
            {
                self.run_built_assembler(id, type_id)?;
            }
            self.reproject_view(id, Projection::ProjectOnly)?;
        }
        Ok(())
    }

    pub fn set_theme_definition(
        &mut self,
        definition: &nana_ui_core::ThemeDefinition,
    ) -> Result<bool, FrameworkError> {
        let compiled = definition.compile().map_err(FrameworkError::ThemeCompile)?;
        self.install_theme(Arc::new(compiled))
    }

    /// Install an already-compiled design system.
    pub fn set_theme_tokens(
        &mut self,
        theme: Arc<nana_ui_core::CompiledTheme>,
    ) -> Result<bool, FrameworkError> {
        self.install_theme(theme)
    }

    /// Install or clear a per-document root theme override (Issue #104).
    ///
    /// Passing `Some(theme)` scopes `document` to `theme` independently of all
    /// other documents; passing `None` reverts `document` to the world theme.
    pub fn set_document_theme(
        &mut self,
        document: DocumentId,
        theme: Option<Arc<nana_ui_core::CompiledTheme>>,
    ) -> Result<bool, FrameworkError> {
        let changed = self.world.set_document_theme(document, theme);
        if changed.is_empty() {
            return Ok(false);
        }
        self.drain_scope_reprojects()?;
        let _ = self.sync_keyframe_animations(true);
        Ok(true)
    }

    /// On-demand theme inspection for `id`: effective theme, active scope
    /// chain, color overrides, dependency mask, and last invalidation trace (#109).
    pub fn inspect_node_theme(&self, id: StableNodeId) -> Option<crate::ThemeNodeInspection> {
        self.world.inspect_node_theme(id)
    }

    /// Like [`Self::inspect_node_theme`], resolving package provenance against `registry` (#109).
    pub fn inspect_node_theme_with_registry(
        &self,
        id: StableNodeId,
        registry: Option<&nana_ui_core::ThemeRegistry>,
    ) -> Option<crate::ThemeNodeInspection> {
        self.world.inspect_node_theme_with_registry(id, registry)
    }

    /// Most recent theme or scope invalidation summary recorded on this context (#109).
    pub fn last_theme_invalidation(&self) -> Option<&crate::LastThemeInvalidation> {
        self.world.last_theme_invalidation()
    }

    /// Aggregate count of live nodes partitioned by tracked theme dependency category (#109).
    pub fn theme_dependency_summary(&self) -> crate::ThemeDependencySummary {
        self.world.theme_dependency_summary()
    }

    /// Number of currently active non-root [`ThemeScope`](nana_ui_core::ThemeScopeId)s (#104).
    pub fn active_theme_scopes(&self) -> usize {
        self.world.active_theme_scopes()
    }

    /// Install Style Model tokens, including backdrop alphas on Surface /
    /// Background / Titlebar.
    ///
    /// A convenience over [`Self::set_theme_definition`] for hosts that only
    /// move colour and control metrics: the remaining categories come from the
    /// built-in definition for `mode`. It validates like any other install.
    pub fn set_style_tokens(
        &mut self,
        mode: ThemeAppearance,
        metrics: nana_ui_core::ThemeMetrics,
        palette: nana_ui_core::SemanticPalette,
        titlebar: nana_ui_core::SemanticColor,
    ) -> Result<bool, FrameworkError> {
        let definition = nana_ui_core::ThemeDefinition::for_appearance(mode)
            .with_metrics(metrics)
            .with_palette(palette)
            .with_titlebar(Some(titlebar));
        self.set_theme_definition(&definition)
    }

    /// Commit a theme and reproject whatever the change can reach no other way.
    ///
    /// Two opt-in reprojections, deliberately separate. Metrics reprojection
    /// exists because some geometry is derived at projection time and no
    /// layout-intent field names it. Recipe reprojection exists because a
    /// component recipe decides *which role* a component authors onto its own
    /// node, and only the component writes that node; a recipe that strokes
    /// "at the theme's hairline" spends the border tokens there too, so a
    /// border change counts as a recipe change. Keeping them apart is what
    /// stops a palette-only switch — the common case, and the one Issue #101
    /// §4 measured at zero reprojections — from paying for either.
    fn install_theme(
        &mut self,
        theme: Arc<nana_ui_core::CompiledTheme>,
    ) -> Result<bool, FrameworkError> {
        if *self.world.installed_theme() == *theme {
            return Ok(false);
        }
        let changed = nana_ui_core::ThemeCategoryGenerations::diff_themes(
            self.world.installed_theme(),
            &theme,
        );
        let metrics_changed = changed.intersects(
            nana_ui_core::ThemeDependencyMask::METRICS
                .union(nana_ui_core::ThemeDependencyMask::TYPOGRAPHY_ANY),
        ) || self.world.installed_theme().opacity().disabled
            != theme.opacity().disabled;
        let border_changed = self.world.installed_theme().border() != theme.border();
        let recipe_mask = if border_changed {
            changed.union(nana_ui_core::ThemeDependencyMask::RECIPE_ANY)
        } else {
            changed
        };
        let recipes_changed = recipe_mask.intersects(nana_ui_core::ThemeDependencyMask::RECIPE_ANY);
        let mut queue = MutationQueue::new();
        queue.set_theme_tokens(Arc::clone(&theme));
        self.world.commit(queue)?;
        self.notify_media_env_signals();
        self.theme_signals.retain(|signal| {
            if signal.defined_at().is_none() {
                return false;
            }
            signal.set_if_changed(Arc::clone(&theme));
            true
        });
        if metrics_changed {
            self.reproject_metrics_views()?;
        }
        if recipes_changed {
            self.reproject_recipe_views_for(recipe_mask)?;
        }
        let _ = self.sync_keyframe_animations(true);
        Ok(true)
    }

    /// Follow the system high-contrast setting: while it is on, the installed
    /// theme paints with the high-contrast palette of its lightness. The
    /// installed theme is kept and comes back when it turns off; a theme
    /// installed meanwhile takes the overlay too. Hosts call this from the
    /// platform signal. Whether anything changed.
    pub fn set_high_contrast(&mut self, high_contrast: bool) -> bool {
        let changed = self.world.set_high_contrast(high_contrast);
        if changed {
            self.notify_media_env_signals();
            let _ = self.sync_keyframe_animations(true);
        }
        changed
    }

    /// Create a low-level retained view node without running a component
    /// projection.
    ///
    /// This is the primitive for placeholder and heterogeneous slot nodes. A
    /// [`ComponentView`] passed to this method is stored as a plain [`View`];
    /// its `project` and lifecycle hooks are not run. Product code should use
    /// [`Self::create_component`] so the typed component contract remains
    /// intact. Components of this crate that own slot nodes call it, and so
    /// do tests that need a bare node.
    #[doc(hidden)]
    pub fn create_view<V: View>(
        &mut self,
        document: DocumentId,
        kind: NodeKind,
        view: V,
    ) -> Result<Entity<V>, FrameworkError> {
        let id = self.allocate_id();
        let mut queue = MutationQueue::new();
        queue.create(id, document, kind);
        self.world.commit(queue)?;
        self.store_component_view(id, Box::new(view));
        Ok(Entity::from_stable_id(id))
    }

    /// Create and atomically project a backend-neutral Nana component.
    pub fn create_component<C: ComponentView>(
        &mut self,
        document: DocumentId,
        mut component: C,
    ) -> Result<Entity<C>, FrameworkError> {
        self.share_layouts(&mut component);
        let id = self.allocate_id();
        // Creation, the projection's few writes and the type stamp.
        let mut queue = MutationQueue::with_capacity(8);
        queue.create(id, document, component.node_kind());
        self.project_component(id, &component, &self.world, &mut queue);
        let view = registry::ViewType::of::<C>();
        if let Some(elision) = C::BEHAVIOR.inline_elision {
            let flags = (elision.flags)(&component);
            self.commit_created_elided_view(
                id,
                queue,
                &view,
                view.inline_elision.expect("inline elision metadata"),
                flags,
                false,
            )?;
        } else {
            self.commit_created(id, queue, &view, Box::new(component), false)?;
        }
        Ok(Entity::from_stable_id(id))
    }

    /// Stamp, commit and keep a component [`Self::create_component`] or
    /// [`Self::create_detached_component`] just projected into `queue`;
    /// `park` leaves it out of the document's roots. The same for every
    /// component type, so it is compiled once.
    #[inline(never)]
    fn commit_created(
        &mut self,
        id: StableNodeId,
        mut queue: MutationQueue,
        view: &registry::ViewType,
        component: Box<dyn Any + Send>,
        park: bool,
    ) -> Result<(), FrameworkError> {
        self.stamp_component_type_erased(id, &mut queue, view);
        if park {
            queue.park_subtree(id);
        }
        self.world.commit(queue)?;
        self.store.views.insert(id, component);
        self.sync_component_lifecycle(id)
    }

    /// [`Self::commit_created`] for an inline-elided component view, skipping
    /// boxing and `views` storage while recording its flags directly on the world node.
    #[inline(never)]
    fn commit_created_elided_view(
        &mut self,
        id: StableNodeId,
        mut queue: MutationQueue,
        view: &registry::ViewType,
        elision: ErasedInlineElision,
        flags: u8,
        park: bool,
    ) -> Result<(), FrameworkError> {
        self.stamp_component_type_erased(id, &mut queue, view);
        if park {
            queue.park_subtree(id);
        }
        self.world.commit(queue)?;
        self.world.set_elided_view(id, Some((elision, flags)));
        Ok(())
    }

    /// Let `component` share its layouts with equal ones already written.
    pub(crate) fn share_layouts<C: ComponentView>(&mut self, component: &mut C) {
        component.fit_framework_limits();
        component.share_layouts(&mut |layout| self.world.share_layout(layout));
        component.share_style(&mut |style| self.world.share_node_style(style));
    }

    /// Bind a typed component view onto an existing world node.
    ///
    /// The node must already exist — hosts that own identity must
    /// not allocate IDs through [`Self::create_component`]. This replaces any
    /// previous view at `id`, projects `component` into the retained tree, and
    /// commits internally so [`Self::read`], [`Self::update_component`], and
    /// `assemble_*` can run immediately.
    pub fn bind_component<C: ComponentView>(
        &mut self,
        id: StableNodeId,
        mut component: C,
    ) -> Result<Entity<C>, FrameworkError> {
        self.share_layouts(&mut component);
        if !self.world.contains(id) {
            return Err(FrameworkError::MissingView(id));
        }
        let mut queue = MutationQueue::new();
        self.store.assembled_slots.remove(&id);
        self.project_component(id, &component, &self.world, &mut queue);
        self.stamp_component_type::<C>(id, &mut queue);
        self.commit_mutations(queue)?;
        if let Some(elision) = C::BEHAVIOR.inline_elision {
            let flags = (elision.flags)(&component);
            let erased = registry::ViewType::of::<C>()
                .inline_elision
                .expect("inline elision metadata");
            self.store.views.remove(&id);
            self.world.set_elided_view(id, Some((erased, flags)));
        } else {
            self.world.set_elided_view(id, None);
            self.store.views.insert(id, Box::new(component));
        }
        self.sync_component_lifecycle(id)?;
        Ok(Entity::from_stable_id(id))
    }

    /// Create a component whose view and handlers are retained without making
    /// it a document root. Inserting the entity mounts the complete subtree.
    pub fn create_detached_component<C: ComponentView>(
        &mut self,
        document: DocumentId,
        mut component: C,
    ) -> Result<Entity<C>, FrameworkError> {
        self.share_layouts(&mut component);
        let id = self.allocate_id();
        // Creation, the projection's few writes, the type stamp and parking.
        let mut queue = MutationQueue::with_capacity(8);
        queue.create(id, document, component.node_kind());
        self.project_component(id, &component, &self.world, &mut queue);
        let view = registry::ViewType::of::<C>();
        if let Some(elision) = C::BEHAVIOR.inline_elision {
            let flags = (elision.flags)(&component);
            self.commit_created_elided_view(
                id,
                queue,
                &view,
                view.inline_elision.expect("inline elision metadata"),
                flags,
                true,
            )?;
        } else {
            self.commit_created(id, queue, &view, Box::new(component), true)?;
        }
        Ok(Entity::from_stable_id(id))
    }

    /// Appends `children` to `parent` in order, like one [`Self::append_child`]
    /// each, unless they already end `parent`'s children in that order.
    ///
    /// Assemblers run on every write. Appending an ordered set again moves
    /// each child to the end in turn: it ends where it started, but every
    /// move invalidates layout up the ancestor chain.
    pub(crate) fn append_children(
        &mut self,
        parent: StableNodeId,
        children: &[StableNodeId],
    ) -> Result<(), FrameworkError> {
        let current = &self
            .world
            .node(parent)
            .ok_or(FrameworkError::MissingView(parent))?
            .children;
        if current.ends_with(children) {
            return Ok(());
        }
        let mut queue = MutationQueue::new();
        for child in children {
            queue.insert(parent, *child, None);
        }
        self.commit_mutations(queue)?;
        Ok(())
    }

    pub fn append_child<P: View, C: View>(
        &mut self,
        parent: Entity<P>,
        child: Entity<C>,
    ) -> Result<(), FrameworkError> {
        self.read(parent, |_| ())?;
        self.read(child, |_| ())?;
        let mut queue = MutationQueue::new();
        queue.insert(parent.id, child.id, None);
        self.commit_mutations(queue)?;
        Ok(())
    }

    /// Dispatch a semantic activation through the component's closure-event
    /// path. Disabled buttons do not emit or mutate retained state.
    pub fn activate_button(&mut self, entity: Entity<Button>) -> Result<bool, FrameworkError> {
        self.activate_component(entity, |button| button.disabled || button.loading)
    }

    pub fn activate_chip(&mut self, entity: Entity<Chip>) -> Result<bool, FrameworkError> {
        self.activate_component(entity, |chip| chip.disabled)
    }

    pub fn activate_icon_button(
        &mut self,
        entity: Entity<IconButton>,
    ) -> Result<bool, FrameworkError> {
        self.activate_component(entity, |button| button.disabled)
    }

    pub fn activate_list_item(&mut self, entity: Entity<ListItem>) -> Result<bool, FrameworkError> {
        self.activate_component(entity, |item| !item.interactive())
    }

    pub fn activate_hover_card(
        &mut self,
        entity: Entity<HoverCard>,
    ) -> Result<bool, FrameworkError> {
        self.activate_component(entity, |_| false)
    }

    pub fn activate_sidebar_row(
        &mut self,
        entity: Entity<SidebarRow>,
    ) -> Result<bool, FrameworkError> {
        self.activate_component(entity, |row| row.disabled())
    }

    pub fn activate_sidebar_footer_button(
        &mut self,
        entity: Entity<SidebarFooterButton>,
    ) -> Result<bool, FrameworkError> {
        self.activate_component(entity, |button| button.disabled)
    }

    /// Tell the hover listeners the pointer left or entered. A listener that
    /// encloses both the old and the new target hears nothing.
    fn sync_pointer_hover_listeners(
        &mut self,
        previous: Option<StableNodeId>,
        target: Option<StableNodeId>,
    ) -> Result<(), FrameworkError> {
        let listeners = |context: &Self, from: Option<StableNodeId>| {
            let mut ids = Vec::new();
            let mut current = from;
            while let Some(id) = current {
                if context
                    .lifecycle
                    .event_handlers
                    .contains_key(&(id, TypeId::of::<PointerHoverChanged>()))
                {
                    ids.push(id);
                }
                current = context.world.parent_id(id);
            }
            ids
        };
        let left = listeners(self, previous);
        let entered = listeners(self, target);
        for (ids, others, hovered) in [(&left, &entered, false), (&entered, &left, true)] {
            for &id in ids.iter().filter(|id| !others.contains(id)) {
                let emit = self
                    .view_type_id(id)
                    .and_then(|type_id| self.store.emitters.get(&type_id))
                    .copied();
                if let Some(emit) = emit {
                    emit_erased(self, emit, id, PointerHoverChanged { hovered })?;
                }
            }
        }
        Ok(())
    }

    /// Tell the focus-within listeners focus entered or left them, in every
    /// document whose focus moved since they last heard, and close the menu
    /// of a select focus left.
    fn sync_focus_within_listeners(&mut self) -> Result<(), FrameworkError> {
        let mut moved = self
            .lifecycle
            .focus_within
            .iter()
            .filter(|(document, (node, _))| self.world.focused(**document) != Some(*node))
            .map(|(document, _)| *document)
            .collect::<Vec<_>>();
        moved.extend(
            self.world
                .focused_documents()
                .filter(|document| !self.lifecycle.focus_within.contains_key(document)),
        );
        let mut blurred = Vec::new();
        for document in moved {
            let focused = self.world.focused(document);
            let mut entered = Vec::new();
            let mut current = focused;
            while let Some(id) = current {
                if self
                    .lifecycle
                    .event_handlers
                    .contains_key(&(id, TypeId::of::<FocusWithinChanged>()))
                {
                    entered.push(id);
                }
                current = self.world.parent_id(id);
            }
            let previous = match focused {
                Some(node) => self
                    .lifecycle
                    .focus_within
                    .insert(document, (node, entered.clone())),
                None => self.lifecycle.focus_within.remove(&document),
            };
            let left = previous
                .map(|(node, listeners)| {
                    blurred.push(node);
                    listeners
                })
                .unwrap_or_default();
            self.lifecycle.pending_focus_within.extend(
                left.iter()
                    .filter(|id| !entered.contains(id))
                    .map(|&id| (id, false)),
            );
            self.lifecycle.pending_focus_within.extend(
                entered
                    .iter()
                    .filter(|id| !left.contains(id))
                    .map(|&id| (id, true)),
            );
        }
        // A select's menu goes with its focus, as a native one's does. One
        // out being updated is closing itself or keeps what that update says.
        for id in blurred {
            if let Some(on_focus_lost) = self
                .behavior(id)
                .and_then(|b| b.focus)
                .and_then(|f| f.on_focus_lost)
            {
                on_focus_lost(self, id)?;
            }
        }
        self.drain_focus_within()
    }

    /// Deliver queued focus-within notices. One for a listener that is out
    /// being updated waits for the end of that update.
    fn drain_focus_within(&mut self) -> Result<(), FrameworkError> {
        if self.lifecycle.draining_focus_within {
            return Ok(());
        }
        self.lifecycle.draining_focus_within = true;
        let mut outcome = Ok(());
        let mut waiting = Vec::new();
        while !self.lifecycle.pending_focus_within.is_empty() {
            for (id, focused) in std::mem::take(&mut self.lifecycle.pending_focus_within) {
                if !self.world.contains(id) {
                    continue;
                }
                let Some(type_id) = self.view_type_id(id) else {
                    waiting.push((id, focused));
                    continue;
                };
                let emit = self.store.emitters.get(&type_id).copied();
                if !self
                    .lifecycle
                    .event_handlers
                    .contains_key(&(id, TypeId::of::<FocusWithinChanged>()))
                {
                    continue;
                }
                if let Some(emit) = emit {
                    outcome =
                        outcome.and(emit_erased(self, emit, id, FocusWithinChanged { focused }));
                }
            }
        }
        self.lifecycle.pending_focus_within = waiting;
        self.lifecycle.draining_focus_within = false;
        outcome
    }

    /// Nearest hover-card ancestor: the trigger, its open card content, and
    /// any node in between all resolve to the same card.
    fn enclosing_hover_card(&self, id: StableNodeId) -> Option<StableNodeId> {
        let mut current = Some(id);
        while let Some(id) = current {
            if self
                .world
                .widget_visual_ref(id)
                .is_some_and(|v| v.is(crate::VisualRole::HOVER_SURFACE))
            {
                return Some(id);
            }
            current = self.world.parent_id(id);
        }
        None
    }

    /// Nearest hover-tracked menu surface ancestor (`HoverCard`, or a `Popover`
    /// with hover-intent enabled): trigger, gap bridge, and open surface all
    /// resolve to the same root.
    fn enclosing_hover_surface(&self, id: StableNodeId) -> Option<StableNodeId> {
        let mut current = Some(id);
        while let Some(id) = current {
            if self
                .world
                .widget_visual_ref(id)
                .is_some_and(|v| v.is(crate::VisualRole::HOVER_TRACKED_SURFACE))
            {
                return Some(id);
            }
            current = self.world.parent_id(id);
        }
        None
    }

    pub fn activate_sidebar_section(
        &mut self,
        entity: Entity<SidebarSection>,
    ) -> Result<bool, FrameworkError> {
        if self.read(entity, |section| !section.collapsible || section.disabled)? {
            return Ok(false);
        }
        let now = self.component_lifecycle.now;
        let id = entity.id;
        let (sidebar_duration, sidebar_easing) = {
            let theme = self.world.node_theme(id);
            (
                theme.duration(nana_ui_core::MotionRole::SidebarCollapse),
                theme.easing(nana_ui_core::EasingRole::Expand),
            )
        };
        self.update_component(entity, |section, cx| {
            let from = section.animation_progress;
            section.state.toggle(now);
            let to = if section.state.expanded() { 1.0 } else { 0.0 };
            if let Some(animation) =
                crate::component_animation_id(crate::component_animation_kinds::SIDEBAR, id)
            {
                cx.mutations().start_animation(
                    crate::AnimationSpec::new(
                        animation,
                        id,
                        now,
                        sidebar_duration,
                        COMPONENT_FRAME_INTERVAL,
                        sidebar_easing,
                    )
                    .with_range(
                        crate::MotionValue::Scalar(from),
                        crate::MotionTo::Value(crate::MotionValue::Scalar(to)),
                    )
                    .with_interrupt(crate::MotionInterrupt::Retarget),
                );
            }
            cx.emit(ToggleChanged {
                checked: section.state.expanded(),
            });
        })?;
        Ok(true)
    }

    pub fn activate_settings_collapsible_card(
        &mut self,
        entity: Entity<SettingsCollapsibleCard>,
    ) -> Result<bool, FrameworkError> {
        if self.read(entity, |card| card.disabled)? {
            return Ok(false);
        }
        self.update_component(entity, |card, cx| {
            card.expanded = !card.expanded;
            cx.emit(ToggleChanged {
                checked: card.expanded,
            });
        })?;
        Ok(true)
    }

    pub fn activate_action_menu_item(
        &mut self,
        entity: Entity<ActionMenuItem>,
    ) -> Result<bool, FrameworkError> {
        let keep_open = self.read(entity, |item| item.keep_open)?;
        let activated = self.activate_component(entity, |item| item.disabled)?;
        if activated && !keep_open {
            self.close_owning_menu(entity.id)?;
        }
        Ok(activated)
    }

    /// Picking a command dismisses the menu that offered it, so the caller does
    /// not have to mirror the open state just to close it again.
    fn close_owning_menu(&mut self, item: StableNodeId) -> Result<(), FrameworkError> {
        let mut current = self.world.parent_id(item);
        while let Some(id) = current {
            if let Some(entity) = self.view_entity::<ActionMenu>(id) {
                if self.read(entity, |menu| menu.popover.open)? {
                    self.toggle_action_menu(entity)?;
                }
                return Ok(());
            }
            if let Some(entity) = self.view_entity::<Popover>(id) {
                if self.read(entity, |popover| popover.open)? {
                    self.toggle_popover(entity)?;
                }
                return Ok(());
            }
            if let Some(entity) = self.view_entity::<crate::AnchoredActionMenu>(id) {
                self.dismiss_anchored_menu(entity)?;
                return Ok(());
            }
            current = self.world.parent_id(id);
        }
        Ok(())
    }

    /// Close an open [`crate::AnchoredActionMenu`] as the framework does:
    /// through its overlay host when it is that host's open overlay (focus
    /// goes back where it was), and telling the application with
    /// [`crate::AnchoredMenuDismissed`]. Returns whether it was open.
    pub fn dismiss_anchored_menu(
        &mut self,
        entity: Entity<crate::AnchoredActionMenu>,
    ) -> Result<bool, FrameworkError> {
        if !self.read(entity, |menu| menu.open)? {
            return Ok(false);
        }
        let host = self.world.parent_id(entity.id).filter(|host| {
            self.world
                .overlay_host(*host)
                .is_some_and(|state| state.active == Some(entity.id))
        });
        if let Some(host) = host {
            // The host's dismissal writes `open` and emits the event.
            if self.dismiss_overlay(Entity::from_stable_id(host))? {
                return Ok(true);
            }
        }
        if let Some(note) = self
            .behavior(entity.id)
            .and_then(|b| b.overlay)
            .and_then(|o| o.note_anchored_menu_dismissed)
        {
            note(self, entity.id)?;
        }
        Ok(true)
    }

    /// The framework closed the anchored menu `root`: its `open` follows and
    /// the application hears of it. Nothing for any other view.
    pub(crate) fn note_anchored_menu_dismissed(
        &mut self,
        root: StableNodeId,
    ) -> Result<(), FrameworkError> {
        let Some(entity) = self.view_entity::<crate::AnchoredActionMenu>(root) else {
            return Ok(());
        };
        self.update_component(entity, |menu, cx| {
            if menu.open {
                menu.open = false;
                cx.emit(crate::AnchoredMenuDismissed);
            }
        })?;
        Ok(())
    }

    pub fn activate_segmented_option(
        &mut self,
        entity: Entity<SegmentedOption>,
    ) -> Result<bool, FrameworkError> {
        let Some(parent) = self.world.parent_id(entity.id) else {
            return Ok(false);
        };
        if self
            .store
            .views
            .get(&parent)
            .is_some_and(|view| view.is::<SegmentedControl>())
        {
            return self.request_segmented_selection(Entity::from_stable_id(parent), entity);
        }
        if self
            .store
            .views
            .get(&parent)
            .is_some_and(|view| view.is::<Tabs>())
        {
            return self.activate_tabs_option(Entity::from_stable_id(parent), entity.id);
        }
        Ok(false)
    }

    /// Activate a retained component selected by hit testing without exposing
    /// its concrete Rust type to a platform adapter.
    pub fn activate_node(&mut self, id: StableNodeId) -> Result<bool, FrameworkError> {
        if let Some(modal) = self.modal_action_context(id) {
            if modal.busy {
                return Ok(false);
            }
            if modal.close_action == Some(id) {
                return self
                    .close_gesture(modal.root, nana_ui_core::DialogCloseTrigger::CloseButton);
            }
        }
        let handler = self
            .view_type_id(id)
            .and_then(|type_id| self.store.activations.get(&type_id).cloned());
        match handler {
            Some(handler) => handler(self, id),
            None => Ok(false),
        }
    }

    pub fn is_range_field(&self, id: StableNodeId) -> bool {
        self.store
            .views
            .get(&id)
            .is_some_and(|view| view.is::<RangeField>())
    }

    pub fn is_xy_pad(&self, id: StableNodeId) -> bool {
        self.store
            .views
            .get(&id)
            .is_some_and(|view| view.is::<XYPad>())
    }

    pub fn pointer_target(&self, document: DocumentId, x: f32, y: f32) -> Option<StableNodeId> {
        let hit = self.world.hit_test(document, x, y);
        self.scrollbar_lane_target_above(document, x, y, hit)
            .or(hit)
    }

    /// Incrementally rebuild `builder` against `document`'s retained world and
    /// `HitIndex`, returning `Some(&InputRegionSnapshot)` only when hit-test state,
    /// visibility, transform, or `config` changed (#159).
    pub fn update_input_region<'b>(
        &self,
        builder: &'b mut crate::WindowInteractionRegionBuilder,
        document: DocumentId,
        config: crate::WindowInteractionRegionConfig,
    ) -> Option<&'b crate::InputRegionSnapshot> {
        builder.update(&self.world, document, config)
    }

    pub fn set_pointer_hover(
        &mut self,
        document: DocumentId,
        pointer_id: u64,
        target: Option<StableNodeId>,
    ) -> Result<Option<StableNodeId>, FrameworkError> {
        self.set_pointer_hover_at(document, pointer_id, target, self.component_lifecycle.now)
    }

    pub fn set_pointer_location(
        &mut self,
        document: DocumentId,
        pointer_id: u64,
        position: Option<(f32, f32)>,
    ) {
        let key = (document, pointer_id);
        if let Some(position) = position {
            self.component_lifecycle
                .pointer_positions
                .insert(key, position);
            let now = self.component_lifecycle.now;
            let speed = self
                .component_lifecycle
                .pointer_velocities
                .get(&key)
                .and_then(|&(prev_pos, prev_at, _)| {
                    let dt = now.saturating_sub(prev_at).as_secs_f32();
                    if dt > f32::default() {
                        Some((position.0 - prev_pos.0).hypot(position.1 - prev_pos.1) / dt)
                    } else {
                        None
                    }
                })
                .unwrap_or_default();
            self.component_lifecycle
                .pointer_velocities
                .insert(key, (position, now, speed));
        } else {
            self.component_lifecycle.pointer_positions.remove(&key);
            self.component_lifecycle.pointer_velocities.remove(&key);
        }
    }

    pub(crate) fn max_pointer_speed_in_document(&self, document: DocumentId) -> f32 {
        self.component_lifecycle
            .pointer_velocities
            .iter()
            .filter(|&(&(doc, _), _)| doc == document)
            .map(|(_, &(_, _, speed))| speed)
            .fold(f32::default(), f32::max)
    }

    /// The document animation clock: the time the last frame (or input
    /// event) sampled compositor animations at, in the Runtime's animation
    /// time domain. An application that schedules its own presentation —
    /// a typewriter reveal, a per-glyph effect start — reads this so its
    /// timestamps share the clock the compositor samples with, rather than
    /// a wall clock that drifts from it.
    pub fn animation_now(&self) -> std::time::Duration {
        self.world.animation_now()
    }

    /// Whether the document still has live retained roots. Host capability
    /// requests use the same UiWorld lifetime authority as Runtime routing.
    pub fn has_document(&self, document: DocumentId) -> bool {
        self.world.has_document(document)
    }

    /// Return the latest host-space pointer sample recorded for a document.
    pub fn pointer_position(&self, document: DocumentId, pointer_id: u64) -> Option<(f32, f32)> {
        self.component_lifecycle
            .pointer_positions
            .get(&(document, pointer_id))
            .copied()
    }

    pub fn set_pointer_hover_at(
        &mut self,
        document: DocumentId,
        pointer_id: u64,
        target: Option<StableNodeId>,
        now: Duration,
    ) -> Result<Option<StableNodeId>, FrameworkError> {
        self.component_lifecycle.now = now;
        self.world.observe_host_time(now);
        if target.is_none() {
            let mut i = 0;
            while let Some(lane) = self.capabilities.handler_at::<&'static ChromeLaneOps>(i) {
                i += 1;
                // A pointer that left, or was cancelled, is on no lane.
                (lane.hot_sync)(self, document, pointer_id, None)?;
            }
        }
        let previous = self.world.set_pointer_hover(document, pointer_id, target)?;
        if previous != target {
            if let Some(previous) = previous {
                self.leave_tooltip(previous)?;
            }
            if let Some(target) = target {
                self.enter_tooltip(target, now)?;
            }
            // Hover-tracked surfaces (HoverCard & hover-intent Popover) track
            // the pointer across their whole subtree: trigger, gap bridge, and
            // open content resolve to the same root, so moving between them
            // never closes it.
            let previous_card = previous.and_then(|id| self.enclosing_hover_surface(id));
            let next_card = target.and_then(|id| self.enclosing_hover_surface(id));
            match (previous_card, next_card) {
                (Some(card), Some(same)) if card == same => {
                    if let Some(lifecycle) = self
                        .component_lifecycle
                        .table_mut::<NodeSideMap<HoverCardLifecycle>>()
                        .get_mut(&card)
                    {
                        lifecycle.close_at = None;
                    }
                }
                (previous_card, next_card) => {
                    if let Some(card) = previous_card {
                        self.leave_hover_card(card, now)?;
                    }
                    if let Some(card) = next_card {
                        self.enter_hover_card(card, now)?;
                    }
                }
            }
            self.sync_scroll_view_hover(previous, target)?;
            self.sync_pointer_hover_listeners(previous, target)?;
        } else if let Some(target) = target {
            self.reposition_follow_cursor_tooltip(target)?;
            if let Some(card) = self.enclosing_hover_surface(target) {
                self.refresh_hover_card_flick_gate(card, now)?;
            }
        }
        self.sync_pointer_hooks(document, pointer_id, previous, target)?;
        if previous != target {
            self.sync_interactive_style_ancestors(&[previous, target]);
        }
        Ok(previous)
    }

    pub fn icon_button_tooltip(
        &self,
        entity: Entity<IconButton>,
    ) -> Result<Option<Entity<Tooltip>>, FrameworkError> {
        self.component_tooltip(entity)
    }

    /// The full-content tooltip owned by a component (including read-only paths).
    pub fn component_tooltip<C: ComponentView>(
        &self,
        entity: Entity<C>,
    ) -> Result<Option<Entity<Tooltip>>, FrameworkError> {
        self.read(entity, |_| ())?;
        Ok(self
            .component_lifecycle
            .tooltips()
            .and_then(|table| table.tooltips.get(&entity.id))
            .map(|tooltip| Entity::from_stable_id(tooltip.overlay)))
    }

    pub fn press_pointer(
        &mut self,
        document: DocumentId,
        pointer_id: u64,
        target: StableNodeId,
    ) -> Result<Option<StableNodeId>, FrameworkError> {
        let previous = self.world.press_pointer(document, pointer_id, target)?;
        self.sync_interactive_style_ancestors(&[previous, Some(target)]);
        Ok(previous)
    }

    pub fn release_pointer(
        &mut self,
        document: DocumentId,
        pointer_id: u64,
    ) -> Option<StableNodeId> {
        let previous = self.world.release_pointer_press(document, pointer_id);
        self.sync_interactive_style_ancestors(&[previous]);
        previous
    }

    /// Revoke capture immediately during host lifecycle cancellation. This
    /// keeps cancellation separate from the component mutation queue while
    /// reusing UiWorld's capture-change publication.
    pub fn release_pointer_capture(
        &mut self,
        document: DocumentId,
        pointer_id: u64,
    ) -> Option<StableNodeId> {
        self.world.release_pointer_capture(document, pointer_id)
    }

    /// Move focus to `target` and scroll it into every ancestor scrollport.
    pub fn focus_node(
        &mut self,
        document: DocumentId,
        target: StableNodeId,
    ) -> Result<bool, FrameworkError> {
        let moved = self.focus_node_in_place(document, target)?;
        if moved {
            self.reveal_focused_target(target)?;
        }
        Ok(moved)
    }

    /// Move focus to `target` without scrolling anything, like a web
    /// `focus({ preventScroll: true })`.
    ///
    /// A pointer press focuses this way: its target is already under the
    /// pointer, and scrolling would move the content out from under the
    /// release. An application restoring a saved scroll position and the focus
    /// inside it uses this too, so the restored offset stands.
    pub fn focus_node_in_place(
        &mut self,
        document: DocumentId,
        target: StableNodeId,
    ) -> Result<bool, FrameworkError> {
        if !self.world.focus_policy(target).allows_programmatic()
            || self.confirm_busy_action_subtree(target)
            || self.world.is_inert(target)
        {
            return Ok(false);
        }
        // A numeric draft settles before focus leaves it, so a half-typed value
        // never survives as the visible text of an unfocused field.
        if let Some(focused) = self.world.focused(document)
            && Some(focused) != Some(target)
            && let Some(settle) = self
                .behavior(focused)
                .and_then(|b| b.focus)
                .and_then(|f| f.on_blur_settle)
        {
            settle(self, document)?;
        }
        if let Some(focus_opt) = self
            .behavior(target)
            .and_then(|b| b.pointer_ops)
            .filter(|p| p.is_segmented_option)
            .and_then(|p| p.focus_segmented_option)
        {
            return focus_opt(self, document, target);
        }
        let previous_focus = self.world.focused(document);
        if previous_focus == Some(target) {
            return Ok(false);
        }
        let previous_focus_visible = self.world.focus_visible(document);
        let mut mutations = MutationQueue::new();
        mutations.request_focus(document, Some(target));
        self.commit_mutations(mutations)?;
        self.sync_interactive_style_nodes(&[
            previous_focus,
            previous_focus_visible,
            self.world.focused(document),
            self.world.focus_visible(document),
        ]);
        Ok(true)
    }

    pub fn clear_focus(&mut self, document: DocumentId) -> Result<bool, FrameworkError> {
        let previous_focus = self.world.focused(document);
        if previous_focus.is_none() {
            return Ok(false);
        }
        let previous_focus_visible = self.world.focus_visible(document);
        if let Some(settle) = self
            .behavior(previous_focus.unwrap())
            .and_then(|b| b.focus)
            .and_then(|f| f.on_blur_settle)
        {
            settle(self, document)?;
        }
        let mut mutations = MutationQueue::new();
        mutations.request_focus(document, None);
        self.commit_mutations(mutations)?;
        self.sync_interactive_style_nodes(&[
            previous_focus,
            previous_focus_visible,
            self.world.focused(document),
            self.world.focus_visible(document),
        ]);
        Ok(true)
    }

    /// Apply an assistive-technology action through the same typed component
    /// mutations used by pointer and keyboard input.
    ///
    /// An action on a node of an inert subtree
    /// ([`nana_ui_core::LayoutStyle::inert`]) is refused.
    pub fn apply_accessibility_action(
        &mut self,
        document: DocumentId,
        request: AccessibilityActionRequest,
    ) -> Result<bool, FrameworkError> {
        let mut i = 0;
        while let Some(handler) = self
            .capabilities
            .handler_at::<hooks::VirtualA11yActionHook>(i)
        {
            i += 1;
            if (handler.0)(self, document, request.target, &request.action)? {
                return Ok(true);
            }
        }
        let owner = match &request.action {
            AccessibilityAction::ActivateMenuItem { menu, .. } => *menu,
            AccessibilityAction::Click => crate::decode_virtual_menu_item(request.target)
                .map(|(menu, _)| menu)
                .unwrap_or(request.target),
            AccessibilityAction::Focus => crate::decode_virtual_menu_item(request.target)
                .map(|(menu, _)| menu)
                .unwrap_or(request.target),
            _ => request.target,
        };
        if self.world.document_of(owner) != Some(document)
            || self.world.is_inert(owner)
            || self.world.is_inert(request.target)
        {
            return Ok(false);
        }
        match request.action {
            AccessibilityAction::Click => {
                if let Some((menu, slot)) = crate::decode_virtual_menu_item(request.target)
                    && let Some(activate) = self
                        .behavior(menu)
                        .and_then(|b| b.a11y)
                        .and_then(|a| a.activate_context_menu_index)
                {
                    let Some(index) = self.world.virtual_menu_row_index(menu, slot) else {
                        return Ok(false);
                    };
                    return activate(self, menu, index);
                }
                if let Some((field, slot)) = crate::decode_virtual_menu_item(request.target)
                    && let Some(activate) = self
                        .behavior(field)
                        .and_then(|b| b.a11y)
                        .and_then(|a| a.activate_select_option)
                    && let Some(handled) = activate(self, field, slot)?
                {
                    return Ok(handled);
                }
                if self.activate_node(request.target)? {
                    return Ok(true);
                }
                // Text fields have no Activate handler; Click means focus so
                // the IME / TalkBack editing session can attach.
                if self.view_entity::<TextInput>(request.target).is_some()
                    || self.view_entity::<TextArea>(request.target).is_some()
                    || self.view_entity::<NumberInput>(request.target).is_some()
                {
                    return self.focus_node(document, request.target);
                }
                Ok(false)
            }
            AccessibilityAction::ActivateMenuItem { menu, slot } => {
                if crate::decode_virtual_menu_item(request.target) != Some((menu, slot)) {
                    return Ok(false);
                }
                if let Some(activate) = self
                    .behavior(menu)
                    .and_then(|b| b.a11y)
                    .and_then(|a| a.activate_select_option)
                    && let Some(handled) = activate(self, menu, slot)?
                {
                    return Ok(handled);
                }
                let Some(activate) = self
                    .behavior(menu)
                    .and_then(|b| b.a11y)
                    .and_then(|a| a.activate_context_menu_index)
                else {
                    return Ok(false);
                };
                let Some(index) = self.world.virtual_menu_row_index(menu, slot) else {
                    return Ok(false);
                };
                activate(self, menu, index)
            }
            AccessibilityAction::Focus => {
                if let Some((menu, slot)) = crate::decode_virtual_menu_item(request.target)
                    && let Some(focus_index) = self
                        .behavior(menu)
                        .and_then(|b| b.a11y)
                        .and_then(|a| a.focus_context_menu_index)
                {
                    let Some(index) = self.world.virtual_menu_row_index(menu, slot) else {
                        return Ok(false);
                    };
                    return focus_index(self, menu, index);
                }
                self.focus_node(document, request.target)
            }
            AccessibilityAction::Increment | AccessibilityAction::Decrement => {
                let steps = matches!(request.action, AccessibilityAction::Increment) as i32 * 2 - 1;
                let adjustment = if steps > 0 {
                    RangeAdjustment::Increment
                } else {
                    RangeAdjustment::Decrement
                };
                if let Some(a11y) = self.behavior(request.target).and_then(|b| b.a11y) {
                    if let Some(adjust) = a11y.adjust_range {
                        return adjust(self, request.target, adjustment);
                    }
                    if let Some(step) = a11y.step {
                        return step(self, request.target, steps);
                    }
                }
                let mut i = 0;
                while let Some(ops) = self
                    .capabilities
                    .handler_at::<&'static hooks::ValueControlA11yOps>(i)
                {
                    i += 1;
                    if (ops.try_adjust)(self, request.target, adjustment)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            AccessibilityAction::Expand | AccessibilityAction::Collapse => {
                let expand = matches!(request.action, AccessibilityAction::Expand);
                if let Some(set_expanded) = self
                    .behavior(request.target)
                    .and_then(|b| b.a11y)
                    .and_then(|a| a.set_expanded)
                {
                    return set_expanded(self, request.target, expand);
                }
                Ok(false)
            }
            AccessibilityAction::Scroll(direction, unit) => {
                if !self.world.is_scroll_container(request.target) {
                    return Ok(false);
                }
                let metrics = self.world.scroll_metrics(request.target);
                let (width, height) = metrics
                    .map(|metrics| (metrics.viewport_width, metrics.viewport_height))
                    .unwrap_or((40.0, 40.0));
                self.scroll_node_by(request.target, direction.delta(unit, width, height))
            }
            AccessibilityAction::SetScrollOffset(offset) => {
                if !self.world.is_scroll_container(request.target) {
                    return Ok(false);
                }
                let current = self.world.scroll_offset(request.target).unwrap_or_default();
                self.scroll_node_by(
                    request.target,
                    ScrollOffset {
                        x: offset.x - current.x,
                        y: offset.y - current.y,
                    },
                )
            }
            AccessibilityAction::SetValue(value) => {
                if let Some(set_text) = self
                    .behavior(request.target)
                    .and_then(|b| b.a11y)
                    .and_then(|a| a.set_text)
                {
                    return set_text(self, request.target, &value);
                }
                // Every other editor and search field: its type's own hooks.
                if let Some(hooks) = self.editable_hooks(request.target) {
                    return (hooks.set_value)(self, request.target, value);
                }
                if let Some(set_range) = self
                    .behavior(request.target)
                    .and_then(|b| b.a11y)
                    .and_then(|a| a.set_range_value)
                {
                    return value
                        .parse::<f64>()
                        .ok()
                        .map(|value| set_range(self, request.target, value))
                        .transpose()
                        .map(|changed| changed.unwrap_or(false));
                }
                let mut i = 0;
                while let Some(ops) = self
                    .capabilities
                    .handler_at::<&'static hooks::ValueControlA11yOps>(i)
                {
                    i += 1;
                    if (ops.try_set_text)(self, request.target, &value)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            AccessibilityAction::SetSelection(selection) => {
                if let Some(hooks) = self.editable_hooks(request.target) {
                    return (hooks.set_selection)(self, request.target, selection);
                }
                Ok(false)
            }
        }
    }

    /// Choose the option in accessibility `slot` of select `field`'s open
    /// menu, as a press on its row does. `None` when `field` is no Select,
    /// Dropdown or SearchDropdown.
    pub(crate) fn activate_select_option(
        &mut self,
        field: StableNodeId,
        slot: u16,
    ) -> Result<Option<bool>, FrameworkError> {
        let select = self.view_entity::<Select>(field);
        let dropdown = self.view_entity::<Dropdown>(field);
        let search = self.view_entity::<SearchDropdown>(field);
        if select.is_none() && dropdown.is_none() && search.is_none() {
            return Ok(None);
        }
        // Only an open menu's shown rows have nodes.
        let Some(row) = self.world.virtual_menu_row_index(field, slot) else {
            return Ok(Some(false));
        };
        if let Some(entity) = select {
            return self
                .update_component(entity, |select, cx| {
                    let opened = select.menu.opened;
                    if let Some(changed) = select.select_index(row) {
                        cx.emit(changed);
                    }
                    opened && !select.menu.opened
                })
                .map(Some);
        }
        if let Some(entity) = dropdown {
            return self
                .update_component(entity, |dropdown, cx| {
                    dropdown.select_index(row).is_some_and(|event| {
                        cx.emit(event);
                        true
                    })
                })
                .map(Some);
        }
        let Some(entity) = search else {
            return Ok(Some(false));
        };
        self.update_component(entity, |dropdown, cx| {
            // The menu lists only the options the query matches.
            let Some(index) = dropdown.visible_indices().get(row).copied() else {
                return false;
            };
            dropdown.select_index(index).is_some_and(|event| {
                cx.emit(event);
                true
            })
        })
        .map(Some)
    }

    fn activate_component<C: ComponentView>(
        &mut self,
        entity: Entity<C>,
        disabled: impl FnOnce(&C) -> bool,
    ) -> Result<bool, FrameworkError> {
        if let Some(modal) = self.modal_action_context(entity.id) {
            let root = modal.root;
            if modal.busy {
                return Ok(false);
            }
            if modal.close_action == Some(entity.id) {
                return self.close_gesture(root, nana_ui_core::DialogCloseTrigger::CloseButton);
            }
            if let Some(intent) = modal.intent {
                if let Some(announce) = self
                    .behavior(root)
                    .and_then(|b| b.overlay)
                    .and_then(|o| o.announce_confirm_intent)
                {
                    announce(self, root, intent)?;
                }
                return Ok(true);
            }
        }
        if self.read(entity, disabled)? {
            return Ok(false);
        }
        self.update_component(entity, |_component, cx| cx.emit(Activate))?;
        Ok(true)
    }

    pub fn toggle_checkbox(&mut self, entity: Entity<Checkbox>) -> Result<bool, FrameworkError> {
        if self.read(entity, |checkbox| checkbox.disabled)? {
            return Ok(false);
        }
        self.update_component(entity, |checkbox, cx| {
            checkbox.checked = !checkbox.checked;
            cx.emit(ToggleChanged {
                checked: checkbox.checked,
            });
        })?;
        Ok(true)
    }

    pub fn toggle_switch(&mut self, entity: Entity<Switch>) -> Result<bool, FrameworkError> {
        if self.read(entity, |switch| switch.disabled || switch.loading)? {
            return Ok(false);
        }
        self.update_component(entity, |switch, cx| {
            switch.checked = !switch.checked;
            cx.emit(ToggleChanged {
                checked: switch.checked,
            });
        })?;
        Ok(true)
    }

    /// Route a backend-neutral table navigation intent from current focus.
    pub fn navigate_focused_table(
        &mut self,
        document: DocumentId,
        navigation: crate::TableNavigation,
        page_rows: usize,
    ) -> Result<bool, FrameworkError> {
        let mut current = self.world.focused(document);
        while let Some(id) = current {
            if self
                .store
                .views
                .get(&id)
                .is_some_and(|view| view.is::<Table>())
            {
                return self.navigate_table(Entity::from_stable_id(id), navigation, page_rows);
            }
            current = self.world.parent_id(id);
        }
        Ok(false)
    }

    /// Move table focus using backend-neutral navigation intent. The retained
    /// hierarchy is the row/cell authority; no parallel selection matrix is
    /// stored by the component or platform adapter.
    ///
    /// A move onto a body cell also raises
    /// [`crate::TableSelectionRequested`] with a plain
    /// [`nana_ui_core::SelectionGesture::Move`].
    pub fn navigate_table(
        &mut self,
        table: Entity<Table>,
        navigation: crate::TableNavigation,
        page_rows: usize,
    ) -> Result<bool, FrameworkError> {
        self.navigate_table_with(
            table,
            navigation,
            page_rows,
            nana_ui_core::SelectionModifiers::NONE,
        )
    }

    /// [`Self::navigate_table`] with the selection modifiers the key came
    /// with: Shift extends from the anchor, Ctrl moves without selecting.
    pub fn navigate_table_with(
        &mut self,
        table: Entity<Table>,
        navigation: crate::TableNavigation,
        page_rows: usize,
        modifiers: nana_ui_core::SelectionModifiers,
    ) -> Result<bool, FrameworkError> {
        self.read(table, |_| ())?;
        let table_node = self
            .world
            .node(table.id)
            .ok_or(FrameworkError::MissingView(table.id))?;
        let rows = table_node
            .children
            .iter()
            .filter_map(|row| {
                let row = self.world.node(*row)?;
                matches!(&row.kind, NodeKind::Element { tag } if tag == "tr").then(|| {
                    row.children
                        .into_iter()
                        .filter(|cell| {
                            self.world.node(*cell).is_some_and(|cell| {
                                matches!(&cell.kind, NodeKind::Element { tag } if tag == "td" || tag == "th")
                            })
                        })
                        .collect::<Vec<_>>()
                })
            })
            .filter(|cells| !cells.is_empty())
            .collect::<Vec<_>>();
        let column_count = rows.iter().map(Vec::len).max().unwrap_or_default();
        if rows.is_empty() || column_count == 0 {
            return Ok(false);
        }
        let focused = self.world.focused(table_node.document);
        let current = focused.and_then(|focused| {
            rows.iter().enumerate().find_map(|(row, cells)| {
                cells
                    .iter()
                    .position(|cell| *cell == focused)
                    .map(|column| crate::TableCursor { row, column })
            })
        });
        let mut cursor = current.unwrap_or(crate::TableCursor { row: 0, column: 0 });
        let moved =
            current.is_none() || cursor.navigate(navigation, rows.len(), column_count, page_rows);
        if !moved {
            return Ok(false);
        }
        cursor.column = cursor.column.min(rows[cursor.row].len() - 1);
        let cell = rows[cursor.row][cursor.column];
        self.update_component(table, |_table, cx| {
            cx.mutations()
                .request_focus(table_node.document, Some(cell));
            cx.emit(crate::TableCellFocused {
                row: cursor.row,
                column: cursor.column,
                cell,
            });
        })?;
        self.request_table_move_selection(table, cell, modifiers)?;
        Ok(true)
    }

    pub(crate) fn has_event_listener<E: 'static>(&self, id: StableNodeId) -> bool {
        self.lifecycle
            .event_handlers
            .contains_key(&(id, TypeId::of::<E>()))
    }

    pub fn read<V: View, R>(
        &self,
        entity: Entity<V>,
        read: impl FnOnce(&V) -> R,
    ) -> Result<R, FrameworkError> {
        if !self.world.contains(entity.id) {
            return Err(FrameworkError::MissingView(entity.id));
        }
        if let Some(view) = self.store.views.get(&entity.id) {
            let view = view
                .downcast_ref::<V>()
                .ok_or(FrameworkError::ViewType(entity.id))?;
            return Ok(read(view));
        }
        if let Some(elided) = self.world.elided_view(entity.id) {
            let view = elided
                .downcast_ref::<V>()
                .ok_or(FrameworkError::ViewType(entity.id))?;
            return Ok(read(view));
        }
        Err(FrameworkError::MissingView(entity.id))
    }

    fn inherit_segmented_option_surface<T: 'static>(&self, id: StableNodeId, staged: &mut T) {
        if TypeId::of::<T>() != TypeId::of::<SegmentedOption>() {
            return;
        }
        let Some(parent) = self.world.parent_id(id) else {
            return;
        };
        // Tabs own their options directly, with the tab chrome.
        let parent = self.store.views.get(&parent);
        let surface = parent
            .and_then(|view| view.downcast_ref::<SegmentedControl>())
            .map(SegmentedControl::option_surface)
            .or_else(|| {
                parent
                    .and_then(|view| view.downcast_ref::<crate::Tabs>())
                    .map(crate::Tabs::option_surface)
            });
        let Some((size, chrome, fill)) = surface else {
            return;
        };
        let Some(option) = (&mut *staged as &mut dyn Any).downcast_mut::<SegmentedOption>() else {
            return;
        };
        option.synchronize_surface(size, chrome, fill);
        let control = parent.and_then(|view| view.downcast_ref::<SegmentedControl>());
        option.apply_wrap(control.is_some_and(SegmentedControl::wrap_value));
        option.apply_compact(control.is_some_and(SegmentedControl::is_compact));
    }

    /// Update a low-level [`View`], deliver closure events, then atomically
    /// commit all retained-tree mutations produced by the update.
    ///
    /// This is the raw compatibility path. For a [`ComponentView`], it does
    /// not run `ComponentView::project`, compare component state, or execute
    /// component lifecycle hooks. Use [`Self::update_component`] for typed
    /// components; this method remains public for plain views and host
    /// placeholders that have not adopted that contract yet.
    #[doc(hidden)]
    pub fn update<V: View, R>(
        &mut self,
        entity: Entity<V>,
        update: impl FnOnce(&mut V, &mut ViewContext<'_, V>) -> R,
    ) -> Result<R, FrameworkError> {
        self.update_inner(entity, update, |_view, _world, _mutations| {})
    }

    /// Replaces a component's application-owned props, keeping the interaction
    /// state the runtime owns.
    ///
    /// This is the entry point for the "rebuild the component from application
    /// state" pattern. Assigning over the component inside
    /// [`Self::update_component`] overwrites runtime-owned fields too, which is
    /// how a refresh ends up closing an open menu or resetting a caret; this
    /// routes through [`ComponentView::reconcile`], where each component
    /// decides what survives.
    pub fn set_component<C: ComponentView>(
        &mut self,
        entity: Entity<C>,
        next: C,
    ) -> Result<(), FrameworkError> {
        self.update_component(entity, |component, _| component.reconcile(next))
    }

    /// Update component state and project the final state after all closure
    /// events emitted by the update have been delivered.
    ///
    /// An update that leaves the component equal to what it was, emitted no
    /// event and queued no mutation that changes the tree is a no-op: it
    /// returns without projecting, committing, or running lifecycle and
    /// assemblers. Program messages it dispatched are still delivered. Rewriting
    /// every row of a list with the values it already has therefore costs a
    /// clone and a comparison per component, so applications do not need to
    /// fingerprint rows to skip unchanged ones. Use
    /// [`Self::reproject_component`] to project an unchanged component again
    /// against a world that moved under it.
    pub fn update_component<C: ComponentView, R>(
        &mut self,
        entity: Entity<C>,
        update: impl FnOnce(&mut C, &mut ViewContext<'_, C>) -> R,
    ) -> Result<R, FrameworkError> {
        self.update_component_inner(entity, update, Projection::IfChanged)
    }

    /// Project `entity` again and commit whatever changed, even though its own
    /// data did not.
    ///
    /// For state a component derives in `project` from the world rather than
    /// from its fields — child structure, installed metrics, recipes, the
    /// text backend. [`Self::update_component`] with an empty closure no
    /// longer does this.
    pub fn reproject_component<C: ComponentView>(
        &mut self,
        entity: Entity<C>,
    ) -> Result<(), FrameworkError> {
        update_erased::<C>(self, entity.id, Projection::Always, None)
    }

    fn update_component_inner<C: ComponentView, R>(
        &mut self,
        entity: Entity<C>,
        update: impl FnOnce(&mut C, &mut ViewContext<'_, C>) -> R,
        projection: Projection,
    ) -> Result<R, FrameworkError> {
        let mut update = Some(update);
        let mut result = None;
        self.update_component_staged(
            entity,
            &mut |component, cx| {
                if let Some(update) = update.take() {
                    result = Some(update(component, cx));
                }
            },
            projection,
        )?;
        Ok(result.expect("an update that returned ran its closure"))
    }

    /// The update itself, once per component type. The closure arrives as
    /// one dynamic call: generic over it, this body was copied for every
    /// call site of [`Self::update_component`] and every editing hook, some
    /// 3 KiB each time.
    #[inline(never)]
    fn update_component_staged<C: ComponentView>(
        &mut self,
        entity: Entity<C>,
        update: &mut dyn FnMut(&mut C, &mut ViewContext<'_, C>),
        projection: Projection,
    ) -> Result<(), FrameworkError> {
        if !self.world.contains(entity.id) {
            return Err(FrameworkError::MissingView(entity.id));
        }
        let removed_box = self.store.views.remove(&entity.id);
        let elided_box = if removed_box.is_none() {
            let Some(elided) = self.world.elided_view(entity.id) else {
                return Err(FrameworkError::MissingView(entity.id));
            };
            if !elided.is::<C>() {
                return Err(FrameworkError::ViewType(entity.id));
            }
            Some(elided)
        } else {
            None
        };
        let component: &C = match removed_box.as_ref().or(elided_box.as_ref()) {
            Some(boxed) => match boxed.downcast_ref::<C>() {
                Some(component) => component,
                None => {
                    if let Some(removed) = removed_box {
                        self.store.views.insert(entity.id, removed);
                    }
                    return Err(FrameworkError::ViewType(entity.id));
                }
            },
            None => unreachable!("validated view must remain present"),
        };
        let document = self
            .world
            .document_of(entity.id)
            .ok_or(FrameworkError::MissingView(entity.id))?;
        let mut staged = component.clone();
        let mut mutations = MutationQueue::new();
        let mut events = VecDeque::new();
        let mut program_messages = std::mem::take(&mut self.lifecycle.program_messages);
        update(
            &mut staged,
            &mut ViewContext {
                document,
                entity,
                mutations: &mut mutations,
                events: &mut events,
                program_messages: &mut program_messages,
                now: self.component_lifecycle.now,
                modifiers: self.input.routing_modifiers,
                reassemble: false,
            },
        );
        staged.fit_framework_limits();
        self.inherit_segmented_option_surface(entity.id, &mut staged);
        staged.announce_change(
            component,
            &mut ViewContext {
                document,
                entity,
                mutations: &mut mutations,
                events: &mut events,
                program_messages: &mut program_messages,
                now: self.component_lifecycle.now,
                modifiers: self.input.routing_modifiers,
                reassemble: false,
            },
        );
        let mut projected = false;
        if projection == Projection::IfChanged
            && events.is_empty()
            && self.world.is_noop_batch(&mutations)
            && staged == *component
        {
            // `PartialEq` cannot see what these read, so project and look.
            if C::ALWAYS_REPROJECT {
                self.project_component(entity.id, &staged, &self.world, &mut mutations);
                projected = true;
            }
            if !projected || self.world.is_noop_batch(&mutations) {
                self.lifecycle.program_messages = program_messages;
                if let Some(boxed) = removed_box {
                    self.store_component_view(entity.id, boxed);
                }
                return Ok(());
            }
        }
        let previous = removed_box.unwrap_or_else(|| elided_box.expect("elided view"));
        self.finish_component_update(
            entity.id,
            TypeId::of::<C>(),
            StagedUpdate {
                staged: Box::new(staged),
                previous,
                mutations,
                events,
                program_messages,
            },
            (!projected).then_some(project_staged::<C>),
            projection,
        )
    }

    /// What follows a staged update that changed something: its events, its
    /// projection, the commit and the follow-ups. None of it depends on the
    /// component type beyond `project`, so it is compiled once rather than
    /// with every [`Self::update_component_staged`].
    #[inline(never)]
    fn finish_component_update(
        &mut self,
        id: StableNodeId,
        type_id: TypeId,
        update: StagedUpdate,
        project: Option<ProjectStagedFn>,
        projection: Projection,
    ) -> Result<(), FrameworkError> {
        let StagedUpdate {
            mut staged,
            previous,
            mut mutations,
            mut events,
            mut program_messages,
        } = update;
        let delivered = self.deliver_events(
            id,
            staged.as_mut(),
            &mut mutations,
            &mut events,
            &mut program_messages,
        );
        self.lifecycle.program_messages = program_messages;
        if delivered.is_ok()
            && let Some(project) = project
        {
            project(self, staged.as_ref(), id, &self.world, &mut mutations);
        }
        let commit =
            delivered.and_then(|observers| self.commit_mutations(mutations).map(|_| observers));
        self.store_component_view(id, if commit.is_ok() { staged } else { previous });
        let observers = commit?;
        let suspended = if self.world.is_mounted(id) {
            Ok(())
        } else {
            self.suspend(id)
        };
        let own = suspended.and_then(|()| {
            if projection == Projection::ProjectOnly {
                return Ok(());
            }
            self.sync_component_lifecycle(id)?;
            self.run_component_assembler(id, type_id)
        });
        // Observer handlers already changed their components; their chrome
        // follows even when this component's own follow-up fails.
        let observed = self.follow_up_observers(id, observers);
        own.and(observed)?;
        // A surface that asked to open or close while this view was out
        // being updated asks again now that it is back, and a focus move it
        // missed reaches it.
        self.drain_modal_syncs()?;
        self.drain_focus_within()?;
        Ok(())
    }

    /// Projects the components observer handlers changed in place, and
    /// reconciles the children a composite derives from its own props.
    ///
    /// Observer handlers mutate their view directly rather than through a
    /// staged `update_component`, so nothing else projects that state: a
    /// later write that leaves the component equal takes the no-op path.
    ///
    /// Components like `Chip`, `PathField` or `DesktopShell` own child nodes
    /// that follow their fields. Requiring the application to remember a
    /// matching `assemble_*` after every write made stale chrome a silent
    /// failure, so the write itself drives it. Assemblers are idempotent and
    /// return early when nothing changed; the guard keeps the
    /// `update_component` calls they make from re-entering.
    fn follow_up_observers(
        &mut self,
        source: StableNodeId,
        observers: Vec<TouchedObserver>,
    ) -> Result<(), FrameworkError> {
        let mut outcome = Ok(());
        for observer in observers {
            if observer.id == source || !self.world.contains(observer.id) {
                continue;
            }
            let followed = match self.reprojector(observer.type_id) {
                Some(reproject) => {
                    let result = reproject(
                        self,
                        observer.id,
                        if observer.reassemble {
                            Projection::Always
                        } else {
                            Projection::ProjectOnly
                        },
                        None,
                    );
                    if observer.reassemble {
                        result.and(self.run_slot_assembler(observer.id, observer.type_id))
                    } else {
                        result
                    }
                }
                None if observer.reassemble => {
                    self.run_built_assembler(observer.id, observer.type_id)
                }
                None => Ok(()),
            };
            outcome = outcome.and(followed);
        }
        outcome
    }

    /// Suspends a parked component's lifecycle and projects whatever that
    /// changed in its view.
    fn suspend(&mut self, id: StableNodeId) -> Result<(), FrameworkError> {
        if !self.suspend_component_lifecycle(id) {
            return Ok(());
        }
        self.reproject_view(id, Projection::ProjectOnly)
    }

    /// Projects the view at `id`, whatever its type.
    pub(super) fn reproject_view(
        &mut self,
        id: StableNodeId,
        projection: Projection,
    ) -> Result<(), FrameworkError> {
        let reproject = self
            .view_type_id(id)
            .and_then(|type_id| self.reprojector(type_id));
        match reproject {
            Some(reproject) => reproject(self, id, projection, None),
            None => Ok(()),
        }
    }

    /// The type-erased [`Self::reproject_component`] for a component type,
    /// known once any instance of it was created.
    fn reprojector(&self, type_id: TypeId) -> Option<UpdateErasedFn> {
        self.store.reprojectors.get(&type_id).copied()
    }

    fn run_component_assembler(
        &mut self,
        id: StableNodeId,
        type_id: TypeId,
    ) -> Result<(), FrameworkError> {
        let assembler = self.store.behaviors.get(&type_id).and_then(|b| b.assembler);
        self.run_assembler(id, assembler)
    }

    /// [`TypeBehavior::slot_assembler`], for the view layer.
    pub(crate) fn run_slot_assembler(
        &mut self,
        id: StableNodeId,
        type_id: TypeId,
    ) -> Result<(), FrameworkError> {
        let assembler = self
            .store
            .behaviors
            .get(&type_id)
            .and_then(|b| b.slot_assembler);
        self.run_assembler(id, assembler)
    }

    /// What assembles a composite a view just built: its slot assembler, or
    /// the assembler that otherwise runs only after a write.
    pub(crate) fn run_built_assembler(
        &mut self,
        id: StableNodeId,
        type_id: TypeId,
    ) -> Result<(), FrameworkError> {
        let behavior = self.store.behaviors.get(&type_id);
        let assembler = behavior.and_then(|b| b.slot_assembler.or(b.assembler));
        self.run_assembler(id, assembler)
    }

    fn run_assembler(
        &mut self,
        id: StableNodeId,
        assembler: Option<fn(&mut AppContext, StableNodeId) -> Result<bool, FrameworkError>>,
    ) -> Result<(), FrameworkError> {
        let Some(assembler) = assembler else {
            return Ok(());
        };
        if !self.world.contains(id) || !self.store.assembling.insert(id) {
            return Ok(());
        }
        let outcome = assembler(self, id);
        self.store.assembling.remove(&id);
        outcome.map(|_| ())
    }

    fn update_inner<V: View, R>(
        &mut self,
        entity: Entity<V>,
        update: impl FnOnce(&mut V, &mut ViewContext<'_, V>) -> R,
        project: impl FnOnce(&V, &UiWorld, &mut MutationQueue),
    ) -> Result<R, FrameworkError> {
        if !self.world.contains(entity.id) {
            return Err(FrameworkError::MissingView(entity.id));
        }
        let mut boxed = match self.store.views.remove(&entity.id) {
            Some(boxed) => boxed,
            None => match self.world.elided_view(entity.id) {
                Some(elided) => {
                    if !elided.is::<V>() {
                        return Err(FrameworkError::ViewType(entity.id));
                    }
                    elided
                }
                None => return Err(FrameworkError::MissingView(entity.id)),
            },
        };
        if !boxed.is::<V>() {
            self.store_component_view(entity.id, boxed);
            return Err(FrameworkError::ViewType(entity.id));
        }
        let view = boxed
            .downcast_mut::<V>()
            .expect("view type was checked before update");
        let document = self
            .world
            .document_of(entity.id)
            .ok_or(FrameworkError::MissingView(entity.id))?;
        let mut mutations = MutationQueue::new();
        let mut events = VecDeque::new();
        let mut program_messages = std::mem::take(&mut self.lifecycle.program_messages);
        let result = update(
            view,
            &mut ViewContext {
                document,
                entity,
                mutations: &mut mutations,
                events: &mut events,
                program_messages: &mut program_messages,
                now: self.component_lifecycle.now,
                modifiers: self.input.routing_modifiers,
                reassemble: false,
            },
        );
        self.inherit_segmented_option_surface(entity.id, view);
        let delivered = self.deliver_events(
            entity.id,
            view,
            &mut mutations,
            &mut events,
            &mut program_messages,
        );
        self.lifecycle.program_messages = program_messages;
        if delivered.is_ok() {
            project(view, &self.world, &mut mutations);
        }
        self.store_component_view(entity.id, boxed);
        let observers =
            delivered.and_then(|observers| self.commit_mutations(mutations).map(|_| observers))?;
        if self.world.contains(entity.id) && !self.world.is_mounted(entity.id) {
            self.suspend(entity.id)?;
        }
        self.follow_up_observers(entity.id, observers)?;
        self.drain_modal_syncs()?;
        self.drain_focus_within()?;
        Ok(result)
    }

    /// Remove a low-level [`View`] and its retained node.
    ///
    /// This is the raw counterpart to the typed component lifecycle. It
    /// despawns the node and returns the stored value without invoking a
    /// component projection. Hosts should use it only for plain views and
    /// compatibility placeholders; ordinary components should be removed by
    /// the owning component/host lifecycle.
    #[doc(hidden)]
    pub fn remove_view<V: View>(&mut self, entity: Entity<V>) -> Result<V, FrameworkError> {
        self.read(entity, |_| ())?;
        let boxed = match self.store.views.remove(&entity.id) {
            Some(boxed) => boxed,
            None => self
                .world
                .elided_view(entity.id)
                .expect("validated view must remain present"),
        };
        self.despawn_node(entity.id)?;
        boxed
            .downcast::<V>()
            .map(|view| *view)
            .map_err(|_| FrameworkError::ViewType(entity.id))
    }

    pub(crate) fn attach_child(
        &mut self,
        parent: StableNodeId,
        child: StableNodeId,
    ) -> Result<(), FrameworkError> {
        if !self.world.contains(parent) {
            return Err(FrameworkError::MissingView(parent));
        }
        if !self.world.contains(child) {
            return Err(FrameworkError::MissingView(child));
        }
        let mut queue = MutationQueue::new();
        queue.insert(parent, child, None);
        self.commit_mutations(queue)?;
        Ok(())
    }

    pub(super) fn despawn_node(&mut self, id: StableNodeId) -> Result<(), FrameworkError> {
        if !self.world.contains(id) {
            return Err(FrameworkError::MissingView(id));
        }
        let mut subtree = Vec::new();
        let mut stack = vec![id];
        while let Some(current) = stack.pop() {
            let snapshot = self
                .world
                .node(current)
                .ok_or(FrameworkError::MissingView(current))?;
            stack.extend(snapshot.children.iter().rev().copied());
            subtree.push(current);
        }
        let mut queue = MutationQueue::new();
        queue.despawn_subtree(id);
        self.commit_mutations(queue)?;
        let removed = subtree.iter().copied().collect::<HashSet<_>>();
        self.forget_subtree(&removed);
        Ok(())
    }

    /// Despawns several nodes in one commit: the children an assembly no
    /// longer declares. One [`Self::despawn_node`] each was a commit each,
    /// and every commit that takes a child out of a parent settles that
    /// parent's remaining children again, so dropping a hundred of 16,000
    /// keyed children cost a hundred passes over the rest.
    pub(super) fn despawn_nodes(&mut self, ids: &[StableNodeId]) -> Result<(), FrameworkError> {
        if ids.is_empty() {
            return Ok(());
        }
        if let Some(missing) = ids.iter().find(|id| !self.world.contains(**id)) {
            return Err(FrameworkError::MissingView(*missing));
        }
        // Deepest first. A keyed child placed under one of its siblings is
        // inside that sibling's subtree, and a subtree is despawned whole:
        // the child has to go before the node it sits under.
        let depth = |id: StableNodeId| {
            std::iter::successors(self.world.parent_id(id), |id| self.world.parent_id(*id)).count()
        };
        let mut ordered: Vec<(usize, StableNodeId)> =
            ids.iter().map(|id| (depth(*id), *id)).collect();
        ordered.compact_sort_by_key(|(depth, _)| std::cmp::Reverse(*depth));
        let mut queue = MutationQueue::with_capacity(ordered.len());
        for (_, id) in ordered {
            queue.despawn_subtree(id);
        }
        // The commit forgets what it despawns.
        self.commit_mutations(queue)?;
        Ok(())
    }

    fn release_empty_document_layout(&mut self, document: DocumentId) {
        if !self.world.has_document_roots(document) {
            self.layout.layout_cache.remove_document(document);
            self.world.clear_document_viewport(document);
        }
    }

    /// A keyed child placed away from its declared parent is still that
    /// parent's: when the batch despawns the parent, it despawns the child
    /// too, and anything that child declared elsewhere in turn. When the
    /// batch despawns only where the child is placed (a teleport's target),
    /// the child goes back under its declared parent first and lives on.
    /// Returns the moves that rescue such children, to commit first.
    fn despawn_placed_with_declared_parents(
        &mut self,
        mutations: &mut MutationQueue,
    ) -> Option<MutationQueue> {
        if self.store.placed_assembled.is_empty() {
            return None;
        }
        let mut roots: HashSet<StableNodeId> = mutations
            .as_slice()
            .iter()
            .filter_map(|mutation| match mutation {
                crate::UiMutation::DespawnSubtree { root } => Some(*root),
                _ => None,
            })
            .collect();
        if roots.is_empty() {
            return None;
        }
        let under = |roots: &HashSet<StableNodeId>, id: StableNodeId| {
            std::iter::successors(Some(id), |id| self.world.parent_id(*id))
                .any(|ancestor| roots.contains(&ancestor))
        };
        loop {
            let found: Vec<_> = self
                .store
                .placed_assembled
                .iter()
                .copied()
                .filter(|&node| !under(&roots, node))
                .filter(|node| {
                    self.store
                        .assembled_parent
                        .get(node)
                        .is_some_and(|(declared, _)| under(&roots, *declared))
                })
                .collect();
            if found.is_empty() {
                break;
            }
            for node in found {
                roots.insert(node);
                mutations.despawn_subtree(node);
            }
        }
        let mut rescued: Vec<(StableNodeId, StableNodeId)> = self
            .store
            .placed_assembled
            .iter()
            .copied()
            .filter(|node| !roots.contains(node) && under(&roots, *node))
            .filter_map(|node| {
                let (declared, _) = self.store.assembled_parent.get(&node)?;
                (!under(&roots, *declared)).then_some((node, *declared))
            })
            .collect();
        if rescued.is_empty() {
            return None;
        }
        // Their placement's order, so siblings come back in the order shown.
        rescued.compact_sort_by_key(|(node, _)| {
            let parent = self.world.parent_id(*node);
            let at = parent
                .and_then(|parent| self.world.node(parent))
                .and_then(|parent| parent.children.iter().position(|child| child == node));
            (parent, at)
        });
        let mut first = MutationQueue::new();
        for (node, declared) in rescued {
            first.insert(declared, node, None);
            self.store.placed_assembled.remove(&node);
        }
        Some(first)
    }

    fn forget_subtree(&mut self, removed: &HashSet<StableNodeId>) {
        self.forget_drag_nodes(removed);
        self.remove_event_handlers_for(removed);
        self.component_lifecycle.forget_nodes(removed);
        for id in removed {
            self.component_lifecycle.wheel_scrolls.remove(id);
            self.stop_touch_fling(*id);
            self.component_lifecycle.loading.remove(id);
            self.store.views.remove(id);
        }
        self.store
            .pending_child_reprojects
            .retain(|id| !removed.contains(id));
        self.store
            .child_structure_owners
            .retain(|node, owner| !removed.contains(node) && !removed.contains(owner));
        self.lifecycle
            .pending_modal_syncs
            .retain(|id| !removed.contains(id));
        self.lifecycle
            .color_pick_requests
            .retain(|id| !removed.contains(id));
        // The tables below hold an entry per component or per keyed child.
        // Walked in full, they made removing one node cost the size of the
        // whole tree (2.4 ms among 100,000 buttons), and an assembly
        // dropping a hundred children paid that two hundred times.
        forget_nodes(&mut self.store.child_reproject_views, removed);
        forget_nodes(&mut self.store.slot_keys, removed);
        forget_nodes(&mut self.store.assembled_slots, removed);
        if self.store.placed_assembled.len() <= removed.len() {
            self.store
                .placed_assembled
                .retain(|id| !removed.contains(id));
        } else {
            for id in removed {
                self.store.placed_assembled.remove(id);
            }
        }
        self.forget_assembled(removed);
        #[cfg(test)]
        self.assert_forgotten(removed);
        self.forget_reactive(removed);
    }

    /// Drops the removed nodes from both directions of the keyed-child
    /// tables: a removed parent's table with its children's declarations,
    /// and a removed child's key from the table of a parent that stays.
    fn forget_assembled(&mut self, removed: &HashSet<StableNodeId>) {
        // As [`forget_nodes`] chooses: the walk when the tables are the
        // shorter side, which is every teardown of a tree that keys little.
        if self.store.assembled.len() + self.store.assembled_parent.len() <= removed.len() {
            self.store.assembled.retain(|parent, slots| {
                if removed.contains(parent) {
                    return false;
                }
                slots.retain(|_, child| !removed.contains(&child.id));
                true
            });
            self.store
                .assembled_parent
                .retain(|child, (parent, _)| !removed.contains(child) && !removed.contains(parent));
            return;
        }
        let mut thinned = crate::NodeSet::default();
        for id in removed {
            if let Some(slots) = self.store.assembled.remove(id) {
                for child in slots.values() {
                    if self
                        .store
                        .assembled_parent
                        .get(&child.id)
                        .is_some_and(|(declared, _)| declared == id)
                    {
                        self.store.assembled_parent.remove(&child.id);
                    }
                }
            }
            if let Some((declared, _)) = self.store.assembled_parent.remove(id)
                && !removed.contains(&declared)
            {
                thinned.insert(declared);
            }
        }
        // Once per parent, however many of its children went.
        for parent in thinned {
            if let Some(slots) = self.store.assembled.get_mut(&parent) {
                slots.retain(|_, child| !removed.contains(&child.id));
            }
        }
    }

    /// The walk over whole tables [`Self::forget_subtree`] used to do, as a
    /// check on the lookups that replaced it: nothing that walk would have
    /// dropped is still there. It makes every removal cost the tree again,
    /// so it runs in this crate's tests only.
    #[cfg(test)]
    fn assert_forgotten(&self, removed: &HashSet<StableNodeId>) {
        let gone = |id: &StableNodeId| removed.contains(id);
        assert!(
            !self.store.child_reproject_views.keys().any(gone),
            "a removed node is still registered for reprojection"
        );
        for table in self.component_lifecycle.side_tables.values() {
            assert!(
                !table.any_present(&gone),
                "a removed node leaked in a lifecycle side table"
            );
        }
        assert!(
            !self.store.placed_assembled.iter().any(gone)
                && !self.store.slot_keys.keys().any(gone)
                && !self.store.assembled_slots.keys().any(gone),
            "a removed node still holds a placement, slot key, or assembled slots"
        );
        assert!(
            self.store.assembled.iter().all(
                |(parent, slots)| !gone(parent) && !slots.values().any(|child| gone(&child.id))
            ),
            "a removed node is still a keyed parent or a keyed child"
        );
        assert!(
            self.store
                .assembled_parent
                .iter()
                .all(|(child, (parent, _))| !gone(child) && !gone(parent)),
            "a removed node still has, or is, a declared parent"
        );
    }

    /// What each `ToastStack` pushed to holds.
    pub(crate) fn toast_stacks(
        &self,
    ) -> &HashMap<StableNodeId, crate::toast_stack::StackState, crate::BuildIdHasher> {
        static EMPTY_TOAST_STACKS: std::sync::LazyLock<
            HashMap<StableNodeId, crate::toast_stack::StackState, crate::BuildIdHasher>,
        > = std::sync::LazyLock::new(HashMap::default);
        self.component_lifecycle
            .table::<ToastStackTable>()
            .map_or(&*EMPTY_TOAST_STACKS, |table| &table.0)
    }

    pub(crate) fn toast_stacks_mut(
        &mut self,
    ) -> &mut HashMap<StableNodeId, crate::toast_stack::StackState, crate::BuildIdHasher> {
        &mut self.component_lifecycle.table_mut::<ToastStackTable>().0
    }
}

pub trait UiExtension {
    fn name(&self) -> &'static str;
    fn install(&self, registrar: &mut ExtensionRegistrar) -> Result<(), FrameworkError>;
}

fn normalized_action_id(id: impl Into<ActionId>) -> Result<ActionId, FrameworkError> {
    id.into().normalized().ok_or(FrameworkError::InvalidAction)
}

fn insert_action(
    actions: &mut HashMap<ActionId, RegisteredAction>,
    id: impl Into<ActionId>,
    when: ContextPredicate,
    handler: impl FnMut(&mut AppContext) -> Result<(), FrameworkError> + Send + 'static,
) -> Result<(), FrameworkError> {
    let id = normalized_action_id(id)?;
    if actions.contains_key(&id) {
        return Err(FrameworkError::DuplicateAction(id));
    }
    actions.insert(
        id,
        RegisteredAction {
            when,
            handler: Box::new(handler),
        },
    );
    Ok(())
}

#[must_use = "tasks do nothing until a host executor runs them"]
pub struct Task<T> {
    future: Pin<Box<dyn Future<Output = T> + Send + 'static>>,
}

impl<T> Task<T> {
    pub fn new(future: impl Future<Output = T> + Send + 'static) -> Self {
        Self {
            future: Box::pin(future),
        }
    }

    pub fn ready(value: T) -> Self
    where
        T: Send + 'static,
    {
        Self::new(async move { value })
    }

    pub fn into_future(self) -> Pin<Box<dyn Future<Output = T> + Send + 'static>> {
        self.future
    }

    pub fn map<U: Send + 'static>(self, map: impl FnOnce(T) -> U + Send + 'static) -> Task<U>
    where
        T: Send + 'static,
    {
        Task::new(async move { map(self.future.await) })
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod retained_interaction_tests;

#[cfg(test)]
mod scroll_origin_tests;

#[cfg(test)]
mod scrollbar_tests;

#[cfg(test)]
mod color_scope_tests;

#[cfg(test)]
mod smooth_scroll_tests;

#[cfg(test)]
mod touch_scroll_tests;

/// Drops `removed`'s entries from a table keyed by node, from the shorter
/// side: the table is asked for each removed node, or walked when it holds
/// fewer entries than there are removed nodes. Removing one node from a
/// large tree and tearing a large tree down both cost what is removed.
fn forget_nodes<V>(
    table: &mut HashMap<StableNodeId, V, crate::BuildIdHasher>,
    removed: &HashSet<StableNodeId>,
) {
    if table.len() <= removed.len() {
        table.retain(|id, _| !removed.contains(id));
    } else {
        for id in removed {
            table.remove(id);
        }
    }
}

/// A view an event handler ran on during another view's update.
pub(super) struct TouchedObserver {
    pub(super) id: StableNodeId,
    pub(super) type_id: TypeId,
    /// The handler asked for the observer's assembler through
    /// [`ViewContext::reassemble`].
    pub(super) reassemble: bool,
}

/// A component an update changed, the view it replaces if the commit goes
/// through, and what the update queued.
struct StagedUpdate {
    staged: Box<dyn Any + Send>,
    previous: Box<dyn Any + Send>,
    mutations: MutationQueue,
    events: VecDeque<BoxedEvent>,
    program_messages: Vec<ProgramMessage>,
}

impl AppContext {
    pub(crate) fn assembled_slot<T: 'static>(&self, id: StableNodeId) -> Option<&T> {
        self.store.assembled_slots.get(&id)?.downcast_ref::<T>()
    }

    pub(crate) fn set_assembled_slot<T: Send + 'static>(&mut self, id: StableNodeId, slot: T) {
        self.store.assembled_slots.insert(id, Box::new(slot));
    }

    pub(crate) fn take_assembled_slot<T: 'static>(&mut self, id: StableNodeId) -> Option<T> {
        let boxed = self.store.assembled_slots.remove(&id)?;
        boxed.downcast::<T>().ok().map(|b| *b)
    }

    pub(crate) fn project_component<C: ComponentView>(
        &self,
        id: StableNodeId,
        component: &C,
        world: &UiWorld,
        mutations: &mut MutationQueue,
    ) {
        if let Some(slot_projector) = C::BEHAVIOR.slot_projector {
            slot_projector(self, id, component, world, mutations);
        } else {
            component.project(id, world, mutations);
        }
    }
}

/// Projects the staged component behind a type-erased view.
type ProjectStagedFn = fn(&AppContext, &dyn Any, StableNodeId, &UiWorld, &mut MutationQueue);

fn project_staged<C: ComponentView>(
    cx: &AppContext,
    staged: &dyn Any,
    id: StableNodeId,
    world: &UiWorld,
    mutations: &mut MutationQueue,
) {
    if let Some(staged) = staged.downcast_ref::<C>() {
        cx.project_component(id, staged, world, mutations);
    }
}

/// How [`AppContext::update_component`]'s implementation treats the result.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Projection {
    /// Skip everything when the update left the component unchanged.
    IfChanged,
    /// Project, commit, run lifecycle and the assembler regardless.
    Always,
    /// Project and commit regardless, nothing else: a view changed in place
    /// (by an observer handler, or by suspension) whose lifecycle and
    /// children follow only when asked for.
    ProjectOnly,
}

/// Updates a component of a type known only by `TypeId`: projects it per
/// `projection` and, with a payload, emits that event from it first.
///
/// One instantiation per component type serves every type-erased route —
/// reprojection, the per-node reproject hooks and the secondary-press,
/// hover, focus-within and file-drop emitters — so the
/// `update_component_inner` body is not copied once per route.
pub(crate) type UpdateErasedFn = fn(
    &mut AppContext,
    StableNodeId,
    Projection,
    Option<(TypeId, Box<dyn Any + Send>)>,
) -> Result<(), FrameworkError>;

#[inline(never)]
pub(crate) fn update_erased<C: ComponentView>(
    context: &mut AppContext,
    id: StableNodeId,
    projection: Projection,
    payload: Option<(TypeId, Box<dyn Any + Send>)>,
) -> Result<(), FrameworkError> {
    context.update_component_inner(
        Entity::<C>::from_stable_id(id),
        move |_, cx| {
            if let Some((type_id, event)) = payload {
                cx.emit_boxed(type_id, event);
            }
        },
        projection,
    )
}

/// Emits `event` from the node `id` through its type's [`update_erased`].
fn emit_erased<E: Send + 'static>(
    context: &mut AppContext,
    update: UpdateErasedFn,
    id: StableNodeId,
    event: E,
) -> Result<(), FrameworkError> {
    update(
        context,
        id,
        Projection::IfChanged,
        Some((TypeId::of::<E>(), Box::new(event))),
    )
}

/// [`AppContext::reproject_component`] for the per-node reproject hooks.
fn reproject_typed<C: ComponentView>(
    context: &mut AppContext,
    id: StableNodeId,
) -> Result<(), FrameworkError> {
    update_erased::<C>(context, id, Projection::Always, None)
}

/// Menu surfaces: their open motion is only started for a mounted node.
pub(super) fn is_menu_surface(type_id: TypeId) -> bool {
    [
        TypeId::of::<crate::Popover>(),
        TypeId::of::<crate::ActionMenu>(),
        TypeId::of::<crate::AnchoredActionMenu>(),
        TypeId::of::<crate::ContextMenu>(),
    ]
    .contains(&type_id)
}

/// Types whose projection only starts timelines or surface motion for a
/// mounted node, so a remount has to project them again.
pub(super) fn reprojects_on_mount(type_id: TypeId) -> bool {
    type_id == TypeId::of::<TextArea>()
        || type_id == TypeId::of::<crate::Progress>()
        || is_menu_surface(type_id)
}

/// A lines-per-notch pair scrolling can use: finite and not negative.
fn valid_wheel_scroll_lines(lines: [f32; 2]) -> bool {
    lines.iter().all(|line| line.is_finite() && *line >= 0.0)
}
