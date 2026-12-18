# nana-ui-renderer

[English](README.md) · 简体中文

NanaUI 的 WGPU 场景渲染器、宿主 GPU/Surface 启动辅助与无窗口呈现边界 crate。基于 `nana-ui-headless`、`nana-gpu`、`nana-frame-exchange` 与 `nana-text/raster` 构建，不依赖 `winit`、`nana-window` 或系统 AccessKit 适配器。

- 提供 `SceneWgpuPainter`、`SceneGpuRenderer`、`HostTexture`、`HostTextureRegistry`、`FrameBinding`、`GpuAdapterSelection` 与 `CompositionWork`。
- 提供 `SurfaceBootstrapOptions`、`BootstrappedDevice`、`bootstrap_surface_config`、`paint_options_for_surface_profile` 与 `ResolvedWindowPresentation`。
- 暴露无窗口/离屏呈现契约（`output::PresentationDriver`、`output::ExternalSurface`、`output::WindowOutputConfig`）、`RuntimeProgram` / `RuntimeProgramContext` 与 `headless::HeadlessRuntime`。

## 特性

`default = []`

- `bundled-fonts`、`icu`、`layout-verify`、`benchmark`：透传自 `nana-ui-headless`。
- `charts`、`rich-text`：启用图表渲染管线与富文本绘制支持。
- `svg`、`image-codecs-extra`、`http-fetch`、`packaged-resources`：资源解码与资产加载选项。
- `runtime-wgsl`、`wgpu-interop`、`native-export`、`wgpu-backends`：WGPU 着色器/导出与后端配置（`wgpu-interop` 透传 `nana-gpu` 的 `wgpu::*` 逃生口）。

## 测试

```bash
cargo test -p nana-ui-renderer -- --test-threads=1
```

## 另见

- [架构参考](../../docs/reference/architecture.md)
- [GPU 契约](../../docs/reference/gpu.md)
- [Output 呈现边界](../../docs/reference/output.md)
