//! Open a path or a URL with whatever the system has registered for it.
//!
//! The application that opens is another process, so this needs no parent
//! window. A call returns once the request is handed off and never waits for
//! that application.

use std::path::Path;

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
use std::ffi::OsString;

/// Why a path or a URL could not be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// The path does not exist.
    NotFound,
    /// The system denied access to the path.
    AccessDenied,
    /// Not an absolute URL [`open_url`] takes.
    InvalidUrl,
    /// Nothing is registered to open it. Only Windows reports this back;
    /// elsewhere the system tells the user itself.
    NoHandler,
    /// The system could not be asked: this target has no such service, or
    /// starting it failed.
    Unavailable(String),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => f.write_str("path does not exist"),
            Self::AccessDenied => f.write_str("access denied"),
            Self::InvalidUrl => f.write_str("not a URL that can be opened"),
            Self::NoHandler => f.write_str("no application is registered to open it"),
            Self::Unavailable(reason) => write!(f, "system open unavailable: {reason}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// Opens `path` with its default application, as a double click in the file
/// manager would: a document in its editor, a folder in the file manager. A
/// program **runs**, so a path from an untrusted source needs a check first.
///
/// | Platform | How |
/// | --- | --- |
/// | macOS | `open` |
/// | Windows | `ShellExecuteW`, a file with its own folder as the working directory |
/// | Linux | `xdg-open` |
///
/// The path is one argument and no shell reads it. Does not block on the
/// application; on macOS and Linux a failure after the opener started is not
/// reported back.
pub fn open_path(path: &Path) -> Result<(), OpenError> {
    let metadata = std::fs::metadata(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => OpenError::NotFound,
        std::io::ErrorKind::PermissionDenied => OpenError::AccessDenied,
        _ => OpenError::Unavailable(error.to_string()),
    })?;
    // An absolute path is never taken for an option.
    let path =
        std::path::absolute(path).map_err(|error| OpenError::Unavailable(error.to_string()))?;
    launch_path(&path, metadata.is_dir())
}

/// Opens `url` with the application registered for its scheme: a web page in
/// the default browser, a `mailto:` in the mail client.
///
/// Takes absolute URLs only, and hands the system their normalized spelling
/// as one argument no shell reads. A `file:` URL or a drive path (`C:\…`) is
/// [`OpenError::InvalidUrl`], so a link from a document cannot run a local
/// program; use [`open_path`] for paths. Other schemes go through whatever
/// they are: an application showing untrusted links decides which it allows.
pub fn open_url(url: &str) -> Result<(), OpenError> {
    launch_url(&web_url(url).ok_or(OpenError::InvalidUrl)?)
}

/// `url` as the system gets it, when it is one [`open_url`] takes.
fn web_url(url: &str) -> Option<String> {
    let url = url::Url::parse(url.trim()).ok()?;
    // A one-letter scheme is a Windows drive. The parser leaves a quote in an
    // opaque URL (`mailto:`), where it would end the argument in the command
    // line a Windows handler is registered with.
    (url.scheme().len() > 1 && url.scheme() != "file").then(|| url.as_str().replace('"', "%22"))
}

/// A process that hands a request to another application.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LaunchCommand {
    pub(crate) program: &'static str,
    /// On Windows these are passed raw: explorer parses its own command line.
    pub(crate) args: Vec<OsString>,
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
impl LaunchCommand {
    /// Starts the process and returns its id, without waiting for it.
    pub(crate) fn spawn(&self) -> std::io::Result<u32> {
        let mut process = std::process::Command::new(self.program);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            for arg in &self.args {
                process.raw_arg(arg);
            }
        }
        #[cfg(not(target_os = "windows"))]
        process.args(&self.args);
        let mut child = process
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        let id = child.id();
        // The exit status is not the outcome: explorer exits 1 after a
        // successful `/select`. Reap on a worker so a Unix child does not
        // linger as a zombie.
        let _ = std::thread::Builder::new()
            .name("nana-launch-reap".into())
            .spawn(move || {
                let _ = child.wait();
            });
        Ok(id)
    }
}

/// The process that opens `target` with its default application.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn open_command(target: &std::ffi::OsStr) -> LaunchCommand {
    LaunchCommand {
        program: if cfg!(target_os = "macos") {
            "/usr/bin/open"
        } else {
            "xdg-open"
        },
        args: vec![target.to_owned()],
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn launch(target: &std::ffi::OsStr) -> Result<(), OpenError> {
    open_command(target)
        .spawn()
        .map(|_| ())
        .map_err(|error| OpenError::Unavailable(error.to_string()))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn launch_path(path: &Path, _folder: bool) -> Result<(), OpenError> {
    launch(path.as_os_str())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn launch_url(url: &str) -> Result<(), OpenError> {
    launch(url.as_ref())
}

#[cfg(target_os = "windows")]
fn launch_path(path: &Path, folder: bool) -> Result<(), OpenError> {
    let working = (!folder)
        .then(|| path.parent())
        .flatten()
        .map(crate::reveal::explorer_path);
    shell_open(&crate::reveal::explorer_path(path), working.as_deref())
}

#[cfg(target_os = "windows")]
fn launch_url(url: &str) -> Result<(), OpenError> {
    shell_open(url, None)
}

/// Asks the Shell to open `target`, letting the application it starts or
/// reuses take the foreground instead of staying behind our window.
#[cfg(target_os = "windows")]
pub(crate) fn shell_open(target: &str, working: Option<&str>) -> Result<(), OpenError> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::{
        ASFW_ANY, AllowSetForegroundWindow, SW_SHOWNORMAL,
    };
    use windows::core::{PCWSTR, w};

    let _com = ComApartmentGuard::enter();
    let target = crate::win32::wide(target);
    let working = working.map(crate::win32::wide);
    // SAFETY: both strings are NUL-terminated and stay alive for the call.
    let result = unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(target.as_ptr()),
            None,
            working
                .as_ref()
                .map_or(PCWSTR::null(), |working| PCWSTR(working.as_ptr())),
            SW_SHOWNORMAL,
        )
    };
    shell_outcome(result.0 as isize)
}

/// What `ShellExecuteW`'s return value says: above 32 it worked, otherwise it
/// is an `SE_ERR_*` code.
#[cfg(any(target_os = "windows", test))]
fn shell_outcome(code: isize) -> Result<(), OpenError> {
    match code {
        33.. => Ok(()),
        2 | 3 => Err(OpenError::NotFound),
        5 => Err(OpenError::AccessDenied),
        27 | 31 => Err(OpenError::NoHandler),
        _ => Err(OpenError::Unavailable(format!("ShellExecuteW: {code}"))),
    }
}

/// Holds this thread's COM apartment, which the Shell calls need.
#[cfg(target_os = "windows")]
pub(crate) struct ComApartmentGuard {
    uninitialize: bool,
}

#[cfg(target_os = "windows")]
impl ComApartmentGuard {
    pub(crate) fn enter() -> Self {
        use windows::Win32::System::Com::{
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
        };
        // SAFETY: thread-local COM apartment init; only uninitialize when
        // `CoInitializeEx` succeeded (`S_OK` / `S_FALSE`), never on
        // `RPC_E_CHANGED_MODE`.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        Self {
            uninitialize: hr.is_ok(),
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for ComApartmentGuard {
    fn drop(&mut self) {
        if self.uninitialize {
            // SAFETY: matches a successful `CoInitializeEx` on this thread.
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn launch_path(_path: &Path, _folder: bool) -> Result<(), OpenError> {
    launch_url("")
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn launch_url(_url: &str) -> Result<(), OpenError> {
    Err(OpenError::Unavailable(
        "no default applications on this target".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_path_is_not_found_before_anything_launches() {
        let missing = std::env::temp_dir().join("nana-open-absent/none.txt");
        assert_eq!(open_path(&missing), Err(OpenError::NotFound));
    }

    #[test]
    fn urls_are_told_from_paths_and_relative_text() {
        for (text, opened) in [
            (
                "https://example.com/?a=1&b=2",
                Some("https://example.com/?a=1&b=2"),
            ),
            (" https://example.com ", Some("https://example.com/")),
            (
                "mailto:someone@example.com",
                Some("mailto:someone@example.com"),
            ),
            ("mailto:a\" --run", Some("mailto:a%22 --run")),
            // Nothing in it can end the argument.
            (
                "https://example.com/\"a b\"",
                Some("https://example.com/%22a%20b%22"),
            ),
            (r"C:\tools\run.exe", None),
            ("file:///C:/tools/run.exe", None),
            ("example.com", None),
            ("--help", None),
            ("", None),
        ] {
            assert_eq!(web_url(text).as_deref(), opened, "{text}");
        }
        assert_eq!(open_url("file:///etc/hosts"), Err(OpenError::InvalidUrl));
    }

    #[test]
    fn shell_codes_say_what_went_wrong() {
        assert_eq!(shell_outcome(42), Ok(()));
        assert_eq!(shell_outcome(2), Err(OpenError::NotFound));
        assert_eq!(shell_outcome(5), Err(OpenError::AccessDenied));
        assert_eq!(shell_outcome(31), Err(OpenError::NoHandler));
        assert!(matches!(shell_outcome(8), Err(OpenError::Unavailable(_))));
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn the_target_is_one_argument() {
        let command = open_command("/a b/$(c); d.txt".as_ref());
        assert_eq!(command.args, ["/a b/$(c); d.txt"]);
    }

    /// A child nobody waits for stays in `/proc` as a zombie.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_finished_child_is_reaped() {
        let id = LaunchCommand {
            program: "true",
            args: Vec::new(),
        }
        .spawn()
        .expect("spawn true");
        let process = std::path::PathBuf::from(format!("/proc/{id}"));
        for _ in 0..500 {
            if !process.exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("child {id} was never reaped");
    }
}
