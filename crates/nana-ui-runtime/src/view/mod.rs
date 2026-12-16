//! Declarative views over the retained tree; see `docs/reference/reactive-view.md`.
//!
//! A view is an expression built once. Its dynamic parts are signals or
//! closures, and each binding updates exactly the node field it names:
//!
//! ```ignore
//! fn counter() -> impl IntoView {
//!     let count = signal(0u64);
//!     column().gap(12.0).children((
//!         text!("计数 {count}"),
//!         button("加一").on_activate(move || count.update(|c| *c += 1)),
//!     ))
//! }
//! cx.mount_view(parent, counter)?;
//! ```
//!
//! Nothing re-renders and nothing diffs. A write queues the effects that
//! read the signal; the owning [`crate::AppContext`] flushes them after
//! input and before a frame, merging every changed node into one commit.

#[doc(hidden)]
pub mod __component {
    pub use super::component::{Set, Unset};
}
pub mod capsule_bar;
mod component;
mod composites;
mod controls;
pub mod disclosure;
pub mod drag_overlay;
mod each_virtual;
mod error;
pub mod floating_pane;
pub mod hold_pad;
mod hot;
mod inline;
pub mod inline_edit;
mod labelled;
pub mod miller_pane;
pub use inline::{Inline, InlineContentTarget, InlinePieces, inline, inline_pieces};
mod marks;
mod node;
mod panes;
mod prop;
pub(crate) mod reactive;
mod relations;
mod resource;
pub mod reveal;
pub mod scroll_context;
pub mod search_input;
mod selection;
mod settings;
mod shell;
mod sidebar;
mod store;
mod structural;
mod style;
mod task;
mod teleport;
mod theme;
pub mod tooltip_glyph;
#[cfg(feature = "reactive-trace")]
pub(crate) mod trace;
mod transition;
pub use theme::theme_signal;

pub use crate::VirtualAlignment;
pub use crate::host_surface::host_surface;
pub use capsule_bar::{
    CapsuleBar, CapsuleColor, CapsuleItem, CapsuleOrientation, ExpandingTabBar, WorkbenchSlots,
    capsule_bar, expanding_tab_bar, next_capsule_selection, workbench_slots,
};
#[doc(hidden)]
pub use controls::__arg;
pub use controls::{
    Px, StyledComponent, action_menu, action_menu_item, avatar, button, checkbox, chip,
    color_field, column, curve, divider, empty_state, fields, icon, icon_button, labeled_value,
    list_item, locale_resolver, localized, localized_arc, localized_opt, localized_string,
    number_input, popover, progress, range_span, row, scrub_field, select, size_field, slider,
    spinner, status_badge, status_dot, switch, t, tabs, text, text_area, text_input, texture,
    theme_scope, thumbnail, tree_view,
};
pub(crate) use controls::{edit_control, inspect_control};
pub use disclosure::{
    Collapse, DisclosureHeaderButton, DisclosureToggle, InlineExpansion, collapse,
    disclosure_toggle, inline_expansion,
};
pub use drag_overlay::{DragOverlayView, drag_overlay, drag_overlay_view};
pub use each_virtual::{
    EachVirtual, VirtualItem, VirtualListRef, VirtualSelectionRequest, each_virtual,
    virtual_list_ref,
};
pub use error::{ErrorBoundary, error_boundary, report_error};
pub use floating_pane::{
    DEFAULT_SNAP_GAP, DEFAULT_SNAP_THRESHOLD, EnvelopeInsets, FloatingPane,
    FloatingPaneGeometryMemory, FloatingPaneRect, FloatingPaneStack, FloatingResizeHandles,
    ResizeCorner, ResizeEdges, ResizeHandleInsets, SnapAxis, SnapGuide, SnapGuidesOverlay,
    SnapKind, SnapResult, clamp_rect_with_envelope, floating_pane, floating_resize_handles,
    resize_anchored_to_nearest_edge, snap_dragged_rect, snap_guides_overlay, snap_resized_rect,
};
pub use hold_pad::{HoldPad, PressChange, hold_pad};
#[doc(hidden)]
pub use hot::{__hot_register, __hot_text};
pub use hot::{
    HotReloadError, HotSheetAxis, HotSheetQuery, HotStylePatch, HotStyleRule, HotStyleSheet,
    apply_hot_literals, apply_hot_styles,
};
pub use inline_edit::{
    EditableText, InlineEdit, InlineEditAction, InlineEditField, editable_text, inline_edit,
    inline_edit_field, resolve_inline_edit,
};
pub use marks::{
    COMPACT_TARGET, CONTENT_INSET, Callout, GroupBlock, GroupRow, HeadingRow, HeadingTools,
    KeycapPainter, RaisedSurfacePainter, ScrollFootFade, SettingsGroupView, callout, chord,
    chord_joiner, chord_with, content_inset, content_line, expansion_body, footer_bar, group_block,
    group_row, group_row_on_line, heading_hang, heading_overhang, heading_row, heading_tools, kbd,
    kbd_glyph, keycap_face, keycap_label, line_hang, scroll_foot_fade, settings_group, tag,
    tag_frame, tone_role,
};
pub use miller_pane::{BreakpointHysteresis, MillerPane, miller_pane};
pub use nana_ui_core::MediaEnv;
#[doc(hidden)]
pub use node::ViewSource;
pub use node::{
    AnyView, Children, Detached, El, EntityRef, IntoView, Keyed, Mount, NodeBindingInfo,
    NodeBindings, NodeRef, Refs, SourceLocation, ViewBuilder, WithRefs, detached, entity_ref,
    keyed, node_ref, widget, with_refs,
};
pub use node::{
    AppliedInspection, DynamicInspection, InspectedField, Inspection, LayoutCause,
    LayoutNodeInspection,
};
pub(crate) use node::{
    FragmentBinding, NodePatch, SharedElementCompleteFn, SlotItem, StructuralBinding, ViewParts,
    ViewState,
};
#[doc(hidden)]
pub use prop::Fixed;
pub use prop::{
    FieldWrite, InteractiveIdle, IntoProp, NonEmpty, NonEmptyString, PropSource, WhileIdle,
    Writable,
};
#[doc(hidden)]
pub use reactive::{__checked, Dep};
pub use reactive::{
    Computed, Const, Effect, ReactiveStats, Readable, Signal, computed, constant, focus_first_in,
    on_cleanup, on_mount, provide, reactive_stats, signal, untrack, use_context, watch_effect,
};
pub use resource::{Resource, Suspense, resource, suspense};
pub use reveal::{RevealState, reveal_within};
pub use scroll_context::{
    NearestScrollContext, ScrollContextScope, nearest_scroll_context, provide_scroll_context,
    scroll_context,
};
pub use search_input::{SearchInput, search_input};
pub use selection::{segmented, segmented_option};
pub use settings::settings_row;
#[doc(hidden)]
pub use store::{
    __ReconcileCompare, __ReconcileProbe, __enum_same_variant, __reconcile_with, __variant_is,
    Paths, StoreKey,
};
pub use store::{
    Item, KeyedList, ListChanges, Store, StoreList, StorePath, Subfield, Variant, reconcile_keyed,
    set_if_changed, store, store_with_history,
};
pub use structural::{Dynamic, Each, EachExt, EachIn, When, WhenExt, dynamic, each, when};
#[doc(hidden)]
pub use style::{
    __patch, ComposedLayout, MAX_CONDITIONAL_CLASSES, PSEUDO_ACTIVE, PSEUDO_BIT_SHIFT,
    PSEUDO_FOCUS, PSEUDO_FOCUS_VISIBLE, PSEUDO_HOVER, PSEUDO_SELECTED, SheetAnimation,
    SheetMediaQuery, SheetQuery, SheetRule, SheetTransition,
};
pub use style::{
    Class, InlineStyle, InteractiveStateHandle, Sheet, StylePatch, StyleSite, interactive_state,
    media_env_signal,
};
pub(crate) use style::{InteractiveStyleBinding, MotionBinding};
pub use task::{
    Task, has_woken_tasks, poll_tasks, set_task_wake, spawn_blocking, spawn_local, task_count,
};
pub use teleport::{Teleport, teleport};
pub use tooltip_glyph::{TooltipGlyph, help_glyph, tooltip_glyph};
#[cfg(feature = "reactive-trace")]
pub use trace::{Cause, WhyUpdated};
#[doc(hidden)]
pub use transition::{CompiledKeyframe, CompiledMotionValue, KeyframeAnimation};
pub use transition::{Implicit, Presence, Transition};

/// Text with `format!` interpolation that re-evaluates when a signal it
/// names changes: `text!("{count} items")`.
#[macro_export]
macro_rules! text {
    ($($arg:tt)*) => {
        $crate::view::text(move || ::std::format!($($arg)*))
    };
}

#[cfg(feature = "view-macro")]
pub use crate::css;
pub use crate::text;

#[cfg(feature = "view-macro")]
#[doc(hidden)]
pub use nana_ui_view_macros::view as __view;

/// One CSS declaration block compiled at build time, for [`El::css`]
/// (feature `view-macro`): `.css(css! { padding: 12px; opacity: 0.8 })`.
/// A value Rust cannot tokenize goes in double quotes: `font-size: "1.5em"`.
#[cfg(feature = "view-macro")]
#[macro_export]
macro_rules! css {
    ($($declarations:tt)*) => {
        $crate::view::__css!(crate = $crate; $($declarations)*)
    };
}

#[cfg(feature = "view-macro")]
#[doc(hidden)]
pub use nana_ui_view_macros::css as __css;

/// A stylesheet written as CSS, compiled at build time into a module with
/// one [`Class`] per class (feature `view-macro`):
///
/// ```ignore
/// stylesheet! {
///     mod styles;
///     .card { padding: 12px; transition: opacity 150ms; }
///     .card.done { opacity: 0.5; }
/// }
/// widget(card).class(styles::card).class_when(styles::done, done)
/// ```
///
/// The same CSS, rules and checks as a `view!` template's `<style>`.
#[cfg(feature = "view-macro")]
#[macro_export]
macro_rules! stylesheet {
    ($($sheet:tt)*) => {
        $crate::view::__stylesheet!(crate = $crate; $($sheet)*);
    };
}

#[cfg(feature = "view-macro")]
#[doc(hidden)]
pub use nana_ui_view_macros::stylesheet as __stylesheet;

#[cfg(feature = "view-macro")]
pub use crate::stylesheet;

/// `#[derive(Store)]` (feature `view-macro`): field accessors for a struct
/// or an enum kept in a [`Store`], generic or not, as a `<Name>StoreFields`
/// trait; an enum's fields are guarded [`Variant`] paths.
#[cfg(feature = "view-macro")]
pub use nana_ui_view_macros::Store;

/// `#[component]` (feature `view-macro`) on a function a template calls by
/// tag: `<SwitchRow label="…" on={…}/>` then passes each attribute to the
/// parameter of that name, in any order, and may leave out a parameter
/// marked `#[prop(default)]` or `#[prop(default = expression)]`. The
/// function itself does not change; Rust still calls it with every argument
/// in order. See `docs/reference/reactive-view.md`.
#[cfg(feature = "view-macro")]
pub use nana_ui_view_macros::component;

/// A Vue-shaped template over this module (feature `view-macro`):
///
/// ```ignore
/// view! {
///     <Column gap=12>
///         <Text>"计数 {count}"</Text>
///         <Button @activate={count.update(|c| *c += 1)}>"加一"</Button>
///         <Text v-if={loading}>"加载中"</Text>
///         <Text v-else>"完成"</Text>
///         <Slider min=0 max=1 step=0.05 v-model={volume} />
///         <TodoRow v-for={t in todos} key={t.id} todo={t} />
///     </Column>
/// }
/// ```
///
/// It expands to the function calls it names and adds nothing at run time:
/// a literal is a constant, `{path}` is passed as is (a signal or a value),
/// any other `{expression}` becomes `move || expression`. Unknown tags call
/// the snake-cased [`component`] function, passing each attribute to the
/// parameter of its name and the children as `children`. See
/// `docs/reference/reactive-view.md`.
#[cfg(feature = "view-macro")]
#[macro_export]
macro_rules! view {
    ($($template:tt)*) => {
        $crate::view::__view!(crate = $crate; $($template)*)
    };
}

#[cfg(test)]
mod tests;
