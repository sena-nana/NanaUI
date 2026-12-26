# nana-ui-script

[中文](README.zh-CN.md)

TypeScript scripts in `.vue` files, run by QuickJS. **A prototype**: not published, and its API may change. The design, its measurements and what is missing are in [TypeScript scripts](../../docs/en/reference/ts-script.md); a runnable page is [`examples/ts-script`](../../examples/ts-script).

JS owns values and logic: Vue's own runtime core and any plain ES package, such as Pinia. Rust owns the template's structure, controls, styles, layout and virtual lists. JS never calls into Rust; what it asks for waits in an outbox that Rust takes after each call.

```rust
mod ui {
    include!(concat!(env!("OUT_DIR"), "/nana_script.rs")); // from build.rs
}

let script = nana_ui_script::Script::builder(ui::BUNDLE, ui::CONTROLS)
    .capability("load", |_| async { Ok(load().into()) })
    .start()?;
let view = script.view();
```

`js/compile.mjs` compiles an application's `.vue` and `.ts` files with the application's own `vue` and `esbuild`; [`nana-ui-script-build`](../nana-ui-script-build) then generates bindings for the controls the pages use. No framework crate depends on either.

The `dev` feature is for development: with it, edited styles are applied while the application runs, as templates and scripts are. It links the CSS engine, so leave it off in what you ship.
