# 实时画面与 GPU 集成合同

本文规定 NanaUI 的宿主 GPU 上下文（`GpuContext` / `FrameContext` / `GpuTexture`）、实时纹理挂载（`HostTexture` / `GpuTextureView`）、同 pass 直写（`GpuView`）、跨线程最新帧交换（`FrameExchange`）以及按图离屏生产（`SceneResourceProducer`）的完整技术合同。

关于无窗口的保留输出、目标规划与多消费方（如 Spout / 录屏器）路径，请参见 [窗口外输出（ExternalSurface）](/reference/output)；本文所述的 `GpuContext`、`FrameContext` 与 `GpuTexture` 同样是该输出边界的唯一设备、提交与资源所有者。

```mermaid
flowchart TD
  Host["宿主：Window / Surface / FrameContext"] --> Gpu["GpuContext<br/>唯一 Device / Queue、代际、能力"]
  Gpu --> Frame["FrameContext<br/>编码、预算、提交或丢弃"]
  Frame --> UI["SceneWgpuPainter<br/>按文档顺序录制 UI"]
  Frame --> Producer["SceneResourceProducer<br/>按图离屏生产"]
  Producer --> Slot["HostTextureRegistry<br/>handle · generation · version"]
  Slot --> UI
  Exchange["FrameExchange / FrameBinding"] --> Slot
  UI --> Surface["当前目标 Surface"]
  Producer --> Surface
```

## 后端选择、GPU 策略与 HDR 呈现

### 1. Native RHI 决策门（Issue #186）与 WGPU 后端自选

Issue #186 的评估结论为 **NO-GO**：WGPU 仍是 NanaUI 的唯一正式图形后端，正式路径保持 `Logical GPU ABI -> WgpuBackend -> wgpu`（详见 [Issue #186 交付记录](https://github.com/sena-nana/NanaUI/tree/docs-archive/archive/docs-notes/consumer-upgrade-2026-09-25-issue186.md)）。

框架 crate 不会越俎代庖地替应用锁死图形后端：workspace 的 `wgpu` 默认只开启 `std` 与 `parking_lot`；`nana-ui` 的 `default` 特性为空，单独开启 `gpu` 时仅启用当前平台的主图形后端（Apple 为 `metal`、Windows 为 `dx12`、Unix 为 `vulkan`，并在非 Apple、非 Windows 平台开启 `wgpu/naga-ir`），而 `wgpu-backends`（包含在 `full` 中）则会打开跨平台全部标准后端（DX12 / Vulkan / GLES / Metal）。如果需要进一步按应用需要裁剪后端，可以在应用自己的 `wgpu` 依赖上显式列出所需后端——`nana-ui-renderer::surface_bootstrap`（`SurfaceBootstrap`）与 `nana-ui-host-desktop::hosted_context` 只会在实际编入的后端中选择适配器。`surface_bootstrap` 在构建共享设备时通过 `MemoryHints::Manual` 将 GPU 子分配块约束在 `4..=8 MiB`（对应 `4..=4 MiB` 宿主块；超过 `8 MiB` 的纹理或缓冲自动走独立分配），并将 `max_non_sampler_bindings` 上限收紧到 `16_384`（DX12 HAL 采样器描述符堆亦按规范上限钳制到 `2048`）。DX12 下着色器编译器（`dxcompiler.dll` vs FXC）的选择规则见 [两阶段启动 · DX12 着色器编译器](/reference/startup#dx12-着色器编译器)。

内置着色器以编译期 `const` FNV-1a 散列标识（`program!` / `program_joined!` / `program_concat!`），按目标平台走三条离线预编译路径：
- **Apple 平台（macOS / iOS Metal，未启用 `runtime-wgsl`）**：离线预编译为按入口裁剪的 Metal Shading Language（MSL），并经 `flate2` zlib 压缩为单个归档（`msl_precompiled/stages.msl.zz`）。`Program::pipeline` 在建管线时临时解压、通过 `wgpu::Device::create_shader_module_passthrough` 注册阶段并立即释放临时缓冲，因此 CPU 堆上常驻 `0 B` 未压缩 MSL 与 `0 B` `naga` IR（默认 Apple `gpu` / `hosted` 依赖图不含 `naga`）。
- **Windows 平台（DX12，未启用 `runtime-wgsl`）**：全部 17 个内置着色器家族离线预编译为 SM 6.0 DXIL 并按 zlib 压缩进 `stages.dxil.zz`（16 个核心家族）与按 `charts` 特性隔离的 `stages_charts.dxil.zz`（`CHART` 家族）。构建管线时通过 `precompiled::ArchiveScope` 惰性解压并经 `create_shader_module_passthrough` 直接注册（`wgpu-core` 对 `Backend::Dx12` 豁免 `Features::PASSTHROUGH_SHADERS`，改由 `wgpu::hal::dx12::Device::supports_dxil_sm6` 校验硬件 SM 6.0 能力）；未启用 `runtime-wgsl` 时依赖图不包含 `wgpu/naga-ir`、`naga/hlsl-out` 或 `naga`，也不加载 `d3dcompiler_47.dll`。
- **其余非 Apple / 非 Windows 后端（Linux / Android Vulkan）**：离线预编译为按入口裁剪（entry-point-cut）、compact 且逐 stage 经 zlib 压缩的 `naga::Module` IR，运行时解压后直接经 `wgpu::ShaderSource::Naga`（`wgpu/naga-ir`）提交。

在未开启 `runtime-wgsl`（或 `full`）的 `gpu` / `hosted` 构建中，依赖图不包含 `wgpu/wgsl`、`naga/wgsl-in` 与 `naga/wgsl-out`，非测试构建亦省去内置着色器 WGSL 原文；需要运行期解析用户自定义 WGSL（`MaterialProgram`）时按需启用 `nana-ui/runtime-wgsl`（或 `full`）。

### 适配器选择

宿主只在能呈现主窗口的适配器中选择，选择在启动线程完成，设备丢失后的替换设备按同一规则重选：

- 应用经 `StartupOptions::with_adapter(GpuAdapterChoice)` 指定。`Matching(GpuAdapterId)` 按 vendor／device id 匹配，同型号多卡再比 PCI 总线地址，任一方没有总线地址时比名称；该卡不在、不能呈现主窗口或建不出设备时退回自动选择，不算启动失败。
- `Automatic`（默认）在 `WGPU_ADAPTER_NAME` 未指定特定适配器时，先跳过不具备可渲染表面格式（`RENDER_ATTACHMENT`）的适配器，再按完整能力层级优先选择具备 `DownlevelFlags::VIEW_FORMATS` 的硬件图形后端（Vulkan / Metal / DX12），避免回落到缺少视图格式或格式支持残缺的软件／GLES 适配器，同层级内仍遵循 `WGPU_POWER_PREF` 排序。若无任何适配器能提供可渲染表面格式，则返回显式 `HostedGpuError::Adapter` 并记录 `gpu.adapter.incompatible`。
- 程序在 `RuntimeProgramContext::gpu_adapters()` 读到本次设备创建时的 `GpuAdapterSelection`：可呈现主窗口的适配器（枚举顺序）、实际所用的一块，以及所指定的卡是否被跳过（`requested_missing`）。没有替宿主选择设备的上下文（headless、staged、嵌入式注入）返回空列表或只含注入设备一项。设置界面应读这份值，不再自行枚举适配器。
- 运行中不切换适配器：应用保存新的选择，下次启动生效。
- `GpuCapabilities` 记录 `supports_view_formats()`、`supports_rgba16_float_render()` 与 `supports_rgba32_float_render()`；`GpuFeatureSet` / `GpuCapability` 同步暴露设备已启用的可选平台能力（`rasterizer_ordered_storage` / `RasterizerOrderedStorage`、`shader_f16` / `ShaderF16`、`subgroup` / `Subgroup`、`resource_arrays` / `ResourceArrays`、`non_uniform_indexing` / `NonUniformIndexing`）。宿主在适配器提供时按最佳努力请求这些可选特性，并支持通过环境变量 `NANA_WGPU_DISABLE_FEATURES`（逗号分隔：`rov`、`f16`、`subgroup`、`bindless`、`non_uniform_indexing`、`all`）逐项关闭以做 A/B 对比或驱动规避而不影响设备创建。`SceneWgpuPainter::try_new(gpu, format)` 即 `ScenePresentationProfile::sdr(format)`：在任何目标上都呈现 sRGB（非 sRGB 格式的目标在边界做一次传递函数）；要让非 sRGB 目标原样收到线性字节（按线性值比对的回读、自己编码的消费方），显式传 `ScenePresentationProfile::raw_linear(format)`。`GpuContext::supports_render_format` / `supports_blendable_format` 与 `SceneWgpuPainter::try_new_with_presentation` 在创建目标与管线前校验可渲染、可混合与可过滤格式能力：若请求升格的 `RGBA16_FLOAT` 工作目标不受设备支持，回落到可渲染的直写目标格式并记录 `gpu.format.fallback`；若目标格式本身不可渲染，返回 `ScenePaintError::UnsupportedFormat` 而不在后端校验里 panic。`NativeImportPool` 等需要跨格式视图（`view_formats`）的路径同样在 `supports_view_formats()` 为假时显式拒绝。

### 2. 统一 GPU 策略（Issue #184）

`GpuContext::policy()` 按设备代际（`DeviceGeneration`）维护共享的管线注册表（pipeline registry）与工作计数。`SceneWgpuPainter` 的静态管线通过它跨窗口复用底层 WGPU 对象；`GpuWorkSink` 将缓冲上传与重分配统一记入设备统计（`GpuPolicyStats`：含 `upload_bytes`、`upload_writes`、`upload_copies`、`upload_flushes`、`upload_ring_allocations`、`upload_ring_waits`、`frame_slot_waits`、`frame_slot_stalls` 等），公开边界始终保持为纯 `nana-gpu` 类型。

### 3. HDR 显示信息与色彩空间合同（Issue #279 / #283）

窗口通过 `WindowDescriptor::presentation_policy`（移动端为 `SurfaceOptions::presentation_policy`）声明 `SurfacePresentationPolicy`（`Auto`、`Sdr`、`WideGamut`、`Hdr`、`HdrPq`、`HdrHlg`）。Surface 的广色域与 HDR 能力由 `SurfaceCapabilities::format_capabilities` 决定，而 `wgpu::Surface::display_hdr_info` 返回的是当前显示器的运行时建议值（仅用于调节最终的色调映射 tone-map：Apple EDR 提供相对 headroom，Windows 提供峰值亮度与 SDR 参考白 nit 值，缺失仅代表未知而非 SDR，不能单凭它决定是否开启 HDR Surface）：

- **事件驱动刷新**：宿主在创建 Surface、设备恢复以及窗口移动、缩放、resize、重新聚焦（`Focused(true)`，捕获后台期间系统 HDR 开关变化）等事件中重新协商 `ResolvedSurfaceProfile` 并缓存更新 `DisplayHdrInfo`（稳态帧不轮询操作系统，Metal 查询始终在事件线程执行）。能力变化时重配交换链；仅元数据变化时只更新呈现 uniform，不重建 Runtime 或 Scene 状态。已协商为 HDR 的表面在平台未提供实时元数据时使用保守默认 headroom（`16.0`），SDR 表面固定使用 `1.0`；SDR 参考白缺省按 `80 nit` scRGB 约定处理。嵌入式宿主收到系统显示通知时，可在窗口线程调用 `EmbeddedRuntime::refresh_display_hdr_info()`（或 `HostedGpuContext` 的同名方法，同时覆盖 profile 重解析与元数据刷新）。
- **线性 scRGB 工作空间与按需 fp16 提升**：`SceneWgpuPainter` 的内部合成工作空间统一为**预乘线性 scRGB（premultiplied linear scRGB）**。在 8 位 sRGB SDR 表面上，纯 sRGB 场景保持 8 位 sRGB 工作目标（4 B/px，不额外分配半精度浮点附件或编译第二套管线）；当场景、`clear_color` 携带广色域（线性 scRGB `< 0`）或 HDR（`> 1`）颜色、绑定 `RGBA16_FLOAT` `HostTexture`，或 `WideGamut` / `Hdr` 请求回退到 SDR 表面时，当前帧自动提升到 `RGBA16_FLOAT` 工作目标并经呈现着色器完成色域压缩与高光滚降，避免硬件按通道 `[0, 1]` 截断造成色相偏移。图表标记（`ScenePrimitiveKind::Chart`）由折线、面积、形状三条解析式抗锯齿管线绘制（边缘为 1 设备像素过渡，不依赖 MSAA），顶点与样式数组按 revision 常驻于目标 GPU 缓冲，首次遇到图表时才惰性编译管线。
- **跨线程与离屏导出的色彩元数据**：`FrameExchange` 仅按字节复制纹素而不做色彩空间转换。生产端需要跨线程传递色彩空间时，应在提交里附带 `FrameColorMetadata`（`copy_from(&texture, FrameCommit::new(epoch).with_color_metadata(metadata))`）（声明原色 primaries、传递函数 transfer 与 alpha 语义），消费端从 `FrameLease::color_metadata()` 或 `FrameBinding::color_metadata()` 读取（旧 `copy_from` 标记为 `Unknown`，消费端严禁将其静默假定为 sRGB）。`FrameBinding` 默认只直接接收全范围 sRGB 或 80-nit 线性 scRGB；已声明的 P3、PQ、HLG、有限范围或非预乘 alpha 帧会留在收件箱中不被误采样，需由生产端先行转换或由自定义消费端处理。
- **`nana-ui-devtools::offscreen` 快照边界**：固定使用 `BGRA8_UNORM_SRGB`。导出 PNG 应使用 `readback_image` / `paint_image` 返回的 `SnapshotImage` 并调用 `into_png_srgb` 或 `write_png_with_metadata`（自动完成预乘 sRGB 到直通 alpha sRGB 的转换并写入 PNG sRGB 块）。

### 4. 帧上传环（UploadRing）、帧槽（Frame Slots）与缓存

- **批量合并上传（`UploadRing`）**：渲染器不散乱调用 `queue.write_buffer` / `write_texture`，而是通过 `GpuWorkSink` 将写入追加到当前 `FrameContext` 的上传批。调用 `FrameContext::submit` 时，设备待落地批（含帧外写入与此前被丢弃帧的写入）与本帧上传批通过一次 `memcpy` 拷入 `UploadRing`（最小块 `256 KiB`、池上限 `16 MiB`）的一个映射块，合并为单个上传命令缓冲并在同一次 `queue.submit` 中排在渲染命令之前落地，从而消除每次小写入在 WGPU 内部的 staging 分配（文本字形块仍走 encoder 内按录制位置的 `copy_buffer_to_buffer`，以保证单次提交前同一目标多次绘制各自看到正确的字形，见 #224；同一帧内第二个及之后的 paint 写入的字形图集区域同样按录制位置拷贝，见下文“同帧多目标的图集顺序”，计入 `upload_bytes` 但不计入 `upload_writes` / `upload_copies`）。空闲或连续 `60` 次小额（`<= 256 KiB`）提交后，超预算大块与多余池块/CPU 备用批自动衰减释放（也可通过 `GpuContext::trim_staging_memory()` 显式裁剪），最多只保留一个 `256 KiB` 稳态块。
- **有界帧槽（Frame Slots）**：每个宿主帧（`begin_frame` / `try_begin_frame`）在录制期占用一个帧槽（discard 立即归还，submit 在 GPU 完成回调中归还；生产者帧不占帧槽，见“提交预算”）。槽满时 `begin_frame` 对最早已提交的帧做一次有界等待，等到即释放该槽；`try_begin_frame` 则在槽满时立即返回 `None`。窗口呈现路径使用 `try_begin_frame`，且**必须在拿到帧槽之后才调用 `get_current_texture`**（拿不到槽时先非阻塞 `poll` 一次，仍满则直接跳过本帧，让已上屏的缓冲继续留在屏幕上，避免透明交换链取走缓冲后等待导致整窗空白）。
- **代际化缓存与 URL 纹理共享**：管线与资源布局注册表采用按 `DeviceGeneration` 隔离的 `StampedCache`（满时线性淘汰最久未用的 1/8，并在锁外并行编译管线）。`SceneWgpuPainter` 持有唯一的 `UrlTextureCache`，供 Quad 背景、`border-image` 与 HostTexture 遮罩共享（最多并发拉取 4 个 HTTP 资源，闲置上限 256 项 / `64 MiB`，连续 120 个绘制帧未引用后自动释放；栅格图解码上限 `4096 px` / `64 MiB`，SVG 上限 `2048 px`）。当 GPU 设备重建使 `DeviceGeneration` 推进时，`UrlTextureCache::rebind_device(generation)` 会丢弃旧代 GPU 视图并保留源描述，对 `Failed` / 缺失条目的自动恢复与本地修改显式失效钩子（`SceneWgpuPainter::invalidate_local_url` / `UrlTextureCache::invalidate_local_url`）在下一帧重新上传（无 HTTP/SVG/图像解码器时分别通过 `resource.fetch_unavailable` / `resource.fetch_failed` / `resource.image_codec_unavailable` 显式诊断，见 #151）。
- **跨 profile 共享 painter 核心**：headless `PresentationDriver` 的不兼容输出组共用一个 `SceneWgpuPainter`。与 profile 无关的部分只存一份：文本引擎、shape / raster 缓存与字形图集、`UrlTextureCache` 与 motion 资源；图标图集属于目标状态，每个绘制过的 `RenderTargetId` 各一份（另有 painter 自身默认目标的一份）。每个工作格式（及其 URL 源编码）保留一份管线集（quad、mesh、图标与文本程序、HostTexture、backdrop、chart），切换 profile 时换入，首次使用时构建。URL 纹理按 egress 与源编码（sRGB 或 legacy 线性直写）分桶，两种编码互不覆盖。每个目标终身只用一个 profile；共享图集为任一 profile 淘汰或搬移字形都会推进 placement epoch，使其他目标保留的 `PreparedBatch` 重建。窗口宿主仍按 profile 各持有 painter。
- **同帧多目标的图集顺序**：一个 `FrameContext` 的上传批在提交时整体排在该帧所有 pass 之前，而字形图集被该 painter 绘制的所有目标共享。因此同一帧内第二个及之后的 paint 把字形区域改为在该帧 encoder 的录制位置上 `copy_buffer_to_texture`，排在此前已录制的 pass 之后，后一组淘汰、复用或 compact 前一组的字形矩形时，前一组仍采样自己的字形。首个 paint 仍走上传批，单目标帧成本不变。窗口与它的同 profile 输出在一帧内共用 painter 时同样适用。这些拷贝随帧的 encoder 存在：帧被丢弃时它们没有落地，painter 在下一次绘制前让图集忘掉全部字形位置，各目标重新放置并重建批次。一个 painter 同一时刻只向一个帧录制：宿主提交或丢弃当前帧之后再向下一帧绘制，乱序提交的两个帧会让一帧的图集写入落在另一帧的 pass 之下。
- **同帧多场景的 motion 顺序**：motion 的描述符、keyframe 和时钟缓冲也由 painter 共享。同帧第二个及之后的 paint 只将变化的数据按 encoder 录制位置上传，避免后一个场景覆盖前一个场景的动画；首个 paint 继续使用帧上传批，相同 motion 数据不重复上传。按序拷贝记入上传字节，不增加提交或 CPU 等待；丢帧通过同一共享资源账本使 motion 的 CPU 上传缓存失效，下一帧重新上传。此规则同时覆盖默认目标与指定 `target_id` 的 `SceneWgpuPainter::paint` 调用。
- **painter 的常驻行缓冲（`RetainedBuffer` / `RotatedBuffer`）**：quad 的实例、fragment 表、paint 头、stop 池与 vec4 行池、icon 的实例、fragment 表、颜色表与 motion 表、mesh 的描边实例、clip 头 / polygon 池、共享 transform 表与 motion 表、path 的渐变头 / space 池 / stop 池 / 实例、text 的 presentation、presentation polygon 池与 fx、motion 的描述符与 keyframe，这 23 张"每帧重填、只写差异"的表都由 `scene_paint::retained_buffer` 里的同一套实现持有：一份本帧的行、一份缓冲里已有的行、缓冲本身及其容量策略（下限、松弛、缩容窗口各族用参数表达，行为保持各自原样）。`SolidInstance` 从 204 B 降到 120 B，clip（矩形、逆变换与圆角）与样式（边框颜色、边框宽度、阴影颜色）各占一行 48 B 的 `QuadFragmentRow`，在同一张 fragment 表（一个 binding）里分别去重，实例只保存这两个行号与几何字段（顶点属性 14→11 个）：边框各不相同的 quad 仍共享一行 clip，clip 各不相同的 quad 仍共享一行样式。100 个 clip 与样式都相同的 quad 从 20,400 B 降到 12,096 B（12,000 B 实例 + 96 B），减少 40.7%；100 个共享 clip、边框各不相同的 quad 为 16,848 B；clip 与样式都独特时每个 quad 为 120+48+48=216 B。quad 的去重表用 `scene_paint::row_hash` 的折叠乘法哈希，不用 SipHash；命中时仍比较整行。`GpuQuadPaint` 保留 192 B 固定头；gradient stop 以 5 个 `f32`（20 B）、mask stop 以 2 个 `f32`（8 B）放进独立 stop 池，polygon 顶点与 presentation mask 各自最多 4 行 `vec4<f32>`（64 B），共享同一个可选 vec4 行池，`polygon_count` 低 4 位记顶点数、高位记行池起始行，`url_tex_index` 低 2 位保留 repeat、bit 2 标 presentation mask、高位也记行池起始行。普通 paint 从 544 B 降到 192 B，两点 gradient 为 232 B，两点 gradient+mask 为 248 B，普通 polygon clip 为 256 B，8+8 最大 stop 加 polygon clip 为 480 B，presentation mask 加普通 paint 为 256 B，均无最坏组合回归。10 个普通 quad 共用 plain paint 行，加 3 个独特两点 gradient 后的整批 paint 写入从 2,176 B 降到 888 B（4 个 192 B 头 + 120 B stops）。path 的渐变按同类 SoA 存储：`GpuGradient` 只保留 48 B 的固定头，stop 放进按 `offset + premultiplied RGBA` 排列的独立 `f32` 池，每个 stop 20 B；只有节点 `mask-image` 才额外写入 2 行 `vec4<f32>`（32 B）的 scene-to-gradient 映射，`mask_space` 记其起始行。普通两点 paint gradient 从 120 B 降到 88 B，pattern 从 80 B 降到 48 B，16-stop 渐变从 400 B 降到 368 B，mask 两点渐变仍为 120 B；40 个两点渐变的一次完整上传因此从 16,000 B 降到 3,520 B。mesh 的 clip 同样分表：`GpuClipHeader` 只保留 64 B 的矩形、逆变换与元数据，只有多边形 clip 才额外写入 64 B 的顶点行；100 个普通 clip 的一次完整上传从 12,800 B 降到 6,400 B，40 个普通 clip 加 1 个多边形 clip 的总存储为 2,688 B（原 5,248 B）。path 顶点与描边实例也做了同类提升：`GpuPathVertex` 从 44 B 降到 32 B，把颜色换成 `color_index`，顶点颜色按网格内不同值去重写入新的 `nana-ui.scene.mesh.colors` 表（16 B/行，binding 6，与顶点/索引 arena 同步压缩），网格首次放入时把每个顶点用哪一行记成连续区段，之后重写 arena 不再转换或查找颜色；整条路径统一颜色时顶点内存为 32N+16，对比 44N 在 N=3 为 132→112 B（-15.2%）、N=100 为 4,400→3,216 B（-26.9%），K 种颜色为 32N+16K，最坏每顶点都不同色为 48N（+9.1%）；路径实例仍为 64 B、单管线与同状态路径的 draw 合并都不变。`MeshInstance` 从 88 B 降到 56 B，把每段重复的 affine/motion 状态提升为两张按 range intern 的表：`triangle.transforms` 32 B/行（`abcd` 与 `ef_origin=[e,f,origin.x,origin.y]`，binding 7）与 `triangle.motions` 8 B/行（两个 motion id，binding 8），索引 0 是隐式 identity/无 motion 哨兵、不占行，opacity-only motion 同样忽略 origin；identity 描边 N 段从 88N 降到 56N（-36.4%），一条共享 transform 的 N 段变换描边为 56N+32（N=1 持平 88 B、N=2 176→144 B、N=8 704→480 B），唯一 motion 行再加 8 B（仅 N=1 且 transform 与 motion 都唯一时 88→96 B 为 +9.1% 最坏情形）。icon 把原先六个顶点重复携带的字段提升成每个图标一行 56 B 的 `IconInstance`（四角 32 B、UV 边界 16 B、`style_index` 4 B、motion index 4 B），clip rect / inverse / radius 去重进独立 48 B 的 `GpuIconFragment` 行，顶点颜色另存进按 bit-exact 去重的 16 B/行颜色表（binding 3）；`style_index` 低 16 位记 fragment index、高 16 位记 color index（staging 时各自 bit 15 作本地标记，索引上限 32768），只有动态图标才把 transform / opacity / clip motion 状态写入独立 48 B 的 `GpuIconMotion` 表并按 bit-exact 去重，vertex shader 按 `vertex_index` 选角并展开六个顶点；一个静态图标从 6×140=840 B 降到 56 B，500 个共享同一 clip 与颜色的静态图标单帧写入从 420,000 B 降到 28,064 B（实例 28,000 B + fragment 48 B + 颜色 16 B），减少 93.3%（较上一版 36,048 B 再降 22.1%）；每个图标颜色都独特时 56+16+48=120 B 与旧 72+48=120 B 持平，每个独特的动态 motion 行另计 48 B（共享色动态图标 56+48=104 B），同状态图标共享该行。对应的 CPU `FrameSlot` 去掉恒为 1 的 count 并展平 atlas key，行从 24 B 降到 16 B。text 的固定 `GlyphInstance` 行从 32 B 再降到 24 B；自身颜色不再使用平行的 `text.linear-colors` 表，而是写入 binding 5 的 `nana-ui.scene.text.glyph-colors`：前 `capacity` 个 `u32` 是每槽 packed sRGB，后接每槽 16 B 线性 scRGB 行。这张表按区段分配：文字都继承 run 颜色时只有 20 B 的最小绑定，出现第一个自身 sRGB 颜色才分配 packed 区（4 B/slot），出现第一个扩展线性色才再加线性区（16 B/slot，已有的 packed 区在 GPU 上拷过去），arena 换容量时收回不再使用的区段；CPU 侧的颜色行同样在第一次用到时才有。每槽因此为 24 B、28 B 或 44 B。继承 run 颜色的字形不上传颜色，自身 sRGB 颜色只写 1 个 word，扩展线性色写 4 个 word；同一段落内相隔不超过 64 个 word 的颜色合成一次 GPU 拷贝，间隙补零。text run 表（binding 1）只对 vertex 阶段可见：文字材质管线的 fragment 阶段正好用满默认的 8 个 storage buffer，表面材质也是，`a_text_material_fits_the_default_binding_limits` 与 `a_surface_material_fits_the_default_binding_limits` 守着这条上限。去重后的 `TextPresentationGpu` 行从 176 B 降到 112 B；只有 polygon clip 才把 4 行 `vec4<f32>`（64 B）写入 `text.presentation-polygons` 池，`polygon_count` 同样以低 4 位记顶点数、高位记池起始行，普通呈现为 112 B，polygon clip 最坏仍为 176 B。40 个普通呈现的一次完整上传因此从 7,040 B 降到 4,480 B。这套实现有两种驱动方式，各用一个类型表示，不能混用：`RetainedBuffer`（其中 20 张）是 `begin_frame` 后 `upload`，上传后把本帧的行记成已有的行（逐字节比较只做一遍，`upload` 返回写了多少字节，0 即没有变化）；`RotatedBuffer`（text 的三张，包着一个 `RetainedBuffer`）是 `rotate_frame` 后 `send`，下一帧开始时把两份 CPU 行交换，不为记住它们而拷贝。只有真正发出去的一帧才会成为下一帧的比较基线：一帧在上传前被放弃（painter 中途返回错误），缓冲与对它的认识都停在上一次发送；`invalidate()` 之后的下一次发送一定整表重写，中间隔着轮换也一样。缓冲被换掉时生成号前进，引用它的绑定组据此重建：quad 的图片绑定组在重建处比较 paint 缓冲的生成号，换表时连同 fallback 一起丢弃。目标上按图片建立的绑定（quad 的 URL 图片、mesh 的 pattern、host texture 的 URL 蒙版）只有 `TargetResources::invalidate_image_bindings` 一个失效入口，图片发布与文档 egress 改变都走它。
- **painter 资源计数**：`SceneWgpuPainter::text_glyph_counters()` 报告字形图集、raster 缓存与字形上传；`resource_counters()`（`ScenePainterResourceCounters`）报告图标图集个数与字节、URL 纹理个数、已上传 GPU 字节（含全部 mip，不含驱动填充）、待上传 CPU 字节与进行中的加载。headless 宿主经 `PresentationDriver::text_glyph_counters()` / `painter_resource_counters()` 读取共享 painter 的同一组数字。均为 painter 分配的纹素字节，不是驱动显存。
- **统一单采样管线与目标附件复用**：所有内置绘制家族（`Quad`、`Mesh`/`Path`、`Icon`、`Text`、`Chart`、`HostTexture`、`Backdrop`）统一走单采样（`sample_count = 1`）有序管线配合解析抗锯齿，不再分配 4x MSAA 附件或维护双轨管线变体。同尺寸、同格式、同 presentation profile 下持续复用线性颜色目标、绑定与组缓存；缩放时按新尺寸重建目标纹理，但命中设备管线缓存时不重复创建着色器模块或管线布局。
- **统一 `SceneWgpuPainter::paint` 请求/结果边界**：公开绘制入口统一为 `SceneWgpuPainter::paint(&mut self, request: PaintRequest<'_>) -> Result<PaintOutcome, ScenePaintError>`。调用方以 `PaintRequest::new(scene, frame, target, viewport)` 起步，按需链式追加 `.target_id(...)` / `.maybe_target_id(...)`、`.options(...)`、`.host_textures(...)` / `.maybe_host_textures(...)`、`.gpu_renderers(...)` / `.maybe_gpu_renderers(...)`，并直接从返回值 `PaintOutcome { used_partial_damage, used_cached_dest, used_direct_routing }` 获取本帧的局部脏区、静止目标复用与直写路由结果（取代旧的 `paint_with_options` / `paint_target` / `paint_target_with_options` 与隐式侧信道查询 `last_frame_used_partial_damage()`）。宿主呈现路径走 crate 内部的 `paint_onto`，由 `RecordedPresentation::painted` 带回 `TargetPainted`（本帧写了目标的哪一部分、目标现在显示什么），不在绘制后反向回调 painter 同步纹理修订号。
- **统一局部脏区与清屏融合（`UiScene` + `HostTexture` + `BaseClearAction`）**：`UiScene` 为每个场景流分配独立 `scene_stream_id` 并维护 32 条环形脏区历史（`DamageHistory`）（`damage_revision()` / `damage_since(after_stream, after_rev)`），在 `apply_delta*` 中保守采集节点/子树变更前后的世界空间包围盒，并在 root/主题/效果/滚动/重排/sticky 几何/无界/投影/滤镜组变更时保守回落为 `None`。`nana-ui-renderer` 的单一脏区权威（`scene_paint/damage.rs`）将 `UiScene::damage_since`（加 1px AA 安全边距）与 `HostTextureRegistry::slot_damage_since` 合并，经顶层 `Backdrop` 不动点传播（并入 `dest_rect ∪ sample_rect`，防止旧帧后景层渗入模糊核）与统一 `< 75%` 面积及命令/组资格检查后驱动 `Retained` 与 `Direct` 局部重绘：非保留目标上的连续小脏区 UI 更新保持 `Retained`（仅重绘脏区进 `dest.color` 后整幅 blit），避免抖动退化为全帧 `Direct`；保留交换链上若第 N 帧新增/移动的 `Backdrop` 使脏区超出调用方 `options.damage`，则 fail-closed 回退为全帧并报告 `used_partial_damage = false`。根 pass 初始清屏统一收口为 `BaseClearAction`（`Clear` / `FoldFirstQuad` / `ReplaceWithFirstHostTexture`）：当首条命令是覆盖活动区域（采用保守内接 `ceil`/`floor` 像素覆盖）的纯色不透明无边无圆角 `Quad` 时直接折叠进硬件 `LoadOp::Clear` 或局部 `DestPipelines::draw_clear_rect`（`blit.wgsl::fs_solid_clear`）并跳过该 `Quad` draw；轴对齐全覆盖 `HostTexture` 则走 `ReplaceWithFirstHostTexture` 省略清屏。
- **单一帧身份、表面游标与批次特征**：painter 的各个缓存（静止 dest 复用、批次复用、保留像素作增量基底）共用一个帧身份 `FrameKey`（目标配置 `TargetConfig` 加场景版本 `SceneVersion`），不再各自逐字段比较。每个缓存只问两种关系之一：`same_content`（内容相同，命令和成品像素可以直接复用）、`same_stream`（同一场景流，保留的像素可以作增量重绘的基底）。painter 自有资源的版本（URL 纹理、字形图集的放置）在构建批次的过程中会前进，所以作为 `ResourceVersion` 在比较处现读，不随帧身份冻结。凡是保留着像素的表面，不论是 painter 自己的 dest 还是宿主交回来的保留型 backbuffer，都用同一个东西描述：画上去的那一帧的 `SurfaceCursor`（帧身份、当时的 `ResourceVersion`、绘制开始时每个宿主纹理槽位的脏区版本、目标的像素世系 lineage、呈现参数）。「这块表面离当前帧差多少」只有一个问法 `damage::delta_since`：场景自己的脏区历史（`UiScene::damage_since`）并上各槽位的脏区历史（`HostTextureRegistry::slot_damage_since`），再沿当前批次的 `Backdrop` 传播。它在同一次绘制里、对着要画这一帧的那份批次求值（刚建好的批次；dest 已经是这一帧时用保留下来的批次，没有保留就整帧），所以没有绘制前的预查询，也没有要在绘制时复核的缓存答案。没有任何东西按表面累积：三帧前画的 backbuffer 和上一帧画的 dest 只是游标不同。宿主的 `WindowBackbuffers` 因此只是按缓冲编号存放游标的架子，外加屏幕上那一帧的游标：取到保留了内容的缓冲时把它的游标交给 `paint_onto`，呈现后存回 painter 返回的游标（`TargetPainted::cursor`）。painter 报告的已写矩形（`TargetPainted::damage`）说的是这块缓冲相对它自己那一帧缺什么，带脏矩形呈现要说的是新帧相对屏幕上那一帧变了什么；只有屏幕上那一帧的游标也通向新帧（`SurfaceCursor::leads_to`）时前者才盖得住后者，才用它呈现，否则整帧呈现。图片重载、材质或 fetch host 变化、目标因丢帧被回滚重建，这些没有脏区可以描述的事一律换一个 lineage，此前发出的游标随之全部失效；GPU 上有东西在动的帧不产生游标。公开的 `ScenePaintOptions::damage` 仍留给自己算矩形的调用方，语义不变，两者都给时以它为准。路由和局部重绘要用的显示列表事实（有没有外部像素、`Backdrop`、读背景的混合，能否按 scissor 局部重绘，文字之前的前缀分界，组外的 `Backdrop` 列表，各条 `HostTexture` 命令的位置）在批次构建完成时一次导出为 `BatchTraits`，随批次保存；复用批次的帧直接读结果，刷新宿主纹理绑定、收集槽位脏区都只访问这些位置，不再遍历命令。帧计划本身是几个各管一件事的决定依次求值：保留基底（没有 / 文字前缀 / 整帧加增量，两种基底互斥：前缀只在逐字形呈现推动文字时保留，整帧只在 GPU 上没有东西在动时可作基底）、绘制去向（直接画到目标还是画进 dest）、dest 的准备与前缀用法、局部重绘范围、根 pass 的起始像素。
- **只看变了的图元**：重建批次时，painter 按 `DrawStamp`（见 [Runtime 与 Scene](runtime-scene.md)）判断图元是否和上一帧一样，只对变了的图元重新取绘制数据、重算指纹，其余沿用上一帧的指纹去匹配保留的桶。可见操作还是同一批时，它直接用 `UiScene::draws_changed` 给出的列表，只重建含有变化的桶。重建的桶如果仍用同样的命令画（同样的缓冲区范围、裁剪和墨迹范围，且不含文字），整份命令沿用上一帧的，不再重新拼接。自定义渲染器的节点和没有 stamp 的图元每帧都重新查看。调试构建会把沿用的指纹全部重算一遍并核对，不一致就 panic。
- **局部重绘只录碰到脏区的绘制**：每条命令带有它的墨迹范围。只重绘 dest 的一部分时，根层上与脏区不相交的绘制不录进 render pass。有 GPU 端运动（变换、逐字或图表动画）的帧里，墨迹可能已离开编码时的范围，因此照常全部录制。文字的墨迹横向取各行实际所到之处，不是整个文字盒，因此相邻格子里的短文字能并进同一次绘制；带逐字形动画、竖排、注音、着重号或行内对象的文字仍按整盒计。


### 5. 跨启动的着色器与管线缓存

设备带 `PIPELINE_CACHE`（宿主设备在适配器提供时都会请求）的每个 `GpuContext` 自有一个管线缓存，并通过 fork 的 `wgpu::Device::set_default_pipeline_cache` 设为设备默认缓存。所有不指名缓存创建的管线都经过它——各场景家族、表面与文字材质、图表程序，以及在原始设备上自建管线的渲染器。DX12 上它存放编译好的着色器字节码，缓存里有的阶段不再交给 DXC/FXC 编译 naga 写出的 HLSL；Vulkan 上它就是驱动的 `VkPipelineCache`。Metal 与 GL 没有（`pipeline_cache_key()` 为 `None`）。

预编译着色器与非 panic 失败路径：

- **三条内置预编译路径与 Apple 基线**：Windows DX12 使用 `scene_paint::precompiled`（覆盖全部 17 个内置着色器家族的 DXIL：`stages.dxil.zz` 含 16 个核心家族，`stages_charts.dxil.zz` 按 `charts` 特性加载；通过 `wgpu::hal::dx12::Device::supports_dxil_sm6()` 检查硬件 SM 6.0 支持，无需设备请求 `Features::PASSTHROUGH_SHADERS`）；Apple Metal 使用 `scene_paint::msl_precompiled`（单份压缩存档 `stages.msl.zz`，最低基线为 macOS 13.0+ / iOS 16.0+ 的 `MSL 3.0`；内置着色器不用 3.1 特性，`nana-packager` 默认的 `minimum_system_version = "14.0"` 是另一项打包默认值）；其余非 Apple / 非 Windows 平台使用自包含二进制 `NAGA1` 编解码（`scene_paint::naga_ir::codec`，不依赖 `bincode`）序列化的入口点裁剪 `naga_ir`。运行时若检测到 Metal 设备的 MSL 版本低于 `(3, 0)`，不会直接喂入 3.0 MSL；`wgpu_hal::metal::Device` 尊重源头声明 `// language: metal<maj>.<min>` 并以适配器能力上限封顶。
- **WARP 上的路径管线例外**：在启用 WGSL 回退（`runtime-wgsl` 或测试构建）时，DX12 软件适配器（WARP）不用路径填充的 DXIL，改由 FXC 编译——WARP 首次绘制翻译该 DXIL 要 27–45 秒，FXC 编译约 7 秒、首次绘制约 8 秒（GitHub Windows runner 实测）；未启用 WGSL 回退的构建则在 WARP 上直接使用 DXIL，避免无回退可走时报错 `ShaderUnavailable`。其他管线和有显卡的设备照常使用 DXIL。
- **惰性作用域共享解压（`ArchiveScope` + `ArchiveLease`）**：`msl_precompiled::archive_scope()` 创建零开销作用域，`lease_archive()` 通过 `Weak` 缓存让 `SceneWgpuPainter::try_new_with_presentation` / `try_build_pipeline_set` 并发建造工作线程仅在冷构建未命中时共享一次解压（热管线缓存命中时 `0` 次解压，计入 `gpu::MSL_ARCHIVE_DECOMPRESSIONS` / `gpu::MSL_ARCHIVE_DECOMPRESS_NS` / `gpu::MSL_ARCHIVE_DECOMPRESSED_BYTES`）；离开最外层 `ArchiveScope` 后释放强引用，稳态常驻未压缩 MSL 归零为 `0 B`。
- **错误作用域与 `try_new*`**：预编译模块/管线创建置于 `OutOfMemory` / `Internal` / `Validation` 错误作用域内；`Program::try_pipeline` 在启用 `runtime-wgsl`（或测试）时降级回 WGSL 并记录 `gpu::SHADER_PRECOMPILED_FALLBACK`，在无 WGSL 回退的构建中记录 `gpu::SHADER_BUILD_FAILED` 并返回 `Err(ScenePaintError::ShaderUnavailable)`（自定义 WGSL 材质被拒发出 `gpu.material.rejected`）。宿主与渲染驱动通过 `SceneWgpuPainter::try_new` / `try_new_with_presentation`（返回 `Result<Self, ScenePainterError>`）显式报告失败而非 panic；具体重新生成与新鲜度检查见 [启动、尺寸、帧与性能](startup.md)。

框架只交出、收回字节，放在哪里由宿主决定：

- `GpuContext::pipeline_cache_key()` 说明字节属于谁；`file_stem()` 为 `dx12`（字节码与适配器无关）或 `vulkan-<vendor>-<device>`。
- `load_pipeline_cache(&bytes)` 在建 painter 之前替换缓存；`pipeline_cache_data()` 返回要保存的字节。`restore_pipeline_cache` / `persist_pipeline_cache` 经由 `PipelineCacheStore`（`load` / `save`）做同样的事。
- 宿主应用用 `NanaApplicationBuilder::pipeline_cache(store)`（或 `StartupOptions::pipeline_cache`）交出存储：`nana-startup-gpu` 线程在 painter 编译前恢复、建完后保存。
- 之后编译的管线（材质、图表、按需建的家族）由 `PipelineCacheSaver` 保存：它在自己的线程上每 `PipelineCacheSaver::DEFAULT_INTERVAL`（10 s）看一次设备缓存经手的管线数（fork 的 `wgpu::PipelineCache::pipelines_built`），一批编译停下来之后（相邻两次计数相同）才保存，且只在缓存确实变长时保存（`GpuContext::persist_pipeline_cache_if_grown`）：命中缓存的管线和空闲都不写；空闲时一次检查只读一个计数。宿主正常退出时（`WindowManager` 析构，与存储的最终刷写同一处）再保存一次增长的部分。丢失的设备不保存。
- 设备丢失后，宿主在换上新设备、painter 与程序渲染器重建之前从同一存储恢复缓存（`switch_gpu`），所以 TDR 之后的重建与热启动一样跳过编译器；这次读取在事件线程上，和恢复本身阻塞等待新设备是同一段，不在帧路径上。没有用 `pipeline_cache(store)` 的宿主自己调用上面几个接口即可，`PipelineCacheSaver::spawn(&gpu, store, interval)` 也可直接使用。
- 保存的字节在 wgpu 自己的头部与校验键之外再包一层信封（魔数、键、长度、校验和），DX12 载荷逐条校验。不是缓存、属于别的键、被截断或损坏、或被后端拒绝的字节一律拒收（`PipelineCacheLoad::Refused`），设备照常编译，就像什么都没载入；不会产生后端校验错误。驱动更新会在 wgpu/驱动内部使 Vulkan 数据失效，DXC 更新经校验键使 DX12 数据失效，两者都静默重编。

#### 种子缓存取代预编译 DXIL 的设计说明

未实现，只是取舍。随包附带一份种子缓存，让首次启动也是热的，从而去掉 `crates/nana-ui-renderer/src/scene_paint/precompiled/` 里 passthrough 的 DXIL？DX12 缓存条目的键是 naga 写出的 HLSL、入口点、目标 profile（阶段与 shader model）和编译选项（`InstanceFlags::DEBUG`、去调试信息的 workaround、设备是否开了 `SHADER_F16`/`SHADER_I16`）的哈希，整份字节又由校验键绑定到编译器（种类、版本、DXC 提交）。种子要在用户机器上命中，这些量就都得在构建时定下来：

- **固定 shader model。** naga 本身支持 SM 6.0（`naga::back::hlsl::ShaderModel::V6_0`，预编译 DXIL 就是 `*_6_0`），不需要改 fork：wgpu 已有 `Dx12BackendOptions::force_shader_model`（`unsafe ForceShaderModelToken::with_shader_model`），wgpu-hal 取 `min(适配器上限, 指定值)`，指定 `V6_0` 后在每个能跑 DXIL 的适配器上都写 SM 6.0。代价在整台设备：需要更高 SM 的特性（`SHADER_F16` 要 6.2，网格着色器与光线查询要 6.5，64 位原子要 6.6）随之消失，应用经由 `shared_device_features` 请求的也一样；框架自己的管线不需要它们。这个指定只能在用 DXC 时设：FXC 没有上限，指定值会让它去编 SM 6.0，而 FXC 只到 5.1。另外调试与发布的选项不同，种子得按发布构建的标志生成。
- **随包附带 `dxcompiler.dll`。** wgpu 只加载这一个文件（`Dx12Compiler::DynamicDxc { dxc_path }`）。DXC v1.8.2502 的 x64 `dxcompiler.dll` 是 17 986 592 字节（约 17.2 MiB），而预编译的 21 个 DXIL 阶段加生成代码一共约 550 KB。种子只对生成它的那个 DLL 构建命中，应用自带别的 DXC 版本时整份被校验键丢弃。
- **FXC 回退。** FXC 的身份是固定的 `fxc d3dcompiler_47`，shader model 恒为 5.1，所以 FXC 种子反而在任何 Windows 上都能命中，什么都不用附带。但缓存键的文件名 `dx12` 对两种编译器相同，一份存储只能放一种字节，另一种被校验键拒收后整份重编；要覆盖两者就得随包附带两份种子，按设备实际拿到的编译器挑一份。预编译 DXIL 则在两种编译器下都以 passthrough 载入。
- **建议：保留预编译 DXIL，不做种子缓存，也不在框架层固定 shader model。** 预编译路径不依赖编译器、不需要 17 MB 的 DLL、不削减设备特性；运行期缓存已让第二次起的启动对其余管线（材质、图表、按需建的家族）也是热的。若以后确有首启需求，种子应作为应用层选项：已自带 DXC 的应用在自己的构建里用同一个 DLL、发布标志和 `force_shader_model = V6_0` 生成种子；或为不带 DXC 的应用只做一份 FXC 种子，覆盖预编译之外的框架家族——两者都先实测再定。

## 提交预算：不让应用拖垮桌面

设备只有一条队列，桌面合成器（Windows 上的 DWM）也排在同一块 GPU 后面。一个进程排进几秒的工作，整个桌面都会卡住；早期一个不限速的探针就这样冻住过整台机器。`GpuContext` 因此按**通道**（`FrameLane`）限制尚未完成的提交数：

| 通道 | 入口 | 上限 | 谁会等 |
| --- | --- | --- | --- |
| `Presentation` | `begin_frame` / `try_begin_frame` | 帧槽数（默认 3） | 只等自己通道最早的提交 |
| `Producer` | `begin_producer_frame` / `try_begin_producer_frame` | `GpuDeviceState::set_producer_submission_budget`，默认 **2** | 只等生产者通道最早的提交 |

- **生产者**（视频、模型、`CustomRenderNode` 背后的离屏工作、`FrameExchange` 的拷贝）使用 `begin_producer_frame`。它不占帧槽，所以生产者再忙也不会让窗口帧拿不到槽；预算满时 `begin_producer_frame` 阻塞到本通道最早的提交完成，`try_begin_producer_frame` 非阻塞 `poll` 一次后返回 `None`。`FrameContext::submit` 在取 `submission_order` 锁**之前**再按预算检查一次（并发录制的多个生产者也不会超额），所以等待永远不会挡住另一条通道的提交。`FrameExchange::copy_from` 已走生产者通道，预算满时返回 `CopyOutcome::PoolFull`。
- **宿主帧**由帧槽定节奏。帧槽全被未提交的录制占住时，帧会无槽运行（`gpu.frame_slots_exhausted`）；这些帧仍受同一上限约束，提交前等待本通道最早的提交，而不是无限堆积。
- 计数是保守的：一条提交只有在完成回调或一次等待证明它已完成后才离开，所以真实的队列深度不会超过统计值。`GpuPolicyStats` 报告 `producer_submission_waits`、`producer_submissions_peak` 与 `presentation_submission_waits`；指标 `gpu.submission_budget_waits` 计等待次数。
- 提交与呈现在同一把提交顺序锁里进行，一次阻塞的 `Present` 会拖住所有提交。诊断把等锁与锁内操作分开记录：`gpu.submit.{presentation,producer}.{lock_wait,queue}`、`gpu.present.{window,native}` 及各自的 `.lock_wait`（`native` 是 UI 之下的 `NativeSurface`：Windows 的合成视觉，或 macOS 的 Core Animation 图层）。
- Windows 上 `NativeSurface` 取帧不等合成器：交换链允许排队的帧都还没被取走时返回 `NativeSurfaceError::NoFrameRoom`，生产端跳过这一帧继续工作，`gpu.present.native.skipped` 计次数。连续 1 秒没有空位时，取帧退回普通的等待，避免取到又丢弃的帧耗尽信号后画面停住。macOS 没有这样的信号，取帧直接调用 `nextDrawable`；drawable 都在外面时最多约等一次刷新。
- 默认值 2：一条在执行、一条已备好，足以让生产者保持忙碌，又不会让它在合成器前排出多帧工作。每帧工作很轻、需要更多并行的生产者可以调高；单帧很重的生产者应保持 1–2。

**预算管不到的地方**（如实说明）：

- `wgpu-interop` 的裸 `queue.submit` 与 `GpuContext::flush_uploads` 不计入预算。逃生口按原样交出队列，调用方自己负责限速（最多 1–2 条在途，见 `AGENTS.md` 的 GPU 负载规则）。
- 队列深度管不住**单条**跑几秒的绘制或计算。Windows 在约 2 秒后触发 TDR 重置设备；单次等待超过 5 秒的提交会照常放行并上报 `gpu.submission_budget_overrun`，不会把提交线程永远挂住。设备丢失后等待立即结束，宿主按 `is_lost()` 换上新的 `GpuContext`。
- 设备丢失由 `poll` 报告，不再 panic：fork 的 `wgpu::Device::poll` 在后端报设备丢失时（Vulkan 的 `VK_ERROR_DEVICE_LOST`；DX12 上围栏读出 `u64::MAX` 且 `GetDeviceRemovedReason` 报设备已移除）返回 `PollError::DeviceLost`，同时把设备标为无效、只调用一次设备丢失回调，并把所有提交当作已完成，挂起的完成回调都会执行；之后每次 `poll` 都再报这个错误（见 `third_party/wgpu/README.zh-CN.md`）。框架内的 `poll` 与等待（帧槽等待、提交预算、`GpuContext::poll`、场景宿主与 `FrameExchange` 的 poll）都经 `GpuContext` 进行，遇到这个错误就把上下文标为丢失，即使上下文由 `from_wgpu` 接管、没有安装丢失回调；上传环自己的 poll 忽略它，交给上下文的下一次 poll。测试用 fork 的 Vulkan 测试钩子与 D3D12 的 `RemoveDevice`，没有真实的 TDR 验证。

```bash
cargo run -p nana-ui --example surface-resize-probe --features gpu,wgpu-interop --release -- --frame-context --load 4
```

`--load` 上限 16，`--resizes` 上限 200；不要同时运行两个 GPU 探针。

## 性能合同与历史实验

当前性能门禁、基准场景与复现方式见[资源预算](/reference/resource-budgets)与仓库 `perf/README.md`。本页只保留稳定合同，不再内嵌按日期累计的实验日志。

## 挂载宿主纹理（`HostTexture` + `GpuTextureView`）

着色器输出、预览视口、离屏渲染纹理与普通按钮一样，是界面树上占据布局、受裁剪、可命中的节点。首次接入请使用默认路径：把画面画到可采样纹理上，在树上挂载 `GpuTextureView`，并用同一个字符串槽位名在 `host_textures()` 中登记。

```bash
cargo run -p nana-ui --example hosted-gpu-demo --features hosted,bundled-fonts,wgpu-interop
```

`run_runtime` 会创建进程唯一的一份 `GpuContext`（附加窗口只新建 Surface 并共享该上下文；外部事件循环则通过 `EmbeddedRuntime` 与 `HostedGpuShared::from_device` 注入现有设备，切勿再次 `request_device`）。

宿主创建及恢复共享设备时，自动启用适配器支持的 BC／ASTC 纹理压缩能力，供内容生产端在同一设备上采样压缩纹理；这不会改变 UI 自身的纹理存储策略。不支持的能力不请求，生产端按设备实际能力选择格式或回退。外部注入设备和应用离屏宿主须在创建设备时自行请求所需的压缩能力。

:::api

```rust view
// 树上：和 Button 一样占布局
let preview = cx
    .mount_view_root(document_id, || view! {
        <Texture resource="preview" />
    })?
    .root::<GpuTextureView>();
```

```rust rust
// 树上：和 Button 一样占布局
let preview = cx
    .mount_view_root(document_id, || widget(GpuTextureView::new("preview")))?
    .root::<GpuTextureView>();
```

:::

在 `RuntimeProgram` 中登记并按帧更新该纹理槽：

```rust
// 1. initialize / rebuild_gpu：在宿主设备上创建纹理并登记槽位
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

// 2. flush 之前更新像素或替换纹理
fn prepare_window_frame(&mut self, id: WindowId, context: &RuntimeProgramContext<Self::Message>) {
    // 上传 CPU 像素：context.gpu().write_texture(&texture, region, &pixels, bytes_per_row)
    // 替换纹理对象或尺寸：host.replace_texture(&new_texture)；仅内容更新：host.invalidate()
    // 注意：切勿为了换纹理而去修改 Runtime 节点；窗口遮挡或 0 尺寸时仍可能调到这里，不可假定随后必有 present
}

// 3. present 之后才可释放上一帧被替换下的旧纹理
fn window_frame_presented(&mut self, _id: WindowId, _context: &RuntimeProgramContext<Self::Message>) {}

// 4. 设备丢失恢复：程序实例保留，仅在新的 context.gpu() 上重建 GPU 资源
fn rebuild_gpu(&mut self, context: &RuntimeProgramContext<Self::Message>) {}
```

- **槽位是唯一身份**：视图只记槽名（`TextureSlotName`），每帧绘制时按槽名取注册表里当前的绑定。`HostTexture::new` 自己分配 id；往同一个槽登记一个新句柄、`replace_texture` 换纹理对象（`generation` 递增）或 `invalidate` 刷新内容（`version` 递增），宿主都会重绘用到这个槽的窗口，不用改 Runtime 节点。设备重建时宿主先清空注册表，再调 `rebuild_gpu`；程序在新设备上重新登记即可。若 `HostTexture::device_generation()` 与当前 painter 的设备代际不符，整帧会以 `ScenePaintError::StaleHostTexture` 拒绝。
- **CPU 解码 RGBA8 图像快捷上传**：后台线程解码 PNG 等栅格图后，可直接调用 `HostTextureRegistry::upload_rgba8` / `upload_rgba8_with_stride`（或 `TextureSlot::upload_rgba8`、`ApplicationWindow::upload_rgba8_texture`、`RuntimeApplication::upload_rgba8_texture`，离屏/无头测试对应 `HeadlessHost::upload_rgba8_texture` 与 `OffscreenSnapshots::upload_rgba8_texture`）传入 `HostTextureRgba8Format`（`SrgbStraight` / `SrgbOpaque` / `LinearPremultiplied`）。当 `SrgbStraight` 全像素不透明时直接走 `RGBA8_UNORM_SRGB` + `Opaque`，存在半透明像素时在线性空间预乘后写入 `RGBA8_UNORM` + `Premultiplied`；设备代际、尺寸和格式一致时复用原 `GpuTexture` 原地写入并通知窗口重绘，否则重建并替换槽位。移除槽位统一使用 `remove` / `remove_host_texture`。
- **线性工作空间要求**：进入 Scene 的 `HostTexture` 采样结果必须处于预乘线性 scRGB 空间——普通不透明/直通 alpha 的 sRGB 图片可使用 `*_SRGB` 纹理格式交由硬件采样器解码；带半透明的预乘内容请使用线性 `UNORM` 或浮点格式，勿将 gamma 空间预乘字节误标为 `SRGB`。绑定 `RGBA16_FLOAT` 的 `HostTexture` 会自动将 SDR 工作目标提升至 `RGBA16_FLOAT` 以保留线性和广色域高光。
- **离屏 3D 视口接入要点**：在 `wgpu-interop` 下自建 4×MSAA `Rgba16Float` + `Depth32Float` 离屏渲染时，通过 `GpuContext::begin_producer_frame` 提交（避免消耗呈现帧槽），将单采样解析纹理（`RENDER_ATTACHMENT | TEXTURE_BINDING`）包装为 `GpuTexture::from_wgpu` 后登记到 `TextureSlot`（不透明背景用 `HostTextureAlphaMode::Opaque`，透明叠加用 `Premultiplied`）；第 0 帧尚未绘制前 `painted_extent` 为 `None`，回退至 `context.content_geometry().physical_size`；若需要 3D 轨道拖拽或射线拾取，请在 `GpuTextureView` 上显式开启 `.with_pointer_events(true)`（或 `.focusable(true)` / `.interactive(true)` 同时开启指针与键盘焦点），并使用 `GpuTextureView::texture_uv_at` 将命中点映射为 `[0, 1]^2` UV（完整参考见 `viewport-3d-demo` 与 `crates/nana-ui-viewport3d`）。
- **通用交互式宿主纹理表面（`HostSurface` / `host_surface`）**：对于任意需要接收指针、滚轮、键盘与文本/IME 输入的宿主渲染内容（如 3D 视口、无头 `WebSurface` 画面、远程桌面/VNC、视频/画布编辑器、模拟器），可直接挂载声明式组件 `host_surface(slot)`（底层仍走唯一 `"nana.host-texture"` 槽位与单一 `UiWorld -> UiScene` 路径）。点击时自动获得焦点，通过 `.texture_size(...)` 或 `.texture_size_fn(...)` 结合 `ContentFit` 与 `zoom` 计算 `[0, 1]^2` UV（留白黑边区域返回 `None`），并按标准输入路由发出类型化的 `HostSurfaceEvent`（`PointerDown` / `PointerUp` / `PointerMove` / `PointerLeave` / `Wheel` / `KeyDown` / `KeyUp` / `TextInput` / `CompositionUpdate` / `CompositionEnd`）；开启 `.capture_wheel(true)`（默认开启）可防止外层 `ScrollView` 抢占表面滚轮，`.accepts_text_input(bool)` 控制聚焦时是否启用宿主文本/IME 输入及其「接受文本输入」键上下文 `CONTEXT_SURFACE_INPUT`。

### GPU 合同与 wgpu 逃生口

#### 逻辑 GPU ABI（Issue #185）

普通渲染扩展可通过 `nana_gpu::ResourceTable` 声明 uniform / storage 缓冲、采样/存储纹理、采样器、动态切片与可选资源数组，并通过 `ShaderInterface` 绑定可移植 WGSL 与顶点/实例布局（`GpuContext::create_resource_layout` 与 `create_resource_group` 会在创建不透明句柄前校验 `DeviceGeneration`、usage、范围与可选能力，公开 API 不泄漏 `wgpu::BindGroupLayout`）：

| 核心合同类型 | 职责说明 |
| --- | --- |
| `GpuContext` | 进程唯一的 GPU 设备句柄：携带 `generation()`、`capabilities()`、粘性丢失状态 `is_lost()`，提供 `create_texture` / `write_texture` / `upload_rgba8_texture` / `update_rgba8_texture` / `begin_frame` |
| `FrameContext` | 单帧独占编码器：`submit()` 提交并返回 `GpuSubmission`；drop / `discard()` 立即作废并自动回滚 painter 登记在该帧上的保留目标状态 |
| `GpuTexture` / `GpuRenderTarget` | 携带 `DeviceGeneration` 的 2D 纹理与渲染目标（跨代际资源在入口即被拒绝） |
| `GpuTextureFormat` / `GpuTextureUsages` | 后端中立的不透明格式与用途标志 |

当自定义渲染器确实需要访问底层原生 WGPU 对象时，显式启用 `wgpu-interop` feature（提供 `GpuContext::from_wgpu` / `wgpu()`、`FrameContext::wgpu_encoder()`、`GpuTexture::from_wgpu` / `wgpu_view()`、`ScenePass::wgpu()` 等，交出的是合同背后的**同一个**设备与编码器）。框架内部 crate（`nana-ui-renderer`、`nana-ui-host-desktop`、`nana-ui`、`nana-frame-exchange`、`nana-ui-devtools`）则通过隐藏的 `nana_gpu::__framework` 访问后端，由 `scripts/check-engine-boundary.py` 在 CI 中强制把关。

::: tip 队列工作不需要提交守卫
NanaUI 的 wgpu fork 让 `Surface::configure`（窗口缩放）只等仍在使用该 surface 交换链图像的工作，不再等整个设备空闲，其他线程同时提交也不会让它以 `GpuWaitTimeout` 失败（见 `third_party/wgpu/README.md`）。`third_party/wgpu-fork-tests` 在 Windows 上验证这一点：另一个线程提交的同时，在 DX12 与 Vulkan 上反复重配置一个窗口的 surface。因此通过 `wgpu-interop` 直接调用裸 `queue.submit` / `write_texture` / `write_buffer` 时可以在任意线程进行，不必持锁；原先的 `lock_submission()` 守卫已移除。`GpuContext` 内部只保留 `submission_order` 互斥锁，让帧提交、上传批与 native-export 的 signal 按队列顺序排列。
:::

#### 原生纹理导出（`native-export`）

独立创建 WGPU 设备、且没有既有 device-lost callback 的外部生产端，使用 `GpuContext::from_wgpu_with_loss_tracking` 明确把 callback 交给同一 `GpuContext`；所有 clone 的 `is_lost()` / `lost_report()` 共享状态。原 `from_wgpu` 继续保留宿主 callback，不会自动替宿主观察丢失；已有宿主仍自行转发给 embedded runtime。OpenVR / Electron 参考生产端采用前者，避免声明检查 `is_lost()` 却从未安装通知。`controlled_device_loss` 集成测试实际调用 `device.destroy()`，验证 callback 所有权、粘性丢失与替换代际拒绝；这不代表硬件 driver reset 或外部 compositor 的恢复已实测。

在 Windows + DX12 设备上启用 `native-export` feature（对应能力位 `GpuCapability::NativeTextureExport`）后，`NativeExportPool` 可在宿主同一份设备上创建 3 张共享的 `BGRA8` 纹理与一把共享围栏并导出为 NT 句柄，供外部 D3D11 / Spout 消费方零 CPU 回读地跨 API 采样。完整围栏时序（`2k + 1` 就绪、`2k + 2` 释放）与消费方合同请见 [窗口外输出 · DX12 共享纹理](/reference/output#dx12-共享纹理native-export)。

## 跨线程最新帧交换（`FrameExchange` 与 `FrameBinding`）

当实时画面在独立线程上生产（如模型渲染、导播合成、视频解码）时，使用 `nana-frame-exchange` 的 `FrameExchange` 将完成的帧交给窗口，并在窗口侧用 `FrameBinding` 绑定到槽位（生产端仅需依赖 `nana-frame-exchange`）：

```rust
// 生产线程：每个节拍调用 poll，有新帧时录制并 copy_from
let mut exchange = FrameExchange::new(&gpu, frame_exchange::DEFAULT_CAPACITY, epoch, notify);
let inbox = exchange.inbox(); // 发送给 UI 线程

let mut frame = gpu.begin_producer_frame("producer");
scene.render(frame.wgpu_encoder()); // wgpu-interop
frame.submit();
match exchange.copy_from(&rendered, epoch) {
    CopyOutcome::Submitted => {}
    CopyOutcome::PoolFull => {} // 池满直接丢弃本帧，不阻塞等待
    CopyOutcome::EmptySource | CopyOutcome::IncompatibleSource | CopyOutcome::DeviceMismatch => {}
}
exchange.poll();

// UI 窗口线程
let mut binding = FrameBinding::new(
    context.gpu(),
    textures.slot("program"),
    HostTextureAlphaMode::Premultiplied,
);
// 在 prepare_window_frame 中调用：binding.prepare(Some(&inbox), |token| accept(token));
// 在 window_frame_presented 中调用：binding.presented(Some(&inbox), |token| accept(token));
```

- **GPU 内部复制与无锁交换**：`copy_from` 在纹理池内执行一次 `copy_texture_to_texture`（要求源纹理具备 `COPY_SRC`、单采样 2D、非深度格式）。若生产端直接渲染到池纹理上，可调用 `try_begin_write(width, height, format)` 借出 `WriteSlot`（带 `RENDER_TARGET | SAMPLED | COPY_SRC | COPY_DST`），在共享队列提交绘制后调用 `commit_write(slot, commit)` 完成零拷贝发布（丢弃未提交的 `WriteSlot` 会立即归还槽位；尺寸格式不变时复用槽位纹理对象）。单扇消费窗口建议分配 `3` 个槽位（在途写/复制、正在显示、已替换待 present），每增加一扇共享消费窗口多加 `2` 个槽位。
- **生产者事件唤醒与排空判断**：事件驱动的生产者线程可通过 `FrameExchange::set_producer_waker` 安装非阻塞唤醒回调（会在 GPU 拷贝/直写完成、消费端释放 `FrameLease` 以及归还槽位的 GPU 释放围栏完成时触发），并结合 `FrameExchange::has_pending_work` 判断是否仍有在途写/复制、未处理的归还租约或释放围栏；全部排空且无设备丢失即可回到无限期休眠，避免空闲高频轮询。
- **租约顺序与 Epoch 过滤**：`prepare` 换上新帧后，旧帧一直保留到 `presented` 才归还，生产端需等采样它的那次 UI 提交完成后才会复用该槽位。应用可通过 `set_epoch` 推进场景代次（立即隐藏收件箱中的旧代次帧；在新代次帧尚未发布且 `accept` 仍允许旧帧时，`FrameBinding` 会保持已显示的画面而不闪回透明空白）。

### 按资源时间取帧（Issue #303）

按呈现时间取样的节点（见 [Runtime 合同](runtime-scene.md#按呈现时间取样的资源-issue-303)）仍由宿主在 `prepare_window_frame` 里用 `FrameExchange` 交纹理。资源时间记在现有帧载荷上：载荷类型实现 `MediaTimestamp`（框架提供 `MediaFrame<T> { media_time, data }`，`f64` 也可直接用）。窗口侧用 `FrameBinding::prepare_media(inbox, accept, &request)` 代替 `prepare`：

- 只有载荷时间与 `request.media_time` 之差不超过文档帧间隔一半（`MediaSampleRequest::tolerance()`）的帧才会绑定。播放时这个间隔是显示间隔，按步长推进时是调用方给出的步长；没有单独的视频 fps，也不读节点私有的帧时长。
- `MediaSampleOutcome::Aligned` 表示当前画面就是请求的时刻。实时播放（`MediaPacing::Realtime`）没有对齐的帧时返回 `Repeated`，继续显示上一张已经对齐的纹理，迟到或超前的帧不会被画成另一个时间点；按步长推进（`Stepped`）时返回 `Unaligned`，调用方等待生产端再取，或明确失败，不得把这一帧当成该时刻呈现。等着的未对齐帧不会让 `presented` 反复要求重绘。
- 色彩合同不变：绑定处仍只接收全范围 sRGB 或 80-nit 线性 scRGB 的预乘帧，PQ、HLG 帧即使时间对齐也不会被当成 sRGB 绑定。
- `FrameBinding::set_poster(Some(texture))` 在槽还没有任何帧时显示 poster；一旦绑定过帧，映射停在端点或 `rate` 为 0 都保持那一帧，不再改画 poster。

## GpuView：同 Pass 无中间纹理直写

当画面没有中间纹理、必须直接编码进当前 UI 渲染通道时，使用 `GpuView::new(slot_id)`（投影渲染器键为 `"gpu-view"` 的 `CustomRenderNode`，演示程序见 `gpu-view-demo`）：

- **`Inline` vs `Standalone`**：`GpuViewMode::Inline` 直接复用 painter 当前打开的目标 pass（通过 `ScenePass` 设置 viewport 与 scissor）；`Standalone` 则通过 `SceneGpuRenderContext::with_pass` 在同一帧、同一目标上另开一个 `Load / Store` pass。自定义渲染器输出的颜色必须为**预乘线性 scRGB**，管线缓存键应设为 `(context.gpu.generation(), context.target_format, context.presentation)`。
- **保持文档顺序的实例化合批**：若实现 `batch_capacity() > 1` 与 `draw_batch_in_pass`，painter 会把显示列表上**连续紧邻**的同渲染器节点切片交给它一次绘制；中间一旦出现任何普通 Quad、文字、图标、HostTexture 或合成组边界，切片即告终止，从而保证遮挡顺序与逐节点绘制逐比特一致。多节点共用同一着色器时请使用相同的 `(slot_id, revision)` 并将每节点差异放入 `params`。
- **实现 `preparation_version` 以允许帧缓存**：自定义渲染器默认每帧重新 prepare；**只要树上存在一个未实现 `preparation_version` 的自定义渲染器，painter 就会将整帧判定为不可缓存并重建全部绘制命令**。请像内置的 `DefaultGpuViewRenderer` 一样按 `(revision, params)` 实现该方法。

## 媒体与 GPU 槽位合同

| 节点 / 接口 | 底层槽位合同 | 行为说明 |
| --- | --- | --- |
| `GpuTextureView` | `"nana.host-texture"` + 宿主登记的槽位名 | 标准宿主纹理节点（默认不响应指针与焦点，支持 `.with_pointer_events(true)` / `.focusable(true)` / `.interactive(true)` / `.accessibility_role(...)` 按需开启） |
| `HostSurface` | `"nana.host-texture"` + 宿主登记的槽位名 | 包装 `GpuTextureView` 的通用交互式宿主纹理表面，通过标准输入路由发出 `HostSurfaceEvent`（指针 + UV、滚轮、键盘、文本/IME） |
| `GpuView` | `"gpu-view"` + 十进制 `slot_id` | 宿主需注册对应 `SceneGpuRenderer` |
| `Video` | `"nana.host-texture"` + `video:{id}` | 宿主推帧（有槽位时节点不画 `poster` 图片，槽从未有帧时由 `FrameBinding::set_poster` 显示 poster；无槽位仅显示静态 `poster` 图片，不解码音频/视频）；`media_time` 映射按呈现时间取帧 |
| `BrowserView` | Runtime 布局锚点 + 宿主原生子视图 | 仅 macOS `WKWebView`（Windows/Linux 返回 `Unsupported`），见下节 |

### 按实际绘制像素准备内容

`HostTextureRegistry::painted_extent(slot)` 返回该槽位在各渲染目标最近一次完整绘制中所需的最大设备像素尺寸（已计入 `ContentFit`、节点自身变换与当前 DPI 缩放系数；当同一槽位被列表缩略图与大图浮层同时引用时，自动取最大消费者尺寸）。生产端可通过 `painted_revision()`、`painted_changes_since(rev, &mut out)` 或 `subscribe_painted(callback)` 监听尺寸需求变化并按真实物理分辨率准备纹理，切勿自行用「上一帧的 `LayoutBox` × 缩放因子」手算代替。

## 应用内浏览器

`BrowserView` 是窗口宿主的原生子视图例外，而非整窗 WebView 壳：Runtime 节点负责布局、无障碍与可见性锚点，宿主管理原生引擎子视图（当前仅支持 macOS `WKWebView`，不进入离屏 Scene 截图）。

### 无头网页画面（WebSurface）

`WebSurface` 将平台网页引擎实例完全运行在窗口视图树之外，按 `max_fps` 截取页面帧（`WebFrame`：紧凑排列的 RGBA8、sRGB 空间预乘 alpha）并在后台线程送入应用提供的 `WebFrameSink`，UI 线程零像素转换、零排队开销。应用可自由决定帧的去向（如写入 `HostTexture` 槽位或自定义合成器）：

- **请求对账与原地更新**：程序在 `RuntimeProgram::web_surface_requests()` 中声明 `WebSurfaceRequest { id, policy, desc, restore_url, revision, command, frames }`（撤回请求即释放引擎），状态事件通过 `web_surface_event` 回流。修改 `desc`（尺寸、缩放、透明、帧率）原地生效；更换 sink 或安全策略则会重建实例。
- **临时弹出交互窗口（`ShowWindow`）**：可将同一个无头页面临时放进可交互的原生窗口（用于完成网页登录或点击页面内设置），期间 Cookie、页面状态不丢失且画面帧持续输出；用户关窗或发送 `HideWindow` 后页面回到屏外并上报 `WindowClosed`。
- **平台后端**：macOS 基于屏外无边框 `WKWebView`（自动检测连续 10 帧静止画面并降频至 4 fps，画面一动立即恢复；可通过 `cargo run -p nana-window --example web-surface-probe` 实测）；Windows 基于独立 STA 线程上的 WebView2 Composition Controller + `Windows.Graphics.Capture`（需系统安装 WebView2 Runtime 并随包分发 `WebView2Loader.dll`）；Linux `web_surface_support()` 返回 `false`。

## 按图离屏

当离屏纹理必须根据当前 Scene 图在采样**之前**动态编码生成时，树上仍挂载 `GpuTextureView`，并在宿主侧实现 `SceneResourceProducer`：

生产者按资源名注册，三个方法都收到 `SceneResourceUse`——本帧使用该资源的图元：`HostTexture(&SceneHostTexture)`（槽位、修订、`fit`、采样方式、棋盘底、缩放）或 `Custom(&CustomRenderNode)`（已注册渲染器绘制的节点）；`resource()` 与 `revision()` 对两者通用。

- **可见帧合批提交**：`encode_scene(scene, &mut frame)` 直接录制进宿主获取 Surface 后开启的同一个 `FrameContext`，与 UI 绘制在同一次 `queue.submit` 中提交（编码或绘制任一失败则整帧丢弃，生产者严禁自行提交编码器或提前谎报完成）。
- **隐藏窗口节拍（Hidden Tick）**：当窗口被遮挡、最小化时，`FrameDemand` 到期仍会调用 `prepare_window_frame` 并在无 Surface 的独立 `FrameContext` 上执行 `scene_resource_producers` 后立即提交（尺寸为 0 时仅 prepare 而不执行 producer 编码）。
- **单帧单目标铁律**：`FrameContext` 独占管理帧的提交与丢弃回滚。若前一帧绘制过某个 `RenderTargetId` 但尚未提交也未丢弃，再次绘制该目标会返回 `ScenePaintError::TargetInFlight`。设备丢失记在粘性的 `GpuContext::is_lost()` 上；外部通过 `EmbeddedRuntime` 注入设备时，宿主应在收到设备丢失通知后调用 `EmbeddedRuntime::notify_device_lost()`，并在新设备就绪后调用 `replace_gpu()`。

### GPU 节点的准备缓存与画面修订

`SceneGpuRenderer::preparation_version` 只控制 UI 命令准备的复用。按时间或外部状态绘制的节点即使资源和几何不变，像素也可能每帧变化；这类渲染器应让 `content_version` 返回 `None`。窗口保留输出、窗口外 PresentationDriver 与 Spout 共享输出据此按宿主请求重新绘制，同时仍复用稳定的准备命令。

静态或显式修订的渲染器可返回 `Some(revision)`，并在像素发生变化时递增。为保持已有消费者行为，`content_version` 默认沿用 `preparation_version`；动态渲染器需要显式区分二者。安装了动态渲染器但当前场景未引用它，不会使静态输出持续绘制。

通用文字与形状片元材质见 [通用材质](/reference/materials)。

### 逐帧应用载荷

`FrameExchange<E, M = ()>` 的 `M` 是随 GPU 拷贝一起发布的不可变应用载荷，与 epoch 和 `FrameToken<E>` 身份分离。通过 `new_with_payload` 构造，`copy_from`（或 `wgpu-interop` 下的 `copy_from_wgpu`）与 `commit_write` 的第二个参数是一次提交：只给 epoch，或给 `FrameCommit::carrying(epoch, payload)` 再接 `.with_color_metadata(..)` / `.with_damage(..)`，同时提交纹理、颜色元数据、载荷与脏区；`FrameLease::payload()` 与 `FrameBinding<E, M>::payload()` 只返回对应 lease / 当前绑定帧的数据。原有无载荷构造与复制接口保持兼容。

载荷在 pending copy、完成发布、绑定和呈现后退役之间与纹理共同保留；丢帧、代际失效和槽回收遵循原规则。更新载荷不切换 epoch、不清空最新帧，也不新增历史索引或扩大纹理池。消费者不得将旧纹理配上另读的最新生产状态。载荷类型由应用定义，框架不依赖应用的坐标或模型类型。

## 自绘着色器与合成优化（#219 / #220 / #222 / #439）

- **Porter-Duff 与遮罩合成（`layer_blend.wgsl`）**：目标合成管线覆盖全部分离/不可分离 CSS 混合模式与 11 种 Porter-Duff 操作，以及 `MaskKind::Luminance`（线性预乘 Rec.709 亮度遮罩）。清场模式（`copy` / `source-in` / `source-out` / `destination-in` / `destination-atop`）与遮罩层在源图层为空或落在目标外时仍按完整目标区域清空；其余模式继续只合成组包围盒以节省像素填充。
- **渐变、图集与图案（`path.wgsl` / `quad_paint*.wgsl`）**：`path.wgsl` 支持线性、单圆/双圆焦点径向与圆锥渐变、在 `PremulSrgb` / `LinearScRgb` / `Oklab` 中插值，并通过 `@group(2)` 绑定平滑/最近邻纹理图案；`quad_paint.wgsl` 通过 `url_src_uv` 子矩形重映射与九宫格拼砖实现零渗色图集与九宫格渲染。
- **解析圆角阴影与细线描边（#222）**：Canvas `shadow(path)` 在轮廓可归约为圆角矩形且无路径裁剪时置位 `PAINT_SHADOW_SOLID` 并走 `Quad` SDF 阴影渲染（实心内部），直立相似变换的 `rounded_rect` 外阴影走 CSS 空心 `Quad` SDF 渲染；屏幕有效宽度 `<= 1.5 px` 的实线无虚线描边优先发往 `ScenePrimitiveKind::Stroke` 线胶囊管线，跳过多边形描边扩展与布尔简化；高曲率细路径采用自适应 `>= 0.25 px` 展平容差。
- **快门与投影耦合采样上限（#439）**：`layer.wgsl` 仅在组同时存在非微弱 `motion_streak`（`|streak| >= 0.5 px`）与可见 `drop-shadow` 时开启快门投影耦合，以固定 `4` 个快门抽头乘以紧缩 `5×5` 模糊核执行，最坏每像素总采样数封顶为 `100` 次（无模糊阴影最多 `9` 次），避免大模糊半径下乘法爆炸；其余路径保持不变。修改 `.wgsl` 后须按 `nana_ui_renderer::scene_paint::{naga_ir,msl_precompiled}` 重生预编译资产（#435）。
