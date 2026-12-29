//! The one queue every program answer and its consequences go through.
//!
//! Delivering an event makes the program answer with commands, and a command
//! makes the host deliver another event. Handled by calling into each other
//! the two would nest once per answer, and a program and host that keep
//! answering each other would exhaust the stack. Here each of them is a step:
//! the outermost caller runs steps in a loop, and whatever a step causes is
//! put in line instead of being called.
//!
//! What a step causes goes right behind it, ahead of what was waiting. The
//! order is therefore the one nesting would give: `[Close(a), Open(a)]`
//! delivers `Closed` for the old window before the new one opens. Code that
//! needs the answers so far applied continues in [`WindowManager::then`].
//!
//! An outermost call returns with every step done, so code outside a step
//! reads state the program has already answered for. Only an answer more than
//! [`MAX_ROUNDS`] answers deep is set aside for a later turn, whole and in
//! order: an exchange that never ends then shares the loop with input and
//! frames instead of holding it, and nothing the program asked for is lost.

use super::*;

/// Answers to answers that are applied before the outermost call returns.
/// Ordinary chains are one or two long (`Ready` opens a window, whose `Ready`
/// sets its bounds).
const MAX_ROUNDS: u32 = 4;

/// Turns in a row that ended with answers left over before it is reported.
const UNSETTLED_TURNS: u32 = 8;

/// Events and commands kept for that report.
const TRAIL: usize = 12;

type Work<Program> = Box<dyn FnOnce(&mut WindowManager<Program>, &dyn ActiveEventLoop)>;

pub(super) enum Step<Program: RuntimeProgram> {
    /// `target`: the native window the event is about, when it had one.
    Event {
        target: Option<winit::window::WindowId>,
        event: WindowEvent,
    },
    Command(Box<WindowCommand>),
    /// What follows the commands of one update.
    Settle {
        redraw: RuntimeRedraw,
        painting: Option<WindowId>,
    },
    Exit,
    Then(Work<Program>),
}

/// Steps in the order they run, each with the number of program answers that
/// led to it.
pub(super) struct Turn<Step, Answer> {
    running: bool,
    round: u32,
    waiting: VecDeque<(u32, Step)>,
    /// What the running step has caused so far.
    caused: Vec<(u32, Step)>,
    /// Answers set aside for a later turn.
    postponed: VecDeque<Answer>,
}

impl<Step, Answer> Default for Turn<Step, Answer> {
    fn default() -> Self {
        Self {
            running: false,
            round: 0,
            waiting: VecDeque::new(),
            caused: Vec::new(),
            postponed: VecDeque::new(),
        }
    }
}

impl<Step, Answer> Turn<Step, Answer> {
    /// The running step, or the outermost caller, causes `step`.
    fn cause(&mut self, step: Step) {
        self.caused.push((self.round, step));
    }

    /// `step` is part of the program's answer to the running step.
    fn answer(&mut self, step: Step) {
        self.caused.push((self.round + 1, step));
    }

    /// Whether another answer still belongs to this turn.
    fn takes_answers(&self) -> bool {
        self.round < MAX_ROUNDS
    }

    /// Start running steps; `false` when a step is running already and its
    /// caller will get to what was caused.
    fn enter(&mut self) -> bool {
        !std::mem::replace(&mut self.running, true)
    }

    /// The next step to run. `None` ends the run [`Self::enter`] started.
    fn next(&mut self) -> Option<Step> {
        for step in self.caused.drain(..).rev() {
            self.waiting.push_front(step);
        }
        let Some((round, step)) = self.waiting.pop_front() else {
            self.round = 0;
            self.running = false;
            return None;
        };
        self.round = round;
        Some(step)
    }
}

/// The latest events and commands, and how long they have not settled.
#[derive(Default)]
pub(super) struct Trail {
    entries: VecDeque<(&'static str, Option<WindowId>)>,
    turns: u32,
}

impl Trail {
    fn note(&mut self, name: &'static str, id: Option<WindowId>) {
        if self.entries.len() == TRAIL {
            self.entries.pop_front();
        }
        self.entries.push_back((name, id));
    }

    /// One turn ended, `settled` or with answers left over. `true` once per
    /// exchange, when it has gone on long enough to report.
    fn turn_ended(&mut self, settled: bool) -> bool {
        self.turns = if settled {
            0
        } else {
            self.turns.saturating_add(1)
        };
        self.turns == UNSETTLED_TURNS
    }

    /// The window the exchange is about.
    fn window(&self) -> WindowId {
        self.entries
            .iter()
            .rev()
            .find_map(|(_, id)| *id)
            .unwrap_or(WindowId::PRIMARY)
    }
}

impl std::fmt::Display for Trail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (index, (name, id)) in self.entries.iter().enumerate() {
            if index > 0 {
                f.write_str(" > ")?;
            }
            f.write_str(name)?;
            if let Some(id) = id {
                write!(f, "({})", id.0)?;
            }
        }
        Ok(())
    }
}

fn describe_event(event: &WindowEvent) -> (&'static &'static str, WindowId) {
    macro_rules! describe {
        ($($name:ident)*) => {
            match event {
                $(WindowEvent::$name { id, .. } => (&stringify!($name), *id),)*
            }
        };
    }
    describe!(
        FileDialogRejected FileDialogCompleted OpenFailed MousePassthroughChanged
        SkipTaskbarChanged Ready Resized Moved VisibilityChanged FocusChanged
        ReducedMotionChanged HighContrastChanged ReducedTransparencyChanged
        TextScaleChanged PointerPresenceChanged PassthroughPointerObserved
        CloseRequested Closed AppearanceChanged ModeChanged DisplaysChanged
        PopupPlaced PopupDismissed
    )
}

fn describe_command(command: &WindowCommand) -> (&'static &'static str, Option<WindowId>) {
    macro_rules! describe {
        ($($name:ident)*) => {
            match command {
                WindowCommand::Close(id) => (&"Close", Some(*id)),
                WindowCommand::Focus(id) => (&"Focus", Some(*id)),
                WindowCommand::Drag(id) => (&"Drag", Some(*id)),
                WindowCommand::SetApplicationIcon { .. } => (&"SetApplicationIcon", None),
                $(WindowCommand::$name { id, .. } => (&stringify!($name), Some(*id)),)*
            }
        };
    }
    describe!(
        SetMousePassthrough SetMousePassthroughForward Open Move SetTitle SetBounds
        SetFullscreen SetMinimized SetMaximized SetAlwaysOnTop SetContentAspectRatio
        SetNativeWindowControlsVisible SetSkipTaskbar SetIcon SetMenuBar OpenFileDialog
        TakeHeldDrag SetShadow SetContentZoom SetSizeLimits SetMinContentSize
        SetRememberedBounds SetPopupAnchor
    )
}

impl<Program: RuntimeProgram> WindowManager<Program> {
    /// Deliver `event` to the program and apply what it answers. Inside a step
    /// that happens after the step; see [`Self::then`].
    pub(super) fn emit(&mut self, event_loop: &dyn ActiveEventLoop, event: WindowEvent) {
        let (_, id) = describe_event(&event);
        let target = self.window(id).map(|window| window.id());
        self.turn.cause(Step::Event { target, event });
        self.run_steps(event_loop);
    }

    /// Apply what a program hook answered. `painting` is the window whose
    /// frame is being drawn; it needs no further redraw request.
    pub(super) fn apply_update(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        update: RuntimeProgramUpdate,
        painting: Option<WindowId>,
    ) {
        if self.shutting_down {
            return;
        }
        if update.exit
            || !update.window_commands.is_empty()
            || !matches!(update.redraw, RuntimeRedraw::None)
        {
            self.turn_dirty = true;
        }
        if update.exit {
            self.turn.answer(Step::Exit);
        } else if !update.window_commands.is_empty() && !self.turn.takes_answers() {
            self.turn.postponed.push_back(update);
        } else {
            for command in update.window_commands {
                self.turn.answer(Step::Command(Box::new(command)));
            }
            self.turn.answer(Step::Settle {
                redraw: update.redraw,
                painting,
            });
        }
        self.run_steps(event_loop);
    }

    /// Continue once everything caused so far has been handled: at once
    /// outside a step, right behind it inside one. A step that reads window
    /// state after an event, or after input it delivered, does so here.
    /// The program may have closed any window by then, or be exiting.
    pub(super) fn then(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        work: impl FnOnce(&mut Self, &dyn ActiveEventLoop) + 'static,
    ) {
        if self.turn.running {
            self.turn.cause(Step::Then(Box::new(work)));
        } else {
            work(self, event_loop);
        }
    }

    fn run_steps(&mut self, event_loop: &dyn ActiveEventLoop) {
        if !self.turn.enter() {
            return;
        }
        while let Some(step) = self.turn.next() {
            self.run_step(event_loop, step);
        }
        if self.shutting_down {
            self.turn.postponed.clear();
        } else if !self.turn.postponed.is_empty() {
            self.host_work.wake();
        }
    }

    /// Apply the answers earlier turns set aside, ahead of this turn's work
    /// and within its limits.
    pub(super) fn continue_postponed(&mut self, event_loop: &dyn ActiveEventLoop) {
        if self.turn.running || self.turn.postponed.is_empty() {
            return;
        }
        schedule::drain_host_batch(
            || {
                let Some(update) = self.turn.postponed.pop_front() else {
                    return false;
                };
                self.apply_update(event_loop, update, None);
                true
            },
            Instant::now,
        );
        if self.trail.turn_ended(self.turn.postponed.is_empty()) {
            nana_diagnostics::fault!(
                nana_diagnostics::framework::host::WINDOW_EVENTS_UNSETTLED,
                window = self.trail.window().0;
                "{}", self.trail
            );
        }
    }

    fn run_step(&mut self, event_loop: &dyn ActiveEventLoop, step: Step<Program>) {
        match step {
            Step::Event { target, event } => {
                let (name, id) = describe_event(&event);
                // The window went away, or its identity names another one now.
                if target.is_some() && self.window(id).map(|window| window.id()) != target {
                    return;
                }
                self.trail.note(name, Some(id));
                let _activity = nana_diagnostics::stall::activity(name);
                let opened = matches!(
                    event,
                    WindowEvent::Ready { .. } | WindowEvent::OpenFailed { .. }
                );
                let context = self.context_for(id);
                let update = self.program.window_event(event, &context);
                if opened {
                    // The program may have made the window's document just now.
                    self.program.sync_animation_clock(self.driver.clock.epoch());
                }
                self.apply_update(event_loop, update, None);
            }
            Step::Command(command) => {
                if self.shutting_down || event_loop.exiting() {
                    return;
                }
                let (name, id) = describe_command(&command);
                self.trail.note(name, id);
                let _activity = nana_diagnostics::stall::activity(name);
                self.apply_window_command(event_loop, *command);
            }
            Step::Settle { redraw, painting } => {
                if self.shutting_down || event_loop.exiting() {
                    return;
                }
                self.reconcile_browser_lifetimes();
                self.sync_web_surfaces();
                for id in self.known_window_ids() {
                    self.sync_window_output(id);
                }
                for id in windows_to_redraw(redraw, &self.known_window_ids()) {
                    if painting != Some(id) {
                        self.request_redraw(id);
                    }
                }
                if self.request_reactive_redraws(painting) {
                    self.turn_dirty = true;
                }
            }
            Step::Exit => self.exit_host(event_loop),
            Step::Then(work) => work(self, event_loop),
        }
    }

    fn exit_host(&mut self, event_loop: &dyn ActiveEventLoop) {
        if self.shutting_down {
            return;
        }
        self.shutting_down = true;
        self.close_launches();
        self.window_requests.take();
        self.browsers.clear();
        self.web_surfaces.clear();
        self.close_all_file_dialogs();
        self.close_all_color_samplers();
        for id in self.known_window_ids() {
            self.then(event_loop, move |host, event_loop| {
                host.close_window(event_loop, id);
            });
        }
        self.then(event_loop, |host, event_loop| {
            if !host.embedded {
                event_loop.exit();
            }
            host.quit.left();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `turn` to its end; `react` is what each step causes and answers.
    fn run(
        turn: &mut Turn<&'static str, &'static str>,
        mut react: impl FnMut(&'static str, &mut Turn<&'static str, &'static str>),
    ) -> Vec<&'static str> {
        let mut ran = Vec::new();
        assert!(turn.enter());
        while let Some(step) = turn.next() {
            ran.push(step);
            react(step, turn);
        }
        ran
    }

    #[test]
    fn a_commands_consequences_run_before_the_rest_of_its_batch() {
        let mut turn = Turn::default();
        turn.answer("close a");
        turn.answer("open a");
        let ran = run(&mut turn, |step, turn| match step {
            "close a" => {
                turn.cause("closed a");
                turn.cause("last window?");
            }
            "closed a" => turn.answer("focus b"),
            "open a" => turn.cause("ready a"),
            _ => {}
        });
        assert_eq!(
            ran,
            [
                "close a",
                "closed a",
                "focus b",
                "last window?",
                "open a",
                "ready a"
            ]
        );
    }

    #[test]
    fn a_step_never_runs_inside_another() {
        let mut turn = Turn::default();
        turn.cause("event");
        run(&mut turn, |_, turn| assert!(!turn.enter()));
        assert!(turn.enter(), "the run ended with its last step");
    }

    #[test]
    fn an_endless_exchange_is_set_aside_and_goes_on_from_there() {
        let mut turn = Turn::default();
        turn.cause("event");
        for _ in 0..100 {
            let ran = run(&mut turn, |step, turn| match step {
                "event" if turn.takes_answers() => turn.answer("command"),
                "event" => turn.postponed.push_back("command"),
                _ => turn.cause("event"),
            });
            let commands = ran.iter().filter(|step| **step == "command").count();
            assert_eq!(commands, MAX_ROUNDS as usize);
            assert_eq!(turn.postponed.len(), 1, "nothing is lost");
            let answer = turn.postponed.pop_front().unwrap();
            turn.answer(answer);
        }
    }

    #[test]
    fn an_exchange_is_reported_once_with_what_keeps_it_going() {
        let mut trail = Trail::default();
        for _ in 0..TRAIL {
            trail.note("Resized", Some(WindowId(3)));
            trail.note("SetMaximized", Some(WindowId(3)));
        }
        assert_eq!(trail.window(), WindowId(3));
        assert_eq!(trail.entries.len(), TRAIL);
        assert!(
            trail
                .to_string()
                .starts_with("Resized(3) > SetMaximized(3) > Resized(3)")
        );
        let reports = (0..100).filter(|_| trail.turn_ended(false)).count();
        assert_eq!(reports, 1);
        assert!(!trail.turn_ended(true));
        assert!((1..UNSETTLED_TURNS).all(|_| !trail.turn_ended(false)));
        assert!(trail.turn_ended(false), "a new exchange is reported again");
    }
}
