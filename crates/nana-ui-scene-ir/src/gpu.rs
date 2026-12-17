//! Typed GPU content node IR (`SceneGpuNode`) and host slot descriptors.

use std::any::{Any, TypeId};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use nana_ui_core::{ContentFit, ImageSampling, LogicalRect, ThemeDependencyMask};

/// Scene renderer key for `GpuView` custom passes.
pub const GPU_VIEW_RENDERER: &str = "gpu-view";
/// Scene renderer key for host-composited native content (`NativeContent`).
pub const NATIVE_CONTENT_RENDERER: &str = "nana.native-content";
/// Scene renderer key for `GraphCanvas`.
pub const GRAPH_CANVAS_RENDERER: &str = "graph-canvas";

/// Name of a host texture registry slot.
///
/// Which texture a slot holds, and when it changed, is the registry's alone:
/// views carry no revision of their own, so re-registering a slot (new pixels,
/// a replaced view, a rebuilt device) reaches every view of it without the
/// host touching them.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct TextureSlotName(Arc<str>);

impl TextureSlotName {
    pub fn new(name: impl Into<Arc<str>>) -> Self {
        Self(name.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this names no slot (empty or whitespace only).
    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }

    /// The Scene slot string of a host-texture node.
    pub fn to_resource(&self) -> Arc<str> {
        Arc::clone(&self.0)
    }
}

impl fmt::Debug for TextureSlotName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, f)
    }
}

impl fmt::Display for TextureSlotName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for TextureSlotName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::borrow::Borrow<str> for TextureSlotName {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl From<&str> for TextureSlotName {
    fn from(name: &str) -> Self {
        Self(name.into())
    }
}

impl From<String> for TextureSlotName {
    fn from(name: String) -> Self {
        Self(name.into())
    }
}

impl From<&String> for TextureSlotName {
    fn from(name: &String) -> Self {
        Self(name.as_str().into())
    }
}

impl From<Arc<str>> for TextureSlotName {
    fn from(name: Arc<str>) -> Self {
        Self(name)
    }
}

impl From<&TextureSlotName> for TextureSlotName {
    fn from(name: &TextureSlotName) -> Self {
        name.clone()
    }
}

impl PartialEq<str> for TextureSlotName {
    fn eq(&self, other: &str) -> bool {
        &*self.0 == other
    }
}

impl PartialEq<&str> for TextureSlotName {
    fn eq(&self, other: &&str) -> bool {
        &*self.0 == *other
    }
}

/// Packs identity and content counters for [`CustomPassNode::revision`].
pub const fn pack_gpu_revision(generation: u64, version: u64) -> u64 {
    ((generation & 0xFFFF_FFFF) << 32) | (version & 0xFFFF_FFFF)
}

/// Splits a packed [`CustomPassNode::revision`] into `(generation, version)`.
pub const fn unpack_gpu_revision(revision: u64) -> (u64, u64) {
    (revision >> 32, revision & 0xFFFF_FFFF)
}

/// Selects how a `GpuView` should contribute commands to the current frame.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum GpuViewMode {
    /// Reuse the host painter's current render pass.
    #[default]
    Inline,
    /// Open a dedicated pass on the same encoder and target.
    Standalone,
}

/// Retained palette for the host painter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpuViewPalette {
    pub background: [f32; 4],
    pub accent: [f32; 4],
}

impl Default for GpuViewPalette {
    fn default() -> Self {
        Self {
            background: [0.0, 0.0, 0.0, 1.0],
            accent: [1.0, 1.0, 1.0, 1.0],
        }
    }
}

/// Layout of [`CustomPassNode::params`] for [`GPU_VIEW_RENDERER`].
pub mod gpu_view_params {
    /// `background` RGBA occupies `0..4`.
    pub const BACKGROUND: usize = 0;
    /// `accent` RGBA occupies `4..8`.
    pub const ACCENT: usize = 4;
    /// Host-painter seed.
    pub const SEED: usize = 8;
    /// Total slot count written by `GpuView`.
    pub const LEN: usize = 9;
}

/// Node sampling a host-owned GPU texture slot (`HostTextureRegistry`).
#[derive(Debug, Clone, PartialEq)]
pub struct HostTextureNode {
    pub slot: Arc<str>,
    pub fit: ContentFit,
    pub checkerboard: bool,
    pub zoom: f32,
    pub sampling: ImageSampling,
    /// The texture already holds what the node's subtree would draw (e.g. a
    /// vector rasterized whole), so nothing below the node paints.
    pub covers_subtree: bool,
}

impl HostTextureNode {
    pub fn new(slot: impl Into<Arc<str>>) -> Self {
        Self {
            slot: slot.into(),
            fit: ContentFit::Fill,
            checkerboard: false,
            zoom: 1.0,
            sampling: ImageSampling::Resample,
            covers_subtree: false,
        }
    }

    pub const fn with_fit(mut self, fit: ContentFit) -> Self {
        self.fit = fit;
        self
    }

    pub const fn with_checkerboard(mut self, checkerboard: bool) -> Self {
        self.checkerboard = checkerboard;
        self
    }

    pub const fn with_zoom(mut self, zoom: f32) -> Self {
        self.zoom = zoom;
        self
    }

    pub const fn with_sampling(mut self, sampling: ImageSampling) -> Self {
        self.sampling = sampling;
        self
    }

    pub const fn with_covers_subtree(mut self, covers_subtree: bool) -> Self {
        self.covers_subtree = covers_subtree;
        self
    }
}

/// Node rendered by a host-registered `SceneGpuRenderer`.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomPassNode {
    pub renderer_id: Arc<str>,
    pub resource: Arc<str>,
    pub revision: u64,
    pub fit: ContentFit,
    pub params: Option<Arc<[f32]>>,
    pub dedicated_pass: bool,
    /// Whether this pass already draws the entire subtree's visual contents.
    pub covers_subtree: bool,
}

impl CustomPassNode {
    pub fn new(
        renderer_id: impl Into<Arc<str>>,
        resource: impl Into<Arc<str>>,
        revision: u64,
    ) -> Self {
        Self {
            renderer_id: renderer_id.into(),
            resource: resource.into(),
            revision,
            fit: ContentFit::Fill,
            params: None,
            dedicated_pass: false,
            covers_subtree: false,
        }
    }

    pub fn renders(&self, renderer_id: &str) -> bool {
        self.renderer_id.as_ref() == renderer_id
    }

    pub const fn with_fit(mut self, fit: ContentFit) -> Self {
        self.fit = fit;
        self
    }

    /// Attaches renderer-defined presentation values, sanitizing non-finite values to `0.0`.
    pub fn with_params(mut self, params: impl IntoIterator<Item = f32>) -> Self {
        self.params = Some(
            params
                .into_iter()
                .map(|value| if value.is_finite() { value } else { 0.0 })
                .collect(),
        );
        self
    }

    pub const fn with_dedicated_pass(mut self, dedicated_pass: bool) -> Self {
        self.dedicated_pass = dedicated_pass;
        self
    }

    pub const fn with_covers_subtree(mut self, covers_subtree: bool) -> Self {
        self.covers_subtree = covers_subtree;
        self
    }

    pub fn param(&self, index: usize) -> Option<f32> {
        self.params
            .as_ref()
            .and_then(|params| params.get(index))
            .copied()
    }
}

/// Backend-neutral typed payload rendered inline inside `SceneWgpuPainter`'s
/// current pass via `InlineGpuRegistry` (`TypeId` dispatch).
pub trait InlineGpuPayload: Any + fmt::Debug + Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn dyn_eq(&self, other: &dyn Any) -> bool;
}

impl<T> InlineGpuPayload for T
where
    T: Any + fmt::Debug + PartialEq + Send + Sync + 'static,
{
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn dyn_eq(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<T>().is_some_and(|rhs| self == rhs)
    }
}

/// Inline GPU draw node carrying an opaque `InlineGpuPayload` dispatched by `TypeId`.
#[derive(Clone)]
pub struct InlineGpuNode {
    pub payload: Arc<dyn InlineGpuPayload>,
    pub ink_bounds: Option<LogicalRect>,
    pub transition_until: Option<Duration>,
    pub theme_dependency: ThemeDependencyMask,
}

impl InlineGpuNode {
    pub fn new<T>(payload: T) -> Self
    where
        T: Any + fmt::Debug + PartialEq + Send + Sync + 'static,
    {
        Self {
            payload: Arc::new(payload),
            ink_bounds: None,
            transition_until: None,
            theme_dependency: ThemeDependencyMask::NONE,
        }
    }

    pub const fn with_ink_bounds(mut self, ink_bounds: Option<LogicalRect>) -> Self {
        self.ink_bounds = ink_bounds;
        self
    }

    pub const fn with_transition_until(mut self, transition_until: Option<Duration>) -> Self {
        self.transition_until = transition_until;
        self
    }

    pub const fn with_theme_dependency(mut self, theme_dependency: ThemeDependencyMask) -> Self {
        self.theme_dependency = theme_dependency;
        self
    }

    pub fn payload_type_id(&self) -> TypeId {
        self.payload.as_any().type_id()
    }

    pub fn downcast_ref<T: 'static>(&self) -> Option<&T> {
        self.payload.as_any().downcast_ref::<T>()
    }
}

impl fmt::Debug for InlineGpuNode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InlineGpuNode")
            .field("payload", &self.payload)
            .field("ink_bounds", &self.ink_bounds)
            .field("transition_until", &self.transition_until)
            .field("theme_dependency", &self.theme_dependency)
            .finish()
    }
}

impl PartialEq for InlineGpuNode {
    fn eq(&self, other: &Self) -> bool {
        self.ink_bounds == other.ink_bounds
            && self.transition_until == other.transition_until
            && self.theme_dependency == other.theme_dependency
            && (Arc::ptr_eq(&self.payload, &other.payload)
                || self.payload.dyn_eq(other.payload.as_any()))
    }
}

/// Typed GPU content declaration on an extracted node or widget paint op.
#[derive(Debug, Clone, PartialEq)]
pub enum SceneGpuNode {
    HostTexture(HostTextureNode),
    CustomPass(CustomPassNode),
    InlineGpu(InlineGpuNode),
}

impl SceneGpuNode {
    pub fn host_texture(slot: impl Into<Arc<str>>) -> Self {
        Self::HostTexture(HostTextureNode::new(slot))
    }

    pub fn custom_pass(
        renderer_id: impl Into<Arc<str>>,
        resource: impl Into<Arc<str>>,
        revision: u64,
    ) -> Self {
        Self::CustomPass(CustomPassNode::new(renderer_id, resource, revision))
    }

    pub fn inline<T>(payload: T) -> Self
    where
        T: Any + fmt::Debug + PartialEq + Send + Sync + 'static,
    {
        Self::InlineGpu(InlineGpuNode::new(payload))
    }

    pub fn is_host_texture(&self) -> bool {
        matches!(self, Self::HostTexture(_))
    }

    pub fn as_host_texture(&self) -> Option<&HostTextureNode> {
        match self {
            Self::HostTexture(node) => Some(node),
            _ => None,
        }
    }

    pub fn as_host_texture_mut(&mut self) -> Option<&mut HostTextureNode> {
        match self {
            Self::HostTexture(node) => Some(node),
            _ => None,
        }
    }

    pub fn as_custom_pass(&self) -> Option<&CustomPassNode> {
        match self {
            Self::CustomPass(node) => Some(node),
            _ => None,
        }
    }

    pub fn as_custom_pass_mut(&mut self) -> Option<&mut CustomPassNode> {
        match self {
            Self::CustomPass(node) => Some(node),
            _ => None,
        }
    }

    pub fn as_inline_gpu(&self) -> Option<&InlineGpuNode> {
        match self {
            Self::InlineGpu(node) => Some(node),
            _ => None,
        }
    }

    pub fn covers_subtree(&self) -> bool {
        match self {
            Self::HostTexture(node) => node.covers_subtree,
            Self::CustomPass(node) => node.covers_subtree,
            Self::InlineGpu(_) => false,
        }
    }

    pub fn ink_bounds(&self) -> Option<LogicalRect> {
        match self {
            Self::InlineGpu(node) => node.ink_bounds,
            Self::HostTexture(_) | Self::CustomPass(_) => None,
        }
    }

    pub fn transition_until(&self) -> Option<Duration> {
        match self {
            Self::InlineGpu(node) => node.transition_until,
            Self::HostTexture(_) | Self::CustomPass(_) => None,
        }
    }

    pub fn theme_dependency(&self) -> ThemeDependencyMask {
        match self {
            Self::InlineGpu(node) => node.theme_dependency,
            Self::HostTexture(_) | Self::CustomPass(_) => ThemeDependencyMask::NONE,
        }
    }

    pub fn is_inline_payload<T: 'static>(&self) -> bool {
        self.as_inline_gpu()
            .is_some_and(|node| node.downcast_ref::<T>().is_some())
    }
}

impl From<HostTextureNode> for SceneGpuNode {
    fn from(node: HostTextureNode) -> Self {
        Self::HostTexture(node)
    }
}

impl From<CustomPassNode> for SceneGpuNode {
    fn from(node: CustomPassNode) -> Self {
        Self::CustomPass(node)
    }
}

impl From<InlineGpuNode> for SceneGpuNode {
    fn from(node: InlineGpuNode) -> Self {
        Self::InlineGpu(node)
    }
}
