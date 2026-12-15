//! The primitive record and its kinds.

use super::*;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct QuadSurfacePaint {
    pub presentation_masks: Vec<nana_ui_core::PresentationMaskSample>,
    pub background_material: Option<nana_ui_core::MaterialRef>,
    pub border_material: Option<nana_ui_core::MaterialRef>,
    pub background_image: Option<BackgroundImage>,
    /// Extra CSS `background-image` layers after the first (below it).
    pub background_layers: Vec<BackgroundImage>,
    /// `<img src>` replaced content, painted above background layers.
    pub content_image: Option<BackgroundImage>,
    pub mask: Option<nana_ui_core::MaskImage>,
    /// Resolved polygon vertices in border-box coordinates (px).
    pub polygon_clip: Option<Vec<[f32; 2]>>,
    pub filter: Option<ColorFilter>,
    pub backdrop_filter: Option<nana_ui_core::BackdropFilter>,
    /// Extra `box-shadow` layers after the primary (GPU cap 4 including primary).
    pub extra_shadows: Vec<ComponentElevation>,
    pub outline_width: f32,
    pub outline_color: Option<nana_ui_core::PaintColor>,
    pub mix_blend: MixBlendMode,
    /// Per-side stroke (T,R,B,L). All-zero keeps [`ScenePrimitiveKind::Quad::border_width`].
    pub border_widths: [f32; 4],
    /// Per-side colors (T,R,B,L). `None` falls back to the quad `border_color`.
    pub border_colors: [Option<nana_ui_core::PaintColor>; 4],
    /// Per-side shader style (T,R,B,L): 0 solid, 1 dashed, 2 dotted.
    pub border_styles: [u8; 4],
    /// Minimal `border-image` 9-slice (`url()` / linear-gradient + slice).
    pub border_image: Option<BorderImageSpec>,
    /// Optional source pixel crop `(x, y, width, height)` for `content_image`.
    pub content_src_rect: Option<SceneRect>,
    /// Optional 9-slice inset `[top, right, bottom, left]` in source pixels for `content_image`.
    pub content_nine_slice: Option<[f32; 4]>,
    /// Whether the center tile of `content_nine_slice` is painted (default `true` for 9-slice panels).
    pub content_nine_slice_fill: bool,
    /// When set, outer shadows fill the solid box interior instead of hollowing CSS box-shadow style.
    pub shadow_solid: bool,
}

impl QuadSurfacePaint {
    /// True when this surface adds no border, outline, shadow, image, mask,
    /// clip, material, filter, or non-normal blend mode — leaving a pure solid
    /// quad fill eligible for root-clear folding.
    pub fn is_plain_solid_surface(&self) -> bool {
        let Self {
            presentation_masks,
            background_material,
            border_material,
            background_image,
            background_layers,
            content_image,
            mask,
            polygon_clip,
            filter,
            backdrop_filter,
            extra_shadows,
            outline_width,
            outline_color: _,
            mix_blend,
            border_widths,
            border_colors: _,
            border_styles: _,
            border_image,
            content_src_rect: _,
            content_nine_slice: _,
            content_nine_slice_fill: _,
            shadow_solid: _,
        } = self;
        presentation_masks.is_empty()
            && background_material.is_none()
            && border_material.is_none()
            && background_image.is_none()
            && background_layers.is_empty()
            && content_image.is_none()
            && mask.is_none()
            && polygon_clip.is_none()
            && filter.is_none()
            && backdrop_filter.is_none()
            && extra_shadows.is_empty()
            && *outline_width <= 0.0
            && *mix_blend == MixBlendMode::Normal
            && border_widths.iter().all(|&w| w <= 0.0)
            && border_image.is_none()
    }
}

/// Re-layout text attributes carried only when `ScenePrimitiveKind::Text::layout`
/// is missing or its wrapping budget does not match the primitive box.
#[derive(Debug, Clone, PartialEq)]
pub struct FallbackTextSpec {
    pub size: f32,
    pub weight: Option<u16>,
    pub family: Option<String>,
    pub line_height: Option<LineHeightSpec>,
    pub letter_spacing: f32,
    pub wrap: bool,
    pub ellipsis: bool,
    pub max_lines: Option<u16>,
    pub horizontal_alignment: TextHorizontalAlignment,
    pub italic: bool,
    pub wrap_break: nana_ui_core::TextWrapBreak,
    pub opentype: SceneTextOpenType,
}

impl Default for FallbackTextSpec {
    fn default() -> Self {
        Self {
            size: 14.0,
            weight: None,
            family: None,
            line_height: None,
            letter_spacing: 0.0,
            wrap: false,
            ellipsis: false,
            max_lines: None,
            horizontal_alignment: TextHorizontalAlignment::Start,
            italic: false,
            wrap_break: nana_ui_core::TextWrapBreak::default(),
            opentype: SceneTextOpenType::default(),
        }
    }
}

/// Returns `true` when `retained` was laid out against the same line-wrapping
/// budget as `bounds` and can therefore be drawn directly without fallback shaping.
pub fn retained_text_layout_matches_box(
    retained: &nana_ui_runtime::RetainedTextLayout,
    bounds: SceneRect,
) -> bool {
    let layout = &retained.layout;
    let (budget, line_box) = if layout.is_vertical() {
        (layout.constraints.max_height_px, bounds.height.max(0.0))
    } else {
        (layout.constraints.max_width_px, bounds.width.max(0.0))
    };
    budget == Some(line_box)
}

#[derive(Debug, Clone, PartialEq)]
pub enum ScenePrimitiveKind {
    Quad {
        background: Option<nana_ui_core::PaintColor>,
        border_color: Option<nana_ui_core::PaintColor>,
        border_width: f32,
        corner_radius: [f32; 4],
        shadow: Option<ComponentElevation>,
        /// Images, masks, materials and filters: rare, and over a kilobyte,
        /// so boxed to keep every primitive (and every frame building one)
        /// small.
        surface: Box<QuadSurfacePaint>,
    },
    QuadBatch {
        bounds: Vec<SceneRect>,
        background: Option<nana_ui_core::PaintColor>,
        border_color: Option<nana_ui_core::PaintColor>,
        border_width: f32,
        corner_radius: [f32; 4],
        shadow: Option<ComponentElevation>,
        surface: Box<QuadSurfacePaint>,
    },
    /// One batch of solid-color quads with per-item colors (editor color
    /// swatch decorators). Mirrors [`ScenePrimitiveKind::QuadBatch`]: one
    /// scene slot regardless of count and color variety, so a large set
    /// never saturates `u8` slot indices. No shadow and no surface paint —
    /// decorative overlays only.
    QuadColorBatch {
        bounds: Vec<SceneRect>,
        /// One fill per quad. By contract resolved sRGB: these are swatches
        /// and markers whose colours are data, never an authored paint
        /// value, so they stay 16 bytes apiece.
        colors: Vec<[f32; 4]>,
        border_color: Option<nana_ui_core::PaintColor>,
        border_width: f32,
        corner_radius: [f32; 4],
    },
    Text {
        content: nana_ui_runtime::TextValue,
        color: Option<nana_ui_core::PaintColor>,
        vertical_alignment: TextVerticalAlignment,
        /// Theme-resolved committed-text spans. Empty means solid `color`.
        spans: Vec<SceneTextSpan>,
        /// The `nana-text` layout Runtime measured this text with, when the
        /// host resolved plain text through an engine (Issue #95). Present, it
        /// is the placement authority for these glyphs; `fallback` carries the
        /// re-layout inputs only when missing or when its wrapping budget does
        /// not match the paint box.
        layout: Option<nana_ui_runtime::RetainedTextLayout>,
        /// Fallback shaping/wrapping inputs when `layout` cannot be used directly.
        fallback: Option<Box<FallbackTextSpec>>,
        /// Decoration lines, outline and shadow layers, by byte range: all
        /// the painter draws of them.
        rich: Option<Arc<SceneRichPaint>>,
        /// Per-glyph presentation: effects and a reveal the text shader
        /// samples on the motion clock. Not part of what the glyphs were
        /// built from, so changing it rebuilds no instance.
        presentation: Option<Arc<SceneGlyphPresentation>>,
    },
    Icon {
        icon: Icon,
        color: Option<nana_ui_core::PaintColor>,
    },
    /// Many instances of one icon in a single primitive. Mirrors
    /// [`ScenePrimitiveKind::QuadBatch`]: one scene slot regardless of count,
    /// so a large set (editor whitespace tab arrows) never saturates `u8`
    /// slot indices.
    IconBatch {
        bounds: Vec<SceneRect>,
        icon: Icon,
        color: Option<nana_ui_core::PaintColor>,
    },
    Spinner {
        phase: u8,
        color: Option<nana_ui_core::PaintColor>,
    },
    Stroke {
        points: Vec<[f32; 2]>,
        width: f32,
        color: nana_ui_core::PaintColor,
        /// Per-point stroke widths. Empty means every vertex uses [`Self::Stroke::width`].
        widths: Vec<f32>,
        cap: StrokeCap,
        /// Dash and per-point colors. `None` is the Graph / TimeSeries path:
        /// no extra heap and the painter keeps the solid uniform emit.
        pattern: Option<Box<StrokePattern>>,
    },
    /// A texture the host registered, sampled into the primitive's box.
    HostTexture {
        texture: SceneHostTexture,
        /// `mask-image` / `-webkit-mask-image` alpha for the sampling.
        /// Same value as [`QuadSurfacePaint::mask`] (gradient or `url()`).
        mask: Option<nana_ui_core::MaskImage>,
        /// The rounding of the primitive's own box, in [`Self::Quad`]'s
        /// corner order. The content is drawn in this shape.
        corner_radius: [f32; 4],
    },
    /// A chart's marks, drawn by the painter's chart pipeline.
    Chart {
        /// The marks. Type-erased so the scene stays clear of the chart
        /// model; the painter reads it as `nana_ui_charts::ChartGpuPayload`.
        payload: nana_ui_runtime::scene_contract::CustomGpuPayload,
        /// Node-local ink of the marks when it reaches past the box.
        ink_bounds: Option<nana_ui_core::LogicalRect>,
    },
    /// A node drawn by a renderer the host registered under
    /// [`CustomRenderNode::renderer`].
    Custom {
        node: CustomRenderNode,
        /// The node's `mask-image`. No painter applies it to an extension's
        /// output; a renderer that cannot honour one reads it to refuse.
        mask: Option<nana_ui_core::MaskImage>,
    },
    /// Triangles a node's `Painter` produced (Issue #217): path fills,
    /// strokes and shadows, already clipped and anti-aliased on the CPU.
    /// Vertices are node-local; `origin` places them in the node's layout
    /// space, so a node that only moves keeps its mesh.
    Path {
        mesh: Arc<PathMesh>,
        origin: [f32; 2],
        /// The node's `mask-image`, multiplied into every fragment of the
        /// mesh. See [`NodeMask`].
        node_mask: Option<Arc<NodeMask>>,
    },
    /// A painter layer opens (Issue #217): what the node paints from here to
    /// the matching [`Self::LayerEnd`] draws into its own layer, which then
    /// composites with `opacity` and `blend`, cut to `clip` (layout space,
    /// under the primitive's transform) when there is one.
    LayerBegin {
        opacity: f32,
        blend: MixBlendMode,
        clip: Option<SceneRect>,
        mask: Option<nana_ui_core::MaskKind>,
    },
    /// The layer closes, after `mask` has been applied to it.
    LayerEnd { mask: Option<LayerMask> },
}

/// A mesh applied to a painter layer before it composites.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerMask {
    pub mesh: Arc<PathMesh>,
    /// Places the node-local mesh in layout space, as for
    /// [`ScenePrimitiveKind::Path`].
    pub origin: [f32; 2],
    pub mode: LayerMaskMode,
    /// The node's `mask-image`, for [`LayerMaskMode::Keep`]; `None` for the
    /// other modes.
    pub node_mask: Option<Arc<NodeMask>>,
}

/// What a [`LayerMask`] does to the layer under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerMaskMode {
    /// Remove the layer where the mesh covers it.
    Erase,
    /// Recolour the layer with the mesh's paint, keeping the layer's alpha.
    Tint,
    /// Scale the layer by [`LayerMask::node_mask`] where the mesh covers it.
    /// Glyphs, icons and images a painter draws on a masked node take the
    /// node's mask this way: their pipelines do not evaluate one.
    Keep,
}

/// A node's `mask-image` as its `Painter`'s output takes it (Issue #217).
///
/// The mask lies over the node's own layout box exactly as it does over the
/// node's own quad: node-local `p` samples it at `p / size`, so a painted
/// shape and the node's background fade alike. Past the box — a shadow or a
/// glow reaching out — it holds the value at the box's edge (a gradient's
/// end stops), where CSS `mask-clip: border-box` would cut everything off.
///
/// Only gradients: a `url()` mask is not applied to painter output (the node
/// counts it in `runtime.paint.mask_unsupported`).
#[derive(Debug, Clone, PartialEq)]
pub struct NodeMask {
    pub gradient: nana_ui_core::CssGradient,
    /// The node's layout size, logical px, both axes positive.
    pub size: [f32; 2],
}

/// What a [`ScenePrimitiveKind::HostTexture`] samples, and how.
///
/// The slot names the texture in the host's registry
/// ([`nana_ui_runtime::TextureSlotName`]); nothing here is a GPU
/// object. A `SceneResourceProducer` registered for the slot is handed this.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneHostTexture {
    pub slot: Arc<str>,
    /// The node's revision of the slot. Two primitives sampling one slot in
    /// a frame must agree on it.
    pub revision: u64,
    pub fit: nana_ui_core::ContentFit,
    pub sampling: nana_ui_core::ImageSampling,
    /// Draw the alpha checkerboard under the texture.
    pub checkerboard: bool,
    /// Scale of the texture inside its fitted rect; `1.0` is the fit itself.
    pub zoom: f32,
}

impl SceneHostTexture {
    /// The slot sampled whole (`Fill`), resampled, at its own size.
    pub fn new(slot: impl Into<Arc<str>>) -> Self {
        Self {
            slot: slot.into(),
            revision: 0,
            fit: nana_ui_core::ContentFit::Fill,
            sampling: nana_ui_core::ImageSampling::Resample,
            checkerboard: false,
            zoom: 1.0,
        }
    }
}

impl ScenePrimitiveKind {
    /// The primitive a node's [`CustomRenderNode`] draws as.
    ///
    /// Runtime names what draws a node by renderer; this is where the two
    /// built-in names become their own kinds, so nothing downstream compares
    /// a name. A chart node without marks has nothing built in to draw and
    /// stays [`Self::Custom`].
    pub fn from_custom_render(
        node: CustomRenderNode,
        mask: Option<nana_ui_core::MaskImage>,
        corner_radius: [f32; 4],
    ) -> Self {
        if node.is_host_texture() {
            return Self::HostTexture {
                texture: SceneHostTexture {
                    slot: node.resource,
                    revision: node.revision,
                    fit: node.fit,
                    sampling: node.sampling,
                    checkerboard: node.checkerboard,
                    zoom: node.zoom,
                },
                mask,
                corner_radius,
            };
        }
        if node.renders(nana_ui_runtime::scene_contract::CHART_RENDERER)
            && let Some(payload) = node.payload
        {
            return Self::Chart {
                payload,
                ink_bounds: node.ink_bounds,
            };
        }
        Self::Custom { node, mask }
    }

    /// If this primitive is a pure opaque solid-fill `Quad` with no border,
    /// rounding, shadow, image, mask, material, or filter, returns its fill
    /// color; otherwise `None`.
    pub fn opaque_solid_cover_color(&self, opacity: f32) -> Option<nana_ui_core::PaintColor> {
        let Self::Quad {
            background: Some(bg),
            border_color: _,
            border_width,
            corner_radius,
            shadow: None,
            surface,
        } = self
        else {
            return None;
        };
        (opacity >= 1.0
            && *border_width <= 0.0
            && corner_radius.iter().all(|&r| r <= 0.0)
            && surface.is_plain_solid_surface())
        .then_some(*bg)
    }

    /// True when this primitive evaluates node compositor transforms/opacity
    /// directly via `motion.wgsl` `evaluate()` in its shader.
    pub fn evaluates_compositor_motion_on_gpu(&self) -> bool {
        match self {
            Self::Quad { .. }
            | Self::QuadBatch { .. }
            | Self::QuadColorBatch { .. }
            | Self::Text { .. }
            | Self::Icon { .. }
            | Self::IconBatch { .. }
            | Self::Spinner { .. }
            | Self::Stroke { .. } => true,
            Self::HostTexture { .. } => true,
            Self::Chart { .. } | Self::Custom { .. } => false,
            Self::Path { node_mask, .. } => node_mask.is_none(),
            Self::LayerBegin { .. } | Self::LayerEnd { .. } => false,
        }
    }

    /// Returns `true` when this primitive carries wide-gamut or HDR authoring
    /// colors (or amplifying filters) that require a floating-point linear
    /// working buffer rather than `[0, 1]`-clamping `Rgba8UnormSrgb`.
    pub fn has_extended_color(&self) -> bool {
        match self {
            Self::Quad {
                background,
                border_color,
                shadow,
                surface,
                ..
            }
            | Self::QuadBatch {
                background,
                border_color,
                shadow,
                surface,
                ..
            } => {
                background.is_some_and(nana_ui_core::PaintColor::is_extended_srgb)
                    || border_color.is_some_and(nana_ui_core::PaintColor::is_extended_srgb)
                    || shadow.as_ref().is_some_and(|s| s.color.is_extended_srgb())
                    || surface_has_extended_color(surface)
            }
            Self::Text {
                color, spans, rich, ..
            } => {
                color.is_some_and(nana_ui_core::PaintColor::is_extended_srgb)
                    || spans.iter().any(|s| s.color.is_extended_srgb())
                    || rich
                        .as_ref()
                        .is_some_and(|r| rich_paint_has_extended_color(r))
            }
            Self::Icon { color, .. }
            | Self::Spinner { color, .. }
            | Self::IconBatch { color, .. } => {
                color.is_some_and(nana_ui_core::PaintColor::is_extended_srgb)
            }
            // The per-quad fills are resolved sRGB by contract.
            Self::QuadColorBatch { border_color, .. } => {
                border_color.is_some_and(nana_ui_core::PaintColor::is_extended_srgb)
            }
            Self::Path { mesh, .. } => path_mesh_has_extended_color(mesh),
            Self::LayerEnd { mask } => mask
                .as_ref()
                .is_some_and(|m| path_mesh_has_extended_color(&m.mesh)),
            // A stroke is painted from its colour's sRGB projection.
            Self::Stroke { .. }
            | Self::HostTexture { .. }
            | Self::Chart { .. }
            | Self::Custom { .. }
            | Self::LayerBegin { .. } => false,
        }
    }
}

pub(super) fn color_filter_has_extended_color(filter: &ColorFilter) -> bool {
    const EPS: f32 = 1.0e-3;
    filter.brightness > 1.0 + EPS
        || filter.saturate > 1.0 + EPS
        || filter
            .drop_shadow
            .as_ref()
            .is_some_and(|s| s.color.is_extended_srgb())
}

fn background_image_has_extended_color(image: &BackgroundImage) -> bool {
    match image {
        BackgroundImage::Gradient(nana_ui_core::CssGradient::Linear(g)) => {
            g.stops.iter().any(|s| s.color.is_extended_srgb())
        }
        BackgroundImage::Gradient(nana_ui_core::CssGradient::Radial(g)) => {
            g.stops.iter().any(|s| s.color.is_extended_srgb())
        }
        BackgroundImage::Url { .. } => false,
    }
}

fn surface_has_extended_color(surface: &QuadSurfacePaint) -> bool {
    surface
        .background_image
        .as_ref()
        .is_some_and(background_image_has_extended_color)
        || surface
            .background_layers
            .iter()
            .any(background_image_has_extended_color)
        || surface
            .content_image
            .as_ref()
            .is_some_and(background_image_has_extended_color)
        || surface
            .filter
            .as_ref()
            .is_some_and(color_filter_has_extended_color)
        || surface
            .backdrop_filter
            .as_ref()
            .is_some_and(|bf| bf.saturate > 1.0 + 1.0e-3)
        || surface
            .extra_shadows
            .iter()
            .any(|s| s.color.is_extended_srgb())
        || surface
            .outline_color
            .is_some_and(nana_ui_core::PaintColor::is_extended_srgb)
        || surface
            .border_colors
            .iter()
            .flatten()
            .any(|c| c.is_extended_srgb())
        || surface
            .border_image
            .as_ref()
            .is_some_and(|bi| background_image_has_extended_color(&bi.source))
}

fn text_effects_has_extended_color(fx: &SceneTextEffects) -> bool {
    fx.decoration_color
        .is_some_and(nana_ui_core::PaintColor::is_extended_srgb)
        || fx
            .emphasis_color
            .is_some_and(nana_ui_core::PaintColor::is_extended_srgb)
        || fx.stroke.is_some_and(|s| s.color.is_extended_srgb())
        || fx.shadows.iter().any(|s| s.color.is_extended_srgb())
}

fn rich_paint_has_extended_color(rich: &SceneRichPaint) -> bool {
    text_effects_has_extended_color(&rich.base)
        || rich
            .runs
            .iter()
            .any(|run| text_effects_has_extended_color(&run.effects))
}

fn path_mesh_has_extended_color(mesh: &PathMesh) -> bool {
    const EPS: f32 = 1.0e-3;
    mesh.paint_color
        .is_some_and(nana_ui_core::PaintColor::is_extended_srgb)
        || mesh
            .gradient
            .as_ref()
            .and_then(|g| g.linear_stops.as_ref())
            .is_some_and(|stops| {
                stops.iter().any(|(_, [r, g, b, _])| {
                    [*r, *g, *b]
                        .into_iter()
                        .any(|c| c.is_finite() && (c < -EPS || c > 1.0 + EPS))
                })
            })
}

/// Optional dash and per-point colors for [`ScenePrimitiveKind::Stroke`].
///
/// Empty `dash` is solid. Empty `colors` uses the stroke's uniform `color`.
/// The painter only walks these slices when they are non-empty, so unused
/// decorations do not add GPU instance fields or shader work. Graph /
/// TimeSeries keep [`ScenePrimitiveKind::Stroke::pattern`] as `None`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StrokePattern {
    /// SVG-style on/off lengths. Negative or non-finite values disable dash
    /// (treated as solid). A single-cycle odd list is repeated to even length.
    pub dash: Vec<f32>,
    pub dash_offset: f32,
    /// SVG `pathLength` for dasharray/dashoffset. Zero, negative, or
    /// non-finite is unset (use geometric length). Dashes are in these units:
    /// geometric `s` maps to `s * (path_length / geometric_length)` before
    /// phase. Ignored when `dash` is empty (solid). Scene Stroke callers set
    /// this field; CSS does not extract it (generic SVG is resvg).
    pub path_length: f32,
    /// Per-point colors. Used only when `len` matches the stroke point count;
    /// each segment takes the color of its start vertex. By contract
    /// resolved sRGB: a sampled ramp, never an authored paint value.
    pub colors: Vec<[f32; 4]>,
}

/// End-cap of an articulated stroke segment.
///
/// Round is the Ciallo vanilla disc. Butt is a flat cut at the endpoint.
/// Square extends half-width past the endpoint, then cuts flat. The painter
/// expands Square on the CPU and reuses the Butt GPU path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StrokeCap {
    #[default]
    Round,
    Butt,
    Square,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScenePrimitive {
    pub id: PrimitiveId,
    pub node: StableNodeId,
    pub bounds: SceneRect,
    /// Node-local extra transform (default [`AffineTransform::IDENTITY`]).
    /// Composed after the node's world transform in [`UiScene::draw_primitive`].
    pub transform: AffineTransform,
    /// Ancestor clip chain followed by the primitive's own local clips.
    /// The shared prefix points at the ancestor allocation; own clips carry
    /// node-local transforms and are placed in [`UiScene::draw_primitive`].
    pub clips: Arc<[ClipRegion]>,
    /// Paint opacity excluding ancestor opacity groups.
    pub opacity: f32,
    pub z_index: i32,
    pub document_order: usize,
    /// Painted outside the layer its node presents (a modal frame's scrim):
    /// the node's own fade and its own group leave it out, and it shows by
    /// its own opacity under what the node inherits. The painter says so
    /// ([`nana_ui_runtime::scene_contract::WidgetQuad::outside_own_layer`]).
    pub outside_own_layer: bool,
    pub kind: ScenePrimitiveKind,
}

// Every primitive the scene holds or a builder makes is this size, and an
// unoptimized build gives each one its own stack slot: inlining a large rare
// field (the quad surface was 1 KiB) grew the builders' frames past 150 KiB
// each. Box such fields instead.
const _: () = assert!(std::mem::size_of::<ScenePrimitive>() <= 512);
