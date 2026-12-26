# TypeScript 脚本：能写什么（原型）

`<script setup lang="ts">` 的 `.vue` 文件能用哪些模板写法、属性和 Web API。工作原理和取舍见[设计文档](/reference/ts-script)。

两条规则管住这一页的大部分内容：

- Vue 3.5 有的，行为与 Vue 一致；不同之处写在下面的表里。
- 不能写的，编译页面时报错并给出行列；例外会在本页写明。

## 模板语法

| 写法 | 说明 |
| --- | --- |
| `{{ }}`、`v-text`、`v-bind`、`v-on`、`v-if` / `v-else-if` / `v-else`、`v-for`、`v-show`、`v-once`、`v-memo`、`v-cloak`、`v-pre` | `v-memo` 可以写，没有作用：本来就只更新值变了的绑定 |
| `v-bind="对象"`、`v-on="对象"`、`:[名字]`、`@[名字]` | 用在控件上时，只认它有的属性和事件。见[对象里的名字](#对象里的名字) |
| `:key` | 换了 key，元素或组件重建。同一个 `v-for` 里 key 重复，开发时会警告 |
| `<component :is>` | 导入或注册过的组件，给值或名字都行。写控件名是错误 |
| `<slot>` | 具名、动态（`#[名字]`）、带条件和循环的插槽，插槽属性，后备内容 |
| `v-model` | 控件和组件都能用；组件还支持带名字和自定义修饰符。控件认 `.trim` 和 `.number`；`.lazy` 改用 `:value` 加 `@submit` 或 `@change` |
| 组件标签上的 `class`、`style`、`v-show`、监听器和未声明的属性 | 落到它唯一的根元素上。`inheritAttrs: false` 和 `$attrs` 可用 |
| `ref`、`useTemplateRef`、函数 ref、`v-for` 里的 `ref` | 组件的 ref 是它暴露的内容。控件的 ref 有[几个命令](#控件的命令) |
| `<style module>`、`useCssModule()`、`<style lang="scss">`、块上的 `src` | 预处理器由应用自己安装。不支持 `<template lang>` |
| `defineOptions`、`defineExpose`、`defineModel`、`defineSlots`、选项式 API、`app.component()` | 渲染函数会报错：组件显示的内容就是它的 `<template>` |

不提供，并在报错里说明原因：`v-html`、自定义指令、`<style>` 里的 `v-bind()`（改用 `:style`）、`.prop` / `.attr`。

行为上的不同：

- 元素自己写了监听器，对象里又有一个时，总是自己写的先执行，与书写顺序无关。
- 插槽里只有一个为假的 `v-if`，仍算给了内容，所以不会显示后备内容。把 `v-if` 写在 `<template #名字>` 上即可。

### 对象里的名字

发布版只链接页面用得到的属性，所以构建时要看得见属性名。它从应用自己脚本里的对象字面量和模板里找。只有运行时才知道的名字（例如来自服务器）可能不在发布版里；debug 版遇到这种名字会警告。

### 控件的命令

控件的 `ref` 有 `focus()`、`blur()`、`select()`、`scrollIntoView()`，`ScrollView` 另有 `scrollTo(x, y)` 或 `scrollTo({ left, top })`。它们在改动进树之后执行，`nextTick()` 等的也是这个时刻。ref 背后没有元素：没有 `offsetWidth`，也没有 `querySelector`。

## 图标与 Rust 组件

### 图标按名字写

```vue
<Icon icon="search" />
<IconButton :icon="open ? 'chevron-down' : 'chevron-right'" label="展开" @click="open = !open" />
```

```rust
use nana_ui::icons_tabler;

Script::builder(ui::BUNDLE, ui::CONTROLS).icon("heart", icons_tabler::HEART)
```

- 框架自带的界面图标（`search`、`settings`、`chevron-right` 等）直接写名字，规则与 `Icon::parse_name` 相同。它们的名字表本来就在每个应用里，不增加体积。
- 其他图标由应用用 `icon(名字, 图标)` 登记。上例的 `icons_tabler` 需要打开 `nana-ui` 的 `icons-tabler`。只有登记过的会被链接，不会带入整个 Tabler 目录。同一线程的脚本共用这些名字。
- 名字可以由脚本算出来，所以**写错名字要到运行时才报错**：消息带文件、行列和写错的名字，图标保持原样。

### 在模板里用 Rust 组件

带 `#[component]` 的函数可以直接当标签用。`build.rs` 里写明文件和它的模块路径即可，不需要逐个登记：

```rust
// src/widgets.rs
#[component]
pub fn score_card(
    player: impl IntoProp<Player>,
    #[prop(default = "分".to_owned())] unit: String,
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
  <template #header><Text>本局</Text></template>
  <Text>{{ picked }}</Text>
</ScoreCard>
```

生成器读函数签名，规则与 [`view!` 的组件](/reference/reactive-view#组件属性)一致：

| 参数 | 模板里的写法 |
| --- | --- |
| `impl IntoProp<T>` | 属性。值变了，组件原地更新 |
| 普通类型 `T`、`impl Into<String>` | 属性。值变了，**组件重建**，内部状态丢失 |
| `on_pick: impl Fn()`、`impl Fn(T)` | `@pick`，`$event` 是那个值 |
| `impl IntoView`、`AnyView` | `children` 是默认插槽，其他是具名插槽；不写就是空 |
| `row: impl Fn(Row) -> AnyView + Send + Sync + 'static` | 作用域插槽：`#row="{ name, points }"` 读组件传来的值。`Row` 要实现 `Into<Value>` |
| `model_value` 加 `on_update_model_value` | `v-model` |

- 有 `#[prop(default)]` 的参数和 `Option<T>` 可以不写。`undefined` 和 `null` 都算没写。
- 必填属性漏写、名字写错、没有的事件或插槽，都在编译时报错并给出行列。`controls.d.ts` 里也有这些组件，供 Volar 检查；应用自己的类型在那里是 `any`。
- 应用自己的类型实现 `FromScript` 就能作属性，实现 `Into<Value>` 就能作事件的值。运行时的值不符合类型时会报错；已经显示的 `impl IntoProp<T>` 属性保持上一个有效值。
- 脚本给不了的参数（`Signal`、`&'static str`、有返回值的闭包）会在使用处报错，并说明改法。
- 只读取文件顶层的非私有函数。组件不能与内置控件重名。
- 发布版只绑定模板用到的组件。debug 版绑定整个文件，所以里面每个组件的类型都要有转换；新写的 Rust 组件要重新编译才能用。
- 作用域插槽总是算给了，所以它的 `<template>` 上不能写 `v-if`；把条件写在里面。
- Rust 组件的标签上不能写 `class`、`style` 和 `v-show`。

`examples/ts-script/src/widgets.rs` 和 `tests/ui/Widgets.vue` 是可以运行的例子。

## `:style` 与事件修饰符

```vue
<Row class="bar" style="height: 8px" :style="{ width: percent + '%', opacity: dim ? 0.4 : 1 }" />
<Text :style="[base, wide && { maxWidth: `calc(100% - ${gap}px)` }]">标题</Text>
<Button @click.ctrl="openInNewTab" @click.exact="open">打开</Button>
```

对象、数组、字符串和脚本里的 `computed` 都可以，属性名用驼峰或连字符。

- 层叠与 CSS 相同：`:style` 盖过类和 `style="…"`，`undefined`、`null`、`false` 和空串表示不设，回到类里的值。类里的 `transition` 对它同样有效。
- 算出来的值可以是数字、长度（`px`、`%`、`em`、`rem`、视口单位、`calc(50% + 4px)`）、`#rgb` / `rgb()` / `hsl()` 颜色和 2D `transform`。长度属性给纯数字时按 `px` 算，这一点比浏览器宽松。
- 其他值要**整个**写成字符串字面量，在模板或应用自己的脚本里都行，如 `'flex-end'`、`'1px solid red'`、`'var(--nana-accent)'`。运行时拼出来的 `` `1px solid ${color}` `` 不行，改用 `borderColor`。
- 模板里写明的属性名和字面量有错，构建时报错并给出行列。算出来的值有错要到运行时才报，该属性退回类里的值。来自服务器的属性名或关键字也属于这种情况，应先在脚本里写成对照表。
- `transition`、`animation` 和自定义属性 `--x` 只能写在 `<style>` 里。

| 修饰符 | 行为 |
| --- | --- |
| `.once` | 同 Vue。也能用在组件自己发出的事件上 |
| `.ctrl`、`.shift`、`.alt`、`.meta`、`.exact` | 看事件发生时按住的键，对所有控件事件有效 |
| `.stop`、`.self` | 可以写，没有作用：事件只到最里层接收它的控件，本来就不冒泡 |
| `.prevent`、`.capture`、`.passive`、鼠标键、`.enter` 等按键名 | 编译错误，并说明原因。输入框里的回车是 `@submit` |

脚本层没有写 CSS 属性表。构建时用探测值让 CSS 引擎编译每个用到的属性，再把结果里的探测值换成变量；换第二个值验证不一致就不生成。所以引擎新增的属性不用在这里登记，发布版也只有用到的属性。运行时合成用的 `El::css_with` 是普通的公开接口，与 JS 无关。

## 内置组件

### `<Transition>` 与 `<TransitionGroup>`

```vue
<Transition name="pop"><Text v-if="open">已保存</Text></Transition>
<TransitionGroup tag="Column" :gap="4" name="fade" :move="150">
  <Row v-for="item in items" :key="item.id">…</Row>
</TransitionGroup>

<style>
.pop-enter-from, .pop-leave-to { opacity: 0; transform: translateY(8px); }
.pop-enter-active { transition: opacity 120ms ease-out, transform 160ms; }
.pop-leave-active { transition: opacity 80ms; }
</style>
```

- 类名与 Vue 相同：`-enter-from`、`-enter-active`、`-leave-to`、`-leave-active` 和 `-move`。`-from` 和 `-to` 里只有 `opacity` 和 `transform` 会播放。
- 没写这些类时，可以用这几个名字：`fade`（不写 name 也是它）、`slide-up`、`slide-down`、`slide-left`、`slide-right`、`scale`。
- `duration` 设定时长：一个数字，或 `{ enter, leave }`。`move` 是行移动到新位置的时长。动画全由框架播放，不会每帧执行 JS。
- `<TransitionGroup>` 的行必须有 `:key`。
- `<Transition>` 里放一个带 `v-if` 或 `:key` 的元素，或 `<component :is>`，或 `<KeepAlive>`。
- `name`、`duration`、`move` 和 `tag` 要在模板里写明，不能是算出来的。
- 编译错误：`mode`（旧元素总是在原位离开，同时新元素进入）、`appear`、`css`、`@enter` 等钩子事件，以及用 `v-show` 作条件。

### `<KeepAlive>`

`include`、`exclude`、`max` 与 Vue 相同，`onActivated` / `onDeactivated` 会被调用。隐藏的视图保留元素、滚动位置和状态。与 Vue 一样，它自己的副作用在后台照常运行。`max` 要在模板里写成数字。外面套 `<Transition>` 时只播进场：被保留的视图会立刻收起。

### `<Teleport>`

`to` 是 `"body"`（页面顶层）或某个元素的模板 ref，没有选择器。ref 还是空的，或写了 `disabled` 时，内容留在书写的位置。换目标不会丢失内容的状态。

### `<Suspense>`、异步 `setup` 与 `defineAsyncComponent`

- `<script setup>` 里可以直接 `await`，外面有没有 `<Suspense>` 都行。setup 完成后组件才显示。
- `<Suspense>` 在内部全部加载完之前显示 `#fallback`，之后发出 `resolve`。后来才开始的加载不会让后备内容再出现，**旧内容也不会等新内容**：`:is` 换成另一个异步组件时，加载完之前那个位置是空的。Vue 会留着旧内容。
- 内部无论多深都算。被移除的组件不再算，`#fallback` 里的加载没有人等。
- 没有 `timeout`。
- 显示后备内容时，正文已经在建了。所以**已就绪的组件会立刻触发 `onMounted`**，而不是等正文出现。
- `defineAsyncComponent` 接受 `loader`、`loadingComponent`、`errorComponent`、`delay`、`timeout`、`suspensible` 和 `onError`。所有脚本在同一个包里，所以它推迟的是执行，不是下载。
- 异步 `setup` 与 `data`、`computed`、`methods`、`watch` 选项并用会报错。

### `<ErrorBoundary>`

Vue 把它留给应用自己写；这里内置，因为 Rust 组件也会失败。

```vue
<ErrorBoundary>
  <Report :id="id" />
  <template #fallback="{ errors, reset }">
    <Text>{{ errors[0].message }}</Text>
    <Button @click="reset()">重试</Button>
  </template>
</ErrorBoundary>
```

它捕获内部显示的一切错误：表达式和事件处理，组件的 `setup`、钩子和侦听器，以及 Rust 组件。后备内容自己的错误交给更外层。出错的内容隐藏保留到 `reset()`；同样的消息只算一次。

`reset()` 重建内容。没有 `#fallback` 时，错误交给更外层，最后记入日志；页面其余部分照常运行。

## 值是对象的属性

每个属性的准确类型在 `controls.d.ts` 里，字段名用驼峰。值写错时运行时报错，属性保持原来的值。

| 属性 | 值 |
| --- | --- |
| `TreeView` 的 `nodes`、`selection` | `{ id, label?, icon?, disabled?, expanded?, children? }[]`；一个键、一组键或 `null` |
| `Breadcrumb` 的 `items` | `(string \| { label, tone?, interactive? })[]` |
| `ColorField` 的 `value`，`SizeField` 的 `value` 和 `presets` | CSS 颜色，返回时是十六进制；`[宽, 高]`，`([w, h] \| { value, label?, disabled? })[]` |
| `Slider` 的 `ticks`、`MediaTransportBar` 的 `markers` | `(number \| { value, … })[]` |
| `Dialog` 的 `initial-focus`、`close-policy` | `'surface'` 或 `'first-action'`；`{ closeOnEscape?, closeOnOutside?, closeDisabled? }` |
| `Tooltip` 的 `config` | `{ placement?, delayMs?, gap?, viewportPadding?, maxWidth?, overlayMount? }`；`maxWidth` 只读一次 |
| `ActionMenuItem` 的 `mark` | `'command'`、`{ check }` 或 `{ radio }` |
| `Video` 的 `media-time` | 秒数，或 `{ origin?, inPoint?, rate?, outPoint? }` |

- 给 `TreeView` 换一组新节点时，展开状态也按其中的 `expanded` 重设。
- `ColorField`、`SizeField` 和 `TreeView` 的选择没有 `v-model`：绑定值，再监听事件。
- 不对脚本开放：`Dialog` 的 `surface_painter`、`SidebarRow` 的 `tools_presence`、`List` 的 `@select`。

## Web API

`fetch`、`Headers`、`Request`、`Response`、`AbortController`、`AbortSignal`、`URL`、`URLSearchParams`、`TextEncoder`、`TextDecoder`（只支持 UTF-8）、`Event`、`EventTarget`、`DOMException`、`structuredClone`、`queueMicrotask`、`performance.now`、`atob` 和 `btoa`。包里只含脚本提到的那些。

`fetch` 默认拒绝，由宿主按来源放行，用的是与 Rust 代码相同的 [`FetchPolicy`](/guide/scaling/fetch)：

```rust
Script::builder(ui::BUNDLE, ui::CONTROLS).fetch(host)
```

- 响应整体到达：没有 `response.body` 流、`Blob` 和 `FormData`。axios 和 ky 可用；ofetch 依赖流，不能用。
- `redirect: "error"` 和 `"manual"` 会抛错。
- 没人处理的 Promise 拒绝会记入日志，并带 `.vue` 或 `.ts` 里的位置。发布版的消息只有包里的位置；source map 写在包旁边，不随应用发布，用 `npx source-map-cli resolve` 查询。
- 发布版里，函数的 `toString()` 不显示源码。
