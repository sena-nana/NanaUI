use crate::CodeEditor;
use nana_ui_runtime::__framework::test_input::{Gesture, KeyFixture, TestInput};
use nana_ui_runtime::{
    AppContext, DocumentId, Entity, InputModifiers, StableNodeId, TextArea, TextCompletion,
    TextSelection, TextSnippet,
};
use std::sync::Arc;

fn document() -> DocumentId {
    DocumentId::new(1).unwrap()
}

fn value_of(cx: &AppContext, area: nana_ui_runtime::Entity<TextArea>) -> String {
    cx.read(area, |area| area.state.value.to_string()).unwrap()
}

#[test]
fn a_snippet_insertion_is_one_undo_step() {
    let mut cx = crate::tests::context();
    let area = cx
        .create_component(document(), TextArea::new("tail").code_editor(true))
        .unwrap();
    cx.focus_node(document(), area.stable_id()).unwrap();
    CodeEditor::select_range(&mut cx, document(), 0, 0).unwrap();
    let snippet = nana_ui_runtime::TextSnippet::new("let", "let $1 = $2;$0");
    assert!(CodeEditor::insert_snippet(&mut cx, document(), &snippet).unwrap());
    assert_eq!(value_of(&cx, area), "let  = ;tail");
    assert!(cx.undo_focused_text(document()).unwrap());
    assert_eq!(value_of(&cx, area), "tail");
    assert!(cx.redo_focused_text(document()).unwrap());
    assert_eq!(value_of(&cx, area), "let  = ;tail");
}

fn focused_editor(value: &str) -> (AppContext, DocumentId, Entity<TextArea>, StableNodeId) {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new(value).code_editor(true))
        .unwrap();
    let node = area.stable_id();
    context.focus_node(document, node).unwrap();
    (context, document, area, node)
}

fn selection_of(context: &AppContext, node: StableNodeId) -> (usize, usize) {
    let state = context.world().text_input(node).unwrap();
    (state.selection.anchor, state.selection.focus)
}

#[test]
fn snippet_insertion_lands_on_zero_and_tabs_through_stops() {
    let (mut context, document, _area, node) = focused_editor("fn main() {}");
    context
        .update_component(_area, |area, _| {
            area.state.selection = TextSelection::caret(0);
        })
        .unwrap();
    let snippet = TextSnippet::new("let", "let $1 = $2;$0");
    assert!(CodeEditor::insert_snippet(&mut context, document, &snippet).unwrap());
    // `$N` 移除后插入原文，光标停在 `$0`（插入文本末尾）。
    assert_eq!(
        context.world().text_input(node).unwrap().value,
        "let  = ;fn main() {}"
    );
    assert_eq!(selection_of(&context, node), (8, 8));

    // Tab 依次跳 $1、$2；跳完后会话结束，caret 停在最后跳位。
    assert!(CodeEditor::advance_snippet(&mut context, document, false).unwrap());
    assert_eq!(selection_of(&context, node), (4, 4));
    assert!(CodeEditor::advance_snippet(&mut context, document, false).unwrap());
    assert_eq!(selection_of(&context, node), (7, 7));
    // 会话仍在：最后一个跳位之后的 Tab 结束会话（消费最后一次）。
    assert!(CodeEditor::advance_snippet(&mut context, document, false).unwrap());
    assert_eq!(selection_of(&context, node), (7, 7));
    // 会话已结束：Tab 不再被 snippet 消费。
    assert!(!CodeEditor::advance_snippet(&mut context, document, false).unwrap());
}

#[test]
fn snippet_shift_tab_walks_stops_backwards_and_ends_session() {
    let (mut context, document, _area, node) = focused_editor("");
    let snippet = TextSnippet::new("let", "let $1 = $2;$0");
    assert!(CodeEditor::insert_snippet(&mut context, document, &snippet).unwrap());
    // 前进到 $2（第二个跳位）。
    assert!(CodeEditor::advance_snippet(&mut context, document, false).unwrap());
    assert!(CodeEditor::advance_snippet(&mut context, document, false).unwrap());
    assert_eq!(selection_of(&context, node), (7, 7));
    // Shift+Tab 回到 $1；在第一个跳位上再后退即结束会话。
    assert!(CodeEditor::advance_snippet(&mut context, document, true).unwrap());
    assert_eq!(selection_of(&context, node), (4, 4));
    assert!(CodeEditor::advance_snippet(&mut context, document, true).unwrap());
    assert!(!CodeEditor::advance_snippet(&mut context, document, true).unwrap());
}

#[test]
fn snippet_tab_precedes_indent_and_escape_ends_session() {
    let (mut context, document, _area, node) = focused_editor("");
    let snippet = TextSnippet::new("if", "if $1 {\n\t$2\n}$0");
    assert!(CodeEditor::insert_snippet(&mut context, document, &snippet).unwrap());
    assert_eq!(
        context.world().text_input(node).unwrap().value,
        "if  {\n\t\n}"
    );

    // 会话内 Tab 跳位而不是插入缩进（值不变，只有光标移动）。
    assert!(CodeEditor::advance_snippet(&mut context, document, false).unwrap());
    assert_eq!(selection_of(&context, node), (3, 3));
    assert_eq!(
        context.world().text_input(node).unwrap().value,
        "if  {\n\t\n}"
    );
    assert!(CodeEditor::advance_snippet(&mut context, document, false).unwrap());
    assert_eq!(selection_of(&context, node), (7, 7));

    // Esc 结束会话；之后再 Esc 没有会话可结束。
    assert!(CodeEditor::cancel_snippet(&mut context, document).unwrap());
    assert!(!CodeEditor::cancel_snippet(&mut context, document).unwrap());

    // 无会话且代码编辑器：Tab 回到缩进行为。
    assert!(!CodeEditor::advance_snippet(&mut context, document, false).unwrap());
    assert!(CodeEditor::indent(&mut context, document, false).unwrap());
    assert_ne!(
        context.world().text_input(node).unwrap().value,
        "if  {\n\t\n}"
    );
}

#[test]
fn snippet_insert_keeps_additional_cursors_on_primary_only() {
    let (mut context, document, area, node) = focused_editor("ab\ncd");
    context
        .update_component(area, |area_view, _| {
            area_view.state.selection = TextSelection::caret(2);
            area_view.state.additional_selections = vec![TextSelection::caret(5)];
        })
        .unwrap();
    let snippet = TextSnippet::new("x", "[$1]$0");
    assert!(CodeEditor::insert_snippet(&mut context, document, &snippet).unwrap());
    let state = context.world().text_input(node).unwrap();
    // 只作用主光标；附加光标随编辑平移保留（多光标限制，声明行为）。
    assert_eq!(state.value, "ab[]\ncd");
    assert_eq!((state.selection.anchor, state.selection.focus), (4, 4));
    assert_eq!(state.additional_selections, vec![TextSelection::caret(7)]);
}

#[test]
fn external_edit_shifts_snippet_stops_and_ends_session_on_invalidated_stop() {
    let (mut context, document, area, node) = focused_editor("");
    let snippet = TextSnippet::new("let", "let $1 = $2;$0");
    CodeEditor::insert_snippet(&mut context, document, &snippet).unwrap();

    // 在 $0 处打字（插入文本末尾）：跳位不受影响，会话保持。
    context.replace_focused_text(document, "X").unwrap();
    assert!(CodeEditor::advance_snippet(&mut context, document, false).unwrap());
    assert_eq!(selection_of(&context, node), (4, 4));

    // 编辑区间严格覆盖 $1 跳位（删除覆盖它的 span）→ 会话失效结束。
    context
        .update_component(area, |area_view, _| {
            area_view.state.selection = TextSelection::new(2, 6);
        })
        .unwrap();
    assert!(
        context
            .delete_focused_text(document, nana_ui_runtime::TextDeleteKind::Backward)
            .unwrap()
    );
    assert!(!CodeEditor::advance_snippet(&mut context, document, false).unwrap());
}

#[test]
fn snippet_without_stops_never_opens_session() {
    let (mut context, document, _area, node) = focused_editor("");
    let snippet = TextSnippet::new("fn", "fn main() {}");
    assert!(CodeEditor::insert_snippet(&mut context, document, &snippet).unwrap());
    assert_eq!(
        context.world().text_input(node).unwrap().value,
        "fn main() {}"
    );
    assert_eq!(selection_of(&context, node), (12, 12));
    assert!(!CodeEditor::advance_snippet(&mut context, document, false).unwrap());
}

fn completion_editor(
    value: &str,
    completions: Arc<[TextCompletion]>,
) -> (AppContext, DocumentId, Entity<TextArea>, StableNodeId) {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new(value).completions(completions))
        .unwrap();
    let node = area.stable_id();
    context.focus_node(document, node).unwrap();
    (context, document, area, node)
}

fn caret_to(context: &mut AppContext, area: Entity<TextArea>, caret: usize) {
    context
        .update_component(area, |view, _| {
            view.state.selection = nana_ui_runtime::TextSelection::caret(caret);
        })
        .unwrap();
}

#[test]
fn snippet_completion_links_utf8_edits_and_choices_with_tab_navigation() {
    let candidate =
        TextCompletion::new("linked", "snippet").edit(nana_ui_runtime::TextCompletionEdit {
            snippet: Some("${1:颜色} + $1 + ${2|red,blue|} + $2$0".into()),
            variables: Default::default(),
            source: Arc::from("fo"),
            caret: 2,
            range: 0..2,
            text: String::new(),
            additional: vec![],
            stops: vec![],
        });
    let (mut context, document, area, node) = completion_editor("fo", Arc::from([candidate]));
    caret_to(&mut context, area, 2);
    let changes = Arc::new(std::sync::Mutex::new(Vec::new()));
    let emitted = Arc::clone(&changes);
    context
        .on(area, move |_, event: &nana_ui_runtime::TextChanged, _| {
            emitted.lock().unwrap().push(event.value.clone());
        })
        .unwrap();
    assert!(CodeEditor::accept_completion(&mut context, document, None).unwrap());
    assert_eq!(
        context.world().text_input(node).unwrap().value,
        "颜色 + 颜色 + red + red"
    );
    assert_eq!(changes.lock().unwrap().len(), 1);
    assert!(context.replace_focused_text(document, "蓝").unwrap());
    assert_eq!(
        context.world().text_input(node).unwrap().value,
        "蓝 + 蓝 + red + red"
    );
    assert!(context.commit_ime(document, "色").unwrap());
    assert_eq!(
        context.world().text_input(node).unwrap().value,
        "蓝色 + 蓝色 + red + red"
    );
    assert_eq!(
        changes.lock().unwrap().len(),
        3,
        "one event per linked edit"
    );
    assert!(CodeEditor::advance_snippet(&mut context, document, false).unwrap());
    context.reproject_component(area).unwrap();
    assert!(CodeEditor::completion_active(&context, document));
    assert!(CodeEditor::move_completion(&mut context, document, true).unwrap());
    assert!(CodeEditor::accept_completion(&mut context, document, None).unwrap());
    assert_eq!(
        context.world().text_input(node).unwrap().value,
        "蓝色 + 蓝色 + blue + blue"
    );
    assert!(CodeEditor::advance_snippet(&mut context, document, true).unwrap());
    assert_eq!(selection_of(&context, node), (0, 6));
    assert!(context.replace_focused_text(document, "x").unwrap());
    assert_eq!(
        context.world().text_input(node).unwrap().value,
        "x + x + blue + blue"
    );
    assert!(CodeEditor::advance_snippet(&mut context, document, false).unwrap());
    assert!(CodeEditor::advance_snippet(&mut context, document, false).unwrap());
    let end = context.world().text_input(node).unwrap().value.len();
    assert_eq!(selection_of(&context, node), (end, end));
}

fn edit_key(key: &str, text: Option<&str>, modifiers: InputModifiers) -> Gesture {
    Gesture::from(KeyFixture {
        pressed: true,
        key: key.into(),
        text: text.map(str::to_string),
        code: key.into(),
        repeat: false,
        modifiers,
    })
}

fn plain_key(key: &str) -> Gesture {
    edit_key(key, None, InputModifiers::default())
}

fn textarea_selection(context: &AppContext, node: StableNodeId) -> (String, usize, usize) {
    let state = context.world().text_input(node).unwrap();
    (
        state.value.to_owned(),
        state.selection.anchor,
        state.selection.focus,
    )
}

fn textarea_selections(
    context: &AppContext,
    node: StableNodeId,
) -> (String, (usize, usize), Vec<(usize, usize)>) {
    let state = context.world().text_input(node).unwrap();
    (
        state.value.to_owned(),
        (state.selection.anchor, state.selection.focus),
        state
            .additional_selections
            .iter()
            .map(|selection| (selection.anchor, selection.focus))
            .collect(),
    )
}

fn set_selections(
    context: &mut AppContext,
    area: Entity<TextArea>,
    primary: (usize, usize),
    additional: Vec<(usize, usize)>,
) {
    context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::new(primary.0, primary.1);
            area.state.additional_selections = additional
                .into_iter()
                .map(|(anchor, focus)| TextSelection::new(anchor, focus))
                .collect();
        })
        .unwrap();
}

#[test]
fn escape_ends_snippet_session_before_collapsing_cursors() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("ab\ncd"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    set_selections(&mut context, area, (0, 0), vec![(5, 5)]);
    assert!(
        CodeEditor::insert_snippet(
            &mut context,
            document,
            &nana_ui_runtime::TextSnippet::new("s", "[$1]$0"),
        )
        .unwrap()
    );
    let mut adapter = TestInput::default();
    let escape = Gesture::from(KeyFixture {
        pressed: true,
        key: "Escape".into(),
        text: None,
        code: "Escape".into(),
        repeat: false,
        modifiers: InputModifiers::default(),
    });

    // 第一个 Esc：只结束 snippet 会话，多光标保留。
    assert!(
        adapter
            .dispatch(&mut context, document, &escape)
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("[]ab\ncd".into(), (2, 2), vec![(7, 7)])
    );

    // 第二个 Esc：塌缩多光标。
    assert!(
        adapter
            .dispatch(&mut context, document, &escape)
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("[]ab\ncd".into(), (2, 2), vec![])
    );
}

#[test]
fn snippet_session_tab_routes_through_the_adapter_before_indent() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("").code_editor(true))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    assert!(
        CodeEditor::insert_snippet(
            &mut context,
            document,
            &nana_ui_runtime::TextSnippet::new("if", "if $1 {$0"),
        )
        .unwrap()
    );
    let mut adapter = TestInput::default();

    // 会话内 Tab 跳位（消费且不插入缩进）。
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("Tab"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node), ("if  {".into(), 3, 3));

    // 会话结束后 Tab 回到缩进行为。
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("Tab"))
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("Tab"))
            .unwrap()
            .prevent_default
    );
    assert_ne!(textarea_selection(&context, node).0, "if  {");
}

fn completion_items(labels: &[&str]) -> std::sync::Arc<[nana_ui_runtime::TextCompletion]> {
    labels
        .iter()
        .map(|label| nana_ui_runtime::TextCompletion::new(*label, "fn"))
        .collect::<Vec<_>>()
        .into()
}

#[test]
fn escape_closes_completion_after_snippet_and_before_collapse() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(
            document,
            TextArea::new("ab\ncd").completions(completion_items(&["ab"])),
        )
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    set_selections(&mut context, area, (0, 0), vec![(5, 5)]);
    assert!(
        CodeEditor::insert_snippet(
            &mut context,
            document,
            &nana_ui_runtime::TextSnippet::new("s", "[$1]$0"),
        )
        .unwrap()
    );
    // snippet 插入后宿主重喂（组件重投影路径）：弹层重新激活。
    context
        .update_component(area, |view, _| {
            view.completions = completion_items(&["ab"]);
        })
        .unwrap();
    let mut adapter = TestInput::default();
    let escape = Gesture::from(KeyFixture {
        pressed: true,
        key: "Escape".into(),
        text: None,
        code: "Escape".into(),
        repeat: false,
        modifiers: InputModifiers::default(),
    });

    // 第一个 Esc：结束 snippet 会话（弹层与多光标保留）。
    assert!(
        adapter
            .dispatch(&mut context, document, &escape)
            .unwrap()
            .prevent_default
    );
    assert!(
        context
            .world()
            .text_completion_snapshot(node)
            .is_some_and(|snapshot| !snapshot.dismissed)
    );
    assert_eq!(textarea_selections(&context, node).2.len(), 1);

    // 第二个 Esc：关闭补全弹层（多光标保留）。
    assert!(
        adapter
            .dispatch(&mut context, document, &escape)
            .unwrap()
            .prevent_default
    );
    assert!(
        context
            .world()
            .text_completion_snapshot(node)
            .is_some_and(|snapshot| snapshot.dismissed)
    );
    assert_eq!(textarea_selections(&context, node).2.len(), 1);

    // 第三个 Esc：塌缩多光标。
    assert!(
        adapter
            .dispatch(&mut context, document, &escape)
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selections(&context, node).2, vec![]);
}
