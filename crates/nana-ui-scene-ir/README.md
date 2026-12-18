# nana-ui-scene-ir

English · [简体中文](README.zh-CN.md)

Backend-neutral retained scene IR shared by `nana-ui-runtime`, `nana-ui-scene`, and `nana-ui`.

The crate defines the extraction contract (`ExtractedNode`, `ExtractedMove`), typed GPU-content nodes (`SceneGpuNode`: `HostTexture`, `CustomPass`, `InlineGpu`), retained vector recordings (`PaintRecording`), widget visual outputs (`WidgetPaintOutput`), and the shared text, geometry, sticky, paint, and style IR. It depends only on `nana-ui-core` and `nana-text`; it has no `wgpu`, `nana-ui-css`, windowing, or runtime dependency.

Runtime produces these values, Scene consumes them to build `UiScene`, and Renderer interprets the recorded primitives without acquiring a second UI tree or text model.

## Features

No features are enabled by default (`default = []`).

## Tests

```bash
cargo test -p nana-ui-scene-ir
```

See also [Scene Extraction](../../docs/en/learn/scene-extraction.md), [Runtime and Scene Contracts](../../docs/en/reference/runtime-scene.md), and [Architecture](../../docs/en/reference/architecture.md).
