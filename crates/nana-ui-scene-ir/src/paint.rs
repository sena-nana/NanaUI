//! Retained vector/custom-paint recording IR and Bezier curve flatteners.

use std::sync::Arc;

use i_overlay::core::fill_rule::FillRule as OverlayFill;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::simplify::SimplifyShape;
use i_overlay::float::single::SingleFloatOverlay;
use nana_ui_core::{ElevationRole, Icon, RadiusTier, SemanticColorMix, SemanticColorRole};

use crate::{ComponentElevation, LayoutBox, TextHorizontalAlignment, TextVerticalAlignment};

/// Curve flattening tolerance in logical px. Shared across `PaintPath` booleans,
/// hit-testing, Scene tessellation, and GPU rendering.
pub const PATH_FLATTEN_TOLERANCE: f32 = 0.05;

/// Maximum coordinate magnitude from the node origin before a path is treated
/// as non-drawable.
pub const MAX_PATH_COORDINATE: f32 = 1.0e6;

const MAX_CURVE_SUBDIVISIONS: u8 = 12;

/// 与下层内容的混合方式，同 CSS `mix-blend-mode` 与 Canvas Porter-Duff 合成模式。
pub type BlendMode = nana_ui_core::MixBlendMode;
/// Mask sampling mode for `PaintOp::PushMask`.
pub type MaskKind = nana_ui_core::MaskKind;

/// Single-line metrics of a laid-out [`PaintText`], in logical px.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PaintTextLineMetrics {
    pub width: f32,
    /// Distance from the text box top to this line's baseline.
    pub baseline: f32,
    pub line_height: f32,
    pub ascent: f32,
    pub descent: f32,
}

/// Measurement of a [`PaintText`] block, including per-line metrics and Canvas
/// `TextMetrics` ink bounding box extents, in logical px.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PaintTextMetrics {
    pub width: f32,
    pub height: f32,
    /// Distance from the text box top to the first line's baseline.
    pub baseline: f32,
    /// First-line font ascent above the alphabetic baseline.
    pub ascent: f32,
    /// First-line font descent below the alphabetic baseline.
    pub descent: f32,
    /// Distance left from the alignment origin to the leftmost glyph ink.
    pub actual_bounding_box_left: f32,
    /// Distance right from the alignment origin to the rightmost glyph ink.
    pub actual_bounding_box_right: f32,
    /// Distance up from the first line's baseline to the highest glyph ink.
    pub actual_bounding_box_ascent: f32,
    /// Distance down from the first line's baseline to the lowest glyph ink.
    pub actual_bounding_box_descent: f32,
    /// Per-line layout metrics, in visual line order.
    pub lines: Vec<PaintTextLineMetrics>,
}

/// 颜色：语义角色、角色混色，或者直接给定的 RGBA。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PaintColor {
    Role(SemanticColorRole),
    Mix(SemanticColorMix),
    Rgba([f32; 4]),
    /// An explicit authoring-space value shared with the CSS paint resolver.
    Authoring(nana_ui_core::PaintColor),
}

impl From<SemanticColorRole> for PaintColor {
    fn from(role: SemanticColorRole) -> Self {
        Self::Role(role)
    }
}

impl From<SemanticColorMix> for PaintColor {
    fn from(mix: SemanticColorMix) -> Self {
        Self::Mix(mix)
    }
}

impl From<[f32; 4]> for PaintColor {
    fn from(rgba: [f32; 4]) -> Self {
        Self::Rgba(rgba)
    }
}

impl From<nana_ui_core::PaintColor> for PaintColor {
    fn from(color: nana_ui_core::PaintColor) -> Self {
        Self::Authoring(color)
    }
}

/// 长度：像素，或主题圆角档位。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Radius {
    Px(f32),
    Tier(RadiusTier),
}

impl From<f32> for Radius {
    fn from(px: f32) -> Self {
        Self::Px(px)
    }
}

impl From<RadiusTier> for Radius {
    fn from(tier: RadiusTier) -> Self {
        Self::Tier(tier)
    }
}

/// 四个角的圆角，顺序为左上、右上、右下、左下。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerRadii(pub [Radius; 4]);

impl<R: Into<Radius>> From<R> for CornerRadii {
    fn from(radius: R) -> Self {
        let radius = radius.into();
        Self([radius; 4])
    }
}

impl<R: Into<Radius> + Copy> From<[R; 4]> for CornerRadii {
    fn from(radii: [R; 4]) -> Self {
        Self(radii.map(Into::into))
    }
}

/// 阴影：主题的高度档位，或者自定义参数（CSS `box-shadow` 语义，逻辑像素）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PaintShadow {
    Elevation(ElevationRole),
    Custom {
        color: PaintColor,
        offset: [f32; 2],
        blur: f32,
        spread: f32,
        inset: bool,
    },
}

impl From<ElevationRole> for PaintShadow {
    fn from(role: ElevationRole) -> Self {
        Self::Elevation(role)
    }
}

/// 填充规则，同 SVG `fill-rule` / Canvas `fill(rule)`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

/// 描边拐角的连接方式，同 Canvas `lineJoin`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// 开放路径端点的线帽，同 Canvas `lineCap`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

/// 描边参数。
#[derive(Debug, Clone, PartialEq)]
pub struct StrokeStyle {
    pub width: f32,
    pub join: LineJoin,
    pub cap: LineCap,
    pub dash: Arc<[f32]>,
    pub dash_offset: f32,
    pub miter_limit: f32,
}

impl StrokeStyle {
    pub fn new(width: f32) -> Self {
        Self {
            width,
            join: LineJoin::default(),
            cap: LineCap::default(),
            dash: Arc::from(Vec::new()),
            dash_offset: 0.0,
            miter_limit: 10.0,
        }
    }

    pub fn miter_limit(mut self, limit: f32) -> Self {
        self.miter_limit = limit;
        self
    }

    pub fn dash(mut self, pattern: impl Into<Arc<[f32]>>, offset: f32) -> Self {
        self.dash = pattern.into();
        self.dash_offset = offset;
        self
    }

    pub fn join(mut self, join: LineJoin) -> Self {
        self.join = join;
        self
    }

    pub fn cap(mut self, cap: LineCap) -> Self {
        self.cap = cap;
        self
    }
}

impl From<f32> for StrokeStyle {
    fn from(width: f32) -> Self {
        Self::new(width)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorStop {
    pub offset: f32,
    pub color: PaintColor,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GradientShape {
    Linear {
        start: [f32; 2],
        end: [f32; 2],
    },
    Radial {
        center: [f32; 2],
        radius: f32,
    },
    RadialTwoCircle {
        start: [f32; 2],
        start_radius: f32,
        end: [f32; 2],
        end_radius: f32,
    },
    Conic {
        center: [f32; 2],
        start_angle: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GradientColorSpace {
    #[default]
    PremulSrgb,
    LinearScRgb,
    Oklab,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GradientExtend {
    #[default]
    Pad,
    Repeat,
    Reflect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    pub shape: GradientShape,
    pub stops: Vec<ColorStop>,
    pub extend: GradientExtend,
    pub transform: Affine,
    pub color_space: Option<GradientColorSpace>,
}

impl Gradient {
    pub fn linear(start: [f32; 2], end: [f32; 2]) -> Self {
        Self::new(GradientShape::Linear { start, end })
    }

    pub fn radial(center: [f32; 2], radius: f32) -> Self {
        Self::new(GradientShape::Radial { center, radius })
    }

    pub fn radial_two_circle(
        start: [f32; 2],
        start_radius: f32,
        end: [f32; 2],
        end_radius: f32,
    ) -> Self {
        Self::new(GradientShape::RadialTwoCircle {
            start,
            start_radius: start_radius.max(0.0),
            end,
            end_radius: end_radius.max(0.0),
        })
    }

    pub fn elliptical_radial(center: [f32; 2], rx: f32, ry: f32, rotation: f32) -> Self {
        let (sin, cos) = rotation.sin_cos();
        let rx = rx.max(1e-4);
        let ry = ry.max(1e-4);
        let transform = [
            cos * rx,
            sin * rx,
            -sin * ry,
            cos * ry,
            center[0],
            center[1],
        ];
        Self::radial([0.0, 0.0], 1.0).transform(transform)
    }

    pub fn conic(center: [f32; 2], start_angle: f32) -> Self {
        Self::new(GradientShape::Conic {
            center,
            start_angle,
        })
    }

    fn new(shape: GradientShape) -> Self {
        Self {
            shape,
            stops: Vec::new(),
            extend: GradientExtend::default(),
            transform: AFFINE_IDENTITY,
            color_space: None,
        }
    }

    pub fn stop(mut self, offset: f32, color: impl Into<PaintColor>) -> Self {
        self.stops.push(ColorStop {
            offset,
            color: color.into(),
        });
        self
    }

    pub fn extend(mut self, extend: GradientExtend) -> Self {
        self.extend = extend;
        self
    }

    pub fn transform(mut self, transform: Affine) -> Self {
        self.transform = transform;
        self
    }

    pub fn color_space(mut self, color_space: GradientColorSpace) -> Self {
        self.color_space = Some(color_space);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PatternRepeat {
    #[default]
    Repeat,
    RepeatX,
    RepeatY,
    NoRepeat,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaintPattern {
    pub source: Arc<str>,
    pub src_rect: Option<LayoutBox>,
    pub repeat: PatternRepeat,
    pub transform: Affine,
    pub sampling: Option<nana_ui_core::ImageSampling>,
}

impl PaintPattern {
    pub fn new(source: impl Into<Arc<str>>) -> Self {
        Self {
            source: source.into(),
            src_rect: None,
            repeat: PatternRepeat::Repeat,
            transform: AFFINE_IDENTITY,
            sampling: None,
        }
    }

    pub fn with_src_rect(mut self, rect: LayoutBox) -> Self {
        self.src_rect = Some(rect);
        self
    }

    pub fn with_repeat(mut self, repeat: PatternRepeat) -> Self {
        self.repeat = repeat;
        self
    }

    pub fn with_transform(mut self, transform: Affine) -> Self {
        self.transform = transform;
        self
    }

    pub fn with_smoothing(mut self, smoothing: bool) -> Self {
        self.sampling = Some(if smoothing {
            nana_ui_core::ImageSampling::Resample
        } else {
            nana_ui_core::ImageSampling::Nearest
        });
        self
    }

    pub fn with_sampling(mut self, sampling: nana_ui_core::ImageSampling) -> Self {
        self.sampling = Some(sampling);
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaintImage {
    pub source: Arc<str>,
    pub src_rect: Option<LayoutBox>,
    pub fit: ImageFit,
    pub radii: [f32; 4],
    pub sampling: Option<nana_ui_core::ImageSampling>,
    pub nine_slice: Option<[f32; 4]>,
    pub nine_slice_fill: bool,
}

impl PaintImage {
    pub fn new(source: impl Into<Arc<str>>) -> Self {
        Self {
            source: source.into(),
            src_rect: None,
            fit: ImageFit::Fill,
            radii: [0.0; 4],
            sampling: None,
            nine_slice: None,
            nine_slice_fill: true,
        }
    }

    pub fn with_src_rect(mut self, rect: LayoutBox) -> Self {
        self.src_rect = Some(rect);
        self
    }

    pub fn with_fit(mut self, fit: ImageFit) -> Self {
        self.fit = fit;
        self
    }

    pub fn with_radii(mut self, radii: [f32; 4]) -> Self {
        self.radii = radii;
        self
    }

    pub fn with_smoothing(mut self, smoothing: bool) -> Self {
        self.sampling = Some(if smoothing {
            nana_ui_core::ImageSampling::Resample
        } else {
            nana_ui_core::ImageSampling::Nearest
        });
        self
    }

    pub fn with_sampling(mut self, sampling: nana_ui_core::ImageSampling) -> Self {
        self.sampling = Some(sampling);
        self
    }

    pub fn with_nine_slice(mut self, insets: [f32; 4], fill: bool) -> Self {
        self.nine_slice = Some(insets);
        self.nine_slice_fill = fill;
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextureRegion {
    pub source: Arc<str>,
    pub rect: LayoutBox,
}

impl TextureRegion {
    pub fn new(source: impl Into<Arc<str>>, rect: LayoutBox) -> Self {
        Self {
            source: source.into(),
            rect,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    Color(PaintColor),
    Gradient(Gradient),
    Pattern(PaintPattern),
}

impl<C: Into<PaintColor>> From<C> for Paint {
    fn from(color: C) -> Self {
        Self::Color(color.into())
    }
}

impl From<Gradient> for Paint {
    fn from(gradient: Gradient) -> Self {
        Self::Gradient(gradient)
    }
}

impl From<PaintPattern> for Paint {
    fn from(pattern: PaintPattern) -> Self {
        Self::Pattern(pattern)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedGradient {
    pub shape: GradientShape,
    pub stops: Vec<(f32, [f32; 4])>,
    pub linear_stops: Option<Vec<(f32, [f32; 4])>>,
    pub extend: GradientExtend,
    pub transform: Affine,
    pub color_space: GradientColorSpace,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedPattern {
    pub source: Arc<str>,
    pub src_rect: Option<LayoutBox>,
    pub repeat: PatternRepeat,
    pub transform: Affine,
    pub sampling: nana_ui_core::ImageSampling,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedPaint {
    Solid([f32; 4]),
    Authoring(nana_ui_core::PaintColor),
    Gradient(Arc<ResolvedGradient>),
    Pattern(Arc<ResolvedPattern>),
}

impl ResolvedPaint {
    pub fn is_invisible(&self) -> bool {
        match self {
            Self::Solid(color) => color[3] <= 0.0,
            Self::Authoring(color) => color.to_linear_sc_rgb().1 <= 0.0,
            Self::Gradient(gradient) => gradient.stops.iter().all(|(_, color)| color[3] <= 0.0),
            Self::Pattern(pattern) => pattern.source.is_empty(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImageFit {
    Fill,
    #[default]
    Contain,
    Cover,
    None,
    ScaleDown,
}

pub type Affine = [f32; 6];

pub const AFFINE_IDENTITY: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

pub fn affine_multiply(outer: Affine, inner: Affine) -> Affine {
    let [a, b, c, d, e, f] = outer;
    let [ia, ib, ic, id, ie, iff] = inner;
    [
        a * ia + c * ib,
        b * ia + d * ib,
        a * ic + c * id,
        b * ic + d * id,
        a * ie + c * iff + e,
        b * ie + d * iff + f,
    ]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathVerb {
    MoveTo([f32; 2]),
    LineTo([f32; 2]),
    QuadTo([f32; 2], [f32; 2]),
    CubicTo([f32; 2], [f32; 2], [f32; 2]),
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathBooleanOp {
    Union,
    Intersect,
    Difference,
    Xor,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PaintPath {
    verbs: Vec<PathVerb>,
    fill_rule: FillRule,
    start: Option<[f32; 2]>,
    current: Option<[f32; 2]>,
    shape_hint: Option<(LayoutBox, [f32; 4])>,
    circle_hint: bool,
}

impl PaintPath {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn verbs(&self) -> &[PathVerb] {
        &self.verbs
    }

    pub fn fill_rule(&self) -> FillRule {
        self.fill_rule
    }

    pub fn start_point(&self) -> Option<[f32; 2]> {
        self.start
    }

    pub fn current_point(&self) -> Option<[f32; 2]> {
        self.current
    }

    pub fn shape_hint(&self) -> Option<(LayoutBox, [f32; 4])> {
        self.shape_hint
    }

    pub fn as_circle(&self) -> Option<(LayoutBox, f32)> {
        self.circle_hint
            .then_some(self.shape_hint)
            .flatten()
            .map(|(rect, radii)| (rect, radii[0]))
    }

    fn clear_shape_hint(&mut self) {
        self.shape_hint = None;
        self.circle_hint = false;
    }

    pub fn is_empty(&self) -> bool {
        self.verbs.is_empty()
    }

    pub fn with_fill_rule(mut self, rule: FillRule) -> Self {
        self.fill_rule = rule;
        self
    }

    pub fn set_fill_rule(&mut self, rule: FillRule) -> &mut Self {
        self.fill_rule = rule;
        self
    }

    pub fn contains(&self, point: [f32; 2]) -> bool {
        path_contains(self, AFFINE_IDENTITY, point)
    }

    pub fn stroke_contains(&self, point: [f32; 2], stroke: &StrokeStyle) -> bool {
        stroke_contains(self, stroke, AFFINE_IDENTITY, point)
    }

    pub fn boolean(&self, other: &Self, op: PathBooleanOp) -> Self {
        let a = path_to_overlay_shapes(self);
        let b = path_to_overlay_shapes(other);
        let shapes = match op {
            PathBooleanOp::Union => {
                if a.is_empty() {
                    b
                } else if b.is_empty() {
                    a
                } else {
                    a.overlay(&b, OverlayRule::Union, OverlayFill::NonZero)
                }
            }
            PathBooleanOp::Intersect => {
                if a.is_empty() || b.is_empty() {
                    Vec::new()
                } else {
                    a.overlay(&b, OverlayRule::Intersect, OverlayFill::NonZero)
                }
            }
            PathBooleanOp::Difference => {
                if a.is_empty() {
                    Vec::new()
                } else if b.is_empty() {
                    a
                } else {
                    a.overlay(&b, OverlayRule::Difference, OverlayFill::NonZero)
                }
            }
            PathBooleanOp::Xor => {
                if a.is_empty() {
                    b
                } else if b.is_empty() {
                    a
                } else {
                    a.overlay(&b, OverlayRule::Xor, OverlayFill::NonZero)
                }
            }
        };
        overlay_shapes_to_path(&shapes)
    }

    pub fn union(&self, other: &Self) -> Self {
        self.boolean(other, PathBooleanOp::Union)
    }

    pub fn intersect(&self, other: &Self) -> Self {
        self.boolean(other, PathBooleanOp::Intersect)
    }

    pub fn difference(&self, other: &Self) -> Self {
        self.boolean(other, PathBooleanOp::Difference)
    }

    pub fn xor(&self, other: &Self) -> Self {
        self.boolean(other, PathBooleanOp::Xor)
    }

    pub fn bounds(&self) -> Option<LayoutBox> {
        let mut points = self.verbs.iter().flat_map(|verb| match *verb {
            PathVerb::MoveTo(p) | PathVerb::LineTo(p) => vec![p],
            PathVerb::QuadTo(c, p) => vec![c, p],
            PathVerb::CubicTo(a, b, p) => vec![a, b, p],
            PathVerb::Close => Vec::new(),
        });
        let first = points.next()?;
        let (min, max) = points.fold((first, first), |(min, max), p| {
            (
                [min[0].min(p[0]), min[1].min(p[1])],
                [max[0].max(p[0]), max[1].max(p[1])],
            )
        });
        Some(LayoutBox {
            x: min[0],
            y: min[1],
            width: max[0] - min[0],
            height: max[1] - min[1],
        })
    }

    pub fn transformed(&self, transform: Affine) -> Self {
        let [a, b, c, d, e, f] = transform;
        let map = |p: [f32; 2]| [a * p[0] + c * p[1] + e, b * p[0] + d * p[1] + f];
        Self {
            verbs: self
                .verbs
                .iter()
                .map(|verb| match *verb {
                    PathVerb::MoveTo(p) => PathVerb::MoveTo(map(p)),
                    PathVerb::LineTo(p) => PathVerb::LineTo(map(p)),
                    PathVerb::QuadTo(c, p) => PathVerb::QuadTo(map(c), map(p)),
                    PathVerb::CubicTo(x, y, p) => PathVerb::CubicTo(map(x), map(y), map(p)),
                    PathVerb::Close => PathVerb::Close,
                })
                .collect(),
            fill_rule: self.fill_rule,
            start: self.start.map(map),
            current: self.current.map(map),
            shape_hint: None,
            circle_hint: false,
        }
    }

    pub fn move_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.clear_shape_hint();
        self.verbs.push(PathVerb::MoveTo([x, y]));
        self.start = Some([x, y]);
        self.current = Some([x, y]);
        self
    }

    pub fn line_to(&mut self, x: f32, y: f32) -> &mut Self {
        if self.current.is_none() {
            return self.move_to(x, y);
        }
        self.clear_shape_hint();
        self.verbs.push(PathVerb::LineTo([x, y]));
        self.current = Some([x, y]);
        self
    }

    pub fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) -> &mut Self {
        if self.current.is_none() {
            self.move_to(cx, cy);
        }
        self.clear_shape_hint();
        self.verbs.push(PathVerb::QuadTo([cx, cy], [x, y]));
        self.current = Some([x, y]);
        self
    }

    pub fn cubic_to(
        &mut self,
        c1x: f32,
        c1y: f32,
        c2x: f32,
        c2y: f32,
        x: f32,
        y: f32,
    ) -> &mut Self {
        self.cubic([c1x, c1y], [c2x, c2y], [x, y])
    }

    fn cubic(&mut self, c1: [f32; 2], c2: [f32; 2], to: [f32; 2]) -> &mut Self {
        if self.current.is_none() {
            self.move_to(c1[0], c1[1]);
        }
        self.clear_shape_hint();
        self.verbs.push(PathVerb::CubicTo(c1, c2, to));
        self.current = Some(to);
        self
    }

    pub fn close(&mut self) -> &mut Self {
        if self.current.is_some() {
            self.clear_shape_hint();
            self.verbs.push(PathVerb::Close);
            self.current = self.start;
        }
        self
    }

    pub fn arc_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, radius: f32) -> &mut Self {
        self.corner_arc([x1, y1], [x2, y2], radius)
    }

    fn corner_arc(&mut self, corner: [f32; 2], to: [f32; 2], radius: f32) -> &mut Self {
        let Some(from) = self.current else {
            return self.move_to(corner[0], corner[1]);
        };
        let v1 = sub(from, corner);
        let v2 = sub(to, corner);
        let (l1, l2) = (len(v1), len(v2));
        if radius <= 0.0 || l1 < 1e-6 || l2 < 1e-6 {
            return self.line_to(corner[0], corner[1]);
        }
        let (u1, u2) = (scale(v1, 1.0 / l1), scale(v2, 1.0 / l2));
        let cos = (u1[0] * u2[0] + u1[1] * u2[1]).clamp(-1.0, 1.0);
        let theta = cos.acos();
        if theta < 1e-4 || (std::f32::consts::PI - theta) < 1e-4 {
            return self.line_to(corner[0], corner[1]);
        }
        let half = theta * 0.5;
        let mut distance = radius / half.tan();
        let mut radius = radius;
        let limit = l1.min(l2);
        if distance > limit {
            distance = limit;
            radius = distance * half.tan();
        }
        let t1 = add(corner, scale(u1, distance));
        let t2 = add(corner, scale(u2, distance));
        let bisector = add(u1, u2);
        let center = add(
            corner,
            scale(bisector, (radius / half.sin()) / len(bisector)),
        );
        let start = (t1[1] - center[1]).atan2(t1[0] - center[0]);
        let end = (t2[1] - center[1]).atan2(t2[0] - center[0]);
        let mut sweep = end - start;
        if sweep > std::f32::consts::PI {
            sweep -= std::f32::consts::TAU;
        } else if sweep < -std::f32::consts::PI {
            sweep += std::f32::consts::TAU;
        }
        self.line_to(t1[0], t1[1]);
        self.arc_segments(center, radius, start, sweep);
        self
    }

    pub fn arc(&mut self, cx: f32, cy: f32, radius: f32, start: f32, sweep: f32) -> &mut Self {
        let center = [cx, cy];
        let begin = [
            center[0] + radius * start.cos(),
            center[1] + radius * start.sin(),
        ];
        if self.current.is_some() {
            self.line_to(begin[0], begin[1]);
        } else {
            self.move_to(begin[0], begin[1]);
        }
        self.arc_segments(center, radius, start, sweep);
        self
    }

    fn arc_segments(&mut self, center: [f32; 2], radius: f32, start: f32, sweep: f32) {
        if !sweep.is_finite() || !start.is_finite() || !radius.is_finite() {
            return;
        }
        let sweep = sweep.clamp(-std::f32::consts::TAU, std::f32::consts::TAU);
        let count = (sweep.abs() / std::f32::consts::FRAC_PI_2).ceil().max(1.0) as usize;
        let step = sweep / count as f32;
        let k = 4.0 / 3.0 * (step / 4.0).tan() * radius;
        let mut angle = start;
        for _ in 0..count {
            let next = angle + step;
            let (s0, c0) = angle.sin_cos();
            let (s1, c1) = next.sin_cos();
            let p0 = [center[0] + radius * c0, center[1] + radius * s0];
            let p3 = [center[0] + radius * c1, center[1] + radius * s1];
            self.cubic(
                [p0[0] - k * s0, p0[1] + k * c0],
                [p3[0] + k * s1, p3[1] - k * c1],
                p3,
            );
            angle = next;
        }
    }

    pub fn rect(&mut self, rect: LayoutBox) -> &mut Self {
        let alone = self.verbs.is_empty();
        self.move_to(rect.x, rect.y)
            .line_to(rect.x + rect.width, rect.y)
            .line_to(rect.x + rect.width, rect.y + rect.height)
            .line_to(rect.x, rect.y + rect.height)
            .close();
        self.shape_hint = alone.then_some((rect, [0.0; 4]));
        self
    }

    pub fn rounded_rect(&mut self, rect: LayoutBox, radii: [f32; 4]) -> &mut Self {
        let alone = self.verbs.is_empty();
        let fitted = fit_radii(rect, radii);
        let [tl, tr, br, bl] = fitted;
        let (x, y, w, h) = (rect.x, rect.y, rect.width, rect.height);
        self.move_to(x + tl, y).line_to(x + w - tr, y);
        if tr > 0.0 {
            self.corner_arc([x + w, y], [x + w, y + h], tr);
        }
        self.line_to(x + w, y + h - br);
        if br > 0.0 {
            self.corner_arc([x + w, y + h], [x, y + h], br);
        }
        self.line_to(x + bl, y + h);
        if bl > 0.0 {
            self.corner_arc([x, y + h], [x, y], bl);
        }
        self.line_to(x, y + tl);
        if tl > 0.0 {
            self.corner_arc([x, y], [x + w, y], tl);
        }
        self.close();
        self.shape_hint = alone.then_some((rect, fitted));
        self
    }

    pub fn ellipse(&mut self, rect: LayoutBox) -> &mut Self {
        let alone = self.verbs.is_empty();
        let (rx, ry) = (rect.width * 0.5, rect.height * 0.5);
        let (cx, cy) = (rect.x + rx, rect.y + ry);
        let k = 0.552_284_8;
        self.move_to(cx + rx, cy)
            .cubic(
                [cx + rx, cy + ry * k],
                [cx + rx * k, cy + ry],
                [cx, cy + ry],
            )
            .cubic(
                [cx - rx * k, cy + ry],
                [cx - rx, cy + ry * k],
                [cx - rx, cy],
            )
            .cubic(
                [cx - rx, cy - ry * k],
                [cx - rx * k, cy - ry],
                [cx, cy - ry],
            )
            .cubic(
                [cx + rx * k, cy - ry],
                [cx + rx, cy - ry * k],
                [cx + rx, cy],
            )
            .close();
        if alone
            && rx.is_finite()
            && ry.is_finite()
            && rx > 0.0
            && ry > 0.0
            && (rx - ry).abs() <= 1e-4 * rx.max(ry).max(1.0)
        {
            let (circle_rect, r) = if rx == ry {
                (rect, rx)
            } else {
                let r = 0.5 * (rx + ry);
                let side = r * 2.0;
                (
                    LayoutBox {
                        x: cx - r,
                        y: cy - r,
                        width: side,
                        height: side,
                    },
                    r,
                )
            };
            self.shape_hint = Some((circle_rect, [r; 4]));
            self.circle_hint = true;
        }
        self
    }

    pub fn as_rounded_rect_corners(&self) -> Option<(LayoutBox, [f32; 4])> {
        self.shape_hint
    }

    pub fn as_rounded_rect(&self) -> Option<(LayoutBox, f32)> {
        self.shape_hint
            .as_ref()
            .copied()
            .filter(|(_, radii)| radii.iter().all(|r| (r - radii[0]).abs() < 1e-4))
            .map(|(rect, radii)| (rect, radii[0]))
    }

    pub fn from_svg(data: &str) -> Result<Self, String> {
        let mut tokens = SvgTokens::new(data);
        let mut path = Self::new();
        let mut current = [0.0f32; 2];
        let mut start = [0.0f32; 2];
        let mut last_cubic: Option<[f32; 2]> = None;
        let mut last_quad: Option<[f32; 2]> = None;
        let mut command = None;
        while let Some(next) = tokens.next_command_or_number()? {
            let letter = match next {
                SvgToken::Command(letter) => {
                    command = Some(letter);
                    letter
                }
                SvgToken::Number => {
                    tokens.unread();
                    match command {
                        Some('M') => 'L',
                        Some('m') => 'l',
                        Some('Z' | 'z') => return Err("number after closepath".into()),
                        Some(letter) => letter,
                        None => return Err("path data starts with a number".into()),
                    }
                }
            };
            let relative = letter.is_ascii_lowercase();
            let base = if relative { current } else { [0.0, 0.0] };
            let read_point = |tokens: &mut SvgTokens| -> Result<[f32; 2], String> {
                Ok([tokens.number()? + base[0], tokens.number()? + base[1]])
            };
            match letter.to_ascii_uppercase() {
                'M' => {
                    let p = read_point(&mut tokens)?;
                    path.move_to(p[0], p[1]);
                    current = p;
                    start = p;
                    last_cubic = None;
                    last_quad = None;
                }
                'L' => {
                    let p = read_point(&mut tokens)?;
                    path.line_to(p[0], p[1]);
                    current = p;
                    last_cubic = None;
                    last_quad = None;
                }
                'H' => {
                    let x = tokens.number()? + if relative { current[0] } else { 0.0 };
                    current = [x, current[1]];
                    path.line_to(current[0], current[1]);
                    last_cubic = None;
                    last_quad = None;
                }
                'V' => {
                    let y = tokens.number()? + if relative { current[1] } else { 0.0 };
                    current = [current[0], y];
                    path.line_to(current[0], current[1]);
                    last_cubic = None;
                    last_quad = None;
                }
                'C' | 'S' => {
                    let c1 = if letter.eq_ignore_ascii_case(&'S') {
                        last_cubic.map_or(current, |c| {
                            [2.0 * current[0] - c[0], 2.0 * current[1] - c[1]]
                        })
                    } else {
                        read_point(&mut tokens)?
                    };
                    let c2 = read_point(&mut tokens)?;
                    let p = read_point(&mut tokens)?;
                    path.cubic_to(c1[0], c1[1], c2[0], c2[1], p[0], p[1]);
                    current = p;
                    last_cubic = Some(c2);
                    last_quad = None;
                }
                'Q' | 'T' => {
                    let c = if letter.eq_ignore_ascii_case(&'T') {
                        last_quad.map_or(current, |c| {
                            [2.0 * current[0] - c[0], 2.0 * current[1] - c[1]]
                        })
                    } else {
                        read_point(&mut tokens)?
                    };
                    let p = read_point(&mut tokens)?;
                    path.quad_to(c[0], c[1], p[0], p[1]);
                    current = p;
                    last_quad = Some(c);
                    last_cubic = None;
                }
                'A' => {
                    let rx = tokens.number()?.abs();
                    let ry = tokens.number()?.abs();
                    let rotation = tokens.number()?.to_radians();
                    let large = tokens.flag()?;
                    let sweep = tokens.flag()?;
                    let p = read_point(&mut tokens)?;
                    for cubic in svg_arc(current, p, rx, ry, rotation, large, sweep) {
                        path.cubic_to(cubic[0], cubic[1], cubic[2], cubic[3], cubic[4], cubic[5]);
                    }
                    current = p;
                    last_cubic = None;
                    last_quad = None;
                }
                'Z' => {
                    path.close();
                    current = start;
                    last_cubic = None;
                    last_quad = None;
                }
                other => return Err(format!("unknown path command `{other}`")),
            }
        }
        Ok(path)
    }
}

enum SvgToken {
    Command(char),
    Number,
}

struct SvgTokens<'a> {
    text: &'a [u8],
    at: usize,
    last: usize,
}

impl<'a> SvgTokens<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text: text.as_bytes(),
            at: 0,
            last: 0,
        }
    }

    fn skip_separators(&mut self) {
        while self.at < self.text.len()
            && (self.text[self.at].is_ascii_whitespace() || self.text[self.at] == b',')
        {
            self.at += 1;
        }
    }

    fn next_command_or_number(&mut self) -> Result<Option<SvgToken>, String> {
        self.skip_separators();
        self.last = self.at;
        let Some(&byte) = self.text.get(self.at) else {
            return Ok(None);
        };
        if byte.is_ascii_alphabetic() && byte != b'e' && byte != b'E' {
            self.at += 1;
            return Ok(Some(SvgToken::Command(byte as char)));
        }
        self.number().map(|_| Some(SvgToken::Number))
    }

    fn unread(&mut self) {
        self.at = self.last;
    }

    fn number(&mut self) -> Result<f32, String> {
        self.skip_separators();
        let begin = self.at;
        let mut end = self.at;
        let bytes = self.text;
        if matches!(bytes.get(end), Some(b'+' | b'-')) {
            end += 1;
        }
        let mut seen_dot = false;
        while let Some(&byte) = bytes.get(end) {
            if byte.is_ascii_digit() {
                end += 1;
            } else if byte == b'.' && !seen_dot {
                seen_dot = true;
                end += 1;
            } else if (byte == b'e' || byte == b'E')
                && bytes
                    .get(end + 1)
                    .is_some_and(|next| next.is_ascii_digit() || *next == b'-' || *next == b'+')
            {
                end += 2;
                while bytes.get(end).is_some_and(u8::is_ascii_digit) {
                    end += 1;
                }
                break;
            } else {
                break;
            }
        }
        let text = std::str::from_utf8(&bytes[begin..end]).unwrap_or_default();
        let value = text
            .parse::<f32>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("expected a finite number at byte {begin}"))?;
        self.at = end;
        Ok(value)
    }

    fn flag(&mut self) -> Result<bool, String> {
        self.skip_separators();
        match self.text.get(self.at) {
            Some(b'0') => {
                self.at += 1;
                Ok(false)
            }
            Some(b'1') => {
                self.at += 1;
                Ok(true)
            }
            _ => Err(format!("expected an arc flag at byte {}", self.at)),
        }
    }
}

fn svg_arc(
    from: [f32; 2],
    to: [f32; 2],
    mut rx: f32,
    mut ry: f32,
    rotation: f32,
    large: bool,
    sweep: bool,
) -> Vec<[f32; 6]> {
    if rx < 1e-6 || ry < 1e-6 || (from[0] - to[0]).abs() + (from[1] - to[1]).abs() < 1e-6 {
        return vec![[from[0], from[1], to[0], to[1], to[0], to[1]]];
    }
    let (sin, cos) = rotation.sin_cos();
    let dx = (from[0] - to[0]) / 2.0;
    let dy = (from[1] - to[1]) / 2.0;
    let x1 = cos * dx + sin * dy;
    let y1 = -sin * dx + cos * dy;
    let lambda = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
    if lambda > 1.0 {
        let scale = lambda.sqrt();
        rx *= scale;
        ry *= scale;
    }
    let numerator = (rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1).max(0.0);
    let denominator = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let mut k = (numerator / denominator.max(1e-12)).sqrt();
    if large == sweep {
        k = -k;
    }
    let cx1 = k * rx * y1 / ry;
    let cy1 = -k * ry * x1 / rx;
    let cx = cos * cx1 - sin * cy1 + (from[0] + to[0]) / 2.0;
    let cy = sin * cx1 + cos * cy1 + (from[1] + to[1]) / 2.0;
    let angle = |ux: f32, uy: f32, vx: f32, vy: f32| {
        let dot = ux * vx + uy * vy;
        let len = ((ux * ux + uy * uy) * (vx * vx + vy * vy)).sqrt();
        let mut a = (dot / len.max(1e-12)).clamp(-1.0, 1.0).acos();
        if ux * vy - uy * vx < 0.0 {
            a = -a;
        }
        a
    };
    let start = angle(1.0, 0.0, (x1 - cx1) / rx, (y1 - cy1) / ry);
    let mut delta = angle(
        (x1 - cx1) / rx,
        (y1 - cy1) / ry,
        (-x1 - cx1) / rx,
        (-y1 - cy1) / ry,
    );
    if !sweep && delta > 0.0 {
        delta -= std::f32::consts::TAU;
    } else if sweep && delta < 0.0 {
        delta += std::f32::consts::TAU;
    }
    let count = (delta.abs() / std::f32::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let step = delta / count as f32;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let map = |x: f32, y: f32| {
        [
            cos * rx * x - sin * ry * y + cx,
            sin * rx * x + cos * ry * y + cy,
        ]
    };
    let mut out = Vec::with_capacity(count);
    let mut a = start;
    for _ in 0..count {
        let b = a + step;
        let (s0, c0) = a.sin_cos();
        let (s1, c1) = b.sin_cos();
        let p1 = map(c0 - k * s0, s0 + k * c0);
        let p2 = map(c1 + k * s1, s1 - k * c1);
        let p3 = map(c1, s1);
        out.push([p1[0], p1[1], p2[0], p2[1], p3[0], p3[1]]);
        a = b;
    }
    if let Some(last) = out.last_mut() {
        last[4] = to[0];
        last[5] = to[1];
    }
    out
}

pub fn fit_radii(rect: LayoutBox, radii: [f32; 4]) -> [f32; 4] {
    let radii = radii.map(|r| if r.is_finite() { r.max(0.0) } else { 0.0 });
    let [tl, tr, br, bl] = radii;
    let mut factor = 1.0f32;
    for (sum, side) in [
        (tl + tr, rect.width),
        (tr + br, rect.height),
        (br + bl, rect.width),
        (bl + tl, rect.height),
    ] {
        if sum > side.max(0.0) && sum > 0.0 {
            factor = factor.min(side.max(0.0) / sum);
        }
    }
    radii.map(|r| r * factor)
}

fn sub(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn add(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

fn scale(a: [f32; 2], s: f32) -> [f32; 2] {
    [a[0] * s, a[1] * s]
}

fn len(a: [f32; 2]) -> f32 {
    (a[0] * a[0] + a[1] * a[1]).sqrt()
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct BoxPaint {
    pub fill: Option<Paint>,
    pub border: Option<(PaintColor, f32)>,
    pub shadow: Option<PaintShadow>,
}

impl BoxPaint {
    pub fn fill(paint: impl Into<Paint>) -> Self {
        Self {
            fill: Some(paint.into()),
            ..Self::default()
        }
    }

    pub fn border(mut self, color: impl Into<PaintColor>, width: f32) -> Self {
        self.border = Some((color.into(), width));
        self
    }

    pub fn shadow(mut self, shadow: impl Into<PaintShadow>) -> Self {
        self.shadow = Some(shadow.into());
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PaintTextDecoration {
    pub underline: bool,
    pub line_through: bool,
    pub overline: bool,
    pub style: nana_ui_core::TextDecorationStyle,
    pub color: Option<PaintColor>,
    pub thickness: Option<f32>,
}

impl PaintTextDecoration {
    pub fn underline() -> Self {
        Self {
            underline: true,
            ..Self::default()
        }
    }

    pub fn line_through() -> Self {
        Self {
            line_through: true,
            ..Self::default()
        }
    }

    pub fn overline() -> Self {
        Self {
            overline: true,
            ..Self::default()
        }
    }

    pub fn with_underline(mut self, underline: bool) -> Self {
        self.underline = underline;
        self
    }

    pub fn with_line_through(mut self, line_through: bool) -> Self {
        self.line_through = line_through;
        self
    }

    pub fn with_overline(mut self, overline: bool) -> Self {
        self.overline = overline;
        self
    }

    pub fn style(mut self, style: nana_ui_core::TextDecorationStyle) -> Self {
        self.style = style;
        self
    }

    pub fn color(mut self, color: impl Into<PaintColor>) -> Self {
        self.color = Some(color.into());
        self
    }

    pub fn thickness(mut self, thickness: f32) -> Self {
        self.thickness = Some(thickness);
        self
    }

    pub fn is_active(&self) -> bool {
        self.underline || self.line_through || self.overline
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaintTextStroke {
    pub width: f32,
    pub paint: Paint,
    pub join: nana_ui_core::TextStrokeJoin,
    pub placement: nana_ui_core::TextStrokePlacement,
}

impl PaintTextStroke {
    pub fn new(width: f32, paint: impl Into<Paint>) -> Self {
        Self {
            width,
            paint: paint.into(),
            join: nana_ui_core::TextStrokeJoin::Round,
            placement: nana_ui_core::TextStrokePlacement::Under,
        }
    }

    pub fn join(mut self, join: nana_ui_core::TextStrokeJoin) -> Self {
        self.join = join;
        self
    }

    pub fn placement(mut self, placement: nana_ui_core::TextStrokePlacement) -> Self {
        self.placement = placement;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaintTextShadow {
    pub offset: [f32; 2],
    pub blur: f32,
    pub spread: f32,
    pub color: PaintColor,
}

impl PaintTextShadow {
    pub fn new(offset: [f32; 2], blur: f32, color: impl Into<PaintColor>) -> Self {
        Self {
            offset,
            blur,
            spread: 0.0,
            color: color.into(),
        }
    }

    pub fn spread(mut self, spread: f32) -> Self {
        self.spread = spread;
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaintText {
    pub content: Arc<str>,
    pub paint: Paint,
    pub size: Option<f32>,
    pub weight: Option<u16>,
    pub family: Option<Arc<str>>,
    pub italic: bool,
    pub line_height: Option<f32>,
    pub letter_spacing: f32,
    pub wrap: bool,
    pub max_lines: Option<u16>,
    pub horizontal: TextHorizontalAlignment,
    pub vertical: TextVerticalAlignment,
    pub decoration: Option<PaintTextDecoration>,
    pub stroke: Option<PaintTextStroke>,
    pub shadows: Vec<PaintTextShadow>,
}

impl PaintText {
    pub fn new(content: impl Into<Arc<str>>) -> Self {
        Self {
            content: content.into(),
            paint: Paint::Color(PaintColor::Role(SemanticColorRole::Text)),
            size: None,
            weight: None,
            family: None,
            italic: false,
            line_height: None,
            letter_spacing: 0.0,
            wrap: false,
            max_lines: None,
            horizontal: TextHorizontalAlignment::Start,
            vertical: TextVerticalAlignment::Center,
            decoration: None,
            stroke: None,
            shadows: Vec::new(),
        }
    }

    pub fn paint(mut self, paint: impl Into<Paint>) -> Self {
        self.paint = paint.into();
        self
    }

    pub fn color(self, color: impl Into<PaintColor>) -> Self {
        self.paint(color.into())
    }

    pub fn italic(mut self, italic: bool) -> Self {
        self.italic = italic;
        self
    }

    pub fn line_height(mut self, line_height: f32) -> Self {
        self.line_height = Some(line_height);
        self
    }

    pub fn letter_spacing(mut self, letter_spacing: f32) -> Self {
        self.letter_spacing = letter_spacing;
        self
    }

    pub fn wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self
    }

    pub fn max_lines(mut self, lines: u16) -> Self {
        self.max_lines = Some(lines);
        self
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = Some(size);
        self
    }

    pub fn weight(mut self, weight: u16) -> Self {
        self.weight = Some(weight);
        self
    }

    pub fn family(mut self, family: impl Into<Arc<str>>) -> Self {
        self.family = Some(family.into());
        self
    }

    pub fn align(
        mut self,
        horizontal: TextHorizontalAlignment,
        vertical: TextVerticalAlignment,
    ) -> Self {
        self.horizontal = horizontal;
        self.vertical = vertical;
        self
    }

    pub fn decoration(mut self, decoration: PaintTextDecoration) -> Self {
        self.decoration = Some(decoration);
        self
    }

    pub fn stroke(mut self, stroke: PaintTextStroke) -> Self {
        self.stroke = Some(stroke);
        self
    }

    pub fn shadow(mut self, shadow: PaintTextShadow) -> Self {
        self.shadows.push(shadow);
        self
    }

    pub fn shadows(mut self, shadows: impl IntoIterator<Item = PaintTextShadow>) -> Self {
        self.shadows.extend(shadows);
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedPaintTextDecoration {
    pub line: nana_ui_core::TextDecorationLine,
    pub style: nana_ui_core::TextDecorationStyle,
    pub color: Option<nana_ui_core::PaintColor>,
    pub thickness: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedPaintTextStroke {
    pub width: f32,
    pub paint: ResolvedPaint,
    pub join: nana_ui_core::TextStrokeJoin,
    pub placement: nana_ui_core::TextStrokePlacement,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResolvedPaintTextEffects {
    pub decoration: Option<ResolvedPaintTextDecoration>,
    pub stroke: Option<ResolvedPaintTextStroke>,
    pub shadows: Arc<[nana_ui_core::RichTextShadow]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaintPhase {
    BehindChildren,
    OverChildren,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PaintOp {
    DrawDefault,
    SetTransform(Affine),
    SetOpacity(f32),
    PushLayer {
        opacity: f32,
        blend: BlendMode,
    },
    PopLayer,
    PushMask {
        kind: MaskKind,
    },
    PopMask,
    FillPath {
        path: Arc<PaintPath>,
        paint: ResolvedPaint,
    },
    StrokePath {
        path: Arc<PaintPath>,
        paint: ResolvedPaint,
        stroke: StrokeStyle,
    },
    Shadow {
        path: Arc<PaintPath>,
        shadow: ComponentElevation,
    },
    RoundedRect {
        rect: LayoutBox,
        radii: [f32; 4],
        fill: Option<ResolvedPaint>,
        border: Option<([f32; 4], f32)>,
        border_paint: Option<(PaintColor, f32)>,
        shadow: Option<ComponentElevation>,
    },
    Image {
        rect: LayoutBox,
        source: Arc<str>,
        fit: ImageFit,
        sampling: nana_ui_core::ImageSampling,
        radii: [f32; 4],
        src_rect: Option<LayoutBox>,
        nine_slice: Option<[f32; 4]>,
        nine_slice_fill: bool,
    },
    TextureRegionBatch {
        source: Arc<str>,
        sampling: nana_ui_core::ImageSampling,
        items: Vec<(LayoutBox, LayoutBox)>,
    },
    FillImage {
        path: Arc<PaintPath>,
        rect: LayoutBox,
        source: Arc<str>,
        fit: ImageFit,
        sampling: nana_ui_core::ImageSampling,
    },
    Text {
        rect: LayoutBox,
        content: Arc<str>,
        paint: ResolvedPaint,
        size: f32,
        weight: Option<u16>,
        family: Option<Arc<str>>,
        italic: bool,
        line_height: Option<f32>,
        letter_spacing: f32,
        wrap: bool,
        max_lines: Option<u16>,
        horizontal: TextHorizontalAlignment,
        vertical: TextVerticalAlignment,
        effects: Option<Arc<ResolvedPaintTextEffects>>,
    },
    Icon {
        rect: LayoutBox,
        icon: Icon,
        paint: ResolvedPaint,
    },
    PushClip {
        path: Arc<PaintPath>,
    },
    PopClip,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PaintRecording {
    pub behind_children: Vec<PaintOp>,
    pub over_children: Vec<PaintOp>,
}

impl PaintRecording {
    pub fn contains(&self, local: [f32; 2], size: [f32; 2]) -> bool {
        phase_contains(&self.behind_children, local, size)
            || phase_contains(&self.over_children, local, size)
    }

    pub fn default_phase(&self) -> Option<PaintPhase> {
        let drawn = |ops: &[PaintOp]| ops.iter().any(|op| matches!(op, PaintOp::DrawDefault));
        if drawn(&self.behind_children) {
            Some(PaintPhase::BehindChildren)
        } else if drawn(&self.over_children) {
            Some(PaintPhase::OverChildren)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy)]
struct HitLayer {
    blend: BlendMode,
    visible: bool,
    mask_kind: Option<MaskKind>,
    hit: bool,
}

fn compose_hit(dst: bool, src: bool, blend: BlendMode) -> bool {
    match blend {
        BlendMode::Copy | BlendMode::DestinationAtop => src,
        BlendMode::SourceIn | BlendMode::DestinationIn | BlendMode::SourceAtop => dst && src,
        BlendMode::SourceOut => !dst && src,
        BlendMode::DestinationOut => dst && !src,
        BlendMode::Xor => dst ^ src,
        _ => dst || src,
    }
}

fn paint_has_luminance(paint: &ResolvedPaint) -> bool {
    match paint {
        ResolvedPaint::Solid([r, g, b, a]) => {
            *a > 0.0 && (0.2126 * r + 0.7152 * g + 0.0722 * b) > 1e-4
        }
        ResolvedPaint::Authoring(color) => {
            let ([r, g, b], a) = color.to_linear_sc_rgb();
            a > 0.0 && (0.2126 * r + 0.7152 * g + 0.0722 * b) > 1e-4
        }
        ResolvedPaint::Gradient(_) | ResolvedPaint::Pattern(_) => true,
    }
}

fn phase_contains(ops: &[PaintOp], p: [f32; 2], size: [f32; 2]) -> bool {
    let mut t = AFFINE_IDENTITY;
    let mut clips: Vec<(&PaintPath, Affine)> = Vec::new();
    let mut visible = true;
    let mut layers = vec![HitLayer {
        blend: BlendMode::Normal,
        visible: true,
        mask_kind: None,
        hit: false,
    }];
    let close_layer = |layers: &mut Vec<HitLayer>| {
        if layers.len() <= 1 {
            return;
        }
        let layer = layers.pop().expect("len > 1 checked above");
        let parent = layers.last_mut().expect("root layer present");
        let src = layer.hit && layer.visible;
        if layer.mask_kind.is_some() {
            parent.hit = parent.hit && src;
        } else {
            parent.hit = compose_hit(parent.hit, src, layer.blend);
        }
    };
    for op in ops {
        let luminance_mask = layers
            .last()
            .is_some_and(|l| l.mask_kind == Some(MaskKind::Luminance));
        let hit = match op {
            PaintOp::SetTransform(transform) => {
                t = *transform;
                false
            }
            PaintOp::PushClip { path } => {
                clips.push((path, t));
                false
            }
            PaintOp::PopClip => {
                clips.pop();
                false
            }
            PaintOp::FillPath { path, paint } => {
                (!luminance_mask || paint_has_luminance(paint)) && path_contains(path, t, p)
            }
            PaintOp::FillImage { path, .. } => path_contains(path, t, p),
            PaintOp::StrokePath {
                path,
                paint,
                stroke,
            } => {
                (!luminance_mask || paint_has_luminance(paint))
                    && stroke_contains(path, stroke, t, p)
            }
            PaintOp::RoundedRect {
                rect,
                radii,
                fill,
                border,
                ..
            } => {
                let luma_ok = !luminance_mask
                    || fill.as_ref().is_some_and(paint_has_luminance)
                    || border.is_some_and(|([r, g, b, a], _)| {
                        a > 0.0 && (0.2126 * r + 0.7152 * g + 0.0722 * b) > 1e-4
                    });
                luma_ok
                    && inverse_apply(t, p).is_some_and(|q| rounded_rect_contains(*rect, *radii, q))
            }
            PaintOp::Image { rect, radii, .. } => {
                inverse_apply(t, p).is_some_and(|q| rounded_rect_contains(*rect, *radii, q))
            }
            PaintOp::TextureRegionBatch { items, .. } => inverse_apply(t, p).is_some_and(|q| {
                items
                    .iter()
                    .any(|(_, dest)| rounded_rect_contains(*dest, [0.0; 4], q))
            }),
            PaintOp::Text { rect, paint, .. } | PaintOp::Icon { rect, paint, .. } => {
                (!luminance_mask || paint_has_luminance(paint))
                    && inverse_apply(t, p)
                        .is_some_and(|q| rounded_rect_contains(*rect, [0.0; 4], q))
            }
            PaintOp::DrawDefault => inverse_apply(t, p)
                .is_some_and(|q| q[0] >= 0.0 && q[1] >= 0.0 && q[0] <= size[0] && q[1] <= size[1]),
            PaintOp::SetOpacity(opacity) => {
                visible = *opacity > 0.0;
                false
            }
            PaintOp::PushLayer { opacity, blend } => {
                layers.push(HitLayer {
                    blend: *blend,
                    visible: *opacity > 0.0,
                    mask_kind: None,
                    hit: false,
                });
                false
            }
            PaintOp::PopLayer => {
                close_layer(&mut layers);
                false
            }
            PaintOp::PushMask { kind } => {
                layers.push(HitLayer {
                    blend: BlendMode::Normal,
                    visible: true,
                    mask_kind: Some(*kind),
                    hit: false,
                });
                false
            }
            PaintOp::PopMask => {
                close_layer(&mut layers);
                false
            }
            PaintOp::Shadow { .. } => false,
        };
        if hit
            && visible
            && clips.iter().all(|(clip, ct)| path_contains(clip, *ct, p))
            && let Some(top) = layers.last_mut()
        {
            top.hit = true;
        }
    }
    while layers.len() > 1 {
        close_layer(&mut layers);
    }
    layers[0].hit
}

fn inverse_apply(t: Affine, p: [f32; 2]) -> Option<[f32; 2]> {
    let [a, b, c, d, e, f] = t;
    let det = a * d - b * c;
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let (x, y) = (p[0] - e, p[1] - f);
    Some([(d * x - c * y) / det, (a * y - b * x) / det])
}

fn point_sane(p: [f32; 2]) -> bool {
    p.iter()
        .all(|v| v.is_finite() && v.abs() <= MAX_PATH_COORDINATE)
}

fn apply_affine(t: Affine, p: [f32; 2]) -> [f32; 2] {
    [
        t[0] * p[0] + t[2] * p[1] + t[4],
        t[1] * p[0] + t[3] * p[1] + t[5],
    ]
}

fn path_is_drawable(path: &PaintPath, t: Affine) -> bool {
    let sane = |p: [f32; 2]| point_sane(apply_affine(t, p));
    path.verbs().iter().all(|verb| match *verb {
        PathVerb::MoveTo(p) | PathVerb::LineTo(p) => sane(p),
        PathVerb::QuadTo(c, p) => sane(c) && sane(p),
        PathVerb::CubicTo(a, b, p) => sane(a) && sane(b) && sane(p),
        PathVerb::Close => true,
    })
}

fn dist2(a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    dx * dx + dy * dy
}

fn midpoint(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
}

fn lerp2(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// Adaptive quadratic Bezier curve flattener.
pub fn flatten_quad(
    p0: [f32; 2],
    p1: [f32; 2],
    p2: [f32; 2],
    tol_sq: f32,
    depth: u8,
    out: &mut Vec<[f32; 2]>,
) {
    let mid = midpoint(p0, p2);
    if depth >= MAX_CURVE_SUBDIVISIONS || 0.25 * dist2(p1, mid) <= tol_sq {
        out.push(p2);
        return;
    }
    let a = midpoint(p0, p1);
    let b = midpoint(p1, p2);
    let c = midpoint(a, b);
    flatten_quad(p0, a, c, tol_sq, depth + 1, out);
    flatten_quad(c, b, p2, tol_sq, depth + 1, out);
}

/// Adaptive cubic Bezier curve flattener.
pub fn flatten_cubic(
    p0: [f32; 2],
    p1: [f32; 2],
    p2: [f32; 2],
    p3: [f32; 2],
    tol_sq: f32,
    depth: u8,
    out: &mut Vec<[f32; 2]>,
) {
    let d1 = dist2(p1, lerp2(p0, p3, 1.0 / 3.0));
    let d2 = dist2(p2, lerp2(p0, p3, 2.0 / 3.0));
    if depth >= MAX_CURVE_SUBDIVISIONS || 0.5625 * d1.max(d2) <= tol_sq {
        out.push(p3);
        return;
    }
    let p01 = midpoint(p0, p1);
    let p12 = midpoint(p1, p2);
    let p23 = midpoint(p2, p3);
    let p012 = midpoint(p01, p12);
    let p123 = midpoint(p12, p23);
    let p0123 = midpoint(p012, p123);
    flatten_cubic(p0, p01, p012, p0123, tol_sq, depth + 1, out);
    flatten_cubic(p0123, p123, p23, p3, tol_sq, depth + 1, out);
}

/// Flattens `path` under `transform` at `tolerance` into `(points, closed)` sub-path polylines.
pub fn flatten_path(
    path: &PaintPath,
    transform: Affine,
    tolerance: f32,
) -> Vec<(Vec<[f32; 2]>, bool)> {
    if !tolerance.is_finite() || !path_is_drawable(path, transform) {
        return Vec::new();
    }
    let tol = tolerance.max(1e-6);
    let tol_sq = tol * tol;
    let mut out: Vec<(Vec<[f32; 2]>, bool)> = Vec::new();
    let mut current: Vec<[f32; 2]> = Vec::new();
    let mut start = apply_affine(transform, [0.0, 0.0]);
    let finish = |current: &mut Vec<[f32; 2]>, out: &mut Vec<(Vec<[f32; 2]>, bool)>, closed| {
        if current.len() > 1 {
            out.push((std::mem::take(current), closed));
        } else {
            current.clear();
        }
    };
    for verb in path.verbs() {
        let from = current.last().copied().unwrap_or(start);
        match *verb {
            PathVerb::MoveTo(p) => {
                let p = apply_affine(transform, p);
                finish(&mut current, &mut out, false);
                current.push(p);
                start = p;
            }
            PathVerb::LineTo(p) => {
                let p = apply_affine(transform, p);
                if current.is_empty() {
                    current.push(from);
                }
                current.push(p);
            }
            PathVerb::QuadTo(c, p) => {
                let c = apply_affine(transform, c);
                let p = apply_affine(transform, p);
                if current.is_empty() {
                    current.push(from);
                }
                flatten_quad(from, c, p, tol_sq, 0, &mut current);
            }
            PathVerb::CubicTo(c1, c2, p) => {
                let c1 = apply_affine(transform, c1);
                let c2 = apply_affine(transform, c2);
                let p = apply_affine(transform, p);
                if current.is_empty() {
                    current.push(from);
                }
                flatten_cubic(from, c1, c2, p, tol_sq, 0, &mut current);
            }
            PathVerb::Close => {
                finish(&mut current, &mut out, true);
                current.push(start);
            }
        }
    }
    finish(&mut current, &mut out, false);
    out
}

fn polylines(path: &PaintPath) -> Vec<(Vec<[f32; 2]>, bool)> {
    flatten_path(path, AFFINE_IDENTITY, PATH_FLATTEN_TOLERANCE)
}

fn path_to_overlay_shapes(path: &PaintPath) -> Vec<Vec<Vec<[f64; 2]>>> {
    if path.is_empty() {
        return Vec::new();
    }
    let contours: Vec<Vec<[f64; 2]>> = polylines(path)
        .into_iter()
        .filter_map(|(pts, _)| {
            let mut contour: Vec<[f64; 2]> = Vec::with_capacity(pts.len());
            for p in pts {
                let pt = [f64::from(p[0]), f64::from(p[1])];
                let same_last = contour
                    .last()
                    .is_some_and(|l| (l[0] - pt[0]).abs() < 1e-4 && (l[1] - pt[1]).abs() < 1e-4);
                if !same_last {
                    contour.push(pt);
                }
            }
            if contour.len() > 1 {
                let first = contour[0];
                let last = contour[contour.len() - 1];
                if (first[0] - last[0]).abs() < 1e-4 && (first[1] - last[1]).abs() < 1e-4 {
                    contour.pop();
                }
            }
            (contour.len() >= 3).then_some(contour)
        })
        .collect();
    if contours.is_empty() {
        return Vec::new();
    }
    let rule = match path.fill_rule() {
        FillRule::NonZero => OverlayFill::NonZero,
        FillRule::EvenOdd => OverlayFill::EvenOdd,
    };
    contours.simplify_shape(rule)
}

fn overlay_shapes_to_path(shapes: &[Vec<Vec<[f64; 2]>>]) -> PaintPath {
    let mut out = PaintPath::new();
    for shape in shapes {
        for contour in shape {
            if contour.len() < 3 {
                continue;
            }
            out.move_to(contour[0][0] as f32, contour[0][1] as f32);
            for pt in &contour[1..] {
                out.line_to(pt[0] as f32, pt[1] as f32);
            }
            out.close();
        }
    }
    out
}

fn path_contains(path: &PaintPath, t: Affine, p: [f32; 2]) -> bool {
    let Some(q) = inverse_apply(t, p) else {
        return false;
    };
    let mut winding = 0i32;
    for (points, _) in polylines(path) {
        let n = points.len();
        for i in 0..n {
            let (a, b) = (points[i], points[(i + 1) % n]);
            if (a[1] <= q[1]) != (b[1] <= q[1]) {
                let side = (b[0] - a[0]) * (q[1] - a[1]) - (b[1] - a[1]) * (q[0] - a[0]);
                if b[1] > a[1] && side > 0.0 {
                    winding += 1;
                } else if b[1] <= a[1] && side < 0.0 {
                    winding -= 1;
                }
            }
        }
    }
    match path.fill_rule() {
        FillRule::NonZero => winding != 0,
        FillRule::EvenOdd => winding % 2 != 0,
    }
}

fn stroke_contains(path: &PaintPath, stroke: &StrokeStyle, t: Affine, p: [f32; 2]) -> bool {
    let Some(q) = inverse_apply(t, p) else {
        return false;
    };
    let reach = stroke.width * 0.5;
    let pattern = dash_pattern(&stroke.dash);
    polylines(path).into_iter().any(|(mut points, closed)| {
        if closed {
            points.push(points[0]);
        }
        let pieces = match &pattern {
            Some(pattern) if !too_many_dashes(&points, pattern) => {
                dash_pieces(&points, pattern, stroke.dash_offset)
            }
            _ => vec![points],
        };
        pieces.iter().any(|piece| {
            piece
                .windows(2)
                .any(|segment| segment_distance(q, segment[0], segment[1]) <= reach)
        })
    })
}

/// The dash pattern a stroke draws with, `None` for a solid one.
pub fn dash_pattern(dash: &[f32]) -> Option<Vec<f32>> {
    if dash.is_empty()
        || dash
            .iter()
            .any(|length| !length.is_finite() || *length < 0.0)
    {
        return None;
    }
    let mut pattern = dash.to_vec();
    if pattern.len() % 2 == 1 {
        pattern.extend_from_within(..);
    }
    (pattern.iter().sum::<f32>() > 1e-6).then_some(pattern)
}

const MAX_DASHES: f32 = 10_000.0;

pub fn too_many_dashes(points: &[[f32; 2]], pattern: &[f32]) -> bool {
    let length: f32 = points
        .windows(2)
        .map(|s| ((s[1][0] - s[0][0]).powi(2) + (s[1][1] - s[0][1]).powi(2)).sqrt())
        .sum();
    let period: f32 = pattern.iter().sum();
    let dashes = length / period;
    dashes.is_nan() || dashes > MAX_DASHES
}

pub fn dash_pieces(points: &[[f32; 2]], pattern: &[f32], offset: f32) -> Vec<Vec<[f32; 2]>> {
    let period: f32 = pattern.iter().sum();
    let mut phase = offset.rem_euclid(period);
    let mut index = 0;
    while phase >= pattern[index] {
        phase -= pattern[index];
        index = (index + 1) % pattern.len();
    }
    let mut left = pattern[index] - phase;
    let mut on = index % 2 == 0;
    let mut pieces = Vec::new();
    let mut current = if on { vec![points[0]] } else { Vec::new() };
    for segment in points.windows(2) {
        let (mut from, to) = (segment[0], segment[1]);
        let mut length = ((to[0] - from[0]).powi(2) + (to[1] - from[1]).powi(2)).sqrt();
        while length > left {
            let k = left / length;
            let cut = [
                from[0] + (to[0] - from[0]) * k,
                from[1] + (to[1] - from[1]) * k,
            ];
            if on {
                current.push(cut);
                pieces.push(std::mem::take(&mut current));
            } else {
                current = vec![cut];
            }
            on = !on;
            length -= left;
            from = cut;
            index = (index + 1) % pattern.len();
            left = pattern[index];
        }
        left -= length;
        if on {
            current.push(to);
        }
    }
    if on && current.len() >= 2 {
        pieces.push(current);
    }
    pieces
}

fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let ap = [p[0] - a[0], p[1] - a[1]];
    let length = ab[0] * ab[0] + ab[1] * ab[1];
    let k = if length > 0.0 {
        ((ap[0] * ab[0] + ap[1] * ab[1]) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let d = [ap[0] - ab[0] * k, ap[1] - ab[1] * k];
    (d[0] * d[0] + d[1] * d[1]).sqrt()
}

fn rounded_rect_contains(rect: LayoutBox, radii: [f32; 4], q: [f32; 2]) -> bool {
    let (x0, y0, x1, y1) = (rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
    if q[0] < x0 || q[1] < y0 || q[0] > x1 || q[1] > y1 {
        return false;
    }
    let [tl, tr, br, bl] = fit_radii(rect, radii);
    for (radius, cx, cy, left, top) in [
        (tl, x0 + tl, y0 + tl, true, true),
        (tr, x1 - tr, y0 + tr, false, true),
        (br, x1 - br, y1 - br, false, false),
        (bl, x0 + bl, y1 - bl, true, false),
    ] {
        let in_corner =
            (if left { q[0] < cx } else { q[0] > cx }) && (if top { q[1] < cy } else { q[1] > cy });
        if radius > 0.0 && in_corner {
            let (dx, dy) = (q[0] - cx, q[1] - cy);
            return dx * dx + dy * dy <= radius * radius;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ellipse_sets_circle_shape_hint_within_epsilon_and_skips_non_circles() {
        let mut circle = PaintPath::new();
        let circle_box = LayoutBox {
            x: 10.3,
            y: 10.6,
            width: 19.0,
            height: 19.0,
        };
        circle.ellipse(circle_box);
        assert_eq!(circle.shape_hint(), Some((circle_box, [9.5; 4])));
        assert_eq!(circle.as_rounded_rect(), Some((circle_box, 9.5)));
        assert_eq!(circle.as_circle(), Some((circle_box, 9.5)));

        let mut near_circle = PaintPath::new();
        near_circle.ellipse(LayoutBox {
            x: 2.0,
            y: 4.0,
            width: 20.0,
            height: 20.000_05,
        });
        let (hint_rect, hint_radii) = near_circle.shape_hint().expect("near-circle hint");
        assert!((hint_rect.width - hint_rect.height).abs() < 1e-6);
        assert!((hint_radii[0] - hint_rect.width * 0.5).abs() < 1e-6);
        assert!(near_circle.as_circle().is_some());

        let mut ellipse = PaintPath::new();
        ellipse.ellipse(LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 30.0,
            height: 20.0,
        });
        assert_eq!(ellipse.shape_hint(), None);
        assert_eq!(ellipse.as_circle(), None);

        let mut zero = PaintPath::new();
        zero.ellipse(LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        });
        assert_eq!(zero.shape_hint(), None);

        let mut compound = PaintPath::new();
        compound.ellipse(circle_box).rect(circle_box);
        assert_eq!(compound.shape_hint(), None);
        assert_eq!(compound.as_circle(), None);

        let mut appended = PaintPath::new();
        appended.ellipse(circle_box).move_to(0.0, 0.0);
        assert_eq!(appended.shape_hint(), None);
        assert_eq!(appended.as_circle(), None);
    }
}
