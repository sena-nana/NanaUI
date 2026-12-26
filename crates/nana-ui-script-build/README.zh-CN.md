# nana-ui-script-build

[English](README.md)

[`nana-ui-script`](../nana-ui-script) 的构建期部分，**同为原型**，不发布。它在 `build.rs` 里读取 `js/compile.mjs` 的输出，按 `nana-ui-view-schema` 的控件表，为页面用到的控件、属性和事件生成 Rust 绑定；同时编译页面样式，并写出供编辑器和 `vue-tsc` 使用的 `controls.d.ts`，再把脚本编译成 QuickJS 字节码，启动比源码快数倍。其他版本编译器产生的 `dist` 会被拒绝。

```rust
fn main() {
    if let Err(error) = nana_ui_script_build::Bindings::new("dist").build() {
        panic!("{error}");
    }
}
```

加上 `.components("src/widgets.rs", "crate::widgets")`，模板就能把这个源文件里的 `#[component]` 函数当标签用。

debug 构建绑定所有控件，改模板不需要重新编译 Rust；release 构建只绑定用到的，其余控件照常被链接器裁掉。
