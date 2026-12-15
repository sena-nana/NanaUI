//! Windows readers for the system settings.
//!
//! Reduce motion, high contrast and the wheel scroll amount are
//! `SystemParametersInfoW` reads; their
//! `WM_SETTINGCHANGE` broadcast reaches the host's per-window subclass, which
//! hands the `wparam` to [`super::observe_setting_change`]. Text size is
//! `UISettings.TextScaleFactor`, whose change event arrives on a worker
//! thread, outside the window's message stream, so it also wakes the host.

use std::sync::OnceLock;

use windows::Win32::UI::WindowsAndMessaging::{
    SYSTEM_PARAMETERS_INFO_ACTION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

use super::SystemSetting;

/// "Show animations in Windows" switched off.
pub(super) fn reduced_motion() -> Option<bool> {
    use windows::Win32::UI::WindowsAndMessaging::SPI_GETCLIENTAREAANIMATION;

    let mut animations = 0i32;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to pvParam.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut animations).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok().then_some(animations == 0)
}

/// `HCF_HIGHCONTRASTON` of `SPI_GETHIGHCONTRAST`.
pub(super) fn high_contrast() -> Option<bool> {
    const SPI_GETHIGHCONTRAST: SYSTEM_PARAMETERS_INFO_ACTION =
        SYSTEM_PARAMETERS_INFO_ACTION(0x0042);
    const HCF_HIGHCONTRASTON: u32 = 0x0000_0001;

    #[repr(C)]
    struct HighContrastW {
        cb_size: u32,
        flags: u32,
        scheme: *mut u16,
    }

    let mut info = HighContrastW {
        cb_size: std::mem::size_of::<HighContrastW>() as u32,
        flags: 0,
        scheme: std::ptr::null_mut(),
    };
    // SAFETY: SPI_GETHIGHCONTRAST writes one HIGHCONTRASTW. The scheme
    // pointer it fills in belongs to USER32, not to the caller: freeing
    // it corrupts the process heap on the next settings change.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            info.cb_size,
            Some((&raw mut info).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok().then_some(info.flags & HCF_HIGHCONTRASTON != 0)
}

/// "Lines to scroll each time" and "characters to scroll horizontally"
/// (Settings > Bluetooth & devices > Mouse), as `[horizontal, vertical]`.
/// "One screen at a time" (`WHEEL_PAGESCROLL`) has no line count; a notch
/// then scrolls the system default of three lines.
pub(super) fn wheel_scroll_lines() -> Option<[f32; 2]> {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETWHEELSCROLLCHARS, SPI_GETWHEELSCROLLLINES,
    };

    const WHEEL_PAGESCROLL: u32 = u32::MAX;
    const DEFAULT_LINES: u32 = 3;
    let read = |action| {
        let mut lines = 0u32;
        // SAFETY: both actions write one UINT to pvParam.
        let ok = unsafe {
            SystemParametersInfoW(
                action,
                0,
                Some((&raw mut lines).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        let lines = if lines == WHEEL_PAGESCROLL {
            DEFAULT_LINES
        } else {
            lines
        };
        ok.is_ok().then_some(lines as f32)
    };
    Some([
        read(SPI_GETWHEELSCROLLCHARS)?,
        read(SPI_GETWHEELSCROLLLINES)?,
    ])
}

/// "Text size" (Settings > Accessibility), 1.0 to 2.25.
pub(super) fn text_scale() -> Option<f32> {
    let settings = ui_settings()?;
    settings
        .TextScaleFactor()
        .ok()
        .and_then(|factor| super::normalized_text_scale(factor as f32))
}

/// Subscribe now, so a text-size change before the first read is not missed.
pub(super) fn observe() {
    let _ = ui_settings();
}

/// One `UISettings` for the process, subscribed to its change event. The
/// subscription lives as long as the object, which is the process.
fn ui_settings() -> Option<&'static windows::UI::ViewManagement::UISettings> {
    use windows::Foundation::TypedEventHandler;
    use windows::UI::ViewManagement::UISettings;

    static SETTINGS: OnceLock<Option<UISettings>> = OnceLock::new();
    SETTINGS
        .get_or_init(|| {
            let settings = UISettings::new().ok()?;
            let _ = settings.TextScaleFactorChanged(&TypedEventHandler::new(|_, _| {
                super::mark_and_wake(SystemSetting::TextScale);
                Ok(())
            }));
            Some(settings)
        })
        .as_ref()
}
