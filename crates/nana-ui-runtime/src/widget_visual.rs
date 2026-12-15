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

use crate::{
    ComponentElevation, ComponentTextRegion, ComputedStyle, LayoutBox, LineCap, NodeStyle,
    PaintRecording, SemanticColorRole, StableNodeId, TextHorizontalAlignment, TextValue,
    TextVerticalAlignment, UiWorld,
};

/// Renderer key used by [`crate::CustomRenderNode`] when a `ChartVisual`
/// forwards [`nana_ui_charts::ChartGpuPayload`] to `SceneWgpuPainter`.
pub const CHART_RENDERER: &str = "nana.chart";

trait CustomGpuPayloadData: Any + fmt::Debug + Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn dyn_eq(&self, other: &dyn Any) -> bool;
}

impl<T> CustomGpuPayloadData for T
where
    T: Any + fmt::Debug + PartialEq + Send + Sync + 'static,
{
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn dyn_eq(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<T>().is_some_and(|rhs| self == rhs)
    }
}

/// Type-erased, backend-neutral payload carried on [`crate::CustomRenderNode`]
/// so component crates (such as `nana-ui-charts`) never leak types into `nana-ui-scene`.
#[derive(Clone)]
pub struct CustomGpuPayload(Arc<dyn CustomGpuPayloadData>);

impl CustomGpuPayload {
    /// Wraps a typed payload in a shared, equality-comparable handle.
    pub fn new<T>(payload: T) -> Self
    where
        T: Any + fmt::Debug + PartialEq + Send + Sync + 'static,
    {
        Self(Arc::new(payload))
    }

    /// Downcasts the underlying payload to `T`.
    pub fn downcast_ref<T: 'static>(&self) -> Option<&T> {
        self.0.as_any().downcast_ref::<T>()
    }
}

impl fmt::Debug for CustomGpuPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl PartialEq for CustomGpuPayload {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.dyn_eq(other.0.as_any())
    }
}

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

/// Overrides applied to the node's own `slot: 0` background/border/elevation surface.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WidgetRootSurface {
    /// `None` keeps the node's own background; `Some(None)` paints none.
    pub background: Option<Option<PaintColor>>,
    /// `None` keeps the node's own border colour; `Some(None)` paints none.
    pub border_color: Option<Option<PaintColor>>,
    pub border_width: Option<f32>,
    pub fallback_elevation: Option<ComponentElevation>,
}

/// What of the node's own `slot: 0` surface `UiScene` paints under a
/// [`WidgetVisual`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RootSurfacePaint {
    /// The node's style background and border, and its CSS surface paint.
    #[default]
    Style,
    /// CSS surface paint and borders only: the automatic node-style
    /// background quad is left out.
    CssOnly,
    /// Nothing: the widget renders its own surface primitive.
    None,
}

/// Slot namespace reserved for [`ScrollView`] chrome overlays so bars sort above
/// container descendants.
pub const SCROLLBAR_CHROME_SLOT_BASE: u64 = 0xFFFF_FFF8_u64 << 32;

/// Tags one scrollbar chrome primitive slot (`0..=3`: H track/thumb, V track/thumb).
pub const fn scrollbar_chrome_slot(index: u64) -> u64 {
    SCROLLBAR_CHROME_SLOT_BASE | index
}

/// Slot reserved for modal scrim primitives whose opacity fades independently
/// of the modal card's compositor opacity layer.
pub const MODAL_SCRIM_SLOT: u64 = 10;

/// Slot reserved for a triggered overlay's floating surface wrapped around
/// viewport-fixed content above the page.
pub const TRIGGERED_OVERLAY_SURFACE_SLOT: u64 = 0xFFFF_FFE0_u64 << 32;

/// Popup menu surface slot (`Select`, `Dropdown`, `SearchDropdown`).
pub const SELECT_MENU_SURFACE_SLOT: u64 = 8;
pub const SELECT_MENU_BACKGROUNDS: u32 = 9;
pub const SELECT_MENU_MARKS: u32 = 10;
pub const SELECT_MENU_LABELS: u32 = 11;
pub const SELECT_MENU_HINTS: u32 = 12;
pub const SELECT_MENU_SCROLLBAR: u32 = 13;
pub const CONTEXT_MENU_HINTS: u32 = 14;
pub const CONTEXT_MENU_IMAGE_BACKDROPS: u32 = 15;
pub const CONTEXT_MENU_IMAGES: u32 = 16;
pub const SELECT_MENU_IMAGE_BACKDROPS: u32 = 17;
pub const SELECT_MENU_IMAGES: u32 = 18;

pub const TEXT_LINE_LABELS_NS: u32 = 1;
pub const TEXT_DIAGNOSTIC_MARKERS_NS: u32 = 2;
pub const TEXT_DIAGNOSTIC_LABELS_NS: u32 = 3;
pub const TEXT_ATOM_ICONS_NS: u32 = 4;
pub const TEXT_ATOM_LABELS_NS: u32 = 5;
/// `::selection` fills of document text: behind the glyphs, in a namespace
/// of their own so they cannot overwrite the node's other keys.
pub const DOCUMENT_TEXT_SELECTION_NS: u32 = 6;
/// Inline objects of a rich text node, one slot per object in text order.
pub const TEXT_INLINE_OBJECTS_NS: u32 = 7;
/// A rich text editor's caret, over its glyphs.
pub const TEXT_EDITOR_CARET_NS: u32 = 8;

/// The slot namespaces that paint at a fixed layer of their node instead of
/// at their own slot number, and that layer. The one table for it: a new
/// namespace that must sort among a node's fixed slots is added here.
pub const SLOT_NAMESPACE_LAYERS: [(u32, u64); 6] = [
    // Behind the glyphs (layer 2), above a custom-rendered backdrop (layer
    // 1, which the much larger slot breaks the tie with).
    (DOCUMENT_TEXT_SELECTION_NS, 1),
    (TEXT_DIAGNOSTIC_MARKERS_NS, 20),
    (TEXT_ATOM_ICONS_NS, 27),
    (TEXT_ATOM_LABELS_NS, 32),
    (TEXT_LINE_LABELS_NS, 40),
    (TEXT_DIAGNOSTIC_LABELS_NS, 58),
];

/// The layer of its node a primitive in `slot` paints at: a fixed slot is
/// its own layer, a vector layer namespace carries its layer, and the
/// namespaces in [`SLOT_NAMESPACE_LAYERS`] sit where the table says.
pub fn slot_paint_layer(slot: u64) -> u64 {
    let namespace = slot >> 32;
    let vector = u64::from(WIDGET_VECTOR_LAYER_BASE);
    if (vector..=vector | 0xFF).contains(&namespace) {
        return namespace & 0xFF;
    }
    SLOT_NAMESPACE_LAYERS
        .iter()
        .find(|(candidate, _)| u64::from(*candidate) == namespace)
        .map_or(slot, |(_, layer)| *layer)
}

/// Namespace base (`0xFFFF_FE00 | slot`) allowing a [`WidgetPaintOp::Vector`] in
/// slot `1..=255` to sort at its own fixed component slot layer.
pub const WIDGET_VECTOR_LAYER_BASE: u32 = 0xFFFF_FE00;

/// Packs an unbounded collection index into a scene slot under `namespace`.
pub fn widget_collection_slot(namespace: u32, index: usize) -> u64 {
    debug_assert!(namespace != 0);
    (u64::from(namespace) << 32)
        | u64::from(u32::try_from(index).expect("primitive collection exceeds u32::MAX items"))
}

/// Whether `slot` belongs to an attached popup menu (`SELECT_MENU_*` namespaces or surface slot).
pub const fn is_select_menu_slot(slot: u64) -> bool {
    slot == SELECT_MENU_SURFACE_SLOT
        || (slot >> 32 >= SELECT_MENU_BACKGROUNDS as u64
            && slot >> 32 <= SELECT_MENU_SCROLLBAR as u64)
        || (slot >> 32 >= SELECT_MENU_IMAGE_BACKDROPS as u64
            && slot >> 32 <= SELECT_MENU_IMAGES as u64)
}

/// The slot of the panel a text editor's completion popup is painted on.
/// The slots of what the popup holds follow it, up to the next panel's.
pub const EDITOR_COMPLETION_PANEL_SLOT: u64 = 90;
/// The slot of the panel a text editor's hover popup is painted on.
pub const EDITOR_HOVER_PANEL_SLOT: u64 = 120;
/// The slot of the panel a text editor's signature popup is painted on.
pub const EDITOR_SIGNATURE_PANEL_SLOT: u64 = 140;
/// The last slot an editor popup paints in.
const EDITOR_OVERLAY_LAST_SLOT: u64 = 145;

/// Whether `slot` belongs to an attached editor popup (`completion_popup`,
/// `hover_popup`, `signature_popup` in `TextInputVisual`).
pub const fn is_editor_overlay_slot(slot: u64) -> bool {
    matches!(
        slot,
        EDITOR_COMPLETION_PANEL_SLOT..=EDITOR_OVERLAY_LAST_SLOT
    )
}

/// Classification for floating overlay surfaces emitted by a [`WidgetVisual`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetFloatingOverlayKind {
    /// Node is the trigger while the overlay surface and non-trigger children float.
    TriggeredSurface,
    /// Inline trigger node with an attached floating popup list.
    AttachedPopup,
    /// Inline text editor with attached floating completion, hover, or signature popups.
    EditorPopup,
}

impl WidgetFloatingOverlayKind {
    /// Whether this overlay kind is an attached popup anchored to the node itself
    /// (`AttachedPopup` or `EditorPopup`).
    pub const fn is_attached_popup(self) -> bool {
        matches!(self, Self::AttachedPopup | Self::EditorPopup)
    }
}

/// Floating overlay routing metadata carried on [`WidgetPaintOutput`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WidgetFloatingOverlay {
    pub kind: WidgetFloatingOverlayKind,
    pub overlay_mount: nana_ui_core::OverlayMount,
    pub trigger_content: Option<StableNodeId>,
}

/// Modal frame surface/body clipping and scrim isolation metadata carried on [`WidgetPaintOutput`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WidgetModalFrame {
    pub surface: LayoutBox,
    pub body: LayoutBox,
    pub body_root: Option<StableNodeId>,
}

/// Whether `slot` belongs to the floating overlay layer of `paint`.
pub fn is_floating_overlay_slot(paint: &WidgetPaintOutput, slot: u64) -> bool {
    match paint.floating_overlay.as_ref().map(|overlay| overlay.kind) {
        Some(WidgetFloatingOverlayKind::TriggeredSurface) => slot == TRIGGERED_OVERLAY_SURFACE_SLOT,
        Some(WidgetFloatingOverlayKind::AttachedPopup) => is_select_menu_slot(slot),
        Some(WidgetFloatingOverlayKind::EditorPopup) => is_editor_overlay_slot(slot),
        None => false,
    }
}

/// Output produced by [`WidgetVisual::paint`] in node-local logical coordinates.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WidgetPaintOutput {
    /// What the visual paints. The node's own text is painted only where
    /// an op places it ([`WidgetPaintOp::NodeText`], or start from
    /// [`Self::with_node_text`]): an output with no such op paints none of
    /// it, and none of the node's `#text` children.
    pub ops: Vec<WidgetTaggedOp>,
    /// What the visual that painted this is to the framework
    /// ([`WidgetVisual::role`]), as it stood when it painted. Written by
    /// [`WidgetVisualHandle::paint`], not by the visual: `UiScene` reads
    /// from it that the output is on the page ([`VisualRole::READS_PAGE`]),
    /// that scrollbars paint over descendants
    /// ([`VisualRole::SCROLLBAR_CHROME`]), that descendants are clipped
    /// ([`VisualRole::CLIPS_DESCENDANTS`]) or replaced
    /// ([`VisualRole::REPLACES_FLOW_CONTENT`]), and that child icons align
    /// to this node's text ([`VisualRole::TEXT_HOST`]).
    pub role: VisualRole,
    /// What of the node's own root surface (`slot: 0`) `UiScene` paints.
    pub root_paint: RootSurfacePaint,
    pub root_surface: Option<WidgetRootSurface>,
    pub presentation_pivot: Option<[f32; 2]>,
    pub floating_overlay: Option<WidgetFloatingOverlay>,
    pub modal_frame: Option<WidgetModalFrame>,
    /// The box a drop-hover overlay on this node is cut to; `None` is the
    /// node's own clips. A text field gives the area its text is edited in.
    pub drop_hover_clip: Option<LayoutBox>,
}

impl WidgetPaintOutput {
    /// Creates an empty output. It paints none of the node's own text:
    /// see [`Self::with_node_text`].
    pub fn new() -> Self {
        Self::default()
    }

    /// An output that paints the node's own text where a node without a
    /// visual paints it: in its content box, at [`NODE_TEXT_SLOT`]. For a
    /// visual that draws beside or over its node's text and leaves the
    /// text itself to the node.
    pub fn with_node_text() -> Self {
        let mut out = Self::default();
        out.push(
            NODE_TEXT_SLOT,
            WidgetPaintOp::NodeText(WidgetNodeText::default()),
        );
        out
    }

    /// Whether the output places the node's own text
    /// ([`WidgetPaintOp::NodeText`]). Under a visual that places none of
    /// it, `UiScene` paints no `#text` child of the node either: the
    /// visual draws what text the node holds itself.
    pub fn places_node_text(&self) -> bool {
        self.ops
            .iter()
            .any(|tagged| matches!(tagged.op, WidgetPaintOp::NodeText(_)))
    }

    /// The box the output places the node's own text in, when it places it
    /// in one of its own ([`NodeTextBounds::At`]); `None` when it places
    /// it in the node's content box or not at all.
    pub fn node_text_box(&self) -> Option<LayoutBox> {
        self.ops.iter().find_map(|tagged| match &tagged.op {
            WidgetPaintOp::NodeText(WidgetNodeText {
                bounds: NodeTextBounds::At(bounds),
                ..
            }) => Some(*bounds),
            _ => None,
        })
    }

    /// The rectangle of the quad painted in `slot`, in the coordinates the
    /// output is in. `None` when nothing is painted there or what is painted
    /// there is not a quad.
    fn quad_rect(&self, slot: u64) -> Option<LayoutBox> {
        self.ops
            .iter()
            .find_map(|tagged| (tagged.slot == slot).then_some(&tagged.op))
            .and_then(|op| match op {
                WidgetPaintOp::Quad(quad) => Some(quad.rect),
                _ => None,
            })
    }

    /// Where the surface of the menu an [`AttachedPopup`] hangs from its
    /// node is painted, in the coordinates the output is in. `None` when
    /// the output's floating overlay is of another kind, or it paints no
    /// surface.
    ///
    /// A reader asking whether a menu still lands where a kept output has
    /// it reads this, and not the slot the surface is painted in.
    ///
    /// [`AttachedPopup`]: WidgetFloatingOverlayKind::AttachedPopup
    pub fn attached_popup_surface(&self) -> Option<LayoutBox> {
        match self.floating_overlay?.kind {
            WidgetFloatingOverlayKind::AttachedPopup => self.quad_rect(SELECT_MENU_SURFACE_SLOT),
            _ => None,
        }
    }

    /// Where the panels of the popups an [`EditorPopup`] hangs from its
    /// editor are painted, in the coordinates the output is in: the
    /// completion popup's, the hover popup's and the signature popup's, in
    /// that order, each `None` while that popup is closed. `None` when the
    /// output's floating overlay is of another kind.
    ///
    /// [`EditorPopup`]: WidgetFloatingOverlayKind::EditorPopup
    pub fn editor_popup_panels(&self) -> Option<[Option<LayoutBox>; 3]> {
        match self.floating_overlay?.kind {
            WidgetFloatingOverlayKind::EditorPopup => Some([
                self.quad_rect(EDITOR_COMPLETION_PANEL_SLOT),
                self.quad_rect(EDITOR_HOVER_PANEL_SLOT),
                self.quad_rect(EDITOR_SIGNATURE_PANEL_SLOT),
            ]),
            _ => None,
        }
    }

    /// Whether the output draws the node's custom render itself, with a
    /// [`WidgetPaintOp::CustomGpu`]: `UiScene` then leaves the automatic one
    /// at slot `1` out.
    pub fn paints_custom_render(&self) -> bool {
        self.ops
            .iter()
            .any(|tagged| matches!(tagged.op, WidgetPaintOp::CustomGpu { .. }))
    }

    /// Pushes a tagged paint operation in emission order.
    pub fn push(&mut self, slot: u64, op: WidgetPaintOp) {
        self.ops.push(WidgetTaggedOp::new(slot, op));
    }

    /// Pushes an already-configured [`WidgetTaggedOp`] in emission order.
    pub fn push_tagged(&mut self, tagged: WidgetTaggedOp) {
        self.ops.push(tagged);
    }
}

/// One node-local paint operation tagged with its scene primitive slot and placement modifiers.
#[derive(Debug, Clone, PartialEq)]
pub struct WidgetTaggedOp {
    pub slot: u64,
    pub op: WidgetPaintOp,
    pub z_offset: i32,
    pub min_z_index: Option<i32>,
    pub use_parent_clips: bool,
    pub extra_clip: Option<LayoutBox>,
    pub in_floating_overlay: bool,
    pub rounded_extra_clip: Option<(LayoutBox, f32)>,
    pub opacity_multiplier: f32,
    pub local_translation: Option<[f32; 2]>,
}

impl WidgetTaggedOp {
    /// Wraps `op` at `slot` with default placement and clipping.
    pub fn new(slot: u64, op: WidgetPaintOp) -> Self {
        Self {
            slot,
            op,
            z_offset: 0,
            min_z_index: None,
            use_parent_clips: false,
            extra_clip: None,
            in_floating_overlay: false,
            rounded_extra_clip: None,
            opacity_multiplier: 1.0,
            local_translation: None,
        }
    }

    /// Offsets this primitive's scene `z_index` relative to `node.z_index`.
    pub fn with_z_offset(mut self, offset: i32) -> Self {
        self.z_offset = offset;
        self
    }

    /// Clamps this primitive's scene `z_index` to at least `min_z`.
    pub fn with_min_z_index(mut self, min_z: i32) -> Self {
        self.min_z_index = Some(min_z);
        self
    }

    /// Emits this primitive under the node's parent clip chain instead of its own clips.
    pub fn with_parent_clips(mut self) -> Self {
        self.use_parent_clips = true;
        self
    }

    /// Appends a node-local axis-aligned clip rect to this primitive's clip chain.
    pub fn with_extra_clip(mut self, clip: LayoutBox) -> Self {
        self.extra_clip = Some(clip);
        self
    }

    /// Marks this primitive as part of the widget's floating overlay surface/layer.
    pub fn with_floating_overlay(mut self) -> Self {
        self.in_floating_overlay = true;
        self
    }

    /// Appends a rounded clip region (e.g. popup viewport inset from surface border).
    pub fn with_rounded_extra_clip(mut self, clip: LayoutBox, radius: f32) -> Self {
        self.rounded_extra_clip = Some((clip, radius));
        self
    }

    /// Multiplies the inherited primitive opacity by `opacity`.
    pub fn with_opacity_multiplier(mut self, opacity: f32) -> Self {
        self.opacity_multiplier = opacity;
        self
    }

    /// Applies a post-clip local translation `[tx, ty]` to the primitive transform.
    pub fn with_local_translation(mut self, tx: f32, ty: f32) -> Self {
        self.local_translation = Some([tx, ty]);
        self
    }
}

/// Core drawable primitive families accepted by `UiScene` from any [`WidgetVisual`].
#[derive(Debug, Clone, PartialEq)]
pub enum WidgetPaintOp {
    Quad(WidgetQuad),
    QuadBatch(WidgetQuadBatch),
    /// A string of the component's own. It never reads the node's retained
    /// text layout.
    Text(WidgetText),
    /// Where the node's own text goes. A node with a visual paints its
    /// text only where the visual places it with this.
    NodeText(WidgetNodeText),
    Icon(WidgetIcon),
    IconBatch {
        bounds: LayoutBox,
        rects: Arc<[LayoutBox]>,
        icon: nana_ui_core::Icon,
        /// `None` paints the glyphs black.
        color: Option<PaintColor>,
    },
    Image(WidgetImage),
    Stroke(WidgetStroke),
    Vector {
        bounds: LayoutBox,
        recording: Arc<PaintRecording>,
    },
    CustomGpu {
        bounds: LayoutBox,
        node: crate::CustomRenderNode,
    },
    FocusRing {
        bounds: LayoutBox,
        color: PaintColor,
        extra_outset: f32,
    },
}

/// Rectangle primitive with optional border, corners, and elevation.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WidgetQuad {
    pub rect: LayoutBox,
    pub fill: Option<PaintColor>,
    /// Colour and width.
    pub border: Option<(PaintColor, f32)>,
    pub corner_radius: [f32; 4],
    pub elevation: Option<ComponentElevation>,
    pub use_parent_clips: bool,
    pub content_image: Option<nana_ui_core::BackgroundImage>,
    pub background_image: Option<nana_ui_core::BackgroundImage>,
    pub backdrop_blur: f32,
    /// Painted outside the layer its node presents: the node's own fade,
    /// and the group that composites the rest of its paint, leave this quad
    /// out, and it shows by its own opacity under what the node inherits (a
    /// modal frame's scrim, which fades on a clock of its own while the
    /// frame's layer fades and moves the card).
    pub outside_own_layer: bool,
}

/// Color source for [`WidgetQuadBatch`].
#[derive(Debug, Clone, PartialEq)]
pub enum WidgetBatchColors {
    Uniform(PaintColor),
    /// A text selection's fill.
    Selection(PaintColor),
    /// One colour per rectangle; by contract resolved sRGB.
    PerQuad(Arc<[[f32; 4]]>),
    None,
}

/// Batched rectangle primitive sharing corner radius and optional border.
#[derive(Debug, Clone, PartialEq)]
pub struct WidgetQuadBatch {
    pub bounds: LayoutBox,
    pub rects: Arc<[LayoutBox]>,
    pub colors: WidgetBatchColors,
    pub border: Option<(PaintColor, f32)>,
    pub corner_radius: [f32; 4],
}

/// The slot a node's own glyph run is painted in.
pub const NODE_TEXT_SLOT: u64 = 2;

/// The box a [`WidgetNodeText`] lays the node's text out in.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum NodeTextBounds {
    /// The node's content box: its border box inside border and padding.
    #[default]
    ContentBox,
    /// A box in the node's own coordinates.
    At(LayoutBox),
}

/// Whether a styled [`WidgetNodeText`] is cut to its box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NodeTextClip {
    #[default]
    None,
    /// Cut to the box when the node's retained layout overflows it, or when
    /// the text is shaped without one.
    OnOverflow,
}

/// When a styled [`WidgetNodeText`] takes the node's retained text layout,
/// and with it every CSS text effect of the node, instead of shaping the
/// node's string by its own style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NodeTextAdopt {
    #[default]
    Always,
    /// Only when the node has rich text or child nodes.
    WhenRich,
}

/// Where a node's own text — its string and its retained layout — is
/// painted ([`WidgetPaintOp::NodeText`]).
///
/// With no `style` this is the node's text as the node itself lays it out
/// and styles it, with everything only a node's text has: rich span
/// backgrounds, the document selection, glyph presentation, a rich
/// editor's marks and inline objects. `clip` and `adopt` are not read. A
/// node takes one such placement.
///
/// With a `style` the component's typography replaces the node's and only
/// the glyph run is painted; `adopt` says when the node's retained layout
/// is used and `clip` whether the run is cut to its box.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WidgetNodeText {
    pub bounds: NodeTextBounds,
    pub clip: NodeTextClip,
    pub adopt: NodeTextAdopt,
    pub style: Option<Box<WidgetTextStyleOverride>>,
}

impl WidgetNodeText {
    /// The node's text in `bounds`, laid out and styled as the node's.
    pub fn at(bounds: LayoutBox) -> Self {
        Self {
            bounds: NodeTextBounds::At(bounds),
            ..Self::default()
        }
    }

    /// The op that paints `content` at `slot`: this placement when
    /// `content` is the node's text (`node_text`, from
    /// [`WidgetPaintCtx::node_text`]), else a run of the component's own
    /// with the same style, which reads nothing of the node's text.
    ///
    /// Only for a styled placement in a box: an unstyled one has no style
    /// to give the run.
    pub fn or_own(self, slot: u64, content: TextValue, node_text: Option<&str>) -> WidgetTaggedOp {
        if node_text == Some(content.as_str()) {
            return WidgetTaggedOp::new(slot, WidgetPaintOp::NodeText(self));
        }
        let bounds = match self.bounds {
            NodeTextBounds::At(bounds) => bounds,
            NodeTextBounds::ContentBox => LayoutBox::default(),
        };
        let style = self.style.map(|style| *style).unwrap_or_default();
        let op = WidgetTaggedOp::new(slot, WidgetPaintOp::Text(style.text(bounds, content)));
        match self.clip {
            NodeTextClip::OnOverflow => op.with_extra_clip(bounds),
            NodeTextClip::None => op,
        }
    }
}

/// The typography a styled [`WidgetNodeText`] paints the node's text in,
/// in place of the node's own. What it does not state — family, letter
/// spacing, decorations, italic, font features — stays the node's.
#[derive(Debug, Clone, PartialEq)]
pub struct WidgetTextStyleOverride {
    /// `None` is the node's text colour.
    pub color: Option<PaintColor>,
    pub font_size: f32,
    pub font_weight: Option<u16>,
    pub horizontal_alignment: TextHorizontalAlignment,
    pub vertical_alignment: TextVerticalAlignment,
    pub ellipsis: bool,
    pub wrap: bool,
    pub max_lines: Option<usize>,
    /// `None` is the node's line height; `Some(None)` is the font's.
    pub line_height: Option<Option<nana_ui_core::LineHeightSpec>>,
    /// `None` is what the node was measured with.
    pub preserve_lines: Option<bool>,
}

impl Default for WidgetTextStyleOverride {
    fn default() -> Self {
        let text = WidgetText::default();
        Self {
            color: text.color,
            font_size: text.font_size,
            font_weight: text.font_weight,
            horizontal_alignment: text.horizontal_alignment,
            vertical_alignment: text.vertical_alignment,
            ellipsis: text.ellipsis,
            wrap: text.wrap,
            max_lines: text.max_lines,
            line_height: text.line_height,
            preserve_lines: text.preserve_lines,
        }
    }
}

impl WidgetTextStyleOverride {
    /// A run of `content` in `bounds` with this style.
    pub fn text(&self, bounds: LayoutBox, content: TextValue) -> WidgetText {
        WidgetText {
            bounds,
            content,
            color: self.color,
            font_size: self.font_size,
            font_weight: self.font_weight,
            horizontal_alignment: self.horizontal_alignment,
            vertical_alignment: self.vertical_alignment,
            ellipsis: self.ellipsis,
            wrap: self.wrap,
            max_lines: self.max_lines,
            line_height: self.line_height,
            preserve_lines: self.preserve_lines,
            ..WidgetText::default()
        }
    }
}

/// What a [`WidgetText`] run takes from its node's text style beyond what
/// the run states itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WidgetTextInherit {
    /// Everything the run leaves open: family, line height, letter spacing,
    /// font features, OpenType settings, shadow, decorations, italic and
    /// the wrap break.
    #[default]
    Node,
    /// Family, line height and letter spacing only: text on a surface the
    /// node hangs over itself, which the node's decorations do not reach.
    FontOnly,
    /// Nothing: a glyph drawn as a mark, not as the node's text.
    None,
}

/// Which of its node's text spans a [`WidgetText`] run is coloured by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WidgetTextSpans {
    /// The node's spans when the run spells the node's text, else none.
    #[default]
    NodeIfSameText,
    /// The node's spans whatever the run spells: they were produced for
    /// this run's string, not the node's.
    Node,
    None,
}

/// The writing mode a [`WidgetText`] run is laid out in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WidgetTextWriting {
    /// The node's.
    #[default]
    Node,
    /// Horizontal, whatever the node's is.
    Horizontal,
}

/// Positioned text run primitive.
#[derive(Debug, Clone, PartialEq)]
pub struct WidgetText {
    pub bounds: LayoutBox,
    pub content: TextValue,
    /// `None` is the node's text colour.
    pub color: Option<PaintColor>,
    pub font_size: f32,
    pub font_weight: Option<u16>,
    /// `None` inherits the node's font family (unless `inherit == WidgetTextInherit::None`).
    pub font_family: Option<Arc<str>>,
    pub horizontal_alignment: TextHorizontalAlignment,
    pub vertical_alignment: TextVerticalAlignment,
    pub ellipsis: bool,
    pub wrap: bool,
    pub max_lines: Option<usize>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub line_through: Option<bool>,
    pub preserve_lines: Option<bool>,
    pub line_height: Option<Option<nana_ui_core::LineHeightSpec>>,
    pub tabular_nums: bool,
    pub rich_text: Option<nana_ui_core::RichText>,
    pub inherit: WidgetTextInherit,
    pub spans: WidgetTextSpans,
    pub writing: WidgetTextWriting,
}

impl Default for WidgetText {
    fn default() -> Self {
        Self {
            bounds: LayoutBox::default(),
            content: TextValue::from(""),
            color: None,
            font_size: nana_ui_core::TypographyTokens::DEFAULT.section,
            font_weight: None,
            font_family: None,
            horizontal_alignment: TextHorizontalAlignment::default(),
            vertical_alignment: TextVerticalAlignment::default(),
            ellipsis: false,
            wrap: false,
            max_lines: None,
            italic: None,
            underline: None,
            line_through: None,
            preserve_lines: None,
            line_height: None,
            tabular_nums: false,
            rich_text: None,
            inherit: WidgetTextInherit::default(),
            spans: WidgetTextSpans::default(),
            writing: WidgetTextWriting::default(),
        }
    }
}

/// Built-in vector glyph kind emitted by [`WidgetIcon`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetGlyph {
    Icon(nana_ui_core::Icon),
    Spinner { phase: u8 },
}

/// Positioned vector icon or spinner glyph.
#[derive(Debug, Clone, PartialEq)]
pub struct WidgetIcon {
    pub bounds: LayoutBox,
    pub glyph: WidgetGlyph,
    /// `None` is the node's text colour.
    pub color: Option<PaintColor>,
    /// When `true`, align Y vertically to the adjacent text glyph center on this node or its parent.
    pub align_to_adjacent_text: bool,
}

/// Positioned raster/component image primitive.
#[derive(Debug, Clone, PartialEq)]
pub struct WidgetImage {
    pub bounds: LayoutBox,
    pub source: Arc<str>,
    pub fit: nana_ui_core::ContentFit,
    pub sampling: nana_ui_core::ImageSampling,
    pub corner_radius: [f32; 4],
    pub opacity: f32,
}

/// Polyline stroke primitive in node-local coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct WidgetStroke {
    pub points: Vec<[f32; 2]>,
    pub width: f32,
    /// Painted from its sRGB projection.
    pub color: PaintColor,
    pub cap: LineCap,
    pub dash: Option<Vec<f32>>,
    /// When `true`, horizontal and vertical strokes snap to half-pixel device
    /// boundaries against the node's page origin.
    pub snap_hairline: bool,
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

    /// Code folds offered by an editor visual, if any.
    fn offered_code_folds(&self) -> Option<Arc<[crate::TextCodeFold]>> {
        None
    }

    /// Checks whether a cached floating overlay in `paint` still matches current geometry.
    fn keeps_floating_overlay(
        &self,
        _id: StableNodeId,
        _world: &UiWorld,
        _paint: &WidgetPaintOutput,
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
        _own_frame: bool,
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

/// What a visual is to the framework ([`WidgetVisual::role`]): a set of
/// roles layout, hit testing, text and accessibility ask about, whatever
/// component the visual belongs to. A visual answers for its current state,
/// so a role that holds only while a surface is open comes and goes with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct VisualRole(u32);

impl VisualRole {
    pub const NONE: Self = Self(0);
    /// The node is a scroll container whatever its `overflow` says.
    pub const SCROLL_CONTAINER: Self = Self(1 << 0);
    /// A scroll container whose bars can show: they paint over what it
    /// holds, and hit order cuts there.
    pub const SCROLLBAR_CHROME: Self = Self(1 << 1);
    /// A menu surface, closed or open: it places its items itself.
    pub const MENU_SURFACE: Self = Self(1 << 2);
    /// A modal frame: its children are placed by the modal slot contract
    /// and cut to its surface.
    pub const MODAL_FRAME: Self = Self(1 << 3);
    /// An editable text field.
    pub const TEXT_INPUT: Self = Self(1 << 4);
    /// An open list fitted to a room on the page, which a move above the
    /// node changes.
    pub const MENU_ROOM: Self = Self(1 << 5);
    /// The node's text is a header title: title typography, one line, no
    /// height of its own in the node's measure.
    pub const TITLE_TEXT: Self = Self(1 << 6);
    /// The visual projects virtual accessibility children under its node.
    pub const VIRTUAL_NODES: Self = Self(1 << 7);
    /// Deriving the visual's geometry reads page coordinates outside the
    /// node's own frame.
    pub const READS_PAGE: Self = Self(1 << 8);
    /// The visual clips the node's descendants to its layout bounds.
    pub const CLIPS_DESCENDANTS: Self = Self(1 << 9);
    /// The visual shapes and measures text of its own that sizes the node.
    pub const OWNS_INTRINSIC_TEXT: Self = Self(1 << 10);
    /// What the visual paints stands in for the node's in-flow descendants,
    /// which are not painted: a glyph in place of vector child markup.
    pub const REPLACES_FLOW_CONTENT: Self = Self(1 << 11);
    /// The node hosts text for the compact icons under it: a child icon
    /// that aligns to adjacent text aligns to where this node's text is
    /// placed, whether or not the node has text.
    pub const TEXT_HOST: Self = Self(1 << 12);
    /// Compact inline icon whose size tracks parent text constraints.
    pub const COMPACT_ICON: Self = Self(1 << 13);
    /// Modal/overlay frame whose slots are placed by `WidgetVisual::place_overlay_slots`.
    pub const HAS_OVERLAY_SLOTS: Self = Self(1 << 14);
    /// Visual applies descendant action effects (e.g. busy/danger confirm buttons).
    pub const DESCENDANT_ACTION_EFFECT: Self = Self(1 << 15);
    /// Scrollbar chrome is currently shown.
    pub const SHOWN_SCROLLBAR: Self = Self(1 << 16);
    /// Hover-card overlay surface.
    pub const HOVER_SURFACE: Self = Self(1 << 17);
    /// Hover-tracked surface (hover card or popover with hover bridge).
    pub const HOVER_TRACKED_SURFACE: Self = Self(1 << 18);
    /// Overlay surface is currently open.
    pub const OPEN_SURFACE: Self = Self(1 << 19);
    /// Visual hosts lone trailing/leading slots laid out beside content.
    pub const LONE_TRAILING_SLOTS: Self = Self(1 << 20);

    #[inline]
    pub(crate) const fn bits(self) -> u32 {
        self.0
    }

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether any role of `other` is held.
    #[inline]
    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    /// `role` when `held`, nothing otherwise.
    #[inline]
    pub const fn when(self, held: bool) -> Self {
        if held { self } else { Self::NONE }
    }
}

impl std::ops::BitOr for VisualRole {
    type Output = Self;

    #[inline]
    fn bitor(self, other: Self) -> Self {
        self.union(other)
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

    pub(crate) fn measure_replaced_content(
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

    pub fn offered_code_folds(&self) -> Option<Arc<[crate::TextCodeFold]>> {
        self.0.offered_code_folds()
    }

    pub fn keeps_floating_overlay(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        paint: &WidgetPaintOutput,
    ) -> bool {
        self.0.keeps_floating_overlay(id, world, paint)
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
        own_frame: bool,
    ) -> Option<crate::layout_engine::parts::ContentParts> {
        self.0
            .solve_content_parts(id, world, bounds, content, writing, own_frame)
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
pub(crate) fn widget_text_region(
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
#[cfg_attr(
    not(any(
        feature = "calendar",
        feature = "controls",
        feature = "graph-canvas",
        feature = "rich-text",
    )),
    allow(dead_code)
)]
pub(crate) fn union_layout_rects(rects: &[LayoutBox]) -> LayoutBox {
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
pub(crate) fn focus_ring_stroke(ring: nana_ui_core::FocusRingMetrics) -> (f32, f32) {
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
pub(crate) fn push_contrast_ring_quads(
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
pub(crate) fn push_component_image(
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
