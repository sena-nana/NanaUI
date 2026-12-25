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

pub mod bind;
mod clock;
mod dev;
mod engine;
mod ir;
mod render;
mod script;
mod value;

pub use dev::watch;
pub use script::{Bundle, Level, Limits, Reloaded, Script, ScriptBuilder, ScriptError};
pub use value::Value;
