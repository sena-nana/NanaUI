# Card

`Card` is a surface that takes no interaction. Actions go on controls inside it; the card itself does not act as a button.

There is no `<Card>` in the control table.

## How it works

The control projects application data, host textures, or theme tokens. The application still owns domain state; interaction events express user intent.

```mermaid
flowchart LR
  Data["Application data / host texture"] --> Widget["Card"]
  Theme["Theme tokens"] --> Widget
  Widget --> Node["UiWorld node"] --> Scene["UiScene"]
  Widget -->|"action or request"| App["Application decides whether to act"]
```

## Basic usage

The kind of `Card::new()` is `nana_ui::CardKind::Surface`.

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::Card;
use nana_ui::CardKind;

view! {
    <Widget of={Card::new().title("Project").kind(CardKind::Outlined)}>
        <Text>"main.rs"</Text>
    </Widget>
}
```

```rust rust
use nana_ui::runtime::view::{text, widget};
use nana_ui::runtime::Card;
use nana_ui::CardKind;

widget(Card::new().title("Project").kind(CardKind::Outlined)).children(text("main.rs"))
```

:::

Real operations, such as open and delete, go into buttons among the children.

## Kinds

`.kind` decides the surface:

- `Surface` and `Raised` use the surface color, with no border.
- `Outlined` draws only a border.
- `Flat` has no background and no border.
- `Selected` uses the selected background with a soft border.

When your style already sets background, border, corner radius or padding, the kind does not override them.

## Style

`.title` and `.label` write the same title. The title becomes the accessible name and reserves a title band above the content.

The default corner radius is `RadiusTier::Md` and the padding is the panel step; the values come from the current theme.

`.radius(RadiusTier)` picks another radius tier. `.border(role)` frames the kind's fill in a 1px solid border: `Card::new().border(SemanticColorRole::BorderSoft)` is the surface inside a thin border, which no kind draws alone (`Outlined` has the border and no fill). The two can be written together, and with any kind.

```rust
use nana_ui::runtime::Card;
use nana_ui_core::{RadiusTier, SemanticColorRole};

Card::new()
    .border(SemanticColorRole::BorderSoft)
    .radius(RadiusTier::Lg)
    .padding(0.0)
```

`.padding` switches to the same physical padding on all four sides and clears the panel step.

`.height` fixes the height.

## Loading

`.loading(true)` marks the accessibility state as busy, and the card advances the phase itself.

A loading card is still a surface.

## Painting

`.painter` can custom-draw the appearance.

To keep the built-in card and layer decoration on top, call `cx.draw_default()` in `paint`.

## Accessibility

Without a title the node text is an empty string, and screen readers do not use the title as the name. To name a card without rendering a visible title band, use `.accessible_name(...)` (defaults to `AccessibilityRole::Region`); use `.accessible_role(...)` to choose a specific role such as `AccessibilityRole::Group` or `AccessibilityRole::Region`.

## Properties

| Property | Type | Description |
| --- | --- | --- |
| `Card::new()` | — | Kind is `nana_ui::CardKind::Surface` |
| `.title` | — | Writes the same title as `.label`. The title becomes the accessible name and reserves a title band above the content |
| `.label` | — | Writes the same title as `.title` |
| `.accessible_name` | `impl Into<Arc<str>>` | Accessible container name without rendering a visible title band; defaults the role to `Region` |
| `.accessible_role` | `AccessibilityRole` | Explicit accessibility role override (for example `Group` or `Region`) |
| `.kind` | `nana_ui::CardKind` | `Surface` and `Raised` use the surface color, with no border. `Outlined` draws only a border. `Flat` has no background and no border. `Selected` uses the selected background with a soft border. When the style already sets background, border, corner radius or padding, the kind does not override them |
| `.radius` | `RadiusTier` | Radius tier, `Md` by default |
| `.border` | `SemanticColorRole` | Frames the kind's fill in a 1px solid border. The `Surface` kind with `BorderSoft` is a thin-border card |
| `.padding` | — | Switches to the same physical padding on all four sides and clears the panel step |
| `.height` | — | Fixes the height |
| `.loading` | — | `.loading(true)` marks the accessibility state as busy, and the card advances the phase itself. A loading card is still a surface |
| `.painter` | — | Can custom-draw the appearance. To keep the built-in card and layer decoration on top, call `cx.draw_default()` in `paint` |

## Events

| Event | Payload | Description |
| --- | --- | --- |
| None | None | Actions go on controls inside it; the card itself does not act as a button |

## Slots

| Slot | Description |
| --- | --- |
| None | Real operations, such as open and delete, go into buttons among the children |

## `SettingsCollapsibleCard` (controlled collapsible card)

`SettingsCollapsibleCard::new(expanded)` provides a controlled collapsible surface (`widget(SettingsCollapsibleCard::new(expanded))`) whose expanded state stays host-owned and toggles via header pointer or keyboard activation:

| Property / Slot | Type | Description |
| --- | --- | --- |
| `.expanded` | `bool` | Controlled expanded state; synced to body visibility and accessibility `expanded` / `selected` |
| `.disabled` | `bool` | Disables header activation and focus |
| `.header_chrome` | `CollapsibleHeaderChrome` | `Plain` (default, shares card surface and `Panel` padding) or `Band` (full-bleed `SemanticColorRole::Header` band with top radii and bottom hairline divider when expanded, full radii when collapsed, height following `size` density, and fill-height body support) |
| `.disclosure_placement` | `DisclosurePlacement` | `Trailing` (default, chevron after summary/accessory) or `Leading` (chevron before summary) |
| `.highlighted` | `bool` | Constant-footprint hairline border highlight (`SemanticColorRole::Accent` vs resting surface border) with zero layout shift |
| `.accessible_name` | `Option<Arc<str>>` / `impl Into<Arc<str>>` | Accessible name synced to the container (`AccessibilityRole::Button`); an empty string clears it |
| `.size` | `ControlSize` | Density tier for the disclosure chevron and `Band` header height (default `ControlSize::Small`) |
| `.summary` / `.accessory` / `.details` | Slots | Always-visible header summary, optional header accessory control, and expanded-only body (body blocks pointer fallthrough so clicks inside `details` never toggle collapse) |

Reactive `El<SettingsCollapsibleCard>` supports bindings on `.expanded`, `.disabled`, `.header_chrome`, `.disclosure_placement`, `.highlighted`, `.accessible_name`, and `.size`.

## See also

[Overview](/components/) · [Controls](/reference/components)
