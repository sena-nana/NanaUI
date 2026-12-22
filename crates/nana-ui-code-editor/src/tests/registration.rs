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
fn register_capabilities_wires_descriptors_and_scroll_hook() {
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
    assert!(caps.get::<RichEditorOps>().is_some());
    assert!(caps.get::<NoteRichEditorScrollHook>().is_some());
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

    let target = ScrollOffset { x: 8.0, y: 24.0 };
    cx_note_rich_editor_scroll(&mut cx, editor.stable_id(), target).unwrap();
    let applied = cx.read(editor, |view| view.scroll_offset).unwrap();
    assert_eq!(applied, target);
}

#[cfg(feature = "syntax-highlighting")]
#[test]
fn registering_twice_keeps_the_presenter_the_application_chose() {
    let mut cx = AppContext::new();
    cx.register_presenter(Box::new(TextPresenterFn::new(
        HIGHLIGHT_PRESENTER,
        |_: &str, _: &HighlightRequest| Vec::new(),
    )))
    .unwrap();
    register_capabilities(&mut cx);
    assert!(
        cx.install(&HighlightPresentation).is_err(),
        "the application's presenter still holds the name"
    );

    let mut cx = AppContext::new();
    register_capabilities(&mut cx);
    register_capabilities(&mut cx);
    assert!(cx.world().has_presenter(HIGHLIGHT_PRESENTER));
}
