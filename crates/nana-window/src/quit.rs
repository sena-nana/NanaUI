//! The system asking the application to quit, held until the application
//! answers.
//!
//! - macOS: `applicationShouldTerminate:`, which ⌘Q, the application menu,
//!   the Dock, other applications and the end of the session all reach. A quit
//!   the user asked for is refused there and taken over: the application then
//!   leaves through its own event loop, as when its window is closed. While
//!   AppKit waits for a later reply it runs a loop of its own in which the
//!   application does not respond to the user: ⌘Q does nothing and another
//!   quit event does not interrupt the wait, though code that calls
//!   `terminate:` ends the process at once, without asking. So only the end
//!   of the session, which has to hear the outcome, is answered
//!   `NSTerminateLater`.
//! - Windows: `WM_QUERYENDSESSION` and `WM_ENDSESSION`. The window procedure
//!   has to return the answer, so it dispatches messages until there is one,
//!   for less time than the system waits before it calls a window hung.
//! - Elsewhere the application is not told ahead.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use nana_ui_platform::{QuitReason, QuitReply};

/// Why quit requests cannot be observed here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuitUnavailable(&'static str);

impl QuitUnavailable {
    #[doc(hidden)]
    pub const fn new(reason: &'static str) -> Self {
        Self(reason)
    }
}

impl std::fmt::Display for QuitUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "quit requests unavailable: {}", self.0)
    }
}

impl std::error::Error for QuitUnavailable {}

/// What the platform side does with a request it just received.
#[cfg_attr(
    not(any(target_os = "macos", target_os = "windows", test)),
    allow(dead_code)
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// The application takes no part: the system goes on.
    Pass,
    /// The application quits by itself, or not; the system stops here.
    TakenOver,
    /// The system waits for the answer.
    Held,
}

/// Requests and answers, apart from how a platform delivers them.
#[derive(Default)]
struct Gate {
    handled: Cell<bool>,
    /// The application is leaving: nothing is left to ask.
    left: Cell<bool>,
    /// Not taken by the host yet.
    asked: Cell<Option<QuitReason>>,
    /// The system waits for this session end to be answered.
    waiting: Cell<bool>,
    /// The session goes on after all, and the host does not know yet.
    called_off: Cell<bool>,
    /// What the application is still doing, or why it refused.
    reason: RefCell<String>,
}

impl Gate {
    #[cfg_attr(
        not(any(target_os = "macos", target_os = "windows", test)),
        allow(dead_code)
    )]
    fn ask(&self, reason: QuitReason) -> Ask {
        if !self.handled.get() {
            return Ask::Pass;
        }
        let ending = reason == QuitReason::SessionEnd;
        if self.left.get() {
            return if ending { Ask::Pass } else { Ask::TakenOver };
        }
        // A session end not taken yet stays one: it is the stricter request.
        if ending || self.asked.get().is_none() {
            self.asked.set(Some(reason));
        }
        if ending {
            self.waiting.set(true);
            self.called_off.set(false);
            Ask::Held
        } else {
            Ask::TakenOver
        }
    }

    /// Records the answer; `Some` settles a system that was waiting.
    fn answer(&self, reply: &QuitReply) -> Option<bool> {
        let quits = match reply {
            QuitReply::Later { reason } => {
                self.reason.borrow_mut().clone_from(reason);
                return None;
            }
            QuitReply::Cancel { reason } => {
                self.reason.borrow_mut().clone_from(reason);
                false
            }
            _ => {
                self.left.set(true);
                true
            }
        };
        self.waiting.replace(false).then_some(quits)
    }

    /// The system no longer waits, because the session goes on.
    #[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
    fn call_off(&self) {
        if self.waiting.replace(false) {
            self.asked.set(None);
            self.called_off.set(true);
        }
    }
}

struct Shared {
    gate: Gate,
    #[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
    wake: Arc<dyn Fn() + Send + Sync>,
    #[cfg(target_os = "windows")]
    session: windows::Session,
}

/// Receives the system's quit requests for this process. Lives on the event
/// loop's thread; dropping it gives the system its usual behaviour back.
pub struct QuitRequests {
    shared: Rc<Shared>,
    #[cfg(target_os = "macos")]
    delegate: macos::Installed,
}

impl QuitRequests {
    /// Starts watching. Requests are left to the system until
    /// [`Self::set_handled`]; either way the installed diagnostics session is
    /// closed when the system ends the process. `wake` runs on this thread
    /// when a request arrives and must bring the event loop round to
    /// [`Self::take`].
    pub fn observe(wake: Arc<dyn Fn() + Send + Sync>) -> Result<Self, QuitUnavailable> {
        let shared = Rc::new(Shared {
            gate: Gate::default(),
            wake,
            #[cfg(target_os = "windows")]
            session: windows::Session::default(),
        });
        #[cfg(target_os = "macos")]
        {
            Ok(Self {
                delegate: macos::install(&shared)?,
                shared,
            })
        }
        #[cfg(target_os = "windows")]
        {
            windows::install(&shared);
            Ok(Self { shared })
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = shared;
            Err(QuitUnavailable(
                "this platform ends the application without asking it",
            ))
        }
    }

    /// Whether requests wait for an answer or are left to the system (the
    /// default).
    pub fn set_handled(&self, handled: bool) {
        self.shared.gate.handled.set(handled);
    }

    /// Why requests no longer arrive: the application put its own delegate in
    /// place after [`Self::observe`].
    pub fn unavailable(&self) -> Option<QuitUnavailable> {
        #[cfg(target_os = "macos")]
        {
            (!self.delegate.in_place()).then_some(macos::OWN_DELEGATE)
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    /// The request that arrived since the last call.
    pub fn take(&self) -> Option<QuitReason> {
        self.shared.gate.asked.take()
    }

    /// Whether the session end taken last was called off since the last call:
    /// nothing is left to answer.
    pub fn take_called_off(&self) -> bool {
        self.shared.gate.called_off.take()
    }

    /// Passes the application's answer on. After `Later`, answer again once
    /// it changes. `Proceed` says the application is leaving.
    pub fn answer(&self, reply: &QuitReply) {
        let settled = self.shared.gate.answer(reply);
        #[cfg(target_os = "macos")]
        if let Some(quits) = settled {
            macos::reply(quits);
        }
        // The window procedure that asked is waiting on the gate.
        #[cfg(not(target_os = "macos"))]
        let _ = settled;
        #[cfg(target_os = "windows")]
        windows::show_reason(&self.shared, reply);
    }

    /// Whether the event loop is being run from inside a system message that
    /// waits for the answer, so that its usual end of turn does not come.
    pub fn runs_nested(&self) -> bool {
        #[cfg(target_os = "windows")]
        {
            self.shared.session.pumping()
        }
        #[cfg(not(target_os = "windows"))]
        {
            false
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) use windows::session_message;

/// The system ends the process from here on, and `main` does not return:
/// what the diagnostics session still holds is written now.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn close_diagnostics() {
    if let Some(diagnostics) = nana_diagnostics::global() {
        diagnostics.shutdown();
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::rc::{Rc, Weak};

    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_app_kit::{NSApplication, NSApplicationDelegate, NSApplicationTerminateReply};
    use objc2_foundation::{
        NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSObject, NSObjectProtocol,
    };

    use super::{Ask, QuitReason, QuitUnavailable, Shared};

    /// `kAEQuitReason`: loginwindow attaches it to the quit event it sends
    /// for a log out, restart or shut down, and nobody else does.
    const QUIT_REASON: u32 = u32::from_be_bytes(*b"why?");

    define_class!(
        // SAFETY: `NSObject` has no subclassing requirements, and the class
        // does not implement `Drop`.
        #[unsafe(super(NSObject))]
        #[name = "NanaApplicationDelegate"]
        #[thread_kind = MainThreadOnly]
        #[ivars = Weak<Shared>]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl NSApplicationDelegate for Delegate {
            #[unsafe(method(applicationShouldTerminate:))]
            fn should_terminate(&self, _app: &NSApplication) -> NSApplicationTerminateReply {
                let event = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent();
                let Some(shared) = self.ivars().upgrade() else {
                    return NSApplicationTerminateReply::TerminateNow;
                };
                let ask = shared.gate.ask(reason(event.as_deref()));
                if ask != Ask::Pass {
                    (shared.wake)();
                }
                match ask {
                    Ask::Pass => NSApplicationTerminateReply::TerminateNow,
                    Ask::TakenOver => NSApplicationTerminateReply::TerminateCancel,
                    Ask::Held => NSApplicationTerminateReply::TerminateLater,
                }
            }

            #[unsafe(method(applicationWillTerminate:))]
            fn will_terminate(&self, _notification: &NSNotification) {
                super::close_diagnostics();
            }
        }
    );

    /// The application's delegate, which it only refers to weakly.
    pub(super) struct Installed(Retained<Delegate>);

    impl Installed {
        pub(super) fn in_place(&self) -> bool {
            let ours: &ProtocolObject<dyn NSApplicationDelegate> =
                ProtocolObject::from_ref(&*self.0);
            NSApplication::sharedApplication(self.0.mtm())
                .delegate()
                .is_some_and(|current| std::ptr::eq(&*current, ours))
        }
    }

    impl Drop for Installed {
        fn drop(&mut self) {
            if self.in_place() {
                NSApplication::sharedApplication(self.0.mtm()).setDelegate(None);
            }
        }
    }

    pub(super) const OWN_DELEGATE: QuitUnavailable =
        QuitUnavailable("the application has its own delegate");

    pub(super) fn install(shared: &Rc<Shared>) -> Result<Installed, QuitUnavailable> {
        let Some(mtm) = MainThreadMarker::new() else {
            return Err(QuitUnavailable("not on the main thread"));
        };
        let app = NSApplication::sharedApplication(mtm);
        // One delegate per application: one the consumer set answers itself.
        if app.delegate().is_some() {
            return Err(OWN_DELEGATE);
        }
        let delegate = Delegate::alloc(mtm).set_ivars(Rc::downgrade(shared));
        // SAFETY: `NSObject`'s designated initializer.
        let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
        app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        Ok(Installed(delegate))
    }

    pub(super) fn reply(quits: bool) {
        if let Some(mtm) = MainThreadMarker::new() {
            // Only marks the answer: AppKit acts on it once its waiting loop
            // comes round, never inside this call.
            NSApplication::sharedApplication(mtm).replyToApplicationShouldTerminate(quits);
        }
    }

    pub(super) fn reason(event: Option<&NSAppleEventDescriptor>) -> QuitReason {
        // SAFETY: an accessor returning an autoreleased descriptor or nil.
        // The typed binding needs all of CoreServices for its `OSType`.
        let why: Option<Retained<NSAppleEventDescriptor>> = event.and_then(|event| unsafe {
            msg_send![event, attributeDescriptorForKeyword: QUIT_REASON]
        });
        if why.is_some() {
            QuitReason::SessionEnd
        } else {
            QuitReason::User
        }
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use std::cell::{Cell, RefCell};
    use std::rc::{Rc, Weak};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
        PeekMessageW, PostQuitMessage, QS_ALLINPUT, TranslateMessage, WM_ENDSESSION,
        WM_QUERYENDSESSION, WM_QUIT,
    };
    use windows::core::HSTRING;

    use super::{Ask, QuitReason, QuitReply, Shared};

    /// Windows calls a window hung, and offers to end it, after 5 s.
    const WAIT: Duration = Duration::from_secs(4);
    /// How often the event loop gets to run its own deadlines meanwhile, as
    /// during a native move or resize.
    const WAKE: Duration = Duration::from_millis(16);

    #[derive(Default)]
    pub(super) struct Session {
        pumping: Cell<bool>,
        /// The window that carries the reason Windows shows.
        window: Cell<Option<HWND>>,
        /// Every window is told that the session ends; they share one wait.
        ends_at: Cell<Option<Instant>>,
    }

    impl Session {
        pub(super) fn pumping(&self) -> bool {
            self.pumping.get()
        }
    }

    thread_local! {
        static CURRENT: RefCell<Weak<Shared>> = const { RefCell::new(Weak::new()) };
    }

    pub(super) fn install(shared: &Rc<Shared>) {
        CURRENT.with(|current| *current.borrow_mut() = Rc::downgrade(shared));
    }

    /// The reason stands while Windows may be showing it: from the first
    /// `Later` or `Cancel` until the shutdown is called off.
    pub(super) fn show_reason(shared: &Shared, reply: &QuitReply) {
        let (QuitReply::Later { reason } | QuitReply::Cancel { reason }) = reply else {
            return;
        };
        if let Some(window) = shared.session.window.get() {
            // SAFETY: a window of this thread; a stale handle only fails.
            unsafe {
                let _ = ShutdownBlockReasonCreate(window, &HSTRING::from(reason.as_str()));
            }
        }
    }

    /// `None` leaves the message to the window's own procedure, which lets
    /// the session end.
    pub(crate) fn session_message(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        _lparam: LPARAM,
    ) -> Option<LRESULT> {
        if !matches!(message, WM_QUERYENDSESSION | WM_ENDSESSION) {
            return None;
        }
        let shared = CURRENT.with(|current| current.borrow().upgrade())?;
        let session = &shared.session;
        if message == WM_QUERYENDSESSION {
            if session.pumping.get() || shared.gate.ask(QuitReason::SessionEnd) != Ask::Held {
                return None;
            }
            session.window.set(Some(hwnd));
            (shared.wake)();
            pump(&shared, Instant::now() + WAIT);
            // Unanswered in time counts as `Later`: Windows shows the reason
            // and lets the user decide, and the application goes on.
            return Some(LRESULT(shared.gate.left.get().into()));
        }
        if wparam.0 == 0 {
            shared.gate.call_off();
            session.ends_at.set(None);
            if let Some(window) = session.window.take() {
                // SAFETY: as in `show_reason`.
                unsafe {
                    let _ = ShutdownBlockReasonDestroy(window);
                }
            }
            return Some(LRESULT(0));
        }
        // It ends whatever the answer: use the time there is.
        if !session.pumping.get() {
            if !shared.gate.left.get() {
                if !shared.gate.waiting.get()
                    && shared.gate.ask(QuitReason::SessionEnd) != Ask::Held
                {
                    super::close_diagnostics();
                    return None;
                }
                (shared.wake)();
                let ends_at = session.ends_at.get().unwrap_or_else(|| {
                    let at = Instant::now() + WAIT;
                    session.ends_at.set(Some(at));
                    at
                });
                pump(&shared, ends_at);
            }
            // The process may be gone as soon as this returns.
            super::close_diagnostics();
        }
        Some(LRESULT(0))
    }

    /// Dispatches this thread's messages, as a modal loop does, until the
    /// application answered or `until` passed.
    fn pump(shared: &Shared, until: Instant) {
        shared.session.pumping.set(true);
        while shared.gate.waiting.get() {
            let now = Instant::now();
            if now >= until {
                break;
            }
            let wait = WAKE.min(until - now).as_millis() as u32;
            // SAFETY: plain message retrieval on the window's own thread.
            unsafe {
                MsgWaitForMultipleObjectsEx(None, wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                let mut message = MSG::default();
                while shared.gate.waiting.get()
                    && Instant::now() < until
                    && PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool()
                {
                    if message.message == WM_QUIT {
                        PostQuitMessage(message.wParam.0 as i32);
                        shared.session.pumping.set(false);
                        return;
                    }
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            (shared.wake)();
        }
        shared.session.pumping.set(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate() -> Gate {
        let gate = Gate::default();
        gate.handled.set(true);
        gate
    }

    fn later() -> QuitReply {
        QuitReply::Later {
            reason: "saving".into(),
        }
    }

    fn cancel() -> QuitReply {
        QuitReply::Cancel {
            reason: "unsaved".into(),
        }
    }

    #[test]
    fn an_application_that_takes_no_part_never_holds_the_system() {
        let gate = Gate::default();
        assert_eq!(gate.ask(QuitReason::User), Ask::Pass);
        assert_eq!(gate.ask(QuitReason::SessionEnd), Ask::Pass);
        assert_eq!(gate.asked.take(), None);
    }

    #[test]
    fn a_user_quit_is_taken_over_and_can_be_asked_again_after_a_cancel() {
        let gate = gate();
        for _ in 0..2 {
            assert_eq!(gate.ask(QuitReason::User), Ask::TakenOver);
            assert_eq!(gate.asked.take(), Some(QuitReason::User));
            assert_eq!(gate.answer(&later()), None);
            assert_eq!(gate.answer(&cancel()), None, "nothing waits for it");
        }
    }

    #[test]
    fn a_session_end_waits_through_later_and_hears_the_outcome_once() {
        let gate = gate();
        assert_eq!(gate.ask(QuitReason::SessionEnd), Ask::Held);
        assert_eq!(gate.answer(&later()), None);
        assert!(gate.waiting.get());
        assert_eq!(gate.answer(&QuitReply::Proceed), Some(true));
        assert_eq!(gate.answer(&QuitReply::Proceed), None);
        assert_eq!(gate.ask(QuitReason::SessionEnd), Ask::Pass, "it left");
    }

    #[test]
    fn a_refused_session_end_can_come_again() {
        let gate = gate();
        for _ in 0..2 {
            assert_eq!(gate.ask(QuitReason::SessionEnd), Ask::Held);
            assert_eq!(gate.answer(&cancel()), Some(false));
        }
        assert_eq!(*gate.reason.borrow(), "unsaved");
    }

    #[test]
    fn a_session_end_called_off_is_dropped_and_can_come_again() {
        let gate = gate();
        gate.ask(QuitReason::SessionEnd);
        gate.call_off();
        assert_eq!(gate.asked.take(), None, "not taken yet");

        gate.ask(QuitReason::SessionEnd);
        assert!(!gate.called_off.get(), "it is asked again");
        gate.asked.take();
        gate.answer(&later());
        gate.call_off();
        assert!(gate.called_off.take());

        assert_eq!(gate.ask(QuitReason::SessionEnd), Ask::Held);
        gate.answer(&cancel());
        gate.call_off();
        assert!(!gate.called_off.get(), "it was answered already");
    }

    #[test]
    fn a_session_end_replaces_a_user_quit_not_taken_yet_and_not_the_reverse() {
        let gate = gate();
        gate.ask(QuitReason::User);
        gate.ask(QuitReason::SessionEnd);
        gate.ask(QuitReason::User);
        assert_eq!(gate.asked.take(), Some(QuitReason::SessionEnd));
        assert_eq!(gate.asked.take(), None);
    }

    /// The event ⌘Q and the Dock send has no reason; loginwindow's has.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_quit_event_tells_a_session_end_from_a_user_quit() {
        use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
        use objc2_foundation::{NSAppleEventDescriptor, NSString};

        let code = |code: &[u8; 4]| u32::from_be_bytes(*code);
        // SAFETY: the documented signature; no target and `kAutoGenerateReturnID`.
        let event: Retained<NSAppleEventDescriptor> = unsafe {
            msg_send![
                class!(NSAppleEventDescriptor),
                appleEventWithEventClass: code(b"aevt"),
                eventID: code(b"quit"),
                targetDescriptor: std::ptr::null::<AnyObject>(),
                returnID: -1i16,
                transactionID: 0i32,
            ]
        };
        assert_eq!(macos::reason(None), QuitReason::User);
        assert_eq!(macos::reason(Some(&event)), QuitReason::User);
        let why = NSAppleEventDescriptor::descriptorWithString(&NSString::from_str("rsdn"));
        // SAFETY: both descriptors are live.
        let () =
            unsafe { msg_send![&event, setAttributeDescriptor: &*why, forKeyword: code(b"why?")] };
        assert_eq!(macos::reason(Some(&event)), QuitReason::SessionEnd);
    }
}
