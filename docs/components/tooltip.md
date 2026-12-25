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
