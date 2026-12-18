---
title: The 26-crate coverage matrix
---

# 26-crate coverage matrix: which chapter covers each crate, and what to look up

This page is the **complete reference ledger** for the [Modules](/learn/) section: for all **26** crates under `crates/` (25 workspace members plus standalone `nana-icons-tabler`), each crate gets a four-part description — **responsibility boundary**, **dependency direction**, **key entry types**, and **primary chapter** — plus a read-only verification command you can rerun.

```mermaid
flowchart TD
  Entry["Locate a crate by task"] --> Product["Product path<br/>core / runtime / scene / nana-ui"]
  Entry --> Engines["Single-authority engines<br/>text / css / input / gpu / charts / diagram"]
  Entry --> Tooling["Authoring and platform<br/>view-schema / codegen / macros / sfc / window / platform"]
  Entry --> Support["Assets and tools<br/>package / dev / devtools / viewport3d"]
  Product --> Read["Open its owning chapter"]
  Engines --> Read
  Tooling --> Read
  Support --> Read
```

```powershell
# Count the directories under crates/ (should print 26)
(Get-ChildItem crates -Directory).Count
```

## 1. Mainline crates (4 on the product path + 1 text engine)

| Crate | Role in one line | Primary chapter | Dependency direction | Key entry points | Read-only verification command |
| --- | --- | --- | --- | --- | --- |
| **`nana-ui-core`** | Framework-wide shared vocabulary: Style Model, geometry, themes, Motion IR, WorkspaceModel, `WorkCounters` | [Core contracts](/learn/core-contracts) | In: `nana-diagnostics`; Out: nearly every upper-layer crate | `LayoutStyle` (`box_layout.rs`), `SemanticColorRole` (`style_model.rs`), `WorkCounters` (`work.rs`) | `cargo tree -p nana-ui-core --depth 1` |
| **`nana-ui-runtime`** | The single authoritative retained tree `UiWorld`: paged storage, 5-context layout, input routing, focus, IME, accessibility, Shell/Dock/AreaLayout | [Retained tree](/learn/runtime-tree) · [Layout engine](/learn/runtime-layout) · [Input path](/learn/runtime-input) · [Workspace](/learn/workspace-shell-dock) | In: `view-schema`, `core`, `text`, `input`, `diagnostics`, optional `charts` / `diagram` / `view-macros`; Out: `nana-ui`, `scene`, `devtools` | `UiWorld` (`world.rs`), `UiMutation` (`mutation.rs`), `AppContext` (`framework.rs`) | `rg "pub struct UiWorld" crates/nana-ui-runtime/src/world.rs` |
| **`nana-ui-scene`** | Backend-neutral drawable scene `UiScene` and frame program `FramePlan`, with no GPU or charts dependency | [Scene extraction](/learn/scene-extraction) | In: `runtime`, `core`, `diagnostics`, optional `text` (benchmark); **no** `gpu` / `css` / `charts` dependency | `UiScene` (`scene.rs`), `apply_delta` (`scene.rs`), `RuntimeDocument::flush` (`runtime_document.rs`) | `cargo tree -p nana-ui-scene --depth 1` |
| **`nana-ui`** | Host adapter: `SceneWgpuPainter`, host frame scheduling, window services, accessibility backend, headless output (`default = []`) | [GPU and frames](/learn/gpu-frame) · [Windows and platforms](/learn/window-platform) | In: required `core`, `text`, `input`, `platform`, `runtime`, `scene`, `diagnostics`; optional `gpu`, `window`, `frame-exchange`, `svg-raster`, `package`, `charts`, `icons` | `SceneWgpuPainter` (`scene_paint/mod.rs`), `run_runtime_with` (`scene_host.rs`) | `rg "pub struct SceneWgpuPainter" crates/nana-ui/src/scene_paint/mod.rs` |
| **`nana-text`** | The product's only text engine: font matching, OpenType shaping, UAX #14 line breaking, retained layout handles | [Text engine](/learn/text-engine) | In: `nana-ui-core`, `fontdb`, `skrifa`, `harfrust`, `unicode-*`; Out: `runtime`, `nana-ui`, `scene` (benchmark) | `TextEngine` (`engine.rs`), `Shaper` (`shaping/shaper.rs`), `Layouter` (`layout/engine.rs`) | `cargo test -p nana-text` |

## 2. Engine and contract crates (CSS / input / GPU / frame exchange, 4)

| Crate | Role in one line | Primary chapter | Dependency direction | Key entry points and source anchors | Read-only verification command |
| --- | --- | --- | --- | --- | --- |
| **`nana-ui-css`** | The only CSS lexer/parser/cascade and `StyleOp` codegen engine (zero external dependencies) | [CSS engine](/learn/css-engine) | In: `core` only; Out: `view-codegen` (build time) | `parse_stylesheet` (`cascade.rs`), `compile_declarations` (`properties/mod.rs`), `emit_style_ops_rust` (`codegen.rs`) | `cargo tree -p nana-ui-css --depth 1` |
| **`nana-ui-input`** | Canonical input events, bounded endpoints, the sequencer and the `HostServices` contract | [Input path](/learn/runtime-input) | In: `core`, `diagnostics`; Out: `runtime` (the only routing consumer), `platform` (re-export) | `CanonicalInputEvent` (`canonical.rs`), `InputEndpoint`, `HostServices` (`host_services.rs`) | `cargo tree --workspace -i nana-ui-input --edges normal` |
| **`nana-gpu`** | GPU backend contract: `GpuContext` / `FrameContext` / `GpuTexture`, generations and submission order | [GPU and frames](/learn/gpu-frame) | In: `diagnostics`; Out: `nana-ui`, `devtools`, `frame-exchange` (through `__framework`) | `GpuContext` (`context.rs`), `FrameContext` (`frame.rs`) | `rg "pub struct GpuContext" crates/nana-gpu/src/context.rs` |
| **`nana-frame-exchange`** | Cross-thread bounded latest-frame exchange that owns neither the UI device nor submission rights | [GPU and frames](/learn/gpu-frame) | In: `gpu` (through `__framework`); Out: `nana-ui` (`FrameBinding`) | `FrameExchange` (`lib.rs`), `FrameLease` | `rg "copy_texture_to_texture" crates/nana-frame-exchange/src/lib.rs` |

## 3. Window and platform crates (2)

| Crate | Role in one line | Primary chapter | Dependency direction | Key entry points and source anchors | Read-only verification command |
| --- | --- | --- | --- | --- | --- |
| **`nana-ui-platform`** | Platform-neutral contracts: window descriptors/events/commands, input re-export, `fetch`/WebSocket/clipboard/paths | [Windows and platforms](/learn/window-platform) | In: `core`, `input`, `diagnostics`, `ureq`, `url`, `arboard`; Out: each host layer | `WindowDescriptor` (`window.rs`), `WindowEvent`, `WindowCommand` | `cargo tree -p nana-ui-platform --depth 1` |
| **`nana-window`** | Native window execution: handles, system materials, frameless chrome, scaling, fullscreen, Underlay, headless `WebSurface`, `WindowDescriptor::parent` | [Windows and platforms](/learn/window-platform) | In: `nana-ui-core`, `nana-ui-platform`, `window-vibrancy`, `url`; Out: `nana-ui` | `apply_system_material` (`material.rs`), `prepare_client_chrome` (`chrome.rs`) | `rg "pub fn apply_system_material" crates/nana-window/src/material.rs` |

## 4. Authoring toolchain crates (4)

| Crate | Role in one line | Primary chapter | Dependency direction | Key entry points and source anchors | Read-only verification command |
| --- | --- | --- | --- | --- | --- |
| **`nana-ui-view-schema`** | The single description table for built-in controls, `for_each_control!` | [Authoring toolchain](/learn/toolchain) | In: zero dependencies; Out: consumed by both `runtime` and `view-codegen` | `for_each_control!` (`lib.rs`) | Read `crates/nana-ui-view-schema/src/lib.rs` |
| **`nana-ui-view-macros`** | `view!` / `css!` / `stylesheet!` proc-macro entry points | [Authoring toolchain](/learn/toolchain) | In: `view-codegen`; Out: `runtime` (`view-macro` feature) | `view!` (`lib.rs`), `css!`, `stylesheet!` | `rg "^pub fn" crates/nana-ui-view-macros/src/lib.rs` |
| **`nana-ui-view-codegen`** | Expands templates into declarative view functions, and calls the CSS engine at build time to compile styles | [Authoring toolchain](/learn/toolchain) | In: `core`, `css`, `view-schema` | `expand` (`lib.rs`), `compile_styles` (`style.rs`) | `rg "use nana_ui_css" crates/nana-ui-view-codegen/src/style.rs` |
| **`nana-ui-sfc`** | `.vue` single-file component (Rust script) build-time compiler | [Authoring toolchain](/learn/toolchain) | In: `view-codegen` (generated code points at `runtime` through paths) | `Compiler` (`lib.rs`), `component()` (`lib.rs`) | `rg "pub struct Compiler" crates/nana-ui-sfc/src/lib.rs` |

## 5. Supporting crates (11)

| Crate | Role in one line | Primary chapter | Dependency direction | Key entry points and source anchors | Read-only verification command |
| --- | --- | --- | --- | --- | --- |
| **`nana-ui-charts`** | Chart model: `ChartOption`, scales, layout, hit testing and GPU mark arrays | [Supporting crates](/learn/supporting-crates) | In: only `core` + `bytemuck`; Out: `runtime`, `diagram`, `nana-ui` | `ChartOption` (`option.rs`), `ChartMarks` (`marks.rs`) | Read `crates/nana-ui-charts/Cargo.toml` |
| **`nana-ui-diagram`** | Native Mermaid diagram engine: 34 diagram families (`DiagramKind::ALL`) parsing, layout, and theme-neutral vector display lists | [Supporting crates](/learn/supporting-crates) | In: `core`, `charts`; Out: `runtime` (`rich-text` / `diagram` features) | `DiagramKind` (`lib.rs`), `DiagramScene` (`ir/mod.rs`), `families/` | Read `crates/nana-ui-diagram/src/lib.rs` |
| **`nana-ui-viewport3d`** | Optional lightweight 3D preview viewport: orbit camera, basic geometry/materials/lighting, glTF and ray picking, published to a `TextureSlot` | [Supporting crates](/learn/supporting-crates) | In: `nana-gpu`, `nana-ui`; Out: opt-in application dependency, not re-exported by `nana-ui` | `Scene3d` / `OrbitCamera` (`lib.rs`), `model-viewer` example | `cargo test -p nana-ui-viewport3d` |
| **`nana-diagnostics`** | `event!` / `metric!` / `fault!` / `span!` macros and static descriptors | [Supporting crates](/learn/supporting-crates) | In: zero ordinary dependencies; Out: the whole product line, starting at `core` | `event!` (`lib.rs`), the descriptor table in `framework.rs` | `rg "never renumber" crates/nana-diagnostics/src/framework.rs` |
| **`nana-svg-raster`** | CPU-side SVG rasterization (`resvg → pixmap`) | [Supporting crates](/learn/supporting-crates) | In: `resvg 0.48.1`; Out: `nana-ui` | `rasterize_document` (`lib.rs`) | `rg "pub fn rasterize" crates/nana-svg-raster/src/lib.rs` |
| **`nana-app-icon`** | Default application icon, PNG/ICO/ICNS encoding and Windows PE resource embedding | [Supporting crates](/learn/supporting-crates) | In: `platform` (optional), `image`, `flate2`, `embed-resource` | `rasterize` (`mark.rs`) | `rg "feature" crates/nana-app-icon/Cargo.toml` |
| **`nana-icons-tabler`** | Auto-generated Tabler vector icon constant table (about 323k lines) | [Supporting crates](/learn/supporting-crates) | In: the icon types from `core`; not a workspace member, trimmed by the linker on reference | the `*_ICON: IconData` constant family | Read the header comment of `crates/nana-icons-tabler/src/lib.rs` |
| **`nana-package`** | Runtime read-only side of the packaging contract (parses `package.json` and `.nrpack`) | [Supporting crates](/learn/supporting-crates) | In: pure Rust (`blake3`, `ruzstd` and so on); Out: `nana-ui` | `PackReader` (`pack/reader.rs`), `ResourceClass` (`pack/mod.rs`) | Read `crates/nana-package/src/lib.rs` |
| **`nana-packager`** | Build-side packaging CLI (9 subcommands; `USAGE` is the argument authority) | [Supporting crates](/learn/supporting-crates) | In: `nana-package`, `nana-app-icon`, the C `zstd` encoder; not shipped with the application | `USAGE` and command dispatch (`main.rs`) | `rg 'const USAGE\|Some\("package"\)' crates/nana-packager/src/main.rs` |
| **`nana-ui-dev`** | Shared development-time hot-reload foundation (release/dist builds hit `compile_error!` outright) | [Supporting crates](/learn/supporting-crates) | In: `ui`, `core`, optional `devtools` / `sfc` | `ReloadRequest` (`lib.rs`), the compile-time gate (`lib.rs`) | `rg "compile_error" crates/nana-ui-dev/src/lib.rs` |
| **`nana-ui-devtools`** | Development-time headless Agent automation sessions and offscreen snapshots | [Supporting crates](/learn/supporting-crates) | In: `core`, `platform`, `ui`, `scene`, `gpu` | `AgentSession` (`agent/session.rs`), `RuntimeAgentSession` (`agent/runtime.rs`) | `rg "product-facing UI" crates/nana-ui-devtools/src/lib.rs` |

## Coverage statistics

The five groups above total `5 + 4 + 2 + 4 + 11 = 26`, covering all 26 crates under `crates/` (25 workspace members plus standalone `nana-icons-tabler`), 100%.

## Further reading

- [Modules and layers](/learn/modules-and-layers): the full dependency table for the 26 crates and the list of 64 ordinary dependency edges
- [Evidence checklist](/learn/evidence-checklist): read-only verification commands and measured readings for the key architecture claims
- [Modules overview](/learn/): the map of all chapters, organized by learning path
