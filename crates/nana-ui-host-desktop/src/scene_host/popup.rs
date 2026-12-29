//! Anchored popup windows: placement against the owner, and light dismiss.
//!
//! The solver is `PopupAnchor::place` in `nana-ui-platform`. This module
//! resolves the anchor into global logical coordinates from the live owner,
//! applies the solved frame, and decides when focus has really left a popup.

use super::*;
use nana_ui_core::sort::CompactSort as _;
use nana_ui_platform::{
    PopupAnchor, PopupAnchorRect, PopupDismissReason, PopupLightDismiss, PopupPlacement,
};

/// How long focus may sit outside a popup's group before light dismiss fires.
///
/// Activation moving between the owner and its popup reports the loss before
/// the gain, sometimes in separate event-loop turns; a click that lands on the
/// other window of the group must not close the popup in between.
pub(super) const LIGHT_DISMISS_FOCUS_GRACE: Duration = Duration::from_millis(80);

/// Frames closer than this (logical pixels) are the same frame: the window
/// rounds what it is given to device pixels.
const SAME_FRAME: f64 = 0.75;

/// One anchored popup window's contract and what the host last reported.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct PopupSession {
    pub(super) anchor: PopupAnchor,
    /// The size the application asked for, in the popup's own logical units.
    /// The applied size is this capped to the work area.
    pub(super) requested_size: (f64, f64),
    reported: Option<Result<PopupPlacement, String>>,
}

impl PopupSession {
    pub(super) fn new(anchor: PopupAnchor, requested_size: (f64, f64)) -> Self {
        Self {
            anchor,
            requested_size,
            reported: None,
        }
    }
}

/// A solved frame plus the size to ask the window for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct SolvedPopup {
    pub(super) placement: PopupPlacement,
    /// `placement.size` in the popup's own logical units.
    pub(super) logical_size: (f64, f64),
}

/// Pending focus-loss dismissals, by popup.
#[derive(Debug, Default)]
pub(super) struct LightDismissTimers(HashMap<WindowId, Instant>);

impl LightDismissTimers {
    /// A window of `popup`'s group lost focus at `now`.
    pub(super) fn focus_left(&mut self, popup: WindowId, now: Instant) {
        self.0.insert(popup, now + LIGHT_DISMISS_FOCUS_GRACE);
    }

    /// A window of `popup`'s group took focus: nothing to dismiss.
    pub(super) fn focus_returned(&mut self, popup: WindowId) {
        self.0.remove(&popup);
    }

    pub(super) fn forget(&mut self, popup: WindowId) {
        self.0.remove(&popup);
    }

    pub(super) fn next(&self) -> Option<Instant> {
        self.0.values().copied().min()
    }

    /// Popups whose grace period ended by `now`, oldest identity first.
    pub(super) fn take_due(&mut self, now: Instant) -> Vec<WindowId> {
        let mut due: Vec<WindowId> = self
            .0
            .iter()
            .filter(|(_, deadline)| now >= **deadline)
            .map(|(id, _)| *id)
            .collect();
        due.sort_unstable();
        for id in &due {
            self.0.remove(id);
        }
        due
    }
}

/// A rectangle in a window's content coordinates, in global logical space.
/// `origin` is the client area's screen origin and `client_ratio` the size of
/// one content unit there (see `window_screen_origin`).
pub(super) fn content_rect_on_screen(
    origin: (f32, f32),
    client_ratio: f32,
    rect: (f32, f32, f32, f32),
) -> DisplayBounds {
    let ratio = f64::from(client_ratio.max(1e-4));
    DisplayBounds {
        position: (
            f64::from(origin.0) + f64::from(rect.0) * ratio,
            f64::from(origin.1) + f64::from(rect.1) * ratio,
        ),
        size: (
            (f64::from(rect.2) * ratio).max(0.0),
            (f64::from(rect.3) * ratio).max(0.0),
        ),
    }
}

/// Solve `anchor` around `bounds` for a popup asking for `requested_size`
/// logical units on a desktop where a logical unit of the display holding the
/// anchor is `ratio` global units.
pub(super) fn solve_popup_frame(
    anchor: &PopupAnchor,
    bounds: DisplayBounds,
    requested_size: (f64, f64),
    ratio: f64,
    work_areas: &[DisplayBounds],
) -> SolvedPopup {
    let ratio = if ratio.is_finite() && ratio > 0.0 {
        ratio
    } else {
        1.0
    };
    let placement = anchor.place(
        bounds,
        (requested_size.0 * ratio, requested_size.1 * ratio),
        work_areas,
    );
    SolvedPopup {
        placement,
        logical_size: (placement.size.0 / ratio, placement.size.1 / ratio),
    }
}

pub(super) fn is_escape_press(payload: &InputPayload) -> bool {
    matches!(payload, InputPayload::Key(key) if key.is_pressed() && key.logical.0 == "Escape")
}

/// What an anchored descriptor keeps: the host owns the frame, so nothing is
/// restored, constrained or opened maximized.
pub(super) fn normalize_popup(settings: &mut WindowDescriptor) {
    settings.initial_position = None;
    settings.persist_key = None;
    settings.constrain_to_work_area = false;
    settings.maximized = false;
    settings.fullscreen = None;
}

impl<Program: RuntimeProgram> WindowManager<Program> {
    fn popup_anchor_bounds(
        &self,
        owner: Option<WindowId>,
        anchor: &PopupAnchor,
    ) -> Result<DisplayBounds, String> {
        let content = match anchor.rect {
            PopupAnchorRect::Screen(rect) => return Ok(rect),
            PopupAnchorRect::Owner => None,
            PopupAnchorRect::OwnerContent {
                x,
                y,
                width,
                height,
            } => Some((x, y, width, height)),
        };
        let owner = owner.ok_or_else(|| "anchored popup has no owner window".to_string())?;
        let window = self
            .window(owner)
            .ok_or_else(|| "anchored popup's owner window is closed".to_string())?;
        let unplaced = || "the platform does not report window positions".to_string();
        match content {
            Some(rect) => {
                let space = window_screen_origin(window.as_ref(), self.content_zoom_of(owner))
                    .ok_or_else(unplaced)?;
                Ok(content_rect_on_screen(
                    space.origin,
                    space.client_ratio,
                    rect,
                ))
            }
            None => {
                let scale = desktop_scale(
                    window.scale_factor().max(0.01),
                    window_reference_scale(window.as_ref()),
                );
                let position = window.outer_position().map_err(|_| unplaced())?;
                let size = window.outer_size();
                Ok(DisplayBounds {
                    position: (f64::from(position.x) / scale, f64::from(position.y) / scale),
                    size: (
                        f64::from(size.width) / scale,
                        f64::from(size.height) / scale,
                    ),
                })
            }
        }
    }

    /// The frame a popup anchored by `anchor` to `owner` should have now.
    pub(super) fn solve_popup(
        &self,
        event_loop: &dyn ActiveEventLoop,
        owner: Option<WindowId>,
        anchor: &PopupAnchor,
        requested_size: (f64, f64),
    ) -> Result<SolvedPopup, String> {
        let bounds = self.popup_anchor_bounds(owner, anchor)?;
        let desktop = scene_desktop(event_loop, true);
        let center = (
            bounds.position.0 + bounds.size.0 * 0.5,
            bounds.position.1 + bounds.size.1 * 0.5,
        );
        Ok(solve_popup_frame(
            anchor,
            bounds,
            requested_size,
            desktop.size_ratio_at(center),
            &desktop.displays,
        ))
    }

    /// Put an anchored popup where its anchor says, and report the outcome
    /// when it changed. Idempotent: a frame already in place moves nothing.
    pub(super) fn place_popup(&mut self, event_loop: &dyn ActiveEventLoop, id: WindowId) {
        let Some(host) = self.window_contexts.get(&id) else {
            return;
        };
        let Some(session) = host.popup.clone() else {
            return;
        };
        let owner = host.settings.parent;
        // A minimized owner reports a parking position; its popup is hidden
        // with it and is placed again when the owner comes back.
        if session.anchor.needs_owner()
            && owner
                .and_then(|owner| self.window(owner))
                .is_some_and(|owner| owner.is_minimized() == Some(true))
        {
            return;
        }
        let solved = self.solve_popup(event_loop, owner, &session.anchor, session.requested_size);
        if let Ok(solved) = &solved {
            let target = solved.placement.position;
            let size = solved.logical_size;
            self.mutate_window_geometry(id, |window| {
                let own = window.scale_factor().max(0.01);
                let scale = desktop_scale(own, window_reference_scale(window));
                let moved = window.outer_position().ok().is_none_or(|position| {
                    (f64::from(position.x) / scale - target.0).abs() > SAME_FRAME
                        || (f64::from(position.y) / scale - target.1).abs() > SAME_FRAME
                });
                if moved {
                    windows::move_to_desktop_position(window, (target.0 as f32, target.1 as f32));
                }
                let current = window.surface_size().to_logical::<f64>(own);
                if (current.width - size.0).abs() > SAME_FRAME
                    || (current.height - size.1).abs() > SAME_FRAME
                {
                    let _ = window.request_surface_size(
                        winit::dpi::LogicalSize::new(size.0.max(1.0), size.1.max(1.0)).into(),
                    );
                }
            });
        }
        let result = solved.map(|solved| solved.placement);
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return;
        };
        let Some(session) = host.popup.as_mut() else {
            return;
        };
        if session.reported.as_ref() == Some(&result) {
            return;
        }
        session.reported = Some(result.clone());
        self.emit(event_loop, WindowEvent::PopupPlaced { id, result });
    }

    /// Place every popup anchored to `owner` again: the owner moved, resized,
    /// changed scale or zoom, or came back from being minimized.
    pub(super) fn place_popups_of(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        owner: WindowId,
    ) -> bool {
        let has_popups = self.window_contexts.values().any(|host| {
            host.settings.parent == Some(owner)
                && host
                    .popup
                    .as_ref()
                    .is_some_and(|popup| popup.anchor.needs_owner())
        });
        if !has_popups {
            return false;
        }
        let popups: Vec<WindowId> = self
            .window_contexts
            .iter()
            .filter(|(_, host)| {
                host.settings.parent == Some(owner)
                    && host
                        .popup
                        .as_ref()
                        .is_some_and(|popup| popup.anchor.needs_owner())
            })
            .map(|(id, _)| *id)
            .collect();
        self.place_each_popup(event_loop, popups);
        true
    }

    /// Place every popup again: the displays or their work areas changed.
    pub(super) fn place_all_popups(&mut self, event_loop: &dyn ActiveEventLoop) {
        let popups: Vec<WindowId> = self
            .window_contexts
            .iter()
            .filter(|(_, host)| host.popup.is_some())
            .map(|(id, _)| *id)
            .collect();
        self.place_each_popup(event_loop, popups);
    }

    /// Each is placed after the program has answered for the one before,
    /// which may move or re-anchor it.
    fn place_each_popup(&mut self, event_loop: &dyn ActiveEventLoop, popups: Vec<WindowId>) {
        for id in popups {
            self.then(event_loop, move |host, event_loop| {
                host.place_popup(event_loop, id);
            });
        }
    }

    /// Re-anchor `id`, or release it with `None`.
    pub(super) fn set_popup_anchor(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        anchor: Option<PopupAnchor>,
    ) {
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return;
        };
        host.settings.anchor = anchor;
        host.popup = anchor.map(|anchor| match host.popup.take() {
            Some(session) => PopupSession { anchor, ..session },
            None => PopupSession::new(
                anchor,
                (
                    f64::from(host.geometry.logical_size.0.max(1.0)),
                    f64::from(host.geometry.logical_size.1.max(1.0)),
                ),
            ),
        });
        if !anchor.is_some_and(|anchor| anchor.light_dismiss != PopupLightDismiss::Off) {
            self.popup_focus.forget(id);
        }
        self.place_popup(event_loop, id);
    }

    /// Record the size an anchored popup asks for and place it. `false` when
    /// `id` is not anchored and the caller sizes the window itself.
    pub(super) fn set_popup_size(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        size: (f64, f64),
    ) -> bool {
        let Some(session) = self
            .window_contexts
            .get_mut(&id)
            .and_then(|host| host.popup.as_mut())
        else {
            return false;
        };
        session.requested_size = size;
        self.place_popup(event_loop, id);
        true
    }

    /// Whether `window` is `popup`, its owner or one of `popup`'s descendants.
    fn in_popup_group(&self, popup: WindowId, window: WindowId) -> bool {
        if window == popup
            || self
                .window_contexts
                .get(&popup)
                .is_some_and(|host| host.settings.parent == Some(window))
        {
            return true;
        }
        let mut current = window;
        // Bounded by the window count: parents never form a cycle, and a
        // corrupted chain must not spin the host.
        for _ in 0..self.window_contexts.len() {
            match self
                .window_contexts
                .get(&current)
                .and_then(|host| host.settings.parent)
            {
                Some(parent) if parent == popup => return true,
                Some(parent) => current = parent,
                None => return false,
            }
        }
        false
    }

    /// Shown light-dismiss popups whose group holds `window`, newest first.
    fn light_dismiss_popups_with(&self, window: WindowId) -> Vec<WindowId> {
        let mut popups: Vec<WindowId> =
            self.window_contexts
                .iter()
                .filter(|(_, host)| {
                    host.control_visible
                        && host.popup.as_ref().is_some_and(|popup| {
                            popup.anchor.light_dismiss != PopupLightDismiss::Off
                        })
                })
                .map(|(id, _)| *id)
                .filter(|popup| self.in_popup_group(*popup, window))
                .collect();
        popups.compact_sort_by(|a, b| b.cmp(a));
        popups
    }

    fn popup_group_focused(&self, popup: WindowId) -> bool {
        self.window_contexts
            .iter()
            .any(|(id, host)| host.surface.window().has_focus() && self.in_popup_group(popup, *id))
    }

    /// A window gained or lost focus: start or cancel the grace period of the
    /// light-dismiss popups it belongs to.
    pub(super) fn popup_focus_changed(&mut self, window: WindowId, focused: bool) {
        let now = Instant::now();
        for popup in self.light_dismiss_popups_with(window) {
            if focused {
                self.popup_focus.focus_returned(popup);
            } else {
                self.popup_focus.focus_left(popup, now);
            }
        }
    }

    /// Dismiss the popups whose grace period ended with focus still outside.
    pub(super) fn dismiss_unfocused_popups(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        now: Instant,
    ) {
        for popup in self.popup_focus.take_due(now) {
            if event_loop.exiting() {
                return;
            }
            if !self.popup_group_focused(popup) {
                self.dismiss_popup(event_loop, popup, PopupDismissReason::FocusLost);
            }
        }
    }

    /// The popup an unconsumed `Escape` in `window` dismisses: `window` itself
    /// when it is one, else the newest shown popup it owns.
    pub(super) fn escape_dismiss_target(&self, window: WindowId) -> Option<WindowId> {
        let popups = self.light_dismiss_popups_with(window);
        popups
            .iter()
            .copied()
            .find(|popup| *popup == window)
            .or_else(|| popups.first().copied())
    }

    /// Report the dismissal, then hide or close the popup as it asked.
    pub(super) fn dismiss_popup(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        reason: PopupDismissReason,
    ) {
        self.popup_focus.forget(id);
        let Some(mode) = self
            .window_contexts
            .get(&id)
            .filter(|host| host.control_visible)
            .and_then(|host| host.popup.as_ref())
            .map(|popup| popup.anchor.light_dismiss)
        else {
            return;
        };
        if mode == PopupLightDismiss::Off {
            return;
        }
        self.emit(event_loop, WindowEvent::PopupDismissed { id, reason });
        self.then(event_loop, move |host, event_loop| {
            if event_loop.exiting() || !host.window_contexts.contains_key(&id) {
                return;
            }
            match mode {
                PopupLightDismiss::Off => {}
                PopupLightDismiss::Hide => host.set_window_visible(event_loop, id, false),
                PopupLightDismiss::Close => host.close_window(event_loop, id),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_core::{PopoverAlignment, PopoverPlacement};

    const fn rect(x: f64, y: f64, width: f64, height: f64) -> DisplayBounds {
        DisplayBounds {
            position: (x, y),
            size: (width, height),
        }
    }

    #[test]
    fn focus_moving_inside_the_group_cancels_the_dismissal() {
        let (owner_popup, start) = (WindowId(7), Instant::now());
        let mut timers = LightDismissTimers::default();
        // The owner loses focus first; the popup gains it a turn later.
        timers.focus_left(owner_popup, start);
        assert_eq!(timers.next(), Some(start + LIGHT_DISMISS_FOCUS_GRACE));
        assert!(timers.take_due(start).is_empty());
        timers.focus_returned(owner_popup);
        assert_eq!(timers.next(), None);
        assert!(
            timers
                .take_due(start + LIGHT_DISMISS_FOCUS_GRACE * 2)
                .is_empty()
        );
    }

    #[test]
    fn focus_staying_outside_dismisses_once_after_the_grace_period() {
        let start = Instant::now();
        let mut timers = LightDismissTimers::default();
        timers.focus_left(WindowId(9), start);
        timers.focus_left(WindowId(4), start + Duration::from_millis(10));
        assert!(
            timers
                .take_due(start + LIGHT_DISMISS_FOCUS_GRACE - Duration::from_millis(1))
                .is_empty()
        );
        assert_eq!(
            timers.take_due(start + LIGHT_DISMISS_FOCUS_GRACE),
            vec![WindowId(9)]
        );
        assert_eq!(
            timers.take_due(start + LIGHT_DISMISS_FOCUS_GRACE * 2),
            vec![WindowId(4)]
        );
        assert_eq!(timers.next(), None);
    }

    #[test]
    fn a_second_loss_restarts_the_grace_period_and_closing_forgets_it() {
        let start = Instant::now();
        let later = start + Duration::from_millis(50);
        let mut timers = LightDismissTimers::default();
        timers.focus_left(WindowId(3), start);
        timers.focus_left(WindowId(3), later);
        assert!(
            timers
                .take_due(start + LIGHT_DISMISS_FOCUS_GRACE)
                .is_empty()
        );
        assert_eq!(timers.next(), Some(later + LIGHT_DISMISS_FOCUS_GRACE));
        timers.forget(WindowId(3));
        assert_eq!(timers.next(), None);
    }

    #[test]
    fn content_anchors_follow_the_owner_origin_and_scale() {
        // A 150% window on a 100% desktop reference, zoomed 2x: one content
        // unit is three global units.
        let bounds = content_rect_on_screen((400.0, 300.0), 3.0, (10.0, 20.0, 40.0, 8.0));
        assert_eq!(bounds, rect(430.0, 360.0, 120.0, 24.0));
        let unscaled = content_rect_on_screen((400.0, 300.0), 1.0, (10.0, 20.0, 40.0, 8.0));
        assert_eq!(unscaled, rect(410.0, 320.0, 40.0, 8.0));
    }

    #[test]
    fn the_requested_size_is_solved_in_desktop_units_and_handed_back_in_window_units() {
        let anchor = PopupAnchor::owner()
            .side(PopoverPlacement::Top)
            .align(PopoverAlignment::Start);
        let work_area = rect(0.0, 0.0, 1920.0, 1040.0);
        // On a display whose logical unit is 1.5 global units a 200x100 popup
        // takes 300x150 of the desktop, and is still asked for as 200x100.
        let solved = solve_popup_frame(
            &anchor,
            rect(600.0, 800.0, 720.0, 64.0),
            (200.0, 100.0),
            1.5,
            &[work_area],
        );
        assert_eq!(solved.placement.size, (300.0, 150.0));
        assert_eq!(solved.placement.position, (600.0, 800.0 - 8.0 - 150.0));
        assert_eq!(solved.logical_size, (200.0, 100.0));
        // A cap applied in desktop units comes back scaled the same way.
        let capped = solve_popup_frame(
            &anchor,
            rect(600.0, 800.0, 720.0, 64.0),
            (2000.0, 100.0),
            1.5,
            &[work_area],
        );
        assert_eq!(capped.placement.size.0, 1904.0);
        assert_eq!(capped.logical_size.0, 1904.0 / 1.5);
        // A broken ratio is treated as one.
        let fallback = solve_popup_frame(
            &anchor,
            rect(600.0, 800.0, 720.0, 64.0),
            (200.0, 100.0),
            f64::NAN,
            &[work_area],
        );
        assert_eq!(fallback.logical_size, (200.0, 100.0));
    }

    #[test]
    fn an_anchored_descriptor_gives_its_frame_to_the_host() {
        let mut settings = WindowDescriptor::popup(
            "Panel",
            WindowId::PRIMARY,
            PopupAnchor::owner(),
            (320.0, 240.0),
        );
        settings.initial_position = Some((10.0, 10.0));
        settings.persist_key = Some("panel".into());
        settings.constrain_to_work_area = true;
        settings.maximized = true;
        normalize_popup(&mut settings);
        assert_eq!(settings.initial_position, None);
        assert_eq!(settings.persist_key, None);
        assert!(!settings.constrain_to_work_area && !settings.maximized);
        assert_eq!(settings.initial_size, (320.0, 240.0));
        assert_eq!(settings.parent, Some(WindowId::PRIMARY));
        assert_eq!(settings.role, WindowRole::Tool);
        assert!(!settings.resizable);
    }

    #[test]
    fn only_an_escape_press_dismisses() {
        use nana_ui_platform::{InputModifiers, KeyInput, KeyState, LogicalKey, PhysicalKey};
        let key = |logical: &'static str, state| {
            InputPayload::Key(KeyInput {
                physical: PhysicalKey(logical.into()),
                logical: LogicalKey(logical.into()),
                state,
                repeat: false,
                modifiers: InputModifiers::default(),
            })
        };
        assert!(is_escape_press(&key("Escape", KeyState::Pressed)));
        assert!(!is_escape_press(&key("Escape", KeyState::Released)));
        assert!(!is_escape_press(&key("Enter", KeyState::Pressed)));
        assert!(!is_escape_press(&InputPayload::Focus { focused: false }));
    }
}
