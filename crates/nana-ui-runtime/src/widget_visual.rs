//! Open component visual & inline GPU payload contracts.
//!
//! Instead of adding a closed enum arm to `StandardVisual` / `ComponentGeometry` /
//! `ScenePrimitiveKind` for every control, widgets implement [`WidgetVisual`]
//! directly in their own modules and emit a [`WidgetPaintOutput`] composed of
//! `UiScene`'s 5 core primitive families (`Quad`/`QuadBatch`, `Text`, `Icon`,
//! `Image`, and `Stroke`/`Vector`/`CustomGpu`) in **node-local** coordinates.

use std::any::Any;
use std::fmt;
use std::sync::Arc;

use nana_ui_core::{CompiledTheme, PaintColor, StyleModelRef};

pub use nana_ui_scene_ir::{
    CONTEXT_MENU_BACKGROUNDS, CONTEXT_MENU_HINTS, CONTEXT_MENU_ICONS, CONTEXT_MENU_IMAGE_BACKDROPS,
    CONTEXT_MENU_IMAGES, CONTEXT_MENU_LABELS, CONTEXT_MENU_SCROLLBAR, DOCUMENT_TEXT_SELECTION_NS,
    EDITOR_COMPLETION_PANEL_SLOT, EDITOR_HOVER_PANEL_SLOT, EDITOR_SIGNATURE_PANEL_SLOT,
    MODAL_SCRIM_SLOT, NODE_TEXT_SLOT, NodeTextAdopt, NodeTextBounds, NodeTextClip,
    RootSurfacePaint, SCROLLBAR_CHROME_SLOT_BASE, SELECT_MENU_BACKGROUNDS, SELECT_MENU_HINTS,
    SELECT_MENU_IMAGE_BACKDROPS, SELECT_MENU_IMAGES, SELECT_MENU_LABELS, SELECT_MENU_MARKS,
    SELECT_MENU_SCROLLBAR, SELECT_MENU_SURFACE_SLOT, SLOT_NAMESPACE_LAYERS, TEXT_ATOM_ICONS_NS,
    TEXT_ATOM_LABELS_NS, TEXT_DIAGNOSTIC_LABELS_NS, TEXT_DIAGNOSTIC_MARKERS_NS,
    TEXT_EDITOR_CARET_NS, TEXT_INLINE_OBJECTS_NS, TEXT_LINE_LABELS_NS, TREE_DISCLOSURES_NS,
    TREE_ICONS_NS, TREE_LABELS_NS, TREE_ROW_BACKGROUNDS_NS, TREE_TOGGLES_NS,
    TRIGGERED_OVERLAY_SURFACE_SLOT, VisualRole, WIDGET_VECTOR_LAYER_BASE, WidgetBatchColors,
    WidgetFloatingOverlay, WidgetFloatingOverlayKind, WidgetGlyph, WidgetIcon, WidgetImage,
    WidgetModalFrame, WidgetNodeText, WidgetPaintOp, WidgetPaintOutput, WidgetQuad,
    WidgetQuadBatch, WidgetRootSurface, WidgetStroke, WidgetTaggedOp, WidgetText,
    WidgetTextInherit, WidgetTextSpans, WidgetTextStyleOverride, WidgetTextWriting,
    is_floating_overlay_slot, is_select_menu_slot, scrollbar_chrome_slot, slot_paint_layer,
    widget_collection_slot,
};

use crate::{
    ComponentTextRegion, ComputedStyle, LayoutBox, NodeStyle, SemanticColorRole, StableNodeId,
    TextHorizontalAlignment, TextVerticalAlignment, UiWorld,
};

/// Read-only context passed into [`WidgetVisual::paint`].
///
/// All coordinates on `bounds` and `content` are **node-local** (`bounds.x == 0.0`,
/// `bounds.y == 0.0`) so moving an ancestor never invalidates extracted records.
pub struct WidgetPaintCtx<'a> {
    pub id: StableNodeId,
    pub world: &'a UiWorld,
    pub bounds: LayoutBox,
    pub content: LayoutBox,
    pub style: &'a ComputedStyle,
    pub source_style: &'a NodeStyle,
    pub style_model: StyleModelRef,
    pub theme: &'a CompiledTheme,
    pub chrome_radii: nana_ui_core::ChromeRadii,
}

impl WidgetPaintCtx<'_> {
    /// Resolved primary text color for this node in its current color scope.
    pub fn text_color(&self) -> [f32; 4] {
        self.style
            .paint_colors
            .color
            .map(nana_ui_core::PaintColor::to_srgb)
            .or(self.style.color)
            .unwrap_or_else(|| {
                self.style_model
                    .color(SemanticColorRole::Text)
                    .as_rgba_array()
            })
    }

    pub fn secondary_text_color(&self) -> [f32; 4] {
        self.world.secondary_text_color(self.id)
    }

    /// The node's text colour as a slot paints it: what the author wrote,
    /// in the space they wrote it, else [`Self::text_color`].
    pub fn text_paint(&self) -> PaintColor {
        self.style.text_paint().unwrap_or_else(|| {
            self.style_model
                .color(SemanticColorRole::Text)
                .as_rgba_array()
                .into()
        })
    }

    /// The node's background as a slot paints it
    /// ([`ComputedStyle::background_paint`]).
    pub fn background_paint(&self) -> Option<PaintColor> {
        self.style.background_paint()
    }

    /// The node's border colour as a slot paints it
    /// ([`ComputedStyle::border_paint`]).
    pub fn border_paint(&self) -> Option<PaintColor> {
        self.style.border_paint()
    }

    /// The edge a filled control without one of its own takes under system
    /// high contrast, whose surfaces and quiet fills are one colour.
    pub(crate) fn contrast_edge(&self) -> Option<(PaintColor, f32)> {
        let filled = self
            .background_paint()
            .is_some_and(|fill| fill.to_srgb()[3] > 0.0);
        (filled && self.border_paint().is_none() && self.world.high_contrast()).then(|| {
            (
                self.style_model
                    .color(SemanticColorRole::Border)
                    .as_rgba_array()
                    .into(),
                self.theme.border().hairline,
            )
        })
    }

    /// [`Self::secondary_text_color`] as a slot paints it. A theme colour:
    /// always resolved sRGB.
    pub fn secondary_text_paint(&self) -> PaintColor {
        self.secondary_text_color().into()
    }

    /// Reads an active or held scalar track directly from [`PresentationStore`]
    /// for a [`crate::component_animation_kinds`] tag on this node.
    pub fn presentation_scalar(&self, kind: u64) -> Option<f32> {
        let animation_id = crate::component_animation_id(kind, self.id)?;
        let overlay = self
            .world
            .presentation_store()
            .get(animation_id.track_id())?;
        let sample =
            nana_ui_core::motion::evaluate_track(&overlay.track, self.world.animation_now());
        match sample.applied_value()? {
            crate::MotionValue::Scalar(value) if value.is_finite() => Some(value),
            _ => None,
        }
    }

    pub fn is_focus_visible(&self) -> bool {
        self.world.is_focus_visible_node(self.id)
    }

    /// Whether a pointer is over the node itself.
    pub fn is_hovered(&self) -> bool {
        self.world.widget_interaction_state(self.id).0
    }

    /// Whether a pointer holds the node itself down.
    pub fn is_pressed(&self) -> bool {
        self.world.widget_interaction_state(self.id).1
    }

    /// The node's own text as `UiScene` receives it, which a
    /// [`WidgetNodeText`] places: `None` for an element with none.
    pub fn node_text(&self) -> Option<&str> {
        self.world.extracted_text(self.id)
    }

    pub fn is_focused(&self) -> bool {
        self.world.is_focused_node(self.id)
    }

    pub fn content_part(&self, kind: crate::LayoutPartKind) -> Option<LayoutBox> {
        self.world.content_part_box(self.id, kind)
    }

    pub fn content_parts(&self) -> crate::layout_engine::parts::ContentParts {
        self.world.component_content_parts(self.id)
    }

    pub fn slot_box_from(&self, slot: StableNodeId) -> Option<LayoutBox> {
        self.world.layout_box_from(self.id, slot)
    }

    /// Layout box of `slot` in this widget's own coordinate space (`bounds.x`/`y`
    /// plus `slot`'s local offset), returning `None` if `slot` omits a box.
    pub fn slot_box(&self, slot: StableNodeId) -> Option<LayoutBox> {
        if self
            .world
            .node_style(slot)
            .is_some_and(|style| style.layout.omits_box())
        {
            return None;
        }
        let local = self.slot_box_from(slot)?;
        Some(LayoutBox {
            x: self.bounds.x + local.x,
            y: self.bounds.y + local.y,
            ..local
        })
    }
}

/// Intrinsics contributed by a [`WidgetVisual`] beside node text during measure.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct WidgetVisualContent {
    pub width: f32,
    pub height: f32,
    pub text: f32,
}

/// Open widget visual contract stored sparsely per node in [`UiWorld`].
pub trait WidgetVisual: Any + fmt::Debug + Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn dyn_eq(&self, other: &dyn Any) -> bool;

    /// This visual is leaving `id`. `next` is what takes its place; a
    /// visual that compares itself with its successor downcasts it and
    /// treats another type as leaving for nothing. Runs before the node
    /// holds `next`, so a visual can start the motion between the two.
    fn replaced_by(
        &self,
        _world: &mut crate::UiWorld,
        _id: StableNodeId,
        _next: Option<&WidgetVisualHandle>,
    ) -> VisualReplace {
        VisualReplace::NONE
    }

    /// This visual arrives on `id`, which had none or one of another type.
    fn introduced(&self, _world: &mut crate::UiWorld, _id: StableNodeId) -> VisualReplace {
        VisualReplace::NONE
    }

    /// The text presentation the world retains for a node drawn by this
    /// visual; it is dropped when a visual without it takes over.
    fn retained_text(&self) -> RetainedText {
        RetainedText::None
    }

    /// Projects this widget's node-local paint operations for extraction.
    ///
    /// The node's own text is painted only where the output places it: a
    /// visual that keeps it pushes [`WidgetPaintOp::NodeText`] (or starts
    /// from [`WidgetPaintOutput::with_node_text`]); an output without one
    /// paints none of it.
    fn paint(&self, ctx: &WidgetPaintCtx<'_>) -> WidgetPaintOutput;

    /// What the visual is to the framework: [`WidgetVisual::role`].
    fn role(&self) -> VisualRole {
        VisualRole::NONE
    }

    /// Returns `false` if this visual carries out-of-contract numeric parameters.
    fn is_valid(&self) -> bool {
        true
    }

    /// Returns `true` if `paint` measures text per frame (so font updates mark this node).
    fn measures_text(&self) -> bool {
        false
    }

    /// Returns `true` if inline alignment treats this widget as replaced content (bottom margin edge).
    fn aligns_by_bottom_edge(&self) -> bool {
        false
    }

    fn visual_parts_read_theme(&self) -> bool {
        false
    }

    /// Theme categories that invalidate this visual's internal layout/text parts
    /// (e.g. `RECIPE_DIALOG` for modal frames/empty states, `RECIPE_TOAST` for toasts).
    fn layout_theme_invalidation_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::NONE
    }

    /// Intrinsic content size `[width, height]` for replaced widgets (e.g. Markdown, diagrams) during measure.
    fn measure_replaced_content(
        &self,
        _id: StableNodeId,
        _world: &UiWorld,
        _available_width: f32,
    ) -> Option<[f32; 2]> {
        None
    }

    /// First and last baselines (from content-box block start) for replaced widgets.
    fn intrinsic_baselines(
        &self,
        _id: StableNodeId,
        _world: &UiWorld,
        _content_width: f32,
        _writing: nana_ui_core::WritingContext,
    ) -> Option<(f32, f32)> {
        None
    }

    /// For button-like visuals whose baseline depends on whether a label is present:
    /// `Some(true)` = has label, `Some(false)` = empty label (synthesize bottom baseline).
    fn text_baseline_from_label(&self) -> Option<bool> {
        None
    }

    /// Applies a settled animation sample for `kind`, returning an updated visual when changed.
    fn apply_animation_sample(
        &self,
        _kind: u64,
        _sample: &crate::AnimationSample,
    ) -> Option<WidgetVisualHandle> {
        None
    }

    /// Appends virtual accessibility descendant IDs under `id`.
    fn extend_virtual_accessibility_children(
        &self,
        _id: StableNodeId,
        _children: &mut Vec<StableNodeId>,
    ) {
    }

    /// Adjusts the node's own projected accessibility entry before virtual children.
    fn adjust_accessibility_node(&self, _node: &mut crate::AccessibilityNode) {}

    /// Projects virtual accessibility descendants under `node`.
    fn project_virtual_accessibility(
        &self,
        _world: &UiWorld,
        _node: &mut crate::AccessibilityNode,
        _pages: &mut Vec<LayoutBox>,
        _to_viewport: &mut dyn FnMut(LayoutBox) -> Option<LayoutBox>,
    ) -> Vec<crate::AccessibilityNode> {
        Vec::new()
    }

    /// Resolves a virtual menu/option slot to its current row index.
    fn virtual_menu_row_index(&self, _slot: u16) -> Option<usize> {
        None
    }

    /// Places overlay slots inside this container's layout box, returning `true` if handled.
    fn place_overlay_slots(
        &self,
        _id: StableNodeId,
        _origin: [f32; 2],
        _size: [f32; 2],
        _placer: &mut dyn OverlaySlotPlacer,
    ) -> Result<bool, crate::UiWorldError> {
        Ok(false)
    }

    /// Modal layout input for `LayoutInput::modal` when this visual is a modal frame.
    fn modal_layout_input(
        &self,
        _id: StableNodeId,
        _world: &UiWorld,
    ) -> Option<crate::ModalLayoutInput> {
        None
    }

    /// Dialog/drawer motion spec and whether a scrim is shown.
    fn modal_motion(
        &self,
        _id: StableNodeId,
        _world: &UiWorld,
    ) -> Option<(nana_ui_core::DialogMotion, bool)> {
        None
    }

    /// Surface bounds override used for accessibility and clipping (e.g. modal card).
    fn surface_bounds_override(&self, _id: StableNodeId, _world: &UiWorld) -> Option<LayoutBox> {
        None
    }

    /// Clip rects applied to `child` when traversing this ancestor: `(surface_clip, child_slot_clip)`.
    fn descendant_clip_rects(
        &self,
        _id: StableNodeId,
        _world: &UiWorld,
        _child: StableNodeId,
    ) -> Option<(Option<LayoutBox>, Option<LayoutBox>)> {
        None
    }

    /// Returns `(busy, danger, is_confirm_action)` if `descendant` is a controlled action inside this visual.
    fn descendant_action_effect(
        &self,
        _world: &UiWorld,
        _descendant: StableNodeId,
    ) -> Option<(bool, bool, bool)> {
        None
    }

    /// Returns triggered overlay configuration when this visual currently opens a hanging surface.
    /// When `require_trigger` is `true`, only returns if the visual also owns a trigger.
    fn triggered_menu_overlay(
        &self,
        _require_trigger: bool,
    ) -> Option<crate::TriggeredMenuOverlay> {
        None
    }

    /// Returns `true` when this visual is an open action menu hosting item groups.
    fn is_open_action_menu(&self) -> bool {
        false
    }

    /// Returns `true` when this closed menu visual hides `child` from layout/paint/hit.
    fn closed_hides(&self, _child: StableNodeId) -> bool {
        false
    }

    /// Returns `true` when this triggered overlay has trigger chrome separate from its hanging surface.
    fn has_triggered_overlay_chrome(&self) -> bool {
        false
    }

    /// Returns `true` when a closing surface keeps `child` (or its trigger) interactive.
    fn keeps_trigger_unblocked(&self, _child: Option<StableNodeId>) -> bool {
        false
    }

    /// Connector box bridging a hover-tracked trigger and its open floating surface.
    fn overlay_connector_box(
        &self,
        _id: StableNodeId,
        _world: &UiWorld,
        _child: Option<StableNodeId>,
    ) -> Option<LayoutBox> {
        None
    }

    /// Returns `(leading, content)` slots when this list row collapses lone trailing items.
    fn lone_trailing_slots(&self) -> Option<(StableNodeId, Option<StableNodeId>)> {
        None
    }

    /// Strips transient hover/tooltip/selection state when a node is parked.
    fn on_park(&self) -> Option<WidgetVisualHandle> {
        None
    }

    /// Clamped title line count for plain-text title clamping (e.g. toast).
    fn clamped_title_lines(&self) -> Option<usize> {
        None
    }

    /// Computes fitted option text width when `fit_options` is enabled.
    fn fitted_options_width(
        &self,
        _id: StableNodeId,
        _style: &ComputedStyle,
        _constraints: crate::TextShapeConstraints,
        _shape: &mut dyn FnMut(
            &crate::TextContent,
            &ComputedStyle,
            crate::TextShapeConstraints,
        ) -> crate::TextMetrics,
    ) -> Option<f32> {
        None
    }

    /// Shapes intrinsic multi-part text owned by this visual (`OWNS_INTRINSIC_TEXT`).
    /// Returns a deferred commit closure applied once the shaping pass finishes.
    fn shape_intrinsic_text(
        &self,
        _id: StableNodeId,
        _world: &UiWorld,
        _style: &ComputedStyle,
        _layout_pass: bool,
        _shaper: &mut dyn FnMut(
            &crate::TextContent,
            &ComputedStyle,
            crate::TextShapeConstraints,
        ) -> Result<crate::TextMetrics, crate::UiWorldError>,
    ) -> Result<Option<Box<dyn FnOnce(&mut UiWorld, bool) -> bool>>, crate::UiWorldError> {
        Ok(None)
    }

    /// Returns `true` if `presenter_name` invalidates cached code presentation on this node.
    fn on_presenter_invalidated(&self, _presenter_name: &str) -> bool {
        false
    }

    /// Fallback tooltip text derived from the visual itself (e.g. path summaries).
    fn auto_tooltip(&self) -> Option<Arc<str>> {
        None
    }

    /// Text the visual has no room for at all, so that nothing it paints
    /// stands for it. Told like text cut short
    /// ([`VisualRole::TELLS_CUT_TEXT`]).
    fn left_out_text(&self, _world: &UiWorld, _id: StableNodeId) -> Option<Arc<str>> {
        None
    }

    /// Code folds offered by an editor visual, if any.
    fn offered_code_folds(&self) -> Option<Arc<[crate::TextCodeFold]>> {
        None
    }

    /// Checks whether a cached floating overlay still matches current geometry.
    fn keeps_floating_overlay(
        &self,
        _id: StableNodeId,
        _world: &UiWorld,
        _overlay: Option<crate::SceneReuseOverlay>,
    ) -> bool {
        true
    }

    /// Checks whether a menu room changed after layout, returning an updated visual if stale.
    fn stale_menu_room(&self, _id: StableNodeId, _world: &UiWorld) -> Option<WidgetVisualHandle> {
        None
    }

    fn intrinsic_chrome_content(&self, _id: StableNodeId, _world: &UiWorld) -> WidgetVisualContent {
        WidgetVisualContent::default()
    }

    fn solve_content_parts(
        &self,
        _id: StableNodeId,
        _world: &UiWorld,
        _bounds: LayoutBox,
        _content: LayoutBox,
        _writing: nana_ui_core::WritingContext,
    ) -> Option<crate::layout_engine::parts::ContentParts> {
        None
    }

    fn leading_parts(
        &self,
        _id: StableNodeId,
        _world: &UiWorld,
    ) -> Option<crate::layout_engine::parts::LeadingParts> {
        None
    }

    fn node_text_max_width(
        &self,
        _id: StableNodeId,
        _world: &UiWorld,
        _layout: LayoutBox,
        _available_width: f32,
        _available_height: f32,
    ) -> Option<f32> {
        None
    }

    fn text_visual_key(&self) -> Option<(std::any::TypeId, u64)> {
        None
    }

    fn is_document_select_target(&self) -> bool {
        false
    }

    /// Returns `true` when overflowing single-line inline text aligns relative to the content box.
    fn offsets_overflowing_inline_text(&self) -> bool {
        false
    }

    /// Returns `true` when `TextContent` part width changes should invalidate node text constraints.
    fn tracks_text_content_part_budget(&self) -> bool {
        false
    }

    /// Returns `true` when non-wrapping node text capped at part width recovers natural width.
    fn caps_control_text(&self) -> bool {
        false
    }

    fn content_layout_changed(&self, _prev: Option<&dyn Any>) -> bool {
        false
    }

    fn clearing_changes_content_layout(&self) -> bool {
        false
    }

    fn invalidates_node_text_constraint(&self) -> bool {
        false
    }

    fn parts_placement_only(&self, _prev: &dyn Any) -> bool {
        false
    }

    /// Returns an updated visual when the shared `LOADING` track advances, or `None`.
    fn advance_loading_phase(&self, _phase: f32) -> Option<WidgetVisualHandle> {
        None
    }

    /// Returns explicit overlay mount policy if this visual acts as an overlay surface.
    fn overlay_mount(&self) -> Option<nana_ui_core::OverlayMount> {
        None
    }

    /// Returns `true` when this node's own paint/clip/hit area depends on `child`'s layout box.
    fn paint_depends_on_child(&self, _child: StableNodeId) -> bool {
        false
    }

    /// Returns `true` when this node's own paint depends on where its box
    /// lies in its parent's: it is painted again when the box moves there or
    /// the parent changes size, where another node's paint would only be
    /// carried along.
    fn paint_depends_on_placement(&self) -> bool {
        false
    }

    /// Pivot offset (relative to `bounds` origin) for presentation transform scaling.
    fn presentation_pivot(
        &self,
        _id: StableNodeId,
        _world: &UiWorld,
        _bounds: LayoutBox,
    ) -> Option<[f32; 2]> {
        None
    }

    /// Which theme token and recipe classes this visual reads when painting (#106).
    ///
    /// Narrow overrides let unrelated theme changes (e.g. accent-only on a
    /// palette-only control, or button-recipe-only on a non-button control)
    /// skip re-extracting and repainting unchanged controls.
    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::PALETTE
            .union(nana_ui_core::ThemeDependencyMask::ACCENT)
            .union(nana_ui_core::ThemeDependencyMask::METRICS)
            .union(nana_ui_core::ThemeDependencyMask::EFFECT)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_FAMILY)
    }
}

/// What replacing a node's visual asks of the world beyond repainting the
/// node. The outgoing and the incoming visual each answer; the world acts
/// on the union.
#[derive(Clone, Copy, Debug, Default)]
pub struct VisualReplace {
    /// The node's own accessibility projection changed.
    pub accessibility: bool,
    /// Virtual accessibility children under the node changed.
    pub accessibility_subtree: bool,
    /// The node's hit shape changed.
    pub input: bool,
    /// Text the node sizes itself by changed: reshape and remeasure.
    pub text_content: bool,
    /// Content the node measures itself by changed: remeasure.
    pub remeasure: bool,
    /// A state the whole subtree styles itself by changed.
    pub subtree_state: bool,
    /// The visual opened or closed a surface that holds the subtree.
    pub open_state: bool,
    /// The open surface moved to another overlay mount.
    pub overlay_mount: bool,
    /// The node draws the same pixels as before: no repaint.
    pub paints_same: bool,
    /// Runs once the node holds the new visual.
    pub after: Option<fn(&mut crate::UiWorld, StableNodeId)>,
}

impl VisualReplace {
    pub const NONE: Self = Self {
        accessibility: false,
        accessibility_subtree: false,
        input: false,
        text_content: false,
        remeasure: false,
        subtree_state: false,
        open_state: false,
        overlay_mount: false,
        paints_same: false,
        after: None,
    };

    pub fn union(self, other: Self) -> Self {
        Self {
            accessibility: self.accessibility || other.accessibility,
            accessibility_subtree: self.accessibility_subtree || other.accessibility_subtree,
            input: self.input || other.input,
            text_content: self.text_content || other.text_content,
            remeasure: self.remeasure || other.remeasure,
            subtree_state: self.subtree_state || other.subtree_state,
            open_state: self.open_state || other.open_state,
            overlay_mount: self.overlay_mount || other.overlay_mount,
            paints_same: self.paints_same || other.paints_same,
            after: self.after.or(other.after),
        }
    }
}

/// Adapter passed to [`WidgetVisual::place_overlay_slots`] so overlay visuals
/// measure and place their slots using the layout engine without leaking slot types.
pub trait OverlaySlotPlacer {
    fn world(&self) -> &UiWorld;
    fn has_slot(&mut self, id: StableNodeId) -> Result<bool, crate::UiWorldError>;
    fn omits_box(&mut self, id: StableNodeId) -> Result<bool, crate::UiWorldError>;
    fn measure_slot(
        &mut self,
        id: StableNodeId,
        available: [f32; 2],
        direction: Option<nana_ui_core::FlexDirection>,
    ) -> Result<[f32; 2], crate::UiWorldError>;
    fn place_slot(
        &mut self,
        id: StableNodeId,
        origin: [f32; 2],
        size: [f32; 2],
        containing: [f32; 2],
    ) -> Result<(), crate::UiWorldError>;
}

/// [`WidgetVisual::retained_text`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedText {
    None,
    EmptyState,
    Modal,
    /// An editable field: its presentation and its viewport pin.
    TextInput,
}

/// Shared, equality-comparable handle to a [`WidgetVisual`] stored per node.
#[derive(Clone, Debug)]
pub struct WidgetVisualHandle(Arc<dyn WidgetVisual>);

impl WidgetVisualHandle {
    /// Wraps a concrete [`WidgetVisual`] implementation.
    pub fn new<V: WidgetVisual>(visual: V) -> Self {
        Self(Arc::new(visual))
    }

    /// Returns a dynamic reference to the inner visual.
    pub fn as_any(&self) -> &dyn Any {
        self.0.as_any()
    }

    /// Downcasts the inner visual to `V`.
    pub fn downcast_ref<V: WidgetVisual>(&self) -> Option<&V> {
        self.0.as_any().downcast_ref::<V>()
    }

    /// Whether this visual's parameters satisfy widget invariants.
    pub fn is_valid(&self) -> bool {
        self.0.is_valid()
    }

    /// What the visual is to the framework: [`WidgetVisual::role`].
    #[inline]
    pub fn role(&self) -> VisualRole {
        self.0.role()
    }

    /// Whether the visual holds every role in `role`.
    #[inline]
    pub fn is(&self, role: VisualRole) -> bool {
        self.0.role().contains(role)
    }

    /// Whether font registrations invalidate this node's extraction.
    pub fn measures_text(&self) -> bool {
        self.0.measures_text()
    }

    /// Whether inline alignment treats this widget as replaced content.
    pub fn aligns_by_bottom_edge(&self) -> bool {
        self.0.aligns_by_bottom_edge()
    }

    pub fn visual_parts_read_theme(&self) -> bool {
        self.0.visual_parts_read_theme()
    }

    pub fn layout_theme_invalidation_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        self.0.layout_theme_invalidation_mask()
    }

    pub fn measure_replaced_content(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        available_width: f32,
    ) -> Option<[f32; 2]> {
        self.0.measure_replaced_content(id, world, available_width)
    }

    pub fn intrinsic_baselines(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        content_width: f32,
        writing: nana_ui_core::WritingContext,
    ) -> Option<(f32, f32)> {
        self.0
            .intrinsic_baselines(id, world, content_width, writing)
    }

    pub fn text_baseline_from_label(&self) -> Option<bool> {
        self.0.text_baseline_from_label()
    }

    pub fn apply_animation_sample(
        &self,
        kind: u64,
        sample: &crate::AnimationSample,
    ) -> Option<WidgetVisualHandle> {
        self.0.apply_animation_sample(kind, sample)
    }

    pub fn extend_virtual_accessibility_children(
        &self,
        id: StableNodeId,
        children: &mut Vec<StableNodeId>,
    ) {
        self.0.extend_virtual_accessibility_children(id, children);
    }

    pub fn adjust_accessibility_node(&self, node: &mut crate::AccessibilityNode) {
        self.0.adjust_accessibility_node(node);
    }

    pub fn project_virtual_accessibility(
        &self,
        world: &UiWorld,
        node: &mut crate::AccessibilityNode,
        pages: &mut Vec<LayoutBox>,
        to_viewport: &mut dyn FnMut(LayoutBox) -> Option<LayoutBox>,
    ) -> Vec<crate::AccessibilityNode> {
        self.0
            .project_virtual_accessibility(world, node, pages, to_viewport)
    }

    pub fn virtual_menu_row_index(&self, slot: u16) -> Option<usize> {
        self.0.virtual_menu_row_index(slot)
    }

    pub(crate) fn place_overlay_slots(
        &self,
        id: StableNodeId,
        origin: [f32; 2],
        size: [f32; 2],
        placer: &mut dyn OverlaySlotPlacer,
    ) -> Result<bool, crate::UiWorldError> {
        self.0.place_overlay_slots(id, origin, size, placer)
    }

    pub fn modal_layout_input(
        &self,
        id: StableNodeId,
        world: &UiWorld,
    ) -> Option<crate::ModalLayoutInput> {
        self.0.modal_layout_input(id, world)
    }

    pub fn modal_motion(
        &self,
        id: StableNodeId,
        world: &UiWorld,
    ) -> Option<(nana_ui_core::DialogMotion, bool)> {
        self.0.modal_motion(id, world)
    }

    pub fn surface_bounds_override(&self, id: StableNodeId, world: &UiWorld) -> Option<LayoutBox> {
        self.0.surface_bounds_override(id, world)
    }

    pub fn descendant_clip_rects(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        child: StableNodeId,
    ) -> Option<(Option<LayoutBox>, Option<LayoutBox>)> {
        self.0.descendant_clip_rects(id, world, child)
    }

    pub fn descendant_action_effect(
        &self,
        world: &UiWorld,
        descendant: StableNodeId,
    ) -> Option<(bool, bool, bool)> {
        self.0.descendant_action_effect(world, descendant)
    }

    pub fn triggered_menu_overlay(
        &self,
        require_trigger: bool,
    ) -> Option<crate::TriggeredMenuOverlay> {
        self.0.triggered_menu_overlay(require_trigger)
    }

    pub fn is_open_action_menu(&self) -> bool {
        self.0.is_open_action_menu()
    }

    pub fn closed_hides(&self, child: StableNodeId) -> bool {
        self.0.closed_hides(child)
    }

    pub fn has_triggered_overlay_chrome(&self) -> bool {
        self.0.has_triggered_overlay_chrome()
    }

    pub fn keeps_trigger_unblocked(&self, child: Option<StableNodeId>) -> bool {
        self.0.keeps_trigger_unblocked(child)
    }

    pub fn overlay_connector_box(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        child: Option<StableNodeId>,
    ) -> Option<LayoutBox> {
        self.0.overlay_connector_box(id, world, child)
    }

    pub fn lone_trailing_slots(&self) -> Option<(StableNodeId, Option<StableNodeId>)> {
        self.0.lone_trailing_slots()
    }

    pub fn on_park(&self) -> Option<WidgetVisualHandle> {
        self.0.on_park()
    }

    pub fn clamped_title_lines(&self) -> Option<usize> {
        self.0.clamped_title_lines()
    }

    pub fn fitted_options_width(
        &self,
        id: StableNodeId,
        style: &ComputedStyle,
        constraints: crate::TextShapeConstraints,
        shape: &mut dyn FnMut(
            &crate::TextContent,
            &ComputedStyle,
            crate::TextShapeConstraints,
        ) -> crate::TextMetrics,
    ) -> Option<f32> {
        self.0.fitted_options_width(id, style, constraints, shape)
    }

    pub(crate) fn shape_intrinsic_text(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        style: &ComputedStyle,
        layout_pass: bool,
        shaper: &mut dyn FnMut(
            &crate::TextContent,
            &ComputedStyle,
            crate::TextShapeConstraints,
        ) -> Result<crate::TextMetrics, crate::UiWorldError>,
    ) -> Result<Option<Box<dyn FnOnce(&mut UiWorld, bool) -> bool>>, crate::UiWorldError> {
        self.0
            .shape_intrinsic_text(id, world, style, layout_pass, shaper)
    }

    pub fn on_presenter_invalidated(&self, presenter_name: &str) -> bool {
        self.0.on_presenter_invalidated(presenter_name)
    }

    pub fn auto_tooltip(&self) -> Option<Arc<str>> {
        self.0.auto_tooltip()
    }

    pub fn left_out_text(&self, world: &UiWorld, id: StableNodeId) -> Option<Arc<str>> {
        self.0.left_out_text(world, id)
    }

    pub fn offered_code_folds(&self) -> Option<Arc<[crate::TextCodeFold]>> {
        self.0.offered_code_folds()
    }

    pub fn keeps_floating_overlay(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        overlay: Option<crate::SceneReuseOverlay>,
    ) -> bool {
        self.0.keeps_floating_overlay(id, world, overlay)
    }

    pub fn stale_menu_room(&self, id: StableNodeId, world: &UiWorld) -> Option<WidgetVisualHandle> {
        self.0.stale_menu_room(id, world)
    }

    pub fn intrinsic_chrome_content(
        &self,
        id: StableNodeId,
        world: &UiWorld,
    ) -> WidgetVisualContent {
        self.0.intrinsic_chrome_content(id, world)
    }

    pub fn solve_content_parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        bounds: LayoutBox,
        content: LayoutBox,
        writing: nana_ui_core::WritingContext,
    ) -> Option<crate::layout_engine::parts::ContentParts> {
        self.0
            .solve_content_parts(id, world, bounds, content, writing)
    }

    pub fn leading_parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
    ) -> Option<crate::layout_engine::parts::LeadingParts> {
        self.0.leading_parts(id, world)
    }

    pub fn node_text_max_width(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        layout: LayoutBox,
        available_width: f32,
        available_height: f32,
    ) -> Option<f32> {
        self.0
            .node_text_max_width(id, world, layout, available_width, available_height)
    }

    pub(crate) fn replaced_by(
        &self,
        world: &mut crate::UiWorld,
        id: StableNodeId,
        next: Option<&WidgetVisualHandle>,
    ) -> VisualReplace {
        self.0.replaced_by(world, id, next)
    }

    pub(crate) fn introduced(&self, world: &mut crate::UiWorld, id: StableNodeId) -> VisualReplace {
        self.0.introduced(world, id)
    }

    pub(crate) fn retained_text(&self) -> RetainedText {
        self.0.retained_text()
    }

    /// Whether `other` is the same concrete visual type.
    pub(crate) fn same_type(&self, other: &Self) -> bool {
        self.0.as_any().type_id() == other.0.as_any().type_id()
    }

    pub fn text_visual_key(&self) -> Option<(std::any::TypeId, u64)> {
        self.0.text_visual_key()
    }

    pub fn is_document_select_target(&self) -> bool {
        self.0.is_document_select_target()
    }

    pub fn offsets_overflowing_inline_text(&self) -> bool {
        self.0.offsets_overflowing_inline_text()
    }

    pub fn tracks_text_content_part_budget(&self) -> bool {
        self.0.tracks_text_content_part_budget()
    }

    pub fn caps_control_text(&self) -> bool {
        self.0.caps_control_text()
    }

    pub fn content_layout_changed(&self, prev: Option<&WidgetVisualHandle>) -> bool {
        self.0
            .content_layout_changed(prev.map(|handle| handle.0.as_any()))
    }

    pub fn clearing_changes_content_layout(&self) -> bool {
        self.0.clearing_changes_content_layout()
    }

    pub fn invalidates_node_text_constraint(&self) -> bool {
        self.0.invalidates_node_text_constraint()
    }

    pub fn parts_placement_only(&self, prev: &WidgetVisualHandle) -> bool {
        self.0.parts_placement_only(prev.0.as_any())
    }

    pub fn advance_loading_phase(&self, phase: f32) -> Option<WidgetVisualHandle> {
        self.0.advance_loading_phase(phase)
    }

    pub fn overlay_mount(&self) -> Option<nana_ui_core::OverlayMount> {
        self.0.overlay_mount()
    }

    pub fn paint_depends_on_child(&self, child: StableNodeId) -> bool {
        self.0.paint_depends_on_child(child)
    }

    pub fn paint_depends_on_placement(&self) -> bool {
        self.0.paint_depends_on_placement()
    }

    pub fn presentation_pivot(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        bounds: LayoutBox,
    ) -> Option<[f32; 2]> {
        self.0.presentation_pivot(id, world, bounds)
    }

    pub fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        self.0.theme_dependency_mask()
    }

    /// Projects paint operations in node-local coordinates.
    pub fn paint(&self, ctx: &WidgetPaintCtx<'_>) -> WidgetPaintOutput {
        let mut out = self.0.paint(ctx);
        #[cfg(debug_assertions)]
        if let Some(slot) = out.first_duplicate_slot() {
            let visual = format!("{:?}", self.0);
            let name = visual.split([' ', '{', '(']).next().unwrap_or_default();
            panic!(
                "{name} painted slot {slot:#x} twice: the scene keeps one primitive per slot, \
                 so the later op silently replaces the earlier one"
            );
        }
        out.role = self.0.role();
        out
    }
}

impl PartialEq for WidgetVisualHandle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.dyn_eq(other.0.as_any())
    }
}

/// Projects a [`ComponentTextRegion`] into a standard single-line widget text op.
pub fn widget_text_region(
    region: &ComponentTextRegion,
    horizontal_alignment: TextHorizontalAlignment,
    ellipsis: bool,
) -> WidgetText {
    WidgetText {
        bounds: region.bounds,
        content: region.content.clone(),
        color: region.color,
        font_size: region.font_size,
        font_weight: region.font_weight,
        horizontal_alignment,
        vertical_alignment: TextVerticalAlignment::Center,
        ellipsis,
        wrap: false,
        max_lines: None,
        italic: None,
        underline: None,
        line_through: None,
        preserve_lines: None,
        line_height: None,
        tabular_nums: false,
        ..Default::default()
    }
}

/// Tight bounding box enclosing all rectangles in `rects`, or an empty zero box.
pub fn union_layout_rects(rects: &[LayoutBox]) -> LayoutBox {
    let mut iter = rects.iter().copied();
    let Some(first) = iter.next() else {
        return LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        };
    };
    iter.fold(first, |acc, rect| {
        let x = acc.x.min(rect.x);
        let y = acc.y.min(rect.y);
        let right = (acc.x + acc.width).max(rect.x + rect.width);
        let bottom = (acc.y + acc.height).max(rect.y + rect.height);
        LayoutBox {
            x,
            y,
            width: (right - x).max(0.0),
            height: (bottom - y).max(0.0),
        }
    })
}

/// Validates theme focus-ring stroke width and offset against finite non-negative bounds.
pub fn focus_ring_stroke(ring: nana_ui_core::FocusRingMetrics) -> (f32, f32) {
    let valid = |value: f32, fallback: f32| {
        if value.is_finite() && value >= 0.0 {
            value
        } else {
            fallback
        }
    };
    (
        valid(ring.width, nana_ui_core::FOCUS_RING_METRICS.width),
        valid(ring.offset, nana_ui_core::FOCUS_RING_METRICS.offset),
    )
}

/// Emits the three concentric contrast-ring strokes starting at `first_slot`.
pub fn push_contrast_ring_quads(
    out: &mut WidgetPaintOutput,
    first_slot: u64,
    rect: LayoutBox,
    ring: crate::ContrastRing,
) {
    let edge = nana_ui_core::HAIRLINE;
    let band = nana_ui_core::space::XXS;
    let inset = |rect: LayoutBox, by: f32| LayoutBox {
        x: rect.x + by,
        y: rect.y + by,
        width: (rect.width - by * 2.0).max(0.0),
        height: (rect.height - by * 2.0).max(0.0),
    };
    for (offset, rect, color, width) in [
        (0_u64, rect, ring.edge, edge),
        (1, inset(rect, edge), ring.ring, band),
        (2, inset(rect, edge + band), ring.edge, edge),
    ] {
        out.push(
            first_slot + offset,
            WidgetPaintOp::Quad(WidgetQuad {
                rect,
                border: Some((color.into(), width)),
                corner_radius: [rect.width.max(rect.height) / 2.0; 4],
                ..WidgetQuad::default()
            }),
        );
    }
}

/// Emits a component image slot's round backdrop circle (`backdrop_slot`) and,
/// when non-empty, its cover-fit picture (`picture_slot`), transforming each
/// emitted [`WidgetTaggedOp`] (for example with `.with_floating_overlay()`).
pub fn push_component_image(
    out: &mut WidgetPaintOutput,
    backdrop_slot: u64,
    picture_slot: u64,
    image: &crate::ComponentImage,
    mut transform: impl FnMut(WidgetTaggedOp) -> WidgetTaggedOp,
) {
    let radius = [image.bounds.width.min(image.bounds.height) * 0.5; 4];
    out.push_tagged(transform(WidgetTaggedOp::new(
        backdrop_slot,
        WidgetPaintOp::Quad(WidgetQuad {
            rect: image.bounds,
            fill: Some(image.placeholder.into()),
            corner_radius: radius,
            ..WidgetQuad::default()
        }),
    )));
    if image.resource.is_empty() {
        return;
    }
    out.push_tagged(transform(WidgetTaggedOp::new(
        picture_slot,
        WidgetPaintOp::Image(WidgetImage {
            bounds: image.bounds,
            source: image.resource.to_resource(),
            fit: nana_ui_core::ContentFit::Cover,
            sampling: nana_ui_core::ImageSampling::default(),
            corner_radius: radius,
            opacity: 1.0,
        }),
    )));
}

#[cfg(test)]
mod contrast_edge_tests {
    use crate::{AppContext, Button, DocumentId, LayoutViewport, ListItem, StableNodeId};
    use nana_ui_core::{ButtonKind, SemanticColorRole, ThemeDefinition};

    #[test]
    fn a_fill_without_an_edge_is_outlined_only_under_system_high_contrast() {
        let document = DocumentId::new(1).unwrap();
        let mut context = AppContext::new();
        let mut theme = ThemeDefinition::NANA_LIGHT;
        let mut variant = theme.components.button.variant(ButtonKind::Subtle);
        variant.border = Some(None);
        theme.components.button = theme.components.button.with(ButtonKind::Subtle, variant);
        context.set_theme_definition(&theme.bump()).unwrap();
        let button = context
            .create_component(document, Button::new("Go").kind(ButtonKind::Subtle))
            .unwrap()
            .stable_id();
        let mut filled = ListItem::new("Filled");
        filled
            .style
            .set_background(Some(SemanticColorRole::Background));
        filled.style.set_border(None);
        let filled = context
            .create_component(document, filled)
            .unwrap()
            .stable_id();
        let mut bare = ListItem::new("Bare");
        bare.style.set_border(None);
        let bare = context
            .create_component(document, bare)
            .unwrap()
            .stable_id();
        context
            .layout_document(document, LayoutViewport::new(200.0, 200.0))
            .unwrap();
        let edge = |context: &AppContext, id: StableNodeId| {
            context
                .world()
                .widget_paint(id)
                .and_then(|paint| paint.root_surface.clone())
                .and_then(|surface| surface.border_color)
                .flatten()
                .is_some()
        };
        assert_eq!(
            [button, filled, bare].map(|id| edge(&context, id)),
            [false; 3]
        );
        context.set_high_contrast(true);
        assert_eq!(
            [button, filled, bare].map(|id| edge(&context, id)),
            [true, true, false]
        );
    }
}
