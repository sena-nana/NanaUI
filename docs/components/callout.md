# callout

`callout(icon, tone, text)` 是按 `StatusTone` 着色的提示条：一枚图标、一段文字，可选一个行尾动作。它是 `view::marks` 里的视图，不是注册控件。

## 工作逻辑

控件投影应用数据、宿主纹理或主题；领域状态仍由应用持有，交互事件只表达用户意图。

```mermaid
flowchart LR
  Data["应用数据 / 宿主纹理"] --> Widget["callout"]
  Theme["主题令牌"] --> Widget
  Widget --> Node["UiWorld 节点"] --> Scene["UiScene"]
  Widget -->|"动作或请求"| App["应用决定是否处理"]
```

## 基本用法

```rust
use nana_ui::runtime::view::callout;
use nana_ui_core::{Icon, StatusTone};

callout(Icon::AlertTriangle, StatusTone::Warning, "模型还没有优化，首次加载会慢一些。")
```

- 图标由调用方给，颜色取色调的角色（`tone_role(tone)`）。
- `text` 可以绑定；为空时整条隐藏。`.visible(cond)` 与「文字为空时隐藏」同时生效。
- 默认带一层浅色调底色和自己的内边距，文字从顶端排起，长文字换行。

## 两种强度

| 写法 | 外观 | 用在 |
| --- | --- | --- |
| `callout(..)` | 浅色调底色，自带内边距，正文字号 | 需要注意但不打断操作：配置不完整、功能受限 |
| `callout(..).quiet()` | 没有底色，不带水平内边距，字小一号、偏淡，图标对齐首行文字 | 已在内容线上的块里的一行说明 |

`.quiet()` 不带水平内边距，因为它放进的块已经有内容线（见[版式与组合](/guide/composition#内容线)）。把它放在没有内边距的容器里，它会贴边。

## 标题

`.title(文字)` 在正文上方加一行中等字重的标题，正文改用次要色。说明一件事的结果和处理办法时，标题写结果。

## 行尾动作与底部动作

`.trailing(view)` 在行尾放一个跳转链接或按钮：单行文字放得下时并排留在行尾；文字折行或行尾动作过宽时，自动折到正文下方最后一行并右对齐。一行提示配较高的按钮时，写 `.css(css! { align-items: center; })` 让它们居中。

`.actions(view)` 在正文下方放一行铺满宽度的操作按钮（例如警告块的修复动作），随提示条文字为空时一并隐藏。

## 在状态层级里的位置

行内说明（`.quiet()`）→ 提示条（`callout`）→ 通知（`Toast`）→ 对话框（`ConfirmDialog`）。同一件事只用一层；操作结果走通知，不要再加提示条。空列表用 `EmptyState`。

## 接口

| 接口 | 说明 |
| --- | --- |
| `callout(icon, tone, text)` | 提示条 |
| `Callout::title(text)` | 正文上方的标题行 |
| `Callout::quiet()` | 无底色的一行说明 |
| `Callout::trailing(view)` | 行尾动作（空间不足时折到最后一行） |
| `Callout::actions(view)` | 正文下方的独立动作行 |
| `.class` / `.css` / `.visible` | 作用在提示条的容器上 |

## 参见

[版式与组合](/guide/composition) · [Toast](/components/toast) · [EmptyState](/components/empty-state) · [StatusBadge](/components/status-badge)
