//! Node-local widget paint output IR and visual role metadata.

use std::sync::Arc;

use nana_ui_core::PaintColor;

use crate::{
    LayoutBox, LineCap, PaintRecording, SceneGpuNode, StableNodeId, TextHorizontalAlignment,
    TextValue, TextVerticalAlignment,
};

pub const MENU_OVERLAY_Z_INDEX: i32 = 1_000;
pub const TOP_LAYER_Z_INDEX: i32 = 100_000;

#[derive(Debug, Clone, PartialEq)]
pub struct ComponentTextRegion {
    pub bounds: LayoutBox,
    pub content: TextValue,
    pub color: Option<PaintColor>,
    pub font_size: f32,
    pub font_weight: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComponentElevation {
    pub color: PaintColor,
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur_radius: f32,
    pub spread_radius: f32,
    pub inset: bool,
}

impl ComponentElevation {
    pub fn from_shadow(shadow: nana_ui_core::ShadowToken) -> Self {
        Self {
            color: PaintColor::srgb(shadow.color.as_rgba_array()),
            offset_x: shadow.offset_x,
            offset_y: shadow.offset_y,
            blur_radius: shadow.blur_radius,
            spread_radius: shadow.spread_radius,
            inset: shadow.inset,
        }
    }

    pub fn surface_shadow(theme_mode: nana_ui_core::ThemeAppearance) -> Self {
        Self::from_shadow(
            nana_ui_core::EffectTokens::for_appearance(theme_mode)
                .shadow(nana_ui_core::ElevationRole::Surface),
        )
    }

    pub fn from_box_shadow(shadow: nana_ui_core::BoxShadowSpec) -> Self {
        Self {
            color: shadow.color,
            offset_x: shadow.offset_x,
            offset_y: shadow.offset_y,
            blur_radius: shadow.blur_radius,
            spread_radius: shadow.spread_radius,
            inset: shadow.inset,
        }
    }
}

/// Bitmask describing framework-visible structural roles of a widget visual.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct VisualRole(u32);

impl VisualRole {
    pub const NONE: Self = Self(0);
    pub const SCROLL_CONTAINER: Self = Self(1 << 0);
    pub const SCROLLBAR_CHROME: Self = Self(1 << 1);
    pub const MENU_SURFACE: Self = Self(1 << 2);
    pub const MODAL_FRAME: Self = Self(1 << 3);
    pub const TEXT_INPUT: Self = Self(1 << 4);
    pub const MENU_ROOM: Self = Self(1 << 5);
    pub const TITLE_TEXT: Self = Self(1 << 6);
    pub const VIRTUAL_NODES: Self = Self(1 << 7);
    pub const READS_PAGE: Self = Self(1 << 8);
    pub const CLIPS_DESCENDANTS: Self = Self(1 << 9);
    pub const OWNS_INTRINSIC_TEXT: Self = Self(1 << 10);
    pub const REPLACES_FLOW_CONTENT: Self = Self(1 << 11);
    pub const TEXT_HOST: Self = Self(1 << 12);
    pub const COMPACT_ICON: Self = Self(1 << 13);
    pub const HAS_OVERLAY_SLOTS: Self = Self(1 << 14);
    pub const DESCENDANT_ACTION_EFFECT: Self = Self(1 << 15);
    pub const SHOWN_SCROLLBAR: Self = Self(1 << 16);
    pub const HOVER_SURFACE: Self = Self(1 << 17);
    pub const HOVER_TRACKED_SURFACE: Self = Self(1 << 18);
    pub const OPEN_SURFACE: Self = Self(1 << 19);
    pub const LONE_TRAILING_SLOTS: Self = Self(1 << 20);
    /// While the pointer rests on the node, or the keyboard focus shows on
    /// it, a tooltip gives the whole of the single-line text it draws cut
    /// short. Nothing shows while all of it fits.
    pub const TELLS_CUT_TEXT: Self = Self(1 << 21);

    #[inline]
    pub const fn bits(self) -> u32 {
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

    #[inline]
    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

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

/// Overrides applied to the node's own `slot: 0` background/border/elevation surface.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WidgetRootSurface {
    pub background: Option<Option<PaintColor>>,
    pub border_color: Option<Option<PaintColor>>,
    pub border_width: Option<f32>,
    pub fallback_elevation: Option<ComponentElevation>,
}

/// What of the node's own `slot: 0` surface `UiScene` paints under a widget visual.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RootSurfacePaint {
    #[default]
    Style,
    CssOnly,
    None,
}

pub const SCROLLBAR_CHROME_SLOT_BASE: u64 = 0xFFFF_FFF8_u64 << 32;

pub const fn scrollbar_chrome_slot(index: u64) -> u64 {
    SCROLLBAR_CHROME_SLOT_BASE | index
}

pub const MODAL_SCRIM_SLOT: u64 = 10;
pub const TRIGGERED_OVERLAY_SURFACE_SLOT: u64 = 0xFFFF_FFE0_u64 << 32;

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
pub const CONTEXT_MENU_SCROLLBAR: u32 = 19;
/// A context menu's option backgrounds, one slot per option.
pub const CONTEXT_MENU_BACKGROUNDS: u32 = 25;
/// A context menu's option labels, one slot per option.
pub const CONTEXT_MENU_LABELS: u32 = 26;
/// A context menu's option icons, one slot per option.
pub const CONTEXT_MENU_ICONS: u32 = 27;

pub const TEXT_LINE_LABELS_NS: u32 = 1;
pub const TEXT_DIAGNOSTIC_MARKERS_NS: u32 = 2;
pub const TEXT_DIAGNOSTIC_LABELS_NS: u32 = 3;
pub const TEXT_ATOM_ICONS_NS: u32 = 4;
pub const TEXT_ATOM_LABELS_NS: u32 = 5;
pub const DOCUMENT_TEXT_SELECTION_NS: u32 = 6;
pub const TEXT_INLINE_OBJECTS_NS: u32 = 7;
pub const TEXT_EDITOR_CARET_NS: u32 = 8;

/// A tree view's row backgrounds, one slot per visible row.
pub const TREE_ROW_BACKGROUNDS_NS: u32 = 20;
/// A tree view's disclosure triangles, one slot per visible row.
pub const TREE_DISCLOSURES_NS: u32 = 21;
/// A tree view's row icons, one slot per visible row.
pub const TREE_ICONS_NS: u32 = 22;
/// A tree view's toggle columns, one slot per column of every visible row.
pub const TREE_TOGGLES_NS: u32 = 23;
/// A tree view's row labels, one slot per visible row.
pub const TREE_LABELS_NS: u32 = 24;

pub const SLOT_NAMESPACE_LAYERS: [(u32, u64); 14] = [
    (DOCUMENT_TEXT_SELECTION_NS, 1),
    (TEXT_DIAGNOSTIC_MARKERS_NS, 20),
    (TEXT_ATOM_ICONS_NS, 27),
    (TEXT_ATOM_LABELS_NS, 32),
    (TEXT_LINE_LABELS_NS, 40),
    (TEXT_DIAGNOSTIC_LABELS_NS, 58),
    // A tree view's rows: backgrounds under disclosures, under icons and
    // toggles, under labels, whatever the row count.
    (TREE_ROW_BACKGROUNDS_NS, 10),
    (TREE_DISCLOSURES_NS, 40),
    (TREE_ICONS_NS, 80),
    (TREE_TOGGLES_NS, 80),
    (TREE_LABELS_NS, 110),
    // A context menu's options: backgrounds under labels, under icons,
    // whatever the option count.
    (CONTEXT_MENU_BACKGROUNDS, 10),
    (CONTEXT_MENU_LABELS, 40),
    (CONTEXT_MENU_ICONS, 80),
];

pub const WIDGET_VECTOR_LAYER_BASE: u32 = 0xFFFF_FE00;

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

pub fn widget_collection_slot(namespace: u32, index: usize) -> u64 {
    debug_assert!(namespace != 0);
    (u64::from(namespace) << 32)
        | u64::from(u32::try_from(index).expect("primitive collection exceeds u32::MAX items"))
}

pub const fn is_select_menu_slot(slot: u64) -> bool {
    slot == SELECT_MENU_SURFACE_SLOT
        || (slot >> 32 >= SELECT_MENU_BACKGROUNDS as u64
            && slot >> 32 <= SELECT_MENU_SCROLLBAR as u64)
        || (slot >> 32 >= SELECT_MENU_IMAGE_BACKDROPS as u64
            && slot >> 32 <= SELECT_MENU_IMAGES as u64)
}

pub const EDITOR_COMPLETION_PANEL_SLOT: u64 = 90;
pub const EDITOR_HOVER_PANEL_SLOT: u64 = 120;
pub const EDITOR_SIGNATURE_PANEL_SLOT: u64 = 140;
const EDITOR_OVERLAY_LAST_SLOT: u64 = 145;

pub const fn is_editor_overlay_slot(slot: u64) -> bool {
    matches!(
        slot,
        EDITOR_COMPLETION_PANEL_SLOT..=EDITOR_OVERLAY_LAST_SLOT
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetFloatingOverlayKind {
    TriggeredSurface,
    AttachedPopup,
    EditorPopup,
}

impl WidgetFloatingOverlayKind {
    pub const fn is_attached_popup(self) -> bool {
        matches!(self, Self::AttachedPopup | Self::EditorPopup)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WidgetFloatingOverlay {
    pub kind: WidgetFloatingOverlayKind,
    pub overlay_mount: nana_ui_core::OverlayMount,
    pub trigger_content: Option<StableNodeId>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WidgetModalFrame {
    pub surface: LayoutBox,
    pub body: LayoutBox,
    pub body_root: Option<StableNodeId>,
}

pub fn is_floating_overlay_slot(paint: &WidgetPaintOutput, slot: u64) -> bool {
    match paint.floating_overlay.as_ref().map(|overlay| overlay.kind) {
        Some(WidgetFloatingOverlayKind::TriggeredSurface) => slot == TRIGGERED_OVERLAY_SURFACE_SLOT,
        Some(WidgetFloatingOverlayKind::AttachedPopup) => is_select_menu_slot(slot),
        Some(WidgetFloatingOverlayKind::EditorPopup) => is_editor_overlay_slot(slot),
        None => false,
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct WidgetPaintOutput {
    pub ops: Vec<WidgetTaggedOp>,
    pub role: VisualRole,
    pub root_paint: RootSurfacePaint,
    pub root_surface: Option<WidgetRootSurface>,
    pub presentation_pivot: Option<[f32; 2]>,
    pub floating_overlay: Option<WidgetFloatingOverlay>,
    pub modal_frame: Option<WidgetModalFrame>,
    pub drop_hover_clip: Option<LayoutBox>,
}

impl WidgetPaintOutput {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_node_text() -> Self {
        let mut out = Self::default();
        out.push(
            NODE_TEXT_SLOT,
            WidgetPaintOp::NodeText(WidgetNodeText::default()),
        );
        out
    }

    pub fn places_node_text(&self) -> bool {
        self.ops
            .iter()
            .any(|tagged| matches!(tagged.op, WidgetPaintOp::NodeText(_)))
    }

    pub fn node_text_box(&self) -> Option<LayoutBox> {
        self.ops.iter().find_map(|tagged| match &tagged.op {
            WidgetPaintOp::NodeText(WidgetNodeText {
                bounds: NodeTextBounds::At(bounds),
                ..
            }) => Some(*bounds),
            _ => None,
        })
    }

    fn quad_rect(&self, slot: u64) -> Option<LayoutBox> {
        self.ops
            .iter()
            .find_map(|tagged| (tagged.slot == slot).then_some(&tagged.op))
            .and_then(|op| match op {
                WidgetPaintOp::Quad(quad) => Some(quad.rect),
                _ => None,
            })
    }

    pub fn attached_popup_surface(&self) -> Option<LayoutBox> {
        match self.floating_overlay?.kind {
            WidgetFloatingOverlayKind::AttachedPopup => self.quad_rect(SELECT_MENU_SURFACE_SLOT),
            _ => None,
        }
    }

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

    pub fn paints_custom_render(&self) -> bool {
        self.ops
            .iter()
            .any(|tagged| matches!(tagged.op, WidgetPaintOp::CustomGpu { .. }))
    }

    pub fn push(&mut self, slot: u64, op: WidgetPaintOp) {
        self.ops.push(WidgetTaggedOp::new(slot, op));
    }

    pub fn push_tagged(&mut self, tagged: WidgetTaggedOp) {
        self.ops.push(tagged);
    }

    /// The first slot two ops share, if any. The scene keys a node's
    /// primitives by slot, so a repeated slot drops all but the last op:
    /// a collection must take its slots from a namespace of its own
    /// ([`widget_collection_slot`]) rather than a fixed base plus index.
    ///
    /// A [`WidgetPaintOp::Vector`] is left out: the scene keys its
    /// primitives in a vector namespace of their own and reads its slot only
    /// as the layer to paint at, which it may share with an op of that slot.
    #[must_use]
    pub fn first_duplicate_slot(&self) -> Option<u64> {
        let mut seen = std::collections::HashSet::with_capacity(self.ops.len());
        self.ops
            .iter()
            .filter(|tagged| !matches!(tagged.op, WidgetPaintOp::Vector { .. }))
            .map(|tagged| tagged.slot)
            .find(|slot| !seen.insert(*slot))
    }
}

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

    pub fn with_z_offset(mut self, offset: i32) -> Self {
        self.z_offset = offset;
        self
    }

    pub fn with_min_z_index(mut self, min_z: i32) -> Self {
        self.min_z_index = Some(min_z);
        self
    }

    pub fn with_parent_clips(mut self) -> Self {
        self.use_parent_clips = true;
        self
    }

    pub fn with_extra_clip(mut self, clip: LayoutBox) -> Self {
        self.extra_clip = Some(clip);
        self
    }

    pub fn with_floating_overlay(mut self) -> Self {
        self.in_floating_overlay = true;
        self
    }

    pub fn with_rounded_extra_clip(mut self, clip: LayoutBox, radius: f32) -> Self {
        self.rounded_extra_clip = Some((clip, radius));
        self
    }

    pub fn with_opacity_multiplier(mut self, opacity: f32) -> Self {
        self.opacity_multiplier = opacity;
        self
    }

    pub fn with_local_translation(mut self, tx: f32, ty: f32) -> Self {
        self.local_translation = Some([tx, ty]);
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum WidgetPaintOp {
    Quad(WidgetQuad),
    QuadBatch(WidgetQuadBatch),
    Text(WidgetText),
    NodeText(WidgetNodeText),
    Icon(WidgetIcon),
    IconBatch {
        bounds: LayoutBox,
        rects: Arc<[LayoutBox]>,
        icon: nana_ui_core::Icon,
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
        node: SceneGpuNode,
    },
    FocusRing {
        bounds: LayoutBox,
        color: PaintColor,
        extra_outset: f32,
    },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct WidgetQuad {
    pub rect: LayoutBox,
    pub fill: Option<PaintColor>,
    pub border: Option<(PaintColor, f32)>,
    pub corner_radius: [f32; 4],
    pub elevation: Option<ComponentElevation>,
    pub use_parent_clips: bool,
    pub content_image: Option<nana_ui_core::BackgroundImage>,
    pub background_image: Option<nana_ui_core::BackgroundImage>,
    pub backdrop_blur: f32,
    pub outside_own_layer: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WidgetBatchColors {
    Uniform(PaintColor),
    Selection(PaintColor),
    PerQuad(Arc<[[f32; 4]]>),
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WidgetQuadBatch {
    pub bounds: LayoutBox,
    pub rects: Arc<[LayoutBox]>,
    pub colors: WidgetBatchColors,
    pub border: Option<(PaintColor, f32)>,
    pub corner_radius: [f32; 4],
}

pub const NODE_TEXT_SLOT: u64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum NodeTextBounds {
    #[default]
    ContentBox,
    At(LayoutBox),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NodeTextClip {
    #[default]
    None,
    OnOverflow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NodeTextAdopt {
    #[default]
    Always,
    WhenRich,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct WidgetNodeText {
    pub bounds: NodeTextBounds,
    pub clip: NodeTextClip,
    pub adopt: NodeTextAdopt,
    pub style: Option<Box<WidgetTextStyleOverride>>,
}

impl WidgetNodeText {
    pub fn at(bounds: LayoutBox) -> Self {
        Self {
            bounds: NodeTextBounds::At(bounds),
            ..Self::default()
        }
    }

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

#[derive(Debug, Clone, PartialEq)]
pub struct WidgetTextStyleOverride {
    pub color: Option<PaintColor>,
    pub font_size: f32,
    pub font_weight: Option<u16>,
    pub horizontal_alignment: TextHorizontalAlignment,
    pub vertical_alignment: TextVerticalAlignment,
    pub ellipsis: bool,
    pub wrap: bool,
    pub max_lines: Option<usize>,
    pub line_height: Option<Option<nana_ui_core::LineHeightSpec>>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WidgetTextInherit {
    #[default]
    Node,
    FontOnly,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WidgetTextSpans {
    #[default]
    NodeIfSameText,
    Node,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WidgetTextWriting {
    #[default]
    Node,
    Horizontal,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WidgetText {
    pub bounds: LayoutBox,
    pub content: TextValue,
    pub color: Option<PaintColor>,
    pub font_size: f32,
    pub font_weight: Option<u16>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetGlyph {
    Icon(nana_ui_core::Icon),
    Spinner { phase: u8 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct WidgetIcon {
    pub bounds: LayoutBox,
    pub glyph: WidgetGlyph,
    pub color: Option<PaintColor>,
    pub align_to_adjacent_text: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WidgetImage {
    pub bounds: LayoutBox,
    pub source: Arc<str>,
    pub fit: nana_ui_core::ContentFit,
    pub sampling: nana_ui_core::ImageSampling,
    pub corner_radius: [f32; 4],
    pub opacity: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WidgetStroke {
    pub points: Vec<[f32; 2]>,
    pub width: f32,
    pub color: PaintColor,
    pub cap: LineCap,
    pub dash: Option<Vec<f32>>,
    pub snap_hairline: bool,
}
