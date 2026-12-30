use std::sync::Arc;

use nana_ui_core::{
    ButtonKind, ControlSize, Icon, JustifySpec, LengthSpec, OverflowSpec, PaintTransform,
    PositionSpec, RadiusTier, SemanticColor, SemanticColorRole, SemanticPalette, ThemeMetrics,
};
use nana_ui_runtime::Icons;

use nana_ui_runtime::__framework::overlay_surfaces::modal_root_style;
use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::scene_contract::{
    ComponentTextRegion, WidgetPaintCtx, WidgetPaintOp, WidgetPaintOutput, WidgetQuad,
    WidgetTaggedOp, WidgetVisual,
};
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentView, Entity, FrameworkError,
    HostTextureNode, InteractionState, LayoutBox, MutationQueue, NodeKind, NodeStyle, OpenSurface,
    SceneGpuNode, StableNodeId, TextContent, TextHorizontalAlignment, UiWorld,
};
use nana_ui_runtime::{Activate, IconButton, Stack, Text};

/// Zoom scale step and clamp for the viewer surface.
pub const ZOOM_STEP: f32 = 1.12;
pub const ZOOM_MIN: f32 = 1.0;
pub const ZOOM_MAX: f32 = 6.0;

pub(crate) const SURFACE_PAD: f32 = nana_ui_core::space::PAGE * 2.0 + nana_ui_core::space::SM;
const SURFACE_PAD_TOP: f32 = SURFACE_PAD;
const SURFACE_PAD_RIGHT: f32 = SURFACE_PAD;
const SURFACE_PAD_BOTTOM: f32 = nana_ui_core::space::PAGE;
const SURFACE_PAD_LEFT: f32 = SURFACE_PAD;
const CLOSE_INSET: f32 = nana_ui_core::space::XXL;
const METADATA_GAP: f32 = nana_ui_core::space::LG;
const COVERAGE: f32 = 0.75;
/// How far the navigation sits above the foot of the stage.
const NAVIGATION_INSET: f32 = nana_ui_core::space::XL;

/// Close, outside (scrim), and surface interaction are distinct.
/// Mounted viewers dismiss through the shared overlay lifecycle on Escape.
///
/// `Previous` and `Next` ask for the neighbouring image of the gallery the
/// viewer shows ([`ImageViewer::gallery`]); the application loads it and
/// writes the new position back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageViewerEvent {
    Close,
    Outside,
    Interaction,
    Previous,
    Next,
}

/// Resolved geometry and colours for an [`ImageViewer`] component.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageViewerLayout {
    pub scrim: LayoutBox,
    pub surface: LayoutBox,
    pub stage: LayoutBox,
    pub name: Option<ComponentTextRegion>,
    pub metadata: Option<ComponentTextRegion>,
    pub content: LayoutBox,
    pub scrim_color: [f32; 4],
    pub surface_color: [f32; 4],
    pub stage_color: [f32; 4],
}

/// Visual payload projected by [`ImageViewer`].
#[derive(Debug, Clone, PartialEq)]
pub struct ImageViewerVisual {
    pub intrinsic_size: Option<(u32, u32)>,
    pub name: Option<Arc<str>>,
    pub metadata: Option<Arc<str>>,
    pub zoom: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

impl ImageViewerVisual {
    /// Resolves `bounds`-relative scrim, surface, stage, content, and labels.
    #[must_use]
    pub fn layout_at(
        &self,
        bounds: LayoutBox,
        palette: &SemanticPalette,
        scrim: SemanticColor,
        metrics: ThemeMetrics,
    ) -> ImageViewerLayout {
        self.layout_at_in(
            bounds,
            palette,
            scrim,
            metrics,
            nana_ui_core::TypographyTokens::DEFAULT,
        )
    }

    pub(crate) fn layout_at_in(
        &self,
        bounds: LayoutBox,
        palette: &SemanticPalette,
        scrim: SemanticColor,
        metrics: ThemeMetrics,
        typography: nana_ui_core::TypographyTokens,
    ) -> ImageViewerLayout {
        let mut viewer = ImageViewer::new(ImageViewerContent::None);
        viewer.intrinsic_size = self.intrinsic_size;
        if let Some(name) = &self.name {
            viewer = viewer.name(Arc::clone(name));
        }
        if let Some(metadata) = &self.metadata {
            viewer = viewer.metadata(Arc::clone(metadata));
        }
        viewer.zoom = self.zoom;
        viewer.offset = ImageViewerOffset::new(self.offset_x, self.offset_y);
        let geometry = viewer.geometry_in(bounds, metrics, typography);
        let mut stage = palette.background.as_rgba_array();
        stage[3] = 0.34;
        ImageViewerLayout {
            scrim: geometry.scrim,
            surface: geometry.surface,
            stage: geometry.stage,
            name: self
                .name
                .as_ref()
                .zip(geometry.name)
                .map(|(text, region)| ComponentTextRegion {
                    bounds: region,
                    content: Arc::clone(text).into(),
                    color: Some(palette.text.as_rgba_array().into()),
                    font_size: typography.meta,
                    font_weight: Some(typography.semibold),
                }),
            metadata: self
                .metadata
                .as_ref()
                .zip(geometry.metadata)
                .map(|(text, region)| ComponentTextRegion {
                    bounds: region,
                    content: Arc::clone(text).into(),
                    color: Some(palette.muted.as_rgba_array().into()),
                    font_size: typography.hint,
                    font_weight: None,
                }),
            content: geometry.content,
            scrim_color: scrim.as_rgba_array(),
            surface_color: palette.surface.as_rgba_array(),
            stage_color: stage,
        }
    }
}

impl WidgetVisual for ImageViewerVisual {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn dyn_eq(&self, other: &dyn std::any::Any) -> bool {
        other.downcast_ref::<Self>() == Some(self)
    }

    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::PALETTE
            .union(nana_ui_core::ThemeDependencyMask::METRICS)
            .union(nana_ui_core::ThemeDependencyMask::TYPOGRAPHY_ANY)
            .union(nana_ui_core::ThemeDependencyMask::EFFECT)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_SHAPE)
    }

    fn aligns_by_bottom_edge(&self) -> bool {
        true
    }

    fn paint(&self, ctx: &WidgetPaintCtx<'_>) -> WidgetPaintOutput {
        let layout = self.layout_at_in(
            ctx.bounds,
            &ctx.style_model.palette,
            ctx.theme.effects().media_scrim,
            ctx.style_model.metrics,
            ctx.theme.typography(),
        );
        let mut out = WidgetPaintOutput::new();
        out.root_paint = nana_ui_runtime::scene_contract::RootSurfacePaint::CssOnly;

        out.push(
            10,
            WidgetPaintOp::Quad(WidgetQuad {
                rect: layout.scrim,
                fill: Some(layout.scrim_color.into()),
                ..WidgetQuad::default()
            }),
        );
        out.push(
            11,
            WidgetPaintOp::Quad(WidgetQuad {
                rect: layout.surface,
                fill: Some(layout.surface_color.into()),
                corner_radius: [ctx.chrome_radii.md; 4],
                ..WidgetQuad::default()
            }),
        );
        out.push(
            12,
            WidgetPaintOp::Quad(WidgetQuad {
                rect: layout.stage,
                fill: Some(layout.stage_color.into()),
                ..WidgetQuad::default()
            }),
        );
        if let Some(custom) = ctx.world.custom_render(ctx.id) {
            out.push_tagged(
                WidgetTaggedOp::new(
                    13,
                    WidgetPaintOp::CustomGpu {
                        bounds: layout.content,
                        node: custom.clone(),
                    },
                )
                .with_extra_clip(layout.stage),
            );
        }
        if let Some(name) = &layout.name {
            out.push(
                15,
                WidgetPaintOp::Text(
                    nana_ui_runtime::__framework::widget_visual::widget_text_region(
                        name,
                        TextHorizontalAlignment::Start,
                        true,
                    ),
                ),
            );
        }
        if let Some(metadata) = &layout.metadata {
            out.push(
                16,
                WidgetPaintOp::Text(
                    nana_ui_runtime::__framework::widget_visual::widget_text_region(
                        metadata,
                        TextHorizontalAlignment::Start,
                        true,
                    ),
                ),
            );
        }
        out
    }
}

impl ImageViewer {
    /// Resolves `id`'s image-viewer scrim, surface, stage, content, and label geometry.
    #[must_use]
    pub fn layout(world: &UiWorld, id: StableNodeId) -> Option<ImageViewerLayout> {
        let visual =
            nana_ui_runtime::__framework::world_widget_visual_as::<ImageViewerVisual>(world, id)?;
        let bounds = nana_ui_runtime::__framework::world_component_layout_box(world, id)?;
        let style_model = nana_ui_runtime::__framework::world_node_style_model(world, id);
        Some(
            visual.layout_at_in(
                bounds,
                &style_model.palette,
                nana_ui_runtime::__framework::world_node_theme(world, id)
                    .effects()
                    .media_scrim,
                style_model.metrics,
                nana_ui_runtime::__framework::world_node_theme(world, id).typography(),
            ),
        )
    }
}

/// Where the image on screen sits in the gallery the application shows:
/// `index` (from zero) of `count`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageViewerPosition {
    pub index: usize,
    pub count: usize,
}

impl ImageViewerPosition {
    pub const fn new(index: usize, count: usize) -> Self {
        Self { index, count }
    }

    /// Whether there is an image before this one.
    pub const fn has_previous(self) -> bool {
        self.index > 0 && self.index < self.count
    }

    /// Whether there is an image after this one.
    pub const fn has_next(self) -> bool {
        self.index + 1 < self.count
    }

    /// "3 / 9": the image's place, counted from one.
    pub fn counter(self) -> String {
        format!("{} / {}", self.index + 1, self.count)
    }

    /// A gallery of one image has nowhere to go.
    const fn navigates(self) -> bool {
        self.count > 1
    }
}

/// Application-owned visual content. NanaUI never stores pixels or codecs.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum ImageViewerContent {
    #[default]
    None,
    Child(StableNodeId),
    HostTexture(nana_ui_runtime::TextureSlotName),
    CustomRender(SceneGpuNode),
}

impl ImageViewerContent {
    pub fn child(id: StableNodeId) -> Self {
        Self::Child(id)
    }

    pub fn host_texture(slot: impl Into<nana_ui_runtime::TextureSlotName>) -> Self {
        Self::HostTexture(slot.into())
    }

    pub fn custom_render(node: SceneGpuNode) -> Self {
        Self::CustomRender(node)
    }

    pub fn as_child(&self) -> Option<StableNodeId> {
        match self {
            Self::Child(id) => Some(*id),
            _ => None,
        }
    }

    /// HostTexture slots project as [`SceneGpuNode::HostTexture`]. Empty identities are omitted.
    pub fn as_custom_render(&self) -> Option<SceneGpuNode> {
        match self {
            Self::HostTexture(slot) if !slot.is_empty() => Some(SceneGpuNode::HostTexture(
                HostTextureNode::new(slot.to_resource()),
            )),
            Self::CustomRender(SceneGpuNode::HostTexture(host)) if !host.slot.trim().is_empty() => {
                Some(SceneGpuNode::HostTexture(host.clone()))
            }
            Self::CustomRender(SceneGpuNode::CustomPass(pass))
                if !pass.renderer_id.trim().is_empty() && !pass.resource.trim().is_empty() =>
            {
                Some(SceneGpuNode::CustomPass(pass.clone()))
            }
            Self::CustomRender(SceneGpuNode::InlineGpu(inline)) => {
                Some(SceneGpuNode::InlineGpu(inline.clone()))
            }
            _ => None,
        }
    }
}

impl From<StableNodeId> for ImageViewerContent {
    fn from(id: StableNodeId) -> Self {
        Self::Child(id)
    }
}

impl From<SceneGpuNode> for ImageViewerContent {
    fn from(node: SceneGpuNode) -> Self {
        Self::CustomRender(node)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ImageViewerOffset {
    pub x: f32,
    pub y: f32,
}

impl ImageViewerOffset {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageViewerDrag {
    pub pointer_id: u64,
    pub origin_x: f32,
    pub origin_y: f32,
    pub starting_offset: ImageViewerOffset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageViewerHit {
    Close,
    Stage,
    Surface,
    Scrim,
    Miss,
}

/// Overlay chrome plus the zoom/pan-transformed content box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageViewerGeometry {
    pub scrim: LayoutBox,
    pub surface: LayoutBox,
    pub stage: LayoutBox,
    pub close: LayoutBox,
    pub name: Option<LayoutBox>,
    pub metadata: Option<LayoutBox>,
    pub content: LayoutBox,
}

impl ImageViewerGeometry {
    pub fn hit(self, x: f32, y: f32) -> ImageViewerHit {
        if self.close.contains(x, y) {
            ImageViewerHit::Close
        } else if self.stage.contains(x, y) {
            ImageViewerHit::Stage
        } else if self.surface.contains(x, y) {
            ImageViewerHit::Surface
        } else if self.scrim.contains(x, y) {
            ImageViewerHit::Scrim
        } else {
            ImageViewerHit::Miss
        }
    }
}

/// The controls a viewer assembles as its own children
/// ([`AppContext::assemble_image_viewer`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ImageViewerControls {
    pub(crate) close: Option<StableNodeId>,
    /// The row that centres the navigation over the foot of the stage.
    pub(crate) navigation: Option<StableNodeId>,
    pub(crate) previous: Option<StableNodeId>,
    pub(crate) counter: Option<StableNodeId>,
    pub(crate) next: Option<StableNodeId>,
}

impl ImageViewerControls {
    /// The viewer's own children among them, in their order.
    fn ids(self) -> impl Iterator<Item = StableNodeId> {
        [self.navigation, self.close].into_iter().flatten()
    }
}

/// Full-window overlay viewer. Application owns decode and HostTexture/content.
///
/// Its controls are real controls — focusable, named, with hover and press
/// states — that the viewer assembles after its content, so a
/// [`ImageViewerContent::Child`] that covers the whole stage never covers
/// them.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageViewer {
    pub name: Option<Arc<str>>,
    pub metadata: Option<Arc<str>>,
    pub content: ImageViewerContent,
    pub intrinsic_size: Option<(u32, u32)>,
    pub zoom: f32,
    pub offset: ImageViewerOffset,
    pub dragging: Option<ImageViewerDrag>,
    /// The gallery this image belongs to. With more than one image the
    /// viewer shows previous / next controls and the image's place ("3 / 9"),
    /// and ← / → ask for the neighbouring image.
    pub gallery: Option<ImageViewerPosition>,
    /// Accessible name of the close control; `None` says the framework's
    /// (`image_viewer.close`).
    pub close_label: Option<Arc<str>>,
    /// Accessible name of the previous-image control; `None` says the
    /// framework's (`image_viewer.previous`).
    pub previous_label: Option<Arc<str>>,
    /// Accessible name of the next-image control; `None` says the
    /// framework's (`image_viewer.next`).
    pub next_label: Option<Arc<str>>,
    /// Open while in a tree under an `OverlayHost`; the host's own opening
    /// and closing is written back. See [`nana_ui_runtime::Dialog::open`].
    pub open: bool,
    pub style: NodeStyle,
    pub(crate) controls: ImageViewerControls,
}

impl ImageViewer {
    pub fn new(content: impl Into<ImageViewerContent>) -> Self {
        Self {
            name: None,
            metadata: None,
            content: content.into(),
            intrinsic_size: None,
            zoom: ZOOM_MIN,
            offset: ImageViewerOffset::ZERO,
            dragging: None,
            gallery: None,
            close_label: None,
            previous_label: None,
            next_label: None,
            open: false,
            style: overlay_style(),
            controls: ImageViewerControls::default(),
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn intrinsic_size(mut self, width: u32, height: u32) -> Self {
        self.intrinsic_size = (width > 0 && height > 0).then_some((width, height));
        self
    }

    pub fn name(mut self, name: impl Into<Arc<str>>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn metadata(mut self, metadata: impl Into<Arc<str>>) -> Self {
        self.metadata = Some(metadata.into());
        self
    }

    /// Show image `index` (from zero) of a gallery of `count`.
    pub fn gallery(mut self, index: usize, count: usize) -> Self {
        self.gallery = Some(ImageViewerPosition::new(index, count));
        self
    }

    pub fn close_label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.close_label = Some(label.into());
        self
    }

    pub fn previous_label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.previous_label = Some(label.into());
        self
    }

    pub fn next_label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.next_label = Some(label.into());
        self
    }

    /// The gallery, when it has somewhere to go.
    fn navigation(&self) -> Option<ImageViewerPosition> {
        self.gallery.filter(|gallery| gallery.navigates())
    }

    /// Height of the caption row under the stage, with the gap above it.
    fn caption_band(&self) -> f32 {
        self.caption_band_in(nana_ui_core::TypographyTokens::DEFAULT)
    }

    fn caption_band_in(&self, typography: nana_ui_core::TypographyTokens) -> f32 {
        if self.name.is_some() || self.metadata.is_some() {
            METADATA_GAP + typography.line
        } else {
            0.0
        }
    }

    /// The event asking for the neighbouring image, if there is one.
    fn step(&self, forward: bool) -> Option<ImageViewerEvent> {
        let gallery = self.navigation()?;
        if forward {
            gallery.has_next().then_some(ImageViewerEvent::Next)
        } else {
            gallery.has_previous().then_some(ImageViewerEvent::Previous)
        }
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    pub fn close_size(metrics: ThemeMetrics) -> f32 {
        ControlSize::Small.height_in(metrics)
    }

    pub fn geometry(&self, bounds: LayoutBox, metrics: ThemeMetrics) -> ImageViewerGeometry {
        self.geometry_in(bounds, metrics, nana_ui_core::TypographyTokens::DEFAULT)
    }

    pub(crate) fn geometry_in(
        &self,
        bounds: LayoutBox,
        metrics: ThemeMetrics,
        typography: nana_ui_core::TypographyTokens,
    ) -> ImageViewerGeometry {
        let surface = inset(
            bounds,
            SURFACE_PAD_LEFT,
            SURFACE_PAD_TOP,
            SURFACE_PAD_RIGHT,
            SURFACE_PAD_BOTTOM,
        );
        let has_name = self.name.is_some();
        let has_metadata = self.metadata.is_some();
        let band = self.caption_band_in(typography);
        let stage = LayoutBox {
            x: surface.x,
            y: surface.y,
            width: surface.width,
            height: (surface.height - band).max(0.0),
        };
        let (name, metadata) = caption_boxes(surface, has_name, has_metadata, typography.line);
        let zoom = clamp_zoom(self.zoom);
        let fitted = fitted_bounds(stage, self.intrinsic_size);
        let offset = clamp_offset(self.offset, zoom, stage, fitted);
        ImageViewerGeometry {
            scrim: bounds,
            surface,
            stage,
            close: close_box(surface, metrics),
            name,
            metadata,
            content: transform_about(fitted, stage, zoom, offset),
        }
    }

    /// CSS matrix around the stage center: scale(zoom) then translate(offset).
    pub fn content_transform(&self) -> PaintTransform {
        let zoom = clamp_zoom(self.zoom);
        let offset = if zoom <= 1.0 {
            ImageViewerOffset::ZERO
        } else {
            self.offset
        };
        PaintTransform {
            a: zoom,
            d: zoom,
            e: offset.x,
            f: offset.y,
            ..PaintTransform::default()
        }
    }

    /// Applies zoom/pan about `stage` center.
    pub fn transformed_bounds(&self, content: LayoutBox, stage: LayoutBox) -> LayoutBox {
        let zoom = clamp_zoom(self.zoom);
        transform_about(
            content,
            stage,
            zoom,
            clamp_offset(self.offset, zoom, stage, content),
        )
    }

    pub fn pointer_down(
        &mut self,
        geometry: &ImageViewerGeometry,
        pointer_id: u64,
        x: f32,
        y: f32,
    ) -> Option<ImageViewerEvent> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        match geometry.hit(x, y) {
            ImageViewerHit::Close => {
                self.dragging = None;
                Some(ImageViewerEvent::Close)
            }
            ImageViewerHit::Stage => {
                self.begin_pan(pointer_id, x, y);
                Some(ImageViewerEvent::Interaction)
            }
            ImageViewerHit::Surface => {
                self.dragging = None;
                Some(ImageViewerEvent::Interaction)
            }
            ImageViewerHit::Scrim => {
                self.dragging = None;
                Some(ImageViewerEvent::Outside)
            }
            ImageViewerHit::Miss => None,
        }
    }

    pub fn pointer_move(
        &mut self,
        geometry: &ImageViewerGeometry,
        pointer_id: u64,
        x: f32,
        y: f32,
    ) -> bool {
        let Some(drag) = self.dragging.filter(|drag| drag.pointer_id == pointer_id) else {
            return false;
        };
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        self.offset = clamp_offset(
            ImageViewerOffset::new(
                drag.starting_offset.x + (x - drag.origin_x),
                drag.starting_offset.y + (y - drag.origin_y),
            ),
            clamp_zoom(self.zoom),
            geometry.stage,
            fitted_bounds(geometry.stage, self.intrinsic_size),
        );
        true
    }

    pub fn pointer_up(&mut self, pointer_id: u64) -> bool {
        if self
            .dragging
            .is_some_and(|drag| drag.pointer_id == pointer_id)
        {
            self.dragging = None;
            true
        } else {
            false
        }
    }

    pub fn wheel(&mut self, geometry: &ImageViewerGeometry, x: f32, y: f32, delta_y: f32) -> bool {
        if !geometry.stage.contains(x, y) || !delta_y.is_finite() || delta_y == 0.0 {
            return false;
        }
        let previous = clamp_zoom(self.zoom);
        self.zoom = if delta_y > 0.0 {
            previous * ZOOM_STEP
        } else {
            previous / ZOOM_STEP
        }
        .clamp(ZOOM_MIN, ZOOM_MAX);
        let factor = self.zoom / previous - 1.0;
        let cx = geometry.stage.x + geometry.stage.width * 0.5;
        let cy = geometry.stage.y + geometry.stage.height * 0.5;
        self.offset = clamp_offset(
            ImageViewerOffset::new(
                self.offset.x + (x - cx) * factor + self.offset.x * factor,
                self.offset.y + (y - cy) * factor + self.offset.y * factor,
            ),
            self.zoom,
            geometry.stage,
            fitted_bounds(geometry.stage, self.intrinsic_size),
        );
        true
    }

    fn begin_pan(&mut self, pointer_id: u64, x: f32, y: f32) {
        self.zoom = clamp_zoom(self.zoom);
        if self.zoom > ZOOM_MIN {
            self.dragging = Some(ImageViewerDrag {
                pointer_id,
                origin_x: x,
                origin_y: y,
                starting_offset: self.offset,
            });
        } else {
            self.dragging = None;
            self.offset = ImageViewerOffset::ZERO;
        }
    }
}

impl Default for ImageViewer {
    fn default() -> Self {
        Self::new(ImageViewerContent::None)
    }
}

static IMAGE_VIEWER_DRAG_OPS: nana_ui_runtime::__framework::ActiveDragOps =
    nana_ui_runtime::__framework::ActiveDragOps {
        pre_gesture: true,
        cancel_on_touch_scroll: false,
        cancel_on_escape: false,
        update: |cx, _, node, ptr, x, y, _| {
            ImageViewer::handle_pointer_move(
                cx,
                nana_ui_runtime::Entity::from_stable_id(node),
                ptr,
                x,
                y,
            )
        },
        end: |cx, _, node, ptr, _, _, _, _| {
            ImageViewer::handle_pointer_up(cx, nana_ui_runtime::Entity::from_stable_id(node), ptr)
        },
    };

static IMAGE_VIEWER_POINTER_OPS: nana_ui_runtime::__framework::hooks::PointerOps =
    nana_ui_runtime::__framework::hooks::PointerOps {
        press_early: Some(|cx, press| {
            use nana_ui_runtime::__framework::hooks::PressOutcome;
            if press.activation_click {
                return Ok(PressOutcome::Pass);
            }
            if press.button != 0 {
                return Ok(PressOutcome::Claimed);
            }
            let viewer = nana_ui_runtime::Entity::<ImageViewer>::from_stable_id(press.target);
            let taken =
                ImageViewer::handle_pointer_down(cx, viewer, press.pointer_id, press.x, press.y)?
                    .is_some();
            Ok(if taken {
                PressOutcome::Consumed
            } else {
                PressOutcome::Claimed
            })
        }),
        wheel_pre_overlay: Some(|cx, id, x, y, dy| {
            let viewer = nana_ui_runtime::Entity::<ImageViewer>::from_stable_id(id);
            ImageViewer::wheel_at(cx, viewer, x, y, dy)
        }),
        ..nana_ui_runtime::__framework::hooks::PointerOps::EMPTY
    };

/// A viewer opened over the page closes on Escape only: a press outside
/// the image is a press on the viewer.
impl OpenSurface for ImageViewer {
    fn is_open(&self) -> bool {
        self.open
    }
    fn set_open(&mut self, open: bool) {
        self.open = open;
    }
}

static IMAGE_VIEWER_OVERLAY: nana_ui_runtime::__framework::hooks::OverlayBehavior =
    nana_ui_runtime::__framework::hooks::OverlayBehavior {
        modal: Some(&nana_ui_runtime::__framework::hooks::ModalOps::bare(
            |_, _, trigger| matches!(trigger, nana_ui_core::DialogCloseTrigger::Escape),
        )),
        ..nana_ui_runtime::__framework::hooks::OverlayBehavior::opens::<ImageViewer>()
    };

impl ComponentView for ImageViewer {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::IMAGE_VIEWER.type_id);

    const BEHAVIOR: nana_ui_runtime::scene_contract::TypeBehavior<Self> =
        nana_ui_runtime::scene_contract::TypeBehavior {
            key: Some(|cx, document, _, key| match key {
                "ArrowLeft" => ImageViewer::step_focused(cx, document, false),
                "ArrowRight" => ImageViewer::step_focused(cx, document, true),
                _ => Ok(false),
            }),
            assembler: Some(ImageViewer::assemble),
            pointer_ops: Some(&IMAGE_VIEWER_POINTER_OPS),
            overlay: Some(&IMAGE_VIEWER_OVERLAY),
            park: Some(|viewer| viewer.dragging.take().is_some()),
            ..nana_ui_runtime::scene_contract::TypeBehavior::NONE
        };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    /// Content placed after the controls would cover them; a change to the
    /// children assembles again, which moves the controls back to the end.
    fn wants_child_reproject() -> bool {
        true
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "image-viewer".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let visual = ImageViewerVisual {
            intrinsic_size: self.intrinsic_size,
            name: self.name.clone(),
            metadata: self.metadata.clone(),
            zoom: self.zoom,
            offset_x: self.offset.x,
            offset_y: self.offset.y,
        };
        if world.widget_visual_as::<ImageViewerVisual>(id) != Some(&visual) {
            mutations.set_widget_visual(id, Some(visual));
        }
        let label = self.name.clone();
        let text = label.as_deref().unwrap_or_default();
        if world.text(id) != Some(text) {
            mutations.set_text(
                id,
                TextContent {
                    value: text.to_owned().into(),
                },
            );
        }
        let custom = self.content.as_custom_render();
        if world.custom_render(id) != custom.as_ref() {
            mutations.set_custom_render(id, custom);
        }
        project_common(
            id,
            world,
            mutations,
            &self.style,
            InteractionState {
                pointer_events: true,
                focusable: true,
            },
            AccessibilityState {
                role: AccessibilityRole::Dialog,
                label,
                value: self.navigation().map(|gallery| gallery.counter().into()),
                description: self.metadata.clone(),
                modal: true,
                ..AccessibilityState::default()
            },
        );
    }
}

/// The close control, in the corner of the surface that
/// [`ImageViewerGeometry::close`] names.
fn close_control(label: Arc<str>) -> IconButton {
    let mut button = IconButton::new(Icons::Close, label)
        .kind(ButtonKind::Subtle)
        .size(ControlSize::Small);
    let layout = Arc::make_mut(&mut button.style.layout);
    layout.position = PositionSpec::Absolute;
    layout.offset_top = Some(LengthSpec::Px(SURFACE_PAD_TOP + CLOSE_INSET));
    layout.offset_right = Some(LengthSpec::Px(SURFACE_PAD_RIGHT + CLOSE_INSET));
    button
}

fn step_control(icon: Icon, label: Arc<str>) -> IconButton {
    IconButton::new(icon, label)
        .kind(ButtonKind::Text)
        .size(ControlSize::Small)
}

fn navigation_bottom(caption_band: f32) -> f32 {
    SURFACE_PAD_BOTTOM + caption_band + NAVIGATION_INSET
}

/// A row as wide as the stage, over its foot, that centres the navigation.
/// It takes no pointer itself: only the controls on it do.
fn navigation_row(caption_band: f32) -> Stack {
    Stack::row(0.0).with_layout(|layout| {
        layout.position = PositionSpec::Absolute;
        layout.offset_left = Some(LengthSpec::Px(SURFACE_PAD_LEFT));
        layout.offset_right = Some(LengthSpec::Px(SURFACE_PAD_RIGHT));
        layout.offset_bottom = Some(LengthSpec::Px(navigation_bottom(caption_band)));
        layout.width = None;
        layout.justify_content = JustifySpec::Center;
    })
}

/// The surface the previous / next controls and the counter sit on, so they
/// read over any image.
fn navigation_pill() -> Stack {
    let mut pill = Stack::row(nana_ui_core::space::XS).with_layout(|layout| {
        let pad = Some(LengthSpec::Px(nana_ui_core::space::XXS));
        layout.padding_left = pad;
        layout.padding_right = pad;
        layout.padding_top = pad;
        layout.padding_bottom = pad;
        layout.border_width = Some(nana_ui_core::HAIRLINE);
    });
    use nana_ui_runtime::view::StyledComponent;
    let style = pill.node_style_mut();
    style.set_background(Some(SemanticColorRole::Surface));
    style.set_border(Some(SemanticColorRole::BorderSoft));
    style.set_foreground(Some(SemanticColorRole::Text));
    style.set_radius(Some(RadiusTier::Md));
    pill
}

/// Short-lived controller bound to one [`ImageViewer`] entity.
pub struct ImageViewerBind<'a> {
    cx: &'a mut AppContext,
    viewer: Entity<ImageViewer>,
}

impl ImageViewerBind<'_> {
    pub fn assemble(&mut self) -> Result<bool, FrameworkError> {
        ImageViewer::assemble(self.cx, self.viewer)
    }

    pub fn pointer_down(
        &mut self,
        pointer_id: u64,
        x: f32,
        y: f32,
    ) -> Result<Option<ImageViewerEvent>, FrameworkError> {
        ImageViewer::handle_pointer_down(self.cx, self.viewer, pointer_id, x, y)
    }

    pub fn pointer_move(
        &mut self,
        pointer_id: u64,
        x: f32,
        y: f32,
    ) -> Result<bool, FrameworkError> {
        ImageViewer::handle_pointer_move(self.cx, self.viewer, pointer_id, x, y)
    }

    pub fn pointer_up(&mut self, pointer_id: u64) -> Result<bool, FrameworkError> {
        ImageViewer::handle_pointer_up(self.cx, self.viewer, pointer_id)
    }

    pub fn wheel(&mut self, x: f32, y: f32, delta_y: f32) -> Result<bool, FrameworkError> {
        ImageViewer::wheel_at(self.cx, self.viewer, x, y, delta_y)
    }
}

impl ImageViewer {
    /// Binds a short-lived controller to `viewer` inside `cx`.
    pub fn bind<'a>(cx: &'a mut AppContext, viewer: Entity<ImageViewer>) -> ImageViewerBind<'a> {
        ImageViewerBind { cx, viewer }
    }

    /// Builds (or refreshes) the controls of an [`ImageViewer`]: the close
    /// button, placed where [`ImageViewerGeometry::close`] is, and — for a
    /// [`ImageViewer::gallery`] of more than one image — previous / next
    /// buttons around the image's place ("3 / 9") over the foot of the
    /// stage. They are kept after every other child, so the content never
    /// paints or hit-tests above them.
    ///
    /// Runs after each write to the viewer and when a view builds one; a
    /// viewer made with `create_component` calls it once itself. Idempotent,
    /// and writes nothing when the controls are already current. Returns
    /// whether it created them.
    pub fn assemble(
        cx: &mut AppContext,
        viewer: Entity<ImageViewer>,
    ) -> Result<bool, FrameworkError> {
        let document = cx
            .world()
            .node(viewer.stable_id())
            .ok_or(FrameworkError::MissingView(viewer.stable_id()))?
            .document;
        let snapshot = cx.read(viewer, Clone::clone)?;
        let strings = nana_ui_runtime::__framework::world_framework_strings(cx.world());
        let label = |own: &Option<Arc<str>>, framework: &Arc<str>| {
            Arc::clone(own.as_ref().unwrap_or(framework))
        };
        let close_label = label(&snapshot.close_label, &strings.image_viewer_close);
        let previous_label = label(&snapshot.previous_label, &strings.image_viewer_previous);
        let next_label = label(&snapshot.next_label, &strings.image_viewer_next);
        let mut controls = snapshot.controls;
        let created = !controls
            .close
            .is_some_and(|close| cx.world().contains(close));
        if created {
            let close =
                cx.create_detached_component(document, close_control(Arc::clone(&close_label)))?;
            let navigation =
                cx.create_detached_component(document, navigation_row(snapshot.caption_band()))?;
            let pill = cx.create_detached_component(document, navigation_pill())?;
            let previous = cx.create_detached_component(
                document,
                step_control(Icons::ArrowLeft, Arc::clone(&previous_label)),
            )?;
            let counter = cx.create_detached_component(
                document,
                Text::new("").typography(nana_ui_core::TypeRole::Meta),
            )?;
            let next = cx.create_detached_component(
                document,
                step_control(Icons::ArrowRight, Arc::clone(&next_label)),
            )?;
            cx.append_child(pill, previous)?;
            cx.append_child(pill, counter)?;
            cx.append_child(pill, next)?;
            cx.append_child(navigation, pill)?;
            cx.observe(
                close,
                viewer,
                |viewer: &mut ImageViewer, _: &Activate, vcx| {
                    viewer.dragging = None;
                    vcx.emit(ImageViewerEvent::Close);
                },
            )?;
            for (button, forward) in [(previous, false), (next, true)] {
                cx.observe(
                    button,
                    viewer,
                    move |viewer: &mut ImageViewer, _: &Activate, vcx| {
                        if let Some(event) = viewer.step(forward) {
                            vcx.emit(event);
                        }
                    },
                )?;
            }
            controls = ImageViewerControls {
                close: Some(close.stable_id()),
                navigation: Some(navigation.stable_id()),
                previous: Some(previous.stable_id()),
                counter: Some(counter.stable_id()),
                next: Some(next.stable_id()),
            };
            cx.update_component(viewer, |viewer, _| viewer.controls = controls)?;
        }
        let button = |id: Option<StableNodeId>| id.map(Entity::<IconButton>::from_stable_id);
        if let Some(close) = button(controls.close) {
            let label = Arc::clone(&close_label);
            cx.update_component(close, |close, _| close.label = label)?;
        }
        let gallery = snapshot.navigation();
        if let Some(navigation) = controls.navigation.map(Entity::<Stack>::from_stable_id) {
            let hidden = gallery.is_none();
            let bottom = Some(LengthSpec::Px(navigation_bottom(snapshot.caption_band())));
            cx.update_component(navigation, |row, _| {
                use nana_ui_runtime::view::StyledComponent;
                let layout = &row.node_style().layout;
                if layout.hidden != hidden || layout.offset_bottom != bottom {
                    let layout = Arc::make_mut(&mut row.node_style_mut().layout);
                    layout.hidden = hidden;
                    layout.offset_bottom = bottom;
                }
            })?;
        }
        let steps = [
            (
                controls.previous,
                &previous_label,
                gallery.is_some_and(ImageViewerPosition::has_previous),
            ),
            (
                controls.next,
                &next_label,
                gallery.is_some_and(ImageViewerPosition::has_next),
            ),
        ];
        for (id, label, enabled) in steps {
            if let Some(step) = button(id) {
                let label = Arc::clone(label);
                cx.update_component(step, |step, _| {
                    step.label = label;
                    step.disabled = !enabled;
                })?;
            }
        }
        if let Some(counter) = controls.counter.map(Entity::<Text>::from_stable_id) {
            let value = gallery
                .map(ImageViewerPosition::counter)
                .unwrap_or_default();
            cx.update_component(counter, |counter, _| {
                if counter.value != value {
                    counter.value = value;
                }
            })?;
        }
        // Content placed after the controls would cover them: move the
        // controls back to the end, in their order.
        let children = cx
            .world()
            .node(viewer.stable_id())
            .map(|node| node.children)
            .unwrap_or_default();
        let wanted = controls.ids().collect::<Vec<_>>();
        if !children.ends_with(&wanted) {
            for id in wanted {
                nana_ui_runtime::__framework::cx_attach_child(cx, viewer.stable_id(), id)?;
            }
        }
        Ok(created)
    }

    /// ← / → on a focused viewer, or on a control inside one: ask for the
    /// neighbouring image of its gallery. Answers whether it asked.
    pub(crate) fn step_focused(
        cx: &mut AppContext,
        document: nana_ui_runtime::DocumentId,
        forward: bool,
    ) -> Result<bool, FrameworkError> {
        let mut current = cx.world().focused(document);
        while let Some(id) = current {
            if let Some(viewer) = cx.view_entity::<ImageViewer>(id) {
                return cx.update_component(viewer, |viewer, vcx| match viewer.step(forward) {
                    Some(event) => {
                        vcx.emit(event);
                        true
                    }
                    None => false,
                });
            }
            current = cx.world().parent_id(id);
        }
        Ok(false)
    }

    pub fn handle_pointer_down(
        cx: &mut AppContext,
        viewer: nana_ui_runtime::Entity<ImageViewer>,
        pointer_id: u64,
        x: f32,
        y: f32,
    ) -> Result<Option<ImageViewerEvent>, nana_ui_runtime::FrameworkError> {
        if !x.is_finite() || !y.is_finite() {
            return Err(nana_ui_runtime::FrameworkError::InvalidInput);
        }
        if !nana_ui_runtime::__framework::world_is_mounted(cx.world(), viewer.stable_id()) {
            return Ok(None);
        }
        let Some((x, y)) = nana_ui_runtime::__framework::world_pointer_layout_position(
            cx.world(),
            viewer.stable_id(),
            x,
            y,
        ) else {
            return Ok(None);
        };
        let Some(bounds) = nana_ui_runtime::__framework::world_component_layout_box(
            cx.world(),
            viewer.stable_id(),
        ) else {
            return Ok(None);
        };
        let metrics = nana_ui_runtime::__framework::world_theme_metrics(cx.world());
        let id = viewer.stable_id();
        let (dragging, event) = cx.update_component(viewer, |viewer, vcx| {
            let event = viewer.pointer_down(&viewer.geometry(bounds, metrics), pointer_id, x, y);
            let dragging = viewer.dragging.is_some();
            if dragging {
                vcx.mutations().capture_pointer(pointer_id, id);
            }
            if let Some(event) = event {
                vcx.emit(event);
            }
            (dragging, event)
        })?;
        if dragging
            && let Some(document) = nana_ui_runtime::__framework::world_document_of(cx.world(), id)
        {
            nana_ui_runtime::__framework::cx_begin_active_drag(
                cx,
                document,
                pointer_id,
                id,
                &IMAGE_VIEWER_DRAG_OPS,
            );
        }
        Ok(event)
    }

    pub fn handle_pointer_move(
        cx: &mut AppContext,
        viewer: nana_ui_runtime::Entity<ImageViewer>,
        pointer_id: u64,
        x: f32,
        y: f32,
    ) -> Result<bool, nana_ui_runtime::FrameworkError> {
        if !x.is_finite() || !y.is_finite() {
            return Err(nana_ui_runtime::FrameworkError::InvalidInput);
        }
        let id = viewer.stable_id();
        let Some(document) = nana_ui_runtime::__framework::world_document_of(cx.world(), id) else {
            return Ok(false);
        };
        if !nana_ui_runtime::__framework::world_is_mounted(cx.world(), id) {
            return Ok(false);
        }
        if nana_ui_runtime::__framework::world_pointer_capture(cx.world(), document, pointer_id)
            != Some(id)
        {
            cx.update_component(viewer, |viewer, _| {
                viewer.pointer_up(pointer_id);
            })?;
            return Ok(false);
        }
        let Some((x, y)) =
            nana_ui_runtime::__framework::world_pointer_layout_position(cx.world(), id, x, y)
        else {
            return Ok(false);
        };
        let Some(bounds) = nana_ui_runtime::__framework::world_component_layout_box(
            cx.world(),
            viewer.stable_id(),
        ) else {
            return Ok(false);
        };
        let metrics = nana_ui_runtime::__framework::world_theme_metrics(cx.world());
        cx.update_component(viewer, |viewer, _| {
            viewer.pointer_move(&viewer.geometry(bounds, metrics), pointer_id, x, y)
        })
    }

    pub fn handle_pointer_up(
        cx: &mut AppContext,
        viewer: nana_ui_runtime::Entity<ImageViewer>,
        pointer_id: u64,
    ) -> Result<bool, nana_ui_runtime::FrameworkError> {
        let id = viewer.stable_id();
        if let Some(document) = nana_ui_runtime::__framework::world_document_of(cx.world(), id) {
            nana_ui_runtime::__framework::cx_clear_active_drag(cx, document, pointer_id, id);
        }
        cx.update_component(viewer, |viewer, vcx| {
            let ended = viewer.pointer_up(pointer_id);
            if ended {
                vcx.mutations().release_pointer(pointer_id, id);
            }
            ended
        })
    }

    pub fn wheel_at(
        cx: &mut AppContext,
        viewer: nana_ui_runtime::Entity<ImageViewer>,
        x: f32,
        y: f32,
        delta_y: f32,
    ) -> Result<bool, nana_ui_runtime::FrameworkError> {
        if !x.is_finite() || !y.is_finite() || !delta_y.is_finite() {
            return Err(nana_ui_runtime::FrameworkError::InvalidInput);
        }
        if !nana_ui_runtime::__framework::world_is_mounted(cx.world(), viewer.stable_id()) {
            return Ok(false);
        }
        let Some((x, y)) = nana_ui_runtime::__framework::world_pointer_layout_position(
            cx.world(),
            viewer.stable_id(),
            x,
            y,
        ) else {
            return Ok(false);
        };
        let Some(bounds) = nana_ui_runtime::__framework::world_component_layout_box(
            cx.world(),
            viewer.stable_id(),
        ) else {
            return Ok(false);
        };
        let metrics = nana_ui_runtime::__framework::world_theme_metrics(cx.world());
        cx.update_component(viewer, |viewer, _| {
            viewer.wheel(&viewer.geometry(bounds, metrics), x, y, delta_y)
        })
    }
}

fn overlay_style() -> NodeStyle {
    let mut style = modal_root_style();
    let layout = Arc::make_mut(&mut style.layout);
    layout.overflow_x = OverflowSpec::Hidden;
    layout.overflow_y = OverflowSpec::Hidden;
    style.set_background(Some(SemanticColorRole::Background));
    style
}

fn inset(bounds: LayoutBox, left: f32, top: f32, right: f32, bottom: f32) -> LayoutBox {
    LayoutBox {
        x: bounds.x + left,
        y: bounds.y + top,
        width: (bounds.width - left - right).max(0.0),
        height: (bounds.height - top - bottom).max(0.0),
    }
}

fn close_box(surface: LayoutBox, metrics: ThemeMetrics) -> LayoutBox {
    let size = ImageViewer::close_size(metrics);
    LayoutBox {
        x: surface.x + surface.width - CLOSE_INSET - size,
        y: surface.y + CLOSE_INSET,
        width: size,
        height: size,
    }
}

fn caption_boxes(
    surface: LayoutBox,
    has_name: bool,
    has_metadata: bool,
    metadata_height: f32,
) -> (Option<LayoutBox>, Option<LayoutBox>) {
    if !has_name && !has_metadata {
        return (None, None);
    }
    let y = surface.y + surface.height - metadata_height;
    let row = LayoutBox {
        x: surface.x,
        y,
        width: surface.width,
        height: metadata_height.max(0.0),
    };
    if has_name && has_metadata {
        let gap = METADATA_GAP;
        let half = ((surface.width - gap) / 2.0).max(0.0);
        (
            Some(LayoutBox {
                x: surface.x,
                y,
                width: half,
                height: row.height,
            }),
            Some(LayoutBox {
                x: surface.x + half + gap,
                y,
                width: half,
                height: row.height,
            }),
        )
    } else if has_name {
        (Some(row), None)
    } else {
        (None, Some(row))
    }
}

fn clamp_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() {
        zoom.clamp(ZOOM_MIN, ZOOM_MAX)
    } else {
        ZOOM_MIN
    }
}

/// The picture at its natural size, or scaled down to fit the stage: the
/// replaced content fit `scale-down` (Issue #202).
fn fitted_bounds(stage: LayoutBox, size: Option<(u32, u32)>) -> LayoutBox {
    let Some((width, height)) = size.filter(|(width, height)| *width > 0 && *height > 0) else {
        return stage;
    };
    let (width, height) = nana_ui_core::ContentFit::ScaleDown.fitted_size(
        stage.width,
        stage.height,
        width as f32,
        height as f32,
    );
    LayoutBox {
        x: stage.x + (stage.width - width) * 0.5,
        y: stage.y + (stage.height - height) * 0.5,
        width,
        height,
    }
}

fn clamp_offset(
    offset: ImageViewerOffset,
    zoom: f32,
    stage: LayoutBox,
    fitted: LayoutBox,
) -> ImageViewerOffset {
    if zoom <= 1.0 {
        return ImageViewerOffset::ZERO;
    }
    ImageViewerOffset::new(
        clamp_axis(offset.x, fitted.width * zoom, stage.width),
        clamp_axis(offset.y, fitted.height * zoom, stage.height),
    )
}

fn clamp_axis(value: f32, rendered: f32, viewport: f32) -> f32 {
    let required_coverage = viewport * COVERAGE;
    if rendered < required_coverage {
        return 0.0;
    }
    let max = ((viewport + rendered) / 2.0 - required_coverage).max(0.0);
    if value.is_finite() {
        value.clamp(-max, max)
    } else {
        0.0
    }
}

fn transform_about(
    bounds: LayoutBox,
    stage: LayoutBox,
    zoom: f32,
    offset: ImageViewerOffset,
) -> LayoutBox {
    let cx = stage.x + stage.width * 0.5;
    let cy = stage.y + stage.height * 0.5;
    LayoutBox {
        x: zoom * (bounds.x - cx) + cx + offset.x,
        y: zoom * (bounds.y - cy) + cy + offset.y,
        width: (bounds.width * zoom).max(0.0),
        height: (bounds.height * zoom).max(0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_runtime::{AppContext, DocumentId, OverlayHost};
    use std::sync::{Arc, Mutex};

    fn bounds() -> LayoutBox {
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 300.0,
        }
    }

    fn stage_point(geometry: &ImageViewerGeometry, nx: f32, ny: f32) -> (f32, f32) {
        (
            geometry.stage.x + geometry.stage.width * nx,
            geometry.stage.y + geometry.stage.height * ny,
        )
    }

    #[test]
    fn wheel_zoom_around_a_point_changes_zoom_and_offset() {
        let mut viewer = ImageViewer::new(ImageViewerContent::None);
        let geometry = viewer.geometry(bounds(), nana_ui_core::UI_METRICS);
        let (x, y) = stage_point(&geometry, 0.75, 0.5);
        assert!(viewer.wheel(&geometry, x, y, 1.0));
        assert!((viewer.zoom - ZOOM_STEP).abs() < 1e-6);
        let factor = ZOOM_STEP / ZOOM_MIN - 1.0;
        let cx = geometry.stage.x + geometry.stage.width * 0.5;
        assert!((viewer.offset.x - (x - cx) * factor).abs() < 1e-5);
        assert!(viewer.offset.y.abs() < 1e-5);
        assert!(
            viewer
                .geometry(bounds(), nana_ui_core::UI_METRICS)
                .content
                .width
                > geometry.stage.width
        );
    }

    #[test]
    fn pan_updates_offset() {
        let mut viewer = ImageViewer::new(ImageViewerContent::None);
        viewer.zoom = 2.0;
        let geometry = viewer.geometry(bounds(), nana_ui_core::UI_METRICS);
        let (x, y) = stage_point(&geometry, 0.5, 0.5);
        assert_eq!(
            viewer.pointer_down(&geometry, 1, x, y),
            Some(ImageViewerEvent::Interaction)
        );
        assert!(viewer.pointer_move(&geometry, 1, x + 20.0, y - 16.0));
        assert!((viewer.offset.x - 20.0).abs() < 1e-5);
        assert!((viewer.offset.y + 16.0).abs() < 1e-5);
        assert!(viewer.pointer_up(1));
        assert!(viewer.dragging.is_none());
    }

    #[test]
    fn close_and_outside_are_distinct_events() {
        let mut viewer = ImageViewer::new(ImageViewerContent::None)
            .name("preview")
            .metadata("1600 × 900");
        let geometry = viewer.geometry(bounds(), nana_ui_core::UI_METRICS);
        let close = (
            geometry.close.x + geometry.close.width * 0.5,
            geometry.close.y + geometry.close.height * 0.5,
        );
        let (stage_x, stage_y) = stage_point(&geometry, 0.4, 0.4);
        assert_eq!(
            viewer.pointer_down(&geometry, 1, close.0, close.1),
            Some(ImageViewerEvent::Close)
        );
        assert_eq!(
            viewer.pointer_down(&geometry, 2, 8.0, 8.0),
            Some(ImageViewerEvent::Outside)
        );
        assert_eq!(
            viewer.pointer_down(&geometry, 3, stage_x, stage_y),
            Some(ImageViewerEvent::Interaction)
        );
        assert_ne!(ImageViewerEvent::Close, ImageViewerEvent::Outside);
    }

    #[test]
    fn zoom_clamps_to_min_max() {
        let mut viewer = ImageViewer::new(ImageViewerContent::None);
        let geometry = viewer.geometry(bounds(), nana_ui_core::UI_METRICS);
        let (x, y) = stage_point(&geometry, 0.2, 0.3);
        for _ in 0..64 {
            viewer.wheel(&geometry, x, y, 1.0);
        }
        assert_eq!(viewer.zoom, ZOOM_MAX);
        for _ in 0..64 {
            viewer.wheel(&geometry, x, y, -1.0);
        }
        assert_eq!(viewer.zoom, ZOOM_MIN);
        assert_eq!(viewer.offset, ImageViewerOffset::ZERO);
        viewer.zoom = 99.0;
        viewer.wheel(&geometry, x, y, 1.0);
        assert_eq!(viewer.zoom, ZOOM_MAX);
    }

    #[test]
    fn pan_clamp_keeps_required_content_coverage_visible() {
        let stage = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 80.0,
        };
        assert_eq!(
            clamp_offset(ImageViewerOffset::new(500.0, -500.0), 2.0, stage, stage),
            ImageViewerOffset::new(75.0, -60.0)
        );
        assert_eq!(
            clamp_offset(ImageViewerOffset::new(20.0, 20.0), 1.0, stage, stage),
            ImageViewerOffset::ZERO
        );
    }

    #[test]
    fn zoom_pan_transform_is_applied_to_content_bounds() {
        let mut viewer = ImageViewer::new(ImageViewerContent::None);
        viewer.zoom = 2.0;
        viewer.offset = ImageViewerOffset::new(10.0, -4.0);
        let stage = viewer.geometry(bounds(), nana_ui_core::UI_METRICS).stage;
        let content = viewer.transformed_bounds(stage, stage);
        assert!((content.width - stage.width * 2.0).abs() < 1e-5);
        assert!((content.height - stage.height * 2.0).abs() < 1e-5);
        assert!((content.x - (stage.x - stage.width * 0.5 + 10.0)).abs() < 1e-5);
        assert!((content.y - (stage.y - stage.height * 0.5 - 4.0)).abs() < 1e-5);
        let matrix = viewer.content_transform();
        assert_eq!(matrix.a, 2.0);
        assert_eq!(matrix.d, 2.0);
        assert_eq!(matrix.e, 10.0);
        assert_eq!(matrix.f, -4.0);
    }

    #[test]
    fn host_texture_projects_custom_render_identity() {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let viewer = context
            .create_component(
                document,
                ImageViewer::new(ImageViewerContent::host_texture("preview-slot"))
                    .name("NanaUI 渲染预览"),
            )
            .unwrap();
        let custom = context
            .world()
            .custom_render(viewer.stable_id())
            .cloned()
            .unwrap();
        let host = custom.as_host_texture().expect("host texture node");
        assert_eq!(host.slot.as_ref(), "preview-slot");
        let accessibility = context.world().accessibility(viewer.stable_id()).unwrap();
        assert_eq!(accessibility.role, AccessibilityRole::Dialog);
        assert!(accessibility.modal);
        assert_eq!(accessibility.label.as_deref(), Some("NanaUI 渲染预览"));
        assert!(matches!(
            context.world().node(viewer.stable_id()).unwrap().kind,
            NodeKind::Element { tag } if tag == "image-viewer"
        ));
        assert!(matches!(
            context.world().widget_visual_as::<ImageViewerVisual>(viewer.stable_id()),
            Some(ImageViewerVisual {
                intrinsic_size: None,
                name,
                metadata,
                zoom,
                offset_x,
                offset_y,
            }) if name.as_deref() == Some("NanaUI 渲染预览")
                && metadata.is_none()
                && *zoom == ZOOM_MIN
                && *offset_x == 0.0
                && *offset_y == 0.0
        ));

        let child = context
            .create_detached_component(document, nana_ui_runtime::Button::new("decoded"))
            .unwrap();
        let slotted = context
            .create_component(
                document,
                ImageViewer::new(ImageViewerContent::child(child.stable_id())),
            )
            .unwrap();
        assert!(context.world().custom_render(slotted.stable_id()).is_none());
        assert!(
            context
                .world()
                .widget_visual_as::<ImageViewerVisual>(slotted.stable_id())
                .is_some()
        );
    }

    fn close_control(
        context: &AppContext,
        viewer: nana_ui_runtime::Entity<ImageViewer>,
    ) -> StableNodeId {
        context
            .read(viewer, |viewer| viewer.controls.close)
            .unwrap()
            .expect("the viewer assembles its close control")
    }

    #[test]
    fn an_installed_compact_height_reaches_the_close_control() {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let viewer = context
            .create_component(document, ImageViewer::new(ImageViewerContent::None))
            .unwrap();
        ImageViewer::assemble(&mut context, viewer).unwrap();
        let close = close_control(&context, viewer);
        let viewport = nana_ui_runtime::LayoutViewport::new(400.0, 300.0);
        let close_box = |context: &mut AppContext| {
            context.layout_document(document, viewport).unwrap();
            let bounds = nana_ui_runtime::__framework::world_canonical_layout_box(
                context.world(),
                viewer.stable_id(),
            )
            .unwrap();
            let expected = context
                .read(viewer, |view| {
                    view.geometry(bounds, context.world().theme_metrics()).close
                })
                .unwrap();
            (
                nana_ui_runtime::__framework::world_canonical_layout_box(context.world(), close)
                    .unwrap(),
                expected,
            )
        };
        let default = nana_ui_core::UI_METRICS.compact_control_height;
        let (actual, expected) = close_box(&mut context);
        assert_eq!(actual, expected);
        assert_eq!((actual.width, actual.height), (default, default));
        let mut metrics = nana_ui_core::UI_METRICS;
        metrics.compact_control_height = 36.0;
        assert!(
            context
                .set_style_tokens(
                    nana_ui_core::ThemeAppearance::Dark,
                    metrics,
                    nana_ui_core::SemanticPalette::dark(),
                    nana_ui_core::SemanticPalette::dark().surface,
                )
                .unwrap()
        );
        let (actual, expected) = close_box(&mut context);
        assert_eq!(actual, expected);
        assert_eq!((actual.width, actual.height), (36.0, 36.0));
    }

    /// A child that covers the whole viewer is under its close control: the
    /// control is hit, named, and closes the viewer.
    #[test]
    fn child_content_never_covers_the_close_control() {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        // A hittable child as large as the viewer: an image the application
        // lets the user press.
        let mut picture = nana_ui_runtime::Button::new("picture");
        {
            let layout = Arc::make_mut(&mut picture.style.layout);
            layout.position = PositionSpec::Absolute;
            layout.offset_left = Some(LengthSpec::Px(0.0));
            layout.offset_top = Some(LengthSpec::Px(0.0));
            layout.width = Some(LengthSpec::Percent(100.0));
            layout.height = Some(LengthSpec::Percent(100.0));
        }
        let cover = context
            .create_detached_component(document, picture)
            .unwrap();
        let viewer = context
            .create_component(
                document,
                ImageViewer::new(ImageViewerContent::child(cover.stable_id())),
            )
            .unwrap();
        ImageViewer::assemble(&mut context, viewer).unwrap();
        // Content that arrives after the viewer assembled its controls.
        context.append_child(viewer, cover).unwrap();
        let close = close_control(&context, viewer);
        let navigation = context
            .read(viewer, |viewer| viewer.controls.navigation)
            .unwrap()
            .unwrap();
        assert_eq!(
            context.world().node(viewer.stable_id()).unwrap().children,
            [cover.stable_id(), navigation, close]
        );
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(400.0, 300.0))
            .unwrap();
        context.rebuild_hit_test(document);
        let control =
            nana_ui_runtime::__framework::world_canonical_layout_box(context.world(), close)
                .unwrap();
        let (x, y) = (
            control.x + control.width / 2.0,
            control.y + control.height / 2.0,
        );
        assert_eq!(context.world().hit_test(document, x, y), Some(close));
        assert_eq!(
            context
                .world()
                .accessibility(close)
                .unwrap()
                .label
                .as_deref(),
            Some("关闭")
        );
        let events = Arc::new(Mutex::new(Vec::new()));
        let observed = Arc::clone(&events);
        context
            .on(viewer, move |_viewer, event: &ImageViewerEvent, _cx| {
                observed.lock().unwrap().push(*event);
            })
            .unwrap();
        assert!(context.activate_node(close).unwrap());
        assert_eq!(*events.lock().unwrap(), [ImageViewerEvent::Close]);
    }

    /// A gallery of more than one image shows previous / next controls and
    /// the image's place; each control asks for its neighbour and is off at
    /// the end it points past.
    #[test]
    fn a_gallery_shows_named_previous_and_next_controls_and_the_place() {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let viewer = context
            .create_component(document, ImageViewer::new(ImageViewerContent::None))
            .unwrap();
        ImageViewer::assemble(&mut context, viewer).unwrap();
        let controls = context.read(viewer, |viewer| viewer.controls).unwrap();
        let (navigation, previous, counter, next) = (
            controls.navigation.unwrap(),
            controls.previous.unwrap(),
            controls.counter.unwrap(),
            controls.next.unwrap(),
        );
        let hidden = |context: &AppContext| {
            context
                .world()
                .node_style(navigation)
                .unwrap()
                .layout
                .hidden
        };
        // No gallery, then a gallery of one: nowhere to go.
        assert!(hidden(&context));
        context
            .update_component(viewer, |viewer, _| {
                viewer.gallery = Some(ImageViewerPosition::new(0, 1))
            })
            .unwrap();
        assert!(hidden(&context));

        context
            .update_component(viewer, |viewer, _| {
                viewer.gallery = Some(ImageViewerPosition::new(2, 9))
            })
            .unwrap();
        assert!(!hidden(&context));
        assert_eq!(context.world().text(counter), Some("3 / 9"));
        let accessibility = |id| context.world().accessibility(id).unwrap().into_owned();
        assert_eq!(accessibility(previous).label.as_deref(), Some("上一张"));
        assert_eq!(accessibility(next).label.as_deref(), Some("下一张"));
        assert_eq!(
            accessibility(viewer.stable_id()).value.as_deref(),
            Some("3 / 9")
        );
        // The controls stay after the content, over it.
        assert_eq!(
            context.world().node(viewer.stable_id()).unwrap().children,
            [navigation, controls.close.unwrap()]
        );

        let events = Arc::new(Mutex::new(Vec::new()));
        let observed = Arc::clone(&events);
        context
            .on(viewer, move |_viewer, event: &ImageViewerEvent, _cx| {
                observed.lock().unwrap().push(*event);
            })
            .unwrap();
        assert!(context.activate_node(previous).unwrap());
        assert!(context.activate_node(next).unwrap());
        assert_eq!(
            *events.lock().unwrap(),
            [ImageViewerEvent::Previous, ImageViewerEvent::Next]
        );

        let disabled =
            |context: &AppContext, id| context.world().accessibility(id).unwrap().disabled;
        context
            .update_component(viewer, |viewer, _| {
                viewer.gallery = Some(ImageViewerPosition::new(0, 9))
            })
            .unwrap();
        assert!(disabled(&context, previous) && !disabled(&context, next));
        context
            .update_component(viewer, |viewer, _| {
                viewer.gallery = Some(ImageViewerPosition::new(8, 9))
            })
            .unwrap();
        assert!(!disabled(&context, previous) && disabled(&context, next));
        assert_eq!(context.world().text(counter), Some("9 / 9"));

        // Over the foot of the stage, above the caption row.
        context
            .update_component(viewer, |viewer, _| viewer.name = Some("图".into()))
            .unwrap();
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(400.0, 300.0))
            .unwrap();
        let bounds = context
            .world()
            .canonical_layout_box(viewer.stable_id())
            .unwrap();
        let stage = context
            .read(viewer, |view| {
                view.geometry(bounds, context.world().theme_metrics()).stage
            })
            .unwrap();
        let row = context.world().canonical_layout_box(navigation).unwrap();
        assert!(row.y + row.height <= stage.y + stage.height);
        assert!(row.y >= stage.y);
    }

    /// The backdrop is the theme's media scrim, dark in the light theme
    /// as in the dark one.
    #[test]
    fn the_backdrop_is_a_dark_scrim_in_both_themes() {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let viewer = context
            .create_component(document, ImageViewer::new(ImageViewerContent::None))
            .unwrap();
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(400.0, 300.0))
            .unwrap();
        for (mode, palette) in [
            (
                nana_ui_core::ThemeAppearance::Light,
                nana_ui_core::SemanticPalette::light(),
            ),
            (
                nana_ui_core::ThemeAppearance::Dark,
                nana_ui_core::SemanticPalette::dark(),
            ),
        ] {
            context
                .set_style_tokens(mode, nana_ui_core::UI_METRICS, palette, palette.surface)
                .unwrap();
            let scrim_color = ImageViewer::layout(context.world(), viewer.stable_id())
                .expect("image viewer layout")
                .scrim_color;
            assert_eq!(
                scrim_color,
                nana_ui_core::EffectTokens::for_appearance(mode)
                    .media_scrim
                    .as_rgba_array()
            );
            let [r, g, b, a] = scrim_color;
            assert!(
                r.max(g).max(b) < 0.2 && a > 0.8,
                "{mode:?}: {scrim_color:?}"
            );
        }
    }

    #[test]
    fn overlay_host_can_activate_the_viewer() {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let host = context
            .create_component(document, OverlayHost::new())
            .unwrap();
        let viewer = context
            .create_component(
                document,
                ImageViewer::new(ImageViewerContent::None).name("preview"),
            )
            .unwrap();
        context.append_child(host, viewer).unwrap();
        assert!(context.activate_overlay(host, viewer).unwrap());
        assert_eq!(
            context
                .world()
                .overlay_host(host.stable_id())
                .unwrap()
                .active,
            Some(viewer.stable_id())
        );
    }

    #[test]
    fn app_context_emits_close_and_outside() {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let viewer = context
            .create_component(document, ImageViewer::new(ImageViewerContent::None))
            .unwrap();
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(400.0, 300.0))
            .unwrap();
        context.rebuild_hit_test(document);
        let events = Arc::new(Mutex::new(Vec::new()));
        let observed = Arc::clone(&events);
        context
            .on(viewer, move |_viewer, event: &ImageViewerEvent, _cx| {
                observed.lock().unwrap().push(*event);
            })
            .unwrap();
        let geometry = context
            .read(viewer, |view| {
                view.geometry(
                    context
                        .world()
                        .canonical_layout_box(viewer.stable_id())
                        .unwrap(),
                    context.world().theme_metrics(),
                )
            })
            .unwrap();
        let close = context
            .world()
            .layout_pointer_position(
                viewer.stable_id(),
                geometry.close.x + 2.0,
                geometry.close.y + 2.0,
            )
            .unwrap();
        assert_eq!(
            ImageViewer::handle_pointer_down(&mut context, viewer, 1, close.0, close.1).unwrap(),
            Some(ImageViewerEvent::Close)
        );
        assert_eq!(
            ImageViewer::handle_pointer_down(&mut context, viewer, 2, 4.0, 4.0).unwrap(),
            Some(ImageViewerEvent::Outside)
        );
        assert_eq!(
            *events.lock().unwrap(),
            [ImageViewerEvent::Close, ImageViewerEvent::Outside]
        );
    }
    #[test]
    fn intrinsic_images_keep_small_size_and_contain_large_aspect_ratios() {
        let small = ImageViewer::default()
            .intrinsic_size(72, 40)
            .geometry(bounds(), nana_ui_core::UI_METRICS);
        assert_eq!((small.content.width, small.content.height), (72.0, 40.0));
        assert!((small.content.x + 36.0 - small.stage.x - small.stage.width * 0.5).abs() < 0.001);
        assert!((small.content.y + 20.0 - small.stage.y - small.stage.height * 0.5).abs() < 0.001);
        for (width, height) in [(4000, 1000), (1000, 4000)] {
            let geometry = ImageViewer::default()
                .intrinsic_size(width, height)
                .geometry(bounds(), nana_ui_core::UI_METRICS);
            assert!(geometry.content.width <= geometry.stage.width + 0.001);
            assert!(geometry.content.height <= geometry.stage.height + 0.001);
            assert!(
                (geometry.content.width / geometry.content.height - width as f32 / height as f32)
                    .abs()
                    < 0.001
            );
            assert!(
                (geometry.content.width - geometry.stage.width).abs() < 0.001
                    || (geometry.content.height - geometry.stage.height).abs() < 0.001
            );
        }
    }

    #[test]
    fn intrinsic_image_zoom_and_pan_use_fitted_dimensions() {
        let mut viewer = ImageViewer::default().intrinsic_size(72, 40);
        viewer.zoom = 2.0;
        viewer.offset = ImageViewerOffset::new(1000.0, -1000.0);
        let geometry = viewer.geometry(bounds(), nana_ui_core::UI_METRICS);
        assert_eq!(
            (geometry.content.width, geometry.content.height),
            (144.0, 80.0)
        );
        assert!(
            (geometry.content.x + 72.0 - geometry.stage.x - geometry.stage.width * 0.5).abs()
                < 0.001
        );
        let (x, y) = stage_point(&geometry, 0.5, 0.5);
        viewer.pointer_down(&geometry, 4, x, y);
        viewer.pointer_move(&geometry, 4, x + 1000.0, y - 1000.0);
        assert_eq!(viewer.offset, ImageViewerOffset::ZERO);
        viewer.intrinsic_size = Some((4000, 1000));
        let large = viewer.geometry(bounds(), nana_ui_core::UI_METRICS);
        viewer.pointer_down(&large, 5, x, y);
        viewer.pointer_move(&large, 5, x + 10000.0, y + 10000.0);
        let moved = viewer.geometry(bounds(), nana_ui_core::UI_METRICS);
        assert!(viewer.offset.x > 0.0);
        assert!(moved.content.x <= moved.stage.x + moved.stage.width * (1.0 - COVERAGE) + 0.001);
        viewer.zoom = 1.0;
        let reset = viewer.geometry(bounds(), nana_ui_core::UI_METRICS);
        assert!(
            (reset.content.x + reset.content.width * 0.5 - reset.stage.x - reset.stage.width * 0.5)
                .abs()
                < 0.001
        );
    }
}
