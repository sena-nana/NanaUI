# IconGlyph

`IconGlyph` 负责画出一个图标。它是装饰：不接收指针，也不能聚焦。要点击，用 `IconButton`，把图标和可访问名放在按钮上。

模板里的标签是 `<Icon icon={…} />`（Rust 构造器 `view::icon(icon)`）；作为行内子项时按边框底边对齐（`aligns_by_bottom_edge`），可在 `<Button>`、`<Chip>`、`<ListItem>`、`<ActionMenuItem>`、`<Text>`、`<Inline>` 中直接内联混排。

## 工作逻辑

控件只声明内容、尺寸和对齐约束；盒模型由 Runtime 求解，文本排版由唯一的 nana-text 完成。

```mermaid
flowchart LR
  Content["应用内容与布局属性"] --> Widget["IconGlyph"]
  Widget --> World["UiWorld 节点"]
  World --> Layout["Runtime 布局 / 命中"]
  Text["nana-text"] --> Layout
  Layout --> Scene["UiScene"]
```

## 基本用法

`IconGlyph::new(icon)` / `icon(icon)` 接收 `nana_ui::runtime::Icon`。

:::api

```rust view
use nana_ui::runtime::{Icon, SemanticColorRole, view};

view! {
    <Icon icon={Icon::Folder} size={16.0} foreground={SemanticColorRole::Text} />
}
```

```rust rust
use nana_ui::runtime::view::icon;
use nana_ui::runtime::{Icon, SemanticColorRole};

icon(Icon::Folder).size(16.0).foreground(Some(SemanticColorRole::Text))
```

:::

同一行里既要图标又要可点，把 `IconGlyph` 留在只展示的位置，点击交给旁边的按钮。

## 尺寸

默认边长是小号控件的图标尺寸，前景色是 `Muted`。

`.size` 改边长，小于 0 的值收成 0，宽高、最小宽高都写成这个边长，并且不再伸缩。

`.role` 换成别的语义色。

`.style` 整份替换节点样式；依赖尺寸的构造要写在它后面，否则会被盖掉。

## 投影

投影时节点文本是空字符串。

视觉是 `IconVisual`（`WidgetVisual`），没有工具提示。

可访问状态保持默认，读屏不会把它当成按钮。

## 图标从哪来

壳层目录里的图标是类型上的常量，例如 `Icon::Close`、`Icon::Add`、`Icon::Folder`。

产品自己的字形走 `icons-tabler` 或 `Icon::from_data`。

## 提示

`IconButton::with_tooltip` 使用默认的 `TooltipConfig`，那是按钮自己的提示，不是这个字形控件的字段。

## 属性

| 属性 | 类型 | 说明 |
| --- | --- | --- |
| `icon` | `nana_ui::runtime::Icon` | `<Icon icon={…}/>` 必传构造参数 |
| `size` | `f32` | 改边长。小于 0 的值收成 0，宽高、最小宽高都写成这个边长，并且不再伸缩。默认边长是小号控件的图标尺寸 |
| `decorative` | `bool` | 保留绘制并从无障碍树隐藏（`aria-hidden`） |
| `.role` / `foreground` | `SemanticColorRole` | 换成别的语义色。默认前景色是 `Muted` |
| `.style` | `NodeStyle` | 整份替换节点样式；依赖尺寸的构造要写在它后面，否则会被盖掉 |

## 事件

| 事件 | 载荷 | 说明 |
| --- | --- | --- |
| 无 | 无 | 不接收指针，也不能聚焦 |

## 插槽

| 插槽 | 说明 |
| --- | --- |
| 无 | 无 |

## 参见

[总览](/components/) · [控件](/reference/components)
