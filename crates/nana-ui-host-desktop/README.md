# nana-ui-host-desktop

English · [简体中文](README.zh-CN.md)

Desktop OS window hosting, platform AccessKit integration, and application event-loop runner for NanaUI. Bridges `nana-ui-renderer`, `nana-ui-shell`, `nana-ui-accesskit`, `nana-window`, `nana-app-icon`, and `winit`.

- Provides `ApplicationState`, `ApplicationWindow`, `RuntimeApplication`, `HostedGpuContext`, `HostedGpuSurface`, `run_runtime`, `run_runtime_with`, `EmbeddedRuntime`, `Staged`, `Launch`, `WindowChrome`, and `WindowRegistry`.
- Extends runtime/window handles with desktop capabilities (`DesktopProgramContextExt`, `DesktopWindowHandleExt`, `DesktopWindowPresentationExt`, and `WindowsNativeSurface` on Windows).
- Hosts platform accessibility via `HostedAccessibility` wrapping `nana_ui_accesskit::AccessibilityProjector` and `raw_window_handle::HasWindowHandle`.

## Features

`default = []`

- `dock`: enables `nana-ui-shell/dock` integration (`dock_workspace_window_id`, `runtime_dock_window_update`).
- `no-default-app-icon`: disables embedding the default fallback application icon.
- `bundled-fonts`, `charts`, `svg`, `image-codecs-extra`, `http-fetch`, `packaged-resources`, `runtime-wgsl`, `wgpu-interop`, `native-export`, `wgpu-backends`, `benchmark`, `icu`, `layout-verify`: forwarded to `nana-ui-renderer`.

## Tests

```bash
cargo test -p nana-ui-host-desktop -- --test-threads=1
```

## See also

- [Architecture](../../docs/en/reference/architecture.md)
- [Window & native materials](../../docs/en/reference/window.md)
- [GPU contract](../../docs/en/reference/gpu.md)
