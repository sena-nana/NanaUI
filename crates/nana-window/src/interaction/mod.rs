//! Platform-owned native window input-region & non-client hit-test sync (#159).
//!
//! Applies [`InputRegionSnapshot`] to native OS backends without touching visual
//! clipping (`SetWindowRgn` / `WindowVisualShape`), and preserves active pointer
//! capture across updates.
//!
//! One window has one input shape and one writer. Where the backend writes the
//! shape itself ([`WindowInteractionState::owns_input_shape`]) the host must
//! not also toggle whole-window hit-testing through winit: on X11 and Wayland
//! that request replaces the very region applied here.

use std::sync::Arc;

use nana_diagnostics::{metric, span};
use nana_ui_platform::{
    InputRegionOutcome, InputRegionSnapshot, MousePassthroughMode, WindowInteractionCapabilities,
};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as imp;
#[cfg(target_os = "windows")]
pub(crate) use windows::Win32InteractionHookState;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as imp;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as imp;

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
mod fallback;
#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
use fallback as imp;

/// Per-window retained native interaction state owned by the host.
#[derive(Debug)]
pub struct WindowInteractionState {
    capabilities: Option<WindowInteractionCapabilities>,
    outcome: InputRegionOutcome,
    last_revision: u64,
    last_mode: MousePassthroughMode,
    pointer_captured: bool,
    backend: imp::BackendState,
}

impl Default for WindowInteractionState {
    fn default() -> Self {
        Self {
            capabilities: None,
            outcome: InputRegionOutcome::WholeWindow { passthrough: false },
            last_revision: 0,
            last_mode: MousePassthroughMode::Off,
            pointer_captured: false,
            #[allow(clippy::default_constructed_unit_structs)]
            backend: imp::BackendState::default(),
        }
    }
}

impl Drop for WindowInteractionState {
    fn drop(&mut self) {
        self.backend.release();
    }
}

impl WindowInteractionState {
    /// Cached or lazily probed backend capabilities for `window`.
    pub fn capabilities<W: HasWindowHandle + HasDisplayHandle + ?Sized>(
        &mut self,
        window: &W,
    ) -> WindowInteractionCapabilities {
        *self
            .capabilities
            .get_or_insert_with(|| imp::probe_capabilities(window))
    }

    pub fn cached_capabilities(&self) -> WindowInteractionCapabilities {
        self.capabilities.unwrap_or_default()
    }

    pub fn last_outcome(&self) -> &InputRegionOutcome {
        &self.outcome
    }

    /// Whether the window's native input shape is the one this state applied.
    ///
    /// While it is, [`Self::apply`] alone decides what the window receives in
    /// every mode, `Passthrough` included, and the host neither toggles winit's
    /// cursor hit-testing nor samples the pointer for `Forward`.
    pub fn owns_input_shape(&self) -> bool {
        self.cached_capabilities().input_region
            && matches!(
                self.outcome,
                InputRegionOutcome::NativeApplied { .. } | InputRegionOutcome::WholeWindow { .. }
            )
    }

    /// Update active pointer-capture status so native hit-test hooks (`WM_NCHITTEST`)
    /// and OS input-region backends never interrupt a live capture/drag gesture.
    pub fn set_pointer_captured<W: HasWindowHandle + ?Sized>(
        &mut self,
        window: &W,
        captured: bool,
    ) {
        if self.pointer_captured == captured {
            return;
        }
        self.pointer_captured = captured;
        self.backend.set_pointer_captured(window, captured);
    }

    /// Apply `snapshot` under `mode` to the native OS window backend.
    pub fn apply<W: HasWindowHandle + HasDisplayHandle + ?Sized>(
        &mut self,
        window: &W,
        snapshot: &Arc<InputRegionSnapshot>,
        mode: MousePassthroughMode,
        scale_factor: f32,
    ) -> InputRegionOutcome {
        let caps = self.capabilities(window);
        if self.last_revision == snapshot.revision && self.last_mode == mode {
            return self.outcome.clone();
        }
        let _span = span!(nana_diagnostics::framework::window::INTERACTION_NATIVE_REGION_UPDATE_NS);
        metric!(nana_diagnostics::framework::window::INTERACTION_NATIVE_REGION_UPDATES);
        let outcome = self
            .backend
            .apply(window, caps, snapshot, mode, scale_factor);
        self.last_revision = snapshot.revision;
        self.last_mode = mode;
        self.outcome = outcome.clone();
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(input_region: bool, outcome: InputRegionOutcome) -> WindowInteractionState {
        let mut state = WindowInteractionState::default();
        state.capabilities = Some(WindowInteractionCapabilities {
            input_region,
            ..Default::default()
        });
        state.outcome = outcome;
        state
    }

    #[test]
    fn the_input_shape_has_one_owner() {
        let written = [
            InputRegionOutcome::NativeApplied { rect_count: 2 },
            InputRegionOutcome::WholeWindow { passthrough: true },
            InputRegionOutcome::WholeWindow { passthrough: false },
        ];
        for outcome in written {
            assert!(state(true, outcome.clone()).owns_input_shape());
            // macOS and Windows report the same outcomes for shapes the host
            // still has to write.
            assert!(!state(false, outcome).owns_input_shape());
        }
        let fallback = InputRegionOutcome::ForwardFallback { rect_count: 2 };
        assert!(!state(true, fallback).owns_input_shape());
        assert!(!state(true, InputRegionOutcome::Unsupported).owns_input_shape());
        assert!(!WindowInteractionState::default().owns_input_shape());
    }
}
