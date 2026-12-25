use crate::CodeEditor;
use nana_ui_runtime::{
    AccessibilityState, DocumentId, LayoutBox, MutationQueue, NodeKind, NodeStyle, StableNodeId,
    TextInputState, UiWorld,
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

#[test]
fn text_input_edit_shifts_snippet_stops_outside_and_ends_session_inside() {
    // snippet 会话：跳位之外的编辑按最小变更区间平移跳位，会话保持；
    // 覆盖跳位的编辑使会话失效结束。
    let mut world = UiWorld::default();
    fold_editor_world(&mut world, Arc::from([]), false, None);
    let mut queue = MutationQueue::new();
    CodeEditor::set_text_input_snippet(
        &mut queue,
        node(1),
        Some(nana_ui_runtime::__framework::TextSnippetSession {
            exit_on_last: false,
            placeholders: Vec::new(),
            stops: vec![10, 20],
            selection_ends: Vec::new(),
            index: 0,
        }),
    );
    world.commit(queue).unwrap();

    // 开头插入 "// hi\n"：两个跳位都在编辑区间之后，整体 +6 平移。
    let mut queue = MutationQueue::new();
    queue.set_text_input(
        node(1),
        Some(TextInputState {
            value: format!("// hi\n{FOLD_VALUE}").into(),
            selection: nana_ui_runtime::TextSelection::caret(0),
            additional_selections: Vec::new(),
        }),
    );
    world.commit(queue).unwrap();
    assert_eq!(
        nana_ui_runtime::__framework::world_text_snippet_session(&world, node(1)),
        Some(nana_ui_runtime::__framework::TextSnippetSession {
            exit_on_last: false,
            placeholders: Vec::new(),
            stops: vec![16, 26],
            selection_ends: Vec::new(),
            index: 0,
        })
    );

    // 整值替换吞掉两个跳位：会话结束。
    let mut queue = MutationQueue::new();
    queue.set_text_input(
        node(1),
        Some(TextInputState {
            value: "x".into(),
            selection: nana_ui_runtime::TextSelection::caret(1),
            additional_selections: Vec::new(),
        }),
    );
    world.commit(queue).unwrap();
    assert!(nana_ui_runtime::__framework::world_text_snippet_session(&world, node(1)).is_none());
}
