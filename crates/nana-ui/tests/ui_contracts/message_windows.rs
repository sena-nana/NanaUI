//! A message sent from a `RuntimeProgramContext` is applied in the context of
//! that context's window: from a clone on another thread, from a task, and
//! after the window has closed.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use nana_ui::headless::{HeadlessOptions, HeadlessRuntime, headless_geometry};
use nana_ui::runtime::{DocumentId, RuntimeDocument, Task};
use nana_ui::{
    DocumentAccessError, RuntimeProgram, RuntimeProgramContext, RuntimeProgramUpdate,
    WindowDescriptor,
};
use nana_ui_platform::WindowId;

/// Every message, the window it was applied for, and whether that window had
/// a document then.
struct Mail {
    documents: BTreeMap<WindowId, RuntimeDocument>,
    applied: Vec<(&'static str, WindowId, bool)>,
    bound: Vec<WindowId>,
}

impl RuntimeProgram for Mail {
    type Message = &'static str;
    type Error = String;

    fn initialize(
        context: &RuntimeProgramContext<&'static str>,
    ) -> Result<(Self, Vec<&'static str>), String> {
        let mut program = Self {
            documents: BTreeMap::new(),
            applied: Vec::new(),
            bound: Vec::new(),
        };
        program.initialize_window(context.window_id(), context)?;
        Ok((program, vec!["startup"]))
    }

    fn initialize_window(
        &mut self,
        id: WindowId,
        _context: &RuntimeProgramContext<&'static str>,
    ) -> Result<(), String> {
        let document = DocumentId::new(self.documents.len() as u64 + 1).ok_or("document id")?;
        self.documents.insert(id, RuntimeDocument::new(document));
        Ok(())
    }

    fn discard_window(&mut self, id: WindowId) {
        self.documents.remove(&id);
    }

    fn window_event(
        &mut self,
        event: nana_ui_platform::WindowEvent,
        _context: &RuntimeProgramContext<&'static str>,
    ) -> RuntimeProgramUpdate {
        if let nana_ui_platform::WindowEvent::Closed { id } = event {
            self.documents.remove(&id);
        }
        RuntimeProgramUpdate::default()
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
        Ok(self.documents.get_mut(&id).map(f))
    }

    fn update(
        &mut self,
        message: &'static str,
        context: &RuntimeProgramContext<&'static str>,
    ) -> RuntimeProgramUpdate {
        let window = context.window_id();
        self.applied
            .push((message, window, self.documents.contains_key(&window)));
        RuntimeProgramUpdate::redraw(window)
    }

    fn bind_window(
        &mut self,
        id: WindowId,
        _context: &RuntimeProgramContext<&'static str>,
    ) -> RuntimeProgramUpdate {
        self.bound.push(id);
        RuntimeProgramUpdate::default()
    }
}

/// A host with its primary window and a second one, both settled.
fn two_windows() -> (HeadlessRuntime<Mail>, WindowId) {
    let mut host = HeadlessRuntime::<Mail>::new(
        super::headless_cursor::gpu_context(),
        WindowDescriptor::new("First"),
        headless_geometry((320.0, 240.0), 1.0),
        HeadlessOptions::default(),
    )
    .expect("initialize headless runtime");
    let mut opened = host
        .context_for(WindowId::PRIMARY)
        .windows()
        .create_window(WindowDescriptor::new("Second"));
    host.turn();
    let second = opened.try_take().expect("opened").expect("window").id();
    host.turn();
    assert_eq!(
        std::mem::take(&mut host.program_mut().applied),
        [("startup", WindowId::PRIMARY, true)]
    );
    host.program_mut().bound.clear();
    (host, second)
}

fn turns_until_applied(host: &mut HeadlessRuntime<Mail>, count: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while host.program().applied.len() < count {
        assert!(Instant::now() < deadline, "messages were not applied");
        host.turn();
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn messages_of_two_windows_are_applied_for_their_own_window_in_sending_order() {
    let (mut host, second) = two_windows();
    let primary = WindowId::PRIMARY;
    let (of_first, of_second) = (host.context_for(primary), host.context_for(second));
    // Sent from a thread, as a service or a timer that kept a clone does.
    std::thread::spawn(move || {
        of_second.dispatch("a");
        of_first.dispatch("b");
        of_second.clone().dispatch("c");
    })
    .join()
    .unwrap();
    host.turn();
    assert_eq!(
        host.program().applied,
        [
            ("a", second, true),
            ("b", primary, true),
            ("c", second, true)
        ]
    );
    // The windows that got a message are the ones bound again.
    let mut bound = host.program().bound.clone();
    bound.sort();
    assert_eq!(bound, [primary, second]);
}

#[test]
fn a_task_answers_the_window_that_ran_it() {
    let (mut host, second) = two_windows();
    host.context_for(second)
        .run_task(Task::new(async { "done" }))
        .expect("task queue");
    turns_until_applied(&mut host, 1);
    assert_eq!(host.program().applied, [("done", second, true)]);
    assert_eq!(host.program().bound, [second]);
}

#[test]
fn a_message_of_a_closed_window_still_reaches_the_program_without_a_document() {
    let (mut host, second) = two_windows();
    let context = host.context_for(second);
    let _closing = context.window().close();
    host.turn();
    assert!(host.window(second).is_none());
    context.dispatch("late");
    context
        .run_task(Task::new(async { "later" }))
        .expect("task queue");
    turns_until_applied(&mut host, 2);
    assert_eq!(
        host.program().applied,
        [("late", second, false), ("later", second, false)]
    );
    assert_eq!(host.program().bound, []);
}
