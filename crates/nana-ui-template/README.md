# nana-ui-template

English · [简体中文](README.zh-CN.md)

Loads `.vue` files that hold no code, a template and its styles, while the application runs, and shows them as NanaUI controls. It is meant for interface pieces a plugin or a user supplies: the host decides what a file may use, and a file cannot run anything.

Views an application ships itself belong in `view!` or in `.vue` files compiled by [`nana-ui-sfc`](../nana-ui-sfc): those update faster, and the compiler checks them. This is the only crate that runs [`nana-ui-css`](../nana-ui-css) in a shipped application, so only hosts that load templates link it.

## Example

```rust
let mut allow = AllowList::new();
allow.data("asset")?;
allow.variable("--text", "theme(text)")?;
allow.variable("--radius-sm", "theme(radius-sm)")?;
allow.formatter("size", |values| Some(human_size(values.first()?.as_u64()?)))?;
allow.component(
    Component::new("AssetImage", |props| {
        let slot = props.get("asset").map(|asset| slot_of(asset));
        props.style(thumbnail(), |image| image.resource(slot)).into_any()
    })
    .attr(Attr::json("asset").reads(["id"])),
)?;

let limits = Limits { nodes: 40, ..Limits::default() };
let template = match Template::parse(&source, &limits, &allow) {
    Ok(template) => template,
    Err(diagnostics) => return show(diagnostics), // line, column, kind, message
};

let mounted = template.mount(cx, parent, data)?;
mounted.update(new_data)?;
mounted.unmount(cx)?;
```

Inside a view, such as a row of a virtual list, make an `Instance` instead: it belongs to the scope it is made in.

```rust
let instance = Instance::new(&template, data)?;
instance.view()
```

## What a file may hold

```html
<template>
  <Column class="cover">
    <AssetImage :asset="asset" />
    <Text v-if="asset.episode" class="badge">Episode {{ asset.episode }}</Text>
    <Text v-for="tag in asset.tags" :key="tag.id">{{ tag.name }}</Text>
  </Column>
</template>

<style>
.badge { color: var(--text); border-radius: var(--radius-sm); }
</style>
```

- **Blocks:** one `<template>` with one root element, any number of `<style>`. A `<script>` or any other block is refused.
- **Elements:** `Column`, `Row`, `Inline`, `Text`, `Progress` (`value`, `max`, `label`, `indeterminate`, `thickness`), the controls [below](#state-events-and-controls) and the components the host registers, attribute by attribute. All of them take `class` and `:class`. `Inline` holds only text and `Text`.
- **Directives:** `v-if`, `v-else-if`, `v-else`, `v-for` with a required `:key`, `:attribute` and `{{ }}`. `@event` and `v-model` where the host allows them; there is no assignment anywhere.
- **Expressions:** fields, indexes, literals, `!`, comparison, `&&`, `||`, `? :`, `+ - * /` and the host's formatters. A missing value gives nothing instead of an error. A value of the wrong type falls back to the attribute's default and is noted once; `Template::take_warnings` hands the notes over.
- **Styles:** layout, spacing, text, colour, borders and corners, for elements, classes, descendants and children. They apply to this template only. Everything that animates, loads or reacts to the window is refused, as are a `var()` the host gave no value and a theme colour named without one (`color: accent`). Values that name the theme follow theme switches.

An instance shows in a container of its own that clips it and keeps its layers apart from the host's, so a template paints only inside its place. The container is as high as its content and stretches across a column. `position: absolute` counts from the nearest positioned element of the template, or the container.

Where the host decides the size, as in a card of a grid, use `Instance::filling_view()`: the container takes all of the space it is given, and a root with `height: 100%` covers it.

A host component lays the template's styles over its own with `props.style(element, |element| …)`. What the closure binds may change at any time; where a rule of the template sets the same property, the rule wins.

`Template::data_paths` lists the data a template reads, for a host that wants to know when a change matters.

## State, events and controls

A template can keep a little state of its own and tell the host what the user did. The host has to allow both, so a file that uses them where nobody listens, such as in a card, is refused:

```rust
allow.state("tab")?.state("query")?; // names `v-model` may write
allow.events();                      // `@click` and the like
allow.icon("play", icon)?;           // names for `icon="…"`

let instance = Instance::with_state(&template, data, &json!({ "tab": "all" }))?;
instance.on_event(|event, cx| cx.dispatch_program_all(Message::Ui(event.name, event.args)));
instance.state();             // now, tracked like a signal
instance.reset_state(&state)?;
```

```html
<Column>
  <Segmented v-model="state.tab" :options="data.tabs" />
  <TextInput v-model="state.query" placeholder="Search" @submit="filter($event)" />
  <VirtualList row-height="32" class="list">
    <Row v-for="item in data.items" :key="item.id">
      <Text>{{ item.name }}</Text>
      <Button label="Open" icon="play" @click="open(item.id)" />
    </Row>
  </VirtualList>
</Column>
```

- **State** is read as `state.name` and written by `v-model` alone. It belongs to the instance: `update` leaves it, and it goes with the scope. A declared name the host gives no value is `null`; names it did not declare are dropped. `Template::state_keys` lists the ones a file uses.
- **Events** are `@click="name"` or `@click="name(argument, …)"`. The arguments are worked out when the event happens, after any `v-model` of the same control has been written; `$event` is what the control sent. The name means whatever the host makes of it, and the arguments come from the file and its data: check them. `Template::event_names` lists the names.
- **A host component** takes part with `Component::event("select")` and `Component::model("value")`, and sends and writes through `props.emitter("select")` and `props.model()`.

| Element | Attributes | `v-model` | Events, with `$event` |
| --- | --- | --- | --- |
| `Button` | `label`, `icon`, `kind` (`ghost`, `subtle`, `primary`, `warning`, `danger`, `text`), `disabled`, `name` (spoken, for one with only an icon) | | `click` |
| `TextInput`, `TextArea` | `value`, `placeholder`, `label` (spoken), `disabled` | `value` | `change` on every edit and `submit` on Enter, with the text. In a `TextArea` Enter breaks the line unless there is a `@submit` |
| `Switch` | `label`, `checked`, `disabled` | `checked` | `change`: `true` or `false` |
| `Select`, `Segmented` | `options`, `value`, `label` (spoken), `disabled`; `placeholder` for `Select` | `value` | `change`: the value, as text |
| `Slider` | `value`, `min` (0), `max` (100), `step` (1), `label`, `disabled` | `value`, while dragging too | `change` once let go: the number |
| `Table` | `columns`, `rows`, `label` (spoken) | | `click` on a row: the row |
| `Scroll` | | | |
| `VirtualList` | `row-height`, a number written in the file | | |

`options` is a list of texts or of `{ "value", "label", "disabled" }`; `columns` one of field names or of `{ "key", "label", "width", "align" }`. Both come from data or stand in the file as JSON: `options='["a", "b"]'`. A `Table` builds every row and only shows text; for many rows, or rows that hold something, use `VirtualList`. It holds one element with `v-for` and builds the rows in view, each as high as `row-height`. `Scroll` and `VirtualList` take the space left; with no end to that they are as high as their content, a `VirtualList` at most 100 rows.

## Limits

Going over a limit is an error with a position, never a panic; so is every malformed input. `Limits` holds those a host can set:

| Field | Default | What it caps |
| --- | --- | --- |
| `source_bytes` | 256 KB | The file |
| `style_rules`, `selectors` | 500, 2000 | All `<style>` blocks together |
| `elements` | 5000 | Elements written in the file |
| `tag_depth` | 12, at most 12 | Elements inside one another |
| `expression_depth` | 16, at most 64 | Operators, accesses and brackets inside one another |
| `nodes` | 5000 | Nodes one instance shows, and four times as many bindings: conditions, loops, rows, bound attributes and texts, events, their arguments and `v-model`s, shown or not. A `VirtualList` counts as the most rows it can have built, a `Table` a node per cell, a `Select` or `Segmented` one per option |
| `text_bytes` | 32 KB | Text one instance shows |

Data that would take an instance over `nodes` or `text_bytes` is refused as a whole, and what is shown stays. State a `v-model` writes is held to the same: a change that goes over is not kept, and noted. The rest is fixed:

| | |
| --- | --- |
| One text | 4 KB. A literal is refused, a value is cut and noted |
| Attributes of an element | 64 |
| Classes of an element | 32 different ones. More in `class` are refused, more in `:class` left out and noted |
| Selector | 4 elements, 4 classes on each |
| Declarations in a rule | 64 |
| Selectors tried against elements while parsing | 200,000 |
| Names of local state | 64, holding 64 KB together |
| An event | A name of 64 bytes, 8 arguments, 16 KB together. More data than that is not sent, and noted |
| `options`, `columns` | 500, 32. More in the file is refused, more from data left out and noted, as are items that cannot be read |
| `VirtualList` | 10,000 rows, the rest left out and noted; `row-height` from 16 to 2000 |
| Lengths | 0 to 2000px, 20em, 20rem or 100%; other units are refused |
| `margin`, `padding`, `min-width`, `min-height`, gaps | No percentages |
| `font-size` | 1 to 200px, or 0.1 to 12.5rem |
| `letter-spacing` | -20 to 100px, -1 to 5em |
| `line-height` | Up to 10, or a length |
| `aspect-ratio` | 1 / 10 to 10 / 1 |
| `z-index` | 0 to 10 |

`display` is `flex`, `block` or `none`, and `baseline` alignment is refused: the others lay a level out more than once, which multiplies with nesting. Styles that may reach a `Text` inside `Inline` are limited to text, colours, borders, padding and margins. `calc()`, `min()`, `max()`, `clamp()` and `light-dark()` are refused because the engine keeps their results for the life of the process, and a template must leave nothing behind when its last instance goes.

The file is read by this crate's own parser. The one in `nana-ui-sfc` produces Rust code through `syn`, expects a script and trusts its input.

## Tests

```bash
cargo test -p nana-ui-template
cargo run -p nana-ui-template --release --example template-benchmark
```

The second command compares a thousand small cards from a template with the same cards written in `view!`. See [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) for the rest of the checks.
