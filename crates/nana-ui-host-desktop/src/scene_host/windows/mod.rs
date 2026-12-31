//! Scene host windows coordination, split by lifecycle, commands, passthrough, live resize, chrome, and appearance.

use super::*;

mod live_resize;
mod passthrough;
mod titlebar_chrome;
mod window_appearance;
mod window_commands;
mod window_lifecycle;

#[cfg(any(target_os = "macos", test))]
pub(super) use live_resize::LiveResizeCoalescer;
#[cfg(test)]
pub(super) use live_resize::{
    LIVE_RESIZE_COMMIT_INTERVAL, LiveResizeStep, should_update_live_geometry,
    uses_continuous_swapchain_latency,
};
#[cfg(test)]
pub(super) use passthrough::{passthrough_pointer_change, scale_input_region_snapshot};
pub(super) use titlebar_chrome::place_native_controls;
pub(super) use window_appearance::{WindowAppearance, set_native_visible};
#[cfg(test)]
pub(super) use window_commands::should_apply_window_constraints_now;
pub(super) use window_commands::{
    content_aspect_ratio, descriptor_skip_taskbar, move_to_desktop_position, window_request_error,
};
pub(super) use window_lifecycle::auxiliary_level;
#[cfg(test)]
pub(super) use window_lifecycle::effective_window_hidden;

#[cfg(all(test, any(target_os = "macos", target_os = "windows")))]
use live_resize::uses_host_managed_drag;
#[cfg(test)]
use window_appearance::apply_changed_appearance;
#[cfg(test)]
use window_lifecycle::next_input_generation;

#[cfg(test)]
#[path = "../windows_tests.rs"]
mod tests;
