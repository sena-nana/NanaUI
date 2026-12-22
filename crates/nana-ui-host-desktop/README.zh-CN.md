# nana-ui-host-desktop

[English](README.md) · 简体中文

NanaUI 的桌面操作系统窗口宿主、平台无障碍集成与应用事件循环入口 crate。衔接 `nana-ui-renderer`、`nana-ui-shell`、`nana-ui-accesskit`、`nana-window`、`nana-app-icon` 与 `winit`。

- 提供 `ApplicationState`、`ApplicationWindow`、`RuntimeApplication`、`HostedGpuContext`、`HostedGpuSurface`、`run_runtime`、`run_runtime_with`、`EmbeddedRuntime`、`Staged`、`Launch`、`WindowChrome` 与 `WindowRegistry`。
- 提供桌面端窗口与呈现扩展（`DesktopProgramContextExt`、`DesktopWindowHandleExt`、`DesktopWindowPresentationExt`，以及 Windows 与 macOS 上在 UI 之下单独呈现的 `NativeSurface`）。
- 通过内置 `HostedAccessibility` 将 `nana_ui_accesskit::AccessibilityProjector` 与 `raw_window_handle::HasWindowHandle` 接入各桌面平台无障碍适配器。

## 特性

`default = ["code-editor"]`

- `area-layout`：启用 `nana-ui-shell/area-layout`。
- `dock`：启用 `nana-ui-shell/dock` 集成（`dock_workspace_window_id`、`runtime_dock_window_update`）。
- `code-editor`（默认）：链接 `nana-ui-code-editor` 与桌面宿主的编辑器集成。
- `components`：聚合 `area-layout`、`dock`、`code-editor` 与 `nana-ui-shell/components`。
- `no-default-app-icon`：关闭默认应用回退图标的内置嵌入。
- `bundled-fonts`、`charts`、`svg`、`image-codecs-extra`、`http-fetch`、`packaged-resources`、`runtime-wgsl`、`wgpu-interop`、`native-export`、`wgpu-backends`、`benchmark`、`icu`、`layout-verify`：透传至 `nana-ui-renderer`（其中 `wgpu-interop` 与 `native-export` 也转发给对应的 `nana-gpu` / `nana-frame-exchange` 特性）。

## 测试

```bash
cargo test -p nana-ui-host-desktop -- --test-threads=1
```

## 另见

- [架构参考](../../docs/reference/architecture.md)
- [窗口与原生材质](../../docs/reference/window.md)
- [GPU 契约](../../docs/reference/gpu.md)
