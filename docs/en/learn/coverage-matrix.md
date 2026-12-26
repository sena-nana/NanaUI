---
title: The 39-crate coverage matrix
---

# 39-crate coverage matrix: which chapter covers each crate

This page is the complete lookup ledger for the [Modules](/learn/) section: for all **39** crates under `crates/` (38 workspace members plus standalone `nana-icons-tabler`), it records responsibility, dependency direction, primary chapter, and key entry points. The dependency map matches [Modules and layers](/learn/modules-and-layers).

```mermaid
flowchart LR
  Entry["Locate a crate by task"] --> Spine["Product spine 12"]
  Entry --> Engine["Engines & platform 9"]
  Entry --> Author["Authoring 4"]
  Entry --> Asset["Rich content & assets 8"]
  Entry --> Dev["Development & testing 2"]
  Spine --> Read["Jump to table and chapter"]
  Engine --> Read
  Author --> Read
  Asset --> Read
  Dev --> Read
```

## 1. Product spine (12)

| Crate | Responsibility | Dependency direction | Primary chapter and key entry points |
| --- | --- | --- | --- |
| `nana-ui` | Thin application facade that forwards features and re-exports every layer | Out: host, renderer, runtime, scene, widgets, shell, editor, etc. | [Application API](/reference/application-api) · `NanaApplication`, `nana_ui::runtime`, `nana_ui::view!` |
| `nana-ui-host-desktop` | Desktop `winit` loop, native-window hosting, and platform AccessKit integration | In: renderer, runtime, shell, window, accesskit; never depends back on the facade | [Windows and platforms](/learn/window-platform) · `run_runtime`, `HostedAccessibility`, `ApplicationState` |
| `nana-ui-renderer` | WGPU scene painting, device/surface bootstrap, and windowless presentation | In: scene, headless, runtime, gpu, frame-exchange; zero `winit` / `nana-window` | [GPU and frames](/learn/gpu-frame) · `SceneWgpuPainter`, `SurfaceBootstrap`, `PresentationDriver` |
| `nana-ui-scene` | Turns Scene IR deltas into drawable `UiScene` and frame plans | In: core, scene-ir, diagnostics; zero runtime or WGPU dependency | [Scene extraction](/learn/scene-extraction) · `UiScene`, `FramePlan` |
| `nana-ui-scene-ir` | Shared extraction, GPU-slot, and widget-visual IR for Runtime, Scene, and Renderer | In: core, text; no Runtime, WGPU, or CSS dependency | [Scene extraction](/learn/scene-extraction) · `ExtractedNode`, `SceneGpuNode`, `WidgetPaintOutput` |
| `nana-ui-headless` | Host-free `RuntimeDocument`, program driver, and text/task/window services | In: runtime, scene, scene-ir, platform | [Output and frames](/reference/output) · `RuntimeDocument`, `ProgramDriver`, `HeadlessRuntime` |
| `nana-ui-accesskit` | Projects the retained tree into AccessKit `TreeUpdate` data | In: runtime, core; no platform adapter or window | [Accessibility](/guide/scaling/accessibility) · `AccessibilityProjector`, `AccessTreeProjector` |
| `nana-ui-shell` | Application shell, workspace, Dock, area layout, and settings UI | In: widgets, runtime, scene-ir; shell may depend on widgets, never the reverse | [Workspace, shell, Dock](/learn/workspace-shell-dock) · `AppShell`, `DesktopShell`, `Workspace`, `Dock` |
| `nana-ui-widgets` | Composite controls, virtualized containers, and feature-gated widget families | In: runtime, scene-ir, schema, platform; optional charts/diagram | [Component reference](/reference/components) · `Chart`, `DiagramView`, `ReorderList`, `ToastStack` |
| `nana-ui-code-editor` | Code editor, rich-text editor, find/replace, and syntax highlighting | In: runtime, text, input, scene-ir | [Component reference](/reference/components) · `CodeEditor`, `RichTextEditor`, `FindReplaceBar` |
| `nana-ui-runtime` | The one retained tree `UiWorld`, core primitives, layout, input, focus, and IME | In: core, scene-ir, text, input, schema; never depends back on widgets/shell/editor | [Retained tree](/learn/runtime-tree) · [Layout](/learn/runtime-layout) · [Input](/learn/runtime-input) |
| `nana-ui-core` | Shared style, theme, geometry, motion, and foundational semantics | In: diagnostics; out to nearly every upper crate | [Core contracts](/learn/core-contracts) · `LayoutStyle`, `ThemeDefinition`, `MotionTrack` |

## 2. Engines and platform contracts (9)

| Crate | Responsibility | Dependency direction | Primary chapter and key entry points |
| --- | --- | --- | --- |
| `nana-text` | The only text measurement, OpenType shaping, line breaking, glyph placement, and rasterization engine | In: core; optional svg-raster | [Text engine](/learn/text-engine) · `TextEngine`, `TextLayout`, `nana_text::raster` |
| `nana-ui-css` | The only CSS parser, selector matcher, cascade, and Style Op generator | In: core; out to build-time view-codegen, and template | [CSS engine](/learn/css-engine) · `parse_stylesheet`, `compile_declarations` |
| `nana-ui-input` | Canonical input events, sequencing, bounded endpoints, and host-service contracts | In: core, diagnostics | [Input path](/learn/runtime-input) · `CanonicalInputEvent`, `HostServices` |
| `nana-gpu` | Backend-neutral `GpuContext`, `FrameContext`, texture, generation, and submission contracts | In: diagnostics; out to renderer, hosts, frame-exchange | [GPU and frames](/learn/gpu-frame) · `GpuContext`, `FrameContext`, `GpuTexture` |
| `nana-frame-exchange` | Bounded latest-frame exchange and leases across threads; owns neither device nor submission | In: gpu | [GPU and frames](/learn/gpu-frame) · `FrameExchange`, `FrameLease` |
| `nana-window` | Native window handles, system materials, chrome, scaling, fullscreen, and WebSurface | In: core, platform, diagnostics | [Windows and platforms](/learn/window-platform) · native materials, `WebSurface`, parented-window ordering |
| `nana-ui-platform` | Handle-free window, clipboard, fetch, persistence, material, and startup contracts | In: core, input, path, diagnostics | [Windows and platforms](/learn/window-platform) · `WindowDescriptor`, `ApplicationPaths` |
| `nana-path` | Pure `std` path normalization, lexical cleanup, and read-only display-text contracts | In: no workspace dependency | [Windows and platforms](/learn/window-platform) · path cleanup, `PathText` display contract |
| `nana-diagnostics` | Low-overhead structured events, metrics, faults, flight recorder, and `.nlog` | In: no workspace dependency; consumed by every layer | [Diagnostics](/reference/diagnostics) · `event!`, `metric!`, `fault!`, `span!` |

## 3. Authoring toolchain (8)

| Crate | Responsibility | Dependency direction | Primary chapter and key entry points |
| --- | --- | --- | --- |
| `nana-ui-view-schema` | The single schema table for built-in controls, attributes, and tags | In: no workspace dependency; out to codegen, runtime, widgets | [Authoring toolchain](/learn/toolchain) · `for_each_control!` |
| `nana-ui-view-codegen` | Expands template element trees into view calls and compiles styles at build time | In: core, css, view-schema | [Authoring toolchain](/learn/toolchain) · `expand`, `compile_styles` |
| `nana-ui-view-macros` | `view!`, `css!`, `stylesheet!`, `#[component]`, and `#[derive(Store)]` | In: view-codegen | [Reactive view](/reference/reactive-view) · proc-macro entry points |
| `nana-ui-sfc` | Compiles `.vue` single-file components with Rust scripts into view functions | In: view-codegen | [Authoring toolchain](/learn/toolchain) · `Compiler`, `component()` |
| `nana-ui-template` | Loads code-free `.vue` templates at run time and shows them as controls, within the host's allow list | In: core, css, runtime, widgets; linked only by hosts that need it | [Reactive view](/reference/reactive-view#templates-loaded-at-run-time) · `Template`, `AllowList`, `Instance` |
| `nana-ui-script` | Prototype: runs the TypeScript scripts of `.vue` files in QuickJS; Rust keeps structure, controls and layout | In: core, platform, runtime, script-engine, shell, view-schema, widgets, and view-codegen with `dev`; linked only by applications that use it | [TypeScript scripts](/reference/ts-script) · [what can be written](/reference/ts-script-templates) · `Script`, `Bundle`, `watch` |
| `nana-ui-script-build` | Prototype: generates the bindings of the controls TypeScript pages use and compiles the scripts to bytecode, in `build.rs` | In: script-engine, view-codegen, view-schema; build time only | [TypeScript scripts](/reference/ts-script) · `Bindings` |
| `nana-ui-script-engine` | Prototype: wraps QuickJS, and holds the numbers JS and Rust share and the build format | No workspace dependencies; linked by `nana-ui-script` and `nana-ui-script-build` only | [TypeScript scripts](/reference/ts-script#keeping-the-engine-replaceable) · `Engine`, `protocol` |

## 4. Rich content and assets (8)

| Crate | Responsibility | Dependency direction | Primary chapter and key entry points |
| --- | --- | --- | --- |
| `nana-ui-charts` | ECharts-shaped chart options, scales, layout, hit data, and GPU mark arrays | In: core; out to widgets and renderer | [Chart](/components/chart) · `ChartOption`, `ChartMarks` |
| `nana-ui-diagram` | Native Mermaid parse, layout, and theme-neutral vector display list for 34 families | In: core; out to optional widget features | [Diagram engine](/reference/diagram-engine) · `DiagramKind`, `DiagramScene` |
| `nana-ui-viewport3d` | Optional lightweight 3D preview with orbit camera, picking, and offscreen texture output | In: renderer, runtime, gpu, core; not re-exported by the facade | [Texture component](/components/texture) · `Scene3d`, `OrbitCamera` |
| `nana-svg-raster` | CPU SVG rasterization into RGBA8 bitmaps | In: no workspace dependency; optional consumer in text/renderer | [Application API](/reference/application-api) · `rasterize_document` |
| `nana-icons-tabler` | Generated Tabler vector icon constants | In: core; standalone workspace, unreferenced constants are linker-GC'd | [Icon glyph](/components/icon-glyph) · `IconData` constants |
| `nana-app-icon` | Default application icon, PNG/ICO/ICNS encoding, and platform icon embedding | In: optional platform; out to host and packager | [Packaging](/reference/packaging) · icon encoding and embedding |
| `nana-package` | Runtime read side for package manifests, `.nrpack`, content keys, and publisher signatures | In: no workspace dependency | [Packaging](/reference/packaging) · `PackReader`, resource classes |
| `nana-packager` | Build-side packaging, validation, signing, delta, and platform artifact CLI | In: package, app-icon; not shipped with applications | [Packaging](/reference/packaging) · `package` / `validate` / `keygen` commands |

## 5. Development and testing (2)

| Crate | Responsibility | Dependency direction | Primary chapter and key entry points |
| --- | --- | --- | --- |
| `nana-ui-dev` | Debug-only file watching and incremental rebuild foundation | In: ui, core; optional sfc | [Hot reload](/reference/hot-reload) · `ReloadRequest`, template hot swap |
| `nana-ui-devtools` | Headless Agent sessions, offscreen snapshots, capture protocols, and inspection overlays | In: runtime; optional renderer/headless/widgets/shell | [Testing](/reference/testing) · `RuntimeAgentSession`, `HeadlessHost`, `InspectOverlay` |

## Coverage totals

The five groups contain `12 + 9 + 8 + 8 + 2 = 39` crates, covering all 39 crates under `crates/` (38 workspace members plus standalone `nana-icons-tabler`) at 100%.

## Continue reading

- [Modules and layers](/learn/modules-and-layers): the full normal-dependency list and mainline Mermaid diagram.
- [Contracts and invariants](/learn/contracts-and-invariants): boundaries shared by these modules.
- [Evidence checklist](/learn/evidence-checklist): read-only checks against the current source tree.
