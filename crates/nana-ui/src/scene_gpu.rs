use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use nana_gpu::{FrameContext, GpuContext, GpuSubmission, GpuTextureFormat};
use nana_ui_runtime::CustomRenderNode;
use nana_ui_scene::{PrimitiveId, SceneHostTexture, ScenePrimitiveKind, UiScene};

use crate::ScenePresentationProfile;
use crate::gpu_work::GpuWorkSink;
use crate::{LogicalRect, PhysicalRect};

#[derive(Debug, Clone)]
pub struct SceneGpuNode {
    pub id: PrimitiveId,
    pub custom: CustomRenderNode,
    pub opacity: f32,
}

/// Preparation of one node, before any pass is open.
pub struct SceneGpuPrepareContext<'a> {
    pub gpu: &'a GpuContext,
    /// Format of the linear scRGB working destination the node is drawn into
    /// (usually `RGBA16Float` for P3/HDR profiles). A renderer must keep RGB
    /// and alpha premultiplied and leave transfer/gamut conversion to the
    /// host-owned presentation pass.
    pub target_format: GpuTextureFormat,
    /// The linear working target's presentation contract.
    /// The host-owned final transform. Do not apply this transfer or gamut
    /// mapping in a custom shader; write premultiplied linear scRGB instead.
    pub presentation: ScenePresentationProfile,
    pub bounds: LogicalRect,
    pub scale_factor: f32,
    /// Destination size in physical pixels. A change to it invalidates the
    /// painter's prepared batch, so preparation always sees the size its
    /// commands will be encoded against.
    pub dest_size: [u32; 2],
    pub gpu_work: Option<&'a GpuWorkSink>,
}

/// A node that wants a pass of its own ([`SceneGpuRenderer::render`]).
///
/// The destination is the painter's current dest or group target, not the
/// window surface. [`Self::with_pass`] opens a pass on it that loads and
/// keeps what is already drawn, with the viewport on the whole destination
/// and the scissor on the node's clip.
pub struct SceneGpuRenderContext<'a> {
    pub gpu: &'a GpuContext,
    /// Linear scRGB working format; the final surface transform is host-owned.
    pub target_format: GpuTextureFormat,
    /// The host-owned final transform; custom draws remain premultiplied
    /// linear scRGB until the presentation pass.
    pub presentation: ScenePresentationProfile,
    pub bounds: PhysicalRect,
    pub clip: PhysicalRect,
    /// Size of the destination in physical pixels. A dedicated pass covers the
    /// same destination as the main pass, so viewport and scissor math match.
    pub dest_size: [u32; 2],
    pub gpu_work: Option<&'a GpuWorkSink>,
    encoder: &'a mut wgpu::CommandEncoder,
    target: &'a wgpu::TextureView,
}

impl<'a> SceneGpuRenderContext<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        gpu: &'a GpuContext,
        target_format: GpuTextureFormat,
        presentation: ScenePresentationProfile,
        bounds: PhysicalRect,
        clip: PhysicalRect,
        dest_size: [u32; 2],
        gpu_work: Option<&'a GpuWorkSink>,
        encoder: &'a mut wgpu::CommandEncoder,
        target: &'a wgpu::TextureView,
    ) -> Self {
        Self {
            gpu,
            target_format,
            presentation,
            bounds,
            clip,
            dest_size,
            gpu_work,
            encoder,
            target,
        }
    }

    /// Open a pass on the destination for `draw`, closed when it returns.
    pub fn with_pass<R>(
        &mut self,
        label: &'static str,
        draw: impl FnOnce(&mut ScenePass<'_, '_>) -> R,
    ) -> R {
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: self.target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let mut pass = ScenePass::new(&mut pass, self.dest_size);
        pass.restore_viewport();
        pass.set_scissor(self.clip);
        draw(&mut pass)
    }

    /// The frame's encoder, for work [`Self::with_pass`] cannot express.
    /// Record into it; never finish or submit it.
    #[cfg(feature = "wgpu-interop")]
    pub fn wgpu_encoder(&mut self) -> &mut wgpu::CommandEncoder {
        self.encoder
    }

    /// The destination view [`Self::with_pass`] draws into.
    #[cfg(feature = "wgpu-interop")]
    pub fn wgpu_target(&self) -> &wgpu::TextureView {
        self.target
    }
}

/// The painter's open pass on the current destination.
///
/// Renderers that join it must leave the viewport as they found it; the
/// scissor is theirs to set. Recording draws needs the backend pass
/// ([`Self::wgpu`], feature `wgpu-interop`) until Nana has a shader ABI of its
/// own.
pub struct ScenePass<'p, 'e> {
    raw: &'p mut wgpu::RenderPass<'e>,
    dest_size: [u32; 2],
}

impl<'p, 'e> ScenePass<'p, 'e> {
    pub(crate) fn new(raw: &'p mut wgpu::RenderPass<'e>, dest_size: [u32; 2]) -> Self {
        Self { raw, dest_size }
    }

    /// Size of the destination in physical pixels.
    pub fn dest_size(&self) -> [u32; 2] {
        self.dest_size
    }

    /// Scissor to `clip`, clamped to the destination. An empty intersection
    /// scissors everything away.
    pub fn set_scissor(&mut self, clip: PhysicalRect) {
        let [width, height] = self.dest_size;
        let x = clip.x.min(width);
        let y = clip.y.min(height);
        let right = clip.x.saturating_add(clip.width).min(width);
        let bottom = clip.y.saturating_add(clip.height).min(height);
        self.raw
            .set_scissor_rect(x, y, right.saturating_sub(x), bottom.saturating_sub(y));
    }

    /// Viewport on `rect` of the destination, clamped to `dest_size`, full depth range.
    pub fn set_viewport(&mut self, rect: PhysicalRect) {
        let [max_w, max_h] = self.dest_size;
        if max_w == 0 || max_h == 0 {
            return;
        }
        let x = rect.x.min(max_w.saturating_sub(1));
        let y = rect.y.min(max_h.saturating_sub(1));
        let right = rect.x.saturating_add(rect.width).min(max_w);
        let bottom = rect.y.saturating_add(rect.height).min(max_h);
        let w = right
            .saturating_sub(x)
            .max(1)
            .min(max_w.saturating_sub(x).max(1));
        let h = bottom
            .saturating_sub(y)
            .max(1)
            .min(max_h.saturating_sub(y).max(1));
        self.raw
            .set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
    }

    /// Viewport back on the whole destination, as the painter expects it.
    pub fn restore_viewport(&mut self) {
        self.raw.set_viewport(
            0.0,
            0.0,
            self.dest_size[0].max(1) as f32,
            self.dest_size[1].max(1) as f32,
            0.0,
            1.0,
        );
    }

    /// The backend pass.
    #[cfg(feature = "wgpu-interop")]
    pub fn wgpu(&mut self) -> &mut wgpu::RenderPass<'e> {
        self.raw
    }

    pub(crate) fn raw(&mut self) -> &mut wgpu::RenderPass<'e> {
        self.raw
    }
}

/// In-pass encode for a [`SceneGpuRenderer`] that can share the Scene dest.
///
/// `dest_size` is the current dest viewport in physical pixels so implementations
/// can restore it after changing scissor or viewport.
pub struct SceneGpuPassContext<'a> {
    pub gpu: &'a GpuContext,
    pub target_format: GpuTextureFormat,
    /// The host-owned final transform; custom draws remain premultiplied
    /// linear scRGB until the presentation pass.
    pub presentation: ScenePresentationProfile,
    pub bounds: PhysicalRect,
    pub clip: PhysicalRect,
    pub dest_size: [u32; 2],
    pub gpu_work: Option<&'a GpuWorkSink>,
}

/// One node of a contiguous, document-ordered run handed to
/// [`SceneGpuRenderer::draw_batch_in_pass`].
pub struct SceneGpuBatchNode<'a> {
    pub node: &'a SceneGpuNode,
    /// Destination rect in physical pixels, inside the current dest or group
    /// target.
    pub bounds: PhysicalRect,
    /// Physical scissor, already intersected with every ancestor clip. Items in
    /// one run may carry different clips.
    pub clip: PhysicalRect,
}

/// In-pass encode context for a run. `dest_size` is the current dest viewport in
/// physical pixels so implementations can restore it.
pub struct SceneGpuBatchPassContext<'a> {
    pub gpu: &'a GpuContext,
    pub target_format: GpuTextureFormat,
    /// The host-owned final transform; custom draws remain premultiplied
    /// linear scRGB until the presentation pass.
    pub presentation: ScenePresentationProfile,
    pub dest_size: [u32; 2],
    pub gpu_work: Option<&'a GpuWorkSink>,
}

/// Advanced in-pass Scene encode. Prefer [`crate::HostTexture`] /
/// [`crate::GpuTextureView`] for first-time hosts.
///
/// Implementations receive NanaUI's [`GpuContext`] during prepare and the
/// current frame's destination during render. Caches built on the device key
/// on [`GpuContext::generation`]: a replaced device is a new generation. They
/// must not create a second GPU context or submit the frame themselves.
pub trait SceneGpuRenderer: fmt::Debug + Send + Sync + 'static {
    /// Opt into reusing prepared UI commands. Change this version whenever
    /// `prepare` must run again. The default is dynamic; rendering still runs
    /// on every requested frame even when preparation is reused.
    fn preparation_version(&self, _node: &CustomRenderNode) -> Option<u64> {
        None
    }

    /// Version of rendered pixels for retained output reuse, independently of
    /// prepared command reuse. Animated renderers return `None` even when
    /// `preparation_version` is stable. The default preserves the legacy
    /// preparation-version contract for existing retained renderers.
    fn content_version(&self, node: &CustomRenderNode) -> Option<u64> {
        self.preparation_version(node)
    }

    fn prepare(&self, node: &SceneGpuNode, context: SceneGpuPrepareContext<'_>);

    fn render(&self, node: &SceneGpuNode, context: SceneGpuRenderContext<'_>);

    /// Draw into the caller's current pass. Return `true` if this node was encoded.
    ///
    /// The default returns `false`, so the painter ends the main pass and calls
    /// [`Self::render`]. Prefer joining when the renderer can use the dest
    /// sample count and format.
    fn draw_in_pass(
        &self,
        _node: &SceneGpuNode,
        _pass: &mut ScenePass<'_, '_>,
        _context: SceneGpuPassContext<'_>,
    ) -> bool {
        false
    }

    /// Longest run this renderer wants in one [`Self::draw_batch_in_pass`].
    /// `1` (the default) keeps the one-node-per-call path.
    fn batch_capacity(&self) -> usize {
        1
    }

    /// Encode a contiguous, document-ordered run into the caller's pass.
    ///
    /// Returns how many **leading** nodes were encoded. `0` makes the painter
    /// fall back to [`Self::draw_in_pass`] for `nodes[0]`, so an implementation
    /// may encode a prefix — the leading items that share one scissor, say —
    /// and let the painter offer the rest.
    ///
    /// This is not a frame-end batch. The run is a slice of the display list:
    /// any quad, glyph, icon, host texture, backdrop or group boundary between
    /// two nodes ends it, so a node can never be drawn across ordinary UI.
    /// Document order is exactly what it would be without batching; only the
    /// number of draws changes.
    ///
    /// Implementations restore the viewport to `context.dest_size` just as
    /// [`Self::draw_in_pass`] must, and record one draw batch and one draw call
    /// per draw they issue.
    fn draw_batch_in_pass(
        &self,
        _nodes: &[SceneGpuBatchNode<'_>],
        _pass: &mut ScenePass<'_, '_>,
        _context: SceneGpuBatchPassContext<'_>,
    ) -> usize {
        0
    }
}

/// One preparation pass of a [`SceneResourceProducer`], recorded into the
/// host's frame.
pub struct SceneResourceEncodeContext<'a> {
    pub gpu: &'a GpuContext,
    frame: &'a mut FrameContext,
}

impl SceneResourceEncodeContext<'_> {
    /// The host frame this pass records into. Never submit it: the host does,
    /// together with the UI paint.
    pub fn frame(&mut self) -> &mut FrameContext {
        self.frame
    }
}

/// What draws a produced resource this frame: the primitive a
/// [`SceneResourceProducer`] is producing for.
#[derive(Debug, Clone, Copy)]
pub enum SceneResourceUse<'a> {
    /// A host texture samples the slot.
    HostTexture(&'a SceneHostTexture),
    /// A registered renderer draws the node naming the resource.
    Custom(&'a CustomRenderNode),
}

impl<'a> SceneResourceUse<'a> {
    fn of(kind: &'a ScenePrimitiveKind) -> Option<Self> {
        match kind {
            ScenePrimitiveKind::HostTexture { texture, .. } => Some(Self::HostTexture(texture)),
            ScenePrimitiveKind::Custom { node, .. } => Some(Self::Custom(node)),
            _ => None,
        }
    }

    /// The name the producer is registered under.
    pub fn resource(&self) -> &'a Arc<str> {
        match self {
            Self::HostTexture(texture) => &texture.slot,
            Self::Custom(node) => &node.resource,
        }
    }

    /// The node's revision of the resource.
    pub fn revision(&self) -> u64 {
        match self {
            Self::HostTexture(texture) => texture.revision,
            Self::Custom(node) => node.revision,
        }
    }

    fn to_owned(self) -> ProducedFor {
        match self {
            Self::HostTexture(texture) => ProducedFor::HostTexture(texture.clone()),
            Self::Custom(node) => ProducedFor::Custom(node.clone()),
        }
    }
}

/// [`SceneResourceUse`] kept past the scene, for the submission callback.
enum ProducedFor {
    HostTexture(SceneHostTexture),
    Custom(CustomRenderNode),
}

/// Advanced graph-scheduled offscreen on the HostTexture path.
/// Prefer `prepare_window_frame`. Visible frames encode on the Surface encoder
/// and submit with UI paint; hidden ticks encode without a Surface and submit
/// immediately. [`Self::submitted`] means this encode was queued, not that a
/// UI frame sampling it has presented.
pub trait SceneResourceProducer: fmt::Debug + Send + Sync + 'static {
    /// Version of the pixels produced for this resource. Retained presenters
    /// skip production when every referenced producer reports an unchanged
    /// version. Change it whenever `encode` would change the sampled pixels.
    /// The default preserves existing always-changing producer behavior.
    fn preparation_version(&self, _used_by: SceneResourceUse<'_>) -> Option<u64> {
        None
    }

    /// Encode one preparation pass. Returning an error drops this pass without
    /// submission; implementations must not retain a pending submission token
    /// until all fallible encoding work has succeeded.
    fn encode(
        &self,
        used_by: SceneResourceUse<'_>,
        context: SceneResourceEncodeContext<'_>,
    ) -> Result<(), String>;

    fn submitted(&self, _used_by: SceneResourceUse<'_>, _submission: &GpuSubmission) {}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneResourceProduceError {
    pub resource: Arc<str>,
    pub message: String,
}

impl fmt::Display for SceneResourceProduceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "scene resource producer `{}` failed: {}",
            self.resource, self.message
        )
    }
}

impl std::error::Error for SceneResourceProduceError {}

#[derive(Debug, Clone, Default)]
pub struct SceneResourceProducerRegistry {
    producers: HashMap<Arc<str>, Arc<dyn SceneResourceProducer>>,
}

impl SceneResourceProducerRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(
        &mut self,
        resource: impl Into<Arc<str>>,
        producer: Arc<dyn SceneResourceProducer>,
    ) -> Option<Arc<dyn SceneResourceProducer>> {
        self.producers.insert(resource.into(), producer)
    }

    pub fn get(&self, resource: &str) -> Option<Arc<dyn SceneResourceProducer>> {
        self.producers.get(resource).cloned()
    }

    /// Only graph-scheduled, registered producers affect retained output.
    /// The first value distinguishes no production from volatile production;
    /// the second is absent when any referenced producer is unversioned.
    pub(crate) fn retained_revision(&self, scene: &UiScene) -> (bool, Option<u64>) {
        use std::hash::{Hash, Hasher};
        let Ok(plan) = scene.frame_plan() else {
            return (false, None);
        };
        let mut used = false;
        let mut revision = std::collections::hash_map::DefaultHasher::new();
        for id in plan.preparations.iter() {
            let Some(primitive) = scene.primitive(*id) else {
                continue;
            };
            let Some(used_by) = SceneResourceUse::of(&primitive.kind) else {
                continue;
            };
            let Some(producer) = self.producers.get(used_by.resource().as_ref()) else {
                continue;
            };
            used = true;
            let Some(version) = producer.preparation_version(used_by) else {
                return (true, None);
            };
            id.hash(&mut revision);
            // Everything the producer is handed.
            match used_by {
                SceneResourceUse::HostTexture(SceneHostTexture {
                    slot,
                    revision: texture_revision,
                    fit,
                    sampling,
                    checkerboard,
                    zoom,
                }) => {
                    slot.hash(&mut revision);
                    texture_revision.hash(&mut revision);
                    fit.hash(&mut revision);
                    sampling.hash(&mut revision);
                    checkerboard.hash(&mut revision);
                    zoom.to_bits().hash(&mut revision);
                }
                SceneResourceUse::Custom(node) => {
                    node.renderer.hash(&mut revision);
                    node.revision.hash(&mut revision);
                    node.resource.hash(&mut revision);
                    node.fit.hash(&mut revision);
                    node.dedicated_pass.hash(&mut revision);
                    node.checkerboard.hash(&mut revision);
                    node.zoom.to_bits().hash(&mut revision);
                    node.sampling.hash(&mut revision);
                    node.params.is_some().hash(&mut revision);
                    if let Some(params) = &node.params {
                        params.len().hash(&mut revision);
                        for value in params.iter() {
                            value.to_bits().hash(&mut revision);
                        }
                    }
                }
            }
            (Arc::as_ptr(producer) as *const () as usize).hash(&mut revision);
            version.hash(&mut revision);
        }
        (used, Some(if used { revision.finish() } else { 0 }))
    }

    /// Encode preparation into the host frame. No submission happens here.
    /// Drop the frame if this returns an error.
    pub fn encode_scene(
        &self,
        scene: &UiScene,
        frame: &mut FrameContext,
    ) -> Result<PreparedSceneResources, SceneResourceProduceError> {
        let gpu = frame.gpu().clone();
        let plan = scene
            .frame_plan()
            .map_err(|error| SceneResourceProduceError {
                resource: Arc::from("render-graph"),
                message: error.to_string(),
            })?;
        let mut prepared = PreparedSceneResources::default();
        for id in plan.preparations.iter() {
            let Some(primitive) = scene.primitive(*id) else {
                continue;
            };
            let Some(used_by) = SceneResourceUse::of(&primitive.kind) else {
                continue;
            };
            let Some(producer) = self.producers.get(used_by.resource()) else {
                continue;
            };
            producer
                .encode(
                    used_by,
                    SceneResourceEncodeContext {
                        gpu: &gpu,
                        frame: &mut *frame,
                    },
                )
                .map_err(|message| SceneResourceProduceError {
                    resource: used_by.resource().clone(),
                    message,
                })?;
            prepared
                .produced
                .push((used_by.to_owned(), Arc::clone(producer)));
        }
        Ok(prepared)
    }
}

#[derive(Debug, Clone, Default)]
pub struct SceneGpuRendererRegistry {
    renderers: HashMap<Arc<str>, Arc<dyn SceneGpuRenderer>>,
}

impl SceneGpuRendererRegistry {
    /// Preparation identity of only the renderers actually used by this scene.
    /// None means explicitly volatile, rather than an unconditionally active registry.
    pub(crate) fn retained_revision(&self, scene: &UiScene) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let plan = scene.frame_plan().ok()?;
        let mut revision = std::collections::hash_map::DefaultHasher::new();
        for id in plan.custom_nodes.iter() {
            let primitive = scene.primitive(*id)?;
            let ScenePrimitiveKind::Custom { node, .. } = &primitive.kind else {
                continue;
            };
            if let Some(renderer) = self.renderers.get(node.renderer.as_ref()) {
                node.renderer.hash(&mut revision);
                node.revision.hash(&mut revision);
                (Arc::as_ptr(renderer) as *const () as usize).hash(&mut revision);
                renderer.content_version(node)?.hash(&mut revision);
            }
        }
        Some(revision.finish())
    }

    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(
        &mut self,
        name: impl Into<Arc<str>>,
        renderer: Arc<dyn SceneGpuRenderer>,
    ) -> Option<Arc<dyn SceneGpuRenderer>> {
        self.renderers.insert(name.into(), renderer)
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn SceneGpuRenderer>> {
        self.renderers.get(name).cloned()
    }

    pub fn is_empty(&self) -> bool {
        self.renderers.is_empty()
    }
}

/// Submission callbacks for successfully encoded external resources. Dropping
/// this value without `submitted` does not publish successful production.
#[derive(Default)]
pub struct PreparedSceneResources {
    produced: Vec<(ProducedFor, Arc<dyn SceneResourceProducer>)>,
}

impl PreparedSceneResources {
    /// The host queued this encode. Hidden ticks call this without presenting.
    pub fn submitted(self, submission: &GpuSubmission) {
        for (produced, producer) in self.produced {
            let used_by = match &produced {
                ProducedFor::HostTexture(texture) => SceneResourceUse::HostTexture(texture),
                ProducedFor::Custom(node) => SceneResourceUse::Custom(node),
            };
            producer.submitted(used_by, submission);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn producer_parameters_change_the_preparation_key_without_a_version_bump() {
        #[derive(Debug)]
        struct StableProducer;
        impl SceneResourceProducer for StableProducer {
            fn preparation_version(&self, _: SceneResourceUse<'_>) -> Option<u64> {
                Some(1)
            }
            fn encode(
                &self,
                _: SceneResourceUse<'_>,
                _: SceneResourceEncodeContext<'_>,
            ) -> Result<(), String> {
                Ok(())
            }
        }
        let id = nana_ui_runtime::DocumentId::new(1).unwrap();
        let mut document = nana_ui_scene::RuntimeDocument::new(id);
        let mut view = nana_ui_runtime::GpuTextureView::new("source");
        let layout = Arc::make_mut(&mut view.style.layout);
        layout.width = Some(nana_ui_core::LengthSpec::Px(64.0));
        layout.height = Some(nana_ui_core::LengthSpec::Px(48.0));
        let entity = document.context_mut().create_component(id, view).unwrap();
        document
            .flush(
                nana_ui_runtime::LayoutViewport::new(64.0, 48.0),
                &mut crate::NanaTextShaper::default(),
            )
            .unwrap();
        let mut nodes = document
            .context()
            .world()
            .extract_nodes(&[entity.stable_id()]);
        let mut scene = UiScene::new();
        scene.apply_delta(nodes.clone(), []);
        let mut registry = SceneResourceProducerRegistry::new();
        registry.insert("source", Arc::new(StableProducer));
        let first = registry.retained_revision(&scene);
        assert!(first.0 && first.1.is_some());
        let custom = nodes[0].custom_render.as_mut().unwrap();
        let version = custom.revision;
        custom.zoom = 2.0;
        assert_eq!(custom.revision, version);
        scene.apply_delta(nodes, []);
        assert_ne!(registry.retained_revision(&scene), first);
    }

    #[derive(Debug)]
    struct NoopRenderer;

    impl SceneGpuRenderer for NoopRenderer {
        fn prepare(&self, _node: &SceneGpuNode, _context: SceneGpuPrepareContext<'_>) {}

        fn render(&self, _node: &SceneGpuNode, _context: SceneGpuRenderContext<'_>) {}
    }

    #[test]
    fn registry_replaces_renderer_by_stable_name() {
        let mut registry = SceneGpuRendererRegistry::new();
        assert!(registry.insert("live2d", Arc::new(NoopRenderer)).is_none());
        assert!(registry.get("live2d").is_some());
        assert!(registry.insert("live2d", Arc::new(NoopRenderer)).is_some());
    }

    #[test]
    fn retained_custom_revision_tracks_only_used_renderer_versions() {
        use std::sync::atomic::{AtomicU64, Ordering};
        #[derive(Debug)]
        struct Versioned(Arc<AtomicU64>);
        impl SceneGpuRenderer for Versioned {
            fn preparation_version(&self, _: &CustomRenderNode) -> Option<u64> {
                Some(self.0.load(Ordering::Relaxed))
            }
            fn prepare(&self, _: &SceneGpuNode, _: SceneGpuPrepareContext<'_>) {}
            fn render(&self, _: &SceneGpuNode, _: SceneGpuRenderContext<'_>) {}
        }
        let id = nana_ui_runtime::DocumentId::new(1).unwrap();
        let mut document = nana_ui_scene::RuntimeDocument::new(id);
        let mut view = nana_ui_runtime::GpuView::new(7);
        let layout = Arc::make_mut(&mut view.style.layout);
        layout.width = Some(nana_ui_core::LengthSpec::Px(64.0));
        layout.height = Some(nana_ui_core::LengthSpec::Px(48.0));
        document.context_mut().create_component(id, view).unwrap();
        document
            .flush(
                nana_ui_runtime::LayoutViewport::new(64.0, 48.0),
                &mut crate::NanaTextShaper::default(),
            )
            .unwrap();
        let mut registry = SceneGpuRendererRegistry::new();
        let version = Arc::new(AtomicU64::new(1));
        registry.insert("unused", Arc::new(NoopRenderer));
        let empty_revision = registry.retained_revision(&UiScene::new());
        assert!(empty_revision.is_some());
        registry.insert("gpu-view", Arc::new(Versioned(Arc::clone(&version))));
        let first = registry.retained_revision(document.scene()).unwrap();
        assert_eq!(registry.retained_revision(document.scene()), Some(first));
        version.store(2, Ordering::Relaxed);
        assert_ne!(registry.retained_revision(document.scene()), Some(first));
        #[derive(Debug)]
        struct Animated;
        impl SceneGpuRenderer for Animated {
            fn preparation_version(&self, _: &CustomRenderNode) -> Option<u64> {
                Some(1)
            }
            fn content_version(&self, _: &CustomRenderNode) -> Option<u64> {
                None
            }
            fn prepare(&self, _: &SceneGpuNode, _: SceneGpuPrepareContext<'_>) {}
            fn render(&self, _: &SceneGpuNode, _: SceneGpuRenderContext<'_>) {}
        }
        registry.insert("gpu-view", Arc::new(Animated));
        assert_eq!(
            registry.retained_revision(document.scene()),
            None,
            "reusable preparation does not freeze animated retained output"
        );
        registry.insert("gpu-view", Arc::new(NoopRenderer));
        assert_eq!(registry.retained_revision(document.scene()), None);
    }
}
