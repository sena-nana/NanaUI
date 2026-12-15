//! Generic interactive host-texture surface.
//!
//! [`HostSurface`] wraps a [`GpuTextureView`] (sampling `"nana.host-texture"`
//! inside the single retained `UiWorld` -> `UiScene` tree) and routes pointer,
//! wheel, keyboard, and text/IME input as typed [`HostSurfaceEvent`]s.
//!
//! Designed for any host-rendered interactive frame producer: 3D viewports,
//! headless `WebSurface` frames, remote desktop/VNC streams, video/canvas
//! editors, and emulators. The host continues to own its device, queue,
//! textures, and producer state; NanaUI owns layout, clipping, hit-testing,
//! focus, and canonical input routing.

use std::sync::Arc;

use nana_ui_core::{ContentFit, ImageSampling, LogicalPoint, LogicalRect};
use nana_ui_input::{
    CompositionInput, InputDisposition, InputModifiers, KeyInput, KeyState, LogicalKey,
};

use crate::view::{El, FieldWrite, IntoProp, StyledComponent, widget};
use crate::view_components::project_common;
use crate::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentView, CustomRenderNode, DocumentId,
    Entity, FrameworkError, GPU_TEXTURE_VIEW_RENDERER, GpuTextureView, InteractionState, LayoutBox,
    MutationQueue, NodeKind, NodePointer, NodePointerHooks, NodeStyle, NodeWheel, StableNodeId,
    TextureSlotName, UiWorld, ViewContext,
};

/// Pointer button carried by [`HostSurfaceEvent`], matching DOM
/// `PointerEvent.button` numbering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PointerButton {
    Primary,
    Middle,
    Secondary,
    Back,
    Forward,
    Other(i16),
}

impl PointerButton {
    /// Converts a DOM `PointerEvent.button` code into a [`PointerButton`].
    pub const fn from_code(button: i16) -> Self {
        match button {
            0 => Self::Primary,
            1 => Self::Middle,
            2 => Self::Secondary,
            3 => Self::Back,
            4 => Self::Forward,
            other => Self::Other(other),
        }
    }

    /// Returns the DOM `PointerEvent.button` code for this button.
    pub const fn code(self) -> i16 {
        match self {
            Self::Primary => 0,
            Self::Middle => 1,
            Self::Secondary => 2,
            Self::Back => 3,
            Self::Forward => 4,
            Self::Other(code) => code,
        }
    }
}

/// Typed input events dispatched by an interactive [`HostSurface`] through
/// NanaUI's canonical input router.
#[derive(Debug, Clone, PartialEq)]
pub enum HostSurfaceEvent {
    PointerDown {
        uv: Option<[f32; 2]>,
        local: LogicalPoint,
        bounds: LogicalRect,
        button: PointerButton,
        modifiers: InputModifiers,
        click_count: u8,
    },
    PointerUp {
        uv: Option<[f32; 2]>,
        local: LogicalPoint,
        bounds: LogicalRect,
        button: PointerButton,
        modifiers: InputModifiers,
    },
    PointerMove {
        uv: Option<[f32; 2]>,
        local: LogicalPoint,
        bounds: LogicalRect,
        modifiers: InputModifiers,
    },
    PointerLeave,
    Wheel {
        uv: Option<[f32; 2]>,
        local: LogicalPoint,
        bounds: LogicalRect,
        delta_x: f32,
        delta_y: f32,
        modifiers: InputModifiers,
    },
    KeyDown {
        key: LogicalKey,
        modifiers: InputModifiers,
        repeat: bool,
    },
    KeyUp {
        key: LogicalKey,
        modifiers: InputModifiers,
    },
    TextInput {
        text: String,
    },
    CompositionUpdate {
        preedit: String,
        cursor: Option<(usize, usize)>,
    },
    CompositionEnd,
}

#[derive(Clone)]
struct TextureSizeProvider(Arc<dyn Fn() -> Option<[u32; 2]> + Send + Sync>);

impl PartialEq for TextureSizeProvider {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for TextureSizeProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TextureSizeProvider(..)")
    }
}

/// Interactive host-owned texture surface in the retained UI tree.
///
/// Renders its slot through [`GpuTextureView`] (`"nana.host-texture"`) so it
/// participates in layout, clipping, hit-testing, focus, and document order
/// while dispatching typed [`HostSurfaceEvent`]s.
#[derive(Debug, Clone, PartialEq)]
pub struct HostSurface {
    pub texture: GpuTextureView,
    /// Whether pointer, wheel, and keyboard routing is enabled.
    pub interactive: bool,
    /// Whether keyboard focus is enabled when [`Self::interactive`] is true.
    pub focusable: bool,
    /// Disables all interaction and projects disabled accessibility state.
    pub disabled: bool,
    /// Consume wheel events over the surface so ancestor `ScrollView`s do not
    /// scroll simultaneously.
    pub capture_wheel: bool,
    /// Accept committed keyboard text and OS IME composition while focused.
    pub accepts_text_input: bool,
    /// Optional pixel size of the bound host texture slot used to compute
    /// normalized `[0, 1]^2` UV via [`GpuTextureView::texture_uv_at`].
    pub texture_size: Option<[u32; 2]>,
    texture_size_provider: Option<TextureSizeProvider>,
}

impl HostSurface {
    /// Creates an interactive, focusable host surface bound to `resource`.
    pub fn new(resource: impl Into<TextureSlotName>) -> Self {
        Self::from_texture(GpuTextureView::new(resource).interactive(true))
    }

    /// Wraps an existing [`GpuTextureView`] as an interactive host surface.
    pub fn from_texture(mut texture: GpuTextureView) -> Self {
        texture.pointer_events = true;
        texture.focusable = true;
        Self {
            texture,
            interactive: true,
            focusable: true,
            disabled: false,
            capture_wheel: true,
            accepts_text_input: true,
            texture_size: None,
            texture_size_provider: None,
        }
    }

    pub fn resource(mut self, resource: impl Into<TextureSlotName>) -> Self {
        self.texture.resource = resource.into();
        self
    }

    pub const fn fit(mut self, fit: ContentFit) -> Self {
        self.texture.fit = fit;
        self
    }

    pub const fn contain(self) -> Self {
        self.fit(ContentFit::Contain)
    }

    pub fn zoom(mut self, zoom: f32) -> Self {
        self.texture = self.texture.zoom(zoom);
        self
    }

    pub const fn sampling(mut self, sampling: ImageSampling) -> Self {
        self.texture.sampling = sampling;
        self
    }

    pub const fn checkerboard(mut self, checkerboard: bool) -> Self {
        self.texture.checkerboard = checkerboard;
        self
    }

    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.texture = self.texture.with_opacity(opacity);
        self
    }

    pub fn with_corner_radius(mut self, radius: f32) -> Self {
        self.texture = self.texture.with_corner_radius(radius);
        self
    }

    pub fn with_corner_radii(mut self, radii: [f32; 4]) -> Self {
        self.texture = self.texture.with_corner_radii(radii);
        self
    }

    pub fn label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.texture = self.texture.label(label);
        self
    }

    pub fn description(mut self, description: impl Into<Arc<str>>) -> Self {
        self.texture = self.texture.description(description);
        self
    }

    pub const fn accessibility_role(mut self, role: AccessibilityRole) -> Self {
        self.texture.accessibility_role = role;
        self
    }

    pub fn media_time(mut self, mapping: Option<crate::MediaTimeMapping>) -> Self {
        self.texture.media_time = mapping;
        self
    }

    pub const fn interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }

    pub const fn focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }

    pub const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub const fn capture_wheel(mut self, capture_wheel: bool) -> Self {
        self.capture_wheel = capture_wheel;
        self
    }

    pub const fn accepts_text_input(mut self, accepts: bool) -> Self {
        self.accepts_text_input = accepts;
        self
    }

    pub const fn texture_size(mut self, size: Option<[u32; 2]>) -> Self {
        self.texture_size = size;
        self
    }

    /// Registers a live texture-size resolver queried at event dispatch time
    /// (for example reading `HostTextureRegistry::painted_extent` without a
    /// reactive signal). Falls back to [`Self::texture_size`] when it returns
    /// `None`.
    pub fn texture_size_fn(
        mut self,
        provider: impl Fn() -> Option<[u32; 2]> + Send + Sync + 'static,
    ) -> Self {
        self.texture_size_provider = Some(TextureSizeProvider(Arc::new(provider)));
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.texture.style = style;
        self
    }

    /// Whether pointer and wheel interaction is active on this surface.
    pub const fn is_interactive(&self) -> bool {
        self.interactive && !self.disabled
    }

    /// Whether keyboard focus is active on this surface.
    pub const fn is_focusable(&self) -> bool {
        self.interactive && self.focusable && !self.disabled
    }

    /// Returns the live texture pixel size for UV mapping, preferring
    /// [`Self::texture_size_fn`] over [`Self::texture_size`].
    pub fn resolved_texture_size(&self) -> Option<[u32; 2]> {
        self.texture_size_provider
            .as_ref()
            .and_then(|provider| (provider.0)())
            .or(self.texture_size)
    }

    /// Maps a surface-local logical point (relative to `bounds`'s top-left)
    /// into normalized `[0, 1]^2` texture UV using [`GpuTextureView::texture_uv_at`].
    ///
    /// Returns `None` on letterbox bars, out-of-bounds coordinates, zero or
    /// non-finite dimensions, or aspect-preserving fits whose texture size is
    /// not yet known.
    pub fn texture_uv_at(&self, bounds: LogicalRect, local: LogicalPoint) -> Option<[f32; 2]> {
        let local_bounds = LogicalRect::new(0.0, 0.0, bounds.width, bounds.height);
        let size = match self.resolved_texture_size() {
            Some(size) => size,
            None if self.texture.fit == ContentFit::Fill => [1, 1],
            None => return None,
        };
        self.texture.texture_uv_at(local_bounds, size, local)
    }

    pub fn custom_render(&self) -> Option<CustomRenderNode> {
        self.texture.custom_render()
    }

    fn effective_style(&self) -> NodeStyle {
        let mut style = crate::gpu_slots::fill_layout(&self.texture.style);
        let has_radius_tier = style.radius_tier().is_some();
        let layout = Arc::make_mut(&mut style.layout);
        if layout.opacity.is_none() || self.texture.opacity != 1.0 {
            layout.opacity = Some(crate::gpu_slots::finite_opacity(self.texture.opacity));
        }
        if (layout.border_radius.is_none() && !has_radius_tier) || self.texture.corner_radius > 0.0
        {
            layout.border_radius =
                Some(crate::gpu_slots::finite_radius(self.texture.corner_radius));
        }
        style
    }
}

impl StyledComponent for HostSurface {
    fn node_style(&self) -> &NodeStyle {
        &self.texture.style
    }

    fn node_style_mut(&mut self) -> &mut NodeStyle {
        &mut self.texture.style
    }
}

fn layout_to_rect(bounds: LayoutBox) -> LogicalRect {
    LogicalRect::new(bounds.x, bounds.y, bounds.width, bounds.height)
}

fn is_text_producing_key(logical: &str, modifiers: InputModifiers) -> bool {
    if modifiers.meta || (modifiers.control && !modifiers.alt) {
        return false;
    }
    if logical == "Space" || logical == " " {
        return true;
    }
    let mut chars = logical.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some(ch), None) if !ch.is_control()
    )
}

fn surface_pressed(
    cx: &mut AppContext,
    entity: Entity<HostSurface>,
    pointer: NodePointer,
) -> Result<bool, FrameworkError> {
    let id = entity.stable_id();
    let Some(raw_bounds) = cx.world().component_layout_box(id) else {
        return Ok(false);
    };
    let (interactive, focusable) =
        cx.read(entity, |view| (view.is_interactive(), view.is_focusable()))?;
    if !interactive {
        return Ok(false);
    }
    if focusable
        && let Some(document) = cx.world().document_of(id)
        && cx.world().focused(document) != Some(id)
    {
        cx.focus_node_in_place(document, id)?;
    }
    let bounds = layout_to_rect(raw_bounds);
    let local = LogicalPoint::new(pointer.x, pointer.y);
    cx.update_component(entity, |view, view_cx| {
        let uv = view.texture_uv_at(bounds, local);
        view_cx.emit(HostSurfaceEvent::PointerDown {
            uv,
            local,
            bounds,
            button: PointerButton::from_code(pointer.button),
            modifiers: pointer.modifiers,
            click_count: pointer.click_count,
        });
    })?;
    Ok(true)
}

fn surface_released(
    cx: &mut AppContext,
    entity: Entity<HostSurface>,
    pointer: NodePointer,
) -> Result<bool, FrameworkError> {
    let id = entity.stable_id();
    let Some(raw_bounds) = cx.world().component_layout_box(id) else {
        return Ok(false);
    };
    let bounds = layout_to_rect(raw_bounds);
    let local = LogicalPoint::new(pointer.x, pointer.y);
    cx.update_component(entity, |view, view_cx| {
        if !view.is_interactive() {
            return false;
        }
        let uv = view.texture_uv_at(bounds, local);
        view_cx.emit(HostSurfaceEvent::PointerUp {
            uv,
            local,
            bounds,
            button: PointerButton::from_code(pointer.button),
            modifiers: pointer.modifiers,
        });
        true
    })
}

fn surface_left(cx: &mut AppContext, entity: Entity<HostSurface>) -> Result<(), FrameworkError> {
    cx.update_component(entity, |view, view_cx| {
        if view.is_interactive() {
            view_cx.emit(HostSurfaceEvent::PointerLeave);
        }
    })
}

fn surface_wheel(
    cx: &mut AppContext,
    entity: Entity<HostSurface>,
    wheel: NodeWheel,
) -> Result<bool, FrameworkError> {
    let id = entity.stable_id();
    let Some(raw_bounds) = cx.world().component_layout_box(id) else {
        return Ok(false);
    };
    let bounds = layout_to_rect(raw_bounds);
    let local = LogicalPoint::new(wheel.x, wheel.y);
    cx.update_component(entity, |view, view_cx| {
        if !view.is_interactive() {
            return false;
        }
        let uv = view.texture_uv_at(bounds, local);
        view_cx.emit(HostSurfaceEvent::Wheel {
            uv,
            local,
            bounds,
            delta_x: wheel.delta_x,
            delta_y: wheel.delta_y,
            modifiers: wheel.modifiers,
        });
        view.capture_wheel
    })
}

const HOST_SURFACE_POINTER: NodePointerHooks<HostSurface> = NodePointerHooks {
    // PointerMove is dispatched from `dispatch_pointer`'s `PointerPhase::Move`
    // path via `HOST_SURFACE_CAPABILITIES.pointer_move` so Down/Up never emit
    // redundant move events.
    moved: |_, _, _| Ok(false),
    left: surface_left,
    pressed: surface_pressed,
    released: surface_released,
    wheel: surface_wheel,
};

static HOST_SURFACE_OPS: crate::framework::CustomInputSurfaceOps =
    crate::framework::CustomInputSurfaceOps {
        rank: 0,
        text_input_key: Some(|cx, document| {
            if !cx.host_surface_accepts_text_input(document) {
                return None;
            }
            let node = cx.focused_host_surface_node(document)?;
            let bounds = cx.host_surface_focused_bounds(document).map(|bounds| {
                cx.world()
                    .project_input_bounds(node, bounds)
                    .unwrap_or(bounds)
            });
            Some(crate::framework::CustomTextInputKey {
                kind_tag: 0,
                blinks_caret: false,
                node: Some(node),
                bounds,
                revision: 0,
            })
        }),
        text_input_context: Some(|cx, document| {
            if !cx.host_surface_accepts_text_input(document) {
                return None;
            }
            let node = cx.focused_host_surface_node(document)?;
            let cursor_area = cx.host_surface_focused_bounds(document).map(|bounds| {
                crate::framework::logical_rect(
                    cx.world()
                        .project_input_bounds(node, bounds)
                        .unwrap_or(bounds),
                )
            });
            Some(nana_ui_input::TextInputContext {
                owner: node.get(),
                purpose: nana_ui_input::TextInputPurpose::Normal,
                cursor_area,
                surrounding: None,
            })
        }),
        pointer_move: Some(AppContext::host_surface_pointer_move),
        pre_press_text: Some(AppContext::host_surface_text),
        pre_press_canonical_key: Some(AppContext::host_surface_key),
        press_keystroke: None,
        edit_action: None,
        composition: Some(|cx, document, composition| {
            Ok(cx
                .host_surface_composition(document, composition)?
                .map(|handled| nana_ui_input::InputDisposition {
                    handled,
                    prevent_default: true,
                    claimed: false,
                }))
        }),
    };

impl AppContext {
    pub(crate) fn focused_host_surface(&self, document: DocumentId) -> Option<Entity<HostSurface>> {
        let id = self.world().focused(document)?;
        let entity = Entity::from_stable_id(id);
        self.read(entity, HostSurface::is_focusable)
            .ok()
            .filter(|focusable| *focusable)
            .map(|_| entity)
    }

    pub(crate) fn focused_host_surface_node(&self, document: DocumentId) -> Option<StableNodeId> {
        self.focused_host_surface(document).map(Entity::stable_id)
    }

    pub(crate) fn host_surface_accepts_text_input(&self, document: DocumentId) -> bool {
        self.focused_host_surface(document).is_some_and(|entity| {
            self.read(entity, |view| view.accepts_text_input)
                .unwrap_or(false)
        })
    }

    pub(crate) fn host_surface_focused_bounds(&self, document: DocumentId) -> Option<LayoutBox> {
        let entity = self.focused_host_surface(document)?;
        self.world().component_layout_box(entity.stable_id())
    }

    pub(crate) fn host_surface_pointer_move(
        &mut self,
        _document: DocumentId,
        target: StableNodeId,
        pointer_id: u64,
        x: f32,
        y: f32,
        modifiers: InputModifiers,
    ) -> Result<bool, FrameworkError> {
        let entity = Entity::<HostSurface>::from_stable_id(target);
        let Ok(interactive) = self.read(entity, HostSurface::is_interactive) else {
            return Ok(false);
        };
        if !interactive {
            return Ok(false);
        }
        let Some(raw_bounds) = self.world().component_layout_box(target) else {
            return Ok(false);
        };
        let Some(pointer) = self.node_pointer(target, pointer_id, x, y, modifiers.shift, -1) else {
            return Ok(false);
        };
        let bounds = layout_to_rect(raw_bounds);
        let local = LogicalPoint::new(pointer.x, pointer.y);
        self.update_component(entity, |view, view_cx| {
            let uv = view.texture_uv_at(bounds, local);
            view_cx.emit(HostSurfaceEvent::PointerMove {
                uv,
                local,
                bounds,
                modifiers,
            });
        })?;
        Ok(true)
    }

    pub(crate) fn host_surface_key(
        &mut self,
        document: DocumentId,
        key: &KeyInput,
    ) -> Result<Option<InputDisposition>, FrameworkError> {
        let Some(entity) = self.focused_host_surface(document) else {
            return Ok(None);
        };
        let accepts_text = self.read(entity, |view| view.accepts_text_input)?;
        match key.state {
            KeyState::Pressed => {
                let logical = key.logical.clone();
                let modifiers = key.modifiers;
                let repeat = key.repeat;
                self.update_component(entity, |_, view_cx| {
                    view_cx.emit(HostSurfaceEvent::KeyDown {
                        key: logical,
                        modifiers,
                        repeat,
                    });
                })?;
                // Leave `handled: false` for printable keys when accepting text
                // so the paired `InputPayload::Text` is not suppressed by the
                // router, while still setting `prevent_default: true`.
                let keep_paired_text =
                    accepts_text && is_text_producing_key(&key.logical.0, key.modifiers);
                Ok(Some(InputDisposition {
                    handled: !keep_paired_text,
                    prevent_default: true,
                    claimed: false,
                }))
            }
            KeyState::Released => {
                let logical = key.logical.clone();
                let modifiers = key.modifiers;
                self.update_component(entity, |_, view_cx| {
                    view_cx.emit(HostSurfaceEvent::KeyUp {
                        key: logical,
                        modifiers,
                    });
                })?;
                Ok(Some(InputDisposition {
                    handled: true,
                    prevent_default: true,
                    claimed: false,
                }))
            }
        }
    }

    pub(crate) fn host_surface_text(
        &mut self,
        document: DocumentId,
        text: &str,
    ) -> Result<bool, FrameworkError> {
        let Some(entity) = self.focused_host_surface(document) else {
            return Ok(false);
        };
        if !self.read(entity, |view| view.accepts_text_input)? {
            return Ok(false);
        }
        if text.is_empty()
            || text
                .chars()
                .all(|ch| ch.is_control() && !matches!(ch, '\t' | '\n'))
        {
            return Ok(false);
        }
        self.update_component(entity, |_, view_cx| {
            view_cx.emit(HostSurfaceEvent::TextInput {
                text: text.to_owned(),
            });
        })?;
        Ok(true)
    }

    pub(crate) fn host_surface_composition(
        &mut self,
        document: DocumentId,
        composition: &CompositionInput,
    ) -> Result<Option<bool>, FrameworkError> {
        let Some(entity) = self.focused_host_surface(document) else {
            return Ok(None);
        };
        if !self.read(entity, |view| view.accepts_text_input)? {
            return Ok(None);
        }
        match composition {
            CompositionInput::Commit(text) if !text.is_empty() => {
                self.update_component(entity, |_, view_cx| {
                    view_cx.emit(HostSurfaceEvent::TextInput { text: text.clone() });
                })?;
                Ok(Some(true))
            }
            CompositionInput::Update { text, selection } => {
                self.update_component(entity, |_, view_cx| {
                    view_cx.emit(HostSurfaceEvent::CompositionUpdate {
                        preedit: text.clone(),
                        cursor: *selection,
                    });
                })?;
                Ok(Some(true))
            }
            CompositionInput::End => {
                self.update_component(entity, |_, view_cx| {
                    view_cx.emit(HostSurfaceEvent::CompositionEnd);
                })?;
                Ok(Some(true))
            }
            CompositionInput::Start
            | CompositionInput::Commit(_)
            | CompositionInput::Disabled
            | CompositionInput::Enabled
            | CompositionInput::DeleteSurrounding { .. } => Ok(Some(false)),
        }
    }
}

impl ComponentView for HostSurface {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::HOST_SURFACE.type_id);

    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        capabilities: Some(|caps| {
            caps.add_input_surface(&HOST_SURFACE_OPS);
        }),
        pointer: Some(&HOST_SURFACE_POINTER),
        ..crate::TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.texture.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: GPU_TEXTURE_VIEW_RENDERER.into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let custom = self.custom_render();
        if world.custom_render(id) != custom.as_ref() {
            mutations.set_custom_render(id, custom);
        }
        crate::gpu_slots::project_media_time(id, world, mutations, self.texture.media_time);
        project_common(
            id,
            world,
            mutations,
            &self.effective_style(),
            InteractionState {
                pointer_events: self.is_interactive(),
                focusable: self.is_focusable(),
            },
            AccessibilityState {
                role: self.texture.accessibility_role,
                label: self.texture.label.clone(),
                description: self.texture.description.clone(),
                disabled: self.disabled,
                ..AccessibilityState::default()
            },
        );
    }
}

struct HostSurfaceResource;
impl FieldWrite<HostSurface, TextureSlotName> for HostSurfaceResource {
    const FIELD: &'static str = "HostSurface.texture.resource";
    fn write(target: &mut HostSurface, value: TextureSlotName) {
        target.texture.resource = value;
    }
    fn differs(target: &HostSurface, value: &TextureSlotName) -> bool {
        target.texture.resource != *value
    }
}

struct HostSurfaceFit;
impl FieldWrite<HostSurface, ContentFit> for HostSurfaceFit {
    const FIELD: &'static str = "HostSurface.texture.fit";
    fn write(target: &mut HostSurface, value: ContentFit) {
        target.texture.fit = value;
    }
    fn differs(target: &HostSurface, value: &ContentFit) -> bool {
        target.texture.fit != *value
    }
}

struct HostSurfaceZoom;
impl FieldWrite<HostSurface, f32> for HostSurfaceZoom {
    const FIELD: &'static str = "HostSurface.texture.zoom";
    fn write(target: &mut HostSurface, value: f32) {
        target.texture.zoom = if value.is_finite() && value >= 1.0 {
            value
        } else {
            1.0
        };
    }
    fn differs(target: &HostSurface, value: &f32) -> bool {
        let sanitized = if value.is_finite() && *value >= 1.0 {
            *value
        } else {
            1.0
        };
        target.texture.zoom != sanitized
    }
}

struct HostSurfaceSampling;
impl FieldWrite<HostSurface, ImageSampling> for HostSurfaceSampling {
    const FIELD: &'static str = "HostSurface.texture.sampling";
    fn write(target: &mut HostSurface, value: ImageSampling) {
        target.texture.sampling = value;
    }
    fn differs(target: &HostSurface, value: &ImageSampling) -> bool {
        target.texture.sampling != *value
    }
}

struct HostSurfaceCheckerboard;
impl FieldWrite<HostSurface, bool> for HostSurfaceCheckerboard {
    const FIELD: &'static str = "HostSurface.texture.checkerboard";
    fn write(target: &mut HostSurface, value: bool) {
        target.texture.checkerboard = value;
    }
    fn differs(target: &HostSurface, value: &bool) -> bool {
        target.texture.checkerboard != *value
    }
}

struct HostSurfaceCornerRadius;
impl FieldWrite<HostSurface, f32> for HostSurfaceCornerRadius {
    const FIELD: &'static str = "HostSurface.texture.corner_radius";
    fn write(target: &mut HostSurface, value: f32) {
        target.texture.corner_radius = crate::gpu_slots::finite_radius(value);
    }
    fn differs(target: &HostSurface, value: &f32) -> bool {
        target.texture.corner_radius != crate::gpu_slots::finite_radius(*value)
    }
}

struct HostSurfaceLabel;
impl FieldWrite<HostSurface, Option<Arc<str>>> for HostSurfaceLabel {
    const FIELD: &'static str = "HostSurface.texture.label";
    fn write(target: &mut HostSurface, value: Option<Arc<str>>) {
        target.texture.label = value.filter(|label| !label.trim().is_empty());
    }
    fn differs(target: &HostSurface, value: &Option<Arc<str>>) -> bool {
        let normalized = value
            .as_ref()
            .filter(|label| !label.trim().is_empty())
            .cloned();
        target.texture.label != normalized
    }
}

struct HostSurfaceDescription;
impl FieldWrite<HostSurface, Option<Arc<str>>> for HostSurfaceDescription {
    const FIELD: &'static str = "HostSurface.texture.description";
    fn write(target: &mut HostSurface, value: Option<Arc<str>>) {
        target.texture.description = value.filter(|desc| !desc.trim().is_empty());
    }
    fn differs(target: &HostSurface, value: &Option<Arc<str>>) -> bool {
        let normalized = value
            .as_ref()
            .filter(|desc| !desc.trim().is_empty())
            .cloned();
        target.texture.description != normalized
    }
}

struct HostSurfaceAccessibilityRole;
impl FieldWrite<HostSurface, AccessibilityRole> for HostSurfaceAccessibilityRole {
    const FIELD: &'static str = "HostSurface.texture.accessibility_role";
    fn write(target: &mut HostSurface, value: AccessibilityRole) {
        target.texture.accessibility_role = value;
    }
    fn differs(target: &HostSurface, value: &AccessibilityRole) -> bool {
        target.texture.accessibility_role != *value
    }
}

struct HostSurfaceInteractive;
impl FieldWrite<HostSurface, bool> for HostSurfaceInteractive {
    const FIELD: &'static str = "HostSurface.interactive";
    fn write(target: &mut HostSurface, value: bool) {
        target.interactive = value;
    }
    fn differs(target: &HostSurface, value: &bool) -> bool {
        target.interactive != *value
    }
}

struct HostSurfaceFocusable;
impl FieldWrite<HostSurface, bool> for HostSurfaceFocusable {
    const FIELD: &'static str = "HostSurface.focusable";
    fn write(target: &mut HostSurface, value: bool) {
        target.focusable = value;
    }
    fn differs(target: &HostSurface, value: &bool) -> bool {
        target.focusable != *value
    }
}

struct HostSurfaceDisabled;
impl FieldWrite<HostSurface, bool> for HostSurfaceDisabled {
    const FIELD: &'static str = "HostSurface.disabled";
    fn write(target: &mut HostSurface, value: bool) {
        target.disabled = value;
    }
    fn differs(target: &HostSurface, value: &bool) -> bool {
        target.disabled != *value
    }
}

struct HostSurfaceCaptureWheel;
impl FieldWrite<HostSurface, bool> for HostSurfaceCaptureWheel {
    const FIELD: &'static str = "HostSurface.capture_wheel";
    fn write(target: &mut HostSurface, value: bool) {
        target.capture_wheel = value;
    }
    fn differs(target: &HostSurface, value: &bool) -> bool {
        target.capture_wheel != *value
    }
}

struct HostSurfaceAcceptsTextInput;
impl FieldWrite<HostSurface, bool> for HostSurfaceAcceptsTextInput {
    const FIELD: &'static str = "HostSurface.accepts_text_input";
    fn write(target: &mut HostSurface, value: bool) {
        target.accepts_text_input = value;
    }
    fn differs(target: &HostSurface, value: &bool) -> bool {
        target.accepts_text_input != *value
    }
}

struct HostSurfaceTextureSize;
impl FieldWrite<HostSurface, Option<[u32; 2]>> for HostSurfaceTextureSize {
    const FIELD: &'static str = "HostSurface.texture_size";
    fn write(target: &mut HostSurface, value: Option<[u32; 2]>) {
        target.texture_size = value;
    }
    fn differs(target: &HostSurface, value: &Option<[u32; 2]>) -> bool {
        target.texture_size != *value
    }
}

/// Declarative reactive [`HostSurface`] builder bound to a host texture slot.
#[track_caller]
pub fn host_surface(slot: impl IntoProp<TextureSlotName>) -> El<HostSurface> {
    widget(HostSurface::new("")).prop::<TextureSlotName, HostSurfaceResource>(slot)
}

impl<K> El<HostSurface, K> {
    #[track_caller]
    pub fn resource(self, slot: impl IntoProp<TextureSlotName>) -> Self {
        self.prop::<TextureSlotName, HostSurfaceResource>(slot)
    }

    #[track_caller]
    pub fn fit(self, fit: impl IntoProp<ContentFit>) -> Self {
        self.prop::<ContentFit, HostSurfaceFit>(fit)
    }

    #[track_caller]
    pub fn contain(self) -> Self {
        self.fit(ContentFit::Contain)
    }

    #[track_caller]
    pub fn zoom(self, zoom: impl IntoProp<f32>) -> Self {
        self.prop::<f32, HostSurfaceZoom>(zoom)
    }

    #[track_caller]
    pub fn sampling(self, sampling: impl IntoProp<ImageSampling>) -> Self {
        self.prop::<ImageSampling, HostSurfaceSampling>(sampling)
    }

    #[track_caller]
    pub fn checkerboard(self, checkerboard: impl IntoProp<bool>) -> Self {
        self.prop::<bool, HostSurfaceCheckerboard>(checkerboard)
    }

    #[track_caller]
    pub fn corner_radius(self, radius: impl IntoProp<f32>) -> Self {
        self.prop::<f32, HostSurfaceCornerRadius>(radius)
    }

    #[track_caller]
    pub fn label(self, label: impl IntoProp<Option<Arc<str>>>) -> Self {
        self.prop::<Option<Arc<str>>, HostSurfaceLabel>(label)
    }

    #[track_caller]
    pub fn description(self, description: impl IntoProp<Option<Arc<str>>>) -> Self {
        self.prop::<Option<Arc<str>>, HostSurfaceDescription>(description)
    }

    #[track_caller]
    pub fn accessibility_role(self, role: impl IntoProp<AccessibilityRole>) -> Self {
        self.prop::<AccessibilityRole, HostSurfaceAccessibilityRole>(role)
    }

    #[track_caller]
    pub fn interactive(self, interactive: impl IntoProp<bool>) -> Self {
        self.prop::<bool, HostSurfaceInteractive>(interactive)
    }

    #[track_caller]
    pub fn focusable(self, focusable: impl IntoProp<bool>) -> Self {
        self.prop::<bool, HostSurfaceFocusable>(focusable)
    }

    #[track_caller]
    pub fn disabled(self, disabled: impl IntoProp<bool>) -> Self {
        self.prop::<bool, HostSurfaceDisabled>(disabled)
    }

    #[track_caller]
    pub fn capture_wheel(self, capture_wheel: impl IntoProp<bool>) -> Self {
        self.prop::<bool, HostSurfaceCaptureWheel>(capture_wheel)
    }

    #[track_caller]
    pub fn accepts_text_input(self, accepts: impl IntoProp<bool>) -> Self {
        self.prop::<bool, HostSurfaceAcceptsTextInput>(accepts)
    }

    /// Binds the texture pixel dimensions used for UV mapping. Accepts a
    /// static `[u32; 2]`, `Option<[u32; 2]>`, `Signal`, `Computed`, or
    /// reactive closure `impl Fn() -> Option<[u32; 2]>`.
    #[track_caller]
    pub fn texture_size(self, size: impl IntoProp<Option<[u32; 2]>>) -> Self {
        self.prop::<Option<[u32; 2]>, HostSurfaceTextureSize>(size)
    }

    /// Registers a live texture-size resolver queried at event dispatch time
    /// (for non-signal sources such as `HostTextureRegistry::painted_extent`).
    #[track_caller]
    pub fn texture_size_fn(
        self,
        provider: impl Fn() -> Option<[u32; 2]> + Send + Sync + 'static,
    ) -> Self {
        let provider = TextureSizeProvider(Arc::new(provider));
        self.bind(move |surface| {
            surface.texture_size_provider = Some(provider.clone());
        })
    }

    /// Observes typed [`HostSurfaceEvent`]s emitted by this surface.
    pub fn on_event(self, handler: impl FnMut(&HostSurfaceEvent) + Send + 'static) -> Self {
        self.on(handler)
    }

    /// Observes typed [`HostSurfaceEvent`]s with mutable component and
    /// [`ViewContext`] access (for example to call `cx.dispatch_program(..)`).
    pub fn on_event_cx(
        self,
        handler: impl FnMut(&mut HostSurface, &HostSurfaceEvent, &mut ViewContext<'_, HostSurface>)
        + Send
        + 'static,
    ) -> Self {
        self.on_cx(handler)
    }
}

struct GpuTexturePointerEvents;
impl FieldWrite<GpuTextureView, bool> for GpuTexturePointerEvents {
    const FIELD: &'static str = "GpuTextureView.pointer_events";
    fn write(target: &mut GpuTextureView, value: bool) {
        target.pointer_events = value;
    }
    fn differs(target: &GpuTextureView, value: &bool) -> bool {
        target.pointer_events != *value
    }
}

struct GpuTextureFocusable;
impl FieldWrite<GpuTextureView, bool> for GpuTextureFocusable {
    const FIELD: &'static str = "GpuTextureView.focusable";
    fn write(target: &mut GpuTextureView, value: bool) {
        target.focusable = value;
    }
    fn differs(target: &GpuTextureView, value: &bool) -> bool {
        target.focusable != *value
    }
}

struct GpuTextureInteractive;
impl FieldWrite<GpuTextureView, bool> for GpuTextureInteractive {
    const FIELD: &'static str = "GpuTextureView.interactive";
    fn write(target: &mut GpuTextureView, value: bool) {
        target.pointer_events = value;
        target.focusable = value;
    }
    fn differs(target: &GpuTextureView, value: &bool) -> bool {
        target.pointer_events != *value || target.focusable != *value
    }
}

struct GpuTextureAccessibilityRole;
impl FieldWrite<GpuTextureView, AccessibilityRole> for GpuTextureAccessibilityRole {
    const FIELD: &'static str = "GpuTextureView.accessibility_role";
    fn write(target: &mut GpuTextureView, value: AccessibilityRole) {
        target.accessibility_role = value;
    }
    fn differs(target: &GpuTextureView, value: &AccessibilityRole) -> bool {
        target.accessibility_role != *value
    }
}

impl<K> El<GpuTextureView, K> {
    #[track_caller]
    pub fn pointer_events(self, pointer_events: impl IntoProp<bool>) -> Self {
        self.prop::<bool, GpuTexturePointerEvents>(pointer_events)
    }

    #[track_caller]
    pub fn focusable(self, focusable: impl IntoProp<bool>) -> Self {
        self.prop::<bool, GpuTextureFocusable>(focusable)
    }

    #[track_caller]
    pub fn interactive(self, interactive: impl IntoProp<bool>) -> Self {
        self.prop::<bool, GpuTextureInteractive>(interactive)
    }

    #[track_caller]
    pub fn accessibility_role(self, role: impl IntoProp<AccessibilityRole>) -> Self {
        self.prop::<AccessibilityRole, GpuTextureAccessibilityRole>(role)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    };

    use nana_ui_core::{
        LengthSpec, RegionId, RegionRole, RegionState, WorkspaceLayout, WorkspaceModel,
    };
    use nana_ui_input::{
        CompositionInput, InputModifiers, InputPayload, KeyInput, KeyState, LogicalKey, PointerId,
        PointerInput, PointerPhase, WheelInput, WheelUnit,
    };

    use super::*;
    use crate::view::{column, entity_ref, signal, with_refs};
    use crate::{
        DesktopShell, HeadlessInput, LayoutViewport, ScrollAxes, ScrollOffset, ScrollView, Stack,
    };

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    fn key(physical: &'static str, logical: &'static str, state: KeyState) -> KeyInput {
        KeyInput::named(physical, logical, state, InputModifiers::empty())
    }

    #[test]
    fn gpu_texture_view_defaults_unchanged_and_interactive_opt_in_projects() {
        let mut cx = AppContext::new();
        let default_tex = cx
            .create_component(document(), GpuTextureView::new("stage"))
            .unwrap();
        assert_eq!(
            cx.world().interaction(default_tex.stable_id()),
            Some(InteractionState {
                pointer_events: false,
                focusable: false,
            })
        );
        assert_eq!(
            cx.world()
                .accessibility(default_tex.stable_id())
                .unwrap()
                .role,
            AccessibilityRole::Image
        );

        let interactive_tex = cx
            .create_component(
                document(),
                GpuTextureView::new("viewport")
                    .interactive(true)
                    .accessibility_role(AccessibilityRole::Region),
            )
            .unwrap();
        assert_eq!(
            cx.world().interaction(interactive_tex.stable_id()),
            Some(InteractionState {
                pointer_events: true,
                focusable: true,
            })
        );
        assert_eq!(
            cx.world()
                .accessibility(interactive_tex.stable_id())
                .unwrap()
                .role,
            AccessibilityRole::Region
        );
    }

    #[test]
    fn host_surface_click_focuses_and_emits_exact_uv_for_contain_fill_zoom_and_letterbox() {
        let mut cx = AppContext::new();
        let events: Arc<Mutex<Vec<HostSurfaceEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&events);
        let fit = signal(ContentFit::Contain);
        let zoom = signal(1.0f32);
        let tex_size = signal(Some([400u32, 200u32]));

        let (_, surface) = cx
            .mount_view_root(document(), move || {
                let surface_ref = entity_ref::<HostSurface>();
                let root = widget(
                    Stack::column(0.0)
                        .width(LengthSpec::Px(200.0))
                        .height(LengthSpec::Px(200.0)),
                )
                .children(
                    host_surface("preview")
                        .fit(fit)
                        .zoom(zoom)
                        .texture_size(tex_size)
                        .on_event(move |event| log.lock().unwrap().push(event.clone()))
                        .entity_ref(surface_ref),
                );
                with_refs(root, surface_ref)
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document(), LayoutViewport::new(200.0, 200.0))
            .unwrap();
        cx.world_mut().rebuild_hit_test(document());

        let mut input = HeadlessInput::bind(&mut cx, document());
        // Click center of 200x200 box containing 400x200 texture -> UV [0.5, 0.5]
        input
            .pointer(&mut cx, PointerPhase::Down, 100.0, 100.0)
            .unwrap();
        assert_eq!(cx.world().focused(document()), Some(surface.stable_id()));
        input
            .pointer(&mut cx, PointerPhase::Up, 100.0, 100.0)
            .unwrap();

        // Click top letterbox bar (y=20 is outside fitted y=50..150) -> uv is None
        input
            .pointer(&mut cx, PointerPhase::Down, 100.0, 20.0)
            .unwrap();
        input
            .pointer(&mut cx, PointerPhase::Up, 100.0, 20.0)
            .unwrap();

        // Zoom 2x and move to (50, 75) -> raw [0.25, 0.25], zoomed [0.375, 0.375]
        zoom.set(2.0);
        cx.flush_reactive().unwrap();
        input
            .pointer(&mut cx, PointerPhase::Move, 50.0, 75.0)
            .unwrap();

        // Switch to Fill with zoom 1.0 -> (50, 50) in 200x200 is [0.25, 0.25]
        fit.set(ContentFit::Fill);
        zoom.set(1.0);
        tex_size.set(None);
        cx.flush_reactive().unwrap();
        input
            .pointer(&mut cx, PointerPhase::Down, 50.0, 50.0)
            .unwrap();

        let recorded = events.lock().unwrap().clone();
        assert_eq!(
            recorded.len(),
            6,
            "no spurious move on down/up: {recorded:?}"
        );
        assert!(matches!(
            recorded[0],
            HostSurfaceEvent::PointerDown {
                uv: Some([u, v]),
                button: PointerButton::Primary,
                click_count: 1,
                ..
            } if (u - 0.5).abs() < 1e-5 && (v - 0.5).abs() < 1e-5
        ));
        assert!(matches!(
            recorded[1],
            HostSurfaceEvent::PointerUp {
                uv: Some([u, v]),
                button: PointerButton::Primary,
                ..
            } if (u - 0.5).abs() < 1e-5 && (v - 0.5).abs() < 1e-5
        ));
        assert!(matches!(
            recorded[2],
            HostSurfaceEvent::PointerDown { uv: None, .. }
        ));
        assert!(matches!(
            recorded[3],
            HostSurfaceEvent::PointerUp { uv: None, .. }
        ));
        assert!(matches!(
            recorded[4],
            HostSurfaceEvent::PointerMove {
                uv: Some([u, v]),
                ..
            } if (u - 0.375).abs() < 1e-5 && (v - 0.375).abs() < 1e-5
        ));
        assert!(matches!(
            recorded[5],
            HostSurfaceEvent::PointerDown {
                uv: Some([u, v]),
                ..
            } if (u - 0.25).abs() < 1e-5 && (v - 0.25).abs() < 1e-5
        ));
    }

    #[test]
    fn host_surface_live_texture_size_fn_and_zero_size_safety() {
        let mut cx = AppContext::new();
        let events: Arc<Mutex<Vec<HostSurfaceEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&events);
        let width = Arc::new(AtomicU32::new(0));
        let height = Arc::new(AtomicU32::new(0));
        let w_read = Arc::clone(&width);
        let h_read = Arc::clone(&height);

        cx.mount_view_root(document(), move || {
            host_surface("live")
                .contain()
                .width(LengthSpec::Px(200.0))
                .height(LengthSpec::Px(200.0))
                .texture_size_fn(move || {
                    let w = w_read.load(Ordering::Relaxed);
                    let h = h_read.load(Ordering::Relaxed);
                    (w > 0 && h > 0).then_some([w, h])
                })
                .on_event(move |event| log.lock().unwrap().push(event.clone()))
        })
        .unwrap();
        cx.layout_document(document(), LayoutViewport::new(200.0, 200.0))
            .unwrap();
        cx.world_mut().rebuild_hit_test(document());

        let mut input = HeadlessInput::bind(&mut cx, document());
        // Before texture size is known under Contain, uv is None.
        input
            .pointer(&mut cx, PointerPhase::Move, 100.0, 100.0)
            .unwrap();
        // Once live producer publishes 400x200, UV updates without rebuilding view.
        width.store(400, Ordering::Relaxed);
        height.store(200, Ordering::Relaxed);
        input
            .pointer(&mut cx, PointerPhase::Move, 50.0, 75.0)
            .unwrap();

        let recorded = events.lock().unwrap().clone();
        assert!(matches!(
            recorded.as_slice(),
            [
                HostSurfaceEvent::PointerMove { uv: None, .. },
                HostSurfaceEvent::PointerMove { uv: Some([u, v]), .. }
            ] if (*u - 0.25).abs() < 1e-5 && (*v - 0.25).abs() < 1e-5
        ));
    }

    #[test]
    fn host_surface_routes_keys_text_ime_and_respects_disabled_and_non_interactive() {
        let mut cx = AppContext::new();
        let events: Arc<Mutex<Vec<HostSurfaceEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&events);
        let disabled = signal(false);
        let interactive = signal(true);

        let (_, surface) = cx
            .mount_view_root(document(), move || {
                let surface_ref = entity_ref::<HostSurface>();
                let view = host_surface("editor-surface")
                    .width(LengthSpec::Px(300.0))
                    .height(LengthSpec::Px(200.0))
                    .disabled(disabled)
                    .interactive(interactive)
                    .on_event(move |event| log.lock().unwrap().push(event.clone()))
                    .entity_ref(surface_ref);
                with_refs(view, surface_ref)
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document(), LayoutViewport::new(300.0, 200.0))
            .unwrap();
        cx.world_mut().rebuild_hit_test(document());

        let mut input = HeadlessInput::bind(&mut cx, document());
        // Click to focus
        input
            .pointer(&mut cx, PointerPhase::Down, 50.0, 50.0)
            .unwrap();
        input
            .pointer(&mut cx, PointerPhase::Up, 50.0, 50.0)
            .unwrap();
        assert_eq!(cx.world().focused(document()), Some(surface.stable_id()));
        assert!(
            input.services().text_input().is_some(),
            "focused HostSurface with accepts_text_input must activate host text input"
        );

        // Printable key + paired committed text: BOTH KeyDown and TextInput arrive!
        let press_outcome = input
            .press(
                &mut cx,
                key("KeyA", "a", KeyState::Pressed),
                Some("a"),
                None,
            )
            .unwrap();
        assert!(press_outcome.handled);
        assert!(press_outcome.prevent_default);
        input
            .route(
                &mut cx,
                InputPayload::Key(key("KeyA", "a", KeyState::Released)),
            )
            .unwrap();

        // Control key with repeat and modifiers
        let mut enter = key("Enter", "Enter", KeyState::Pressed);
        enter.repeat = true;
        enter.modifiers.shift = true;
        let enter_outcome = input.route(&mut cx, InputPayload::Key(enter)).unwrap();
        assert!(enter_outcome.handled);

        // Document key context tags focused text-accepting HostSurface with CONTEXT_SURFACE_INPUT.
        let key_ctx = cx.document_key_context(document(), nana_ui_core::KeyContext::default());
        assert!(key_ctx.contains(crate::CONTEXT_SURFACE_INPUT));
        assert!(!key_ctx.contains(crate::CONTEXT_TEXT_INPUT));

        // IME preedit update & end followed by commit
        let preedit_outcome = input
            .composition(
                &mut cx,
                CompositionInput::Update {
                    text: "ni".to_owned(),
                    selection: Some((2, 2)),
                },
            )
            .unwrap();
        assert!(preedit_outcome.handled);
        let end_outcome = input.composition(&mut cx, CompositionInput::End).unwrap();
        assert!(end_outcome.handled);

        // IME composition commit
        let ime_outcome = input
            .composition(&mut cx, CompositionInput::Commit("你好".to_owned()))
            .unwrap();
        assert!(ime_outcome.handled);

        // Direct text input
        input.text(&mut cx, "world").unwrap();

        let recorded = events.lock().unwrap().clone();
        assert_eq!(
            recorded[2..],
            [
                HostSurfaceEvent::KeyDown {
                    key: LogicalKey("a".into()),
                    modifiers: InputModifiers::empty(),
                    repeat: false,
                },
                HostSurfaceEvent::TextInput {
                    text: "a".to_owned(),
                },
                HostSurfaceEvent::KeyUp {
                    key: LogicalKey("a".into()),
                    modifiers: InputModifiers::empty(),
                },
                HostSurfaceEvent::KeyDown {
                    key: LogicalKey("Enter".into()),
                    modifiers: InputModifiers::empty().with_shift(),
                    repeat: true,
                },
                HostSurfaceEvent::CompositionUpdate {
                    preedit: "ni".to_owned(),
                    cursor: Some((2, 2)),
                },
                HostSurfaceEvent::CompositionEnd,
                HostSurfaceEvent::TextInput {
                    text: "你好".to_owned(),
                },
                HostSurfaceEvent::TextInput {
                    text: "world".to_owned(),
                },
            ]
        );

        // Disabling stops hit-testing, focus, wheel, key, and text routing.
        events.lock().unwrap().clear();
        disabled.set(true);
        cx.flush_reactive().unwrap();
        cx.world_mut().rebuild_hit_test(document());
        input
            .pointer(&mut cx, PointerPhase::Down, 50.0, 50.0)
            .unwrap();
        input
            .press(
                &mut cx,
                key("KeyB", "b", KeyState::Pressed),
                Some("b"),
                None,
            )
            .unwrap();
        input
            .route(
                &mut cx,
                InputPayload::Wheel(WheelInput {
                    pointer_id: PointerId(1),
                    x: 50.0,
                    y: 50.0,
                    delta_x: 0.0,
                    delta_y: -30.0,
                    unit: WheelUnit::Pixels,
                    modifiers: InputModifiers::empty(),
                }),
            )
            .unwrap();
        assert!(
            events.lock().unwrap().is_empty(),
            "disabled HostSurface must not emit events"
        );

        // Re-enable but set interactive(false) -> still emits nothing.
        disabled.set(false);
        interactive.set(false);
        cx.flush_reactive().unwrap();
        cx.world_mut().rebuild_hit_test(document());
        input
            .pointer(&mut cx, PointerPhase::Down, 50.0, 50.0)
            .unwrap();
        assert!(events.lock().unwrap().is_empty());
    }

    #[test]
    fn host_surface_in_scroll_view_captures_wheel_and_maps_scrolled_uv() {
        let mut cx = AppContext::new();
        let events: Arc<Mutex<Vec<HostSurfaceEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&events);
        let capture = signal(true);

        let (_, (scroll, surface)) = cx
            .mount_view_root(document(), move || {
                let scroll_ref = entity_ref::<ScrollView>();
                let surface_ref = entity_ref::<HostSurface>();
                let view = widget(ScrollView::new(ScrollAxes::Vertical))
                    .width(LengthSpec::Px(200.0))
                    .height(LengthSpec::Px(200.0))
                    .entity_ref(scroll_ref)
                    .children(
                        column().width(LengthSpec::Px(200.0)).children((
                            widget(Stack::column(0.0).height(LengthSpec::Px(100.0))),
                            host_surface("embedded")
                                .width(LengthSpec::Px(200.0))
                                .height(LengthSpec::Px(200.0))
                                .capture_wheel(capture)
                                .on_event(move |event| log.lock().unwrap().push(event.clone()))
                                .entity_ref(surface_ref),
                            widget(Stack::column(0.0).height(LengthSpec::Px(300.0))),
                        )),
                    );
                with_refs(view, (scroll_ref, surface_ref))
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document(), LayoutViewport::new(200.0, 200.0))
            .unwrap();
        // Scroll down 50px so the surface (y=100..300) sits at viewport y=50..200.
        let mut queue = MutationQueue::new();
        queue.set_scroll_offset(scroll.stable_id(), ScrollOffset { x: 0.0, y: 50.0 });
        cx.commit_mutations(queue).unwrap();
        cx.world_mut().rebuild_hit_test(document());

        let mut input = HeadlessInput::bind(&mut cx, document());
        // Click at viewport (100, 100) -> layout (100, 150) -> local (100, 50) -> UV [0.5, 0.25]
        input
            .pointer(&mut cx, PointerPhase::Down, 100.0, 100.0)
            .unwrap();
        assert_eq!(cx.world().focused(document()), Some(surface.stable_id()));
        input
            .pointer(&mut cx, PointerPhase::Up, 100.0, 100.0)
            .unwrap();

        // Wheel while capture_wheel == true: surface receives Wheel and ScrollView stays at y=50.
        let wheel_event = InputPayload::Wheel(WheelInput {
            pointer_id: PointerId(1),
            x: 100.0,
            y: 100.0,
            delta_x: 0.0,
            delta_y: -40.0,
            unit: WheelUnit::Pixels,
            modifiers: InputModifiers::empty(),
        });
        input.route(&mut cx, wheel_event.clone()).unwrap();
        assert_eq!(
            cx.world().scroll_offset(scroll.stable_id()),
            Some(ScrollOffset { x: 0.0, y: 50.0 }),
            "capture_wheel(true) must prevent parent ScrollView hijack"
        );

        // Turn capture_wheel off: surface still receives Wheel AND parent ScrollView scrolls.
        capture.set(false);
        cx.flush_reactive().unwrap();
        input.route(&mut cx, wheel_event).unwrap();
        assert!(
            cx.world()
                .scroll_offset(scroll.stable_id())
                .is_some_and(|offset| offset.y > 50.0),
            "capture_wheel(false) must allow parent ScrollView to scroll"
        );

        let recorded = events.lock().unwrap().clone();
        assert!(matches!(
            recorded[0],
            HostSurfaceEvent::PointerDown {
                uv: Some([u, v]),
                local,
                ..
            } if (u - 0.5).abs() < 1e-5
                && (v - 0.25).abs() < 1e-5
                && (local.x - 100.0).abs() < 1e-4
                && (local.y - 50.0).abs() < 1e-4
        ));
        assert!(matches!(
            recorded[2],
            HostSurfaceEvent::Wheel {
                uv: Some([u, v]),
                delta_y,
                ..
            } if (u - 0.5).abs() < 1e-5 && (v - 0.25).abs() < 1e-5 && (delta_y + 40.0).abs() < 1e-4
        ));
        assert!(matches!(recorded[3], HostSurfaceEvent::Wheel { .. }));
    }

    #[test]
    fn host_surface_in_desktop_shell_inspector_focuses_scrolls_and_types() {
        let mut cx = AppContext::new();
        let events: Arc<Mutex<Vec<HostSurfaceEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&events);

        let layout = WorkspaceLayout::new([
            RegionState::new(RegionId::Primary, RegionRole::Primary).fill_priority(1),
            RegionState::new(RegionId::Inspector, RegionRole::Inspector).size(320.0),
        ])
        .expect("inspector workspace layout");
        let model = WorkspaceModel::with_layout(layout);
        let (_, surface) = cx
            .mount_view_root(document(), move || {
                let surface_ref = entity_ref::<HostSurface>();
                let shell = widget(DesktopShell::from_model(model.clone()).title("Workspace"))
                    .primary(widget(Stack::column(0.0)))
                    .inspector(
                        column()
                            .width(LengthSpec::Fill)
                            .height(LengthSpec::Fill)
                            .children(
                                host_surface("inspector-preview")
                                    .width(LengthSpec::Fill)
                                    .height(LengthSpec::Fill)
                                    .on_event(move |event| log.lock().unwrap().push(event.clone()))
                                    .entity_ref(surface_ref),
                            ),
                    );
                with_refs(shell, surface_ref)
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document(), LayoutViewport::new(1200.0, 800.0))
            .unwrap();
        cx.world_mut().rebuild_hit_test(document());

        let bounds = cx
            .world()
            .component_layout_box(surface.stable_id())
            .expect("inspector HostSurface laid out");
        assert!(bounds.width > 0.0 && bounds.height > 0.0);

        let cx_x = bounds.x + bounds.width * 0.5;
        let cx_y = bounds.y + bounds.height * 0.5;
        assert_eq!(
            cx.world().hit_test(document(), cx_x, cx_y),
            Some(surface.stable_id()),
            "bounds={bounds:?}, candidates={:?}, interaction={:?}, mounted={}",
            cx.world().hit_test_candidates(document(), cx_x, cx_y),
            cx.world().interaction(surface.stable_id()),
            cx.world().is_mounted(surface.stable_id()),
        );
        let mut input = HeadlessInput::bind(&mut cx, document());
        input
            .pointer(&mut cx, PointerPhase::Down, cx_x, cx_y)
            .unwrap();
        assert_eq!(cx.world().focused(document()), Some(surface.stable_id()));
        input
            .pointer(&mut cx, PointerPhase::Up, cx_x, cx_y)
            .unwrap();
        input
            .route(
                &mut cx,
                InputPayload::Wheel(WheelInput {
                    pointer_id: PointerId(1),
                    x: cx_x,
                    y: cx_y,
                    delta_x: 0.0,
                    delta_y: -24.0,
                    unit: WheelUnit::Pixels,
                    modifiers: InputModifiers::empty(),
                }),
            )
            .unwrap();
        input
            .press(
                &mut cx,
                key("KeyX", "x", KeyState::Pressed),
                Some("x"),
                None,
            )
            .unwrap();

        let recorded = events.lock().unwrap().clone();
        assert!(matches!(
            recorded.as_slice(),
            [
                HostSurfaceEvent::PointerDown { uv: Some([u, v]), .. },
                HostSurfaceEvent::PointerUp { uv: Some(_), .. },
                HostSurfaceEvent::Wheel { delta_y, .. },
                HostSurfaceEvent::KeyDown { key: LogicalKey(k), .. },
                HostSurfaceEvent::TextInput { text },
            ] if (*u - 0.5).abs() < 1e-4
                && (*v - 0.5).abs() < 1e-4
                && (*delta_y + 24.0).abs() < 1e-4
                && k == "x"
                && text == "x"
        ));
    }

    #[test]
    fn host_surface_secondary_click_focuses_and_non_text_mode_suppresses_ime() {
        let mut cx = AppContext::new();
        let events: Arc<Mutex<Vec<HostSurfaceEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&events);

        let (_, surface) = cx
            .mount_view_root(document(), move || {
                let surface_ref = entity_ref::<HostSurface>();
                let view = host_surface("viewport3d")
                    .width(LengthSpec::Px(200.0))
                    .height(LengthSpec::Px(100.0))
                    .accepts_text_input(false)
                    .on_event(move |event| log.lock().unwrap().push(event.clone()))
                    .entity_ref(surface_ref);
                with_refs(view, surface_ref)
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document(), LayoutViewport::new(200.0, 100.0))
            .unwrap();
        cx.world_mut().rebuild_hit_test(document());

        let mut input = HeadlessInput::bind(&mut cx, document());
        let mut right_down = PointerInput::mouse(PointerPhase::Down, 50.0, 50.0);
        right_down.button = 2;
        right_down.buttons = 2;
        right_down.is_primary = false;
        let mut right_up = PointerInput::mouse(PointerPhase::Up, 50.0, 50.0);
        right_up.button = 2;
        right_up.buttons = 0;
        right_up.is_primary = false;

        input
            .route(&mut cx, InputPayload::Pointer(right_down))
            .unwrap();
        assert_eq!(cx.world().focused(document()), Some(surface.stable_id()));
        assert!(
            input.services().text_input().is_none(),
            "accepts_text_input(false) must not activate host IME"
        );
        input
            .route(&mut cx, InputPayload::Pointer(right_up))
            .unwrap();

        let press = input
            .press(
                &mut cx,
                key("KeyW", "w", KeyState::Pressed),
                Some("w"),
                None,
            )
            .unwrap();
        assert!(press.handled);

        let recorded = events.lock().unwrap().clone();
        assert!(matches!(
            recorded.as_slice(),
            [
                HostSurfaceEvent::PointerDown {
                    button: PointerButton::Secondary,
                    uv: Some([u, v]),
                    ..
                },
                HostSurfaceEvent::PointerUp {
                    button: PointerButton::Secondary,
                    ..
                },
                HostSurfaceEvent::KeyDown {
                    key: LogicalKey(k),
                    ..
                },
            ] if (*u - 0.25).abs() < 1e-5 && (*v - 0.5).abs() < 1e-5 && k == "w"
        ));
    }
}
