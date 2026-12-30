# 窗口

你在 Windows 上看到的自绘窗口按钮，用的是 NanaUI 图标按钮外观：28×28、控件圆角、垂直居中。按钮间距 2px。按钮组左右各留 6px。普通按钮使用常规悬停/按下颜色。关闭按钮使用危险色。按钮的实际区域处理窗口操作。周围留白不扩展为系统式整块按钮。macOS 原生红黄绿按钮保持平台行为。

NanaUI 给你画的是桌面窗口。标题栏、图标、系统材质、多窗口都按桌面软件来。不按浏览器来。

```mermaid
flowchart TD
  Descriptor["WindowDescriptor"] --> Platform["nana-ui-platform"]
  Platform --> Native["nana-window"]
  Native --> Outcome["ResolvedWindowPresentation<br/>实际材质、阴影、chrome 结果"]
  Native --> Events["WindowEvent / WindowCommand"]
  Events --> Host["nana-ui 宿主"]
  Host --> Runtime["RuntimeDocument 与输入端点"]
  Outcome --> Host
```

## WindowShadow（Issue #215）

`WindowDescriptor::shadow` 是平台无关的桌面阴影语义。默认 `WindowShadow::Auto`。它只描述顶层窗口装饰。不会给客户区增加 padding。也不改变 `WindowId`、输入、IME、无障碍或 capture 的坐标。`None` 显式关闭。`Custom` 可选择 `WindowShape` 或显式高成本的 `ContentAlpha`。

WindowShadow 与 UiScene 的 `DropShadow` 是两条 authority：前者由 Window/Platform 层决定。后者属于 framebuffer 内的视觉效果。输入、拖拽和缩放区域不会被当作阴影形状来源。

谁来画阴影由一处决定（`nana-ui-host-desktop` 的 `window_shadow` intent → `nana_window::shadow::WindowShadowState` 应用 → 结果写回 `ResolvedWindowPresentation::shadow()`）：

| 请求 | 不透明 / 材质窗口 | 透明窗口 |
| --- | --- | --- |
| `Auto` | 平台自己的窗口阴影（`Native`） | companion，跟随窗口的可见主体 |
| `Custom(WindowShape)` | companion（平台阴影不接受自定义样式） | companion |
| `Custom(ContentAlpha)` | `ContentAlphaUnavailable` | 同左 |
| `None` | 关闭 | 关闭 |

- **可见主体**：窗口画出的第一个大面积（≥ 视口 1/4）填充背景 quad。透明窗口的根卡片。及其圆角。找不到时是整个客户区。只在 scene 的 projection revision、窗口尺寸或可见性变化后重新计算。重新计算后若主体、尺寸与可见性未变，只更新 revision，不重排 companion。Windows 平台也跳过未变化的定位请求；主窗口移动仍由 subclass 同步。输入、拖拽、缩放区域从不参与。
- **companion** 是平台私有、不可命中、不激活、不进任务栏的辅助窗口。始终在主窗口正下方。主窗口的 frame、客户区、`WindowId`、原生句柄都不变。companion 不是 NanaUI 窗口。不收事件。移动只移动它（macOS 由 window server 带着子窗口移动。零工作）。缩放只更新几何。样式或缩放比变化才重新栅格化（`WindowShadowWork` 分别计数）。
  - macOS：无边框子窗口 `orderedBelow` 主窗口。一个 `CALayer` 的 `shadowPath` 为主体圆角矩形。用偶奇规则的 `CAShapeLayer` 遮掉主体内部。半透明卡片不会透出自己的阴影。阴影由 render server 绘制。
  - Windows：`WS_POPUP` + `WS_EX_TOOLWINDOW | NOACTIVATE | NOREDIRECTIONBITMAP | LAYERED | TRANSPARENT`。`WM_NCHITTEST` 返回 `HTTRANSPARENT`。DirectComposition 九宫格（CPU 只栅格化一块圆角阴影 tile。边缘由缩放变换拉伸）。主窗口子类在 `WM_WINDOWPOSCHANGED` 里把它放到主窗口正下方。最小化 / 最大化 / 隐藏时隐藏。随主窗口销毁。
  - 有 DWM 边框的 Windows 窗口用 DWM 阴影（观察到 `DWMWA_NCRENDERING_ENABLED` 才报 `Native`）。对这种窗口请求 `None` 报 `Native` + `DisableUnsupported`。不偷改边框策略。无边框的 `Auto` 窗口没有 DWM 阴影。由默认 companion 代替。
  - Linux 等：`Unsupported` / `CompositorManaged`。明确告诉应用这里没有可观察的阴影。
- `WindowCommand::SetShadow { id, shadow }` 在窗口打开后更换阴影。应用读 `presentation().shadow()` 得到实际结果。窗口显示前是 `Pending`。
- **工作量可观察**：`RuntimeProgramContext::shadow_work()` 返回该窗口阴影至今的 `WindowShadowWork`（`shape_rebuilds`、`effect_updates`、`rasterizations`、`resource_recreates`、`companion_moves`、`companion_resizes`、`companion_count`）。同样的增量记为诊断指标 `window.shadow.*`（`window.shadow.prepare` 是宿主 CPU 准备时间的直方图；GPU / render server 时间不可观察，不提供，也不以 0 冒充）。门禁：静止窗口（包括只换文字的重绘）上述前四项与 `companion_resizes` 不动；只移动时只有 `companion_moves` 可以增长（仅 Windows 计数，AppKit 自己带着子窗口移动）；缩放可以更新几何，但不重建资源、不重新栅格化。
- **probe**：`cargo run -p nana-ui --example window-shadow-probe --features hosted,bundled-fonts` 打开透明卡片窗口，依次跑 Auto、静止重绘、移动、缩放、`None` 与再次 `Auto`，逐项打印 JSON 并在门禁失败或超过 15 s 墙钟上限时以非零退出。关掉再打开阴影前后，主窗口的物理位置与尺寸必须逐值相同（阴影不给主窗口加边距）。需要显示器唤醒（`caffeinate -d`）。
- 透明窗口默认得到阴影：卡片自己画了 UiScene `DropShadow` 的应用应设 `WindowShadow::None`。否则会有两层阴影。点击穿透的覆盖层也应设 `None`。

**验证状态**：macOS 已在真窗口上确认 companion 的几何与层级（主体 + 21pt 边距、`orderedBelow`、静止帧不再更新）。可见渲染待显示器唤醒时目视确认。`window-shadow-probe` 在 macOS（1× 显示器）上 8 项全过：静止重绘与只移动时阴影工作计数不动，缩放只更新几何（不重建、不栅格化），关 / 开阴影前后主窗口物理位置与尺寸逐值相同；把"每次重绘都挪动主体 1px"注入后，静止与移动两项按预期变红。Windows 只做了 `x86_64-pc-windows-gnu` 交叉编译与 clippy。DComp 九宫格、`LAYERED` + `NOREDIRECTIONBITMAP` 的组合与跨进程点击穿透**未经 Windows 真机验证**。

`run_runtime(WindowDescriptor::new("标题"))` 会创建主窗口、唯一 GPU 上下文。并开始事件循环。`WindowDescriptor` 就是 `nana_ui_platform::WindowDescriptor`。

## 标题栏

默认自绘标题栏：左侧内容、中间标题、右侧窗口按钮。空白处拖动窗口。按钮先吃到指针。不会被拖走。

叠加在舞台上的标题栏仍使用 `AppTitleBar`。通过 `leading / center / trailing / controls` 布局槽承载文字和操作。并调用 `AppTitleBar::assemble`。`transparent(true)` 仅移除栏背景。保留内容与命中。不需要开启整窗透明。叠在视频上时用 `over_media(true)`：媒体遮罩渐变垫在栏后，标题与窗口按钮用主题的浅色媒体前景，不随浅色主题变暗。`drag_enabled(false)` 禁止栏内空白与文字启动拖窗。并在后续输入时取消已按下但未完成的手势。隐藏或卸载标题栏也会取消。默认分别为 `false`、`true`。全屏保留业务入口时设置 `drag_enabled(false)` 和 `show_window_controls(false)`。不要另外添加顶边坐标拖动逻辑。语义入口支持 `transparent` 和 `drag-enabled`。标题为空且没有 center 内容时不保留中间占位。右侧按内容宽度保留空间。左侧使用剩余宽度并可收缩。有标题或 center 时保持左右对称布局。放不下时按这个次序让位：中间列先挪开（右侧内容比均分宽度宽时。中间列向左让出。宽度不变）。再收窄（内容省略。可收到零）。右侧列（应用的按钮与窗口按钮）永远保有它内容的宽度。所以窗口按钮不会被裁掉。左侧列在中间列之前被挤窄。

系统窗口按钮是标题栏的 `controls` 组件 `AppTitleBarControls`。布局由组件节点决定。两平台对外一致：

- macOS（`native_controls`）：透明标题栏 + full-size content。NanaUI 画 36px 标题栏。`controls` 是 leading 列首位 78px 宽的空占位。红黄绿仍是系统原生按钮（悬停图标、绿键菜单、失焦变灰与无障碍不变）。宿主在每帧布局后把原生按钮簇居中到占位的布局盒。并在显隐命令、原生样式改写与全屏模式切换后立即重放。所以标题栏平移或内缩（例如避开窗口圆角）时红黄绿随之移动。移动作用在按钮所在的整个系统标题栏视图上：按钮自身的 frame 被 AppKit 的约束覆盖设了不生效。而只移动按钮分组会让它越出父视图边界。画得出来但收不到点击。淡入淡出或隐藏期间（`alphaValue < 1` 或 `isHidden`）不移动。此时按钮正被 AppKit 动着。读到的位置会把整簇带偏。恢复显示时以满透明度重新落位。占位接收指针。其上不会启动拖窗。占位不限于标题栏的 controls 槽：`AppTitleBarControls` 是普通组件。挂在窗口文档的任何位置都能决定该窗口原生按钮的落点（一个窗口一组按钮。按文档顺序取第一个）。位置只要在窗口内即可。按钮自身尺寸与间距不变。创建窗口时 `prepare_client_chrome` 先按标题栏高度垂直居中。布局出来后以占位为准。
- Windows / Linux：关掉系统 decorations。由 `AppTitleBarControls` 画最小化、最大化、关闭。放在 trailing 列末位、贴标题栏右缘。

按指针显现 chrome 的应用用 `WindowCommand::SetNativeWindowControlsVisible { id, visible, duration }` 让原生窗口按钮随 chrome 淡入淡出：macOS 以 `duration` 渐变红黄绿透明度。隐藏在渐变结束后移出绘制与命中。中途收到显示则从当前值接管。宿主记住隐藏状态。全屏切换等改写原生样式后重新隐藏。Windows / Linux 的按钮是 `AppTitleBar` 控件。命令为空操作。由应用随标题栏一起显隐。淡出只改透明度。占位布局保持不动。`show_window_controls(false)` 才会隐藏占位并让出左侧空间。

自绘 chrome 可拖窗口客户区最外 8px 缩放（四边与四角）。系统 caption、最大化、全屏、`resizable: false` 交给平台边框或禁用。不叠第二套命中。非矩形无边框窗口若在文档里用 `HitTestBehavior::Resize(WindowResizeEdge)` 自行沿实际轮廓布置缩放热区，可设 `WindowDescriptor::auto_resize_border(false)`（默认 `true`）关闭外圈自动矩形缩放条，保持透明裁切区 `PassThrough`；若悬浮轮廓只是相对客户区四边统一或非对称内缩，也可保留 `auto_resize_border(true)` 并设置 `WindowDescriptor::resize_contour_insets([top, right, bottom, left])`（以及对应 `WindowInteractionRegionConfig::resize_contour_insets`）将自动缩放条贴合到内缩后的可见轮廓。

平台层同时维护当前进程的前景与键盘焦点状态：`WindowFocusTracker`、`WindowService::{focused_window, is_window_focused, has_focused_window}`、`WindowHandle::is_focused`、`RuntimeProgramContext::{focused_window, is_window_focused}` 与 `nana_ui::is_application_foreground()` 反映应用与窗口焦点；跨平台低级后台物理按键监听由 `NativeBackgroundInputMonitor` / `BackgroundInputMonitor` 与 `HeldInputTracker` 提供（macOS / Windows 无障碍权限探测见 `BackgroundInputMonitorSupport`）。

没有自绘标题栏的窗口设 `WindowDescriptor::system_caption(true)`。避免 Windows 无框窗口失去关闭按钮。

Windows 原生拖动／缩放保留系统标题栏、Aero Snap 和系统边框行为。`LiveSizeMove`
通过 `install_with_wake` 在操作期间安装窗口定时器，唤醒宿主事件源；Scene host
在代理唤醒中运行正常帧需求调度，使其他窗口和隐藏 GPU 输出继续更新。结束操作、
移除钩子或销毁窗口时停止定时器，静止窗口不因此获得额外重绘需求。回调只允许
发出唤醒信号，不能内联调用宿主；嵌入式宿主应把代理唤醒交给 `EmbeddedRuntime::wake`。
自绘标题栏通过队列投递启动原生拖动，使当前输入回调先返回，避免整个拖动期间
占用应用回调。`host_managed_drag(true)` 仍是可选替代行为，不是维持渲染的必要开关。

关闭 / 最小化 / 最大化是窗口动作。控件发出语义（`WindowChromeAction`）。Scene host 去执行。关闭与系统关闭一样只向程序发 `CloseRequested`。由程序决定是否关闭。普通控件拿不到窗口句柄。自绘标题栏的按钮怎么激活都走同一条：指针点击，键盘的 Enter / 空格，读屏的点击动作。按钮激活时发 `WindowChromeRequested(动作)`，宿主在这次输入之后从 `AppContext::take_window_chrome_requests(document)` 取走执行，应用自己的按钮也可以在事件处理里 `cx.emit(WindowChromeRequested(..))`。自己写宿主时，每次输入后用 `window_chrome_actions(state, context, document, pointer)` 把指针手势（`apply_title_bar_pointer`）和这些请求合成要执行的动作，同一次点击不会执行两遍。CSS `-webkit-app-region` / `app-region` 不是拖拽合同：任意盒写 `drag` 也不会变成 caption。

`WindowChromeState` 绑在明确的 `WindowId` 上。单窗口可用默认入口（只认收到的第一扇窗）。多窗口在等待 `WindowService::create_window` 获得 handle 后。用其 `id()` 调用 `for_window` 各建一份。关窗后不会自动接管别的窗口。

### Windows 客户端绘制标题栏契约

Windows 上的 chrome 由两组输入决定。读的时候要连着读：**descriptor 决定 HWND 怎么建。实时材质决定 DWM 画什么**。

`WindowDescriptor::transparent` 是终身合同而不是当前状态：`window_surface_effect` 对它为真的窗口无条件返回 `Transparent`。材质再也切不回实色。想给用户留「实色背景」开关的宿主必须让它保持 `false`。由 `RuntimeProgram::window_material_mode_for` 报实时材质。chrome 跟着 effective 材质走（`ResolvedWindowPresentation::chrome`）。

#### 创建时（只看 descriptor，实现见 `windows_scene_chrome`）

| 设置 | winit `decorations` | `WS_EX_NOREDIRECTIONBITMAP` | 初始圆角 |
| --- | --- | --- | --- |
| `system_caption: true` | 开（系统标题栏与缩放） | 仅这扇窗口走合成时开 | 系统默认 |
| `system_caption: false` 且 `transparent: false` | 关，由 `AppTitleBar` 画 Minimize / Maximize / Close | 仅这扇窗口走合成时开 | 圆角 |
| `system_caption: false` 且 `transparent: true` | 关 | 仅这扇窗口走合成时开 | 不圆角 |

`undecorated_shadow` 恒为 `false`：winit 那条路会把客户区顶边内缩 1px。标题栏盖不住。

### 呈现路径：普通窗口 vs DirectComposition

窗口的 alpha 从哪来。取决于 surface 谈成了什么。而这由**呈现路径**决定。不由材质决定。实测三种组合：

| 路径 | 后端 | 协商到的 alpha mode | 透明从哪来 |
| --- | --- | --- | --- |
| HWND swapchain | Vulkan | `PreMultiplied` | swapchain 自带 |
| HWND swapchain | DX12 | **`Opaque`** | 只能靠 `DwmExtendFrameIntoClientArea` 那张玻璃 |
| DirectComposition visual | DX12 | `PreMultiplied` | swapchain 自带 |

DX12 的 HWND swapchain 硬编码只上报 `Opaque`（`wgpu-hal` `dx12/adapter.rs`）。所以**普通路径上的窗口透明其实隐式依赖 Vulkan**。

不是 `Opaque` 的表面。最后一步按合成器的读法存像素。DWM 和 Core Animation 都把 8 位表面当作预乘的 `enc(颜色) × α`。在编码空间里混合。Metal 的 `PostMultiplied` 也一样。内部仍在线性光里混合。只有把整帧拷上表面的那次 blit 改存 `enc(颜色) × α`（`AlphaEncoding::Gamma`）。否则半透明像素会被显示得过亮。羽化、阴影、抗锯齿边缘叠在桌面上会出现硬边和色阶。不透明像素两种存法字节相同。离屏快照默认 `Linear`。

#### 两个维度：进程后端 vs 每窗口 target

这是两个问题。别混成一个：

| 维度 | 归谁 | 谁决定 |
| --- | --- | --- |
| GPU backend / adapter / device | **进程**，所有窗口共用一份 | `RuntimeProgram::gpu_backend_policy()` |
| surface target（普通窗口 surface vs 合成 visual） | **每扇窗口** | `WindowDescriptor::surface` |
| 色彩空间与动态范围（SDR / Display-P3 / HDR scRGB / PQ / HLG） | **每扇窗口** | `WindowDescriptor::presentation_policy`（`SurfacePresentationPolicy`） |

透明客户区与 10 位 HDR 交换链格式有明确的 alpha 位宽边界：`Rgb10a2Unorm`（`HdrPq` / `HdrHlg` 的常见 10 位格式）仅有 2 位 alpha，不能表达平滑半透明边缘，因此在透明窗口上会被拒绝并记录 `SurfaceProfileFallback::TransparencyIncompatible`，回退到支持完整 8/16 位 alpha 的 `Rgba16Float` 线性扩展或 SDR 表面（若底层能力声明了 `Rgba16Float` + `Bt2100Pq`/`Bt2100Hlg`，则保留全精度透明 HDR）。详见 [实时画面与 GPU 集成合同 · HDR 显示信息与色彩空间合同](/reference/gpu#3-hdr-显示信息与色彩空间合同issue-279--283)。

`GpuBackendPolicy::CompositionCapable` 是进程级默认策略：在 Windows 上优先选用 DX12 以开启 DirectComposition 合成路径（仅当没有任何可呈现窗口的 DX12 适配器时自动退回其它后端，此后合成不可用；若应用显式不走合成路径可返回 `GpuBackendPolicy::Plain`）。窗口自己用 `WindowSurfacePreference` 决定每扇窗的 target：

- `Auto`（默认）：只要进程具备合成能力，无论实色还是透明窗口都默认走 DirectComposition 合成路径（`WS_EX_NOREDIRECTIONBITMAP`），消除 GDI 重定向位图带来的缩放闪烁与异步合成问题；否则自动回落到普通窗口 surface。
- `NativeWindow`：显式退回普通窗口 surface（保留 GDI 重定向位图）。
- `Composition`：明确要合成 visual。拿不到时降级并上报。而不是开不出窗口。
- `RequireComposition`：合成 visual 或者不开。**只有**这一档会让合成不可用变成启动/开窗失败。给那些内容在普通路径上就是错的宿主用。其它所有窗口都该用 `Composition` 或 `Auto`。降级并上报、应用继续活着。

合成目标（DirectComposition visual）只有 Windows 有。macOS 与 Linux 的普通窗口 surface 本身就由系统合成（macOS 是 `CAMetalLayer`）。没有第二条路可要。所以这两档在那里都直接由普通窗口满足、不算降级、也不会因此拒绝开窗。透明客户区能不能成立。照常由 surface 协商出的 alpha 模式决定（`Opaque` 时 `Transparent` 降为 `Solid` 并上报）。

一个窗口要合成不代表所有窗口都要。#215 的 shadow companion 因此可以单独用 `Composition`。不动应用其它窗口。共享同一个 GPU device 混用两种 target 是正常的。

#### 可用性在开窗之前判定，窗口本身是临时的

`WS_EX_NOREDIRECTIONBITMAP` 是创建时的标志：winit 从自己的 `NO_BACK_BUFFER` 推导它。`apply_diff` 会整体覆写 `GWL_EXSTYLE`。事后设不住。所以「这台机器能不能合成」必须在第一扇窗口之前答完。`GpuBootstrap` 做这件事，而且是乐观地答：只要 `WGPU_BACKEND` 允许 DX12 就答「能」，不碰 GPU。真去建 DX12 instance、枚举适配器（会在每块适配器上建一个 device）要几百毫秒，放在建窗前就是事件线程上的长阻塞。枚举留给离开事件线程的正式 device 请求：合成目标只枚举 DX12，没有可用适配器时它和下面任何一步失败一样，回退普通窗口。嵌入式宿主的 device 已经存在。没有收窄余地。只有宿主本来就是 DX12 时才可能走合成。

就算有 DX12 适配器，也只证明后端在。真正的合成路径还要过：composition device → `CreateTargetForHwnd` → `CreateVisual` → wgpu `CompositionVisual` surface → `PreMultiplied` 协商。这些全在 HWND 已经按 `WS_EX_NOREDIRECTIONBITMAP` 创建**之后**。所以合成窗口是**临时的**：任一步失败就释放它的 composition 对象、丢掉窗口（winit 投递销毁消息）。再建一扇普通窗口顶上。绝不拿那个 HWND 当普通 HWND surface 用。理由很具体。没有重定向位图就没有东西给 `DwmExtendFrameIntoClientArea` 混合。而那是 DX12 HWND swapchain 唯一的逐像素 alpha 来源。留下来的话这扇窗口在两条路上都永远不可能透明。窗口是隐藏创建的。屏幕上从没出现过。

设备换了（device loss 恢复）之后。「这个进程还能不能合成」按新设备的后端重新判定。不沿用旧答案：新设备可能落在别的后端上。而窗口是按这个答案创建的。

这条回退**每扇窗口都走**。不只第一扇：合成 target 在哪里被要求。它在那里就是临时的。辅助窗口的合成失败同样是丢掉那个 HWND、改用普通窗口重开。而不是 `OpenFailed`。同时把进程的可用性收成不可用。这扇窗口建不出来的东西。下一扇也建不出来。没必要让每扇窗口都先赔一个注定失败的 HWND。

普通路径是最后一条。它失败才是真正的启动失败。合成失败不会让应用起不来。除非这扇窗口声明了 `RequireComposition`。结果对上层可见：`ResolvedWindowPresentation::requested_target()` / `surface_target()` / `target_fallback()`（`SurfaceTargetFallback::{BackendUnavailable, TargetUnavailable}`）。从 `RuntimeProgramContext::presentation()` 读。验收探针用 `NANA_FORCE_COMPOSITION_FAILURE=1` 人为让合成那一步失败。走一遍这条回退。

`WS_EX_NOREDIRECTIONBITMAP` 归呈现路径、不归材质：DirectComposition 把 visual 画在重定向位图**之上**。合成窗口必须没有那张位图。否则底下的不透明表面会透出来。普通路径的窗口则一律保留它。它的 swapchain 很可能正在往里呈现。实测 NRB + HWND + `Opaque` 这个组合在创建、稳态出帧、`ResizeBuffers`、零尺寸往返四项上都正常。所以保留它不是妥协。

没有重定向位图，BitBlt 从窗口 DC 读不到画面：OBS 的窗口捕获在「自动」方式下只按窗口类名挑方法，类名含 `Chrome`（或在它的少数整名名单里）才用 Windows Graphics Capture，其余一律 BitBlt，结果是黑屏。所以宿主把每扇场景窗口的 Win32 类名设为 `NanaUI_ChromeWindow`（不用 winit 默认的 `Window Class`），让「自动」选中 Graphics Capture；它录 DWM 合成的结果，窗口上的每层 visual 都在。OBS 的游戏捕获钩子在整个进程里只锁定第一条调用 `Present` 的交换链，不看它属于哪扇窗口；一扇窗口有界面与内容两条交换链、或进程有多扇窗口时，它抓到哪一层不确定，框架不保证游戏捕获。

玻璃（`DwmExtendFrameIntoClientArea`）只铺给**还有重定向位图**的透明窗：DX12 的 HWND swapchain 只谈得到 `Opaque`。逐像素 alpha 全靠这张玻璃。合成窗创建时就带 `WS_EX_NOREDIRECTIONBITMAP`。像素来自已经谈成 `PreMultiplied` 的 DirectComposition visual。再铺玻璃只会让 DWM 去混合一张不存在的表面。从 Mica / Acrylic 切过来时还要把先前铺上的玻璃收回（margin `0`）。材质层读 HWND 上那个创建时的 ex-style 位。不另开一条 API。Mica / Acrylic 本身就是 DWM 的 frame。仍无条件 `ExtendFrame(-1)`。

### 一份 presentation，一个 chrome 权威

`ResolvedWindowPresentation` 是每扇窗口「在呈现什么」的**唯一**权威。`crates/nana-ui-renderer/src/presentation.rs`（桌面端由 `crates/nana-ui-host-desktop/src/presentation.rs` 附着 chrome 策略）：

```text
requested_material   业务请求。只决定去问平台和 surface 要什么。
effective_material   surface 协商完之后真正拿到的，带 MaterialFallback。
alpha_mode           surface 的答案。
surface_target       这扇窗口实际走的呈现路径（+ requested_target / target_fallback）。
chrome               由 effective 推出来的原生 chrome 策略。system_caption 窗口为 None。
```

`chrome` 是在 `resolve` 里跟 `effective` 一起定下来的：拿不到 effective material 而不同时拿到对应 chrome 是做不到的事。所以「渲染认为 `Solid`、native chrome 认为 `Transparent`」这个状态不可表示。

具体到那个 bug：`Transparent` 请求 + DX12 HWND surface → 协商到 `Opaque` → effective 降级为 `Solid(NativeMaterialUnavailable)` → chrome 同时变成不透明策略。并且把这次请求已经铺上的 DWM 玻璃收回（`needs_material_reset()`）。之后每一次 maximize / minimize / DPI 变化 / style restore 都从 `host.presentation.chrome()` 重放。没有第二处从 requested 重新推导。所以回不到透明 chrome。

窗口以隐藏状态创建。surface 答完之后 chrome 才写。写完才显示。所以用户看不到中间状态。

#### 运行时（看 effective `MaterialEffect`，实现见 `NativeChromePolicy` / `apply_native_chrome`）

| effective 材质 | frame 样式位 | 圆角 | `DWMWA_BORDER_COLOR` | `DWMWA_NCRENDERING_POLICY` |
| --- | --- | --- | --- | --- |
| `Solid` | 保留 | `DWMWCP_ROUND` | `COLOR_DEFAULT` | `ENABLED` |
| `Mica` / `Acrylic` / `Vibrancy` | 保留 | `DWMWCP_ROUND` | `COLOR_DEFAULT` | `ENABLED` |
| `Transparent`（`StripFrameStyles`） | **剥掉** `WS_CAPTION \| WS_THICKFRAME \| WS_SYSMENU` | `DWMWCP_DONOTROUND` | `COLOR_NONE` | `ENABLED` |
| `Transparent`（`SuppressNonClientRendering`） | 保留 | `DWMWCP_DONOTROUND` | `COLOR_NONE` | **`DISABLED`** |
| `system_caption: true` | 宿主一概不碰 | | | |

判据是「effective 材质是不是 `Transparent`」而不是 `wants_transparent_surface()`：Mica 和 Acrylic 也让后者为真。但它们的背景**就是** DWM 的非客户区渲染。圆角和描边要留着。

### 非客户区抑制策略：两条路，默认由实测定

透明客户区要让 DWM 别在下面画非客户区。有两条路。代价不同（`NonClientRenderingStrategy`）：

- `StripFrameStyles`（**当前默认**）：摘掉 frame 样式位。已实测有效。代价是换掉 Aero Snap（Win+方向键、拖到屏幕边缘分屏）、Windows 11 最大化按钮的 Snap Layouts 悬停菜单、Alt+Space 系统菜单、系统最大化/最小化动画。自绘的 8px 缩放（`LiveFrameResize`）、自绘拖窗（`LiveFrameMove` / `WM_NCLBUTTONDOWN`）和自绘三大键都不依赖它们。
- `SuppressNonClientRendering`：保留 frame 样式位。改用 `DWMWA_NCRENDERING_POLICY = DWMNCRP_DISABLED`。成立的话上面那些系统能力全部留住。这是通用 GUI framework 更想要的默认。

**哪条对是实测结论。不是推导结论。** `DwmSetWindowAttribute` 不管有没有达到预期效果都回 `S_OK`。所以代码里没有「检测到失效就回退」这种分支。它是一个带记录默认值的开关。第一轮验收里 `DWMWA_NCRENDERING_POLICY` 没生效过。但当时主窗**还没走合成路径**。那个结论不能直接搬到现在。

真机对照（Windows。同一台机器跑两遍）：

```bash
cargo run --release -p nana-ui --features "hosted bundled-fonts wgpu-interop" --example native-content-probe -- --hold
NANA_WINDOWS_NC_STRATEGY=suppress cargo run --release -p nana-ui --features "hosted bundled-fonts wgpu-interop" --example native-content-probe -- --hold
```

两次都读 `PRESENTATION` / `PRESENTATION_TARGET` / `NC_STRATEGY` 三行确认这一遍真的在测目标策略。然后逐项记录：透明客户区有没有透出 caption / 三大键 / 投影、Aero Snap、Snap Layouts 悬停、Alt+Space、任务栏与 Aero Peek、最大化 / 最小化动画、resize、DPI 切换、maximize / restore 往返。只有 `suppress` 在「透明正确性」上失败。才保留 `StripFrameStyles` 作为默认。反之把默认改成 `suppress`。并把这张表写回这一节。

#### winit 会把 frame 样式位写回来

winit 的无边框窗口并不去掉 frame 样式位。`to_window_styles()` 对非 POPUP 顶层窗口无条件写 `WS_CAPTION | WS_SYSMENU | WS_BORDER`。再按 resizable 等加 `WS_SIZEBOX | WS_MAXIMIZEBOX | WS_MINIMIZEBOX`（`MARKER_DECORATIONS` 只对 `WS_CHILD` 剥 caption）。靠 `WM_NCCALCSIZE` 把客户区铺满窗口矩形。DWM 因此一直在为这个 HWND 渲染非客户区。画在客户区**下面**：不透明客户区盖住了它。透明客户区把它透出来。这就是透明窗上冒出系统三大键和投影的来源。

`apply_diff` 在任何 `WindowFlags` 变化时整体覆写 `GWL_STYLE`。**包括在它自己的 WndProc 里**（`WM_DPICHANGED` 且尺寸变化时）。那条路径宿主看不见。所以剥样式位不能靠每次宿主调用之后重放。只能挡在消息上：`install_style_guard` 挂一个 `WM_STYLECHANGING` 子类。

**这个子类不独占消息链。** NanaUI 是挂在别人窗口上的 framework：原生扩展、无障碍 shim、嵌入宿主都可能在同一个 HWND 上有自己的子类。所以守卫**先** `DefSubclassProc` 把消息往下传。**再**把 mask 里的位从 `styleNew` 抹掉。放在转发之后。才是排在它下面的所有环节（winit 的 proc 就在那儿）之上的最终一票。装在它之后的子类会先于它跑、并在它之后拿回控制权。仍可能把位写回去。这是 Win32 子类顺序的固有性质。也是不独占消息的代价。下一次 style 写入时重新装守卫会再次生效。不透明窗口用空 mask 让它变成透传。不必卸载。`WM_NCDESTROY` 时自己 `RemoveWindowSubclass`。同一个 `(window, proc, id)` 三元组重复 `SetWindowSubclass` 是原地换 mask。不会叠出第二个子类。宿主每次 chrome 重放都装一次。链子始终只有一节。`crates/nana-window/src/chrome/mod.rs` 里有一个真实 HWND 的 fixture 验证另一个子类仍然收到 `WM_STYLECHANGING`、而 NanaUI 的 invariant 仍是最后一票。

`arm_frameless_guard` 只装守卫、不写样式。因而不发任何窗口消息。`can_create_surfaces` 里可以调。显示窗口本身就是一次 `apply_diff`：它重写整条样式（被守卫抹掉 frame 位）并紧接着发自己的 `SetWindowPos(SWP_FRAMECHANGED)`。所以窗口从第一帧起就没有 frame。宿主不必在 surface 回调里自己发帧变更。`allow_caption_change` 只决定「现在能不能直接写样式」。不决定要不要剥。

### 原生改动分三类，move 只是 move

只有真会让 winit 重写 `GWL_STYLE` / `GWL_EXSTYLE` 的路径才做 chrome reconciliation。规则是 winit 的：`apply_diff` 只在 `WindowFlags` 某一位变化时整体覆写样式。位置和尺寸不是 flag。是 `SetWindowPos`。

| 入口 | 做什么 | 典型调用 |
| --- | --- | --- |
| `mutate_window_geometry` | 只改窗口矩形。不动 chrome、不重绘 | `Move`、`SetBounds`、`Size` / `MinSize` / `MaxSize`、`SetContentAspectRatio` 的尺寸调整 |
| `mutate_window_visibility` | `WS_VISIBLE` 会变，重放 chrome；帧由调用方决定 | `Visible`、`focus_window` 的置顶显示 |
| `mutate_native_style` | 某个 window flag 变了，重放 chrome 并请求一帧 | maximize、minimize、fullscreen、window level、resizable、`set_cursor_hittest` |

所以持续拖动窗口不重绘、不重写 DWM 圆角与描边、不重装 style guard。`LiveFrameMove` 本来就直接 `SetWindowPos` 不经过这三个入口。`CompositionWork::native_chrome_writes` 计数宿主重放 chrome 的次数。真机探针用它证明 move-only 一次都不加（`NATIVE_MOVE_ONLY_PASS`）。**每一条**写 chrome 的路径都要计数。包括外观变化那条直接走 `apply_resolved_presentation` 的。漏计一条就是给静止期闸开了个洞。窗口每帧重写 frame 样式而合同读到 0。

### DirectComposition 是 retained compositor

DComp tree 不跟着 GPU 帧率提交。三道闸。从便宜到贵（`NativeContentMirror`。`crates/nana-ui-renderer/src/native_content.rs`）：

1. scene 的 `change_stamp(SceneChanges::PROJECTION)`（scene 最后一次记下会让投影答案作废的原因的位置：写入过记录，或呈现改了节点继承的变换 / 裁剪）、viewport、`scale_factor` 与 `physical_size` 都没动 → 直接用上一帧的答案。不扫 node。
2. scene 里没有 native-content 节点 → 根本不跑 `native_content_regions()`。
3. 算出来的 regions、物理尺寸与 `scale_factor` 和后端上次拿到的一样 → 不交给后端。tree 不脏。这一帧的 commit 什么都不做（跨不同 DPI 屏幕等比缩放即使逻辑 region 未变，也会因物理尺寸/`scale_factor` 变化而重送一次）。

`IDCompositionDevice::Commit` 只在 tree 真有暂存改动时发生：`create_native_visual`、`set_geometry`、`set_visible`、`remove`、以及 visual 析构都只**暂存**（`touch()`）。由宿主一次性发布。所以 Live2D / 视频 / 粒子那种 120 FPS HostTexture 在 UI 与 native visual 几何静止时。静止之后的**增量**是 0。 不是「接近 0」。合同判的就是 `eq 0`。

反过来说：后端自己改 visual（`set_visible` 等）会把 tree 标脏。下一帧照常 commit。静止期为 0 说的是「没有东西变」。不是「变了也不发」。

计数器走 `RuntimeProgramContext::composition_work()`：

```text
commits                             平台合成器事务数
tree_mutations                      暂存的 visual tree 改动
native_content.region_rebuilds      走过 scene 的 region 提取次数
native_content.regions_considered   这些提取产出的 region 数
native_content.regions_changed      真正交给后端的 region 数
native_chrome_writes                宿主重写原生 chrome 的次数
```

`native-content-probe` 开四扇窗口覆盖这几条验收：两扇合成窗（主窗 + 辅助窗）、一扇普通不透明窗（同一个 GPU device 上混用两种 target）、一扇**被钉在普通路径上的透明窗**（DX12 的 HWND surface 只谈得到 `Opaque`。所以它必须回落成 `Solid` 并拿到不透明 chrome。这条断言在它出的**每一帧**都跑。所以中途的 maximize、restore、DPI 变化都盖得住）。然后在几何静止后连跑 120 帧断言计数器一动不动（`NATIVE_STEADY_STATE`）。再做 move-only 检查。最后把这段静止期的**增量**写成 `target/performance/windows-composition-steady.json`。

这份报告接 Performance Contract：`perf/scenarios/windows-composition-steady.json` 用和其它场景同一套规则引擎把六个计数器全部判 `eq 0`。

```bash
python3 perf/contract.py --self-test
python3 perf/contract.py --evaluate-invariants target/performance/windows-composition-steady.json
```

`--self-test` 里的 `windows_composition_tests` 验证这条闸真的会拦：对静止窗口全绿。对六个计数器中任意一个变成 1 都必须红。缺 `composition_work` 时必须是 not-evaluable 而不是绿。真实数字只有 Windows + DX12 真机能产出。这不是 Issue #8 §8.1 目录里的 id。也不是 weekly DoD 闸。跑不到合成 target 的机器**不要**写这份报告。宁可没有也不要一份全零的假报告。

### Commit 权威只有一个

```text
RuntimeProgram / native backend  →  只能 mutate composition tree / native visual
Scene Host                       →  唯一负责 transaction Commit
```

`native_content_frame` 收到的是 `WindowsCompositionTree`。上面**没有** `commit`。`commit` 在宿主持有的 `WindowsComposition` 上。双方同时提交因此不可表示。

反过来。`native_content_frame` **不是**后端唯一能动 visual 的地方。它只在 scene 的 region 变了时才被回调。后端自己有理由改一个 visual（引擎出了新帧、应用把某层藏了）时。直接改它手上那个 `WindowsNativeVisual` 就行：改动会把 tree 标脏。下一帧的 commit 自然把它发出去。等这个回调等的是一次可能永远不来的几何变化。确实需要手动提交的高级宿主（自己驱动 GPU context、不跑 Scene host）直接拿 `WindowsComposition`。这是显式的高级 API。不是默认回调顺手能做的事。`native-content-probe --surface-lifecycle` 就是这种宿主。

macOS 上同一个回调收到 `MacosLayerTree`。它的 `create_native_visual` 给出一张放在 UI 图层之下的 Core Animation 图层，几何与 Windows 一样是物理像素，`set_geometry` 另收窗口的缩放倍率，用来换算成图层的点。没有单独的提交：改动随窗口线程的 Core Animation 事务生效，只能在窗口线程上做。能不能用由 `RuntimeProgramContext::native_content_available()` 回答：窗口的 UI surface 谈不到带 alpha 的模式时为 `false`，此时 UI 会盖住下面的内容，应用应改由 UI 自己画。要在实色窗口里用它，窗口须声明 `Composition` 或 `RequireComposition`：macOS 据此让 UI surface 始终带 alpha，与 Windows 的合成目标一致。

两个平台都用 `context.create_native_surface(&visual)` 在这层上建 `NativeSurface`，之后可在任意线程取帧与呈现。系统合成器按编码后的颜色乘 alpha 来读 8 位 surface，半透明像素要写成 `encode(color) × alpha`；写线性预乘再编码的值，边缘会偏亮。

自定义标题栏按钮宽高均为 `WINDOW_CONTROL_WIDTH`。在高 `TITLE_BAR_HEIGHT` 的 controls 槽内垂直居中。按钮组两侧保留 `WINDOW_CONTROL_PADDING`。

命中顺序（逻辑像素。已含当前 `scale_factor`）：

1. 自绘窗口按钮（AccessKit 名称 `Minimize`、`Maximize`/`Restore`、`Close`）优先。不启动拖拽。客户区最外 8px 缩放区域与实际按钮相交时同样让位。按钮之外的边角继续支持窗口缩放。
2. 标题栏空白处发出 `WindowChromeAction::Drag`：macOS 在按下时即交给 AppKit。且 `currentEvent` 必须仍是左键按下或拖动。否则不拖。其他平台按下后移动超过 4px 才发出。Scene host 调用 `nana_window::drag_custom_title_bar`。非 macOS 失败再 `winit::drag_window`。原生拖窗接管按键释放。拖动开始后 host 立即补发一次 `PointerPhase::Cancel`。结束按键掩码、Runtime 按压/捕获、标题栏手势与程序侧手势。`WindowService::begin_drag` 同样适用。
3. 无系统 caption、可缩放、未最大化、非全屏时。客户区最外 `RESIZE_HANDLE_SIZE`（8px）走 `LiveFrameResize`（macOS `setFrame`、Windows `SetWindowPos`）。不进入系统嵌套 size-move 循环。系统 caption 窗口不叠第二套缩放命中。

`WindowCommand::Drag` 是「用当前在飞的手势移动这扇窗」的唯一信号：标题栏拖动和消费应用自定的手势（例如整窗中键拖动）发的是同一个。host 按按下的键分派。默认主键走上面的原生拖窗。设置 `WindowDescriptor::host_managed_drag = true` 的窗口也把主键交给 `LiveFrameMove`。因此不会进入 Windows 的嵌套移动循环。宿主事件循环可以继续驱动其他窗口。其他键仍走 `LiveFrameMove`（macOS `setFrameOrigin`、Windows `SetWindowPos`）。因为平台拖窗只认主键。AppKit 直接拒绝。Win32 的 caption 移动循环只有主键释放才收尾。窗口会粘在光标上。host 自管的移动在该键释放、新的主键按下、Esc（还原原位）或失焦时结束。结束时补发一次 `PointerPhase::Cancel`。全屏窗口（Borderless 与 Simple）不响应移动或缩放：原生拖窗、LiveFrameMove、LiveFrameResize 与 WindowHandle::begin_drag / begin_resize 均直接拒绝，不会退出全屏；进入全屏也会立即结束在飞的 LiveFrameMove / LiveFrameResize。最大化窗口先还原。还原后的窗口放回光标下、光标在宽度上的比例和到顶边的距离与按下时一致（与系统拖窗相同。不会跳回它原来的还原位置）。期间指针事件在到达文档前被吃掉。移动本身不改 drawable 因而不重绘。原生模式保留系统贴边等平台拖动能力。host-managed 模式只保留 NanaUI 的持续事件循环与指针跟随。该路径只在 macOS 与 Windows 上存在。其他平台仍回落原生拖窗。

`WindowCommand::TakeHeldDrag { id, from, grab }`（`WindowHandle::take_held_drag(from, grab)`）让 `id` 接过 `from` 上按住的手势，用于把一个面板从窗口里拖成独立窗口：`id` 先放到 `grab`（它自己内容逻辑坐标里的一点）正好落在光标下的位置，隐藏时显示出来（macOS 上此时不抢焦点；Windows 上一显示就取得焦点，拖动照常继续），随后 `LiveFrameMove` 跟随 `from` 的指针，松手时聚焦 `id`；`from` 上已经没有按住的键时只摆放、显示并聚焦。新开的窗口用 `visible: false` 打开，这样命令到达前焦点和指针一直留在 `from`。跟随只在 macOS 与 Windows 上存在，其他平台只显示窗口。

窗口光标还会消费 CSS `cursor` 的常用关键字：`default`、`pointer`、`text`、`move`、`grab`、`grabbing`、`not-allowed`、`crosshair`、`help`、`wait`、`progress`、`zoom-in`、`zoom-out`、`none`。该属性按 CSS 继承。未知关键字和 `url()` 光标 fail-closed。`WindowCursor` 程序化入口与上述关键字对齐，并新增 `WindowCursor::Custom(CustomCursorSpec)`（支持栅格 `Raster { variants, fallback }` 多 DPI 变体与矢量 `Vector { vector, base_size, hotspot, fallback }`，hotspot 严格校验在尺寸边界内；`nana-window` 持有 `MAX_CACHED_CURSORS = 64` 的 `PlatformCursorCache` 在宿主 DPI 变更时自动按量化 `scale_milli` 重选变体并安装平台句柄，不把系统光标以外的大图标写入通用纹理图集）与 `Automatic` 以恢复 Runtime/CSS 选择。光标优先级低于窗口边框缩放和分割/停靠/工作区 resize 手柄。高于未声明 cursor 时 TextInput 的 I 型光标。`none` 只隐藏系统光标，不加载自定义图片（#151）。

### 实时缩放

客户区拖动边框时。指针移动直接改窗口矩形。事件循环继续跑。`SurfaceResized` 同步几何并请求下一帧。画帧时若物理尺寸或 present 策略变了才 `surface.configure`。同尺寸跳过。Windows 系统边框缩放仍可能走 `WM_ENTERSIZEMOVE`。稳态帧使用 `Mailbox`（没有则 `Immediate`。再回 `AutoVsync`）。避免混合刷新下 FIFO 跟主屏合成钟。`LiveSizeMove` 保持同一 present 模式并把 frame latency 提到 2。透明窗口走同一条路径。

DPI 与多显示器：指针、拖拽与缩放都用逻辑坐标。物理像素只用于 Surface。窗口位置由宿主记录。创建前按当前显示器工作区 clamp（原屏断开则主屏居中）。带 `parent` 的辅助窗（模态与非模态，排除 Underlay）保持在父窗之上，仍是可独立拖动的顶层窗口，不限制在父窗客户区。Windows 在首次显示前由 `AuxiliaryWindow::attach` 写 `GWLP_HWNDPARENT` 绑定父 HWND，随父窗最小化且没有独立任务栏按钮（子类守卫挡住 winit 每次改样式时写回的 `WS_EX_APPWINDOW`）；不交给 winit 的 `with_owner_window`：它把 owned 窗口变成 `WS_POPUP`，丢掉系统标题栏、带上 `WS_EX_NOACTIVATE`，并按父窗客户区换算位置（上游修复见 [winit#4753](https://github.com/rust-windowing/winit/pull/4753)）；macOS 使用 AppKit child-window 关联；Linux X11 使用 `WM_TRANSIENT_FOR`，Wayland 使用 `xdg_toplevel.set_parent`，顺序由窗口管理器／合成器执行。不能用 Windows／X11 的嵌入子窗口替代，也不靠重复聚焦或全局置顶维持顺序。

辅助窗的有效层级由宿主统一派生：父窗置顶时辅助窗也进入置顶层，父窗恢复普通层后重新使用辅助窗自身的请求；`ModeChanged.level` 报告有效层级。创建、隐藏再显示和父窗层级变化均使用实时父窗状态，应用无须复制置顶设置或转发命令。Windows 在原生创建属性中先继承层级，并在窗口样式、阴影与显隐操作后核对实际置顶标志；只有标志与有效请求不符才修正，避免所属窗口组改变后框架缓存仍认为已置顶。原生窗口顺序提交点同时保留已请求的置顶目标，防止隐藏 IME 窗口参与所属窗口组解析后把主窗留在普通层；原生全屏期间层级交由后端管理，不覆盖它的临时层级。主窗口首次隐藏时可独立显示使用准备类辅助窗；需要已显示父窗的关联延后到父窗首帧提交。Wayland 在父窗取消映射时清除关联，因此每次重新显示后首帧提交都会恢复关联；不等待 GPU completion 或阻塞 UI。关联在子窗原生资源之前释放，父窗关闭时仍先关闭其子窗。初始化关联失败沿现有 `OpenFailed`／窗口创建请求错误报告。原生验收入口为 `cargo run -p nana-ui --example auxiliary-window-probe --features hosted,bundled-fonts,reorder-list`：初始隐藏主窗并显示使用准备，stdin 的 `main/top/normal/hide/show/focus/minimize/restore/close/reopen/quit` 驱动真实宿主；JSON 模式与焦点事件须结合目标平台的实际窗口顺序检查。

贴底窗口（`WindowRole::Underlay`，必须带 `parent`，不能是模态）：一扇具有独立 surface 的原生窗口，始终盖住父窗的客户区、紧贴在父窗正下方（与父窗同一置顶层级），随父窗移动、缩放、全屏、最小化与隐藏，不接收输入也不激活，点击都落在上面的父窗。用途是把一扇看起来的窗口拆成两扇原生窗口：父窗是透明的界面层，贴底窗口画画面；它有自己的标题，录屏软件能单独列出并捕获它，捕获里没有父窗的界面。宿主按父窗填几何，并强制透明、无阴影、不进任务栏、不持久化几何、没有无障碍树（父窗的树才是读屏读的那份）；父窗遮住它时它照常出帧。macOS 保持两扇窗口相互独立，避免 ScreenCaptureKit 的 `includeChildWindows` 将整个原生关联组（包括界面）带入捕获；由主线程 AppKit move / resize 通知同步校正后层，在原生操作内完成跟随，不等应用事件队列或重绘。焦点、应用激活、最小化与还原通知同步显隐和顺序，宿主继续在模式与显隐变化时校正。父窗阴影仍以父窗形状为准，但其原生 companion 改挂在贴底窗口下方；关闭贴底窗口时恢复到父窗下方，保持界面、画面、阴影的顺序。包含子窗的捕获只会额外包含阴影 companion，不会带入界面；关闭 `includeChildWindows` 则仅取画面自身的 surface。Windows 不归父窗 own（own 的窗口在父窗之上），也不是 `WS_EX_TOOLWINDOW`（OBS 的窗口列表会滤掉）：父窗的子类在 `WM_WINDOWPOSCHANGED` 里同一条消息内把它放到父窗之后，最小化或隐藏时用 DWM cloak 藏起，它自己的子类保证 `WS_EX_NOACTIVATE`、`HTTRANSPARENT`，被重排时仍插在父窗之后。其他平台打开失败（`Unsupported`）。真机入口：`nana-ui` 的 `underlay-probe` 示例（`UNDERLAY_PROBE_STEPS=1` 自动移动、缩放、最小化再还原）。

macOS 上带有贴底窗口的父窗自动使用 `LiveFrameMove`，让界面与后层在同一次输入处理中更新位置。系统原生拖动先移动界面、再发送 move 通知，独立后层即使在通知内同步也可能看起来落后；因此此时不进入 AppKit 的原生拖动循环，也不使用原生拖动的贴边或 Spaces 手势。关闭贴底窗口后恢复 descriptor 原有的拖动策略。窗口仍保持捕获独立，移动不要求新 drawable 或 GPU 等待。

macOS 的几何快照及自管移动开始时通过 `nana-window::native_window_maximized` 只读查询 AppKit 的 zoom 状态；无标题栏或不可缩放的窗口返回未最大化，全屏也不记作最大化。几何读取不得临时修改样式或 frame，否则贴底窗口会在 move / resize 通知中再次生成通知并形成事件循环。`underlay-probe` 对几何未变的连续通知设回归断言。`nana-window` 的 `underlay-native-probe` 在真实 AppKit 窗口上验证捕获组独立、64 次移动和缩放无需手动 `sync` 或事件泵即可同步、阴影顺序，以及释放后的通知解绑与隐藏。

IME：焦点进可编辑字段时 `Window::request_ime_update(Enable)` 一次（hint / purpose、caret 盒、非密码的 surrounding text）。之后 caret 或 surrounding 变化走 `Update`，和上次应用的状态相同就不发。换了字段（owner）或 purpose 才开新会话：先 `Disable` 再 `Enable`。同一字段一时给不出 caret 或 surrounding（编辑后、新排版之前）沿用会话里的上一个值，不拆会话：拆会话会取消正在组的字。只有多出一种能力才重开。离开可编辑字段后 `Disable`。原生窗口失焦时 Runtime 取消预编辑、保留字段焦点；宿主记下预编辑重置，得焦也重置，不能只忘记已应用状态再把 `AlreadyEnabled` 降为 `Update`。同一轮内失焦再得焦也必须保留重置边沿。有编辑字段时恢复会话，无编辑字段时不启用；不按 key-window 状态持续屏蔽 IME，避免候选窗妨碍编辑。macOS 只对当前 key 窗口取消原生转换：旧窗口的失焦消息出队时，新窗口可能已激活，不能通过失焦客户端取消当前转换会话；旧窗口再次得焦时必须重置，且在重置或禁用、替换会话之前，由 `nana-window::discard_native_ime_preedit` 调用文本客户端的 `unmarkText`：先清除视图的 marked range，再由 winit 取消输入上下文的 `discardMarkedText` 并回到 Ground，且不提交旧文字；不能只取消上下文而保留客户端 marked range；仅清 winit 的 marked-text 缓冲不足以取消简体拼音的旧预编辑。同一编辑字段及能力未变时保留 AppKit 的活动输入上下文，通过 Update 同步；不要在 unmarkText 后再次关闭重开同一会话。Windows 先在 winit 的锁外对输入上下文发 `ImmNotifyIME(NI_COMPOSITIONSTR, CPS_CANCEL)` 再 Disable：winit 持窗口状态锁调 `ImmAssociateContextEx`，IMM 结束活动组字时同步回送 `WM_IME_ENDCOMPOSITION`，窗口过程再取同一把锁会卡死（上游修复见 [winit#4798](https://github.com/rust-windowing/winit/pull/4798)，升级到含该修复的版本后可去掉这一步）。其他后端通过 Disable / Enable 取消原生预编辑。路由时宿主只记下 Runtime 要的状态，到这一轮的 `about_to_wait` 末尾才发给窗口：按键和组字消息正在处理时调 IME 会重入窗口过程（winit 的 Win32 后端持有窗口状态锁调 IMM，IMM 同步回送的消息再取同一把锁就会卡死）。winit 的空 `Ime::Preedit`（不论 cursor 是否为 None）表示清除预编辑，桥接必须发 `CompositionInput::End`；不能发空 Update，否则 Runtime 会重新进入空组字并阻断全选等编辑操作。平台附在 Command 或 Control（不含 AltGr）快捷键上的文字不能作为输入插入，即使快捷键操作因选区已满足而无变化；仅抑制同序号附带文字，保留按键本身的应用路由。原生请求或启用数据校验失败时通过 `HostFailure::ImeDispatch` 报告，并撤销已应用缓存，不能静默认定会话已经启用。候选框相对 caret。不相对系统非客户区。AccessKit 增量更新与视觉几何同一套 layout box。composition 期间不得出现悬空 `parent_and_index`。

透明 Alpha（`settings.transparent`）强制 `MaterialEffect::Transparent`。不会改试 Mica / Acrylic。失败只能回不透明实色。并带 `MaterialFallback`。真机入口：`nana-ui` 的 `transparent-window` 示例。

透明客户区在 Windows 上只有走合成器才成立：DX12 的普通 HWND 表面只协商出 `Opaque`，所以要透明的程序必须让 `gpu_backend_policy()` 返回 `GpuBackendPolicy::CompositionCapable`（`startup_window_material_mode()` 也返回 `Transparent`，让第一帧与真实表面一致），否则结果只能是 `Solid` + `NativeMaterialUnavailable`。`transparent-window` 示例两者都声明，并在每次 `Ready` 与 `Resized` 时向 stdout 写一行 JSON：申请的材质、实际 `MaterialOutcome`、alpha 模式、物理尺寸与缩放。`scripts/validate-transparent-window.ps1` 在它身后放一块品红窗体，截取初始尺寸与三次缩放后的窗口，量出背景透出的比例与文字像素，并要求观察结果与上报的 outcome 一致；有第二块显示器时再把窗口移过去，记录缩放变化。

2026-11-23 实测（Windows 11 企业版 25H2 build 26200.9974，RTX 5060 Ti + Intel 核显，主屏 96 DPI、第二屏 120 DPI）：示例声明合成能力前，申请透明得到 `Solid` + `NativeMaterialUnavailable`、alpha `Opaque`，截图里背景不透出，outcome 与观察一致；声明后得到 `Transparent`、alpha `PreMultiplied`，初始与 1184×761、684×441、984×661 三次缩放后客户区都透出背景、文字清晰，移到 120 DPI 屏后缩放报 1.25、outcome 与 alpha 不变。没有测到的组合：Vulkan 与 GL 后端、不支持 DirectComposition 的系统、关闭透明效果的系统设置。

## 菜单栏

原生应用菜单栏是**唯一画不进界面树**的桌面 chrome：macOS 上它属于应用而不是窗口。住在系统菜单条里。所以它在 `nana-window`。用一份平台中立的模型描述（`MenuBar` / `Menu` / `MenuEntry` / `MenuShortcut`。模型本身在 `nana-ui-core`。纯数据）。

应用**声明**菜单。宿主**安装**它：调用 `window.set_menu_bar(bar)`。普通控件拿不到窗口句柄。而 Windows 的菜单属于窗口。所以安装必须由持有窗口的 Scene host 做。和 `SetIcon` 同一条路。

选中项通过 `take_menu_activations()` 回来：每帧 drain 一次。拿到的是 `MenuEntry::Item` 的 `id`。**框架只报告用户选了哪一项。这个 id 是什么意思仍由应用决定**。与 `SecondaryPress` 同一原则。参照 `examples/component-gallery`：菜单 id 被映射成和界面操作完全相同的业务消息。

平台支持不对等。`menu_bar_support()` 如实上报。不假装：

| 平台 | 结果 | 说明 |
| --- | --- | --- |
| macOS | `System` | 系统菜单条。第一个菜单落在应用菜单位置，放应用级命令。无需窗口，也可直接用 `install_application_menu_bar` |
| Windows | `InWindow` | 窗口内的 `HMENU`。选中经 `WM_COMMAND`，由 `SetWindowSubclass` 挂的钩子取回 |
| 其它 | `Unavailable` | 什么都不装。把这些命令放进界面里 |

`installed_menu_bar()` 读回平台实际持有的菜单（macOS）。供宿主自检。`crates/nana-window/examples/menu-probe.rs` 就是用它做真机验收的。

要画在界面里、跟随主题的菜单栏（自绘标题栏、Linux），用运行时组件 [`AppMenuBar`](/components/app-menu-bar)。它读同一份模型，选中项进同一个 `take_menu_activations()` 队列。

菜单是整体替换：再调一次 `SetMenuBar` 换掉整条。没有增量条目 API。重建一个菜单很便宜。而跨三个平台做 diff 不便宜。

## 托盘

托盘图标和菜单栏一样画不进界面树：macOS 上是菜单栏右侧的图标，Windows 上是通知区域的图标。它属于应用，不属于窗口：应用的窗口都点不到（鼠标穿透、隐藏）时，用户靠它找回应用。

`install_tray(&Tray, wake)`（或返回完整状态与不可用原因的 `install_tray_with_outcome(&Tray, wake)`）显示托盘。`Tray` 是纯数据（支持 `Default`）：悬浮提示、主 PNG 图标、`monochrome_light_icon_png` / `monochrome_dark_icon_png` 单色深浅变体（省略时在 `template_icon: true` 下自动按 alpha 生成黑白遮罩）、菜单（和菜单栏同一份 `MenuEntry` 模型）、`attention: TrayAttention`（`Active` / `Passive` / `NeedsAttention`，可在运行中通过 `set_tray_attention` 原位更新）、Windows 与 Linux 上主键单击报告的 `primary`，以及 Windows 左键双击（`WM_LBUTTONDBLCLK`）报告的 `double_click`。选中项进同一个 `take_menu_activations()` 队列。选择可能发生在应用一帧都不画的时候，所以每排进一个 id 就调一次 `wake`：宿主在这里唤醒事件循环（例如给自己发一条程序消息），再去 drain。

再调一次 `install_tray` 是原位更新菜单、提示、注意状态与图标，图标位置不变；`remove_tray()` 撤掉。两者都在跑事件循环的线程上调用。

| 平台 | `tray_support()` | 说明 |
| --- | --- | --- |
| macOS | `MenuBarExtra` | `NSStatusItem`。点击总是打开菜单，`primary` 不起作用。根据菜单栏深浅选用对应单色变体或 `template_icon` alpha 模板 |
| Windows | `NotificationArea` | `Shell_NotifyIcon`。右键打开菜单；设了 `primary` 时左键报告那个 id，否则左键也打开菜单；`double_click` 响应 `WM_LBUTTONDBLCLK`。按 `SystemUsesLightTheme` 与 `SM_CXSMICON` 适配任务栏深浅和 DPI（响应 `ImmersiveColorSet` / `WM_DPICHANGED`）；资源管理器重启（`TaskbarCreated`）后自动加回 |
| Linux | `StatusNotifierItem` | `org.kde.StatusNotifierItem` + `com.canonical.dbusmenu`（`zbus`）。安装时探测会话总线及 `org.kde.StatusNotifierWatcher`（500 ms 超时）；缺失 watcher 时返回 `TraySupport::Unavailable` 并记录原因，不挂起或 panic。安装后跟随 watcher：面板重启后自动重新注册同一个条目 |
| 其它 | `Unavailable` | 什么都不装。把这些命令留在窗口里 |

`installed_tray()` 读回平台实际持有的提示与菜单条目（macOS、Linux；Windows 由 `Shell_NotifyIconGetRect` 确认 Shell 仍放置该图标，条目为已安装的内容），`crates/nana-window/examples/tray-probe.rs` 用它做真机验收，在 Windows 上还会驱动双击激活、`TaskbarCreated` 重新添加与主题 / DPI 图标刷新。`notification-probe` 对照 Windows 通知历史检查 toast，`cursor-probe` 从 `GetCursorInfo` 读回自定义光标的尺寸与热点。

## 桌面通知

`NotificationHost`（`RuntimeProgramContext::notifications()` 持有宿主装配好的共享实例）提供原生系统桌面通知，唤醒后经 `RuntimeProgram::notification_event`（或独立的 `NotificationHost::take_events()`）交付 `NotificationEvent::Activated { id, action_id }` 与 `NotificationEvent::Dismissed { id, reason }`：

| 平台 | `NotificationBackendKind` | 说明 |
| --- | --- | --- |
| macOS | `UserNotifications` | `UNUserNotificationCenter`。先检查 `NSBundle.mainBundle.bundleIdentifier`；无 bundle（如 CLI 测试或裸二进制）显式返回 `Unavailable`，绝不触碰会抛出 `NSInternalInconsistencyException` 崩溃的系统单例 |
| Windows | `WindowsToast` | `Windows.UI.Notifications.ToastNotificationManager`（XML Toast、Action 按钮、`SetTag` 原位替换与 `History` 撤回）。首次发送时把应用标识、名称和已注册的应用图标写入 `HKCU\Software\Classes\AppUserModelId\<id>`，未打包的应用才能以自己的名义通知；进程自己设过 AppUserModelID 时沿用它，由应用登记 |
| Linux | `FreedesktopNotifications` | `org.freedesktop.Notifications`（发送者名称默认取应用标识里的名称，`Notify`、`replaces_id`、动作按钮、RGBA `image-data` 与信号监听；正文按纯文本显示，服务端支持标记时自动转义，D-Bus 操作受 500 ms 超时保护）；没有守护进程、也无法由 D-Bus 激活时返回 `Unavailable`。守护进程退出时，它显示的通知以 `Dismissed`（`Unknown`）交付 |
| 其它 | `Unavailable` | 返回显式不可用原因，不上抛 panic |

Linux 的托盘、通知、系统设置、portal 对话框和文件管理器调用共用进程内的一条会话总线连接：通知守护进程按发送方连接投递信号，连接断开后还可能撤下它的通知，所以各服务不自己建连接

## 登录时启动

`login_item_state(&LoginItem)` 和 `set_login_item(&LoginItem, enabled)` 读写「登录时启动」。状态每次都从系统读：用户可以在系统设置里改它，应用不自己记。

`LoginItem` 给出条目的稳定 id、显示名和要启动的命令。命令可以是正在运行的可执行文件，也可以是启动它的程序（比如商店客户端）。

| 平台 | 存放位置 |
| --- | --- |
| Windows | 当前用户的 `Run` 注册表项，值名是 `id` |
| macOS | 13 及以上的主应用登录项（`SMAppService`）。登记的是正在运行的应用包，命令不起作用；不从应用包运行时是 `Unavailable` |
| Linux | `$XDG_CONFIG_HOME/autostart/<id>.desktop` |

## 单实例

`NanaApplication::builder(identity).single_instance()` 让同一个数据目录只有一个实例在运行。再次启动时，新进程把命令行和工作目录交给正在运行的实例，`run` 不开窗口、不创建程序，直接返回 `Ok(())`。

正在运行的实例通过 `launch_requested(LaunchRequest)`（`ApplicationState` 与 `RuntimeProgram` 都有）收到它。默认实现是 `RuntimeProgramUpdate::present(WindowId::PRIMARY)`：显示、还原并聚焦主窗口，关闭后藏进托盘的应用不用再写。要打开文件或链接的应用自己实现，从 `arguments` 取参数；其中的相对路径以 `working_directory` 为基准。实例还在启动时收到的请求，等主窗口显示后再交付。

- 界限是 `ApplicationPaths::data`：两份便携版、两个系统用户各自运行自己的实例。文件放在别处的应用用 `single_instance_in(directory)` 指定那个目录。
- `run` 之前的代码在第二个进程里也会执行。数据目录里的文件在程序里读写，不要放在 `run` 之前。
- 实例退出时不再接受请求。这时启动的进程等它写完并结束，再自己成为实例。应用要重启自己时，在 `run` 返回之后再启动新进程。
- 实例崩溃不留痕迹，下一次启动照常运行。
- 另一个实例在运行、10 秒内都没有回应时（例如它在同一用户的另一个登录会话里），`run` 返回 `HostedRunError::Startup`，不再开第二个。
- 系统拒绝加锁或通信时，应用照常运行，不受单实例保护，并记一条 `host.single_instance_unavailable` 故障。

| 平台 | 送达方式 | 把窗口带到前面 |
| --- | --- | --- |
| Windows | 发给隐藏窗口的 `WM_COPYDATA` | 新进程把前台权限让给正在运行的实例 |
| macOS | Unix 套接字 | 直接启动可执行文件时生效。从 Finder 或 Dock 再次打开应用包由系统处理，不会启动第二个进程，也不产生 `LaunchRequest` |
| Linux | `$XDG_RUNTIME_DIR` 里的 Unix 套接字 | X11 由窗口管理器决定。Wayland 不允许应用自行聚焦：请求照常送达，窗口不会自动到前面 |

自己组装宿主时用 `SingleInstance::claim(directory, &request)`，把 `inbox()` 交给 `StartupOptions::with_launches`，并持有 `SingleInstance` 到最后一次写入之后。示例见 `crates/nana-ui/examples/single-instance.rs`。

## 系统请求退出

用户按 ⌘Q、用应用菜单或 Dock 退出，以及注销、重启、关机时，是系统要应用退出。程序的 `handles_quit()` 返回 `true` 后，宿主把这类请求交给程序，不再由系统直接结束进程。默认是 `false`，行为与系统一致：应用立即结束，程序收不到通知。程序建好之前（启动画面期间、`Staged` 的程序还没建好）也按默认处理。两种情况下宿主都会先正常关闭诊断会话再让系统结束进程，下次启动不会当成异常退出。

三个钩子在 `ApplicationState` 与 `RuntimeProgram` 上都有：

- `handles_quit()`：程序是否自己处理。
- `quit_requested(QuitReason, …)`：每次请求调用一次，在这里开始退出或询问用户。`QuitReason::User` 是用户要退出应用；`QuitReason::SessionEnd` 是会话要结束，时间有限，也可能没有人在场。
- `quit_reply()`：对请求的答复。请求交付后立即读一次；答 `Later` 时，之后每个宿主回合重读，直到程序退出、改答别的，或系统取消了这次请求。

| `QuitReply` | 含义 |
| --- | --- |
| `Proceed` | 现在退出，与 `RuntimeProgramUpdate::exit()` 相同 |
| `Later { reason }` | 还在收尾，系统先等着。做完后程序返回 `RuntimeProgramUpdate::exit()`，或改答 `Proceed` |
| `Cancel { reason }` | 不退出。会话要结束时，同时取消这次注销或关机（系统允许时）。以后仍会再次收到请求 |

`Later` 只用于自己会做完的工作。做完后改答 `Proceed`，应用才会在关机已被取消时继续运行；自己返回 `exit()` 则照样退出。要等用户回答时答 `Cancel`，用户决定后程序自己退出。`reason` 用应用的界面语言写，Windows 会把它显示给用户。

| 平台 | 用户退出 | 会话结束 |
| --- | --- | --- |
| macOS | 宿主接管请求，应用按自己的步骤退出，`run` 照常返回。对发起退出的一方，这次请求显示为已取消 | `Later` 让注销或关机等待应用，`Cancel` 取消它。应用退出后由系统结束进程，`run` 之后的代码不执行。等待期间应用不响应用户操作：⌘Q 没有反应，再来一个退出请求也不打断等待；只有代码直接调用 `terminate:` 才会不经询问立即结束进程 |
| Windows | 没有这种请求，关闭窗口走 `window_close_requested` | `WM_QUERYENDSESSION`。宿主最多等 4 秒，系统超过约 5 秒会显示「正在阻止关机」。仍是 `Later` 或答 `Cancel` 时，应用连同 `reason` 列在那里，由用户决定取消关机还是强制继续。用户取消时，宿主不再读这次请求的答复，应用继续运行，以后的请求照常送达；答 `Proceed` 时应用随即退出，之后用户取消这次关机，它也不会自己回来；用户选强制，或会话已确定结束时，剩下的时间很短，未写完的内容可能丢失 |
| 其它 | 不提供 | 不提供 |

应用自己设过 `NSApplicationDelegate` 时，宿主不替换它，也不交付请求，程序的 `handles_quit()` 返回 `true` 时记一条 `host.quit_requests_unavailable` 故障。这时由系统结束进程前关闭诊断会话，是应用自己的事。

## 路径规范化与显示

公共路径接口位于 `nana_ui::path`（底层为 `nana_ui_platform::path`）：

- `normalize_path(&Path) -> Cow<Path>` 不访问磁盘，仅在普通 Windows 路径与扩展路径语义相同时去掉 `\\?\`；UNC 转为 `\\server\share\…`。长路径、末尾点或空格、DOS 保留名、设备/卷路径及非 Unicode 路径保留原样。其他平台不改写路径。
- `canonicalize_path(path) -> io::Result<PathBuf>` 在 `std::fs::canonicalize` 后执行同一规范化；错误原样返回。它会访问磁盘，只在允许文件 I/O 的工作线程调用，不能用于 UI 格式化。
- `display_path(path, wrap_separators) -> String` 无磁盘访问。普通盘符和 UNC 显示省略扩展前缀（包括长路径），特殊名称和设备路径保留原拼写。`true` 会在分隔符后加入 U+200B，供窄卡片换行。

只读路径摘要使用 `display_path(path, false)`，交给 Runtime `PathText`、`LabeledValue::path_value` 或 `SettingsRow::path_hint`。它们按实际可用宽度和同一文本引擎测量省略中间目录，优先保留根与尾部；极窄时先舍弃父目录和根，再按 Unicode 字素缩短末尾名称并优先保留扩展名。完整值保持在无障碍树与悬浮 350ms 出现的换行 Tooltip 中，页面隐藏、park 或卸载会关闭提示。普通文字仍按原控件规则显示。

显示字符串只用于只读文字；文件访问、保存、复制、编辑、资源身份及安全目录检查继续使用真实路径。不要把带 U+200B 的文字写回设置、协议或剪贴板。`PathField` 的值及 `TextChanged` 原样传递；原生文件对话框仍返回真实路径，不执行显示格式化。

## 文件对话框

系统文件对话框需要父窗口句柄。macOS 挂成 sheet,Windows 需要 owner HWND。而句柄只在宿主层。所以对话框和菜单栏走同一条路:模型在 `nana-ui-core`(`FileDialogRequest` / `FileDialogResult` / `FileFilter`),应用通过 `WindowHandle::open_file_dialog` 请求。由宿主执行。控件仍然拿不到句柄:`PathField` 只发 `BrowseRequested`,由应用翻译成一个请求。

结果是**异步**的：宿主通过 `WindowEvent::FileDialogCompleted { id, result }` 回流并主动唤醒事件循环。`id` 是窗口身份。`result.id` 是应用的 `u64` 请求身份。应用保存请求对应的业务对象和编辑基线。再消费结果。没有全局结果队列。也无需每帧轮询。

每个窗口只能有一个活动对话框。拒绝通过独立 `WindowEvent::FileDialogRejected { id, request_id, error }` 回流。第二个不同身份的请求收到 `FileDialogError::Busy`。不会覆盖第一个请求。重复活动身份收到 `DuplicateRequest`。消费方保留原 pending。不把拒绝当作该活动请求完成。窗口关闭时活动请求收到 `WindowClosed`。宿主为每次打开分配内部 token。关闭后晚到的回调（包括窗口或请求 ID 重用）不会完成新请求。每个接受的请求只完成一次。宿主同时持有原生会话句柄。关闭时结束 macOS sheet、关闭 Windows worker 的 picker 或取消 portal/zenity。保留父句柄的 worker 不会留下可见孤儿窗口。

**取消不是错误**：`result.error` 为 `None` 且 `paths` 为空。可观察的平台/线程错误通过 `FileDialogError::Platform` 返回。不支持的目标返回 `Unavailable`。Windows 上用户关闭对话框是 `HRESULT_FROM_WIN32(ERROR_CANCELLED)`。其它 HRESULT 是 `Platform`。两者不混用。`PickFolders` 和 `OpenFiles` 返回多个路径。其余返回单路径或取消。过滤器、初始目录和保存文件名保留在请求中。不存在或不可访问的初始目录会被跳过。对话框落在系统默认位置。不把这种情况当成取消。

| 平台 | 执行方式 |
| --- | --- |
| macOS | 主线程 `NSOpenPanel` / `NSSavePanel` sheet，回调完成；支持文件、多个文件、目录、多个目录和保存 |
| Windows | 独立工作线程上的 `IFileOpenDialog` / `IFileSaveDialog`，父窗口为 owner HWND；`FOS_PICKFOLDERS` 选择目录；不阻塞宿主渲染 |
| Linux | 独立 portal 工作线程，带父窗口标识；响应在打开前订阅并按实际返回的 request path 关联，兼容旧 portal；不可用时沿用可取消并回收子进程的 zenity fallback |
| 其它 | 返回 `Unavailable`，不静默悬挂 |

**选中的文件类型**：`result.selected_filter` 是关闭时选中的类型在 `request.filters` 中的下标（从 0 开始）。Windows 来自 `IFileDialog::GetFileTypeIndex`（原生从 1 开始，超出请求范围记为 `None`），打开和保存都报告。Linux portal 来自响应里的 `current_filter`：先按名称和模式整体匹配请求发出的过滤器，再按名称匹配；旧 portal 不返回时为 `None`。macOS 的 panel 只有合并后的扩展名列表，zenity 不输出所选类型，两者都是 `None`。目录选择不应用过滤器，请求没有过滤器、取消或失败时也都是 `None`。宿主或测试注入结果用 `FileDialogResult::selected(..).with_selected_filter(..)`；无头宿主用 `HeadlessFileDialog::SelectWithFilter(paths, index)`。`FileDialogRequest` 和 `FileDialogResult` 标为 `#[non_exhaustive]`，通过构造器和 builder 建立。

**保存类型联动**：Windows 保存对话框订阅 `IFileDialogEvents`。`OnTypeChange` 把 `SetDefaultExtension` 换成新类型的第一个具体扩展名，并且只在可见文件名以请求中某个类型的扩展名结尾时把它换成新类型的扩展名；`v1.2` 这类名字里的点不算后缀，留给默认扩展名处理。通配类型（`*`）保持原默认扩展名和文件名。macOS、portal 和 zenity 不做联动，由各自的原生行为决定。

**强制后缀**：`FileDialogRequest::enforce_extension(true)` 只作用于保存，默认关闭。完成时由 `FileDialogRequest::apply_extension_policy` 处理：文件名不以所选类型的某个扩展名结尾（比较末尾、忽略大小写）时追加该类型的第一个扩展名，不会用 `Path::with_extension` 截掉 `v1.2` 的 `.2`。平台没报告所选类型时，以请求中任一扩展名结尾即可，否则追加第一个类型的扩展名；通配类型接受任何名字。各平台的完成回调和无头宿主都经过这一步。Windows 还在 `OnFileOk` 里预先计算：补后缀后的文件已存在（或无法判断）时，把补好的名字填回对话框并返回 `S_FALSE` 保持打开，再次保存时原生覆盖确认针对的就是实际写入的文件；不存在时直接关闭，由完成回调追加。macOS 的 `NSSavePanel` 不允许其它类型，自身会补后缀，策略通常无事可做。portal 和 zenity 的覆盖确认只针对用户输入的名字：追加后的文件若已存在，不会再有原生确认，应用写入前需要时自行检查。

Linux portal 返回 URI 数组。可保留路径中的换行。zenity fallback 多选采用换行分隔的 CLI 输出。文件名本身包含换行时无法无歧义拆分。单选只剥离一个协议结尾换行。保留实际文件名。该 fallback 多选边界不能作为任意路径支持通过的依据。

`describe_configured_dialog(&request)` 读回平台实际配置（标题、起始目录、扩展名）。不呈现对话框。`crates/nana-window/examples/file-dialog-probe.rs` 检查这部分配置。macOS 从 AppKit panel 读回三项。Windows 起始目录来自 `GetFolder`。`IFileDialog` 没有 GetTitle / GetFileTypes。标题是 `SetTitle` 成功后的回显。目录选择不应用过滤器（因此扩展名为空）。也不应用预填文件名。真实交互使用 `crates/nana-ui/examples/hosted-file-dialog-probe.rs`：在应用窗口内覆盖五种选择、重复与忙碌拒绝、取消、窗口退出；`save-typed` 用两个类型和 `enforce_extension` 检查类型联动、`selected_filter` 与补后缀（输入 `v1.2`、切换类型、覆盖已有文件）。并观察对话框打开时持续 `window_frame_presented`。配置检查和交叉编译不能代替各平台原生交互验收。

## 在文件管理器中显示

`reveal_in_file_manager(&path)`（`nana_window` 与 `nana_ui` 的 `hosted` 特性导出）在系统文件管理器里显示一个路径：文件在其所在目录中被选中，目录被打开。文件管理器是另一个进程，不需要父窗口句柄。调用把请求交出去就返回，不等文件管理器本身。

| 平台 | 执行方式 |
| --- | --- |
| macOS | `/usr/bin/open -R` 选中文件；普通目录用 `open` 打开。带扩展名的目录（`.app` 等包）也用 `-R` 选中，避免被 `open` 启动或交给应用 |
| Windows | 先调用 `AllowSetForegroundWindow(ASFW_ANY)` 向外壳进程移交前台激活权限；随后在 STA COM 上下文中以 `ShellExecuteW`（`open`、`SW_SHOWNORMAL`）打开目录，以 `SHOpenFolderAndSelectItems` 选中文件；若外壳移交失败，再退回 `explorer.exe /select,"<path>"` 或 `explorer.exe "<path>"`（原样传参，忽略退出码 1）。路径先转成绝对路径并经公共 `normalize_path` 安全规范化，普通路径使用反斜杠，需保留扩展语义的路径不强行去前缀 |
| Linux | 工作线程上调用 `org.freedesktop.FileManager1` 的 `ShowItems`（文件）/ `ShowFolders`（目录）；没有服务应答时退回 `xdg-open` 打开目录（文件则打开其父目录）。这一步的失败不回传 |
| 其它 | `RevealError::Unavailable` |

路径不存在返回 `RevealError::NotFound`，不启动任何进程。读不到元数据或启动进程失败返回 `RevealError::Unavailable(原因)`。子进程在后台线程回收，不留僵尸进程。单元测试只覆盖路径分类和各平台拼出的命令，不启动文件管理器；真实显示需要在目标平台上手动确认。

`select_in_file_manager(&path)` 走同一条路，但目录也和文件一样：在上一级里被选中，不是被打开。没有上一级的路径（`/`、盘符根）照旧打开。Linux 退回 `xdg-open` 时只打开上一级，选不中。

## 打开文件和网址

`open_path(&path)` 用系统默认程序打开一个文件或目录，等同在文件管理器里双击；程序会**被运行**，来历不明的路径先自己检查。`open_url(&url)` 用登记了这个协议的程序打开一个绝对网址：网页进默认浏览器，`mailto:` 进邮件程序。两者和上面一节一样由 `nana_window` 与 `nana_ui` 的 `hosted` 特性导出，不需要窗口句柄，交出去就返回。

| 平台 | 执行方式 |
| --- | --- |
| macOS | `/usr/bin/open` |
| Windows | `AllowSetForegroundWindow(ASFW_ANY)` 后在 STA COM 上下文中调 `ShellExecuteW`（`open`、`SW_SHOWNORMAL`）。文件的工作目录是它所在的目录 |
| Linux | `xdg-open` |
| 其它 | `OpenError::Unavailable` |

目标整串作为一个参数传，不经过命令行外壳，所以网址里的 `&`、`|` 不会多执行一条命令。`open_url` 只收绝对网址，交出去的是规范化后的写法；`file:` 和盘符路径（`C:\…`）返回 `OpenError::InvalidUrl`，文档里的链接不能借它运行本机程序。其余协议照登记的程序走，展示不可信链接的应用要自己决定放行哪些协议。

| 错误 | 含义 |
| --- | --- |
| `NotFound` | 路径不存在，没有启动任何进程 |
| `AccessDenied` | 没有访问权限 |
| `InvalidUrl` | 不是 `open_url` 接受的网址 |
| `NoHandler` | 没有登记能打开它的程序，只有 Windows 会报回来 |
| `Unavailable(原因)` | 系统的打开服务起不来 |

macOS 和 Linux 上，`open` / `xdg-open` 启动以后的失败不回传。子进程在后台线程回收，不留僵尸进程。单元测试覆盖参数、网址筛选、Windows 错误码和 Linux 的回收，不真的打开程序；真实打开需要在目标平台上手动确认。

## 图标

任务栏、exe、Dock 上的图标是应用身份。不是界面里的 `Icon` 字形。

- Rust：`register_application_icon`。或 `WindowDescriptor::icon` / `WindowHandle::set_icon`
- 未设置时用默认几何标记。不要把它当品牌
- 应用总是注册自己的图标时，可打开 `nana-ui` 的 `no-default-app-icon`：默认标记（约 1 MB PNG）不再链接进二进制，没有图标的窗口沿用平台默认。只由应用本身打开，库不要打开。打包时的默认 ICO/ICNS（`embed_windows`、`encode_icns`）不受影响
- Windows exe 可在 `build.rs` 里 `nana_app_icon::embed_windows()`
- macOS Dock：`nana_window::set_application_icon_png`。`.app` 由 `nana-packager` 生成（见[打包与分发](/reference/packaging)）

## 打包

发布产物用 `dist` 档。不是 `release`。更不是 `debug`：

```bash
cargo build -p component-gallery --bin component-gallery --profile dist
cargo run -p nana-packager -- macos-app --exe target/dist/component-gallery --name NanaUI --identifier dev.nanaui.gallery --out target/dist
```

`dist` = `release` + `lto = "fat"` + `codegen-units = 1` + `strip = "symbols"` +
`panic = "abort"`。`release` 保持原样。CI 和 benchmark 继续快速迭代。

`macos-app` 只生成一个裸 `.app`。用来取代原来的 `nana-package-app`。完整的产品包（资源包、manifest、Steam/安装包布局、最终产物校验）用 `nana-packager package`。见[打包与分发](/reference/packaging)。两者默认都会再跑一次 `strip -x`（`--no-strip` 可关掉）。可执行文件里有溢出检查的 panic 文本时会警告（debug 构建一定有。个别目标的 release 构建也可能有）。并记入 manifest 的 `debug_assertions_suspected`。曾经有一个 108 MB 的 `.app` 就是误打了 debug 构建。其中 55 MB 是符号表。

用 `scripts/report-artifact-size.py <artifact>` 逐段核对体积：它会数出二进制里内嵌了几份字体。发现 debug 构建时也会报警。

CI 的 `dist-size` job（macOS arm64）构建 `reactive-sfc` 的 dist 版本，用 `scripts/check-dist-size.py` 对照 `scripts/baselines/dist-size.json` 里按平台记录的字节数，超出 5% 就失败。体积有意变化时，在该平台构建后跑 `python3 scripts/check-dist-size.py --update`，把新记录和原因（写进 `scripts/baselines/README.md`）一起提交。

## 材质

通过 `RuntimeProgram::window_material_mode` 申请**一种**系统效果。Appearance 设置在宿主提供时可选 Mica / Acrylic / Vibrancy。失败回实色。并给出原因。不会改试另一种。

| 平台 | 可申请 | 失败时 |
| --- | --- | --- |
| macOS 10.10+ | 指定的 Vibrancy / UnderWindowBackground | 不透明主题背景 |
| Windows 11 | 指定的 Mica **或** Acrylic | 不透明主题背景 |
| Windows 10 1809+ | 指定的 Acrylic | 不透明主题背景 |
| Linux | 无系统模糊 API | 不透明主题背景 |

`Translucent` 只开窗口透明。不等于模糊。透明窗口和系统模糊是两件事。

透明（`Transparent`）窗口在 macOS 上关掉系统阴影。切回实色时恢复。AppKit 按窗口 alpha 生成阴影。透明窗口里画了什么（角色轮廓、羽化光晕）它就沿着描一圈。还会和应用自己给卡片画的阴影叠成两层。Windows 上透明窗口本来也没有系统阴影。边缘由应用自己画。Vibrancy 铺满整窗。阴影照常保留。

当前 macOS 在 GPU 窗口上申请 Vibrancy 可能拿不到系统效果（金属层会盖住系统材质）。Windows 的透明客户区和 Mica / Acrylic 以真机为准。编译通过不等于那台机器上看起来对。对照 `crates/nana-ui/examples/transparent-window.rs`。

原生材质由 `nana-window` 执行：`apply_system_material` / `apply_hosted_system_material`。`run_runtime` 会给主窗口和每个工具窗口分别应用、刷新和清理。主题或材质切换会先清掉旧效果再按当前请求重试。设备恢复后按当前请求重新应用。native 成功时。侧栏/主区/标题栏的覆盖色来自 Runtime Style Model（`ThemeTokens::with_backdrop`）。不是整窗清屏。

## 多窗口

普通应用通过 `context.windows()` 创建窗口。通过 `context.window()` 控制当前窗口。`WindowHandle` 可克隆并发送给工作线程。不持有原生窗口。所有操作排队回到窗口线程。尺寸和位置使用逻辑坐标。

```rust
// 工作线程；在异步代码中也可以用 .await。
let window = service.create_window(WindowDescriptor {
    title: "Notes".into(),
    initial_size: (480.0, 320.0),
    minimum_size: (240.0, 120.0),
    system_caption: true,
    ..Default::default()
}).wait()?;
window.set_title("Preview").wait()?;
window.set_size((640.0, 480.0)).wait()?;
window.close().wait()?;
```

`WindowDescriptor` 的字段全部公开。并且会随平台能力继续增加（`shadow`、`host_managed_drag` 都是这样加进来的）。构造时总是以 `..Default::default()` 或 `WindowDescriptor::new(...)` 的 builder 收尾。逐字段写满的结构体字面量在下一次加字段时就会编译失败。

创建结果仅在隐藏原生窗口、Surface、输入状态和应用文档初始化成功后完成。失败会回滚。不发送 `Ready`。主窗口配置了 Early Splash 时是例外：窗口带着 Logo 先显示。设备和程序在其后就绪。失败时撤下 Logo 并关窗。见 [两阶段启动](/reference/startup)。`ApplicationState::build` 为每个窗口构建独立文档。自定义 `RuntimeProgram` 在 `initialize_window` 中完成构建。在 `discard_window` 中撤销失败的应用状态。成功后才注册并按 `WindowDescriptor::visible` 显示窗口。

窗口 id 由服务分配。应用用 `WindowDescriptor::tag` 声明这扇窗口是哪种文档。不要靠创建请求的顺序去对应 id。标识对宿主不透明。从 `RuntimeProgramContext::window_tag()` 读回：`initialize_window` / `ApplicationState::build` 构建文档时。以及之后该窗口的每个回调（包括 `Ready`）都能读到。窗口关闭后为 `None`。按 id 持有的状态在 `window_closed` / `discard_window` 里清理。

```rust
let character = service
    .create_window(WindowDescriptor::new("角色").tag("character"))
    .wait()?;

fn build(&mut self, window: &mut ApplicationWindow, context: &RuntimeProgramContext<Message>) -> Result<(), Error> {
    match context.window_tag() {
        Some("character") => build_character(window),
        Some("tracking") => build_tracking(window),
        _ => build_main(window),
    }
}
```

程序自选 `WindowId` + `WindowCommand::Open` 仍只是框架适配器（Dock）的通道。普通应用不需要它来区分窗口种类。

操作返回 `WindowRequest<T>`。支持 `.await`、工作线程 `.wait()` 和窗口线程非阻塞的 `try_take()`。在窗口线程调用 `.wait()` 返回 `HostThreadWait`。不阻塞事件循环。待处理窗口请求最多 1024 个。队列满时立即返回 `QueueFull`。调用方可等待已提交请求完成后重试。关闭后的 handle 返回 `WindowClosed`。宿主释放后返回 `HostStopped`。身份及世代检查防止旧请求作用于重新创建的窗口。

主窗口与附加窗口共用注册表和 Device/Queue。每个窗口独立持有 Surface、输入、IME、文档和渲染目标。同一纹理格式的窗口共用一个 Scene painter。各文档的 compositor motion 描述符按 `MotionDescriptorStore::source` 与结构 epoch 识别。切换绘制窗口时重新上传。不会读到另一窗口的动画。默认关闭一扇窗口只释放该窗口及其原生子窗口。standalone 最后一扇窗口关闭后退出。应用仍可显式返回 `RuntimeProgramUpdate::exit()` 关闭整个应用。

`ApplicationState::window_event` 和 `RuntimeProgram::window_event` 接收框架窗口事件。指针、键盘输入通过 `RuntimeProgram::input_event` 的 `RoutedInput` 接收。附带命中与处理结果。按键、指针按下与滚轮在派发之前先经 `RuntimeProgram::claim_input`（捕获阶段），程序可认领它们不让控件收到。同一输入不重复派发。缩放变化通过带新 `scale_factor` 的 `Resized` 通知。

### 事件与命令的先后

程序在 `window_event` 等钩子里返回的 `window_commands` 按顺序逐条执行。一条命令引出的事件（`Close` 引出 `Closed`，`Open` 引出 `Ready` 与首次 `ModeChanged`），以及程序对这些事件的回答，都在这条命令之后、同一批的下一条命令之前处理完。因此 `[Close(a), Open { id: a, .. }]` 会先交付旧窗口的 `Closed`，再打开新窗口。窗口关闭后不再收到此前排队的事件，`Closed` 是它的最后一个事件。

宿主逐个执行这些事件和命令，钩子不会嵌套调用，回答再多也不占用调用栈。连续互相引出的回答超过四层时，其余的留到后面的轮次继续，不会丢弃；程序和宿主一直互相应答（例如收到 `Resized` 就发 `SetMaximized`）时，输入、消息和绘制照常进行，但会持续占用一部分 CPU。连续多轮都没有处理完时，宿主记一条 `host.window_events_unsettled` 故障，消息依次列出最近的事件和命令及其窗口。

`cargo run -p nana-ui --example window-event-order --features hosted,bundled-fonts` 在真实窗口上自动检查这些顺序。

### 指针在场

`WindowEvent::PointerPresenceChanged { id, inside }` 报告悬停指针（鼠标、笔）是否在该窗口客户区内。只在变化时发送。供按指针显现 chrome 的应用使用。不需要轮询光标。输入流里的离开仍归一化为 `PointerPhase::Cancel`。与手势取消无法区分。所以不要用它推断在场。

- 触摸接触不报告在场。
- 宿主发起原生拖窗（标题栏拖动、`WindowHandle::begin_drag`）时。平台移动循环产生的离开被扣下。直到平台再次报告该指针。拖动被屏幕边缘挡住后指针离开窗口的情形。要等指针回到窗口再离开才会报告。
- host 自管的窗口移动（`LiveFrameMove`）期间不报告在场变化：窗口跟着指针走。每次越过自己原来的边界都是窗口离开指针。不是指针离开窗口。
- 指针被捕获时。客户区外的移动不会把状态改回在场。
- `WindowHandle::set_visible(false)` 隐藏窗口时报告一次离开。窗口被最小化或完全遮挡（平台报告 occluded）时同样报告一次离开。平台未必会发出这次离开。被遮挡期间 Forward 穿透不采样该窗口。重新露出后等平台再次报告指针才回到在场。
- Forward 穿透由宿主采样全局指针。在场随采样结果更新。采样不可用的平台（Wayland）报告为不在场。
- 有模态子窗口时父窗口仍报告在场。指针事件本身继续交给模态链处理。

### 减少动态效果

本节与其后四节（高对比、减少透明度、文字大小、滚轮滚动量）共用一个平台接口 `nana_window::SystemSettings`：每种设置一个读取函数，`SystemSettings::observe(waker)` 安装平台监听与事件循环唤醒器，`SystemSettings::take_changes()` 返回自上次调用以来可能变化的设置集合（`SystemSettingChanges`，每个 `SystemSetting` 一位）。宿主在每次 `about_to_wait` 取走这个集合，重新读取被标记的设置，只为确实变了的值发送事件。

`RuntimeProgramContext::reduced_motion()` 返回系统是否要求减少动态效果。窗口创建时读取。用户在运行中切换时。宿主向每扇窗口发送 `WindowEvent::ReducedMotionChanged { id, reduced }`。之后的回调上下文读到新值。应用据此选择过渡时长或关闭位移。NanaUI 不替应用改写已声明的动画。

- Windows：读取「在 Windows 中显示动画」（`SPI_GETCLIENTAREAANIMATION`。关闭即减少动态效果）。宿主窗口子类收到 `WM_SETTINGCHANGE`（`SPI_SETCLIENTAREAANIMATION`）后在下一次 `about_to_wait` 重新读取。只在值变化时发送事件。不轮询。
- macOS：读取「减少动态效果」（`NSWorkspace.accessibilityDisplayShouldReduceMotion`）。首次读取时在工作区通知中心注册一个进程级观察者（`NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification`）。通知在主运行循环送达，宿主在下一次 `about_to_wait` 重新读取。只在值变化时发送事件。
- Linux：通过 `org.freedesktop.portal.Settings` 查询并订阅 `org.freedesktop.appearance` 的 `reduced-motion`（首次读取受 500 ms 超时保护，缺少 Portal 时退回 `None`，宿主视为 `false`；Portal 之后启动或重启会重新读取）；`SettingChanged` 信号唤醒宿主事件循环并仅在值变化时派发 `ReducedMotionChanged`。

### 系统高对比

`RuntimeProgramContext::high_contrast()` 返回系统高对比是否打开。窗口创建时读取。用户在运行中切换时，宿主向每扇窗口发送 `WindowEvent::HighContrastChanged { id, high_contrast }`。之后的回调上下文读到新值。原生宿主在窗口初始化和每次切换时对窗口文档调用 `AppContext::set_high_contrast`，已装主题随之改用同明暗的高对比调色板绘制（见 [外观](/reference/look)）。这是呈现层覆盖：已装主题不被改写，关闭后原样回来。自己持有 `AppContext` 的嵌入式宿主要自己调用它。

- Windows：读取 `SPI_GETHIGHCONTRAST` 的 `HCF_HIGHCONTRASTON`。宿主窗口子类收到 `WM_SETTINGCHANGE`（`SPI_SETHIGHCONTRAST`）后在下一次 `about_to_wait` 重新读取。只在值变化时发送事件。这不是 DirectWrite 的文字 gamma。
- macOS：读取「增强对比度」（`NSWorkspace.accessibilityDisplayShouldIncreaseContrast`）。变化走与减少动态效果同一个显示选项通知。只在值变化时发送事件。
- Linux：通过 `org.freedesktop.portal.Settings` 查询并订阅 `org.freedesktop.appearance` 的 `high-contrast`（首次读取受 500 ms 超时保护，缺少 Portal 时退回 `None`，宿主视为 `false`；Portal 之后启动或重启会重新读取）；`SettingChanged` 信号唤醒事件循环并在值变化时派发 `HighContrastChanged`。
- 测试用 `nana_window::SystemSettings::force_high_contrast(Some(true))` 强制该标志，`None` 回到平台读取。

### 减少透明度

`RuntimeProgramContext::reduced_transparency()` 返回系统是否要求减少透明度。窗口创建时读取。运行中切换时宿主向每扇窗口发送 `WindowEvent::ReducedTransparencyChanged { id, reduced }`。NanaUI 不替应用改材质：应用据此改用不透明表面（例如不申请 `MaterialEffect`）。宿主读取的平台接口是 `nana_window::SystemSettings::reduced_transparency()`。

- macOS：读取「减少透明度」（`NSWorkspace.accessibilityDisplayShouldReduceTransparency`）。变化走同一个显示选项通知。
- Windows 与 Linux：不上报（Windows 的「透明效果」是个性化设置，不是这里的辅助功能偏好）。恒为 `false`。不发送事件。

### 系统文字大小

`RuntimeProgramContext::text_scale()` 返回系统文字大小系数（`1.0` 为默认大小）。窗口创建时读取。运行中变化时宿主向每扇窗口发送 `WindowEvent::TextScaleChanged { id, scale }`。NanaUI 不自动套用它：提供「跟随系统」界面缩放的应用读它，再交给 `WindowHandle::set_content_zoom`（[整窗缩放](#整窗缩放)）或自己的文字样式。平台接口是 `nana_window::SystemSettings::text_scale()`。

- Windows：读取「文本大小」（`UISettings.TextScaleFactor`，1.0–2.25）。进程内持有一个订阅了 `TextScaleFactorChanged` 的 `UISettings`。该事件在工作线程触发，宿主装好的唤醒器把事件循环叫醒，在下一次 `about_to_wait` 重新读取。只在值变化时发送事件。
- macOS：没有系统级文字大小（动态字体只在 iOS）。返回 `None`，按 `1.0` 处理。不发送事件。
- Linux：没有可移植的系统文字大小。返回 `None`。不发送事件。

### 滚轮滚动量

滚轮事件的行增量（`WheelUnit::Lines`）在所有平台上都是滚轮格数：一格为 `1.0`。系统「一次滚动的行数」只作用于滚动：原生宿主在窗口初始化和每次变化时对窗口文档调用 `AppContext::set_system_wheel_scroll_lines([横向, 纵向])`，滚动容器把一格乘以 `AppContext::wheel_scroll_lines()`（再乘 `LINE_SCROLL_EXTENT`）。默认跟随系统；应用要让每格固定滚动一段距离时调用 `AppContext::set_wheel_scroll_lines([横向, 纵向])`，它优先于系统值，之后的系统变化不再改动它；`follow_system_wheel_scroll_lines()` 恢复跟随系统。滚轮钩子（缩放、数值步进、画布与时间线缩放）和直接读取 `InputPayload::Wheel` 的程序拿到的仍是格数，每格的量不随这项设置变化。不发送窗口事件。平台接口是 `nana_window::SystemSettings::wheel_scroll_lines()`。自己持有 `AppContext` 的嵌入式宿主要自己调用 `set_system_wheel_scroll_lines`，系统值和应用值都没有时按每格一行。

- Windows：读取「一次滚动的行数」（`SPI_GETWHEELSCROLLLINES`）与「一次水平滚动的字符数」（`SPI_GETWHEELSCROLLCHARS`）；「一次滚动一个屏幕」按系统默认的三行处理。winit 窗口关闭 `use_system_scroll_speed`，事件里不再含这项系数。宿主窗口子类收到 `WM_SETTINGCHANGE`（`SPI_SETWHEELSCROLLLINES` / `SPI_SETWHEELSCROLLCHARS`）后在下一次 `about_to_wait` 重新读取。
- macOS 与 Linux：系统在事件到达窗口前已经换算滚动速度。返回 `None`，按每格一行处理。

### 显示器与全屏

`WindowService::displays()`（嵌入式宿主用 `EmbeddedRuntime::displays(event_loop)`）在窗口线程枚举当前连接的显示器。返回 `DisplayInfo`：id、名称、物理位置/尺寸、缩放、刷新率、是否主屏。Wayland 不上报主屏。`DisplayInfo::logical_bounds()` 把物理矩形换算成 `WindowDescriptor::initial_position` 使用的全局逻辑坐标。没有位置或尺寸时返回 `None`。

`desktop_scale(own_scale, reference_scale(displays))` 是桌面像素换算成这套全局逻辑坐标的比例：macOS 每块屏用自己的点，其余平台整张桌面是一张像素网格，按主屏（没有主屏时按第一块）的缩放。宿主放置窗口用的就是它。

窗口横向变宽或变窄（比如打开一栏编辑区）用 `WindowGeometry::resized_sideways(width, displays, margins, keep)`：窗口在它中心所在（否则最近）的显示器上，保留 `keep` 指定的竖边，没指定时保留离屏幕中线较远的那条，也就是朝屏幕中间长；宽度不超过这块屏，超出屏边时整体移回屏内。`margins`（左、右）是允许伸出屏边的透明外边距（例如阴影），不参与这些判断。结果里的 `position`（交给 `Move`）和 `size` 一起提交；`kept` 是实际保留的边，变回原宽时把它作为 `keep` 传回去，窗口就回到原处，即使变宽时中心跨过了屏幕中线。`WindowGeometry::display_place(displays)` 给出窗口在那块屏上的左缘、宽度和屏宽（都用窗口自己的逻辑单位），应用据此判断放不放得下。两者在两边都有物理坐标时按物理像素计算，不同缩放的屏也能对齐。窗口里一块区域在另一块区域内这样变宽时，用同一规则的一维形式 `resize_span`。

`DisplayId` 是本次进程里的显示器身份。跨次枚举相等。它是否在拔插后仍然指向同一块屏。取决于平台：

| 平台 | 拔掉再插回 |
| --- | --- |
| macOS | `MonitorHandle::id()` 跨重连稳定 |
| Windows / Linux | 不跨重连；重连后当作新显示器 |

显示器热插拔、分辨率或排列变化时（macOS 观察 `NSApplicationDidChangeScreenParametersNotification`、Windows 观察 `WM_DISPLAYCHANGE` / `SPI_SETWORKAREA` 并唤醒事件循环、Linux 在 `about_to_wait` 对比拓扑快照）：宿主首先检查可见、未最小化、未最大化、未全屏且非 Underlay 的窗口是否已完全落到当前已连接显示器工作区之外，若脱屏则通过 `clamp_position_to_displays` 将其收回最近显示器的工作区（同步位置与 `Moved` 事件），并向每扇打开窗口派发一次 `WindowEvent::DisplaysChanged { id, displays }`；拔屏后下一次 `displays()` 不再列出它，已经全屏在该屏上的窗口按平台落到剩余显示器。指定一块已经不存在的屏：显式 `set_fullscreen(Some(FullscreenRequest { display: Some(id), .. }))` 返回 `WindowError::InvalidParameter`。窗口状态不变。描述符上的 `WindowDescriptor::fullscreen` 则退回窗口模式（尽力而为。创建本身仍成功）。

全屏只有无边框覆盖当前视频模式。没有独占全屏（不会改显示器分辨率。避免和其他 Surface、采集工具抢显示模式）。

```rust
#[derive(Default)]
pub struct FullscreenRequest {
    pub mode: FullscreenMode,       // Borderless（默认）或 Simple
    pub display: Option<DisplayId>, // None = 窗口当前所在屏
}

pub enum FullscreenMode {
    Borderless, // 无边框，覆盖该屏当前视频模式
    Simple,     // macOS 不切 Space；Windows 铺满工作区、任务栏留在上面可用；其他平台等同 Borderless
}
```

`WindowHandle::set_fullscreen(None)` 退出全屏。`Simple` 在 macOS 与 Windows 上报为 `WindowModeState::fullscreen = Some(Simple)`。Windows 的 `Simple` 不经 winit 全屏：铺满窗口所在（或指定）显示器的工作区，自动隐藏的任务栏所在边留 1 像素让它能滑出；铺满整块显示器的窗口会被系统当成全屏，任务栏沉到它下面，透明窗口还会透出任务栏却吃掉它的点击。任务栏移动、分辨率或缩放变化时重新铺满，退出时恢复进入前的位置（含最大化）。无标题栏样式的自绘窗口（透明客户区去掉了 `WS_CAPTION`）最大化时同样只铺满所在显示器的工作区（`WM_GETMINMAXINFO`，自动隐藏的任务栏边同样留 1 像素）：系统对没有标题栏的窗口会铺满整块显示器，出现同样的任务栏问题。从 macOS 原生全屏切到 Simple 时。宿主先退出原生全屏。等 `fullscreen()` 读到 `None` 再应用 Simple。

有效状态通过 `WindowEvent::ModeChanged { id, mode }` 上报。`mode` 含实际全屏模式、窗口层级和当前显示器。时机：

- 每个窗口 `Ready` 之后必发一次。作为初始状态
- 每次全屏或层级请求之后
- `Resized` / `Moved` / `ScaleFactorChanged` / `Occluded` / `RedrawRequested` 之后。如果观察结果变了

只在与上次交付不同时发送。层级是宿主上次应用的值：平台不会回报应用外的置顶变化。macOS 原生全屏动画期间读到的是目标状态。X11 下窗管自己改的全屏/置顶观察不到。`RedrawRequested` 和 `Occluded` 用来补齐异步 Borderless 完成之后的观察。

描述符全屏在窗口可见之后才应用（窗口先以隐藏状态创建并完成文档初始化）。不要用描述符表达“这块屏必须存在”。那是显式请求的合同。

`window-service-lifecycle` / `embedded-window-lifecycle` 覆盖枚举非空、指定屏全屏后收到 `ModeChanged`、置顶、`set_skip_taskbar` 的平台结果（Windows 成功。其他平台 `Unsupported`）、退出全屏、非法 `DisplayId`、描述符全屏。macOS 绿色按钮、第二块屏、拔屏。以及 Windows 多屏。需要人工核对。

### 内容宽高比

整扇窗口只放一幅画面（视频播放器、图片查看）时，用 `WindowDescriptor::content_aspect_ratio(Some(宽 / 高))` 让客户区保持这个比例。运行中换比例（下一个视频）发 `WindowCommand::SetContentAspectRatio { id, ratio }` 或调 `WindowHandle::set_content_aspect_ratio(ratio)`，`None` 解除。比例不是有限正数时按 `None` 处理；描述符里写了非法值则创建失败（`InvalidParameter`）。不要再在 `Resized` 后发 `SetBounds` 纠正尺寸：那条路在拖上下边时总被拉回，也会和最大化、全屏打架。

```rust
let player = WindowDescriptor::new("播放器")
    .initial_size(960.0, 540.0)
    .minimum_size(320.0, 320.0)
    .content_aspect_ratio(Some(16.0 / 9.0));
// 换片后
commands.push(WindowCommand::SetContentAspectRatio { id, ratio: Some(9.0 / 16.0) });
```

规则：

- **比例只管客户区**。非客户区边框和标题栏不参与计算。
- **最小尺寸**变成 `aspect_minimum_size(minimum_size, 比例)`：比例正确、且两条边都不小于 `minimum_size` 的最小尺寸。总是一条边保持最小值，另一条边变长，所以横向的最小值（如 640×360）会让竖屏内容至少 1138 高。内容可能是竖屏时给一个两种方向都能接受的最小值，正方形最合适。运行中 `WindowHandle::set_min_size` 也按这条规则换算。
- **开窗与换比例时的尺寸**是 `aspect_window_size`：保持当前（或描述符、或恢复出来的）面积，再缩到窗口所在显示器能放下，最后不小于上面的最小尺寸（最小尺寸优先，和平台最小尺寸一致）。保持面积使得来回切换比例回到同一尺寸。窗口左上角不动。
- **用户拖边框**：拖上、下边时高度跟手，宽度随之变；拖左、右边时宽度跟手，高度随之变；拖角时跟手势开始以来相对变化更大的那条轴。被拖边的对边不动；只拖上下边时左边不动，只拖左右边时上边不动。系统边框（`WM_SIZING`）和 NanaUI 客户区边框（`LiveFrameResize`）两条路径共用同一个纯函数。
- **最大化与全屏**不受约束，用平台给的尺寸。在最大化或全屏时换了比例，窗口回到普通状态后的第一次尺寸变化时再按新比例调整。
- **平台**：拖动时保持比例只在 Windows 上实现。macOS 与 Linux 上开窗尺寸、换比例时的调整和最小尺寸照常生效，用户拖动不受约束。

只放视频的窗口，外壳的显隐交给媒体条的 `auto_hide(true)`：指针空闲、离开窗口（包括全屏时）都会收起，标题栏听条的 `OverlayVisibilityChanged` 跟着走。标题栏写 `AppTitleBar::over_media(true)`，不要只写 `transparent(true)`：浅色主题的深色前景落在画面上看不清。不要再用 `PointerPresenceChanged` 自己维护「指针在不在」来切换外壳，那样全屏时外壳永远不会收起。写法见 [MediaTransportBar](/components/media-transport-bar#自动收起)。

### 运行中改尺寸限制

窗口打开后改最小 / 最大客户区尺寸（例如界面放大后布局需要更大的最小宽度）用 `WindowCommand::SetSizeLimits { id, minimum, maximum }` 或 `WindowHandle::set_size_limits(minimum, maximum)`；只改一项用 `WindowHandle::set_min_size` / `set_max_size`。单位是显示器的逻辑单位，不随[整窗缩放](#整窗缩放)变。

- `None` 去掉该项限制（最小值回到平台自己的下限）。最大值小于最小值时抬到最小值：最小值优先，与各平台一致。
- 普通窗口当前尺寸落在新限制外时立即调整进去（`size_within_limits`，每条边各自夹取，左上角不动）；平台自己只在下一次用户拖动时才套用新限制。最大化或全屏的窗口保持平台给的尺寸，回到普通状态后由平台按限制约束。
- 新的最小值写回窗口描述符，所以内容宽高比锁定仍按 `aspect_minimum_size` 从它推出自己的最小值。
- 命令没有回执：尺寸不是有限正数时整条命令被忽略；`WindowHandle` 的请求返回 `InvalidParameter`。
- 平台：macOS（`contentMinSize` / `contentMaxSize`）、Windows（`WM_GETMINMAXINFO`）、Linux X11 与 Wayland 都经 winit 的 `set_min_surface_size` / `set_max_surface_size` 生效，再由宿主请求一次尺寸把当前窗口夹进去；Wayland 合成器可能不接受程序发起的尺寸变化，此时限制在下一次用户缩放时生效。移动端宿主（Android、iOS、OHOS）的窗口尺寸由系统决定，忽略该命令。

### 整窗缩放

应用的「界面缩放」设置（含跟随系统文字大小）用 `WindowHandle::set_content_zoom(zoom)` 或 `WindowCommand::SetContentZoom { id, zoom }`，`1.0` 为不缩放，夹到 `CONTENT_ZOOM_RANGE`（0.25–5.0），非有限正数按 `1.0`。缩放与显示器的 `scale_factor` 相乘，作用在这扇窗口画出的一切上：固定像素宽度、图标、边框、圆角、下拉框里的当前值、文字排版与栅格、命中测试、焦点环、无障碍树的边界、IME 候选框位置，都一起变大，应用不必重写样式。窗口不重建、尺寸不变；下一帧文档在更小的逻辑视口里重新布局，再以更大的比例绘制。当前值读 `RuntimeProgramContext::content_zoom()`。

```rust
// 设置页的「界面缩放 125%」，或跟随系统：
let zoom = cx.text_scale().unwrap_or(1.0);
let _ = cx.window().set_content_zoom(zoom);
```

规则：

- **内容几何是 `WindowGeometry::content(zoom)`**：物理尺寸不变，`scale_factor` 乘 `zoom`，`logical_size` 除以 `zoom`。布局视口、绘制视口（含 `WindowOutput`）、指针与拖放坐标、无障碍、IME、原生网页视图与 macOS 原生窗口按钮的落点、自绘边框的缩放命中都用它，所以 scene 坐标乘 `content_geometry().scale_factor` 就是 surface 像素。`RuntimeProgramContext::content_geometry()` 给应用同一个值。
- **窗口管理不缩放**：`RuntimeProgramContext::geometry()`、`WindowEvent::Resized`、最小 / 最大尺寸、`SetBounds`、几何持久化都仍是显示器的逻辑单位。缩放不改变窗口大小，也不写入持久化几何。
- **GPU 内容**：`CustomRenderNode` 与 `HostTexture` 的布局盒是逻辑单位，跟着缩放变大。应用以纹理像素声明的纹理尺寸不变：纹理按原尺寸采样进放大后的盒子。按 `scale_factor` 决定渲染目标尺寸的渲染器（`GpuView` 的上下文）拿到的是乘过缩放的值，因此画得更清楚而不是被拉伸。原生内容区域（Windows 合成）以 scene 坐标交给程序，换算用 `content_geometry().scale_factor`。
- **嵌入式宿主与无头**：`HeadlessRuntime` 记下命令，`present` 在 `content(zoom)` 的视口里布局。自己持有 `AppContext` 的嵌入式宿主自己算视口与绘制比例。

### 嵌入已有宿主

`platform_host::EmbeddedRuntime` 接收宿主 `ActiveEventLoop`、proxy 和 `HostedGpuShared`。从不创建或退出宿主事件循环。宿主转发 `window_event`、`wake` 和 `about_to_wait`。`HostedGpuShared::from_device` 接入已有 Instance/Adapter/Device/Queue。不申请第二个 Device。

宿主在窗口线程回调中可用 `create_window(event_loop, descriptor)` 同步创建窗口。结果与 `WindowService::create_window` 相同。但不经过请求队列。整个进程只有一个事件循环：standalone 下再次调用 `run_runtime` 返回 `HostedRunError::EventLoop`（winit `RecreationAttempt`）。已有事件循环的宿主应改用 `EmbeddedRuntime`。

设备恢复仍归 embedded 宿主负责：宿主收到外部 Device 丢失通知后。先在窗口线程调用 `notify_device_lost()`。再转发其他窗口事件。通过 `needs_gpu_replacement()` 检查挂起状态。重建宿主设备后调用 `replace_gpu()`。替换总是切换到新 Device：每个存活窗口的 Surface 原地重绑。先释放旧交换链再配置新的。DXGI 规定一个 HWND 只能有一个交换链。无法在保留旧 Surface 作回退的同时试建新的。而设备丢失后旧 Surface 本来也无法呈现。切换后调用应用 GPU 重建回调。重绑失败的窗口按下文 Surface 故障恢复单独重试。只有所有窗口都重绑失败时才返回第一个错误供宿主上报。但切换已经发生。

`WindowHandle::with_native_handle` 将回调调度到窗口线程。仅借用回调期间有效的 raw handle。不能保存原始指针供回调结束后使用。也不会取得 `winit::Window` 所有权。

`WindowHandle::pointer_position()` 查询指针此刻在本窗口里的位置（逻辑客户区像素）。指针不在窗口范围内或平台采不到（Wayland）时是 `None`。它向系统采样（与 Forward 穿透同一套采样）。不依赖本窗口收到的指针事件。所以整窗穿透或 Forward 穿透期间也能回答：穿透中的窗口据此判断指针是否落在自己的内容上。它不考虑别的窗口是否盖在上面。窗口代际过期返回 `WindowClosed`。`HeadlessRuntime` 回答最近一次注入的指针位置。或 `set_pointer` 放的位置。

`WindowHandle::surface_info()` 显式查询窗口线程持有的 `WindowSurfaceInfo`：已配置的物理尺寸、格式、颜色空间、present mode、alpha、最大帧延迟、设备代际及当前显示器。查询不 acquire、重配、提交或等待 GPU；普通帧不轮询。窗口代际过期返回 `WindowClosed`，Surface 待恢复或重配时返回错误，不把请求值当成已应用结果。自动 present mode 保留自动身份，不能据此推断后端最终模式或显示器实际扫描节拍。`presentation-output-probe --surface-info` 在首个 direct presented 之后、预热期间请求一次；记录缺失、错误或 查询之后直到 direct 测量完成的 resize/move/mode change 时不放行该次观测。诊断启动对照可加 `--presented-counter`，让文本计数只在成功呈现后递增，避免 prepare-only 重试改变后续测量帧的内容；默认 fixture 继续按 prepare 次数递增。这是不同的诊断 population，不能与默认时延直接混合。

`window.effects().set_material()` 返回实际 `MaterialOutcome`；`MaterialOutcome::status()` 把它归成 `MaterialStatus`（`Native` / `Transparent` / `Solid` / `FellBack { applied, reason }`）。框架不为材质状态、平台能力或网页错误（`WebError`）准备给人看的文案：应用按变体写自己的措辞，`code()` 只给日志用。穿透通过 `set_mouse_passthrough()` 控制。`window.capture().set_protected()` 请求 macOS/Windows 的原生捕获保护。其他后端返回 `Unsupported`。这不是对所有捕获方式的保证。

完整示例：`window-service-lifecycle` 无需导入 winit。`embedded-window-lifecycle` 展示高级宿主适配。两个示例都自动验证三窗口真实呈现、按 `tag` 构建的两种附加窗口文档、跨线程控制、主窗关闭、失败回滚、子窗释放与再次创建。

### 从旧接口迁移

- `RuntimeWindowSettings` / `WindowSettings` 统一改为 `WindowDescriptor`。显式结构体初始化需添加 `visible` 或使用默认值。
- `WindowDescriptor` 新增 `tag`。显式结构体初始化补 `tag: None` 或使用 `..Default::default()`。
- `WindowDescriptor` 新增 `restoration_scope`。显式结构体初始化补 `RestorationPath::root()`。多 profile / workspace / window 应传入各自稳定的 scope path。或使用 `..Default::default()`。
- 普通应用用 `WindowService` / `WindowHandle` 替代自行分配窗口 ID 和提交 `WindowCommand`。
- `WindowCommand` 从平台 crate 根导出移入 `nana_ui_platform::host`。仅供 Dock、chrome 等框架适配器使用。适配器提交的批次仍在宿主 commit 时进入同一个 WindowManager。
- 主窗口不再具有隐式退出特权。需要“关主窗退出”的产品应显式返回退出更新。
- `WindowCommand::SetFullscreen` 的参数从 `bool` 改为 `Option<FullscreenRequest>`：`None` 退出全屏。`Some` 进入。删除 `SetSimpleFullscreen`。macOS 不切 Space 的全屏改为 `FullscreenRequest { mode: FullscreenMode::Simple, display: None }`。`WindowHandle::set_simple_fullscreen` 一并删除。
- `WindowLevel` 从 `nana_ui::window_service` 下沉到 `nana_ui_platform`。`nana_ui` 再导出。全屏和置顶的有效值走 `WindowEvent::ModeChanged`。不要自己记一份请求镜像。
- LiliaBilibili `app/presentation.rs` 仍按 `SetFullscreen { fullscreen: bool }` 编译。下次升级 pin 时改为 `fullscreen: on.then(FullscreenRequest::default)`。并在 `WindowEvent` match 中处理 `ModeChanged`。

窗口几何可以交给框架：`WindowDescriptor::persist_key("main")` 会在创建前从版本化 `ViewStateStore` 恢复位置 / 尺寸 / 最大化。并在移动、缩放后异步合并写回。全屏、最小化。以及 Win32 最小化常见的 `-32000` 原点都不写。窗口暂时换成别的位置或尺寸时（如打开一栏而加宽），用 `WindowHandle::set_remembered_bounds(Some(..))` 指明下次应回到哪里。`None` 恢复为按实际位置记录。目录由宿主选择：`app_data_dir("YourApp")` 得到平台数据目录。再 `FileStore::open` 放进 `StartupOptions::store` 交给 `run_runtime_with`（落成 `local-storage.bin`）。不注入则全程内存。进程退出即丢。Dock 布局进入 `ViewStateStore`。Appearance 进入独立 Settings namespace。旧 `nana.dock.*`、`nana.appearance.*` 只做一次迁移。

### 独立透明工具窗

`WindowDescriptor::focus_on_show = false` 让显示不抢占前台焦点：首次显示和之后 `set_visible(true)` 再次显示都适用。macOS 以 `orderFront` 显示而不成为 key window（winit 的显示会调用 `makeKeyAndOrderFront`）。Windows 与其他平台仍走 winit 显示路径。默认 `true` 保持原行为。工具层可组合 `transparent = true`、`always_on_top = true` 与非模态 `WindowRole::Tool`。属于某个主窗的工具窗设置 `parent`。在 Windows 上由父窗 own。点击父窗不会把工具窗压到后面。不需要 `DesktopShell` 才能使用边缘缩放。

`WindowService::create_window` 在完整就绪并发送 `WindowEvent::Ready` 后完成凭据。创建失败通过凭据返回错误。窗口若在处理 `Ready` 时被应用关闭。凭据返回 `WindowClosed`。服务从 `1 << 63` 起分配窗口 ID。并跳过仍存活的程序自选 ID（例如 Dock 浮动窗口的哈希 ID）。宿主批次适配器另通过 `OpenFailed { id, error }` 通知失败。撤销创建中状态。`SetMousePassthrough { id, enabled }` 关闭整窗原生命中测试（Windows `WS_EX_TRANSPARENT`）。overlay 收不到指针。也无法按命中自己收回。`SetMousePassthroughForward { id, enabled }` 是宿主持有的 Forward 模式，并与显式交互/chrome 区域雕刻统一在同一份命中测试权威下（#159）：宿主通过 `WindowInteractionRegionBuilder` 直接从 `UiWorld`、`HitIndex`、自绘标题栏 `Drag` 槽位与可缩放窗边增量派生 `InputRegionSnapshot`（不读取 GPU 帧缓冲像素，也不绑定 `WindowVisualShape` 视觉裁剪）：

- **组件与样式声明**：元素可通过 `El::hit_test(HitTestBehavior)`、`.vue` / `view!` `hit_test` 属性或 CSS `hit-test: auto | client | passthrough | drag | resize-<edge>`（仅在声明节点的 `box_visible` + `visible` + `pointer-events` 非 `none` 且未受滚动裁剪时生效；显式 `Client` 控件、弹出浮层以及 `Drag` 区域内的交互控件永远优先于后层 `Drag` 与 8px 窗边 `Resize`，普通 `Auto` 内容层向窗边 `Resize` 让位）。两个盒子重叠处归画在上面的那个，和指针命中一致：带 `z-index` 的盒子可以盖过父级后面的 `passthrough` 空洞，见 [布局](layout.md) 的层叠上下文。
- **平台执行与 `#49` 统一回退**：`WindowHandle::interaction()`（`WindowInteraction`）提供 `capabilities()`、`outcome()`、`snapshot()` 与模式切换。Windows 在 `WM_NCHITTEST` 中对 `Client`、`Drag` 与 `Resize` 均返回 `HTCLIENT`（不触碰 `SetWindowRgn`，保留 `LiveFrameResize` 对无 `WS_THICKFRAME` 的 `StripFrameStyles` 透明窗的边缘缩放以及 `host_managed_drag` / `AppTitleBar` 的客户端拖动与双击最大化，避免进入 Win32 模态循环），并对 `Passthrough` 模式及 `Off` 模式空洞返回 `HTTRANSPARENT`；`HTTRANSPARENT` 只会落到同一线程的窗口，因此 Windows 不报告原生输入区域，`Forward` 返回 `ForwardFallback`，并把空洞保持为 `HTCLIENT`，让宿主看到指针离开交互 UI 后恢复 `WS_EX_TRANSPARENT`；Linux X11 使用 XFixes `ShapeInput`、Wayland 使用 `wl_region` (`wl_surface.set_input_region`) 原生雕刻输入孔洞（`InputRegionOutcome::NativeApplied`，无需 8ms 轮询）；macOS 与无原生输入区域后端返回 `InputRegionOutcome::ForwardFallback`，保留 `#49` 宿主持有 `Forward` 8ms 采样路径并在收回命中时查询同一份 `InputRegionSnapshot`。窗口的输入形状只有一个写入者：后端持有原生区域时，宿主既不调用 winit 的 `set_cursor_hittest`（它在 X11 与 Wayland 上改写同一个形状），也不采样指针。在内容或边框上开始的按住/拖拽手势、`LiveFrameMove` 与 `LiveFrameResize` 通过 `set_pointer_captured` 保持命中捕获直至手势结束（跨越透明缝隙或离开客户区不中断）。诊断指标记入 `window.interaction.*`（ID 19–28）；边界回归探针见 `cargo run -p nana-ui --example window-input-region-probe --features hosted,bundled-fonts`。

`WindowHandle::set_mouse_passthrough_mode` 对应 `MousePassthroughMode::{Off, Passthrough, Forward}`。每次命中测试变化都回报 `MousePassthroughChanged { id, enabled, result }`（`enabled` 为当前 OS 穿透是否开启。未知窗口也回报失败）。应用收到成功确认后才显示锁定状态。并保留另一窗口的解除穿透入口。异形窗 / per-pixel alpha 视觉外形裁剪走 `WindowVisualShape`（阴影同步）而非原生输入区域。

`RuntimeProgram::window_material_mode_for(id)`、`window_background_for(id)` 与 `appearance_backdrop_opacity_for(id)` 是窗口材质、清屏色和背景不透明度的唯一入口，没有不带窗口的全局版本；默认是 `Solid`、主题背景色和默认不透明度。主窗和透明工具窗可以分别配置。宿主在创建、外观变化、Surface 恢复时都按目标窗口调用。背景透明不改变前景文字的不透明度。纯透明窗口的内容背景由应用 Runtime 节点绘制。

`WindowDescriptor::constrain_to_work_area = true` 用于完整恢复工具窗：部分出屏的位置也会校正。尺寸超出屏幕时会缩小。Windows 使用扣除任务栏的原生工作区。其他平台当前回退显示器边界。默认 `false` 保留原有“与任意屏幕有交集即保留位置”的行为。

`WindowDescriptor::skip_taskbar = true` 让窗口不出现在任务栏。默认 `false`。主窗照常显示。运行中用 `WindowCommand::SetSkipTaskbar { id, skip_taskbar }` 或 `WindowHandle::set_skip_taskbar` 切换。描述符里的设置在窗口首次显示前应用。结果在 `Ready` 之后回报。失败不撤销创建。每次请求（包括描述符应用和未知窗口）都回报 `WindowEvent::SkipTaskbarChanged { id, skip_taskbar, result }`：`skip_taskbar` 是当前实际状态。失败时保持原值。描述符结果送达前的显式请求会取代它。`WindowHandle` 请求返回同一结果。平台不支持为 `Unsupported`。系统拒绝为 `OperationFailed`。

- Windows：宿主给窗口一扇专属的隐藏 owner 窗口，并去掉 `WS_EX_APPWINDOW`（子类守卫挡住 winit 每次改样式时写回的这一位）。有 owner、没有这一位的窗口，系统本来就不给任务栏按钮：每次显示、Explorer 重启后都一样。不与系统创建按钮竞争。不用 `ITaskbarList::DeleteTab`：被它删过按钮的窗口，Windows Graphics Capture 的 `CreateForWindow` 返回 `E_INVALIDARG`，OBS 等软件的窗口捕获拿不到画面。owner 每扇窗口一扇（共用 owner 的窗口在 z 序里会一起移动），不显示，放在 z 序最底，随窗口关闭而销毁。它是普通 popup，不是 `WS_EX_TOOLWINDOW`：owner 是 tool window 时捕获同样被拒绝。已经有 owner 的窗口（辅助窗、模态子窗）保留原 owner。已显示的窗口先隐藏、再不激活地显示一次：换了 owner 的已显示窗口虽然掉了按钮，捕获要到再次显示后才可用。每一步失败都回报。重复请求不再改动。`skip_taskbar: false` 拿掉 owner、恢复样式位，已显示的窗口用 `ITaskbarList::AddTab` 立即补回按钮（补回的按钮不影响捕获）。只恢复由这条合同隐藏过的按钮。不会给本来没有任务栏按钮的窗口（例如模态子窗）加按钮。不改 `WS_EX_TOOLWINDOW` 和标题栏样式。Alt+Tab 按系统对有 owner 窗口的规则列出。
- macOS：返回 `Unsupported`。Dock 按应用显示图标。普通窗口没有逐窗 Dock 项。但窗口最小化后仍会进入 Dock。应用图标也始终在 Dock 里。隐藏应用 Dock 图标是应用级激活策略。不属于这条逐窗合同。
- Linux：返回 `Unsupported`。

原生验收探针（会短暂移动鼠标到探针自身窗口）：

```powershell
cargo build -p nana-ui --example desktop-overlay-probe --features hosted,bundled-fonts --locked
python -m pip install -r scripts/requirements-desktop-overlay.txt
python scripts/validate-desktop-overlay.py
```

探针验证主窗 Solid/Opaque 与工具窗 Transparent/PreMultiplied、首次不抢焦点、工具窗不在任务栏（UI Automation 比较任务栏按钮快照。不依赖窗口标题、按钮合并设置和系统语言。需要 `comtypes`。切换 `SetSkipTaskbar` 与隐藏后再显示都复核）、创建失败反馈、穿透开关反馈、实际鼠标 1→0→1 路由、Forward 在不透明命中区收回并收到后续 click、以及透明区域与关闭后的底层屏幕像素一致。结果写入 `target/desktop-overlay-native.json`。它不替代具体产品布局的视觉验收。Windows 是 Issue 必测平台。macOS 覆盖行为测试与文档。

呈现节奏单独验收。它不移动指针，也不需要 `comtypes`：

```powershell
python scripts/validate-desktop-overlay.py --presents
```

探针以 `--presents` 启动合成进程（`GpuBackendPolicy::CompositionCapable`），开三扇 `FrameDemand::Continuous(30)` 的窗：点击穿透的合成透明窗、没有任何输入的空闲合成透明窗、点击穿透的普通窗。`PASSTHROUGH_PRESENTS` 断言穿透窗在穿透开、关、再开三轮里都按节奏呈现（2 秒不少于 36 帧），并且屏幕像素上仍看得到它。`COMPOSITION_CONTINUOUS_PRESENTS` 断言空闲合成窗不靠任何 `InvalidateRect` 也持续呈现。结果写入 `target/desktop-overlay-presents.json`。

两处宿主行为支撑这两条：

- winit 关掉命中测试时给窗口加 `WS_EX_LAYERED | WS_EX_TRANSPARENT`，但不设层属性。没有属性的分层窗 DWM 不合成。宿主每次写样式后调用 `nana_window::settle_layered_window`，补上 `LWA_ALPHA` 255。已有的颜色键或透明度不动。
- 到期帧靠宿主请求的 `WM_PAINT` 来服务。它的截止时间已经过去，所以宿主同时等一个帧周期。这个周期里 paint 没到，Windows 上宿主直接在事件循环里呈现这一帧（`host.frames_served_without_paint` 计数），其他平台重新请求。应用不需要自己的 `InvalidateRect` / `UpdateWindow` 线程。

**验证状态**：2026-10-08 在 Windows 11（RTX 5060 Ti，DX12）真机上，`--presents` 三轮均为每窗 60 帧 / 2 秒，三扇窗的标记像素都在屏幕上。完整的 `validate-desktop-overlay.py`（指针路由、任务栏）这次没有跑，因为这台机器没装 `comtypes`。

隐藏、最小化或被遮挡的窗口仍可以出画面：程序用 `RuntimeProgram::window_output` 要一个窗口输出，并设 `while_hidden`。宿主在只做 GPU 的隐藏 tick 里 flush 文档，只画输出。合同与真机结果见 [Window-independent presentation](/reference/output#window-outputs)。

### 锚定弹出窗口

窗口内的 `Popover` 画在窗口自己的客户区里，出不了窗口。面板要越过窗口边界时（窄条输入窗上方的工具面板、贴边小窗的菜单），用锚定弹出窗口：一扇挂在某个矩形上的辅助顶层窗口。位置、翻转、夹取、跟随和失焦关闭都由宿主做。

```rust
use nana_ui::runtime::{PopoverAlignment, PopoverPlacement};
use nana_ui::{PopupAnchor, PopupLightDismiss, WindowDescriptor};

let popup = service.create_window(
    WindowDescriptor::popup(
        "Stickers",
        owner_id,
        PopupAnchor::owner()
            .side(PopoverPlacement::Top)
            .align(PopoverAlignment::Start)
            .light_dismiss(PopupLightDismiss::Hide),
        (360.0, 280.0),
    )
    .focus_on_show(false)
    .tag("stickers"),
).wait()?;
popup.set_size((420.0, 320.0)).wait()?;            // 换面板：只报新尺寸
popup.set_popup_anchor(Some(new_anchor)).wait()?;  // 换对齐或锚点
```

`WindowDescriptor::popup(title, owner, anchor, size)` 给出一份预设：`parent = owner`、`WindowRole::Tool`、不可缩放、最小尺寸 1×1、`anchor = Some(..)`。其余字段（`transparent`、`always_on_top`、`focus_on_show`、`shadow`、`tag`）照常设置。带 `anchor` 的窗口由宿主持有位置：`initial_position`、`persist_key`、`constrain_to_work_area`、`maximized`、`fullscreen` 被忽略。`initial_size` 是它**想要**的尺寸。应用的第一扇窗口不认 `anchor`。

`PopupAnchor` 声明五件事：

| 字段 | 含义 | 默认 |
| --- | --- | --- |
| `rect` | 锚点矩形：`Owner`（owner 的窗口矩形）、`OwnerContent { x, y, width, height }`（owner 内容坐标里的矩形，例如某个控件的布局盒）、`Screen(DisplayBounds)`（全局逻辑坐标，不跟随任何窗口） | — |
| `side` | 首选侧，`PopoverPlacement::{Top, Bottom, Left, Right}` | `Bottom` |
| `align` | 沿锚点边的对齐，`PopoverAlignment::{Start, Center, End}` | `Center` |
| `gap` | 锚点与弹窗的间距 | 8 |
| `margin` | 与工作区每条边保持的距离，同时是尺寸上限的来源 | 8 |
| `light_dismiss` | `Off`、`Hide`、`Close` | `Off` |

`Owner` 与 `OwnerContent` 需要 `parent`，否则创建以 `InvalidParameter` 失败。侧与对齐沿用窗口内弹层的同一对枚举，不另起一套。

**求解**是纯函数 `PopupAnchor::place(anchor_rect, size, work_areas) -> PopupPlacement { position, size, side }`，不依赖窗口，可以直接在测试里调用：

1. 取锚点中心所在的工作区，不在任何工作区内时取最近的一块。
2. 尺寸先收进「工作区减去四边 `margin`」。
3. 首选侧放得下就用首选侧；否则对侧放得下就翻到对侧；都放不下时取空间更大的一侧。只在首选侧所在的轴上翻转，不换轴，`align` 的含义不变。
4. 结果夹进 `margin` 之内。两侧都放不下时，夹取会让弹窗盖住锚点的一部分。
5. 工作区列表为空时不翻转、不限制尺寸、不夹取。

**跟随**：owner 移动、缩放、换缩放比或内容缩放、从最小化恢复时，宿主重新求解并移动弹窗。弹窗自己的尺寸请求（`WindowHandle::set_size`，对锚定窗口是「想要的尺寸」，宿主封顶后再放置）、`WindowHandle::set_popup_anchor` / `WindowCommand::SetPopupAnchor`、`set_visible(true)`、显示器或工作区变化也会重新放置。位置没变就不动窗口。弹窗创建时已经在求解出的位置上，首次显示不会先闪在别处。

每次求解结果变化（位置、尺寸、实际采用的侧，或失败原因）都回报 `WindowEvent::PopupPlaced { id, result: Result<PopupPlacement, String> }`，`Ready` 之后必有一次。`side` 是实际采用的侧，翻转后与请求不同，画箭头或选入场方向时读它。坐标是 `WindowDescriptor::initial_position` 的全局逻辑坐标。

**Light dismiss**（`Hide` 或 `Close`）：

- 焦点离开弹窗所在的组就关闭。组是弹窗、它的 owner、以及弹窗自己的子窗口。焦点在组内来回（点 owner、点弹窗）不关闭。平台先报失焦再报得焦，可能分在两轮事件里，宿主给 80 ms 的交接时间，到期时按窗口实际焦点判断，应用不需要自己做防抖。
- `Escape` 按下且没有控件消费它时关闭：按键落在弹窗里，或落在它的 owner 里。窗口里开着的 Popover、菜单先消费这次 Escape。宿主关闭弹窗后，程序在 `input_event` 里看到这次按键的 `disposition.prevent_default == true`，不要再处理一次。
- 关闭前回报 `WindowEvent::PopupDismissed { id, reason }`，`reason` 为 `PopupDismissReason::FocusLost` 或 `Escape`。随后 `Hide` 隐藏窗口（之后 `set_visible(true)` 再次显示并重新放置），`Close` 关闭窗口（照常收到 `Closed`）。应用在这个事件里更新自己的「当前打开哪个面板」状态。
- 应用自己调用 `set_visible(false)` / `close()` 不回报 `PopupDismissed`。
- 失焦关闭由失焦触发：弹窗以 `focus_on_show(false)` 显示、且组内没有任何窗口持有焦点时，不会仅因为「没有焦点」而关闭。

平台边界：

| 平台 | 放置与跟随 | 工作区 | Light dismiss |
| --- | --- | --- | --- |
| Windows | 支持。owner 归属用 `WindowDescriptor::parent` 的 HWND owner | 扣除任务栏的原生工作区 | 支持 |
| macOS | 支持（AppKit child window 关联） | 回退为显示器边界：菜单栏与 Dock 不扣除，贴边时可能被它们盖住 | 支持 |
| Linux X11 | 支持，最终位置由窗口管理器决定 | 回退为显示器边界 | 支持 |
| Linux Wayland | 不支持：合成器不让客户端读取或设置顶层窗口位置。`PopupPlaced` 回报 `Err`，窗口留在合成器放的位置 | — | 支持 |

`PopupAnchorRect::Owner` 用 owner 的外框。NanaUI 的自绘窗口没有系统边框，外框就是可见矩形；`system_caption(true)` 的 Windows 窗口外框包含不可见的缩放边，间距会比 `gap` 看起来略大。

原生验收入口（自驱动，逐项打印 JSON，失败或超过 30 s 墙钟上限以非零退出；不移动鼠标，Escape 只投递给探针自己的窗口；系统不肯把前台交给探针时，焦点相关的检查记为 `skipped` 而不是通过）：

```powershell
cargo run -p nana-ui --example anchored-popup-probe --features hosted,bundled-fonts,reorder-list
```

**验证状态**：2026-12-05 在 Windows 11 专业版 build 26300（RTX 5060 Ti，DX12；三屏，探针在 2560×1080 的主屏上）真机上探针连续两轮 10 项全部通过、无跳过：上方放置、owner 移到屏幕顶部后翻到下方、owner 越出左边缘时夹到 `margin`、5000 宽的请求封顶为 2544、恢复原尺寸、焦点 owner → 弹窗 → owner 不关闭、焦点交给无关窗口后以 `FocusLost` 隐藏、再次显示时回到新位置、未被消费的 Escape 以 `Escape` 隐藏且程序看到 `prevent_default`。跨显示器移动时的工作区选择、`OwnerContent` 与内容缩放只有求解器和坐标换算的单元测试覆盖，没有真窗口实测。macOS、X11、Wayland 这次没有运行。

## Runtime 中的原生网页内容

`runtime::BrowserView` 是保留树中的布局和可访问性节点。应用工具条、地址输入和
业务状态仍由 Runtime 承载。开启 `hosted` 后。`RuntimeProgram::native_browser_requests`
返回 `NativeBrowserRequest { id, node, policy, restore_url, visible, revision, command }`。宿主只为
当前窗口文档中、`browser_id` 与请求 `id` 一致的 `BrowserView` 创建原生内容。
同窗重复 `id`、跨文档节点和已销毁节点均不附着原生视图。

`revision` 是应用单调递增的命令身份。相同版本重复投影不会再次后退、刷新或截图。
已存在实例的 `command: None` 只同步状态。事件通过平台回调主动唤醒当前宿主。再经
`native_browser_event(window, NativeBrowserEvent { id, node, revision, event }, context)`
回流。事件保留产生它的命令版本。宿主再次核对窗口、当前请求和节点。迟到结果不会
被重新标记为后来的请求。截图通过 `Captured(Vec<u8>)` 返回 PNG。失败通过
`CaptureFailed(WebError)`。截图过程中换页或隐藏会使原截图失效（`WebError::PageChanged`）。`BrowserState::error` 与 `WebSurface` 的失败同样是 `WebError`。

当前 macOS 后端使用主线程 `WKWebView` 子视图。绑定父窗口。支持 HTTP(S) 导航、
后退/前进、刷新/停止、聚焦和异步截图。`BrowserPolicy::allow_web` 默认关闭。
`about:blank` 始终允许。启用后仍拒绝文件、脚本和带凭据的 URL。重定向与新窗口链接
经过同一策略。新窗口链接留在同一浏览内容中。Windows/Linux 当前返回明确的不可用
状态。不创建占位浏览器。此边界不影响它们已有的窗口、文件对话框与 NativeContent
能力。

已挂载节点的隐藏保留浏览历史。原生视图隐藏并释放焦点。park 或销毁节点、撤回请求、
改变节点/策略或关闭父窗会移除原生视图。晚到回调被丢弃。节点再次挂载时创建新实例。
只导航至当前 Navigate 命令的目标或 `restore_url`。不会重放后退、停止或截图。
恢复页面后原生历史从新实例开始。应用应等待回流状态更新按钮。应用仍须在业务任务切换或
关闭时撤销自己的截图意图。不能仅在完成时比较当前任务（切走再切回也是新意图）。

原生子视图只支持有限平移和矩形裁剪。布局使用窗口逻辑坐标并跟随滚动。圆角裁剪、
非平移变换、透明度/滤镜组。或随后绘制的重叠 Runtime 内容。会暂时隐藏网页。避免
它遮住菜单和浮层。隐藏不缩小网页自身的布局尺寸。重复帧不会重新设置相同原生几何。
原生网页内容不会出现在 Runtime 离屏截图中。用户截图须使用 `BrowserCommand::Capture`。

可运行 `cargo run -p nana-ui --example native-browser --features hosted,bundled-fonts`。
通过示例页、说明页、后退、隐藏和截图按钮验证真实父窗。设置
`NANA_BROWSER_CAPTURE_OUTPUT=/tmp/nanaui-browser.png` 可保存网页 PNG。必须实际查看
原生窗口与 PNG 后才能宣称平台视觉和交互通过。编译及离屏树检查不能替代 WebKit 验收。

### 无头网页画面

`RuntimeProgram::web_surface_requests` 声明不挂在任何窗口上的网页实例，帧经
`WebFrameSink` 直接交给应用，事件经 `web_surface_event` 回流。`ShowWindow` 打开的交互窗口
由宿主平台层拥有，不是 Runtime 窗口，不进 `WindowService`。合同见
[GPU 参考](/reference/gpu#无头网页画面websurface)。

### Surface 故障恢复

Surface 创建、验证或材质 alpha 配置失败只暂停对应窗口。并以两秒间隔在现有共享 GPU 上重试。其他窗口继续绘制。`HostFailure::SurfaceRecovery` 报告窗口身份与首次错误。恢复成功后重置该窗口材质缓存并重绘。失败不关闭应用文档。恢复期间材质操作返回 `OperationFailed`。失败的材质操作不会保存新的覆盖值或透明偏好。若原生配置已部分改变。后续 Surface 恢复会重新应用上一次成功的设置。只有 Device 丢失才启动全局 GPU 恢复。Device 丢失导致的 Surface 失败不会逐窗口报告 `SurfaceRecovery`。standalone 恢复依次尝试各存活窗口作为新 Device 的基准。某扇窗口无法重建不会阻塞其他窗口。embedded 的局部 Surface 故障不会要求宿主更换 Device。

窗口拖动、边缘缩放与穿透控制保留底层错误分类：平台明确不支持时返回 `Unsupported`。操作被系统忽略或遇到其他 OS 错误时返回 `OperationFailed`。穿透事件与请求完成结果报告同一次操作的结果。

同一父窗口已有模态子窗口时。重复创建模态子窗口会失败。可以在现有模态子窗口内创建嵌套模态。请求聚焦父窗口会沿模态链转发到最深层活动子窗口。关闭父窗口会递归清理整条子窗口链。清理过程中不会重新启用或聚焦正在关闭的 Windows 父窗口。

`embedded-window-lifecycle --probe-device-loss` 在首帧前由宿主销毁外部 Device、通知管理器挂起并替换 GPU。然后执行相同的多窗口与焦点验收。它验证宿主通知/替换协议和恢复后的 present。不表示绘制中途恢复的性能数据。

创建描述符的尺寸必须有限且为正。位置必须有限。模态窗口必须指定父窗口。`WindowService::create_window` 对这些错误直接完成为 `InvalidParameter`。不入队、不唤醒宿主。standalone/embedded 的初始窗口同样在分配原生资源前校验。并且不能指定父窗口。有父窗口的窗口通过服务创建。

宿主直接销毁 `EmbeddedRuntime` 时。会先关闭请求队列并完成等待中的请求。再销毁应用状态。因此应用析构可以等待正在等待窗口请求的工作线程。未处理和后续请求均得到 `HostStopped`。`embedded-window-lifecycle --probe-host-stop` 覆盖这一退出顺序。

### 屏幕取色（ColorSampler）

`nana-window` 提供跨平台一次性屏幕取色边界 `color_sampler_support()` 与 `pick_screen_color(owner, request_id, completion)`，输出归一化为 `[0.0, 1.0]` sRGB（alpha 固定 `1.0`），并按 `ColorSamplerResult::{Picked, Cancelled, Failed}` 回传（失败记入 `window.color_sampler.failed`）：

- **macOS**：校验 AppKit `NSView` / `NSWindow` 属主句柄后调用系统 `NSColorSampler`。
- **Linux（Wayland 与 X11 严格分离）**：Wayland 会话（`WAYLAND_DISPLAY` 非空或 `XDG_SESSION_TYPE=wayland`）必须具备 `org.freedesktop.portal.Screenshot`（v2+ `PickColor`），**即使存在 XWayland `DISPLAY` 也不会在 Wayland 会话或 `RawWindowHandle::Wayland` 下回退到 X11**，Portal 不可用时显式返回 `ColorSamplerSupport::Unsupported` / `ColorSamplerError::Unsupported`。纯 X11 会话通过根窗口抓屏与 1×1 `XGetImage` 读取像素，优先按 `red_mask`/`green_mask`/`blue_mask` 位掩码解码（兼容 TrueColor/BGRX/5-6-5/10-bit visual），掩码为零时（如 indexed visual）再回退到 `XQueryColor`。
- **Windows**：专用 worker 线程启用 `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2` 并带 `catch_unwind` 兜底；通过 `MonitorFromPoint` + `GetDpiForMonitor` 随光标移动实时按显示器 DPI 重算放大镜尺寸与偏移（并处理 `WM_DPICHANGED`）。overlay 与放大镜均默认请求 `WDA_EXCLUDEFROMCAPTURE`，仅在其不被会话/驱动支持时才在 `ShowWindow` 前延迟采集一次虚拟桌面快照作为回退。
