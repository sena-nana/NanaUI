# 模块与分层

本章回答三个基础问题：**`crates/` 下 39 个 crate 各自负责什么**、**依赖为什么只能单向流动**，以及**如何用一条命令核对当前图谱**。其中 37 个是根工作区成员，`nana-icons-tabler` 是独立工作区。

```mermaid
flowchart TB
  App["应用"] --> Facade["nana-ui<br/>薄门面"]
  Facade --> Host["nana-ui-host-desktop<br/>桌面宿主"]
  Facade --> Renderer["nana-ui-renderer<br/>WGPU 绘制与输出"]
  Facade --> Shell["nana-ui-shell<br/>壳层与工作台"]
  Facade --> Widgets["nana-ui-widgets<br/>复合控件"]
  Facade --> Editor["nana-ui-code-editor<br/>编辑器"]

  Host --> Renderer
  Host --> AccessKit["nana-ui-accesskit<br/>AccessKit 投影"]
  Host --> Window["nana-window<br/>原生窗口"]
  Renderer --> Scene["nana-ui-scene<br/>UiScene 与 FramePlan"]
  Renderer --> Headless["nana-ui-headless<br/>文档与程序驱动"]
  Renderer --> GPU["nana-gpu<br/>GPU 合同"]

  Headless --> Runtime["nana-ui-runtime<br/>UiWorld 保留树"]
  Headless --> Scene
  Scene --> IR["nana-ui-scene-ir<br/>共享抽取与绘制 IR"]
  Shell --> Widgets
  Widgets --> Runtime
  Editor --> Runtime
  Runtime --> IR
  Runtime --> Core["nana-ui-core<br/>样式、主题、几何、动效"]
  Runtime --> Text["nana-text<br/>唯一文本引擎"]
  Runtime --> Input["nana-ui-input<br/>规范输入"]
  IR --> Core
  IR --> Text
  AccessKit --> Runtime
```

## 三条架构底线

- **只有一棵权威保留树**：`UiWorld` 位于 `nana-ui-runtime`。控件、文字、输入、焦点、IME 和无障碍语义都围绕它工作，上层 crate 不再复制第二棵树。
- **只有一份场景和文本权威**：Runtime 产出 `nana-ui-scene-ir`，Scene 汇总为 `UiScene`；`nana-text` 是唯一测量、整形与文本布局引擎。
- **边界由依赖方向守住**：Scene 不依赖 Runtime 或 WGPU；Runtime 不反向依赖 widgets、shell、code-editor；CSS 引擎只在构建期进入 `view-codegen`，以及由宿主自行选择链接的 `nana-ui-template`。

## 按职责分为五组

### 1. 产品主线（12）

`nana-ui`、`nana-ui-host-desktop`、`nana-ui-renderer`、`nana-ui-scene`、`nana-ui-scene-ir`、`nana-ui-headless`、`nana-ui-accesskit`、`nana-ui-shell`、`nana-ui-widgets`、`nana-ui-code-editor`、`nana-ui-runtime`、`nana-ui-core`。

这组 crate 把一棵保留树拆成可分别复用的宿主边界：Core 提供共享数据；Runtime 持有树；Widgets/Shell/Editor 组合控件；Scene IR 和 Scene 产出纯数据；Renderer 与 Host 接 GPU 和桌面窗口；AccessKit/Headless 支持非桌面与无窗口宿主。

### 2. 引擎与平台合同（9）

`nana-text`、`nana-ui-css`、`nana-ui-input`、`nana-gpu`、`nana-frame-exchange`、`nana-window`、`nana-ui-platform`、`nana-path`、`nana-diagnostics`。

它们分别守住文本、CSS、输入、GPU、帧交换、原生窗口、平台服务、路径拼写和诊断合同。上层只调用这些能力，不在自己的模块里复制实现。

### 3. 作者工具链（7）

`nana-ui-view-schema` → `nana-ui-view-codegen` → `nana-ui-view-macros` / `nana-ui-sfc` / `nana-ui-script-build`；`nana-ui-template`、`nana-ui-script`、`nana-ui-script-engine`。

`view!` 与 `.vue` 共用同一张控件表和代码生成器；CSS 引擎在构建期编译样式，产物仍是普通的 Style Model 数据和视图函数调用。`nana-ui-template` 不走这条链：它在应用运行时装载插件或用户提供的、不含代码的 `.vue` 文件，只能使用宿主允许的内容，结果同样是 Runtime 视图函数和 Style Model 数据。`nana-ui-script` 与 `nana-ui-script-build` 是 [TypeScript 脚本](/reference/ts-script)的原型，用 QuickJS 执行 `.vue` 里的 TS；只有写了这种脚本的应用才链接它，框架 crate 不得依赖。

### 4. 富内容与资源（8）

`nana-ui-charts`、`nana-ui-diagram`、`nana-ui-viewport3d`、`nana-svg-raster`、`nana-icons-tabler`、`nana-app-icon`、`nana-package`、`nana-packager`。

这组 crate 处理图表、Mermaid、3D、SVG、图标、应用图标和资源打包，不拥有界面树或第二个产品绘制管线。

### 5. 开发与测试（2）

`nana-ui-dev` 负责仅限 debug 的热重载；`nana-ui-devtools` 负责无头会话、检查与离屏快照。CPU 像素回读只允许出现在 devtools 的离屏路径。

## 依赖怎样流动

根工作区 38 个 crate 之间共有 **157 条普通路径依赖边**（含可选依赖），独立的 `nana-icons-tabler → nana-ui-core` 再加 1 条，合计 **158 条**。全部沿上层到下层流动，无环；`dev-dependencies` 不计入产品边。

核对命令：

```bash
cargo metadata --format-version 1 --no-deps --locked
```

`packages[].dependencies` 中带本地 `path`、`kind = null` 的边就是普通依赖；`kind = "dev"` 只属于测试。

```text
nana-app-icon          → nana-ui-platform [optional]
nana-diagnostics       → （零工作区依赖）
nana-frame-exchange    → nana-gpu
nana-gpu               → nana-diagnostics
nana-icons-tabler      → nana-ui-core（独立工作区）
nana-package           → （零工作区依赖）
nana-packager          → nana-app-icon, nana-package
nana-path              → （零工作区依赖）
nana-svg-raster        → （零工作区依赖）
nana-text              → nana-ui-core, nana-svg-raster [optional]
nana-ui                → nana-diagnostics, nana-frame-exchange [optional], nana-gpu [optional],
                         nana-icons-tabler [optional],
                         nana-package [optional], nana-text, nana-ui-accesskit [optional],
                         nana-ui-charts [optional], nana-ui-code-editor, nana-ui-core,
                         nana-ui-headless, nana-ui-host-desktop [optional], nana-ui-input,
                         nana-ui-platform, nana-ui-renderer [optional], nana-ui-runtime,
                         nana-ui-scene, nana-ui-scene-ir, nana-ui-shell, nana-ui-widgets,
                         nana-window [optional]
nana-ui-accesskit      → nana-ui-core, nana-ui-runtime
nana-ui-charts         → nana-ui-core
nana-ui-code-editor    → nana-text, nana-ui-core, nana-ui-input, nana-ui-runtime,
                         nana-ui-scene-ir
nana-ui-core           → nana-diagnostics
nana-ui-css            → nana-ui-core
nana-ui-dev            → nana-ui, nana-ui-core, nana-ui-sfc [optional]
nana-ui-devtools       → nana-gpu [optional], nana-text, nana-ui-accesskit [optional],
                         nana-ui-core, nana-ui-headless [optional], nana-ui-platform [optional],
                         nana-ui-renderer [optional], nana-ui-runtime, nana-ui-scene [optional],
                         nana-ui-scene-ir [optional], nana-ui-shell [optional], nana-ui-widgets [optional]
nana-ui-diagram        → nana-ui-core
nana-ui-headless       → nana-diagnostics, nana-text, nana-ui-core, nana-ui-input,
                         nana-ui-platform, nana-ui-runtime, nana-ui-scene, nana-ui-scene-ir
nana-ui-host-desktop   → nana-app-icon, nana-diagnostics, nana-frame-exchange, nana-gpu,
                         nana-text, nana-ui-accesskit, nana-ui-code-editor [optional],
                         nana-ui-core, nana-ui-headless, nana-ui-input, nana-ui-platform,
                         nana-ui-renderer, nana-ui-runtime, nana-ui-scene, nana-ui-scene-ir,
                         nana-ui-shell, nana-window
nana-ui-input          → nana-diagnostics, nana-ui-core
nana-ui-platform       → nana-diagnostics, nana-path, nana-ui-core, nana-ui-input
nana-ui-renderer       → nana-diagnostics, nana-frame-exchange, nana-gpu, nana-package [optional],
                         nana-svg-raster [optional], nana-text, nana-ui-charts [optional],
                         nana-ui-core, nana-ui-headless, nana-ui-input, nana-ui-platform,
                         nana-ui-runtime, nana-ui-scene, nana-ui-scene-ir
nana-ui-runtime        → nana-diagnostics, nana-text, nana-ui-core, nana-ui-input,
                         nana-ui-scene-ir, nana-ui-view-macros [optional], nana-ui-view-schema
nana-ui-scene          → nana-diagnostics, nana-ui-core, nana-ui-scene-ir
nana-ui-scene-ir       → nana-text, nana-ui-core
nana-ui-script         → nana-ui-core, nana-ui-platform, nana-ui-runtime, nana-ui-script-engine,
                         nana-ui-shell, nana-ui-view-codegen [optional], nana-ui-view-schema,
                         nana-ui-widgets
nana-ui-script-build   → nana-ui-script-engine, nana-ui-view-codegen, nana-ui-view-schema
nana-ui-script-engine  → （零工作区依赖）
nana-ui-sfc            → nana-ui-view-codegen
nana-ui-shell          → nana-diagnostics, nana-ui-core, nana-ui-input, nana-ui-platform,
                         nana-ui-runtime, nana-ui-scene-ir, nana-ui-view-schema, nana-ui-widgets
nana-ui-template       → nana-ui-core, nana-ui-css, nana-ui-runtime, nana-ui-widgets
nana-ui-view-codegen   → nana-ui-core, nana-ui-css, nana-ui-view-schema
nana-ui-view-macros    → nana-ui-view-codegen
nana-ui-view-schema    → （零工作区依赖）
nana-ui-viewport3d     → nana-gpu, nana-ui-core, nana-ui-host-desktop [optional],
                         nana-ui-renderer, nana-ui-runtime
nana-ui-widgets        → nana-diagnostics, nana-text, nana-ui-charts [optional], nana-ui-core,
                         nana-ui-diagram [optional], nana-ui-input, nana-ui-platform,
                         nana-ui-runtime, nana-ui-scene-ir, nana-ui-view-schema
nana-window            → nana-diagnostics, nana-ui-core, nana-ui-platform
```

## 遇到新依赖时先问三件事

1. 它是不是加入了第二套保留树、文本引擎、CSS 引擎或 GPU 所有权？
2. 依赖箭头有没有反转，例如让 Runtime 反向依赖 widgets，或让 Scene 依赖 WGPU？
3. 新能力是否可以留在消费者、构建工具或上层宿主中，而不下沉到公共合同？

如果三个答案都是否，再看是否应归入现有能力岛；否则先把边界画进 Mermaid，再改 `Cargo.toml`。

## 接着读

- [39 crate 覆盖矩阵](/learn/coverage-matrix)：逐个 crate 的职责、主章与关键入口。
- [合同与不变量](/learn/contracts-and-invariants)：分层守护的架构合同。
- [运行原理](/architecture/)：从输入到像素的端到端流程。
- [架构合同](/reference/architecture)：面向维护者的边界全文。
