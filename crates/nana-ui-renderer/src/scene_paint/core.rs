//! SceneWgpuPainter core lifecycle, target resources, and frame orchestration.

use super::*;

#[derive(Clone, Copy, PartialEq)]
pub struct ScenePaintViewport {
    /// Scene dest rect size in logical pixels.
    pub logical_size: [f32; 2],
    /// Full target texture size in physical pixels.
    pub physical_size: [u32; 2],
    pub scale_factor: f32,
    pub scene_origin: [f32; 2],
    /// Logical position of scene (0, 0) on the target.
    pub target_origin: [f32; 2],
    /// Straight linear RGBA used to clear the scene. A theme colour is sRGB
    /// and has to be converted first; the painter premultiplies it for the
    /// internal render target.
    pub clear_color: [f32; 4],
    /// Clear the whole target; otherwise keep existing pixels (`LoadOp::Load`).
    pub clear: bool,
}

/// Per-frame parameters for [`SceneWgpuPainter::paint`].
pub struct PaintRequest<'a> {
    pub scene: &'a UiScene,
    pub frame: &'a mut FrameContext,
    pub target: &'a GpuRenderTarget,
    pub viewport: ScenePaintViewport,
    pub target_id: Option<RenderTargetId>,
    pub options: ScenePaintOptions,
    pub host_textures: Option<&'a HostTextureRegistry>,
    pub gpu_renderers: Option<&'a SceneGpuRendererRegistry>,
}

impl<'a> PaintRequest<'a> {
    pub fn new(
        scene: &'a UiScene,
        frame: &'a mut FrameContext,
        target: &'a GpuRenderTarget,
        viewport: ScenePaintViewport,
    ) -> Self {
        Self {
            scene,
            frame,
            target,
            viewport,
            target_id: None,
            options: ScenePaintOptions::default(),
            host_textures: None,
            gpu_renderers: None,
        }
    }

    pub fn target_id(mut self, target_id: RenderTargetId) -> Self {
        self.target_id = Some(target_id);
        self
    }

    pub fn maybe_target_id(mut self, target_id: Option<RenderTargetId>) -> Self {
        self.target_id = target_id;
        self
    }

    pub fn options(mut self, options: ScenePaintOptions) -> Self {
        self.options = options;
        self
    }

    pub fn host_textures(mut self, host_textures: &'a HostTextureRegistry) -> Self {
        self.host_textures = Some(host_textures);
        self
    }

    pub fn maybe_host_textures(mut self, host_textures: Option<&'a HostTextureRegistry>) -> Self {
        self.host_textures = host_textures;
        self
    }

    pub fn gpu_renderers(mut self, gpu_renderers: &'a SceneGpuRendererRegistry) -> Self {
        self.gpu_renderers = Some(gpu_renderers);
        self
    }

    pub fn maybe_gpu_renderers(
        mut self,
        gpu_renderers: Option<&'a SceneGpuRendererRegistry>,
    ) -> Self {
        self.gpu_renderers = gpu_renderers;
        self
    }
}

/// Summary of how [`SceneWgpuPainter::paint`] executed a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PaintOutcome {
    /// True when the painted frame used a partial-damage sub-rectangle rather
    /// than a full-target redraw (or full-target blit when `options.damage` was
    /// supplied).
    pub used_partial_damage: bool,
    /// True when the stationary retained destination texture was blitted
    /// directly without re-encoding draw passes.
    pub used_cached_dest: bool,
    /// True when the frame rendered directly into the caller's target without
    /// an intermediate retained destination texture.
    pub used_direct_routing: bool,
}

/// What a paint left on its target, for whoever keeps that target's pixels
/// and hands them back for a later frame.
#[derive(Clone, Default)]
pub struct TargetPainted {
    /// The only part of the target the paint wrote, when it left the rest as
    /// it was.
    pub damage: Option<PhysicalRect>,
    /// What the target now shows, when a later frame can be told from it by
    /// damage: pass it back with the next paint onto the same pixels. The
    /// cursor does not know which pixels those are; pairing the two is the
    /// keeper's to get right.
    pub cursor: Option<SurfaceCursor>,
}

/// Paints [`UiScene`]s into the host's targets.
///
/// One painter can serve every presentation profile on its device. What a
/// profile does not change is its core and is shared: the text engine with
/// its shape and raster caches and glyph atlas, the URL images (bucketed by
/// source encoding), the motion resources and every target's retained state,
/// which includes an icon atlas of its own. What a working format changes is
/// a pipeline set, built on first use and kept while the format is painted.
///
/// Targets painted into one frame read the shared glyph atlas and motion
/// buffers when that frame is submitted, so every paint after the first
/// records their uploads in the encoder, behind the passes before it.
/// Shared device/format pipelines, caches, and transient encode scratch for
/// [`SceneWgpuPainter`], separated from `targets` so `paint_recorded` can
/// borrow both disjointly.
pub(super) struct PainterCore {
    pub(super) gpu: GpuContext,
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    /// Surface format. Scene pipelines use `working_format` for wide/HDR
    /// profiles and write the final encoding only in the presentation pass.
    pub(super) format: wgpu::TextureFormat,
    pub(super) working_format: wgpu::TextureFormat,
    pub(super) configured_presentation: ScenePresentationProfile,
    pub(super) presentation: ScenePresentationProfile,
    // The active `PipelineSet` is spread over `quads`, `meshes`, the
    // programs inside `icons` and `text`, `host_textures`, `backdrop` and
    // `charts`; the atlases beside those programs are core.
    pub(super) quads: QuadPipeline,
    pub(super) motion: MotionGpuResources,
    pub(super) meshes: MeshPipeline,
    pub(super) icons: IconPipeline,
    pub(super) text: TextPipeline,
    pub(super) host_textures: GpuTexturePipeline,
    /// `url(...)` images for quads and HostTexture masks alike: a URL both
    /// use is fetched, decoded, uploaded and retained once per painter.
    /// Shared by every target; target-local bindings follow `image_revision`.
    pub(super) url_cache: UrlTextureCache,
    /// Built on the first active `backdrop-filter` this painter draws.
    pub(super) backdrop: Option<BackdropPipeline>,
    /// Built with the other pipeline families, for the dest of this
    /// painter's own profile.
    pub(super) dest_pipelines: Option<dest::DestPipelines>,
    pub(super) inline_gpu: inline_gpu::InlineGpuRegistry,
    pub(super) last_gpu_work: Option<GpuWorkObservation>,
    pub(super) last_gpu_timings: Option<GpuStageTimings>,
    pub(super) last_dest_pass_counts: Option<DestPassCounts>,
    /// The frame the last paint was recorded in. A paint into the same one
    /// copies its shared atlas/motion uploads in order, not ahead of the frame.
    pub(super) last_frame: Option<nana_gpu::FrameId>,
    /// A stroke's points put at its node's origin, reused every stroke.
    pub(super) placed_points: Vec<[f32; 2]>,
    pub(super) encode_scratch: EncodeScratch,
    pub(super) image_revision: u64,
    pub(super) material_revision: u64,
    /// The host's waker, counting into `materials_ready` first; see
    /// [`SceneWgpuPainter::set_material_waker`].
    pub(super) material_waker: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Material pipelines this painter waited for that are ready, and how
    /// many of them it has painted since.
    pub(super) materials_ready: Arc<std::sync::atomic::AtomicU64>,
    pub(super) materials_painted: u64,
    /// Egress for `url(...)` loads of the scenes painted next.
    pub(super) fetch_host: Option<SharedFetchHost>,
}

impl PainterCore {
    pub(super) fn new_target_resources(&self) -> TargetResources {
        TargetResources {
            cache: frame_plan::TargetFrameCache::default(),
            quads: self.quads.new_target(&self.device),
            meshes: self.meshes.new_target(&self.device),
            icons: self.icons.new_target(&self.device),
            text: self.text.new_target(&self.device),
            backdrop: None,
            inline_gpu: inline_gpu::InlineGpuTargetState::default(),
            host_textures: host_texture::GpuTextureTarget::default(),
            clear_rect: dest::ClearRectTarget::default(),
            dest: None,
            painted_demand: Default::default(),
            natural_sizes: Default::default(),
            image_revision: self.image_revision,
            material_revision: self.material_revision,
            policy_epoch: super::material::policy_epoch(),
            bound_fetch_host: None,
        }
    }

    /// Where the resources a batch's draws name stand right now.
    pub(super) fn resource_version(&self) -> ResourceVersion {
        ResourceVersion {
            image: self.image_revision,
            text_placement: self.text.placement_epoch(),
        }
    }

    pub(super) fn adopt_material_waker(&mut self) {
        if let Some(wake) = &self.material_waker {
            self.quads.set_material_waker(Arc::clone(wake));
            self.text.set_material_waker(Arc::clone(wake));
        }
    }

    pub(super) fn refresh_image_resources(&mut self) -> bool {
        // A material compiled since the last paint: the batch drew natively
        // where it now shades, so neither it nor the painted dest is current.
        let ready = self
            .materials_ready
            .load(std::sync::atomic::Ordering::Acquire);
        let materials = ready != self.materials_painted;
        if materials {
            self.materials_painted = ready;
            self.material_revision = self.material_revision.wrapping_add(1);
            self.image_revision = self.image_revision.wrapping_add(1);
        }
        if !self.url_cache.poll() {
            return materials;
        }
        self.image_revision = self.image_revision.wrapping_add(1);
        true
    }
}

pub struct SceneWgpuPainter {
    pub(super) core: PainterCore,
    pub(super) targets: std::collections::HashMap<RenderTargetId, TargetResources>,
    /// The pipeline sets of the working formats not painted right now.
    pub(super) pipeline_sets: std::collections::HashMap<PipelineSetKey, PipelineSet>,
    /// The dest/group pipeline sets of the presentations not painted right now.
    pub(super) dest_pipeline_sets: std::collections::HashMap<
        (wgpu::TextureFormat, ScenePresentationProfile),
        dest::DestPipelines,
    >,
    /// Targets whose retained GPU state was recorded into a frame that was
    /// later dropped instead of submitted; rebuilt before their next paint.
    /// Keyed by [`RenderTargetId`].
    pub(super) retained_targets: RetainedWrites,
    /// The same for [`DEFAULT_TARGET_ID`], in a ledger of its own so no host id
    /// can alias it.
    pub(super) retained_default: RetainedWrites,
    /// Shared atlas/motion uploads copied in a frame's encoder. A dropped
    /// frame invalidates the corresponding CPU upload cache.
    pub(super) retained_shared: RetainedWrites,
    #[cfg(test)]
    pub(super) _test_gpu_guard: Option<crate::test_gpu::GpuTestGuard>,
}

/// How a paint stores its premultiplied pixels. Blending is linear either
/// way; a window compositor, though, reads a surface as `enc(color) * alpha`
/// and shows the linear `enc(color * alpha)` too bright wherever alpha is low.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AlphaEncoding {
    /// `enc(color * alpha)`: for offscreen readers and opaque surfaces.
    #[default]
    Linear,
    /// `enc(color) * alpha`: for a surface a compositor blends. Opaque pixels
    /// match [`Self::Linear`]; a target that is not sRGB keeps that too.
    Gamma,
}

/// Immutable per-paint options replacing global mutable painter setters.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScenePaintOptions {
    pub alpha: AlphaEncoding,
    pub text_aa: Option<SubpixelOrder>,
    pub damage: Option<PhysicalRect>,
    pub presentation: ScenePresentationParameters,
}

/// Lightweight metadata recorded when command 0 (at group depth 0) begins with
/// a pure opaque solid-color `Quad` that can fold into the root clear pass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct OpaqueCoverQuad {
    pub(super) covered_rect: PhysicalRect,
    pub(super) linear_color: [f32; 4],
    pub(super) quad_index: u32,
}

/// Host-owned identity for a window or offscreen presentation target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RenderTargetId(pub u64);

/// Target id behind [`SceneWgpuPainter::paint`]; tracked in
/// [`SceneWgpuPainter::retained_default`] so no caller target id can alias it.
pub(crate) const DEFAULT_TARGET_ID: RenderTargetId = RenderTargetId(u64::MAX);
pub(super) const DEFAULT_TARGET: u64 = 0;
pub(super) const SHARED_ATLAS: u64 = 0;
pub(super) const SHARED_MOTION: u64 = 1;

pub(super) struct TargetResources {
    pub(super) cache: frame_plan::TargetFrameCache,
    pub(super) quads: quad::QuadPipelineTarget,
    pub(super) meshes: mesh::MeshPipelineTarget,
    pub(super) icons: icon::IconPipelineTarget,
    pub(super) text: text::TextPipelineTarget,
    pub(super) backdrop: Option<backdrop::BackdropPipelineTarget>,
    pub(super) inline_gpu: inline_gpu::InlineGpuTargetState,
    pub(super) host_textures: host_texture::GpuTextureTarget,
    pub(super) clear_rect: dest::ClearRectTarget,
    pub(super) dest: Option<DestTarget>,
    pub(super) painted_demand: crate::painted_demand::PaintedChannel,
    pub(super) natural_sizes: natural_sizes::NaturalSizes,
    pub(super) image_revision: u64,
    pub(super) material_revision: u64,
    pub(super) policy_epoch: u64,
    pub(super) bound_fetch_host: Option<SharedFetchHost>,
}

impl TargetResources {
    /// Drop every binding the target built against an image: a quad's URL
    /// image, a mesh's pattern, a host texture's URL mask. The one way they
    /// go when the images they name are no longer the ones to sample,
    /// whether one was published or the document's egress is another.
    pub(super) fn invalidate_image_bindings(&mut self) {
        self.quads.invalidate_image_bindings();
        self.meshes.invalidate_image_bindings();
        GpuTexturePipeline::invalidate_target_image_bindings(&mut self.host_textures);
    }
}

#[derive(Default)]
pub(super) struct EncodeScratch {
    pub(super) commands: Vec<DrawCommand>,
    pub(super) group_stack: Vec<nana_ui_scene::OpacityGroup>,
    pub(super) group_slots: Vec<dest::GroupSlot>,
    pub(super) group_extents: Vec<GroupExtent>,
    pub(super) painter_layers: Vec<nana_ui_runtime::StableNodeId>,
    pub(super) batching: Batching,
    pub(super) clip_dests: Vec<FragmentClip>,
    pub(super) drained_commands: Vec<DrawCommand>,
    pub(super) group_extent_stack: Vec<(u32, GroupExtent)>,
    pub(super) encode_stack: Vec<GroupFrame>,
    pub(super) encode_layer_ready: Vec<bool>,
    pub(super) max_group_depth: usize,
    pub(super) opaque_cover_quad: Option<OpaqueCoverQuad>,
    /// Derived from `commands` and `group_slots` once the build is done.
    pub(super) traits: BatchTraits,
}

impl EncodeScratch {
    pub(super) fn begin_build(&mut self) {
        self.commands.clear();
        self.group_stack.clear();
        self.group_slots.clear();
        self.group_extents.clear();
        self.painter_layers.clear();
        self.batching.clear();
        self.max_group_depth = 0;
        self.opaque_cover_quad = None;
    }
}

#[derive(Clone, Copy)]
pub(super) struct BatchView<'a> {
    pub(super) commands: &'a [DrawCommand],
    pub(super) max_group_depth: usize,
    pub(super) group_slots: &'a [dest::GroupSlot],
    pub(super) opaque_cover_quad: Option<OpaqueCoverQuad>,
    pub(super) traits: &'a BatchTraits,
}

impl<'a> BatchView<'a> {
    /// The batch's host texture draws in list order, found from its traits
    /// rather than by walking the commands between them.
    pub(super) fn host_textures(self) -> impl Iterator<Item = &'a PreparedHostTexture> {
        self.traits
            .host_texture_commands
            .iter()
            .filter_map(move |&index| match self.commands.get(index) {
                Some(DrawCommand::HostTexture(prepared)) => Some(prepared),
                _ => {
                    debug_assert!(false, "batch traits were not derived from these commands");
                    None
                }
            })
    }
}

/// What a [`PipelineSet`] is compiled for: the working format, and whether
/// the `url(...)` textures its bindings name are uploaded as sRGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct PipelineSetKey {
    pub(super) working_format: wgpu::TextureFormat,
    pub(super) srgb_source: bool,
}

impl PipelineSetKey {
    pub(super) fn of(presentation: ScenePresentationProfile) -> Self {
        Self {
            working_format: __framework::format_to_wgpu(presentation.working_format()),
            srgb_source: !presentation.is_direct_linear(),
        }
    }
}

/// Every pipeline family compiled for one working format. Pipelines come
/// from the device's registry, so a second set of a format another painter
/// already built compiles nothing.
pub(super) struct PipelineSet {
    pub(super) quads: QuadPipeline,
    pub(super) meshes: MeshPipeline,
    pub(super) icons: wgpu::RenderPipeline,
    pub(super) text: TextProgram,
    pub(super) host_textures: GpuTexturePipeline,
    pub(super) backdrop: Option<BackdropPipeline>,
    pub(super) inline_gpu: inline_gpu::InlineGpuRegistry,
}

pub(super) struct PreparedBatch {
    /// What the commands were built to show.
    pub(super) key: FrameKey,
    /// The painter resources the commands name; at any other version the
    /// batch is rebuilt.
    pub(super) resource_version: ResourceVersion,
    pub(super) resources: Vec<TextureBindingKey>,
    pub(super) renderers: Vec<(usize, u64)>,
    pub(super) commands: Vec<DrawCommand>,
    pub(super) max_group_depth: usize,
    pub(super) group_slots: Vec<dest::GroupSlot>,
    pub(super) group_extents: Vec<GroupExtent>,
    pub(super) opaque_cover_quad: Option<OpaqueCoverQuad>,
    pub(super) traits: BatchTraits,
}

impl PreparedBatch {
    pub(super) fn view(&self) -> BatchView<'_> {
        BatchView {
            commands: &self.commands,
            max_group_depth: self.max_group_depth,
            group_slots: &self.group_slots,
            opaque_cover_quad: self.opaque_cover_quad,
            traits: &self.traits,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TextureBindingKey {
    pub(super) slot: nana_ui_runtime::TextureSlotName,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) alpha: crate::HostTextureAlphaMode,
}

pub(super) enum DrawCommand {
    Quads {
        range: std::ops::Range<u32>,
        scissor: PhysicalRect,
    },
    Mesh {
        range: MeshRange,
        scissor: PhysicalRect,
    },
    Path {
        range: PathRange,
        scissor: PhysicalRect,
    },
    /// Draw `draw` of an inline GPU payload slot in the current pass.
    InlineGpu {
        type_id: std::any::TypeId,
        slot: u32,
        draw: u32,
        scissor: PhysicalRect,
    },
    /// A painter layer's mask, applied to the open group before it pops.
    PathMask {
        range: PathRange,
        scissor: PhysicalRect,
        mode: nana_ui_scene::LayerMaskMode,
    },
    Text {
        prepared: PreparedText,
        scissor: PhysicalRect,
    },
    Icon {
        first: usize,
        count: usize,
        scissor: PhysicalRect,
    },
    HostTexture(PreparedHostTexture),
    Custom {
        node: SceneGpuNode,
        renderer: Arc<dyn SceneGpuRenderer>,
        bounds: PhysicalRect,
        clip: PhysicalRect,
    },
    Backdrop {
        index: u32,
    },
    PushGroup {
        layer: usize,
        slot: u32,
    },
    PopGroup,
}

/// Runs `$build` on a scoped thread of its own, or right here when no
/// thread can be started (a target without threads, or none left).
macro_rules! beside {
    ($scope:expr, $name:literal, $build:expr) => {
        match std::thread::Builder::new()
            .name($name.into())
            .spawn_scoped($scope, || $build)
        {
            Ok(handle) => Beside::Thread(handle),
            Err(_) => Beside::Built($build),
        }
    };
}

/// A pipeline family being built by [`beside!`].
pub(super) enum Beside<'scope, T> {
    Thread(std::thread::ScopedJoinHandle<'scope, T>),
    Built(T),
}

impl<T> Beside<'_, T> {
    /// The family, re-raising a panic from its thread as this thread's own.
    pub(super) fn join(self) -> T {
        match self {
            Self::Thread(handle) => handle
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Self::Built(value) => value,
        }
    }
}

impl SceneWgpuPainter {
    /// A painter presenting sRGB to targets of `format` on `gpu`
    /// ([`ScenePresentationProfile::sdr`]). Every frame it paints must come
    /// from the same device.
    pub fn try_new(gpu: &GpuContext, format: GpuTextureFormat) -> Result<Self, ScenePaintError> {
        Self::try_new_with_presentation(gpu, ScenePresentationProfile::sdr(format))
    }

    pub fn try_new_with_presentation(
        gpu: &GpuContext,
        presentation: ScenePresentationProfile,
    ) -> Result<Self, ScenePaintError> {
        let presentation = negotiate_presentation_for_gpu(gpu, presentation)?;
        let device = __framework::device(gpu);
        let queue = __framework::queue(gpu);
        let format = __framework::format_to_wgpu(presentation.working_format());
        let policy = gpu.policy();
        // Lazy archive scope: 0 decompressions on warm SharedPipelineRegistry hits,
        // and at most 1 shared decompression across all worker threads when cold.
        #[cfg(target_vendor = "apple")]
        let _msl_scope = msl_precompiled::ArchiveScope::new();
        #[cfg(target_os = "windows")]
        let _dxil_scope = precompiled::ArchiveScope::new();
        #[cfg(not(any(target_vendor = "apple", target_os = "windows")))]
        let _naga_scope = naga_ir::ArchiveScope::new();
        let precompiled = precompiled::runs_on(gpu, device);
        let (quads, meshes, icons, text, host_textures, dest_pipelines) =
            std::thread::scope(|scope| {
                let meshes = beside!(scope, "nana-paint-mesh", {
                    MeshPipeline::try_new_with_policy(device, format, Some(policy), precompiled)
                });
                let icons = beside!(scope, "nana-paint-icon", {
                    IconPipeline::try_new_with_policy(device, format, Some(policy))
                });
                let text = beside!(scope, "nana-paint-text", {
                    (|| -> Result<_, ScenePaintError> {
                        let mut text = TextPipeline::try_new_with_policy(
                            device,
                            queue,
                            format,
                            policy,
                            precompiled,
                        )?;
                        text.try_prewarm_subpixel(device)?;
                        Ok(text)
                    })()
                });
                let dest = beside!(scope, "nana-paint-dest", {
                    dest::DestPipelines::try_new(
                        device,
                        format,
                        __framework::format_to_wgpu(presentation.target_format),
                        presentation,
                        policy,
                    )
                });
                let host_textures = beside!(scope, "nana-paint-host-texture", {
                    GpuTexturePipeline::try_new(device, queue, format, policy, gpu)
                });
                let quads =
                    QuadPipeline::try_new_with_policy(device, format, Some(policy), precompiled);
                (
                    quads,
                    meshes.join(),
                    icons.join(),
                    text.join(),
                    host_textures.join(),
                    dest.join(),
                )
            });
        let quads = quads?;
        let meshes = meshes?;
        let icons = icons?;
        let text = text?;
        let host_textures = host_textures?;
        let dest_pipelines = dest_pipelines?;
        let motion = MotionGpuResources::with_eval_format(
            device,
            quads.motion_layout(),
            eval_format_for_gpu(gpu),
        );
        Ok(Self {
            core: PainterCore {
                gpu: gpu.clone(),
                device: device.clone(),
                queue: queue.clone(),
                format,
                working_format: format,
                configured_presentation: presentation,
                presentation,
                quads,
                motion,
                meshes,
                icons,
                text,
                host_textures,
                url_cache: {
                    let mut cache = UrlTextureCache::default();
                    cache.set_srgb_source(!presentation.is_direct_linear());
                    cache.rebind_device(gpu.generation());
                    cache
                },
                backdrop: None,
                dest_pipelines: Some(dest_pipelines),
                inline_gpu: inline_gpu::InlineGpuRegistry::default_built(),
                last_gpu_work: None,
                last_gpu_timings: None,
                last_dest_pass_counts: None,
                last_frame: None,
                placed_points: Vec::new(),
                encode_scratch: EncodeScratch::default(),
                image_revision: 0,
                material_revision: 0,
                material_waker: None,
                materials_ready: Arc::default(),
                materials_painted: 0,
                fetch_host: None,
            },
            targets: std::collections::HashMap::new(),
            pipeline_sets: std::collections::HashMap::new(),
            dest_pipeline_sets: std::collections::HashMap::new(),
            retained_targets: RetainedWrites::new(),
            retained_default: RetainedWrites::new(),
            retained_shared: RetainedWrites::new(),
            #[cfg(test)]
            _test_gpu_guard: None,
        })
    }

    /// [`Self::try_new`], panicking when the built-in pipelines cannot be
    /// built.
    pub fn new(gpu: &GpuContext, format: GpuTextureFormat) -> Self {
        Self::try_new(gpu, format).expect("built-in scene painter pipelines initialize")
    }

    pub fn new_with_presentation(gpu: &GpuContext, presentation: ScenePresentationProfile) -> Self {
        Self::try_new_with_presentation(gpu, presentation)
            .expect("built-in scene painter pipelines initialize")
    }

    /// Format of the surface/target view passed to [`Self::paint`]. Wide and
    /// HDR profiles may use a different internal [`Self::working_format`].
    pub fn format(&self) -> GpuTextureFormat {
        self.core.configured_presentation.target_format
    }

    /// Format used by Scene primitives and custom GPU nodes while composing.
    /// It is `RGBA16_FLOAT` for wide-gamut/HDR profiles and equals
    /// [`Self::format`] on the ordinary SDR path.
    pub fn working_format(&self) -> GpuTextureFormat {
        __framework::format_from_wgpu(self.core.working_format)
    }

    #[allow(clippy::misnamed_getters)]
    pub fn presentation(&self) -> ScenePresentationProfile {
        self.core.configured_presentation
    }

    /// Paint the next targets for `presentation`. A target keeps the profile
    /// it was first painted with; another profile is another target.
    ///
    /// A profile of the working format in use changes only the final
    /// transfer. One of another format swaps that format's [`PipelineSet`]
    /// in, building it on first use; atlases and caches carry over.
    pub(crate) fn try_select_presentation(
        &mut self,
        presentation: ScenePresentationProfile,
    ) -> Result<(), ScenePaintError> {
        let presentation = negotiate_presentation_for_gpu(&self.core.gpu, presentation)?;
        self.core.configured_presentation = presentation;
        self.try_apply_presentation(presentation)
    }

    #[cfg(test)]
    pub(crate) fn select_presentation(&mut self, presentation: ScenePresentationProfile) {
        self.try_select_presentation(presentation)
            .expect("select presentation pipelines");
    }

    pub(super) fn try_apply_presentation(
        &mut self,
        presentation: ScenePresentationProfile,
    ) -> Result<(), ScenePaintError> {
        let presentation = negotiate_presentation_for_gpu(&self.core.gpu, presentation)?;
        if presentation == self.core.presentation {
            return Ok(());
        }
        let current = PipelineSetKey::of(self.core.presentation);
        let next = PipelineSetKey::of(presentation);
        if next != current {
            let mut set = match self.pipeline_sets.remove(&next) {
                Some(set) => set,
                None => self.try_build_pipeline_set(next.working_format)?,
            };
            self.swap_pipeline_set(&mut set);
            self.pipeline_sets.insert(current, set);
            self.core.adopt_material_waker();
            self.core.format = next.working_format;
            self.core.working_format = next.working_format;
            self.core.url_cache.set_srgb_source(next.srgb_source);
        }
        if self.core.dest_pipelines.as_ref().is_none_or(|dest| {
            dest.working_format() != self.core.format || dest.presentation() != presentation
        }) {
            let next_key = (self.core.format, presentation);
            let next_dest = match self.dest_pipeline_sets.remove(&next_key) {
                Some(cached) => cached,
                None => {
                    let target_format = __framework::format_to_wgpu(presentation.target_format);
                    dest::DestPipelines::try_new(
                        &self.core.device,
                        self.core.format,
                        target_format,
                        presentation,
                        self.core.gpu.policy(),
                    )?
                }
            };
            if let Some(prev) = self.core.dest_pipelines.replace(next_dest) {
                let prev_key = (prev.working_format(), prev.presentation());
                self.dest_pipeline_sets.insert(prev_key, prev);
            }
        }
        self.core.presentation = presentation;
        Ok(())
    }

    pub(super) fn try_sync_effective_presentation(
        &mut self,
        scene: &UiScene,
        viewport: &ScenePaintViewport,
        host_textures: Option<&HostTextureRegistry>,
    ) -> Result<(), ScenePaintError> {
        let effective = self.core.configured_presentation.effective_for_frame(
            scene,
            viewport.clear_color,
            host_textures,
        );
        self.try_apply_presentation(effective)
    }

    /// The pipeline families for targets of `format`, over this painter's
    /// atlases, compiled side by side as [`Self::try_new_with_presentation`] does.
    pub(super) fn try_build_pipeline_set(
        &self,
        format: wgpu::TextureFormat,
    ) -> Result<PipelineSet, ScenePaintError> {
        let device = &self.core.device;
        let queue = &self.core.queue;
        let gpu = &self.core.gpu;
        let policy = gpu.policy();
        let atlas_layout = self.core.text.atlas_layout();
        #[cfg(target_vendor = "apple")]
        let _msl_scope = msl_precompiled::ArchiveScope::new();
        #[cfg(target_os = "windows")]
        let _dxil_scope = precompiled::ArchiveScope::new();
        #[cfg(not(any(target_vendor = "apple", target_os = "windows")))]
        let _naga_scope = naga_ir::ArchiveScope::new();
        let precompiled = precompiled::runs_on(gpu, device);
        let (quads, meshes, icons, text, host_textures) = std::thread::scope(|scope| {
            let meshes = beside!(scope, "nana-paint-mesh", {
                MeshPipeline::try_new_with_policy(device, format, Some(policy), precompiled)
            });
            let text = beside!(scope, "nana-paint-text", {
                TextProgram::try_new(device, format, atlas_layout, policy, precompiled)
            });
            let host_textures = beside!(scope, "nana-paint-host-texture", {
                GpuTexturePipeline::try_new(device, queue, format, policy, gpu)
            });
            let quads =
                QuadPipeline::try_new_with_policy(device, format, Some(policy), precompiled);
            let icons = self
                .core
                .icons
                .try_pipeline_for(device, format, Some(policy));
            (
                quads,
                meshes.join(),
                icons,
                text.join(),
                host_textures.join(),
            )
        });
        Ok(PipelineSet {
            quads: quads?,
            meshes: meshes?,
            icons: icons?,
            text: text?,
            host_textures: host_textures?,
            backdrop: None,
            inline_gpu: inline_gpu::InlineGpuRegistry::default_built(),
        })
    }

    /// Exchange the active pipeline families with `set`.
    pub(super) fn swap_pipeline_set(&mut self, set: &mut PipelineSet) {
        std::mem::swap(&mut self.core.quads, &mut set.quads);
        std::mem::swap(&mut self.core.meshes, &mut set.meshes);
        self.core.icons.swap_pipeline(&mut set.icons);
        self.core.text.swap_program(&mut set.text);
        std::mem::swap(&mut self.core.host_textures, &mut set.host_textures);
        std::mem::swap(&mut self.core.backdrop, &mut set.backdrop);
        std::mem::swap(&mut self.core.inline_gpu, &mut set.inline_gpu);
    }

    /// Keep only the pipeline sets some of `presentations` paints with.
    pub(crate) fn retain_presentations(&mut self, presentations: &[ScenePresentationProfile]) {
        self.pipeline_sets.retain(|key, _| {
            presentations
                .iter()
                .any(|presentation| PipelineSetKey::of(*presentation) == *key)
        });
        self.dest_pipeline_sets.retain(|(working_format, pres), _| {
            presentations.iter().any(|presentation| {
                __framework::format_to_wgpu(presentation.working_format()) == *working_format
                    && presentation == pres
            })
        });
    }

    /// The device this painter records on.
    pub fn gpu(&self) -> &GpuContext {
        &self.core.gpu
    }

    /// Compile skin materials off the painting thread, and call `wake` when
    /// one is ready. Until then the text or surface it shades paints natively;
    /// the next paint after `wake` uses it, and bumps
    /// [`Self::image_revision`] so retained outputs are recorded again.
    ///
    /// Without a waker nothing would paint again for a pipeline compiled in
    /// the background, so a painter without one (offscreen snapshots) compiles
    /// in place, on the frame that first draws the material.
    pub fn set_material_waker(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        let ready = Arc::clone(&self.core.materials_ready);
        self.core.material_waker = Some(Arc::new(move || {
            ready.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            wake();
        }));
        self.core.adopt_material_waker();
    }

    /// Wake the owning event loop when an asynchronous URL image completes.
    pub fn set_image_waker(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        let keyed: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |_| wake());
        self.set_image_update_waker(keyed);
    }

    /// Wake the owning host with the URL/resource key that completed.
    /// Hosts can use this to redraw only targets that reference the resource.
    pub fn set_image_update_waker(&mut self, wake: Arc<dyn Fn(&str) + Send + Sync>) {
        self.core.url_cache.set_wake(wake);
    }

    /// Policy-gated egress for the `http(s)` `url(...)` images of the scenes
    /// painted next. `None` refuses remote images; `data:`, `file:` and jailed
    /// paths are unaffected.
    ///
    /// A shared painter is given each document's host before painting it, and
    /// caches results per host, so no document sees an image another
    /// document's policy admitted. Identity is the `Arc`: pass clones of one
    /// host, or images are refetched on every change.
    pub fn set_resource_fetch_host(&mut self, host: Option<SharedFetchHost>) {
        self.core.url_cache.set_fetch_host(host.clone());
        self.core.fetch_host = host;
    }

    /// The exclusive owner changed egress for every target of this painter.
    /// Cancel the old requests even if no future batch rebuild will trim them.
    pub(crate) fn retire_resource_fetch_host(&mut self, host: &SharedFetchHost) {
        self.core.url_cache.release_fetch_host(host);
    }

    pub fn has_image_updates(&self) -> bool {
        self.core.url_cache.has_updates()
    }

    /// Offscreen hosts can await completion and paint again without polling pixels.
    pub fn has_pending_images(&self) -> bool {
        self.core.url_cache.has_pending()
    }

    /// Drain completed image resources before deciding whether a retained
    /// target can be reused. Polling only while painting would leave a static
    /// target permanently displaying its pre-decode pixels.
    pub(crate) fn refresh_image_resources(&mut self) -> bool {
        self.core.refresh_image_resources()
    }

    /// Completion generation, used by layered snapshot hosts to repaint earlier layers.
    pub fn image_revision(&self) -> u64 {
        self.core.image_revision
    }

    /// Detach the retained [`UrlTextureCache`] across device replacement so
    /// decoded CPU sources and natural sizes survive onto the new device.
    pub(crate) fn take_url_cache(&mut self) -> UrlTextureCache {
        std::mem::take(&mut self.core.url_cache)
    }

    /// Restore a retained [`UrlTextureCache`] onto this painter's device,
    /// dropping any stale GPU views and queuing recovery from CPU sources.
    pub(crate) fn restore_url_cache(&mut self, mut cache: UrlTextureCache) {
        cache.set_srgb_source(!self.core.presentation.is_direct_linear());
        cache.set_fetch_host(self.core.fetch_host.clone());
        cache.rebind_device(self.core.gpu.generation());
        self.core.url_cache = cache;
        self.core.image_revision = self.core.image_revision.wrapping_add(1);
    }

    /// Development/devtools hook to explicitly invalidate a local image URL
    /// without steady-state filesystem polling.
    pub fn invalidate_local_url(&mut self, url: &str) -> bool {
        if self.core.url_cache.invalidate_url(url) {
            self.core.image_revision = self.core.image_revision.wrapping_add(1);
            true
        } else {
            false
        }
    }

    /// The natural sizes of `url(...)` content images that `target` drew
    /// since the last call (`None` is the target of [`Self::paint`]): an
    /// image it started showing or that decoded at another size, and one it
    /// drew into a box with no area yet. A box whose width or height is auto
    /// takes that size once the document has it.
    ///
    /// Take them after presenting and hand them to the document painted, with
    /// [`commit_image_natural_sizes`]; the built-in host does. Painting never
    /// writes the document. Nothing new costs nothing.
    pub fn take_image_natural_sizes(
        &mut self,
        target: Option<RenderTargetId>,
    ) -> Vec<ImageNaturalSize> {
        let key = target.unwrap_or(DEFAULT_TARGET_ID);
        self.targets
            .get_mut(&key)
            .map(|state| state.natural_sizes.take())
            .unwrap_or_default()
    }

    /// GPU counters from the last `paint` that encoded a real command buffer.
    /// `None` if this painter has not encoded, or the last `paint` was skipped.
    pub fn last_gpu_work(&self) -> Option<GpuWorkObservation> {
        self.core.last_gpu_work
    }

    /// Descriptor upload counters from the last encoded `paint`. Steady
    /// timestamp frames keep `motion_descriptors_uploaded` at zero.
    pub fn last_motion_work(&self) -> nana_ui_core::MotionWorkCounters {
        self.core.motion.last_work()
    }

    /// Batch / upload / encode timings from the last encoded `paint`. Submit is
    /// filled only after the host calls [`Self::record_submit`].
    pub fn last_gpu_timings(&self) -> Option<GpuStageTimings> {
        self.core.last_gpu_timings
    }
}

impl SceneWgpuPainter {
    /// Text shape-cache counters from the last `paint`: (hits, misses,
    /// evictions). Tests use this to pin the reshaping-skip contract.
    pub fn text_shape_cache_stats(&self) -> (usize, usize, usize) {
        self.core.text.shape_cache_stats()
    }

    /// Native glyph renderer counters: resolve, raster cache, atlas, upload
    /// and draw. Tests pin the cache and atlas contracts through these.
    ///
    /// Summed over every render target this painter serves, so a second
    /// window painted through [`Self::paint`] with a `target_id` counts too.
    pub fn text_glyph_counters(&self) -> TextGlyphCounters {
        self.core
            .text
            .glyph_counters_across(self.targets.values().map(|state| &state.text))
    }

    /// What the icon atlases and the URL texture cache hold, beside the
    /// glyph atlas of [`Self::text_glyph_counters`]. Summed the same way.
    pub fn resource_counters(&self) -> ScenePainterResourceCounters {
        let (icon_atlases, icon_atlas_bytes) =
            IconPipeline::atlas_counters_across(self.targets.values().map(|state| &state.icons));
        let url = self.core.url_cache.counters();
        let (path_meshes, path_mesh_bytes) = self
            .targets
            .values()
            .map(|state| state.meshes.path_counters())
            .fold((0, 0), |(meshes, bytes), (m, b)| (meshes + m, bytes + b));
        ScenePainterResourceCounters {
            icon_atlases,
            icon_atlas_bytes,
            url_textures: url.textures,
            url_texture_gpu_bytes: url.gpu_bytes,
            url_texture_cpu_bytes: url.cpu_bytes,
            url_pending: url.pending,
            path_meshes,
            path_mesh_bytes,
        }
    }

    /// Render targets with retained state, and pipeline sets kept for
    /// profiles other than the selected one.
    #[cfg(test)]
    pub(crate) fn retained_shape(&self) -> (usize, usize) {
        let named = self
            .targets
            .keys()
            .filter(|id| **id != DEFAULT_TARGET_ID)
            .count();
        (named, self.pipeline_sets.len())
    }

    /// Replace the glyph atlas with one `page_edge` page within
    /// `byte_budget`, for tests that need eviction within a few labels.
    #[cfg(test)]
    pub(crate) fn use_small_text_atlas(&mut self, page_edge: u32, byte_budget: usize) {
        self.core.text = TextPipeline::with_atlas_budget(
            &self.core.device,
            self.core.working_format,
            page_edge,
            byte_budget,
            self.core.gpu.policy(),
        );
        let core = &mut self.core;
        for state in self.targets.values_mut() {
            state.text = core.text.new_target(&core.device);
            state.cache.invalidate_all();
        }
    }

    /// Record the submit of the frame this painter last encoded into.
    pub fn record_submit(&mut self, submission: &GpuSubmission) {
        if let Some(timings) = &mut self.core.last_gpu_timings {
            timings.submit = timings.submit.saturating_add(submission.cpu_duration());
        }
    }

    /// Release target-owned textures when a host closes a window or viewport.
    ///
    /// A fetch host no remaining target uses goes with it, cancelling its
    /// image requests now: URL caches only expire entries on frames that
    /// rebuild a batch, which static windows never do.
    pub fn remove_target(&mut self, id: RenderTargetId) {
        let Some(state) = self.targets.remove(&id) else {
            return;
        };
        self.core.url_cache.retire_demand(state.painted_demand.id());
        self.core.text.close_target(state.text);
        let Some(host) = state.bound_fetch_host else {
            return;
        };
        let closed = egress_of(Some(&host));
        if self
            .targets
            .values()
            .any(|state| egress_of(state.bound_fetch_host.as_ref()) == closed)
        {
            return;
        }
        if egress_of(self.core.fetch_host.as_ref()) == closed {
            self.set_resource_fetch_host(None);
        }
        self.core.url_cache.release_fetch_host(&host);
    }

    /// Encode a [`PaintRequest`] into `request.frame`, drawing `request.scene`
    /// into `request.target`.
    ///
    /// When `request.target_id` is `Some(id)`, the target keeps isolated
    /// retained caches while sharing device pipelines/caches; `None` uses the
    /// default target slot. Targets may share one frame; a painter records into
    /// one frame at a time and the host submits or drops it before painting
    /// into the next, because frames submitted out of order would land one's
    /// glyph-atlas writes under another's passes.
    ///
    /// The painter keeps geometry on the GPU between frames and records part
    /// of each frame's writes to it as copies in the frame's encoder — text
    /// blocks and the text draw order (#224) — then treats them as done. A
    /// frame dropped instead of submitted rolls that back: the next paint of
    /// the target rebuilds it. Painting a target again while an earlier frame
    /// that painted it is still unsubmitted is refused with
    /// [`ScenePaintError::TargetInFlight`], since the two could be submitted
    /// out of order. On `Err` nothing was recorded.
    pub fn paint(&mut self, request: PaintRequest<'_>) -> Result<PaintOutcome, ScenePaintError> {
        self.paint_onto(request, None).map(|(outcome, _)| outcome)
    }

    /// [`Self::paint`] onto a target that kept its pixels: `held` is what
    /// the painter said that target showed when it was last painted, from
    /// the [`TargetPainted`] of that paint, and lets this one write only
    /// what has changed since. The answer says what was written and what
    /// the target shows now. `ScenePaintOptions::damage` is for a caller
    /// that works the rect out itself, and wins when both are given.
    pub(crate) fn paint_onto(
        &mut self,
        request: PaintRequest<'_>,
        held: Option<&SurfaceCursor>,
    ) -> Result<(PaintOutcome, TargetPainted), ScenePaintError> {
        let PaintRequest {
            scene,
            frame,
            target,
            viewport,
            target_id,
            options,
            host_textures,
            gpu_renderers,
        } = request;
        self.begin_frame(target_id, frame, target)?;
        self.try_sync_effective_presentation(scene, &viewport, host_textures)?;
        let resolved_id = target_id.unwrap_or(DEFAULT_TARGET_ID);
        let link = crate::gpu_work::FrameLink::of(frame);
        let result = self.paint_recorded(
            resolved_id,
            scene,
            __framework::encoder(frame),
            __framework::target_view(target),
            viewport,
            options,
            host_textures,
            gpu_renderers,
            held,
            Some(link),
        );
        self.record_ordered_shared_writes(frame);
        if result.is_ok() {
            if let Some(state) = self.targets.get(&resolved_id) {
                GpuTexturePipeline::keep_alive_until_complete(&state.host_textures, frame);
            }
            match target_id {
                Some(id) => frame.record_retained_writes(&self.retained_targets, id.0),
                None => frame.record_retained_writes(&self.retained_default, DEFAULT_TARGET),
            }
        }
        result
    }

    /// Refuse a frame or target from another device, refuse to record on top
    /// of writes an unsubmitted frame still holds, and rebuild targets whose
    /// retained writes were rolled back by a dropped frame. `None` is the
    /// default target slot behind [`Self::paint`].
    pub(super) fn begin_frame(
        &mut self,
        target_id: Option<RenderTargetId>,
        frame: &FrameContext,
        target: &GpuRenderTarget,
    ) -> Result<(), ScenePaintError> {
        // A rejected frame must not report a previous target's successful work.
        self.core.last_gpu_work = None;
        self.core.last_gpu_timings = None;
        self.core.last_dest_pass_counts = None;
        let expected = self.core.gpu.generation();
        for found in [frame.generation(), target.generation()] {
            if found != expected {
                return Err(ScenePaintError::DeviceMismatch { expected, found });
            }
        }
        // Before the drain: a frame dropped on another thread in between
        // releases the key and records its rollback in one step, so checking
        // in this order never paints over a rollback the drain missed.
        let in_flight = match target_id {
            Some(id) => self.retained_targets.in_flight(id.0, frame.id()),
            None => self.retained_default.in_flight(DEFAULT_TARGET, frame.id()),
        };
        if in_flight {
            return Err(ScenePaintError::TargetInFlight(target_id));
        }
        if self.retained_shared.has_rolled_back() {
            self.retained_shared.drain_rolled_back(|key| match key {
                SHARED_ATLAS => self.core.text.forget_atlas_placements(),
                SHARED_MOTION => self.core.motion.invalidate_uploads(),
                _ => unreachable!("shared upload ledger key"),
            });
        }
        // Atlas/motion buffers are shared by every target, and this frame's
        // queue writes land ahead of every pass; see `text/upload.rs`.
        let follows = self.core.last_frame == Some(frame.id());
        self.core.last_frame = Some(frame.id());
        self.core.text.set_follows_in_frame(follows);
        self.core.motion.set_follows_in_frame(follows);
        if self.retained_default.has_rolled_back() {
            self.retained_default.drain_rolled_back(|_| {});
            if let Some(state) = self.targets.remove(&DEFAULT_TARGET_ID) {
                self.core.text.close_target(state.text);
            }
        }
        if self.retained_targets.has_rolled_back() {
            let mut rolled_back = Vec::new();
            self.retained_targets
                .drain_rolled_back(|key| rolled_back.push(RenderTargetId(key)));
            for id in rolled_back {
                // Not `remove_target`: the window is still open, so its fetch
                // host and image caches stay.
                if let Some(state) = self.targets.remove(&id) {
                    self.core.text.close_target(state.text);
                }
            }
        }
        Ok(())
    }

    /// Recorded whether or not the paint succeeded: the copies are in the
    /// frame's encoder either way, and a frame that is dropped loses them.
    pub(super) fn record_ordered_shared_writes(&mut self, frame: &mut FrameContext) {
        if self.core.text.take_ordered_flush() {
            frame.record_retained_writes(&self.retained_shared, SHARED_ATLAS);
        }
        if self.core.motion.take_ordered_uploads() {
            frame.record_retained_writes(&self.retained_shared, SHARED_MOTION);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_recorded(
        &mut self,
        id: RenderTargetId,
        scene: &UiScene,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport: ScenePaintViewport,
        options: ScenePaintOptions,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
        held: Option<&SurfaceCursor>,
        frame: Option<crate::gpu_work::FrameLink>,
    ) -> Result<(PaintOutcome, TargetPainted), ScenePaintError> {
        let presentation_parameters = options.presentation.normalized();
        let motion_live = scene.compositor_gpu_motion_active();
        let glyph_live = scene.glyph_presentation_live();
        let gpu_payload_live = scene.gpu_payload_live();
        let gpu_motion_live = motion_live || glyph_live || gpu_payload_live;
        // Where every host texture slot stands, read before this frame
        // resolves or samples any of them: a producer that publishes while
        // the frame is painted is then damage to the next one, never missed.
        // A frame the GPU is moving leaves no cursor to keep them in.
        let mut slot_revisions = std::collections::HashMap::new();
        if !gpu_motion_live && let Some(host_textures) = host_textures {
            host_textures.snapshot_damage_revisions(&mut slot_revisions);
        }
        let core = &mut self.core;
        // A rejected frame must not report a previous target's successful work.
        core.last_gpu_work = None;
        core.last_gpu_timings = None;
        core.last_dest_pass_counts = None;
        core.refresh_image_resources();
        let target_res = self
            .targets
            .entry(id)
            .or_insert_with(|| core.new_target_resources());
        if target_res.image_revision != core.image_revision {
            target_res.image_revision = core.image_revision;
            target_res.cache.invalidate_pixels();
            target_res.invalidate_image_bindings();
        }
        if target_res.material_revision != core.material_revision {
            target_res.material_revision = core.material_revision;
            target_res.cache.invalidate_all();
        }
        let policy_epoch = super::material::policy_epoch();
        if target_res.policy_epoch != policy_epoch {
            target_res.policy_epoch = policy_epoch;
            target_res.cache.invalidate_all();
        }
        if super::material::has_policy()
            && (core
                .quads
                .has_uncompiled_admitted_materials(&target_res.quads)
                || core.text.has_admission_mismatch())
        {
            target_res.cache.invalidate_all();
        }
        // URL bindings and a cached dest are keyed by URL alone, so ones built
        // through another document's egress must not be reused under this one.
        if egress_of(core.fetch_host.as_ref()) != egress_of(target_res.bound_fetch_host.as_ref()) {
            target_res.bound_fetch_host = core.fetch_host.clone();
            target_res.cache.invalidate_all();
            target_res.invalidate_image_bindings();
        }
        target_res.text.set_subpixel(&core.device, options.text_aa);
        let corner_exponent = scene.corner_shape().exponent();
        let resolved = validate_scene(scene, host_textures, gpu_renderers, core.gpu.generation())?;
        if viewport.physical_size[0] == 0 || viewport.physical_size[1] == 0 {
            core.last_gpu_work = None;
            core.last_gpu_timings = None;
            core.last_dest_pass_counts = None;
            target_res.cache.invalidate_pixels();
            // Nothing of this target is visible: withdraw its demand.
            target_res.painted_demand.begin();
            target_res.painted_demand.commit(host_textures);
            core.url_cache.retire_demand(target_res.painted_demand.id());
            return Ok((PaintOutcome::default(), TargetPainted::default()));
        }

        let key = FrameKey::new(
            scene,
            TargetConfig::new(core.presentation, viewport, options.alpha, options.text_aa),
        );
        let scale = frame_key::paint_scale(&viewport);
        let dest_physical = key.config.size;
        let blit_origin = [
            viewport.target_origin[0] * scale,
            viewport.target_origin[1] * scale,
        ];
        let origin = PaintOrigin::new(paint_origin([0.0, 0.0], viewport.scene_origin), scale);
        let viewport_clip = LogicalRect::viewport([0.0, 0.0], viewport.logical_size);
        let gpu_work = GpuWorkSink::with_frame(&core.gpu, frame);
        let clear_color = normalize_clear_color(viewport.clear_color);
        let clear = wgpu::Color {
            r: (clear_color[0] * clear_color[3]) as f64,
            g: (clear_color[1] * clear_color[3]) as f64,
            b: (clear_color[2] * clear_color[3]) as f64,
            a: clear_color[3] as f64,
        };
        let surface_clear = core.presentation.surface_clear_with_parameters(
            clear_color,
            options.alpha,
            presentation_parameters,
        );
        let frame_params = frame_plan::FrameParams {
            viewport,
            options,
            presentation_parameters,
            scale,
            dest_physical,
            blit_origin,
            origin,
            viewport_clip,
            corner_exponent,
            clear_color,
            clear,
            surface_clear,
            key,
            motion_live,
            glyph_live,
            gpu_payload_live,
            gpu_motion_live,
        };
        core.text.write_motion(
            &mut target_res.text,
            &core.queue,
            scene.motion_gpu_now(),
            Some(&gpu_work),
        );
        if let Some(painted) = frame_plan::try_blit_cached_dest(
            core,
            target_res,
            scene,
            host_textures,
            encoder,
            target,
            &frame_params,
            held,
            &gpu_work,
        ) {
            let outcome = PaintOutcome {
                used_partial_damage: painted.damage.is_some(),
                used_cached_dest: true,
                used_direct_routing: false,
            };
            return Ok((outcome, painted));
        }

        let prepared = frame_plan::prepare_or_reuse_batch(
            core,
            target_res,
            scene,
            encoder,
            &frame_params,
            &resolved,
            host_textures,
            gpu_renderers,
            &gpu_work,
        )?;
        let encode_started = Instant::now();
        let mut plan = frame_plan::plan_frame_execution(
            core,
            target_res,
            scene,
            host_textures,
            target,
            &frame_params,
            held,
            prepared.reused,
            &gpu_work,
        )?;
        frame_plan::encode_frame(
            core,
            target_res,
            scene,
            encoder,
            target,
            &frame_params,
            prepared.reused,
            &mut plan,
            &gpu_work,
        );
        let encode_duration = encode_started.elapsed();
        let outcome = plan.outcome();
        let damage = plan.target_damage();
        let cursor = frame_plan::commit_frame_cache(
            core,
            target_res,
            &frame_params,
            prepared,
            resolved,
            plan,
            slot_revisions,
            encode_duration,
            &gpu_work,
        );
        Ok((outcome, TargetPainted { damage, cursor }))
    }
}

/// Painter tests record into encoders and targets of the shared test device
/// directly; the frame contract has tests of its own.
#[cfg(test)]
impl SceneWgpuPainter {
    pub(crate) fn for_test(format: wgpu::TextureFormat) -> Self {
        let guard = crate::test_gpu::lock();
        // Raw linear: the pixel tests compare the linear bytes they painted.
        let mut painter = Self::new_with_presentation(
            &crate::test_gpu::context(),
            ScenePresentationProfile::raw_linear(__framework::format_from_wgpu(format)),
        );
        painter._test_gpu_guard = Some(guard);
        painter
    }

    pub(crate) fn paint_encoder(
        &mut self,
        scene: &UiScene,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport: ScenePaintViewport,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) -> Result<PaintOutcome, ScenePaintError> {
        self.paint_encoder_with_options(
            scene,
            encoder,
            target,
            viewport,
            ScenePaintOptions::default(),
            host_textures,
            gpu_renderers,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_encoder_with_options(
        &mut self,
        scene: &UiScene,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport: ScenePaintViewport,
        options: ScenePaintOptions,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) -> Result<PaintOutcome, ScenePaintError> {
        self.paint_encoder_onto(
            scene,
            encoder,
            target,
            viewport,
            options,
            host_textures,
            gpu_renderers,
            None,
        )
        .map(|(outcome, _)| outcome)
    }

    /// As [`Self::paint_onto`], for the default target and into an encoder
    /// of the caller's own.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_encoder_onto(
        &mut self,
        scene: &UiScene,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport: ScenePaintViewport,
        options: ScenePaintOptions,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
        held: Option<&SurfaceCursor>,
    ) -> Result<(PaintOutcome, TargetPainted), ScenePaintError> {
        self.paint_target_encoder_onto(
            DEFAULT_TARGET_ID,
            scene,
            encoder,
            target,
            viewport,
            options,
            host_textures,
            gpu_renderers,
            held,
        )
    }

    /// An encoder of the caller's own is submitted on its own: its queue
    /// writes land ahead of its passes alone, as the first paint's do.
    pub(super) fn outside_frames(&mut self) {
        self.core.last_frame = None;
        self.core.text.set_follows_in_frame(false);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_target_encoder(
        &mut self,
        id: RenderTargetId,
        scene: &UiScene,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport: ScenePaintViewport,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) -> Result<PaintOutcome, ScenePaintError> {
        self.paint_target_encoder_with_options(
            id,
            scene,
            encoder,
            target,
            viewport,
            ScenePaintOptions::default(),
            host_textures,
            gpu_renderers,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_target_encoder_with_options(
        &mut self,
        id: RenderTargetId,
        scene: &UiScene,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport: ScenePaintViewport,
        options: ScenePaintOptions,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
    ) -> Result<PaintOutcome, ScenePaintError> {
        self.paint_target_encoder_onto(
            id,
            scene,
            encoder,
            target,
            viewport,
            options,
            host_textures,
            gpu_renderers,
            None,
        )
        .map(|(outcome, _)| outcome)
    }

    /// As [`Self::paint_onto`], for the target `id` and into an encoder of
    /// the caller's own.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_target_encoder_onto(
        &mut self,
        id: RenderTargetId,
        scene: &UiScene,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport: ScenePaintViewport,
        options: ScenePaintOptions,
        host_textures: Option<&HostTextureRegistry>,
        gpu_renderers: Option<&SceneGpuRendererRegistry>,
        held: Option<&SurfaceCursor>,
    ) -> Result<(PaintOutcome, TargetPainted), ScenePaintError> {
        self.outside_frames();
        self.try_sync_effective_presentation(scene, &viewport, host_textures)?;
        self.paint_recorded(
            id,
            scene,
            encoder,
            target,
            viewport,
            options,
            host_textures,
            gpu_renderers,
            held,
            None,
        )
    }

    pub(super) fn default_target(&self) -> Option<&TargetResources> {
        self.targets.get(&DEFAULT_TARGET_ID)
    }

    pub(super) fn default_target_mut(&mut self) -> &mut TargetResources {
        let core = &self.core;
        self.targets
            .entry(DEFAULT_TARGET_ID)
            .or_insert_with(|| core.new_target_resources())
    }
}
