# nana-ui-scene-ir

[English](README.md) · 简体中文

由 `nana-ui-runtime`、`nana-ui-scene` 与 `nana-ui` 共享的后端中立保留场景 IR。

本 crate 定义抽取合同（`ExtractedNode`、`ExtractedMove`）、类型化 GPU 内容节点（`SceneGpuNode`：`HostTexture`、`CustomPass`、`InlineGpu`）、保留矢量录制（`PaintRecording`）、控件视觉输出（`WidgetPaintOutput`），以及共享的文本、几何、粘性定位、绘制与样式 IR。它只依赖 `nana-ui-core` 与 `nana-text`，不依赖 `wgpu`、`nana-ui-css`、窗口层或 Runtime。

Runtime 产生这些值，Scene 用它们构建 `UiScene`，Renderer 解释录制的图元；任何一层都不需要建立第二棵 UI 树或第二套文本模型。

## Features

默认不开启任何 feature（`default = []`）。

## 测试

```bash
cargo test -p nana-ui-scene-ir
```

更多内容见 [Scene 提取](../../docs/learn/scene-extraction.md)、[Runtime 与 Scene 合同](../../docs/reference/runtime-scene.md) 和 [架构](../../docs/reference/architecture.md)。
