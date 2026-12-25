mod completion;
mod find;
mod folds;
mod line_edits;
mod minimap;
mod presentation;
mod registration;
mod rich_text_editor;
mod selection;
mod snippets;

/// A context wired the way a host wires one before it mounts anything.
pub(crate) fn context() -> nana_ui_runtime::AppContext {
    let mut cx = nana_ui_runtime::AppContext::new();
    crate::register_capabilities(&mut cx);
    cx
}
