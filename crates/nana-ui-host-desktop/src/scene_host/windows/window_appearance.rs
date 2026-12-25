//! Theme resolution, window material/backdrop synchronization, shadows, cursors, and surface handoffs.

use super::*;
use nana_diagnostics::{framework::window as diagnostics_window, metric};

impl<Program: RuntimeProgram> WindowManager<Program> {
    /// Apply the window's shadow and record what the platform applied on
    /// its presentation. Run once the window is shown, and again when its
    /// request, material or presentation changes.
    pub(in crate::scene_host) fn apply_window_shadow(&mut self, id: WindowId) {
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
            host.presentation.effective().effect == nana_ui_platform::MaterialEffect::Transparent;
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
    pub(in crate::scene_host) fn sync_shadow_body(
        &mut self,
        id: WindowId,
        scene: &nana_ui_scene::UiScene,
    ) {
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

    pub(super) fn resolve_window_theme_from(
        &self,
        id: WindowId,
        parent: Option<WindowId>,
        role: WindowRole,
    ) -> Arc<nana_ui_core::CompiledTheme> {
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

    pub(in crate::scene_host) fn resolve_window_theme_with_settings(
        &self,
        id: WindowId,
        settings: &WindowDescriptor,
    ) -> Arc<nana_ui_core::CompiledTheme> {
        self.resolve_window_theme_from(id, settings.parent, settings.role)
    }

    pub(in crate::scene_host) fn resolve_window_theme(
        &self,
        id: WindowId,
    ) -> Arc<nana_ui_core::CompiledTheme> {
        let (parent, role) = self
            .window_contexts
            .get(&id)
            .map_or((None, WindowRole::Main), |host| {
                (host.settings.parent, host.settings.role)
            });
        self.resolve_window_theme_from(id, parent, role)
    }

    pub(in crate::scene_host) fn sync_appearance(&mut self) {
        let root_theme = self.program.theme();
        self.last_theme = root_theme.appearance();
        self.driver.installed_theme = root_theme;
        // Per-window and auxiliary-inherited themes reach open window documents
        // incrementally; unchanged `Arc`s cost nothing.
        for id in self.known_window_ids() {
            let theme = self.resolve_window_theme(id);
            let changed = self
                .driver
                .window_themes
                .get(&id)
                .is_none_or(|prev| !Arc::ptr_eq(prev, &theme));
            if changed {
                let _ = self.program.with_document_mut(id, |document| {
                    document.context_mut().set_theme_tokens(Arc::clone(&theme))
                });
                self.driver.window_themes.insert(id, theme);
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

    pub(in crate::scene_host) fn sync_window_material(
        &mut self,
        id: WindowId,
    ) -> Result<(), HostedGpuError> {
        let material_override = self
            .window_contexts
            .get(&id)
            .and_then(|host| host.material_override);
        self.apply_window_material(id, material_override, true)
    }

    pub(in crate::scene_host) fn note_surface_handoff_presented(
        &mut self,
        id: WindowId,
        now: Instant,
    ) {
        if let Some(host) = self.window_contexts.get_mut(&id) {
            host.surface_handoff.note_frame_presented(now);
        }
    }

    pub(in crate::scene_host) fn surface_handoff_wakeup(&self) -> Option<Instant> {
        self.window_contexts
            .values()
            .filter_map(|host| host.surface_handoff.commit_deadline())
            .min()
    }

    pub(in crate::scene_host) fn complete_surface_handoffs(&mut self, now: Instant) {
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

    pub(super) fn apply_window_material(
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
        let surface_target =
            nana_ui_renderer::__framework::presentation_resolved_target(&host.presentation);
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
            let surface_alpha = surface_wants_alpha(
                &host.settings,
                window_surface_effect(host.settings.transparent, desired.material),
            );
            self.graphics
                .apply_surface_alpha_mode(&mut host.surface, surface_alpha)?;
            let presentation = crate::presentation::resolve_window_presentation(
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
    pub(in crate::scene_host) fn refresh_material(&mut self) {
        for host in self.window_contexts.values_mut() {
            host.applied_appearance = None;
        }
        self.sync_appearance();
    }

    /// Restore the native cursor after the pointer leaves this window. This
    /// must not probe the document: the last in-window target may have had
    /// `cursor:none`, and that state must not leak outside the window.
    pub(in crate::scene_host) fn reset_window_cursor(&mut self, id: WindowId) {
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return;
        };
        let (icon, visible) = host.input_source.reset_cursor();
        let window = host.surface.window();
        nana_window::cursor::clear_custom_cursor(window.as_ref());
        window.set_cursor_visible(visible);
        window.set_cursor(icon.into());
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::scene_host) struct WindowAppearance {
    pub(in crate::scene_host) theme: nana_ui_core::ThemeAppearance,
    pub(in crate::scene_host) material: nana_window::MaterialEffect,
    pub(in crate::scene_host) opacity: f32,
    /// The host's own window-surface colour, or `None` to follow the theme.
    /// It rides here so a host that changes only this still re-applies.
    pub(in crate::scene_host) background: Option<nana_ui_core::SemanticColor>,
}

pub(super) fn apply_changed_appearance<T>(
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

/// Show or hide a native window. One whose descriptor declines focus on show
/// is ordered front without activation where the platform supports it, both
/// on its first show and when shown again.
pub(in crate::scene_host) fn set_native_visible(
    window: &dyn winit::window::Window,
    visible: bool,
    focus_on_show: bool,
) {
    if visible && !focus_on_show && nana_window::show_without_activation(window) {
        return;
    }
    window.set_visible(visible);
}
