//! `.vue` files with TypeScript scripts, shown as NanaUI controls.
//!
//! JS holds values and logic; templates, controls, styles, layout and
//! virtual lists are Rust's. A template's bindings are numbered slots: a slot
//! is a [`Signal`](nana_ui_runtime::view::Signal) here and an effect there.
//! JS never sees a node, a control or a style, so what the framework gains
//! does not change what crosses.
//!
//! ```ignore
//! mod ui {
//!     include!(concat!(env!("OUT_DIR"), "/nana_script.rs")); // from build.rs
//! }
//!
//! let script = Script::builder(ui::BUNDLE, ui::CONTROLS)
//!     .capability("todos.load", |args| async move { load(args).await })
//!     .start()?;
//! cx.mount_view_root(document, move || script.view())?;
//! ```
//!
//! No framework crate depends on this one, and an application that does not
//! link it has no JS engine.

mod after;
pub mod bind;
pub mod builtin;
mod clock;
pub mod component;
mod css;
mod data;
mod dev;
mod ir;
#[cfg(test)]
mod js;
mod render;
mod script;
mod sourcemap;
#[cfg(feature = "dev")]
mod styles;
/// Without `dev`, styles are what the build made of them.
#[cfg(not(feature = "dev"))]
mod styles {
    use nana_ui_core::LayoutStyle;
    use nana_ui_runtime::view::Class;

    use crate::css::Css;
    use nana_ui_script_engine::Value;

    pub(crate) struct Styles;

    #[derive(Default)]
    pub(crate) struct Change {
        pub rebuild: bool,
        pub apply: Vec<String>,
        pub warnings: Vec<String>,
    }

    impl Styles {
        pub fn built(_: &str) -> Self {
            Self
        }

        pub fn classes(&self, _: &str) -> Option<&'static [(&'static str, Class)]> {
            None
        }

        pub fn inline(&self, _: &str, _: &str) -> Option<Class> {
            None
        }

        pub fn restyle(&mut self, _: &str, _: &Value, _: Css, _: &mut LayoutStyle) -> bool {
            false
        }

        pub fn change(&self, _: u32, _: &str) -> Result<Change, String> {
            Ok(Change::default())
        }

        pub fn commit(&mut self, _: Change) -> Result<(), String> {
            Ok(())
        }
    }
}
mod web;

pub use dev::watch;
pub use nana_ui_script_engine::{Code, Value};
pub use script::{Bundle, Level, Limits, Reloaded, Script, ScriptBuilder, ScriptError};
