# TypeScript scripts: what can be written (prototype)

The templates, attributes and web APIs a `.vue` file with `<script setup lang="ts">` can use. How it works and why is in [the design](/reference/ts-script).

Two rules cover most of this page:

- What Vue 3.5 has works as in Vue. The tables below name the differences.
- What cannot be written fails when the page is compiled, with its line and column, unless this page says otherwise.

## Template syntax

| Written | Notes |
| --- | --- |
| `{{ }}`, `v-text`, `v-bind`, `v-on`, `v-if` / `v-else-if` / `v-else`, `v-for`, `v-show`, `v-once`, `v-memo`, `v-cloak`, `v-pre` | `v-memo` is accepted and changes nothing: only bindings whose values change run anyway |
| `v-bind="object"`, `v-on="object"`, `:[name]`, `@[name]` | On a control, only attributes and events it has. See [names from an object](#names-from-an-object) |
| `:key` | Another key builds the element or component again. Two rows of one `v-for` with the same key are reported in development |
| `<component :is>` | An imported or registered component, by value or by name. The name of a control is an error |
| `<slot>` | Named, dynamic (`#[name]`), conditional and repeated slots, scoped properties, fallback content |
| `v-model` | On controls and components, with names and custom modifiers on components. A control knows `.trim` and `.number`; for `.lazy`, use `:value` with `@submit` or `@change` |
| `class`, `style`, `v-show`, listeners and undeclared attributes on a component | Fall through to its single root element. `inheritAttrs: false` and `$attrs` work |
| `ref`, `useTemplateRef`, function refs, `ref` inside `v-for` | A component's ref is what it exposes. A control's ref has [commands](#commands-of-a-control) |
| `<style module>`, `useCssModule()`, `<style lang="scss">`, `src` on a block | The application installs the preprocessor. `<template lang>` is not supported |
| `defineOptions`, `defineExpose`, `defineModel`, `defineSlots`, the options API, `app.component()` | A render function is an error: what a component shows is its `<template>` |

Not offered, each with an error that says why: `v-html`, custom directives, `v-bind()` in `<style>` (use `:style`), and `.prop` / `.attr`.

Differences in behaviour:

- When an element has a listener of its own and one from an object, its own runs first, wherever they stand.
- A slot whose only content is a `v-if` that is false still counts as given, so the fallback does not show. Put the `v-if` on `<template #name>` instead.

### Names from an object

A release build links only the attributes a page can use, so the build has to see their names. It looks for them in the object literals and templates of the application's own scripts. A name that is only known at run time, for example one that comes from a server, may be missing from a release; a debug build warns when it meets one that a release would not have.

### Commands of a control

A control's `ref` has `focus()`, `blur()`, `select()`, `scrollIntoView()` and, on a `ScrollView`, `scrollTo(x, y)` or `scrollTo({ left, top })`. They run after what changed is in the tree, and `nextTick()` waits for that too. There are no elements behind a ref: no `offsetWidth`, no `querySelector`.

## Icons and Rust components

### Icons go by name

```vue
<Icon icon="search" />
<IconButton :icon="open ? 'chevron-down' : 'chevron-right'" label="Expand" @click="open = !open" />
```

```rust
use nana_ui::icons_tabler;

Script::builder(ui::BUNDLE, ui::CONTROLS).icon("heart", icons_tabler::HEART)
```

- The framework's own interface icons (`search`, `settings`, `chevron-right` and so on) are written by name, by the rules of `Icon::parse_name`. Every application already holds that table, so they add nothing.
- The application names any other icon with `icon(name, icon)`. `icons_tabler` above is the `icons-tabler` feature of `nana-ui`. Only named ones are linked, not the whole Tabler catalogue. Scripts on one thread share the names.
- A script may work a name out, so **a wrong name is reported only at run time**: the message has the file, line, column and the name, and the icon stays as it was.

### Rust components in templates

A function marked `#[component]` is a tag. `build.rs` names the file and its module path; nothing is registered one by one:

```rust
// src/widgets.rs
#[component]
pub fn score_card(
    player: impl IntoProp<Player>,
    #[prop(default = "pts".to_owned())] unit: String,
    on_pick: impl Fn(Player) + Send + 'static,
    header: impl IntoView,
    children: impl IntoView,
) -> impl IntoView { /* … */ }
```

```rust
// build.rs
nana_ui_script_build::Bindings::new("dist")
    .components("src/widgets.rs", "crate::widgets")
    .build()
```

```vue
<ScoreCard :player="player" @pick="picked = $event.name">
  <template #header><Text>This round</Text></template>
  <Text>{{ picked }}</Text>
</ScoreCard>
```

The generator reads the signature, by the same rules as [components in `view!`](/reference/reactive-view#component-props):

| Parameter | In a template |
| --- | --- |
| `impl IntoProp<T>` | A property. A new value updates the component in place |
| A plain type `T`, `impl Into<String>` | A property. A new value **builds the component again**, and its own state is lost |
| `on_pick: impl Fn()`, `impl Fn(T)` | `@pick`; `$event` is the value |
| `impl IntoView`, `AnyView` | `children` is the default slot, any other a named slot; empty when left out |
| `row: impl Fn(Row) -> AnyView + Send + Sync + 'static` | A scoped slot: `#row="{ name, points }"` reads the value the component passes. `Row` implements `Into<Value>` |
| `model_value` with `on_update_model_value` | `v-model` |

- A parameter with `#[prop(default)]` and an `Option<T>` may be left out. `undefined` and `null` both count as left out.
- A missing property, a misspelt name, and an event or slot that does not exist fail to compile, with line and column. The components are in `controls.d.ts` too, for Volar; the application's own types are `any` there.
- A type of the application's own works as a property once it implements `FromScript`, and as an event's value once it implements `Into<Value>`. A value of the wrong shape at run time is reported; an `impl IntoProp<T>` property already on screen keeps its last good value.
- What a script cannot give (`Signal`, `&'static str`, a closure that returns something) is an error where it is used, which says what to write instead.
- Only functions at the top level of the file that are not private are read. A component cannot have the name of a built-in control.
- A release binds only the components its templates use. A debug build binds the whole file, so every component in it needs types with a conversion; a newly written Rust component needs a build before a template can use it.
- A scoped slot is always given, so its `<template>` takes no `v-if`; put the condition inside.
- `class`, `style` and `v-show` cannot go on a Rust component's tag.

`examples/ts-script/src/widgets.rs` and `tests/ui/Widgets.vue` are a running example.

## `:style` and event modifiers

```vue
<Row class="bar" style="height: 8px" :style="{ width: percent + '%', opacity: dim ? 0.4 : 1 }" />
<Text :style="[base, wide && { maxWidth: `calc(100% - ${gap}px)` }]">Title</Text>
<Button @click.ctrl="openInNewTab" @click.exact="open">Open</Button>
```

Objects, arrays, strings and a `computed` from the script all work, with names in camel case or with hyphens.

- It cascades as in CSS: `:style` wins over classes and `style="…"`. `undefined`, `null`, `false` and an empty string leave the property out, so it goes back to what the classes say. A `transition` in a class applies to it too.
- A computed value can be a number, a length (`px`, `%`, `em`, `rem`, viewport units, `calc(50% + 4px)`), a `#rgb` / `rgb()` / `hsl()` colour or a 2D `transform`. A plain number for a length means `px`, which is more lenient than a browser.
- Any other value must be a **whole** string literal, in the template or in the application's own scripts: `'flex-end'`, `'1px solid red'`, `'var(--nana-accent)'`. One put together at run time, such as `` `1px solid ${color}` ``, is refused; use `borderColor`.
- A mistake in a name or a literal written in the template fails the build with its line and column. A wrong computed value is reported at run time, and the property falls back to the classes. That includes names and keywords that come from a server: map them in a script first.
- `transition`, `animation` and custom properties (`--x`) belong in `<style>` only.

| Modifier | What it does |
| --- | --- |
| `.once` | As in Vue. Also on the events a component emits |
| `.ctrl`, `.shift`, `.alt`, `.meta`, `.exact` | Look at the keys held when the event happened; they work on every control event |
| `.stop`, `.self` | Allowed, without effect: an event reaches the innermost control that takes it and does not bubble |
| `.prevent`, `.capture`, `.passive`, mouse buttons, key names such as `.enter` | A compile error that says why. Enter in a field is `@submit` |

The script layer has no table of CSS properties. The build has the CSS engine compile each property in use with a probe value, and puts a variable where the probe's value stands; if a second value does not give what the engine gives, no code is made. A property the engine gains therefore needs no entry here, and a release holds only the properties in use. `El::css_with`, which composes the result at run time, is an ordinary public method that knows nothing of JavaScript.

## Built-in components

### `<Transition>` and `<TransitionGroup>`

```vue
<Transition name="pop"><Text v-if="open">Saved</Text></Transition>
<TransitionGroup tag="Column" :gap="4" name="fade" :move="150">
  <Row v-for="item in items" :key="item.id">…</Row>
</TransitionGroup>

<style>
.pop-enter-from, .pop-leave-to { opacity: 0; transform: translateY(8px); }
.pop-enter-active { transition: opacity 120ms ease-out, transform 160ms; }
.pop-leave-active { transition: opacity 80ms; }
</style>
```

- The classes are Vue's: `-enter-from`, `-enter-active`, `-leave-to`, `-leave-active` and `-move`. Of `-from` and `-to`, only `opacity` and `transform` play.
- Without such classes these names work: `fade` (also when there is no name), `slide-up`, `slide-down`, `slide-left`, `slide-right` and `scale`.
- `duration` sets the time: a number, or `{ enter, leave }`. `move` is the time a moved row takes. The framework plays all of it; no JavaScript runs per frame.
- The rows of a `<TransitionGroup>` need a `:key`.
- `<Transition>` holds one element with `v-if`, or `:key`, or a `<component :is>`, or a `<KeepAlive>`.
- `name`, `duration`, `move` and `tag` are written out in the template, not computed.
- Compile errors: `mode` (the old element always leaves in its place while the new one enters), `appear`, `css`, the hook events such as `@enter`, and `v-show` as the condition.

### `<KeepAlive>`

`include`, `exclude` and `max` work as in Vue, and `onActivated` / `onDeactivated` are called. A hidden view keeps its elements, its scroll position and its state. As in Vue, its own effects go on running in the background. `max` is a number in the template. Around a `<KeepAlive>`, a `<Transition>` plays only the entering: a kept view goes aside at once.

### `<Teleport>`

`to` is `"body"` (the top of the page) or the template ref of an element; there are no selectors. While the ref is empty, or with `disabled`, the content stays where it was written. The content keeps its state when the target changes.

### `<Suspense>`, async `setup` and `defineAsyncComponent`

- `await` in `<script setup>` works, inside a `<Suspense>` or without one. A component shows once its setup is through.
- `<Suspense>` shows `#fallback` until everything inside has loaded, then emits `resolve`. What starts to load later does not bring the fallback back, and **the old content does not wait for the new**: when `:is` changes to another async component, its place is empty until that has loaded. Vue keeps the old one there.
- Anything inside counts, however deep. A component that goes away no longer counts, and nobody waits for what is in `#fallback`.
- There is no `timeout`.
- The content is built while the fallback shows. **`onMounted` of a component that is ready runs at once**, not when the content appears.
- `defineAsyncComponent` takes `loader`, `loadingComponent`, `errorComponent`, `delay`, `timeout`, `suspensible` and `onError`. All scripts ship in one bundle, so it delays running a component, not downloading it.
- An async `setup` beside `data`, `computed`, `methods` or `watch` options is an error.

### `<ErrorBoundary>`

Vue leaves this one to applications; here it is built in, because a Rust component can fail too.

```vue
<ErrorBoundary>
  <Report :id="id" />
  <template #fallback="{ errors, reset }">
    <Text>{{ errors[0].message }}</Text>
    <Button @click="reset()">Try again</Button>
  </template>
</ErrorBoundary>
```

It catches every error of what shows inside it: expressions and handlers, `setup`, hooks and watchers of components, and Rust components. An error in the fallback goes to the next boundary. The content that failed stays, hidden, until `reset()`; the same message counts once.

 `reset()` builds the content again. Without a `#fallback`, errors go on to the next boundary, and at the end to the log; the rest of the page goes on.

## Attributes that are objects

`controls.d.ts` has the exact type of each. Field names are in camel case. A wrong value is reported at run time and the attribute keeps what it had.

| Attribute | Value |
| --- | --- |
| `TreeView` `nodes`, `selection` | `{ id, label?, icon?, disabled?, expanded?, children? }[]`; a key, a list of keys or `null` |
| `Breadcrumb` `items` | `(string \| { label, tone?, interactive? })[]` |
| `ColorField` `value`, `SizeField` `value` and `presets` | A CSS colour, given back as hex; `[width, height]`, `([w, h] \| { value, label?, disabled? })[]` |
| `Slider` `ticks`, `MediaTransportBar` `markers` | `(number \| { value, … })[]` |
| `Dialog` `initial-focus`, `close-policy` | `'surface'` or `'first-action'`; `{ closeOnEscape?, closeOnOutside?, closeDisabled? }` |
| `Tooltip` `config` | `{ placement?, delayMs?, gap?, viewportPadding?, maxWidth?, overlayMount? }`; `maxWidth` is read once |
| `ActionMenuItem` `mark` | `'command'`, `{ check }` or `{ radio }` |
| `Video` `media-time` | Seconds, or `{ origin?, inPoint?, rate?, outPoint? }` |

- Giving `TreeView` a new list of nodes also sets which are expanded, from `expanded`.
- `ColorField`, `SizeField` and the selection of a `TreeView` have no `v-model`: bind the value and listen for the event.
- Closed to scripts: `Dialog` `surface_painter`, `SidebarRow` `tools_presence` and the `@select` of a `List`.

## Web APIs

`fetch`, `Headers`, `Request`, `Response`, `AbortController`, `AbortSignal`, `URL`, `URLSearchParams`, `TextEncoder`, `TextDecoder` (UTF-8 only), `Event`, `EventTarget`, `DOMException`, `structuredClone`, `queueMicrotask`, `performance.now`, `atob` and `btoa`. A bundle holds only those its scripts mention.

`fetch` is refused until the host allows it, origin by origin, with the same [`FetchPolicy`](/guide/scaling/fetch) as Rust code:

```rust
Script::builder(ui::BUNDLE, ui::CONTROLS).fetch(host)
```

- A response arrives whole: there is no `response.body` stream, `Blob` or `FormData`. axios and ky work; ofetch needs streams and does not.
- `redirect: "error"` and `"manual"` throw.
- A rejection nobody handles is logged, with the place in the `.vue` or `.ts` file. Messages of a release build name places in the bundle; its source maps are written beside it, are not shipped, and `npx source-map-cli resolve` reads them.
- In a release, `toString()` of a function does not show its source.
