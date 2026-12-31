//! Window open/close, focus, visibility, and auxiliary/underlay lifecycle coordination.

use super::*;
use crate::winit_input::system_appearance_from_winit;

pub(in crate::scene_host) fn effective_window_hidden(
    control_visible: bool,
    occluded: bool,
    minimized: bool,
) -> bool {
    !control_visible || occluded || minimized
}

/// Ownership adds a minimum band; an explicitly topmost auxiliary retains
/// its request when the owner returns to normal. Underlays have their own
/// native ordering contract and are never treated as auxiliary windows.
pub(in crate::scene_host) fn auxiliary_level(
    requested: WindowLevel,
    parent: Option<WindowLevel>,
) -> WindowLevel {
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

/// Advance a native window's input endpoint identity without ever reusing it.
/// This deliberately has the same exhaustion policy as `InputSequencer`.
pub(super) fn next_input_generation(generation: u64) -> u64 {
    generation
        .checked_add(1)
        .expect("input endpoint generation exhausted")
}

impl<Program: RuntimeProgram> WindowManager<Program> {
    /// After `Ready`: deliver the descriptor's taskbar outcome, then the initial
    /// mode. A failed taskbar request does not undo creation.
    pub(in crate::scene_host) fn finish_ready(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
    ) {
        if let Some(result) = self
            .window_contexts
            .get_mut(&id)
            .and_then(|host| host.skip_taskbar_report.take())
        {
            self.emit_skip_taskbar_changed(event_loop, id, &result);
        }
        self.then(event_loop, move |host, event_loop| {
            host.sync_window_mode(event_loop, id);
            host.apply_window_shadow(id);
            // The window was created at its solved frame; this settles what
            // the platform actually gave it and reports the outcome.
            host.then(event_loop, move |host, event_loop| {
                host.place_popup(event_loop, id);
            });
        });
    }

    pub(in crate::scene_host) fn open_window(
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
        nana_ui_renderer::__framework::validate_descriptor(&settings)
            .map_err(|error| error.to_string())?;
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
                        super::super::surface_wants_alpha(&settings, requested_material),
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
        let presentation = crate::presentation::resolve_window_presentation(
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
        let accessibility = (settings.role != WindowRole::Underlay)
            .then(|| super::super::accessibility::create_window_accessibility(&window, true));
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
            Arc::clone(&self.driver.dispatch),
            &self.graphics,
            id,
            geometry,
            self.driver.tasks.clone(),
            presentation.clone(),
            self.composition_work_of(id),
            window.theme().map(system_appearance_from_winit),
            &self.startup.handle,
        );
        let context =
            nana_ui_renderer::__framework::program_context_with_windows(context, &self.windows)
                .with_window_tag(settings.tag.clone());
        let context = nana_ui_renderer::__framework::program_context_with_reduced_motion(
            context,
            self.reduced_motion,
        );
        let context = nana_ui_renderer::__framework::program_context_with_high_contrast(
            context,
            self.high_contrast,
        );
        let context = nana_ui_renderer::__framework::program_context_with_reduced_transparency(
            context,
            self.reduced_transparency,
        );
        let context = nana_ui_renderer::__framework::program_context_with_text_scale(
            context,
            self.text_scale,
        );
        let context = nana_ui_renderer::__framework::program_context_with_store(
            context,
            Arc::clone(&self.program_store),
        );
        if let Err(error) = self.program.initialize_window(id, &context) {
            self.windows.unregister(id);
            self.program.discard_window(id);
            // PendingNativeWindow owns platform cleanup for every failed stage.
            return Err(error);
        }
        pending_native.disarm();
        let _ = self.program.with_document_mut(id, |document| {
            crate::runtime_host::register_hosted_builtins(document.context_mut());
            document
                .context_mut()
                .set_theme_tokens(Arc::clone(&initial_theme))
        });
        self.driver.window_themes.insert(id, initial_theme);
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
    pub(in crate::scene_host) fn sync_window_visibility(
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
        self.emit(event_loop, WindowEvent::VisibilityChanged { id, hidden });
        if !hidden {
            self.request_redraw_urgent(id);
        }
    }
    pub(in crate::scene_host) fn close_window(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
    ) {
        if !self.window_contexts.contains_key(&id) || !self.closing_windows.insert(id) {
            return;
        }
        let generation = self.input_generations.entry(id).or_insert(1);
        // Endpoint generations are non-repeating identities. Saturating here
        // would keep `u64::MAX` forever and let a reused WindowId accept stale
        // events; match `InputSequencer::advance` and fail closed on exhaustion.
        *generation = next_input_generation(*generation);
        let source = nana_ui_platform::InputSourceId(id.0);
        let now = self.driver.clock.runtime_time(Instant::now());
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
            self.then(event_loop, move |host, event_loop| {
                host.close_window(event_loop, child);
            });
        }
        self.then(event_loop, move |host, event_loop| {
            host.close_window_requests(event_loop, id);
        });
        self.then(event_loop, move |host, event_loop| {
            host.release_window(event_loop, id);
        });
        self.then(event_loop, move |host, event_loop| {
            host.remove_window(event_loop, id);
        });
        self.then(event_loop, |host, event_loop| {
            if host.window_contexts.is_empty() && !host.embedded {
                host.close_launches();
                event_loop.exit();
                host.quit.left();
            }
        });
    }

    /// Closing `id`, after its children: hide it and answer what the program
    /// still waits for from it.
    fn close_window_requests(&mut self, event_loop: &dyn ActiveEventLoop, id: WindowId) {
        if let Some(window) = self.window(id) {
            window.set_visible(false);
        }
        self.browsers.retain(|(window, _), _| *window != id);
        self.close_file_dialog(event_loop, id);
        self.close_color_sampler(event_loop, id);
    }

    /// Closing `id`: let go of everything the host keeps for it.
    #[cfg_attr(
        not(any(target_os = "macos", target_os = "windows")),
        allow(unused_variables)
    )]
    fn release_window(&mut self, event_loop: &dyn ActiveEventLoop, id: WindowId) {
        self.chrome.remove(&id);
        self.native_content.remove(&id);
        #[cfg(target_os = "macos")]
        self.native_layers.remove(&id);
        self.driver.bind_after_present.remove(&id);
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
            painter.remove_target(nana_ui_renderer::RenderTargetId(id.0));
        }
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if let Some((_, live)) = self
            .live_frame_resize
            .take_if(|(session, _)| *session == id)
            && let Some(window) = self.window(id)
        {
            live.end(window.as_ref());
        }
        // A window that goes away takes its move with it. A document that
        // holds the pointer and outlives the moved window is told its gesture
        // ended; a window that goes away itself has none left to tell.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if let Some(held) = self.live_frame_move
            && (held.pointer == id || held.window == id)
        {
            self.live_frame_move = None;
            if held.pointer != id {
                self.dispatch_pointer_cancel(event_loop, held.pointer);
            }
        }
    }

    /// Closing `id`: destroy the window and report it.
    fn remove_window(&mut self, event_loop: &dyn ActiveEventLoop, id: WindowId) {
        // Cleared before `Closed` runs, so a window that callback reopens with the
        // same identity is not treated as closing.
        self.closing_windows.remove(&id);
        if let Some(host) = self.window_contexts.remove(&id) {
            self.driver.window_themes.remove(&id);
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
            self.emit(event_loop, WindowEvent::Closed { id });
        }
    }
    pub(in crate::scene_host) fn focus_window(&self, mut id: WindowId) {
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

    pub(super) fn effective_owned_level(&self, id: WindowId) -> Option<WindowLevel> {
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

    pub(super) fn auxiliary_parent_policy(&self, mut parent: WindowId) -> Option<bool> {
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

    pub(super) fn prepare_auxiliary_levels(&self) {
        for host in self.window_contexts.values() {
            if let (Some(binding), Some(parent)) = (&host.auxiliary, host.settings.parent) {
                binding.set_parent_topmost(self.auxiliary_parent_policy(parent));
            }
        }
    }

    pub(in crate::scene_host) fn sync_auxiliary_window(&self, id: WindowId) {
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

    pub(in crate::scene_host) fn sync_auxiliaries_of(&self, parent: WindowId) {
        for (&id, host) in &self.window_contexts {
            if host.settings.parent == Some(parent) && host.auxiliary.is_some() {
                self.sync_auxiliary_window(id);
            }
        }
    }

    /// `began`: when the frame just presented began, which paces the next.
    pub(in crate::scene_host) fn note_window_presented(&mut self, id: WindowId, began: Instant) {
        self.frame_schedules
            .entry(id)
            .or_default()
            .note_presented(began);
        if let Some(host) = self.window_contexts.get(&id)
            && !host.presented.replace(true)
        {
            self.sync_auxiliary_window(id);
            self.sync_auxiliaries_of(id);
        }
    }

    pub(in crate::scene_host) fn active_modal_child(&self, parent: WindowId) -> Option<WindowId> {
        self.window_contexts.iter().find_map(|(id, host)| {
            (host.settings.modal
                && host.settings.parent == Some(parent)
                && !self.closing_windows.contains(id))
            .then_some(*id)
        })
    }

    /// Bring every underlay of `parent` to its current frame, level and
    /// visibility. Cheap and idempotent; on Windows a subclass on the parent
    /// already follows it within the same message.
    pub(in crate::scene_host) fn sync_underlays_of(&self, parent: WindowId) {
        for host in self.window_contexts.values() {
            if host.settings.parent == Some(parent)
                && let Some(underlay) = host.underlay.as_ref()
            {
                underlay.sync();
            }
        }
    }

    /// Allocate a host-owned identity and open a fully initialized window.
    pub(in crate::scene_host) fn create_service_window(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        settings: WindowDescriptor,
    ) -> Result<nana_ui_renderer::WindowHandle, nana_ui_renderer::WindowError> {
        use nana_ui_renderer::WindowError;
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
        self.emit(event_loop, event);
        self.finish_ready(event_loop, id);
        // `Ready` has been delivered, so creation itself succeeded; a window its
        // own `Ready` handling closed resolves as closed, not as a failed creation.
        if self.shutting_down {
            Err(WindowError::HostStopped)
        } else if self.window(id).is_some() {
            Ok(nana_ui_renderer::__framework::window_service_handle(
                &self.windows,
                id,
            ))
        } else {
            Err(WindowError::WindowClosed)
        }
    }

    /// Show or hide `id` on the application's request (or a light dismiss).
    pub(in crate::scene_host) fn set_window_visible(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        visible: bool,
    ) {
        let focus_on_show = self.settings_of(id).focus_on_show;
        self.set_window_shown(event_loop, id, visible, focus_on_show);
    }

    /// [`Self::set_window_visible`] with whether showing takes focus chosen
    /// by the caller rather than the window's descriptor.
    pub(in crate::scene_host) fn set_window_shown(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        visible: bool,
        focus_on_show: bool,
    ) {
        if visible {
            // The owner may have moved while the popup was hidden.
            self.place_popup(event_loop, id);
        } else {
            self.popup_focus.forget(id);
        }
        self.then(event_loop, move |host, event_loop| {
            host.apply_window_shown(event_loop, id, visible, focus_on_show);
        });
    }

    fn apply_window_shown(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        visible: bool,
        focus_on_show: bool,
    ) {
        if let Some(host) = self.window_contexts.get_mut(&id) {
            host.control_visible = visible;
            if !visible {
                host.presented.set(false);
            }
        } else {
            return;
        }
        self.mutate_window_visibility(id, |window| {
            set_native_visible(window, visible, focus_on_show)
        });
        // Frames were deferred while hidden; a shown window repaints
        // without relying on the program to request it.
        if visible {
            self.request_redraw_urgent(id);
        } else {
            self.hide_pointer_presence(event_loop, id);
            self.then(event_loop, move |host, event_loop| {
                host.reset_forward_passthrough_if_needed(event_loop, id);
            });
        }
        self.then(event_loop, move |host, event_loop| {
            host.sync_window_visibility(event_loop, id);
        });
        if visible {
            self.then(event_loop, move |host, event_loop| {
                let (observed_display, _) = host.sync_window_mode(event_loop, id);
                if !observed_display {
                    host.refresh_surface_display(id);
                }
            });
        }
    }
}

/// What an underlay keeps of its descriptor: its title, tag, surface and
/// visibility. The rest follows from being glued beneath `parent`.
pub(super) fn normalize_underlay(settings: &mut WindowDescriptor, parent: &WindowGeometry) {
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
