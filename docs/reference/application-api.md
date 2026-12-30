# 应用 API

这篇给你查入口。你第一次写应用，先看 [快速开始](/guide/quick-start) 和 [框架如何运行](/reference/how-it-works)。签名以 rustdoc 为准。这篇不复制每一份类型。

## 你该依赖什么

| 消费方 | crate / 包 | 入口 |
| --- | --- | --- |
| 新的桌面界面 | `nana-ui`（feature `hosted`） | `nana_ui::runtime`、`ApplicationState`、`RuntimeApplication`、`NanaApplication::builder` / `run_runtime` |
| 窗口设置 / 输入 / 路径类型 | 独立几何与路径原语在 `nana-path`；窗口/平台原语在 `nana-ui-platform`（经 `nana_ui::path` / `nana_ui::platform` 再导出）；输入合同在 `nana-ui-input` | `nana_path`、`WindowDescriptor`、`WindowHandle`、`CanonicalInputEvent`、`InputPayload`、`InputEndpoint`、`HostServices`、`BoundedBackgroundWorker`、`SingleflightGate`、`TtlBackgroundCache`、`DeadlineCoalescer` |

不要直接依赖 `nana-ui-devtools`、`nana-css-parity` 来画产品界面。前者是无头调试。后者是 CSS 对照测试。

```mermaid
flowchart LR
  App["ApplicationState / RuntimeProgram"] --> Host["run_runtime / EmbeddedRuntime"]
  Host --> Docs["RuntimeDocument"]
  Host --> GPU["GpuContext + FrameContext"]
  Docs --> Runtime["UiWorld → UiScene"]
  Runtime --> Painter["SceneWgpuPainter"]
  GPU --> Painter
  Painter --> Surface["窗口或 ExternalSurface"]
```

### 输入：一条路由

长期 conformance 矩阵与可重复命令见 [Issue 243 输入 conformance](/reference/input-conformance)。

所有输入只有一种形态：`CanonicalInputEvent`（`nana-ui-input`。经 `nana-ui-platform` 和
`nana-ui` 再导出）。原生窗口、devtools、Android 和测试都在自己的边界把原生事件降级成
它一次。之后只走一条路由：

```text
宿主降级 → InputSequencer 盖戳（source / device / generation / sequence / timestamp）
        → InputEndpoint（有界；相邻 pointer move 与 wheel 合并）
        → 捕获阶段：AppContext::probe_input → RuntimeProgram::claim_input(InputProbe) → InputClaim
        → AppContext::route_input_with_claim（Runtime，按 source 绑定的 document）
        → RoutedEvent → 宿主 → RuntimeProgram::input_event(RoutedInput)
```

- **负载**：`Pointer`（含宿主多击计数 `click_count: u8`，可通过 `PointerState::pointer_event_at` 等统一时间源更新）、`PointerEnter` / `PointerLeave`、`Wheel`、`Key`（物理键为 W3C
  `code`。如 `KeyA`。逻辑键为布局解析后的名称）、`Text(CommittedText)`、`Composition`、
  `Focus`、`AccessibilityAction` 以及设备与 source 的连接/断开。一次按键和它输入的文本是两个事件。文本带着按键的
  sequence：按键被控件处理（快捷键、焦点切换、提交表单、终端已发出字节）时。路由丢弃这段
  文本。不会再插入。IME 组字只经 `Composition`。从不由按键名推导。应用按键策略
  （`AppContext::on_key`）和 keymap（`KeymapLayer::resolve_key`）读的就是这一份
  `KeyInput`：物理键留在 `physical`，快捷键按 `logical` 匹配，修饰键四位原样抄进
  存储用的 `KeyModifiers`。公开的键盘事件只有这一份。`FileDrag(FileDragInput)`
  是从窗口外拖入的文件（悬停、放下、取消）。由路由交给登记的放置目标，发出 `FileDropEvent` 与携带外部只读引用 `DataTransfer`（`text/uri-list`，不自动读取文件内容）的 `DragDropEvent`。
  `RoutedInput::pointer_hit` 是它所在或落下的目标。程序想在整个窗口接收文件。就在
  `input_event` 里读 `FileDragKind::Drop` 的路径。`DataDrag(DataDragInput)` 是从窗口外拖入的其他内容
  （HTML、PNG、链接、文字）。同样由路由交给列出其格式的目标，以 `DropKind::Data` 的 `DragDropEvent` 到达。
- **读屏操作**：读屏等辅助技术对控件的操作（点按、调值、展开、设置焦点等）不经上面的路由，由
  `RuntimeProgram::accessibility_action` 执行。执行成功后，宿主以 `InputPayload::AccessibilityAction`
  调用一次 `input_event`，`disposition` 的 `handled` 与 `prevent_default` 为真。应用在 `input_event`
  里做的收尾（取出控件回调排下的工作等）因此对读屏同样生效，不必另写一处。
- **内部类型化拖拽（`DragSource` -> `DropTarget`）**：节点通过 `AppContext::set_drag_source` / `El::drag_source`
  声明内部拖拽源（支持 `DropKind::Custom` 与 `DropEffects` 的 `Copy` / `Move` / `Link`），通过
  `set_drop_target` / `El::drop_target` 声明接受的 `DropKind`、`DataFormat` 与动作集。拖拽超过阈值后由
  `DragSource` 延迟产生 `TransferOrigin::Internal` 的 `DataTransfer`（可携带进程内校验 `InternalPayloadToken`
  类型化对象，绝不通过外部 MIME 伪装或泄漏裸 OS 句柄），在源节点发出 `DragSourceEvent` 并在最深匹配目标发出
  `DragDropEvent::{Entered, Moved, Left, Dropped}`；按 `Esc`、指针取消、窗口失焦/关闭或源节点销毁时自动结束会话并使延迟提供者失效。
- **绑定**：`AppContext::bind_input_source(source, generation, document)` 返回
  `Result`。generation 回退或同一 generation 换 document 都会被拒绝（`InputBindError`）。
  `unbind_input_source` 先让仍被按住或捕获的指针走一次与显式 `PointerCancel` 相同的取消。
  再撤销捕获与悬停。窗口关闭后重开会用更新的 generation。迟到的旧事件不会被接受。
- **路由状态属于 context**：每个 source 的指针身份、顺序、断连标记、光标与文本输入槽位都
  存在它所绑定的 `AppContext` 里。两个窗口不会共享指针、IME 所有者或光标。事件的时间取自
  它自己的时间戳（Runtime 动画时钟域）。tooltip 延迟、悬停探测和多击判定都用这个时间。
- **焦点**：窗口失焦只取消该 source 按住与捕获的指针和它正在悬停的文件拖放。document 的焦点控件保持不变。重新
  获得焦点时把文本输入状态再交给宿主一次。只有 source 断开且再没有其他获得焦点的 source
  驱动同一 document 时。才清除 document 焦点。
- **命中**：未捕获的指针事件只做一次命中查询（`UiWorld::hit_test_queries` 计数）。overlay
  路由、悬停、诊断 hover、handle 探测、光标和 `RoutedInput::pointer_hit` 共用这一个结果。
  被捕获的指针事件不做命中查询。稳态指针移动（包括每次都切换悬停的移动）不分配内存。
- **drain**：`drain_input` 把事件从端点取出后再路由。任何事件都不会卡在队首。原生宿主对
  状态转换（按下、抬起、按键、文本、组字、焦点）立即 drain。指针移动和滚轮在事件循环本轮
  末尾或下一次重绘前 drain。因此程序每轮看到的是合并后的一个 move。
- **结果**：`InputRouteOutcome` 给出 `handled`、`prevent_default`、`pointer_hit` 和
  `invalidated_work`。`handled` 与 `prevent_default` 相互独立：阻塞型 overlay 可以阻止宿主
  默认行为而不表示控件处理了事件。`AppContext::input_counters()` 给出路由、拒绝、悬停变化、
  光标与文本输入更新次数。以及被丢弃的文本数。命中查询、焦点与捕获变化只进诊断指标。
  `claimed` 标出程序在捕获阶段认领的事件，`disposition()` 把它带进 `InputDisposition::claimed`。
- **捕获阶段**：相当于 DOM 在窗口根上的捕获监听。宿主路由每个事件之前先问
  `AppContext::probe_input`：只有按键按下与抬起、任意按钮的指针按下和滚轮会被交出，其余
  （移动、抬起、取消、进出、文本、组字、焦点、文件拖放、导航）从不交出。`InputProbe` 带着
  `event`、`pointer_hit`（与路由后的 `RoutedInput::pointer_hit` 同一算法：捕获者，否则指针下
  事件能到达的最上层节点；只读，不改悬停、不计命中次数；控件尚未动作，所以一次只会关闭
  Popover 的按下仍报告它落在哪）和 `focused`。程序在 `RuntimeProgram::claim_input` 里回答
  `InputClaim::Pass` 或 `Claim`，宿主再把回答交给 `route_input_with_claim`（`route_input`
  就是 `Pass`）。被认领的事件不到达任何控件：不记录按下、不激活、不捕获、不改焦点、不关闭
  Popover 或菜单、不计多击、不开始拖拽、不弹上下文菜单、不滚动、不派发按键也不进 keymap。
  被认领的指针按下仍按移动到该点处理位置、悬停与光标，按钮与修饰键细节照常更新；同一按钮
  之后的抬起与取消（包括宿主合成的 `button == -1` 取消）自动认领，不再询问程序；期间的移动
  照常派发，但没有可拖的东西。如果同一指针另有未认领的按下，取消仍派发给控件以结束它，同时
  报告为已认领。被认领的按键按下丢弃它输入的文本（与 `suppress_text_for` 同一机制），被认领
  的抬起不派发。之后程序照常在 `input_event` 收到该事件，`disposition` 为
  `handled`、`prevent_default`、`claimed` 均为真。原生窗口、`HeadlessRuntime`（及其上的
  devtools `HeadlessHost`）走同一个宿主辅助函数，语义一致。

宿主能力走 `HostServices`（同样在 `nana-ui-input`）：

- **光标**与**文本输入（IME）**是“最新值”槽位。不是请求队列：Runtime 只在值变化时调用
  `set_cursor(CursorIcon)` 和 `set_text_input(Option<&TextInputContext>)`。窗口重新获得焦点
  时再发一次文本输入状态。`TextInputContext` 携带用途（普通、密码、终端）、候选框锚点（插入
  符。逻辑坐标）和选区附近最多 `SurroundingText::MAX_BYTES`（4000 字节）的文本窗口。字段再
  大也只复制这个窗口。密码与终端不提供周围文本。原生宿主把 Runtime 的光标与窗口边框缩放
  光标、程序的 `WindowCursor` 覆盖合成后再设给窗口。
- **剪贴板与 `DataTransfer`** 是唯一有返回值的调用。`HostServices` 与 `ClipboardHost` 在保留
  `read_clipboard` / `write_clipboard` 文本便捷方法的同时，统一以 `DataTransfer`（`read_clipboard_transfer` /
  `write_clipboard_transfer`，以及图片便捷入口 `read_clipboard_image` / `write_clipboard_image`）作为权威契约，
  支持 `text/plain`、`text/html`、`text/uri-list`、`image/png`、`image/rgba8`、`application/octet-stream`
  及经校验的自定义 MIME，大载荷通过 `TransferProvider` 按需延迟提供并在取消/源销毁或超限时 fail-closed。
  桌面原生宿主（`nana-window::NativeClipboard`）在 macOS（`NSPasteboard`）、Windows（Win32 Clipboard / `CF_HTML` /
  `CF_HDROP`）与 Linux（Wayland `wl-paste`/`wl-copy` 或 X11 `xclip`；无后端时显式返回 `Unsupported`）上映射多格式与延迟读取，
  整个进程只打开一次。Windows 上剪贴板只有位图（`CF_DIB`、`CF_DIBV5` 或 `CF_BITMAP`，如 Print Screen）而没有 `PNG` 格式时，
  读取会把未压缩的 24/32 位位图转成 `image/png` 与 `image/rgba8` 条目。写入的 `text/uri-list` 里有本机文件时，
  同时写出 `CF_HDROP` 和值为复制的 `Preferred DropEffect`，资源管理器可以直接粘贴；网址只留在 `text/uri-list`。在复制/剪切/粘贴快捷键在按键链中原来的位置同步发生：应用
  的按键策略（`on_key`）和终端先看到按键。宿主不等待忙碌的后端。返回 `HostServiceError::Busy`。
  剪贴板拒绝写入时。剪切不删除文本。
  `clipboard_change_count()` 回答剪贴板的变更序号：任何进程的每次写入都让它前进，读取不变。
  macOS 读 `NSPasteboard.changeCount`，Windows 读 `GetClipboardSequenceNumber`（为 0 视为不可见）。
  默认实现、X11/Wayland、Android 与 OHOS 回答 `Unsupported`；`HeadlessHostServices` 对自己的私有剪贴板计数，
  `set_clipboard` / `set_clipboard_transfer` 也算一次外部写入。富文本编辑器复制后记下它，粘贴时序号相同才贴回进程内的富文本，
  不支持时按文字匹配。
- `HeadlessInput` 是没有窗口的输入源（devtools、测试、离屏测试工具）。自带
  `HeadlessHostServices`。保存宿主本应显示的光标与 IME 状态和一个私有剪贴板。
  `UnsupportedHostServices` 给不需要这些能力的宿主。

仍在范围之外、没有用无头结果代替的：远程 source 的认证/重放/限流。跨线程 endpoint 的
同步与进程级内存配额。canonical 负载的正式 FFI/序列化版本（Rust enum 布局不是 wire 格式）。
嵌套 NanaUI 的坐标变换（#251。随 #247 的真实嵌入生产者再加）。以及真实 Windows IME、
Android、XR 与 accessibility provider 的设备验收。

新代码从 `nana_ui::runtime` 引入控件。crate 根控件兼容面已删除。`runtime::internal` 仅给 Gallery 和宿主适配器、迁移检查使用，已隐藏文档，不是第二套产品 API。`runtime::host` 是 Scene / GPU slot 类型。`runtime::perf` 是帧计数。不是视图状态。

### 根级兼容入口迁移

| 旧入口 | 新入口 | 状态 |
| --- | --- | --- |
| `nana_ui::Button`、`Text`、`Workspace` 等根级控件 | 已删除 | 使用 `nana_ui::runtime::{Button, Text, Workspace, ...}` |
| `nana_ui::Textarea` | 已删除 | 使用 `nana_ui::runtime::TextArea` |
| `AppContext::world_mut()` / `compat_world_mut()` | 已删除 | 使用 `commit_mutations` 及 `AppContext` 显式方法 |
| `nana_ui::dock::*` | `nana_ui::runtime::{Dock, DockWorkspace, ...}` + 宿主适配器 | Dock 树只属于 Runtime |

`world_mut` 与 `Textarea` 兼容入口已删除。后续新增能力只能进入 `runtime`
或明确的宿主兼容模块。

### 能力权威

每项只有一个 owner 和一条推荐调用。Action/Menu 的转换与分发（`ActionRegistry` + `Keymap` + `MenuActionMap` + `AppContext`）已收口，Theme 由 #108 / #110 验收，推荐写法的迁移指南由 #291 验收。

| 能力 | Owner 与推荐调用 | 保留入口 | 删除条件 |
| --- | --- | --- | --- |
| 组件更新 | `update_component` / `set_component` / `create_component` | `create_view`（`doc(hidden)` host primitive，不跑 component project） | 宿主适配器不再需要未投影的占位节点 |
| CSS 颜色 | `nana-ui-css` 解析字符串。PaintScript 只接受 semantic role 与 typed RGBA | 调用方传入的 color parser | 不在 Runtime 再写一套 CSS parser |
| 虚拟列表 / 表 / 树 | `VirtualList::materialize_retained_in` / `VirtualTable::materialize_retained_in` / `VirtualTree::materialize_retained_in` | 无（legacy `materialize_virtual_*` 已删除） | 已删除；`scripts/check-api-convergence.py` 拒绝重新引入 |
| 查询编辑 | `TextInputState`，经 `query_text()` / `set_query()` | 无第二份 query 字段 | 查询权威保持这一份 |
| 虚拟行身份 | `each_virtual::Unit::Row { columns, keys }` | 无哈希身份 | 行身份保持结构化 key |
| 事件订阅 | 宿主自己的 stream | 无（`Subscription<T>` 已删除） | 已删除；`scripts/check-api-convergence.py` 拒绝 `Subscription::new` |
| GPU surface | `HostedGpuShared::resize_surface` / `prepare_surface_frame` | `HostedGpuSurface::resize` / `prepare_frame`（`doc(hidden)` advanced） | 仍有宿主把 surface 与 device 拆开持有时保留 |
| 默认 GPU renderer | `scene_gpu_renderers`：`None` 与空表都不安装演示 renderer。需要时显式返回 `default_scene_gpu_renderers()` | 无隐式 `"gpu-view"` | 演示 painter 保持 opt-in |

### 动作、快捷键与菜单分发

`ActionDescriptor` 只有一个，定义在 Runtime（`nana_ui::runtime`，`nana_ui` 再导出同一个类型）：keymap 读 `id` / `enabled` / `when`，命令面板与菜单适配器另外读 `label` / `category` / `keywords`。只绑快捷键的宿主用 `ActionDescriptor::new(id)`，要进面板或菜单的用 `ActionDescriptor::labeled(id, label)`。

- **ID 规范化**：`ActionId::normalized()` 会裁剪首尾空白并拒绝空或纯空白 ID。`ActionRegistry`、`KeyBinding`、`Keymap`、`MenuActionMap` 与 `AppContext` 在注册、绑定和查找时统一走这一规范化。
- **单一注册表与动态属性**：`ActionRegistry` 按注册顺序保序。除了静态 `set_enabled` / `set_label`，可用 `bind_enabled` / `clear_enabled_binding` 与 `bind_label` / `clear_label_binding` 绑定随上下文与历史状态变化的可选判断和动态文案（例如配合 `store_with_history` 的 `"撤销: ..."` / `"重做: ..."`），并用 `resolved_label` 读取。`is_available`、`available`、`search`、`palette_items`、`action_menu_item` 与 `MenuActionMap::sync_menu_bar` 共用这套求值。
- **薄 DTO 转换适配器**：
  - `ActionRegistry::palette_items(query, context, keymap)` 生成 `nana_ui::runtime::CommandPaletteItem` 列表。
  - `ActionRegistry::action_menu_item(id, context, keymap)` 生成单个 `nana_ui::runtime::ActionMenuItem`（带动态标签、`.disabled(...)` 与快捷键提示，快捷键文案通过 `Keymap::display_binding` 获取）。
  - `MenuActionMap` 维护数字菜单项 ID（`u32`）与规范化 `ActionId` 的双射（`bind` / `unbind_menu_id` / `unbind_action` / `action_for` / `menu_id_for`），通过 `menu_entry` 构造 `MenuEntry`，并用 `sync_menu_bar`（借助 `Keymap::menu_shortcut`）同步 `MenuBar` 中的标签、启用状态与快捷键展示。
- **按键的写法**：`CapturedStroke`（`nana_ui::command::KeyStroke` 是同一个类型）记的是键，不是打出来的字。主键盘的数字键写数字，拉丁字母跟着键盘布局走，按着 Shift 或 Alt 打出的符号、别的文字和死键退回键盘上的位置：Shift+1 记成 `Shift+1`，Option+A 记成 `Alt+A`。加号键就是等号键：`Ctrl+=`、`Ctrl++`、`Ctrl+Shift+=` 和小键盘的加号是同一个组合。带 Shift 写的符号换成它所在的键，`Shift+?` 就是 `Shift+/`，查占用和冲突时也按同一个算。只按修饰键不算一个键。`to_string()` 只有一种写法，各平台一样：`Ctrl+Alt+Shift+Meta+K`，键名用全名（`Escape`、`ArrowUp`、`PageUp`）；`parse()` 读回同一个键，读的时候不分大小写，修饰键不论次序，长短名都认（`Esc`、`Up`、`PgUp`、`Cmd`、`Win`）。平台的主修饰键写 `Primary`（也认 `Mod`、`CmdOrCtrl`），macOS 上是 Command，别处是 Ctrl，代码里用 `KeyModifiers::primary()`；默认绑定用它写一份就够，存回去时写成当时的那个键；多段快捷键用 `format_key_sequence` / `parse_key_sequence`。`display()` 是给人看的，按平台写。问号不在这个键上的键盘布局，`Keymap::resolve_key` 先按键、再按打出来的字对，所以写成 `Shift+?` 的绑定照样能用。
- **默认按键和用户按键**：`Keymap::new` 放默认绑定，`set_user_keys(action, sequences)` 用用户的按键换掉这个动作的默认按键（`when` 沿用默认绑定的），空列表表示不要按键。用户的键从别的动作的默认按键里拿走，两个动作不会同时占着一个键；`clear_user_keys` / `clear_all_user_keys` 恢复默认，被拿走的键也还回去。设置文件只存 `all_user_keys()`，要按它给的次序存成列表，读回来按同样的次序设：两个动作要了同一个键时，后设的拿到，按动作名排序存的话重启以后键会换主人。`bindings_for(&action)` 是现在生效的按键，`holders_of(&sequence, &action)` 列出这组键会碰到的其他动作（一样的键，或一段是另一段的开头，并且两边的 `when` 可能同时成立），`conflicts()` 列出同一层里写了同一组键的动作，键归后写的。
- **录键**：`KeyCaptureLayer` 默认用 Escape 取消、Delete 和 Backspace 清空。要把它们本身录成快捷键，用 `.capture_escape(true)`、`.capture_delete(true)`；录 Escape 时应用要另给一种取消的办法。
- **`AppContext` 分发与路由顺序**：
  - `bind_action_handler` / `unbind_action_handler` / `has_action_handler` 绑定动作执行闭包，`can_dispatch_registered_action` 查询 `ActionRegistry` 与处理器是否都可用，`dispatch_registered_action` 统一做可用性校验与执行。
  - `dispatch_keymap_key` 与 `dispatch_routed_key` 将键盘输入接入 `Keymap::resolve` 与 `dispatch_registered_action`。其中 `dispatch_routed_key` 先检查 `disposition.prevent_default`——模态遮罩（`OverlayHost`）、IME 组字、展开的 `AppMenuBar`、`AppContext::on_key` 或聚焦编辑框已消费默认行为时直接放过，避免快捷键越层误触。
  - `dispatch_menu_action`（按 `MenuActionMap` 与 `menu_id`）与 `dispatch_palette_event`（响应命令面板 `Select`）同样经 `dispatch_registered_action` 分发。
- **文档上下文采集**：`AppContext::document_key_context(document, base)` 在应用传入的 `base` 上自动补全 `CONTEXT_MODAL`（存在阻断模态层）、`CONTEXT_TEXT_INPUT`（焦点在可编辑文本控件）与 `CONTEXT_IME_COMPOSING`（正在 IME 组字）。

## Cargo feature

`nana-ui` 默认不开启任何 feature（`default = []`）。启用 `gpu`（或隐含它的 `hosted`）仅编入当前平台主图形后端；全部可按职责按需打开，或直接用 `full`。详见 [布局与特性迁移指南](../guide/migration-layout-and-features.md)：

| feature | 作用 |
| --- | --- |
| `hosted` | `run_runtime`、winit `0.31.0-beta.4`（crates.io）、AccessKit；隐含 `gpu` |
| `gpu` | `SceneWgpuPainter`、`HostTexture`、`GpuTextureView`、`GpuView`（仅含平台主图形后端） |
| `wgpu-backends` | 在启用 `gpu` 时打开跨平台全部标准 WGPU 后端（`dx12`、`vulkan`、`gles`、`metal`）；含于 `full` |
| `runtime-wgsl` | 启用运行时 WGSL 编译回退（`naga` / `wgpu` WGSL）；关闭时仅加载预编译管线并在内置阶段缺失/失败时发出 `gpu.shader.build_failed`，自定义 WGSL `MaterialProgram` 发出 `gpu.material.rejected` |
| `bundled-fonts` | 嵌入 Noto Sans SC 可变字体（`wght` 400–700，约 4.2 MiB）并注册为界面字体。不开则界面文字与 SVG 文字都用系统字体，取舍见[外观](look.md#内置字体还是系统字体) |
| `components` | 下面组件族（含 `qr-code`）的聚合 |
| `full` | `bundled-fonts` + `components` + `hosted` + `http-fetch` + `icu` + `image-codecs-extra` + `runtime-wgsl` + `snippet-transforms` + `svg` + `syntax-highlighting` + `wgpu-backends` |
| `icu` | 用 ICU4X 编译期本地化格式化；关闭时回退 `PlainFormatter` 并在首次请求本地化格式化时发出 `resource.icu_unavailable` |
| `http-fetch` | 打开 `nana-ui-platform/fetch` 支持 `http(s)://` 资源拉取；关闭且未提供自定义 `FetchHost` 时并发出 `resource.fetch_unavailable` |
| `image-codecs-extra` | 打开 `image` 的 JPEG / GIF / WebP 解码；关闭时仅保留 PNG，遇到对应格式并发出 `resource.image_codec_unavailable` |
| `svg` | SVG 图片：`url()` 纹理和 `Image` 里的 SVG 文档，以及宿主包的只有 SVG、没有 shapes 的图标。图标按自己的几何绘制，不需要它。关闭后 SVG 图片按无法读取的文件处理并发出 `resource.image_codec_unavailable`，`usvg`、`resvg`、`tiny-skia`（约 0.8 MiB）不链接。只在 `gpu` 开启时生效 |
| `snippet-transforms` | snippet 里的正则变换（`${1/(.*)/${1:/upcase}/}`）。关闭后 snippet 照常解析、展开、联动占位符，变换原样返回并在首次触发时发出 `runtime.snippet.transform_unavailable`；正则引擎（约 0.7 MiB）不链接 |
| `area-layout` / `calendar` / `charts` / `diagram` / `diff-view` / `dock` / `graph-canvas` / `image-viewer` / `paint-script` / `property-grid` / `qr-code` / `reorder-list` / `rich-text` / `terminal` / `timeline` | 按需打开对应可选组件族并再导出该族（门面转发至 `nana-ui-widgets` / `nana-ui-shell`，其中 `charts`、`rich-text` 同时转发至 `nana-ui-renderer`；`reorder-list` 取代了原 `controls` 名称；`dock` 同时转发至 `nana-ui-host-desktop/dock` 并带上宿主适配 `nana_ui::dock` 与 `runtime_dock_window_update`）。未启用则该族不参与编译。历史 no-op 别名（`overlays`、`selects`、`controls` 等）已删除，改用 `components` / `full` |
| `syntax-highlighting` | `TextArea` 的 `"highlight"` presenter |
| `no-default-app-icon` | 应用总是注册自己的图标：不链接默认图标标记，没有图标的窗口沿用平台默认。只由应用打开 |
| `accesskit-tree` | `AccessTreeProjector` 的 TreeUpdate 投影导出，给自接平台适配器的宿主（如 Android `accesskit_android`）；`hosted` 已隐含 |

Cargo 不会因你写了 `CalendarHeatmap` 就自动打开 `calendar`。

## 应用身份、路径与诊断

进程级设置走 `NanaApplication::builder(ApplicationIdentity)`：解析并发布 `ApplicationPaths`（`NanaApplication::paths()` 随处可取）。可选 `.diagnostics(DiagnosticsConfig::default())` 打开结构化诊断。然后 `.run::<P>(WindowDescriptor)`。`run_runtime` 仍可直接用。只是不设路径、不开诊断。业务不要自己拼 `./runtime/...` 或平台目录。从 `ApplicationPaths` 取逻辑位置（`runtime_resources`、`data`、`config`、`cache`、`logs`、`crash` 等）。`app_data_dir` 保留。在桌面平台的安装布局下与 `ApplicationPaths::data` 相同（便携版的 data 在 `<root>/data`）。详见 [诊断与应用路径](/reference/diagnostics)。

打包后的应用用 `nana_ui_platform::application_identity!` 声明身份：它会在二进制里留下身份标记。packager 与 validator 都拿它比对。开启 `packaged-resources` feature 后。调用 `.resource_packs(ResourcePackOptions)` 会读取 package manifest。并把 `.nrpack` 资源包挂载到 `nana://res/<逻辑路径>`。样式、`@font-face`、`url()` 都能直接引用。安装版和便携版里。没有显式 base 的相对 `url()` 以 `runtime_resources` 为基准。不再以 CWD 为基准。详见 [打包与分发](/reference/packaging)。

## RuntimeProgram

普通 Rust 应用优先实现 `ApplicationState`。由 `RuntimeApplication<State>` 管理
每个窗口的 `RuntimeDocument` 和资源注册表。最小可运行程序见
`crates/nana-ui/examples/application-counter.rs`。
下列低层合同用于自行管理窗口/文档的嵌入式宿主。

只从 Rust 类型、`view!` 或 `.vue` 创建控件时，内置控件在引用处按需进入 `ComponentRegistry`（未创建过的内置控件不会链接进最终二进制）；自定义控件通过 `ComponentView` 与 `RegisterableComponent` 注册。详见 [布局与特性迁移指南](../guide/migration-layout-and-features.md#4-已移除的公开-api)。

`ApplicationWindow::demand` 与低层 `RuntimeProgram::frame_demand` 使用同一
`FrameDemand`：默认 `OnDemand`。单次截止时间 `At(Instant)`。持续刷新
`Continuous(NonZeroU32)`。120 代表请求 120Hz。不是显示器刷新率保证。
宿主会把 `UiScene::compositor_needs_tick` 合并进该窗口的 present cadence。
compositor overlay 不改写程序自己的 `frame_demand`。也不唤醒无关窗口。
合成器轨道、逐字 reveal / 循环动效和图表过渡在可见窗口上默认以 120Hz 呈现。
程序要给某扇窗口封顶时实现 `RuntimeProgram::max_frame_rate`（`ApplicationWindow::max_frame_rate`）：
返回 `Some(30)` 后，程序自己的 `Continuous` 与框架加上的合成器节拍都不超过 30Hz。
这些动画按绝对时间求值，封顶只少出帧，不会变慢。`At` 截止时间、输入和显式重绘不受它限制。
默认 `None` 不封顶。
device/surface 丢失后宿主调用 `RuntimeDocument::set_surface_generation`。
资源更新使用 `TextureSlot`。详细变更和当前验收范围见
[高刷新重构](https://github.com/sena-nana/NanaUI/tree/docs-archive/archive/docs-notes/high-refresh-refactor.md)。

应用实现这个 trait。再 `run_runtime::<App>(WindowDescriptor::new("…"))`。

| 方法 | 职责 |
| --- | --- |
| `initialize` | 建程序实例；可返回要在第一帧 `update` 的消息。被调用的时刻就是启动的 `UiReady`，只建第一屏，重活交给任务，见 [两阶段启动](/reference/startup) |
| `startup_takeover` | 可选；`initialize` 建的文档是否立即接管 Early Splash（默认 `Immediate`），`Deferred` 则等 `context.startup().take_over(ticket)` |
| `startup_changed` | 可选；启动阶段变化（请求、撤回、交接完成） |
| `with_document` / `with_document_mut` | 按 `WindowId` 在访问闭包中交出 `RuntimeDocument` |
| `update` | 宿主级消息；保持便宜 |
| `theme` | 返回注册表解析后的 `Arc<CompiledTheme>`；Light/Dark 是预制主题，身份由 `ThemeId` 表示 |
| `window_material_mode` | 可选；默认实色 |
| `host_textures` | 默认；slot → `HostTexture` |
| `prepare_window_frame` | flush 前准备纹理。窗口遮挡或最小化时 `FrameDemand` 到期仍会调用，包括 0 维；不 flush、不 present。producer encode 仅在尺寸可画时跑 |
| `window_frame_presented` | present 后释放旧资源。隐藏 GPU tick 不调用 |
| `scene_gpu_renderers` | 高级。`None` = 不注册自定义 renderer（不会隐式安装演示 `"gpu-view"`）；空表 = 明确没有自定义 renderer。需要内置演示 painter 时显式返回 `default_scene_gpu_renderers()` |
| `scene_resource_producers` | 高级。按图离屏；第一次可忽略 |
| `bind_window` | present 之后填内容 |
| `rebuild_gpu` | 设备丢失后重绑资源 |
| `window_event` | 窗口生命周期。系统关闭与标题栏关闭按钮都只发 `CloseRequested`，宿主不自行关窗；返回 `WindowCommand::Close(id)` 或 `exit()` 才关闭。默认实现立即关闭，需要先保存的程序可稍后再返回 |
| 通过 `WindowHandle::set_menu_bar` 设置菜单 | 原生菜单栏；选中项用 `take_menu_activations()` 每帧 drain，见 [窗口](/reference/window#菜单栏) |
| `claim_input` | 捕获阶段，Runtime 派发之前。按键、任意按钮的指针按下和滚轮先交给它，参数 `InputProbe` 带 `event`、`pointer_hit` 与 `focused`；返回 `InputClaim::Claim` 则没有控件收到该事件（被认领按下的抬起与取消随之认领），默认 `Pass`。语义见上文「捕获阶段」 |
| `input_event` | Runtime 派发之后的原始输入，含捕获阶段的结果。参数 `RoutedInput` 同时带 `event`、`pointer_hit`（仅指针与滚轮）和 `disposition`；已消费事件仍派发，应用快捷键应检查 `disposition.prevent_default`，`disposition.claimed` 标出被程序认领的事件。读屏操作执行后也到这里一次，见上文「读屏操作」 |
| `next_wakeup` / `wake` | 与重绘无关的定时工作 |
| `host_failure` | 宿主已从该错误恢复；默认忽略 |

`RuntimeProgramContext` 提供 `window_id`、`geometry`、`gpu()`、`material()`、`dispatch`、`run_task`、`startup()`（启动记录与接管请求）。原生窗口句柄不穿过这条边界。

### 分阶段构建的程序（`Staged`）

有的程序在宿主启动时还建不出来：要在工作线程读设置、开设备，再一轮一页地挂页面，让启动画面在中间照常呈现。这时实现 `Launch`（`type Program` 是最终的程序），运行 `run_runtime::<Staged<MyLaunch>>(..)`：

- 构建期间，`Staged` 用 `Launch::document` 回答主窗口的文档（其他窗口这时不会打开），用 `Launch::theme_mode` / `window_material_mode` / `window_background` 回答外观，消息交给 `Launch::update`。
- `Launch::update` 返回 `LaunchUpdate::Ready(program, update)` 后，`Staged` 把动画时钟交给程序，此后**所有**钩子原样转给它；`RuntimeProgram` 以后新增的钩子也一样，应用不必逐个转发。
- 构建期间宿主发来的窗口状态事件（指针在场、焦点、可见性、几何、窗口模式、显示器、系统外观与偏好）只在变化时发送，之后不会重发。`Staged` 保留每种的最后一条，在程序建好时按到达顺序各交给它的 `window_event` 一次。`Ready`、`CloseRequested` 与各种请求的答复不补发。
- 启动画面：`Staged` 对宿主回答 `Deferred`；程序建好、且它自己的 `startup_takeover()` 是 `Immediate` 时，由 `Staged` 代它申请接管，宿主还没发票据就每 50 ms 再问一次，超过 `Launch::TAKEOVER_TIMEOUT`（默认 30 s）调用 `Launch::takeover_failed`（默认退出）。程序回答 `Deferred` 时自己去接管。
- 关联函数 `gpu_backend_policy` / `startup_window_material_mode` 取最终程序的。

### 无窗口运行整个程序（`HeadlessRuntime`）

离屏验收要跑的是真实程序，不是摘出来的一份文档。`nana_ui::headless::HeadlessRuntime<P>` 用 `GpuContext` 和主窗口几何 `P::initialize`，再按 Scene 宿主的顺序驱动钩子；程序自己持有文档，宿主经 `with_document` 读写，不把文档搬进会话再搬回来。

- `turn()` 是宿主的一轮（返回 `HeadlessTurn { work: WorkCounters, did_work: bool }`）：窗口请求、排队的消息（`update`）、到期的 `wake` 与动画帧，然后每个可见窗口一帧：`prepare_window_frame`、布局、`window_frame_presented`，有消息后再 `bind_window`（单窗重绘 `present(id)` 返回 `Option<WorkCounters>`）。主窗口在第一帧后 bind 一次，相当于原生宿主里装上程序的那条消息。
- `input(id, payload, text)` 先走捕获阶段（`claim_input`），再经该窗口自己的输入源路由进文档，然后交给 `input_event`；`accessibility_action` 执行操作后同样交给 `input_event`；`window_event`、`resize` 同理走钩子。`update`、`dispatch`、`wake` 给验收脚本补一条消息或唤醒，消息归主窗口；别的窗口的消息用 `context_for(id).dispatch(..)` 发。
- 窗口：`WindowService::create_window` 与 `WindowCommand::Open` 建虚拟窗口并调 `initialize_window`，`set_visible`、`set_size` 改它并发对应事件，`Close` 关掉它和子窗口；其余命令只进 `take_window_commands()`。文件对话框立即按 `set_file_dialog` 设的答案回 `FileDialogCompleted`，用一次后恢复为取消。
- `cursor(id)` 返回该窗口最后向宿主服务请求的 `CursorIcon`（节点的 CSS/自定义光标、缩放手柄或文字光标）；输入还没到达该窗口时为 `None`，无头验收可直接核对用户会看到的光标。
- `take_report()` 给出合并的重绘目标、是否要求退出，以及消息、wake、输入和窗口事件里要求重绘的次数（帧回调不计；`set_quiet_messages` 可排除逐帧到达的消息）。
- 不画像素。`nana_ui_devtools::headless::HeadlessHost`（feature `headless-host`）在它之上加 painter 与回读：`screenshot(id, clear)` 先出一帧再画，等图片解码完，把学到的图片尺寸交回文档；另有 `accessibility`、`click`、`mouse`、`key`、`type_text`、`click_node`。

`run_task` 的任务在宿主的工作线程上执行。任务 panic 时不交回消息：宿主记一条 `host.task_panicked` 故障，工作线程继续处理队列。等着结果的调用方要在任务里接住失败，交回一条失败消息。

`dispatch` 与 `run_task` 的消息按**发出它的上下文所属的窗口**应用：`update` 收到的上下文就是那个窗口的，`window_id()` 相同。上下文的克隆放进线程、定时器或服务回调，也一样。

- 顺序：所有窗口共用一条队列，按宿主收到的先后应用，不按窗口分组。
- 窗口已关闭：消息照样交给 `update`，`window_id()` 仍是原窗口，但它不再有文档（`ApplicationState` 的 `windows` 里没有它）、`window_tag()` 为 `None`、`window()` 的操作返回 `WindowClosed`。宿主不丢弃它，因为「运行已结束」一类消息改的常是共享状态；也不改由别的窗口代收。只关心本窗口界面的消息，应用查不到窗口时忽略即可。
- 消息之后的 `bind_window` 也只在发出它的窗口下一次 present 后运行；窗口已关闭则不运行。
- 不属于某个窗口的钩子（`wake`、`notification_event`、`launch_requested`、`quit_requested`、`web_surface_event`、`startup_changed`）用 id 最小的打开窗口的上下文，`initialize` 返回的消息属于主窗口。由这些上下文发出的消息也归那个窗口。要让别的窗口处理，用它自己的上下文发；要让所有窗口知道，在一次 `update` 里改共享状态并遍历 `windows`。
- 窗口身份就是 `WindowId`。服务分配的 id 不重复；自选 id 并重开同一 id 的程序，会在新窗口收到旧窗口晚到的消息。

`ApplicationState` 透传下列钩子。`RuntimeApplication<State>` 原样转给 `RuntimeProgram`，所以透明叠加窗口、需要合成器路径的应用不必再手写一层 `RuntimeProgram`：

| `ApplicationState` 方法 | 对应 `RuntimeProgram` 钩子 |
| --- | --- |
| `gpu_backend_policy()`（关联函数） | `gpu_backend_policy` |
| `startup_window_material_mode()`（关联函数） | `startup_window_material_mode` |
| `window_material_mode_for(&self, id)` | `window_material_mode_for` |
| `appearance_backdrop_opacity_for(&self, id)` | `appearance_backdrop_opacity_for` |
| `claim_input(&mut self, id, probe, windows, cx)` | `claim_input`，多给一份全部窗口的 `ApplicationWindow` |
| `input_event(&mut self, id, input, windows, cx)` | `input_event`，多给一份全部窗口的 `ApplicationWindow` |
| `animation_frame(&mut self, id, frame, windows, cx)` | `animation_frame`：宿主已把这一帧的采样写进 `id` 的文档，应用读 `frame.events` 里结束或取消的动画 |
| `next_wakeup(&self)` / `wake(&mut self, now, windows, cx)` | `next_wakeup` / `wake` |
| `close_requested(&mut self, id, windows, cx)` | `window_event` 的 `CloseRequested`。默认回 `WindowCommand::Close(id)`；回答里不带它，窗口就留着（先确认、收到托盘），决定后再从 `update` 关 |
| `handles_quit(&self)` / `quit_requested(&mut self, reason, windows, cx)` / `quit_reply(&self)` | `handles_quit` / `quit_requested` / `quit_reply`：系统要应用退出时先问程序，见[系统请求退出](/reference/window#系统请求退出) |

富文本：`nana_ui::runtime::rich` 是值的词汇（`RichText`、`RichSpanStyle`、`RichTextStroke`、`RichTextShadow`、Style Model 的 `PaintColor`）。`RichTextView` 组件或 `MutationQueue::set_rich_text(id, rich)` 把它挂到文本节点上，按改到的层定价：塑形层重新排版，绘制层只重绘，`effect` 不碰文本。见 [RichTextView](/components/rich-text-view) 与 [文本引擎](/reference/text-engine#富文本-span)。编辑用 [RichTextEditor](/components/rich-text-editor)：工具栏调 `RichTextEditor::edit(&mut cx, entity, RichEditCommand)`（或 `RichTextEditor::bind(&mut cx, entity)`），文档经 `RichTextEditorEvent::Changed` 交回应用。逐字特效和打字机揭示用 `MutationQueue::set_glyph_presentation(node, effects, reveal)`（或 `RichTextView::presentation(...)`），只是呈现，不做文本工作，只在播放期间请求帧。

`AppContext::animation_now()` 是文档的动画时钟：合成器上一次采样动画用的时间。应用自己排的呈现（打字机揭示、逐字特效的起点）读它，和合成器用同一个时钟，不用会漂移的墙钟。

文档的呈现时间可以设定、播放和停住（Issue #300）：`set_presentation_playback(PresentationPlayback::Paused)` 让这一份文档停在当前帧，`seek_presentation(t)` 把布局类采样与合成器时钟一起放到 `t`，`step_presentation(interval)` 按步长推进，`Playing { rate }` 按速率播放。速率为 1 且不停住时与墙钟推进相同；输入与各种延迟仍用墙钟。引导停在某一步、无头截图对准过渡中间帧都用它。细节见 [Runtime 与 Scene 合同](/reference/runtime-scene#文档呈现时钟issue-300)。

视频、图像序列和精灵帧按文档时间取帧（Issue #303）：给 `Video` 或 `GpuTextureView` 设 `media_time(Some(MediaTimeMapping::new(origin, in_point)))`，倒放与变速只改这份映射；宿主在 `prepare_window_frame` 里读 `RuntimeDocument::media_sample_requests()`，按其中的 `media_time` 发布帧，窗口侧用 `FrameBinding::prepare_media` 按半帧容差绑定。`MediaTransportBar::source(Some(node))` 让进度条显示该节点的资源时间，松手后的 `Seek` 由应用写回映射。细节见 [Runtime 与 Scene 合同](/reference/runtime-scene#按呈现时间取样的资源issue-303)。

`RuntimeProgramUpdate.redraw` 支持 `None`、`Window(id)`、`Windows(ids)`、`All`。
合并局部更新会保留实际窗口集合。`RuntimeRedraw::for_windows` 会排序去重。
`RuntimeRedraw::merge` 与 `RuntimeProgramUpdate::merge` 是公开的：`All` 吸收另一方，`None` 不加窗口，窗口列表取并集；更新的窗口命令按先后拼接，任一方要求退出即退出。宿主自己也用它们把一次回调里的各个更新合成一个。
`FrameworkError` 可以转成 `String`，所以 `type Error = String` 的回调里直接对文档操作写 `?`。
`RuntimeRedraw` 现在持有窗口列表。只实现 `Clone`。不再实现 `Copy`。穷尽匹配需处理 `Windows`。

### 实时应用（Issue #177）

`examples/realtime-fixture` 是一个形似游戏、却只用上面这些钩子写成的应用：应用自己的 60 Hz 固定步更新、由显示器驱动的呈现、键盘轴向输入、几十个移动对象，上面盖一层普通的 NanaUI 界面。它没有新增任何框架类型。它用来证明 NanaUI 提供的是通用机制，而不是暗含的游戏运行时。

```bash
cargo run -p realtime-fixture
```

```bash
cargo run -p realtime-fixture -- --evidence --bodies 64 --present-hz 120
```

`--evidence` 按脚本运行（运行 3 s、最小化 3 s、恢复 2 s、改尺寸 2 s、退出），并逐阶段打印计数。

| 关注点 | 应用持有 | NanaUI 提供 |
| --- | --- | --- |
| 固定步更新 | `FixedClock`、`World::fixed_update(dt)`、追帧上限 | `next_wakeup` / `wake(now)` 截止时刻 |
| 呈现 | 何时要帧：运行且可见时 `Continuous(rate)`，暂停或隐藏时 `OnDemand` | 受显示器、遮挡与最小化约束的帧调度 |
| 输入 | 在 `input_event` 里由物理键得出 `MoveX` / `MoveY`；失焦时松开按住的键 | 规范键盘事件，先路由给界面层，没有焦点控件时照样送达 |
| 状态到像素 | 每步之后发布一份扁平副本；`SceneGpuRenderer` 每个被绘制的修订只上传一次，所有对象一次实例化绘制 | 一个 `GpuView` 锚点，参与布局、裁剪与文档顺序；共享的设备与帧编码器 |
| 资源 | 精灵只加载一次 | `HostTexture` 槽位；换设备时按 `DeviceGeneration` 重新实现 |

fixture 遵守、实时程序也应遵守的规则：

- 固定时钟从宿主传给 `wake` 的 `now` 重新起步，而不是 `Instant::now()`。程序没有可信的自有时钟（`HeadlessRuntime` 会模拟时钟），恢复后的时钟也不该欠下睡过去的时间。要重启时，让 `next_wakeup` 返回一个已经过去的时刻，宿主会立刻唤醒程序。
- `wake` 不返回重绘。持续的帧需求会呈现最后发布的状态；每个固定步都要重绘，会把界面 flush 绑到模拟上。
- 收到 `VisibilityChanged { hidden: true }` 或 0 × 0 的 `Resized`（Windows 报告最小化的方式）时，停下时钟并返回 `OnDemand`。否则宿主会按请求的频率为隐藏帧继续调用 `prepare_window_frame`。
- `preparation_version` 返回 `Some(常量)`，`content_version` 返回 `None`：准备结果复用，像素保持实时。`preparation_version` 返回 `None` 会让整棵树的每一帧都无法缓存。

实测：Apple M4，外接 1080p 显示器，debug 构建，64 个对象，`--evidence`，2026-11-20：

| 阶段 | 固定步/s | 唤醒/s | 帧/s | 实例上传/s | 渲染器 prepare | 改动 `UiWorld` 的帧 |
| --- | --- | --- | --- | --- | --- | --- |
| 运行（3 s） | 60.0 | 59.3 | 117.7 | 59.3 | 1 | 1（首帧） |
| 最小化（3 s） | 0 | 0.3 | 0.3 | 0.3 | 0 | 0 |
| 恢复（2 s） | 42.5 | 43.5 | 85.5 | 42.5 | 0 | 0 |
| 改尺寸（2 s） | 60.0 | 60.5 | 119.5 | 60.0 | 1 | 1（重新布局） |

764 个呈现帧里只有 2 帧改动了 `UiWorld`。整个运行只建了 1 条管线、1 张精灵纹理，prepare 两次（每个目标尺寸一次），没有丢弃固定步。用 `--present-hz 30 --bodies 100` 时，呈现 29.6 帧/s，固定步仍是 60.0/s，实例上传跟着被绘制的帧走（29.6/s），而不是跟着发布的修订走。最小化期间唯一的唤醒是脚本自己的截止时刻。恢复阶段不到 60，是因为 macOS 在恢复命令之后约 0.6 s（恢复动画）才报告窗口重新可见，时钟随后重新起步，不追帧。

`examples/realtime-fixture/src/tests.rs` 里的无头门禁在模拟时钟上检查同一套契约：30、60、144、240 Hz 呈现下都是每秒 60 个固定步，且没有样式、布局、文本或渲染节点工作；两秒模拟前后 `UiScene` 与 `UiWorld` generation 不变；无论对象多少，playfield 锚点只有一个；暂停、隐藏和 0 × 0 恢复后不欠步；在宿主设备上绘制时，同一个 `UiScene` 画出移动后的像素，且只有一条管线、一次 prepare、每个被绘制的修订一次上传。Windows、Linux 以及 release 构建下的证据运行没有测。

fixture 对呈现桥的发现（供 #171 与 #185 参考）：

- 现有路径够用。界面层按文档顺序画在 playfield 之上，playfield 像普通节点一样被裁剪，固定步不改动 `UiWorld` 里的任何东西，整个负载是一个节点上的一次批量绘制。不需要新的呈现原语或 Scene 类型。
- 缺口：录制绘制需要 `wgpu-interop`（`ScenePass::wgpu`）和 `runtime-wgsl`。`GpuContext` 已经能创建逻辑 buffer 和资源组，但自定义渲染器没有与后端无关的管线对象或绘制调用。这是这类负载唯一需要 #185 提供的逻辑能力。
- 小缺口：`GpuView` 总是用 `"gpu-view"` 渲染器键，所以应用渲染器会接管该窗口的这个键，必须自己跳过不属于它的槽位。

## 建树

```text
RuntimeDocument::new(DocumentId)
mount_view_root(document, || {
    column().gap(12).children(
        button("…").on_cx(|_, _: &Activate, cx| cx.dispatch_program_all(Msg)),
    )
})
mount { scope.child("key", …) }          // 动态区增删
update_component(entity, |view, _| { … }) // 改单个字段
set_component(entity, Button::new(…))     // 整体换 props，保留交互态
```

挂载视图是初次整页（一次 commit）。之后靠绑定定点更新。`mount` 是 keyed 子树协调。不是第二套渲染器。点击 handler 不要重新挂载一遍。细则见 [L3：用 Rust 建界面](/reference/l3-authoring)。

从应用状态整体重建一个组件时用 `set_component`。不要在 `update_component` 里写
`*view = 新的()`：后者连运行时拥有的交互态一起覆盖。表现为刷新一下菜单就收起、
过滤框光标被重置。`set_component` 走 `ComponentView::reconcile`。由每个组件决定
什么该活下来（`Select` / `Dropdown` / `SearchDropdown` 保留展开与高亮。
`SearchDropdown` 还保留用户已输入的查询与光标）。props 真的变了仍会重置交互态。

刷新时把整张列表按当前值重写一遍是可以的：组件与原值相等、闭包也没排 mutation 和事件时。
`update_component` / `set_component` 直接返回。不投影也不提交。应用不需要自己按行指纹跳过。
组件自身没变、只是它投影时读的 world 状态变了。用 `reproject_component(entity)` 重新投影。
空闭包的 `update_component` 不再有这个作用。

已经持有实体、切换时还要保留其状态的区域。可用
`reconcile_children(parent_id, &[child_id, ...]) -> Result<bool, FrameworkError>`。
它发布父节点的完整子节点顺序。省略的子树停放而不销毁。合法跨父节点移动以及
停放父节点上的装配都支持。同序返回 `false`。缺失节点、重复项、环和跨文档移动
会在同一 Runtime 事务中失败。不会先停放其他孩子。它不创建组件或替代带语义的
slots / overlay 组装接口。`mount` 仍用于按 key 构造并销毁缺席组件的动态区域。

`create_component` / `append_child` / `on` 仍是底层 primitive。

对外身份是 `StableNodeId` / `Entity<V>`。不要依赖内部实体编码。

### 浮动面板

`FloatingPane`（视图函数 `floating_pane(rect, content)`）是可拖动、可缩放并受视口或安全区约束的独立面板。`default_rect` 接受常量或响应式 `IntoProp`，信号更新后，标题栏双击和把手 `Home` 会恢复到新的默认几何。`height_from_content(follow, min, max)` 在 `follow` 为真时让面板高度由标题栏和内容布局决定，并夹在 `min`、`max` 与当前边界留给它的空间之间；布局后的高度写回 `rect`，但不触发 `on_change`。到上限后内容区收缩，填满它的 `ScrollView` 会滚动；内容本身应使用 `flex_grow` 与 `min_height: 0`，不要写成 `height: Fill`。用户用指针或键盘拖动上下边会把该缩放把手的 `follow` 写成 `false`，取消拖动会恢复，恢复到 `default_rect` 会再次写成 `true`。`min_size` / `max_size` 仍只约束手动缩放。

`header_parts(drag_handle, trailing)` 把标题栏拆成收缩到内容的拖动柄与右侧控件；两者之间的空隙默认透传指针，`header_fill_drag(true)` 会让拖动面伸到右侧控件之前，同时仍把 `trailing` 保持为独立可交互区域。磁吸默认关闭，设置 `snap_targets(IntoProp<Vec<FloatingPaneRect>>)`、`snap_threshold`（默认 10 px）、`snap_gap`（默认 12 px）、`envelope_insets` / `envelope_for_rect` 或 `on_snap_guides` 时启用，也可由 `snap_enabled` 显式开关。拖动和缩放会让外包络吸附到安全区边缘、兄弟矩形的齐边与间隔；`on_snap_guides` 在操作中给出活动的 1 px `SnapGuide`，松开或取消时传入空列表，`snap_guides_overlay(guides)` 提供对应的整舞台指针透传引导线层。

`on_drag_out(area, handler)` 允许标题栏拖动把面板拖出 `area`（例如窗口范围，与 `rect` 同一坐标空间；`None` 时照常夹取）。指针第一次离开它就结束这次拖动：面板停在起点，`on_change` 收不到任何值，`handler` 收到一次 `FloatingDragOut { pointer, grab }`。配合 `WindowHandle::take_held_drag` 即可把面板拖成跟手的独立窗口。`PointerDragged` 的 `window_x` / `window_y` 给出指针在窗口里的逻辑坐标。

## 扩展控件

| 目标 | 路径 |
| --- | --- |
| 进入布局、命中、Scene | `UiExtension` + `register_component` |
| GPU 内容 | `GpuTextureView` + 宿主纹理；直写见 `GpuView` |
| 改一个节点长什么样 | `Painter` 挂到 `NodeStyle::painter`（`Card::painter` / `Stack::painter` / `Panel::painter`），见下 |
| 悬停、拖拽、滚轮 | `NodePointerHooks` + `ExtensionRegistrar::register_pointer`（内建控件写在 `TypeBehavior::pointer`），见下 |

不支持动态 dylib。

### 节点指针（`NodePointerHooks`）

一个控件要自己处理整个盒子上的指针时（图表、画布），给它的类型装一组 `NodePointerHooks`：`moved` 在指针经过节点、或节点持有捕获时调用；`left` 在指针离开或节点不再可达时调用；`pressed` 是主键、中键或右键按下（`NodePointer::button`，编号同 DOM：0 主键、1 中键、2 右键），返回 `true` 就拿到捕获直到同一个键抬起，只处理主键的控件对其他键返回 `false`；`released` 是这次捕获的那个键的抬起；`wheel` 返回 `false` 时滚轮照常滚动下面的容器。坐标都是节点自己的布局 px（盒子左上角是 `0, 0`）。`NodePointer` 还带着按住的键（`buttons`，DOM 位）、全部修饰键（`modifiers`）、指针类型、压感与倾角，以及连击数 `click_count`（同一个键在 500 ms、4 px 内连按，双击是 2）；`NodeWheel` 带全部修饰键。`Chart` 用的就是这条路径。

### 节点自绘（`Painter`）

相当于 Qt 的 `paintEvent`：`paint(&self, cx)` 画在子节点下面。
`paint_over_children` 画在子节点上面。在里面调用 `cx.draw_default()` 就画出
该节点原本的内建外观（基类的 `paintEvent`）。不调用则完全替换。子节点照常布局和
绘制。负 `z-index` 的子节点也在 `paint` 之上。

`cx` 录的是命令。不是立即绘制：同一节点在（`paint_key()`、布局尺寸、主题代数、
交互状态、字体集）不变时不会重录。只移动时连三角化都复用。颜色写
`SemanticColorRole` / `SemanticColorMix`。圆角写 `RadiusTier`。阴影写
`ElevationRole`。由 `cx` 按当前主题解析。切换主题自动重录。

- 状态：`cx.state()` 给出悬停、按下、可见焦点、禁用、选中。状态变化会重录。
  不必算进 `paint_key`。悬停只看节点自己是不是命中目标。指针落在子节点上时
  父节点的 `hovered` 为假。与内建交互外观一致。
- 文字：`cx.measure_text(&text, max_width)` 用宿主当前的排版引擎测量（未接引擎时
  按 em 估算），返回 [`PaintTextMetrics`]（包含整体宽高、`baseline`、`ascent` / `descent`、
  Canvas `actualBoundingBox*` 字形墨迹包围盒以及逐行 `lines` 度量）。与 `cx.text` 画出来的一致。
  `PaintText` 支持折行、最多行数、行高、字间距（`letter_spacing`）、斜体、字体族（`family`，CSS `font-family` 语法；测量和绘制读同一个）、
  装饰线（`decoration`：下划线 / 删除线 / 上划线，支持颜色、`Solid`/`Double`/`Dotted`/`Dashed`/`Wavy` 样式与粗细）、
  描边（`stroke`）和多层阴影（`shadows`）。颜色和描边都可以是渐变。
- 文字转路径：`cx.text_path(&text, origin, max_width)`（或 `PaintPath::from_text`）通过宿主 `nana-text`
  的 `OutlineSink`（`skrifa` 轮廓抽取）把排版后的字形转成 `PaintPath`，可直接用于填充、描边、裁剪、命中与布尔运算。
- 路径：`PaintPath` 支持直线、二次 / 三次贝塞尔、`arc` 和 Canvas 语义的
  `arc_to`（任意拐角倒圆。凹角也可以）。NonZero / EvenOdd。参数与 Canvas 一样
  写成标量（`arc` 的最后一个参数是扫过的角度。与 `QPainterPath::arcTo` 相同。
  不是 Canvas 的终止角）。`PaintPath::from_svg` 从 SVG path 数据建路径。支持路径布尔运算
  `union` / `intersect` / `difference` / `xor`（按各自填充规则解析输入，曲线按与 Scene 一致的
  `PATH_FLATTEN_TOLERANCE` 展平为折线路径，结果仍是 `PaintPath`）。`contains` /
  `stroke_contains` 对应 Canvas `isPointInPath` / `isPointInStroke`。另有
  `bounds`、`transformed`。`cx.fill_path` / `cx.stroke_path` 带抗锯齿。
- 上色：填充、描边、圆角矩形、文字和图标都接受纯色、`Gradient` 或 `PaintPattern`
  （`Paint::Pattern`）。`Gradient` 支持 `linear` / `radial`（单圆或
  `radial_two_circle` 两圆焦点）/ `elliptical_radial`（以及任意 `transform` 局部仿射）/
  `conic`、任意多个色标和 `Pad` / `Repeat` / `Reflect`。渐变逐像素求值，
  可通过 `.color_space(GradientColorSpace::PremulSrgb | LinearScRgb | Oklab)` 指定色标插值空间
  （`Oklab` 在 Oklab 感知均匀空间内混合；`LinearScRgb` 与 `PremulSrgb` 在各自预乘空间内线性插值；
  超过 16 个色标时重采样）。`PaintPattern` 以解码图片为平铺纹理图案，支持 `src_rect`、
  `PatternRepeat`（`Repeat` / `RepeatX` / `RepeatY` / `NoRepeat`）、`transform`
  以及 `with_smoothing(bool)` / `with_sampling(..)`。
- 描边：`StrokeStyle` 设宽度、线帽、连接、尖角限制（Canvas `miterLimit`）。
  缺省与 Canvas 一致：平头线帽、尖角连接、限制 10。
  `.dash(pattern, offset)` 是 Canvas `setLineDash` / `lineDashOffset` 语义。
  每段按线帽收尾。一条描边切出超过一万段虚线时按实线画（每段已不到一个像素）。
  屏幕有效宽度 ≤ `1.5 px` 的实线无虚线描边走独立线胶囊 GPU 原语（细线更快、不走完整折线布尔网格）。
- 局部变换：`translate` / `scale` / `rotate` / `concat` / `set_transform`。
  `save` / `restore` 保存恢复变换、不透明度和混合方式。和 Canvas 一样。
  `restore` 也弹出 `save` 之后压入的裁剪（图层仍由 `push_layer` / `pop_layer`
  单独管）。路径、裁剪、
  渐变随变换。描边和虚线先在变换前的坐标里算好再整体变换（与 Canvas 一致）。
  阴影的偏移和模糊不随变换。文字、图标、图片和 `draw_default()` 的内建外观也
  跟随当前变换。
- 不透明度、混合与遮罩：`set_opacity`（Canvas `globalAlpha`。逐条命令生效）、
  `set_blend(mode)`。以及 `push_layer(opacity, blend)` / `pop_layer` 把一组命令
  先画进图层再整体合成。重叠部分不会叠加透明度。混合方式覆盖全部 CSS
  `mix-blend-mode`（`multiply`、`screen`、`overlay`、`darken`、`lighten`、
  `color-dodge`、`color-burn`、`hard-light`、`soft-light`、`difference`、
  `exclusion`、`hue`、`saturation`、`color`、`luminosity`）与全部 11 种 Porter-Duff 合成模式
  （`source-over`、`source-in`、`source-out`、`source-atop`、`destination-over`、
  `destination-in`、`destination-out`、`destination-atop`、`xor`、`copy`、`lighter`）。
  对于会清除源外区域的清场模式（`copy`、`source-in`、`source-out`、`destination-in`、
  `destination-atop`），即使绘制为空或越界也会按目标区清空；顶层自绘在节点首次命中任意自绘混合/清场时自动隔离在节点图层内，不误伤外部页面背景。
  `cx.push_mask(MaskKind::Alpha | MaskKind::Luminance)` / `cx.pop_mask()` 把紧接着录制的任意自绘内容
  用作遮罩层，先将后续绘制隔离成源图层，再按 alpha 或 Rec.709 线性亮度遮罩合成到下方内容上。
- `cx.shadow(path, ..)`：沿路径轮廓的阴影。外阴影或 `inset` 内阴影。（圆角）矩形与直立相似变换矩形的阴影直接走解析 SDF 四边形渲染，不生成轮廓网格。
- `cx.push_clip(path)` / `cx.pop_clip()`：只裁剪之后录的内容。不影响子节点。
  也不会裁掉 `push_clip` 之前画的阴影。任意路径都精确：路径几何在 CPU 上切割并
  保留抗锯齿。文字、图标、图片和 `draw_default()` 的内建外观在裁剪路径是（圆角）
  矩形或不超过 8 个顶点的多边形时直接用 GPU 裁剪。其他形状画进一个按路径遮罩的
  图层。
- `cx.rounded_rect`（四角独立圆角。可带边框和阴影）、`cx.text`、`cx.icon`、
  `cx.image(rect, source, fit, radii)`（`source` 与 CSS `url()` 同源。`fit`
  同 `object-fit`。异步加载）、`cx.draw_image(rect, PaintImage)`（支持 `src_rect` 图集子矩形裁剪、
  `nine_slice(insets, fill)` 九宫格缩放、`with_smoothing(bool)` 与 `with_sampling`）、
  以及 `cx.draw_texture_region` / `cx.draw_texture_regions`（共享纹理图集按同一着色器合批）。
  `cx.fill_path_with_image(path, rect, source, fit)` 用图片填充任意路径。之后的图片怎样采样由
  `cx.set_image_sampling(..)` 或 Canvas 风格的 `cx.set_image_smoothing(bool)`（false 即 `ImageSampling::Nearest`）决定
  （随 `save` / `restore` 保存恢复）。见下文 [图片采样](#图片采样)。
- 跳出父裁剪：`Painter::escapes_parent_clip()` 返回 `true` 时，节点的绘制不被父节点的 `overflow` 裁掉
  （跨在区域边沿上的 Workspace 调整把手就是这样声明的）；更外层的裁剪照常生效。默认 `false`。
- 命中：`Painter::hit_test(local, size)` 返回 `Some(false)` 的点点穿到下面。
  `hit_painted_outline()` 为真时命中区域等于录下的内容（填充、描边含虚线空段、
  圆角矩形、图片、文字框、`draw_default()` 的节点矩形。按变换和裁剪计算）。
  `DestinationOut`、`SourceIn`、`DestinationIn`、`Xor`、`Copy` 与 `push_mask` 遮罩在命中求值时同样按实际可见覆盖率裁切/擦除命中区域；
  阴影不参与命中。与 CSS `box-shadow` 和 Canvas `isPointInPath` 一致。
  `set_opacity(0)` 之后、或不透明度为 0 的图层里画的内容也不参与命中。描边
  按到中线的距离不超过半个线宽判断。即线帽和连接一律按圆形算。命中读的是节点
  最新的录制。状态、焦点或主题变化重录后立即生效。
- 数值：含 NaN / 无穷的路径、线宽和阴影不绘制。变换后超出节点原点一百万像素的
  路径不绘制。线宽、模糊和扩散按一万像素封顶。

除了写在 `NodeStyle::painter` 上。也可以用 `AppContext::set_painter(id, …)`
（`MutationQueue::set_painter`）把 painter 挂在任意节点上：它优先于样式里的
painter。组件重写节点样式也不会把它冲掉。适合给内建组件换外观。

节点的 transform、裁剪、不透明度、层叠顺序和合成器动画照常作用于自绘内容。
挂了 painter 的节点自身构成层叠上下文。节点自己的 `overflow` 裁剪只作用于子
节点。不裁自绘的阴影。

拿不到 Rust trait 的消费方用 `PaintScript`（在 Cargo feature `paint-script` 后面，`components` 包含它；`PaintPath::from_svg` 始终可用）：一份 JSON 命令列表。覆盖 `cx` 的
全部绘制命令（需要读回结果的 `measure_text` 和自定义命中逻辑除外。命中可以给
一条路径）。长度可以写成相对节点尺寸的 `"50%"`、`"100% - 12"`。颜色写语义
角色名、主题混色或 typed paint；调用 Runtime
`PaintScript::from_json` 时请传 typed paint。路径支持 SVG path 字符串、分段数组、布尔组合对象
`{ "op": "union" | "intersect" | "difference" | "xor", "paths": [...] }` 以及文字转路径对象
`{ "textPath": { "text": "...", "origin": [x, y], ... } }`。渐变支持两圆焦点（`"radial": [x0, y0, r0, x1, y1, r1]`）、
椭圆半径（`"radial": { "center": ..., "rx": ..., "ry": ..., "rotation": ... }`）、`transform` 与 `colorSpace`（`"premul-srgb"` / `"linear-scrgb"` / `"oklab"`）；
`paint` 还支持 `{ "pattern": { "src": "...", "srcRect": ..., "repeat": "repeat" | "repeat-x" | "repeat-y" | "no-repeat", "transform": ..., "smoothing": false } }`。
`image` 支持 `srcRect`、`nineSlice`、`fill` 与 `smoothing`；`textureRegions` 批量提交图集子矩形；
`imageSmoothing`、`blend`（含 Porter-Duff 关键词）与 `pushMask` / `popMask`（`"alpha"` / `"luminance"`）均有对应命令。
`text` 命令同样支持 `family`、`letterSpacing`、
`decoration`、`stroke` 与 `shadows`。命令可按交互状态筛选。
写错的字段名直接报错（格式见 `PaintScript::from_json` 的文档）。图标按内建
图标名画。

单元测试里可以用 `PaintRecording::record(&painter, &theme, size, state)` 不借助
`UiWorld` 录一次 painter。检查它录下的命令。

`Panel::kind(CardKind::Flat)` / `Card::kind(CardKind::Flat)` 不画底色和边框。
适合交给 painter 自绘外框。

## Fetch 宿主

网络权限属于宿主。这里说嵌入方要实现和配置的部分。

默认策略 `FetchPolicy::default()` **一个源都不放行**。不配白名单就是全拒。

### FetchHost

| 方法 | 合同 |
| --- | --- |
| `fetch` | 必须实现。收 `FetchRequest`（url / method / headers / 完整正文），还 `FetchResponse` 或 `FetchError` |
| `fetch_cancellable` | 多收一个 `FetchCancellation`。默认实现先 `check()` 再调 `fetch`；后端可中断就应该在连接、跟随重定向和读正文的循环里都观察它 |
| `fetch_streaming` | 把响应写进 `FetchSink`。默认实现回落到 `fetch_cancellable`，整份正文当成一块发出——只实现了 `fetch` 的宿主照常能用，只是不会流 |
| `policy` | 必须实现。上限、超时、重定向次数和 worker 数都从这里读 |

`FetchSink` 两个回调：`head(FetchHead)` 恰好调用一次。且在任何 `chunk(&[u8])` 之前。任一返回 `Err` 就地中止这次传输。消费方已经走了（或者它自己有上限）。就不必再为没人要的字节付钱。`FetchHead` 是除正文外的全部响应信息。`FetchHead::with_body` 把它和读完的正文合回 `FetchResponse`。

响应上限取自**执行这次请求的宿主自己声明的 `policy()`**。`fetch_streaming` 的默认回落实现也照它判：超了报 `ResponseTooLarge`。一块都不进 sink。否则只实现 `fetch` 的宿主会把自己 `FetchPolicy` 里写的上限整个漏掉。

### FetchPolicy

| 字段 | 默认 | 说明 |
| --- | --- | --- |
| 允许的源 | 空集 = 全拒 | 精确 **origin** 比较，不是路径前缀 |
| `timeout` | 30 秒 | 一次请求的总预算，跨重定向共享，不是每跳一份 |
| `max_request_bytes` | 16 MiB | 请求正文，发出前查 |
| `max_response_bytes` | 16 MiB | 响应正文；流式下按**累计**字节算，不因为分块就放行更大的正文 |
| `max_redirects` | 5 | 超过报 `Redirect` |

源用 `allow_origin` / `with_allowed_origin` 登记。格式 `scheme://host[:port]`。按 URL origin 的 ascii 序列化存：带路径、query 或 fragment 的写法报 `InvalidRequest`。非 http/https 报 `Policy`。放行 `https://example.com` 就放行了它下面的所有路径。但**不**包括 `https://api.example.com`。子域名是另一个 origin。要单独登记。`authorize(&Url)` 是执行点。`allowed_origins()` 可回读。

### 内置 NativeFetchHost 做了什么

阻塞式 `ureq` 实现。必须跑在 UI 线程之外。它在每一跳之前执行策略：

- 请求正文超 `max_request_bytes` → `RequestTooLarge`。不发。
- 响应先看 `Content-Length`。超了直接 `ResponseTooLarge`。正文一个字节都不进 sink。读的过程中再按累计字节判一次。超了当场断流。
- 每一跳都重新 `authorize`。重定向目标不在白名单里照样拒。跨源时 `authorization` / `proxy-authorization` 被摘掉。303 以及 POST 的 301 / 302 转成 GET。清空正文与 `content-length` / `content-type`。
- `set-cookie` 不会出现在返回的响应头里。
- 超时是整次请求的总预算：每跳按已用时间扣减。扣光报 `Timeout`。

错误按 `FetchErrorKind` 分类：`Policy`、`InvalidRequest`、`Network`、`Timeout`、`RequestTooLarge`、`ResponseTooLarge`、`Redirect`、`Cancelled`、`Unsupported`。

### 装上去

| 入口 | 用法 |
| --- | --- |
| `shared_fetch_host(host)` | 把自己的 `FetchHost` 实现包成 `SharedFetchHost`（`Arc<dyn FetchHost>`） |
| `RuntimeProgram::resource_fetch_host(id)` / `ApplicationWindow.fetch_host` | 该窗口文档的引擎资源出口（`url()` 图片等）。应用按窗口填写，缺省为 `None`（拒绝远程图） |
| `SceneWgpuPainter::set_resource_fetch_host` | 自己持有 painter 的嵌入式宿主：每次绘制某个文档前，把该文档的 host 交给 painter |

```rust
let policy = FetchPolicy::default().with_allowed_origin("https://api.example.com")?;
let mut window = ApplicationWindow::new();
window.fetch_host = Some(shared_fetch_host(NativeFetchHost::new(policy)));
```

自己实现 `FetchHost` 最少写 `fetch` 和 `policy`。要流式读响应。再实现 `fetch_streaming`。

### 这条路上明确没有的

- **cookie**：响应里的 `set-cookie` 被丢弃。没有 cookie jar。
- **CORS / preflight**：没有浏览器同源模型。也不会发 `OPTIONS` 预检。唯一的门是宿主白名单。
- **cache**：没有 HTTP 缓存层。
- **请求侧流式正文**：正文在发给宿主之前已经是完整字节。响应侧的流式见上面的 `FetchSink`。

引擎的资源出口走这条路。`url()` 图片、`<img src>`、`mask-image`、`border-image` 共用同一个 `FetchHost` 和同一份 `FetchPolicy`：同样的 origin 白名单、同样逐跳复核重定向、同样跨源摘授权头。**没装 host 就一张远程图都不取**。`data:`、`file:` 与 jail 内的相对路径不受影响。这份 host 按文档而非按进程：同一进程里多次 mount、多个窗口共用一个 painter 时。每个文档的图片只经过它自己的 host。缓存结果也按 host 分开。不会拿到另一份策略放行的图。取消在 painter 析构与图片连续 120 帧无人引用时触发。终结的是网络等待。不是已经开始的解码。`@font-face` 没有网络传输。只认 `local()`、`data:` 和 jail 内的本机文件。

## 性能上你不用手写的

挂载视图（`mount_view*`）把整棵子树收成一次 commit。mutation 提交后 Runtime 自己调度脏工作。无变更不刷帧。大列表走 `VirtualList::materialize_retained_in`。GPU 换纹理升 generation。不重建布局。

### 图片采样

`url()` 图片（`<img src>`、`background-image`、`cx.image`）默认按**实际绘制的设备像素**准备：
painter 在每次全新 prepare 里记下每张图画成多大（`ContentFit` / `background-size` 之后的
尺寸 × 节点变换 × 缩放因子。与 HostTexture 的 `painted_extent` 同一口径）。同一张图被多处、
多个窗口使用时取最大的那个。后台线程用 CatmullRom 在线性光、预乘 alpha 下把原图缩到这个尺寸。
只上传这一层。按双线性采样。大图显示成小图不再走样。显存按显示尺寸计。尺寸跟随有滞回：
变大立即重采样。变小要等较小的尺寸稳定 2 秒。`max(6px, 6%)` 以内的变化和任一边小于 16px
的需求（折叠、动画中）不触发。布局与 `fit` 仍按图片的原始尺寸计算。重采样不改变占位。

同一张图同时以差别很大的尺寸出现、或尺寸持续变化（缩放动画、可缩放预览）时。改用 mip 链：

```rust
BackgroundImage::url_with_fit(url, BackgroundImageFit::Cover)
    .with_sampling(ImageSampling::Mipmap);  // CSS 图层 / <img> 内容
cx.set_image_sampling(ImageSampling::Mipmap); // Painter 里之后的 cx.image
```

`ImageSampling::Mipmap` 保留解码尺寸。在后台生成完整 mip 链。三线性采样
（`MipmapFilterMode::Linear`）。`ImageSampling::Nearest`（也可通过 `cx.set_image_smoothing(false)` 选择）
保持自然解码分辨率并以最近邻采样（`FilterMode::Nearest`），不做双线性或 CatmullRom 重采样，适合像素画与精细瓦片图。同一 URL 的不同采样模式是各自独立的缓存项。

本地图片（文件、`data:`、`nana://res/`）第一次出现时仍在帧上同步解码并先按解码尺寸显示。
重采样或 mip 链在后台完成后替换。远程图片在后台线程里取回、解码并直接准备到目标尺寸。
重采样时复用已取回的字节。不再请求网络。自接事件循环的宿主照旧用 `set_image_waker` /
`has_pending_images()` 等待这些后台结果。

没写宽高的 `<img>`（`content_image`）按图片解码出的尺寸布局。只写了一边的，另一边按宽高比换算。
尺寸到达前盒子没有面积，图片照样加载。内建宿主每帧 present 之后把新尺寸交给这个窗口的文档，
下一帧重新布局。自接事件循环的宿主用 `SceneWgpuPainter::take_image_natural_sizes` 和
`commit_image_natural_sizes` 做同一件事（见 [布局 · 替换内容](/reference/layout)）。

HostTexture 的像素归宿主：默认仍只采样第 0 层。宿主按 `painted_extent` 准备尺寸（见
[实时画面](/reference/gpu#按实际绘制像素准备内容)）。宿主自己上传了 mip 链时。在 `GpuTextureView` /
`Thumbnail` / `Avatar` 上用 `.sampling(ImageSampling::Mipmap)`（`CustomRenderNode::with_sampling`）切到三线性采样。

消息有两个入口。按类型选：`dispatch_program` **按 Rust 类型只保留最后一条**。适合「后一条取代前一条」的状态消息（resize、主题变了、请求重绘）。`dispatch_program_all` 按派发顺序全部送达。业务消息通常是一个 `enum`。那就是**同一个类型**。用 `dispatch_program` 会让同一帧内的两次点击塌成一次、悄悄丢掉第一次。这种情况用 `dispatch_program_all`。两者都在下一帧进入 `update`。

控件需要先于默认编辑处理按键时。用 `AppContext::on_key` 或 `on_view_key` 注册一个策略。后者读取当前保留的控件值。返回 `true` 表示消费。重复注册替换旧策略。删除视图会移除策略。输入路由在浮层处理后、终端与默认编辑前调用 `dispatch_focused_key`。只投递按键（提交的文本不经过策略）。只投递给当前文档中已挂载且未禁用的焦点节点。模态浮层打开时，浮层里的焦点控件照常收到按键、文本和输入法组字，被它盖住的控件收不到。IME 组合期间跳过业务策略。策略消费的按键不再插入它所输入的文本。

应用改写编辑器文本（`update_component`、`set_component`、`mount` 或直接提交 `SetTextInput`）时。只要字节变了。该编辑器的 undo/redo 随这次提交清空（直接写 `UiWorld` 的。在下一次使用时清空）：载入另一份文档后 Ctrl+Z 不会退回上一份。写回编辑器自己报告的值、或重建出相同文本。不算改写。日志保留。从应用侧（`update_component` 等）做的发送后清空、格式化写回同样会清掉用户的撤销历史。要让它成为用户可撤销的一步（格式快捷键、补全）。改用 `edit_text_area(entity, range, text)` / `edit_text_input(…)`：把 `range` 替换成 `text`。走用户自己编辑的同一条路径。记成独立的一步。不并入前后的连续输入。编辑器只读、禁用或正在输入法组字时与用户输入一样被拒绝。`TextInput` 的长度上限照样生效。范围碰到的 atom 整体替换。包括用户自己的光标在内的每个光标都随编辑平移、不会被移到编辑处。唯一的例外是正好停在插入点上的光标会移到插入文本之后。与打字一致（在光标处补全）。它不是在 snippet 占位里打字。联动占位不跟随。进行中的 snippet 会话像任何值变化一样被重映射或结束。超出 `TextInput` 长度上限时整体拒绝、不截断。替换成相同文本不算编辑、不发变更事件。范围越界或不在字素边界上返回错误。编辑器自己的 `TextChanged` 处理器（`on` 注册）在事件投递中改写编辑器（转大写、过滤字符）。算这个编辑器接收输入的一部分：这一步记下处理器改写后的文本。照常可撤销。不改变任何文本的一步不保留。发送后清空时。已发送的草稿能否撤销回来由应用决定：不希望撤回时。在发送时调用 `clear_text_history(node)`。只有 `TextInput` 与 `TextArea` 记撤销日志：数字框、搜索下拉、命令面板、右键菜单的输入框还带着文本以外的状态（已提交的数值、筛选结果）。只还原文本会让两者对不上。所以它们不记日志。`can_undo_text` 对它们恒为假。

保留编辑器绑定到另一个任务、文件或草稿身份时。即使文本相同也应调用 `clear_text_history(node)`。清除原对象的 undo/redo。它不改变文本、选区或正在进行的 IME。业务对象身份和是否允许重绑定仍由应用判断。

自接指针的组件可用 `UiWorld::pointer_layout_position` 将窗口坐标转换到布局坐标。反向用 `layout_pointer_position`。两者使用当前命中投影。包括祖先滚动和透视变换。无投影、已 park 或不可逆变换返回 `None`。输入之前应由既有帧流程刷新布局与命中投影。

## Rust 虚拟列表和树

需要真实滚动占位与屏外编辑保留时。将 List 放在 ScrollView 内。使用
`VirtualList::materialize_retained_in`（表格用 `VirtualTable::materialize_retained_in`，树用
`VirtualTree::materialize_retained_in` 和只含展开行的 `VirtualTreeLayout`）。旧的非定位兼容入口
`materialize_virtual_{list,table,tree}[_in]` 已删除。列表示例（`list` 已挂载，`items` 跨帧保存）：

```rust
VirtualList::materialize_retained_in(
    &mut cx, list, &mut items, &layout,
    VirtualViewport::vertical(offset, height, overscan),
    &[], // 额外业务编辑会话；焦点与 Runtime IME 自动保留
    |index| model.key_at(index),
    |key| model.index_of_key(key),
    |index, _key| TextInput::new(model.value_at(index)),
)?;
```

滚动驱动的窗口用 `VirtualList::sync_retained_in(&mut cx, scroll, list, items, layout, overscan, fingerprint, …)`
（树/表是 `VirtualTree::sync_retained_in` / `VirtualTable::sync_retained_in`）。它从
ScrollView 读当前 `ScrollOffset` 和视口。用 `window_for`（含 overscan）判断 range。
range、数据 fingerprint 与活动焦点/IME 状态都没变就不提交 Runtime mutation。仍走平移。
fingerprint 由应用按 key 序列、数据版本和 retained keys 计算。同长度同 extent 的 key 重排必须改变它。
range 跨过一行才挂新行、卸旧行。焦点或 IME 失效时会立即释放自动保留项。
在 `prepare` / 帧钩子里调用。不要绑在 `ScrollChanged` 上（会漏惯性、布局钳位、flush 后偏移）。
数据 key 序列、版本或 `retained_keys` 变化时更新 fingerprint 后继续调用 sync。行高或布局变化
先更新 `layout` 再物化。封面、事件、翻页继续放在 `on_mount` / 行差集里。框架不拉图。

每行要绑事件时用 `VirtualList::materialize_retained_with`（或 `VirtualList::sync_retained_with`）。
它多收一个 `on_mount` 回调：**只**为本次新建的行调用一次（滚回已挂载的行不会重复调用）。
在提交之后执行。可以直接 `cx.on(entity, ...)`。滚走释放的行连同 handler 一起释放。

行高由内容决定（换行、`line_clamp`、展开）时不要在应用里估算字宽：用
`VirtualListItems::measured()` 建 items。改调 `VirtualList::sync_measured_with(&mut cx, scroll, list, items,
&mut layout, …)`。行容器不再被钉成 `layout` 里的高度。而是按内容排版。每次同步先从上一次布局读回
已挂载行的真实高度写进 `layout`（`measure_anchored`）。视口顶上那一行保持不动。它上面的行量出来
更高时。滚动偏移跟着加上差值。而不是把内容往下推。`layout` 里的值只是还没量过的行的估算。
新挂上的行要等下一次布局后才量得到：`items.pending_measure()` 为真时再要一帧。
列表不必是整个滚动内容：两个 sync 都按上一次布局里列表相对 ScrollView 的位置扣掉它上方的内容（页头、内边距）。视口只有压到列表的那一截才算窗口。
「展开」这类入口只在文字真的被截断时出现：布局后 `cx.text_truncated(text)` 给出 `line_clamp`
（或高度）是否丢掉了行。不要按字数阈值猜。

项身份与内容按 key 保持。框架在组件外放置一个非命中容器以维护逻辑位置。
并管理 List 的完整内容高度。数据重排必须提供最新逆索引。删除、折叠或 key
不匹配会释放对应项。离屏导航先查询目标偏移并物化。布局发布后调用 `scroll_into_view(scroll, target, margin)`
（已在视口内的目标不动容器。只按最小距离滚动。虚拟化行仍需先物化才有布局盒）。
再将焦点移到目标项内的具体控件。业务持久化草稿和选择仍按 key 保存。
旧物化入口仅协调身份。不要与定位入口混用于同一个非空 `items`。

## Rust 冻结表格

`VirtualTable::materialize_retained_in(&mut cx, table, items, layout, viewport, frozen, retained_cells,
row_key_at, row_index_of, column_key_at, column_index_of, build_row, build_cell)` 使用同一
`VirtualTableLayout` 和 key 数据模型。`frozen` 按 `[列数, 行数]` 排列。`retained_cells`
是额外保留的 `(行 key, 列 key)`。焦点及 Runtime IME 所在单元格自动保留。
框架管理表格内容尺寸、行列绝对位置、冻结变换和冻结区域顺序。未指定单元格背景时使用
Surface。应用维护最新两轴逆索引。数据变化调用 `VirtualTable::materialize_retained_in`。
滚动用 `VirtualTable::sync_retained_in(&mut cx, ..., overscan, fingerprint, frozen, ...)`。正文与冻结 range、
fingerprint 和活动焦点/IME 状态都不变时不挂/卸单元格。冻结前缀
仍按当前偏移更新变换。不要再覆盖受管理的变换。
离屏导航先 `reveal_cell_with_frozen`。物化、发布布局、滚动。再聚焦目标内的控件。
列卸载会释放单元格的全部嵌套视图和订阅。持久选择和草稿仍由应用按业务 key 保存。

## 非目标

- 完整浏览器、Tauri、把整窗 WebView 当产品 UI
- 第二套 Device / Queue、CPU 回读伪装零拷贝
- 不要让控件拿窗口句柄。不要在 UI 画完后把原生 WebView 盖在 Surface 上
- 以 crate 根控件表定义新的框架合同

应用内打开网页使用 `runtime::BrowserView` 的宿主原生内容例外。当前只有
macOS `WKWebView`。Windows/Linux 明确不可用。`nana-ui` 没有独立的
`browser` feature。

需要把网页当画面素材（直播挂件、叠加层）时用无头 `WebSurface`：
`RuntimeProgram::web_surface_requests` 声明页面，帧交给应用自己的 sink。它不在
UI 树里，也不是 WebView 产品壳。合同见 [GPU 参考](/reference/gpu#无头网页画面websurface)。


### 多文档布局缓存

`RetainedLayoutCache` 按 `DocumentId` 隔离布局框、测量结果、隔离容器位置和已解析
padding。同一 `UiWorld` 交替布局多个文档时。一个文档的全量布局不会清空其他文档。
独立调用 `RuntimeLayoutEngine` 的宿主在文档关闭后调用
`RetainedLayoutCache::remove_document(document)` 释放该文档缓存。对空文档布局也会释放缓存。
`AppContext` 在删除、停放或 detach 最后一个文档根节点时自动释放布局缓存。
停放仍保留控件状态。重新插入后重新建立布局缓存。


保留测量结果按节点失效：内容或样式影响布局时。该节点及真实依赖祖先的全部历史
约束失效。避免切回旧视口时恢复过期尺寸。每节点跨帧最多保留两组约束。超过容量只会
重新测量。单次布局内的测量缓存不受此限制。低层宿主删除节点后可调用
`RetainedLayoutCache::remove_node(document, id)` 立即释放条目。AppContext 的删除
事务自动完成这一步。其他节点缓存不受影响。


### 局部布局后的滚动指标

局部布局仅为实际重排节点及其祖先 ScrollView 发布滚动指标。重复目标合并。并保持
文档顺序。其他文档、已停放节点及无关子树不参与目标选择。全量布局仍执行完整发布。
`restore_scroll_anchor` 会将容器加入下一次布局工作。确保没有样式变化时也能在测量后
恢复锚点。受影响滚动容器的内容范围由 UiWorld 的惰性布局边界索引计算。首次查询构建子树索引。
普通几何写回只更新变更节点及祖先的最大边界。结构变化重建对应父级的子节点聚合。
索引不包含绘制阴影、滤镜或滚动偏移。删除节点同步释放条目。范围只算到最近的裁剪盒：里层滚动容器
只贡献自己的盒子，`overflow: hidden` 的盒子在它裁剪的轴上只贡献自己的盒子（见
`UiWorld::overflow_contained_axes`）。盒子开始或停止裁剪时，上层容器随之重新测量。

### Workspace 借用已有控件作为区域

`WorkspaceRegionSlot::new` 表示 Workspace 管理的结构区域。使用 Generic 语义且自身不接收指针。
如果直接将已有控件作为区域表面。使用 `WorkspaceRegionSlot::borrowed`：Workspace 仅投影区域布局和表面样式。
控件继续持有当前输入及无障碍语义。重新装配不会恢复旧的 label、disabled 或 focusable 快照。
`DesktopShell` 对直接借入的 ScrollView 自动选择此合同。普通结构区域保留原行为。
创建 Workspace 后须调用 `Workspace::assemble(&mut cx, workspace)` 建立区域轨道。再进行布局和命中索引构建。

### 无障碍节点的坐标

`AccessibilityNode::bounds` 相对父节点的空间：`(x, y)` 是节点自己的空间在父节点空间里的原点（根节点、或父节点没有 bounds 时在视口里），`(width, height)` 是节点在自己空间里的盒子，从原点起。
`AccessibilityNode::transform` 是节点空间到父节点空间的缩放、旋转、斜切或翻转（`PaintTransform`，CSS `matrix(a, b, c, d, e, f)`），在平移 `(x, y)` 之前作用：节点到父节点是 `translate(x, y) · transform`（`AccessibilityNode::to_parent`）。
设它的节点有两种，这时 `bounds` 的尺寸是它自己的布局盒，子节点的 bounds 是它里面未乘系数的本地偏移：
自己的 `transform` 样式不只是平移的盒子——正缩放发出 `diag(a, d)`（平移并进 `bounds` 的偏移），旋转、斜切、翻转发出自己的 2×3；
以及从视口来的盒子（页面根、`fixed`、`sticky`、逃逸的绝对定位）在 2D 链上被转过或缩放过，或者站在这样的空间里：平移部分照旧来自视口，线性部分交给子孙。
只有平移和滚动的链上一律是 `None`，纯平移（系数 1）的 `transform` 样式也是 `None`。3D 上下文里的节点不发透视，`bounds` 是投影后四角的外接框。
虚拟子节点（菜单行、树行、列表框选项）同样相对各自的父节点，在转过的控件里是控件空间里正立的盒子。`clip` 仍在视口坐标里：它是裁剪链留下的屏幕区域。
AccessKit 宿主把 `to_parent()` 设成节点的 `transform`（物理像素下平移部分乘缩放比）、尺寸设成本地 `bounds`，所以一行变高时，下面只是跟着父节点平移的节点不进增量，也不进原生更新；转过或缩放过的祖先下面也一样，祖先改转角或改缩放系数时也只有它自己和它下面从视口来的盒子进增量。
手里拿着相对树、要节点在视口里的位置（命中、自动化、测试），用 `AccessibilityPlacements::new(&nodes)`：`transform(id)` 是节点空间到视口的累积变换，`corners(id)` 是盒子四角，`viewport_bounds(id)` 是外接框，`contains(id, x, y)` 按变换判断点在不在盒子里。
直接从世界取屏幕坐标（自动化、测试、调试导出）用 `UiWorld::project_accessibility_in_viewport` 或 `project_accessibility_nodes_in_viewport`，它们给视口外接框，`transform` 都是 `None`；
原生树只能由 `project_accessibility` 和 `project_accessibility_delta` 建立。移动端 `MobileRuntime::accessibility_nodes` 给相对树（TalkBack 经 AccessKit），`accessibility_nodes_in_viewport` 给视口外接框（iOS 的扁平 VoiceOver 快照用它）。

### 隐藏层级中的无障碍语义

`UiWorld::project_accessibility` 与增量投影会保留连接可见控件所需的结构祖先。
`visibility:hidden` 容器输出中性的 Generic 节点。其自身标签、值、描述、原角色及
交互状态均不对外提供。显式 `visibility:visible` 的孩子继续拥有完整的父子链和语义。
隐藏叶节点及不生成布局盒的子树不进入投影。变回可见后恢复当前业务状态中的语义。

启用 `accesskit-tree` 的嵌入式宿主可使用 `AccessTreeProjector` 消费完整节点或
`AccessibilityDelta`。隐藏结构容器对应没有点击/聚焦操作的 GenericContainer。
孩子的操作与焦点保留。Workspace/Dock 的持久化格式不受这项投影变化影响。

原生 hosted 适配器额外持有一个稳定的 Window 无障碍根。挂载、替换或清空文档。
以及焦点进入普通控件时。都不会替换窗口提供者的根身份。Runtime 节点仍保留自己的
角色与稳定 ID。无控件聚焦时。原生焦点回退到窗口根。不借用隐藏的结构容器。
这层窗口包装不改变 `AccessTreeProjector` 的嵌入式投影合同。

原生适配器共享当前保留投影。平台激活或再次激活时按需构造已发布状态的完整快照。更新和激活
共用同一份已提交状态。进入原生事件回调前释放投影锁。`AccessTreeProjector::new`
也只建立保留状态。嵌入式宿主需要首次完整树时显式调用 `full_update()`。
纯标签、值、焦点和边界更新复用根及文本运行索引。焦点按稳定 ID 增量维护。
结构或文本输入角色变化仍进行必要的重新检查。
静态 `Text` 的可访问内容映射到 AccessKit `Label.value`。让原生 UIA 的 Name 属性
包含文本。普通控件仍分别使用 label 和 value。编辑控件的名称与输入值不会混合。

hosted 宿主在布局收敛后暂存无障碍变化。在成功呈现后、应用的 `presented` / 窗口
绑定回调之前发布。未呈现期间的一批变化保留增量。累积多批变化时。仅标记恢复后
需要当前文档的完整快照。避免中间删除或重挂载使批次拼接失真。空闲重试不会覆盖
已有变化。各窗口独立保留待发布状态。关闭窗口不会转而修改主窗口的队列。

编码失败后。自驱 surface 的 `HostedGpuContext` 消费者（`wgpu-interop`）先丢弃这一帧的
`FrameContext` 和引用 Surface 帧的 view。再调用 `discard_frame`（主窗口）或
`discard_surface_frame`（辅助窗口）。下次获取时仅重建受影响的 Surface。继续使用已有的
`GpuContext`。不提交失败帧。也不通知生产者提交成功。painter 画过的目标随帧的丢弃自动
回滚。标准 Runtime 宿主自动处理这条路径。

新建主窗口和辅助窗口的无障碍适配器先只提供稳定的 Window 根。不预先读取文档。
首次成功呈现后才发布内容。应用在挂载前已经调用 `flush`。也不会使未呈现控件提前
进入原生树。冷启动没有基础树。首批局部增量需要补一次当前文档快照。有效的显式
完整快照可直接使用。首次发布后的局部更新继续沿用增量合同。

`RuntimeProgramContext<Message>` 可直接克隆并移入后台任务。仅要求 `Message: Send`。
不要求消息实现 `Clone`。克隆共享宿主 GPU 资源、消息入口与任务队列。后台任务通过
`dispatch` 唤醒宿主并提交消息。业务状态仍由应用更新回调处理。

## 窗口服务

`RuntimeProgramContext::windows()` 提供线程安全的 `WindowService`。`window()` 提供当前窗口的 `WindowHandle`。窗口描述统一为 `WindowDescriptor`。只放一幅画面的窗口用 `content_aspect_ratio` 锁定客户区宽高比，框架负责拖边、最小尺寸与换比例，见 [内容宽高比](/reference/window#内容宽高比)。`ApplicationState::build` 在每扇窗口发布前执行。构建失败不显示窗口。窗口事件可在 `ApplicationState::window_event` 中观察。详见 [窗口](/reference/window#多窗口) 的完成语义、embedded 接口和迁移说明。

### 按种类认领窗口（`WindowRegistry`）

直接实现 `RuntimeProgram`、自己持有多扇窗口文档的程序，用 `WindowRegistry<K>` 记住每个 `WindowId` 是哪一种窗口。`K` 是应用自己的 `Copy` 类型，通常是枚举（主窗口、工具卡、引导卡……）：

- `WindowRegistry::new(primary)`：主窗口由宿主创建，一开始就绑定。
- 建窗前 `request(key)` 得到一个 tag，放进 `WindowDescriptor::tag`；tag 由注册表生成，应用不写也不解析 tag 字符串。同一 key 的新请求替换还没被认领的旧请求，`withdraw(key)` 撤回。
- `initialize_window` 里 `claim(id, context)` 把宿主分配的 id 绑到 key；不是本注册表请求的窗口返回 `None`，此时返回错误让宿主回滚。
- 其余钩子 `key(id)` 取种类再 `match`；`window(key)` 反查，几扇同种窗口并存（旧的还在关、新的已打开）时取最新的。
- `window_event` 里 `route_event(id, &event)` 取种类，`Closed` 同时解绑；`discard_window` 里 `release(id)`。窗口在关闭前一直绑定，应用放手之后它最后的事件仍能分到认得它的代码。
- 没有窗口服务的宿主（离屏、测试）用 `bind(id, key)` 直接绑定。

窗口关闭时。`RuntimeApplication` 按 LIFO 顺序拆除：先从 `windows` 中移除窗口条目，再调用 `ApplicationState::window_closed` 清理应用状态（此时文档与其挂载的响应式作用域仍存活），随后丢弃窗口文档（同时回收其响应式作用域），最后发送 `window_event(Closed)`。关闭通知的观察者因此看到已完成清理的状态。创建失败回滚仍调用清理钩子。但不发送成功或关闭事件。

`TextArea::auto_grow(min_rows, max_rows)` 提供按软折行伸缩的多行输入；`character_counter(limit)` 显示已提交字符数，`submit_on_enter(true)` 选择 Enter 提交 / Shift+Enter 换行。默认行为保持原样。L3 的 `.trailing_action(view)` 在框内右下角保留 小号控件大小的真实操作槽，`.model(signal)` 与 `.on_submit(...)` 可以一起使用；命令式装配见 `AppContext::assemble_text_area`。`auto_grow` 最小行数为 1 时，计数和操作先与短文本共用紧凑单行；实际显示文本（含 IME）超过该行可用宽度或显式换行后，才展开为完整宽度编辑区及底部操作栏。行数只计文本行。输入法确认不会发出 `TextSubmitted`。
