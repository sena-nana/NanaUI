//! Window commands, bounds/geometry mutations, aspect locks, size limits, and WindowService request draining.

use super::*;

pub(in crate::scene_host) fn content_aspect_ratio(settings: &WindowDescriptor) -> Option<f64> {
    settings.content_aspect_ratio.map(f64::from)
}

pub(in crate::scene_host) const fn should_apply_window_constraints_now(
    maximized: bool,
    covers_display: bool,
    minimized: bool,
) -> bool {
    !maximized && !covers_display && !minimized
}

impl<Program: RuntimeProgram> WindowManager<Program> {
    pub(in crate::scene_host) fn apply_window_command(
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
                let event = self
                    .open_window(event_loop, id, settings)
                    .unwrap_or_else(|error| WindowEvent::OpenFailed { id, error });
                self.emit(event_loop, event);
                self.then(event_loop, move |host, event_loop| {
                    host.finish_ready(event_loop, id);
                });
            }
            RoutedWindowCommand::Focus(id) => {
                // Hidden by the application: showing it is a visibility
                // change like any other, reported and repainted.
                if self
                    .window_contexts
                    .get(&id)
                    .is_some_and(|host| !host.control_visible)
                {
                    self.set_window_shown(event_loop, id, true, true);
                }
                self.then(event_loop, move |host, _| host.focus_window(id));
            }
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
                self.emit(
                    event_loop,
                    WindowEvent::Resized {
                        id,
                        geometry: self.geometry_of(id),
                    },
                );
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
                    .all(|size| nana_ui_renderer::__framework::validate_size(size).is_ok())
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
                    .all(|size| nana_ui_renderer::__framework::validate_size(size).is_ok())
                {
                    if let Some(host) = self.window_contexts.get_mut(&id) {
                        host.settings.min_content_size = minimum;
                    }
                    self.apply_effective_size_limits(id);
                }
            }
            RoutedWindowCommand::SetRememberedBounds(id) => {
                let WindowCommand::SetRememberedBounds { bounds, .. } = command else {
                    return;
                };
                if bounds.is_none_or(|bounds| bounds.is_valid()) {
                    if let Some(host) = self.window_contexts.get_mut(&id) {
                        host.remembered_bounds = bounds;
                    }
                    self.persist_geometry(id);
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
            RoutedWindowCommand::TakeHeldDrag(id) => {
                let WindowCommand::TakeHeldDrag { from, grab, .. } = command else {
                    return;
                };
                let _ = self.take_held_drag(event_loop, id, from, grab);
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

    /// Always emits `SkipTaskbarChanged`, including for a missing window.
    pub(in crate::scene_host) fn set_skip_taskbar(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        skip: bool,
    ) -> Result<(), nana_ui_renderer::WindowError> {
        let result = self
            .window(id)
            .map(|window| native_skip_taskbar(window.as_ref(), skip))
            .unwrap_or(Err(nana_ui_renderer::WindowError::WindowClosed));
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

    pub(super) fn emit_skip_taskbar_changed(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        result: &Result<(), nana_ui_renderer::WindowError>,
    ) {
        let skip_taskbar = self
            .window_contexts
            .get(&id)
            .is_some_and(|host| host.skip_taskbar);
        self.emit(
            event_loop,
            WindowEvent::SkipTaskbarChanged {
                id,
                skip_taskbar,
                result: result.clone().map_err(|error| error.to_string()),
            },
        );
    }

    pub(in crate::scene_host) fn move_window(&self, id: WindowId, position: (f32, f32)) {
        self.mutate_window_geometry(id, |window| move_to_desktop_position(window, position));
    }
    pub(in crate::scene_host) fn set_window_bounds(
        &self,
        id: WindowId,
        position: (f32, f32),
        size: (f32, f32),
    ) {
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
    pub(in crate::scene_host) fn set_content_aspect_ratio(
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
    pub(in crate::scene_host) fn sync_content_aspect_lock(&self, id: WindowId) {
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
    pub(in crate::scene_host) fn set_size_limits(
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
    pub(in crate::scene_host) fn apply_effective_size_limits(&mut self, id: WindowId) {
        let geometry = self.geometry_of(id);
        let base_minimum = self.effective_minimum_size_of(id);
        let Some(host) = self.window_contexts.get(&id) else {
            return;
        };
        let settings = &host.settings;
        let constrain_to_work_area = settings.constrain_to_work_area;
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
        if !should_apply_window_constraints_now(
            geometry.maximized,
            covers_display(window.as_ref()),
            window.is_minimized() == Some(true),
        ) {
            return;
        }
        let size = (
            f64::from(geometry.logical_size.0),
            f64::from(geometry.logical_size.1),
        );
        let target = nana_ui_platform::size_within_limits(size, Some(minimum), maximum);
        if (target.0 - size.0).abs() >= 0.5 || (target.1 - size.1).abs() >= 0.5 {
            if constrain_to_work_area
                && (target.0 > size.0 + 0.5 || target.1 > size.1 + 0.5)
                && let Some((x, y)) = geometry.logical_position
                && !self.last_displays.is_empty()
            {
                let desktop = window_factory::desktop_from_infos(&self.last_displays, true);
                let (clamped, _) = desktop.fit_window((f64::from(x), f64::from(y)), target);
                if (clamped.0 - f64::from(x)).abs() >= 0.5
                    || (clamped.1 - f64::from(y)).abs() >= 0.5
                {
                    window.set_outer_position(desktop_position(clamped, desktop.scale));
                }
            }
            let _ = window
                .request_surface_size(winit::dpi::LogicalSize::new(target.0, target.1).into());
        }
    }

    /// Bring a windowed window owed its content aspect ratio to it, keeping
    /// its area and fitting the display that holds it. A maximized or
    /// fullscreen window stays owed until it is windowed again.
    pub(in crate::scene_host) fn conform_content_aspect(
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
        if !should_apply_window_constraints_now(
            geometry.maximized,
            covers_display(host.surface.window().as_ref()),
            host.surface.window().is_minimized() == Some(true),
        ) {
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

    pub(in crate::scene_host) fn settings_of(&self, id: WindowId) -> &WindowDescriptor {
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
    pub(in crate::scene_host) fn mutate_window_geometry<R>(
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
    pub(in crate::scene_host) fn mutate_window_visibility<R>(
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

    pub(in crate::scene_host) fn drain_window_requests(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
    ) {
        use nana_ui_renderer::__framework::Request;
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
                            reply.finish(Err(nana_ui_renderer::WindowError::WindowClosed));
                        } else if self.render_suspended || self.graphics.gpu().is_lost() {
                            reply.finish(Err(nana_ui_renderer::WindowError::OperationFailed(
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
                                    nana_ui_renderer::WindowError::OperationFailed(
                                        "window surface recovery pending".into(),
                                    )
                                },
                            ));
                        } else {
                            reply.finish(Err(nana_ui_renderer::WindowError::WindowClosed));
                        }
                    }
                    Request::PointerPosition(id, generation, reply) => {
                        reply.finish(if self.windows.is_current(id, generation) {
                            Ok(self.sample_client_pointer(id))
                        } else {
                            Err(nana_ui_renderer::WindowError::WindowClosed)
                        });
                    }
                    Request::ScreenToContentPoint(id, generation, screen_position, reply) => {
                        reply.finish(if self.windows.is_current(id, generation) {
                            Ok(self.screen_to_content_point(id, screen_position))
                        } else {
                            Err(nana_ui_renderer::WindowError::WindowClosed)
                        });
                    }
                    Request::Material(id, generation, effect, reply) => {
                        if !self.windows.is_current(id, generation) {
                            reply.finish(Err(nana_ui_renderer::WindowError::WindowClosed));
                            return true;
                        }
                        if let Some(host) = self.window_contexts.get(&id)
                            && (self.render_suspended || host.surface_retry.is_some())
                        {
                            reply.finish(Err(nana_ui_renderer::WindowError::OperationFailed(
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
                                reply.finish(Err(nana_ui_renderer::WindowError::OperationFailed(
                                    message,
                                )));
                            }
                        }
                    }
                    Request::InteractionCapabilities(id, generation, reply) => {
                        if !self.windows.is_current(id, generation) {
                            reply.finish(Err(nana_ui_renderer::WindowError::WindowClosed));
                            return true;
                        }
                        if let Some(host) = self.window_contexts.get_mut(&id) {
                            let window = Arc::clone(host.surface.window());
                            reply.finish(Ok(host.interaction.capabilities(window.as_ref())));
                        } else {
                            reply.finish(Err(nana_ui_renderer::WindowError::WindowClosed));
                        }
                    }
                    Request::InteractionOutcome(id, generation, reply) => {
                        if !self.windows.is_current(id, generation) {
                            reply.finish(Err(nana_ui_renderer::WindowError::WindowClosed));
                            return true;
                        }
                        if let Some(host) = self.window_contexts.get(&id) {
                            reply.finish(Ok(host.interaction.last_outcome().clone()));
                        } else {
                            reply.finish(Err(nana_ui_renderer::WindowError::WindowClosed));
                        }
                    }
                    Request::InteractionSnapshot(id, generation, reply) => {
                        if !self.windows.is_current(id, generation) {
                            reply.finish(Err(nana_ui_renderer::WindowError::WindowClosed));
                            return true;
                        }
                        self.sync_input_region(id);
                        if let Some(host) = self.window_contexts.get(&id) {
                            reply.finish(Ok(host.interaction_regions.snapshot().clone()));
                        } else {
                            reply.finish(Err(nana_ui_renderer::WindowError::WindowClosed));
                        }
                    }
                    Request::Create(settings, reply) => {
                        let settings = *settings;
                        reply.finish(self.create_service_window(event_loop, settings));
                    }
                    Request::Host(payload) => {
                        if let Ok(req) =
                            payload.downcast::<crate::window_service::DesktopHostWindowRequest>()
                        {
                            let crate::window_service::DesktopHostWindowRequest::Native(
                                id,
                                generation,
                                callback,
                            ) = *req;
                            if !self.windows.is_current(id, generation) {
                                callback(Err(nana_ui_renderer::WindowError::WindowClosed));
                                return true;
                            }
                            use raw_window_handle::HasWindowHandle;
                            match self.window(id) {
                                Some(window) => callback(window.window_handle().map_err(|e| {
                                    nana_ui_renderer::WindowError::Unsupported(e.to_string())
                                })),
                                None => callback(Err(nana_ui_renderer::WindowError::WindowClosed)),
                            }
                        }
                    }
                    Request::Control(id, generation, control, reply) => {
                        let control = *control;
                        if !self.windows.is_current(id, generation) {
                            reply.finish(Err(nana_ui_renderer::WindowError::WindowClosed));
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

    pub(super) fn control_window(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        control: nana_ui_renderer::__framework::Control,
    ) -> Result<(), nana_ui_renderer::WindowError> {
        use crate::{WindowCursor, WindowError};
        use nana_ui_renderer::window_service::{Control, validate_size};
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
                    return Err(nana_ui_renderer::WindowError::OperationFailed(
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
            Control::Command(WindowCommand::TakeHeldDrag { from, grab, .. }) => {
                self.take_held_drag(event_loop, id, from, grab)?;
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
                    nana_ui_renderer::__framework::validate_popup_anchor(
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

fn native_skip_taskbar(
    window: &dyn winit::window::Window,
    skip: bool,
) -> Result<(), nana_ui_renderer::WindowError> {
    nana_window::set_skip_taskbar(window, skip).map_err(|error| match error {
        nana_window::SkipTaskbarError::Unsupported(reason) => {
            nana_ui_renderer::WindowError::Unsupported(reason)
        }
        nana_window::SkipTaskbarError::Failed(reason) => {
            nana_ui_renderer::WindowError::OperationFailed(reason)
        }
    })
}

/// Apply `WindowDescriptor::skip_taskbar` while the window is still hidden, so
/// its first show is covered. The outcome is delivered by `finish_ready`.
pub(in crate::scene_host) fn descriptor_skip_taskbar(
    window: &dyn winit::window::Window,
    settings: &WindowDescriptor,
) -> Option<Result<(), nana_ui_renderer::WindowError>> {
    settings
        .skip_taskbar
        .then(|| native_skip_taskbar(window, true))
}

pub(in crate::scene_host) fn window_request_error(
    error: winit::error::RequestError,
) -> nana_ui_renderer::WindowError {
    match error {
        winit::error::RequestError::NotSupported(_) => {
            nana_ui_renderer::WindowError::Unsupported(error.to_string())
        }
        _ => nana_ui_renderer::WindowError::OperationFailed(error.to_string()),
    }
}

pub(in crate::scene_host) fn move_to_desktop_position(
    window: &dyn winit::window::Window,
    position: (f32, f32),
) {
    let scale = desktop_scale(window.scale_factor(), window_reference_scale(window));
    window.set_outer_position(desktop_position(
        (f64::from(position.0), f64::from(position.1)),
        scale,
    ));
}
