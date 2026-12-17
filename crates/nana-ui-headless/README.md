# nana-ui-headless

English · [简体中文](README.zh-CN.md)

Host-free retained UI document, text-shaping bridge, program driver, and window/task services for NanaUI. Does not depend on `wgpu`, `winit`, or `nana-window`.

- Drives a `UiWorld` through layout, input, focus, motion, and `UiScene` extraction via `RuntimeDocument`, `RuntimeFrameUpdate`, `ProgramDriver`, `HeadlessRuntime`, `HeadlessProgram`, `HeadlessProgramContext`, and `HostDocumentAccess`.
- Bridges `nana-text` (shaping and measurement only, without CPU rasterization) via `NanaTextShaper` and `text_engine`.
- Provides host-facing contracts including `TaskPool`, `RuntimeAnimationClock`, `WindowService`, `WindowHandle`, `WindowDescriptor`, `WindowRegistry`, and `StartupHandle`.

## Features

`default = []`

- `icu`: enables locale-aware formatting in `nana-ui-runtime`.
- `bundled-fonts`: enables hermetic bundled test fonts (`use_hermetic_fonts`).
- `layout-verify`: exposes extra layout verification helpers for tests.
- `benchmark`: exposes internal timing helpers for benchmarks.

## Tests

```bash
cargo test -p nana-ui-headless
```

## See also

- [Architecture](../../docs/en/reference/architecture.md)
- [Output](../../docs/en/reference/output.md)
- [Application API](../../docs/en/reference/application-api.md)
