# nana-ui-renderer

English · [简体中文](README.zh-CN.md)

WGPU scene renderer, host GPU/surface bootstrap, and windowless presentation boundary for NanaUI. Built on `nana-ui-headless`, `nana-gpu`, `nana-frame-exchange`, and `nana-text/raster`, without `winit`, `nana-window`, or OS AccessKit adapters.

- Owns `SceneWgpuPainter`, `SceneGpuRenderer`, `HostTexture`, `HostTextureRegistry`, `FrameBinding`, `GpuAdapterSelection`, and `CompositionWork`.
- Owns `SurfaceBootstrapOptions`, `BootstrappedDevice`, `bootstrap_surface_config`, `paint_options_for_surface_profile`, and `ResolvedWindowPresentation`.
- Exposes windowless/offscreen presentation contracts (`output::PresentationDriver`, `output::ExternalSurface`, `output::WindowOutputConfig`), `RuntimeProgram` / `RuntimeProgramContext`, and `headless::HeadlessRuntime`.

## Features

`default = []`

- `bundled-fonts`, `icu`, `layout-verify`, `benchmark`: forwarded from `nana-ui-headless`.
- `charts`, `rich-text`: enables chart rendering pipelines and rich-text drawing support.
- `svg`, `image-codecs-extra`, `http-fetch`, `packaged-resources`: resource decoding and asset ingestion options.
- `runtime-wgsl`, `wgpu-interop`, `native-export`, `wgpu-backends`: WGPU shader/export and backend configuration options (`wgpu-interop` exposes `wgpu::*` escape hatches via `nana-gpu`).

## Tests

```bash
cargo test -p nana-ui-renderer -- --test-threads=1
```

## See also

- [Architecture](../../docs/en/reference/architecture.md)
- [GPU contract](../../docs/en/reference/gpu.md)
- [Output](../../docs/en/reference/output.md)
