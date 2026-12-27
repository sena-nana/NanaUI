//! A program built in stages under the startup splash.
//!
//! Some programs cannot exist when the host starts: they load settings on a
//! worker, open a device, mount their pages one per turn so the splash keeps
//! presenting. [`Staged`] is the [`RuntimeProgram`] the host runs for them. It
//! answers for a [`Launch`] (a placeholder document and launch messages) until
//! the launch hands over the real program, then forwards every hook to that
//! program unchanged, so a hook added to [`RuntimeProgram`] reaches it without
//! the application forwarding anything. Window state the host reported in the
//! meantime, and will not report again until it changes, is handed over with
//! the program. Once the program exists, `Staged`
//! takes the splash over for it when the program's own
//! [`RuntimeProgram::startup_takeover`] is [`StartupTakeover::Immediate`],
//! retrying while the host has no ticket yet.

use std::sync::Arc;
use std::time::{Duration, Instant};

use nana_ui_core::{CompiledTheme, SemanticColor, ThemeAppearance, builtin_theme_arc};
use nana_ui_headless::{DocumentAccessError, RuntimeDocument};
use nana_ui_platform::{InputClaim, LaunchRequest, MaterialEffect, WindowEvent, WindowId};
use nana_ui_runtime::{
    AccessibilityActionRequest, AccessibilityUpdate, AnimationFrame, FrameworkError, InputProbe,
};

use nana_ui_renderer::output::OutputTraceSnapshot;
use nana_ui_renderer::{
    FrameDemand, GpuBackendPolicy, HostFailure, HostTextureRegistry, NativeContentRegion,
    RoutedInput, RuntimeProgram, RuntimeProgramContext, RuntimeProgramUpdate,
    SceneGpuRendererRegistry, SceneResourceProducerRegistry, StartupError, StartupPhase,
    StartupStatus, StartupTakeover, WindowOutputConfig, WindowOutputFrame, WindowOutputStatus,
};

/// The message type a launch shares with the program it builds.
pub type LaunchMessage<L> = <<L as Launch>::Program as RuntimeProgram>::Message;
/// The error type a launch shares with the program it builds.
pub type LaunchError<L> = <<L as Launch>::Program as RuntimeProgram>::Error;

/// What a launch message did.
pub enum LaunchUpdate<P> {
    /// Still launching; apply `update`.
    Continue(RuntimeProgramUpdate),
    /// The program is built: [`Staged`] forwards to it from now on, after
    /// applying `update` (commands the program queued while it was built,
    /// a redraw of its first surface).
    Ready(P, RuntimeProgramUpdate),
}

/// The part of a [`Staged`] program that runs before the program exists.
pub trait Launch: Sized + 'static {
    /// What the launch builds.
    type Program: RuntimeProgram;

    /// How long, from [`Launch::initialize`], the splash may wait for the
    /// built program to take it over before [`Launch::takeover_failed`].
    const TAKEOVER_TIMEOUT: Duration = Duration::from_secs(30);

    fn initialize(
        context: &RuntimeProgramContext<LaunchMessage<Self>>,
    ) -> Result<(Self, Vec<LaunchMessage<Self>>), LaunchError<Self>>;

    /// A message while launching. Messages meant for the program that arrive
    /// before it exists are the launch's to keep or drop.
    fn update(
        &mut self,
        message: LaunchMessage<Self>,
        context: &RuntimeProgramContext<LaunchMessage<Self>>,
    ) -> LaunchUpdate<Self::Program>;

    /// The primary window's document until the program exists; no other
    /// window opens before then.
    fn document(&self) -> &RuntimeDocument;

    fn document_mut(&mut self) -> &mut RuntimeDocument;

    /// The appearance the splash and the hidden primary window use before the
    /// program exists.
    fn theme_mode(&self) -> ThemeAppearance {
        ThemeAppearance::Dark
    }

    fn window_material_mode(&self) -> MaterialEffect {
        Self::Program::startup_window_material_mode()
    }

    fn window_background(&self) -> Option<SemanticColor> {
        None
    }

    /// The splash could not be taken over in time: what to do instead.
    /// Exits by default.
    fn takeover_failed(error: &str) -> RuntimeProgramUpdate {
        let _ = error;
        RuntimeProgramUpdate::exit()
    }
}

/// What the host writes into a window's document when the window opens and
/// otherwise only when it changes.
struct HostReported {
    reduced_motion: bool,
    high_contrast: bool,
    eyedropper: bool,
    wheel_scroll_lines: Option<[f32; 2]>,
}

impl HostReported {
    fn read(document: &RuntimeDocument) -> Self {
        let context = document.context();
        Self {
            reduced_motion: context.system_reduced_motion(),
            high_contrast: context.world().high_contrast(),
            eyedropper: context.world().eyedropper_supported(),
            wheel_scroll_lines: context.system_wheel_scroll_lines(),
        }
    }

    fn apply(&self, document: &mut RuntimeDocument) {
        let context = document.context_mut();
        context.set_system_reduced_motion(self.reduced_motion);
        context.set_high_contrast(self.high_contrast);
        context.set_eyedropper_supported(self.eyedropper);
        if let Some(lines) = self.wheel_scroll_lines {
            context.set_system_wheel_scroll_lines(lines);
        }
    }
}

/// The last of each window state event the host sent while launching. The host
/// sends these only on change, so what the program missed is delivered to it
/// once, in the order the host last sent them.
#[derive(Default)]
struct MissedWindowState(Vec<WindowEvent>);

impl MissedWindowState {
    fn record(&mut self, event: WindowEvent) {
        if !reports_state(&event) {
            return;
        }
        let kind = std::mem::discriminant(&event);
        self.0.retain(|held| std::mem::discriminant(held) != kind);
        self.0.push(event);
    }
}

/// Whether `event` says what a window's state now is. The others answer a
/// request, ask for something, or mark a moment, and mean nothing later. Only
/// the primary window exists while launching, so its state is all there is.
fn reports_state(event: &WindowEvent) -> bool {
    match event {
        WindowEvent::Resized { .. }
        | WindowEvent::Moved { .. }
        | WindowEvent::VisibilityChanged { .. }
        | WindowEvent::FocusChanged { .. }
        | WindowEvent::ReducedMotionChanged { .. }
        | WindowEvent::HighContrastChanged { .. }
        | WindowEvent::ReducedTransparencyChanged { .. }
        | WindowEvent::TextScaleChanged { .. }
        | WindowEvent::PointerPresenceChanged { .. }
        | WindowEvent::PassthroughPointerObserved { .. }
        | WindowEvent::AppearanceChanged { .. }
        | WindowEvent::ModeChanged { .. }
        | WindowEvent::DisplaysChanged { .. } => true,
        WindowEvent::FileDialogRejected { .. }
        | WindowEvent::FileDialogCompleted { .. }
        | WindowEvent::OpenFailed { .. }
        | WindowEvent::MousePassthroughChanged { .. }
        | WindowEvent::SkipTaskbarChanged { .. }
        | WindowEvent::Ready { .. }
        | WindowEvent::CloseRequested { .. }
        | WindowEvent::Closed { .. }
        | WindowEvent::PopupPlaced { .. }
        | WindowEvent::PopupDismissed { .. } => false,
    }
}

/// How often a takeover the host had no ticket for, or refused, is asked again.
const TAKEOVER_RETRY: Duration = Duration::from_millis(50);

enum Stage<L: Launch> {
    Launching(L),
    Running(L::Program),
}

/// The [`RuntimeProgram`] of a program built by a [`Launch`]. Run it with
/// [`crate::run_runtime`] as `Staged<MyLaunch>`.
pub struct Staged<L: Launch> {
    stage: Stage<L>,
    /// The clock the host gave last, for the program once it exists.
    animation_epoch: Option<Instant>,
    missed: MissedWindowState,
    /// Later starts of the application that arrived while launching.
    launch_requests: Vec<LaunchRequest>,
    takeover: Takeover,
}

struct Takeover {
    /// Whether the splash is the program's, or is being handed to it.
    settled: bool,
    retry_at: Option<Instant>,
    deadline: Instant,
}

impl<L: Launch> Staged<L> {
    /// The built program, once the launch has handed it over.
    pub fn program(&self) -> Option<&L::Program> {
        match &self.stage {
            Stage::Running(program) => Some(program),
            Stage::Launching(_) => None,
        }
    }

    pub fn program_mut(&mut self) -> Option<&mut L::Program> {
        match &mut self.stage {
            Stage::Running(program) => Some(program),
            Stage::Launching(_) => None,
        }
    }

    /// The launch, while the program is still being built.
    pub fn launch(&self) -> Option<&L> {
        match &self.stage {
            Stage::Launching(launch) => Some(launch),
            Stage::Running(_) => None,
        }
    }

    fn ready(
        &mut self,
        mut program: L::Program,
        mut update: RuntimeProgramUpdate,
        context: &RuntimeProgramContext<LaunchMessage<L>>,
    ) -> RuntimeProgramUpdate {
        if let Some(epoch) = self.animation_epoch {
            program.sync_animation_clock(epoch);
        }
        // The host reports these once per window document, and the primary
        // window's went to the placeholder: hand them to the real one.
        if let Stage::Launching(launch) = &self.stage {
            let host = HostReported::read(launch.document());
            let _ = program.with_document_mut(WindowId::PRIMARY, |document| {
                crate::runtime_host::register_hosted_builtins(document.context_mut());
                host.apply(document);
            });
        }
        for event in std::mem::take(&mut self.missed.0) {
            update = update.merge(program.window_event(event, context));
        }
        for request in std::mem::take(&mut self.launch_requests) {
            update = update.merge(program.launch_requested(request, context));
        }
        let immediate = program.startup_takeover() == StartupTakeover::Immediate;
        self.stage = Stage::Running(program);
        if !immediate {
            // The program asks for the splash itself.
            self.takeover.settled = true;
            return update;
        }
        // The first real surface is built by now; asking earlier could bind
        // the splash to the placeholder frame.
        match self.take_over(context) {
            Some(failed) => failed,
            None => update,
        }
    }

    /// Ask the host to hand the splash over; `Some` once that has failed for
    /// good.
    fn take_over(
        &mut self,
        context: &RuntimeProgramContext<LaunchMessage<L>>,
    ) -> Option<RuntimeProgramUpdate> {
        if self.takeover.settled {
            return None;
        }
        let now = Instant::now();
        let status = context.startup().status();
        if status.phase == StartupPhase::HandedOff {
            self.takeover.settled = true;
            self.takeover.retry_at = None;
            return None;
        }
        let error = match status.ticket {
            Some(ticket) => match context.startup().take_over(ticket) {
                Ok(()) | Err(StartupError::AlreadyHandedOff) => {
                    self.takeover.settled = true;
                    self.takeover.retry_at = None;
                    return None;
                }
                Err(error) => error.to_string(),
            },
            None => "no ticket was available".to_owned(),
        };
        if now >= self.takeover.deadline {
            self.takeover.settled = true;
            self.takeover.retry_at = None;
            return Some(L::takeover_failed(&format!(
                "startup takeover timed out: {error}"
            )));
        }
        self.takeover.retry_at = Some(now + TAKEOVER_RETRY);
        None
    }
}

impl<L: Launch> RuntimeProgram for Staged<L> {
    type Message = LaunchMessage<L>;
    type Error = LaunchError<L>;

    fn gpu_backend_policy() -> GpuBackendPolicy {
        L::Program::gpu_backend_policy()
    }

    fn startup_window_material_mode() -> MaterialEffect {
        L::Program::startup_window_material_mode()
    }

    fn desktop_native_content_frame(
        &mut self,
        id: WindowId,
        composition: &dyn std::any::Any,
        regions: &[NativeContentRegion],
        context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<(), String> {
        match &mut self.stage {
            Stage::Running(program) => {
                program.desktop_native_content_frame(id, composition, regions, context)
            }
            Stage::Launching(_) if regions.is_empty() => Ok(()),
            Stage::Launching(_) => Err("the program is still launching".into()),
        }
    }

    fn desktop_native_browser_requests(&self, id: WindowId) -> Option<Box<dyn std::any::Any>> {
        self.program()
            .and_then(|program| program.desktop_native_browser_requests(id))
    }

    fn desktop_native_browser_event(
        &mut self,
        id: WindowId,
        event: Box<dyn std::any::Any>,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.program_mut()
            .map(|program| program.desktop_native_browser_event(id, event, context))
            .unwrap_or_default()
    }

    fn desktop_web_surface_requests(&self) -> Option<Box<dyn std::any::Any>> {
        self.program()
            .and_then(RuntimeProgram::desktop_web_surface_requests)
    }

    fn desktop_web_surface_event(
        &mut self,
        event: Box<dyn std::any::Any>,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.program_mut()
            .map(|program| program.desktop_web_surface_event(event, context))
            .unwrap_or_default()
    }

    fn notification_event(
        &mut self,
        event: nana_ui_platform::NotificationEvent,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.program_mut()
            .map(|program| program.notification_event(event, context))
            .unwrap_or_default()
    }

    fn launch_requested(
        &mut self,
        request: LaunchRequest,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        match self.program_mut() {
            Some(program) => program.launch_requested(request, context),
            None => {
                self.launch_requests.push(request);
                RuntimeProgramUpdate::default()
            }
        }
    }

    /// A launch has nothing to save: the system quits it as usual.
    fn handles_quit(&self) -> bool {
        self.program().is_some_and(RuntimeProgram::handles_quit)
    }

    fn quit_requested(
        &mut self,
        reason: nana_ui_platform::QuitReason,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.program_mut()
            .map(|program| program.quit_requested(reason, context))
            .unwrap_or_default()
    }

    fn quit_reply(&self) -> nana_ui_platform::QuitReply {
        self.program()
            .map_or(nana_ui_platform::QuitReply::Proceed, |program| {
                program.quit_reply()
            })
    }

    fn initialize(
        context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<(Self, Vec<Self::Message>), Self::Error> {
        let (launch, messages) = L::initialize(context)?;
        Ok((
            Self {
                stage: Stage::Launching(launch),
                animation_epoch: None,
                missed: MissedWindowState::default(),
                launch_requests: Vec::new(),
                takeover: Takeover {
                    settled: false,
                    retry_at: None,
                    deadline: Instant::now() + L::TAKEOVER_TIMEOUT,
                },
            },
            messages,
        ))
    }

    /// Read once, right after `initialize`, when there is no program yet:
    /// the splash stays until `Staged` hands it to the program.
    fn startup_takeover(&self) -> StartupTakeover {
        StartupTakeover::Deferred
    }

    fn startup_changed(
        &mut self,
        status: &StartupStatus,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.program_mut()
            .map(|program| program.startup_changed(status, context))
            .unwrap_or_default()
    }

    fn with_document<R>(
        &self,
        id: WindowId,
        f: impl FnOnce(&RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        match &self.stage {
            Stage::Running(program) => program.with_document(id, f),
            Stage::Launching(launch) if id == WindowId::PRIMARY => Ok(Some(f(launch.document()))),
            Stage::Launching(_) => Ok(None),
        }
    }

    fn with_document_mut<R>(
        &mut self,
        id: WindowId,
        f: impl FnOnce(&mut RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        match &mut self.stage {
            Stage::Running(program) => program.with_document_mut(id, f),
            Stage::Launching(launch) if id == WindowId::PRIMARY => {
                Ok(Some(f(launch.document_mut())))
            }
            Stage::Launching(_) => Ok(None),
        }
    }

    fn update(
        &mut self,
        message: Self::Message,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        let launched = match &mut self.stage {
            Stage::Running(program) => return program.update(message, context),
            Stage::Launching(launch) => launch.update(message, context),
        };
        match launched {
            LaunchUpdate::Continue(update) => update,
            LaunchUpdate::Ready(program, update) => self.ready(program, update, context),
        }
    }

    fn theme(&self) -> Arc<CompiledTheme> {
        match &self.stage {
            Stage::Running(program) => program.theme(),
            Stage::Launching(launch) => builtin_theme_arc(launch.theme_mode()),
        }
    }

    fn theme_for(&self, id: WindowId) -> Option<Arc<CompiledTheme>> {
        match &self.stage {
            Stage::Running(program) => program.theme_for(id),
            Stage::Launching(_) => None,
        }
    }

    fn window_background_for(&self, id: WindowId) -> Option<SemanticColor> {
        match &self.stage {
            Stage::Running(program) => program.window_background_for(id),
            Stage::Launching(launch) => launch.window_background(),
        }
    }

    fn window_material_mode_for(&self, id: WindowId) -> MaterialEffect {
        match &self.stage {
            Stage::Running(program) => program.window_material_mode_for(id),
            Stage::Launching(launch) => launch.window_material_mode(),
        }
    }

    fn appearance_backdrop_opacity_for(&self, id: WindowId) -> f32 {
        match &self.stage {
            Stage::Running(program) => program.appearance_backdrop_opacity_for(id),
            Stage::Launching(_) => 1.0,
        }
    }

    fn host_textures(&self, id: WindowId) -> Option<HostTextureRegistry> {
        self.program()?.host_textures(id)
    }

    fn scene_gpu_renderers(&self, id: WindowId) -> Option<SceneGpuRendererRegistry> {
        self.program()?.scene_gpu_renderers(id)
    }

    fn scene_resource_producers(&self, id: WindowId) -> Option<SceneResourceProducerRegistry> {
        self.program()?.scene_resource_producers(id)
    }

    fn resource_fetch_host(&self, id: WindowId) -> Option<nana_ui_platform::SharedFetchHost> {
        self.program()?.resource_fetch_host(id)
    }

    fn prepare_window_frame(
        &mut self,
        id: WindowId,
        context: &RuntimeProgramContext<Self::Message>,
    ) {
        if let Some(program) = self.program_mut() {
            program.prepare_window_frame(id, context);
        }
    }

    fn window_frame_presented(
        &mut self,
        id: WindowId,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.program_mut()
            .map(|program| program.window_frame_presented(id, context))
            .unwrap_or_default()
    }

    fn output_trace_enabled(&self, id: WindowId) -> bool {
        self.program()
            .is_some_and(|program| program.output_trace_enabled(id))
    }

    fn window_output_trace(
        &mut self,
        id: WindowId,
        trace: OutputTraceSnapshot,
        context: &RuntimeProgramContext<Self::Message>,
    ) {
        if let Some(program) = self.program_mut() {
            program.window_output_trace(id, trace, context);
        }
    }

    fn window_output(&self, id: WindowId) -> Option<WindowOutputConfig> {
        self.program()?.window_output(id)
    }

    fn window_output_frame(
        &mut self,
        id: WindowId,
        frame: &WindowOutputFrame,
        context: &RuntimeProgramContext<Self::Message>,
    ) {
        if let Some(program) = self.program_mut() {
            program.window_output_frame(id, frame, context);
        }
    }

    fn window_output_status(
        &mut self,
        id: WindowId,
        status: WindowOutputStatus,
        context: &RuntimeProgramContext<Self::Message>,
    ) {
        if let Some(program) = self.program_mut() {
            program.window_output_status(id, status, context);
        }
    }

    fn bind_window(
        &mut self,
        id: WindowId,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        self.program_mut()
            .map(|program| program.bind_window(id, context))
            .unwrap_or_default()
    }

    fn rebuild_gpu(&mut self, context: &RuntimeProgramContext<Self::Message>) {
        if let Some(program) = self.program_mut() {
            program.rebuild_gpu(context);
        }
    }

    fn host_failure(&mut self, failure: HostFailure) {
        if let Some(program) = self.program_mut() {
            program.host_failure(failure);
        }
    }

    fn claim_input(
        &mut self,
        id: WindowId,
        probe: InputProbe<'_>,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> InputClaim {
        self.program_mut().map_or(InputClaim::Pass, |program| {
            program.claim_input(id, probe, context)
        })
    }

    fn input_event(
        &mut self,
        id: WindowId,
        input: RoutedInput<'_>,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        match self.program_mut() {
            Some(program) => program.input_event(id, input, context),
            None => Ok(RuntimeProgramUpdate::default()),
        }
    }

    fn initialize_window(
        &mut self,
        id: WindowId,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<(), String> {
        match &mut self.stage {
            Stage::Running(program) => program.initialize_window(id, context),
            Stage::Launching(_) if id == WindowId::PRIMARY => Ok(()),
            Stage::Launching(_) => Err("no window opens while the program is launching".into()),
        }
    }

    fn discard_window(&mut self, id: WindowId) {
        if let Some(program) = self.program_mut() {
            program.discard_window(id);
        }
    }

    fn window_event(
        &mut self,
        event: WindowEvent,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        match &mut self.stage {
            Stage::Running(program) => program.window_event(event, context),
            Stage::Launching(_) => {
                self.missed.record(event);
                RuntimeProgramUpdate::default()
            }
        }
    }

    fn frame_demand(&self, id: WindowId) -> FrameDemand {
        self.program()
            .map_or(FrameDemand::OnDemand, |program| program.frame_demand(id))
    }

    fn continuous_presentation(&self, id: WindowId) -> bool {
        self.program()
            .is_some_and(|program| program.continuous_presentation(id))
    }

    fn max_frame_rate(&self, id: WindowId) -> Option<std::num::NonZeroU32> {
        self.program()
            .and_then(|program| program.max_frame_rate(id))
    }

    fn next_wakeup(&self) -> Option<Instant> {
        let program = self.program().and_then(RuntimeProgram::next_wakeup);
        match (program, self.takeover.retry_at) {
            (Some(program), Some(retry)) => Some(program.min(retry)),
            (program, retry) => program.or(retry),
        }
    }

    fn wake(
        &mut self,
        now: Instant,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        if self.program().is_some() && self.takeover.retry_at.is_some_and(|retry| now >= retry) {
            self.takeover.retry_at = None;
            if let Some(failed) = self.take_over(context) {
                return failed;
            }
        }
        self.program_mut()
            .map(|program| program.wake(now, context))
            .unwrap_or_default()
    }

    fn sync_animation_clock(&mut self, epoch: Instant) {
        self.animation_epoch = Some(epoch);
        if let Some(program) = self.program_mut() {
            program.sync_animation_clock(epoch);
        }
    }

    fn animation_frame(
        &mut self,
        id: WindowId,
        frame: AnimationFrame,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        match self.program_mut() {
            Some(program) => program.animation_frame(id, frame, context),
            None => Ok(RuntimeProgramUpdate::default()),
        }
    }

    fn take_accessibility_update(&mut self, id: WindowId) -> Option<AccessibilityUpdate> {
        self.program_mut()?.take_accessibility_update(id)
    }

    fn accessibility_action(
        &mut self,
        id: WindowId,
        request: AccessibilityActionRequest,
        context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        match self.program_mut() {
            Some(program) => program.accessibility_action(id, request, context),
            None => Ok(RuntimeProgramUpdate::default()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_platform::{
        CanonicalInputEvent, DeviceId, EndpointGeneration, InputPayload, InputSequencer,
        InputSourceId,
    };
    use nana_ui_renderer::{CompositionWork, ResolvedWindowPresentation};
    use nana_ui_runtime::{AccessibilityAction, DocumentId, StableNodeId};

    const SCENE: SemanticColor = SemanticColor::rgb8(20, 80, 160);
    const PLACEHOLDER: SemanticColor = SemanticColor::rgb8(0, 0, 0);
    const EVERY_FRAME: FrameDemand = FrameDemand::Continuous(std::num::NonZeroU32::MIN);

    fn document(id: u64) -> RuntimeDocument {
        RuntimeDocument::new(DocumentId::new(id).unwrap())
    }

    /// The program once built: answers with values of its own.
    struct Built {
        document: RuntimeDocument,
        clock: Option<Instant>,
        updates: usize,
        window_events: Vec<WindowEvent>,
        launch_requests: Vec<LaunchRequest>,
        quits: Vec<nana_ui_platform::QuitReason>,
        /// Hooks an accessibility action reached, in order.
        assisted: Vec<&'static str>,
    }

    impl RuntimeProgram for Built {
        type Message = u8;
        type Error = String;

        fn initialize(_context: &RuntimeProgramContext<u8>) -> Result<(Self, Vec<u8>), String> {
            unreachable!("a launch builds it")
        }

        fn with_document<R>(
            &self,
            id: WindowId,
            f: impl FnOnce(&RuntimeDocument) -> R,
        ) -> Result<Option<R>, DocumentAccessError> {
            Ok((id == WindowId::PRIMARY).then(|| f(&self.document)))
        }

        fn with_document_mut<R>(
            &mut self,
            id: WindowId,
            f: impl FnOnce(&mut RuntimeDocument) -> R,
        ) -> Result<Option<R>, DocumentAccessError> {
            Ok((id == WindowId::PRIMARY).then(|| f(&mut self.document)))
        }

        fn update(&mut self, _: u8, _: &RuntimeProgramContext<u8>) -> RuntimeProgramUpdate {
            self.updates += 1;
            RuntimeProgramUpdate::redraw(WindowId::PRIMARY)
        }

        fn launch_requested(
            &mut self,
            request: LaunchRequest,
            _: &RuntimeProgramContext<u8>,
        ) -> RuntimeProgramUpdate {
            self.launch_requests.push(request);
            RuntimeProgramUpdate::present(WindowId::PRIMARY)
        }

        fn accessibility_action(
            &mut self,
            id: WindowId,
            request: AccessibilityActionRequest,
            _: &RuntimeProgramContext<u8>,
        ) -> Result<RuntimeProgramUpdate, FrameworkError> {
            self.assisted.push("action");
            if request.action == AccessibilityAction::Collapse {
                return Err(FrameworkError::InvalidInput);
            }
            Ok(RuntimeProgramUpdate::redraw(id))
        }

        fn input_event(
            &mut self,
            _: WindowId,
            input: RoutedInput<'_>,
            _: &RuntimeProgramContext<u8>,
        ) -> Result<RuntimeProgramUpdate, FrameworkError> {
            assert_eq!(input.event.payload, InputPayload::AccessibilityAction);
            self.assisted.push("input");
            Ok(RuntimeProgramUpdate::exit())
        }

        fn handles_quit(&self) -> bool {
            true
        }

        fn quit_requested(
            &mut self,
            reason: nana_ui_platform::QuitReason,
            _: &RuntimeProgramContext<u8>,
        ) -> RuntimeProgramUpdate {
            self.quits.push(reason);
            RuntimeProgramUpdate::default()
        }

        fn quit_reply(&self) -> nana_ui_platform::QuitReply {
            nana_ui_platform::QuitReply::Cancel {
                reason: String::new(),
            }
        }

        fn theme(&self) -> Arc<CompiledTheme> {
            builtin_theme_arc(ThemeAppearance::Light)
        }

        fn window_background_for(&self, _: WindowId) -> Option<SemanticColor> {
            Some(SCENE)
        }

        fn continuous_presentation(&self, _id: WindowId) -> bool {
            true
        }

        fn frame_demand(&self, _id: WindowId) -> FrameDemand {
            EVERY_FRAME
        }

        fn sync_animation_clock(&mut self, epoch: Instant) {
            self.clock = Some(epoch);
        }

        fn window_event(
            &mut self,
            event: WindowEvent,
            _: &RuntimeProgramContext<u8>,
        ) -> RuntimeProgramUpdate {
            let id = nana_ui_headless::event_window(&event);
            self.window_events.push(event);
            RuntimeProgramUpdate {
                window_commands: vec![nana_ui_platform::host::WindowCommand::SetAlwaysOnTop {
                    id,
                    always_on_top: true,
                }],
                ..RuntimeProgramUpdate::default()
            }
        }
    }

    /// Builds [`Built`] on its second message.
    struct Booting {
        placeholder: RuntimeDocument,
        steps: u8,
    }

    impl Launch for Booting {
        type Program = Built;
        const TAKEOVER_TIMEOUT: Duration = Duration::from_secs(60);

        fn initialize(_context: &RuntimeProgramContext<u8>) -> Result<(Self, Vec<u8>), String> {
            Ok((
                Self {
                    placeholder: document(31),
                    steps: 0,
                },
                Vec::new(),
            ))
        }

        fn update(&mut self, _: u8, _: &RuntimeProgramContext<u8>) -> LaunchUpdate<Built> {
            self.steps += 1;
            if self.steps < 2 {
                return LaunchUpdate::Continue(RuntimeProgramUpdate::default());
            }
            LaunchUpdate::Ready(
                Built {
                    document: document(1),
                    clock: None,
                    updates: 0,
                    window_events: Vec::new(),
                    launch_requests: Vec::new(),
                    quits: Vec::new(),
                    assisted: Vec::new(),
                },
                RuntimeProgramUpdate::redraw_all(),
            )
        }

        fn document(&self) -> &RuntimeDocument {
            &self.placeholder
        }

        fn document_mut(&mut self) -> &mut RuntimeDocument {
            &mut self.placeholder
        }

        fn theme_mode(&self) -> ThemeAppearance {
            ThemeAppearance::Dark
        }

        fn window_background(&self) -> Option<SemanticColor> {
            Some(PLACEHOLDER)
        }
    }

    fn context() -> RuntimeProgramContext<u8> {
        nana_ui_renderer::__framework::new_program_context(
            WindowId::PRIMARY,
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

    fn document_id(program: &Staged<Booting>) -> Option<u64> {
        program
            .with_document(WindowId::PRIMARY, |document| document.document().get())
            .unwrap()
    }

    /// Before the program exists the launch answers, with its placeholder for
    /// the primary window only; once it is built every hook is the program's
    /// and the splash is asked for on its behalf.
    #[test]
    fn a_staged_program_answers_for_its_launch_then_forwards_to_the_program() {
        let context = context();
        let (mut staged, _) = Staged::<Booting>::initialize(&context).unwrap();
        let epoch = Instant::now();
        staged.sync_animation_clock(epoch);

        assert_eq!(staged.startup_takeover(), StartupTakeover::Deferred);
        assert_eq!(document_id(&staged), Some(31));
        assert!(staged.with_document(WindowId(9), |_| ()).unwrap().is_none());
        assert_eq!(
            staged.window_background_for(WindowId::PRIMARY),
            Some(PLACEHOLDER)
        );
        assert_eq!(staged.theme().appearance(), ThemeAppearance::Dark);
        assert!(!staged.continuous_presentation(WindowId::PRIMARY));
        assert_eq!(
            staged.frame_demand(WindowId::PRIMARY),
            FrameDemand::OnDemand
        );
        assert!(staged.initialize_window(WindowId(9), &context).is_err());

        assert_eq!(staged.update(0, &context), RuntimeProgramUpdate::default());
        assert!(staged.program().is_none());
        assert_eq!(
            staged.update(0, &context),
            RuntimeProgramUpdate::redraw_all()
        );

        let program = staged.program().expect("built on the second step");
        assert_eq!(program.clock, Some(epoch), "the clock reaches the program");
        assert_eq!(document_id(&staged), Some(1));
        assert_eq!(staged.window_background_for(WindowId::PRIMARY), Some(SCENE));
        assert_eq!(staged.theme().appearance(), ThemeAppearance::Light);
        assert!(staged.continuous_presentation(WindowId::PRIMARY));
        assert_eq!(staged.frame_demand(WindowId::PRIMARY), EVERY_FRAME);
        staged.update(0, &context);
        assert_eq!(staged.program().unwrap().updates, 1, "messages are its now");

        // A detached host has no ticket: the takeover is asked again soon.
        let retry = staged.next_wakeup().expect("a takeover retry");
        assert!(retry > Instant::now() - Duration::from_secs(1));
    }

    /// `Staged` forwards [`RuntimeProgram`] by hand, so a hook added to the
    /// trait and not here would silently keep its default for every staged
    /// program. Both sources are read as text: a method the trait declares
    /// must be one this file's impl names.
    #[test]
    fn staged_forwards_every_runtime_program_hook() {
        fn methods<'a>(source: &'a str, header: &str) -> Vec<&'a str> {
            let body = &source[source.find(header).expect("the block exists")..];
            // `lines` drops a `\r` too, so a CRLF checkout finds the end.
            body.lines()
                .take_while(|line| *line != "}")
                .filter_map(|line| line.strip_prefix("    fn "))
                .map(|rest| {
                    let end = rest
                        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .unwrap_or(rest.len());
                    &rest[..end]
                })
                .collect()
        }
        let declared = methods(
            include_str!("../../nana-ui-renderer/src/runtime_host.rs"),
            "pub trait RuntimeProgram: Sized + 'static {",
        );
        let forwarded = methods(
            include_str!("staged.rs"),
            "impl<L: Launch> RuntimeProgram for Staged<L> {",
        );
        assert!(declared.len() > 40, "the trait was found: {declared:?}");
        let missing: Vec<_> = declared
            .iter()
            .filter(|name| !forwarded.contains(name))
            .collect();
        assert!(missing.is_empty(), "Staged does not forward {missing:?}");
    }

    #[test]
    fn a_quit_is_the_systems_until_the_program_is_built() {
        let context = context();
        let (mut staged, _) = Staged::<Booting>::initialize(&context).unwrap();
        assert!(!staged.handles_quit());
        staged.update(0, &context);
        staged.update(0, &context);
        assert!(staged.handles_quit());
        staged.quit_requested(nana_ui_platform::QuitReason::SessionEnd, &context);
        assert_eq!(
            staged.program().unwrap().quits,
            [nana_ui_platform::QuitReason::SessionEnd]
        );
        assert!(matches!(
            staged.quit_reply(),
            nana_ui_platform::QuitReply::Cancel { .. }
        ));
    }

    /// The desktop host ends an assistive technology's action where it ends
    /// any other input: the program sees it once, after it ran.
    #[test]
    fn an_accessibility_action_ends_in_the_programs_input() {
        let context = context();
        let (mut staged, _) = Staged::<Booting>::initialize(&context).unwrap();
        staged.update(0, &context);
        staged.update(0, &context);
        let event = CanonicalInputEvent {
            metadata: InputSequencer::new(InputSourceId(1), EndpointGeneration(1))
                .stamp(DeviceId(0), Duration::ZERO),
            payload: InputPayload::AccessibilityAction,
        };
        let mut perform = |action| {
            let request = AccessibilityActionRequest {
                target: StableNodeId::new(1).unwrap(),
                action,
            };
            let result = nana_ui_renderer::__framework::perform_accessibility_action(
                &mut staged,
                WindowId::PRIMARY,
                request,
                &event,
                &context,
            );
            let program = staged.program_mut().unwrap();
            (result, std::mem::take(&mut program.assisted))
        };
        let (update, assisted) = perform(AccessibilityAction::Click);
        assert_eq!(assisted, ["action", "input"]);
        assert_eq!(
            update.unwrap(),
            RuntimeProgramUpdate::redraw(WindowId::PRIMARY).merge(RuntimeProgramUpdate::exit()),
            "what both hooks asked for is applied"
        );
        let (failed, assisted) = perform(AccessibilityAction::Collapse);
        assert!(failed.is_err());
        assert_eq!(assisted, ["action"], "nothing happened to follow up");
    }

    /// A file the user opened while the application was still starting is
    /// opened once the program exists.
    #[test]
    fn a_launch_request_during_the_launch_waits_for_the_program() {
        let context = context();
        let (mut staged, _) = Staged::<Booting>::initialize(&context).unwrap();
        let request = LaunchRequest {
            arguments: vec!["notes.txt".into()],
            working_directory: None,
        };
        assert_eq!(
            staged.launch_requested(request.clone(), &context),
            RuntimeProgramUpdate::default()
        );
        staged.update(0, &context);
        let handed_over = staged.update(0, &context);
        assert_eq!(staged.program().unwrap().launch_requests, [request]);
        assert_eq!(
            handed_over.window_commands,
            RuntimeProgramUpdate::present(WindowId::PRIMARY).window_commands
        );
    }

    /// What the host reported into the placeholder when the primary window
    /// opened reaches the program's document, since the host will not
    /// report it again until it changes.
    #[test]
    fn host_reported_preferences_reach_the_built_programs_document() {
        let context = context();
        let (mut staged, _) = Staged::<Booting>::initialize(&context).unwrap();
        staged
            .with_document_mut(WindowId::PRIMARY, |document| {
                let context = document.context_mut();
                context.set_system_reduced_motion(true);
                context.set_high_contrast(true);
                context.set_eyedropper_supported(true);
                context.set_system_wheel_scroll_lines([2.0, 3.0]);
            })
            .unwrap();

        staged.update(0, &context);
        staged.update(0, &context);
        assert_eq!(document_id(&staged), Some(1));

        let (reduced, high_contrast, eyedropper, wheel_lines) = staged
            .with_document(WindowId::PRIMARY, |document| {
                let context = document.context();
                (
                    context.system_reduced_motion(),
                    context.world().high_contrast(),
                    context.world().eyedropper_supported(),
                    context.wheel_scroll_lines(),
                )
            })
            .unwrap()
            .unwrap();
        assert!(reduced, "system reduce motion");
        assert!(high_contrast, "high contrast");
        assert!(eyedropper, "screen color picking");
        assert_eq!(wheel_lines, [2.0, 3.0], "system lines per wheel notch");
    }

    /// The host reports window state only on change, so what it reported
    /// while launching (a pointer already over the window) reaches the
    /// program when it is built: the latest of each kind, once, with the
    /// program's answers. Requests and moments are not repeated.
    #[test]
    fn window_state_reported_while_launching_reaches_the_built_program() {
        let context = context();
        let id = WindowId::PRIMARY;
        let presence = |inside| WindowEvent::PointerPresenceChanged { id, inside };
        let focus = |focused| WindowEvent::FocusChanged { id, focused };
        let (mut staged, _) = Staged::<Booting>::initialize(&context).unwrap();

        for event in [
            WindowEvent::Ready {
                id,
                geometry: nana_ui_platform::WindowGeometry::default(),
            },
            presence(true),
            focus(true),
            presence(false),
            WindowEvent::CloseRequested { id },
            presence(true),
        ] {
            assert_eq!(
                staged.window_event(event, &context),
                RuntimeProgramUpdate::default()
            );
        }
        staged.update(0, &context);
        let handed_over = staged.update(0, &context);

        assert_eq!(
            staged.program().unwrap().window_events,
            [focus(true), presence(true)]
        );
        assert_eq!(
            handed_over.redraw,
            RuntimeProgramUpdate::redraw_all().redraw
        );
        assert_eq!(handed_over.window_commands.len(), 2, "its answers apply");

        staged.window_event(presence(false), &context);
        staged.update(0, &context);
        assert_eq!(
            staged.program().unwrap().window_events,
            [focus(true), presence(true), presence(false)],
            "forwarded directly from now on"
        );
    }
}
