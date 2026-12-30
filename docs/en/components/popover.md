# Popover

`Popover` is a surface anchored to its own trigger. Press, focus, Enter, Space and the panel anchor are all this trigger. It toggles `open` itself and does not use `activate_overlay`.

There is no `<Popover>` in the control table.

## How it works

OverlayHost owns placement, stacking, dismissal, and focus return. The application owns open state and business content.

```mermaid
flowchart LR
  App["Application open state"] --> Widget["Popover"]
  Widget --> Host["OverlayHost"]
  Trigger["Trigger / close request"] --> Widget
  Host --> Focus["Modal stack and focus return"]
  Host --> Scene["UiScene document order"]
  Widget -->|"select / close / action"| App
```

## Basic usage

`Popover::new()` has empty trigger text, opens below, and is center-aligned.

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::{ActionMenuItem, Popover};

view! {
    <Widget of={Popover::new().trigger("More")}>
        <Widget of={ActionMenuItem::new("Copy")} />
    </Widget>
}
```

```rust rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::{ActionMenuItem, Popover};

widget(Popover::new().trigger("More")).children(widget(ActionMenuItem::new("Copy")))
```

:::

## Trigger

`.trigger(text)` writes the accessible name and is also the text a plain-text trigger shows.

`.trigger_icon(icon, label)` draws a 28×28 square button with the icon centered inside it, and `label` is the accessible name. The icon is the `LeadingContent` part published by layout (#205); changing `trigger_icon_size` publishes it again, and painting reads only this box.

`.bare_trigger(true)` removes the background and outline in the resting state. Hover, press and open still add a wash. When you do not pass it, the light background and outline stay. `ActionMenu` forwards it as well.

`.bare_surface(true)` omits the popup card's own fill, border, and shadow while keeping the items and the hover bridge across the trigger gap; child items can then float directly over the scene as independent capsules. The trigger's appearance is unaffected.

Do not put bare symbols into a text trigger.

For "icon + text + count", use the view's `.trigger(view)`, which corresponds to `Popover::trigger_content`.

That content is the trigger's own child node; it shows even while the panel is closed and does not count as a panel item.

Put display only inside it; do not place pressable controls there.

The trigger's width shrinks to its content, and the cross-axis alignment is decided by the parent: it is vertically centered in a centered horizontal toolbar, and inside a vertical container with the default stretch it does not fill the whole row either.

`.trigger_style(style)` changes the trigger's style. Fields written in `style` overlay the trigger's original style and fields not written stay as they were: writing only a width still lets hover and press change color, and the open look, `compact_trigger` tightening to the content, and the background removal of `bare_trigger` all remain. When you write a corner radius (`layout.border_radius` or per-corner `layout.paint.border_radii`) it is drawn as written instead of the theme's small radius; when you write `layout.height` the control height steps no longer apply; when you write horizontal or vertical padding the control padding steps no longer apply, and a text trigger's label is drawn inside your padding too (the label is the `TextContent` part published by layout, spanning the trigger minus the horizontal padding across and the whole trigger down, with measurement, shaping and painting reading the same box; painting used to always use the control step padding, so a smaller padding left the label too far right and squeezed narrow). This applies only to the trigger; the panel's width and padding are still set by `.width` and `.padding`. `ActionMenu` forwards it as well.

```rust
let mut round = NodeStyle::default();
let layout = round.layout_mut();
layout.width = Some(LengthSpec::Px(36.0));
layout.height = Some(LengthSpec::Px(36.0));
layout.border_radius = Some(18.0);
Popover::new().trigger_icon(Icon::Add, "More").trigger_style(round)
```

## Placement

`.placement` takes a `nana_ui::runtime::PopoverPlacement`: `Top`, `Bottom`, `Left`, `Right`, `Bottom` by default.

`.alignment` takes a `PopoverAlignment`.

When the preferred side does not fit and the opposite side does, it flips to the opposite side and is then pulled into the viewport. If neither side can fit the full panel, layout chooses the roomier side and caps the panel to the available viewport while wrapping body content in a framework-managed vertical scroll area (wheel events do not leak to background scroll views; reopening or replacing a level resets scroll to the top).

`.viewport_inset(px)` keeps a minimum safe distance from every viewport edge after that clamp; negative and non-finite values read as 0, and the default is 0. `ActionMenu` forwards it as well.

After it opens, scrolling the page leaves the popup where it was until the next layout.

The surface is viewport-fixed and defaults to `.overlay_mount(OverlayMount::NearestModal)`: when triggered inside normal page content or a scroll view (including one with `edge_fade`), the floating overlay mounts at the root above ancestor opacity, filters, blend modes, compositor fades, scroll edge fades, and overflow clips; when triggered inside a modal (`Dialog`, `ConfirmDialog`, or `Drawer`), it mounts onto the nearest enclosing modal so it escapes inner scroll fades and containers inside the modal while still staying scoped beneath higher modals. Pass `OverlayMount::TopLayer` to rise above all modals, or `OverlayMount::Inline` to stay in the ancestor visual chain. The in-flow trigger always stays in document order and inherits ancestor effects.

## Closing

When the panel closes because of the trigger, Escape, a click outside, or your writing `open` as `false`, focus returns to the trigger if it was still on a panel item. The same holds when the panel's content is taken away with it by a `when(..)`.

`.close_on_escape` and `.close_on_outside` are both on by default.

`.toggle_on_activate(false)` stops trigger activation from toggling `open`: a hover-submenu trigger can run its primary action on click and close the currently open hover menu without immediately reopening while the pointer remains there. The default is `true`.

While the panel is open, the trigger (including a button with a tooltip inside `.trigger(view)`) shows no tooltip of its own, and a hover tooltip showing elsewhere does not take Escape first: one press closes the panel. See [Tooltip](/components/tooltip#pointer-and-keyboard).

## Size

`.width` has a minimum width, and `.gap` and `.padding` collapse to 0 when below 0.

## Anchor

There is no "use an arbitrary node as the anchor" path; the anchor is the trigger itself.

## Leaving the window

A `Popover` panel is drawn inside the client area of its trigger's window; when it does not fit it flips and is pulled into the viewport, and it never crosses the window edge. When the window itself is smaller than the panel (an input bar, a small edge-docked window), use an [anchored popup window](/reference/window#anchored-popup-windows) instead: the panel is an auxiliary top-level window that the host flips and clamps against the display work area and keeps attached to its owner.

| | `Popover` | Anchored popup window |
| --- | --- | --- |
| Reach | The viewport of the trigger's window | The whole display work area |
| Cost | One node in the same tree | A native window with its own surface and document |
| Open state | The component's own `open` | Owned by the application; the host reports a dismissal with `PopupDismissed` |
| Focus | Panel items sit in the same window's focus chain | Another window; `focus_on_show(false)` keeps it from taking focus |
| Animation and composition | Same frame as the window content | Each window presents its own frames |
| Platforms | All | Wayland cannot position it; see the window reference |

Use `Popover` whenever the panel fits inside the window.

## Properties

| Property | Type | Description |
| --- | --- | --- |
| `.trigger` | — | Writes the accessible name, and the text a plain-text trigger shows. `new()` has empty trigger text |
| `.trigger_icon` | — | `(icon, label)` draws a 28×28 square button with the icon centered; `label` is the accessible name |
| `.bare_trigger` | — | `true` removes the background and outline in the resting state. Hover, press and open still add a wash. When not passed, the light background and outline stay |
| `.trigger_style` | `NodeStyle` | Overlays the trigger's original style, replacing only the fields written; hover, press and size tightening are kept, and a written radius is drawn as written. `None` by default |
| `.trigger_icon_size` | `f32` | Glyph edge length (logical pixels) of an icon trigger, so it matches neighbouring tools set through `IconButton::icon_size`; the trigger's box does not change. `None` by default, which uses the standard glyph size |
| `.placement` | `nana_ui::runtime::PopoverPlacement` | `Top`, `Bottom`, `Left`, `Right`, `Bottom` by default. `new()` opens below |
| `.alignment` | `PopoverAlignment` | `new()` is center-aligned |
| `open` | — | Toggled by the control itself. Writing `false` closes it |
| `.close_on_escape` | — | On by default |
| `.close_on_outside` | — | On by default |
| `.toggle_on_activate` | `bool` | Whether trigger activation toggles `open`; `true` by default, `false` for a hover-submenu trigger whose click runs a primary action |
| `.bare_surface` | `bool` | `true` omits the popup card's own fill, border, and shadow while keeping items and the hover bridge; `false` by default |
| `.viewport_inset` | `f32` | Minimum distance from every viewport edge after clamping; negative, NaN, and infinite values read as 0, default 0. `ActionMenu` forwards it as well |
| `.width` | — | Has a minimum width |
| `.gap` | — | Collapses to 0 when below 0 |
| `.padding` | — | Collapses to 0 when below 0 |
| `.overlay_mount` | `OverlayMount` | Visual mount scope of the overlay: `NearestModal` by default (root on a normal page, nearest enclosing modal inside a dialog); `TopLayer` above all modals; `Inline` inheriting ancestor effects |
| `.hover_open_delay` | `Option<Duration>` | Optional hover-intent dwell (`None` by default, click-only); when `Some(delay)`, hovering for `delay` opens the surface with `HoverCard`-style gap bridging while preserving click-toggle, Escape, and outside-click dismissal |
| `.hover_close_delay` | `Duration` | Grace period after the pointer leaves both trigger and surface before a hover-opened popover closes |
| `.hover_suppressed` | `bool` | Temporarily suppresses hover-intent opening (e.g. during drags or fast pointer sweeps) without disabling click activation; bindable in views via `.hover_suppressed(..)` |
| `.hover_flick_velocity` | `Option<f32>` | Optional pointer speed threshold (`px/s`) above which hover-intent opening is suppressed so fast pointer flicks do not accidentally open the surface |
| `bare_surface` / `bare_trigger` / `toggle_on_activate` | `bool` | Remove resting panel surface chrome, remove resting trigger chrome, or control click-toggle behavior; also exposed on `view::popover()` and `fields::popover::*` |

## Events

The events are `PopoverToggled` and `PopoverClosed`.

| Event | Payload | Description |
| --- | --- | --- |
| `PopoverToggled` | — | An event of this page |
| `PopoverClosed` | — | An event of this page |

## Slots

`.children` are the items inside the panel.

| Slot | Description |
| --- | --- |
| `.children` | The items inside the panel |
| `.trigger(view)` | Corresponds to `Popover::trigger_content`. The trigger's own child node; it shows even while the panel is closed and does not count as a panel item. Put display only inside it; do not place pressable controls there |

You can also construct and bind popovers directly in declarative views via `nana_ui::runtime::view::popover()` and `fields::popover::*`.

## See also

[Overview](/components/) · [Controls](/reference/components)
