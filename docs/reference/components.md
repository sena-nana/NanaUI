# 控件

你用现成控件往树上挂。不要每个按钮自己画。Rust 入口是 `nana_ui::runtime`。

```mermaid
flowchart LR
  Author["Rust / view! / .vue"] --> Registry["ComponentRegistry"]
  Registry --> World["UiWorld 保留节点"]
  Input["规范输入事件"] --> Router["AppContext::route_input"]
  Router --> World
  World --> Work["布局 / 命中 / 焦点 / 无障碍"]
  Work --> Scene["UiScene"]
  Router --> Event["类型化控件事件"]
  Event --> App["应用回调"]
```

```rust
let (_, save) = cx.mount_view_root(document_id, || {
    let save = entity_ref::<Button>();
    let view = button("保存").entity_ref(save).on(|_: &Activate| {
        // 应用自己的保存逻辑
    });
    with_refs(view, save)
})?;
```

视觉与尺寸见 [视觉](/reference/look)。

## 目录

**操作与输入。** `Button`、`IconButton`、`TextInput`、`TextArea`、`NumberInput`、`ScrubField`、`Checkbox`、`Switch`、`RangeField`、`RangeSpanField`、`CurveField`、`Select`、`Dropdown`、`SearchDropdown`、`SegmentedControl`、`Tabs`、`CapsuleBar`、`XYPad`、`ColorField`、`PathField`、`DatePicker`。`CapsuleBar` 支持单条 `accent_color` / `selected_background` / `selected_foreground`（选中药丸底色与对比前景色）与 `tooltip`，并可用 `shrink_ellipsize(true)` 在窄容器下省略号缩窄文字标签。`RangeField` 默认在轨道旁画当前值和单位。`.show_value(false)` 只留轨道。读屏仍能读到数值。`.show_label(false)` 不画标签。轨道占满。标签仍是读屏名称。`.rail(粗细)` 只画一条横贯控件的细轨，圆点只在焦点可见时出现，控件高度就是命中区。`.track_gradient(色标)` 把轨道画成渐变条（色相、不透明度这类颜色刻度），没有填充，圆点换成对比色圆环，读屏语义不变。`.value_thumb(true)` 把读数写进宽胶囊滑块（在胶囊上拖动不跳值，单击或 Enter 键入），`.show_bounds(true)` 在轨道两端写最小值和带单位的最大值，`.default_value(Some(值))` 在行末放恢复默认按钮（`.reset_side(RangeResetSide::Start)` 放到行首）；拖动中按住 Alt（Option）每像素的变化乘 0.1，见 [RangeField](/components/range-field)「读数滑块」。`XYPad` 的 `.surface(XYPadSurface::Picture)` 让垫子自己的背景色和背景图层当画面，不画十字轴，值用同样的对比色圆环标出；`ColorField` 的 HSV 方块和色相条就是这两样。`RangeSpanField`（`<RangeSpan>`）是两个滑块圈出的区间，可竖向（最小值在下）；两个滑块各是一个焦点停留点和读屏 `Slider`。`indicator` 是轨道上不吸附、不收输入的实时值，只改它是一次绘制更新。轨道两端从节点边缘内缩 `range_span_track_inset(size)`，旁边的自绘按它对齐。`CurveField`（`<Curve>`）是单位方格里的折线：各点横向位置固定、均匀排开，只能上下拖；每个点是一个焦点停留点和竖向读屏 `Slider`（值读作百分比），左右方向键在点之间走，上下改高度；`ends` 给出两端的固定高度。方格四边内缩 `curve_plot_inset(size)`。

**布局与文本基元。** `Text`、`Stack`（`row` / `column` / `bar` / `spacer` / `layers` / `overlay_layer` / `free` 等预设）、`Divider`、`IconGlyph`、`ScrollView`、`Collapse`（以真实测量高度完成进出场过渡后再设置 `layout.hidden`）、`MillerPane`（带 `BreakpointHysteresis` 防抖宽窄断点的双栏/单栏压入容器）。`Stack::spacer()` 是零宽 flex-grow。它把其后兄弟推到行尾。`Stack::layers()` 是叠层：子项共用同一块区域、各自对齐，等同 ZStack / Box。`Stack::free()` 是自由容器：子项按 `MutationQueue::set_explicit_rect` 写的显式矩形落位，彼此不进入兄弟约束，见 [布局](/reference/layout)。`Stack::overlay_layer()` 是铺满已定位父级的叠层。它脱流。不命中。会裁剪。给舞台 HUD / 弹幕当容器。节点池仍由你的应用挂。`Divider` 默认交叉轴 `Fill` + `align_self: Stretch`。放进 `align_items: Start` 的列里仍能看见。

**表格与树。** `Table` / `TableRow` / `TableCell`、`TreeView`、`ReorderList`。列可 `sortable(true)`。表头激活走 `VirtualTableLayout::toggle_sort`（升序 → 降序 → 取消）。`move_column` 重排列。**排序本身仍由应用做。** 只有你知道数据怎么比。表头右边缘可以拖动改列宽（`TableColumnResized`，`Escape` 可取消），表体的按下和选择键发 `TableSelectionRequested`，树上的发 `TreeSelectionRequested`，开启选择的 `List` 与 `each_virtual` 发 `ListSelectionRequested`（视图里可用 `.aria_selected(...)` 与 CSS `:selected` 同步状态与样式）；选中哪些行由应用的 `SelectionState<K>` 保存，它是纯数据、按业务键，`each_virtual`、`List`、网格、表格和 `TreeView` 共用一份合同（见 [Table](/components/table#selectionstate)）。

**展示。** `Card`、`List` / `ListItem`、`FormField`、`EmptyState`、`Progress`、`Skeleton`、`Spinner`、`StatusBadge`、`StatusDot`、`Chip`、`Avatar`、`PathText`、`Tooltip`、`ValidationMessage`、`QrCode`、`DiagramView`、`ImageViewer`、`NativeMarkdown`、`CalendarHeatmap`、`Chart`、`GraphCanvas`、`GraphMinimap`。`DragOverlayView`（`view::drag_overlay` / `drag_overlay_view`）配合 `DropZoneRegistry::{register_node, sync_node_bounds}`（节点区域是节点显示出来的那一块，滚出去的区域留着，但暂时不接指针）与 `Transition` 驱动拖拽浮层定位与命中同步；浮动窗口堆栈可使用 `FloatingPaneStack` / `FloatingPaneGeometryMemory` / `resize_anchored_to_nearest_edge` / `resize_keeping_edge` 管理 z 序、钉住淘汰、最小化列表与贴边缩放记忆（临时加宽记住保留的那条边，收回时沿它回到原处；整窗的同一规则见窗口参考的 `WindowGeometry::resized_sideways`）。

**浮层。** `Dialog`、`ConfirmDialog`、`Drawer`、`Popover`、`ActionMenu`、`ContextMenu`、`CommandPalette`。应用内菜单栏 `AppMenuBar` 自己弹出菜单面板，不经 `OverlayHost`，见 [AppMenuBar](/components/app-menu-bar)。浮层由框架放在窗口里。靠近边缘时收进视口。不要用 `position: fixed` 自己搭一层。`Popover` / `ActionMenu` 的触发器支持文本（`trigger`）与图标（`trigger_icon`）两种。图标触发器渲染为 28×28 方形按钮。图标在按钮内几何居中。可访问名由 `trigger_icon` 的 label 提供。裸符号（如 `+`）不要用文本触发器。要「图标 + 文字 + 计数」这类触发器（收藏 1800），用视图的 `.trigger(view)` 具名 slot（`Popover::trigger_content(id)`）。那段内容是触发器自己的子节点。它在触发器的外壳里横排。面板关着时照样显示。不算面板的条目。`trigger` 文本仍是可访问名。**触发器仍是 popover 自己。** 按下、焦点、Enter / 空格、面板的锚点都是它的。所以这段内容只做显示。里面不要放可按的控件。面板因按它的触发器、Escape、点外面或应用写 `open = false` 关上时，焦点若还在面板里的条目上，回到触发器。取舍：没有做成「任意元素 `anchor: NodeRef` 打开 popover」。那样面板要跟随另一个节点的盒子。布局里要多一条跨节点依赖（锚点挪了而 popover 没重新布局时面板会留在旧处）。还要额外接线打开、焦点归还和点外判定。slot 让锚点、命中、键盘和关闭沿用 popover 现有的一条路径。代价是触发器的外壳（默认 Subtle 底、控件高度）由 popover 给。`Popover::bare_trigger(true)`（`ActionMenu` 同样转发）去掉静止底色和描边，悬停、按下和打开时仍铺一层洗色。不传则保持浅底加描边。弹出表面是 viewport-fixed。**不进入父级 isolation group。** 卡内菜单会画到后面的兄弟卡之上。重叠处命中同一排序。应用不必给整张卡抬 `z_index`。所在面板的 overflow 裁剪也裁不到它。卡面和面板内容同一层。盖在触发器和页面后面的内容（包括 `z_index` 更高的后出现兄弟）之上。卡面空白处的按下留在面板里。不落到底下。也不开合面板。`Popover` / `ActionMenu` / `HoverCard` 的弹出层挂在触发器**显示的位置**上（经过祖先滚动与变换之后的盒子）。按 `placement` 的一侧放不下而对侧放得下时，翻到对侧。再沿两轴收进视口。两侧都放不下时取空间较大的一侧并由布局截顶到可用视口高度，内部自动包裹可纵向滚动的容器（滚轮不穿透底层，方向键/Home/End 滚入视野）。打开后滚动页面，弹出层留在原处，直到下一次布局。`DesktopShell` 有两层 `OverlayHost`。`overlay` 放对话框。`status` 放 toast。确认框打开时 toast 仍可显示。`Dialog` / `Drawer` 的标题行可以放一段视图代替标题文字：`.title_content(view)`（`ModalSlots::title_content`），比如名字后面跟一枚状态徽章；它站在标题文字的位置、在行里竖直居中，标题文字不再画，`title` 仍是无障碍名（见 [Dialog](/components/dialog#标题内容)）。`Dialog` / `ConfirmDialog` 的卡片外形可以由应用自己画：`.surface_painter(painter)` 在遮罩之上、卡片文字与插槽之下按卡面坐标录一次，`PaintContext::modal_sections` 给出标题行、标题块、正文、底栏的位置；位置、分段和动效仍归主题配方（见 [Dialog](/components/dialog#自己画卡面)）。模态面板（对话框、抽屉）打开时，它的表面拿下落在上面的每一次按下。底下侧栏、分栏、Dock 的拖动手柄靠「几像素容差」抢按下的规则，只对没被模态盖住的手柄生效。光标也不会在面板上变成拖动样式。

`Chip`、`ColorField`、`SizeField`、`PathField`、`FileTab` 这类**叶子复合件**在你写 props 的那一刻自己重建子节点。不需要再记一次手动装配。`DesktopShell` / `Workspace` / `Dock` / `SplitPane` / `PaneSection` 不走这条。它们协调的是应用自己的槽位，而且不便宜。挂到每次写入会破坏「无变更不弄脏」的脏帧合同。这几个仍在装配好槽位后显式调用各自类型上的 `assemble`（例如 `Workspace::assemble`、`Dock::assemble`、`SplitPane::assemble`）。

`ConfirmDialog` 的确认 / 取消按钮由 `AppContext::assemble_confirm_dialog(dialog)` 建好，并接上 `ConfirmIntent`。不需要自己造两个按钮再拼槽位。按钮文案用 `confirm_label` / `cancel_label` 覆盖。`danger(true)` 让确认按钮走危险色，标题用危险口气（`Dialog::danger` 同一个口气）。需要次要动作、关闭钮、自定义正文或动作行左端的内容（`.footer`，如「不再询问」开关）时，用视图上的同名槽或 `set_confirm_slots` 自己装配。这时 `assemble_confirm_dialog` 不会覆盖你已有的槽位。

`ContextMenu` 同样挂在 `OverlayHost` 下，并用 `activate_overlay` 打开。框架按 Menu 语义负责 Escape 与点击外部收起。应用不再自建点外判定。框架驱动的收起会同步组件自身的 `open`，并发出 `ContextMenuEvent::Dismiss`。与选中项收起走同一条回执。应用不需要事后对账两份状态。

**用组件拼的菜单。** `ContextMenu` 的行是数据（`ContextMenuItem`）。要在菜单里放自己的内容时用 `AnchoredActionMenu`：它是锚在一个点上的菜单面，子节点就是菜单，竖排，宽度用视图上可绑定的 `.width(..)`（有最小宽度），可以是任何组件——`ActionMenuItem` 命令、`Divider`、应用自己的一段表头、滚动区、输入框；超出可用视口时同样限高并以框架持有的内部纵向滚动容器承接，滚轮与方向键/Home/End 自适应隔离并滚入视野。它同样挂在 `OverlayHost` 下，用 `activate_overlay` 打开，按 Menu 语义：拿下指针，点外面或 Escape 收起，Tab 留在里面；方向键、Home、End 按顺序走遍它里面每一个可聚焦的东西（不只是 Tab 停靠点），两端回绕，焦点在它里面的输入框时方向键归输入框。选了里面的 `ActionMenuItem` 菜单即收起；`ActionMenuItem::keep_open(true)` 的行不收（进入下一层、切换一个菜单要继续显示的状态）；别的控件（`ListItem`、`Switch`）不收。框架收起它时把 `open` 写成 `false` 并发 `AnchoredMenuDismissed`；应用自己写 `open = false` 不发。`AppContext::dismiss_anchored_menu` 按同一条路收起。`.fit_content(true)` 让宽度随最宽的一行，`.menu_size` 里的宽度这时不起作用。`.dismiss_on(MenuDismissOn { scroll, resize, blur })` 选上哪样，哪样发生时菜单就像点了外面一样收起：菜单以外的滚动区滚了或者滚轮在菜单外面转了、窗口的逻辑尺寸变了、窗口失去键盘焦点；默认都不选，三样全要用 `MenuDismissOn::ALL`。在旁边展开的下一层用 `ActionMenu::submenu`（见 [ActionMenu](/components/action-menu#子菜单)）；要在原位一层换一层，把内容做成跟随状态的视图，进入的那一行用 `keep_open`。

`Toast::place_in(viewport, PopoverAlignment::Center, max_width, PanelInsets { .. })` 用与 `Panel::viewport` 相同的预留合同，把提示钉进空闲区域。`align` 决定它在剩余宽度里的分布。`max_width` 封顶。高度仍由内容决定，并贴住预留的底边。`viewport` 是定位宿主自身的盒子。未放置的 toast 仍然填满所在行。放置过的 toast 保留自己的宽度。空闲区域由应用给出。只有应用知道它开了哪些面板。

`Toast::timeout(Duration)` 让提示挂载满这么久后发一次 `ToastDismissed`，与按下关闭按钮的事件相同。计时器每个提示只启动一次，只在到期时唤醒宿主一次，不逐帧推进。不传则一直等用户关闭。框架不会自己移除提示，收到事件后由应用从列表里删掉。

`Toast::assemble(&mut cx, toast)` 把提示永久换成由子节点组成的复合形式：标题与描述按配方的行数折行，多出进度条（`Toast::progress`，确定或不确定）、一个动作按钮（`Toast::action`，发 `ToastAction`）、可按的关闭按钮（`dismissible` 时，发 `ToastDismissed`）和替换色调字形的 `Toast::icon`。这几样只在装配后出现，裸 `Toast` 仍是原来那个绘制好的叶子。复合提示宽度随内容，显示进度时至少为配方的 `progress.min_width`；指针悬停或焦点在内时计时器暂停，离开后按剩余时间继续。见 [Toast](/components/toast)。

通知角用 [ToastStack](/components/toast-stack)。`ToastStack::push(&mut cx, stack, toast)` 装配并放进最新的一条，先量高度、再按 `max_visible` 和高度决定显示哪些，其余排队；`ToastStack::remove` 让在屏上的那条在原位播完退场再拿掉，其余收拢；`ToastStack::clear` 全部拿掉（也可通过 `ToastStack::bind(&mut cx, stack)` 链式调用）。`ToastStack::place_in` 与 `Toast::place_in` 同一个预留合同，多一个 `max_height`。栈本身不命中，空隙落到下面的舞台。应用把栈放在模态层之上（模态卡片的 `z_index` 是 1000）时，模态打开期间栈里的提示照常可按，不算点在模态外面，焦点和 Tab 留在模态里。

多窗口应用的通知用 `nana_ui::notices`。`NoticeCenter<K, A>` 只有一份，持有全部通知：带业务键 `K` 的按键原位替换，无键消息在 `repeat_window` 内同文不重复。总数超过 `max` 时，先让位普通消息，运行中的任务和它的结果不丢。每条记住来源窗口（`NoticeSource`），创建时落在聚焦窗口，否则依次是主窗、`set_visible` 给的优先窗口、最近活动的窗口。来源隐藏或关闭就迁走，优先回主窗；没有可见窗口时暂存，不计时。迁移会重建 Toast，旧窗口的回调失效，已播报过的内容不再读一遍。每个窗口挂一个 `NoticeHost`（内部是一个 `ToastStack`），每帧调用 `sync(cx, host, window, width, height, placement)` 投影，投影有变化才返回 true。动作和关闭经 `drain()` 带着来源返回。`set_shown_elsewhere(keys)` 暂停这些键的投影，留给别处原位显示。

`Spinner` 自己转。挂载后由 Motion IR 无限 timeline 驱动旋转相位。宿主不逐帧喂 phase。停用改为卸载或停放该节点。

`Panel` 是非模态任务面板。挂到独立 `OverlayHost` 的直接子节点。通过同一份 `activate_overlay` / `dismiss_overlay` 管理显示和退出动画。面板使用 Card 表面和具名 Region 无障碍语义。只有卡面命中。外部舞台和普通 Tab 顺序保持可用。不能用 Menu 或 Dialog 冒充非模态面板。可见标题、返回/关闭按钮和内容由应用装配为普通子节点。长内容使用 `ScrollView`。关闭按钮调用 `dismiss_overlay`。不直接删除节点。

`Panel::viewport(viewport, PanelEdge::Right, width, PanelInsets { .. })` 将宽高限制在应用预留标题栏、底栏等空间之后的视口内。也可用 `Panel::bounds` 获取同一布局合同的矩形。`viewport` 使用相对于宿主的逻辑坐标。宿主必须覆盖传入视口。`Panel::style` 可接入现有样式。没有第二套主题或绘制器。每个同时存在的面板使用独立 host。层级通过现有 `z_index` 控制。确认框应位于任务面板上方。

`Panel::floating(label, edge)` 给面板换成抬起的悬浮表面：`BorderSoft` 细边、`Lg` 圆角、`Overlay` 层级阴影，并裁切零外内边距的内容。`.resizable(min_width, max_width)` 在内侧边装一条 6 px、`EwResize` 光标的拖动柄；拖动按所在左/右边缘更新宽度并在拖动期间发出 `PanelResized { width }`。`edge(..)`、`kind(..)` 和 `painter(..)` 仍可继续覆盖对应字段。

激活默认聚焦首个有效子控件。恢复固定面板时用 `focus_on_open(false)` 保留当前焦点。关闭时只有焦点仍在面板内才恢复有效入口。隐藏、卸载或失效入口不会被聚焦，焦点改去它附近（见下面的焦点归还）。`focus_first_in(document, root)` 使用 Runtime 的 Tab 候选规则聚焦子树。需要先返回业务详情的应用用 `close_on_escape(false)` 接管 Escape，再在路由根关闭面板。业务导航、固定偏好和窄窗时收起哪个面板由应用拥有。

同一 host 只激活一个直接子面板。其余子树保留内容和编辑状态。但不绘制。不命中。不参与 Tab。无需 park。固定/取消固定同一内容时，使用 `transfer_panel(panel, source_host, destination_host)` 原子移交到同文档中的另一 host。保留节点、焦点和动画。不先 dismiss 再 reparent。目标旧面板成为 inactive。两个 host 分别收到 `OverlayChanged`。不发送 `OverlayClosing`。关闭退场中的面板不可转移。

inactive overlay 与关闭菜单属于结构性隐藏。`ComputedStyle::box_visible` 沿整棵子树继承。子节点不能用 CSS `visibility: visible` 重新参与绘制。普通 CSS `visibility: hidden` 仍允许子节点显式覆盖。关闭保留的 Panel 不重置 `ScrollView` 滚动偏移。重新打开相同节点且内容与视口不变时，恢复原位置。内容或视口变化时仍遵循正常范围约束。`nana-ui-scene` 的 `RuntimeDocument` 行为回归通过实际增量场景图元检查关闭、重开和切换。并在完整布局刷新前后验证关闭重开的滚动偏移。不仅断言 world 显隐字段。

用户的关闭手势（Escape、点外面、关闭位）先在 `Dialog`、`ConfirmDialog`、`Drawer` 自己身上发 `DialogCloseRequested { trigger }`，再按 `close_policy` 决定框架关不关。策略不允许的手势只发请求，浮层留着。`DialogClosePolicy::requests_only()` 让框架一种都不关，开合全由应用决定。应用不必轮询无障碍树去发现「对话框被框架关了」。

浮层的键盘约定（真实按键路径上有测试守着：`enter_activates_the_focused_default_action_and_escape_closes_the_dialog`、`enter_opens_and_escape_closes_a_popover_from_the_keyboard`）：

- **Escape** 关掉最上层的浮层：对话框、确认框、抽屉按 `close_policy`（默认允许，先发 `DialogCloseRequested { trigger: Escape }`）；`Popover` / `ActionMenu` 按 `close_on_escape`（默认开），关上后焦点若在面板里回到触发器。面板里还有打开的下拉框或补全时，Escape 先关那一层。
- **Enter** 激活焦点所在的动作，没有另一个「默认按钮」的概念：模态打开时焦点落在 `initial_focus` 上（默认 `FirstAction`，确认框里是「取消」，误按 Enter 不会执行破坏性操作）。要 Enter 直接确认，写 `.initial_focus(ModalInitialFocus::Target(确认按钮))`。`Popover` 的触发器上 Enter / 空格开合面板。

`Dialog`、`ConfirmDialog`、`Drawer` 也可以声明开合：`.open(..)` / `.model(信号)`，挂在 `OverlayHost` 下时就是 `activate_overlay` / `dismiss_overlay`，宿主自己做的开合发 `DialogToggled` 并写回 `open`（见 [Dialog](/components/dialog#声明式开合)）。

**焦点归还。** 浮层关上、焦点还在里面时，回到打开它的控件。这个控件不在了、停用了或者藏起来了，就从它原来所在的容器一层层往外找：第一个里面还有能聚焦的控件的容器，取其中选中的那一项，没有选中的就取第一个，绝不取被另一层模态挡住的。往外最远找到哪里，由应用在容器上声明：侧栏、主区这样的片写 `.focus_return_region()`（或 `AppContext::set_focus_return_region(node, true)`），从里面打开的浮层就不会把焦点还到它外面。它里面暂时没有能聚焦的（列表在重读，侧栏收起了），焦点先空着，等有了再放进去，打开它的控件回来了就还给它；等的时候焦点被放到别处就作罢。没有声明时一直找到窗口的第一个控件。从菜单项里打开的对话框回到打开菜单的控件，两层不必在同一个宿主里，先关哪层都一样。焦点回去以后控件才没的（确认删除之后列表重读，那一行没了），下一次布局前按同样的办法重新找；用户把焦点挪走或清掉以后不再管。打开前没有焦点，关上以后也没有。指针右键的行不一定拿焦点，想让焦点回到它，打开以后调 `AppContext::set_overlay_return_focus(host, Some(row))`，它替换掉原来记下的。只想在打开前没有焦点时才用的，调 `set_default_overlay_return_focus(host, node)`；`node` 可以是一个列表，焦点落在里面选中的或第一个控件上。

`dismiss_overlay` 先关闭交互并恢复焦点。再保留菜单/对话框绘制到退出动画结束。宿主通过 `OverlayClosing { root }` 同步业务打开状态。通过 `OverlayChanged { active: None }` 处理最终释放。排队的关闭通知应在下一次投影前消费，并核对浮层身份，避免覆盖快速重开。退出期间保留父子关系和 `DesktopShell.overlays` 中的节点。直接 `remove_view` 会立即释放，并跳过退出动画。

**壳层。** `AppShell` / `DesktopShell`、`AppTitleBar`、`Toolbar`、`StatusBar`、`MediaTransportBar`、`Workspace`、`SidebarFrame` / `SidebarSection` / `SidebarRow`、设置行和设置页、`Dock`、`SplitPane`、`PaneChrome`。壳是通用桌面结构。每个区域里放什么由应用决定。见 [工作区](/reference/workspace)。主区域圆不圆角（外观设置里的「工作区圆角」）写在 `DesktopShell::workspace_corners` 上。壳装配时交给它建的 `Workspace`。不要去改框架建的 `Workspace` 节点。下一次装配会用壳上的值盖掉。

`SettingsRow::stack_below(480.0)` 可选开启按**该行实际布局宽度**的响应式排列。小于阈值时标签与控件上下排列。等于或大于时同行。默认未开启。`stacked(true)` 始终上下排列。无效阈值视为未开启。控件节点不重建。容器调整宽度由 Runtime 布局回流处理。应用不需要每帧扫描行。

设置行的标签给它放的控件起无障碍名字。`SettingsRow` 装配时（视图里的 `settings_row(..).control(..)`、`mount_settings_leaf_row`、`AppearanceSection` 的各行）用 `MutationQueue::set_labelled_by(控件, 标签节点)` 把两者关联起来。控件自己有非空的名字时用它自己的（`switch("静音")`）。没有时（`switch("")`、分段控件、滑块、下拉选择）用行标签。行标签改了，控件的无障碍节点跟着重新投影。这层关联归组合控件所有。存在 `UiWorld` 里。不是控件 `AccessibilityState` 的一部分。所以控件重新投影自己的状态不会冲掉它。任一端被销毁时关联一起去掉。`Select` 的无障碍名字因此不再取它显示的选项。没人给它起名时仍按显示的文字命名。显示的选项是它的值（`value`）。

`SettingsRow::label_mark` 与 `SettingsRow::label_accessory` 都是标签后面同一行的应用节点：`label_mark` 紧跟在标签文字后面、排在问号按钮之前（类别徽标），`label_accessory` 排在问号之后（状态胶囊、恢复默认）。装配只在有徽标、问号或附件时给标签套一条行；标签先收窄省略，徽标与附件保持宽度；行的无障碍名字仍是标签。`SettingsRow::flash(&mut cx, row)` 让一行闪一下，用于应用把用户带到这一行之后：行下面一块不参与排版、不接指针的 `AccentSoft` 淡底，左右外扩一个列表项内边距，在表现层上按 `MotionRole::Attention` 保持后淡出，结束时连节点一起拿掉；减少动态效果时全色停留同样时长。见 [SettingsRow](/components/settings-row)。

设置行之外，视图里的任何元素都能声明同一层关联：`.labelled_by(标题)`（模板 `labelled_by={caption}`，`.vue` 里 `labelled-by="caption"`）。`标题` 是那段文字的 `NodeRef`、节点 id 或选出它的闭包。写在控件之前、之后或另一段视图里都行。标题重建（在 `when` 里）后关联跟到新节点上。字段标题写在旁边的下拉框、滑块、空标签开关都这样起名，不用挂载后再扫描文档。没有可见标题时，`Select` 写自己的 `label`（`aria-label`，不画出来），`RangeField` 写 `label` 加 `show_label(false)`。

控件自己也能带一个显式的无障碍名称和描述，与 `Button::accessible_name` 同一套写法：`.accessible_name(名称)`（`aria-label`）与 `.accessible_description(描述)`（`aria-description`，读在名称之后，不画出来）。空字符串等于没写。

| 控件 | 名称 | 描述 |
| --- | --- | --- |
| `Switch` | `accessible_name` 压过可见 `label`，空标签的开关靠它起名 | `accessible_description` |
| `RangeField`（滑块） | `accessible_name` 压过 `label`，不改可见文字 | `accessible_description` |
| `Select` | `accessible_name` 写的就是 `label`（本来就不画） | `accessible_description` |
| `Dropdown` | `accessible_name` 代替显示值作名称，显示值仍作 value | `accessible_description` |
| `TextInput` / `TextArea` | `accessible_name` 写的就是 `label`（本来就不画）；占位符从不充当名称 | `accessible_description` |
| `RichTextEditor` | `accessible_name`；没写时由 `.labelled_by(..)` 或别的关联起名 | `accessible_description` |

模板与 `.vue` 里同名属性可用：`Switch`、`Slider` 的 `accessible_name` / `accessible_description`，`TextInput`、`TextArea`、`Select` 的 `accessible_description`（名称仍是 `label`）。

`mount_settings_leaf_row` 保留标签、提示和控件槽。初始没有提示也可以随后通过 `update_component(row, |row, _| row.hint = Some(...))` 显示提示。设置 `None` 隐藏。`AppearanceSection::assemble` 刷新已有行时保留应用设置的 `stack_below` 与 `stacked`。

`AppearanceSection::raised(true)` 与 `AboutSection::raised(true)` 让各自卡片改用抬起的 `SettingsGroup` 表面样式（`Lg` 圆角、`RaisedSurfacePainter`、`SurfacePadding::Panel`）；默认 `false` 保持普通设置卡面。

部分族需要 Cargo feature（`calendar`、`charts`、`graph-canvas`、`reorder-list`、`rich-text` 等）。见 [应用 API](/reference/application-api)。这些 feature 会由 `nana-ui` 转发到 `nana-ui-widgets`、`nana-ui-shell` 和 `nana-ui-renderer`。它们控制对应实现、几何投影和公开导出。`components` 启用全部可选控件族。精简宿主按需选择。

`DatePicker` 是月历网格。由现有控件组合而成（表头图标按钮 + 日期按钮）。`DatePicker::assemble` 建好并复用这 6×7 个按钮。翻月只换标签，不重建。选中发 `DateChanged`。翻月发 `DateCursorMoved`。`range` 之外与非本月的日期不可选。**月份标题由应用给**（`month_label`）。月名是 locale 相关的。框架不带 locale 数据。日期类型是 `nana_ui_core::CivilDate`。只有年月日。不是日期时间库。

`Toolbar` / `StatusBar` 是两条横条容器。内容由应用放。相对裸 `Stack::bar` 多的是壳层表面和**无障碍角色**。读屏把工具栏播报成一组控件。状态栏播报成 live status 区域。普通布局盒表达不了这个。`chrome(false)` 用于已经自带表面的父容器。

两条横条放不下时会先收紧再溢出（Dynamic Layout，见 [布局](/reference/layout) 的「Dynamic Layout」）：横条自己的 gap 先收到四分之一，再收 `Button`、`Chip` 声明的左右 padding（各收到三分之一），都收完还放不下才溢出或交给 shrink。这是横条样式里 `adaptation: Some(AdaptationProfile::strip())` 带来的；`Button` / `Chip` 默认带 `AdaptationProfile::control()`，只是声明，放在不求解的容器里（普通 `Stack`、行、列、Dock、SplitPane）不读也不花代价。任何容器写 `solve_overflow: true` 都能这样求解；要让某个按钮不被收紧，把它的 `adaptation` 设成 `AdaptationProfile::RIGID`。`StatusBadge` 不声明：状态点画在左侧 padding 里，收紧会让文字压上状态点。

拖放：`set_drop_target(entity, DropAccepts::files())` 登记节点接受什么。`drop_target_at(document, x, y, kind)` 回答窗口里某点上最前面接受该载荷的节点：按节点显示出来的位置找，滚动和变换都算进去，被滚动区或别的裁剪切掉的部分不算；不要求节点可点击，但画在它上面、自己收指针又不在它里面的东西（对话框、钉住的表头）会挡住它。**框架只回答落在哪里。** 落下之后做什么仍是应用的。和 `SecondaryPress` 一样。Tab / Dock / `ReorderList` 的拖动移动的是框架自己的结构。仍走各自的合同。

悬停显隐：给节点挂 `PointerHoverChanged` 处理函数，指针进入它的子树时收到 `hovered: true`，离开时收到 `false`。在子树内的两个后代之间移动不会重复发。只有挂了处理函数的节点收到，由内向外。`Stack` 默认不参与命中，指针停在行的空白处时命中不到它，要用 `.hittable()` 让整行接住悬停。框架只报告进出，显示哪些工具是应用的事。

指针位置：给节点挂 `PointerMoved` 处理函数，指针在它的子树上移动时收到 `x`、`y`，是这个节点自己的布局坐标（边框盒左上角为 `0, 0`）。收到它的节点正是 `PointerHoverChanged` 算作悬停的那些：只有挂了处理函数的节点收到，由内向外；指针停在子树里的控件上（`Popover` 的触发器、画出来的 `Stack`）也照样收到。例外是浮在页面上面的东西（打开的菜单和弹出层、`OverlayHost` 里的对话框）：在它上面的移动只送给它自己里面的处理函数，它挂着的节点仍算悬停，但收不到移动；下面的拖动和双指同样如此。离开只由 `PointerHoverChanged` 报告，这里不再发。某个节点抓着指针时（拖动中），它和它外面的监听者继续收到移动，坐标可能落在节点外。没有节点挂过它时，路由不做任何额外的事。

拖动：给节点挂 `PointerDragged` 处理函数，主键在它的子树里按下并拖动时，最内层挂了处理函数的节点收到这次拖动。按下后移动不超过 4 px（手指用触摸滚动的阈值）就松开，仍是普通的按下：聚焦、激活、打开 `Popover`，都和以前一样，不发任何拖动事件。超过阈值就成了拖动：先发 `Started`（按下点，位移为 0），再每个采样发一次 `Moved`（越过阈值的那一次也算），松开发 `Ended`，指针被取消或节点丢了抓取发 `Cancelled`。从 `Started` 起节点抓住指针（节点自己不接指针时，比如没有 `.hittable()` 的布局 `Stack`，由按下落到的控件抓住），按下时的控件不再显示按下态，松开也不激活（`Popover` 不打开，按钮不点击）；焦点留在按下时去的地方。`x`、`y` 是节点自己的布局坐标，`dx`、`dy` 是从按下点算起的位移，按窗口的逻辑像素量，节点跟着值移动也不影响它。按下已经被别的控件拿走（滑块、文本光标与选择、滚动条）时不成为拖动。键盘和滚轮不受影响。滚动区里的手指先由滚动区判断：在这个方向上能滚就滚动，拖动不开始。和 `PointerHoverChanged` 一样，`Stack` 要 `.hittable()` 才接得住按下。框架只报告拖到哪里，拖动意味着什么是应用的事。

按下：给节点挂 `PointerPressed` 处理函数，主键或手指在它的子树里按下的那一刻，最内层挂了处理函数的节点收到一次，带节点自己布局坐标的 `x`、`y`，指针种类、修饰键，以及 `click_count`：同一处连着按的第几下，双击的第二下是 2。两下都会发，双击另有含义时，第一下做过的事由应用撤回或推迟。节点里面会激活的控件（按钮、菜单触发器）留着自己的按下，被控件拿去做手势的（滑块、文本光标与选择、滚动条）也不发；关掉浮层的那一下、只把窗口带到前面的那一下不送给任何节点。浮在页面上面的东西（打开的菜单和弹出层、`OverlayHost` 里的对话框）不算在它挂着的那个节点里：在它上面的按下只送给它自己里面的处理函数。它发在还不知道会不会变成拖动、滚动或点击的时候，要等松开才算的用 `Activate`。

滚轮：给节点挂 `WheelTurned` 处理函数，滚轮在它的子树上转动（或触控板双指滑动）时，在任何滚动之前由内向外逐个询问。事件带节点自己布局坐标的 `x`、`y`，原样的 `delta_x`、`delta_y` 和它们的单位 `unit`（`Lines` 是滚轮的格，`Pixels` 是触控板或精密滚轮），以及修饰键；系统设置的每格行数只用于滚动，没有乘进来。用掉这次转动就调用 `event.take()`，外层不再收到，也不滚动；没人用就照常滚动，所以只在按住 Ctrl 时缩放的视图只取那几次。自己用滚轮的控件（图表、画布）排在前面，它用掉的不再询问。和按下一样，在菜单、弹出层和对话框上面转动时只问到这一层为止，外面的页面不收到。

双指：给节点挂 `PointerPinched` 处理函数，两根手指都落在它的子树里时，最内层挂了处理函数的节点收到这次手势；触控板捏合（macOS 与 Wayland）发生在指针下的节点上，走同一个事件。第二根手指落下发 `Started`，每个采样发一次 `Moved`，任一手指抬起发 `Ended`，被取消时发 `Cancelled`。`x`、`y` 是两指中点在节点自己的布局坐标；`dx`、`dy` 是中点从 `Started` 起的位移（窗口逻辑像素；触控板恒为 0，它的平移仍是滚轮事件），`scale` 是相对 `Started` 的倍数。从 `Started` 起第一根手指的按下作废，松开不激活；手势结束后还留在屏幕上的手指不再点击、拖动或滚动。已经在滚动的手指，以及被别的控件（滑块、滚动条）拿走的手指保持原样，第二根手指不形成手势。图表在绘图区内用它缩放和平移（见 [图表](/components/chart)）。

键盘焦点用 `FocusWithinChanged` 报告，规则和悬停相同：焦点进入节点子树时收到 `focused: true`，离开时收到 `false`，在子树内移动不重复发。监听者正在 `update_component` 里时，事件等这次更新结束再送到。`VisibilitySpec::Hidden` 的节点不进 Tab 顺序，所以悬停才露出的工具要用 `opacity: 0` 收起，让 Tab 仍能落到它们上面，再在 `FocusWithinChanged` 里和悬停一起显出来。

`view::RevealState` 把悬停与焦点位于子树内这两件事合成一个响应式状态：`RevealState::new().listen(container)` 在容器上监听 `PointerHoverChanged` 与 `FocusWithinChanged`，`reveal_within(state, target, always_visible)` 或 `state.bind_opacity(target, always_visible)` 只把目标的不透明度在 `0` / `1` 之间切换，保留布局盒与 Tab 顺序。`always_visible` 为真时目标始终显示，适合由应用另外控制的固定工具。

选区位置：`UiWorld::text_selection_bounds(id)` 回答 `NativeMarkdown` / `SelectableRichText` 的选区在窗口里的外接矩形，已计入上层滚动和变换，没有选区时为 `None`。用来把浮动工具条锚在选区上：在改变选区的更新返回之后再问，滚动后重新问。配合 `resolve_popover_origin` 决定放在选区上方还是下方。

`NumberInput::steppers(false)` 隐藏上下步进按钮及其点击区和预留宽度；从未聚焦点击文本框（非步进按钮）或按 Tab 进入时默认全选当前文本，已聚焦再点击按位置落光标，回车确认发出 `NumberSubmitted`（`on_submit`），Esc 取消并发 `NumberCancelled`；数字校验、提交和键盘方向键保持原有规则，默认仍显示按钮。

`SizeField` 是共用一个外框的「宽 × 高 ▾」：两个不带步进按钮的 `NumberInput` 均分宽度，右端方形 `ActionMenu` 图标打开预设；提交单边或预设统一发 `SizeFieldChanged { value: [f64; 2] }`（`SizeChanged` 已用于布局事件），任一侧按回车同时发 `SizeFieldSubmitted { value: [f64; 2] }`（`on_submit`）。`range`／`step` 沿用数字字段规则，`SizePreset` 提供名称、宽高值和禁用状态，以宽高值作为条目身份。`value`、`presets` 和各部分可访问名称支持视图绑定；外部回写相同数值保留编辑草稿、选择和撤销，条目刷新保留菜单身份与焦点。禁用整个字段时关闭菜单并停用内部操作。

`ColorField` 是色块 + hex。`ColorField::assemble` 挂 HSV 选择器；`.inline(true)` 把选择器直接摆在原地（方块、色相行、带外框的色块与 hex），不建弹出层。提交发 `ColorChanged`。hex 按回车确认或恢复并发 `ColorSubmitted`（`on_submit`），失焦也会恢复无效 hex 草稿。拖动发 `ColorInput`。`PathField` 是路径 + 浏览按钮。浏览只发 `BrowseRequested`。由应用打开系统对话框。

### FindReplaceBar

`FindReplaceBar` 是可复用的查找 / 替换工具条（`nana.find-replace-bar`，别名 `text-search-bar`）。它只维护查找与替换草稿、展开状态和只读门控；文档搜索及修改由应用处理。调用 `FindReplaceBar::assemble` 后会保留两个 `TextInput`、上一处 / 下一处 / 替换 / 全部替换按钮和反馈文本。`read_only(true)` 仍允许导航，但会禁用替换输入与动作。用户输入和动作通过 `FindReplaceEvent::{QueryChanged, ReplacementChanged, Previous, Next, Replace, ReplaceAll, Expanded}` 发出。

### DynamicForm

`DynamicForm`（`nana.dynamic-form`，别名 `property-surface`）按稳定字段键保留动态的 `Switch`、`Dropdown`、`TextInput`、`TextArea`、`ScrubField`、`ColorField` 和动作控件。`DynamicFormField::Section` 使用 `SettingsCard` 分组，文本字段支持 `multiline`、`secure`、`binding_identity` 和 `commit_on_submit`。数值和颜色事件带 `DynamicFormPhase`（`Preview` / `Commit`）；用户正在改的值归控件，提交后以描述为准。值、校验、产品标签和持久化仍由应用维护；`DynamicFormEvent` 只把键和值送回宿主。

### InteractionRequestCard

`InteractionRequestCard` 是中性的请求/审批表面，提供 `prompt`、`body`、`actions` 槽，并按 `InteractionRequestField::key` 保留 `FormField` 包装。字段控件和动作由应用创建并监听，卡片不携带 Pending、MCP 或导航语义。

`GraphCanvas` 默认只画网格、节点框和边（Scene Quad / Stroke）。节点内部内容由应用往子节点里放。`"graph-canvas"` 自定义 GPU renderer 不会自动挂上。要直写 pass，须宿主自己登记并 `set_custom_render`。右键仍然只发 `SecondaryPress`（窗口坐标）。`GraphCanvas::hit_at` 把它换成画布局部点与命中结果（`GraphCanvasHit`）。菜单开不开、开什么由应用决定。`NativeMarkdown` 自己绘制公式（RaTeX）与 mermaid 图（原生图表引擎），并给出带源码的 presenter 槽，宿主可按身份接管呈现。

`GraphMinimap` 是图画布的概览小地图。按 `GraphModel::bounds` 等比缩放画节点矩形和视口指示框。点击/拖拽发 `GraphMinimapEvent::ViewportRequested`。由应用写回 `GraphCanvas::set_viewport`。它自己是普通组件。`canvas_size` 传图画布的可见尺寸。位置尺寸由应用布局给定（通常是画布角落的 `PositionSpec::Absolute`）。

### Chip

`Chip` 是紧凑可选 token（pill）。身份是 `nana.chip`。叶子复合件：写 `dismissible` 时 `update_component` 自己跑 `Chip::assemble`。不必再记一次。`selected` 走 Selected 底。否则 Subtle。

| 操作 | Runtime |
| --- | --- |
| 点本体 / Enter / 空格 | `Activate` |
| 点关闭钮 | `ChipDismissed` |
| `disabled` | 不发事件、不可焦点 |

关闭是请求。移除由应用做。关闭命中不得再给 Chip 发 `Activate`。默认关闭无障碍名是「移除」（`close_label`）。AccessKit：本体一个可激活 Button（`selected` 映射 selected 状态）。关闭钮另一个独立可焦点的 Button。不是 list item。

相对 `Button`：Button 是动作。没有 token 的 `selected` / `dismissible`。相对 `StatusBadge`：Badge 只展示。不激活。不关闭。

### SearchInput（view::search_input）

`search_input(query)` 是搜索框：前面一个搜索图标，中间的输入框，有内容时出现清除按钮，Escape 先清空、再交还按键。外壳画底色、圆角和唯一的一条边框，里面的输入框没有自己的底色和边框，所以不会出现两层边框。

| 方法 | 说明 |
| --- | --- |
| `.radius(RadiusTier)` | 外壳的圆角档位，默认 `Sm`；`RadiusTier::Full` 是胶囊 |
| `.icon_size(px)` | 前面搜索图标的大小，默认跟 `Meta` 字阶；和旁边控件的图标对齐时用 |
| `.shell_style(\|style\| …)` | 在默认样式（`Subtle` 底、细边框、圆角、内边距）之后改外壳的 `NodeStyle`：换底色、边框宽度、内边距。它留下的边框角色是静止时的；指针悬停仍是 `BorderStrong`，输入框有焦点时仍是 `FocusBorder` |
| `.input_key(key)` / `.clear_key(key)` | 给里面的输入框和清除按钮起 key（装配路径的最后一段），和 `El::key` 一样。给外壳起名用 `keyed(key, search_input(..))` |
| `.node_ref(r)` | 拿到里面的输入框，用来聚焦 |
| `.placeholder` / `.accessible_name` / `.clear_label` / `.disabled` / `.size` | 占位文字、输入框和清除按钮的无障碍名、禁用、密度档；前四个可以是常量、信号或闭包 |
| `.on_change` / `.on_submit` | 文字变了、按了 Enter |

```rust
use nana_ui::runtime::view::search_input;
use nana_ui_core::{RadiusTier, SemanticColorRole};

search_input(query)
    .radius(RadiusTier::Full)
    .shell_style(|style| style.background = Some(SemanticColorRole::Surface))
    .input_key("settings-search-input")
    .clear_key("settings-search-clear")
```

### InlineEdit 与 InlineEditField（view::inline_edit）

`inline_edit(value)` 是点一下就地改名的文字：平时是一行可点的文字，点了换成同样高的输入框，聚焦并全选；Enter 提交，Escape 取消，失焦时改过就提交（`.commit_on_blur(false)` 改成取消）。没改、或清空了而没有 `.allow_empty(true)`，都算取消。`.editing(signal)` 把编辑状态交给你，用来从菜单进入改名。

平时那行文字由你自己画（一个标题、一行列表项的名字），什么时候开始改也由你定时，用 `inline_edit_field(initial)`：它只是编辑的那一半。编辑时挂上它，在 `on_commit` / `on_cancel` 里把它拿掉；结束只报一次。

| 方法 | 说明 |
| --- | --- |
| `.accessible_name` / `.placeholder` / `.size` | 输入框的无障碍名、占位文字、密度档 |
| `.input_style(\|style\| …)` | 挂载前改输入框的 `NodeStyle`：它在行里占的宽度，让比它矮的行不被撑高的外边距 |
| `.on_change` | 每次输入都收到草稿，给自己保存草稿的调用方 |
| `.on_commit` / `.on_cancel` | 改完了、取消了 |
| `.commit_on_blur` / `.allow_empty` | 同 `inline_edit` |

```rust
use nana_ui::runtime::view::{inline_edit_field, when};

when(move || renaming.get(), move || {
    inline_edit_field(name.get_untracked())
        .accessible_name("名称")
        .on_commit(move |next| { name.set(next); renaming.set(false); })
        .on_cancel(move || renaming.set(false))
})
```

### DisclosureToggle 与 InlineExpansion（view::disclosure）

`disclosure_toggle(label, open)` 是展开、收起的标题按钮：带 `aria-expanded`，箭头随状态转动。`inline_expansion(label, open, content)` 把它和自动高度的 `collapse` 正文拼在一起。状态由你拥有：回调收到下一个状态，由你写回。

| 方法 | 说明 |
| --- | --- |
| `.on_toggle(\|next\| …)` | 被激活时收到下一个状态（`!open`） |
| `.on_toggle_cx(\|next, cx\| …)` | 同上，另带标题按钮的 `ViewContext`：状态放在程序里的应用用 `cx.dispatch_program_all(Msg::…)` 发消息，也可以 `cx.emit(..)`。和 `.on_toggle` 二选一，后写的生效 |
| `.label_style(\|text\| …)` | 改标题文字：收到默认的 `Text`（正文档、中等字重、单行省略），返回要挂的那个，例如 `text.role(TypeRole::Section).color(SemanticColorRole::Muted)`。文字内容仍是 `label` |
| `.trailing(view)` | 行尾附件 |
| `.disabled` / `.size` | 禁用、密度档 |

自己拼展开按钮时，`Button::expanded(open)` 和 `IconButton::expanded(open)` 给按钮同样的 `aria-expanded`。

### 标记与分组（view::marks）

这些视图拼在一起时的规则（内容线、标题行、状态层级、滚动区）见 [版式与组合](/guide/composition)。

不是控件，是由 `Stack` / `Text` / `IconGlyph` 拼成的视图，只说主题角色和档位：

- `kbd(key)`、`kbd_glyph(icon)`、`chord("Ctrl+B")`、`chord_with(keys, draw_key)`：键帽和组合键，键帽由 `KeycapPainter` 画（表面、边框、强边框色的底边，随明暗模式），高度和底边取自已安装主题的 `ThemeMetrics::keycap`。
- `tag(text)` / `tag_frame()`：不可交互的标签；要能选、能关的用 `Chip`。
- `callout(icon, tone, text)`：按 `StatusTone` 着色的提示条；`.quiet()` 是没有底色、不带水平内边距的一行说明，`.trailing(view)` 放行尾动作（文本换行或动作过宽时折到最后一行），`.actions(view)` 在正文下方放独立动作行。见 [callout](/components/callout)。
- `heading_row(title, tools)` + `heading_tools(tools)`：标题行。标题先让出宽度，工具保持宽度；`.lead(view)` 放标题前的图标。紧凑工具（`IconButton::tool`，目标 `COMPACT_TARGET`）默认按 `heading_overhang()` 上下悬出、不撑高标题行，`.inline()` 留在行内；标题在滚动区顶部时滚动区写 `ScrollView::heading_room()`。见 [heading_row](/components/heading-row)。
- `scroll_foot_fade(height, surface)`：放在滚动区底边上的渐隐，不接收输入；滚动区用了 `ScrollView::gutter` 时写 `.clear_of(gutter)` 让出滚动条车道。见 [scroll_foot_fade](/components/scroll-foot-fade)。背后不是实色时用 `ScrollView::edge_fade`。
- `settings_group(title, rows)` + `group_row(view).visible(cond)`：标题在上、卡片在下，行间是缩进 `CONTENT_INSET` 的细线，隐藏的行带走它的分隔线。卡片和 `group_row` 都不加左右内边距：行用 `group_row_on_line(view)`（即 `group_row(content_line(view))`）放到内容线上，已带内边距的行直接 `group_row`。见 [settings_group](/components/settings-group)。
- `tone_role(tone)`：状态色调对应的颜色角色。

`Avatar` 的空槽仍是 Subtle 占位，不画首字母；需要首字母的应用自己叠一层。

### ImageViewer

`ImageViewer` 是整窗的大图浮层（`nana.image-viewer`）。它自己画遮罩、表面、舞台与说明行。图片由应用给（`HostTexture` / `CustomRender` 由查看器画在舞台里并按舞台裁剪。`Child` 是应用自己的子节点）。遮罩是主题的 `EffectTokens::media_scrim`。浅色主题下也是深色。图片总是放在深色上看。表面与说明行仍随主题。内置值是黑 0.99，而不是 CSS 里常写的 0.9。画家在线性光里合成。黑色 α 留下背后 `1 - α` 的线性亮度。0.99 在白底上约 `#1a1a1a`（CSS 的 0.9 那么深）。0.9 则是中灰 `#595959`。自定义主题写这个值时按同样的算法取。查看器的**操作是真控件**。关闭钮是 `ImageViewer::assemble` 建的 `IconButton` 子节点。可焦点。有无障碍名（`close_label`，默认「关闭」）。有悬停与按下态。激活时查看器发 `ImageViewerEvent::Close`。这些控件总排在查看器所有其他子节点之后。所以 `Child` 内容铺满整个画面也盖不住它们。命中也先落在它们上面。内容晚于控件放进来时（子节点变化）查看器会重新装配，把控件挪回末尾。它是叶子复合件。视图建好时与每次写入后自动装配。`create_component` 手工建的查看器自己调一次 `ImageViewer::assemble`。`ImageViewer::geometry(..).close` 仍给出关闭钮的位置，供应用给自己的内容留边。

图集：`gallery: Option<ImageViewerPosition>`（`.gallery(index, count)`，`index` 从 0 起）告诉查看器当前图在应用图集里的位置。多于一张时，舞台底部居中出现一块表面。上面是「上一张」「下一张」两个图标按钮（`previous_label` / `next_label`）和位置「3 / 9」。查看器的无障碍值也是这个位置。到头的那一侧按钮禁用。按钮激活，以及焦点在查看器或它的控件上时按 ← / →，查看器发 `ImageViewerEvent::Previous` / `Next`。到头时方向键不消费。**换图由应用做。** 收到事件后换内容，并把新位置写回 `gallery`（缩放与平移也由应用决定是否复位）。只有一张或没有 `gallery` 时不显示导航。

### Avatar

`Avatar` 是圆形 Cover-fit `HostTexture` 槽（`nana.avatar` / `<nana-avatar>`，采样 `nana.host-texture`）。默认不参与命中。不可焦点。空 `resource`、宿主清空、加载失败都走 Subtle 占位。**不**自绘产品字母。加载失败由宿主把 `resource` 清成空。不改缺槽拒绝帧的 GPU 合同。有 `label` 时 AccessKit 为 Image 且有名。无名则为 Image 无 name。无点击事件。与 `Thumbnail` 的区分见 rustdoc（Cover、圆形、固定边长）。

`HoverCard::trigger_image` 与 `Avatar` / `Thumbnail` 一样只给槽名。宿主纹理晚到或换掉时，往槽里重新登记即可，组件不用改。

### OverlayVisibility

媒体/舞台 HUD 的自动隐藏用 `OverlayVisibility` **策略对象**。`MediaTransportBar::auto_hide(true)` 让运行时自己驱动它（画面区域内的指针活动、按键与指针离开画面或窗口，加上运行时时钟），每次翻转发 `OverlayVisibilityChanged`；只放视频的窗口用这条，见 [MediaTransportBar](/components/media-transport-bar#自动收起)。下面是宿主自己驱动的写法。idle 超时隐藏。hover dwell 延迟显现。焦点 / 拖拽 / 菜单锁（`OverlayLocks`）保持可见。`active = false`（加载 / 暂停 / 空）保持可见。它不是叶子控件。不进 `register_component`。不参与布局或命中。`MediaTransportBar` 内持一份策略。用 `MediaTransportBar::sync_overlay_visibility(&mut cx, bar, now, active)` 从 world 收集锁（焦点 / capture 是否在条或其菜单内、任一子 `Popover.open`）、推进策略、返回 wakeup。画面上的指针活动用 `MediaTransportBar::reveal_overlay`。祖先查询走公开的 `AppContext::is_descendant`。**空闲收起不写条的 `hidden`。** 条自己的 `hidden`（视图里 `.visible(..)` / `v-show`）只归应用。用来表达「传输不可用时整条不出现」。两者任一要藏，条就不出现（`MediaTransportBar::shown()` 读合起来的结果，投影出去的节点样式同样是它）。所以绑定重跑（播放进度每次刷新）不会把空闲收起的条又显出来。`reveal_overlay` 也不会显出应用藏起的条。

跟着指针走的 chrome（主窗的标题、工具条、贴底 Dock）也用这一份策略，不另做一套。`OverlayVisibility::hidden(config)` 起始为已落定的隐藏；指针进来调 `set_pointer_inside(now, true)`，离开调 `conceal(now)`，`OverlayVisibilityConfig::leave_grace` 内回来就不隐藏（吸收窗口边缘的离开紧跟进入，连续离开不推迟已排的时刻）；键盘把 chrome 调出来用 `reveal(now)`，它不改「指针在外」，所以之后占用一结束 chrome 仍会收起；宿主自己判断的占用（它打开的确认框、文本编辑、手势）放进 `OverlayLocks::interaction`；`active` 传 `false`，不按时钟隐藏。`visible()` 是逻辑目标，`phase()` 给出 `PresencePhase`：淡入淡出的 chrome 把每次过渡结束报给 `transition_finished(shown)`（来自 `PresenceLifecycle::animation_events` 或自己的动画），与目标不符的完成事件（淡出途中指针回来）被忽略。占用只保住或召回仍在淡出的 chrome，不把已落定隐藏的重新显示。`MediaTransportBar` 即时显隐，翻转时同步落定；它没有离开宽限。

### MediaTransportBar

媒体播放条（`nana.media-transport-bar`）。框架只提供基础 chrome：播放、点播进度 / 直播 Progress、音量弹出、设置 `ActionMenu`、全屏。Stacked 密度把当前时间和总时长分置进度条两端，Regular / Compact 保留合并读数。场景控件挂到 `leading` / `trailing` / `secondary` 槽。设置菜单里的条目（剧场、独立窗口、停止播放）挂到 `settings` 槽（`settings_content`，视图里 `.settings(view)`）。放进条自己建的设置 `ActionMenu`。`secondary` 没有可见子节点时第二行自动收起。条变单行。`MediaTransportBar::assemble` 建槽并接线。`MediaTransportBar::sync` 写回播放态、进度与时间读数（`media_clock`：`m:ss` / `h:mm:ss`）并折叠空第二行。只写有变化的值。`update_component(bar, …)` 写完字段后已自动同步。播放 tick 不必再显式调用 sync。事件是 `MediaTransportEvent`（PlayPause / Seek / Volume / Fullscreen，以及下面的 SeekStarted / SeekEnded 和 MenuOpened / MenuClosed）。idle 隐藏走 `MediaTransportBar::sync_overlay_visibility`。不要在应用里再复制 descendant / hit-test 锁。条自己的设置菜单和音量弹出层打开、关上时，条发 `MenuOpened` / `MenuClosed`（不论是按触发器、Escape、点外面，还是设置钮被藏起时顺带关上）。宿主收到就调一次 `MediaTransportBar::sync_overlay_visibility`。打开的菜单从这时起把条留住。关上后空闲计时从这时重新开始（否则 wakeup 为空，没有别的东西会叫醒宿主）。不必再在框架建的菜单节点上听 `PopoverToggled` / `PopoverClosed`。

同一控件有两个正交维度。改字段后下一次 `MediaTransportBar::sync` 生效。不是第二套绘制：

- `density`：`Regular`（读数在进度上方，可开第二行）、`Compact`（单行紧凑，读数在进度旁；设置 / 全屏默认隐藏，`show_settings` / `show_fullscreen` 可显式打开，三个槽照常可用）、`Stacked`（按钮与 Compact 相同，读数与进度单独占上面一整行，窄表面如迷你播放器不必把进度挤在按钮之间）或 `Mini`（`.mini()`：顶边 2px 进度细轨带 16px 透明命中带，下面一行是播放、静音钮 `Mute(bool)`、无圆点音量细轨、`leading`、时间读数、`trailing`；没有音量弹出层。应用不再搬动条内部节点，见 [MediaTransportBar](/components/media-transport-bar#mini)）。
- `placement`：`Overlay`（Absolute 贴父级底边、`max_width` 封顶、外壳不命中）或 `Inline`（参与父级文档流，高度即 chrome 高度，横向填满父级，不用 `max_width`）。

播放钮在每种密度下都显示。`show_play = Some(false)`（`MediaTransportBar::new().show_play(false)`，视图里 `.bind(move |bar| bar.show_play = Some(ready.get()))`，模板 `<Widget of={MediaTransportBar::new().show_play(false)}>`）把它藏起。例如直播间还没准备好播放时。藏起的钮不占位。不能聚焦。焦点在它上面时会被清掉。

`seekable = false` 表示点播内容此刻还不能拖（仍在加载、时长未知）。进度留在原处置灰。不必由应用去改进度控件。直播仍换成进度表。进度控件的「进度」只作读屏名称。不占轨道宽度。

Compact + Overlay 适合分离窗底栏（单行加边距约 52px）。Compact + Inline 适合壳层迷你条。画面、封面与标题仍由应用放在条外。第二个 `RuntimeDocument` / 窗口直接 `MediaTransportBar::assemble` 得到同一 chrome。标记里用 `density="compact"` / `density="stacked"`、`placement="inline"`、`show-play` / `show-settings` / `show-fullscreen` 布尔属性。重新绑定只更新这些配置。保留播放状态与已组装的 chrome。

进度拖拽只预览读数（宿主暂停、没有 tick 时也会跟随）。抬手才发一次 `Seek`。取消的拖拽不发。一次拖拽前后各有 `SeekStarted` / `SeekEnded`（结束在 `Seek` 之后；取消或原地松手时只有这一对）。宿主据此在拖动期间不回写播放位置。不必去监听条内部进度控件的 `RangeInput`。`RangeField` 自己的拖动起止是 `RangeDragging { dragging }`（键盘与无障碍步进不算拖动）。键盘 / 无障碍每一步都是提交。与原生 range 一致。音量跟随拖拽实时发 `Volume`。条在发 `Seek` / `Volume` 前先把目标写进 `position` / `volume`。宿主下一次写入仍是权威值。宿主若在 seek 完成前继续写旧位置，滑块会短暂回到旧位置。

`ReorderList` 可以挂 live 行子节点。按在行里的控件（按钮等能获得焦点的节点）上，不移动松开是控件的点击，移动超过拖动阈值才拖动这一行。`ReorderItem::tools` 标出绝不开始拖动的子树。没有子节点时仍按标签自绘行。行可以是展开的树：`ReorderItem::depth` 与 `folded` 写深度与折叠态，拖动带着整棵子树，`kind` 与 `accepts_inside` / `accepts_sibling`（`ReorderAccepts`）声明谁能放进、放到旁边，插入线按落点深度缩进；Alt 加方向键在兄弟间移动、放进前一个兄弟或移出父行。支持 `ReorderLayout::Grid` 二维换行网格布局（`column_gap` 控制列距）与 `ReorderDragPreview::LiveGap` 实时让位占位预览（落位虚线框、嵌套父行高亮及 L 形树连接线）。同一文档里 `transfer_group` 相同的列表（配合 `drop_zone` 外延命中容器，隐藏列表不截获）互相接收拖动：落点按接收方的规则算，事件发在接收方，`source` 是原列表里的值；`LiveGap` 源列表还会通过 `ReorderListEvent::Drag` 通知拖出生命周期，并可用 `ReorderList::set_external_drag` / `ReorderList::finish_external_drag` 与 `ReorderExternalDrag` 驱动外部拖入。`IconButton::with_tooltip` 用默认 `TooltipConfig`。

## 交互

可见的按下、输入、开关、选中都接到真实状态。用 `on` / `observe`，或 `update_component`。

典型事件：`Activate`（按钮）、`TextChanged`、`ToggleChanged`、`RangeInput` / `RangeChanged`、`TabsEvent`、`SearchDropdownEvent`、`ContextMenuEvent`。签名以 rustdoc 为准。组合控件的 `observe` 回调若改了派生子节点所依赖的字段，调用 `cx.reassemble()`。提交后会像 `update_component` 一样运行它的 assembler。不调用则不重组（例如正在输入的文本框不会被回写）。`RangeInput` 是每次可见取值（含拖拽中预览，适合实时预览）。`RangeChanged` 是提交：指针抬起且值变了、键盘步进、无障碍 `SetValue` 或 `set_range_value`。取消的拖拽不提交。

### 谁改状态

**内建控件一律自驱。** 用户操作后，控件自己更新可见状态。事件报告「发生了什么」，不是「请求做什么」。应用不需要把状态回写一遍才能看到变化。

| 控件 | 用户操作后 |
| --- | --- |
| `Checkbox` / `Switch` | 自己翻 `checked`，发 `ToggleChanged` |
| `Select` / `Dropdown` / `SearchDropdown` | 自己写选中值并收起菜单 |
| `Tabs` | 自己改 `selected` |
| `TreeView` | 自己应用展开 / 选中 |
| `Popover` / `ActionMenu` / `ContextMenu` | 自己开关 `open` |
| `SegmentedControl`（含 `radio_group()`） | 激活时自己改选中，发 `SegmentedSelectionRequested` |

要**否决或改写**用户的选择，在 handler 里把你要的状态写回去（`set_segmented_selection`、`update_component` 等）。重复写入当前已有的值是 no-op。不会多一次提交。

方向键在 `SegmentedControl` / `Tabs` 上只移焦点。不改选中（手动激活语义）。选中跟随 Enter / 空格 / 点击。这是读屏软件对 tablist / radiogroup 的预期。

`SegmentedControl::fill(true).wrap(true)` 开启自适应均分：按照真实标签与图标尺寸换行，每行（含末行）均分可用宽度；单项超长标签折行增高。默认 `wrap(false)` 保持单行，Radio 与独立 Tabs 不变。布局意图进入统一的 retained measure / placement，不由应用读回布局再改宽度。

右键（button 2）派发 `SecondaryPress`。从命中节点往上找到第一个注册了该事件的节点。事件里带命中节点与坐标。框架不开菜单。不塞默认项。要不要弹、弹什么，由应用在 handler 里决定（通常是 `ContextMenu`）。没人注册就什么都不发生。

键盘也能要菜单。焦点节点收到 `ContextMenu` 键或 Shift+F10 时，派发同一个 `SecondaryPress`，`keyboard` 为 `true`。`target` 是焦点节点，坐标是它盒子的中心。往上找 handler 的规则和右键一样。焦点控件自己先拿这个键：应用的按键策略（`on_key`）、终端、编辑器消费了它，就不再派发。按住不放的重复按键不派发。宿主有自己的同类手势时，调用 `AppContext::secondary_press_focused(document)`。键盘要来的菜单，应用打开后把焦点移进去；右键打开的不动焦点。`SecondaryPress` 的 `focus` 说键要焦点落在哪一端：`Some(RovingEdge::Start)` 是第一项，`Some(RovingEdge::End)` 是最后一项，`None` 由应用挑（通常第一项）。`ContextMenu` 键、Shift+F10、`secondary_press_focused` 和右键都是 `None`。

**菜单按钮。** 会弹出菜单的控件声明 `has_popup`（`aria-haspopup="menu"`）：`Button`、`IconButton`、`ListItem` 的字段（`list_item("模型").has_popup(true)`，模板 `has_popup={true}`），自定义控件写进自己的 `AccessibilityState::has_popup`。读屏把它报成菜单按钮（AccessKit `HasPopup::Menu`）。焦点在它上面时，没有修饰键的 ArrowUp / ArrowDown 也派发 `keyboard: true` 的 `SecondaryPress`，和 `ContextMenu` 键一样。控件自己用方向键时（滑块、数字框）照旧归控件。按 WAI-ARIA 菜单按钮的约定，ArrowDown 的 `focus` 是 `Some(RovingEdge::Start)`（打开后聚焦第一项），ArrowUp 是 `Some(RovingEdge::End)`（最后一项）。菜单开不开、焦点是否照这一端落，仍由应用决定。

**只显示的节点。** 角色本来会带动作、却只用来显示信息的节点（`ListItem` 的 `read_only`，`list_item("Hiyori").read_only(true)`）写 `AccessibilityState::display_only`：仍按原角色读出，不报禁用，但不提供 `Click` / `Focus` 动作，读屏发来的这两种请求也不转发。它和 `disabled` 不同：禁用是能操作而暂时不可用，画成禁用色；只显示的节点照常取色，同时不接指针与焦点（`InteractionState` 两项都为假）。

**方向键焦点组。** 容器声明 `.roving_focus(RovingFocusGroup::vertical())`（或 `horizontal()`，`.wrap(true)` 首尾相接；`AppContext::set_roving_focus_group` 是同一份声明）后，焦点在组里的项上时，方向键在项之间移动焦点。这是 WAI-ARIA 工具栏和菜单的键盘约定。

- 项是组下面可聚焦、未禁用、够得着的节点，按文档顺序。最近的组是谁，项就归谁：嵌套的组各管各的项。
- 竖向组用 ArrowUp / ArrowDown，横向组用 ArrowLeft / ArrowRight（从右往左排版时左右对调）。Home / End 去第一项、最后一项。另一个轴的方向键、带修饰键的方向键不归组。
- 组只拿焦点控件放过的键。文本框的光标键、滑块的步进、表格和树的导航照旧归它们。同一个键既是竖向组的轴、又在菜单按钮上时，组先拿。
- 不首尾相接时，越过两端焦点不动，组发 `RovingFocusEdge { edge: RovingEdge::Start | End, item }`。弹出层里的组通常在这里收起，把焦点还给触发它的控件。
- 组拿到的键都消费掉。Tab 顺序不变：每一项都还在 Tab 里。
- `AppContext::focus_roving_edge(group, edge)` 聚焦组的第一项或最后一项，挑项的规则和方向键一样（跳过禁用、不可达、归内层组的节点），像 `focus_node` 一样把它滚进可见区，返回拿到焦点的项。它先应用待处理的响应式更新，所以同一轮里刚写 Store / signal 显示或启用的项已经算数，调用方不用自己 `flush_reactive`。组不存在、没有项或项拒绝焦点时返回 `None`。事件处理函数里只有 `ViewContext`，拿不到 `AppContext`：在处理函数里 `dispatch_program`，到程序的 `update` 里调用。

Dock 那种从入口上方升起的一列胶囊就是两者合用：入口 `has_popup`，`SecondaryPress` 里打开胶囊列，再 `focus_roving_edge(列, press.focus.unwrap_or(RovingEdge::End))` 聚焦（列在入口上方，ArrowUp 和菜单键都落在离入口最近的末项）；胶囊列是不首尾相接的竖向组，`RovingFocusEdge::End`（越过离入口最近的一项）时收起，焦点回入口。

**焦点策略与 2D 方向导航。** `FocusPolicy`（`None` / `Click` / `Tab` / `Strong` / `Programmatic`）通过 `El::focus_policy` 或 `AppContext::set_focus_policy` 区分不可聚焦、仅指针点击、仅键盘可达、强聚焦（指针+键盘）与仅编程触发；未显式设置时沿用 `InteractionState::focusable`（`Strong` 或 `None`），禁用节点始终解析为 `None`。容器声明 `.directional_focus(DirectionalFocusScope::new())`（`.contain(true)` 限定不越出子树）后，或节点通过 `.neighbor_up/down/left/right`（及 `AppContext::set_focus_neighbors`）声明显式四向邻居时，方向键在焦点控件与 roving 组未消费时按显式邻居优先、未配置或不可达时按惰性空间网格 2D 几何回退选优（自动跳过禁用、隐藏、`inert` 与非滚动裁剪节点，对同滚动容器内的离屏目标按最近边界滚入视口，并受当前模态焦点陷阱约束）。手柄 D-pad 与键盘导航意图可统一降低为 `InputPayload::Navigation`（`NavigationInput` / `NavigationIntent`），在路由层与键盘共用同一套方向与焦点策略解析，不进入具体控件。

平台文件拖放由宿主降级为 `InputPayload::FileDrag`（`FileDragKind::{Hover, Drop, Cancel}`）。经输入路由交给放置目标。命中目标发 `FileDropEvent::{Hovered, Dropped, Left}`，并画 hover chrome。未登记节点不接收文件拖放。悬停与放下都带 `modifiers`。拖动期间键盘仍归拖动源。宿主在 Windows（`GetAsyncKeyState`）和 macOS（`NSEvent.modifierFlags`）上每次映射都采样系统状态。Linux 退回最近一次跟踪到的修饰键。Windows 的 OLE 循环在按键变化时也会补发位置。所以只按下 Ctrl 不动鼠标也会收到新的悬停。宿主接受 Copy。macOS 另接受 Link（Copy 优先）。因为 AppKit 会把按住 Control 的 Finder 拖动收窄为 Link。只接受 Copy 时系统会拒绝这次松手。松手后取路径失败时发 `Cancel`。松手后五秒内来源什么都没给，按失败算。拖动不会悬而不决。窗口失焦或关闭也会结束悬停。

不是文件的内容（例如从浏览器拖来的图片或链接）以 `InputPayload::DataDrag`（`DataDragInput`）和 `DropKind::Data` 到达。目标在 `DropAccepts::formats` / `with_formats` 里列出对方提供的任一格式就会接收；`DropAccepts::new([DropKind::Data])` 不列格式则来者不拒。目标只收到 `DragDropEvent`，不会收到 `FileDropEvent`。放下之前 `transfer` 只列出对方提供的格式，读取会失败；`Dropped` 的 `transfer` 装着已经取到的内容。宿主只取悬停目标列出的格式。某种格式取不到、超过 `DataTransfer::DEFAULT_MAX_BYTES`（64 MiB）或五秒内没有到，就不在其中；一种都没有时以 `Left` 结束。文件优先：带本机文件的拖动就是文件拖放，不再取别的。来源列出链接时，读到这些链接之前按文件悬停。宿主提供 `text/uri-list`、`text/html`、`image/png` 与 `text/plain`，前提是来源和 winit 都有：Windows 上 winit 只读文字、PNG 和文件，所以那里收不到 HTML，也没有单独的链接格式，浏览器的链接以 `text/plain` 到达。

```rust
let accepts = DropAccepts::new([DropKind::Files, DropKind::Data]).with_formats([
    DataFormat::ImagePng,
    DataFormat::TextHtml,
    DataFormat::TextUriList,
    DataFormat::TextPlain,
]);
let zone = widget(gallery).drop_target(accepts).on_cx(|_, event: &DragDropEvent, cx| {
    let DragDropEvent::Dropped { kind, transfer, .. } = event else {
        return;
    };
    if *kind == DropKind::Files {
        let paths = transfer.read_file_paths().ok().flatten().unwrap_or_default();
        cx.dispatch_program_all(Message::Files(paths));
        return;
    }
    cx.dispatch_program_all(Message::Content {
        png: transfer.read_png().ok().flatten(),
        html: transfer.read_html().ok().flatten(),
        links: transfer.read_uri_list().ok().flatten(),
        text: transfer.read_text().ok().flatten(),
    });
});
```

`TextArea` 的行号、诊断沟、minimap、git gutter 是视图属性：`line_numbers` / `diagnostics` / `minimap` / `git_gutter`。buffer revision、LSP、git 状态仍由应用喂入。通过 `TextArea::completions` 喂入补全候选后，用户按 Enter/Tab 或点击候选行接受补全时会在编辑提交后向该 `TextArea` 发出 `TextCompletionAccepted { index, item }`（包括文本内容未发生变化时的确认接受）。

`TerminalView` 是保留式网格。应用通过 `sync_terminal_screen` 喂入 `TerminalScreen` 单元格与样式。框架发 `TerminalEvent::Input` / `Resize` / `SelectionChanged`。PTY、submit、interrupt 归应用（通常把 Enter / Ctrl+C 解释成对 PTY 的写入）。它在 Cargo feature `terminal` 后面；关闭时输入路由里终端的键盘、指针、粘贴与 IME 分支也一起不编入。

`DiffView` 展示应用喂入的 hunk。`DiffEvent` 的接受/拒绝只是请求。不改 buffer。`DiffView::assemble` 用现有 `ScrollView` + `Button` + `Text` 装配。`review_actions` 接受 `DiffReviewActions`（`None`、`HunkOnly`、`LineOnly`、`HunkAndLine`）或兼容的 `bool`（`false` 即只读审阅，不装配接受/拒绝按钮），配合 `accept_label` / `reject_label` 与 `allow_accept` / `allow_reject` 控制按钮文案与单边动作；`line_actions_on_hover(true)`（默认关闭）让每行的按钮只在指针位于该行或焦点落在该行按钮上时显示，隐藏时仍占位、可用 Tab 到达并保留在无障碍树中，显隐不引起重排；`layout_toolbar(false)` 不装配统一/并排按钮，由应用自己设置 `layout`；标题为空且没有 hunk 动作时不占标题行；hunk 动作横排右对齐在 hunk 标题行，`DiffLayout::Split` 按 50/50 均分且裁剪溢出。增删行以低透明度的成功/危险色铺底；行动作按钮自带底色和描边，在底色上也清晰可读。它在 Cargo feature `diff-view` 后面。

需要开窗、换 GPU、写盘时，在闭包里 `cx.dispatch_program(msg)`。下一帧进入 `RuntimeProgram::update`。不要在指针处理里做重活。

## 表单校验

每个控件自己带 `invalid`。`FormField` 带 `error`。`ValidationMessage` 单独显示。这三份是显示层。要在提交前问「这张表还有没有没填对的」，用 `AppContext::validity_of(root)`。它读控件已经发布的无障碍状态。按 document order 返回子树里所有 `invalid` 且未禁用的字段。

```rust
let validity = cx.validity_of(form.stable_id());
if let Some(first) = validity.first_invalid() {
    cx.scroll_into_view(scroll, first, 8.0)?;   // 滚到第一个错误
    cx.focus_node(document, first)?;
    return;
}
```

键盘把焦点移进滚动容器时，`focus_node`（Tab 走这条）按最小距离把焦点节点滚进每个祖先滚动视口。目标已经完全可见时容器不动。上面先调用 `scroll_into_view` 是为了留下边距；随后的聚焦看到目标已经在视口里，不会把边距再吃掉。指针按下的聚焦不滚动：目标本来就在指针下，滚开它会让松开落到别处。`focus_node_in_place` 也不滚动，相当于 Web 的 `focus({ preventScroll: true })`，给先恢复了滚动位置、再恢复焦点的应用用。能移动的轴把当前视口偏移和可达范围交给 AccessKit；通用容器因此投影为滚动视图，平台才能看到 ScrollPattern。百分比和视口比例由适配器计算。

禁用字段不计入。用户够不到的控件不该挡住提交。校验规则本身仍是应用的。`validity_of` 只报告树当前的说法。不定义什么算合法。

## 文本与列表

`TextInput` / `TextArea` 持有已提交的 UTF-8、选区和 IME preedit。它们是视图侧编辑模型。撤销由 Runtime 提供（见下）。文档 revision、冲突与持久化仍由应用拥有。可选 feature `syntax-highlighting` 在同一 `TextArea` 上启用名为 `"highlight"` 的 presenter。不另造一套编辑器。

`TextInput::character_counter(limit)` 可选在框内右侧显示已提交 Unicode 标量数与上限；
超限使用危险色，IME 预编辑不计入，编辑区域自动避让。计数与 `max_length` 的 UTF-16 编辑硬限制独立，
不限制输入或提交，业务门控由消费方负责。见 [TextInput](/components/text-input#字数计数)。

Rust `TextArea::read_only(true)` 保留焦点、光标/选区、查找和复制。拒绝修改、替换、剪切及粘贴。它与 `disabled(true)` 不同。禁用控件不参与这些交互。运行时切换为只读会结束未提交的 IME 组合，并拒绝此前开始的文本拖放写入。程序仍可通过组件更新提供新的权威文本。`HostedTextarea` 转发同一属性。语义构造属性为 `readOnly`。应用显示只读文档时应使用此属性。而不是以禁用样式替代只读状态。

### 统一编辑入口与撤销

`RichTextEditor` 的 `scroll_offset` 是视口请求；`UiWorld::scroll_offset` 返回实际绘制的位置。
滚轮可在未聚焦时滚动，保留选区，直到文字或光标改变才恢复光标跟随。绘制、命中与 IME 候选框读取同一个视口。
它支持按字素/词导航与删除、保留列位置的上下及 PageUp/PageDown 导航、Shift 扩选、双击选词、三击选段和越界拖选滚动。
富文本与普通输入框在 IME 组合期间都先保留按键给输入法，再恢复应用快捷键。

应用编辑菜单可用 `TextEditAction` 和 `AppContext::text_edit_action_enabled` 查询状态，
通过 `edit_text_action(document, node, action, services)` 执行撤销、重做、剪切、复制、粘贴与全选。
剪贴板仍由宿主的 `HostServices` 提供；富文本编辑器的复制粘贴保留进程内的格式和对象，菜单可直接调 `RichTextEditor::clipboard(&mut cx, entity, RichClipboardCommand, services)`（含 `PastePlainText`）。只有剪贴板的变更序号仍是复制时记下的那个，粘贴才贴回富文本；宿主不提供序号时按文字匹配。见 [RichTextEditor](/components/rich-text-editor#输入)。
源码工具栏改写使用 `edit_text_area_value` 记为一个可撤销步骤；重新绑定业务文档仍使用普通程序设值并清空撤销会话。

编辑器的文本**只有一条写路径**：统一经 `AppContext` 内部的 `commit_editor_edit` 入口（以及公开入口 `edit_text_area_value`）。键入、删除、粘贴、IME 提交、行变换、代码片段、应用设值，全部汇入这里。凡是「每次编辑都要做」的事只在这一处做：发变更事件、记撤销。新增一种编辑操作时，不要自己 `update_component` 写 `state.value`。走这个入口。否则它不会进撤销。

`TextEditOrigin` 说明这次编辑是什么。它决定这次是否与上一步合并：
- `Typing` / `Delete` —— 连续的同类操作合成**一个**撤销步。撤销不会一个字符一个字符往回走。移动光标会断开这一串。
- `Paste` / `Ime` / `Structural` —— 各自独立成步。一次输入法提交是一步。
- `Program` —— 应用自己写的值（如载入另一个文档）。它**清空**日志。撤销不会退回上一个文档的内容。
- `History` —— 撤销/重做自身。永不记录。

IME 预编辑存在 world 的 `ime` 槽里，不在编辑器的 `value` 里。所以日志天然看不到组合中间态。只看到提交。

`undo_focused_text` / `redo_focused_text` 作用于焦点编辑器。恢复编辑**开始时**的选区（含多光标）。`can_undo_text` / `can_redo_text` 供菜单置灰。输入路由已接 Ctrl/Cmd+Z 与 Ctrl/Cmd+Shift+Z。每个编辑器 200 步上限。节点销毁即释放。

剪贴板：Ctrl/Cmd + C / X / V / A 由输入路由接到焦点编辑器。位置在应用按键策略与终端之后。Runtime 只回答「选中的是什么」和「这次编辑做什么」（`focused_selected_text`、`cut_focused_text`、`select_all_focused_text`、`replace_focused_text`）。系统剪贴板由宿主持有。经 `HostServices::read_clipboard` / `write_clipboard` 访问。原生宿主使用 `nana-window` 提供的多格式原生剪贴板后端。headless 会话用 `HeadlessHostServices` 的私有剪贴板。后端忙时回答 `Busy`。不等待。没选中时 Ctrl+C 不清空剪贴板。剪贴板写失败时 Ctrl+X 不删文本。只读字段能复制。不能剪切粘贴。`secure` 字段不能复制剪切。只能粘贴。焦点在 `NativeMarkdown` / `SelectableRichText` 上时，Ctrl+C 取的是它的选区快照。普通 `Text` 在 `user-select: text | all | contain` 下可复制（文档级选区，不是第二套 TextInput）。`text` 拖选。`all` 单击即选中该节点全文。`contain` 选区不延伸到邻居。空选区同样不清剪贴板。Cut 不删这段只读文本。`user-select: auto` 默认不可选。`none` 不进选区。作者 `::selection` / `::-moz-selection` 的 `background` / `color` 画到选区高亮。未写时选中底用主题 `accent_soft`。Android 由 slot 的 `HostServices` 接 `AndroidClipboard`。

大列表、表格、树用 `nana-ui-widgets` 的 `VirtualList::materialize_retained_in` / `VirtualTable::materialize_retained_in` / `VirtualTree::materialize_retained_in`。窗口几何是 `VirtualListLayout::window`。可见窗口外不建 live 节点。滚动不重排整棵布局。GPU 节点走同一张 `ComponentRegistry`（`nana.gpu`、`nana.gpu-view`）。每个控件只保留一个 tag。等于 `ComponentTypeId` 去掉 `nana.` 前缀。

## 滚动与滚动条

`ScrollView` 是滚动容器。位置权威是 Runtime 的 `ScrollOffset`。尺寸权威是 `ScrollMetrics`（任何改动布局盒、子节点或样式的提交结束时由 Runtime 重新测量，偏移随之夹取；起点在右 / 下边的轴偏移为负，见 [布局](/reference/layout)）。滚动条不另存一份偏移。`overflow: auto|scroll` 共用同一份 `ScrollOffset` 与 overflow clip（滚轮同样更新这份偏移）。但**不**再画一套 thumb。自定义滚动条铬只属于 `ScrollView`。

触摸（`PointerType::Touch`）拖动超过 8 逻辑像素即滚动最近的可滚容器，抬起后按宿主设置的 `ScrollPhysics`（iOS 衰减加橡皮筋回弹，或 Android 样条甩动并在边缘钳住）甩动；按压被取消、不触发点击。合同见 [Runtime 与 Scene](/reference/runtime-scene#触摸滚动与-scrollphysics)。

`ScrollView::edge_fade(top, bottom)` 让内容在滚动口上下边缘渐隐：滚动区和它的子树合成成一个 dest group，alpha 在每条带里降到边缘处的 0，所以透明背景上也成立，滚动条留在组外不渐隐。每条带的长度是 `min(长度, 边外的内容)`，随偏移长出、缩回。见 [ScrollView](/components/scroll-view#边缘渐隐)。

`ScrollView::scrollbars` 选三种：`AutoHide`（悬停或滚动时淡入，离开后保持主题的 `hide_delay` 再淡出）、`Always`（能滚就常驻，带轨道）、`Hidden`（不画，滚轮与 `scroll_to` 照常）。不写时跟随主题的策略 `ScrollbarRecipe::visibility`（内置 `AutoHide`），应用用 `ThemeDefinition::with_scrollbar_visibility` 一次改全部。

滚动条是 overlay，不占布局。车道位于 padding box 边缘往内 `track_inset` 处，容器在末端留出不小于 `track_inset + thickness` 的 padding，滚动条就不碰内容。滚动条画在滚动区所有后代之上，但仍在它的裁剪与层叠上下文里。指针落在看得见的车道上时（包括容器自身为 `pointer-events: none` 但仍绘制着滚动条车道的滚动区），悬停与按下都归滚动区：车道激活、滑块变粗，下面的行不显示悬停。两轴都能滚时各让出拐角，互不重叠。

几何在 `nana-ui-core` 的 `scrollbar` 模块（`scrollbar_layout`）。尺寸在 `ThemeMetrics::scrollbar`；颜色、描边、动效与显隐策略在主题的 `ScrollbarRecipe`（含 `track`、`media_track` / `media_track_hot` 与 `track_border` / `thumb_border` / `thumb_border_hot` 槽）。`::-webkit-scrollbar` / `::-webkit-scrollbar-thumb` 或 Rust 侧样式经 `ScrollbarSkin`（含 `over_media`、`track_hot_color`、`thumb_hot_color` 与描边颜色覆盖）覆盖单个节点的厚度、表面语境和颜色，仍走同一份几何与普通 Scene quad，不另做一套 thumb 几何引擎。滑块拖拽与轨道点击（按下即把滑块居中到落点）由 `AppContext::begin_scrollbar_drag` 一族处理，走指针 capture。

## 自己加一种控件

多数需求用现有控件组合即可。真要新增一种会参与排版、点击和绘制的控件：

1. 实现 Runtime 的 `ComponentView` / `RegisterableComponent`。`ComponentView` 要求 `PartialEq`。`project` 读的每个字段都要参与比较。相等的写入会被跳过。`project` 读共享的内部可变状态，或者往别的组件的节点上打补丁时，声明 `const ALWAYS_REPROJECT: bool = true;`。
2. 用 `UiExtension` + `ExtensionRegistrar::register_component` 登记。稳定身份是 `ComponentTypeId`（如 `nana.button`、`app.preview-card`）。
3. 登记的 tag 等于 `ComponentTypeId` 去掉 `nana.` 前缀。和 HTML 同语义就用原生标签（`button`、`table`/`tr`/`td`、`ul`/`li`、`details`）。语义不同就换名（`search-dropdown`，不是 HTML `<search>`）。tag 与 Rust `create_component<C>` 解析同一张 `ComponentRegistry`。

实时画面不要做成「自己往窗口上画的控件」。走 [实时画面](/reference/gpu)。不支持动态加载 dylib 插件。

`GpuTextureView` 不加载网页。`<iframe>` 也不加载网页。需要应用内网页内容时，使用 `runtime::BrowserView` 的宿主原生内容例外。它不是 `GpuTextureView` 别名。当前只有 macOS `WKWebView` 实现。Windows 与 Linux 明确不可用。Gallery 不得把普通纹理或 iframe 当成浏览器。

`GpuTextureView`、`Thumbnail` 与 `Avatar` 默认只采样宿主纹理的第 0 层。宿主应按 `HostTextureRegistry::painted_extent` 准备尺寸。纹理带 mip 链时用 `.sampling(ImageSampling::Mipmap)` 切到三线性采样。`url()` 图片的默认重采样与 mip 选项见 [应用 API · 图片采样](/reference/application-api#图片采样)。

`Thumbnail` 默认维持控件高度 × aspect。显式 style 的宽高、约束与圆角（`style.radius` 档位或 `border_radius` 像素）优先。可用于响应式卡片封面。都没写时才取 `Xs`。`fit(ContentFit::Cover)` 保留封面裁切。默认仍是 Contain。空、加载、就绪与不可用共享布局尺寸。Loading 态的 spinner 居中绘制。边长 28（紧凑 `Spinner` 的两倍）。带标签的独立 `Spinner` 仍贴左，作为文字的前置槽。封面角标挂成 Thumbnail 的子节点。控件是 containing block（`position: relative`）并裁剪圆角。`Thumbnail::badge()` 给出右下角、不命中的实底徽章。`Thumbnail::pickable()`（模板 `pickable=true`）让控件自己接指针，以 `ThumbnailPick` 报图片坐标（`0..=1`）的悬停、离开与主键按下；`intrinsic_size` 给出纹理像素尺寸，Contain 的留边与 Cover 裁掉的部分不报。控件不取焦点，键盘替代由宿主另给列表。见 [Thumbnail](/components/thumbnail#在图片上拾取)。

### 图表与带图标按钮

Rust 行内标题工具使用 `IconButton::compact(true)`：固定 24×24 logical px，
保留标准图标、焦点、提示、选中与禁用语义，不随普通控件密度增高。
`Popover::compact_trigger(true)` 和 `ActionMenu::compact_trigger(true)` 的图标触发器
使用同一尺寸配方；自定义内容触发器改为正好等于内容大小（没有内边距和固定高度，
`ColorField` 的色块就是这样）；文字触发器不受影响。菜单打开时锚点保持原尺寸。
这些选项默认关闭；关闭后恢复原有 `size`／主题尺寸。静息无底色的菜单入口可另配
`bare_trigger(true)`，菜单内容区和菜单项仍沿用标准尺寸。

`Chart::new(option)` 画一张图。`ChartOption` 的结构对应 ECharts 的 `option`（`grid`、`x_axis`、`y_axis`、`series`、`tooltip`、`legend`、`data_zoom`），值是 Rust 类型，模型在 `nana_ui::runtime::chart`（`nana-ui-charts` crate）。系列有折线/面积、柱状、饼/环/玫瑰、散点、雷达、仪表盘。换一份 option 就是一次更新：元素从屏幕上正在显示的位置过渡到新位置。悬停按类目或按项触发，强调和轴指针由着色器按动效时钟画，提示是图表自己的浮层，带颜色点和右对齐的数值。离开、卸载或 park 后关闭。图例切换、缩放窗口存在 `Chart::view`，事件是 `ChartEvent`。数据、名称和数值格式仍由应用提供。见 [Chart](/components/chart)。

`Chart` 只从 Rust 创建：option 是类型化数据，没有标签。

`Button::icon(icon).icon_size(px).icon_gap(px)` 把图标与文字作为同一内容组量测、居中和裁剪。保持一个按钮的 Activate、焦点与禁用语义。loading 用 spinner 替换图标，而不叠加第二个槽位。仅 spinner 相位变化不触发布局。`trailing_icon(icon)` 在文字之后放第二个图标（选择器、菜单按钮的下拉箭头）。尺寸与间距沿用前置图标。宽度不够时先裁文字。两个图标保持原尺寸。

### HoverCard 编辑器焦点

`HoverCard::preserve_editor_focus(true)` 用于扫码等非模态辅助卡。默认关闭。指针命中触发器或卡内操作时，保留卡外编辑器焦点和选区。按钮仍正常激活。Tab/Shift+Tab 仍可进入可访问操作。键盘焦点从卡外进入后，关闭时恢复最近的有效外部焦点。卡片或当前操作隐藏、停放、禁用、删除时也执行恢复。显式焦点请求和作用域恢复优先。失效或不可见的恢复目标不会重新获得焦点。内容容器需要参与命中（例如 `Stack::column(...).hittable()`），使二维码和空白区域的鼠标事件归属该卡。`QrCode` 本身仍是不可聚焦的可访问 Image。

### 自适应多行发送框

`TextArea::auto_grow(1, 6)`（Rust 构造属性）按实际排版后的视觉文本行增高、缩回，超过最大行数时在编辑区内部滚动。默认不启用；普通 `TextArea` 的尺寸与 Enter 换行行为不变。`character_counter(limit)` 与 `TextInput` 一样只统计已提交文本的 Unicode 标量，超限用错误色显示，不截断输入。

最小行数为 1 且启用计数或操作槽时，短文本保持紧凑单行（默认 32px），计数和操作位于框内右侧。文本将越过计数左边界、操作左侧的可用边界，或存在显式换行时，才展开为上方完整宽度的编辑区和底部操作栏。判定由同一个宿主文本引擎对显示文本（含 IME 预编辑）测量，始终与假设的紧凑行宽比较；展开后即使完整宽度可容纳一行，也不会反复切换。删除、输入法取消和宽度变化可恢复紧凑单行；占位文字不触发展开。

`submit_on_enter(true)` 使 Enter 发出 `TextSubmitted`，Shift+Enter 仍换行；输入法正在组字时 Enter 不发送。只读和禁用时不提交。应用负责校验和处理提交。

`view::text_area()` 或 `view::widget(TextArea::new(...))` 的 `.trailing_action(view)` 将真实操作控件装在框内右侧的小号控件槽位。展开时操作栏通过底内边距预留高度，文本、软换行、光标、选区和输入法均使用上方完整宽度。操作有独立焦点、Activate 和无障碍名称，键路径保留在字段下。命令式用 `TextArea::trailing_action(node)` 后调用 `AppContext::assemble_text_area`。

`auto_grow` 的行数不含底部操作栏。展开时计数加操作的一行文本为 64px（32px 单行输入 + 28px 小号操作 + 4px 间距），六行文本上限为 144px；只有计数时底栏为 16px 加 4px 间距。`min_rows > 1` 保持多行底栏布局。紧凑或展开状态都允许有高度约束的 Flex 父容器收缩到相应最小高度，余下内容内部滚动；保留消费方显式指定的 `flex_shrink` 策略。

`PathText::new(full_display_path)` 是只读路径摘要；传入 `display_path(path, false)`，业务另存真实路径。`LabeledValue::path_value` 与 `SettingsRow::path_hint` 提供同一行为。Rust view 可绑定 `value_is_path` / `hint_is_path`；完整路径提示由 `AppContext::component_tooltip` 查询，沿用共享 overlay 生命周期。

`LabeledValue::measured(true)` 把值当读数画：`59.9 fps` 的整数部分保持该行的字重，小数退一档（字重低 100、Muted），单位用 hint 字号、Regular、Muted 写在自己的一列里（至少 2em 宽），上下几行的数字因此对齐；数字等宽。斜杠后的上限（`60.1 / 60 fps`）和小数一起退一档。值不是「一个数字，后面可带上限和不超过 6 个字的单位」时（`1920×1080`、文字），或行里放不下时，整串照常画。读屏仍读整串。
