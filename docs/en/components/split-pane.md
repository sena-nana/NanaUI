# SplitPane

`SplitPane` is two pieces of content plus an 8px drag handle. Its size comes from `nana_ui::runtime::SplitPaneModel`. Your content stays in the `first` and `second` slots.

## How it works

The shell provides structure, splitters, docking, and window-chrome requests. The application mounts region content, and a logical model owns geometry.

```mermaid
flowchart LR
  Model["Application navigation / region model"] --> Widget["SplitPane"]
  App["Application region content"] --> Widget
  Input["Pointer, keyboard, clock"] --> Controller["Controller → mutation"] --> Model
  Widget --> World["UiWorld node"]
  World --> Layout["Layout / hit testing / UiScene"]
  Widget -->|"window or persistence request"| Host["Host"]
```

## Basic usage

The handle takes no part in the content's layout, and the geometry has one writer. The control table has no `<SplitPane>`.

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::SplitAxis;
use nana_ui::runtime::{SplitPane, SplitPaneModel};

let model = SplitPaneModel::new(SplitAxis::Horizontal, 240.0, 120.0, 800.0);
view! {
    <Widget of={SplitPane::new(&model).surface(nana_ui::runtime::SemanticColorRole::Surface)}>
        <template #first>
            <Column />
        </template>
        <template #second>
            <Column />
        </template>
    </Widget>
}
```

```rust rust
use nana_ui::runtime::view::{column, widget};
use nana_ui::SplitAxis;
use nana_ui::runtime::{SplitPane, SplitPaneModel};

let model = SplitPaneModel::new(SplitAxis::Horizontal, 240.0, 120.0, 800.0);
widget(SplitPane::new(&model).surface(nana_ui::runtime::SemanticColorRole::Surface))
    .first(column())
    .second(column())
```

:::

## Model

In `SplitPaneModel::new(axis, default_size, min_size, max_size)`, `axis` is `nana_ui::SplitAxis::Horizontal` or `Vertical`.

- `.with_other_min_size(min_size)`: declares the flexible pane's minimum extent so narrowing the container temporarily clamps `effective_size(divider_extent)` without overwriting the user's preferred size, restoring it when space returns.
- `SplitPane::new(model)` starts with no content, and the view then puts it in with `.first(view)` and `.second(view)`. `SplitPane::from_model(model, first, second)` takes the two node ids directly.
- `.apply(mutation)` pushes a `SplitPaneMutation` into the model. Pressing `Escape` during a drag triggers `SplitPaneMutation::CancelResize` to restore the pre-drag preferred size. To persist the user's chosen width, listen for `SplitResizeCommitted` or read the model and pass it back on the next `from_model` or `apply`.

## Surface and handle

`.surface(role)` writes the semantic background, which is preserved across re-projection. `.divider_style(SplitDividerStyle::Hairline)` switches to a `HAIRLINE` (1px) divider (`BorderSoft` → hovered `BorderStrong` → dragging `Accent`) while keeping the shared hit band; `.handle` can still be replaced with your own handle node.

## Assembly

`assemble_split_pane` is the `slot_assembler`. It wraps each slot in a shell, so a `ScrollView` inside the slot keeps projecting its own nodes and does not fight the split for size. It runs when the view is committed. After placing both pieces of content by hand, call it once yourself. Changing the model does not re-assemble automatically each time.

## Properties

| Property | Type | Description |
| --- | --- | --- |
| `axis` | `nana_ui::SplitAxis` | `Horizontal` or `Vertical`. The first argument of `SplitPaneModel::new` |
| `default_size` | — | An argument of `SplitPaneModel::new` |
| `min_size` | — | An argument of `SplitPaneModel::new` |
| `max_size` | — | An argument of `SplitPaneModel::new` |
| `.surface` | — | `role`. The semantic background, preserved across re-projection |
| `.divider_style` | `SplitDividerStyle` | `Standard` (default 8px handle) or `Hairline` (1px divider with 3-state tinting) |
| `.apply` | `SplitPaneMutation` | Pushes the mutation into the model |

## Events

| Event | Payload | Description |
| --- | --- | --- |
| `SplitSizeChanged` (`.on_size_changed`) | `{ size, effective_size }` | Emitted when the visible size changes during drag, keyboard adjustment, or container clamping |
| `SplitResizeCommitted` (`.on_resize_committed`) | `{ size }` | Emitted when a pointer drag or keyboard resize commits the preferred size (`Escape` cancel does not emit) |

## Slots

| Slot | Description |
| --- | --- |
| `.first` | The first piece of content. Absent at `new`. Template `#first`. `from_model` takes the node id directly |
| `.second` | The second piece of content. Template `#second` |
| `.handle` | Can be replaced with your own handle node; its first child is the 2px indicator bar |

## See also

[Overview](/components/) · [Controls](/reference/components) · [Workspace](/reference/workspace)
