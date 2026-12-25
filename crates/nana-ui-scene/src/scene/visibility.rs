//! Ordered bounding hierarchy. A missing bound means conservative inclusion;
//! it never means an invisible primitive or permission to reorder operations.
use super::*;

#[derive(Debug, Clone)]
pub(super) struct VisibilityIndex {
    plan: Arc<FramePlan>,
    bounds: Vec<Option<IndexBounds>>,
    leaf: usize,
    shifts: Vec<[f64; 2]>,
    has_shifts: bool,
    descendants: NodeMap<Vec<std::ops::Range<usize>>>,
    nodes: NodeMap<NodeSlots>,
    /// Coalesced primitive ranges owned by a stable origin-only run, keyed
    /// by the run handle, member snapshot and plan pointer that indexed its
    /// offsets. A reused handle with another membership cannot hit this.
    #[allow(clippy::type_complexity)]
    origin_run_ranges: HashMap<u64, (usize, Arc<[StableNodeId]>, Vec<std::ops::Range<usize>>)>,
    /// Set once the scroll fast path has moved bounds by an offset instead of
    /// re-deriving them, for [`UiScene::audit_retained_projection`].
    #[cfg(any(test, debug_assertions))]
    translated: bool,
    /// Largest edge magnitude when each leaf was derived from the scene, so
    /// [`Self::placed_mismatch`] accounts for quantization at the build offset
    /// after scrolling back near zero.
    #[cfg(debug_assertions)]
    build_scale: Vec<f32>,
}

/// Where one node's primitives sit in the operation list.
///
/// Almost every node owns exactly one, and a `Vec` for each cost an allocation
/// per node when the index is built and another per node when it is updated.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NodeSlots {
    One(usize, PrimitiveId),
    Many(Vec<(usize, PrimitiveId)>),
}

impl NodeSlots {
    fn push(&mut self, offset: usize, id: PrimitiveId) {
        match self {
            Self::One(first_offset, first_id) => {
                *self = Self::Many(vec![(*first_offset, *first_id), (offset, id)]);
            }
            Self::Many(slots) => slots.push((offset, id)),
        }
    }

    /// The operation offsets these slots occupy, appended to `out`.
    fn extend_offsets_into(&self, out: &mut Vec<usize>) {
        match self {
            Self::One(offset, _) => out.push(*offset),
            Self::Many(slots) => out.extend(slots.iter().map(|(offset, _)| *offset)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Bounds {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Bounds {
    fn from_rect(rect: SceneRect) -> Self {
        Self {
            left: rect.x,
            top: rect.y,
            right: rect.x + rect.width,
            bottom: rect.y + rect.height,
        }
    }

    fn to_rect(self) -> SceneRect {
        SceneRect {
            x: self.left,
            y: self.top,
            width: self.right - self.left,
            height: self.bottom - self.top,
        }
    }

    #[cfg(debug_assertions)]
    fn max_abs_edge(self) -> f32 {
        self.left
            .abs()
            .max(self.top.abs())
            .max(self.right.abs())
            .max(self.bottom.abs())
    }
}

/// High-precision bounds held by [`VisibilityIndex`] so repeated incremental
/// scroll and layout shifts telescope without accumulating `f32` drift.
#[derive(Debug, Clone, Copy, PartialEq)]
struct IndexBounds {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl IndexBounds {
    fn from_bounds(bounds: Bounds) -> Self {
        Self {
            left: f64::from(bounds.left),
            top: f64::from(bounds.top),
            right: f64::from(bounds.right),
            bottom: f64::from(bounds.bottom),
        }
    }

    fn from_rect(rect: SceneRect) -> Self {
        let x = f64::from(rect.x);
        let y = f64::from(rect.y);
        Self {
            left: x,
            top: y,
            right: x + f64::from(rect.width),
            bottom: y + f64::from(rect.height),
        }
    }

    #[cfg(debug_assertions)]
    fn to_bounds(self) -> Bounds {
        Bounds {
            left: self.left as f32,
            top: self.top as f32,
            right: self.right as f32,
            bottom: self.bottom as f32,
        }
    }

    fn to_rect(self) -> SceneRect {
        SceneRect {
            x: self.left as f32,
            y: self.top as f32,
            width: (self.right - self.left) as f32,
            height: (self.bottom - self.top) as f32,
        }
    }

    fn translated(self, offset: [f64; 2]) -> Self {
        Self {
            left: self.left + offset[0],
            top: self.top + offset[1],
            right: self.right + offset[0],
            bottom: self.bottom + offset[1],
        }
    }
}

fn union(a: Option<Bounds>, b: Option<Bounds>) -> Option<Bounds> {
    a.zip(b).map(|(a, b)| Bounds {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    })
}
fn union_index(a: Option<IndexBounds>, b: Option<IndexBounds>) -> Option<IndexBounds> {
    a.zip(b).map(|(a, b)| IndexBounds {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    })
}
#[cfg(test)]
fn intersects_bounds(a: Bounds, b: SceneRect) -> bool {
    intersects_box(a, Bounds::from_rect(b))
}
#[cfg(test)]
fn intersects_box(a: Bounds, b: Bounds) -> bool {
    a.left <= b.right && a.right >= b.left && a.top <= b.bottom && a.bottom >= b.top
}
fn intersects_index_box(a: IndexBounds, b: IndexBounds) -> bool {
    a.left <= b.right && a.right >= b.left && a.top <= b.bottom && a.bottom >= b.top
}
fn contains_index_bounds(outer: IndexBounds, inner: IndexBounds) -> bool {
    inner.left >= outer.left
        && inner.right <= outer.right
        && inner.top >= outer.top
        && inner.bottom <= outer.bottom
}
fn transform_bounds(bounds: Bounds, affine: AffineTransform) -> Option<Bounds> {
    if affine.is_projective() {
        return None;
    }
    let [a, b, c, d, e, f] = affine.0;
    let mut x = f32::INFINITY;
    let mut y = f32::INFINITY;
    let mut right = f32::NEG_INFINITY;
    let mut bottom = f32::NEG_INFINITY;
    for (px, py) in [
        (bounds.left, bounds.top),
        (bounds.right, bounds.top),
        (bounds.left, bounds.bottom),
        (bounds.right, bounds.bottom),
    ] {
        let tx = a * px + c * py + e;
        let ty = b * px + d * py + f;
        x = x.min(tx);
        y = y.min(ty);
        right = right.max(tx);
        bottom = bottom.max(ty);
    }
    [x, y, right, bottom]
        .iter()
        .all(|v| v.is_finite())
        .then_some(Bounds {
            left: x,
            top: y,
            right,
            bottom,
        })
}
pub(super) fn transform(bounds: SceneRect, affine: AffineTransform) -> Option<SceneRect> {
    transform_bounds(Bounds::from_rect(bounds), affine).map(Bounds::to_rect)
}

pub(super) fn exact_primitive_rect(scene: &UiScene, id: PrimitiveId) -> Option<SceneRect> {
    primitive_bounds(scene, id).map(Bounds::to_rect)
}
fn primitive_bounds(scene: &UiScene, id: PrimitiveId) -> Option<Bounds> {
    let held = scene.primitives.get(&id)?;
    let primitive = &held.primitive;
    // The geometry is in its node's coordinates: put at its origin, then
    // drawn. A cull does not need the painter's grid.
    let [ox, oy] = scene.paint_origin_of(primitive.node);
    let origin_shift = AffineTransform::from_matrix([1.0, 0.0, 0.0, 1.0, ox, oy]);
    let node_world = scene.world_transform(primitive)?;
    let world_transform = node_world.then(origin_shift);
    let draw_transform =
        super::attributes::compose_world_local(node_world, primitive.transform).then(origin_shift);
    // Destination groups need their complete source, including pixels that a
    // blur or blend can move into the viewport. Do not cull their source leaves.
    // A scroll edge fade moves none, and a long list under one must still cull.
    // The groups are the ones the primitive is painted in: a triggered menu's
    // trigger is outside the fade its hanging surface opens with, a modal's
    // scrim outside its card's.
    if scene
        .primitive_opacity_groups(primitive)
        .iter()
        .any(|group| !group.is_edge_fade_only())
    {
        return None;
    }
    let mut bounds = Bounds::from_rect(primitive.bounds);
    if let ScenePrimitiveKind::QuadBatch {
        bounds: rectangles, ..
    }
    | ScenePrimitiveKind::QuadColorBatch {
        bounds: rectangles, ..
    }
    | ScenePrimitiveKind::IconBatch {
        bounds: rectangles, ..
    } = &primitive.kind
    {
        bounds = batch_bounds(rectangles)?;
    }
    match &primitive.kind {
        ScenePrimitiveKind::Quad {
            shadow, surface, ..
        }
        | ScenePrimitiveKind::QuadBatch {
            shadow, surface, ..
        } => {
            if surface.filter.is_some() || surface.backdrop_filter.is_some() {
                return None;
            }
            let outset = shadow
                .iter()
                .chain(surface.extra_shadows.iter())
                .filter(|shadow| !shadow.inset)
                .map(|shadow| {
                    shadow.offset_x.abs().max(shadow.offset_y.abs())
                        + shadow.blur_radius * 3.0
                        + shadow.spread_radius.max(0.0)
                })
                .fold(surface.outline_width.max(0.0) + 2.0, f32::max);
            bounds.left -= outset;
            bounds.top -= outset;
            bounds.right += outset;
            bounds.bottom += outset;
        }
        // A layer's two ends must both reach the painter or neither: never
        // cull them. The painter skips a clipped one that misses the target.
        ScenePrimitiveKind::LayerBegin { .. } | ScenePrimitiveKind::LayerEnd { .. } => {
            return None;
        }
        ScenePrimitiveKind::Path { .. } => {
            // The mesh bounds already hold every vertex, shadow band
            // included. The AA fringe past them is physical pixels whatever
            // the transform: one along an edge, up to the miter limit (4) at
            // a sharp corner. Outset after the transform, so a scaled-down
            // node keeps it.
            let mut bounds = transform_bounds(bounds, draw_transform)?;
            bounds.left -= 4.0;
            bounds.top -= 4.0;
            bounds.right += 4.0;
            bounds.bottom += 4.0;
            return Some(bounds);
        }
        ScenePrimitiveKind::InlineGpu {
            node: nana_ui_scene_ir::InlineGpuNode { ink_bounds, .. },
        } => {
            if let Some(ink) = ink_bounds {
                bounds = Bounds {
                    left: ink.x,
                    top: ink.y,
                    right: ink.x + ink.width,
                    bottom: ink.y + ink.height,
                };
            }
        }
        ScenePrimitiveKind::Custom { .. } | ScenePrimitiveKind::HostTexture { .. } => {}
        ScenePrimitiveKind::Icon { .. }
        | ScenePrimitiveKind::QuadColorBatch { .. }
        | ScenePrimitiveKind::IconBatch { .. }
        | ScenePrimitiveKind::Spinner { .. } => {}
        ScenePrimitiveKind::Text {
            content,
            vertical_alignment,
            layout,
            fallback,
            rich,
            presentation,
            ..
        } => {
            if let Some(local) = text_primitive_bounds(
                primitive.bounds,
                content.as_str(),
                *vertical_alignment,
                layout.as_ref(),
                fallback.as_deref(),
                rich.as_deref(),
                presentation.as_deref(),
            ) {
                if primitive.transform == AffineTransform::IDENTITY {
                    bounds = match local_self_clip_bounds(scene, held) {
                        Some(clip) => intersect_bounds(local, clip),
                        None => local,
                    };
                } else {
                    let text_world = transform_bounds(local, draw_transform)?;
                    return Some(match self_clip_bounds(scene, held, world_transform) {
                        Some(clip) => intersect_bounds(text_world, clip),
                        None => text_world,
                    });
                }
            } else {
                return self_clip_bounds(scene, held, world_transform);
            }
        }
        ScenePrimitiveKind::Stroke {
            points,
            width,
            widths,
            ..
        } => {
            bounds = stroke_bounds(points, *width, widths)?;
        }
    }
    transform_bounds(bounds, draw_transform)
}

fn union_bounds(a: Bounds, b: Bounds) -> Bounds {
    Bounds {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

fn intersect_bounds(a: Bounds, b: Bounds) -> Bounds {
    let left = a.left.max(b.left);
    let top = a.top.max(b.top);
    let right = a.right.min(b.right);
    let bottom = a.bottom.min(b.bottom);
    if left < right && top < bottom {
        Bounds {
            left,
            top,
            right,
            bottom,
        }
    } else {
        let cx = b.left.min(b.right);
        let cy = b.top.min(b.bottom);
        Bounds {
            left: cx,
            top: cy,
            right: cx,
            bottom: cy,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn text_primitive_bounds(
    primitive_bounds: SceneRect,
    content: &str,
    vertical_alignment: nana_ui_scene_ir::TextVerticalAlignment,
    layout: Option<&nana_ui_scene_ir::RetainedTextLayout>,
    fallback: Option<&FallbackTextSpec>,
    rich: Option<&SceneRichPaint>,
    presentation: Option<&SceneGlyphPresentation>,
) -> Option<Bounds> {
    let fallback_size = fallback.map_or(0.0, |fb| fb.size);
    if ![
        primitive_bounds.x,
        primitive_bounds.y,
        primitive_bounds.width,
        primitive_bounds.height,
        fallback_size,
    ]
    .iter()
    .all(|v| v.is_finite())
    {
        return None;
    }
    if content.is_empty() || primitive_bounds.width <= 0.0 || primitive_bounds.height <= 0.0 {
        return Some(Bounds {
            left: primitive_bounds.x,
            top: primitive_bounds.y,
            right: primitive_bounds.x,
            bottom: primitive_bounds.y,
        });
    }
    // Only use RetainedTextLayout when its line-wrapping budget matches the
    // paint box, mirroring `TextPipeline::prepare` (`scene_paint/text/mod.rs`).
    let retained =
        layout.filter(|retained| retained_text_layout_matches_box(retained, primitive_bounds))?;
    let text_layout = &retained.layout;
    let (measured_width, laid_out_height) = text_layout.physical_size();
    let writing = fallback.map_or_else(
        || text_layout.writing_context(),
        |fb| nana_ui_core::WritingContext::new(fb.opentype.writing_mode, fb.opentype.direction),
    );
    let aligned = if !writing.is_vertical() {
        nana_ui_scene_ir::text_layout_origin(
            nana_ui_scene_ir::LayoutBox {
                x: primitive_bounds.x,
                y: primitive_bounds.y,
                width: primitive_bounds.width,
                height: primitive_bounds.height,
            },
            vertical_alignment,
            laid_out_height,
        )
    } else if writing.block_reversed() {
        [
            primitive_bounds.x + primitive_bounds.width - measured_width,
            primitive_bounds.y,
        ]
    } else {
        [primitive_bounds.x, primitive_bounds.y]
    };
    let vertical_layout = text_layout.is_vertical();
    let mut rect = if !vertical_layout
        && text_layout.rubies.is_empty()
        && text_layout.emphasis.is_empty()
        && text_layout.labels.is_empty()
        && text_layout.lines.len() == 1
    {
        let line = &text_layout.lines[0];
        let top = line
            .bounds
            .y
            .min(line.metrics.baseline_y_px - line.metrics.ascent_px);
        let bottom = (line.bounds.y + line.bounds.height)
            .max(line.metrics.baseline_y_px + line.metrics.descent_px);
        Bounds {
            left: aligned[0] + line.bounds.x,
            top: aligned[1] + top,
            right: aligned[0] + line.bounds.x + line.bounds.width.max(0.0),
            bottom: aligned[1] + bottom,
        }
    } else {
        let page_width = if vertical_layout {
            measured_width
        } else {
            primitive_bounds.width.max(measured_width)
        };

        let mut bounds: Option<Bounds> = None;
        for line in &text_layout.lines {
            let rect = if vertical_layout {
                let mapped = text_layout.page_rect(line.bounds, page_width);
                Bounds {
                    left: aligned[0] + mapped.x,
                    top: aligned[1] + mapped.y,
                    right: aligned[0] + mapped.x + mapped.width.max(0.0),
                    bottom: aligned[1] + mapped.y + mapped.height.max(0.0),
                }
            } else {
                let top = line
                    .bounds
                    .y
                    .min(line.metrics.baseline_y_px - line.metrics.ascent_px);
                let bottom = (line.bounds.y + line.bounds.height)
                    .max(line.metrics.baseline_y_px + line.metrics.descent_px);
                Bounds {
                    left: aligned[0] + line.bounds.x,
                    top: aligned[1] + top,
                    right: aligned[0] + line.bounds.x + line.bounds.width.max(0.0),
                    bottom: aligned[1] + bottom,
                }
            };
            bounds = Some(bounds.map_or(rect, |b| union_bounds(b, rect)));
        }
        for ruby in &text_layout.rubies {
            for run in &ruby.runs {
                let rect = Bounds {
                    left: aligned[0] + run.origin_x_px,
                    top: aligned[1] + ruby.baseline_y_px - run.font_size_px * 1.25,
                    right: aligned[0] + run.origin_x_px + run.advance_px.max(0.0),
                    bottom: aligned[1] + ruby.baseline_y_px + run.font_size_px * 0.4,
                };
                bounds = Some(bounds.map_or(rect, |b| union_bounds(b, rect)));
            }
        }
        for mark in &text_layout.emphasis {
            if let Some(runs) = text_layout.emphasis_marks.get(mark.mark as usize) {
                for run in runs {
                    let rect = Bounds {
                        left: aligned[0] + mark.x_px + run.origin_x_px,
                        top: aligned[1] + mark.baseline_y_px - run.font_size_px * 1.25,
                        right: aligned[0] + mark.x_px + run.origin_x_px + run.advance_px.max(0.0),
                        bottom: aligned[1] + mark.baseline_y_px + run.font_size_px * 0.4,
                    };
                    bounds = Some(bounds.map_or(rect, |b| union_bounds(b, rect)));
                }
            }
        }
        for label in &text_layout.labels {
            let mapped = text_layout.page_rect(label.rect, page_width);
            let rect = Bounds {
                left: aligned[0] + mapped.x,
                top: aligned[1] + mapped.y,
                right: aligned[0] + mapped.x + mapped.width.max(0.0),
                bottom: aligned[1] + mapped.y + mapped.height.max(0.0),
            };
            bounds = Some(bounds.map_or(rect, |b| union_bounds(b, rect)));
        }

        match bounds {
            Some(rect) => rect,
            None => {
                return Some(Bounds {
                    left: aligned[0],
                    top: aligned[1],
                    right: aligned[0],
                    bottom: aligned[1],
                });
            }
        }
    };

    let em = text_layout
        .runs
        .iter()
        .map(|run| run.font_size_px)
        .chain(
            text_layout
                .rubies
                .iter()
                .flat_map(|ruby| ruby.runs.iter().map(|run| run.font_size_px)),
        )
        .chain(
            text_layout
                .emphasis_marks
                .iter()
                .flat_map(|runs| runs.iter().map(|run| run.font_size_px)),
        )
        .filter(|font_size| font_size.is_finite())
        .fold(fallback_size, f32::max)
        .max(1.0);
    let glyph_pad_x = em * 0.5 + 1.0;
    let glyph_pad_y = em * 0.35 + 1.0;

    let has_decor = rich.is_some_and(SceneRichPaint::has_decoration);
    let decor_pad_y = if has_decor && !vertical_layout {
        let max_thickness = rich
            .map(|r| {
                r.all()
                    .filter_map(|fx| fx.decoration_thickness_px)
                    .filter(|t| t.is_finite() && *t > 0.0)
                    .fold(em / 10.0, f32::max)
            })
            .unwrap_or(em / 10.0);
        let max_underline_offset = text_layout
            .runs
            .iter()
            .filter(|run| run.metrics.has_decorations())
            .map(|run| run.metrics.underline_offset_px.max(0.0))
            .fold(em * 0.2, f32::max);
        max_underline_offset + max_thickness * 2.5 + 1.0
    } else {
        0.0
    };

    let mut stroke_pad = 0.0f32;
    let mut shadow_left = 0.0f32;
    let mut shadow_top = 0.0f32;
    let mut shadow_right = 0.0f32;
    let mut shadow_bottom = 0.0f32;
    let mut accumulate_shadow = |offset: [f32; 2], blur_px: f32, spread_px: f32| {
        // Matches `nana_text::raster::blur_mask`: pad = ceil(blur * 1.5) + 1.
        let blur = blur_px.clamp(0.0, 24.0);
        let spread = spread_px.max(0.0);
        let radius_pad = if blur >= 0.5 { blur * 1.5 + 2.0 } else { 1.0 } + spread;
        shadow_left = shadow_left.max((-offset[0]).max(0.0) + radius_pad);
        shadow_right = shadow_right.max(offset[0].max(0.0) + radius_pad);
        shadow_top = shadow_top.max((-offset[1]).max(0.0) + radius_pad);
        shadow_bottom = shadow_bottom.max(offset[1].max(0.0) + radius_pad);
    };
    if let Some(rich) = rich {
        for fx in rich.all() {
            if let Some(stroke) = fx.stroke {
                stroke_pad = stroke_pad.max(stroke.width_px.max(0.0) * 2.0);
            }
            for shadow in fx.shadows.iter() {
                accumulate_shadow(shadow.offset, shadow.blur_px, shadow.spread_px);
            }
        }
    }

    let (presentation_offset, max_pulse_scale) = presentation.map_or((0.0, 1.0), |pres| {
        let rise = pres
            .reveal
            .as_ref()
            .map_or(0.0, |reveal| reveal.intro.rise_px.abs());
        let reveal_pop_scale = pres.reveal.as_ref().map_or(1.0, |reveal| {
            if reveal.intro.pop
                && reveal.intro.duration_s > 0.0
                && reveal.intro.easing == nana_ui_core::GlyphEasing::BackOut
            {
                const C1: f32 = 1.70158;
                const C3: f32 = C1 + 1.0;
                let peak = 1.0 + (4.0 * C1 * C1 * C1) / (27.0 * C3 * C3);
                0.5 + 0.5 * peak + 1e-4
            } else {
                1.0
            }
        });
        let mut max_offset = 0.0f32;
        let mut max_scale = 1.0f32;
        for i in 0..pres.chain_count() {
            let mut chain_offset = 0.0f32;
            let mut chain_scale = 1.0f32;
            for fx in pres.chain(i).iter().filter(|fx| fx.is_effective()) {
                match fx.kind {
                    nana_ui_core::GlyphEffectKind::Shake
                    | nana_ui_core::GlyphEffectKind::Wave
                    | nana_ui_core::GlyphEffectKind::Jump => {
                        chain_offset += fx.amplitude.abs();
                    }
                    nana_ui_core::GlyphEffectKind::Pulse => {
                        chain_scale *= 1.0_f32.max((1.0 + fx.amplitude).abs());
                    }
                    nana_ui_core::GlyphEffectKind::Rainbow
                    | nana_ui_core::GlyphEffectKind::Flicker => {}
                }
            }
            max_offset = max_offset.max(chain_offset);
            max_scale = max_scale.max(chain_scale);
        }
        (rise + max_offset, max_scale * reveal_pop_scale)
    });

    // `Pulse` scales each glyph (including its stroke and shadow quads) about
    // its centre before `Shake`/`Wave`/`Jump`/`rise` offsets are added.
    let pulse_extra = (max_pulse_scale - 1.0).max(0.0);
    let base_x = glyph_pad_x + stroke_pad + presentation_offset;
    let base_y = glyph_pad_y + decor_pad_y + stroke_pad + presentation_offset;
    rect.left -= base_x + shadow_left + pulse_extra * (em + stroke_pad + shadow_left);
    rect.top -= base_y + shadow_top + pulse_extra * (em + stroke_pad + shadow_top);
    rect.right += base_x + shadow_right + pulse_extra * (em + stroke_pad + shadow_right);
    rect.bottom += base_y + shadow_bottom + pulse_extra * (em + stroke_pad + shadow_bottom);

    [rect.left, rect.top, rect.right, rect.bottom]
        .iter()
        .all(|v| v.is_finite())
        .then_some(rect)
}

fn stroke_bounds(points: &[[f32; 2]], width: f32, widths: &[f32]) -> Option<Bounds> {
    let first = points.first()?;
    let mut bounds = Bounds {
        left: first[0],
        top: first[1],
        right: first[0],
        bottom: first[1],
    };
    for &[x, y] in points {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        bounds = union(
            Some(bounds),
            Some(Bounds {
                left: x,
                top: y,
                right: x,
                bottom: y,
            }),
        )?;
    }
    // A full width contains endpoint discs and diagonal Square cap corners.
    // Also cover the shader's minimum local AA width; the painter expands
    // its viewport query for the remaining physical-pixel coverage.
    let mut outset = width.max(1e-5);
    for &width in std::iter::once(&width).chain(widths.iter()) {
        if !width.is_finite() {
            return None;
        }
        outset = outset.max(width);
    }
    bounds.left -= outset;
    bounds.top -= outset;
    bounds.right += outset;
    bounds.bottom += outset;
    Some(bounds)
}

fn local_self_clip_bounds(scene: &UiScene, held: &RetainedPrimitive) -> Option<Bounds> {
    let primitive = &held.primitive;
    if held.inherited_clips >= primitive.clips.len() {
        return None;
    }
    let node = scene.nodes.get(&primitive.node)?;
    let layout = UiScene::record_box(node);
    let (x, y, width, height) = nana_ui_core::box_layout::overflow_clip_rect(
        layout.x,
        layout.y,
        layout.width,
        layout.height,
        node.overflow.0.clips(),
        node.overflow.1.clips(),
    )?;
    let bounds = SceneRect {
        x,
        y,
        width,
        height,
    };
    let parent_clip_count = held.inherited_clips;
    // Some editor popups deliberately use only parent_clips. Check the
    // retained primitive's self-clip suffix rather than inferring from style.
    if !primitive
        .clips
        .iter()
        .skip(parent_clip_count)
        .any(|clip| clip.bounds == bounds && clip.transform == AffineTransform::IDENTITY)
    {
        return None;
    }
    Some(Bounds::from_rect(bounds))
}

fn self_clip_bounds(
    scene: &UiScene,
    held: &RetainedPrimitive,
    world_transform: AffineTransform,
) -> Option<Bounds> {
    transform_bounds(local_self_clip_bounds(scene, held)?, world_transform)
}

fn batch_bounds(rectangles: &[SceneRect]) -> Option<Bounds> {
    let mut result = Bounds::from_rect(*rectangles.first()?);
    for &rect in rectangles {
        if ![rect.x, rect.y, rect.width, rect.height]
            .iter()
            .all(|value| value.is_finite())
            || rect.width < 0.0
            || rect.height < 0.0
        {
            return None;
        }
        result = union(Some(result), Some(Bounds::from_rect(rect)))?;
    }
    Some(result)
}

#[cfg(any(test, debug_assertions))]
const MAX_PROJECTION_ULPS: u64 = 8;

/// Compare one projection result without turning harmless reprojection
/// rounding into a retained-scene audit failure.
///
/// Retained descendants are reprojected through a base-transform inverse,
/// while a fresh scene composes the current transform directly. Those paths
/// are mathematically equivalent but can differ by a handful of `f32` ULPs.
/// Non-finite values are deliberately never accepted as approximately equal.
#[cfg(any(test, debug_assertions))]
fn projection_component_matches(retained: f32, fresh: f32) -> bool {
    if !retained.is_finite() || !fresh.is_finite() {
        return false;
    }
    if retained.to_bits() == fresh.to_bits() {
        return true;
    }
    let ordered = |value: f32| -> u64 {
        let bits = value.to_bits();
        if bits & 0x8000_0000 != 0 {
            (!bits) as u64
        } else {
            (bits | 0x8000_0000) as u64
        }
    };
    ordered(retained).abs_diff(ordered(fresh)) <= MAX_PROJECTION_ULPS
}

#[cfg(debug_assertions)]
fn first_difference_nodes<V: std::fmt::Debug + PartialEq>(
    retained: &NodeMap<V>,
    fresh: &NodeMap<V>,
) -> Option<String> {
    let node = retained
        .keys()
        .chain(fresh.keys())
        .find(|node| retained.get(node) != fresh.get(node))?;
    Some(format!(
        "{node:?}: retained {:?} vs fresh {:?}",
        retained.get(node),
        fresh.get(node)
    ))
}

/// Compare two culling bounds edge by edge, each within
/// [`MAX_PROJECTION_ULPS`] of the largest edge of the fresh bound. The four
/// edges are the extremes of the same corners, put through the same
/// transform: each is a sum of terms about as large as the box stands far
/// from the origin, and rounds at that scale. An edge a turn brings near
/// zero is the difference of such terms, so its own ulps would read their
/// rounding as drift.
#[cfg(test)]
fn bounds_match(retained: Option<Bounds>, fresh: Option<Bounds>) -> bool {
    bounds_match_at_scale(retained, fresh, 0.0)
}

#[cfg(any(test, debug_assertions))]
fn bounds_match_at_scale(
    retained: Option<Bounds>,
    fresh: Option<Bounds>,
    extra_scale: f32,
) -> bool {
    match (retained, fresh) {
        (None, None) => true,
        (Some(retained), Some(fresh)) => {
            let edges = [
                (retained.left, fresh.left),
                (retained.top, fresh.top),
                (retained.right, fresh.right),
                (retained.bottom, fresh.bottom),
            ];
            let scale = edges
                .iter()
                .map(|(_, fresh)| fresh.abs())
                .fold(extra_scale.abs(), f32::max);
            // The spacing of `f32` at the box's scale.
            let ulp = f32::from_bits(scale.to_bits() + 1) - scale;
            edges.into_iter().all(|(retained, fresh)| {
                projection_component_matches(retained, fresh)
                    || (retained.is_finite()
                        && fresh.is_finite()
                        && (retained - fresh).abs() <= MAX_PROJECTION_ULPS as f32 * ulp)
            })
        }
        _ => false,
    }
}

impl VisibilityIndex {
    pub(super) fn new(scene: &UiScene, plan: Arc<FramePlan>) -> Self {
        #[cfg(any(test, feature = "test-counters"))]
        super::derived_counts::culling_write(|writes| writes.built += 1);
        let leaf = plan.operations.len().max(1).next_power_of_two();
        let mut index = Self {
            plan,
            bounds: vec![None; leaf * 2],
            leaf,
            shifts: vec![[0.0, 0.0]; leaf * 2],
            has_shifts: false,
            descendants: NodeMap::default(),
            nodes: NodeMap::default(),
            origin_run_ranges: HashMap::default(),
            #[cfg(any(test, debug_assertions))]
            translated: false,
            #[cfg(debug_assertions)]
            build_scale: vec![0.0; leaf],
        };
        for (offset, operation) in index.plan.operations.iter().enumerate() {
            let id = match operation {
                RenderOperation::Draw(id) | RenderOperation::InvokeCustom(id) => *id,
            };
            let leaf_bound = primitive_bounds(scene, id);
            #[cfg(debug_assertions)]
            {
                index.build_scale[offset] = leaf_bound.map_or(0.0, Bounds::max_abs_edge);
            }
            index.bounds[leaf + offset] = leaf_bound.map(IndexBounds::from_bounds);
            index
                .nodes
                .entry(id.node)
                .and_modify(|slots| slots.push(offset, id))
                .or_insert(NodeSlots::One(offset, id));
            let scroll_parent = |id| {
                scene.nodes.get(&id).and_then(|node| {
                    (!SceneTraits::has(node, SceneTraits::FIXED))
                        .then_some(node.parent)
                        .flatten()
                })
            };
            // A triggered menu surface is viewport-fixed like its content:
            // no ancestor's scroll or transform reaches it.
            let mut parent = if super::is_triggered_overlay_surface(id) {
                None
            } else {
                scroll_parent(id.node)
            };
            while let Some(id) = parent {
                let ranges = index.descendants.entry(id).or_default();
                if let Some(last) = ranges.last_mut().filter(|range| range.end == offset) {
                    last.end += 1;
                } else {
                    ranges.push(offset..offset + 1);
                }
                parent = scroll_parent(id);
            }
        }
        for offset in (1..leaf).rev() {
            index.bounds[offset] =
                union_index(index.bounds[offset * 2], index.bounds[offset * 2 + 1]);
        }
        index
    }
    /// Re-derive every bound from the current scene, keeping the structure the
    /// frame plan gave this index.
    ///
    /// The leaves this writes are exactly the ones [`Self::new`] would, so the
    /// result is a rebuild minus rebuilding `nodes` and `descendants` — which
    /// depend only on `plan.operations` and on each node's parent and
    /// `position`, and a delta that moved any of those has already dropped the
    /// frame plan and this index with it. That is worth skipping: those two
    /// maps cost an ancestor walk and a `Vec` per operation.
    pub(super) fn refresh_bounds(&mut self, scene: &UiScene) {
        #[cfg(any(test, feature = "test-counters"))]
        super::derived_counts::culling_write(|writes| writes.refresh_bounds += 1);
        // Every internal bound below is re-derived from the leaves, so nothing
        // is left owing a scroll offset.
        self.shifts.fill([0.0, 0.0]);
        self.has_shifts = false;
        // Re-derived, so no longer a translation of an older build.
        #[cfg(any(test, debug_assertions))]
        {
            self.translated = false;
            #[cfg(debug_assertions)]
            self.build_scale.fill(0.0);
        }
        let plan = Arc::clone(&self.plan);
        for (offset, operation) in plan.operations.iter().enumerate() {
            let id = match operation {
                RenderOperation::Draw(id) | RenderOperation::InvokeCustom(id) => *id,
            };
            let leaf_bound = primitive_bounds(scene, id);
            #[cfg(debug_assertions)]
            {
                self.build_scale[offset] = leaf_bound.map_or(0.0, Bounds::max_abs_edge);
            }
            self.bounds[self.leaf + offset] = leaf_bound.map(IndexBounds::from_bounds);
        }
        for offset in (1..self.leaf).rev() {
            self.bounds[offset] = union_index(self.bounds[offset * 2], self.bounds[offset * 2 + 1]);
        }
    }

    fn shift(&mut self, at: usize, offset: [f64; 2]) {
        if offset != [0.0, 0.0] {
            self.has_shifts = true;
        }
        if let Some(bounds) = self.bounds[at].as_mut() {
            *bounds = bounds.translated(offset);
        }
        self.shifts[at][0] += offset[0];
        self.shifts[at][1] += offset[1];
    }
    fn push(&mut self, at: usize) {
        let offset = std::mem::replace(&mut self.shifts[at], [0.0, 0.0]);
        if offset == [0.0, 0.0] {
            return;
        }
        self.shift(at * 2, offset);
        self.shift(at * 2 + 1, offset);
    }
    fn translate_range(
        &mut self,
        at: usize,
        start: usize,
        end: usize,
        range: &std::ops::Range<usize>,
        offset: [f64; 2],
    ) {
        if start >= range.end || end <= range.start {
            return;
        }
        if start >= range.start && end <= range.end {
            self.shift(at, offset);
            return;
        }
        self.push(at);
        let mid = (start + end) / 2;
        self.translate_range(at * 2, start, mid, range, offset);
        self.translate_range(at * 2 + 1, mid, end, range, offset);
        self.bounds[at] = union_index(self.bounds[at * 2], self.bounds[at * 2 + 1]);
    }
    /// Whether anything under `root` paints: a subtree with nothing to cull
    /// has no bounds to move.
    pub(super) fn paints_under(&self, root: StableNodeId) -> bool {
        self.descendants.contains_key(&root)
    }

    fn leaf_bounds(&self, offset: usize) -> Option<IndexBounds> {
        let at = self.leaf + offset;
        let mut bounds = self.bounds.get(at).copied().flatten()?;
        if !self.has_shifts {
            return Some(bounds);
        }
        let mut ancestor = at >> 1;
        while ancestor >= 1 {
            let shift = self.shifts[ancestor];
            if shift != [0.0, 0.0] {
                bounds = bounds.translated(shift);
            }
            ancestor >>= 1;
        }
        Some(bounds)
    }

    fn query_range_bounds(
        &self,
        at: usize,
        start: usize,
        end: usize,
        range: &std::ops::Range<usize>,
        pending_shift: [f64; 2],
    ) -> Option<IndexBounds> {
        if start >= range.start && end <= range.end {
            let bounds = self.bounds[at]?;
            return Some(if pending_shift != [0.0, 0.0] {
                bounds.translated(pending_shift)
            } else {
                bounds
            });
        }
        let next_shift = if self.has_shifts {
            [
                pending_shift[0] + self.shifts[at][0],
                pending_shift[1] + self.shifts[at][1],
            ]
        } else {
            pending_shift
        };
        let mid = (start + end) / 2;
        let left_hit = range.start < mid;
        let right_hit = range.end > mid;
        match (left_hit, right_hit) {
            (true, false) => self.query_range_bounds(at * 2, start, mid, range, next_shift),
            (false, true) => self.query_range_bounds(at * 2 + 1, mid, end, range, next_shift),
            (true, true) => {
                let left = self.query_range_bounds(at * 2, start, mid, range, next_shift)?;
                let right = self.query_range_bounds(at * 2 + 1, mid, end, range, next_shift)?;
                union_index(Some(left), Some(right))
            }
            (false, false) => unreachable!("empty visibility range query"),
        }
    }

    /// Exact expanded world-space AABB of all primitives owned by `id`, or
    /// `None` if any primitive of `id` lacks exact bounds. Returns an empty
    /// rect when `id` paints no primitives.
    pub(super) fn node_bounds(&self, id: StableNodeId) -> Option<SceneRect> {
        let Some(slots) = self.nodes.get(&id) else {
            return Some(super::damage::EMPTY_SCENE_RECT);
        };
        let mut combined = super::damage::EMPTY_SCENE_RECT;
        match slots {
            NodeSlots::One(offset, _) => {
                combined =
                    super::damage::union_scene_rect(combined, self.leaf_bounds(*offset)?.to_rect());
            }
            NodeSlots::Many(list) => {
                for &(offset, _) in list {
                    combined = super::damage::union_scene_rect(
                        combined,
                        self.leaf_bounds(offset)?.to_rect(),
                    );
                }
            }
        }
        Some(combined)
    }

    /// Exact expanded world-space AABB of `root` and every non-fixed
    /// descendant tracked under `root`, or `None` if any leaf lacks exact
    /// bounds.
    pub(super) fn subtree_bounds(&self, root: StableNodeId) -> Option<SceneRect> {
        let mut combined = self.node_bounds(root)?;
        if let Some(ranges) = self.descendants.get(&root) {
            for range in ranges {
                if range.is_empty() {
                    continue;
                }
                let bounds = self.query_range_bounds(1, 0, self.leaf, range, [0.0, 0.0])?;
                combined = super::damage::union_scene_rect(combined, bounds.to_rect());
            }
        }
        Some(combined)
    }

    pub(super) fn translate_subtree(&mut self, root: StableNodeId, offset: [f64; 2]) {
        #[cfg(any(test, feature = "test-counters"))]
        super::derived_counts::culling_write(|writes| writes.translate_subtree += 1);
        if let Some(ranges) = self.descendants.get(&root).cloned() {
            #[cfg(any(test, debug_assertions))]
            {
                self.translated = true;
            }
            for range in ranges {
                self.translate_range(1, 0, self.leaf, &range, offset);
            }
        }
    }

    /// Translate every primitive under one stable run by a uniform page
    /// shift. The first update coalesces the members' descendant ranges;
    /// later updates touch those ranges rather than visiting every member.
    fn origin_run_ranges(
        &mut self,
        run: u64,
        members: &Arc<[StableNodeId]>,
    ) -> Vec<std::ops::Range<usize>> {
        let plan = Arc::as_ptr(&self.plan) as usize;
        if let Some((indexed, cached_members, ranges)) = self.origin_run_ranges.get(&run)
            && *indexed == plan
            && (Arc::ptr_eq(cached_members, members) || cached_members.as_ref() == members.as_ref())
        {
            return ranges.clone();
        }
        let mut ranges = Vec::new();
        for &member in members.iter() {
            if let Some(found) = self.descendants.get(&member) {
                ranges.extend(found.iter().cloned());
            }
        }
        ranges.sort_unstable_by_key(|range| (range.start, range.end));
        let mut merged: Vec<std::ops::Range<usize>> = Vec::with_capacity(ranges.len());
        for range in ranges {
            if let Some(last) = merged.last_mut()
                && range.start <= last.end
            {
                last.end = last.end.max(range.end);
                continue;
            }
            merged.push(range);
        }
        self.origin_run_ranges
            .insert(run, (plan, Arc::clone(members), merged.clone()));
        merged
    }

    pub(super) fn translate_origin_run(
        &mut self,
        run: u64,
        members: &Arc<[StableNodeId]>,
        offset: [f64; 2],
    ) {
        let ranges = self.origin_run_ranges(run, members);
        #[cfg(any(test, debug_assertions))]
        {
            self.translated = true;
        }
        for range in ranges {
            self.translate_range(1, 0, self.leaf, &range, offset);
        }
    }

    pub(super) fn origin_run_bounds(
        &mut self,
        run: u64,
        members: &Arc<[StableNodeId]>,
    ) -> Option<SceneRect> {
        let ranges = self.origin_run_ranges(run, members);
        let mut combined = super::damage::EMPTY_SCENE_RECT;
        for range in ranges {
            let bounds = self.query_range_bounds(1, 0, self.leaf, &range, [0.0, 0.0])?;
            combined = super::damage::union_scene_rect(combined, bounds.to_rect());
        }
        Some(combined)
    }

    /// The same combined run bounds before a delta writes anything, from the
    /// retained coalesced ranges when they still describe this member
    /// snapshot, else directly from the members' cached subtrees.
    pub(super) fn origin_run_bounds_before(
        &self,
        run: u64,
        members: &Arc<[StableNodeId]>,
    ) -> Option<SceneRect> {
        let plan = Arc::as_ptr(&self.plan) as usize;
        if let Some((indexed, cached_members, ranges)) = self.origin_run_ranges.get(&run)
            && *indexed == plan
            && (Arc::ptr_eq(cached_members, members) || cached_members.as_ref() == members.as_ref())
        {
            let mut combined = super::damage::EMPTY_SCENE_RECT;
            for range in ranges {
                let bounds = self.query_range_bounds(1, 0, self.leaf, range, [0.0, 0.0])?;
                combined = super::damage::union_scene_rect(combined, bounds.to_rect());
            }
            return Some(combined);
        }
        members
            .iter()
            .try_fold(super::damage::EMPTY_SCENE_RECT, |combined, &member| {
                self.subtree_bounds(member)
                    .map(|bounds| super::damage::union_scene_rect(combined, bounds))
            })
    }

    pub(super) fn invalidate_origin_runs(&mut self) {
        self.origin_run_ranges.clear();
    }

    pub(super) fn remove_origin_run(&mut self, run: u64) {
        self.origin_run_ranges.remove(&run);
    }
    /// Recompute every projected bound under `root`, in place.
    ///
    /// What an ancestor's transform changes is where its subtree lands, not
    /// which primitives are in it. Throwing the index away would hash every
    /// node in the document again and walk every parent chain to rebuild the
    /// subtree ranges — and it would do that for the primitives that did not
    /// move as well as the ones that did.
    ///
    /// Viewport-fixed descendants are not in `descendants`, which is what makes
    /// skipping them right: layout resolves them against the viewport, so an
    /// ancestor's transform never reached them in the first place.
    pub(super) fn refresh_subtree(&mut self, scene: &UiScene, root: StableNodeId) {
        #[cfg(any(test, feature = "test-counters"))]
        super::derived_counts::culling_write(|writes| writes.refresh_subtree += 1);
        let Some(ranges) = self.descendants.get(&root).cloned() else {
            return;
        };
        let plan = Arc::clone(&self.plan);
        self.refresh_runs(scene, &plan, 1, 0, self.leaf, &ranges);
    }

    /// Computes again what lies in `runs`, which are in order and apart, in
    /// one walk: what two of them have above them both is put together once.
    fn refresh_runs(
        &mut self,
        scene: &UiScene,
        plan: &FramePlan,
        at: usize,
        start: usize,
        end: usize,
        runs: &[std::ops::Range<usize>],
    ) {
        let runs = &runs[runs.partition_point(|run| run.end <= start)..];
        let runs = &runs[..runs.partition_point(|run| run.start < end)];
        let Some(first) = runs.first() else {
            return;
        };
        if end - start == 1 {
            let leaf_bound = match plan.operations.get(start) {
                Some(RenderOperation::Draw(id) | RenderOperation::InvokeCustom(id)) => {
                    primitive_bounds(scene, *id)
                }
                _ => None,
            };
            #[cfg(debug_assertions)]
            {
                if start < self.build_scale.len() {
                    self.build_scale[start] = leaf_bound.map_or(0.0, Bounds::max_abs_edge);
                }
            }
            self.bounds[at] = leaf_bound.map(IndexBounds::from_bounds);
            self.shifts[at] = [0.0, 0.0];
            return;
        }
        if start >= first.start && end <= first.end {
            // Everything under here is about to be recomputed from the scene,
            // so a translation still owed to it has nothing left to translate.
            self.shifts[at] = [0.0, 0.0];
        } else {
            self.push(at);
        }
        let mid = (start + end) / 2;
        self.refresh_runs(scene, plan, at * 2, start, mid, runs);
        self.refresh_runs(scene, plan, at * 2 + 1, mid, end, runs);
        self.bounds[at] = union_index(self.bounds[at * 2], self.bounds[at * 2 + 1]);
    }

    /// Recompute the bounds of the primitives `changed` owns.
    ///
    /// By the runs they occupy rather than one at a time: a node's primitives
    /// are consecutive in paint order and so are the nodes of a subtree, so a
    /// delta that rebuilt a whole column is a handful of runs, and one walk
    /// covers them all: O(n), and not O(n log n), on the frame where
    /// everything changed.
    pub(super) fn update(&mut self, scene: &UiScene, changed: &[StableNodeId]) {
        #[cfg(any(test, feature = "test-counters"))]
        if !changed.is_empty() {
            super::derived_counts::culling_write(|writes| writes.update += 1);
        }
        // Collected first, and into one `Vec` for the whole update rather than
        // one per node: the walk below needs `&mut self`, and the offsets
        // have to be sorted before they can be read as runs.
        let mut offsets = Vec::with_capacity(changed.len());
        for node in changed {
            if let Some(found) = self.nodes.get(node) {
                found.extend_offsets_into(&mut offsets);
            }
        }
        if offsets.is_empty() {
            return;
        }
        offsets.sort_unstable();
        let plan = Arc::clone(&self.plan);
        let mut runs: Vec<std::ops::Range<usize>> = Vec::new();
        for offset in offsets {
            match runs.last_mut() {
                Some(run) if offset < run.end => {}
                Some(run) if offset == run.end => run.end += 1,
                _ => runs.push(offset..offset + 1),
            }
        }
        self.refresh_runs(scene, &plan, 1, 0, self.leaf, &runs);
    }
    /// Whether the scroll fast path has shifted this index since it was last
    /// derived from the scene.
    #[cfg(any(test, debug_assertions))]
    pub(super) fn translated(&self) -> bool {
        self.translated
    }

    /// The first thing a query reads that this index and the ground truth
    /// disagree on, or `None` when they are bitwise equal.
    ///
    /// Bitwise, because bounds are produced by the same arithmetic on both
    /// sides: an index that is still valid compares equal exactly, and
    /// anything looser would miss a bound that drifted by an ulp and then
    /// culled a primitive a pixel early.
    ///
    /// It names *what* differs rather than *that* something does. The two
    /// failures it catches read the same in decimal and call for opposite
    /// fixes: a bound off by an ulp is an arithmetic path that wants sharing,
    /// a bound left over from before a mutation is a delta that skipped a
    /// refresh.
    #[cfg(debug_assertions)]
    pub(super) fn mismatch(&self, other: &Self) -> Option<String> {
        fn rect_bits(rect: &Option<IndexBounds>) -> Option<[u64; 4]> {
            rect.map(|rect| {
                [
                    rect.left.to_bits(),
                    rect.top.to_bits(),
                    rect.right.to_bits(),
                    rect.bottom.to_bits(),
                ]
            })
        }
        fn first_difference<V: std::fmt::Debug + PartialEq>(
            what: &str,
            retained: &NodeMap<V>,
            fresh: &NodeMap<V>,
        ) -> Option<String> {
            let node = retained
                .keys()
                .chain(fresh.keys())
                .find(|node| retained.get(node) != fresh.get(node))?;
            let (retained, fresh) = (retained.get(node), fresh.get(node));
            Some(format!(
                "{what}[{node:?}]: retained {retained:?} vs fresh {fresh:?}"
            ))
        }
        // The audit builds the other index from the plan this one holds, so
        // `leaf`, `plan` and both vector lengths agree by construction.
        // Without `translate_subtree`, every bound is computed forward by the
        // exact same arithmetic as a fresh build, so retained and fresh match
        // bit for bit.
        for (at, (retained, fresh)) in self.bounds.iter().zip(&other.bounds).enumerate() {
            let (retained_bits, fresh_bits) = (rect_bits(retained), rect_bits(fresh));
            if retained_bits != fresh_bits {
                let origin = self.slot_origin(at);
                return Some(format!(
                    "bounds[{at}] {origin}: retained {retained:?} {retained_bits:?} vs fresh {fresh:?} {fresh_bits:?}"
                ));
            }
        }
        for (at, (retained, fresh)) in self.shifts.iter().zip(&other.shifts).enumerate() {
            if (*retained).map(f64::to_bits) != (*fresh).map(f64::to_bits) {
                let origin = self.slot_origin(at);
                return Some(format!(
                    "shifts[{at}] {origin}: retained {retained:?} vs fresh {fresh:?}"
                ));
            }
        }
        first_difference("nodes", &self.nodes, &other.nodes)
            .or_else(|| first_difference("descendants", &self.descendants, &other.descendants))
    }

    /// Each leaf's bound where a query finds it -- the one held, moved by
    /// every translation still owed to it from above -- against `fresh`'s,
    /// for an index the scroll and move fast paths have translated: their
    /// internal bounds and pending shifts differ from a fresh build's by
    /// construction, what a query reads at a leaf must not. Every internal
    /// bound, placed the same way, must still cover its children.
    #[cfg(debug_assertions)]
    pub(super) fn placed_mismatch(&self, fresh: &Self) -> Option<String> {
        let mut owed = vec![[0.0f64, 0.0]; self.bounds.len()];
        for at in 2..self.bounds.len() {
            let parent = at / 2;
            owed[at] = [
                owed[parent][0] + self.shifts[parent][0],
                owed[parent][1] + self.shifts[parent][1],
            ];
        }
        let placed = |at: usize| self.bounds[at].map(|bounds| bounds.translated(owed[at]));
        for offset in 0..self.plan.operations.len() {
            let at = self.leaf + offset;
            let retained = placed(at).map(IndexBounds::to_bounds);
            let fresh_leaf = fresh.bounds[at].map(IndexBounds::to_bounds);
            if !bounds_match_at_scale(retained, fresh_leaf, self.build_scale[offset]) {
                let origin = self.slot_origin(at);
                return Some(format!(
                    "leaf bounds[{at}] {origin}: retained {:?} (held {:?}, owed {:?}) vs fresh {:?}",
                    retained,
                    self.bounds[at].map(IndexBounds::to_bounds),
                    owed[at],
                    fresh_leaf
                ));
            }
        }
        for at in (1..self.leaf).rev() {
            let Some(cover) = placed(at) else {
                continue;
            };
            for child in [at * 2, at * 2 + 1] {
                let covered = match placed(child) {
                    Some(inner) => {
                        let slack = |a: f64| a.abs().max(1.0) * 1e-5;
                        cover.left <= inner.left + slack(inner.left)
                            && cover.top <= inner.top + slack(inner.top)
                            && cover.right >= inner.right - slack(inner.right)
                            && cover.bottom >= inner.bottom - slack(inner.bottom)
                    }
                    // An unknown child is conservatively visible; a bounded
                    // parent over it would cull it.
                    None => child >= self.leaf + self.plan.operations.len(),
                };
                if !covered {
                    return Some(format!(
                        "bounds[{at}] {:?} does not cover bounds[{child}] {:?} {}",
                        cover,
                        placed(child),
                        self.slot_origin(child)
                    ));
                }
            }
        }
        first_difference_nodes(&self.nodes, &fresh.nodes)
            .or_else(|| first_difference_nodes(&self.descendants, &fresh.descendants))
    }

    /// Which operation, primitive and node a bounds or shift slot belongs to.
    #[cfg(debug_assertions)]
    fn slot_origin(&self, at: usize) -> String {
        let Some(offset) = at.checked_sub(self.leaf) else {
            let (left, right) = (at * 2, at * 2 + 1);
            return format!("(internal, union of slots {left} and {right})");
        };
        let Some(operation) = self.plan.operations.get(offset) else {
            let total = self.plan.operations.len();
            return format!("(padding leaf, past all {total} operations)");
        };
        match operation {
            RenderOperation::Draw(id) | RenderOperation::InvokeCustom(id) => {
                let node = id.node;
                format!("(operation {offset} {operation:?} on node {node:?})")
            }
        }
    }

    fn visit(
        &self,
        at: usize,
        start: usize,
        end: usize,
        viewport: IndexBounds,
        out: &mut impl FnMut(std::ops::Range<usize>),
    ) {
        if start >= self.plan.operations.len() {
            return;
        }
        if let Some(bounds) = self.bounds[at] {
            if !intersects_index_box(bounds, viewport) {
                return;
            }
            // Any tree slot with `Some(bounds)` has no padding leaves and no
            // unbounded children, so full containment proves every operation
            // in `start..end` is visible.
            if contains_index_bounds(viewport, bounds) {
                out(start..end);
                return;
            }
        }
        if end - start == 1 {
            out(start..end);
            return;
        }
        let viewport = if self.has_shifts {
            let shift = self.shifts[at];
            if shift != [0.0, 0.0] {
                IndexBounds {
                    left: viewport.left - shift[0],
                    top: viewport.top - shift[1],
                    right: viewport.right - shift[0],
                    bottom: viewport.bottom - shift[1],
                }
            } else {
                viewport
            }
        } else {
            viewport
        };
        let mid = (start + end) / 2;
        self.visit(at * 2, start, mid, viewport, out);
        self.visit(at * 2 + 1, mid, end, viewport, out);
    }

    /// Hands `out` the operations that may reach `viewport`, as ranges of
    /// the plan's in order.
    fn visible(&self, viewport: SceneRect, out: &mut impl FnMut(std::ops::Range<usize>)) {
        if ![viewport.x, viewport.y, viewport.width, viewport.height]
            .iter()
            .all(|value| value.is_finite())
        {
            out(0..self.plan.operations.len());
            return;
        }
        self.visit(1, 0, self.leaf, IndexBounds::from_rect(viewport), out);
    }
}

impl UiScene {
    pub fn visible_operations(
        &self,
        viewport: SceneRect,
    ) -> Result<Vec<RenderOperation>, FramePlanError> {
        let index = self.culling_index()?;
        let mut out = Vec::with_capacity(index.plan.operations.len());
        index.visible(viewport, &mut |range| {
            out.extend_from_slice(&index.plan.operations[range]);
        });
        Ok(out)
    }

    /// [`Self::visible_operations`] with where the primitive of each is
    /// held, into `out`, whose allocations are kept -- and which is left as
    /// it is, with its [`VisibleDraws::version`], if it holds them already.
    pub fn visible_draws(
        &self,
        viewport: SceneRect,
        out: &mut VisibleDraws,
    ) -> Result<(), FramePlanError> {
        let index = self.culling_index()?;
        let was = std::mem::take(&mut out.ranges);
        let mut ranges = std::mem::take(&mut out.spare);
        ranges.clear();
        index.visible(viewport, &mut |range| match ranges.last_mut() {
            Some(last) if last.end == range.start => last.end = range.end,
            _ => ranges.push(range),
        });
        let same = ranges == was
            && out
                .plan
                .as_ref()
                .is_some_and(|plan| Arc::ptr_eq(plan, &index.plan));
        if !same {
            out.version = next_primitive_revision();
            out.operations.clear();
            out.handles.clear();
            for range in &ranges {
                out.operations
                    .extend_from_slice(&index.plan.operations[range.clone()]);
                out.handles
                    .extend_from_slice(&index.plan.handles[range.clone()]);
            }
            out.plan = Some(Arc::clone(&index.plan));
        }
        out.ranges = ranges;
        out.spare = was;
        Ok(())
    }

    fn culling_index(&self) -> Result<Arc<VisibilityIndex>, FramePlanError> {
        let plan = self.frame_plan()?;
        if let Some(visibility) = self.derived_visibility() {
            return Ok(visibility);
        }
        let _ = self.derived_projection();
        let visibility = Arc::new(VisibilityIndex::new(self, plan));
        self.set_derived_visibility(Arc::clone(&visibility));
        Ok(visibility)
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, bounds_match, intersects_bounds, projection_component_matches};
    use crate::SceneRect;

    #[test]
    fn projection_comparison_accepts_only_a_small_finite_ulp_drift() {
        let base = 12.0_f32;
        let within = f32::from_bits(base.to_bits() + 8);
        let outside = f32::from_bits(base.to_bits() + 9);
        assert!(projection_component_matches(base, within));
        assert!(!projection_component_matches(base, outside));
        assert!(!projection_component_matches(f32::NAN, f32::NAN));
        assert!(!projection_component_matches(f32::INFINITY, f32::INFINITY));
    }

    #[test]
    fn projection_bounds_comparison_keeps_presence_and_edges_strict() {
        let retained = Some(Bounds {
            left: 16.0,
            top: 12.0,
            right: 115.67,
            bottom: 48.0,
        });
        let fresh_bounds = Bounds {
            left: 16.0,
            top: f32::from_bits(12.0_f32.to_bits() + 6),
            right: 115.67,
            bottom: 48.0,
        };
        let fresh = Some(fresh_bounds);
        assert!(bounds_match(retained, fresh));
        assert!(!bounds_match(retained, None));
        // Edges round at the box's scale: nine ulps of its largest edge
        // off is drift.
        let ulp = f32::from_bits(115.67_f32.to_bits() + 1) - 115.67;
        assert!(!bounds_match(
            retained,
            Some(Bounds {
                top: 12.0 + 9.0 * ulp,
                ..fresh_bounds
            })
        ));
    }

    #[test]
    fn an_edge_turned_near_zero_rounds_at_the_scale_of_its_box() {
        // A row under a turned list moved by a translation of its culling
        // bounds: its left edge is the difference of terms of some hundred
        // pixels, 55 of its own ulps (and a fraction of one of the box's)
        // from a fresh projection.
        let retained = Some(Bounds {
            left: -0.77558,
            top: 144.04854,
            right: 113.47804,
            bottom: 201.87564,
        });
        let fresh = Bounds {
            left: -0.775_583_27,
            top: 144.04854,
            right: 113.47804,
            bottom: 201.87564,
        };
        assert!(bounds_match(retained, Some(fresh)));
        assert!(!bounds_match(
            retained,
            Some(Bounds {
                left: -0.7765,
                ..fresh
            })
        ));
    }

    #[test]
    fn normalized_edges_avoid_width_height_rounding_amplification() {
        let retained = Some(Bounds {
            left: 692.3333,
            top: 438.6667,
            right: 1024.333,
            bottom: 620.6667,
        });
        let fresh = Some(Bounds {
            left: 692.33374,
            top: 438.66693,
            right: 1024.333,
            bottom: 620.6664,
        });
        assert!(bounds_match(retained, fresh));
    }

    #[test]
    fn visibility_intersects_against_normalized_edges_without_round_trip() {
        let bounds = Bounds {
            left: -16_777_216.0,
            top: -16_777_216.0,
            right: 1.0,
            bottom: 1.0,
        };
        // Reconstructing the edges through width/height loses the last pixel.
        assert_eq!(Bounds::from_rect(bounds.to_rect()).right, 0.0);
        assert!(intersects_bounds(
            bounds,
            SceneRect {
                x: 0.5,
                y: 0.5,
                width: 1.0,
                height: 1.0,
            }
        ));
        assert!(!intersects_bounds(
            bounds,
            SceneRect {
                x: 2.0,
                y: 2.0,
                width: 1.0,
                height: 1.0,
            }
        ));
    }

    fn visibility_test_text_engine() -> nana_text::NativeTextEngine {
        let mut policy = nana_text::font::FallbackPolicy::empty();
        policy.set_generic(nana_text::font::GenericFamily::SansSerif, ["Noto Sans SC"]);
        let mut fonts = nana_text::font::FontSystem::with_policy(policy);
        fonts
            .register_bytes(
                std::sync::Arc::new(nana_ui_core::fonts::UI_FONT_REGULAR),
                &nana_text::font::FaceDescriptor::default(),
            )
            .expect("bundled font registers");
        nana_text::NativeTextEngine::new(fonts)
    }

    #[test]
    fn text_primitive_bounds_uses_max_run_font_size_and_multiplicative_pulse() {
        use nana_text::TextEngine as _;
        use std::sync::Arc;

        let mut engine = visibility_test_text_engine();
        let mut counters = nana_text::TextWorkCounters::default();
        let mut rich_src = nana_text::TextSource::new("AB");
        rich_src.set_spans(vec![nana_text::TextSpan {
            range: 1..2,
            style: nana_text::TextStyle {
                font_size_px: 40.0,
                ..nana_text::TextStyle::default()
            },
            composition: None,
        }]);
        let layout = engine.layout(
            nana_text::TextKind::Label,
            &rich_src,
            &nana_text::TextStyle {
                font_size_px: 10.0,
                ..nana_text::TextStyle::default()
            },
            &nana_text::TextConstraints {
                max_width_px: Some(200.0),
                ..nana_text::TextConstraints::default()
            },
            &mut counters,
        );
        let retained = nana_ui_scene_ir::RetainedTextLayout {
            id: layout.id,
            layout,
        };
        let box_rect = SceneRect {
            x: 100.0,
            y: 100.0,
            width: 200.0,
            height: 60.0,
        };

        let base_bounds = super::text_primitive_bounds(
            box_rect,
            "AB",
            nana_ui_scene_ir::TextVerticalAlignment::Top,
            Some(&retained),
            None,
            None,
            None,
        )
        .unwrap();

        let rich = crate::SceneRichPaint::new(
            crate::SceneTextEffects {
                stroke: Some(nana_ui_core::RichTextStroke {
                    width_px: 3.0,
                    color: nana_ui_core::PaintColor::srgb([1.0, 1.0, 1.0, 1.0]),
                    join: nana_ui_core::TextStrokeJoin::Round,
                    placement: nana_ui_core::TextStrokePlacement::Under,
                }),
                shadows: Arc::from([nana_ui_core::RichTextShadow {
                    offset: [10.0, 0.0],
                    blur_px: 4.0,
                    spread_px: 0.0,
                    color: nana_ui_core::PaintColor::srgb([0.0, 0.0, 0.0, 1.0]),
                }]),
                ..crate::SceneTextEffects::default()
            },
            Vec::new(),
        );
        let pulse =
            |amp| nana_ui_core::GlyphEffect::new(nana_ui_core::GlyphEffectKind::Pulse, amp, 1.0);
        let pres = crate::SceneGlyphPresentation {
            transitions: Default::default(),
            effects: Arc::from([]),
            effect_chains: Arc::from([nana_ui_core::GlyphEffectChain(Arc::from([
                pulse(0.5),
                pulse(1.0),
            ]))]),
            cluster_effects: Arc::from([0u16, 0u16]),
            reveal: None,
            writing_mode: nana_ui_core::WritingModeSpec::HorizontalTb,
        };

        let unpulsed = super::text_primitive_bounds(
            box_rect,
            "AB",
            nana_ui_scene_ir::TextVerticalAlignment::Top,
            Some(&retained),
            None,
            rich.as_deref(),
            None,
        )
        .unwrap();
        let pulsed = super::text_primitive_bounds(
            box_rect,
            "AB",
            nana_ui_scene_ir::TextVerticalAlignment::Top,
            Some(&retained),
            None,
            rich.as_deref(),
            Some(&pres),
        )
        .unwrap();

        // Chained Pulse(0.5) * Pulse(1.0) -> max_pulse_scale = 1.5 * 2.0 = 3.0 -> pulse_extra = 2.0.
        // Effective em = 40.0 (from run), stroke_pad = 6.0, shadow_right = 10 + (4*1.5 + 2) = 18.0.
        // Extra right outset = 2.0 * (40.0 + 6.0 + 18.0) = 128.0 (vs 1.5*(10+6) if buggy).
        let extra_right = pulsed.right - unpulsed.right;
        assert!(
            (extra_right - 128.0).abs() < 0.01,
            "expected multiplicative pulse outset over max run em + stroke + shadow = 128.0, got {extra_right} (base {base_bounds:?}, unpulsed {unpulsed:?}, pulsed {pulsed:?})"
        );
    }

    #[test]
    fn text_primitive_bounds_handles_negative_pulse_backout_pop_and_emphasis_em() {
        use nana_text::TextEngine as _;
        use std::sync::Arc;

        let mut engine = visibility_test_text_engine();
        let mut counters = nana_text::TextWorkCounters::default();
        let mut layout = engine.layout(
            nana_text::TextKind::Label,
            &nana_text::TextSource::new("AB"),
            &nana_text::TextStyle {
                font_size_px: 10.0,
                ..nana_text::TextStyle::default()
            },
            &nana_text::TextConstraints {
                max_width_px: Some(200.0),
                ..nana_text::TextConstraints::default()
            },
            &mut counters,
        );
        // Push an emphasis mark run with 80px font size to verify `emphasis_marks` participates in `em`.
        let mut mark_run = layout.runs[0].clone();
        mark_run.font_size_px = 80.0;
        Arc::make_mut(&mut layout)
            .emphasis_marks
            .push(vec![mark_run]);
        let retained = nana_ui_scene_ir::RetainedTextLayout {
            id: layout.id,
            layout,
        };
        let box_rect = SceneRect {
            x: 50.0,
            y: 50.0,
            width: 200.0,
            height: 60.0,
        };

        let base = super::text_primitive_bounds(
            box_rect,
            "AB",
            nana_ui_scene_ir::TextVerticalAlignment::Top,
            Some(&retained),
            None,
            None,
            None,
        )
        .unwrap();

        // Negative Pulse(-3.0) reaches |1.0 + (-3.0)| = 2.0x -> pulse_extra = 1.0 over em=80.0!
        let neg_pulse =
            nana_ui_core::GlyphEffect::new(nana_ui_core::GlyphEffectKind::Pulse, -3.0, 1.0);
        let neg_pres = crate::SceneGlyphPresentation {
            transitions: Default::default(),
            effects: Arc::from([]),
            effect_chains: Arc::from([nana_ui_core::GlyphEffectChain(Arc::from([neg_pulse]))]),
            cluster_effects: Arc::from([0u16, 0u16]),
            reveal: None,
            writing_mode: nana_ui_core::WritingModeSpec::HorizontalTb,
        };
        let neg_pulsed = super::text_primitive_bounds(
            box_rect,
            "AB",
            nana_ui_scene_ir::TextVerticalAlignment::Top,
            Some(&retained),
            None,
            None,
            Some(&neg_pres),
        )
        .unwrap();
        assert!(
            (neg_pulsed.right - base.right - 80.0).abs() < 0.01,
            "negative Pulse(-3.0) with emphasis em=80.0 must outset right by 80.0, got {}",
            neg_pulsed.right - base.right
        );

        // RevealIntro { pop: true, easing: BackOut } overshoots only when duration_s > 0.0.
        let reveal_zero = nana_ui_core::RevealSchedule::uniform(std::time::Duration::ZERO, 2, 0.05)
            .intro(nana_ui_core::GlyphIntro::pop(0.0));
        let pres_zero = crate::SceneGlyphPresentation {
            transitions: Default::default(),
            effects: Arc::from([]),
            effect_chains: Arc::from([]),
            cluster_effects: Arc::from([]),
            reveal: Some(reveal_zero),
            writing_mode: nana_ui_core::WritingModeSpec::HorizontalTb,
        };
        let zero_pop = super::text_primitive_bounds(
            box_rect,
            "AB",
            nana_ui_scene_ir::TextVerticalAlignment::Top,
            Some(&retained),
            None,
            None,
            Some(&pres_zero),
        )
        .unwrap();
        assert_eq!(
            zero_pop, base,
            "zero-duration pop reveal must not overshoot"
        );

        let reveal_live = nana_ui_core::RevealSchedule::uniform(std::time::Duration::ZERO, 2, 0.05)
            .intro(nana_ui_core::GlyphIntro::pop(0.2));
        let pres_live = crate::SceneGlyphPresentation {
            transitions: Default::default(),
            effects: Arc::from([]),
            effect_chains: Arc::from([]),
            cluster_effects: Arc::from([]),
            reveal: Some(reveal_live),
            writing_mode: nana_ui_core::WritingModeSpec::HorizontalTb,
        };
        let live_pop = super::text_primitive_bounds(
            box_rect,
            "AB",
            nana_ui_scene_ir::TextVerticalAlignment::Top,
            Some(&retained),
            None,
            None,
            Some(&pres_live),
        )
        .unwrap();
        let overshoot = live_pop.right - base.right;
        assert!(
            overshoot > 3.9 && overshoot < 4.5,
            "BackOut pop reveal with duration_s > 0.0 must expand bounds by ~0.05 * em(80) = ~4.0, got {overshoot}"
        );
    }
}
