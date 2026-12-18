# nana-ui-code-editor

English · [简体中文](README.zh-CN.md)

Standalone code editor and rich-text editor components built on `nana-ui-runtime`.

- Provides `CodeEditor`, `CodeEditorBind`, `CodeEditing`, `CodeEditorOverlayCmd`, `FindReplaceBar`, `FindReplaceEvent`, and `TextSearchBar`.
- Provides `RichTextEditor`, `RichTextEditorBind`, `RichTextEditorEvent`, `RichEditCommand`, `RichClipboardCommand`, `expand_text_snippet`, and `register_capabilities`.
- Exposes `SyntectHighlighter` when the `syntax-highlighting` feature is enabled.

## Features

`default = []`

- `syntax-highlighting`: enables `SyntectHighlighter` (`two-face`).
- `snippet-transforms`: enables regex-based snippet transforms (`fancy-regex`).
- `benchmark`: forwards `nana-ui-runtime/benchmark`.

## Tests

```bash
cargo test -p nana-ui-code-editor
```

## See also

- [Architecture](../../docs/en/reference/architecture.md)
- [Components](../../docs/en/reference/components.md)
- [Application API](../../docs/en/reference/application-api.md)
