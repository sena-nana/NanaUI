# SearchDropdown

`SearchDropdown` is a single-value field with a query. The query uses committed `TextInput` state, not a separate input field. You still supply the options; the control matches them against the query by substring.

## How it works

The control translates input into a stable value or action event. Whether to accept, persist, and write back a bound value is the application's decision.

```mermaid
flowchart LR
  App["Application state"] -->|"value / model / enabled"| Widget["SearchDropdown"]
  Input["Pointer / keyboard / IME"] -->|"input after hit testing"| Widget
  Widget -->|"typed event"| Handler["Application handler"]
  Handler -->|"write back state"| App
  Widget -->|"node and drawing"| Frame["UiWorld → layout / hit testing / UiScene"]
```

## Basic usage

There is no `<SearchDropdown>` in the control table.

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::{SearchDropdown, SearchDropdownOption};

view! {
    <Widget
        of={SearchDropdown::new(Some("main"))
            .placeholder("Search files")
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
        .placeholder("Search files")
        .options([
            SearchDropdownOption::new("main", "main.rs").hint("src"),
            SearchDropdownOption::new("lib", "lib.rs"),
        ]),
)
```

:::

While the menu is open and the query is empty, the surface shows the placeholder; when the query is not empty, it shows the query itself. Once closed, a selected value with a match shows that option's label.

## Options

An option is `SearchDropdownOption::new(value, label)`. `.hint` adds supplementary text (drawn at the end of the menu row in the secondary color and inline in the collapsed field), `.icon(icon)` attaches a leading icon, `.disabled(true)` marks non-selectable rows, and `.keywords("alias1 alias2")` (`impl Into<Arc<str>>`) adds hidden search terms. The value in the select event is the option's `value`.

`.hint_fill(role)` draws the hint as a tag: a filled pill of that color role at the end of the row, for a short word saying what the row is, such as "virtual" or "beta". Choosing a `.keep_open(true)` row leaves the menu open and `value` unchanged and only emits the select event, for switching list levels such as "More" and "Back"; the application changes `options` in response.

The menu is as wide as the field by default. `.fit_options(true)` widens it to the widest row; with a custom trigger the button stays sized by its own content and only the menu grows.

## Query

`.query(...)` initializes the query; `set_query` changes both the input state and highlights the first item. The query string follows the committed input; read the current value with `query_text()`.

Matching is case-insensitive and looks at the label, the value, `hint`, and `keywords`. With an empty query all options are visible. `visible_indices` are the indices still visible under the current query, and `min_search_items(n)` hides the search box when there are fewer than `n` options.

The filtering rule lives in the control. To use a different ordering or remote results, change `options`.

## Opening and closing

After a selection, the control writes `value` itself and closes the menu. While disabled or loading, `toggle_open` emits no event. While disabled or loading, the field is `inactive`, and the press that opens the menu does not emit `Opened`.

`close` emits `Closed` only when the menu is open, and clears the highlight.

## Screen reader

The open menu is a list box under the field, like [Select's screen reader support](/components/select#读屏), but lists only options matched by the query: position and total count are computed over matching items, and options hidden by the query have no node. Options are identified by value, so option nodes that remain when the query changes stay the same. Activating an item from the screen reader selects the option that row shows.

## Properties

The `value` of `SearchDropdown::new(value)` is the currently selected value and can be `None`. Other configurable fields are `placeholder`, `size`, `disabled`, `loading`, `invalid`, and `opened` and `highlighted` inside `menu` (a `ListboxState`); the query is set with `.query(...)` and read with `query_text()`.

| Property | Type | Description |
| --- | --- | --- |
| `value` | — | `SearchDropdown::new(value)`. Currently selected value, can be `None`. The control writes it after a selection |
| Options | `SearchDropdownOption` | `SearchDropdownOption::new(value, label)`, with optional `.hint`, `.hint_fill`, `.icon`, `.disabled`, `.keywords`, `.keep_open` |
| `.min_search_items` | `usize` | Hides the built-in search input when fewer than `n` options are present (`search_enabled()` reports whether search is active) |
| `.trigger(view)` / `trigger_content` | slot | Custom trigger display content when the menu is closed |
| `.query(...)` | — | Initializes the query; `query_text()` reads the current value, which follows the committed `TextInput` |
| `placeholder` | — | Field. While the menu is open and the query is empty, the surface shows the placeholder |
| `size` | — | Field |
| `disabled` | — | Field. While disabled it is `inactive`, `toggle_open` emits no event, and opening does not emit `Opened` |
| `loading` | — | Field. While loading it is likewise `inactive` and `toggle_open` emits no event |
| `invalid` | — | Field |
| `menu.opened` | — | Field |
| `menu.highlighted` | — | Field. `set_query` moves the highlight to the first item; `close` clears the highlight when open |
| `menu.scroll` | — | Field. The menu's scroll position; `set_query` returns the menu to the first match. For menu placement, scrolling, and scrollbar, see [Select's menu](/components/select#菜单) |

## Events

The event is `SearchDropdownEvent`: typing a query emits `Search`, selecting emits `Select`, and opening and closing emit `Opened` and `Closed`.

| Event | Payload | Description |
| --- | --- | --- |
| `Search` | — | Query typed |
| `Select` | The option's `value` | Selected. The control then writes `value` itself and closes the menu |
| `Opened` | — | Opened. While disabled or loading, the press that opens the menu does not emit it |
| `Closed` | — | Closed. `close` emits it only when open, and clears the highlight |

## Slots

| Slot | Description |
| --- | --- |
| None | None |

## See also

[Overview](/components/) · [Controls](/reference/components)
