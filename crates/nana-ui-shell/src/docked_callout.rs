//! A guide card docked in a corner of a safe area, with beacons that follow
//! what it points at.
//!
//! Unlike an [`AnchoredCallout`](crate::AnchoredCallout), which hangs off its
//! anchor and moves with it, a docked callout rests in one of the four
//! corners of a safe area and holds that corner while one step lasts: the
//! only thing that follows the target is the beacon ring around it. This
//! module is the headless policy for that card:
//!
//! - [`CornerDock`] chooses the corner: the first preferred corner where the
//!   whole card keeps clear of every *keep-clear* rect (what the step points
//!   at, open panels, where the step's panel will open), else where the
//!   capsule fits.
//! - [`DockedCallout`] keeps the choice for a step: within one step key the
//!   card moves only when even the capsule is covered; it gives way as a
//!   capsule while the step's panel is open or no corner fits the whole card,
//!   remembers the user's whole/capsule toggle until the reason changes, and
//!   lets the scrim around the beacons go for good once the panel has opened.
//! - The card and beacon slides on a step change are FLIP bookkeeping: the
//!   card records where it was drawn, waits for the next layout to place it,
//!   and then reports the inverted offset ([`CardSlide`]); beacons slide from
//!   their last rect ([`BeaconSlide`]).
//!
//! The application owns the steps, what each step prefers and keeps clear
//! of, the card's content, its nodes and the motion that plays a slide.

use std::time::Duration;

use nana_ui_runtime::LayoutBox;

/// Room kept between a docked card and anything it must leave clear.
pub const DOCK_CLEARANCE: f32 = nana_ui_core::space::MD;

/// A corner of a [`CornerDock`]'s area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DockCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl DockCorner {
    /// Every corner, in the order a pick falls back through them.
    pub const ALL: [Self; 4] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    pub const fn is_right(self) -> bool {
        matches!(self, Self::TopRight | Self::BottomRight)
    }

    pub const fn is_bottom(self) -> bool {
        matches!(self, Self::BottomLeft | Self::BottomRight)
    }
}

/// How a docked card rests: in which corner, and whether no corner has room
/// for the whole card so it shows as a capsule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockPick {
    pub corner: DockCorner,
    pub squeezed: bool,
}

/// The area a card docks in, and the clearance it keeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerDock {
    /// The safe area, in the coordinates of the keep-clear rects.
    pub area: LayoutBox,
    /// Room kept between the card and each keep-clear rect.
    pub clearance: f32,
}

impl CornerDock {
    pub const fn new(area: LayoutBox) -> Self {
        Self {
            area,
            clearance: DOCK_CLEARANCE,
        }
    }

    pub const fn clearance(mut self, clearance: f32) -> Self {
        self.clearance = clearance;
        self
    }

    /// The box of a card of `size` resting in `corner`, anchored by that
    /// corner's own edges (and never past the area's top-left edges).
    pub fn rect(&self, corner: DockCorner, size: [f32; 2]) -> LayoutBox {
        let LayoutBox {
            x: ax,
            y: ay,
            width: aw,
            height: ah,
        } = self.area;
        let [width, height] = size;
        let x = if corner.is_right() {
            (ax + aw - width).max(ax)
        } else {
            ax
        };
        let y = if corner.is_bottom() {
            (ay + ah - height).max(ay)
        } else {
            ay
        };
        LayoutBox {
            x,
            y,
            width,
            height,
        }
    }

    /// Whether `a` comes within the clearance of `b`. An empty `b` crowds
    /// nothing.
    pub fn crowds(&self, a: LayoutBox, b: LayoutBox) -> bool {
        if b.width <= 0.0 || b.height <= 0.0 {
            return false;
        }
        let c = self.clearance;
        a.x < b.x + b.width + c
            && b.x < a.x + a.width + c
            && a.y < b.y + b.height + c
            && b.y < a.y + a.height + c
    }

    fn clear_of(&self, rect: LayoutBox, keep_clear: &[LayoutBox]) -> bool {
        !keep_clear.iter().any(|&other| self.crowds(rect, other))
    }

    /// The first corner in `preferred` (then the rest, in [`DockCorner::ALL`]
    /// order) where a card of `size` keeps clear of every rect in
    /// `keep_clear`.
    pub fn free_corner(
        &self,
        size: [f32; 2],
        preferred: &[DockCorner],
        keep_clear: &[LayoutBox],
    ) -> Option<DockCorner> {
        preferred
            .iter()
            .copied()
            .chain(DockCorner::ALL)
            .find(|&corner| self.clear_of(self.rect(corner, size), keep_clear))
    }

    /// The whole `card` where it fits, else the `capsule` where that fits,
    /// else the capsule in the first preferred corner.
    pub fn pick(
        &self,
        card: [f32; 2],
        capsule: [f32; 2],
        preferred: &[DockCorner],
        keep_clear: &[LayoutBox],
    ) -> DockPick {
        if let Some(corner) = self.free_corner(card, preferred, keep_clear) {
            return DockPick {
                corner,
                squeezed: false,
            };
        }
        let corner = self
            .free_corner(capsule, preferred, keep_clear)
            .or_else(|| preferred.first().copied())
            .unwrap_or(DockCorner::TopLeft);
        DockPick {
            corner,
            squeezed: true,
        }
    }

    /// Within a step the corner holds: the card moves only when even its
    /// capsule in `current` crowds a keep-clear rect, and then only to
    /// another corner where the capsule is clear.
    pub fn must_move(
        &self,
        current: DockCorner,
        capsule: [f32; 2],
        preferred: &[DockCorner],
        keep_clear: &[LayoutBox],
    ) -> Option<DockCorner> {
        if self.clear_of(self.rect(current, capsule), keep_clear) {
            return None;
        }
        self.free_corner(capsule, preferred, keep_clear)
            .filter(|&corner| corner != current)
    }
}

/// One frame's input to a [`DockedCallout`].
#[derive(Clone, Copy, Debug)]
pub struct DockedCalloutStep<'a> {
    /// The step being shown; a new key picks the corner again and slides.
    pub step: u64,
    /// Where the card docks.
    pub dock: CornerDock,
    /// The whole card's size (its last laid-out height, or an estimate).
    pub card: [f32; 2],
    /// The card's size as a capsule.
    pub capsule: [f32; 2],
    /// Corners in the order this step prefers them.
    pub preferred: &'a [DockCorner],
    /// What the card must not cover: the target, open panels, and where the
    /// step's panel will open.
    pub keep_clear: &'a [LayoutBox],
    /// The step's own panel is open: the card gives way as a capsule, and the
    /// scrim does not come back for this step.
    pub panel_open: bool,
    /// The step asks for a scrim around its beacons.
    pub scrim: bool,
    /// Whether this card ever gives way as a capsule (`false` for a card
    /// that only marks a break between sections).
    pub may_give_way: bool,
}

/// How a [`DockedCallout`] shows this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockedCalloutFrame {
    /// The corner the card rests in.
    pub corner: DockCorner,
    /// Show the card as a capsule.
    pub compact: bool,
    /// The card has given way but the user expanded it: offer to collapse.
    pub can_collapse: bool,
    /// Show the scrim around the beacons.
    pub scrim: bool,
    /// The step key changed since the last frame.
    pub new_step: bool,
    /// The card should slide to its corner (a new step, or a forced move);
    /// a resize alone re-anchors it without sliding.
    pub slide: bool,
}

/// How the card should move once it has been laid out in its new place, as
/// an offset from that place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CardSlide {
    /// Slide from where it was drawn before, `dx`/`dy` from its new box.
    From { dx: f32, dy: f32 },
    /// It is drawn where it was: settle in place.
    Settle,
    /// It was not drawn before: enter.
    Enter,
    /// It has no laid-out box (hidden meanwhile): drop any motion.
    Lost,
}

/// How a beacon reaches its new rect on a step change, as an offset from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BeaconSlide {
    /// Slide from the beacon's last rect, `dx`/`dy` from its new one.
    From { dx: f32, dy: f32 },
    /// There was no beacon at this index before: appear.
    Appear,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Hold {
    step: u64,
    area: LayoutBox,
    corner: DockCorner,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct PendingSlide {
    from: Option<LayoutBox>,
    since: Duration,
}

/// Movement under this many logical px counts as staying in place.
const SLIDE_EPSILON: f32 = 0.5;

fn snap(v: f32) -> f32 {
    (v * 2.0).round() * 0.5
}

fn snap_box(b: LayoutBox) -> LayoutBox {
    LayoutBox {
        x: snap(b.x),
        y: snap(b.y),
        width: snap(b.width),
        height: snap(b.height),
    }
}

/// The docked card's state across frames; see the [module docs](self).
#[derive(Clone, Debug, Default)]
pub struct DockedCallout {
    step: Option<u64>,
    hold: Option<Hold>,
    toggled: bool,
    gave_way: bool,
    scrim_spent: bool,
    pending: Option<PendingSlide>,
    beacons: Vec<Option<LayoutBox>>,
}

impl DockedCallout {
    pub fn new() -> Self {
        Self::default()
    }

    /// Flips the card between whole and capsule while the step lasts and the
    /// reason it gave way (or did not) holds.
    pub fn toggle(&mut self) {
        self.toggled = !self.toggled;
    }

    /// The step shown last, if any.
    pub fn step(&self) -> Option<u64> {
        self.step
    }

    /// Advances to `input` and returns how the card shows.
    pub fn update(&mut self, input: DockedCalloutStep<'_>) -> DockedCalloutFrame {
        let new_step = self.enter_step(input.step, input.panel_open);
        // Half-pixel jitter in the area is not a resize.
        let area = snap_box(input.dock.area);
        let dock = input.dock;
        let held = self.hold.filter(|h| h.step == input.step && h.area == area);
        let corner = match held {
            Some(h) => dock
                .must_move(h.corner, input.capsule, input.preferred, input.keep_clear)
                .unwrap_or(h.corner),
            None => {
                dock.pick(input.card, input.capsule, input.preferred, input.keep_clear)
                    .corner
            }
        };
        let resized = !new_step
            && self
                .hold
                .is_some_and(|h| h.step == input.step && h.area != area);
        let slide = !resized && (new_step || self.hold.map(|h| h.corner) != Some(corner));
        self.hold = Some(Hold {
            step: input.step,
            area,
            corner,
        });

        let squeezed = !dock.clear_of(dock.rect(corner, input.card), input.keep_clear);
        let gives_way = input.may_give_way && (input.panel_open || squeezed);
        if gives_way != self.gave_way {
            self.toggled = false;
            self.gave_way = gives_way;
        }
        let compact = input.may_give_way && gives_way != self.toggled;
        DockedCalloutFrame {
            corner,
            compact,
            can_collapse: gives_way && !compact,
            scrim: input.scrim && !self.scrim_spent,
            new_step,
            slide,
        }
    }

    /// Records a frame where the card is not docked (the step shows some
    /// other surface). Returns whether the step key changed.
    pub fn undocked(&mut self, step: u64, panel_open: bool) -> bool {
        self.hold = None;
        self.enter_step(step, panel_open)
    }

    fn enter_step(&mut self, step: u64, panel_open: bool) -> bool {
        let new_step = self.step != Some(step);
        if new_step {
            self.toggled = false;
            self.scrim_spent = false;
        }
        if panel_open {
            self.scrim_spent = true;
        }
        self.step = Some(step);
        new_step
    }

    /// Starts a card slide (First): the card was drawn at `from` (`None`
    /// when it was not shown) at animation time `now`, and has just been
    /// moved. Keep it invisible until [`Self::take_card_slide`] reports how
    /// to slide; layout places it in a later frame.
    pub fn begin_card_slide(&mut self, from: Option<LayoutBox>, now: Duration) {
        self.pending = Some(PendingSlide { from, since: now });
    }

    /// Whether a card slide is waiting for layout.
    pub fn card_slide_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Once a frame after [`Self::begin_card_slide`] has passed, takes the
    /// pending slide given where the card is now laid out (Last), and returns
    /// the inverted offset to play from. `None` while nothing is pending or
    /// layout has not run since.
    pub fn take_card_slide(
        &mut self,
        now: Duration,
        laid_out: impl FnOnce() -> Option<LayoutBox>,
    ) -> Option<CardSlide> {
        let pending = self.pending?;
        if now <= pending.since {
            return None;
        }
        self.pending = None;
        let Some(to) = laid_out() else {
            return Some(CardSlide::Lost);
        };
        Some(match pending.from {
            Some(from)
                if (from.x - to.x).abs() > SLIDE_EPSILON
                    || (from.y - to.y).abs() > SLIDE_EPSILON =>
            {
                CardSlide::From {
                    dx: from.x - to.x,
                    dy: from.y - to.y,
                }
            }
            Some(_) => CardSlide::Settle,
            None => CardSlide::Enter,
        })
    }

    /// Places the beacons at `rects` and, on a `new_step`, returns how each
    /// present one reaches its rect: from its last rect at the same index, or
    /// appearing. Between steps beacons follow their targets without sliding.
    pub fn place_beacons<const N: usize>(
        &mut self,
        rects: [Option<LayoutBox>; N],
        new_step: bool,
    ) -> [Option<BeaconSlide>; N] {
        if self.beacons.len() < N {
            self.beacons.resize(N, None);
        }
        std::array::from_fn(|index| {
            let to = rects[index];
            let from = std::mem::replace(&mut self.beacons[index], to);
            let to = to.filter(|_| new_step)?;
            Some(match from {
                Some(from) => BeaconSlide::From {
                    dx: from.x - to.x,
                    dy: from.y - to.y,
                },
                None => BeaconSlide::Appear,
            })
        })
    }

    /// Forgets everything: the card was hidden.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: LayoutBox = LayoutBox {
        x: 12.0,
        y: 48.0,
        width: 1256.0,
        height: 680.0,
    };
    const CARD: [f32; 2] = [328.0, 246.0];
    const CAPSULE: [f32; 2] = [328.0, 44.0];

    fn bx(x: f32, y: f32, width: f32, height: f32) -> LayoutBox {
        LayoutBox {
            x,
            y,
            width,
            height,
        }
    }

    fn dock() -> CornerDock {
        CornerDock::new(AREA)
    }

    fn step<'a>(
        step: u64,
        preferred: &'a [DockCorner],
        keep_clear: &'a [LayoutBox],
    ) -> DockedCalloutStep<'a> {
        DockedCalloutStep {
            step,
            dock: dock(),
            card: CARD,
            capsule: CAPSULE,
            preferred,
            keep_clear,
            panel_open: false,
            scrim: true,
            may_give_way: true,
        }
    }

    #[test]
    fn corners_anchor_by_their_own_edges() {
        assert_eq!(
            dock().rect(DockCorner::TopLeft, CARD),
            bx(12.0, 48.0, 328.0, 246.0)
        );
        assert_eq!(
            dock().rect(DockCorner::BottomRight, CARD),
            bx(940.0, 482.0, 328.0, 246.0)
        );
    }

    #[test]
    fn the_preferred_corner_wins_when_it_is_clear() {
        let pick = dock().pick(CARD, CAPSULE, &[DockCorner::TopRight], &[]);
        assert_eq!(pick.corner, DockCorner::TopRight);
        assert!(!pick.squeezed);
    }

    #[test]
    fn the_card_leaves_the_corner_a_panel_will_open_in() {
        // A column on the right and a band along the bottom.
        let keep_clear = [bx(920.0, 48.0, 348.0, 680.0), bx(0.0, 640.0, 1280.0, 160.0)];
        let pick = dock().pick(
            CARD,
            CAPSULE,
            &[DockCorner::TopRight, DockCorner::BottomLeft],
            &keep_clear,
        );
        assert_eq!(pick.corner, DockCorner::TopLeft);
        assert!(!pick.squeezed);
    }

    #[test]
    fn with_no_room_anywhere_the_card_is_a_capsule_in_the_first_preferred_corner() {
        let pick = dock().pick(CARD, CAPSULE, &[DockCorner::BottomLeft], &[AREA]);
        assert_eq!(pick.corner, DockCorner::BottomLeft);
        assert!(pick.squeezed);
    }

    #[test]
    fn a_corner_holds_until_even_the_capsule_is_covered() {
        let near = [bx(12.0, 150.0, 300.0, 200.0)];
        assert_eq!(
            dock().must_move(DockCorner::TopLeft, CAPSULE, &[], &near),
            None
        );
        let over = [bx(12.0, 48.0, 300.0, 200.0)];
        assert_eq!(
            dock().must_move(DockCorner::TopLeft, CAPSULE, &[DockCorner::TopLeft], &over),
            Some(DockCorner::TopRight)
        );
    }

    #[test]
    fn within_a_step_the_card_holds_its_corner_and_gives_way_as_a_capsule() {
        let mut callout = DockedCallout::new();
        let preferred = [DockCorner::TopLeft];
        let first = callout.update(step(1, &preferred, &[]));
        assert_eq!(first.corner, DockCorner::TopLeft);
        assert!(first.new_step && first.slide && first.scrim && !first.compact);

        // A panel opens below the capsule: the corner holds, the card gives way.
        let panel = [bx(12.0, 150.0, 300.0, 200.0)];
        let mut open = step(1, &preferred, &panel);
        open.panel_open = true;
        let frame = callout.update(open);
        assert_eq!(frame.corner, DockCorner::TopLeft);
        assert!(frame.compact && !frame.slide && !frame.new_step && !frame.scrim);

        // The user expands it; it stays expanded while the reason holds.
        callout.toggle();
        let frame = callout.update(open);
        assert!(!frame.compact && frame.can_collapse);

        // The panel closes: the toggle is dropped and the scrim stays gone.
        let frame = callout.update(step(1, &preferred, &[]));
        assert!(!frame.compact && !frame.can_collapse && !frame.scrim);

        // A new step picks again, slides, and may scrim again.
        let frame = callout.update(step(2, &[DockCorner::BottomRight], &[]));
        assert_eq!(frame.corner, DockCorner::BottomRight);
        assert!(frame.new_step && frame.slide && frame.scrim);
    }

    #[test]
    fn a_covered_capsule_moves_and_slides_but_a_resize_does_not_slide() {
        let mut callout = DockedCallout::new();
        let preferred = [DockCorner::TopLeft];
        callout.update(step(1, &preferred, &[]));
        let over = [bx(12.0, 48.0, 300.0, 200.0)];
        let frame = callout.update(step(1, &preferred, &over));
        assert_eq!(frame.corner, DockCorner::TopRight);
        assert!(frame.slide);

        let mut resized = step(1, &preferred, &[]);
        resized.dock = CornerDock::new(bx(12.0, 48.0, 900.0, 600.0));
        let frame = callout.update(resized);
        assert!(!frame.slide);
    }

    #[test]
    fn a_section_break_never_gives_way() {
        let mut callout = DockedCallout::new();
        let mut input = step(1, &[], &[AREA]);
        input.may_give_way = false;
        input.panel_open = true;
        let frame = callout.update(input);
        assert!(!frame.compact && !frame.can_collapse);
    }

    #[test]
    fn the_card_slide_waits_for_a_later_frame_and_inverts_the_move() {
        let mut callout = DockedCallout::new();
        let t0 = Duration::from_millis(100);
        callout.begin_card_slide(Some(bx(12.0, 48.0, 328.0, 246.0)), t0);
        assert!(callout.card_slide_pending());
        assert_eq!(callout.take_card_slide(t0, || unreachable!()), None);
        let slide = callout.take_card_slide(t0 + Duration::from_millis(16), || {
            Some(bx(940.0, 48.0, 328.0, 246.0))
        });
        assert_eq!(
            slide,
            Some(CardSlide::From {
                dx: -928.0,
                dy: 0.0
            })
        );
        assert!(!callout.card_slide_pending());

        callout.begin_card_slide(None, t0);
        assert_eq!(
            callout.take_card_slide(t0 + Duration::from_millis(16), || Some(AREA)),
            Some(CardSlide::Enter)
        );
        callout.begin_card_slide(Some(AREA), t0);
        assert_eq!(
            callout.take_card_slide(t0 + Duration::from_millis(16), || Some(AREA)),
            Some(CardSlide::Settle)
        );
        callout.begin_card_slide(Some(AREA), t0);
        assert_eq!(
            callout.take_card_slide(t0 + Duration::from_millis(16), || None),
            Some(CardSlide::Lost)
        );
    }

    #[test]
    fn beacons_slide_from_their_last_rect_only_on_a_new_step() {
        let mut callout = DockedCallout::new();
        let a = bx(100.0, 100.0, 40.0, 40.0);
        let b = bx(300.0, 200.0, 40.0, 40.0);
        assert_eq!(
            callout.place_beacons([Some(a), None], true),
            [Some(BeaconSlide::Appear), None]
        );
        // Following the target within a step does not slide.
        assert_eq!(callout.place_beacons([Some(b), None], false), [None, None]);
        assert_eq!(
            callout.place_beacons([Some(a), Some(b)], true),
            [
                Some(BeaconSlide::From {
                    dx: 200.0,
                    dy: 100.0
                }),
                Some(BeaconSlide::Appear)
            ]
        );
    }
}
