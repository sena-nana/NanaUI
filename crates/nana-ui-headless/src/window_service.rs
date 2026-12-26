//! Backend-neutral thread-safe window requests.

use nana_ui_platform::host::WindowCommand;
use nana_ui_platform::{
    DisplayInfo, FullscreenRequest, InputRegionOutcome, InputRegionSnapshot, MaterialEffect,
    MaterialOutcome, MousePassthroughMode, WindowFocusTracker, WindowId,
    WindowInteractionCapabilities, WindowResizeEdge,
};
use std::{
    any::Any,
    future::Future,
    pin::Pin,
    sync::{Arc, Condvar, Mutex, mpsc},
    task::{Context, Poll, Waker},
    thread::ThreadId,
};

pub use nana_ui_platform::{WindowDescriptor, WindowLevel, WindowSurfacePreference};

/// The mode configured on a window surface, not a measured display cadence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfacePresentMode {
    AutoVsync,
    AutoNoVsync,
    Fifo,
    FifoRelaxed,
    Immediate,
    Mailbox,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowError {
    HostStopped,
    /// The host has not yet processed its bounded request backlog.
    QueueFull,
    WindowClosed,
    InvalidParameter(String),
    Unsupported(String),
    InitializationFailed(String),
    OperationFailed(String),
    HostThreadWait,
}

impl std::fmt::Display for WindowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for WindowError {}

struct Completion<T> {
    value: Option<Result<T, WindowError>>,
    waker: Option<Waker>,
}

struct Shared<T> {
    state: Mutex<Completion<T>>,
    ready: Condvar,
}

trait RequestSlot<T>: Send + Sync {
    fn wait_result(&self) -> Result<T, WindowError>;
    fn try_take_result(&self) -> Option<Result<T, WindowError>>;
    fn poll_result(&self, cx: &mut Context<'_>) -> Poll<Result<T, WindowError>>;
}

impl<T: Send + 'static> RequestSlot<T> for Shared<T> {
    fn wait_result(&self) -> Result<T, WindowError> {
        let mut state = self.state.lock().unwrap();
        loop {
            if let Some(value) = state.value.take() {
                return value;
            }
            state = self.ready.wait(state).unwrap();
        }
    }

    fn try_take_result(&self) -> Option<Result<T, WindowError>> {
        self.state.lock().unwrap().value.take()
    }

    fn poll_result(&self, cx: &mut Context<'_>) -> Poll<Result<T, WindowError>> {
        let mut state = self.state.lock().unwrap();
        if let Some(value) = state.value.take() {
            Poll::Ready(value)
        } else {
            state.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}

struct SharedSlot<T> {
    shared: Arc<Shared<T>>,
}

impl<T: Send + 'static> RequestSlot<T> for SharedSlot<T> {
    fn wait_result(&self) -> Result<T, WindowError> {
        self.shared.wait_result()
    }

    fn try_take_result(&self) -> Option<Result<T, WindowError>> {
        self.shared.try_take_result()
    }

    fn poll_result(&self, cx: &mut Context<'_>) -> Poll<Result<T, WindowError>> {
        self.shared.poll_result(cx)
    }
}

struct MappedSlot<T, F> {
    inner: Arc<dyn RequestSlot<T>>,
    map: Mutex<Option<F>>,
}

impl<T: Send + 'static, U: Send + 'static, F: FnOnce(T) -> U + Send + 'static> RequestSlot<U>
    for MappedSlot<T, F>
{
    fn wait_result(&self) -> Result<U, WindowError> {
        self.inner.wait_result().map(|value| {
            let map = self
                .map
                .lock()
                .unwrap()
                .take()
                .expect("mapped window request consumed more than once");
            map(value)
        })
    }

    fn try_take_result(&self) -> Option<Result<U, WindowError>> {
        self.inner.try_take_result().map(|result| {
            result.map(|value| {
                let map = self
                    .map
                    .lock()
                    .unwrap()
                    .take()
                    .expect("mapped window request consumed more than once");
                map(value)
            })
        })
    }

    fn poll_result(&self, cx: &mut Context<'_>) -> Poll<Result<U, WindowError>> {
        self.inner.poll_result(cx).map(|result| {
            result.map(|value| {
                let map = self
                    .map
                    .lock()
                    .unwrap()
                    .take()
                    .expect("mapped window request consumed more than once");
                map(value)
            })
        })
    }
}

/// A request may be awaited anywhere, or waited on from a worker thread.
#[must_use = "observe the result to detect rejected window operations"]
pub struct WindowRequest<T> {
    slot: Arc<dyn RequestSlot<T>>,
    host_thread: ThreadId,
}

#[doc(hidden)]
pub struct Reply<T>(Arc<Shared<T>>, bool);

impl<T> Reply<T> {
    pub fn finish(mut self, value: Result<T, WindowError>) {
        self.1 = true;
        let waker = {
            let mut state = self.0.state.lock().unwrap();
            state.value = Some(value);
            state.waker.take()
        };
        self.0.ready.notify_all();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl<T> Drop for Reply<T> {
    fn drop(&mut self) {
        if self.1 {
            return;
        }
        let waker = {
            let mut state = self.0.state.lock().unwrap();
            if state.value.is_none() {
                state.value = Some(Err(WindowError::HostStopped));
            }
            state.waker.take()
        };
        self.0.ready.notify_all();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

#[doc(hidden)]
pub fn pair_for_host<T: Send + 'static>(host_thread: ThreadId) -> (WindowRequest<T>, Reply<T>) {
    WindowRequest::pair(host_thread)
}

impl<T: Send + 'static> WindowRequest<T> {
    fn pair(host_thread: ThreadId) -> (Self, Reply<T>) {
        let shared = Arc::new(Shared {
            state: Mutex::new(Completion {
                value: None,
                waker: None,
            }),
            ready: Condvar::new(),
        });
        (
            Self {
                slot: Arc::new(SharedSlot {
                    shared: shared.clone(),
                }),
                host_thread,
            },
            Reply(shared, false),
        )
    }

    pub fn wait(self) -> Result<T, WindowError> {
        if std::thread::current().id() == self.host_thread {
            return Err(WindowError::HostThreadWait);
        }
        self.slot.wait_result()
    }

    pub fn try_take(&mut self) -> Option<Result<T, WindowError>> {
        self.slot.try_take_result()
    }

    #[doc(hidden)]
    pub fn map<U: Send + 'static>(
        self,
        map: impl FnOnce(T) -> U + Send + 'static,
    ) -> WindowRequest<U> {
        let host_thread = self.host_thread;
        WindowRequest {
            slot: Arc::new(MappedSlot {
                inner: self.slot,
                map: Mutex::new(Some(map)),
            }),
            host_thread,
        }
    }
}

impl<T: Send + 'static> Future for WindowRequest<T> {
    type Output = Result<T, WindowError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        self.slot.poll_result(cx)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowCursor {
    /// Restore Runtime/CSS cursor selection.
    Automatic,
    Default,
    Pointer,
    Text,
    Move,
    Grab,
    Grabbing,
    NotAllowed,
    Crosshair,
    Help,
    Wait,
    Progress,
    ZoomIn,
    ZoomOut,
    /// Hide the system cursor. Does not load a custom image.
    None,
    /// Custom raster or vector cursor with explicit hotspot and system fallback.
    Custom(nana_ui_core::CustomCursorSpec),
}

#[doc(hidden)]
#[expect(
    clippy::large_enum_variant,
    reason = "boxing `Command` touches every platform host's match arms"
)]
pub enum Control {
    Command(WindowCommand),
    Visible(bool),
    Size((f64, f64)),
    MinSize(Option<(f64, f64)>),
    MaxSize(Option<(f64, f64)>),
    Resizable(bool),
    Level(WindowLevel),
    Cursor(WindowCursor),
    CursorVisible(bool),
    ContentProtected(bool),
    Redraw,
    Resize(WindowResizeEdge),
}

type HostRejectFn = Box<dyn FnOnce(Box<dyn Any + Send>, WindowError) + Send>;

#[doc(hidden)]
pub struct HostRequest {
    payload: Option<Box<dyn Any + Send>>,
    on_reject: Option<HostRejectFn>,
}

impl HostRequest {
    pub fn into_payload(mut self) -> Option<Box<dyn Any + Send>> {
        self.on_reject = None;
        self.payload.take()
    }

    fn reject(mut self, error: WindowError) {
        if let (Some(payload), Some(on_reject)) = (self.payload.take(), self.on_reject.take()) {
            on_reject(payload, error);
        }
    }
}

impl Drop for HostRequest {
    fn drop(&mut self) {
        if let (Some(payload), Some(on_reject)) = (self.payload.take(), self.on_reject.take()) {
            on_reject(payload, WindowError::HostStopped);
        }
    }
}

#[doc(hidden)]
pub enum Request {
    Material(WindowId, u64, MaterialEffect, Reply<MaterialOutcome>),
    InteractionCapabilities(WindowId, u64, Reply<WindowInteractionCapabilities>),
    InteractionOutcome(WindowId, u64, Reply<InputRegionOutcome>),
    InteractionSnapshot(WindowId, u64, Reply<InputRegionSnapshot>),
    Displays(Reply<Vec<DisplayInfo>>),
    PointerPosition(WindowId, u64, Reply<Option<(f32, f32)>>),
    ScreenToContentPoint(WindowId, u64, [f32; 2], Reply<Option<[f32; 2]>>),
    Create(Box<WindowDescriptor>, Reply<WindowHandle>),
    Control(WindowId, u64, Box<Control>, Reply<()>),
    Host(HostRequest),
}

impl Request {
    pub fn reject(self, error: WindowError) {
        match self {
            Self::Material(_, _, _, reply) => reply.finish(Err(error)),
            Self::InteractionCapabilities(_, _, reply) => reply.finish(Err(error)),
            Self::InteractionOutcome(_, _, reply) => reply.finish(Err(error)),
            Self::InteractionSnapshot(_, _, reply) => reply.finish(Err(error)),
            Self::Displays(reply) => reply.finish(Err(error)),
            Self::PointerPosition(_, _, reply) => reply.finish(Err(error)),
            Self::ScreenToContentPoint(_, _, _, reply) => reply.finish(Err(error)),
            Self::Create(_, reply) => reply.finish(Err(error)),
            Self::Control(_, _, _, reply) => reply.finish(Err(error)),
            Self::Host(host) => host.reject(error),
        }
    }
}

#[derive(Clone)]
pub struct WindowService {
    sender: mpsc::SyncSender<Request>,
    wake: Arc<dyn Fn() + Send + Sync>,
    host_thread: ThreadId,
    identities: Arc<Mutex<(u64, std::collections::HashMap<WindowId, u64>)>>,
    focus: Arc<Mutex<WindowFocusTracker<WindowId>>>,
}

impl WindowService {
    #[doc(hidden)]
    pub fn channel(wake: Arc<dyn Fn() + Send + Sync>) -> (Self, mpsc::Receiver<Request>) {
        let (sender, receiver) = mpsc::sync_channel(1024);
        (
            Self {
                sender,
                wake,
                host_thread: std::thread::current().id(),
                identities: Arc::new(Mutex::new((0, std::collections::HashMap::new()))),
                focus: Arc::new(Mutex::new(WindowFocusTracker::new())),
            },
            receiver,
        )
    }

    #[doc(hidden)]
    pub fn host_thread(&self) -> ThreadId {
        self.host_thread
    }

    fn submit(&self, request: Request) {
        match self.sender.try_send(request) {
            Ok(()) => (self.wake)(),
            Err(mpsc::TrySendError::Full(request)) => request.reject(WindowError::QueueFull),
            Err(mpsc::TrySendError::Disconnected(request)) => {
                request.reject(WindowError::HostStopped)
            }
        }
    }

    #[doc(hidden)]
    pub fn submit_host(
        &self,
        payload: Box<dyn Any + Send>,
        on_reject: impl FnOnce(Box<dyn Any + Send>, WindowError) + Send + 'static,
    ) {
        self.submit(Request::Host(HostRequest {
            payload: Some(payload),
            on_reject: Some(Box::new(on_reject)),
        }));
    }

    pub fn create_window(&self, descriptor: WindowDescriptor) -> WindowRequest<WindowHandle> {
        let (request, reply) = WindowRequest::pair(self.host_thread);
        if let Err(error) = validate_descriptor(&descriptor) {
            reply.finish(Err(error));
            return request;
        }
        self.submit(Request::Create(Box::new(descriptor), reply));
        request
    }

    /// Displays connected now, enumerated on the window thread.
    pub fn displays(&self) -> WindowRequest<Vec<DisplayInfo>> {
        let (request, reply) = WindowRequest::pair(self.host_thread);
        self.submit(Request::Displays(reply));
        request
    }

    /// Map a global logical screen point (the coordinate space of
    /// [`PointerInput::screen_x`](nana_ui_platform::PointerInput::screen_x))
    /// into `id`'s content logical coordinates, accounting for display scale,
    /// platform origin rules, client surface offset, and content zoom. Returns
    /// `Ok(None)` when the point lies outside `id`'s content area.
    pub fn screen_to_content_point(
        &self,
        id: WindowId,
        screen_position: [f32; 2],
    ) -> WindowRequest<Option<[f32; 2]>> {
        let (request, reply) = WindowRequest::pair(self.host_thread);
        let Some(generation) = self.identities.lock().unwrap().1.get(&id).copied() else {
            reply.finish(Err(WindowError::WindowClosed));
            return request;
        };
        self.submit(Request::ScreenToContentPoint(
            id,
            generation,
            screen_position,
            reply,
        ));
        request
    }

    #[doc(hidden)]
    pub fn register(&self, id: WindowId) {
        let mut identities = self.identities.lock().unwrap();
        identities.0 = identities
            .0
            .checked_add(1)
            .expect("window generations exhausted");
        let generation = identities.0;
        identities.1.insert(id, generation);
    }

    #[doc(hidden)]
    pub fn unregister(&self, id: WindowId) {
        self.identities.lock().unwrap().1.remove(&id);
        self.focus.lock().unwrap().remove_window(&id);
    }

    #[doc(hidden)]
    pub fn set_window_focused(&self, id: WindowId, focused: bool) {
        self.focus.lock().unwrap().set_window_focused(id, focused);
    }

    /// Currently focused / key window hosted by this service, if any.
    pub fn focused_window(&self) -> Option<WindowId> {
        self.focus.lock().unwrap().focused_window().copied()
    }

    /// Whether `id` is currently the focused / key window.
    pub fn is_window_focused(&self, id: WindowId) -> bool {
        self.focus.lock().unwrap().is_window_focused(&id)
    }

    /// Whether any window hosted by this service currently has focus.
    pub fn has_focused_window(&self) -> bool {
        self.focus.lock().unwrap().is_application_foreground()
    }

    #[doc(hidden)]
    pub fn is_current(&self, id: WindowId, generation: u64) -> bool {
        self.identities.lock().unwrap().1.get(&id) == Some(&generation)
    }

    #[doc(hidden)]
    pub fn handle(&self, id: WindowId) -> WindowHandle {
        let generation = self
            .identities
            .lock()
            .unwrap()
            .1
            .get(&id)
            .copied()
            .unwrap_or(0);
        WindowHandle {
            id,
            generation,
            service: self.clone(),
        }
    }
}

#[derive(Clone)]
pub struct WindowHandle {
    id: WindowId,
    generation: u64,
    service: WindowService,
}

impl WindowHandle {
    /// Where the pointer is over this window, in its logical client pixels;
    /// `None` while it is elsewhere or the platform cannot say (Wayland). It
    /// is sampled from the system, not from this window's events, so it also
    /// answers while mouse passthrough hands every event to what lies behind:
    /// a click-through window can still follow the pointer over itself.
    /// Another window on top is not accounted for.
    pub fn pointer_position(&self) -> WindowRequest<Option<(f32, f32)>> {
        let (request, reply) = WindowRequest::pair(self.service.host_thread);
        self.service
            .submit(Request::PointerPosition(self.id, self.generation, reply));
        request
    }

    /// Map a global logical screen point into this window's content logical
    /// coordinates; see [`WindowService::screen_to_content_point`].
    pub fn screen_to_content_point(
        &self,
        screen_position: [f32; 2],
    ) -> WindowRequest<Option<[f32; 2]>> {
        let (request, reply) = WindowRequest::pair(self.service.host_thread);
        self.service.submit(Request::ScreenToContentPoint(
            self.id,
            self.generation,
            screen_position,
            reply,
        ));
        request
    }

    pub fn capture(&self) -> WindowCapture {
        WindowCapture(self.clone())
    }

    pub fn effects(&self) -> WindowEffects {
        WindowEffects(self.clone())
    }

    pub fn interaction(&self) -> WindowInteraction {
        WindowInteraction(self.clone())
    }

    pub fn set_icon(&self, icon: Option<nana_ui_platform::WindowIcon>) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::SetIcon {
            id: self.id,
            icon,
        }))
    }

    pub fn set_menu_bar(&self, bar: Option<nana_ui_core::MenuBar>) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::SetMenuBar {
            id: self.id,
            bar,
        }))
    }

    pub fn open_file_dialog(&self, request: nana_ui_core::FileDialogRequest) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::OpenFileDialog {
            id: self.id,
            request,
        }))
    }

    pub fn focus(&self) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::Focus(self.id)))
    }

    pub fn set_minimized(&self, minimized: bool) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::SetMinimized {
            id: self.id,
            minimized,
        }))
    }

    pub fn set_maximized(&self, maximized: bool) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::SetMaximized {
            id: self.id,
            maximized,
        }))
    }

    pub fn id(&self) -> WindowId {
        self.id
    }

    #[doc(hidden)]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether this window is currently the host's focused / key window.
    pub fn is_focused(&self) -> bool {
        self.service.is_window_focused(self.id)
    }

    #[doc(hidden)]
    pub fn service(&self) -> &WindowService {
        &self.service
    }

    fn control(&self, control: Control) -> WindowRequest<()> {
        let (request, reply) = WindowRequest::pair(self.service.host_thread);
        self.service.submit(Request::Control(
            self.id,
            self.generation,
            Box::new(control),
            reply,
        ));
        request
    }

    pub fn set_title(&self, title: impl Into<String>) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::SetTitle {
            id: self.id,
            title: title.into(),
        }))
    }

    pub fn set_visible(&self, visible: bool) -> WindowRequest<()> {
        self.control(Control::Visible(visible))
    }

    pub fn set_size(&self, size: (f64, f64)) -> WindowRequest<()> {
        self.control(Control::Size(size))
    }

    pub fn set_min_size(&self, size: Option<(f64, f64)>) -> WindowRequest<()> {
        self.control(Control::MinSize(size))
    }

    pub fn set_max_size(&self, size: Option<(f64, f64)>) -> WindowRequest<()> {
        self.control(Control::MaxSize(size))
    }

    /// Change both client size limits at once (`None` removes one); a
    /// windowed window outside them is resized into them. See
    /// `WindowCommand::SetSizeLimits`.
    pub fn set_size_limits(
        &self,
        minimum: Option<(f64, f64)>,
        maximum: Option<(f64, f64)>,
    ) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::SetSizeLimits {
            id: self.id,
            minimum,
            maximum,
        }))
    }

    /// Set or clear the minimum client size in content logical units. When
    /// `Some`, the host automatically scales it by the active content zoom
    /// whenever [`Self::set_content_zoom`] changes; see
    /// `WindowDescriptor::min_content_size`.
    pub fn set_min_content_size(&self, minimum: Option<(f64, f64)>) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::SetMinContentSize {
            id: self.id,
            minimum,
        }))
    }

    /// Have this window opened at `bounds` next time, not where it stands,
    /// while it takes another frame for a while; `None` ends that. See
    /// `WindowCommand::SetRememberedBounds`.
    pub fn set_remembered_bounds(
        &self,
        bounds: Option<nana_ui_platform::RememberedBounds>,
    ) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::SetRememberedBounds {
            id: self.id,
            bounds,
        }))
    }

    /// Re-anchor this popup window, or release it with `None`; see
    /// `WindowDescriptor::popup`. The host places it at once and reports the
    /// outcome as `WindowEvent::PopupPlaced`. To change the size an anchored
    /// popup asks for, call [`Self::set_size`]: the host caps it to the work
    /// area and places the window again.
    pub fn set_popup_anchor(
        &self,
        anchor: Option<nana_ui_platform::PopupAnchor>,
    ) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::SetPopupAnchor {
            id: self.id,
            anchor,
        }))
    }

    pub fn set_position(&self, position: (f32, f32)) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::Move {
            id: self.id,
            position,
        }))
    }

    /// Lock the client area to `ratio` (width over height), or release it
    /// with `None`; see `WindowDescriptor::content_aspect_ratio`.
    pub fn set_content_aspect_ratio(&self, ratio: Option<f32>) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::SetContentAspectRatio {
            id: self.id,
            ratio,
        }))
    }

    /// Zoom everything this window's UI draws by `zoom` (1.0 is none) on top
    /// of the display scale: fixed widths, borders, icons, text and hit
    /// testing together. The window keeps its size and is not recreated;
    /// see `WindowCommand::SetContentZoom`.
    pub fn set_content_zoom(&self, zoom: f32) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::SetContentZoom {
            id: self.id,
            zoom,
        }))
    }

    pub fn set_resizable(&self, resizable: bool) -> WindowRequest<()> {
        self.control(Control::Resizable(resizable))
    }

    /// `None` leaves fullscreen. A display that is not connected fails with
    /// `InvalidParameter` and leaves the window unchanged; the effective mode
    /// arrives as `WindowEvent::ModeChanged`.
    pub fn set_fullscreen(&self, fullscreen: Option<FullscreenRequest>) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::SetFullscreen {
            id: self.id,
            fullscreen,
        }))
    }

    pub fn set_window_level(&self, level: WindowLevel) -> WindowRequest<()> {
        self.control(Control::Level(level))
    }

    /// Show or hide the taskbar entry. Platforms without a per-window entry
    /// fail with `Unsupported`; the effective state also arrives as
    /// `WindowEvent::SkipTaskbarChanged`.
    pub fn set_skip_taskbar(&self, skip_taskbar: bool) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::SetSkipTaskbar {
            id: self.id,
            skip_taskbar,
        }))
    }

    pub fn set_cursor(&self, cursor: WindowCursor) -> WindowRequest<()> {
        self.control(Control::Cursor(cursor))
    }

    pub fn set_cursor_visible(&self, visible: bool) -> WindowRequest<()> {
        self.control(Control::CursorVisible(visible))
    }

    pub fn request_redraw(&self) -> WindowRequest<()> {
        self.control(Control::Redraw)
    }

    /// Continues the drag held on `from` as a move of this window; see
    /// [`WindowCommand::TakeHeldDrag`].
    pub fn take_held_drag(&self, from: WindowId, grab: (f32, f32)) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::TakeHeldDrag {
            id: self.id,
            from,
            grab,
        }))
    }

    /// Starts a native drag from the press being handled; the host then ends the
    /// gesture with a pointer `Cancel`. macOS requires a left-button press event.
    pub fn begin_drag(&self) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::Drag(self.id)))
    }

    pub fn begin_resize(&self, edge: WindowResizeEdge) -> WindowRequest<()> {
        self.control(Control::Resize(edge))
    }

    pub fn set_mouse_passthrough(&self, enabled: bool) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::SetMousePassthrough {
            id: self.id,
            enabled,
        }))
    }

    /// Host-owned Forward passthrough: sample the global pointer and recover
    /// hit-testing over opaque or interactive content. Widgets never see HWND.
    pub fn set_mouse_passthrough_forward(&self, enabled: bool) -> WindowRequest<()> {
        self.control(Control::Command(
            WindowCommand::SetMousePassthroughForward {
                id: self.id,
                enabled,
            },
        ))
    }

    pub fn set_mouse_passthrough_mode(&self, mode: MousePassthroughMode) -> WindowRequest<()> {
        match mode {
            MousePassthroughMode::Off => self.set_mouse_passthrough(false),
            MousePassthroughMode::Passthrough => self.set_mouse_passthrough(true),
            MousePassthroughMode::Forward => self.set_mouse_passthrough_forward(true),
        }
    }

    pub fn close(&self) -> WindowRequest<()> {
        self.control(Control::Command(WindowCommand::Close(self.id)))
    }
}

#[doc(hidden)]
pub fn validate_descriptor(descriptor: &WindowDescriptor) -> Result<(), WindowError> {
    validate_size(descriptor.initial_size)?;
    validate_size(descriptor.minimum_size)?;
    if let Some(min_content) = descriptor.min_content_size {
        validate_size(min_content)?;
    }
    if let Some(key) = descriptor.persist_key.as_deref() {
        nana_ui_platform::RestorationKey::new(key).map_err(|error| {
            WindowError::InvalidParameter(format!("persist_key is invalid: {error}"))
        })?;
    }
    if descriptor
        .initial_position
        .is_some_and(|(x, y)| !x.is_finite() || !y.is_finite())
    {
        return Err(WindowError::InvalidParameter(
            "position must be finite".into(),
        ));
    }
    if descriptor.content_aspect_ratio.is_some()
        && nana_ui_platform::valid_aspect_ratio(descriptor.content_aspect_ratio).is_none()
    {
        return Err(WindowError::InvalidParameter(
            "content aspect ratio must be finite and positive".into(),
        ));
    }
    if descriptor.modal && descriptor.parent.is_none() {
        return Err(WindowError::InvalidParameter(
            "modal window requires a parent".into(),
        ));
    }
    if descriptor.role == nana_ui_platform::WindowRole::Underlay
        && (descriptor.parent.is_none() || descriptor.modal)
    {
        return Err(WindowError::InvalidParameter(
            "an underlay window requires a parent and cannot be modal".into(),
        ));
    }
    if let Some(anchor) = &descriptor.anchor {
        validate_popup_anchor(anchor, descriptor.parent.is_some())?;
        if descriptor.role == nana_ui_platform::WindowRole::Underlay {
            return Err(WindowError::InvalidParameter(
                "an underlay window cannot be an anchored popup".into(),
            ));
        }
    }
    Ok(())
}

#[doc(hidden)]
pub fn validate_popup_anchor(
    anchor: &nana_ui_platform::PopupAnchor,
    has_owner: bool,
) -> Result<(), WindowError> {
    if anchor.needs_owner() && !has_owner {
        return Err(WindowError::InvalidParameter(
            "a popup anchored to its owner requires a parent".into(),
        ));
    }
    let finite = match anchor.rect {
        nana_ui_platform::PopupAnchorRect::Owner => true,
        nana_ui_platform::PopupAnchorRect::OwnerContent {
            x,
            y,
            width,
            height,
        } => [x, y, width, height].iter().all(|value| value.is_finite()),
        nana_ui_platform::PopupAnchorRect::Screen(rect) => {
            [rect.position.0, rect.position.1, rect.size.0, rect.size.1]
                .iter()
                .all(|value| value.is_finite())
        }
    };
    if !finite || !anchor.gap.is_finite() || !anchor.margin.is_finite() {
        return Err(WindowError::InvalidParameter(
            "popup anchor geometry must be finite".into(),
        ));
    }
    Ok(())
}

#[doc(hidden)]
pub fn validate_size(size: (f64, f64)) -> Result<(), WindowError> {
    if !size.0.is_finite() || !size.1.is_finite() || size.0 <= 0.0 || size.1 <= 0.0 {
        Err(WindowError::InvalidParameter(
            "size must be finite and positive".into(),
        ))
    } else {
        Ok(())
    }
}

/// Platform appearance controls. Results describe the effect actually applied.
#[derive(Clone)]
pub struct WindowEffects(WindowHandle);

impl WindowEffects {
    pub fn set_material(&self, effect: MaterialEffect) -> WindowRequest<MaterialOutcome> {
        let (request, reply) = WindowRequest::pair(self.0.service.host_thread);
        self.0.service.submit(Request::Material(
            self.0.id,
            self.0.generation,
            effect,
            reply,
        ));
        request
    }

    pub fn set_mouse_passthrough(&self, enabled: bool) -> WindowRequest<()> {
        self.0.set_mouse_passthrough(enabled)
    }

    pub fn set_mouse_passthrough_forward(&self, enabled: bool) -> WindowRequest<()> {
        self.0.set_mouse_passthrough_forward(enabled)
    }

    pub fn set_mouse_passthrough_mode(&self, mode: MousePassthroughMode) -> WindowRequest<()> {
        self.0.set_mouse_passthrough_mode(mode)
    }
}

/// Window input-region, hit-test, passthrough, drag, and resize controls (#159).
#[derive(Clone)]
pub struct WindowInteraction(WindowHandle);

impl WindowInteraction {
    /// Query the active platform interaction capabilities on the host thread.
    pub fn capabilities(&self) -> WindowRequest<WindowInteractionCapabilities> {
        let (request, reply) = WindowRequest::pair(self.0.service.host_thread);
        self.0.service.submit(Request::InteractionCapabilities(
            self.0.id,
            self.0.generation,
            reply,
        ));
        request
    }

    /// Query the latest applied native input-region outcome for this window.
    pub fn outcome(&self) -> WindowRequest<InputRegionOutcome> {
        let (request, reply) = WindowRequest::pair(self.0.service.host_thread);
        self.0.service.submit(Request::InteractionOutcome(
            self.0.id,
            self.0.generation,
            reply,
        ));
        request
    }

    /// Query the latest authoritative [`InputRegionSnapshot`] for this window.
    pub fn snapshot(&self) -> WindowRequest<InputRegionSnapshot> {
        let (request, reply) = WindowRequest::pair(self.0.service.host_thread);
        self.0.service.submit(Request::InteractionSnapshot(
            self.0.id,
            self.0.generation,
            reply,
        ));
        request
    }

    pub fn set_mouse_passthrough(&self, enabled: bool) -> WindowRequest<()> {
        self.0.set_mouse_passthrough(enabled)
    }

    pub fn set_mouse_passthrough_forward(&self, enabled: bool) -> WindowRequest<()> {
        self.0.set_mouse_passthrough_forward(enabled)
    }

    pub fn set_mouse_passthrough_mode(&self, mode: MousePassthroughMode) -> WindowRequest<()> {
        self.0.set_mouse_passthrough_mode(mode)
    }

    pub fn begin_drag(&self) -> WindowRequest<()> {
        self.0.begin_drag()
    }

    pub fn begin_resize(&self, edge: WindowResizeEdge) -> WindowRequest<()> {
        self.0.begin_resize(edge)
    }
}

/// Native capture policy requests. Operating-system protection is best effort;
/// it does not guarantee exclusion from every capture mechanism.
#[derive(Clone)]
pub struct WindowCapture(WindowHandle);

impl WindowCapture {
    /// Requests native content protection on macOS/Windows. Other backends
    /// return Unsupported rather than silently claiming protection.
    pub fn set_protected(&self, protected: bool) -> WindowRequest<()> {
        self.0.control(Control::ContentProtected(protected))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_creation_is_rejected_before_queueing_or_waking_the_host() {
        let (service, rx) =
            WindowService::channel(Arc::new(|| panic!("invalid request woke host")));
        for descriptor in [
            WindowDescriptor {
                modal: true,
                ..Default::default()
            },
            WindowDescriptor {
                initial_size: (f64::NAN, 1.0),
                ..Default::default()
            },
            WindowDescriptor {
                minimum_size: (0.0, 1.0),
                ..Default::default()
            },
            WindowDescriptor {
                initial_position: Some((f64::INFINITY, 0.0)),
                ..Default::default()
            },
            WindowDescriptor {
                persist_key: Some(String::new()),
                ..Default::default()
            },
            WindowDescriptor {
                role: nana_ui_platform::WindowRole::Underlay,
                ..Default::default()
            },
            WindowDescriptor {
                role: nana_ui_platform::WindowRole::Underlay,
                parent: Some(WindowId::PRIMARY),
                modal: true,
                ..Default::default()
            },
            WindowDescriptor {
                content_aspect_ratio: Some(f32::NAN),
                ..Default::default()
            },
            WindowDescriptor {
                persist_key: Some("main\0window".into()),
                ..Default::default()
            },
        ] {
            assert!(matches!(
                service.create_window(descriptor).try_take(),
                Some(Err(WindowError::InvalidParameter(_)))
            ));
        }
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    }

    #[test]
    fn an_anchored_popup_needs_an_owner_to_hang_from_and_finite_geometry() {
        use nana_ui_platform::{DisplayBounds, PopupAnchor};
        let (service, rx) =
            WindowService::channel(Arc::new(|| panic!("invalid request woke host")));
        let anchored = |anchor, parent| WindowDescriptor {
            anchor: Some(anchor),
            parent,
            ..Default::default()
        };
        for descriptor in [
            anchored(PopupAnchor::owner(), None),
            anchored(PopupAnchor::owner_content(0.0, 0.0, 10.0, 10.0), None),
            anchored(
                PopupAnchor::owner_content(f32::NAN, 0.0, 10.0, 10.0),
                Some(WindowId::PRIMARY),
            ),
            anchored(
                PopupAnchor::owner().gap(f64::INFINITY),
                Some(WindowId::PRIMARY),
            ),
            anchored(
                PopupAnchor::screen(DisplayBounds {
                    position: (f64::NAN, 0.0),
                    size: (10.0, 10.0),
                }),
                None,
            ),
            WindowDescriptor {
                role: nana_ui_platform::WindowRole::Underlay,
                ..anchored(PopupAnchor::owner(), Some(WindowId::PRIMARY))
            },
        ] {
            assert!(matches!(
                service.create_window(descriptor).try_take(),
                Some(Err(WindowError::InvalidParameter(_)))
            ));
        }
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        // A screen anchor follows no window, so it needs no owner.
        let screen = PopupAnchor::screen(DisplayBounds {
            position: (10.0, 10.0),
            size: (20.0, 20.0),
        });
        assert!(validate_descriptor(&anchored(screen, None)).is_ok());
        assert!(
            validate_descriptor(&WindowDescriptor::popup(
                "popup",
                WindowId::PRIMARY,
                PopupAnchor::owner(),
                (320.0, 200.0),
            ))
            .is_ok()
        );
    }

    #[test]
    fn saturated_queue_rejects_without_blocking_and_recovers_after_draining() {
        let (service, rx) = WindowService::channel(Arc::new(|| {}));
        let handle = service.handle(WindowId(7));
        let mut pending = Vec::new();
        loop {
            let mut request = handle.request_redraw();
            if let Some(result) = request.try_take() {
                assert_eq!(result, Err(WindowError::QueueFull));
                break;
            }
            pending.push(request);
            assert!(pending.len() < 10000, "request backlog must be bounded");
        }
        assert!(matches!(
            service
                .create_window(WindowDescriptor::default())
                .try_take(),
            Some(Err(WindowError::QueueFull))
        ));
        assert_eq!(
            handle
                .effects()
                .set_material(MaterialEffect::Solid)
                .try_take(),
            Some(Err(WindowError::QueueFull))
        );
        let Request::Control(_, _, _, reply) = rx.try_recv().unwrap() else {
            panic!("expected control");
        };
        reply.finish(Ok(()));
        assert_eq!(pending[0].try_take(), Some(Ok(())));
        let mut accepted = handle.request_redraw();
        assert!(accepted.try_take().is_none());
        drop(rx);
        assert_eq!(accepted.try_take(), Some(Err(WindowError::HostStopped)));
    }

    #[test]
    fn worker_control_is_queued_and_completed_by_host() {
        let (service, rx) = WindowService::channel(Arc::new(|| {}));
        let handle = service.handle(WindowId(7));
        let worker = std::thread::spawn(move || handle.set_title("worker").wait());
        let Request::Control(id, _, control, reply) =
            rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap()
        else {
            panic!("unexpected request")
        };
        let Control::Command(WindowCommand::SetTitle { title, .. }) = *control else {
            panic!("unexpected control")
        };
        assert_eq!(id, WindowId(7));
        assert_eq!(title, "worker");
        reply.finish(Ok(()));
        assert_eq!(worker.join().unwrap(), Ok(()));
    }

    #[test]
    fn displays_and_targeted_fullscreen_are_answered_by_the_host() {
        let (service, rx) = WindowService::channel(Arc::new(|| {}));
        let target = FullscreenRequest {
            display: Some(nana_ui_platform::DisplayId(9)),
            ..Default::default()
        };
        let mut fullscreen = service.handle(WindowId(2)).set_fullscreen(Some(target));
        let Request::Control(_, _, control, reply) = rx.try_recv().unwrap() else {
            panic!("unexpected request")
        };
        let Control::Command(WindowCommand::SetFullscreen {
            fullscreen: Some(queued),
            ..
        }) = *control
        else {
            panic!("unexpected control")
        };
        assert_eq!(queued, target);
        reply.finish(Err(WindowError::InvalidParameter(
            "display is not connected".into(),
        )));
        assert!(matches!(
            fullscreen.try_take(),
            Some(Err(WindowError::InvalidParameter(_)))
        ));
        let mut displays = service.displays();
        let Request::Displays(reply) = rx.try_recv().unwrap() else {
            panic!("unexpected request")
        };
        reply.finish(Ok(Vec::new()));
        assert_eq!(displays.try_take(), Some(Ok(Vec::new())));
        drop(rx);
        assert_eq!(
            service.displays().try_take(),
            Some(Err(WindowError::HostStopped))
        );
    }

    #[test]
    fn stopping_host_resolves_pending_and_future_requests() {
        let (service, rx) = WindowService::channel(Arc::new(|| {}));
        let mut pending = service.handle(WindowId(1)).close();
        drop(rx);
        assert_eq!(pending.try_take(), Some(Err(WindowError::HostStopped)));
        let mut later = service.handle(WindowId(1)).close();
        assert_eq!(later.try_take(), Some(Err(WindowError::HostStopped)));
    }

    #[test]
    fn reopening_backend_identity_does_not_revive_old_handles() {
        let (service, _rx) = WindowService::channel(Arc::new(|| {}));
        let id = WindowId(3);
        service.register(id);
        let old = service.handle(id);
        service.unregister(id);
        service.register(id);
        let new = service.handle(id);
        assert!(!service.is_current(id, old.generation));
        assert!(service.is_current(id, new.generation));
    }

    #[test]
    fn future_is_woken_on_host_shutdown() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct Wake(AtomicBool);
        impl std::task::Wake for Wake {
            fn wake(self: Arc<Self>) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let wake = Arc::new(Wake(AtomicBool::new(false)));
        let waker = Waker::from(wake.clone());
        let mut context = Context::from_waker(&waker);
        let (service, rx) = WindowService::channel(Arc::new(|| {}));
        let mut request = service.handle(WindowId(3)).close();
        assert!(Pin::new(&mut request).poll(&mut context).is_pending());
        drop(rx);
        assert!(wake.0.load(Ordering::SeqCst));
        assert_eq!(
            Pin::new(&mut request).poll(&mut context),
            Poll::Ready(Err(WindowError::HostStopped))
        );
    }

    #[test]
    fn host_thread_cannot_deadlock_waiting_for_itself() {
        let (service, _rx) = WindowService::channel(Arc::new(|| {}));
        assert_eq!(
            service.handle(WindowId(1)).close().wait(),
            Err(WindowError::HostThreadWait)
        );
    }

    #[test]
    fn pointer_queries_are_generation_bound_and_fail_when_the_host_stops() {
        let (service, rx) = WindowService::channel(Arc::new(|| {}));
        let id = WindowId(18);
        service.register(id);
        let handle = service.handle(id);
        let mut answered = handle.pointer_position();
        let Request::PointerPosition(queried, generation, reply) = rx.try_recv().unwrap() else {
            panic!("pointer query expected");
        };
        assert_eq!(queried, id);
        assert!(service.is_current(id, generation));
        reply.finish(Ok(Some((12.0, 34.0))));
        assert_eq!(answered.try_take(), Some(Ok(Some((12.0, 34.0)))));

        let mut dropped = handle.pointer_position();
        drop(rx);
        assert_eq!(dropped.try_take(), Some(Err(WindowError::HostStopped)));
    }

    #[test]
    fn screen_to_content_point_and_min_content_size_queue_and_validate() {
        let (service, rx) = WindowService::channel(Arc::new(|| {}));
        let id = WindowId(21);
        assert_eq!(
            service
                .screen_to_content_point(id, [100.0, 200.0])
                .try_take(),
            Some(Err(WindowError::WindowClosed))
        );
        assert!(matches!(
            service
                .create_window(WindowDescriptor::new("Bad").min_content_size(0.0, 200.0))
                .try_take(),
            Some(Err(WindowError::InvalidParameter(_)))
        ));
        service.register(id);
        let mut query = service.screen_to_content_point(id, [320.0, 240.0]);
        let Request::ScreenToContentPoint(queried, generation, pos, reply) = rx.try_recv().unwrap()
        else {
            panic!("screen-to-content query expected");
        };
        assert_eq!(queried, id);
        assert!(service.is_current(id, generation));
        assert_eq!(pos, [320.0, 240.0]);
        reply.finish(Ok(Some([80.0, 40.0])));
        assert_eq!(query.try_take(), Some(Ok(Some([80.0, 40.0]))));

        let handle = service.handle(id);
        let mut req = handle.set_min_content_size(Some((420.0, 320.0)));
        let Request::Control(target, _, control, reply) = rx.try_recv().unwrap() else {
            panic!("control expected");
        };
        assert_eq!(target, id);
        assert!(matches!(
            *control,
            Control::Command(WindowCommand::SetMinContentSize {
                id: WindowId(21),
                minimum: Some((420.0, 320.0)),
            })
        ));
        reply.finish(Ok(()));
        assert_eq!(req.try_take(), Some(Ok(())));
    }

    #[test]
    fn host_request_rejects_with_queue_full_and_host_stopped() {
        let (service, rx) = WindowService::channel(Arc::new(|| {}));
        let (req, reply) = pair_for_host::<u32>(service.host_thread());
        service.submit_host(Box::new(reply), |payload, err| {
            let reply = *payload.downcast::<Reply<u32>>().unwrap();
            reply.finish(Err(err));
        });
        let Request::Host(host) = rx.try_recv().unwrap() else {
            panic!("host request expected");
        };
        let reply = *host
            .into_payload()
            .unwrap()
            .downcast::<Reply<u32>>()
            .unwrap();
        reply.finish(Ok(42));
        let mut req = req;
        assert_eq!(req.try_take(), Some(Ok(42)));

        let (mut dropped_req, reply) = pair_for_host::<u32>(service.host_thread());
        service.submit_host(Box::new(reply), |payload, err| {
            let reply = *payload.downcast::<Reply<u32>>().unwrap();
            reply.finish(Err(err));
        });
        drop(rx);
        assert_eq!(dropped_req.try_take(), Some(Err(WindowError::HostStopped)));
    }
}
