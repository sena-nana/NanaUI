use crate::{CodeEditor, FindReplaceBar};
use nana_ui_runtime::{
    AccessibilityLive, AppContext, DocumentId, Entity, StableNodeId, TextArea, TextChanged,
    TextFind, TextFindScope, TextInput, TextMatchesFound, TextSearchOptions, TextSelection,
};
use std::sync::{Arc, Mutex};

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
fn find_in_selection_scopes_navigation_and_replace_all() {
    //            0123456789...
    let value = "ab cd ab cd ab";
    let (mut context, _, area, node) = editor(value);
    let options = TextSearchOptions::default();

    // 无选区时 Selection 退化为全局（与 Document 一致）。
    set_selection(&mut context, area, TextSelection::caret(0), Vec::new());
    assert!(
        CodeEditor::find_next(&mut context, node, "ab", options, TextFindScope::Selection).unwrap()
    );
    assert_eq!(selection_span(&context, node), (0, 2));

    // 选区 3..12（"cd ab cd"）：范围内只有一个 "ab"，导航反复循环在
    // 6..8，不越界到边界外或范围外的命中。
    set_selection(&mut context, area, TextSelection::new(3, 12), Vec::new());
    assert!(
        CodeEditor::find_next(&mut context, node, "ab", options, TextFindScope::Selection).unwrap()
    );
    assert_eq!(selection_span(&context, node), (6, 8));
    // 命中已是当前选区：无移动，返回 false 但选区保持。
    assert!(
        !CodeEditor::find_next(&mut context, node, "ab", options, TextFindScope::Selection)
            .unwrap()
    );
    assert_eq!(selection_span(&context, node), (6, 8));
    // 范围内唯一的命中已被选中：再次导航原地不动（返回 false），循环
    // 不越界；上一个同样停在同一命中。
    assert!(
        !CodeEditor::find_next(&mut context, node, "ab", options, TextFindScope::Selection)
            .unwrap()
    );
    assert_eq!(selection_span(&context, node), (6, 8));
    assert!(
        !CodeEditor::find_previous(&mut context, node, "ab", options, TextFindScope::Selection)
            .unwrap()
    );
    assert_eq!(selection_span(&context, node), (6, 8));

    // Document 范围不受限：从 6..8 起下一个命中是 12..14。
    assert!(
        CodeEditor::find_next(&mut context, node, "ab", options, TextFindScope::Document).unwrap()
    );
    assert_eq!(selection_span(&context, node), (12, 14));

    // 替换全部限定在选区内：只有范围内的两个 "cd" 被替换。
    set_selection(&mut context, area, TextSelection::new(3, 12), Vec::new());
    let replaced = CodeEditor::replace_all_matches(
        &mut context,
        node,
        "cd",
        options,
        "X",
        TextFindScope::Selection,
        false,
    )
    .unwrap();
    assert_eq!(replaced, 2);
    assert_eq!(
        context.world().text_input(node).unwrap().value,
        "ab X ab X ab"
    );
}

#[test]
fn replace_all_preserves_case_shapes() {
    let (mut context, _, _area, node) = editor("foo FOO Foo foo");
    let replaced = CodeEditor::replace_all_matches(
        &mut context,
        node,
        "foo",
        TextSearchOptions::default(),
        "bar",
        TextFindScope::Document,
        true,
    )
    .unwrap();
    assert_eq!(replaced, 4);
    let state = context.world().text_input(node).unwrap();
    assert_eq!(state.value, "bar BAR Bar bar");
    // 第一个替换文本被选中。
    assert_eq!(selection_span(&context, node), (0, 3));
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
fn find_next_and_previous_select_matches_without_text_changed() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("ab AB ab"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let events = track_text_changed(&mut context, area);
    let sensitive = TextSearchOptions {
        case_sensitive: true,
        ..TextSearchOptions::default()
    };

    // 大小写敏感："ab" 只命中 0..2 与 6..8。
    assert!(
        CodeEditor::find_next(&mut context, node, "ab", sensitive, TextFindScope::Document)
            .unwrap()
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("ab AB ab".into(), 0, 2)
    );
    assert!(
        CodeEditor::find_next(&mut context, node, "ab", sensitive, TextFindScope::Document)
            .unwrap()
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("ab AB ab".into(), 6, 8)
    );
    // 越过末尾后环绕。
    assert!(
        CodeEditor::find_next(&mut context, node, "ab", sensitive, TextFindScope::Document)
            .unwrap()
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("ab AB ab".into(), 0, 2)
    );
    // 大小写不敏感：从当前选区末端起下一个命中是 "AB"。
    assert!(
        CodeEditor::find_next(
            &mut context,
            node,
            "ab",
            TextSearchOptions::default(),
            TextFindScope::Document
        )
        .unwrap()
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("ab AB ab".into(), 3, 5)
    );
    // 上一个回到第一个 "ab"。
    assert!(
        CodeEditor::find_previous(&mut context, node, "ab", sensitive, TextFindScope::Document)
            .unwrap()
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("ab AB ab".into(), 0, 2)
    );
    // 纯移动：值不变、不发 TextChanged。
    assert!(events.lock().unwrap().is_empty());
    // 空 query 不命中。
    assert!(
        !CodeEditor::find_next(&mut context, node, "", sensitive, TextFindScope::Document).unwrap()
    );
    assert!(
        !CodeEditor::find_previous(&mut context, node, "zz", sensitive, TextFindScope::Document)
            .unwrap()
    );
}

#[test]
fn replace_focused_text_match_replaces_only_a_matching_selection() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("ab ab"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let events = track_text_changed(&mut context, area);
    let options = TextSearchOptions::default();

    // 选中第一个 "ab" 后替换，光标留在替换后的文本后面。
    context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::new(0, 2);
        })
        .unwrap();
    assert!(CodeEditor::replace_match(&mut context, node, "ab", options, "XY", false).unwrap());
    assert_eq!(textarea_selection(&context, node), ("XY ab".into(), 2, 2));
    assert_eq!(*events.lock().unwrap(), vec!["XY ab".to_string()]);

    // 选区不再是匹配，替换拒绝且不发射事件。
    assert!(!CodeEditor::replace_match(&mut context, node, "ab", options, "XY", false).unwrap());
    assert_eq!(textarea_selection(&context, node), ("XY ab".into(), 2, 2));

    // 宿主先查找下一个再替换。
    assert!(
        CodeEditor::find_next(&mut context, node, "ab", options, TextFindScope::Document).unwrap()
    );
    assert_eq!(textarea_selection(&context, node), ("XY ab".into(), 3, 5));
    assert!(CodeEditor::replace_match(&mut context, node, "ab", options, "XY", false).unwrap());
    assert_eq!(textarea_selection(&context, node), ("XY XY".into(), 5, 5));
    assert_eq!(events.lock().unwrap().len(), 2);
}

#[test]
fn replace_all_focused_text_matches_reports_count_and_lands_on_first() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("ab cd ab"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let events = track_text_changed(&mut context, area);

    assert_eq!(
        CodeEditor::replace_all_matches(
            &mut context,
            node,
            "ab",
            TextSearchOptions {
                whole_word: true,
                ..TextSearchOptions::default()
            },
            "X",
            TextFindScope::Document,
            false,
        )
        .unwrap(),
        2
    );
    assert_eq!(textarea_selection(&context, node), ("X cd X".into(), 0, 1));
    assert_eq!(*events.lock().unwrap(), vec!["X cd X".to_string()]);

    // 没有匹配时不修改、不发射事件、计数为 0。
    assert_eq!(
        CodeEditor::replace_all_matches(
            &mut context,
            node,
            "ab",
            TextSearchOptions::default(),
            "X",
            TextFindScope::Document,
            false,
        )
        .unwrap(),
        0
    );
    assert_eq!(
        CodeEditor::replace_all_matches(
            &mut context,
            node,
            "",
            TextSearchOptions::default(),
            "X",
            TextFindScope::Document,
            false
        )
        .unwrap(),
        0
    );
    assert_eq!(events.lock().unwrap().len(), 1);
}

/// The search field has the focus while its query is typed: the editor beside
/// it marks the matches, reports them, and is searched and replaced in.
#[test]
fn an_editor_without_focus_marks_reports_and_replaces_its_matches() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let field = context
        .create_component(document, TextInput::new("a"))
        .unwrap();
    let area = context
        .create_component(document, TextArea::new("b ab a"))
        .unwrap();
    let node = area.stable_id();
    context.focus_node(document, field.stable_id()).unwrap();
    let reports = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&reports);
    context
        .on(area, move |_, found: &TextMatchesFound, _| {
            sink.lock().unwrap().push((found.count, found.current));
        })
        .unwrap();
    let marks = |context: &AppContext| {
        let visual = context.world().text_input_visual(node).unwrap();
        let of = |span: &nana_ui_runtime::TextMatchSpan| (span.offset, span.current);
        visual.matches.iter().map(of).collect::<Vec<_>>()
    };
    let options = TextSearchOptions::default();
    let find = |context: &mut AppContext, query: &str| {
        let query = Arc::from(query);
        context
            .update_component(area, |area, _| {
                area.find = Some(TextFind { query, options });
            })
            .unwrap();
    };

    find(&mut context, "a");
    assert_eq!(marks(&context), [(2, false), (5, false)]);
    let scope = TextFindScope::Document;
    assert!(CodeEditor::find_next(&mut context, node, "a", options, scope).unwrap());
    assert_eq!(marks(&context), [(2, true), (5, false)]);

    find(&mut context, "ab");
    assert!(CodeEditor::find_next(&mut context, node, "ab", options, scope).unwrap());
    assert_eq!(
        marks(&context),
        [(2, true)],
        "a longer query stays on its match"
    );
    assert!(CodeEditor::replace_match(&mut context, node, "ab", options, "ab ab", false).unwrap());
    assert_eq!(marks(&context), [(2, false), (5, false)]);

    context
        .update_component(area, |area, _| area.find = None)
        .unwrap();
    assert_eq!(marks(&context), []);
    assert_eq!(
        *reports.lock().unwrap(),
        [
            (2, None),
            (2, Some(0)),
            (1, None),
            (1, Some(0)),
            (2, None),
            (0, None)
        ]
    );
    assert_eq!(context.world().focused(document), Some(field.stable_id()));
}

/// Replacing and going on to the next match passes over the new text, also
/// when the query is in it.
#[test]
fn replacing_one_after_another_passes_over_a_new_text_with_the_query_in_it() {
    let (mut context, _, area, node) = editor("foo x foo");
    let (options, scope) = (TextSearchOptions::default(), TextFindScope::Document);
    set_selection(&mut context, area, TextSelection::caret(0), Vec::new());
    for _ in 0..2 {
        assert!(CodeEditor::find_next(&mut context, node, "foo", options, scope).unwrap());
        assert!(
            CodeEditor::replace_match(&mut context, node, "foo", options, "foobar", false).unwrap()
        );
    }
    let state = context.world().text_input(node).unwrap();
    assert_eq!(state.value, "foobar x foobar");
}

/// What the search field replaced while it had the focus is one step of the
/// editor's undo once the user goes back there.
#[test]
fn replacing_all_in_an_editor_without_focus_is_one_undo_step() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let field = context
        .create_component(document, TextInput::new("ab"))
        .unwrap();
    let area = context
        .create_component(document, TextArea::new("ab cd ab"))
        .unwrap();
    let node = area.stable_id();
    context.focus_node(document, field.stable_id()).unwrap();
    let (options, scope) = (TextSearchOptions::default(), TextFindScope::Document);
    let replaced =
        CodeEditor::replace_all_matches(&mut context, node, "ab", options, "X", scope, false);
    assert_eq!(replaced.unwrap(), 2);

    context.focus_node(document, node).unwrap();
    assert!(context.undo_focused_text(document).unwrap());
    assert_eq!(context.world().text_input(node).unwrap().value, "ab cd ab");
    assert!(!context.undo_focused_text(document).unwrap());
}

/// Assistive technology hears the result count while the query is typed.
#[test]
fn the_bars_result_count_is_announced() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let bar = context
        .create_component(
            document,
            FindReplaceBar::new().expanded(true).feedback("1 / 3"),
        )
        .unwrap();
    FindReplaceBar::assemble(&mut context, bar).unwrap();
    let world = context.world();
    let announced = |id: StableNodeId| {
        let mut pending = vec![id];
        while let Some(id) = pending.pop() {
            if world.live(id) == Some(AccessibilityLive::Polite) {
                return world.text(id).map(|text| text.to_string());
            }
            pending.extend(world.node(id).unwrap().children.iter().copied());
        }
        None
    };
    assert_eq!(announced(bar.stable_id()).as_deref(), Some("1 / 3"));
}
