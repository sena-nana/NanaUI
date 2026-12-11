//! The system settings a host follows, behind one observer.
//!
//! [`SystemSettings`] reads each setting from the platform and records which
//! of them may have changed in one bit set. A platform source marks its
//! settings when the system reports a change; the host takes the set at its
//! next turn, reads the marked settings again and compares them with the
//! values it holds, so a report that moved nothing delivers nothing.
//!
//! | Setting | Windows | macOS | Linux |
//! | --- | --- | --- | --- |
//! | reduce motion | `SPI_GETCLIENTAREAANIMATION` | `NSWorkspace` display option | portal `reduced-motion` |
//! | high contrast | `SPI_GETHIGHCONTRAST` | `NSWorkspace` display option | portal `high-contrast` |
//! | reduce transparency | not reported | `NSWorkspace` display option | not reported |
//! | text size | `UISettings.TextScaleFactor` | none | none |
//! | wheel scroll amount | `SPI_GETWHEELSCROLLLINES` / `SPI_GETWHEELSCROLLCHARS` | none | none |
//!
//! A setting the platform does not report reads `None`. Windows'
//! "Transparency effects" switch is a personalization setting, not an
//! accessibility preference NanaUI reads; macOS has no system-wide text size
//! (Dynamic Type is iOS only) and Linux desktops have no portable one.
//!
//! Changes that arrive inside the host's event loop (the Windows
//! `WM_SETTINGCHANGE` broadcast, the macOS workspace notification on the main
//! run loop) only mark. Changes that arrive on another thread (the Windows
//! `UISettings` event, the Linux portal signal) also call the waker
//! [`SystemSettings::observe`] installed, or they would wait for the next
//! event. The platform listeners live as long as the process.
//!
//! High contrast is not DirectWrite text gamma (`system_contrast`). NanaUI
//! does not apply the text-size factor itself; an application that offers
//! "follow system" scaling reads it and sets its own zoom.
//!
//! The wheel scroll amount is how many lines one wheel notch scrolls. It
//! applies to scrolling only: a wheel event itself reports notches, so a
//! zoom, a value step or anything else the wheel drives moves the same
//! amount whatever the user set here. macOS and Linux scale the wheel in the
//! system before it reaches the window and report none.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, PoisonError};

#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

/// One system setting [`SystemSettings`] reads and observes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SystemSetting {
    /// The user asked the system to reduce motion.
    ReducedMotion,
    /// The system paints in a high-contrast theme.
    HighContrast,
    /// The user asked the system to reduce transparency.
    ReducedTransparency,
    /// The system text-size factor.
    TextScale,
    /// How many lines one wheel notch scrolls.
    WheelScrollLines,
}

impl SystemSetting {
    /// Every setting, in bit order.
    pub const ALL: [Self; 5] = [
        Self::ReducedMotion,
        Self::HighContrast,
        Self::ReducedTransparency,
        Self::TextScale,
        Self::WheelScrollLines,
    ];

    const fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// The settings that may have changed: one bit per [`SystemSetting`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SystemSettingChanges(u8);

impl SystemSettingChanges {
    /// No setting.
    pub const NONE: Self = Self(0);

    /// This set and `setting`.
    #[must_use]
    pub const fn with(self, setting: SystemSetting) -> Self {
        Self(self.0 | setting.bit())
    }

    /// Whether `setting` is in the set.
    pub const fn contains(self, setting: SystemSetting) -> bool {
        self.0 & setting.bit() != 0
    }

    /// Whether no setting is in the set.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl From<SystemSetting> for SystemSettingChanges {
    fn from(setting: SystemSetting) -> Self {
        Self::NONE.with(setting)
    }
}

/// The settings marked since the last [`SystemSettings::take_changes`].
static CHANGED: AtomicU8 = AtomicU8::new(0);

type Waker = Box<dyn Fn() + Send + Sync>;

/// Called from a platform listener's thread; `None` until a host observes.
static WAKER: Mutex<Option<Waker>> = Mutex::new(None);

/// High contrast as forced by a test: `0` follows the platform, `1` forces
/// off, `2` forces on.
static FORCED_HIGH_CONTRAST: AtomicU8 = AtomicU8::new(0);

/// The process's system-settings observer.
///
/// The settings and their listeners are process-wide, so this is a namespace,
/// not a value: any reader sees the same platform state.
pub struct SystemSettings;

impl SystemSettings {
    /// Install every platform listener, and `waker` as what wakes the host's
    /// event loop when a change arrives outside it. A later call replaces the
    /// earlier waker. Reading a setting installs its own platform's listener
    /// too, so a host that never calls this still observes the changes that
    /// arrive inside its event loop.
    pub fn observe(waker: impl Fn() + Send + Sync + 'static) {
        *WAKER.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(waker));
        #[cfg(target_os = "windows")]
        windows::observe();
        #[cfg(target_os = "macos")]
        macos::observe();
        #[cfg(target_os = "linux")]
        linux::observe();
    }

    /// The settings that may have changed since the last call. The caller
    /// reads each one again and compares: a mark is not a new value.
    pub fn take_changes() -> SystemSettingChanges {
        SystemSettingChanges(CHANGED.swap(0, Ordering::AcqRel))
    }

    /// Whether the user asked the system to reduce motion; `None` when the
    /// platform does not report the preference.
    pub fn reduced_motion() -> Option<bool> {
        #[cfg(target_os = "windows")]
        {
            windows::reduced_motion()
        }
        #[cfg(target_os = "macos")]
        {
            Some(macos::display_option(macos::DisplayOption::ReduceMotion))
        }
        #[cfg(target_os = "linux")]
        {
            linux::reduced_motion()
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            None
        }
    }

    /// Whether the operating system is painting in a high-contrast theme;
    /// `None` when the platform does not report the flag. A test may force
    /// the value with [`Self::force_high_contrast`].
    pub fn high_contrast() -> Option<bool> {
        match FORCED_HIGH_CONTRAST.load(Ordering::Acquire) {
            1 => return Some(false),
            2 => return Some(true),
            _ => {}
        }
        #[cfg(target_os = "windows")]
        {
            windows::high_contrast()
        }
        #[cfg(target_os = "macos")]
        {
            Some(macos::display_option(
                macos::DisplayOption::IncreaseContrast,
            ))
        }
        #[cfg(target_os = "linux")]
        {
            linux::high_contrast()
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            None
        }
    }

    /// Force the high-contrast flag tests and hosts observe. `None` reads the
    /// platform again.
    pub fn force_high_contrast(value: Option<bool>) {
        FORCED_HIGH_CONTRAST.store(
            match value {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            },
            Ordering::Release,
        );
    }

    /// Whether the user asked the system to reduce transparency; `None` when
    /// the platform does not report the preference (every one but macOS).
    pub fn reduced_transparency() -> Option<bool> {
        #[cfg(target_os = "macos")]
        {
            Some(macos::display_option(
                macos::DisplayOption::ReduceTransparency,
            ))
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    /// The system text-size factor, `1.0` meaning the default size. `None`
    /// when the platform has no system text size (macOS, Linux) or the read
    /// failed; callers treat that as `1.0`.
    pub fn text_scale() -> Option<f32> {
        #[cfg(target_os = "windows")]
        {
            windows::text_scale()
        }
        #[cfg(not(target_os = "windows"))]
        {
            None
        }
    }

    /// How far one wheel notch scrolls, in lines: `[horizontal, vertical]`.
    /// Scrolling multiplies a notch by it; nothing else the wheel drives
    /// does. `None` when the platform has no such setting (macOS and Linux
    /// scale the wheel before the window sees it) or the read failed;
    /// callers treat that as one line a notch.
    pub fn wheel_scroll_lines() -> Option<[f32; 2]> {
        #[cfg(target_os = "windows")]
        {
            windows::wheel_scroll_lines()
        }
        #[cfg(not(target_os = "windows"))]
        {
            None
        }
    }
}

/// Mark `changes` for the next [`SystemSettings::take_changes`]. For a change
/// reported inside the host's event loop, which needs no wake.
#[cfg(any(target_os = "windows", target_os = "macos", test))]
fn mark(changes: impl Into<SystemSettingChanges>) {
    CHANGED.fetch_or(changes.into().0, Ordering::AcqRel);
}

/// Mark `changes` and wake the host. For a change reported on another thread.
#[cfg(any(target_os = "windows", target_os = "linux", test))]
fn mark_and_wake(changes: impl Into<SystemSettingChanges>) {
    CHANGED.fetch_or(changes.into().0, Ordering::AcqRel);
    if let Some(wake) = WAKER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        wake();
    }
}

#[cfg(any(target_os = "windows", test))]
const SPI_SETHIGHCONTRAST: usize = 0x0043;
#[cfg(any(target_os = "windows", test))]
const SPI_SETCLIENTAREAANIMATION: usize = 0x1043;
#[cfg(any(target_os = "windows", test))]
const SPI_SETWHEELSCROLLLINES: usize = 0x0069;
#[cfg(any(target_os = "windows", test))]
const SPI_SETWHEELSCROLLCHARS: usize = 0x006D;

/// Record a `WM_SETTINGCHANGE` broadcast whose `wparam` names the setting.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn observe_setting_change(wparam: usize) {
    match wparam {
        SPI_SETCLIENTAREAANIMATION => mark(SystemSetting::ReducedMotion),
        SPI_SETHIGHCONTRAST => mark(SystemSetting::HighContrast),
        SPI_SETWHEELSCROLLLINES | SPI_SETWHEELSCROLLCHARS => {
            mark(SystemSetting::WheelScrollLines);
        }
        _ => {}
    }
}

/// A text-size factor the host can use: finite and positive.
#[cfg(any(target_os = "windows", test))]
fn normalized_text_scale(factor: f32) -> Option<f32> {
    (factor.is_finite() && factor > 0.0).then_some(factor)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    use super::*;

    #[test]
    fn each_setting_owns_one_bit_and_taking_clears_the_set() {
        let _serial = crate::test_serial_lock();
        let _ = SystemSettings::take_changes();
        assert!(SystemSettings::take_changes().is_empty());
        for setting in SystemSetting::ALL {
            mark(setting);
            let changes = SystemSettings::take_changes();
            for other in SystemSetting::ALL {
                assert_eq!(changes.contains(other), other == setting);
            }
            assert!(SystemSettings::take_changes().is_empty());
        }
        mark(SystemSetting::ReducedMotion);
        mark(SystemSetting::TextScale);
        assert_eq!(
            SystemSettings::take_changes(),
            SystemSettingChanges::NONE
                .with(SystemSetting::ReducedMotion)
                .with(SystemSetting::TextScale)
        );
    }

    #[test]
    fn a_setting_change_broadcast_marks_only_the_setting_it_names() {
        let _serial = crate::test_serial_lock();
        let _ = SystemSettings::take_changes();
        observe_setting_change(0x0030);
        assert!(SystemSettings::take_changes().is_empty());
        observe_setting_change(SPI_SETCLIENTAREAANIMATION);
        assert_eq!(
            SystemSettings::take_changes(),
            SystemSetting::ReducedMotion.into()
        );
        observe_setting_change(SPI_SETHIGHCONTRAST);
        assert_eq!(
            SystemSettings::take_changes(),
            SystemSetting::HighContrast.into()
        );
        observe_setting_change(SPI_SETWHEELSCROLLLINES);
        observe_setting_change(SPI_SETWHEELSCROLLCHARS);
        assert_eq!(
            SystemSettings::take_changes(),
            SystemSetting::WheelScrollLines.into()
        );
    }

    #[test]
    fn only_a_change_from_another_thread_wakes_the_host() {
        let _serial = crate::test_serial_lock();
        let _ = SystemSettings::take_changes();
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&wakes);
        *WAKER.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(move || {
            counted.fetch_add(1, Ordering::AcqRel);
        }));
        mark(SystemSetting::HighContrast);
        assert_eq!(wakes.load(Ordering::Acquire), 0);
        mark_and_wake(SystemSetting::TextScale);
        assert_eq!(wakes.load(Ordering::Acquire), 1);
        *WAKER.lock().unwrap_or_else(PoisonError::into_inner) = None;
        assert_eq!(
            SystemSettings::take_changes(),
            SystemSettingChanges::NONE
                .with(SystemSetting::HighContrast)
                .with(SystemSetting::TextScale)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_macos_display_options_notification_marks_its_three_settings() {
        let _serial = crate::test_serial_lock();
        // The first read installs the observer; a post runs it at once.
        let _ = SystemSettings::reduced_transparency();
        let _ = SystemSettings::take_changes();
        macos::post_change_for_test();
        assert_eq!(
            SystemSettings::take_changes(),
            SystemSettingChanges::NONE
                .with(SystemSetting::ReducedMotion)
                .with(SystemSetting::HighContrast)
                .with(SystemSetting::ReducedTransparency)
        );
    }

    #[test]
    fn a_forced_high_contrast_flag_replaces_the_platform_read() {
        let _serial = crate::test_serial_lock();
        SystemSettings::force_high_contrast(Some(true));
        assert_eq!(SystemSettings::high_contrast(), Some(true));
        SystemSettings::force_high_contrast(Some(false));
        assert_eq!(SystemSettings::high_contrast(), Some(false));
        SystemSettings::force_high_contrast(None);
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        assert!(SystemSettings::high_contrast().is_some());
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        assert!(SystemSettings::high_contrast().is_none());
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    #[test]
    fn the_platform_reports_reduced_motion() {
        assert!(SystemSettings::reduced_motion().is_some());
    }

    #[test]
    fn only_macos_reports_reduced_transparency() {
        assert_eq!(
            SystemSettings::reduced_transparency().is_some(),
            cfg!(target_os = "macos")
        );
    }

    #[test]
    fn only_a_finite_positive_text_scale_is_reported() {
        assert_eq!(normalized_text_scale(1.25), Some(1.25));
        assert_eq!(normalized_text_scale(0.0), None);
        assert_eq!(normalized_text_scale(f32::NAN), None);
    }

    #[test]
    fn only_windows_reports_a_wheel_scroll_amount() {
        assert_eq!(
            SystemSettings::wheel_scroll_lines().is_some(),
            cfg!(target_os = "windows")
        );
    }

    #[test]
    fn platforms_without_a_system_text_size_report_none() {
        if !cfg!(target_os = "windows") {
            assert_eq!(SystemSettings::text_scale(), None);
        }
    }
}
