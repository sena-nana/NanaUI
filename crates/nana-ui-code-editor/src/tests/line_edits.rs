use crate::CodeEditor;
use nana_ui_runtime::__framework::test_input::{Gesture, KeyFixture, TestInput};
use nana_ui_runtime::{
    AppContext, DocumentId, Entity, InputModifiers, StableNodeId, TextArea, TextChanged,
    TextSelection,
};
use std::sync::{Arc, Mutex};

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

fn shift_key(key: &str) -> Gesture {
    edit_key(
        key,
        None,
        InputModifiers {
            shift: true,
            ..InputModifiers::default()
        },
    )
}

fn textarea_selection(context: &AppContext, node: StableNodeId) -> (String, usize, usize) {
    let state = context.world().text_input(node).unwrap();
    (
        state.value.to_owned(),
        state.selection.anchor,
        state.selection.focus,
    )
}

#[test]
fn code_editor_newline_copies_indent_and_completes_pairs() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("fn a() {\n  x").code_editor(true))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut adapter = TestInput::default();

    // Enter after indented content copies the indentation.
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("Enter"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("fn a() {\n  x\n  ".into(), 15, 15)
    );

    // Typing an open brace completes the pair and parks inside it.
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &edit_key("{", Some("{"), InputModifiers::default())
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("fn a() {\n  x\n  {}".into(), 16, 16)
    );

    // Enter between the pair opens a middle line at the deeper level.
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("Enter"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node).0,
        "fn a() {\n  x\n  {\n  \t\n  }"
    );
    assert_eq!(textarea_selection(&context, node).2, 20);
}

#[test]
fn code_editor_comment_toggle_and_tab_indent_the_line() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("  x").code_editor(true))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut adapter = TestInput::default();
    let meta = InputModifiers {
        meta: true,
        ..InputModifiers::default()
    };

    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("/", None, meta))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node).0, "  //x");
    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("/", None, meta))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node).0, "  x");

    // Tab indents the caret line; Shift+Tab outdents again.
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("Home"))
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("Tab"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node).0, "\t  x");
    assert!(
        adapter
            .dispatch(&mut context, document, &shift_key("Tab"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node).0, "  x");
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
fn alt_arrow_keys_move_and_duplicate_the_caret_line() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("ab\ncd\nef"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let events = track_text_changed(&mut context, area);
    let mut adapter = TestInput::default();
    let alt = InputModifiers {
        alt: true,
        ..InputModifiers::default()
    };
    let alt_shift = InputModifiers {
        alt: true,
        shift: true,
        ..InputModifiers::default()
    };
    // 光标停在 "cd" 行内（偏移 4）。
    context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::caret(4);
        })
        .unwrap();

    // Alt+Up 把 "cd" 移到顶部，选区（光标）跟随移动后的文本。
    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("ArrowUp", None, alt))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("cd\nab\nef".into(), 1, 1)
    );
    assert_eq!(*events.lock().unwrap(), vec!["cd\nab\nef".to_string()]);

    // Alt+Down 移回原位。
    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("ArrowDown", None, alt))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("ab\ncd\nef".into(), 4, 4)
    );

    // Alt+Shift+Down 在下方复制当前行，光标落在副本上。
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &edit_key("ArrowDown", None, alt_shift)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("ab\ncd\ncd\nef".into(), 7, 7)
    );

    // 文档边缘：手势仍被消费（不回落为普通光标移动），但没有编辑。
    context
        .update_component(area, |area, _cx| {
            area.state = nana_ui_runtime::TextInputState::new("top\nbottom");
        })
        .unwrap();
    context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::caret(0);
        })
        .unwrap();
    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("ArrowUp", None, alt))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node).0, "top\nbottom");
}

#[test]
fn cmd_shift_k_ctrl_j_and_case_keys_transform_the_focused_editor() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("ab\ncd\nef"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let events = track_text_changed(&mut context, area);
    let mut adapter = TestInput::default();
    let ctrl_shift = InputModifiers {
        control: true,
        shift: true,
        ..InputModifiers::default()
    };
    let ctrl = InputModifiers {
        control: true,
        ..InputModifiers::default()
    };
    // 光标停在 "cd" 行内。
    context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::caret(4);
        })
        .unwrap();

    // Ctrl+Shift+K 删除光标所在行 "cd"。
    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("k", None, ctrl_shift))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node), ("ab\nef".into(), 3, 3));
    assert_eq!(*events.lock().unwrap(), vec!["ab\nef".to_string()]);

    // Ctrl+J 合并剩余两行（单空格接缝）。
    context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::caret(1);
        })
        .unwrap();
    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("j", None, ctrl))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node).0, "ab ef");
    assert_eq!(events.lock().unwrap().len(), 2);

    // Ctrl+Shift+U 转大写选区，Ctrl+U 转小写。
    context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::new(0, 5);
        })
        .unwrap();
    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("u", None, ctrl_shift))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node), ("AB EF".into(), 0, 5));
    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("u", None, ctrl))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node), ("ab ef".into(), 0, 5));
    assert_eq!(events.lock().unwrap().len(), 4);
}

#[test]
fn sort_focused_text_lines_sorts_dedups_and_emits_one_change() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("pear\napple\npear"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let events = track_text_changed(&mut context, area);
    context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::new(0, "pear\napple\npear".len());
        })
        .unwrap();

    // 升序 + 去重，选区覆盖排序后的块。
    assert!(CodeEditor::sort_lines(&mut context, document, false, true).unwrap());
    assert_eq!(
        textarea_selection(&context, node),
        ("apple\npear".into(), 0, 10)
    );
    assert_eq!(*events.lock().unwrap(), vec!["apple\npear".to_string()]);

    // 降序还原顺序差异。
    context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::new(0, "apple\npear".len());
        })
        .unwrap();
    assert!(CodeEditor::sort_lines(&mut context, document, true, false).unwrap());
    assert_eq!(textarea_selection(&context, node).0, "pear\napple");

    // 单行无变化：拒绝且不发事件。
    context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::caret(2);
        })
        .unwrap();
    assert!(!CodeEditor::sort_lines(&mut context, document, false, false).unwrap());
    assert_eq!(events.lock().unwrap().len(), 2);
}
