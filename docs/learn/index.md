---
title: 模块
---

# 模块

这里是 NanaUI 的模块地图。它回答三个问题：**一个功能属于哪个 crate**、**它处在唯一产品路径的哪一段**、**修改它会影响谁**。应用怎么用控件请从 [指南](/guide/introduction) 开始；要直接查签名与约束，请进 [参考](/reference/how-it-works)。

## 整体结构

```mermaid
flowchart TB
  Core["nana-ui-core<br/>共享数据合同"] --> Runtime["nana-ui-runtime<br/>UiWorld"]
  Runtime --> Scene["nana-ui-scene<br/>UiScene / FramePlan"]
  Scene --> Host["nana-ui<br/>宿主适配与 SceneWgpuPainter"]
  Host --> Frame["宿主 FrameContext → Surface"]
```

构建期的 Rust、`view!`、`css!` 和 `.vue` 最终只产出一份 Style Model 补丁与视图函数，在运行期汇入同一个 `nana-ui-runtime`。主线只有四层运行期权威：`nana-ui-runtime` 持有 `UiWorld`，`nana-ui-scene` 持有 `UiScene`，`nana-ui` 把 Scene 录进宿主帧，`nana-gpu` 规定宿主设备和帧的生命周期。`nana-text` 向 Runtime 提供唯一的文本测量与排版，`nana-ui-input` 提供规范输入，`nana-ui-charts` / `nana-ui-diagram` 提供领域模型，`nana-ui-platform` / `nana-window` 由宿主侧接入。CSS、文本、输入、图表、平台各自只有一个权威实现。

## 按任务进入

| 你想完成的事 | 先读 | 再读 |
| --- | --- | --- |
| 第一次运行应用 | [快速开始](/guide/quick-start) | [框架如何运行](/reference/how-it-works) |
| 写界面和响应式状态 | [指南](/guide/introduction) | [组件目录](/components/) |
| 理解状态怎样变成像素 | [端到端数据流](/learn/flows) | [一帧的生命周期](/architecture/frame) |
| 改保留树、布局或输入 | [保留树](/learn/runtime-tree) | [布局](/learn/runtime-layout) · [输入](/learn/runtime-input) |
| 接实时 GPU 画面 | [运行原理：实时画面](/architecture/gpu) | [GPU 与帧生命周期](/learn/gpu-frame) |
| 改 CSS、文本或工具链 | [模块与分层](/learn/modules-and-layers) | [CSS](/learn/css-engine) · [文本](/learn/text-engine) · [作者工具链](/learn/toolchain) |
| 查完整边界合同 | [合同与不变量](/learn/contracts-and-invariants) | [架构合同](/reference/architecture) |

## 模块分类

### 产品主线

```mermaid
flowchart LR
  Core["nana-ui-core<br/>数据合同"] --> Runtime["nana-ui-runtime<br/>UiWorld"] --> Scene["nana-ui-scene<br/>UiScene"] --> Host["nana-ui<br/>宿主适配与绘制"]
```

| 模块 | 负责 | 明确不负责 | 深入阅读 |
| --- | --- | --- | --- |
| `nana-ui-core` | Style Model、主题、几何、Workspace 模型、Motion IR | CSS 解析、布局求解、节点状态 | [核心模型](/learn/core-contracts) |
| `nana-ui-runtime` | `UiWorld`、布局、命中、焦点、IME、无障碍、内置控件和壳层 | GPU 设备、窗口句柄、绘制 API | [Runtime 章节](/learn/runtime-tree) |
| `nana-ui-scene` | 从 `UiWorld` 增量抽取 `UiScene` 与 `FramePlan` | WGPU、窗口、业务状态 | [Scene 提取](/learn/scene-extraction) |
| `nana-ui` | 宿主适配、`SceneWgpuPainter`、`run_runtime`、窗口与 GPU 连接 | 第二棵 UI 树、第二套设备 | [GPU 与帧](/learn/gpu-frame) |

### 唯一权威引擎与合同

| 模块 | 唯一权威 | 消费方 | 深入阅读 |
| --- | --- | --- | --- |
| `nana-text` | 字体匹配、OpenType 整形、行布局、字形落位 | Runtime 测量、Painter 绘制 | [文本引擎](/learn/text-engine) |
| `nana-ui-css` | CSS 解析、选择器匹配、级联和 Style Model 映射 | 仅构建期 `view-codegen` | [CSS 引擎](/learn/css-engine) |
| `nana-ui-input` | 规范输入事件、序列器、端点和 `HostServices` | Runtime 的唯一输入路由 | [输入链路](/learn/runtime-input) |
| `nana-gpu` | `GpuContext`、`FrameContext`、`GpuTexture` | 宿主、Painter、帧交换 | [GPU 与帧](/learn/gpu-frame) |
| `nana-frame-exchange` | 有界最新帧池、跨线程租约与载荷 | 独立 GPU 生产者、窗口侧绑定 | [GPU 与帧](/learn/gpu-frame) |
| `nana-ui-charts` | ECharts 形状的图表模型、布局、命中和 GPU 标记 | Runtime `Chart`、Painter 管线 | [外围 crate](/learn/supporting-crates) |
| `nana-ui-diagram` | Mermaid 解析、布局和主题无关矢量显示列表 | Markdown、`DiagramView`、Scene 自绘 | [外围 crate](/learn/supporting-crates) |
| `nana-diagnostics` | 零 I/O 的静态诊断描述符与记录合同 | 所有框架层 | [外围 crate](/learn/supporting-crates) |

### 作者工具链

```mermaid
flowchart LR
  Schema["nana-ui-view-schema<br/>唯一控件表"] --> Codegen["nana-ui-view-codegen"]
  CSS["nana-ui-css"] --> Codegen
  Codegen --> Macros["nana-ui-view-macros<br/>view! / css! / stylesheet!"]
  Codegen --> SFC["nana-ui-sfc<br/>.vue 编译器"]
  Macros --> Runtime["nana-ui-runtime"]
  SFC --> Runtime
```

- [作者入口](/learn/authoring-paths)：Rust 与 `.vue` 两条写法在哪里汇合。
- [编译工具链](/learn/toolchain)：schema、codegen、宏和 SFC 编译器各自负责什么。
- `nana-ui-view-schema`、`nana-ui-view-codegen`、`nana-ui-view-macros`、`nana-ui-sfc` 都只服务构建期，不进入产品运行时。

### 平台、窗口与宿主

- `nana-ui-platform` 定义平台中立的窗口、路径、剪贴板和服务合同，并再导出输入合同。
- `nana-window` 封装原生窗口、材质、客户区 chrome、辅助窗口、IME 与 `WebSurface`；原始句柄不会进入普通控件。
- `nana-app-icon` 负责应用图标编码与嵌入。
- 详细关系见 [窗口与平台](/learn/window-platform) 与 [窗口参考](/reference/window)。

### 资产、打包与开发工具

- `nana-svg-raster`、`nana-icons-tabler`、`nana-ui-viewport3d` 提供可选的资产与 3D 能力。
- `nana-package` 是资源包的运行时读侧；`nana-packager` 是构建期写侧和校验 CLI。
- `nana-ui-dev`、`nana-ui-devtools` 只服务开发期热重载、无头验证和诊断，不成为产品 UI 的壳。
- 逐项职责见 [外围 crate](/learn/supporting-crates) 与 [26 crate 覆盖矩阵](/learn/coverage-matrix)。

## 文档分工

| 板块 | 主要读者 | 回答的问题 |
| --- | --- | --- |
| [指南](/guide/introduction) | 应用开发者 | 怎么写界面、状态、样式和打包配置 |
| [组件](/components/) | 应用开发者 | 每个内置控件接受什么、发出什么、归谁持有状态 |
| **模块（本板块）** | 框架贡献者与进阶读者 | 26 个 crate 的边界、内部流程和跨层数据流 |
| [运行原理](/architecture/) | 应用开发者 | 用较短篇幅理解一帧、GPU、文本和窗口 |
| [参考](/reference/how-it-works) | 所有人 | 精确 API、边界合同、预算和验证要求 |

## 继续阅读

<div class="next-steps">
  <a class="next-step" href="/learn/modules-and-layers">
    <p class="next-step-link">模块与分层</p>
    <p class="next-step-caption">查看 26 个 crate 的依赖层级和 64 条普通依赖边。</p>
  </a>
  <a class="next-step" href="/learn/flows">
    <p class="next-step-link">端到端数据流</p>
    <p class="next-step-caption">用四张图串起变更、输入、文本与 GPU 画面。</p>
  </a>
  <a class="next-step" href="/learn/contracts-and-invariants">
    <p class="next-step-link">合同与不变量</p>
    <p class="next-step-caption">记住不能破坏的边界，以及每条规则的强制方式。</p>
  </a>
</div>
