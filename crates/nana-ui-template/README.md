# nana-ui-template

English · [简体中文](README.zh-CN.md)

Loads `.vue` files that hold no code, a template and its styles, while the application runs, and shows them as NanaUI controls. It is meant for interface pieces a plugin or a user supplies: the host decides what a file may use, and a file cannot run anything.

Views an application ships itself belong in `view!` or in `.vue` files compiled by [`nana-ui-sfc`](../nana-ui-sfc): those cost less at run time and check more at build time. This is the only crate that runs [`nana-ui-css`](../nana-ui-css) in a shipped application, so only hosts that load templates link it.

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
        props.style(thumbnail().resource(slot)).into_any()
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
- **Elements:** `Column`, `Row`, `Inline`, `Text`, `Progress` (`value`, `max`, `label`, `indeterminate`, `thickness`) and the components the host registers, attribute by attribute. All of them take `class` and `:class`.
- **Directives:** `v-if`, `v-else-if`, `v-else`, `v-for` with a required `:key`, `:attribute` and `{{ }}`. Templates only show data; events and `v-model` are refused.
- **Expressions:** fields, indexes, literals, `!`, comparison, `&&`, `||`, `? :`, `+ - * /` and the host's formatters. A missing value gives nothing instead of an error. A value of the wrong type falls back to the attribute's default and is noted once; `Template::take_warnings` hands the notes over.
- **Styles:** layout, spacing, text, colour, borders and corners, for elements, classes, descendants and children. They apply to this template only. Everything that animates, loads, reacts to the window or leaves the element's own box is refused, as is a `var()` the host gave no value. Values that name the theme follow theme switches.

`Template::data_paths` lists the data a template reads, for a host that wants to know when a change matters.

## Limits

`Limits` caps the file size, style rules, selectors, elements, their nesting, expression nesting and the nodes of one instance. Going over one is an error with a position, never a panic; so is every malformed input. `calc()`, `min()`, `max()`, `clamp()` and `light-dark()` are refused because the engine keeps their results for the life of the process, and a template must leave nothing behind when its last instance goes.

The file is read by this crate's own parser. The one in `nana-ui-sfc` produces Rust code through `syn`, expects a script and trusts its input.

## Tests

```bash
cargo test -p nana-ui-template
cargo run -p nana-ui-template --release --example template-benchmark
```

The second command compares a thousand small cards from a template with the same cards written in `view!`. See [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) for the rest of the checks.
