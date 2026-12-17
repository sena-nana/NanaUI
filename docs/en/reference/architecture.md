# Architecture contract

This page is for contributors who develop and maintain the NanaUI framework. It fixes the responsibility boundaries and object ownership of each crate in the workspace, so that evolution does not grow a second tree, a second renderer, or a second GPU device.

- If you are building a desktop application with NanaUI, read [How the framework runs](how-it-works.md) and [Quick start](../guide/quick-start.md) first.
- To study the internal implementation of each subsystem by module and source line, read the [Architecture study](/learn/) section.
- For the consumer-side contracts of the workspace, windows, live GPU content, and built-in controls, see [Workspace](workspace.md), [Window](window.md), [Live GPU content](gpu.md), and [Controls](components.md).

## Crate boundaries and dependency direction

![Workspace Dependency Layers](../../assets/diagrams/crate-layers.en.svg)

```text
Application / Demo
    │
    ▼
nana-ui                  Thin umbrella facade: NanaApplicationBuilder, merged nana_ui::runtime
    │                    views/controls re-exports, facade view!/css!/stylesheet!, feature wiring
    ├── nana-ui-host-desktop  Desktop host: winit event loop, WindowManager (shares ProgramDriver),
    │                         HostedAccessibility (via nana-window + nana-ui-accesskit), chrome/materials
    ├── nana-ui-renderer      GPU paint & output core: SceneWgpuPainter, SurfaceBootstrap (shared across
    │                         desktop/mobile/offscreen), output (PresentationDriver, ExternalSurface), RuntimeProgram
    ├── nana-gpu              GPU backend contract: GpuContext (device, generation, capabilities, loss state,
    │                         textures and submission order), FrameContext (single-frame encoder), GpuTexture.
    │                         WGPU is the only backend; wgpu-interop is the explicit escape hatch
    ├── nana-frame-exchange   Cross-thread latest-frame exchange (built on nana-gpu and re-exports the contract
    │                         types; producer-side render libraries depend only on it, not on nana-ui)
    ├── nana-ui-headless      Backend-neutral document & driver: RuntimeDocument, ProgramDriver, HeadlessRuntime,
    │                         NanaTextShaper, TaskPool, backend-neutral WindowService/WindowRegistry
    ├── nana-ui-accesskit     Backend-neutral AccessKit tree projection (AccessibilityProjector, AccessTreeProjector)
    ├── nana-ui-shell         Desktop shell & settings UI (AppShell, DesktopShell, Workspace, Dock, AreaLayout,
    │                         SplitPane, WorkspaceModel/SettingsModel; may depend on widgets, never the reverse)
    ├── nana-ui-widgets       Higher-level widgets & data models (Chart, DiagramView, GraphCanvas, ReorderList,
    │                         ToastStack, virtualizers, and GraphModel/Virtual* models)
    ├── nana-ui-code-editor   Code editor, syntax highlighting, find/replace bar, snippets, and RichTextEditor
    ├── nana-ui-runtime       Retained tree authority (UiWorld), core primitives, iterative layout, input routing,
    │                         focus, IME, accessibility IR, and __framework hooks (zero reverse dep on extracted crates)
    ├── nana-ui-scene         Draw graph authority (UiScene) and frame graph (FramePlan) (depends only on core &
    │                         scene-ir; zero dependency on nana-ui-runtime or WGPU)
    ├── nana-ui-scene-ir      Shared extraction, GPU slot, and widget-visual IR contracts between Runtime and Scene
    ├── nana-ui-charts        Chart model: ChartOption, scales, layout, hit data and GPU mark arrays (depends only on nana-ui-core)
    ├── nana-ui-diagram       Mermaid diagrams: parsing, layout and a theme-neutral vector display list (depends on nana-ui-core and nana-ui-charts scales)
    ├── nana-ui-core          Slimmed foundation contracts: Style Model, theme tokens, geometry, Motion IR
    ├── nana-ui-platform      Platform-neutral window, clipboard, fetch, unified persist, and material/splash data contracts
    ├── nana-path             Pure std-only path canonicalization, lexical normalization, and display formatting (zero external deps)
    └── nana-window           Native window handles, system materials, title bar dragging, client-area chrome, scaling and fullscreen

Text engine (the product's only layout authority)
    nana-text            Text IR, stable generational IDs, font layer (registration/generations/matching/variation axes/coverage fallback),
                         shaping (segmentation/BiDi/HarfRust/ShapeCache), line layout (single-line fast path/UAX #14 line breaking/
                         visual reordering/line box metrics/alignment/ellipsis/LayoutCache) and retained layout handles (TextLayoutStore).
                         Measuring and painting share the single in-process engine (nana-ui-headless::text_engine):
                         nana-ui-headless::nana_text (NanaTextShaper) measures,
                         nana-ui-renderer::scene_paint::text rasterizes (raster feature) and paints.
                         See [Text engine](text-engine.md)

Icon catalog (optional, built separately, not among workspace members)
    nana-icons-tabler    All Tabler outline Icon constants (generated by scripts/generate_tabler_catalog.py).
                         Applications reference constants directly; unreferenced icons are stripped by the linker; not part of the product painting core
```

Mainline dependencies flow one way: `nana-ui` is a thin umbrella facade forwarding features to `nana-ui-host-desktop` (`hosted`), `nana-ui-renderer` (`gpu`), `nana-ui-accesskit` (`accesskit-tree`), and `nana-ui-shell` / `nana-ui-widgets` / `nana-ui-code-editor` / `nana-ui-headless` / `nana-ui-runtime`. `nana-ui-scene` depends only on `nana-ui-core` and `nana-ui-scene-ir` (zero dependency on `nana-ui-runtime` or WGPU); `nana-ui-runtime` exposes capability registration through `CapabilityRegistry`, `TypeBehavior`, and `#[doc(hidden)] __framework` with zero reverse dependency on `nana-ui-code-editor`, `nana-ui-widgets`, or `nana-ui-shell`; `nana-ui-shell` may depend on `nana-ui-widgets`, never the reverse; and extracted operations live as associated methods plus short-lived borrowed controllers (`*Bind`) on their owning types with zero widget/shell/code-editor methods or extension traits on `AppContext` or `UiWorld`. `nana-ui-renderer` holds `SceneWgpuPainter`, `SurfaceBootstrap` (unifying WGPU instance, adapter, device, swapchain, and HDR setup across desktop, mobile, and offscreen hosts), and `RuntimeProgram` / `output` contracts with zero `winit` or `nana-window` dependency, while `nana-ui-host-desktop` integrates `winit` and `nana-window` and shares `nana-ui-headless::ProgramDriver` with the headless runtime. `nana-ui-widgets` (`charts`), `nana-ui-diagram`, and `nana-ui-renderer` (`charts`) depend on `nana-ui-charts`, which is built only on `nana-ui-core`; `nana-ui-widgets`'s `rich-text` family brings in `nana-ui-diagram`, and Scene sees only the `PaintRecording` it records. `nana-ui-renderer`, `nana-ui-host-desktop`, `nana-ui`, and `nana-frame-exchange` depend on `nana-gpu`; `SceneWgpuPainter` builds on the host's `GpuContext` and paints into the host's `FrameContext` every frame.

### Windowless output and boundary guard script

The OS window is not the only semantic root of the output API: Window and the windowless `PresentationDriver` (in `nana-ui-renderer::output`) share the real presentation orchestration. Plain Window-only output paints directly into the Surface; `RenderTargetPlanner` caches compatible groupings when consumers or display requirements change, so compatible Window/external consumers share one canonical render and only the final transfer is counted separately; incompatible requirements such as pixel density, text AA, and HDR are grouped explicitly. `ExternalSurface` keeps bounded GPU slots and real submission leases for windowless, nested, and headless consumers: static producers skip rendering and submission, and consumers sample only completed versions. The whole path still has exactly one `UiWorld → UiScene` and a same-device `SceneWgpuPainter`, and the product provides no CPU readback fallback (see [Off-window output](output.md)).

`scripts/check-engine-boundary.py` statically guards the following boundaries in CI:

1. **Backend neutrality and `wgpu` signature isolation**: keeps `nana-path`, `nana-ui-core`, `nana-ui-runtime`, `nana-ui-code-editor`, `nana-ui-widgets`, `nana-ui-shell`, `nana-ui-scene`, `nana-ui-scene-ir`, `nana-ui-accesskit`, and `nana-ui-headless` 100% free of `wgpu`, `nana-gpu`, `winit`, `nana-window`, `accesskit_*`, and `nana-ui-css`; the public signatures of `nana-gpu`, `nana-frame-exchange`, `nana-ui-renderer`, `nana-ui`, and `nana-ui-devtools` may contain `wgpu::*` only under the `wgpu-interop` feature; `nana_gpu::__framework` is only for use inside those framework crates' own sources (see [Live GPU content](gpu.md#gpu-contracts-and-the-wgpu-escape-hatch)). It also enforces that `nana-ui-scene` never depends on `nana-ui-runtime`, `nana-ui-runtime` never depends on the extracted widget/shell/editor crates, `nana-ui-widgets` never depends on `nana-ui-shell`, and `cargo tree -p nana-ui-devtools --features headless-host` contains zero `winit` and zero `nana-window`.
2. **Layout vocabulary allowlist**: `nana-text` imports from `nana-ui-core` only the allowlisted layout and dynamic layout cost vocabulary (variation axes, letter spacing, line breaking, alignment, direction, writing mode, line height, CJK punctuation compression, and `dynamic_layout`).
3. **Single text engine**: the retained text node revisions, graded dirty maps, and `TextLayout` handles of `nana-ui-runtime` all take `nana-text` as the only authority; `cosmic-text`, `cryoglyph`, and `glyphon` (including renamed forks) have been removed entirely from `Cargo.lock`, and no workspace member may introduce a non-dev dependency edge leading to them.

## Core product path and the Motion IR contract

There is exactly one product rendering path:

```text
nana_ui::runtime → UiWorld → ExtractedNode → UiScene → SceneWgpuPainter
```

### Separating logical state from the presentation overlay

All animation intent compiles into `nana-ui-core::motion` (Motion IR). Runtime's `AnimationSpec` (with id, target, start, duration, frame_interval, easing, iteration, direction, fill, pause) is a subset of the same timing and playback model, not a second timeline:

- **`UiWorld` is the only authority for logical and base style state.** Transient presentation values during a transition are held in the transient `PresentationStore` overlay and queried by "node + property" (`applied_value()` is used when `applies = false`). For example, when `opacity: 0 → 1` starts, the node's logical opacity is immediately the target value `1`; the overlay carries the transition, and `0.01`, `0.02` are never written into `UiWorld` frame by frame. Business code reading a property gets the logical state; painting, hit testing, focus, and accessibility compute the presentation value at the same timestamp when they need it.
- **Completion events and end-value hold**: animation completion is driven by the start and end **deadline**, not by per-frame CPU sampling to detect the end. After a track with `fill: forwards` ends, its end value stays on the overlay as a **hold**:
  - In Rust L3's `transition()`, `motion(Spring)`, and `Timeline` (`MotionLayer::Runtime`), the hold lasts until the property is next written with **a different logical value**; a component reprojecting and writing back the same value is not a new write and does not interrupt the hold.
  - Any hold can be cleared by restarting with the same ID, by `StopAnimation` (which also works on a finished hold), or by removing the node. CSS `transition` leaves no hold, because the cascaded style itself is the end point.
- **Value validation and out-of-range clamping**: a track's target value and keyframes are strictly validated against the style rules at commit; out-of-range or non-finite values return `InvalidAnimation` directly (for example `opacity` outside `0..=1` or a negative `width`; the framework does not silently clamp for the caller). The start value only has to be finite (an interrupted spring or overshoot track may currently be out of range). Sampling between the start and end is not clamped, preserving the intentional overshoot of bounce curves and springs; consumers finally clamp to the presentable range (the CPU/GPU compositor clamps `opacity` to `0..=1`, `width`/`height`/`padding` have a lower bound of `0`, and font variation axes are clamped by `nana-text` to the font's own axis range).
- **Priority among multiple tracks on the same property**: when several active tracks exist on the same property, a single winner is chosen by `MotionLayer` (`CSS transition > Runtime > CSS animation`, consistent with the CSS cascade), then start time (`start`), then track `id`. Tracks are not blended.

### Animated property execution classes

`AnimationClass::Compositor` properties must never be implemented by modifying `UiWorld` every frame. Compositor tracks are additionally compiled into a generational `MotionDescriptor` table (descriptors are updated only on start, retarget, and cancel), and steady-state frames only run `evaluate_track` by timestamp. The default class is fixed by `AnimatableProperty::animation_class()`:

| Property | Default class | Execution path | Fallback and performance boundary |
| --- | --- | --- | --- |
| `transform` / `opacity` | `Compositor` | Presentation overlay; Quads go through GPU `evaluate()`, non-Quads through the CPU overlay | Steady state does not write `UiWorld`; non-Quads are still presented on the CPU |
| `clip` / `clip-path` | `Compositor` | Presentation overlay; the Painter currently passes only the `motion_id` of transform / opacity to shaders | Steady state does not write `UiWorld`; clip presentation goes through the CPU overlay |
| `shader-parameter` | `Compositor` | Presentation overlay (requires a registered typed codec) | No default Quad GPU path |
| `filter` | `Compositor` | The scene samples it at the document's `now` into the isolation group uniform | The steady state does not write `UiWorld` and dirties neither layout nor text |
| `color` / `background` / `blur` / `shadow` | `Paint` | CPU interpolation | Each sample may mark paint / extract dirty |
| `width` / `height` / `padding` / `margin` | `Layout` | CPU layout evaluation, writes back pixel sizes | Each sample triggers a partial layout; must never be swapped for a `scale` transform |
| `font-size` | `Layout` | Non-compositor path (affects layout and painting) | Not forced onto the GPU |
| `font-variation-settings` (`FontAxis(tag)`, one track per axis) | `Layout` | Tracks are stored in `PresentationStore`; during style resolution they are layered into the computed style's `font_variations` and inherited downward (subtrees that declare that axis explicitly are unaffected); the `SHAPE_STYLE` dirty map triggers reshaping, layout, and rasterization (zero work if the sampled value is unchanged) | Every effective sample is a real glyph instance and must never be replaced by geometric scaling ([#85](https://github.com/sena-nana/NanaUI/issues/85)). Axes the font lacks are timed as usual but have no effect; this is reported through the `ineffective_reason` of `inspect_motion` and a `nana.css` warning, and is not mapped to `wght` |
| `display` | `Discrete` | Discrete jump (snap) | No interpolation |

The compositor steady-state performance gate (with no queries, the `UiWorld`, layout, style, extraction, and CPU sampling counts are all 0) is defined as `compositor-steady` in [`perf/README.md`](https://github.com/sena-nana/NanaUI/blob/main/perf/README.md). Development-time diagnostics are available through `AnimatableProperty::diagnostic_hint()` and `UiWorld::inspect_motion()`; hint text is not written into product UI.

## Global object ownership table

| Object / state | Authoritative owner | Boundary notes |
| --- | --- | --- |
| `Window`, `Surface` | Host (`run_runtime`, or the embedder of `EmbeddedRuntime`) | The framework borrows per window; ordinary controls may not touch native handles |
| Device: `GpuContext` (generation, capabilities, loss state, submission order) | Host | Sticky loss is recorded in `GpuContext::is_lost()`; replacing the device means creating a new `GpuContext` (new `DeviceGeneration`). The dependency graph holds one wgpu: NanaUI's fork in `third_party/wgpu` (upstream package names and version 30.0.1 kept) |
| Single frame: `FrameContext` (encoder, submit and discard) | Host | The Painter and resource producers only record commands into it; when a frame is dropped/discarded, retained writes registered by the Painter roll back automatically |
| Cross-thread frame slot pool (`FrameExchange`) | Producer thread | The window side samples through `FrameInbox` / `FrameBinding`; declared color space metadata travels with the lease, and consumers must not treat PQ/HLG/P3 as sRGB or linear scRGB without conversion |
| Business state, application configuration, region and pane **content** | Application | The framework holds no business routing or domain data |
| Optional window / Dock view state restoration | `ViewStateStore` | The application specifies a stable scope / key |
| Persistence to disk (`PersistenceCoordinator`) | Host background thread merges disk writes (contracts in `nana-ui-platform::persist`) | A program gets a `ProgramStore` through `RuntimeProgramContext::store()`: `flush` only requests a write as soon as possible without blocking, and `clear` only clears the application namespace without touching `nana.*` framework keys; on close the host performs a bounded final flush of at most 2 s (a timeout records `persistence.flush_timed_out`) |
| Retained tree, style, unscrolled layout, hit testing, focus, IME, accessibility | `UiWorld` (`nana-ui-runtime`) | The only UI tree authority; AccessKit tree projection lives in `nana-ui-accesskit`, and the desktop native adapter wrapper lives in `nana-ui-host-desktop`'s `HostedAccessibility` |
| Motion IR (curves, timing, classes, evaluation, `PresentationStore`, `MotionDescriptor` table) | `nana-ui-core::motion` | Built-in control motion, L3 transitions, and CSS motion share one timeline |
| Draw graph and compositor layers | `UiScene` (`nana-ui-scene`) | `CompositorLayer` holds presentation and `CompositorMotionBinding`; `SceneWgpuPainter` (`nana-ui-renderer`) uploads the descriptor storage buffer and time uniform |
| System materials and native title bar chrome | `nana-window` (with material/splash data contracts in `nana-ui-platform`) | Failure returns the actual applied result or an explicit fallback |
| Workspace region sizes and collapse transitions | `WorkspaceModel` (`nana-ui-shell`) | `nana_ui::workspace::WorkspaceController` only converts pointer and clock input |
| Dock tree | `nana-ui-shell` `DockWorkspace` | `nana_ui::dock::*` is only a host adapter |

## Input entry points and the host content boundary

Rust declarative views (`nana_ui::runtime` builders and `view!`) and the `.vue` dialect (compiled to Rust by `nana-ui-sfc` at build time) lead to the same Style Model (Tokens + Semantics + Layout) and the same `UiWorld`, not two independent runtimes:

- **Single component registration ABI**: built-in and extension controls share the same `ComponentRegistry` and `register_component`. `ComponentSupport` is not an instantiation ABI.
- **`BrowserView` and `WebSurface` boundaries**:
  - `BrowserView` is an explicit host-native child view exception: the Runtime node still owns layout, accessibility, visibility, and the lifecycle anchor, while the host creates and manages the native `WKWebView` child view (currently macOS only; Windows and Linux return an explicit `Unsupported` and create no placeholder browser). It is not equivalent to `GpuTextureView` and does not appear in Runtime/Scene offscreen screenshots; when it meets a non-rectangular clip, an opacity/filter group, or is occluded by later Runtime content, the host hides it automatically.
  - A headless `WebSurface` is a host content producer: the page enters no window's view tree, and captured frames leave the framework through the application's sink (the platform implementation is in `nana-window`, supporting macOS `WKWebView` and Windows WebView2; `nana-ui-host-desktop` reconciles instances against requests).
  - The box model parity tool `tools/css-parity-webview` lives outside the workspace and must never be linked into any product crate.

## Cargo features and compile boundaries

`nana-ui` sets `default = []` (no features are enabled by default): opening a desktop window requires explicitly enabling `hosted` (which implies `gpu` and pulls only the platform's primary graphics backend); enable `wgpu-backends` if you need all standard cross-platform backends, or enable `full`. It never creates a second host or GPU owner.

Control family features are routed by domain crate (`nana-ui-widgets`, `nana-ui-shell`, `nana-ui-renderer`, `nana-ui-host-desktop`) and jointly determine `ComponentSupport::compiled` (for the full table, see [Application API](application-api.md)):

- Forwarded to `nana-ui-widgets` (with `charts` and `rich-text` also forwarding to `nana-ui-renderer`): `calendar`, `charts`, `diagram`, `diff-view`, `graph-canvas`, `image-viewer`, `paint-script`, `property-grid`, `qr-code`, `reorder-list` (renamed from `controls`; `controls` remains only as a forwarding alias), `rich-text`, `terminal`, `timeline`.
- Forwarded to `nana-ui-shell` (and desktop adapters): `area-layout`, `dock` (also forwarding to `nana-ui-host-desktop/dock` and gating `nana_ui::dock` and `runtime_dock_window_update`).

Disabled control families and their dedicated dependencies are not compiled, and `nana_ui::runtime` exports only the controls compiled into the current build; `components` enables all optional families above. `component-gallery` is a separate example crate; its category navigation and demo state are not part of the public API of `nana-ui`.

Control families are split by measured compile cost and coupling boundaries at the granularity of capability islands; basic controls get no features of their own. `Workspace`, `SplitPane`, and the Shell are always compiled when `nana-ui-shell` is used: `DesktopShell::assemble` creates its own `Workspace`, so splitting it out would split the Shell. `BrowserView` is a 67-line anchor declaration, and a family of its own would gain nothing. `TerminalView`'s input routing (keyboard, pointer, paste, IME) and `TimelineEditor`'s delete-key action are reached only through `StableNodeId`-parameterized routed calls or type-erased `CapabilityRegistry` callbacks; `nana-ui-runtime` does not name the concrete component types, so input dispatch needs no conditional compilation when `terminal` or `timeline` is off.

Measurement 1 (2026-11-25, macOS Apple Silicon, `dev` profile, `CARGO_INCREMENTAL=0`, `sccache` off, dependencies already built; each run touches `crates/nana-ui-runtime/src/lib.rs` and rebuilds only the `nana-ui-runtime` unit; alternating across 3 rounds, reading the minimum):

| `nana-ui-runtime` unit | All off (`--no-default-features`) | 7 runtime-only families | `components` (all 14 families) | Off vs `components` |
| --- | --- | --- | --- | --- |
| `cargo build` | 13.63 s | 13.50 s | 17.08 s | −20.2% |
| `cargo check` | 7.03 s | 6.88 s | 7.71 s | −8.8% |

> Note: the 7 runtime-only families (`area-layout`, `diff-view`, `dock`, `paint-script`, `property-grid`, `terminal`, `timeline`) total ~11k lines compared to the ~170k-line baseline, so their individual delta sits within single-unit CPU scheduling variance; `components` additionally pulls in `nana-ui-charts`, `nana-ui-diagram`, `pulldown-cmark`, `ratex-*`, `qrcode`, and the `rich-text` / `calendar` / `image-viewer` / `graph-canvas` / `controls` modules (~20% total difference).

Measurement 2 (2026-11-25, same host, `cargo build -p nana-ui --example application-counter --no-default-features --timings --locked`, each into a clean isolated target directory with `CARGO_INCREMENTAL=0` and `sccache` off; system 1-min load average during builds was 18–30 so wall-clock timings include parallel scheduling variance, while unit counts and target sizes are deterministic):

| Desktop app profile (`application-counter`) | Clean units | Target size | Clean wall-clock | `nana-ui-runtime` unit | Warm incremental rebuild (4 units) |
| --- | --- | --- | --- | --- | --- |
| Minimal desktop (`hosted,bundled-fonts`) | 272 | 1.5 GiB | 64.05 s | 18.58 s | 21.95 s (`runtime` 15.84 s) |
| Desktop + components (`hosted,bundled-fonts,components`) | 340 | 1.8 GiB | 53.73 s | 21.15 s | 77.74 s (`runtime` 64.89 s) |
| Full (`full`) | 399 | 2.0 GiB | 71.16 s | 21.79 s | 53.77 s (`runtime` 42.82 s) |

Compared to `full` (399 units), the minimal desktop profile eliminates 127 compiled units (−31.8%), omitting `nana-ui-diagram`, `nana-ui-charts`, `pulldown-cmark`, `ratex-*`, `qrcode`, `usvg`/`resvg`/`tiny-skia`, `icu_datetime`/`icu_calendar`, `two-face`/`syntect`, `fancy-regex`, and the gated component families; compared to `hosted,bundled-fonts,components` (340 units), it eliminates 68 compiled units (−20.0%). When re-measuring, pass `--features` to cargo as two separate arguments (zsh does not split words) and make sure `RUSTC_WRAPPER` is empty: `sccache` hits otherwise bring a rebuild under 2 s.
