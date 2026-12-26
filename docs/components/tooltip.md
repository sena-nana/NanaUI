# Tooltip

`Tooltip` 是一小块跟随指针或锚在触发器旁的说明。无障碍角色是 tooltip，标签就是它显示的文字。

## 工作逻辑

控件投影应用数据、宿主纹理或主题；领域状态仍由应用持有，交互事件只表达用户意图。

```mermaid
flowchart LR
  Data["应用数据 / 宿主纹理"] --> Widget["Tooltip"]
  Theme["主题令牌"] --> Widget
  Widget --> Node["UiWorld 节点"] --> Scene["UiScene"]
  Widget -->|"动作或请求"| App["应用决定是否处理"]
```

## 基本用法

`Tooltip::new(label)` 使用 `nana_ui::TooltipConfig` 的默认值：位置 `FollowCursor`，延迟 350 毫秒，最大宽度 280。`Tooltip::with_config(label, config)` 换一套配置。

控件表里没有 `<Tooltip>`。

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::Tooltip;
use nana_ui::{TooltipConfig, TooltipPlacement};

view! {
    <Widget
        of={Tooltip::with_config(
            "保存当前文件",
            TooltipConfig {
                placement: TooltipPlacement::Top,
                ..TooltipConfig::default()
            },
        )}
    />
}
```

```rust rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::Tooltip;
use nana_ui::{TooltipConfig, TooltipPlacement};

widget(Tooltip::with_config(
    "保存当前文件",
    TooltipConfig {
        placement: TooltipPlacement::Top,
        ..TooltipConfig::default()
    },
))
```

:::

`IconButton::with_tooltip` 用这份默认配置给按钮挂提示。你要改延迟或最大宽度时，自己构造 `TooltipConfig`，再交给会显示它的控件。

图表内部用的也是普通 tooltip 节点，离开、卸载或停放之后会关上。

## 位置和表面

`placement` 还可以是 `Top`、`Right`、`Bottom`、`Left`。方向性的位置锚在触发器上，首选的一侧放不下时才翻到对侧。

`FollowCursor` 放在指针上方，上方放不下时放到下方，再收进视口。上下都放不下时（工具栏那么高的窗口）改放到指针左侧，左侧放不下放右侧，不盖住指针。

`gap`、`viewport_padding`、`max_width` 控制间距、视口留白和最大宽度。表面是固定定位，背景 `Surface`，边框 `BorderSoft`，字号和内边距来自 `TooltipConfig` 的常量。

`.style` 整份替换节点样式；依赖别的属性的构造要写在它后面。

## 指针和键盘

提示不接收指针：命中测试穿过它，落到它下面的节点上。收进小窗口后它可能盖住自己的触发器，悬停仍然算在触发器上，提示不会忽隐忽现。`.style` 换掉样式后也一样，`pointer_events` 会被写回 `None`。

触发器打开的表面还开着时，触发器的提示不显示。触发器指画在 `Popover` 或 `ActionMenu` 的 `.trigger(view)` 里的内容，例如一枚带提示的 `IconButton`。表面打开时正在显示或还在等延迟的提示一并收起；表面关上后，指针再次进入才重新计时。面板里的条目不受影响。按压钉住的提示（设置行的帮助按钮）不受影响。

Escape 收起正在显示的提示。跟随悬停出现的提示不留下这次按键：同一次按键继续交给它下面的浮层、打开的 `Popover`，再到编辑器和应用自己的按键处理。按压钉住的提示由 Escape 关闭，并消费这次按键。

按压钉住的提示也随在别处的按下（目标和提示本身之外）和对其所在滚动容器的滚动收起；对目标的按下交给目标自己切换。

## 被截断的文字

`ListItem`、`SidebarRow` 和 `Button` 的单行文字放不下时，控件自己用提示给出全文，不用应用配置。这条规则由画出来的文字决定：控件画的和它里面不接指针的子节点画的单行文字，被省略的、整段没画出来的都算；全部放得下时不出提示。其他控件的 `WidgetVisual::role()` 带上 `VisualRole::TELLS_CUT_TEXT` 就有同样的行为。

- 应用给了提示时，先是应用的文字，再逐行补上它没提到的全文，配置用应用的。没给时用默认配置，延迟 350 毫秒。
- 禁用和只读、不接指针的控件也这样提示。提示只看指针下面有没有这样的控件，点击、滚动、拖动、光标和悬停仍归它下面的节点。禁用时应用自己的提示照旧不显示，只给全文和[不可用的原因](#不可用的原因)。`pointer-events: none` 和 `inert` 的内容没有提示。
- 键盘焦点显示在控件上时同样在延迟之后出现，放在控件上方，不盖住它；焦点离开或按 Escape 收起。没有文字被截断时，应用给的提示仍只随指针出现。
- 禁用的控件不获得焦点，读屏从无障碍名读到全文。
- 触屏没有对应的手势。

同一时间只有一个：指针移到另一个控件时，焦点那边的提示收起。

## 不可用的原因

控件禁用时，用 `.disabled_reason(...)` 说明为什么。写在控件上，或写在装着这些控件的容器上：

:::api

```rust view
view! {
    <Column disabled_reason="由管理员统一设置">
        <Text>"自动更新"</Text>
        <Switch label="自动更新" disabled=true checked=true />
    </Column>
}
```

```rust rust
column()
    .children((
        text("自动更新"),
        switch("自动更新").disabled(true).checked(true),
    ))
    .disabled_reason("由管理员统一设置")
```

:::

- 指针停在它里面、下面没有可用控件的地方时，提示给出原因：禁用的控件上，行的名称和说明上都算。可用的控件上不提示。
- 原因可以绑定，和禁用条件写在一起；空文字等于没有原因。提示正显示时原因变了，文字跟着变；没有原因了，提示收起。
- 控件和几层容器都给了原因时，用离控件最近的。同时有被截断的文字时，先是原因，再是全文。
- 它只说明，不会禁用控件。点击、滚动和悬停仍归下面的节点，和被截断的文字一样。
- 读屏在每个禁用控件的描述后面读到它。触屏没有对应的手势。

## 属性

| 属性 | 类型 | 说明 |
| --- | --- | --- |
| `label` | — | `Tooltip::new` 或 `with_config` 的文字，也是无障碍标签 |
| `placement` | — | 默认 `FollowCursor`。还可以是 `Top`、`Right`、`Bottom`、`Left` |
| `gap` | — | 间距 |
| `viewport_padding` | — | 视口留白 |
| `max_width` | — | 最大宽度。`Tooltip::new` 的默认是 280 |
| 延迟 | — | `Tooltip::new` 的默认是 350 毫秒 |
| `.style` | — | 整份替换节点样式。依赖别的属性的构造要写在它后面。`pointer_events` 始终是 `None` |

## 事件

没有事件。

## 插槽

没有插槽。显示的文字就是 `label`。

## 参见

[总览](/components/) · [控件](/reference/components)
