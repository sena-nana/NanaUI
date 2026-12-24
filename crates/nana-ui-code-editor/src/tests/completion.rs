use crate::CodeEditor;
use nana_ui_input::{PointerPhase, PointerType};
use nana_ui_runtime::__framework::test_input::{
    Gesture, KeyFixture, PointerFixture, TestInput, WheelFixture,
};
use nana_ui_runtime::scene_contract::{
    WidgetFloatingOverlay, WidgetFloatingOverlayKind as Kind, WidgetPaintOp, WidgetPaintOutput,
    WidgetQuad, WidgetTaggedOp,
};
use nana_ui_runtime::{
    AccessibilityState, AppContext, ComputedStyle, DocumentId, Entity, InputModifiers, LayoutBox,
    MeasureTextShaper, MutationQueue, NodeKind, NodeStyle, StableNodeId, TextArea, TextChanged,
    TextCompletion, TextContent, TextInputState, TextMetrics, TextSelection, TextShaper,
    TextSignatureHelp, UiWorld,
};
use std::sync::Arc;
use std::time::Duration;

fn items(labels: &[&str]) -> Arc<[TextCompletion]> {
    labels
        .iter()
        .map(|label| TextCompletion::new(*label, "fn"))
        .collect::<Vec<_>>()
        .into()
}

fn selection_of(context: &AppContext, node: StableNodeId) -> (usize, usize) {
    let state = context.world().text_input(node).unwrap();
    (state.selection.anchor, state.selection.focus)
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

fn session_of(context: &AppContext, node: StableNodeId) -> Option<(usize, usize, bool, usize)> {
    nana_ui_runtime::__framework::world_text_completion_view(context.world(), node).map(|state| {
        (
            state.items.len(),
            state.selected,
            state.dismissed,
            state.scroll,
        )
    })
}

fn caret_to(context: &mut AppContext, area: Entity<TextArea>, caret: usize) {
    context
        .update_component(area, |view, _| {
            view.state.selection = nana_ui_runtime::TextSelection::caret(caret);
        })
        .unwrap();
}

#[test]
fn feed_activates_session_and_same_feed_keeps_selection() {
    let (mut context, document, area, node) = completion_editor("fn f", items(&["fn", "format"]));
    // 喂入非空列表激活会话：选中第一条。
    assert_eq!(session_of(&context, node), Some((2, 0, false, 0)));

    // Down：钳在最后一条（导航无可做，返回 false，但弹层仍活跃）。
    assert!(CodeEditor::move_completion(&mut context, document, true).unwrap());
    assert_eq!(session_of(&context, node), Some((2, 1, false, 0)));
    assert!(!CodeEditor::move_completion(&mut context, document, true).unwrap());
    assert_eq!(session_of(&context, node), Some((2, 1, false, 0)));

    // 重喂相同列表：键盘选中保持。
    context
        .update_component(area, |view, _| {
            view.completions = items(&["fn", "format"]);
        })
        .unwrap();
    assert_eq!(session_of(&context, node), Some((2, 1, false, 0)));

    // 重喂不同列表：视为新会话（选中归零、重新打开）。
    context
        .update_component(area, |view, _| {
            view.completions = items(&["format"]);
        })
        .unwrap();
    assert_eq!(session_of(&context, node), Some((1, 0, false, 0)));

    // 喂空列表：会话移除（弹层关闭）。
    context
        .update_component(area, |view, _| {
            view.completions = Arc::from([]);
        })
        .unwrap();
    assert_eq!(session_of(&context, node), None);
}

#[test]
fn navigation_scrolls_window_and_clamps() {
    let (mut context, document, _area, node) = completion_editor(
        "",
        items(&["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"]),
    );
    // Down 走到第 9 条：第 9 步时窗口滑出一页（scroll = 8 + 1 - 8 = 1）。
    for _ in 0..8 {
        assert!(CodeEditor::move_completion(&mut context, document, true).unwrap());
    }
    assert_eq!(session_of(&context, node), Some((10, 8, false, 1)));
    // 第 10 条：窗口再次滑动使选中项可见（scroll = 9 + 1 - 8 = 2）。
    assert!(CodeEditor::move_completion(&mut context, document, true).unwrap());
    assert_eq!(session_of(&context, node), Some((10, 9, false, 2)));
    // 边界：再 Down 不再移动（导航返回 false 表示无可做）。
    assert!(!CodeEditor::move_completion(&mut context, document, true).unwrap());
    // Up 回到第一条：scroll 跟回 0。
    for _ in 0..9 {
        assert!(CodeEditor::move_completion(&mut context, document, false).unwrap());
    }
    assert_eq!(session_of(&context, node), Some((10, 0, false, 0)));
    assert!(!CodeEditor::move_completion(&mut context, document, false).unwrap());
}

#[test]
fn accept_replaces_word_prefix_and_emits_one_change() {
    let (mut context, document, area, node) =
        completion_editor("let x = fo", items(&["food", "foobar"]));
    caret_to(&mut context, area, "let x = fo".len());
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

    // 接受选中项（第一条）：光标前的词前缀 `fo` 替换为 label，一次
    // TextChanged，光标停在插入末尾。
    assert!(CodeEditor::accept_completion(&mut context, document, None).unwrap());
    assert_eq!(
        context.world().text_input(node).unwrap().value,
        "let x = food"
    );
    assert_eq!(
        selection_of(&context, node),
        ("let x = food".len(), "let x = food".len())
    );
    assert_eq!(*changes.lock().unwrap(), vec!["let x = food".to_string()]);

    // 点击接受第二行候选：替换同一词前缀，再发一次 TextChanged。
    caret_to(&mut context, area, "let x = food".len());
    assert!(CodeEditor::accept_completion(&mut context, document, Some(1)).unwrap());
    assert_eq!(
        context.world().text_input(node).unwrap().value,
        "let x = foobar"
    );
    assert_eq!(changes.lock().unwrap().len(), 2);
}

#[test]
fn dismiss_sticks_for_same_list_and_reopens_on_new_list() {
    let (mut context, document, area, node) = completion_editor("f", items(&["fn", "format"]));
    assert_eq!(session_of(&context, node), Some((2, 0, false, 0)));

    // Esc 关闭：会话数据保留但 dismissed 置位；重复关闭返回 false
    // （Esc 落到后续优先级）。
    assert!(CodeEditor::dismiss_completion(&mut context, document).unwrap());
    assert_eq!(session_of(&context, node), Some((2, 0, true, 0)));
    assert!(!CodeEditor::dismiss_completion(&mut context, document).unwrap());

    // 光标移动触发组件重投影、宿主重喂相同列表：弹层不复活。
    caret_to(&mut context, area, 0);
    assert_eq!(session_of(&context, node), Some((2, 0, true, 0)));

    // 打字后宿主重喂不同列表：新会话（重新打开、选中归零）。
    caret_to(&mut context, area, 1);
    context
        .update_component(area, |view, _| {
            view.completions = items(&["format"]);
        })
        .unwrap();
    assert_eq!(session_of(&context, node), Some((1, 0, false, 0)));

    // 无会话时 dismiss 与导航都返回 false。
    context
        .update_component(area, |view, _| {
            view.completions = Arc::from([]);
        })
        .unwrap();
    assert!(!CodeEditor::dismiss_completion(&mut context, document).unwrap());
    assert!(!CodeEditor::move_completion(&mut context, document, true).unwrap());
    assert!(!CodeEditor::accept_completion(&mut context, document, None).unwrap());
}

#[test]
fn completion_wheel_scroll_clamps_into_range() {
    let (mut context, document, _area, node) =
        completion_editor("", items(&["a", "b", "c", "d", "e"]));
    // 向列表末尾方向滚过边界：钳在最后一条可见。
    assert!(CodeEditor::scroll_completion(&mut context, document, 7).unwrap());
    assert_eq!(session_of(&context, node), Some((5, 0, false, 4)));
    // 回滚到顶。
    assert!(CodeEditor::scroll_completion(&mut context, document, -9).unwrap());
    assert_eq!(session_of(&context, node), Some((5, 0, false, 0)));
    // 无会话时不消费。
    context
        .update_component(_area, |view, _| {
            view.completions = Arc::from([]);
        })
        .unwrap();
    assert!(!CodeEditor::scroll_completion(&mut context, document, 1).unwrap());
}

#[test]
fn signature_showing_is_reported_for_escape_two_stage() {
    let (mut context, document, area, _node) = completion_editor("mix(", items(&["mix", "max"]));
    assert!(!CodeEditor::signature_showing(&context, document));
    assert!(CodeEditor::completion_active(&context, document));
    context
        .update_component(area, |view, _| {
            view.signature = Some(TextSignatureHelp::new(
                "mix",
                "",
                vec![("e1".into(), String::new())],
                0,
            ));
        })
        .unwrap();
    assert!(CodeEditor::signature_showing(&context, document));
    assert!(
        CodeEditor::completion_active(&context, document),
        "签名在场时补全会话仍保持"
    );
}

#[test]
fn accept_only_edits_primary_cursor_and_maps_additional() {
    let (mut context, document, area, node) = completion_editor("fo\nfo", items(&["food"]));
    context
        .update_component(area, |view, _| {
            view.state.selection = nana_ui_runtime::TextSelection::caret(2);
            view.state.additional_selections = vec![nana_ui_runtime::TextSelection::caret(5)];
        })
        .unwrap();
    assert!(CodeEditor::accept_completion(&mut context, document, None).unwrap());
    let state = context.world().text_input(node).unwrap();
    // 只作用主光标；附加光标随编辑平移保留（与 snippet 同款限制）。
    assert_eq!(state.value, "food\nfo");
    assert_eq!(state.selection, nana_ui_runtime::TextSelection::caret(4));
    assert_eq!(
        state.additional_selections,
        vec![nana_ui_runtime::TextSelection::caret(7)]
    );
}

#[test]
fn completion_transaction_inserts_server_text_and_additions_once_with_placeholder_selection() {
    let source = "// header\nfo_tail";
    let edit = nana_ui_runtime::TextCompletionEdit {
        snippet: None,
        variables: Default::default(),
        source: Arc::from(source),
        caret: 12,
        range: 10..source.len(),
        text: "foo(value, other)".into(),
        additional: vec![(0..0, "// added\n".into())],
        stops: vec![4..9, 11..16, 17..17],
    };
    let candidate = TextCompletion::new("display label", "fn").edit(edit);
    let (mut context, document, area, node) = completion_editor(source, Arc::from([candidate]));
    caret_to(&mut context, area, 12);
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
        "// added\n// header\nfoo(value, other)"
    );
    assert_eq!(
        changes.lock().unwrap().len(),
        1,
        "one change produces one host undo transaction"
    );
    assert_eq!(selection_of(&context, node), (23, 28));
    assert!(context.replace_focused_text(document, "x").unwrap());
    assert!(CodeEditor::advance_snippet(&mut context, document, false).unwrap());
    assert_eq!(selection_of(&context, node), (26, 31));
}

#[test]
fn completion_transaction_rejects_stale_source_caret_and_overlapping_edits() {
    for (source, caret, additional) in [
        ("old", 2, vec![]),
        ("fo", 1, vec![]),
        ("fo", 2, vec![(0..1, "x".into())]),
    ] {
        let candidate =
            TextCompletion::new("label", "fn").edit(nana_ui_runtime::TextCompletionEdit {
                snippet: None,
                variables: Default::default(),
                source: Arc::from(source),
                caret,
                range: 0..2,
                text: "foo()".into(),
                additional,
                stops: vec![],
            });
        let (mut context, document, area, node) = completion_editor("fo", Arc::from([candidate]));
        caret_to(&mut context, area, 2);
        assert!(!CodeEditor::accept_completion(&mut context, document, None).unwrap());
        assert_eq!(context.world().text_input(node).unwrap().value, "fo");
    }
}

#[test]
fn completion_accepted_event_fires_on_accepts_and_skips_rejects() {
    let accepted = Arc::new(std::sync::Mutex::new(Vec::new()));
    let subscribe =
        |context: &mut AppContext,
         area: Entity<TextArea>,
         sink: &Arc<std::sync::Mutex<Vec<nana_ui_runtime::TextCompletionAccepted>>>| {
            let sink = Arc::clone(sink);
            context
                .on(
                    area,
                    move |_, event: &nana_ui_runtime::TextCompletionAccepted, _| {
                        sink.lock().unwrap().push(event.clone());
                    },
                )
                .unwrap();
        };

    // (a) word-prefix accept (Enter / row: None) & (b) click accept (row: Some(idx)),
    // plus plain typing does NOT emit TextCompletionAccepted.
    let candidates = items(&["food", "foobar"]);
    let (mut context, document, area, _node) = completion_editor("fo", candidates.clone());
    caret_to(&mut context, area, 2);
    subscribe(&mut context, area, &accepted);
    assert!(context.replace_focused_text(document, "x").unwrap());
    assert!(accepted.lock().unwrap().is_empty());
    assert!(
        context
            .update_component(area, |view, _| {
                view.state.value = "fo".into();
                view.state.selection = nana_ui_runtime::TextSelection::caret(2);
            })
            .is_ok()
    );
    assert!(CodeEditor::accept_completion(&mut context, document, None).unwrap());
    assert!(CodeEditor::accept_completion(&mut context, document, Some(1)).unwrap());

    // (d) identical-text accept via word-prefix (changed == false: "foobar" -> "foobar")
    let exact_word = items(&["foobar"]);
    context
        .update_component(area, |view, _| {
            view.completions = Arc::clone(&exact_word);
        })
        .unwrap();
    assert!(!CodeEditor::accept_completion(&mut context, document, None).unwrap());

    // (c) item.edit accept and (d) identical-text item.edit accept ("/clear" -> "/clear")
    let slash_partial =
        TextCompletion::new("/clear", "cmd").edit(nana_ui_runtime::TextCompletionEdit {
            snippet: None,
            variables: Default::default(),
            source: Arc::from("/cl"),
            caret: 3,
            range: 0..3,
            text: "/clear".into(),
            additional: vec![],
            stops: vec![],
        });
    let slash_exact =
        TextCompletion::new("/clear", "cmd").edit(nana_ui_runtime::TextCompletionEdit {
            snippet: None,
            variables: Default::default(),
            source: Arc::from("/clear"),
            caret: 6,
            range: 0..6,
            text: "/clear".into(),
            additional: vec![],
            stops: vec![],
        });
    let slash_stale =
        TextCompletion::new("/clear", "cmd").edit(nana_ui_runtime::TextCompletionEdit {
            snippet: None,
            variables: Default::default(),
            source: Arc::from("/other"),
            caret: 6,
            range: 0..6,
            text: "/clear".into(),
            additional: vec![],
            stops: vec![],
        });
    context
        .update_component(area, |view, _| {
            view.state.value = "/cl".into();
            view.state.selection = nana_ui_runtime::TextSelection::caret(3);
            view.completions = Arc::from([slash_partial.clone()]);
        })
        .unwrap();
    assert!(CodeEditor::accept_completion(&mut context, document, None).unwrap());
    context
        .update_component(area, |view, _| {
            view.completions = Arc::from([slash_exact.clone()]);
        })
        .unwrap();
    assert!(CodeEditor::accept_completion(&mut context, document, None).unwrap());

    // Stale item.edit and out-of-range row do NOT emit.
    context
        .update_component(area, |view, _| {
            view.completions = Arc::from([slash_stale]);
        })
        .unwrap();
    assert!(!CodeEditor::accept_completion(&mut context, document, None).unwrap());
    assert!(!CodeEditor::accept_completion(&mut context, document, Some(99)).unwrap());

    let log = accepted.lock().unwrap();
    assert_eq!(
        *log,
        vec![
            nana_ui_runtime::TextCompletionAccepted {
                index: 0,
                item: candidates[0].clone(),
            },
            nana_ui_runtime::TextCompletionAccepted {
                index: 1,
                item: candidates[1].clone(),
            },
            nana_ui_runtime::TextCompletionAccepted {
                index: 0,
                item: exact_word[0].clone(),
            },
            nana_ui_runtime::TextCompletionAccepted {
                index: 0,
                item: slash_partial,
            },
            nana_ui_runtime::TextCompletionAccepted {
                index: 0,
                item: slash_exact,
            },
        ]
    );
}

fn wheel(x: f32, y: f32, delta_y: f32) -> Gesture {
    Gesture::from(WheelFixture {
        x,
        y,
        delta_x: 0.0,
        delta_y,
        line_delta: true,
        modifiers: InputModifiers::default(),
    })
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

fn completion_items(labels: &[&str]) -> std::sync::Arc<[nana_ui_runtime::TextCompletion]> {
    labels
        .iter()
        .map(|label| nana_ui_runtime::TextCompletion::new(*label, "fn"))
        .collect::<Vec<_>>()
        .into()
}

/// 布局 + shape + 命中测试的完整几何环境（指针/滚轮路由需要）。
fn shape_completion_editor(context: &mut AppContext, document: DocumentId, node: StableNodeId) {
    context.resolve_styles(&[node]).unwrap();
    context.shape_text(&[node], &mut MeasureTextShaper).unwrap();
    context.rebuild_hit_test(document);
}

fn completion_popup_geometry(
    context: &AppContext,
    node: StableNodeId,
) -> nana_ui_runtime::TextCompletionPopup {
    nana_ui_runtime::__framework::world_text_input_geometry(context.world(), node)
        .expect("text input geometry")
        .completion_popup
        .expect("completion popup geometry")
}

#[test]
fn completion_popup_owns_navigation_and_accept_keys() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(
            document,
            TextArea::new("let fo").completions(completion_items(&["food", "foobar"])),
        )
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    set_selections(&mut context, area, (6, 6), vec![]);
    let mut adapter = TestInput::default();
    let selected = |context: &AppContext, node| {
        context
            .world()
            .text_completion_snapshot(node)
            .map(|snapshot| (snapshot.selected, snapshot.dismissed))
    };

    // Down：弹层消费（选区不动），候选选中移到第二条。
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("ArrowDown"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node), ("let fo".into(), 6, 6));
    assert_eq!(selected(&context, node), Some((1, false)));

    // Up：回到第一条。
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("ArrowUp"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(selected(&context, node), Some((0, false)));

    // Enter：接受选中项，一次 TextChanged，光标落在插入末尾。
    let changes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = std::sync::Arc::clone(&changes);
    context
        .on(area, move |_view, event: &TextChanged, _cx| {
            sink.lock().unwrap().push(event.value.to_string());
        })
        .unwrap();
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("Enter"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("let food".into(), 8, 8)
    );
    assert_eq!(*changes.lock().unwrap(), vec!["let food".to_string()]);

    // 宿主重喂（组件重投影）：会话重新激活，Tab 同样接受。
    context
        .update_component(area, |view, _| {
            view.completions = completion_items(&["food"]);
        })
        .unwrap();
    assert_eq!(selected(&context, node), Some((0, false)));
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("Tab"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("let food".into(), 8, 8)
    );

    // 打字穿透正常编辑：committed value 直接更新（弹层保持，过滤
    // 由宿主重喂驱动）。
    context
        .update_component(area, |view, _| {
            view.completions = completion_items(&["food"]);
        })
        .unwrap();
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &edit_key("s", Some("s"), InputModifiers::default())
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("let foods".into(), 9, 9)
    );
}

#[test]
fn modified_keys_pass_through_while_completion_active() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(
            document,
            TextArea::new("ab ab").completions(completion_items(&["ab"])),
        )
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    set_selections(&mut context, area, (1, 1), vec![]);
    let mut adapter = TestInput::default();

    // Cmd+D 穿透：选中下一出现（多光标 +1），弹层保持。
    let meta_d = edit_key(
        "d",
        None,
        InputModifiers {
            meta: true,
            ..InputModifiers::default()
        },
    );
    assert!(
        adapter
            .dispatch(&mut context, document, &meta_d)
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("ab ab".into(), (1, 1), vec![(3, 5)])
    );
    assert!(
        context
            .world()
            .text_completion_snapshot(node)
            .is_some_and(|snapshot| !snapshot.dismissed)
    );
}

#[test]
fn completion_click_accepts_row_and_wheel_scrolls_overlay() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(
            document,
            TextArea::new("").completions(completion_items(&["alpha", "beta", "gamma", "delta"])),
        )
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut layout = MutationQueue::new();
    layout.write_layout(
        node,
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 140.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    shape_completion_editor(&mut context, document, node);

    // 点击弹层第二行：接受该候选（beta），不落光标。
    let popup = completion_popup_geometry(&context, node);
    let row = &popup.rows[1];
    let click = |x: f32, y: f32, phase: PointerPhase| {
        Gesture::from(PointerFixture {
            phase,
            pointer_id: 7,
            pointer_type: PointerType::Mouse,
            x,
            y,
            screen_x: x,
            screen_y: y,
            button: 0,
            buttons: u16::from(phase == PointerPhase::Down),
            pressure: 1.0,
            tangential_pressure: 0.0,
            tilt_x: 0,
            tilt_y: 0,
            twist: 0,
            is_primary: true,
            activation_click: false,
            modifiers: InputModifiers::default(),
        })
    };
    let mut shaper = MeasureTextShaper;
    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch_with_shaper(
                &mut context,
                document,
                &click(row.bounds.x + 2.0, row.bounds.y + 2.0, PointerPhase::Down),
                Duration::ZERO,
                Some(&mut shaper),
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node), ("beta".into(), 4, 4));

    // 重喂十条候选并重建几何：滚轮落在弹层面板内滚动弹层（消费），
    // 不落到编辑器滚动。
    context
        .update_component(area, |view, _| {
            view.completions =
                completion_items(&["a1", "a2", "a3", "a4", "a5", "a6", "a7", "a8", "a9", "a10"]);
            view.state.selection = nana_ui_runtime::TextSelection::caret(4);
        })
        .unwrap();
    shape_completion_editor(&mut context, document, node);
    let popup = completion_popup_geometry(&context, node);
    let scroll = |context: &AppContext| {
        context
            .world()
            .text_completion_snapshot(node)
            .map(|snapshot| snapshot.scroll)
    };
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &wheel(popup.panel.x + 3.0, popup.panel.y + 3.0, 3.0)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(scroll(&context), Some(1));
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &wheel(popup.panel.x + 3.0, popup.panel.y + 3.0, -3.0)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(scroll(&context), Some(0));

    // hover 浮窗滚轮：正文按行滚动并被消费。
    context
        .update_component(area, |view, _| {
            view.hover = Some(nana_ui_runtime::TextHover::new(
                0,
                "beta",
                "one\ntwo\nthree",
            ));
        })
        .unwrap();
    shape_completion_editor(&mut context, document, node);
    let hover_panel =
        nana_ui_runtime::__framework::world_text_input_geometry(context.world(), node)
            .expect("text input geometry")
            .hover_popup
            .expect("hover popup")
            .panel;
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &wheel(hover_panel.x + 3.0, hover_panel.y + 3.0, 3.0)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().text_hover_scroll(node), 1);
}

#[test]
fn hover_wheel_scrolls_without_editor_focus() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(
            document,
            TextArea::new("alpha beta").hover(Some(nana_ui_runtime::TextHover::new(
                6,
                "beta",
                "one\ntwo\nthree",
            ))),
        )
        .unwrap();
    let node = area.stable_id();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        node,
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 140.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    shape_completion_editor(&mut context, document, node);
    let hover_panel =
        nana_ui_runtime::__framework::world_text_input_geometry(context.world(), node)
            .expect("text input geometry")
            .hover_popup
            .expect("hover popup")
            .panel;
    let mut adapter = TestInput::default();

    // 编辑器未聚焦：滚轮落在 hover 面板内仍滚动该面板（命中测试驱动，
    // hover 显示不要求焦点）。
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &wheel(hover_panel.x + 3.0, hover_panel.y + 3.0, 3.0)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().text_hover_scroll(node), 1);

    // 面板外：不消费，落回编辑器/文档滚动。
    assert!(
        !adapter
            .dispatch(&mut context, document, &wheel(-50.0, -50.0, 3.0))
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().text_hover_scroll(node), 1);
}

fn node(value: u64) -> StableNodeId {
    StableNodeId::new(value).unwrap()
}

fn document(value: u64) -> DocumentId {
    DocumentId::new(value).unwrap()
}

fn box_at(x: f32, y: f32, width: f32, height: f32) -> LayoutBox {
    LayoutBox {
        x,
        y,
        width,
        height,
    }
}

#[derive(Default)]
struct FunctionalShaper {
    calls: Vec<StableNodeId>,
}

impl TextShaper for FunctionalShaper {
    fn shape(
        &mut self,
        id: StableNodeId,
        text: &TextContent,
        style: &ComputedStyle,
        _constraints: nana_ui_runtime::TextShapeConstraints,
    ) -> TextMetrics {
        self.calls.push(id);
        TextMetrics {
            width: text.value.chars().count() as f32 * style.font_size,
            height: style.font_size,
            ascent: None,
        }
    }
}

/// 多行编辑器 + 聚焦 + 候选会话的测试节点（几何完整可用）。
fn overlay_editor(
    world: &mut UiWorld,
    value: &str,
    caret: usize,
    items: Arc<[nana_ui_runtime::TextCompletion]>,
) -> StableNodeId {
    let mut queue = MutationQueue::new();
    queue.create(
        node(1),
        document(1),
        NodeKind::Element {
            tag: "textarea".into(),
        },
    );
    queue.set_widget_visual(
        node(1),
        Some(nana_ui_runtime::TextInputVisual {
            placeholder: Arc::from(""),
            size: nana_ui_core::ControlSize::Medium,
            secure: false,
            invalid: false,
            steppers: false,
            character_counter: None,
            diagnostics: Arc::from([]),
            matches: Arc::from([]),
            color_swatches: Arc::from([]),
            atoms: Arc::from([]),
            line_numbers: false,
            indent_guides: None,
            folds: Arc::from([]),
            git_marks: Arc::from([]),
            editor_options: Default::default(),
        }),
    );
    queue.set_style(
        node(1),
        NodeStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                height: Some(nana_ui_core::LengthSpec::Px(140.0)),
                width: Some(nana_ui_core::LengthSpec::Px(200.0)),
                font_size: Some(10.0),
                line_height: Some(nana_ui_core::LineHeightSpec::Absolute(14.0)),
                ..nana_ui_core::LayoutStyle::default()
            }),
            ..NodeStyle::default()
        },
    );
    queue.set_text_input(
        node(1),
        Some(TextInputState {
            value: value.into(),
            selection: nana_ui_runtime::TextSelection::caret(caret),
            additional_selections: Vec::new(),
        }),
    );
    queue.set_accessibility(
        node(1),
        AccessibilityState {
            multiline: true,
            editable: true,
            ..AccessibilityState::default()
        },
    );
    queue.set_interaction(
        node(1),
        nana_ui_runtime::InteractionState {
            pointer_events: true,
            focusable: true,
        },
    );
    queue.write_layout(
        node(1),
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 140.0,
        },
    );
    CodeEditor::set_text_input_completions(&mut queue, node(1), items);
    queue.request_focus(document(1), Some(node(1)));
    world.commit(queue).unwrap();
    world.resolve_styles(&[node(1)]).unwrap();
    world.take_system_work();
    let mut shaper = FunctionalShaper::default();
    world.shape_text(&[node(1)], &mut shaper).unwrap();
    node(1)
}

#[test]
fn completion_popup_anchors_below_flips_above_and_hit_tests_rows() {
    let mut world = UiWorld::default();
    let items: Arc<[nana_ui_runtime::TextCompletion]> = (0..4)
        .map(|index| nana_ui_runtime::TextCompletion::new(format!("item{index}"), "fn"))
        .collect::<Vec<_>>()
        .into();
    // 光标在第 0 行（行底 y=14）：弹层出现在光标行下方。
    let id = overlay_editor(&mut world, "a\nb\nc\nd\ne\nf", 1, items.clone());
    let nana_ui_runtime::TextInputGeometry {
        completion_popup, ..
    } = nana_ui_runtime::__framework::world_text_input_geometry(&world, id).unwrap();
    let popup = completion_popup.expect("popup below caret line");
    assert_eq!(popup.first_row, 0);
    assert_eq!(popup.selected, 0);
    assert_eq!(popup.rows.len(), 4);
    // 行高 14、内边距 4：面板顶 = 行底 14 + 间隙 4 = 18；宽度按
    // FunctionalShaper 度量（label 5 字×10=50，kind "fn"=20）+ 行距
    // 12 + 内边距 16。
    assert_eq!(popup.panel.y, 18.0);
    assert_eq!(popup.panel.height, 4.0 * 14.0 + 8.0);
    assert_eq!(popup.panel.width, 50.0 + 12.0 + 20.0 + 16.0);
    // 行命中返回绝对候选下标。
    let row = &popup.rows[1];
    assert_eq!(
        world.text_completion_hit(id, row.bounds.x + 1.0, row.bounds.y + 1.0),
        Some(1)
    );
    assert_eq!(world.text_completion_hit(id, -100.0, -100.0), None);

    // 光标移到最后一行（行顶 y=70）：下方放不下（70+14+4+64 > 138）
    // 且上方放得下（70-4-64 = 2 ≥ 2）→ 翻转到光标行上方。
    let mut queue = MutationQueue::new();
    queue.set_text_input(
        id,
        Some(TextInputState {
            value: "a\nb\nc\nd\ne\nf".into(),
            selection: nana_ui_runtime::TextSelection::caret("a\nb\nc\nd\ne\nf".len()),
            additional_selections: Vec::new(),
        }),
    );
    world.commit(queue).unwrap();
    world.take_system_work();
    let mut shaper = FunctionalShaper::default();
    world.shape_text(&[id], &mut shaper).unwrap();
    let nana_ui_runtime::TextInputGeometry {
        completion_popup, ..
    } = nana_ui_runtime::__framework::world_text_input_geometry(&world, id).unwrap();
    let popup = completion_popup.expect("popup flips above caret line");
    assert_eq!(popup.panel.y, 2.0);

    // Esc 关闭：弹层几何消失（会话保留），命中也为 None。
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_completion_dismissed(&mut queue, id);
    world.commit(queue).unwrap();
    world.take_system_work();
    let nana_ui_runtime::TextInputGeometry {
        completion_popup, ..
    } = nana_ui_runtime::__framework::world_text_input_geometry(&world, id).unwrap();
    assert!(completion_popup.is_none());
    assert!(!world.text_completion_panel_hit(id, 10.0, 10.0));

    // 宿主显式重开：清除关闭标记、选中归零，弹层几何恢复。
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_completion_reopened(&mut queue, id);
    world.commit(queue).unwrap();
    world.take_system_work();
    let state = nana_ui_runtime::__framework::world_text_completion_view(&world, id)
        .expect("completion session kept");
    assert!(!state.dismissed);
    assert_eq!(state.selected, 0);
    assert_eq!(state.scroll, 0);
    let nana_ui_runtime::TextInputGeometry {
        completion_popup, ..
    } = nana_ui_runtime::__framework::world_text_input_geometry(&world, id).unwrap();
    assert!(completion_popup.is_some(), "重开后弹层几何恢复");
}

#[test]
fn completion_popup_uses_document_viewport_to_flip_above_bottom_docked_editor() {
    let mut world = UiWorld::default();
    let items: Arc<[nana_ui_runtime::TextCompletion]> = (0..6)
        .map(|index| nana_ui_runtime::TextCompletion::new(format!("/cmd{index}"), "cmd"))
        .collect::<Vec<_>>()
        .into();
    let id = overlay_editor(&mut world, "/c", 2, items);
    nana_ui_runtime::__framework::test_state::set_document_viewport(
        &mut world,
        document(1),
        nana_ui_runtime::LayoutViewport::new(400.0, 400.0),
    );
    let mut layout = MutationQueue::new();
    let editor_box = box_at(16.0, 340.0, 368.0, 48.0);
    layout.write_layout(id, editor_box);
    world.commit(layout).unwrap();
    world.take_system_work();
    let mut shaper = FunctionalShaper::default();
    world.shape_text(&[id], &mut shaper).unwrap();

    let popup = nana_ui_runtime::__framework::world_text_input_geometry(&world, id)
        .and_then(|geometry| geometry.completion_popup)
        .expect("completion popup should flip above bottom-docked editor");
    assert!(
        popup.panel.y >= 2.0 && popup.panel.y < editor_box.y,
        "expected completion popup above bottom-docked editor (y={}), got panel={:?}",
        editor_box.y,
        popup.panel
    );
    assert!(
        popup.panel.y + popup.panel.height <= editor_box.y,
        "flipped popup bottom ({}) should stay above caret line at editor y={}",
        popup.panel.y + popup.panel.height,
        editor_box.y
    );

    let extracted = world.extract_nodes(&[id]);
    let paint = extracted[0].widget_paint.as_deref().expect("widget paint");
    let overlay = paint.floating_overlay.expect("editor floating overlay");
    assert_eq!(
        overlay.kind,
        nana_ui_runtime::scene_contract::WidgetFloatingOverlayKind::EditorPopup
    );
    let local_panel = paint
        .ops
        .iter()
        .find_map(|tagged| match (tagged.slot, &tagged.op) {
            (
                nana_ui_runtime::scene_contract::EDITOR_COMPLETION_PANEL_SLOT,
                nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(quad),
            ) => {
                assert!(tagged.in_floating_overlay);
                Some(quad.rect)
            }
            _ => None,
        })
        .expect("completion panel op");
    assert!(
        (local_panel.y - (popup.panel.y - editor_box.y)).abs() < 1e-3,
        "local panel y ({}) should match page panel y ({}) minus editor y ({})",
        local_panel.y,
        popup.panel.y,
        editor_box.y
    );
}

#[test]
fn completion_feed_marks_render_once_and_same_list_is_a_short_circuit() {
    let mut world = UiWorld::default();
    let items: Arc<[nana_ui_runtime::TextCompletion]> =
        vec![nana_ui_runtime::TextCompletion::new("fn", "")].into();
    let _id = overlay_editor(&mut world, "fn", 2, items.clone());

    // 首次 shape 的失效先排干，只观察重喂本身的标记。
    world.take_system_work();

    // 重喂相同列表（组件重投影的常态）：无渲染失效（每帧短路）。
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_completions(&mut queue, node(1), items.clone());
    world.commit(queue).unwrap();
    let work = world.take_system_work();
    assert_eq!(work.render_extraction, Vec::<StableNodeId>::new());

    // 新列表：标记渲染。
    let next: Arc<[nana_ui_runtime::TextCompletion]> =
        vec![nana_ui_runtime::TextCompletion::new("fnx", "")].into();
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_completions(&mut queue, node(1), next);
    world.commit(queue).unwrap();
    let work = world.take_system_work();
    assert_eq!(work.render_extraction, vec![node(1)]);
}

/// An editor that only moved keeps the record a renderer holds of it while
/// each popup it has open lands where that record paints it, in the editor's
/// own coordinates, and is extracted again once one lands elsewhere: moved
/// to the foot of the viewport, a popup that opened below its line flips
/// above it. Each of the three popups alone, then all three.
#[test]
fn an_editor_moved_keeps_its_record_until_a_popup_lands_elsewhere() {
    for open in [
        [true, false, false],
        [false, true, false],
        [false, false, true],
        [true; 3],
    ] {
        let mut world = UiWorld::default();
        let items: Arc<[nana_ui_runtime::TextCompletion]> = if open[0] {
            (0..6)
                .map(|index| nana_ui_runtime::TextCompletion::new(format!("/cmd{index}"), "cmd"))
                .collect::<Vec<_>>()
                .into()
        } else {
            Arc::from([])
        };
        let id = overlay_editor(&mut world, "/c", 2, items);
        nana_ui_runtime::__framework::test_state::set_document_viewport(
            &mut world,
            document(1),
            nana_ui_runtime::LayoutViewport::new(400.0, 400.0),
        );
        let mut queue = MutationQueue::new();
        if open[1] {
            CodeEditor::set_text_input_hover(
                &mut queue,
                id,
                Some(nana_ui_runtime::TextHover::new(0, "cmd", "a command")),
            );
        }
        if open[2] {
            CodeEditor::set_text_input_signature(
                &mut queue,
                id,
                Some(nana_ui_runtime::TextSignatureHelp::new(
                    "cmd",
                    "runs it",
                    vec![("a".into(), "what".into())],
                    0,
                )),
            );
        }
        queue.write_layout(id, box_at(16.0, 20.0, 368.0, 48.0));
        world.commit(queue).unwrap();
        world.take_system_work();
        let mut shaper = FunctionalShaper::default();
        world.shape_text(&[id], &mut shaper).unwrap();
        world.take_system_work();

        let panels = |record: &nana_ui_runtime::scene_contract::ExtractedNode| {
            record
                .widget_paint
                .as_deref()
                .and_then(nana_ui_runtime::scene_contract::WidgetPaintOutput::editor_popup_panels)
                .expect("an editor with a popup open")
        };
        // Taken the way a renderer that keeps its records takes them: the
        // marks after this say why the next frame's nodes are dirty.
        let mut held = world.extract_nodes_reusing(&[id], |_| None).0.remove(0);
        assert_eq!(
            panels(&held).map(|panel| panel.is_some()),
            open,
            "{open:?}: the popups open"
        );
        // What the frame after a move gives a renderer holding `held`.
        let moved_to = |world: &mut UiWorld,
                        held: &nana_ui_runtime::scene_contract::ExtractedNode,
                        y: f32| {
            let mut queue = MutationQueue::new();
            queue.write_layout(id, box_at(16.0, y, 368.0, 48.0));
            world.commit(queue).unwrap();
            let work = world.take_system_work();
            let (extracted, moved) = world.extract_nodes_reusing(&work.render_extraction, |node| {
                (node == id).then(|| nana_ui_runtime::SceneReuseInfo::from_extracted(held))
            });
            (
                extracted.into_iter().find(|record| record.id == id),
                moved.iter().any(|moved| moved.id == id),
            )
        };

        // Further down, with room below still: every popup stands where it
        // stood in the editor's coordinates.
        let (extracted, moved) = moved_to(&mut world, &held, 31.5);
        assert!(
            extracted.is_none() && moved,
            "{open:?}: a move that leaves the popups where they were keeps the record"
        );
        let cold = world.extract_nodes(&[id]).remove(0);
        assert_eq!(
            panels(&held),
            panels(&cold),
            "{open:?}: and it is the cold one's"
        );

        // At the foot of the viewport nothing fits below.
        let (extracted, moved) = moved_to(&mut world, &held, 340.0);
        let extracted = extracted.unwrap_or_else(|| {
            panic!("{open:?}: a popup landed elsewhere and the record was kept (moved: {moved})")
        });
        let cold = world.extract_nodes(&[id]).remove(0);
        assert_eq!(panels(&extracted), panels(&cold));
        for (index, (was, now)) in panels(&held).into_iter().zip(panels(&cold)).enumerate() {
            if open[index] {
                assert_ne!(was, now, "{open:?}: popup {index} is painted where it was");
            }
        }
        held = extracted;

        // And back up: each flips below again.
        let (extracted, _) = moved_to(&mut world, &held, 31.5);
        assert!(
            extracted.is_some(),
            "{open:?}: the popups went back below and the record was kept"
        );
    }
}

/// What a kept output says of where its floating surfaces are painted is
/// read by the kind of overlay it has, and is the rectangle of the quad the
/// component painted there.
#[test]
fn a_paint_output_says_where_its_floating_surfaces_are_painted() {
    let quad = |slot: u64, x: f32| {
        WidgetTaggedOp::new(
            slot,
            WidgetPaintOp::Quad(WidgetQuad {
                rect: box_at(x, 2.0, 30.0, 40.0),
                ..WidgetQuad::default()
            }),
        )
    };
    let output = |kind: Option<Kind>, ops: Vec<WidgetTaggedOp>| WidgetPaintOutput {
        ops,
        floating_overlay: kind.map(|kind| WidgetFloatingOverlay {
            kind,
            overlay_mount: Default::default(),
            trigger_content: None,
        }),
        ..WidgetPaintOutput::default()
    };
    let every = || {
        vec![
            quad(
                nana_ui_runtime::scene_contract::SELECT_MENU_SURFACE_SLOT,
                8.0,
            ),
            quad(
                nana_ui_runtime::scene_contract::SELECT_MENU_SURFACE_SLOT + 1,
                9.0,
            ),
            quad(
                nana_ui_runtime::scene_contract::EDITOR_COMPLETION_PANEL_SLOT,
                90.0,
            ),
            quad(
                nana_ui_runtime::scene_contract::EDITOR_COMPLETION_PANEL_SLOT + 1,
                91.0,
            ),
            quad(
                nana_ui_runtime::scene_contract::EDITOR_HOVER_PANEL_SLOT,
                120.0,
            ),
            quad(
                nana_ui_runtime::scene_contract::EDITOR_SIGNATURE_PANEL_SLOT,
                140.0,
            ),
        ]
    };
    let at = |x: f32| Some(box_at(x, 2.0, 30.0, 40.0));

    let menu = output(Some(Kind::AttachedPopup), every());
    assert_eq!(menu.attached_popup_surface(), at(8.0));
    assert_eq!(menu.editor_popup_panels(), None);

    let editor = output(Some(Kind::EditorPopup), every());
    assert_eq!(editor.attached_popup_surface(), None);
    assert_eq!(
        editor.editor_popup_panels(),
        Some([at(90.0), at(120.0), at(140.0)])
    );
    // Each panel is its own: one closed leaves the other two.
    for closed in 0..3 {
        let slots = [
            nana_ui_runtime::scene_contract::EDITOR_COMPLETION_PANEL_SLOT,
            nana_ui_runtime::scene_contract::EDITOR_HOVER_PANEL_SLOT,
            nana_ui_runtime::scene_contract::EDITOR_SIGNATURE_PANEL_SLOT,
        ];
        let mut ops = every();
        ops.retain(|op| op.slot != slots[closed]);
        let mut expected = [at(90.0), at(120.0), at(140.0)];
        expected[closed] = None;
        assert_eq!(
            output(Some(Kind::EditorPopup), ops).editor_popup_panels(),
            Some(expected)
        );
    }

    for kind in [None, Some(Kind::TriggeredSurface)] {
        let other = output(kind, every());
        assert_eq!(other.attached_popup_surface(), None);
        assert_eq!(other.editor_popup_panels(), None);
    }
    // A menu that paints no surface has none.
    assert_eq!(
        output(Some(Kind::AttachedPopup), Vec::new()).attached_popup_surface(),
        None
    );
}

#[test]
fn hover_popup_anchors_scrolls_and_hit_tests_panel() {
    let mut world = UiWorld::default();
    // 锚点偏移定位到第二行 "let x"（y=14）：浮窗在该行下方。
    let mut queue = MutationQueue::new();
    let items: Arc<[nana_ui_runtime::TextCompletion]> = Arc::from([]);
    let id = overlay_editor(&mut world, "fn main() {}\nlet x", 0, items);
    CodeEditor::set_text_input_hover(
        &mut queue,
        id,
        Some(nana_ui_runtime::TextHover::new(
            "fn main() {}\n".len(),
            "let",
            "declare a binding\nline two",
        )),
    );
    world.commit(queue).unwrap();
    world.take_system_work();
    let mut shaper = FunctionalShaper::default();
    world.shape_text(&[id], &mut shaper).unwrap();

    let nana_ui_runtime::TextInputGeometry { hover_popup, .. } =
        nana_ui_runtime::__framework::world_text_input_geometry(&world, id).unwrap();
    let popup = hover_popup.expect("hover popup");
    // 锚点行底 28 + 间隙 4；标题 + 两行正文 + 上下内边距 12。
    assert_eq!(popup.panel.y, 32.0);
    assert_eq!(popup.panel.width, 200.0);
    assert_eq!(popup.title.content.as_ref(), "let");
    assert_eq!(popup.body_rows.len(), 2);
    assert_eq!(popup.body_rows[0].content.as_ref(), "declare a binding");
    // 面板命中：滚轮路由的判定输入。
    assert!(world.text_hover_panel_hit(id, popup.panel.x + 2.0, popup.panel.y + 2.0));
    assert!(!world.text_hover_panel_hit(id, -1.0, -1.0));

    // 滚动一行：正文切片跳过第一行。
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_hover_scroll(&mut queue, id, 1);
    world.commit(queue).unwrap();
    world.take_system_work();
    let mut shaper = FunctionalShaper::default();
    world.shape_text(&[id], &mut shaper).unwrap();
    let nana_ui_runtime::TextInputGeometry { hover_popup, .. } =
        nana_ui_runtime::__framework::world_text_input_geometry(&world, id).unwrap();
    let popup = hover_popup.expect("hover popup");
    assert_eq!(popup.body_rows.len(), 1);
    assert_eq!(popup.body_rows[0].content.as_ref(), "line two");

    // 宿主撤掉 hover（None）：浮窗几何消失，滚动状态一并清除。
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_hover(&mut queue, id, None);
    world.commit(queue).unwrap();
    world.take_system_work();
    let nana_ui_runtime::TextInputGeometry { hover_popup, .. } =
        nana_ui_runtime::__framework::world_text_input_geometry(&world, id).unwrap();
    assert!(hover_popup.is_none());
    assert_eq!(world.text_hover_scroll(id), 0);
}

#[test]
fn signature_popup_highlights_active_parameter_and_revokes() {
    let mut world = UiWorld::default();
    let mut queue = MutationQueue::new();
    let id = overlay_editor(&mut world, "mix(1.0, 2.0, 0.5)", 4, Arc::from([]));
    CodeEditor::set_text_input_signature(
        &mut queue,
        id,
        Some(nana_ui_runtime::TextSignatureHelp::new(
            "mix",
            "linear blend",
            vec![
                ("a".into(), "start".into()),
                ("b".into(), "end".into()),
                ("t".into(), String::new()),
            ],
            0,
        )),
    );
    world.commit(queue).unwrap();
    world.take_system_work();
    let mut shaper = FunctionalShaper::default();
    world.shape_text(&[id], &mut shaper).unwrap();
    let nana_ui_runtime::TextInputGeometry {
        signature_popup, ..
    } = nana_ui_runtime::__framework::world_text_input_geometry(&world, id).unwrap();
    let popup = signature_popup.expect("signature popup");
    assert_eq!(popup.prefix.content.as_ref(), "mix(");
    assert_eq!(
        popup.active.as_ref().map(|region| region.content.as_ref()),
        Some("a")
    );
    assert_eq!(popup.suffix.content.as_ref(), ", b, t)");
    assert_eq!(
        popup.doc.as_ref().map(|region| region.content.as_ref()),
        Some("start")
    );
    assert!(popup.active.is_some());

    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_signature(&mut queue, id, None);
    world.commit(queue).unwrap();
    world.take_system_work();
    let nana_ui_runtime::TextInputGeometry {
        signature_popup, ..
    } = nana_ui_runtime::__framework::world_text_input_geometry(&world, id).unwrap();
    assert!(signature_popup.is_none());
}

/// 补全弹层文档行：带 `doc` 的候选整行占两行高，文档行呈现为 label 行
/// 下方的次要色单行；无 doc 的候选保持单行高。
#[test]
fn completion_popup_doc_row_doubles_row_height_and_presents_doc_line() {
    let mut world = UiWorld::default();
    let items: Arc<[nana_ui_runtime::TextCompletion]> = vec![
        nana_ui_runtime::TextCompletion::new("normalize", "fn")
            .detail("fn normalize(e: vec2f) -> vec2f"),
        nana_ui_runtime::TextCompletion::new("normalize", "fn")
            .detail("fn normalize(e: vec2f) -> vec2f")
            .doc("返回与输入同方向的单位向量。"),
        nana_ui_runtime::TextCompletion::new("max", "fn"),
    ]
    .into();
    let id = overlay_editor(&mut world, "nor", 3, items);
    let nana_ui_runtime::TextInputGeometry {
        completion_popup, ..
    } = nana_ui_runtime::__framework::world_text_input_geometry(&world, id).unwrap();
    let popup = completion_popup.expect("completion popup");
    assert_eq!(popup.rows.len(), 3);
    // 无 doc 的行单行高（14），带 doc 的行两行高（28）。
    assert_eq!(popup.rows[0].bounds.height, 14.0);
    assert_eq!(popup.rows[2].bounds.height, 14.0);
    let documented = &popup.rows[1];
    assert_eq!(documented.bounds.height, 28.0);
    let doc = documented.doc.as_ref().expect("doc row");
    assert_eq!(doc.content.as_ref(), "返回与输入同方向的单位向量。");
    // 文档行在 label 行下方，占满内容宽。
    assert_eq!(doc.bounds.y, documented.label.bounds.y + 14.0);
    assert_eq!(doc.bounds.height, 14.0);
    assert!(doc.bounds.width + 0.5 >= documented.label.bounds.width);
    // 无 doc 的候选没有文档行区域。
    assert!(popup.rows[0].doc.is_none());
    assert!(popup.rows[2].doc.is_none());
    // 面板高度 = 4 行内容（3 候选 + 1 文档行）+ 上下内边距。
    assert_eq!(popup.panel.height, 4.0 * 14.0 + 8.0);
    // 行命中仍按整行（含文档行）返回绝对下标。
    assert_eq!(
        world.text_completion_hit(
            id,
            documented.bounds.x + 1.0,
            documented.bounds.y + documented.bounds.height - 1.0
        ),
        Some(1)
    );
}
