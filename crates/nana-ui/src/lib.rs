//! NanaUI adapter and the Scene/WGPU paint of Runtime/UiScene.
//!
//! Product retained/render contracts live in `nana-ui-runtime` and `nana-ui-scene`.
//! New applications should use [`runtime`] (`AppContext`, `build`, `mount`,
//! `ComponentView`, `register_component`). See
//! [`docs/reference/how-it-works.md`](../../../docs/reference/how-it-works.md),
//! [`docs/reference/start.md`](../../../docs/reference/start.md),
//! [`docs/reference/application-api.md`](../../../docs/reference/application-api.md).
//! Runtime owns the widget surface; the crate root exposes host adapters only.
//!
//! [`workspace::WorkspaceController`] is a host adapter (Instant→Duration, pointer →
//! [`runtime::WorkspaceMutation`]). Product region state is [`runtime::WorkspaceModel`].

#![recursion_limit = "256"]

// OHOS hosts own their XComponent surface and frames and drive the painter
// themselves (docs/reference/ohos.md); `hosted` is the winit / nana-window
// desktop host, which has no OHOS backend.
#[cfg(all(feature = "hosted", target_env = "ohos"))]
compile_error!(
    "nana-ui `hosted` is a desktop host; on OHOS embed SceneWgpuPainter in the app's own XComponent host (docs/reference/ohos.md)"
);

#[cfg(any(feature = "hosted", feature = "accesskit-tree"))]
mod accessibility;
#[cfg(feature = "accesskit-tree")]
mod accessibility_tree;
pub mod command;
pub mod component_support;
#[cfg(feature = "gpu")]
mod default_gpu_view;
pub mod dialog;
/// Host adapter (`nana_ui::dock::*`): pointer/dwell/frame → [`dock::DockMutation`].
/// Product dock is Runtime `nana_ui::runtime::DockWorkspace`.
#[cfg(feature = "dock")]
pub mod dock;
#[cfg(feature = "gpu")]
mod font_face_ingest;
#[cfg(feature = "gpu")]
mod frame_binding;
pub mod geometry;
#[cfg(feature = "gpu")]
mod gpu_adapter;
#[cfg(feature = "gpu")]
mod gpu_raw;
#[cfg(feature = "gpu")]
pub mod gpu_texture;
#[cfg(feature = "gpu")]
pub mod gpu_view;
#[cfg(feature = "gpu")]
mod gpu_work;
#[cfg(feature = "graph-canvas")]
pub mod graph;
#[cfg(feature = "gpu")]
mod host_diagnostics;
#[cfg(feature = "gpu")]
pub use gpu_adapter::{
    GpuAdapterChoice, GpuAdapterId, GpuAdapterInfo, GpuAdapterSelection, GpuPowerPreference,
};
#[cfg(feature = "hosted")]
mod hosted_context;
#[cfg(feature = "gpu")]
mod painted_demand;
#[cfg(all(feature = "hosted", target_os = "windows"))]
pub use nana_window::composition::{
    WindowsComposition, WindowsCompositionError, WindowsCompositionRect, WindowsCompositionTree,
    WindowsCompositionWork, WindowsNativeVisual,
};
#[cfg(all(feature = "hosted", target_os = "windows"))]
mod windows_native_surface;
#[cfg(all(feature = "hosted", target_os = "windows"))]
pub use windows_native_surface::{
    NativeSurfaceConfigureStatus, NativeSurfaceError, WindowsNativeSurface,
    WindowsNativeSurfaceFrame,
};
#[cfg(feature = "hosted")]
mod application;
mod application_builder;
mod document_access;
#[cfg(feature = "packaged-resources")]
mod packaged_resources;
mod runtime_document;
#[cfg(feature = "hosted")]
pub use application::{ApplicationState, ApplicationWindow, RuntimeApplication};
pub use application_builder::{ApplicationSession, NanaApplication, NanaApplicationBuilder};
/// Structured diagnostics (Issue #227): define application events and
/// metrics with these types and record them with its macros.
pub use nana_diagnostics as diagnostics;
pub use nana_diagnostics::{DiagnosticsConfig, PersistMode};
#[cfg(feature = "packaged-resources")]
pub use nana_package;
#[cfg(feature = "packaged-resources")]
pub use packaged_resources::{ResourcePackOptions, SELF_CHECK_ENV};
pub mod icons;
pub mod layout;
pub mod menu;
mod nana_text;
#[cfg(feature = "hosted")]
mod native_browser;
#[cfg(feature = "gpu")]
mod native_content;
pub mod notices;
mod text_engine;
#[cfg(feature = "hosted")]
mod web_surface;
#[cfg(feature = "hosted")]
pub use native_browser::{
    BrowserCommand, BrowserEvent, BrowserPolicy, BrowserRect, BrowserState, NativeBrowserEvent,
    NativeBrowserRequest,
};
#[cfg(feature = "hosted")]
pub use web_surface::{
    WebError, WebFrame, WebFrameSink, WebSurfaceCommand, WebSurfaceDesc, WebSurfaceEvent,
    WebSurfaceNotice, WebSurfaceRequest,
};
pub mod overlay;
pub mod pane;
pub use nana_ui_platform::SurfacePresentationPolicy;
#[cfg(feature = "gpu")]
mod surface_profile;
#[cfg(all(feature = "gpu", feature = "wgpu-interop"))]
pub use surface_profile::resolve_surface_profile;
#[cfg(feature = "gpu")]
pub use surface_profile::{
    ResolvedSurfaceProfile, SurfaceProfileFallback, surface_profile_changed,
};
#[cfg(feature = "gpu")]
mod presentation;
#[cfg(feature = "hosted")]
pub use presentation::NativeChromePolicy;
#[cfg(feature = "gpu")]
pub use presentation::{
    GpuBackendPolicy, ResolvedWindowPresentation, SurfaceAlphaMode, SurfaceTargetFallback,
    WindowSurfaceTarget,
};
mod runtime_animation;
#[cfg(all(feature = "hosted", feature = "dock"))]
mod runtime_dock;
#[cfg(feature = "gpu")]
mod runtime_host;
#[cfg(feature = "gpu")]
mod scene_gpu;
#[cfg(feature = "hosted")]
mod staged;
#[cfg(feature = "hosted")]
mod window_registry;
#[cfg(feature = "gpu")]
pub use native_content::{NativeContentRegion, NativeContentWork, native_content_regions};
/// A host with no native window, for offscreen acceptance of a whole program.
#[cfg(feature = "gpu")]
pub mod headless;
#[cfg(feature = "hosted")]
mod scene_host;
/// Two-phase startup (Issue #225): Early Splash, `UiReady`, takeover.
#[cfg(feature = "gpu")]
pub mod startup;
#[cfg(feature = "hosted")]
mod winit_input;
#[cfg(feature = "gpu")]
pub use gpu_work::CompositionWork;
#[cfg(feature = "gpu")]
pub use startup::{
    SplashAnimation, SplashAnimationOutcome, SplashBackground, SplashFailure, SplashLogo,
    SplashLogoSource, SplashOutcome, SplashPackageError, SplashSkip, SplashSpec, StartupError,
    StartupHandle, StartupOptions, StartupPhase, StartupStatus, StartupTakeover, StartupTicket,
    StartupTimeline, StartupWork,
};
/// Window-independent retained presentation targets and target planning.
#[cfg(feature = "gpu")]
pub mod output;
#[cfg(feature = "gpu")]
mod scene_paint;
/// DX12 shared-texture export of window outputs (Windows, `native-export`).
#[cfg(all(feature = "hosted", feature = "native-export", target_os = "windows"))]
pub use nana_gpu::{
    NATIVE_EXPORT_FORMAT, NATIVE_EXPORT_SLOTS, NativeExportDeferral, NativeExportError,
    NativeExportOutcome, NativeExportPool, NativeExportRetirement, NativeFrameToken,
    StagedNativeFrame,
};
#[cfg(feature = "gpu")]
pub use output::{
    DocumentFrame, EmbeddedBindError, EmbeddedFrameBinding, EmbeddedInputMapping,
    EmbeddedMetadataError, EmbeddedOutputMetadata, EmbeddedSurfaceNode, ExternalFrame,
    ExternalRenderOutcome, ExternalSurface, ExternalSurfaceConfig, ExternalSurfaceError,
    MediaSampler, OutputProvenance, OutputSurfaceId, OutputWorkObservation, OverlayAdapterError,
    OverlayAdapterState, OverlayFramePlan, OverlayHostAdapter, OverlayRelease, OverlayTransport,
    OverlayTransportError, PresentationDriver, PresentationError, PresentationFrameTime,
    PresentationWork,
};
#[cfg(all(feature = "gpu", feature = "hosted"))]
pub use output::{
    WINDOW_OUTPUT_FORMAT, WINDOW_OUTPUT_HIDDEN_FPS, WindowOutputAlpha, WindowOutputConfig,
    WindowOutputExport, WindowOutputExtent, WindowOutputFit, WindowOutputFrame, WindowOutputLease,
    WindowOutputStatus,
};
pub mod settings;
pub mod split_pane;
pub mod theme;
pub mod tooltip;
pub mod window_chrome;
pub mod workspace;

#[cfg(all(test, feature = "gpu"))]
mod test_gpu;

pub mod runtime;
pub use crate::__runtime_text as text;
#[cfg(feature = "view-macro")]
pub use crate::{__runtime_css as css, __runtime_stylesheet as stylesheet, __runtime_view as view};
pub use runtime_document::{RuntimeDocument, RuntimeFrameUpdate};

/// Retained render scene types and [`RuntimeDocument`] host driver.
pub mod scene {
    pub use crate::document_access::DocumentAccessError;
    pub use crate::runtime_document::{RuntimeDocument, RuntimeFrameUpdate};
    pub use nana_ui_scene::*;
}

pub use self::nana_text::{
    HostFontError, HostFontRegistration, HostFontScope, HostFontStyle, NanaTextShaper,
    ResolvedFontFace, alias_host_font_face_local, register_host_font_bytes,
    register_host_font_face, register_host_font_face_source, register_host_font_face_styled,
    register_host_font_file, register_host_font_source, register_host_font_source_file,
    resolve_font_faces, set_sans_serif_family, shaped_face_families, unregister_host_font,
};
#[cfg(feature = "bundled-fonts")]
pub use self::text_engine::use_hermetic_fonts;
#[cfg(feature = "accesskit-tree")]
pub use accessibility_tree::AccessTreeProjector;
pub use command::{ActionPickerSelection, ActionPickerState, action_picker_from_key_name};
pub use component_support::{
    ComponentCapability, ComponentFamily, ComponentId, ComponentSupport, component_catalog,
    component_ids, component_support,
};
#[cfg(feature = "gpu")]
pub use default_gpu_view::{DefaultGpuViewRenderer, default_scene_gpu_renderers};
pub use dialog::{DialogClosePolicy, DialogCloseTrigger, DialogSize};
#[cfg(feature = "gpu")]
pub use font_face_ingest::{
    HostFontFaceSpec, drain_world_font_faces, ingest_font_face_rules, ingest_host_font_faces,
};
#[cfg(feature = "gpu")]
pub use frame_binding::{FrameBinding, MediaFrame, MediaSampleOutcome, MediaTimestamp};
pub use geometry::{LogicalPoint, LogicalRect, PhysicalRect, RegionRect, WorkspaceGeometry};
#[cfg(feature = "gpu")]
pub use gpu_texture::{
    HostTexture, HostTextureAlphaMode, HostTextureBinding, HostTextureRegistry,
    HostTextureRgba8Format, TextureSlot, TextureSubscription,
};
#[cfg(feature = "gpu")]
pub use gpu_view::RenderSlot;
#[cfg(feature = "gpu")]
pub use gpu_work::{GpuStageTimings, GpuWorkObservation, GpuWorkSink};
#[cfg(feature = "graph-canvas")]
pub use graph::{
    GRAPH_EDGE_HIT_TOLERANCE, GRAPH_MAX_ZOOM, GRAPH_MIN_ZOOM, GRAPH_NODE_TITLE_HEIGHT,
    GRAPH_PORT_HIT_RADIUS, GRAPH_PORT_INSET, GRAPH_PORT_PITCH, GraphCanvasId, GraphEdge,
    GraphEdgeGeometry, GraphEdgeId, GraphEdgeMarker, GraphEdgeRouting, GraphEdgeStroke,
    GraphEndpoint, GraphModel, GraphModelError, GraphNode, GraphNodeId, GraphPoint, GraphPort,
    GraphPortId, GraphPortKind, GraphPortSide, GraphRect, GraphSelection, GraphSize, GraphTarget,
    GraphTargetDescriptor, GraphTargetId, GraphTargetKind, GraphViewport, graph_node_fitted_height,
};
#[cfg(all(feature = "hosted", feature = "wgpu-interop"))]
pub use hosted_context::HostedSurfaceFrame;
#[cfg(feature = "hosted")]
pub use hosted_context::{
    HostedGpuContext, HostedGpuError, HostedGpuShared, HostedGpuSurface, HostedRunError,
    HostedSurfaceMode,
};
pub use icons::{Icon, Icons};
pub use layout::{
    NarrowBehavior, RegionId, RegionPlacement, RegionRole, RegionScope, RegionState,
    WorkspaceLayout, WorkspaceLayoutError,
};
pub use menu::{MenuConfirmation, MenuSelection};
#[cfg(feature = "hosted")]
pub use nana_app_icon::{default_window_icon, window_icon_from_png};
/// Producer half of the latest-frame exchange; [`FrameBinding`] is the consumer.
#[cfg(feature = "gpu")]
pub use nana_frame_exchange::{
    self as frame_exchange, CopyOutcome, DEFAULT_CAPACITY, FrameAlphaMode, FrameColorMetadata,
    FrameColorPrimaries, FrameColorRange, FrameCommit, FrameExchange, FrameExchangeStats,
    FrameInbox, FrameLease, FrameLinearUnit, FrameToken, FrameTransferFunction,
};
/// The GPU backend contract: the device, frames and textures every renderer,
/// producer and host works with. See the `nana-gpu` crate.
#[cfg(feature = "gpu")]
pub use nana_gpu::{
    DeviceGeneration, FrameContext, FrameId, GpuBackend, GpuCapabilities, GpuCapability,
    GpuCapabilityOutcome, GpuContext, GpuDeviceLost, GpuDeviceType, GpuError, GpuFeatureSet,
    GpuLimits, GpuLossReason, GpuRenderTarget, GpuResourceGroup, GpuResourceLayout, GpuSubmission,
    GpuTexture, GpuTextureDescriptor, GpuTextureFormat, GpuTextureRegion, GpuTextureUsages,
    LogicalBinding, LogicalBindingType, LogicalResource, PipelineCacheKey, PipelineCacheLoad,
    PipelineCacheRefusal, PipelineCacheStore, ResourceBinding, ResourceClass, ResourceSet,
    ResourceTable, RetainedWrites, ShaderInterface, ShaderStage, VertexAttribute,
};
/// The explicit WGPU escape hatch (feature `wgpu-interop`): the exact `wgpu`
/// the framework links, and the raw objects behind [`GpuContext`]. Hosts that
/// bring their own device and renderers that record their own pipelines
/// import through this re-export; a direct `wgpu` dependency silently resolves
/// to a second copy when the framework moves to a new major version.
#[cfg(feature = "wgpu-interop")]
pub use nana_gpu::{WgpuInterop, wgpu};
/// Full generated Tabler catalog (`icons_tabler::USER`, `::KEYBOARD`, …) as
/// typed [`Icon`] constants, behind the `icons-tabler` feature. The built-in
/// catalog only covers shell chrome; reach here before hand-authoring
/// [`IconData`]. The linker drops every constant the product never names.
#[cfg(feature = "icons-tabler")]
pub use nana_icons_tabler as icons_tabler;
pub use nana_ui_core::{ButtonKind, CardKind};
#[cfg(all(feature = "gpu", feature = "http-fetch"))]
pub use nana_ui_platform::NativeFetchHost;
/// Canonical input: what hosts deliver and programs observe in
/// [`RoutedInput`], routed through the context each source is bound to.
pub use nana_ui_platform::{
    BackgroundInputCode, BackgroundInputEvent, BackgroundInputEventSink, BackgroundInputMonitor,
    BackgroundInputMonitorSupport, BackgroundMouseButton, BackgroundWheelDirection,
    BoundedBackgroundWorker, HeldInputTracker, SingleflightGate, TtlBackgroundCache,
    UnsupportedBackgroundInputMonitor, WindowFocusTracker, shared_background_worker,
};
pub use nana_ui_platform::{
    CanonicalInputEvent, CommittedText, CompositionInput, CursorIcon, DEFAULT_MAX_TRANSFER_BYTES,
    DataFormat, DataFormatError, DataTransfer, DragCancelReason, DragSessionId, DropAccepts,
    DropEffect, DropEffects, DropKind, FileDragInput, FileDragKind, FocusDirection,
    HeadlessHostServices, HostServiceError, HostServices, InputClaim, InputDisposition,
    InputModifiers, InputPayload, InternalPayloadToken, KeyInput, KeyState, LazyFnProvider,
    MAX_MIME_LEN, NavigationInput, NavigationIntent, NavigationSource, PointerInput, PointerPhase,
    PointerType, TextInputContext, TextInputPurpose, TransferAction, TransferCachePolicy,
    TransferEntryMeta, TransferError, TransferImage, TransferLifetime, TransferOrigin,
    TransferProvider, WheelInput, WheelUnit, file_uri_to_path, format_uri_list, parse_uri_list,
    path, path_to_file_uri,
};
#[cfg(feature = "hosted")]
pub use nana_ui_platform::{
    DisplayBounds, DisplayId, DisplayInfo, FullscreenMode, FullscreenRequest, MousePassthroughMode,
    PopupAnchor, PopupAnchorRect, PopupDismissReason, PopupLightDismiss, PopupPlacement,
    WindowChromeControlsInset, WindowIcon, WindowIconError, WindowModeState,
    clear_registered_application_icon, effective_minimum_size, prefers_native_opaque_surface,
    register_application_icon,
};
/// Fetch host boundary, re-exported so hosts can supply
/// [`SceneWgpuPainter::set_resource_fetch_host`] without depending on
/// `nana-ui-platform` directly.
#[cfg(feature = "gpu")]
pub use nana_ui_platform::{
    FetchCancellation, FetchError, FetchErrorKind, FetchHost, FetchPolicy, FetchRequest,
    FetchResponse, SharedFetchHost, shared_fetch_host,
};
pub use nana_ui_platform::{
    NotificationAction, NotificationBackendKind, NotificationCapability, NotificationDismissReason,
    NotificationError, NotificationEvent, NotificationOutcome, NotificationPermission,
    NotificationRequest, NotificationSupport, NotificationTimeout,
};
pub use nana_ui_runtime::{
    AccessibilityActionRequest, AccessibilityNode, AccessibilityRole, AccessibilityUpdate,
};
pub use nana_ui_runtime::{DocumentId, TextureSlotName};
pub use nana_ui_runtime::{
    HeadlessInput, InputBindError, InputCounters, InputProbe, InputRouteError, InputRouteOutcome,
    RoutedEvent,
};
#[cfg(feature = "hosted")]
pub use nana_window::apply_hosted_system_material;
#[cfg(feature = "hosted")]
pub use nana_window::{
    Appearance as WindowAppearance, FallbackColor, MaterialEffect, MaterialFallback,
    MaterialOutcome, MaterialStatus, Menu, MenuBar, MenuBarSupport, MenuEntry, MenuShortcut,
    PlatformMaterialSupport, apply_system_material, clear_system_material,
    hosted_platform_material_support, install_menu_bar, menu_bar_support,
    platform_material_support, take_menu_activations,
};
#[cfg(feature = "hosted")]
pub use nana_window::{
    ClipboardSupport, NativeClipboard, clipboard_support, native_shared_clipboard,
};
#[cfg(feature = "hosted")]
pub use nana_window::{
    LoginItem, LoginItemError, LoginItemState, NotificationHost, Tray, TrayAttention, TrayOutcome,
    TraySupport, install_tray, install_tray_with_outcome, installed_tray, login_item_state,
    remove_tray, set_login_item, set_tray_attention, tray_support,
};
#[cfg(feature = "hosted")]
pub use nana_window::{NativeBackgroundInputMonitor, is_application_foreground};
#[cfg(feature = "hosted")]
pub use nana_window::{RevealError, reveal_in_file_manager};
pub use overlay::{ExclusiveOverlay, OverlayMount};
pub use pane::ratio_pane_split;
pub use runtime_animation::RuntimeAnimationClock;
#[cfg(all(feature = "hosted", feature = "dock"))]
pub use runtime_dock::{dock_workspace_window_id, runtime_dock_window_update};
#[cfg(feature = "hosted")]
pub use runtime_host::run_runtime;
#[cfg(feature = "gpu")]
pub use runtime_host::{
    FrameDemand, HostFailure, ReportHostFailure, RoutedInput, RuntimeProgram,
    RuntimeProgramContext, RuntimeProgramUpdate, RuntimeRedraw, RuntimeTaskError,
};
#[cfg(feature = "gpu")]
pub use scene_gpu::{
    PreparedSceneResources, SceneGpuBatchNode, SceneGpuBatchPassContext, SceneGpuNode,
    SceneGpuPassContext, SceneGpuPrepareContext, SceneGpuRenderContext, SceneGpuRenderer,
    SceneGpuRendererRegistry, ScenePass, SceneResourceEncodeContext, SceneResourceProduceError,
    SceneResourceProducer, SceneResourceProducerRegistry, SceneResourceUse,
};
#[cfg(feature = "hosted")]
pub use scene_host::run_runtime_with;
#[cfg(feature = "gpu")]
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
pub use settings::{
    AppearancePreference, AppearanceSettings, BackdropTarget, SettingsError, SettingsModel,
    SettingsState, SettingsTab, SettingsTabId, WindowMaterialMode,
};
#[cfg(feature = "hosted")]
pub use settings::{hosted_window_material_modes, window_material_effect};
pub use split_pane::{SplitAxis, SplitPaneAction, SplitPaneController};
#[cfg(feature = "hosted")]
pub use staged::{Launch, LaunchError, LaunchMessage, LaunchUpdate, Staged};
pub use theme::{
    CompiledTheme, HAIRLINE, LastThemeInvalidation, SemanticColor, SemanticPalette,
    ThemeAppearance, ThemeAppearanceExt, ThemeChoice, ThemeDependencyMask, ThemeDependencySummary,
    ThemeId, ThemeInteractionState, ThemeInvalidationTrigger, ThemeMetrics, ThemeNodeInspection,
    ThemeNodeInvalidationStatus, ThemePackage, ThemePackageError, ThemePackageProvenance,
    ThemePatch, ThemeRegistry, ThemeRegistryError, ThemeResolvedToken, ThemeScopeChainEntry,
    ThemeScopeId, ThemeTokens, ThemeTraceLayer, ThemeTransitionSource, ThemeWorkCounters,
    UI_BASE_TEXT_SIZE, UI_METRICS, builtin_theme_arc, install_theme_tokens, space, type_scale,
};
#[cfg(feature = "bundled-fonts")]
pub use theme::{UI_FONT_REGULAR, ui_font_sources};
pub use tooltip::{TooltipConfig, TooltipPlacement};
pub use window_chrome::{
    TitleBarDragTracker, WindowChrome, WindowChromeAction, WindowChromeEvent, WindowChromeState,
    WindowControlMode, apply_title_bar_pointer, title_bar_hits_window_control,
    window_commands_for_chrome_action,
};
#[cfg(feature = "hosted")]
pub use window_registry::WindowRegistry;
pub use workspace::{WorkspaceAction, WorkspaceController};

pub use document_access::DocumentAccessError;

pub use nana_ui_core::{
    CustomCursorError, CustomCursorSpec, CustomCursorVariant, CustomCursorVector, FileDialogError,
    FileDialogKind, FileDialogRequest, FileDialogResult, FileFilter, SystemCursor,
};
pub use nana_ui_platform::{
    APP_STORAGE_PREFIX, AppSettings, AppearanceSettingsStoreExt, ApplicationIdentity,
    ApplicationLocation, ApplicationPaths, FileStore, FlushStats, KvBackend, LocalStorageAdapter,
    MemoryStore, PathsError, PersistedWindowGeometry, PersistenceCoordinator, PersistenceWork,
    ProgramStore, RestorationKey, RestorationPath, RestorationScopeId, RuntimeLayout,
    SETTINGS_PREFIX, SharedStore, StoreError, VIEW_STATE_PREFIX, ViewStateEnvelope,
    ViewStateSchemaVersion, ViewStateStore, app_data_dir, memory_store,
    persist_live_window_geometry, restore_window_geometry, shared_store,
};

#[cfg(feature = "gpu")]
mod window_service;
#[cfg(feature = "hosted")]
mod window_shadow;
#[cfg(feature = "gpu")]
pub use window_service::{
    SurfacePresentMode, WindowCapture, WindowCursor, WindowDescriptor, WindowEffects, WindowError,
    WindowHandle, WindowInteraction, WindowLevel, WindowRequest, WindowService, WindowSurfaceInfo,
    WindowSurfacePreference,
};

/// Native event-loop integration for advanced hosts.
#[cfg(feature = "hosted")]
pub mod platform_host {
    pub use crate::scene_host::EmbeddedRuntime;
}

pub use nana_ui_platform::{
    HitTestBehavior, InputRegionOutcome, InputRegionRect, InputRegionSnapshot, NativeHitTestClass,
    WindowInteractionCapabilities, WindowResizeEdge, WindowShadow, WindowShadowBackend,
    WindowShadowFallback, WindowShadowOutcome, WindowShadowSource, WindowShadowStyle,
    WindowShadowWork, WindowVisualShape,
};
