//! Component text primitives: editor scroll, select handles, text spans and
//! icon alignment beside text.

use super::*;

/// What of where a node stands its build read
/// ([`UiScene::icon_y_aligned_to_adjacent_text`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PlacementRead {
    None,
    /// Its own offset in its parent's coordinates.
    Offset,
    /// Where it stands on the page, or where another node does.
    Page,
}

pub(super) fn surface_corner_radii(
    style: &nana_ui_core::LayoutStyle,
    width: f32,
    height: f32,
) -> [f32; 4] {
    let mut radii = style.resolved_border_radii(width, height);
    if let Some(ClipPath::Inset(inset)) = style.paint.clip_path.as_ref() {
        let round = inset.resolve_round(width, height);
        if round > 0.0 {
            radii = radii.map(|radius| radius.max(round));
        }
    }
    radii
}

/// The node's text spans as they colour a run spelling `content`.
pub(super) fn scene_text_spans(
    node: &ExtractedNode,
    content: &str,
    spans: WidgetTextSpans,
) -> Vec<SceneTextSpan> {
    if spans == WidgetTextSpans::None || (node.text_spans.is_empty() && node.rich_text.is_none()) {
        return Vec::new();
    }
    // TextInput 主文本区域：span 由 extraction 按 TextInput 呈现内容
    // （折叠态经显示视图重投后的显示串）空间产出，直接按 content 校验
    // 边界。其余区域（行号标签、钉住行、Select 标题、普通文本节点等）
    // 不承载该空间，维持值空间等值守卫——内容与 span 空间不一致时整批
    // 丢弃。
    let editor_main_text = spans == WidgetTextSpans::Node;
    if !editor_main_text {
        let Some(source) = node.text.as_ref() else {
            return Vec::new();
        };
        if source.value != content {
            return Vec::new();
        }
    }
    let spans = node
        .text_spans
        .iter()
        .filter(|span| {
            span.start < span.end
                && span.end <= content.len()
                && content.is_char_boundary(span.start)
                && content.is_char_boundary(span.end)
        })
        .map(|span| SceneTextSpan {
            start: span.start,
            end: span.end,
            color: span.color,
        })
        .collect();
    rich_fill_spans(content, node.rich_text.as_ref(), spans)
}

impl UiScene {
    /// Whether a `#text` child is part of its parent's text, which the
    /// parent paints: the child then paints nothing.
    ///
    /// A parent with text paints all of it, so every `#text` child under
    /// it is part of that. So is every one under a visual that places
    /// none of its node's text ([`WidgetPaintOp::NodeText`]): such a
    /// visual draws what text its node holds itself, a dialog its body.
    /// The exception is a parent whose text is a title or label of its
    /// own beside its children ([`VisualRole::TITLE_TEXT`],
    /// [`VisualRole::TEXT_HOST`]): only the child spelling that text is
    /// it; the others are content and paint themselves.
    ///
    /// [`WidgetPaintOp::NodeText`]: nana_ui_runtime::scene_contract::WidgetPaintOp::NodeText
    pub(super) fn parent_already_paints_text(&self, node: &ExtractedNode) -> bool {
        if node
            .extracted_layout
            .is_some_and(|layout| layout.atomic_inline)
        {
            return false;
        }

        if !matches!(&*node.kind, NodeKind::Text) {
            return false;
        }
        let Some(parent) = node.parent.and_then(|id| self.nodes.get(&id)) else {
            return false;
        };
        let parent_text = parent.text.as_ref().filter(|text| !text.value.is_empty());
        let painted = match parent.widget_paint.as_deref() {
            Some(paint)
                if paint
                    .role
                    .intersects(VisualRole::TITLE_TEXT.union(VisualRole::TEXT_HOST)) =>
            {
                parent_text.is_some_and(|text| {
                    node.text
                        .as_ref()
                        .is_some_and(|own| own.value == text.value)
                })
            }
            Some(paint) if !paint.places_node_text() => true,
            _ => parent_text.is_some(),
        };
        painted
    }

    /// Compact leading glyphs share the parent (or own) text line-box center.
    ///
    /// The second half of the answer is what of where the node stands it
    /// read: nothing, its own offset in its parent's coordinates (it is built
    /// again when it is the root of a move, [`Self::offset_bound`]), or the
    /// page (when it or a box above it moves, [`Self::origin_bound`]).
    pub(super) fn icon_y_aligned_to_adjacent_text(
        &self,
        node: &KeptNode,
        icon_bounds: SceneRect,
        extent: f32,
    ) -> (f32, PlacementRead) {
        let geometric = icon_bounds.y + (icon_bounds.height - extent) / 2.0;
        if node.layout.height > extent + 0.5 || node.layout.width > extent + 0.5 {
            return (geometric, PlacementRead::None);
        }
        let host = if node
            .text
            .as_ref()
            .is_some_and(|text| !text.value.is_empty())
        {
            node
        } else {
            match node.parent.and_then(|id| self.nodes.get(&id)) {
                Some(parent)
                    if parent
                        .text
                        .as_ref()
                        .is_some_and(|text| !text.value.is_empty())
                        || parent
                            .widget_paint
                            .as_deref()
                            .is_some_and(|w| w.role.contains(VisualRole::TEXT_HOST)) =>
                {
                    parent
                }
                _ => return (geometric, PlacementRead::None),
            }
        };
        // In the space the host's record is in.
        let mut text_box = host
            .widget_paint
            .as_deref()
            .filter(|w| w.role.contains(VisualRole::TEXT_HOST))
            .and_then(|w| w.node_text_box())
            .unwrap_or_else(|| Self::record_box(host));
        // Into this node's: a child measured from its parent stands at its
        // local box in the parent's coordinates, wherever the two stand.
        let mut read = PlacementRead::None;
        if host.id != node.id {
            if node.layout_frame == nana_ui_runtime::LayoutFrame::Parent
                && !record_on_page(host)
                && !record_on_page(node)
            {
                text_box.y -= node.local_layout.y;
                read = PlacementRead::Offset;
            } else {
                text_box.y += self.paint_origin(host)[1] - self.paint_origin(node)[1];
                read = PlacementRead::Page;
            }
        }
        let centered = matches!(
            host.source_style.text_vertical_alignment,
            TextVerticalAlignment::Center
        );
        (
            icon_y_on_text_glyph_center(
                text_box.y,
                text_box.height,
                host.style.font_size,
                host.style.line_height,
                centered,
                extent,
            ),
            read,
        )
    }
}
