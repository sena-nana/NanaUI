//! Input region clipping, mouse passthrough hit-testing/forwarding, and pointer capture.

use super::*;
use crate::winit_input::PointerDescriptor;
use nana_diagnostics::{framework::window as diagnostics_window, metric};

impl<Program: RuntimeProgram> WindowManager<Program> {
    pub(in crate::scene_host) fn sync_input_region(&mut self, id: WindowId) {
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

    pub(in crate::scene_host) fn sync_pointer_capture(&mut self, id: WindowId) {
        let captured = self.forward_gesture_active(id);
        if let Some(host) = self.window_contexts.get_mut(&id) {
            let window = Arc::clone(host.surface.window());
            host.interaction
                .set_pointer_captured(window.as_ref(), captured);
        }
    }

    pub(super) fn set_mouse_passthrough_mode(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        mode: MousePassthroughMode,
    ) -> Result<(), nana_ui_renderer::WindowError> {
        if let Some(host) = self.window_contexts.get_mut(&id) {
            host.passthrough_mode = mode;
        }
        if mode != MousePassthroughMode::Forward {
            self.observe_passthrough_pointer(event_loop, id, None);
        }
        self.sync_input_region(id);
        let native_shape = self
            .window_contexts
            .get(&id)
            .is_some_and(|host| host.interaction.owns_input_shape());
        let enabled = match mode {
            MousePassthroughMode::Off => false,
            MousePassthroughMode::Passthrough => true,
            // A native input shape (`ShapeInput` / `wl_region`) has the holes
            // in it; without one the whole window passes through until the
            // host's sampling finds the pointer over content (#49).
            MousePassthroughMode::Forward => !native_shape,
        };
        if native_shape {
            // `wl_surface.set_input_region` takes effect with the next commit.
            self.request_redraw(id);
        }
        self.apply_os_mouse_passthrough(event_loop, id, enabled, true)
    }

    pub(super) fn apply_os_mouse_passthrough(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        enabled: bool,
        emit_always: bool,
    ) -> Result<(), nana_ui_renderer::WindowError> {
        if !emit_always
            && self
                .window_contexts
                .get(&id)
                .is_some_and(|host| host.os_mouse_passthrough == enabled)
        {
            return Ok(());
        }
        let native_shape = self
            .window_contexts
            .get(&id)
            .is_some_and(|host| host.interaction.owns_input_shape());
        let result = if native_shape {
            // The region applied for this mode is the window's input shape;
            // winit's request would replace it with a full or an empty one.
            Ok(())
        } else {
            self.mutate_native_style(id, |window| {
                window
                    .set_cursor_hittest(!enabled)
                    .map_err(window_request_error)
            })
            .unwrap_or(Err(nana_ui_renderer::WindowError::WindowClosed))
        };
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

    pub(super) fn forward_hits_content(&mut self, id: WindowId) -> bool {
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

    pub(super) fn samples_forward_passthrough(&self, id: WindowId, host: &WindowContext) -> bool {
        host.host_forwards_pointer()
            && host.os_mouse_passthrough
            // The sample only asks where the cursor is, not what is on top or
            // whether the window is shown; skip occluded and hidden windows so
            // hidden tool windows neither wake the 8ms timer nor reclaim input.
            && !self.occluded.contains(&id)
            && host.surface.window().is_visible() != Some(false)
    }

    pub(super) fn sample_client_pointer(&self, id: WindowId) -> Option<(f32, f32)> {
        let window = self.window(id)?;
        let geometry = self.content_geometry_of(id);
        nana_window::pointer_in_client_area(
            window.as_ref(),
            f64::from(geometry.scale_factor),
            geometry.logical_size,
        )
    }

    pub(in crate::scene_host) fn passthrough_forward_wakeup(&self) -> Option<Instant> {
        self.window_contexts
            .iter()
            .any(|(id, host)| self.samples_forward_passthrough(*id, host))
            .then(|| Instant::now() + Duration::from_millis(8))
    }

    pub(in crate::scene_host) fn sample_passthrough_forward(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
    ) {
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

    pub(super) fn observe_passthrough_pointer(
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

    pub(super) fn dispatch_forward_move(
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
    pub(super) fn dispatch_forward_leave(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
    ) {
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
    pub(super) fn dispatch_pointer_cancel(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
    ) {
        let origin = self
            .window(id)
            .and_then(|window| window_screen_origin(window.as_ref(), self.content_zoom_of(id)));
        let pointer = self.input_mut(id).cancel_mouse(origin);
        let _ = self.deliver_host_input(event_loop, id, InputPayload::Pointer(pointer));
    }

    pub(in crate::scene_host) fn forward_os_passthrough_ignores_pointer(
        &self,
        id: WindowId,
        event: &WinitWindowEvent,
    ) -> bool {
        let Some(host) = self.window_contexts.get(&id) else {
            return false;
        };
        forward_pointer_action(
            host.host_forwards_pointer(),
            host.os_mouse_passthrough,
            false,
            false,
            event,
        ) == ForwardPointerAction::IgnoreUntilRecovered
    }

    pub(in crate::scene_host) fn forward_pointer_action_for(
        &mut self,
        id: WindowId,
        event: &WinitWindowEvent,
    ) -> ForwardPointerAction {
        let (forwards, os_passthrough) = match self.window_contexts.get(&id) {
            Some(host) => (host.host_forwards_pointer(), host.os_mouse_passthrough),
            None => return ForwardPointerAction::Dispatch,
        };
        let gesture_active = self.forward_gesture_active(id);
        let hits_content = forwards
            && !os_passthrough
            && !gesture_active
            && forward_pointer_event(event)
            && !matches!(event, WinitWindowEvent::PointerLeft { .. })
            && self.forward_hits_content(id);
        forward_pointer_action(
            forwards,
            os_passthrough,
            hits_content,
            gesture_active,
            event,
        )
    }

    pub(in crate::scene_host) fn restore_forward_passthrough(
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
    pub(in crate::scene_host) fn settle_forward_passthrough_after_gesture(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        was_active: bool,
        resample_cursor: bool,
    ) {
        if !was_active || self.forward_gesture_active(id) {
            return;
        }
        let active_forward = self
            .window_contexts
            .get(&id)
            .is_some_and(|host| host.host_forwards_pointer() && !host.os_mouse_passthrough);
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
    pub(in crate::scene_host) fn reset_forward_passthrough_if_needed(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
    ) {
        self.observe_passthrough_pointer(event_loop, id, None);
        if self
            .window_contexts
            .get(&id)
            .is_some_and(|host| host.host_forwards_pointer() && !host.os_mouse_passthrough)
        {
            // The pointer was over content; what it held there ends with it,
            // as when it moves off to transparent space.
            self.restore_forward_passthrough(event_loop, id);
        }
    }
}

pub(in crate::scene_host) fn scale_input_region_snapshot(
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

/// Deduplicates Forward-passthrough pointer observations so stationary cursors
/// do not emit repeated [`WindowEvent::PassthroughPointerObserved`] events.
pub(in crate::scene_host) fn passthrough_pointer_change(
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
