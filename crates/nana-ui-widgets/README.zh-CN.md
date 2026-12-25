# nana-ui-widgets

[English](README.md) · 简体中文

基于 `nana-ui-runtime` 的可复用控件、组合控件、虚拟化容器与按需编译组件族 crate。仅依赖 `nana-ui-core`、`nana-ui-input`、`nana-ui-platform` 与 `nana-ui-runtime`，绝不依赖 `nana-ui-shell`。

- 默认包含核心控件与容器：`Breadcrumb`、`Chip`、`ColorField`、`CommandPalette`、`CurveField`、`DataTable`（基础 `Table` / `TableCell` 原语位于 `nana-ui-runtime`）、`DatePicker`、`FileTab`、`InteractionRequestCard`、`MediaTransportBar`、`NumberInput`、`PathField`、`RangeField`、`RangeSpanField`、`ResizeHandle`、`ScrubField`、`SizeField`、`Toast`、`ToastStack`、`TreeView`、`Video`、`XYPad`、`GraphModel` 及 `VirtualList` / `VirtualTable` / `VirtualTree`。
- 通过 `WIDGET_COMPONENTS` 与 `register_builtins` 注册内置控件描述符；控件的行为与能力随它的第一个节点安装。

## 特性

`default = []`

- 独立组件族：`calendar`、`charts`、`diagram`、`diff-view`、`graph-canvas`、`image-viewer`、`paint-script`、`property-grid`、`qr-code`、`reorder-list`、`rich-text`（启用 `diagram`、Markdown 与 LaTeX 数学公式）、`terminal`、`timeline`。
- `components`：一次性启用上述全部可选控件组件族。

## 测试

```bash
cargo test -p nana-ui-widgets
```

## 另见

- [架构参考](../../docs/reference/architecture.md)
- [组件契约](../../docs/reference/components.md)
- [应用 API 参考](../../docs/reference/application-api.md)
