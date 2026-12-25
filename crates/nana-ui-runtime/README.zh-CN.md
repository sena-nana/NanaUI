# nana-ui-runtime

[English](README.md) · 简体中文

NanaUI 的保留式运行时，与渲染后端无关。

`UiWorld` 是界面树的唯一权威：节点身份、拓扑和逻辑状态都在这里，对外只暴露 `StableNodeId`。修改以 `UiMutation` 排进 `MutationQueue`，在帧边界整批校验、原子提交。在这棵树上，本 crate 实现了布局、输入路由、焦点、IME、无障碍语义、动效、浮层基建与核心内置原语（`Stack`、`Button`、`TextInput`、`TextArea`、`Table`、`ScrollView` 等）。`GpuTextureView`、`GpuView`、`CustomRenderNode` 这类 GPU 内容节点也在这里声明，和其他节点一样参与布局和命中测试。

`view` 模块提供声明式写法：信号直接更新它绑定的节点字段，不重新渲染，也不做 diff。

本 crate 不持有窗口、Surface 或 GPU 设备，也不解析 CSS。高级控件、工作台壳层与代码编辑器位于 [`nana-ui-widgets`](../nana-ui-widgets)、[`nana-ui-shell`](../nana-ui-shell) 与 [`nana-ui-code-editor`](../nana-ui-code-editor)；`RuntimeDocument` 位于 [`nana-ui-headless`](../nana-ui-headless)；场景保留在 [`nana-ui-scene`](../nana-ui-scene)；绘制在 [`nana-ui-renderer`](../nana-ui-renderer)；桌面宿主在 [`nana-ui-host-desktop`](../nana-ui-host-desktop)（经 `nana_ui` 统一重导出）。

## 示例

```rust
use nana_ui_runtime::view::{IntoView, button, column, signal};
use nana_ui_runtime::{AppContext, DocumentId};

fn counter() -> impl IntoView {
    let count = signal(0u64);
    column().gap(12.0).children((
        nana_ui_runtime::text!("计数 {count}"),
        button("加一").on_activate(move || count.update(|c| *c += 1)),
    ))
}

let mut cx = AppContext::new();
let document = DocumentId::new(1).unwrap();
let view = cx.mount_view_root(document, counter).unwrap();
```

## Features

默认不开启任何 feature（`default = []`）。

- `icu`（可选）：用 ICU4X 和编译进来的 CLDR 数据格式化数字、日期和复数；关闭后用 `PlainFormatter`。
- `view-macro`：`view!` 模板宏。
- `reactive-trace`：记录响应式更新的因果链，回答“为什么更新”。

可选控件与壳层组件族（`calendar`、`charts`、`reorder-list`、`rich-text`、`area-layout`、`dock` 等）位于 [`nana-ui-widgets`](../nana-ui-widgets) 与 [`nana-ui-shell`](../nana-ui-shell)，代码语法高亮位于 [`nana-ui-code-editor`](../nana-ui-code-editor)。`snippet-transforms`（正则 snippet 变换，`fancy-regex`）由该 crate 的同名 feature 打开。`layout-verify` 和 `benchmark` 只用于测试与基准。

## 测试

```bash
cargo test -p nana-ui-runtime
cargo test -p nana-ui-runtime --features view-macro --test contracts --test perf_contracts -- view_macro view_stack theme_layout
```

`view_macro`、`view_stack` 和 `theme_layout` 不带 `view-macro` 时会编译为空并显示通过。基准需要 `benchmark` feature：

```bash
cargo run --release -p nana-ui-runtime --features benchmark --bin nana-runtime-benchmark
```

其余命令见 [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml)。

更多内容见 [运行时保留树](../../docs/learn/runtime-tree.md)、[响应式视图](../../docs/reference/reactive-view.md)、[布局与特性迁移指南](../../docs/guide/migration-layout-and-features.md) 和 [Runtime 与 Scene 合同](../../docs/reference/runtime-scene.md)。
