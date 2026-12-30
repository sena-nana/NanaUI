//! Native window style reconciliation, title-bar chrome merging, native controls placement, and zoom/DPI.

use super::*;

impl<Program: RuntimeProgram> WindowManager<Program> {
    /// Runs a winit call that can rewrite the window's native style, then puts
    /// NanaUI's chrome back on top of whatever winit wrote.
    ///
    /// Only paths that change a `WindowFlags` bit belong here — maximize,
    /// minimize, fullscreen, window level, resizable, cursor hit-testing —
    /// because those are the ones `apply_diff` rewrites the whole style for.
    /// The frame change it sends is a visual change, so this also asks for a
    /// frame.
    pub(in crate::scene_host) fn mutate_native_style<R>(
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
    pub(in crate::scene_host) fn reconcile_native_chrome(&self, id: WindowId) {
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
    pub(in crate::scene_host) fn note_native_chrome_write(&self) {
        self.native_chrome_writes
            .set(self.native_chrome_writes.get().saturating_add(1));
    }

    /// Moves the native window buttons onto the title bar's placeholder.
    ///
    /// The document is searched only after structural changes until a
    /// placeholder exists. The move itself runs every frame: AppKit lays the
    /// titlebar out on its own schedule and puts the buttons back, and the
    /// move returns without touching them once they sit on the box.
    pub(in crate::scene_host) fn sync_native_window_controls(
        &mut self,
        id: WindowId,
        update: &nana_ui_renderer::RuntimeFrameUpdate,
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
    pub(super) fn reapply_native_window_controls(&self, id: WindowId) {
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
    pub(in crate::scene_host) fn scale_factor(&self, id: WindowId) -> f32 {
        self.window(id)
            .map(|window| normalized_scale_factor(window.scale_factor() as f32))
            .unwrap_or(1.0)
            * self.content_zoom_of(id)
    }

    /// Apply [`WindowCommand::SetContentZoom`]: the next frame lays the
    /// document out in the smaller logical viewport and paints it larger.
    /// The window is neither resized nor recreated.
    pub(in crate::scene_host) fn set_content_zoom(&mut self, id: WindowId, zoom: f32) {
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
    pub(in crate::scene_host) fn title_bar_chrome_action(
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
    /// See [`window_chrome_actions`].
    pub(in crate::scene_host) fn take_window_chrome_actions(
        &mut self,
        id: WindowId,
        pointer: Option<WindowChromeAction>,
    ) -> Vec<WindowChromeAction> {
        let program = &mut self.program;
        let chrome = &mut self.chrome;
        program
            .write_document(id, |document| {
                let session = chrome
                    .entry(id)
                    .or_insert_with(|| WindowChromeSession::new(id));
                let document_id = document.document();
                window_chrome_actions(
                    &mut session.state,
                    document.context_mut(),
                    document_id,
                    pointer,
                )
            })
            .unwrap_or_else(|| pointer.into_iter().collect())
    }
    pub(in crate::scene_host) fn merge_title_bar_chrome(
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
    pub(in crate::scene_host) fn prepare_window_chrome(&mut self, id: WindowId, maximized: bool) {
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
    pub(in crate::scene_host) fn sync_title_bar_maximized(
        &mut self,
        id: WindowId,
        maximized: bool,
    ) {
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

pub(in crate::scene_host) fn place_native_controls(host: &WindowContext) {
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
