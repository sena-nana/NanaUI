//! Display enumeration and the effective window mode reported to programs.

use nana_ui_platform::{DisplayId, DisplayInfo, FullscreenMode};
use winit::monitor::{Fullscreen, MonitorHandle};
#[cfg(target_os = "macos")]
use winit::platform::macos::WindowExtMacOS;

use super::*;
use nana_ui_renderer::WindowError;

pub(super) fn display_info(
    monitor: &MonitorHandle,
    primary: Option<&MonitorHandle>,
) -> DisplayInfo {
    let mode = monitor.current_video_mode();
    DisplayInfo {
        id: DisplayId(monitor.id()),
        name: monitor.name().map(|name| name.into_owned()),
        physical_position: monitor.position().map(|position| (position.x, position.y)),
        physical_size: mode.map(|mode| {
            let size = mode.size();
            (size.width, size.height)
        }),
        scale_factor: monitor.scale_factor(),
        refresh_rate_millihertz: mode.and_then(|mode| mode.refresh_rate_millihertz()),
        primary: primary == Some(monitor),
    }
}

pub(super) fn display_infos(event_loop: &dyn ActiveEventLoop) -> Vec<DisplayInfo> {
    let primary = event_loop.primary_monitor();
    event_loop
        .available_monitors()
        .map(|monitor| display_info(&monitor, primary.as_ref()))
        .collect()
}

fn find_monitor(event_loop: &dyn ActiveEventLoop, display: DisplayId) -> Option<MonitorHandle> {
    event_loop
        .available_monitors()
        .find(|monitor| monitor.id() == display.0)
}

fn display_contains_point(display: &DisplayInfo, cx: i64, cy: i64) -> bool {
    let (Some((dx, dy)), Some((dw, dh))) = (display.physical_position, display.physical_size)
    else {
        return false;
    };
    let dx = i64::from(dx);
    let dy = i64::from(dy);
    let dw = i64::from(dw);
    let dh = i64::from(dh);
    dw > 0 && dh > 0 && cx >= dx && cx < dx + dw && cy >= dy && cy < dy + dh
}

/// Resolves a window's active display id and refresh rate, falling back to
/// `displays` (matching by observed monitor id, window geometry, or primary
/// display) when a hidden or unmapped window has no `current_monitor()` or no
/// active video-mode refresh rate yet.
pub(super) fn resolve_display_monitor(
    observed: (Option<u128>, Option<u32>),
    geometry: &WindowGeometry,
    displays: &[DisplayInfo],
) -> (Option<u128>, Option<u32>) {
    match observed {
        (Some(id), Some(rate)) => (Some(id), Some(rate)),
        (Some(id), None) => {
            let rate = displays
                .iter()
                .find(|display| display.id.0 == id)
                .and_then(|display| display.refresh_rate_millihertz)
                .map(std::num::NonZeroU32::get);
            (Some(id), rate)
        }
        (None, _) => {
            let matched = geometry
                .physical_position
                .and_then(|(px, py)| {
                    let cx = i64::from(px) + i64::from(geometry.physical_size.0) / 2;
                    let cy = i64::from(py) + i64::from(geometry.physical_size.1) / 2;
                    displays
                        .iter()
                        .find(|display| display_contains_point(display, cx, cy))
                })
                .or_else(|| displays.iter().find(|display| display.primary))
                .or_else(|| displays.first());
            matched.map_or((None, None), |display| {
                (
                    Some(display.id.0),
                    display
                        .refresh_rate_millihertz
                        .map(std::num::NonZeroU32::get),
                )
            })
        }
    }
}

/// Syncs a window's active display id and refresh rate against fresh
/// `displays`, picking up updated refresh rates for `current_host.0` (falling
/// back to `current_host.1` only when the entry has `None`) and falling back
/// to geometry/primary when `current_host.0` is unplugged from `displays`.
pub(super) fn sync_display_monitor(
    current_host: (Option<u128>, Option<u32>),
    geometry: &WindowGeometry,
    displays: &[DisplayInfo],
) -> (Option<u128>, Option<u32>) {
    match current_host {
        (Some(id), old_rate) => {
            if let Some(display) = displays.iter().find(|display| display.id.0 == id) {
                let rate = display
                    .refresh_rate_millihertz
                    .map(std::num::NonZeroU32::get)
                    .or(old_rate);
                (Some(id), rate)
            } else {
                resolve_display_monitor((None, None), geometry, displays)
            }
        }
        (None, _) => resolve_display_monitor((None, None), geometry, displays),
    }
}

fn apply_mode_monitor_update(
    host_monitor: &mut Option<u128>,
    host_refresh_rate: &mut Option<u32>,
    monitor: Option<u128>,
    refresh_rate_millihertz: Option<u32>,
) -> bool {
    let changed = *host_monitor != monitor;
    *host_monitor = monitor;
    *host_refresh_rate = refresh_rate_millihertz;
    changed
}

pub(super) fn should_poll_display_topology(
    has_native_observer: bool,
    native_notified: bool,
    last_displays_empty: bool,
) -> bool {
    !has_native_observer || native_notified || last_displays_empty
}

/// Resolves a window's active display id and refresh rate using `displays`
/// (`self.last_displays`) as the single source of truth, falling back to
/// `fallback_host` when the display record omits a refresh rate, and finally to
/// `query_refresh_rate` when the monitor is not yet in `displays`.
pub(super) fn resolve_monitor_from_displays(
    observed_monitor_id: Option<u128>,
    fallback_host: (Option<u128>, Option<u32>),
    geometry: &WindowGeometry,
    displays: &[DisplayInfo],
    query_refresh_rate: impl FnOnce() -> Option<u32>,
) -> (Option<u128>, Option<u32>) {
    match observed_monitor_id {
        Some(id) => {
            if let Some(rate) = displays
                .iter()
                .find(|display| display.id.0 == id)
                .and_then(|display| display.refresh_rate_millihertz)
                .map(std::num::NonZeroU32::get)
            {
                return (Some(id), Some(rate));
            }
            if fallback_host.0 == Some(id) && fallback_host.1.is_some() {
                return fallback_host;
            }
            (Some(id), query_refresh_rate())
        }
        None => resolve_display_monitor((None, None), geometry, displays),
    }
}

pub(super) fn resolve_window_monitor(
    window: &dyn winit::window::Window,
    fallback_host: (Option<u128>, Option<u32>),
    geometry: &WindowGeometry,
    displays: &[DisplayInfo],
) -> (Option<u128>, Option<u32>) {
    let monitor = window.current_monitor();
    let observed_id = monitor.as_ref().map(|m| m.id());
    resolve_monitor_from_displays(observed_id, fallback_host, geometry, displays, || {
        monitor
            .as_ref()
            .and_then(|m| m.current_video_mode())
            .and_then(|mode| mode.refresh_rate_millihertz())
            .map(std::num::NonZeroU32::get)
    })
}

pub(super) fn winit_level(level: WindowLevel) -> winit::window::WindowLevel {
    match level {
        WindowLevel::Normal => winit::window::WindowLevel::Normal,
        WindowLevel::AlwaysOnTop => winit::window::WindowLevel::AlwaysOnTop,
        WindowLevel::AlwaysOnBottom => winit::window::WindowLevel::AlwaysOnBottom,
    }
}

/// Explicit requests name a connected display or keep the current one.
#[cfg(test)]
fn explicit_fullscreen_display(
    display: Option<DisplayId>,
    connected: impl Fn(DisplayId) -> bool,
) -> Result<Option<DisplayId>, WindowError> {
    match display {
        Some(display) if !connected(display) => Err(WindowError::InvalidParameter(
            "display is not connected".into(),
        )),
        display => Ok(display),
    }
}

/// Descriptor fullscreen that names a disconnected display opens windowed.
fn descriptor_fullscreen(
    request: FullscreenRequest,
    connected: impl Fn(DisplayId) -> bool,
) -> Option<FullscreenRequest> {
    match request.display {
        Some(display) if !connected(display) => None,
        _ => Some(request),
    }
}

/// winit resets the NSWindow level across a native fullscreen transition.
/// Tested on every host; only the macOS branch calls it outside tests.
#[cfg_attr(all(not(target_os = "macos"), not(test)), allow(dead_code))]
fn should_restore_level_after_fullscreen_change(
    level: WindowLevel,
    previous: Option<WindowModeState>,
    observed: WindowModeState,
) -> bool {
    level != WindowLevel::Normal
        && previous.is_some_and(|previous| previous.fullscreen != observed.fullscreen)
}

/// Pure state reads: safe inside resize handling, unlike macOS `is_zoomed`.
fn observe_mode(window: &dyn winit::window::Window, level: WindowLevel) -> WindowModeState {
    #[cfg(target_os = "macos")]
    let simple = WindowExtMacOS::simple_fullscreen(window);
    #[cfg(target_os = "windows")]
    let simple = nana_window::work_area_fullscreen(window);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let simple = false;
    WindowModeState {
        fullscreen: if simple {
            Some(FullscreenMode::Simple)
        } else {
            window.fullscreen().map(|_| FullscreenMode::Borderless)
        },
        level,
        display: window
            .current_monitor()
            .map(|monitor| DisplayId(monitor.id())),
    }
}

/// The mode to deliver: the first observation, then only changes.
fn mode_change(
    previous: Option<WindowModeState>,
    observed: WindowModeState,
) -> Option<WindowModeState> {
    (previous != Some(observed)).then_some(observed)
}

impl<Program: RuntimeProgram> WindowManager<Program> {
    /// An explicit request naming a display that is not connected fails and
    /// leaves the window unchanged.
    pub(super) fn set_window_fullscreen(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        request: Option<FullscreenRequest>,
    ) -> Result<(), WindowError> {
        if !self.window_contexts.contains_key(&id) {
            return Err(WindowError::WindowClosed);
        }
        let monitor =
            match request.and_then(|request| request.display) {
                Some(display) => Some(find_monitor(event_loop, display).ok_or_else(|| {
                    WindowError::InvalidParameter("display is not connected".into())
                })?),
                None => None,
            };
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if request.is_some() {
            self.end_live_frame_resize(id);
            self.end_live_frame_move(event_loop, id);
        }
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return Err(WindowError::WindowClosed);
        };
        host.pending_fullscreen = None;
        self.apply_fullscreen(id, request, monitor);
        self.sync_window_mode(event_loop, id);
        // Borderless fullscreen is asynchronous; the next redraw re-observes.
        self.request_redraw(id);
        Ok(())
    }

    fn apply_fullscreen(
        &mut self,
        id: WindowId,
        request: Option<FullscreenRequest>,
        monitor: Option<MonitorHandle>,
    ) {
        #[cfg(target_os = "macos")]
        {
            if let Some(request) = request.filter(|request| request.mode == FullscreenMode::Simple)
                && self
                    .window(id)
                    .is_some_and(|window| window.fullscreen().is_some())
            {
                // Native fullscreen animates out; simple fullscreen follows
                // once the window reports that it has left.
                if let Some(host) = self.window_contexts.get_mut(&id) {
                    host.pending_fullscreen = Some(request);
                }
                self.mutate_native_style(id, |window| window.set_fullscreen(None));
                return;
            }
            self.mutate_native_style(id, |window| {
                let simple = WindowExtMacOS::simple_fullscreen(window);
                match request.map(|request| request.mode) {
                    None => {
                        if simple {
                            let _ = WindowExtMacOS::set_simple_fullscreen(window, false);
                        }
                        if window.fullscreen().is_some() {
                            window.set_fullscreen(None);
                        }
                    }
                    Some(FullscreenMode::Borderless) => {
                        if simple {
                            let _ = WindowExtMacOS::set_simple_fullscreen(window, false);
                        }
                        window.set_fullscreen(Some(Fullscreen::Borderless(monitor)));
                    }
                    Some(FullscreenMode::Simple) => {
                        // Simple fullscreen covers the screen the window is on.
                        if let Some(position) =
                            monitor.as_ref().and_then(|monitor| monitor.position())
                        {
                            if simple {
                                let _ = WindowExtMacOS::set_simple_fullscreen(window, false);
                            }
                            window.set_outer_position(position.into());
                        }
                        let _ = WindowExtMacOS::set_simple_fullscreen(window, true);
                    }
                }
            });
        }
        // Simple fills the work area: a window covering the monitor would put
        // the taskbar beneath it, still showing through a transparent window
        // that takes its clicks. Borderless covers the monitor.
        #[cfg(target_os = "windows")]
        self.mutate_native_style(id, |window| match request.map(|request| request.mode) {
            Some(FullscreenMode::Simple) => {
                if window.fullscreen().is_some() {
                    window.set_fullscreen(None);
                }
                let origin = monitor
                    .as_ref()
                    .and_then(|monitor| monitor.position())
                    .map(|position| (position.x, position.y));
                if !nana_window::enter_work_area_fullscreen(window, origin) {
                    window.set_fullscreen(Some(Fullscreen::Borderless(monitor)));
                }
            }
            mode => {
                nana_window::leave_work_area_fullscreen(window);
                window.set_fullscreen(mode.map(|_| Fullscreen::Borderless(monitor)));
            }
        });
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        self.mutate_native_style(id, |window| {
            window.set_fullscreen(request.map(|_| Fullscreen::Borderless(monitor)));
        });
    }

    pub(super) fn set_window_level(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        level: WindowLevel,
    ) {
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return;
        };
        host.requested_level = level;
        self.apply_owned_window_level(event_loop, id);
    }

    fn apply_owned_window_level(&mut self, event_loop: &dyn ActiveEventLoop, id: WindowId) {
        let Some(host) = self.window_contexts.get(&id) else {
            return;
        };
        let parent = host
            .settings
            .parent
            .filter(|_| host.auxiliary.is_some())
            .and_then(|parent| self.window_contexts.get(&parent).map(|host| host.level));
        let level = super::windows::auxiliary_level(host.requested_level, parent);
        self.window_contexts.get_mut(&id).unwrap().level = level;
        self.mutate_native_style(id, |window| window.set_window_level(winit_level(level)));
        self.sync_window_mode(event_loop, id);
        // A mode callback can close or create windows. Read the live tree
        // afterwards, so newly opened auxiliaries and hidden cards agree.
        let children: Vec<_> = self
            .window_contexts
            .iter()
            .filter_map(|(&child, host)| {
                (host.settings.parent == Some(id) && host.auxiliary.is_some()).then_some(child)
            })
            .collect();
        for child in children {
            self.apply_owned_window_level(event_loop, child);
        }
    }

    /// Observe the window, apply a deferred fullscreen request once the window
    /// can take it, and deliver `ModeChanged` when the mode differs. Returns
    /// `(observed_display, mode_or_monitor_changed)`.
    pub(super) fn sync_window_mode(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
    ) -> (bool, bool) {
        let Some(window) = self.window(id).cloned() else {
            return (false, false);
        };
        let Some(host) = self.window_contexts.get(&id) else {
            return (false, false);
        };
        let (level, previous) = (host.level, host.mode);
        let mut observed = observe_mode(window.as_ref(), level);
        if observed.fullscreen.is_none()
            && window.is_visible() != Some(false)
            && let Some(request) = self
                .window_contexts
                .get_mut(&id)
                .and_then(|host| host.pending_fullscreen.take())
        {
            // A deferred request whose display has gone is dropped; the window
            // stays where the platform placed it.
            if let Some(request) = descriptor_fullscreen(request, |display| {
                find_monitor(event_loop, display).is_some()
            }) {
                let monitor = request
                    .display
                    .and_then(|display| find_monitor(event_loop, display));
                self.apply_fullscreen(id, Some(request), monitor);
                observed = observe_mode(window.as_ref(), level);
            }
        }
        #[cfg(target_os = "macos")]
        if should_restore_level_after_fullscreen_change(level, previous, observed) {
            // Native fullscreen transitions reset the NSWindow level.
            window.set_window_level(winit_level(level));
        }
        let (geometry, current_host) = self
            .window_contexts
            .get(&id)
            .map(|host| (host.geometry, (host.monitor, host.refresh_rate_millihertz)))
            .unwrap_or_default();
        let (monitor, refresh_rate_millihertz) = resolve_monitor_from_displays(
            observed.display.map(|display| display.0),
            current_host,
            &geometry,
            &self.last_displays,
            || {
                window
                    .current_monitor()
                    .and_then(|monitor| monitor.current_video_mode())
                    .and_then(|mode| mode.refresh_rate_millihertz())
                    .map(std::num::NonZeroU32::get)
            },
        );
        let monitor_changed = if let Some(host) = self.window_contexts.get_mut(&id) {
            apply_mode_monitor_update(
                &mut host.monitor,
                &mut host.refresh_rate_millihertz,
                monitor,
                refresh_rate_millihertz,
            )
        } else {
            false
        };
        if monitor_changed {
            self.refresh_surface_hdr_info(id);
        }
        let Some(mode) = mode_change(previous, observed) else {
            return (observed.display.is_some(), monitor_changed);
        };
        // Fullscreen and level changes; underlays follow.
        self.sync_underlays_of(id);
        if let Some(host) = self.window_contexts.get_mut(&id) {
            host.mode = Some(mode);
            // Native fullscreen transitions restore the window buttons, in
            // visibility and in position.
            if !host.native_controls_visible {
                let _ = nana_window::set_native_window_controls_visible(
                    window.as_ref(),
                    false,
                    std::time::Duration::ZERO,
                );
            }
            super::windows::place_native_controls(host);
            host.geometry.chrome_controls_inset = nana_window::native_window_controls_inset(
                window.as_ref(),
                host.settings.system_caption,
                mode.fullscreen.is_some(),
            );
        }
        if self
            .window_contexts
            .get(&id)
            .is_some_and(|host| host.surface_handoff.paints_opaque_clear())
        {
            let _ = self.sync_window_material(id);
        }
        let update = self
            .program
            .window_event(WindowEvent::ModeChanged { id, mode }, &self.context_for(id));
        self.apply_update(event_loop, update, None);
        self.sync_window_visibility(event_loop, id);
        (observed.display.is_some(), true)
    }

    pub(super) fn sync_display_topology(&mut self, event_loop: &dyn ActiveEventLoop) -> bool {
        self.sync_display_topology_inner(event_loop, false)
    }

    pub(super) fn refresh_display_topology(&mut self, event_loop: &dyn ActiveEventLoop) {
        let _ = self.sync_display_topology_inner(event_loop, true);
    }

    fn sync_display_topology_inner(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        force: bool,
    ) -> bool {
        let native_notified = nana_window::take_display_topology_change();
        let has_native_observer = nana_window::has_native_display_topology_observer();
        if !force
            && !should_poll_display_topology(
                has_native_observer,
                native_notified,
                self.last_displays.is_empty(),
            )
        {
            return false;
        }
        let current = display_infos(event_loop);
        if !displays_topology_changed(&self.last_displays, &current) {
            // A work area can change (a taskbar moved or resized) with the
            // same displays attached.
            if native_notified {
                self.place_all_popups(event_loop);
            }
            return native_notified;
        }
        self.last_displays = current.clone();
        let desktop = scene_desktop(event_loop, true);
        for id in self.known_window_ids() {
            if self.shutting_down || event_loop.exiting() {
                return true;
            }
            let should_reclamp = self.window_contexts.get(&id).is_some_and(|host| {
                let window = host.surface.window();
                let fullscreen = host.mode.as_ref().is_some_and(|m| m.fullscreen.is_some());
                host.settings.role != WindowRole::Underlay
                    && window.is_visible() != Some(false)
                    && window.is_minimized() != Some(true)
                    && !window.is_maximized()
                    && !host.geometry.maximized
                    && !fullscreen
            });
            if should_reclamp
                && let Some(clamped) = reclamp_window_position_for_displays(
                    &self.geometry_of(id),
                    desktop.scale,
                    &desktop.displays,
                )
                && let Some(window) = self.window(id).cloned()
            {
                window.set_outer_position(desktop_position(clamped, desktop.scale));
                if self.sync_geometry(id) {
                    let geometry = self.geometry_of(id);
                    let update = self
                        .program
                        .window_event(WindowEvent::Moved { id, geometry }, &self.context_for(id));
                    self.apply_update(event_loop, update, None);
                }
            }
            self.refresh_surface_display(id);
            let monitor_changed = if let Some(host) = self.window_contexts.get_mut(&id) {
                let prev_monitor = host.monitor;
                let resolved = sync_display_monitor(
                    (host.monitor, host.refresh_rate_millihertz),
                    &host.geometry,
                    &current,
                );
                host.monitor = resolved.0;
                host.refresh_rate_millihertz = resolved.1;
                prev_monitor != host.monitor
            } else {
                false
            };
            if monitor_changed {
                self.refresh_surface_hdr_info(id);
            }
            let update = self.program.window_event(
                WindowEvent::DisplaysChanged {
                    id,
                    displays: current.clone(),
                },
                &self.context_for(id),
            );
            self.apply_update(event_loop, update, None);
        }
        self.place_all_popups(event_loop);
        true
    }
}

pub(super) fn displays_topology_changed(previous: &[DisplayInfo], current: &[DisplayInfo]) -> bool {
    previous != current
}

pub(super) fn reclamp_window_position_for_displays(
    geometry: &WindowGeometry,
    desktop_scale: f64,
    displays: &[DisplayBounds],
) -> Option<(f64, f64)> {
    if displays.is_empty() || !desktop_scale.is_finite() || desktop_scale <= 0.0 {
        return None;
    }
    let (px, py) = geometry.physical_position?;
    let pos = (f64::from(px) / desktop_scale, f64::from(py) / desktop_scale);
    let size = (
        f64::from(geometry.physical_size.0).max(1.0) / desktop_scale,
        f64::from(geometry.physical_size.1).max(1.0) / desktop_scale,
    );
    let clamped = clamp_position_to_displays(pos, size, displays);
    ((clamped.0 - pos.0).abs() > 1e-3 || (clamped.1 - pos.1).abs() > 1e-3).then_some(clamped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_is_delivered_first_and_then_only_when_it_changes() {
        let windowed = WindowModeState {
            fullscreen: None,
            level: WindowLevel::Normal,
            display: Some(DisplayId(1)),
        };
        assert_eq!(mode_change(None, windowed), Some(windowed));
        assert_eq!(mode_change(Some(windowed), windowed), None);
        let moved = WindowModeState {
            display: Some(DisplayId(2)),
            ..windowed
        };
        assert_eq!(mode_change(Some(windowed), moved), Some(moved));
        let fullscreen = WindowModeState {
            fullscreen: Some(FullscreenMode::Borderless),
            ..moved
        };
        assert_eq!(mode_change(Some(moved), fullscreen), Some(fullscreen));
    }

    #[test]
    fn display_bounds_are_logical_and_need_position_and_size() {
        let display = DisplayInfo {
            id: DisplayId(4),
            name: None,
            physical_position: Some((2880, 0)),
            physical_size: Some((3840, 2160)),
            scale_factor: 2.0,
            refresh_rate_millihertz: None,
            primary: false,
        };
        assert_eq!(
            display.logical_bounds(display.scale_factor),
            Some(DisplayBounds {
                position: (1440.0, 0.0),
                size: (1920.0, 1080.0),
            })
        );
        let bounds = display.logical_bounds(display.scale_factor).unwrap();
        assert_eq!(
            clamp_position_to_displays((0.0, 40.0), (320.0, 240.0), &[bounds]),
            (1440.0, 40.0)
        );
        let unsized_display = DisplayInfo {
            physical_size: None,
            ..display
        };
        assert_eq!(unsized_display.logical_bounds(display.scale_factor), None);
    }

    #[test]
    fn explicit_fullscreen_rejects_a_disconnected_display_and_descriptor_falls_back() {
        let connected = |id: DisplayId| id == DisplayId(1);
        assert!(matches!(
            explicit_fullscreen_display(Some(DisplayId(9)), connected),
            Err(WindowError::InvalidParameter(_))
        ));
        assert_eq!(
            explicit_fullscreen_display(Some(DisplayId(1)), connected).unwrap(),
            Some(DisplayId(1))
        );
        assert_eq!(explicit_fullscreen_display(None, connected).unwrap(), None);
        let missing = FullscreenRequest {
            display: Some(DisplayId(9)),
            ..Default::default()
        };
        assert_eq!(descriptor_fullscreen(missing, connected), None);
        let current = FullscreenRequest {
            display: Some(DisplayId(1)),
            ..Default::default()
        };
        assert_eq!(descriptor_fullscreen(current, connected), Some(current));
        assert_eq!(
            descriptor_fullscreen(FullscreenRequest::default(), connected),
            Some(FullscreenRequest::default())
        );
    }

    #[test]
    fn fullscreen_transitions_restore_a_non_normal_level() {
        let windowed = WindowModeState {
            fullscreen: None,
            level: WindowLevel::AlwaysOnTop,
            display: Some(DisplayId(1)),
        };
        let fullscreen = WindowModeState {
            fullscreen: Some(FullscreenMode::Borderless),
            ..windowed
        };
        assert!(should_restore_level_after_fullscreen_change(
            WindowLevel::AlwaysOnTop,
            Some(windowed),
            fullscreen,
        ));
        assert!(!should_restore_level_after_fullscreen_change(
            WindowLevel::Normal,
            Some(windowed),
            fullscreen,
        ));
        assert!(!should_restore_level_after_fullscreen_change(
            WindowLevel::AlwaysOnTop,
            Some(fullscreen),
            fullscreen,
        ));
    }

    #[test]
    fn disconnected_display_clamps_offscreen_window_and_leaves_visible_window_alone() {
        let primary = DisplayInfo {
            id: DisplayId(1),
            name: Some("Primary".into()),
            physical_position: Some((0, 0)),
            physical_size: Some((1920, 1080)),
            scale_factor: 1.0,
            refresh_rate_millihertz: None,
            primary: true,
        };
        let secondary = DisplayInfo {
            id: DisplayId(2),
            name: Some("External".into()),
            physical_position: Some((1920, 0)),
            physical_size: Some((1920, 1080)),
            scale_factor: 1.0,
            refresh_rate_millihertz: None,
            primary: false,
        };
        assert!(!displays_topology_changed(
            &[primary.clone(), secondary.clone()],
            &[primary.clone(), secondary.clone()],
        ));
        assert!(displays_topology_changed(
            &[primary.clone(), secondary],
            std::slice::from_ref(&primary),
        ));

        let remaining = vec![primary.logical_bounds(1.0).unwrap()];
        let offscreen = WindowGeometry {
            physical_position: Some((2200, 100)),
            physical_size: (400, 300),
            logical_position: Some((2200.0, 100.0)),
            logical_size: (400.0, 300.0),
            scale_factor: 1.0,
            maximized: false,
            ..WindowGeometry::default()
        };
        let clamped = reclamp_window_position_for_displays(&offscreen, 1.0, &remaining).unwrap();
        assert_eq!(clamped, (1520.0, 100.0));

        let onscreen = WindowGeometry {
            physical_position: Some((100, 100)),
            logical_position: Some((100.0, 100.0)),
            ..offscreen
        };
        assert_eq!(
            reclamp_window_position_for_displays(&onscreen, 1.0, &remaining),
            None
        );
    }

    #[test]
    fn hidden_window_resolves_monitor_refresh_rate_from_displays() {
        let primary = DisplayInfo {
            id: DisplayId(1),
            name: Some("Primary".into()),
            physical_position: Some((0, 0)),
            physical_size: Some((1920, 1080)),
            scale_factor: 1.0,
            refresh_rate_millihertz: std::num::NonZeroU32::new(144_000),
            primary: true,
        };
        let secondary = DisplayInfo {
            id: DisplayId(2),
            name: Some("Secondary".into()),
            physical_position: Some((1920, 0)),
            physical_size: Some((2560, 1440)),
            scale_factor: 1.0,
            refresh_rate_millihertz: std::num::NonZeroU32::new(240_000),
            primary: false,
        };
        let displays = vec![primary, secondary];

        // Hidden/unmapped window with no `physical_position` falls back to primary.
        let unpositioned = WindowGeometry {
            physical_position: None,
            physical_size: (400, 300),
            ..WindowGeometry::default()
        };
        assert_eq!(
            resolve_display_monitor((None, None), &unpositioned, &displays),
            (Some(1), Some(144_000))
        );

        // Hidden/unmapped window positioned on secondary picks secondary's 240 Hz rate.
        let on_secondary = WindowGeometry {
            physical_position: Some((2100, 200)),
            physical_size: (400, 300),
            ..WindowGeometry::default()
        };
        assert_eq!(
            resolve_display_monitor((None, None), &on_secondary, &displays),
            (Some(2), Some(240_000))
        );

        // Window observing a monitor without video-mode refresh fills rate from `displays`.
        assert_eq!(
            resolve_display_monitor((Some(2), None), &on_secondary, &displays),
            (Some(2), Some(240_000))
        );
    }

    #[test]
    fn sync_display_monitor_updates_refresh_rate_and_falls_back_when_unplugged() {
        let primary = DisplayInfo {
            id: DisplayId(1),
            name: Some("Primary".into()),
            physical_position: Some((0, 0)),
            physical_size: Some((1920, 1080)),
            scale_factor: 1.0,
            refresh_rate_millihertz: std::num::NonZeroU32::new(144_000),
            primary: true,
        };
        let secondary_240 = DisplayInfo {
            id: DisplayId(2),
            name: Some("Secondary".into()),
            physical_position: Some((1920, 0)),
            physical_size: Some((2560, 1440)),
            scale_factor: 1.0,
            refresh_rate_millihertz: std::num::NonZeroU32::new(240_000),
            primary: false,
        };
        let secondary_60 = DisplayInfo {
            refresh_rate_millihertz: std::num::NonZeroU32::new(60_000),
            ..secondary_240.clone()
        };
        let secondary_none = DisplayInfo {
            refresh_rate_millihertz: None,
            ..secondary_240.clone()
        };
        let on_secondary = WindowGeometry {
            physical_position: Some((2100, 200)),
            physical_size: (400, 300),
            ..WindowGeometry::default()
        };

        // 1) Monitor present in `&current` with updated refresh rate picks up 60 Hz over stale 240 Hz.
        assert_eq!(
            sync_display_monitor(
                (Some(2), Some(240_000)),
                &on_secondary,
                &[primary.clone(), secondary_60]
            ),
            (Some(2), Some(60_000))
        );

        // 2) Monitor present in `&current` with `None` rate falls back to old rate.
        assert_eq!(
            sync_display_monitor(
                (Some(2), Some(240_000)),
                &on_secondary,
                &[primary.clone(), secondary_none]
            ),
            (Some(2), Some(240_000))
        );

        // 3) Unplugged monitor (absent from `&current`) falls back to geometry/primary in `&current`.
        assert_eq!(
            sync_display_monitor((Some(2), Some(240_000)), &on_secondary, &[primary]),
            (Some(1), Some(144_000))
        );
    }

    #[test]
    fn mode_update_detects_monitor_change_even_when_mode_change_is_none() {
        let same_mode = WindowModeState {
            fullscreen: None,
            level: WindowLevel::Normal,
            display: Some(DisplayId(2)),
        };
        assert_eq!(mode_change(Some(same_mode), same_mode), None);

        let mut host_monitor = Some(1);
        let mut host_rate = Some(60_000);
        assert!(
            apply_mode_monitor_update(&mut host_monitor, &mut host_rate, Some(2), Some(120_000)),
            "monitor change must be reported for HDR refresh even when mode_change is None"
        );
        assert_eq!(host_monitor, Some(2));
        assert_eq!(host_rate, Some(120_000));
        assert!(
            !apply_mode_monitor_update(&mut host_monitor, &mut host_rate, Some(2), Some(120_000)),
            "unchanged monitor must not re-trigger HDR refresh"
        );
    }

    #[test]
    fn display_topology_polling_respects_native_observer_and_empty_cache() {
        assert!(!should_poll_display_topology(true, false, false));
        assert!(should_poll_display_topology(true, true, false));
        assert!(should_poll_display_topology(true, false, true));
        assert!(should_poll_display_topology(false, false, false));
    }

    #[test]
    fn resolve_monitor_from_displays_uses_displays_as_single_source_of_truth() {
        let primary = DisplayInfo {
            id: DisplayId(1),
            name: Some("Primary".into()),
            physical_position: Some((0, 0)),
            physical_size: Some((1920, 1080)),
            scale_factor: 1.0,
            refresh_rate_millihertz: std::num::NonZeroU32::new(144_000),
            primary: true,
        };
        let secondary = DisplayInfo {
            id: DisplayId(2),
            name: Some("Secondary".into()),
            physical_position: Some((1920, 0)),
            physical_size: Some((2560, 1440)),
            scale_factor: 1.0,
            refresh_rate_millihertz: std::num::NonZeroU32::new(240_000),
            primary: false,
        };
        let secondary_none = DisplayInfo {
            refresh_rate_millihertz: None,
            ..secondary.clone()
        };
        let displays = [primary.clone(), secondary];
        let geometry = WindowGeometry::default();

        // 1) Authoritative `displays` rate overrides stale `fallback_host` without OS query.
        let mut queried = false;
        let same = resolve_monitor_from_displays(
            Some(1),
            (Some(1), Some(60_000)),
            &geometry,
            &displays,
            || {
                queried = true;
                Some(60_000)
            },
        );
        assert_eq!(same, (Some(1), Some(144_000)));
        assert!(!queried);

        // 2) If `displays` entry omits refresh rate, fall back to `fallback_host` without OS query.
        let omitted = resolve_monitor_from_displays(
            Some(2),
            (Some(2), Some(165_000)),
            &geometry,
            &[primary, secondary_none],
            || {
                queried = true;
                Some(60_000)
            },
        );
        assert_eq!(omitted, (Some(2), Some(165_000)));
        assert!(!queried);

        // 3) Moving to another monitor present in `displays` resolves from `displays` without OS query.
        let moved = resolve_monitor_from_displays(
            Some(2),
            (Some(1), Some(144_000)),
            &geometry,
            &displays,
            || {
                queried = true;
                Some(60_000)
            },
        );
        assert_eq!(moved, (Some(2), Some(240_000)));
        assert!(!queried);

        // 4) Unknown monitor falls back to querying OS refresh rate.
        let unknown = resolve_monitor_from_displays(
            Some(99),
            (Some(1), Some(144_000)),
            &geometry,
            &displays,
            || {
                queried = true;
                Some(120_000)
            },
        );
        assert_eq!(unknown, (Some(99), Some(120_000)));
        assert!(queried);
    }
}
