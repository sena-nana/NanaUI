//! Native foreground-window probe and background physical input monitor.
//!
//! Uses `nana_ui_platform` contracts (`BackgroundInputMonitor`,
//! `BackgroundInputCode`, `HeldInputTracker`) and OS APIs (Win32
//! `WH_KEYBOARD_LL` / `WH_MOUSE_LL` / `GetForegroundWindow`; macOS
//! `AXIsProcessTrusted` + `CGEventSourceKeyState` / `NSApplication`).

#[cfg(any(target_os = "windows", target_os = "macos"))]
use std::sync::Arc;
#[cfg(target_os = "windows")]
use std::sync::OnceLock;
use std::sync::{Mutex, PoisonError};

#[cfg(target_os = "windows")]
use nana_ui_platform::BackgroundWheelDirection;
#[cfg(any(target_os = "windows", target_os = "macos"))]
use nana_ui_platform::{BackgroundInputCode, BackgroundMouseButton, HeldInputTracker};
use nana_ui_platform::{
    BackgroundInputEventSink, BackgroundInputMonitor, BackgroundInputMonitorSupport,
};

/// Returns whether the current process owns the OS foreground / active window.
pub fn is_application_foreground() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows_is_application_foreground()
    }
    #[cfg(target_os = "macos")]
    {
        macos_is_application_foreground()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        false
    }
}

#[cfg(target_os = "windows")]
fn windows_is_application_foreground() -> bool {
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return false;
    }
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid == unsafe { GetCurrentProcessId() }
}

#[cfg(target_os = "macos")]
fn macos_is_application_foreground() -> bool {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    MainThreadMarker::new()
        .map(|mtm| NSApplication::sharedApplication(mtm).isActive())
        .unwrap_or(false)
}

/// Native OS implementation of [`BackgroundInputMonitor`].
pub struct NativeBackgroundInputMonitor {
    state: Mutex<MonitorState>,
}

#[derive(Default)]
struct MonitorState {
    running: bool,
    #[cfg(target_os = "windows")]
    thread_id: Option<u32>,
    #[cfg(target_os = "windows")]
    join: Option<std::thread::JoinHandle<()>>,
    #[cfg(target_os = "macos")]
    stop_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
    #[cfg(target_os = "macos")]
    join: Option<std::thread::JoinHandle<()>>,
}

impl Default for NativeBackgroundInputMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeBackgroundInputMonitor {
    pub const fn new() -> Self {
        Self {
            state: Mutex::new(MonitorState {
                running: false,
                #[cfg(target_os = "windows")]
                thread_id: None,
                #[cfg(target_os = "windows")]
                join: None,
                #[cfg(target_os = "macos")]
                stop_flag: None,
                #[cfg(target_os = "macos")]
                join: None,
            }),
        }
    }
}

impl Drop for NativeBackgroundInputMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

impl BackgroundInputMonitor for NativeBackgroundInputMonitor {
    fn support(&self) -> BackgroundInputMonitorSupport {
        #[cfg(target_os = "windows")]
        {
            BackgroundInputMonitorSupport::Supported
        }
        #[cfg(target_os = "macos")]
        {
            if macos_ax_trusted() {
                BackgroundInputMonitorSupport::Supported
            } else {
                BackgroundInputMonitorSupport::PermissionRequired
            }
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            BackgroundInputMonitorSupport::Unsupported
        }
    }

    fn start(&self, sink: BackgroundInputEventSink) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            self.start_windows(sink)
        }
        #[cfg(target_os = "macos")]
        {
            self.start_macos(sink)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let _ = sink;
            Err("background input monitoring is not supported on this platform".into())
        }
    }

    fn stop(&self) {
        #[cfg(target_os = "windows")]
        self.stop_windows();
        #[cfg(target_os = "macos")]
        self.stop_macos();
    }

    fn is_running(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .running
    }
}

#[cfg(target_os = "windows")]
struct WinHookDispatch {
    sink: BackgroundInputEventSink,
    held: Mutex<HeldInputTracker>,
}

#[cfg(target_os = "windows")]
fn win_hook_dispatch() -> &'static Mutex<Option<Arc<WinHookDispatch>>> {
    static DISPATCH: OnceLock<Mutex<Option<Arc<WinHookDispatch>>>> = OnceLock::new();
    DISPATCH.get_or_init(|| Mutex::new(None))
}

#[cfg(target_os = "windows")]
impl NativeBackgroundInputMonitor {
    fn start_windows(&self, sink: BackgroundInputEventSink) -> Result<(), String> {
        self.stop_windows();
        let dispatch = Arc::new(WinHookDispatch {
            sink,
            held: Mutex::new(HeldInputTracker::new()),
        });
        {
            let mut slot = win_hook_dispatch()
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *slot = Some(dispatch);
        }

        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<u32, String>>();
        let join = std::thread::Builder::new()
            .name("nana-bg-input-hook".into())
            .spawn(move || {
                use windows::Win32::System::Threading::GetCurrentThreadId;
                use windows::Win32::UI::WindowsAndMessaging::{
                    GetMessageW, MSG, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL,
                    WH_MOUSE_LL,
                };

                let tid = unsafe { GetCurrentThreadId() };
                let kbd = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(win_kbd_proc), None, 0) };
                let Ok(kbd_hook) = kbd else {
                    let _ = ready_tx.send(Err("SetWindowsHookExW(WH_KEYBOARD_LL) failed".into()));
                    return;
                };
                let mouse =
                    unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(win_mouse_proc), None, 0) };
                let Ok(mouse_hook) = mouse else {
                    unsafe {
                        let _ = UnhookWindowsHookEx(kbd_hook);
                    }
                    let _ = ready_tx.send(Err("SetWindowsHookExW(WH_MOUSE_LL) failed".into()));
                    return;
                };
                let _ = ready_tx.send(Ok(tid));
                let mut msg = MSG::default();
                while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {}
                unsafe {
                    let _ = UnhookWindowsHookEx(mouse_hook);
                    let _ = UnhookWindowsHookEx(kbd_hook);
                }
            })
            .map_err(|e| e.to_string())?;

        match ready_rx.recv() {
            Ok(Ok(tid)) => {
                let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                guard.running = true;
                guard.thread_id = Some(tid);
                guard.join = Some(join);
                Ok(())
            }
            Ok(Err(err)) => {
                let _ = join.join();
                let mut slot = win_hook_dispatch()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                *slot = None;
                Err(err)
            }
            Err(_) => {
                let _ = join.join();
                Err("background input hook thread exited prematurely".into())
            }
        }
    }

    fn stop_windows(&self) {
        let (tid, join) = {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            guard.running = false;
            (guard.thread_id.take(), guard.join.take())
        };
        if let Some(tid) = tid {
            use windows::Win32::Foundation::{LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(join) = join {
            let _ = join.join();
        }
        if let Some(dispatch) = win_hook_dispatch()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let released = dispatch
                .held
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .release_all();
            for event in released {
                (dispatch.sink)(event);
            }
        }
    }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn win_kbd_proc(
    code: i32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN,
        WM_SYSKEYUP,
    };

    if code >= 0 && lparam.0 != 0 {
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let msg = wparam.0 as u32;
        let pressed = match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN => Some(true),
            WM_KEYUP | WM_SYSKEYUP => Some(false),
            _ => None,
        };
        if let Some(pressed) = pressed {
            let extended = (info.flags.0 & LLKHF_EXTENDED.0) != 0;
            if let Some(w3c) =
                win32_vk_to_physical_key(info.vkCode as u16, info.scanCode as u16, extended)
                && let Some(dispatch) = win_hook_dispatch()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
            {
                let event = dispatch
                    .held
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .record_edge(BackgroundInputCode::physical_key(w3c), pressed);
                if let Some(ev) = event {
                    (dispatch.sink)(ev);
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn win_mouse_proc(
    code: i32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, MSLLHOOKSTRUCT, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
        WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
    };

    if code >= 0 && lparam.0 != 0 {
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let msg = wparam.0 as u32;
        let button_edge = match msg {
            WM_LBUTTONDOWN => Some((
                BackgroundInputCode::mouse(BackgroundMouseButton::Left),
                true,
            )),
            WM_LBUTTONUP => Some((
                BackgroundInputCode::mouse(BackgroundMouseButton::Left),
                false,
            )),
            WM_RBUTTONDOWN => Some((
                BackgroundInputCode::mouse(BackgroundMouseButton::Right),
                true,
            )),
            WM_RBUTTONUP => Some((
                BackgroundInputCode::mouse(BackgroundMouseButton::Right),
                false,
            )),
            WM_MBUTTONDOWN => Some((
                BackgroundInputCode::mouse(BackgroundMouseButton::Middle),
                true,
            )),
            WM_MBUTTONUP => Some((
                BackgroundInputCode::mouse(BackgroundMouseButton::Middle),
                false,
            )),
            WM_XBUTTONDOWN | WM_XBUTTONUP => {
                let xbutton = ((info.mouseData >> 16) & 0xFFFF) as u16;
                let btn = match xbutton {
                    1 => BackgroundMouseButton::Back,
                    2 => BackgroundMouseButton::Forward,
                    other => BackgroundMouseButton::Other(other),
                };
                Some((BackgroundInputCode::mouse(btn), msg == WM_XBUTTONDOWN))
            }
            _ => None,
        };
        if let Some((input_code, pressed)) = button_edge
            && let Some(dispatch) = win_hook_dispatch()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        {
            let event = dispatch
                .held
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .record_edge(input_code, pressed);
            if let Some(ev) = event {
                (dispatch.sink)(ev);
            }
        } else if matches!(msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
            let delta = ((info.mouseData >> 16) & 0xFFFF) as i16;
            if delta != 0
                && let Some(dispatch) = win_hook_dispatch()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
            {
                let dir = match (msg == WM_MOUSEHWHEEL, delta > 0) {
                    (false, true) => BackgroundWheelDirection::Up,
                    (false, false) => BackgroundWheelDirection::Down,
                    (true, true) => BackgroundWheelDirection::Right,
                    (true, false) => BackgroundWheelDirection::Left,
                };
                (dispatch.sink)(nana_ui_platform::BackgroundInputEvent {
                    code: BackgroundInputCode::wheel(dir),
                    state: nana_ui_platform::KeyState::Pressed,
                    is_repeat: false,
                });
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Maps a Win32 virtual key + scan code + extended flag to a W3C physical `.code`.
#[cfg(target_os = "windows")]
pub fn win32_vk_to_physical_key(vk: u16, scan_code: u16, extended: bool) -> Option<&'static str> {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;

    let key = VIRTUAL_KEY(vk);
    Some(match key {
        VK_A => "KeyA",
        VK_B => "KeyB",
        VK_C => "KeyC",
        VK_D => "KeyD",
        VK_E => "KeyE",
        VK_F => "KeyF",
        VK_G => "KeyG",
        VK_H => "KeyH",
        VK_I => "KeyI",
        VK_J => "KeyJ",
        VK_K => "KeyK",
        VK_L => "KeyL",
        VK_M => "KeyM",
        VK_N => "KeyN",
        VK_O => "KeyO",
        VK_P => "KeyP",
        VK_Q => "KeyQ",
        VK_R => "KeyR",
        VK_S => "KeyS",
        VK_T => "KeyT",
        VK_U => "KeyU",
        VK_V => "KeyV",
        VK_W => "KeyW",
        VK_X => "KeyX",
        VK_Y => "KeyY",
        VK_Z => "KeyZ",
        VK_0 => "Digit0",
        VK_1 => "Digit1",
        VK_2 => "Digit2",
        VK_3 => "Digit3",
        VK_4 => "Digit4",
        VK_5 => "Digit5",
        VK_6 => "Digit6",
        VK_7 => "Digit7",
        VK_8 => "Digit8",
        VK_9 => "Digit9",
        VK_F1 => "F1",
        VK_F2 => "F2",
        VK_F3 => "F3",
        VK_F4 => "F4",
        VK_F5 => "F5",
        VK_F6 => "F6",
        VK_F7 => "F7",
        VK_F8 => "F8",
        VK_F9 => "F9",
        VK_F10 => "F10",
        VK_F11 => "F11",
        VK_F12 => "F12",
        VK_F13 => "F13",
        VK_F14 => "F14",
        VK_F15 => "F15",
        VK_F16 => "F16",
        VK_F17 => "F17",
        VK_F18 => "F18",
        VK_F19 => "F19",
        VK_F20 => "F20",
        VK_F21 => "F21",
        VK_F22 => "F22",
        VK_F23 => "F23",
        VK_F24 => "F24",
        VK_SPACE => "Space",
        VK_TAB => "Tab",
        VK_BACK => "Backspace",
        VK_ESCAPE => "Escape",
        VK_CAPITAL => "CapsLock",
        VK_RETURN => {
            if extended {
                "NumpadEnter"
            } else {
                "Enter"
            }
        }
        VK_LSHIFT => "ShiftLeft",
        VK_RSHIFT => "ShiftRight",
        VK_SHIFT => {
            if scan_code == 0x36 {
                "ShiftRight"
            } else {
                "ShiftLeft"
            }
        }
        VK_LCONTROL => {
            if scan_code == 0x21D {
                return None;
            }
            "ControlLeft"
        }
        VK_RCONTROL => "ControlRight",
        VK_CONTROL => {
            if extended {
                "ControlRight"
            } else {
                "ControlLeft"
            }
        }
        VK_LMENU => "AltLeft",
        VK_RMENU => "AltRight",
        VK_MENU => {
            if extended {
                "AltRight"
            } else {
                "AltLeft"
            }
        }
        VK_LWIN => "MetaLeft",
        VK_RWIN => "MetaRight",
        VK_UP => {
            if extended {
                "ArrowUp"
            } else {
                "Numpad8"
            }
        }
        VK_DOWN => {
            if extended {
                "ArrowDown"
            } else {
                "Numpad2"
            }
        }
        VK_LEFT => {
            if extended {
                "ArrowLeft"
            } else {
                "Numpad4"
            }
        }
        VK_RIGHT => {
            if extended {
                "ArrowRight"
            } else {
                "Numpad6"
            }
        }
        VK_HOME => {
            if extended {
                "Home"
            } else {
                "Numpad7"
            }
        }
        VK_END => {
            if extended {
                "End"
            } else {
                "Numpad1"
            }
        }
        VK_PRIOR => {
            if extended {
                "PageUp"
            } else {
                "Numpad9"
            }
        }
        VK_NEXT => {
            if extended {
                "PageDown"
            } else {
                "Numpad3"
            }
        }
        VK_INSERT => {
            if extended {
                "Insert"
            } else {
                "Numpad0"
            }
        }
        VK_DELETE => {
            if extended {
                "Delete"
            } else {
                "NumpadDecimal"
            }
        }
        VK_CLEAR => {
            if !extended {
                "Numpad5"
            } else {
                return None;
            }
        }
        VK_NUMPAD0 => "Numpad0",
        VK_NUMPAD1 => "Numpad1",
        VK_NUMPAD2 => "Numpad2",
        VK_NUMPAD3 => "Numpad3",
        VK_NUMPAD4 => "Numpad4",
        VK_NUMPAD5 => "Numpad5",
        VK_NUMPAD6 => "Numpad6",
        VK_NUMPAD7 => "Numpad7",
        VK_NUMPAD8 => "Numpad8",
        VK_NUMPAD9 => "Numpad9",
        VK_ADD => "NumpadAdd",
        VK_SUBTRACT => "NumpadSubtract",
        VK_MULTIPLY => "NumpadMultiply",
        VK_DIVIDE => "NumpadDivide",
        VK_DECIMAL => "NumpadDecimal",
        VK_NUMLOCK => "NumLock",
        VK_SCROLL => "ScrollLock",
        VK_PAUSE => "Pause",
        VK_SNAPSHOT => "PrintScreen",
        VK_APPS => "ContextMenu",
        VK_OEM_MINUS => "Minus",
        VK_OEM_PLUS => "Equal",
        VK_OEM_4 => "BracketLeft",
        VK_OEM_6 => "BracketRight",
        VK_OEM_5 => "Backslash",
        VK_OEM_102 => "IntlBackslash",
        VK_OEM_1 => "Semicolon",
        VK_OEM_7 => "Quote",
        VK_OEM_3 => "Backquote",
        VK_OEM_COMMA => "Comma",
        VK_OEM_PERIOD => "Period",
        VK_OEM_2 => "Slash",
        _ => return None,
    })
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::win32_vk_to_physical_key;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;

    #[test]
    fn win32_vk_mapping_distinguishes_sided_modifiers_and_numpad_nav_keys() {
        assert_eq!(
            win32_vk_to_physical_key(VK_LCONTROL.0, 0x1D, false),
            Some("ControlLeft")
        );
        assert_eq!(
            win32_vk_to_physical_key(VK_RCONTROL.0, 0x1D, true),
            Some("ControlRight")
        );
        assert_eq!(
            win32_vk_to_physical_key(VK_CONTROL.0, 0x1D, false),
            Some("ControlLeft")
        );
        assert_eq!(
            win32_vk_to_physical_key(VK_CONTROL.0, 0x1D, true),
            Some("ControlRight")
        );
        // Synthetic AltGr left-Ctrl prefix uses scan code 0x21D and is ignored.
        assert_eq!(win32_vk_to_physical_key(VK_LCONTROL.0, 0x21D, false), None);

        assert_eq!(
            win32_vk_to_physical_key(VK_LSHIFT.0, 0x2A, false),
            Some("ShiftLeft")
        );
        assert_eq!(
            win32_vk_to_physical_key(VK_RSHIFT.0, 0x36, false),
            Some("ShiftRight")
        );
        assert_eq!(
            win32_vk_to_physical_key(VK_LMENU.0, 0x38, false),
            Some("AltLeft")
        );
        assert_eq!(
            win32_vk_to_physical_key(VK_RMENU.0, 0x38, true),
            Some("AltRight")
        );
        assert_eq!(
            win32_vk_to_physical_key(VK_LWIN.0, 0x5B, true),
            Some("MetaLeft")
        );
        assert_eq!(
            win32_vk_to_physical_key(VK_RWIN.0, 0x5C, true),
            Some("MetaRight")
        );

        assert_eq!(
            win32_vk_to_physical_key(VK_RETURN.0, 0x1C, false),
            Some("Enter")
        );
        assert_eq!(
            win32_vk_to_physical_key(VK_RETURN.0, 0x1C, true),
            Some("NumpadEnter")
        );

        assert_eq!(
            win32_vk_to_physical_key(VK_UP.0, 0x48, true),
            Some("ArrowUp")
        );
        assert_eq!(
            win32_vk_to_physical_key(VK_UP.0, 0x48, false),
            Some("Numpad8")
        );
        assert_eq!(
            win32_vk_to_physical_key(VK_INSERT.0, 0x52, true),
            Some("Insert")
        );
        assert_eq!(
            win32_vk_to_physical_key(VK_INSERT.0, 0x52, false),
            Some("Numpad0")
        );
        assert_eq!(
            win32_vk_to_physical_key(VK_CLEAR.0, 0x4C, false),
            Some("Numpad5")
        );
    }
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn CGEventSourceKeyState(state_id: u32, key: u16) -> bool;
    fn CGEventSourceButtonState(state_id: u32, button: u32) -> bool;
}

#[cfg(target_os = "macos")]
fn macos_ax_trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

#[cfg(target_os = "macos")]
impl NativeBackgroundInputMonitor {
    fn start_macos(&self, sink: BackgroundInputEventSink) -> Result<(), String> {
        if !macos_ax_trusted() {
            return Err("macOS Accessibility permission is required".into());
        }
        self.stop_macos();
        let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop_flag);
        let join = std::thread::Builder::new()
            .name("nana-bg-input-macos".into())
            .spawn(move || {
                const COMBINED_SESSION_STATE: u32 = 0;
                let mut tracker = HeldInputTracker::new();
                while !thread_stop.load(std::sync::atomic::Ordering::Acquire) {
                    let mut held = Vec::new();
                    for &(keycode, w3c) in MACOS_KEYCODE_MAP {
                        if unsafe { CGEventSourceKeyState(COMBINED_SESSION_STATE, keycode) } {
                            held.push(BackgroundInputCode::physical_key(w3c));
                        }
                    }
                    for &(button, btn_kind) in &[
                        (0u32, BackgroundMouseButton::Left),
                        (1u32, BackgroundMouseButton::Right),
                        (2u32, BackgroundMouseButton::Middle),
                        (3u32, BackgroundMouseButton::Back),
                        (4u32, BackgroundMouseButton::Forward),
                    ] {
                        if unsafe { CGEventSourceButtonState(COMBINED_SESSION_STATE, button) } {
                            held.push(BackgroundInputCode::mouse(btn_kind));
                        }
                    }
                    for event in tracker.reconcile_snapshot(&held) {
                        sink(event);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
                for event in tracker.release_all() {
                    sink(event);
                }
            })
            .map_err(|e| e.to_string())?;
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.running = true;
        guard.stop_flag = Some(stop_flag);
        guard.join = Some(join);
        Ok(())
    }

    fn stop_macos(&self) {
        let (stop_flag, join) = {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            guard.running = false;
            (guard.stop_flag.take(), guard.join.take())
        };
        if let Some(flag) = stop_flag {
            flag.store(true, std::sync::atomic::Ordering::Release);
        }
        if let Some(join) = join {
            let _ = join.join();
        }
    }
}

#[cfg(target_os = "macos")]
const MACOS_KEYCODE_MAP: &[(u16, &str)] = &[
    (0x00, "KeyA"),
    (0x0B, "KeyB"),
    (0x08, "KeyC"),
    (0x02, "KeyD"),
    (0x0E, "KeyE"),
    (0x03, "KeyF"),
    (0x05, "KeyG"),
    (0x04, "KeyH"),
    (0x22, "KeyI"),
    (0x26, "KeyJ"),
    (0x28, "KeyK"),
    (0x25, "KeyL"),
    (0x2E, "KeyM"),
    (0x2D, "KeyN"),
    (0x1F, "KeyO"),
    (0x23, "KeyP"),
    (0x0C, "KeyQ"),
    (0x0F, "KeyR"),
    (0x01, "KeyS"),
    (0x11, "KeyT"),
    (0x20, "KeyU"),
    (0x09, "KeyV"),
    (0x0D, "KeyW"),
    (0x07, "KeyX"),
    (0x10, "KeyY"),
    (0x06, "KeyZ"),
    (0x1D, "Digit0"),
    (0x12, "Digit1"),
    (0x13, "Digit2"),
    (0x14, "Digit3"),
    (0x15, "Digit4"),
    (0x17, "Digit5"),
    (0x16, "Digit6"),
    (0x1A, "Digit7"),
    (0x1C, "Digit8"),
    (0x19, "Digit9"),
    (0x31, "Space"),
    (0x24, "Enter"),
    (0x30, "Tab"),
    (0x33, "Backspace"),
    (0x35, "Escape"),
    (0x38, "ShiftLeft"),
    (0x3C, "ShiftRight"),
    (0x3B, "ControlLeft"),
    (0x3E, "ControlRight"),
    (0x3A, "AltLeft"),
    (0x3D, "AltRight"),
    (0x37, "MetaLeft"),
    (0x36, "MetaRight"),
    (0x7E, "ArrowUp"),
    (0x7D, "ArrowDown"),
    (0x7B, "ArrowLeft"),
    (0x7C, "ArrowRight"),
    (0x7A, "F1"),
    (0x78, "F2"),
    (0x63, "F3"),
    (0x76, "F4"),
    (0x60, "F5"),
    (0x61, "F6"),
    (0x62, "F7"),
    (0x64, "F8"),
    (0x65, "F9"),
    (0x6D, "F10"),
    (0x67, "F11"),
    (0x6F, "F12"),
];
