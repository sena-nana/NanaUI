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
    TextCompletionSnapshot, TextDiagnosticSeverity, TextDiagnosticSpan, TextFind, TextFoldGeometry,
    TextFoldGutter, TextGitGutterGeometry, TextGitMark, TextGitMarkKind, TextHover, TextHoverPopup,
    TextInlay, TextMatchMarker, TextMatchSpan, TextMatchesFound, TextMinimapGeometry,
    TextSignatureHelp, TextSignaturePopup, TextSnippet, TextStickyLineGeometry, TextWhitespaceKind,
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

/// Register the code-editor and rich-text-editor component descriptors on `cx`.
///
/// Capabilities come with the first node of their component: the editing
/// commands with `TextArea`, the rich-text ones with [`RichTextEditor`].
///
/// With `syntax-highlighting` this also installs the built-in `"highlight"`
/// presenter, unless the application already registered its own under that name.
pub fn register_capabilities(cx: &mut nana_ui_runtime::AppContext) {
    cx.register_component_descriptors(CODE_EDITOR_COMPONENTS);
    #[cfg(feature = "syntax-highlighting")]
    if !cx
        .world()
        .has_presenter(nana_ui_runtime::HIGHLIGHT_PRESENTER)
    {
        cx.install(&HighlightPresentation)
            .expect("no presenter holds the highlight name");
    }
}

#[cfg(test)]
mod tests;
