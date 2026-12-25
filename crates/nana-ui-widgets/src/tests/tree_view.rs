use crate::{
    TreeDragReleased, TreeDropIntent, TreeDropPosition, TreeDropRequested, TreeRenameRequested,
    TreeSelectionRequested, TreeToggleChanged, TreeToggleColumn, TreeView,
};
use nana_ui_core::{SemanticColorRole, TreeViewRecipe};
use nana_ui_runtime::icons::Icons;
use nana_ui_runtime::{
    AppContext, DocumentId, SelectionState, StableNodeId, ThemePatch, TreeNode, TreeOrder,
};
use std::sync::{Arc, Mutex};

#[test]
fn tree_view_selects_toggles_drags_and_renames() {
    use nana_ui_input::{
        InputModifiers, InputPayload, KeyInput, KeyState, LogicalKey, PhysicalKey, PointerInput,
        PointerPhase,
    };

    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let id = |s: &str| Arc::<str>::from(s);
    let tree = context
        .create_component(
            document,
            TreeView::new([
                TreeNode::branch(
                    id("head"),
                    "head",
                    true,
                    [
                        TreeNode::leaf(id("face"), "face"),
                        TreeNode::leaf(id("eye"), "eye"),
                    ],
                ),
                TreeNode::leaf(id("body"), "body"),
            ])
            .selection(SelectionState::multiple())
            .columns([TreeToggleColumn::new(Icons::Eye, "Visible")])
            .reorderable(true)
            .renamable(true),
        )
        .unwrap();
    let heard = |s: String| HEARD.lock().unwrap().push(s);
    context
        .on(tree, move |t, e: &TreeSelectionRequested, _| {
            // as the application does: apply the request to its state and
            // give the tree the result
            let mut selection = SelectionState::clone(&t.selection);
            if e.apply_to(&mut selection, &t.nodes) {
                heard(format!(
                    "selected {:?} active {:?}",
                    selection
                        .selected_in(&TreeOrder::all(&t.nodes))
                        .iter()
                        .map(|s| s.as_ref())
                        .collect::<Vec<_>>(),
                    selection.current().map(|s| s.as_ref())
                ));
                t.selection = Arc::new(selection);
            }
        })
        .unwrap();
    context
        .on(tree, |_, e: &TreeToggleChanged, _| {
            HEARD
                .lock()
                .unwrap()
                .push(format!("toggle {} {} {}", e.id, e.column, e.on))
        })
        .unwrap();
    context
        .on(tree, |_, e: &TreeDropRequested, _| {
            HEARD.lock().unwrap().push(format!(
                "drop {:?} {} {:?}",
                e.rows.iter().map(|s| s.as_ref()).collect::<Vec<_>>(),
                e.intent.target,
                e.intent.position
            ))
        })
        .unwrap();
    context
        .on(tree, |_, e: &TreeDragReleased, _| {
            HEARD.lock().unwrap().push(format!(
                "released {:?} at {} {}",
                e.rows.iter().map(|s| s.as_ref()).collect::<Vec<_>>(),
                e.x,
                e.y
            ))
        })
        .unwrap();
    context
        .on(tree, |_, e: &TreeRenameRequested, _| {
            HEARD
                .lock()
                .unwrap()
                .push(format!("rename {} {}", e.id, e.text))
        })
        .unwrap();
    let relayout = |context: &mut AppContext| {
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(300.0, 200.0))
            .unwrap();
        context.rebuild_hit_test(document);
    };
    relayout(&mut context);
    let take = || std::mem::take(&mut *HEARD.lock().unwrap());
    let rows = |context: &AppContext| match TreeView::layout(context.world(), tree.stable_id()) {
        Some(crate::TreeViewLayout { rows, drop }) => (rows, drop),
        _ => panic!("tree geometry"),
    };
    let row = |context: &AppContext, name: &str| {
        let (rows, _) = rows(context);
        let row = rows
            .into_iter()
            .find(|row| row.id.as_ref() == name)
            .unwrap();
        (row.bounds, row.toggles)
    };
    let mid = |b: nana_ui_runtime::LayoutBox| (b.x + b.width / 2.0, b.y + b.height / 2.0);
    let mut input = nana_ui_runtime::HeadlessInput::bind(&mut context, document);
    let with = |modifiers| {
        move |phase, (x, y): (f32, f32)| {
            InputPayload::Pointer(PointerInput {
                modifiers,
                ..PointerInput::mouse(phase, x, y)
            })
        }
    };
    let plain = with(InputModifiers::empty());
    let ctrl = with(InputModifiers {
        control: true,
        ..InputModifiers::empty()
    });
    let shift = with(InputModifiers {
        shift: true,
        ..InputModifiers::empty()
    });
    let key = |name: &'static str, shift: bool| {
        InputPayload::Key(KeyInput {
            physical: PhysicalKey(name.into()),
            logical: LogicalKey(name.into()),
            state: KeyState::Pressed,
            repeat: false,
            modifiers: InputModifiers {
                shift,
                ..InputModifiers::empty()
            },
        })
    };
    let click = |input: &mut nana_ui_runtime::HeadlessInput,
                 context: &mut AppContext,
                 pointer: &dyn Fn(PointerPhase, (f32, f32)) -> InputPayload,
                 at| {
        input
            .route(context, pointer(PointerPhase::Down, at))
            .unwrap();
        input.route(context, pointer(PointerPhase::Up, at)).unwrap();
    };
    let selected = |context: &AppContext| {
        context
            .read(tree, |t| {
                t.selection
                    .selected_in(&TreeOrder::all(&t.nodes))
                    .iter()
                    .map(|s| s.to_string())
                    .collect::<Vec<_>>()
            })
            .unwrap()
    };

    // a press selects one row; Ctrl adds one; Shift selects the range from the anchor
    let body = mid(row(&context, "body").0);
    let face = mid(row(&context, "face").0);
    let eye = mid(row(&context, "eye").0);
    click(&mut input, &mut context, &plain, body);
    assert_eq!(take(), [r#"selected ["body"] active Some("body")"#]);
    click(&mut input, &mut context, &ctrl, face);
    assert_eq!(take(), [r#"selected ["face", "body"] active Some("face")"#]);
    click(&mut input, &mut context, &shift, eye);
    assert_eq!(take(), [r#"selected ["face", "eye"] active Some("eye")"#]);
    // Shift with an arrow extends it
    input.route(&mut context, key("ArrowDown", true)).unwrap();
    assert_eq!(
        take(),
        [r#"selected ["face", "eye", "body"] active Some("body")"#]
    );
    relayout(&mut context);

    // a toggle flips without touching the selection; a drag down the column sets each row
    let (_, toggles) = row(&context, "face");
    let cell = mid(toggles[0].1);
    input
        .route(&mut context, plain(PointerPhase::Down, cell))
        .unwrap();
    input
        .route(&mut context, plain(PointerPhase::Move, (cell.0, eye.1)))
        .unwrap();
    input
        .route(&mut context, plain(PointerPhase::Move, (cell.0, body.1)))
        .unwrap();
    input
        .route(&mut context, plain(PointerPhase::Up, (cell.0, body.1)))
        .unwrap();
    assert_eq!(
        take(),
        [
            "toggle face 0 true",
            "toggle eye 0 true",
            "toggle body 0 true"
        ]
    );
    assert_eq!(selected(&context), ["face", "eye", "body"]);
    relayout(&mut context);

    // dragging a selected row takes the selection; the preview marks where it lands
    let (head, _) = row(&context, "head");
    input
        .route(&mut context, plain(PointerPhase::Down, body))
        .unwrap();
    input
        .route(&mut context, plain(PointerPhase::Move, mid(head)))
        .unwrap();
    relayout(&mut context);
    let (_, mark) = rows(&context);
    let mark = mark.expect("a drop mark");
    assert!(mark.inside);
    assert_eq!(mark.bounds, head);
    input
        .route(
            &mut context,
            plain(PointerPhase::Move, (body.0, head.y + 2.0)),
        )
        .unwrap();
    relayout(&mut context);
    assert!(
        !rows(&context).1.unwrap().inside,
        "the top quarter is before"
    );
    input
        .route(&mut context, plain(PointerPhase::Move, mid(head)))
        .unwrap();
    input
        .route(&mut context, plain(PointerPhase::Up, mid(head)))
        .unwrap();
    assert_eq!(take(), [r#"drop ["face", "eye", "body"] head Inside"#]);
    assert_eq!(
        selected(&context),
        ["face", "eye", "body"],
        "the tree moves nothing"
    );
    relayout(&mut context);
    assert!(rows(&context).1.is_none());

    // let go outside the tree: the rows and the window point, for another
    // part of the application to take
    let bounds = context.world().layout_box(tree.stable_id()).unwrap();
    let away = (body.0, bounds.y + bounds.height + 40.0);
    // away from the last press, which would make this a double click
    input
        .route(
            &mut context,
            plain(PointerPhase::Down, (body.0 - 40.0, body.1)),
        )
        .unwrap();
    input
        .route(&mut context, plain(PointerPhase::Move, away))
        .unwrap();
    input
        .route(&mut context, plain(PointerPhase::Up, away))
        .unwrap();
    assert_eq!(
        take(),
        [format!(
            r#"released ["face", "eye", "body"] at {} {}"#,
            away.0, away.1
        )]
    );

    // a click without a drag on a selected row selects it alone
    click(&mut input, &mut context, &plain, eye);
    assert_eq!(take(), [r#"selected ["eye"] active Some("eye")"#]);

    // a double click renames in place: Enter reports the text, the tree keeps the focus
    click(&mut input, &mut context, &plain, eye);
    click(&mut input, &mut context, &plain, eye);
    assert_eq!(
        context.read(tree, |t| t.renaming().cloned()).unwrap(),
        Some(id("eye"))
    );
    let field =
        nana_ui_runtime::__framework::cx_assembled_slot::<crate::tree_view::TreeRenameInput>(
            &context,
            tree.stable_id(),
        )
        .unwrap()
        .0;
    assert_eq!(context.world().focused(document), Some(field));
    assert!(context.replace_focused_text(document, "eyes").unwrap());
    input.route(&mut context, key("Enter", false)).unwrap();
    assert_eq!(take(), ["rename eye eyes"]);
    assert_eq!(context.world().focused(document), Some(tree.stable_id()));
    assert!(!context.world().contains(field), "the input goes");

    // F2 renames the active row; Escape cancels
    input.route(&mut context, key("F2", false)).unwrap();
    assert!(context.read(tree, |t| t.renaming().is_some()).unwrap());
    input.route(&mut context, key("Escape", false)).unwrap();
    assert!(take().is_empty());
    assert!(context.read(tree, |t| t.renaming().is_none()).unwrap());
    let _ = (TreeDropIntent {
        target: id("x"),
        position: TreeDropPosition::After,
    },);
}

#[test]
fn an_installed_compact_height_reaches_a_tree_view() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let tree = context
        .create_component(
            document,
            crate::TreeView::new([nana_ui_core::TreeNode::leaf(
                std::sync::Arc::from("readme"),
                "README.md",
            )]),
        )
        .unwrap();
    let height_of = |context: &AppContext| {
        context.world().extract_nodes(&[tree.stable_id()])[0]
            .source_style
            .layout
            .height
    };
    let px = nana_ui_core::LengthSpec::Px;
    let default = nana_ui_core::UI_METRICS.compact_control_height;
    assert_eq!(height_of(&context), Some(px(default)));
    let mut metrics = nana_ui_core::UI_METRICS;
    metrics.compact_control_height = 40.0;
    assert!(
        context
            .set_style_tokens(
                nana_ui_core::ThemeAppearance::Dark,
                metrics,
                nana_ui_core::SemanticPalette::dark(),
                nana_ui_core::SemanticPalette::dark().surface,
            )
            .unwrap()
    );
    assert_eq!(height_of(&context), Some(px(40.0)));
}

fn layout(context: &mut AppContext, document: DocumentId) {
    let viewport = nana_ui_runtime::LayoutViewport::new(320.0, 200.0);
    context.layout_document(document, viewport).unwrap();
    let work = context.take_system_work();
    context.resolve_styles(&work.style).unwrap();
    if !work.text.is_empty() {
        context
            .shape_text(&work.text, &mut nana_ui_runtime::MeasureTextShaper)
            .unwrap();
        context.layout_document(document, viewport).unwrap();
        let follow_up = context.take_system_work();
        context.resolve_styles(&follow_up.style).unwrap();
    }
}

fn background(context: &AppContext, id: StableNodeId) -> Option<[f32; 4]> {
    context.world().extract_nodes(&[id])[0].style.background
}

fn theme(context: &AppContext, role: SemanticColorRole) -> [f32; 4] {
    context.world().style_model().color(role).as_rgba_array()
}

fn patched_stack(patch: nana_ui_core::ThemePatch) -> nana_ui_runtime::Stack {
    nana_ui_runtime::Stack::column(0.0).style(nana_ui_runtime::NodeStyle {
        theme_patch: Some(Arc::new(patch)),
        ..Default::default()
    })
}

#[test]
fn tree_view_recipe_overrides_reach_rows_toggles_and_drop_mark() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();

    let custom_tree = TreeViewRecipe {
        selected_background: SemanticColorRole::AccentSoft,
        foreground: SemanticColorRole::Warning,
        icon: SemanticColorRole::Success,
        toggle_on: SemanticColorRole::Danger,
        selected_weight: 700,
        drop_indicator: SemanticColorRole::Warning,
        drop_line_width: 5.0,
        drop_outline_width: 3.0,
        ..TreeViewRecipe::DEFAULT
    };

    let make_tree = || {
        let mut tree = crate::TreeView::new([
            nana_ui_core::TreeNode::leaf(Arc::from("n1"), "Selected")
                .icon(Icons::File)
                .toggles([true]),
            nana_ui_core::TreeNode::leaf(Arc::from("n2"), "Target"),
        ])
        .selection({
            let mut selection = nana_ui_core::SelectionState::single();
            selection.select_only(Arc::from("n1"));
            selection
        })
        .columns([crate::TreeToggleColumn::new(Icons::Eye, "Mark")]);
        tree.drop = Some(crate::TreeDropIntent {
            target: Arc::from("n2"),
            position: crate::TreeDropPosition::Inside,
        });
        tree
    };

    let scope = context
        .create_component(
            document,
            patched_stack(ThemePatch::default().with_recipe(custom_tree)),
        )
        .unwrap();
    let scoped_tree = context.create_component(document, make_tree()).unwrap();
    let root_tree = context.create_component(document, make_tree()).unwrap();
    context.append_child(scope, scoped_tree).unwrap();
    layout(&mut context, document);

    let scoped_layout = TreeView::layout(context.world(), scoped_tree.stable_id()).unwrap();
    let root_layout = TreeView::layout(context.world(), root_tree.stable_id()).unwrap();

    assert_eq!(
        scoped_layout.rows[0].background,
        Some(theme(&context, SemanticColorRole::AccentSoft))
    );
    assert_eq!(
        scoped_layout.rows[0].label.color,
        Some(theme(&context, SemanticColorRole::Warning).into())
    );
    assert_eq!(scoped_layout.rows[0].label.font_weight, Some(700));
    assert_eq!(
        scoped_layout.rows[0].icon.unwrap().2,
        theme(&context, SemanticColorRole::Success)
    );
    assert_eq!(
        scoped_layout.rows[0].toggles[0].2,
        theme(&context, SemanticColorRole::Danger)
    );
    assert_ne!(
        scoped_layout.rows[0].background,
        root_layout.rows[0].background
    );

    let extracted = context.world().extract_nodes(&[scoped_tree.stable_id()]);
    let drop_quad = extracted[0]
        .widget_paint
        .as_deref()
        .unwrap()
        .ops
        .iter()
        .find_map(|tagged| match &tagged.op {
            nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(q) if q.border.is_some() => {
                Some(q)
            }
            _ => None,
        })
        .expect("drop outline quad");
    assert_eq!(
        drop_quad.border,
        (Some((theme(&context, SemanticColorRole::Warning), 3.0)))
            .map(|(color, width)| (color.into(), width))
    );
}
