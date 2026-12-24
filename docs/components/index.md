# 组件

这一页按族列出 **91 个内置控件与组合视图**。你用它们往树上挂节点。Rust 入口是 `nana_ui::runtime`。名称和模板标签来自同一份控件表：标签写错、属性写错，在 `view!` 里是编译错误。

每一项都有自己的一页，页里有属性表和事件表。示例会跟着侧边栏顶部的开关切换。没有单独模板标签的控件，模板一侧写成 `<Widget of={...}>`，插槽写成 `<template #名字>`。行为和事件的合同仍以 [控件](../reference/components.md) 为准。

## 控件如何接入框架

所有控件都走同一条路：应用的属性、绑定值和子节点写入 `UiWorld` 中的普通节点；Runtime 统一完成布局、命中、焦点、无障碍与 Scene 抽取；输入路由再把指针、键盘和辅助技术动作送回节点。控件只发类型化事件，**不会偷偷修改应用拥有的业务状态**。

```mermaid
flowchart LR
  App["应用状态 / 配置"] -->|"props、model、子节点"| Widget["内置控件"]
  Input["指针 / 键盘 / 辅助技术"] -->|"命中与焦点"| Widget
  Widget -->|"事件或回调"| Handler["应用处理器"]
  Handler -->|"写入信号 / UiMutation"| App
  Widget --> World["UiWorld 节点"]
  World --> Pipeline["布局 → 命中 / 无障碍 → UiScene"]
```

读每个控件页时可以只看三件事：**它接收什么、它发出什么、谁拥有改变状态的权力**。下面每族给出一张共同逻辑图，具体字段仍以各控件页和 [控件合同](../reference/components.md) 为准。

## 容易混淆

- [Select](./select.md) 是单值下拉。[Dropdown](./dropdown.md) 是单值或多值，和 Select 共用菜单。[SearchDropdown](./search-dropdown.md) 的查询走已提交的输入框。
- [Dialog](./dialog.md) 自带正文和底栏。[ConfirmDialog](./confirm-dialog.md) 是确认和取消。[Drawer](./drawer.md) 的角色也是对话框，从边上进入。
- [AppShell](./app-shell.md) 是没有侧栏和 Dock 的壳。[DesktopShell](./desktop-shell.md) 是带格子的桌面壳。[Workspace](./workspace.md) 的内容是子节点，区域里放什么由应用决定，见 [工作区](../reference/workspace.md)。

## 操作与输入

```mermaid
flowchart LR
  App["应用：value / model / enabled"] --> Control["输入或动作控件"]
  Gesture["指针、键盘、IME"] --> Control
  Control -->|"Change / Activate / Input"| Handler["应用处理器"]
  Handler -->|"写回状态"| App
  Control -->|"只读呈现"| Scene["UiWorld → 布局 → Scene"]
```

这类控件负责把输入翻译成稳定的值或动作事件；是否接受、是否保存、是否回写绑定值由应用决定。输入框的文本与选区还会进入 `nana-text` 的保留布局和 IME 组合输入路径。

- [Button](./button.md) — 按下后发出 `Activate`。标签是可访问名称。
- [IconButton](./icon-button.md) — 一枚图标。`label` 是可访问名称。激活不自己改 `selected`。
- [TextInput](./text-input.md) — 一行文本。`model` 绑定 `value`。
- [TextArea](./text-area.md) — 多行文本。有 `on_input`，没有 `on_submit`。
- [NumberInput](./number-input.md) — 数字。`value` 的写入是 `assign`。
- [Checkbox](./checkbox.md) — 勾选。`model` 绑定 `checked`。
- [Switch](./switch.md) — 开关。比复选框多一个 `loading`。
- [RangeField](./range-field.md) — 滑块。模板标签是 `<Slider>`，函数是 `slider(min, max, step)`。
- [TimelineEditor](./timeline-editor.md) — 可编辑的时间底座：帧 / 秒标尺与播放头、可折叠轨道、关键点的选择与拖动（吸附到帧）、可移动和修剪的片段、贝塞尔曲线视图与切线手柄；内容归应用，编辑通过事件回报。
- [PropertyGrid](./property-grid.md) — 检查器式两列属性面板：可折叠的组、共用且可拖动的标签列、混合值与带原因的禁用行；控件按行 id 放入。
- [ScrubField](./scrub-field.md) — 在数字上左右拖动改值的属性字段，单击后可键入，支持混合值。
- [RangeSpanField](./range-span-field.md) — 双滑块区间，可横可竖，轨道上可标实时值。模板标签是 `<RangeSpan>`，函数是 `range_span(min, max, step)`。
- [CurveField](./curve-field.md) — 单位方格里的折线，各点横向位置固定、上下拖动改高度。模板标签是 `<Curve>`，函数是 `curve(step)`。
- [Select](./select.md) — 单值下拉。
- [Dropdown](./dropdown.md) — 单值或多值。没有 `<Dropdown>` 标签。
- [SearchDropdown](./search-dropdown.md) — 查询走已提交的 `TextInput`。
- [FindReplaceBar](./find-replace-bar.md) — 查找和替换工具条；搜索与修改由应用处理。
- [SegmentedControl](./segmented-control.md) — 分段选择。选项是它的子节点。
- [Tabs](./tabs.md) — 页签。选择、重排、关闭和跨条拖动从这里报出来。
- [XYPad](./xy-pad.md) — 二维垫。按下和移动是 `Input`，抬起是 `Change`。
- [ColorField](./color-field.md) — 色块、hex 与 HSV（支持原生屏幕吸色与桌面取色器）。装配由控件自己完成。
- [PathField](./path-field.md) — 路径输入加一个图标按钮。装配由控件自己完成。
- [DatePicker](./date-picker.md) — 表头和 6×7 的日期按钮。

## 布局与文本

```mermaid
flowchart TD
  Children["子节点与内容"] --> Layout["Column / Row / Stack / ScrollView"]
  Size["尺寸、间距、对齐与滚动约束"] --> Layout
  Layout --> World["UiWorld 保留节点"]
  Text["Text / RichText*"] --> TextEngine["nana-text<br/>测量、整形、行布局"]
  TextEngine --> World
  World --> Geometry["RuntimeLayoutEngine<br/>盒模型与滚动范围"]
  Geometry --> Scene["UiScene 图元"]
```

布局控件只声明约束，几何由 Runtime 求解；文本控件只保存文本与样式状态，真实排版由唯一的 `nana-text` 完成。滚动改变的是偏移与命中/绘制投影，不会写回未滚动布局盒。

- [Text](./text.md) — 文本。带插值的子文本会跟着信号重算。
- [RichTextView](./rich-text-view.md) — 带样式范围的文本：字体、颜色、描边、阴影、装饰线。值由应用持有，改色不重新排版。
- [RichTextEditor](./rich-text-editor.md) — 就地编辑一份 `RichText`，和 RichTextView 断出同样的行。工具栏经 `cx.rich_edit` 发命令。
- [Column](./column.md) — 纵向排列。间距是 `.gap`，单位是逻辑像素。
- [Row](./row.md) — 横向排列。宽度随内容收缩，子项在交叉轴上居中。
- [Stack](./stack.md) — `row` / `column` / `bar` / `spacer` / `layers` / `overlay_layer` 的容器。行列是 flex，`layers` 是叠层。
- [Divider](./divider.md) — 分隔线。不带标签，也不参与操作。
- [IconGlyph](./icon-glyph.md) — 装饰图标。不接收指针，也不能聚焦。
- [ScrollView](./scroll-view.md) — 滚动。位置在 `ScrollOffset`，尺寸在 `ScrollMetrics`。
- [heading_row](./heading-row.md) — 分组或卡片的标题行：标题占剩余宽度，工具悬出不撑高行高。
- [settings_group](./settings-group.md) — 成组设置的标题与卡片容器（含 `group_row_on_line` 与 `.inset()` 浅底块）。
- [scroll_foot_fade](./scroll-foot-fade.md) — 滚动区底部的半透明渐隐遮罩，避开滚动条车道。

## 表格与树

```mermaid
flowchart LR
  Model["应用拥有的行 / 列 / 树数据"] --> View["Table / TreeView / ReorderList"]
  View -->|"选择、展开、排序、调整尺寸"| Events["带行键或索引的事件"]
  Events --> Handler["应用更新模型"]
  Handler --> Model
  Model --> View
  View --> Scene["虚拟化后的可见节点 → UiScene"]
```

这些控件不读取文件系统，也不在内部重排数据。它们把可见行虚拟化布局，报告用户意图；应用更新自己的模型后再投影新的行或列。

- [Table](./table.md) — 表（`TableRow` / `TableCell`）。它自己不比较数据。
- [TreeView](./tree-view.md) — 树。不读路径，也不监视文件系统。
- [ReorderList](./reorder-list.md) — 拖动排序。它报告被移动的值和它后面的值，自己不改顺序。

## 展示

```mermaid
flowchart LR
  Data["应用数据 / 宿主纹理 / 模型"] --> Display["展示控件"]
  Theme["主题令牌与语义色"] --> Display
  Display --> Node["只读 UiWorld 节点"]
  Node --> Scene["UiScene；图表还有自己的 GPU 标记"]
  Display -->|"选中、激活或请求预览"| Handler["应用决定是否处理"]
```

展示控件通常不拥有领域状态。`Avatar`、`Thumbnail`、`Texture` 只引用宿主纹理槽；`Chart`、`DiagramView`、`NativeMarkdown` 把模型转成保留绘制；`Progress`、`Spinner`、`Tooltip` 等只负责语义呈现。

- [Card](./card.md) — 卡片。动作放在里面的控件上，卡片自己不充当按钮。
- [List](./list.md) — 列表。读屏按列表来念。
- [ListItem](./list-item.md) — 一行。选中不由控件自己翻。
- [FormField](./form-field.md) — 表单行。控件是你的子节点。
- [DynamicForm](./dynamic-form.md) — 稳定键驱动的动态表单；状态和校验由应用拥有。
- [InteractionRequestCard](./interaction-request-card.md) — 中性的请求卡片；字段和动作由应用提供。
- [EmptyState](./empty-state.md) — 空状态。标题下可以用 `.action` 放一个动作。
- [callout](./callout.md) — 按 `StatusTone` 着色的提示条，支持 `.quiet()` 与行尾动作。
- [Progress](./progress.md) — 进度。只有 `value` 和 `label`。
- [Skeleton](./skeleton.md) — 内容还没到时占住尺寸。
- [Spinner](./spinner.md) — 转圈。空标签就是圈，有标签时贴在文字左边。
- [StatusBadge](./status-badge.md) — 状态徽章。只描述状态，不拥有动作。
- [Chip](./chip.md) — 芯片。激活不自己改 `selected`。
- [Avatar](./avatar.md) — 圆形头像。默认不参与命中。
- [Thumbnail](./thumbnail.md) — 按宽高比显示的宿主纹理。命中归父行；`pickable` 时报图片内的指针位置。
- [Texture](./texture.md) — 铺满自己盒子的宿主纹理。
- [Tooltip](./tooltip.md) — 提示。角色是 tooltip，标签就是显示的文字。
- [ValidationMessage](./validation-message.md) — 校验文案。和控件上的 `invalid`、`FormField` 上的 `error` 是三份显示。
- [QrCode](./qr-code.md) — 二维码。不可聚焦，角色是图像。
- [DiagramView](./diagram-view.md) — 只读图示：类型化状态图或 Mermaid 源码，按 id 强调节点和连线，按宽度缩小。角色是图像。
- [ImageViewer](./image-viewer.md) — 遮罩、表面、舞台和说明行。
- [NativeMarkdown](./native-markdown.md) — 原生 Markdown：使用 RaTeX 绘制公式，原生 `nana-ui-diagram` 绘制全部 34 种 Mermaid 图，复制取自选区快照。
- [CalendarHeatmap](./calendar-heatmap.md) — 日历热力。日期、数值和标题由你提供。
- [Chart](./chart.md) — 图表：折线、柱状、饼环、散点、雷达、仪表盘。option 和 ECharts 对应，数据和标签由你提供。
- [GraphCanvas](./graph-canvas.md) — 图布。模型和持久化由你保存。
- [GraphMinimap](./graph-minimap.md) — 按 `GraphModel::bounds` 画出节点和视口。

## 浮层

```mermaid
sequenceDiagram
  participant Trigger as 触发器或应用请求
  participant Host as OverlayHost
  participant Panel as 浮层表面
  participant App as 应用状态
  participant Focus as 焦点与模态栈
  Trigger->>Host: 打开面板 / 菜单 / 对话框
  Host->>Focus: 登记模态或非模态层，保存原焦点
  Host->>Panel: 装配内容与定位
  Panel->>App: 确认、选择、关闭或动作事件
  App->>Host: 更新 open / 关闭请求
  Host->>Focus: 关闭后归还焦点
```

浮层的位置、层叠、关闭和焦点归还统一走 Runtime 的 `OverlayHost`。模态卡片与遮罩是不同组合层；菜单触发器不属于挂出菜单的淡入或缩放组；`ToastStack` 位于模态层之上，但不会成为新的焦点陷阱。

- [Dialog](./dialog.md) — 标题、正文和底栏。没有 `<Dialog>` 标签。
- [ConfirmDialog](./confirm-dialog.md) — 确认框。角色是警报对话框。
- [Drawer](./drawer.md) — 抽屉。角色是对话框。
- [Popover](./popover.md) — 弹出层。按下、焦点、Enter、空格和面板锚点都走触发器。
- [ActionMenu](./action-menu.md) — 动作菜单。对齐改成起始边。
- [ContextMenu](./context-menu.md) — 上下文菜单。角色是菜单。
- [AppMenuBar](./app-menu-bar.md) — 画在应用界面里的菜单栏，跟随主题，子菜单级联弹出；选中项和原生菜单走同一个 id 队列。
- [CommandPalette](./command-palette.md) — 命令面板。真正的 dispatch 和快捷键存盘由你做。
- [Toast](./toast.md) — 被动通知。装配后带进度、一个动作和关闭按钮；移除由你做。
- [ToastStack](./toast-stack.md) — 通知角。先量后显、排队、进退场；放在模态层之上时模态打开也可按。
- [DockedCallout](./docked-callout.md) — 停在安全区一角的引导卡与信标：步骤内锁角、让位成胶囊、换步时 FLIP 滑动；步骤和内容由你提供。

浮层由框架放在窗口里。打开、关闭、锚点和焦点归还见 [控件](../reference/components.md)。

## 壳层

```mermaid
flowchart TD
  AppModel["应用：导航、业务页、标签和面板内容"] --> Shell["AppShell / DesktopShell"]
  Model["WorkspaceModel / DockNode / SplitPaneModel"] --> Shell
  Shell --> Regions["Workspace / Dock / AreaLayout / Sidebar / Toolbar"]
  Regions --> Slots["应用挂入的内容节点"]
  Regions -->|"尺寸、折叠、重排、停靠、窗口请求"| Controller["Controller 生成 mutation / WindowCommand"]
  Controller --> Model
  Shell --> World["UiWorld"]
  Slots --> World
```

壳层只提供结构、分隔条、停靠树、标题栏槽位和窗口 chrome 请求；每个区域里的文档、资源和预览内容仍由应用挂进子树。逻辑模型负责可序列化几何，控制器只把指针和时钟翻译成 mutation，不保存第二份区域状态。

- [AppShell](./app-shell.md) — 不需要侧栏、检查器和 Dock 时用它。
- [DesktopShell](./desktop-shell.md) — 桌面壳。格子里的内容仍由你给。
- [AppTitleBar](./app-title-bar.md) — 标题栏。高度是 `TITLE_BAR_HEIGHT`。
- [Toolbar](./toolbar.md) — 工具条。里面的按钮由你放。
- [ToolGroup](./tool-group.md) — 工具组。一组工具按钮放在同一条底槽上，横排或竖排，按单选、开关或操作读出。
- [StatusBar](./status-bar.md) — 状态条。变化会念成 live status。
- [MediaTransportBar](./media-transport-bar.md) — 播放、进度、音量、设置和全屏。
- [Workspace](./workspace.md) — 工作区。内容是树上的子节点。
- [SidebarFrame](./sidebar-frame.md) — 侧栏框。不内置产品导航。
- [SidebarSection](./sidebar-section.md) — 侧栏分组。正文里的行由你给。
- [SidebarRow](./sidebar-row.md) — 侧栏一行。复用列表项的槽来画。
- [SettingsRow](./settings-row.md) — 设置行；`label_column` 改成检查器式的对齐标签列。具体的值仍由你的状态拥有。
- [Dock](./dock.md) — 停靠。窗格里的内容是子节点。
- [AreaLayout](./area-layout.md) — DCC 式区域切分：从角上拖动切开或合并，区域可最大化，头部和内容按键放入，布局可序列化。
- [SplitPane](./split-pane.md) — 分割。尺寸来自 `SplitPaneModel`。
- [PaneChrome](./pane-chrome.md) — 页签条和一排图标动作。

每个区域里放什么由你的应用决定，见 [工作区](../reference/workspace.md)。

## 表面

尺寸、颜色、字体和控件表面来自主题。深色和浅色切换的是颜色。单行控件有小、中、大三档高度。具体数值和换主题的方式见 [视觉](../reference/look.md)。

有些族需要单独的 Cargo feature，例如 `calendar`、`charts`、`diagram`、`graph-canvas`、`rich-text`。`components` 会启用全部可选族。表见 [应用 API](../reference/application-api.md)。
