//! Platform-neutral foreground/key-window tracking, physical keycode /
//! pointer identifiers, held-set edge deduplication, and background input
//! monitor contracts.

use std::collections::BTreeSet;
use std::sync::Arc;

use nana_ui_input::{KeyState, PhysicalKey};

use crate::WindowId;

/// Tracks which application window currently holds foreground / key focus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowFocusTracker<W = WindowId> {
    focused: Option<W>,
    application_active: bool,
}

impl<W> Default for WindowFocusTracker<W> {
    fn default() -> Self {
        Self::new()
    }
}

impl<W> WindowFocusTracker<W> {
    /// Creates an empty focus tracker.
    pub const fn new() -> Self {
        Self {
            focused: None,
            application_active: false,
        }
    }

    /// Updates application foreground state explicitly when reported by the OS.
    pub fn set_application_active(&mut self, active: bool) {
        self.application_active = active;
        if !active {
            self.focused = None;
        }
    }

    /// Whether the application holds any focused key window or is active.
    pub fn is_application_foreground(&self) -> bool {
        self.application_active || self.focused.is_some()
    }

    /// Current focused / key window, if any.
    pub fn focused_window(&self) -> Option<&W> {
        self.focused.as_ref()
    }
}

impl<W: PartialEq> WindowFocusTracker<W> {
    /// Records a focus gain or loss for `window`.
    ///
    /// A focus loss clears `focused` only when `window` is the currently
    /// tracked key window so out-of-order focus transitions between two windows
    /// of the same app never clobber the newly focused window.
    pub fn set_window_focused(&mut self, window: W, focused: bool) {
        if focused {
            self.focused = Some(window);
            self.application_active = true;
        } else if self.focused.as_ref() == Some(&window) {
            self.focused = None;
        }
    }

    /// Clears `window` if it was the tracked key window (e.g. on close).
    pub fn remove_window(&mut self, window: &W) {
        if self.focused.as_ref() == Some(window) {
            self.focused = None;
        }
    }

    /// Whether `window` is the currently focused key window.
    pub fn is_window_focused(&self, window: &W) -> bool {
        self.focused.as_ref() == Some(window)
    }
}

/// Mouse button detected by a background / global input monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BackgroundMouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
    Other(u16),
}

/// Discrete scroll wheel direction detected by a background input monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BackgroundWheelDirection {
    Up,
    Down,
    Left,
    Right,
}

/// Low-level physical input identifier emitted by a [`BackgroundInputMonitor`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BackgroundInputCode {
    /// Physical keyboard key using W3C `KeyboardEvent.code` naming
    /// (e.g. `"KeyA"`, `"ShiftLeft"`, `"F1"`, `"Numpad0"`).
    PhysicalKey(PhysicalKey),
    /// Global mouse button.
    MouseButton(BackgroundMouseButton),
    /// Discrete global mouse wheel tick.
    Wheel(BackgroundWheelDirection),
}

impl BackgroundInputCode {
    /// Constructs a [`Self::PhysicalKey`] from a static W3C physical key code.
    pub const fn physical_key(code: &'static str) -> Self {
        Self::PhysicalKey(PhysicalKey::new(code))
    }

    /// Constructs a [`Self::MouseButton`].
    pub const fn mouse(button: BackgroundMouseButton) -> Self {
        Self::MouseButton(button)
    }

    /// Constructs a [`Self::Wheel`].
    pub const fn wheel(direction: BackgroundWheelDirection) -> Self {
        Self::Wheel(direction)
    }

    /// Returns the W3C physical key string when this code is a keyboard key.
    pub fn as_physical_key(&self) -> Option<&str> {
        match self {
            Self::PhysicalKey(key) => Some(key.as_str()),
            _ => None,
        }
    }
}

/// Edge-deduplicated input event delivered by a background monitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackgroundInputEvent {
    pub code: BackgroundInputCode,
    pub state: KeyState,
    pub is_repeat: bool,
}

/// Tracks the currently held set of [`BackgroundInputCode`]s and deduplicates
/// OS auto-repeat events into crisp press/release transitions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeldInputTracker {
    held: BTreeSet<BackgroundInputCode>,
}

impl HeldInputTracker {
    /// Creates an empty held-input tracker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a press (`pressed = true`) or release (`pressed = false`) for
    /// `code`, returning `Some(event)` only when the held state changes.
    pub fn record_edge(
        &mut self,
        code: BackgroundInputCode,
        pressed: bool,
    ) -> Option<BackgroundInputEvent> {
        if pressed {
            if self.held.insert(code.clone()) {
                Some(BackgroundInputEvent {
                    code,
                    state: KeyState::Pressed,
                    is_repeat: false,
                })
            } else {
                None
            }
        } else if self.held.remove(&code) {
            Some(BackgroundInputEvent {
                code,
                state: KeyState::Released,
                is_repeat: false,
            })
        } else {
            None
        }
    }

    /// Reconciles the held set against a complete `currently_held` snapshot
    /// (for polling-based OS monitors), emitting press edges followed by release
    /// edges.
    pub fn reconcile_snapshot(
        &mut self,
        currently_held: &[BackgroundInputCode],
    ) -> Vec<BackgroundInputEvent> {
        let next: BTreeSet<BackgroundInputCode> = currently_held.iter().cloned().collect();
        let mut events = Vec::new();
        for code in next.difference(&self.held) {
            events.push(BackgroundInputEvent {
                code: code.clone(),
                state: KeyState::Pressed,
                is_repeat: false,
            });
        }
        for code in self.held.difference(&next) {
            events.push(BackgroundInputEvent {
                code: code.clone(),
                state: KeyState::Released,
                is_repeat: false,
            });
        }
        self.held = next;
        events
    }

    /// Releases every currently held input and returns the synthetic release edges.
    pub fn release_all(&mut self) -> Vec<BackgroundInputEvent> {
        let held = std::mem::take(&mut self.held);
        held.into_iter()
            .map(|code| BackgroundInputEvent {
                code,
                state: KeyState::Released,
                is_repeat: false,
            })
            .collect()
    }

    /// Whether `code` is currently held.
    pub fn is_held(&self, code: &BackgroundInputCode) -> bool {
        self.held.contains(code)
    }

    /// Currently held codes.
    pub fn held(&self) -> &BTreeSet<BackgroundInputCode> {
        &self.held
    }

    /// Number of currently held inputs.
    pub fn len(&self) -> usize {
        self.held.len()
    }

    /// Whether no inputs are currently held.
    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }
}

/// Platform capability state for background / global input monitoring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackgroundInputMonitorSupport {
    /// Background input hooks or monitors can start immediately.
    Supported,
    /// Platform requires user permission (for example macOS Accessibility / Input Monitoring).
    PermissionRequired,
    /// Not supported on this platform.
    Unsupported,
}

/// Callback sink invoked when a [`BackgroundInputMonitor`] observes a key or
/// pointer edge.
pub type BackgroundInputEventSink = Arc<dyn Fn(BackgroundInputEvent) + Send + Sync + 'static>;

/// Platform-neutral boundary for observing physical key/pointer edges while
/// the application is not focused.
pub trait BackgroundInputMonitor: Send + Sync {
    /// Current OS capability / permission readiness.
    fn support(&self) -> BackgroundInputMonitorSupport;

    /// Starts observing background physical input edges, forwarding them to
    /// `sink`. Idempotent or replaces an inactive session.
    fn start(&self, sink: BackgroundInputEventSink) -> Result<(), String>;

    /// Stops observing background input and clears any held tracking state.
    fn stop(&self);

    /// Whether monitoring is currently active.
    fn is_running(&self) -> bool;
}

/// Fallback [`BackgroundInputMonitor`] for headless hosts and unsupported platforms.
#[derive(Clone, Copy, Debug, Default)]
pub struct UnsupportedBackgroundInputMonitor;

impl BackgroundInputMonitor for UnsupportedBackgroundInputMonitor {
    fn support(&self) -> BackgroundInputMonitorSupport {
        BackgroundInputMonitorSupport::Unsupported
    }

    fn start(&self, _sink: BackgroundInputEventSink) -> Result<(), String> {
        Err("background input monitoring is not supported on this platform".into())
    }

    fn stop(&self) {}

    fn is_running(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_focus_tracker_preserves_new_focus_on_out_of_order_blur() {
        let mut tracker = WindowFocusTracker::new();
        let w1 = WindowId(1);
        let w2 = WindowId(2);

        tracker.set_window_focused(w1, true);
        assert!(tracker.is_window_focused(&w1));
        assert!(tracker.is_application_foreground());

        // Focus moves to w2 before w1's blur arrives: w1's blur must not clear w2.
        tracker.set_window_focused(w2, true);
        tracker.set_window_focused(w1, false);
        assert!(tracker.is_window_focused(&w2));
        assert_eq!(tracker.focused_window(), Some(&w2));

        tracker.remove_window(&w2);
        assert_eq!(tracker.focused_window(), None);
        tracker.set_application_active(false);
        assert!(!tracker.is_application_foreground());
    }

    #[test]
    fn held_input_tracker_deduplicates_repeats_and_reconciles_snapshots() {
        let mut held = HeldInputTracker::new();
        let key_a = BackgroundInputCode::physical_key("KeyA");
        let shift = BackgroundInputCode::physical_key("ShiftLeft");
        let lmb = BackgroundInputCode::mouse(BackgroundMouseButton::Left);

        let press = held.record_edge(key_a.clone(), true).unwrap();
        assert_eq!(press.state, KeyState::Pressed);
        // OS auto-repeat while already held emits no duplicate edge.
        assert!(held.record_edge(key_a.clone(), true).is_none());
        assert!(held.is_held(&key_a));

        let delta = held.reconcile_snapshot(&[shift.clone(), lmb.clone()]);
        assert_eq!(
            delta,
            vec![
                BackgroundInputEvent {
                    code: shift.clone(),
                    state: KeyState::Pressed,
                    is_repeat: false,
                },
                BackgroundInputEvent {
                    code: lmb.clone(),
                    state: KeyState::Pressed,
                    is_repeat: false,
                },
                BackgroundInputEvent {
                    code: key_a,
                    state: KeyState::Released,
                    is_repeat: false,
                },
            ]
        );
        assert_eq!(held.len(), 2);

        let released = held.release_all();
        assert_eq!(released.len(), 2);
        assert!(held.is_empty());
    }
}
