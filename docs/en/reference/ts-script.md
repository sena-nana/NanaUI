# TypeScript scripts (proposal)

Let a `.vue` file hold `<script setup lang="ts">` and show an edit at once, without the interface between the two becoming a cost for every later change to the framework.

**Status.** A proposal; nothing is built. The repository has no JavaScript engine and no `lang="ts"` today. The sizes and times under "Choosing the engine" were measured on 2026-12-25 with separate small programs. Everything else is design, and what is marked "to verify" is for the [prototype](#prototype-and-acceptance) to answer.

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
| Rust → JS | `event(scope, handler, payload)` | Something the user did |
| Rust → JS | `close(scope)` | Release a scope |
| Rust → JS | `settle(call, result)` | An async capability finished |
| JS → Rust | `commit([(slot, value), …])` | The values one flush changed, as one batch |
| JS → Rust | `call(capability, args)` | Call something the host registered |

- Rust decides when `v-if` and `v-for` build a branch or row, and then calls `open`. A virtual list therefore runs JavaScript only for the rows it builds.
- After each input event the microtasks are drained, then `commit` runs, then the existing `flush_reactive`. Nodes are up to date after `await nextTick()`.
- A template `ref` gives JavaScript an opaque handle. The commands it takes, such as `focus()`, are listed in the control table rather than written per control.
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
| Things outside the table (Dock, Workspace, …) | Closed by default; an application wraps what it needs in a Rust component and registers that |

The cost is not zero. The table has about 65 attribute types. Booleans, text and numbers make up about three quarters of all attributes; icons, `SelectOption`, tree nodes and the like need one conversion each.

Event names follow a rule too: `Activate` is `click` in the TS dialect everywhere, with no alias written per control.

## Constraint 1: tree shaking

Tree shaking rests on one rule today: the code of a control type nobody creates is never referenced (see [registration on demand](/reference/reactive-view#control-level-tree-shaking-on-demand-registration)). A release therefore cannot hold a table of every control by name.

In a release build the tags and attributes in TS templates are known, so the build script generates only the bindings they use:

```rust
// Generated at build time
script_controls! {
    Button    { label, disabled, @click }
    TextInput { value, placeholder, @input }
}
```

- Controls and attributes nobody wrote are not referenced, and the linker drops them as before.
- `<component :is>` can switch between imported components. Naming a built-in control with a run-time string is a compile error, because it would force every control to be linked.
- The full table exists only in development builds, supplied by `nana-ui-dev`, which already refuses to compile in a release.
- The template executor is the same code in development and release; only the table differs in size. This keeps the two from behaving differently.
- The bundler shakes the JavaScript.

## Constraint 2: existing abilities are untouched

- A new leaf crate, `nana-ui-script`, that no framework crate may depend on. Delete it and the rest still compiles.
- `nana-ui-runtime` gains no JavaScript branch, callback or feature. The script layer uses the public view interface, as an application does.
- `lang="ts"` is an error today, so it is purely an addition. Rust and TS components can nest in each other.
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
| Reactivity | The official `@vue/reactivity`, unmodified |
| `import … from 'vue'` | A thin implementation that adds lifecycle hooks, `provide` / `inject`, `nextTick`, component instances and plugin installation, checked against Vue's own tests for them |
| `<script setup>` macros | The official `@vue/compiler-sfc`, not an imitation |
| Types | Stripped at build time; checked by `vue-tsc` and Volar, with control types from the generated `.d.ts` |
| Async and web APIs | `Promise`, `setTimeout`, `fetch`, `AbortController`, `URL`, `console`; `fetch` goes through the host's [`FetchPolicy`](/guide/scaling/fetch) |
| Ecosystem | npm packages that do not touch the DOM work; Pinia is a case that must pass |
| Errors | Source maps point back to the line and column in the `.vue` file |

The thin `vue` layer follows Vue's API, not NanaUI's, so framework updates do not reach it. Whether the component instances of the official `@vue/runtime-core` can be used directly, which would remove this layer, is to verify.

**The boundary is that there is no DOM.** `document`, `window` and `querySelector` do not exist, and the type configuration leaves them out, so the editor already reports them. Tags stay `<Button>` and `<TextInput>`. `<div>` and `<input>` are not offered as aliases, because people would then expect all of HTML's behaviour.

## Fast iteration

| Change | What happens |
| --- | --- |
| Template or styles | JavaScript state stays; the component's view is rebuilt |
| Script | The component instance is rebuilt; each `ref` that can be serialized is restored by variable name, the rest reset |
| Rust | As today, see [hot reload in development](/reference/hot-reload) |

The first two do not run `cargo`.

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
| Large lists | Filtering 1,000 items through deep reactive proxies takes about 3 ms. Use `shallowRef` for large data, or filter in Rust |
| Fixed size | An application with scripts gains about 1.1 MiB of engine, plus Vue's run-time part and the template executor (to be measured). It does not grow with the number of controls |
| Cross-compilation | Windows, macOS, Android, iOS and OHOS all need checking; so far it was compiled on x86_64 Linux only |
| `Intl` | The engine has none. When needed, wrap the framework's ICU support as a host capability instead of linking a second ICU |
| Existing documentation | [Coming from Vue](/guide/from-vue) says there is no JavaScript runtime; change it when this is built |

## CI constraints

- `check-engine-boundary.py`: no framework crate depends on `nana-ui-script`, and the default dependency graph has no `rquickjs`.
- `check-dist-size.py`: the size baseline of `reactive-sfc` does not move; a TS example gets its own baseline.
- The Rust and TS versions of one page link the same set of controls.
- No control name appears in the source of `nana-ui-script`; the generated `.d.ts` is kept as a snapshot, so a change to it is reviewed.

## Prototype and acceptance

Scope: a TS page with `v-model`, `v-if`, a child component and a virtual list of 1,000 rows, and the same page in Rust.

1. `reactive-sfc`, which uses no scripts, has the same size and speed as now.
2. The TS and Rust versions link the same set of controls.
3. A new control whose attributes have known types needs no change in the script layer.
4. The example above runs as it is, with Pinia's source unchanged.
5. Times are measured for input, scrolling the virtual list, and from an edited template or script to the updated picture.
6. QuickJS compiles for every supported platform target.

If any of the first four fails, the design changes. If the fifth shows the engine is what is slow, measure again with lean Hermes.
