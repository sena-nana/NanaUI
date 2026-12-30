//! Code-editor IDE/LSP overlays, command builders, and world overlay application.
//!
//! Implemented beside `TextArea` in `nana-ui-runtime`, which installs the
//! editing capabilities with the first editor it creates.

pub use nana_ui_runtime::__framework::editor_commands::{
    CodeEditing, CodeEditor, CodeEditorBind, CodeEditorOverlayCmd, LineLabel, SnippetSession,
    TextAtomChip, TextAtomClosed, TextAtomSpan, TextCodeFold, TextColorSwatchSpan, TextCompletion,
    TextCompletionAccepted, TextCompletionEdit, TextCompletionPopup, TextCompletionRow,
    TextCompletionSnapshot, TextDiagnosticSeverity, TextDiagnosticSpan, TextFind, TextFoldGeometry,
    TextFoldGutter, TextGitGutterGeometry, TextGitMark, TextGitMarkKind, TextHover, TextHoverPopup,
    TextInlay, TextMatchMarker, TextMatchSpan, TextMatchesFound, TextMinimapGeometry,
    TextSignatureHelp, TextSignaturePopup, TextSnippet, TextStickyLineGeometry, TextWhitespaceKind,
};
