//! Standard Rust application owner. Custom hosts may still implement
//! `RuntimeProgram` directly; application business state stays in `State`.
use nana_gpu::{GpuContext, GpuError};
use nana_ui_core::{CompiledTheme, ThemeAppearance, builtin_theme_arc};
use nana_ui_headless::{DocumentAccessError, RuntimeDocument};
use nana_ui_platform::{MaterialEffect, WindowEvent, WindowId};
use nana_ui_renderer::{
    FrameDemand, GpuBackendPolicy, HostFailure, HostTextureBinding, HostTextureRegistry,
    HostTextureRgba8Format, RoutedInput, RuntimeProgram, RuntimeProgramContext,
    RuntimeProgramUpdate, SceneGpuRendererRegistry, SceneResourceProducerRegistry, StartupStatus,
    StartupTakeover, WindowOutputConfig, WindowOutputFrame, WindowOutputStatus,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

pub struct ApplicationWindow {
    pub document: RuntimeDocument,
    pub textures: HostTextureRegistry,
    pub renderers: Option<SceneGpuRendererRegistry>,
    pub producers: Option<SceneResourceProducerRegistry>,
    /// Egress for this window's `http(s)` `url(...)` images; `None` refuses them.
    /// Keep one host per window: replacing the `Arc` refetches its images.
    pub fetch_host: Option<nana_ui_platform::SharedFetchHost>,
    pub demand: FrameDemand,
    /// See [`RuntimeProgram::max_frame_rate`]: the fastest this window keeps
    /// presenting, whether `demand` or framework animation asks for frames.
    pub max_frame_rate: Option<std::num::NonZeroU32>,
    /// Retained output of this window's presentation; frames and
    /// state changes arrive at [`ApplicationState::output_frame`] and
    /// [`ApplicationState::output_status`]. Compatible pixel contracts share
    /// one render; incompatible output requirements keep their own target.
    pub output: Option<WindowOutputConfig>,
}

impl ApplicationWindow {
    pub fn new() -> Self {
        Self::with_document(RuntimeDocument::new(Self::DOCUMENT))
    }

    // Each window owns an independent UiWorld. Document identities are local
    // to that world; WindowId handles host routing.
    const DOCUMENT: nana_ui_runtime::DocumentId = nana_ui_runtime::DocumentId::new(1).unwrap();

    fn with_document(mut document: RuntimeDocument) -> Self {
        crate::runtime_host::register_hosted_builtins(document.context_mut());
        Self {
            document,
            textures: HostTextureRegistry::new(),
            renderers: None,
            producers: None,
            fetch_host: None,
            demand: FrameDemand::OnDemand,
            max_frame_rate: None,
            output: None,
        }
    }

    /// Upload or update a tightly-packed CPU-decoded RGBA8 image on this window's
    /// [`HostTextureRegistry`].
    pub fn upload_rgba8_texture(
        &self,
        gpu: &GpuContext,
        slot: impl Into<nana_ui_runtime::TextureSlotName>,
        width: u32,
        height: u32,
        format: HostTextureRgba8Format,
        bytes: &[u8],
    ) -> Result<HostTextureBinding, GpuError> {
        self.textures
            .upload_rgba8(gpu, slot, width, height, format, bytes)
    }

    /// Remove a host texture binding from this window's [`HostTextureRegistry`].
    pub fn remove_host_texture(&self, slot: impl AsRef<str>) -> Option<HostTextureBinding> {
        self.textures.remove(slot)
    }
}

impl Default for ApplicationWindow {
    fn default() -> Self {
        Self::new()
    }
}

pub trait ApplicationState: Sized + 'static {
    type Message: Send + 'static;
    type Error: std::fmt::Display;
    /// The `UiReady` point of startup (see [`crate::startup`]): the host can
    /// draw an ordinary document now. Create the state the first screen needs
    /// and start the rest as tasks; [`Self::build`] follows immediately.
    fn initialize(context: &RuntimeProgramContext<Self::Message>) -> Result<Self, Self::Error>;
    fn build(
        &mut self,
        window: &mut ApplicationWindow,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<(), Self::Error>;
    fn update(
        &mut self,
        _message: Self::Message,
        _windows: &mut HashMap<WindowId, ApplicationWindow>,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }
    /// Observe framework window lifecycle events without importing native events.
    /// `Closed` is delivered after `window_closed` returns and the window's
    /// document (along with reactive scopes mounted on it) has been dropped.
    /// Whether a `CloseRequested` closes the window is [`Self::close_requested`]'s answer.
    fn window_event(
        &mut self,
        _event: &WindowEvent,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }
    /// The system or the title bar asked to close `id`. The default answer
    /// closes it. Answer without [`WindowCommand::Close`] to keep it open —
    /// to ask first, or to hide to the tray — and close it later from
    /// [`Self::update`] once that is decided.
    ///
    /// [`WindowCommand::Close`]: nana_ui_platform::host::WindowCommand::Close
    fn close_requested(
        &mut self,
        id: WindowId,
        _windows: &mut HashMap<WindowId, ApplicationWindow>,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate {
            window_commands: vec![nana_ui_platform::host::WindowCommand::Close(id)],
            ..RuntimeProgramUpdate::default()
        }
    }
    fn theme(&self) -> Arc<CompiledTheme> {
        builtin_theme_arc(ThemeAppearance::Dark)
    }
    /// Optional per-window theme override. See [`RuntimeProgram::theme_for`].
    fn theme_for(&self, _id: WindowId) -> Option<Arc<CompiledTheme>> {
        None
    }
    /// What this process needs from its GPU backend. See
    /// [`RuntimeProgram::gpu_backend_policy`].
    fn gpu_backend_policy() -> GpuBackendPolicy {
        GpuBackendPolicy::default()
    }
    /// Material the primary window is created with, before the first
    /// document exists. See [`RuntimeProgram::startup_window_material_mode`].
    fn startup_window_material_mode() -> MaterialEffect {
        MaterialEffect::Solid
    }
    /// Per-window material: a transparent overlay window answers
    /// `Transparent` for its id. See [`RuntimeProgram::window_material_mode_for`].
    fn window_material_mode_for(&self, _id: WindowId) -> MaterialEffect {
        MaterialEffect::Solid
    }
    /// Per-window backdrop opacity; foreground content keeps its own alpha.
    /// See [`RuntimeProgram::appearance_backdrop_opacity_for`].
    fn appearance_backdrop_opacity_for(&self, _id: WindowId) -> f32 {
        nana_ui_shell::AppearanceSettings::DEFAULT_BACKDROP_OPACITY
    }
    /// The capture phase, before Runtime dispatch, with every window's
    /// document in reach. See [`RuntimeProgram::claim_input`].
    fn claim_input(
        &mut self,
        _id: WindowId,
        _probe: nana_ui_runtime::InputProbe<'_>,
        _windows: &mut HashMap<WindowId, ApplicationWindow>,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> nana_ui_platform::InputClaim {
        nana_ui_platform::InputClaim::Pass
    }
    /// Raw input after Runtime dispatch, with every window's document in
    /// reach. See [`RuntimeProgram::input_event`].
    fn input_event(
        &mut self,
        _id: WindowId,
        _input: RoutedInput<'_>,
        _windows: &mut HashMap<WindowId, ApplicationWindow>,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, nana_ui_runtime::FrameworkError> {
        Ok(RuntimeProgramUpdate::default())
    }
    /// Animation samples the host already applied to `id`'s document, with
    /// the runs that finished or were cancelled. See
    /// [`RuntimeProgram::animation_frame`].
    fn animation_frame(
        &mut self,
        _id: WindowId,
        _frame: nana_ui_runtime::AnimationFrame,
        _windows: &mut HashMap<WindowId, ApplicationWindow>,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, nana_ui_runtime::FrameworkError> {
        Ok(RuntimeProgramUpdate::default())
    }
    /// Application-owned wake deadline, independent of redraw cadence. See
    /// [`RuntimeProgram::next_wakeup`].
    fn next_wakeup(&self) -> Option<Instant> {
        None
    }
    /// The deadline [`Self::next_wakeup`] named has passed.
    fn wake(
        &mut self,
        _now: Instant,
        _windows: &mut HashMap<WindowId, ApplicationWindow>,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }
    /// Release application-owned state keyed by a window that has closed.
    ///
    /// Runs after the window is removed from `RuntimeApplication::windows` and
    /// before its [`ApplicationWindow`] (and reactive scopes mounted on its
    /// document) is dropped, preserving LIFO teardown order.
    fn window_closed(&mut self, _id: WindowId) {}
    fn prepare(
        &mut self,
        _window: &mut ApplicationWindow,
        _context: &RuntimeProgramContext<Self::Message>,
    ) {
    }
    fn presented(
        &mut self,
        _window: &mut ApplicationWindow,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }
    fn rebuild_gpu(
        &mut self,
        _windows: &mut HashMap<WindowId, ApplicationWindow>,
        _context: &RuntimeProgramContext<Self::Message>,
    ) {
    }
    /// A new frame of the window's [`ApplicationWindow::output`]. See
    /// [`RuntimeProgram::window_output_frame`].
    fn output_frame(
        &mut self,
        _window: &mut ApplicationWindow,
        _frame: &WindowOutputFrame,
        _context: &RuntimeProgramContext<Self::Message>,
    ) {
    }
    /// The window's output changed state. See
    /// [`RuntimeProgram::window_output_status`].
    fn output_status(
        &mut self,
        _window: &mut ApplicationWindow,
        _status: WindowOutputStatus,
        _context: &RuntimeProgramContext<Self::Message>,
    ) {
    }
    fn host_failure(&mut self, failure: HostFailure) {
        eprintln!("NanaUI host failure: {failure:?}");
    }
    /// Whether the primary window's first document may replace the Early
    /// Splash as soon as it has a frame. See
    /// [`RuntimeProgram::startup_takeover`].
    fn startup_takeover(&self) -> StartupTakeover {
        StartupTakeover::Immediate
    }
    /// Native desktop notification interaction or dismissal.
    fn notification_event(
        &mut self,
        _event: &nana_ui_platform::NotificationEvent,
        _windows: &mut HashMap<WindowId, ApplicationWindow>,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }
    /// The application was started again. See
    /// [`RuntimeProgram::launch_requested`].
    fn launch_requested(
        &mut self,
        _request: &nana_ui_platform::LaunchRequest,
        _windows: &mut HashMap<WindowId, ApplicationWindow>,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::present(WindowId::PRIMARY)
    }
    /// Whether the state takes part when the system asks the application to
    /// quit. See [`RuntimeProgram::handles_quit`].
    fn handles_quit(&self) -> bool {
        false
    }
    /// The system asks the application to quit. See
    /// [`RuntimeProgram::quit_requested`].
    fn quit_requested(
        &mut self,
        _reason: nana_ui_platform::QuitReason,
        _windows: &mut HashMap<WindowId, ApplicationWindow>,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }
    /// Where the state stands on the open quit request. See
    /// [`RuntimeProgram::quit_reply`].
    fn quit_reply(&self) -> nana_ui_platform::QuitReply {
        nana_ui_platform::QuitReply::Proceed
    }
    /// The startup moved to a later phase. See
    /// [`RuntimeProgram::startup_changed`].
    fn startup_changed(
        &mut self,
        _status: &StartupStatus,
        _windows: &mut HashMap<WindowId, ApplicationWindow>,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }
}

pub struct RuntimeApplication<State: ApplicationState> {
    pub state: State,
    pub windows: HashMap<WindowId, ApplicationWindow>,
}

impl<State: ApplicationState> RuntimeApplication<State> {
    /// Returns the [`HostTextureRegistry`] for `id`, if that window is open.
    pub fn host_textures_for(&self, id: WindowId) -> Option<HostTextureRegistry> {
        self.windows.get(&id).map(|window| window.textures.clone())
    }

    /// Upload or update a CPU-decoded RGBA8 image on window `id`'s
    /// [`HostTextureRegistry`]. Returns `Ok(None)` if window `id` is not open.
    #[allow(clippy::too_many_arguments)]
    pub fn upload_rgba8_texture(
        &self,
        id: WindowId,
        gpu: &GpuContext,
        slot: impl Into<nana_ui_runtime::TextureSlotName>,
        width: u32,
        height: u32,
        format: HostTextureRgba8Format,
        bytes: &[u8],
    ) -> Result<Option<HostTextureBinding>, GpuError> {
        self.windows
            .get(&id)
            .map(|window| window.upload_rgba8_texture(gpu, slot, width, height, format, bytes))
            .transpose()
    }

    /// Remove a host texture binding from window `id`'s [`HostTextureRegistry`].
    pub fn remove_host_texture(
        &self,
        id: WindowId,
        slot: impl AsRef<str>,
    ) -> Option<HostTextureBinding> {
        self.windows
            .get(&id)
            .and_then(|window| window.remove_host_texture(slot))
    }
}

impl<State: ApplicationState> RuntimeProgram for RuntimeApplication<State> {
    type Message = State::Message;
    type Error = State::Error;
    fn gpu_backend_policy() -> GpuBackendPolicy {
        State::gpu_backend_policy()
    }
    fn startup_window_material_mode() -> MaterialEffect {
        State::startup_window_material_mode()
    }
    fn window_material_mode_for(&self, id: WindowId) -> MaterialEffect {
        self.state.window_material_mode_for(id)
    }
    fn appearance_backdrop_opacity_for(&self, id: WindowId) -> f32 {
        self.state.appearance_backdrop_opacity_for(id)
    }
    fn claim_input(
        &mut self,
        id: WindowId,
        probe: nana_ui_runtime::InputProbe<'_>,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> nana_ui_platform::InputClaim {
        self.state
            .claim_input(id, probe, &mut self.windows, context)
    }
    fn input_event(
        &mut self,
        id: WindowId,
        input: RoutedInput<'_>,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, nana_ui_runtime::FrameworkError> {
        self.state
            .input_event(id, input, &mut self.windows, context)
    }
    fn animation_frame(
        &mut self,
        id: WindowId,
        frame: nana_ui_runtime::AnimationFrame,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, nana_ui_runtime::FrameworkError> {
        self.state
            .animation_frame(id, frame, &mut self.windows, context)
    }
    fn next_wakeup(&self) -> Option<Instant> {
        self.state.next_wakeup()
    }
    fn wake(
        &mut self,
        now: Instant,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.state.wake(now, &mut self.windows, context)
    }
    fn notification_event(
        &mut self,
        event: nana_ui_platform::NotificationEvent,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.state
            .notification_event(&event, &mut self.windows, context)
    }
    fn launch_requested(
        &mut self,
        request: nana_ui_platform::LaunchRequest,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.state
            .launch_requested(&request, &mut self.windows, context)
    }
    fn handles_quit(&self) -> bool {
        self.state.handles_quit()
    }
    fn quit_requested(
        &mut self,
        reason: nana_ui_platform::QuitReason,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.state
            .quit_requested(reason, &mut self.windows, context)
    }
    fn quit_reply(&self) -> nana_ui_platform::QuitReply {
        self.state.quit_reply()
    }
    fn initialize(
        context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<(Self, Vec<Self::Message>), Self::Error> {
        let mut state = State::initialize(context)?;
        let mut window = ApplicationWindow::new();
        state.build(&mut window, context)?;
        let theme = state
            .theme_for(context.window_id())
            .unwrap_or_else(|| state.theme());
        let _ = window.document.context_mut().set_theme_tokens(theme);
        Ok((
            Self {
                state,
                windows: HashMap::from([(context.window_id(), window)]),
            },
            Vec::new(),
        ))
    }
    fn with_document<R>(
        &self,
        id: WindowId,
        f: impl FnOnce(&RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        Ok(self.windows.get(&id).map(|window| f(&window.document)))
    }
    fn with_document_mut<R>(
        &mut self,
        id: WindowId,
        f: impl FnOnce(&mut RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        Ok(self
            .windows
            .get_mut(&id)
            .map(|window| f(&mut window.document)))
    }
    fn update(
        &mut self,
        message: Self::Message,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.state.update(message, &mut self.windows, context)
    }
    fn theme(&self) -> Arc<CompiledTheme> {
        self.state.theme()
    }
    fn theme_for(&self, id: WindowId) -> Option<Arc<CompiledTheme>> {
        self.state.theme_for(id)
    }
    fn frame_demand(&self, id: WindowId) -> FrameDemand {
        self.windows
            .get(&id)
            .map_or(FrameDemand::OnDemand, |window| window.demand)
    }
    fn max_frame_rate(&self, id: WindowId) -> Option<std::num::NonZeroU32> {
        self.windows
            .get(&id)
            .and_then(|window| window.max_frame_rate)
    }
    fn host_textures(&self, id: WindowId) -> Option<HostTextureRegistry> {
        self.windows.get(&id).map(|window| window.textures.clone())
    }
    fn scene_gpu_renderers(&self, id: WindowId) -> Option<SceneGpuRendererRegistry> {
        self.windows
            .get(&id)
            .and_then(|window| window.renderers.clone())
    }
    fn scene_resource_producers(&self, id: WindowId) -> Option<SceneResourceProducerRegistry> {
        self.windows
            .get(&id)
            .and_then(|window| window.producers.clone())
    }
    fn resource_fetch_host(&self, id: WindowId) -> Option<nana_ui_platform::SharedFetchHost> {
        self.windows
            .get(&id)
            .and_then(|window| window.fetch_host.clone())
    }
    fn prepare_window_frame(
        &mut self,
        id: WindowId,
        context: &RuntimeProgramContext<Self::Message>,
    ) {
        if let Some(window) = self.windows.get_mut(&id) {
            self.state.prepare(window, context);
        }
    }
    fn window_output(&self, id: WindowId) -> Option<WindowOutputConfig> {
        self.windows.get(&id).and_then(|window| window.output)
    }
    fn window_output_frame(
        &mut self,
        id: WindowId,
        frame: &WindowOutputFrame,
        context: &RuntimeProgramContext<Self::Message>,
    ) {
        if let Some(window) = self.windows.get_mut(&id) {
            self.state.output_frame(window, frame, context);
        }
    }
    fn window_output_status(
        &mut self,
        id: WindowId,
        status: WindowOutputStatus,
        context: &RuntimeProgramContext<Self::Message>,
    ) {
        if let Some(window) = self.windows.get_mut(&id) {
            self.state.output_status(window, status, context);
        }
    }
    fn window_frame_presented(
        &mut self,
        id: WindowId,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.windows
            .get_mut(&id)
            .map_or_else(RuntimeProgramUpdate::default, |window| {
                self.state.presented(window, context)
            })
    }
    fn initialize_window(
        &mut self,
        id: WindowId,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<(), String> {
        let mut window = ApplicationWindow::new();
        self.state
            .build(&mut window, context)
            .map_err(|error| error.to_string())?;
        let theme = self
            .state
            .theme_for(id)
            .unwrap_or_else(|| self.state.theme());
        let _ = window.document.context_mut().set_theme_tokens(theme);
        self.windows.insert(id, window);
        Ok(())
    }

    fn discard_window(&mut self, id: WindowId) {
        let window = self.windows.remove(&id);
        self.state.window_closed(id);
        drop(window);
    }

    fn window_event(
        &mut self,
        event: WindowEvent,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        if let WindowEvent::Closed { id } = &event {
            let window = self.windows.remove(id);
            self.state.window_closed(*id);
            drop(window);
        }
        let observed = self.state.window_event(&event, context);
        let answer = match event {
            WindowEvent::CloseRequested { id } => {
                self.state.close_requested(id, &mut self.windows, context)
            }
            _ => RuntimeProgramUpdate::default(),
        };
        answer.merge(observed)
    }
    fn rebuild_gpu(&mut self, context: &RuntimeProgramContext<Self::Message>) {
        self.state.rebuild_gpu(&mut self.windows, context);
    }
    fn host_failure(&mut self, failure: HostFailure) {
        self.state.host_failure(failure);
    }
    fn startup_takeover(&self) -> StartupTakeover {
        self.state.startup_takeover()
    }
    fn startup_changed(
        &mut self,
        status: &StartupStatus,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.state
            .startup_changed(status, &mut self.windows, context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_renderer::{CompositionWork, ResolvedWindowPresentation, RuntimeRedraw};

    struct Overlay {
        overlay: WindowId,
        deadline: Instant,
    }

    impl ApplicationState for Overlay {
        type Message = ();
        type Error = String;
        fn initialize(_: &RuntimeProgramContext<()>) -> Result<Self, String> {
            unreachable!("constructed directly")
        }
        fn build(
            &mut self,
            _: &mut ApplicationWindow,
            _: &RuntimeProgramContext<()>,
        ) -> Result<(), String> {
            Ok(())
        }
        fn gpu_backend_policy() -> GpuBackendPolicy {
            GpuBackendPolicy::Plain
        }
        fn window_material_mode_for(&self, id: WindowId) -> MaterialEffect {
            if id == self.overlay {
                MaterialEffect::Transparent
            } else {
                MaterialEffect::Solid
            }
        }
        fn appearance_backdrop_opacity_for(&self, id: WindowId) -> f32 {
            if id == self.overlay { 0.0 } else { 1.0 }
        }
        fn next_wakeup(&self) -> Option<Instant> {
            Some(self.deadline)
        }
    }

    #[test]
    fn an_application_state_answers_the_window_hooks_without_a_program_shim() {
        let overlay = WindowId(7);
        let other = WindowId(8);
        let deadline = Instant::now();
        let program = RuntimeApplication {
            state: Overlay { overlay, deadline },
            windows: HashMap::new(),
        };
        assert_eq!(
            <RuntimeApplication<Overlay> as RuntimeProgram>::gpu_backend_policy(),
            GpuBackendPolicy::Plain
        );
        assert_eq!(
            program.window_material_mode_for(overlay),
            MaterialEffect::Transparent
        );
        assert_eq!(
            program.window_material_mode_for(other),
            MaterialEffect::Solid
        );
        assert_eq!(program.appearance_backdrop_opacity_for(overlay), 0.0);
        assert_eq!(RuntimeProgram::next_wakeup(&program), Some(deadline));
    }

    fn program_context(id: WindowId) -> RuntimeProgramContext<()> {
        nana_ui_renderer::__framework::new_program_context(
            id,
            nana_ui_platform::WindowGeometry::default(),
            crate::test_gpu::context(),
            ResolvedWindowPresentation::closed(),
            CompositionWork::default(),
            Arc::new(|_, _| {}),
            crate::scene_host::TaskPool::disconnected(),
            None,
            crate::startup::StartupHandle::detached(),
        )
    }

    /// Records the animation runs that ended, per window.
    #[derive(Default)]
    struct Animated {
        ended: Vec<(WindowId, nana_ui_runtime::AnimationEvent)>,
    }

    impl ApplicationState for Animated {
        type Message = ();
        type Error = String;
        fn initialize(_: &RuntimeProgramContext<()>) -> Result<Self, String> {
            unreachable!("constructed directly")
        }
        fn build(
            &mut self,
            _: &mut ApplicationWindow,
            _: &RuntimeProgramContext<()>,
        ) -> Result<(), String> {
            Ok(())
        }
        fn animation_frame(
            &mut self,
            id: WindowId,
            frame: nana_ui_runtime::AnimationFrame,
            _: &mut HashMap<WindowId, ApplicationWindow>,
            _: &RuntimeProgramContext<()>,
        ) -> Result<RuntimeProgramUpdate, nana_ui_runtime::FrameworkError> {
            self.ended
                .extend(frame.events.into_iter().map(|event| (id, event)));
            Ok(RuntimeProgramUpdate::redraw(id))
        }
    }

    #[test]
    fn an_application_state_observes_the_animation_frames_the_host_applied() {
        use nana_ui_runtime::{AnimationEvent, AnimationEventKind, AnimationFrame, AnimationId};

        let id = WindowId(3);
        let context = program_context(id);
        let mut program = RuntimeApplication {
            state: Animated::default(),
            windows: HashMap::new(),
        };
        let event = AnimationEvent {
            id: AnimationId::new(7).unwrap(),
            target: nana_ui_runtime::StableNodeId::new(1).unwrap(),
            kind: AnimationEventKind::Finished,
        };
        let frame = AnimationFrame {
            samples: Vec::new(),
            component_updates: Vec::new(),
            events: vec![event],
            next_deadline: None,
            animation_deadlines_scanned: 1,
            animations_considered: 1,
        };
        let answer = RuntimeProgram::animation_frame(&mut program, id, frame, &context).unwrap();
        assert_eq!(answer.redraw, RuntimeRedraw::Window(id));
        assert_eq!(program.state.ended, [(id, event)]);
    }

    /// Asks before closing: keeps the window and remembers the request.
    #[derive(Default)]
    struct Confirming {
        asked: Vec<WindowId>,
        observed: usize,
    }

    impl ApplicationState for Confirming {
        type Message = ();
        type Error = String;
        fn initialize(_: &RuntimeProgramContext<()>) -> Result<Self, String> {
            unreachable!("constructed directly")
        }
        fn build(
            &mut self,
            _: &mut ApplicationWindow,
            _: &RuntimeProgramContext<()>,
        ) -> Result<(), String> {
            Ok(())
        }
        fn window_event(
            &mut self,
            event: &WindowEvent,
            _: &RuntimeProgramContext<()>,
        ) -> RuntimeProgramUpdate {
            if matches!(event, WindowEvent::CloseRequested { .. }) {
                self.observed += 1;
            }
            RuntimeProgramUpdate::default()
        }
        fn close_requested(
            &mut self,
            id: WindowId,
            _: &mut HashMap<WindowId, ApplicationWindow>,
            _: &RuntimeProgramContext<()>,
        ) -> RuntimeProgramUpdate {
            self.asked.push(id);
            RuntimeProgramUpdate::redraw(id)
        }
    }

    /// A close request closes the window by default; a state that answers
    /// without `Close` keeps it open, and `window_event` still observes it.
    #[test]
    fn a_close_request_closes_unless_the_state_answers_otherwise() {
        use nana_ui_platform::host::WindowCommand;

        let id = WindowId(3);
        let context = program_context(id);
        let mut closing = RuntimeApplication {
            state: Overlay {
                overlay: id,
                deadline: Instant::now(),
            },
            windows: HashMap::new(),
        };
        let answer = RuntimeProgram::window_event(
            &mut closing,
            WindowEvent::CloseRequested { id },
            &context,
        );
        assert_eq!(answer.window_commands, vec![WindowCommand::Close(id)]);

        let mut confirming = RuntimeApplication {
            state: Confirming::default(),
            windows: HashMap::new(),
        };
        let answer = RuntimeProgram::window_event(
            &mut confirming,
            WindowEvent::CloseRequested { id },
            &context,
        );
        assert!(answer.window_commands.is_empty(), "{answer:?}");
        assert!(!answer.exit);
        assert_eq!(answer.redraw, RuntimeRedraw::Window(id));
        assert_eq!(confirming.state.asked, [id]);
        assert_eq!(confirming.state.observed, 1);
    }

    #[test]
    fn window_closed_runs_before_document_reactive_scope_is_disposed() {
        use nana_ui_runtime::view::{Signal, signal, text};
        use std::cell::Cell;

        #[derive(Default)]
        struct ReactiveState {
            mounted: Option<nana_ui_runtime::MountedView>,
            counter: Option<Signal<u32>>,
            closed_alive: Option<bool>,
            observed_closed_alive: Option<bool>,
        }

        impl ApplicationState for ReactiveState {
            type Message = ();
            type Error = String;

            fn initialize(_: &RuntimeProgramContext<()>) -> Result<Self, String> {
                unreachable!("constructed directly")
            }

            fn build(
                &mut self,
                window: &mut ApplicationWindow,
                _: &RuntimeProgramContext<()>,
            ) -> Result<(), String> {
                let doc = window.document.document();
                let signal_slot = Cell::new(None);
                let mounted = window
                    .document
                    .context_mut()
                    .mount_view_root(doc, || {
                        let count = signal(0u32);
                        signal_slot.set(Some(count));
                        text(move || format!("count={}", count.get()))
                    })
                    .map_err(|e| e.to_string())?;
                self.mounted = Some(mounted);
                self.counter = signal_slot.get();
                Ok(())
            }

            fn window_closed(&mut self, _id: WindowId) {
                self.mounted.take();
                self.closed_alive = self
                    .counter
                    .map(|count| count.try_update(|value| *value += 1));
            }

            fn window_event(
                &mut self,
                event: &WindowEvent,
                _: &RuntimeProgramContext<()>,
            ) -> RuntimeProgramUpdate {
                if matches!(event, WindowEvent::Closed { .. }) {
                    self.observed_closed_alive = self
                        .counter
                        .map(|count| count.try_update(|value| *value += 1));
                }
                RuntimeProgramUpdate::default()
            }
        }

        let id = WindowId::PRIMARY;
        let context = program_context(id);
        let mut window = ApplicationWindow::new();
        let mut state = ReactiveState::default();
        state.build(&mut window, &context).expect("build window");
        let mut program = RuntimeApplication {
            state,
            windows: HashMap::from([(id, window)]),
        };

        let _ = RuntimeProgram::window_event(&mut program, WindowEvent::Closed { id }, &context);

        assert!(!program.windows.contains_key(&id));
        assert_eq!(program.state.closed_alive, Some(true));
        assert_eq!(program.state.observed_closed_alive, Some(false));
    }

    #[test]
    fn hosted_application_window_registers_descriptors_and_text_area_capabilities() {
        use nana_ui_runtime::__framework::cx_capabilities;
        use nana_ui_runtime::__framework::hooks::{MenuBarOps, NumericStepOps, ToastOps};

        let window = ApplicationWindow::new();
        let cx = window.document.context();

        assert_eq!(
            cx.resolve_component_tag("app-title-bar")
                .map(nana_ui_runtime::ComponentTypeId::as_str),
            Some("nana.app-title-bar")
        );
        assert_eq!(
            cx.resolve_component_tag("workspace")
                .map(nana_ui_runtime::ComponentTypeId::as_str),
            Some("nana.workspace")
        );
        assert_eq!(
            cx.resolve_component_tag("number-input")
                .map(nana_ui_runtime::ComponentTypeId::as_str),
            Some("nana.number-input")
        );
        assert_eq!(
            cx.resolve_component_tag("area-layout")
                .map(nana_ui_runtime::ComponentTypeId::as_str),
            nana_ui_shell::component_descriptors::AREA_LAYOUT
                .compiled
                .then_some("nana.area-layout")
        );

        let caps = cx_capabilities(cx);
        // A component's own capabilities wait for its first node: named here,
        // they would link every component into every application.
        assert!(caps.get::<MenuBarOps>().is_none());
        assert!(caps.get::<NumericStepOps>().is_none());
        assert!(caps.get::<ToastOps>().is_none());

        #[cfg(feature = "code-editor")]
        {
            use nana_ui_runtime::__framework::hooks::{CodeEditorOps, RichEditorOps};

            assert_eq!(
                cx.resolve_component_tag("rich-text-editor")
                    .map(nana_ui_runtime::ComponentTypeId::as_str),
                Some("nana.rich-text-editor")
            );
            assert_eq!(
                cx.resolve_component_tag("find-replace-bar")
                    .map(nana_ui_runtime::ComponentTypeId::as_str),
                Some("nana.find-replace-bar")
            );
            assert!(caps.get::<CodeEditorOps>().is_none());
            assert!(caps.get::<RichEditorOps>().is_none());
        }
    }

    #[test]
    fn runtime_application_window_uploads_updates_and_removes_rgba8_slots() {
        use nana_ui_renderer::HostTextureAlphaMode;

        struct DummyState;
        impl ApplicationState for DummyState {
            type Message = ();
            type Error = String;
            fn initialize(_: &RuntimeProgramContext<()>) -> Result<Self, String> {
                Ok(Self)
            }
            fn build(
                &mut self,
                _: &mut ApplicationWindow,
                _: &RuntimeProgramContext<()>,
            ) -> Result<(), String> {
                Ok(())
            }
        }

        let gpu = crate::test_gpu::context();
        let window_id = WindowId::PRIMARY;
        let window = ApplicationWindow::new();
        let binding = window
            .upload_rgba8_texture(
                &gpu,
                "preview",
                2,
                2,
                HostTextureRgba8Format::SrgbOpaque,
                &[128u8; 16],
            )
            .expect("window upload");
        assert_eq!(binding.width, 2);
        assert_eq!(binding.height, 2);
        assert_eq!(binding.alpha_mode, HostTextureAlphaMode::Opaque);

        let app = RuntimeApplication {
            state: DummyState,
            windows: HashMap::from([(window_id, window)]),
        };
        let updated = app
            .upload_rgba8_texture(
                window_id,
                &gpu,
                "preview",
                2,
                2,
                HostTextureRgba8Format::SrgbOpaque,
                &[200u8; 16],
            )
            .expect("app update")
            .expect("primary window open");
        assert_eq!(updated.texture.id(), binding.texture.id());
        assert_eq!(updated.texture.version(), 1);

        assert!(app.remove_host_texture(window_id, "preview").is_some());
        assert!(
            app.host_textures_for(window_id)
                .expect("primary registry")
                .is_empty()
        );
    }
}
