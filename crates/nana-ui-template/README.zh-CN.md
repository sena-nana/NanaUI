# nana-ui-template

[English](README.md) · 简体中文

在应用运行时装载不含代码的 `.vue` 文件（模板加样式），显示成 NanaUI 控件。用于插件或用户提供的界面片段：文件能用什么由宿主决定，文件自己不能执行任何东西。

应用自带的界面仍然用 `view!`，或者用 [`nana-ui-sfc`](../nana-ui-sfc) 编译的 `.vue`：运行时开销更小，构建期检查更多。只有本 crate 会在发布的应用里运行 [`nana-ui-css`](../nana-ui-css)，所以只有要装载模板的宿主才链接它。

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
        props.style(thumbnail().resource(slot)).into_any()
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
- **元素**：`Column`、`Row`、`Inline`、`Text`、`Progress`（`value`、`max`、`label`、`indeterminate`、`thickness`），以及宿主登记的组件，精确到每个属性。都可以写 `class` 和 `:class`。
- **指令**：`v-if`、`v-else-if`、`v-else`、`v-for`（必须有 `:key`）、`:属性` 和 `{{ }}`。模板只显示数据，事件和 `v-model` 会被拒绝。
- **表达式**：取字段、下标、字面量、`!`、比较、`&&`、`||`、`? :`、加减乘除，以及宿主的格式化函数。缺少的值得到空，不报错。类型不符时用属性的默认值，并且只记一次，用 `Template::take_warnings` 取走。
- **样式**：布局、间距、文字、颜色、边框和圆角；选择器支持元素名、类、后代和子元素。只作用于本模板。动画、加载、跟随窗口变化、脱离自身位置的写法都会被拒绝，宿主没有给值的 `var()` 也一样。引用主题的值跟随主题切换。

`Template::data_paths` 列出模板读了哪些数据，宿主可以据此判断一次变化是否相关。

## 上限

`Limits` 限制文件大小、样式规则数、选择器数、元素数、元素嵌套、表达式嵌套和每个实例的节点数。超出时返回带位置的错误，不会 panic，任何畸形输入也是如此。`calc()`、`min()`、`max()`、`clamp()` 和 `light-dark()` 不可用，因为引擎会把它们的结果保留到进程结束，而模板的最后一个实例消失后不应留下任何东西。

文件由本 crate 自己的解析器读取。`nana-ui-sfc` 的解析器通过 `syn` 产出 Rust 代码，要求有脚本，并且信任输入。

## 测试

```bash
cargo test -p nana-ui-template
cargo run -p nana-ui-template --release --example template-benchmark
```

第二条把一千张模板小卡片与 `view!` 写的同款做对比。其余检查见 [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml)。
