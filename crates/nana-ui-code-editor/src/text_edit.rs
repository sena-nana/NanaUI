//! Code-editor caret, line editing, find/replace, and code-intelligence commands.
//!
//! All operations live on [`crate::CodeEditor`] and free functions in submodules,
//! with zero `impl AppContext` / `impl UiWorld` / `impl MutationQueue` blocks.

pub use nana_ui_runtime::{TextDeleteKind, TextFindScope};

pub mod caret;
pub mod code_intel;
pub mod find;
