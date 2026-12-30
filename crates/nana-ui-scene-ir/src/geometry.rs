//! Scene-level layout boxes, scroll metrics, layout frames, and sticky placement projection.

use nana_ui_core::{
    DisplaySpec, FontSizeContext, LayoutStyle, LengthSpec, LogicalBoxEdges, LogicalEdges,
    PaddingSpec, PositionSpec, shared::Shared,
};

use crate::{NodeMap, NodeSet, StableNodeId};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LayoutBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl LayoutBox {
    /// An empty box at `(x, y)`: a point to anchor to.
    pub fn point(x: f32, y: f32) -> Self {
        Self {
            x,
            y,
            ..Self::default()
        }
    }

    /// The x of the right edge.
    pub fn right(self) -> f32 {
        self.x + self.width
    }

    /// The y of the bottom edge.
    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    /// The smallest box that covers both.
    #[must_use]
    pub fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self {
            x,
            y,
            width: self.right().max(other.right()) - x,
            height: self.bottom().max(other.bottom()) - y,
        }
    }

    /// The overlap of both, `None` where they do not share an area.
    pub fn intersection(self, other: Self) -> Option<Self> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let width = self.right().min(other.right()) - x;
        let height = self.bottom().min(other.bottom()) - y;
        (width > 0.0 && height > 0.0).then_some(Self {
            x,
            y,
            width,
            height,
        })
    }

    /// Every edge moved `amount` inward (outward when negative); a side
    /// that would cross its opposite collapses to zero at the box's middle.
    #[must_use]
    pub fn inset(self, amount: f32) -> Self {
        let width = (self.width - 2.0 * amount).max(0.0);
        let height = (self.height - 2.0 * amount).max(0.0);
        Self {
            x: self.x + (self.width - width) * 0.5,
            y: self.y + (self.height - height) * 0.5,
            width,
            height,
        }
    }

    pub fn contains(self, x: f32, y: f32) -> bool {
        self.width > 0.0
            && self.height > 0.0
            && x >= self.x
            && y >= self.y
            && x < self.x + self.width
            && y < self.y + self.height
    }
}

/// Offsets a box by `origin`.
pub fn place_box(origin: [f32; 2], local: LayoutBox) -> LayoutBox {
    LayoutBox {
        x: origin[0] + local.x,
        y: origin[1] + local.y,
        ..local
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScrollOffset {
    pub x: f32,
    pub y: f32,
}

/// Derived scrollport and content extents in logical pixels. Absence means
/// the layout backend has not measured this scroll container yet.
///
/// A [`ScrollOffset`] is physical: the content is drawn translated by
/// `-offset`, and `0` shows the scrollport's own box. An axis whose start edge
/// is the right or the bottom (`direction: rtl`, `vertical-rl`'s block axis,
/// `*-reverse` flex) overflows toward the left or the top, so its offsets run
/// negative, from `origin_x` / `origin_y` up to `0` — CSSOM's negative
/// `scrollLeft` / `scrollTop`. Every other axis has an origin of `0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollMetrics {
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub content_width: f32,
    pub content_height: f32,
    /// Smallest reachable offset on each axis; never positive.
    pub origin_x: f32,
    pub origin_y: f32,
}

impl ScrollMetrics {
    /// How far fractional box sizes, added up in one order for a scrollport
    /// and in another for its content, may differ without anything overflowing.
    pub const ROUNDING: f32 = 0.01;

    /// The scrolling area (CSSOM View) of a scrollport `viewport` whose
    /// descendant boxes span `content` (`[left, top, right, bottom]`, in the
    /// same space; an empty span has `left > right`). Each axis is the
    /// scrollport stretched to the content overflowing past its end edge and
    /// nothing past its start edge — the left / top, or the right / bottom
    /// where `far_start` says the axis starts there. Content on the start
    /// side is unreachable, as in CSS. Content past the end edge by no more
    /// than [`Self::ROUNDING`] fits.
    pub fn scrolling_area(viewport: LayoutBox, content: [f32; 4], far_start: [bool; 2]) -> Self {
        let axis = |start: f32, length: f32, low: f32, high: f32, far: bool| {
            let reach = if far {
                start + length - low
            } else {
                high - start
            };
            let extent = if reach > length + Self::ROUNDING {
                reach
            } else {
                length.max(0.0)
            };
            (extent, if far { length - extent } else { 0.0 })
        };
        let (content_width, origin_x) = axis(
            viewport.x,
            viewport.width,
            content[0],
            content[2],
            far_start[0],
        );
        let (content_height, origin_y) = axis(
            viewport.y,
            viewport.height,
            content[1],
            content[3],
            far_start[1],
        );
        Self {
            viewport_width: viewport.width,
            viewport_height: viewport.height,
            content_width,
            content_height,
            origin_x,
            origin_y,
        }
    }

    /// The scroll origin: the offset showing each axis's start edge after
    /// the content overflowing past it. `0` unless the axis starts at the
    /// right / bottom.
    pub fn min_offset(self) -> ScrollOffset {
        ScrollOffset {
            x: self.origin_x,
            y: self.origin_y,
        }
    }

    pub fn max_offset(self) -> ScrollOffset {
        ScrollOffset {
            x: self.origin_x + (self.content_width - self.viewport_width).max(0.0),
            y: self.origin_y + (self.content_height - self.viewport_height).max(0.0),
        }
    }

    pub fn clamp(self, offset: ScrollOffset) -> ScrollOffset {
        let (min, max) = (self.min_offset(), self.max_offset());
        ScrollOffset {
            x: offset.x.clamp(min.x, max.x),
            y: offset.y.clamp(min.y, max.y),
        }
    }
}

/// What a node's local layout box is measured from. Its document box is that origin
/// plus the local box, summed down from the root one axis at a time, so a
/// subtree that moves keeps every local box under it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum LayoutFrame {
    /// The parent's border-box origin: every box in flow, and an absolute
    /// box whose containing block is its parent.
    #[default]
    Parent,
    /// The border-box origin of an ancestor: an absolute box's containing
    /// block when it is not the parent.
    Block(StableNodeId),
    /// The document origin: a root, a `fixed` box, an absolute box under the
    /// initial containing block, and a triggered menu's items, which hang
    /// off the viewport.
    Page,
}

/// Compact per-node layout facts exported at the extract boundary instead
/// of retaining/cloning a full layout result per extracted node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtractedLayout {
    pub generation: u64,
    pub clip_parent: Option<StableNodeId>,
    pub scroll_metrics: Option<ScrollMetrics>,
    pub atomic_inline: bool,
    pub sticky_boxes: StickyBoxes,
    /// The window's size, for a sticky box whose insets or margins are
    /// written in `vw` / `vh`; `None` for every other box.
    pub sticky_viewport: Option<(f32, f32)>,
}

/// Dependency index for sticky branches. A scroll visits its own dependents,
/// never all sticky nodes in every document. Topology changes rebind only the
/// moved subtree's registered branches.
#[derive(Debug, Clone, Default)]
pub struct StickyDependencies {
    ancestors: NodeMap<Vec<StableNodeId>>,
    dependents: NodeMap<NodeSet>,
}

impl StickyDependencies {
    pub fn has_dependents(&self, id: StableNodeId) -> bool {
        self.dependents.contains_key(&id)
    }

    pub fn remove(&mut self, id: StableNodeId) {
        if self.ancestors.is_empty() {
            return;
        }
        if let Some(parents) = self.ancestors.remove(&id) {
            for parent in parents {
                if let Some(nodes) = self.dependents.get_mut(&parent) {
                    nodes.remove(&id);
                    if nodes.is_empty() {
                        self.dependents.remove(&parent);
                    }
                }
            }
        }
    }

    pub fn bind(&mut self, id: StableNodeId, ancestors: impl Iterator<Item = StableNodeId>) {
        self.remove(id);
        let ancestors: Vec<_> = ancestors.collect();
        for &parent in &ancestors {
            self.dependents.entry(parent).or_default().insert(id);
        }
        self.ancestors.insert(id, ancestors);
    }

    pub fn affected(&self, root: StableNodeId) -> Vec<StableNodeId> {
        if self.dependents.is_empty() {
            return Vec::new();
        }
        self.dependents
            .get(&root)
            .into_iter()
            .flat_map(|nodes| nodes.iter().copied())
            .collect()
    }
}

/// The three layout boxes of a sticky ancestor's result in its own
/// coordinates: its padding box, content box, and scrollable extent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StickyBoxes {
    pub padding_box: LayoutBox,
    pub content_box: LayoutBox,
    pub scroll_extent: LayoutBox,
}

/// Minimal sticky inset/margin spec extracted from a sticky node's `LayoutStyle`.
#[derive(Debug, Clone, PartialEq)]
pub struct StickyEdgesSpec {
    pub offset_top: Option<LengthSpec>,
    pub offset_right: Option<LengthSpec>,
    pub offset_bottom: Option<LengthSpec>,
    pub offset_left: Option<LengthSpec>,
    pub margin: Option<LengthSpec>,
    pub margin_top: Option<LengthSpec>,
    pub margin_right: Option<LengthSpec>,
    pub margin_bottom: Option<LengthSpec>,
    pub margin_left: Option<LengthSpec>,
    pub logical_edges: Shared<LogicalBoxEdges>,
    /// What the `vw` / `vh` lengths above resolve against.
    pub viewport: Option<(f32, f32)>,
}

impl StickyEdgesSpec {
    pub fn from_layout_style(style: &LayoutStyle, viewport: Option<(f32, f32)>) -> Self {
        Self {
            offset_top: style.offset_top,
            offset_right: style.offset_right,
            offset_bottom: style.offset_bottom,
            offset_left: style.offset_left,
            margin: style.margin,
            margin_top: style.margin_top,
            margin_right: style.margin_right,
            margin_bottom: style.margin_bottom,
            margin_left: style.margin_left,
            logical_edges: style.logical_edges.clone(),
            viewport,
        }
    }

    pub fn resolved_sticky_edges_in(
        &self,
        node_writing: nana_ui_core::WritingContext,
        margin_percent_base: Option<f32>,
        fonts: FontSizeContext,
    ) -> (PaddingSpec, [Option<LengthSpec>; 4]) {
        let mut m_sides = [
            self.margin_top,
            self.margin_right,
            self.margin_bottom,
            self.margin_left,
        ];
        let mut i_sides = [
            self.offset_top,
            self.offset_right,
            self.offset_bottom,
            self.offset_left,
        ];
        if !self.logical_edges.is_shared_default() {
            let le = &*self.logical_edges;
            if le.margin != LogicalEdges::default() {
                m_sides = le.margin.resolved_edges(node_writing, m_sides);
            }
            if le.inset != LogicalEdges::default() {
                i_sides = le.inset.resolved_edges(node_writing, i_sides);
            }
        }
        let resolve = |spec: Option<LengthSpec>| {
            spec.and_then(|s| s.resolve_with_fonts(margin_percent_base, self.viewport, fonts))
                .filter(|v| v.is_finite())
        };
        let u = resolve(self.margin).unwrap_or(0.0);
        let margin = PaddingSpec {
            top: resolve(m_sides[0]).unwrap_or(u),
            right: resolve(m_sides[1]).unwrap_or(u),
            bottom: resolve(m_sides[2]).unwrap_or(u),
            left: resolve(m_sides[3]).unwrap_or(u),
        };
        (margin, i_sides)
    }
}

/// Lightweight sticky ancestor record without retaining a full `LayoutStyle`.
pub struct StickyAncestorSpec<'a> {
    pub position: PositionSpec,
    pub overflow_clips: (bool, bool),
    pub is_inline: bool,
    pub edges: Option<&'a StickyEdgesSpec>,
    pub bounds: LayoutBox,
    pub boxes: Option<StickyBoxes>,
    pub scroll: ScrollOffset,
    pub font_size: f32,
    pub writing: nana_ui_core::WritingContext,
}

/// One ancestor, nearest first, from the authoritative retained layout.
/// Runtime input and Scene paint feed the same projection with these facts.
pub struct StickyAncestor<'a> {
    pub style: &'a LayoutStyle,
    pub bounds: LayoutBox,
    /// The ancestor's sticky boxes in its own coordinates, its border box at
    /// the origin: placed at `bounds`' origin here.
    pub boxes: Option<StickyBoxes>,
    pub scroll: ScrollOffset,
    pub font_size: f32,
    pub writing: nana_ui_core::WritingContext,
}

/// Local translation before the node's own transform. Only sticky nodes walk
/// their ancestors; no measure, layout write, or component state is involved.
/// Nested sticky placements are evaluated from the scrollport inward in one
/// pass, rather than recursively re-evaluating every ancestor's ancestors.
pub fn sticky_translation<'a>(
    style: &LayoutStyle,
    bounds: LayoutBox,
    font_size: f32,
    node_writing: nana_ui_core::WritingContext,
    window: Option<(f32, f32)>,
    ancestors: impl Iterator<Item = StickyAncestor<'a>>,
) -> [f32; 2] {
    if style.position != PositionSpec::Sticky {
        return [0.0; 2];
    }
    let edges = StickyEdgesSpec::from_layout_style(style, window);
    let mut chain = Vec::new();
    for ancestor in ancestors {
        let boundary = ancestor.style.overflow_x.clips()
            || ancestor.style.overflow_y.clips()
            || ancestor.style.position == PositionSpec::Fixed;
        let sticky_edges = (ancestor.style.position == PositionSpec::Sticky)
            .then(|| StickyEdgesSpec::from_layout_style(ancestor.style, window));
        chain.push((ancestor, sticky_edges));
        if boundary {
            break;
        }
    }
    let Some((root, _)) = chain.pop() else {
        return [0.0; 2];
    };
    let viewport = root.boxes.map_or(root.bounds, |boxes| {
        place_bounds(root.bounds, boxes.padding_box)
    });
    let mut containing = sticky_containing_box(
        root.bounds,
        root.boxes,
        (root.style.overflow_x.clips(), root.style.overflow_y.clips()),
    );
    let mut writing = root.writing;
    let mut scroll = [root.scroll.x, root.scroll.y];
    let mut inherited = [0.0; 2];
    for (ancestor, ancestor_edges) in chain.into_iter().rev() {
        if let Some(ancestor_edges) = ancestor_edges.as_ref() {
            let (margin, offsets) = ancestor_edges.resolved_sticky_edges_in(
                ancestor.writing,
                Some(writing.inline_size(containing.width, containing.height)),
                FontSizeContext::new(
                    nana_ui_core::FontSizeContext::DEFAULT_ROOT_PX,
                    ancestor.font_size,
                ),
            );
            let delta = project_sticky_resolved(
                margin,
                offsets,
                ancestor.bounds,
                ancestor.font_size,
                containing,
                viewport,
                ancestor_edges.viewport,
                [scroll[0] - inherited[0], scroll[1] - inherited[1]],
                writing,
            );
            inherited[0] += delta[0];
            inherited[1] += delta[1];
        }
        scroll[0] += ancestor.scroll.x;
        scroll[1] += ancestor.scroll.y;
        if ancestor.style.display != Some(DisplaySpec::Inline) {
            containing = sticky_containing_box(
                ancestor.bounds,
                ancestor.boxes,
                (
                    ancestor.style.overflow_x.clips(),
                    ancestor.style.overflow_y.clips(),
                ),
            );
            writing = ancestor.writing;
        }
    }
    let (margin, offsets) = edges.resolved_sticky_edges_in(
        node_writing,
        Some(writing.inline_size(containing.width, containing.height)),
        FontSizeContext::new(nana_ui_core::FontSizeContext::DEFAULT_ROOT_PX, font_size),
    );
    project_sticky_resolved(
        margin,
        offsets,
        bounds,
        font_size,
        containing,
        viewport,
        edges.viewport,
        [scroll[0] - inherited[0], scroll[1] - inherited[1]],
        writing,
    )
}

/// [`sticky_translation`] operating on retained [`StickyEdgesSpec`] metadata
/// without holding `LayoutStyle` copies in `UiScene`.
pub fn sticky_translation_spec<'a>(
    edges: &StickyEdgesSpec,
    bounds: LayoutBox,
    font_size: f32,
    node_writing: nana_ui_core::WritingContext,
    ancestors: impl Iterator<Item = StickyAncestorSpec<'a>>,
) -> [f32; 2] {
    let mut chain = Vec::new();
    for ancestor in ancestors {
        let boundary = ancestor.overflow_clips.0
            || ancestor.overflow_clips.1
            || ancestor.position == PositionSpec::Fixed;
        chain.push(ancestor);
        if boundary {
            break;
        }
    }
    let Some(root) = chain.pop() else {
        return [0.0; 2];
    };
    let viewport = root.boxes.map_or(root.bounds, |boxes| {
        place_bounds(root.bounds, boxes.padding_box)
    });
    let mut containing = sticky_containing_box(root.bounds, root.boxes, root.overflow_clips);
    let mut writing = root.writing;
    let mut scroll = [root.scroll.x, root.scroll.y];
    let mut inherited = [0.0; 2];
    for ancestor in chain.into_iter().rev() {
        if ancestor.position == PositionSpec::Sticky
            && let Some(ancestor_edges) = ancestor.edges
        {
            let (margin, offsets) = ancestor_edges.resolved_sticky_edges_in(
                ancestor.writing,
                Some(writing.inline_size(containing.width, containing.height)),
                FontSizeContext::new(
                    nana_ui_core::FontSizeContext::DEFAULT_ROOT_PX,
                    ancestor.font_size,
                ),
            );
            let delta = project_sticky_resolved(
                margin,
                offsets,
                ancestor.bounds,
                ancestor.font_size,
                containing,
                viewport,
                ancestor_edges.viewport,
                [scroll[0] - inherited[0], scroll[1] - inherited[1]],
                writing,
            );
            inherited[0] += delta[0];
            inherited[1] += delta[1];
        }
        scroll[0] += ancestor.scroll.x;
        scroll[1] += ancestor.scroll.y;
        if !ancestor.is_inline {
            containing =
                sticky_containing_box(ancestor.bounds, ancestor.boxes, ancestor.overflow_clips);
            writing = ancestor.writing;
        }
    }
    let (margin, offsets) = edges.resolved_sticky_edges_in(
        node_writing,
        Some(writing.inline_size(containing.width, containing.height)),
        FontSizeContext::new(nana_ui_core::FontSizeContext::DEFAULT_ROOT_PX, font_size),
    );
    project_sticky_resolved(
        margin,
        offsets,
        bounds,
        font_size,
        containing,
        viewport,
        edges.viewport,
        [scroll[0] - inherited[0], scroll[1] - inherited[1]],
        writing,
    )
}

fn sticky_containing_box(
    bounds: LayoutBox,
    boxes: Option<StickyBoxes>,
    overflow_clips: (bool, bool),
) -> LayoutBox {
    boxes.map_or(bounds, |boxes| {
        place_bounds(
            bounds,
            if overflow_clips.0 || overflow_clips.1 {
                boxes.scroll_extent
            } else {
                boxes.content_box
            },
        )
    })
}

fn place_bounds(origin: LayoutBox, local: LayoutBox) -> LayoutBox {
    place_box([origin.x, origin.y], local)
}

#[allow(clippy::too_many_arguments)]
fn project_sticky_resolved(
    margin: PaddingSpec,
    offsets: [Option<LengthSpec>; 4],
    bounds: LayoutBox,
    font_size: f32,
    containing: LayoutBox,
    viewport: LayoutBox,
    window: Option<(f32, f32)>,
    scroll: [f32; 2],
    writing: nana_ui_core::WritingContext,
) -> [f32; 2] {
    let fonts = FontSizeContext::new(nana_ui_core::FontSizeContext::DEFAULT_ROOT_PX, font_size);
    let inset = |spec, base| LayoutStyle::resolve_inset_fonts(spec, base, window, fonts);
    let x = sticky_axis(
        bounds.x,
        bounds.width,
        scroll[0],
        viewport.x,
        viewport.width,
        containing.x,
        containing.width,
        margin.left,
        margin.right,
        inset(offsets[3], viewport.width),
        inset(offsets[1], viewport.width),
        writing.physical_axis_reversed(nana_ui_core::FlexDirection::Row),
    );
    let y = sticky_axis(
        bounds.y,
        bounds.height,
        scroll[1],
        viewport.y,
        viewport.height,
        containing.y,
        containing.height,
        margin.top,
        margin.bottom,
        inset(offsets[0], viewport.height),
        inset(offsets[2], viewport.height),
        writing.physical_axis_reversed(nana_ui_core::FlexDirection::Column),
    );
    [x, y]
}

#[allow(clippy::too_many_arguments)]
fn sticky_axis(
    origin: f32,
    size: f32,
    scroll: f32,
    viewport: f32,
    extent: f32,
    containing: f32,
    containing_extent: f32,
    margin_start: f32,
    margin_end: f32,
    start: Option<f32>,
    end: Option<f32>,
    reversed: bool,
) -> f32 {
    if start.is_none() && end.is_none() {
        return 0.0;
    }
    let mut first = start.unwrap_or(0.0);
    let mut last = end.unwrap_or(0.0);
    let deficit = (size - (extent - first - last)).max(0.0);
    if reversed {
        first -= deficit;
    } else {
        last -= deficit;
    }
    let mut used = origin;
    if end.is_some() {
        used = used.min(viewport + extent - last + scroll - size);
    }
    if start.is_some() {
        used = used.max(viewport + first + scroll);
    }
    let min = containing + margin_start.min(origin - containing);
    let max = containing + containing_extent
        - size
        - margin_end.min(containing + containing_extent - origin - size);
    // Written out for a box that fills its block: rounding can leave `max` an
    // ulp below `min`, which `clamp` panics on. It stays at the start.
    used.min(max).max(min) - origin
}

#[cfg(test)]
mod tests {
    use super::sticky_axis;

    /// The far end of the range is summed another way than the near one, so
    /// for a box that fills its block it can round to just before it.
    #[test]
    fn a_sticky_box_that_fills_its_block_stays_at_its_start() {
        let start = -14.400_001_f32;
        let mut crossed = 0;
        for step in 1..2000 {
            let size = step as f32 * 0.1;
            crossed += usize::from(start + size - size < start);
            let moved = sticky_axis(
                start,
                size,
                0.0,
                0.0,
                300.0,
                start,
                size,
                0.0,
                0.0,
                Some(0.0),
                None,
                false,
            );
            assert!(moved.abs() < 1e-3, "{size}: moved by {moved}");
        }
        assert!(crossed > 0, "no size rounds the range inside out");
    }
}
