//! Code editor, syntax highlighting, find/replace toolbar, snippet expansion,
//! and rich text editor for NanaUI.
//!
//! All controls and helpers in this crate follow NanaUI's R1.6 clean-break
//! contract: zero `impl AppContext`, zero `impl UiWorld`, zero
//! `impl MutationQueue`, and zero extension traits on runtime types.

pub mod code_editor;
pub mod find_replace;
pub mod presentation;
pub mod rich_text_editor;
pub mod snippet;
pub mod text_edit;

pub use code_editor::{
    CodeEditing, CodeEditor, CodeEditorBind, CodeEditorOverlayCmd, LineLabel, SnippetSession,
    TextAtomChip, TextAtomClosed, TextAtomSpan, TextCodeFold, TextColorSwatchSpan, TextCompletion,
    TextCompletionAccepted, TextCompletionEdit, TextCompletionPopup, TextCompletionRow,
    TextCompletionSnapshot, TextDiagnosticSeverity, TextDiagnosticSpan, TextFoldGeometry,
    TextFoldGutter, TextGitGutterGeometry, TextGitMark, TextGitMarkKind, TextHover, TextHoverPopup,
    TextInlay, TextMatchMarker, TextMatchSpan, TextMinimapGeometry, TextSignatureHelp,
    TextSignaturePopup, TextSnippet, TextStickyLineGeometry, TextWhitespaceKind,
};
pub use find_replace::{FindReplaceBar, FindReplaceEvent, TextSearchBar};
pub use nana_ui_runtime::component_descriptors::ComponentDescriptor;
pub use presentation::{
    HIGHLIGHT_PRESENTER, HighlightRequest, TextPresentation, TextPresenter, TextPresenterFn,
    TextSpan,
};
#[cfg(feature = "syntax-highlighting")]
pub use presentation::{HighlightPresentation, SyntectHighlighter};
pub use rich_text_editor::{
    RichAttrMask, RichClipboardCommand, RichEditCommand, RichSelectionAttrs, RichTextEditor,
    RichTextEditorBind, RichTextEditorEvent, RichTypingStylePolicy,
};
pub use snippet::{
    SnippetExpansion, SnippetPlaceholder, SnippetTransform, context_variables, expand_text_snippet,
    expand_text_snippet_with_variables,
};
pub use text_edit::{TextDeleteKind, TextFindScope};

pub const RICH_TEXT_EDITOR: ComponentDescriptor = ComponentDescriptor {
    type_id: "nana.rich-text-editor",
    tags: &["rich-text-editor"],
    required_feature: None,
    compiled: true,
};

pub const FIND_REPLACE_BAR: ComponentDescriptor = ComponentDescriptor {
    type_id: "nana.find-replace-bar",
    tags: &["find-replace-bar", "text-search-bar"],
    required_feature: None,
    compiled: true,
};

pub const CODE_EDITOR_COMPONENTS: &[ComponentDescriptor] = &[RICH_TEXT_EDITOR, FIND_REPLACE_BAR];

/// Looks up a declared code-editor component tag.
pub fn builtin_component(tag: &str) -> Option<&'static ComponentDescriptor> {
    let normalized = nana_ui_runtime::normalize_tag(tag);
    CODE_EDITOR_COMPONENTS
        .iter()
        .find(|entry| entry.type_id == tag || entry.tags.contains(&normalized.as_str()))
}

/// Register code-editor and rich-text-editor component descriptors and runtime capabilities on `cx`.
///
/// With `syntax-highlighting` this also installs [`HighlightPresentation`],
/// unless `cx` already has a presenter of that name.
pub fn register_capabilities(cx: &mut nana_ui_runtime::AppContext) {
    cx.register_component_descriptors(CODE_EDITOR_COMPONENTS);
    let caps = nana_ui_runtime::__framework::cx_capabilities_mut(cx);
    caps.set_code_editor_ops(&text_edit::code_intel::CODE_EDITOR_OPS);
    caps.set_rich_editor_ops(&rich_text_editor::RICH_EDITOR_OPS);
    caps.set_note_rich_editor_scroll(RichTextEditor::note_scroll);
    // A host registers once and its application may again.
    #[cfg(feature = "syntax-highlighting")]
    if !cx.world().has_presenter(HIGHLIGHT_PRESENTER) {
        cx.install(&HighlightPresentation)
            .expect("default highlight presenter");
    }
}

#[cfg(test)]
mod tests;
