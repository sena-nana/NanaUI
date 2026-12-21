//! Extracted retained-node snapshots, incremental move deltas, and reuse contracts.

use std::sync::Arc;

use nana_ui_core::LayoutStyle;

use crate::{
    ComputedStyle, ExtractedLayout, ExtractedStyle, LayoutBox, LayoutFrame, NodeKind,
    PaintRecording, RetainedTextLayout, SceneGpuNode, ScrollOffset, StableNodeId, TextContent,
    TextMetrics, WidgetPaintOutput,
};

/// What a rich text editor draws over its own text, in byte offsets of
/// the text the node shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RichEditorMarks {
    pub selection: std::ops::Range<usize>,
    pub caret: Option<usize>,
    pub show_editor_objects: bool,
}

/// Where a node or floating overlay surface mounts visually in the scene tree.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum VisualParent {
    #[default]
    Root,
    TopLayer,
    Modal(StableNodeId),
    Node(StableNodeId),
    Overlay(StableNodeId),
}

/// Whether a box with `layout` and its own `z_index` forms a paint stacking context.
pub fn forms_stacking_context(layout: &LayoutStyle, z_index: i32) -> bool {
    layout.creates_paint_stacking_context() || z_index != 0
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExtractedCompositor {
    pub bindings: Vec<nana_ui_core::motion::MotionTrackId>,
    pub request_layer: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DropHoverOverlay {
    pub fill: [f32; 4],
    pub border: [f32; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedTextSpan {
    pub start: usize,
    pub end: usize,
    pub color: nana_ui_core::PaintColor,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedNode {
    pub extracted_layout: Option<ExtractedLayout>,
    pub id: StableNodeId,
    pub kind: Arc<NodeKind>,
    pub parent: Option<StableNodeId>,
    pub visual_parent: Option<VisualParent>,
    pub overlay_visual_parent: Option<VisualParent>,
    pub children: Arc<Vec<StableNodeId>>,
    pub layout: LayoutBox,
    pub local_layout: LayoutBox,
    pub layout_frame: LayoutFrame,
    pub scroll_offset: ScrollOffset,
    pub source_style: ExtractedStyle,
    pub style: Arc<ComputedStyle>,
    pub text: Option<TextContent>,
    pub text_metrics: Option<TextMetrics>,
    pub text_layout: Option<RetainedTextLayout>,
    pub text_preserve_lines: bool,
    pub z_index: i32,
    pub focused: bool,
    pub editable: bool,
    pub text_spans: Vec<ExtractedTextSpan>,
    pub rich_text: Option<nana_ui_core::RichText>,
    pub rich_editor: Option<RichEditorMarks>,
    pub glyph_presentation: Option<nana_ui_core::GlyphPresentation>,
    pub chrome_radii: nana_ui_core::ChromeRadii,
    pub custom_render: Option<SceneGpuNode>,
    pub drop_hover: Option<DropHoverOverlay>,
    pub document_text_selection: Vec<LayoutBox>,
    pub document_text_selection_color: [f32; 4],
    pub compositor: ExtractedCompositor,
    pub custom_paint: Option<Arc<PaintRecording>>,
    pub widget_paint: Option<Arc<WidgetPaintOutput>>,
}

impl ExtractedNode {
    /// Compare every field except [`Self::children`] without cloning `self`.
    pub fn eq_ignoring_children(&self, other: &Self) -> bool {
        let Self {
            extracted_layout,
            id,
            kind,
            parent,
            visual_parent,
            overlay_visual_parent,
            children: _,
            layout,
            local_layout,
            layout_frame,
            scroll_offset,
            source_style,
            style,
            text,
            text_metrics,
            text_layout,
            text_preserve_lines,
            z_index,
            focused,
            editable,
            text_spans,
            rich_text,
            rich_editor,
            glyph_presentation,
            chrome_radii,
            custom_render,
            drop_hover,
            document_text_selection,
            document_text_selection_color,
            compositor,
            custom_paint,
            widget_paint,
        } = self;
        *extracted_layout == other.extracted_layout
            && *id == other.id
            && *kind == other.kind
            && *parent == other.parent
            && *visual_parent == other.visual_parent
            && *overlay_visual_parent == other.overlay_visual_parent
            && *layout == other.layout
            && *local_layout == other.local_layout
            && *layout_frame == other.layout_frame
            && *scroll_offset == other.scroll_offset
            && *source_style == other.source_style
            && *style == other.style
            && *text == other.text
            && *text_metrics == other.text_metrics
            && *text_layout == other.text_layout
            && *text_preserve_lines == other.text_preserve_lines
            && *z_index == other.z_index
            && *focused == other.focused
            && *editable == other.editable
            && *text_spans == other.text_spans
            && *rich_text == other.rich_text
            && *rich_editor == other.rich_editor
            && *glyph_presentation == other.glyph_presentation
            && *chrome_radii == other.chrome_radii
            && *custom_render == other.custom_render
            && *drop_hover == other.drop_hover
            && *document_text_selection == other.document_text_selection
            && *document_text_selection_color == other.document_text_selection_color
            && *compositor == other.compositor
            && *custom_paint == other.custom_paint
            && *widget_paint == other.widget_paint
    }

    /// Compare every field except placement (`layout`, `local_layout`, `layout_frame`, `extracted_layout`).
    pub fn eq_ignoring_placement(&self, other: &Self) -> bool {
        let Self {
            extracted_layout: _,
            id,
            kind,
            parent,
            visual_parent,
            overlay_visual_parent,
            children,
            layout: _,
            local_layout: _,
            layout_frame: _,
            scroll_offset,
            source_style,
            style,
            text,
            text_metrics,
            text_layout,
            text_preserve_lines,
            z_index,
            focused,
            editable,
            text_spans,
            rich_text,
            rich_editor,
            glyph_presentation,
            chrome_radii,
            custom_render,
            drop_hover,
            document_text_selection,
            document_text_selection_color,
            compositor,
            custom_paint,
            widget_paint,
        } = self;
        *id == other.id
            && *kind == other.kind
            && *parent == other.parent
            && *visual_parent == other.visual_parent
            && *overlay_visual_parent == other.overlay_visual_parent
            && *children == other.children
            && *scroll_offset == other.scroll_offset
            && *source_style == other.source_style
            && *style == other.style
            && *text == other.text
            && *text_metrics == other.text_metrics
            && *text_layout == other.text_layout
            && *text_preserve_lines == other.text_preserve_lines
            && *z_index == other.z_index
            && *focused == other.focused
            && *editable == other.editable
            && *text_spans == other.text_spans
            && *rich_text == other.rich_text
            && *rich_editor == other.rich_editor
            && *glyph_presentation == other.glyph_presentation
            && *chrome_radii == other.chrome_radii
            && *custom_render == other.custom_render
            && *drop_hover == other.drop_hover
            && *document_text_selection == other.document_text_selection
            && *document_text_selection_color == other.document_text_selection_color
            && *compositor == other.compositor
            && *custom_paint == other.custom_paint
            && *widget_paint == other.widget_paint
    }
}

/// A node layout only moved since the renderer's last extraction.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedMove {
    pub id: StableNodeId,
    pub layout: LayoutBox,
    pub local_layout: LayoutBox,
    pub layout_frame: LayoutFrame,
    pub extracted_layout: Option<ExtractedLayout>,
}

/// Consecutive siblings that layout moved by one exact parent-relative
/// translation without changing their own size, frame or result.
///
/// `id` names one Run membership over the lifetime of the scene stream. A
/// steady update carries the same ordered `members` and only changes `delta`.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedMoveRun {
    pub id: u64,
    pub members: Arc<[StableNodeId]>,
    pub delta: [f32; 2],
}

/// Minimal floating-overlay geometry retained by a scene consumer for reuse
/// checks across layout moves, without retaining [`ExtractedNode`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SceneReuseOverlay {
    AttachedPopupSurface(Option<LayoutBox>),
    EditorPopupPanels(Option<[Option<LayoutBox>; 3]>),
}

/// Reuse hint returned by a scene consumer to `UiWorld::extract_nodes_reusing`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SceneReuseInfo<'a> {
    pub overlay: Option<SceneReuseOverlay>,
    /// Optional full record attached only by verification harnesses (`layout-verify` / tests).
    pub audit_record: Option<&'a ExtractedNode>,
}

impl<'a> SceneReuseInfo<'a> {
    pub const fn from_overlay(overlay: Option<SceneReuseOverlay>) -> Self {
        Self {
            overlay,
            audit_record: None,
        }
    }

    pub fn from_extracted(node: &'a ExtractedNode) -> Self {
        let overlay = node.widget_paint.as_deref().and_then(|paint| {
            let ov = paint.floating_overlay.as_ref()?;
            match ov.kind {
                crate::WidgetFloatingOverlayKind::TriggeredSurface => None,
                crate::WidgetFloatingOverlayKind::AttachedPopup => Some(
                    SceneReuseOverlay::AttachedPopupSurface(paint.attached_popup_surface()),
                ),
                crate::WidgetFloatingOverlayKind::EditorPopup => Some(
                    SceneReuseOverlay::EditorPopupPanels(paint.editor_popup_panels()),
                ),
            }
        });
        Self {
            overlay,
            audit_record: Some(node),
        }
    }
}
