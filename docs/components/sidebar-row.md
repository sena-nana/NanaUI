# SidebarRow

`SidebarRow` 是侧栏里的一行导航。它复用列表项的槽来画，身份仍是侧栏行。链接、路由和选中由你提供，NanaUI 不内置产品导航。

## 工作逻辑

壳层提供结构、分隔、停靠与窗口 chrome 请求；区域内容由应用挂载，几何状态保存在逻辑模型中。

```mermaid
flowchart LR
  Model["应用导航 / 区域模型"] --> Widget["SidebarRow"]
  App["应用区域内容"] --> Widget
  Input["指针、键盘、时钟"] --> Controller["Controller → mutation"] --> Model
  Widget --> World["UiWorld 节点"]
  World --> Layout["布局 / 命中 / UiScene"]
  Widget -->|"窗口或持久化请求"| Host["宿主"]
```

## 基本用法

控件表里没有 `<SidebarRow>`。

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::{SidebarRow, SidebarRowState};

view! {
    <Widget of={SidebarRow::new("概览").state(SidebarRowState::Active).depth(0)} />
}
```

```rust rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::{SidebarRow, SidebarRowState};

widget(
    SidebarRow::new("概览")
        .state(SidebarRowState::Active)
        .depth(0),
)
```

:::

同一节里可以有多行 `Active` 的视觉，哪一行代表当前页由你写进 `state`。

## 状态

`SidebarRow::new(label)` 默认空闲、深度 0、小号。`.state` 用 `SidebarRowState`：`Idle`、`Active`、`AncestorActive`、`Disabled`。

当前页用 `Active`，走到它下面的页时，祖先行用 `AncestorActive`。禁用行用 `SidebarRowState::Disabled`。

## 深度

`.depth` 是树里的缩进，`sidebar_row_depth_inset` 给出从行基准边缘到内容起点的总留白。深度 0 仅保留行内标准左侧内边距；`depth > 0` 时通过外层左侧外边距缩进整行交互背景盒（行内仍保留标准左侧内边距），使图标与内容保持层级对齐的同时背景不会顶到最左。标签文本保持单行显示并省略截断。

`.disclosure(expanded)` 在行首放一个展开标记。

## 语气和工具

`.tone` 是 `SidebarRowTone`：`Default`、`Warning`、`Error`。`.tools(…)` 是行尾的工具，指针在这一行上，或键盘焦点在这一行或行内时显出，代替 trailing 槽；所以 Tab 先停在行上、再停到工具上。收起时默认退出布局，长标签用满整行；`.tools_rest(RowToolsRest::Reserve)` 改成保留宽度、只是不画，这时工具一直占着 trailing 的位置。`.keep_tools(true)` 平时也显示。规则和 [ListItem](/components/list-item) 的行内工具相同。

## 激活

激活走 `activate_sidebar_row`。点下去之后去哪一个路由，在你的处理函数里做。控件不保存历史。

## 属性

| 属性 | 类型 | 说明 |
| --- | --- | --- |
| `label` | — | `SidebarRow::new(label)`。默认空闲、深度 0、小号 |
| `.state` | `SidebarRowState` | `Idle`、`Active`、`AncestorActive`、`Disabled`。当前页用 `Active`，祖先行用 `AncestorActive` |
| `.depth` | — | 树里的缩进，从 0 起。`sidebar_row_depth_inset` 为总内容缩进；`depth > 0` 通过左侧外边距缩进背景盒并保留行内标准左内边距 |
| `.disclosure` | — | `expanded` 在行首放一个展开标记 |
| `.tone` | `SidebarRowTone` | `Default`、`Warning`、`Error` |

## 事件

| 事件 | 载荷 | 说明 |
| --- | --- | --- |
| 无 | 无 | 激活走 `activate_sidebar_row`。路由在你的处理函数里做。控件不保存历史 |

## 插槽

它复用列表项的槽来画，身份仍是侧栏行。

| 插槽 | 说明 |
| --- | --- |
| `.tools` | 行尾的工具，悬停或焦点在行内时显出。组件上参数是节点 `id`，视图里是子视图 |

## 参见

[总览](/components/) · [控件](/reference/components) · [工作区](/reference/workspace)
