# Modules and layers

This chapter answers three basic questions: **what each of the 39 crates under `crates/` owns**, **why dependencies flow in only one direction**, and **how to verify the current graph with one command**. Thirty-seven crates belong to the root workspace; `nana-icons-tabler` is a standalone workspace.

```mermaid
flowchart TB
  App["Application"] --> Facade["nana-ui<br/>thin umbrella facade"]
  Facade --> Host["nana-ui-host-desktop<br/>desktop host"]
  Facade --> Renderer["nana-ui-renderer<br/>WGPU paint and output"]
  Facade --> Shell["nana-ui-shell<br/>shell and workspace"]
  Facade --> Widgets["nana-ui-widgets<br/>composite controls"]
  Facade --> Editor["nana-ui-code-editor<br/>code and rich-text editors"]

  Host --> Renderer
  Host --> AccessKit["nana-ui-accesskit<br/>AccessKit projection"]
  Host --> Window["nana-window<br/>native windows"]
  Renderer --> Scene["nana-ui-scene<br/>UiScene and FramePlan"]
  Renderer --> Headless["nana-ui-headless<br/>document and program driver"]
  Renderer --> GPU["nana-gpu<br/>GPU contracts"]

  Headless --> Runtime["nana-ui-runtime<br/>UiWorld retained tree"]
  Headless --> Scene
  Scene --> IR["nana-ui-scene-ir<br/>shared extraction and paint IR"]
  Shell --> Widgets
  Widgets --> Runtime
  Editor --> Runtime
  Runtime --> IR
  Runtime --> Core["nana-ui-core<br/>style, theme, geometry, motion"]
  Runtime --> Text["nana-text<br/>single text engine"]
  Runtime --> Input["nana-ui-input<br/>canonical input"]
  IR --> Core
  IR --> Text
  AccessKit --> Runtime
```

## Three architectural invariants

- **One authoritative retained tree**: `UiWorld` lives in `nana-ui-runtime`. Controls, text, input, focus, IME, and accessibility semantics all work around it; upper crates never keep a second tree.
- **One scene and text authority**: Runtime emits `nana-ui-scene-ir`, Scene builds `UiScene`, and `nana-text` is the only measurement, shaping, and text-layout engine.
- **Boundaries are enforced by dependency direction**: Scene never depends on Runtime or WGPU; Runtime never depends back on widgets, shell, or code-editor; the CSS engine enters only through `view-codegen` at build time and through `nana-ui-template`, which a host links by choice.

## Five responsibility groups

### 1. Product spine (12)

`nana-ui`, `nana-ui-host-desktop`, `nana-ui-renderer`, `nana-ui-scene`, `nana-ui-scene-ir`, `nana-ui-headless`, `nana-ui-accesskit`, `nana-ui-shell`, `nana-ui-widgets`, `nana-ui-code-editor`, `nana-ui-runtime`, `nana-ui-core`.

These crates split one retained UI product into reusable host boundaries: Core owns shared data; Runtime owns the tree; Widgets/Shell/Editor compose controls; Scene IR and Scene emit pure data; Renderer and Host connect GPU and desktop windows; AccessKit and Headless support headless and non-desktop hosts.

### 2. Engines and platform contracts (9)

`nana-text`, `nana-ui-css`, `nana-ui-input`, `nana-gpu`, `nana-frame-exchange`, `nana-window`, `nana-ui-platform`, `nana-path`, `nana-diagnostics`.

They own text, CSS, input, GPU, frame exchange, native windows, platform services, path spelling, and diagnostics. Upper layers call these contracts instead of copying their implementations.

### 3. Authoring toolchain (7)

`nana-ui-view-schema` → `nana-ui-view-codegen` → `nana-ui-view-macros` / `nana-ui-sfc` / `nana-ui-script-build`; `nana-ui-template`, `nana-ui-script`, `nana-ui-script-engine`.

`view!` and `.vue` share one control table and one code generator. The CSS parser runs at build time and emits ordinary Style Model data and view-function calls. `nana-ui-template` is not on that path: it loads code-free `.vue` files from a plugin or a user while the application runs, limited to what the host allows, and ends in the same Runtime view functions and Style Model data. `nana-ui-script` and `nana-ui-script-build` are a prototype of [TypeScript scripts](/reference/ts-script) in `.vue` files, run by QuickJS; only an application that writes them links it, and no framework crate may.

### 4. Rich content and assets (8)

`nana-ui-charts`, `nana-ui-diagram`, `nana-ui-viewport3d`, `nana-svg-raster`, `nana-icons-tabler`, `nana-app-icon`, `nana-package`, `nana-packager`.

These crates provide charts, Mermaid, 3D, SVG, icon catalogs, application icons, and packaging. None owns a UI tree or a second product paint pipeline.

### 5. Development and testing (2)

`nana-ui-dev` owns debug-only hot reload. `nana-ui-devtools` owns headless sessions, inspection, and offscreen snapshots. CPU pixel readback is allowed only in devtools' offscreen path.

## How dependencies flow

The 38 root-workspace crates under `crates/` declare **157 normal path-dependency edges** (including optional dependencies). The standalone `nana-icons-tabler → nana-ui-core` adds one more, for **158 total**. Every edge points from an upper layer to a lower layer and the graph is acyclic. `dev-dependencies` are not product edges.

Verify the graph with:

```bash
cargo metadata --format-version 1 --no-deps --locked
```

In `packages[].dependencies`, entries with a local `path` and `kind = null` are normal dependencies; `kind = "dev"` belongs only to tests.

```text
nana-app-icon          → nana-ui-platform [optional]
nana-diagnostics       → (no workspace dependency)
nana-frame-exchange    → nana-gpu
nana-gpu               → nana-diagnostics
nana-icons-tabler      → nana-ui-core (standalone workspace)
nana-package           → (no workspace dependency)
nana-packager          → nana-app-icon, nana-package
nana-path              → (no workspace dependency)
nana-svg-raster        → (no workspace dependency)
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
nana-ui-script-engine  → (no workspace dependencies)
nana-ui-sfc            → nana-ui-view-codegen
nana-ui-shell          → nana-diagnostics, nana-ui-core, nana-ui-input, nana-ui-platform,
                         nana-ui-runtime, nana-ui-scene-ir, nana-ui-view-schema, nana-ui-widgets
nana-ui-template       → nana-ui-core, nana-ui-css, nana-ui-runtime, nana-ui-widgets
nana-ui-view-codegen   → nana-ui-core, nana-ui-css, nana-ui-view-schema
nana-ui-view-macros    → nana-ui-view-codegen
nana-ui-view-schema    → (no workspace dependency)
nana-ui-viewport3d     → nana-gpu, nana-ui-core, nana-ui-host-desktop [optional],
                         nana-ui-renderer, nana-ui-runtime
nana-ui-widgets        → nana-diagnostics, nana-text, nana-ui-charts [optional], nana-ui-core,
                         nana-ui-diagram [optional], nana-ui-input, nana-ui-platform,
                         nana-ui-runtime, nana-ui-scene-ir, nana-ui-view-schema
nana-window            → nana-diagnostics, nana-ui-core, nana-ui-platform
```

## Three questions before adding a dependency

1. Would it introduce a second retained tree, text engine, CSS engine, or GPU owner?
2. Would the arrow reverse an established boundary, such as Runtime depending on widgets or Scene depending on WGPU?
3. Could the capability stay in the consumer, build tool, or upper host instead of moving into a shared contract?

If all three answers are no, check whether it belongs in an existing capability island; otherwise draw the boundary in Mermaid before changing `Cargo.toml`.

## Continue reading

- [39-crate coverage matrix](/learn/coverage-matrix): responsibility, primary chapter, and key entry points for each crate.
- [Contracts and invariants](/learn/contracts-and-invariants): the architecture guarded by these layers.
- [Runtime overview](/architecture/): the end-to-end flow from input to pixels.
- [Architecture contracts](/reference/architecture): the maintainer-facing boundary specification.
