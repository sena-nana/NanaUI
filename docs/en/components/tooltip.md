# Tooltip

`Tooltip` is a small piece of explanation that follows the pointer or is anchored next to its trigger. Its accessibility role is tooltip, and its label is the text it shows.

## How it works

The control projects application data, host textures, or theme tokens. The application still owns domain state; interaction events express user intent.

```mermaid
flowchart LR
  Data["Application data / host texture"] --> Widget["Tooltip"]
  Theme["Theme tokens"] --> Widget
  Widget --> Node["UiWorld node"] --> Scene["UiScene"]
  Widget -->|"action or request"| App["Application decides whether to act"]
```

## Basic usage

`Tooltip::new(label)` uses the defaults of `nana_ui::TooltipConfig`: placement `FollowCursor`, a 350 ms delay, max width 280. `Tooltip::with_config(label, config)` swaps in another configuration.

The control table has no `<Tooltip>`.

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::Tooltip;
use nana_ui::{TooltipConfig, TooltipPlacement};

view! {
    <Widget
        of={Tooltip::with_config(
            "Save the current file",
            TooltipConfig {
                placement: TooltipPlacement::Top,
                ..TooltipConfig::default()
            },
        )}
    />
}
```

```rust rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::Tooltip;
use nana_ui::{TooltipConfig, TooltipPlacement};

widget(Tooltip::with_config(
    "Save the current file",
    TooltipConfig {
        placement: TooltipPlacement::Top,
        ..TooltipConfig::default()
    },
))
```

:::

`IconButton::with_tooltip` attaches a tooltip to a button with this default configuration. To change the delay or max width, build your own `TooltipConfig` and hand it to the control that shows it.

Charts also use ordinary tooltip nodes internally; they close on leave, unmount, or parking.

## Placement and surface

`placement` can also be `Top`, `Right`, `Bottom`, or `Left`. Directional placements anchor on the trigger and flip to the opposite side only when the preferred side does not fit.

`FollowCursor` sits above the pointer, goes below it when there is no room above, and is then pulled into the viewport. When neither fits (a window the height of a toolbar) it stands to the left of the pointer, or to the right when the left has no room, instead of covering the pointer.

`gap`, `viewport_padding`, and `max_width` control the spacing, viewport margin, and max width. The surface is fixed-positioned, with background `Surface` and border `BorderSoft`; font size and padding come from constants in `TooltipConfig`.

`.style` replaces the whole node style; builder calls that depend on other properties must come after it.

## Pointer and keyboard

A tooltip takes no pointer input: hit testing passes through it to the node underneath. Pulled into a small window it can end up over its own trigger; the hover still belongs to the trigger, so the tooltip does not blink. This holds after `.style` replaces the style too: `pointer_events` is written back to `None`.

A trigger shows no tooltip while the surface it opened is open. A trigger is the content drawn in the `.trigger(view)` of a `Popover` or an `ActionMenu`, such as an `IconButton` with a tooltip. A tooltip that is showing, or still waiting out its delay, when the surface opens is put away; after the surface closes, the delay starts again the next time the pointer enters. Items inside the panel are not affected. A tooltip pinned by a press (a settings row's help button) is not affected.

Escape hides a tooltip that is showing. One that only followed the hover does not keep the key: the same press goes on to the overlay underneath, to an open `Popover`, then to editors and the application's own key handling. A tooltip pinned by a press is closed by Escape and consumes it.

A pinned tooltip also closes on a press anywhere outside its target and itself, and when the user scrolls a container its target is in; a press on the target is left to the target, which toggles it.

## Text cut short

When the single-line text of a `ListItem`, `SidebarRow`, or `Button` does not fit, the control gives the whole of it in a tooltip without the application configuring one. What is drawn decides: single-line text the control draws, or that its children taking no pointer draw, counts when it is truncated or left out entirely; when all of it fits, no tooltip shows. Another control behaves the same once its `WidgetVisual::role()` carries `VisualRole::TELLS_CUT_TEXT`.

- With a tooltip from the application, its text comes first, then each full text it does not already mention, a line each, under the application's configuration. Without one, the default configuration applies, with a 350 ms delay.
- Disabled and read-only controls that take no pointer tell their text too. Only the tooltip looks for them: clicks, scrolling, dragging, the cursor, and hover still belong to the node underneath. While a control is disabled the application's own tooltip stays hidden as before, and only the full text and the [reason it is unavailable](#why-a-control-is-unavailable) show. Content with `pointer-events: none` or `inert` has no tooltip.
- When keyboard focus shows on the control, the tooltip appears after the same delay, above the control rather than over it, and leaves when focus moves on or on Escape. With nothing cut, the application's tooltip still follows the pointer only.
- A disabled control takes no focus; screen readers read the full text from its accessible name.
- There is no matching touch gesture.

Only one shows at a time: when the pointer moves to another control, the tooltip the focus showed is put away.

## Why a control is unavailable

Say why a control is disabled with `.disabled_reason(...)`, on the control or on the container that holds such controls:

:::api

```rust view
view! {
    <Column disabled_reason="Set by your administrator">
        <Text>"Automatic updates"</Text>
        <Switch label="Automatic updates" disabled=true checked=true />
    </Column>
}
```

```rust rust
column()
    .children((
        text("Automatic updates"),
        switch("Automatic updates").disabled(true).checked(true),
    ))
    .disabled_reason("Set by your administrator")
```

:::

- Where the pointer rests inside it with no usable control underneath, a tooltip tells the reason: on a disabled control, and on a row's label and description too. A usable control does not tell it.
- The reason can be bound, beside the condition that disables the controls; empty text is no reason. While the tooltip shows, a changed reason changes its text, and with no reason left it closes.
- When a control and several containers give one, the nearest to the control counts. With text cut short as well, the reason comes first, then the full text.
- It only explains and disables nothing. Clicks, scrolling, and hover still belong to the node underneath, as with text cut short.
- Screen readers hear it after the description of each disabled control. There is no matching touch gesture.

## Properties

| Property | Type | Description |
| --- | --- | --- |
| `label` | — | The text given to `Tooltip::new` or `with_config`; also the accessibility label |
| `placement` | — | Default `FollowCursor`. Can also be `Top`, `Right`, `Bottom`, `Left` |
| `gap` | — | Spacing |
| `viewport_padding` | — | Viewport margin |
| `max_width` | — | Max width. The `Tooltip::new` default is 280 |
| Delay | — | The `Tooltip::new` default is 350 ms |
| `.style` | — | Replaces the whole node style. Builder calls that depend on other properties must come after it. `pointer_events` is always `None` |

## Events

No events.

## Slots

No slots. The displayed text is `label`.

## See also

[Overview](index.md) · [Controls](../reference/components.md)
