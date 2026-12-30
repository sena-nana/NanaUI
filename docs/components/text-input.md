# TextInput

一行文本。初始值走 `value`，不是构造参数。多行用 [TextArea](/components/text-area)。

模板里的标签是 `<TextInput>`。

## 工作逻辑

控件把输入翻译成稳定的值或动作事件；是否接受、保存和回写绑定值由应用决定。

```mermaid
flowchart LR
  App["应用状态"] -->|"value / model / enabled"| Widget["TextInput"]
  Input["指针 / 键盘 / IME"] -->|"命中后输入"| Widget
  Widget -->|"类型化事件"| Handler["应用处理器"]
  Handler -->|"写回状态"| App
  Widget -->|"节点与绘制"| Frame["UiWorld → 布局 / 命中 / UiScene"]
```

## 基本用法

:::api

```rust view
use nana_ui::runtime::view;

view! {
    <TextInput placeholder="新任务" v-model={draft} />
}
```

```rust rust
use nana_ui::runtime::view::text_input;

text_input().placeholder("新任务").model(draft)
```

:::

`v-model={draft}` 展开成 `.model(draft)`。`draft` 是 `Signal<String>` 时，输入写回这一个信号，读它的文本会一起更新。

## 提交

回车提交用 `on:TextSubmitted={|event: &TextSubmitted| …}`。函数写法是 `.on_submit(|event: &TextSubmitted| …)`。

`on_input` 的类型是 `TextChanged`，处理器接收事件引用。`model` 绑定 `value`，输入时发出 `TextChanged`。

## 属性

| 属性 | 类型 | 说明 |
| --- | --- | --- |
| `value` | `String` | 当前文本。`model` 绑定这一字段 |
| `label` | `Option<Arc<str>>` | 可访问名称 |
| `placeholder` | `Arc<str>` | 空着时的提示 |
| `disabled` | `bool` | 不能编辑 |
| `read_only` | `bool` | 只能看、选中和复制，不能改；仍可聚焦 |
| `secure` | `bool` | 密码遮挡，默认关闭，见[密码遮挡](#密码遮挡) |
| `invalid` | `bool` | 值不对，描 Danger 框；在设置行里，原因写在行的 `error` |
| `character_counter` | `Option<usize>` | 在框内右侧显示已提交字数与上限，默认关闭 |

## 对齐

单行时，比框短的文字按样式的 `text-align` 放：默认靠起始边，`End` 靠末端，`Center` 居中，`Left` / `Right` 按物理方向；光标、选区与点击随之一致。比框长的文字不受影响，照旧滚动。多行编辑器不看它。

## 密码遮挡

`secure` 相当于 `<input type="password">`：每个字素簇（一个汉字、一个组合 emoji）画成一个圆点 `•`，输入法预编辑也一样。
它可以跟着信号随时切换，配「显示密码」的按钮；切换不改变值、选区和焦点。

:::api

```rust view
use nana_ui::runtime::view;

let shown = signal(false);
view! {
    <TextInput label="密码" secure={!shown.get()} v-model={password} />
    <Button @activate={shown.update(|on| *on = !*on)}>"显示密码"</Button>
}
```

```rust rust
use nana_ui::runtime::view::{button, text_input};

let shown = signal(false);
(
    text_input().label("密码").secure(move || !shown.get()).model(password),
    button("显示密码").on_activate(move || shown.update(|on| *on = !*on)),
)
```

:::

组件写法是 `TextInput::new("").secure(true)`。打开时：

- `value`、`TextChanged`、`TextSubmitted` 和撤销照旧是真实文本；光标、选区、点击和拖选按圆点计算，再对应回真实文本。
- 复制和剪切什么也不做，剪贴板保持原样；粘贴照常。
- 整段当作一个词：按词移动、按词删除和双击不会停在词边界上。
- 无障碍树报告为密码框，不带文本；输入法收到密码用途，也拿不到光标周围的文字。
- 场景数据和 `TextInput` 的 `Debug` 输出里没有原文。`TextChanged` 等事件带着真实文本，应用不要把它们写进日志。

## 字数计数

Rust 组件用 `TextInput::new("").character_counter(40)`；视图用
`text_input().character_counter(Some(40))` 或 `<TextInput character_counter={Some(40)} />`。
语义属性是 `character-counter="40"`。

计数按 `chars().count()`（Unicode 标量）统计，包括空格，排除输入法尚未提交的预编辑文字。
空值显示 `0/40`，超过上限时计数使用危险色。组合 emoji 的多个标量分别计数。
计数区保留在输入框内部右侧；正文、占位文字、光标、选区及预编辑文字的滚动、裁剪与命中共享剩余编辑区域。

这是显示能力。它允许继续输入、粘贴和提交；应用负责业务发送门控。
`max_length` 是独立的 UTF-16 编辑硬上限；两者可同时使用。

## 事件

| 事件 | 载荷 | 说明 |
| --- | --- | --- |
| `on_input` | `&TextChanged` | 输入时。`model` 也会在这时写回 `value` |
| `on_submit`，模板 `on:TextSubmitted` | `&TextSubmitted` | 回车提交 |

## 插槽

没有插槽。

## 参见

[总览](/components/) · [控件](/reference/components)
