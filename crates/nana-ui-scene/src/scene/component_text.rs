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
    /// [`WidgetPaintOp::NodeText`]: nana_ui_scene_ir::WidgetPaintOp::NodeText
    pub(super) fn parent_already_paints_text(&self, node: &SceneNodeMeta) -> bool {
        if node.flags.contains(NodeMetaFlags::ATOMIC_INLINE) {
            return false;
        }

        if !node.flags.contains(NodeMetaFlags::IS_TEXT_NODE) {
            return false;
        }
        let Some(parent) = node.parent.and_then(|id| self.nodes.get(&id)) else {
            return false;
        };
        let parent_has_text = parent.flags.contains(NodeMetaFlags::HAS_TEXT);
        if parent
            .flags
            .contains(NodeMetaFlags::ROLE_TITLE_OR_TEXT_HOST)
        {
            parent_has_text
                && node.flags.contains(NodeMetaFlags::HAS_TEXT)
                && parent.text_hash == node.text_hash
        } else if !parent.flags.contains(NodeMetaFlags::PLACES_NODE_TEXT) {
            true
        } else {
            parent_has_text
        }
    }

    pub(super) fn icon_y_aligned_to_adjacent_text(
        &mut self,
        node: &SceneNodeMeta,
        icon_bounds: SceneRect,
        extent: f32,
    ) -> (f32, PlacementRead) {
        let geometric = icon_bounds.y + (icon_bounds.height - extent) / 2.0;
        if node.layout.height > extent + 0.5 || node.layout.width > extent + 0.5 {
            return (geometric, PlacementRead::None);
        }
        let parent = node.parent.and_then(|id| self.nodes.get(&id)).cloned();
        let host = if node.flags.contains(NodeMetaFlags::HAS_TEXT) {
            node
        } else {
            match parent.as_deref() {
                Some(parent)
                    if parent.flags.contains(NodeMetaFlags::HAS_TEXT)
                        || parent.flags.contains(NodeMetaFlags::ROLE_TEXT_HOST) =>
                {
                    parent
                }
                _ => return (geometric, PlacementRead::None),
            }
        };
        let mut text_box = host
            .widget_meta()
            .filter(|w| w.role.contains(VisualRole::TEXT_HOST))
            .and_then(|w| w.node_text_box)
            .unwrap_or_else(|| Self::record_box(host));
        let mut read = PlacementRead::None;
        if host.id != node.id {
            if node.layout_frame == LayoutFrame::Parent
                && !record_on_page(host)
                && !record_on_page(node)
            {
                text_box.y -= node.effective_local_layout().y;
                read = PlacementRead::Offset;
            } else {
                text_box.y +=
                    self.rebuild_paint_origin(host)[1] - self.rebuild_paint_origin(node)[1];
                read = PlacementRead::Page;
            }
        }
        let centered = host.flags.contains(NodeMetaFlags::TEXT_V_CENTER);
        (
            icon_y_on_text_glyph_center(
                text_box.y,
                text_box.height,
                host.font_size,
                host.line_height,
                centered,
                extent,
            ),
            read,
        )
    }
}
