//! Physical scissor math and the demo `"gpu-view"` WGSL.
//!
//! The product [`nana_ui_runtime::GpuView`] type lives in `nana-ui-runtime`.
//! This module does not define that component.

use crate::geometry::{LogicalRect, PhysicalRect};

pub(crate) const GPU_VIEW_SHADER: &str = r#"
struct Instance {
    // Destination rect in physical pixels, unclipped. This is the region the
    // pattern is mapped over, so a partially clipped node keeps its mapping.
    // Ancestor clipping stays on the pass scissor: a run shares one clip.
    @location(0) rect: vec4<f32>,
    @location(1) color_a: vec4<f32>,
    @location(2) color_b: vec4<f32>,
    // x = seed, zw = dest size in physical pixels. The dest size rides the
    // instance so a run needs no bound uniform and no per-frame upload.
    @location(3) parameters: vec4<f32>,
}

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color_a: vec4<f32>,
    @location(2) color_b: vec4<f32>,
    @location(3) parameters: vec4<f32>,
}

@vertex
fn vertex_main(@builtin(vertex_index) index: u32, instance: Instance) -> VertexOutput {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let corner = corners[index];
    let pixel = instance.rect.xy + corner * instance.rect.zw;
    let size = max(instance.parameters.zw, vec2<f32>(1.0));
    var output: VertexOutput;
    output.position = vec4<f32>(
        pixel.x / size.x * 2.0 - 1.0,
        1.0 - pixel.y / size.y * 2.0,
        0.0,
        1.0,
    );
    // Matches the viewport-mapped fullscreen triangle this shader replaced:
    // uv.y runs from 0 at the bottom edge to 1 at the top.
    output.uv = vec2<f32>(corner.x, 1.0 - corner.y);
    output.color_a = instance.color_a;
    output.color_b = instance.color_b;
    output.parameters = instance.parameters;
    return output;
}

@fragment
fn fragment_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let uv = input.uv;
    let seed = input.parameters.x;
    let wave = 0.5 + 0.5 * sin((uv.x * 5.5 + uv.y * 3.0 + seed) * 3.14159265);
    let radial = smoothstep(0.82, 0.05, distance(uv, vec2<f32>(0.64, 0.42)));
    let grid_x = 1.0 - smoothstep(0.0, 0.035, abs(fract(uv.x * 12.0) - 0.5));
    let grid_y = 1.0 - smoothstep(0.0, 0.035, abs(fract(uv.y * 8.0) - 0.5));
    let grid = max(grid_x, grid_y) * 0.08;
    let mix_amount = clamp(0.18 + wave * 0.34 + radial * 0.28, 0.0, 1.0);
    let color = mix(input.color_a.rgb, input.color_b.rgb, mix_amount) + grid;
    return vec4<f32>(color, 1.0);
}
"#;

/// A stable logical/physical region suitable for a viewport and scissor.
///
/// Used by the Scene painter. Distinct from any Runtime GPU-slot helper.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderSlot {
    pub id: u64,
    pub logical: LogicalRect,
    pub physical: PhysicalRect,
}

impl RenderSlot {
    pub fn new(id: u64, logical: LogicalRect, scale_factor: f32) -> Self {
        let scale_factor = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        let left = (logical.x * scale_factor).floor().max(0.0);
        let top = (logical.y * scale_factor).floor().max(0.0);
        let right = ((logical.x + logical.width) * scale_factor)
            .ceil()
            .max(left);
        let bottom = ((logical.y + logical.height) * scale_factor)
            .ceil()
            .max(top);

        Self {
            id,
            logical,
            physical: PhysicalRect {
                x: saturating_u32(left),
                y: saturating_u32(top),
                width: saturating_u32(right - left),
                height: saturating_u32(bottom - top),
            },
        }
    }

    pub fn clipped_physical(self, target_width: u32, target_height: u32) -> PhysicalRect {
        let right = self
            .physical
            .x
            .saturating_add(self.physical.width)
            .min(target_width);
        let bottom = self
            .physical
            .y
            .saturating_add(self.physical.height)
            .min(target_height);
        let x = self.physical.x.min(target_width);
        let y = self.physical.y.min(target_height);

        PhysicalRect {
            x,
            y,
            width: right.saturating_sub(x),
            height: bottom.saturating_sub(y),
        }
    }
}

fn saturating_u32(value: f32) -> u32 {
    value.clamp(0.0, u32::MAX as f32) as u32
}

pub(crate) fn slot_for_bounds(
    id: u64,
    bounds: LogicalRect,
    scale_factor: f32,
) -> (RenderSlot, [f32; 4]) {
    let scale_factor = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let slot = RenderSlot::new(id, bounds, scale_factor);

    (
        slot,
        [
            bounds.x * scale_factor,
            bounds.y * scale_factor,
            bounds.width * scale_factor,
            bounds.height * scale_factor,
        ],
    )
}

/// The pixels both rects cover. Far edges saturate at `u32::MAX`.
///
/// Rects that share no pixel give a zero width or height, never a wrapped
/// size; the origin is still the larger of the two origins on each axis, so
/// test the result for emptiness rather than comparing it to a fixed value.
pub(crate) fn intersect_physical(slot: PhysicalRect, clip: PhysicalRect) -> PhysicalRect {
    let left = slot.x.max(clip.x);
    let top = slot.y.max(clip.y);
    let right = slot
        .x
        .saturating_add(slot.width)
        .min(clip.x.saturating_add(clip.width));
    let bottom = slot
        .y
        .saturating_add(slot.height)
        .min(clip.y.saturating_add(clip.height));

    PhysicalRect {
        x: left,
        y: top,
        width: right.saturating_sub(left),
        height: bottom.saturating_sub(top),
    }
}

/// The smallest rect covering both. Far edges saturate at `u32::MAX`.
///
/// A rect with a zero width or height covers no pixel and is the identity:
/// the other operand comes back unchanged, so an empty rect's origin never
/// stretches the bounds. Two empty operands return `right` as given.
pub(crate) fn union_physical(left: PhysicalRect, right: PhysicalRect) -> PhysicalRect {
    if left.width == 0 || left.height == 0 {
        return right;
    }
    if right.width == 0 || right.height == 0 {
        return left;
    }
    let min_x = left.x.min(right.x);
    let min_y = left.y.min(right.y);
    let max_x = left
        .x
        .saturating_add(left.width)
        .max(right.x.saturating_add(right.width));
    let max_y = left
        .y
        .saturating_add(left.height)
        .max(right.y.saturating_add(right.height));
    PhysicalRect {
        x: min_x,
        y: min_y,
        width: max_x.saturating_sub(min_x),
        height: max_y.saturating_sub(min_y),
    }
}

/// The rect that covers no pixel, at the origin.
pub(crate) const EMPTY_RECT: PhysicalRect = PhysicalRect {
    x: 0,
    y: 0,
    width: 0,
    height: 0,
};

/// Whether `rect` covers no pixel, wherever its origin is.
pub(crate) fn is_empty_rect(rect: PhysicalRect) -> bool {
    rect.width == 0 || rect.height == 0
}

/// The whole of a surface `size` pixels across.
pub(crate) fn full_rect(size: [u32; 2]) -> PhysicalRect {
    PhysicalRect {
        x: 0,
        y: 0,
        width: size[0],
        height: size[1],
    }
}

/// Whether every pixel of `inner` lies inside `outer`.
///
/// An `inner` with a zero width or height covers no pixel and is contained by
/// nothing, so a caller asking "does this cover the region" never gets a yes
/// for an empty region. Far edges saturate at `u32::MAX` before they are
/// compared, the same as [`intersect_physical`] and [`union_physical`].
pub(crate) fn contains_physical(outer: PhysicalRect, inner: PhysicalRect) -> bool {
    inner.width > 0
        && inner.height > 0
        && inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x.saturating_add(inner.width) <= outer.x.saturating_add(outer.width)
        && inner.y.saturating_add(inner.height) <= outer.y.saturating_add(outer.height)
}

#[cfg(test)]
mod tests {
    use super::{RenderSlot, contains_physical, intersect_physical, is_empty_rect, union_physical};
    use crate::geometry::{LogicalRect, PhysicalRect};

    fn rect(x: u32, y: u32, width: u32, height: u32) -> PhysicalRect {
        PhysicalRect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn render_slot_covers_fractional_physical_edges_and_clips_to_target() {
        let slot = RenderSlot::new(7, LogicalRect::new(10.25, 20.5, 100.5, 50.25), 1.5);
        assert_eq!(slot.physical.x, 15);
        assert_eq!(slot.physical.y, 30);
        assert_eq!(slot.physical.width, 152);
        assert_eq!(slot.physical.height, 77);

        let clipped = slot.clipped_physical(120, 90);
        assert_eq!(clipped.x, 15);
        assert_eq!(clipped.y, 30);
        assert_eq!(clipped.width, 105);
        assert_eq!(clipped.height, 60);
    }

    #[test]
    fn render_slot_sanitizes_scale_and_never_underflows_when_outside_target() {
        let slot = RenderSlot::new(1, LogicalRect::new(50.0, 60.0, 20.0, 30.0), f32::NAN);
        assert_eq!(slot.physical.width, 20);
        assert_eq!(slot.physical.height, 30);
        assert_eq!(
            slot.clipped_physical(10, 10),
            PhysicalRect {
                x: 10,
                y: 10,
                width: 0,
                height: 0,
            }
        );
    }

    #[test]
    fn physical_intersection_rejects_clipped_and_overlapping_edges() {
        assert_eq!(
            intersect_physical(
                PhysicalRect {
                    x: 10,
                    y: 20,
                    width: 40,
                    height: 30,
                },
                PhysicalRect {
                    x: 20,
                    y: 25,
                    width: 15,
                    height: 10,
                },
            ),
            PhysicalRect {
                x: 20,
                y: 25,
                width: 15,
                height: 10,
            }
        );
    }

    #[test]
    fn physical_intersection_is_the_shared_pixels_in_either_order() {
        let outer = rect(10, 20, 40, 30);
        let nested = rect(20, 25, 15, 10);
        assert_eq!(intersect_physical(outer, nested), nested);
        assert_eq!(intersect_physical(nested, outer), nested);
        assert_eq!(intersect_physical(outer, outer), outer);

        let partial = rect(40, 10, 40, 20);
        assert_eq!(intersect_physical(outer, partial), rect(40, 20, 10, 10));
        assert_eq!(intersect_physical(partial, outer), rect(40, 20, 10, 10));
    }

    #[test]
    fn physical_intersection_of_rects_sharing_no_pixel_is_empty() {
        let left = rect(0, 0, 10, 10);
        // Sharing an edge shares no pixel: one axis collapses to zero.
        assert_eq!(
            intersect_physical(left, rect(10, 0, 10, 10)),
            rect(10, 0, 0, 10)
        );
        assert_eq!(
            intersect_physical(left, rect(0, 10, 10, 10)),
            rect(0, 10, 10, 0)
        );
        // Apart on both axes: the size clamps to zero instead of wrapping, and
        // the origin is the larger origin, not zero.
        assert_eq!(
            intersect_physical(left, rect(50, 60, 5, 5)),
            rect(50, 60, 0, 0)
        );
        assert_eq!(
            intersect_physical(rect(50, 60, 5, 5), left),
            rect(50, 60, 0, 0)
        );
        // An empty operand never yields a pixel, wherever it sits.
        assert!(is_empty_rect(intersect_physical(left, rect(5, 5, 0, 3))));
        assert!(is_empty_rect(intersect_physical(rect(5, 5, 3, 0), left)));
        assert!(is_empty_rect(intersect_physical(
            rect(0, 0, 0, 0),
            rect(0, 0, 0, 0)
        )));
    }

    #[test]
    fn physical_intersection_saturates_far_edges() {
        let max = u32::MAX;
        let huge = rect(10, 10, max, max);
        assert_eq!(
            intersect_physical(huge, rect(0, 0, 100, 100)),
            rect(10, 10, 90, 90)
        );
        assert_eq!(
            intersect_physical(huge, huge),
            rect(10, 10, max - 10, max - 10)
        );
        assert_eq!(
            intersect_physical(rect(max - 1, max - 1, 5, 5), rect(0, 0, max, max)),
            rect(max - 1, max - 1, 1, 1)
        );
        assert!(is_empty_rect(intersect_physical(
            rect(max, max, 5, 5),
            rect(0, 0, max, max)
        )));
    }

    #[test]
    fn physical_union_covers_both_rects() {
        let left = rect(10, 20, 5, 5);
        let right = rect(40, 50, 10, 10);
        assert_eq!(union_physical(left, right), rect(10, 20, 40, 40));
        assert_eq!(union_physical(right, left), rect(10, 20, 40, 40));

        let outer = rect(0, 0, 100, 100);
        assert_eq!(union_physical(outer, rect(20, 30, 10, 10)), outer);
        assert_eq!(union_physical(rect(20, 30, 10, 10), outer), outer);
        // Touching edges leave no gap to bridge.
        assert_eq!(
            union_physical(rect(0, 0, 10, 10), rect(10, 0, 10, 10)),
            rect(0, 0, 20, 10)
        );
    }

    #[test]
    fn physical_union_ignores_an_empty_operand_and_its_origin() {
        let solid = rect(100, 100, 10, 10);
        for empty in [rect(0, 0, 0, 0), rect(5, 5, 0, 30), rect(900, 900, 30, 0)] {
            assert_eq!(union_physical(solid, empty), solid);
            assert_eq!(union_physical(empty, solid), solid);
        }
        // Nothing to cover on either side: the right operand comes back as is.
        assert_eq!(
            union_physical(rect(1, 2, 0, 3), rect(4, 5, 6, 0)),
            rect(4, 5, 6, 0)
        );
    }

    #[test]
    fn physical_union_saturates_far_edges() {
        let max = u32::MAX;
        let all = rect(0, 0, max, max);
        assert_eq!(
            union_physical(rect(10, 10, max, max), rect(0, 0, 1, 1)),
            all
        );
        assert_eq!(
            union_physical(rect(max - 1, 0, 9, 1), rect(max - 3, 0, 1, 1)),
            rect(max - 3, 0, 3, 1)
        );
        // The overflowing operand on the right as well as on the left.
        assert_eq!(
            union_physical(rect(0, 0, 1, 1), rect(10, 10, max, max)),
            all
        );
    }

    #[test]
    fn physical_containment_needs_every_pixel_of_a_non_empty_inner() {
        let outer = rect(10, 10, 20, 20);
        assert!(contains_physical(outer, outer));
        assert!(contains_physical(outer, rect(15, 15, 5, 5)));
        // Flush against each far edge is still inside.
        assert!(contains_physical(outer, rect(10, 10, 1, 1)));
        assert!(contains_physical(outer, rect(29, 29, 1, 1)));
        // One pixel past any edge is not.
        assert!(!contains_physical(outer, rect(9, 10, 5, 5)));
        assert!(!contains_physical(outer, rect(10, 9, 5, 5)));
        assert!(!contains_physical(outer, rect(26, 10, 5, 5)));
        assert!(!contains_physical(outer, rect(10, 26, 5, 5)));
        assert!(!contains_physical(outer, rect(0, 0, 100, 100)));
        assert!(!contains_physical(outer, rect(40, 40, 5, 5)));
        // Touching from outside shares no pixel.
        assert!(!contains_physical(outer, rect(30, 10, 5, 5)));
    }

    #[test]
    fn physical_containment_rejects_an_empty_inner() {
        let outer = rect(10, 10, 20, 20);
        assert!(!contains_physical(outer, rect(15, 15, 0, 5)));
        assert!(!contains_physical(outer, rect(15, 15, 5, 0)));
        assert!(!contains_physical(outer, rect(15, 15, 0, 0)));
        assert!(!contains_physical(rect(0, 0, 0, 0), rect(0, 0, 0, 0)));
        // An empty outer away from the saturating edge holds nothing either.
        assert!(!contains_physical(rect(15, 15, 0, 0), rect(15, 15, 1, 1)));
    }

    #[test]
    fn physical_containment_compares_saturated_far_edges() {
        let max = u32::MAX;
        let all = rect(0, 0, max, max);
        assert!(contains_physical(all, rect(max - 5, max - 5, 5, 5)));
        // Both far edges clamp to `u32::MAX`, so an inner whose true edge lies
        // beyond it compares as inside.
        assert!(contains_physical(all, rect(max - 5, max - 5, 50, 50)));
        assert!(contains_physical(
            rect(10, 10, max, max),
            rect(20, 20, max, max)
        ));
        assert!(!contains_physical(
            rect(20, 20, max, max),
            rect(10, 10, max, max)
        ));
        // An inner that overflows is not thereby inside an outer that ends
        // well short of the edge.
        assert!(!contains_physical(
            rect(0, 0, 100, 100),
            rect(50, 50, max, max)
        ));
    }
}
