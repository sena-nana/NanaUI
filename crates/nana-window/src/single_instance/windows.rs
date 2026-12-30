//! `WM_COPYDATA` to a message-only window on a thread of its own.

use std::cell::RefCell;
use std::ffi::{OsString, c_void};
use std::fs::File;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Instant;

use windows::Win32::Foundation::{
    ERROR_TIMEOUT, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW,
    DestroyWindow, DispatchMessageW, FindWindowExW, GetMessageW, GetWindowThreadProcessId,
    HWND_MESSAGE, MSG, MSGFLT_ALLOW, PostMessageW, PostQuitMessage, RegisterClassW, SMTO_NORMAL,
    SendMessageTimeoutW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COPYDATA, WM_DESTROY,
    WNDCLASSW,
};
use windows::core::PCWSTR;

use super::{Handover, LaunchInbox, LaunchRequest, MAX_REQUEST, directory_key};
use crate::win32::wide;

pub(super) const SUPPORTED: bool = true;

const CLASS: &str = "NanaSingleInstance";
/// Tells this message from any other `WM_COPYDATA`.
const REQUEST: usize = 0x4E41_4E41;
const TAKEN: isize = 1;

thread_local! {
    static INBOX: RefCell<Option<LaunchInbox>> = const { RefCell::new(None) };
}

pub(super) struct Listener {
    /// The window's handle value: a window belongs to its thread, but any
    /// thread may post to it.
    window: usize,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    pub(super) fn start(
        directory: &Path,
        _lock: &mut File,
        inbox: LaunchInbox,
    ) -> Result<Self, String> {
        let title = window_title(directory);
        let (ready, started) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("nana-single-instance".into())
            .spawn(move || {
                INBOX.set(Some(inbox));
                let window = create_window(&title);
                let created = window.as_ref().map(|window| window.0 as usize);
                let running = created.is_ok();
                let _ = ready.send(created.map_err(ToString::to_string));
                if running {
                    run_messages();
                }
            })
            .map_err(|error| error.to_string())?;
        let window = started
            .recv()
            .map_err(|_| "the single-instance thread stopped".to_owned())??;
        Ok(Self {
            window,
            thread: Some(thread),
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let window = HWND(self.window as *mut c_void);
        // SAFETY: posting to a window handle has no memory requirements.
        let posted = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok();
        if let Some(thread) = self.thread.take()
            && posted
        {
            let _ = thread.join();
        }
    }
}

fn run_messages() {
    let mut message = MSG::default();
    // SAFETY: `message` is valid for each call; the loop ends with WM_QUIT (0)
    // or an error (-1).
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
    }
}

fn create_window(title: &str) -> windows::core::Result<HWND> {
    let class = wide(CLASS);
    let title = wide(title);
    // SAFETY: the strings outlive the calls; a second registration of the
    // class fails harmlessly and the first is used.
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).map(Into::into).unwrap_or_default();
        let definition = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&definition);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance),
            None,
        )?;
        // An elevated instance still answers a start that is not.
        let _ = ChangeWindowMessageFilterEx(window, WM_COPYDATA, MSGFLT_ALLOW, None);
        Ok(window)
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_COPYDATA => {
            // SAFETY: the system passes a COPYDATASTRUCT it keeps valid, with
            // its data, until this returns.
            let request = unsafe { (lparam.0 as *const COPYDATASTRUCT).as_ref() }
                .filter(|data| data.dwData == REQUEST && !data.lpData.is_null())
                .filter(|data| data.cbData as usize <= MAX_REQUEST)
                .and_then(|data| {
                    // SAFETY: as above, `lpData` holds `cbData` bytes.
                    decode(unsafe {
                        std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize)
                    })
                });
            let taken = request.is_some_and(|request| {
                INBOX.with_borrow(|inbox| inbox.as_ref().is_some_and(|inbox| inbox.push(request)))
            });
            LRESULT(if taken { TAKEN } else { 0 })
        }
        WM_CLOSE => {
            // SAFETY: this window, on its own thread.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends this thread's message loop.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: forwarding the procedure's own arguments.
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

/// Hand `message` to the running instance and wait until `deadline` for its
/// answer.
pub(super) fn forward(directory: &Path, message: &[u8], deadline: Instant) -> Handover {
    let class = wide(CLASS);
    let title = wide(&window_title(directory));
    let Ok(length) = u32::try_from(message.len()) else {
        return Handover::NotTaken;
    };
    let data = COPYDATASTRUCT {
        dwData: REQUEST,
        cbData: length,
        lpData: message.as_ptr().cast_mut().cast(),
    };
    // SAFETY: the strings and `data` outlive the synchronous calls.
    unsafe {
        let Ok(window) = FindWindowExW(
            Some(HWND_MESSAGE),
            None,
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
        ) else {
            return Handover::NotTaken;
        };
        // The user just started this process, so it may take the foreground;
        // pass that on, or the instance's window would only flash in the
        // taskbar.
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        let _ = AllowSetForegroundWindow(process);
        let remaining = deadline.saturating_duration_since(Instant::now());
        let mut answer = 0;
        // Not SMTO_ABORTIFHUNG: an instance that stalls answers once it goes on.
        let sent = SendMessageTimeoutW(
            window,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM((&raw const data) as isize),
            SMTO_NORMAL,
            u32::try_from(remaining.as_millis())
                .unwrap_or(u32::MAX)
                .max(1),
            Some(&mut answer),
        );
        // A message whose wait timed out stays queued for the window.
        if sent.0 == 0 && GetLastError() == ERROR_TIMEOUT {
            Handover::Unanswered
        } else if sent.0 != 0 && answer as isize == TAKEN {
            Handover::Taken
        } else {
            Handover::NotTaken
        }
    }
}

/// Paths differ in case only here, and still name one directory.
fn window_title(directory: &Path) -> String {
    let path = directory.to_string_lossy().to_lowercase();
    directory_key(path.bytes())
}

/// UTF-16 strings, each ended by NUL, which no argument or path can hold: the
/// working directory (empty when unknown), then the arguments.
pub(super) fn encode(request: &LaunchRequest) -> Vec<u8> {
    let directory = request.working_directory.as_deref().map(Path::as_os_str);
    std::iter::once(directory.unwrap_or_default())
        .chain(request.arguments.iter().map(OsString::as_os_str))
        .flat_map(|part| part.encode_wide().chain(std::iter::once(0)))
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn decode(message: &[u8]) -> Option<LaunchRequest> {
    let (units, []) = message.as_chunks::<2>() else {
        return None;
    };
    let units: Vec<u16> = units.iter().copied().map(u16::from_le_bytes).collect();
    let mut parts = units
        .strip_suffix(&[0])?
        .split(|unit| *unit == 0)
        .map(OsString::from_wide);
    let directory = parts.next()?;
    Some(LaunchRequest {
        working_directory: (!directory.is_empty()).then(|| directory.into()),
        arguments: parts.collect(),
    })
}
