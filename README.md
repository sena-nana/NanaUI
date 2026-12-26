<p align="center">
  <img src="docs/assets/readme/banner.en.svg" alt="NanaUI" width="100%">
</p>

<p align="center">
  <b>English</b> · <a href="README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  A retained-mode Rust UI framework where live GPU content is an ordinary node in the UI tree.
</p>

<p align="center">
  <img alt="Rust 1.98+" src="https://img.shields.io/badge/rust-1.98%2B-orange?logo=rust">
  <img alt="License" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue">
</p>

<p align="center">
  <a href="https://sena-nana.github.io/NanaUI/">Documentation</a> ·
  <a href="https://sena-nana.github.io/NanaUI/guide/quick-start">Quick start</a> ·
  <a href="https://sena-nana.github.io/NanaUI/guide/introduction">Guide</a> ·
  <a href="https://sena-nana.github.io/NanaUI/components/">Components</a> ·
  <a href="https://sena-nana.github.io/NanaUI/architecture/">Runtime Walkthrough</a> ·
  <a href="https://sena-nana.github.io/NanaUI/learn/">Modules</a> ·
  <a href="examples">Examples</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="examples/component-gallery/snapshots/metal-apple-m4/gallery-workspace-dark.png">
    <img src="examples/component-gallery/snapshots/metal-apple-m4/gallery-workspace-light.png" alt="NanaUI Component Gallery" width="88%">
  </picture>
</p>

> [!WARNING]
> NanaUI is in early development (`0.1.0-alpha.1` pre-release preparation for crates.io), and the API will keep changing.

## Why NanaUI

NanaUI started from one concrete need: mixing live GPU content and a complete desktop UI in the same window. Most toolkits force a choice. Either the UI owns the window and GPU content is squeezed into a texture or a hole cut into the interface; or a renderer owns the window and UI becomes a HUD painted on top, leaving clipping, hit testing, focus, accessibility and native window behavior for you to rebuild.

In NanaUI, live GPU content is an ordinary node in the retained UI tree. It participates in layout, rounded-corner and scroll clipping, hit testing and document order alongside buttons and text. Your application owns the Window, Surface and WGPU device, and NanaUI paints the tree into the frames you give it.

That makes it a natural fit for editors and creative tools with preview viewports, games that need menus and HUDs, and real-time tools such as shader debuggers and visualizers. Because NanaUI treats layout, text shaping, IME, accessibility, theming, hot reload, diagnostics and packaging as one system, you do not have to assemble those pieces yourself.

## Design goals

- **One retained tree.** Controls, text and live GPU nodes share `UiWorld`, one pure `Flex + Grid (+ subgrid) + Inline + Layers + Overlay` layout engine, one hit-test index and one text engine.
- **Host-owned GPU & precompiled shaders.** The window, surface and single WGPU device (`third_party/wgpu` fork with rasterizer-ordered storage textures) belong to the application. Built-in shaders ship precompiled (compressed MSL on Apple, compacted Naga IR elsewhere), with no second `Device` and no CPU readback on product paths.
- **Work proportional to change & bounded stack.** Clean frames do no work, local edits recompute only what they affect (verified in CI via zero-overhead `WorkCounters`), and heap-iterative measurement and mounting eliminate `stacker` / `psm`; current depth limits and measured stack usage live in [Resource budgets](https://sena-nana.github.io/NanaUI/reference/resource-budgets).
- **Modular completeness (`default = []` on the product facades).** `nana-ui`, `nana-ui-runtime`, and `nana-ui-scene` opt in only to what an application uses — from windowing, IME and AccessKit to headless testing, `.nlog` diagnostics, signed resource packs and `[profile.dist]` builds. Helper crates keep only documented small defaults such as `nana-app-icon/runtime`, `nana-ui-platform/clipboard`, and `nana-ui-viewport3d/gltf`.

NanaUI is not a browser shell, does not offer an immediate-mode API, and is not a game engine. Scenes, physics and asset pipelines stay with your renderer; NanaUI handles the UI and composites your live content inside it.

## Architecture at a glance

```mermaid
flowchart LR
  Authoring["Rust builders / view! / .vue"] --> Style["Style Model + view functions"]
  Style --> Runtime["nana-ui-runtime<br/>UiWorld, layout, input, controls"]
  Runtime --> Scene["nana-ui-scene<br/>UiScene / FramePlan"]
  Scene --> Host["nana-ui<br/>host adapter + SceneWgpuPainter"]
  Host --> Surface["Application Surface"]
  Text["nana-text"] --> Runtime
  Input["nana-ui-input"] --> Runtime
  GPU["nana-gpu / nana-frame-exchange"] --> Host
  Window["nana-ui-platform / nana-window"] --> Host
```

- **Single product path:** `nana-ui-core` (shared contracts) → `nana-ui-runtime` (`UiWorld`, layout, input, core primitives) & `nana-ui-widgets` / `nana-ui-shell` / `nana-ui-code-editor` → `nana-ui-scene` (backend-neutral `UiScene` & `FramePlan`) → `nana-ui-renderer` (`SceneWgpuPainter`, `SurfaceBootstrap`, off-window `output`) → `nana-ui-host-desktop` (desktop `winit` / `nana-window` / AccessKit host) → `nana-ui` (thin umbrella facade). Backend-neutral `nana-ui-headless` (`RuntimeDocument`, `ProgramDriver`, `HeadlessRuntime`) and `nana-ui-accesskit` decouple headless/mobile hosts from desktop windowing and WGPU.
- **Build-time CSS:** `nana-ui-css` runs at build time inside `view!`, `css!`, `stylesheet!` and `.vue` compilation to emit static Style Model patches; the runtime crates contain zero CSS parsing. Only [`nana-ui-template`](crates/nana-ui-template), which loads code-free `.vue` files a plugin or a user supplies, parses CSS in a running application.
- **Strict host ownership:** Your application holds `Window`, `Surface`, `GpuContext` and `FrameContext`; ordinary controls never see raw window handles (`nana-window` isolates materials, chrome and screen sampling).

See [Runtime Overview](https://sena-nana.github.io/NanaUI/architecture/) for the application author mental model, or [Modules](https://sena-nana.github.io/NanaUI/learn/) for the 39-crate map, dependency layers, and end-to-end flows.

## Features

| Area | What you get |
| --- | --- |
| Controls | 91 documented built-in controls: forms, lists, tables, trees, dialogs, drawers, toasts, date & color pickers (with native screen eyedropper), node graphs (`GraphCanvas`), DCC timeline (`TimelineEditor`), `PropertyGrid`, rich text editor |
| Layout & Styling | Pure `Flex + Grid (+ subgrid) + Inline + Layers + Overlay`; build-time CSS subset calibrated on 162 Chrome fixtures; CSS Color 4 (`oklch`, `color-mix`), wide-gamut & automatic HDR `Rgba16Float` presentation, light/dark & custom material shaders |
| Desktop shell & windows | `AppShell`, `DesktopShell`, `Workspace`, `Dock`, `AreaLayout`, `CommandPalette`, auxiliary parented windows, `Underlay`; Mica / Acrylic / Vibrancy with explicit outcome or fallback |
| Text & rich content | In-house `nana-text`: shaping, layout, vertical text, BiDi, IME preedit, CLDR locale formatting, `mmap` system fonts; native Markdown, KaTeX math, native `nana-ui-diagram` (all 34 Mermaid families) and GPU ECharts-style charts without a browser |
| Authoring | Plain Rust builders (`nana_ui::runtime`), `view!` / `css!` / `stylesheet!` macros, and `.vue` single-file components with Rust scripts |
| GPU & interop | Host-owned WGPU fork (ROV / pixel interlock / `raster_order_group`), precompiled MSL / Naga IR, `GpuTextureView`, `GpuView`, lock-free `FrameExchange`, windowless `ExternalSurface` |
| Tooling & packaging | Incremental AccessKit tree, debug-only hot reload, headless snapshots & agent sessions, `.nlog` structured diagnostics, signed/encrypted `.nrpack` packs, Steam output & `[profile.dist]` |

## Example

The same counter written three ways. Plain Rust functions and `view!` are first-class styles over `nana_ui::runtime`; `.vue` single-file components compile at build time into the exact same function calls and `UiWorld` tree.

<table>
<tr>
<th align="left" valign="top" width="120">Rust</th>
<td>

```rust
fn counter() -> impl IntoView {
    let count = signal(0u64);
    row().gap(8).children((
        text!("Count: {count}"),
        button("Increment").on_activate(move || count.update(|c| *c += 1)),
    ))
}
```

</td>
</tr>
<tr>
<th align="left" valign="top" width="120">Rust · <code>view!</code></th>
<td>

```rust
fn counter() -> impl IntoView {
    let count = signal(0u64);
    view! {
        <Row gap=8>
            <Text>"Count: {count}"</Text>
            <Button @activate={count.update(|c| *c += 1)}>"Increment"</Button>
        </Row>
    }
}
```

</td>
</tr>
<tr>
<th align="left" valign="top" width="120"><code>.vue</code></th>
<td>

```vue
<script setup lang="rust">
let count = signal(0);
</script>

<template>
  <Row :gap="8">
    <Text>Count: {{ count }}</Text>
    <Button @activate="count.update(|c| *c += 1)">Increment</Button>
  </Row>
</template>
```

</td>
</tr>
</table>

For complete runnable programs, see [`application-counter`](crates/nana-ui/examples/application-counter.rs), [`reactive-counter`](crates/nana-ui/examples/reactive-counter.rs) and [`examples/reactive-sfc`](examples/reactive-sfc).

## Mixing live GPU & other renderers

Because GPU content is an ordinary node in the tree, whatever another renderer draws can become a `GpuTextureView` (the host-texture slot path) or `GpuView` (the no-intermediate-texture path) in NanaUI — laid out, clipped and ordered with surrounding NanaUI controls on the same WGPU device and frame submission.

For a live custom WGPU shader viewport mixed into the same UI tree, run:

```bash
cargo run -p nana-ui --example hosted-gpu-demo --features hosted,bundled-fonts,wgpu-interop,runtime-wgsl
```

## Screenshots

<table>
  <tr>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="examples/component-gallery/snapshots/metal-apple-m4/gallery-controls-dark.png">
        <img src="examples/component-gallery/snapshots/metal-apple-m4/gallery-controls-light.png" alt="Controls">
      </picture>
      <sub>Controls: size tiers, form validation, selection and sliders</sub>
    </td>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="examples/component-gallery/snapshots/metal-apple-m4/gallery-rich-text-dark.png">
        <img src="examples/component-gallery/snapshots/metal-apple-m4/gallery-rich-text-light.png" alt="Rich text">
      </picture>
      <sub>Rich text: vertical writing, Markdown, KaTeX and native Mermaid</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="examples/component-gallery/snapshots/metal-apple-m4/gallery-data-dark.png">
        <img src="examples/component-gallery/snapshots/metal-apple-m4/gallery-data-light.png" alt="Data visualization">
      </picture>
      <sub>Data visualization: bar/line combination, donut and calendar heatmap</sub>
    </td>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="examples/component-gallery/snapshots/metal-apple-m4/gallery-surfaces-split-dark.png">
        <img src="examples/component-gallery/snapshots/metal-apple-m4/gallery-surfaces-split-light.png" alt="Surfaces and split panes">
      </picture>
      <sub>Lists, trees, surface tiers and split panes</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="examples/component-gallery/snapshots/metal-apple-m4/gallery-command-palette-dark.png">
        <img src="examples/component-gallery/snapshots/metal-apple-m4/gallery-command-palette-light.png" alt="Command palette">
      </picture>
      <sub>Command palette and modal overlay layer</sub>
    </td>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="examples/component-gallery/snapshots/metal-apple-m4/gallery-settings-appearance-dark.png">
        <img src="examples/component-gallery/snapshots/metal-apple-m4/gallery-settings-appearance-light.png" alt="Settings">
      </picture>
      <sub>Settings page, system materials and appearance switching</sub>
    </td>
  </tr>
</table>

<details>
<summary><b>Creative &amp; DCC controls</b> (TimelineEditor, AreaLayout, GraphCanvas)</summary>
<br>
<table>
  <tr>
    <td width="33%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="examples/component-gallery/snapshots/metal-apple-m4/component-migration/timeline-editor/dark/curves.png">
        <img src="examples/component-gallery/snapshots/metal-apple-m4/component-migration/timeline-editor/light/curves.png" alt="TimelineEditor curves">
      </picture>
      <sub><code>TimelineEditor</code> (keyframes &amp; Bézier curves)</sub>
    </td>
    <td width="33%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="examples/component-gallery/snapshots/metal-apple-m4/component-migration/area-layout/dark/split-preview.png">
        <img src="examples/component-gallery/snapshots/metal-apple-m4/component-migration/area-layout/light/split-preview.png" alt="AreaLayout split preview">
      </picture>
      <sub><code>AreaLayout</code> (corner drag split &amp; join)</sub>
    </td>
    <td width="33%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="examples/component-gallery/snapshots/metal-apple-m4/component-migration/graph-canvas/dark/nodes.png">
        <img src="examples/component-gallery/snapshots/metal-apple-m4/component-migration/graph-canvas/light/nodes.png" alt="GraphCanvas nodes">
      </picture>
      <sub><code>GraphCanvas</code> (node graph &amp; ports)</sub>
    </td>
  </tr>
</table>
</details>

<p align="center"><sub>Screenshots are rendered output from the <a href="examples/component-gallery">component-gallery</a> snapshot tests (Metal, Apple M4). They adapt automatically to your GitHub theme. The gallery UI text is in Chinese.</sub></p>

## Built with NanaUI

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/assets/readme/app-nanatype.png" alt="NanaType" width="56" align="left">
      <b>NanaType</b><br>
      <sub>A live-streaming typewriter for VTubers: lines you type play out character by character in an AVG / RPG dialogue box and go to OBS via Spout2 / Syphon.</sub><br>
      <a href="https://github.com/sena-nana/NanaType">GitHub</a> ·
      <a href="https://store.steampowered.com/app/5507600">Steam</a>
    </td>
    <td width="50%" valign="top">
      <img src="docs/assets/readme/app-nanalive.png" alt="NanaLive" width="56" align="left">
      <b>NanaLive</b><br>
      <sub>Live2D desktop scenes and stream output for VTubers.</sub><br>
      <sub>In development</sub>
    </td>
  </tr>
</table>

## Getting started

NanaUI requires Rust 1.98 or newer. From the repository root, try the examples first:

```bash
cargo run -p component-gallery
```

```bash
cargo run -p nana-ui --example gpu-view-demo --features hosted,bundled-fonts
```

The first opens the full control and workspace gallery; the second embeds a live GPU node in the same window (`hosted-gpu-demo` adds `wgpu-interop,runtime-wgsl`; `viewport-3d-demo` adds `wgpu-interop,runtime-wgsl,view-macro` for an offscreen 3D `GpuTextureView` viewport). To add NanaUI to your own project:

```toml
[dependencies]
nana-ui = { git = "https://github.com/sena-nana/NanaUI", features = ["hosted", "bundled-fonts", "view-macro"] }
```

For compact release packaging, build with the workspace distribution profile (`opt-level = "z"`, fat LTO, `panic = "abort"`, symbol stripping):

```bash
cargo build --profile dist
```

<details>
<summary><b>Cargo features (<code>default = []</code>, opt-in)</b></summary>
<br>

`nana-ui`, `nana-ui-runtime` and `nana-ui-scene` all set `default = []`. Enabling `gpu` or `hosted` compiles only the platform's primary graphics backend (`metal` on Apple, `dx12` on Windows, `vulkan` on Unix).

| Feature | Purpose |
| --- | --- |
| `hosted` | Desktop host: windows, event loop, AccessKit platform adapter; implies `gpu` |
| `gpu` | `SceneWgpuPainter`, `GpuTextureView` host-texture nodes, `FrameExchange`, windowless output (primary backend only, precompiled shader archives) |
| `bundled-fonts` | Embeds Noto Sans SC as the default UI font (~4.2 MiB); without it, text uses system fonts |
| `view-macro` | The `view!`, `css!` and `stylesheet!` compile-time macros |
| `components` | Enables `area-layout`, `calendar`, `charts`, `diagram`, `diff-view`, `dock`, `graph-canvas`, `image-viewer`, `paint-script`, `property-grid`, `qr-code`, `reorder-list`, `rich-text`, `terminal` and `timeline` |
| `wgpu-backends` | Enables all standard cross-platform WGPU backends (`dx12`, `vulkan`, `gles`, `metal`) when `gpu` is active |
| `runtime-wgsl` | Runtime WGSL shader compilation (`naga` / `wgpu` WGSL) for custom user `MaterialProgram` shaders |
| `wgpu-interop` | Escape hatch exposing underlying WGPU objects on `GpuContext` and `FrameContext` |
| `icu` | ICU4X CLDR locale formatting for numbers, dates and plurals (`PlainFormatter` when off) |
| `snippet-transforms` | Regular-expression transforms in snippets (`fancy-regex`) |
| `http-fetch` | Built-in `ureq` `http(s)://` image/resource fetching (off by default unless enabled or custom `FetchHost`) |
| `image-codecs-extra` | Extra JPEG, GIF and WebP decoding in `image` (PNG stays available) |
| `svg` | CPU-side SVG image rasterization (`usvg` / `resvg`; built-in icons render from vector geometry without it) |
| `packaged-resources` | `.nrpack` resource pack mounting and `NANA_PACKAGE_VALIDATE` self-check |
| `full` | Convenience desktop bundle: `bundled-fonts`, `components`, `hosted`, `http-fetch`, `icu`, `image-codecs-extra`, `runtime-wgsl`, `snippet-transforms`, `svg`, `syntax-highlighting`, `wgpu-backends` |

The complete list is in [`nana-ui`](crates/nana-ui) and [Layout & Feature Migration](https://sena-nana.github.io/NanaUI/guide/migration-layout-and-features).

</details>

Next, read [Quick start](https://sena-nana.github.io/NanaUI/guide/quick-start) and [Creating an application](https://sena-nana.github.io/NanaUI/guide/essentials/application).

## Platform support

| Platform | Primary GPU / Window | Status |
| --- | --- | --- |
| Windows 10 / 11 | DX12 · Mica / Acrylic | Supported |
| macOS 13+ | Metal (precompiled MSL 3.0) · Vibrancy | Supported |
| Linux | Vulkan (X11 / Wayland) · system materials unavailable | Supported |
| Android API 24+ / iOS 16+ | Vulkan / Metal | Experimental |
| OpenHarmony | Vulkan | Builds only |

## Performance & footprint

Performance figures depend on the revision, toolchain, hardware, build profile, configured features, and background load. The README therefore does not freeze one machine's timings. The maintained budgets, visible CI gates, reproduction commands, and reviewed historical records live in:

- [Resource budgets](https://sena-nana.github.io/NanaUI/reference/resource-budgets) for stack, heap, and CPU contracts;
- [Taffy reference benchmark](https://sena-nana.github.io/NanaUI/reference/taffy-reference) for same-box cross-engine comparisons;
- [`perf/README.md`](perf/README.md) for the Scenario harness and invariant gates;
- [`scripts/baselines/theme-hardcoding.json`](scripts/baselines/theme-hardcoding.json) and [`scripts/baselines/dist-size.json`](scripts/baselines/dist-size.json) for checked-in baselines.

## Project layout

Applications usually depend on `nana-ui` only. All 39 crates under `crates/` (38 workspace members + standalone `nana-icons-tabler`) plus the vendored `third_party/wgpu` fork are documented in [Architecture contracts](https://sena-nana.github.io/NanaUI/reference/architecture) and [Modules and layers](https://sena-nana.github.io/NanaUI/learn/modules-and-layers).

<details>
<summary><b>All 39 crates by architectural layer</b></summary>
<br>

| Layer | Crate | Description |
| --- | --- | --- |
| Core pipeline | [`nana-ui`](crates/nana-ui) | Thin umbrella facade: feature wiring, `NanaApplicationBuilder`, facade `runtime`/`view!`, re-exports |
| Core pipeline | [`nana-ui-host-desktop`](crates/nana-ui-host-desktop) | Desktop host: `winit` event loop, `nana-window` materials/chrome, `HostedAccessibility` |
| Core pipeline | [`nana-ui-renderer`](crates/nana-ui-renderer) | `SceneWgpuPainter`, `SurfaceBootstrap`, `output` (`PresentationDriver`, `ExternalSurface`), `RuntimeProgram` |
| Core pipeline | [`nana-ui-scene`](crates/nana-ui-scene) | Backend-neutral drawable scene (`UiScene`, `FramePlan`), independent of WGPU and `nana-ui-runtime` |
| Core pipeline | [`nana-ui-scene-ir`](crates/nana-ui-scene-ir) | Shared extraction, GPU slot and widget-visual IR contracts |
| Core pipeline | [`nana-ui-headless`](crates/nana-ui-headless) | Backend-neutral `RuntimeDocument`, `ProgramDriver`, `HeadlessRuntime`, text/task/window contracts |
| Core pipeline | [`nana-ui-accesskit`](crates/nana-ui-accesskit) | Backend-neutral AccessKit tree projection (`AccessibilityProjector`, `AccessTreeProjector`) |
| Core pipeline | [`nana-ui-shell`](crates/nana-ui-shell) | Desktop shell (`AppShell`, `DesktopShell`, `Workspace`, `Dock`, `AreaLayout`, `SplitPane`, settings UI) |
| Core pipeline | [`nana-ui-widgets`](crates/nana-ui-widgets) | Higher-level widgets & data models (`Chart`, `DiagramView`, `GraphCanvas`, `ReorderList`, `ToastStack`, virtualizers) |
| Core pipeline | [`nana-ui-code-editor`](crates/nana-ui-code-editor) | Code editor, syntax highlighting, find/replace bar, snippets & `RichTextEditor` |
| Core pipeline | [`nana-ui-runtime`](crates/nana-ui-runtime) | Retained UI tree (`UiWorld`), core primitives, iterative layout, input routing, focus, IME, accessibility IR |
| Core pipeline | [`nana-ui-core`](crates/nana-ui-core) | Slimmed shared contracts: Style Model, OKLCH/Color 4, themes, geometry, Motion IR |
| Engines & platform | [`nana-text`](crates/nana-text) | In-house text shaping, layout & glyph rasterization engine |
| Engines & platform | [`nana-ui-css`](crates/nana-ui-css) | CSS parser, selector matching & cascade engine |
| Engines & platform | [`nana-ui-input`](crates/nana-ui-input) | Canonical input events, sequencer & `HostServices` contract |
| Engines & platform | [`nana-gpu`](crates/nana-gpu) | Backend-neutral GPU contract (`GpuContext`, `FrameContext`, `GpuTexture`) |
| Engines & platform | [`nana-frame-exchange`](crates/nana-frame-exchange) | Bounded lock-free GPU frame exchange across threads |
| Engines & platform | [`nana-window`](crates/nana-window) | Native windows, system materials, client chrome, `ColorSampler` & `WebSurface` |
| Engines & platform | [`nana-ui-platform`](crates/nana-ui-platform) | Platform-neutral window, clipboard, fetch, persistence & material/splash contracts |
| Engines & platform | [`nana-path`](crates/nana-path) | Pure `std`-only path canonicalization, lexical normalization & display formatting |
| Engines & platform | [`nana-diagnostics`](crates/nana-diagnostics) | Zero-I/O structured diagnostics & `.nlog` flight recorder |
| Authoring toolchain | [`nana-ui-sfc`](crates/nana-ui-sfc) | `.vue` single-file component compiler (Rust scripts) |
| Authoring toolchain | [`nana-ui-template`](crates/nana-ui-template) | Code-free `.vue` templates loaded at run time, limited to what the host allows |
| Authoring toolchain | [`nana-ui-script`](crates/nana-ui-script) | Prototype: TypeScript scripts in `.vue` files, run by QuickJS |
| Authoring toolchain | [`nana-ui-script-build`](crates/nana-ui-script-build) | Prototype: build-time control bindings and bytecode for those scripts |
| Authoring toolchain | [`nana-ui-script-engine`](crates/nana-ui-script-engine) | Prototype: the JS engine both of them use |
| Authoring toolchain | [`nana-ui-view-macros`](crates/nana-ui-view-macros) | `view!`, `css!` and `stylesheet!` proc macros |
| Authoring toolchain | [`nana-ui-view-codegen`](crates/nana-ui-view-codegen) | Shared template code generator (internal) |
| Authoring toolchain | [`nana-ui-view-schema`](crates/nana-ui-view-schema) | Single built-in control schema table (internal) |
| Rich content & assets | [`nana-ui-charts`](crates/nana-ui-charts) | ECharts-shaped chart model & GPU mark arrays |
| Rich content & assets | [`nana-ui-diagram`](crates/nana-ui-diagram) | Native Mermaid diagram engine (all 34 diagram families) |
| Rich content & assets | [`nana-ui-viewport3d`](crates/nana-ui-viewport3d) | Optional lightweight 3D preview viewport (orbit camera, glTF, lighting, `GpuTextureView` output) |
| Rich content & assets | [`nana-svg-raster`](crates/nana-svg-raster) | CPU-side SVG image rasterization (`resvg`) |
| Rich content & assets | [`nana-icons-tabler`](crates/nana-icons-tabler) | Generated Tabler vector icon catalog (standalone, linker-GC'd) |
| Rich content & assets | [`nana-app-icon`](crates/nana-app-icon) | Default mark, PNG/ICO/ICNS encoding & Windows PE icon embedding |
| Rich content & assets | [`nana-package`](crates/nana-package) | Pure-Rust `.nrpack` resource pack runtime reader |
| Rich content & assets | [`nana-packager`](crates/nana-packager) | Build-side packager & tamper-validation CLI |
| Dev & testing | [`nana-ui-dev`](crates/nana-ui-dev) | Debug-only hot reload watcher |
| Dev & testing | [`nana-ui-devtools`](crates/nana-ui-devtools) | Headless snapshots & automated debugging agent sessions |

</details>

## Contributing

Before you start, read [AGENTS.md](AGENTS.md), which describes the framework's boundaries and non-negotiable contracts. Before submitting, run:

```bash
cargo fmt --all -- --check
python3 scripts/check-engine-boundary.py
python3 scripts/check-test-hygiene.py
cargo test --workspace -- --test-threads=1
```

## License

NanaUI is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in NanaUI by you, as defined in the Apache-2.0 license, shall be dual-licensed as above, without any additional terms or conditions.
