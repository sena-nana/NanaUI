---
title: 39 crate 覆盖矩阵
---

# 39 Crate 覆盖矩阵：每个 Crate 在哪一章、查什么

本页是 [模块](/learn/) 板块的全量检索底账：`crates/` 下全部 **39** 个 crate（38 个工作区成员 + 独立图标包 `nana-icons-tabler`）逐一给出职责、依赖方向、归属章节和关键入口。依赖关系与 [模块与分层](/learn/modules-and-layers) 一致。

```mermaid
flowchart LR
  Entry["按问题定位 Crate"] --> Spine["产品主线 12"]
  Entry --> Engine["引擎与平台 9"]
  Entry --> Author["作者工具链 4"]
  Entry --> Asset["富内容与资源 8"]
  Entry --> Dev["开发与测试 2"]
  Spine --> Read["跳到职责表与主章"]
  Engine --> Read
  Author --> Read
  Asset --> Read
  Dev --> Read
```

## 1. 产品主线（12）

| Crate | 一句话职责 | 依赖方向 | 归属主章与关键入口 |
| --- | --- | --- | --- |
| `nana-ui` | 面向应用的薄门面，按 feature 转发并重导出各层能力 | 出：host、renderer、runtime、scene、widgets、shell、editor 等 | [应用 API](/reference/application-api) · `NanaApplication`、`nana_ui::runtime`、`nana_ui::view!` |
| `nana-ui-host-desktop` | 桌面 `winit` 事件循环、原生窗口与平台 AccessKit 宿主 | 入：renderer、runtime、shell、window、accesskit；不反向依赖门面 | [窗口与平台](/learn/window-platform) · `run_runtime`、`HostedAccessibility`、`ApplicationState` |
| `nana-ui-renderer` | WGPU 场景绘制、设备/Surface 引导与无窗口呈现边界 | 入：scene、headless、runtime、gpu、frame-exchange；无 `winit` / `nana-window` | [GPU 与帧](/learn/gpu-frame) · `SceneWgpuPainter`、`SurfaceBootstrap`、`PresentationDriver` |
| `nana-ui-scene` | 把场景 IR 增量变成可绘制 `UiScene` 与帧计划 | 入：core、scene-ir、diagnostics；不依赖 runtime 或 WGPU | [Scene 提取](/learn/scene-extraction) · `UiScene`、`FramePlan` |
| `nana-ui-scene-ir` | Runtime、Scene、Renderer 共享的抽取、GPU 和控件视觉 IR | 入：core、text；无 Runtime、WGPU 或 CSS 依赖 | [Scene 提取](/learn/scene-extraction) · `ExtractedNode`、`SceneGpuNode`、`WidgetPaintOutput` |
| `nana-ui-headless` | 无宿主 `RuntimeDocument`、程序回合驱动与文本/任务服务 | 入：runtime、scene、scene-ir、platform | [输出与帧](/reference/output) · `RuntimeDocument`、`ProgramDriver`、`HeadlessRuntime` |
| `nana-ui-accesskit` | 从保留树投影 AccessKit `TreeUpdate` | 入：runtime、core；不依赖平台适配器或窗口 | [无障碍](/guide/scaling/accessibility) · `AccessibilityProjector`、`AccessTreeProjector` |
| `nana-ui-shell` | 应用壳、工作台、Dock、区域布局与设置页组件 | 入：widgets、runtime、scene-ir；可依赖 widgets，不可反向 | [工作台、Shell 与 Dock](/learn/workspace-shell-dock) · `AppShell`、`DesktopShell`、`Workspace`、`Dock` |
| `nana-ui-widgets` | 复合控件、虚拟化容器和 feature 门控控件族 | 入：runtime、scene-ir、schema、platform；可选 charts/diagram | [组件参考](/reference/components) · `Chart`、`DiagramView`、`ReorderList`、`ToastStack` |
| `nana-ui-code-editor` | 代码编辑器、富文本编辑器、查找替换与语法高亮 | 入：runtime、text、input、scene-ir | [组件参考](/reference/components) · `CodeEditor`、`RichTextEditor`、`FindReplaceBar` |
| `nana-ui-runtime` | 唯一保留树 `UiWorld`、核心原语、布局、输入、焦点、IME | 入：core、scene-ir、text、input、schema；不反向依赖上层组件 | [保留树](/learn/runtime-tree) · [布局](/learn/runtime-layout) · [输入](/learn/runtime-input) |
| `nana-ui-core` | 全框架共享的样式、主题、几何、动效与基础语义 | 入：diagnostics；出：几乎所有上层 crate | [核心合同](/learn/core-contracts) · `LayoutStyle`、`ThemeDefinition`、`MotionTrack` |

## 2. 引擎与平台合同（9）

| Crate | 一句话职责 | 依赖方向 | 归属主章与关键入口 |
| --- | --- | --- | --- |
| `nana-text` | 唯一文本测量、OpenType 整形、折行、字形定位与栅格化 | 入：core；可选 svg-raster | [文本引擎](/learn/text-engine) · `TextEngine`、`TextLayout`、`nana_text::raster` |
| `nana-ui-css` | 唯一 CSS 解析、选择器、级联与 Style Op 生成器 | 入：core；出：构建期 view-codegen、template | [CSS 引擎](/learn/css-engine) · `parse_stylesheet`、`compile_declarations` |
| `nana-ui-input` | 规范输入事件、序列化、有界端点与宿主服务合同 | 入：core、diagnostics | [输入链路](/learn/runtime-input) · `CanonicalInputEvent`、`HostServices` |
| `nana-gpu` | 与后端无关的 `GpuContext`、`FrameContext`、纹理和提交合同 | 入：diagnostics；出：renderer、host、frame-exchange | [GPU 与帧](/learn/gpu-frame) · `GpuContext`、`FrameContext`、`GpuTexture` |
| `nana-frame-exchange` | 跨线程有界最新帧交换与租约，不拥有设备或提交权 | 入：gpu | [GPU 与帧](/learn/gpu-frame) · `FrameExchange`、`FrameLease` |
| `nana-window` | 原生窗口句柄、系统材质、标题栏 chrome、缩放、全屏与 WebSurface | 入：core、platform、diagnostics | [窗口与平台](/learn/window-platform) · 原生材质、`WebSurface`、父子窗口排序 |
| `nana-ui-platform` | 与原生句柄无关的窗口、剪贴板、拉取、持久化、材质与启动合同 | 入：core、input、path、diagnostics | [窗口与平台](/learn/window-platform) · `WindowDescriptor`、`ApplicationPaths` |
| `nana-path` | 纯 `std` 路径规范化、词法清理与只读展示文本合同 | 入：零工作区依赖 | [窗口与平台](/learn/window-platform) · 路径清理、`PathText` 展示合同 |
| `nana-diagnostics` | 低开销结构化事件、指标、故障、飞行记录与 `.nlog` | 入：零工作区依赖；被各层消费 | [诊断](/reference/diagnostics) · `event!`、`metric!`、`fault!`、`span!` |

## 3. 作者工具链（8）

| Crate | 一句话职责 | 依赖方向 | 归属主章与关键入口 |
| --- | --- | --- | --- |
| `nana-ui-view-schema` | 内置控件、属性和标签的唯一 schema 表 | 入：零工作区依赖；出：codegen、runtime、widgets | [作者工具链](/learn/toolchain) · `for_each_control!` |
| `nana-ui-view-codegen` | 把模板元素树展开为视图调用，并在构建期编译样式 | 入：core、css、view-schema | [作者工具链](/learn/toolchain) · `expand`、`compile_styles` |
| `nana-ui-view-macros` | `view!`、`css!`、`stylesheet!`、`#[component]` 与 `#[derive(Store)]` | 入：view-codegen | [响应式视图](/reference/reactive-view) · 过程宏入口 |
| `nana-ui-sfc` | 把 Rust 脚本 `.vue` 单文件组件编译成视图函数 | 入：view-codegen | [作者工具链](/learn/toolchain) · `Compiler`、`component()` |
| `nana-ui-template` | 运行时装载不含代码的 `.vue` 模板，按宿主的允许清单显示成控件 | 入：core、css、runtime、widgets；只由需要它的宿主链接 | [声明式视图](/reference/reactive-view#运行时装载的模板) · `Template`、`AllowList`、`Instance` |
| `nana-ui-script` | 原型：用 QuickJS 执行 `.vue` 里的 TypeScript 脚本，结构、控件和布局仍在 Rust | 入：core、platform、runtime、script-engine、shell、view-schema、widgets，`dev` 再加 view-codegen；只由使用它的应用链接 | [TypeScript 脚本](/reference/ts-script) · [能写什么](/reference/ts-script-templates) · `Script`、`Bundle`、`watch` |
| `nana-ui-script-build` | 原型：在 `build.rs` 里为 TS 页面用到的控件生成绑定，并把脚本编译成字节码 | 入：script-engine、view-codegen、view-schema；仅构建期 | [TypeScript 脚本](/reference/ts-script) · `Bindings` |
| `nana-ui-script-engine` | 原型：封装 QuickJS，定义 JS 与 Rust 共用的编号和构建格式 | 无工作区依赖；只由 `nana-ui-script` 与 `nana-ui-script-build` 链接 | [TypeScript 脚本](/reference/ts-script#保留更换的余地) · `Engine`、`protocol` |

## 4. 富内容与资源（8）

| Crate | 一句话职责 | 依赖方向 | 归属主章与关键入口 |
| --- | --- | --- | --- |
| `nana-ui-charts` | ECharts 形状的图表模型、刻度、布局、命中与 GPU 标记数组 | 入：core；出：widgets、renderer | [图表](/components/chart) · `ChartOption`、`ChartMarks` |
| `nana-ui-diagram` | 原生 Mermaid 解析、布局与主题无关矢量显示列表，覆盖 34 族 | 入：core；出：widgets 可选族 | [图表引擎](/reference/diagram-engine) · `DiagramKind`、`DiagramScene` |
| `nana-ui-viewport3d` | 可选轻量 3D 预览：轨道相机、射线拾取与离屏纹理输出 | 入：renderer、runtime、gpu、core；不由门面重导出 | [组件：Texture](/components/texture) · `Scene3d`、`OrbitCamera` |
| `nana-svg-raster` | CPU SVG 栅格化为 RGBA8 位图 | 入：零工作区依赖；供 text/renderer 可选消费 | [资源与图片](/reference/application-api) · `rasterize_document` |
| `nana-icons-tabler` | 自动生成的 Tabler 矢量图标常量目录 | 入：core；独立工作区，未引用常量由链接器剔除 | [图标目录](/components/icon-glyph) · `IconData` 常量族 |
| `nana-app-icon` | 默认应用图标、PNG/ICO/ICNS 编码与平台资源嵌入 | 入：platform 可选；出：host、packager | [打包](/reference/packaging) · 图标编码与嵌入 |
| `nana-package` | 运行时只读资源包：清单、`.nrpack`、内容键与发布者签名 | 入：零工作区依赖 | [打包](/reference/packaging) · `PackReader`、资源类别 |
| `nana-packager` | 构建期打包、校验、签名、增量与平台产物 CLI | 入：package、app-icon；不随应用发布 | [打包](/reference/packaging) · `package` / `validate` / `keygen` 等命令 |

## 5. 开发与测试（2）

| Crate | 一句话职责 | 依赖方向 | 归属主章与关键入口 |
| --- | --- | --- | --- |
| `nana-ui-dev` | 仅限 debug 的热重载监视与增量重编底座 | 入：ui、core；可选 sfc | [热重载](/reference/hot-reload) · `ReloadRequest`、模板热替换 |
| `nana-ui-devtools` | 无头 Agent 会话、离屏截图、协议捕获与检查叠层 | 入：runtime；可选 renderer/headless/widgets/shell | [测试](/reference/testing) · `RuntimeAgentSession`、`HeadlessHost`、`InspectOverlay` |

## 覆盖统计

五组分别为 `12 + 9 + 8 + 8 + 2 = 39`，100% 覆盖 `crates/` 下的全部 39 个 crate，即 38 个工作区成员与独立 `nana-icons-tabler`。

## 延伸阅读

- [模块与分层](/learn/modules-and-layers)：完整普通依赖边与 Mermaid 主线图。
- [合同与不变量](/learn/contracts-and-invariants)：这些模块共同守护的边界。
- [证据清单](/learn/evidence-checklist)：用于复核当前源码树的只读命令。
