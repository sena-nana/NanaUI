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
    // The same page with Rust scripts, to compare with.
    if let Err(error) = nana_ui_sfc::Compiler::new("::nana_ui::runtime").build("twin") {
        panic!("{error}");
    }
}
