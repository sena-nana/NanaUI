# nana-ui-scene

[English](README.md) · 简体中文

把 Scene IR 抽取增量变成可绘制的场景，不依赖 WGPU 或 `nana-ui-runtime`。

`UiScene` 按节点和槽位保留图元，只重建脏子树，纯滚动走平移快路径。合成层、透明度组和帧计划也在这里决定，产出的都是纯数据。

设备、纹理和管线在绘制时由 [`nana-ui-renderer`](../nana-ui-renderer) 的 `SceneWgpuPainter` 解析（`RuntimeDocument` 位于 [`nana-ui-headless`](../nana-ui-headless)，两者均经 [`nana-ui`](../nana-ui) 重导出），布局和命中测试在 [`nana-ui-runtime`](../nana-ui-runtime)，共享的抽取/GPU/控件视觉 IR 合同在 [`nana-ui-scene-ir`](../nana-ui-scene-ir)。

## 示例

```rust
use nana_ui::RuntimeDocument;
use nana_ui::runtime::{DocumentId, LayoutViewport, MeasureTextShaper, Stack};

let id = DocumentId::new(1).unwrap();
let mut runtime = RuntimeDocument::new(id);
runtime
    .context_mut()
    .create_component(id, Stack::column(0.0))
    .unwrap();

runtime
    .flush(LayoutViewport::new(320.0, 240.0), &mut MeasureTextShaper)
    .unwrap();
let scene = runtime.scene();
```

`MeasureTextShaper` 是不经过字体的近似测量；要按真实字体排版，用 `nana_ui::runtime::NanaTextEngineShaper`。

## Features

默认不开启任何 feature（`default = []`）。

- `test-counters`：暴露测试与性能审计使用的内部场景更新计数器，不属于产品 API。

## 测试

```bash
cargo test -p nana-ui-scene
cargo test -p nana-ui --features components --test scene_contracts
cargo run --release -p nana-ui --features benchmark --bin nana-dirty-frame-benchmark
```

部分集成测试需要对应的控件族 feature，否则编译为空并显示通过。其余命令见 [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml)。

更多内容见 [Scene 提取](../../docs/learn/scene-extraction.md)、[布局与特性迁移指南](../../docs/guide/migration-layout-and-features.md) 和 [Runtime 与 Scene 合同](../../docs/reference/runtime-scene.md)。
