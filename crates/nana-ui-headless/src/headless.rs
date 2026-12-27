//! A host with no native window: drives a [`HeadlessProgram`] through the
//! same hooks, in the same order, as a native Scene host.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use nana_ui_core::{FileDialogError, FileDialogResult, ThemeWorkCounters};
use nana_ui_platform::host::WindowCommand;
use nana_ui_platform::{
    CommittedText, EndpointGeneration, InputPayload, InputSourceId, SharedStore, WindowEvent,
    WindowGeometry, WindowId, WindowRole, memory_store,
};
use nana_ui_runtime::{AccessibilityActionRequest, FrameworkError, HeadlessInput, WorkCounters};

use crate::document_access::DocumentAccessError;
use crate::driver::ProgramDriver;
use crate::program::{
    HeadlessProgram, HeadlessProgramContext, HostDocumentAccess, ReportHostFailure,
    RuntimeProgramUpdate, RuntimeRedraw, WindowPresentationSummary, event_window,
};
use crate::runtime_animation::RuntimeAnimationClock;
use crate::runtime_document::RuntimeDocument;
use crate::startup::StartupHandle;
use crate::tasks::TaskPool;
use crate::window_service::{Control, Request, WindowDescriptor, WindowError, WindowService};

/// How the next file dialog a program opens is answered. Each answer is used
/// once; the dialog after it is cancelled unless another one is set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum HeadlessFileDialog {
    #[default]
    Cancel,
    Fail(FileDialogError),
    Select(Vec<PathBuf>),
    /// Paths chosen with the request's filter at this index selected.
    SelectWithFilter(Vec<PathBuf>, usize),
}

/// How the next screen color pick requested by a [`nana_ui_runtime::ColorField`]
/// is answered in a headless session. `Pick` is consumed once and then resets
/// to `Cancel`; `Unsupported` persists and hides the eyedropper button on open
/// windows.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum HeadlessColorSampler {
    #[default]
    Cancel,
    Unsupported,
    Pick([f32; 3]),
}

impl HeadlessColorSampler {
    /// Whether the simulated host advertises screen color sampling support.
    #[must_use]
    pub const fn is_supported(self) -> bool {
        !matches!(self, Self::Unsupported)
    }
}

/// A virtual window.
#[derive(Debug, Clone)]
pub struct HeadlessWindow {
    pub geometry: WindowGeometry,
    pub tag: Option<Arc<str>>,
    pub visible: bool,
    pub parent: Option<WindowId>,
    /// `WindowCommand::SetContentZoom`'s value; [`HeadlessRuntime::present`]
    /// lays out in [`WindowGeometry::content`] of `geometry` under it.
    pub content_zoom: f32,
}

/// Options fixed for the life of the host.
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessOptions {
    pub reduced_motion: bool,
    pub high_contrast: bool,
    pub reduced_transparency: bool,
    /// What `HeadlessProgramContext::text_scale` reports.
    pub text_scale: Option<f32>,
}

/// What updates asked for since [`HeadlessRuntime::take_report`].
#[derive(Debug, Clone, Default)]
pub struct HeadlessReport {
    /// Every redraw an update asked for, joined.
    pub redraw: RuntimeRedraw,
    /// How many of the program's answers to messages, wakes, input and
    /// window events asked for a redraw.
    pub redraw_requests: usize,
    pub exit: bool,
}

/// One turn's UI work.
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessTurn {
    /// The work of every flush that did something.
    pub work: WorkCounters,
    /// Theme/style work accumulated across flushed frames in this turn (#106).
    pub theme_work: ThemeWorkCounters,
    /// Whether the turn processed input, window requests, program messages,
    /// non-idle flushes, due wakeups, or animation frames.
    pub did_work: bool,
}

/// Result of [`HeadlessRuntime::turn_until_quiescent`].
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessQuiesce {
    /// Number of [`HeadlessRuntime::turn`] calls executed.
    pub turns: usize,
    /// Simulated elapsed time advanced while settling animations.
    pub elapsed: Duration,
    /// `true` when the runtime reached a quiescent state before hitting `max_steps`.
    pub settled: bool,
}

struct WindowState {
    window: HeadlessWindow,
    role: WindowRole,
    input: Option<HeadlessInput>,
    pointer: Option<(f32, f32)>,
}

type QuietMessages<M> = Box<dyn Fn(&M) -> bool>;

/// A [`HeadlessProgram`] run without a native window or GPU device.
pub struct HeadlessRuntime<P: HeadlessProgram> {
    program: P,
    driver: ProgramDriver<P::Message>,
    options: HeadlessOptions,
    windows: BTreeMap<WindowId, WindowState>,
    startup: StartupHandle,
    store: SharedStore,
    manual_now: Option<Instant>,
    next_window_id: u64,
    commands: Vec<WindowCommand>,
    file_dialog: HeadlessFileDialog,
    color_sampler: HeadlessColorSampler,
    report: HeadlessReport,
    quiet: Option<QuietMessages<P::Message>>,
}

impl<P: HeadlessProgram> HeadlessRuntime<P> {
    /// Initialize the program with a primary window of `geometry`,
    /// then deliver `Ready` and the startup messages.
    pub fn new(
        primary: WindowDescriptor,
        geometry: WindowGeometry,
        options: HeadlessOptions,
    ) -> Result<Self, String> {
        Self::new_with(primary, geometry, options, |context| {
            P::initialize(context).map_err(|error| error.to_string())
        })
    }

    /// Initialize the program using a custom initializer closure.
    #[doc(hidden)]
    pub fn new_with(
        primary: WindowDescriptor,
        geometry: WindowGeometry,
        options: HeadlessOptions,
        initialize: impl FnOnce(
            &HeadlessProgramContext<P::Message>,
        ) -> Result<(P, Vec<P::Message>), String>,
    ) -> Result<Self, String> {
        let fallback_theme = nana_ui_core::builtin_theme_arc(nana_ui_core::ThemeAppearance::Dark);
        let mut driver = ProgramDriver::detached(fallback_theme);
        driver.service.register(WindowId::PRIMARY);
        let mut windows = BTreeMap::new();
        windows.insert(
            WindowId::PRIMARY,
            WindowState {
                window: HeadlessWindow {
                    geometry,
                    tag: primary.tag.clone(),
                    visible: true,
                    parent: None,
                    content_zoom: 1.0,
                },
                role: primary.role,
                input: None,
                pointer: None,
            },
        );
        let startup = StartupHandle::detached();
        let store = memory_store();
        let context = build_context(
            WindowId::PRIMARY,
            &windows[&WindowId::PRIMARY].window,
            &driver.dispatch,
            &driver.tasks,
            &startup,
            &store,
            &driver.service,
            options,
        );
        let (mut program, startup_messages) = initialize(&context)?;
        let installed_theme = program.theme();
        let primary_theme = program
            .theme_for(WindowId::PRIMARY)
            .unwrap_or_else(|| Arc::clone(&installed_theme));
        if !Arc::ptr_eq(&primary_theme, &installed_theme) {
            let _ = program.with_document_mut(WindowId::PRIMARY, |document| {
                document
                    .context_mut()
                    .set_theme_tokens(Arc::clone(&primary_theme))
            });
        }
        driver.installed_theme = installed_theme;
        driver
            .window_themes
            .insert(WindowId::PRIMARY, primary_theme);
        driver.bind_after_present.insert(WindowId::PRIMARY);
        let mut host = Self {
            program,
            driver,
            options,
            windows,
            startup,
            store,
            manual_now: None,
            next_window_id: 1 << 63,
            commands: Vec::new(),
            file_dialog: HeadlessFileDialog::Cancel,
            color_sampler: HeadlessColorSampler::Cancel,
            report: HeadlessReport::default(),
            quiet: None,
        };
        host.program.sync_animation_clock(host.driver.clock.epoch());
        host.sync_accessibility_preferences(WindowId::PRIMARY);
        host.window_event(WindowEvent::Ready {
            id: WindowId::PRIMARY,
            geometry,
        });
        for message in startup_messages {
            host.process_message(WindowId::PRIMARY, message);
        }
        Ok(host)
    }

    pub fn program(&self) -> &P {
        &self.program
    }

    pub fn program_mut(&mut self) -> &mut P {
        &mut self.program
    }

    #[doc(hidden)]
    pub fn window_service(&self) -> &WindowService {
        &self.driver.service
    }

    #[doc(hidden)]
    pub fn startup_handle(&self) -> &StartupHandle {
        &self.startup
    }

    #[doc(hidden)]
    pub fn store(&self) -> &SharedStore {
        &self.store
    }

    #[doc(hidden)]
    pub fn options(&self) -> HeadlessOptions {
        self.options
    }

    /// The clock animations and input are stamped on.
    pub fn clock(&self) -> RuntimeAnimationClock {
        self.driver.clock
    }

    fn now(&self) -> Instant {
        self.manual_now.unwrap_or_else(Instant::now)
    }

    /// Pin this runtime's internal clock to simulated time so subsequent turns
    /// no longer advance with wall time unless [`Self::advance_clock`] is called.
    pub fn use_manual_clock(&mut self) -> Instant {
        let current = self
            .manual_now
            .unwrap_or_else(|| Instant::now().max(self.driver.clock.epoch()));
        self.manual_now = Some(current);
        current
    }

    /// Return this runtime to the system wall clock.
    pub fn use_system_clock(&mut self) {
        self.manual_now = None;
    }

    /// Whether the runtime is driven by a manual simulated clock.
    pub fn is_manual_clock(&self) -> bool {
        self.manual_now.is_some()
    }

    /// Current timestamp seen by [`Self::turn`], [`Self::wake`], [`Self::present`], and [`Self::input`].
    pub fn now_instant(&self) -> Instant {
        self.now()
    }

    /// Advance the simulated clock by `delta`, switching to manual clock mode if needed.
    pub fn advance_clock(&mut self, delta: Duration) -> Instant {
        let current = self.use_manual_clock();
        let next = current + delta;
        self.manual_now = Some(next);
        next
    }

    /// Advance the simulated clock by `delta` and execute one host turn.
    pub fn step(&mut self, delta: Duration) -> HeadlessTurn {
        self.advance_clock(delta);
        self.turn()
    }

    /// Earliest scheduled wake deadline from the program or any window document's animations.
    pub fn next_wakeup(&self) -> Option<Instant> {
        let mut earliest = self.program.next_wakeup();
        if let Some(doc_due) = self.next_document_wakeup() {
            earliest = Some(earliest.map_or(doc_due, |current| current.min(doc_due)));
        }
        earliest
    }

    fn next_document_wakeup(&self) -> Option<Instant> {
        let clock = self.driver.clock;
        let mut earliest: Option<Instant> = None;
        for id in self.windows.keys() {
            if let Some(due) = self
                .program
                .with_document(*id, |document| clock.next_wakeup(document.context()))
                .ok()
                .flatten()
                .flatten()
            {
                earliest = Some(earliest.map_or(due, |current| current.min(due)));
            }
        }
        earliest
    }

    fn has_active_presentation(&self) -> bool {
        let clock = self.driver.clock;
        self.windows.iter().any(|(id, state)| {
            state.window.visible
                && self
                    .program
                    .with_document(*id, |document| {
                        document.compositor_needs_tick()
                            || document.layout_pending()
                            || clock.next_wakeup(document.context()).is_some()
                    })
                    .ok()
                    .flatten()
                    .unwrap_or(false)
        })
    }

    /// Run turns until queued messages, layout flushes, and active document/compositor
    /// animations become quiescent, or until `max_steps` turns have executed.
    pub fn turn_until_quiescent(&mut self, step: Duration, max_steps: usize) -> HeadlessQuiesce {
        let start = self.now();
        let mut report = HeadlessQuiesce::default();
        for _ in 0..max_steps {
            let turn = self.turn();
            report.turns += 1;

            let queued = self.driver.has_pending_queued_work();
            let due_now = self
                .next_document_wakeup()
                .is_some_and(|due| due <= self.now());
            if turn.did_work || queued || due_now {
                continue;
            }

            if step > Duration::ZERO && self.has_active_presentation() {
                self.advance_clock(step);
                continue;
            }

            report.elapsed = self.now().saturating_duration_since(start);
            report.settled = true;
            return report;
        }
        report.elapsed = self.now().saturating_duration_since(start);
        report
    }

    /// The context the program sees for `id`, for calling a hook directly or
    /// dispatching a message from that window. A window that is not open has a
    /// default geometry and no tag, as natively.
    pub fn context_for(&self, id: WindowId) -> HeadlessProgramContext<P::Message> {
        let window = self
            .windows
            .get(&id)
            .map(|state| state.window.clone())
            .unwrap_or(HeadlessWindow {
                geometry: WindowGeometry::default(),
                tag: None,
                visible: false,
                parent: None,
                content_zoom: 1.0,
            });
        build_context(
            id,
            &window,
            &self.driver.dispatch,
            &self.driver.tasks,
            &self.startup,
            &self.store,
            &self.driver.service,
            self.options,
        )
    }

    pub fn window(&self, id: WindowId) -> Option<&HeadlessWindow> {
        self.windows.get(&id).map(|state| &state.window)
    }

    pub fn windows(&self) -> impl Iterator<Item = (WindowId, &HeadlessWindow)> {
        self.windows.iter().map(|(id, state)| (*id, &state.window))
    }

    /// The cursor window `id` would show.
    pub fn cursor(&self, id: WindowId) -> Option<nana_ui_platform::CursorIcon> {
        let input = self.windows.get(&id)?.input.as_ref()?;
        Some(input.services().cursor())
    }

    /// The open window whose descriptor carried `tag`.
    pub fn window_by_tag(&self, tag: &str) -> Option<WindowId> {
        self.windows
            .iter()
            .find(|(_, state)| state.window.tag.as_deref() == Some(tag))
            .map(|(id, _)| *id)
    }

    pub fn with_document<R>(
        &self,
        id: WindowId,
        f: impl FnOnce(&RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        self.program.with_document(id, f)
    }

    pub fn with_document_mut<R>(
        &mut self,
        id: WindowId,
        f: impl FnOnce(&mut RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        self.program.with_document_mut(id, f)
    }

    /// Answer the next file dialog the program opens with `answer`.
    pub fn set_file_dialog(&mut self, answer: HeadlessFileDialog) {
        self.file_dialog = answer;
    }

    /// Answer screen color picks on open [`nana_ui_runtime::ColorField`] widgets,
    /// syncing eyedropper availability across every open window document.
    pub fn set_color_sampler(&mut self, answer: HeadlessColorSampler) {
        self.color_sampler = answer;
        let supported = answer.is_supported();
        let ids: Vec<_> = self.windows.keys().copied().collect();
        for id in ids {
            if self.program.write_document(id, |document| {
                let changed = document.context().world().eyedropper_supported() != supported;
                if changed {
                    document.context_mut().set_eyedropper_supported(supported);
                }
                changed
            }) == Some(true)
            {
                self.driver.bind_after_present.insert(id);
            }
        }
    }

    /// Leave updates for these messages out of [`HeadlessReport::redraw_requests`].
    pub fn set_quiet_messages(&mut self, quiet: impl Fn(&P::Message) -> bool + 'static) {
        self.quiet = Some(Box::new(quiet));
    }

    /// Window commands the program issued, in order, since the last call.
    pub fn take_window_commands(&mut self) -> Vec<WindowCommand> {
        std::mem::take(&mut self.commands)
    }

    pub fn take_report(&mut self) -> HeadlessReport {
        std::mem::take(&mut self.report)
    }

    /// Deliver `message` as if a task or another thread had dispatched it
    /// from the primary window's context. It is applied on the next
    /// [`Self::turn`]. For another window, dispatch from
    /// [`Self::context_for`] it.
    pub fn dispatch(&self, message: P::Message) {
        (self.driver.dispatch)(WindowId::PRIMARY, message);
    }

    /// Apply `message` now, as the host applies one dispatched from the
    /// primary window's context.
    pub fn update(&mut self, message: P::Message) {
        self.process_message(WindowId::PRIMARY, message);
    }

    fn update_did_work(update: &RuntimeProgramUpdate) -> bool {
        update.exit
            || !matches!(update.redraw, RuntimeRedraw::None)
            || !update.window_commands.is_empty()
    }

    /// Wake the program now.
    pub fn wake(&mut self) {
        let update = self.wake_program(self.now());
        let update = update.merge(self.drain_all_program_messages().0);
        self.apply_update(update);
    }

    /// One turn of the host: window requests, queued messages, due wakeups
    /// and animation frames, then a frame of every visible window.
    pub fn turn(&mut self) -> HeadlessTurn {
        let mut turn = HeadlessTurn::default();
        let did_requests = self.drain_window_requests();
        let did_messages = self.drain_messages();
        let now = self.now();
        let (mut update, mut did_program_messages) = self.drain_all_program_messages();
        let mut did_wake = false;
        if self.program.next_wakeup().is_some_and(|due| due <= now) {
            let wake_update = self.wake_program(now);
            did_wake = Self::update_did_work(&wake_update);
            update = update.merge(wake_update);
        }
        let ids: Vec<_> = self.windows.keys().copied().collect();
        let contexts: BTreeMap<WindowId, HeadlessProgramContext<P::Message>> =
            ids.iter().map(|id| (*id, self.context_for(*id))).collect();
        let (anim_update, did_anim) = self.driver.animation_frames(
            &mut self.program,
            &ids,
            now,
            |id| contexts[&id].clone(),
            Self::update_did_work,
        );
        update = update.merge(anim_update);
        let (more_update, more_program_messages) = self.drain_all_program_messages();
        did_program_messages |= more_program_messages;
        update = update.merge(more_update);
        let did_update = Self::update_did_work(&update);
        self.apply_update(update);
        let visible: Vec<_> = self
            .windows
            .iter()
            .filter(|(_, state)| state.window.visible)
            .map(|(id, _)| *id)
            .collect();
        let mut did_present = false;
        for id in visible {
            let (work, theme_work, presented_work) = self.present_tracked_with_theme(id);
            if let Some(work) = work {
                turn.work.accumulate(work);
            }
            if let Some(theme_work) = theme_work {
                turn.theme_work.accumulate(theme_work);
            }
            did_present |= presented_work;
        }
        turn.did_work = did_requests
            || did_messages
            || did_program_messages
            || did_wake
            || did_anim
            || did_update
            || did_present;
        turn
    }

    /// One frame of `id`, as a native redraw does it, without painting.
    pub fn present(&mut self, id: WindowId) -> Option<WorkCounters> {
        self.present_tracked_with_theme(id).0
    }

    fn present_tracked_with_theme(
        &mut self,
        id: WindowId,
    ) -> (Option<WorkCounters>, Option<ThemeWorkCounters>, bool) {
        if !self.windows.contains_key(&id) {
            return (None, None, false);
        }
        let (queued, had_queued) = self.drain_program_messages_tracked(id);
        let did_queued = had_queued || Self::update_did_work(&queued);
        self.apply_update(queued);
        let context = self.context_for(id);
        self.program.prepare_window_frame(id, &context);
        let now = self.now();
        let (work, theme_work) = match self.driver.flush_document_turn(
            &mut self.program,
            id,
            context.content_geometry(),
            now,
        ) {
            Ok(Some((work, theme_work))) => (Some(work), Some(theme_work)),
            Ok(None) => (None, None),
            Err(failure) => {
                self.program.report_host_failure(failure);
                return (None, None, did_queued);
            }
        };
        self.refresh_input_effects(id);
        let mut update = self.program.window_frame_presented(id, &context);
        let bound = self.driver.bind_after_present.remove(&id);
        if bound {
            update = update.merge(self.program.bind_window(id, &context));
        }
        let did_post_update = Self::update_did_work(&update);
        self.apply_update(update);
        (
            work,
            theme_work,
            did_queued || work.is_some() || bound || did_post_update,
        )
    }

    /// Where the pointer is over `id` without telling the window.
    pub fn set_pointer(&mut self, id: WindowId, position: Option<(f32, f32)>) {
        if let Some(state) = self.windows.get_mut(&id) {
            state.pointer = position;
        }
    }

    fn pointer_position(&self, id: WindowId) -> Option<(f32, f32)> {
        self.windows.get(&id).and_then(|state| state.pointer)
    }

    /// Route `payload` into `id` as the window's input source does, then show
    /// it to the program. A key press is followed by the `text` it types.
    pub fn input(
        &mut self,
        id: WindowId,
        payload: InputPayload,
        text: Option<&str>,
    ) -> Result<(), FrameworkError> {
        match &payload {
            InputPayload::Pointer(pointer) => self.set_pointer(id, Some((pointer.x, pointer.y))),
            InputPayload::PointerLeave { .. } => self.set_pointer(id, None),
            _ => {}
        }
        let mut input = self.bound_input(id)?;
        let pressed = input.stamp(payload);
        let typed = text
            .filter(|text| !text.is_empty() && matches!(pressed.payload, InputPayload::Key(_)))
            .map(|text| {
                input.stamp(InputPayload::Text(CommittedText {
                    text: text.to_owned(),
                    key: Some(pressed.metadata.sequence),
                }))
            });
        let mut update = RuntimeProgramUpdate::default();
        let mut result = Ok(());
        let context = self.context_for(id);
        for event in [Some(pressed), typed].into_iter().flatten() {
            match self.driver.dispatch_routed_input(
                &mut self.program,
                id,
                &event,
                input.services_mut(),
                &context,
            ) {
                Ok((_, _, invalidated_work, program_update)) => {
                    update = update.merge(self.counted(program_update));
                    if invalidated_work {
                        update = update.merge(RuntimeProgramUpdate::redraw(id));
                    }
                }
                Err(error) => {
                    result = Err(error);
                }
            }
        }
        if let Some(state) = self.windows.get_mut(&id) {
            state.input = Some(input);
        }
        update = update.merge(self.drain_program_messages(id));
        self.apply_update(update);
        result
    }

    /// Perform an accessibility action, as assistive technology would, then
    /// show it to the program as input.
    pub fn accessibility_action(
        &mut self,
        id: WindowId,
        request: AccessibilityActionRequest,
    ) -> Result<(), FrameworkError> {
        let mut input = self.bound_input(id)?;
        let event = input.stamp(InputPayload::AccessibilityAction);
        if let Some(state) = self.windows.get_mut(&id) {
            state.input = Some(input);
        }
        let context = self.context_for(id);
        let update = self.driver.dispatch_accessibility_action(
            &mut self.program,
            id,
            request,
            &event,
            &context,
        )?;
        let update = self.counted(update);
        let update = update.merge(self.drain_program_messages(id));
        self.apply_update(update);
        Ok(())
    }

    /// Deliver a window event to the program.
    pub fn window_event(&mut self, event: WindowEvent) {
        let update = self.deliver(event);
        self.apply_update(update);
    }

    /// Change `id`'s size, as a native resize reports it.
    pub fn resize(&mut self, id: WindowId, logical_size: (f32, f32), scale_factor: f32) {
        let Some(state) = self.windows.get_mut(&id) else {
            return;
        };
        state.window.geometry = geometry(logical_size, scale_factor);
        let geometry = state.window.geometry;
        self.window_event(WindowEvent::Resized { id, geometry });
    }

    /// Hand the program an update its own code produced outside a hook.
    pub fn apply_update(&mut self, update: RuntimeProgramUpdate) {
        self.record(&update);
        let mut pending: VecDeque<_> = update.window_commands.into();
        while let Some(command) = pending.pop_front() {
            let update = self.apply_window_command(command);
            self.record(&update);
            pending.extend(update.window_commands);
        }
        self.sync_appearance();
    }

    fn record(&mut self, update: &RuntimeProgramUpdate) {
        self.report.exit |= update.exit;
        let redraw = std::mem::take(&mut self.report.redraw);
        self.report.redraw = redraw.merge(update.redraw.clone());
    }

    fn counted(&mut self, update: RuntimeProgramUpdate) -> RuntimeProgramUpdate {
        if !matches!(update.redraw, RuntimeRedraw::None) {
            self.report.redraw_requests += 1;
        }
        update
    }

    fn quiet(&self, message: &P::Message) -> bool {
        self.quiet.as_ref().is_some_and(|quiet| quiet(message))
    }

    fn apply_message(&mut self, id: WindowId, message: P::Message) -> RuntimeProgramUpdate {
        let quiet = self.quiet(&message);
        let update = self.program.update(message, &self.context_for(id));
        if quiet { update } else { self.counted(update) }
    }

    fn deliver(&mut self, event: WindowEvent) -> RuntimeProgramUpdate {
        let id = event_window(&event);
        let update = self.program.window_event(event, &self.context_for(id));
        self.counted(update)
    }

    fn wake_program(&mut self, now: Instant) -> RuntimeProgramUpdate {
        let update = self.program.wake(now, &self.context_for(WindowId::PRIMARY));
        self.counted(update)
    }

    /// Apply `message` in the context of `id`, the window whose context sent
    /// it, open or closed since, as the Scene host does.
    fn process_message(&mut self, id: WindowId, message: P::Message) {
        if self.windows.contains_key(&id) {
            self.driver.bind_after_present.insert(id);
        }
        let update = self.apply_message(id, message);
        self.apply_update(update);
    }

    fn drain_messages(&mut self) -> bool {
        let messages = self.driver.drain_messages();
        let drained = !messages.is_empty();
        for (window, message) in messages {
            self.process_message(window, message);
        }
        drained
    }

    fn drain_program_messages(&mut self, id: WindowId) -> RuntimeProgramUpdate {
        self.drain_program_messages_tracked(id).0
    }

    fn drain_program_messages_tracked(&mut self, id: WindowId) -> (RuntimeProgramUpdate, bool) {
        let context = self.context_for(id);
        let mut color_sampler = self.color_sampler;
        let quiet_fn = self.quiet.as_deref();
        let mut redraw_requests = 0usize;
        let (update, any_queued) = self.driver.drain_program_messages(
            &mut self.program,
            id,
            || match color_sampler {
                HeadlessColorSampler::Pick(rgb) => {
                    color_sampler = HeadlessColorSampler::Cancel;
                    Some(rgb)
                }
                HeadlessColorSampler::Cancel | HeadlessColorSampler::Unsupported => None,
            },
            |program, _window_id, message| {
                let is_quiet = quiet_fn.is_some_and(|q| q(&message));
                let update = program.update(message, &context);
                if !is_quiet && !matches!(update.redraw, RuntimeRedraw::None) {
                    redraw_requests += 1;
                }
                update
            },
        );
        self.color_sampler = color_sampler;
        self.report.redraw_requests += redraw_requests;
        (update, any_queued)
    }

    fn drain_all_program_messages(&mut self) -> (RuntimeProgramUpdate, bool) {
        let ids: Vec<_> = self.windows.keys().copied().collect();
        let mut update = RuntimeProgramUpdate::default();
        let mut any_queued = false;
        for id in ids {
            let (window_update, queued) = self.drain_program_messages_tracked(id);
            any_queued |= queued;
            update = update.merge(window_update);
        }
        (update, any_queued)
    }

    fn resolve_window_theme_with_parent(
        &self,
        id: WindowId,
        parent: Option<WindowId>,
        role: WindowRole,
    ) -> Arc<nana_ui_core::CompiledTheme> {
        let windows = &self.windows;
        self.driver
            .resolve_window_theme_with_parent(&self.program, id, parent, role, |parent_id| {
                windows
                    .get(&parent_id)
                    .map(|state| (state.window.parent, state.role))
            })
    }

    /// A new root or per-window/parent-inherited theme reaches open windows.
    fn sync_appearance(&mut self) {
        let snapshot: Vec<(WindowId, Option<WindowId>, WindowRole)> = self
            .windows
            .iter()
            .map(|(id, state)| (*id, state.window.parent, state.role))
            .collect();
        let windows = &self.windows;
        self.driver
            .sync_theme(&mut self.program, &snapshot, |parent_id| {
                windows
                    .get(&parent_id)
                    .map(|state| (state.window.parent, state.role))
            });
    }

    fn sync_accessibility_preferences(&mut self, id: WindowId) {
        self.driver.sync_accessibility_preferences(
            &mut self.program,
            id,
            self.options.reduced_motion,
            self.color_sampler.is_supported(),
            self.options.high_contrast,
        );
    }

    fn refresh_input_effects(&mut self, id: WindowId) {
        let Some(mut input) = self
            .windows
            .get_mut(&id)
            .and_then(|state| state.input.take())
        else {
            return;
        };
        let source = InputSourceId(id.0);
        let _ = self.program.write_document(id, |document| {
            document
                .context_mut()
                .refresh_input_effects(source, input.services_mut());
        });
        if let Some(state) = self.windows.get_mut(&id) {
            state.input = Some(input);
        }
    }

    /// The window's input source, its clock at now. The caller puts it back.
    fn bound_input(&mut self, id: WindowId) -> Result<HeadlessInput, FrameworkError> {
        let now = self.driver.clock.runtime_time(self.now());
        let mut input = self.take_bound_input(id)?;
        input.set_now(now.max(input.now()));
        Ok(input)
    }

    fn take_bound_input(&mut self, id: WindowId) -> Result<HeadlessInput, FrameworkError> {
        let state = self
            .windows
            .get_mut(&id)
            .ok_or(FrameworkError::InvalidInput)?;
        if let Some(input) = state.input.take() {
            return Ok(input);
        }
        let source = InputSourceId(id.0);
        let bound = self.program.write_document(id, |document| {
            let document_id = document.document();
            HeadlessInput::bind_source(
                document.context_mut(),
                source,
                EndpointGeneration(1),
                document_id,
            )
        });
        match bound {
            Some(Ok(input)) => Ok(input),
            _ => Err(FrameworkError::InvalidInput),
        }
    }

    fn drain_window_requests(&mut self) -> bool {
        let requests = self.driver.drain_window_requests();
        let drained = !requests.is_empty();
        for request in requests {
            match request {
                Request::Displays(reply) => reply.finish(Ok(Vec::new())),
                Request::PointerPosition(id, generation, reply) => {
                    reply.finish(if self.driver.service.is_current(id, generation) {
                        Ok(self.pointer_position(id))
                    } else {
                        Err(WindowError::WindowClosed)
                    });
                }
                Request::ScreenToContentPoint(id, generation, screen_position, reply) => {
                    reply.finish(if self.driver.service.is_current(id, generation) {
                        let mapped = self.windows.get(&id).and_then(|state| {
                            let primary_scale = self
                                .windows
                                .get(&WindowId::PRIMARY)
                                .map(|primary| primary.window.geometry.scale_factor);
                            state.window.geometry.screen_to_content_point(
                                screen_position,
                                state.window.content_zoom,
                                primary_scale,
                            )
                        });
                        Ok(mapped)
                    } else {
                        Err(WindowError::WindowClosed)
                    });
                }
                Request::Material(_, _, _, reply) => reply.finish(Err(WindowError::Unsupported(
                    "a headless window has no material".into(),
                ))),
                Request::InteractionCapabilities(id, generation, reply) => {
                    reply.finish(if self.driver.service.is_current(id, generation) {
                        Ok(nana_ui_platform::WindowInteractionCapabilities::default())
                    } else {
                        Err(WindowError::WindowClosed)
                    });
                }
                Request::InteractionOutcome(id, generation, reply) => {
                    reply.finish(if self.driver.service.is_current(id, generation) {
                        Ok(nana_ui_platform::InputRegionOutcome::Unsupported)
                    } else {
                        Err(WindowError::WindowClosed)
                    });
                }
                Request::InteractionSnapshot(id, generation, reply) => {
                    if !self.driver.service.is_current(id, generation) {
                        reply.finish(Err(WindowError::WindowClosed));
                        continue;
                    }
                    let geometry = self
                        .windows
                        .get(&id)
                        .map(|state| state.window.geometry)
                        .unwrap_or_default();
                    let snapshot = self
                        .program
                        .read_document(id, |document| {
                            let mut builder =
                                nana_ui_runtime::WindowInteractionRegionBuilder::default();
                            let config = nana_ui_runtime::WindowInteractionRegionConfig {
                                logical_size: geometry.logical_size,
                                scale_factor: geometry.scale_factor,
                                background: nana_ui_runtime::InputRegionBackground::OpaqueClient,
                                resize_border_thickness: 0.0,
                                resize_contour_insets: [0.0; 4],
                            };
                            document.context().update_input_region(
                                &mut builder,
                                document.document(),
                                config,
                            );
                            builder.snapshot().clone()
                        })
                        .unwrap_or_default();
                    reply.finish(Ok(snapshot));
                }
                Request::Create(descriptor, reply) => {
                    let descriptor = *descriptor;
                    let id = loop {
                        let id = WindowId(self.next_window_id);
                        self.next_window_id += 1;
                        if !self.windows.contains_key(&id) {
                            break id;
                        }
                    };
                    let result = self
                        .open_window(id, descriptor)
                        .map(|()| self.driver.service.handle(id))
                        .map_err(WindowError::InitializationFailed);
                    reply.finish(result);
                }
                Request::Control(id, generation, control, reply) => {
                    let control = *control;
                    if !self.driver.service.is_current(id, generation) {
                        reply.finish(Err(WindowError::WindowClosed));
                        continue;
                    }
                    let update = self.control_window(id, control);
                    reply.finish(Ok(()));
                    self.apply_update(update);
                }
                Request::Host(host) => {
                    self.program
                        .handle_host_window_request(host, &self.driver.service);
                }
            }
        }
        drained
    }

    fn open_window(&mut self, id: WindowId, descriptor: WindowDescriptor) -> Result<(), String> {
        let scale = self.windows[&WindowId::PRIMARY]
            .window
            .geometry
            .scale_factor;
        let (width, height) = descriptor.initial_size;
        let resolved_theme =
            self.resolve_window_theme_with_parent(id, descriptor.parent, descriptor.role);
        let window = HeadlessWindow {
            geometry: geometry((width as f32, height as f32), scale),
            tag: descriptor.tag.clone(),
            visible: descriptor.visible,
            parent: descriptor.parent,
            content_zoom: 1.0,
        };
        self.driver.service.register(id);
        self.windows.insert(
            id,
            WindowState {
                window,
                role: descriptor.role,
                input: None,
                pointer: None,
            },
        );
        if let Err(error) = self.program.initialize_window(id, &self.context_for(id)) {
            self.driver.service.unregister(id);
            self.windows.remove(&id);
            self.program.discard_window(id);
            return Err(error);
        }
        let _ = self.program.with_document_mut(id, |document| {
            document
                .context_mut()
                .set_theme_tokens(Arc::clone(&resolved_theme))
        });
        self.driver.window_themes.insert(id, resolved_theme);
        self.program.sync_animation_clock(self.driver.clock.epoch());
        self.sync_accessibility_preferences(id);
        let geometry = self.windows[&id].window.geometry;
        self.window_event(WindowEvent::Ready { id, geometry });
        Ok(())
    }

    fn close_window(&mut self, id: WindowId) {
        let Some(state) = self.windows.remove(&id) else {
            return;
        };
        self.driver.window_themes.remove(&id);
        if state.input.is_some() {
            let now = self.driver.clock.runtime_time(self.now());
            self.program.write_document(id, |document| {
                let _ = document
                    .context_mut()
                    .unbind_input_source(InputSourceId(id.0), now);
            });
        }
        self.driver.service.unregister(id);
        self.driver.bind_after_present.remove(&id);
        let children: Vec<_> = self
            .windows
            .iter()
            .filter(|(_, child)| child.window.parent == Some(id))
            .map(|(child, _)| *child)
            .collect();
        for child in children {
            self.close_window(child);
        }
        self.window_event(WindowEvent::Closed { id });
    }

    fn set_visible(&mut self, id: WindowId, visible: bool) -> RuntimeProgramUpdate {
        let Some(state) = self.windows.get_mut(&id) else {
            return RuntimeProgramUpdate::default();
        };
        state.window.visible = visible;
        self.deliver(WindowEvent::VisibilityChanged {
            id,
            hidden: !visible,
        })
    }

    fn control_window(&mut self, id: WindowId, control: Control) -> RuntimeProgramUpdate {
        match control {
            Control::Visible(visible) => self.set_visible(id, visible),
            Control::Size((width, height)) => {
                let Some(state) = self.windows.get_mut(&id) else {
                    return RuntimeProgramUpdate::default();
                };
                let scale = state.window.geometry.scale_factor;
                state.window.geometry = geometry((width as f32, height as f32), scale);
                let geometry = state.window.geometry;
                self.deliver(WindowEvent::Resized { id, geometry })
            }
            Control::Command(command) => RuntimeProgramUpdate {
                window_commands: vec![command],
                ..RuntimeProgramUpdate::default()
            },
            _ => RuntimeProgramUpdate::default(),
        }
    }

    fn apply_window_command(&mut self, command: WindowCommand) -> RuntimeProgramUpdate {
        let update = match &command {
            WindowCommand::Open { id, settings } if !self.windows.contains_key(id) => {
                if let Err(error) = self.open_window(*id, settings.clone()) {
                    self.window_event(WindowEvent::OpenFailed { id: *id, error });
                }
                RuntimeProgramUpdate::default()
            }
            WindowCommand::Open { id, .. } | WindowCommand::Focus(id) => {
                self.set_visible_if_hidden(*id)
            }
            WindowCommand::Close(id) => {
                self.close_window(*id);
                RuntimeProgramUpdate::default()
            }
            WindowCommand::SetContentZoom { id, zoom } => {
                if let Some(state) = self.windows.get_mut(id) {
                    state.window.content_zoom = nana_ui_platform::valid_content_zoom(*zoom);
                }
                RuntimeProgramUpdate::redraw(*id)
            }
            WindowCommand::OpenFileDialog { id, request } => {
                let result = match std::mem::take(&mut self.file_dialog) {
                    HeadlessFileDialog::Cancel => FileDialogResult::cancelled(request.id),
                    HeadlessFileDialog::Fail(error) => FileDialogResult::failed(request.id, error),
                    HeadlessFileDialog::Select(paths) => {
                        FileDialogResult::selected(request.id, paths)
                    }
                    HeadlessFileDialog::SelectWithFilter(paths, filter) => {
                        FileDialogResult::selected(request.id, paths)
                            .with_selected_filter(Some(filter))
                    }
                };
                let result = request.apply_extension_policy(result);
                self.deliver(WindowEvent::FileDialogCompleted { id: *id, result })
            }
            _ => RuntimeProgramUpdate::default(),
        };
        self.commands.push(command);
        update
    }

    fn set_visible_if_hidden(&mut self, id: WindowId) -> RuntimeProgramUpdate {
        if self
            .windows
            .get(&id)
            .is_some_and(|state| !state.window.visible)
        {
            self.set_visible(id, true)
        } else {
            RuntimeProgramUpdate::default()
        }
    }
}

fn geometry(logical_size: (f32, f32), scale_factor: f32) -> WindowGeometry {
    WindowGeometry {
        logical_size,
        physical_size: (
            (logical_size.0 * scale_factor).round() as u32,
            (logical_size.1 * scale_factor).round() as u32,
        ),
        scale_factor,
        ..WindowGeometry::default()
    }
}

/// A primary window of `logical_size` at `scale_factor`.
pub fn headless_geometry(logical_size: (f32, f32), scale_factor: f32) -> WindowGeometry {
    geometry(logical_size, scale_factor)
}

#[expect(
    clippy::too_many_arguments,
    reason = "Host-owned resources form one callback context"
)]
fn build_context<M: Send + 'static>(
    id: WindowId,
    window: &HeadlessWindow,
    dispatch: &Arc<dyn Fn(WindowId, M) + Send + Sync>,
    tasks: &TaskPool<M>,
    startup: &StartupHandle,
    store: &SharedStore,
    service: &WindowService,
    options: HeadlessOptions,
) -> HeadlessProgramContext<M> {
    HeadlessProgramContext::new(
        id,
        window.geometry,
        WindowPresentationSummary::closed(),
        Arc::clone(dispatch),
        tasks.clone(),
        None,
        startup.clone(),
    )
    .with_windows(service)
    .with_window_tag(window.tag.clone())
    .with_reduced_motion(options.reduced_motion)
    .with_high_contrast(options.high_contrast)
    .with_reduced_transparency(options.reduced_transparency)
    .with_text_scale(options.text_scale)
    .with_content_zoom(window.content_zoom)
    .with_store(Arc::clone(store))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use nana_ui_core::{
        CompiledTheme, SemanticColor, SemanticColorRole, ThemeAppearance, ThemePatch,
        builtin_theme_arc,
    };
    use nana_ui_platform::{WindowId, WindowRole};
    use nana_ui_runtime::{DocumentId, NodeStyle, Stack};

    #[derive(Clone)]
    enum Msg {
        SetWindowTheme(WindowId, Option<Arc<CompiledTheme>>),
        SetRootTheme(Arc<CompiledTheme>),
    }

    struct MultiWindowThemeProgram {
        docs: Mutex<BTreeMap<WindowId, DocumentId>>,
        windows: Mutex<BTreeMap<WindowId, RuntimeDocument>>,
        overrides: Mutex<BTreeMap<WindowId, Arc<CompiledTheme>>>,
        root_theme: Mutex<Arc<CompiledTheme>>,
        next_doc_id: Mutex<u64>,
    }

    impl HeadlessProgram for MultiWindowThemeProgram {
        type Message = Msg;
        type Error = String;

        fn initialize(_context: &HeadlessProgramContext<Msg>) -> Result<(Self, Vec<Msg>), String> {
            let mut docs = BTreeMap::new();
            let mut windows = BTreeMap::new();
            let primary_doc_id = DocumentId::new(1).unwrap();
            let mut doc = RuntimeDocument::new(primary_doc_id);
            let mut root_style = NodeStyle::default();
            root_style.set_background(Some(SemanticColorRole::Accent));
            let root = Stack::column(0.0).style(root_style);
            doc.context_mut()
                .create_component(primary_doc_id, root)
                .map_err(|e| e.to_string())?;
            docs.insert(WindowId::PRIMARY, primary_doc_id);
            windows.insert(WindowId::PRIMARY, doc);
            let root_theme = builtin_theme_arc(ThemeAppearance::Dark);
            Ok((
                Self {
                    docs: Mutex::new(docs),
                    windows: Mutex::new(windows),
                    overrides: Mutex::new(BTreeMap::new()),
                    root_theme: Mutex::new(root_theme),
                    next_doc_id: Mutex::new(2),
                },
                Vec::new(),
            ))
        }

        fn initialize_window(
            &mut self,
            id: WindowId,
            _context: &HeadlessProgramContext<Msg>,
        ) -> Result<(), String> {
            if self.windows.lock().unwrap().contains_key(&id) {
                return Ok(());
            }
            let mut next = self.next_doc_id.lock().unwrap();
            let doc_id = DocumentId::new(*next).unwrap();
            *next += 1;
            let mut doc = RuntimeDocument::new(doc_id);
            let mut root_style = NodeStyle::default();
            root_style.set_background(Some(SemanticColorRole::Accent));
            let root = Stack::column(0.0).style(root_style);
            doc.context_mut()
                .create_component(doc_id, root)
                .map_err(|e| e.to_string())?;
            let theme = self.theme_for(id).unwrap_or_else(|| self.theme());
            let _ = doc.context_mut().set_theme_tokens(theme);
            self.docs.lock().unwrap().insert(id, doc_id);
            self.windows.lock().unwrap().insert(id, doc);
            Ok(())
        }

        fn theme(&self) -> Arc<CompiledTheme> {
            Arc::clone(&self.root_theme.lock().unwrap())
        }

        fn theme_for(&self, id: WindowId) -> Option<Arc<CompiledTheme>> {
            self.overrides.lock().unwrap().get(&id).cloned()
        }

        fn with_document<R>(
            &self,
            id: WindowId,
            f: impl FnOnce(&RuntimeDocument) -> R,
        ) -> Result<Option<R>, DocumentAccessError> {
            Ok(self.windows.lock().unwrap().get(&id).map(f))
        }

        fn with_document_mut<R>(
            &mut self,
            id: WindowId,
            f: impl FnOnce(&mut RuntimeDocument) -> R,
        ) -> Result<Option<R>, DocumentAccessError> {
            Ok(self.windows.lock().unwrap().get_mut(&id).map(f))
        }

        fn update(
            &mut self,
            message: Msg,
            _context: &HeadlessProgramContext<Msg>,
        ) -> RuntimeProgramUpdate {
            match message {
                Msg::SetWindowTheme(id, theme) => {
                    let mut overrides = self.overrides.lock().unwrap();
                    match theme {
                        Some(t) => {
                            overrides.insert(id, t);
                        }
                        None => {
                            overrides.remove(&id);
                        }
                    }
                    RuntimeProgramUpdate {
                        redraw: RuntimeRedraw::All,
                        ..RuntimeProgramUpdate::default()
                    }
                }
                Msg::SetRootTheme(theme) => {
                    *self.root_theme.lock().unwrap() = theme;
                    RuntimeProgramUpdate {
                        redraw: RuntimeRedraw::All,
                        ..RuntimeProgramUpdate::default()
                    }
                }
            }
        }
    }

    #[test]
    fn multi_window_theme_for_auxiliary_inheritance_and_underlay_separation() {
        let base_dark = builtin_theme_arc(ThemeAppearance::Dark);
        let owner_accent = SemanticColor::rgb8(210, 80, 40);
        let owner_accent_updated = SemanticColor::rgb8(40, 170, 220);
        let independent_accent = SemanticColor::rgb8(90, 200, 110);

        let owner_theme = Arc::new(
            ThemePatch::default()
                .with_color(SemanticColorRole::Accent, owner_accent)
                .apply_to_compiled(&base_dark)
                .unwrap(),
        );
        let owner_theme_v2 = Arc::new(
            ThemePatch::default()
                .with_color(SemanticColorRole::Accent, owner_accent_updated)
                .apply_to_compiled(&base_dark)
                .unwrap(),
        );
        let independent_theme = Arc::new(
            ThemePatch::default()
                .with_color(SemanticColorRole::Accent, independent_accent)
                .apply_to_compiled(&base_dark)
                .unwrap(),
        );

        let mut host = HeadlessRuntime::<MultiWindowThemeProgram>::new(
            WindowDescriptor::new("Owner"),
            headless_geometry((320.0, 240.0), 1.0),
            HeadlessOptions::default(),
        )
        .expect("init headless multi-window host");

        host.dispatch(Msg::SetWindowTheme(WindowId::PRIMARY, Some(owner_theme)));
        let _ = host.turn();

        let primary_accent = host
            .with_document(WindowId::PRIMARY, |doc| {
                doc.context().world().theme().palette().accent
            })
            .unwrap()
            .unwrap();
        assert_eq!(primary_accent, owner_accent);

        let mut aux_desc = WindowDescriptor::new("ToolChild").role(WindowRole::Tool);
        aux_desc.parent = Some(WindowId::PRIMARY);
        let mut aux_req = host.window_service().create_window(aux_desc);

        let mut indep_desc = WindowDescriptor::new("Independent");
        indep_desc.parent = None;
        let mut indep_req = host.window_service().create_window(indep_desc);

        let mut underlay_desc = WindowDescriptor::new("Underlay").role(WindowRole::Underlay);
        underlay_desc.parent = Some(WindowId::PRIMARY);
        let mut underlay_req = host.window_service().create_window(underlay_desc);

        let _ = host.turn();
        let aux_id = aux_req.try_take().unwrap().unwrap().id();
        let indep_id = indep_req.try_take().unwrap().unwrap().id();
        let underlay_id = underlay_req.try_take().unwrap().unwrap().id();

        let accent_of = |h: &HeadlessRuntime<MultiWindowThemeProgram>, id: WindowId| {
            h.with_document(id, |doc| doc.context().world().theme().palette().accent)
                .unwrap()
                .unwrap()
        };

        assert_eq!(
            accent_of(&host, aux_id),
            owner_accent,
            "auxiliary window inherits its owner's per-window theme"
        );
        assert_eq!(
            accent_of(&host, indep_id),
            base_dark.palette().accent,
            "independent window keeps root program theme"
        );
        assert_eq!(
            accent_of(&host, underlay_id),
            base_dark.palette().accent,
            "WindowRole::Underlay stays separate from auxiliary per-window inheritance"
        );

        host.dispatch(Msg::SetWindowTheme(WindowId::PRIMARY, Some(owner_theme_v2)));
        let _ = host.turn();
        assert_eq!(accent_of(&host, WindowId::PRIMARY), owner_accent_updated);
        assert_eq!(
            accent_of(&host, aux_id),
            owner_accent_updated,
            "owner theme update propagates to auxiliary child"
        );
        assert_eq!(accent_of(&host, indep_id), base_dark.palette().accent);
        assert_eq!(accent_of(&host, underlay_id), base_dark.palette().accent);

        host.dispatch(Msg::SetRootTheme(independent_theme));
        let _ = host.turn();
        assert_eq!(accent_of(&host, indep_id), independent_accent);
        assert_eq!(accent_of(&host, underlay_id), independent_accent);
        assert_eq!(accent_of(&host, WindowId::PRIMARY), owner_accent_updated);
        assert_eq!(accent_of(&host, aux_id), owner_accent_updated);
    }

    #[test]
    fn three_window_dark_light_compact_metrics_isolate_cross_invalidation() {
        let base_dark = builtin_theme_arc(ThemeAppearance::Dark);
        let base_light = builtin_theme_arc(ThemeAppearance::Light);
        let compact_dark = Arc::new(
            ThemePatch::default()
                .with_metrics_patch(nana_ui_core::ThemeMetricsPatch {
                    control_height: Some(26.0),
                    ..Default::default()
                })
                .apply_to_compiled(&base_dark)
                .unwrap(),
        );
        let light_accent = SemanticColor::rgb8(30, 140, 230);
        let light_v2 = Arc::new(
            ThemePatch::default()
                .with_color(SemanticColorRole::Accent, light_accent)
                .apply_to_compiled(&base_light)
                .unwrap(),
        );

        let mut host = HeadlessRuntime::<MultiWindowThemeProgram>::new(
            WindowDescriptor::new("DarkMain"),
            headless_geometry((320.0, 240.0), 1.0),
            HeadlessOptions::default(),
        )
        .expect("init 3-window headless host");

        let mut light_req = host
            .window_service()
            .create_window(WindowDescriptor::new("LightWin"));
        let mut compact_req = host
            .window_service()
            .create_window(WindowDescriptor::new("CompactWin"));
        let _ = host.turn();
        let light_id = light_req.try_take().unwrap().unwrap().id();
        let compact_id = compact_req.try_take().unwrap().unwrap().id();

        host.dispatch(Msg::SetWindowTheme(light_id, Some(Arc::clone(&base_light))));
        host.dispatch(Msg::SetWindowTheme(
            compact_id,
            Some(Arc::clone(&compact_dark)),
        ));
        let _ = host.turn();

        let snapshot = |h: &HeadlessRuntime<MultiWindowThemeProgram>, id: WindowId| {
            h.with_document(id, |doc| {
                let world = doc.context().world();
                let t = world.theme();
                (
                    t.appearance(),
                    t.palette().accent,
                    t.metrics().control_height,
                    world.theme_generations(),
                )
            })
            .unwrap()
            .unwrap()
        };

        let dark_before = snapshot(&host, WindowId::PRIMARY);
        let light_before = snapshot(&host, light_id);
        let compact_before = snapshot(&host, compact_id);

        assert_eq!(dark_before.0, ThemeAppearance::Dark);
        assert_eq!(light_before.0, ThemeAppearance::Light);
        assert_eq!(compact_before.0, ThemeAppearance::Dark);
        assert_eq!(compact_before.2, 26.0);
        assert_ne!(compact_before.2, dark_before.2);

        // Switching only `light_id` must not cross-invalidate `PRIMARY` or `compact_id`.
        host.dispatch(Msg::SetWindowTheme(light_id, Some(light_v2)));
        let _ = host.turn();

        let dark_after = snapshot(&host, WindowId::PRIMARY);
        let light_after = snapshot(&host, light_id);
        let compact_after = snapshot(&host, compact_id);

        assert_eq!(light_after.1, light_accent);
        assert_ne!(light_after.3, light_before.3);
        assert_eq!(dark_after, dark_before);
        assert_eq!(compact_after, compact_before);
    }
}
