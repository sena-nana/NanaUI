//! Show a path in the system file manager.
//!
//! Unlike the file dialog this needs no parent window: the file manager is
//! another process. The call returns once the request is handed off and never
//! waits for the file manager itself.

use std::path::Path;

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
use crate::open::LaunchCommand;

/// Why a path could not be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RevealError {
    /// The path does not exist.
    NotFound,
    /// No file manager could be asked: this target has none, or starting it
    /// failed.
    Unavailable(String),
}

impl std::fmt::Display for RevealError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => f.write_str("path does not exist"),
            Self::Unavailable(reason) => write!(f, "file manager unavailable: {reason}"),
        }
    }
}

impl std::error::Error for RevealError {}

/// Shows `path` in the system file manager: a file is shown selected in its
/// folder, a folder is opened. [`select_in_file_manager`] shows a folder the
/// way it shows a file.
///
/// | Platform | How |
/// | --- | --- |
/// | macOS | `open -R` selects a file (or a bundle-like folder); `open` opens a folder |
/// | Windows | `AllowSetForegroundWindow(ASFW_ANY)`, then `SHOpenFolderAndSelectItems` selects a file or `ShellExecuteW` opens a folder, falling back to `explorer.exe` |
/// | Linux | `org.freedesktop.FileManager1` `ShowItems` / `ShowFolders`, falling back to `xdg-open` on the folder |
///
/// Does not block on the file manager. On Linux the D-Bus call and its
/// fallback run on a worker, so a failure there is not reported back.
pub fn reveal_in_file_manager(path: &Path) -> Result<(), RevealError> {
    launch(path, classify(path)?)
}

/// Shows `path` selected in the folder that holds it, a folder as well as a
/// file. A path nothing holds (`/`, a drive) is opened.
///
/// It goes the ways of [`reveal_in_file_manager`]; the `xdg-open` fallback on
/// Linux opens the containing folder and selects nothing.
pub fn select_in_file_manager(path: &Path) -> Result<(), RevealError> {
    classify(path)?;
    let absolute =
        std::path::absolute(path).map_err(|error| RevealError::Unavailable(error.to_string()))?;
    let show = if absolute.parent().is_some() {
        Show::Select
    } else {
        Show::Open
    };
    launch(&absolute, show)
}

/// How the file manager shows a path, decided before anything is launched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Show {
    /// Selected in the folder that holds it.
    Select,
    /// The folder itself, opened.
    Open,
}

/// How [`reveal_in_file_manager`] shows `path`.
fn classify(path: &Path) -> Result<Show, RevealError> {
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_dir() => Ok(Show::Open),
        Ok(_) => Ok(Show::Select),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(RevealError::NotFound),
        Err(error) => Err(RevealError::Unavailable(error.to_string())),
    }
}

#[cfg(target_os = "macos")]
fn reveal_command(path: &Path, show: Show) -> LaunchCommand {
    // A bundle (`.app`, `.bundle`, a document package) is a directory that
    // `open` would launch or hand to an application instead of showing it,
    // so a folder with an extension is selected in its parent instead.
    let select = show == Show::Select || path.extension().is_some();
    let mut args = Vec::new();
    if select {
        args.push("-R".into());
    }
    args.push(path.as_os_str().to_owned());
    LaunchCommand {
        program: "/usr/bin/open",
        args,
    }
}

#[cfg(target_os = "windows")]
fn reveal_command(path: &Path, show: Show) -> LaunchCommand {
    // Use ordinary spelling only when it still names the same file.
    // Windows paths cannot contain `"`, so quoting is enough.
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let path = explorer_path(&absolute);
    let arg = match show {
        Show::Select => format!("/select,\"{path}\""),
        Show::Open => format!("\"{path}\""),
    };
    LaunchCommand {
        program: "explorer.exe",
        args: vec![arg.into()],
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn explorer_path(path: &Path) -> String {
    let path = nana_ui_platform::path::normalize_path(path);
    let text = path.to_string_lossy();
    if text.starts_with(r"\\?\") {
        text.into_owned()
    } else {
        text.replace('/', "\\")
    }
}

/// The fallback when no FileManager1 service answers: `xdg-open` cannot
/// select, so a file shows its folder.
#[cfg(target_os = "linux")]
fn reveal_command(path: &Path, show: Show) -> LaunchCommand {
    let folder = match show {
        Show::Open => path,
        Show::Select => match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        },
    };
    LaunchCommand {
        program: "xdg-open",
        args: vec![folder.as_os_str().to_owned()],
    }
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn spawn(command: &LaunchCommand) -> Result<(), RevealError> {
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| RevealError::Unavailable(error.to_string()))
}

#[cfg(target_os = "macos")]
fn launch(path: &Path, show: Show) -> Result<(), RevealError> {
    spawn(&reveal_command(path, show))
}

#[cfg(target_os = "windows")]
fn launch(path: &Path, show: Show) -> Result<(), RevealError> {
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let display = explorer_path(&absolute);
    // Let the already-running Explorer shell take foreground activation when it
    // opens or reuses a window instead of leaving it behind our window.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    if reveal_via_shell(&display, show) {
        return Ok(());
    }
    spawn(&reveal_command(path, show))
}

#[cfg(target_os = "windows")]
fn reveal_via_shell(display: &str, show: Show) -> bool {
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
    use windows::core::PCWSTR;

    struct PidlGuard(*mut ITEMIDLIST);

    impl Drop for PidlGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was returned by `ILCreateFromPathW`.
                unsafe { ILFree(Some(self.0.cast_const())) };
            }
        }
    }

    match show {
        Show::Open => crate::open::shell_open(display, None).is_ok(),
        Show::Select => {
            let _com = crate::open::ComApartmentGuard::enter();
            let wide_path = crate::win32::wide(display);
            // SAFETY: `wide_path` is NUL-terminated; `pidl` is freed by `PidlGuard`.
            let pidl = unsafe { ILCreateFromPathW(PCWSTR(wide_path.as_ptr())) };
            if pidl.is_null() {
                return false;
            }
            let pidl = PidlGuard(pidl);
            // SAFETY: passing `None` (`cidl == 0`) opens the parent folder and
            // selects the item identified by `pidl`.
            unsafe { SHOpenFolderAndSelectItems(pidl.0.cast_const(), None, 0) }.is_ok()
        }
    }
}

#[cfg(target_os = "linux")]
fn launch(path: &Path, show: Show) -> Result<(), RevealError> {
    let absolute =
        std::path::absolute(path).map_err(|error| RevealError::Unavailable(error.to_string()))?;
    let uri = url::Url::from_file_path(&absolute)
        .map_err(|()| RevealError::Unavailable("path has no file URI".into()))?
        .to_string();
    let fallback = reveal_command(&absolute, show);
    std::thread::Builder::new()
        .name("nana-reveal".into())
        .spawn(move || {
            let shown = futures_lite::future::block_on(show_with_file_manager(uri, show));
            if shown.is_err() {
                let _ = spawn(&fallback);
            }
        })
        .map(|_| ())
        .map_err(|error| RevealError::Unavailable(error.to_string()))
}

/// The freedesktop file manager interface (Nautilus, Dolphin, Nemo, Thunar,
/// Caja, …): `ShowItems` selects, `ShowFolders` opens.
#[cfg(target_os = "linux")]
async fn show_with_file_manager(uri: String, show: Show) -> zbus::Result<()> {
    let connection = crate::session_bus::connection().await?;
    let method = match show {
        Show::Select => "ShowItems",
        Show::Open => "ShowFolders",
    };
    connection
        .call_method(
            Some("org.freedesktop.FileManager1"),
            "/org/freedesktop/FileManager1",
            Some("org.freedesktop.FileManager1"),
            method,
            &(vec![uri], ""),
        )
        .await?;
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn launch(_path: &Path, _show: Show) -> Result<(), RevealError> {
    Err(RevealError::Unavailable(
        "no file manager on this target".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("nana-reveal-{name}-{}-{seq}", std::process::id(),));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn a_missing_path_is_not_found_before_anything_launches() {
        let dir = scratch("missing");
        let missing = dir.join("absent.txt");
        assert_eq!(classify(&missing), Err(RevealError::NotFound));
        assert_eq!(reveal_in_file_manager(&missing), Err(RevealError::NotFound));
        assert_eq!(select_in_file_manager(&missing), Err(RevealError::NotFound));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn files_and_folders_are_told_apart() {
        let dir = scratch("classify");
        let file = dir.join("model.json");
        std::fs::write(&file, b"{}").expect("scratch file");
        assert_eq!(classify(&file), Ok(Show::Select));
        assert_eq!(classify(&dir), Ok(Show::Open));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_selects_files_and_bundles_and_opens_plain_folders() {
        let file = reveal_command(Path::new("/a/b.json"), Show::Select);
        assert_eq!(file.program, "/usr/bin/open");
        assert_eq!(file.args, ["-R", "/a/b.json"]);
        let folder = reveal_command(Path::new("/a/models"), Show::Open);
        assert_eq!(folder.args, ["/a/models"]);
        let bundle = reveal_command(Path::new("/Applications/Nana.app"), Show::Open);
        assert_eq!(bundle.args, ["-R", "/Applications/Nana.app"]);
        let selected = reveal_command(Path::new("/a/models"), Show::Select);
        assert_eq!(selected.args, ["-R", "/a/models"]);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_selects_files_with_one_raw_quoted_argument() {
        let file = reveal_command(Path::new(r"C:\a b\c.json"), Show::Select);
        assert_eq!(file.program, "explorer.exe");
        assert_eq!(file.args, [r#"/select,"C:\a b\c.json""#]);
        let folder = reveal_command(Path::new("C:/a b/models"), Show::Open);
        assert_eq!(folder.args, [r#""C:\a b\models""#]);
        let selected = reveal_command(Path::new("C:/a b/models"), Show::Select);
        assert_eq!(selected.args, [r#"/select,"C:\a b\models""#]);
        assert_eq!(explorer_path(Path::new(r"\\?\C:\x")), r"C:\x");
        assert_eq!(
            explorer_path(Path::new(r"\\?\UNC\srv\share")),
            r"\\srv\share"
        );
        assert_eq!(explorer_path(Path::new(r"\\?\C:\name.")), r"\\?\C:\name.");
        assert_eq!(
            explorer_path(Path::new(r"\\?\Volume{1234}\x")),
            r"\\?\Volume{1234}\x"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_fallback_opens_the_folder_holding_what_is_selected() {
        let file = reveal_command(Path::new("/a/b.json"), Show::Select);
        assert_eq!(file.program, "xdg-open");
        assert_eq!(file.args, ["/a"]);
        let folder = reveal_command(Path::new("/a/models"), Show::Open);
        assert_eq!(folder.args, ["/a/models"]);
        let selected = reveal_command(Path::new("/a/models"), Show::Select);
        assert_eq!(selected.args, ["/a"]);
        assert_eq!(
            reveal_command(Path::new("b.json"), Show::Select).args,
            ["."]
        );
    }
}
