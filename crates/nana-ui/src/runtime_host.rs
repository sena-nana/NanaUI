//! Backend-neutral GPU-enabled application contract extending `nana-ui-headless`.

use std::any::Any;
use std::fmt;
use std::sync::Arc;
use std::time::Instant;

use nana_ui_core::{CompiledTheme, builtin_theme_arc};
use nana_ui_headless::program::WindowContextTag;
use nana_ui_headless::tasks::TaskPool;
#[cfg(feature = "hosted")]
use nana_ui_platform::InputClaim;
use nana_ui_platform::host::WindowCommand;
use nana_ui_platform::{
    CanonicalInputEvent, MaterialEffect, MaterialOutcome, SharedStore, SystemAppearance,
    WindowEvent, WindowGeometry, WindowId,
};
use nana_ui_runtime::{
    AccessibilityActionRequest, AccessibilityUpdate, AnimationFrame, FrameworkError, InputProbe,
    Task,
};

use crate::{
    DocumentAccessError, GpuContext, HostTextureRegistry, RuntimeDocument,
    SceneGpuRendererRegistry, ThemeAppearance,
};

pub use nana_ui_headless::program::{
    FrameDemand, HeadlessProgramContext, HostFailure, RoutedInput, RuntimeProgramUpdate,
    RuntimeRedraw, RuntimeTaskError, WindowDescriptor,
};

#[cfg(feature = "hosted")]
#[derive(Clone, Default)]
struct DesktopContextData {
    notifications: Option<nana_window::NotificationHost>,
    #[cfg(target_os = "windows")]
    wgpu_instance: Option<wgpu::Instance>,
}

/// Host services that are safe to retain or invoke from application code.
pub struct RuntimeProgramContext<Message: Send + 'static> {
    base: HeadlessProgramContext<Message>,
    window: Option<crate::WindowHandle>,
    gpu: GpuContext,
    presentation: crate::ResolvedWindowPresentation,
    composition_work: crate::CompositionWork,
    presentation_work: crate::PresentationWork,
    shadow_work: nana_ui_platform::WindowShadowWork,
    gpu_adapters: Arc<crate::GpuAdapterSelection>,
    desktop: Option<Arc<dyn Any + Send + Sync>>,
}

impl<Message: Send + 'static> Clone for RuntimeProgramContext<Message> {
    fn clone(&self) -> Self {
        Self {
            base: self.base.clone(),
            window: self.window.clone(),
            gpu: self.gpu.clone(),
            presentation: self.presentation,
            composition_work: self.composition_work,
            presentation_work: self.presentation_work,
            shadow_work: self.shadow_work,
            gpu_adapters: Arc::clone(&self.gpu_adapters),
            desktop: self.desktop.clone(),
        }
    }
}

impl<Message: Send + 'static> WindowContextTag for RuntimeProgramContext<Message> {
    fn window_tag(&self) -> Option<&str> {
        self.window_tag()
    }
}

impl<Message: Send + 'static> RuntimeProgramContext<Message> {
    #[expect(
        clippy::too_many_arguments,
        reason = "Host-owned resources form one callback context"
    )]
    pub(crate) fn new(
        window_id: WindowId,
        geometry: WindowGeometry,
        gpu: GpuContext,
        presentation: crate::ResolvedWindowPresentation,
        composition_work: crate::CompositionWork,
        dispatch: Arc<dyn Fn(Message) + Send + Sync>,
        tasks: TaskPool<Message>,
        system_appearance: Option<SystemAppearance>,
        startup: crate::StartupHandle,
    ) -> Self {
        let base = HeadlessProgramContext::new(
            window_id,
            geometry,
            presentation.summary(),
            dispatch,
            tasks,
            system_appearance,
            startup,
        );
        Self {
            base,
            window: None,
            gpu,
            presentation,
            composition_work,
            presentation_work: crate::PresentationWork::default(),
            shadow_work: nana_ui_platform::WindowShadowWork::default(),
            gpu_adapters: Arc::default(),
            desktop: None,
        }
    }

    pub(crate) fn from_headless(base: &HeadlessProgramContext<Message>, gpu: &GpuContext) -> Self {
        let window = base.has_window().then(|| {
            crate::WindowService::from_headless(base.windows().clone()).handle(base.window_id())
        });
        Self {
            base: base.clone(),
            window,
            gpu: gpu.clone(),
            presentation: crate::ResolvedWindowPresentation::closed(),
            composition_work: crate::CompositionWork::default(),
            presentation_work: crate::PresentationWork::default(),
            shadow_work: nana_ui_platform::WindowShadowWork::default(),
            gpu_adapters: Arc::default(),
            desktop: None,
        }
    }

    #[cfg(all(feature = "hosted", target_os = "windows"))]
    pub(crate) fn with_windows_surface_instance(mut self, instance: wgpu::Instance) -> Self {
        let mut data = self.desktop_data().cloned().unwrap_or_default();
        data.wgpu_instance = Some(instance);
        self.desktop = Some(Arc::new(data));
        self
    }

    #[cfg(feature = "hosted")]
    fn desktop_data(&self) -> Option<&DesktopContextData> {
        self.desktop
            .as_ref()
            .and_then(|any| any.downcast_ref::<DesktopContextData>())
    }

    pub(crate) fn with_reduced_motion(mut self, reduced: bool) -> Self {
        self.base = self.base.with_reduced_motion(reduced);
        self
    }

    pub(crate) fn with_high_contrast(mut self, high_contrast: bool) -> Self {
        self.base = self.base.with_high_contrast(high_contrast);
        self
    }

    pub(crate) fn with_reduced_transparency(mut self, reduced: bool) -> Self {
        self.base = self.base.with_reduced_transparency(reduced);
        self
    }

    pub(crate) fn with_text_scale(mut self, scale: Option<f32>) -> Self {
        self.base = self.base.with_text_scale(scale);
        self
    }

    pub(crate) fn with_content_zoom(mut self, zoom: f32) -> Self {
        self.base = self.base.with_content_zoom(zoom);
        self
    }

    pub(crate) fn with_store(mut self, store: SharedStore) -> Self {
        self.base = self.base.with_store(store);
        self
    }

    pub(crate) fn with_gpu_adapters(mut self, adapters: Arc<crate::GpuAdapterSelection>) -> Self {
        self.gpu_adapters = adapters;
        self
    }

    pub(crate) fn with_windows(mut self, windows: &crate::WindowService) -> Self {
        self.base = self.base.with_windows(windows);
        self.window = Some(windows.handle(self.base.window_id()));
        self
    }

    #[cfg(feature = "hosted")]
    pub(crate) fn with_notifications(
        mut self,
        notifications: &nana_window::NotificationHost,
    ) -> Self {
        let mut data = self.desktop_data().cloned().unwrap_or_default();
        data.notifications = Some(notifications.clone());
        self.desktop = Some(Arc::new(data));
        self
    }

    /// Host-owned desktop notification service, when running under the Scene
    /// host (`NotificationHost`). `None` in headless test harnesses.
    #[cfg(feature = "hosted")]
    pub fn notifications(&self) -> Option<&nana_window::NotificationHost> {
        self.desktop_data()
            .and_then(|data| data.notifications.as_ref())
    }

    pub(crate) fn with_window_tag(mut self, tag: Option<Arc<str>>) -> Self {
        self.base = self.base.with_window_tag(tag);
        self
    }

    pub(crate) fn with_presentation_work(mut self, work: crate::PresentationWork) -> Self {
        self.presentation_work = work;
        self
    }

    pub(crate) fn with_shadow_work(mut self, work: nana_ui_platform::WindowShadowWork) -> Self {
        self.shadow_work = work;
        self
    }

    pub fn windows(&self) -> &crate::WindowService {
        self.window_handle().service()
    }

    pub fn window(&self) -> crate::WindowHandle {
        self.window_handle().clone()
    }

    fn window_handle(&self) -> &crate::WindowHandle {
        self.window
            .as_ref()
            .expect("window service is available in a native host")
    }

    pub const fn window_id(&self) -> WindowId {
        self.base.window_id()
    }

    /// Currently focused / key window of the host application, if any.
    pub fn focused_window(&self) -> Option<WindowId> {
        self.base.focused_window()
    }

    /// Whether this window is currently the focused / key window.
    pub fn is_window_focused(&self) -> bool {
        self.base.is_window_focused()
    }

    pub fn window_tag(&self) -> Option<&str> {
        self.base.window_tag()
    }

    pub const fn reduced_motion(&self) -> bool {
        self.base.reduced_motion()
    }

    pub const fn high_contrast(&self) -> bool {
        self.base.high_contrast()
    }

    pub const fn reduced_transparency(&self) -> bool {
        self.base.reduced_transparency()
    }

    pub const fn text_scale(&self) -> Option<f32> {
        self.base.text_scale()
    }

    pub const fn geometry(&self) -> WindowGeometry {
        self.base.geometry()
    }

    pub const fn content_zoom(&self) -> f32 {
        self.base.content_zoom()
    }

    pub fn content_geometry(&self) -> WindowGeometry {
        self.base.content_geometry()
    }

    pub fn gpu(&self) -> &GpuContext {
        &self.gpu
    }

    /// Creates a DirectComposition DXGI swapchain surface bound to `visual`
    /// using the host's shared WGPU instance and GPU context.
    #[cfg(all(feature = "hosted", target_os = "windows"))]
    pub fn create_windows_native_surface(
        &self,
        visual: &crate::WindowsNativeVisual,
    ) -> Result<crate::WindowsNativeSurface, String> {
        let Some(instance) = self.desktop_data().and_then(|d| d.wgpu_instance.as_ref()) else {
            return Err("native composition surface requires a hosted GPU instance".into());
        };
        crate::WindowsNativeSurface::create(instance, self.gpu.clone(), visual)
    }

    pub fn gpu_adapters(&self) -> &crate::GpuAdapterSelection {
        &self.gpu_adapters
    }

    pub const fn material(&self) -> MaterialOutcome {
        self.presentation.effective()
    }

    pub const fn composition_work(&self) -> crate::CompositionWork {
        self.composition_work
    }

    pub const fn presentation_work(&self) -> crate::PresentationWork {
        self.presentation_work
    }

    pub const fn shadow_work(&self) -> nana_ui_platform::WindowShadowWork {
        self.shadow_work
    }

    pub const fn presentation(&self) -> crate::ResolvedWindowPresentation {
        self.presentation
    }

    pub const fn system_appearance(&self) -> Option<SystemAppearance> {
        self.base.system_appearance()
    }

    pub fn startup(&self) -> &crate::StartupHandle {
        self.base.startup()
    }

    pub fn store(&self) -> &SharedStore {
        self.base.store()
    }

    pub const fn surface_alpha_mode(&self) -> crate::SurfaceAlphaMode {
        self.presentation.alpha_mode()
    }

    pub fn dispatch(&self, message: Message) {
        self.base.dispatch(message);
    }

    pub fn run_task(&self, task: Task<Message>) -> Result<(), RuntimeTaskError> {
        self.base.run_task(task)
    }
}

/// How every host path reports a failure: record it in diagnostics, then
/// hand it to the program.
pub trait ReportHostFailure {
    fn report_host_failure(&mut self, failure: HostFailure);
}

impl<P: RuntimeProgram> ReportHostFailure for P {
    fn report_host_failure(&mut self, failure: HostFailure) {
        failure.record_diagnostics();
        self.host_failure(failure);
    }
}

/// Canonical retained application contract for the Nana Scene host.
pub trait RuntimeProgram: Sized + 'static {
    type Message: Send + 'static;
    type Error: fmt::Display;

    fn gpu_backend_policy() -> crate::GpuBackendPolicy {
        crate::GpuBackendPolicy::default()
    }

    fn startup_window_material_mode() -> MaterialEffect {
        MaterialEffect::Solid
    }

    #[cfg(all(feature = "hosted", target_os = "windows"))]
    fn native_content_frame(
        &mut self,
        _id: WindowId,
        _composition: &crate::WindowsCompositionTree,
        regions: &[crate::NativeContentRegion],
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<(), String> {
        if regions.is_empty() {
            Ok(())
        } else {
            Err("native content backend is unavailable".into())
        }
    }

    #[cfg(feature = "hosted")]
    fn native_browser_requests(&self, _id: WindowId) -> Vec<crate::NativeBrowserRequest> {
        Vec::new()
    }

    #[cfg(feature = "hosted")]
    fn native_browser_event(
        &mut self,
        _id: WindowId,
        _event: crate::NativeBrowserEvent,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }

    #[cfg(feature = "hosted")]
    fn web_surface_requests(&self) -> Vec<crate::WebSurfaceRequest> {
        Vec::new()
    }

    #[cfg(feature = "hosted")]
    fn web_surface_event(
        &mut self,
        _event: crate::WebSurfaceNotice,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }

    #[cfg(feature = "hosted")]
    fn notification_event(
        &mut self,
        _event: nana_ui_platform::NotificationEvent,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }

    fn initialize(
        context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<(Self, Vec<Self::Message>), Self::Error>;

    fn startup_takeover(&self) -> crate::StartupTakeover {
        crate::StartupTakeover::Immediate
    }

    fn startup_changed(
        &mut self,
        _status: &crate::StartupStatus,
        _context: &RuntimeProgramContext<Self::Message>,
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
        context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate;

    fn theme(&self) -> Arc<CompiledTheme> {
        builtin_theme_arc(ThemeAppearance::Dark)
    }

    fn theme_for(&self, _id: WindowId) -> Option<Arc<CompiledTheme>> {
        None
    }

    fn window_material_mode_for(&self, _id: WindowId) -> MaterialEffect {
        MaterialEffect::Solid
    }

    fn window_background_for(&self, _id: WindowId) -> Option<nana_ui_core::SemanticColor> {
        None
    }

    fn appearance_backdrop_opacity_for(&self, _id: WindowId) -> f32 {
        nana_ui_core::AppearanceSettings::DEFAULT_BACKDROP_OPACITY
    }

    fn host_textures(&self, _id: WindowId) -> Option<HostTextureRegistry> {
        None
    }

    fn scene_gpu_renderers(&self, _id: WindowId) -> Option<SceneGpuRendererRegistry> {
        None
    }

    fn scene_resource_producers(
        &self,
        _id: WindowId,
    ) -> Option<crate::SceneResourceProducerRegistry> {
        None
    }

    fn resource_fetch_host(&self, _id: WindowId) -> Option<nana_ui_platform::SharedFetchHost> {
        None
    }

    fn prepare_window_frame(
        &mut self,
        _id: WindowId,
        _context: &RuntimeProgramContext<Self::Message>,
    ) {
    }

    fn window_frame_presented(
        &mut self,
        _id: WindowId,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }

    fn output_trace_enabled(&self, _id: WindowId) -> bool {
        false
    }

    fn window_output_trace(
        &mut self,
        _id: WindowId,
        _trace: crate::output::OutputTraceSnapshot,
        _context: &RuntimeProgramContext<Self::Message>,
    ) {
    }

    #[cfg(feature = "hosted")]
    fn window_output(&self, _id: WindowId) -> Option<crate::WindowOutputConfig> {
        None
    }

    #[cfg(feature = "hosted")]
    fn window_output_frame(
        &mut self,
        _id: WindowId,
        _frame: &crate::WindowOutputFrame,
        _context: &RuntimeProgramContext<Self::Message>,
    ) {
    }

    #[cfg(feature = "hosted")]
    fn window_output_status(
        &mut self,
        _id: WindowId,
        _status: crate::WindowOutputStatus,
        _context: &RuntimeProgramContext<Self::Message>,
    ) {
    }

    fn bind_window(
        &mut self,
        _id: WindowId,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }

    fn rebuild_gpu(&mut self, _context: &RuntimeProgramContext<Self::Message>) {}

    fn host_failure(&mut self, _failure: HostFailure) {}

    fn claim_input(
        &mut self,
        _id: WindowId,
        _probe: InputProbe<'_>,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> nana_ui_platform::InputClaim {
        nana_ui_platform::InputClaim::Pass
    }

    fn input_event(
        &mut self,
        _id: WindowId,
        _input: RoutedInput<'_>,
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        Ok(RuntimeProgramUpdate::default())
    }

    fn initialize_window(
        &mut self,
        id: WindowId,
        _context: &RuntimeProgramContext<Self::Message>,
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
        _context: &RuntimeProgramContext<Self::Message>,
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
        _context: &RuntimeProgramContext<Self::Message>,
    ) -> RuntimeProgramUpdate {
        RuntimeProgramUpdate::default()
    }

    fn sync_animation_clock(&mut self, _epoch: Instant) {}

    fn animation_frame(
        &mut self,
        _id: WindowId,
        _frame: AnimationFrame,
        _context: &RuntimeProgramContext<Self::Message>,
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
        _context: &RuntimeProgramContext<Self::Message>,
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
}

/// Host boundary: report failed access after the document scope has ended.
pub(crate) trait HostDocumentAccess: RuntimeProgram {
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

impl<T: RuntimeProgram> HostDocumentAccess for T {}

/// Run `Program` on the Nana Scene host with default [`StartupOptions`].
#[cfg(feature = "hosted")]
pub fn run_runtime<Program: RuntimeProgram>(
    settings: WindowDescriptor,
) -> Result<(), crate::HostedRunError> {
    crate::run_runtime_with::<Program>(settings, crate::StartupOptions::default())
}

#[cfg(feature = "hosted")]
pub(crate) fn capture_input<P: RuntimeProgram>(
    program: &mut P,
    id: WindowId,
    event: &CanonicalInputEvent,
    context: &RuntimeProgramContext<P::Message>,
) -> InputClaim {
    let Some(probe) = program
        .read_document(id, |document| document.context().probe_input(event))
        .flatten()
    else {
        return InputClaim::Pass;
    };
    program.claim_input(id, probe, context)
}

/// Per-target demand; ordinary controls need no periodic clock.
#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
#[derive(Default)]
pub(crate) struct FrameSchedule {
    demand: FrameDemand,
    deadline: Option<Instant>,
    requested: Option<Instant>,
    owed: Option<Instant>,
    last_presented_at: Option<Instant>,
    redraw_pending_at: Option<Instant>,
}

#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
impl FrameSchedule {
    pub(crate) fn due(&self, demand: FrameDemand, now: Instant) -> bool {
        earliest(self.armed_deadline(demand, now), self.owed)
            .is_some_and(|deadline| deadline <= now)
    }

    pub(crate) fn update(&mut self, demand: FrameDemand, now: Instant) -> (bool, Option<Instant>) {
        self.arm(demand, now);
        let due = self.deadline.is_some_and(|deadline| deadline <= now);
        if due {
            self.deadline = match demand {
                FrameDemand::Continuous(fps) => {
                    let hit = self.deadline.expect("due continuous deadline");
                    next_continuous_deadline(hit, now, continuous_period(fps))
                }
                _ => None,
            };
        }
        (due, self.deadline)
    }

    pub(crate) fn arm(&mut self, demand: FrameDemand, now: Instant) -> Option<Instant> {
        if self.demand != demand {
            self.demand = demand;
            self.deadline = Self::fresh_deadline(demand, now);
        }
        earliest(self.deadline, self.owed)
    }

    pub(crate) fn defer(&mut self, demand: FrameDemand, now: Instant) -> Option<Instant> {
        self.requested = None;
        self.owed = None;
        self.demand = demand;
        self.deadline = match demand {
            FrameDemand::OnDemand => None,
            FrameDemand::At(at) => {
                let retry = now + PRESENT_RETRY;
                Some(if at > retry { at } else { retry })
            }
            FrameDemand::Continuous(fps) => {
                next_continuous_deadline(now, now, continuous_period(fps))
            }
        };
        self.deadline
    }

    pub(crate) fn retry(&mut self, demand: FrameDemand, now: Instant) -> Option<Instant> {
        let deferred = self.defer(demand, now);
        self.owed = Some(now + PRESENT_RETRY);
        earliest(deferred, self.owed)
    }

    pub(crate) fn advance_served(&mut self, demand: FrameDemand, now: Instant) -> Option<Instant> {
        self.requested = None;
        self.owed = None;
        match demand {
            FrameDemand::Continuous(_) => self.update(demand, now).1,
            _ => self.arm(demand, now),
        }
    }

    pub(crate) fn note_requested(&mut self, demand: FrameDemand, now: Instant) -> Instant {
        let requested = *self.requested.get_or_insert(now);
        requested + unserved_frame_grace(demand)
    }

    pub(crate) fn renew_request(&mut self, now: Instant) {
        self.requested = Some(now);
    }

    pub(crate) fn clear_requested(&mut self) {
        self.requested = None;
    }

    pub(crate) fn requested_watchdog(&self, demand: FrameDemand) -> Option<Instant> {
        self.requested
            .map(|requested| requested + unserved_frame_grace(demand))
    }

    pub(crate) fn note_presented(&mut self, now: Instant) {
        self.last_presented_at = Some(now);
        self.redraw_pending_at = None;
        self.requested = None;
    }

    pub(crate) fn clear_pending_redraw(&mut self) {
        self.redraw_pending_at = None;
    }

    pub(crate) fn pace_deadline(
        &self,
        min_interval: Option<std::time::Duration>,
        now: Instant,
    ) -> Option<Instant> {
        let (Some(last), Some(interval)) = (self.last_presented_at, min_interval) else {
            return None;
        };
        let earliest = last + interval;
        (now < earliest).then_some(earliest)
    }

    pub(crate) fn request_redraw(
        &mut self,
        min_interval: Option<std::time::Duration>,
        now: Instant,
    ) -> Option<Instant> {
        if let Some(deadline) = self.pace_deadline(min_interval, now) {
            self.redraw_pending_at = Some(deadline);
            return Some(deadline);
        }
        self.redraw_pending_at = None;
        None
    }

    pub(crate) fn take_due_deferred_redraw(
        &mut self,
        min_interval: Option<std::time::Duration>,
        now: Instant,
    ) -> bool {
        let Some(pending) = self.redraw_pending_at else {
            return false;
        };
        let deadline = self.pace_deadline(min_interval, now).unwrap_or(pending);
        if now >= deadline {
            self.redraw_pending_at = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn pending_redraw_wakeup(
        &self,
        min_interval: Option<std::time::Duration>,
        now: Instant,
    ) -> Option<Instant> {
        self.redraw_pending_at
            .map(|pending| self.pace_deadline(min_interval, now).unwrap_or(pending))
    }

    #[cfg(test)]
    pub(crate) fn requested_at(&self) -> Option<Instant> {
        self.requested
    }

    fn armed_deadline(&self, demand: FrameDemand, now: Instant) -> Option<Instant> {
        if self.demand == demand {
            self.deadline
        } else {
            Self::fresh_deadline(demand, now)
        }
    }

    fn fresh_deadline(demand: FrameDemand, now: Instant) -> Option<Instant> {
        match demand {
            FrameDemand::OnDemand => None,
            FrameDemand::At(at) => Some(at),
            FrameDemand::Continuous(_) => Some(now),
        }
    }
}

#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
fn earliest(left: Option<Instant>, right: Option<Instant>) -> Option<Instant> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (one, None) | (None, one) => one,
    }
}

const PRESENT_RETRY: std::time::Duration = std::time::Duration::from_millis(16);

#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
fn unserved_frame_grace(demand: FrameDemand) -> std::time::Duration {
    match demand {
        FrameDemand::Continuous(fps) => continuous_period(fps),
        FrameDemand::OnDemand | FrameDemand::At(_) => PRESENT_RETRY,
    }
}

#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
fn continuous_period(fps: std::num::NonZeroU32) -> std::time::Duration {
    std::time::Duration::from_secs_f64(1.0 / f64::from(fps.get()))
        .max(std::time::Duration::from_nanos(1))
}

#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
fn next_continuous_deadline(
    hit: Instant,
    now: Instant,
    period: std::time::Duration,
) -> Option<Instant> {
    let (next, missed) = continuous_deadline_after(hit, now, period)?;
    if missed > 0 {
        nana_diagnostics::metric!(nana_diagnostics::framework::host::FRAMES_DROPPED, missed);
    }
    Some(next)
}

#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
fn continuous_deadline_after(
    hit: Instant,
    now: Instant,
    period: std::time::Duration,
) -> Option<(Instant, u64)> {
    let mut next = hit.checked_add(period)?;
    let mut missed = 0;
    while next <= now {
        next = next.checked_add(period)?;
        missed += 1;
    }
    Some((next, missed))
}

#[cfg(test)]
mod tests {
    #[test]
    fn context_clone_accepts_move_only_messages() {
        fn requires_clone<T: Clone>() {}
        requires_clone::<super::RuntimeProgramContext<std::sync::mpsc::Receiver<()>>>();
    }
}

#[cfg(test)]
mod frame_schedule_tests {
    use super::*;
    use std::time::Duration;

    fn fps(n: u32) -> FrameDemand {
        FrameDemand::Continuous(std::num::NonZeroU32::new(n).unwrap())
    }

    #[test]
    fn missed_continuous_periods_are_counted() {
        let t0 = Instant::now();
        let period = Duration::from_millis(10);
        assert_eq!(
            continuous_deadline_after(t0, t0 + Duration::from_millis(3), period),
            Some((t0 + period, 0))
        );
        assert_eq!(
            continuous_deadline_after(t0, t0 + Duration::from_millis(35), period),
            Some((t0 + Duration::from_millis(40), 3))
        );
    }

    #[test]
    fn continuous_skips_missed_ticks_and_deadline_fires_once() {
        let now = Instant::now();
        let mut schedule = FrameSchedule::default();
        assert!(schedule.update(fps(120), now).0);
        assert!(!schedule.update(fps(120), now).0);
        let later = now + Duration::from_secs(1);
        let (due, next) = schedule.update(fps(120), later);
        assert!(due);
        assert!(next.unwrap() > later);
        assert!(!schedule.update(fps(120), later).0);
        assert!(schedule.update(FrameDemand::At(later), later).0);
        assert!(!schedule.update(FrameDemand::At(later), later).0);
        assert_eq!(schedule.update(FrameDemand::OnDemand, later), (false, None));
    }

    #[test]
    fn due_peek_does_not_consume() {
        let now = Instant::now();
        let mut schedule = FrameSchedule::default();
        assert!(schedule.due(fps(60), now));
        assert!(schedule.due(fps(60), now));
        assert!(schedule.update(fps(60), now).0);
        assert!(!schedule.due(fps(60), now));
    }

    #[test]
    fn at_demand_reschedules_when_the_instant_moves() {
        let t0 = Instant::now();
        let mut schedule = FrameSchedule::default();
        assert!(schedule.update(FrameDemand::At(t0), t0).0);
        assert_eq!(schedule.update(FrameDemand::At(t0), t0), (false, None));
        let t1 = t0 + Duration::from_millis(16);
        let (due, next) = schedule.update(FrameDemand::At(t1), t0);
        assert!(!due);
        assert_eq!(next, Some(t1));
    }

    #[test]
    fn advance_served_keeps_a_due_at_armed() {
        let t0 = Instant::now();
        let mut schedule = FrameSchedule::default();
        assert!(schedule.due(FrameDemand::At(t0), t0));
        assert_eq!(schedule.advance_served(FrameDemand::At(t0), t0), Some(t0));
        assert!(schedule.due(FrameDemand::At(t0), t0));
        let t1 = t0 + Duration::from_millis(16);
        assert_eq!(schedule.advance_served(FrameDemand::At(t1), t0), Some(t1));
        assert!(!schedule.due(FrameDemand::At(t1), t0));
    }

    #[test]
    fn advance_served_paces_continuous() {
        let now = Instant::now();
        let mut schedule = FrameSchedule::default();
        assert!(schedule.due(fps(60), now));
        let next = schedule.advance_served(fps(60), now);
        assert!(next.unwrap() > now);
        assert!(!schedule.due(fps(60), now));
        schedule.arm(fps(60), now);
        assert!(!schedule.due(fps(60), now));
    }

    #[test]
    fn a_frame_without_a_slot_retries_even_on_demand() {
        let t0 = Instant::now();
        let mut schedule = FrameSchedule::default();
        let next = schedule
            .retry(FrameDemand::OnDemand, t0)
            .expect("an on-demand window retries");
        assert!(next > t0);
        assert!(!schedule.due(FrameDemand::OnDemand, t0));
        assert!(schedule.due(FrameDemand::OnDemand, next));
    }

    #[test]
    fn a_retried_frame_survives_a_change_of_demand() {
        let t0 = Instant::now();
        let mut schedule = FrameSchedule::default();
        schedule.retry(fps(120), t0).expect("retry");
        let next = t0 + PRESENT_RETRY;
        assert_eq!(schedule.arm(FrameDemand::OnDemand, t0), Some(next));
        assert!(!schedule.due(FrameDemand::OnDemand, t0));
        assert!(schedule.due(FrameDemand::OnDemand, next));
    }

    #[test]
    fn a_served_retry_leaves_an_on_demand_window_idle() {
        let t0 = Instant::now();
        let mut schedule = FrameSchedule::default();
        let next = schedule.retry(FrameDemand::OnDemand, t0).expect("retry");
        assert!(schedule.due(FrameDemand::OnDemand, next));
        assert_eq!(schedule.advance_served(FrameDemand::OnDemand, next), None);
        assert!(!schedule.due(FrameDemand::OnDemand, next));
        assert!(!schedule.due(
            FrameDemand::OnDemand,
            next + std::time::Duration::from_secs(1)
        ));
    }

    #[test]
    fn a_requested_frame_waits_one_period_for_its_paint() {
        let start = Instant::now();
        let demand = fps(30);
        let mut schedule = FrameSchedule::default();
        assert!(schedule.due(demand, start));
        schedule.arm(demand, start);
        let watchdog = schedule.note_requested(demand, start);
        assert_eq!(
            watchdog,
            start + continuous_period(std::num::NonZeroU32::new(30).unwrap())
        );
        let later = start + std::time::Duration::from_millis(5);
        assert_eq!(schedule.note_requested(demand, later), watchdog);
        schedule.advance_served(demand, later);
        let next = schedule.note_requested(demand, later);
        assert!(next > watchdog);
        schedule.defer(demand, later);
        schedule.renew_request(watchdog);
        assert_eq!(
            schedule.note_requested(demand, watchdog),
            watchdog + continuous_period(std::num::NonZeroU32::new(30).unwrap())
        );
        assert_eq!(
            FrameSchedule::default().note_requested(FrameDemand::OnDemand, start),
            start + PRESENT_RETRY
        );
    }

    #[test]
    fn defer_retries_after_backoff() {
        let t0 = Instant::now();
        let mut schedule = FrameSchedule::default();
        assert!(schedule.update(FrameDemand::At(t0), t0).0);
        let next = schedule.defer(FrameDemand::At(t0), t0).expect("retry");
        assert!(next > t0);
        assert!(!schedule.due(FrameDemand::At(t0), t0));
        assert!(schedule.due(FrameDemand::At(t0), next));
        let next = schedule.defer(fps(60), t0).expect("period");
        assert!(next > t0);
        assert!(!schedule.due(fps(60), t0));
    }

    #[test]
    fn continuous_keeps_phase_when_a_frame_runs_late() {
        let start = Instant::now();
        let mut schedule = FrameSchedule::default();
        assert!(schedule.update(fps(120), start).0);
        let first_deadline = schedule.update(fps(120), start).1.expect("period deadline");
        let period = first_deadline.saturating_duration_since(start);
        let late = first_deadline + Duration::from_micros(250);
        let (due, next) = schedule.update(fps(120), late);
        assert!(due);
        let next = next.expect("phase-locked deadline");
        assert_eq!(next, first_deadline + period);
        assert!(next > late);
        assert!(next < late + period);
    }

    #[test]
    fn request_redraw_returns_future_deadline_when_min_interval_increases() {
        let t0 = Instant::now();
        let mut schedule = FrameSchedule::default();
        schedule.note_presented(t0);

        let fast_interval = Some(Duration::from_millis(7));
        let slow_interval = Some(Duration::from_millis(16));

        let at_2ms = t0 + Duration::from_millis(2);
        assert_eq!(
            schedule.request_redraw(fast_interval, at_2ms),
            Some(t0 + Duration::from_millis(7))
        );

        let at_10ms = t0 + Duration::from_millis(10);
        assert_eq!(
            schedule.request_redraw(slow_interval, at_10ms),
            Some(t0 + Duration::from_millis(16)),
            "increased min_present_interval must return a deadline > now rather than stale min <= now"
        );
    }
}
