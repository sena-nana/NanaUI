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

/// Register code-editor and rich-text-editor runtime capabilities on `cx`.
pub fn register_capabilities(cx: &mut nana_ui_runtime::AppContext) {
    let caps = nana_ui_runtime::__framework::cx_capabilities_mut(cx);
    caps.set_code_editor_ops(&text_edit::code_intel::CODE_EDITOR_OPS);
    caps.set_rich_editor_ops(&rich_text_editor::RICH_EDITOR_OPS);
}
