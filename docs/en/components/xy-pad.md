# XYPad

`XYPad` is a two-axis pad. Pointer press and move emit `XYPadEvent::Input`; release and arrow keys under focus emit `XYPadEvent::Change`. The value is `XYPadValue { x, y }`, constructed with `XYPadValue::new(x, y)`.

## How it works

The control translates input into a stable value or action event. Whether to accept, persist, and write back a bound value is the application's decision.

```mermaid
flowchart LR
  App["Application state"] -->|"value / model / enabled"| Widget["XYPad"]
  Input["Pointer / keyboard / IME"] -->|"input after hit testing"| Widget
  Widget -->|"typed event"| Handler["Application handler"]
  Handler -->|"write back state"| App
  Widget -->|"node and drawing"| Frame["UiWorld → layout / hit testing / UiScene"]
```

## Basic usage

`XYPad::new(value)` defaults both axes to `0.0..=1.0`, with step `0` meaning no quantization. `.x_range` and `.y_range` change the ranges; an invalid range is narrowed to a valid interval and the current value is clamped into the new range. `.step` accepts only finite numbers greater than 0; anything else means no quantization. `.size` changes the height: small 40, medium 48, large 64, taller than single-line controls. `.label` is the accessible name. `.disabled`, `.loading`, and `.invalid` work like other fields.

The control table has no `<XYPad>`. The saturation/value pad assembled by the color swatch field is also this type.

## Picture pad

`.surface(XYPadSurface::Picture)` treats the pad's own painting as the picture the value is picked from, such as a color picker's saturation/value square. The default `XYPadSurface::Plain` is a neutral background (`Subtle` when the style specifies no fill), a center crosshair, and an accent-colored dot. A picture pad draws no crosshair and uses the style's background color and background layers (`layout.background`, `layout.paint.background_image`, `background_layers`, painted as usual by ordinary box painting) as the picture; the value is marked with a contrasting ring: a light ring between two thin dark edges, hollow in the middle, visible on both light and dark colors, with colors taken from the theme's media foreground and media scrim colors. Background layers would cover the border stroked beneath the surface, so a picture pad strokes the border again above the layers, keeping hover, focus, and `invalid` visible on all four edges. Drag, keyboard, and screen reader semantics are unchanged.

`.height(pixels)` replaces the height given by `.size`, for large value-picking blocks such as picture pads rather than controls in a row. It is ignored when not a finite positive number.

```rust
use nana_ui::runtime::{XYPad, XYPadSurface, XYPadValue};

let mut pad = XYPad::new(XYPadValue::new(0.5, 0.5))
    .surface(XYPadSurface::Picture)
    .height(128.0);
std::sync::Arc::make_mut(&mut pad.style.layout).background = Some([0.2, 0.6, 0.9, 1.0]);
```

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::{XYPad, XYPadValue};

view! {
    <Widget
        of={XYPad::new(XYPadValue::new(0.2, 0.8))
            .x_range(-1.0, 1.0)
            .y_range(-1.0, 1.0)
            .step(0.05)
            .label("Offset")}
    />
}
```

```rust rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::{XYPad, XYPadValue};

widget(
    XYPad::new(XYPadValue::new(0.2, 0.8))
        .x_range(-1.0, 1.0)
        .y_range(-1.0, 1.0)
        .step(0.05)
        .label("Offset"),
)
```

:::

## Dragging and keyboard

`inactive` is true when disabled or loading. The vertical axis increases upward: the top of the pad is `y_max` and the bottom is `y_min`. When dragging with Shift held, the axis that moves first is locked (`|dx| >= |dy|` locks the horizontal axis) and the other axis keeps its value from the press. Keyboard steps are `XYPadAdjustment`'s `Left`, `Right`, `Up`, `Down`; each step commits `Change` directly.

Previews during a drag read `Input`. Only release or arrow keys produce `Change`. Pressing Escape during a drag, or the system canceling the pointer, returns to the value from before the press and emits one more `Input`, without a commit; that Escape reaches neither overlays nor the application. `XYPad::plot_rect(bounds)`, `value_to_point(value, bounds)`, `point_to_value(point, bounds)`, and `value_at` share the same coordinate and domain transforms. Each axis's range clamps separately. After you narrow a range, the current value moves into the new interval. When `step` is `0`, non-finite, or not positive, the pad treats values as continuous. Shift locks whichever axis dominates first in the drag; the other axis stays at its value from the press. Height is decided by `.size`: small 40, medium 48, large 64; `.height` can override it.

## 2D domain, backdrop painting, and read-only markers

- `.domain(XYPadDomain::Ellipse)` confines the interactive domain, clipping, hit testing, and border stroke to the inscribed ellipse (a disk when square): drags outside radially project onto the ellipse boundary, Shift axis locking tightens the other axis along the active chord, arrow keys step inside the boundary, and the accessibility description notes the elliptical domain. The default `XYPadDomain::Rect` is unchanged.
- `.backdrop_painter(painter)` attaches a custom `Painter` rendered above the pad background and below the center axes / markers / border / current value indicator, honoring the `paint_key()` dirty-check and caching contract.
- `.markers(...)` places read-only reference markers (`XYPadMarker` with position, `XYPadMarkerShape::{Dot, Diamond, Crosshair, Ring}`, semantic `tone` or explicit `color`); pair with `.snap_radius(px)` to snap drags and `point_to_value` to nearby in-domain markers.

The saturation/value picker assembled by `ColorField` is also this pad, with the vertical axis likewise increasing upward.

## Properties

| Property | Type | Description |
| --- | --- | --- |
| `value` | `XYPadValue { x, y }` | `XYPad::new(value)`. Constructed with `XYPadValue::new(x, y)` |
| `.x_range` | — | Default `0.0..=1.0`. An invalid range is narrowed to a valid interval and the current value is clamped into the new range |
| `.y_range` | — | Default `0.0..=1.0`. The vertical axis increases upward: top is `y_max`, bottom is `y_min` |
| `.step` | — | Default `0` means no quantization. Accepts only finite numbers greater than 0; anything else means no quantization |
| `.size` | — | Height: small 40, medium 48, large 64, taller than single-line controls |
| `.height` | `f32` | Replaces the height given by `.size`. Ignored when not a finite positive number |
| `.surface` | `XYPadSurface` | Default `Plain`: neutral background, crosshair, accent-colored dot. `Picture`: the pad's own background color and background layers are the picture, no crosshair, the value marked with a contrasting ring, and the border stroked above the picture |
| `.domain` | `XYPadDomain` | Default `Rect`: rectangular domain. `Ellipse`: inscribed ellipse/disk domain (radial boundary projection, ellipse clip and stroke, ellipse a11y description) |
| `.backdrop_painter` | `impl Painter + 'static` | Custom `Painter` backdrop layer rendered between the pad background and the crosshair / markers / value indicator, cached by `paint_key` |
| `.markers` | `Arc<[XYPadMarker]>` | In-domain read-only reference markers (position, `XYPadMarkerShape`, `tone` / `color`) |
| `.snap_radius` | `Option<f32>` | Snap radius in logical px for nearby in-domain markers; non-finite or non-positive values disable snapping |
| `.label` | — | Accessible name |
| `.disabled` | — | Like other fields. `inactive` is true when disabled |
| `.loading` | — | Like other fields. `inactive` is true when loading |
| `.invalid` | — | Like other fields |

## Events

| Event | Payload | Description |
| --- | --- | --- |
| `XYPadEvent::Input` | — | Pointer press and move. Previews during a drag read it |
| `XYPadEvent::Change` | — | Release, and arrow keys under focus. Commits directly after a keyboard step. A canceled drag does not commit |

## Slots

No slots.

## See also

[Overview](index.md) · [Controls](../reference/components.md)
