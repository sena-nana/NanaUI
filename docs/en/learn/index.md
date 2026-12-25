---
title: Modules
---

# Modules

This is the module map for NanaUI. It answers three questions: **which crate owns a capability**, **where it sits on the single product path**, and **who is affected when it changes**. To use controls in an application, start with the [Guide](/guide/introduction); for signatures and formal constraints, use the [Reference](/reference/how-it-works).

## Overall structure

```mermaid
flowchart TB
  Core["nana-ui-core<br/>shared data contracts"] --> Runtime["nana-ui-runtime<br/>UiWorld"]
  Runtime --> IR["nana-ui-scene-ir<br/>shared extraction and paint IR"]
  IR --> Scene["nana-ui-scene<br/>UiScene / FramePlan"]
  Scene --> Renderer["nana-ui-renderer<br/>SceneWgpuPainter / output"]
  Renderer --> Host["nana-ui-host-desktop<br/>desktop window host"]
  Host --> Facade["nana-ui<br/>thin facade"]
  Host --> Frame["Host FrameContext → Surface"]
```

Build-time Rust, `view!`, `css!`, and `.vue` authoring produce Style Model patches and view functions that enter `nana-ui-runtime` at runtime. `UiWorld`, shared IR, `UiScene`, `SceneWgpuPainter`, and desktop hosting are owned by `nana-ui-runtime`, `nana-ui-scene-ir`, `nana-ui-scene`, `nana-ui-renderer`, and `nana-ui-host-desktop`; `nana-ui` is only a thin facade, while `nana-gpu` defines the host device and frame lifecycle. `nana-text` is the single text engine, `nana-ui-input` owns canonical input, Widgets/Shell/Editor compose upper controls, and CSS, text, input, charts, and platform integration each have one implementation.

## Start from a task

| Goal | Start here | Continue with |
| --- | --- | --- |
| Run an application for the first time | [Quick start](/guide/quick-start) | [How the framework works](/reference/how-it-works) |
| Build a UI and reactive state | [Guide](/guide/introduction) | [Component catalog](/components/) |
| Follow state to pixels | [End-to-end flows](/learn/flows) | [The life of a frame](/architecture/frame) |
| Change the retained tree, layout, or input | [Retained tree](/learn/runtime-tree) | [Layout](/learn/runtime-layout) · [Input](/learn/runtime-input) |
| Integrate live GPU content | [Runtime walkthrough: GPU](/architecture/gpu) | [GPU and frame lifecycle](/learn/gpu-frame) |
| Change CSS, text, or authoring tools | [Modules and layers](/learn/modules-and-layers) | [CSS](/learn/css-engine) · [Text](/learn/text-engine) · [Authoring toolchain](/learn/toolchain) |
| Check the formal boundaries | [Contracts and invariants](/learn/contracts-and-invariants) | [Architecture contracts](/reference/architecture) |

## Module categories

### Product path

```mermaid
flowchart LR
  Core["nana-ui-core"] --> Runtime["nana-ui-runtime"] --> IR["nana-ui-scene-ir"] --> Scene["nana-ui-scene"] --> Renderer["nana-ui-renderer"] --> Host["nana-ui-host-desktop"] --> Facade["nana-ui"]
```

| Module | Owns | Does not own | Deep dive |
| --- | --- | --- | --- |
| `nana-ui-core` | Style Model, themes, geometry, Motion IR | CSS parsing, layout solving, node state, Workspace | [Core models](/learn/core-contracts) |
| `nana-ui-scene-ir` | Shared extraction, GPU-node, paint-recording, and widget-visual IR | Runtime, Scene, or WGPU ownership | [Scene extraction](/learn/scene-extraction) |
| `nana-ui-runtime` | `UiWorld`, core primitives, layout, hit testing, focus, IME, accessibility semantics | Widgets, shell, editors, GPU, windows | [Runtime chapters](/learn/runtime-tree) |
| `nana-ui-scene` | Turns IR deltas into `UiScene` and `FramePlan` | Runtime, WGPU, windows, business state | [Scene extraction](/learn/scene-extraction) |
| `nana-ui-renderer` | `SceneWgpuPainter`, Surface bootstrap, and windowless output | `winit`, `nana-window`, a second tree | [GPU and frames](/learn/gpu-frame) |
| `nana-ui-host-desktop` / `nana-ui` | Desktop window and AccessKit host / thin facade and feature forwarding | A second UI tree or device | [GPU and frames](/learn/gpu-frame) |

### Single-authority engines and contracts

| Module | Single authority | Consumer | Deep dive |
| --- | --- | --- | --- |
| `nana-text` | Font matching, OpenType shaping, line layout, glyph placement | Runtime measurement, painter drawing | [Text engine](/learn/text-engine) |
| `nana-ui-css` | CSS syntax, selectors, cascade, Style Model mapping | Build-time `view-codegen`, and `nana-ui-template` at run time | [CSS engine](/learn/css-engine) |
| `nana-ui-input` | Canonical events, sequencing, endpoints, `HostServices` | Runtime's single input router | [Input pipeline](/learn/runtime-input) |
| `nana-gpu` | `GpuContext`, `FrameContext`, `GpuTexture` | Host, painter, frame exchange | [GPU and frames](/learn/gpu-frame) |
| `nana-frame-exchange` | Bounded latest-frame pool, cross-thread leases and payloads | GPU producers, window bindings | [GPU and frames](/learn/gpu-frame) |
| `nana-ui-charts` | ECharts-shaped chart model, layout, hit data, GPU marks | `nana-ui-widgets`' `Chart`, Renderer pipelines | [Supporting crates](/learn/supporting-crates) |
| `nana-ui-diagram` | Mermaid parsing, layout, theme-neutral vector display lists | Markdown / `DiagramView` in `nana-ui-widgets`, Scene custom paint | [Supporting crates](/learn/supporting-crates) |
| `nana-diagnostics` | Zero-I/O static diagnostic descriptors | Every framework layer | [Supporting crates](/learn/supporting-crates) |

### Authoring toolchain

```mermaid
flowchart LR
  Schema["nana-ui-view-schema<br/>single control table"] --> Codegen["nana-ui-view-codegen"]
  CSS["nana-ui-css"] --> Codegen
  Codegen --> Macros["nana-ui-view-macros<br/>view! / css! / stylesheet!"]
  Codegen --> SFC["nana-ui-sfc<br/>.vue compiler"]
  Macros --> Runtime["nana-ui-runtime"]
  SFC --> Runtime
```

- [Authoring paths](/learn/authoring-paths): where Rust and `.vue` authoring meet.
- [Compiler toolchain](/learn/toolchain): the separate jobs of schema, codegen, macros, and the SFC compiler.
- `nana-ui-view-schema`, `nana-ui-view-codegen`, `nana-ui-view-macros`, and `nana-ui-sfc` exist at build time and do not become runtime authorities.
- `nana-ui-template` is the exception: it loads code-free `.vue` files at run time, and only hosts that need it link it.

### Platform, windows, and host integration

- `nana-ui-platform` defines platform-neutral window, path, clipboard, and service contracts and re-exports the input contract.
- `nana-window` encapsulates native windows, materials, client chrome, auxiliary windows, IME, and `WebSurface`; raw handles never reach ordinary controls.
- `nana-app-icon` encodes and embeds application icons.
- See [Window and platform](/learn/window-platform) and the [Window reference](/reference/window).

### Assets, packaging, and developer tools

- `nana-svg-raster`, `nana-icons-tabler`, and `nana-ui-viewport3d` provide optional asset and 3D capabilities.
- `nana-package` is the runtime read side of resource packages; `nana-packager` is the build-time writer and validation CLI.
- `nana-ui-dev` and `nana-ui-devtools` serve development hot reload, headless verification, and diagnostics; they are not a product shell.
- See [Supporting crates](/learn/supporting-crates) and the [38-crate coverage matrix](/learn/coverage-matrix).

## Documentation layers

| Section | Primary reader | Question it answers |
| --- | --- | --- |
| [Guide](/guide/introduction) | Application developers | How to write views, state, styles, and packaging configuration |
| [Components](/components/) | Application developers | What each built-in control accepts, emits, and who owns its state |
| **Modules (this section)** | Framework contributors and advanced readers | Boundaries, internal processes, and cross-layer flows across 38 crates |
| [Runtime walkthrough](/architecture/) | Application developers | A shorter explanation of a frame, GPU content, text, and windows |
| [Reference](/reference/how-it-works) | Everyone | Exact APIs, contracts, budgets, and validation requirements |

## Continue reading

<div class="next-steps">
  <a class="next-step" href="/learn/modules-and-layers">
    <p class="next-step-link">Modules and layers</p>
    <p class="next-step-caption">See the 38 crates, their layers, and all 153 normal dependency edges.</p>
  </a>
  <a class="next-step" href="/learn/flows">
    <p class="next-step-link">End-to-end flows</p>
    <p class="next-step-caption">Four diagrams covering changes, input, text, and live GPU content.</p>
  </a>
  <a class="next-step" href="/learn/contracts-and-invariants">
    <p class="next-step-link">Contracts and invariants</p>
    <p class="next-step-caption">Learn which boundaries cannot move and how they are enforced.</p>
  </a>
</div>
