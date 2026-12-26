//! Shared backend-neutral program driver state machine.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use nana_ui_core::{CompiledTheme, ThemeWorkCounters};
use nana_ui_platform::{
    CanonicalInputEvent, HostServices, InputDisposition, WindowGeometry, WindowId, WindowRole,
};
use nana_ui_runtime::{
    AccessibilityActionRequest, FrameworkError, LayoutViewport, StableNodeId, WorkCounters,
};

use crate::nana_text::NanaTextShaper;
use crate::program::{
    HeadlessProgram, HeadlessProgramContext, HostDocumentAccess, HostFailure, ReportHostFailure,
    RoutedInput, RuntimeProgramUpdate, capture_input,
};
use crate::runtime_animation::RuntimeAnimationClock;
use crate::tasks::{TaskPool, spawn_detached_task_workers, spawn_task_workers};
use crate::window_service::{Request, WindowService};

/// Bounds a turn's message drain: an update that keeps dispatching itself
/// cannot hold the turn forever.
pub const MAX_PROGRAM_DISPATCHES: usize = 64;

/// Core shared state machine driving a [`HeadlessProgram`] turn.
pub struct ProgramDriver<M: Send + 'static> {
    pub service: WindowService,
    pub requests: Receiver<Request>,
    pub pending_requests: VecDeque<Request>,
    pub dispatch: Arc<dyn Fn(WindowId, M) + Send + Sync>,
    /// Each message with the window whose context sent it.
    pub messages: Receiver<(WindowId, M)>,
    pub pending_messages: VecDeque<(WindowId, M)>,
    pub tasks: TaskPool<M>,
    pub clock: RuntimeAnimationClock,
    pub bind_after_present: BTreeSet<WindowId>,
    pub window_themes: BTreeMap<WindowId, Arc<CompiledTheme>>,
    pub installed_theme: Arc<CompiledTheme>,
    pub text: NanaTextShaper,
}

impl<M: Send + 'static> ProgramDriver<M> {
    pub fn new(
        installed_theme: Arc<CompiledTheme>,
        wake: Arc<dyn Fn() + Send + Sync>,
        make_dispatch: impl FnOnce(Sender<(WindowId, M)>) -> Arc<dyn Fn(WindowId, M) + Send + Sync>,
        task_wake: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        let (service, requests) = WindowService::channel(wake);
        let (message_tx, messages) = channel::<(WindowId, M)>();
        let tasks = match task_wake {
            Some(wake_fn) => spawn_task_workers(message_tx.clone(), move || (wake_fn)()),
            None => spawn_detached_task_workers(message_tx.clone()),
        };
        let dispatch = make_dispatch(message_tx);
        Self {
            service,
            requests,
            pending_requests: VecDeque::new(),
            dispatch,
            messages,
            pending_messages: VecDeque::new(),
            tasks,
            clock: RuntimeAnimationClock::now(),
            bind_after_present: BTreeSet::new(),
            window_themes: BTreeMap::new(),
            installed_theme,
            text: NanaTextShaper::default(),
        }
    }

    pub fn detached(installed_theme: Arc<CompiledTheme>) -> Self {
        Self::new(
            installed_theme,
            Arc::new(|| {}),
            |sender| {
                Arc::new(move |window, message| {
                    let _ = sender.send((window, message));
                })
            },
            None,
        )
    }

    pub fn has_pending_queued_work(&mut self) -> bool {
        self.pending_requests.extend(self.requests.try_iter());
        self.pending_messages.extend(self.messages.try_iter());
        !self.pending_requests.is_empty() || !self.pending_messages.is_empty()
    }

    pub fn drain_messages(&mut self) -> Vec<(WindowId, M)> {
        self.pending_messages.extend(self.messages.try_iter());
        self.pending_messages.drain(..).collect()
    }

    pub fn drain_window_requests(&mut self) -> Vec<Request> {
        self.pending_requests.extend(self.requests.try_iter());
        self.pending_requests.drain(..).collect()
    }

    pub fn process_window_requests(&mut self, mut handle: impl FnMut(Request)) -> bool {
        let mut drained = false;
        loop {
            self.pending_requests.extend(self.requests.try_iter());
            let Some(request) = self.pending_requests.pop_front() else {
                break;
            };
            drained = true;
            handle(request);
        }
        drained
    }

    pub fn drain_program_messages<P: HeadlessProgram<Message = M>>(
        &mut self,
        program: &mut P,
        id: WindowId,
        mut pick_color: impl FnMut() -> Option<[f32; 3]>,
        mut apply_message: impl FnMut(&mut P, WindowId, M) -> RuntimeProgramUpdate,
    ) -> (RuntimeProgramUpdate, bool) {
        let mut update = RuntimeProgramUpdate::default();
        let mut any_queued = false;
        for _ in 0..MAX_PROGRAM_DISPATCHES {
            let (queued, pick_requests) = program
                .write_document(id, |document| {
                    let context = document.context_mut();
                    (
                        context.take_program_messages(),
                        context.take_color_pick_requests(),
                    )
                })
                .unwrap_or_default();
            if queued.is_empty() && pick_requests.is_empty() {
                break;
            }
            any_queued = true;
            self.bind_after_present.insert(id);
            for boxed in queued {
                let Ok(message) = boxed.downcast::<M>() else {
                    continue;
                };
                update = update.merge(apply_message(program, id, *message));
            }
            if !pick_requests.is_empty() {
                let mut completed_picks = Vec::with_capacity(pick_requests.len());
                for node in pick_requests {
                    let picked = pick_color();
                    completed_picks.push((node, picked));
                }
                let _ = program.write_document(id, |document| {
                    let context = document.context_mut();
                    for (node, picked) in completed_picks {
                        let _ = nana_ui_runtime::__framework::cx_complete_color_pick(
                            context, node, picked,
                        );
                    }
                });
                update = update.merge(RuntimeProgramUpdate::redraw(id));
            }
        }
        (update, any_queued)
    }

    pub fn flush_document_turn<P: HeadlessProgram<Message = M>>(
        &mut self,
        program: &mut P,
        id: WindowId,
        content_geometry: WindowGeometry,
        now_instant: Instant,
    ) -> Result<Option<(WorkCounters, ThemeWorkCounters)>, HostFailure> {
        let now = self.clock.runtime_time(now_instant);
        let (width, height) = content_geometry.logical_size;
        let scale_factor = content_geometry.scale_factor;
        program.before_document_flush(id);
        let text = &mut self.text;
        let flushed = program.write_document(id, |document| {
            if document.compositor_needs_tick() {
                document.sync_presentation_clock(now);
            }
            {
                let ctx = document.context_mut();
                ctx.set_media_viewport(width, height);
                ctx.set_scale_factor(scale_factor);
            }
            document
                .flush(LayoutViewport::new(width, height), text)
                .map(|update| {
                    (!update.is_idle()).then(|| {
                        (
                            document.context().last_work_counters(),
                            document.context().last_theme_work_counters(),
                        )
                    })
                })
        });
        match flushed {
            Some(Ok(counters)) => Ok(counters),
            Some(Err(error)) => Err(HostFailure::FrameDidNotSettle {
                window: id,
                error: error.to_string(),
            }),
            None => Err(HostFailure::MissingDocument { window: id }),
        }
    }

    pub fn animation_frames<P: HeadlessProgram<Message = M>>(
        &mut self,
        program: &mut P,
        ids: &[WindowId],
        now: Instant,
        mut context_for: impl FnMut(WindowId) -> HeadlessProgramContext<M>,
        mut update_did_work: impl FnMut(&RuntimeProgramUpdate) -> bool,
    ) -> (RuntimeProgramUpdate, bool) {
        let clock = self.clock;
        let mut update = RuntimeProgramUpdate::default();
        let mut active = false;
        for &id in ids {
            let due = program
                .read_document(id, |document| {
                    clock
                        .next_wakeup(document.context())
                        .is_some_and(|deadline| deadline <= now)
                })
                .unwrap_or(false);
            if !due {
                continue;
            }
            let Some(frame) =
                program.write_document(id, |document| clock.wake(document.context_mut(), now))
            else {
                continue;
            };
            let had_samples = frame.has_updates();
            active |= had_samples;
            let context = context_for(id);
            match program.animation_frame(id, frame, &context) {
                Ok(frame_update) => {
                    active |= update_did_work(&frame_update);
                    update = update.merge(frame_update);
                }
                Err(error) => program.report_host_failure(HostFailure::AnimationFrame {
                    window: id,
                    error: error.to_string(),
                }),
            }
            if had_samples {
                update = update.merge(RuntimeProgramUpdate::redraw(id));
            }
        }
        (update, active)
    }

    pub fn dispatch_routed_input<P: HeadlessProgram<Message = M>>(
        &mut self,
        program: &mut P,
        id: WindowId,
        event: &CanonicalInputEvent,
        services: &mut impl HostServices,
        context: &HeadlessProgramContext<M>,
    ) -> Result<
        (
            Option<StableNodeId>,
            InputDisposition,
            bool,
            RuntimeProgramUpdate,
        ),
        FrameworkError,
    > {
        let claim = capture_input(program, id, event, context);
        let text = &mut self.text;
        let routed = program.write_document(id, |document| {
            document
                .context_mut()
                .route_input_with_claim(event, claim, services, Some(text))
        });
        let outcome = match routed {
            Some(Ok(outcome)) => outcome,
            Some(Err(error)) => {
                program.report_host_failure(HostFailure::InputDispatch {
                    window: id,
                    error: error.to_string(),
                });
                return Err(FrameworkError::InvalidInput);
            }
            None => return Err(FrameworkError::InvalidInput),
        };
        let pointer_hit = outcome.pointer_hit;
        let disposition = outcome.disposition();
        let invalidated_work = outcome.invalidated_work;
        match program.input_event(
            id,
            RoutedInput {
                event,
                pointer_hit,
                disposition,
            },
            context,
        ) {
            Ok(program_update) => Ok((pointer_hit, disposition, invalidated_work, program_update)),
            Err(error) => {
                program.report_host_failure(HostFailure::InputHandler {
                    window: id,
                    error: error.to_string(),
                });
                Err(error)
            }
        }
    }

    pub fn dispatch_accessibility_actions<P: HeadlessProgram<Message = M>>(
        &mut self,
        program: &mut P,
        id: WindowId,
        request: AccessibilityActionRequest,
        context: &HeadlessProgramContext<M>,
    ) -> Result<RuntimeProgramUpdate, FrameworkError> {
        program.accessibility_action(id, request, context)
    }

    pub fn sync_accessibility_preferences<P: HeadlessProgram<Message = M>>(
        &self,
        program: &mut P,
        id: WindowId,
        reduced_motion: bool,
        eyedropper_supported: bool,
        high_contrast: bool,
    ) {
        let _ = program.write_document(id, |document| {
            let context = document.context_mut();
            context.set_system_reduced_motion(reduced_motion);
            context.set_eyedropper_supported(eyedropper_supported);
            context.set_high_contrast(high_contrast);
        });
    }

    pub fn resolve_window_theme_with_parent<P: HeadlessProgram<Message = M>>(
        &self,
        program: &P,
        id: WindowId,
        parent: Option<WindowId>,
        role: WindowRole,
        mut parent_of: impl FnMut(WindowId) -> Option<(Option<WindowId>, WindowRole)>,
    ) -> Arc<CompiledTheme> {
        const MAX_PARENT_DEPTH: usize = 8;
        if let Some(theme) = program.theme_for(id) {
            return theme;
        }
        if role == WindowRole::Underlay {
            return program.theme();
        }
        let mut cursor = parent;
        let mut depth = 0usize;
        while let Some(parent_id) = cursor {
            if parent_id == id || depth >= MAX_PARENT_DEPTH {
                break;
            }
            if let Some(theme) = program.theme_for(parent_id) {
                return theme;
            }
            cursor = parent_of(parent_id)
                .filter(|(_, parent_role)| *parent_role != WindowRole::Underlay)
                .and_then(|(grandparent, _)| grandparent);
            depth += 1;
        }
        program.theme()
    }

    pub fn sync_theme<P: HeadlessProgram<Message = M>>(
        &mut self,
        program: &mut P,
        windows: &[(WindowId, Option<WindowId>, WindowRole)],
        mut parent_of: impl FnMut(WindowId) -> Option<(Option<WindowId>, WindowRole)>,
    ) {
        self.installed_theme = program.theme();
        for &(id, parent, role) in windows {
            let theme =
                self.resolve_window_theme_with_parent(program, id, parent, role, &mut parent_of);
            let changed = self
                .window_themes
                .get(&id)
                .is_none_or(|prev| !Arc::ptr_eq(prev, &theme));
            if changed {
                let _ = program.with_document_mut(id, |document| {
                    document.context_mut().set_theme_tokens(Arc::clone(&theme))
                });
                self.window_themes.insert(id, theme);
            }
        }
    }
}
