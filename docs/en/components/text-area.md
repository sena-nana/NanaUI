# TextArea

`text_area()` creates a multi-line input. The template tag is `<TextArea>`. It takes no constructor arguments; the initial text comes from `value`.

## How it works

The control translates input into a stable value or action event. Whether to accept, persist, and write back a bound value is the application's decision.

```mermaid
flowchart LR
  App["Application state"] -->|"value / model / enabled"| Widget["TextArea"]
  Input["Pointer / keyboard / IME"] -->|"input after hit testing"| Widget
  Widget -->|"typed event"| Handler["Application handler"]
  Handler -->|"write back state"| App
  Widget -->|"node and drawing"| Frame["UiWorld → layout / hit testing / UiScene"]
```

## Basic usage

The fields are `value: String`, `label: Option<Arc<str>>`, `placeholder: Arc<str>`, `disabled: bool`, `read_only: bool`. `model` binds `value`, converting `event.value` to `String` and writing it back.

:::api

```rust view
use nana_ui::runtime::view;

view! {
    <TextArea label="Notes" placeholder="Optional" v-model={notes} />
}
```

```rust rust
use nana_ui::runtime::view::text_area;

text_area().label("Notes").placeholder("Optional").model(notes)
```

:::

`v-model={notes}` expands to `.model(notes)`. `notes` is a `Signal<String>`. `value` writes as text state: when the string written back is the same as the current one, the text is not replaced and the cursor and selection stay where they were.

## Input

`.on_input(|event: &TextChanged| …)` listens to input yourself. In a template that is `on:TextChanged={|event: &TextChanged| …}`. The event also carries the selection.

`@input={save}` passes `save` through unchanged when it is a function, and the parameter must be `&TextChanged`. Other expressions expand to `move |_| { … }`, and the event is ignored.

Unlike `TextInput`, the multi-line control has no `on_submit`. Enter is a newline, not a submit.

## Read-only

`read_only` keeps focus, cursor, selection, find and copy, and rejects modification, replacement, cutting and pasting. Switching to read-only at runtime ends an in-flight input method composition and rejects a text drag that started before the switch. The program can still write new authoritative text. `disabled` takes no part in these interactions. To display read-only documents use `read_only`, not disabled styling as a substitute.

## Line numbers and undo

Line numbers, diagnostics, minimap and git gutter live on the `TextArea` component: `line_numbers`, `diagnostics`, `minimap`, `git_gutter`. They are not in the `<TextArea>` field table. Buffer revisions, LSP and git state are still fed by the application.

The optional `syntax-highlighting` feature enables a presenter named `"highlight"` on the same block, through `highlight(language)`, without building a second editor.

Editor text goes through `commit_editor_edit`. Typing, deleting and pasting all enter undo through it. Do not write `state.value` yourself; that does not enter undo. Document revisions, conflicts and persistence still belong to the application.

## Find and replace

Set `find` on the `TextArea` component and the editor marks every match by itself, draws the selected one as the current match, and keeps the marks up to date as the text and the selection change. It emits `TextMatchesFound { count, current }` on itself: how many matches there are, and which of them is selected (from 0; `None` when the selection is not a match).

```rust
use nana_ui::runtime::{CodeEditor, TextFind, TextFindScope, TextMatchesFound, TextSearchOptions};

// In a binding
area.find = Some(TextFind { query: query.into(), options: TextSearchOptions::default() });

// In the find bar's events: after is the cx.after_flush() kept at mount, editor the editor's node ID
after.run(move |cx| {
    let options = TextSearchOptions::default();
    let _ = CodeEditor::find_next(cx, editor, &query, options, TextFindScope::Document);
    let _ = CodeEditor::replace_match(cx, editor, &query, options, &replacement, false);
});
```

`CodeEditor::find_next`, `find_previous`, `replace_match` and `replace_all_matches` act on the editor they are given, which need not have the focus; replacing enters undo as usual and leaves the caret behind the new text, so finding the next match passes over it. When the selection is not a match, the search starts at its beginning, so finding while typing stays on the same match. An editor with `find` set scrolls its selected match into view even without the focus. When the application does the searching (regular expressions, for example), feed the marks through `match_spans` instead.

## Code editing and embedding

`.bare(true)` removes the field surface's fill, border, corners, focus wash, and default padding so it can sit directly inside a custom card. `.code_editor(true)` enables bracket pairing, automatic Enter indentation, Tab / Shift+Tab indent and outdent, and Ctrl/Cmd+/ line-comment toggling with the default `CodeEditing::wgsl()` configuration. For another language, use `.code_editing(Some(CodeEditing::new("//", "    ")))` or the `CodeEditing::for_extension("rs")` preset; pass `None` to disable it. These behaviors operate on committed plain text, syntax color remains the `"highlight"` presenter's job, and soft wrapping is unchanged.

## Drag to resize

`resize_vertical(true)` on the `TextArea` component puts a grip in the bottom-right corner (showing `NsResize` on hover); dragging it changes only the height, emits no text events, and keeps the dragged height across declarative `reconcile` updates (clearing it when `resize_vertical` turns off). With `min_height` / `max_height` set the grip still shows, the dragged height stays inside the limits, and the edge follows the pointer again as soon as it comes back inside the range. A `content-box` box model needs an explicit pixel height (`height(px)`) to start from.

## Properties

| Property | Type | Description |
| --- | --- | --- |
| `value` | `String` | The initial text. `model` binds it, converting `event.value` to `String` and writing it back. When the string written back is the same as the current one, the text is not replaced and the cursor and selection stay where they were |
| `label` | `Option<Arc<str>>` | Field |
| `placeholder` | `Arc<str>` | Field |
| `disabled` | `bool` | Takes no part in the read-only interactions. Do not use disabled styling as a substitute when displaying read-only documents |
| `read_only` | `bool` | Keeps focus, cursor, selection, find and copy, and rejects modification, replacement, cutting and pasting |

## Events

| Event | Payload | Description |
| --- | --- | --- |
| `on_input`, template `on:TextChanged` or `@input` | `&TextChanged` | The type is `TextChanged`. The event also carries the selection. `save` is passed through unchanged when it is a function, and the parameter must be `&TextChanged`. Other expressions expand to `move |_| { … }`, and the event is ignored. There is no `on_submit` |

## Slots

There are no slots.

## See also

[Overview](/components/) · [Controls](/reference/components)
