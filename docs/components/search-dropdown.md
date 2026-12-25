# SearchDropdown

`SearchDropdown` 是带查询的单值字段。查询走已提交的 `TextInput` 状态，不是另一套输入框。选项仍由你提供，控件按查询做子串匹配。

## 工作逻辑

控件把输入翻译成稳定的值或动作事件；是否接受、保存和回写绑定值由应用决定。

```mermaid
flowchart LR
  App["应用状态"] -->|"value / model / enabled"| Widget["SearchDropdown"]
  Input["指针 / 键盘 / IME"] -->|"命中后输入"| Widget
  Widget -->|"类型化事件"| Handler["应用处理器"]
  Handler -->|"写回状态"| App
  Widget -->|"节点与绘制"| Frame["UiWorld → 布局 / 命中 / UiScene"]
```

## 基本用法

控件表里没有 `<SearchDropdown>`。

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::{SearchDropdown, SearchDropdownOption};

view! {
    <Widget
        of={SearchDropdown::new(Some("main"))
            .placeholder("搜索文件")
            .options([
                SearchDropdownOption::new("main", "main.rs").hint("src"),
                SearchDropdownOption::new("lib", "lib.rs"),
            ])}
    />
}
```

```rust rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::{SearchDropdown, SearchDropdownOption};

widget(
    SearchDropdown::new(Some("main"))
        .placeholder("搜索文件")
        .options([
            SearchDropdownOption::new("main", "main.rs").hint("src"),
            SearchDropdownOption::new("lib", "lib.rs"),
        ]),
)
```

:::

菜单打开且查询为空时，表面显示占位；查询非空时显示查询本身。关上之后，有匹配的选中值就显示该选项的标签。

## 选项

选项是 `SearchDropdownOption::new(value, label)`，`.hint` 给一行补充（菜单末尾用次要色、收起框内连成一行），`.icon(icon)` 附带前导图标，`.disabled(true)` 标记不可选行，`.keywords("别名1 别名2")` 追加额外搜索关键词（参数类型为 `impl Into<Arc<str>>`）。选中事件里的值就是选项的 `value`。

`.hint_fill(role)` 把补充画成标签：行末一个该颜色角色的灰底胶囊，适合「虚拟」「测试版」这类说明这一行是什么的短词。`.keep_open(true)` 的行选了不关菜单、也不改 `value`，只发出选中事件，用于切换列表层级，例如「更多」和「返回」；应用收到事件后改 `options`。

菜单默认和收起框一样宽。`.fit_options(true)` 让菜单按最宽的一行撑宽；用了自定义触发器时，按钮仍按自己的内容定宽，只有菜单变宽。

## 查询

`.query(...)` 初始化查询；`set_query` 同时改输入状态和高亮的第一项。查询字符串以已提交的输入为准，读取当前值使用 `query_text()`。

匹配不区分大小写，看标签、值、`hint` 与 `keywords`。空查询时全部选项可见。`visible_indices` 是当前查询下仍然可见的下标；可用 `min_search_items(n)` 在可选项少于 `n` 时隐藏搜索框。

过滤规则在控件里。你要换一套排序或远程结果时，改 `options`。

## 开合

选中之后控件自己写入 `value` 并收起菜单。禁用或加载时 `toggle_open` 不发事件。禁用或加载时字段处于 `inactive`，打开菜单的那一下不会发出 `Opened`。

`close` 只在开着时发出 `Closed`，并清掉高亮。

## 读屏

打开的菜单和 [Select 的读屏](/components/select#读屏) 一样，是字段下的列表框，但只列查询匹配到的选项：位置和总数按匹配项算，查询藏起来的选项没有节点。选项按值认，查询变化时留下来的选项节点不变。读屏激活一项选中的就是这一行显示的选项。

## 属性

`SearchDropdown::new(value)` 的 `value` 是当前选中值，可以是 `None`。其它可配置字段有 `placeholder`、`size`、`disabled`、`loading`、`invalid`，以及 `menu`（`ListboxState`）里的 `opened` 和 `highlighted`；查询通过 `.query(...)` 设置、由 `query_text()` 读取。

| 属性 | 类型 | 说明 |
| --- | --- | --- |
| `value` | — | `SearchDropdown::new(value)`。当前选中值，可以是 `None`。选中之后控件自己写入 |
| 选项 | `SearchDropdownOption` | `SearchDropdownOption::new(value, label)`，支持 `.hint`、`.hint_fill`、`.icon`、`.disabled`、`.keywords`、`.keep_open` |
| `.min_search_items` | `usize` | 选项数量低于该阈值时隐藏内置搜索输入（`search_enabled()` 同步反映当前是否启用搜索） |
| `.trigger(view)` / `trigger_content` | slot | 自定义触发器展示内容，面板收起时替代默认占位/标签触发面 |
| `.query(...)` | — | 初始化查询；`query_text()` 读取以已提交 `TextInput` 为准的当前值 |
| `placeholder` | — | 字段。菜单打开且查询为空时，表面显示占位 |
| `size` | — | 字段 |
| `disabled` | — | 字段。禁用时 `inactive`，`toggle_open` 不发事件，打开不会发出 `Opened` |
| `loading` | — | 字段。加载时同样 `inactive`，`toggle_open` 不发事件 |
| `invalid` | — | 字段 |
| `menu.opened` | — | 字段 |
| `menu.highlighted` | — | 字段。`set_query` 把高亮移到第一项；`close` 在开着时清掉高亮 |
| `menu.scroll` | — | 字段。菜单的滚动位置；`set_query` 让菜单回到第一个匹配项。菜单的展开、滚动和滚动条见 [Select 的菜单](/components/select#菜单) |

## 事件

事件是 `SearchDropdownEvent`：输入查询发 `Search`，选中发 `Select`，开合发 `Opened` 与 `Closed`。

| 事件 | 载荷 | 说明 |
| --- | --- | --- |
| `Search` | — | 输入查询 |
| `Select` | 选项的 `value` | 选中。之后控件自己写入 `value` 并收起菜单 |
| `Opened` | — | 打开。禁用或加载时，打开菜单的那一下不会发出 |
| `Closed` | — | 关上。`close` 只在开着时发出，并清掉高亮 |

## 插槽

| 插槽 | 说明 |
| --- | --- |
| 无 | 无 |

## 参见

[总览](/components/) · [控件](/reference/components)
