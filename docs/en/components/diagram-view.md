# DiagramView

`DiagramView` shows one read-only diagram: a state diagram from a typed model, or any other diagram from Mermaid source. Some nodes and edges can be emphasised by id. It takes no pointer input, is not focusable, and its accessibility role is image. It needs the `diagram` feature (`rich-text` includes it).

## How it works

The control projects application data, host textures, or theme tokens. The application still owns domain state; interaction events express user intent.

```mermaid
flowchart LR
  Data["Application data / host texture"] --> Widget["DiagramView"]
  Theme["Theme tokens"] --> Widget
  Widget --> Node["UiWorld node"] --> Scene["UiScene"]
  Widget -->|"action or request"| App["Application decides whether to act"]
```

## Basic usage

There is no `<DiagramView>` in the control table.

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::DiagramView;
use nana_ui::runtime::diagram::Emphasis;
use nana_ui::runtime::diagram::typed::{Direction, StateDiagram, StateKind, StateNode, StateTransition};

let model = StateDiagram::new(Direction::LR)
    .state(StateNode::new("start").kind(StateKind::Start))
    .state(StateNode::new("idle").label("Idle"))
    .state(StateNode::new("busy").label("Busy"))
    .transition(StateTransition::new("start", "idle"))
    .transition(StateTransition::new("idle", "busy").id("go").label("job received"));
let diagram = DiagramView::state(model)?
    .emphasis(Emphasis::new().node("busy").edge("go"))
    .label("Job state");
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
    .state(StateNode::new("idle").label("Idle"))
    .state(StateNode::new("busy").label("Busy"))
    .transition(StateTransition::new("start", "idle"))
    .transition(StateTransition::new("idle", "busy").id("go").label("job received"));
let diagram = DiagramView::state(model)?
    .emphasis(Emphasis::new().node("busy").edge("go"))
    .label("Job state");
widget(diagram)
```

:::

Construction returns a `Result`. A broken model (a transition to a state that does not exist, a repeated id, or a model past `Limits::DEFAULT`) fails right there with a `DiagramError`; half a diagram is never drawn.

## Typed models

`StateDiagram` is states, transitions and a direction. A state's `id` is what transitions and emphasis refer to; its `label` is shown in place of the id; `StateKind` picks a start, end, choice, fork or join mark. A transition's `id` is optional, and only transitions with one can be emphasised. Labels are shown as written, with no Mermaid markup. See [the diagram engine](/reference/diagram-engine#typed-models-and-emphasis) for the model and what it is for.

`DiagramView::mermaid(source)` takes any Mermaid source; in a state diagram, emphasis works by state id there too.

## Emphasis

`Emphasis` is a set of node ids and a set of edge ids. An emphasised node gets an `AccentSoft` body, a thick `Accent` outline and `AccentOnSoft` text; an emphasised edge and its arrowhead are drawn thick in `Accent`, and its label chip gets an `Accent` outline and `AccentText` text. Emphasis only changes colours and line weights and never moves anything; unknown ids are ignored. Changing only the emphasis does not remeasure.

## Size

The view is `Fill` wide by default. The diagram is laid out at its natural size and, when the width it gets is narrower, scaled down as a whole (never up), its height following; thin lines keep the theme's hairline width. The drawing is centred horizontally in the content box. Text is measured with the node's own font size and the installed text engine.

## Accessibility

The accessible name is `.label`, else a Mermaid diagram's own title, else "diagram". The description is `.description`, else Mermaid's `accDescr`, else the node and edge counts.

## Properties

| Property | Type | Description |
| --- | --- | --- |
| `.emphasis` | `Emphasis` | Node and edge ids to emphasise |
| `.label` | `impl Into<Arc<str>>` | Accessible name |
| `.description` | `impl Into<Arc<str>>` | Accessible description |
| `.style` | `NodeStyle` | Node style; the height always comes from the diagram |

## Events

| Event | Payload | Description |
| --- | --- | --- |
| None | None | None |

## Slots

| Slot | Description |
| --- | --- |
| None | None |

## See also

[Overview](/components/) · [Diagram engine](/reference/diagram-engine) · [NativeMarkdown](/components/native-markdown)
