//! What one validated event does to the retained world. The router resolves
//! the source, the pointer identity and the time; these handlers apply the
//! event: pointer and wheel through one shared hit, keys and committed text
//! through one key chain, composition into the focused editor.

use std::time::Duration;

use nana_ui_input::{
    CompositionInput, HostServices, InputDisposition, InputModifiers, KeyInput, PointerInput,
    PointerPhase, PointerType, WheelInput, WheelUnit,
};

use crate::{
    AppContext, DocumentId, FrameworkError, OverlayKey, OverlayPointerDecision,
    OverlayPointerPhase, RovingFocusIntent, ScrollOffset, StableNodeId, TextCaretIntent,
    TextDeleteKind, TextLineDirection, TextShaper,
};

/// Logical pixels one wheel line scrolls. A line wheel delta counts
/// notches; scrolling multiplies it by the system's lines per notch
/// ([`AppContext::wheel_scroll_lines`]), hooks take one extent per notch.
pub(crate) const LINE_SCROLL_EXTENT: f32 = 60.0;
/// Rows PageUp and PageDown move a focused table by.
const TABLE_PAGE_ROWS: usize = 10;

const CONSUMED: InputDisposition = InputDisposition {
    handled: true,
    prevent_default: true,
    claimed: false,
};

/// A key press or release, or committed text, as the key chain reads it.
/// Committed text is a press with an empty `key`, so it reaches every editor
/// the way the key that typed it would, without being mistaken for one.
#[derive(Debug, Clone, Copy)]
pub(super) struct KeyStroke<'a> {
    pub(super) pressed: bool,
    pub(super) key: &'a str,
    pub(super) text: Option<&'a str>,
    pub(super) repeat: bool,
    pub(super) modifiers: InputModifiers,
    /// The canonical key this stroke came from. Text-only strokes have none.
    pub(super) canonical: Option<&'a KeyInput>,
}

impl<'a> KeyStroke<'a> {
    pub(super) fn text(text: &'a str) -> Self {
        Self {
            pressed: true,
            key: "",
            text: Some(text),
            repeat: false,
            modifiers: InputModifiers::default(),
            canonical: None,
        }
    }

    fn is_text(&self) -> bool {
        self.key.is_empty()
    }
}

impl AppContext {
    /// One pointer sample, its id already the source-local one. `landed`
    /// receives where it landed: the capture owner, else the topmost
    /// reachable node. It is resolved once and everything the event does
    /// reads it, so an uncaptured sample costs one hit query and a captured
    /// one none.
    pub(super) fn dispatch_pointer(
        &mut self,
        document: DocumentId,
        pointer: &PointerInput,
        now: Duration,
        mut text_shaper: Option<&mut dyn TextShaper>,
        landed: &mut Option<StableNodeId>,
    ) -> Result<InputDisposition, FrameworkError> {
        // Before anything routes, so the focus this press causes is recorded
        // against the device that caused it.
        self.world
            .note_input_modality(document, crate::InputModality::Pointer);
        let PointerInput {
            phase,
            x,
            y,
            button,
            is_primary,
            activation_click,
            modifiers,
            ..
        } = pointer;
        let pointer_id = &pointer.pointer_id.0;
        let held = (document, *pointer_id);
        self.note_pointer_detail(document, pointer, now);
        // A finger past the slop scrolls; until then the press is ordinary.
        let touch = pointer.pointer_type == PointerType::Touch;
        if touch
            && let Some(disposition) = self.touch_pinch_pointer(document, pointer, now, landed)?
        {
            return Ok(disposition);
        }
        if touch
            && let Some(disposition) = self.touch_scroll_pointer(document, pointer, now, landed)?
        {
            return Ok(disposition);
        }
        match phase {
            PointerPhase::Down if (*is_primary && *button == 0) || *button == 1 => {
                if self
                    .input
                    .pressed_buttons
                    .get(&held)
                    .is_some_and(|pressed| pressed != button)
                {
                    return Ok(InputDisposition::default());
                }
                self.input.pressed_buttons.insert(held, *button);
            }
            PointerPhase::Up if (*is_primary && *button == 0) || *button == 1 => {
                if self
                    .input
                    .pressed_buttons
                    .get(&held)
                    .is_some_and(|pressed| pressed != button)
                {
                    return Ok(InputDisposition::default());
                }
                self.input.pressed_buttons.remove(&held);
            }
            PointerPhase::Cancel => {
                self.input.pressed_buttons.remove(&held);
            }
            _ => {}
        }
        let overlay_phase = match phase {
            PointerPhase::Move => OverlayPointerPhase::Move,
            PointerPhase::Down if *is_primary && *button == 0 => OverlayPointerPhase::PrimaryDown,
            PointerPhase::Up if *is_primary && *button == 0 => OverlayPointerPhase::PrimaryUp,
            PointerPhase::Cancel => OverlayPointerPhase::Cancel,
            PointerPhase::Down | PointerPhase::Up => OverlayPointerPhase::Move,
        };
        let overlay = if matches!(
            phase,
            PointerPhase::Move | PointerPhase::Up | PointerPhase::Cancel
        ) {
            self.world()
                .pointer_capture(document, *pointer_id)
                .map_or_else(
                    || self.route_overlay_pointer(document, *pointer_id, overlay_phase, *x, *y),
                    |target| {
                        Ok(OverlayPointerDecision {
                            target: Some(target),
                            prevent_default: false,
                            dismissed: false,
                        })
                    },
                )?
        } else {
            self.route_overlay_pointer(document, *pointer_id, overlay_phase, *x, *y)?
        };
        // A shown scrollbar lane takes the pointer from the content under it:
        // the row there loses its hover and its tooltip, the lane heats up,
        // and a press there grabs the bar. A captured pointer stays with its
        // capture, a drag included. A finger scrolls the content instead.
        let captured = self
            .world()
            .pointer_capture(document, *pointer_id)
            .is_some();
        let mut chrome_lane: Option<(
            &'static crate::framework::ChromeLaneOps,
            StableNodeId,
            nana_ui_core::ScrollbarAxis,
        )> = None;
        if !(captured || touch || matches!(phase, PointerPhase::Cancel)) {
            let mut i = 0;
            while let Some(lane_ops) = self
                .capabilities
                .handler_at::<&'static crate::framework::ChromeLaneOps>(i)
            {
                i += 1;
                if let Some((view, axis)) = (lane_ops.near_hit)(self, *x, *y, overlay.target) {
                    chrome_lane = Some((lane_ops, view, axis));
                    break;
                }
            }
        }
        let target = chrome_lane.map_or(overlay.target, |(_, view, _)| Some(view));
        *landed = target;
        if touch && *phase == PointerPhase::Down {
            self.note_touch_target(document, *pointer_id, target);
        }
        self.component_lifecycle.now = now;
        self.world.observe_host_time(now);
        self.set_pointer_location(document, *pointer_id, Some((*x, *y)));
        self.set_pointer_hover_at(document, *pointer_id, target, now)?;
        if touch {
            self.drop_waiting_cut_tooltip(target);
        } else {
            let over = (!captured && chrome_lane.is_none()).then_some((*x, *y));
            self.sync_tip_hover(document, *pointer_id, over, now)?;
        }
        if *phase == PointerPhase::Down {
            self.release_pinned_tooltips_outside(target)?;
        }
        if !captured {
            let lane_hit = chrome_lane.map(|(_, view, axis)| (view, axis));
            let mut i = 0;
            while let Some(lane_ops) = self
                .capabilities
                .handler_at::<&'static crate::framework::ChromeLaneOps>(i)
            {
                i += 1;
                (lane_ops.hot_sync)(self, document, *pointer_id, lane_hit)?;
            }
        }
        if let Some(ops) = self
            .capabilities
            .get::<crate::framework::hooks::CodeEditorOps>()
            .copied()
        {
            (ops.update_diagnostic_hover_hit)(self, document, *x, *y, target)?;
        }
        if *phase == PointerPhase::Move {
            self.emit_pointer_moved(target, *x, *y)?;
        }
        let pre_capture_phase = match phase {
            PointerPhase::Down if *is_primary && *button == 0 => Some(0),
            PointerPhase::Move => Some(1),
            PointerPhase::Up if *is_primary && *button == 0 => Some(2),
            PointerPhase::Cancel => Some(3),
            _ => None,
        };
        if !overlay.prevent_default
            && let Some(phase) = pre_capture_phase
        {
            let mut i = 0;
            while let Some(hook) = self
                .capabilities
                .handler_at::<&'static crate::framework::PreCapturePointerHook>(i)
            {
                i += 1;
                if hook.skip_activation_click && *activation_click {
                    continue;
                }
                if (hook.handle)(
                    self,
                    document,
                    target,
                    *pointer_id,
                    phase,
                    *x,
                    *y,
                    modifiers.shift,
                    now,
                )? {
                    return Ok(CONSUMED);
                }
            }
        }

        let mut number_selected_all = false;
        let component_handled = match phase {
            PointerPhase::Move => {
                if self.move_internal_drag(document, *pointer_id, *x, *y, *modifiers, now)? {
                    return Ok(CONSUMED);
                }
                if self.move_view_drag(document, *pointer_id, *x, *y, *modifiers, now)? {
                    return Ok(CONSUMED);
                }
                if self.update_active_drag(document, *pointer_id, true, *x, *y, now)? {
                    return Ok(CONSUMED);
                }
                if let Some(shaper) = reborrow_text_shaper(&mut text_shaper)
                    && self.text_editor_pointer_drag(document, *pointer_id, *x, *y, shaper)?
                {
                    true
                } else if let Some(shaper) = reborrow_text_shaper(&mut text_shaper)
                    && self.document_text_pointer_drag(document, *pointer_id, *x, *y, shaper)?
                {
                    true
                } else if self.update_active_drag(document, *pointer_id, false, *x, *y, now)? {
                    true
                } else {
                    if let Some(target) = target {
                        let mut i = 0;
                        while let Some(surface) =
                            self.capabilities
                                .handler_at::<&'static crate::framework::CustomInputSurfaceOps>(i)
                        {
                            i += 1;
                            if let Some(pointer_move) = surface.pointer_move {
                                let _ = pointer_move(
                                    self,
                                    document,
                                    target,
                                    *pointer_id,
                                    *x,
                                    *y,
                                    *modifiers,
                                )?;
                            }
                        }
                    }
                    let mut hovered = false;
                    let mut i = 0;
                    while let Some(hook) = self
                        .capabilities
                        .handler_at::<crate::framework::HoverMoveHook>(i)
                    {
                        i += 1;
                        hovered |= (hook.0)(self, document, target, *x, *y, now)?;
                    }
                    hovered || target.is_some()
                }
            }
            PointerPhase::Down if *button == 2 => {
                // A secondary press outside a dismissing floating overlay closes
                // it and goes no further, matching the primary press.
                if self.dispatch_outside_press(target)? {
                    *landed = None;
                    return Ok(CONSUMED);
                }
                self.dismiss_detached_menus(target)?;
                if let Some(target) = target
                    && self.press_pointer_hook(
                        *pointer_id,
                        target,
                        *x,
                        *y,
                        modifiers.shift,
                        *button,
                    )?
                {
                    return Ok(CONSUMED);
                }
                if let Some(target) = target {
                    if let Some(prep) = self
                        .behavior(target)
                        .and_then(|b| b.pointer_ops)
                        .and_then(|p| p.prepare_context_menu)
                        && self
                            .world()
                            .accessibility(target)
                            .is_some_and(|a| !a.disabled)
                    {
                        if self.world().focus_policy(target).allows_pointer() {
                            self.focus_node(document, target)?;
                        }
                        prep(self, target, *x, *y)?;
                    } else if self.world().text_input(target).is_some()
                        && self
                            .world()
                            .accessibility(target)
                            .is_some_and(|a| !a.disabled)
                    {
                        let unfocused = self.world().focused(document) != Some(target);
                        if self.world().focus_policy(target).allows_pointer() {
                            self.focus_node(document, target)?;
                        }
                        if unfocused
                            && let Some(select_entry) = self
                                .behavior(target)
                                .and_then(|b| b.pointer_ops)
                                .and_then(|p| p.select_on_focus_entry)
                            && select_entry(self, document, target, Some((*x, *y)))?
                        {
                            self.text_edit.text_pointer_drag = None;
                            self.text_edit.text_pointer_click = None;
                        } else if self
                            .world()
                            .text_input(target)
                            .is_some_and(|s| s.selection.range().is_empty())
                            && let Some(shaper) = reborrow_text_shaper(&mut text_shaper)
                        {
                            self.text_edit.unfocused_press = unfocused.then_some(target);
                            let pressed = self.text_editor_pointer_press(
                                document,
                                target,
                                *pointer_id,
                                *x,
                                *y,
                                false,
                                false,
                                now,
                                shaper,
                            );
                            self.text_edit.unfocused_press = None;
                            pressed?;
                            self.text_editor_pointer_release(*pointer_id);
                        }
                    }
                }
                self.secondary_press_at(document, *x, *y)?.is_some()
            }
            PointerPhase::Up if *button == 2 => {
                self.release_pointer_hook(document, *pointer_id, *x, *y, modifiers.shift, 2)?
            }
            PointerPhase::Down if (*is_primary && *button == 0) || *button == 1 => {
                if self.dispatch_outside_press(target)? {
                    // Consume the press that dismissed the floating overlay.
                    // Activation needs a press recorded here to match
                    // on release, so skipping it also stops this click
                    // from reaching the control underneath.
                    *landed = None;
                    return Ok(CONSUMED);
                }
                self.dismiss_detached_menus(target)?;
                // Scrollbars overlay content, so they claim the press
                // before the node underneath sees it.
                if *button == 0
                    && !activation_click
                    && let Some(target) = target
                    && let Some(corner_press) = self
                        .behavior(target)
                        .and_then(|b| b.pointer_ops)
                        .and_then(|p| p.corner_press)
                    && corner_press(self, *pointer_id, target, *x, *y)?
                {
                    return Ok(CONSUMED);
                }
                if *button == 0
                    && let Some((lane_ops, view, axis)) = chrome_lane
                    && (lane_ops.begin_drag)(self, *pointer_id, view, axis, *x, *y)?
                {
                    return Ok(CONSUMED);
                }
                // A press a blocking overlay swallowed reaches nothing
                // underneath, not even a handle within slop of it.
                let reachable = !(overlay.prevent_default && target.is_none());
                let near_handle = reachable
                    .then(|| self.reachable_handle_near(document, *x, *y, target))
                    .flatten();
                let mut drag_source: Option<(
                    &'static crate::framework::PressDragSourceOps,
                    StableNodeId,
                )> = None;
                let mut i = 0;
                while let Some(ops) = self
                    .capabilities
                    .handler_at::<&'static crate::framework::PressDragSourceOps>(i)
                {
                    i += 1;
                    if let Some(source) =
                        (ops.near_source)(self, document, *x, *y, target, reachable)
                    {
                        drag_source = Some((ops, source));
                        break;
                    }
                }
                let hit = near_handle.or(target);
                // A press that may become a drag across a numeric field
                // settles the focus and the caret on its release.
                if *button == 0
                    && !activation_click
                    && let Some(target) = hit
                    && self
                        .behavior(target)
                        .and_then(|b| b.pointer_ops)
                        .is_some_and(|p| p.presses_before_focus)
                    && self.press_pointer_hook(
                        *pointer_id,
                        target,
                        *x,
                        *y,
                        modifiers.shift,
                        *button,
                    )?
                {
                    return Ok(CONSUMED);
                }
                let focus_target = hit.and_then(|id| nearest_focusable(self, id));
                let unfocused =
                    focus_target.filter(|id| self.world().focused(document) != Some(*id));
                // A toast above an open modal takes the press; focus stays in
                // the modal, as Tab does.
                if self.drag_source_at(document, hit, *x, *y).is_none()
                    && !hit.is_some_and(|id| {
                        self.preserves_hover_card_editor_focus(id)
                            || self.press_keeps_modal_focus(document, id)
                            || self
                                .capabilities
                                .get::<crate::framework::hooks::MenuBarOps>()
                                .is_some_and(|ops| (ops.is_menu_bar_node)(self, id))
                    })
                {
                    if let Some(focus) = focus_target {
                        // The press already sits on its target. Revealing it
                        // would scroll the content out from under the release.
                        self.focus_node_in_place(document, focus)?;
                    } else {
                        self.clear_focus(document)?;
                    }
                }
                if *button == 0 && !activation_click {
                    if let Some(focus) = focus_target
                        && unfocused == Some(focus)
                        && !modifiers.shift
                        && !modifiers.alt
                        && let Some(select_entry) = self
                            .behavior(focus)
                            .and_then(|b| b.pointer_ops)
                            .and_then(|p| p.select_on_focus_entry)
                        && select_entry(self, document, focus, Some((*x, *y)))?
                    {
                        self.text_edit.text_pointer_drag = None;
                        self.text_edit.text_pointer_click = None;
                        number_selected_all = true;
                        self.clear_document_text_selection(document);
                    } else if let Some(shaper) = reborrow_text_shaper(&mut text_shaper) {
                        let editor = if let Some(focus) = focus_target {
                            self.text_edit.unfocused_press = unfocused;
                            let pressed = self.text_editor_pointer_press(
                                document,
                                focus,
                                *pointer_id,
                                *x,
                                *y,
                                modifiers.shift,
                                modifiers.alt,
                                now,
                                shaper,
                            );
                            self.text_edit.unfocused_press = None;
                            pressed?
                        } else {
                            false
                        };
                        if editor {
                            self.clear_document_text_selection(document);
                        } else {
                            self.document_text_pointer_press(
                                document,
                                *pointer_id,
                                *x,
                                *y,
                                shaper,
                            )?;
                        }
                    }
                }
                if let Some(target) = hit {
                    if !activation_click
                        && self.press_pointer_hook(
                            *pointer_id,
                            target,
                            *x,
                            *y,
                            modifiers.shift,
                            *button,
                        )?
                    {
                        return Ok(CONSUMED);
                    }
                    let press = crate::framework::Press {
                        document,
                        target,
                        pointer_id: *pointer_id,
                        button: *button,
                        x: *x,
                        y: *y,
                        activation_click: *activation_click,
                    };
                    let pointer_ops = self.behavior(target).and_then(|b| b.pointer_ops);
                    let early = match pointer_ops.and_then(|ops| ops.press_early) {
                        Some(press_early) => press_early(self, &press)?,
                        None => crate::framework::PressOutcome::Pass,
                    };
                    if early == crate::framework::PressOutcome::Consumed {
                        return Ok(CONSUMED);
                    }
                    if early == crate::framework::PressOutcome::Claimed
                        || (*button == 0 && self.press_within_ancestors(&press)?)
                    {
                        // The press is already taken.
                    } else if *button == 0
                        && let Some(handles) = self
                            .capabilities
                            .handlers::<&'static crate::framework::ResizeHandleOps>()
                            .iter()
                            .copied()
                            .find(|ops| (ops.is_handle)(self, target))
                    {
                        (handles.begin)(self, document, *pointer_id, target, *x, *y, now)?;
                    } else if *button == 0 {
                        if let Some((drag_ops, source)) = drag_source {
                            (drag_ops.begin_drag)(self, document, *pointer_id, source, *x, *y)?;
                        } else {
                            self.press_pointer(document, *pointer_id, target)?;
                            let mut i = 0;
                            while let Some(listener) =
                                self.capabilities
                                    .handler_at::<crate::framework::PressListenerHook>(i)
                            {
                                i += 1;
                                (listener.0)(self, target, *modifiers)?;
                            }
                            if let Some(hook) = pointer_ops.and_then(|ops| ops.press) {
                                hook(self, &press)?;
                            }
                        }
                    }
                    true
                } else {
                    false
                }
            }
            PointerPhase::Up if (*is_primary && *button == 0) || *button == 1 => {
                if self.end_internal_drag(
                    document,
                    *pointer_id,
                    *x,
                    *y,
                    *modifiers,
                    false,
                    nana_ui_core::DragCancelReason::NoTarget,
                )? {
                    return Ok(CONSUMED);
                }
                if self.end_view_drag(document, *pointer_id, *x, *y, *modifiers, false)? {
                    return Ok(CONSUMED);
                }
                if self.end_active_drag(document, *pointer_id, true, *x, *y, now, false)? {
                    return Ok(CONSUMED);
                }
                if self.release_pointer_hook(
                    document,
                    *pointer_id,
                    *x,
                    *y,
                    modifiers.shift,
                    *button,
                )? {
                    return Ok(CONSUMED);
                }
                // 拖拽移动选中的落点执行先于通用释放清理：active 态
                // 落文本、pending 态回落为点击。
                let mut drop_handled = false;
                if let Some(shaper) = reborrow_text_shaper(&mut text_shaper) {
                    drop_handled =
                        self.text_editor_selection_drop(document, *pointer_id, *x, *y, shaper)?;
                }
                self.text_editor_pointer_release(*pointer_id);
                self.document_text_pointer_release(*pointer_id);
                if drop_handled {
                    self.release_pointer(document, *pointer_id);
                    return Ok(CONSUMED);
                }
                if self.end_active_drag(document, *pointer_id, false, *x, *y, now, false)? {
                    self.release_pointer(document, *pointer_id);
                    return Ok(CONSUMED);
                }
                let pressed = self.release_pointer(document, *pointer_id);
                if let Some(pressed) = pressed {
                    if Some(pressed) == target && !*activation_click {
                        self.activate_node_at(pressed, *x, *y)?;
                    }
                    true
                } else {
                    false
                }
            }
            PointerPhase::Cancel => {
                let internal_drag = self.end_internal_drag(
                    document,
                    *pointer_id,
                    *x,
                    *y,
                    *modifiers,
                    true,
                    nana_ui_core::DragCancelReason::PointerCancelled,
                )?;
                let pre_gesture_drag =
                    self.end_active_drag(document, *pointer_id, true, *x, *y, now, true)?;
                self.text_editor_pointer_release(*pointer_id);
                self.document_text_pointer_release(*pointer_id);
                let drag = self.end_active_drag(document, *pointer_id, false, *x, *y, now, true)?;
                let view_drag =
                    self.end_view_drag(document, *pointer_id, *x, *y, *modifiers, true)?;
                let pressed = self.release_pointer(document, *pointer_id).is_some();
                // Before the hover clears, so the hooked node hears it leave.
                let hooked = self.cancel_pointer_hook(document, *pointer_id)?;
                self.set_pointer_hover_at(document, *pointer_id, None, now)?;
                let mut hover_cleared = false;
                let mut i = 0;
                while let Some(hook) = self
                    .capabilities
                    .handler_at::<crate::framework::HoverClearHook>(i)
                {
                    i += 1;
                    hover_cleared |= (hook.0)(self, document)?;
                }
                internal_drag
                    || pre_gesture_drag
                    || drag
                    || hover_cleared
                    || pressed
                    || hooked
                    || view_drag
            }
            _ => false,
        };
        // Reached only by a press no control took for itself.
        if *phase == PointerPhase::Down
            && *is_primary
            && *button == 0
            && !activation_click
            && !number_selected_all
        {
            self.arm_internal_drag(document, *pointer_id, pointer.pointer_type, *x, *y);
            self.arm_view_drag(document, *pointer_id, pointer.pointer_type, *x, *y);
            self.emit_pointer_pressed(document, *pointer_id, *x, *y)?;
        }
        let handled = overlay.prevent_default || component_handled;
        Ok(InputDisposition {
            handled,
            prevent_default: handled,
            claimed: false,
        })
    }

    /// One wheel delta. `landed` receives the node under the pointer.
    pub(super) fn dispatch_wheel(
        &mut self,
        document: DocumentId,
        wheel: &WheelInput,
        landed: &mut Option<StableNodeId>,
    ) -> Result<InputDisposition, FrameworkError> {
        let WheelInput {
            x,
            y,
            delta_x,
            delta_y,
            ..
        } = wheel;
        let line_delta = &(wheel.unit == WheelUnit::Lines);
        // Deltas arrive oriented: a host whose platform leaves Shift+wheel
        // vertical turns it horizontal before it routes.
        let (dx, dy) = (*delta_x, *delta_y);
        let scale = if *line_delta { LINE_SCROLL_EXTENT } else { 1.0 };
        // Only scrolling follows the system's lines per notch: a zoom or a
        // value step on the wheel moves the same per notch whatever the
        // user set there.
        let [lines_x, lines_y] = if *line_delta {
            self.wheel_scroll_lines()
        } else {
            [1.0, 1.0]
        };
        let delta = ScrollOffset {
            x: -dx * scale * lines_x,
            y: -dy * scale * lines_y,
        };
        let overlay = self.route_overlay_pointer(
            document,
            wheel.pointer_id.0,
            OverlayPointerPhase::Wheel,
            *x,
            *y,
        )?;
        *landed = overlay.target;
        // A menu keeps the wheel from the page behind it; one that goes with
        // a scroll closes instead of holding it still.
        self.dismiss_menus_on_scroll(document, overlay.target)?;
        if let Some(target) = overlay.target
            && let Some(hooks) = self.pointer_hooks(target)
            && let Some(pointer) = self.node_pointer(
                target,
                wheel.pointer_id.0,
                *x,
                *y,
                wheel.modifiers.shift,
                -1,
            )
            && hooks.wheel(
                self,
                target,
                crate::NodeWheel {
                    pointer_id: wheel.pointer_id.0,
                    x: pointer.x,
                    y: pointer.y,
                    delta_x: dx * scale,
                    delta_y: dy * scale,
                    lines: *line_delta,
                    ctrl: wheel.modifiers.control || wheel.modifiers.meta,
                    modifiers: wheel.modifiers,
                },
            )?
        {
            return Ok(CONSUMED);
        }
        if let Some(target) = overlay.target
            && let Some(wheel) = self
                .behavior(target)
                .and_then(|b| b.pointer_ops)
                .and_then(|p| p.wheel_pre_overlay)
            && wheel(self, target, *x, *y, dy)?
        {
            return Ok(CONSUMED);
        }
        // 上时滚轮滚动浮层自身（按行，方向跟随滚轮），不再落到
        // 编辑器或文档滚动。
        let overlay_rows = if *delta_y > 0.0 {
            1isize
        } else if *delta_y < 0.0 {
            -1
        } else {
            0
        };
        if overlay_rows != 0
            && self
                .capabilities
                .get::<crate::framework::hooks::CodeEditorOps>()
                .copied()
                .is_some_and(|ops| {
                    (ops.scroll_text_overlay_at)(self, document, *x, *y, overlay_rows)
                        .unwrap_or(false)
                })
        {
            return Ok(CONSUMED);
        }
        let own_wheel = overlay
            .target
            .filter(|_| !overlay.prevent_default)
            .and_then(|target| {
                let ops = self.behavior(target)?.pointer_ops?;
                Some((target, ops.wheel_post_overlay?))
            });
        if let Some((target, turn)) = own_wheel
            && turn(self, document, target, *x, *y, dy, *line_delta)?
        {
            return Ok(CONSUMED);
        }
        if self.emit_wheel_turned(overlay.target, wheel)? {
            return Ok(CONSUMED);
        }
        let scrolled = if overlay.prevent_default {
            overlay
                .target
                .map(|target| {
                    self.wheel_scroll_from(document, Some(target), delta, *line_delta, true)
                })
                .transpose()?
                .flatten()
                .is_some()
        } else if own_wheel.is_some() {
            false
        } else {
            let (wheel_hit, isolated_menu) =
                self.triggered_menu_wheel_context(overlay.target, *x, *y);
            self.wheel_scroll_from(document, wheel_hit, delta, *line_delta, false)?
                .is_some()
                || isolated_menu
        };
        let handled = overlay.prevent_default || scrolled;
        Ok(InputDisposition {
            handled,
            prevent_default: handled,
            claimed: false,
        })
    }
    /// One key transition or committed text through the key chain: blocking
    /// overlays, the application's key policy, a focused terminal, the
    /// focused editor, focus traversal, then the focused control. Clipboard
    /// shortcuts run at their place in that chain, after anything above them
    /// had its chance at the key.
    pub(super) fn dispatch_keystroke(
        &mut self,
        document: DocumentId,
        stroke: KeyStroke<'_>,
        services: &mut dyn HostServices,
        mut text_shaper: Option<&mut dyn TextShaper>,
    ) -> Result<InputDisposition, FrameworkError> {
        self.world
            .note_input_modality(document, crate::InputModality::Keyboard);
        let KeyStroke {
            pressed,
            key,
            text,
            repeat,
            modifiers,
            canonical,
            ..
        } = stroke;
        // Composition owns key transitions, including Enter and Escape,
        // before application shortcuts and overlay dismissal see them.
        if !stroke.is_text() && self.editor_composing(document) {
            return Ok(CONSUMED);
        }
        // A drag holding the pointer takes the first Escape press: the
        // gesture is the innermost thing the key can cancel.
        if pressed
            && key == "Escape"
            && !repeat
            && !modifiers.alt
            && !modifiers.control
            && !modifiers.meta
            && (self.cancel_internal_drag_on_escape(document)?
                || self.cancel_focused_text_selection_drag(document)
                || self.cancel_drags_on_escape(document)?
                || self.dispatch_pre_barrier_escape(document)?)
        {
            return Ok(CONSUMED);
        }
        let keyboard_barrier = self.has_blocking_runtime_overlay(document);
        // An open menu bar, or one the keyboard holds, takes its keys first.
        if !keyboard_barrier && !stroke.is_text() {
            let mut i = 0;
            while let Some(ops) = self
                .capabilities
                .handler_at::<&'static crate::framework::PreBarrierKeyOps>(i)
            {
                i += 1;
                if (ops.route_key)(self, document, key, pressed, repeat, modifiers)? {
                    return Ok(CONSUMED);
                }
            }
        }
        if pressed && !modifiers.alt && !modifiers.control && !modifiers.meta {
            let overlay_key = match key {
                "Escape" if !repeat => Some(OverlayKey::Escape),
                "Tab" => Some(OverlayKey::Tab {
                    reverse: modifiers.shift,
                }),
                _ => None,
            };
            if matches!(overlay_key, Some(OverlayKey::Escape))
                && !modifiers.shift
                && self.dismiss_focused_field_options(document)?
            {
                return Ok(CONSUMED);
            }
            if let Some(key) = overlay_key
                && self.route_overlay_key(document, key)?
            {
                return Ok(CONSUMED);
            }
            if matches!(overlay_key, Some(OverlayKey::Escape)) {
                let mut i = 0;
                while let Some(hook) = self
                    .capabilities
                    .handler_at::<crate::framework::OverlayEscapeHook>(i)
                {
                    i += 1;
                    if (hook.0)(self)? {
                        return Ok(CONSUMED);
                    }
                }
            }
            // overlay 未消费的 Esc：先取消拖拽移动选中，再结束 snippet 会
            // 话，签名帮助在场时消费但不关补全（两段式：宿主随后撤签名），
            // 再关闭补全弹层，最后塌缩多光标到主光标。都只在聚焦多行
            // 编辑器且状态存在时消费事件，否则穿透给宿主（首次按下才生
            // 效，repeat 不消费）。
            if matches!(overlay_key, Some(OverlayKey::Escape))
                && !repeat
                && let Some(ops) = self
                    .capabilities
                    .get::<crate::framework::hooks::CodeEditorOps>()
                    .copied()
                && ((ops.cancel_focused_selection_drag)(self, document)
                    || (ops.cancel_focused_snippet)(self, document)?
                    || (ops.focused_signature_showing)(self, document)
                    || (ops.dismiss_focused_completion)(self, document)?
                    || (ops.collapse_focused_selections)(self, document)?)
            {
                return Ok(CONSUMED);
            }
            // Open menus (context menu, action menu, anchored menu) claim
            // arrows and confirmation before a text field or focused control.
            let mut i = 0;
            while let Some(nav) = self
                .capabilities
                .handler_at::<crate::framework::OpenMenuKeyHook>(i)
            {
                i += 1;
                if (nav.0)(self, document, key, repeat)? {
                    return Ok(CONSUMED);
                }
            }
        }
        let focus_covered = self.focus_covered_by_overlay(document);
        // The application's key policy sees keys, not text.
        if !stroke.is_text()
            && !focus_covered
            && self.dispatch_focused_key(
                document,
                canonical.expect("a key transition keeps its canonical key"),
            )
        {
            return Ok(CONSUMED);
        }
        // Focused interactive custom surfaces receive key presses, key releases,
        // and committed text through NanaUI's canonical key chain.
        if !focus_covered {
            let mut i = 0;
            while let Some(surface) =
                self.capabilities
                    .handler_at::<&'static crate::framework::CustomInputSurfaceOps>(i)
            {
                i += 1;
                if let Some(text) = text
                    && let Some(handle_text) = surface.pre_press_text
                    && handle_text(self, document, text)?
                {
                    return Ok(CONSUMED);
                }
                if let Some(canonical) = canonical
                    && let Some(handle_key) = surface.pre_press_canonical_key
                    && let Some(disposition) = handle_key(self, document, canonical)?
                {
                    return Ok(disposition);
                }
            }
        }
        // Past the application's policy, only presses act.
        if !pressed {
            return Ok(InputDisposition {
                handled: false,
                prevent_default: keyboard_barrier,
                claimed: false,
            });
        }
        if !focus_covered {
            let mut i = 0;
            while let Some(surface) =
                self.capabilities
                    .handler_at::<&'static crate::framework::CustomInputSurfaceOps>(i)
            {
                i += 1;
                if let Some(press_key) = surface.press_keystroke
                    && let Some(disposition) =
                        press_key(self, document, key, text, modifiers, services)?
                {
                    return Ok(disposition);
                }
            }
        }
        // An active inline edit (e.g. tree rename) ends with Enter or Escape
        // before the input sees either.
        if matches!(key, "Enter" | "Escape")
            && !modifiers.alt
            && !modifiers.control
            && !modifiers.meta
        {
            let mut i = 0;
            while let Some(hook) = self
                .capabilities
                .handler_at::<crate::framework::InlineEditKeyHook>(i)
            {
                i += 1;
                if (hook.0)(self, document, key == "Enter")? {
                    return Ok(CONSUMED);
                }
            }
        }
        // Focused plain text editors own their editing keys (caret moves,
        // selection, deletion, indent, pairing) before any generic routing.
        if self.text_editor_key(
            document,
            key,
            text,
            modifiers,
            reborrow_text_shaper(&mut text_shaper),
        )? {
            return Ok(CONSUMED);
        }
        if key == "Tab"
            && !modifiers.alt
            && !modifiers.control
            && !modifiers.meta
            && self.navigate_sequential_focus(document, modifiers.shift)?
        {
            return Ok(CONSUMED);
        }
        if !modifiers.alt && !modifiers.control && !modifiers.meta && !modifiers.shift {
            let segmented_navigation = match key {
                "ArrowLeft" => Some(RovingFocusIntent::Previous),
                "ArrowRight" => Some(RovingFocusIntent::Next),
                "Home" => Some(RovingFocusIntent::First),
                "End" => Some(RovingFocusIntent::Last),
                _ => None,
            };
            if let Some(intent) = segmented_navigation {
                let mut i = 0;
                while let Some(nav) = self
                    .capabilities
                    .handler_at::<crate::framework::RovingNavHook>(i)
                {
                    i += 1;
                    if (nav.0)(self, document, intent)? {
                        return Ok(CONSUMED);
                    }
                }
            }
            if matches!(key, " " | "Space" | "Enter")
                && let Some(target) = self.world().focused(document)
                && self
                    .behavior(target)
                    .and_then(|b| b.pointer_ops)
                    .is_some_and(|p| p.is_segmented_option)
            {
                if !repeat {
                    self.activate_node(target)?;
                }
                return Ok(CONSUMED);
            }
        }
        let handled = if !modifiers.alt
            && (modifiers.control || modifiers.meta)
            && key.eq_ignore_ascii_case("z")
        {
            // Undo/redo is the one editing shortcut that carries Shift, so
            // it is matched before the clipboard arm excludes it.
            if modifiers.shift {
                self.redo_focused_text(document)?
            } else {
                self.undo_focused_text(document)?
            }
        } else if !modifiers.alt && !modifiers.shift {
            let primary = modifiers.control || modifiers.meta;
            if primary && self.dispatch_clipboard_shortcut(document, key, services)? {
                return Ok(CONSUMED);
            }
            if self.focused_control_key(document, key, primary)? {
                return Ok(CONSUMED);
            }
            if matches!(
                (key, primary),
                ("ArrowUp", false)
                    | ("ArrowDown", false)
                    | ("ArrowLeft", false)
                    | ("ArrowRight", false)
                    | ("Home", false | true)
                    | ("End", false | true)
                    | ("PageUp", false)
                    | ("PageDown", false)
            ) {
                let mut nav_handled = false;
                let mut i = 0;
                while let Some(ops) = self
                    .capabilities
                    .handler_at::<&'static crate::framework::CollectionNavOps>(i)
                {
                    i += 1;
                    if let Some(nav) = ops.navigate
                        && nav(self, document, key, primary, TABLE_PAGE_ROWS)?
                    {
                        nav_handled = true;
                        break;
                    }
                }
                if nav_handled {
                    true
                } else {
                    let mods = if primary {
                        nana_ui_core::SelectionModifiers::TOGGLE
                    } else {
                        nana_ui_core::SelectionModifiers::NONE
                    };
                    self.dispatch_selection_key(document, key, mods, false)?
                }
            } else if primary {
                self.dispatch_selection_key(
                    document,
                    key,
                    nana_ui_core::SelectionModifiers::TOGGLE,
                    true,
                )?
            } else {
                match key {
                    "Backspace" => self.delete_focused_text_backward(document)?,
                    _ => match text {
                        Some(text) => self.replace_focused_text(document, text)?,
                        None => false,
                    },
                }
            }
        } else if modifiers.shift && !modifiers.alt && !modifiers.control && !modifiers.meta {
            self.dispatch_selection_key(
                document,
                key,
                nana_ui_core::SelectionModifiers::EXTEND,
                true,
            )?
        } else if modifiers.shift && !modifiers.alt && (modifiers.control || modifiers.meta) {
            self.dispatch_selection_key(
                document,
                key,
                nana_ui_core::SelectionModifiers {
                    toggle: true,
                    extend: true,
                },
                true,
            )?
        } else if modifiers.alt && !modifiers.shift && !modifiers.control && !modifiers.meta {
            let mut moved = false;
            let mut i = 0;
            while let Some(hook) = self
                .capabilities
                .handler_at::<crate::framework::ModifierReorderKeyHook>(i)
            {
                i += 1;
                if (hook.0)(self, document, key)? {
                    moved = true;
                    break;
                }
            }
            moved
        } else {
            false
        };
        // Last, once the focused control has passed on the key: the arrows
        // of the roving group the focused item is in, then the keyboard's
        // context-menu request. A group's own axis wins over a popup
        // trigger's arrows, as in a vertical menu whose item opens a submenu.
        let handled = handled
            || (!modifiers.alt
                && !modifiers.control
                && !modifiers.meta
                && !modifiers.shift
                && self.roving_focus_key(document, key)?)
            || self.keyboard_menu_key(document, key, repeat, modifiers)?
            || (!modifiers.alt
                && !modifiers.control
                && !modifiers.meta
                && !modifiers.shift
                && self.keyboard_directional_focus_key(document, key)?);
        Ok(InputDisposition {
            handled,
            prevent_default: handled || keyboard_barrier,
            claimed: false,
        })
    }

    /// Keys a focused range, pad, graph, split, number field, palette,
    /// select, dropdown, tree, timeline or activatable control acts on. `primary` is
    /// Ctrl or Cmd held; none of these take it.
    fn focused_control_key(
        &mut self,
        document: DocumentId,
        key: &str,
        primary: bool,
    ) -> Result<bool, FrameworkError> {
        if primary {
            return Ok(false);
        }
        if key == "F2" {
            let mut i = 0;
            while let Some(ops) = self
                .capabilities
                .handler_at::<&'static crate::framework::HierarchyKeyOps>(i)
            {
                i += 1;
                if let Some(f2) = ops.f2_action
                    && f2(self, document, key, nana_ui_core::SelectionModifiers::NONE)?
                {
                    return Ok(true);
                }
            }
        }
        // The focused control's own keys, then those of what it sits in: a
        // slider's arrows, a viewer's, a canvas's.
        if self.focus_chain_key(document, key)? {
            return Ok(true);
        }
        let split_direction = match key {
            "ArrowLeft" | "ArrowUp" => Some(-1.0),
            "ArrowRight" | "ArrowDown" => Some(1.0),
            _ => None,
        };
        if let Some(direction) = split_direction {
            let adjusters: Vec<_> = self
                .capabilities
                .handlers::<&'static crate::framework::ResizeHandleOps>()
                .iter()
                .filter_map(|ops| ops.adjust_focused)
                .collect();
            for adjust in adjusters {
                if adjust(self, document, direction)? {
                    return Ok(true);
                }
            }
        }
        // A numeric field's step and commit keys are routed with its other
        // editing keys in `text_editor_key`; Escape is not an editing key and
        // reverts the draft here.
        if key == "Escape" {
            let mut cancelled = false;
            let mut i = 0;
            while let Some(cancel) = self
                .capabilities
                .handler_at::<crate::framework::EditCancellerHook>(i)
            {
                i += 1;
                if (cancel.0)(self, document)? {
                    cancelled = true;
                    break;
                }
            }
            let mut ended = false;
            let mut i = 0;
            while let Some(end) = self
                .capabilities
                .handler_at::<crate::framework::EditEnderHook>(i)
            {
                i += 1;
                ended |= (end.0)(self, document)?;
            }
            if cancelled || ended {
                return Ok(true);
            }
        }
        let select_delta = match key {
            "ArrowUp" => Some(-1),
            "ArrowDown" => Some(1),
            _ => None,
        };
        if let Some(delta) = select_delta {
            let mut i = 0;
            while let Some(hook) = self
                .capabilities
                .handler_at::<&'static crate::framework::ChoiceKeyHooks>(i)
            {
                i += 1;
                if (hook.adjust)(self, document, delta)? {
                    return Ok(true);
                }
            }
        }
        let is_enter = key == "Enter";
        let is_space = matches!(key, " " | "Space");
        if is_enter || is_space {
            let mut i = 0;
            while let Some(hook) = self
                .capabilities
                .handler_at::<&'static crate::framework::ChoiceKeyHooks>(i)
            {
                i += 1;
                if (is_enter || hook.commit_on_space) && (hook.commit)(self, document)? {
                    return Ok(true);
                }
            }
        }
        let tree_nav = match key {
            "ArrowUp" => Some(crate::TreeNavigation::Previous),
            "ArrowDown" => Some(crate::TreeNavigation::Next),
            "Home" => Some(crate::TreeNavigation::First),
            "End" => Some(crate::TreeNavigation::Last),
            "ArrowLeft" => Some(crate::TreeNavigation::Parent),
            "ArrowRight" => Some(crate::TreeNavigation::Child),
            "Enter" => Some(crate::TreeNavigation::Activate),
            " " | "Space" => Some(crate::TreeNavigation::Toggle),
            _ => None,
        };
        if let Some(navigation) = tree_nav {
            let mut i = 0;
            while let Some(ops) = self
                .capabilities
                .handler_at::<&'static crate::framework::HierarchyKeyOps>(i)
            {
                i += 1;
                if let Some(navigate) = ops.navigate
                    && navigate(self, document, navigation)?
                {
                    return Ok(true);
                }
            }
        }
        if matches!(key, " " | "Space" | "Enter")
            && let Some(target) = self.world().focused(document)
            && self.activate_node(target)?
        {
            return Ok(true);
        }
        Ok(false)
    }

    fn dispatch_outside_press(
        &mut self,
        target: Option<StableNodeId>,
    ) -> Result<bool, FrameworkError> {
        let mut i = 0;
        while let Some(hook) = self
            .capabilities
            .handler_at::<&'static crate::framework::OutsidePressHook>(i)
        {
            i += 1;
            let dismissed = (hook.handle)(self, target)?;
            if hook.consume_on_dismiss && dismissed {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn dispatch_pre_barrier_escape(
        &mut self,
        document: DocumentId,
    ) -> Result<bool, FrameworkError> {
        let mut i = 0;
        while let Some(hook) = self
            .capabilities
            .handler_at::<crate::framework::PreBarrierEscapeHook>(i)
        {
            i += 1;
            if (hook.0)(self, document)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn dispatch_selection_key(
        &mut self,
        document: DocumentId,
        key: &str,
        mods: nana_ui_core::SelectionModifiers,
        all_collections: bool,
    ) -> Result<bool, FrameworkError> {
        let mut i = 0;
        while let Some(ops) = self
            .capabilities
            .handler_at::<&'static crate::framework::CollectionNavOps>(i)
        {
            i += 1;
            if !all_collections && !ops.fallback_on_plain_navigation {
                continue;
            }
            if let Some(handler) = ops.selection_key
                && handler(self, document, key, mods)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Ctrl/Cmd + A / C / X / V on the focused editor, or a copy of the
    /// document selection.
    ///
    /// The Runtime owns what is selected and what an edit does; this only
    /// moves text between that selection and the host clipboard. A copy with
    /// nothing selected leaves the clipboard alone rather than clearing it,
    /// a cut deletes only once the clipboard took the text, and a paste of
    /// an empty clipboard is not an edit.
    pub(super) fn dispatch_clipboard_shortcut(
        &mut self,
        document: DocumentId,
        key: &str,
        services: &mut dyn HostServices,
    ) -> Result<bool, FrameworkError> {
        if key.eq_ignore_ascii_case("a") {
            return self.select_all_focused_text(document);
        }
        if key.eq_ignore_ascii_case("c") {
            let text = self
                .focused_selected_text(document)
                .or_else(|| self.document_selected_text(document));
            return Ok(text
                .is_some_and(|text| !text.is_empty() && services.write_clipboard(&text).is_ok()));
        }
        if key.eq_ignore_ascii_case("x") {
            let Some(text) = self.focused_selected_text(document) else {
                return Ok(false);
            };
            // A read-only field copies but never loses its text.
            if services.write_clipboard(&text).is_err() {
                return Ok(false);
            }
            self.cut_focused_text(document)?;
            return Ok(true);
        }
        if key.eq_ignore_ascii_case("v") {
            return match services.read_clipboard() {
                Ok(Some(text)) if !text.is_empty() => self.paste_focused_text(document, &text),
                _ => Ok(false),
            };
        }
        Ok(false)
    }

    /// Composition into the focused editor or terminal.
    ///
    /// Retained TextInput/TextArea/SearchDropdown/CommandPalette state is the
    /// only editing authority. A focused editable field, or a blocking
    /// overlay, consumes the event so no second IME path can also apply it.
    ///
    /// Multi-cursor restriction: composition is anchored to the primary
    /// cursor only. While preedit is active the editor paints a single caret
    /// and, on commit, only the primary selection's text is replaced; the
    /// additional cursors survive through offset remapping.
    pub(super) fn dispatch_composition(
        &mut self,
        document: DocumentId,
        composition: &CompositionInput,
    ) -> Result<InputDisposition, FrameworkError> {
        if !self.focus_covered_by_overlay(document) {
            let mut i = 0;
            while let Some(surface) =
                self.capabilities
                    .handler_at::<&'static crate::framework::CustomInputSurfaceOps>(i)
            {
                i += 1;
                if let Some(comp) = surface.composition
                    && let Some(disposition) = comp(self, document, composition)?
                {
                    return Ok(disposition);
                }
            }
        }
        let overlay_blocks = self.has_blocking_runtime_overlay(document);
        let owns_ime = self.editable_focused_text_input(document).is_some();
        let handled = match composition {
            CompositionInput::Enabled => false,
            CompositionInput::Start => self.set_ime_preedit(document, String::new(), None)?,
            CompositionInput::Disabled => {
                let leftover = self
                    .world()
                    .focused_text_input(document)
                    .and_then(|(id, _)| self.world().ime(id).map(|ime| ime.text.to_owned()))
                    .filter(|text| !text.is_empty());
                match leftover {
                    Some(text) => self.commit_ime(document, &text)?,
                    None => self.clear_ime(document)?,
                }
            }
            CompositionInput::End => self.clear_ime(document)?,
            CompositionInput::Update { text, selection } => {
                self.set_ime_preedit(document, text.clone(), *selection)?
            }
            CompositionInput::Commit(text) => self.commit_ime(document, text)?,
            CompositionInput::DeleteSurrounding {
                before_bytes,
                after_bytes,
            } => self.delete_ime_surrounding(document, *before_bytes, *after_bytes)?,
        };
        Ok(InputDisposition {
            handled,
            prevent_default: handled || owns_ime || overlay_blocks,
            claimed: false,
        })
    }
}

impl AppContext {
    /// Keyboard editing for the focused plain text editor.
    ///
    /// Returns `false` when no plain editor is focused or the key is not an
    /// editing key, so composite-surface navigation and generic activation
    /// keep working unchanged.
    fn text_editor_key(
        &mut self,
        document: DocumentId,
        key: &str,
        text: Option<&str>,
        modifiers: InputModifiers,
        mut shaper: Option<&mut dyn TextShaper>,
    ) -> Result<bool, FrameworkError> {
        let Some(focused) = self.focused_text_editor(document) else {
            // An IME composition hides the editor, but its navigation keys
            // still belong to it: the composition owns them, and they must
            // not reach an enclosing table, tree or select and carry focus
            // out of the field.
            return Ok(caret_intent(key, modifiers).is_some()
                && self.focused_text_editor_composing(document));
        };
        // A numeric field steps on plain ArrowUp/ArrowDown and commits its
        // draft on Enter. Shift+ArrowUp/Down select like any single-line
        // field. The arrows are the field's even when nothing moves (a bound,
        // read-only), so they never fall through to an enclosing table or
        // tree and carry focus out of the field. An Enter that commits
        // nothing falls through, so a dialog or form can still confirm.
        // Alt+ArrowUp/Down move the caret like any single-line field's; Enter
        // commits whatever Shift or Alt accompany it.
        if focused.is_numeric() && !modifiers.control && !modifiers.meta {
            match key {
                "ArrowUp" | "ArrowDown" if !modifiers.shift && !modifiers.alt => {
                    let steps = if key == "ArrowUp" { 1 } else { -1 };
                    if let Some(ops) = self
                        .capabilities
                        .get::<crate::framework::NumericStepOps>()
                        .copied()
                    {
                        (ops.step)(self, document, steps)?;
                    }
                    return Ok(true);
                }
                "Enter" => {
                    if self.world().ime(focused.node).is_some() {
                        return Ok(true);
                    }
                    let submitted = match self
                        .capabilities
                        .get::<crate::framework::NumericStepOps>()
                        .copied()
                    {
                        Some(ops) => (ops.submit)(self, document)?,
                        None => false,
                    };
                    // a scrub field's typing ends with Enter, committed or not
                    let mut ended = false;
                    let mut i = 0;
                    while let Some(end) = self
                        .capabilities
                        .handler_at::<crate::framework::EditEnderHook>(i)
                    {
                        i += 1;
                        ended |= (end.0)(self, document)?;
                    }
                    return Ok(submitted || ended);
                }
                _ => {}
            }
        }
        // Arrow keys in the editor's line space (#59): a vertical editor's
        // Up/Down walk its column and Left/Right cross columns, with every
        // modifier below carried along by translating the key itself.
        let key = self.focused_text_line_space_key(document, key);
        let code_ops = self
            .capabilities
            .get::<crate::framework::hooks::CodeEditorOps>()
            .copied();
        if key == "Tab"
            && focused.multiline
            && !modifiers.control
            && !modifiers.meta
            && !modifiers.alt
            && code_ops.is_some_and(|ops| {
                (ops.advance_focused_snippet)(self, document, modifiers.shift).unwrap_or(false)
            })
        {
            return Ok(true);
        } // 补全弹层激活时，无修饰的 Up/Down/Enter/Tab 由弹层消费：Up/Down
        // 移动候选选中项（编辑器选区不动），Enter/Tab 接受选中项。其余键
        // 穿透正常编辑（打字触发宿主重喂过滤列表）；任何修饰键组合
        // （Cmd+D、Alt+Up、Shift+Up 等）一律穿透。
        if !modifiers.control
            && !modifiers.meta
            && !modifiers.alt
            && !modifiers.shift
            && matches!(key, "ArrowUp" | "ArrowDown" | "Enter" | "Tab")
            && code_ops.is_some_and(|ops| (ops.focused_completion_active)(self, document))
        {
            let ops = code_ops.expect("checked above");
            if matches!(key, "ArrowUp" | "ArrowDown") {
                (ops.move_focused_completion)(self, document, key == "ArrowDown")?;
            } else {
                (ops.accept_focused_completion)(self, document, None)?;
            }
            // 弹层激活期间整键消费（边界上导航无可做也不移动选区）。
            return Ok(true);
        }
        let control = modifiers.control;
        let meta = modifiers.meta;
        // Alt+Cmd/Ctrl+Up/Down adds cursors above/below the selection(s)
        // (Zed-style multi-cursor). Multiline editors own the gesture even
        // when every target already holds a cursor; single-line fields
        // reject multi-cursor entirely and keep plain movement.
        if modifiers.alt
            && (control || meta)
            && focused.multiline
            && matches!(key, "ArrowUp" | "ArrowDown")
        {
            if let Some(ops) = code_ops {
                (ops.add_focused_text_cursor)(
                    self,
                    document,
                    key == "ArrowUp",
                    reborrow_text_shaper(&mut shaper),
                )?;
            }
            return Ok(true);
        }
        // Alt+Up/Down moves the caret's line block; Alt+Shift+Up/Down
        // duplicates it. Multiline editors own the gesture even at the
        // document edge; single-line fields keep plain caret movement.
        if modifiers.alt
            && !control
            && !meta
            && focused.multiline
            && matches!(key, "ArrowUp" | "ArrowDown")
        {
            let direction = if key == "ArrowUp" {
                TextLineDirection::Up
            } else {
                TextLineDirection::Down
            };
            if let Some(ops) = code_ops {
                if modifiers.shift {
                    (ops.duplicate_focused_text_lines)(self, document)?;
                } else {
                    (ops.move_focused_text_lines)(self, document, direction)?;
                }
            }
            return Ok(true);
        }
        if let Some(intent) = caret_intent(key, modifiers) {
            return self.move_focused_text_caret(document, intent, modifiers.shift, shaper);
        }
        let delete = match (key, meta, modifiers.alt || control) {
            ("Backspace", false, false) => Some(TextDeleteKind::Backward),
            ("Backspace", _, true) => Some(TextDeleteKind::WordBackward),
            ("Backspace", true, false) => Some(TextDeleteKind::LineStart),
            ("Delete", false, false) => Some(TextDeleteKind::Forward),
            ("Delete", _, true) => Some(TextDeleteKind::WordForward),
            ("Delete", true, false) => Some(TextDeleteKind::LineEnd),
            _ => None,
        };
        if let Some(kind) = delete {
            return self.delete_focused_text(document, kind);
        }
        if control || meta {
            // Cmd/Ctrl+D selects the next occurrence of the primary
            // selection's word (Zed-style multi-cursor). Multiline only.
            // Cmd/Ctrl+Shift+D is deliberately unbound for now; hosts can
            // call `select_focused_text_occurrence(document, true)` for the
            // reverse direction.
            if key.eq_ignore_ascii_case("d") && focused.multiline && !modifiers.shift {
                return code_ops.map_or(Ok(false), |ops| {
                    (ops.select_focused_text_occurrence)(self, document, false)
                });
            }
            // Comment toggle is the only code-editing modified key.
            if key == "/" && focused.code_editing.is_some() {
                return code_ops.map_or(Ok(false), |ops| (ops.toggle_comment)(self, document));
            }
            // Cmd/Ctrl+Shift+K deletes the caret line.
            if modifiers.shift && key.eq_ignore_ascii_case("k") {
                return code_ops.map_or(Ok(false), |ops| {
                    (ops.delete_focused_text_lines)(self, document)
                });
            }
            // Ctrl/Cmd+J joins the touched selection lines.
            if !modifiers.shift && key.eq_ignore_ascii_case("j") {
                return code_ops.map_or(Ok(false), |ops| {
                    (ops.join_focused_text_lines)(self, document)
                });
            }
            // Ctrl/Cmd+Shift+U uppercases, Ctrl/Cmd+U lowercases.
            if key.eq_ignore_ascii_case("u") {
                // Single-line fields take this one too, so it does not wait
                // for the operations a `TextArea` brings.
                return crate::editor_commands::caret::transform_focused_text_case(
                    self,
                    document,
                    modifiers.shift,
                );
            }
            return Ok(false);
        }
        if key == "Enter" {
            // An IME session can be active between updates with empty preedit.
            // Its confirmation must neither submit nor insert an ordinary newline.
            if self.world().ime(focused.node).is_some() {
                return Ok(true);
            }
            if focused.multiline && !modifiers.shift && self.submit_focused_text_input(document)? {
                return Ok(true);
            }
            if focused.multiline {
                return self.insert_focused_text_newline(document);
            }
            // Single-line fields submit without inserting a newline. IME
            // confirmation remains exclusively owned by the composition path.
            self.submit_focused_text_input(document)?;
            return Ok(true);
        }
        if key == "Tab" && !meta {
            // snippet 会话内 Tab 跳位优先于缩进；无会话时 `Ok(false)`，
            // 代码编辑器的缩进行为接手。
            if focused.multiline
                && let Some(ops) = code_ops
                && (ops.advance_focused_snippet)(self, document, modifiers.shift)?
            {
                return Ok(true);
            }
            if focused.code_editing.is_some() {
                return code_ops.map_or(Ok(false), |ops| {
                    (ops.indent)(self, document, modifiers.shift)
                });
            }
            return Ok(false);
        }
        let Some(text) = text else {
            return Ok(false);
        };
        let mut typed = text.chars();
        if let (Some(single), None) = (typed.next(), typed.next())
            && focused.code_editing.is_some()
            && let Some(ops) = code_ops
            && (ops.code_edit_typed)(self, document, single)?
        {
            return Ok(true);
        }
        self.replace_focused_text(document, text)
    }
}

/// The caret move an editor's navigation key asks for, in line space.
/// `None` for keys that are not caret navigation.
fn caret_intent(key: &str, modifiers: InputModifiers) -> Option<TextCaretIntent> {
    let (control, meta) = (modifiers.control, modifiers.meta);
    let word_modifier = control || modifiers.alt;
    match key {
        "ArrowLeft" => Some(match (meta, word_modifier) {
            (true, _) => TextCaretIntent::LineStart,
            (_, true) => TextCaretIntent::WordLeft,
            (false, false) => TextCaretIntent::Left,
        }),
        "ArrowRight" => Some(match (meta, word_modifier) {
            (true, _) => TextCaretIntent::LineEnd,
            (_, true) => TextCaretIntent::WordRight,
            _ => TextCaretIntent::Right,
        }),
        "ArrowUp" => Some(if meta {
            TextCaretIntent::DocStart
        } else {
            TextCaretIntent::Up
        }),
        "ArrowDown" => Some(if meta {
            TextCaretIntent::DocEnd
        } else {
            TextCaretIntent::Down
        }),
        "Home" => Some(if control || meta {
            TextCaretIntent::DocStart
        } else {
            TextCaretIntent::LineStart
        }),
        "End" => Some(if control || meta {
            TextCaretIntent::DocEnd
        } else {
            TextCaretIntent::LineEnd
        }),
        "PageUp" if !control && !meta && !modifiers.alt => Some(TextCaretIntent::PageUp),
        "PageDown" if !control && !meta && !modifiers.alt => Some(TextCaretIntent::PageDown),
        _ => None,
    }
}

/// The text a key carries, or `None` when it carries none. Which characters
/// may type is the runtime's call: its typing path refuses the control
/// characters command keys carry.
/// Reborrow the per-dispatch shaper so sequential uses never alias.
pub(super) fn reborrow_text_shaper<'s>(
    shaper: &'s mut Option<&mut dyn TextShaper>,
) -> Option<&'s mut dyn TextShaper> {
    match shaper.as_mut() {
        Some(shaper) => Some(&mut **shaper),
        None => None,
    }
}

fn nearest_focusable(context: &AppContext, mut target: StableNodeId) -> Option<StableNodeId> {
    loop {
        if context.world().focus_policy(target).allows_pointer()
            && !context.world().is_inert(target)
        {
            return Some(target);
        }
        target = context.world().parent_id(target)?;
    }
}
