# nana-ui-code-editor

[English](README.md) · 简体中文

基于 `nana-ui-runtime` 构建的独立代码编辑器与富文本编辑器组件 crate。

- 提供 `CodeEditor`、`CodeEditorBind`、`CodeEditing`、`CodeEditorOverlayCmd`、`FindReplaceBar`、`FindReplaceEvent` 与 `TextSearchBar`。
- 提供 `RichTextEditor`、`RichTextEditorBind`、`RichTextEditorEvent`、`RichEditCommand`、`RichClipboardCommand`、`expand_text_snippet` 与 `register_capabilities`。
- `CodeEditor` 的命令实现在 `nana-ui-runtime` 的 `TextArea` 旁，随第一个 `TextArea` 安装；`register_capabilities` 只登记描述符。
- 启用 `syntax-highlighting` 时提供 `SyntectHighlighter`。

## 特性

`default = []`

- `syntax-highlighting`：启用 `SyntectHighlighter`（`two-face` 语法高亮）。
- `snippet-transforms`：启用基于正则的代码片段变换（转发 `nana-ui-runtime/snippet-transforms`）。
- `benchmark`：透传 `nana-ui-runtime/benchmark`。

## 测试

```bash
cargo test -p nana-ui-code-editor
```

## 另见

- [架构参考](../../docs/reference/architecture.md)
- [组件契约](../../docs/reference/components.md)
- [应用 API 参考](../../docs/reference/application-api.md)
