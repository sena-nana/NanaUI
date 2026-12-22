# nana-ui-widgets

English · [简体中文](README.zh-CN.md)

Reusable widgets, composite controls, virtualization containers, and feature-gated component families built on `nana-ui-runtime`. Depends on `nana-ui-core`, `nana-ui-input`, `nana-ui-platform`, and `nana-ui-runtime`; never depends on `nana-ui-shell`.

- Always includes core controls and containers such as `Breadcrumb`, `Chip`, `ColorField`, `CommandPalette`, `CurveField`, `DataTable` (while `Table`/`TableCell` primitives live in `nana-ui-runtime`), `DatePicker`, `FileTab`, `InteractionRequestCard`, `MediaTransportBar`, `NumberInput`, `PathField`, `RangeField`, `RangeSpanField`, `ResizeHandle`, `ScrubField`, `SizeField`, `Toast`, `ToastStack`, `TreeView`, `Video`, `XYPad`, `GraphModel`, and `VirtualList`/`VirtualTable`/`VirtualTree`.
- Registers built-in component descriptors via `WIDGET_COMPONENTS` and `register_builtins`; a component's behavior and capabilities come with its first node.

## Features

`default = []`

- Individual component families: `calendar`, `charts`, `diagram`, `diff-view`, `graph-canvas`, `image-viewer`, `paint-script`, `property-grid`, `qr-code`, `reorder-list`, `rich-text` (enables `diagram`, Markdown, and LaTeX math), `terminal`, `timeline`.
- `components`: enables all optional widget component families above.

## Tests

```bash
cargo test -p nana-ui-widgets
```

## See also

- [Architecture](../../docs/en/reference/architecture.md)
- [Components](../../docs/en/reference/components.md)
- [Application API](../../docs/en/reference/application-api.md)
