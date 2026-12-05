//! Anchored popup windows: what a consumer declares, and the pure solver the
//! host places them with.
//!
//! A popup window is an auxiliary top-level window hung from a rectangle. It
//! may leave its owner's client area, which an in-window `Popover` cannot. The
//! solver shares its vocabulary with the in-window surfaces
//! ([`PopoverPlacement`] / [`PopoverAlignment`]) and its rectangles with the
//! display helpers ([`DisplayBounds`]), so there is one geometry to learn.

use crate::window::{DisplayBounds, display_index_at};
use nana_ui_core::{PopoverAlignment, PopoverPlacement};

/// The rectangle an anchored popup window hangs from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PopupAnchorRect {
    /// The owner window's frame. Follows the owner as it moves and resizes.
    Owner,
    /// A rectangle in the owner's content logical coordinates, such as a
    /// control's layout box. Follows the owner, its scale and its content
    /// zoom.
    OwnerContent {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    /// A rectangle in the global logical space of
    /// [`WindowDescriptor::initial_position`](crate::WindowDescriptor::initial_position).
    /// Follows nothing.
    Screen(DisplayBounds),
}

/// What dismisses an anchored popup without the application asking.
///
/// Light dismiss fires when keyboard focus leaves the popup's group (the
/// popup, its owner and the popup's own descendants) or when an `Escape`
/// press no control consumed reaches the popup or its owner. The host reports
/// [`WindowEvent::PopupDismissed`](crate::WindowEvent::PopupDismissed) and
/// then hides or closes the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PopupLightDismiss {
    /// The application closes or hides the popup itself.
    #[default]
    Off,
    /// Hide the window and keep it; show it again with `set_visible(true)`.
    Hide,
    /// Close the window.
    Close,
}

/// Why the host dismissed an anchored popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PopupDismissReason {
    /// Focus left the popup, its owner and the popup's descendants.
    FocusLost,
    /// An `Escape` press no control consumed.
    Escape,
}

/// Where an anchored popup window goes: the anchor, the preferred side and
/// alignment, the gap to the anchor, the margin kept to the work area, and
/// whether the host dismisses it.
///
/// Sizes and distances are in the global logical space of
/// [`WindowDescriptor::initial_position`](crate::WindowDescriptor::initial_position).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopupAnchor {
    pub rect: PopupAnchorRect,
    /// Preferred side of the anchor. The popup flips to the opposite side
    /// when this one cannot hold it; it never moves to the other axis, so
    /// `align` keeps its meaning.
    pub side: PopoverPlacement,
    /// Alignment along the anchor edge the popup hangs from.
    pub align: PopoverAlignment,
    /// Distance between the anchor and the popup.
    pub gap: f64,
    /// Distance kept to every edge of the work area. Also caps the size.
    pub margin: f64,
    pub light_dismiss: PopupLightDismiss,
}

impl PopupAnchor {
    pub const DEFAULT_GAP: f64 = 8.0;
    pub const DEFAULT_MARGIN: f64 = 8.0;

    /// Hang below `rect`, centred, with the default gap and margin and no
    /// light dismiss.
    pub const fn new(rect: PopupAnchorRect) -> Self {
        Self {
            rect,
            side: PopoverPlacement::Bottom,
            align: PopoverAlignment::Center,
            gap: Self::DEFAULT_GAP,
            margin: Self::DEFAULT_MARGIN,
            light_dismiss: PopupLightDismiss::Off,
        }
    }

    /// Hang from the owner window's frame.
    pub const fn owner() -> Self {
        Self::new(PopupAnchorRect::Owner)
    }

    /// Hang from a rectangle in the owner's content logical coordinates.
    pub const fn owner_content(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self::new(PopupAnchorRect::OwnerContent {
            x,
            y,
            width,
            height,
        })
    }

    /// Hang from a rectangle in global logical screen coordinates.
    pub const fn screen(rect: DisplayBounds) -> Self {
        Self::new(PopupAnchorRect::Screen(rect))
    }

    pub const fn side(mut self, side: PopoverPlacement) -> Self {
        self.side = side;
        self
    }

    pub const fn align(mut self, align: PopoverAlignment) -> Self {
        self.align = align;
        self
    }

    pub const fn gap(mut self, gap: f64) -> Self {
        self.gap = gap;
        self
    }

    pub const fn margin(mut self, margin: f64) -> Self {
        self.margin = margin;
        self
    }

    pub const fn light_dismiss(mut self, light_dismiss: PopupLightDismiss) -> Self {
        self.light_dismiss = light_dismiss;
        self
    }

    /// Whether the anchor is expressed against an owner window.
    pub const fn needs_owner(&self) -> bool {
        !matches!(self.rect, PopupAnchorRect::Screen(_))
    }

    /// Solve where a popup of `size` goes around `anchor`, a rectangle already
    /// resolved into the same global logical space as `work_areas`.
    ///
    /// The work area is the one holding the anchor's centre, else the nearest.
    /// The popup is first capped to that work area less `margin` on each side.
    /// It takes the preferred side when it fits between the anchor and the
    /// margin, else the opposite side when that fits, else whichever of the
    /// two has more room; the result is then clamped inside the margin, which
    /// can make it cover the anchor. With no work area nothing is flipped,
    /// capped or clamped.
    pub fn place(
        &self,
        anchor: DisplayBounds,
        size: (f64, f64),
        work_areas: &[DisplayBounds],
    ) -> PopupPlacement {
        let finite = |value: f64| if value.is_finite() { value } else { 0.0 };
        let gap = finite(self.gap).max(0.0);
        let margin = finite(self.margin).max(0.0);
        let mut size = (finite(size.0).max(1.0), finite(size.1).max(1.0));
        let center = (
            anchor.position.0 + anchor.size.0 * 0.5,
            anchor.position.1 + anchor.size.1 * 0.5,
        );
        let area = display_index_at(center, work_areas).map(|index| {
            let area = work_areas[index];
            // A margin the work area cannot afford gives way before the popup
            // is pushed outside the work area.
            let inset_x = margin.min((area.size.0 * 0.5).max(0.0));
            let inset_y = margin.min((area.size.1 * 0.5).max(0.0));
            DisplayBounds {
                position: (area.position.0 + inset_x, area.position.1 + inset_y),
                size: (
                    (area.size.0 - inset_x * 2.0).max(1.0),
                    (area.size.1 - inset_y * 2.0).max(1.0),
                ),
            }
        });
        if let Some(area) = area {
            size = (size.0.min(area.size.0), size.1.min(area.size.1));
        }
        let room = |side: PopoverPlacement| -> f64 {
            let Some(area) = area else {
                return f64::INFINITY;
            };
            match side {
                PopoverPlacement::Top => anchor.position.1 - gap - area.position.1,
                PopoverPlacement::Bottom => {
                    area.position.1 + area.size.1 - (anchor.position.1 + anchor.size.1 + gap)
                }
                PopoverPlacement::Left => anchor.position.0 - gap - area.position.0,
                PopoverPlacement::Right => {
                    area.position.0 + area.size.0 - (anchor.position.0 + anchor.size.0 + gap)
                }
            }
        };
        let needed = |side: PopoverPlacement| match side {
            PopoverPlacement::Top | PopoverPlacement::Bottom => size.1,
            PopoverPlacement::Left | PopoverPlacement::Right => size.0,
        };
        let opposite = opposite_side(self.side);
        let side = if room(self.side) >= needed(self.side) {
            self.side
        } else if room(opposite) >= needed(opposite) || room(opposite) > room(self.side) {
            opposite
        } else {
            self.side
        };
        let along = |start: f64, length: f64, popup: f64| match self.align {
            PopoverAlignment::Start => start,
            PopoverAlignment::Center => start + (length - popup) * 0.5,
            PopoverAlignment::End => start + length - popup,
        };
        let raw = match side {
            PopoverPlacement::Top => (
                along(anchor.position.0, anchor.size.0, size.0),
                anchor.position.1 - gap - size.1,
            ),
            PopoverPlacement::Bottom => (
                along(anchor.position.0, anchor.size.0, size.0),
                anchor.position.1 + anchor.size.1 + gap,
            ),
            PopoverPlacement::Left => (
                anchor.position.0 - gap - size.0,
                along(anchor.position.1, anchor.size.1, size.1),
            ),
            PopoverPlacement::Right => (
                anchor.position.0 + anchor.size.0 + gap,
                along(anchor.position.1, anchor.size.1, size.1),
            ),
        };
        let position = area.map_or(raw, |area| area.clamp_position(raw, size));
        PopupPlacement {
            position,
            size,
            side,
        }
    }
}

const fn opposite_side(side: PopoverPlacement) -> PopoverPlacement {
    match side {
        PopoverPlacement::Top => PopoverPlacement::Bottom,
        PopoverPlacement::Bottom => PopoverPlacement::Top,
        PopoverPlacement::Left => PopoverPlacement::Right,
        PopoverPlacement::Right => PopoverPlacement::Left,
    }
}

/// A solved popup frame in global logical coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopupPlacement {
    pub position: (f64, f64),
    /// The requested size, capped to the work area less the margin.
    pub size: (f64, f64),
    /// The side actually taken; differs from the request after a flip.
    pub side: PopoverPlacement,
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn rect(x: f64, y: f64, width: f64, height: f64) -> DisplayBounds {
        DisplayBounds {
            position: (x, y),
            size: (width, height),
        }
    }

    const MAIN: DisplayBounds = rect(0.0, 0.0, 1920.0, 1040.0);

    fn above() -> PopupAnchor {
        PopupAnchor::screen(rect(0.0, 0.0, 0.0, 0.0)).side(PopoverPlacement::Top)
    }

    #[test]
    fn takes_the_preferred_side_when_it_fits() {
        let anchor = rect(600.0, 800.0, 720.0, 64.0);
        let placed = above().place(anchor, (360.0, 280.0), &[MAIN]);
        assert_eq!(placed.side, PopoverPlacement::Top);
        assert_eq!(placed.size, (360.0, 280.0));
        // Centred on the anchor, one gap above it.
        assert_eq!(placed.position, (780.0, 800.0 - 8.0 - 280.0));
    }

    #[test]
    fn alignment_follows_the_anchor_edges() {
        let anchor = rect(600.0, 800.0, 720.0, 64.0);
        let start = above()
            .align(PopoverAlignment::Start)
            .place(anchor, (360.0, 280.0), &[MAIN]);
        let end = above()
            .align(PopoverAlignment::End)
            .place(anchor, (360.0, 280.0), &[MAIN]);
        assert_eq!(start.position.0, 600.0);
        assert_eq!(end.position.0, 600.0 + 720.0 - 360.0);
    }

    #[test]
    fn flips_when_the_preferred_side_has_no_room() {
        let anchor = rect(600.0, 120.0, 720.0, 64.0);
        let placed = above().place(anchor, (360.0, 280.0), &[MAIN]);
        assert_eq!(placed.side, PopoverPlacement::Bottom);
        assert_eq!(placed.position, (780.0, 120.0 + 64.0 + 8.0));
    }

    #[test]
    fn flips_horizontally_on_the_side_axis() {
        let anchor = rect(1700.0, 400.0, 200.0, 40.0);
        let placed = PopupAnchor::screen(anchor)
            .side(PopoverPlacement::Right)
            .align(PopoverAlignment::Start)
            .place(anchor, (300.0, 200.0), &[MAIN]);
        assert_eq!(placed.side, PopoverPlacement::Left);
        assert_eq!(placed.position, (1700.0 - 8.0 - 300.0, 400.0));
    }

    #[test]
    fn neither_side_fitting_takes_the_roomier_one_and_clamps() {
        // 364 above and 580 below a tall popup: below wins, then the frame is
        // pulled back inside the margin and covers part of the anchor.
        let anchor = rect(600.0, 380.0, 720.0, 64.0);
        let placed = above().place(anchor, (360.0, 700.0), &[MAIN]);
        assert_eq!(placed.side, PopoverPlacement::Bottom);
        assert_eq!(placed.position.1, 1040.0 - 8.0 - 700.0);
    }

    #[test]
    fn clamps_to_the_margin_at_the_work_area_edges() {
        let anchor = rect(1800.0, 800.0, 120.0, 64.0);
        let placed = above()
            .align(PopoverAlignment::Start)
            .place(anchor, (360.0, 280.0), &[MAIN]);
        assert_eq!(placed.position.0, 1920.0 - 8.0 - 360.0);
        let anchor = rect(-40.0, 800.0, 120.0, 64.0);
        let placed = above()
            .align(PopoverAlignment::End)
            .place(anchor, (360.0, 280.0), &[MAIN]);
        assert_eq!(placed.position.0, 8.0);
    }

    #[test]
    fn uses_the_work_area_holding_the_anchor() {
        let side = rect(1920.0, -200.0, 1280.0, 984.0);
        let anchor = rect(2000.0, 640.0, 600.0, 64.0);
        let placed = above().place(anchor, (360.0, 280.0), &[MAIN, side]);
        assert_eq!(placed.side, PopoverPlacement::Top);
        assert_eq!(placed.position, (2120.0, 640.0 - 8.0 - 280.0));
        // The same anchor near the top of the second display flips inside it
        // instead of borrowing room from the first.
        let anchor = rect(2000.0, -150.0, 600.0, 64.0);
        let placed = above().place(anchor, (360.0, 280.0), &[MAIN, side]);
        assert_eq!(placed.side, PopoverPlacement::Bottom);
        // An anchor straddling both stays with the display holding its centre.
        let anchor = rect(1700.0, 640.0, 600.0, 64.0);
        let placed =
            above()
                .align(PopoverAlignment::Start)
                .place(anchor, (800.0, 280.0), &[MAIN, side]);
        assert_eq!(placed.position.0, 1920.0 + 8.0);
    }

    #[test]
    fn a_popup_larger_than_the_work_area_is_capped_to_it() {
        let small = rect(0.0, 0.0, 800.0, 600.0);
        let anchor = rect(200.0, 500.0, 400.0, 64.0);
        let placed = above().place(anchor, (1200.0, 900.0), &[small]);
        assert_eq!(placed.size, (784.0, 584.0));
        assert_eq!(placed.position, (8.0, 8.0));
    }

    #[test]
    fn a_margin_the_work_area_cannot_afford_gives_way() {
        let sliver = rect(0.0, 0.0, 10.0, 10.0);
        let placed =
            above()
                .margin(40.0)
                .place(rect(0.0, 0.0, 4.0, 4.0), (100.0, 100.0), &[sliver]);
        assert_eq!(placed.size, (1.0, 1.0));
        assert_eq!(placed.position, (5.0, 5.0));
    }

    #[test]
    fn without_a_work_area_the_request_passes_through() {
        let anchor = rect(600.0, 20.0, 720.0, 64.0);
        let placed = above().place(anchor, (360.0, 280.0), &[]);
        assert_eq!(placed.side, PopoverPlacement::Top);
        assert_eq!(placed.size, (360.0, 280.0));
        assert_eq!(placed.position, (780.0, 20.0 - 8.0 - 280.0));
    }

    #[test]
    fn non_finite_inputs_do_not_poison_the_frame() {
        let anchor = rect(600.0, 800.0, 720.0, 64.0);
        let placed =
            above()
                .gap(f64::NAN)
                .margin(f64::INFINITY)
                .place(anchor, (f64::NAN, 280.0), &[MAIN]);
        assert!(placed.position.0.is_finite() && placed.position.1.is_finite());
        assert!(placed.size.0 >= 1.0 && placed.size.1 >= 1.0);
    }
}
