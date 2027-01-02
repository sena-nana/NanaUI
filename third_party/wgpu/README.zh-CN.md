# NanaUI 的 wgpu fork

[English](README.md)

这里是 wgpu 30.0.1 及其组成 crate（`wgpu`、`wgpu-core`、`wgpu-core-deps-*`、`wgpu-hal`、`wgpu-types`、`wgpu-naga-bridge`、`naga`、`naga-types`）发布出来的源码，由 `scripts/vendor-wgpu.py` 放进来。NanaUI 在这里修改它们：把从 naga IR 到各后端的这一段（着色器与管线缓存、后端输出）握在自己手里，同时保留 wgpu 的校验与资源追踪。

发布到 crates.io 时各包名加上 `nana-` 前缀（`nana-wgpu`、`nana-wgpu-core`、`nana-wgpu-hal`、`nana-wgpu-types`、`nana-wgpu-naga-bridge`、`nana-wgpu-core-deps-*`、`nana-naga`、`nana-naga-types`），版本为 `30.0.1-nana.1`，`[lib] name` 仍保持 `wgpu`、`naga` 等不变，内部以路径 + 版本号互相依赖，从而无需 `[patch.crates-io]` 即可直接发布与使用：

- **每个依赖图里只有这一份 wgpu。** `scripts/check-engine-boundary.py` 会拒绝未加前缀的上游 `wgpu`/`naga` 以及 `third_party/wgpu` 之外的副本。
- **只用 NanaUI 的应用什么都不用做。** 通过 crates.io 或 git 依赖 `nana-ui` 就会自动带上 `nana-wgpu`，无需 `[patch.crates-io]`；通过 `nana_gpu::wgpu`（feature `wgpu-interop`）使用 wgpu，不要直接依赖上游 `wgpu`。

## 修改 fork

- 公开的 `wgpu::` 接口尽量只增不改；不兼容的改动放在 `wgpu-core` / `wgpu-hal` 内部和新接口上。
- 每一处公开接口的改动都记在下面的"与上游的差异"里。
- 改动 naga 的 HLSL 输出，或 `wgpu-hal` 的 DX12 后端编译着色器的方式时，必须重新生成 `nana-ui` 里 `scene_paint::precompiled` 的预编译 DXIL：它的 wgpu 版本检查看不到 fork 的改动。
- 这些目录不在工作区成员里：它们自己的测试和 dev-dependencies 不在这里构建。每个清单末尾都有一个空的 `[workspace]`（由 `scripts/vendor-wgpu.py` 加上），让 cargo 把每个库当作独立的工作区根，不再往上找。少了它，在嵌套于另一个 NanaUI 检出里的检出（`.claude/worktrees/` 下的 agent worktree）中，`cargo fmt --all` 会失败：外层工作区认领了这个库，却没把它列为成员。`cargo fmt --all` 也会检查这些库；它们符合 rustfmt，fork 的改动也要保持如此。
- 每项 fork 改动的测试写在 `third_party/wgpu-fork-tests`（工作区成员，`cargo test --workspace` 会跑它）：
  - `dx12_cache_format` 直接把 `wgpu-hal/src/dx12/pipeline_cache.rs` 编译进来，该模块自带的单元测试也在这里跑，所有系统都跑；
  - `pipeline_cache` 通过 `wgpu` 接口测试 DX12 缓存、`set_default_pipeline_cache` 与 `PipelineCache::pipelines_built`；
  - `surface_reconfigure`（Windows）在另一个线程提交的同时，对一个小窗口的 surface 在 DX12 与 Vulkan 上反复重配置；
  - `vulkan_present_tracking`（Windows）在 Vulkan 上、带着在途帧反复缩放窗口，适配器支持的每种 present 跟踪方式各跑一遍，并请求校验层；后端记下任何错误即失败。没有 `VK_LAYER_KHRONOS_validation` 时只检查驱动自己的消息；设 `NANA_REQUIRE_VULKAN_VALIDATION=1` 则缺少校验层就失败；
  - `timed_poll` 在 DX12 与 Vulkan 上让零超时的等待与其他线程的 poll、提交竞争几秒；
  - `device_lost_poll` 不重置 GPU 就让设备丢失（Vulkan 用 hal 的测试专用 `simulate_device_lost`，DX12 用 `ID3D12Device5::RemoveDevice`），检查 poll 报 `PollError::DeviceLost`、丢失回调只调一次、挂起的回调都有结果；
  - `rasterizer_ordered_storage` 在所有系统上检查 naga 对 `rasterizer_ordered` 存储纹理的 WGSL/HLSL/SPIR-V/MSL 处理，并在 DX12、Vulkan（及 Apple 平台上的 Metal）上运行校验与高竞争重叠混合顺序测试；
  - `vulkan_buffer_from_raw` 测试 `wgpu_hal::vulkan::Device::buffer_from_raw` 的 `BufferMemory::Dedicated`（计算着色器写入 + 回读 + HAL 计数器核对）与 `BufferMemory::External`（`drop_callback` 调用）。
  - `encoding_overhead` 检查下文 Metal 编码的省法不会显露出来：空命令缓冲、两次派发之间的重新绑定和复用的暂存缓冲，在机器上有的每个后端上运行。

  没有适配器时 GPU 测试会跳过；用 `NANA_REQUIRE_WGPU_FORK_TESTS` 列出后端（`dx12,vulkan`；`1` 表示全部），这些后端的测试就改为失败。Windows CI 设的是 `dx12`，运行机上只有它。这些测试里的 GPU 负载要小且有上限。

## 升级到新的上游版本

1. 运行 `python scripts/vendor-wgpu.py <版本>` 并提交。
2. 重新应用 fork 的改动：`git diff <上一次放入的提交> <最后一个 fork 提交> -- third_party/wgpu`。
3. 更新根 `Cargo.toml` 里的版本。

## 与上游的差异

### Surface 重配置只等这个 surface 的工作

`Surface::configure`（窗口缩放）不再等整个设备空闲。上游会先等所有队列提交完成，等待期间另一个线程提交就以 `ConfigureSurfaceError::GpuWaitTimeout` 失败，所以应用只好让所有队列工作与缩放串行。fork 只等仍在使用这个 surface 交换链图像的工作；校验不变（仍持有已获取的输出时报 `PreviousOutputExists`）。

- **`wgpu-core`**：每个 `Surface` 记下最后一次用到它纹理的提交序号（提交时盖章）。`configure_surface` 先取走 presentation，使等待期间不能再获取新纹理，然后只等这个序号，而不是 `wait_indefinitely`。期间其他线程的提交不再被等待，也不再让 configure 失败。`TextureInner::Surface` 多了 `last_submission` 字段（`wgpu-core` 的公开枚举；`wgpu` 不暴露它）。
- **`wgpu-hal` DX12**：队列在每次 `Present` 之后立即 signal 一个围栏；`configure` / `unconfigure` 在 `ResizeBuffers` / 释放前只等这个值，不再排空整个队列（设备上的 present 队列 idler 已删除）。
- **`wgpu-hal` Vulkan**：`configure` 不再调用 `vkDeviceWaitIdle`。旧交换链作为 `oldSwapchain` 传入后已退役，确知它的 present 都已完成后才销毁。怎样确知取决于适配器支持什么，依次为：
  - **Present 围栏**（`VK_EXT_swapchain_maintenance1`，否则 `VK_KHR_swapchain_maintenance1`，并需要对应的 `VK_*_surface_maintenance1` 实例扩展和 `swapchainMaintenance1` 特性）：每次 present 都带一个 `VkSwapchainPresentFenceInfoEXT` 围栏，按扩展的定义，它在该次 present 的信号量和图像可以释放时 signal。旧交换链若在 `configure` 时围栏都已 signal 就当场释放，否则在之后某次 acquire 时检查到 signal 再释放（轮询，不阻塞）。`unconfigure` 改为等这些围栏（最多 100 ms），不再等设备空闲。优先用 EXT，因为 ash 0.38 的结构体用的是它的名字，校验层也按它检查挂上的结构体。
  - **Present wait**（`VK_KHR_present_id` + `VK_KHR_present_wait`）：每次 present 都带一个 id。`vkWaitForPresentKHR` 不能用于已退役的交换链，所以 `configure` 先最多等 100 ms，等旧交换链最后一次 present 显示出来，然后当场释放。60 Hz 的 FIFO 交换链上，每次 configure 约多花两个刷新间隔；超时则该交换链退回下面的启发式。
  - **两者都没有（启发式）**：旧交换链保留到绘制其后继交换链的某次提交完成为止（在下一次 acquire 时非阻塞检查）。这次提交排在旧交换链最后一次 present 之后，但 Vulkan 并不保证那时 present 已完成；这是一个时序假设，与上游依赖设备空闲的做法类似。

  实例在可用时启用 `VK_KHR_get_surface_capabilities2` 与 `VK_*_surface_maintenance1`。环境变量 `NANA_WGPU_VULKAN_PRESENT_TRACKING`（`fence`、`wait` 或 `none`）在打开设备时读取，用来限制选择，让测试能分别跑每条路径。没有 present 围栏时，`unconfigure` 与销毁仍未释放的退役交换链仍等待设备空闲。
- **Metal、GLES**：它们的 `configure` 本来不等待，只受 `wgpu-core` 改动影响。

`wgpu` 的接口没有变化。`ConfigureSurfaceError::GpuWaitTimeout` 仍保留，在等待本身超时时返回。

### DX12 上的着色器与管线缓存

- **`wgpu::Device::set_default_pipeline_cache(Option<&PipelineCache>)`**（新增）。
  以 `cache: None` 创建的管线改用设备的默认缓存。设备只弱引用它（`PipelineCache`
  本身持有设备），应用留着句柄它才生效。别的设备的缓存是校验错误；没有缓存的后端忽略这个调用。
  背后是 `wgpu-core` 的 `Device::set_default_pipeline_cache` /
  `Global::device_set_default_pipeline_cache` 与锁等级 `DEVICE_DEFAULT_PIPELINE_CACHE`；
  dispatch trait 上的方法带空的默认实现，自定义后端照样编译。
- **DX12 上的 `Features::PIPELINE_CACHE`。** `wgpu-hal` 的 DX12 `PipelineCache`
  存放编译好的着色器字节码（DXC 的 DXIL、FXC 的 DXBC），键是 naga 写出的 HLSL、入口点、
  目标 profile 与编译选项的 128 位哈希。缓存里有的阶段不再经过编译器；编译出来的阶段加进去
  （设备内存缓存里已有的也加）。`create_pipeline_cache` 带 `data` 时载入，`PipelineCache::get_data`
  导出（格式见 `wgpu-hal/src/dx12/pipeline_cache.rs`：逐条校验和，连续 8 次保存未用到的条目丢弃）。
  字节码与适配器无关，所以 `wgpu-core` 的头部在 DX12 上用固定的适配器键，校验键写的是编译器
  （种类、版本和 DXC 提交）：缓存字节可以换适配器使用，不能换编译器。不缓存 PSO
  （`ID3D12PipelineLibrary`），驱动自有缓存。

- **`wgpu::PipelineCache::pipelines_built() -> Option<u64>`**（新增）。经过这个缓存创建的管线数，
  无论是描述符里指名的还是作为设备默认缓存；命中缓存的也算。自上次 `get_data` 以来计数不变，
  就说明不可能新增了条目，宿主可以不取数据、不保存。`wgpu-core` 在它的 `PipelineCache`
  上放一个原子计数，渲染或计算管线用它创建成功后加一，并提供
  `Global::pipeline_cache_pipelines_built`；dispatch trait 上的方法默认返回 `None`，
  自定义后端与 WebGPU 后端照样编译。

### 带超时的 poll 与别的线程的 poll 竞争时报超时

`Device::poll` 的 `Wait` 超时后先读围栏，再整理队列。若这期间 GPU 完成、另一个线程的 poll 把所有提交都整理掉了，队列为空，而这次 poll 读到的围栏值仍低于它等待的序号。上游断言这不可能发生（"If the queue is empty, the current submission index … should be at least the wait submission index …"）并 panic。fork 在 `wgpu-core` 的 `Device::maintain` 里只有读到的围栏达到等待序号时才返回 `QueueEmpty`，否则报 `Err(PollError::Timeout)`，也就是它自己那次等待的结果。`wgpu` 的接口没有变化。

### 设备丢失是 poll 的错误，不再 panic

上游的 `wgpu::Device::poll` 在后端等围栏或读围栏报设备丢失时 panic（"Error in Device::poll: Parent device is lost"），Vulkan 在 TDR 或驱动重置后返回 `VK_ERROR_DEVICE_LOST` 就是这样。DX12 上被移除的设备围栏读出 `u64::MAX`，被当成"工作全部完成"：poll 成功，丢失无人察觉。

- **`wgpu::PollError::DeviceLost`**（新增变体；对 `PollError` 做穷尽匹配的代码需要改）。设备在这次 poll 中或之前丢失时 `Device::poll` 返回它，之后每次 poll 都再返回它。
- **`wgpu-core`**：`Device::maintain` 在等围栏或读围栏失败时不再立即返回。`Device::handle_hal_error` 已把设备标为无效并调用设备丢失回调（只一次，原因为 `DeviceLostReason::Unknown`）；随后这次 poll 把所有提交当作已完成，`on_submitted_work_done` 与 `map_async` 的回调都会执行（映射以错误结束，或映射到丢失设备的内存上），"无效且队列为空"的路径释放设备的资源，最后报告丢失。`WaitIdleError::to_poll_error` 把 `DeviceError::Lost` 与 `OutOfMemory`（两者在这里都会让设备丢失）映射为 `PollError::DeviceLost`。丢失设备上的提交本来就会被拒绝，不会 panic。
- **`wgpu-hal` DX12**：围栏读出 `u64::MAX` 时查 `GetDeviceRemovedReason`；设备已被移除则 `get_fence_value` 与 `wait` 返回 `DeviceError::Lost`。
- **`wgpu-hal` Vulkan**：`vulkan::Device::simulate_device_lost()`（`#[doc(hidden)]`，仅供测试）先等设备空闲，之后等围栏、读围栏与队列提交都返回 `DeviceError::Lost`，测试不必真的重置就能走到这条路径。

### 片元着色器中的光栅化顺序存储纹理

片元着色器可以按图元光栅化顺序对当前像素执行读取、修改和写回，而不必拆分渲染通道或拷贝快照（用于可编程混合、顺序敏感合成与背景保存/恢复）。

- **`wgpu::Features::TEXTURE_STORAGE_RASTERIZER_ORDER`**（新增原生特性，名称解析为 `"wgpu-texture-storage-rasterizer-order"`）。在以下平台暴露：
  - **DX12**：同时满足 `ROVsSupported`、`TypedUAVLoadAdditionalFormats` 与 Shader Model 5.1+；
  - **Vulkan**：`VK_EXT_fragment_shader_interlock` 提供 `fragmentShaderPixelInterlock` 且支持 `fragmentStoresAndAtomics`（请求该特性时启用对应扩展与特性位）；
  - **Metal**：同时满足 `areRasterOrderGroupsSupported`、`fragment_rw_storage`、`MTLReadWriteTextureTier::Tier2` 与 MSL 2.0+。
- **`wgpu::StorageTextureAccess::RasterizerOrdered`**（新增变体；对 `StorageTextureAccess` 做穷尽匹配的代码需要改）。`wgpu-core` 校验要求已启用 `Features::TEXTURE_STORAGE_RASTERIZER_ORDER`、绑定组布局条目的可见性不含非 `FRAGMENT` 阶段，并直接按适配器的硬件 `STORAGE_READ_WRITE` 能力校验纹理格式（因此 `Rgba8Unorm` 与 `Rgba16Float` 无需额外开启 `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`），资源状态按 `TextureUses::STORAGE_READ_WRITE` 追踪。
- **`naga`**：新增 `StorageAccess::ORDERED` 与 `Capabilities::TEXTURE_STORAGE_RASTERIZER_ORDER`，WGSL 访问模式写为 `rasterizer_ordered`（如 `var dst: texture_storage_2d<rgba16float, rasterizer_ordered>;`，隐含 `LOAD | STORE`）。拒绝用于存储缓冲区、立方体维度、原子访问以及非片元入口点（含经辅助函数间接引用）。后端输出：
  - **HLSL**：片元入口点输出 `RasterizerOrderedTexture*`（Shader Model 5.1+），从同一 WGSL 模块编译非片元阶段时省略有序存储全局变量及辅助函数；未使用 `rasterizer_ordered` 的着色器 HLSL 输出完全不变。
  - **SPIR-V**：为有序存储图像变量添加 `Coherent` 修饰，声明 `Capability::FragmentShaderPixelInterlockEXT`、`SPV_EXT_fragment_shader_interlock` 与 `ExecutionMode::PixelInterlockOrderedEXT`，并用外层单基本块包装函数以一对 `OpBeginInvocationInterlockEXT` / `OpEndInvocationInterlockEXT` 包裹片元入口调用，保证结构化控制流内的提前 `return` 合法。
  - **MSL**：在片元入口点的纹理绑定属性内追加 `, raster_order_group(0)`（`[[texture(N), raster_order_group(0)]]`，MSL 2.0+）。

### 无 `wgpu-core/wgsl` 特性时创建设备

上游 `wgpu-core` 即使在未启用 `wgsl` 特性编译时，仍会依据 `InstanceFlags` 开启间接调用校验和自动时间戳归一化，随后在 `IndirectValidation::new` 与 `TimestampNormalizer::new` 内因无法在运行时解析内置 WGSL 而 panic。

- **`wgpu-core`**：`Device::new` 以 `cfg!(feature = "wgsl")` 门控 `enable_indirect_validation`，`TimestampNormalizer::new` 在 `!cfg!(feature = "wgsl")` 时提前返回 `Ok(Self { state: None })`。仅启用 `wgpu/naga-ir` 而不启用 `wgpu/wgsl` 的构建无需关闭默认 `InstanceFlags` 即可创建设备；`wgpu::` 公共 API 无变化。
- **`wgpu` 清单**：移除 `[target.'cfg(not(target_arch = "wasm32"))'.dependencies.wgpu-core]` 中无条件启用的 `"wgsl"`，使原生目标在 `default-features = false` 且未显式请求 `wgpu/wgsl` 时真正省略 `wgpu-core/wgsl` 与 `naga/wgsl-in`（`default` 仍包含 `"wgsl"`）。

### Metal MSL 透传与 `naga-translation` 特性门控

NanaUI 在 Apple 平台上通过 `Device::create_shader_module_passthrough` 直接加载预生成的 Metal Shading Language，使默认 Apple 构建不再包含运行时 Naga WGSL/IR 转译逻辑。

- **`wgt::PassthroughShaderEntryPoint::metal_sized_bindings`**（新增字段 `Cow<'a, [(u32, u32, u32)]>`，表示 `(group, binding, array_index)`，并实现 `Default`；对未使用 `..Default::default()` 的结构体字面量属于破坏性变更）。将无界数组存储缓冲区的长度绑定信息（`sized_bindings`）经 `ShaderInput::Msl` 与 `wgpu_hal::metal::PassthroughShader` 传入 Metal 渲染/计算管线的阶段信息中。
- **`wgpu-hal` Metal**：`ShaderInput::Msl` 编译包裹在 `autoreleasepool` 中，若源码首行包含 `// language: metal<maj>.<min>` 则解析语言版本（上限钳位到 `private_caps.msl_version`，否则回退到 `private_caps.msl_version`）并设置 `MTLCompileOptions::setLanguageVersion` 与 `setPreserveInvariance(true)`；`load_shader` 与 `create_compute_pipeline` 统一使用 `.get(...).unwrap_or(...)` 安全读取透传表。在启用 `naga-translation` 且打开 `wgpu_hal::metal::stage_meta` `debug` 日志时，`load_shader` 输出转译后入口名、工作组大小、尺寸绑定与完整 MSL 源码供离线采集。为了让签入的预编译着色器即使在更新的 Apple OS（macOS 15/26+）上重新生成也仍锚定 NanaUI 的 Metal 3.0 最低基线（macOS 13.0+ / iOS 16.0+），`wgpu_hal::metal::Device` 在不改公开 `wgpu::` API 的前提下增加了两个内部 HAL 辅助方法：`Device::msl_version(&self) -> (u8, u8)` 供运行时在较旧 OS 上明确拒绝预编译 MSL 3.0 阶段；`Device::set_precompile_msl_lang_version(Option<(u8, u8)>)`，并在 `load_shader` 的 `naga-translation` 路径上支持可选的 `NANA_WGPU_MSL_LANG_VERSION="3.0"` 环境变量，把 `naga::back::msl::Options::lang_version` 与 `MTLCompileOptions::setLanguageVersion` 固定到这个版本。
- **`wgpu-core`**：`Device::create_shader_module_passthrough` 在 Metal 与 DX12 后端免除对 `Features::PASSTHROUGH_SHADERS` 的要求，使通过 `wgpu-interop` 以默认特性创建的外部 Metal/DX12 设备也能使用预编译 MSL/DXIL。
- **`naga-translation` 特性**（在 `wgpu-hal`、`wgpu-core`、`wgpu` 中新增，由 `wgsl`、`spirv`、`glsl`、`replay` 与 `naga-ir` 自动启用）：门控运行时的 `ShaderModuleSource::Naga` 与 `Device::create_shader_module` 转译路径，并将 `naga/hlsl-out-if-target-windows` 与 `naga/msl-out-if-target-apple` 移至该特性下（不再由 `dx12`/`metal` 无条件开启），使仅开启 `metal` 或 `dx12` 的无运行时编译器构建彻底省略 Naga 校验与后端代码生成。

### DX12 透传、特性裁剪与运行时内存优化

- **`wgpu` 清单**：将 `renderdoc` 从原生 `wgpu-core` 依赖的无条件特性移为可选 `renderdoc` 特性（`default` 中保留以兼容上游），移除可选 `naga` 依赖中无条件开启的 `termcolor`，并为 `log` 启用 `release_max_level_warn` 以在 release/dist 构建中裁剪 `info!`/`debug!`/`trace!` 格式化代码。
- **`wgpu-hal` DX12（`Device::supports_dxil_sm6`）**：新增内部 HAL 辅助方法，独立于实例配置的 HLSL 编译器直接报告底层 D3D12 设备是否支持 Shader Model 6.0+（与 `metal::Device::msl_version` 对应）。
- **`wgpu-hal` DX12 惰性编译器与无转译模式**：未开启 `naga-translation` 时使用 `CompilerContainer::Disabled`，不加载任何编译器 DLL；开启 `naga-translation` 且选用 `Dx12Compiler::Fxc` 时改为经 `OnceCell` 在首次 FXC 编译时按需加载 `d3dcompiler_47.dll`，全预编译 DXIL 路径不再映射该 DLL。
- **`wgpu-hal` DX12 `SamplerHeap` 上限**：将全局着色器可见采样器堆上限从 `64 * 1024` 钳位到 `D3D12_MAX_SHADER_VISIBLE_SAMPLER_HEAP_SIZE`（`2048`），与根签名中 `NumDescriptors = 2048` 的采样器表一致，避免在支持 Options19 的 GPU 与 WARP 上分配不可达描述符。
- **`wgpu-hal` DX12 `Device::shader_cache`**：改用 128 位 `ShaderKey` 哈希作键（不再在内存中复制保存完整 HLSL 源码），存在已挂接 `PipelineCache` 时不再重复缓存字节码，并将未挂接缓存时的淘汰上限从 200（保留 100）收紧为 64（保留 32）。

### DX12 `FLIP_SEQUENTIAL` 后缓冲保留与 `Present1` 脏矩形呈现

允许只重绘局部变化区域的宿主窗口在保留的后缓冲上使用 `LoadOp::Load` 增量渲染，并通过 DXGI `IDXGISwapChain3::Present1` 提交脏矩形给 DWM 合成。

- **`wgpu::SurfaceTexture::buffer_index(&self) -> Option<u32>`** 与
  **`wgpu::SurfaceTexture::preserved(&self) -> bool`**（增量新增）：返回当前获取的后缓冲索引，以及该缓冲在当前交换链配置下是否已包含上一轮呈现后的保留像素。
- **`wgpu::Queue::present_with_damage(&self, SurfaceTexture, &[[u32; 4]])`**（增量新增）：携带物理像素脏矩形 `[x, y, width, height]` 提交呈现；在不支持局部呈现的后端（以及 DX12 建链/缩放后的首次呈现、或 `PresentMode::Immediate` 撕裂模式下）自动回退到完整呈现。
- **`wgpu-hal` DX12**：将 DXGI 交换链配置为 `DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL`，跨建链/`ResizeBuffers` 追踪每个后缓冲的初始化状态，并在符合 DXGI 规则时使用裁剪后的 `RECT` 调用 `Present1`。
- **`wgpu-core`**：对 `preserved == true` 的后缓冲跳过初次全屏清零标记（`init = !ast.preserved`），避免 `LoadOp::Load` 触发隐式全屏清屏。

### 不等待地询问 DX12 surface 有没有空位

`Surface::get_current_texture` 最多等 DXGI 的帧延迟信号一秒，还要供给其他输出的生产端会被它拖住。

- **`wgpu_hal::dx12::Surface::reserve_frame_latency(&self, Duration)`**（新增，经 `Surface::as_hal` 使用）：在给定时间内取走信号并记住，下一次取帧不再等待；还不能开始新帧时返回 `false`。从不预留的调用方取帧行为不变。测试：`fork_surface::dx12_frame_latency`。

### Vulkan `Device::buffer_from_raw` 与原始缓冲内存计数修复

对齐 `vulkan::Device::texture_from_raw` 以及 DX12/Metal/GLES 的 `Device::buffer_from_raw`，使 Linux Vulkan 宿主可直接接管外部专用内存的 `vk::Buffer`（消除字节型共享槽如 NDI UYVA 导出中每帧多余的 GPU 内部拷贝）。

- **`wgpu-hal` Vulkan**：增量新增 `wgpu_hal::vulkan::BufferMemory`（`Dedicated` / `External`）、`wgpu_hal::vulkan::Device::buffer_from_raw` 与 `pub use ash;`（保持现有 `Buffer::from_raw*` 构造不变）。
- **`wgpu-hal` Vulkan（`destroy_buffer`）**：修复上游计数下溢缺陷——销毁 `BufferMemoryBacking::VulkanMemory` 原始缓冲时原本会从 `counters.buffer_memory` 减去其大小，但 `add_raw_buffer` 从未加过该值（对齐 `destroy_texture` 对 `TextureMemory::Dedicated` 的处理）。

### Metal 上更省的逐帧编码

每帧都绘制的应用，每帧都要付出 wgpu 的记账开销。以下改动不改公开 API，也不影响结果。

- **`wgpu-hal` Metal，命令缓冲用到才创建**：`begin_encoding` 不再创建 `MTLCommandBuffer`，由第一个编码器或调试组创建。`wgpu-core` 会在每个通道、每次提交和每次呈现前后各开一个命令缓冲放屏障，而 Metal 没有屏障要录，于是它们大多是空的，却照样被创建、提交和等待完成。结束时什么都没编码的命令缓冲由 `submit` 跳过，围栏挂在最后一个有内容的命令缓冲上（一个都没有时像空提交那样另建一个）。队列配额（`MAX_COMMAND_BUFFERS`）仍在 `begin_encoding` 检查，空命令缓冲在结束时归还名额。`CommandEncoder::raw_command_buffer` 在录制中会创建命令缓冲，`as_hal_mut` 的使用者感觉不到差别。
- **`wgpu-hal` Metal，重复绑定**：每个通道记住各槽位上的缓冲与偏移、纹理和采样器。再次绑定同一资源不再调用驱动；只有偏移变化的缓冲只更新偏移。
- **`wgpu-core`，Metal 上复用暂存缓冲**：`Queue::write_buffer`、`write_buffer_with`、`write_texture` 与 `mapped_at_creation` 背后的暂存缓冲在 GPU 用完后回到 `Device` 上的池里，不再销毁。大小向上取到 256 字节至 1 MiB 之间的 2 的幂，更大的不保留，池最多持有 8 MiB。其他后端从大块内存里切分暂存缓冲，不使用这个池。
- **`wgpu-core`，`write_buffer_with` 的视图一开始就是零**，所有后端都如此。池里的缓冲和从回收内存里新切出的缓冲本身都不保证是零，调用方没写到的部分曾可能把旧数据传上去。

#### 暂缓的 fork 审计结论（动态剔除模式与 Metal Framebuffer Fetch）

- **动态剔除模式（`MTLRenderCommandEncoder::setCullMode` / `VK_EXT_extended_dynamic_state` / Vulkan 1.3 `vkCmdSetCullMode`）**：*暂缓*。Metal 在绑定管线时本就动态调用 `setCullMode`（`wgpu-hal/src/metal/command.rs`），但 DX12 将剔除模式固化在不可变 `ID3D12PipelineState` PSO 中，跨平台渲染器仍须为 Windows DX12 保留两份剔除 PSO。引入跨层 `RenderPass::set_cull_mode` 需要修改 `wgpu-types`、`wgpu-hal`、`wgpu-core`（含深度模板只读性与剔除模式的耦合校验）与 `wgpu`，相对极少数已缓存 PSO 的收益过低。
- **Metal Framebuffer Fetch（片元输入 `[[color(0)]]`）**：*暂缓*。`Features::TEXTURE_STORAGE_RASTERIZER_ORDER`（Metal 上为 `raster_order_group(0)`）已提供三平台统一的 WGSL 路径，可直接消除渲染通道拆分与背景拷贝。引入仅限 Metal 的 naga + `wgpu-core` 扩展与独立着色器变体维护成本较高，仅在 Apple Silicon 实机性能分析确认 `raster_order_group(0)` 存储纹理带宽成为主要瓶颈后再考虑。
