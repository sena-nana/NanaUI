# Live GPU Content and GPU Integration Contract

This page specifies the full technical contract for NanaUI's host GPU context (`GpuContext` / `FrameContext` / `GpuTexture`), live texture mounting (`HostTexture` / `GpuTextureView`), same-pass direct drawing (`GpuView`), cross-thread latest-frame exchange (`FrameExchange`), and per-scene offscreen production (`SceneResourceProducer`).

For windowless retained output, target planning, and multi-consumer paths (such as Spout or screen recorders), see [Off-Window Output (ExternalSurface)](output.md). The `GpuContext`, `FrameContext`, and `GpuTexture` described here are also the sole device, submission, and resource owners for that output boundary.

## Backend selection, GPU policy, and HDR presentation

### 1. Native RHI decision gate (Issue #186) and choosing WGPU backends

Issue #186 concluded **NO-GO**: WGPU remains NanaUI's only official graphics backend, and the official path stays `Logical GPU ABI -> WgpuBackend -> wgpu` (see the [Issue #186 delivery record](https://github.com/sena-nana/NanaUI/tree/docs-archive/archive/docs-notes/consumer-upgrade-2026-09-25-issue186.md)).

Framework crates do not lock the graphics backend on the application's behalf: the workspace's `wgpu` enables only `std` and `parking_lot` by default. `nana-ui` has `default = []`; enabling `gpu` pulls in only the platform's primary backend (`metal` on Apple, `dx12` on Windows, `vulkan` on Unix, plus `wgpu/naga-ir` outside Apple), while `wgpu-backends` (included in `full`) enables all standard cross-platform backends (`dx12`, `vulkan`, `gles`, `metal`). Applications that want finer control over backends can omit `wgpu-backends` and declare the required backends explicitly on their own `wgpu` dependency; `nana-ui-renderer::surface_bootstrap` (`SurfaceBootstrap`) and `nana-ui-host-desktop::hosted_context` only pick adapters among the backends actually compiled in. For how the DX12 shader compiler (`dxcompiler.dll` vs FXC) is chosen, see [Two-phase startup · DX12 shader compiler](startup.md#dx12-shader-compiler).

Built-in shaders carry compile-time `const` FNV-1a hashes (`program!` / `program_joined!` / `program_concat!`) for source identity and follow two offline precompilation paths by target:
- **Apple targets (macOS / iOS Metal without `runtime-wgsl`)**: built-in shaders are precompiled offline to entry-point-cut Metal Shading Language (MSL) and packed into a single zlib archive via `flate2` (`msl_precompiled/stages.msl.zz`). At pipeline creation, `Program::pipeline` decompresses into a transient buffer, registers stages via `wgpu::Device::create_shader_module_passthrough`, builds the pipeline, and drops the buffer immediately—leaving `0 B` of uncompressed MSL strings and `0 B` of `naga` IR resident on the CPU heap (omitting `naga` from default Apple `gpu` / `hosted` dependency graphs).
- **Non-Apple / non-Metal backends**: built-in shaders are precompiled, entry-point-cut, compacted, and compressed per stage with zlib (`flate2`) as `naga::Module` IR fed directly to `wgpu::ShaderSource::Naga` (`wgpu/naga-ir`).

Under `gpu` / `hosted` without `runtime-wgsl` (or `full`), `wgpu/wgsl`, `naga/wgsl-in`, and `naga/wgsl-out` are omitted from the graph and raw built-in WGSL strings are elided outside Windows and test builds; hosts that compile user WGSL at runtime (`MaterialProgram`) opt in via `nana-ui/runtime-wgsl` (or `full`).

### Adapter selection

The host chooses only among adapters that can present the main window. Selection happens on the startup thread, and the replacement device after device loss is chosen again by the same rules:

- The application specifies it through `StartupOptions::with_adapter(GpuAdapterChoice)`. `Matching(GpuAdapterId)` matches by vendor/device id; among multiple cards of the same model it then compares the PCI bus address, and when either side has no bus address it compares names. If that card is absent, cannot present the main window, or cannot create a device, selection falls back to automatic; this is not a startup failure.
- `Automatic` (the default) filters out adapters with no renderable surface format (`RENDER_ATTACHMENT`), prioritizes hardware graphics backends (Vulkan / Metal / DX12) supporting `DownlevelFlags::VIEW_FORMATS` ahead of incomplete GLES / CPU software adapters unless `WGPU_ADAPTER_NAME` explicitly selects one, and breaks ties by `WGPU_POWER_PREF` and enumeration order. When no compatible adapter provides a renderable surface format, startup returns `HostedGpuError::Adapter` explicitly and emits `gpu.adapter.incompatible`.
- A program reads the `GpuAdapterSelection` from this device creation through `RuntimeProgramContext::gpu_adapters()`: the adapters that can present the main window (in enumeration order), the one actually used, and whether the requested card was skipped (`requested_missing`). Contexts in which the host does not choose a device (headless, staged, embedded injection) return an empty list or only the injected device. Settings UIs should read this value instead of enumerating adapters themselves.
- Adapters are not switched while running: the application saves the new choice, and it takes effect on the next launch.
- `GpuCapabilities` exposes `supports_view_formats()`, `supports_rgba16_float_render()`, and `supports_rgba32_float_render()`, and `GpuFeatureSet` / `GpuCapability` mirror optional platform capabilities enabled on the device (`rasterizer_ordered_storage` / `RasterizerOrderedStorage`, `shader_f16` / `ShaderF16`, `subgroup` / `Subgroup`, `resource_arrays` / `ResourceArrays`, `non_uniform_indexing` / `NonUniformIndexing`). The host requests these optional capabilities best-effort when advertised by the adapter and honors `NANA_WGPU_DISABLE_FEATURES` (comma-separated: `rov`, `f16`, `subgroup`, `bindless`, `non_uniform_indexing`, `all`) to toggle any of them off for A/B testing or driver workarounds without failing device creation. `SceneWgpuPainter::try_new(gpu, format)` is `ScenePresentationProfile::sdr(format)`: it presents sRGB on every target, applying the transfer once at the boundary of a non-sRGB one; a non-sRGB target that should receive linear bytes as they are (a readback compared in linear values, a consumer that encodes for itself) passes `ScenePresentationProfile::raw_linear(format)` explicitly. `GpuContext::supports_render_format` / `supports_blendable_format` and `SceneWgpuPainter::try_new_with_presentation` verify renderable, blendable, and filterable format capabilities before creating targets or pipelines: unsupported `RGBA16_FLOAT` working-target promotion falls back to a renderable target profile with `gpu.format.fallback`, unrenderable target formats fail explicitly with `ScenePaintError::UnsupportedFormat` without panicking, and `view_formats`-dependent paths such as `NativeImportPool` reject adapters lacking `supports_view_formats()`.

### 2. Unified GPU policy (Issue #184)

`GpuContext::policy()` maintains a shared pipeline registry and work counters per device generation (`DeviceGeneration`). `SceneWgpuPainter`'s static pipelines reuse the underlying WGPU objects across windows through it. `GpuWorkSink` records buffer uploads and reallocations uniformly into the device statistics (`GpuPolicyStats`, including `upload_bytes`, `upload_writes`, `upload_copies`, `upload_flushes`, `upload_ring_allocations`, `upload_ring_waits`, `frame_slot_waits`, `frame_slot_stalls`, and more). The public boundary always stays pure `nana-gpu` types.

### 3. HDR display info and color space contract (Issue #279 / #283)

Windows declare `SurfacePresentationPolicy` (`Auto`, `Sdr`, `WideGamut`, `Hdr`, `HdrPq`, `HdrHlg`) through `WindowDescriptor::presentation_policy` (`SurfaceOptions::presentation_policy` on mobile). A Surface's wide-gamut and HDR capabilities are determined by `SurfaceCapabilities::format_capabilities`. `wgpu::Surface::display_hdr_info` returns the current display's runtime recommendations, which are used only to adjust the final tone map: Apple EDR provides relative headroom, and Windows provides peak luminance and the SDR reference white in nits. A missing value means only "unknown", not SDR, and it alone must not decide whether to enable an HDR Surface:

- **Event-driven refresh**: the host re-resolves `ResolvedSurfaceProfile` and caches `DisplayHdrInfo` when creating the Surface, on device recovery, and on display/focus events such as window move, scale, resize, and `Focused(true)` (catching OS HDR toggles while unfocused; steady-state frames do not poll the operating system, and Metal queries always run on the event thread). Capability changes reconfigure the swapchain; metadata-only changes update only the presentation uniform without rebuilding Runtime or Scene state. Active HDR surfaces without live platform metadata fall back to the conservative default headroom (`16.0`), while SDR surfaces use `1.0`; a missing SDR reference white uses the `80 nit` scRGB convention. When an embedded host receives a system display notification, it can call `EmbeddedRuntime::refresh_display_hdr_info()` (or the method of the same name on `HostedGpuContext`, covering both profile re-resolution and metadata refresh) on the window thread.
- **Linear scRGB working space and automatic fp16 promotion**: `SceneWgpuPainter`'s internal compositing working space is uniformly **premultiplied linear scRGB**. On 8-bit sRGB SDR surfaces, pure sRGB scenes keep the 8-bit sRGB working target (4 B/px, without allocating fp16 attachments or compiling a secondary pipeline set); when the scene or `clear_color` carries wide-gamut (`< 0` in linear scRGB) or HDR (`> 1`) colors, binds an `RGBA16_FLOAT` `HostTexture`, or when a `WideGamut` / `Hdr` request falls back to an SDR surface, the frame automatically promotes to an `RGBA16_FLOAT` working target and runs gamut compression and highlight roll-off in the presentation shader instead of hardware per-channel `[0, 1]` clipping. Chart marks (`ScenePrimitiveKind::Chart`) are drawn by three analytic anti-aliased pipelines for polylines, areas, and shapes (edges are a 1-device-pixel transition and do not rely on MSAA). Vertex and style arrays stay resident in the target GPU buffers by revision, and the pipelines are compiled lazily the first time a chart is encountered.
- **Color metadata for cross-thread and offscreen export**: `FrameExchange` copies texels byte for byte and does no color space conversion. When a producer needs to pass a color space across threads, it should attach a `FrameColorMetadata` to the commit (`copy_from(&texture, FrameCommit::new(epoch).with_color_metadata(metadata))`) (declaring primaries, transfer function, and alpha semantics), and the consumer reads it from `FrameLease::color_metadata()` or `FrameBinding::color_metadata()` (the old `copy_from` marks frames `Unknown`, and consumers must never silently assume sRGB). By default, `FrameBinding` directly accepts only full-range sRGB or 80-nit linear scRGB. Frames declared as P3, PQ, HLG, limited range, or non-premultiplied alpha stay in the inbox and are not sampled by mistake; the producer must convert them first or a custom consumer must handle them.
- **`nana-ui-devtools::offscreen` snapshot boundary**: always uses `BGRA8_UNORM_SRGB`. To export a PNG, use the `SnapshotImage` returned by `readback_image` / `paint_image` and call `into_png_srgb` or `write_png_with_metadata` (they convert premultiplied sRGB to straight-alpha sRGB and write the PNG sRGB chunk automatically).

### 4. Frame upload ring (UploadRing), frame slots, and caches

- **Batched upload (`UploadRing`)**: the renderer does not scatter `queue.write_buffer` / `write_texture` calls. Instead, it appends writes through `GpuWorkSink` to the current `FrameContext`'s upload batch. When `FrameContext::submit` is called, the device's pending batch (including off-frame writes and writes from previously discarded frames) and this frame's upload batch are copied with one `memcpy` into a mapped block of the `UploadRing` (capped at `32 MiB`), merged into a single upload command buffer, and land ahead of the render commands in the same `queue.submit`. This removes WGPU's internal staging allocation for each small write. (Text glyph blocks still use an in-encoder `copy_buffer_to_buffer` at the recorded position, so that multiple draws to the same target before a single submit each see the correct glyphs; see #224. Glyph atlas regions written by the second and later paints within the same frame are likewise copied at the recorded position; see "Atlas ordering for multiple targets in one frame" below. These count toward `upload_bytes` but not `upload_writes` / `upload_copies`.)
- **Bounded frame slots**: each host frame (`begin_frame` / `try_begin_frame`) holds a frame slot while recording (discard returns it immediately; submit returns it in the GPU completion callback; producer frames take no slot, see §9). When slots are full, `begin_frame()` does one bounded wait on the oldest submitted frame and frees that slot once the wait completes; `try_begin_frame()` returns `None` immediately when slots are full. The window presentation path uses `try_begin_frame()`, and **must call `get_current_texture` only after obtaining a frame slot**. (If no slot is available, it first does one non-blocking `poll`; if still full, it skips this frame and leaves the buffer already on screen in place. This prevents a transparent swapchain from taking a buffer and then waiting, which would blank the whole window.)
- **Generational caches and shared URL textures**: the pipeline and resource layout registries use a `StampedCache` isolated per `DeviceGeneration` (when full, it linearly evicts the least recently used 1/8 and compiles pipelines in parallel outside the lock). `SceneWgpuPainter` holds a single `UrlTextureCache` shared by Quad backgrounds, `border-image`, and HostTexture masks (at most 4 concurrent HTTP fetches, an idle cap of 256 entries / `64 MiB`, automatic release after 120 consecutive painted frames without a reference; raster image decode is capped at `4096 px` / `64 MiB`, SVG at `2048 px`). When GPU device recreation advances `DeviceGeneration`, `UrlTextureCache::rebind_device(generation)` drops stale-generation GPU views while preserving source descriptors for automatic recovery on subsequent paints, and `SceneWgpuPainter::invalidate_local_url` / `UrlTextureCache::invalidate_local_url` provides an explicit invalidation hook for edited local files; missing optional fetch or image-codec features report `resource.fetch_unavailable`, `resource.fetch_failed`, or `resource.image_codec_unavailable` rather than failing silently (#151).
- **Painter core shared across profiles**: incompatible output groups of the headless `PresentationDriver` share one `SceneWgpuPainter`. Profile-independent parts are stored once: the text engine, shape/raster caches and glyph atlas, `UrlTextureCache`, and motion resources. The icon atlas is target state, one per painted `RenderTargetId` (plus one for the painter's own default target). Each working format (and its URL source encoding) keeps one pipeline set (quad, mesh, icon and text programs, HostTexture, backdrop, chart), swapped in when the profile switches and built on first use. URL textures are bucketed by egress and source encoding (sRGB or legacy linear direct write), so the two encodings never overwrite each other. Each target uses only one profile for its lifetime. Whenever the shared atlas evicts or moves glyphs for any profile, the placement epoch advances, and other targets rebuild their retained `PreparedBatch`. Window hosts still hold one painter per profile.
- **Atlas ordering for multiple targets in one frame**: a `FrameContext`'s upload batch lands as a whole ahead of all of that frame's passes at submit time, and the glyph atlas is shared by every target that painter draws. So the second and later paints within one frame write their glyph regions with `copy_buffer_to_texture` at the recorded position in that frame's encoder, ordered after the passes already recorded. When a later group evicts, reuses, or compacts an earlier group's glyph rectangles, the earlier group still samples its own glyphs. The first paint still goes through the upload batch, so the cost of a single-target frame is unchanged. The same applies when a window and its same-profile outputs share a painter within one frame. These copies live with the frame's encoder: when a frame is discarded they never land, and before the next paint the painter makes the atlas forget all glyph positions, so each target re-places glyphs and rebuilds its batches. A painter records into only one frame at a time: the host submits or discards the current frame before painting into the next; two frames submitted out of order would put one frame's atlas writes under the other frame's passes.
- **Motion ordering for multiple scenes in one frame**: motion descriptors, keyframes, and clock buffers are also shared by the painter. The second and later paints in a frame upload only the changed data, at the encoder's recorded position, so a later scene does not overwrite an earlier scene's animation. The first paint keeps using the frame upload batch, and identical motion data is not uploaded twice. Ordered copies count toward upload bytes and add no submits or CPU waits. A dropped frame invalidates motion's CPU upload cache through the same shared resource ledger, and the next frame re-uploads. This rule covers both default-target and `target_id(...)` calls to `SceneWgpuPainter::paint`.
- **The painter's retained row buffers (`RetainedBuffer` / `RotatedBuffer`)**: quad instances and paint, icon instances, mesh stroke instances and clips, path gradients and instances, text presentations and fx, and motion descriptors and keyframes are eleven tables that are refilled every frame and written only where they differ. All of them are held by one implementation in `scene_paint::retained_buffer`: the frame's rows, the rows the buffer already holds, and the buffer with its capacity policy (each family states its floor, slack and shrink window as parameters, and behaves as it did before). It can be driven two ways, each with a type of its own so they cannot be mixed. A `RetainedBuffer` (nine of the tables) is `begin_frame` then `upload`, which remembers the frame's rows as the ones held. A `RotatedBuffer` (text's two, wrapping a `RetainedBuffer`) is `rotate_frame` then `send`; the next frame starts by exchanging the two CPU copies, so nothing is copied to remember them. Only a frame that was actually sent becomes what the next one is compared with: when a frame is given up before its upload (the painter returned an error part-way), the buffer and what is known of it stay as the last send left them. After `invalidate()` the next send writes the whole table, with or without a rotation in between. Replacing a buffer advances its generation, and the bind groups naming it are rebuilt from that: quad's image bind groups compare the paint buffer's generation where they are built, and a replaced buffer takes the fallback group with them. Bindings a target built against an image (a quad's URL image, a mesh's pattern, a host texture's URL mask) have one way out, `TargetResources::invalidate_image_bindings`, used both when an image is published and when the document's egress changes.
- **Painter resource counters**: `SceneWgpuPainter::text_glyph_counters()` reports the glyph atlas, raster cache, and glyph uploads. `resource_counters()` (`ScenePainterResourceCounters`) reports icon atlas count and bytes, URL texture count, uploaded GPU bytes (including all mips, excluding driver padding), pending CPU upload bytes, and in-flight loads. Headless hosts read the same numbers for the shared painter through `PresentationDriver::text_glyph_counters()` / `painter_resource_counters()`. All of these are texel bytes allocated by the painter, not driver video memory.
- **Unified single-sample pipeline and target reuse**: all built-in drawing families (`Quad`, `Mesh`/`Path`, `Icon`, `Text`, `Chart`, `HostTexture`, `Backdrop`) run on a single unified `sample_count = 1` ordered pipeline with analytic anti-aliasing—no 4x MSAA attachment or dual-track pipeline variants are allocated. Same-size, same-format, same-profile targets keep their linear color attachment, bindings, and group caches across frames. Resizing rebuilds size-dependent textures, while device pipeline-cache hits skip shader module and pipeline layout recreation.
- **Unified `SceneWgpuPainter::paint` request/outcome contract**: the public paint entry point is `SceneWgpuPainter::paint(&mut self, request: PaintRequest<'_>) -> Result<PaintOutcome, ScenePaintError>`. Callers start from `PaintRequest::new(scene, frame, target, viewport)`, chain optional `.target_id(...)` / `.maybe_target_id(...)`, `.options(...)`, `.host_textures(...)` / `.maybe_host_textures(...)`, and `.gpu_renderers(...)` / `.maybe_gpu_renderers(...)`, and inspect the returned `PaintOutcome { used_partial_damage, used_cached_dest, used_direct_routing }` directly (replacing `paint_with_options`, `paint_target`, `paint_target_with_options`, and the side-channel `last_frame_used_partial_damage()` query). The hosted presentation path goes through the crate-internal `paint_onto`, and `RecordedPresentation::painted` brings back a `TargetPainted` (which part of the target the frame wrote, and what the target shows now), with no post-paint reverse revision-sync callbacks into the painter.
- **Unified partial damage and generalized clear folding (`UiScene` + `HostTexture` + `BaseClearAction`)**: `UiScene` assigns each scene stream a unique `scene_stream_id` and keeps a 32-entry ring damage history (`DamageHistory`) (`damage_revision()`, `damage_since(after_stream, after_rev)`), conservatively unioning pre- and post-mutation world AABBs during `apply_delta*` and falling back to `None` on root, theme, effect, scroll, reorder, sticky-geometry, unbounded, projective, or filter-group mutations. A single partial-damage authority (`nana-ui-renderer`'s `scene_paint/damage.rs`) unions `UiScene::damage_since` (padded by 1 px for AA) with `HostTextureRegistry::slot_damage_since`, runs fixed-point top-level `Backdrop` propagation (`dest_rect ∪ sample_rect` so stale post-backdrop pixels from the prior frame cannot leak into the blur kernel), and applies one `< 75%` area and command/group eligibility gate across both `Retained` and `Direct` routing: consecutive small-damage UI updates on non-preserved targets stay `Retained` (scissored redraw into `dest.color` + full blit) instead of thrashing to full-frame `Direct`, while preserved-target calls fail closed (`used_partial_damage = false`) if Frame N's backdrop expands beyond caller-supplied `options.damage`. Root clear handling is unified into `BaseClearAction` (`Clear` | `FoldFirstQuad` | `ReplaceWithFirstHostTexture`): an opaque solid, borderless, unrounded command-0 `Quad` whose conservative interior (`ceil`/`floor`) covers the active region folds directly into hardware `LoadOp::Clear` or scissored `DestPipelines::draw_clear_rect` (`blit.wgsl::fs_solid_clear`) with that quad draw skipped, while an axis-aligned full-cover `HostTexture` uses `ReplaceWithFirstHostTexture`.
- **One frame identity, surface cursors and batch traits**: the painter's caches (stationary dest reuse, batch reuse, kept pixels as an incremental base) share one frame identity, `FrameKey` (a `TargetConfig` plus a `SceneVersion`), instead of each comparing fields of its own. Every cache asks one of two relations: `same_content` (the same content, so commands and finished pixels can be reused as they are) or `same_stream` (the same scene stream, so retained pixels are a base for incremental repaint). The versions of painter-owned resources (URL textures, glyph atlas placement) move while a batch is built, so they are read as a `ResourceVersion` where they are compared and are not frozen with the identity. Every surface that keeps pixels, whether the painter's own dest or a preserved backbuffer the host hands back, is described by the same thing: the `SurfaceCursor` of the frame painted there (the frame identity, the `ResourceVersion` at that time, each host texture slot's damage revision when the paint began, the target's pixel lineage, and the presentation parameters). How far such a surface is from the current frame has one way of asking, `damage::delta_since`: the scene's own damage history (`UiScene::damage_since`) with each slot's (`HostTextureRegistry::slot_damage_since`), spread through the current batch's `Backdrop`s. It is evaluated inside the same paint, against the batch that paints the frame (the one just built; for a frame the dest already shows, the one kept from when it was painted, and the whole frame when none was kept), so there is no pre-paint query and no cached answer to re-validate while painting. Nothing accumulates per surface: a backbuffer painted three frames ago and a dest painted last frame differ only in their cursors. The host's `WindowBackbuffers` is therefore only a shelf of cursors by buffer index, with the cursor of the frame on screen beside them: it hands the cursor of a buffer that kept its contents to `paint_onto` and stores the cursor the painter returns (`TargetPainted::cursor`) once the frame is presented. The rectangle the painter reports it wrote (`TargetPainted::damage`) says what that buffer lacked of the frame it held, while presenting with a dirty rectangle has to say how the new frame differs from the one on screen; the first covers the second only when the cursor of the frame on screen also leads to the new one (`SurfaceCursor::leads_to`), and only then is it presented with; otherwise the frame is presented whole. What no damage can describe (a reloaded image, a changed material or fetch host, a target rolled back and rebuilt after a dropped frame) renews the lineage, which ends every cursor handed out before; a frame with anything moving on the GPU yields no cursor. The public `ScenePaintOptions::damage` stays for a caller that works its rectangle out itself, unchanged, and wins when both are given. The display-list facts that routing and partial repaint need (external pixels, a `Backdrop`, a blend that reads its backdrop, whether the list can be repainted under a scissor, where the text-free prefix ends, the `Backdrop`s outside every group, where each `HostTexture` command is) are derived once as `BatchTraits` when the batch is built and stored with it; a frame that reuses the batch reads them, and refreshing host texture bindings and collecting slot damage visit only those positions and walk no commands. The frame plan itself is a handful of decisions evaluated in order, each about one thing: the retained base (none, a text-free prefix, or a whole frame with its delta; the two kinds never meet, since a prefix is kept only while per-glyph presentation moves text and a whole frame is a base only while nothing on the GPU moves), where the frame is painted (straight onto the target or into the dest), how the dest is prepared and what happens to its prefix, the partial repaint rects, and the root pass's first pixels.


### 5. Shader and pipeline cache across launches

Every `GpuContext` whose device has `PIPELINE_CACHE` (the hosted device requests it whenever the adapter offers it) owns one pipeline cache and makes it the device default through the fork's `wgpu::Device::set_default_pipeline_cache`. Every pipeline created without naming a cache goes through it — all scene families, surface and text materials, chart programs, and renderers that build pipelines on the raw device. On DX12 it holds compiled shader bytecode, so a stage found there skips naga's HLSL compile in DXC/FXC; on Vulkan it is the driver's `VkPipelineCache`. Metal and GL have none (`pipeline_cache_key()` is `None`).

Precompiled shaders and non-panicking failure path:

- **Three built-in precompiled paths & Apple floor**: Windows DX12 uses `scene_paint::precompiled` (DXIL); Apple Metal uses `scene_paint::msl_precompiled` (one compressed archive `stages.msl.zz`, targeting a minimum floor of macOS 13.0+ / iOS 16.0+ with `MSL 3.0`; built-in shaders use no 3.1 features, and `nana-packager`'s default `minimum_system_version = "14.0"` is a separate packaging default); other targets use entry-point-compacted `naga_ir` serialized with the self-contained binary `NAGA1` codec (`scene_paint::naga_ir::codec`, with no `bincode` dependency). At runtime, Metal devices reporting an MSL version below `(3, 0)` are not fed 3.0 MSL and take the fallback/error path cleanly, while `wgpu_hal::metal::Device` honors the leading `// language: metal<maj>.<min>` header capped to adapter support.
- **Lazy scoped shared decompression (`ArchiveScope` + `ArchiveLease`)**: `msl_precompiled::archive_scope()` opens a zero-work pinning scope and `lease_archive()` uses a `Weak` cache so worker threads inside `SceneWgpuPainter::try_new_with_presentation` / `try_build_pipeline_set` perform zero decompressions on a warm pipeline-cache hit and share a single decompression on cold misses (recorded under `gpu::MSL_ARCHIVE_DECOMPRESSIONS`, `gpu::MSL_ARCHIVE_DECOMPRESS_NS`, and `gpu::MSL_ARCHIVE_DECOMPRESSED_BYTES`). Exiting the outer `ArchiveScope` drops the strong reference back to `0 B` of resident uncompressed MSL in steady state.
- **Error scopes & `try_new*`**: precompiled module/pipeline creation runs inside `OutOfMemory` / `Internal` / `Validation` error scopes. On failure or a missing stage, `Program::try_pipeline` records `gpu::SHADER_PRECOMPILED_FALLBACK` and falls back to runtime WGSL when `runtime-wgsl` (or tests) is enabled, or records `gpu::SHADER_BUILD_FAILED` and returns `Err(ScenePaintError::ShaderUnavailable)` without panicking (rejected custom WGSL materials emit `gpu.material.rejected`). Hosts and output drivers use `SceneWgpuPainter::try_new` / `SceneWgpuPainter::try_new_with_presentation` (`Result<Self, ScenePainterError>`) to surface initialization errors cleanly; see [Startup, Size, Frames and Performance](startup.md) for regeneration commands and freshness checks (`precompiled_msl_stages_are_fresh` and `precompiled_msl_stages_pass_metal_syntax_check`).

The framework hands out and takes back bytes; the host decides where they live:

- `GpuContext::pipeline_cache_key()` names what the bytes belong to; `file_stem()` is `dx12` (bytecode is adapter-independent) or `vulkan-<vendor>-<device>`.
- `load_pipeline_cache(&bytes)` replaces the cache before painters are built; `pipeline_cache_data()` returns the bytes to save. `restore_pipeline_cache` / `persist_pipeline_cache` do the same through a `PipelineCacheStore` (`load` / `save`).
- Hosted applications pass a store with `NanaApplicationBuilder::pipeline_cache(store)` (or `StartupOptions::pipeline_cache`): the `nana-startup-gpu` thread restores it before the painter compiles and saves it once the painter is built.
- Pipelines compiled later (materials, charts, families built on demand) are saved by `PipelineCacheSaver`: on a thread of its own, every `PipelineCacheSaver::DEFAULT_INTERVAL` (10 s), it reads how many pipelines went through the device cache (the fork's `wgpu::PipelineCache::pipelines_built`), saves only once a burst of compiles has settled (two checks in a row see the same count), and only when the cache actually grew (`GpuContext::persist_pipeline_cache_if_grown`): pipelines that hit the cache and idle time write nothing, and an idle check reads one counter. A clean host shutdown (`WindowManager`'s drop, beside the store's final flush) saves once more what grew. A lost device is never saved.
- After a device loss the host restores the cache from the same store onto the new device before the painters and program renderers rebuild on it (`switch_gpu`), so the rebuild after a TDR skips the compiler like a warm start. That read runs on the event thread in the same stretch where recovery already blocks on the new device, not on a frame path. Hosts that do not use `pipeline_cache(store)` call the methods above themselves, and can use `PipelineCacheSaver::spawn(&gpu, store, interval)` directly.
- The saved bytes carry an envelope (magic, key, length, checksum) over wgpu's own header and validation key, and the DX12 payload checksums each entry. Bytes that are not a cache, belong to another key, are truncated or corrupted, or that the backend rejects are refused (`PipelineCacheLoad::Refused`) and the device compiles as if nothing had been loaded; no backend validation error is raised. A driver update invalidates Vulkan data inside wgpu/the driver, and a DXC update invalidates DX12 data through the validation key; both silently recompile.

#### Design note: a seed cache instead of precompiled DXIL

Not implemented; this weighs the option. Could a shipped seed cache make the first launch warm too, and so retire the passthrough DXIL in `crates/nana-ui-renderer/src/scene_paint/precompiled/`? A DX12 cache entry is keyed by a hash of the HLSL naga writes, the entry point, the target profile (stage and shader model) and the compile options (`InstanceFlags::DEBUG`, the strip-debug-info workaround, whether the device enabled `SHADER_F16`/`SHADER_I16`), and the validation key binds the whole bytes to the compiler (kind, version, DXC commit). For a seed to hit on a user's machine, all of these must be settled at build time:

- **Pinning the shader model.** naga itself supports SM 6.0 (`naga::back::hlsl::ShaderModel::V6_0`; the precompiled DXIL is `*_6_0`), and no fork change is needed: wgpu already has `Dx12BackendOptions::force_shader_model` (`unsafe ForceShaderModelToken::with_shader_model`), wgpu-hal takes `min(adapter maximum, forced)`, and forcing `V6_0` makes every DXIL-capable adapter write SM 6.0. The cost is device-wide: features gated on a higher model go with it (`SHADER_F16` needs 6.2, mesh shaders and ray queries 6.5, 64-bit atomics 6.6), including ones an application requests through `shared_device_features`; the framework's own pipelines need none of them. It may only be set with DXC: FXC has no maximum, so the forced value would send it SM 6.0, and FXC stops at 5.1. Debug and release options also differ, so a seed is generated with release flags.
- **Shipping `dxcompiler.dll`.** wgpu loads only that file (`Dx12Compiler::DynamicDxc { dxc_path }`). The x64 `dxcompiler.dll` of DXC v1.8.2502 is 17 986 592 bytes (about 17.2 MiB), against about 550 KB for the 21 precompiled DXIL stages and their generated code. A seed hits only for the DLL build that made it; an application shipping another DXC version has the whole seed dropped by the validation key.
- **The FXC fallback.** FXC's identity is the fixed `fxc d3dcompiler_47` and its shader model is always 5.1, so an FXC seed is the one that would hit on any Windows with nothing shipped. But the key's file stem, `dx12`, is the same for both compilers, so one store holds one kind of bytes, and the other compiler's validation key refuses them and recompiles everything; covering both means shipping two seeds and picking by the compiler the device got. Precompiled DXIL loads as passthrough under either.
- **Recommendation: keep precompiled DXIL, ship no seed cache, and do not pin the shader model in the framework.** The precompiled path does not depend on the compiler, needs no 17 MB DLL and costs no device features; the runtime cache already makes every launch after the first warm for the remaining pipelines (materials, charts, families built on demand). If a first-launch need appears, a seed belongs to the application: one that already ships DXC generates it in its own build with the same DLL, release flags and `force_shader_model = V6_0`; or, for applications without DXC, a single FXC seed covering the framework families outside the precompiled set. Measure either before adopting it.

### 6. Measured: wgpu-core validation share and input-to-present latency (2026-11-11)

Two fork changes to `third_party/wgpu` were held until measured: (a) letting trusted framework passes skip wgpu-core's per-draw validation and resource tracking, and (b) frame pacing on the frame-latency waitable. Machine: Windows 11, RTX 5060 Ti, 60 Hz display, release build with `CARGO_PROFILE_RELEASE_DEBUG=limited`. Probes are measurement tools only (examples and a script); nothing was added to product frame paths.

**Painter CPU.** `stack-sampler` suspends the bench's busiest thread every 2 ms for 8 s (one register read and stack copy, 25–37 µs per sample), walks the copy with dbghelp including inline frames, and `perf/stack_attribution.py` charges each sample to the leaf-most owned frame (`alloc`/`core`/heap/`memcpy` frames go to their caller). "Blocked" samples were inside a kernel wait. CPU per frame = thread CPU time / frames over the same window. "core in replay" = wgpu-core's own frames under `encode_render_pass`, where each recorded draw and `set_*` is validated, tracked and replayed: the most that skipping validation could save, since it also holds bookkeeping that must stay.

| Scene | Backend | Draws/frame | CPU µs/frame | Blocked | NanaUI | wgpu-core | hal + driver | core in replay |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `ui-dense-2k` | DX12 | 4 | 275 | 91% | 10.0% | 13.3% | 70.5% | 11.9 µs |
| `host-textures-64` | DX12 | 68 | 1405 | 32% | 6.4% | 12.2% | 76.5% | 110 µs |
| `shader-nodes-256` | DX12 | 14 | 247 | 86% | 33.4% | 11.6% | 50.5% | 13.4 µs |
| `text-paint-color` | DX12 | 3 | 3584 | 0% | 93.4% | 0.8% | 5.3% | 10.9 µs |
| `text-constraint-resize` | DX12 | 2 | 19584 | 0% | 96.1% | 0.5% | 2.1% | 35 µs |
| `ui-dense-2k` | Vulkan | 4 | 104 | 90% | 14.4% | 19.0% | 62.5% | 8.7 µs |
| `host-textures-64` | Vulkan | 68 | 1322 | 32% | 8.3% | 14.2% | 74.8% | 117 µs |
| `shader-nodes-256` | Vulkan | 14 | 182 | 84% | 36.1% | 11.1% | 50.0% | 9.5 µs |
| `text-paint-color` | Vulkan | 3 | 3918 | 0% | 93.5% | 1.2% | 4.9% | 19.9 µs |
| `text-constraint-resize` | Vulkan | 2 | 21690 | 0% | 97.2% | 0.5% | 1.4% | 22.1 µs |

Shares are of non-blocked samples. The remainder is the `wgpu` front end (≤1.3%) and OS/other frames.

- The painter batches 2,000 nodes into 4 draws, so per-draw validation has almost nothing to scale with. The UI scenes are GPU-bound: the main thread waits in `GpuContext::begin_frame` for a frame slot (`Device::maintain`).
- `host-textures-64` is the many-small-passes case (the bench's 64 producer passes plus the UI pass). Its cost is driver work: 25% is the bench's own `queue.write_buffer` calls, and inside `command_encoder_finish`, 42% is wgpu-core opening a new hal command list per pass (`InnerCommandEncoder::open_pass` → `begin_encoding`, 290 µs/frame on DX12 and 528 µs on Vulkan). Only 19% of `finish` is wgpu-core's own code.
- NanaUI's own work, by inclusive share of CPU: text is 3.5% in `ui-dense-2k`, 57% in `text-paint-color` (mostly `RuntimeDocument::flush`; the painter is 9.6%. Split apart, the text engine itself is close to 0: it is the generic cost of repainting each node, see §12) and 84% in `text-constraint-resize`. Icons are 0.5% in `ui-dense-2k`. None of the `gpu-scene-*` scenarios draws vector paths, so this measurement does not cover path cost; paths are measured in §10.

**(a) Verdict: no-go.** Skipping validation would save at most 9–35 µs/frame in ordinary scenes and about 110–117 µs in the 65-pass synthetic. That is under 1% of CPU in text-heavy frames, where NanaUI's own work is 93–97%. Revisit only if a real scene shows hundreds of draws or passes per frame. Even then, the per-pass command-list opening is the larger target (measured in §11: also a no-go).

**Input-to-present latency.** `input-latency-probe` opens an ordinary hosted window (Mailbox, `desired_maximum_frame_latency` 1, wgpu's default `Dx12UseFrameLatencyWaitableObject::Wait`). A driver thread posts `WM_LBUTTONDOWN` at random 120–250 ms intervals, and each press flips the window's color. Timestamps are all QPC: `post` before `PostMessageW`, `input` in `RuntimeProgram::input_event` (after lowering and routing), `prepare` and `presented` in the frame hooks (after `present` returned, with the host's stage gauges), and `screen`, the Desktop Duplication `LastPresentTime` of the first composed desktop frame showing the new color. wgpu exposes no `GetFrameStatistics` for the swapchain, so DWM's present time stands in for DXGI frame statistics. Samples where DWM folded more than one update into a frame were dropped. All values are in ms; n = 161–297 per row.

| Window | Backend | post→input | input→prepare | prepare→presented | presented→screen | **post→screen p50 / p90 / p99** | `acquire` p50 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| idle (on demand) | DX12 | 0.37 | 0.19 | 0.88 | 7.01 | **8.5 / 12.8 / 15.9** | 0.024 |
| idle (on demand) | Vulkan | 0.37 | 0.20 | 0.75 | 5.55 | **7.0 / 11.0 / 15.2** | 0.039 |
| continuous 60 fps | DX12 | 0.46 | 0.12 | 15.44 | 16.32 | **32.4 / 38.7 / 40.3** | 14.64 |
| continuous 60 fps | Vulkan | 0.34 | 0.14 | 0.56 | 5.48 | **6.6 / 10.1 / 13.4** | 0.029 |
| continuous 60, waitable `DontWait` (A/B) | DX12 | 0.33 | 0.12 | 0.69 | 55.66 | **59.3 / 68.1 / 74.1** | 0.019 |
| continuous 60, waitable `None` (A/B) | DX12 | 0.34 | 0.12 | 0.64 | 53.55 | **56.5 / 66.7 / 72.2** | 0.019 |

Each cell other than post→screen is a p50. The A/B rows came from a temporary, uncommitted patch that set `backend_options.dx12.latency_waitable_object` from `WGPU_DX12_USE_FRAME_LATENCY_WAITABLE_OBJECT` in `hosted_context::instance_descriptor`.

- Idle UI, which is most NanaUI frames: the input reaches the screen in about 8.5 ms (DX12) or 7 ms (Vulkan) at p50. Of that, about 1.4 ms is NanaUI from post to present, and about 82% is DWM waiting for the next 60 Hz vblank to compose. Frame slots (`reserve` 0.004 ms), the swapchain and the waitable add nothing.
- A continuously redrawing DX12 window is the case that queues. `acquire` blocks 14.6 ms on the frame-latency waitable after the frame has already applied the input, and the presented frame then waits another refresh for DWM. The waitable itself is required: with it disabled, DXGI queues about three frames and p50 rises to 56–59 ms. Vulkan on the same machine does not block (6.6 ms).

**(b) Verdict (an estimate; the measurement below overturns it): go for DX12, scoped to continuously redrawing windows.** Do not remove the wait; move it. Wait on the waitable at the start of the frame, before input is drained and the frame prepared, instead of inside `get_current_texture`. wgpu already creates the handle (`Dx12UseFrameLatencyWaitableObject::DontWait`, hal `dx12::Surface::waitable_handle()`), so the fork needs only an additive way for the host to wait on it. This is an estimate, not a measurement: input that arrives during the wait still waits for the rest of it, so the expected p50 gain is about half of the 14.6 ms block, roughly 32 → 25 ms. Reaching Vulkan's ~7 ms would also need phase alignment (presenting just before DWM composes). Idle on-demand UI gains nothing. Metal drawable timing was not measured (no macOS host), so it stays deferred.

**(b) Measured afterwards (2026-11-12): no-go.** A temporary patch, now reverted, added `wgpu::Surface::wait_for_frame_latency(timeout)` to the fork. On DX12 it took the waitable's count ahead of the acquire, and the acquire then skipped its own wait. The scene host called it at the start of `redraw` for `Continuous` windows, before messages, input and the document flush, and an environment variable switched between the old and new behaviour. A third variant, *latency 2*, also set `desired_maximum_frame_latency` to 2, with the start wait on. `input-latency-probe` runs alternated old, new and latency 2 in rotating order, 10 rounds for `--continuous 60` and 4 for idle, on DX12 and Vulkan, with 50 measured clicks per run. The ML training job kept GPU utilization between 19% and 99% (mean about 60%, `nvidia-smi` before and after each run). Another session was compiling at `-j 4` throughout. That is why the comparison is per round, not between absolute numbers.

The desktop switched between two states during the runs. In about a third of the continuous DX12 runs nothing blocked: `acquire` took 0.02 ms, presented → screen about 4 ms, and the old behaviour had a p50 of 5.9 ms. In the rest it was the state measured above: `acquire` took 15.5 ms, presented → screen 16.4 ms. The rows below are that blocking state. Paired deltas compare run p50s within a round where all three variants were in the same state (7 rounds).

| DX12, continuous 60, blocking state | runs | p50 / p90 (all clicks) | run p50: median [range] | `acquire` p50 | post → input p50 | paired Δ vs old: median [range], better in |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| old: wait in `acquire` | 7 | 33.1 / 41.9 | 35.4 [25.9–39.3] | 15.47 | 2.36 | — |
| new: wait at frame start | 8 | 34.6 / 42.8 | 36.0 [25.7–39.5] | 0.02 | 3.06 | +2.1 [−13.6…+11.2], 3/7 |
| latency 2 (with the start wait) | 8 | 28.4 / 38.1 | 28.6 [23.9–38.7] | 0.02 | 0.31 | −4.2 [−13.9…+4.7], 6/7 |

The controls show how much runs move with no real change. The variant only acts on continuous DX12 windows, yet idle DX12, idle Vulkan and continuous Vulkan move 0.1–0.6 ms by p50 and differ by up to ±3 ms in single paired runs. Continuous Vulkan over 10 rounds: old 5.3 / 9.0, new 5.3 / 8.9, latency 2 5.2 / 9.1. Idle DX12 over 4 rounds: 3.8 / 8.0, 4.1 / 8.7, 4.4 / 9.3.

- Moving the wait does not help. The wait leaves `acquire` and appears in input → prepare, but end-to-end latency does not drop. As expected, a press requests its frame immediately and is already applied when that frame starts. In addition, a press that arrives while the loop waits at the start is now read after that wait; the old order read it before (post → input rose from 2.4 to 3.1 ms). The change was reverted (fork API, host call, fork test).
- Only latency 2 came out ahead, by about 4–5 ms, still far from Vulkan's ~5 ms, and it was measured together with the start wait. It is a separate change: it queues one more frame, which can raise latency when the GPU is the bottleneck. It would need its own A/B, without the start wait, before anything ships.
- Whether DX12 blocks at all depends on the desktop's state, not on NanaUI: the same build, minutes apart, gave 5.9 ms and 33 ms. §6's 32.4 ms is the blocking state, not a constant.

**Latency 2 measured alone (2026-11-12): go, shipped for continuously redrawing DX12 windows.** The row above did not test latency 2. Its patch set only the surface's initial configuration, and the per-frame present policy (`live_resize_policy_change` in `hosted_context.rs`, called from the scene host's `resize_window` on every redraw) put a steady window back to latency 1 on its first frame. This time a temporary build read the steady latency in that policy from an environment variable, and the probe's surface report, taken after the first frame, confirmed 2 in every latency-2 run and 1 in every other run. There was no start wait. The probe now also records every presented frame of the measured clicks (`frames`: throughput, interval between `present` returns, intervals longer than 1.5 periods, and per-frame `acquire`). Interleaved runs: 10 rounds of DX12 `--continuous 60`, DX12 idle and Vulkan `--continuous 60` at 60 clicks per run, the mode order rotating and the variant order alternating each round, then 8 more rounds of DX12 `--continuous 60` alone at 40 clicks. The ML training job kept GPU utilization at 10–99% (mean 56%), and another session was compiling at `-j 4`.

The state is classified by the latency-1 run (blocking when its `acquire` p50 exceeds 5 ms), because latency 2 removes the acquire wait itself. All 18 continuous DX12 latency-1 runs were in the blocking state. The non-blocking state did not occur this time, so it could not be measured directly.

| Window, variant | runs | post→screen p50 / p90 / p99 | run p50: median [range] | `acquire` p50 | prepare→presented | presented→screen | fps | frame interval p50 / p90 / p99 | intervals > 25 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 continuous 60, latency 1 (blocking) | 18 | 32.7 / 42.8 / 47.5 | 33.8 [24.3–40.4] | 14.03 | 13.0 | 16.5 | 60.0 | 16.7 / 16.9 / 17.8 | 2 of 11,716 |
| DX12 continuous 60, latency 2 | 18 | **10.0 / 17.5 / 21.6** | 10.1 [8.6–12.5] | 0.02 | 0.6 | 8.7 | 64.7 | 16.6 / 17.2 / 18.6 | 1 of 11,286 |
| DX12 idle, latency 1 | 10 | 5.3 / 9.3 | 5.2 [4.9–5.8] | 0.02 | | | | | |
| DX12 idle, latency 2 | 10 | 5.6 / 8.8 | 5.6 [4.8–6.9] | 0.02 | | | | | |
| Vulkan continuous 60, latency 1 | 10 | 5.2 / 9.7 | 5.1 [4.6–6.3] | 0.03 | 0.5 | 4.1 | 64.8 | 16.6 / 17.1 | |
| Vulkan continuous 60, latency 2 | 10 | 5.3 / 9.3 | 5.3 [4.1–6.0] | 0.03 | 0.5 | 4.2 | 64.9 | 16.6 / 17.1 | |

Paired Δ (latency 2 − latency 1, run p50 within a round): continuous DX12 −22.8 ms median [−30.5…−14.8], faster in **18/18** rounds (10/10 in the first batch, 8/8 in the second). Idle DX12 +0.2 ms [−0.3…+1.2], faster in 3/10. Continuous Vulkan −0.2 ms [−1.6…+1.2], faster in 6/10. Stage columns are medians of run p50s. Continuous throughput above 60 fps is the click redraws on top of the 60 fps cadence; at latency 1 they are absorbed by the blocked acquire.

- In the blocking state, latency 2 takes the acquire wait out completely (14 → 0.02 ms) and cuts presented → screen from a full refresh to about half of one. The clicked frame now queues behind at most one earlier frame instead of waiting for it in `acquire` and again in DWM. p50 drops by about 23 ms and p90 by about 25 ms, with no extra long frames and no lower throughput. It is still about 5 ms behind Vulkan, which never queues here.
- The non-blocking state cannot get worse. `SetMaximumFrameLatency` only caps the queue. In that state latency 1 never reaches the cap (`acquire` 0.02 ms), so a cap of 2 changes nothing there. The worst case is still bounded by the 10 ms measured with a queued frame. Vulkan, which never blocks, moves by −0.2 ms.
- Cost: one more back buffer per such window (wgpu-hal allocates latency + 1), and one swapchain reconfigure whenever the program switches between continuous and on-demand.
- Shipped: `steady_frame_latency` in `hosted_context.rs` gives latency 2 to a live resize (as before) and to a DX12 surface whose program either returns `FrameDemand::Continuous` from `frame_demand` or opts into `RuntimeProgram::continuous_presentation` (for an external producer driving an `OnDemand` window continuously). The scene host passes that in `resize_window` on every redraw. Using `continuous_presentation` keeps `FrameDemand::OnDemand` so the event loop does not arm a second periodic timer or run hidden GPU ticks. A compositor motion or a window output does not count, so short animations do not reconfigure the swapchain. Idle and on-demand windows and the other backends keep latency 1. Metal was not measured.
- What puts the desktop into the blocking state is still unknown. PresentMon (the FrameView SDK copy on this machine) needs elevation to trace, so present modes (independent flip vs composed) were not recorded. On the previous day about a third of runs did not block. On this day none of 19 did. The probe window was the same 480 × 320 window throughout.

Commands (from the repository root; S is a scratch directory):

```sh
export CARGO_PROFILE_RELEASE_DEBUG=limited
cargo build -j 12 --release -p nana-ui --bin nana-gpu-scene-benchmark --features gpu
cargo build -j 12 --release -p nana-ui --example stack-sampler --example input-latency-probe --features hosted,bundled-fonts
# per backend (dx12 | vulkan) and scene
WGPU_BACKEND=dx12 target/release/examples/stack-sampler.exe --delay-ms 3000 --duration-ms 8000 --interval-us 2000 \
  --out $S/dx12-ui-dense-2k.folded -- target/release/nana-gpu-scene-benchmark.exe \
  --scenario perf/scenarios/gpu-scene-ui-dense-2k.json --sample-seconds 12 --output $S/dx12-ui-dense-2k.bench.json
python perf/stack_attribution.py $S/dx12-ui-dense-2k.folded            # tables; --json for a summary
WGPU_BACKEND=dx12 target/release/examples/input-latency-probe.exe --clicks 300 --output $S/lat-dx12.json
WGPU_BACKEND=dx12 target/release/examples/input-latency-probe.exe --clicks 300 --continuous 60 --output $S/lat-dx12-c60.json
```

### 7. Measured: a persistently mapped upload path (2026-11-11)

The proposed fork change: a buffer created mapped and never unmapped, which NanaUI writes directly once its frame-slot fences show the GPU is not reading that range. It would drop `UploadRing`'s mapped chunk and copy commands, and the text staging ring's `write_buffer_with` and `copy_buffer_to_buffer`. On unified-memory devices the GPU would read that memory directly; on discrete GPUs it would sit in an upload heap or ReBAR. **Decision: not done**, for the reasons the two measurements below give. Same machine as §6 (RTX 5060 Ti discrete, plus the Intel integrated GPU of the Core Ultra 7 265K), release builds. Metal was not measured (no macOS host). The text-engine page's figure of about fifty thousand instructions per `write_buffer` comes from Metal, which has unified memory and is where this change would pay most; re-measure there when a Mac is available.

**The upload paths alone (`crates/nana-gpu/examples/upload-cost.rs`).** Each frame clears a 256×256 target in a render pass, writes `writes` runs of `bytes` bytes to their own destination buffers, calls `FrameContext::submit`, and waits for that frame (one submission in flight at a time). Timing is `QueryThreadCycleTime`, so blocked waits do not count. The table gives the sum of two medians over 2000 frames, thread cycles from the writes to the return of the submit and in the wait for the frame, minus the same frame without uploads, in thousands of cycles (about 3.8 thousand cycles = 1 µs). `ring` is `UploadRing`; `text` is the text path (one `write_buffer_with` plus one copy per run); `copy` records only the copy commands, from a source already on the GPU; `memcpy` copies the same bytes into upload memory that stays mapped, the floor of a persistently mapped path. The example also has `queue` (one `queue.write_buffer` per run), left out of the table.

| Adapter | Backend | Empty frame | 4×256 B: ring / text / copy / memcpy | 32×1 KiB: ring / text / copy / memcpy | 8×64 KiB: ring / text / copy / memcpy |
| --- | --- | ---: | --- | --- | --- |
| RTX 5060 Ti | DX12 | 370–416 | +230 / +282 / +101 / +12 | +199 / +277 / +140 / −5 | +759 / +567 / −122 / +157 |
| RTX 5060 Ti | Vulkan | 310–394 | −52 / −71 / −71 / −85 | +131 / +138 / +114 / +15 | +741 / +225 / −16 / +246 |
| Intel integrated | DX12 | 99–134 | +59 / +102 / +37 / +4 | +143 / +277 / +155 / −10 | +165 / +271 / +100 / +31 |
| Intel integrated | Vulkan | 67–71 | +22 / +30 / +11 / −5 | +108 / +114 / +130 / +32 | +154 / +109 / +75 / +65 |

On NVIDIA the empty frame itself varies by ±50 thousand cycles on both backends; the negative numbers are that noise.

- Small uploads add 6–75 µs a frame (`ring` minus `memcpy`): the most a persistently mapped path could save. Most of it is the driver's cost for the copy commands and the extra command buffer (the `copy` column), not the staging itself.
- Every `write_buffer_with` / `write_buffer` call makes wgpu-core create a staging buffer: about 160–180 thousand cycles (about 45 µs) on NVIDIA DX12. The text path pays it once in each frame that writes instances.
- `ring` writing 512 KiB on NVIDIA adds about 750 thousand cycles, far more than copying the same bytes into mapped memory; Intel does not show it. The cause was not found (that cell was not sampled). It is an `UploadRing` issue, not a fork one.

**Share in real scenes.** Sampled with §6's `stack-sampler` on `gpu-scene-ui-dense-2k`, `text-paint-color` and `host-textures-64`, and on `nana-text-paint-benchmark` with ten thousand labels, `static` and `mutate-1pct`, counted inclusively: `nana_gpu::upload::record` (take a mapped chunk, copy, unmap, record the copies, `map_buffer_on_submit`) is at most 0.5% of non-blocked CPU in every scene, and `ui-dense-2k`'s steady frames upload nothing. Text staging (`write_buffer_with` plus `copy_writes`) is at most 0.5% in DX12 `static` and `mutate-1pct`. What the upload command buffer adds inside `queue_submit` cannot be separated in the samples; from the `copy` column it is at most about 40 µs a frame, about 1% of `text-paint-color`'s 3.6 ms frame. NVIDIA's Vulkan driver spins inside waits, which dilutes the Vulkan percentages, so the decision uses the DX12 numbers. The prominent `queue.write_buffer` in `host-textures-64` and `ui-dense-2k` (18% and 4–7%) is the bench's own GpuView previews writing their uniforms every frame, not framework uploads.

**Why not.** The ceiling is about 1% of CPU in frames that upload, and nothing in still frames. The price is a new class of bug: the CPU writing memory the GPU may be reading, with correctness resting entirely on the frame-slot fences and out of reach of wgpu-core's validation. The fork would have to change wgpu-core's map state, its rejection of mapped buffers at submit, initialization tracking, and the rule that `MAP_WRITE` cannot share a buffer with `STORAGE`/`VERTEX` (today only the native `MAPPABLE_PRIMARY_BUFFERS` feature lifts it). On a discrete GPU without ReBAR every draw would read instance data across PCIe, turning saved CPU into GPU time. If uploads ever become hot, start on NanaUI's side: make the text staging copy from the frame's `UploadRing` chunk (it is unmapped before the submit, so copies in the frame encoder may read it), removing one staging allocation per frame; and find the cause of the 512 KiB cell.

Commands (repository root; S is a temporary directory):

```sh
cargo build -j 12 --release -p nana-gpu --example upload-cost
WGPU_BACKEND=dx12 WGPU_ADAPTER_NAME=nvidia target/release/examples/upload-cost.exe   # also vulkan, intel
UPLOAD_COST_ONLY=ring,8,65536 target/release/examples/upload-cost.exe                # one cell, ten times as long
export CARGO_PROFILE_RELEASE_DEBUG=limited
cargo build -j 12 --release -p nana-ui --bin nana-text-paint-benchmark --features gpu
WGPU_BACKEND=dx12 target/release/examples/stack-sampler.exe --delay-ms 4000 --duration-ms 8000 --interval-us 2000 \
  --out $S/dx12-text-mutate-1pct.folded -- target/release/nana-text-paint-benchmark.exe \
  --labels 10000 --workload mutate-1pct --frames 2000
python perf/stack_attribution.py --scope "upload::record" $S/dx12-text-mutate-1pct.folded
```

The `gpu-scene-*` sampling commands are as in §6. `nana-text-paint-benchmark` now picks its backend from `WGPU_BACKEND`.

### 8. Measured: partial present (2026-11-11)

What a caret-blink or hover frame costs on DX12, and the design and staged plan for presenting with dirty rectangles and tracking damage, are in [Partial present and damage tracking](./partial-present.md). Its measurements predate the implementation; see its "As built" section for the current state.

### 9. Submission budget: an app cannot stall the desktop

The device has one queue, and the desktop compositor (DWM on Windows) waits behind the same GPU. A process that queues seconds of work freezes the whole desktop; an early unthrottled probe did exactly that. `GpuContext` therefore bounds unfinished submissions per **lane** (`FrameLane`):

| Lane | Entry points | Limit | Who waits |
| --- | --- | --- | --- |
| `Presentation` | `begin_frame` / `try_begin_frame` | the frame slot count (default 3) | only on its own lane's oldest submission |
| `Producer` | `begin_producer_frame` / `try_begin_producer_frame` | `GpuDeviceState::set_producer_submission_budget`, default **2** | only on the producer lane's oldest submission |

- **Producers** (video, models, offscreen work behind a `CustomRenderNode`, `FrameExchange` copies) use `begin_producer_frame`. It takes no frame slot, so however busy producers are, window frames still get theirs. With the budget used up, `begin_producer_frame` blocks until the lane's oldest submission finishes, and `try_begin_producer_frame` polls once without blocking and returns `None`. `FrameContext::submit` checks the budget again **before** taking the `submission_order` lock (so producers recording concurrently cannot overshoot it), and a wait never holds up another lane's submit. `FrameExchange::copy_from` uses the producer lane and returns `CopyOutcome::PoolFull` when the budget is used up.
- **Host frames** are paced by frame slots. When every slot is held by an unsubmitted recording, a frame runs without a slot (`gpu.frame_slots_exhausted`); such frames are still held to the same limit and wait on their lane's oldest submission before submitting instead of piling up.
- The count is conservative: a submission leaves only once a completion callback or a wait proved it finished, so the real queue depth never exceeds it. `GpuPolicyStats` reports `producer_submission_waits`, `producer_submissions_peak` and `presentation_submission_waits`; the `gpu.submission_budget_waits` metric counts waits.
- Submits and presents share one submission-order lock, so a `Present` that blocks stalls every submission. Diagnostics record the wait for the lock apart from the work inside it: `gpu.submit.{presentation,producer}.{lock_wait,queue}`, `gpu.present.{window,native}` and the `.lock_wait` of each (`native` is a `WindowsNativeSurface` on a composition visual).
- Acquiring from a `WindowsNativeSurface` never waits for the compositor: while it holds every frame the swapchain may queue, the acquire returns `NativeSurfaceError::NoFrameRoom` and the producer goes on without that frame; `gpu.present.native.skipped` counts them. After 1 second without room the acquire waits as usual, so frames acquired and then discarded cannot use up the signals and freeze the picture.
- Default 2: one executing and one ready behind it keeps a producer busy without letting it queue several frames of work ahead of the compositor. Producers with very light frames that need more overlap may raise it; producers with heavy frames should stay at 1–2.

**What the budget does not bound** (stated plainly):

- Raw `queue.submit` through `wgpu-interop`, and `GpuContext::flush_uploads`, are not counted. The escape hatch hands out the queue as is; its caller does its own throttling (at most 1–2 in flight; see the GPU load rule in `AGENTS.md`).
- Queue depth cannot bound a **single** draw or dispatch that runs for seconds. Windows resets the device through TDR after about 2 seconds; a submit whose wait outlives 5 seconds goes ahead and reports `gpu.submission_budget_overrun` rather than hanging its thread. Once the device is lost waits end at once, and the host replaces the `GpuContext` per `is_lost()`.
- A lost device is reported by `poll`, not a panic: the fork's `wgpu::Device::poll` returns `PollError::DeviceLost` when the backend reports the device lost (Vulkan's `VK_ERROR_DEVICE_LOST`; on DX12 a fence reading `u64::MAX` while `GetDeviceRemovedReason` reports the device removed). It also marks the device invalid, runs the device-lost callback once, and counts every submission as finished, so pending completion callbacks run; every later `poll` returns the error again (see `third_party/wgpu/README.md`). The framework's polls and waits (frame slot waits, the submission budget, `GpuContext::poll`, the scene host's and `FrameExchange`'s polls) go through the `GpuContext`, which marks itself lost on that error, even a context adopted with `from_wgpu` that installs no loss callback; the upload ring's own polls ignore it and leave it to the context's next poll. Tested with the fork's Vulkan test hook and D3D12's `RemoveDevice`; not verified against a real TDR.

Measured (2026-11-11, RTX 5060 Ti, DX12, Mailbox, `surface-resize-probe --frame-context --resizes 200`; the producer submits back to back with no wait of its own, bounded only by budget 2; 20 s cap per run, load stepped up one level at a time, desktop responsive throughout):

| Load | Window frame p50 / p95 / max | Producer peak in flight | Producer waits | Window lane waits |
| --- | --- | --- | --- | --- |
| no producer | 4.0 / 6.5 ms (one 522 ms outlier, unrelated to producers) | 0 | 0 | 0 |
| `--load 8` | 5.3 / 8.2 / 10.1 ms | 2 | 1043 of 1047 submits | 0 |
| `--load 16` | 6.3–6.4 / 9.2–9.6 / 15.9–33.7 ms | 2 | 618–626 of 620–628 submits | 0 |
| `--load 16`, raw wgpu producer (waits after each submit) | 8.9–9.3 / 50.6–55.2 / 108–109 ms | 1 | — | — |

```bash
cargo run -p nana-ui --example surface-resize-probe --features gpu,wgpu-interop --release -- --frame-context --load 4
```

`--load` is capped at 16 and `--resizes` at 200; never run two GPU probes at once.

### 10. Measured: CPU meshing of vector paths (2026-11-11)

The question: could vector paths be drawn directly on the GPU, without converting them on the CPU first? Today's route (`custom_paint.rs` in `nana-ui-scene`) flattens curves, lets `i_overlay` resolve the fill rule, stroke outline and clip intersection, then tessellates with `lyon` and adds an anti-aliasing fringe. The painter's `MeshPipeline::push_path` then transforms the vertices into scene space, and `PathBuffers::upload` uploads them. None of the §6 scenes draws a path, so this fills that gap. The measurement changed nothing on the product frame path. The change made for fix 1 afterwards, with its before and after numbers, is at the end of this section.

**Scenes.** Two new scenarios for `nana-gpu-scene-benchmark` (`--features gpu,rich-text`):

- `gpu-scene-paths-canvas`: one 1200×720 custom-paint canvas of 96 cells. Each cell has a closed cubic fill, a round-capped curve stroke (dashed in every fourth cell) and a miter-joined triangle outline. Every fifth cell adds an even-odd ring, every eighth a star with a shadow, and every third has its contents inside a circular path clip. That makes 332 paths, one mesh each, about 135k vertices.
- `gpu-scene-paths-mermaid`: one Markdown document with a mid-size flowchart (23 nodes, 29 edges, two subgraphs) and a sequence diagram (5 participants, 16 messages, a loop, notes). 156 meshes, about 120k vertices.

Each scene runs four cases, chosen with `--path-animation`:

- still (`none`);
- scroll (`scroll`): the list moves up 1.7 px a frame;
- compositor scale (`scale`): the list scales between 0.9× and 1.1×;
- re-record (`rerecord`): the canvas redraws at a new zoom every frame, so its `paint_key` changes; the Mermaid source changes one comment line every frame, a diagram edited live.

Each frame the bench reports in `path_counters` how many meshes the scene holds, and how many of them are not the same `Arc` as the frame before, that is, were meshed again.

**Method.** The machine is the one in §6 (RTX 5060 Ti, Core Ultra 7 265K), on DX12, with a release build and `CARGO_PROFILE_RELEASE_DEBUG=limited`. `--serialize` waits for each frame's GPU work after submitting it, so only one submission is ever in flight. Each case ran 3 times. Each run first went 5 s unsampled, for `framework_cpu_prepare_ms` (Runtime flush plus painter recording), then 6 s under §6's `stack-sampler` at 2 ms. CPU per frame is the main thread's CPU time in the sampling window divided by the frames in that window. `perf/stack_attribution.py --path-stages` charges each non-blocked sample to exactly one stage by its stack; inside the build it checks `i_overlay`, then `lyon`, then flattening, then the fringe. Tables give the median of the 3 runs, with min–max in brackets.

**Machine load.** An ML training job ran on this machine throughout. GPU utilisation logged at the start of each run was 27–98%, mostly above 90%. It used 12.8 GB of VRAM, and about 25 GB of the 47 GB system RAM was in use. Every quantity in the tables is in-process CPU time. Frame rates include the serialized wait for the GPU, which the training job distorts: they are context, not evidence. No GPU timings were taken.

| Scene | Case | Meshes rebuilt per frame | prepare p50 ms | CPU per frame µs | Build µs | Transform + upload µs | Upload per frame |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| canvas | still | 0 / 332 | <0.01 | 182 [160–218] | 0 | 0 | 0 |
| canvas | scroll | 0 / 332 | 3.8 [3.7–4.0] | 6745 [6441–7093] | 0 | 6059 [5715–6394] (90%) | 9.2 MB |
| canvas | compositor scale | 0 / 332 | 4.5 [4.5–4.9] | 7789 [7403–8937] | 0 | 7170 [6511–7981] (89%) | 9.1 MB |
| canvas | re-record | 332 / 332 | 33.2 [31.1–34.4] | 34976 [33555–36438] | 25769 [23759–25793] (71%) | 8454 [7561–8903] (24%) | 9.3 MB |
| mermaid | still | 0 / 156 | <0.01 | 246 [244–263] | 0 | 0 | 0 |
| mermaid | scroll | 0 / 156 | 4.1 [4.0–4.3] | 6100 [6011–6547] | 0 | 4880 [4775–5136] (79%) | 8.1 MB |
| mermaid | compositor scale | 0 / 156 | 3.9 [3.9–4.3] | 7074 [6894–7168] | 0 | 6312 [5943–6357] (88%) | 8.0 MB |
| mermaid | re-record | 156 / 156 | 24.2 [23.9–24.8] | 23392 [22986–26825] | 17419 [16940–19630] (74%) | 2908 [2719–2950] (12%) | 0 |

"Build" is the sum of four stages: flattening, `i_overlay`, `lyon` and the fringe. "Transform + upload" is the sum of three: `push_path`, `PathBuffers::upload` (block-wise compare and write), and the copy into the upload ring at submit. Percentages are shares of CPU per frame. When Mermaid re-records, its geometry stays the same, so the new vertices are byte-identical to the previous frame's and the compare uploads nothing.

The build stages when re-recording (µs per frame; share of CPU per frame in brackets):

| Scene | Flatten | `i_overlay` | `lyon` tessellation | AA fringe / shadow band | Other | Diagram parse + layout | Record |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| canvas | 318 (0.9%) | 16321 (45%) | 5892 (17%) | 2843 (8%) | 327 (0.9%) | — | 59 |
| mermaid | 136 (0.6%) | 8713 (37%) | 4435 (19%) | 3832 (16%) | 348 (1.5%) | 578 (2.3%) | 77 |

The transform and upload stages when scrolling:

| Scene | `push_path` µs | Compare + write µs | Copy into upload ring µs |
| --- | ---: | ---: | ---: |
| canvas | 1769 | 1866 | 2484 |
| mermaid | 1439 | 1717 | 1778 |

- **Still: the second frame reuses everything.** No mesh is rebuilt, and the painter doesn't touch paths at all: prepare takes under 0.01 ms and nothing is uploaded. Recordings are cached by (`paint_key`, layout size, theme epoch) and the scene caches meshes per recording; both caches hit.
- **Scroll and compositor scale: nothing is meshed again, but every vertex moves every frame.** No mesh is rebuilt, under compositor scale either. Even so, 79–90% of these frames' CPU (4.9–7.2 ms) goes into moving vertices. Each frame, `push_path` transforms every vertex into scene space on the CPU. `PathBuffers::upload` then compares and rewrites the whole vertex array, about 8–9 MB, and submit copies it again into the upload ring. The indices don't change and aren't re-uploaded. This cost has nothing to do with meshing, and fixing it doesn't need GPU coverage: keep the vertices on the GPU in node-local space and pass the origin and affine per draw, as retained text entries already do.
- **Re-record: the build dominates.** It costs 17–26 ms a frame: about 78 µs per path on the canvas and 112 µs per Mermaid mesh. `i_overlay` is the largest stage (37–45%), then `lyon` (17–19%) and the fringe (8–16%). Flattening is under 1%. Mermaid's parse and layout are only 2%.
- **Meshes are heavy.** The average canvas mesh has 406 vertices and the average Mermaid mesh 767. The causes are the 0.05 logical-px flattening tolerance, round joins and the fringe. The vertex count directly sets how much the scroll case moves.

**Verdict: no-go on replacing flatten + `i_overlay` + `lyon` with GPU-side analytic coverage.** Either a per-pixel coverage shader or Vello-style compute would have had to clear one of these thresholds:

1. **Steady-state re-meshing over 0.5 ms a frame** (3% of a 60 Hz budget) in still, scroll or compositor-scale frames. Measured: 0. Not met.
2. **A supported workload that re-records paths every frame and still spends over 4 ms a frame building** (a quarter of a 60 Hz budget) after the cheaper CPU fixes 2 and 3 below. The raw build, 17–26 ms, clears the cost bar. But it only happens when content re-records continuously: a canvas that puts zoom or animation into its `paint_key`, or a diagram re-parsed on every keystroke (usually throttled well below 60 Hz). None of the framework's own paths re-records every frame; Markdown diagrams re-record only when their source changes.
3. **A first-frame build over 50 ms** for an ordinary document. Measured: a one-off 17–26 ms. Not met.

GPU coverage is not free either. Curves still have to be uploaded, and strokes, dashes and path clips still have to be handled. Vello-style compute needs compute shaders, which wgpu's GLES backend only has from GLES 3.1. It also moves the work onto a GPU that, on machines like this one, other jobs already keep busy.

Cheaper fixes with a surer payoff, in order:

1. Keep path vertices resident on the GPU in node-local space and pass the transform per draw. This saves 79–90% of scroll and compositor-scale frame CPU without touching meshing. (Done; see below.)
2. Let paths that `lyon` can handle directly skip `i_overlay`: simple fills with no clip, and strokes through `lyon`'s `StrokeTessellator`. `i_overlay` is 37–45% of the build.
3. Revisit the flattening tolerance and round-join density (406 and 767 vertices per mesh).

Revisit GPU coverage if, after fixes 2 and 3, a product still needs to re-record more than about 50 paths a frame (about 4 ms at 78–112 µs per path).

**After: path vertices resident on the GPU (fix 1, done).** The first frame that draws a mesh writes its vertices and indices into one shared arena of the painter (one per render target), node-local, and nothing changes them after that. Each draw sends only a 48-byte instance: affine, origin, opacity, and the clip, gradient and mask indices. Neighbouring meshes of one node still draw as one when they share an instance and sit next to each other in the arena. The AA fringe is not rebuilt on the CPU. In the vertex shader, `path_screen_extrude` in `path.wgsl` maps each vertex's node-space miter to the screen through the draw's affine, with the same algorithm the CPU's `screen_extrude` ran. So the fringe stays one physical pixel under any scale, with no re-fringe threshold and no screen-space derivatives. The arena remembers meshes through `Weak`. A mesh goes the frame after the scene lets it go, or after 120 frames that did not draw it. Over 64 MiB resident, only what the last frame drew stays. The arena compacts once it holds more dead space than live, and shrinks once it is a quarter used. `resource_counters()` gains `path_meshes` and `path_mesh_bytes`.

Same commands and machine, medians of 3 runs each before and after (brackets: min–max). The training job was still running: GPU utilisation was 19–100% at the start of each run, with 13.3–13.7 GB of video memory in use.

| Scene | Case | prepare p50 ms before → after | CPU µs/frame before → after | Vertex transform + upload µs before → after | Upload/frame before → after | Draws before → after |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| canvas | scroll | 3.86 → 0.14 | 7124 [6738–7789] → 427 [317–438] | 6267 → 32 | 7.1 MB → < 1 KB | 2 → 16 |
| canvas | compositor scale | 4.51 → 0.14 | 8066 [7807–8571] → 321 [238–603] | 7336 → 26 | 7.6 MB → < 1 KB | 3 → 22 |
| canvas | re-record | 33.6 → 28.6 | 34637 [32343–37586] → 30427 [28900–31635] | 9572 → 5246 | 9.0 MB → 7.4 MB | 3 → 3 |
| mermaid | scroll | 4.59 → 0.52 | 6769 [6300–7533] → 858 [825–990] | 5310 → 22 | 6.7 MB → 8 KB | 30 → 32 |
| mermaid | compositor scale | 4.04 → 0.15 | 7253 [6912–7738] → 481 [405–510] | 6412 → 23 | 6.7 MB → 8 KB | 28 → 30 |
| mermaid | re-record | 24.9 → 22.2 | 24979 [23774–26595] → 24236 [23619–25561] | 3034 → 3472 | 0 → 6.6 MB | 28 → 30 |

- **Scroll and compositor scale: path CPU drops from 5–7 ms to 22–32 µs.** Each frame uploads only instances (a few dozen for the canvas; mermaid's 8 KB is mostly text), and the whole frame's CPU drops to 0.3–0.9 ms. What remains of mermaid's scroll prepare is text and Runtime work, not paths.
- **Re-record does not get worse.** The canvas no longer transforms on the CPU, so moving vertices drops from 9.6 ms to 5.2 ms. Mermaid re-records with unchanged geometry. Before, the byte comparison found nothing to upload; now every new `Arc` is written into the arena again (6.6 MB), which adds about 0.4 ms to moving vertices. The transform it saves offsets that, and neither the frame's CPU nor prepare got worse. The 6.6 MB has since been removed; see "After (2)" below.
- **Still frames are unchanged.** The painter already skipped paths. Interleaving 3 runs of each build, the median CPU per frame was 201 → 194 µs for the canvas and 171 → 203 µs for mermaid, both within the 130–330 µs swing of driver submission.
- **The picture is unchanged.** `retained_paths_paint_what_cpu_transformed_vertices_did_under_any_scale` compares resident paths pixel by pixel with the same meshes transformed on the CPU as before: an ellipse, a triangle, a 1px stroke and a rotated gradient square. It runs under node scales 0.5, 1, 1.5 and 2, and under rotate(25deg) scale(1.4, 0.7). No channel differs by more than 2/255.
- **Fix 2 (simple paths skipping `i_overlay`) was not done.** The fringe builder relies on the clean outlines `i_overlay` returns: outer contours and holes wound a fixed way, nothing crossing. Skipping it would first need a test that each contour is simple and correctly wound. Strokes through `StrokeTessellator` give no outline to build a fringe from either. That is not a small change. The re-record build is still 17–23 ms, and `i_overlay` is still its largest stage.

**After (2): a re-recorded mesh takes over its predecessor's range (2026-11-12).** Mermaid's extra 6.6 MB above was unchanged geometry written again because it arrived in a new `Arc`. Arena ranges are now shared by content. The first time the painter sees a mesh it computes a probe: vertex and index counts, bounds, explicit solid, and a hash of 8 evenly spaced vertices and 8 indices, so the probe costs the same for any mesh. A range with the same probe is then compared bit by bit, all vertices and indices, and shared only when they match exactly. When the scene lets a mesh go, its range stays one more frame, and the range holds a strong reference to the mesh so there is something to compare with. If the next frame re-records the same content, the new mesh takes the range over and nothing is uploaded. A range nobody takes over goes the frame after, and the mesh's CPU memory is freed then. Meshes with the same content that exist at the same time share one range too. The 64 MiB bound counts range bytes, a shared range once, and a range waiting to be taken over counts as drawn by the last frame. After compaction only the ranges this frame draws are rewritten. `path_meshes` is still the number of meshes the scene holds.

Same commands and machine. The before build is a02c0eba6, medians of 3 runs each (brackets: min–max). "Moving vertices" is the sum of four `perf/stack_attribution.py --path-stages` stages: content match, `push_path`, path upload, and the copy into the upload ring. "Content match" is the new stage (`painter: content match (probe + compare)`). Still, scroll and compositor scale bring no new meshes and never reach the new code, so only whole-frame numbers are listed for them. The training job was still running: GPU utilisation was 20–99% at the start of each run, video memory in use 13.25–13.33 GB, and about 27 GB of the 47 GB of system memory in use.

| Scene | Case | prepare p50 ms before → after | CPU µs/frame before → after | Moving vertices µs before → after | of which content match µs | Upload/frame before → after |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| canvas | still | 0.006 → 0.007 | 231 [137–258] → 191 [176–234] | — | — | 0 → 0 |
| canvas | scroll | 0.13 → 0.15 | 502 [300–507] → 467 [379–528] | — | — | 48 B → 48 B |
| canvas | compositor scale | 0.14 → 0.16 | 421 [350–496] → 336 [336–455] | — | — | 320 B → 320 B |
| canvas | re-record | 31.5 → 30.3 | 30513 [27671–32428] → 32069 [31986–33004] | 5265 → 5071 | 159 | 7.4 MB → 7.4 MB |
| mermaid | still | 0.012 → 0.012 | 193 [165–242] → 172 [130–306] | — | — | 0 → 0 |
| mermaid | scroll | 0.53 → 0.52 | 840 [819–888] → 760 [710–890] | — | — | 3.3 KB → 7.6 KB |
| mermaid | compositor scale | 0.15 → 0.15 | 384 [378–500] → 477 [446–573] | — | — | 7.6 KB → 7.6 KB |
| mermaid | re-record | 21.9 → 21.9 | 25881 [22128–26410] → 21846 [21036–21909] | 3870 → 1175 | 889 | 6.6 MB → 272 B |

- **Mermaid's re-record upload is back near 0.** It drops from 6.6 MB to 272 B, only instances and gradients. Moving vertices drops from 3.9 ms to 1.2 ms, and the frame's CPU from 25.9 ms to 21.8 ms. The remaining 0.9 ms is the bitwise comparison. The old and new copies are about 6.7 MB each and no longer in the CPU caches, so reading them is bound by memory bandwidth. The comparison checks bit patterns a chunk at a time without branches; the derived float `==` took over 1 ms.
- **Why not hash every mesh in full.** A full 64-bit content hash of every new mesh was tried first. It cost mermaid 0.73 ms, but it also cost the canvas re-record 0.92 ms for nothing, because the canvas's geometry really changes every frame. With a probe and a comparison only on a match, the canvas pays only for the probe (0.06–0.16 ms), and a hash collision can never draw the wrong mesh.
- **The canvas re-record does not get worse.** No range is taken over, and the only new cost is the probe. Old meshes are freed one frame later, which moves that free from the scene's `emit built ops` (about 0.4 ms) to the painter's `begin_frame` (about 0.5 ms); the total is the same. Running the two builds back to back for 3 more runs each gave median CPU per frame of 30480 [30076–31857] → 31504 [29276–31876] µs, and the ranges overlap. The arena holds one more generation of old ranges and compacts more often, but uploads no more.
- **The other cases are unchanged.** Re-run back to back, mermaid compositor scale was 506 [331–511] → 490 [407–584] µs. Every other difference in the table is within its ranges.
- **Test.** `a_rerecorded_path_with_unchanged_geometry_uploads_no_vertex` re-records one node 3 times, each time new `Arc`s with the same geometry, and each frame uploads under 1 KB. After the scene lets go, the ranges stay one frame and go the frame after, and the old meshes are freed with them.
- **Not done at the time: reusing meshes per path op in the scene.** Done later; see "After (3)" below.

**After (3): unchanged path ops keep their meshes across a re-record (2026-11-12).** Building was most of a re-record (17–23 ms), yet each mermaid frame only edits a comment line and leaves the geometry exactly as it was. The scene now reuses meshes per path op (`custom_paint.rs` in `nana-ui-scene`, `MeshReuse`). Before building, every mesh-producing op (a fill, a stroke, a shadow, or a rounded rectangle that has to go through paths) assembles a key from the raw bit patterns of everything its geometry depends on. That covers the op's kind and parameters: path verbs and points, fill rule, stroke width, join, cap, miter limit and dashes, and shadow offset, blur, spread and inset. It also covers the painter's local transform, the key of the clip the op is cut by, and whether a gradient is evaluated over it, which places `paint_pos`. Curves are flattened at a fixed node-local tolerance, meshes stay in node-local space, and the fringe is extruded on the GPU, so no scale bucket is part of the key. Each level of the clip stack is cached under the same kind of key: its shapes, triangles, exact GPU clip, and the mesh a clipped layer erases with. The key table a node's last recording built is kept with that recording. A new recording starts from it: an op with the same key keeps the old `Arc`, and only ops whose key changed are flattened and run through `i_overlay` and `lyon`. Keys are compared whole; the hash only picks a bucket, so a collision cannot draw the wrong mesh. A re-recorded diagram in a Markdown document looks in the key tables of all the document's diagrams from last time.

Colour is not in the key. A hit with another colour (a theme change, a recoloured shape) copies the old mesh and replaces every vertex's colour; a shadow band keeps its scaled alpha in proportion. Gradient and explicit colour are updated with it, and no geometry is rebuilt. With exactly the same colour it is the same `Arc`, so the painter neither compares nor uploads it. A key table holds only the meshes its recording uses and is replaced whole once the next recording is built. It holds no meshes of its own, and the 64 MiB arena bound and `resource_counters()` are unchanged.

Same commands and machine. The before build is fc5ee92dc, medians of 3 runs each (brackets: min–max). "Build" is the sum of the flatten, `i_overlay`, `lyon` and fringe stages of `--path-stages`. "Key and lookup" is the new stage (`build: mesh reuse (key, lookup, recolour)`). The training job was still running: GPU utilisation was 18–98% at the start of each run, video memory in use 13.17–13.30 GB, and about 23 GB of the 47 GB of system memory in use.

| Scene | Case | Meshes rebuilt/frame before → after | prepare p50 ms before → after | CPU µs/frame before → after | Build µs before → after | Key and lookup µs | Painter content match µs before → after |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| canvas | still | 0 → 0 | 0.007 → 0.007 | 271 [67–386] → 178 [124–285] | — | — | — |
| canvas | scroll | 0 → 0 | 0.15 → 0.16 | 370 [304–422] → 388 [347–441] | — | — | — |
| canvas | compositor scale | 0 → 0 | 0.16 → 0.17 | 402 [386–540] → 464 [341–468] | — | — | — |
| canvas | re-record | 332 → 332 | 30.0 → 29.8 | 30964 [30372–31210] → 29981 [29581–30661] | 23854 → 22768 | 145 | 68 → 56 |
| mermaid | still | 0 → 0 | 0.012 → 0.012 | 283 [185–324] → 196 [173–393] | — | — | — |
| mermaid | scroll | 0 → 0 | 0.56 → 0.56 | 830 [793–905] → 957 [780–1012] | — | — | — |
| mermaid | compositor scale | 0 → 0 | 0.17 → 0.17 | 432 [416–536] → 472 [468–546] | — | — | — |
| mermaid | re-record | 156 → 0 | 21.8 → 1.98 | 22199 [21418–22632] → 2603 [2576–2656] | 17383 → 0 | 10 | 819 → 0 |

- **Mermaid's re-record drops from 22.2 ms to 2.6 ms.** None of the 156 meshes is rebuilt, so the build drops from 17.4 ms to 0. The painter's bitwise compare (0.8 ms) is gone too, because it gets the same `Arc`. Upload per frame stays at 272 B. The remaining 2.6 ms is the Runtime flush (about 1.3 ms), diagram parsing and layout (0.6 ms), and submission and the driver.
- **The canvas re-record does not get worse.** Its geometry really changes every frame, so all 332 meshes are rebuilt. The only new cost is building the key and looking it up: 0.15 ms, about 0.5% of the frame's CPU, within the run-to-run spread.
- **Still, scroll and compositor scale never reach the new code.** They do not re-record, and the scene reuses the recording as before. Re-run back to back for 3 runs, canvas compositor scale was 401 [374–554] → 323 [254–434] µs. Mermaid scroll came out about 120–150 µs higher in all three sets: 857 [714–893] → 998 [951–1020] back to back, and 858 [685–1032] → 1013 [921–1073] over 4 alternating runs. Its prepare p50 is unchanged. Compared function by function, all of the difference is in the Runtime's hit testing. Every scroll frame lays the Markdown text out again through `rebuild_hit_test` → `markdown_layout` → `grapheme_advances` (about 0.43 ms), and those functions are about 20% slower as a group. This change does not touch the Runtime, and the scene's path code does not run while scrolling. It looks like a code-layout difference after relinking, not a cost of this change. Laying out Markdown again on every scroll frame is worth removing on its own.
- **Tests.** `rerecording_unchanged_ops_builds_no_mesh_and_a_changed_op_only_its_own`: re-recording the same ops builds 0 meshes, and every mesh is the old `Arc`. Moving only one stroke rebuilds only that stroke, and changing only a clip rebuilds only the op under it. `a_new_colour_recolours_the_built_geometry_instead_of_rebuilding_it`: a colour change builds 0 meshes, the recoloured meshes equal ones built from scratch in the new colour field by field, and the shadow, whose colour did not change, is still the same `Arc`.
- **The scene's per-node entry did not grow.** The key table sits behind the same `Arc` as the built ops, so `BuiltPaint` went from 48 bytes to 24. A first version added the `Arc` as one more field (56 bytes), and `session_churn` found 8 more bytes held per node that came and went. The table above is from that version. Re-run once each after the change to one pointer: mermaid re-record 2811 µs with 0 of 156 rebuilt, canvas re-record 31949 µs, mermaid scroll 986 µs, canvas compositor scale 585 µs, all within the spread above.

Commands (repo root; S is a scratch directory; only one GPU process at a time):

```sh
export CARGO_PROFILE_RELEASE_DEBUG=limited
cargo build -j 4 --release -p nana-ui --bin nana-gpu-scene-benchmark --features gpu,rich-text
cargo build -j 4 --release -p nana-ui --example stack-sampler --features hosted,bundled-fonts
# Per scene (canvas | mermaid) and case (none | scroll | scale | rerecord), 3 runs each
WGPU_BACKEND=dx12 target/release/nana-gpu-scene-benchmark.exe --scenario perf/scenarios/gpu-scene-paths-canvas.json \
  --path-animation scroll --serialize --sample-seconds 5 --output $S/plain-canvas-scroll.json
WGPU_BACKEND=dx12 target/release/examples/stack-sampler.exe --delay-ms 3000 --duration-ms 6000 --interval-us 2000 \
  --out $S/canvas-scroll.folded -- target/release/nana-gpu-scene-benchmark.exe \
  --scenario perf/scenarios/gpu-scene-paths-canvas.json --path-animation scroll --serialize --sample-seconds 9 \
  --output $S/sampled-canvas-scroll.json
# CPU µs per frame = stack-sampler's thread_cpu_ms × 1000 ÷ (bench frame rate × wall_ms ÷ 1000)
python perf/stack_attribution.py --path-stages --cpu-us-per-frame 6745 $S/canvas-scroll.folded
```

### 11. Measured: one native command list per pass (2026-11-11)

Question: §6 found that wgpu-core opens a new native command list for every pass. In the synthetic 65-pass scene that cost 290 µs (DX12) or 528 µs (Vulkan) per frame. Should the fork change so that passes share a list? This is a measurement only. Neither the fork nor the product frame path changed.

**Why.** `encode_render_pass` (`wgpu-core/src/command/render.rs`) closes the current list (`close_if_open`), then opens a fresh one (`open_pass`) and records the pass into it. Only after recording does it know which state transitions the pass needs, because `state.pass.scope` is merged as each command is validated. So it opens a second "(wgpu internal) Pre Pass" list for the barriers, discard fixups, query resets and indirect-draw validation, and puts it in front of the pass with `close_and_swap`. Commands cannot be inserted into the middle of a recorded native list, and a hal `CommandEncoder` has only one list recording at a time. Each pass therefore takes two lists: N passes take about 2N+1, and `queue.submit` adds one more in front for the initial transitions. The lists are already reused. DX12 takes them from `free_lists` and calls `Reset` instead of creating new ones. Vulkan allocates from its pool in `ALLOCATION_GRANULARITY` batches. Allocators and pools cycle with their encoders through `CommandAllocator`. A steady-state frame creates no lists; what it pays is the Reset/Begin, Close and submission that every list needs. More aggressive pooling has nothing left to save. Only fewer lists can save anything.

**How many lists a real frame opens.** We used a temporary, uncommitted counter patch: `Queue::submit` counted the command buffers in each hal submission and printed every 500 submissions. We ran `nana-gpu-scene-benchmark --serialize` with it. The new `gpu-scene-ui-effects` scenario is a dense list with two frosted panels (`backdrop-filter: blur(12px)` under a translucent fill) and four fading cards (opacity 0.85 over a background and children). These use the new bench nodes `frost-panel` and `opacity-group`. DX12 and Vulkan gave identical counts, the same on every submission:

| Scene | Lists per frame |
| --- | ---: |
| `gpu-scene-ui`, `gpu-scene-ui-dense-2k` (ordinary UI) | 8 |
| 1 frosted panel / 2 | 18 / 28 |
| 1 fading card / 4 | 14 / 26 |
| `gpu-scene-ui-effects` (2 frosted panels + 4 cards) | 46 |
| 4 frosted panels + 8 cards | 82 |
| `gpu-scene-host-textures-64` (§6's synthetic scene) | 134 |

Each frosted panel adds about 10 lists, from about 5 passes: copy, blur, composite and the dest pass reopening. The first fading card adds 6 and each further one adds 4 (its group-layer pass plus the dest pass reopening).

**CPU per list.** The new `third_party/wgpu-fork-tests/examples/pass-cost.rs` uses only `wgpu` and has two modes:

- `chain` records K passes. Each draws one triangle into its own 256×256 layer while sampling the previous layer, so every pass moves two textures between attachment and sampled states, like a group layer or a blur step.
- `single` puts the same K draws into one pass.

Each frame is timed from `create_command_encoder` to `Queue::submit`. The thread then waits for the GPU, so one submission is in flight. Each run lasts 3 s. The table shows the median of 3 runs' p50, in µs per frame:

| Backend | Mode | K=1 | K=8 | K=32 | K=64 | Per extra pass |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| DX12 | chain | 34.0 | 103.1 | 276.1 | 548.0 | **7.3 µs** |
| DX12 | single | 28.6 | 30.7 | 39.5 | 85.7 | |
| Vulkan | chain | 18.3 | 98.6 | 226.0 | 441.0 | **6.1 µs** |
| Vulkan | single | 19.0 | 28.1 | 51.1 | 59.0 | |

"Per extra pass" is (chain − single at K=64) ÷ 63 and covers everything a pass costs. We sampled the K=64 chain with §6's `stack-sampler` (6 s, every 2 ms). The new `perf/stack_attribution.py --list-stages` charges each non-blocked sample to one stage. The native-list stages (open, close, recycle, submit) take 58% on DX12 and 60% on Vulkan:

| Backend | Open (`begin_encoding`) | Close (`end_encoding`) | Recycle (`reset_all`) | Submit | Barriers | Other pass recording | Other |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| DX12 | 29.8% | 13.6% | 1.2% | 13.1% | 7.2% | 26.7% | 8.5% |
| Vulkan | 35.2% | 11.0% | 7.7% | 5.8% | 4.3% | 27.2% | 8.7% |

On DX12, 81% of the open samples are in the driver's `ID3D12GraphicsCommandList::Reset` and 18% set the list's debug name (`SetName`). On Vulkan nearly all of them are in the driver's `vkBeginCommandBuffer`. Scaled to the unsampled per-pass cost, one list costs about **2.1 µs (DX12) / 1.8 µs (Vulkan)**. That figure includes the fixed part of the submit, so it is an upper bound.

We also sampled `gpu-scene-ui-effects` directly, 3 runs per backend, median [min–max]:

- DX12: 515 [344–683] µs CPU per frame, of which 206 [143–274] µs (40%) is list work.
- Vulkan: 416 [386–510] µs per frame, of which 109 [50–128] µs (25%) is list work.

Each sample suspends the thread and slows it, so these numbers run higher than the scaled ones above, and they vary more.

**Machine load.** The ML training job ran throughout. At the start of each run GPU utilization was 39–99%, VRAM use 13.3 GB, and about 26 GB of the 47 GB system RAM was in use. CPU: Core Ultra 7 265K; GPU: RTX 5060 Ti. Every number in the tables is in-process CPU time.

**The feasible change and what it would save.** Only one change keeps wgpu's resource-state validation and correctness intact. wgpu-core would give each command encoder two hal encoders and alternate between them. The next pass's barriers would go at the end of the previous list, which is still open, instead of into a list of their own. Submission order stays the same, and each pass takes one list instead of two. One list per encoder would need a scan over the pass's commands before recording, to recompute its usage scope. That means a second state tracker alongside validation, and getting it wrong means read/write hazards on the GPU, so it is not on the table. At about 2 µs per list:

| Frame | Lists | All list work | Two alternating encoders save | Ideal (one list) saves |
| --- | ---: | ---: | ---: | ---: |
| Ordinary UI | 8 | ~16 µs | ~8 µs | ~14 µs |
| 2 frosted panels + 4 cards | 46 | ~90 µs | ~45 µs | ~88 µs |
| 4 frosted panels + 8 cards | 82 | ~165 µs | ~80 µs | ~160 µs |

**Verdict: no-go.** Real NanaUI frames open 8 lists (ordinary UI) to about 46 (frosted panels and fading animations). The feasible change saves under 0.1 ms per frame: about 8 µs on an ordinary frame and about 45 µs on an effects-heavy one. Even the ideal single list per encoder would save only about 0.09 ms, and it needs a second state tracker alongside validation. §6's 290 / 528 µs came from the bench's own 64 producer passes (134 lists). That cost grows with what the application itself renders, not with NanaUI's UI. Real producers go through `GpuContext::begin_producer_frame` and record in their own encoders. Revisit this if either of these happens:

- A supported workload steadily opens more than about 100 lists per frame, for example about 25 frosted panels or dozens of offscreen GPU-node passes.
- hal gains a cheaper way to put barriers in front of an already recorded pass, for example Vulkan secondary command buffers or split DX12 enhanced barriers, and it measures cheaper.

Commands (repository root; S is a scratch directory; one GPU process at a time):

```sh
export CARGO_PROFILE_RELEASE_DEBUG=limited
cargo build -j 4 --release -p nana-ui --bin nana-gpu-scene-benchmark --features gpu
cargo build -j 4 --release -p nana-ui --example stack-sampler --features hosted,bundled-fonts
cargo build -j 4 --release -p nana-wgpu-fork-tests --example pass-cost
# 3 runs per backend (dx12 | vulkan), mode (chain | single) and K (1 | 8 | 32 | 64)
target/release/examples/pass-cost.exe --backend dx12 --mode chain --passes 64 --seconds 3
target/release/examples/stack-sampler.exe --delay-ms 1500 --duration-ms 6000 --interval-us 2000 \
  --out $S/pc-dx12-64.folded -- target/release/examples/pass-cost.exe --backend dx12 --mode chain --passes 64 --seconds 9
python perf/stack_attribution.py --list-stages $S/pc-dx12-64.folded
# The real frame: 3 runs per backend
WGPU_BACKEND=dx12 target/release/examples/stack-sampler.exe --delay-ms 3500 --duration-ms 6000 --interval-us 2000 \
  --out $S/fx-dx12.folded -- target/release/nana-gpu-scene-benchmark.exe \
  --scenario perf/scenarios/gpu-scene-ui-effects.json --serialize --sample-seconds 10 --output $S/fx-dx12.bench.json
python perf/stack_attribution.py --list-stages --cpu-us-per-frame 515 $S/fx-dx12.folded
```

### 12. Measured: frames that only change text color (2026-11-11)

Question: in §6, `text-paint-color` (1,000 labels change foreground color every frame) spent 57% of CPU on text, mostly in the Runtime flush. A color change should need no shaping, line breaking or layout. Does that CPU come from an invalidation path that does more than it needs to? **Verdict: no; no product code changes.** A recolor frame does no text-specific work. What is left is the generic cost every node pays to be repainted. Only the measurement (new bench fields) and these docs were committed.

**Invalidation path.** Every label in the scene is recolored with `set_component(Text::new(..).color(role))`. `project_common` emits only a `SetStyle`. `UiWorld::restyle` classifies `foreground` as an inherited paint change and marks the node and its subtree `STYLE | RENDER`: no `TEXT`, and no layout seed. In `LayoutStyleChange`, `color` is already `PAINT`, and text does not bypass that classification. The text-side classification (`TextDirty::PAINT`, see the text engine doc) leaves the shape revision alone as well. Every bench work counter is 0 every frame: shaping, layouts created, painter-side layout, rasterization, atlas upload, and instance rebuild and upload. All 1,000 entries are reused as they are (`text_prepare_nodes_skipped` = 1000). The Layout stage in `frame_stages` is skipped. Each flush updates exactly 1,000 scene nodes, not one more.

**Where the time goes.** Same machine as §6, DX12, release with `CARGO_PROFILE_RELEASE_DEBUG=limited`, `--serialize`, 5 s per round. The ML training job ran throughout (GPU 47% busy, 13.3 GB of VRAM), with one other build session in parallel. The bench now times the application's edits (`app_mutation_ms`: the 1,000 `set_component` calls and their commits) apart from `RuntimeDocument::flush` (`runtime_flush_ms`), and reports `maximum_scene_updated_nodes`. Each cell below is the median of 3 rounds' p50 [min–max], in ms.

| Scenario | App edits | Runtime flush | Painter (`batch`) | FPS | Scene nodes updated per frame |
| --- | ---: | ---: | ---: | ---: | ---: |
| `text-paint-color` (recolor) | 0.83 [0.82–0.96] | 1.59 [1.52–1.63] | 0.26 [0.25–0.26] | 232 | 1000 |
| `text-constraint-resize` (re-wrap) | 2.05 [2.03–2.11] | 15.60 [14.72–16.03] | 0.91 [0.85–0.99] | 47 | 1002 |
| `text-retained` (static) | 0.0001 | 0.055 [0.052–0.055] | 0.45 [0.45–0.45] | 636 | 1 |

A recolor costs about 2.4 µs per label (0.83 µs of edits, 1.59 µs of flush), about a seventh of a re-wrap (about 17.6 µs per label). One round under §6's `stack-sampler` (6 s, every 2 ms; about 3.2 ms of CPU per frame while sampled), inclusive shares:

| Stage | Share | What it is |
| --- | ---: | --- |
| `update_component_staged<Text>` | 27% | Clone and compare the component, `project`, commit one by one (of which `UiWorld::restyle` 9.8%: interning the style, resolving the layout again, the layout-pair memo) |
| Scene `apply_delta_with_moves` | 29% | Of which `rebuild_node_primitives` 17% (rebuilding the node's primitives, inserting them into paint order), and `VisibilityIndex::update` 2% |
| `extract_nodes_reusing` | 11% | A fresh `ExtractedNode` per node |
| `resolve_styles` | 6% | Resolving the computed style (of which `invalidate_text_for_style` 0.8%, which decides not to invalidate the text) |
| Painter `paint` | 9.5% | Every glyph entry is reused; only the run row's color changes |
| Shaping, layout, `TextLayout` | ≤0.1% | |

§6's "text 57%" counted, inclusively, everything a text node set off as text. Split apart, the text engine itself is close to 0.

**What could still go.** The largest piece is the scene rebuilding the primitives of every recolored node (17%, about 0.55 ms a frame, about 0.55 µs per label). A path in `UiScene` that patches a primitive's color in place when only paint color changed would save at most that, and only if it can prove geometry, clip, order and visibility unchanged. That is not specific to text: every paint-only change takes this path. Interfaces that recolor a thousand nodes every frame are rare, so this is not done now. If a real application shows that load, weigh it against this ceiling.

Commands (from the repository root, S a scratch directory):

```sh
export CARGO_PROFILE_RELEASE_DEBUG=limited
cargo build -j 4 --release -p nana-ui --bin nana-gpu-scene-benchmark --features gpu
cargo build -j 4 --release -p nana-ui --example stack-sampler --features hosted,bundled-fonts
# 3 rounds for each scenario (text-paint-color | text-constraint-resize | text-retained)
WGPU_BACKEND=dx12 target/release/nana-gpu-scene-benchmark.exe --scenario perf/scenarios/gpu-scene-text-paint-color.json \
  --serialize --sample-seconds 5 --output $S/text-paint-color-1.json
# read the p50 of sampling.app_mutation_ms, sampling.runtime_flush_ms and stages.batch_ms
WGPU_BACKEND=dx12 target/release/examples/stack-sampler.exe --delay-ms 3000 --duration-ms 6000 --interval-us 2000 \
  --out $S/color.folded -- target/release/nana-gpu-scene-benchmark.exe \
  --scenario perf/scenarios/gpu-scene-text-paint-color.json --serialize --sample-seconds 9 --output $S/color-sampled.json
python perf/stack_attribution.py $S/color.folded
```

### 13. Measured: real workload and device loss (2026-11-23, Issue #275)

`hosted-gpu-demo --probe-device-loss --measure-present-seconds 5` runs the canonical presenter plus `FrameExchange` producer workload: after the third present it calls `device.destroy()` on this process's device, the host rebuilds on a new `GpuContext` and keeps presenting, and 5 s of present intervals are sampled. GPU timestamps come from `nana-gpu-scene-benchmark --scenario perf/scenarios/gpu-scene-text-paint-color.json --gpu-timestamps --serialize --sample-seconds 3` (each frame waits for the GPU, one submission in flight at a time). Vulkan needs `wgpu-backends`: with only `gpu` on Windows just DX12 is compiled in, and `WGPU_BACKEND=vulkan` fails when creating the surface.

```powershell
$env:WGPU_BACKEND = "vulkan"; cargo run --release -p nana-ui --features hosted,bundled-fonts,wgpu-interop,runtime-wgsl,wgpu-backends --example hosted-gpu-demo -- --probe-device-loss --measure-present-seconds 5
```

RTX 5060 Ti (driver 32.0.16.1692), Windows 11 Enterprise 25H2 build 26200.9974, 60 Hz display, release:

| Backend | Device loss → recovery | Present interval mean / P50 / P95 / max (ms) | `FrameExchange` after recovery | GPU timestamps P50 / P95 (UI composition, ms) |
| --- | --- | --- | --- | --- |
| DX12 (surface `Opaque`) | generation 1 → 2 | 8.32 / 7.68 / 16.16 / 16.55 | submitted 289, published 284, superseded 4, `stale_epoch` 0, occupancy high water 3 | 0.018 / 0.021 |
| Vulkan (surface `PreMultiplied`) | generation 1 → 2 | 5.28 / 5.62 / 8.74 / 9.69 | submitted 527, published 521, superseded 5, `stale_epoch` 0, occupancy high water 3 | 0.018 / 0.019 |

On both backends the loss is observed on a real device, a new device takes over and presenting continues; no frame of the old generation is published (`stale_epoch` 0), and the host's single Device / Queue is the only one throughout. Two more points: on a 60 Hz display DX12's 120 Hz callbacks land in pairs within the scan period (P50 7.7 ms, P95 16.2 ms), so the demo's 120 Hz gate means nothing on this machine; Vulkan presents at about 190 Hz, above the `FrameDemand::Continuous(120)` request. Not tested: hardware resets such as a driver TDR, several windows losing and recovering together, and the GL backend.

## Mounting host textures (`HostTexture` + `GpuTextureView`)

Shader output, preview viewports, and offscreen render textures are nodes in the UI tree just like ordinary buttons: they take part in layout, are clipped, and can be hit. For a first integration, use the default path: draw the content into a sampleable texture, mount a `GpuTextureView` in the tree, and register it in `host_textures()` under the same string slot name.

```bash
cargo run -p nana-ui --example hosted-gpu-demo --features hosted,bundled-fonts,wgpu-interop
```

`run_runtime` creates the one `GpuContext` for the process (additional windows only create a new Surface and share that context; an external event loop injects an existing device through `EmbeddedRuntime` and `HostedGpuShared::from_device` and must never call `request_device` again).

When the host creates or restores the shared device, it automatically enables the BC/ASTC texture compression features the adapter supports, so content producers can sample compressed textures on the same device. This does not change the UI's own texture storage policy. Unsupported features are not requested; producers choose formats or fall back according to the device's actual capabilities. Externally injected devices and application offscreen hosts must request the compression features they need themselves when creating the device.

:::api

```rust view
// In the tree: takes layout space just like a Button
let preview = cx
    .mount_view_root(document_id, || view! {
        <Texture resource="preview" />
    })?
    .root::<GpuTextureView>();
```

```rust rust
// In the tree: takes layout space just like a Button
let preview = cx
    .mount_view_root(document_id, || widget(GpuTextureView::new("preview")))?
    .root::<GpuTextureView>();
```

:::

Register the texture slot in a `RuntimeProgram` and update it per frame:

```rust
// 1. initialize / rebuild_gpu: create the texture on the host device and register the slot
let gpu = context.gpu();
let texture = gpu.create_texture(&GpuTextureDescriptor {
    label: Some("preview"),
    width,
    height,
    format: GpuTextureFormat::RGBA8_UNORM_SRGB,
    usage: GpuTextureUsages::SAMPLED | GpuTextureUsages::COPY_DST,
})?;
self.textures.register(
    "preview",
    HostTexture::new(&texture),
    width,
    height,
    HostTextureAlphaMode::Opaque,
);

fn host_textures(&self, _id: WindowId) -> Option<HostTextureRegistry> {
    Some(self.textures.clone())
}

// 2. Update pixels or replace the texture before flush
fn prepare_window_frame(&mut self, id: WindowId, context: &RuntimeProgramContext<Self::Message>) {
    // Upload CPU pixels: context.gpu().write_texture(&texture, region, &pixels, bytes_per_row)
    // Replace the texture object or size: host.replace_texture(&new_texture); content-only update: host.invalidate()
    // Note: never modify Runtime nodes to swap a texture; this may still be called when the window is occluded or zero-sized, so do not assume a present follows
}

// 3. Only after present may the old texture replaced in the previous frame be released
fn window_frame_presented(&mut self, _id: WindowId, _context: &RuntimeProgramContext<Self::Message>) {}

// 4. Device loss recovery: the program instance is kept; only rebuild GPU resources on the new context.gpu()
fn rebuild_gpu(&mut self, context: &RuntimeProgramContext<Self::Message>) {}
```

- **The slot is the only identity**: a view records only the slot name (`TextureSlotName`), and each painted frame looks up the slot's current binding in the registry by name. `HostTexture::new` allocates its own id. Whether you register a new handle in the same slot, swap the texture object with `replace_texture` (`generation` increments), or refresh content with `invalidate` (`version` increments), the host redraws the windows that use the slot, with no change to Runtime nodes. On device rebuild, the host clears the registry first and then calls `rebuild_gpu`; the program just registers again on the new device. If `HostTexture::device_generation()` does not match the current painter's device generation, the whole frame is rejected with `ScenePaintError::StaleHostTexture`.
- **Direct upload of CPU-decoded RGBA8 images**: after decoding a PNG or other raster image on a background worker, submit pixels via `HostTextureRegistry::upload_rgba8` / `upload_rgba8_with_stride` (or `TextureSlot::upload_rgba8`, `ApplicationWindow::upload_rgba8_texture`, `RuntimeApplication::upload_rgba8_texture`, and `HeadlessHost::upload_rgba8_texture` / `OffscreenSnapshots::upload_rgba8_texture` in headless/offscreen tests) with `HostTextureRgba8Format` (`SrgbStraight` / `SrgbOpaque` / `LinearPremultiplied`). `SrgbStraight` uploads directly to `RGBA8_UNORM_SRGB` + `Opaque` when all pixels have `alpha == 255`, or linearizes and premultiplies into `RGBA8_UNORM` + `Premultiplied` when translucent pixels are present. When the device generation, extent, and resolved format match the existing non-retained slot binding, pixels are written in place and observers wake the window for redraw; otherwise a new texture is allocated and registered. Clear slots with `remove` / `remove_host_texture`.
- **Linear working space requirement**: `HostTexture` samples entering the Scene must be in premultiplied linear scRGB. Ordinary opaque or straight-alpha sRGB images can use `*_SRGB` texture formats and let the hardware sampler decode them. For translucent premultiplied content, use linear `UNORM` or floating-point formats; do not mislabel gamma-space premultiplied bytes as `SRGB`. Binding an `RGBA16_FLOAT` `HostTexture` automatically promotes the SDR working target to `RGBA16_FLOAT` to preserve linear values and wide-gamut highlights.
- **Offscreen 3D viewport recipe**: when rendering 4x MSAA `Rgba16Float` + `Depth32Float` offscreen via `wgpu-interop`, submit work through `GpuContext::begin_producer_frame` (avoiding presentation frame-slot pressure), wrap the single-sampled resolve texture (`RENDER_ATTACHMENT | TEXTURE_BINDING`) with `GpuTexture::from_wgpu`, and publish it to a `TextureSlot` (`HostTextureAlphaMode::Opaque` for opaque backdrops, `Premultiplied` for translucent overlays). Because `painted_extent` is `None` before frame 0 paints, fall back to `context.content_geometry().physical_size`. For 3D orbit controls and ray picking, enable `.with_pointer_events(true)` (or `.focusable(true)` / `.interactive(true)` to opt into keyboard focus as well) on `GpuTextureView` and map pointer coordinates with `GpuTextureView::texture_uv_at` (see `viewport-3d-demo` and `crates/nana-ui-viewport3d`).
- **Generic interactive host-texture surface (`HostSurface` / `host_surface`)**: for any host-rendered interactive frame producer (3D viewports, headless `WebSurface` frames, remote desktop/VNC, video/canvas editors, emulators), mount the declarative `host_surface(slot)` component (still backed by `"nana.host-texture"` in the single `UiWorld -> UiScene` tree). Clicking focuses the surface when focusable, `.texture_size(...)` or `.texture_size_fn(...)` computes normalized `[0, 1]^2` UV matching `ContentFit` and `zoom` (returning `None` on letterbox bars), and canonical input routing emits typed `HostSurfaceEvent` variants (`PointerDown` / `PointerUp` / `PointerMove` / `PointerLeave` / `Wheel` / `KeyDown` / `KeyUp` / `TextInput`). `.capture_wheel(true)` (default) consumes wheel events so ancestor `ScrollView`s do not hijack surface scrolling, and `.accepts_text_input(bool)` controls whether host text/IME input activates while focused.

### GPU contract and the wgpu escape hatch

#### Logical GPU ABI (Issue #185)

Ordinary render extensions can declare uniform/storage buffers, sampled/storage textures, samplers, dynamic slices, and optional resource arrays through `nana_gpu::ResourceTable`, and bind portable WGSL with vertex/instance layouts through `ShaderInterface`. (`GpuContext::create_resource_layout` and `create_resource_group` validate `DeviceGeneration`, usage, ranges, and optional capabilities before creating opaque handles; the public API never exposes `wgpu::BindGroupLayout`.)

| Core contract type | Responsibility |
| --- | --- |
| `GpuContext` | The process's single GPU device handle: carries `generation()`, `capabilities()`, and the sticky loss state `is_lost()`, and provides `create_texture` / `write_texture` / `upload_rgba8_texture` / `update_rgba8_texture` / `begin_frame` |
| `FrameContext` | An exclusive per-frame encoder: `submit()` submits and returns a `GpuSubmission`; drop / `discard()` invalidates it immediately and automatically rolls back the retained target state the painter registered on that frame |
| `GpuTexture` / `GpuRenderTarget` | 2D textures and render targets carrying a `DeviceGeneration` (resources from another generation are rejected at the entry point) |
| `GpuTextureFormat` / `GpuTextureUsages` | Backend-neutral opaque format and usage flags |

When a custom renderer really needs the underlying native WGPU objects, enable the `wgpu-interop` feature explicitly. It provides `GpuContext::from_wgpu` / `wgpu()`, `FrameContext::wgpu_encoder()`, `GpuTexture::from_wgpu` / `wgpu_view()`, `ScenePass::wgpu()`, and more, and hands out **the same** device and encoder behind the contract. Internal framework crates (`nana-ui-renderer`, `nana-ui-host-desktop`, `nana-ui`, `nana-frame-exchange`, `nana-ui-devtools`) reach the backend through the hidden `nana_gpu::__framework`, enforced in CI by `scripts/check-engine-boundary.py`.

::: tip Queue work needs no submission guard
NanaUI's wgpu fork makes `Surface::configure` (a window resize) wait only for the work that still uses that surface's swapchain images, not for the whole device to go idle, and another thread submitting at the same time no longer makes it fail with `GpuWaitTimeout` (see `third_party/wgpu/README.md`). `third_party/wgpu-fork-tests` checks this on Windows: it reconfigures a window's surface on DX12 and Vulkan while another thread submits. So raw `queue.submit` / `write_texture` / `write_buffer` calls through `wgpu-interop` may run on any thread without a lock; the former `lock_submission()` guard has been removed. Inside `GpuContext` only the `submission_order` mutex remains, keeping frame submits, upload batches and native-export signals in queue order.
:::

#### Native texture export (`native-export`)

An external producer that creates its own WGPU device and has no existing device-lost callback uses `GpuContext::from_wgpu_with_loss_tracking` to hand the callback explicitly to the same `GpuContext`; all clones share `is_lost()` / `lost_report()` state. The original `from_wgpu` keeps the host's callback and does not observe loss on the host's behalf; existing hosts still forward it to the embedded runtime themselves. The OpenVR / Electron reference producers use the former, so they never claim to check `is_lost()` without having installed the notification. The `controlled_device_loss` integration test actually calls `device.destroy()` to verify callback ownership, sticky loss, and rejection of the replaced generation; this does not mean recovery from a hardware driver reset or from an external compositor has been tested.

On a Windows + DX12 device, enabling the `native-export` feature (capability bit `GpuCapability::NativeTextureExport`) lets `NativeExportPool` create 3 shared `BGRA8` textures and one shared fence on the host's own device and export them as NT handles, so external D3D11 / Spout consumers can sample across APIs with zero CPU readback. For the full fence timing (`2k + 1` ready, `2k + 2` release) and the consumer contract, see [Off-Window Output · DX12 shared textures](output.md#dx12-shared-textures-native-export).

## Cross-thread latest-frame exchange (`FrameExchange` and `FrameBinding`)

When live content is produced on a separate thread (such as model rendering, broadcast compositing, or video decoding), use `FrameExchange` from `nana-frame-exchange` to hand completed frames to the window, and bind them to a slot on the window side with `FrameBinding` (the producer only needs to depend on `nana-frame-exchange`):

```rust
// Producer thread: call poll on every tick; when there is a new frame, record it and copy_from
let mut exchange = FrameExchange::new(&gpu, frame_exchange::DEFAULT_CAPACITY, epoch, notify);
let inbox = exchange.inbox(); // send to the UI thread

let mut frame = gpu.begin_producer_frame("producer");
scene.render(frame.wgpu_encoder()); // wgpu-interop
frame.submit();
match exchange.copy_from(&rendered, epoch) {
    CopyOutcome::Submitted => {}
    CopyOutcome::PoolFull => {} // pool full: drop this frame without blocking
    CopyOutcome::EmptySource | CopyOutcome::IncompatibleSource | CopyOutcome::DeviceMismatch => {}
}
exchange.poll();

// UI window thread
let mut binding = FrameBinding::new(
    context.gpu(),
    textures.slot("program"),
    HostTextureAlphaMode::Premultiplied,
);
// Call in prepare_window_frame: binding.prepare(Some(&inbox), |token| accept(token));
// Call in window_frame_presented: binding.presented(Some(&inbox), |token| accept(token));
```

- **GPU-side copy or zero-copy write and lock-free exchange**: `copy_from` performs one `copy_texture_to_texture` inside the texture pool (the source texture must have `COPY_SRC`, be single-sampled 2D, and be a non-depth format). Producers that render directly into the pool texture can instead reserve a `WriteSlot` (`RENDER_TARGET | SAMPLED | COPY_SRC | COPY_DST`) via `try_begin_write(width, height, format)`, submit rendering on the shared queue, and call `commit_write(slot, commit)` for zero-copy publication (dropping an uncommitted `WriteSlot` returns the slot immediately, and matching-size/format acquires reuse the slot's texture object). For a single consuming window, allocate `3` slots (write/copy in flight, currently displayed, replaced and awaiting present); add `2` slots for each additional window sharing the consumer.
- **Producer event wakeup and pending-work check**: event-driven producer threads can install a non-blocking wake callback via `FrameExchange::set_producer_waker` (triggered when a GPU copy or direct write completes, when a consumer drops a `FrameLease`, and when a returned slot's GPU release fence completes) and pair it with `FrameExchange::has_pending_work` to keep polling only while copies, returned leases, or release fences are active before returning to an indefinite idle sleep.
- **Lease order and epoch filtering**: after `prepare` swaps in a new frame, the old frame is kept until `presented` and only then returned; the producer reuses that slot only after the UI submission that sampled it completes. An application can advance the scene generation with `set_epoch` (immediately hiding frames of the old generation in the inbox; while no frame of the new generation has been published and `accept` still allows old frames, `FrameBinding` keeps the displayed content instead of flashing back to transparent blank).

### Sampling frames at resource time (Issue #303)

Nodes sampled at presentation time (see the [Runtime contract](runtime-scene.md#resources-sampled-at-presentation-time-issue-303)) still get their textures from the host through `FrameExchange` in `prepare_window_frame`. The resource time is recorded on the existing frame payload: the payload type implements `MediaTimestamp` (the framework provides `MediaFrame<T> { media_time, data }`, and `f64` works directly). On the window side, `FrameBinding::prepare_media(inbox, accept, &request)` replaces `prepare`:

- A frame binds only when its payload time is within half the document's frame interval of `request.media_time` (`MediaSampleRequest::tolerance()`). While playing that interval is the display interval; while stepping it is the step the caller gave. There is no separate video fps and no per-node frame duration.
- `MediaSampleOutcome::Aligned` means the picture is the requested time. In real-time playback (`MediaPacing::Realtime`) with no aligned frame the outcome is `Repeated`: the last aligned texture keeps showing, and a late or early frame is never drawn as another time. When stepped (`Stepped`) the outcome is `Unaligned`: the caller waits for the producer and prepares again, or fails explicitly, and must not present this frame as that time. An unaligned frame waiting in the inbox does not make `presented` ask for redraws over and over.
- The color contract is unchanged: the binding still accepts only premultiplied full-range sRGB or 80-nit linear scRGB frames, and a PQ or HLG frame is never bound as sRGB even when its time aligns.
- `FrameBinding::set_poster(Some(texture))` shows a poster while the slot has never had a frame; once a frame was bound, a mapping held on an end or at `rate` 0 keeps that frame and never goes back to the poster.

## GpuView: same-pass direct drawing without an intermediate texture

When content has no intermediate texture and must be encoded directly into the current UI render pass, use `GpuView::new(slot_id)` (it projects a `CustomRenderNode` with renderer key `"gpu-view"`; see the `gpu-view-demo` example):

- **`Inline` vs `Standalone`**: `GpuViewMode::Inline` reuses the target pass the painter currently has open (setting viewport and scissor through `ScenePass`); `Standalone` opens a separate `Load / Store` pass on the same frame and target through `SceneGpuRenderContext::with_pass`. A custom renderer's output color must be **premultiplied linear scRGB**, and its pipeline cache key should be `(context.gpu.generation(), context.target_format, context.presentation)`.
- **Instanced batching that preserves document order**: if you implement `batch_capacity() > 1` and `draw_batch_in_pass`, the painter hands it a slice of **directly adjacent** nodes of the same renderer in the display list to draw at once. As soon as any ordinary Quad, text, icon, HostTexture, or composition group boundary appears in between, the slice ends, so occlusion order is bit-for-bit identical to drawing node by node. When several nodes share the same shader, use the same `(slot_id, revision)` and put per-node differences in `params`.
- **Implement `preparation_version` to allow frame caching**: custom renderers re-prepare every frame by default. **As long as one custom renderer in the tree does not implement `preparation_version`, the painter marks the whole frame as uncacheable and rebuilds all draw commands.** Implement it by `(revision, params)` as the built-in `DefaultGpuViewRenderer` does.

## Media and GPU slot contract

| Node / interface | Underlying slot contract | Behavior |
| --- | --- | --- |
| `GpuTextureView` | `"nana.host-texture"` + the slot name registered by the host | Standard host texture node (pointer-transparent and non-focusable by default; opt in via `.with_pointer_events(true)`, `.focusable(true)`, `.interactive(true)`, `.accessibility_role(...)`) |
| `HostSurface` | `"nana.host-texture"` + the slot name registered by the host | Generic interactive host-texture surface wrapping `GpuTextureView`, emitting typed `HostSurfaceEvent` (pointer + UV, wheel, keyboard, text/IME) via canonical input routing |
| `GpuView` | `"gpu-view"` + decimal `slot_id` | The host must register a matching `SceneGpuRenderer` |
| `Video` | `"nana.host-texture"` + `video:{id}` | The host pushes frames (with a slot the node draws no `poster` image, and `FrameBinding::set_poster` shows a poster while the slot has never had a frame; without a slot only the static `poster` image is shown, and no audio/video is decoded); a `media_time` mapping samples frames at presentation time |
| `BrowserView` | Runtime layout anchor + host native child view | macOS `WKWebView` only (Windows/Linux return `Unsupported`); see the next section |

### Preparing content at the actual painted pixel size

`HostTextureRegistry::painted_extent(slot)` returns the largest device-pixel size the slot needed in the most recent complete paint of each render target (accounting for `ContentFit`, the node's own transform, and the current DPI scale factor; when the same slot is referenced by both a list thumbnail and a large image overlay, the largest consumer size is taken automatically). Producers can watch for size requirement changes through `painted_revision()`, `painted_changes_since(rev, &mut out)`, or `subscribe_painted(callback)` and prepare textures at the real physical resolution. Never compute it yourself as "last frame's `LayoutBox` × scale factor".

## In-app browser

`BrowserView` is a native child-view exception of the window host, not a full-window WebView shell: the Runtime node owns layout, accessibility, and the visibility anchor, while the host manages the native engine child view (currently only macOS `WKWebView` is supported, and it does not appear in offscreen Scene screenshots).

### Headless web content (WebSurface)

`WebSurface` runs a platform web engine instance entirely outside the window view tree, captures page frames at `max_fps` (`WebFrame`: tightly packed RGBA8, premultiplied alpha in sRGB space), and delivers them on a background thread to an application-provided `WebFrameSink`, with zero pixel conversion and zero queuing overhead on the UI thread. The application decides where frames go (for example, writing them into a `HostTexture` slot or a custom compositor):

- **Request reconciliation and in-place updates**: a program declares `WebSurfaceRequest { id, policy, desc, restore_url, revision, command, frames }` in `RuntimeProgram::web_surface_requests()` (withdrawing the request releases the engine), and status events flow back through `web_surface_event`. Changing `desc` (size, scale, transparency, frame rate) takes effect in place; changing the sink or the security policy rebuilds the instance.
- **Temporary interactive window (`ShowWindow`)**: the same headless page can be placed temporarily into an interactive native window (for completing a web login or clicking in-page settings). Cookies and page state are preserved and frames keep flowing meanwhile. After the user closes the window or `HideWindow` is sent, the page returns offscreen and reports `WindowClosed`.
- **Platform backends**: macOS is based on an offscreen borderless `WKWebView` (it detects 10 consecutive static frames and throttles to 4 fps, resuming immediately when content moves; measure it with `cargo run -p nana-window --example web-surface-probe`). Windows is based on a WebView2 Composition Controller on a dedicated STA thread + `Windows.Graphics.Capture` (requires the WebView2 Runtime installed on the system and `WebView2Loader.dll` shipped with the package). On Linux, `web_surface_support()` returns `false`.

## Per-scene offscreen production

When an offscreen texture must be encoded dynamically from the current Scene graph **before** it is sampled, still mount a `GpuTextureView` in the tree, and implement `SceneResourceProducer` on the host side:

A producer is registered by resource name, and all three of its methods receive a `SceneResourceUse` — the primitive using that resource this frame: `HostTexture(&SceneHostTexture)` (slot, revision, `fit`, sampling, checkerboard, zoom) or `Custom(&CustomRenderNode)` (a node drawn by a registered renderer); `resource()` and `revision()` work for both.

- **Batched submission for visible frames**: `encode_scene(scene, &mut frame)` records directly into the same `FrameContext` the host opens after acquiring the Surface, and is submitted with the UI drawing in the same `queue.submit` (if either encoding or painting fails, the whole frame is discarded; producers must never submit the encoder themselves or report completion early).
- **Hidden tick**: when the window is occluded or minimized, a due `FrameDemand` still calls `prepare_window_frame`, runs `scene_resource_producers` on a separate Surface-less `FrameContext`, and submits immediately (at zero size it only prepares and does not run producer encoding).
- **One target per frame rule**: `FrameContext` exclusively manages a frame's submission and its discard rollback. If a previous frame painted some `RenderTargetId` and has been neither submitted nor discarded, painting that target again returns `ScenePaintError::TargetInFlight`. Device loss is recorded in the sticky `GpuContext::is_lost()`. When a device is injected externally through `EmbeddedRuntime`, the host should call `EmbeddedRuntime::notify_device_lost()` on receiving a device loss notification, and call `replace_gpu()` once the new device is ready.

### Preparation caching and content revisions for GPU nodes

`SceneGpuRenderer::preparation_version` only controls reuse of UI command preparation. A node that draws according to time or external state may change pixels every frame even when its resources and geometry do not; such renderers should return `None` from `content_version`. Window retained output, the off-window PresentationDriver, and Spout shared output redraw on host request accordingly, while still reusing the stable prepared commands.

Static or explicitly revised renderers can return `Some(revision)` and increment it when pixels change. To preserve existing consumer behavior, `content_version` defaults to `preparation_version`; dynamic renderers need to distinguish the two explicitly. A dynamic renderer that is installed but not referenced by the current scene does not keep static output painting continuously.

For general text and shape fragment materials, see [General Materials](materials.md).

### Per-frame application payloads

The `M` in `FrameExchange<E, M = ()>` is an immutable application payload published together with the GPU copy, separate from the epoch and `FrameToken<E>` identity. Construct it with `new_with_payload`; the second argument of `copy_from` (or `copy_from_wgpu` under `wgpu-interop`) and `commit_write` is one commit, either the epoch alone or `FrameCommit::carrying(epoch, payload)` followed by `.with_color_metadata(..)` / `.with_damage(..)`, and submits the texture, color metadata, and payload together. `FrameLease::payload()` and `FrameBinding<E, M>::payload()` return only the data of the corresponding lease / currently bound frame. The existing payload-free constructors and copy interfaces remain compatible.

The payload is kept together with the texture through pending copy, completed publication, binding, and retirement after presentation; dropped frames, generation invalidation, and slot recycling follow the existing rules. Updating a payload does not switch the epoch, does not clear the latest frame, and adds no history index or texture pool growth. Consumers must not pair an old texture with separately read latest producer state. The payload type is defined by the application; the framework does not depend on the application's coordinate or model types.

## Custom Paint Shaders & Compositing Optimizations (#219 / #220 / #222 / #439)

- **Porter-Duff & mask compositing (`layer_blend.wgsl`)**: destination compositing supports all CSS blend modes, all 11 Porter-Duff operators, and `MaskKind::Luminance` (linear premultiplied Rec.709 luminance mask). Clearing operators (`copy` / `source-in` / `source-out` / `destination-in` / `destination-atop`) and mask groups clear the full target even when the source layer is empty or out of bounds, while non-clearing modes continue to scissor compositing to the group's dirty extent.
- **Gradients, atlases & patterns (`path.wgsl` / `quad_paint*.wgsl`)**: `path.wgsl` evaluates linear, single-circle and two-circle focal radial, and conic gradients in `PremulSrgb` / `LinearScRgb` / `Oklab`, and binds smooth/nearest pattern textures at `@group(2)`; `quad_paint.wgsl` remaps sub-rect UVs (`url_src_uv`) and nine-slice tiles cleanly without atlas edge bleed.
- **Analytic rounded-rect shadows & thin strokes (#222)**: `PaintOp::Shadow` on unclipped rounded-rectangle shapes sets `PAINT_SHADOW_SOLID` on an analytic SDF `Quad` (solid interior), and similarity-transformed `rounded_rect` shadows route through hollowed analytic CSS `Quad` SDFs; undashed solid strokes with effective screen width `<= 1.5 px` lower to `ScenePrimitiveKind::Stroke` GPU capsules rather than generating extruded boolean stroke meshes, and curved thin strokes clamp flattening tolerance to `>= 0.25 px`.
- **Shutter + drop-shadow bounded coupling (#439)**: in `layer.wgsl`, only groups with both `length(motion_streak) >= 0.5 px` and visible `drop-shadow` sample the shadow silhouette along the shutter streak, capped at `4` shutter taps × `5×5` blur taps (`100` taps worst case for blurred shadows, `<= 9` taps for unblurred), preventing multiplicative blowup at wide blur radii while leaving all other groups unchanged. Editing any `.wgsl` file requires regenerating the checked-in precompiled shaders (#435).
