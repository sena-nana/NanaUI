//! Nana-owned winit + wgpu loop for [`nana_ui_renderer::RuntimeProgram`].
//!
//! Paint goes through [`nana_ui_renderer::SceneWgpuPainter`].

mod accessibility;
mod backbuffers;
mod browser;
mod color_sampler;
mod dialogs;
mod display;
mod embedded;
mod host_services;
mod input;
mod manager;
mod output;
mod pipeline_cache;
mod popup;
mod presence;
pub(crate) mod present;
mod production;
mod quit;
mod runner;
mod schedule;
mod startup;
mod tasks;
mod turn;
pub(crate) use tasks::TaskPool;
mod web_surface;
mod window_factory;
mod windows;

#[cfg(test)]
mod tests;

pub use embedded::EmbeddedRuntime;

use accessibility::PendingAccessibility;
use host_services::{NativeWindowServices, WindowInputSource};
use manager::*;
use runner::SceneRunner;
use tasks::spawn_task_workers;
use window_factory::*;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::presentation::{CompositionAvailability, SurfaceHandoff};
use crate::winit_input::WinitInputAdapter;
use nana_ui_core::{RESIZE_HANDLE_SIZE, TITLE_BAR_HEIGHT, ThemeAppearance};
use nana_ui_headless::ProgramDriver;
use nana_ui_platform::host::WindowCommand;
use nana_ui_platform::{
    DisplayBounds, FullscreenRequest, InputPayload, MousePassthroughMode, PointerInput,
    PointerPhase, PointerType, SharedStore, WindowEvent, WindowGeometry, WindowIcon, WindowId,
    WindowLevel, WindowModeState, WindowResizeEdge, WindowRole, clamp_position_to_displays,
    clear_registered_application_icon, persist_live_window_geometry, register_application_icon,
    restore_window_geometry, window_resize_edge,
};
use nana_ui_runtime::{AccessibilityUpdate, Entity, FrameworkError, LayoutViewport, StableNodeId};
use nana_ui_shell::AppearanceSettings;
#[cfg(target_os = "macos")]
use nana_window::set_application_icon_png;
use nana_window::{
    Appearance, FallbackColor, FrameResizeEdge, LiveSizeMove, MaterialOutcome,
    apply_hosted_system_material, arm_frameless_guard, clear_system_material,
    prepare_client_chrome, resize_custom_frame, set_frameless_styles,
};
use winit::application::ApplicationHandler;
use winit::cursor::CursorIcon;
use winit::event::WindowEvent as WinitWindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::icon::{Icon, RgbaIcon};
#[cfg(target_os = "macos")]
use winit::platform::macos::{WindowAttributesMacOS, WindowExtMacOS};
#[cfg(target_os = "windows")]
use winit::platform::windows::{CornerPreference, WindowAttributesWindows, WindowExtWindows};
use winit::raw_window_handle::HasWindowHandle;

#[cfg(not(target_os = "android"))]
use crate::accessibility::HostedAccessibility;
use crate::runtime_host::{
    FrameSchedule, HostDocumentAccess, HostFailure, ReportHostFailure, RuntimeProgram,
    RuntimeProgramContext, RuntimeProgramUpdate, RuntimeRedraw, WindowDescriptor,
};
use crate::{
    HostedGpuError, HostedGpuSurface, HostedRunError, TitleBarDragTracker, WindowChromeAction,
    WindowChromeEvent, WindowChromeState, apply_title_bar_pointer,
    title_bar_hits_window_control as pointer_hits_window_control, window_chrome_actions,
    window_commands_for_chrome_action,
};
use nana_ui_renderer::__framework::{
    NativeContentMirror, NativeContentRenderer, UrlTextureCache, WindowOutputState,
    WindowRequestReceiver,
};
use nana_ui_renderer::output::OutputTraceSnapshot;
use nana_ui_renderer::{
    GpuBackendPolicy, GpuTextureFormat, GpuWorkObservation, HostTextureRegistry, NanaTextShaper,
    OutputWorkObservation, PresentationWork, ResolvedWindowPresentation, RuntimeAnimationClock,
    ScenePaintViewport, ScenePresentationProfile, SceneWgpuPainter, TextureSubscription,
    WindowError, WindowService, WindowSurfaceTarget,
};

const GPU_RETRY_INTERVAL: Duration = Duration::from_secs(2);
const MAX_PROGRAM_DISPATCHES: usize = 32;

/// Run a [`RuntimeProgram`] on the Nana Scene host with `options`: its
/// splash, GPU adapter, pipeline cache and persistent store.
pub fn run_runtime_with<Program: RuntimeProgram>(
    settings: WindowDescriptor,
    options: crate::StartupOptions,
) -> Result<(), HostedRunError> {
    let entry = Instant::now();
    startup::startup_event(startup::StartupMark::Entry, Duration::ZERO);
    let event_loop = EventLoop::new().map_err(HostedRunError::EventLoop)?;
    event_loop.set_control_flow(ControlFlow::Wait);
    if nana_diagnostics::global().is_some() {
        nana_diagnostics::stall::watch_current_thread();
    }
    let (message_tx, message_rx) = mpsc::channel();
    let startup_failure = Arc::new(Mutex::new(None));
    let runner = SceneRunner::<Program>::Loading(Box::new(startup::LoadingStartup {
        proxy: event_loop.create_proxy(),
        message_tx,
        message_rx,
        settings,
        startup_failure: Arc::clone(&startup_failure),
        options,
        entry,
    }));
    let run = event_loop.run_app(runner);
    nana_diagnostics::event!(nana_diagnostics::framework::host::EVENT_LOOP_EXITED);
    run.map_err(HostedRunError::EventLoop)?;
    match startup_failure.lock().ok().and_then(|guard| guard.clone()) {
        Some(message) => Err(HostedRunError::Startup(message)),
        None => Ok(()),
    }
}

pub use nana_ui_renderer::CompositionWork;

/// A running host-driven window move: `window` follows the pointer that
/// `pointer` holds with `button`. The two differ when a window took over a
/// drag that began in another ([`WindowCommand::TakeHeldDrag`]).
#[cfg(any(target_os = "macos", target_os = "windows"))]
#[derive(Debug, Clone, Copy)]
struct FrameMove {
    pointer: WindowId,
    window: WindowId,
    button: i16,
    live: nana_window::LiveFrameMove,
}

struct WindowContext {
    surface_retry: Option<Instant>,
    surface_generation: u64,
    applied_appearance: Option<windows::WindowAppearance>,
    cursor_override: Option<host_services::NativeCursor>,
    cursor_visible_override: Option<bool>,
    passthrough_mode: MousePassthroughMode,
    os_mouse_passthrough: bool,
    material_override: Option<nana_window::MaterialEffect>,
    surface: HostedGpuSurface,
    geometry: WindowGeometry,
    drawable_geometry: WindowGeometry,
    content_zoom: f32,
    maximum_size: Option<(f64, f64)>,
    remembered_bounds: Option<nana_ui_platform::RememberedBounds>,
    input: WinitInputAdapter,
    input_source: WindowInputSource,
    presentation: ResolvedWindowPresentation,
    settings: WindowDescriptor,
    #[cfg(not(target_os = "android"))]
    accessibility: Option<HostedAccessibility>,
    accessibility_pending: PendingAccessibility,
    size_move: LiveSizeMove,
    pen: nana_window::PenInput,
    aspect_conform_pending: bool,
    level: WindowLevel,
    requested_level: WindowLevel,
    presented: std::cell::Cell<bool>,
    mode: Option<WindowModeState>,
    control_visible: bool,
    reported_hidden: bool,
    pending_fullscreen: Option<FullscreenRequest>,
    native_controls_visible: bool,
    native_controls: Option<nana_ui_runtime::StableNodeId>,
    native_controls_box: std::cell::Cell<Option<nana_ui_runtime::LayoutBox>>,
    skip_taskbar: bool,
    skip_taskbar_report: Option<Result<(), WindowError>>,
    pointer_presence: presence::PointerPresence,
    observed_passthrough_pointer: Option<(f32, f32)>,
    surface_handoff: SurfaceHandoff,
    monitor: Option<u128>,
    refresh_rate_millihertz: Option<u32>,
    shadow: nana_window::shadow::WindowShadowState,
    shadow_body: Option<ShadowBody>,
    shadow_reported: nana_window::shadow::ShadowWork,
    interaction: nana_window::interaction::WindowInteractionState,
    interaction_regions: nana_ui_runtime::WindowInteractionRegionBuilder,
    interaction_native_snapshot: Arc<nana_ui_platform::InputRegionSnapshot>,
    underlay: Option<nana_window::Underlay>,
    auxiliary: Option<nana_window::AuxiliaryWindow>,
    popup: Option<popup::PopupSession>,
}

impl WindowContext {
    /// Whether the host stands in for the system in `Forward`: it samples the
    /// pointer and toggles whole-window hit-testing as content comes under it.
    /// A window whose native input shape already has the holes needs neither.
    fn host_forwards_pointer(&self) -> bool {
        self.passthrough_mode == MousePassthroughMode::Forward
            && !self.interaction.owns_input_shape()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ShadowBody {
    revision: nana_ui_scene::SceneChangeStamp,
    size: (f32, f32),
    visible: bool,
    shape: nana_ui_platform::WindowVisualShape,
}

impl Drop for WindowContext {
    fn drop(&mut self) {
        self.shadow.release();
        self.interaction = Default::default();
        self.underlay = None;
        self.auxiliary = None;
        clear_system_material(self.surface.window().as_ref());
    }
}

struct WindowManager<Program: RuntimeProgram> {
    program: Program,
    driver: ProgramDriver<Program::Message>,
    embedded: bool,
    shutting_down: bool,
    wake_deadline: Option<Instant>,
    host_work: Arc<schedule::HostWorkWake>,
    host_work_deadline: Option<Instant>,
    launches: Option<nana_window::LaunchInbox>,
    quit: quit::QuitFlow,
    windows: WindowService,
    window_requests: Option<WindowRequestReceiver>,
    next_window_id: u64,
    turn: turn::Turn<turn::Step<Program>, RuntimeProgramUpdate>,
    trail: turn::Trail,
    browsers: HashMap<(WindowId, String), browser::HostedBrowser>,
    web_surfaces: HashMap<String, web_surface::HostedWebSurface>,
    graphics: crate::HostedGpuShared,
    gpu_backend_policy: GpuBackendPolicy,
    non_client: nana_window::NonClientRenderingStrategy,
    composition: CompositionAvailability,
    painter: Option<SceneWgpuPainter>,
    retained_url_cache: Option<UrlTextureCache>,
    native_renderers: HashMap<GpuTextureFormat, Arc<NativeContentRenderer>>,
    proxy: EventLoopProxy,
    file_dialogs: dialogs::FileDialogs,
    color_samplers: color_sampler::ColorSamplers,
    frame_schedules: HashMap<WindowId, FrameSchedule>,
    window_outputs: HashMap<WindowId, WindowOutputState>,
    producer_frames: production::WindowProducerCache,
    direct_output_traces: HashMap<WindowId, OutputTraceSnapshot>,
    last_presentation_work: HashMap<WindowId, PresentationWork>,
    backbuffers: HashMap<WindowId, backbuffers::WindowBackbuffers>,
    texture_subscriptions: HashMap<
        WindowId,
        (
            nana_ui_scene::SceneChangeStamp,
            Arc<[nana_ui_runtime::TextureSlotName]>,
            TextureSubscription,
        ),
    >,
    texture_redraws: Arc<Mutex<HashSet<WindowId>>>,
    startup_painter: Option<(ScenePresentationProfile, Receiver<startup::StartupPainter>)>,
    pipeline_cache: Option<pipeline_cache::HostPipelineCache>,
    material_redraws: Arc<std::sync::atomic::AtomicBool>,
    material_waker: Option<Arc<dyn Fn() + Send + Sync>>,
    image_targets: Arc<Mutex<HashMap<Arc<str>, HashSet<WindowId>>>>,
    #[allow(clippy::type_complexity)]
    image_window_keys: HashMap<WindowId, (nana_ui_scene::SceneChangeStamp, Arc<[Arc<str>]>)>,
    occluded: HashSet<WindowId>,
    native_content: HashMap<WindowId, NativeContentMirror>,
    /// Layers below the UI surface, for windows that ever drew native content.
    #[cfg(target_os = "macos")]
    native_layers: HashMap<WindowId, nana_window::native_layer::MacosLayerTree>,
    native_chrome_writes: std::cell::Cell<usize>,
    window_contexts: HashMap<WindowId, WindowContext>,
    window_ids: HashMap<winit::window::WindowId, WindowId>,
    closing_windows: HashSet<WindowId>,
    next_gpu_retry: Option<Instant>,
    render_suspended: bool,
    last_theme: ThemeAppearance,
    reduced_motion: bool,
    high_contrast: bool,
    reduced_transparency: bool,
    text_scale: Option<f32>,
    /// Lines one wheel notch scrolls, `[horizontal, vertical]`; `None` where
    /// the platform has no such setting.
    wheel_scroll_lines: Option<[f32; 2]>,
    settings: WindowDescriptor,
    chrome: HashMap<WindowId, WindowChromeSession>,
    startup_failure: Arc<Mutex<Option<String>>>,
    store: SharedStore,
    program_store: SharedStore,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    live_frame_resize: Option<(WindowId, nana_window::LiveFrameResize)>,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    live_frame_move: Option<FrameMove>,
    #[cfg(target_os = "macos")]
    present_transaction_pinned: HashSet<WindowId>,
    #[cfg(target_os = "macos")]
    live_resize_commit: HashMap<WindowId, windows::LiveResizeCoalescer>,
    startup: startup::HostStartup,
    input_generations: HashMap<WindowId, u64>,
    clipboard: nana_ui_platform::SharedClipboardHost,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    cursor_cache: nana_window::cursor::PlatformCursorCache,
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    winit_custom_cursors: HashMap<(u64, u32), winit::cursor::CustomCursor>,
    pending_icons: Option<Receiver<SceneIcons>>,
    notifications: nana_window::NotificationHost,
    last_displays: Vec<nana_ui_platform::DisplayInfo>,
    scratch_window_ids: Vec<WindowId>,
    pub(super) turn_dirty: bool,
    popup_focus: popup::LightDismissTimers,
    startup_messages: VecDeque<Program::Message>,
}

pub(super) struct WindowChromeSession {
    state: WindowChromeState,
    drag: TitleBarDragTracker,
}

impl WindowChromeSession {
    fn new(id: WindowId) -> Self {
        Self {
            state: WindowChromeState::for_window(
                id,
                nana_ui_core::WindowChrome::platform_default(),
            ),
            drag: TitleBarDragTracker::default(),
        }
    }
}
