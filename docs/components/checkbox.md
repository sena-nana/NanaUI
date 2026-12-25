# Checkbox

`checkbox(label)` 创建一个复选框。`label` 是构造参数，没有另写 `accessible_name` 时也是可访问名称。模板里的标签是 `<Checkbox>`。

## 工作逻辑

控件把输入翻译成稳定的值或动作事件；是否接受、保存和回写绑定值由应用决定。

```mermaid
flowchart LR
  App["应用状态"] -->|"value / model / enabled"| Widget["Checkbox"]
  Input["指针 / 键盘 / IME"] -->|"命中后输入"| Widget
  Widget -->|"类型化事件"| Handler["应用处理器"]
  Handler -->|"写回状态"| App
  Widget -->|"节点与绘制"| Frame["UiWorld → 布局 / 命中 / UiScene"]
```

## 基本用法

子文本和 `label` 都写成这一个字段。

:::api

```rust view
use nana_ui::runtime::view;

view! {
    <Checkbox disabled={locked} v-model={done}>"完成"</Checkbox>
}
```

```rust rust
use nana_ui::runtime::view::checkbox;

checkbox("完成").disabled(locked).model(done)
```

:::

`v-model={done}` 展开成 `.model(done)`。`done` 是 `Signal<bool>`。用户点下去，控件自己翻 `checked`，再发 `ToggleChanged`。应用不用把勾回写一遍才能看见。`model` 用 `event.checked` 写回这一个信号。

## 监听

要自己听这次变化，用 `.on_change(|event: &ToggleChanged| …)`。模板里写成 `on:ToggleChanged={|event: &ToggleChanged| …}`。`@change={save}` 在 `save` 已经是函数时原样传入，参数必须是 `&ToggleChanged`。其它表达式展开成 `move |_| { … }`，事件被忽略。三个参数的 `on:ToggleChanged={|checkbox, event, cx| …}` 展开成 `.on_cx`。

`ToggleChanged` 只有 `checked`，就是拨动之后的值，不是拨动前的值。

## 否决

要否决这次勾选，在处理函数里把你要的状态写回去。重复写入当前已有的值不会多一次提交。

## 只绑 checked

只绑 `.checked(done)` 时，信号负责显示。用户拨动改的是控件自己的 `checked`，信号不变；信号下次再写，会把控件盖回信号里的值。要让信号跟着走，用 `model`。

## 禁用

`disabled` 为真时不接收指针，也不可聚焦。

`checked` 和 `disabled` 可以是常量、信号或闭包。闭包在信号变化时重算。构造视图时调用 `.get()`，得到的是当时的常量。

## 无障碍

无障碍角色是 Checkbox，名字默认是 `label`。

勾选框旁边已经有内容、不该再画一遍文字时，`label` 留空，用 `accessible_name` 说明它勾选的是什么。它只读给辅助技术，不绘制，也不占宽度；`None` 或空字符串时仍读 `label`。

## 布局

指示框在前，标签在后，中间隔一档 `indicator_gap`，标签占去余下的宽度；没有标签时不留这段间隔。两者是布局发布的部件（指示框 `LeadingContent`、标签 `TextContent`），尺寸、换行宽度、绘制位置和文字片段都从这一份来，所以没写宽度的 Checkbox 正好是指示框、间隔和标签文字那么宽，标签折行时按标签自己的宽度折。勾选和悬停只改绘制，不重新布局。从右到左的方向下指示框仍在左侧。

## 混合态

混合态在组件 `Checkbox` 的 `indeterminate` 上，绘制和无障碍都优先于 `checked`。`invalid` 把边画成危险色，`size` 改尺寸。这两项和混合态都不在字段表里。

父级下面只选中了一部分时，用组件上的 `indeterminate`，不要用 `checked` 假装半选。

## 属性

字段是 `label: String`、`accessible_name: Option<Arc<str>>`、`checked: bool`、`disabled: bool`。事件是 `on_change`，类型为 `ToggleChanged`。处理器接收 `&ToggleChanged`。`model` 绑定 `checked`。

| 属性 | 类型 | 说明 |
| --- | --- | --- |
| `label` | `String` | 构造参数，默认也是可访问名称。子文本写入同一字段 |
| `accessible_name` | `Option<Arc<str>>` | 代替 `label` 读出的名称，不绘制。用于没有可见文字的勾选框 |
| `checked` | `bool` | `model` 绑定这一字段。可以是常量、信号或闭包。只绑 `.checked(done)` 时，信号负责显示，用户拨动不改信号 |
| `disabled` | `bool` | 为真时不接收指针，也不可聚焦。可以是常量、信号或闭包 |
| `indeterminate` | — | 在组件 `Checkbox` 上，不在字段表里。绘制和无障碍都优先于 `checked`。父级下面只选中了一部分时用它，不要用 `checked` 假装半选 |
| `invalid` | — | 把边画成危险色。不在字段表里 |
| `size` | — | 改尺寸。不在字段表里 |

## 事件

| 事件 | 载荷 | 说明 |
| --- | --- | --- |
| `on_change`，模板 `on:ToggleChanged` 或 `@change` | `&ToggleChanged` | 类型是 `ToggleChanged`。只有 `checked`，就是拨动之后的值，不是拨动前的值。函数原样传入，参数必须是 `&ToggleChanged`。其它表达式会忽略事件。`model` 用 `event.checked` 写回信号 |
| `.on_cx`，模板里三个参数的 `on:ToggleChanged` | `checkbox`、`event`、`cx` | `on:ToggleChanged={|checkbox, event, cx| …}` 展开成 `.on_cx` |

## 插槽

| 插槽 | 说明 |
| --- | --- |
| 无 | 子文本和 `label` 都写成这一个字段 |

## 参见

[总览](/components/) · [控件](/reference/components)
