# ConfirmDialog

`ConfirmDialog` 负责问一次确认。无障碍角色是警报对话框。标题和说明由你给，确认和取消按钮由装配建好，并接上 `ConfirmIntent`。

没有 `<ConfirmDialog>`，也没有 `open()`。

## 工作逻辑

浮层的定位、层叠、关闭和焦点归还统一走 OverlayHost；应用只持有打开状态与业务内容。

```mermaid
flowchart LR
  App["应用 open 状态"] --> Widget["ConfirmDialog"]
  Widget --> Host["OverlayHost"]
  Trigger["触发器 / 关闭请求"] --> Widget
  Host --> Focus["模态栈与焦点归还"]
  Host --> Scene["UiScene 文档顺序"]
  Widget -->|"选择 / 关闭 / 动作"| App
```

## 基本用法

`ConfirmDialog::new(title, message)` 的默认按钮文案是「确认」和「取消」。

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::ConfirmDialog;

view! {
    <Widget
        of={ConfirmDialog::new("删除项目", "删除后不能恢复。")
            .confirm_label("删除")
            .cancel_label("留下")}
    />
}
```

```rust rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::ConfirmDialog;

widget(
    ConfirmDialog::new("删除项目", "删除后不能恢复。")
        .confirm_label("删除")
        .cancel_label("留下"),
)
```

:::

## 按钮文案

`.confirm_label` 和 `.cancel_label` 换成你的话。不设时用框架文案表里的 `dialog.confirm` / `dialog.cancel`，见[框架文案](/reference/framework-strings)。

## 危险

`danger` 为真时（字段，或 `.danger(true)`），确认按钮走危险色，标题也用危险口气：取主题 status 配方里危险的那个语义色。和 [Dialog](/components/dialog#口气与标题图标) 的 `.danger` 是同一个口气。

## 尺寸与关闭

`.size` 用 `nana_ui::DialogSize`：`Compact`、`Default`、`Medium`、`Wide`、`Workspace`，或者 `Width(长度)` / `capped(px, vw)` 给一个自己的宽度，见 [Dialog](/components/dialog#尺寸)。卡片距顶和最高高度归主题的 `DialogRecipe`。

`.close_policy` 决定 Escape 和点外面能不能关。这两种手势和关闭位每次都先在确认框自己身上发 `DialogCloseRequested`；`DialogClosePolicy::requests_only()` 让框架一种都不关，由应用决定，见 [Dialog](/components/dialog#由应用决定开合)。

`.initial_focus` 用 `ModalInitialFocus`，默认落在第一个动作上。

## 装配

`AppContext::assemble_confirm_dialog` 在确认或取消槽还空着的时候建按钮。

你已经用 `set_confirm_slots` 装过槽，它不会覆盖。

手工 `create_component` 放好槽之后要自己调一次，之后写字段不会重新放槽，只让装配建好的按钮跟上文案和忙碌。

## 打开

打开用 `AppContext::activate_overlay(host, dialog)`。

对话框必须是这个 `OverlayHost` 的直接子节点。

关上用 `dismiss_overlay(host)`。

也可以声明：`.open(..)` 写 `true` 就在装配建好按钮后打开，写 `false` 关上；`.model(信号)` 还把宿主做的开合写回信号。见 [Dialog](/components/dialog#声明式开合)。

## 忙碌与正文

`busy` 为真时，确认已经在做：Escape、点外面和关闭位都关不掉它，动作按下没有反应，装配自己建的按钮转成禁用，忙完就放开（它们的 `disabled` 不动：你写的是什么就是什么，忙的时候写的也算；你给的按钮由你禁用），焦点从动作移到对话框上，不会掉到页面里。写回 `false` 就恢复。

标题、说明和忙碌都能在视图里绑定：`.title(..)`、`.message(..)`（`Arc<str>`）和 `.busy(..)`，对应 `fields::confirm_dialog::*`。直接用 `update_component` 写这几个字段，按钮同样跟着变。

次要动作放进 `.secondary`。

正文不止一句话时，用 `.body` 放你的内容，装配不会拿默认正文换掉它。

## 属性

| 属性 | 类型 | 说明 |
| --- | --- | --- |
| `ConfirmDialog::new(title, message)` | — | 默认按钮文案是「确认」和「取消」 |
| `.confirm_label` | — | 换成你的话 |
| `.cancel_label` | — | 换成你的话 |
| `danger` / `.danger` | `bool` | 为真时，确认按钮走危险色，标题用危险口气 |
| `.size` | `nana_ui::DialogSize` | `Compact`、`Default`、`Medium`、`Wide`、`Workspace`，或 `Width(长度)` / `capped(px, vw)` |
| `.close_policy` | — | 决定 Escape 和点外面能不能关 |
| `.initial_focus` | `ModalInitialFocus` | 默认落在第一个动作上 |
| `.title` / `.message` | `Arc<str>` | 视图上可绑定：标题（也是可访问名）和说明 |
| `.busy` | `bool` | 视图上可绑定：为真时关不掉、动作不接收按下，见[忙碌与正文](#忙碌与正文) |
| `set_confirm_slots` | — | 你已经用它装过槽时，`assemble_confirm_dialog` 不会覆盖 |

## 事件

| 事件 | 载荷 | 说明 |
| --- | --- | --- |
| `ConfirmIntent` | — | 确认和取消按钮由装配建好，并接上 `ConfirmIntent` |
| `DialogToggled` | `open` | 宿主打开或关上了它。应用自己写 `open` 不发 |

## 插槽

视图上的槽是 `.title_icon`、`.body`、`.footer`、`.close_action`、`.cancel`、`.secondary`、`.confirm`。

这是 `slot_assembler`：视图提交时会跑。

| 插槽 | 说明 |
| --- | --- |
| `.title_icon` | 标题前的图标，排法见 [Dialog](/components/dialog#口气与标题图标) |
| `.body` | 正文不止一句话时放你的内容，装配不会拿默认正文换掉它 |
| `.footer` | 动作行左端的内容，比如「不再询问」开关。高一个按钮，宽到最左边的按钮前留出 `action_gap` 为止；不加高卡片，也不挪按钮。Tab 顺序在按钮之前，打开时焦点仍落在第一个动作上 |
| `.close_action` | 视图上的槽 |
| `.cancel` | 视图上的槽。确认或取消槽还空着的时候，装配才建按钮 |
| `.secondary` | 次要动作放进 `.secondary` |
| `.confirm` | 视图上的槽。确认或取消槽还空着的时候，装配才建按钮 |

## 参见

[总览](/components/) · [控件](/reference/components)
