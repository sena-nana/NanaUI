//! Framework-internal surface for workspace sibling crates
//! (`nana-ui-code-editor`, `nana-ui-widgets`, `nana-ui-shell`).
//!
//! Hidden from generated documentation; never part of the consumer API.
//! Importantly, this module exposes typed `AppContext` and `UiWorld` helpers
//! and **must never** expose `AppContext::world_mut()`.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use nana_ui_core::{
    CompiledTheme, ControlSize, DropAccepts, GlyphPresentation, PaddingSpec, StyleModelRef,
    ThemeMetrics,
};

pub use crate::components::TextSnippetSession;
use crate::editor_overlay::{TextFoldViewState, TextHoverViewState};
#[cfg(feature = "test-support")]
pub use crate::framework::input::test_input;
#[cfg(feature = "test-support")]
pub use crate::layout_engine::measure_trace;
#[cfg(feature = "test-support")]
pub use crate::world::cold_match::assert_matches_cold;
#[cfg(feature = "test-support")]
pub use crate::world::product_frame::{FrameStats, bundled_face_shaper, product_frame};
use crate::{
    AnimationId, AppContext, CommitReport, ComponentView, ComputedStyle, ContentParts, DocumentId,
    Entity, FrameworkError, InlineContent, LayoutBox, LayoutFrontierSeed, LayoutViewport,
    MutationQueue, NanaTextEngineShaper, NodePainter, NodeStyle, PaintRecording, RichEditorMarks,
    ScrollOffset, StableNodeId, TextAtomSpan, TextCodeFold, TextCompletion, TextEditOrigin,
    TextHover, TextInputGeometry, TextInputState, TextSelection, TextShapeConstraints,
    TextSignatureHelp, TextValue, UiWorld, View, WidgetVisual, WidgetVisualHandle,
};

pub mod theme_intent {
    pub use crate::theme_intent::*;
}

pub mod editor_commands {
    pub use crate::editor_commands::*;
}

pub mod editor_overlay {
    pub use crate::editor_overlay::{
        CodeEditorOverlayState, EditorExtensionSlot, TextCompletionViewState, TextEditorOverlay,
        TextFoldViewState, TextHoverViewState,
    };
}

pub mod table_interaction {
    pub use crate::table_interaction::*;
}

pub mod submenu_aim {
    pub use crate::submenu_aim::{AIM_GRACE, SubmenuAim};
}

pub mod popover {
    pub use crate::popover::{
        ACTION_MENU_WIDTH, AnchorOverflow, MENU_MIN_WIDTH, MenuSurfaceGeometry, MenuSurfaceVisual,
        POPOVER_WIDTH, TREE_DEPTH_STEP, TRIGGER_ICON_SIZE, TriggerTool, apply_menu_surface_recipe,
        hanging_surface, menu_surface_geometry, menu_surface_style, menu_surface_style_in,
        overlay_surface_from_items, project_anchored_menu, project_menu_surface,
        resolve_anchored_surface, resolve_corner_surface, resolve_popover_origin,
        trigger_button_style, trigger_content_style, trigger_icon_button_style,
    };
}

pub mod overlay_surfaces {
    pub use crate::overlay_surfaces::*;
}
pub use crate::overlay_surfaces::{origin, positive};

pub mod widget_visual {
    pub use crate::widget_visual::*;
}

pub mod text_width {
    pub use crate::text_width::*;
}

pub mod text_engine_shaper {
    pub use crate::text_engine_shaper::*;
}

pub mod view_components {
    pub use crate::view_components::{
        ComponentView, compact_icon_style, format_range_value, project_common,
        text_area_footer_extent, tool_box, with_unit,
    };
}

pub mod hooks {
    pub use crate::framework::hooks::*;
}

pub mod lifecycle_hooks {
    pub use crate::framework::lifecycle_hooks::*;
}

pub mod layout_engine {
    pub use crate::layout_engine::Size;
    pub mod parts {
        pub use crate::layout_engine::parts::{
            ContentParts, FlexPart, LeadingParts, NO_CONTENT_PARTS, content_parts, flex_parts,
            part_bounds,
        };
    }
}

pub mod view {
    pub mod node {
        pub use crate::view::node::{
            AnyView, IntoView, NodeRef, SlotItem, StructuralBinding, UNBUILT, ViewBuilder,
            ViewParts, ViewState, widget,
        };
    }
    pub mod reactive {
        pub use crate::view::reactive::{
            Computed, EffectKey, EffectTarget, FragmentId, Readable, ScopeKey, Signal,
            create_effect, create_scope, current_scope, dispose_scope, run_tracked, untrack,
            with_scope,
        };
    }
    pub mod structural {
        pub use crate::view::structural::{Built, build_scoped, build_under, container};
    }
    pub mod style {
        pub use crate::__nana_container_styles as container_styles;
        pub use crate::view::style::ContainerStyle;
    }
}

pub mod text_editing {
    pub use crate::text_editing::*;
}

pub use crate::animation::component_timer;
pub use crate::component_registry::ComponentRegistry;
pub use crate::custom_paint::{EmPaintTextHost, record};
pub use crate::framework::{
    ActiveDrag, ActiveDragOps, AssemblyKey, AssemblyScope, COMPONENT_FRAME_INTERVAL, CodeEditorOps,
    CustomInputSurfaceOps, CustomTextInputKey, DespawnTable, Editable, EditableText, EditorEdit,
    FocusedTextEditor, NodePairTable, NodeSideBTree, NodeSideMap, OverlayActivity,
    PointerNodeTable, PreCapturePointerHook, RichEditorOps, TextEditAction, TextEditorKind,
    TextPointerClick, TextSelectionDrag, ToastTimer, UiBuilder, overlay_origin,
};
pub use crate::framework::{DRAG_SLOP, logical_rect, surrounding_window};
pub use crate::motion_api::user_animation_id;
pub use crate::mutation::{BatchCapabilities, TextEditorOverlayCmd, UiMutation};
pub use crate::query::query_matches;
pub use crate::schedule::DirtyMask;
pub use crate::store::NodeStore;
pub use crate::text_editing::{CursorEdit, apply_cursor_edits, apply_replacement};
pub use crate::view::controls::{FieldText, edit_control, inspect_control};
pub use crate::world::inline_content::project_control_content;
pub use crate::world::{
    BlockExtentReads, EditorFrame, PROGRESS_GIRTH, REORDER_PREVIEW_Z_INDEX, ReorderMotionDrag,
    TextDisplaySpan, TextDisplaySpanKind, TextDisplayView, VirtualRowCounts, normalize_text_inlays,
    range_value_thumb_height, same_box,
};
pub use crate::wrap_step::{WrapStep, wrap_step};

#[inline]
pub fn overlay_connector_box(trigger: LayoutBox, surface: LayoutBox) -> Option<LayoutBox> {
    crate::world::overlay_connector_box(trigger, surface)
}

pub fn reconcile_child_order(
    parent: StableNodeId,
    ordered: &[StableNodeId],
    world: &UiWorld,
    queue: &mut MutationQueue,
) -> bool {
    crate::framework::reconcile_child_order(parent, ordered, world, queue)
}

// ---------------------------------------------------------------------------
// Typed AppContext helpers (no AppContext::world_mut())
// ---------------------------------------------------------------------------

#[inline]
pub fn cx_world(cx: &AppContext) -> &UiWorld {
    cx.world()
}

#[inline]
pub fn cx_commit_mutations(
    cx: &mut AppContext,
    queue: MutationQueue,
) -> Result<CommitReport, FrameworkError> {
    cx.commit_mutations(queue)
}

#[inline]
pub fn cx_emit_from<V: ComponentView, E: Send + 'static>(
    cx: &mut AppContext,
    entity: Entity<V>,
    event: E,
) -> Result<(), FrameworkError> {
    cx.update_component(entity, |_, vcx| vcx.emit(event))
}

#[inline]
pub fn cx_install_view<C: ComponentView>(cx: &mut AppContext, id: StableNodeId, view: C) {
    cx.install_view(id, view);
}

#[inline]
pub fn cx_view_is<C: 'static>(cx: &AppContext, node: StableNodeId) -> bool {
    cx.view_is::<C>(node)
}

#[inline]
pub fn cx_capabilities(cx: &AppContext) -> &crate::framework::CapabilityRegistry {
    &cx.capabilities
}

#[inline]
pub fn cx_capabilities_mut(cx: &mut AppContext) -> &mut crate::framework::CapabilityRegistry {
    &mut cx.capabilities
}

#[inline]
pub fn cx_begin_active_drag(
    cx: &mut AppContext,
    document: DocumentId,
    pointer_id: u64,
    node: StableNodeId,
    ops: &'static ActiveDragOps,
) {
    cx.begin_active_drag(document, pointer_id, node, ops);
}

#[inline]
pub fn cx_clear_active_drag(
    cx: &mut AppContext,
    document: DocumentId,
    pointer_id: u64,
    node: StableNodeId,
) {
    cx.clear_active_drag(document, pointer_id, node);
}

/// Runs `send`, in which a drag of a value sends its events
/// ([`AppContext::on_value_drag`]).
#[inline]
pub fn cx_value_drag<R>(cx: &mut AppContext, send: impl FnOnce(&mut AppContext) -> R) -> R {
    cx.note_value_drag(crate::ValueDrag::Sends);
    let sent = send(cx);
    cx.note_value_drag(crate::ValueDrag::Sent);
    sent
}

/// The drag of a value that ended left the value it began with
/// ([`AppContext::on_value_drag`]).
#[inline]
pub fn cx_value_drag_ends_unchanged(cx: &mut AppContext) {
    cx.note_value_drag(crate::ValueDrag::EndsUnchanged);
}

#[inline]
pub fn cx_assembled_slot<T: 'static>(cx: &AppContext, id: StableNodeId) -> Option<&T> {
    cx.assembled_slot::<T>(id)
}

#[inline]
pub fn cx_set_assembled_slot<T: Send + 'static>(cx: &mut AppContext, id: StableNodeId, slot: T) {
    cx.set_assembled_slot(id, slot);
}

#[inline]
pub fn cx_take_assembled_slot<T: 'static>(cx: &mut AppContext, id: StableNodeId) -> Option<T> {
    cx.take_assembled_slot::<T>(id)
}

#[inline]
pub fn cx_side_table<T: DespawnTable + 'static>(cx: &AppContext) -> Option<&T> {
    cx.side_table::<T>()
}

#[inline]
pub fn cx_side_table_mut<T: DespawnTable + Default + 'static>(cx: &mut AppContext) -> &mut T {
    cx.side_table_mut::<T>()
}

#[inline]
pub fn cx_scroll_node_by(
    cx: &mut AppContext,
    id: StableNodeId,
    delta: ScrollOffset,
) -> Result<bool, FrameworkError> {
    cx.scroll_node_by(id, delta)
}

#[inline]
pub fn cx_reveal_focused_target(
    cx: &mut AppContext,
    target: StableNodeId,
) -> Result<(), FrameworkError> {
    cx.reveal_focused_target(target)
}

#[inline]
pub fn cx_stop_scroll_motion(cx: &mut AppContext, id: StableNodeId) {
    cx.stop_scroll_motion(id);
}

#[inline]
pub fn cx_build<R>(
    cx: &mut AppContext,
    document: DocumentId,
    build: impl FnOnce(&mut UiBuilder<'_>) -> R,
) -> Result<R, FrameworkError> {
    cx.build(document, build)
}

#[inline]
pub fn cx_build_detached<R>(
    cx: &mut AppContext,
    document: DocumentId,
    build: impl FnOnce(&mut UiBuilder<'_>) -> R,
) -> Result<R, FrameworkError> {
    cx.build_detached(document, build)
}

#[inline]
pub fn cx_world_mark(cx: &mut AppContext, id: StableNodeId, bits: u16) -> bool {
    cx.world_mark(id, bits)
}

#[inline]
pub fn cx_world_nodes_mut<R>(cx: &mut AppContext, f: impl FnOnce(&mut NodeStore) -> R) -> R {
    cx.world_nodes_mut(f)
}

#[inline]
pub fn cx_world_note_virtual_list(cx: &mut AppContext, list: StableNodeId) {
    cx.world_note_virtual_list(list);
}

#[inline]
pub fn cx_world_note_virtual_rows(cx: &mut AppContext, rows: VirtualRowCounts) {
    cx.world_note_virtual_rows(rows);
}

#[inline]
pub fn cx_world_sync_reorder_preview_motion(
    cx: &mut AppContext,
    id: StableNodeId,
    had_preview: bool,
    make_drag: impl FnOnce(Option<LayoutBox>, &[LayoutBox]) -> Option<ReorderMotionDrag>,
) {
    cx.world_sync_reorder_preview_motion(id, had_preview, make_drag);
}

#[inline]
pub fn cx_world_take_layout_frontier_seeds(
    cx: &mut AppContext,
    document: DocumentId,
) -> Vec<LayoutFrontierSeed> {
    cx.world_take_layout_frontier_seeds(document)
}

// ---------------------------------------------------------------------------
// Typed UiWorld query/mutation helpers
// ---------------------------------------------------------------------------

#[inline]
pub fn world_nodes(world: &UiWorld) -> &NodeStore {
    world.nodes()
}

#[inline]
pub fn world_nodes_mut(world: &mut UiWorld) -> &mut NodeStore {
    world.nodes_mut()
}

#[inline]
pub fn world_mark(world: &mut UiWorld, id: StableNodeId, bits: u16) -> bool {
    world.mark(id, bits)
}

#[inline]
pub fn world_nodes_of_component<'a>(
    world: &'a UiWorld,
    document: DocumentId,
    component: &str,
) -> impl Iterator<Item = StableNodeId> + 'a {
    world.nodes_of_component(document, component)
}

#[inline]
pub fn world_pointer_capture(
    world: &UiWorld,
    document: DocumentId,
    pointer_id: u64,
) -> Option<StableNodeId> {
    world.pointer_capture(document, pointer_id)
}

#[inline]
pub fn world_pointer_layout_position(
    world: &UiWorld,
    node: StableNodeId,
    x: f32,
    y: f32,
) -> Option<(f32, f32)> {
    world.pointer_layout_position(node, x, y)
}

#[inline]
pub fn world_component_content_box(world: &UiWorld, id: StableNodeId) -> Option<LayoutBox> {
    world.component_content_box(id)
}

#[inline]
pub fn world_component_layout_box(world: &UiWorld, id: StableNodeId) -> Option<LayoutBox> {
    world.component_layout_box(id)
}

/// The width a node arranges itself by: the one it would have beside a
/// scrollbar, also while none shows. Read it in place of the layout box's
/// width wherever the choice changes the node's height.
#[inline]
pub fn world_settled_width(world: &UiWorld, id: StableNodeId) -> Option<f32> {
    world.settled_width(id)
}

/// [`world_settled_width`] from a node's own `post_layout`.
#[inline]
pub fn cx_settle_width(cx: &mut AppContext, id: StableNodeId) -> Option<f32> {
    cx.settle_width(id)
}

#[inline]
pub fn world_canonical_layout_box(world: &UiWorld, id: StableNodeId) -> Option<LayoutBox> {
    world.canonical_layout_box(id)
}

#[inline]
pub fn world_component_content_parts(world: &UiWorld, id: StableNodeId) -> ContentParts {
    world.component_content_parts(id)
}

#[inline]
pub fn world_node_theme(world: &UiWorld, id: StableNodeId) -> &CompiledTheme {
    world.node_theme(id)
}

#[inline]
pub fn world_theme_metrics(world: &UiWorld) -> ThemeMetrics {
    world.theme_metrics()
}

#[inline]
pub fn world_node_style(world: &UiWorld, id: StableNodeId) -> Option<&NodeStyle> {
    world.node_style(id)
}

#[inline]
pub fn world_node_style_model(world: &UiWorld, id: StableNodeId) -> StyleModelRef {
    world.node_style_model(id)
}

#[inline]
pub fn world_computed_style(world: &UiWorld, id: StableNodeId) -> Option<&ComputedStyle> {
    world.computed_style(id)
}

#[inline]
pub fn world_resolved_border_edges(world: &UiWorld, id: StableNodeId) -> PaddingSpec {
    world.resolved_border_edges(id)
}

#[inline]
pub fn world_chrome_text_measure<'a>(
    world: &'a UiWorld,
    id: StableNodeId,
) -> crate::text_width::ChromeTextMeasure<'a> {
    world.chrome_text_measure(id)
}

#[inline]
pub fn world_text_layout(
    world: &UiWorld,
    id: StableNodeId,
) -> Option<(nana_text::TextLayoutId, &Arc<nana_text::TextLayout>)> {
    world.text_layout(id)
}

#[inline]
pub fn world_text_display_view(world: &UiWorld, id: StableNodeId) -> Option<TextDisplayView> {
    world.text_display_view(id)
}

#[inline]
pub fn world_text_input_shape_context(
    world: &UiWorld,
    id: StableNodeId,
) -> Option<(ComputedStyle, TextShapeConstraints)> {
    world.text_input_shape_context(id)
}

#[inline]
pub fn world_text_completion_hit(
    world: &UiWorld,
    id: StableNodeId,
    x: f32,
    y: f32,
) -> Option<usize> {
    world.text_completion_hit(id, x, y)
}

#[inline]
pub fn world_text_completion_panel_hit(world: &UiWorld, id: StableNodeId, x: f32, y: f32) -> bool {
    world.text_completion_panel_hit(id, x, y)
}

#[inline]
pub fn world_text_hover_panel_at(
    world: &UiWorld,
    document: DocumentId,
    x: f32,
    y: f32,
) -> Option<StableNodeId> {
    world.text_hover_panel_at(document, x, y)
}

#[inline]
pub fn world_text_minimap_scroll_target(
    world: &UiWorld,
    id: StableNodeId,
    x: f32,
    y: f32,
) -> Option<ScrollOffset> {
    world.text_minimap_scroll_target(id, x, y)
}

#[inline]
pub fn world_text_hover_view(world: &UiWorld, id: StableNodeId) -> Option<TextHoverViewState> {
    world.text_hover_view(id)
}

#[inline]
pub fn world_text_completion_items(
    world: &UiWorld,
    id: StableNodeId,
) -> Option<&Arc<[TextCompletion]>> {
    world.text_completion_items(id)
}

#[inline]
pub fn world_text_completion_view(
    world: &UiWorld,
    id: StableNodeId,
) -> Option<editor_overlay::TextCompletionViewState> {
    world.text_completion_view(id)
}

#[inline]
pub fn world_text_fold_view_state(world: &UiWorld, id: StableNodeId) -> Option<TextFoldViewState> {
    world.text_fold_view_state(id)
}

#[inline]
pub fn world_text_signature_help(world: &UiWorld, id: StableNodeId) -> Option<&TextSignatureHelp> {
    world.text_signature_help(id)
}

#[inline]
pub fn world_text_snippet_session(world: &UiWorld, id: StableNodeId) -> Option<TextSnippetSession> {
    world.text_snippet_session(id)
}

#[inline]
pub fn world_text_input_geometry(world: &UiWorld, id: StableNodeId) -> Option<TextInputGeometry> {
    world.text_input_geometry(id)
}

#[inline]
pub fn world_rich_editor_marks(world: &UiWorld, id: StableNodeId) -> Option<&RichEditorMarks> {
    world.rich_editor_marks(id)
}

#[inline]
pub fn world_toast_title_wrap(world: &UiWorld, id: StableNodeId) -> f32 {
    world.toast_title_wrap(id)
}

#[inline]
pub fn world_range_gap_for(world: &UiWorld, id: StableNodeId, size: ControlSize) -> f32 {
    world.range_gap_for(id, size)
}

#[inline]
pub fn world_note_virtual_list(world: &mut UiWorld, list: StableNodeId) {
    world.note_virtual_list(list);
}

#[inline]
pub fn world_note_virtual_rows(world: &mut UiWorld, rows: VirtualRowCounts) {
    world.note_virtual_rows(rows);
}

#[inline]
pub fn world_sync_reorder_preview_motion(
    world: &mut UiWorld,
    id: StableNodeId,
    had_preview: bool,
    make_drag: impl FnOnce(Option<LayoutBox>, &[LayoutBox]) -> Option<ReorderMotionDrag>,
) {
    world.sync_reorder_preview_motion(id, had_preview, make_drag);
}

#[inline]
pub fn world_intersect_layout_boxes(left: LayoutBox, right: LayoutBox) -> Option<LayoutBox> {
    crate::world::intersect_layout_boxes(left, right)
}

#[inline]
pub fn world_project_input_bounds(
    world: &UiWorld,
    id: StableNodeId,
    bounds: LayoutBox,
) -> Option<LayoutBox> {
    world.project_input_bounds(id, bounds)
}

#[inline]
pub fn world_scroll_request(world: &UiWorld, id: StableNodeId) -> Option<ScrollOffset> {
    world.scroll_request(id)
}

#[inline]
pub fn world_is_mounted(world: &UiWorld, id: StableNodeId) -> bool {
    world.is_mounted(id)
}

#[inline]
pub fn world_is_overlay_reachable(world: &UiWorld, id: StableNodeId) -> bool {
    world.is_overlay_reachable(id)
}

#[inline]
pub fn world_document_of(world: &UiWorld, id: StableNodeId) -> Option<DocumentId> {
    world.document_of(id)
}

#[inline]
pub fn world_document_viewport(world: &UiWorld, document: DocumentId) -> Option<LayoutViewport> {
    world.document_viewport(document)
}

#[inline]
pub fn world_framework_strings(world: &UiWorld) -> &nana_ui_core::FrameworkStrings {
    world.framework_strings()
}

#[inline]
pub fn world_right_to_left(world: &UiWorld, id: StableNodeId) -> bool {
    world.right_to_left(id)
}

#[inline]
pub fn world_widget_visual_ref(world: &UiWorld, id: StableNodeId) -> Option<&WidgetVisualHandle> {
    world.widget_visual_ref(id)
}

#[inline]
pub fn world_widget_visual_as<V: WidgetVisual>(world: &UiWorld, id: StableNodeId) -> Option<&V> {
    world.widget_visual_as::<V>(id)
}

#[inline]
pub fn world_editor_frame(world: &UiWorld, id: StableNodeId) -> Option<EditorFrame> {
    world.editor_frame(id)
}

#[inline]
pub fn world_editor_frame_as(
    world: &UiWorld,
    id: StableNodeId,
    focused: bool,
) -> Option<EditorFrame> {
    world.editor_frame_as(id, focused)
}

#[inline]
pub fn world_code_presentation(
    world: &UiWorld,
    presenter: &str,
    language: &str,
    source: &str,
) -> Option<Arc<[crate::TextSpan]>> {
    world.code_presentation(presenter, language, source)
}

#[inline]
pub fn world_glyph_presentation(world: &UiWorld, id: StableNodeId) -> Option<&GlyphPresentation> {
    world.glyph_presentation(id)
}

#[inline]
pub fn world_clear_xy_pad_backdrop_paint(world: &UiWorld, id: StableNodeId) {
    world.clear_xy_pad_backdrop_paint(id);
}

#[inline]
pub fn world_xy_pad_backdrop_paint(
    world: &UiWorld,
    id: StableNodeId,
    painter: &NodePainter,
    plot_bounds: LayoutBox,
) -> Arc<PaintRecording> {
    world.xy_pad_backdrop_paint(id, painter, plot_bounds)
}

#[inline]
pub fn world_drop_target(world: &UiWorld, id: StableNodeId) -> Option<&DropAccepts> {
    world.drop_target(id)
}

#[inline]
pub fn world_take_layout_frontier_seeds(
    world: &mut UiWorld,
    document: DocumentId,
) -> Vec<LayoutFrontierSeed> {
    world.take_layout_frontier_seeds(document)
}

#[inline]
pub fn world_animation_timing_start(world: &UiWorld, id: AnimationId) -> Option<Duration> {
    world.animation_timing_start(id)
}

#[inline]
pub fn world_hit_test(
    world: &UiWorld,
    document: DocumentId,
    x: f32,
    y: f32,
) -> Option<StableNodeId> {
    world.hit_test(document, x, y)
}

#[inline]
pub fn world_text_diagnostic_hit(
    world: &UiWorld,
    id: StableNodeId,
    x: f32,
    y: f32,
) -> Option<TextHover> {
    world.text_diagnostic_hit(id, x, y)
}

#[inline]
pub fn world_diagnostic_hover_ids(world: &UiWorld) -> Vec<StableNodeId> {
    world.diagnostic_hover_ids()
}

#[inline]
pub fn world_text_fold_hit(
    world: &UiWorld,
    id: StableNodeId,
    x: f32,
    y: f32,
) -> Option<TextCodeFold> {
    world.text_fold_hit(id, x, y)
}

#[inline]
pub fn world_text_atom_close_hit(
    world: &UiWorld,
    id: StableNodeId,
    x: f32,
    y: f32,
) -> Option<Arc<str>> {
    world.text_atom_close_hit(id, x, y)
}

#[inline]
pub fn world_text_hover_doc(world: &UiWorld, id: StableNodeId) -> Option<&TextHover> {
    world.text_hover_doc(id)
}

#[inline]
pub fn world_text_input_is_secure(world: &UiWorld, id: StableNodeId) -> bool {
    world.text_input_is_secure(id)
}

#[inline]
pub fn world_text_input_page_extent(world: &UiWorld, id: StableNodeId) -> f32 {
    world.text_input_page_extent(id)
}

#[inline]
pub fn world_document_text_pointer_context(
    world: &UiWorld,
    id: StableNodeId,
) -> Option<(LayoutBox, ScrollOffset)> {
    world.document_text_pointer_context(id)
}

#[inline]
pub fn world_text(world: &UiWorld, id: StableNodeId) -> Option<&str> {
    world.text(id)
}

#[inline]
pub fn world_inline_content(world: &UiWorld, id: StableNodeId) -> Option<InlineContent> {
    world.inline_content(id)
}

// ---------------------------------------------------------------------------
// Additional typed AppContext helpers (M3A-3 / M3A-4 / M3A-5)
// ---------------------------------------------------------------------------

#[inline]
pub fn cx_allocate_id(cx: &mut AppContext) -> StableNodeId {
    cx.allocate_id()
}

#[inline]
pub fn cx_forget_subtree(cx: &mut AppContext, removed: &HashSet<StableNodeId>) {
    cx.forget_subtree(removed);
}

#[inline]
pub fn cx_store_view<C: ComponentView>(cx: &mut AppContext, id: StableNodeId, view: C) {
    cx.store_view(id, view);
}

#[inline]
pub fn cx_view_mut<C: 'static>(cx: &mut AppContext, id: StableNodeId) -> Option<&mut C> {
    cx.view_mut::<C>(id)
}

#[inline]
pub fn cx_commit_mutations_ref(
    cx: &mut AppContext,
    queue: &MutationQueue,
) -> Result<CommitReport, FrameworkError> {
    cx.commit_mutations_ref(queue)
}

#[inline]
pub fn cx_has_view(cx: &AppContext, id: StableNodeId) -> bool {
    cx.has_view(id)
}

#[inline]
pub fn cx_view_count(cx: &AppContext) -> usize {
    cx.view_count()
}

#[inline]
pub fn cx_has_event_dependencies(cx: &AppContext, id: StableNodeId) -> bool {
    cx.has_event_dependencies(id)
}

#[inline]
pub fn cx_covered_by_blocking_overlay(
    cx: &AppContext,
    document: DocumentId,
    node: StableNodeId,
) -> bool {
    cx.covered_by_blocking_overlay(document, node)
}

#[inline]
pub fn cx_watch_child_structure(
    cx: &mut AppContext,
    owner: StableNodeId,
    node: Option<StableNodeId>,
) {
    cx.watch_child_structure(owner, node);
}

#[inline]
pub fn cx_watch_child_structures(cx: &mut AppContext, owner: StableNodeId, nodes: &[StableNodeId]) {
    cx.watch_child_structures(owner, nodes);
}

#[inline]
pub fn cx_retarget_fragments(cx: &mut AppContext, old_host: StableNodeId, new_host: StableNodeId) {
    cx.retarget_fragments(old_host, new_host);
}

#[inline]
pub fn cx_assembled_children(
    cx: &AppContext,
    parent: StableNodeId,
) -> Vec<(AssemblyKey, StableNodeId)> {
    cx.assembled_children(parent)
}

#[inline]
pub fn cx_activate_component<C: ComponentView>(
    cx: &mut AppContext,
    entity: Entity<C>,
    disabled: impl FnOnce(&C) -> bool,
) -> Result<bool, FrameworkError> {
    cx.activate_component(entity, disabled)
}

#[inline]
pub fn cx_defer_post_flush(
    cx: &mut AppContext,
    node: StableNodeId,
    hook: fn(&mut AppContext, StableNodeId) -> Result<(), FrameworkError>,
) -> bool {
    cx.defer_post_flush(node, hook)
}

#[inline]
pub fn cx_reactive_flushing(cx: &AppContext) -> bool {
    cx.reactive_flushing()
}

#[inline]
pub fn cx_tooltip_pinned(cx: &AppContext, target: StableNodeId) -> bool {
    cx.tooltip_pinned(target)
}

#[inline]
pub fn cx_pin_tooltip(
    cx: &mut AppContext,
    target: StableNodeId,
    pinned: bool,
) -> Result<bool, FrameworkError> {
    cx.pin_tooltip(target, pinned)
}

#[inline]
pub fn cx_amend_view<V: View>(cx: &mut AppContext, entity: Entity<V>, amend: impl FnOnce(&mut V)) {
    cx.amend_view(entity, amend);
}

#[inline]
pub fn cx_reachable_handle_near(
    cx: &AppContext,
    document: DocumentId,
    x: f32,
    y: f32,
    target: Option<StableNodeId>,
) -> Option<StableNodeId> {
    cx.reachable_handle_near(document, x, y, target)
}

#[inline]
pub fn cx_set_text_drop_indicator(cx: &mut AppContext, id: StableNodeId, rect: Option<LayoutBox>) {
    cx.set_world_text_drop_indicator(id, rect);
}

#[inline]
pub fn cx_set_text_viewport_pin(cx: &mut AppContext, id: StableNodeId, pin: Option<ScrollOffset>) {
    cx.set_world_text_viewport_pin(id, pin);
}

#[inline]
pub fn cx_focused_plain_editor_node(cx: &AppContext, document: DocumentId) -> Option<StableNodeId> {
    cx.focused_plain_editor_node(document)
}

#[inline]
pub fn cx_editor_state(
    cx: &AppContext,
    node: StableNodeId,
) -> Result<TextInputState, FrameworkError> {
    cx.editor_state(node)
}

#[inline]
pub fn cx_editor_probe_text(
    cx: &AppContext,
    node: StableNodeId,
    fold_view: Option<&TextDisplayView>,
) -> TextValue {
    cx.editor_probe_text(node, fold_view)
}

#[inline]
pub fn cx_editor_text_atoms(
    cx: &AppContext,
    node: StableNodeId,
    kind: TextEditorKind,
) -> Vec<TextAtomSpan> {
    cx.editor_text_atoms(node, kind)
}

#[inline]
pub fn cx_write_editor_selection(
    cx: &mut AppContext,
    node: StableNodeId,
    selection: TextSelection,
) -> Result<bool, FrameworkError> {
    cx.write_editor_selection(node, selection)
}

#[inline]
pub fn cx_write_editor_selections(
    cx: &mut AppContext,
    node: StableNodeId,
    selection: TextSelection,
    additional: Vec<TextSelection>,
) -> Result<bool, FrameworkError> {
    cx.write_editor_selections(node, selection, additional)
}

#[inline]
pub fn cx_edit_editor(
    cx: &mut AppContext,
    node: StableNodeId,
    origin: TextEditOrigin,
    edit: impl FnOnce(&TextInputState) -> Option<EditorEdit>,
) -> Result<bool, FrameworkError> {
    cx.edit_editor(node, origin, edit)
}

#[inline]
pub fn cx_edit_editor_multi(
    cx: &mut AppContext,
    node: StableNodeId,
    origin: TextEditOrigin,
    edit: impl FnMut(&str, TextSelection, bool) -> Option<CursorEdit>,
) -> Result<bool, FrameworkError> {
    cx.edit_editor_multi(node, origin, edit)
}

#[inline]
pub fn cx_commit_editor_value(
    cx: &mut AppContext,
    node: StableNodeId,
    value: TextValue,
    selection: TextSelection,
    additional: Vec<TextSelection>,
    origin: TextEditOrigin,
) -> Result<bool, FrameworkError> {
    cx.commit_editor_value(node, value, selection, additional, origin)
}

#[inline]
pub fn cx_seal_editor_history(cx: &mut AppContext, node: StableNodeId) {
    cx.seal_editor_history(node);
}

#[inline]
pub fn cx_clear_wheel_scroll(cx: &mut AppContext, node: StableNodeId) {
    cx.clear_wheel_scroll(node);
}

#[inline]
pub fn cx_now(cx: &AppContext) -> Duration {
    cx.current_now()
}

#[inline]
pub fn cx_pointer_ops(
    cx: &AppContext,
    id: StableNodeId,
) -> Option<&'static crate::framework::PointerOps> {
    cx.pointer_ops_of(id)
}

#[inline]
pub fn cx_on_number_stepper(cx: &AppContext, id: StableNodeId, x: f32, y: f32) -> bool {
    cx.capabilities
        .get::<crate::framework::hooks::NumericStepOps>()
        .is_some_and(|ops| (ops.on_stepper)(cx, id, x, y))
}

#[inline]
pub fn cx_sync_hover_card_focus(cx: &mut AppContext, id: StableNodeId) {
    cx.sync_hover_card_focus(id);
}

#[inline]
pub fn cx_preserves_hover_card_editor_focus(cx: &AppContext, target: StableNodeId) -> bool {
    cx.preserves_hover_card_editor_focus(target)
}

#[inline]
pub fn cx_note_rich_editor_scroll(
    cx: &mut AppContext,
    id: StableNodeId,
    applied: ScrollOffset,
) -> Result<(), FrameworkError> {
    if let Some(hook) = cx
        .capabilities
        .get::<crate::framework::hooks::NoteRichEditorScrollHook>()
        .copied()
    {
        (hook.0)(cx, id, applied)
    } else {
        Ok(())
    }
}

#[inline]
pub fn cx_unfold_text_folds_containing(
    cx: &mut AppContext,
    node: StableNodeId,
    offsets: &[usize],
) -> Result<(), FrameworkError> {
    if let Some(ops) = cx
        .capabilities
        .get::<crate::framework::hooks::CodeEditorOps>()
        .copied()
    {
        (ops.unfold_text_folds_containing)(cx, node, offsets)
    } else {
        Ok(())
    }
}

#[inline]
pub fn cx_press_pointer(
    cx: &mut AppContext,
    document: DocumentId,
    pointer_id: u64,
    target: StableNodeId,
) -> Result<Option<StableNodeId>, FrameworkError> {
    cx.press_pointer(document, pointer_id, target)
}

#[inline]
pub fn cx_release_pointer(cx: &mut AppContext, document: DocumentId, pointer_id: u64) {
    cx.release_pointer(document, pointer_id);
}

#[inline]
pub fn cx_release_pointer_capture(cx: &mut AppContext, document: DocumentId, pointer_id: u64) {
    cx.release_pointer_capture(document, pointer_id);
}

#[inline]
pub fn cx_focus_node(
    cx: &mut AppContext,
    document: DocumentId,
    target: StableNodeId,
) -> Result<bool, FrameworkError> {
    cx.focus_node(document, target)
}

// ---------------------------------------------------------------------------
// Text-edit session & drag-scroll accessors
// ---------------------------------------------------------------------------

#[inline]
pub fn cx_text_edit_caret_goal_x(cx: &AppContext) -> Option<(StableNodeId, f32)> {
    cx.text_edit_session().caret_goal_x
}

#[inline]
pub fn cx_set_text_edit_caret_goal_x(cx: &mut AppContext, value: Option<(StableNodeId, f32)>) {
    cx.text_edit_session_mut().caret_goal_x = value;
}

#[inline]
pub fn cx_text_edit_pointer_drag(cx: &AppContext) -> Option<(u64, StableNodeId, usize)> {
    cx.text_edit_session().text_pointer_drag
}

#[inline]
pub fn cx_set_text_edit_pointer_drag(
    cx: &mut AppContext,
    value: Option<(u64, StableNodeId, usize)>,
) {
    cx.text_edit_session_mut().text_pointer_drag = value;
}

#[inline]
pub fn cx_text_edit_pointer_click(cx: &AppContext) -> Option<TextPointerClick> {
    cx.text_edit_session().text_pointer_click
}

#[inline]
pub fn cx_set_text_edit_pointer_click(cx: &mut AppContext, value: Option<TextPointerClick>) {
    cx.text_edit_session_mut().text_pointer_click = value;
}

#[inline]
pub fn cx_text_edit_minimap_drag(cx: &AppContext) -> Option<(u64, StableNodeId, TextEditorKind)> {
    cx.text_edit_session().text_minimap_drag
}

#[inline]
pub fn cx_set_text_edit_minimap_drag(
    cx: &mut AppContext,
    value: Option<(u64, StableNodeId, TextEditorKind)>,
) {
    cx.text_edit_session_mut().text_minimap_drag = value;
}

#[inline]
pub fn cx_text_edit_selection_drag(cx: &AppContext) -> Option<TextSelectionDrag> {
    cx.text_edit_session().text_selection_drag
}

#[inline]
pub fn cx_set_text_edit_selection_drag(cx: &mut AppContext, value: Option<TextSelectionDrag>) {
    cx.text_edit_session_mut().text_selection_drag = value;
}

#[inline]
pub fn cx_take_text_edit_selection_drag(cx: &mut AppContext) -> Option<TextSelectionDrag> {
    cx.text_edit_session_mut().text_selection_drag.take()
}

#[inline]
pub fn cx_text_edit_unfocused_press(cx: &AppContext) -> Option<StableNodeId> {
    cx.text_edit_session().unfocused_press
}

#[inline]
pub fn cx_set_text_edit_unfocused_press(cx: &mut AppContext, value: Option<StableNodeId>) {
    cx.text_edit_session_mut().unfocused_press = value;
}

#[inline]
pub fn cx_take_text_edit_unfocused_press(cx: &mut AppContext) -> Option<StableNodeId> {
    cx.text_edit_session_mut().unfocused_press.take()
}

#[inline]
pub fn cx_text_edit_document_select_drag(
    cx: &AppContext,
) -> Option<(u64, DocumentId, StableNodeId, usize)> {
    cx.text_edit_session().document_select_drag
}

#[inline]
pub fn cx_set_text_edit_document_select_drag(
    cx: &mut AppContext,
    value: Option<(u64, DocumentId, StableNodeId, usize)>,
) {
    cx.text_edit_session_mut().document_select_drag = value;
}

#[inline]
pub fn cx_text_edit_selection_expansions_mut(
    cx: &mut AppContext,
) -> &mut Option<(
    StableNodeId,
    Vec<(TextSelection, Vec<TextSelection>)>,
    String,
)> {
    &mut cx.text_edit_session_mut().selection_expansions
}

#[inline]
pub fn cx_plain_drag_scroll(
    cx: &AppContext,
) -> Option<&(
    DocumentId,
    StableNodeId,
    u64,
    f32,
    f32,
    Duration,
    NanaTextEngineShaper,
)> {
    cx.plain_drag_scroll()
}

#[inline]
pub fn cx_set_plain_drag_scroll(
    cx: &mut AppContext,
    state: Option<(
        DocumentId,
        StableNodeId,
        u64,
        f32,
        f32,
        Duration,
        NanaTextEngineShaper,
    )>,
) {
    cx.set_plain_drag_scroll(state);
}

#[inline]
pub fn cx_rich_drag_scroll(
    cx: &AppContext,
) -> Option<(DocumentId, StableNodeId, u64, f32, f32, Duration)> {
    cx.rich_drag_scroll()
}

#[inline]
pub fn cx_set_rich_drag_scroll(
    cx: &mut AppContext,
    state: Option<(DocumentId, StableNodeId, u64, f32, f32, Duration)>,
) {
    cx.set_rich_drag_scroll(state);
}

// ---------------------------------------------------------------------------
// Follow-up AppContext & UiWorld helpers (M3A-4)
// ---------------------------------------------------------------------------

#[inline]
pub fn cx_append_children(
    cx: &mut AppContext,
    parent: StableNodeId,
    children: &[StableNodeId],
) -> Result<(), FrameworkError> {
    cx.append_children(parent, children)
}

#[inline]
pub fn cx_attach_child(
    cx: &mut AppContext,
    parent: StableNodeId,
    child: StableNodeId,
) -> Result<(), FrameworkError> {
    cx.attach_child(parent, child)
}

#[inline]
pub fn cx_despawn_node(cx: &mut AppContext, id: StableNodeId) -> Result<(), FrameworkError> {
    cx.despawn_node(id)
}

#[inline]
pub fn cx_is_overlay_open(cx: &AppContext, id: StableNodeId) -> bool {
    cx.is_overlay_open(id)
}

#[inline]
pub fn cx_pointer_location_on(cx: &AppContext, target: StableNodeId) -> Option<(f32, f32)> {
    cx.pointer_location_on(target)
}

#[inline]
pub fn cx_captured_pointer_position(
    cx: &AppContext,
    document: DocumentId,
    target: StableNodeId,
) -> Option<(f32, f32)> {
    cx.captured_pointer_position(document, target)
}

#[inline]
pub fn cx_cancel_pointer_hook(
    cx: &mut AppContext,
    document: DocumentId,
    pointer_id: u64,
) -> Result<bool, FrameworkError> {
    cx.cancel_pointer_hook(document, pointer_id)
}

#[inline]
pub fn cx_hook_pointers_for_document(cx: &AppContext, document: DocumentId) -> Vec<u64> {
    cx.hook_pointers_for_document(document)
}

#[inline]
pub fn cx_pointer_modifiers(
    cx: &AppContext,
    document: DocumentId,
    pointer_id: u64,
) -> nana_ui_input::InputModifiers {
    cx.pointer_modifiers(document, pointer_id)
}

#[inline]
pub fn cx_has_event_listener<E: 'static>(cx: &AppContext, id: StableNodeId) -> bool {
    cx.has_event_listener::<E>(id)
}

#[inline]
pub fn cx_sequential_focus_candidate(
    cx: &AppContext,
    document: DocumentId,
    id: StableNodeId,
) -> bool {
    cx.sequential_focus_candidate(document, id)
}

#[inline]
pub fn cx_has_empty_layout_box(cx: &AppContext, id: StableNodeId) -> bool {
    cx.has_empty_layout_box(id)
}

#[inline]
pub fn cx_arm_drag(
    cx: &mut AppContext,
    document: DocumentId,
    pointer_id: u64,
    owner: StableNodeId,
    ops: &'static ActiveDragOps,
) {
    cx.arm_drag(document, pointer_id, owner, ops);
}

#[inline]
pub fn cx_begin_enter(
    cx: &mut AppContext,
    roots: &[StableNodeId],
    enter: &crate::view::Presence,
) -> Result<(), FrameworkError> {
    cx.begin_enter(roots, enter)
}

#[inline]
pub fn cx_begin_leave(
    cx: &mut AppContext,
    root: StableNodeId,
    leave: &crate::view::Presence,
    moves: Option<(Duration, Option<nana_ui_core::Easing>)>,
) -> Result<bool, FrameworkError> {
    cx.begin_leave(root, leave, moves)
}

#[inline]
pub fn cx_flip_first(cx: &AppContext, node: StableNodeId) -> Option<nana_ui_core::FlipRect> {
    cx.flip_first(node)
}

#[inline]
pub fn cx_pointer_within(cx: &AppContext, id: StableNodeId) -> bool {
    cx.pointer_within(id)
}

#[inline]
pub fn cx_focus_inside(cx: &AppContext, id: StableNodeId) -> bool {
    cx.focus_inside(id)
}

#[inline]
pub fn cx_unobserve(cx: &mut AppContext, source: StableNodeId, observer: StableNodeId) {
    cx.unobserve(source, observer);
}

#[inline]
pub fn cx_notify_laid_out(cx: &mut AppContext, scroll: Entity<crate::ScrollView>) {
    cx.notify_laid_out(scroll);
}

#[inline]
pub fn cx_node_composing(cx: &AppContext, id: StableNodeId) -> bool {
    cx.node_composing(id)
}

#[inline]
pub fn cx_journal_editor_edit<C: EditableText>(
    cx: &mut AppContext,
    entity: Entity<C>,
    origin: TextEditOrigin,
    apply: impl FnOnce(&mut C, &mut crate::ViewContext<'_, C>) -> bool,
) -> Result<bool, FrameworkError> {
    cx.journal_editor_edit(entity, origin, apply)
}

#[inline]
pub fn cx_sync_interactive_style_nodes(cx: &mut AppContext, nodes: &[Option<StableNodeId>]) {
    cx.sync_interactive_style_nodes(nodes);
}

#[inline]
pub fn cx_select_all_editable<C: EditableText>(
    cx: &mut AppContext,
    entity: Entity<C>,
) -> Result<bool, FrameworkError> {
    cx.select_all_editable(entity)
}

#[inline]
pub fn world_interactive(world: &UiWorld, id: StableNodeId) -> bool {
    world
        .document_of(id)
        .is_some_and(|doc| world.accepts_pointer(doc, id))
}

#[inline]
pub fn world_is_virtual_list(world: &UiWorld, id: StableNodeId) -> bool {
    world.is_virtual_list(id)
}

#[inline]
pub fn world_motion_blocks_input(world: &UiWorld, id: StableNodeId) -> bool {
    world.motion_blocks_input(id)
}

#[inline]
pub fn world_palette_epoch(world: &UiWorld) -> u64 {
    world.palette_epoch
}

#[inline]
pub fn world_with_vec_cache<T: Send + 'static, R>(
    world: &UiWorld,
    f: impl FnOnce(&mut Vec<T>) -> R,
) -> R {
    world.with_world_vec_cache(f)
}

#[inline]
pub fn world_paint_text_engine(world: &UiWorld) -> Option<&nana_text::SharedTextEngine> {
    world.paint_text_engine.as_ref()
}

#[inline]
pub fn world_query_visual_geometry<V: WidgetVisual, R>(
    world: &UiWorld,
    id: StableNodeId,
    require_painted_style: bool,
    frame: Option<StableNodeId>,
    mark_page_on_nested: bool,
    f: impl FnOnce(&V, Option<&Arc<ComputedStyle>>) -> Option<R>,
) -> Option<R> {
    world.query_visual_geometry(id, require_painted_style, frame, mark_page_on_nested, f)
}

#[inline]
pub fn world_secondary_text_color(world: &UiWorld, id: StableNodeId) -> [f32; 4] {
    world.secondary_text_color(id)
}

#[inline]
pub fn world_leading_parts(
    world: &UiWorld,
    id: StableNodeId,
) -> Option<crate::layout_engine::parts::LeadingParts> {
    world.leading_parts(id)
}

#[inline]
pub fn world_is_elided_view(world: &UiWorld, id: StableNodeId) -> bool {
    world.is_elided_view(id)
}

#[inline]
pub fn cx_reproject_component<C: ComponentView>(
    cx: &mut AppContext,
    entity: Entity<C>,
) -> Result<(), FrameworkError> {
    cx.reproject_component(entity)
}

#[inline]
pub fn cx_live_nodes_of<C: 'static>(cx: &AppContext) -> Vec<StableNodeId> {
    cx.live_nodes_of::<C>()
}

#[inline]
pub fn cx_transfer_overlay_panel<P: View>(
    cx: &mut AppContext,
    panel: Entity<P>,
    source: Entity<crate::OverlayHost>,
    destination: Entity<crate::OverlayHost>,
) -> Result<bool, FrameworkError> {
    cx.transfer_overlay_panel(panel, source, destination)
}

#[inline]
pub fn card_resolved_style(card: &crate::Card) -> NodeStyle {
    card.resolved_style()
}

#[inline]
pub fn card_project_visuals(
    card: &crate::Card,
    id: StableNodeId,
    world: &UiWorld,
    mutations: &mut MutationQueue,
) {
    card.project_visuals(id, world, mutations);
}

#[inline]
pub fn cx_complete_color_pick(
    cx: &mut AppContext,
    node: StableNodeId,
    picked: Option<[f32; 3]>,
) -> bool {
    cx.capabilities
        .get::<crate::framework::hooks::ColorPickerOps>()
        .copied()
        .is_some_and(|ops| (ops.complete_color_pick)(cx, node, picked))
}

/// Internal state the sibling crates' own tests read. Nothing here is part of
/// a normal build.
#[cfg(feature = "test-support")]
pub mod test_state {
    use std::time::Duration;

    use nana_ui_input::TextInputContext;

    use crate::{
        AppContext, DocumentId, LayoutViewport, StableNodeId, TextShapeConstraints, UiWorld,
    };

    /// Layout results this world has published. Unmoved over a frame means
    /// every node kept the result it had.
    pub fn layout_publishes(world: &UiWorld) -> u64 {
        world.layout_publishes()
    }

    pub fn text_shape_constraints(world: &UiWorld, id: StableNodeId) -> TextShapeConstraints {
        world.text_shape_constraints(id)
    }

    pub fn set_document_viewport(
        world: &mut UiWorld,
        document: DocumentId,
        viewport: LayoutViewport,
    ) {
        world.set_document_viewport(document, viewport);
    }

    pub fn has_active_hover_track(world: &UiWorld, id: StableNodeId) -> bool {
        world.has_active_hover_track(id)
    }

    /// The style layout reads, which hides a node its parent does not show.
    pub fn layout_hidden(world: &UiWorld, id: StableNodeId) -> Option<bool> {
        world.layout_style(id).map(|style| style.hidden)
    }

    /// Whether an overlay surface has closed, though its exit may still draw.
    pub fn surface_closed(world: &UiWorld, id: StableNodeId) -> bool {
        world.surface_closed(id)
    }

    pub fn text_input_context(cx: &AppContext, document: DocumentId) -> Option<TextInputContext> {
        cx.text_input_context(document)
    }

    pub fn plain_drag_deadline(cx: &AppContext) -> Option<Duration> {
        cx.plain_drag_deadline()
    }

    /// Whether any smooth wheel scroll is still running.
    pub fn wheel_scrolling(cx: &AppContext) -> bool {
        cx.wheel_scrolling()
    }
}
