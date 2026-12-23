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
- **元素**：`Column`、`Row`、`Inline`、`Text`、`Progress`（`value`、`max`、`label`、`indeterminate`、`thickness`），以及宿主登记的组件，精确到每个属性。都可以写 `class` 和 `:class`。`Inline` 里只能放文字和 `Text`。
- **指令**：`v-if`、`v-else-if`、`v-else`、`v-for`（必须有 `:key`）、`:属性` 和 `{{ }}`。模板只显示数据，事件和 `v-model` 会被拒绝。
- **表达式**：取字段、下标、字面量、`!`、比较、`&&`、`||`、`? :`、加减乘除，以及宿主的格式化函数。缺少的值得到空，不报错。类型不符时用属性的默认值，并且只记一次，用 `Template::take_warnings` 取走。
- **样式**：布局、间距、文字、颜色、边框和圆角；选择器支持元素名、类、后代和子元素。只作用于本模板。动画、加载、跟随窗口变化的写法都会被拒绝；宿主没有给值的 `var()`、直接写主题颜色名（`color: accent`）也一样。引用主题的值跟随主题切换。

每个实例都放在自己的容器里：容器负责裁剪，并把模板的层级与宿主的隔开，所以模板只能画在自己的位置内。容器高度随内容，在列里横向撑满。`position: absolute` 相对于模板里最近的定位元素，没有时相对于容器。

宿主组件用 `props.style(element, |element| …)` 把模板的样式叠在自己的样式之上。闭包里绑定的值随时可以变；模板规则设了同一属性时，以规则为准。

`Template::data_paths` 列出模板读了哪些数据，宿主可以据此判断一次变化是否相关。

## 上限

超出上限时返回带位置的错误，不会 panic，任何畸形输入也是如此。宿主可以在 `Limits` 里设置的：

| 字段 | 默认值 | 限制什么 |
| --- | --- | --- |
| `source_bytes` | 256 KB | 整个文件 |
| `style_rules`、`selectors` | 500、2000 | 全部 `<style>` 合计 |
| `elements` | 5000 | 文件里写出的元素 |
| `tag_depth` | 12，最大 12 | 元素嵌套 |
| `expression_depth` | 16，最大 64 | 运算、取值和括号的嵌套 |
| `nodes` | 5000 | 一个实例显示的节点；绑定数另限为它的四倍，条件、循环、行、绑定的属性和文字都算，不论是否显示 |
| `text_bytes` | 32 KB | 一个实例显示的文字 |

数据会让实例超出 `nodes` 或 `text_bytes` 时整体拒绝，已显示的内容不变。其余上限是固定的：

| | |
| --- | --- |
| 单段文字 | 4 KB。写死的文字超出时拒绝，数据里的截断并记警告 |
| 每个元素的属性 | 64 |
| 每个元素的类 | 32 个（去重后）。`class` 超出时拒绝，`:class` 超出的部分忽略并记警告 |
| 选择器 | 4 级，每级 4 个类 |
| 每条规则的声明 | 64 |
| 解析时拿选择器比对元素的次数 | 200,000 |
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
