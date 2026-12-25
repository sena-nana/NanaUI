# TypeScript scripts: design (prototype)

Let a `.vue` file hold `<script setup lang="ts">` and show an edit at once, without the interface between the two becoming a cost for every later change to the framework.

**Status.** There is a prototype: `nana-ui-script`, `nana-ui-script-build` and the example `examples/ts-script`. It is not published and its API may change. The [results](#results) were measured on 2026-12-25; [what is missing](#what-is-missing) lists what cannot be written yet.

## Goals and hard constraints

If any of the four cannot be met, the design changes; the constraint is not relaxed.

1. **Tree shaking keeps working.** A release links only the controls and attributes its TS templates use, as finely as `view!` does.
2. **Existing abilities are untouched.** For an application without scripts, the dependency graph, the binary and the cost of a frame stay the same. `view!` and `lang="rust"` do not change.
3. **The JavaScript is what a front-end developer expects.** Syntax, reactivity, async ordering and editor support match Vue, with no NanaUI-specific JavaScript to learn.
4. **The interface does not grow with the framework.** Adding a control, or changing layout or painting, needs no change in the script layer.

Out of scope: a DOM, a WebView, a second UI tree, and a script ABI that outlives an application version. Scripts are the application's own code, built and shipped with it. Untrusted plugin UI keeps using `nana-ui-template`.

## The central decision: JavaScript owns values, Rust owns the UI

JavaScript owns state and logic. It only gives out values and receives events. Template structure, controls, styles, layout and virtual lists all stay in Rust.

```text
Foo.vue
 ├ <script setup lang="ts">     ┐
 ├ template expressions {{ a.b }} ┴→ JS engine + @vue/reactivity
 │                                   ↑↓ values and events only
 ├ structure of <template> ────→ template executor (Rust)
 └ <style> ────────────────────→ nana-ui-css (build time or development)
                                    ↓
                    existing view functions, Signal → UiWorld
```

Two alternatives were considered:

| Approach | What the interface grows with | Why not |
| --- | --- | --- |
| JavaScript calls control APIs | Controls × attributes × events | Every new control needs bindings, which breaks constraint 4 |
| A Vue custom renderer (`createElement`, `patchProp`, …) | A fixed set of operations, but attributes become untyped strings | A second, virtual DOM in JavaScript; virtual lists, `each` and scoped styles all need connecting again |

### The boundary protocol

Every binding in a template has a numbered slot, which is a `Signal` in Rust. The whole protocol is six operations:

| Direction | Operation | Purpose |
| --- | --- | --- |
| Rust → JS | `open(scope, block, key, props)` | Make the scope of a component, branch or row; returns the initial slot values |
| Rust → JS | `event(scope, handler, payload, keys)` | Something the user did |
| Rust → JS | `close(scope)` | Release a scope |
| Rust → JS | `settle(call, result)` | An async capability finished |
| JS → Rust | `commit([(slot, value), …])` | The values one flush changed, as one batch |
| JS → Rust | `call(capability, args)` | Call something the host registered |

- Rust decides when `v-if` and `v-for` build a branch or row, and then calls `open`. A virtual list therefore runs JavaScript only for the rows it builds.
- JavaScript never calls Rust directly. `commit`, `call`, timers and `console` go into an outbox. After each call Rust drains the microtasks, takes the outbox, and then runs the existing `flush_reactive`.
- The prototype has a few more entries, none about controls: `mounted` (the component is in the tree; runs `onMounted`), `timer`, and `detach`, `snapshot` and `resume` for hot reload.
- A template `ref` gives JavaScript an opaque handle (not in the prototype). The commands it takes, such as `focus()`, are listed in the control table rather than written per control.
- Scrolling, animation, layout and painting never call JavaScript.

The protocol has no notion of a control, a style or a layout, so changes to those parts of the framework do not reach it.

## Control bindings come from the existing table

`nana-ui-view-schema` already lists the built-in controls with their tags, attributes, events and `v-model`. `runtime`, `widgets`, `shell` and the template compiler all expand it. The script layer expands it once more, into binding code, template checks and `.d.ts` files.

| Framework change | Work in the script layer |
| --- | --- |
| A new control whose attributes have known types | None |
| A new attribute type | One value conversion, or a mark that scripts cannot use it |
| Layout, painting, animation, GPU | None |
| A control renamed or an attribute removed | None; each use fails when its template is compiled |
| Things outside the table (Dock, Workspace, …) | Closed by default; an application wraps what it needs in a [Rust component](#rust-components-in-templates) and registers that |

In the prototype, an enum such as `kind="ghost"` has one line of words in `bind.rs`; a new variant that is left out there fails to compile.

The cost is not zero. The table has about 65 attribute types. Booleans, text and numbers make up about three quarters of all attributes; icons, `SelectOption`, tree nodes and the like need one conversion each (tree nodes have none yet).

Event names follow a rule too: `Activate` is `click` in the TS dialect everywhere, with no alias written per control.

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
| `model_value` with `on_update_model_value` | `v-model` |

- A parameter with `#[prop(default)]` and an `Option<T>` may be left out. `undefined` and `null` both count as left out.
- A missing property, a misspelt name, and an event or slot that does not exist fail to compile, with line and column. The components are in `controls.d.ts` too, for Volar; the application's own types are `any` there.
- A type of the application's own works as a property once it implements `FromScript`, and as an event's value once it implements `Into<Value>`. A value of the wrong shape at run time is reported; an `impl IntoProp<T>` property already on screen keeps its last good value.
- What a script cannot give (`Signal`, `&'static str`, a closure that returns something) is an error where it is used, which says what to write instead.
- Only functions at the top level of the file that are not private are read. A component cannot have the name of a built-in control.
- A release binds only the components its templates use. A debug build binds the whole file, so every component in it needs types with a conversion; a newly written Rust component needs a build before a template can use it.
- `class`, `style` and `v-show` cannot go on a Rust component's tag, and its slots pass nothing to the template.

`examples/ts-script/src/widgets.rs` and `tests/ui/Widgets.vue` are a running example.

### `:style` and event modifiers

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

## Constraint 1: tree shaking

Tree shaking rests on one rule today: the code of a control type nobody creates is never referenced (see [registration on demand](/reference/reactive-view#control-level-tree-shaking-on-demand-registration)). A release therefore cannot hold a table of every control by name.

In a release build the tags and attributes in TS templates are known, so the build script generates only the bindings they use:

```rust
// Generated at build time, in outline
match tag {
    "Button" => { /* label, disabled, @click */ }
    "TextInput" => { /* value, placeholder, @input */ }
    _ => None,
}
```

- Controls and attributes nobody wrote are not referenced, and the linker drops them as before.
- `<component :is>` can switch between imported components. Naming a built-in control with a run-time string is a compile error, because it would force every control to be linked.
- The full table exists only in debug builds; `nana-ui-script-build` decides by `PROFILE`.
- The template executor is the same code in development and release; only the table differs in size. This keeps the two from behaving differently.
- The bundler shakes the JavaScript.

## Constraint 2: existing abilities are untouched

- The leaf crate `nana-ui-script` and its build-time half `nana-ui-script-build`, which no framework crate may depend on. Delete them and the rest still compiles.
- `nana-ui-runtime` gains no JavaScript branch, callback or feature. The script layer uses the public view interface, `El::css_with` for [`:style`](#style-and-event-modifiers) included. The one exception is `FieldText` from `__framework`, which turns text into an attribute's value; `widgets` and `shell` use it too.
- The Rust compiler still rejects `lang="ts"`; TS files go through their own compiler, so this is purely an addition. A Rust view can hold a TS view, and a TS template can [use Rust components](#rust-components-in-templates). The latter relies on hidden names `#[component]` generates, which the example's tests guard.
- A script that throws affects its own component only. One that runs past its time limit is interrupted by the engine, and the Rust UI keeps going.
- A release runs no CSS engine: styles are compiled to data at build time. The contract that only `nana-ui-template` runs `nana-ui-css` in a shipped application still holds.

## Constraint 3: what a front-end developer expects

This component should run as it is:

```vue
<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { useTodos } from './stores/todos'

const props = defineProps<{ userId: string }>()
const emit = defineEmits<{ select: [id: string] }>()

const todos = useTodos()
const draft = ref('')
const empty = computed(() => !draft.value.trim())

onMounted(() => todos.load(props.userId))
</script>

<template>
  <TextInput v-model="draft" />
  <Button :disabled="empty" @click="todos.add(draft)">Add</Button>
  <TodoItem v-for="t in todos.list" :key="t.id" :todo="t"
            @select="emit('select', t.id)" />
</template>
```

| Part | How |
| --- | --- |
| Reactivity and components | The official `@vue/runtime-core`, unmodified: `ref`, `watch`, lifecycle hooks, `provide` / `inject`, `nextTick` and component instances are Vue's own |
| `import … from 'vue'` | The same package; only `createApp().mount()` is replaced, to hand mounting to Rust |
| `<script setup>` macros | The official `@vue/compiler-sfc`, not an imitation |
| Types | Stripped at build time; checked by `vue-tsc` and Volar, with control types from the generated `.d.ts` |
| Async and web APIs | `Promise`, `setTimeout`, `setInterval` and `console` are there; `fetch`, `AbortController` and `URL` are not. `fetch` is to go through the host's [`FetchPolicy`](/guide/scaling/fetch) |
| Ecosystem | npm packages that do not touch the DOM work; Pinia is a case that must pass |
| Errors | Template errors carry the line and column in the `.vue` file. Source maps for scripts are not built |

The first plan was a hand-written `vue` layer. The prototype shows none is needed: component instances are made through the `ssrUtils` Vue itself exports. That is not a stable API, so the example's tests guard it when Vue is upgraded.

**The boundary is that there is no DOM.** `document`, `window` and `querySelector` do not exist, and the type configuration leaves them out, so the editor already reports them. Tags stay `<Button>` and `<TextInput>`. `<div>` and `<input>` are not offered as aliases, because people would then expect all of HTML's behaviour.

## Fast iteration

| Change | What happens |
| --- | --- |
| Values in styles | JavaScript state and the mounted elements stay; they are updated in place |
| Template, or in styles a class, a pseudo-class, a `transition`, `@keyframes`, an `@container` condition or a `style="…"` | JavaScript state stays; the view is rebuilt, without its focus and scroll position |
| Script | The component instance is rebuilt; each `ref` that can be serialized is restored by variable name, the rest reset |
| Rust | As today, see [hot reload in development](/reference/hot-reload) |

None of the three runs `cargo`. When scripts reload, the old engine's `onUnmounted` hooks do not run.

Hot reload of styles is behind the `dev` feature of `nana-ui-script`, which links the CSS engine: **do not turn it on in a shipped application**. Without it, styles are only what the build compiled. When the CSS has an error, nothing of that save takes effect, and the message names the file and the line. Some things are functions at run time and need a build: `@media`, `@font-face`, and in `@keyframes` colours, `filter` and a `transform` with relative lengths. A component that uses one keeps the last styles that worked, and a message asks for `cargo build`.

## Choosing the engine

**Use QuickJS-NG through `rquickjs`, with the engine alone compiled at `opt-level = 2`. Keep the lean build of Hermes as the fallback. Do not fork an engine.**

### Measurements

The load is the minified official `@vue/reactivity` 3.5.48: 1,000 deep reactive objects with an effect each, and a `computed` that filters 1,000 items. A second program runs Pinia with a custom renderer on `@vue/runtime-core`, to check component instances, `onMounted` and an async action.

The programs were built with this repository's `dist` settings (`opt-level = "z"`, fat LTO, stripped). The machine was a 4-core x86_64 Linux cloud container; times are the best of 7 rounds. Sizes are what is added to an empty program.

| Engine | Written in | Size added | One event plus effect | Filter 1,000 items | Load the script | Pinia |
| --- | --- | --- | --- | --- | --- | --- |
| QuickJS-NG 0.18 (rquickjs 0.15), `z` | C | 0.79 MiB | 2.8 µs | 4.1 ms | 2.7 ms | Passes |
| **Same, engine alone at `opt-level = 2`** | C | **1.10 MiB** | **2.0 µs** | **3.2 ms** | **1.7 ms** | Passes |
| Hermes, full (rusty_hermes 0.4.4) | C++ | 4.93 MiB | 1.2–1.7 µs | 1.9–3.1 ms | 6.9 ms | Passes |
| Hermes, lean, bytecode only | C++ | 2.54 MiB | Not measured | 1.2 ms | 1.0 ms, engine creation included | Not measured |
| Boa 0.22, `z` | Rust | 4.75 MiB | 11.5 µs | 18.3 ms | 8.5 ms | Passes |
| Boa 0.22, whole program at `opt-level = 3` | Rust | 7.88 MiB | 5.8 µs | 10.4 ms | 6.5 ms | Passes |
| Nova 1.0 | Rust | 5.10 MiB | — | — | — | Not reached |

Hermes is the prebuilt optimized engine `rusty_hermes` publishes, and it varied more between runs than the others. The filter time of lean Hermes is the mean of 200 calls.

A spot check of 17 language features and built-ins found these missing (none of the four has `Intl` by default on Linux):

| Engine | Missing |
| --- | --- |
| QuickJS-NG | `Temporal` |
| Hermes | The temporal dead zone check of `let`, `Array.fromAsync`, `using`, `Temporal`. A fresh `let` for each loop iteration and async generators each need a switch turned on |
| Boa | `Array.fromAsync`, `using` |
| Nova | Lookaround and backreferences in regular expressions; the minified script did not finish in 12 seconds, and the unminified one panicked with `not yet implemented` |

### What this says about each engine

- **QuickJS-NG: the choice.** The smallest, with the most complete language in the spot check, and it runs source in development and release alike. The engine is plain C, with interruption and a memory limit.
- **Hermes: the fallback.** The fastest, and React Native's default engine. It costs about 1.4 MiB more, needs the C++ runtime library, has no prebuilt package for mobile platforms (they build from source with CMake), and its `let` departs from the language. If the prototype shows QuickJS is too slow, switch to it.
- **Boa: the most reliable of the Rust engines.** It runs Vue and Pinia in full, and the project reports passing 95.6% of test262, though its README still calls it experimental. Built with the product's settings it is about 6 times slower than the chosen QuickJS build and 3.7 MiB larger, and it brings about 170 transitive dependencies.
- **Nova: not usable yet.** It cannot finish this load. Added to a new project, the dependencies resolved by default do not compile either; it needs its own lock file.
- **Brimstone: not measured.** Its README says it is not ready for production, and it is not published on crates.io.
- **V8, JavaScriptCore, SpiderMonkey: not measured.** Engines with a JIT are an order of magnitude larger and costlier to build, and iOS does not let ordinary applications use a JIT.
- **MicroQuickJS: ruled out.** Its README says it supports a subset close to ES5, which is not enough for Vue 3.

### Why not modify a Rust engine

Only Boa could be the starting point (its licence is Unlicense or MIT). The reasons not to:

- **Little to cut.** Turning off all of Boa's default features, `Temporal` included, takes it from 4.75 to 4.06 MiB, still nearly 4 times QuickJS, at the same speed.
- **The gap is in the core.** Closing it means changing the value representation, property access caches, bytecode and GC, which is maintaining an engine for good. The engine, parser and GC crates alone are about 187,000 lines, tests included.
- **It works against constraint 4.** A long-term burden is exactly what this design avoids. The wgpu fork buys core rendering abilities; a JavaScript engine fork buys nothing particular to NanaUI.

What pure Rust really offers is easy cross-compilation and memory safety. The prototype checks the first for QuickJS on each platform. The second is a limited risk, since only the application's own scripts run.

### Keeping the engine replaceable

Engine code stays in one private module of `nana-ui-script`, which implements the six operations above, microtasks, interruption and a memory limit. There is no public engine interface and no support for two engines at once. If Boa matures, replacing that module is enough; neither applications nor the framework notice.

Bytecode is not a format that crosses versions. QuickJS bytecode is tied to the engine version and is not validated when loaded, so it may only come from the same build and ship with the application.

## Risks and costs

| Item | Handling |
| --- | --- |
| JavaScript takes time on the UI thread | `v-model` and input methods need synchronous answers, so JavaScript runs on the UI thread. It has a time limit, and heavy work goes to async capabilities in Rust |
| Large lists | Filtering 1,000 items through deep reactive proxies takes the engine about 3 ms, and about 8 ms to a laid-out frame. Use `shallowRef` for large data, or filter in Rust |
| Fixed size | The example with scripts is 1.22 MiB larger, which covers the engine, Vue, Pinia and the template executor. The engine, Vue and the executor do not grow with the number of controls |
| Cross-compilation | See item 6 of the [results](#results); iOS and OHOS are not checked yet |
| `Intl` | The engine has none. When needed, wrap the framework's ICU support as a host capability instead of linking a second ICU |
| Existing documentation | [Coming from Vue](/guide/from-vue) says there is no JavaScript runtime; change it when this is built |

## CI constraints

- `check-engine-boundary.py`: no workspace crate but the example depends on `nana-ui-script` or `rquickjs`, and without `dev` `nana-ui-script` does not link the CSS engine. **In place.**
- `check-dist-size.py`: the size baseline of `reactive-sfc` does not move; a TS example gets its own baseline (not added yet).
- The Rust and TS versions of one page link the same set of controls (checked by hand for now).
- No control name appears in the source of `nana-ui-script`; the generated `controls.d.ts` is committed with the example, so a change to it shows up in review.

## Prototype and acceptance

Scope: a TS page with `v-model`, `v-if`, a child component and a virtual list of 1,000 rows (`examples/ts-script/ui`), and the same page in Rust (`twin`).

```bash
cd examples/ts-script
npm ci
npm run dev
```

In a second terminal, from the repository root:

```bash
NANA_UI_DEV=examples/ts-script/target/ui cargo run -p ts-script --features dev
```

Edit a template, a script or a style in `ui/` and the window follows. `npm run build` writes the `dist/` that is committed, so a plain `cargo build` needs no Node. `npm run check` checks types with `vue-tsc`.

### Results

On a 4-core x86_64 Linux cloud container, with the `dist` profile.

| # | Requirement | Result |
| --- | --- | --- |
| 1 | `reactive-sfc`, without scripts, does not change | **Met.** Its dependency graph has none of the new packages. The source of the framework crates it links had not changed at acceptance; `nana-ui-runtime` later gained `El::css_with` for `:style`, which it does not call. `nana-ui-view-codegen`, which runs at build time, also gained functions it does not call. The old version was not built again to compare |
| 2 | The TS and Rust versions link the same controls | **Met.** The types that implement `ComponentView` are the same in both binaries, and neither has unused controls such as `Select` or `Dialog` |
| 3 | A new attribute or control needs no change in the script layer | **Met.** With `read_only` listed on `TextInput` for a trial, it could be bound with the script layer untouched. With `Switch` taken out of the table, the template failed to compile with its line and column; put back, it worked at once |
| 4 | The example runs as it is, with Pinia unchanged | **Met.** Pinia 4.1.1 and Vue 3.5.48 are the packages from npm |
| 5 | Times are measured | See the next table |
| 6 | QuickJS compiles for every platform | **In part.** The engine's C sources compile with the clang that comes with Zig for Windows (x86_64 and aarch64, GNU ABI), macOS (x86_64 and aarch64) and Linux aarch64. Nothing was linked or run on those systems, and MSVC was not tried. On Android arm64, with NDK r27c, the script layer compiles and the engine links into a shared library; it was not run on a device. iOS and OHOS are unchecked for lack of their SDKs. `rquickjs` ships no bindings for these three, so the build machine needs libclang |

From an action to a laid-out frame, without GPU painting, 1,000 items in the list, medians in milliseconds:

| | Mount and load | Type a character | Filter the list | Toggle an item | Scroll 1 row | Scroll 5 rows |
| --- | --- | --- | --- | --- | --- | --- |
| Rust | 4.1 | 0.03 | 2.9 | 2.0 | 0.9 | 1.6 |
| TypeScript | 30.9 | 0.04 | 8.0 | 2.5 | 1.2 | 2.4 |

- Mounting in TS includes 8.6 ms to create the engine and run Vue, Pinia and the page's scripts.
- Stripped, the TS binary has 15,597,168 bytes and the Rust one 14,281,600: **1.25 MiB** more.
- Hot reload has two parts. From reload to a laid-out frame alone: 13.6 ms for a template, 54.0 ms for a script. From saving the file until the new code is in effect, measured in a debug window: about 0.1 s for a template, 0.15–0.18 s for a script and 0.1 s for a style. That includes compiling and a 50 ms poll, but not the frame that follows.

**Conclusion: stay with QuickJS.** Every interaction in the table fits in one 60 Hz frame (16.7 ms). The heaviest, filtering 1,000 items, takes about 2.8 times as long as in Rust. For larger lists of that kind, use `shallowRef` or filter in Rust.

### What is missing

A template that uses something unsupported fails to compile, with its line and column, unless the table says otherwise.

| Area | Not supported |
| --- | --- |
| Controls | Attributes whose values are Rust types such as tree nodes and breadcrumbs |
| Templates | `ref` on a control, modifiers of `v-model`, `class` / `style` on a component's tag, custom directives |
| Built-in components | `KeepAlive`, `Teleport`, `Transition`, `Suspense` |
| Components | Components registered globally with `app.component()`; scoped slots of a Rust component |
| Web APIs | `fetch`, `URL`, `AbortController` (these fail at run time) |
| Development | Source maps for scripts |
