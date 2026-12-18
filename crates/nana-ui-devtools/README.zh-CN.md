# nana-ui-devtools

[English](README.md) · 简体中文

NanaUI 的无头会话与离屏快照，给开发工具和测试用。

它能在不开窗的情况下运行一个 Rust 视图文档，注入指针、键盘和滚动输入，导出无障碍树，截图并做像素比对。输入走 Runtime 的规范输入路由，没有旁路。会话通过 JSON-lines 协议对外，`nana-runtime-agent` 二进制可以驱动内置夹具；应用要驱动自己的文档，在 dev 二进制里调用 `agent::cli::runtime_main`，或为自己的会话实现 `AgentSession`。

截图需要 CPU 回读，这条路径只存在于本 crate 的 `offscreen` 模块，产品呈现不经过这里。热重载的开发入口在 [`nana-ui-dev`](../nana-ui-dev)。

## Features

不开 feature 时本 crate 是空的。`runtime-agent` 包含 `offscreen`；`headless-host` 与 `capture` 建在 `runtime-agent` 之上，`inspect-overlay` 与 `reactive-trace` 则独立组合：

- `offscreen`：离屏绘制与 CPU 回读，读写 PNG。
- `runtime-agent`：在 `offscreen` 之上加 JSON 协议、`RuntimeAgentSession` 和命令行。
- `headless-host`：在 `runtime-agent` 之上加 `HeadlessHost`，按原生宿主的钩子顺序运行整个 `RuntimeProgram`（并提供可控时钟与稳态推进、目标定位、命中测试、场景探针、视图检查、直通 PNG 导出与像素比对）。
- `capture`：在 `runtime-agent` 之上加 schema-2 声明式批量录帧器（`capture` 模块）与无损直通 Alpha WebP 导出（`write_painter_webp` / `write_webp_with_metadata`），以及 `nana-runtime-agent --capture <batch.json>`。
- `components`：链接控件与壳层组件族，供组件夹具和录帧测试使用；存在可选后端时还会向 `nana-ui-renderer` 转发 `charts`。
- `reactive-trace`：在 `runtime-agent` 视图检查结果与 `inspect-overlay` 信号追踪中附带节点最近一次变化的原因（可与 `inspect-overlay` 单独搭配，不拉入 `offscreen` 或 GPU crate）。

这条链之外，`inspect-overlay`（只依赖 Runtime，不含 GPU）给开发期宿主一个窗口内实时检查叠加层：`inspect::InspectOverlay` 把文档转成绘制数据——指针下节点的 margin、border、padding、content 四层盒子和尺寸标签、最近一次布局重算过的节点（布局缓存未命中；没高亮的已布局节点复用了缓存）、经 `UiWorld::inspect_motion()` 读取的活跃动效轨道（CPU/GPU 求值后端、合成层、回退原因、实时 `MotionHandle`、`next_deadline` 及 `OverlayFrame::motion_rows` 面板行），以及悬停节点的绑定位置和布局原因，开 `reactive-trace` 时再附上最近一次修补它的信号写入。矩形和标签由宿主画在自己那一帧之上，保留树和场景里不增加任何东西。叠加层关闭时 `update` 在第一个判断就返回：不分配、不做命中测试、没有要画的东西。

## 示例

```bash
cargo run -p nana-ui-devtools --features runtime-agent --bin nana-runtime-agent -- \
  --fixture counter --a11y
```

## 测试

```bash
cargo test -p nana-ui-devtools --features runtime-agent
cargo test -p nana-ui-devtools --features inspect-overlay,reactive-trace --lib inspect
```

没有可用 GPU 适配器时，像素类测试直接返回。其余检查见 [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml)。

更多内容见 [开发期热重载合同](../../docs/reference/hot-reload.md) 和 [证据清单](../../docs/learn/evidence-checklist.md)。
