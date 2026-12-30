//! Starting the application when the user signs in.
//!
//! Each platform keeps this in its own place — the per-user `Run` key on
//! Windows, the main-app login item on macOS 13 and later, an XDG autostart
//! entry on Linux — and the user can change it there too, so the stored
//! state is always read back from the system, never remembered.
//!
//! The application names the command to start: it may be the running
//! executable, or a launcher that starts it (a store client, say). macOS
//! registers the running application's bundle and ignores the command.

use std::path::PathBuf;

/// What to start at sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginItem {
    /// A stable name for the entry: the registry value on Windows, the
    /// autostart file's stem on Linux. Letters, digits, `-`, `_` and `.`.
    pub id: String,
    /// What the user sees in the system's list where it shows one.
    pub name: String,
    pub program: PathBuf,
    pub arguments: Vec<String>,
}

/// Whether the system starts the application at sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginItemState {
    Enabled,
    /// Registered, but not allowed by the user in the system settings yet
    /// (macOS); it does not start until then.
    NeedsApproval,
    Disabled,
    /// This platform, or this way of running the application (outside an
    /// application bundle on macOS), has no login item.
    Unavailable,
}

/// Why the login item could not be changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginItemError {
    Unavailable,
    /// The id holds characters a registry value or file name cannot take.
    InvalidId,
    /// The system refused; its own description.
    System(String),
}

impl std::fmt::Display for LoginItemError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable => f.write_str("login items are unavailable here"),
            Self::InvalidId => f.write_str("the login item id is not a plain name"),
            Self::System(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for LoginItemError {}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// One argument the way a Windows command line reads it back whole.
#[cfg(any(test, target_os = "windows"))]
fn quoted(argument: &str) -> String {
    if !argument.is_empty() && !argument.contains([' ', '\t', '"']) {
        return argument.to_owned();
    }
    let mut out = String::from('"');
    let mut backslashes = 0;
    for c in argument.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                // Backslashes before a quote are doubled, then the quote is
                // escaped.
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                backslashes = 0;
                out.push('"');
                continue;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                backslashes = 0;
            }
        }
        if c != '\\' {
            out.push(c);
        }
    }
    // Trailing backslashes would escape the closing quote.
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

#[cfg(any(test, target_os = "windows"))]
fn command_line(item: &LoginItem) -> String {
    let mut line = quoted(&item.program.to_string_lossy());
    for argument in &item.arguments {
        line.push(' ');
        line.push_str(&quoted(argument));
    }
    line
}

#[cfg(any(test, target_os = "linux"))]
fn exec_value(item: &LoginItem) -> String {
    let program = item.program.to_string_lossy();
    std::iter::once(program.as_ref())
        .chain(item.arguments.iter().map(String::as_str))
        .map(exec_argument)
        .collect::<Vec<_>>()
        .join(" ")
}

/// One argument in the `Exec` value of a desktop entry. Its quotes know
/// other special characters than a Windows command line, and the value is a
/// string with escapes of its own.
#[cfg(any(test, target_os = "linux"))]
fn exec_argument(argument: &str) -> String {
    let reserved = |c: char| c.is_control() || " \"'\\><~|&;$*?#()`".contains(c);
    let quote = if argument.is_empty() || argument.contains(reserved) {
        "\""
    } else {
        ""
    };
    let mut out = String::from(quote);
    for c in argument.chars() {
        match c {
            '%' => out.push_str("%%"),
            '\\' => out.push_str(r"\\\\"),
            '"' | '$' | '`' => {
                out.push_str(r"\\");
                out.push(c);
            }
            '\n' => out.push_str(r"\n"),
            '\r' => out.push_str(r"\r"),
            '\t' => out.push_str(r"\t"),
            _ => out.push(c),
        }
    }
    out.push_str(quote);
    out
}

/// What an `SMAppServiceStatus` says.
#[cfg(any(test, target_os = "macos"))]
fn service_state(status: isize) -> LoginItemState {
    match status {
        1 => LoginItemState::Enabled,
        2 => LoginItemState::NeedsApproval,
        // Not registered, or not found.
        _ => LoginItemState::Disabled,
    }
}

/// Reads from the system whether `item` starts at sign-in.
pub fn login_item_state(item: &LoginItem) -> LoginItemState {
    if !valid_id(&item.id) {
        return LoginItemState::Unavailable;
    }
    platform::state(item)
}

/// Turns starting at sign-in on or off.
pub fn set_login_item(item: &LoginItem, enabled: bool) -> Result<(), LoginItemError> {
    if !valid_id(&item.id) {
        return Err(LoginItemError::InvalidId);
    }
    platform::set(item, enabled)
}

#[cfg(target_os = "windows")]
mod platform {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SAM_FLAGS, REG_SZ,
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows::core::PCWSTR;

    use super::{LoginItem, LoginItemError, LoginItemState, command_line};
    use crate::win32::wide;

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    fn open(access: REG_SAM_FLAGS) -> Result<HKEY, u32> {
        let path = wide(RUN_KEY);
        let mut key = HKEY::default();
        // SAFETY: a NUL-terminated path and a valid out pointer.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(path.as_ptr()),
                Some(0),
                access,
                &mut key,
            )
        };
        if status == ERROR_SUCCESS {
            Ok(key)
        } else {
            Err(status.0)
        }
    }

    pub(super) fn state(item: &LoginItem) -> LoginItemState {
        let Ok(key) = open(KEY_QUERY_VALUE) else {
            return LoginItemState::Disabled;
        };
        let name = wide(&item.id);
        // SAFETY: only asks whether the value exists.
        let status =
            unsafe { RegQueryValueExW(key, PCWSTR(name.as_ptr()), None, None, None, None) };
        // SAFETY: opened above.
        let _ = unsafe { RegCloseKey(key) };
        if status == ERROR_SUCCESS {
            LoginItemState::Enabled
        } else {
            LoginItemState::Disabled
        }
    }

    pub(super) fn set(item: &LoginItem, enabled: bool) -> Result<(), LoginItemError> {
        let failed =
            |status: WIN32_ERROR| LoginItemError::System(format!("registry error {}", status.0));
        let key = open(KEY_SET_VALUE).map_err(|code| failed(WIN32_ERROR(code)))?;
        let name = wide(&item.id);
        let status = if enabled {
            let value = wide(&command_line(item));
            // SAFETY: `value` is NUL-terminated UTF-16 of the given byte size.
            let bytes =
                unsafe { std::slice::from_raw_parts(value.as_ptr().cast::<u8>(), value.len() * 2) };
            unsafe { RegSetValueExW(key, PCWSTR(name.as_ptr()), Some(0), REG_SZ, Some(bytes)) }
        } else {
            // SAFETY: a NUL-terminated value name.
            match unsafe { RegDeleteValueW(key, PCWSTR(name.as_ptr())) } {
                // Already absent is the state asked for.
                ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
                status => status,
            }
        };
        // SAFETY: opened above.
        let _ = unsafe { RegCloseKey(key) };
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(failed(status))
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::NSError;

    use super::{LoginItem, LoginItemError, LoginItemState, service_state};

    // `SMAppService` lives here; nothing else of the framework is used.
    #[link(name = "ServiceManagement", kind = "framework")]
    unsafe extern "C" {}

    /// The main application's login item: macOS 13 and later, and only for a
    /// process that runs from an application bundle.
    fn service() -> Option<Retained<AnyObject>> {
        let class = AnyClass::get(c"SMAppService")?;
        let bundled: Option<Retained<AnyObject>> = unsafe {
            let bundle: Retained<AnyObject> = msg_send![objc2::class!(NSBundle), mainBundle];
            msg_send![&*bundle, bundleIdentifier]
        };
        bundled?;
        // SAFETY: a class method returning the shared service object.
        unsafe { msg_send![class, mainAppService] }
    }

    pub(super) fn state(_item: &LoginItem) -> LoginItemState {
        let Some(service) = service() else {
            return LoginItemState::Unavailable;
        };
        // SAFETY: `status` is a plain NSInteger property.
        service_state(unsafe { msg_send![&*service, status] })
    }

    pub(super) fn set(item: &LoginItem, enabled: bool) -> Result<(), LoginItemError> {
        let service = service().ok_or(LoginItemError::Unavailable)?;
        let mut error: Option<Retained<NSError>> = None;
        // SAFETY: both selectors take an NSError out-parameter and answer BOOL.
        let done: bool = unsafe {
            if enabled {
                msg_send![&*service, registerAndReturnError: &mut error]
            } else {
                msg_send![&*service, unregisterAndReturnError: &mut error]
            }
        };
        // Registering again while the user has yet to allow it may be refused;
        // it is registered all the same.
        if done || enabled && state(item) == LoginItemState::NeedsApproval {
            Ok(())
        } else {
            Err(LoginItemError::System(
                error
                    .map(|error| error.localizedDescription().to_string())
                    .unwrap_or_else(|| "the login item was not changed".to_owned()),
            ))
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::path::PathBuf;

    use super::{LoginItem, LoginItemError, LoginItemState, exec_value};

    fn entry(item: &LoginItem) -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
        Some(base.join("autostart").join(format!("{}.desktop", item.id)))
    }

    pub(super) fn state(item: &LoginItem) -> LoginItemState {
        match entry(item) {
            Some(path) if path.is_file() => LoginItemState::Enabled,
            Some(_) => LoginItemState::Disabled,
            None => LoginItemState::Unavailable,
        }
    }

    pub(super) fn set(item: &LoginItem, enabled: bool) -> Result<(), LoginItemError> {
        let path = entry(item).ok_or(LoginItemError::Unavailable)?;
        let failed = |error: std::io::Error| LoginItemError::System(error.to_string());
        if !enabled {
            return match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(failed(error)),
                _ => Ok(()),
            };
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(failed)?;
        }
        // A desktop entry is one line per key; a name cannot span lines.
        let name: String = item.name.chars().filter(|c| !c.is_control()).collect();
        let body = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={}\nX-GNOME-Autostart-enabled=true\n",
            exec_value(item),
        );
        std::fs::write(&path, body).map_err(failed)
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
mod platform {
    use super::{LoginItem, LoginItemError, LoginItemState};

    pub(super) fn state(_item: &LoginItem) -> LoginItemState {
        LoginItemState::Unavailable
    }

    pub(super) fn set(_item: &LoginItem, _enabled: bool) -> Result<(), LoginItemError> {
        Err(LoginItemError::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(program: &str, arguments: &[&str]) -> LoginItem {
        LoginItem {
            id: "example".into(),
            name: "Example".into(),
            program: program.into(),
            arguments: arguments.iter().map(|a| (*a).to_owned()).collect(),
        }
    }

    #[test]
    fn the_command_line_quotes_what_would_split() {
        assert_eq!(
            command_line(&item("/opt/app", &["--quiet"])),
            "/opt/app --quiet"
        );
        assert_eq!(
            command_line(&item(r"C:\Program Files\App\app.exe", &["a b", ""])),
            r#""C:\Program Files\App\app.exe" "a b" """#
        );
        assert_eq!(quoted(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quoted(r"dir with space\"), r#""dir with space\\""#);
    }

    /// The desktop entry rules: a reserved character quotes the argument, and
    /// what stays special between quotes takes a backslash, which the string
    /// value doubles.
    #[test]
    fn a_desktop_entry_quotes_every_reserved_character() {
        let exec = |argument: &str| exec_value(&item("/opt/app", &[argument]));
        assert_eq!(exec("--quiet=1"), "/opt/app --quiet=1");
        assert_eq!(exec("50%"), "/opt/app 50%%");
        assert_eq!(exec(""), r#"/opt/app """#);
        for reserved in " '()&;<>|~*?#".chars() {
            assert_eq!(
                exec(&format!("a{reserved}b")),
                format!(r#"/opt/app "a{reserved}b""#)
            );
        }
        for escaped in "\"$`".chars() {
            assert_eq!(
                exec(&format!("a{escaped}b")),
                format!(r#"/opt/app "a\\{escaped}b""#)
            );
        }
        assert_eq!(exec(r"a\b"), r#"/opt/app "a\\\\b""#);
        assert_eq!(exec("a\tb\nc"), r#"/opt/app "a\tb\nc""#);
    }

    #[test]
    fn a_login_item_waiting_for_approval_is_neither_on_nor_off() {
        assert_eq!(
            [0, 1, 2, 3].map(service_state),
            [
                LoginItemState::Disabled,
                LoginItemState::Enabled,
                LoginItemState::NeedsApproval,
                LoginItemState::Disabled,
            ]
        );
    }

    #[test]
    fn an_id_that_is_not_a_plain_name_is_refused() {
        let mut bad = item("/opt/app", &[]);
        bad.id = "../escape".into();
        assert_eq!(login_item_state(&bad), LoginItemState::Unavailable);
        assert_eq!(set_login_item(&bad, true), Err(LoginItemError::InvalidId));
    }
}
