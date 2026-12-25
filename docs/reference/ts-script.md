# TypeScript 脚本设计（原型）

让 `.vue` 文件可以写 `<script setup lang="ts">`，改完立即看到结果，同时不让这层接口成为以后更新框架的负担。

**状态。** 已有原型：`nana-ui-script`、`nana-ui-script-build` 和示例 `examples/ts-script`。它不发布，API 可能变化。[验收结果](#验收结果)是 2026-12-25 的实测，[尚缺的部分](#尚缺的部分)列出还不能用的写法。

## 目标与硬约束

四条约束任何一条做不到，就重新设计，不放宽约束。

1. **裁剪不失效。** 发布版只链接 TS 模板用到的控件和属性，粒度与 `view!` 相同。
2. **不影响原本能力。** 不用脚本的应用，依赖图、二进制和每帧成本都不变；`view!` 与 `lang="rust"` 不变。
3. **JS 与前端直觉一致。** 写法、响应式语义、异步顺序和编辑器体验与 Vue 相同，不需要学 NanaUI 专用的 JS 知识。
4. **接口不随框架增长。** 加控件、改布局或改绘制，不需要改脚本层。

不做的事：不提供 DOM，不引入 WebView，不建第二棵 UI 树，不承诺独立于应用版本的脚本 ABI。脚本是应用自己的代码，随应用一起编译和发布。不可信的插件界面继续用 `nana-ui-template`。

## 核心决定：JS 只管值，Rust 管界面

JS 拥有状态和逻辑，只向外给出值、接收事件。模板结构、控件、样式、布局和虚拟列表都在 Rust。

```text
Foo.vue
 ├ <script setup lang="ts"> ┐
 ├ 模板表达式 {{ a.b }}      ┴→ JS 引擎 + @vue/reactivity
 │                              ↑↓ 只有值和事件
 ├ <template> 的结构 ────→ 模板执行层（Rust）
 └ <style> ─────────────→ nana-ui-css（构建期或开发期）
                               ↓
                  现有的视图函数、Signal → UiWorld
```

考虑过的另外两种：

| 方案 | 接口随什么增长 | 不选的原因 |
| --- | --- | --- |
| JS 直接调用控件 API | 控件 × 属性 × 事件 | 每加一个控件都要补绑定，违反约束 4 |
| Vue 自定义渲染器（`createElement`、`patchProp` 等） | 操作数固定，但属性成了无类型字符串 | JS 里多一棵虚拟 DOM；虚拟列表、`each` 和作用域样式都要重接 |

### 边界协议

模板里每个绑定有一个编号槽位，在 Rust 里就是一个 `Signal`。整个协议只有六个操作：

| 方向 | 操作 | 用途 |
| --- | --- | --- |
| Rust → JS | `open(scope, block, key, props)` | 建一个组件、分支或行的作用域，返回各槽位初值 |
| Rust → JS | `event(scope, handler, payload, keys)` | 用户操作 |
| Rust → JS | `close(scope)` | 回收作用域 |
| Rust → JS | `settle(call, result)` | 异步能力返回 |
| JS → Rust | `commit([(slot, value), …])` | 一次刷新里变化的值，合并成一批 |
| JS → Rust | `call(capability, args)` | 调用宿主登记的能力 |

- `v-if` 和 `v-for` 由 Rust 决定何时建分支或行，再向 JS `open`。虚拟列表因此只为建出来的行执行 JS。
- JS 从不直接调用 Rust。`commit`、`call`、计时器和 `console` 都先放进发件箱，Rust 在每次调用后排空微任务，再一并取走，然后走现有的 `flush_reactive`。
- 原型另有几个与控件无关的入口：`mounted`（组件已进树，触发 `onMounted`）、`timer`，以及热重载用的 `detach`、`snapshot` 和 `resume`。
- 模板 `ref` 给 JS 的是不透明句柄（原型未实现），能调用的命令（如 `focus()`）登记在控件表里，不逐个手写。
- 滚动、动画、布局和绘制不调用 JS。

协议里没有控件、样式或布局的概念，所以框架这些部分的改动不会到达这里。

## 控件绑定从现有的表生成

`nana-ui-view-schema` 已经登记了内置控件的标签、属性、事件和 `v-model`，`runtime`、`widgets`、`shell` 和模板编译器都从它展开。脚本层再展开一次，得到绑定代码、模板检查和 `.d.ts`。

| 框架改动 | 脚本层要做的事 |
| --- | --- |
| 新控件，属性都是已有类型 | 无 |
| 新的属性类型 | 写一次值转换，或标记为不对脚本开放 |
| 布局、绘制、动画、GPU | 无 |
| 控件改名或删除属性 | 无；使用处在模板编译时报错 |
| 表外的能力（Dock、Workspace 等） | 默认不开放；需要时由应用用 Rust [包成组件](#在模板里用-rust-组件)再登记 |

原型里，`kind="ghost"` 这类枚举在 `bind.rs` 列一行可选值；新增枚举成员时，漏改会编译失败。

负担不是零：表里约有 65 种属性类型，其中布尔、字符串和数字占属性总数的约四分之三，图标、`SelectOption`、树节点这类要各写一次转换（树节点还没写）。

事件名也按规则生成：`Activate` 在 TS 方言里统一叫 `click`，不逐个控件写别名。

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
| `model_value` 加 `on_update_model_value` | `v-model` |

- 有 `#[prop(default)]` 的参数和 `Option<T>` 可以不写。`undefined` 和 `null` 都算没写。
- 必填属性漏写、名字写错、没有的事件或插槽，都在编译时报错并给出行列。`controls.d.ts` 里也有这些组件，供 Volar 检查；应用自己的类型在那里是 `any`。
- 应用自己的类型实现 `FromScript` 就能作属性，实现 `Into<Value>` 就能作事件的值。运行时的值不符合类型时会报错；已经显示的 `impl IntoProp<T>` 属性保持上一个有效值。
- 脚本给不了的参数（`Signal`、`&'static str`、有返回值的闭包）会在使用处报错，并说明改法。
- 只读取文件顶层的非私有函数。组件不能与内置控件重名。
- 发布版只绑定模板用到的组件。debug 版绑定整个文件，所以里面每个组件的类型都要有转换；新写的 Rust 组件要重新编译才能用。
- Rust 组件的标签上不能写 `class`、`style` 和 `v-show`，插槽也不能向模板传值。

`examples/ts-script/src/widgets.rs` 和 `tests/ui/Widgets.vue` 是可以运行的例子。

### `:style` 与事件修饰符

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

## 约束 1：裁剪

现在的裁剪靠一条规则：没创建过的控件类型，代码不会被引用（见[按需注册](/reference/reactive-view#控件级摇树-按需注册)）。所以发布版不能有「所有控件的按名查找表」。

发布构建时，TS 模板里的标签和属性都是已知的，构建脚本只生成用到的绑定：

```rust
// 构建时生成的代码，示意
match tag {
    "Button" => { /* label、disabled、@click */ }
    "TextInput" => { /* value、placeholder、@input */ }
    _ => None,
}
```

- 没写到的控件和属性不被引用，链接器照常裁掉。
- `<component :is>` 可以在 import 进来的组件之间切换。用运行时字符串指定内置控件是编译错误，因为它会迫使所有控件都被链接。
- 全量表只存在于 debug 构建，由 `nana-ui-script-build` 按 `PROFILE` 决定。
- 模板执行层在开发和发布时是同一份代码，只有上面这张表的大小不同，避免两边行为不一致。
- JS 代码由打包器摇树。

## 约束 2：不影响原本能力

- 叶子 crate `nana-ui-script` 和它的构建期部分 `nana-ui-script-build`，任何框架 crate 都不能依赖。删掉它，其余代码照常编译。
- `nana-ui-runtime` 不加 JS 分支、回调或 feature。脚本层只用公开的视图接口（[`:style`](#style-与事件修饰符) 用的 `El::css_with` 也是），唯一的例外是 `__framework` 里的 `FieldText`（把文本转成属性值），`widgets` 和 `shell` 也用它。
- Rust 编译器遇到 `lang="ts"` 仍会报错，TS 文件走自己的编译入口，所以是纯新增。Rust 视图里可以放 TS 视图，TS 模板里也可以[用 Rust 组件](#在模板里用-rust-组件)。后者依赖 `#[component]` 生成的隐藏名字，由示例的测试守住。
- 脚本抛错只影响对应组件；超过执行时限会被引擎中断，Rust 界面继续运行。
- 发布版不运行 CSS 引擎：样式在构建时编译成数据。「只有 `nana-ui-template` 在发布的应用里运行 `nana-ui-css`」这条合同不变。

## 约束 3：前端直觉

下面的组件应当原样运行：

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
  <Button :disabled="empty" @click="todos.add(draft)">添加</Button>
  <TodoItem v-for="t in todos.list" :key="t.id" :todo="t"
            @select="emit('select', t.id)" />
</template>
```

| 部分 | 做法 |
| --- | --- |
| 响应式与组件 | 官方 `@vue/runtime-core`，不改：`ref`、`watch`、生命周期、`provide` / `inject`、`nextTick` 和组件实例都是 Vue 自己的 |
| `import … from 'vue'` | 就是上面这个包，只有 `createApp().mount()` 换成交给 Rust 挂载 |
| `<script setup>` 宏 | 官方 `@vue/compiler-sfc`，不仿写 |
| 类型 | 构建时去掉类型；检查交给 `vue-tsc` 和 Volar，控件类型来自生成的 `.d.ts` |
| 异步与 Web API | `Promise`、`setTimeout`、`setInterval`、`console` 已有；`fetch`、`AbortController`、`URL` 未实现。计划让 `fetch` 走宿主的 [`FetchPolicy`](/guide/scaling/fetch) |
| 生态 | 不碰 DOM 的 npm 包可用，Pinia 是必须通过的用例 |
| 报错 | 模板错误带 `.vue` 的行列。脚本的 source map 未实现 |

原先担心要手写一层 `vue`，原型证明不需要：组件实例通过 Vue 自己导出的 `ssrUtils` 创建。它不是稳定 API，升级 Vue 时由示例的测试把关。

**边界是没有 DOM。** `document`、`window` 和 `querySelector` 不存在，类型配置也不包含它们，所以编辑器里就会报错。标签仍是 `<Button>`、`<TextInput>`。不把 `<div>`、`<input>` 做成别名，否则用户会期待完整的 HTML 行为。

## 快速迭代

| 改动 | 动作 |
| --- | --- |
| 样式里的取值 | 保留 JS 状态和已挂载的元素，原地更新 |
| 模板，或样式里的类、伪类、`transition`、`@keyframes`、`@container` 条件和 `style="…"` | 保留 JS 状态，重建视图；焦点和滚动位置不保留 |
| 脚本 | 重建组件实例，按变量名恢复能序列化的 `ref`，其余重置 |
| Rust | 与现在相同，见[开发期热重载](/reference/hot-reload) |

三种改动都不运行 `cargo`。脚本重载时，旧引擎里的 `onUnmounted` 不会执行。

样式的热重载在 `nana-ui-script` 的 `dev` feature 后面，它会链接 CSS 引擎，**发布的应用不要打开**；不开时样式只用构建期编译好的。CSS 有错误时，这次保存的改动都不生效，消息里给出文件和行号。下面几种写法在运行时是函数，只能靠构建：`@media`、`@font-face`，以及 `@keyframes` 里的颜色、`filter` 和相对长度的 `transform`。组件用了其中一种，它的样式就停在上一次能用的版本，并提示运行 `cargo build`。

## 引擎选型

**选 QuickJS-NG，经 `rquickjs` 使用，单独以 `opt-level = 2` 编译。Hermes 精简版作备选。不自己 fork 引擎。**

### 实测

负载是压缩后的官方 `@vue/reactivity` 3.5.48：1,000 个深层响应式对象、各带一个 effect，外加一个对 1,000 项过滤的 `computed`。另跑一段 Pinia 加 `@vue/runtime-core` 自定义渲染器的程序，验证组件实例、`onMounted` 和异步 action。

程序用本仓库 `dist` 配置编译（`opt-level = "z"`、fat LTO、strip）。环境是 4 核 x86_64 Linux 云容器；耗时取 7 轮最小值。体积是减去空程序后的增量。

| 引擎 | 实现语言 | 体积增量 | 一次事件加 effect | 过滤 1,000 项 | 加载脚本 | Pinia |
| --- | --- | --- | --- | --- | --- | --- |
| QuickJS-NG 0.18（rquickjs 0.15），`z` | C | 0.79 MiB | 2.8 µs | 4.1 ms | 2.7 ms | 通过 |
| **同上，引擎单独 `opt-level = 2`** | C | **1.10 MiB** | **2.0 µs** | **3.2 ms** | **1.7 ms** | 通过 |
| Hermes 完整版（rusty_hermes 0.4.4） | C++ | 4.93 MiB | 1.2–1.7 µs | 1.9–3.1 ms | 6.9 ms | 通过 |
| Hermes 精简版，只跑字节码 | C++ | 2.54 MiB | 未测 | 1.2 ms | 1.0 ms（含创建引擎） | 未测 |
| Boa 0.22，`z` | Rust | 4.75 MiB | 11.5 µs | 18.3 ms | 8.5 ms | 通过 |
| Boa 0.22，整个程序 `opt-level = 3` | Rust | 7.88 MiB | 5.8 µs | 10.4 ms | 6.5 ms | 通过 |
| Nova 1.0 | Rust | 5.10 MiB | — | — | — | 未跑到 |

Hermes 用的是 `rusty_hermes` 发布的预编译优化版，几次运行的波动比其他引擎大。Hermes 精简版的过滤耗时是 200 次的平均值。

语法和内置对象抽查 17 项，缺少的如下（四者在 Linux 上默认都没有 `Intl`）：

| 引擎 | 缺少 |
| --- | --- |
| QuickJS-NG | `Temporal` |
| Hermes | `let` 的暂时性死区检查、`Array.fromAsync`、`using`、`Temporal`。`let` 每轮循环独立绑定和异步生成器要手动打开开关 |
| Boa | `Array.fromAsync`、`using` |
| Nova | 正则的前后断言和反向引用；压缩后的脚本 12 秒内没有跑完，未压缩的版本触发 `not yet implemented` panic |

### 各引擎的结论

- **QuickJS-NG：选它。** 体积最小，抽查的语法最全，开发和发布都能直接跑源码。引擎是纯 C，有执行中断和内存上限。
- **Hermes：备选。** 最快，也是 React Native 的默认引擎。代价是体积多约 1.4 MiB，依赖 C++ 运行库，移动平台没有预编译包、要用 CMake 从源码构建，且 `let` 的语义有偏差。如果原型证明 QuickJS 的速度不够，就换它。
- **Boa：Rust 引擎里最可靠的。** 能完整运行 Vue 和 Pinia，项目自报 test262 通过率 95.6%，但 README 仍自称 experimental。按产品配置编译，比选定的 QuickJS 慢约 6 倍、大 3.7 MiB，并带来约 170 个传递依赖。
- **Nova：还不能用。** 跑不完本文的负载。直接加进新项目时，默认解析出的依赖也无法编译，要用它自带的锁文件。
- **Brimstone：没有测。** README 写明不可用于生产，也没有发布到 crates.io。
- **V8、JavaScriptCore、SpiderMonkey：没有测。** 带 JIT 的引擎体积和构建成本高一个量级，iOS 也不允许普通应用使用 JIT。
- **MicroQuickJS：排除。** README 写明只支持接近 ES5 的子集，不够运行 Vue 3。

### 为什么不魔改一个 Rust 引擎

技术上只有 Boa 可以作为起点（许可证是 Unlicense 或 MIT）。不做的理由：

- **裁剪空间小。** 关掉 Boa 全部默认功能（含 `Temporal`）只从 4.75 MiB 降到 4.06 MiB，仍是 QuickJS 的近 4 倍，速度没有变化。
- **差距在核心。** 要追平速度，得改值表示、属性访问缓存、字节码和 GC，等于长期维护一个引擎。仅引擎、解析器和 GC 三个 crate 就约 18.7 万行（含测试）。
- **与约束 4 冲突。** 我们想避免的正是长期负担。wgpu 的 fork 换来了渲染核心能力，JS 引擎的 fork 换不来 NanaUI 独有的东西。

纯 Rust 的真正好处是交叉编译简单和内存安全。前者要在原型里逐个平台验证 QuickJS；后者的风险有限，因为只运行应用自己的脚本。

### 保留更换的余地

引擎相关代码集中在 `nana-ui-script` 的一个私有模块里，只实现上面六个操作和微任务、中断、内存上限。不做公开的「引擎接口」，也不同时支持两个引擎。以后 Boa 成熟了，换掉这个模块即可，应用代码和框架都不受影响。

字节码不作为跨版本格式。QuickJS 的字节码绑定引擎版本，且加载时不校验，只能由同一次构建产生、随应用发布。

## 风险与代价

| 项 | 处理 |
| --- | --- |
| JS 占用 UI 线程 | `v-model` 和输入法需要同步，所以 JS 跑在 UI 线程。设执行时限，重活交给 Rust 异步能力 |
| 大列表 | 深层响应式代理过滤 1,000 项要约 3 ms。大数据集用 `shallowRef`，或在 Rust 里过滤 |
| 固定体积 | 使用脚本的示例多 1.22 MiB，含引擎、Vue、Pinia 和模板执行层；引擎、Vue 和执行层不随控件数量增长 |
| 交叉编译 | 见[验收结果](#验收结果)第 6 条；iOS 和 OHOS 还没验证 |
| `Intl` | 引擎不带。需要时把框架现有的 ICU 能力包成宿主能力，不链接第二份 ICU |
| 与现有文档冲突 | [从 Vue 过来](/guide/from-vue)写明没有 JS 运行时，实现时一并改 |

## CI 约束

- `check-engine-boundary.py`：除示例外，工作区里的 crate 不得依赖 `nana-ui-script` 或 `rquickjs`；不开 `dev` 的 `nana-ui-script` 不得链接 CSS 引擎。**已加。**
- `check-dist-size.py`：`reactive-sfc` 的体积基线不变；新增一个 TS 示例的基线（未加）。
- 同一页面的 Rust 版和 TS 版，链接的控件集合相同（目前手动核对）。
- `nana-ui-script` 的源码里不得出现具体控件名；生成的 `controls.d.ts` 随示例提交，变化会出现在评审里。

## 原型与验收

范围：一个带 `v-model`、`v-if`、子组件和千行虚拟列表的 TS 页面（`examples/ts-script/ui`），加上写法对应的 Rust 版本（`twin`）。

```bash
cd examples/ts-script
npm ci
npm run dev
```

另开一个终端，在仓库根目录运行：

```bash
NANA_UI_DEV=examples/ts-script/target/ui cargo run -p ts-script --features dev
```

之后改 `ui/` 里的模板、脚本或样式，窗口会直接更新。`npm run build` 写出随仓库提交的 `dist/`，所以只跑 `cargo build` 不需要 Node。`npm run check` 用 `vue-tsc` 检查类型。

### 验收结果

环境是 4 核 x86_64 Linux 云容器，`dist` 配置。

| # | 要求 | 结果 |
| --- | --- | --- |
| 1 | 不用脚本的 `reactive-sfc` 不变 | **通过。** 依赖图里没有新增的包。验收时它链接的框架 crate 源码没有改动；后来 `nana-ui-runtime` 为 `:style` 加了 `El::css_with`，它不调用。构建期的 `nana-ui-view-codegen` 也多了几个它不调用的函数。没有另外构建旧版本来比对 |
| 2 | TS 版与 Rust 版链接的控件相同 | **通过。** 两个二进制里实现 `ComponentView` 的类型一致，都没有 `Select`、`Dialog` 等未用到的控件 |
| 3 | 新属性、新控件不改脚本层 | **通过。** 临时给 `TextInput` 登记 `read_only`，脚本层未改就能绑定；从表里去掉 `Switch`，模板在编译时报出行列，加回后直接可用 |
| 4 | 示例原样运行，Pinia 不改 | **通过。** Pinia 4.1.1 与 Vue 3.5.48 都是 npm 上的原包 |
| 5 | 测出耗时 | 见下表 |
| 6 | QuickJS 在所有平台编译 | **部分。** 引擎的 C 源码用 Zig 自带的 clang 编译通过：Windows（x86_64、aarch64，GNU ABI）、macOS（x86_64、aarch64）、Linux aarch64。没有在这些系统上链接或运行过，也没有试 MSVC。Android arm64 用 NDK r27c 编译脚本层通过，并能把引擎链接成动态库，没有在设备上运行。iOS、OHOS 缺 SDK，未验证。`rquickjs` 没有自带这三个平台的绑定，构建机器要装 libclang |

从操作到布局完成的一帧，不含 GPU 绘制，列表有 1,000 项，取中位数，单位毫秒：

| | 挂载并加载 | 输入一个字 | 过滤列表 | 勾选一项 | 滚动 1 行 | 滚动 5 行 |
| --- | --- | --- | --- | --- | --- | --- |
| Rust | 4.1 | 0.03 | 2.9 | 2.0 | 0.9 | 1.6 |
| TypeScript | 30.9 | 0.04 | 8.0 | 2.5 | 1.2 | 2.4 |

- TS 的挂载时间包含创建引擎并执行 Vue、Pinia 和页面脚本的 8.6 ms。
- 去符号后，TS 版二进制 15,597,168 字节，Rust 版 14,281,600 字节，多 **1.25 MiB**。
- 热重载分两段。只算重载到布局完成，改模板 13.6 ms，改脚本 54.0 ms。从存盘到新脚本生效，在 debug 窗口程序里实测改模板约 0.1 秒，改脚本约 0.15–0.18 秒，改样式约 0.1 秒，含编译和 50 ms 轮询，不含随后的一帧。

**结论：继续用 QuickJS。** 表里的交互都在 60 Hz 的一帧（16.7 ms）以内。最重的是过滤 1,000 项，约为 Rust 的 2.8 倍；这类列表更大时应改用 `shallowRef`，或在 Rust 里过滤。

### 尚缺的部分

遇到不支持的模板写法，编译时会报错并给出行列，表中注明的除外。

| 类别 | 不支持的写法 |
| --- | --- |
| 控件 | 值是树节点、面包屑等 Rust 类型的属性 |
| 模板 | 控件上的 `ref`、`v-model` 的修饰符、写在组件标签上的 `class` / `style`、自定义指令 |
| 内置组件 | `KeepAlive`、`Teleport`、`Transition`、`Suspense` |
| 组件 | 用 `app.component()` 全局注册的组件；Rust 组件的作用域插槽 |
| Web API | `fetch`、`URL`、`AbortController`（运行时才报错） |
| 开发 | 脚本的 source map |
