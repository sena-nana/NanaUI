# DiagramView

`DiagramView` 显示一张只读图示：状态图来自类型化模型，其他图从 Mermaid 源码来。可以按 id 强调一部分节点和连线。它不接指针、不可聚焦，无障碍角色是图像。需要打开 `diagram` feature（`rich-text` 已包含它）。

## 工作逻辑

控件投影应用数据、宿主纹理或主题；领域状态仍由应用持有，交互事件只表达用户意图。

```mermaid
flowchart LR
  Data["应用数据 / 宿主纹理"] --> Widget["DiagramView"]
  Theme["主题令牌"] --> Widget
  Widget --> Node["UiWorld 节点"] --> Scene["UiScene"]
  Widget -->|"动作或请求"| App["应用决定是否处理"]
```

## 基本用法

控件表里没有 `<DiagramView>`。

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::DiagramView;
use nana_ui::runtime::diagram::Emphasis;
use nana_ui::runtime::diagram::typed::{Direction, StateDiagram, StateKind, StateNode, StateTransition};

let model = StateDiagram::new(Direction::LR)
    .state(StateNode::new("start").kind(StateKind::Start))
    .state(StateNode::new("idle").label("待机"))
    .state(StateNode::new("busy").label("忙碌"))
    .transition(StateTransition::new("start", "idle"))
    .transition(StateTransition::new("idle", "busy").id("go").label("收到任务"));
let diagram = DiagramView::state(model)?
    .emphasis(Emphasis::new().node("busy").edge("go"))
    .label("任务状态");
view! {
    <Widget of={diagram} />
}
```

```rust rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::DiagramView;
use nana_ui::runtime::diagram::Emphasis;
use nana_ui::runtime::diagram::typed::{Direction, StateDiagram, StateKind, StateNode, StateTransition};

let model = StateDiagram::new(Direction::LR)
    .state(StateNode::new("start").kind(StateKind::Start))
    .state(StateNode::new("idle").label("待机"))
    .state(StateNode::new("busy").label("忙碌"))
    .transition(StateTransition::new("start", "idle"))
    .transition(StateTransition::new("idle", "busy").id("go").label("收到任务"));
let diagram = DiagramView::state(model)?
    .emphasis(Emphasis::new().node("busy").edge("go"))
    .label("任务状态");
widget(diagram)
```

:::

构造返回 `Result`。模型有问题时（连线指向不存在的状态、id 重复、超过 `Limits::DEFAULT`），在构造这一步就返回 `DiagramError`，不会画出半张图。

## 类型化模型

`StateDiagram` 是状态、连线和方向。状态的 `id` 供连线和强调引用，`label` 替代 id 显示；`StateKind` 选起点、终点、选择、分叉或汇合标记。连线的 `id` 可选，只有设了 id 的连线能被强调。标签按原文显示，不解析 Mermaid 标记。模型的写法和用途见 [图表引擎](/reference/diagram-engine#类型化模型与强调)。

`DiagramView::mermaid(source)` 接收任意 Mermaid 源码，状态图的强调同样按状态 id 生效。

## 强调

`Emphasis` 是一组节点 id 和一组连线 id。被强调的节点用 `AccentSoft` 底、`Accent` 粗描边、`AccentOnSoft` 文字；被强调的连线和箭头用 `Accent` 粗线，标签底片描边变为 `Accent`、文字为 `AccentText`。强调只换颜色和线宽，不移动任何元素；不存在的 id 被忽略。只换强调时不重新测量。

## 尺寸

视图宽度默认 `Fill`。图示按自然尺寸排版，所给宽度更窄时整体等比缩小（从不放大），高度随之变化；细线保持主题 hairline 宽度。图示在内容盒里水平居中。文字用节点自己的字号和已安装的文字引擎实测。

## 无障碍

可访问名是 `.label`，没有时取 Mermaid 图自己的标题，再没有则为「图表」。描述是 `.description`，没有时取 Mermaid 的 `accDescr`，再没有则是节点与连线的数量。

## 属性

| 属性 | 类型 | 说明 |
| --- | --- | --- |
| `.emphasis` | `Emphasis` | 强调的节点和连线 id |
| `.label` | `impl Into<Arc<str>>` | 可访问名 |
| `.description` | `impl Into<Arc<str>>` | 可访问描述 |
| `.style` | `NodeStyle` | 节点样式；高度总是由图示决定 |

## 事件

| 事件 | 载荷 | 说明 |
| --- | --- | --- |
| 无 | 无 | 无 |

## 插槽

| 插槽 | 说明 |
| --- | --- |
| 无 | 无 |

## 参见

[总览](/components/) · [图表引擎](/reference/diagram-engine) · [NativeMarkdown](/components/native-markdown)
