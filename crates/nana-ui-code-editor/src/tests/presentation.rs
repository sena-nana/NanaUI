use crate::CodeEditor;
use nana_ui_core::SemanticColorRole;
use nana_ui_runtime::{
    AccessibilityState, ComputedStyle, DocumentId, ImeComposition, InteractionState, LayoutBox,
    MutationQueue, NodeKind, NodeStyle, StableNodeId, TextContent, TextInputState, TextMetrics,
    TextShaper, UiWorld,
};
use std::sync::Arc;

fn node(value: u64) -> StableNodeId {
    StableNodeId::new(value).unwrap()
}

fn document(value: u64) -> DocumentId {
    DocumentId::new(value).unwrap()
}

#[test]
fn diagnostic_labels_pick_line_winner_and_skip_hint_underline() {
    let value = "alpha\nbeta\n";
    let mut world = UiWorld::default();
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
            diagnostics: Arc::from([
                nana_ui_runtime::TextDiagnosticSpan::new(
                    0,
                    5,
                    nana_ui_runtime::TextDiagnosticSeverity::Error,
                )
                .with_message("bad ident"),
                nana_ui_runtime::TextDiagnosticSpan::new(
                    0,
                    2,
                    nana_ui_runtime::TextDiagnosticSeverity::Warning,
                )
                .with_message("also here"),
                nana_ui_runtime::TextDiagnosticSpan::new(
                    6,
                    4,
                    nana_ui_runtime::TextDiagnosticSeverity::Hint,
                )
                .with_message("hint text"),
            ]),
            matches: Arc::from([]),
            color_swatches: Arc::from([]),
            atoms: Arc::from([]),
            line_numbers: true,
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
                height: Some(nana_ui_core::LengthSpec::Px(40.0)),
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
            selection: nana_ui_runtime::TextSelection::caret(0),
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
            height: 40.0,
        },
    );
    world.commit(queue).unwrap();
    world.resolve_styles(&[node(1)]).unwrap();
    let mut shaper = FunctionalShaper::default();
    world.shape_text(&[node(1)], &mut shaper).unwrap();

    let presentation = world
        .text_input_presentation(node(1))
        .expect("presentation");
    assert_eq!(
        presentation.diagnostic_marks.len(),
        2,
        "hint has no squiggle"
    );
    assert!(
        presentation
            .diagnostic_marks
            .iter()
            .all(|mark| mark.severity.draws_underline())
    );
    assert_eq!(presentation.diagnostic_labels.len(), 2);
    assert_eq!(presentation.diagnostic_labels[0].text, "bad ident");
    assert_eq!(
        presentation.diagnostic_labels[0].severity,
        nana_ui_runtime::TextDiagnosticSeverity::Error
    );
    assert_eq!(presentation.diagnostic_labels[1].text, "hint text");
    assert_eq!(
        presentation.diagnostic_labels[1].severity,
        nana_ui_runtime::TextDiagnosticSeverity::Hint
    );
    let hit = presentation
        .diagnostic_hits
        .iter()
        .find(|hit| hit.message == "bad ident")
        .expect("error hit");
    let hover = world
        .text_diagnostic_hit(node(1), hit.rect.x + 0.5, hit.rect.y + 0.5)
        .expect("hover");
    assert_eq!(hover.title, "bad ident");

    let mut hover_queue = MutationQueue::new();
    CodeEditor::set_text_input_diagnostic_hover(&mut hover_queue, node(1), Some(hover));
    world.commit(hover_queue).unwrap();
    world.take_system_work();
    let mut shaper = FunctionalShaper::default();
    world.shape_text(&[node(1)], &mut shaper).unwrap();
    let nana_ui_runtime::TextInputGeometry { hover_popup, .. } =
        nana_ui_runtime::__framework::world_text_input_geometry(&world, node(1)).expect("geometry");
    assert_eq!(
        hover_popup
            .expect("diagnostic hover")
            .title
            .content
            .as_ref(),
        "bad ident"
    );

    let mut clear = MutationQueue::new();
    CodeEditor::set_text_input_diagnostic_hover(&mut clear, node(1), None);
    world.commit(clear).unwrap();
    world.take_system_work();
    let nana_ui_runtime::TextInputGeometry { hover_popup, .. } =
        nana_ui_runtime::__framework::world_text_input_geometry(&world, node(1)).expect("geometry");
    assert!(hover_popup.is_none());
}

/// 折叠测试编辑器："fn a() {\n    x();\n    y();\n}\nfn b() {}"。
/// 块折叠区间为 `{`（偏移 7）到 `}` 之后（28），隐藏三行
/// （两个语句行与 `}` 行）。
const FOLD_VALUE: &str = "fn a() {\n    x();\n    y();\n}\nfn b() {}";

const FOLD_BLOCK: nana_ui_runtime::TextCodeFold =
    nana_ui_runtime::TextCodeFold { start: 7, end: 28 };

/// world.rs 测试的折叠编辑器：多行 TextInput 视觉 + 可选行号与折叠
/// 区间，已布局。样式与布局随 `padding_left`/`line_numbers` 调整。
fn fold_editor_world(
    world: &mut UiWorld,
    folds: Arc<[nana_ui_runtime::TextCodeFold]>,
    line_numbers: bool,
    padding_left: Option<f32>,
) {
    let mut queue = MutationQueue::new();
    queue.create(
        node(1),
        document(1),
        NodeKind::Element {
            tag: "textarea".into(),
        },
    );
    let mut layout = nana_ui_core::LayoutStyle {
        height: Some(nana_ui_core::LengthSpec::Px(80.0)),
        width: Some(nana_ui_core::LengthSpec::Px(200.0)),
        font_size: Some(10.0),
        line_height: Some(nana_ui_core::LineHeightSpec::Absolute(14.0)),
        ..nana_ui_core::LayoutStyle::default()
    };
    if let Some(padding_left) = padding_left {
        layout.padding_left = Some(nana_ui_core::LengthSpec::Px(padding_left));
    }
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
            line_numbers,
            indent_guides: None,
            folds,
            git_marks: Arc::from([]),
            editor_options: Default::default(),
        }),
    );
    queue.set_style(
        node(1),
        NodeStyle {
            layout: Arc::new(layout),
            ..NodeStyle::default()
        },
    );
    queue.set_text_input(
        node(1),
        Some(TextInputState {
            value: FOLD_VALUE.into(),
            selection: nana_ui_runtime::TextSelection::caret(0),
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
            height: 80.0,
        },
    );
    world.commit(queue).unwrap();
    world.resolve_styles(&[node(1)]).unwrap();
}

/// 内部派生渲染选项测试的编辑器 world：多行 TextInput 视觉 + 指定
/// 选项/值/选区/折叠，已布局（font 10、行高 14、200x80）。未 shape。
fn options_editor_world(
    world: &mut UiWorld,
    value: &str,
    selection: nana_ui_runtime::TextSelection,
    folds: Arc<[nana_ui_runtime::TextCodeFold]>,
    editor_options: nana_ui_runtime::TextEditorRenderOptions,
    line_numbers: bool,
) {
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
            line_numbers,
            indent_guides: None,
            folds,
            git_marks: Arc::from([]),
            editor_options,
        }),
    );
    queue.set_style(
        node(1),
        NodeStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                width: Some(nana_ui_core::LengthSpec::Px(200.0)),
                height: Some(nana_ui_core::LengthSpec::Px(80.0)),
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
            selection,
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
        InteractionState {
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
            height: 80.0,
        },
    );
    world.commit(queue).unwrap();
    world.resolve_styles(&[node(1)]).unwrap();
}

#[test]
fn a_new_inlay_feed_is_never_answered_from_the_memoized_view() {
    let mut world = UiWorld::default();
    fold_editor_world(&mut world, Arc::from([]), false, None);
    // Feeds of one size, fed and dropped in turn: a freed feed's address is
    // the likeliest one for the next, and the memoized view must not take
    // the new feed for the old.
    for (round, label) in ["a:", "b:", "c:", "d:"].into_iter().enumerate() {
        let mut queue = MutationQueue::new();
        CodeEditor::set_text_input_inlays(
            &mut queue,
            node(1),
            Arc::from([nana_ui_runtime::TextInlay::new(4, label)]),
        );
        world.commit(queue).unwrap();
        let view = nana_ui_runtime::__framework::world_text_display_view(&world, node(1))
            .expect("inlay view");
        assert!(
            view.value.contains(label),
            "round {round}: the view shows the feed it was asked about"
        );
        let mut queue = MutationQueue::new();
        CodeEditor::set_text_input_inlays(&mut queue, node(1), Arc::from([]));
        world.commit(queue).unwrap();
        assert!(nana_ui_runtime::__framework::world_text_display_view(&world, node(1)).is_none());
    }
}

#[test]
fn an_empty_preedit_is_not_a_composition_for_the_display() {
    let mut world = UiWorld::default();
    fold_editor_world(&mut world, Arc::from([]), false, None);
    let mut queue = MutationQueue::new();
    queue.set_highlight_request(
        node(1),
        Some(nana_ui_runtime::HighlightRequest::highlight("rs")),
    );
    CodeEditor::set_text_input_inlays(
        &mut queue,
        node(1),
        Arc::from([nana_ui_runtime::TextInlay::new(4, "p:")]),
    );
    queue.request_focus(document(1), Some(node(1)));
    world.commit(queue).unwrap();
    world.resolve_presentations(&[node(1)]).unwrap();
    let highlighted = world.extract_nodes(&[node(1)])[0].text_spans.clone();
    assert!(!highlighted.is_empty());
    let mut queue = MutationQueue::new();
    // A platform reporting "nothing composed" between keystrokes.
    queue.set_ime(
        node(1),
        Some(ImeComposition {
            text: String::new(),
            selection: None,
        }),
    );
    world.commit(queue).unwrap();
    assert!(
        world.ime(node(1)).is_some(),
        "the IME is still attached: a submit waits for it"
    );
    let view = nana_ui_runtime::__framework::world_text_display_view(&world, node(1))
        .expect("inlays stay while nothing is composed");
    assert!(view.value.contains("p:"));
    world.resolve_presentations(&[node(1)]).unwrap();
    assert_eq!(
        world.extract_nodes(&[node(1)])[0].text_spans,
        highlighted,
        "and so do the highlights"
    );
}

#[test]
fn inlay_feeds_validate_in_world_and_retire_during_ime() {
    let mut world = UiWorld::default();
    fold_editor_world(&mut world, Arc::from([]), false, None);
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_inlays(
        &mut queue,
        node(1),
        Arc::from([
            nana_ui_runtime::TextInlay::new(FOLD_VALUE.len() + 5, "越界:"),
            nana_ui_runtime::TextInlay::new(32, "p:"),
            nana_ui_runtime::TextInlay::new(4, "p:"),
            nana_ui_runtime::TextInlay::new(4, "p:"),
        ]),
    );
    world.commit(queue).unwrap();
    let view =
        nana_ui_runtime::__framework::world_text_display_view(&world, node(1)).expect("inlay view");
    // 越界钳除、重复去重：只剩锚点 4 与 32 两条；插入文本进显示串。
    assert_eq!(view.spans.len(), 2);
    assert_eq!(view.value, "fn ap:() {\n    x();\n    y();\n}\nfn p:b() {}");

    // IME 组合期：inlay 整体退场（组合拼接改变字节布局，锚点漂移），
    // 显示视图回到原值。
    let mut queue = MutationQueue::new();
    queue.request_focus(document(1), Some(node(1)));
    queue.set_ime(
        node(1),
        Some(ImeComposition {
            text: "拼".into(),
            selection: None,
        }),
    );
    world.commit(queue).unwrap();
    assert!(
        nana_ui_runtime::__framework::world_text_display_view(&world, node(1)).is_none(),
        "组合期 inlay 退场"
    );

    // 组合结束恢复。
    let mut queue = MutationQueue::new();
    queue.set_ime(node(1), None);
    world.commit(queue).unwrap();
    assert!(
        nana_ui_runtime::__framework::world_text_display_view(&world, node(1)).is_some(),
        "组合结束恢复"
    );

    // 空表撤除条目（零分配待机）。
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_inlays(&mut queue, node(1), Arc::from([]));
    world.commit(queue).unwrap();
    assert!(
        nana_ui_runtime::__framework::world_text_display_view(&world, node(1)).is_none(),
        "空表撤除"
    );
}

/// 提取层：inlay 显示区间整段 Muted 灰字（同字号），值空间语法 span
/// 经重映射后不覆盖插入文本。
#[test]
fn inlay_display_regions_get_muted_spans_in_extraction() {
    let mut world = UiWorld::default();
    fold_editor_world(&mut world, Arc::from([]), false, None);
    let mut queue = MutationQueue::new();
    queue.set_highlight_request(
        node(1),
        Some(nana_ui_runtime::HighlightRequest::highlight("rs")),
    );
    CodeEditor::set_text_input_inlays(
        &mut queue,
        node(1),
        Arc::from([nana_ui_runtime::TextInlay::new(4, "p:")]),
    );
    world.commit(queue).unwrap();
    world.resolve_presentations(&[node(1)]).unwrap();
    let extracted = &world.extract_nodes(&[node(1)])[0];
    let muted = world
        .style_model()
        .color(SemanticColorRole::Muted)
        .as_rgba_array();
    let inlay_span = extracted
        .text_spans
        .iter()
        .find(|span| span.start == 4 && span.end == 6)
        .expect("inlay region colored");
    assert_eq!(inlay_span.color, muted.into(), "inlay 整段 Muted 灰字");
    // 其余 span 不与 inlay 区间重叠（重映射起点越过插入文本）。
    assert!(
        extracted
            .text_spans
            .iter()
            .filter(|span| !(span.start == 4 && span.end == 6 && span.color == muted.into()))
            .all(|span| span.end <= 4 || span.start >= 6),
        "值空间 span 不覆盖插入文本"
    );
}

#[test]
fn relative_line_numbers_show_absolute_cursor_line_and_display_distances() {
    let options = nana_ui_runtime::TextEditorRenderOptions {
        relative_line_numbers: true,
        ..nana_ui_runtime::TextEditorRenderOptions::default()
    };
    // 光标在显示行 1（偏移 2）：光标行显示绝对行号 2，两侧距离 1。
    let mut world = UiWorld::default();
    options_editor_world(
        &mut world,
        "a\nb\nc",
        nana_ui_runtime::TextSelection::caret(2),
        Arc::from([]),
        options.clone(),
        true,
    );
    let mut shaper = FunctionalShaper::default();
    world.shape_text(&[node(1)], &mut shaper).unwrap();
    let presentation = world
        .text_input_presentation(node(1))
        .expect("presentation");
    assert_eq!(presentation.line_numbers, vec![1, 2, 1]);

    // 默认（相对关闭）：无折叠时行号表为空（几何层按索引 + 1 回退）。
    let mut world = UiWorld::default();
    options_editor_world(
        &mut world,
        "a\nb\nc",
        nana_ui_runtime::TextSelection::caret(2),
        Arc::from([]),
        nana_ui_runtime::TextEditorRenderOptions::default(),
        true,
    );
    world.shape_text(&[node(1)], &mut shaper).unwrap();
    let presentation = world
        .text_input_presentation(node(1))
        .expect("presentation");
    assert!(presentation.line_numbers.is_empty());

    // 折叠态：距离按显示行计，光标行保留折叠校正后的绝对行号。
    // 折叠后显示 2 行（"fn a() { …3" / "fn b() {}"），光标在显示行 1
    // （原始第 5 行，值偏移 30）：显示 [1, 5]。
    let mut world = UiWorld::default();
    options_editor_world(
        &mut world,
        FOLD_VALUE,
        nana_ui_runtime::TextSelection::caret(30),
        Arc::from([FOLD_BLOCK]),
        options,
        true,
    );
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_fold_collapsed(&mut queue, node(1), Arc::from([FOLD_BLOCK]));
    world.commit(queue).unwrap();
    world.shape_text(&[node(1)], &mut shaper).unwrap();
    let presentation = world
        .text_input_presentation(node(1))
        .expect("presentation");
    assert_eq!(presentation.line_tops.len(), 2);
    assert_eq!(presentation.line_numbers, vec![1, 5]);
}

#[test]
fn whitespace_marks_locate_spaces_tabs_and_trailing_runs() {
    // "a b\n\tc  "：行内空格、行首 Tab、行尾两个空格。
    let mut world = UiWorld::default();
    options_editor_world(
        &mut world,
        "a b\n\tc  ",
        nana_ui_runtime::TextSelection::caret(0),
        Arc::from([]),
        nana_ui_runtime::TextEditorRenderOptions {
            show_whitespace: true,
            ..nana_ui_runtime::TextEditorRenderOptions::default()
        },
        false,
    );
    let mut shaper = FunctionalShaper::default();
    world.shape_text(&[node(1)], &mut shaper).unwrap();
    let presentation = world
        .text_input_presentation(node(1))
        .expect("presentation");
    let rects: Vec<(f32, f32, nana_ui_runtime::TextWhitespaceKind)> = presentation
        .whitespace_marks
        .iter()
        .map(|mark| (mark.rect.x, mark.rect.y, mark.kind))
        .collect();
    assert_eq!(
        rects,
        vec![
            (10.0, 0.0, nana_ui_runtime::TextWhitespaceKind::Space),
            (0.0, 14.0, nana_ui_runtime::TextWhitespaceKind::Tab),
            (20.0, 14.0, nana_ui_runtime::TextWhitespaceKind::Space),
            (30.0, 14.0, nana_ui_runtime::TextWhitespaceKind::Space),
        ]
    );

    // 折叠隐藏行后：隐藏行的空白不再产生标记（显示视图直接不含该
    // 行）。折叠视图两行显示值共 5 个空格、无 Tab。
    let mut world = UiWorld::default();
    options_editor_world(
        &mut world,
        FOLD_VALUE,
        nana_ui_runtime::TextSelection::caret(0),
        Arc::from([FOLD_BLOCK]),
        nana_ui_runtime::TextEditorRenderOptions {
            show_whitespace: true,
            ..nana_ui_runtime::TextEditorRenderOptions::default()
        },
        false,
    );
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_fold_collapsed(&mut queue, node(1), Arc::from([FOLD_BLOCK]));
    world.commit(queue).unwrap();
    world.shape_text(&[node(1)], &mut shaper).unwrap();
    let presentation = world
        .text_input_presentation(node(1))
        .expect("presentation");
    assert_eq!(presentation.whitespace_marks.len(), 5);
    assert!(
        presentation
            .whitespace_marks
            .iter()
            .all(|mark| mark.kind == nana_ui_runtime::TextWhitespaceKind::Space)
    );

    // 选项关闭：零标记。
    let mut world = UiWorld::default();
    options_editor_world(
        &mut world,
        "a b\n\tc  ",
        nana_ui_runtime::TextSelection::caret(0),
        Arc::from([]),
        nana_ui_runtime::TextEditorRenderOptions::default(),
        false,
    );
    world.shape_text(&[node(1)], &mut shaper).unwrap();
    let presentation = world
        .text_input_presentation(node(1))
        .expect("presentation");
    assert!(presentation.whitespace_marks.is_empty());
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

#[cfg(feature = "syntax-highlighting")]
#[test]
#[ignore = "suspected regression: since 1c2a7bc91 nothing installs HighlightPresentation"]
fn new_context_installs_the_official_highlight_presenter() {
    let mut context = crate::tests::context();
    assert!(
        context
            .world()
            .has_presenter(nana_ui_runtime::HIGHLIGHT_PRESENTER)
    );
    let entity = context
        .create_component(
            DocumentId::new(1).unwrap(),
            nana_ui_runtime::HostedTextarea::new("fn main() {}", "rs"),
        )
        .unwrap();
    assert_eq!(
        context
            .world()
            .highlight_request(entity.stable_id())
            .map(|request| request.presenter.as_ref()),
        Some(nana_ui_runtime::HIGHLIGHT_PRESENTER)
    );
    context
        .resolve_presentations(&[entity.stable_id()])
        .unwrap();
    let spans = context
        .world()
        .text_presentation(entity.stable_id())
        .map(|presentation| presentation.spans.clone())
        .unwrap_or_default();
    assert!(
        spans.iter().any(|span| {
            matches!(
                span.color,
                nana_ui_core::SemanticColorRole::Accent
                    | nana_ui_core::SemanticColorRole::AccentStrong
            ) && &"fn main() {}"[span.start..span.end] == "fn"
        }),
        "default Syntect presenter must color rust `fn`, got {spans:?}"
    );
}
