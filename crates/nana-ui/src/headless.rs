//! A host with no native window: drives a [`RuntimeProgram`] on a GPU
//! context by adapting [`nana_ui_headless::HeadlessRuntime`].

use std::sync::Arc;
use std::time::{Duration, Instant};

use nana_ui_core::CompiledTheme;
use nana_ui_platform::host::WindowCommand;
use nana_ui_platform::{InputPayload, SharedFetchHost, WindowEvent, WindowGeometry, WindowId};
use nana_ui_runtime::{
    AccessibilityActionRequest, AccessibilityUpdate, AnimationFrame, FrameworkError, InputProbe,
    WorkCounters,
};

use crate::runtime_host::{HostDocumentAccess, RuntimeProgram, RuntimeProgramContext};
use crate::{
    DocumentAccessError, GpuContext, HostFailure, HostTextureBinding, HostTextureRegistry,
    HostTextureRgba8Format, RoutedInput, RuntimeAnimationClock, RuntimeDocument,
    RuntimeProgramUpdate, WindowDescriptor,
};

pub use nana_ui_headless::headless::{
    HeadlessColorSampler, HeadlessFileDialog, HeadlessOptions, HeadlessQuiesce, HeadlessReport,
    HeadlessTurn, HeadlessWindow, headless_geometry,
};

struct RuntimeBridge<P: RuntimeProgram> {
    program: P,
    gpu: GpuContext,
}

impl<P: RuntimeProgram> RuntimeBridge<P> {
    fn runtime_context(
        &self,
        context: &nana_ui_headless::HeadlessProgramContext<P::Message>,
    ) -> RuntimeProgramContext<P::Message> {
        RuntimeProgramContext::from_headless(context, &self.gpu)
    }
}

impl<P: RuntimeProgram> nana_ui_headless::HeadlessProgram for RuntimeBridge<P> {
    type Message = P::Message;
    type Error = P::Error;

    fn initialize(
        _context: &nana_ui_headless::HeadlessProgramContext<Self::Message>,
    ) -> Result<(Self, Vec<Self::Message>), Self::Error> {
        unreachable!("RuntimeBridge is always constructed via HeadlessRuntime::new_with")
    }

    fn startup_takeover(&self) -> crate::StartupTakeover {
        self.program.startup_takeover()
    }

    fn startup_changed(
        &mut self,
        status: &crate::StartupStatus,
        context: &nana_ui_headless::HeadlessProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        let ctx = self.runtime_context(context);
        self.program.startup_changed(status, &ctx)
    }

    fn with_document<R>(
        &self,
        id: WindowId,
        f: impl FnOnce(&RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        self.program.with_document(id, f)
    }

    fn with_document_mut<R>(
        &mut self,
        id: WindowId,
        f: impl FnOnce(&mut RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        self.program.with_document_mut(id, f)
    }

    fn update(
        &mut self,
        message: Self::Message,
        context: &nana_ui_headless::HeadlessProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        let ctx = self.runtime_context(context);
        self.program.update(message, &ctx)
    }

    fn theme(&self) -> Arc<CompiledTheme> {
        self.program.theme()
    }

    fn theme_for(&self, id: WindowId) -> Option<Arc<CompiledTheme>> {
        self.program.theme_for(id)
    }

    fn resource_fetch_host(&self, id: WindowId) -> Option<SharedFetchHost> {
        self.program.resource_fetch_host(id)
    }

    fn prepare_window_frame(
        &mut self,
        id: WindowId,
        context: &nana_ui_headless::HeadlessProgramContext<Self::Message>,
    ) {
        let ctx = self.runtime_context(context);
        self.program.prepare_window_frame(id, &ctx);
    }

    fn window_frame_presented(
        &mut self,
        id: WindowId,
        context: &nana_ui_headless::HeadlessProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        let ctx = self.runtime_context(context);
        self.program.window_frame_presented(id, &ctx)
    }

    fn bind_window(
        &mut self,
        id: WindowId,
        context: &nana_ui_headless::HeadlessProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        let ctx = self.runtime_context(context);
        self.program.bind_window(id, &ctx)
    }

    fn host_failure(&mut self, failure: HostFailure) {
        self.program.host_failure(failure);
    }

    fn claim_input(
        &mut self,
        id: WindowId,
        probe: InputProbe<'_>,
        context: &nana_ui_headless::HeadlessProgramContext<Self::Message>,
    ) -> nana_ui_platform::InputClaim {
        let ctx = self.runtime_context(context);
        self.program.claim_input(id, probe, &ctx)
    }

    fn input_event(
        &mut self,
        id: WindowId,
        input: RoutedInput<'_>,
        context: &nana_ui_headless::HeadlessProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        let ctx = self.runtime_context(context);
        self.program.input_event(id, input, &ctx)
    }

    fn initialize_window(
        &mut self,
        id: WindowId,
        context: &nana_ui_headless::HeadlessProgramContext<Self::Message>,
    ) -> Result<(), String> {
        let ctx = self.runtime_context(context);
        self.program.initialize_window(id, &ctx)
    }

    fn discard_window(&mut self, id: WindowId) {
        self.program.discard_window(id);
    }

    fn window_event(
        &mut self,
        event: WindowEvent,
        context: &nana_ui_headless::HeadlessProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        let ctx = self.runtime_context(context);
        self.program.window_event(event, &ctx)
    }

    fn frame_demand(&self, id: WindowId) -> crate::FrameDemand {
        self.program.frame_demand(id)
    }

    fn continuous_presentation(&self, id: WindowId) -> bool {
        self.program.continuous_presentation(id)
    }

    fn max_frame_rate(&self, id: WindowId) -> Option<std::num::NonZeroU32> {
        self.program.max_frame_rate(id)
    }

    fn next_wakeup(&self) -> Option<Instant> {
        self.program.next_wakeup()
    }

    fn wake(
        &mut self,
        now: Instant,
        context: &nana_ui_headless::HeadlessProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        let ctx = self.runtime_context(context);
        self.program.wake(now, &ctx)
    }

    fn sync_animation_clock(&mut self, epoch: Instant) {
        self.program.sync_animation_clock(epoch);
    }

    fn animation_frame(
        &mut self,
        id: WindowId,
        frame: AnimationFrame,
        context: &nana_ui_headless::HeadlessProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        let ctx = self.runtime_context(context);
        self.program.animation_frame(id, frame, &ctx)
    }

    fn take_accessibility_update(&mut self, id: WindowId) -> Option<AccessibilityUpdate> {
        self.program.take_accessibility_update(id)
    }

    fn accessibility_action(
        &mut self,
        id: WindowId,
        request: AccessibilityActionRequest,
        context: &nana_ui_headless::HeadlessProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        let ctx = self.runtime_context(context);
        self.program.accessibility_action(id, request, &ctx)
    }

    fn before_document_flush(&mut self, id: WindowId) {
        let pending_fonts = self
            .program
            .write_document(id, |document| {
                document.context_mut().take_pending_font_faces()
            })
            .unwrap_or_default();
        if !pending_fonts.is_empty() {
            let _ = crate::font_face_ingest::ingest_font_face_rules(&pending_fonts);
        }
    }

    fn handle_host_window_request(
        &mut self,
        request: nana_ui_headless::window_service::HostRequest,
        service: &nana_ui_headless::WindowService,
    ) {
        crate::window_service::handle_headless_host_request(request, service);
    }
}

/// A [`RuntimeProgram`] run without a native window.
pub struct HeadlessRuntime<P: RuntimeProgram> {
    inner: nana_ui_headless::HeadlessRuntime<RuntimeBridge<P>>,
}

impl<P: RuntimeProgram> HeadlessRuntime<P> {
    /// Initialize the program on `gpu` with a primary window of `geometry`,
    /// then deliver `Ready` and the startup messages, as the Scene host does.
    pub fn new(
        gpu: GpuContext,
        primary: WindowDescriptor,
        geometry: WindowGeometry,
        options: HeadlessOptions,
    ) -> Result<Self, String> {
        let inner =
            nana_ui_headless::HeadlessRuntime::new_with(primary, geometry, options, |context| {
                let runtime_ctx = RuntimeProgramContext::from_headless(context, &gpu);
                let (program, startup_messages) =
                    P::initialize(&runtime_ctx).map_err(|error| error.to_string())?;
                Ok((RuntimeBridge { program, gpu }, startup_messages))
            })?;
        Ok(Self { inner })
    }

    pub fn program(&self) -> &P {
        &self.inner.program().program
    }

    pub fn program_mut(&mut self) -> &mut P {
        &mut self.inner.program_mut().program
    }

    pub fn gpu(&self) -> &GpuContext {
        &self.inner.program().gpu
    }

    pub fn host_textures(&self, id: WindowId) -> Option<HostTextureRegistry> {
        self.program().host_textures(id)
    }

    pub fn upload_rgba8_texture(
        &self,
        id: WindowId,
        slot: impl Into<nana_ui_runtime::TextureSlotName>,
        width: u32,
        height: u32,
        format: HostTextureRgba8Format,
        bytes: &[u8],
    ) -> Result<HostTextureBinding, String> {
        let registry = self
            .program()
            .host_textures(id)
            .ok_or_else(|| format!("window {} has no HostTextureRegistry", id.0))?;
        registry
            .upload_rgba8(self.gpu(), slot, width, height, format, bytes)
            .map_err(|error| error.to_string())
    }

    pub fn remove_host_texture(
        &self,
        id: WindowId,
        slot: impl AsRef<str>,
    ) -> Option<HostTextureBinding> {
        self.program()
            .host_textures(id)
            .and_then(|registry| registry.remove(slot))
    }

    pub fn clock(&self) -> RuntimeAnimationClock {
        self.inner.clock()
    }

    pub fn use_manual_clock(&mut self) -> Instant {
        self.inner.use_manual_clock()
    }

    pub fn use_system_clock(&mut self) {
        self.inner.use_system_clock();
    }

    pub fn is_manual_clock(&self) -> bool {
        self.inner.is_manual_clock()
    }

    pub fn now_instant(&self) -> Instant {
        self.inner.now_instant()
    }

    pub fn advance_clock(&mut self, delta: Duration) -> Instant {
        self.inner.advance_clock(delta)
    }

    pub fn step(&mut self, delta: Duration) -> HeadlessTurn {
        self.inner.step(delta)
    }

    pub fn next_wakeup(&self) -> Option<Instant> {
        self.inner.next_wakeup()
    }

    pub fn turn_until_quiescent(&mut self, step: Duration, max_steps: usize) -> HeadlessQuiesce {
        self.inner.turn_until_quiescent(step, max_steps)
    }

    pub fn context_for(&self, id: WindowId) -> RuntimeProgramContext<P::Message> {
        let base = self.inner.context_for(id);
        RuntimeProgramContext::from_headless(&base, self.gpu())
    }

    pub fn window(&self, id: WindowId) -> Option<&HeadlessWindow> {
        self.inner.window(id)
    }

    pub fn windows(&self) -> impl Iterator<Item = (WindowId, &HeadlessWindow)> {
        self.inner.windows()
    }

    pub fn cursor(&self, id: WindowId) -> Option<nana_ui_platform::CursorIcon> {
        self.inner.cursor(id)
    }

    pub fn window_by_tag(&self, tag: &str) -> Option<WindowId> {
        self.inner.window_by_tag(tag)
    }

    pub fn with_document<R>(
        &self,
        id: WindowId,
        f: impl FnOnce(&RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        self.inner.with_document(id, f)
    }

    pub fn with_document_mut<R>(
        &mut self,
        id: WindowId,
        f: impl FnOnce(&mut RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        self.inner.with_document_mut(id, f)
    }

    pub fn set_file_dialog(&mut self, answer: HeadlessFileDialog) {
        self.inner.set_file_dialog(answer);
    }

    pub fn set_color_sampler(&mut self, answer: HeadlessColorSampler) {
        self.inner.set_color_sampler(answer);
    }

    pub fn set_quiet_messages(&mut self, quiet: impl Fn(&P::Message) -> bool + 'static) {
        self.inner.set_quiet_messages(quiet);
    }

    pub fn take_window_commands(&mut self) -> Vec<WindowCommand> {
        self.inner.take_window_commands()
    }

    pub fn take_report(&mut self) -> HeadlessReport {
        self.inner.take_report()
    }

    pub fn dispatch(&self, message: P::Message) {
        self.inner.dispatch(message);
    }

    pub fn update(&mut self, message: P::Message) {
        self.inner.update(message);
    }

    pub fn wake(&mut self) {
        self.inner.wake();
    }

    pub fn turn(&mut self) -> HeadlessTurn {
        self.inner.turn()
    }

    pub fn present(&mut self, id: WindowId) -> Option<WorkCounters> {
        self.inner.present(id)
    }

    pub fn set_pointer(&mut self, id: WindowId, position: Option<(f32, f32)>) {
        self.inner.set_pointer(id, position);
    }

    pub fn input(
        &mut self,
        id: WindowId,
        payload: InputPayload,
        text: Option<&str>,
    ) -> Result<(), FrameworkError> {
        self.inner.input(id, payload, text)
    }

    pub fn accessibility_action(
        &mut self,
        id: WindowId,
        request: AccessibilityActionRequest,
    ) -> Result<(), FrameworkError> {
        self.inner.accessibility_action(id, request)
    }

    pub fn window_event(&mut self, event: WindowEvent) {
        self.inner.window_event(event);
    }

    pub fn resize(&mut self, id: WindowId, logical_size: (f32, f32), scale_factor: f32) {
        self.inner.resize(id, logical_size, scale_factor);
    }

    pub fn apply_update(&mut self, update: RuntimeProgramUpdate) {
        self.inner.apply_update(update);
    }
}
