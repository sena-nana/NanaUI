//! Platform input / IME / clipboard abstraction plus Android MVP flags.

pub mod android_assets;
mod background_input;
mod background_worker;
pub use background_input::{
    BackgroundInputCode, BackgroundInputEvent, BackgroundInputEventSink, BackgroundInputMonitor,
    BackgroundInputMonitorSupport, BackgroundMouseButton, BackgroundWheelDirection,
    HeldInputTracker, UnsupportedBackgroundInputMonitor, WindowFocusTracker,
};
pub use background_worker::{
    BoundedBackgroundWorker, SingleflightGate, TtlBackgroundCache, shared_background_worker,
};
mod clipboard;
mod fetch;
mod launch;
mod locale;
mod material;
mod notification;
mod quit;
pub use nana_path as path;
mod paths;
mod persist;
mod persistence_worker;
mod popup;
pub use material::{
    FallbackColor, MaterialEffect, MaterialFallback, MaterialOutcome, MaterialStatus,
};
pub use persistence_worker::{PersistenceCoordinator, PersistenceWork};
pub use popup::{
    PopupAnchor, PopupAnchorRect, PopupDismissReason, PopupLightDismiss, PopupPlacement,
};
mod splash;
pub use splash::{
    LogoInfo, MAX_LOGO_DECODED_BYTES, MAX_LOGO_EDGE, MAX_LOGO_ENCODED_BYTES, SplashAnimation,
    SplashAnimationOutcome, SplashBackground, SplashFailure, SplashLogo, SplashLogoError,
    SplashLogoSource, SplashOutcome, SplashPackageError, SplashSkip, SplashSpec,
    SplashStaticReason, SplashWork,
};
mod window;
mod window_shadow;
pub use window_shadow::{
    WindowShadow, WindowShadowBackend, WindowShadowFallback, WindowShadowOutcome,
    WindowShadowSource, WindowShadowStyle, WindowShadowWork, WindowVisualShape,
};

#[cfg(target_os = "android")]
pub use clipboard::AndroidClipboard;
pub use clipboard::{
    ClipboardHost, MemoryClipboard, SharedClipboardHost, UnsupportedClipboard,
    default_shared_clipboard, read_shared_clipboard, read_shared_clipboard_transfer,
    shared_clipboard, shared_clipboard_change_count, write_shared_clipboard,
    write_shared_clipboard_transfer,
};
#[cfg(feature = "fetch")]
pub use fetch::NativeFetchHost;
pub use fetch::{
    DEFAULT_FETCH_TIMEOUT, FetchCancellation, FetchError, FetchErrorKind, FetchHead, FetchHost,
    FetchPolicy, FetchRequest, FetchResponse, FetchSink, SharedFetchHost, shared_fetch_host,
};
pub use launch::LaunchRequest;
pub use locale::{negotiate_language, preferred_languages};
pub use notification::{
    NotificationAction, NotificationBackendKind, NotificationCapability, NotificationDismissReason,
    NotificationError, NotificationEvent, NotificationOutcome, NotificationPermission,
    NotificationRequest, NotificationSupport, NotificationTimeout,
};
#[doc(hidden)]
pub use paths::__identity_marker_bytes;
pub use paths::{
    ApplicationIdentity, ApplicationLocation, ApplicationPaths, PathEnvironment, PathPlatform,
    PathsError, RuntimeLayout, packaged_resources_base, publish_application_paths,
    published_application_paths,
};
pub use persist::{
    APP_STORAGE_PREFIX, AppSettings, FileStore, FlushStats, KvBackend, LocalStorageAdapter,
    MemoryStore, PersistedWindowGeometry, ProgramStore, RestorationKey, RestorationPath,
    RestorationScopeId, SETTINGS_PREFIX, SharedStore, StoreError, VIEW_STATE_PREFIX,
    ViewStateEnvelope, ViewStateSchemaVersion, ViewStateStore, app_data_dir, memory_store,
    persist_live_window_geometry, restore_window_geometry, shared_store,
};
pub use quit::{QuitReason, QuitReply};
pub use window::{
    CONTENT_ZOOM_RANGE, DisplayBounds, DisplayId, DisplayInfo, DisplayPlace, FullscreenMode,
    FullscreenRequest, HitTestBehavior, HorizontalEdge, InputRegionOutcome, InputRegionRect,
    InputRegionSnapshot, MousePassthroughMode, NativeHitTestClass, RememberedBounds,
    SidewaysResize, SpanResize, SurfacePresentationPolicy, SystemAppearance,
    WindowChromeControlsInset, WindowDescriptor, WindowEvent, WindowGeometry, WindowIcon,
    WindowIconError, WindowId, WindowInteractionCapabilities, WindowLevel, WindowModeState,
    WindowResizeEdge, WindowRole, WindowSurfacePreference, aspect_minimum_size, aspect_window_size,
    clamp_position_to_displays, clear_registered_application_icon, desktop_scale, display_index_at,
    effective_minimum_size, fit_window_to_displays, prefers_native_opaque_surface, reference_scale,
    register_application_icon, resize_span, resolve_window_icon, size_within_limits,
    valid_aspect_ratio, valid_content_zoom, window_resize_edge,
};

/// Experimental Android host capability flags. They are intentionally absent
/// from the default desktop/framework API until Android becomes a supported
/// NanaUI product target.
#[cfg(feature = "experimental-android")]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PlatformCapabilities {
    pub ime: bool,
    pub clipboard: bool,
    /// Host presents via wgpu Surface (Vulkan on Android ARM64).
    pub vulkan_surface: bool,
    /// Nana `DesktopShell` paint wired on this target.
    pub desktop_shell: bool,
    /// One Runtime document fills the Primary region below the system bars.
    pub primary_document: bool,
    /// Runtime controls (appearance page, Text + Input + Switch + Button) paint
    /// through the Scene painter.
    pub control_widget: bool,
    /// Host pointer events inside Primary route into the document.
    pub control_input: bool,
}

#[cfg(feature = "experimental-android")]
impl PlatformCapabilities {
    /// Android ARM64 host: Surface + Primary document controls/input.
    ///
    /// `ime` and `clipboard` are true once GameActivity InputConnection and
    /// JNI `ClipboardManager` are wired. This is not a second product paint
    /// kernel: the host still paints Runtime / UiScene through
    /// `SceneWgpuPainter`.
    pub const fn android_mvp() -> Self {
        Self {
            ime: true,
            clipboard: true,
            vulkan_surface: true,
            desktop_shell: false,
            primary_document: true,
            control_widget: true,
            control_input: true,
        }
    }
}

#[cfg(all(test, feature = "experimental-android"))]
mod tests {
    use super::*;

    #[test]
    fn android_capabilities_do_not_claim_unwired_native_services() {
        let caps = PlatformCapabilities::android_mvp();
        assert!(caps.ime);
        assert!(caps.clipboard);
        assert!(!caps.desktop_shell);
    }

    /// Shared layout fields via [`Default`] — Android does not fork `LayoutStyle`.
    #[test]
    fn experimental_android_shares_layout_fields() {
        let style = nana_ui_core::LayoutStyle::default();
        let _pointer_events: Option<nana_ui_core::PointerEventsSpec> = style.pointer_events;
        let _transform_3d: Option<nana_ui_core::PaintMat4> = style.transforms.transform_3d;
        let _logical_padding: nana_ui_core::LogicalEdges = style.logical_edges.padding;
        let _logical_margin: nana_ui_core::LogicalEdges = style.logical_edges.margin;
        let _logical_inset: nana_ui_core::LogicalEdges = style.logical_edges.inset;
    }

    /// Compile cfg: Android is an experimental host OS, not a product UI target.
    #[test]
    fn android_is_not_a_product_os_cfg() {
        #[cfg(target_os = "android")]
        {
            let _ = SurfacePhase::Pending;
            assert!(!PlatformCapabilities::android_mvp().desktop_shell);
        }
    }
}

/// Experimental Android surface lifecycle owned by the Android host crate.
#[cfg(feature = "experimental-android")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfacePhase {
    /// No native window yet (activity started / paused without window).
    Pending,
    /// `ANativeWindow` available — safe to create wgpu Surface.
    Ready,
    /// Window torn down — drop Surface before the next Ready.
    Destroyed,
}

/// Backend protocol for framework adapters. Applications use WindowService.
pub mod host {
    pub use crate::window::{MousePassthroughMode, WindowCommand};
}
/// The canonical input contract, owned by `nana-ui-input`.
pub use nana_ui_input::{
    CanonicalInputEvent, CommittedText, CompositionInput, CursorIcon, DEFAULT_MAX_TRANSFER_BYTES,
    DataDragInput, DataFormat, DataFormatError, DataTransfer, DeviceId, DragCancelReason,
    DragSessionId, DropAccepts, DropEffect, DropEffects, DropKind, EndpointGeneration,
    FileDragInput, FileDragKind, FocusDirection, HeadlessHostServices, HostServiceError,
    HostServices, InputClaim, InputDisposition, InputEndpoint, InputMetadata, InputModifiers,
    InputPayload, InputSequence, InputSequencer, InputSourceId, InputTimestamp,
    InternalPayloadToken, KeyInput, KeyState, LazyFnProvider, LogicalKey, MAX_MIME_LEN,
    NavigationInput, NavigationIntent, NavigationSource, PhysicalKey, PinchInput, PointerId,
    PointerInput, PointerPhase, PointerType, SurroundingText, TextInputContext, TextInputPurpose,
    TransferAction, TransferCachePolicy, TransferEntry, TransferEntryMeta, TransferError,
    TransferImage, TransferLifetime, TransferOrigin, TransferProvider, UnsupportedHostServices,
    WheelInput, WheelUnit, file_uri_to_path, format_uri_list, gamepad_dpad_navigation,
    parse_uri_list, path_to_file_uri,
};
