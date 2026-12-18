---
title: 26 crate 覆盖矩阵
---

# 26 Crate 覆盖矩阵：每个 Crate 在哪一章、查什么

本页是 [模块](/learn/) 板块的**全量检索底账**：`crates/` 下全部 **26** 个 crate（25 个工作区成员 + 独立图标包 `nana-icons-tabler`），每个 crate 均给出**职责边界**、**依赖方向**、**关键入口类型** 与 **归属主章**，并附带可复跑的只读核对命令。

```mermaid
flowchart TD
  Entry["按任务定位 crate"] --> Product["产品主线<br/>core / runtime / scene / nana-ui"]
  Entry --> Engines["权威引擎<br/>text / css / input / gpu / charts / diagram"]
  Entry --> Tooling["编写与平台<br/>view-schema / codegen / macros / sfc / window / platform"]
  Entry --> Support["资产与工具<br/>package / dev / devtools / viewport3d"]
  Product --> Read["跳到归属章节"]
  Engines --> Read
  Tooling --> Read
  Support --> Read
```

```powershell
# 清点 crates/ 下的目录数（应输出 26）
(Get-ChildItem crates -Directory).Count
```

## 1. 主线 Crate（产品路径 4 个 + 文本引擎 1 个）

| Crate | 一句话职责 | 归属主章 | 依赖方向 | 关键入口 | 只读核对命令 |
| --- | --- | --- | --- | --- | --- |
| **`nana-ui-core`** | 全框架共享词汇：Style Model、几何、主题、Motion IR、WorkspaceModel、`WorkCounters` | [核心合同](/learn/core-contracts) | 入：`nana-diagnostics`；出：几乎全部上层 crate | `LayoutStyle`（`box_layout.rs`）、`SemanticColorRole`（`style_model.rs`）、`WorkCounters`（`work.rs`） | `cargo tree -p nana-ui-core --depth 1` |
| **`nana-ui-runtime`** | 唯一权威保留树 `UiWorld`：分页节点存储、五上下文布局、输入路由、焦点、IME、无障碍、Shell/Dock/AreaLayout | [保留树](/learn/runtime-tree) · [布局引擎](/learn/runtime-layout) · [输入链路](/learn/runtime-input) · [工作台](/learn/workspace-shell-dock) | 入：`view-schema`、`core`、`text`、`input`、`diagnostics`，可选 `charts` / `diagram` / `view-macros`；出：`nana-ui`、`scene`、`devtools` | `UiWorld`（`world.rs`）、`UiMutation`（`mutation.rs`）、`AppContext`（`framework.rs`） | `rg "pub struct UiWorld" crates/nana-ui-runtime/src/world.rs` |
| **`nana-ui-scene`** | 后端中立绘制图 `UiScene` 与帧程序 `FramePlan`，不依赖 GPU 与图表模型 | [Scene 提取](/learn/scene-extraction) | 入：`runtime`、`core`、`diagnostics`、可选 `text`（benchmark）；**无** `gpu` / `css` / `charts` 依赖 | `UiScene`（`scene.rs`）、`apply_delta`（`scene.rs`）、`RuntimeDocument::flush`（`runtime_document.rs`） | `cargo tree -p nana-ui-scene --depth 1` |
| **`nana-ui`** | 宿主适配器：`SceneWgpuPainter`、宿主一帧调度、窗口服务、无障碍后端、无窗口输出（`default = []`） | [GPU 与帧](/learn/gpu-frame) · [窗口与平台](/learn/window-platform) | 入：必选 `core` / `text` / `input` / `platform` / `runtime` / `scene` / `diagnostics`，可选 `gpu` / `window` / `frame-exchange` / `svg-raster` / `package` / `charts` / `icons` | `SceneWgpuPainter`（`scene_paint/mod.rs`）、`run_runtime_with`（`scene_host.rs`） | `rg "pub struct SceneWgpuPainter" crates/nana-ui/src/scene_paint/mod.rs` |
| **`nana-text`** | 产品唯一文本引擎：字体匹配、OpenType 整形、UAX #14 折行、保留布局句柄 | [文本引擎](/learn/text-engine) | 入：`nana-ui-core`、`fontdb`、`skrifa`、`harfrust`、`unicode-*`；出：`runtime`、`nana-ui`、`scene`（benchmark） | `TextEngine`（`engine.rs`）、`Shaper`（`shaping/shaper.rs`）、`Layouter`（`layout/engine.rs`） | `cargo test -p nana-text` |

## 2. 引擎与合同 Crate（CSS / 输入 / GPU / 帧交换，4 个）

| Crate | 一句话职责 | 归属主章 | 依赖方向 | 关键入口与源码锚点 | 只读核对命令 |
| --- | --- | --- | --- | --- | --- |
| **`nana-ui-css`** | 唯一 CSS 词法/解析/级联与 `StyleOp` 代码生成引擎（零外部依赖） | [CSS 引擎](/learn/css-engine) | 入：仅 `core`；出：`view-codegen`（构建期） | `parse_stylesheet`（`cascade.rs`）、`compile_declarations`（`properties/mod.rs`）、`emit_style_ops_rust`（`codegen.rs`） | `cargo tree -p nana-ui-css --depth 1` |
| **`nana-ui-input`** | 规范输入事件、有界端点、序列器与 `HostServices` 合同 | [输入链路](/learn/runtime-input) | 入：`core`、`diagnostics`；出：`runtime`（唯一路由消费方）、`platform`（再导出） | `CanonicalInputEvent`（`canonical.rs`）、`InputEndpoint`、`HostServices`（`host_services.rs`） | `cargo tree --workspace -i nana-ui-input --edges normal` |
| **`nana-gpu`** | GPU 后端合同：`GpuContext` / `FrameContext` / `GpuTexture`、代际与提交顺序 | [GPU 与帧](/learn/gpu-frame) | 入：`diagnostics`；出：`nana-ui`、`devtools`、`frame-exchange`（经 `__framework`） | `GpuContext`（`context.rs`）、`FrameContext`（`frame.rs`） | `rg "pub struct GpuContext" crates/nana-gpu/src/context.rs` |
| **`nana-frame-exchange`** | 跨线程有界最新帧交换，不拥有 UI 设备或提交权 | [GPU 与帧](/learn/gpu-frame) | 入：`gpu`（经 `__framework`）；出：`nana-ui`（`FrameBinding`） | `FrameExchange`（`lib.rs`）、`FrameLease` | `rg "copy_texture_to_texture" crates/nana-frame-exchange/src/lib.rs` |

## 3. 窗口与平台 Crate（2 个）

| Crate | 一句话职责 | 归属主章 | 依赖方向 | 关键入口与源码锚点 | 只读核对命令 |
| --- | --- | --- | --- | --- | --- |
| **`nana-ui-platform`** | 平台中立合同：窗口描述符/事件/命令、输入再导出、`fetch`/WebSocket/剪贴板/路径 | [窗口与平台](/learn/window-platform) | 入：`core`、`input`、`diagnostics`、`ureq`、`url`、`arboard`；出：各宿主层 | `WindowDescriptor`（`window.rs`）、`WindowEvent`、`WindowCommand` | `cargo tree -p nana-ui-platform --depth 1` |
| **`nana-window`** | 原生窗口执行：句柄、系统材质、无框 chrome、缩放、全屏、Underlay、无头 `WebSurface`、`WindowDescriptor::parent` | [窗口与平台](/learn/window-platform) | 入：`nana-ui-core`、`nana-ui-platform`、`window-vibrancy`、`url`；出：`nana-ui` | `apply_system_material`（`material.rs`）、`prepare_client_chrome`（`chrome.rs`） | `rg "pub fn apply_system_material" crates/nana-window/src/material.rs` |

## 4. 作者工具链 Crate（4 个）

| Crate | 一句话职责 | 归属主章 | 依赖方向 | 关键入口与源码锚点 | 只读核对命令 |
| --- | --- | --- | --- | --- | --- |
| **`nana-ui-view-schema`** | 内置控件唯一描述表 `for_each_control!` | [作者工具链](/learn/toolchain) | 入：零依赖；出：`runtime` 与 `view-codegen` 同时消费 | `for_each_control!`（`lib.rs`） | 阅读 `crates/nana-ui-view-schema/src/lib.rs` |
| **`nana-ui-view-macros`** | `view!` / `css!` / `stylesheet!` 过程宏入口 | [作者工具链](/learn/toolchain) | 入：`view-codegen`；出：`runtime`（`view-macro` feature） | `view!`（`lib.rs`）、`css!`、`stylesheet!` | `rg "^pub fn" crates/nana-ui-view-macros/src/lib.rs` |
| **`nana-ui-view-codegen`** | 模板展开为声明式视图函数，并在构建时调用 CSS 引擎编译样式 | [作者工具链](/learn/toolchain) | 入：`core`、`css`、`view-schema` | `expand`（`lib.rs`）、`compile_styles`（`style.rs`） | `rg "use nana_ui_css" crates/nana-ui-view-codegen/src/style.rs` |
| **`nana-ui-sfc`** | `.vue` 单文件组件（Rust 脚本）构建期编译器 | [作者工具链](/learn/toolchain) | 入：`view-codegen`（生成代码通过路径指向 `runtime`） | `Compiler`（`lib.rs`）、`component()`（`lib.rs`） | `rg "pub struct Compiler" crates/nana-ui-sfc/src/lib.rs` |

## 5. 外围支撑 Crate（11 个）

| Crate | 一句话职责 | 归属主章 | 依赖方向 | 关键入口与源码锚点 | 只读核对命令 |
| --- | --- | --- | --- | --- | --- |
| **`nana-ui-charts`** | 图表模型：`ChartOption`、刻度、布局、命中与 GPU 标记数组 | [外围支撑](/learn/supporting-crates) | 入：仅 `core` + `bytemuck`；出：`runtime`、`diagram`、`nana-ui` | `ChartOption`（`option.rs`）、`ChartMarks`（`marks.rs`） | 查看 `crates/nana-ui-charts/Cargo.toml` |
| **`nana-ui-diagram`** | 原生 Mermaid 图表引擎：34 种图表家族（`DiagramKind::ALL`）解析、布局与主题无关矢量显示列表 | [外围支撑](/learn/supporting-crates) | 入：`core`、`charts`；出：`runtime`（`rich-text` / `diagram` feature） | `DiagramKind`（`lib.rs`）、`DiagramScene`（`ir/mod.rs`）、`families/` | 查看 `crates/nana-ui-diagram/src/lib.rs` |
| **`nana-ui-viewport3d`** | 可选轻量 3D 预览视口：轨道相机、基础几何/材质/光照、glTF 与射线拾取，输出 `TextureSlot` | [外围支撑](/learn/supporting-crates) | 入：`nana-gpu`、`nana-ui`；出：由应用选择性依赖，不由 `nana-ui` 再导出 | `Scene3d` / `OrbitCamera`（`lib.rs`）、`model-viewer` 示例 | `cargo test -p nana-ui-viewport3d` |
| **`nana-diagnostics`** | `event!` / `metric!` / `fault!` / `span!` 宏与静态描述符 | [外围支撑](/learn/supporting-crates) | 入：零普通依赖；出：`core` 起整条产品线 | `event!`（`lib.rs`）、`framework.rs` 描述符表 | `rg "never renumber" crates/nana-diagnostics/src/framework.rs` |
| **`nana-svg-raster`** | CPU 侧 SVG 栅格化（`resvg → pixmap`） | [外围支撑](/learn/supporting-crates) | 入：`resvg 0.48.1`；出：`nana-ui` | `rasterize_document`（`lib.rs`） | `rg "pub fn rasterize" crates/nana-svg-raster/src/lib.rs` |
| **`nana-app-icon`** | 默认应用图标、PNG/ICO/ICNS 编码与 Windows PE 资源嵌入 | [外围支撑](/learn/supporting-crates) | 入：`platform`（optional）、`image`、`flate2`、`embed-resource` | `rasterize`（`mark.rs`） | `rg "feature" crates/nana-app-icon/Cargo.toml` |
| **`nana-icons-tabler`** | 自动生成的 Tabler 矢量图标常量表（约 32.3 万行） | [外围支撑](/learn/supporting-crates) | 入：`core` 的图标类型；非 workspace member，由链接器按引用裁剪 | `*_ICON: IconData` 常量族 | 查看 `crates/nana-icons-tabler/src/lib.rs` 头部注释 |
| **`nana-package`** | 打包契约运行时只读侧（解析 `package.json` 与 `.nrpack`） | [外围支撑](/learn/supporting-crates) | 入：纯 Rust（`blake3`、`ruzstd` 等）；出：`nana-ui` | `PackReader`（`pack/reader.rs`）、`ResourceClass`（`pack/mod.rs`） | 查看 `crates/nana-package/src/lib.rs` |
| **`nana-packager`** | 打包构建侧 CLI（9 个子命令，`USAGE` 是参数权威） | [外围支撑](/learn/supporting-crates) | 入：`nana-package`、`nana-app-icon`、C `zstd` 编码器；不随应用分发 | `USAGE` 与子命令分发（`main.rs`） | `rg 'const USAGE\|Some\("package"\)' crates/nana-packager/src/main.rs` |
| **`nana-ui-dev`** | 开发期热重载公共底座（release/dist 构建直接 `compile_error!`） | [外围支撑](/learn/supporting-crates) | 入：`ui`、`core`、可选 `devtools` / `sfc` | `ReloadRequest`（`lib.rs`）、编译期门禁（`lib.rs`） | `rg "compile_error" crates/nana-ui-dev/src/lib.rs` |
| **`nana-ui-devtools`** | 开发期无头 Agent 自动化会话与离屏快照 | [外围支撑](/learn/supporting-crates) | 入：`core`、`platform`、`ui`、`scene`、`gpu` | `AgentSession`（`agent/session.rs`）、`RuntimeAgentSession`（`agent/runtime.rs`） | `rg "product-facing UI" crates/nana-ui-devtools/src/lib.rs` |

## 覆盖统计

上表五个分组合计 `5 + 4 + 2 + 4 + 11 = 26`，100% 覆盖 `crates/` 下的全部 26 个 crate（25 个工作区成员 + 独立 `nana-icons-tabler`）。

## 延伸阅读

- [模块与分层](/learn/modules-and-layers)：26 个 crate 的依赖层级总表与 64 条普通依赖边清单
- [证据清单](/learn/evidence-checklist)：关键架构断言的只读核对命令与实跑读数
- [模块总览](/learn/)：按学习路径组织的全部章节地图
