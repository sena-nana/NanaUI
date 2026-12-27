//! The system's quit requests, answered by the program.

use super::*;
use nana_ui_platform::{QuitReason, QuitReply};
use nana_window::{QuitRequests, QuitUnavailable};

/// Where requests come from and answers go.
pub(super) trait QuitSource {
    /// Whether requests are the program's to answer. Says why none would
    /// reach it.
    fn set_handled(&self, handled: bool) -> Option<QuitUnavailable>;
    fn take(&self) -> Option<QuitReason>;
    fn take_called_off(&self) -> bool;
    fn answer(&self, reply: &QuitReply);
}

impl QuitSource for QuitRequests {
    fn set_handled(&self, handled: bool) -> Option<QuitUnavailable> {
        QuitRequests::set_handled(self, handled);
        self.unavailable()
    }
    fn take(&self) -> Option<QuitReason> {
        QuitRequests::take(self)
    }
    fn take_called_off(&self) -> bool {
        QuitRequests::take_called_off(self)
    }
    fn answer(&self, reply: &QuitReply) {
        QuitRequests::answer(self, reply);
    }
}

pub(super) struct QuitFlow<Source = QuitRequests> {
    source: Option<Source>,
    /// Why there is no source.
    refused: Option<QuitUnavailable>,
    /// A program that takes part was told once whether it can.
    checked: bool,
    /// A request the program has not settled yet, with the answer the system
    /// has so far.
    open: Option<Option<QuitReply>>,
}

impl<Source> Default for QuitFlow<Source> {
    fn default() -> Self {
        Self {
            source: None,
            refused: None,
            checked: false,
            open: None,
        }
    }
}

impl QuitFlow {
    /// Watches from the start of the event loop, before there is a program:
    /// the system then ends the process as usual, but the diagnostics session
    /// is closed first, so the next start does not take it for a crash.
    pub(super) fn observe(proxy: &EventLoopProxy) -> Self {
        let proxy = proxy.clone();
        let (source, refused) = match QuitRequests::observe(Arc::new(move || proxy.wake_up())) {
            Ok(source) => (Some(source), None),
            Err(reason) => (None, Some(reason)),
        };
        Self {
            source,
            refused,
            ..Self::default()
        }
    }

    /// See [`QuitRequests::runs_nested`].
    #[cfg(target_os = "windows")]
    pub(super) fn runs_nested(&self) -> bool {
        self.source.as_ref().is_some_and(QuitRequests::runs_nested)
    }
}

impl<Source: QuitSource> QuitFlow<Source> {
    /// Follows whether the program takes part. Returns why it cannot, the
    /// first time it wants to.
    fn sync_handled(&mut self, handled: bool) -> Option<QuitUnavailable> {
        let unavailable = match &self.source {
            Some(source) => source.set_handled(handled),
            None => self.refused.clone(),
        };
        if !handled || std::mem::replace(&mut self.checked, true) {
            return None;
        }
        unavailable
    }

    /// A request that arrived, for the program's `quit_requested`.
    fn take(&mut self) -> Option<QuitReason> {
        let reason = self.source.as_ref()?.take()?;
        self.open = Some(None);
        Some(reason)
    }

    /// Reads the program's answer to the open request, unless the system called
    /// that off: a program done with its work then goes on running. Returns whether the
    /// host exits now; [`Self::left`] tells the system once it has.
    fn settle<Program: RuntimeProgram>(&mut self, program: &Program) -> bool {
        if self.source.as_ref().is_some_and(Source::take_called_off) {
            self.open = None;
        }
        let Some(told) = &mut self.open else {
            return false;
        };
        let reply = program.quit_reply();
        if reply == QuitReply::Proceed {
            return true;
        }
        if told.as_ref() != Some(&reply)
            && let Some(source) = &self.source
        {
            source.answer(&reply);
        }
        self.open = matches!(reply, QuitReply::Later { .. }).then_some(Some(reply));
        false
    }

    /// The host is exiting, whether the system asked for it or not.
    pub(super) fn left(&mut self) {
        self.open = None;
        if let Some(source) = &self.source {
            source.answer(&QuitReply::Proceed);
        }
    }
}

impl<Program: RuntimeProgram> WindowManager<Program> {
    pub(super) fn serve_quit(&mut self, event_loop: &dyn ActiveEventLoop) {
        // An embedding application owns the process and its quit.
        if self.embedded || self.shutting_down || event_loop.exiting() {
            return;
        }
        if let Some(reason) = self.quit.sync_handled(self.program.handles_quit())
            // Elsewhere no system asks, which is no failure.
            && cfg!(target_os = "macos")
        {
            nana_diagnostics::fault!(
                nana_diagnostics::framework::host::QUIT_REQUESTS_UNAVAILABLE;
                "{reason}"
            );
        }
        if let Some(reason) = self.quit.take() {
            let context = self.context();
            let update = self.program.quit_requested(reason, &context);
            self.apply_update(event_loop, update, None);
        }
        if !self.shutting_down && !event_loop.exiting() && self.quit.settle(&self.program) {
            self.apply_update(event_loop, RuntimeProgramUpdate::exit(), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_headless::RuntimeDocument;
    use nana_ui_headless::document_access::DocumentAccessError;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct System {
        asks: RefCell<VecDeque<QuitReason>>,
        told: RefCell<Vec<QuitReply>>,
        called_off: Cell<bool>,
        handled: Cell<bool>,
        replaced: bool,
    }

    impl QuitSource for System {
        fn set_handled(&self, handled: bool) -> Option<QuitUnavailable> {
            self.handled.set(handled);
            self.replaced
                .then(|| QuitUnavailable::new("the application has its own delegate"))
        }
        fn take(&self) -> Option<QuitReason> {
            self.asks.borrow_mut().pop_front()
        }
        fn take_called_off(&self) -> bool {
            self.called_off.take()
        }
        fn answer(&self, reply: &QuitReply) {
            self.told.borrow_mut().push(reply.clone());
        }
    }

    struct Saver {
        reply: QuitReply,
    }

    impl RuntimeProgram for Saver {
        type Message = ();
        type Error = String;
        fn initialize(_: &RuntimeProgramContext<()>) -> Result<(Self, Vec<()>), String> {
            unreachable!("constructed directly")
        }
        fn with_document<R>(
            &self,
            _: WindowId,
            _: impl FnOnce(&RuntimeDocument) -> R,
        ) -> Result<Option<R>, DocumentAccessError> {
            Ok(None)
        }
        fn with_document_mut<R>(
            &mut self,
            _: WindowId,
            _: impl FnOnce(&mut RuntimeDocument) -> R,
        ) -> Result<Option<R>, DocumentAccessError> {
            Ok(None)
        }
        fn update(&mut self, (): (), _: &RuntimeProgramContext<()>) -> RuntimeProgramUpdate {
            RuntimeProgramUpdate::default()
        }
        fn quit_reply(&self) -> QuitReply {
            self.reply.clone()
        }
    }

    fn asked(reason: QuitReason) -> QuitFlow<System> {
        let mut flow = QuitFlow {
            source: Some(System::default()),
            ..QuitFlow::default()
        };
        ask(&mut flow, reason);
        flow
    }

    fn ask(flow: &mut QuitFlow<System>, reason: QuitReason) {
        let source = flow.source.as_ref().unwrap();
        source.asks.borrow_mut().push_back(reason);
        assert_eq!(flow.take(), Some(reason));
        assert_eq!(flow.take(), None);
    }

    fn told(flow: &QuitFlow<System>) -> Vec<QuitReply> {
        flow.source.as_ref().unwrap().told.borrow().clone()
    }

    fn later(reason: &str) -> QuitReply {
        QuitReply::Later {
            reason: reason.into(),
        }
    }

    #[test]
    fn work_finished_later_ends_in_an_exit() {
        let mut program = Saver {
            reply: later("saving"),
        };
        let mut flow = asked(QuitReason::SessionEnd);
        assert!(!flow.settle(&program));
        assert!(!flow.settle(&program));
        assert_eq!(told(&flow), [later("saving")], "told once");
        program.reply = later("closing");
        assert!(!flow.settle(&program));
        program.reply = QuitReply::Proceed;
        assert!(flow.settle(&program));
        flow.left();
        assert_eq!(
            told(&flow),
            [later("saving"), later("closing"), QuitReply::Proceed]
        );
        assert!(!flow.settle(&program), "settled");
    }

    /// A program that finishes through its own exit never answers `Proceed`.
    #[test]
    fn an_exit_of_the_programs_own_answers_the_open_request() {
        let program = Saver {
            reply: later("saving"),
        };
        let mut flow = asked(QuitReason::SessionEnd);
        flow.settle(&program);
        flow.left();
        assert_eq!(told(&flow).last(), Some(&QuitReply::Proceed));
    }

    #[test]
    fn a_cancelled_quit_is_closed_and_the_next_one_is_new() {
        let cancel = QuitReply::Cancel {
            reason: "unsaved".into(),
        };
        let mut program = Saver {
            reply: cancel.clone(),
        };
        let mut flow = asked(QuitReason::User);
        assert!(!flow.settle(&program));
        program.reply = QuitReply::Proceed;
        assert!(!flow.settle(&program), "nothing is open any more");

        program.reply = cancel.clone();
        ask(&mut flow, QuitReason::SessionEnd);
        assert!(!flow.settle(&program));
        assert_eq!(told(&flow), [cancel.clone(), cancel]);

        program.reply = QuitReply::Proceed;
        ask(&mut flow, QuitReason::User);
        assert!(flow.settle(&program));
    }

    #[test]
    fn a_program_goes_on_when_the_session_end_it_works_on_is_called_off() {
        let mut program = Saver {
            reply: later("saving"),
        };
        let mut flow = asked(QuitReason::SessionEnd);
        assert!(!flow.settle(&program));
        flow.source.as_ref().unwrap().called_off.set(true);
        program.reply = QuitReply::Proceed;
        assert!(!flow.settle(&program));
        assert!(!flow.settle(&program), "nothing is open any more");
        assert_eq!(told(&flow), [later("saving")]);

        ask(&mut flow, QuitReason::SessionEnd);
        assert!(flow.settle(&program));
    }

    /// The system hears the answer to a session end that joins a user quit
    /// the program is still working on.
    #[test]
    fn a_second_request_is_answered_even_when_the_answer_did_not_change() {
        let program = Saver {
            reply: later("saving"),
        };
        let mut flow = asked(QuitReason::User);
        flow.settle(&program);
        ask(&mut flow, QuitReason::SessionEnd);
        flow.settle(&program);
        assert_eq!(told(&flow).len(), 2);
    }

    /// Watching from the start asks nothing of a program that takes no part,
    /// and one that does hears once why it cannot.
    #[test]
    fn a_program_is_followed_into_taking_part() {
        let mut flow = QuitFlow {
            source: Some(System::default()),
            ..QuitFlow::default()
        };
        assert_eq!(flow.sync_handled(false), None);
        assert!(!flow.source.as_ref().unwrap().handled.get());
        assert_eq!(flow.sync_handled(true), None);
        assert!(flow.source.as_ref().unwrap().handled.get());

        let mut replaced = QuitFlow {
            source: Some(System {
                replaced: true,
                ..System::default()
            }),
            ..QuitFlow::default()
        };
        let mut refused = QuitFlow::<System> {
            refused: Some(QuitUnavailable::new("not on the main thread")),
            ..QuitFlow::default()
        };
        for flow in [&mut replaced, &mut refused] {
            assert_eq!(flow.sync_handled(false), None);
            assert!(flow.sync_handled(true).is_some());
            assert_eq!(flow.sync_handled(true), None);
        }
    }

    #[test]
    fn a_program_takes_no_part_unless_it_says_so() {
        struct Plain;
        impl crate::ApplicationState for Plain {
            type Message = ();
            type Error = String;
            fn initialize(_: &RuntimeProgramContext<()>) -> Result<Self, String> {
                Ok(Self)
            }
            fn build(
                &mut self,
                _: &mut crate::ApplicationWindow,
                _: &RuntimeProgramContext<()>,
            ) -> Result<(), String> {
                Ok(())
            }
        }
        let program = Saver {
            reply: later("saving"),
        };
        assert!(!program.handles_quit());
        assert!(!crate::ApplicationState::handles_quit(&Plain));
        assert_eq!(
            crate::ApplicationState::quit_reply(&Plain),
            QuitReply::Proceed
        );
        assert!(!QuitFlow::<System>::default().settle(&program));
    }
}
