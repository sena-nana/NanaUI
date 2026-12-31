//! Live-resize coalescing, continuous swapchain latency, and host-managed frame move/resize loops.

use super::*;
#[cfg(any(target_os = "macos", target_os = "windows"))]
use crate::winit_input::{FrameMoveStep, PRIMARY_MOUSE_BUTTON, frame_move_step, held_mouse_button};

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) fn uses_host_managed_drag(
    settings: &WindowDescriptor,
    button: i16,
    has_underlay: bool,
) -> bool {
    settings.host_managed_drag
        || button != PRIMARY_MOUSE_BUTTON
        || (cfg!(target_os = "macos") && has_underlay)
}

/// `grab`, a point in the content logical coordinates of `window` under
/// `content_zoom`, as an offset from the frame's top-left corner in the
/// screen units the platform places windows in: physical pixels on Windows,
/// points on macOS.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn frame_offset(
    window: &dyn winit::window::Window,
    content_zoom: f32,
    grab: (f32, f32),
) -> (f64, f64) {
    let surface = window.surface_position();
    let zoom = f64::from(content_zoom);
    let scale = window.scale_factor();
    let (surface_x, surface_y, per_unit) = if cfg!(target_os = "macos") {
        (
            f64::from(surface.x) / scale,
            f64::from(surface.y) / scale,
            zoom,
        )
    } else {
        (f64::from(surface.x), f64::from(surface.y), zoom * scale)
    };
    (
        surface_x + f64::from(grab.0) * per_unit,
        surface_y + f64::from(grab.1) * per_unit,
    )
}

/// Gap between full surface commits while a live-resize gesture is moving
/// the frame. One display frame: intermediate steps keep the last drawable
/// (AppKit may scale it) instead of reconfiguring and laying out every pixel.
#[cfg(any(target_os = "macos", test))]
pub(in crate::scene_host) const LIVE_RESIZE_COMMIT_INTERVAL: Duration = Duration::from_millis(16);

/// What one live-resize step should do with the surface and the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(any(target_os = "macos", test))]
pub(in crate::scene_host) enum LiveResizeStep {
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
pub(in crate::scene_host) struct LiveResizeCoalescer {
    presented_at: Option<Instant>,
    deferred: bool,
}

#[cfg(any(target_os = "macos", test))]
impl LiveResizeCoalescer {
    pub(in crate::scene_host) const fn new() -> Self {
        Self {
            presented_at: None,
            deferred: false,
        }
    }

    pub(in crate::scene_host) fn on_step(self, now: Instant) -> (Self, LiveResizeStep) {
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
    pub(in crate::scene_host) fn on_presented(self, now: Instant) -> Self {
        Self {
            presented_at: Some(now),
            deferred: false,
        }
    }

    /// `true` when a skipped size still has to be committed.
    pub(in crate::scene_host) fn finish(self) -> bool {
        self.deferred
    }
}

#[cfg(any(target_os = "macos", test))]
pub(in crate::scene_host) fn live_resize_commit_due(
    presented_at: Option<Instant>,
    now: Instant,
) -> bool {
    presented_at.is_none_or(|at| now.saturating_duration_since(at) >= LIVE_RESIZE_COMMIT_INTERVAL)
}

pub(in crate::scene_host) const fn should_update_live_geometry(minimized: bool) -> bool {
    !minimized
}

impl<Program: RuntimeProgram> WindowManager<Program> {
    /// Refreshes the cached window geometry from the live window state and
    /// reports whether it moved.
    pub(in crate::scene_host) fn sync_geometry(&mut self, id: WindowId) -> bool {
        self.sync_auxiliary_window(id);
        self.sync_auxiliaries_of(id);
        if self
            .window(id)
            .is_some_and(|window| !should_update_live_geometry(window.is_minimized() == Some(true)))
        {
            self.sync_underlays_of(id);
            return false;
        }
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

    pub(super) fn persist_geometry(&self, id: WindowId) {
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
            host.remembered_bounds,
            fullscreen,
            minimized,
        );
    }
    #[cfg(target_os = "macos")]
    pub(in crate::scene_host) fn pin_present_transaction(&mut self, id: WindowId) {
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
    pub(in crate::scene_host) fn unpin_idle_present_transactions(&mut self) {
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
    pub(in crate::scene_host) fn resize_window(&mut self, id: WindowId) {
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
    pub(in crate::scene_host) fn is_live_resize(&self, id: WindowId) -> bool {
        self.size_move_resizing(id)
            || self.custom_frame_resize_active(id)
            || self.native_live_resize_gesture(id)
    }
    pub(super) fn custom_frame_resize_active(&self, id: WindowId) -> bool {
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
    pub(in crate::scene_host) fn native_live_resize_gesture(&self, id: WindowId) -> bool {
        self.window(id)
            .is_some_and(|window| nana_window::native_live_resize_active(window.as_ref()))
    }
    #[cfg(not(target_os = "macos"))]
    pub(in crate::scene_host) fn native_live_resize_gesture(&self, id: WindowId) -> bool {
        let _ = id;
        false
    }
    /// `true` when this native live-resize step should return before layout
    /// and before configuring the swapchain. The last presented drawable is
    /// the previous commit's real window size. AppKit may scale it until the
    /// next commit, which configures the window's real size again.
    pub(in crate::scene_host) fn defer_native_live_resize(&mut self, id: WindowId) -> bool {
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
    pub(in crate::scene_host) fn note_native_live_resize_presented(&mut self, id: WindowId) {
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
    pub(in crate::scene_host) fn commit_finished_live_resizes(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
    ) {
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
            self.emit(event_loop, WindowEvent::Resized { id, geometry });
            self.request_redraw_urgent(id);
        }
    }
    pub(in crate::scene_host) fn size_move_resizing(&self, id: WindowId) -> bool {
        self.window_contexts
            .get(&id)
            .is_some_and(|host| host.size_move.is_resizing())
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
    pub(in crate::scene_host) fn begin_window_move(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
    ) -> Result<(), nana_ui_renderer::WindowError> {
        let Some(window) = self.window(id).cloned() else {
            return Ok(());
        };
        // A fullscreen window has nowhere to move to, whether the host or the
        // platform would drive the gesture.
        if covers_display(window.as_ref()) {
            return Err(nana_ui_renderer::WindowError::OperationFailed(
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
                Err(nana_ui_renderer::WindowError::OperationFailed(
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
    pub(super) fn start_frame_move(&mut self, id: WindowId, button: i16) -> bool {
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
        self.live_frame_move = Some(FrameMove {
            pointer: id,
            window: id,
            button,
            live,
        });
        true
    }

    /// [`WindowCommand::TakeHeldDrag`]: moves `id` with the button held on
    /// `from`.
    pub(in crate::scene_host) fn take_held_drag(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        from: WindowId,
        grab: (f32, f32),
    ) -> Result<(), nana_ui_renderer::WindowError> {
        if !grab.0.is_finite() || !grab.1.is_finite() {
            return Err(nana_ui_renderer::WindowError::InvalidParameter(
                "drag grab point is not finite".into(),
            ));
        }
        let Some(window) = self.window(id).cloned() else {
            return Err(nana_ui_renderer::WindowError::WindowClosed);
        };
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            let held = self
                .window_contexts
                .contains_key(&from)
                .then(|| held_mouse_button(self.input_of(from).buttons()))
                .flatten();
            // A move already running ends first: there is one pointer.
            self.end_live_frame_move(event_loop, id);
            self.end_live_frame_move(event_loop, from);
            // Placed before it is shown, so it never appears anywhere else.
            let offset = frame_offset(window.as_ref(), self.content_zoom_of(id), grab);
            let live = (!covers_display(window.as_ref()))
                .then(|| nana_window::LiveFrameMove::begin_holding(window.as_ref(), offset))
                .flatten();
            // Released already: nothing is left to hand over, so the window
            // takes focus as it shows, as at the end of a followed drag.
            self.set_window_shown(event_loop, id, true, held.is_none());
            self.then(event_loop, move |host, _event_loop| {
                if !host.window_contexts.contains_key(&id) {
                    return;
                }
                host.sync_geometry(id);
                if let Some((button, live)) = held.zip(live) {
                    host.live_frame_move = Some(FrameMove {
                        pointer: from,
                        window: id,
                        button,
                        live,
                    });
                }
                // The moves that follow keep the message queue busy, and
                // `WM_PAINT` waits for an empty one: draw the window's first
                // frame here, or it stays blank until the pointer rests.
                #[cfg(target_os = "windows")]
                host.redraw_if_due(_event_loop, id);
            });
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = (from, window);
            self.set_window_shown(event_loop, id, true, false);
        }
        Ok(())
    }

    /// Drives a running window move, and reports whether it took the event.
    ///
    /// Events are taken before the document sees them, so the gesture that
    /// moves the window does not also hover, press or drag anything in it.
    pub(in crate::scene_host) fn consume_frame_move(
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
        if let Some(FrameMove {
            pointer,
            window: moving,
            button: owner,
            live,
        }) = self.live_frame_move
            // The two differ for a window that took a drag over: the pointer
            // stays with the window that was pressed, while Windows has given
            // the keyboard to the one it showed.
            && (pointer == id || (moving == id && matches!(input, InputPayload::Key(_))))
        {
            match input {
                InputPayload::Pointer(PointerInput { phase, button, .. }) => {
                    match frame_move_step(*phase, *button, owner) {
                        FrameMoveStep::Follow => {
                            if let Some(window) = self.window(moving) {
                                let _ = live.update(window.as_ref());
                            }
                            // Unlike a resize, a move leaves the drawable
                            // alone — the compositor carries the frame that is
                            // already there — so the window follows the
                            // pointer without a repaint. Only the recorded
                            // geometry has to keep up, for the persisted frame
                            // and for screen coordinates.
                            self.sync_geometry(moving);
                            // A drag taken over is the exception: its moves
                            // keep the queue busy, so both windows are drawn
                            // from here, at the frame rate.
                            #[cfg(target_os = "windows")]
                            if moving != pointer {
                                self.redraw_if_due(event_loop, moving);
                                self.redraw_if_due(event_loop, pointer);
                            }
                        }
                        FrameMoveStep::Finish => {
                            self.end_live_frame_move(event_loop, id);
                            // Letting go puts the user on a window that
                            // took the drag over.
                            if moving != pointer {
                                self.focus_window(moving);
                            }
                        }
                        FrameMoveStep::Hold => {}
                    }
                    return true;
                }
                // The pointer is holding the window, so a wheel that reaches
                // the document would zoom or scroll whatever is under it in
                // the middle of repositioning the window.
                InputPayload::Wheel(_) | InputPayload::Pinch(_) => return true,
                // Escape puts the window back, the same way the system move
                // loop answers it.
                InputPayload::Key(key) if key.is_pressed() && key.logical.0 == "Escape" => {
                    if let Some(window) = self.window(moving) {
                        let _ = live.cancel(window.as_ref());
                    }
                    self.sync_geometry(moving);
                    self.end_live_frame_move(event_loop, id);
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    /// Ends the window move that `id` holds the pointer of, or is moved by,
    /// if one is running.
    ///
    /// The gesture kept its own events while the window followed it, so the
    /// document is told it ended — otherwise a press it never saw released
    /// would stay held.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub(in crate::scene_host) fn end_live_frame_move(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
    ) {
        if let Some(ended) = self
            .live_frame_move
            .take_if(|held| held.pointer == id || held.window == id)
        {
            self.dispatch_pointer_cancel(event_loop, ended.pointer);
            self.request_redraw(ended.pointer);
            self.request_redraw(ended.window);
        }
    }

    /// Whether the focus `id` just lost went to the window following its
    /// pointer. Windows activates a window as it is shown, so a window taking
    /// a drag over takes focus with it; the drag goes on.
    pub(in crate::scene_host) fn focus_went_to_follower(&self, id: WindowId) -> bool {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            self.live_frame_move.as_ref().is_some_and(|held| {
                held.pointer == id
                    && held.window != id
                    && self
                        .window(held.window)
                        .is_some_and(|window| window.has_focus())
            })
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = id;
            false
        }
    }

    /// Whether a host-driven window move owns `id`'s pointer right now.
    pub(in crate::scene_host) fn frame_move_active(&self, id: WindowId) -> bool {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            self.live_frame_move
                .as_ref()
                .is_some_and(|held| held.pointer == id)
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = id;
            false
        }
    }

    /// Whether a host-driven frame resize owns `id`'s pointer right now.
    pub(in crate::scene_host) fn frame_resize_active(&self, id: WindowId) -> bool {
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
    pub(in crate::scene_host) fn forward_gesture_active(&self, id: WindowId) -> bool {
        self.frame_move_active(id)
            || self.frame_resize_active(id)
            || self
                .window_contexts
                .get(&id)
                .is_some_and(|host| host.input.buttons() != 0)
    }
    pub(in crate::scene_host) fn consume_frame_resize(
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
                        self.redraw_if_due(event_loop, id);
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
    pub(in crate::scene_host) fn end_live_frame_resize(&mut self, id: WindowId) {
        if let Some((_, live)) = self
            .live_frame_resize
            .take_if(|(session, _)| *session == id)
            && let Some(window) = self.window(id)
        {
            live.end(window.as_ref());
        }
    }
    pub(in crate::scene_host) fn start_frame_resize(
        &mut self,
        id: WindowId,
        edge: WindowResizeEdge,
    ) {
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
    pub(in crate::scene_host) fn frame_resize_edge_at(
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
    pub(super) fn caption_control_at(&mut self, id: WindowId, x: f32, y: f32) -> bool {
        self.program
            .read_document(id, |document| {
                pointer_hits_window_control(document.context(), document.document(), x, y)
            })
            .unwrap_or(false)
    }
}

pub(in crate::scene_host) fn uses_continuous_swapchain_latency(
    demand: nana_ui_renderer::FrameDemand,
    continuous_presentation: bool,
) -> bool {
    matches!(demand, nana_ui_renderer::FrameDemand::Continuous(_)) || continuous_presentation
}
