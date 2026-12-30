# ActionMenu

`ActionMenu` 是绑在触发器上的动作菜单。它里面是一个 `Popover`，对齐改成起始边，宽度、间距和内边距用菜单自己的默认值。开关跟 popover 一样，写在 `open` 上，由控件自己切换。

控件表里没有 `<ActionMenu>`：模板里的控件是叶子，菜单的条目却是它的子节点。条目 `<ActionMenuItem>` 在控件表里（`label`、`accessible_name`、`leading_image`、`disabled`、`danger`、`active`、`checked`、`keep_open`，`@activate`）。Rust 写法有 `action_menu(label)`，触发器文字、可访问名和开关是 `fields::action_menu` 的 `label`、`accessible_name`、`open`；`label` 写成空字符串时菜单关上，触发器也不显示。

## 工作逻辑

浮层的定位、层叠、关闭和焦点归还统一走 OverlayHost；应用只持有打开状态与业务内容。

```mermaid
flowchart LR
  App["应用 open 状态"] --> Widget["ActionMenu"]
  Widget --> Host["OverlayHost"]
  Trigger["触发器 / 关闭请求"] --> Widget
  Host --> Focus["模态栈与焦点归还"]
  Host --> Scene["UiScene 文档顺序"]
  Widget -->|"选择 / 关闭 / 动作"| App
```

## 基本用法

`ActionMenu::new()` 没有标题参数。文本触发器用 `ActionMenu::trigger`，图标用 `trigger_icon`。视图上，条目用 `.children` 放进菜单。

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::{ActionMenu, ActionMenuItem};

view! {
    <Widget of={ActionMenu::new().trigger("文件")}>
        <Widget of={ActionMenuItem::new("保存")} />
        <Widget of={ActionMenuItem::new("删除").danger(true)} />
    </Widget>
}
```

```rust rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::{ActionMenu, ActionMenuItem};

widget(ActionMenu::new().trigger("文件")).children((
    widget(ActionMenuItem::new("保存")),
    widget(ActionMenuItem::new("删除").danger(true)),
))
```

:::

## 条目随数据变

条目可以来自带 key 的列表：`.children(..)` 里放 `each(..)`（或 `Store` 的 `keyed(..).each(..)`、`when(..)`），和固定的条目放在一起。条目数没有上限，行增删时已有的条目不重建。

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::ActionMenu;

view! {
    <Widget of={ActionMenu::new().trigger("预设")}>
        <ActionMenuItem v-for={p in presets} key={p.id} @activate={apply(p.id)}>{p.name.clone()}</ActionMenuItem>
        <ActionMenuItem @activate={manage()}>"管理预设…"</ActionMenuItem>
    </Widget>
}
```

```rust rust
use nana_ui::runtime::view::{action_menu, action_menu_item, each};

action_menu("预设").children((
    each(presets, |p| p.id, |p| action_menu_item(p.name.clone()).on_activate(move || apply(p.id))),
    action_menu_item("管理预设…").on_activate(manage),
))
```

:::

- 列表的那一列算一组条目：组里的条目和菜单自己的条目同样间距，空的列表不占位置，也不多出间距。
- 激活、禁用、可访问名都是条目自己的：行里用绑定（`.disabled(..)`、`.accessible_name(..)`）跟着数据变，不靠重建。
- 打开时，方向键上下、Home、End 在可用的条目之间移动焦点（跳过禁用和隐藏的，两头循环），焦点在触发器上时也一样；Tab 照常。行在打开时插进来，焦点留在原来的条目上；有焦点的条目被删掉，焦点落到接替它位置的条目（没有了就是最后一条，再没有就回到触发器）。`AppContext::action_menu_items(menu)` 按顺序给出菜单的全部条目。

## 触发器

`.trigger(text)` 是文本触发器。

`.trigger_icon(icon, label)` 是 28×28 的图标按钮，可访问名用 `label`。

视图上的 `.trigger(view)` 和 popover 一样，只做显示，里面不要放可按的控件。

## 条目

条目是 `ActionMenuItem::new(label)`。若条目对应 `ActionRegistry` 中的已登记动作，可用 `ActionRegistry::action_menu_item(&id, &context, Some(&keymap))` 直接生成带动态标签、禁用状态与快捷键提示的 `ActionMenuItem`。

`.hint` 是一行补充，空字符串会被丢掉。`.hint_fill(role)` 把它画成标签：行末一个该颜色角色的灰底胶囊。

`.leading` 放一个图标。

`.leading_image(slot)` 在图标的位置放一张圆图，画的是宿主纹理槽 `slot`，和同一个槽的 [Avatar](/components/avatar) 一样（Cover，裁成圆，场景里是同一个 `nana.host-texture` 资源，名字就是槽名）。两个都写时图优先。边长是这一行文字的行高，比图标大一档，行不变高；没有图的条目照旧排。空槽画 Subtle 占位圆，标签位置不变；缺槽拒绝帧的约定和 Avatar 一样。图只作装饰，读屏只读标签。视图里绑 `.leading_image(..)`（`Option<TextureSlotName>`，字段 `fields::action_menu_item::leading_image`）。

`.danger(true)` 走危险色。

`.disabled` 禁掉这一项。

`.active` 标出当前项。

`.checked(..)` 把条目变成一个开关：前面留一格，`true` 打勾，`false` 空着，读屏报成勾选项。它写的是 `mark`，和 `.mark(MenuItemMark::Radio(..))` 只取后写的那个。

`.keep_open(true)` 的条目激活后菜单不关，用在连着勾几项、或在原位换成下一层条目时。

## 子菜单

`ActionMenu::submenu(icon, label)` 是一行会在旁边展开的菜单：把它和条目一起放进 `ActionMenu` 或 `AnchoredActionMenu`，它的子节点就是下一层的条目，可以一层套一层。

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::{ActionMenu, ActionMenuItem};

view! {
    <Widget of={ActionMenu::new().trigger("编辑")}>
        <Widget of={ActionMenuItem::new("复制")} />
        <Widget of={ActionMenu::submenu(None, "移动到")}>
            <Widget of={ActionMenuItem::new("收件箱")} />
            <Widget of={ActionMenuItem::new("归档")} />
        </Widget>
    </Widget>
}
```

```rust rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::{ActionMenu, ActionMenuItem};

widget(ActionMenu::new().trigger("编辑")).children((
    widget(ActionMenuItem::new("复制")),
    widget(ActionMenu::submenu(None, "移动到")).children((
        widget(ActionMenuItem::new("收件箱")),
        widget(ActionMenuItem::new("归档")),
    )),
))
```

:::

- 这一行照条目的样子画，行末带一个箭头，展开时保持悬停底色。下一层的第一条和它对齐，右边放不下时翻到左边，宽度随内容。
- 指针停在这一行就展开，移到同一个菜单的另一行就收起。斜着往展开的那一层移动时，路过的行先不接管；停在半路超过 300 毫秒，指针下的那一行才接管。点这一行只展开，不会收起。
- 焦点在这一行时，右方向键、Enter、空格展开并把焦点放到第一条；在下一层里，左方向键和 Escape 只收起这一层，焦点回到这一行。
- 在任何一层选了条目，所有层一起收起。`.disabled(true)` 的子菜单不展开，方向键跳过它。
- 读屏软件看到的是「菜单项 → 同名菜单 → 菜单项」：展开的那一层是一个菜单，名字就是这一行的文案。

## 位置

`.placement` 和 `.width` 传给内部的 popover。`.fit_content(true)` 让菜单和最宽的一条一样宽（图标、标签、行末补充和勾选列都算上），不小于菜单的最小宽度，不超过窗口，这时 `.width` 不起作用；子菜单默认就是这样。

菜单表面和 popover 一样钉在触发器显示出来的位置上，靠近视口边缘时翻面再收进去；条目过多超出可用视口时取空间更大的一侧并限高，由框架持有的内部纵向滚动区承接，方向键与 Home/End 会自动把焦点项滚入视野，滚轮触底也不穿透背景页面，切子菜单整批换项回顶而原位开关保持位置。

打开后滚动页面，表面留在原处，直到下一次布局。

## 开关

`.open` 直接写出开关。

点触发器、Escape、点外面，或把 `open` 写成 `false`，都会关上；焦点还在条目上时回到触发器。

## 属性

| 属性 | 类型 | 说明 |
| --- | --- | --- |
| `ActionMenu::new()` | — | 没有标题参数 |
| `.trigger(text)` | — | 文本触发器 |
| `.trigger_icon(icon, label)` | — | 28×28 的图标按钮，可访问名用 `label` |
| 视图上的 `.trigger(view)` | — | 和 popover 一样，只做显示，里面不要放可按的控件 |
| `.placement` | — | 传给内部的 popover |
| `.width` | — | 传给内部的 popover |
| `.fit_content` | `bool` | 传给内部的 popover：宽度随最宽的条目，默认关 |
| `ActionMenu::submenu(icon, label)` | — | 放在另一个菜单里、在旁边展开的一层 |
| `.trigger_style` | `NodeStyle` | 传给内部的 popover：盖在触发器原有样式上，只替换写了的字段，见 [Popover](/components/popover#触发器) |
| `.trigger_icon_size` | `f32` | 传给内部的 popover：图标触发器的字形边长，触发器的盒子不变 |
| `.overlay_mount` | `OverlayMount` | 传给内部的 popover，选择浮层视觉挂载范围 |
| `.viewport_inset` | `f32` | 传给内部的 popover，收进视口后距视口各边的最小距离 |
| `.disabled` | `bool` | 触发器不接收输入。视图上可绑定；禁用时开着的菜单会关上，禁用期间写 `open` 不会打开 |
| `.open` | — | 直接写出开关。开关跟 popover 一样，由控件自己切换 |
| `ActionMenuItem::new(label)` | — | 条目 |
| `.hint` | — | 一行补充，空字符串会被丢掉 |
| `.hint_fill` | `SemanticColorRole` | 把 `.hint` 画成该颜色的灰底标签 |
| `.leading` | — | 放一个图标 |
| `.leading_image(slot)` | `Option<TextureSlotName>` | 图标位置的圆图，画宿主纹理槽；和 `.leading` 都写时图优先 |
| `.danger` | — | `.danger(true)` 走危险色 |
| `.disabled` | — | 禁掉这一项 |
| `.active` | — | 标出当前项 |
| `.checked` | `bool` | 条目是一个开关，`true` 打勾。视图上可绑定，写的是 `mark` |
| `.keep_open` | `bool` | 激活后菜单不关，默认 `false`。视图上可绑定 |

## 事件

| 事件 | 载荷 | 说明 |
| --- | --- | --- |
| 无 | 无 | 点触发器、Escape、点外面，或把 `open` 写成 `false`，都会关上；焦点还在条目上时回到触发器 |

## 插槽

| 插槽 | 说明 |
| --- | --- |
| 无 | 视图上，条目用 `.children` 放进菜单 |

## 参见

[总览](/components/) · [控件](/reference/components)
