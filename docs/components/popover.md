# Popover

`Popover` 是挂在自己触发器上的一块表面。按下、焦点、Enter、空格和面板锚点都是这个触发器。它自己切换 `open`，不用 `activate_overlay`。

控件表里没有 `<Popover>`。

## 工作逻辑

浮层的定位、层叠、关闭和焦点归还统一走 OverlayHost；应用只持有打开状态与业务内容。

```mermaid
flowchart LR
  App["应用 open 状态"] --> Widget["Popover"]
  Widget --> Host["OverlayHost"]
  Trigger["触发器 / 关闭请求"] --> Widget
  Host --> Focus["模态栈与焦点归还"]
  Host --> Scene["UiScene 文档顺序"]
  Widget -->|"选择 / 关闭 / 动作"| App
```

## 基本用法

`Popover::new()` 的触发文字是空的，位置在下方，对齐居中。

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::{ActionMenuItem, Popover};

view! {
    <Widget of={Popover::new().trigger("更多")}>
        <Widget of={ActionMenuItem::new("复制")} />
    </Widget>
}
```

```rust rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::{ActionMenuItem, Popover};

widget(Popover::new().trigger("更多")).children(widget(ActionMenuItem::new("复制")))
```

:::

## 触发器

`.trigger(text)` 写可访问名，也是纯文本触发器显示的字。

`.trigger_icon(icon, label)` 画成 28×28 的方形按钮，图标在按钮里居中，`label` 是可访问名。图标是布局发布的 `LeadingContent` 部件（#205），改 `trigger_icon_size` 会重新发布它，绘制只读这个盒子。

`.bare_trigger(true)` 去掉静止时的底色和描边。悬停、按下和打开时仍有一层洗色。不传则保持浅底加描边。`ActionMenu` 同样转发。

`.bare_surface(true)` 去掉弹出面板自身的外卡底、描边与阴影，只保留条目和跨触发器缝隙的悬停桥；子项可以各自作为胶囊直接浮在场景上。触发器外观不受影响。

裸符号不要塞进文本触发器。

要「图标 + 文字 + 计数」，用视图的 `.trigger(view)`，对应 `Popover::trigger_content`。

那段内容是触发器自己的子节点，面板关着也显示，不算面板条目。

里面只做显示，不要放可按的控件。

触发器宽度随内容收缩，交叉轴对齐由父容器决定：在居中的横向工具栏里垂直居中，在默认拉伸的纵向容器里也不会占满整行。

`.trigger_style(style)` 改触发器的样式。`style` 里写了的字段盖在触发器原本的样式上，没写的保持原样：只写一个宽度时，悬停和按下照样变色，打开时的样子、`compact_trigger` 收紧到内容的尺寸、`bare_trigger` 的去底色也都还在。写了圆角（`layout.border_radius` 或逐角的 `layout.paint.border_radii`）时按你写的画，不再用主题的小圆角；写了 `layout.height` 时不再套控件高度档位；写了左右或上下内边距时不再套控件内边距档位，文字触发器的标签也画在你写的内边距里（标签是布局发布的 `TextContent` 部件，横向占触发器减去左右内边距、纵向占整个触发器，测量、整形与绘制读同一个盒子；此前绘制固定按控件档位的内边距，写小的内边距时标签偏右、被挤窄）。只作用于触发器，面板的宽度和内边距仍由 `.width`、`.padding` 决定。`ActionMenu` 同样转发。

```rust
let mut round = NodeStyle::default();
let layout = round.layout_mut();
layout.width = Some(LengthSpec::Px(36.0));
layout.height = Some(LengthSpec::Px(36.0));
layout.border_radius = Some(18.0);
Popover::new().trigger_icon(Icon::Add, "更多").trigger_style(round)
```

## 位置

`.placement` 用 `nana_ui::runtime::PopoverPlacement`：`Top`、`Bottom`、`Left`、`Right`，默认 `Bottom`。

`.alignment` 用 `PopoverAlignment`。

放不下首选一侧、对侧放得下时翻到对侧，再收进视口；若两侧仍超出视口，选空间较大的一侧并将高度限制在可用视口内，框架自动以内部纵向滚动区承接内容（滚轮不会穿透到底层页面滚动，关后重开或整层替换会回到顶部）。

`.viewport_inset(px)` 在收进视口后仍给浮层留出距各边的安全距离；负值和非有限值按 0，默认 0。`ActionMenu` 同样转发。

打开之后页面滚动，弹出层留在原处，直到下一次布局。

表面是 viewport-fixed，默认 `.overlay_mount(OverlayMount::NearestModal)`：当触发器在普通页面或滚动区（包括带 `edge_fade` 的滚动列表）里时，浮层挂到根顶层、完全摆脱中间滚动区与卡片的不透明度、滤镜、混合模式和边缘渐隐，面板的 overflow 也裁不到它；当触发器在模态框（`Dialog` / `ConfirmDialog` / `Drawer`）内部时，浮层挂到最近的那层模态框，只逃逸模态框内部的滚动画布渐隐与容器效果、跟随模态框自身层级并停在更高模态框下方；需要跨出所有模态框时传 `OverlayMount::TopLayer`，需要随直接祖先一起淡出或受滤镜影响时传 `OverlayMount::Inline`。触发器本身留在文档流里，始终按直接祖先合成。

## 关闭

面板因触发器、Escape、点外面或你把 `open` 写成 `false` 而关上时，焦点若还在面板条目上，回到触发器。

`.close_on_escape` 和 `.close_on_outside` 默认都开着。

`.toggle_on_activate(false)` 不让触发器激活去切换 `open`：悬停子菜单触发器的点击可以执行主动作，并收起当前打开的悬停菜单，而不会在指针仍停着时立刻重开。默认 `true`。

面板开着时，触发器（包括 `.trigger(view)` 里带提示的按钮）不显示自己的 Tooltip；别处正在显示的悬停提示也不会先吃掉 Escape，一次按键就关上面板。见 [Tooltip](/components/tooltip#指针和键盘)。

## 尺寸

`.width` 有最小宽度，`.gap` 和 `.padding` 小于 0 时收成 0。

## 锚点

没有「任意节点当锚点」这一路，锚点就是触发器自己。

## 越出窗口

`Popover` 的面板画在触发器所在窗口的客户区里，放不下时翻转并收进视口，不会越过窗口边界。窗口本身比面板小（一条输入栏、贴边小窗）时，改用[锚定弹出窗口](/reference/window#锚定弹出窗口)：面板是一扇辅助顶层窗口，由宿主按显示器工作区翻转、夹取并跟随 owner。

| | `Popover` | 锚定弹出窗口 |
| --- | --- | --- |
| 范围 | 触发器所在窗口的视口 | 整块显示器工作区 |
| 开销 | 同一棵树里的一个节点 | 一扇原生窗口、自己的表面和文档 |
| 开合状态 | 组件自己的 `open` | 应用持有，宿主用 `PopupDismissed` 回报关闭 |
| 焦点 | 面板条目在同一窗口的焦点链里 | 另一扇窗口，可用 `focus_on_show(false)` 不抢焦点 |
| 动画与合成 | 与窗口内容同帧 | 各窗口各自出帧 |
| 平台 | 全部 | Wayland 不能定位，见窗口文档 |

面板在窗口里放得下就用 `Popover`。

## 属性

| 属性 | 类型 | 说明 |
| --- | --- | --- |
| `.trigger` | — | 写可访问名，也是纯文本触发器显示的字。`new()` 的触发文字是空的 |
| `.trigger_icon` | — | `(icon, label)` 画成 28×28 的方形按钮，图标居中，`label` 是可访问名 |
| `.bare_trigger` | — | `true` 去掉静止时的底色和描边。悬停、按下和打开时仍有一层洗色。不传则保持浅底加描边 |
| `.trigger_style` | `Option<NodeStyle>` | 视图上可绑定。盖在触发器原有样式上，只替换写了的字段；悬停、按下和收紧尺寸都保留，写了的圆角按你写的画。默认 `None` |
| `.trigger_icon_size` | `f32` | 图标触发器的字形边长（逻辑像素），让它和旁边按 `IconButton::icon_size` 设过的工具一样大；触发器的盒子不变。默认 `None`，用标准字形大小 |
| `.placement` | `nana_ui::runtime::PopoverPlacement` | `Top`、`Bottom`、`Left`、`Right`，默认 `Bottom`。`new()` 位置在下方 |
| `.alignment` | `PopoverAlignment` | `new()` 对齐居中 |
| `open` | — | 它自己切换。写成 `false` 会关上 |
| `.close_on_escape` | — | 默认开着 |
| `.close_on_outside` | — | 默认开着 |
| `.toggle_on_activate` | `bool` | 触发器激活是否切换 `open`，默认 `true`；`false` 用于点击执行主动作的悬停子菜单触发器 |
| `.bare_surface` | `bool` | `true` 去掉弹出面板自身的外卡底、描边和阴影，保留条目与悬停桥；默认 `false` |
| `.viewport_inset` | `f32` | 浮层收进视口后距视口各边的最小距离；负值、NaN 和无穷按 0，默认 0。`ActionMenu` 同样转发 |
| `.width` | `f32` | 有最小宽度。视图上可绑定 |
| `.gap` | — | 小于 0 时收成 0 |
| `.padding` | — | 小于 0 时收成 0 |
| `.overlay_mount` | `OverlayMount` | 浮层视觉挂载范围：默认 `NearestModal`（页面中挂到根顶层，模态框内挂到最近模态框并避开内部效果）；`TopLayer` 跨出所有模态框；`Inline` 留在祖先链中继承效果 |
| `.hover_open_delay` | `Option<Duration>` | 可选悬停意图延迟（默认 `None`，仅点击打开）；设为 `Some(delay)` 时悬停到达延迟自动打开，并沿用 `HoverCard` 跨缝隙悬停保活，同时保留点击切换与 Escape / 点外面关闭 |
| `.hover_close_delay` | `Duration` | 悬停打开后，指针离开触发器与面板表面的关闭容差时长 |
| `.hover_suppressed` | `bool` | 暂时抑制悬停自动打开（例如拖拽或快速甩鼠期间），不影响点击打开；视图层可用 `.hover_suppressed(..)` 绑定 |
| `.hover_flick_velocity` | `Option<f32>` | 悬停速度阈值（`px/s`）；指针瞬时移动速度超过该阈值时抑制悬停自动打开，避免快速扫过触发误弹 |
| `bare_surface` / `bare_trigger` / `toggle_on_activate` | `bool` | 可选去底面表面、去静息触发器底框以及点击触发器是否切换开关；同样暴露在 `view::popover()` 与 `fields::popover::*` |

## 事件

事件是 `PopoverToggled` 和 `PopoverClosed`。

| 事件 | 载荷 | 说明 |
| --- | --- | --- |
| `PopoverToggled` | — | 这一页的事件 |
| `PopoverClosed` | — | 这一页的事件 |

## 插槽

`.children` 才是面板里的条目。

| 插槽 | 说明 |
| --- | --- |
| `.children` | 面板里的条目 |
| `.trigger(view)` | 对应 `Popover::trigger_content`。触发器自己的子节点，面板关着也显示，不算面板条目。里面只做显示，不要放可按的控件 |

也可以直接使用声明式入口 `nana_ui::runtime::view::popover()` 与 `fields::popover::*` 属性写入器。

## 参见

[总览](/components/) · [控件](/reference/components)
