# nana-ui-script

[English](README.md)

让 `.vue` 文件使用 TypeScript 脚本，由 QuickJS 执行。**这是原型**：不发布，API 可能变化。设计、实测数据和尚缺的部分见 [TypeScript 脚本](../../docs/reference/ts-script.md)；可运行的页面见 [`examples/ts-script`](../../examples/ts-script)。

JS 负责值和逻辑，用的是 Vue 官方的 runtime-core，以及 Pinia 这类普通 ES 包。Rust 负责模板结构、控件、样式、布局和虚拟列表。JS 从不调用 Rust：它要做的事先放进发件箱，由 Rust 在每次调用后取走。

```rust
mod ui {
    include!(concat!(env!("OUT_DIR"), "/nana_script.rs")); // from build.rs
}

let script = nana_ui_script::Script::builder(ui::BUNDLE, ui::CONTROLS)
    .capability("load", |_| async { Ok(load().into()) })
    .start()?;
let view = script.view();
```

`js/compile.mjs` 用应用自己的 `vue` 和 `esbuild` 编译 `.vue` 与 `.ts` 文件；[`nana-ui-script-build`](../nana-ui-script-build) 再为页面用到的控件生成绑定。框架 crate 都不依赖这两个 crate。

`dev` feature 用于开发：打开后，改动的样式和模板、脚本一样在应用运行时生效。它会链接 CSS 引擎，发布时不要打开。
