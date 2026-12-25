# nana-ui-scene

English · [简体中文](README.zh-CN.md)

Turns Scene IR extraction deltas into a drawable scene with no WGPU or `nana-ui-runtime` dependency.

`UiScene` retains primitives per node and slot, rebuilds only dirty subtrees, and takes a translation fast path on pure scrolls. Compositor layers, opacity groups, and the frame plan are also decided here; all outputs are pure data.

Devices, textures, and pipelines live in `SceneWgpuPainter` inside [`nana-ui-renderer`](../nana-ui-renderer) (`RuntimeDocument` lives in [`nana-ui-headless`](../nana-ui-headless), and both are re-exported by [`nana-ui`](../nana-ui)), while layout and hit testing live in [`nana-ui-runtime`](../nana-ui-runtime), and shared extraction/GPU/widget-visual IR contracts live in [`nana-ui-scene-ir`](../nana-ui-scene-ir).

## Example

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

`MeasureTextShaper` performs font-free approximate measurement; use `nana_ui::runtime::NanaTextEngineShaper` for real font shaping.

## Features

No features are enabled by default (`default = []`).

- `test-counters`: exposes internal scene update counters used by tests and performance audits; it is not part of the product API.

## Tests

```bash
cargo test -p nana-ui-scene
cargo test -p nana-ui --features components --test scene_contracts
cargo run --release -p nana-ui --features benchmark --bin nana-dirty-frame-benchmark
```

Some integration tests require matching component family features; without them they compile empty and pass. Remaining commands are in [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml).

See also [Scene Extraction](../../docs/en/learn/scene-extraction.md), [Layout and Feature Migration](../../docs/en/guide/migration-layout-and-features.md), and [Runtime and Scene Contracts](../../docs/en/reference/runtime-scene.md).
