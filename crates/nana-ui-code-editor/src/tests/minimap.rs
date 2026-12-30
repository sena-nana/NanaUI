use crate::CodeEditor;
use nana_ui_runtime::{
    AppContext, DocumentId, Entity, LengthSpec, LineHeightSpec, MeasureTextShaper, MutationQueue,
    StableNodeId, TextArea,
};
use std::time::Duration;

/// 30 行 minimap 编辑器：行高 10、布局 200×100，已布局并 shape，
/// 且已聚焦。
fn minimap_editor() -> (AppContext, DocumentId, Entity<TextArea>, StableNodeId) {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let value = (0..30)
        .map(|index| format!("line{index}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut view = TextArea::new(value).minimap(true);
    {
        let layout = std::sync::Arc::make_mut(&mut view.style.layout);
        layout.width = Some(LengthSpec::Px(200.0));
        layout.height = Some(LengthSpec::Px(100.0));
        layout.line_height = Some(LineHeightSpec::Absolute(10.0));
        // Narrow enough glyphs that no line wraps beside the minimap: the
        // editor keeps its 30 line breaks, and 30 lines are 300 px.
        layout.font_size = Some(8.0);
        layout.padding_left = Some(LengthSpec::Px(0.0));
        layout.padding_right = Some(LengthSpec::Px(0.0));
        layout.padding_top = Some(LengthSpec::Px(0.0));
        layout.padding_bottom = Some(LengthSpec::Px(0.0));
    }
    let area = context.create_component(document, view).unwrap();
    let node = area.stable_id();
    let mut mutations = MutationQueue::new();
    mutations.write_layout(
        node,
        nana_ui_runtime::LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        },
    );
    context.commit_mutations(mutations).unwrap();
    context.resolve_styles(&[node]).unwrap();
    context.shape_text(&[node], &mut MeasureTextShaper).unwrap();
    context.focus_node(document, node).unwrap();
    (context, document, area, node)
}

fn minimap_panel(context: &AppContext, node: StableNodeId) -> nana_ui_runtime::LayoutBox {
    match nana_ui_runtime::__framework::world_text_input_geometry(context.world(), node) {
        Some(nana_ui_runtime::TextInputGeometry {
            minimap: Some(minimap),
            ..
        }) => minimap.panel,
        other => panic!("expected minimap geometry, got {other:?}"),
    }
}

fn press(
    context: &mut AppContext,
    document: DocumentId,
    node: StableNodeId,
    x: f32,
    y: f32,
) -> bool {
    context
        .text_editor_pointer_press(
            document,
            node,
            1,
            x,
            y,
            false,
            false,
            Duration::ZERO,
            &mut MeasureTextShaper,
        )
        .unwrap()
}

fn scroll_y_of(context: &AppContext, node: StableNodeId) -> f32 {
    context.world().scroll_offset(node).unwrap().y
}

/// 点击条内 `offset_y`（面板内偏移）后的期望滚动：命中行居中并钳到
/// 文档范围（行高 10，30 行；内容盒从世界侧读取，含边框）。
fn expected_scroll(context: &AppContext, node: StableNodeId, offset_y: f32) -> f32 {
    let (content, _) = context.world().text_input_pointer_context(node).unwrap();
    let line = (offset_y / 2.0).floor();
    let max_scroll = (30.0 * 10.0 - content.height).max(0.0);
    (line * 10.0 + 5.0 - content.height / 2.0).clamp(0.0, max_scroll)
}

#[test]
fn minimap_press_scrolls_viewport_without_moving_caret_or_selection() {
    let (mut context, document, area, node) = minimap_editor();
    let state = context.world().text_input(node).unwrap();
    let selection_before = state.selection;
    let additional_before = state.additional_selections.to_vec();

    // 条内中部点击：点击行（面板内 50px → 第 25 行）居中。
    let panel = minimap_panel(&context, node);
    assert!(press(
        &mut context,
        document,
        node,
        panel.x + 32.0,
        panel.y + 50.0
    ));
    let expected = expected_scroll(&context, node, 50.0);
    assert_eq!(scroll_y_of(&context, node), expected);
    // 组件字段同步（投影权威），下一帧不被改写回去。
    assert_eq!(
        context
            .read(area, |view: &TextArea| view.scroll_offset.y)
            .unwrap(),
        expected
    );
    // 按下被消费：光标与选区纹丝不动。
    let state = context.world().text_input(node).unwrap();
    assert_eq!(state.selection, selection_before);
    assert_eq!(state.additional_selections, additional_before);
}

#[test]
fn minimap_drag_follows_pointer_until_release() {
    let (mut context, document, _area, node) = minimap_editor();
    let panel = minimap_panel(&context, node);
    assert!(press(
        &mut context,
        document,
        node,
        panel.x + 32.0,
        panel.y + 10.0
    ));
    assert_eq!(
        scroll_y_of(&context, node),
        expected_scroll(&context, node, 10.0)
    );

    // 按住拖动：视口连续跟随换算（面板内 50px → 第 25 行居中）。
    assert!(
        context
            .text_editor_pointer_drag(
                document,
                1,
                panel.x + 32.0,
                panel.y + 50.0,
                &mut MeasureTextShaper
            )
            .unwrap()
    );
    assert_eq!(
        scroll_y_of(&context, node),
        expected_scroll(&context, node, 50.0)
    );

    // 释放后指针移动不再跟随。
    context.text_editor_pointer_release(1);
    assert!(
        !context
            .text_editor_pointer_drag(
                document,
                1,
                panel.x + 32.0,
                panel.y + 70.0,
                &mut MeasureTextShaper
            )
            .unwrap()
    );
    assert_eq!(
        scroll_y_of(&context, node),
        expected_scroll(&context, node, 50.0)
    );
}

#[test]
fn minimap_click_outside_strip_places_caret_normally() {
    let (mut context, document, _area, node) = minimap_editor();
    let panel = minimap_panel(&context, node);
    // 条外（内容区左侧）点击：常规 caret 落点，非 minimap 消费语义。
    assert!(press(&mut context, document, node, 30.0, panel.y + 10.0));
    let state = context.world().text_input(node).unwrap();
    assert_ne!(
        state.selection.focus, 0,
        "plain press inside text must move the caret"
    );
}

#[test]
fn minimap_scroll_survives_caret_reveal_until_caret_moves() {
    let (mut context, document, _area, node) = minimap_editor();
    let panel = minimap_panel(&context, node);
    // 光标在第 0 行；点击条内底部 → 视口滚到文档尾部（钳到 max）。
    assert!(press(
        &mut context,
        document,
        node,
        panel.x + 32.0,
        panel.y + 70.0
    ));
    let navigated = scroll_y_of(&context, node);
    assert!(navigated > 150.0, "click near the bottom must scroll far");

    // 重跑几何：视口不回弹到光标处（视口钉住生效）——文本区随滚动
    // 停在导航位置。
    let (content, _) = context.world().text_input_pointer_context(node).unwrap();
    let text = nana_ui_runtime::__framework::world_text_input_geometry(context.world(), node)
        .unwrap()
        .text;
    assert!((text.bounds.y - (content.y - navigated)).abs() < 0.01);

    // 光标移动（选区写入）：钉住失效，reveal 恢复权威——视口回到光标。
    assert!(CodeEditor::select_range(&mut context, document, 0, "line0".len()).unwrap());
    context.shape_text(&[node], &mut MeasureTextShaper).unwrap();
    let text = nana_ui_runtime::__framework::world_text_input_geometry(context.world(), node)
        .unwrap()
        .text;
    // 光标在第 0 行（y=0），reveal 后视口回顶部：文本区 y 回到内容顶。
    assert!((text.bounds.y - content.y).abs() < 0.01);
}

/// The scroll the editor is drawn at: its text origin above the content
/// box.
fn drawn_scroll_y(context: &AppContext, node: StableNodeId) -> f32 {
    let (content, _) = context.world().text_input_pointer_context(node).unwrap();
    let text = nana_ui_runtime::__framework::world_text_input_geometry(context.world(), node)
        .unwrap()
        .text;
    content.y - text.bounds.y
}

fn move_caret(context: &mut AppContext, area: Entity<TextArea>, node: StableNodeId, offset: usize) {
    context
        .update_component(area, |area, _| {
            area.state.selection = nana_ui_runtime::TextSelection::caret(offset);
            true
        })
        .unwrap();
    context.shape_text(&[node], &mut MeasureTextShaper).unwrap();
}

/// The caret reveal scrolls a focused editor to its caret; the editor
/// reports that scroll, so a wheel carries on from what is on screen
/// instead of from the offset set before the caret moved.
#[test]
fn a_wheel_after_the_caret_reveal_scrolls_from_what_is_drawn() {
    let (mut context, _document, area, node) = minimap_editor();
    let end = context.world().text_input(node).unwrap().value.len();
    move_caret(&mut context, area, node, end);
    // 30 lines of 10 px in a 100 px box: the last line is revealed at the
    // bottom, so the editor is drawn scrolled to the end.
    let revealed = drawn_scroll_y(&context, node);
    assert!(
        revealed > 150.0,
        "caret reveal scrolls to the end: {revealed}"
    );
    assert_eq!(scroll_y_of(&context, node), revealed);

    assert!(
        nana_ui_runtime::__framework::cx_scroll_node_by(
            &mut context,
            node,
            nana_ui_runtime::ScrollOffset { x: 0.0, y: -10.0 }
        )
        .unwrap()
    );
    assert_eq!(scroll_y_of(&context, node), revealed - 10.0);
    assert_eq!(drawn_scroll_y(&context, node), revealed - 10.0);
}

/// Stepping through matches from a search field scrolls the editor, which has
/// no focus, to the selected one; a wheel still moves it away.
#[test]
fn the_selected_match_is_shown_in_an_editor_without_focus() {
    let (mut context, document, area, node) = minimap_editor();
    move_caret(&mut context, area, node, 0);
    context.clear_focus(document).unwrap();
    let options = nana_ui_runtime::TextSearchOptions::default();
    let query = "line27";
    context
        .update_component(area, |area, _| {
            area.find = Some(nana_ui_runtime::TextFind {
                query: query.into(),
                options,
            });
        })
        .unwrap();
    context.shape_text(&[node], &mut MeasureTextShaper).unwrap();
    assert_eq!(drawn_scroll_y(&context, node), 0.0);

    let scope = nana_ui_runtime::TextFindScope::Document;
    assert!(CodeEditor::find_next(&mut context, node, query, options, scope).unwrap());
    context.shape_text(&[node], &mut MeasureTextShaper).unwrap();
    let revealed = drawn_scroll_y(&context, node);
    assert!((180.0..=270.0).contains(&revealed), "{revealed}");

    let up = nana_ui_runtime::ScrollOffset { x: 0.0, y: -100.0 };
    assert!(nana_ui_runtime::__framework::cx_scroll_node_by(&mut context, node, up).unwrap());
    assert_eq!(drawn_scroll_y(&context, node), revealed - 100.0);
}

/// The view an editor scrolled to by itself stays when what asked for it is
/// gone: the last match was replaced, the search was cleared, or the focus
/// went elsewhere.
#[test]
fn a_revealed_place_stays_after_its_reason_is_gone() {
    use nana_ui_runtime::{TextFind, TextFindScope, TextInput, TextSearchOptions};
    let (mut context, document, area, node) = minimap_editor();
    let field = context
        .create_component(document, TextInput::new("line27"))
        .unwrap();
    move_caret(&mut context, area, node, 0);
    context.focus_node(document, field.stable_id()).unwrap();
    let options = TextSearchOptions::default();
    let query = "line27";
    context
        .update_component(area, |area, _| {
            area.find = Some(TextFind {
                query: query.into(),
                options,
            });
        })
        .unwrap();
    let scope = TextFindScope::Document;
    assert!(CodeEditor::find_next(&mut context, node, query, options, scope).unwrap());
    context.shape_text(&[node], &mut MeasureTextShaper).unwrap();
    let revealed = drawn_scroll_y(&context, node);
    assert!(revealed > 100.0, "{revealed}");
    assert!(CodeEditor::replace_match(&mut context, node, query, options, "end", false).unwrap());
    context
        .update_component(area, |area, _| area.find = None)
        .unwrap();
    context.shape_text(&[node], &mut MeasureTextShaper).unwrap();
    assert_eq!(drawn_scroll_y(&context, node), revealed);

    context.focus_node(document, node).unwrap();
    move_caret(&mut context, area, node, 0);
    assert_eq!(drawn_scroll_y(&context, node), 0.0);
    let end = context.world().text_input(node).unwrap().value.len();
    move_caret(&mut context, area, node, end);
    let revealed = drawn_scroll_y(&context, node);
    assert!(revealed > 100.0, "{revealed}");
    context.focus_node(document, field.stable_id()).unwrap();
    context.shape_text(&[node], &mut MeasureTextShaper).unwrap();
    assert_eq!(drawn_scroll_y(&context, node), revealed);
}

/// Shortening the value leaves the request past the new end; the editor
/// is drawn clamped, and a wheel moves from there on its first tick.
#[test]
fn a_wheel_after_the_value_shrinks_moves_on_its_first_tick() {
    let (mut context, _document, area, node) = minimap_editor();
    move_caret(&mut context, area, node, 0);
    assert_eq!(scroll_y_of(&context, node), 0.0);
    assert!(
        nana_ui_runtime::__framework::cx_scroll_node_by(
            &mut context,
            node,
            nana_ui_runtime::ScrollOffset { x: 0.0, y: 1_000.0 }
        )
        .unwrap()
    );
    let bottom = scroll_y_of(&context, node);
    assert!(bottom > 150.0, "scrolled to the end: {bottom}");

    // 15 lines of 10 px: 50 px past a 100 px box. The caret stays on the
    // first line, so the wheel's pin holds.
    let shorter = (0..15)
        .map(|index| format!("line{index}"))
        .collect::<Vec<_>>()
        .join("\n");
    context
        .update_component(area, |area, _| {
            area.state.value = shorter.into();
            true
        })
        .unwrap();
    context.shape_text(&[node], &mut MeasureTextShaper).unwrap();
    let end = scroll_y_of(&context, node);
    assert_eq!(drawn_scroll_y(&context, node), end);
    assert!(end < bottom, "drawn clamped to the shorter value: {end}");

    assert!(
        nana_ui_runtime::__framework::cx_scroll_node_by(
            &mut context,
            node,
            nana_ui_runtime::ScrollOffset { x: 0.0, y: -10.0 }
        )
        .unwrap()
    );
    assert_eq!(drawn_scroll_y(&context, node), end - 10.0);
}
