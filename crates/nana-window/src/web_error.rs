//! Why a web page or an embedded browser could not do what was asked.

/// A failure of a [`WebSurface`](crate::WebSurface) or a
/// [`NativeBrowser`](crate::NativeBrowser). The crate words nothing for
/// people: an application matches the variant and says it in its own
/// language; [`Self::code`] is a stable name for logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebError {
    /// This platform has no web engine the crate drives.
    Unsupported,
    /// The policy does not allow the address.
    NotAllowed,
    /// The address is not a URL.
    InvalidAddress,
    /// The engine can only be created on the main thread.
    NotMainThread,
    /// The host window has no native view to attach to.
    HostWindowUnavailable,
    /// The system is too old to render a page off screen.
    SystemTooOld,
    /// The page was closed.
    Closed,
    /// The page's process exited; it is being reloaded.
    ProcessExited,
    /// The page did not load; the engine's status code.
    LoadFailed(i32),
    /// The engine's runtime is not installed (WebView2 on Windows).
    RuntimeMissing,
    /// The engine or its view could not be started.
    StartFailed,
    /// No graphics device could be created for the page's frames.
    GraphicsDeviceUnavailable,
    /// The page is not ready for the request yet.
    NotReady,
    /// The page changed while it was being captured.
    PageChanged,
    /// The page could not be captured as an image.
    CaptureFailed,
    /// A failure the system reported, in the system's own words.
    System(String),
}

impl WebError {
    /// A stable name for the failure, for logs and telemetry.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported",
            Self::NotAllowed => "not-allowed",
            Self::InvalidAddress => "invalid-address",
            Self::NotMainThread => "not-main-thread",
            Self::HostWindowUnavailable => "host-window-unavailable",
            Self::SystemTooOld => "system-too-old",
            Self::Closed => "closed",
            Self::ProcessExited => "process-exited",
            Self::LoadFailed(_) => "load-failed",
            Self::RuntimeMissing => "runtime-missing",
            Self::StartFailed => "start-failed",
            Self::GraphicsDeviceUnavailable => "graphics-device-unavailable",
            Self::NotReady => "not-ready",
            Self::PageChanged => "page-changed",
            Self::CaptureFailed => "capture-failed",
            Self::System(_) => "system",
        }
    }
}

impl std::fmt::Display for WebError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LoadFailed(status) => write!(formatter, "load-failed ({status})"),
            Self::System(message) => formatter.write_str(message),
            other => formatter.write_str(other.code()),
        }
    }
}

impl std::error::Error for WebError {}

impl From<String> for WebError {
    fn from(message: String) -> Self {
        Self::System(message)
    }
}
