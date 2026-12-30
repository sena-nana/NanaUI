# SegmentedControl

`SegmentedControl` is a horizontal segmented choice whose accessibility role is a radio group. Its options are its children, and each option has its own label, disabled state, and selection. Arrow keys move only focus, not the selection; the selection follows click, Enter, or Space, which is what screen readers expect of a radiogroup.

## How it works

The control translates input into a stable value or action event. Whether to accept, persist, and write back a bound value is the application's decision.

```mermaid
flowchart LR
  App["Application state"] -->|"value / model / enabled"| Widget["SegmentedControl"]
  Input["Pointer / keyboard / IME"] -->|"input after hit testing"| Widget
  Widget -->|"typed event"| Handler["Application handler"]
  Handler -->|"write back state"| App
  Widget -->|"node and drawing"| Frame["UiWorld → layout / hit testing / UiScene"]
```

## Basic usage

The public view functions are `segmented` and `segmented_option`. `segmented()` is `widget(SegmentedControl::new())`. There is no `<SegmentedControl>` in the control table. Options are still `segmented_option`.

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::view::segmented_option;
use nana_ui::runtime::SegmentedControl;

view! {
    <Widget of={SegmentedControl::new().label("Input method")}>
        {segmented_option("Face tracking").selected(move || mode_is_face()).on_select(face)}
        {segmented_option("Mouse").selected(move || !mode_is_face()).on_select(mouse)}
    </Widget>
}
```

```rust rust
use nana_ui::runtime::view::{segmented, segmented_option};

segmented().label("Input method").children((
    segmented_option("Face tracking").selected(move || mode_is_face()).on_select(face),
    segmented_option("Mouse").selected(move || !mode_is_face()).on_select(mouse),
))
```

:::

`mode_is_face`, `face`, and `mouse` are your own predicate and callbacks.

## Construction

`SegmentedControl::new` takes no arguments and defaults to medium size, not stretched. `.label` gives the whole group an accessible name, `.size` changes the control size, and `.fill(true)` makes the options share the width equally.

A horizontal segmented choice wraps automatically by default (turn it off with `.wrap(false)`): when the width it is given fits one row, it stays on one row at its own width; when it does not fit, it wraps and its height follows its content, so option text is never truncated or overflows the container. On one row the height equals that of the non-wrapping control. Combined with `.fill(true)`, each row holds as many options as fit, in their original order, judging fit by the intrinsic size of the real text, icons, and theme spacing, and then divides that row's width equally; the last row also fills. `.fill(false).wrap(true)` keeps each option's intrinsic width and wraps only when it does not fit. Hidden items take no space; disabled items take part in layout as usual. When a single label is longer than a whole row, it takes a row of its own and wraps to grow taller, without shrinking the font size. Ordinary options keep the current theme's standard height. Radio and standalone Tabs do not use this wrapping policy.

```rust
SegmentedControl::new().size(ControlSize::Small).fill(true)
```

When options stay on one row that is too narrow for them, write `.wrap(false)` and put the control in a horizontal `ScrollView`: the chosen option scrolls into view by itself when the choice changes or the scroll area's width changes.

The semantic component entry point accepts `fill` and `wrap` boolean attributes and uses the same layout as the Rust constructor. Without `wrap`, it wraps by default, like `SegmentedControl::new()`; only `wrap="false"` (or `0`, `no`) keeps it on one row.

## Compact

`.compact(true)` makes the control as tall as a heading tool: the whole track is the compact target `COMPACT_TARGET` (the theme's `SpacingStep::Page`, 24px by default, the same number as `IconButton::tool` and `Button::tool`), with the Small step's type and inset. The track's padding and hairline stay; the options are what gets shorter. In `heading_tools` it stands beside icon tools at their height and does not make the heading row taller.

Compact and `.size` are independent: turning compact off returns to the declared size. Only the horizontal segmented chrome uses it; the radio and Tabs chromes ignore it. Wrapping works as usual, and on one row the height is the compact target.

```rust
heading_row(
    text("Priority"),
    heading_tools(widget(SegmentedControl::new().compact(true)).children((
        segmented_option("Priority").selected(by_priority).on_select(priority),
        segmented_option("State").selected(by_state).on_select(state),
    ))),
)
```

## Vertical

`radio_group()` uses the same selection but stacks vertically with rings. `radio_group()` suits places where option descriptions are long and need a vertical layout; its selection contract is the same as the horizontal segmented control.

## Options

Options use `segmented_option(label)`. `.selected` tells the control whether this item is the current choice, `.disabled` disables it, and `.on_select` runs when the user selects this item.

After an option is selected, the next binding states `.selected` again as you wrote it; the control does not keep a copy of product state for you.

## Layout

An option is one row: the vertical ring first (`Indicator`, at the fixed control-size dimension, separated by `indicator_gap`), then the icon (`LeadingContent`, 1em of the label font size for segmented items, the control size's icon size for vertical ones, separated by the theme's `xs`), and the label takes the remaining width (`TextContent`). These are parts published by layout, and intrinsic measure, the paragraph budget, placement, and painting all read this one copy; the padding is only the option's own inset and no longer reserves space for the ring and icon. A segmented item's label is centered in its width, and with an icon the two stand together and are centered as one; a vertical item's label is start-aligned. When the label is not vertically centered, the icon aligns to the center line of the label's first line. Selected, disabled, and hover states change only painting, not layout, except that a theme giving the selected item another font weight has its text measured again. In right-to-left direction, the ring and icon stay on the left and are not mirrored.

## Appearance

Colours, dividers and how the options sit come from the theme's `SegmentedRecipe` (see [Theme](/reference/theme)). `fit` has two values:

- `Inset` (the default): each option is a pill set in from the track's edge.
- `Flush`: the options fill the track and meet at a hairline. The selected fill follows the track's corners at its ends and is square between; on several rows each cell takes the corners it actually reaches, and the track is no rounder than one row can be.

When the selected weight differs from the resting one, a control that does not fill changes width with the selection. For a steady width use `.fill(true)`, or give both the same weight.

## Registration

The control registers its children and selection itself after it is built and whenever a binding changes it or one of its items; do not call `set_segmented_options` in the view.

## Hiding and dynamically changing options

Options support runtime-dynamic `.visible(...)`, `.disabled(...)`, and adding or removing option children:

- Hidden options (`.visible(false)`, or `AppContext::set_segmented_option_visible`) exit layout, hit testing, and keyboard arrow-key roving focus.
- Outer corner radii automatically move to the first and last visible options, and dividers are drawn only between adjacent visible options on the same row.
- Screen-reader `position_in_set` and `set_size` count only visible options.
- Hiding the currently selected option cleanly clears `selected` to `None`; when it becomes visible again with its `.selected` binding still `true`, selection is restored automatically.

## Activation

On activation the control changes the selection itself: it first emits `SegmentedSelectionRequested { option }` on the control, then `SegmentedOptionChosen` on the selected item. To veto, write `.selected` back to the item you want.

The `option` in `SegmentedSelectionRequested` is that item's `StableNodeId`. Use this identity to find your own business value. `SegmentedOptionChosen` is emitted on the clicked item, so you can listen to a single segment.

## Properties

| Property | Type | Description |
| --- | --- | --- |
| `.label` | — | Accessible name of the whole group |
| `.size` | — | Control size. `new` defaults to medium |
| `.fill` | — | `true` makes the options share the width equally. Not stretched by default |
| `.wrap` | `bool` | Horizontal segmented options wrap when the width is not enough; on by default; combined with fill, each row divides equally |
| `.compact` | `bool` | As tall as a heading tool (`COMPACT_TARGET`, 24px by default), with the Small step's type and inset; leaves `.size` alone, and turning it off restores it |
| Option `label` | — | `segmented_option(label)` |
| `.selected` | — | Whether this item is the current choice. The control does not keep product state for you; the next binding states it again as you wrote it |
| `.disabled` | — | Disables this item. Skipped by roving focus while staying in layout |
| `.visible` | `bool` | Shows or hides this item dynamically; hidden options exit layout, hit testing, roving focus, and AccessKit counts while outer corners and dividers update automatically |

## Events

| Event | Payload | Description |
| --- | --- | --- |
| `SegmentedSelectionRequested` | `{ option }`, where `option` is a `StableNodeId` | Emitted first on the control during activation. To veto, write `.selected` back to the item you want |
| `SegmentedOptionChosen` | — | Then emitted on the selected item, so you can listen to a single segment |
| `.on_select` | — | Runs when the user selects this item |

## Slots

| Slot | Description |
| --- | --- |
| Options | Children, using `segmented_option`. The control registers children and selection itself; do not call `set_segmented_options` in the view |

## See also

[Overview](/components/) · [Controls](/reference/components)
