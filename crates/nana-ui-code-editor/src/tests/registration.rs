use crate::*;
use nana_ui_runtime::__framework::hooks::{CodeEditorOps, NoteRichEditorScrollHook, RichEditorOps};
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
fn register_capabilities_wires_descriptors_only() {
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
    assert!(caps.get::<CodeEditorOps>().is_none());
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
