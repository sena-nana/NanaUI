//! Desktop winit/AccessKit/native-window host for NanaUI.

#![recursion_limit = "256"]

#[cfg(target_env = "ohos")]
compile_error!(
    "nana-ui-host-desktop is a desktop host; on OHOS embed SceneWgpuPainter in the app's own XComponent host (docs/reference/ohos.md)"
);

#[cfg(not(target_os = "android"))]
mod accessibility;
pub mod application;
mod external_drag;
mod host_diagnostics;
pub mod hosted_context;
pub mod native_browser;
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub mod native_surface;
pub mod presentation;
#[cfg(feature = "dock")]
pub mod runtime_dock;
pub mod runtime_host;
pub mod scene_host;
pub mod settings;
pub mod staged;
pub mod startup;
#[cfg(test)]
mod test_gpu;
pub mod web_surface;
pub mod window_chrome;
pub mod window_registry;
pub mod window_service;
mod window_shadow;
mod winit_input;

pub use application::{ApplicationState, ApplicationWindow, RuntimeApplication};
#[cfg(feature = "wgpu-interop")]
pub use hosted_context::HostedSurfaceFrame;
pub use hosted_context::{
    HostedGpuContext, HostedGpuError, HostedGpuShared, HostedGpuSurface, HostedRunError,
    HostedSurfaceMode,
};
pub use nana_app_icon::{default_window_icon, window_icon_from_png};
#[cfg(target_os = "windows")]
pub use nana_window::composition::{
    WindowsComposition, WindowsCompositionError, WindowsCompositionRect, WindowsCompositionTree,
    WindowsCompositionWork, WindowsNativeVisual,
};
#[cfg(target_os = "macos")]
pub use nana_window::native_layer::{
    MacosLayerError, MacosLayerRect, MacosLayerTree, MacosNativeVisual,
};
pub use nana_window::{
    NativeBackgroundInputMonitor, apply_hosted_system_material, hosted_platform_material_support,
    install_menu_bar, is_application_foreground, menu_bar_support,
};
pub use native_browser::{
    BrowserCommand, BrowserEvent, BrowserPolicy, BrowserRect, BrowserState, NativeBrowserEvent,
    NativeBrowserRequest,
};
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub use native_surface::{
    NativeSurface, NativeSurfaceConfigureStatus, NativeSurfaceError, NativeSurfaceFrame,
    NativeVisual,
};
pub use presentation::{DesktopWindowPresentationExt, NativeChromePolicy};
#[cfg(feature = "dock")]
pub use runtime_dock::{dock_workspace_window_id, runtime_dock_window_update};
pub use runtime_host::{DesktopProgramContextExt, run_runtime};
pub use scene_host::{CompositionWork, EmbeddedRuntime, run_runtime_with};
pub use settings::{hosted_window_material_modes, window_material_effect};
pub use staged::{Launch, LaunchError, LaunchMessage, LaunchUpdate, Staged};
pub use startup::{
    SplashAnimation, SplashAnimationOutcome, SplashBackground, SplashFailure, SplashLogo,
    SplashLogoSource, SplashOutcome, SplashPackageError, SplashSkip, SplashSpec, StartupError,
    StartupHandle, StartupOptions, StartupPhase, StartupStatus, StartupTakeover, StartupTicket,
    StartupTimeline, StartupWork, validate_logo,
};
pub use web_surface::{
    WebError, WebFrame, WebFrameSink, WebSurfaceCommand, WebSurfaceDesc, WebSurfaceEvent,
    WebSurfaceNotice, WebSurfaceRequest,
};
pub use window_chrome::{
    TitleBarDragTracker, WindowChrome, WindowChromeAction, WindowChromeEvent, WindowChromeState,
    WindowControlMode, apply_title_bar_pointer, title_bar_hits_window_control,
    window_chrome_actions, window_commands_for_chrome_action,
};
pub use window_registry::WindowRegistry;
pub use window_service::{
    DesktopWindowHandleExt, SurfacePresentMode, WindowCapture, WindowCursor, WindowDescriptor,
    WindowEffects, WindowError, WindowHandle, WindowInteraction, WindowLevel, WindowRequest,
    WindowService, WindowSurfaceInfo, WindowSurfacePreference,
};

/// Native event-loop integration for advanced hosts.
pub mod platform_host {
    pub use crate::scene_host::EmbeddedRuntime;
}

// Shared renderer & GPU re-exports used internally and by umbrella/consumer crates.
pub use nana_ui_renderer::{
    FrameDemand, GpuBackendPolicy, HostFailure, ReportHostFailure, ResolvedWindowPresentation,
    RoutedInput, RuntimeProgram, RuntimeProgramContext, RuntimeProgramUpdate, RuntimeRedraw,
    RuntimeTaskError, SurfaceAlphaMode, SurfaceTargetFallback, WindowSurfaceTarget,
};
