use crate::CodeEditor;
use nana_ui_runtime::__framework::test_input::{Gesture, KeyFixture, TestInput};
use nana_ui_runtime::{
    AppContext, DocumentId, Entity, InputModifiers, StableNodeId, TextArea, TextChanged,
    TextCodeFold, TextSelection,
};
use std::sync::{Arc, Mutex};

/// "fn a() {\n    x();\n    y();\n}\nfn b() {}"，块折叠区间
/// `{`（7）到 `}` 之后（28），隐藏三行。
fn fold_value() -> &'static str {
    "fn a() {\n    x();\n    y();\n}\nfn b() {}"
}

const FOLD_BLOCK: TextCodeFold = TextCodeFold { start: 7, end: 28 };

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

fn offered_editor(
    value: &str,
    folds: &[TextCodeFold],
) -> (AppContext, DocumentId, Entity<TextArea>, StableNodeId) {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(
            document,
            TextArea::new(value)
                .code_editor(true)
                .code_folds(Arc::from(folds.to_vec().into_boxed_slice())),
        )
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
fn select_range_sets_sole_selection_clamped_and_clears_extra_cursors() {
    // "a中文"：字节 1..4 是"中"，4..7 是"文"。
    let (mut context, document, area, node) = focused_editor("a中文");
    context
        .update_component(area, |area_view, _| {
            area_view.state.selection = TextSelection::caret(0);
            area_view.state.additional_selections = vec![TextSelection::caret(1)];
        })
        .unwrap();

    // 越界偏移钳到值长度；附加光标清除；start == end 为光标。
    assert!(CodeEditor::select_range(&mut context, document, 100, 200).unwrap());
    assert_eq!(selection_of(&context, node), (7, 7));
    assert!(
        context
            .world()
            .text_input(node)
            .unwrap()
            .additional_selections
            .is_empty()
    );

    // 字符边界钳制：落在"中"内部（2）回退到 1，落在"文"内部（5）回退到 4。
    assert!(CodeEditor::select_range(&mut context, document, 2, 5).unwrap());
    assert_eq!(selection_of(&context, node), (1, 4));

    // 无聚焦编辑器：不消费。
    let mut other = crate::tests::context();
    let other_document = DocumentId::new(9).unwrap();
    assert!(!CodeEditor::select_range(&mut other, other_document, 0, 1).unwrap());
}

#[test]
fn select_range_is_selection_only_and_emits_no_change() {
    let (mut context, document, area, node) = offered_editor(fold_value(), &[FOLD_BLOCK]);
    let changes = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = Arc::clone(&changes);
    context
        .on(
            area,
            move |_view, event: &nana_ui_runtime::TextChanged, _cx| {
                sink.lock().unwrap().push(event.value.clone());
            },
        )
        .unwrap();
    assert!(CodeEditor::toggle_fold(&mut context, document, Some(3)).unwrap());

    // 选区写入 + 折叠展开都不发 change 事件（同 move 命令）。
    assert!(CodeEditor::select_range(&mut context, document, 15, 17).unwrap());
    assert_eq!(CodeEditor::collapsed_folds(&context, document), vec![]);
    assert_eq!(selection_of(&context, node), (15, 17));
    assert_eq!(
        context.world().text_input(node).unwrap().value,
        fold_value()
    );
    assert!(changes.lock().unwrap().is_empty());

    // 选区本就一致：返回 false，依旧零事件。
    assert!(!CodeEditor::select_range(&mut context, document, 15, 17).unwrap());
    assert!(changes.lock().unwrap().is_empty());
}

fn editor(value: &str) -> (AppContext, DocumentId, Entity<TextArea>, StableNodeId) {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new(value).code_editor(true))
        .unwrap();
    let node = area.stable_id();
    context.focus_node(document, node).unwrap();
    (context, document, area, node)
}

fn set_selection(
    context: &mut AppContext,
    area: Entity<TextArea>,
    selection: TextSelection,
    additional: Vec<TextSelection>,
) {
    context
        .update_component(area, |area, _| {
            area.state.selection = selection;
            area.state.additional_selections = additional;
            true
        })
        .unwrap();
}

fn selection_span(context: &AppContext, node: StableNodeId) -> (usize, usize) {
    let state = context.world().text_input(node).unwrap();
    let span = state.selection.ordered();
    (span.start, span.end)
}

#[test]
fn expand_and_shrink_selection_layers() {
    let value = "fn a() { greeting }";
    let (mut context, document, area, node) = editor(value);
    set_selection(&mut context, area, TextSelection::caret(13), Vec::new());

    // 词 → 括号内部 → 全文档。
    assert!(CodeEditor::expand_selection(&mut context, document).unwrap());
    assert_eq!(selection_span(&context, node), (9, 17));
    assert!(CodeEditor::expand_selection(&mut context, document).unwrap());
    assert_eq!(selection_span(&context, node), (8, 18));
    assert!(CodeEditor::expand_selection(&mut context, document).unwrap());
    assert_eq!(selection_span(&context, node), (0, value.len()));
    // 已在全文档：不能再扩展。
    assert!(!CodeEditor::expand_selection(&mut context, document).unwrap());

    // 收缩按扩展历史逐层回退，最后无可收缩。
    assert!(CodeEditor::shrink_selection(&mut context, document).unwrap());
    assert_eq!(selection_span(&context, node), (8, 18));
    assert!(CodeEditor::shrink_selection(&mut context, document).unwrap());
    assert_eq!(selection_span(&context, node), (9, 17));
    assert!(CodeEditor::shrink_selection(&mut context, document).unwrap());
    assert_eq!(selection_span(&context, node), (13, 13));
    assert!(!CodeEditor::shrink_selection(&mut context, document).unwrap());

    // 编辑后历史失效：扩展一次再改值，收缩拒绝。
    assert!(CodeEditor::expand_selection(&mut context, document).unwrap());
    context
        .update_component(area, |area, _| {
            area.state.value = "fn a() { greeting!! }".into();
            true
        })
        .unwrap();
    assert!(!CodeEditor::shrink_selection(&mut context, document).unwrap());
}

#[test]
fn expand_selection_is_independent_per_cursor() {
    // "(aa bb) x (cc dd)"：两个光标分别落在两个括号组的词里。
    let value = "(aa bb) x (cc dd)";
    let (mut context, document, area, node) = editor(value);
    set_selection(
        &mut context,
        area,
        TextSelection::caret(1),
        vec![TextSelection::caret(14)],
    );

    let spans = |context: &AppContext, node: StableNodeId| -> Vec<(usize, usize)> {
        let state = context.world().text_input(node).unwrap();
        state
            .selections()
            .iter()
            .map(|s| (s.ordered().start, s.ordered().end))
            .collect()
    };

    // 第一次扩展：各自选中自己的词。
    assert!(CodeEditor::expand_selection(&mut context, document).unwrap());
    assert_eq!(spans(&context, node), vec![(1, 3), (14, 16)]);
    // 第二次扩展：各自落到自己所在括号对的内部。
    assert!(CodeEditor::expand_selection(&mut context, document).unwrap());
    assert_eq!(spans(&context, node), vec![(1, 6), (11, 16)]);
    // 第三次扩展：都到全文档，融合为一个选区。
    assert!(CodeEditor::expand_selection(&mut context, document).unwrap());
    assert_eq!(spans(&context, node), vec![(0, value.len())]);
    // 收缩逐层回退：先回到括号内部双光标，再回词，再回光标。
    assert!(CodeEditor::shrink_selection(&mut context, document).unwrap());
    assert_eq!(spans(&context, node), vec![(1, 6), (11, 16)]);
    assert!(CodeEditor::shrink_selection(&mut context, document).unwrap());
    assert_eq!(spans(&context, node), vec![(1, 3), (14, 16)]);
    assert!(CodeEditor::shrink_selection(&mut context, document).unwrap());
    // 历史恢复的是扩展前的双光标集合。
    let state = context.world().text_input(node).unwrap();
    assert_eq!(state.additional_selections, vec![TextSelection::caret(14)]);
    assert_eq!(selection_span(&context, node), (1, 1));
    assert!(!CodeEditor::shrink_selection(&mut context, document).unwrap());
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

fn textarea_selection(context: &AppContext, node: StableNodeId) -> (String, usize, usize) {
    let state = context.world().text_input(node).unwrap();
    (
        state.value.to_owned(),
        state.selection.anchor,
        state.selection.focus,
    )
}

/// 挂一个收集 TextChanged 的观察者，供查找/替换命令断言事件发射。
fn track_text_changed(context: &mut AppContext, area: Entity<TextArea>) -> Arc<Mutex<Vec<String>>> {
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    context
        .on(area, move |_area, event: &TextChanged, _cx| {
            sink.lock().unwrap().push(event.value.to_string());
        })
        .unwrap();
    events
}

#[test]
fn goto_focused_text_matching_bracket_jumps_to_the_partner() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("fn main() {}"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let events = track_text_changed(&mut context, area);

    // 光标停在 '{' 之前：跳到配对的 '}' 上（纯移动，不发事件）。
    context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::caret(10);
        })
        .unwrap();
    assert!(CodeEditor::goto_matching_bracket(&mut context, document).unwrap());
    assert_eq!(
        textarea_selection(&context, node),
        ("fn main() {}".into(), 11, 11)
    );
    // 再跳一次回到 '{'。
    assert!(CodeEditor::goto_matching_bracket(&mut context, document).unwrap());
    assert_eq!(
        textarea_selection(&context, node),
        ("fn main() {}".into(), 10, 10)
    );
    assert!(events.lock().unwrap().is_empty());

    // 邻近没有括号时不消费。
    context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::caret(2);
        })
        .unwrap();
    assert!(!CodeEditor::goto_matching_bracket(&mut context, document).unwrap());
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
fn escape_collapses_additional_cursors_and_single_cursor_escape_passes_through() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("ab\ncd\nef"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut adapter = TestInput::default();
    let escape = || {
        Gesture::from(KeyFixture {
            pressed: true,
            key: "Escape".into(),
            text: None,
            code: "Escape".into(),
            repeat: false,
            modifiers: InputModifiers::default(),
        })
    };

    // 多光标：Esc 塌缩到主光标并消费事件。
    set_selections(&mut context, area, (1, 1), vec![(4, 4)]);
    assert!(
        adapter
            .dispatch(&mut context, document, &escape())
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("ab\ncd\nef".into(), (1, 1), vec![])
    );

    // 单光标：Esc 不消费（宿主继续处理），选区不变。
    assert!(
        !adapter
            .dispatch(&mut context, document, &escape())
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("ab\ncd\nef".into(), (1, 1), vec![])
    );
}

#[test]
fn alt_cmd_arrows_add_cursors_by_column_skip_duplicates_and_stay_at_edges() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("abcd\nef\nghij"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut adapter = TestInput::default();
    let alt_cmd = InputModifiers {
        alt: true,
        meta: true,
        ..InputModifiers::default()
    };
    set_selections(&mut context, area, (2, 2), vec![]);

    // Alt+Cmd+Down 在下一行按列加光标；列超出则贴到行尾。
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &edit_key("ArrowDown", None, alt_cmd)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("abcd\nef\nghij".into(), (2, 2), vec![(7, 7)])
    );

    // 再按一次：第二个光标下方按列对齐，第一行光标的候选与已有重复合。
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &edit_key("ArrowDown", None, alt_cmd)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("abcd\nef\nghij".into(), (2, 2), vec![(7, 7), (10, 10)])
    );

    // 文档边缘：手势仍被消费，但不再新增光标。
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &edit_key("ArrowDown", None, alt_cmd)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node).2,
        vec![(7, 7), (10, 10)]
    );

    // Alt+Cmd+Up 回程同样按列对齐（10 -> 7 -> 2 依次被已有光标去重）。
    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("ArrowUp", None, alt_cmd))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node).2,
        vec![(7, 7), (10, 10)]
    );
}

#[test]
fn cmd_d_selects_occurrences_wrapping_and_skipping_covered_spans() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("ab cd ab"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut adapter = TestInput::default();
    let meta = InputModifiers {
        meta: true,
        ..InputModifiers::default()
    };
    set_selections(&mut context, area, (0, 2), vec![]);

    // Cmd+D 选中下一个 "ab"（全词匹配）。
    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("d", None, meta))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("ab cd ab".into(), (0, 2), vec![(6, 8)])
    );

    // 全部出现都已有光标：不再新增（键不被消费）。
    assert!(
        !adapter
            .dispatch(&mut context, document, &edit_key("d", None, meta))
            .unwrap()
            .prevent_default
    );

    // 环形：只留末尾选区时，Cmd+D 绕回文档开头。
    set_selections(&mut context, area, (6, 8), vec![]);
    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("d", None, meta))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("ab cd ab".into(), (6, 8), vec![(0, 2)])
    );

    // 全部选中：裸光标取光标下的词，选中所有出现。
    set_selections(&mut context, area, (1, 1), vec![]);
    assert!(CodeEditor::select_all_occurrences(&mut context, document).unwrap());
    // 裸光标被它所在的词选区吸收（并集后主光标即该词）。
    assert_eq!(
        textarea_selections(&context, node),
        ("ab cd ab".into(), (0, 2), vec![(6, 8)])
    );

    // 收回到主光标；再次收回是空操作。
    assert!(CodeEditor::collapse_selections(&mut context, document).unwrap());
    assert_eq!(textarea_selections(&context, node).2, vec![]);
    assert!(!CodeEditor::collapse_selections(&mut context, document).unwrap());
}

#[test]
fn multi_cursor_code_editing_indents_comments_moves_lines_and_deletes_words() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("  a\n  b").code_editor(true))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut adapter = TestInput::default();
    let control = InputModifiers {
        control: true,
        ..InputModifiers::default()
    };
    let alt = InputModifiers {
        alt: true,
        ..InputModifiers::default()
    };

    // Enter 自动缩进：两个缩进行上的光标各起新行并继承缩进。
    set_selections(&mut context, area, (3, 3), vec![(7, 7)]);
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &edit_key("Enter", Some("\n"), InputModifiers::default())
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("  a\n  \n  b\n  ".into(), (6, 6), vec![(13, 13)])
    );

    // Ctrl+/ 注释切换：每个光标注释自己所在的行。
    context
        .update_component(area, |area, _cx| {
            area.state = nana_ui_runtime::TextInputState::new("aa\nbb");
            area.state.selection = TextSelection::caret(1);
            area.state.additional_selections = vec![TextSelection::caret(4)];
        })
        .unwrap();
    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("/", None, control))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("//aa\n//bb".into(), (3, 3), vec![(8, 8)])
    );

    // Alt+Backspace 词删除：每个光标删到词首。
    context
        .update_component(area, |area, _cx| {
            area.state = nana_ui_runtime::TextInputState::new("aa\nbb");
            area.state.selection = TextSelection::caret(1);
            area.state.additional_selections = vec![TextSelection::caret(4)];
        })
        .unwrap();
    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("Backspace", None, alt))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("a\nb".into(), (0, 0), vec![(2, 2)])
    );

    // Alt+Down 行移动：首行光标把行下移；末行光标在边缘保持不动。
    context
        .update_component(area, |area, _cx| {
            area.state = nana_ui_runtime::TextInputState::new("aa\nbb\ncc");
            area.state.selection = TextSelection::caret(1);
            area.state.additional_selections = vec![TextSelection::caret(7)];
        })
        .unwrap();
    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("ArrowDown", None, alt))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("bb\naa\ncc".into(), (4, 4), vec![(7, 7)])
    );
}
