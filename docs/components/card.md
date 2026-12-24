# Card

`Card` 是一块不接交互的表面。动作放在它里面的控件上，卡片自己不充当按钮。

控件表里没有 `<Card>`。

## 工作逻辑

控件投影应用数据、宿主纹理或主题；领域状态仍由应用持有，交互事件只表达用户意图。

```mermaid
flowchart LR
  Data["应用数据 / 宿主纹理"] --> Widget["Card"]
  Theme["主题令牌"] --> Widget
  Widget --> Node["UiWorld 节点"] --> Scene["UiScene"]
  Widget -->|"动作或请求"| App["应用决定是否处理"]
```

## 基本用法

`Card::new()` 的种类是 `nana_ui::CardKind::Surface`。

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::Card;
use nana_ui::CardKind;

view! {
    <Widget of={Card::new().title("工程").kind(CardKind::Outlined)}>
        <Text>"main.rs"</Text>
    </Widget>
}
```

```rust rust
use nana_ui::runtime::view::{text, widget};
use nana_ui::runtime::Card;
use nana_ui::CardKind;

widget(Card::new().title("工程").kind(CardKind::Outlined)).children(text("main.rs"))
```

:::

真正的操作，例如打开、删除，放进子节点里的按钮。

## 种类

`.kind` 决定表面：

- `Surface` 和 `Raised` 用表面色，没有边框。
- `Outlined` 只画边框。
- `Flat` 没有底色，也没有边框。
- `Selected` 用选中底色，并带一条柔和边框。

你在样式里已经写了背景、边框、圆角或内边距时，种类不会盖掉它们。

## 样式

`.title` 和 `.label` 写同一个标题，标题会成为可访问名，并在内容上方留出标题带。

默认圆角是 `RadiusTier::Md`，内边距是面板档，数值由当前主题决定。

`.radius(RadiusTier)` 换圆角档位。`.border(role)` 在种类的底色外面加一圈 1px 实线边框：`Card::new().border(SemanticColorRole::BorderSoft)` 是表面色加细边框，没有哪个种类单独画得出来（`Outlined` 有边框、没有底色）。两个可以一起写，也可以配任何种类。

```rust
use nana_ui::runtime::Card;
use nana_ui_core::{RadiusTier, SemanticColorRole};

Card::new()
    .border(SemanticColorRole::BorderSoft)
    .radius(RadiusTier::Lg)
    .padding(0.0)
```

`.padding` 换成四边相同的物理内边距，并清掉面板档。

`.height` 固定高度。

## 加载

`.loading(true)` 把无障碍状态标成忙碌，相位由卡片自己推进。

加载中的卡片仍然是表面。

## 绘制

`.painter` 可以自绘外观。

要保留内建卡片再叠加装饰，在 `paint` 里调用 `cx.draw_default()`。

## 无障碍

无标题时节点文本是空字符串，读屏不拿标题当名字。需要给无可见标题栏的卡片命名时，用 `.accessible_name(...)`（只写无障碍名、不画标题带，默认按 `AccessibilityRole::Region` 暴露）；需要显式角色时用 `.accessible_role(...)`（例如 `AccessibilityRole::Group` 或 `AccessibilityRole::Region`）。

## 属性

| 属性 | 类型 | 说明 |
| --- | --- | --- |
| `Card::new()` | — | 种类是 `nana_ui::CardKind::Surface` |
| `.title` | — | 和 `.label` 写同一个标题。标题会成为可访问名，并在内容上方留出标题带 |
| `.label` | — | 和 `.title` 写同一个标题 |
| `.accessible_name` | `impl Into<Arc<str>>` | 仅设给读屏的容器名称，不绘制可见标题带；默认将无障碍角色设为 `Region` |
| `.accessible_role` | `AccessibilityRole` | 显式指定卡片的无障碍角色（如 `Group`、`Region`） |
| `.kind` | `nana_ui::CardKind` | `Surface` 和 `Raised` 用表面色，没有边框。`Outlined` 只画边框。`Flat` 没有底色，也没有边框。`Selected` 用选中底色，并带一条柔和边框。样式里已经写了背景、边框、圆角或内边距时，种类不会盖掉它们 |
| `.radius` | `RadiusTier` | 圆角档位，默认 `Md` |
| `.border` | `SemanticColorRole` | 在种类的底色外加一圈 1px 实线边框。`Surface` 种类加 `BorderSoft` 就是细边框卡片 |
| `.padding` | — | 换成四边相同的物理内边距，并清掉面板档 |
| `.height` | — | 固定高度 |
| `.loading` | — | `.loading(true)` 把无障碍状态标成忙碌，相位由卡片自己推进。加载中的卡片仍然是表面 |
| `.painter` | — | 可以自绘外观。要保留内建卡片再叠加装饰，在 `paint` 里调用 `cx.draw_default()` |

## 事件

| 事件 | 载荷 | 说明 |
| --- | --- | --- |
| 无 | 无 | 动作放在它里面的控件上，卡片自己不充当按钮 |

## 插槽

| 插槽 | 说明 |
| --- | --- |
| 无 | 真正的操作，例如打开、删除，放进子节点里的按钮 |

## `SettingsCollapsibleCard`（受控可折叠卡片）

`SettingsCollapsibleCard::new(expanded)` 是受控的折叠表面（`widget(SettingsCollapsibleCard::new(expanded))`），由宿主拥有展开状态并通过头部按钮和键盘交互切换：

| 属性 / 插槽 | 类型 | 说明 |
| --- | --- | --- |
| `.expanded` | `bool` | 受控展开状态；同步到底部内容显隐与无障碍 `expanded` / `selected` |
| `.disabled` | `bool` | 禁用卡片头部激活与键盘聚焦 |
| `.header_chrome` | `CollapsibleHeaderChrome` | `Plain`（默认，与卡片共用表面与面板内边距）或 `Band`（整条 `SemanticColorRole::Header` 标题带：展开时圆角仅在顶部并带底部分隔线、折叠时四角圆角、高度随 `size` 密度档走，并支持正文区域随卡片 `Fill` 高度撑满） |
| `.disclosure_placement` | `DisclosurePlacement` | `Trailing`（默认，折叠箭头在行尾）或 `Leading`（折叠箭头在标题前） |
| `.highlighted` | `bool` | 使用恒定占位的细线描边（`SemanticColorRole::Accent` / 静息底色）做高亮，切换不引起任何布局位移 |
| `.accessible_name` | `Option<Arc<str>>` / `impl Into<Arc<str>>` | 同步到容器无障碍状态（`AccessibilityRole::Button`）的名称；空字符串视为清除 |
| `.size` | `ControlSize` | 折叠箭头与 `Band` 标题带的密度档（默认 `ControlSize::Small`） |
| `.summary` / `.accessory` / `.details` | 插槽 | 折叠或展开始终显示的摘要、头部右侧附加控件，以及仅展开时显示的正文区（正文区拦截点击与悬停透传，避免误触折叠） |

声明式 `El<SettingsCollapsibleCard>` 支持对 `.expanded`、`.disabled`、`.header_chrome`、`.disclosure_placement`、`.highlighted`、`.accessible_name` 和 `.size` 做响应式绑定。

## 参见

[总览](/components/) · [控件](/reference/components)
