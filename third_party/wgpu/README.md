# NanaUI's wgpu fork

[中文](README.zh-CN.md)

These are the published sources of wgpu 30.0.1 and the crates it is built from
(`wgpu`, `wgpu-core`, `wgpu-core-deps-*`, `wgpu-hal`, `wgpu-types`,
`wgpu-naga-bridge`, `naga`, `naga-types`), vendored by
`scripts/vendor-wgpu.py`. NanaUI changes them here: owning the path from naga
IR to each backend (shader and pipeline caches, backend output) without giving
up wgpu's validation and resource tracking.

Package names are prefixed with `nana-` (`nana-wgpu`, `nana-wgpu-core`, `nana-wgpu-hal`, `nana-wgpu-types`, `nana-wgpu-naga-bridge`, `nana-wgpu-core-deps-*`, `nana-naga`, `nana-naga-types`) with version `30.0.1-nana.1` and `[lib] name` kept unchanged (`wgpu`, `naga`, etc.), and the crates depend on each other by path + version so they publish cleanly to crates.io without `[patch.crates-io]`:

- **Every graph holds this one wgpu.** `scripts/check-engine-boundary.py` rejects upstream unprefixed `wgpu`/`naga` crates and any fork copy outside `third_party/wgpu`.
- **An application that only uses NanaUI needs nothing.** Depending on `nana-ui` (from crates.io or git) brings `nana-wgpu` along without `[patch.crates-io]`; reach wgpu through `nana_gpu::wgpu` (feature `wgpu-interop`) instead of depending on upstream `wgpu`.

## Changing the fork

- Keep the public `wgpu::` API additive where possible; put breaking changes
  in `wgpu-core` / `wgpu-hal` internals and in new APIs.
- List every change to a public API under *Changes from upstream* below.
- A change to naga's HLSL output or to how `wgpu-hal`'s DX12 backend compiles
  shaders must regenerate the precompiled DXIL in `nana-ui`'s
  `scene_paint::precompiled`: its wgpu version check cannot see fork changes.
- These directories are excluded from the workspace: their own tests and
  dev-dependencies do not build here. Each manifest ends in an empty
  `[workspace]` (added by `scripts/vendor-wgpu.py`), so cargo treats every
  crate as its own workspace root and does not look further up. Without it,
  `cargo fmt --all` fails in a checkout nested inside another NanaUI checkout
  (agent worktrees under `.claude/worktrees/`): the outer workspace claims
  the crate without listing it. `cargo fmt --all` checks these crates too;
  they are rustfmt-clean, and fork edits keep them so.
- Test each fork change in `third_party/wgpu-fork-tests` (a workspace member,
  so `cargo test --workspace` runs it):
  - `dx12_cache_format` compiles `wgpu-hal/src/dx12/pipeline_cache.rs` in
    directly, so that module's own unit tests run there, on every OS;
  - `pipeline_cache` covers the DX12 cache, `set_default_pipeline_cache` and
    `PipelineCache::pipelines_built` through the `wgpu` API;
  - `surface_reconfigure` (Windows) reconfigures a small window's surface on
    DX12 and Vulkan while another thread submits;
  - `vulkan_present_tracking` (Windows) resizes a window with frames in flight
    on Vulkan once per present-tracking path the adapter has, with validation
    requested, and fails on any error the backend logs. Without
    `VK_LAYER_KHRONOS_validation` it checks the driver's messages only;
    `NANA_REQUIRE_VULKAN_VALIDATION=1` makes a missing layer fail;
  - `timed_poll` races zero-timeout waits against other threads' polls and
    submissions on DX12 and Vulkan for a few seconds;
  - `device_lost_poll` loses a device without a GPU reset (Vulkan through
    the hal's test-only `simulate_device_lost`, DX12 through
    `ID3D12Device5::RemoveDevice`) and checks that polls report
    `PollError::DeviceLost`, the lost callback runs once and pending
    callbacks resolve;
  - `rasterizer_ordered_storage` checks naga's WGSL/HLSL/SPIR-V/MSL handling of
    `rasterizer_ordered` storage textures (every OS) and runs validation and
    high-contention overlapping blend order checks on DX12, Vulkan and (on
    Apple) Metal;
  - `vulkan_buffer_from_raw` checks `wgpu_hal::vulkan::Device::buffer_from_raw`
    with both `BufferMemory::Dedicated` (compute write + readback + HAL counter
    accounting) and `BufferMemory::External` (`drop_callback` invocation);
  - `encoding_overhead` checks that the cheaper Metal encoding below does not
    show: empty command buffers, rebinding between dispatches and reused
    staging buffers, on every backend the machine has.

  A GPU test without an adapter skips; `NANA_REQUIRE_WGPU_FORK_TESTS`
  names the backends whose tests fail instead (`dx12,vulkan`; `1` for every
  one). The Windows CI job asks for `dx12`, all its runner has.
  Keep any GPU load in these tests small and bounded.

## Moving to a new upstream version

1. `python scripts/vendor-wgpu.py <version>` and commit.
2. Re-apply the fork's changes: `git diff <previous vendoring commit> <last fork commit> -- third_party/wgpu`.
3. Update the version in the root `Cargo.toml`.

## Changes from upstream

### Surface reconfiguration waits for that surface only

`Surface::configure` (a window resize) no longer waits for the whole device to
go idle. Upstream drains every queue submission first and fails with
`ConfigureSurfaceError::GpuWaitTimeout` when another thread submits during
that wait, so applications serialized all queue work against resizes. The fork
waits only for the work that still uses that surface's swapchain images;
validation is unchanged (an output still acquired is `PreviousOutputExists`).

- **`wgpu-core`**: each `Surface` keeps the index of the last submission that
  used one of its textures (stamped at submit). `configure_surface` takes the
  presentation first, so no new texture can be acquired, then waits for that
  index instead of `wait_indefinitely`. Submissions made meanwhile from other
  threads are not waited for and no longer fail the configure.
  `TextureInner::Surface` gains a `last_submission` field (a public enum of
  `wgpu-core`; nothing in `wgpu` exposes it).
- **`wgpu-hal` DX12**: the queue signals a fence right after each `Present`;
  `configure` / `unconfigure` wait for that value before `ResizeBuffers` /
  release, instead of draining the queue (the device's present-queue idler is
  gone).
- **`wgpu-hal` Vulkan**: `configure` no longer calls `vkDeviceWaitIdle`. The
  old swapchain, passed as `oldSwapchain` and therefore retired, is destroyed
  once its presents are known done. How that is known depends on what the
  adapter offers, in this order:
  - **Present fences** (`VK_EXT_swapchain_maintenance1`, else
    `VK_KHR_swapchain_maintenance1`, with the matching
    `VK_*_surface_maintenance1` instance extension and the
    `swapchainMaintenance1` feature): every present carries a
    `VkSwapchainPresentFenceInfoEXT` fence, which signals once the present's
    semaphores and image may be freed, as the extension defines. The old
    swapchain is freed at `configure` if its fences have signaled, otherwise at
    a later acquire once they have (polled, never blocking). `unconfigure`
    waits for the fences (up to 100 ms) instead of the device. The EXT is
    preferred because ash 0.38's structures carry its names and validation
    checks the chained structure against it.
  - **Present wait** (`VK_KHR_present_id` + `VK_KHR_present_wait`): every
    present carries an id. `vkWaitForPresentKHR` is not valid on a retired
    swapchain, so `configure` waits, up to 100 ms, for the old swapchain's
    last present to be shown, then frees it at once. On a 60 Hz FIFO swapchain
    this costs about two refresh intervals per configure; past the timeout the
    swapchain falls back to the heuristic below.
  - **Neither (heuristic)**: the old swapchain is kept until a submission that
    drew to its successor completes (checked without blocking at the next
    acquire). That submission was queued after the old swapchain's last
    present, but Vulkan does not promise the present is done by then; this is
    a timing assumption, much like upstream's reliance on device idle.

  The instance enables `VK_KHR_get_surface_capabilities2` and the
  `VK_*_surface_maintenance1` extensions when present. The environment
  variable `NANA_WGPU_VULKAN_PRESENT_TRACKING` (`fence`, `wait` or `none`),
  read when a device is opened, limits the choice so tests can run each path.
  `unconfigure` and dropping a retired swapchain without present fences still
  wait for the device.
- **Metal, GLES**: their `configure` did not wait; they get the `wgpu-core`
  change only.

The `wgpu` API is unchanged. `ConfigureSurfaceError::GpuWaitTimeout` stays and
is still returned when the wait itself times out.

### Shader and pipeline cache on DX12

- **`wgpu::Device::set_default_pipeline_cache(Option<&PipelineCache>)`** (new).
  A pipeline created with `cache: None` uses the device's default cache. The
  device holds it weakly (a `PipelineCache` holds its device), so it applies
  while the application keeps the handle. A cache from another device is a
  validation error; backends without caches ignore the call. Behind it:
  `wgpu-core` `Device::set_default_pipeline_cache` /
  `Global::device_set_default_pipeline_cache` and lock rank
  `DEVICE_DEFAULT_PIPELINE_CACHE`; the dispatch trait method has a no-op
  default, so custom backends still compile.
- **`Features::PIPELINE_CACHE` on DX12.** `wgpu-hal`'s DX12 `PipelineCache` holds
  compiled shader bytecode (DXIL from DXC, DXBC from FXC) keyed by a 128-bit
  hash of the HLSL naga wrote, the entry point, the target profile and the
  compile flags. A stage found there skips the compiler; a stage compiled is
  added to it (also one the device's in-memory cache already had).
  `create_pipeline_cache` with `data` loads it and `PipelineCache::get_data`
  saves it (format in `wgpu-hal/src/dx12/pipeline_cache.rs`: per-entry
  checksums, unused entries dropped after 8 saves). Bytecode does not depend
  on the adapter, so `wgpu-core`'s header uses a constant adapter key on DX12
  and the validation key names the compiler (kind, version and DXC commit):
  cache bytes move between adapters but not between compilers. PSOs are not
  cached (`ID3D12PipelineLibrary`); drivers keep their own.
- **`wgpu::PipelineCache::pipelines_built() -> Option<u64>`** (new). How many
  pipelines were created through the cache, named in their descriptor or as
  the device default; a hit counts too. A count unchanged since the last
  `get_data` means nothing could have been added, so a host skips fetching
  and saving. `wgpu-core` keeps an atomic counter on its `PipelineCache`,
  bumped after a render or compute pipeline is created with it, and exposes
  `Global::pipeline_cache_pipelines_built`; the dispatch trait method
  defaults to `None`, so custom and WebGPU backends still compile.

### A timed poll racing another thread's poll reports a timeout

`Device::poll` with a `Wait` that times out reads the fence, then triages the
queue. If the GPU finishes and another thread's poll triages every
submission in between, the queue is empty while the fence value this poll
read is still below its wait target. Upstream asserts that this cannot
happen ("If the queue is empty, the current submission index … should be at
least the wait submission index …") and panics. In `wgpu-core`'s
`Device::maintain` the fork returns `QueueEmpty` only when the fence it read
reached the wait target; otherwise the poll reports `Err(PollError::Timeout)`,
which is what its own wait did. The `wgpu` API is unchanged.

### A lost device is a poll error, not a panic

Upstream `wgpu::Device::poll` panicked ("Error in Device::poll: Parent device
is lost") when the backend's fence wait or fence read reported the device
lost, as Vulkan does with `VK_ERROR_DEVICE_LOST` after a TDR or driver reset.
On DX12 a removed device's fences read `u64::MAX`, which counted as "all work
finished": polls succeeded and the loss went unnoticed.

- **`wgpu::PollError::DeviceLost`** (new variant; a break for exhaustive
  matches on `PollError`). `Device::poll` returns it for a device lost during
  this poll or before; every later poll returns it again.
- **`wgpu-core`**: `Device::maintain` no longer returns as soon as the fence
  wait or read fails. `Device::handle_hal_error` already marked the device
  invalid and ran the device-lost callback (once, with
  `DeviceLostReason::Unknown`); the poll then counts every submission as
  finished, so `on_submitted_work_done` and `map_async` callbacks run (a map
  resolves with an error or on the lost device's memory), and the
  invalid-and-empty path releases the device's resources. It reports the
  loss last. `WaitIdleError::to_poll_error` maps `DeviceError::Lost` and
  `OutOfMemory` (both lose the device there) to `PollError::DeviceLost`.
  Submits on the lost device were already rejected without a panic.
- **`wgpu-hal` DX12**: a fence that reads `u64::MAX` is checked against
  `GetDeviceRemovedReason`; a removed device makes `get_fence_value` and
  `wait` return `DeviceError::Lost`.
- **`wgpu-hal` Vulkan**: `vulkan::Device::simulate_device_lost()`
  (`#[doc(hidden)]`, tests only) waits for the device to go idle, then makes
  fence waits, fence reads and queue submits return `DeviceError::Lost`, so
  tests reach this path without a real reset.

### Rasterizer-ordered storage textures in fragment shaders

Fragment shaders can read, modify and write back the pixel they cover in
primitive rasterization order without splitting render passes or copying
snapshots (`KHR_blend_equation_advanced`-style programmable blending, order-dependent
compositing and backdrop save/restore).

- **`wgpu::Features::TEXTURE_STORAGE_RASTERIZER_ORDER`** (new native feature,
  parsed as `"wgpu-texture-storage-rasterizer-order"`). Exposed on:
  - **DX12** when `ROVsSupported`, `TypedUAVLoadAdditionalFormats` and Shader
    Model 5.1+ are present;
  - **Vulkan** when `VK_EXT_fragment_shader_interlock` advertises
    `fragmentShaderPixelInterlock` alongside `fragmentStoresAndAtomics`
    (enabling the extension and feature when requested);
  - **Metal** when `areRasterOrderGroupsSupported`, `fragment_rw_storage`,
    `MTLReadWriteTextureTier::Tier2` and MSL 2.0+ are present.
- **`wgpu::StorageTextureAccess::RasterizerOrdered`** (new variant; a break for
  exhaustive matches on `StorageTextureAccess`). Validated in `wgpu-core`:
  requires `Features::TEXTURE_STORAGE_RASTERIZER_ORDER`, forbids non-`FRAGMENT`
  visibility on the bind group layout entry, checks the adapter's hardware
  `STORAGE_READ_WRITE` support for the texture format directly (so
  `Rgba8Unorm` and `Rgba16Float` do not also require
  `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`), and tracks the binding as
  `TextureUses::STORAGE_READ_WRITE`.
- **`naga`**: `StorageAccess::ORDERED` and
  `Capabilities::TEXTURE_STORAGE_RASTERIZER_ORDER`, parsed from WGSL access mode
  `rasterizer_ordered` (`var dst: texture_storage_2d<rgba16float, rasterizer_ordered>;`,
  implying `LOAD | STORE`). Rejected on storage buffers, cube dimensions,
  atomic access and non-fragment entry points (including transitive calls
  through helper functions). Backend writers:
  - **HLSL**: emits `RasterizerOrderedTexture*` (Shader Model 5.1+) for
    fragment entry points and omits ordered storage globals/helpers when
    compiling non-fragment stages from a combined WGSL module; HLSL output for
    shaders without `rasterizer_ordered` is unchanged.
  - **SPIR-V**: decorates ordered storage image variables `Coherent`, declares
    `Capability::FragmentShaderPixelInterlockEXT` +
    `SPV_EXT_fragment_shader_interlock` + `ExecutionMode::PixelInterlockOrderedEXT`,
    and wraps the fragment entry point in a single basic block bracketed by
    `OpBeginInvocationInterlockEXT` / `OpEndInvocationInterlockEXT` so early
    `return`s inside structured control flow remain valid.
  - **MSL**: appends `, raster_order_group(0)` to fragment entry point texture
    binding attributes (`[[texture(N), raster_order_group(0)]]`, MSL 2.0+).

### Creating devices without `wgpu-core/wgsl`

Upstream `wgpu-core` enables indirect-call validation and automatic timestamp
normalization from `InstanceFlags` even when compiled without the `wgsl`
feature, then panics inside `IndirectValidation::new` and
`TimestampNormalizer::new` because those internal helpers parse WGSL at runtime.

- **`wgpu-core`**: `Device::new` guards `enable_indirect_validation` with
  `cfg!(feature = "wgsl")`, and `TimestampNormalizer::new` returns
  `Ok(Self { state: None })` early when `!cfg!(feature = "wgsl")`. Builds using
  `wgpu/naga-ir` without `wgpu/wgsl` can create devices without disabling default
  `InstanceFlags`; public `wgpu::` API is unchanged.
- **`wgpu` manifest**: removes the unconditional `"wgsl"` feature from
  `[target.'cfg(not(target_arch = "wasm32"))'.dependencies.wgpu-core]` so
  `default-features = false` omits `wgpu-core/wgsl` and `naga/wgsl-in` on native
  targets unless `wgpu/wgsl` is requested (`default` still includes `"wgsl"`).

### Metal MSL passthrough and `naga-translation` gating

NanaUI compiles its built-in render shaders on Apple hosts from precompiled
Metal Shading Language via `Device::create_shader_module_passthrough`, omitting
runtime Naga WGSL/IR translation from default Apple builds.

- **`wgt::PassthroughShaderEntryPoint::metal_sized_bindings`** (new field
  `Cow<'a, [(u32, u32, u32)]>`, `(group, binding, array_index)`, plus
  `Default` impl; breaking for struct literals constructed without
  `..Default::default()`). Preserves Metal unsized storage-array buffer length
  binding metadata (`sized_bindings`) across `ShaderInput::Msl` and
  `wgpu_hal::metal::PassthroughShader` into `MTLComputePipelineDescriptor` and
  `MTLRenderPipelineDescriptor` stage infos.
- **`wgpu-hal` Metal**: `ShaderInput::Msl` now wraps compilation in
  `autoreleasepool`, configures `MTLCompileOptions::setLanguageVersion` from a
  leading `// language: metal<maj>.<min>` header when present (clamped to
  `private_caps.msl_version`, falling back to `private_caps.msl_version`) and
  sets `setPreserveInvariance(true)`, and matches
  `load_shader`'s safe `.get(...).unwrap_or(...)` lookups in both
  `load_shader` and `create_compute_pipeline`. When `wgpu_hal::metal::stage_meta`
  is enabled at `debug` level alongside `naga-translation`, `load_shader` logs
  the translated entry-point name, workgroup size, sized bindings and MSL
  source per stage for offline capture. To keep checked-in precompiled shaders
  pinned to NanaUI's Metal 3.0 minimum floor (macOS 13.0+ / iOS 16.0+) even
  when regenerated on newer Apple OS releases (macOS 15/26+), `wgpu_hal::metal::Device`
  adds two internal HAL helpers without touching the public `wgpu::` API:
  `Device::msl_version(&self) -> (u8, u8)` (used at runtime to refuse precompiled
  MSL 3.0 stages cleanly on older OS runtimes) and
  `Device::set_precompile_msl_lang_version(Option<(u8, u8)>)` (plus optional
  `NANA_WGPU_MSL_LANG_VERSION="3.0"` env hook during `naga-translation` in
  `load_shader` to pin `naga::back::msl::Options::lang_version` and
  `MTLCompileOptions::setLanguageVersion`).
- **`wgpu-core`**: `Device::create_shader_module_passthrough` allows Metal and
  DX12 passthrough modules without requiring `Features::PASSTHROUGH_SHADERS`,
  enabling `wgpu-interop` devices created with default features to adopt
  precompiled MSL and DXIL stages.
- **`naga-translation` feature** (added to `wgpu-hal`, `wgpu-core` and `wgpu`,
  enabled automatically by `wgsl`, `spirv`, `glsl`, `replay` and `naga-ir`):
  gates runtime `ShaderModuleSource::Naga` / `Device::create_shader_module`
  translation and enables `naga/hlsl-out-if-target-windows` and
  `naga/msl-out-if-target-apple` only when translation is requested (instead of
  unconditionally from `dx12`/`metal`), so precompiled-passthrough builds
  (`default-features = false` with only `metal` or `dx12`) omit runtime Naga
  validation and backend codegen completely.

### DX12 passthrough, feature hygiene, and runtime memory reductions

- **`wgpu` manifest**: moves `renderdoc` off the unconditional native
  `wgpu-core` dependency into an opt-in `renderdoc` feature (kept in `default`
  for upstream compatibility), drops unconditional `naga/termcolor`, and enables
  `log/release_max_level_warn` to strip `info!`/`debug!`/`trace!` formatting in
  release/dist builds.
- **`wgpu-hal` DX12 (`Device::supports_dxil_sm6`)**: adds an internal HAL helper
  reporting whether the hardware/WARP D3D12 device supports Shader Model 6.0+
  (independent of the configured HLSL compiler), mirroring `metal::Device::msl_version`.
- **`wgpu-hal` DX12 lazy compiler & disabled-translation mode**: builds without
  `naga-translation` use `CompilerContainer::Disabled` and load zero compiler
  DLLs; builds with `naga-translation` and `Dx12Compiler::Fxc` load
  `d3dcompiler_47.dll` lazily on first FXC compilation via `OnceCell` so
  precompiled-DXIL runs never map it.
- **`wgpu-hal` DX12 `SamplerHeap` clamp**: clamps the global shader-visible
  sampler heap to `D3D12_MAX_SHADER_VISIBLE_SAMPLER_HEAP_SIZE` (`2048`) instead
  of `64 * 1024`, matching the `NumDescriptors = 2048` root-signature sampler
  tables and avoiding unreachable descriptor allocation on Options19 GPUs/WARP.
- **`wgpu-hal` DX12 `Device::shader_cache`**: keys entries by 128-bit
  `ShaderKey` hash (dropping cloned HLSL source strings), skips duplicating
  bytecode already stored in an attached `PipelineCache`, and lowers the
  uncached eviction cap from 200 (retain 100) to 64 (retain 32).

### DX12 `FLIP_SEQUENTIAL` backbuffer preservation and `Present1` dirty rects

Allows swapchain consumers that only repaint changed rectangles (such as an
embedded host-texture viewport) to keep prior backbuffer contents via
`LoadOp::Load` and submit DXGI dirty rectangles via `IDXGISwapChain3::Present1`.

- **`wgpu::SurfaceTexture::buffer_index(&self) -> Option<u32>`** and
  **`wgpu::SurfaceTexture::preserved(&self) -> bool`** (additive): expose the
  acquired backbuffer index and whether it holds contents from a previous
  presentation on the current swapchain configuration.
- **`wgpu::Queue::present_with_damage(&self, SurfaceTexture, &[[u32; 4]])`**
  (additive): presents with physical-pixel dirty rects `[x, y, width, height]`,
  falling back to `Queue::present` on backends without partial present (and in
  DX12 on the first present after create/resize or when `PresentMode::Immediate`
  is active).
- **`wgpu-hal` DX12**: configures DXGI swapchains with
  `DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL`, tracks per-backbuffer initialization across
  create/resize, and calls `Present1` with clamped `RECT`s when allowed by DXGI.
- **`wgpu-core`**: skips zero-init clearing (`init = !ast.preserved`) for
  preserved backbuffers so `LoadOp::Load` does not trigger a full-surface clear.

### Asking a DX12 surface for frame room without waiting

`Surface::get_current_texture` waits up to a second on DXGI's frame-latency
signal, which stalls a producer that also feeds other outputs.

- **`wgpu_hal::dx12::Surface::reserve_frame_latency(&self, Duration)`**
  (additive, reached through `Surface::as_hal`): takes the signal within the
  given time and remembers it, so the next acquire does not wait; `false` when
  no frame may start yet. The acquire is unchanged for callers that never
  reserve. Test: `fork_surface::dx12_frame_latency`.

### Vulkan `Device::buffer_from_raw` and raw-buffer memory counter fix

Mirrors `vulkan::Device::texture_from_raw` and the DX12/Metal/GLES
`Device::buffer_from_raw` helpers so Linux Vulkan hosts can import dedicated
external-memory `vk::Buffer`s directly (avoiding extra GPU-to-GPU copies for
byte-oriented shared slots such as NDI UYVA export).

- **`wgpu-hal` Vulkan**: adds `wgpu_hal::vulkan::BufferMemory` (`Dedicated` /
  `External`), `wgpu_hal::vulkan::Device::buffer_from_raw`, and `pub use ash;`
  (all additive; existing `Buffer::from_raw*` constructors stay unchanged).
- **`wgpu-hal` Vulkan (`destroy_buffer`)**: fixes an upstream counter underflow
  where destroying a `BufferMemoryBacking::VulkanMemory` raw buffer subtracted
  its size from `counters.buffer_memory` even though `add_raw_buffer` never
  added it (matching `destroy_texture` for `TextureMemory::Dedicated`).

### Cheaper per-frame encoding on Metal

An application that draws every frame pays for wgpu's bookkeeping every frame.
No public API changes and none of this is visible in results.

- **`wgpu-hal` Metal, command buffers on first use**: `begin_encoding` no
  longer creates an `MTLCommandBuffer`; the first encoder or debug group does.
  `wgpu-core` opens command buffers around every pass, submission and present
  for barriers, and Metal has none to record, so most stayed empty while still
  being created, committed and completed. A finished command buffer nothing was
  encoded into is skipped by `submit`, whose fence goes on the last one with
  work (or on an extra one if there is none, as for an empty submission). The
  queue's budget (`MAX_COMMAND_BUFFERS`) is still checked in `begin_encoding`;
  an empty command buffer gives its place back when it is finished.
  `CommandEncoder::raw_command_buffer` creates the command buffer if it is
  recording, so `as_hal_mut` users see no difference.
- **`wgpu-hal` Metal, repeated bindings**: each pass remembers the buffer and
  offset, texture and sampler in every slot. Binding the same resource again
  makes no driver call, and a buffer whose offset alone changed only gets the
  new offset.
- **`wgpu-core`, staging buffers reused on Metal**: the staging buffer behind
  `Queue::write_buffer`, `write_buffer_with`, `write_texture` and
  `mapped_at_creation` goes back to a pool on the `Device` once the GPU is done
  with it, instead of being destroyed. Sizes round up to a power of two between
  256 bytes and 1 MiB; larger ones are not kept, and the pool holds at most
  8 MiB. Other backends allocate staging buffers out of larger blocks and do
  not use the pool.
- **`wgpu-core`, `write_buffer_with` views start zeroed**, on every backend.
  Neither a pooled buffer nor a new one carved out of recycled memory is zero
  by itself, so the parts a caller left unwritten could upload old data.

#### Deferred fork audit notes (dynamic cull mode & Metal Framebuffer Fetch)

- **Dynamic cull mode (`MTLRenderCommandEncoder::setCullMode` /
  `VK_EXT_extended_dynamic_state` / Vulkan 1.3 `vkCmdSetCullMode`)**:
  *Deferred.* Metal already calls `setCullMode` dynamically on pipeline bind
  (`wgpu-hal/src/metal/command.rs`), whereas DX12 bakes cull mode into
  immutable `ID3D12PipelineState` PSOs, so cross-platform renderers must still
  retain dual-cull PSOs for Windows DX12. Adding a cross-layer
  `RenderPass::set_cull_mode` API would touch `wgpu-types`, `wgpu-hal`,
  `wgpu-core` (including depth-stencil read-only validation against cull mode),
  and `wgpu` for minimal savings over a small cached PSO set.
- **Metal Framebuffer Fetch (`[[color(0)]]` fragment input)**: *Deferred.*
  `Features::TEXTURE_STORAGE_RASTERIZER_ORDER` (`raster_order_group(0)` on
  Metal) already provides a unified three-platform WGSL path eliminating render
  pass splits and backdrop copies. Adding a Metal-only naga + `wgpu-core`
  framebuffer-fetch extension is deferred unless Apple Silicon GPU profiling
  shows `raster_order_group(0)` storage-texture bandwidth is a top bottleneck.
