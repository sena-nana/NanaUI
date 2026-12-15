//! GPU gradient and pattern descriptor packing (GpuGradient).

use super::*;

pub(in crate::scene_paint) const NO_GRADIENT: u32 = u32::MAX;
/// Colour stops a GPU gradient holds. A gradient with more is resampled.
pub(in crate::scene_paint) const GRADIENT_STOPS: usize = 16;
pub(in crate::scene_paint) const INITIAL_GRADIENTS: usize = 4;

/// One gradient or pattern entry. Matches `GpuGradient` in `path.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(in crate::scene_paint) struct GpuGradient {
    /// kind (0 linear, 1 radial, 2 conic, 3 two-circle radial, 4 pattern),
    /// extend (0 pad, 1 repeat, 2 reflect; or pattern repeat bits),
    /// stop count, interpolation color space (0 PremulSrgb, 1 LinearScRgb, 2 Oklab).
    pub(super) header: [u32; 4],
    /// Linear: start.xy, end.xy. Radial: center.xy, radius. Conic: center.xy,
    /// start angle. Two-circle radial: start.xy, end.xy. Pattern: src uv [u0, v0, du, dv].
    pub(super) geometry: [f32; 4],
    /// Two-circle radial: [start_radius, end_radius, 0, 0]. Pattern: [tile_w, tile_h, 0, 0].
    pub(super) geometry2: [f32; 4],
    pub(super) offsets: [[f32; 4]; GRADIENT_STOPS / 4],
    /// Premultiplied stops, in the space `header.w` names.
    pub(super) colors: [[f32; 4]; GRADIENT_STOPS],
    /// A mask's map from scene px into its `geometry`'s space, `[a, b, c, d]`
    /// and `[e, f, _, _]` as an [`Affine`](nana_ui_runtime::Affine). Unused by
    /// a paint gradient, which is evaluated at its vertices' `paint_pos`.
    pub(super) space: [[f32; 4]; 2],
}

impl GpuGradient {
    pub(in crate::scene_paint) fn from_resolved(
        gradient: &nana_ui_runtime::ResolvedGradient,
    ) -> Self {
        use nana_ui_runtime::{GradientColorSpace, GradientExtend, GradientShape};
        let (kind, geometry, geometry2) = match gradient.shape {
            GradientShape::Linear { start, end } => {
                (0, [start[0], start[1], end[0], end[1]], [0.0; 4])
            }
            GradientShape::Radial { center, radius } => {
                (1, [center[0], center[1], radius, 0.0], [0.0; 4])
            }
            GradientShape::RadialTwoCircle {
                start,
                start_radius,
                end,
                end_radius,
            } => (
                3,
                [start[0], start[1], end[0], end[1]],
                [start_radius.max(0.0), end_radius.max(0.0), 0.0, 0.0],
            ),
            GradientShape::Conic {
                center,
                start_angle,
            } => (2, [center[0], center[1], start_angle, 0.0], [0.0; 4]),
        };
        let extend = match gradient.extend {
            GradientExtend::Pad => 0,
            GradientExtend::Repeat => 1,
            GradientExtend::Reflect => 2,
        };
        let space = match gradient.color_space {
            GradientColorSpace::PremulSrgb => u32::from(gradient.linear_stops.is_some()),
            GradientColorSpace::LinearScRgb => 1,
            GradientColorSpace::Oklab => 2,
        };
        let raw_source = match space {
            0 => gradient.stops.as_slice(),
            _ => gradient
                .linear_stops
                .as_deref()
                .unwrap_or(gradient.stops.as_slice()),
        };
        let converted: Vec<(f32, [f32; 4])> = if space == 2 {
            raw_source
                .iter()
                .map(|&(offset, [r, g, b, a])| {
                    let [l, ok_a, ok_b] = if gradient.linear_stops.is_some() {
                        scene_paint::color::linear_to_oklab([r, g, b])
                    } else {
                        let (linear_rgb, _) = nana_ui_core::PaintColor::Srgb {
                            rgba: [r, g, b, 1.0],
                        }
                        .to_linear_sc_rgb();
                        scene_paint::color::linear_to_oklab(linear_rgb)
                    };
                    (offset, [l, ok_a, ok_b, a])
                })
                .collect()
        } else {
            raw_source.to_vec()
        };
        let stops: Vec<(f32, [f32; 4])> = if converted.len() <= GRADIENT_STOPS {
            converted
        } else {
            (0..GRADIENT_STOPS)
                .map(|i| {
                    let t = i as f32 / (GRADIENT_STOPS - 1) as f32;
                    (
                        t,
                        scene_paint::color::unpremultiply_rgba(
                            scene_paint::color::sample_premultiplied_stops(&converted, t),
                        ),
                    )
                })
                .collect()
        };
        let mut packed = Self::zeroed();
        packed.header = [kind, extend, stops.len() as u32, space];
        packed.geometry = geometry;
        packed.geometry2 = geometry2;
        for (index, (offset, color)) in stops.iter().enumerate() {
            packed.offsets[index / 4][index % 4] = *offset;
            packed.colors[index] = scene_paint::color::premultiply_rgba(*color);
        }
        packed
    }

    pub(in crate::scene_paint) fn from_pattern(
        pattern: &nana_ui_runtime::ResolvedPattern,
        tex_w: u32,
        tex_h: u32,
    ) -> Self {
        use nana_ui_runtime::PatternRepeat;
        let repeat_bits = match pattern.repeat {
            PatternRepeat::NoRepeat => 0u32,
            PatternRepeat::RepeatX => 1u32,
            PatternRepeat::RepeatY => 2u32,
            PatternRepeat::Repeat => 3u32,
        };
        let tw = tex_w.max(1) as f32;
        let th = tex_h.max(1) as f32;
        let (src_uv, tile_size) = match pattern.src_rect {
            Some(sr) => {
                let u0 = (sr.x / tw).clamp(0.0, 1.0);
                let v0 = (sr.y / th).clamp(0.0, 1.0);
                let u1 = ((sr.x + sr.width) / tw).clamp(u0, 1.0);
                let v1 = ((sr.y + sr.height) / th).clamp(v0, 1.0);
                let du = (u1 - u0).max(1e-6);
                let dv = (v1 - v0).max(1e-6);
                ([u0, v0, du, dv], [(du * tw).max(1.0), (dv * th).max(1.0)])
            }
            None => ([0.0, 0.0, 1.0, 1.0], [tw, th]),
        };
        let mut packed = Self::zeroed();
        packed.header = [4, repeat_bits, 0, 0];
        packed.geometry = src_uv;
        packed.geometry2 = [tile_size[0], tile_size[1], 0.0, 0.0];
        packed
    }
}

impl GpuGradient {
    /// A node's `mask-image` as the path shader evaluates it at a fragment:
    /// `to_layout` takes scene px back to layout space, where the node's box
    /// starts at `origin`.
    ///
    /// This is `mask_alpha` of `quad_paint_data.wgsl` over the node's own
    /// box, rewritten as a palette gradient: the same gradient line, the same
    /// eight stops at most, interpolated premultiplied in linear scRGB. A
    /// point past the box takes the gradient's end value. `None` for a radial
    /// gradient whose centre does not resolve, which the quad skips too.
    pub(in crate::scene_paint) fn from_node_mask(
        mask: &nana_ui_scene::NodeMask,
        to_layout: [f32; 6],
        origin: [f32; 2],
    ) -> Option<Self> {
        use nana_ui_core::CssGradient;
        let [width, height] = mask.size;
        // `geometry` lies in the box's uv, scaled per axis by `scale`.
        let (kind, geometry, scale, stops) = match &mask.gradient {
            CssGradient::Linear(linear) => {
                // `gradient_t`: t = dot(uv − ½, axis) / (|axis.x| + |axis.y|)
                // + ½, the line from ½ − d/2 to ½ + d/2 with d = axis · denom.
                let (sin, cos) = linear.angle_deg.to_radians().sin_cos();
                let denom = sin.abs() + cos.abs();
                let half = [sin * denom * 0.5, -cos * denom * 0.5];
                (
                    0,
                    [0.5 - half[0], 0.5 - half[1], 0.5 + half[0], 0.5 + half[1]],
                    [1.0, 1.0],
                    linear.stops.as_slice(),
                )
            }
            CssGradient::Radial(radial) => {
                let [cx, cy] = radial.resolved_center(width, height)?;
                if radial.circle {
                    // `radial_gradient_t`: distance in uv over the farthest
                    // corner's.
                    let farthest = (cx.max(1.0 - cx)).hypot(cy.max(1.0 - cy)).max(1e-4);
                    (
                        1,
                        [cx, cy, farthest, 0.0],
                        [1.0, 1.0],
                        radial.stops.as_slice(),
                    )
                } else {
                    // An ellipse reaching the farther side on each axis: in
                    // uv scaled by its radii it is the unit circle.
                    let rx = cx.max(1.0 - cx).max(1e-4);
                    let ry = cy.max(1.0 - cy).max(1e-4);
                    (
                        1,
                        [cx / rx, cy / ry, 1.0, 0.0],
                        [1.0 / rx, 1.0 / ry],
                        radial.stops.as_slice(),
                    )
                }
            }
        };
        let mut packed = Self::zeroed();
        let (count, colors, positions) = scene_paint::color::pack_css_stop_arrays(stops, false);
        // No stops at all is one transparent stop, as the quad reads it.
        packed.header = [kind, 0, count.max(1), 1];
        packed.geometry = geometry;
        packed.offsets[0] = [positions[0], positions[1], positions[2], positions[3]];
        packed.offsets[1] = [positions[4], positions[5], positions[6], positions[7]];
        packed.colors[..8].copy_from_slice(&colors);
        // Scene px → layout → node-local (− origin) → uv (÷ size) → `scale`.
        let [a, b, c, d, e, f] = to_layout;
        let sx = scale[0] / width;
        let sy = scale[1] / height;
        packed.space = [
            [sx * a, sy * b, sx * c, sy * d],
            [sx * (e - origin[0]), sy * (f - origin[1]), 0.0, 0.0],
        ];
        Some(packed)
    }
}
