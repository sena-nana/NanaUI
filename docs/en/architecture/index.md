# Architecture Overview

This section is for **application authors**. It builds the core mental model you need for NanaUI in a short read. For exact crate boundaries, see [Architecture contracts](/reference/architecture); for internal implementation and data flow organized by crate, see [Modules](/learn/).

## One product path

```mermaid
flowchart LR
  subgraph Build["Build time"]
    Rust["Rust builders / view!"] --> Style["Style Model"]
    Vue[".vue dialect"] --> Codegen["nana-ui-sfc / view-codegen"]
    CSS["nana-ui-css"] --> Codegen
    Codegen --> Style
  end
  Style --> Runtime["nana-ui-runtime<br/>UiWorld"]
  Runtime --> IR["nana-ui-scene-ir<br/>shared paint IR"]
  IR --> Scene["nana-ui-scene<br/>UiScene"]
  Scene --> Renderer["nana-ui-renderer<br/>SceneWgpuPainter"]
  Renderer --> Host["nana-ui-host-desktop<br/>desktop host"]
  Host --> Surface["Host Surface"]
  Text["nana-text"] --> Runtime
  Input["nana-ui-input"] --> Runtime
  GPU["nana-gpu / frame-exchange"] --> Host
  Window["nana-ui-platform / nana-window"] --> Host
```

Rust's `view!` macro, function views and the `.vue` dialect all build the same `UiWorld`. They are different authoring paths, not a second tree or a second painter. CSS parsing and cascade also have exactly one implementation, `nana-ui-css`: the `.vue` `<style>`, `stylesheet!` and `css!` call it at build time and compile to Style Model data.

The application owns business state, routing and the concrete content of each region. The framework provides control semantics, layout solving, hit testing, focus/IME, incremental accessibility projection, and the pipeline that paints the scene into the host Surface.

## Responsibilities by layer

| Crate | Core responsibility |
| --- | --- |
| `nana-path` | Shared path normalization, I/O canonicalization, and read-only display elision |
| `nana-ui-core` | Shared foundation contracts: Style Model (Tokens + Semantics + Layout), OKLCH/Color 4, theme tokens, geometry, Motion IR |
| `nana-ui-runtime` | Retained tree authority `UiWorld` / `AppContext`, core primitives, pure `Flex + Grid (+ subgrid) + Inline + Layers + Overlay` iterative layout engine, input routing, and focus/IME |
| `nana-ui-scene-ir` | Shared extraction, GPU-node, paint-recording, and widget-visual IR for Runtime, Scene, and Renderer |
| `nana-ui-accesskit` | Pure AccessKit tree projection (`AccessTreeProjector` / `AccessibilityProjector`, without `winit` or platform adapters) |
| `nana-ui-scene` | Drawing graph authority `UiScene` and `FramePlan` (consumes `SceneIR`; zero dependency on `nana-ui-runtime` or WGPU) |
| `nana-ui-headless` | Host-free `RuntimeDocument`, `ProgramDriver`, `NanaTextShaper`, and window/task services |
| `nana-ui-code-editor` | Standalone code editor (`CodeEditor`, `FindReplaceBar`) and rich-text editor (`RichTextEditor`) |
| `nana-ui-widgets` | Reusable controls, virtualization containers, and opt-in widget families (never depends on `nana-ui-shell`) |
| `nana-ui-shell` | `AppShell`, `DesktopShell`, `AppTitleBar`, `Workspace`, `Dock`, `AreaLayout`, settings pages, and global spotlight |
| `nana-ui-renderer` | `SceneWgpuPainter` (precompiled MSL / Naga IR pipelines, linear scRGB / HDR `Rgba16Float` compositing), `SurfaceBootstrap`, and windowless `output::PresentationDriver` |
| `nana-ui-host-desktop` | Desktop `winit` + `nana-window` host adapter, `HostedAccessibility`, `run_runtime`, and `EmbeddedRuntime` |
| `nana-ui` | Thin umbrella facade re-exporting the layers above and forwarding Cargo features |
| `nana-ui-css` | The only stylesheet parse and cascade engine (build-time only; stays out of core / runtime / scene / renderer) |
| `nana-text` | The product's only authority for text measurement, OpenType shaping and retained text layout |
| `nana-ui-charts` | ECharts-shaped chart model, scales, layout and GPU mark arrays (depends only on `nana-ui-core`) |
| `nana-ui-diagram` | Native Mermaid diagram engine supporting all 34 diagram kinds (depends only on `nana-ui-core`) |
| `nana-ui-input` | Canonical input events, sequencer and `HostServices` contract (the Runtime router is the only consumer) |
| `nana-gpu` | `GpuContext`, `FrameContext`, `GpuTexture` contracts (WGPU is the only official backend) |
| `nana-window` | Native window handles, system materials, title bar dragging, client-area chrome, scaling and screen `ColorSampler` |

Ordinary controls never get a native window handle (`HWND` / `NSWindow`). System materials are requested through `nana-window`; on failure it truthfully returns the outcome that actually applied, or an explicit fallback. Your application owns the `Window`, the `Surface`, the `GpuContext` and each frame's `FrameContext`. Live GPU content hangs on the tree through `GpuTextureView` or `CustomRenderNode` and takes part in layout, clipping, hit testing and document order like any ordinary control.

## Logical state is separate from the presentation overlay

`UiWorld` stores **logical state** that business code can read, while transient opacity and transforms during transitions live in the presentation overlay of `PresentationStore`. When business code reads a node property it gets the logical target value. Painting, hit testing, focus and accessibility query the presentation value at the same timestamp when they need it.

::: warning
Never write a compositor animation's transient sample back into base style. That turns a mid-transition value into logical state, and it also dirties `UiWorld` every frame so the compositor can never reach a steady state.
:::

## What the framework deliberately does not include

NanaUI does not provide a whole-window browser DOM, a built-in business routing stack, or server-side rendering. Embedding a real web page inside the application is limited to the explicit host-native exception `BrowserView` (currently macOS `WKWebView`). Headless web capture is a host content producer (`WebSurface`) that outputs frames to the application. What goes into each workspace region and how navigation works are up to the application, which places that content into shell slots itself.

## Read next

<div class="next-steps">
  <a class="next-step" href="/architecture/frame">
    <p class="next-step-link">A frame</p>
    <p class="next-step-caption">The full 8 steps from input and messages to the window Surface.</p>
  </a>
  <a class="next-step" href="/architecture/gpu">
    <p class="next-step-link">Live GPU content</p>
    <p class="next-step-caption">How host textures and custom render nodes stay on the same tree.</p>
  </a>
  <a class="next-step" href="/architecture/text">
    <p class="next-step-link">Text</p>
    <p class="next-step-caption">Font selection, shaping and text layout retained on the tree.</p>
  </a>
  <a class="next-step" href="/architecture/window">
    <p class="next-step-link">Windows</p>
    <p class="next-step-caption">Native windows, custom title bars, system materials and multiple windows.</p>
  </a>
  <a class="next-step" href="/learn/">
    <p class="next-step-link">Modules</p>
    <p class="next-step-caption">Internal implementation, cross-layer contracts, and data flows organized by crate.</p>
  </a>
</div>
