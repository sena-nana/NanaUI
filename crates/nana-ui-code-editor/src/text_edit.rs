//! Code-editor caret, line editing, find/replace, and code-intelligence commands.
//!
//! All operations live on [`crate::CodeEditor`] and the free functions of
//! these modules.

pub use nana_ui_runtime::__framework::editor_commands::{caret, code_intel, find};
pub use nana_ui_runtime::{TextDeleteKind, TextFindScope};
