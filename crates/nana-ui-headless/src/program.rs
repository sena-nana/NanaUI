//! Backend-neutral retained application contract for headless and hosted runtimes.

use std::fmt;
use std::sync::Arc;
use std::sync::mpsc::TrySendError;
use std::time::Instant;

use nana_ui_core::sort::CompactSort as _;
use nana_ui_core::{CompiledTheme, ThemeAppearance, builtin_theme_arc};
use nana_ui_platform::host::WindowCommand;
use nana_ui_platform::{
    CanonicalInputEvent, InputClaim, InputDisposition, MaterialEffect, MaterialOutcome,
    SharedStore, SystemAppearance, WindowEvent, WindowGeometry, WindowId, WindowShadowOutcome,
    memory_store,
};
use nana_ui_runtime::{
    AccessibilityActionRequest, AccessibilityUpdate, AnimationFrame, FrameworkError, InputProbe,
    StableNodeId, Task,
};

use crate::document_access::DocumentAccessError;
use crate::runtime_document::RuntimeDocument;
use crate::startup::{StartupHandle, StartupStatus, StartupTakeover};
use crate::tasks::TaskPool;
use crate::window_service::{HostRequest, WindowHandle, WindowService};

pub use nana_ui_platform::WindowDescriptor;

/// What a process needs from its GPU backend.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GpuBackendPolicy {
    /// No window needs a compositor visual, so the backend is chosen freely.
    Plain,
    /// Ask for a backend that can present through the platform compositor.
    #[default]
    CompositionCapable,
}

impl GpuBackendPolicy {
    pub const fn wants_composition(self) -> bool {
        matches!(self, Self::CompositionCapable)
    }
}

/// How the compositor blends a window's surface, as the surface negotiated
/// it. Variant names follow WGPU's.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SurfaceAlphaMode {
    Auto,
    /// The surface is shown opaque; its alpha is ignored.
    Opaque,
    /// Colour is premultiplied by alpha before the compositor sees it.
    PreMultiplied,
    /// The compositor multiplies colour by alpha itself.
    PostMultiplied,
    /// Whatever the platform's own surface setting is.
    Inherit,
}

/// Where a window's frames reach the screen. Per window, not per process.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WindowSurfaceTarget {
    /// An HWND (or platform-equivalent) swapchain.
    #[default]
    NativeWindow,
    /// A DirectComposition visual owned by the host's composition tree.
    Composition,
}

impl WindowSurfaceTarget {
    /// Whether the window must be created without a redirection bitmap.
    pub const fn composed(self) -> bool {
        matches!(self, Self::Composition)
    }
}

/// Why a window is not presenting through the target it asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceTargetFallback {
    /// No GPU backend in this process can present that way.
    BackendUnavailable,
    /// The backend was there, but the target's native objects could not be built.
    TargetUnavailable,
}

impl SurfaceTargetFallback {
    /// Diagnostic text for a log or a startup error.
    pub const fn label(self) -> &'static str {
        match self {
            Self::BackendUnavailable => "当前设备没有可用的合成后端",
            Self::TargetUnavailable => "合成目标创建失败，已改用普通窗口呈现",
        }
    }
}

/// Backend-neutral summary of what one window presents.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowPresentationSummary {
    requested: MaterialEffect,
    effective: MaterialOutcome,
    alpha_mode: SurfaceAlphaMode,
    requested_target: WindowSurfaceTarget,
    surface_target: WindowSurfaceTarget,
    target_fallback: Option<SurfaceTargetFallback>,
    shadow: WindowShadowOutcome,
}

impl WindowPresentationSummary {
    #[doc(hidden)]
    pub const fn new(
        requested: MaterialEffect,
        effective: MaterialOutcome,
        alpha_mode: SurfaceAlphaMode,
        requested_target: WindowSurfaceTarget,
        surface_target: WindowSurfaceTarget,
        target_fallback: Option<SurfaceTargetFallback>,
        shadow: WindowShadowOutcome,
    ) -> Self {
        Self {
            requested,
            effective,
            alpha_mode,
            requested_target,
            surface_target,
            target_fallback,
            shadow,
        }
    }

    pub const fn closed() -> Self {
        Self {
            requested: MaterialEffect::Solid,
            effective: MaterialOutcome::chosen_solid(),
            alpha_mode: SurfaceAlphaMode::Opaque,
            requested_target: WindowSurfaceTarget::NativeWindow,
            surface_target: WindowSurfaceTarget::NativeWindow,
            target_fallback: None,
            shadow: WindowShadowOutcome::disabled(),
        }
    }

    pub const fn shadow(&self) -> WindowShadowOutcome {
        self.shadow
    }

    #[doc(hidden)]
    pub fn record_shadow(&mut self, outcome: WindowShadowOutcome) {
        self.shadow = outcome;
    }

    pub const fn requested(&self) -> MaterialEffect {
        self.requested
    }

    pub const fn effective(&self) -> MaterialOutcome {
        self.effective
    }

    pub const fn alpha_mode(&self) -> SurfaceAlphaMode {
        self.alpha_mode
    }

    pub const fn surface_target(&self) -> WindowSurfaceTarget {
        self.surface_target
    }

    pub const fn requested_target(&self) -> WindowSurfaceTarget {
        self.requested_target
    }

    pub const fn target_fallback(&self) -> Option<SurfaceTargetFallback> {
        self.target_fallback
    }

    #[doc(hidden)]
    pub fn needs_material_reset(&self) -> bool {
        self.effective.effect != self.requested
    }
}

/// Access to a window's optional descriptor tag for registry claim matching.
pub trait WindowContextTag {
    fn window_tag(&self) -> Option<&str>;
}

/// Host services that are safe to retain or invoke from backend-neutral program code.
pub struct HeadlessProgramContext<Message: Send + 'static> {
    window_id: WindowId,
    window: Option<WindowHandle>,
    window_tag: Option<Arc<str>>,
    geometry: WindowGeometry,
    presentation: WindowPresentationSummary,
    dispatch: Arc<dyn Fn(WindowId, Message) + Send + Sync>,
    tasks: TaskPool<Message>,
    system_appearance: Option<SystemAppearance>,
    reduced_motion: bool,
    high_contrast: bool,
    reduced_transparency: bool,
    text_scale: Option<f32>,
    content_zoom: f32,
    store: SharedStore,
    startup: StartupHandle,
}

impl<Message: Send + 'static> Clone for HeadlessProgramContext<Message> {
    fn clone(&self) -> Self {
        Self {
            window_id: self.window_id,
            window: self.window.clone(),
            window_tag: self.window_tag.clone(),
            geometry: self.geometry,
            presentation: self.presentation,
            dispatch: Arc::clone(&self.dispatch),
            tasks: self.tasks.clone(),
            system_appearance: self.system_appearance,
            reduced_motion: self.reduced_motion,
            high_contrast: self.high_contrast,
            reduced_transparency: self.reduced_transparency,
            text_scale: self.text_scale,
            content_zoom: self.content_zoom,
            store: Arc::clone(&self.store),
            startup: self.startup.clone(),
        }
    }
}

impl<Message: Send + 'static> WindowContextTag for HeadlessProgramContext<Message> {
    fn window_tag(&self) -> Option<&str> {
        self.window_tag()
    }
}

impl<Message: Send + 'static> HeadlessProgramContext<Message> {
    pub fn new(
        window_id: WindowId,
        geometry: WindowGeometry,
        presentation: WindowPresentationSummary,
        dispatch: Arc<dyn Fn(WindowId, Message) + Send + Sync>,
        tasks: TaskPool<Message>,
        system_appearance: Option<SystemAppearance>,
        startup: StartupHandle,
    ) -> Self {
        Self {
            window_id,
            window: None,
            window_tag: None,
            geometry,
            presentation,
            dispatch,
            tasks,
            system_appearance,
            reduced_motion: false,
            high_contrast: false,
            reduced_transparency: false,
            text_scale: None,
            content_zoom: 1.0,
            store: memory_store(),
            startup,
        }
    }

    pub fn with_reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    pub fn with_high_contrast(mut self, high_contrast: bool) -> Self {
        self.high_contrast = high_contrast;
        self
    }

    pub fn with_reduced_transparency(mut self, reduced: bool) -> Self {
        self.reduced_transparency = reduced;
        self
    }

    pub fn with_text_scale(mut self, scale: Option<f32>) -> Self {
        self.text_scale = scale;
        self
    }

    pub fn with_content_zoom(mut self, zoom: f32) -> Self {
        self.content_zoom = zoom;
        self
    }

    pub fn with_store(mut self, store: SharedStore) -> Self {
        self.store = store;
        self
    }

    pub fn with_windows(mut self, windows: &WindowService) -> Self {
        self.window = Some(windows.handle(self.window_id));
        self
    }

    pub fn with_window_tag(mut self, tag: Option<Arc<str>>) -> Self {
        self.window_tag = tag;
        self
    }

    pub fn windows(&self) -> &WindowService {
        self.window_handle().service()
    }

    pub fn window(&self) -> WindowHandle {
        self.window_handle().clone()
    }

    fn window_handle(&self) -> &WindowHandle {
        self.window
            .as_ref()
            .expect("window service is available in a host")
    }

    #[doc(hidden)]
    pub fn has_window(&self) -> bool {
        self.window.is_some()
    }

    #[doc(hidden)]
    pub fn raw_dispatch(&self) -> &Arc<dyn Fn(WindowId, Message) + Send + Sync> {
        &self.dispatch
    }

    #[doc(hidden)]
    pub fn task_pool(&self) -> &TaskPool<Message> {
        &self.tasks
    }

    pub const fn window_id(&self) -> WindowId {
        self.window_id
    }

    /// Currently focused / key window of the host application, if any.
    pub fn focused_window(&self) -> Option<WindowId> {
        self.window
            .as_ref()
            .and_then(|handle| handle.service().focused_window())
    }

    /// Whether this window is currently the focused / key window.
    pub fn is_window_focused(&self) -> bool {
        self.window.as_ref().is_some_and(WindowHandle::is_focused)
    }

    pub fn window_tag(&self) -> Option<&str> {
        self.window_tag.as_deref()
    }

    pub const fn reduced_motion(&self) -> bool {
        self.reduced_motion
    }

    pub const fn high_contrast(&self) -> bool {
        self.high_contrast
    }

    pub const fn reduced_transparency(&self) -> bool {
        self.reduced_transparency
    }

    pub const fn text_scale(&self) -> Option<f32> {
        self.text_scale
    }

    pub const fn geometry(&self) -> WindowGeometry {
        self.geometry
    }

    pub const fn content_zoom(&self) -> f32 {
        self.content_zoom
    }

    pub fn content_geometry(&self) -> WindowGeometry {
        self.geometry.content(self.content_zoom)
    }

    pub const fn material(&self) -> MaterialOutcome {
        self.presentation.effective()
    }

    pub const fn presentation(&self) -> WindowPresentationSummary {
        self.presentation
    }

    pub const fn system_appearance(&self) -> Option<SystemAppearance> {
        self.system_appearance
    }

    pub fn startup(&self) -> &StartupHandle {
        &self.startup
    }

    pub fn store(&self) -> &SharedStore {
        &self.store
    }

    pub const fn surface_alpha_mode(&self) -> SurfaceAlphaMode {
        self.presentation.alpha_mode()
    }

    /// Queue `message` for the program's `update`, from any thread. It is
    /// applied in the context of this context's window, also when a clone on
    /// another thread or a timer sends it, and in the order the host received
    /// it among the messages of all windows.
    ///
    /// The window may have closed by then. The message still reaches the
    /// program, as the state it reports is often shared: the update's
    /// [`Self::window_id`] stays the sender's, and that window has no
    /// document any more. No other window stands in for it.
    pub fn dispatch(&self, message: Message) {
        (self.dispatch)(self.window_id, message);
    }

    /// Run a Nana Runtime task on host-owned execution infrastructure and
    /// route its completion back through the native event loop, to this
    /// context's window as [`Self::dispatch`] does.
    ///
    /// A task that panics delivers no message: the host records
    /// `host.task_panicked` and its workers keep serving the queue. A caller
    /// that waits for the result should catch the failure inside the task and
    /// return a failure message instead.
    pub fn run_task(&self, task: Task<Message>) -> Result<(), RuntimeTaskError> {
        self.tasks
            .try_send(self.window_id, task)
            .map_err(|error| match error {
                TrySendError::Full(_) => RuntimeTaskError::QueueFull,
                TrySendError::Disconnected(_) => RuntimeTaskError::HostStopped,
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeTaskError {
    QueueFull,
    HostStopped,
}

impl fmt::Display for RuntimeTaskError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::QueueFull => "runtime host task queue is full",
            Self::HostStopped => "runtime host task executor has stopped",
        })
    }
}

impl std::error::Error for RuntimeTaskError {}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum RuntimeRedraw {
    #[default]
    None,
    Window(WindowId),
    Windows(Vec<WindowId>),
    All,
}

impl RuntimeRedraw {
    pub fn for_windows(windows: impl IntoIterator<Item = WindowId>) -> Self {
        let mut windows: Vec<_> = windows.into_iter().collect();
        windows.compact_sort_by_key(|id| id.0);
        windows.dedup();
        match windows.as_slice() {
            [] => Self::None,
            [id] => Self::Window(*id),
            _ => Self::Windows(windows),
        }
    }

    /// Every window either set asks to redraw: `All` absorbs the other side,
    /// `None` adds nothing, and window lists are joined without duplicates.
    #[must_use]
    pub fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::All, _) | (_, Self::All) => Self::All,
            (Self::None, redraw) | (redraw, Self::None) => redraw,
            (left, right) => {
                let into_windows = |redraw| match redraw {
                    Self::Window(id) => vec![id],
                    Self::Windows(ids) => ids,
                    _ => Vec::new(),
                };
                Self::for_windows(into_windows(left).into_iter().chain(into_windows(right)))
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RuntimeProgramUpdate {
    pub redraw: RuntimeRedraw,
    pub window_commands: Vec<WindowCommand>,
    pub exit: bool,
}

impl RuntimeProgramUpdate {
    pub const fn redraw(id: WindowId) -> Self {
        Self {
            redraw: RuntimeRedraw::Window(id),
            window_commands: Vec::new(),
            exit: false,
        }
    }

    pub const fn redraw_all() -> Self {
        Self {
            redraw: RuntimeRedraw::All,
            window_commands: Vec::new(),
            exit: false,
        }
    }

    pub const fn exit() -> Self {
        Self {
            redraw: RuntimeRedraw::None,
            window_commands: Vec::new(),
            exit: true,
        }
    }

    /// Bring `id` in front of the user: shown if hidden, restored if
    /// minimized, and focused as far as the system allows.
    pub fn present(id: WindowId) -> Self {
        Self {
            redraw: RuntimeRedraw::None,
            window_commands: vec![
                WindowCommand::SetMinimized {
                    id,
                    minimized: false,
                },
                WindowCommand::Focus(id),
            ],
            exit: false,
        }
    }

    #[must_use]
    pub fn merge(mut self, other: Self) -> Self {
        self.exit |= other.exit;
        self.window_commands.extend(other.window_commands);
        self.redraw = self.redraw.merge(other.redraw);
        self
    }
}

/// A degraded outcome the host recovered from by dropping the failed
/// callback's effect or skipping one frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostFailure {
    DocumentAccess { window: WindowId, error: String },
    AccessibilityAction { window: WindowId, error: String },
    ImeDispatch { window: WindowId, error: String },
    AnimationFrame { window: WindowId, error: String },
    InputDispatch { window: WindowId, error: String },
    InputHandler { window: WindowId, error: String },
    MissingDocument { window: WindowId },
    FrameDidNotSettle { window: WindowId, error: String },
    ResourceProduction { window: WindowId, error: String },
    UnpaintableScene { window: WindowId, error: String },
    SurfaceRecovery { window: WindowId, error: String },
}

impl HostFailure {
    pub fn window(&self) -> WindowId {
        match self {
            Self::DocumentAccess { window, .. }
            | Self::AccessibilityAction { window, .. }
            | Self::ImeDispatch { window, .. }
            | Self::AnimationFrame { window, .. }
            | Self::InputDispatch { window, .. }
            | Self::InputHandler { window, .. }
            | Self::MissingDocument { window }
            | Self::FrameDidNotSettle { window, .. }
            | Self::ResourceProduction { window, .. }
            | Self::UnpaintableScene { window, .. }
            | Self::SurfaceRecovery { window, .. } => *window,
        }
    }

    pub fn error(&self) -> Option<&str> {
        match self {
            Self::DocumentAccess { error, .. }
            | Self::AccessibilityAction { error, .. }
            | Self::ImeDispatch { error, .. }
            | Self::AnimationFrame { error, .. }
            | Self::InputDispatch { error, .. }
            | Self::InputHandler { error, .. }
            | Self::FrameDidNotSettle { error, .. }
            | Self::ResourceProduction { error, .. }
            | Self::UnpaintableScene { error, .. }
            | Self::SurfaceRecovery { error, .. } => Some(error),
            Self::MissingDocument { .. } => None,
        }
    }

    /// Stable numeric code of the variant, written to diagnostics logs.
    /// Append-only.
    pub fn code(&self) -> u64 {
        match self {
            Self::DocumentAccess { .. } => 1,
            Self::AccessibilityAction { .. } => 2,
            Self::ImeDispatch { .. } => 3,
            Self::AnimationFrame { .. } => 4,
            Self::InputDispatch { .. } => 5,
            Self::InputHandler { .. } => 6,
            Self::MissingDocument { .. } => 7,
            Self::FrameDidNotSettle { .. } => 8,
            Self::ResourceProduction { .. } => 9,
            Self::UnpaintableScene { .. } => 10,
            Self::SurfaceRecovery { .. } => 11,
        }
    }

    /// Count this failure and, at most once per second per variant, record it as a fault.
    #[doc(hidden)]
    pub fn record_diagnostics(&self) {
        use nana_diagnostics::{Throttle, fault, framework::host};
        static THROTTLES: [Throttle; 11] = [const { Throttle::new() }; 11];
        if !nana_diagnostics::enabled(host::FAILURE.severity) {
            return;
        }
        nana_diagnostics::metric!(host::FAILURES);
        let throttle = &THROTTLES[self.code() as usize - 1];
        if !throttle.allow(std::time::Duration::from_secs(1)) {
            return;
        }
        let message = match self.error() {
            Some(error) => format!("{self}: {error}"),
            None => self.to_string(),
        };
        fault!(host::FAILURE, window = self.window().0, kind = self.code(); "{message}");
    }
}

impl fmt::Display for HostFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "host failure on window {}", self.window().0)?;
        match self {
            Self::SurfaceRecovery { .. } => formatter.write_str(": surface recovery pending"),
            Self::DocumentAccess { .. } => formatter.write_str(": document access failed"),
            Self::AccessibilityAction { .. } => {
                formatter.write_str(": accessibility action failed")
            }
            Self::ImeDispatch { .. } => formatter.write_str(": IME dispatch failed"),
            Self::AnimationFrame { .. } => formatter.write_str(": animation handler failed"),
            Self::InputDispatch { .. } => formatter.write_str(": input dispatch failed"),
            Self::InputHandler { .. } => formatter.write_str(": input handler failed"),
            Self::MissingDocument { .. } => formatter.write_str(": no document for window"),
            Self::FrameDidNotSettle { .. } => formatter.write_str(": frame did not settle"),
            Self::ResourceProduction { .. } => formatter.write_str(": resource production failed"),
            Self::UnpaintableScene { .. } => formatter.write_str(": unpaintable UiScene"),
        }
    }
}

/// How every host path reports a failure: record it in diagnostics, then hand it to the program.
pub trait ReportHostFailure {
    fn report_host_failure(&mut self, failure: HostFailure);
}

impl<P: HeadlessProgram> ReportHostFailure for P {
    fn report_host_failure(&mut self, failure: HostFailure) {
        failure.record_diagnostics();
        self.host_failure(failure);
    }
}

/// Canonical GPU-free retained application contract.
pub trait HeadlessProgram: Sized + 'static {
    type Message: Send + 'static;
    type Error: fmt::Display;

    fn initialize(
        context: &HeadlessProgramContext<Self::Message>,
    ) -> Result<(Self, Vec<Self::Message>), Self::Error>;

    fn startup_takeover(&self) -> StartupTakeover {
        StartupTakeover::Immediate
    }

    fn startup_changed(
        &mut self,
        _status: &StartupStatus,
        _context: &HeadlessProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }

    fn with_document<R>(
        &self,
        id: WindowId,
        f: impl FnOnce(&RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError>;

    fn with_document_mut<R>(
        &mut self,
        id: WindowId,
        f: impl FnOnce(&mut RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError>;

    fn update(
        &mut self,
        message: Self::Message,
        context: &HeadlessProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate;

    fn theme(&self) -> Arc<CompiledTheme> {
        builtin_theme_arc(ThemeAppearance::Dark)
    }

    fn theme_for(&self, _id: WindowId) -> Option<Arc<CompiledTheme>> {
        None
    }

    fn resource_fetch_host(&self, _id: WindowId) -> Option<nana_ui_platform::SharedFetchHost> {
        None
    }

    fn prepare_window_frame(
        &mut self,
        _id: WindowId,
        _context: &HeadlessProgramContext<Self::Message>,
    ) {
    }

    fn window_frame_presented(
        &mut self,
        _id: WindowId,
        _context: &HeadlessProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }

    fn bind_window(
        &mut self,
        _id: WindowId,
        _context: &HeadlessProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }

    fn host_failure(&mut self, _failure: HostFailure) {}

    fn claim_input(
        &mut self,
        _id: WindowId,
        _probe: InputProbe<'_>,
        _context: &HeadlessProgramContext<Self::Message>,
    ) -> InputClaim {
        InputClaim::Pass
    }

    fn input_event(
        &mut self,
        _id: WindowId,
        _input: RoutedInput<'_>,
        _context: &HeadlessProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        Ok(RuntimeProgramUpdate::default())
    }

    fn initialize_window(
        &mut self,
        id: WindowId,
        _context: &HeadlessProgramContext<Self::Message>,
    ) -> Result<(), String> {
        let theme = self.theme_for(id).unwrap_or_else(|| self.theme());
        self.with_document_mut(id, |document| {
            document.context_mut().set_theme_tokens(theme).map(|_| ())
        })
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "window document was not initialized".to_string())?
        .map_err(|error| error.to_string())
    }

    fn discard_window(&mut self, _id: WindowId) {}

    fn window_event(
        &mut self,
        event: WindowEvent,
        _context: &HeadlessProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        match event {
            WindowEvent::CloseRequested { id } => RuntimeProgramUpdate {
                window_commands: vec![WindowCommand::Close(id)],
                ..RuntimeProgramUpdate::default()
            },
            _ => RuntimeProgramUpdate::default(),
        }
    }

    fn frame_demand(&self, _id: WindowId) -> FrameDemand {
        FrameDemand::OnDemand
    }

    fn continuous_presentation(&self, _id: WindowId) -> bool {
        false
    }

    fn max_frame_rate(&self, _id: WindowId) -> Option<std::num::NonZeroU32> {
        None
    }

    fn next_wakeup(&self) -> Option<Instant> {
        None
    }

    fn wake(
        &mut self,
        _now: Instant,
        _context: &HeadlessProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }

    fn sync_animation_clock(&mut self, _epoch: Instant) {}

    fn animation_frame(
        &mut self,
        _id: WindowId,
        _frame: AnimationFrame,
        _context: &HeadlessProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        Ok(RuntimeProgramUpdate::default())
    }

    fn take_accessibility_update(&mut self, _id: WindowId) -> Option<AccessibilityUpdate> {
        None
    }

    fn accessibility_action(
        &mut self,
        id: WindowId,
        request: AccessibilityActionRequest,
        _context: &HeadlessProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        let changed = self
            .with_document_mut(id, |document| {
                let document_id = document.document();
                document
                    .context_mut()
                    .apply_accessibility_action(document_id, request)
            })
            .map_err(|error| {
                self.report_host_failure(HostFailure::DocumentAccess {
                    window: id,
                    error: error.to_string(),
                });
                FrameworkError::InvalidInput
            })?
            .transpose()?
            .unwrap_or(false);
        Ok(if changed {
            RuntimeProgramUpdate::redraw(id)
        } else {
            RuntimeProgramUpdate::default()
        })
    }

    #[doc(hidden)]
    fn before_document_flush(&mut self, _id: WindowId) {}

    #[doc(hidden)]
    fn handle_host_window_request(&mut self, _request: HostRequest, _service: &WindowService) {}
}

/// Host boundary: report failed access after the document scope has ended.
pub trait HostDocumentAccess: HeadlessProgram {
    fn read_document<R>(
        &mut self,
        id: WindowId,
        f: impl FnOnce(&RuntimeDocument) -> R,
    ) -> Option<R> {
        match self.with_document(id, f) {
            Ok(value) => value,
            Err(error) => {
                self.report_host_failure(HostFailure::DocumentAccess {
                    window: id,
                    error: error.to_string(),
                });
                None
            }
        }
    }

    fn write_document<R>(
        &mut self,
        id: WindowId,
        f: impl FnOnce(&mut RuntimeDocument) -> R,
    ) -> Option<R> {
        match self.with_document_mut(id, f) {
            Ok(value) => value,
            Err(error) => {
                self.report_host_failure(HostFailure::DocumentAccess {
                    window: id,
                    error: error.to_string(),
                });
                None
            }
        }
    }
}

impl<T: HeadlessProgram> HostDocumentAccess for T {}

/// Run the capture phase for `event` before it routes into `id`'s document.
pub fn capture_input<P: HeadlessProgram>(
    program: &mut P,
    id: WindowId,
    event: &CanonicalInputEvent,
    context: &HeadlessProgramContext<P::Message>,
) -> InputClaim {
    let Some(probe) = program
        .read_document(id, |document| document.context().probe_input(event))
        .flatten()
    else {
        return InputClaim::Pass;
    };
    program.claim_input(id, probe, context)
}

/// Show the program one input event after its controls have handled it: the
/// one place every kind of input ends, assistive technology included.
pub fn observe_input<P: HeadlessProgram>(
    program: &mut P,
    id: WindowId,
    input: RoutedInput<'_>,
    context: &HeadlessProgramContext<P::Message>,
) -> Result<RuntimeProgramUpdate, FrameworkError> {
    let result = program.input_event(id, input, context);
    if let Err(error) = &result {
        program.report_host_failure(HostFailure::InputHandler {
            window: id,
            error: error.to_string(),
        });
    }
    result
}

/// Run an assistive technology's action, then show the program `event`, its
/// [`InputPayload::AccessibilityAction`], as after any other input. A failed
/// action is reported and shows the program nothing.
pub fn perform_accessibility_action<P: HeadlessProgram>(
    program: &mut P,
    id: WindowId,
    request: AccessibilityActionRequest,
    event: &CanonicalInputEvent,
    context: &HeadlessProgramContext<P::Message>,
) -> Result<RuntimeProgramUpdate, FrameworkError> {
    let update = match program.accessibility_action(id, request, context) {
        Ok(update) => update,
        Err(error) => {
            program.report_host_failure(HostFailure::AccessibilityAction {
                window: id,
                error: error.to_string(),
            });
            return Err(error);
        }
    };
    let input = RoutedInput {
        event,
        pointer_hit: None,
        disposition: InputDisposition {
            handled: true,
            prevent_default: true,
            claimed: false,
        },
    };
    let observed = observe_input(program, id, input, context).unwrap_or_default();
    Ok(update.merge(observed))
}

/// One input event together with everything routing learned about it.
#[derive(Debug, Clone, Copy)]
pub struct RoutedInput<'a> {
    pub event: &'a CanonicalInputEvent,
    pub pointer_hit: Option<StableNodeId>,
    pub disposition: nana_ui_platform::InputDisposition,
}

/// Per-target demand; ordinary controls need no periodic clock.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FrameDemand {
    #[default]
    OnDemand,
    At(Instant),
    Continuous(std::num::NonZeroU32),
}

/// Target window of a [`WindowEvent`].
pub fn event_window(event: &WindowEvent) -> WindowId {
    match event {
        WindowEvent::FileDialogRejected { id, .. }
        | WindowEvent::FileDialogCompleted { id, .. }
        | WindowEvent::OpenFailed { id, .. }
        | WindowEvent::MousePassthroughChanged { id, .. }
        | WindowEvent::SkipTaskbarChanged { id, .. }
        | WindowEvent::Ready { id, .. }
        | WindowEvent::Resized { id, .. }
        | WindowEvent::Moved { id, .. }
        | WindowEvent::VisibilityChanged { id, .. }
        | WindowEvent::FocusChanged { id, .. }
        | WindowEvent::ReducedMotionChanged { id, .. }
        | WindowEvent::HighContrastChanged { id, .. }
        | WindowEvent::ReducedTransparencyChanged { id, .. }
        | WindowEvent::TextScaleChanged { id, .. }
        | WindowEvent::PointerPresenceChanged { id, .. }
        | WindowEvent::PassthroughPointerObserved { id, .. }
        | WindowEvent::CloseRequested { id }
        | WindowEvent::Closed { id }
        | WindowEvent::AppearanceChanged { id, .. }
        | WindowEvent::ModeChanged { id, .. }
        | WindowEvent::DisplaysChanged { id, .. }
        | WindowEvent::PopupPlaced { id, .. }
        | WindowEvent::PopupDismissed { id, .. } => *id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redraw_merge_joins_windows_and_lets_all_absorb() {
        let (a, b) = (WindowId(1), WindowId(2));
        assert_eq!(
            RuntimeRedraw::None.merge(RuntimeRedraw::Window(a)),
            RuntimeRedraw::Window(a)
        );
        assert_eq!(
            RuntimeRedraw::Window(a).merge(RuntimeRedraw::Window(a)),
            RuntimeRedraw::Window(a)
        );
        assert_eq!(
            RuntimeRedraw::Window(b).merge(RuntimeRedraw::Windows(vec![a, b])),
            RuntimeRedraw::Windows(vec![a, b])
        );
        assert_eq!(
            RuntimeRedraw::Window(a).merge(RuntimeRedraw::All),
            RuntimeRedraw::All
        );
    }

    #[test]
    fn context_clone_accepts_move_only_messages() {
        fn requires_clone<T: Clone>() {}
        requires_clone::<HeadlessProgramContext<std::sync::mpsc::Receiver<()>>>();
    }
}
