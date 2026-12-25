//! WGPU scene painter, output pipeline, and GPU program host for NanaUI.

#![recursion_limit = "256"]

#[doc(hidden)]
pub mod __framework;
pub mod default_gpu_view;
pub mod font_face_ingest;
pub mod frame_binding;
pub mod gpu_adapter;
pub mod gpu_raw;
pub mod gpu_texture;
pub mod gpu_view;
pub mod gpu_work;
pub mod headless;
mod host_diagnostics;
pub mod native_content;
pub mod output;
#[cfg(feature = "packaged-resources")]
pub mod packaged_resources;
pub mod painted_demand;
pub mod presentation;
pub mod runtime_host;
pub mod scene_gpu;
pub mod scene_paint;
pub mod startup;
pub mod surface_bootstrap;
pub mod surface_profile;
#[cfg(test)]
mod test_gpu;
pub mod window_service;

pub use default_gpu_view::{DefaultGpuViewRenderer, default_scene_gpu_renderers};
pub use font_face_ingest::{
    HostFontFaceSpec, drain_world_font_faces, ingest_font_face_rules, ingest_host_font_faces,
};
pub use frame_binding::{FrameBinding, MediaFrame, MediaSampleOutcome, MediaTimestamp};
pub use gpu_adapter::{
    GpuAdapterChoice, GpuAdapterId, GpuAdapterInfo, GpuAdapterSelection, GpuPowerPreference,
};
pub use gpu_texture::{
    HostTexture, HostTextureAlphaMode, HostTextureBinding, HostTextureRegistry,
    HostTextureRgba8Format, TextureSlot, TextureSubscription,
};
pub use gpu_view::RenderSlot;
pub use gpu_work::{CompositionWork, GpuStageTimings, GpuWorkObservation, GpuWorkSink};
pub use nana_frame_exchange::{
    self as frame_exchange, CopyOutcome, DEFAULT_CAPACITY, FrameAlphaMode, FrameColorMetadata,
    FrameColorPrimaries, FrameColorRange, FrameCommit, FrameExchange, FrameExchangeStats,
    FrameInbox, FrameLease, FrameLinearUnit, FrameToken, FrameTransferFunction,
};
pub use nana_gpu::{
    DeviceGeneration, FrameContext, FrameId, GpuBackend, GpuCapabilities, GpuCapability,
    GpuCapabilityOutcome, GpuContext, GpuDeviceLost, GpuDeviceType, GpuError, GpuFeatureSet,
    GpuLimits, GpuLossReason, GpuRenderTarget, GpuResourceGroup, GpuResourceLayout, GpuSubmission,
    GpuTexture, GpuTextureDescriptor, GpuTextureFormat, GpuTextureRegion, GpuTextureUsages,
    LogicalBinding, LogicalBindingType, LogicalResource, PipelineCacheKey, PipelineCacheLoad,
    PipelineCacheRefusal, PipelineCacheStore, ResourceBinding, ResourceClass, ResourceSet,
    ResourceTable, RetainedWrites, ShaderInterface, ShaderStage, VertexAttribute,
};
#[cfg(all(windows, feature = "native-export"))]
pub use nana_gpu::{
    NATIVE_EXPORT_FORMAT, NATIVE_EXPORT_SLOTS, NativeExportDeferral, NativeExportError,
    NativeExportOutcome, NativeExportPool, NativeExportRetirement, NativeFrameToken,
    StagedNativeFrame,
};
#[cfg(feature = "wgpu-interop")]
pub use nana_gpu::{WgpuInterop, wgpu};
#[cfg(feature = "bundled-fonts")]
pub use nana_ui_headless::use_hermetic_fonts;
pub use nana_ui_headless::{
    DocumentAccessError, NanaTextShaper, RuntimeAnimationClock, RuntimeDocument, RuntimeFrameUpdate,
};
pub use nana_ui_platform::SurfacePresentationPolicy;
pub use native_content::{NativeContentRegion, NativeContentWork, native_content_regions};
pub use output::{
    DocumentFrame, EmbeddedBindError, EmbeddedFrameBinding, EmbeddedInputMapping,
    EmbeddedMetadataError, EmbeddedOutputMetadata, EmbeddedSurfaceNode, ExternalFrame,
    ExternalRenderOutcome, ExternalSurface, ExternalSurfaceConfig, ExternalSurfaceError,
    MediaSampler, OutputProvenance, OutputSurfaceId, OutputWorkObservation, OverlayAdapterError,
    OverlayAdapterState, OverlayFramePlan, OverlayHostAdapter, OverlayRelease, OverlayTransport,
    OverlayTransportError, PresentationDriver, PresentationError, PresentationFrameTime,
    PresentationWork, WINDOW_OUTPUT_FORMAT, WINDOW_OUTPUT_HIDDEN_FPS, WindowOutputAlpha,
    WindowOutputConfig, WindowOutputExport, WindowOutputExtent, WindowOutputFit, WindowOutputFrame,
    WindowOutputLease, WindowOutputStatus,
};
#[cfg(feature = "packaged-resources")]
pub use packaged_resources::{ResourcePackOptions, SELF_CHECK_ENV};
pub use presentation::{
    GpuBackendPolicy, ResolvedWindowPresentation, SurfaceAlphaMode, SurfaceTargetFallback,
    WindowSurfaceTarget,
};
pub use runtime_host::{
    FrameDemand, HostFailure, ReportHostFailure, RoutedInput, RuntimeProgram,
    RuntimeProgramContext, RuntimeProgramUpdate, RuntimeRedraw, RuntimeTaskError,
};
pub use scene_gpu::{
    PreparedSceneResources, SceneGpuBatchNode, SceneGpuBatchPassContext, SceneGpuNode,
    SceneGpuPassContext, SceneGpuPrepareContext, SceneGpuRenderContext, SceneGpuRenderer,
    SceneGpuRendererRegistry, ScenePass, SceneResourceEncodeContext, SceneResourceProduceError,
    SceneResourceProducer, SceneResourceProducerRegistry, SceneResourceUse,
};
pub use scene_paint::{
    AlphaEncoding, BT709_TO_BT2020, ImageNaturalSize, MaterialPolicy, PaintOutcome, PaintRequest,
    RenderTargetId, ScenePaintError, ScenePaintOptions, ScenePaintViewport,
    ScenePainterResourceCounters, ScenePresentationColorSpace, ScenePresentationParameters,
    ScenePresentationProfile, SceneWgpuPainter, SubpixelOrder, TextGlyphCounters,
    commit_image_natural_sizes, hlg_decode, hlg_encode, hlg_eotf, hlg_oetf,
    linear_sc_rgb_to_bt2020, pq_decode, pq_decode_nits, pq_encode, pq_encode_nits, pq_eotf,
    pq_oetf, resolve_background_image_url, set_background_image_url_base, set_material_policy,
    tone_map_headroom_rgb,
};
pub use startup::{
    SplashAnimation, SplashAnimationOutcome, SplashBackground, SplashFailure, SplashLogo,
    SplashLogoSource, SplashOutcome, SplashPackageError, SplashSkip, SplashSpec, StartupError,
    StartupHandle, StartupOptions, StartupPhase, StartupStatus, StartupTakeover, StartupTicket,
    StartupTimeline, StartupWork,
};
pub use surface_bootstrap::{BootstrappedDevice, SurfaceBootstrapError, SurfaceBootstrapOptions};
#[cfg(feature = "wgpu-interop")]
pub use surface_bootstrap::{
    BootstrappedSurfaceConfig, bootstrap_surface_config, paint_options_for_surface_profile,
};
#[cfg(feature = "wgpu-interop")]
pub use surface_profile::resolve_surface_profile;
pub use surface_profile::{
    ResolvedSurfaceProfile, SurfaceProfileFallback, surface_profile_changed,
};
pub use window_service::{
    SurfacePresentMode, WindowCapture, WindowCursor, WindowDescriptor, WindowEffects, WindowError,
    WindowHandle, WindowInteraction, WindowLevel, WindowRequest, WindowService, WindowSurfaceInfo,
    WindowSurfacePreference,
};

pub(crate) use nana_ui_core::icon as icons;
pub(crate) use nana_ui_core::{LogicalRect, PhysicalRect, ThemeAppearance, geometry};
pub(crate) use nana_ui_headless::{nana_text, text_engine};
pub use nana_ui_platform::SharedStore;
#[cfg(test)]
pub(crate) use nana_ui_runtime::Icons;
