//! Shared visual building blocks: quads, images, contrast rings, focus
//! rings, strokes and batched quads.

use super::*;

pub(super) const fn corner_radii(r: f32) -> [f32; 4] {
    [r; 4]
}

fn focus_ring_corner_radius(
    style: &nana_ui_core::LayoutStyle,
    bounds: SceneRect,
    outset: f32,
) -> [f32; 4] {
    let radii = style.resolved_border_radii(bounds.width, bounds.height);
    let max_r = radii.into_iter().fold(0.0f32, f32::max);
    corner_radii(max_r + outset)
}

/// The ring's stroke width and offset, each finite and non-negative: a value
/// the theme compiler would refuse reads as the built-in one.
pub(super) fn focus_ring_stroke(ring: nana_ui_core::FocusRingMetrics) -> (f32, f32) {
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

/// The keyboard focus ring around `bounds` in `color`: the theme's stroke and
/// offset ([`nana_ui_core::ThemeMetrics::focus_ring`]), pushed `extra_gap`
/// further out where the indicator sits inside a larger box.
pub(super) fn focus_ring_quad(
    style: &nana_ui_core::LayoutStyle,
    bounds: SceneRect,
    ring: nana_ui_core::FocusRingMetrics,
    extra_gap: f32,
    color: nana_ui_core::PaintColor,
) -> (SceneRect, VisualQuadStyle) {
    let (width, offset) = focus_ring_stroke(ring);
    let outset = offset + extra_gap + width;
    let rect = SceneRect {
        x: bounds.x - outset,
        y: bounds.y - outset,
        width: bounds.width + outset * 2.0,
        height: bounds.height + outset * 2.0,
    };
    (
        rect,
        VisualQuadStyle {
            background: None,
            border_color: Some(color),
            border_width: width,
            corner_radius: focus_ring_corner_radius(style, rect, outset),
        },
    )
}

pub(super) struct VisualPrimitiveContext<'a> {
    pub(super) node: StableNodeId,
    pub(super) transform: AffineTransform,
    pub(super) clips: &'a Arc<[ClipRegion]>,
    pub(super) opacity: f32,
    pub(super) z_index: i32,
    pub(super) document_order: usize,
}

pub(super) struct VisualQuadStyle {
    pub(super) background: Option<nana_ui_core::PaintColor>,
    pub(super) border_color: Option<nana_ui_core::PaintColor>,
    pub(super) border_width: f32,
    pub(super) corner_radius: [f32; 4],
}

impl VisualQuadStyle {
    /// 纯色填充：无边框、直角。装饰条、参考线、高亮底色共用。
    pub(super) fn solid(background: impl Into<nana_ui_core::PaintColor>) -> Self {
        Self {
            background: Some(background.into()),
            border_color: None,
            border_width: 0.0,
            corner_radius: corner_radii(0.0),
        }
    }
}

pub(super) fn visual_quad(
    context: &VisualPrimitiveContext<'_>,
    slot: u64,
    bounds: SceneRect,
    style: VisualQuadStyle,
) -> ScenePrimitive {
    ScenePrimitive {
        id: PrimitiveId {
            node: context.node,
            slot,
        },
        node: context.node,
        bounds,
        transform: context.transform,
        clips: Arc::clone(context.clips),
        opacity: context.opacity,
        z_index: context.z_index,
        document_order: context.document_order,
        outside_own_layer: false,
        kind: ScenePrimitiveKind::Quad {
            background: style.background,
            border_color: style.border_color,
            border_width: style.border_width,
            corner_radius: style.corner_radius,
            shadow: None,
            surface: Box::default(),
        },
    }
}

/// `ring_color` is the node's resolved [`nana_ui_scene_ir::ComputedStyle::ring_color`]:
/// an outline with no colour of its own takes it before the current colour.
pub(super) fn quad_surface_from_style(
    style: &nana_ui_core::LayoutStyle,
    ring_color: Option<[f32; 4]>,
    width: f32,
    height: f32,
) -> QuadSurfacePaint {
    let border_fallback = style.paint_colors.border;
    QuadSurfacePaint {
        presentation_masks: Vec::new(),
        background_material: style.paint.background_material.clone(),
        border_material: style.paint.border_material.clone(),
        background_image: style.paint.background_layers.first().cloned(),
        background_layers: style
            .paint
            .background_layers
            .iter()
            .skip(1)
            .cloned()
            .collect(),
        content_image: style.paint.content_image.clone(),
        mask: style.paint.mask.clone(),
        polygon_clip: style
            .paint
            .clip_path
            .as_ref()
            .and_then(|path| path.resolve_polygon_points(width, height)),
        filter: style.paint.filter.filter(|filter| !filter.is_identity()),
        backdrop_filter: style
            .paint
            .backdrop_filter
            .filter(|filter| filter.is_active()),
        extra_shadows: style
            .paint
            .box_shadows
            .iter()
            .skip(1)
            .copied()
            .map(ComponentElevation::from_box_shadow)
            .collect(),
        outline_width: if style.paint.outline.is_active() {
            style.paint.outline.width
        } else {
            0.0
        },
        // An outline never takes the border's colour: its own, then the
        // ring's theme role, then the current colour as CSS gives an outline
        // without one.
        outline_color: style
            .paint_colors
            .outline
            .filter(|c| !matches!(c, nana_ui_core::PaintColor::ThemeRole { .. }))
            .or(ring_color.map(nana_ui_core::PaintColor::srgb))
            .or(style.paint_colors.outline)
            .or(style.paint_colors.color),
        mix_blend: style.paint.mix_blend,
        border_widths: [0.0; 4],
        border_colors: [
            style.paint_colors.border_top.or(border_fallback),
            style.paint_colors.border_right.or(border_fallback),
            style.paint_colors.border_bottom.or(border_fallback),
            style.paint_colors.border_left.or(border_fallback),
        ],
        border_styles: [0; 4],
        border_image: style.paint.border_image.clone(),
        content_src_rect: None,
        content_nine_slice: None,
        content_nine_slice_fill: false,
        shadow_solid: false,
        subpixel_position: false,
    }
}

pub(super) fn visual_stroke(
    context: &VisualPrimitiveContext<'_>,
    slot: u64,
    bounds: SceneRect,
    points: Vec<[f32; 2]>,
    width: f32,
    color: nana_ui_core::PaintColor,
) -> ScenePrimitive {
    // Graph/TimeSeries keep `pattern: None`. SVG pathLength stays in SVG markup (resvg).
    ScenePrimitive {
        id: PrimitiveId {
            node: context.node,
            slot,
        },
        node: context.node,
        bounds,
        transform: context.transform,
        clips: Arc::clone(context.clips),
        opacity: context.opacity,
        z_index: context.z_index,
        document_order: context.document_order,
        outside_own_layer: false,
        kind: ScenePrimitiveKind::Stroke {
            points,
            width,
            color,
            widths: Vec::new(),
            cap: StrokeCap::Round,
            pattern: None,
        },
    }
}

/// 批次图元共用的批次壳：对逐项 bounds 求并集作为图元 bounds，kind 由
/// 调用方给出（QuadBatch / QuadColorBatch / IconBatch）。
pub(super) fn batch_primitive(
    context: &VisualPrimitiveContext<'_>,
    slot: u64,
    quad_bounds: Vec<SceneRect>,
    kind: impl FnOnce(Vec<SceneRect>) -> ScenePrimitiveKind,
) -> ScenePrimitive {
    debug_assert!(!quad_bounds.is_empty());
    let bounds = quad_bounds
        .iter()
        .copied()
        .reduce(|left, right| {
            let x = left.x.min(right.x);
            let y = left.y.min(right.y);
            let right_edge = (left.x + left.width).max(right.x + right.width);
            let bottom_edge = (left.y + left.height).max(right.y + right.height);
            SceneRect {
                x,
                y,
                width: right_edge - x,
                height: bottom_edge - y,
            }
        })
        .unwrap_or_default();
    ScenePrimitive {
        id: PrimitiveId {
            node: context.node,
            slot,
        },
        node: context.node,
        bounds,
        transform: context.transform,
        clips: Arc::clone(context.clips),
        opacity: context.opacity,
        z_index: context.z_index,
        document_order: context.document_order,
        outside_own_layer: false,
        kind: kind(quad_bounds),
    }
}

pub(super) fn visual_quad_batch(
    context: &VisualPrimitiveContext<'_>,
    slot: u64,
    bounds: impl IntoIterator<Item = SceneRect>,
    style: VisualQuadStyle,
) -> ScenePrimitive {
    let quad_bounds = bounds.into_iter().collect::<Vec<_>>();
    batch_primitive(context, slot, quad_bounds, |bounds| {
        ScenePrimitiveKind::QuadBatch {
            bounds,
            background: style.background,
            border_color: style.border_color,
            border_width: style.border_width,
            corner_radius: style.corner_radius,
            shadow: None,
            surface: Box::default(),
        }
    })
}

pub(super) fn visual_quad_color_batch(
    context: &VisualPrimitiveContext<'_>,
    slot: u64,
    items: impl IntoIterator<Item = (SceneRect, [f32; 4])>,
    style: VisualQuadStyle,
) -> ScenePrimitive {
    let (quad_bounds, colors): (Vec<SceneRect>, Vec<[f32; 4]>) = items.into_iter().unzip();
    debug_assert_eq!(quad_bounds.len(), colors.len());
    batch_primitive(context, slot, quad_bounds, |bounds| {
        ScenePrimitiveKind::QuadColorBatch {
            bounds,
            colors,
            border_color: style.border_color,
            border_width: style.border_width,
            corner_radius: style.corner_radius,
        }
    })
}
