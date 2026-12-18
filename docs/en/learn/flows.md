---
title: End-to-end flows
---

# End-to-end flows

Reading the modules explains what each crate owns. Tracing four cross-layer flows shows why those owners fit together as one system. Each diagram starts at an external input and ends at an application callback or window pixel.

## Flow one: a state change becomes pixels

```mermaid
sequenceDiagram
  participant App as Application
  participant Host as nana-ui host scheduling
  participant Doc as RuntimeDocument
  participant Scene as UiScene
  participant GPU as Host FrameContext
  App->>Host: Queue UiMutation, or dispatch_program message
  Host->>Host: RuntimeProgram::update and prepare_window_frame
  Host->>Doc: flush(viewport, text shaper)
  Doc->>Doc: Style → text measure → layout → hit testing and accessibility
  Doc->>Scene: apply_delta(ExtractedNode, removals)
  Host->>GPU: Acquire Surface, record resource preparation and SceneWgpuPainter
  GPU->>GPU: One submit, then present
  Host->>App: window_frame_presented and recycle retired resources
```

Key points:

- **One commit, one tree.** `MutationQueue` validates and atomically commits the whole batch at the frame boundary.
- **No work without change.** A static window stays on `FrameDemand::OnDemand`; compositor animation and external texture updates wake only the windows they affect.
- **Failures discard the frame.** `FrameContext` owns encoding, submission, and discard, so a failed paint cannot leave half-published resource state.
- **Release follows presentation.** Replaced textures and frame leases become reusable only after `window_frame_presented`.
- **Hidden windows do not fake presentation.** Minimized or zero-sized windows may still prepare application work, but skip UI `flush`, Surface acquisition, and `present`.

## Flow two: a click becomes an application callback

```mermaid
sequenceDiagram
  participant OS as Native window
  participant Input as nana-ui-input
  participant Ctx as Runtime AppContext
  participant World as UiWorld
  participant App as Application callback
  OS->>Input: Platform window event
  Input->>Input: Lower to CanonicalInputEvent and add sequence and timestamp
  Input->>Ctx: route_input(event)
  Ctx->>World: Query incremental hit index, focus chain, and overlay rules
  Ctx->>App: Dispatch typed Activate / Change / Drag event
  App->>World: Write signals or commit UiMutation
```

Headless tests and DevTools use the same canonical events and `route_input` path. Platform differences stay at the host boundary, so the routing rules do not diverge between test and production windows.

## Flow three: text becomes screen pixels

```mermaid
flowchart TB
  Source["Text and TextStyle"] --> Engine["nana-text::TextEngine"]
  Engine --> Font["Font matching and fallback"]
  Font --> Shape["Grapheme / BiDi / OpenType shaping"]
  Shape --> Layout["UAX #14 line breaking, alignment, ellipsis"]
  Layout --> Store["TextLayoutStore<br/>generational handle retained on the node"]
  Store --> Extract["Runtime extracts ExtractedNode"]
  Extract --> Scene["UiScene text primitive"]
  Scene --> Atlas["SceneWgpuPainter<br/>glyph raster and atlas"]
  Atlas --> Surface["Current host frame"]
```

A width or wrapping change reruns line layout only. Text color, opacity, and geometry transforms do not touch the text engine. Variable-font axis animation reshapes real glyphs instead of scaling geometry.

## Flow four: live GPU content enters the retained tree

```mermaid
flowchart TD
  Producer["Application or independent GPU producer"] --> Texture["GpuTexture / FrameLease"]
  Texture --> Slot["HostTextureRegistry slot<br/>string name is the stable identity"]
  Slot --> View["GpuTextureView<br/>ordinary node in the tree"]
  View --> World["UiWorld: layout, clipping, hit testing, document order"]
  World --> Extract["flush extracts CustomRenderNode"]
  Extract --> Scene["UiScene / FramePlan"]
  Slot --> Painter["SceneWgpuPainter resolves the slot each frame"]
  Scene --> Painter
  Painter --> Target["Sample in document order inside the current target pass"]
```

The default path renders each producer into a texture and puts only a `GpuTextureView` in the tree, so replacing frames never rebuilds nodes. Use `GpuView` with an explicitly registered `SceneGpuRenderer` only when no intermediate texture is wanted and commands must be recorded directly into the current UI pass.

## The common structure

| Stage | Layer | Shared action |
| --- | --- | --- |
| External input | Application, OS, GPU producer | Produce business events, text, fonts, textures, or frames |
| Boundary lowering | Input, text, CSS, GPU contracts | Translate into validated framework types |
| Authority | `nana-ui-runtime` | Write `UiWorld` or read logical state directly |
| Scene projection | `nana-ui-scene` | Incrementally produce pure-data `UiScene` and `FramePlan` |
| Frame presentation | `nana-ui` / host | Record, submit, and present on the host's device and frame |

One sentence captures the boundaries: **input is lowered at the edge, `UiWorld` owns state, `UiScene` describes drawing, and the host owns the device and submission.**

## Continue reading

- [Retained tree: UiWorld](/learn/runtime-tree) · [Scene extraction](/learn/scene-extraction)
- [GPU and frame lifecycle](/learn/gpu-frame)
- [How the framework works](/reference/how-it-works) · [A frame's lifecycle](/architecture/frame)
