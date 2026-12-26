# nana-ui-script-build

[中文](README.zh-CN.md)

The build-time half of [`nana-ui-script`](../nana-ui-script): **a prototype**, not published. From `build.rs` it reads the output of `js/compile.mjs` and generates the Rust bindings of the controls, attributes and events the pages use, from the control table in `nana-ui-view-schema`. It also compiles the pages' styles and writes `controls.d.ts` for editors and `vue-tsc`, and turns the scripts into QuickJS bytecode, which starts several times as fast as their text. A `dist` of another version of the compiler is refused.

```rust
fn main() {
    if let Err(error) = nana_ui_script_build::Bindings::new("dist").build() {
        panic!("{error}");
    }
}
```

`.components("src/widgets.rs", "crate::widgets")` lets templates use the `#[component]` functions of a source file as tags.

A debug build binds every control, so a template edit needs no Rust build; a release build binds only what is used, so linking still drops the rest.
