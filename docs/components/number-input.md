# NumberInput

`number_input()` 创建一个数字输入。它没有构造参数，内部从 `NumberInput::new(0.0)` 起。

模板里的标签是 `<NumberInput>`。

## 工作逻辑

控件把输入翻译成稳定的值或动作事件；是否接受、保存和回写绑定值由应用决定。

```mermaid
flowchart LR
  App["应用状态"] -->|"value / model / enabled"| Widget["NumberInput"]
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
    <NumberInput label="数量" placeholder="0" v-model={count} />
}
```

```rust rust
use nana_ui::runtime::view::number_input;

number_input().label("数量").placeholder("0").model(count)
```

:::

`v-model={count}` 展开成 `.model(count)`。`count` 是 `Signal<f64>`。

## 草稿

已提交的数在 `value`。用户键入时只改草稿，不改 `value`。回车或失焦才解析。解析不了就回到上次提交的值，不另编一个数。步进和方向键优先用能解析的草稿，半截草稿解析不了就从已提交值走。到了边界、一步也动不了时，什么都不改。

从未聚焦状态点击框内文字区（不落在步进按钮上）或按 Tab 进入时默认全选当前文本，方便直接输入替换；已经聚焦时再次点击按位置落光标，点在步进按钮上直接步进、不全选。

## 横向拖动

拖动改值默认开启。未聚焦时可在除步进按钮外的地方按下：移动超过 2 px 后横向拖动会按数值步长改值，未移动就松开仍只聚焦并全选文字；已聚焦时从单位处按下拖动，在文本上拖动仍保持选字。默认每像素一步，但短区间会放缓到约 150 px 走完；`drag_rate(per_pixel)` 可指定每像素变化量，Ctrl/Cmd 精细 10 倍、Shift 粗糙 10 倍。拖动期间只发 `NumberScrubbing` 预览，松手才发一次 `NumberChanged`；Escape 或丢失指针会恢复起始值且不提交，应用在拖动中回写 `assign` 也不会把字段从指针下拽走。`.scrub(false)` 关闭横向拖动。`.steppers(false)` 隐藏指针步进按钮，键盘和箭头步进不受影响。

## 写入

`assign` 把应用给的数夹进范围。离散模式再对齐精度和步进。写进去的结果和当前一样时，不替换文本。

## 范围、步进和精度

范围、步进和精度在组件 `NumberInput` 上：`range`、`minimum`、`maximum`、`step`、`precision`。不在字段表里。`NumberInput::continuous` 只夹紧，不对齐网格；那种模式下 `step` 只决定箭头和步进的增量。

连续模式用 `NumberInput::continuous(value)` 而不是 `number_input()`。那种字段的文本取最短的、能往返的写法，`precision` 不会把小数吃掉。

## 单位

`.unit("ms")` 把单位画在数字后面、步进按钮前面：Muted 色，与数字同字号。单位不是文本的一部分，键入、解析和提交的值都看不到它；文字区在单位前留一段空隙就停下，长数字不会压到单位底下。读屏在值之后读出单位（`description`）。

单位跟着语言变时，在视图里绑定 `unit`。标签不再在括号里写单位。

## 对齐

数字默认靠起始边。样式的 `text-align`（`layout.text_align`）决定比框短的数字放在哪：`End` 靠末端（从左往右书写时是右边），`Center` 居中，`Left` / `Right` 按物理方向。光标、选区和点击都在同一处，不必另外换算。比框长的数字不受影响，照旧从起始边显示、聚焦时跟着光标滚动，和 CSS 一样。[TextInput](/components/text-input) 单行时同样。

## 只读

`read_only` 不接受输入。`disabled` 同样不接受。步进按钮是这颗控件自己画的，不是外面再放两个按钮。

## 属性

字段是 `value: f64`、`label: Option<Arc<str>>`、`placeholder: Arc<str>`、`unit: Option<Arc<str>>`、`disabled: bool`、`read_only: bool`、`invalid: bool`。`value` 的写入是 `assign`，不是直接改字段。`model` 绑定 `value`，取 `event.value`。

| 属性 | 类型 | 说明 |
| --- | --- | --- |
| `value` | `f64` | 已提交的数。写入是 `assign`，不是直接改字段。`model` 绑定这一字段，取 `event.value` |
| `label` | `Option<Arc<str>>` | 字段 |
| `placeholder` | `Arc<str>` | 字段 |
| `unit` | `Option<Arc<str>>` | 画在数字后面的单位，见上文「单位」 |
| `disabled` | `bool` | 不接受输入 |
| `read_only` | `bool` | 不接受输入 |
| `invalid` | `bool` | 值不对，描 Danger 框；原因写在所在行的 `error` |

## 事件

变更事件是 `on_change`，类型为 `NumberChanged`。确认事件是 `on_submit`（`NumberSubmitted`），Esc 取消编辑发出 `NumberCancelled`。处理器分别接收 `&NumberChanged`、`&NumberSubmitted`、`&NumberCancelled`。

`.on_change(|event: &NumberChanged| …)` 在提交后的值变了才发生。模板里是 `on:NumberChanged={|event: &NumberChanged| …}`。键入过程没有单独的 `on_input`。

`.on_submit(|event: &NumberSubmitted| …)` 在可编辑字段按回车确认（非输入法预编辑）后发出，不论提交后的值是否变化，方便应用在确认后收起编辑态或清除焦点；按 Esc 撤回草稿后发出 `NumberCancelled`（同样忽略输入法预编辑）。

`@change={save}` 在 `save` 是函数时原样传入，参数必须是 `&NumberChanged`。其它表达式展开成 `move |_| { … }`，事件被忽略。

| 事件 | 载荷 | 说明 |
| --- | --- | --- |
| `on_change`，模板 `on:NumberChanged` 或 `@change` | `&NumberChanged` | 提交后的值变了才发生。键入过程没有单独的 `on_input`。函数原样传入，参数必须是 `&NumberChanged`；其它表达式忽略事件 |
| `on_submit`，模板 `on:NumberSubmitted` | `&NumberSubmitted` | 可编辑字段按回车确认（非输入法预编辑）后发出；即使数值未变也会触发，并在回调清除焦点后同步控件样式 |
| `on::<NumberCancelled>` | `&NumberCancelled` | 可编辑字段按 Esc 取消并恢复草稿（非输入法预编辑）后发出；即使草稿本未改变也会触发 |

## 插槽

| 插槽 | 说明 |
| --- | --- |
| 无 | 无 |

## 参见

[总览](/components/) · [控件](/reference/components)
