fn main() {
    // `dist/` is what `npm run build` wrote from `ui/`.
    if let Err(error) = nana_ui_script_build::Bindings::new("dist")
        .components("src/widgets.rs", "crate::widgets")
        .build()
    {
        panic!("{error}");
    }
    if let Err(error) = nana_ui_script_build::Bindings::new("tests/dist")
        .output("test_script.rs")
        .components("src/widgets.rs", "ts_script::widgets")
        .build()
    {
        panic!("{error}");
    }
    // As a release: what objects and parents give must be bound all the same.
    if let Err(error) = nana_ui_script_build::Bindings::new("tests/dist/vue")
        .output("vue_script.rs")
        .all(false)
        .build()
    {
        panic!("{error}");
    }
    if let Err(error) = nana_ui_script_build::Bindings::new("tests/dist/built")
        .output("built_script.rs")
        .components("tests/page/widgets.rs", "crate::widgets")
        .all(false)
        .build()
    {
        panic!("{error}");
    }
    // The same page with Rust scripts, to compare with.
    if let Err(error) = nana_ui_sfc::Compiler::new("::nana_ui::runtime").build("twin") {
        panic!("{error}");
    }
}
