//! 节点自绘（Issue #217）：业务侧像 Qt `paintEvent` 一样重写一个节点的外观。
//!
//! [`Painter`] 挂在 [`NodeStyle::painter`](crate::NodeStyle) 上。Runtime 在抽取
//! 节点时调用它，把 [`PaintContext`] 录下的命令解析成 [`PaintRecording`]，随
//! [`ExtractedNode::custom_paint`](crate::ExtractedNode) 进 UiScene。录制不是
//! 立即模式：同一节点在（`paint_key`、布局尺寸、主题代数）不变时直接复用上一次
//! 的录制，不再调用 `paint`。
//!
//! 颜色写 [`SemanticColorRole`]、圆角写 [`RadiusTier`]、阴影写 [`ElevationRole`]，
//! 由 `cx` 按当前主题解析，所以切换主题会自动重录。这里不暴露 GPU。

use nana_text::TextEngine as _;
use nana_ui_core::sort::CompactSort as _;
use std::any::TypeId;
use std::fmt;
use std::sync::Arc;

use nana_ui_core::{CompiledTheme, Icon, SemanticColorRole, ThemeMetrics};

pub use nana_ui_scene_ir::{
    AFFINE_IDENTITY, Affine, BlendMode, BoxPaint, ColorStop, CornerRadii, FillRule, Gradient,
    GradientColorSpace, GradientExtend, GradientShape, ImageFit, LineCap, LineJoin,
    MAX_PATH_COORDINATE, MaskKind, PATH_FLATTEN_TOLERANCE, Paint, PaintColor, PaintImage, PaintOp,
    PaintPath, PaintPattern, PaintPhase, PaintRecording, PaintShadow, PaintText,
    PaintTextDecoration, PaintTextLineMetrics, PaintTextMetrics, PaintTextShadow, PaintTextStroke,
    PathBooleanOp, PathVerb, PatternRepeat, Radius, ResolvedGradient, ResolvedPaint,
    ResolvedPaintTextDecoration, ResolvedPaintTextEffects, ResolvedPaintTextStroke,
    ResolvedPattern, StrokeStyle, TextureRegion, affine_multiply, fit_radii, flatten_cubic,
    flatten_path, flatten_quad,
};

#[cfg(test)]
use nana_ui_core::ThemeAppearance;

use crate::{ComponentElevation, LayoutBox};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenScope {
    Layer,
    Mask,
    Clip,
}

/// 节点的自绘逻辑。
///
/// Rust 没有继承，这里用组合实现「重写」：`paint` 就是这个节点的 `paintEvent`。
/// 它只接管节点自己的外观（背景、边框、阴影、装饰），子节点照常布局和绘制。
///
/// 节点的渐变 `mask-image`（`LayoutStyle::paint.mask`）也作用在录下的每条
/// 命令上，和它作用在节点自己背景上一样：在节点布局盒上求值，坐标是节点内
/// 坐标。超出布局盒的部分（阴影、外发光）取盒边上的值，不会被裁掉。文字、
/// 图标和图片为此各画进一个图层。`url()` mask 不作用在自绘上；子节点也不
/// 受 mask 影响。
pub trait Painter: Send + Sync + 'static {
    /// 画在子节点下面。不调用 [`PaintContext::draw_default`] 就等于完全替换内建外观。
    fn paint(&self, cx: &mut PaintContext<'_>);

    /// 画在子节点上面（前景）。默认不画。
    fn paint_over_children(&self, _cx: &mut PaintContext<'_>) {}

    /// 自定义命中形状：`local` 是节点内坐标（原点在节点左上角），`size` 是
    /// 布局尺寸。返回 `Some(false)` 时这一点点穿到下面；返回 `None` 交给
    /// [`Self::hit_painted_outline`] 决定。只在布局矩形以内被问到。
    fn hit_test(&self, _local: [f32; 2], _size: [f32; 2]) -> Option<bool> {
        None
    }

    /// 命中区域是否等于录下的内容（填充、描边、圆角矩形、图片、文字框和
    /// `draw_default()` 所占的节点矩形，按局部变换和 `push_clip` 计算）。
    /// 默认 `false`：整个布局矩形都能命中。
    fn hit_painted_outline(&self) -> bool {
        false
    }

    /// 节点是否不受父节点 `overflow` 裁剪：跨在所属区域边沿上的把手要画在
    /// 边沿两侧。它的子节点仍然受更外层的裁剪。默认 `false`。
    fn escapes_parent_clip(&self) -> bool {
        false
    }

    /// 绘制输入的摘要：两次返回相同的值，就保证 `paint` 录出同样的命令。
    ///
    /// 布局尺寸和主题不用算进来，Runtime 已经把它们放进缓存键。
    fn paint_key(&self) -> u64;
}

/// 挂在 [`NodeStyle`](crate::NodeStyle) 上的 [`Painter`]。
struct NodePainterInner {
    type_id: TypeId,
    painter: Box<dyn Painter>,
}

///
/// 相等按（painter 类型，`paint_key`）比较：视图每帧重建出一个同键的新
/// painter 不算样式变化，不会让节点重新抽取；换了键才重录。
#[derive(Clone)]
pub struct NodePainter(Arc<NodePainterInner>);

const _: () = assert!(std::mem::size_of::<Option<NodePainter>>() == 8);

impl NodePainter {
    pub fn new<P: Painter>(painter: P) -> Self {
        Self(Arc::new(NodePainterInner {
            type_id: TypeId::of::<P>(),
            painter: Box::new(painter),
        }))
    }

    pub fn painter(&self) -> &dyn Painter {
        self.0.painter.as_ref()
    }

    pub(crate) fn cache_key(
        &self,
        size: [f32; 2],
        theme_epoch: u64,
        state: PaintState,
    ) -> PaintCacheKey {
        PaintCacheKey {
            painter: self.0.type_id,
            paint_key: self.0.painter.paint_key(),
            size: [size[0].to_bits(), size[1].to_bits()],
            theme_epoch,
            state,
            sections: 0,
        }
    }

    /// The key of a recording of this painter as a modal card's surface:
    /// the card's sections join the size, theme and state, so a header that
    /// grows re-records a surface shaped around it.
    pub(crate) fn surface_cache_key(
        &self,
        size: [f32; 2],
        theme_epoch: u64,
        sections: &crate::ModalSurfaceSections,
    ) -> PaintCacheKey {
        PaintCacheKey {
            sections: sections.digest(),
            ..self.cache_key(size, theme_epoch, PaintState::default())
        }
    }
}

impl<P: Painter> From<P> for NodePainter {
    fn from(painter: P) -> Self {
        Self::new(painter)
    }
}

impl PartialEq for NodePainter {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            || (self.0.type_id == other.0.type_id
                && self.0.painter.paint_key() == other.0.painter.paint_key())
    }
}

impl fmt::Debug for NodePainter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NodePainter")
            .field("paint_key", &self.0.painter.paint_key())
            .finish_non_exhaustive()
    }
}

/// 录制缓存键：节点之外的那一半（节点由缓存表本身区分）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PaintCacheKey {
    painter: TypeId,
    paint_key: u64,
    size: [u32; 2],
    theme_epoch: u64,
    state: PaintState,
    /// A modal surface's sections ([`crate::ModalSurfaceSections::digest`]);
    /// 0 for a node's own painter.
    sections: u64,
}

/// 节点当前的交互状态。状态变化会让节点重录，painter 不必把它算进
/// `paint_key`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct PaintState {
    /// 有指针悬停在节点上。
    pub hovered: bool,
    /// 有指针在节点上按下未抬起。
    pub pressed: bool,
    /// 节点持有可见焦点（键盘导航得到的焦点；鼠标点击得到的焦点不算）。
    pub focused: bool,
    /// 无障碍状态为禁用。
    pub disabled: bool,
    /// 无障碍状态为选中或勾选（含半选）。
    pub selected: bool,
}

/// Host text services invoked during custom paint recording.
pub(crate) trait PaintTextHost {
    fn measure_text(&self, text: &PaintText, size: f32, max_width: Option<f32>)
    -> PaintTextMetrics;
    fn text_path(
        &self,
        text: &PaintText,
        size: f32,
        origin: [f32; 2],
        max_width: Option<f32>,
    ) -> PaintPath;
}

/// Fallback text host when no `UiWorld` / `nana-text` engine is attached.
pub(crate) struct EmPaintTextHost;

impl PaintTextHost for EmPaintTextHost {
    fn measure_text(
        &self,
        text: &PaintText,
        size: f32,
        max_width: Option<f32>,
    ) -> PaintTextMetrics {
        let base = crate::ComputedStyle::default();
        let (style, constraints, content) = paint_text_request(&base, text, size, max_width);
        let metrics = crate::components::measure_em_text(&content, &style, constraints);
        paint_text_metrics_fallback(&metrics, size)
    }

    fn text_path(
        &self,
        _text: &PaintText,
        _size: f32,
        _origin: [f32; 2],
        _max_width: Option<f32>,
    ) -> PaintPath {
        PaintPath::new()
    }
}

/// 录制绘制命令的上下文，相当于 `QPainter`。
///
/// 坐标原点是节点布局盒的左上角，单位逻辑像素。节点的 transform、裁剪、
/// 不透明度、层叠顺序和合成器动画由 Scene 统一套上，这里不用管。
pub struct PaintContext<'a> {
    theme: &'a CompiledTheme,
    size: [f32; 2],
    state: PaintState,
    text_host: &'a dyn PaintTextHost,
    ops: Vec<PaintOp>,
    default_drawn: bool,
    clip_depth: usize,
    layer_depth: usize,
    /// Open scopes, innermost last.
    open: Vec<OpenScope>,
    transform: Affine,
    opacity: f32,
    blend: BlendMode,
    image_sampling: nana_ui_core::ImageSampling,
    /// The transform and opacity the ops recorded so far are under.
    recorded_transform: Affine,
    recorded_opacity: f32,
    saved: Vec<SavedState>,
    /// Where a modal card's sections lie, when this records the card's
    /// surface rather than a node.
    sections: Option<crate::ModalSurfaceSections>,
}

type SavedState = (Affine, f32, BlendMode, nana_ui_core::ImageSampling, usize);

impl<'a> PaintContext<'a> {
    fn new(
        theme: &'a CompiledTheme,
        size: [f32; 2],
        state: PaintState,
        text_host: &'a dyn PaintTextHost,
        default_drawn: bool,
    ) -> Self {
        Self {
            theme,
            size,
            state,
            text_host,
            ops: Vec::new(),
            default_drawn,
            clip_depth: 0,
            layer_depth: 0,
            open: Vec::new(),
            transform: AFFINE_IDENTITY,
            opacity: 1.0,
            blend: BlendMode::Normal,
            image_sampling: nana_ui_core::ImageSampling::Resample,
            recorded_transform: AFFINE_IDENTITY,
            recorded_opacity: 1.0,
            saved: Vec::new(),
            sections: None,
        }
    }

    /// Record a state op the scene tracks, if it moved.
    fn sync_state(&mut self) {
        if self.transform != self.recorded_transform {
            self.recorded_transform = self.transform;
            self.ops.push(PaintOp::SetTransform(self.transform));
        }
        if self.opacity != self.recorded_opacity {
            self.recorded_opacity = self.opacity;
            self.ops.push(PaintOp::SetOpacity(self.opacity));
        }
    }

    /// Record a drawing op under the current transform, opacity and blend.
    fn push(&mut self, op: PaintOp) {
        self.sync_state();
        if self.blend == BlendMode::Normal {
            self.ops.push(op);
        } else {
            self.ops.push(PaintOp::PushLayer {
                opacity: 1.0,
                blend: self.blend,
            });
            self.ops.push(op);
            self.ops.push(PaintOp::PopLayer);
        }
    }

    /// 节点当前的交互状态。
    pub fn state(&self) -> PaintState {
        self.state
    }

    /// 录的是模态对话框卡面（[`crate::Dialog::surface_painter`]）时，卡面
    /// 各段在卡面坐标里的位置：标题行、标题块、图标位、关闭位、正文、底栏。
    /// 录普通节点时是 `None`。
    pub fn modal_sections(&self) -> Option<crate::ModalSurfaceSections> {
        self.sections
    }

    /// 按节点字体和当前字体集测量一段文字；`max_width` 为 `None` 时不折行。
    /// 字号缺省为主题正文字号。与 [`Self::text`] 画出来的尺寸一致。
    pub fn measure_text(&self, text: &PaintText, max_width: Option<f32>) -> PaintTextMetrics {
        let size = text
            .size
            .unwrap_or_else(|| self.theme.style_model().base_text_size());
        self.text_host.measure_text(text, size, max_width)
    }

    /// Converts `text` into glyph outline paths using the host's `nana-text`
    /// engine, laid out at `origin` with optional wrapping width `max_width`.
    /// The returned [`PaintPath`] can be filled, stroked, clipped, hit-tested,
    /// or combined with [`PaintPath`] boolean operations.
    pub fn text_path(
        &self,
        text: &PaintText,
        origin: [f32; 2],
        max_width: Option<f32>,
    ) -> PaintPath {
        if text.content.is_empty() {
            return PaintPath::new();
        }
        let size = text
            .size
            .unwrap_or_else(|| self.theme.style_model().base_text_size());
        self.text_host.text_path(text, size, origin, max_width)
    }

    /// 之后每条命令的不透明度（Canvas `globalAlpha`），`0..=1`。
    pub fn set_opacity(&mut self, opacity: f32) {
        if opacity.is_finite() {
            self.opacity = opacity.clamp(0.0, 1.0);
        }
    }

    pub fn opacity(&self) -> f32 {
        self.opacity
    }

    /// 之后每条命令与下层内容的混合方式；非 `Normal` 时每条命令单独成层。
    pub fn set_blend(&mut self, blend: BlendMode) {
        self.blend = blend;
    }

    /// 之后的 [`Self::image`] / [`Self::fill_image`] 怎样准备采样（类似 Canvas
    /// `imageSmoothingQuality`）。默认按实际绘制的设备像素重采样一层；
    /// 同一张图同时以多种尺寸出现、或尺寸持续变化（缩放动画）时用
    /// [`nana_ui_core::ImageSampling::Mipmap`]。
    pub fn set_image_sampling(&mut self, sampling: nana_ui_core::ImageSampling) {
        self.image_sampling = sampling;
    }

    pub fn image_sampling(&self) -> nana_ui_core::ImageSampling {
        self.image_sampling
    }

    /// Enables bilinear/resampled smoothing (`true`) or nearest-neighbor sampling
    /// (`false`, matching Canvas `imageSmoothingEnabled`) for subsequent images and patterns.
    pub fn set_image_smoothing(&mut self, smoothing: bool) {
        if smoothing {
            if self.image_sampling == nana_ui_core::ImageSampling::Nearest {
                self.image_sampling = nana_ui_core::ImageSampling::Resample;
            }
        } else {
            self.image_sampling = nana_ui_core::ImageSampling::Nearest;
        }
    }

    pub fn image_smoothing(&self) -> bool {
        self.image_sampling != nana_ui_core::ImageSampling::Nearest
    }

    /// 开一个图层：之后的命令先画进图层，[`Self::pop_layer`] 时按 `opacity`
    /// 和 `blend` 整体合成，重叠部分不会叠加透明度。
    pub fn push_layer(&mut self, opacity: f32, blend: BlendMode) {
        self.sync_state();
        self.layer_depth += 1;
        self.open.push(OpenScope::Layer);
        self.ops.push(PaintOp::PushLayer {
            opacity: if opacity.is_finite() {
                opacity.clamp(0.0, 1.0)
            } else {
                1.0
            },
            blend,
        });
    }

    /// 合成最近一个 [`Self::push_layer`] 打开的图层；没有打开的图层时什么都
    /// 不做。
    pub fn pop_layer(&mut self) {
        if let Some(at) = self.open.iter().rposition(|s| *s == OpenScope::Layer) {
            self.open.remove(at);
            self.layer_depth -= 1;
            self.ops.push(PaintOp::PopLayer);
        }
    }

    /// Opens an arbitrary custom-paint mask layer (`MaskKind::Alpha` or
    /// `MaskKind::Luminance`). Commands drawn until [`Self::pop_mask`] define
    /// the mask applied to the enclosing layer.
    pub fn push_mask(&mut self, kind: MaskKind) {
        self.sync_state();
        self.layer_depth += 1;
        self.open.push(OpenScope::Mask);
        self.ops.push(PaintOp::PushMask { kind });
    }

    /// Applies and closes the mask opened by [`Self::push_mask`].
    pub fn pop_mask(&mut self) {
        if let Some(at) = self.open.iter().rposition(|s| *s == OpenScope::Mask) {
            self.open.remove(at);
            self.layer_depth -= 1;
            self.ops.push(PaintOp::PopMask);
        }
    }

    /// 当前局部变换。
    pub fn transform(&self) -> Affine {
        self.transform
    }

    /// 替换当前局部变换（Canvas `setTransform`）。
    pub fn set_transform(&mut self, transform: Affine) {
        if transform.iter().all(|value| value.is_finite()) {
            self.transform = transform;
        }
    }

    /// 在当前变换之后再叠一层（Canvas `transform`）：之后的坐标先经 `transform`。
    pub fn concat(&mut self, transform: Affine) {
        self.set_transform(affine_multiply(self.transform, transform));
    }

    pub fn translate(&mut self, x: f32, y: f32) {
        self.concat([1.0, 0.0, 0.0, 1.0, x, y]);
    }

    pub fn scale(&mut self, x: f32, y: f32) {
        self.concat([x, 0.0, 0.0, y, 0.0, 0.0]);
    }

    /// 旋转 `angle` 弧度，y 轴向下时正值顺时针。
    pub fn rotate(&mut self, angle: f32) {
        let (sin, cos) = angle.sin_cos();
        self.concat([cos, sin, -sin, cos, 0.0, 0.0]);
    }

    /// 保存当前变换、不透明度、混合方式、图片采样方式和裁剪层数，与
    /// [`Self::restore`] 配对。图层另由 `push_layer` / `pop_layer` 管。
    pub fn save(&mut self) {
        self.saved.push((
            self.transform,
            self.opacity,
            self.blend,
            self.image_sampling,
            self.clip_depth,
        ));
    }

    /// 恢复最近一次 [`Self::save`] 时的状态，并像 Canvas 的 `restore()` 一样
    /// 弹出其后压入的裁剪；没有可恢复的就什么都不做。
    pub fn restore(&mut self) {
        if let Some((transform, opacity, blend, image_sampling, clip_depth)) = self.saved.pop() {
            self.transform = transform;
            self.opacity = opacity;
            self.blend = blend;
            self.image_sampling = image_sampling;
            while self.clip_depth > clip_depth {
                self.pop_clip();
            }
        }
    }

    /// 按当前主题解析上色。
    pub fn paint(&self, paint: impl Into<Paint>) -> ResolvedPaint {
        match paint.into() {
            Paint::Color(color) => match color {
                PaintColor::Authoring(color) => ResolvedPaint::Authoring(color),
                color => ResolvedPaint::Solid(self.color(color)),
            },
            Paint::Gradient(gradient) => {
                let mut stops: Vec<(f32, [f32; 4])> = gradient
                    .stops
                    .iter()
                    .filter(|stop| stop.offset.is_finite())
                    .map(|stop| (stop.offset.clamp(0.0, 1.0), self.color(stop.color)))
                    .collect();
                // Stable, so equal offsets keep their order: a hard edge.
                stops.compact_sort_by(|a, b| a.0.total_cmp(&b.0));
                if stops.is_empty() {
                    stops.push((0.0, [0.0; 4]));
                }
                let has_authoring = gradient
                    .stops
                    .iter()
                    .any(|stop| matches!(stop.color, PaintColor::Authoring(_)));
                let color_space = gradient.color_space.unwrap_or(if has_authoring {
                    GradientColorSpace::LinearScRgb
                } else {
                    GradientColorSpace::PremulSrgb
                });
                let needs_linear = has_authoring
                    || matches!(
                        color_space,
                        GradientColorSpace::LinearScRgb | GradientColorSpace::Oklab
                    );
                let linear_stops = needs_linear.then(|| {
                    let mut stops = gradient
                        .stops
                        .iter()
                        .filter(|stop| stop.offset.is_finite())
                        .map(|stop| {
                            let offset = stop.offset.clamp(0.0, 1.0);
                            let resolved = match stop.color {
                                PaintColor::Authoring(color) => color,
                                color => nana_ui_core::PaintColor::Srgb {
                                    rgba: self.color(color),
                                },
                            };
                            let (channels, alpha) = resolved.to_linear_sc_rgb();
                            (offset, [channels[0], channels[1], channels[2], alpha])
                        })
                        .collect::<Vec<_>>();
                    stops.compact_sort_by(|a, b| a.0.total_cmp(&b.0));
                    if stops.is_empty() {
                        stops.push((0.0, [0.0; 4]));
                    }
                    stops
                });
                let transform = if gradient.transform.iter().all(|v| v.is_finite()) {
                    gradient.transform
                } else {
                    AFFINE_IDENTITY
                };
                ResolvedPaint::Gradient(Arc::new(ResolvedGradient {
                    shape: gradient.shape,
                    stops,
                    linear_stops,
                    extend: gradient.extend,
                    transform,
                    color_space,
                }))
            }
            Paint::Pattern(pattern) => {
                let transform = if pattern.transform.iter().all(|v| v.is_finite()) {
                    pattern.transform
                } else {
                    AFFINE_IDENTITY
                };
                ResolvedPaint::Pattern(Arc::new(ResolvedPattern {
                    source: pattern.source,
                    src_rect: pattern.src_rect,
                    repeat: pattern.repeat,
                    transform,
                    sampling: pattern.sampling.unwrap_or(self.image_sampling),
                }))
            }
        }
    }

    /// 节点布局尺寸 `[宽, 高]`。
    pub fn size(&self) -> [f32; 2] {
        self.size
    }

    /// 节点自身的矩形，原点为 `(0, 0)`。
    pub fn bounds(&self) -> LayoutBox {
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: self.size[0],
            height: self.size[1],
        }
    }

    /// The installed theme for product painters deriving their visual geometry.
    pub fn theme(&self) -> &nana_ui_core::CompiledTheme {
        self.theme
    }

    pub fn theme_appearance(&self) -> nana_ui_core::ThemeAppearance {
        self.theme.appearance()
    }

    pub fn metrics(&self) -> ThemeMetrics {
        self.theme.metrics()
    }

    /// The installed effect tokens: the media scrim a built-in painter lays
    /// under chrome over media.
    pub(crate) fn effects(&self) -> nana_ui_core::EffectTokens {
        self.theme.effects()
    }

    /// 按当前主题解析颜色。
    pub fn color(&self, color: impl Into<PaintColor>) -> [f32; 4] {
        let model = self.theme.style_model();
        match color.into() {
            PaintColor::Role(role) => model.color(role).as_rgba_array(),
            PaintColor::Mix(mix) => mix.resolve(model).as_rgba_array(),
            PaintColor::Rgba(rgba) => rgba,
            PaintColor::Authoring(color) => color.to_srgb(),
        }
    }

    /// The installed theme's modal backdrop scrim color (`SemanticColorRole::ModalScrim`).
    pub fn modal_scrim(&self) -> [f32; 4] {
        self.color(SemanticColorRole::ModalScrim)
    }

    /// 按当前主题解析圆角档位。
    pub fn radius(&self, radius: impl Into<Radius>) -> f32 {
        match radius.into() {
            Radius::Px(px) => px,
            Radius::Tier(tier) => tier.resolve(self.theme.metrics()),
        }
    }

    /// 按当前主题解析阴影。
    pub fn elevation(&self, shadow: impl Into<PaintShadow>) -> ComponentElevation {
        match shadow.into() {
            PaintShadow::Elevation(role) => {
                ComponentElevation::from_shadow(self.theme.shadow(role))
            }
            PaintShadow::Custom {
                color,
                offset,
                blur,
                spread,
                inset,
            } => ComponentElevation {
                color: match color {
                    PaintColor::Authoring(color) => color,
                    color => nana_ui_core::PaintColor::srgb(self.color(color)),
                },
                offset_x: offset[0],
                offset_y: offset[1],
                blur_radius: blur.max(0.0),
                spread_radius: spread,
                inset,
            },
        }
    }

    /// 画出该节点原本的内建外观，相当于在重写里调用基类的 `paintEvent`。
    /// 每个节点只生效一次。
    pub fn draw_default(&mut self) {
        if !self.default_drawn {
            self.default_drawn = true;
            self.push(PaintOp::DrawDefault);
        }
    }

    /// 填充路径，纯色或渐变。
    pub fn fill_path(&mut self, path: &PaintPath, paint: impl Into<Paint>) {
        if path.is_empty() {
            return;
        }
        let paint = self.paint(paint);
        self.push(PaintOp::FillPath {
            path: Arc::new(path.clone()),
            paint,
        });
    }

    /// 描边路径，纯色或渐变；虚线见 [`StrokeStyle::dash`]。
    pub fn stroke_path(
        &mut self,
        path: &PaintPath,
        stroke: impl Into<StrokeStyle>,
        paint: impl Into<Paint>,
    ) {
        let stroke = stroke.into();
        if path.is_empty() || stroke.width.is_nan() || stroke.width <= 0.0 {
            return;
        }
        let paint = self.paint(paint);
        self.push(PaintOp::StrokePath {
            path: Arc::new(path.clone()),
            paint,
            stroke,
        });
    }

    /// 沿路径轮廓的投影（CSS `box-shadow` 语义）。外阴影画在路径以外，
    /// `inset` 阴影画在路径以内。
    pub fn shadow(&mut self, path: &PaintPath, shadow: impl Into<PaintShadow>) {
        if path.is_empty() {
            return;
        }
        let shadow = self.elevation(shadow);
        self.push(PaintOp::Shadow {
            path: Arc::new(path.clone()),
            shadow,
        });
    }

    /// 四角独立的圆角矩形。
    pub fn rounded_rect(
        &mut self,
        rect: LayoutBox,
        radii: impl Into<CornerRadii>,
        paint: BoxPaint,
    ) {
        let CornerRadii(radii) = radii.into();
        let radii = fit_radii(rect, radii.map(|radius| self.radius(radius)));
        let fill = paint.fill.map(|fill| self.paint(fill));
        let border = paint
            .border
            .filter(|(_, width)| *width > 0.0)
            .map(|(color, width)| (self.color(color), width));
        let border_paint = paint
            .border
            .filter(|(color, width)| *width > 0.0 && matches!(color, PaintColor::Authoring(_)));
        let shadow = paint.shadow.map(|shadow| self.elevation(shadow));
        if fill.is_none() && border.is_none() && shadow.is_none() {
            return;
        }
        self.push(PaintOp::RoundedRect {
            rect,
            radii,
            fill,
            border,
            border_paint,
            shadow,
        });
    }

    /// resolves a [`PaintColor`] into a [`nana_ui_core::PaintColor`], preserving authoring spaces.
    fn resolve_core_paint_color(&self, color: PaintColor) -> nana_ui_core::PaintColor {
        match color {
            PaintColor::Authoring(color) => color,
            color => nana_ui_core::PaintColor::srgb(self.color(color)),
        }
    }

    /// 一段文字，排在 `rect` 里。纯色或渐变；`wrap` / `max_lines` 控制折行。
    pub fn text(&mut self, rect: LayoutBox, text: PaintText) {
        if text.content.is_empty() {
            return;
        }
        let paint = self.paint(text.paint.clone());
        let size = text
            .size
            .unwrap_or_else(|| self.theme.style_model().base_text_size());
        let letter_spacing = if text.letter_spacing.is_finite() {
            text.letter_spacing
        } else {
            0.0
        };
        let decoration =
            text.decoration
                .filter(|d| d.is_active())
                .map(|d| ResolvedPaintTextDecoration {
                    line: nana_ui_core::TextDecorationLine {
                        underline: d.underline,
                        line_through: d.line_through,
                        overline: d.overline,
                    },
                    style: d.style,
                    color: d.color.map(|c| self.resolve_core_paint_color(c)),
                    thickness: d.thickness.filter(|t| t.is_finite() && *t > 0.0),
                });
        let stroke = text
            .stroke
            .filter(|s| s.width.is_finite() && s.width > 0.0)
            .map(|s| ResolvedPaintTextStroke {
                width: s.width.min(1.0e4),
                paint: self.paint(s.paint),
                join: s.join,
                placement: s.placement,
            });
        let shadows: Vec<nana_ui_core::RichTextShadow> = text
            .shadows
            .iter()
            .filter(|s| s.offset[0].is_finite() && s.offset[1].is_finite() && s.blur.is_finite())
            .map(|s| nana_ui_core::RichTextShadow {
                offset: s.offset,
                blur_px: s.blur.max(0.0),
                spread_px: if s.spread.is_finite() {
                    s.spread.max(0.0)
                } else {
                    0.0
                },
                color: self.resolve_core_paint_color(s.color),
            })
            .collect();
        let effects = if decoration.is_some() || stroke.is_some() || !shadows.is_empty() {
            Some(Arc::new(ResolvedPaintTextEffects {
                decoration,
                stroke,
                shadows: shadows.into(),
            }))
        } else {
            None
        };
        self.push(PaintOp::Text {
            rect,
            content: text.content,
            paint,
            size,
            weight: text.weight,
            family: text.family,
            italic: text.italic,
            line_height: text.line_height,
            letter_spacing,
            wrap: text.wrap,
            max_lines: text.max_lines,
            horizontal: text.horizontal,
            vertical: text.vertical,
            effects,
        });
    }

    /// 一个图标，纯色或渐变。
    pub fn icon(&mut self, rect: LayoutBox, icon: Icon, paint: impl Into<Paint>) {
        let paint = self.paint(paint);
        self.push(PaintOp::Icon { rect, icon, paint });
    }

    /// 用图片填充路径：图片按 `fit` 摆进 `rect`，只露出 `path` 以内的部分。
    pub fn fill_path_with_image(
        &mut self,
        path: &PaintPath,
        rect: LayoutBox,
        source: impl Into<Arc<str>>,
        fit: ImageFit,
    ) {
        let source = source.into();
        if path.is_empty() || source.is_empty() {
            return;
        }
        self.push(PaintOp::FillImage {
            path: Arc::new(path.clone()),
            rect,
            source,
            fit,
            sampling: self.image_sampling,
        });
    }

    /// 一张图片，按 `fit` 摆进 `rect`，裁到四角圆角以内。`source` 与 CSS
    /// `url()` 同源：`data:`、文件路径或经宿主 fetch 的 URL，异步加载，加载完成前
    /// 不画。
    pub fn image(
        &mut self,
        rect: LayoutBox,
        source: impl Into<Arc<str>>,
        fit: ImageFit,
        radii: impl Into<CornerRadii>,
    ) {
        let source = source.into();
        if source.is_empty() {
            return;
        }
        let CornerRadii(radii) = radii.into();
        let radii = fit_radii(rect, radii.map(|radius| self.radius(radius)));
        self.push(PaintOp::Image {
            rect,
            source,
            fit,
            sampling: self.image_sampling,
            radii,
            src_rect: None,
            nine_slice: None,
            nine_slice_fill: true,
        });
    }

    /// Draws an image described by [`PaintImage`] (source crop, 9-slice, fit,
    /// corner radii, and smoothing).
    pub fn draw_image(&mut self, rect: LayoutBox, image: PaintImage) {
        if image.source.is_empty() {
            return;
        }
        let radii = fit_radii(rect, image.radii);
        self.push(PaintOp::Image {
            rect,
            source: image.source,
            fit: image.fit,
            sampling: image.sampling.unwrap_or(self.image_sampling),
            radii,
            src_rect: image.src_rect,
            nine_slice: image.nine_slice,
            nine_slice_fill: image.nine_slice_fill,
        });
    }

    /// Draws one [`TextureRegion`] sub-rectangle into `dest`.
    pub fn draw_texture_region(&mut self, region: &TextureRegion, dest: LayoutBox) {
        if region.source.is_empty() || dest.width <= 0.0 || dest.height <= 0.0 {
            return;
        }
        self.push(PaintOp::Image {
            rect: dest,
            source: Arc::clone(&region.source),
            fit: ImageFit::Fill,
            sampling: self.image_sampling,
            radii: [0.0; 4],
            src_rect: Some(region.rect),
            nine_slice: None,
            nine_slice_fill: true,
        });
    }

    /// Draws a batch of atlas [`TextureRegion`] sprites without creating UI
    /// nodes. Contiguous regions sharing the same source texture emit a single
    /// batched draw call.
    pub fn draw_texture_regions(&mut self, items: &[(&TextureRegion, LayoutBox)]) {
        let mut index = 0;
        while index < items.len() {
            let (first_region, first_dest) = items[index];
            index += 1;
            if first_region.source.is_empty() || first_dest.width <= 0.0 || first_dest.height <= 0.0
            {
                continue;
            }
            let source = Arc::clone(&first_region.source);
            let mut batch = vec![(first_region.rect, first_dest)];
            while index < items.len() {
                let (region, dest) = items[index];
                if region.source.as_ref() != source.as_ref() {
                    break;
                }
                if dest.width > 0.0 && dest.height > 0.0 {
                    batch.push((region.rect, dest));
                }
                index += 1;
            }
            self.push(PaintOp::TextureRegionBatch {
                source,
                sampling: self.image_sampling,
                items: batch,
            });
        }
    }

    /// 之后的绘制裁剪到 `path` 以内（与已有裁剪取交集），直到 [`Self::pop_clip`]。
    ///
    /// 只作用于这个 painter 录下的内容：节点自己的阴影若画在 `push_clip` 之前，
    /// 不会被裁掉；子节点也不受影响。
    pub fn push_clip(&mut self, path: &PaintPath) {
        self.clip_depth += 1;
        self.open.push(OpenScope::Clip);
        self.sync_state();
        self.ops.push(PaintOp::PushClip {
            path: Arc::new(path.clone()),
        });
    }

    /// 撤掉最近一个 [`Self::push_clip`]；没有裁剪时什么都不做。
    pub fn pop_clip(&mut self) {
        if let Some(at) = self.open.iter().rposition(|s| *s == OpenScope::Clip) {
            self.open.remove(at);
            self.clip_depth -= 1;
            self.ops.push(PaintOp::PopClip);
        }
    }

    fn finish(mut self) -> (Vec<PaintOp>, bool) {
        // What was left open closes innermost first.
        while let Some(scope) = self.open.pop() {
            self.ops.push(match scope {
                OpenScope::Layer => PaintOp::PopLayer,
                OpenScope::Mask => PaintOp::PopMask,
                OpenScope::Clip => PaintOp::PopClip,
            });
        }
        (self.ops, self.default_drawn)
    }
}

/// What a painter's text is shaped as: the node's resolved style with the
/// text's own size, weight, slant, letter spacing, and line height.
pub(crate) fn paint_text_request(
    base: &crate::ComputedStyle,
    text: &PaintText,
    size: f32,
    max_width: Option<f32>,
) -> (
    crate::ComputedStyle,
    crate::TextShapeConstraints,
    crate::TextContent,
) {
    let mut style = base.clone();
    style.font_size = size;
    style.font_weight = text.weight.or(style.font_weight);
    if let Some(family) = &text.family {
        style.font_family = Some(Arc::clone(family));
    }
    style.italic = text.italic;
    style.letter_spacing = if text.letter_spacing.is_finite() {
        text.letter_spacing
    } else {
        0.0
    };
    style.line_height = text.line_height.map(nana_ui_core::LineHeightSpec::Absolute);
    let constraints = crate::TextShapeConstraints {
        max_width,
        wrap: text.wrap && max_width.is_some(),
        max_lines: text.max_lines,
        preserve_lines: text.wrap || text.max_lines.is_some(),
        ..crate::TextShapeConstraints::default()
    };
    let content = crate::TextContent {
        value: text.content.to_string().into(),
    };
    (style, constraints, content)
}

pub(crate) fn paint_text_layout(
    engine: &nana_text::SharedTextEngine,
    base: &crate::ComputedStyle,
    text: &PaintText,
    size: f32,
    max_width: Option<f32>,
) -> Arc<nana_text::TextLayout> {
    let (style, constraints, content) = paint_text_request(base, text, size, max_width);
    let nana_style = crate::text_node::nana_text_style(&style);
    let nana_constraints =
        crate::text_node::nana_text_constraints(&style, &constraints, text.horizontal);
    let kind = crate::text_node::text_kind(&constraints);
    let source = nana_text::TextSource::new(content.value.as_str());
    let mut counters = nana_text::TextWorkCounters::default();
    let mut engine = nana_text::lock_text_engine(engine);
    engine.layout(kind, &source, &nana_style, &nana_constraints, &mut counters)
}

pub(crate) fn paint_text_metrics_from_engine(
    engine: &nana_text::SharedTextEngine,
    base: &crate::ComputedStyle,
    text: &PaintText,
    size: f32,
    max_width: Option<f32>,
) -> PaintTextMetrics {
    let layout = paint_text_layout(engine, base, text, size, max_width);
    let (width, height) = layout.physical_size();
    let lines: Vec<PaintTextLineMetrics> = layout
        .lines
        .iter()
        .map(|line| PaintTextLineMetrics {
            width: line.metrics.width_px,
            baseline: line.metrics.baseline_y_px,
            line_height: line.metrics.height_px,
            ascent: line.metrics.ascent_px,
            descent: line.metrics.descent_px,
        })
        .collect();
    let first = lines.first().copied();
    let ascent = first.map_or(size * nana_ui_core::TEXT_APPROX_ASCENT_EM, |l| l.ascent);
    let descent = first.map_or((size * 1.2 - ascent).max(0.0), |l| l.descent);
    let baseline = first.map_or(ascent, |l| l.baseline);
    let ink = nana_text::lock_text_engine(engine).layout_ink_bounds(&layout);
    let (actual_left, actual_right, actual_ascent, actual_descent) = match ink {
        Some(ink) => (
            -ink.x,
            ink.right(),
            baseline - ink.y,
            ink.bottom() - baseline,
        ),
        None => (0.0, 0.0, 0.0, 0.0),
    };
    PaintTextMetrics {
        width,
        height,
        baseline,
        ascent,
        descent,
        actual_bounding_box_left: actual_left,
        actual_bounding_box_right: actual_right,
        actual_bounding_box_ascent: actual_ascent,
        actual_bounding_box_descent: actual_descent,
        lines,
    }
}

#[cfg(test)]
pub(crate) fn paint_path_from_text(
    engine: &nana_text::SharedTextEngine,
    text: &PaintText,
    origin: [f32; 2],
    max_width: Option<f32>,
) -> PaintPath {
    let base = crate::ComputedStyle::default();
    let size = text.size.unwrap_or(nana_ui_core::UI_BASE_TEXT_SIZE);
    paint_text_to_path(engine, &base, text, size, origin, max_width)
}

pub(crate) fn paint_text_to_path(
    engine: &nana_text::SharedTextEngine,
    base: &crate::ComputedStyle,
    text: &PaintText,
    size: f32,
    origin: [f32; 2],
    max_width: Option<f32>,
) -> PaintPath {
    if text.content.is_empty() {
        return PaintPath::new();
    }
    struct PathSink(PaintPath);
    impl nana_text::OutlineSink for PathSink {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0.move_to(x, y);
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.line_to(x, y);
        }
        fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
            self.0.quad_to(cx, cy, x, y);
        }
        fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
            self.0.cubic_to(cx0, cy0, cx1, cy1, x, y);
        }
        fn close(&mut self) {
            self.0.close();
        }
    }
    let layout = paint_text_layout(engine, base, text, size, max_width);
    let mut sink = PathSink(PaintPath::new());
    nana_text::lock_text_engine(engine).emit_layout_outlines(&layout, origin, &mut sink);
    sink.0
}

pub(crate) fn paint_text_metrics_fallback(
    metrics: &crate::TextMetrics,
    size: f32,
) -> PaintTextMetrics {
    let ascent = metrics
        .ascent
        .unwrap_or(size * nana_ui_core::TEXT_APPROX_ASCENT_EM);
    let line_height = metrics.height.max(ascent);
    let descent = (line_height - ascent).max(0.0);
    PaintTextMetrics {
        width: metrics.width,
        height: metrics.height,
        baseline: ascent,
        ascent,
        descent,
        actual_bounding_box_left: 0.0,
        actual_bounding_box_right: metrics.width,
        actual_bounding_box_ascent: ascent,
        actual_bounding_box_descent: descent,
        lines: if metrics.width > 0.0 || metrics.height > 0.0 {
            vec![PaintTextLineMetrics {
                width: metrics.width,
                baseline: ascent,
                line_height,
                ascent,
                descent,
            }]
        } else {
            Vec::new()
        },
    }
}

/// 在给定主题、尺寸和交互状态下录一次 `painter`，文字按 em 估算测量。
///
/// 用于在没有 `UiWorld` 的地方检查一个 painter 录下了什么，比如它的单元
/// 测试；挂在节点上时由框架录制，文字用宿主的排版引擎测量。
pub fn record_paint(
    painter: &dyn Painter,
    theme: &CompiledTheme,
    size: [f32; 2],
    state: PaintState,
) -> PaintRecording {
    record(painter, theme, size, state, &EmPaintTextHost)
}

/// 把 `painter` 当作一张 `size` 大、分段为 `sections` 的模态对话框卡面
/// 录一次，文字按 em 估算测量。
pub fn record_modal_surface_paint(
    painter: &dyn Painter,
    theme: &CompiledTheme,
    size: [f32; 2],
    sections: crate::ModalSurfaceSections,
) -> PaintRecording {
    record_surface(painter, theme, size, sections, &EmPaintTextHost)
}

/// 录一次：先背景阶段，再前景阶段。
pub(crate) fn record(
    painter: &dyn Painter,
    theme: &CompiledTheme,
    size: [f32; 2],
    state: PaintState,
    text_host: &dyn PaintTextHost,
) -> PaintRecording {
    let mut behind = PaintContext::new(theme, size, state, text_host, false);
    painter.paint(&mut behind);
    let (behind_children, default_drawn) = behind.finish();
    let mut over = PaintContext::new(theme, size, state, text_host, default_drawn);
    painter.paint_over_children(&mut over);
    let (over_children, _) = over.finish();
    PaintRecording {
        behind_children,
        over_children,
    }
}

/// 录一张模态对话框卡面：只有背景阶段。卡面画在遮罩之上、卡片的文字与
/// 插槽之下，没有「子节点之上」可言，所以 `paint_over_children` 不录。
pub(crate) fn record_surface(
    painter: &dyn Painter,
    theme: &CompiledTheme,
    size: [f32; 2],
    sections: crate::ModalSurfaceSections,
    text_host: &dyn PaintTextHost,
) -> PaintRecording {
    let mut surface = PaintContext::new(theme, size, PaintState::default(), text_host, false);
    surface.sections = Some(sections);
    painter.paint(&mut surface);
    let (behind_children, _) = surface.finish();
    PaintRecording {
        behind_children,
        over_children: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DocumentId, MutationQueue, NodeKind, NodeStyle, StableNodeId, UiWorld};
    use nana_ui_core::{RadiusTier, SemanticPalette, ThemeDefinition, UI_METRICS};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Fills its box with a role and a tier, and counts how often it is asked.
    struct Counting {
        key: u64,
        role: SemanticColorRole,
        calls: Arc<AtomicUsize>,
    }

    impl Painter for Counting {
        fn paint(&self, cx: &mut PaintContext<'_>) {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let radius = cx.radius(RadiusTier::Md);
            let mut path = PaintPath::new();
            path.rounded_rect(cx.bounds(), [radius; 4]);
            cx.fill_path(&path, self.role);
        }

        fn paint_key(&self) -> u64 {
            self.key
        }
    }

    fn record_plain(painter: &dyn Painter, size: [f32; 2]) -> PaintRecording {
        record(
            painter,
            nana_ui_core::builtin_theme_arc(ThemeAppearance::Dark).as_ref(),
            size,
            PaintState::default(),
            &EmPaintTextHost,
        )
    }

    fn node() -> StableNodeId {
        StableNodeId::new(1).unwrap()
    }

    fn painted_world(painter: Counting) -> UiWorld {
        painted_world_with(painter)
    }

    fn painted_world_with(painter: impl Painter) -> UiWorld {
        let mut world = UiWorld::new();
        let mut queue = MutationQueue::new();
        queue.create(
            node(),
            DocumentId::new(1).unwrap(),
            NodeKind::Element { tag: "div".into() },
        );
        queue.set_style(node(), NodeStyle::default().painter(painter));
        queue.write_layout(
            node(),
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 40.0,
            },
        );
        world.commit(queue).unwrap();
        let work = world.take_system_work();
        world.resolve_styles(&work.style).unwrap();
        world
    }

    fn filled(world: &UiWorld) -> ([f32; 4], Arc<PaintPath>) {
        let extracted = world.extract_nodes(&[node()]);
        let recording = extracted[0]
            .custom_paint
            .clone()
            .expect("a painted node carries its recording");
        match &recording.behind_children[..] {
            [
                PaintOp::FillPath {
                    path,
                    paint: ResolvedPaint::Solid(color),
                },
            ] => (*color, Arc::clone(path)),
            other => panic!("unexpected recording {other:?}"),
        }
    }

    fn commit(world: &mut UiWorld, queue: MutationQueue) -> crate::SystemWork {
        world.commit(queue).unwrap();
        let work = world.take_system_work();
        world.resolve_styles(&work.style).unwrap();
        work
    }

    #[test]
    fn a_path_answers_what_it_covers_and_moves_and_parses_from_svg() {
        let path = PaintPath::from_svg("M0 0 H20 V10 H0 Z").unwrap();
        assert!(path.contains([10.0, 5.0]) && !path.contains([25.0, 5.0]));
        let stroke = StrokeStyle::new(2.0);
        assert!(path.stroke_contains([20.5, 5.0], &stroke));
        assert!(!path.stroke_contains([10.0, 5.0], &stroke));
        let moved = path.transformed([2.0, 0.0, 0.0, 1.0, 5.0, 0.0]);
        let bounds = moved.bounds().unwrap();
        assert_eq!(
            (bounds.x, bounds.y, bounds.width, bounds.height),
            (5.0, 0.0, 40.0, 10.0)
        );
        assert!(PaintPath::from_svg("M0 0 L").is_err());
        assert_eq!(PaintPath::new().bounds(), None);
    }

    #[test]
    fn a_painter_records_on_its_own_and_what_it_leaves_open_closes_innermost_first() {
        struct Open;
        impl Painter for Open {
            fn paint(&self, cx: &mut PaintContext<'_>) {
                cx.push_layer(0.5, BlendMode::Normal);
                cx.push_clip(&PaintPath::from_svg("M0 0 H10 V10 Z").unwrap());
                cx.push_layer(1.0, BlendMode::Normal);
            }
            fn paint_key(&self) -> u64 {
                0
            }
        }
        let theme = nana_ui_core::builtin_theme_arc(ThemeAppearance::Dark);
        let recording = record_paint(&Open, &theme, [10.0, 10.0], PaintState::default());
        let closes: Vec<_> = recording.behind_children[3..]
            .iter()
            .map(|op| matches!(op, PaintOp::PopLayer))
            .collect();
        assert_eq!(closes, [true, false, true]);
    }

    #[test]
    fn an_unchanged_node_is_never_re_recorded() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut world = painted_world(Counting {
            key: 1,
            role: SemanticColorRole::Surface,
            calls: Arc::clone(&calls),
        });
        let (color, _) = filled(&world);
        assert_eq!(color, SemanticPalette::dark().surface.as_rgba_array());
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        world.extract_nodes(&[node()]);
        assert_eq!(calls.load(Ordering::SeqCst), 1, "extraction alone");

        // A view rebuilt every frame hands in a fresh painter with the same key.
        let mut queue = MutationQueue::new();
        queue.set_style(
            node(),
            NodeStyle::default().painter(Counting {
                key: 1,
                role: SemanticColorRole::Surface,
                calls: Arc::clone(&calls),
            }),
        );
        let work = commit(&mut world, queue);
        assert!(
            work.render_extraction.is_empty(),
            "same key is the same style"
        );
        world.extract_nodes(&[node()]);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_new_key_re_records_without_relayout() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut world = painted_world(Counting {
            key: 1,
            role: SemanticColorRole::Surface,
            calls: Arc::clone(&calls),
        });
        filled(&world);
        let mut queue = MutationQueue::new();
        queue.set_style(
            node(),
            NodeStyle::default().painter(Counting {
                key: 2,
                role: SemanticColorRole::Accent,
                calls: Arc::clone(&calls),
            }),
        );
        let work = commit(&mut world, queue);
        assert!(
            work.layout_frontier_seeds.is_empty(),
            "a colour role is paint, not layout"
        );
        assert_eq!(work.render_extraction, vec![node()]);
        let (color, _) = filled(&world);
        assert_eq!(color, SemanticPalette::dark().accent.as_rgba_array());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_resize_re_records_at_the_new_size() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut world = painted_world(Counting {
            key: 1,
            role: SemanticColorRole::Surface,
            calls: Arc::clone(&calls),
        });
        filled(&world);
        let mut queue = MutationQueue::new();
        queue.write_layout(
            node(),
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 160.0,
                height: 40.0,
            },
        );
        commit(&mut world, queue);
        let (_, path) = filled(&world);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(
            path.verbs()
                .iter()
                .any(|verb| matches!(verb, PathVerb::LineTo([x, _]) if (*x - 160.0).abs() < 1e-3)),
            "the outline reaches the new right edge"
        );
    }

    #[test]
    fn a_theme_switch_follows_the_new_palette_and_radius_tier() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut world = painted_world(Counting {
            key: 1,
            role: SemanticColorRole::Surface,
            calls: Arc::clone(&calls),
        });
        let (_, dark_path) = filled(&world);

        let mut metrics = UI_METRICS;
        metrics.radius_md += 6.0;
        let theme = ThemeDefinition::for_appearance(ThemeAppearance::Light)
            .with_metrics(metrics)
            .with_palette(SemanticPalette::light())
            .compile()
            .expect("a test theme compiles");
        let mut queue = MutationQueue::new();
        queue.set_theme_tokens(Arc::new(theme));
        commit(&mut world, queue);

        let (color, light_path) = filled(&world);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(color, SemanticPalette::light().surface.as_rgba_array());
        // The first straight edge starts where the top-left corner ends.
        let start = |path: &PaintPath| match path.verbs()[0] {
            PathVerb::MoveTo([x, _]) => x,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(start(&dark_path), UI_METRICS.radius_md);
        assert_eq!(start(&light_path), metrics.radius_md);
    }

    #[test]
    fn draw_default_is_recorded_once_and_clips_are_balanced() {
        struct Layered;
        impl Painter for Layered {
            fn paint(&self, cx: &mut PaintContext<'_>) {
                let mut clip = PaintPath::new();
                clip.rect(cx.bounds());
                cx.push_clip(&clip);
                cx.draw_default();
                cx.draw_default();
            }
            fn paint_over_children(&self, cx: &mut PaintContext<'_>) {
                cx.draw_default();
                cx.pop_clip();
            }
            fn paint_key(&self) -> u64 {
                0
            }
        }
        let recording = record_plain(&Layered, [10.0, 10.0]);
        assert_eq!(recording.default_phase(), Some(PaintPhase::BehindChildren));
        assert!(matches!(
            &recording.behind_children[..],
            [
                PaintOp::PushClip { .. },
                PaintOp::DrawDefault,
                PaintOp::PopClip
            ]
        ));
        assert!(recording.over_children.is_empty());
    }

    #[test]
    fn arc_to_rounds_a_concave_corner_tangent_to_both_edges() {
        // Down the left edge of a cut-out, then along its floor to the right:
        // the corner at (0, 20) turns the other way from the outline's
        // convex corners.
        let mut path = PaintPath::new();
        path.move_to(0.0, 0.0).arc_to(0.0, 20.0, 40.0, 20.0, 8.0);
        let verbs = path.verbs();
        assert_eq!(verbs[1], PathVerb::LineTo([0.0, 12.0]));
        let PathVerb::CubicTo(c1, c2, end) = verbs[2] else {
            panic!("an arc follows the tangent point");
        };
        assert!((end[0] - 8.0).abs() < 1e-4 && (end[1] - 20.0).abs() < 1e-4);
        // Tangent continuity: the handles leave along the incoming edge and
        // arrive along the outgoing one.
        assert!(c1[0].abs() < 1e-4 && c1[1] > 12.0);
        assert!((c2[1] - 20.0).abs() < 1e-4 && c2[0] < 8.0);
    }

    #[test]
    fn a_path_that_is_one_rounded_rect_says_so() {
        let rect = LayoutBox {
            x: 1.0,
            y: 2.0,
            width: 30.0,
            height: 20.0,
        };
        let mut path = PaintPath::new();
        path.rounded_rect(rect, [4.0; 4]);
        assert_eq!(path.as_rounded_rect(), Some((rect, 4.0)));
        path.line_to(0.0, 0.0);
        assert_eq!(path.as_rounded_rect(), None);
    }

    #[test]
    fn the_transform_stack_is_recorded_ahead_of_the_ops_it_governs() {
        struct Turned;
        impl Painter for Turned {
            fn paint(&self, cx: &mut PaintContext<'_>) {
                let mut dot = PaintPath::new();
                dot.rect(LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0,
                });
                cx.save();
                cx.translate(10.0, 20.0);
                cx.scale(2.0, 2.0);
                cx.translate(1.0, 0.0);
                cx.fill_path(&dot, [1.0; 4]);
                cx.fill_path(&dot, [1.0; 4]);
                cx.restore();
                cx.fill_path(&dot, [1.0; 4]);
                // Changing the transform and drawing nothing records nothing.
                cx.rotate(1.0);
            }
            fn paint_key(&self) -> u64 {
                0
            }
        }
        let recording = record_plain(&Turned, [10.0, 10.0]);
        let ops = &recording.behind_children;
        assert!(
            matches!(
                ops[..],
                [
                    PaintOp::SetTransform([2.0, 0.0, 0.0, 2.0, 12.0, 20.0]),
                    PaintOp::FillPath { .. },
                    PaintOp::FillPath { .. },
                    PaintOp::SetTransform(AFFINE_IDENTITY),
                    PaintOp::FillPath { .. },
                ]
            ),
            "{ops:?}"
        );
    }

    #[test]
    fn a_gradient_resolves_its_roles_and_sorts_its_stops() {
        let theme = nana_ui_core::builtin_theme_arc(ThemeAppearance::Dark);
        let cx = PaintContext::new(
            theme.as_ref(),
            [10.0, 10.0],
            PaintState::default(),
            &EmPaintTextHost,
            false,
        );
        let ResolvedPaint::Gradient(gradient) = cx.paint(
            Gradient::linear([0.0, 0.0], [10.0, 0.0])
                .stop(1.4, SemanticColorRole::Accent)
                .stop(0.25, [1.0, 0.0, 0.0, 1.0])
                .stop(f32::NAN, [0.0; 4])
                .extend(GradientExtend::Reflect),
        ) else {
            panic!("a gradient");
        };
        assert_eq!(
            gradient.stops,
            vec![
                (0.25, [1.0, 0.0, 0.0, 1.0]),
                (1.0, SemanticPalette::dark().accent.as_rgba_array()),
            ]
        );
        assert_eq!(gradient.extend, GradientExtend::Reflect);
    }

    #[test]
    fn explicit_authoring_paint_keeps_linear_sc_rgb_until_scene_upload() {
        let theme = nana_ui_core::builtin_theme_arc(ThemeAppearance::Dark);
        let cx = PaintContext::new(
            theme.as_ref(),
            [10.0, 10.0],
            PaintState::default(),
            &EmPaintTextHost,
            false,
        );
        let color = nana_ui_core::PaintColor::LinearScRgb {
            channels: [1.25, -0.125, 0.25],
            alpha: 0.7,
        };
        assert_eq!(cx.paint(color), ResolvedPaint::Authoring(color));
        let ResolvedPaint::Gradient(gradient) = cx.paint(
            Gradient::linear([0.0, 0.0], [10.0, 0.0])
                .stop(0.0, color)
                .stop(1.0, [0.0, 0.0, 0.0, 1.0]),
        ) else {
            panic!("explicit gradient");
        };
        let stops = gradient.linear_stops.as_ref().expect("linear stops");
        assert!((stops[0].1[0] - 1.25).abs() <= 1.0e-6);
        assert!((stops[0].1[1] + 0.125).abs() <= 1.0e-6);
        assert!((stops[0].1[3] - 0.7).abs() <= 1.0e-6);
    }

    /// Records the state it was painted in.
    struct Stateful(Arc<std::sync::Mutex<Vec<PaintState>>>);

    impl Painter for Stateful {
        fn paint(&self, cx: &mut PaintContext<'_>) {
            self.0.lock().unwrap().push(cx.state());
        }
        fn paint_key(&self) -> u64 {
            0
        }
    }

    #[test]
    fn a_state_change_re_records_with_the_new_state() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut world = UiWorld::new();
        let mut queue = MutationQueue::new();
        let document = DocumentId::new(1).unwrap();
        queue.create(node(), document, NodeKind::Element { tag: "div".into() });
        queue.set_style(
            node(),
            NodeStyle::default().painter(Stateful(Arc::clone(&seen))),
        );
        queue.set_interaction(
            node(),
            crate::InteractionState {
                pointer_events: true,
                focusable: false,
            },
        );
        queue.write_layout(
            node(),
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
        );
        commit(&mut world, queue);
        let recording = |world: &UiWorld| {
            world.extract_nodes(&[node()])[0]
                .custom_paint
                .clone()
                .expect("painted")
        };
        let before = recording(&world);
        world.set_pointer_hover(document, 1, Some(node())).unwrap();
        let work = world.take_system_work();
        assert!(
            work.render_extraction.contains(&node()),
            "hover repaints a painter"
        );
        let after = recording(&world);
        world.extract_nodes(&[node()]);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2, "once per state, not per extraction");
        assert!(!seen[0].hovered && seen[1].hovered, "{seen:?}");
        // It paints the same whatever the state: the scene keeps its
        // triangles, which it reuses by identity.
        assert!(Arc::ptr_eq(&before, &after));
    }

    #[test]
    fn a_painter_that_measured_text_re_records_on_a_font_change_only() {
        struct Measures(Arc<AtomicUsize>);
        impl Painter for Measures {
            fn paint(&self, cx: &mut PaintContext<'_>) {
                self.0.fetch_add(1, Ordering::SeqCst);
                cx.measure_text(&PaintText::new("label"), None);
            }
            fn paint_key(&self) -> u64 {
                0
            }
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let mut world = painted_world_with(Measures(Arc::clone(&calls)));
        world.extract_nodes(&[node()]);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let restyle = |world: &mut UiWorld, edit: &dyn Fn(&mut nana_ui_core::LayoutStyle)| {
            let mut style = NodeStyle::default().painter(Measures(Arc::clone(&calls)));
            edit(Arc::make_mut(&mut style.layout));
            let mut queue = MutationQueue::new();
            queue.set_style(node(), style);
            commit(world, queue);
            world.extract_nodes(&[node()]);
        };
        // A new resolved style that measures the same: no re-record.
        restyle(&mut world, &|layout| {
            layout.paint_colors.color = Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0]))
        });
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // Another family measures differently.
        restyle(&mut world, &|layout| {
            layout.paint_colors.color = Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0]));
            layout.text_ext.font_family = Some("Serif".into());
        });
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn text_is_measured_and_wraps_when_narrowed() {
        struct Measures(Arc<std::sync::Mutex<Vec<PaintTextMetrics>>>);
        impl Painter for Measures {
            fn paint(&self, cx: &mut PaintContext<'_>) {
                let text = PaintText::new("a label long enough to wrap")
                    .size(12.0)
                    .wrap(true);
                let mut sizes = self.0.lock().unwrap();
                sizes.push(cx.measure_text(&text, None));
                sizes.push(cx.measure_text(&text, Some(40.0)));
            }
            fn paint_key(&self) -> u64 {
                0
            }
        }
        let sizes = Arc::new(std::sync::Mutex::new(Vec::new()));
        let world = painted_world_with(Measures(Arc::clone(&sizes)));
        world.extract_nodes(&[node()]);
        let sizes = sizes.lock().unwrap();
        let (line, wrapped) = (&sizes[0], &sizes[1]);
        assert!(line.width > 40.0 && line.height > 0.0, "{line:?}");
        assert!(wrapped.width <= 40.0 + 1e-3, "{wrapped:?}");
        assert!(
            wrapped.height > line.height * 1.5,
            "{wrapped:?} vs {line:?}"
        );
        assert!(line.baseline > 0.0 && line.baseline < line.height);
    }

    #[test]
    fn opacity_layers_and_blends_are_recorded_around_the_ops_they_govern() {
        struct Layered;
        impl Painter for Layered {
            fn paint(&self, cx: &mut PaintContext<'_>) {
                let mut dot = PaintPath::new();
                dot.rect(cx.bounds());
                cx.set_opacity(0.5);
                cx.fill_path(&dot, [1.0; 4]);
                cx.push_layer(0.25, BlendMode::Normal);
                cx.set_blend(BlendMode::Multiply);
                cx.fill_path(&dot, [1.0; 4]);
                // An unbalanced layer is closed at the end of the phase.
            }
            fn paint_key(&self) -> u64 {
                0
            }
        }
        let ops = record_plain(&Layered, [10.0, 10.0]).behind_children;
        assert!(
            matches!(
                ops[..],
                [
                    PaintOp::SetOpacity(0.5),
                    PaintOp::FillPath { .. },
                    PaintOp::PushLayer {
                        opacity: 0.25,
                        blend: BlendMode::Normal
                    },
                    PaintOp::PushLayer {
                        opacity: 1.0,
                        blend: BlendMode::Multiply
                    },
                    PaintOp::FillPath { .. },
                    PaintOp::PopLayer,
                    PaintOp::PopLayer,
                ]
            ),
            "{ops:?}"
        );
    }

    #[test]
    fn a_painter_decides_which_points_of_its_box_hit() {
        /// Hits only in a disc, and paints only its left half.
        struct Disc {
            painted: bool,
        }
        impl Painter for Disc {
            fn paint(&self, cx: &mut PaintContext<'_>) {
                let mut half = PaintPath::new();
                half.rect(LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: 50.0,
                    height: 100.0,
                });
                cx.fill_path(&half, [1.0; 4]);
            }
            fn hit_test(&self, local: [f32; 2], size: [f32; 2]) -> Option<bool> {
                (!self.painted).then(|| {
                    let (dx, dy) = (local[0] - size[0] / 2.0, local[1] - size[1] / 2.0);
                    dx * dx + dy * dy <= 50.0 * 50.0
                })
            }
            fn hit_painted_outline(&self) -> bool {
                self.painted
            }
            fn paint_key(&self) -> u64 {
                u64::from(self.painted)
            }
        }
        for painted in [false, true] {
            let mut world = UiWorld::new();
            let document = DocumentId::new(1).unwrap();
            let mut queue = MutationQueue::new();
            queue.create(node(), document, NodeKind::Element { tag: "div".into() });
            queue.set_style(node(), NodeStyle::default().painter(Disc { painted }));
            queue.set_interaction(
                node(),
                crate::InteractionState {
                    pointer_events: true,
                    focusable: false,
                },
            );
            queue.write_layout(
                node(),
                LayoutBox {
                    x: 10.0,
                    y: 10.0,
                    width: 100.0,
                    height: 100.0,
                },
            );
            commit(&mut world, queue);
            world.rebuild_hit_test(document);
            let hit = |x, y| world.hit_test(document, x, y) == Some(node());
            if painted {
                assert!(
                    hit(30.0, 100.0) && !hit(90.0, 30.0),
                    "only the painted half"
                );
            } else {
                assert!(hit(60.0, 60.0), "the disc's centre");
                assert!(!hit(13.0, 13.0), "a corner of the box, outside the disc");
            }
        }
    }

    #[test]
    fn a_painted_outline_hit_follows_a_re_record_without_an_index_rebuild() {
        /// Paints its right half only while selected.
        struct Grows;
        impl Painter for Grows {
            fn paint(&self, cx: &mut PaintContext<'_>) {
                let mut half = PaintPath::new();
                half.rect(LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: if cx.state().selected { 100.0 } else { 50.0 },
                    height: 100.0,
                });
                cx.fill_path(&half, [1.0; 4]);
            }
            fn hit_painted_outline(&self) -> bool {
                true
            }
            fn paint_key(&self) -> u64 {
                0
            }
        }
        let mut world = UiWorld::new();
        let document = DocumentId::new(1).unwrap();
        let mut queue = MutationQueue::new();
        queue.create(node(), document, NodeKind::Element { tag: "div".into() });
        queue.set_style(node(), NodeStyle::default().painter(Grows));
        queue.set_interaction(
            node(),
            crate::InteractionState {
                pointer_events: true,
                focusable: false,
            },
        );
        queue.write_layout(
            node(),
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
            },
        );
        commit(&mut world, queue);
        world.rebuild_hit_test(document);
        assert_ne!(world.hit_test(document, 80.0, 50.0), Some(node()));
        let mut queue = MutationQueue::new();
        queue.set_accessibility(
            node(),
            crate::AccessibilityState {
                selected: Some(true),
                ..Default::default()
            },
        );
        commit(&mut world, queue);
        // The frame extracts (and re-records) the node; the hit index keeps
        // the entry it built, which reads the recording through its slot.
        world.extract_nodes(&[node()]);
        assert_eq!(world.hit_test(document, 80.0, 50.0), Some(node()));
    }

    #[test]
    fn a_dashed_stroke_hits_only_on_its_dashes() {
        let mut line = PaintPath::new();
        line.move_to(0.0, 5.0).line_to(40.0, 5.0);
        let recording = PaintRecording {
            behind_children: vec![PaintOp::StrokePath {
                path: Arc::new(line),
                paint: ResolvedPaint::Solid([1.0; 4]),
                stroke: StrokeStyle::new(4.0).dash(vec![10.0, 10.0], 0.0),
            }],
            over_children: Vec::new(),
        };
        assert!(recording.contains([5.0, 5.0], [40.0, 10.0]));
        assert!(!recording.contains([15.0, 5.0], [40.0, 10.0]), "a gap");
        assert!(recording.contains([25.0, 6.5], [40.0, 10.0]));
    }

    #[test]
    fn a_painter_set_on_the_node_outlives_style_rewrites() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut world = painted_world(Counting {
            key: 1,
            role: SemanticColorRole::Surface,
            calls: Arc::clone(&calls),
        });
        let mut queue = MutationQueue::new();
        queue.set_painter(
            node(),
            Some(NodePainter::new(Counting {
                key: 7,
                role: SemanticColorRole::Accent,
                calls: Arc::clone(&calls),
            })),
        );
        commit(&mut world, queue);
        let (color, _) = filled(&world);
        assert_eq!(
            color,
            SemanticPalette::dark().accent.as_rgba_array(),
            "the node's painter wins"
        );
        // A component projecting a style without a painter leaves it on.
        let mut queue = MutationQueue::new();
        queue.set_style(node(), NodeStyle::default());
        commit(&mut world, queue);
        let (color, _) = filled(&world);
        assert_eq!(color, SemanticPalette::dark().accent.as_rgba_array());
        let mut queue = MutationQueue::new();
        queue.set_painter(node(), None);
        let work = commit(&mut world, queue);
        assert_eq!(work.render_extraction, vec![node()]);
        assert!(world.extract_nodes(&[node()])[0].custom_paint.is_none());
    }

    #[test]
    fn path_boolean_ops_cover_all_four_ops_self_intersection_evenodd_and_empty() {
        let mut left = PaintPath::new();
        left.rect(LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 20.0,
            height: 20.0,
        });
        let mut right = PaintPath::new();
        right.rect(LayoutBox {
            x: 10.0,
            y: 0.0,
            width: 20.0,
            height: 20.0,
        });

        let u = left.union(&right);
        assert!(u.contains([5.0, 10.0]));
        assert!(u.contains([15.0, 10.0]));
        assert!(u.contains([25.0, 10.0]));
        assert!(!u.contains([35.0, 10.0]));

        let i = left.intersect(&right);
        assert!(!i.contains([5.0, 10.0]));
        assert!(i.contains([15.0, 10.0]));
        assert!(!i.contains([25.0, 10.0]));

        let d = left.difference(&right);
        assert!(d.contains([5.0, 10.0]));
        assert!(!d.contains([15.0, 10.0]));
        assert!(!d.contains([25.0, 10.0]));

        let x = left.xor(&right);
        assert!(x.contains([5.0, 10.0]));
        assert!(!x.contains([15.0, 10.0]));
        assert!(x.contains([25.0, 10.0]));

        // Disjoint intersection and self-contained difference return empty paths.
        let mut far = PaintPath::new();
        far.rect(LayoutBox {
            x: 100.0,
            y: 100.0,
            width: 10.0,
            height: 10.0,
        });
        assert!(left.intersect(&far).is_empty());
        assert!(left.difference(&left).is_empty());

        // Self-intersecting bowtie: NonZero fills the center cross, EvenOdd still fills two lobes.
        let mut bowtie = PaintPath::new();
        bowtie
            .move_to(0.0, 0.0)
            .line_to(20.0, 20.0)
            .line_to(20.0, 0.0)
            .line_to(0.0, 20.0)
            .close();
        let bowtie_u = bowtie.union(&PaintPath::new());
        assert!(bowtie_u.contains([3.0, 10.0]));
        assert!(bowtie_u.contains([17.0, 10.0]));

        // EvenOdd concentric square cuts out the inner hole before boolean ops.
        let mut holed = PaintPath::new().with_fill_rule(FillRule::EvenOdd);
        holed
            .rect(LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 40.0,
                height: 40.0,
            })
            .rect(LayoutBox {
                x: 10.0,
                y: 10.0,
                width: 20.0,
                height: 20.0,
            });
        let mut strip = PaintPath::new();
        strip.rect(LayoutBox {
            x: 15.0,
            y: 0.0,
            width: 10.0,
            height: 40.0,
        });
        let holed_intersect = holed.intersect(&strip);
        assert!(holed_intersect.contains([20.0, 5.0]));
        assert!(!holed_intersect.contains([20.0, 20.0]), "hole preserved");
        assert!(holed_intersect.contains([20.0, 35.0]));

        // Curved inputs flatten at PATH_FLATTEN_TOLERANCE into a polyline usable for stroke_contains.
        let mut circle = PaintPath::new();
        circle.ellipse(LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 20.0,
            height: 20.0,
        });
        let clipped_circle = circle.difference(&right);
        assert!(clipped_circle.verbs().iter().all(|v| matches!(
            v,
            PathVerb::MoveTo(_) | PathVerb::LineTo(_) | PathVerb::Close
        )));
        assert!(clipped_circle.contains([5.0, 10.0]));
        assert!(!clipped_circle.contains([15.0, 10.0]));
        assert!(clipped_circle.stroke_contains([10.0, 5.0], &StrokeStyle::new(2.0)));
    }

    fn bundled_test_text_engine() -> nana_text::SharedTextEngine {
        let mut policy = nana_text::font::FallbackPolicy::empty();
        policy.set_generic(nana_text::font::GenericFamily::SansSerif, ["Noto Sans SC"]);
        let mut fonts = nana_text::font::FontSystem::with_policy(policy);
        fonts
            .register_file(
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../nana-ui-core/assets/fonts/NotoSansSC-Variable.ttf"
                ),
                &nana_text::font::FaceDescriptor::default(),
            )
            .expect("the bundled UI face registers");
        Arc::new(std::sync::Mutex::new(nana_text::NativeTextEngine::new(
            fonts,
        )))
    }

    #[test]
    fn text_path_and_metrics_unify_with_nana_text_and_path_booleans() {
        let engine = bundled_test_text_engine();

        let base_text = PaintText::new("Ág\nxy").size(24.0).wrap(true);
        let spaced = PaintText::new("Ág\nxy")
            .size(24.0)
            .wrap(true)
            .letter_spacing(6.0);
        let m1 = paint_text_metrics_from_engine(
            &engine,
            &crate::ComputedStyle::default(),
            &base_text,
            24.0,
            Some(200.0),
        );
        let m2 = paint_text_metrics_from_engine(
            &engine,
            &crate::ComputedStyle::default(),
            &spaced,
            24.0,
            Some(200.0),
        );
        assert_eq!(m1.lines.len(), 2);
        assert!(m1.lines[1].baseline > m1.lines[0].baseline);
        assert!(m1.ascent > 0.0 && m1.descent > 0.0);
        assert!(m1.actual_bounding_box_ascent > 0.0);
        assert!(m1.actual_bounding_box_descent > 0.0);
        assert!(m1.actual_bounding_box_right > 0.0);
        assert!(m2.width > m1.width, "letter_spacing widens text");

        // PaintPath::from_text produces outlines usable in booleans.
        let text_outline = paint_path_from_text(
            &engine,
            &PaintText::new("HI").size(32.0),
            [10.0, 10.0],
            None,
        );
        assert!(!text_outline.is_empty());
        let bounds = text_outline.bounds().unwrap();
        let mut plate = PaintPath::new();
        plate.rect(LayoutBox {
            x: 0.0,
            y: 0.0,
            width: bounds.x + bounds.width + 20.0,
            height: bounds.y + bounds.height + 20.0,
        });
        let punched = plate.difference(&text_outline);
        assert!(!punched.is_empty());
        assert!(punched.contains([2.0, 2.0]));
    }

    #[test]
    fn paint_text_records_letter_spacing_decorations_stroke_and_shadows() {
        let mut world = UiWorld::new();
        let mut queue = MutationQueue::new();
        queue.create(
            node(),
            DocumentId::new(1).unwrap(),
            NodeKind::Element { tag: "div".into() },
        );
        struct StyledText;
        impl Painter for StyledText {
            fn paint(&self, cx: &mut PaintContext<'_>) {
                let text = PaintText::new("Hi")
                    .size(16.0)
                    .letter_spacing(2.5)
                    .decoration(
                        PaintTextDecoration::underline()
                            .with_overline(true)
                            .style(nana_ui_core::TextDecorationStyle::Wavy)
                            .color([1.0, 0.0, 0.0, 1.0])
                            .thickness(2.0),
                    )
                    .stroke(PaintTextStroke::new(1.5, [0.0, 0.0, 0.0, 1.0]))
                    .shadow(PaintTextShadow::new([1.0, 2.0], 3.0, [0.0, 0.0, 0.0, 0.5]))
                    .shadow(PaintTextShadow::new([3.0, 4.0], 6.0, [0.0, 0.0, 1.0, 0.4]));
                cx.text(cx.bounds(), text);
            }
            fn paint_key(&self) -> u64 {
                1
            }
        }
        queue.set_style(node(), NodeStyle::default().painter(StyledText));
        queue.write_layout(
            node(),
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 120.0,
                height: 40.0,
            },
        );
        commit(&mut world, queue);
        let extracted = world.extract_nodes(&[node()]);
        let recording = extracted[0].custom_paint.as_ref().unwrap();
        let [
            PaintOp::Text {
                letter_spacing,
                effects: Some(effects),
                ..
            },
        ] = &recording.behind_children[..]
        else {
            panic!("expected styled PaintOp::Text: {recording:?}");
        };
        assert_eq!(*letter_spacing, 2.5);
        assert!(
            effects
                .decoration
                .as_ref()
                .is_some_and(|d| d.line.underline && d.line.overline)
        );
        assert!(effects.stroke.is_some());
        assert_eq!(effects.shadows.len(), 2);
    }

    #[test]
    fn custom_paint_text_path_and_metrics_invalidate_without_costing_unused_nodes() {
        let mut world = UiWorld::new();
        let mut shaper = crate::NanaTextEngineShaper::new(bundled_test_text_engine());
        let doc = DocumentId::new(1).unwrap();
        let text_node = StableNodeId::new(1).unwrap();
        let plain_node = StableNodeId::new(2).unwrap();
        let text_calls = Arc::new(AtomicUsize::new(0));
        let plain_calls = Arc::new(AtomicUsize::new(0));

        struct OutlinePainter(Arc<AtomicUsize>);
        impl Painter for OutlinePainter {
            fn paint(&self, cx: &mut PaintContext<'_>) {
                self.0.fetch_add(1, Ordering::SeqCst);
                let spec = PaintText::new("HI").letter_spacing(1.5);
                let metrics = cx.measure_text(&spec, None);
                assert!(metrics.width > 0.0 && metrics.ascent > 0.0);
                let outline = cx.text_path(&spec, [4.0, 4.0], None);
                assert!(!outline.is_empty());
                cx.fill_path(&outline, [0.2, 0.4, 0.8, 1.0]);
            }
            fn paint_key(&self) -> u64 {
                77
            }
        }
        struct PlainPainter(Arc<AtomicUsize>);
        impl Painter for PlainPainter {
            fn paint(&self, cx: &mut PaintContext<'_>) {
                self.0.fetch_add(1, Ordering::SeqCst);
                cx.rounded_rect(cx.bounds(), 0.0, BoxPaint::fill([0.1, 0.1, 0.1, 1.0]));
            }
            fn paint_key(&self) -> u64 {
                88
            }
        }

        let mut queue = MutationQueue::new();
        for id in [text_node, plain_node] {
            queue.create(id, doc, NodeKind::Element { tag: "div".into() });
            queue.write_layout(
                id,
                LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: 200.0,
                    height: 80.0,
                },
            );
        }
        queue.set_style(
            text_node,
            NodeStyle::default().painter(OutlinePainter(Arc::clone(&text_calls))),
        );
        queue.set_style(
            plain_node,
            NodeStyle::default().painter(PlainPainter(Arc::clone(&plain_calls))),
        );
        commit(&mut world, queue);

        let work = world.take_system_work();
        world.shape_text(&work.text, &mut shaper).unwrap();
        let initial_extracted = world.extract_nodes(&[text_node, plain_node]);
        assert!(matches!(
            &initial_extracted[0].custom_paint.as_ref().unwrap().behind_children[0],
            PaintOp::FillPath { path, .. } if !path.is_empty()
        ));
        assert_eq!(text_calls.load(Ordering::SeqCst), 1);
        assert_eq!(plain_calls.load(Ordering::SeqCst), 1);

        // Font change on plain_node does not re-record it (zero text dependency overhead),
        // whereas font change on text_node triggers re-recording because it used text_path/measure_text.
        let mut queue = MutationQueue::new();
        queue.set_style(
            text_node,
            NodeStyle {
                layout: Arc::new(nana_ui_core::LayoutStyle {
                    font_size: Some(28.0),
                    ..nana_ui_core::LayoutStyle::default()
                }),
                ..NodeStyle::default().painter(OutlinePainter(Arc::clone(&text_calls)))
            },
        );
        queue.set_style(
            plain_node,
            NodeStyle {
                layout: Arc::new(nana_ui_core::LayoutStyle {
                    font_size: Some(28.0),
                    ..nana_ui_core::LayoutStyle::default()
                }),
                ..NodeStyle::default().painter(PlainPainter(Arc::clone(&plain_calls)))
            },
        );
        commit(&mut world, queue);
        world.extract_nodes(&[text_node, plain_node]);
        assert_eq!(text_calls.load(Ordering::SeqCst), 2);
        assert_eq!(plain_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn porter_duff_and_mask_hit_testing_matches_compositing() {
        let make_rect = |x, y, width, height| {
            let mut p = PaintPath::new();
            p.rect(LayoutBox {
                x,
                y,
                width,
                height,
            });
            p
        };
        let full = make_rect(0.0, 0.0, 40.0, 40.0);
        let hole = make_rect(10.0, 10.0, 20.0, 20.0);

        struct CutoutPainter {
            full: PaintPath,
            hole: PaintPath,
        }
        impl Painter for CutoutPainter {
            fn paint(&self, cx: &mut PaintContext<'_>) {
                cx.fill_path(&self.full, [1.0, 0.0, 0.0, 1.0]);
                cx.set_blend(BlendMode::DestinationOut);
                cx.fill_path(&self.hole, [0.0, 0.0, 0.0, 1.0]);
            }
            fn paint_key(&self) -> u64 {
                901
            }
        }
        let rec_cut = record_plain(
            &CutoutPainter {
                full: full.clone(),
                hole: hole.clone(),
            },
            [40.0, 40.0],
        );
        assert!(rec_cut.contains([5.0, 5.0], [40.0, 40.0]));
        assert!(!rec_cut.contains([20.0, 20.0], [40.0, 40.0]));

        struct LumMaskPainter {
            full: PaintPath,
            bright: PaintPath,
            dark: PaintPath,
        }
        impl Painter for LumMaskPainter {
            fn paint(&self, cx: &mut PaintContext<'_>) {
                cx.fill_path(&self.full, [0.0, 1.0, 0.0, 1.0]);
                cx.push_mask(MaskKind::Luminance);
                cx.fill_path(&self.bright, [1.0, 1.0, 1.0, 1.0]);
                cx.fill_path(&self.dark, [0.0, 0.0, 0.0, 1.0]);
                cx.pop_mask();
            }
            fn paint_key(&self) -> u64 {
                902
            }
        }
        let rec_mask = record_plain(
            &LumMaskPainter {
                full,
                bright: make_rect(0.0, 0.0, 20.0, 40.0),
                dark: make_rect(20.0, 0.0, 20.0, 40.0),
            },
            [40.0, 40.0],
        );
        assert!(rec_mask.contains([10.0, 20.0], [40.0, 40.0]));
        assert!(!rec_mask.contains([30.0, 20.0], [40.0, 40.0]));
    }

    #[test]
    fn gradient_pattern_image_and_smoothing_builders_record_p3_fields() {
        struct P3Painter;
        impl Painter for P3Painter {
            fn paint(&self, cx: &mut PaintContext<'_>) {
                let make_rect = |x, y, width, height| {
                    let mut p = PaintPath::new();
                    p.rect(LayoutBox {
                        x,
                        y,
                        width,
                        height,
                    });
                    p
                };
                let grad = Gradient::radial_two_circle([10.0, 10.0], 2.0, [20.0, 20.0], 18.0)
                    .stop(0.0, [1.0, 0.0, 0.0, 1.0])
                    .stop(1.0, [0.0, 0.0, 1.0, 1.0])
                    .color_space(GradientColorSpace::Oklab)
                    .transform([2.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                cx.fill_path(&make_rect(0.0, 0.0, 20.0, 20.0), grad);

                let pattern = PaintPattern::new("atlas.png")
                    .with_src_rect(LayoutBox {
                        x: 4.0,
                        y: 4.0,
                        width: 8.0,
                        height: 8.0,
                    })
                    .with_repeat(PatternRepeat::RepeatX)
                    .with_smoothing(false);
                cx.fill_path(&make_rect(0.0, 20.0, 20.0, 20.0), pattern);

                cx.save();
                cx.set_image_smoothing(false);
                assert!(!cx.image_smoothing());
                assert_eq!(cx.image_sampling(), nana_ui_core::ImageSampling::Nearest);
                cx.draw_image(
                    LayoutBox {
                        x: 20.0,
                        y: 0.0,
                        width: 20.0,
                        height: 20.0,
                    },
                    PaintImage::new("frame.png")
                        .with_src_rect(LayoutBox {
                            x: 0.0,
                            y: 0.0,
                            width: 16.0,
                            height: 16.0,
                        })
                        .with_nine_slice([4.0, 4.0, 4.0, 4.0], true),
                );
                cx.restore();
                assert!(cx.image_smoothing());

                let r1 = TextureRegion::new(
                    "atlas.png",
                    LayoutBox {
                        x: 0.0,
                        y: 0.0,
                        width: 8.0,
                        height: 8.0,
                    },
                );
                let r2 = TextureRegion::new(
                    "atlas.png",
                    LayoutBox {
                        x: 8.0,
                        y: 0.0,
                        width: 8.0,
                        height: 8.0,
                    },
                );
                cx.draw_texture_regions(&[
                    (
                        &r1,
                        LayoutBox {
                            x: 20.0,
                            y: 20.0,
                            width: 10.0,
                            height: 10.0,
                        },
                    ),
                    (
                        &r2,
                        LayoutBox {
                            x: 30.0,
                            y: 20.0,
                            width: 10.0,
                            height: 10.0,
                        },
                    ),
                ]);
            }
            fn paint_key(&self) -> u64 {
                903
            }
        }

        let rec = record_plain(&P3Painter, [40.0, 40.0]);
        assert!(matches!(
            &rec.behind_children[0],
            PaintOp::FillPath {
                paint: ResolvedPaint::Gradient(g),
                ..
            } if g.color_space == GradientColorSpace::Oklab
                && matches!(g.shape, GradientShape::RadialTwoCircle { .. })
                && g.transform == [2.0, 0.0, 0.0, 1.0, 0.0, 0.0]
        ));
        assert!(matches!(
            &rec.behind_children[1],
            PaintOp::FillPath {
                paint: ResolvedPaint::Pattern(p),
                ..
            } if p.repeat == PatternRepeat::RepeatX
                && p.sampling == nana_ui_core::ImageSampling::Nearest
        ));
        assert!(matches!(
            &rec.behind_children[2],
            PaintOp::Image {
                sampling: nana_ui_core::ImageSampling::Nearest,
                src_rect: Some(_),
                nine_slice: Some([4.0, 4.0, 4.0, 4.0]),
                nine_slice_fill: true,
                ..
            }
        ));
        assert!(matches!(
            &rec.behind_children[3],
            PaintOp::TextureRegionBatch { items, .. } if items.len() == 2
        ));
    }
}
