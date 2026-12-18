# ColorField

`ColorField` is a swatch plus a hex value. It is a leaf compound: when you write its properties, `assemble_color_field` builds the swatch, the hex input and the HSV picker itself, so you do not assemble it a second time. The picker is existing controls: `XYPad` for saturation / value and `RangeField` for hue, wrapped in its own `Popover` below the swatch.

## How it works

The control translates input into a stable value or action event. Whether to accept, persist, and write back a bound value is the application's decision.

```mermaid
flowchart LR
  App["Application state"] -->|"value / model / enabled"| Widget["ColorField"]
  Input["Pointer / keyboard / IME"] -->|"input after hit testing"| Widget
  Widget -->|"typed event"| Handler["Application handler"]
  Handler -->|"write back state"| App
  Widget -->|"node and drawing"| Frame["UiWorld → layout / hit testing / UiScene"]
```

## Frame

The whole field has one frame, the way Ant Design's ColorPicker and Mantine's ColorInput do it.

- The frame uses the text field's background and border, and its height is exactly one control height (decided by `.size`).
- The swatch sits inside the frame, with 3px on the top, bottom and left edges. Its edge is the control height minus the border and the padding on both sides, so Small is 20 and Medium is 24. The radius is the frame's radius (`RadiusTier::Sm`) scaled down by the ratio of the swatch's edge to the frame's height, so the swatch is a proportional copy of the frame and follows a theme's radius. Its hairline border steps from `Border` to `Faint` for near-white or near-transparent colors and to `BorderStrong` for near-black colors so extreme swatches stay clearly framed across light and dark themes. The swatch's trigger uses `Popover::compact_trigger`, exactly the swatch's size, with no button padding.
- The hex input has no background, border or radius of its own; it fills the inside of the frame vertically and keeps the text field's padding on the right.
- While focus is in the field (hex or swatch), the frame paints a focus border, as `:focus-within` does. With `.invalid` the frame paints a Danger border, and with `.disabled` the frame switches to the Subtle background.

## What the picker looks like

The picker paints the color it takes its value from. Saturation / value is a picture pad (`XYPadSurface::Picture`, twice the height of a large pad): the background is the solid color of the current hue, a white layer fades out from left to right above it (saturation), then a black layer fades in from top to bottom above that (value) — the standard HSV square; when the hue changes, the square changes its background with it. Hue is a spectrum bar without a readout (`RangeField::track_gradient(hue_spectrum())`, 0 to 360 degrees: red, yellow, green, cyan, blue, magenta, back to red). Both mark the current value with a contrasting ring, with no crosshair axes and no accent fill. The hue bar is still a screen-reader `Slider` and can be stepped with the keyboard. When the host supports screen color sampling and `.eyedropper(false)` has not been set, an eyedropper `IconButton` sits to the left of the hue bar (`[ eyedropper | hue ]`); clicking it immediately closes the popover and invokes the platform screen color sampler, writing the picked sRGB color back while preserving the field's alpha (cancelling via Esc or right-click leaves the color unchanged).

### Eyedropper availability

Whether the `ColorField` eyedropper is shown depends on the host platform and session screen-capture support checked via `color_sampler_support()`: when it returns `ColorSamplerSupport::Native`, the button is shown and active; when it returns `ColorSamplerSupport::Unsupported` (for example on Wayland sessions without Portal v2+ or platforms without screen picking), the button is hidden automatically. If a sampling session fails due to revoked permission or session termination, `ColorSamplerResult::Failed` reports the platform error while leaving the field's current color unchanged; see [Window management and native boundaries](../reference/window.md) for platform behavior and limits.

The control table's `<ColorField>` (`view::color_field()`) binds `value`, `label`, `disabled`, `eyedropper` and `inline`; its events are `on_change` (`ColorChanged`) and `on_submit` (`ColorSubmitted`).

## Inline picker

`.inline(true)` shows the picker in place and always visible instead of behind the swatch's popover, for a card that is itself the editor. The field becomes a column (gap `space::SM`, filling its parent's width, with no frame of its own): the saturation / value square on top, the `[ eyedropper | hue ]` row under it, and at the bottom a row carrying the text field's frame with the swatch and the hex input inside. The frame's focus, `.invalid` and `.disabled` states are painted on that row as in popover mode, and `.style` applies to it too. Inline, no `Popover` is built, the swatch only shows the color, and `.opened` has no effect. The events are the same: dragging emits `ColorInput`, releasing and a hue commit emit `ColorChanged`, Enter in the hex emits `ColorSubmitted`, and the eyedropper still emits `ColorPickRequested` and is finished by `complete_color_pick`. Switching `inline` on an existing field reassembles it: the same square, hue bar, swatch and hex move to their new places, and the old popover or frame row is removed.

```rust
use nana_ui::runtime::view::{color_field, widget};
use nana_ui::runtime::ColorField;

widget(ColorField::new([0.29, 0.57, 0.85, 1.0]).inline(true));
color_field().value([0.29, 0.57, 0.85, 1.0]).inline(true); // field: fields::color_field::inline
```

## Basic usage

The host cannot get the window handle.

`value` of `ColorField::new(value)` is RGBA in `0..=1`.

At construction it is clamped to a valid color, and `hue`, `sat` and `val` are computed.

`.size`, `.disabled` and `.invalid` are the same as for field controls.

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::ColorField;

view! {
    <Widget of={ColorField::new([0.29, 0.57, 0.85, 1.0]).label("Accent color")} />
}
```

```rust rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::ColorField;

widget(ColorField::new([0.29, 0.57, 0.85, 1.0]).label("Accent color"))
```

:::

## Color values

All four RGBA components are in `0..=1`.

A change to the hex box's text writes back to `value`.

When the same color is written again, the open state and the HSV cursor stay where they are during the drag; only when the color changes is it recomputed from the new RGB.

When the same color is written again, the HSV cursor stays where it is during the drag; only when the color changes is it recomputed from the new RGB.

## Opening and closing

`.opened` is forced closed while disabled.

Opening and closing are written on the field's own `opened`.

Do not touch the `Popover` that assembly built; the next assembly overwrites it.

A click on the swatch toggles `opened`.

While disabled, clicking the swatch does nothing, and the picker stays closed.

## Assembly

A field built by `create_component` also runs `assemble_color_field` after a write.

A leaf compound's assembly hangs on writes: when you change `value`, `label` or `opened`, `assemble_color_field` rebuilds the swatch, the hex and the picker.

This differs from the Shell, which waits for its slots to be placed and then calls `assemble_*` explicitly.

Child identity is held by the runtime.

## Accessibility

The default accessible name is "Color"; use `.label` to replace it with your own copy.

The default accessible name is "Color".

## Properties

| Property | Type | Description |
| --- | --- | --- |
| `value` | — | `value` of `ColorField::new(value)` is RGBA in `0..=1`. At construction it is clamped to a valid color, and `hue`, `sat` and `val` are computed. A change to the hex box's text writes back to `value` |
| `.label` | — | The default accessible name is "Color"; use `.label` to replace it with your own copy |
| `.size` | — | The same as for field controls |
| `.disabled` | — | The same as for field controls. While disabled, `.opened` is forced closed, clicking the swatch does nothing, and the picker stays closed |
| `.invalid` | — | The same as for field controls |
| `.opened` | — | Opening and closing are written on the field's own `opened`. A click on the swatch toggles it. Forced closed while disabled |
| `.eyedropper` | `bool` | Defaults to `true`; shows the screen eyedropper button to the left of the hue bar when the host supports screen color sampling, and hides automatically on unsupported platforms (such as iOS or Wayland without a portal) |
| `.inline` | `bool` | Defaults to `false`; when `true` the picker is always shown in place (square, hue row, framed swatch and hex), no popover is built, and `.opened` has no effect. See "Inline picker" |

## Events

A commit emits `ColorChanged { value }`, and a drag in progress emits `ColorInput { value }`; pressing Enter in the hex input commits a valid hex value or reverts an unparseable draft to canonical hex and emits `ColorSubmitted { value }` (losing focus also reverts an unparseable hex draft back to canonical hex).

Read `ColorChanged` for a commit, `ColorSubmitted` (`on_submit`) for hex Enter confirmation, and `ColorInput` for a preview during a drag.

| Event | Payload | Description |
| --- | --- | --- |
| `ColorChanged` | `{ value }` | A commit emits `ColorChanged { value }` |
| `ColorSubmitted` | `{ value }` | Emitted when Enter confirms the hex input (commits valid hex and emits `ColorChanged` when moved, or reverts invalid hex to canonical form) |
| `ColorInput` | `{ value }` | A drag in progress emits `ColorInput { value }`. Read `ColorInput` for a preview during a drag |

## Slots

| Slot | Description |
| --- | --- |
| None | Child identity is held by the runtime. Do not touch the `Popover` that assembly built; the next assembly overwrites it |

## See also

[Overview](/components/) · [Controls](/reference/components)
