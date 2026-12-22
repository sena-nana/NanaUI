use crate::CodeEditor;
use nana_ui_input::{PointerPhase, PointerType};
use nana_ui_runtime::__framework::test_input::{Gesture, PointerFixture, TestInput};
use nana_ui_runtime::{
    AppContext, DocumentId, Entity, InputModifiers, LayoutBox, MeasureTextShaper, MutationQueue,
    StableNodeId, TextArea, TextCaretIntent, TextCodeFold, TextFindScope, TextInlay, TextSelection,
};
use std::sync::Arc;
use std::time::Duration;

/// "fn a() {\n    x();\n    y();\n}\nfn b() {}"，块折叠区间
/// `{`（7）到 `}` 之后（28），隐藏三行。
fn fold_value() -> &'static str {
    "fn a() {\n    x();\n    y();\n}\nfn b() {}"
}

const FOLD_BLOCK: TextCodeFold = TextCodeFold { start: 7, end: 28 };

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
fn toggle_focused_text_fold_switches_and_reports_state() {
    let (mut context, document, _area, node) = offered_editor(fold_value(), &[FOLD_BLOCK]);
    // 光标不在任何折叠上：不消费。
    assert!(!CodeEditor::toggle_fold(&mut context, document, None).unwrap());
    assert!(CodeEditor::collapsed_folds(&context, document).is_empty());

    // 光标移到折叠起始行：toggle 折叠，查询接口回报状态。
    context
        .update_component(_area, |area, _| {
            area.state.selection = TextSelection::caret(3);
        })
        .unwrap();
    assert!(CodeEditor::toggle_fold(&mut context, document, None).unwrap());
    assert_eq!(
        CodeEditor::collapsed_folds(&context, document),
        vec![FOLD_BLOCK]
    );
    assert_eq!(
        context.world().text_input(node).unwrap().value,
        fold_value()
    );
    // 折叠是纯视图：值不变、change 事件零条（由宿主值监听保证）。

    // 再次 toggle 展开；指定偏移与光标等价。
    assert!(CodeEditor::toggle_fold(&mut context, document, None).unwrap());
    assert!(CodeEditor::collapsed_folds(&context, document).is_empty());
    assert!(CodeEditor::toggle_fold(&mut context, document, Some(10)).unwrap());
    assert_eq!(
        CodeEditor::collapsed_folds(&context, document),
        vec![FOLD_BLOCK]
    );

    // 全部展开。
    assert!(CodeEditor::unfold_all_folds(&mut context, document).unwrap());
    assert!(CodeEditor::collapsed_folds(&context, document).is_empty());
    assert!(!CodeEditor::unfold_all_folds(&mut context, document).unwrap());
}

#[test]
fn caret_movement_skips_collapsed_regions() {
    let (mut context, document, _area, node) = offered_editor(fold_value(), &[FOLD_BLOCK]);
    context
        .update_component(_area, |area, _| {
            area.state.selection = TextSelection::caret(0);
        })
        .unwrap();
    assert!(CodeEditor::toggle_fold(&mut context, document, None).unwrap());
    let mut shaper = nana_ui_runtime::MeasureTextShaper;

    // Down：跳过隐藏的三行，落到下一可见行 `fn b()` 行首。
    assert!(
        context
            .move_focused_text_caret(document, TextCaretIntent::Down, false, None)
            .unwrap()
    );
    assert_eq!(selection_of(&context, node), (29, 29));

    // Up：回到文档首行行首（隐藏行的偏移不可达）。
    assert!(
        context
            .move_focused_text_caret(document, TextCaretIntent::Up, false, None)
            .unwrap()
    );
    assert_eq!(selection_of(&context, node), (0, 0));

    // LineEnd 在折叠起始行：落到可见行尾（摘要标记之后），随后
    // LineStart 回到行首。
    context
        .update_component(_area, |area, _| {
            area.state.selection = TextSelection::caret(3);
        })
        .unwrap();
    assert!(
        context
            .move_focused_text_caret(document, TextCaretIntent::LineEnd, false, None)
            .unwrap()
    );
    assert_eq!(selection_of(&context, node), (28, 28));
    assert!(
        context
            .move_focused_text_caret(document, TextCaretIntent::LineStart, false, None)
            .unwrap()
    );
    assert_eq!(selection_of(&context, node), (0, 0));

    // 带几何探针的垂直移动同样按显示视图解析。
    context
        .update_component(_area, |area, _| {
            area.state.selection = TextSelection::caret(0);
        })
        .unwrap();
    assert!(
        context
            .move_focused_text_caret(document, TextCaretIntent::Down, false, Some(&mut shaper))
            .unwrap()
    );
    assert_eq!(selection_of(&context, node), (29, 29));

    // DocEnd / DocStart 始终到达边界。
    assert!(
        context
            .move_focused_text_caret(document, TextCaretIntent::DocEnd, false, None)
            .unwrap()
    );
    assert_eq!(
        selection_of(&context, node),
        (fold_value().len(), fold_value().len())
    );
    assert!(
        context
            .move_focused_text_caret(document, TextCaretIntent::DocStart, false, None)
            .unwrap()
    );
    assert_eq!(selection_of(&context, node), (0, 0));
}

#[test]
fn find_next_match_unfolds_fold_hiding_the_match() {
    let (mut context, document, _area, node) = offered_editor(fold_value(), &[FOLD_BLOCK]);
    assert!(CodeEditor::toggle_fold(&mut context, document, Some(10)).unwrap());
    assert_eq!(
        CodeEditor::collapsed_folds(&context, document),
        vec![FOLD_BLOCK]
    );

    // "x();" 只出现在折叠区间内：导航命中后该折叠自动展开（reveal
    // 语义），选区落在匹配上。
    let found = CodeEditor::find_next(
        &mut context,
        document,
        "x();",
        nana_ui_runtime::TextSearchOptions::default(),
        TextFindScope::Document,
    )
    .unwrap();
    assert!(found);
    assert_eq!(CodeEditor::collapsed_folds(&context, document), vec![]);
    assert_eq!(selection_of(&context, node), (13, 17));
}

#[test]
fn select_all_occurrences_unfolds_fold_containing_new_cursor() {
    let value = "fn a() {\n    x();\n    y();\n}\nlet x();";
    let fold = TextCodeFold { start: 7, end: 28 };
    let (mut context, document, area, node) = offered_editor(value, &[fold]);
    context
        .update_component(area, |area_view, _| {
            area_view.state.selection = TextSelection::new(13, 17);
        })
        .unwrap();
    assert!(CodeEditor::select_all_occurrences(&mut context, document).unwrap());
    // 新光标（第二处出现）落在折叠外，但主光标在折叠隐藏区间内——
    // 该折叠自动展开；两个光标都落在真实出现上。
    assert_eq!(CodeEditor::collapsed_folds(&context, document), vec![]);
    let state = context.world().text_input(node).unwrap();
    assert_eq!(
        state.selections().into_owned(),
        vec![TextSelection::new(13, 17), TextSelection::new(33, 37),]
    );
    assert_eq!(state.value, value);
}

#[test]
fn select_range_unfolds_fold_hiding_endpoint() {
    let (mut context, document, _area, node) = offered_editor(fold_value(), &[FOLD_BLOCK]);
    assert!(CodeEditor::toggle_fold(&mut context, document, Some(3)).unwrap());
    assert_eq!(
        CodeEditor::collapsed_folds(&context, document),
        vec![FOLD_BLOCK]
    );

    // 选区端点落在隐藏区间内部：该折叠自动展开（reveal 语义）。
    assert!(CodeEditor::select_range(&mut context, document, 13, 17).unwrap());
    assert_eq!(CodeEditor::collapsed_folds(&context, document), vec![]);
    assert_eq!(selection_of(&context, node), (13, 17));

    // 起点在折叠外、终点落在隐藏区间内：区间覆盖同样展开。
    assert!(CodeEditor::toggle_fold(&mut context, document, Some(3)).unwrap());
    assert!(CodeEditor::select_range(&mut context, document, 0, 15).unwrap());
    assert_eq!(CodeEditor::collapsed_folds(&context, document), vec![]);
    assert_eq!(selection_of(&context, node), (0, 15));
}

#[test]
fn select_range_into_nested_folds_unfolds_only_covering_parent() {
    let child = TextCodeFold::new(12, 20);
    let (mut context, document, _area, node) = offered_editor(fold_value(), &[FOLD_BLOCK, child]);
    // 先折叠父级，再折叠子级（偏移 15 的最内层折叠）。
    assert!(CodeEditor::toggle_fold(&mut context, document, Some(3)).unwrap());
    assert!(CodeEditor::toggle_fold(&mut context, document, Some(15)).unwrap());
    assert_eq!(
        CodeEditor::collapsed_folds(&context, document),
        vec![FOLD_BLOCK, child]
    );

    // display 语义：被父级覆盖的子折叠不进入显示视图，偏移由父级
    // 遮住——只展开父级，子级保持折叠。
    assert!(CodeEditor::select_range(&mut context, document, 15, 16).unwrap());
    assert_eq!(CodeEditor::collapsed_folds(&context, document), vec![child]);
    assert_eq!(selection_of(&context, node), (15, 16));
}

/// 行内 inlay 下的水平光标移动:插入区间内部没有 caret 边界,Right/
/// WordRight 的显示目标落入区间内部时前进到区间末端重映射——一次按键
/// 跨过整个插入区间,值偏移步进为一;Left/WordLeft 逆向同理不卡死。
/// 断言以裸文本移动 oracle 等值:inlay 呈现不改变值空间移动结果。
fn move_caret_from(
    context: &mut AppContext,
    document: DocumentId,
    node: nana_ui_runtime::StableNodeId,
    focus: usize,
    intent: TextCaretIntent,
) -> usize {
    context
        .update_component(Entity::<TextArea>::from_stable_id(node), |area, _| {
            area.state.selection = TextSelection::caret(focus);
        })
        .unwrap();
    assert!(
        context
            .move_focused_text_caret(document, intent, false, None)
            .unwrap(),
        "水平移动必须是有效移动,不得被插入区间钳成空操作"
    );
    context.world().text_input(node).unwrap().selection.focus
}

/// 折叠摘要上的 Right 同源卡死(既有隐患的回归锚):摘要文本内部没有
/// caret 边界,Right 一次跨过整个摘要落到折叠后首字符,再按继续前进。
#[test]
fn caret_right_steps_across_fold_summaries() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let value = "fn a() {\n    x();\n    y();\n}\nfn b() {}";
    let fold = TextCodeFold::new(7, 28);
    let area = context
        .create_component(document, TextArea::new(value).code_folds(Arc::from([fold])))
        .unwrap();
    let node = area.stable_id();
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_fold_collapsed(&mut queue, node, Arc::from([fold]));
    context.commit_mutations(queue).unwrap();
    assert!(context.focus_node(document, node).unwrap());

    // 折叠起始行行尾(值 8,摘要 ` …3` 占显示 [8,13)):Right 一次跨过
    // 整个摘要,落到折叠后首字符(值 28);再 Right 前进到 `fn b` 的
    // `f`(值 29)。
    let moved = move_caret_from(&mut context, document, node, 8, TextCaretIntent::Right);
    assert_eq!(moved, 28, "Right 一次跨过折叠摘要");
    let moved = move_caret_from(&mut context, document, node, moved, TextCaretIntent::Right);
    assert_eq!(moved, 29, "摘要之后继续逐字符前进");
}

/// WordRight past an inlay before the whitespace that ends a fold's first
/// line: the word after it is hidden, so the caret crosses the fold as
/// stepping onto its summary does, instead of landing in its hidden lines.
#[test]
fn word_right_past_an_inlay_crosses_a_fold_rather_than_entering_it() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let value = "ab \n    xy();\n}\nz";
    let fold = TextCodeFold::new(0, 15);
    let area = context
        .create_component(
            document,
            TextArea::new(value)
                .code_folds(Arc::from([fold]))
                .inlays(Arc::from([TextInlay::new(2, "k ")])),
        )
        .unwrap();
    let node = area.stable_id();
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_fold_collapsed(&mut queue, node, Arc::from([fold]));
    context.commit_mutations(queue).unwrap();
    assert!(context.focus_node(document, node).unwrap());
    let moved = move_caret_from(&mut context, document, node, 2, TextCaretIntent::WordRight);
    assert_eq!(
        moved, 15,
        "to the end of the fold, not into its hidden lines"
    );
}

#[test]
fn pointer_press_on_fold_gutter_toggles_the_fold() {
    let value = "fn a() {\n    x();\n    y();\n}\nfn b() {}";
    let fold = nana_ui_runtime::TextCodeFold::new(7, 28);
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let mut style = nana_ui_runtime::NodeStyle::default();
    std::sync::Arc::make_mut(&mut style.layout).padding_left =
        Some(nana_ui_core::LengthSpec::Px(46.0));
    let area = context
        .create_component(
            document,
            TextArea::new(value)
                .code_editor(true)
                .line_numbers(true)
                .code_folds(std::sync::Arc::from([fold]))
                .style(style),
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
            height: 40.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    let work = context.take_system_work();
    context.resolve_styles(&work.style).unwrap();
    context
        .shape_text(&work.text, &mut MeasureTextShaper)
        .unwrap();
    context.rebuild_hit_test(document);
    let mut shaper = MeasureTextShaper;
    let mut adapter = TestInput::default();

    // 光标移到折叠起始行，避免聚焦滚动把该行推出视口。
    context
        .update_component(area, |area_view, _| {
            area_view.state.selection = nana_ui_runtime::TextSelection::caret(3);
        })
        .unwrap();
    let work = context.take_system_work();
    context.resolve_styles(&work.style).unwrap();
    context
        .shape_text(&work.text, &mut MeasureTextShaper)
        .unwrap();
    context.rebuild_hit_test(document);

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
            buttons: u16::from(phase == PointerPhase::Down || phase == PointerPhase::Move),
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

    // 折叠前：文档末行的 reveal 行距按 5 行计。
    let reveal_before = context
        .world()
        .text_input_reveal_scroll(node, value.len())
        .unwrap();
    let gutter = nana_ui_runtime::__framework::world_text_input_geometry(context.world(), node)
        .and_then(|geometry| geometry.folds.gutters.first().copied())
        .expect("fold gutter geometry");
    let center = (
        gutter.bounds.x + gutter.bounds.width / 2.0,
        gutter.bounds.y + gutter.bounds.height / 2.0,
    );

    // 点击 gutter 箭头：折叠该区间（消费事件、不落光标）。
    assert!(
        context
            .pointer_target(document, center.0, center.1)
            .is_some(),
        "no hit target at {:?}",
        center
    );
    assert!(
        adapter
            .dispatch_with_shaper(
                &mut context,
                document,
                &click(center.0, center.1, PointerPhase::Down),
                Duration::from_millis(1_000),
                Some(&mut shaper),
            )
            .unwrap()
            .prevent_default
    );
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &click(center.0, center.1, PointerPhase::Up),
            Duration::from_millis(1_010),
            Some(&mut shaper),
        )
        .unwrap();
    assert_eq!(context.world().text_fold_collapsed(node), vec![fold]);
    let work = context.take_system_work();
    context.resolve_styles(&work.style).unwrap();
    context
        .shape_text(&work.text, &mut MeasureTextShaper)
        .unwrap();

    // 折叠后渲染行数减少：同一偏移的 reveal 行距按显示视图换算变小。
    let reveal_after = context
        .world()
        .text_input_reveal_scroll(node, value.len())
        .unwrap();
    assert!(reveal_after.y < reveal_before.y);

    // 再次点击箭头：展开。
    let gutter = nana_ui_runtime::__framework::world_text_input_geometry(context.world(), node)
        .and_then(|geometry| geometry.folds.gutters.first().copied())
        .expect("fold gutter geometry");
    let center = (
        gutter.bounds.x + gutter.bounds.width / 2.0,
        gutter.bounds.y + gutter.bounds.height / 2.0,
    );
    assert!(
        adapter
            .dispatch_with_shaper(
                &mut context,
                document,
                &click(center.0, center.1, PointerPhase::Down),
                Duration::from_millis(2_000),
                Some(&mut shaper),
            )
            .unwrap()
            .prevent_default
    );
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &click(center.0, center.1, PointerPhase::Up),
            Duration::from_millis(2_010),
            Some(&mut shaper),
        )
        .unwrap();
    assert!(context.world().text_fold_collapsed(node).is_empty());
}
