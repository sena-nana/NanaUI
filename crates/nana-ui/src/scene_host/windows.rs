//! Scene host windows coordination.

use super::*;
#[cfg(any(target_os = "macos", target_os = "windows"))]
use crate::winit_input::{FrameMoveStep, PRIMARY_MOUSE_BUTTON, frame_move_step, held_mouse_button};
use crate::winit_input::{PointerDescriptor, system_appearance_from_winit};
use nana_diagnostics::{framework::window as diagnostics_window, metric};

pub(super) fn effective_window_hidden(
    control_visible: bool,
    occluded: bool,
    minimized: bool,
) -> bool {
    !control_visible || occluded || minimized
}

/// Ownership adds a minimum band; an explicitly topmost auxiliary retains
/// its request when the owner returns to normal. Underlays have their own
/// native ordering contract and are never treated as auxiliary windows.
pub(super) fn auxiliary_level(requested: WindowLevel, parent: Option<WindowLevel>) -> WindowLevel {
    if parent == Some(WindowLevel::AlwaysOnTop) {
        WindowLevel::AlwaysOnTop
    } else {
        requested
    }
}

fn attach_auxiliary(
    parent: &dyn winit::window::Window,
    window: &dyn winit::window::Window,
) -> Result<nana_window::AuxiliaryWindow, String> {
    #[cfg(target_os = "linux")]
    {
        use winit::platform::wayland::WindowExtWayland;
        if let (Some(parent), Some(window)) = (parent.xdg_toplevel(), window.xdg_toplevel()) {
            // SAFETY: both windows use this host's display and outlive the
            // binding, which WindowContext releases before either surface.
            return unsafe { nana_window::AuxiliaryWindow::attach_wayland(parent, window) }
                .map_err(|error| error.to_string());
        }
    }
    nana_window::AuxiliaryWindow::attach(parent, window).map_err(|error| error.to_string())
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn uses_host_managed_drag(settings: &WindowDescriptor, button: i16, has_underlay: bool) -> bool {
    settings.host_managed_drag
        || button != PRIMARY_MOUSE_BUTTON
        || (cfg!(target_os = "macos") && has_underlay)
}

/// The content aspect ratio of a checked descriptor, for [`LiveSizeMove`].
pub(super) fn content_aspect_ratio(settings: &WindowDescriptor) -> Option<f64> {
    settings.content_aspect_ratio.map(f64::from)
}

/// Gap between full surface commits while a live-resize gesture is moving
/// the frame. One display frame: intermediate steps keep the last drawable
/// (AppKit may scale it) instead of reconfiguring and laying out every pixel.
#[cfg(any(target_os = "macos", test))]
pub(super) const LIVE_RESIZE_COMMIT_INTERVAL: Duration = Duration::from_millis(16);

/// What one live-resize step should do with the surface and the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(any(target_os = "macos", test))]
pub(super) enum LiveResizeStep {
    /// Forward the resize and present at the current size.
    Commit,
    /// Keep the last drawable and the last layout.
    Defer,
}

/// Coalesces live-resize steps to [`LIVE_RESIZE_COMMIT_INTERVAL`].
///
/// The interval starts when a frame is actually presented, not when the step
/// is chosen. A commit runs synchronously inside AppKit's tracking loop, so
/// stamping the decision would make the next step look overdue the moment
/// that commit returned.
#[derive(Debug, Clone, Copy)]
#[cfg(any(target_os = "macos", test))]
pub(super) struct LiveResizeCoalescer {
    presented_at: Option<Instant>,
    deferred: bool,
}

#[cfg(any(target_os = "macos", test))]
impl LiveResizeCoalescer {
    pub(super) const fn new() -> Self {
        Self {
            presented_at: None,
            deferred: false,
        }
    }

    pub(super) fn on_step(self, now: Instant) -> (Self, LiveResizeStep) {
        if live_resize_commit_due(self.presented_at, now) {
            (self, LiveResizeStep::Commit)
        } else {
            (
                Self {
                    presented_at: self.presented_at,
                    deferred: true,
                },
                LiveResizeStep::Defer,
            )
        }
    }

    /// A frame was presented; the next interval starts now.
    pub(super) fn on_presented(self, now: Instant) -> Self {
        Self {
            presented_at: Some(now),
            deferred: false,
        }
    }

    /// `true` when a skipped size still has to be committed.
    pub(super) fn finish(self) -> bool {
        self.deferred
    }
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn live_resize_commit_due(presented_at: Option<Instant>, now: Instant) -> bool {
    presented_at.is_none_or(|at| now.saturating_duration_since(at) >= LIVE_RESIZE_COMMIT_INTERVAL)
}

/// Advance a native window's input endpoint identity without ever reusing it.
/// This deliberately has the same exhaustion policy as `InputSequencer`.
fn next_input_generation(generation: u64) -> u64 {
    generation
        .checked_add(1)
        .expect("input endpoint generation exhausted")
}

impl<Program: RuntimeProgram> WindowManager<Program> {
    pub(super) fn apply_window_command(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        command: WindowCommand,
    ) {
        let known = self.known_window_ids();
        match route_window_command(&command, &known) {
            RoutedWindowCommand::SetMousePassthrough(id, mode) => {
                let _ = self.set_mouse_passthrough_mode(event_loop, id, mode);
            }
            RoutedWindowCommand::SetSkipTaskbar(id, skip) => {
                let _ = self.set_skip_taskbar(event_loop, id, skip);
            }
            RoutedWindowCommand::Ignore => {}
            RoutedWindowCommand::Open(id) => {
                let WindowCommand::Open { settings, .. } = command else {
                    return;
                };
                {
                    let event = self
                        .open_window(event_loop, id, settings)
                        .unwrap_or_else(|error| WindowEvent::OpenFailed { id, error });
                    let update = self.program.window_event(event, &self.context_for(id));
                    self.program
                        .sync_animation_clock(self.animation_clock.epoch());
                    self.apply_update(event_loop, update, None);
                    self.finish_ready(event_loop, id);
                }
            }
            RoutedWindowCommand::Focus(id) => self.focus_window(id),
            RoutedWindowCommand::Close(id) => self.close_window(event_loop, id),
            RoutedWindowCommand::SetTitle(id) => {
                let WindowCommand::SetTitle { title, .. } = command else {
                    return;
                };
                if let Some(window) = self.window(id) {
                    window.set_title(&title);
                }
            }
            RoutedWindowCommand::Move(id) => {
                let WindowCommand::Move { position, .. } = command else {
                    return;
                };
                self.move_window(id, position);
            }
            RoutedWindowCommand::SetBounds(id) => {
                let WindowCommand::SetBounds { position, size, .. } = command else {
                    return;
                };
                self.set_window_bounds(id, position, size);
            }
            RoutedWindowCommand::SetFullscreen(id) => {
                let WindowCommand::SetFullscreen { fullscreen, .. } = command else {
                    return;
                };
                // Batched commands have no reply; the outcome is `ModeChanged`.
                let _ = self.set_window_fullscreen(event_loop, id, fullscreen);
            }
            RoutedWindowCommand::SetMinimized(id) => {
                let WindowCommand::SetMinimized { minimized, .. } = command else {
                    return;
                };
                self.mutate_native_style(id, |window| window.set_minimized(minimized));
            }
            RoutedWindowCommand::SetMaximized(id) => {
                let WindowCommand::SetMaximized { maximized, .. } = command else {
                    return;
                };
                if self
                    .mutate_native_style(id, |window| window.set_maximized(maximized))
                    .is_none()
                {
                    return;
                }
                // The cached geometry is now current, so the native resize that
                // follows will not request this frame itself.
                if self.sync_geometry(id) {
                    self.request_redraw_urgent(id);
                }
                let update = self.program.window_event(
                    WindowEvent::Resized {
                        id,
                        geometry: self.geometry_of(id),
                    },
                    &self.context_for(id),
                );
                self.apply_update(event_loop, update, None);
            }
            RoutedWindowCommand::SetAlwaysOnTop(id) => {
                let WindowCommand::SetAlwaysOnTop { always_on_top, .. } = command else {
                    return;
                };
                let level = if always_on_top {
                    WindowLevel::AlwaysOnTop
                } else {
                    WindowLevel::Normal
                };
                self.set_window_level(event_loop, id, level);
            }
            RoutedWindowCommand::SetSizeLimits(id) => {
                let WindowCommand::SetSizeLimits {
                    minimum, maximum, ..
                } = command
                else {
                    return;
                };
                // Batched commands have no reply: an invalid size is dropped.
                if minimum
                    .into_iter()
                    .chain(maximum)
                    .all(|size| crate::window_service::validate_size(size).is_ok())
                {
                    self.set_size_limits(id, Some(minimum), Some(maximum));
                }
            }
            RoutedWindowCommand::SetMinContentSize(id) => {
                let WindowCommand::SetMinContentSize { minimum, .. } = command else {
                    return;
                };
                if minimum
                    .into_iter()
                    .all(|size| crate::window_service::validate_size(size).is_ok())
                {
                    if let Some(host) = self.window_contexts.get_mut(&id) {
                        host.settings.min_content_size = minimum;
                    }
                    self.apply_effective_size_limits(id);
                }
            }
            RoutedWindowCommand::SetContentZoom(id) => {
                let WindowCommand::SetContentZoom { zoom, .. } = command else {
                    return;
                };
                self.set_content_zoom(id, zoom);
                // Content anchors are expressed in the zoomed coordinates.
                self.place_popups_of(event_loop, id);
            }
            RoutedWindowCommand::SetPopupAnchor(id) => {
                let WindowCommand::SetPopupAnchor { anchor, .. } = command else {
                    return;
                };
                self.set_popup_anchor(event_loop, id, anchor);
            }
            RoutedWindowCommand::SetContentAspectRatio(id) => {
                let WindowCommand::SetContentAspectRatio { ratio, .. } = command else {
                    return;
                };
                self.set_content_aspect_ratio(event_loop, id, ratio);
            }
            RoutedWindowCommand::SetNativeWindowControlsVisible(id) => {
                let WindowCommand::SetNativeWindowControlsVisible {
                    visible, duration, ..
                } = command
                else {
                    return;
                };
                let Some(host) = self.window_contexts.get_mut(&id) else {
                    return;
                };
                host.native_controls_visible = visible;
                let _ = nana_window::set_native_window_controls_visible(
                    host.surface.window().as_ref(),
                    visible,
                    duration,
                );
                // Showing or hiding them lays the titlebar out again, which
                // puts them back on the system spot.
                self.reapply_native_window_controls(id);
            }
            RoutedWindowCommand::SetIcon(id) => {
                let WindowCommand::SetIcon { icon, .. } = command else {
                    return;
                };
                if id == WindowId::PRIMARY {
                    // The program's icon wins over one the startup is still
                    // rendering from the descriptor.
                    self.pending_icons = None;
                }
                if let Some(window) = self.window(id) {
                    apply_scene_window_icon(
                        window.as_ref(),
                        icon.as_ref(),
                        id == WindowId::PRIMARY,
                    );
                }
            }
            RoutedWindowCommand::SetMenuBar(id) => {
                let WindowCommand::SetMenuBar { bar, .. } = command else {
                    return;
                };
                if let Some(window) = self.window(id) {
                    // The host owns the handle; the application only described
                    // the menu. An empty bar removes it.
                    let bar = bar.clone().unwrap_or_default();
                    nana_window::install_menu_bar(window.as_ref(), &bar);
                }
            }
            RoutedWindowCommand::OpenFileDialog(id) => {
                let WindowCommand::OpenFileDialog { request, .. } = command else {
                    return;
                };
                self.open_file_dialog(event_loop, id, request);
            }
            RoutedWindowCommand::SetApplicationIcon => {
                let WindowCommand::SetApplicationIcon { icon } = command else {
                    return;
                };
                match icon {
                    Some(icon) => register_application_icon(icon),
                    None => clear_registered_application_icon(),
                }
                self.pending_icons = None;
                for id in self.known_window_ids() {
                    if let Some(window) = self.window(id) {
                        apply_scene_window_icon(window.as_ref(), None, id == WindowId::PRIMARY);
                    }
                }
                apply_application_icon();
            }
            RoutedWindowCommand::Drag(id) => {
                let _ = self.begin_window_move(event_loop, id);
            }
            RoutedWindowCommand::SetShadow(id) => {
                let WindowCommand::SetShadow { shadow, .. } = command else {
                    return;
                };
                if let Some(host) = self.window_contexts.get_mut(&id) {
                    host.settings.shadow = shadow;
                }
                self.apply_window_shadow(id);
            }
        }
    }

    /// Apply the window's shadow and record what the platform applied on
    /// its presentation. Run once the window is shown, and again when its
    /// request, material or presentation changes.
    pub(super) fn apply_window_shadow(&mut self, id: WindowId) {
        let held = self.startup_presentation_held(id);
        #[cfg(target_os = "macos")]
        let shadow_owner = self
            .window_contexts
            .values()
            .find(|host| host.settings.parent == Some(id) && host.underlay.is_some())
            .map(|host| Arc::clone(host.surface.window()))
            .or_else(|| self.window(id).cloned());
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return;
        };
        let _span = nana_diagnostics::span!(diagnostics_window::SHADOW_PREPARE_NS);
        let window = Arc::clone(host.surface.window());
        let transparent =
            host.presentation.effective().effect == crate::MaterialEffect::Transparent;
        let mut intent = crate::window_shadow::intent(&host.settings, transparent);
        let body = host.shadow_body.map_or_else(
            || {
                nana_ui_platform::WindowVisualShape::client(
                    host.geometry.logical_size.0.max(1.0),
                    host.geometry.logical_size.1.max(1.0),
                )
            },
            |body| body.shape,
        );
        let plan = crate::window_shadow::plan(intent, body)
            .unwrap_or(nana_window::shadow::ShadowPlan::Disable);
        let mut applied = host.shadow.apply(window.as_ref(), plan);
        // A window without a platform frame (frameless on Windows) has no
        // shadow of its own; the default companion stands in for it.
        if applied == nana_window::shadow::ShadowApplied::Unsupported
            && intent == crate::window_shadow::ShadowIntent::Native
        {
            intent = crate::window_shadow::ShadowIntent::Companion(Default::default());
            if let Some(plan) = crate::window_shadow::plan(intent, body) {
                applied = host.shadow.apply(window.as_ref(), plan);
            }
        }
        if host.shadow.has_companion() {
            #[cfg(target_os = "macos")]
            if let Some(owner) = shadow_owner {
                host.shadow.set_ordering_parent(owner.as_ref());
            }
            let visible = !held && !covers_display(window.as_ref());
            host.shadow
                .set_shape(window.as_ref(), crate::window_shadow::shape(body), visible);
        }
        host.presentation
            .record_shadow(crate::window_shadow::outcome(intent, applied));
        crate::window_shadow::report_work(&host.shadow, &mut host.shadow_reported);
        // The picture remains independent of the UI's capture group and
        // above the shadow, whose native owner is now the picture.
        #[cfg(target_os = "macos")]
        self.sync_underlays_of(id);
        self.sync_auxiliary_window(id);
        self.sync_auxiliaries_of(id);
    }

    /// Follow the window's visible body with its shadow companion. The scene
    /// projection is checked because a compositor tick can move the body
    /// without a resize. A tick that leaves the derived body where it was
    /// only refreshes that check: the companion is not repositioned. Moving
    /// it anyway (a pointer halo does this on every sample) reorders the
    /// companion against a composition window, and DWM then shows that
    /// window empty for a frame.
    pub(super) fn sync_shadow_body(&mut self, id: WindowId, scene: &nana_ui_scene::UiScene) {
        let held = self.startup_presentation_held(id);
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return;
        };
        if !host.shadow.has_companion() {
            return;
        }
        let window = Arc::clone(host.surface.window());
        let revision = scene.change_stamp(nana_ui_scene::SceneChanges::PROJECTION);
        let size = host.geometry.logical_size;
        let zoom = host.content_zoom;
        let visible = !held && !covers_display(window.as_ref());
        if host.shadow_body.is_some_and(|body| {
            body.revision == revision && body.size == size && body.visible == visible
        }) {
            metric!(diagnostics_window::SHADOW_SYNC_SKIPPED);
            return;
        }
        // The scene is in content units; the shadow follows the window's.
        let shape =
            crate::window_shadow::derive_visual_shape(scene, [size.0 / zoom, size.1 / zoom])
                .scaled(zoom);
        if let Some(body) = host.shadow_body.as_mut()
            && body.shape == shape
            && body.size == size
            && body.visible == visible
        {
            body.revision = revision;
            metric!(diagnostics_window::SHADOW_SYNC_SKIPPED);
            return;
        }
        let _span = nana_diagnostics::span!(diagnostics_window::SHADOW_PREPARE_NS);
        host.shadow_body = Some(super::ShadowBody {
            revision,
            size,
            visible,
            shape,
        });
        host.shadow
            .set_shape(window.as_ref(), crate::window_shadow::shape(shape), visible);
        crate::window_shadow::report_work(&host.shadow, &mut host.shadow_reported);
        self.sync_auxiliary_window(id);
        self.sync_auxiliaries_of(id);
        metric!(diagnostics_window::SHADOW_SYNC_APPLIED);
    }

    pub(super) fn sync_input_region(&mut self, id: WindowId) {
        let fullscreen = self
            .window(id)
            .is_some_and(|window| covers_display(window.as_ref()));
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return;
        };
        let window = Arc::clone(host.surface.window());
        let logical_size = host.geometry.logical_size;
        let scale_factor = host.geometry.scale_factor;
        let zoom = if host.content_zoom.is_finite() && host.content_zoom > 0.0 {
            host.content_zoom
        } else {
            1.0
        };
        let mode = host.passthrough_mode;
        let background = match mode {
            MousePassthroughMode::Off => nana_ui_runtime::InputRegionBackground::OpaqueClient,
            MousePassthroughMode::Forward => {
                nana_ui_runtime::InputRegionBackground::TransparentForward
            }
            MousePassthroughMode::Passthrough => {
                nana_ui_runtime::InputRegionBackground::FullPassThrough
            }
        };
        let resize_border_thickness = if !host.settings.system_caption
            && host.settings.resizable
            && host.settings.auto_resize_border
            && !host.geometry.maximized
            && !fullscreen
        {
            RESIZE_HANDLE_SIZE / zoom
        } else {
            0.0
        };
        let insets = host.settings.resize_contour_insets;
        let config = nana_ui_runtime::WindowInteractionRegionConfig {
            logical_size: (logical_size.0 / zoom, logical_size.1 / zoom),
            scale_factor,
            background,
            resize_border_thickness,
            resize_contour_insets: [
                insets[0] / zoom,
                insets[1] / zoom,
                insets[2] / zoom,
                insets[3] / zoom,
            ],
        };
        let rebuilt = self
            .program
            .read_document(id, |document| {
                document
                    .context()
                    .update_input_region(&mut host.interaction_regions, document.document(), config)
                    .cloned()
            })
            .flatten();
        if let Some(content_snapshot) = rebuilt {
            host.interaction_native_snapshot =
                Arc::new(scale_input_region_snapshot(content_snapshot, zoom));
        }
        host.interaction.apply(
            window.as_ref(),
            &host.interaction_native_snapshot,
            mode,
            scale_factor,
        );
    }

    pub(super) fn sync_pointer_capture(&mut self, id: WindowId) {
        let captured = self.forward_gesture_active(id);
        if let Some(host) = self.window_contexts.get_mut(&id) {
            let window = Arc::clone(host.surface.window());
            host.interaction
                .set_pointer_captured(window.as_ref(), captured);
        }
    }

    fn set_mouse_passthrough_mode(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        mode: MousePassthroughMode,
    ) -> Result<(), crate::WindowError> {
        if let Some(host) = self.window_contexts.get_mut(&id) {
            host.passthrough_mode = mode;
        }
        if mode != MousePassthroughMode::Forward {
            self.observe_passthrough_pointer(event_loop, id, None);
        }
        self.sync_input_region(id);
        let native_handled = self.window_contexts.get(&id).is_some_and(|host| {
            matches!(
                host.interaction.last_outcome(),
                nana_ui_platform::InputRegionOutcome::NativeApplied { .. }
            )
        });
        let enabled = match mode {
            MousePassthroughMode::Off => false,
            MousePassthroughMode::Passthrough => true,
            // Native OS shaped input regions (`ShapeInput` / `wl_region`) handle
            // holes without disabling whole-window hit-testing; platforms without
            // native transparent holes (`ForwardFallback`) retain #49 sampling.
            MousePassthroughMode::Forward => !native_handled,
        };
        self.apply_os_mouse_passthrough(event_loop, id, enabled, true)
    }

    fn apply_os_mouse_passthrough(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        enabled: bool,
        emit_always: bool,
    ) -> Result<(), crate::WindowError> {
        if !emit_always
            && self
                .window_contexts
                .get(&id)
                .is_some_and(|host| host.os_mouse_passthrough == enabled)
        {
            return Ok(());
        }
        let result = self
            .mutate_native_style(id, |window| {
                window
                    .set_cursor_hittest(!enabled)
                    .map_err(window_request_error)
            })
            .unwrap_or(Err(crate::WindowError::WindowClosed));
        let applied_enabled = if result.is_ok() {
            if let Some(host) = self.window_contexts.get_mut(&id) {
                host.os_mouse_passthrough = enabled;
            }
            enabled
        } else {
            // Report the style that is actually still applied. Consumers use
            // this bit to decide whether it is safe to deliver pointer input.
            self.window_contexts
                .get(&id)
                .is_some_and(|host| host.os_mouse_passthrough)
        };
        let update = self.program.window_event(
            WindowEvent::MousePassthroughChanged {
                id,
                enabled: applied_enabled,
                result: result.as_ref().copied().map_err(ToString::to_string),
            },
            &self.context_for(id),
        );
        self.apply_update(event_loop, update, None);
        result
    }

    /// After `Ready`: deliver the descriptor's taskbar outcome, then the initial
    /// mode. A failed taskbar request does not undo creation.
    pub(super) fn finish_ready(&mut self, event_loop: &dyn ActiveEventLoop, id: WindowId) {
        if let Some(result) = self
            .window_contexts
            .get_mut(&id)
            .and_then(|host| host.skip_taskbar_report.take())
        {
            self.emit_skip_taskbar_changed(event_loop, id, &result);
        }
        self.sync_window_mode(event_loop, id);
        self.apply_window_shadow(id);
        // The window was created at its solved frame; this settles what the
        // platform actually gave it and reports the outcome.
        self.place_popup(event_loop, id);
    }

    /// Always emits `SkipTaskbarChanged`, including for a missing window.
    pub(super) fn set_skip_taskbar(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        skip: bool,
    ) -> Result<(), crate::WindowError> {
        let result = self
            .window(id)
            .map(|window| native_skip_taskbar(window.as_ref(), skip))
            .unwrap_or(Err(crate::WindowError::WindowClosed));
        if let Some(host) = self.window_contexts.get_mut(&id) {
            // An explicit request supersedes a descriptor outcome not yet delivered.
            host.skip_taskbar_report = None;
            if result.is_ok() {
                host.skip_taskbar = skip;
            }
        }
        self.emit_skip_taskbar_changed(event_loop, id, &result);
        result
    }

    fn emit_skip_taskbar_changed(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        result: &Result<(), crate::WindowError>,
    ) {
        let skip_taskbar = self
            .window_contexts
            .get(&id)
            .is_some_and(|host| host.skip_taskbar);
        let update = self.program.window_event(
            WindowEvent::SkipTaskbarChanged {
                id,
                skip_taskbar,
                result: result.clone().map_err(|error| error.to_string()),
            },
            &self.context_for(id),
        );
        self.apply_update(event_loop, update, None);
    }

    fn forward_hits_content(&mut self, id: WindowId) -> bool {
        let Some(host) = self.window_contexts.get(&id) else {
            return false;
        };
        let cursor = host.input.cursor();
        let size = self.content_geometry_of(id).logical_size;
        if !cursor.0.is_finite()
            || !cursor.1.is_finite()
            || cursor.0 < 0.0
            || cursor.1 < 0.0
            || cursor.0 >= size.0
            || cursor.1 >= size.1
        {
            return false;
        }
        if let Some(host) = self.window_contexts.get(&id) {
            let snapshot = host.interaction_regions.snapshot();
            if snapshot.revision > 0 {
                let class = snapshot.classify(cursor.0, cursor.1);
                record_hit_test_class_metric(class);
                return class != nana_ui_platform::NativeHitTestClass::PassThrough;
            }
        }
        if self.frame_resize_edge_at(id, cursor.0, cursor.1).is_some() {
            return true;
        }
        self.program
            .read_document(id, |document| {
                document
                    .context()
                    .pointer_target(document.document(), cursor.0, cursor.1)
                    .is_some()
            })
            .unwrap_or(false)
    }

    fn samples_forward_passthrough(&self, id: WindowId, host: &WindowContext) -> bool {
        host.passthrough_mode == MousePassthroughMode::Forward
            && host.os_mouse_passthrough
            // The sample only asks where the cursor is, not what is on top or
            // whether the window is shown; skip occluded and hidden windows so
            // hidden tool windows neither wake the 8ms timer nor reclaim input.
            && !self.occluded.contains(&id)
            && host.surface.window().is_visible() != Some(false)
    }

    fn sample_client_pointer(&self, id: WindowId) -> Option<(f32, f32)> {
        let window = self.window(id)?;
        let geometry = self.content_geometry_of(id);
        nana_window::pointer_in_client_area(
            window.as_ref(),
            f64::from(geometry.scale_factor),
            geometry.logical_size,
        )
    }

    pub(super) fn passthrough_forward_wakeup(&self) -> Option<Instant> {
        self.window_contexts
            .iter()
            .any(|(id, host)| self.samples_forward_passthrough(*id, host))
            .then(|| Instant::now() + Duration::from_millis(8))
    }

    pub(super) fn sample_passthrough_forward(&mut self, event_loop: &dyn ActiveEventLoop) {
        let ids: Vec<_> = self
            .window_contexts
            .iter()
            .filter(|(id, host)| self.samples_forward_passthrough(**id, host))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            if !self.window_contexts.contains_key(&id) {
                continue;
            }
            let Some(point) = self.sample_client_pointer(id) else {
                self.observe_pointer_presence(event_loop, id, presence::PresenceSignal::Left);
                self.observe_passthrough_pointer(event_loop, id, None);
                continue;
            };
            self.observe_pointer_presence(event_loop, id, presence::PresenceSignal::Inside);
            if !self.window_contexts.contains_key(&id) {
                continue;
            }
            self.observe_passthrough_pointer(event_loop, id, Some(point));
            if !self.window_contexts.contains_key(&id) {
                continue;
            }
            self.input_mut(id).set_cursor(point);
            if self.forward_hits_content(id) {
                let _ = self.apply_os_mouse_passthrough(event_loop, id, false, false);
                if !self.window_contexts.contains_key(&id) {
                    continue;
                }
                self.dispatch_forward_move(event_loop, id, point);
            }
        }
    }

    fn observe_passthrough_pointer(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        next: Option<(f32, f32)>,
    ) {
        let changed = self.window_contexts.get_mut(&id).and_then(|host| {
            passthrough_pointer_change(&mut host.observed_passthrough_pointer, next)
        });
        if let Some(position) = changed {
            let update = self.program.window_event(
                WindowEvent::PassthroughPointerObserved { id, position },
                &self.context_for(id),
            );
            self.apply_update(event_loop, update, None);
        }
    }

    fn dispatch_forward_move(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        point: (f32, f32),
    ) {
        self.input_mut(id).set_cursor(point);
        let origin = self
            .window(id)
            .and_then(|window| window_screen_origin(window.as_ref(), self.content_zoom_of(id)));
        let buttons = self.input_of(id).buttons();
        let pointer = self.input_of(id).pointer_event(
            PointerDescriptor::simple(1, PointerType::Mouse, true, None),
            PointerPhase::Move,
            -1,
            buttons,
            false,
            origin,
            None,
        );
        let _ = self.deliver_host_input(event_loop, id, InputPayload::Pointer(pointer));
    }

    /// The pointer leaves the content for transparent space (or the window
    /// goes away under it): the gesture is cancelled, hover clears, and the
    /// window shows the default cursor.
    fn dispatch_forward_leave(&mut self, event_loop: &dyn ActiveEventLoop, id: WindowId) {
        self.dispatch_pointer_cancel(event_loop, id);
        if !self.window_contexts.contains_key(&id) {
            return;
        }
        let pointer_id = PointerDescriptor::simple(1, PointerType::Mouse, true, None).pointer_id;
        let _ = self.deliver_host_input(
            event_loop,
            id,
            InputPayload::PointerLeave {
                pointer_id: nana_ui_platform::PointerId(pointer_id),
            },
        );
        if self.window_contexts.contains_key(&id) {
            self.reset_window_cursor(id);
        }
    }

    /// Cancels the mouse gesture when the platform takes its release away (a
    /// native window drag or forward passthrough), so the tracker buttons,
    /// runtime press/capture, title-bar drag and the program all see it end.
    fn dispatch_pointer_cancel(&mut self, event_loop: &dyn ActiveEventLoop, id: WindowId) {
        let origin = self
            .window(id)
            .and_then(|window| window_screen_origin(window.as_ref(), self.content_zoom_of(id)));
        let pointer = self.input_mut(id).cancel_mouse(origin);
        let _ = self.deliver_host_input(event_loop, id, InputPayload::Pointer(pointer));
    }

    pub(super) fn forward_os_passthrough_ignores_pointer(
        &self,
        id: WindowId,
        event: &WinitWindowEvent,
    ) -> bool {
        let Some(host) = self.window_contexts.get(&id) else {
            return false;
        };
        forward_pointer_action(
            host.passthrough_mode,
            host.os_mouse_passthrough,
            false,
            false,
            event,
        ) == ForwardPointerAction::IgnoreUntilRecovered
    }

    pub(super) fn forward_pointer_action_for(
        &mut self,
        id: WindowId,
        event: &WinitWindowEvent,
    ) -> ForwardPointerAction {
        let (mode, os_passthrough) = match self.window_contexts.get(&id) {
            Some(host) => (host.passthrough_mode, host.os_mouse_passthrough),
            None => return ForwardPointerAction::Dispatch,
        };
        let gesture_active = self.forward_gesture_active(id);
        let hits_content = mode == MousePassthroughMode::Forward
            && !os_passthrough
            && !gesture_active
            && forward_pointer_event(event)
            && !matches!(event, WinitWindowEvent::PointerLeft { .. })
            && self.forward_hits_content(id);
        forward_pointer_action(mode, os_passthrough, hits_content, gesture_active, event)
    }

    pub(super) fn restore_forward_passthrough(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
    ) {
        self.dispatch_forward_leave(event_loop, id);
        if self.window_contexts.contains_key(&id) {
            let _ = self.apply_os_mouse_passthrough(event_loop, id, true, false);
        }
    }

    /// Re-evaluates Forward passthrough once an active press, window move, or
    /// window resize ends while native hit-testing is recovered.
    pub(super) fn settle_forward_passthrough_after_gesture(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        was_active: bool,
        resample_cursor: bool,
    ) {
        if !was_active || self.forward_gesture_active(id) {
            return;
        }
        let active_forward = self.window_contexts.get(&id).is_some_and(|host| {
            host.passthrough_mode == MousePassthroughMode::Forward && !host.os_mouse_passthrough
        });
        if !active_forward {
            return;
        }
        if resample_cursor {
            match self.sample_client_pointer(id) {
                Some(point) => self.input_mut(id).set_cursor(point),
                None => {
                    self.restore_forward_passthrough(event_loop, id);
                    return;
                }
            }
        }
        if !self.forward_hits_content(id) {
            self.restore_forward_passthrough(event_loop, id);
        }
    }

    /// An occluded or hidden Forward window cannot receive the pointer event
    /// that normally moves it from content back to transparent space. Reset
    /// native hit-testing while it is unavailable so sampling can resume when
    /// the window becomes visible again.
    pub(super) fn reset_forward_passthrough_if_needed(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
    ) {
        self.observe_passthrough_pointer(event_loop, id, None);
        if self.window_contexts.get(&id).is_some_and(|host| {
            host.passthrough_mode == MousePassthroughMode::Forward && !host.os_mouse_passthrough
        }) {
            // The pointer was over content; what it held there ends with it,
            // as when it moves off to transparent space.
            self.restore_forward_passthrough(event_loop, id);
        }
    }

    pub(super) fn open_window(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        settings: WindowDescriptor,
    ) -> Result<WindowEvent, String> {
        if self.shutting_down {
            return Err("window host has stopped".into());
        }
        if self.render_suspended {
            return Err("shared GPU recovery pending".into());
        }
        if self.window(id).is_some() {
            return Err("window identity is already live".into());
        }
        crate::window_service::validate_descriptor(&settings).map_err(|error| error.to_string())?;
        let mut settings = settings;
        if settings.anchor.is_some() {
            popup::normalize_popup(&mut settings);
        }
        let restoration = nana_ui_platform::ViewStateStore::new(
            self.store.clone(),
            settings.restoration_scope.clone(),
        );
        restore_window_geometry(&mut settings, &restoration);
        if let Some(parent) = settings.parent
            && (self.window(parent).is_none() || self.closing_windows.contains(&parent))
        {
            return Err("parent window does not exist".into());
        }
        if settings.modal {
            let parent = settings
                .parent
                .ok_or_else(|| "modal window requires a parent".to_string())?;
            if self.window(parent).is_none() {
                return Err(format!("modal parent window {} does not exist", parent.0));
            }
            if self.active_modal_child(parent).is_some() {
                return Err(format!(
                    "modal parent window {} is already blocked",
                    parent.0
                ));
            }
        }
        if let (WindowRole::Underlay, Some(parent)) = (settings.role, settings.parent) {
            normalize_underlay(&mut settings, &self.geometry_of(parent));
        }
        // An anchored popup is created at its solved frame, so its first show
        // is already in place. A platform that cannot say where the owner is
        // leaves the frame to the window manager and reports that after
        // `Ready`.
        let popup = settings.anchor.map(|anchor| {
            let session = popup::PopupSession::new(anchor, settings.initial_size);
            if let Ok(solved) =
                self.solve_popup(event_loop, settings.parent, &anchor, settings.initial_size)
            {
                settings.initial_position = Some(solved.placement.position);
                settings.initial_size = solved.logical_size;
            }
            session
        });
        let parent = settings
            .parent
            .and_then(|parent| self.window(parent).cloned());
        let requested_level = if settings.always_on_top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        };
        let initial_level = auxiliary_level(
            requested_level,
            settings
                .parent
                .filter(|_| settings.role != WindowRole::Underlay)
                .and_then(|id| self.window_contexts.get(&id).map(|host| host.level)),
        );
        // This window's own target, from its own descriptor and the process
        // backend policy.
        let surface_target = crate::presentation::resolve_window_surface_target(
            crate::presentation::window_surface_request(settings.surface, self.gpu_backend_policy),
            settings.surface.requires_composition(),
            self.composition,
        );
        if let Some(reason) = surface_target.forbidden_fallback() {
            // This window asked to fail rather than present another way, and
            // failing to open is reported to the application as such.
            return Err(format!(
                "window requires a platform compositor surface: {}",
                reason.label()
            ));
        }
        let desktop = scene_desktop(event_loop, settings.constrain_to_work_area);
        let backdrop_opacity = self.program.appearance_backdrop_opacity_for(id);
        let material_mode = self.program.window_material_mode_for(id);
        let window_background = self.program.window_background_for(id);
        let initial_theme = self.resolve_window_theme_with_settings(id, &settings);
        let initial_appearance = initial_theme.appearance();
        let mut composed_failed = false;
        let graphics = &self.graphics;
        let initial_attempt = window_factory::create_window_with_surface_retry(
            window_factory::WindowRole::Auxiliary,
            event_loop,
            &settings,
            surface_target,
            initial_appearance,
            material_mode,
            backdrop_opacity,
            window_background,
            false,
            true,
            id == WindowId::PRIMARY,
            |target| {
                scene_aux_window_attributes(
                    &settings,
                    parent.as_deref(),
                    &desktop,
                    target,
                    initial_level,
                )
            },
            |window, target, requested_material| {
                graphics
                    .create_surface_with_mode_policy(
                        Arc::clone(window),
                        requested_material.wants_transparent_surface(),
                        super::surface_mode_for(target),
                        settings.presentation_policy,
                    )
                    .map_err(|error| error.to_string())
            },
            || composed_failed = true,
        )?;
        if composed_failed {
            self.composition = crate::presentation::CompositionAvailability::Unavailable;
        }
        initial_attempt.provisional.keep();
        let window = initial_attempt.window;
        let surface = initial_attempt.surface;
        let surface_target = initial_attempt.target;
        let requested_material = initial_attempt.requested_material;
        let applied = initial_attempt.applied_material;
        let mut pending_native = PendingNativeWindow(Some(Arc::clone(&window)));
        // Glued beneath the parent before anything is shown, so the first
        // show already lands under it.
        let underlay = match (settings.role, parent.as_deref()) {
            (WindowRole::Underlay, Some(parent)) => Some(
                nana_window::Underlay::attach(parent, window.as_ref())
                    .map_err(|error| error.to_string())?,
            ),
            _ => None,
        };
        let auxiliary = if settings.role != WindowRole::Underlay {
            parent
                .as_deref()
                .map(|parent| attach_auxiliary(parent, window.as_ref()))
                .transpose()?
        } else {
            None
        };
        // The surface has answered, so this window's effective material and the
        // chrome that matches it are settled together, before it is shown.
        let presentation = ResolvedWindowPresentation::resolve(
            &settings,
            requested_material,
            applied,
            surface.wgpu_alpha_mode(),
            self.graphics.adapter_info().backend,
            surface_target,
            self.non_client,
        );
        self.note_native_chrome_write();
        apply_resolved_presentation(
            window.as_ref(),
            initial_appearance,
            &settings,
            &presentation,
            backdrop_opacity,
            window_background,
            true,
        );
        let profile = surface.profile().scene_profile();
        let _ = self
            .try_painter_mut(profile)
            .map_err(|error| error.to_string())?;
        // An underlay repeats part of its parent's picture; the parent's tree
        // is the one assistive technology reads.
        #[cfg(not(target_os = "android"))]
        let accessibility = (settings.role != WindowRole::Underlay).then(|| {
            HostedAccessibility::new(Arc::clone(&window), true, window.scale_factor() as f32)
        });
        let geometry = window_geometry(window.as_ref(), settings.system_caption);
        #[cfg(target_os = "windows")]
        let modal_parent = settings.modal.then_some(settings.parent).flatten();
        let level = auxiliary_level(
            requested_level,
            settings
                .parent
                .filter(|_| auxiliary.is_some())
                .and_then(|id| self.window_contexts.get(&id).map(|host| host.level)),
        );
        self.windows.register(id);
        let context = program_context(
            self.message_tx.clone(),
            Arc::clone(&self.host_work),
            &self.graphics,
            id,
            geometry,
            self.tasks.clone(),
            presentation,
            self.composition_work_of(id),
            window.theme().map(system_appearance_from_winit),
            &self.startup.handle,
        )
        .with_windows(&self.windows)
        .with_window_tag(settings.tag.clone())
        .with_reduced_motion(self.reduced_motion)
        .with_high_contrast(self.high_contrast)
        .with_reduced_transparency(self.reduced_transparency)
        .with_text_scale(self.text_scale)
        .with_store(Arc::clone(&self.program_store));
        if let Err(error) = self.program.initialize_window(id, &context) {
            self.windows.unregister(id);
            self.program.discard_window(id);
            // PendingNativeWindow owns platform cleanup for every failed stage.
            return Err(error);
        }
        pending_native.disarm();
        let _ = self.program.with_document_mut(id, |document| {
            document
                .context_mut()
                .set_theme_tokens(Arc::clone(&initial_theme))
        });
        self.window_themes.insert(id, initial_theme);
        self.sync_document_reduced_motion(id);
        self.sync_document_wheel_scroll_lines(id);
        self.sync_document_eyedropper(id);
        self.window_ids.insert(window.id(), id);
        self.apply_high_contrast(id);
        window.set_window_level(super::display::winit_level(level));
        let generation = *self.input_generations.entry(id).or_insert(1);
        let window_context = window_factory::WindowSessionBuilder {
            role: window_factory::WindowRole::Auxiliary,
            id,
            generation,
            surface,
            geometry,
            presentation,
            settings,
            #[cfg(not(target_os = "android"))]
            accessibility,
            level,
            requested_level,
            underlay,
            auxiliary,
        }
        .build(&self.proxy, &self.last_displays)?;
        self.window_contexts.insert(id, window_context);
        if let Some(host) = self.window_contexts.get_mut(&id) {
            host.popup = popup;
        }
        self.sync_auxiliary_window(id);
        #[cfg(target_os = "windows")]
        if let Some(parent) = modal_parent.and_then(|parent| self.window(parent)) {
            parent.set_enable(false);
        }
        let settings = self.settings_of(id);
        let (visible, focus_on_show) = (settings.visible, settings.focus_on_show);
        let blocked_parent = settings.modal.then_some(settings.parent).flatten();
        self.mutate_window_visibility(id, |window| {
            set_native_visible(window, visible, focus_on_show)
        });
        if visible {
            self.refresh_surface_display(id);
        }
        // Shown in place, then put back under its parent.
        if let Some(underlay) = self
            .window_contexts
            .get(&id)
            .and_then(|host| host.underlay.as_ref())
        {
            underlay.sync();
        }
        #[cfg(target_os = "macos")]
        if let Some(parent) = self
            .window_contexts
            .get(&id)
            .filter(|host| host.underlay.is_some())
            .and_then(|host| host.settings.parent)
        {
            self.apply_window_shadow(parent);
        }
        window.request_redraw();
        self.prepare_window_chrome(id, geometry.maximized);
        crate::host_diagnostics::window_opened(id, &geometry);
        // A modal takes the parent's input from here on: whatever the parent
        // held (a press, a capture, a preedit) ends now, not at a release the
        // parent will never see.
        if let Some(parent) = blocked_parent
            && self.window_contexts.contains_key(&parent)
        {
            self.input_mut(parent).clear_pointers();
            self.deliver_host_input(event_loop, parent, InputPayload::Focus { focused: false });
        }
        Ok(WindowEvent::Ready { id, geometry })
    }
    pub(super) fn sync_window_visibility(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
    ) {
        let occluded = self.occluded.contains(&id);
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return;
        };
        let window = host.surface.window();
        let minimized = window.is_minimized() == Some(true);
        let control_visible = host.control_visible && window.is_visible() != Some(false);
        let hidden = effective_window_hidden(control_visible, occluded, minimized);
        if host.reported_hidden == hidden {
            return;
        }
        host.reported_hidden = hidden;
        let update = self.program.window_event(
            WindowEvent::VisibilityChanged { id, hidden },
            &self.context_for(id),
        );
        self.apply_update(event_loop, update, None);
    }
    pub(super) fn close_window(&mut self, event_loop: &dyn ActiveEventLoop, id: WindowId) {
        if !self.window_contexts.contains_key(&id) || !self.closing_windows.insert(id) {
            return;
        }
        let generation = self.input_generations.entry(id).or_insert(1);
        // Endpoint generations are non-repeating identities. Saturating here
        // would keep `u64::MAX` forever and let a reused WindowId accept stale
        // events; match `InputSequencer::advance` and fail closed on exhaustion.
        *generation = next_input_generation(*generation);
        let source = nana_ui_platform::InputSourceId(id.0);
        let now = self.animation_clock.runtime_time(Instant::now());
        // Presses and captures the window held are cancelled while its
        // document is alive; a reused WindowId binds a newer generation.
        self.program.write_document(id, |document| {
            let _ = document.context_mut().unbind_input_source(source, now);
        });
        self.windows.unregister(id);
        self.popup_focus.forget(id);
        if id == WindowId::PRIMARY {
            self.release_startup_splash();
        }
        let children: Vec<_> = self
            .window_contexts
            .iter()
            .filter_map(|(&child, host)| (host.settings.parent == Some(id)).then_some(child))
            .collect();
        for child in children {
            self.close_window(event_loop, child);
        }
        if let Some(window) = self.window(id) {
            window.set_visible(false);
        }
        self.browsers.retain(|(window, _), _| *window != id);
        self.close_file_dialog(event_loop, id);
        self.close_color_sampler(event_loop, id);
        self.chrome.remove(&id);
        self.native_content.remove(&id);
        self.bind_after_present.remove(&id);
        #[cfg(target_os = "macos")]
        {
            self.present_transaction_pinned.remove(&id);
            self.live_resize_commit.remove(&id);
        }
        self.frame_schedules.remove(&id);
        self.producer_frames.remove(id);
        self.direct_output_traces.remove(&id);
        self.backbuffers.remove(&id);
        self.close_window_output(id);
        self.texture_subscriptions.remove(&id);
        if let Ok(mut targets) = self.image_targets.lock() {
            remove_image_target_index(&mut targets, &mut self.image_window_keys, id);
        } else {
            self.image_window_keys.remove(&id);
        }
        self.occluded.remove(&id);
        if let Some(painter) = self.painter.as_mut() {
            painter.remove_target(crate::RenderTargetId(id.0));
        }
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if let Some((_, live)) = self
            .live_frame_resize
            .take_if(|(session, _)| *session == id)
            && let Some(window) = self.window(id)
        {
            live.end(window.as_ref());
        }
        // A window that goes away takes its move with it; the gesture has no
        // document left to tell.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if self
            .live_frame_move
            .is_some_and(|(session, _, _)| session == id)
        {
            self.live_frame_move = None;
        }
        // Cleared before `Closed` runs, so a window that callback reopens with the
        // same identity is not treated as closing.
        self.closing_windows.remove(&id);
        if let Some(host) = self.window_contexts.remove(&id) {
            self.window_themes.remove(&id);
            #[cfg(target_os = "windows")]
            if let Some(parent_id) = host
                .settings
                .modal
                .then_some(host.settings.parent)
                .flatten()
                && !self.closing_windows.contains(&parent_id)
                // A modal opened while this one was closing still blocks the parent.
                && self.active_modal_child(parent_id).is_none()
                && let Some(parent) = self.window(parent_id)
            {
                parent.set_enable(true);
                self.focus_window(parent_id);
            }
            self.window_ids.remove(&host.surface.window().id());
            #[cfg(target_os = "macos")]
            if let Some(parent) = host.underlay.as_ref().and(host.settings.parent) {
                self.apply_window_shadow(parent);
            }
            drop(host);
            self.last_presentation_work.remove(&id);
            self.retain_active_presentations();
            nana_diagnostics::event!(nana_diagnostics::framework::window::CLOSED, window = id.0);
            let update = self
                .program
                .window_event(WindowEvent::Closed { id }, &self.context_for(id));
            self.apply_update(event_loop, update, None);
        }
        if self.window_contexts.is_empty() && !self.embedded {
            event_loop.exit();
        }
    }
    pub(super) fn focus_window(&self, mut id: WindowId) {
        while let Some(modal) = self.active_modal_child(id) {
            id = modal;
        }
        // Raising a window is not a style change; only the show is, and a
        // window that is already visible does not even get that far.
        self.mutate_window_visibility(id, |window| window.set_visible(true));
        if let Some(window) = self.window(id) {
            window.focus_window();
        }
    }

    fn effective_owned_level(&self, id: WindowId) -> Option<WindowLevel> {
        let host = self.window_contexts.get(&id)?;
        let owner = host
            .settings
            .parent
            .and_then(|parent| self.effective_owned_level(parent));
        if host.settings.role == WindowRole::Underlay {
            owner.or(Some(host.requested_level))
        } else {
            Some(auxiliary_level(
                host.requested_level,
                owner.filter(|_| host.auxiliary.is_some()),
            ))
        }
    }

    fn auxiliary_parent_policy(&self, mut parent: WindowId) -> Option<bool> {
        let level = self.effective_owned_level(parent)?;
        loop {
            let host = self.window_contexts.get(&parent)?;
            if host.surface.window().fullscreen().is_some() {
                return None;
            }
            match host.settings.parent {
                Some(owner) => parent = owner,
                None => return Some(level == WindowLevel::AlwaysOnTop),
            }
        }
    }

    fn prepare_auxiliary_levels(&self) {
        for host in self.window_contexts.values() {
            if let (Some(binding), Some(parent)) = (&host.auxiliary, host.settings.parent) {
                binding.set_parent_topmost(self.auxiliary_parent_policy(parent));
            }
        }
    }

    pub(super) fn sync_auxiliary_window(&self, id: WindowId) {
        let Some(host) = self.window_contexts.get(&id) else {
            return;
        };
        let Some(binding) = host.auxiliary.as_ref() else {
            return;
        };
        let parent = host
            .settings
            .parent
            .and_then(|parent| self.window_contexts.get(&parent));
        if let Some(parent) = parent {
            // Parent mode delivery precedes propagation to children. Derive
            // from the live owner, rather than temporarily using the child's
            // previous band while that propagation is still in flight.
            let policy = self.auxiliary_parent_policy(host.settings.parent.unwrap());
            binding.set_parent_topmost(policy);
            binding.sync(
                parent.presented.get(),
                policy.unwrap_or(false),
                self.effective_owned_level(id) == Some(WindowLevel::AlwaysOnTop),
            );
        }
    }

    pub(super) fn sync_auxiliaries_of(&self, parent: WindowId) {
        for (&id, host) in &self.window_contexts {
            if host.settings.parent == Some(parent) && host.auxiliary.is_some() {
                self.sync_auxiliary_window(id);
            }
        }
    }

    pub(super) fn note_window_presented(&mut self, id: WindowId) {
        let now = Instant::now();
        self.frame_schedules
            .entry(id)
            .or_default()
            .note_presented(now);
        if let Some(host) = self.window_contexts.get(&id)
            && !host.presented.replace(true)
        {
            self.sync_auxiliary_window(id);
            self.sync_auxiliaries_of(id);
        }
    }
    pub(super) fn move_window(&self, id: WindowId, position: (f32, f32)) {
        self.mutate_window_geometry(id, |window| move_to_desktop_position(window, position));
    }
    pub(super) fn set_window_bounds(&self, id: WindowId, position: (f32, f32), size: (f32, f32)) {
        self.mutate_window_geometry(id, |window| {
            move_to_desktop_position(window, position);
            let _ = window.request_surface_size(winit::dpi::Size::Logical(
                winit::dpi::LogicalSize::new(
                    f64::from(size.0.max(1.0)),
                    f64::from(size.1.max(1.0)),
                ),
            ));
        });
    }
    /// Lock or release the window's content aspect ratio. A windowed window
    /// takes the ratio at once; a maximized or fullscreen one when it is
    /// windowed again.
    pub(super) fn set_content_aspect_ratio(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        ratio: Option<f32>,
    ) {
        let ratio = nana_ui_platform::valid_aspect_ratio(ratio);
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return;
        };
        host.settings.content_aspect_ratio = ratio;
        host.aspect_conform_pending = ratio.is_some();
        self.sync_content_aspect_lock(id);
        self.conform_content_aspect(event_loop, id);
    }

    /// Hand the window's content aspect ratio to the platform: the minimum
    /// size it implies and the user-resize lock.
    pub(super) fn sync_content_aspect_lock(&self, id: WindowId) {
        let Some(host) = self.window_contexts.get(&id) else {
            return;
        };
        let settings = &host.settings;
        let base_minimum = self.effective_minimum_size_of(id);
        let minimum = settings.content_aspect_ratio.map_or(base_minimum, |ratio| {
            nana_ui_platform::aspect_minimum_size(base_minimum, ratio)
        });
        host.size_move
            .set_content_aspect_ratio(content_aspect_ratio(settings));
        host.surface.window().set_min_surface_size(Some(
            winit::dpi::LogicalSize::new(minimum.0, minimum.1).into(),
        ));
    }

    /// Change the window's minimum and/or maximum client size (`None` leaves
    /// that one as it is; `Some(None)` removes it) and bring a windowed
    /// window inside them at once. The minimum is kept in the descriptor so
    /// a content aspect lock derives its own minimum from it.
    pub(super) fn set_size_limits(
        &mut self,
        id: WindowId,
        minimum: Option<Option<(f64, f64)>>,
        maximum: Option<Option<(f64, f64)>>,
    ) {
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return;
        };
        if let Some(minimum) = minimum {
            host.settings.minimum_size = minimum.unwrap_or((1.0, 1.0));
        }
        if let Some(maximum) = maximum {
            host.maximum_size = maximum;
        }
        self.apply_effective_size_limits(id);
    }

    /// Re-apply the window's effective minimum and maximum client size limits
    /// (including zoom-scaled `min_content_size` and aspect ratio floor) and
    /// clamp a windowed window into them.
    pub(super) fn apply_effective_size_limits(&mut self, id: WindowId) {
        let geometry = self.geometry_of(id);
        let base_minimum = self.effective_minimum_size_of(id);
        let Some(host) = self.window_contexts.get(&id) else {
            return;
        };
        let settings = &host.settings;
        let minimum = settings.content_aspect_ratio.map_or(base_minimum, |ratio| {
            nana_ui_platform::aspect_minimum_size(base_minimum, ratio)
        });
        let maximum = host
            .maximum_size
            .map(|maximum| (maximum.0.max(minimum.0), maximum.1.max(minimum.1)));
        let window = Arc::clone(host.surface.window());
        // The minimum and the aspect lock go together.
        self.sync_content_aspect_lock(id);
        window.set_max_surface_size(
            maximum.map(|size| winit::dpi::LogicalSize::new(size.0, size.1).into()),
        );
        // Platforms apply new limits at the next user resize, not to the
        // size the window has now; a windowed window is resized here.
        if geometry.maximized || covers_display(window.as_ref()) {
            return;
        }
        let size = (
            f64::from(geometry.logical_size.0),
            f64::from(geometry.logical_size.1),
        );
        let target = nana_ui_platform::size_within_limits(size, Some(minimum), maximum);
        if (target.0 - size.0).abs() >= 0.5 || (target.1 - size.1).abs() >= 0.5 {
            let _ = window
                .request_surface_size(winit::dpi::LogicalSize::new(target.0, target.1).into());
        }
    }

    /// Bring a windowed window owed its content aspect ratio to it, keeping
    /// its area and fitting the display that holds it. A maximized or
    /// fullscreen window stays owed until it is windowed again.
    pub(super) fn conform_content_aspect(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
    ) {
        let geometry = self.geometry_of(id);
        let minimum = self.effective_minimum_size_of(id);
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return;
        };
        if !host.aspect_conform_pending {
            return;
        }
        let Some(ratio) = host.settings.content_aspect_ratio else {
            host.aspect_conform_pending = false;
            return;
        };
        if geometry.maximized || covers_display(host.surface.window().as_ref()) {
            return;
        }
        host.aspect_conform_pending = false;
        let size = (
            f64::from(geometry.logical_size.0),
            f64::from(geometry.logical_size.1),
        );
        let limit = geometry.logical_position.and_then(|(x, y)| {
            let center = (f64::from(x) + size.0 / 2.0, f64::from(y) + size.1 / 2.0);
            scene_desktop(event_loop, true).logical_size_at(center)
        });
        let target = nana_ui_platform::aspect_window_size(size, ratio, minimum, limit);
        if (target.0 - size.0).abs() < 0.5 && (target.1 - size.1).abs() < 0.5 {
            return;
        }
        self.mutate_window_geometry(id, |window| {
            window.request_surface_size(winit::dpi::LogicalSize::new(target.0, target.1).into())
        });
    }

    pub(super) fn active_modal_child(&self, parent: WindowId) -> Option<WindowId> {
        self.window_contexts.iter().find_map(|(id, host)| {
            (host.settings.modal
                && host.settings.parent == Some(parent)
                && !self.closing_windows.contains(id))
            .then_some(*id)
        })
    }
    fn resolve_window_theme_from(
        &self,
        id: WindowId,
        parent: Option<WindowId>,
        role: WindowRole,
    ) -> Arc<crate::CompiledTheme> {
        const MAX_PARENT_DEPTH: usize = 8;
        if let Some(theme) = self.program.theme_for(id) {
            return theme;
        }
        if role == WindowRole::Underlay {
            return self.program.theme();
        }
        let mut cursor = parent;
        let mut depth = 0usize;
        while let Some(parent_id) = cursor {
            if parent_id == id || depth >= MAX_PARENT_DEPTH {
                break;
            }
            if let Some(theme) = self.program.theme_for(parent_id) {
                return theme;
            }
            cursor = self
                .window_contexts
                .get(&parent_id)
                .filter(|host| host.settings.role != WindowRole::Underlay)
                .and_then(|host| host.settings.parent);
            depth += 1;
        }
        self.program.theme()
    }

    pub(super) fn resolve_window_theme_with_settings(
        &self,
        id: WindowId,
        settings: &WindowDescriptor,
    ) -> Arc<crate::CompiledTheme> {
        self.resolve_window_theme_from(id, settings.parent, settings.role)
    }

    pub(super) fn resolve_window_theme(&self, id: WindowId) -> Arc<crate::CompiledTheme> {
        let (parent, role) = self
            .window_contexts
            .get(&id)
            .map_or((None, WindowRole::Main), |host| {
                (host.settings.parent, host.settings.role)
            });
        self.resolve_window_theme_from(id, parent, role)
    }

    pub(super) fn sync_appearance(&mut self) {
        let root_theme = self.program.theme();
        self.last_theme = root_theme.appearance();
        self.installed_theme = root_theme;
        // Per-window and auxiliary-inherited themes reach open window documents
        // incrementally; unchanged `Arc`s cost nothing.
        for id in self.known_window_ids() {
            let theme = self.resolve_window_theme(id);
            let changed = self
                .window_themes
                .get(&id)
                .is_none_or(|prev| !Arc::ptr_eq(prev, &theme));
            if changed {
                let _ = self.program.with_document_mut(id, |document| {
                    document.context_mut().set_theme_tokens(Arc::clone(&theme))
                });
                self.window_themes.insert(id, theme);
            }
        }
        if self.render_suspended {
            return;
        }
        for id in self.known_window_ids() {
            if self.window_contexts[&id].surface_retry.is_some() {
                continue;
            }
            if let Err(error) = self.sync_window_material(id) {
                self.suspend_surface(id, error);
            }
        }
    }

    pub(super) fn sync_window_material(&mut self, id: WindowId) -> Result<(), HostedGpuError> {
        let material_override = self
            .window_contexts
            .get(&id)
            .and_then(|host| host.material_override);
        self.apply_window_material(id, material_override, true)
    }

    pub(super) fn note_surface_handoff_presented(&mut self, id: WindowId, now: Instant) {
        if let Some(host) = self.window_contexts.get_mut(&id) {
            host.surface_handoff.note_frame_presented(now);
        }
    }

    pub(super) fn surface_handoff_wakeup(&self) -> Option<Instant> {
        self.window_contexts
            .values()
            .filter_map(|host| host.surface_handoff.commit_deadline())
            .min()
    }

    pub(super) fn complete_surface_handoffs(&mut self, now: Instant) {
        if self.render_suspended {
            return;
        }
        let ready: Vec<WindowId> = self
            .window_contexts
            .iter()
            .filter(|(_, host)| {
                host.surface_retry.is_none() && host.surface_handoff.ready_to_commit(now)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in ready {
            let material_override = self
                .window_contexts
                .get(&id)
                .and_then(|host| host.material_override);
            if let Err(error) = self.apply_window_material(id, material_override, false) {
                self.suspend_surface(id, error);
            }
        }
    }

    fn apply_window_material(
        &mut self,
        id: WindowId,
        material_override: Option<nana_window::MaterialEffect>,
        allow_staged_handoff: bool,
    ) -> Result<(), HostedGpuError> {
        let mode = self.program.window_material_mode_for(id);
        let desired = WindowAppearance {
            theme: self.resolve_window_theme(id).appearance(),
            material: material_override.unwrap_or(mode),
            opacity: AppearanceSettings::clamp_backdrop_opacity(
                self.program.appearance_backdrop_opacity_for(id),
            ),
            background: self.program.window_background_for(id),
        };
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return Ok(());
        };
        if host.applied_appearance == Some(desired) && !host.surface_handoff.paints_opaque_clear() {
            return Ok(());
        }
        let wants_transparent =
            window_wants_transparent_surface(host.settings.transparent, desired.material);
        let currently_transparent = host.presentation.effective().wants_transparent_surface();
        if allow_staged_handoff {
            let presented = host.presented.get();
            let fullscreen = host.mode.and_then(|mode| mode.fullscreen);
            match host.surface_handoff.plan(
                currently_transparent,
                wants_transparent,
                presented,
                fullscreen,
            ) {
                crate::presentation::SurfaceHandoffAction::ApplyNow => {}
                crate::presentation::SurfaceHandoffAction::StageOpaque
                | crate::presentation::SurfaceHandoffAction::DeferOpaqueInFullscreen => {
                    self.request_redraw(id);
                    return Ok(());
                }
            }
        } else {
            host.surface_handoff.finish();
        }
        // A material change never re-negotiates the presentation target; it
        // carries the verdict this window already reached.
        let surface_target = host.presentation.resolved_target();
        let non_client = self.non_client;
        let chrome_writes = &self.native_chrome_writes;
        let resolved = apply_changed_appearance(&mut host.applied_appearance, desired, || {
            clear_system_material(host.surface.window().as_ref());
            let (requested, applied) = apply_window_material(
                host.surface.window().as_ref(),
                desired.theme,
                &host.settings,
                desired.material,
                desired.opacity,
                desired.background,
            );
            self.graphics
                .apply_surface_alpha_mode(&mut host.surface, wants_transparent)?;
            let presentation = ResolvedWindowPresentation::resolve(
                &host.settings,
                requested,
                applied,
                host.surface.wgpu_alpha_mode(),
                self.graphics.adapter_info().backend,
                surface_target,
                non_client,
            );
            // Chrome follows this presentation in the same step, so a request
            // the surface demoted cannot leave transparent chrome behind.
            chrome_writes.set(chrome_writes.get().saturating_add(1));
            apply_resolved_presentation(
                host.surface.window().as_ref(),
                desired.theme,
                &host.settings,
                &presentation,
                desired.opacity,
                desired.background,
                true,
            );
            Ok(presentation)
        })?;
        if let Some(presentation) = resolved {
            host.presentation = presentation;
            // A new presentation starts with nothing recorded, and the
            // effective material decides between native and companion.
            self.apply_window_shadow(id);
            self.request_redraw_urgent(id);
        }
        Ok(())
    }

    /// GPU replacement requires reapplying effects even when the request is unchanged.
    pub(super) fn refresh_material(&mut self) {
        for host in self.window_contexts.values_mut() {
            host.applied_appearance = None;
        }
        self.sync_appearance();
    }
    /// Refreshes the cached window geometry from the live window state and
    /// reports whether it moved.
    pub(super) fn sync_geometry(&mut self, id: WindowId) -> bool {
        self.sync_auxiliary_window(id);
        self.sync_auxiliaries_of(id);
        let previous = self.geometry_of(id);
        let cached_scale = cached_reference_scale(&self.last_displays);
        if let Some(host) = self.window_contexts.get_mut(&id) {
            let window = host.surface.window().as_ref();
            let ref_scale = cached_scale.or_else(|| window_reference_scale(window));
            host.geometry = window_geometry_with_reference_scale(
                window,
                host.settings.system_caption,
                ref_scale,
            );
            if super::schedule::drawable_surface(host.geometry.physical_size) {
                host.drawable_geometry = host.geometry;
            }
        }
        let changed = self.geometry_of(id) != previous;
        let maximized = self.geometry_of(id).maximized;
        if let Some(session) = self.chrome.get_mut(&id) {
            session.state.update(WindowChromeEvent::MaximizedChanged {
                window: id,
                maximized,
            });
        }
        // Title bars mirror only maximize transitions; moves and plain resizes
        // leave them alone, and optimistic chrome toggles are not overwritten.
        if maximized != previous.maximized {
            self.sync_title_bar_maximized(id, maximized);
        }
        if changed {
            self.persist_geometry(id);
        }
        self.sync_underlays_of(id);
        changed
    }

    /// Bring every underlay of `parent` to its current frame, level and
    /// visibility. Cheap and idempotent; on Windows a subclass on the parent
    /// already follows it within the same message.
    pub(super) fn sync_underlays_of(&self, parent: WindowId) {
        for host in self.window_contexts.values() {
            if host.settings.parent == Some(parent)
                && let Some(underlay) = host.underlay.as_ref()
            {
                underlay.sync();
            }
        }
    }

    fn persist_geometry(&self, id: WindowId) {
        let Some(host) = self.window_contexts.get(&id) else {
            return;
        };
        if host.settings.persist_key.is_none() {
            return;
        }
        let fullscreen = host
            .mode
            .as_ref()
            .is_some_and(|mode| mode.fullscreen.is_some());
        let minimized = host.surface.window().is_minimized() == Some(true);
        let _ = persist_live_window_geometry(
            &nana_ui_platform::ViewStateStore::new(
                self.store.clone(),
                host.settings.restoration_scope.clone(),
            ),
            &host.settings,
            &host.geometry,
            fullscreen,
            minimized,
        );
    }
    #[cfg(target_os = "macos")]
    pub(super) fn pin_present_transaction(&mut self, id: WindowId) {
        if self.present_transaction_pinned.contains(&id) {
            return;
        }
        if let Some(window) = self.window(id)
            && nana_window::set_present_transaction(window.as_ref(), true)
        {
            self.present_transaction_pinned.insert(id);
        }
    }
    /// Releases transaction presents once their resize gesture is over. The
    /// pinned mode serializes every present with a Core Animation commit.
    /// Native AppKit live resize does not pin: coalesced frames already
    /// return to the tracking loop, and a transaction present would wait.
    #[cfg(target_os = "macos")]
    pub(super) fn unpin_idle_present_transactions(&mut self) {
        let pinned: Vec<WindowId> = self.present_transaction_pinned.iter().copied().collect();
        for id in pinned {
            let Some(window) = self.window(id) else {
                self.present_transaction_pinned.remove(&id);
                continue;
            };
            if self.is_live_resize(id) {
                continue;
            }
            nana_window::set_present_transaction(window.as_ref(), false);
            self.present_transaction_pinned.remove(&id);
        }
    }
    pub(super) fn resize_window(&mut self, id: WindowId) {
        if self.render_suspended {
            return;
        }
        // Native macOS drags coalesce to the refresh interval and present the
        // window's real size. They do not take the latency-2 policy: leaving
        // it would reconfigure the swapchain again when the gesture ends.
        let live = self.size_move_resizing(id) || self.custom_frame_resize_active(id);
        // The program's own cadence or steady external-producer presentation:
        // a compositor motion or a window output turns demand continuous for a
        // moment, and following it would reconfigure the swapchain at each
        // start and stop.
        let continuous = uses_continuous_swapchain_latency(
            self.program.frame_demand(id),
            self.program.continuous_presentation(id),
        );
        if let Some(host) = self.window_contexts.get_mut(&id)
            && host.surface_retry.is_none()
        {
            host.surface.set_continuous_redraw(continuous);
            self.graphics.prepare_surface_frame(&mut host.surface, live);
        }
    }
    /// Windows size-move, a host-driven frame drag, or AppKit's live-resize
    /// tracking loop. The native macOS loop does not set [`LiveSizeMove`].
    pub(super) fn is_live_resize(&self, id: WindowId) -> bool {
        self.size_move_resizing(id)
            || self.custom_frame_resize_active(id)
            || self.native_live_resize_gesture(id)
    }
    fn custom_frame_resize_active(&self, id: WindowId) -> bool {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            self.live_frame_resize
                .as_ref()
                .is_some_and(|(session, _)| *session == id)
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = id;
            false
        }
    }
    #[cfg(target_os = "macos")]
    pub(super) fn native_live_resize_gesture(&self, id: WindowId) -> bool {
        self.window(id)
            .is_some_and(|window| nana_window::native_live_resize_active(window.as_ref()))
    }
    #[cfg(not(target_os = "macos"))]
    pub(super) fn native_live_resize_gesture(&self, id: WindowId) -> bool {
        let _ = id;
        false
    }
    /// `true` when this native live-resize step should return before layout
    /// and before configuring the swapchain. The last presented drawable is
    /// the previous commit's real window size. AppKit may scale it until the
    /// next commit, which configures the window's real size again.
    pub(super) fn defer_native_live_resize(&mut self, id: WindowId) -> bool {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = id;
            false
        }
        #[cfg(target_os = "macos")]
        {
            if !self.native_live_resize_gesture(id) {
                return false;
            }
            let now = Instant::now();
            let coalescer = self
                .live_resize_commit
                .get(&id)
                .copied()
                .unwrap_or(LiveResizeCoalescer::new());
            let (next, step) = coalescer.on_step(now);
            if step == LiveResizeStep::Defer {
                self.live_resize_commit.insert(id, next);
                return true;
            }
            false
        }
    }
    /// Starts the coalesce interval from a frame that really presented.
    pub(super) fn note_native_live_resize_presented(&mut self, id: WindowId) {
        #[cfg(target_os = "macos")]
        if self.native_live_resize_gesture(id) {
            let next = self
                .live_resize_commit
                .get(&id)
                .copied()
                .unwrap_or(LiveResizeCoalescer::new())
                .on_presented(Instant::now());
            self.live_resize_commit.insert(id, next);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = id;
    }
    /// After the tracking loop exits, deliver a skipped size at the window's
    /// real size.
    #[cfg(target_os = "macos")]
    pub(super) fn commit_finished_live_resizes(&mut self, event_loop: &dyn ActiveEventLoop) {
        let ids: Vec<WindowId> = self.live_resize_commit.keys().copied().collect();
        for id in ids {
            if self.native_live_resize_gesture(id) {
                continue;
            }
            let Some(coalescer) = self.live_resize_commit.remove(&id) else {
                continue;
            };
            if !coalescer.finish() || !self.window_contexts.contains_key(&id) {
                continue;
            }
            let geometry = self.geometry_of(id);
            let update = self
                .program
                .window_event(WindowEvent::Resized { id, geometry }, &self.context_for(id));
            self.apply_update(event_loop, update, None);
            self.request_redraw_urgent(id);
        }
    }
    pub(super) fn size_move_resizing(&self, id: WindowId) -> bool {
        self.window_contexts
            .get(&id)
            .is_some_and(|host| host.size_move.is_resizing())
    }
    /// Restore the native cursor after the pointer leaves this window. This
    /// must not probe the document: the last in-window target may have had
    /// `cursor:none`, and that state must not leak outside the window.
    pub(super) fn reset_window_cursor(&mut self, id: WindowId) {
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return;
        };
        let (icon, visible) = host.input_source.reset_cursor();
        let window = host.surface.window();
        nana_window::cursor::clear_custom_cursor(window.as_ref());
        window.set_cursor_visible(visible);
        window.set_cursor(icon.into());
    }

    /// Starts a window move for `WindowCommand::Drag`, the one signal any
    /// trigger uses to say "move this window with the gesture in flight".
    ///
    /// A gesture held with the primary button keeps the platform's own move
    /// unless the window asks for `host_managed_drag` or has an independent
    /// macOS underlay: AppKit's server-driven drag can move the UI ahead of
    /// its move notifications, leaving that underlay visibly behind. Moving
    /// both in the host's input turn keeps their geometry together without
    /// joining the capture attachment group. The platform path is
    /// the only one with edge snapping, and on macOS with Spaces. Any other
    /// button is followed by the host, because the platform drag assumes a
    /// primary press — AppKit ignores a drag whose current event is not one,
    /// and Win32 opens a caption move loop that only a primary release
    /// closes, leaving the window stuck to the cursor.
    pub(super) fn begin_window_move(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
    ) -> Result<(), crate::WindowError> {
        let Some(window) = self.window(id).cloned() else {
            return Ok(());
        };
        // A fullscreen window has nowhere to move to, whether the host or the
        // platform would drive the gesture.
        if covers_display(window.as_ref()) {
            return Err(crate::WindowError::OperationFailed(
                "cannot move fullscreen window".into(),
            ));
        }
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if let Some(button) = held_mouse_button(self.input_of(id).buttons())
            && uses_host_managed_drag(
                self.settings_of(id),
                button,
                self.window_contexts
                    .values()
                    .any(|host| host.settings.parent == Some(id) && host.underlay.is_some()),
            )
        {
            // A gesture the host declines reports that, rather than falling
            // back to the platform, which would take a press it cannot end for
            // a caption drag.
            return if self.start_frame_move(id, button) {
                Ok(())
            } else {
                Err(crate::WindowError::OperationFailed(
                    "host-managed window move ignored".into(),
                ))
            };
        }
        drag_scene_window(window.as_ref())?;
        self.begin_native_drag_presence(id);
        self.dispatch_pointer_cancel(event_loop, id);
        Ok(())
    }

    /// Captures the window origin so the pointer drives it from here on, and
    /// answers whether the host took the gesture.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn start_frame_move(&mut self, id: WindowId, button: i16) -> bool {
        let Some(window) = self.window(id).cloned() else {
            return false;
        };
        // A fullscreen window has nowhere to move to. A maximized one leaves
        // that state first, as the system move loop does, and the restored
        // frame comes back under the cursor at the same point across its
        // width, rather than at its old restored position.
        if covers_display(window.as_ref()) {
            return false;
        }
        let live = if geometry_maximized(window.as_ref()) {
            let grab = nana_window::LiveFrameMove::grab(window.as_ref());
            window.set_maximized(false);
            match grab {
                Some(grab) => nana_window::LiveFrameMove::begin_at(window.as_ref(), grab),
                None => nana_window::LiveFrameMove::begin(window.as_ref()),
            }
        } else {
            nana_window::LiveFrameMove::begin(window.as_ref())
        };
        let Some(live) = live else {
            return false;
        };
        self.live_frame_move = Some((id, button, live));
        true
    }

    /// Drives a running window move, and reports whether it took the event.
    ///
    /// Events are taken before the document sees them, so the gesture that
    /// moves the window does not also hover, press or drag anything in it.
    pub(super) fn consume_frame_move(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        input: &InputPayload,
    ) -> bool {
        // The host-driven window move exists only on macOS and Windows; the
        // rest of this function never touches the event loop.
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let _ = (event_loop, id, input);
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if let Some((session, owner, live)) = self.live_frame_move
            && session == id
        {
            match input {
                InputPayload::Pointer(PointerInput { phase, button, .. }) => {
                    match frame_move_step(*phase, *button, owner) {
                        FrameMoveStep::Follow => {
                            if let Some(window) = self.window(id) {
                                let _ = live.update(window.as_ref());
                            }
                            // Unlike a resize, a move leaves the drawable
                            // alone — the compositor carries the frame that is
                            // already there — so the window follows the
                            // pointer without a repaint. Only the recorded
                            // geometry has to keep up, for the persisted frame
                            // and for screen coordinates.
                            self.sync_geometry(id);
                        }
                        FrameMoveStep::Finish => self.end_live_frame_move(event_loop, id),
                        FrameMoveStep::Hold => {}
                    }
                    return true;
                }
                // The pointer is holding the window, so a wheel that reaches
                // the document would zoom or scroll whatever is under it in
                // the middle of repositioning the window.
                InputPayload::Wheel(_) => return true,
                // Escape puts the window back, the same way the system move
                // loop answers it.
                InputPayload::Key(key) if key.is_pressed() && key.logical.0 == "Escape" => {
                    if let Some(window) = self.window(id) {
                        let _ = live.cancel(window.as_ref());
                    }
                    self.sync_geometry(id);
                    self.end_live_frame_move(event_loop, id);
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    /// Ends the window move for `id` if one is running.
    ///
    /// The gesture kept its own events while the window followed it, so the
    /// document is told it ended — otherwise a press it never saw released
    /// would stay held.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub(super) fn end_live_frame_move(&mut self, event_loop: &dyn ActiveEventLoop, id: WindowId) {
        if self
            .live_frame_move
            .take_if(|(session, _, _)| *session == id)
            .is_some()
        {
            self.dispatch_pointer_cancel(event_loop, id);
            self.request_redraw(id);
        }
    }

    /// Whether a host-driven window move owns `id`'s pointer right now.
    pub(super) fn frame_move_active(&self, id: WindowId) -> bool {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            self.live_frame_move
                .as_ref()
                .is_some_and(|(session, _, _)| *session == id)
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = id;
            false
        }
    }

    /// Whether a host-driven frame resize owns `id`'s pointer right now.
    pub(super) fn frame_resize_active(&self, id: WindowId) -> bool {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            self.live_frame_resize
                .as_ref()
                .is_some_and(|(session, _)| *session == id)
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = id;
            false
        }
    }

    /// Whether `id` is in the middle of a held pointer gesture, window move, or
    /// frame resize that must keep native hit-testing until it finishes.
    pub(super) fn forward_gesture_active(&self, id: WindowId) -> bool {
        self.frame_move_active(id)
            || self.frame_resize_active(id)
            || self
                .window_contexts
                .get(&id)
                .is_some_and(|host| host.input.buttons() != 0)
    }
    pub(super) fn consume_frame_resize(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        input: &InputPayload,
    ) -> bool {
        // The live frame-resize session exists only on macOS and Windows; the
        // rest of this function never touches the event loop.
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let _ = event_loop;
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if let Some((session, live)) = self.live_frame_resize
            && session == id
        {
            // The pinned winit win32 proc synthesizes `PointerLeft` from a
            // client-rect bounds check even while the drag is captured, so a
            // fast drag crossing the window edge arrives as `Cancel` and must
            // not end the session; only Up, a fresh primary press (lost Up),
            // or focus loss does.
            match input {
                InputPayload::Pointer(PointerInput {
                    phase: PointerPhase::Move,
                    ..
                }) => {
                    let updated = self
                        .window(id)
                        .is_some_and(|window| live.update(window.as_ref()));
                    if updated {
                        // `setFrame` from inside this pointer dispatch leaves
                        // winit's `SurfaceResized` queued for the next run-loop
                        // pass, and a redraw that waits for it lets the compositor
                        // composite the moved frame with the old drawable
                        // stretched. Sync geometry and paint in this stack, like
                        // the native live-resize path already does.
                        self.sync_geometry(id);
                        #[cfg(target_os = "windows")]
                        self.redraw_resized(event_loop, id);
                        #[cfg(not(target_os = "windows"))]
                        self.redraw(event_loop, id);
                    }
                    self.apply_window_cursor(id, Some(event_loop));
                    return true;
                }
                InputPayload::Pointer(PointerInput {
                    phase: PointerPhase::Cancel,
                    ..
                }) => {
                    self.apply_window_cursor(id, Some(event_loop));
                    return true;
                }
                InputPayload::Pointer(PointerInput {
                    phase: PointerPhase::Up,
                    ..
                }) => {
                    self.end_live_frame_resize(id);
                    self.request_redraw_urgent(id);
                    self.apply_window_cursor(id, Some(event_loop));
                    return true;
                }
                InputPayload::Pointer(PointerInput {
                    phase: PointerPhase::Down,
                    button: 0,
                    is_primary: true,
                    ..
                }) => self.end_live_frame_resize(id),
                _ => {}
            }
        }
        let InputPayload::Pointer(PointerInput {
            phase: PointerPhase::Down,
            button: 0,
            is_primary: true,
            x,
            y,
            ..
        }) = input
        else {
            return false;
        };
        let Some(edge) = self.frame_resize_edge_at(id, *x, *y) else {
            return false;
        };
        self.start_frame_resize(id, edge);
        true
    }
    /// Ends the live frame resize for `id` if one is running, releasing the
    /// mouse capture.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub(super) fn end_live_frame_resize(&mut self, id: WindowId) {
        if let Some((_, live)) = self
            .live_frame_resize
            .take_if(|(session, _)| *session == id)
            && let Some(window) = self.window(id)
        {
            live.end(window.as_ref());
        }
    }
    pub(super) fn start_frame_resize(&mut self, id: WindowId, edge: WindowResizeEdge) {
        let Some(window) = self.window(id).cloned() else {
            return;
        };
        if covers_display(window.as_ref()) {
            return;
        }
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            if let Some(live) =
                nana_window::LiveFrameResize::begin(window.as_ref(), frame_resize_edge(edge))
            {
                self.live_frame_resize = Some((id, live));
                // Live latency policy is applied on the first resize frame
                // right before `acquire_frame`, so mousedown never clears the
                // swapchain with `ResizeBuffers` without presenting or doubles
                // `ResizeBuffers` on the first drag pixel.
                #[cfg(target_os = "macos")]
                self.pin_present_transaction(id);
                return;
            }
        }
        resize_scene_window(window.as_ref(), edge);
    }
    pub(super) fn frame_resize_edge_at(
        &mut self,
        id: WindowId,
        x: f32,
        y: f32,
    ) -> Option<WindowResizeEdge> {
        if let Some(host) = self.window_contexts.get(&id) {
            let snapshot = host.interaction_regions.snapshot();
            if snapshot.revision > 0 {
                return match snapshot.classify(x, y) {
                    nana_ui_platform::NativeHitTestClass::Resize(edge) => Some(edge),
                    _ => None,
                };
            }
        }
        let fullscreen = self
            .window(id)
            .is_some_and(|window| covers_display(window.as_ref()));
        // `x` and `y` are content coordinates, like the pointer they came from.
        let edge = frame_resize_edge_for(
            self.settings_of(id),
            &self.content_geometry_of(id),
            fullscreen,
            x,
            y,
        )?;
        if self.caption_control_at(id, x, y) {
            return None;
        }
        Some(edge)
    }
    fn caption_control_at(&mut self, id: WindowId, x: f32, y: f32) -> bool {
        self.program
            .read_document(id, |document| {
                pointer_hits_window_control(document.context(), document.document(), x, y)
            })
            .unwrap_or(false)
    }
    pub(super) fn settings_of(&self, id: WindowId) -> &WindowDescriptor {
        self.window_contexts
            .get(&id)
            .map(|host| &host.settings)
            .unwrap_or(&self.settings)
    }

    /// Moves or resizes a window, and does nothing else.
    ///
    /// Position and size are not window flags: winit stores them and calls
    /// `SetWindowPos`, so nothing rewrites `GWL_STYLE`/`GWL_EXSTYLE` and there
    /// is no chrome to reconcile. A move in particular must stay this cheap —
    /// the compositor moves the frame it already has, so a dragged window
    /// costs no redraw, no DWM corner and border rewrite, and no style guard
    /// re-arm.
    pub(super) fn mutate_window_geometry<R>(
        &self,
        id: WindowId,
        mutate: impl FnOnce(&dyn winit::window::Window) -> R,
    ) -> Option<R> {
        self.window(id).map(|window| mutate(window.as_ref()))
    }

    /// Shows or hides a window.
    ///
    /// `WS_VISIBLE` is one of winit's own window flags, so this does rewrite
    /// the style and the chrome has to be put back — but it is not a paint,
    /// and callers decide whether the window owes a frame.
    pub(super) fn mutate_window_visibility<R>(
        &self,
        id: WindowId,
        mutate: impl FnOnce(&dyn winit::window::Window) -> R,
    ) -> Option<R> {
        self.prepare_auxiliary_levels();
        let result = self.window(id).map(|window| mutate(window.as_ref()));
        if result.is_some() {
            self.reconcile_native_chrome(id);
            self.sync_underlays_of(id);
            if let Some(host) = self.window_contexts.get(&id)
                && host.surface.window().is_visible() == Some(false)
            {
                host.presented.set(false);
            }
            self.sync_auxiliary_window(id);
            self.sync_auxiliaries_of(id);
        }
        result
    }

    /// Runs a winit call that can rewrite the window's native style, then puts
    /// NanaUI's chrome back on top of whatever winit wrote.
    ///
    /// Only paths that change a `WindowFlags` bit belong here — maximize,
    /// minimize, fullscreen, window level, resizable, cursor hit-testing —
    /// because those are the ones `apply_diff` rewrites the whole style for.
    /// The frame change it sends is a visual change, so this also asks for a
    /// frame.
    pub(super) fn mutate_native_style<R>(
        &mut self,
        id: WindowId,
        mutate: impl FnOnce(&dyn winit::window::Window) -> R,
    ) -> Option<R> {
        self.prepare_auxiliary_levels();
        let result = self.window(id).map(|window| mutate(window.as_ref()));
        if result.is_some() {
            self.reconcile_native_chrome(id);
            self.sync_underlays_of(id);
            self.request_redraw(id);
            self.sync_auxiliary_window(id);
            self.sync_auxiliaries_of(id);
        }
        result
    }

    /// Re-asserts this window's native chrome from its resolved presentation.
    ///
    /// The policy comes off `host.presentation`, which was settled when the
    /// surface answered; nothing here re-derives it from the request, so a
    /// window whose transparency fell back to solid cannot pick transparent
    /// chrome back up on a later style change.
    pub(super) fn reconcile_native_chrome(&self, id: WindowId) {
        let Some(host) = self.window_contexts.get(&id) else {
            return;
        };
        self.note_native_chrome_write();
        let window = host.surface.window();
        apply_native_chrome(window.as_ref(), &host.settings, &host.presentation, true);
        // Every style write can add or drop the `WS_EX_LAYERED` that turning
        // hit-testing off brings; without attributes DWM composes nothing of
        // a layered window, so a click-through composition window would keep
        // presenting frames nobody sees.
        nana_window::settle_layered_window(window.as_ref());
        // `prepare_client_chrome` centers the buttons the way a window
        // without a laid-out placeholder wants them.
        place_native_controls(host);
        // Style changes can bring hidden native buttons back.
        if !host.native_controls_visible {
            let _ = nana_window::set_native_window_controls_visible(
                window.as_ref(),
                false,
                std::time::Duration::ZERO,
            );
        }
    }

    /// Records one native-chrome write.
    ///
    /// Every path that writes chrome calls this, including the ones that go
    /// through [`apply_resolved_presentation`] directly rather than through
    /// [`Self::reconcile_native_chrome`]. A path that wrote chrome without
    /// counting it would be a hole in the steady-state gate: the contract
    /// would read zero while the window rewrote its frame styles on every
    /// frame.
    pub(super) fn note_native_chrome_write(&self) {
        self.native_chrome_writes
            .set(self.native_chrome_writes.get().saturating_add(1));
    }

    /// Moves the native window buttons onto the title bar's placeholder.
    ///
    /// The document is searched only after structural changes until a
    /// placeholder exists. The move itself runs every frame: AppKit lays the
    /// titlebar out on its own schedule and puts the buttons back, and the
    /// move returns without touching them once they sit on the box.
    pub(super) fn sync_native_window_controls(
        &mut self,
        id: WindowId,
        update: &crate::RuntimeFrameUpdate,
    ) {
        if !cfg!(target_os = "macos") {
            return;
        }
        let Some(host) = self.window_contexts.get(&id) else {
            return;
        };
        let hint = host.native_controls;
        let structure_changed = !update.scene.added.is_empty() || update.scene.order_changed;
        if host.settings.system_caption || (hint.is_none() && !structure_changed) {
            return;
        }
        let found = self
            .program
            .read_document(id, |document| {
                crate::window_chrome::native_window_controls(
                    document.context(),
                    document.document(),
                    hint,
                )
            })
            .flatten();
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return;
        };
        host.native_controls = found.map(|(node, _)| node);
        match found {
            // A hidden placeholder keeps its box: showing the buttons again
            // lays the titlebar out, and the box is what puts them back
            // before that frame is drawn.
            Some((_, None)) => {}
            Some((_, Some(bounds))) => {
                host.native_controls_box.set(Some(bounds));
                place_native_controls(host);
            }
            // Nothing marks a spot any more; the platform owns them again.
            None => host.native_controls_box.set(None),
        }
    }

    /// Puts the native buttons back on the placeholder right after something
    /// AppKit reacts to by laying the titlebar out again.
    fn reapply_native_window_controls(&self, id: WindowId) {
        if !cfg!(target_os = "macos") {
            return;
        }
        if let Some(host) = self.window_contexts.get(&id) {
            place_native_controls(host);
        }
    }
    /// The scale between the window's content units and its surface: the
    /// display's scale factor times the content zoom. Input, accessibility
    /// and drag-and-drop positions convert with it.
    pub(super) fn scale_factor(&self, id: WindowId) -> f32 {
        self.window(id)
            .map(|window| normalized_scale_factor(window.scale_factor() as f32))
            .unwrap_or(1.0)
            * self.content_zoom_of(id)
    }

    /// Apply [`WindowCommand::SetContentZoom`]: the next frame lays the
    /// document out in the smaller logical viewport and paints it larger.
    /// The window is neither resized nor recreated.
    pub(super) fn set_content_zoom(&mut self, id: WindowId, zoom: f32) {
        let zoom = nana_ui_platform::valid_content_zoom(zoom);
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return;
        };
        if host.content_zoom == zoom {
            return;
        }
        host.content_zoom = zoom;
        host.input_source.content_zoom = zoom;
        let has_min_content_size = host.settings.min_content_size.is_some();
        // The pointer the Runtime holds is in the old units; it is mapped
        // again on the next move.
        place_native_controls(host);
        if has_min_content_size {
            self.apply_effective_size_limits(id);
        }
        self.request_redraw(id);
    }
    pub(super) fn title_bar_chrome_action(
        &mut self,
        id: WindowId,
        input: &InputPayload,
    ) -> Option<WindowChromeAction> {
        let program = &mut self.program;
        let chrome = &mut self.chrome;
        program
            .read_document(id, |document| {
                let session = chrome
                    .entry(id)
                    .or_insert_with(|| WindowChromeSession::new(id));
                apply_title_bar_pointer(
                    &mut session.state,
                    &mut session.drag,
                    document.context(),
                    document.document(),
                    input,
                )
            })
            .flatten()
    }
    pub(super) fn merge_title_bar_chrome(
        &mut self,
        id: WindowId,
        action: Option<WindowChromeAction>,
        mut update: RuntimeProgramUpdate,
    ) -> RuntimeProgramUpdate {
        let Some(action) = action else {
            return update;
        };
        if action == WindowChromeAction::Close {
            // The title-bar close is the same request as the system one.
            return update.merge(
                self.program
                    .window_event(WindowEvent::CloseRequested { id }, &self.context_for(id)),
            );
        }
        let maximized = self
            .chrome
            .get(&id)
            .is_some_and(|session| session.state.is_maximized());
        if action == WindowChromeAction::ToggleMaximize {
            self.sync_title_bar_maximized(id, maximized);
        }
        update
            .window_commands
            .extend(window_commands_for_chrome_action(id, action, maximized));
        update
    }
    pub(super) fn prepare_window_chrome(&mut self, id: WindowId, maximized: bool) {
        let session = self
            .chrome
            .entry(id)
            .or_insert_with(|| WindowChromeSession::new(id));
        session.state.update(WindowChromeEvent::PrepareWindow(id));
        session.state.update(WindowChromeEvent::MaximizedChanged {
            window: id,
            maximized,
        });
        self.sync_title_bar_maximized(id, maximized);
    }
    /// Align the window's title bars with its maximized state through the
    /// component index, touching only bars that differ.
    pub(super) fn sync_title_bar_maximized(&mut self, id: WindowId, maximized: bool) {
        self.program.write_document(id, |document| {
            let document_id = document.document();
            nana_ui_shell::AppTitleBar::sync_maximized(
                document.context_mut(),
                document_id,
                maximized,
            );
        });
    }
}

impl<Program: RuntimeProgram> WindowManager<Program> {
    pub(super) fn drain_window_requests(&mut self, event_loop: &dyn ActiveEventLoop) {
        use crate::window_service::Request;
        let remaining = super::schedule::drain_host_batch(
            || {
                if self.shutting_down || event_loop.exiting() {
                    return false;
                }
                let Some(request) = self
                    .window_requests
                    .as_ref()
                    .and_then(|requests| requests.try_recv().ok())
                else {
                    return false;
                };
                match request {
                    Request::Displays(reply) => {
                        reply.finish(Ok(display::display_infos(event_loop)));
                    }
                    Request::SurfaceInfo(id, generation, reply) => {
                        if !self.windows.is_current(id, generation) {
                            reply.finish(Err(crate::WindowError::WindowClosed));
                        } else if self.render_suspended || self.graphics.gpu().is_lost() {
                            reply.finish(Err(crate::WindowError::OperationFailed(
                                "window surface recovery pending".into(),
                            )));
                        } else if let Some(host) = self.window_contexts.get(&id) {
                            let monitor = host.surface.window().current_monitor();
                            let primary = event_loop.primary_monitor();
                            let display = monitor
                                .as_ref()
                                .map(|monitor| display::display_info(monitor, primary.as_ref()));
                            let info = host
                                .surface
                                .surface_info(self.graphics.gpu().generation(), display);
                            reply.finish(info.filter(|_| host.surface_retry.is_none()).ok_or_else(
                                || {
                                    crate::WindowError::OperationFailed(
                                        "window surface recovery pending".into(),
                                    )
                                },
                            ));
                        } else {
                            reply.finish(Err(crate::WindowError::WindowClosed));
                        }
                    }
                    Request::PointerPosition(id, generation, reply) => {
                        reply.finish(if self.windows.is_current(id, generation) {
                            Ok(self.sample_client_pointer(id))
                        } else {
                            Err(crate::WindowError::WindowClosed)
                        });
                    }
                    Request::ScreenToContentPoint(id, generation, screen_position, reply) => {
                        reply.finish(if self.windows.is_current(id, generation) {
                            Ok(self.screen_to_content_point(id, screen_position))
                        } else {
                            Err(crate::WindowError::WindowClosed)
                        });
                    }
                    Request::Material(id, generation, effect, reply) => {
                        if !self.windows.is_current(id, generation) {
                            reply.finish(Err(crate::WindowError::WindowClosed));
                            return true;
                        }
                        if let Some(host) = self.window_contexts.get(&id)
                            && (self.render_suspended || host.surface_retry.is_some())
                        {
                            reply.finish(Err(crate::WindowError::OperationFailed(
                                "window surface recovery pending".into(),
                            )));
                            return true;
                        }
                        match self.apply_window_material(id, Some(effect), false) {
                            Ok(()) => {
                                self.window_contexts.get_mut(&id).unwrap().material_override =
                                    Some(effect);
                                reply.finish(Ok(self.material_of(id)));
                            }
                            Err(error) => {
                                let message = error.to_string();
                                self.suspend_surface(id, error);
                                reply.finish(Err(crate::WindowError::OperationFailed(message)));
                            }
                        }
                    }
                    Request::InteractionCapabilities(id, generation, reply) => {
                        if !self.windows.is_current(id, generation) {
                            reply.finish(Err(crate::WindowError::WindowClosed));
                            return true;
                        }
                        if let Some(host) = self.window_contexts.get_mut(&id) {
                            let window = Arc::clone(host.surface.window());
                            reply.finish(Ok(host.interaction.capabilities(window.as_ref())));
                        } else {
                            reply.finish(Err(crate::WindowError::WindowClosed));
                        }
                    }
                    Request::InteractionOutcome(id, generation, reply) => {
                        if !self.windows.is_current(id, generation) {
                            reply.finish(Err(crate::WindowError::WindowClosed));
                            return true;
                        }
                        if let Some(host) = self.window_contexts.get(&id) {
                            reply.finish(Ok(host.interaction.last_outcome().clone()));
                        } else {
                            reply.finish(Err(crate::WindowError::WindowClosed));
                        }
                    }
                    Request::InteractionSnapshot(id, generation, reply) => {
                        if !self.windows.is_current(id, generation) {
                            reply.finish(Err(crate::WindowError::WindowClosed));
                            return true;
                        }
                        self.sync_input_region(id);
                        if let Some(host) = self.window_contexts.get(&id) {
                            reply.finish(Ok(host.interaction_regions.snapshot().clone()));
                        } else {
                            reply.finish(Err(crate::WindowError::WindowClosed));
                        }
                    }
                    Request::Create(settings, reply) => {
                        let settings = *settings;
                        reply.finish(self.create_service_window(event_loop, settings));
                    }
                    Request::Native(id, generation, callback) => {
                        if !self.windows.is_current(id, generation) {
                            callback(Err(crate::WindowError::WindowClosed));
                            return true;
                        }
                        use raw_window_handle::HasWindowHandle;
                        match self.window(id) {
                            Some(window) => callback(
                                window
                                    .window_handle()
                                    .map_err(|e| crate::WindowError::Unsupported(e.to_string())),
                            ),
                            None => callback(Err(crate::WindowError::WindowClosed)),
                        }
                    }
                    Request::Control(id, generation, control, reply) => {
                        let control = *control;
                        if !self.windows.is_current(id, generation) {
                            reply.finish(Err(crate::WindowError::WindowClosed));
                            return true;
                        }
                        reply.finish(self.control_window(event_loop, id, control));
                    }
                }
                !self.shutting_down && !event_loop.exiting()
            },
            Instant::now,
        );
        if remaining {
            self.host_work.wake();
        }
    }

    /// Allocate a host-owned identity and open a fully initialized window.
    pub(super) fn create_service_window(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        settings: WindowDescriptor,
    ) -> Result<crate::WindowHandle, crate::WindowError> {
        use crate::WindowError;
        if self.shutting_down {
            return Err(WindowError::HostStopped);
        }
        // Skip program-chosen identities (such as hashed dock windows) already live here.
        let id = loop {
            let id = WindowId(self.next_window_id);
            self.next_window_id = self.next_window_id.checked_add(1).ok_or_else(|| {
                WindowError::InitializationFailed("window identities exhausted".into())
            })?;
            if !self.window_contexts.contains_key(&id) {
                break id;
            }
        };
        let event = self
            .open_window(event_loop, id, settings)
            .map_err(WindowError::InitializationFailed)?;
        let update = self.program.window_event(event, &self.context_for(id));
        self.apply_update(event_loop, update, None);
        self.finish_ready(event_loop, id);
        // `Ready` has been delivered, so creation itself succeeded; a window its
        // own `Ready` handling closed resolves as closed, not as a failed creation.
        if self.shutting_down {
            Err(WindowError::HostStopped)
        } else if self.window(id).is_some() {
            Ok(self.windows.handle(id))
        } else {
            Err(WindowError::WindowClosed)
        }
    }

    /// Show or hide `id` on the application's request (or a light dismiss).
    pub(super) fn set_window_visible(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        visible: bool,
    ) {
        if visible {
            // The owner may have moved while the popup was hidden.
            self.place_popup(event_loop, id);
        } else {
            self.popup_focus.forget(id);
        }
        if let Some(host) = self.window_contexts.get_mut(&id) {
            host.control_visible = visible;
            if !visible {
                host.presented.set(false);
            }
        } else {
            return;
        }
        let focus_on_show = self.settings_of(id).focus_on_show;
        self.mutate_window_visibility(id, |window| {
            set_native_visible(window, visible, focus_on_show)
        });
        // Frames were deferred while hidden; a shown window repaints
        // without relying on the program to request it.
        if visible {
            self.request_redraw_urgent(id);
        } else {
            self.hide_pointer_presence(event_loop, id);
            self.reset_forward_passthrough_if_needed(event_loop, id);
        }
        self.sync_window_visibility(event_loop, id);
        if visible {
            let (observed_display, _) = self.sync_window_mode(event_loop, id);
            if !observed_display {
                self.refresh_surface_display(id);
            }
        }
    }

    fn control_window(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        control: crate::window_service::Control,
    ) -> Result<(), crate::WindowError> {
        use crate::window_service::{Control, validate_size};
        use crate::{WindowCursor, WindowError};
        let window = self.window(id).cloned().ok_or(WindowError::WindowClosed)?;
        match control {
            Control::Visible(visible) => self.set_window_visible(event_loop, id, visible),
            Control::Size(size) => {
                validate_size(size)?;
                // An anchored popup's size is a request the host caps and
                // places; every other window takes it as given.
                if !self.set_popup_size(event_loop, id, size) {
                    self.mutate_window_geometry(id, |window| {
                        window.request_surface_size(
                            winit::dpi::LogicalSize::new(size.0, size.1).into(),
                        )
                    });
                }
            }
            Control::MinSize(size) => {
                if let Some(size) = size {
                    validate_size(size)?;
                }
                self.set_size_limits(id, Some(size), None);
            }
            Control::MaxSize(size) => {
                if let Some(size) = size {
                    validate_size(size)?;
                }
                self.set_size_limits(id, None, Some(size));
            }
            Control::Resizable(value) => {
                if let Some(host) = self.window_contexts.get_mut(&id) {
                    host.settings.resizable = value;
                }
                self.mutate_native_style(id, |window| window.set_resizable(value));
                self.sync_input_region(id);
            }
            Control::Level(level) => self.set_window_level(event_loop, id, level),
            Control::ContentProtected(protected) => {
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                window.set_content_protected(protected);
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                {
                    let _ = protected;
                    return Err(WindowError::Unsupported("native content protection".into()));
                }
            }
            Control::CursorVisible(visible) => {
                self.window_contexts
                    .get_mut(&id)
                    .unwrap()
                    .cursor_visible_override = Some(visible);
                if !visible {
                    nana_window::cursor::clear_custom_cursor(window.as_ref());
                }
                window.set_cursor_visible(visible);
            }
            Control::Cursor(cursor) => {
                let host = self.window_contexts.get_mut(&id).unwrap();
                let is_automatic = matches!(cursor, WindowCursor::Automatic);
                let (icon, visible) = window_cursor_override(&cursor);
                host.cursor_override = icon;
                if is_automatic || visible.is_some() {
                    host.cursor_visible_override = visible;
                } else if host.cursor_visible_override == Some(false) {
                    host.cursor_visible_override = None;
                }
                self.apply_window_cursor(id, Some(event_loop));
            }
            Control::Redraw => window.request_redraw(),
            Control::Resize(edge) => {
                if covers_display(window.as_ref()) {
                    return Err(crate::WindowError::OperationFailed(
                        "cannot resize fullscreen window".into(),
                    ));
                }
                if !resize_custom_frame(window.as_ref(), frame_resize_edge(edge)) {
                    window
                        .drag_resize_window(match edge {
                            WindowResizeEdge::North => winit::window::ResizeDirection::North,
                            WindowResizeEdge::South => winit::window::ResizeDirection::South,
                            WindowResizeEdge::East => winit::window::ResizeDirection::East,
                            WindowResizeEdge::West => winit::window::ResizeDirection::West,
                            WindowResizeEdge::NorthEast => {
                                winit::window::ResizeDirection::NorthEast
                            }
                            WindowResizeEdge::NorthWest => {
                                winit::window::ResizeDirection::NorthWest
                            }
                            WindowResizeEdge::SouthEast => {
                                winit::window::ResizeDirection::SouthEast
                            }
                            WindowResizeEdge::SouthWest => {
                                winit::window::ResizeDirection::SouthWest
                            }
                        })
                        .map_err(window_request_error)?;
                }
            }
            Control::Command(WindowCommand::Drag(_)) => {
                self.begin_window_move(event_loop, id)?;
            }
            Control::Command(WindowCommand::SetMousePassthrough { enabled, .. }) => {
                self.set_mouse_passthrough_mode(
                    event_loop,
                    id,
                    MousePassthroughMode::passthrough(enabled),
                )?;
            }
            Control::Command(WindowCommand::SetMousePassthroughForward { enabled, .. }) => {
                self.set_mouse_passthrough_mode(
                    event_loop,
                    id,
                    MousePassthroughMode::forward(enabled),
                )?;
            }
            Control::Command(WindowCommand::Move { position, .. })
                if !position.0.is_finite() || !position.1.is_finite() =>
            {
                return Err(WindowError::InvalidParameter(
                    "position must be finite".into(),
                ));
            }
            Control::Command(WindowCommand::SetSkipTaskbar { skip_taskbar, .. }) => {
                self.set_skip_taskbar(event_loop, id, skip_taskbar)?;
            }
            Control::Command(WindowCommand::SetPopupAnchor { anchor, .. }) => {
                if let Some(anchor) = &anchor {
                    crate::window_service::validate_popup_anchor(
                        anchor,
                        self.settings_of(id).parent.is_some(),
                    )?;
                }
                self.set_popup_anchor(event_loop, id, anchor);
            }
            Control::Command(WindowCommand::SetFullscreen { fullscreen, .. }) => {
                self.set_window_fullscreen(event_loop, id, fullscreen)?;
            }
            Control::Command(command) => self.apply_window_command(event_loop, command),
        }
        // Style-changing operations restore client chrome at their mutation
        // boundary. Redraw/cursor requests must not rewrite native chrome, and
        // commands already use the same boundary in apply_window_command.
        Ok(())
    }
}

pub(super) fn scale_input_region_snapshot(
    mut snapshot: nana_ui_platform::InputRegionSnapshot,
    zoom: f32,
) -> nana_ui_platform::InputRegionSnapshot {
    if !zoom.is_finite() || zoom <= 0.0 || (zoom - 1.0).abs() <= 1e-5 {
        return snapshot;
    }
    snapshot.logical_size = (
        snapshot.logical_size.0 * zoom,
        snapshot.logical_size.1 * zoom,
    );
    for rect in &mut snapshot.rects {
        rect.x *= zoom;
        rect.y *= zoom;
        rect.width *= zoom;
        rect.height *= zoom;
    }
    snapshot
}

fn record_hit_test_class_metric(class: nana_ui_platform::NativeHitTestClass) {
    match class {
        nana_ui_platform::NativeHitTestClass::Client => {
            metric!(diagnostics_window::INTERACTION_HIT_TEST_CLIENT);
        }
        nana_ui_platform::NativeHitTestClass::Drag => {
            metric!(diagnostics_window::INTERACTION_HIT_TEST_DRAG);
        }
        nana_ui_platform::NativeHitTestClass::Resize(_) => {
            metric!(diagnostics_window::INTERACTION_HIT_TEST_RESIZE);
        }
        nana_ui_platform::NativeHitTestClass::PassThrough => {
            metric!(diagnostics_window::INTERACTION_HIT_TEST_PASSTHROUGH);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct WindowAppearance {
    theme: crate::ThemeAppearance,
    material: nana_window::MaterialEffect,
    opacity: f32,
    /// The host's own window-surface colour, or `None` to follow the theme.
    /// It rides here so a host that changes only this still re-applies.
    background: Option<nana_ui_core::SemanticColor>,
}

/// Moves a window's native buttons onto the placeholder box last laid out
/// for it. Without a box, or off macOS, nothing moves.
/// Deduplicates Forward-passthrough pointer observations so stationary cursors
/// do not emit repeated [`WindowEvent::PassthroughPointerObserved`] events.
pub(super) fn passthrough_pointer_change(
    previous: &mut Option<(f32, f32)>,
    next: Option<(f32, f32)>,
) -> Option<Option<(f32, f32)>> {
    let next = next.filter(|(x, y)| x.is_finite() && y.is_finite());
    let changed = match (*previous, next) {
        (None, None) => false,
        (Some((px, py)), Some((nx, ny))) => (px - nx).abs() >= 0.25 || (py - ny).abs() >= 0.25,
        _ => true,
    };
    if changed {
        *previous = next;
        Some(next)
    } else {
        None
    }
}

pub(super) fn place_native_controls(host: &WindowContext) {
    let Some(bounds) = host.native_controls_box.get() else {
        return;
    };
    // The placeholder's box is in content units; the buttons sit in the
    // window's.
    let zoom = f64::from(host.content_zoom);
    let _ = nana_window::place_native_window_controls(
        host.surface.window().as_ref(),
        f64::from(bounds.x) * zoom,
        f64::from(bounds.y) * zoom,
        f64::from(bounds.width) * zoom,
        f64::from(bounds.height) * zoom,
    );
}

fn apply_changed_appearance<T>(
    applied: &mut Option<WindowAppearance>,
    desired: WindowAppearance,
    apply: impl FnOnce() -> Result<T, HostedGpuError>,
) -> Result<Option<T>, HostedGpuError> {
    if *applied == Some(desired) {
        return Ok(None);
    }
    let outcome = apply()?;
    *applied = Some(desired);
    Ok(Some(outcome))
}

pub(super) fn uses_continuous_swapchain_latency(
    demand: crate::FrameDemand,
    continuous_presentation: bool,
) -> bool {
    matches!(demand, crate::FrameDemand::Continuous(_)) || continuous_presentation
}

#[cfg(test)]
#[path = "windows_tests.rs"]
mod tests;

/// Show or hide a native window. One whose descriptor declines focus on show
/// is ordered front without activation where the platform supports it, both
/// on its first show and when shown again.
pub(super) fn set_native_visible(
    window: &dyn winit::window::Window,
    visible: bool,
    focus_on_show: bool,
) {
    if visible && !focus_on_show && nana_window::show_without_activation(window) {
        return;
    }
    window.set_visible(visible);
}

fn native_skip_taskbar(
    window: &dyn winit::window::Window,
    skip: bool,
) -> Result<(), crate::WindowError> {
    nana_window::set_skip_taskbar(window, skip).map_err(|error| match error {
        nana_window::SkipTaskbarError::Unsupported(reason) => {
            crate::WindowError::Unsupported(reason)
        }
        nana_window::SkipTaskbarError::Failed(reason) => {
            crate::WindowError::OperationFailed(reason)
        }
    })
}

/// Apply `WindowDescriptor::skip_taskbar` while the window is still hidden, so
/// its first show is covered. The outcome is delivered by `finish_ready`.
pub(super) fn descriptor_skip_taskbar(
    window: &dyn winit::window::Window,
    settings: &WindowDescriptor,
) -> Option<Result<(), crate::WindowError>> {
    settings
        .skip_taskbar
        .then(|| native_skip_taskbar(window, true))
}

pub(super) fn window_request_error(error: winit::error::RequestError) -> crate::WindowError {
    match error {
        winit::error::RequestError::NotSupported(_) => {
            crate::WindowError::Unsupported(error.to_string())
        }
        _ => crate::WindowError::OperationFailed(error.to_string()),
    }
}

pub(super) fn move_to_desktop_position(window: &dyn winit::window::Window, position: (f32, f32)) {
    let scale = desktop_scale(window.scale_factor(), window_reference_scale(window));
    window.set_outer_position(desktop_position(
        (f64::from(position.0), f64::from(position.1)),
        scale,
    ));
}

/// What an underlay keeps of its descriptor: its title, tag, surface and
/// visibility. The rest follows from being glued beneath `parent`.
fn normalize_underlay(settings: &mut WindowDescriptor, parent: &WindowGeometry) {
    settings.initial_size = (
        f64::from(parent.logical_size.0.max(1.0)),
        f64::from(parent.logical_size.1.max(1.0)),
    );
    settings.minimum_size = (1.0, 1.0);
    settings.initial_position = None;
    settings.content_aspect_ratio = None;
    settings.maximized = false;
    settings.fullscreen = None;
    settings.transparent = true;
    settings.shadow = nana_ui_platform::WindowShadow::None;
    settings.always_on_top = false;
    settings.focus_on_show = false;
    settings.constrain_to_work_area = false;
    settings.skip_taskbar = true;
    settings.persist_key = None;
    settings.resizable = false;
}
