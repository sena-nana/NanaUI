use crate::CodeEditor;
use nana_ui_core::SemanticColorRole;
use nana_ui_runtime::{
    AccessibilityState, ComputedStyle, DocumentId, InteractionState, LayoutBox, MutationQueue,
    NodeKind, NodeStyle, ScrollOffset, StableNodeId, TextContent, TextInputState, TextMetrics,
    TextShaper, UiWorld,
};
use std::sync::Arc;

fn node(value: u64) -> StableNodeId {
    StableNodeId::new(value).unwrap()
}

fn document(value: u64) -> DocumentId {
    DocumentId::new(value).unwrap()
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

/// sticky scroll 测试的编辑器 world：多行 TextInput + sticky 选项、
/// 指定值/折叠区间/滚动偏移，已布局（font 10、行高 14、200x80）。
/// 未 shape。
fn sticky_editor_world(
    world: &mut UiWorld,
    value: &str,
    folds: Arc<[nana_ui_runtime::TextCodeFold]>,
    scroll_y: f32,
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
            line_numbers: false,
            indent_guides: None,
            folds,
            git_marks: Arc::from([]),
            editor_options: nana_ui_runtime::TextEditorRenderOptions {
                sticky_scroll: true,
                ..Default::default()
            },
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
    queue.set_scroll_offset(
        node(1),
        ScrollOffset {
            x: 0.0,
            y: scroll_y,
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
fn sticky_scroll_pins_visible_head_after_a_collapsed_earlier_region() {
    // 前置区间处于折叠态时，其后方仍可见的函数头照常被钉住：显示偏移
    // 因前序折叠整体平移，但头行本身可见（只有落在隐藏区间内部的头行
    // 才跳过）。
    let value = format!(
        "{}{}",
        "fn a() {\n    p();\n    q();\n}\nfn b() {\n    r();\n    s();\n}\n",
        "// tail\n".repeat(8)
    );
    let fold_a = nana_ui_runtime::TextCodeFold::new(0, value.find("fn b() {").unwrap());
    let fold_b = nana_ui_runtime::TextCodeFold::new(
        value.find("fn b() {").unwrap(),
        value.find("\n// tail").unwrap(),
    );
    let mut world = UiWorld::default();
    sticky_editor_world(&mut world, &value, Arc::from([fold_a, fold_b]), 45.0);
    // 折叠前置区间 A：B 的头行显示偏移平移但仍然可见。
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_fold_collapsed(&mut queue, node(1), Arc::from([fold_a]));
    world.commit(queue).unwrap();
    world
        .shape_text(&[node(1)], &mut FunctionalShaper::default())
        .unwrap();
    let nana_ui_runtime::TextInputGeometry { sticky_line, .. } =
        nana_ui_runtime::__framework::world_text_input_geometry(&world, node(1)).expect("geometry");
    let sticky = sticky_line.expect("sticky line");
    // 折叠摘要 " …4" 与 B 的头行同属一个显示行（折叠吞掉中间换行），
    // 钉住行镜像该可见行全文——正是屏上 B 头行所在的那一行。
    assert_eq!(sticky.text.content.as_ref(), "fn a() { …4fn b() {");
}

/// git gutter 测试的编辑器 world：多行 TextInput 视觉 + 指定标记/行号/
/// 折叠/滚动/左内边距，已布局（font 10、行高 14、200x80）。未 shape。
fn git_gutter_editor_world(
    world: &mut UiWorld,
    value: &str,
    marks: Arc<[nana_ui_runtime::TextGitMark]>,
    line_numbers: bool,
    scroll_y: f32,
    folds: Arc<[nana_ui_runtime::TextCodeFold]>,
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
            git_marks: marks,
            editor_options: Default::default(),
        }),
    );
    let mut layout = nana_ui_core::LayoutStyle {
        width: Some(nana_ui_core::LengthSpec::Px(200.0)),
        height: Some(nana_ui_core::LengthSpec::Px(80.0)),
        font_size: Some(10.0),
        line_height: Some(nana_ui_core::LineHeightSpec::Absolute(14.0)),
        ..nana_ui_core::LayoutStyle::default()
    };
    if let Some(padding_left) = padding_left {
        layout.padding_left = Some(nana_ui_core::LengthSpec::Px(padding_left));
    }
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
        InteractionState {
            pointer_events: true,
            focusable: true,
        },
    );
    if scroll_y > 0.0 {
        queue.set_scroll_offset(
            node(1),
            ScrollOffset {
                x: 0.0,
                y: scroll_y,
            },
        );
    }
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
fn git_gutter_hides_marks_on_folded_lines_and_maps_visible_ones() {
    let mut world = UiWorld::default();
    git_gutter_editor_world(
        &mut world,
        FOLD_VALUE,
        Arc::from([
            nana_ui_runtime::TextGitMark::new(1, nana_ui_runtime::TextGitMarkKind::Added),
            nana_ui_runtime::TextGitMark::new(3, nana_ui_runtime::TextGitMarkKind::Modified),
            nana_ui_runtime::TextGitMark::new(5, nana_ui_runtime::TextGitMarkKind::Deleted),
        ]),
        false,
        0.0,
        Arc::from([FOLD_BLOCK]),
        None,
    );
    // 折叠隐藏 2-4 行（与既有折叠测试同一区间）。
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_fold_collapsed(&mut queue, node(1), Arc::from([FOLD_BLOCK]));
    world.commit(queue).unwrap();
    let mut shaper = FunctionalShaper::default();
    world.shape_text(&[node(1)], &mut shaper).unwrap();

    let presentation = world
        .text_input_presentation(node(1))
        .expect("presentation");
    // 行 3 被折叠隐藏：剔除；行 1、行 5 保留并映射到折叠后的显示行
    // （行 1 → 显示行 0，行 5 → 显示行 1）。
    assert_eq!(presentation.git_marks.len(), 2);
    let mark = &presentation.git_marks[0];
    assert_eq!(
        (mark.y, mark.height, mark.kind),
        (0.0, 14.0, nana_ui_runtime::TextGitMarkKind::Added)
    );
    let mark = &presentation.git_marks[1];
    assert_eq!(
        (mark.y, mark.height, mark.kind),
        (14.0, 14.0, nana_ui_runtime::TextGitMarkKind::Deleted)
    );
}

#[test]
fn git_gutter_coexists_with_line_numbers_and_fold_gutters() {
    let mut world = UiWorld::default();
    git_gutter_editor_world(
        &mut world,
        FOLD_VALUE,
        Arc::from([
            nana_ui_runtime::TextGitMark::new(1, nana_ui_runtime::TextGitMarkKind::Added),
            nana_ui_runtime::TextGitMark::new(5, nana_ui_runtime::TextGitMarkKind::Deleted),
        ]),
        true,
        0.0,
        Arc::from([FOLD_BLOCK]),
        Some(46.0),
    );
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_fold_collapsed(&mut queue, node(1), Arc::from([FOLD_BLOCK]));
    world.commit(queue).unwrap();
    let mut shaper = FunctionalShaper::default();
    world.shape_text(&[node(1)], &mut shaper).unwrap();

    let presentation = world
        .text_input_presentation(node(1))
        .expect("presentation");
    // 行号按折叠后的显示行派生（2 行），git 标记与其共享行顶表。
    assert_eq!(presentation.line_tops.len(), 2);
    assert_eq!(presentation.line_numbers, vec![1, 5]);
    assert_eq!(presentation.git_marks.len(), 2);

    let geometry =
        nana_ui_runtime::__framework::world_text_input_geometry(&world, node(1)).expect("geometry");
    let nana_ui_runtime::TextInputGeometry {
        line_labels,
        folds,
        git_marks,
        ..
    } = geometry;
    assert_eq!(line_labels.len(), 2);
    assert_eq!(folds.gutters.len(), 1);
    // slot 与几何互不冲突：git 竖条占 gutter 最左 2px，折叠箭头从
    // border + 2px 起，行号标签右对齐于 padding 区。
    assert_eq!(git_marks.added[0].x + git_marks.added[0].width, 2.0);
    assert_eq!(folds.gutters[0].bounds.x, 2.0);
    assert_eq!(git_marks.added[0].y, folds.gutters[0].bounds.y);
}

#[test]
fn fold_state_survives_host_refeed_and_shift_rescue() {
    let mut world = UiWorld::default();
    fold_editor_world(&mut world, Arc::from([FOLD_BLOCK]), false, None);
    assert!(world.text_fold_collapsed(node(1)).is_empty());

    // 折叠：只有喂入区间之内的条目才被接受。
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_fold_collapsed(&mut queue, node(1), Arc::from([FOLD_BLOCK]));
    world.commit(queue).unwrap();
    assert_eq!(world.text_fold_collapsed(node(1)), vec![FOLD_BLOCK]);
    let view = nana_ui_runtime::__framework::world_text_display_view(&world, node(1)).unwrap();
    assert_eq!(view.spans.len(), 1);

    // 上方插入 100 字节：值编辑平移折叠，宿主重喂平移后的区间——
    // 折叠态保留。
    let shifted_value = format!("{}{}", "a".repeat(100), FOLD_VALUE);
    let mut queue = MutationQueue::new();
    queue.set_text_input(
        node(1),
        Some(TextInputState {
            value: shifted_value.clone().into(),
            selection: nana_ui_runtime::TextSelection::caret(0),
            additional_selections: Vec::new(),
        }),
    );
    world.commit(queue).unwrap();
    assert_eq!(
        world.text_fold_collapsed(node(1)),
        vec![nana_ui_runtime::TextCodeFold::new(107, 128)]
    );
    let mut queue = MutationQueue::new();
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
            folds: Arc::from([nana_ui_runtime::TextCodeFold::new(107, 128)]),
            git_marks: Arc::from([]),
            editor_options: Default::default(),
        }),
    );
    world.commit(queue).unwrap();
    assert_eq!(
        world.text_fold_collapsed(node(1)),
        vec![nana_ui_runtime::TextCodeFold::new(107, 128)]
    );

    // 宿主不再喂入折叠：视图状态整个移除（全部展开）。
    let mut queue = MutationQueue::new();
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
    world.commit(queue).unwrap();
    assert!(world.text_fold_collapsed(node(1)).is_empty());
    assert!(nana_ui_runtime::__framework::world_text_display_view(&world, node(1)).is_none());
}

#[test]
fn fold_unfolds_when_edited_inside_and_shifts_after_edit() {
    let mut world = UiWorld::default();
    fold_editor_world(&mut world, Arc::from([FOLD_BLOCK]), false, None);
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_fold_collapsed(&mut queue, node(1), Arc::from([FOLD_BLOCK]));
    world.commit(queue).unwrap();

    // 折叠之后的追加编辑：折叠按自身位移规则保持（编辑区间在其后，
    // 折叠整体在编辑区间之前，偏移不受影响）。
    let longer = format!("{}{}", FOLD_VALUE, "\n// tail");
    let mut queue = MutationQueue::new();
    queue.set_text_input(
        node(1),
        Some(TextInputState {
            value: longer.into(),
            selection: nana_ui_runtime::TextSelection::caret(FOLD_VALUE.len()),
            additional_selections: Vec::new(),
        }),
    );
    world.commit(queue).unwrap();
    assert_eq!(world.text_fold_collapsed(node(1)), vec![FOLD_BLOCK]);

    // 被编辑区间与折叠相交 → 自动展开。
    let mut queue = MutationQueue::new();
    queue.set_text_input(
        node(1),
        Some(TextInputState {
            value: format!("{}{}", &FOLD_VALUE[..15], &FOLD_VALUE[20..]).into(),
            selection: nana_ui_runtime::TextSelection::caret(15),
            additional_selections: Vec::new(),
        }),
    );
    world.commit(queue).unwrap();
    assert!(world.text_fold_collapsed(node(1)).is_empty());
}

#[test]
fn code_fold_presentation_hides_lines_and_keeps_line_numbers() {
    // 嵌套折叠：宿主同时喂入父折叠与子折叠。
    let child = nana_ui_runtime::TextCodeFold::new(12, 20);
    let mut world = UiWorld::default();
    fold_editor_world(&mut world, Arc::from([FOLD_BLOCK, child]), true, Some(46.0));
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_fold_collapsed(&mut queue, node(1), Arc::from([FOLD_BLOCK]));
    world.commit(queue).unwrap();

    let mut shaper = FunctionalShaper::default();
    world.shape_text(&[node(1)], &mut shaper).unwrap();
    let presentation = world
        .text_input_presentation(node(1))
        .expect("presentation");
    let marker = " …3";
    assert_eq!(
        presentation.display_value,
        format!("fn a() {{{marker}\nfn b() {{}}")
    );
    // 隐藏行不再产生行 top；行号保留原始编号。
    assert_eq!(presentation.line_tops.len(), 2);
    assert_eq!(presentation.line_numbers, vec![1, 5]);
    // 摘要标记携带折叠区间，供几何层生成点击命中框。
    assert_eq!(presentation.fold_marks.len(), 1);
    assert_eq!(presentation.fold_marks[0].fold, FOLD_BLOCK);

    // 几何层：gutter 箭头 + 摘要标记命中框，行号标签使用原始编号。
    let geometry =
        nana_ui_runtime::__framework::world_text_input_geometry(&world, node(1)).expect("geometry");
    let nana_ui_runtime::TextInputGeometry {
        folds, line_labels, ..
    } = geometry;
    assert_eq!(folds.gutters.len(), 1);
    assert!(folds.gutters[0].collapsed);
    assert_eq!(folds.gutters[0].fold, FOLD_BLOCK);
    // 展开态下两个折叠各有一个箭头（子折叠起始行可见）。
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_fold_collapsed(&mut queue, node(1), Arc::from([]));
    world.commit(queue).unwrap();
    world.shape_text(&[node(1)], &mut shaper).unwrap();
    let geometry =
        nana_ui_runtime::__framework::world_text_input_geometry(&world, node(1)).expect("geometry");
    let nana_ui_runtime::TextInputGeometry {
        folds: expanded, ..
    } = geometry;
    assert_eq!(expanded.gutters.len(), 2);
    assert_eq!(folds.markers.len(), 1);
    assert_eq!(folds.markers[0].fold, FOLD_BLOCK);
    assert_eq!(
        line_labels.iter().map(|l| l.number).collect::<Vec<_>>(),
        vec![1, 5]
    );

    // gutter 命中测试返回折叠区间。
    let gutter = folds.gutters[0].bounds;
    assert_eq!(
        world.text_fold_hit(node(1), gutter.x + 1.0, gutter.y + 1.0),
        Some(FOLD_BLOCK)
    );

    // 展开后回到完整文本与 5 行。
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_fold_collapsed(&mut queue, node(1), Arc::from([]));
    world.commit(queue).unwrap();
    world.shape_text(&[node(1)], &mut shaper).unwrap();
    let presentation = world.text_input_presentation(node(1)).unwrap();
    assert_eq!(presentation.display_value, FOLD_VALUE);
    assert_eq!(presentation.line_tops.len(), 5);
}

/// minimap 几何断言辅助：取节点 1 的 minimap 竖条几何。
fn minimap_of(world: &UiWorld) -> nana_ui_runtime::TextMinimapGeometry {
    match nana_ui_runtime::__framework::world_text_input_geometry(world, node(1)).unwrap() {
        nana_ui_runtime::TextInputGeometry {
            minimap: Some(minimap),
            ..
        } => minimap,
        other => panic!("expected minimap geometry, got {other:?}"),
    }
}

#[test]
fn minimap_shows_all_logical_lines_under_folds() {
    let mut world = UiWorld::default();
    options_editor_world(
        &mut world,
        FOLD_VALUE,
        nana_ui_runtime::TextSelection::caret(0),
        Arc::from([FOLD_BLOCK]),
        nana_ui_runtime::TextEditorRenderOptions {
            minimap: true,
            ..nana_ui_runtime::TextEditorRenderOptions::default()
        },
        false,
    );
    // 折叠隐藏 3 行（与主视图折叠态一致地喂入）。
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_fold_collapsed(&mut queue, node(1), Arc::from([FOLD_BLOCK]));
    world.commit(queue).unwrap();
    let mut shaper = FunctionalShaper::default();
    world.shape_text(&[node(1)], &mut shaper).unwrap();

    // 主视图是折叠后的显示值，minimap 仍按原始 5 个逻辑行收集。
    let presentation = world
        .text_input_presentation(node(1))
        .expect("presentation");
    assert!(presentation.display_value.len() < FOLD_VALUE.len());
    assert_eq!(presentation.minimap_line_lengths, vec![6, 4, 4, 1, 7]);
    assert_eq!(minimap_of(&world).line_count, 5);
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

// ---- Wave 4b-1：span 值→显示重映射 / 补全弹层文档行 ----

/// 固定区间 presenter：按预设值空间区间出 span（颜色角色互异便于断言）。
struct FixedSpanPresenter {
    spans: Vec<(usize, usize, SemanticColorRole)>,
}

impl nana_ui_runtime::TextPresenter for FixedSpanPresenter {
    fn name(&self) -> &'static str {
        nana_ui_runtime::HIGHLIGHT_PRESENTER
    }
    fn present(
        &self,
        _text: &str,
        _request: &nana_ui_runtime::HighlightRequest,
    ) -> Vec<nana_ui_runtime::TextSpan> {
        self.spans
            .iter()
            .map(|&(start, end, color)| nana_ui_runtime::TextSpan { start, end, color })
            .collect()
    }
}

/// 折叠态语法高亮回归锚 + 重映射端点语义：折叠后剩余文本仍带语法色
/// （不再整批丢弃）；起点落在隐藏区间内部的 span 钳到摘要之后；跨折叠
/// 区间的 span 在边界切分；摘要文本保持中性色（无 span 覆盖摘要区间）。
#[test]
fn folded_editor_remaps_syntax_spans_into_display_space() {
    let mut world = UiWorld::default();
    world
        .register_presenter(Box::new(FixedSpanPresenter {
            // 探针值空间互不重叠（sanitize 会按序裁掉重叠尾段）：
            // (0,4) 完全在折叠前；(5,12) 尾段落入隐藏区间；(20,34) 起点
            // 在隐藏区间内部、终点在折叠之后。
            spans: vec![
                (0, 4, SemanticColorRole::Accent),
                (5, 12, SemanticColorRole::Success),
                (20, 34, SemanticColorRole::Warning),
            ],
        }))
        .unwrap();
    fold_editor_world(&mut world, Arc::from([FOLD_BLOCK]), false, None);
    let mut queue = MutationQueue::new();
    queue.set_highlight_request(
        node(1),
        Some(nana_ui_runtime::HighlightRequest::highlight("rs")),
    );
    CodeEditor::set_text_input_fold_collapsed(&mut queue, node(1), Arc::from([FOLD_BLOCK]));
    world.commit(queue).unwrap();
    world.resolve_presentations(&[node(1)]).unwrap();

    let extracted = &world.extract_nodes(&[node(1)])[0];
    // 显示视图：FOLD_VALUE 折叠 [8,28) → "fn a() { …3\nfn b() {}"，
    // 摘要 " …3" 占显示区间 [8,13)。
    let display = nana_ui_runtime::__framework::world_text_display_view(&world, node(1)).unwrap();
    assert_eq!(display.spans[0].value_start, 8);
    assert_eq!(display.spans[0].display_start, 8);
    assert_eq!(display.spans[0].display_len, 5);
    let spans: Vec<(usize, usize)> = extracted
        .text_spans
        .iter()
        .map(|span| (span.start, span.end))
        .collect();
    // 回归锚：折叠态 spans 保留（现状守卫整丢）。期望端点：
    // (0,4) 原样；(5,12) → (5,8)（尾段止于摘要之前）；(20,34) →
    // (13,19)（起点钳到摘要之后）。
    assert_eq!(
        spans,
        vec![(0, 4), (5, 8), (13, 19)],
        "折叠后剩余文本仍带语法色，端点按显示视图重投"
    );
    // 摘要中性：没有任何 span 覆盖摘要区间 [8,13)。
    assert!(
        extracted
            .text_spans
            .iter()
            .all(|span| span.end <= 8 || span.start >= 13),
        "摘要文本不着色"
    );

    // 跨折叠区间的切分：整段跨越 [8,28) 的 span 在边界切分为可见前后
    // 两段（摘要不着色）。
    let mut world = UiWorld::default();
    world
        .register_presenter(Box::new(FixedSpanPresenter {
            spans: vec![(5, 33, SemanticColorRole::Accent)],
        }))
        .unwrap();
    fold_editor_world(&mut world, Arc::from([FOLD_BLOCK]), false, None);
    let mut queue = MutationQueue::new();
    queue.set_highlight_request(
        node(1),
        Some(nana_ui_runtime::HighlightRequest::highlight("rs")),
    );
    CodeEditor::set_text_input_fold_collapsed(&mut queue, node(1), Arc::from([FOLD_BLOCK]));
    world.commit(queue).unwrap();
    world.resolve_presentations(&[node(1)]).unwrap();
    let spans: Vec<(usize, usize)> = world.extract_nodes(&[node(1)])[0]
        .text_spans
        .iter()
        .map(|span| (span.start, span.end))
        .collect();
    assert_eq!(spans, vec![(5, 8), (13, 18)], "跨折叠区间在边界切分");

    // 对照锚：未折叠时同一 presenter 的 span 保持值空间原样。
    let mut world = UiWorld::default();
    world
        .register_presenter(Box::new(FixedSpanPresenter {
            spans: vec![(0, 4, SemanticColorRole::Accent)],
        }))
        .unwrap();
    fold_editor_world(&mut world, Arc::from([FOLD_BLOCK]), false, None);
    let mut queue = MutationQueue::new();
    queue.set_highlight_request(
        node(1),
        Some(nana_ui_runtime::HighlightRequest::highlight("rs")),
    );
    world.commit(queue).unwrap();
    world.resolve_presentations(&[node(1)]).unwrap();
    let spans: Vec<(usize, usize)> = world.extract_nodes(&[node(1)])[0]
        .text_spans
        .iter()
        .map(|span| (span.start, span.end))
        .collect();
    assert_eq!(spans, vec![(0, 4)]);
}
