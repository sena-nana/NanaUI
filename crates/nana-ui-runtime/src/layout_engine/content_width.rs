//! How wide a surface that takes its widest row has to be. The rows of a menu
//! fill its surface, so measuring them where they stand answers with the room
//! they were given; this asks what each of them needs instead.

use super::*;
use crate::FormattingContextKind;

/// Deeper than this inside the surface, a box counts at the width it measures.
const DEPTH: usize = 16;

/// Whether a box this wide takes what its container gives it.
fn fills(width: Option<LengthSpec>) -> bool {
    width.is_none_or(|width| {
        matches!(
            width,
            LengthSpec::Auto | LengthSpec::Fill | LengthSpec::Shrink | LengthSpec::MaxContent
        ) || width.is_full_percent_fill()
    })
}

/// The border-box width `id` needs for its content on unbroken lines. A box
/// that fills its container counts with its own content, down through the
/// rows and columns it holds; `room` is what anything else measures against,
/// and what a percentage reads.
#[allow(clippy::too_many_arguments)]
pub(super) fn needed_width(
    id: StableNodeId,
    room: Size,
    parent_direction: Option<FlexDirection>,
    viewport: LayoutViewport,
    parent_font_px: f32,
    nodes: &mut LayoutInputMap<'_>,
    cache: &mut PassIntrinsicCache,
    scope: Option<&ScopeContext<'_>>,
) -> Result<f32, UiWorldError> {
    let mut pass = NeededWidth {
        room,
        viewport,
        cache,
        scope,
    };
    pass.of(id, parent_direction, parent_font_px, nodes, 0)
}

struct NeededWidth<'p, 's, 'c> {
    room: Size,
    viewport: LayoutViewport,
    cache: &'p mut PassIntrinsicCache,
    scope: Option<&'s ScopeContext<'c>>,
}

impl NeededWidth<'_, '_, '_> {
    fn of(
        &mut self,
        id: StableNodeId,
        parent_direction: Option<FlexDirection>,
        parent_font_px: f32,
        nodes: &mut LayoutInputMap<'_>,
        depth: usize,
    ) -> Result<f32, UiWorldError> {
        let Some((node, _)) = nodes.get_with_facts(id)? else {
            return Ok(0.0);
        };
        let writing = node.writing;
        let children = Arc::clone(node.children);
        let Some(style) = nodes.style(id) else {
            return Ok(0.0);
        };
        let style = style.as_ref();
        if !fills(style.width) {
            return self.measured(id, None, parent_direction, parent_font_px, nodes);
        }
        let (flow, _) = collect_flow_children_reporting(&children, nodes, style)?;
        let context = establish_context(id, style, &flow, nodes);
        if flow.is_empty()
            || depth >= DEPTH
            || context.kind != FormattingContextKind::Flex
            || context.grid_2d
        {
            let mut own = style.clone();
            own.width = Some(LengthSpec::MaxContent);
            return self.measured(
                id,
                Some(Arc::new(own)),
                parent_direction,
                parent_font_px,
                nodes,
            );
        }
        let fonts = fonts_of(style, parent_font_px);
        let base = Some(self.room.width);
        let lengths = self.viewport.lengths();
        let direction = used_flow_direction(style, writing, false);
        let mut content = 0.0_f32;
        for &child in &flow {
            let width = self.of(child, Some(direction), fonts.element_px, nodes, depth + 1)?;
            let margin = child_margin_of(child, self.room.width, fonts.element_px, nodes);
            let width = width + margin.left + margin.right;
            content = match direction {
                FlexDirection::Row => content + width,
                FlexDirection::Column => content.max(width),
            };
        }
        if direction == FlexDirection::Row {
            let gap = style.main_gap_against_fonts(
                direction,
                gap_containing_block(style, self.room),
                lengths,
                fonts,
            );
            content += gap * (flow.len() - 1) as f32;
        }
        let padding = style.resolved_padding_against_fonts(base, lengths, fonts);
        let border = style.resolved_border_edges();
        let width = (content + padding.left + padding.right + border.left + border.right)
            .max(style.resolved_min_width_fonts(base, lengths, fonts));
        Ok(style
            .resolved_max_width_fonts(base, lengths, fonts)
            .map_or(width, |max| width.min(max)))
    }

    fn measured(
        &mut self,
        id: StableNodeId,
        style: Option<Arc<LayoutStyle>>,
        parent_direction: Option<FlexDirection>,
        parent_font_px: f32,
        nodes: &mut LayoutInputMap<'_>,
    ) -> Result<f32, UiWorldError> {
        Ok(measure_node(
            id,
            style,
            self.room,
            parent_direction,
            self.viewport,
            parent_font_px,
            nodes,
            self.cache,
            self.scope,
        )?
        .width)
    }
}
