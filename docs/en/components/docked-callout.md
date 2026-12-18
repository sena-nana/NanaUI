# DockedCallout

A guide card that rests in one corner of a safe area, plus beacon rings that follow what it points at. Unlike `AnchoredCallout`, which hangs beside its anchor and moves with it, a docked card holds one corner for the whole of a step: targets moving and panels opening or closing never make it jump; only the beacons follow the target.

`DockedCallout` is the headless policy: which corner, when to change corners, when to shrink to a capsule, when the scrim stops coming back, and where the card and beacons slide from on a step change. The card's content, its nodes, the steps and what advances them, which corner each step prefers, where the keep-clear rects come from, and the motion that plays a slide all belong to the application.

## How it works

OverlayHost owns placement, stacking, dismissal, and focus return. The application owns open state and business content.

```mermaid
flowchart LR
  App["Application open state"] --> Widget["DockedCallout"]
  Widget --> Host["OverlayHost"]
  Trigger["Trigger / close request"] --> Widget
  Host --> Focus["Modal stack and focus return"]
  Host --> Scene["UiScene document order"]
  Widget -->|"select / close / action"| App
```

## Choosing a corner

```rust
use nana_ui::runtime::{CornerDock, DockCorner, LayoutBox};

let dock = CornerDock::new(safe_area); // keeps DOCK_CLEARANCE = 8 px by default
let pick = dock.pick(card_size, capsule_size, &[DockCorner::TopRight], &keep_clear);
// pick.corner: the corner the card rests in; pick.squeezed: no corner fits the whole card
```

`CornerDock::pick` walks the preferred corners, then `DockCorner::ALL`, and takes the first where the whole card stays `clearance` away from every keep-clear rect; failing that, the first where the capsule does; failing that, the capsule in the first preferred corner. The card is anchored by its corner's own two edges, so a change of height grows it toward the stage and never moves the corner.

Keep-clear rects are what the card must not cover: what the step points at, the panels already open, and where the step's panel is about to open.

## Within a step

```rust
use nana_ui::runtime::{DockedCallout, DockedCalloutStep};

let mut callout = DockedCallout::new();

let frame = callout.update(DockedCalloutStep {
    step: step_key,           // only a new key picks the corner again
    dock: CornerDock::new(safe_area),
    card: [328.0, measured_card_height],
    capsule: [328.0, 46.0],
    preferred: &[DockCorner::TopRight, DockCorner::BottomLeft],
    keep_clear: &keep_clear,
    panel_open,               // the step's own panel is open
    scrim: true,              // whether the step darkens around its beacons
    may_give_way: true,       // false for a card between sections
});
```

`DockedCalloutFrame` is the result for this frame:

| Field | Meaning |
| --- | --- |
| `corner` | The corner the card rests in |
| `compact` | Show it as a capsule |
| `can_collapse` | The card should give way but the user expanded it: offer to collapse |
| `scrim` | Show the scrim around the beacons |
| `new_step` | The step key differs from the last frame's |
| `slide` | The card should slide to its corner (a new step, or a forced move); a window resize alone re-anchors it without sliding |

Rules:

- **The corner holds.** For the same step key and safe area the corner stays; it changes only when even the capsule would cover a keep-clear rect, and then to another corner where the capsule is clear. A changed safe area (a resize) picks again without sliding.
- **Giving way.** While the step's panel is open, or the corner cannot fit the whole card, the card gives way as a capsule (never when `may_give_way` is `false`).
- **Toggling.** `toggle()` flips between whole card and capsule; the toggle is dropped on a new step or when the reason for giving way changes.
- **The scrim lasts until the panel opens.** Once a step has reported `panel_open`, the scrim does not come back within that step; the next step shows it again per `scrim`.

When a step shows something other than the docked card (a centered dialog, say), call `undocked(step, panel_open)` so the step key and scrim state still advance. Call `reset()` when the guide is hidden.

## Sliding on a step change (FLIP)

The card's new box is unknown until it is laid out in its new place, so a slide takes two frames:

```rust
use nana_ui::runtime::{BeaconSlide, CardSlide};

// This frame: the card has just been moved to its new corner. Record where it
// was drawn (First) and keep it invisible for now.
if frame.slide {
    callout.begin_card_slide(old_box, now); // None when it was not shown
}

// At the start of each later frame: once layout gives the new box (Last), take
// the inverted offset (Invert) and play it with your own motion (Play).
match callout.take_card_slide(now, || laid_out_card_box) {
    Some(CardSlide::From { dx, dy }) => { /* translate from (dx, dy) back to identity */ }
    Some(CardSlide::Settle) => { /* a small settle in place */ }
    Some(CardSlide::Enter) => { /* it was not shown: enter */ }
    Some(CardSlide::Lost) => { /* no laid-out box any more: clear motion */ }
    None => {} // nothing pending, or layout has not run yet
}

// Beacons: report their rects on every placement; slides come back only on a new step.
for (ring, slide) in rings.iter().zip(callout.place_beacons(beacon_rects, frame.new_step)) {
    match slide {
        Some(BeaconSlide::From { dx, dy }) => { /* slide from the last step's beacon at the same index */ }
        Some(BeaconSlide::Appear) => { /* none there before: appear */ }
        None => {}
    }
}
```

An offset under half a logical pixel counts as staying in place. `take_card_slide` never returns at the same animation time as `begin_card_slide`, so the box it reads is the new layout.

## With the other guide parts

- Darken around the beacons with `SpotlightScrim` or the application's own painter; the holes are the beacon rects.
- `CalloutPlatePainter` can draw the card's surface (no pointer with `CalloutSide::None`).
- For a tip that sits against its target and moves with it, use `AnchoredCallout`.

## API

| Name | Description |
| --- | --- |
| `DockCorner` | The four corners; `ALL`, `is_right()`, `is_bottom()` |
| `CornerDock::new(area)` / `.clearance(px)` | The dock area and its clearance |
| `CornerDock::rect` / `crowds` / `free_corner` / `pick` / `must_move` | Pure geometry: a corner's box, crowding, choosing, whether to move |
| `DockedCallout::update(DockedCalloutStep)` | Advances one frame and returns a `DockedCalloutFrame` |
| `DockedCallout::undocked(step, panel_open)` | The docked card is not shown this frame |
| `DockedCallout::toggle()` | Flips between whole card and capsule |
| `DockedCallout::begin_card_slide` / `take_card_slide` / `card_slide_pending` | The card's FLIP |
| `DockedCallout::place_beacons` | Records beacon rects; returns `BeaconSlide`s on a new step |
| `DockedCallout::reset()` | Forgets everything once hidden |
