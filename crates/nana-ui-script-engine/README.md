# nana-ui-script-engine

[中文](README.zh-CN.md)

The JS engine of [`nana-ui-script`](../nana-ui-script): **a prototype**, not published. Applications do not use it directly.

- `Engine` runs scripts, with a memory limit and a time limit for each call. `src/engine.rs` is the only file that names QuickJS.
- `compile` turns a script into bytecode. [`nana-ui-script-build`](../nana-ui-script-build) calls it from `build.rs`. Bytecode runs only in the same version of this crate and is trusted like native code.
- `protocol` holds the numbers JS and Rust share, and the format of a script build, so that a build of another version is refused.

See [TypeScript scripts](../../docs/en/reference/ts-script.md).
