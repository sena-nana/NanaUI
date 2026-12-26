# nana-ui-script-engine

[English](README.md)

[`nana-ui-script`](../nana-ui-script) 的 JS 引擎，**原型**，不发布。应用不直接使用它。

- `Engine` 执行脚本，限制内存和每次调用的时间。只有 `src/engine.rs` 会提到 QuickJS。
- `compile` 把脚本编译成字节码，由 [`nana-ui-script-build`](../nana-ui-script-build) 在 `build.rs` 里调用。字节码只能由同一版本的本 crate 执行，并像原生代码一样被信任。
- `protocol` 放 JS 与 Rust 共用的编号和脚本产物的格式号，用来拒绝其他版本的产物。

参见 [TypeScript 脚本](../../docs/reference/ts-script.md)。
