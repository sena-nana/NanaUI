//! Two-phase startup contracts (Issue #225): backend-neutral handle, status, and phases.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use nana_ui_platform::{
    LogoInfo, MAX_LOGO_DECODED_BYTES, MAX_LOGO_EDGE, MAX_LOGO_ENCODED_BYTES, SplashAnimation,
    SplashAnimationOutcome, SplashBackground, SplashFailure, SplashLogo, SplashLogoError,
    SplashLogoSource, SplashOutcome, SplashPackageError, SplashSkip, SplashSpec,
    SplashStaticReason, SplashWork,
};

/// Where one startup is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupPhase {
    /// The window and device are being created; the program does not exist.
    Starting,
    /// The program has been initialized and can build ordinary UI. The splash,
    /// if any, is still up.
    UiReady,
    /// Content has been named for takeover; the host is waiting for its frame.
    TakeoverRequested,
    /// The splash is gone (or there never was one) and the primary window has
    /// presented a frame of the program's own.
    HandedOff,
}

impl StartupPhase {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::UiReady => "ui-ready",
            Self::TakeoverRequested => "takeover-requested",
            Self::HandedOff => "handed-off",
        }
    }
}

/// Names one takeover request. Cancelling a request retires its ticket, so a
/// completion that arrives afterwards — from a task started before the cancel,
/// say — is refused instead of taking over with content nobody asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StartupTicket {
    #[doc(hidden)]
    pub generation: u64,
}

impl StartupTicket {
    /// The ticket's number, for front ends that pass it through a boundary.
    /// Tickets compare by it.
    pub const fn generation(self) -> u64 {
        self.generation
    }
}

/// Whether the program's first document may replace the splash as soon as it
/// has a frame. Read once, right after `initialize` returns.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StartupTakeover {
    #[default]
    Immediate,
    /// Keep the splash until [`StartupHandle::take_over`].
    Deferred,
}

/// When each startup milestone happened, measured from the host's entry
/// (`run_runtime`), not from process creation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StartupTimeline {
    /// The splash was committed to the platform compositor and the window
    /// asked to show. This is the CPU side of the request: no platform used
    /// here reports when a layer is actually on screen.
    pub splash_committed: Option<Duration>,
    /// `RuntimeProgram::initialize` was called.
    pub ui_ready: Option<Duration>,
    pub takeover_requested: Option<Duration>,
    /// The frame that completed the takeover was presented.
    pub first_frame_submitted: Option<Duration>,
    /// The splash was removed in the same compositor transaction as that frame
    /// (macOS) or after the compositor latched it (Windows); without a splash,
    /// the same instant as `first_frame_submitted`.
    pub handoff_completed: Option<Duration>,
    /// Every native object the splash created has been released.
    pub splash_released: Option<Duration>,
}

/// What startup cost, for the structural gates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StartupWork {
    /// Longest single event-loop callback between host entry and handoff.
    pub longest_event_thread_block: Duration,
    /// GPU devices this startup requested: one per presentation target tried,
    /// so two only when a composed target failed and the plain one followed.
    pub devices_requested: usize,
    /// Scene painters created (one per surface format) before the handoff.
    pub painters_created: usize,
    /// Reading a [`SplashLogo::packaged`] logo out of the package: one read,
    /// on the event thread, before the window is shown. `None` for an
    /// embedded logo, and when no splash was attempted.
    pub splash_logo_read: Option<Duration>,
    /// Adapter selection and device creation on the startup thread, summed
    /// over the presentation targets tried. `None` for an embedded host,
    /// whose device already existed.
    pub device_request: Option<Duration>,
    /// Building the primary scene painter on the startup thread, its
    /// pipeline compiles included, summed like `device_request`. On DX12 this
    /// is most of the startup and depends on the shader compiler: see
    /// `docs/reference/startup.md`.
    pub painter_build: Option<Duration>,
    pub splash: SplashWork,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupStatus {
    pub phase: StartupPhase,
    pub splash: SplashOutcome,
    /// The ticket a takeover request has to carry now. `None` before UiReady
    /// and after handoff.
    pub ticket: Option<StartupTicket>,
    pub timeline: StartupTimeline,
    pub work: StartupWork,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupError {
    /// The ticket was retired by a cancel, or the program is not UiReady yet.
    StaleTicket,
    AlreadyHandedOff,
    HostStopped,
}

impl std::fmt::Display for StartupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::StaleTicket => "startup ticket is stale",
            Self::AlreadyHandedOff => "startup has already handed off",
            Self::HostStopped => "startup host has stopped",
        })
    }
}

impl std::error::Error for StartupError {}

#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupRequest {
    TakeOver(StartupTicket),
    Cancel(StartupTicket),
}

struct StartupShared {
    entry: Instant,
    status: Mutex<StartupStatus>,
    requests: Mutex<Vec<StartupRequest>>,
    wake: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

/// The one startup record of a host, readable from any thread at any time, so
/// a front end that attaches late asks for the state instead of waiting for an
/// event it may already have missed.
#[derive(Clone)]
pub struct StartupHandle {
    shared: Arc<StartupShared>,
}

impl std::fmt::Debug for StartupHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StartupHandle")
            .field("status", &self.status())
            .finish()
    }
}

impl StartupHandle {
    #[doc(hidden)]
    pub fn new(entry: Instant, splash: SplashOutcome) -> Self {
        Self {
            shared: Arc::new(StartupShared {
                entry,
                status: Mutex::new(StartupStatus {
                    phase: StartupPhase::Starting,
                    splash,
                    ticket: None,
                    timeline: StartupTimeline::default(),
                    work: StartupWork::default(),
                }),
                requests: Mutex::new(Vec::new()),
                wake: Mutex::new(None),
            }),
        }
    }

    /// A record no host drives: it stays `Starting`, and takeover requests
    /// are refused with [`StartupError::HostStopped`]. For code that runs a
    /// program without a host — tests, offscreen tools.
    pub fn detached() -> Self {
        Self::new(
            Instant::now(),
            SplashOutcome::Skipped(SplashSkip::NotConfigured),
        )
    }

    /// A record for a host with no startup of its own to report — an embedded
    /// runtime, whose embedder already put its window on screen.
    #[doc(hidden)]
    pub fn settled(splash: SplashOutcome) -> Self {
        let handle = Self::new(Instant::now(), splash);
        handle.update(|status| status.phase = StartupPhase::HandedOff);
        handle
    }

    pub fn status(&self) -> StartupStatus {
        self.shared
            .status
            .lock()
            .map(|status| status.clone())
            .unwrap_or_else(|poisoned| poisoned.into_inner().clone())
    }

    /// Asks the host to replace the splash with the program's current primary
    /// document once a frame of it is presented. Safe from any thread; the host
    /// applies it on its own.
    pub fn take_over(&self, ticket: StartupTicket) -> Result<(), StartupError> {
        self.check(ticket)?;
        self.push(StartupRequest::TakeOver(ticket))
    }

    /// Withdraws a takeover that has not completed and retires its ticket. The
    /// splash stays; a new request needs the new ticket from [`Self::status`].
    pub fn cancel_takeover(&self, ticket: StartupTicket) -> Result<(), StartupError> {
        self.check(ticket)?;
        self.push(StartupRequest::Cancel(ticket))
    }

    fn check(&self, ticket: StartupTicket) -> Result<(), StartupError> {
        let status = self.status();
        match (status.phase, status.ticket) {
            (StartupPhase::HandedOff, _) => Err(StartupError::AlreadyHandedOff),
            (_, Some(current)) if current == ticket => Ok(()),
            _ => Err(StartupError::StaleTicket),
        }
    }

    fn push(&self, request: StartupRequest) -> Result<(), StartupError> {
        let wake = self
            .shared
            .wake
            .lock()
            .ok()
            .and_then(|wake| wake.clone())
            .ok_or(StartupError::HostStopped)?;
        if let Ok(mut requests) = self.shared.requests.lock() {
            requests.push(request);
        }
        wake();
        Ok(())
    }

    #[doc(hidden)]
    pub fn set_wake(&self, wake: Option<Arc<dyn Fn() + Send + Sync>>) {
        if let Ok(mut slot) = self.shared.wake.lock() {
            *slot = wake;
        }
    }

    #[doc(hidden)]
    pub fn take_requests(&self) -> Vec<StartupRequest> {
        self.shared
            .requests
            .lock()
            .map(|mut requests| std::mem::take(&mut *requests))
            .unwrap_or_default()
    }

    #[doc(hidden)]
    pub fn update(&self, change: impl FnOnce(&mut StartupStatus)) {
        let mut status = self
            .shared
            .status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        change(&mut status);
    }

    /// Time since the host's entry, for a timeline field.
    #[doc(hidden)]
    pub fn elapsed(&self) -> Duration {
        self.shared.entry.elapsed()
    }
}
