//! Lightweight component content uses the same Flex solve as retained children.
//! Parts have no entity, lifecycle, text engine or independent geometry store.

use super::*;
use crate::{LayoutPart, LayoutPartKind};

#[derive(Clone, Copy)]
pub struct FlexPart {
    pub kind: LayoutPartKind,
    pub preferred: Size,
    pub grow: f32,
    pub shrink: f32,
    pub align: AlignSpec,
    pub gap_after: f32,
}

impl FlexPart {
    pub fn new(kind: LayoutPartKind, preferred: Size) -> Self {
        Self {
            kind,
            preferred,
            grow: 0.0,
            shrink: 0.0,
            align: AlignSpec::Center,
            gap_after: 0.0,
        }
    }
}

/// How many semantic parts one component's content publishes at most: a
/// toast's mark, title, description and dismiss target.
pub const CONTENT_PART_SLOTS: usize = 6;

/// A fixed number of semantic slots, held inline; absent slots cost no
/// retained allocation, and only the parts present are published.
pub type ContentParts = [Option<LayoutPart>; CONTENT_PART_SLOTS];

/// No content parts.
pub const NO_CONTENT_PARTS: ContentParts = [None; CONTENT_PART_SLOTS];

/// `parts` in the first slots, the rest empty.
pub fn content_parts<const N: usize>(parts: [Option<LayoutPart>; N]) -> ContentParts {
    const { assert!(N <= CONTENT_PART_SLOTS) };
    std::array::from_fn(|index| parts.get(index).copied().flatten())
}

/// The parts a container lays out before its children (#385): a band
/// `extent` long at the start of its content box, at least `breadth` across
/// it. The children lay out in the rest of the content box, and the
/// container's padding stays outside both, so an author's padding neither
/// adds to the parts' room nor takes its place. Measure counts the extent
/// before the children and the breadth as the least the content box spans
/// beside them; placement starts the children past the extent; the
/// component solves its parts at the start of its content box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LeadingParts {
    /// `Column` puts the band above the children, `Row` at their inline
    /// start. It is the component's own axis, whatever direction its
    /// children run in.
    pub axis: FlexDirection,
    pub extent: f32,
    pub breadth: f32,
    /// A `Row` band at the content box's right edge: the inline start of a
    /// right-to-left component (#388).
    pub end: bool,
}

impl LeadingParts {
    /// What the band takes from the content box, across and down.
    pub fn inset(&self) -> Size {
        let extent = self.extent.max(0.0);
        match self.axis {
            FlexDirection::Column => Size::new(0.0, extent),
            FlexDirection::Row => Size::new(extent, 0.0),
        }
    }

    /// How far the children's box starts from the content box's origin,
    /// across and down: past the band, unless the band is at the end.
    pub fn offset(&self) -> Size {
        if self.end {
            Size::default()
        } else {
            self.inset()
        }
    }

    /// The least the content box spans beside the band, across and down.
    pub fn floor(&self) -> Size {
        let breadth = self.breadth.max(0.0);
        match self.axis {
            FlexDirection::Column => Size::new(breadth, 0.0),
            FlexDirection::Row => Size::new(0.0, breadth),
        }
    }
}

pub fn flex_parts<const N: usize>(
    bounds: LayoutBox,
    direction: FlexDirection,
    justify: JustifySpec,
    reverse: bool,
    inputs: [Option<FlexPart>; N],
) -> [Option<LayoutPart>; N] {
    let main = main_extent(Size::new(bounds.width, bounds.height), direction);
    let cross = cross_extent(Size::new(bounds.width, bounds.height), direction);
    let mut sizes =
        inputs.map(|part| part.map_or(0.0, |part| main_extent(part.preferred, direction)));
    let mins = [0.0; N];
    let margins = [0.0; N];
    let shrinks = inputs.map(|part| part.map_or(0.0, |part| part.shrink));
    let gap: f32 = inputs
        .iter()
        .flatten()
        .map(|part| part.gap_after.max(0.0))
        .sum();
    let grows = inputs.map(|part| part.map_or(0.0, |part| part.grow));
    if grows.iter().any(|grow| *grow > 0.0) {
        let fixed =
            std::array::from_fn::<_, N, _>(|index| (grows[index] == 0.0).then_some(sizes[index]));
        resolve_flex_fill_sizes(
            main, gap, &margins, &fixed, &mins, &[None; N], &grows, &mut sizes,
        );
    }
    apply_flex_shrink(main, gap, &margins, &mut sizes, &mins, &shrinks);
    let occupied = sizes.iter().sum::<f32>() + gap;
    let (mut cursor, _) = justify_offsets(justify, main, occupied, 0.0, 0);
    std::array::from_fn(|index| {
        let input = inputs[index]?;
        // The room left is cut from a part only when the parts really run
        // past `main`: the cursor adds what shrinking left in another order
        // than shrinking summed it, and a rounding error past `main` would
        // otherwise come off a fixed part (a 15 px glyph left 14.999996).
        let room = (main - cursor).max(0.0);
        let extent = if sizes[index] <= room + main.abs() * 1e-6 {
            sizes[index]
        } else {
            room
        };
        let cross_extent = if input.align == AlignSpec::Stretch {
            cross
        } else {
            cross_extent(input.preferred, direction).min(cross)
        };
        let cross_offset = match input.align {
            AlignSpec::Center => (cross - cross_extent).max(0.0) / 2.0,
            AlignSpec::End => (cross - cross_extent).max(0.0),
            _ => 0.0,
        };
        let start = if reverse {
            main - cursor.min(main) - extent
        } else {
            cursor.min(main)
        };
        cursor += sizes[index] + input.gap_after.max(0.0);
        let part_bounds = match direction {
            FlexDirection::Row => LayoutBox {
                x: bounds.x + start,
                y: bounds.y + cross_offset,
                width: extent,
                height: cross_extent,
            },
            FlexDirection::Column => LayoutBox {
                x: bounds.x + cross_offset,
                y: bounds.y + start,
                width: cross_extent,
                height: extent,
            },
        };
        Some(LayoutPart::new(input.kind, part_bounds))
    })
}

/// What a row of `parts` holds beside its label: every glyph's width and
/// every gap, and the tallest glyph. Intrinsic measure adds the label's own
/// size to it.
pub(crate) fn chrome_extent(parts: &[Option<FlexPart>; 3]) -> Size {
    let glyphs = || {
        parts
            .iter()
            .flatten()
            .filter(|part| part.kind != LayoutPartKind::TextContent)
    };
    Size::new(
        parts
            .iter()
            .flatten()
            .map(|part| part.gap_after.max(0.0))
            .sum::<f32>()
            + glyphs()
                .map(|part| part.preferred.width.max(0.0))
                .sum::<f32>(),
        glyphs()
            .map(|part| part.preferred.height.max(0.0))
            .fold(0.0, f32::max),
    )
}

/// The paragraph budget excludes fixed chrome, never its own measured advance.
pub(crate) fn text_budget(mut parts: [Option<FlexPart>; 3], available: Size) -> f32 {
    fit_glyphs(&mut parts, available);
    (available.width - chrome_extent(&parts).width).max(0.0)
}

/// `inputs` placed as a row of `bounds` from its inline start (the right
/// edge when `reverse`, for `direction: rtl`), each glyph fitted square into
/// it.
pub(crate) fn start_row_parts(
    bounds: LayoutBox,
    inputs: [Option<FlexPart>; 3],
    reverse: bool,
) -> ContentParts {
    row_parts(bounds, JustifySpec::Start, inputs, reverse)
}

/// [`start_row_parts`] with the row's parts centred together.
pub(crate) fn centred_row_parts(
    bounds: LayoutBox,
    inputs: [Option<FlexPart>; 3],
    reverse: bool,
) -> ContentParts {
    row_parts(bounds, JustifySpec::Center, inputs, reverse)
}

fn row_parts(
    bounds: LayoutBox,
    justify: JustifySpec,
    mut inputs: [Option<FlexPart>; 3],
    reverse: bool,
) -> ContentParts {
    fit_glyphs(&mut inputs, Size::new(bounds.width, bounds.height));
    content_parts(flex_parts(
        bounds,
        FlexDirection::Row,
        justify,
        reverse,
        inputs,
    ))
}

pub(crate) fn fit_glyphs(inputs: &mut [Option<FlexPart>; 3], available: Size) {
    // A glyph keeps its aspect ratio even in a constrained content box.
    for part in inputs
        .iter_mut()
        .flatten()
        .filter(|part| part.kind != LayoutPartKind::TextContent)
    {
        let extent = part
            .preferred
            .width
            .min(available.width)
            .min(available.height)
            .max(0.0);
        part.preferred = Size::new(extent, extent);
    }
}

pub fn part_bounds(parts: &ContentParts, kind: LayoutPartKind) -> Option<LayoutBox> {
    parts
        .iter()
        .flatten()
        .find(|part| part.kind == kind)
        .map(|part| part.bounds)
}

pub(crate) fn primary_text_box(parts: &ContentParts, fallback: LayoutBox) -> LayoutBox {
    part_bounds(parts, LayoutPartKind::TextContent)
        .or_else(|| part_bounds(parts, LayoutPartKind::Header))
        .unwrap_or(fallback)
}

pub(crate) fn priority_secondary_width(
    available: f32,
    primary: f32,
    secondary: f32,
    gap: f32,
    minimum: f32,
) -> f32 {
    if primary + gap + secondary <= available {
        secondary
    } else {
        (available - primary - gap).max(minimum).min(available)
    }
}
