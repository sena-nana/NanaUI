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

/// Register the code-editor and rich-text-editor component descriptors, and the
/// code editing the runtime's `TextArea` gains from this crate, on `cx`.
///
/// [`RichTextEditor`]'s own capabilities come with its first node.
///
/// With `syntax-highlighting` this also installs the built-in `"highlight"`
/// presenter, unless the application already registered its own under that name.
pub fn register_capabilities(cx: &mut nana_ui_runtime::AppContext) {
    cx.register_component_descriptors(CODE_EDITOR_COMPONENTS);
    nana_ui_runtime::__framework::cx_capabilities_mut(cx)
        .set_code_editor_ops(&text_edit::code_intel::CODE_EDITOR_OPS);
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
mod tests {
    use super::*;
    use nana_ui_runtime::__framework::hooks::{
        CodeEditorOps, NoteRichEditorScrollHook, RichEditorOps,
    };
    use nana_ui_runtime::__framework::{cx_capabilities, cx_note_rich_editor_scroll};
    use nana_ui_runtime::{AppContext, ComponentView, DocumentId, ScrollOffset};

    #[test]
    fn builtin_component_resolves_code_editor_tags_and_type_ids() {
        assert_eq!(
            builtin_component("rich-text-editor"),
            Some(&RICH_TEXT_EDITOR)
        );
        assert_eq!(
            builtin_component("nana.rich-text-editor"),
            Some(&RICH_TEXT_EDITOR)
        );
        assert_eq!(
            builtin_component("nana-rich-text-editor"),
            Some(&RICH_TEXT_EDITOR)
        );
        assert_eq!(
            builtin_component("find-replace-bar"),
            Some(&FIND_REPLACE_BAR)
        );
        assert_eq!(
            builtin_component("nana.find-replace-bar"),
            Some(&FIND_REPLACE_BAR)
        );
        assert_eq!(
            builtin_component("text-search-bar"),
            Some(&FIND_REPLACE_BAR)
        );
        assert_eq!(builtin_component("unknown-editor-tag"), None);
        assert_eq!(RichTextEditor::TYPE_ID, Some(RICH_TEXT_EDITOR.type_id));
        assert_eq!(FindReplaceBar::TYPE_ID, Some(FIND_REPLACE_BAR.type_id));
    }

    #[test]
    fn register_capabilities_wires_descriptors_and_the_text_area_ops_only() {
        let mut cx = AppContext::new();
        register_capabilities(&mut cx);

        assert_eq!(
            cx.resolve_component_tag("rich-text-editor")
                .map(nana_ui_runtime::ComponentTypeId::as_str),
            Some("nana.rich-text-editor")
        );
        assert_eq!(
            cx.resolve_component_tag("find-replace-bar")
                .map(nana_ui_runtime::ComponentTypeId::as_str),
            Some("nana.find-replace-bar")
        );
        assert_eq!(
            cx.resolve_component_tag("text-search-bar")
                .map(nana_ui_runtime::ComponentTypeId::as_str),
            Some("nana.find-replace-bar")
        );

        let caps = cx_capabilities(&cx);
        assert!(caps.get::<CodeEditorOps>().is_some());
        assert!(caps.get::<RichEditorOps>().is_none());
        assert!(caps.get::<NoteRichEditorScrollHook>().is_none());
    }

    #[test]
    fn rich_text_editor_behavior_registers_note_scroll_hook() {
        let mut cx = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        let editor = cx
            .create_component(doc, RichTextEditor::new("hello\nworld"))
            .unwrap();

        assert!(
            cx_capabilities(&cx)
                .get::<NoteRichEditorScrollHook>()
                .is_some()
        );
        assert!(cx_capabilities(&cx).get::<RichEditorOps>().is_some());

        let target = ScrollOffset { x: 8.0, y: 24.0 };
        cx_note_rich_editor_scroll(&mut cx, editor.stable_id(), target).unwrap();
        let applied = cx.read(editor, |view| view.scroll_offset).unwrap();
        assert_eq!(applied, target);
    }

    #[cfg(feature = "syntax-highlighting")]
    #[test]
    fn register_capabilities_colours_hosted_code_unless_the_app_brought_its_own() {
        let mut cx = AppContext::new();
        register_capabilities(&mut cx);
        register_capabilities(&mut cx);
        let source = "fn main() {}";
        let area = cx
            .create_component(
                DocumentId::new(1).unwrap(),
                nana_ui_runtime::HostedTextarea::new(source, "rs"),
            )
            .unwrap()
            .stable_id();
        cx.resolve_presentations(&[area]).unwrap();
        let spans = cx
            .world()
            .text_presentation(area)
            .map(|presentation| presentation.spans.clone())
            .unwrap_or_default();
        assert!(
            spans
                .iter()
                .any(|span| &source[span.start..span.end] == "fn"),
            "the keyword has a colour of its own: {spans:?}"
        );

        let mut own = AppContext::new();
        own.register_presenter(Box::new(nana_ui_runtime::TextPresenterFn::new(
            nana_ui_runtime::HIGHLIGHT_PRESENTER,
            |_, _| Vec::new(),
        )))
        .unwrap();
        register_capabilities(&mut own);
        assert!(
            own.replace_presenter(Box::new(SyntectHighlighter))
                .unwrap()
                .is_some()
        );
    }
}
