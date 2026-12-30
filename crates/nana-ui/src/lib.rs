//! Umbrella facade for NanaUI: re-exports the retained UI, renderer, and
//! desktop host contracts behind feature flags.
//!
//! Product retained/render contracts live in `nana-ui-runtime` and
//! `nana-ui-scene`. New applications should use [`runtime`] (`AppContext`,
//! `build`, `mount`, `ComponentView`, `register_component`) or [`prelude`]. See
//! [`docs/reference/how-it-works.md`](../../../docs/reference/how-it-works.md),
//! [`docs/reference/start.md`](../../../docs/reference/start.md),
//! [`docs/reference/application-api.md`](../../../docs/reference/application-api.md).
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

mod application_builder;
pub mod command;
pub mod component_support;
pub mod dialog;
/// Host adapter (`nana_ui::dock::*`): pointer/dwell/frame → [`dock::DockMutation`].
/// Product dock is Runtime `nana_ui::runtime::DockWorkspace`.
#[cfg(feature = "dock")]
pub mod dock;
pub mod geometry;
#[cfg(feature = "graph-canvas")]
pub mod graph;
pub mod icons;
pub mod layout;
pub mod menu;
pub mod notices;
pub mod overlay;
pub mod pane;
pub mod prelude;
pub mod runtime;
pub mod settings;
pub mod split_pane;
pub mod theme;
pub mod tooltip;
pub mod workspace;

pub use application_builder::{ApplicationSession, NanaApplication, NanaApplicationBuilder};

// Crate-level umbrella re-exports.
pub use nana_diagnostics as diagnostics;
pub use nana_diagnostics::{DiagnosticsConfig, PersistMode};
#[cfg(feature = "icons-tabler")]
pub use nana_icons_tabler as icons_tabler;
#[cfg(feature = "packaged-resources")]
pub use nana_package;
pub use nana_text;
#[cfg(feature = "accesskit-tree")]
pub use nana_ui_accesskit as accesskit;
#[cfg(feature = "accesskit-tree")]
pub use nana_ui_accesskit::AccessTreeProjector;
pub use nana_ui_code_editor as code_editor;
pub use nana_ui_core as core;
#[cfg(feature = "hosted")]
pub use nana_ui_host_desktop as host_desktop;
pub use nana_ui_platform as platform;
#[cfg(feature = "gpu")]
pub use nana_ui_renderer as renderer;
pub use nana_ui_shell as shell;
pub use nana_ui_widgets as widgets;

// Facade macros (`view!`, `css!`, `stylesheet!`, `text!`).
pub use crate::__runtime_text as text;
#[cfg(feature = "view-macro")]
pub use crate::{__runtime_css as css, __runtime_stylesheet as stylesheet, __runtime_view as view};

// Retained document and scene re-exports.
#[cfg(feature = "bundled-fonts")]
pub use nana_ui_headless::use_hermetic_fonts;
pub use nana_ui_headless::{
    DocumentAccessError, HostFontError, HostFontRegistration, HostFontScope, HostFontStyle,
    NanaTextShaper, ResolvedFontFace, RuntimeAnimationClock, RuntimeDocument, RuntimeFrameUpdate,
    alias_host_font_face_local, register_host_font_bytes, register_host_font_face,
    register_host_font_face_source, register_host_font_face_styled, register_host_font_file,
    register_host_font_source, register_host_font_source_file, resolve_font_faces,
    set_sans_serif_family, shaped_face_families, unregister_host_font,
};

/// Retained render scene types and [`RuntimeDocument`] host driver.
pub mod scene {
    pub use nana_ui_headless::{DocumentAccessError, RuntimeDocument, RuntimeFrameUpdate};
    pub use nana_ui_scene::*;
}

#[cfg(not(feature = "gpu"))]
pub use nana_ui_headless::headless;
/// Headless runtime host: `HeadlessRuntime<P: RuntimeProgram>` when `gpu` is
/// enabled, or `nana_ui_headless::headless` otherwise.
#[cfg(feature = "gpu")]
pub use nana_ui_renderer::headless;

#[cfg(not(feature = "gpu"))]
pub use nana_ui_headless::startup;
/// Two-phase startup (Issue #225): Early Splash, `UiReady`, takeover.
#[cfg(feature = "hosted")]
pub use nana_ui_host_desktop::startup;
#[cfg(all(feature = "gpu", not(feature = "hosted")))]
pub use nana_ui_renderer::startup;

#[cfg(feature = "packaged-resources")]
pub use nana_ui_renderer::{ResourcePackOptions, SELF_CHECK_ENV};

// GPU / renderer re-exports (`feature = "gpu"`).
#[cfg(feature = "gpu")]
pub use nana_ui_renderer::{gpu_texture, gpu_view, output};

#[cfg(feature = "gpu")]
pub use nana_ui_renderer::{
    AlphaEncoding, BT709_TO_BT2020, BootstrappedDevice, CompositionWork, DefaultGpuViewRenderer,
    FrameBinding, FrameDemand, GpuAdapterChoice, GpuAdapterId, GpuAdapterInfo, GpuAdapterSelection,
    GpuBackendPolicy, GpuPowerPreference, GpuStageTimings, GpuWorkObservation, GpuWorkSink,
    HostFailure, HostFontFaceSpec, HostTexture, HostTextureAlphaMode, HostTextureBinding,
    HostTextureRegistry, HostTextureRgba8Format, ImageNaturalSize, MaterialPolicy, MediaFrame,
    MediaSampleOutcome, MediaTimestamp, NativeContentRegion, NativeContentWork, PaintOutcome,
    PaintRequest, RenderSlot, RenderTargetId, ReportHostFailure, ResolvedSurfaceProfile,
    ResolvedWindowPresentation, RoutedInput, RuntimeProgram, RuntimeProgramContext,
    RuntimeProgramUpdate, RuntimeRedraw, RuntimeTaskError, SceneGpuBatchNode,
    SceneGpuBatchPassContext, SceneGpuNode, SceneGpuPassContext, SceneGpuPrepareContext,
    SceneGpuRenderContext, SceneGpuRenderer, SceneGpuRendererRegistry, ScenePaintError,
    ScenePaintOptions, ScenePaintViewport, ScenePainterResourceCounters, ScenePass,
    ScenePresentationColorSpace, ScenePresentationParameters, ScenePresentationProfile,
    SceneResourceEncodeContext, SceneResourceProduceError, SceneResourceProducer,
    SceneResourceProducerRegistry, SceneResourceUse, SceneWgpuPainter, SubpixelOrder,
    SurfaceAlphaMode, SurfaceBootstrapError, SurfaceBootstrapOptions, SurfacePresentMode,
    SurfaceProfileFallback, SurfaceTargetFallback, TextGlyphCounters, TextureSlot,
    TextureSubscription, WindowCapture, WindowCursor, WindowDescriptor, WindowEffects, WindowError,
    WindowHandle, WindowInteraction, WindowLevel, WindowRequest, WindowService, WindowSurfaceInfo,
    WindowSurfacePreference, WindowSurfaceTarget, commit_image_natural_sizes,
    default_scene_gpu_renderers, drain_world_font_faces, hlg_decode, hlg_encode, hlg_eotf,
    hlg_oetf, ingest_font_face_rules, ingest_host_font_faces, linear_sc_rgb_to_bt2020,
    native_content_regions, pq_decode, pq_decode_nits, pq_encode, pq_encode_nits, pq_eotf, pq_oetf,
    resolve_background_image_url, set_background_image_url_base, set_material_policy,
    surface_profile_changed, tone_map_headroom_rgb,
};
#[cfg(all(feature = "gpu", feature = "wgpu-interop"))]
pub use nana_ui_renderer::{
    BootstrappedSurfaceConfig, bootstrap_surface_config, paint_options_for_surface_profile,
    resolve_surface_profile,
};

#[cfg(feature = "gpu")]
pub use startup::{
    SplashAnimation, SplashAnimationOutcome, SplashBackground, SplashFailure, SplashLogo,
    SplashLogoSource, SplashOutcome, SplashPackageError, SplashSkip, SplashSpec, StartupError,
    StartupHandle, StartupOptions, StartupPhase, StartupStatus, StartupTakeover, StartupTicket,
    StartupTimeline, StartupWork,
};

#[cfg(feature = "gpu")]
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

/// The explicit WGPU escape hatch (feature `wgpu-interop`).
#[cfg(feature = "wgpu-interop")]
pub use nana_gpu::{WgpuInterop, wgpu};

/// DX12 shared-texture export of window outputs (Windows, `native-export`).
#[cfg(all(feature = "gpu", feature = "native-export", target_os = "windows"))]
pub use nana_gpu::{
    NATIVE_EXPORT_FORMAT, NATIVE_EXPORT_SLOTS, NativeExportDeferral, NativeExportError,
    NativeExportOutcome, NativeExportPool, NativeExportRetirement, NativeFrameToken,
    StagedNativeFrame,
};

#[cfg(all(feature = "gpu", feature = "http-fetch"))]
pub use nana_ui_platform::NativeFetchHost;
#[cfg(feature = "gpu")]
pub use nana_ui_platform::{
    FetchCancellation, FetchError, FetchErrorKind, FetchHost, FetchPolicy, FetchRequest,
    FetchResponse, SharedFetchHost, shared_fetch_host,
};

// Hosted desktop re-exports (`feature = "hosted"`).
#[cfg(all(feature = "hosted", feature = "wgpu-interop"))]
pub use nana_ui_host_desktop::HostedSurfaceFrame;
#[cfg(feature = "hosted")]
pub use nana_ui_host_desktop::{
    ApplicationState, ApplicationWindow, BrowserCommand, BrowserEvent, BrowserPolicy, BrowserRect,
    BrowserState, DesktopProgramContextExt, DesktopWindowHandleExt, DesktopWindowPresentationExt,
    HostedGpuContext, HostedGpuError, HostedGpuShared, HostedGpuSurface, HostedRunError,
    HostedSurfaceMode, Launch, LaunchError, LaunchMessage, LaunchUpdate, NativeBrowserEvent,
    NativeBrowserRequest, NativeChromePolicy, RuntimeApplication, Staged, TitleBarDragTracker,
    WebError, WebFrame, WebFrameSink, WebSurfaceCommand, WebSurfaceDesc, WebSurfaceEvent,
    WebSurfaceNotice, WebSurfaceRequest, WindowChrome, WindowChromeAction, WindowChromeEvent,
    WindowChromeState, WindowControlMode, WindowRegistry, apply_title_bar_pointer,
    default_window_icon, platform_host, run_runtime, run_runtime_with,
    title_bar_hits_window_control, window_chrome, window_chrome_actions,
    window_commands_for_chrome_action, window_icon_from_png,
};
#[cfg(all(feature = "hosted", target_os = "macos"))]
pub use nana_ui_host_desktop::{
    MacosLayerError, MacosLayerRect, MacosLayerTree, MacosNativeVisual,
};
#[cfg(all(feature = "hosted", any(target_os = "macos", target_os = "windows")))]
pub use nana_ui_host_desktop::{
    NativeSurface, NativeSurfaceConfigureStatus, NativeSurfaceError, NativeSurfaceFrame,
    NativeVisual,
};
#[cfg(all(feature = "hosted", target_os = "windows"))]
pub use nana_ui_host_desktop::{
    WindowsComposition, WindowsCompositionError, WindowsCompositionRect, WindowsCompositionTree,
    WindowsCompositionWork, WindowsNativeVisual,
};
#[cfg(all(feature = "hosted", feature = "dock"))]
pub use nana_ui_host_desktop::{dock_workspace_window_id, runtime_dock_window_update};
#[cfg(feature = "hosted")]
pub use nana_window::{
    Appearance as WindowAppearance, ClipboardSupport, FallbackColor, InstanceClaim, LaunchInbox,
    LoginItem, LoginItemError, LoginItemState, MaterialEffect, MaterialFallback, MaterialOutcome,
    MaterialStatus, Menu, MenuBar, MenuBarSupport, MenuEntry, MenuShortcut,
    NativeBackgroundInputMonitor, NativeClipboard, NotificationHost, OpenError,
    PlatformMaterialSupport, RevealError, SingleInstance, SingleInstanceError, Tray, TrayAttention,
    TrayOutcome, TraySupport, apply_hosted_system_material, apply_system_material,
    clear_system_material, clipboard_support, hosted_platform_material_support, install_menu_bar,
    install_tray, install_tray_with_outcome, installed_tray, is_application_foreground,
    login_item_state, menu_bar_support, native_shared_clipboard, open_path, open_url,
    platform_material_support, remove_tray, reveal_in_file_manager, select_in_file_manager,
    set_login_item, set_tray_attention, take_menu_activations, tray_support,
};

// Always-available facade modules and core/platform/runtime re-exports.
pub use command::{ActionPickerSelection, ActionPickerState, action_picker_from_key_name};
pub use component_support::{
    ComponentCapability, ComponentFamily, ComponentId, ComponentSupport, component_catalog,
    component_ids, component_support,
};
pub use dialog::{DialogClosePolicy, DialogCloseTrigger, DialogSize};
pub use geometry::{LogicalPoint, LogicalRect, PhysicalRect, RegionRect, WorkspaceGeometry};
#[cfg(feature = "graph-canvas")]
pub use graph::{
    GRAPH_EDGE_HIT_TOLERANCE, GRAPH_MAX_ZOOM, GRAPH_MIN_ZOOM, GRAPH_NODE_TITLE_HEIGHT,
    GRAPH_PORT_HIT_RADIUS, GRAPH_PORT_INSET, GRAPH_PORT_PITCH, GraphCanvasId, GraphEdge,
    GraphEdgeGeometry, GraphEdgeId, GraphEdgeMarker, GraphEdgeRouting, GraphEdgeStroke,
    GraphEndpoint, GraphModel, GraphModelError, GraphNode, GraphNodeId, GraphPoint, GraphPort,
    GraphPortId, GraphPortKind, GraphPortSide, GraphRect, GraphSelection, GraphSize, GraphTarget,
    GraphTargetDescriptor, GraphTargetId, GraphTargetKind, GraphViewport, graph_node_fitted_height,
};
pub use icons::{Icon, Icons};
pub use layout::{
    NarrowBehavior, RegionId, RegionPlacement, RegionRole, RegionScope, RegionState,
    WorkspaceLayout, WorkspaceLayoutError,
};
pub use menu::{MenuConfirmation, MenuSelection};
pub use overlay::{ExclusiveOverlay, OverlayMount};
pub use pane::ratio_pane_split;
pub use settings::{
    AppearanceEvent, AppearancePreference, AppearanceSettings, AppearanceSettingsStoreExt,
    BackdropTarget, SettingsError, SettingsModel, SettingsState, SettingsTab, SettingsTabId,
    WindowMaterialMode,
};
#[cfg(feature = "hosted")]
pub use settings::{hosted_window_material_modes, window_material_effect};
pub use split_pane::{SplitAxis, SplitPaneAction, SplitPaneController};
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
pub use workspace::{WorkspaceAction, WorkspaceController};

pub use nana_ui_core::{
    ButtonKind, CardKind, CustomCursorError, CustomCursorSpec, CustomCursorVariant,
    CustomCursorVector, FileDialogError, FileDialogKind, FileDialogRequest, FileDialogResult,
    FileFilter, SystemCursor,
};
pub use nana_ui_platform::{
    APP_STORAGE_PREFIX, AppSettings, ApplicationIdentity, ApplicationLocation, ApplicationPaths,
    BackgroundInputCode, BackgroundInputEvent, BackgroundInputEventSink, BackgroundInputMonitor,
    BackgroundInputMonitorSupport, BackgroundMouseButton, BackgroundWheelDirection,
    BoundedBackgroundWorker, CanonicalInputEvent, CommittedText, CompositionInput, CursorIcon,
    DEFAULT_MAX_TRANSFER_BYTES, DataDragInput, DataFormat, DataFormatError, DataTransfer,
    DragCancelReason, DragSessionId, DropAccepts, DropEffect, DropEffects, DropKind, FileDragInput,
    FileDragKind, FileStore, FlushStats, FocusDirection, HeadlessHostServices, HeldInputTracker,
    HostServiceError, HostServices, InputClaim, InputDisposition, InputModifiers, InputPayload,
    InternalPayloadToken, KeyInput, KeyState, KvBackend, LaunchRequest, LazyFnProvider,
    LocalStorageAdapter, MAX_MIME_LEN, MemoryStore, NavigationInput, NavigationIntent,
    NavigationSource, NotificationAction, NotificationBackendKind, NotificationCapability,
    NotificationDismissReason, NotificationError, NotificationEvent, NotificationOutcome,
    NotificationPermission, NotificationRequest, NotificationSupport, NotificationTimeout,
    PathsError, PersistedWindowGeometry, PersistenceCoordinator, PersistenceWork, PinchInput,
    PointerInput, PointerPhase, PointerType, ProgramStore, QuitReason, QuitReply, RestorationKey,
    RestorationPath, RestorationScopeId, RuntimeLayout, SETTINGS_PREFIX, SharedStore,
    SingleflightGate, StoreError, SurfacePresentationPolicy, TextInputContext, TextInputPurpose,
    TransferAction, TransferCachePolicy, TransferEntryMeta, TransferError, TransferImage,
    TransferLifetime, TransferOrigin, TransferProvider, TtlBackgroundCache,
    UnsupportedBackgroundInputMonitor, VIEW_STATE_PREFIX, ViewStateEnvelope,
    ViewStateSchemaVersion, ViewStateStore, WheelInput, WheelUnit, WindowFocusTracker,
    app_data_dir, file_uri_to_path, format_uri_list, memory_store, parse_uri_list, path,
    path_to_file_uri, persist_live_window_geometry, restore_window_geometry,
    shared_background_worker, shared_store,
};
#[cfg(feature = "hosted")]
pub use nana_ui_platform::{
    DisplayBounds, DisplayId, DisplayInfo, DisplayPlace, FullscreenMode, FullscreenRequest,
    HorizontalEdge, MousePassthroughMode, PopupAnchor, PopupAnchorRect, PopupDismissReason,
    PopupLightDismiss, PopupPlacement, RememberedBounds, SidewaysResize, SpanResize,
    WindowChromeControlsInset, WindowIcon, WindowIconError, WindowModeState,
    clear_registered_application_icon, desktop_scale, effective_minimum_size,
    prefers_native_opaque_surface, reference_scale, register_application_icon, resize_span,
};
pub use nana_ui_platform::{
    HitTestBehavior, InputRegionOutcome, InputRegionRect, InputRegionSnapshot, NativeHitTestClass,
    WindowInteractionCapabilities, WindowResizeEdge, WindowShadow, WindowShadowBackend,
    WindowShadowFallback, WindowShadowOutcome, WindowShadowSource, WindowShadowStyle,
    WindowShadowWork, WindowVisualShape,
};
pub use nana_ui_runtime::{
    AccessibilityActionRequest, AccessibilityNode, AccessibilityRole, AccessibilityUpdate,
    DocumentId, HeadlessInput, InputBindError, InputCounters, InputProbe, InputRouteError,
    InputRouteOutcome, RoutedEvent, TextureSlotName,
};
