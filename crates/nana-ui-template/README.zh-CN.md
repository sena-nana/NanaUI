# nana-ui-template

[English](README.md) · 简体中文

在应用运行时装载不含代码的 `.vue` 文件（模板加样式），显示成 NanaUI 控件。用于插件或用户提供的界面片段：文件能用什么由宿主决定，文件自己不能执行任何东西。

应用自带的界面仍然用 `view!`，或者用 [`nana-ui-sfc`](../nana-ui-sfc) 编译的 `.vue`：更新更快，写错了编译时就能发现。只有本 crate 会在发布的应用里运行 [`nana-ui-css`](../nana-ui-css)，所以只有要装载模板的宿主才链接它。

## 示例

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
    Err(diagnostics) => return show(diagnostics), // 行、列、类别、说明
};

let mounted = template.mount(cx, parent, data)?;
mounted.update(new_data)?;
mounted.unmount(cx)?;
```

在视图里（例如虚拟列表的一行）改用 `Instance`，它归创建它的作用域所有：

```rust
let instance = Instance::new(&template, data)?;
instance.view()
```

`view()` 的高度随内容。大小由宿主定的卡片用 `filling_view()`：它占满宿主给的框，模板的根元素写 `height: 100%` 就能铺满。

## 文件里能写什么

```html
<template>
  <Column class="cover">
    <AssetImage :asset="asset" />
    <Text v-if="asset.episode" class="badge">第 {{ asset.episode }} 集</Text>
    <Text v-for="tag in asset.tags" :key="tag.id">{{ tag.name }}</Text>
  </Column>
</template>

<style>
.badge { color: var(--text); border-radius: var(--radius-sm); }
</style>
```

- **区块**：一个 `<template>`，里面一个根元素；`<style>` 个数不限。`<script>` 和其他区块一律拒绝。
- **元素**：`Column`、`Row`、`Inline`、`Text`、`Progress`（`value`、`max`、`label`、`indeterminate`、`thickness`）、[下面](#状态事件和控件)的控件，以及宿主登记的组件，精确到每个属性。都可以写 `class` 和 `:class`。`Inline` 里只能放文字和 `Text`。
- **指令**：`v-if`、`v-else-if`、`v-else`、`v-for`（必须有 `:key`）、`:属性` 和 `{{ }}`。宿主允许时还有 `@事件` 和 `v-model`；任何地方都没有赋值。
- **表达式**：取字段、下标、字面量、`!`、比较、`&&`、`||`、`? :`、加减乘除，以及宿主的格式化函数。缺少的值得到空，不报错。类型不符时用属性的默认值，并且只记一次，用 `Template::take_warnings` 取走。
- **样式**：布局、间距、文字、颜色、边框和圆角；选择器支持元素名、类、后代和子元素。只作用于本模板。动画、加载、跟随窗口变化的写法都会被拒绝；宿主没有给值的 `var()`、直接写主题颜色名（`color: accent`）也一样。引用主题的值跟随主题切换。

每个实例都放在自己的容器里：容器负责裁剪，并把模板的层级与宿主的隔开，所以模板只能画在自己的位置内。容器高度随内容，在列里横向撑满。`position: absolute` 相对于模板里最近的定位元素，没有时相对于容器。

宿主组件用 `props.style(element, |element| …)` 把模板的样式叠在自己的样式之上。闭包里绑定的值随时可以变；模板规则设了同一属性时，以规则为准。

`Template::data_paths` 列出模板读了哪些数据，宿主可以据此判断一次变化是否相关。

## 状态、事件和控件

模板可以自己留一点状态，也可以把用户做了什么告诉宿主。两样都要宿主允许；没有人接收的地方（例如卡片）写了就拒绝：

```rust
allow.state("tab")?.state("query")?; // v-model 能写的名字
allow.events();                      // @click 等
allow.icon("play", icon)?;           // icon="…" 能用的名字

let instance = Instance::with_state(&template, data, &json!({ "tab": "all" }))?;
instance.on_event(|event, cx| cx.dispatch_program_all(Message::Ui(event.name, event.args)));
instance.state();             // 当前状态，像信号一样被跟踪
instance.reset_state(&state)?;
```

```html
<Column>
  <Segmented v-model="state.tab" :options="data.tabs" />
  <TextInput v-model="state.query" placeholder="搜索" @submit="filter($event)" />
  <VirtualList row-height="32" class="list">
    <Row v-for="item in data.items" :key="item.id">
      <Text>{{ item.name }}</Text>
      <Button label="打开" icon="play" @click="open(item.id)" />
    </Row>
  </VirtualList>
</Column>
```

- **状态**：用 `state.名字` 读，只能由 `v-model` 写。它归实例所有，`update` 不清除，随作用域释放。声明过但宿主没给值的是 `null`，没声明的名字会被丢掉。`Template::state_keys` 列出文件用到的名字。
- **事件**：写成 `@click="名字"` 或 `@click="名字(参数, …)"`。参数在事件发生时求值，同一控件的 `v-model` 已经先写好；`$event` 是控件发出的值。名字的含义由宿主决定，参数来自文件和数据，宿主要自己检查。`Template::event_names` 列出这些名字。
- **宿主组件**：用 `Component::event("select")` 和 `Component::model("value")` 声明，再通过 `props.emitter("select")` 和 `props.model()` 发事件、写状态。

| 元素 | 属性 | `v-model` | 事件和 `$event` |
| --- | --- | --- | --- |
| `Button` | `label`、`icon`、`kind`（`ghost`、`subtle`、`primary`、`warning`、`danger`、`text`）、`disabled`、`name`（只有图标时的朗读名） | | `click` |
| `TextInput`、`TextArea` | `value`、`placeholder`、`label`（朗读名）、`disabled` | `value` | 每次改动发 `change`，按 Enter 发 `submit`，值是文字。`TextArea` 没写 `@submit` 时 Enter 是换行 |
| `Switch` | `label`、`checked`、`disabled` | `checked` | `change`：`true` 或 `false` |
| `Select`、`Segmented` | `options`、`value`、`label`（朗读名）、`disabled`；`Select` 另有 `placeholder` | `value` | `change`：选中的值，文字 |
| `Slider` | `value`、`min`（0）、`max`（100）、`step`（1）、`label`、`disabled` | `value`，拖动中也写 | 松开后发 `change`：数字 |
| `Table` | `columns`、`rows`、`label`（朗读名） | | 点一行发 `click`：这一行 |
| `Scroll` | | | |
| `VirtualList` | `row-height`，直接写在文件里的数字 | | |

`options` 是文字列表，或 `{ "value", "label", "disabled" }` 的列表；`columns` 是字段名列表，或 `{ "key", "label", "width", "align" }` 的列表。两者可以来自数据，也可以在文件里写成 JSON：`options='["a", "b"]'`。`Table` 会构建每一行，只显示文字；行很多或行里要放东西时用 `VirtualList`，里面放一个带 `v-for` 的元素，只构建看得见的行，每行高 `row-height`。`Scroll` 和 `VirtualList` 占用剩下的空间；空间没有尽头时随内容增高，`VirtualList` 最多 100 行高。

## 上限

超出上限时返回带位置的错误，不会 panic，任何畸形输入也是如此。宿主可以在 `Limits` 里设置的：

| 字段 | 默认值 | 限制什么 |
| --- | --- | --- |
| `source_bytes` | 256 KB | 整个文件 |
| `style_rules`、`selectors` | 500、2000 | 全部 `<style>` 合计 |
| `elements` | 5000 | 文件里写出的元素 |
| `tag_depth` | 12，最大 12 | 元素嵌套 |
| `expression_depth` | 16，最大 64 | 运算、取值和括号的嵌套 |
| `nodes` | 5000 | 一个实例显示的节点；绑定数另限为它的四倍，条件、循环、行、绑定的属性和文字、事件及其参数、`v-model` 都算，不论是否显示。`VirtualList` 按最多会构建的行计，`Table` 每格一个节点，`Select` 和 `Segmented` 每个选项一个 |
| `text_bytes` | 32 KB | 一个实例显示的文字 |

数据会让实例超出 `nodes` 或 `text_bytes` 时整体拒绝，已显示的内容不变。`v-model` 写的状态受同样限制：会超出的改动不保留，并记警告。其余上限是固定的：

| | |
| --- | --- |
| 单段文字 | 4 KB。写死的文字超出时拒绝，数据里的截断并记警告 |
| 每个元素的属性 | 64 |
| 每个元素的类 | 32 个（去重后）。`class` 超出时拒绝，`:class` 超出的部分忽略并记警告 |
| 选择器 | 4 级，每级 4 个类 |
| 每条规则的声明 | 64 |
| 解析时拿选择器比对元素的次数 | 200,000 |
| 本地状态的名字 | 64 个，合计 64 KB |
| 一个事件 | 名字 64 字节，参数 8 个、合计 16 KB。数据超出时不发送，并记警告 |
| `options`、`columns` | 500、32。写在文件里超出时拒绝，数据里多出的和读不懂的项忽略并记警告 |
| `VirtualList` | 10,000 行，多出的忽略并记警告；`row-height` 为 16 到 2000 |
| 长度 | 0 到 2000px、20em、20rem 或 100%；其他单位不可用 |
| `margin`、`padding`、`min-width`、`min-height` 和间隙 | 不能用百分比 |
| `font-size` | 1 到 200px，或 0.1 到 12.5rem |
| `letter-spacing` | -20 到 100px，-1 到 5em |
| `line-height` | 倍数最大 10，或一个长度 |
| `aspect-ratio` | 1 / 10 到 10 / 1 |
| `z-index` | 0 到 10 |

`display` 只有 `flex`、`block` 和 `none`，`baseline` 对齐不可用：其他取值会让每一层布局不止一次，嵌套后成倍增长。可能命中 `Inline` 内 `Text` 的样式只能是文字、颜色、边框、内边距和外边距。`calc()`、`min()`、`max()`、`clamp()` 和 `light-dark()` 不可用，因为引擎会把它们的结果保留到进程结束，而模板的最后一个实例消失后不应留下任何东西。

文件由本 crate 自己的解析器读取。`nana-ui-sfc` 的解析器通过 `syn` 产出 Rust 代码，要求有脚本，并且信任输入。

## 测试

```bash
cargo test -p nana-ui-template
cargo run -p nana-ui-template --release --example template-benchmark
```

第二条把一千张模板小卡片与 `view!` 写的同款做对比。其余检查见 [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml)。
