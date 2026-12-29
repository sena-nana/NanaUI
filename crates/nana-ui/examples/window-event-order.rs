//! Self-verifying probe of what a program may do from inside a window hook.
//!
//! A hook answers an event with window commands, and a command reports back
//! as another event. Each stage checks one consequence: the order the events
//! arrive in, closing or opening windows from a hook, and two hooks that
//! answer each other without end, which must neither exhaust the stack nor
//! keep the application's own messages waiting.
use nana_ui::runtime::{DocumentId, RuntimeDocument, Stack, Text, view::widget};
use nana_ui::{
    DocumentAccessError, RuntimeProgram, RuntimeProgramContext, RuntimeProgramUpdate,
    WindowDescriptor, WindowLevel, run_runtime,
};
use nana_ui_platform::{WindowEvent, WindowId, WindowRole, host::WindowCommand};
use std::{collections::BTreeMap, convert::Infallible, sync::Mutex, time::Duration};

const MAIN: WindowId = WindowId::PRIMARY;
const CARD: WindowId = WindowId(11);
const BRIEF: WindowId = WindowId(12);
const LATE: WindowId = WindowId(13);

/// Answers in the endless exchange: enough that nesting them overflows any
/// main thread stack.
const EXCHANGES: u32 = 20_000;

static PASSED: Mutex<bool> = Mutex::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Reopen,
    CloseInReady,
    OpenInModeChanged,
    Exchange,
    ExitInClosed,
}

enum Message {
    Begin(Stage),
    Tick,
}

struct Probe {
    documents: BTreeMap<WindowId, RuntimeDocument>,
    stage: Stage,
    /// What the hooks heard since the stage began.
    heard: Vec<(WindowId, &'static str)>,
    levels: BTreeMap<WindowId, WindowLevel>,
    exchanges: u32,
    ticks_during_exchange: u32,
}

fn document(label: &'static str) -> RuntimeDocument {
    let id = DocumentId::new(1).unwrap();
    let mut document = RuntimeDocument::new(id);
    document
        .context_mut()
        .mount_view_root(id, move || {
            widget(Stack::fill_column(12.0)).children(widget(Text::new(label)))
        })
        .unwrap();
    document
}

fn card(title: &str) -> WindowDescriptor {
    let mut settings = WindowDescriptor::new(title).initial_size(240.0, 160.0);
    settings.parent = Some(MAIN);
    settings.role = WindowRole::Tool;
    settings.focus_on_show = false;
    settings
}

fn open(id: WindowId) -> WindowCommand {
    WindowCommand::Open {
        id,
        settings: card("NanaUI event order card"),
    }
}

fn answer(window_commands: Vec<WindowCommand>) -> RuntimeProgramUpdate {
    RuntimeProgramUpdate {
        window_commands,
        ..RuntimeProgramUpdate::default()
    }
}

impl Probe {
    /// The events of `kinds`, in the order they were heard.
    fn order(&self, kinds: &[&str]) -> Vec<(WindowId, &'static str)> {
        self.heard
            .iter()
            .copied()
            .filter(|(_, kind)| kinds.contains(kind))
            .collect()
    }

    fn begin(&mut self, stage: Stage) -> RuntimeProgramUpdate {
        self.check_previous(stage);
        println!("{stage:?}");
        self.stage = stage;
        self.heard.clear();
        match stage {
            Stage::Reopen => answer(vec![open(CARD), WindowCommand::Close(CARD), open(CARD)]),
            Stage::CloseInReady => answer(vec![open(BRIEF)]),
            Stage::OpenInModeChanged => answer(vec![WindowCommand::SetAlwaysOnTop {
                id: MAIN,
                always_on_top: true,
            }]),
            Stage::Exchange => answer(vec![WindowCommand::SetSkipTaskbar {
                id: CARD,
                skip_taskbar: true,
            }]),
            Stage::ExitInClosed => answer(vec![WindowCommand::Close(BRIEF), open(BRIEF)]),
        }
    }

    fn check_previous(&self, next: Stage) {
        match next {
            Stage::Reopen => {}
            Stage::CloseInReady => assert_eq!(
                self.order(&["ready", "closed"]),
                [(CARD, "ready"), (CARD, "closed"), (CARD, "ready")],
                "a window is reported closed before it opens again"
            ),
            Stage::OpenInModeChanged => {
                let brief: Vec<_> = self
                    .heard
                    .iter()
                    .filter(|(id, _)| *id == BRIEF)
                    .map(|(_, kind)| *kind)
                    .collect();
                assert_eq!(brief.first(), Some(&"ready"));
                assert_eq!(
                    brief.last(),
                    Some(&"closed"),
                    "nothing follows Closed: {brief:?}"
                );
            }
            Stage::Exchange => {
                for id in [MAIN, CARD, LATE] {
                    assert_eq!(
                        self.levels.get(&id),
                        Some(&WindowLevel::AlwaysOnTop),
                        "{id:?} follows the main window's level"
                    );
                }
            }
            Stage::ExitInClosed => {
                assert_eq!(self.exchanges, EXCHANGES, "no answer was dropped");
                assert!(
                    self.ticks_during_exchange > 0,
                    "messages wait for an exchange that does not end"
                );
            }
        }
    }
}

impl RuntimeProgram for Probe {
    type Message = Message;
    type Error = Infallible;

    fn initialize(
        context: &RuntimeProgramContext<Message>,
    ) -> Result<(Self, Vec<Message>), Infallible> {
        let context = context.clone();
        std::thread::spawn(move || {
            let settle = Duration::from_millis(400);
            for stage in [
                Stage::Reopen,
                Stage::CloseInReady,
                Stage::OpenInModeChanged,
                Stage::Exchange,
            ] {
                std::thread::sleep(settle);
                context.dispatch(Message::Begin(stage));
            }
            // `Exchange` ends by itself; its last answer begins the next stage.
            loop {
                std::thread::sleep(Duration::from_millis(5));
                context.dispatch(Message::Tick);
            }
        });
        Ok((
            Self {
                documents: BTreeMap::from([(MAIN, document("Main"))]),
                stage: Stage::Reopen,
                heard: Vec::new(),
                levels: BTreeMap::new(),
                exchanges: 0,
                ticks_during_exchange: 0,
            },
            Vec::new(),
        ))
    }

    fn with_document<R>(
        &self,
        id: WindowId,
        f: impl FnOnce(&RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        Ok(self.documents.get(&id).map(f))
    }

    fn with_document_mut<R>(
        &mut self,
        id: WindowId,
        f: impl FnOnce(&mut RuntimeDocument) -> R,
    ) -> Result<Option<R>, DocumentAccessError> {
        // A document belongs to the window from its creation on.
        let document = self.documents.entry(id).or_insert_with(|| document("Card"));
        Ok(Some(f(document)))
    }

    fn update(
        &mut self,
        message: Message,
        _: &RuntimeProgramContext<Message>,
    ) -> RuntimeProgramUpdate {
        match message {
            Message::Begin(stage) => self.begin(stage),
            Message::Tick if self.stage == Stage::Exchange => {
                if self.exchanges < EXCHANGES {
                    self.ticks_during_exchange += 1;
                    RuntimeProgramUpdate::default()
                } else {
                    self.begin(Stage::ExitInClosed)
                }
            }
            Message::Tick => RuntimeProgramUpdate::default(),
        }
    }

    fn window_event(
        &mut self,
        event: WindowEvent,
        _: &RuntimeProgramContext<Message>,
    ) -> RuntimeProgramUpdate {
        match event {
            WindowEvent::Ready { id, .. } => {
                self.heard.push((id, "ready"));
                if id == BRIEF {
                    return answer(vec![WindowCommand::Close(BRIEF)]);
                }
            }
            WindowEvent::Closed { id } => {
                self.heard.push((id, "closed"));
                self.documents.remove(&id);
                self.levels.remove(&id);
                if self.stage == Stage::ExitInClosed && id == BRIEF {
                    return RuntimeProgramUpdate::exit();
                }
                if self.stage == Stage::ExitInClosed
                    && [MAIN, CARD, LATE]
                        .iter()
                        .all(|id| self.heard.contains(&(*id, "closed")))
                {
                    *PASSED.lock().unwrap() = true;
                }
            }
            WindowEvent::ModeChanged { id, mode } => {
                self.heard.push((id, "mode"));
                self.levels.insert(id, mode.level);
                if self.stage == Stage::OpenInModeChanged && id == MAIN {
                    return answer(vec![open(LATE)]);
                }
            }
            // The host answers this request every time, so the two never stop.
            WindowEvent::SkipTaskbarChanged { id, .. }
                if self.stage == Stage::Exchange && self.exchanges < EXCHANGES =>
            {
                self.exchanges += 1;
                return answer(vec![WindowCommand::SetSkipTaskbar {
                    id,
                    skip_taskbar: self.exchanges.is_multiple_of(2),
                }]);
            }
            WindowEvent::OpenFailed { id, error } => panic!("{id:?}: {error}"),
            _ => {}
        }
        RuntimeProgramUpdate::default()
    }
}

/// The endless exchange is reported once, naming what keeps it going.
fn check_report(logs: &std::path::Path) {
    use nana_ui::diagnostics::nlog::{self, Entry};
    let log = std::fs::read_dir(logs)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "nlog"))
        .expect("a session log");
    let file = nlog::read_file(&log).unwrap();
    let reports: Vec<_> = file
        .entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Fault { key, message, .. }
                if file.event_name(*key) == Some("host.window_events_unsettled") =>
            {
                message.clone()
            }
            _ => None,
        })
        .collect();
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(
        reports[0].contains("SkipTaskbarChanged(11) > SetSkipTaskbar(11)"),
        "{}",
        reports[0]
    );
}

fn main() {
    let dir = std::env::temp_dir().join(format!("nana-event-order-{}", std::process::id()));
    let guard = nana_ui::diagnostics::install(
        nana_ui::DiagnosticsConfig {
            persist: nana_ui::PersistMode::Essential,
            ..nana_ui::DiagnosticsConfig::default()
        },
        nana_ui::diagnostics::SessionMetadata::new("dev.nana.event-order", "Event order", "1"),
        nana_ui::diagnostics::DiagnosticsPaths::new(dir.join("logs"), dir.join("crash")),
    )
    .unwrap();
    run_runtime::<Probe>(WindowDescriptor::new("NanaUI event order").initial_size(480.0, 320.0))
        .unwrap();
    assert!(
        *PASSED.lock().unwrap(),
        "every open window is reported closed when a hook exits"
    );
    drop(guard);
    check_report(&dir.join("logs"));
    let _ = std::fs::remove_dir_all(&dir);
    println!(
        "Window event order passed: {EXCHANGES} answers, reopen, close in Ready, open in ModeChanged, exit in Closed."
    );
}
