use nana_ui_core::type_scale;
use std::sync::Arc;

use nana_ui_scene_ir::{
    ComputedStyle, ExtractedStyle, HostTextureNode, InlineGpuNode, LayoutBox, NodeKind,
    SceneGpuNode, TextContent,
};

use super::*;

static TEST_SCENE_ICON_SHAPES: &[nana_ui_core::IconShape] = &[nana_ui_core::IconShape::Circle {
    center: [10.0, 10.0],
    radius: 6.0,
}];
static TEST_SEARCH_ICON_DATA: nana_ui_core::IconData = nana_ui_core::IconData {
    name: "search",
    shapes: TEST_SCENE_ICON_SHAPES,
    svg: "<svg/>",
};
static TEST_FOLDER_ICON_DATA: nana_ui_core::IconData = nana_ui_core::IconData {
    name: "folder",
    shapes: TEST_SCENE_ICON_SHAPES,
    svg: "<svg/>",
};
static TEST_SETTINGS_ICON_DATA: nana_ui_core::IconData = nana_ui_core::IconData {
    name: "settings",
    shapes: TEST_SCENE_ICON_SHAPES,
    svg: "<svg/>",
};
static TEST_WORKSPACE_ICON_DATA: nana_ui_core::IconData = nana_ui_core::IconData {
    name: "workspace",
    shapes: TEST_SCENE_ICON_SHAPES,
    svg: "<svg/>",
};
static TEST_SHIELD_ICON_DATA: nana_ui_core::IconData = nana_ui_core::IconData {
    name: "shield-check",
    shapes: TEST_SCENE_ICON_SHAPES,
    svg: "<svg/>",
};

fn test_icon_search() -> nana_ui_core::Icon {
    nana_ui_core::Icon::from_data(&TEST_SEARCH_ICON_DATA)
}
fn test_icon_folder() -> nana_ui_core::Icon {
    nana_ui_core::Icon::from_data(&TEST_FOLDER_ICON_DATA)
}
fn test_icon_settings() -> nana_ui_core::Icon {
    nana_ui_core::Icon::from_data(&TEST_SETTINGS_ICON_DATA)
}
fn test_icon_workspace() -> nana_ui_core::Icon {
    nana_ui_core::Icon::from_data(&TEST_WORKSPACE_ICON_DATA)
}
fn test_icon_shield_check() -> nana_ui_core::Icon {
    nana_ui_core::Icon::from_data(&TEST_SHIELD_ICON_DATA)
}

fn id(value: u64) -> StableNodeId {
    StableNodeId::new(value).unwrap()
}

fn primitive_icon(kind: &ScenePrimitiveKind) -> Option<nana_ui_core::Icon> {
    match kind {
        ScenePrimitiveKind::Icon { icon, .. } => Some(*icon),
        _ => None,
    }
}

fn style_mut(node: &mut ExtractedNode) -> &mut ComputedStyle {
    Arc::make_mut(&mut node.style)
}

/// The op a component pushes for a label in its own typography: the node's
/// text placed in that style when `node_text` is the label, else a run of
/// the component's own.
fn styled_node_text(
    slot: u64,
    text: nana_ui_scene_ir::WidgetText,
    adopt: nana_ui_scene_ir::NodeTextAdopt,
    clip: nana_ui_scene_ir::NodeTextClip,
    node_text: Option<&str>,
) -> nana_ui_scene_ir::WidgetTaggedOp {
    nana_ui_scene_ir::WidgetNodeText {
        bounds: nana_ui_scene_ir::NodeTextBounds::At(text.bounds),
        clip,
        adopt,
        style: Some(Box::new(nana_ui_scene_ir::WidgetTextStyleOverride {
            color: text.color,
            font_size: text.font_size,
            font_weight: text.font_weight,
            horizontal_alignment: text.horizontal_alignment,
            vertical_alignment: text.vertical_alignment,
            ellipsis: text.ellipsis,
            wrap: text.wrap,
            max_lines: text.max_lines,
            line_height: text.line_height,
            preserve_lines: text.preserve_lines,
        })),
    }
    .or_own(slot, text.content, node_text)
}
fn node(value: u64, parent: Option<u64>, children: &[u64]) -> ExtractedNode {
    ExtractedNode {
        extracted_layout: None,
        custom_paint: None,
        chrome_radii: nana_ui_core::ChromeRadii::default(),
        id: id(value),
        kind: Arc::new(NodeKind::Element { tag: "div".into() }),
        parent: parent.map(id),
        visual_parent: None,
        overlay_visual_parent: None,
        children: Arc::new(children.iter().copied().map(id).collect()),
        layout: LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 80.0,
        },
        local_layout: Default::default(),
        layout_frame: nana_ui_scene_ir::LayoutFrame::Page,
        scroll_offset: nana_ui_scene_ir::ScrollOffset::default(),
        source_style: ExtractedStyle::default(),
        style: Arc::new(ComputedStyle::default()),
        text: None,
        text_metrics: None,
        text_layout: None,
        text_preserve_lines: false,
        z_index: 0,
        focused: false,
        editable: false,
        text_spans: Vec::new(),
        widget_paint: None,
        custom_render: None,
        drop_hover: None,
        document_text_selection: Vec::new(),
        document_text_selection_color: [0.0; 4],
        compositor: Default::default(),
        rich_text: None,
        rich_editor: None,
        glyph_presentation: None,
    }
}

#[test]
fn hidden_nodes_skip_scene_primitives() {
    let mut hidden = node(1, None, &[]);
    style_mut(&mut hidden).visible = false;
    style_mut(&mut hidden).background = Some([1.0, 0.0, 0.0, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([hidden], []);
    assert!(scene.primitives().all(|primitive| primitive.node != id(1)));
}

#[test]
fn stacking_group_backplates_paint_before_nested_lower_z_controls() {
    let paint = |id, parent, children: &[u64], z| {
        let mut node = node(id, parent, children);
        node.z_index = z;
        node.source_style.layout = Arc::new(nana_ui_core::LayoutStyle {
            position: nana_ui_core::PositionSpec::Relative,
            z_index: Some(z),
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.2, 0.3, 0.4, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        });
        node
    };
    let mut backplate = paint(1, None, &[2], 30);
    let anchor = paint(2, Some(1), &[3], 1);
    let content = paint(3, Some(2), &[], 0);
    let sibling = paint(4, None, &[], 50);
    let mut scene = UiScene::new();
    scene.apply_delta([backplate.clone(), anchor, content, sibling], []);
    let order = |scene: &UiScene| scene.primitives().map(|p| p.node.get()).collect::<Vec<_>>();
    assert_eq!(order(&scene), vec![1, 2, 3, 4]);
    // Retained descendants must follow a group-only stacking update as well.
    backplate.z_index = 60;
    Arc::make_mut(&mut backplate.source_style.layout).z_index = Some(60);
    scene.apply_delta([backplate], []);
    assert_eq!(order(&scene), vec![4, 1, 2, 3]);
}

#[test]
fn frame_plan_survives_paint_changes_but_tracks_structure_and_resource_conflicts() {
    let mut first = node(1, None, &[]);
    style_mut(&mut first).background = Some([1.0, 0.0, 0.0, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta([first.clone()], []);
    let plan = scene.frame_plan().unwrap();
    style_mut(&mut first).background = Some([0.0, 1.0, 0.0, 1.0]);
    scene.apply_delta([first.clone()], []);
    assert!(Arc::ptr_eq(&plan, &scene.frame_plan().unwrap()));
    first.custom_render = Some(SceneGpuNode::custom_pass("nana.gpu-view", "preview", 1));
    scene.apply_delta([first.clone()], []);
    let with_texture = scene.frame_plan().unwrap();
    assert!(!Arc::ptr_eq(&plan, &with_texture));
    if let Some(SceneGpuNode::CustomPass(pass)) = &mut first.custom_render {
        pass.revision = 2;
    }
    scene.apply_delta([first.clone()], []);
    assert!(Arc::ptr_eq(&with_texture, &scene.frame_plan().unwrap()));
    // The same slot, drawn by a different renderer against a different
    // resource: the plan names custom nodes by those two, so it has to be
    // compiled again even though nothing was added or dropped.
    first.custom_render = Some(SceneGpuNode::custom_pass("nana.gpu-view", "camera", 1));
    scene.apply_delta([first.clone()], []);
    let rebound = scene.frame_plan().unwrap();
    assert!(
        !Arc::ptr_eq(&with_texture, &rebound),
        "rebinding a custom node must recompile the plan"
    );
    first.custom_render = Some(SceneGpuNode::custom_pass("nana.gpu-view", "preview", 2));
    scene.apply_delta([first.clone()], []);
    assert!(!Arc::ptr_eq(&rebound, &scene.frame_plan().unwrap()));
    let mut second = node(2, None, &[]);
    second.custom_render = first.custom_render.clone();
    scene.apply_delta([second], []);
    scene.frame_plan().unwrap();
    if let Some(SceneGpuNode::CustomPass(pass)) = &mut first.custom_render {
        pass.revision = 3;
    }
    scene.apply_delta([first], []);
    assert!(matches!(
        scene.frame_plan(),
        Err(FramePlanError::ConflictingExternalResource(_))
    ));
    scene.apply_delta([], [id(2)]);
    assert_eq!(scene.frame_plan().unwrap().custom_nodes.len(), 1);
}

#[test]
fn large_scrolling_scene_reuses_geometry_and_queries_visible_order() {
    let mut scroller = node(1, None, &(2..10_002).collect::<Vec<_>>());
    scroller.layout.height = 100.0;
    let mut nodes = vec![scroller.clone()];
    for value in 2..10_002 {
        let mut child = node(value, Some(1), &[]);
        child.layout.y = (value - 2) as f32 * 20.0;
        child.layout.height = 18.0;
        style_mut(&mut child).background = Some([1.0, 0.0, 0.0, 1.0]);
        nodes.push(child);
    }
    let mut scene = UiScene::new();
    scene.apply_delta(nodes, []);
    let viewport = SceneRect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };
    let first = scene.visible_operations(viewport).unwrap();
    assert!(first.len() <= 7);
    let plan = scene.frame_plan().unwrap();
    scroller.scroll_offset.y = 100_000.0;
    let delta = scene.apply_delta([scroller], []);
    assert_eq!(delta.rebuilt_primitives, 0);
    assert!(Arc::ptr_eq(&plan, &scene.frame_plan().unwrap()));
    let visible = scene.visible_operations(viewport).unwrap();
    assert!(visible.len() <= 8);
    assert!(!visible.is_empty());
    for operation in visible {
        let RenderOperation::Draw(id) = operation else {
            panic!("ordinary UI");
        };
        assert!((5001..=5007).contains(&id.node.get()));
        let draw = scene.draw_primitive(id).unwrap();
        assert_eq!(draw.transform.0[5], -100_000.0);
    }
}

#[test]
fn ten_thousand_clipped_text_nodes_cull_before_preparation_and_survive_scroll() {
    let mut scroller = node(1, None, &(2..10_002).collect::<Vec<_>>());
    scroller.layout.height = 100.0;
    let mut nodes = vec![scroller.clone()];
    for value in 2..10_002 {
        let mut text = node(value, Some(1), &[]);
        text.layout.y = (value - 2) as f32 * 20.0;
        text.layout.height = 18.0;
        text.text = Some(TextContent {
            value: format!("Row {value}").into(),
        });
        let style = Arc::make_mut(&mut text.source_style.layout);
        style.overflow_x = nana_ui_core::OverflowSpec::Hidden;
        style.overflow_y = nana_ui_core::OverflowSpec::Hidden;
        nodes.push(text);
    }
    let mut scene = UiScene::new();
    scene.apply_delta(nodes, []);
    let viewport = SceneRect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };
    assert!(scene.visible_operations(viewport).unwrap().len() <= 7);
    let plan = scene.frame_plan().unwrap();
    scroller.scroll_offset.y = 100_010.0;
    let delta = scene.apply_delta([scroller], []);
    assert_eq!(delta.rebuilt_primitives, 0);
    assert!(Arc::ptr_eq(&plan, &scene.frame_plan().unwrap()));
    let visible = scene.visible_operations(viewport).unwrap();
    assert!(visible.len() <= 7);
    assert!(
        visible
            .iter()
            .any(|op| matches!(op, RenderOperation::Draw(primitive) if primitive.node == id(5002))),
        "partially visible first row must survive scrolling"
    );
    for op in visible {
        let RenderOperation::Draw(primitive) = op else {
            panic!("ordinary text");
        };
        assert!((5002..=5007).contains(&primitive.node.get()));
    }
}

#[test]
fn stroke_visibility_uses_points_and_caps_beyond_the_nominal_node_box() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[])], []);
    let primitive = PrimitiveId {
        node: id(1),
        slot: 12,
    };
    let mut changes = delta::DeltaChanges::default();
    scene.insert_primitive(
        ScenePrimitive {
            id: primitive,
            node: id(1),
            bounds: SceneRect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            transform: AffineTransform::IDENTITY,
            clips: Arc::from([]),
            opacity: 1.0,
            z_index: 0,
            document_order: 0,
            outside_own_layer: false,
            kind: ScenePrimitiveKind::Stroke {
                points: vec![[500.0, 500.0], [550.0, 550.0]],
                width: 2.0,
                widths: vec![20.0, 2.0],
                color: [1.0; 4].into(),
                cap: StrokeCap::Square,
                pattern: None,
            },
        },
        &mut changes,
    );
    assert!(
        scene
            .visible_operations(SceneRect {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0
            })
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        scene
            .visible_operations(SceneRect {
                x: 489.0,
                y: 489.0,
                width: 2.0,
                height: 2.0
            })
            .unwrap(),
        vec![RenderOperation::Draw(primitive)],
        "wide square cap extends beyond the first endpoint and node box"
    );
}

#[test]
fn workspace_resize_handle_is_not_clipped_by_its_region() {
    let mut region = node(1, None, &[2]);
    region.layout = LayoutBox {
        x: 200.0,
        y: 0.0,
        width: 180.0,
        height: 400.0,
    };
    let layout = Arc::make_mut(&mut region.source_style.layout);
    layout.overflow_x = nana_ui_core::OverflowSpec::Hidden;
    layout.overflow_y = nana_ui_core::OverflowSpec::Hidden;

    let mut handle = node(2, Some(1), &[]);
    handle.source_style.escapes_parent_clip = true;
    handle.layout = LayoutBox {
        x: 196.0,
        y: 0.0,
        width: 8.0,
        height: 400.0,
    };
    style_mut(&mut handle).background = Some([0.5, 0.5, 0.5, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([region, handle], []);
    let painted = scene
        .primitives()
        .find(|primitive| primitive.node == id(2))
        .expect("handle quad");
    assert_eq!(painted.bounds.width, 8.0);
    assert!(
        painted.clips.is_empty(),
        "region overflow must not clip the overlay bar, got {:?}",
        painted.clips
    );
}

#[test]
fn apply_delta_refreshes_instance_on_node_changes_not_idle() {
    let mut scene = UiScene::new();
    let created = scene.instance_id();
    scene.apply_delta([], []);
    assert_eq!(
        scene.instance_id(),
        created,
        "empty apply_delta must keep the instance so idle paint caches hit"
    );

    scene.apply_delta([node(1, None, &[])], []);
    let after_insert = scene.instance_id();
    assert_ne!(
        after_insert, created,
        "inserting a node in place must refresh the instance"
    );

    let mut updated = node(1, None, &[]);
    updated.layout.width = 40.0;
    scene.apply_delta([updated], []);
    let after_update = scene.instance_id();
    assert_ne!(
        after_update, after_insert,
        "updating a node in place must refresh the instance"
    );

    scene.apply_delta([], []);
    assert_eq!(
        scene.instance_id(),
        after_update,
        "empty apply_delta after a real delta must keep the instance"
    );

    let cloned = scene.clone();
    assert_ne!(
        cloned.instance_id(),
        scene.instance_id(),
        "Clone still gets a distinct instance"
    );
}

#[test]
fn extracted_text_spans_travel_on_the_text_primitive() {
    let mut labeled = node(1, None, &[]);
    labeled.text = Some(TextContent {
        value: "fn main".into(),
    });
    labeled.text_spans = vec![nana_ui_scene_ir::ExtractedTextSpan {
        start: 0,
        end: 2,
        color: [0.2, 0.6, 1.0, 1.0].into(),
    }];
    let mut scene = UiScene::new();
    scene.apply_delta([labeled], []);
    let Some(ScenePrimitiveKind::Text {
        ref content,
        ref spans,
        ..
    }) = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 2,
        })
        .map(|primitive| primitive.kind.clone())
    else {
        panic!("expected a text primitive");
    };
    assert_eq!(content, "fn main");
    assert_eq!(
        spans,
        &vec![SceneTextSpan {
            start: 0,
            end: 2,
            color: nana_ui_core::PaintColor::Srgb {
                rgba: [0.2, 0.6, 1.0, 1.0]
            },
        }]
    );
}

#[test]
fn generic_text_em_padding_uses_computed_font_size() {
    let mut labeled = node(1, None, &[]);
    labeled.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 80.0,
    };
    labeled.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            font_size: Some(32.0),
            padding: Some(nana_ui_core::LengthSpec::Em(1.0)),
            ..Default::default()
        }),
        ..Default::default()
    };
    labeled.text = Some(TextContent {
        value: "hello".into(),
    });
    let mut scene = UiScene::new();
    scene.apply_delta([labeled], []);
    let primitive = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 2,
        })
        .expect("generic text");
    assert_eq!(
        primitive.bounds,
        SceneRect {
            x: 32.0,
            y: 32.0,
            width: 136.0,
            height: 16.0,
        },
        "1em padding at font-size 32px must inset text 32px, not 16px"
    );
}

#[test]
fn adjacent_custom_nodes_keep_operation_order_and_prepare_each_slot_once() {
    let plan_for = |count: u64| {
        let mut nodes = Vec::new();
        let mut children = Vec::new();
        for index in 0..count {
            let child_id = index + 2;
            children.push(id(child_id));
            let mut child = node(child_id, Some(1), &[]);
            child.custom_render = Some(SceneGpuNode::custom_pass(
                "gpu-view",
                format!("slot-{index}"),
                1,
            ));
            nodes.push(child);
        }
        let mut root = node(1, None, &[]);
        root.children = std::sync::Arc::new(children);
        nodes.insert(0, root);
        let mut scene = UiScene::new();
        scene.apply_delta(nodes, []);
        (scene.frame_plan().unwrap(), scene)
    };

    let (many, many_scene) = plan_for(32);
    // Scene order is the contract.
    let invoked = many
        .operations
        .iter()
        .filter_map(|operation| match operation {
            RenderOperation::InvokeCustom(id) => Some(*id),
            RenderOperation::Draw(_) => None,
        })
        .collect::<Vec<_>>();
    let expected = many_scene
        .primitives()
        .filter(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Custom { .. }))
        .map(|primitive| primitive.id)
        .collect::<Vec<_>>();
    assert_eq!(
        invoked, expected,
        "custom invocations must stay in scene order"
    );
    assert_eq!(many.custom_nodes[..], invoked[..]);
    assert_eq!(many.preparations.len(), 32, "each slot is prepared once");
}

#[test]
fn extraction_preserves_custom_interleaving_and_removals() {
    let mut root = node(1, None, &[2]);
    root.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.1, 0.2, 0.3, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut child = node(2, Some(1), &[]);
    child.custom_render = Some(SceneGpuNode::HostTexture(HostTextureNode::new("preview")));
    child.text = Some(TextContent {
        value: "caption".into(),
    });
    let mut scene = UiScene::new();
    let delta = scene.apply_delta([root, child], []);
    assert_eq!(delta.primitive_count, 3);
    let plan = scene.frame_plan().unwrap();
    assert_eq!(
        plan.preparations[..],
        [PrimitiveId {
            node: id(2),
            slot: 1
        }]
    );
    assert_eq!(
        plan.operations[..],
        [
            RenderOperation::Draw(PrimitiveId {
                node: id(1),
                slot: 0
            }),
            RenderOperation::InvokeCustom(PrimitiveId {
                node: id(2),
                slot: 1
            }),
            RenderOperation::Draw(PrimitiveId {
                node: id(2),
                slot: 2
            }),
        ]
    );
    let root_before = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .unwrap()
        .clone();
    let mut changed_child = node(2, Some(1), &[]);
    changed_child.custom_render = Some(SceneGpuNode::HostTexture(HostTextureNode::new("preview")));
    let delta = scene.apply_delta([changed_child], []);
    assert!(!delta.order_rebuilt);
    assert_eq!(delta.rebuilt_primitives, 1);
    assert_eq!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 0,
            })
            .unwrap(),
        &root_before,
        "a local extraction must not rebuild unrelated primitives"
    );
    let delta = scene.apply_delta([], [id(2)]);
    assert_eq!(delta.removed_nodes, 1);
    assert_eq!(delta.primitive_count, 1);
}

#[test]
fn selection_option_emits_surface_text_icon_and_focus_slots() {
    let mut option = node(7, None, &[]);
    option.layout = LayoutBox {
        x: 10.0,
        y: 20.0,
        width: 96.0,
        height: 26.0,
    };
    option.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.2, 0.2, 0.2, 1.0])),
                ..Default::default()
            }
            .into(),
            border_radius: Some(7.0),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut paint = nana_ui_scene_ir::WidgetPaintOutput {
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    paint.push(
        2,
        nana_ui_scene_ir::WidgetPaintOp::Text(nana_ui_scene_ir::WidgetText {
            bounds: LayoutBox {
                x: 29.0,
                y: 0.0,
                width: 57.0,
                height: 26.0,
            },
            content: nana_ui_scene_ir::TextValue::from("Preview"),
            color: Some([1.0, 1.0, 1.0, 1.0].into()),
            font_size: 13.0,
            font_weight: Some(500),
            horizontal_alignment: TextHorizontalAlignment::Start,
            vertical_alignment: TextVerticalAlignment::Center,
            ellipsis: false,
            wrap: false,
            max_lines: None,
            italic: None,
            underline: None,
            line_through: None,
            spans: nana_ui_scene_ir::WidgetTextSpans::None,
            preserve_lines: None,
            line_height: None,
            tabular_nums: false,
            ..Default::default()
        }),
    );
    paint.push(
        3,
        nana_ui_scene_ir::WidgetPaintOp::Icon(nana_ui_scene_ir::WidgetIcon {
            bounds: LayoutBox {
                x: 10.0,
                y: 6.0,
                width: 14.0,
                height: 14.0,
            },
            glyph: nana_ui_scene_ir::WidgetGlyph::Icon(test_icon_search()),
            color: Some([0.8, 0.8, 0.8, 1.0].into()),
            align_to_adjacent_text: false,
        }),
    );
    paint.push(
        7,
        nana_ui_scene_ir::WidgetPaintOp::FocusRing {
            bounds: LayoutBox {
                x: 0.0,
                y: 0.0,
                ..option.layout
            },
            color: [0.2, 0.6, 1.0, 1.0].into(),
            extra_outset: 1.0,
        },
    );
    option.widget_paint = Some(Arc::new(paint));
    let mut scene = UiScene::new();
    scene.apply_delta([option], []);
    for slot in [0, 2, 3, 7] {
        assert!(scene.primitive(PrimitiveId { node: id(7), slot }).is_some());
    }
    let focus = scene
        .primitive(PrimitiveId {
            node: id(7),
            slot: 7,
        })
        .unwrap();
    assert_eq!(
        scene.primitive_layout_bounds(focus),
        SceneRect {
            x: 6.0,
            y: 16.0,
            width: 104.0,
            height: 34.0,
        }
    );
    assert!(matches!(
        focus.kind,
        ScenePrimitiveKind::Quad {
            border_width: 2.0,
            corner_radius,
            ..
        } if corner_radius.iter().all(|r| (*r - 11.0).abs() < f32::EPSILON)
    ));
    assert!(matches!(
        scene.primitive(PrimitiveId { node: id(7), slot: 2 }).unwrap().kind,
        ScenePrimitiveKind::Text {
            ref content,
            fallback: Some(ref fb),
            ..
        } if content == "Preview" && !fb.wrap
    ));
    assert_eq!(
        primitive_icon(
            &scene
                .primitive(PrimitiveId {
                    node: id(7),
                    slot: 3
                })
                .unwrap()
                .kind
        ),
        Some(test_icon_search())
    );
}

/// Issue #101 F1: framework chrome follows the installed theme.
#[test]
fn frame_plan_rejects_conflicting_revisions_of_one_external_resource() {
    let mut first = node(1, None, &[]);
    first.custom_render = Some(SceneGpuNode::custom_pass("nana.gpu-view", "program", 7));
    let mut second = node(2, None, &[]);
    second.custom_render = Some(SceneGpuNode::custom_pass("nana.gpu-view", "program", 8));
    let mut scene = UiScene::new();
    scene.apply_delta([first, second], []);

    assert_eq!(
        scene.frame_plan().map(|_| ()),
        Err(FramePlanError::ConflictingExternalResource(
            "program".into()
        ))
    );
}

#[test]
fn rotate_pivot_follows_transform_origin() {
    let rotate_90 = nana_ui_core::PaintTransform {
        a: 0.0,
        b: 1.0,
        c: -1.0,
        d: 0.0,
        ..Default::default()
    };
    let mut centered = node(1, None, &[]);
    centered.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 20.0,
        height: 10.0,
    };
    centered.custom_render = Some(SceneGpuNode::custom_pass("test", "resource", 0));
    centered.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            transforms: nana_ui_core::TransformStyle {
                transform: Some(rotate_90),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut corner = node(2, None, &[]);
    corner.layout = centered.layout;
    corner.custom_render = Some(SceneGpuNode::custom_pass("test", "resource", 1));
    corner.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            transforms: nana_ui_core::TransformStyle {
                transform: Some(rotate_90),
                origin: Some(nana_ui_core::TransformOrigin {
                    x: nana_ui_core::LengthSpec::Px(0.0),
                    y: nana_ui_core::LengthSpec::Px(0.0),
                }),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta([centered, corner], []);
    let center_id = scene
        .primitives()
        .find(|primitive| primitive.node == id(1))
        .expect("center")
        .id;
    let center_tf = scene
        .draw_primitive(center_id)
        .expect("center draw")
        .transform
        .0;
    let corner_id = scene
        .primitives()
        .find(|primitive| primitive.node == id(2))
        .expect("corner")
        .id;
    let corner_tf = scene
        .draw_primitive(corner_id)
        .expect("corner draw")
        .transform
        .0;
    assert_eq!(center_tf, rotate_90.around_center(0.0, 0.0, 20.0, 10.0));
    assert_eq!(corner_tf, rotate_90.around_origin(0.0, 0.0, 0.0, 0.0));
    assert_ne!(center_tf, corner_tf);
}

#[test]
fn perspective_rotate_y_stores_projective_on_the_primitive() {
    let mat = nana_ui_core::PaintMat4::perspective(800.0)
        .expect("d")
        .then(nana_ui_core::PaintMat4::rotate_y(30_f32.to_radians()));
    let mut card = node(1, None, &[]);
    card.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 80.0,
    };
    card.custom_render = Some(SceneGpuNode::custom_pass("test", "resource", 0));
    card.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            transforms: nana_ui_core::TransformStyle {
                transform_3d: Some(mat),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta([card], []);
    let primitive_id = scene
        .primitives()
        .find(|primitive| primitive.node == id(1))
        .expect("card")
        .id;
    let drawn = scene.draw_primitive(primitive_id).expect("card draw");
    assert!(
        drawn.transform.is_projective(),
        "perspective+rotateY must not collapse to affine, persp={:?}",
        drawn.transform.1
    );
    let expected = mat
        .around_origin(0.0, 0.0, 100.0, 40.0)
        .planar_homography()
        .expect("homography");
    assert_eq!(drawn.transform.0, expected.0);
    assert_eq!(drawn.transform.1, expected.1);
}

#[test]
fn parent_preserve_3d_fail_closes_child_3d() {
    let mat = nana_ui_core::PaintMat4::perspective(800.0)
        .expect("d")
        .then(nana_ui_core::PaintMat4::rotate_y(30_f32.to_radians()));
    let mut parent = node(1, None, &[2]);
    parent.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            transforms: nana_ui_core::TransformStyle {
                preserve_3d: true,
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut child = node(2, Some(1), &[]);
    child.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 80.0,
    };
    child.custom_render = Some(SceneGpuNode::custom_pass("test", "resource", 0));
    child.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            transforms: nana_ui_core::TransformStyle {
                transform_3d: Some(mat),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta([parent, child], []);
    let primitive_id = scene
        .primitives()
        .find(|primitive| primitive.node == id(2))
        .expect("child")
        .id;
    assert_eq!(
        scene.draw_primitive(primitive_id).expect("draw").transform,
        AffineTransform::IDENTITY
    );
}

#[test]
fn parent_perspective_and_origin_project_direct_child_only() {
    let mat = nana_ui_core::PaintMat4::rotate_y(45_f32.to_radians());
    let mut parent = node(1, None, &[2]);
    parent.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 200.0,
    };
    parent.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            transforms: nana_ui_core::TransformStyle {
                css_perspective: Some(400.0),
                perspective_origin: Some(nana_ui_core::TransformOrigin {
                    x: nana_ui_core::LengthSpec::Px(40.0),
                    y: nana_ui_core::LengthSpec::Px(120.0),
                }),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut child = node(2, Some(1), &[3]);
    child.layout = LayoutBox {
        x: 50.0,
        y: 50.0,
        width: 100.0,
        height: 100.0,
    };
    child.custom_render = Some(SceneGpuNode::custom_pass("test", "resource", 0));
    child.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            transforms: nana_ui_core::TransformStyle {
                transform_3d: Some(mat),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    // Grandchild with its own 3D transform does NOT inherit grandparent's
    // `perspective` when child is flattened (`!preserve_3d`).
    let mut grandchild = node(3, Some(2), &[]);
    grandchild.layout = LayoutBox {
        x: 60.0,
        y: 60.0,
        width: 40.0,
        height: 40.0,
    };
    grandchild.custom_render = Some(SceneGpuNode::custom_pass("test", "resource", 1));
    grandchild.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            transforms: nana_ui_core::TransformStyle {
                transform_3d: Some(mat),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta([parent, child, grandchild], []);
    let child_id = scene
        .primitives()
        .find(|primitive| primitive.node == id(2))
        .expect("child")
        .id;
    let child_draw = scene.draw_primitive(child_id).expect("child draw");
    let expected = nana_ui_core::PaintMat4::perspective(400.0)
        .unwrap()
        .around_origin(0.0, 0.0, 40.0, 120.0)
        .then(mat.around_origin(50.0, 50.0, 50.0, 50.0))
        .planar_homography()
        .expect("homography");
    assert_eq!(child_draw.transform.0, expected.0);
    assert_eq!(child_draw.transform.1, expected.1);
    assert!(child_draw.transform.is_projective());

    let grandchild_id = scene
        .primitives()
        .find(|primitive| primitive.node == id(3))
        .expect("grandchild")
        .id;
    let grandchild_draw = scene
        .draw_primitive(grandchild_id)
        .expect("grandchild draw");
    let ortho_child = mat
        .around_origin(60.0, 60.0, 20.0, 20.0)
        .planar_homography()
        .expect("ortho");
    let expected_grandchild =
        AffineTransform(expected.0, expected.1).then(AffineTransform(ortho_child.0, ortho_child.1));
    assert_eq!(grandchild_draw.transform, expected_grandchild);
}

#[test]
fn backface_visibility_hidden_omits_backfacing_subtree() {
    let build = |deg: f32| {
        let mut parent = node(1, None, &[2]);
        parent.layout = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        };
        parent.source_style = ExtractedStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                transforms: nana_ui_core::TransformStyle {
                    css_perspective: Some(800.0),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut card = node(2, Some(1), &[3]);
        card.layout = LayoutBox {
            x: 50.0,
            y: 50.0,
            width: 100.0,
            height: 100.0,
        };
        card.custom_render = Some(SceneGpuNode::custom_pass("test", "card", 0));
        card.source_style = ExtractedStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                transforms: nana_ui_core::TransformStyle {
                    transform_3d: Some(nana_ui_core::PaintMat4::rotate_y(deg.to_radians())),
                    backface_visibility: nana_ui_core::BackfaceVisibility::Hidden,
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut child = node(3, Some(2), &[]);
        child.layout = LayoutBox {
            x: 60.0,
            y: 60.0,
            width: 80.0,
            height: 80.0,
        };
        child.custom_render = Some(SceneGpuNode::custom_pass("test", "child", 1));
        let mut scene = UiScene::new();
        scene.apply_delta([parent, card, child], []);
        scene
    };

    let front = build(30.0);
    assert!(front.primitives().any(|p| p.node == id(2)));
    assert!(front.primitives().any(|p| p.node == id(3)));

    let back = build(180.0);
    assert!(
        !back
            .primitives()
            .any(|p| p.node == id(2) || p.node == id(3)),
        "back-facing card and flattened child must emit zero primitives"
    );
}

/// `overflow: hidden` on a rounded box clips its children to the rounding,
/// as in CSS — a host texture inside a rounded frame must not paint into the
/// frame's corners. One open axis leaves nothing to round.
#[test]
fn rounded_overflow_clips_children_to_its_corners() {
    let clip_of = |overflow_y: nana_ui_core::OverflowSpec, radius: f32| {
        let mut frame = node(1, None, &[2]);
        frame.layout = LayoutBox {
            x: 10.0,
            y: 20.0,
            width: 60.0,
            height: 40.0,
        };
        let layout = Arc::make_mut(&mut frame.source_style.layout);
        layout.overflow_x = nana_ui_core::OverflowSpec::Hidden;
        layout.overflow_y = overflow_y;
        layout.border_radius = Some(radius);
        let mut picture = node(2, Some(1), &[]);
        picture.layout = frame.layout;
        picture.custom_render = Some(SceneGpuNode::custom_pass("test", "resource", 0));
        let mut scene = UiScene::new();
        scene.apply_delta([frame, picture], []);
        let custom = scene
            .primitives()
            .find(|primitive| primitive.node == id(2))
            .expect("picture");
        assert_eq!(custom.clips.len(), 1);
        custom.clips[0].clone()
    };
    let clip = clip_of(nana_ui_core::OverflowSpec::Hidden, 12.0);
    assert_eq!(
        (
            clip.bounds.x,
            clip.bounds.y,
            clip.bounds.width,
            clip.bounds.height
        ),
        (10.0, 20.0, 60.0, 40.0)
    );
    assert_eq!(clip.corner_radius(), 12.0);
    // A radius past half the short side rounds no further than the box can.
    assert_eq!(
        clip_of(nana_ui_core::OverflowSpec::Hidden, 100.0).corner_radius(),
        20.0
    );
    assert_eq!(
        clip_of(nana_ui_core::OverflowSpec::Visible, 12.0).corner_radius(),
        0.0
    );
}

/// The node's own `overflow: hidden` clips its content and descendants, not
/// its own surface `Quad` (so outer `box-shadow` / `elevation` and `outline`
/// can extend past the border box), while inherited parent clips and own
/// `clip-path` still clip the surface.
#[test]
fn rounded_overflow_clips_content_without_clipping_own_surface() {
    let mut parent = node(1, None, &[2]);
    parent.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 80.0,
    };
    let parent_layout = Arc::make_mut(&mut parent.source_style.layout);
    parent_layout.overflow_x = nana_ui_core::OverflowSpec::Hidden;
    parent_layout.overflow_y = nana_ui_core::OverflowSpec::Hidden;
    parent_layout.border_radius = Some(6.0);

    let mut frame = node(2, Some(1), &[]);
    frame.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 60.0,
        height: 40.0,
    };
    let layout = Arc::make_mut(&mut frame.source_style.layout);
    layout.overflow_x = nana_ui_core::OverflowSpec::Hidden;
    layout.overflow_y = nana_ui_core::OverflowSpec::Hidden;
    layout.border_radius = Some(8.0);
    style_mut(&mut frame).background = Some([1.0, 1.0, 1.0, 1.0]);
    frame.custom_render = Some(SceneGpuNode::custom_pass("test", "resource", 0));

    let mut scene = UiScene::new();
    scene.apply_delta([parent.clone(), frame.clone()], []);
    let clips = |scene: &UiScene, slot| {
        scene
            .primitives()
            .find(|primitive| primitive.node == id(2) && primitive.id.slot == slot)
            .expect("primitive")
            .clips
            .iter()
            .map(|clip| clip.corner_radius())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        clips(&scene, 0),
        vec![6.0],
        "own surface keeps only inherited parent clip"
    );
    assert_eq!(
        clips(&scene, 1),
        vec![6.0, 8.0],
        "own content keeps parent + own overflow clip"
    );

    // Without a parent clip, own surface has no overflow clip at all, while own
    // `clip-path` still clips both surface and content.
    frame.parent = None;
    let mut no_parent_scene = UiScene::new();
    no_parent_scene.apply_delta([frame.clone()], []);
    assert!(
        clips(&no_parent_scene, 0).is_empty(),
        "own surface must not be clipped by its own overflow"
    );
    assert_eq!(clips(&no_parent_scene, 1), vec![8.0], "own content");

    Arc::make_mut(&mut frame.source_style.layout)
        .paint
        .clip_path = Some(nana_ui_core::ClipPath::Inset(nana_ui_core::ClipInset {
        top: nana_ui_core::LengthSpec::Px(2.0),
        right: nana_ui_core::LengthSpec::Px(2.0),
        bottom: nana_ui_core::LengthSpec::Px(2.0),
        left: nana_ui_core::LengthSpec::Px(2.0),
        round: Some(nana_ui_core::LengthSpec::Px(4.0)),
    }));
    no_parent_scene.apply_delta([frame], []);
    assert_eq!(
        clips(&no_parent_scene, 0),
        vec![4.0],
        "own surface still keeps own clip-path"
    );
    assert_eq!(
        clips(&no_parent_scene, 1),
        vec![8.0, 4.0],
        "own content keeps own overflow + clip-path"
    );
}

#[test]
fn ancestor_clip_transform_and_opacity_are_composed() {
    let mut root = node(1, None, &[2]);
    root.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            overflow_x: nana_ui_core::OverflowSpec::Hidden,
            opacity: Some(0.5),
            transforms: nana_ui_core::TransformStyle {
                transform: Some(nana_ui_core::PaintTransform {
                    e: 4.0,
                    ..Default::default()
                }),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut child = node(2, Some(1), &[]);
    child.custom_render = Some(SceneGpuNode::custom_pass("test", "resource", 0));
    child.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            opacity: Some(0.5),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta([root, child], []);
    let custom = scene
        .primitives()
        .find(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Custom { .. }))
        .unwrap();
    assert_eq!(custom.opacity, 0.5);
    assert_eq!(
        scene.opacity_groups(id(2)).to_vec(),
        vec![OpacityGroup {
            node: id(1),
            opacity: 0.5,
            filter: ColorFilter::default(),
            mix_blend: MixBlendMode::Normal,
            inset_shadow: None,
            edge_fade: None,
            motion_streak: [0.0, 0.0],
            filter_motion_id: 0,
            opacity_motion_id: 0,
        }]
    );
    assert_eq!(custom.clips.len(), 1);
    assert_eq!(
        scene.draw_primitive(custom.id).expect("draw").transform.0[4],
        4.0
    );
}

#[test]
fn leaf_opacity_stays_on_the_primitive() {
    let mut leaf = node(1, None, &[]);
    leaf.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            opacity: Some(0.5),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta([leaf], []);
    let primitive = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .unwrap();
    assert_eq!(primitive.opacity, 0.5);
    assert!(scene.opacity_groups(id(1)).is_empty());
}

#[test]
fn opacity_group_keeps_high_z_child_contiguous() {
    let mut parent = node(1, None, &[2]);
    parent.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.0, 0.0, 1.0, 1.0])),
                ..Default::default()
            }
            .into(),
            opacity: Some(0.5),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut child = node(2, Some(1), &[]);
    child.z_index = 10;
    child.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut sibling = node(3, None, &[]);
    sibling.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.0, 1.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta([parent, child, sibling], []);
    let order = scene
        .primitives()
        .map(|primitive| primitive.node.get())
        .collect::<Vec<_>>();
    assert_eq!(
        order,
        vec![1, 2, 3],
        "translucent parent must isolate its high-z child from a later sibling"
    );
}

#[test]
fn losing_group_isolation_reorders_descendants_that_were_not_reextracted() {
    let solid = |color: [f32; 4], opacity: Option<f32>| ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb(color)),
                ..Default::default()
            }
            .into(),
            opacity,
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut parent = node(1, None, &[2]);
    parent.source_style = solid([0.0, 0.0, 1.0, 1.0], Some(0.5));
    let mut child = node(2, Some(1), &[]);
    child.z_index = 10;
    child.source_style = solid([1.0, 0.0, 0.0, 1.0], None);
    let mut sibling = node(3, None, &[]);
    sibling.source_style = solid([0.0, 1.0, 0.0, 1.0], None);
    let mut scene = UiScene::new();
    scene.apply_delta([parent.clone(), child, sibling.clone()], []);
    let order = |scene: &UiScene| {
        scene
            .primitives()
            .map(|primitive| primitive.node.get())
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&scene), vec![1, 2, 3]);

    // Paint-only update: the child keeps its place without being extracted.
    sibling.source_style = solid([0.0, 1.0, 1.0, 1.0], None);
    scene.apply_delta([sibling], []);
    assert_eq!(
        order(&scene),
        vec![1, 2, 3],
        "a color-only update must not disturb paint order"
    );

    // The parent stops isolating, so the high-z child escapes the group and
    // sorts after the later sibling even though it was not re-extracted.
    parent.source_style = solid([0.0, 0.0, 1.0, 1.0], None);
    scene.apply_delta([parent], []);
    assert_eq!(
        order(&scene),
        vec![1, 3, 2],
        "losing group isolation must reorder the retained descendant"
    );
}

#[test]
fn fading_a_group_that_stays_a_group_leaves_paint_order_alone() {
    let solid = |color: [f32; 4], opacity: Option<f32>| ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb(color)),
                ..Default::default()
            }
            .into(),
            opacity,
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut parent = node(1, None, &[2]);
    parent.source_style = solid([0.0, 0.0, 1.0, 1.0], Some(0.5));
    let mut child = node(2, Some(1), &[]);
    child.z_index = 10;
    child.source_style = solid([1.0, 0.0, 0.0, 1.0], None);
    let mut sibling = node(3, None, &[]);
    sibling.source_style = solid([0.0, 1.0, 0.0, 1.0], None);
    let mut scene = UiScene::new();
    scene.apply_delta([parent.clone(), child, sibling], []);
    let order = |scene: &UiScene| {
        scene
            .primitives()
            .map(|primitive| primitive.node.get())
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&scene), vec![1, 2, 3]);

    // A fade ticks the opacity every frame. The group is still a group at
    // every step, so nobody's key moved and re-sorting the whole scene would
    // be work for a result that is already there.
    parent.source_style = solid([0.0, 0.0, 1.0, 1.0], Some(0.4));
    let delta = scene.apply_delta([parent.clone()], []);
    assert!(
        !delta.order_changed,
        "a fade that stays translucent must not report an order change"
    );
    assert_eq!(order(&scene), vec![1, 2, 3]);

    // Reaching the end of the fade does stop the isolation, and that one does
    // move the retained child.
    parent.source_style = solid([0.0, 0.0, 1.0, 1.0], Some(1.0));
    let delta = scene.apply_delta([parent], []);
    assert!(
        delta.order_changed,
        "becoming opaque ends the group and must reorder"
    );
    assert_eq!(order(&scene), vec![1, 3, 2]);
}

#[test]
fn two_scenes_never_hand_out_the_same_revision() {
    // A painter serving several documents keys its resolved copies on
    // (node, slot) and the revision, and nothing in there says which scene the
    // primitive came from. Two scenes counting from zero would have it answer
    // one document's question with the other's glyphs.
    let labelled = |value: u64, text: &str| {
        let mut node = node(value, None, &[]);
        node.text = Some(TextContent { value: text.into() });
        node.source_style = ExtractedStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        node
    };
    let revisions = |scene: &UiScene| {
        scene
            .primitives()
            .map(|primitive| {
                scene
                    .draw_primitive(primitive.id)
                    .expect("primitive draws")
                    .revision
            })
            .collect::<Vec<_>>()
    };
    let mut first = UiScene::new();
    first.apply_delta([labelled(1, "one")], []);
    let mut second = UiScene::new();
    second.apply_delta([labelled(1, "two")], []);
    let (first, second) = (revisions(&first), revisions(&second));
    assert!(!first.is_empty() && !second.is_empty(), "both scenes paint");
    for revision in &first {
        assert!(
            !second.contains(revision),
            "revision {revision} names a primitive in two different scenes"
        );
    }
}

#[test]
fn a_rewritten_primitive_gets_a_new_revision_and_an_untouched_one_keeps_its() {
    // A painter that keeps its own resolved copy of a primitive — shaped
    // glyphs, say — keys it on this number. If it ever stayed put across a
    // rewrite, that painter would go on drawing the old thing.
    let labelled = |value: u64, text: &str| {
        let mut node = node(value, Some(1), &[]);
        node.text = Some(TextContent { value: text.into() });
        node.source_style = ExtractedStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        node
    };
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            node(1, None, &[2, 3]),
            labelled(2, "one"),
            labelled(3, "two"),
        ],
        [],
    );
    let revisions = |scene: &UiScene| {
        scene
            .primitives()
            .map(|primitive| {
                (
                    primitive.id,
                    scene
                        .draw_primitive(primitive.id)
                        .expect("primitive draws")
                        .revision,
                )
            })
            .collect::<Vec<_>>()
    };
    let before = revisions(&scene);

    // Same text, new extraction: the node is rebuilt, so its primitives are
    // written again and say so.
    scene.apply_delta([labelled(2, "one")], []);
    let after = revisions(&scene);
    assert_eq!(
        before.len(),
        after.len(),
        "the same primitives have to be there"
    );
    for ((id, before), (also_id, after)) in before.iter().zip(after.iter()) {
        assert_eq!(id, also_id, "same primitive, same place in order");
        if id.node == self::id(2) {
            assert_ne!(*before, *after, "{id:?}: a rewritten primitive moved on");
        } else {
            assert_eq!(*before, *after, "{id:?}: nobody touched this one");
        }
    }

    // And a text change, which is the one that matters.
    let changed = revisions(&scene);
    scene.apply_delta([labelled(2, "three")], []);
    for ((id, before), (_, after)) in changed.iter().zip(revisions(&scene).iter()) {
        if id.node == self::id(2) {
            assert_ne!(*before, *after, "{id:?}: new text, new revision");
        }
    }
}

#[test]
fn moving_one_subtree_leaves_the_culling_index_right_for_both() {
    // Two sibling panels of four rows each. One scrolls — which the index
    // answers by leaving a shift pending on the nodes covering that range —
    // and then the other is moved, which refreshes its own range through those
    // same nodes. The pending shift has to reach the still panel exactly once.
    let panel = |first: u64, x: f32, transform: Option<f32>, scroll: f32| {
        let rows: Vec<u64> = (first + 1..first + 5).collect();
        let mut panel = node(first, Some(1), &rows);
        panel.layout.x = x;
        panel.layout.width = 120.0;
        panel.scroll_offset.y = scroll;
        panel.source_style = ExtractedStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([0.0, 0.0, 1.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                overflow_y: nana_ui_core::OverflowSpec::Scroll,
                transforms: nana_ui_core::TransformStyle {
                    transform: transform.map(|dx| nana_ui_core::PaintTransform {
                        e: dx,
                        ..nana_ui_core::PaintTransform::default()
                    }),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut nodes = vec![panel];
        for (index, row) in rows.into_iter().enumerate() {
            let mut row = node(row, Some(first), &[]);
            row.layout.x = x;
            row.layout.y = index as f32 * 20.0;
            row.layout.width = 120.0;
            row.layout.height = 18.0;
            row.source_style = ExtractedStyle {
                layout: Arc::new(nana_ui_core::LayoutStyle {
                    paint_colors: nana_ui_core::PaintColorSlots {
                        background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                        ..Default::default()
                    }
                    .into(),
                    ..Default::default()
                }),
                ..Default::default()
            };
            nodes.push(row);
        }
        nodes
    };
    let tree = |dx: f32, scroll: f32| {
        let mut nodes = vec![node(1, None, &[2, 10])];
        nodes.extend(panel(2, 0.0, Some(dx), 0.0));
        nodes.extend(panel(10, 400.0, None, scroll));
        nodes
    };
    let viewports = [0.0, 150.0, 300.0, 450.0].map(|x| SceneRect {
        x,
        y: 0.0,
        width: 150.0,
        height: 80.0,
    });

    let mut animated = UiScene::new();
    animated.apply_delta(tree(0.0, 0.0), []);
    for viewport in viewports {
        animated.visible_operations(viewport).expect("index builds");
    }

    let mut scroll = 0.0;
    for dx in [120.0, 260.0, 380.0] {
        // Both panels scroll first — which leaves the shift pending on the
        // nodes covering their rows — and only then does one of them move, so
        // the refresh walks into a range that still owes a translation.
        scroll += 17.0;
        let scrolled = tree(dx, scroll)
            .into_iter()
            .filter(|n| n.id == id(2) || n.id == id(10))
            .map(|mut n| {
                n.scroll_offset.y = scroll;
                n
            })
            .collect::<Vec<_>>();
        animated.apply_delta(scrolled, []);
        let moving = tree(dx, scroll)
            .into_iter()
            .find(|n| n.id == id(2))
            .map(|mut n| {
                n.scroll_offset.y = scroll;
                n
            });
        animated.apply_delta(moving, []);

        let mut fresh = UiScene::new();
        fresh.apply_delta(
            tree(dx, scroll).into_iter().map(|mut n| {
                if n.id == id(2) {
                    n.scroll_offset.y = scroll;
                }
                n
            }),
            [],
        );
        for viewport in viewports {
            assert_eq!(
                animated.visible_operations(viewport).unwrap(),
                fresh.visible_operations(viewport).unwrap(),
                "dx {dx} scroll {scroll} viewport {viewport:?}: refreshing one subtree \
                 must answer what a rebuilt index would"
            );
        }
    }
}

#[test]
fn a_subtree_that_was_not_re_extracted_draws_where_rebuilding_it_would() {
    // What the runtime schedules for a container's transform animation: the
    // container is extracted again, its descendants are not. They keep the
    // primitives they were built under, and `draw_primitive` re-projects them.
    // Everything those primitives inherit has to survive that: the clip the
    // container imposes, a scroll offset below it, a descendant's own
    // transform, and an opacity group in between.
    let turned = |angle: f32| {
        let (sin, cos) = angle.sin_cos();
        nana_ui_core::PaintTransform {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            ..nana_ui_core::PaintTransform::default()
        }
    };
    let tree = |angle: f32| {
        let mut root = node(1, None, &[2]);
        root.source_style = ExtractedStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([0.0, 0.0, 1.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                overflow_x: nana_ui_core::OverflowSpec::Hidden,
                overflow_y: nana_ui_core::OverflowSpec::Hidden,
                transforms: nana_ui_core::TransformStyle {
                    transform: Some(turned(angle)),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut scroller = node(2, Some(1), &[3]);
        scroller.source_style = ExtractedStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([0.0, 1.0, 0.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                overflow_y: nana_ui_core::OverflowSpec::Scroll,
                opacity: Some(0.4),
                ..Default::default()
            }),
            ..Default::default()
        };
        scroller.scroll_offset.y = 37.0;
        let mut inner = node(3, Some(2), &[4]);
        inner.source_style = ExtractedStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([1.0, 1.0, 0.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                transforms: nana_ui_core::TransformStyle {
                    transform: Some(turned(0.2)),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut leaf = node(4, Some(3), &[]);
        leaf.source_style = ExtractedStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        [root, scroller, inner, leaf]
    };

    let [root, scroller, inner, leaf] = tree(0.3);
    let mut animated = UiScene::new();
    animated.apply_delta([root, scroller, inner, leaf], []);
    // Materialize the retained visibility index before changing only the
    // ancestor. The retained and fresh reprojection paths then differ by a
    // few harmless float ULPs, which must not trip the debug audit.
    let _ = animated
        .visible_operations(SceneRect {
            x: -1_000.0,
            y: -1_000.0,
            width: 2_000.0,
            height: 2_000.0,
        })
        .expect("initial visibility index");
    let [turned_root, _, _, _] = tree(0.9);
    animated.apply_delta([turned_root], []);

    let mut rebuilt = UiScene::new();
    rebuilt.apply_delta(tree(0.9), []);

    let drawn = |scene: &UiScene| {
        scene
            .primitives()
            .map(|primitive| {
                let draw = scene.draw_primitive(primitive.id).expect("primitive draws");
                let clips = draw
                    .clips
                    .iter()
                    .map(|clip| (clip.bounds, clip.transform.0, clip.corner_radius()))
                    .collect::<Vec<_>>();
                (primitive.id, draw.transform.0, clips, draw.paint_opacity)
            })
            .collect::<Vec<_>>()
    };
    let animated = drawn(&animated);
    let rebuilt = drawn(&rebuilt);
    assert_eq!(
        animated.len(),
        rebuilt.len(),
        "the same primitives have to be there"
    );
    // Re-projection composes with one inverse where a rebuild multiplies the
    // chain out again, so the two agree to float rounding rather than to the
    // bit. The error does not accumulate: every frame derives its delta from
    // the same recorded base.
    let close = |a: f32, b: f32| (a - b).abs() <= 1e-4 * b.abs().max(1.0);
    for (animated, rebuilt) in animated.iter().zip(rebuilt.iter()) {
        assert_eq!(animated.0, rebuilt.0, "same primitive, same place in order");
        assert_eq!(animated.3, rebuilt.3, "{:?}: opacity", animated.0);
        assert!(
            animated
                .1
                .iter()
                .zip(rebuilt.1.iter())
                .all(|(a, b)| close(*a, *b)),
            "{:?}: transform {:?} against {:?}",
            animated.0,
            animated.1,
            rebuilt.1
        );
        assert_eq!(
            animated.2.len(),
            rebuilt.2.len(),
            "{:?}: same number of clips",
            animated.0
        );
        for (animated_clip, rebuilt_clip) in animated.2.iter().zip(rebuilt.2.iter()) {
            assert_eq!(
                animated_clip.0, rebuilt_clip.0,
                "{:?}: clip bounds",
                animated.0
            );
            assert!(
                animated_clip
                    .1
                    .iter()
                    .zip(rebuilt_clip.1.iter())
                    .all(|(a, b)| close(*a, *b)),
                "{:?}: clip transform {:?} against {:?}",
                animated.0,
                animated_clip.1,
                rebuilt_clip.1
            );
        }
    }
}

#[test]
fn a_fade_that_keeps_the_group_leaves_the_descendants_primitives_alone() {
    let solid = |color: [f32; 4], opacity: Option<f32>| ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb(color)),
                ..Default::default()
            }
            .into(),
            opacity,
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut parent = node(1, None, &[2]);
    parent.source_style = solid([0.0, 0.0, 1.0, 1.0], Some(0.5));
    let mut child = node(2, Some(1), &[]);
    child.source_style = solid([1.0, 0.0, 0.0, 1.0], None);

    let mut scene = UiScene::new();
    scene.apply_delta([parent.clone(), child], []);
    let painted = |scene: &UiScene| {
        let primitive = scene
            .primitives()
            .find(|primitive| primitive.node == id(2))
            .expect("the child paints")
            .clone();
        let group = scene.opacity_groups(id(2))[0].opacity;
        (primitive, group)
    };
    let (before, group) = painted(&scene);
    assert_eq!(group, 0.5);

    // The container is still a group at 0.37, so the number that reaches the
    // child is still 1.0 and nothing it paints has moved. The new opacity is
    // the group's, applied once where the subtree composites.
    parent.source_style = solid([0.0, 0.0, 1.0, 1.0], Some(0.37));
    scene.apply_delta([parent], []);
    let (after, group) = painted(&scene);
    assert_eq!(group, 0.37, "the group carries the fade");
    assert_eq!(
        after, before,
        "and the descendant's primitive is the one it already had"
    );
}

#[test]
fn a_faded_out_ancestor_that_comes_back_repaints_the_descendants_it_hid() {
    let solid = |color: [f32; 4], opacity: Option<f32>| ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb(color)),
                ..Default::default()
            }
            .into(),
            opacity,
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut parent = node(1, None, &[2]);
    parent.source_style = solid([0.0, 0.0, 1.0, 1.0], Some(0.0));
    let mut child = node(2, Some(1), &[]);
    child.source_style = solid([1.0, 0.0, 0.0, 1.0], None);

    let mut scene = UiScene::new();
    scene.apply_delta([parent.clone(), child], []);
    let child_opacity = |scene: &UiScene| {
        scene
            .primitives()
            .find(|primitive| primitive.node == id(2))
            .map(|primitive| primitive.opacity)
    };
    assert_eq!(
        child_opacity(&scene),
        None,
        "a fully transparent ancestor is not a group: the child inherits the zero and paints nothing"
    );

    // Coming back makes the ancestor a group again, and a group's opacity
    // composites once instead of reaching descendants. That number is the one
    // thing a descendant bakes into its primitive rather than re-deriving at
    // draw time, so the child has to be rebuilt — and it is not re-extracted
    // here, only the parent is.
    parent.source_style = solid([0.0, 0.0, 1.0, 1.0], Some(0.5));
    scene.apply_delta([parent], []);
    assert_eq!(
        child_opacity(&scene),
        Some(1.0),
        "the group isolates its opacity again, so the child paints at full"
    );
}

#[test]
fn positioned_z_index_keeps_high_z_child_contiguous() {
    let mut parent = node(1, None, &[2]);
    parent.z_index = 0;
    parent.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.0, 0.0, 1.0, 1.0])),
                ..Default::default()
            }
            .into(),
            position: nana_ui_core::PositionSpec::Relative,
            z_index: Some(0),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut child = node(2, Some(1), &[]);
    child.z_index = 10;
    child.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            z_index: Some(10),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut sibling = node(3, None, &[]);
    sibling.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.0, 1.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta([parent, child, sibling], []);
    let order = scene
        .primitives()
        .map(|primitive| primitive.node.get())
        .collect::<Vec<_>>();
    assert_eq!(
        order,
        vec![1, 2, 3],
        "positioned z-index parent must isolate its high-z child from a later sibling"
    );
}

#[test]
fn isolation_keeps_high_z_child_contiguous() {
    let mut parent = node(1, None, &[2]);
    parent.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.0, 0.0, 1.0, 1.0])),
                ..Default::default()
            }
            .into(),
            isolation: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut child = node(2, Some(1), &[]);
    child.z_index = 10;
    child.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut sibling = node(3, None, &[]);
    sibling.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.0, 1.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta([parent.clone(), child, sibling.clone()], []);
    let order = |scene: &UiScene| {
        scene
            .primitives()
            .map(|primitive| primitive.node.get())
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&scene), vec![1, 2, 3]);

    parent.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.0, 0.0, 1.0, 1.0])),
                ..Default::default()
            }
            .into(),
            isolation: false,
            ..Default::default()
        }),
        ..Default::default()
    };
    scene.apply_delta([parent], []);
    assert_eq!(
        order(&scene),
        vec![1, 3, 2],
        "losing isolation must reorder the retained high-z descendant"
    );
}

#[test]
fn fixed_overlay_paints_above_later_siblings_of_an_isolating_parent() {
    let mut parent = node(1, None, &[2]);
    parent.z_index = 0;
    parent.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.0, 0.0, 1.0, 1.0])),
                ..Default::default()
            }
            .into(),
            position: nana_ui_core::PositionSpec::Relative,
            z_index: Some(0),
            isolation: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut overlay = node(2, Some(1), &[]);
    overlay.z_index = 1_000;
    overlay.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            position: nana_ui_core::PositionSpec::Fixed,
            z_index: Some(1_000),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut sibling = node(3, None, &[]);
    sibling.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.0, 1.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta([parent, overlay, sibling], []);
    let order = scene
        .primitives()
        .map(|primitive| primitive.node.get())
        .collect::<Vec<_>>();
    assert_eq!(
        order,
        vec![1, 3, 2],
        "a position:fixed menu surface must paint above later siblings of its isolating parent"
    );
}

#[test]
fn text_primitive_preserves_content_box_and_paint_semantics() {
    let mut text = node(1, None, &[]);
    text.text = Some(TextContent {
        value: "Build".into(),
    });
    text.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            padding_top: Some(nana_ui_core::LengthSpec::Px(2.0)),
            padding_right: Some(nana_ui_core::LengthSpec::Px(8.0)),
            padding_bottom: Some(nana_ui_core::LengthSpec::Px(4.0)),
            padding_left: Some(nana_ui_core::LengthSpec::Px(10.0)),
            border_width: Some(1.0),
            white_space: nana_ui_core::WhiteSpaceSpec::Nowrap,
            text_overflow_ellipsis: true,
            ..Default::default()
        }),
        text_horizontal_alignment: TextHorizontalAlignment::Center,
        text_vertical_alignment: TextVerticalAlignment::Center,
        ..Default::default()
    };
    style_mut(&mut text).line_height = Some(LineHeightSpec::Absolute(18.0));
    style_mut(&mut text).paint_colors.color = Some(nana_ui_core::PaintColor::Oklch {
        l: 0.65,
        c: 0.12,
        h: Some(35.0),
        alpha: 0.9,
    });

    let mut scene = UiScene::new();
    scene.apply_delta([text], []);
    let primitive = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 2,
        })
        .unwrap();
    assert_eq!(
        primitive.bounds,
        SceneRect {
            x: 11.0,
            y: 3.0,
            width: 80.0,
            height: 72.0,
        }
    );
    assert!(matches!(
        primitive.kind,
        ScenePrimitiveKind::Text {
            vertical_alignment: TextVerticalAlignment::Center,
            color: Some(nana_ui_core::PaintColor::Oklch { .. }),
            fallback: Some(ref fb),
            ..
        } if fb.line_height == Some(LineHeightSpec::Absolute(18.0))
            && !fb.wrap
            && fb.ellipsis
            && fb.horizontal_alignment == TextHorizontalAlignment::Center
    ));
}

/// A node can carry both a custom-rendered backdrop and a text selection, and
/// `insert_primitive` keys on the slot: sharing one would silently drop
/// whichever came second.
#[test]
fn a_custom_render_node_keeps_its_paint_while_text_is_selected() {
    let mut text = node(1, None, &[]);
    text.text = Some(TextContent {
        value: "Hello".into(),
    });
    style_mut(&mut text).color = Some([1.0, 1.0, 1.0, 1.0]);
    text.custom_render = Some(SceneGpuNode::HostTexture(HostTextureNode::new("preview")));

    let mut scene = UiScene::new();
    scene.apply_delta([text.clone()], []);
    let custom_id = PrimitiveId {
        node: id(1),
        slot: 1,
    };
    assert!(
        matches!(
            scene.primitive(custom_id).map(|primitive| &primitive.kind),
            Some(ScenePrimitiveKind::HostTexture { .. })
        ),
        "custom render paints before any selection exists"
    );

    text.document_text_selection = vec![LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 40.0,
        height: 16.0,
    }];
    text.document_text_selection_color = [1.0, 0.0, 0.0, 1.0];
    scene.apply_delta([text], []);

    assert!(
        matches!(
            scene.primitive(custom_id).map(|primitive| &primitive.kind),
            Some(ScenePrimitiveKind::HostTexture { .. })
        ),
        "selecting text must not blank the custom-painted content"
    );
    let fill_id = PrimitiveId {
        node: id(1),
        slot: collection_slot(DOCUMENT_TEXT_SELECTION, DOCUMENT_SELECTION_INDEX),
    };
    assert!(
        matches!(
            scene.primitive(fill_id).map(|primitive| &primitive.kind),
            Some(ScenePrimitiveKind::QuadBatch { .. })
        ),
        "and the selection is still drawn"
    );
    let order = scene
        .primitives()
        .map(|primitive| primitive.id)
        .collect::<Vec<_>>();
    let custom_at = order.iter().position(|id| *id == custom_id);
    let fill_at = order.iter().position(|id| *id == fill_id);
    assert!(
        custom_at
            .zip(fill_at)
            .is_some_and(|(custom, fill)| custom < fill),
        "the selection paints over the custom content, under the glyphs"
    );
}

#[test]
fn document_selection_fill_paints_under_glyphs() {
    let mut text = node(1, None, &[]);
    text.text = Some(TextContent {
        value: "Hello".into(),
    });
    style_mut(&mut text).color = Some([1.0, 1.0, 1.0, 1.0]);
    style_mut(&mut text).paint_colors.selection_background =
        Some(nana_ui_core::PaintColor::Oklch {
            l: 0.7,
            c: 0.15,
            h: Some(210.0),
            alpha: 0.8,
        });
    text.document_text_selection = vec![LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 40.0,
        height: 16.0,
    }];
    text.document_text_selection_color = [1.0, 0.0, 0.0, 1.0];

    let mut scene = UiScene::new();
    scene.apply_delta([text], []);
    let fill_id = PrimitiveId {
        node: id(1),
        slot: collection_slot(DOCUMENT_TEXT_SELECTION, DOCUMENT_SELECTION_INDEX),
    };
    let glyph_id = PrimitiveId {
        node: id(1),
        slot: 2,
    };
    assert!(
        matches!(
            scene.primitive(fill_id).map(|primitive| &primitive.kind),
            Some(ScenePrimitiveKind::QuadBatch {
                background: Some(nana_ui_core::PaintColor::Oklch { .. }),
                ..
            })
        ),
        "author ::selection background must remain a fill behind the text run"
    );
    assert!(
        matches!(
            scene.primitive(glyph_id).map(|primitive| &primitive.kind),
            Some(ScenePrimitiveKind::Text { content, .. }) if content == "Hello"
        ),
        "glyph run stays on slot 2"
    );
    assert!(
        primitive_paint_layer(fill_id.slot) < primitive_paint_layer(glyph_id.slot),
        "selection fill must paint under the glyph run"
    );
    let order = scene
        .primitives()
        .map(|primitive| primitive.id)
        .collect::<Vec<_>>();
    let fill_at = order.iter().position(|id| *id == fill_id);
    let glyphs_at = order.iter().position(|id| *id == glyph_id);
    assert!(
        fill_at
            .zip(glyphs_at)
            .is_some_and(|(fill, glyphs)| fill < glyphs),
        "opaque ::selection fill must paint before glyphs, order={order:?}"
    );
}

#[test]
fn feedback_geometry_emits_semantic_quad_text_and_icon_primitives() {
    let widget_text = |content: &str, y: f32, size: f32, weight: Option<u16>| {
        nana_ui_scene_ir::WidgetPaintOp::Text(nana_ui_scene_ir::WidgetText {
            bounds: LayoutBox {
                x: 16.0,
                y,
                width: 80.0,
                height: 16.0,
            },
            content: content.into(),
            color: None,
            font_size: size,
            font_weight: weight,
            horizontal_alignment: TextHorizontalAlignment::Start,
            vertical_alignment: TextVerticalAlignment::Top,
            ellipsis: false,
            wrap: false,
            max_lines: None,
            italic: None,
            underline: None,
            line_through: None,
            spans: nana_ui_scene_ir::WidgetTextSpans::None,
            preserve_lines: None,
            line_height: None,
            tabular_nums: false,
            ..Default::default()
        })
    };
    let mut badge = node(1, None, &[]);
    badge.source_style.layout = Arc::new(nana_ui_core::LayoutStyle {
        paint_colors: nana_ui_core::PaintColorSlots {
            background: Some(nana_ui_core::PaintColor::srgb([0.1, 0.2, 0.3, 1.0])),
            ..Default::default()
        }
        .into(),
        ..Default::default()
    });
    let mut badge_paint = nana_ui_scene_ir::WidgetPaintOutput {
        root_surface: Some(nana_ui_scene_ir::WidgetRootSurface {
            background: Some(Some([0.1, 0.8, 0.4, 0.12].into())),
            ..Default::default()
        }),
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    badge_paint.push(2, widget_text("Online", 0.0, 11.0, Some(500)));
    badge_paint.push(
        3,
        nana_ui_scene_ir::WidgetPaintOp::Quad(nana_ui_scene_ir::WidgetQuad {
            rect: LayoutBox {
                x: 8.0,
                y: 8.0,
                width: 3.0,
                height: 3.0,
            },
            fill: Some([0.1, 0.8, 0.4, 1.0].into()),
            corner_radius: [1.5; 4],
            ..Default::default()
        }),
    );
    badge.widget_paint = Some(Arc::new(badge_paint));

    let mut validation = node(2, None, &[]);
    let mut validation_paint = nana_ui_scene_ir::WidgetPaintOutput {
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    validation_paint.push(2, widget_text("Required", 0.0, 11.0, None));
    validation_paint.push(
        3,
        nana_ui_scene_ir::WidgetPaintOp::Quad(nana_ui_scene_ir::WidgetQuad {
            rect: LayoutBox {
                x: 4.0,
                y: 7.0,
                width: 5.0,
                height: 5.0,
            },
            border: Some(([0.9, 0.2, 0.2, 1.0].into(), 1.0)),
            corner_radius: [2.5; 4],
            ..Default::default()
        }),
    );
    validation.widget_paint = Some(Arc::new(validation_paint));

    let mut empty = node(3, None, &[]);
    let empty_clip = LayoutBox {
        x: 16.0,
        y: 24.0,
        width: 68.0,
        height: 52.0,
    };
    let mut empty_paint = nana_ui_scene_ir::WidgetPaintOutput {
        root_paint: nana_ui_scene_ir::RootSurfacePaint::CssOnly,
        role: nana_ui_scene_ir::VisualRole::CLIPS_DESCENDANTS,
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    empty_paint.push_tagged(
        nana_ui_scene_ir::WidgetTaggedOp::new(
            2,
            nana_ui_scene_ir::WidgetPaintOp::Text(nana_ui_scene_ir::WidgetText {
                wrap: true,
                vertical_alignment: nana_ui_scene_ir::TextVerticalAlignment::Top,
                line_height: Some(None),
                ..match widget_text("No files", 26.0, 13.0, Some(600)) {
                    nana_ui_scene_ir::WidgetPaintOp::Text(text) => text,
                    _ => unreachable!(),
                }
            }),
        )
        .with_extra_clip(empty_clip),
    );
    empty_paint.push_tagged(
        nana_ui_scene_ir::WidgetTaggedOp::new(
            3,
            nana_ui_scene_ir::WidgetPaintOp::Icon(nana_ui_scene_ir::WidgetIcon {
                bounds: LayoutBox {
                    x: 40.0,
                    y: 2.0,
                    width: 22.0,
                    height: 22.0,
                },
                glyph: nana_ui_scene_ir::WidgetGlyph::Icon(test_icon_folder()),
                color: Some([0.5, 0.5, 0.5, 1.0].into()),
                align_to_adjacent_text: false,
            }),
        )
        .with_extra_clip(empty_clip),
    );
    empty_paint.push_tagged(
        nana_ui_scene_ir::WidgetTaggedOp::new(
            4,
            nana_ui_scene_ir::WidgetPaintOp::Text(nana_ui_scene_ir::WidgetText {
                wrap: true,
                vertical_alignment: nana_ui_scene_ir::TextVerticalAlignment::Top,
                line_height: Some(None),
                ..match widget_text("Create one", 46.0, 12.0, None) {
                    nana_ui_scene_ir::WidgetPaintOp::Text(text) => text,
                    _ => unreachable!(),
                }
            }),
        )
        .with_extra_clip(empty_clip),
    );
    empty.widget_paint = Some(Arc::new(empty_paint));

    let mut labeled = node(4, None, &[]);
    let mut labeled_paint = nana_ui_scene_ir::WidgetPaintOutput {
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    labeled_paint.push(2, widget_text("Revision", 0.0, 11.0, None));
    labeled_paint.push(3, widget_text("42", 14.0, 12.0, Some(600)));
    labeled.widget_paint = Some(Arc::new(labeled_paint));

    let mut compact_empty = node(5, None, &[]);
    let compact_clip = LayoutBox {
        x: 6.0,
        y: 8.0,
        width: 88.0,
        height: 84.0,
    };
    let mut compact_paint = nana_ui_scene_ir::WidgetPaintOutput {
        root_paint: nana_ui_scene_ir::RootSurfacePaint::CssOnly,
        role: nana_ui_scene_ir::VisualRole::CLIPS_DESCENDANTS,
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    compact_paint.push_tagged(
        nana_ui_scene_ir::WidgetTaggedOp::new(
            2,
            nana_ui_scene_ir::WidgetPaintOp::Text(nana_ui_scene_ir::WidgetText {
                wrap: true,
                vertical_alignment: nana_ui_scene_ir::TextVerticalAlignment::Top,
                line_height: Some(None),
                ..match widget_text("空状态", 2.0, 12.0, Some(600)) {
                    nana_ui_scene_ir::WidgetPaintOp::Text(text) => text,
                    _ => unreachable!(),
                }
            }),
        )
        .with_extra_clip(compact_clip),
    );
    compact_empty.widget_paint = Some(Arc::new(compact_paint));

    let mut scene = UiScene::new();
    scene.apply_delta([badge, validation, empty, labeled, compact_empty], []);
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 0
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Quad {
            background: Some(nana_ui_core::PaintColor::Srgb {
                rgba: [_, _, _, 0.12]
            }),
            ..
        }
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 3
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Quad {
            background: Some(_),
            border_width: 0.0,
            ..
        }
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(2),
                slot: 3
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Quad {
            background: None,
            border_width: 1.0,
            ..
        }
    ));
    assert_eq!(
        primitive_icon(
            &scene
                .primitive(PrimitiveId {
                    node: id(3),
                    slot: 3
                })
                .unwrap()
                .kind
        ),
        Some(test_icon_folder())
    );
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(3),
                slot: 4
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text {
            fallback: Some(ref fb),
            ..
        } if fb.size == 12.0
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(3),
                slot: 2
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text {
            vertical_alignment: TextVerticalAlignment::Top,
            fallback: Some(ref fb),
            ..
        } if fb.wrap && fb.horizontal_alignment == TextHorizontalAlignment::Start
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(5),
                slot: 2
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text {
            vertical_alignment: TextVerticalAlignment::Top,
            fallback: Some(ref fb),
            ..
        } if fb.wrap && fb.horizontal_alignment == TextHorizontalAlignment::Start
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(4),
                slot: 2
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text {
            fallback: Some(ref fb),
            ..
        } if fb.size == type_scale::HINT && fb.weight.is_none()
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(4),
                slot: 3
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text {
            fallback: Some(ref fb),
            ..
        } if fb.size == 12.0 && fb.weight == Some(600)
    ));
}

#[test]
fn labeled_value_and_card_text_primitives_enable_ellipsis() {
    // 长文本区域(label/value/标题)必须开启省略截断,否则 Start/End 对齐
    // 的溢出会盖过属性行对侧内容(如完整文件路径)。
    let long_path: Arc<str> = Arc::from("/Users/dev/workspace/very-long-project/assets/textures");

    let mut labeled = node(1, None, &[]);
    let mut labeled_paint = nana_ui_scene_ir::WidgetPaintOutput {
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    let widget_region =
        |content: Arc<str>, y: f32, horizontal_alignment: TextHorizontalAlignment| {
            nana_ui_scene_ir::WidgetPaintOp::Text(nana_ui_scene_ir::WidgetText {
                bounds: LayoutBox {
                    x: 12.0,
                    y,
                    width: 96.0,
                    height: 16.0,
                },
                content: content.into(),
                color: None,
                font_size: 12.0,
                font_weight: None,
                horizontal_alignment,
                vertical_alignment: TextVerticalAlignment::Top,
                ellipsis: true,
                wrap: false,
                max_lines: None,
                italic: None,
                underline: None,
                line_through: None,
                spans: nana_ui_scene_ir::WidgetTextSpans::None,
                preserve_lines: None,
                line_height: None,
                tabular_nums: false,
                ..Default::default()
            })
        };
    labeled_paint.push(
        2,
        widget_region(Arc::from("Source"), 0.0, TextHorizontalAlignment::Start),
    );
    labeled_paint.push(
        3,
        widget_region(long_path.clone(), 14.0, TextHorizontalAlignment::End),
    );
    labeled.widget_paint = Some(Arc::new(labeled_paint));

    let mut card = node(2, None, &[]);
    let mut card_paint = nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::TITLE_TEXT,
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    card_paint.push_tagged(styled_node_text(
        2,
        nana_ui_scene_ir::WidgetText {
            bounds: LayoutBox {
                x: 10.0,
                y: 8.0,
                width: 60.0,
                height: 18.0,
            },
            content: nana_ui_scene_ir::TextValue::from("渲染管线 / Render Pipeline Settings"),
            color: None,
            font_size: 13.0,
            font_weight: Some(600),
            horizontal_alignment: TextHorizontalAlignment::Start,
            vertical_alignment: TextVerticalAlignment::Center,
            ellipsis: true,
            wrap: false,
            max_lines: Some(1),
            italic: None,
            underline: None,
            line_through: None,
            preserve_lines: Some(false),
            line_height: Some(Some(nana_ui_core::LineHeightSpec::Absolute(18.0))),
            tabular_nums: false,
            ..Default::default()
        },
        nana_ui_scene_ir::NodeTextAdopt::Always,
        nana_ui_scene_ir::NodeTextClip::OnOverflow,
        None,
    ));
    card.widget_paint = Some(Arc::new(card_paint));

    let mut scene = UiScene::new();
    scene.apply_delta([labeled, card], []);
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 2
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text {
            fallback: Some(ref fb),
            ..
        } if fb.ellipsis && fb.horizontal_alignment == TextHorizontalAlignment::Start
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 3
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text {
            fallback: Some(ref fb),
            ..
        } if fb.ellipsis && fb.horizontal_alignment == TextHorizontalAlignment::End
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(2),
                slot: 2
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text {
            fallback: Some(ref fb),
            ..
        } if fb.ellipsis
    ));
}

#[test]
fn action_menu_item_label_and_hint_text_primitives_enable_ellipsis() {
    let text = |content: &'static str, x, width, align| {
        nana_ui_scene_ir::WidgetPaintOp::Text(nana_ui_scene_ir::WidgetText {
            bounds: LayoutBox {
                x,
                y: 4.0,
                width,
                height: 18.0,
            },
            content: nana_ui_scene_ir::TextValue::from(content),
            color: None,
            font_size: 13.0,
            font_weight: None,
            horizontal_alignment: align,
            vertical_alignment: TextVerticalAlignment::Center,
            ellipsis: true,
            ..Default::default()
        })
    };

    let mut item = node(1, None, &[]);
    let mut paint = nana_ui_scene_ir::WidgetPaintOutput {
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    paint.push(
        3,
        nana_ui_scene_ir::WidgetPaintOp::Icon(nana_ui_scene_ir::WidgetIcon {
            bounds: LayoutBox {
                x: 8.0,
                y: 6.0,
                width: 16.0,
                height: 16.0,
            },
            glyph: nana_ui_scene_ir::WidgetGlyph::Icon(test_icon_folder()),
            color: Some([0.8, 0.8, 0.8, 1.0].into()),
            align_to_adjacent_text: false,
        }),
    );
    paint.push(
        2,
        text(
            "/Users/dev/very-long-project-folder-name",
            32.0,
            100.0,
            TextHorizontalAlignment::Start,
        ),
    );
    paint.push(
        4,
        text(
            "/Users/dev/very-long-project-folder-name",
            132.0,
            60.0,
            TextHorizontalAlignment::End,
        ),
    );
    item.widget_paint = Some(Arc::new(paint));

    let mut scene = UiScene::new();
    scene.apply_delta([item], []);
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 2
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text {
            fallback: Some(ref fb),
            ..
        } if fb.ellipsis && fb.horizontal_alignment == TextHorizontalAlignment::Start
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 4
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text {
            fallback: Some(ref fb),
            ..
        } if fb.ellipsis && fb.horizontal_alignment == TextHorizontalAlignment::End
    ));
}

#[test]
fn confirm_action_scene_restores_label_after_busy_spinner_clears() {
    let mut action = node(51, None, &[]);
    let label_op = |bounds| {
        nana_ui_scene_ir::WidgetPaintOp::Text(nana_ui_scene_ir::WidgetText {
            bounds,
            content: nana_ui_scene_ir::TextValue::from("Delete"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: Some(500),
            horizontal_alignment: TextHorizontalAlignment::Center,
            vertical_alignment: nana_ui_scene_ir::TextVerticalAlignment::Center,
            ellipsis: true,
            wrap: false,
            max_lines: None,
            italic: None,
            underline: None,
            line_through: None,
            preserve_lines: None,
            line_height: None,
            tabular_nums: false,
            ..Default::default()
        })
    };
    let label_bounds = LayoutBox {
        x: 10.0,
        y: 10.0,
        width: 80.0,
        height: 24.0,
    };
    let mut busy_paint = nana_ui_scene_ir::WidgetPaintOutput {
        root_surface: Some(nana_ui_scene_ir::WidgetRootSurface {
            background: Some(Some([0.8, 0.1, 0.1, 1.0].into())),
            border_color: Some(None),
            border_width: Some(0.0),
            ..Default::default()
        }),
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    busy_paint.push(2, label_op(label_bounds));
    busy_paint.push(
        3,
        nana_ui_scene_ir::WidgetPaintOp::Icon(nana_ui_scene_ir::WidgetIcon {
            bounds: LayoutBox {
                x: 42.0,
                y: 14.0,
                width: 16.0,
                height: 16.0,
            },
            glyph: nana_ui_scene_ir::WidgetGlyph::Spinner { phase: 4 },
            color: None,
            align_to_adjacent_text: false,
        }),
    );
    action.widget_paint = Some(Arc::new(busy_paint));
    let mut scene = UiScene::new();
    scene.apply_delta([action.clone()], []);
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(51),
                slot: 3
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Spinner { .. }
    ));

    let mut restored_paint = nana_ui_scene_ir::WidgetPaintOutput {
        root_surface: Some(nana_ui_scene_ir::WidgetRootSurface {
            background: Some(Some([0.2, 0.4, 0.8, 1.0].into())),
            border_color: Some(None),
            border_width: Some(0.0),
            ..Default::default()
        }),
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    restored_paint.push(2, label_op(label_bounds));
    action.widget_paint = Some(Arc::new(restored_paint));
    scene.apply_delta([action], []);
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(51),
                slot: 3
            })
            .is_none()
    );
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(51),
                slot: 2
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text { ref content, .. } if content == "Delete"
    ));
}

#[test]
fn empty_state_separates_intrinsic_clip_from_focused_action_root_clip() {
    let content_clip = LayoutBox {
        x: 8.0,
        y: 9.0,
        width: 1.0,
        height: 2.0,
    };
    let mut empty = node(10, None, &[11]);
    let mut empty_paint = nana_ui_scene_ir::WidgetPaintOutput {
        root_paint: nana_ui_scene_ir::RootSurfacePaint::CssOnly,
        role: nana_ui_scene_ir::VisualRole::CLIPS_DESCENDANTS,
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    empty_paint.push_tagged(
        nana_ui_scene_ir::WidgetTaggedOp::new(
            2,
            nana_ui_scene_ir::WidgetPaintOp::Text(nana_ui_scene_ir::WidgetText {
                bounds: LayoutBox {
                    x: 0.0,
                    y: 22.0,
                    width: 40.0,
                    height: 30.0,
                },
                content: nana_ui_scene_ir::TextValue::from("Title"),
                color: Some([1.0; 4].into()),
                font_size: 13.0,
                font_weight: Some(600),
                horizontal_alignment: nana_ui_scene_ir::TextHorizontalAlignment::Start,
                vertical_alignment: nana_ui_scene_ir::TextVerticalAlignment::Top,
                ellipsis: false,
                wrap: true,
                max_lines: None,
                italic: None,
                underline: None,
                line_through: None,
                preserve_lines: None,
                line_height: Some(None),
                tabular_nums: false,
                ..Default::default()
            }),
        )
        .with_extra_clip(content_clip),
    );
    empty_paint.push_tagged(
        nana_ui_scene_ir::WidgetTaggedOp::new(
            3,
            nana_ui_scene_ir::WidgetPaintOp::Icon(nana_ui_scene_ir::WidgetIcon {
                bounds: LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: 22.0,
                    height: 22.0,
                },
                glyph: nana_ui_scene_ir::WidgetGlyph::Icon(test_icon_folder()),
                color: Some([0.5, 0.5, 0.5, 1.0].into()),
                align_to_adjacent_text: false,
            }),
        )
        .with_extra_clip(content_clip),
    );
    empty_paint.push_tagged(
        nana_ui_scene_ir::WidgetTaggedOp::new(
            4,
            nana_ui_scene_ir::WidgetPaintOp::Text(nana_ui_scene_ir::WidgetText {
                bounds: LayoutBox {
                    x: 0.0,
                    y: 58.0,
                    width: 60.0,
                    height: 40.0,
                },
                content: nana_ui_scene_ir::TextValue::from("Message"),
                color: Some(([0.7; 4]).into()),
                font_size: 12.0,
                font_weight: None,
                horizontal_alignment: nana_ui_scene_ir::TextHorizontalAlignment::Start,
                vertical_alignment: nana_ui_scene_ir::TextVerticalAlignment::Top,
                ellipsis: false,
                wrap: true,
                max_lines: None,
                italic: None,
                underline: None,
                line_through: None,
                preserve_lines: None,
                line_height: Some(None),
                tabular_nums: false,
                ..Default::default()
            }),
        )
        .with_extra_clip(content_clip),
    );
    empty.widget_paint = Some(Arc::new(empty_paint));
    let mut action = node(11, Some(10), &[]);
    action.layout = LayoutBox {
        x: 20.0,
        y: 53.0,
        width: 60.0,
        height: 24.0,
    };
    action.focused = true;
    let mut action_paint = nana_ui_scene_ir::WidgetPaintOutput {
        root_surface: Some(nana_ui_scene_ir::WidgetRootSurface {
            background: Some(Some([0.2, 0.4, 0.8, 1.0].into())),
            border_color: Some(None),
            border_width: Some(0.0),
            ..Default::default()
        }),
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    action_paint.push(
        2,
        nana_ui_scene_ir::WidgetPaintOp::Text(nana_ui_scene_ir::WidgetText {
            bounds: LayoutBox {
                x: 0.0,
                y: 0.0,
                ..action.layout
            },
            content: nana_ui_scene_ir::TextValue::from("Action"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
            horizontal_alignment: TextHorizontalAlignment::Center,
            vertical_alignment: nana_ui_scene_ir::TextVerticalAlignment::Center,
            ellipsis: true,
            wrap: false,
            max_lines: None,
            italic: None,
            underline: None,
            line_through: None,
            preserve_lines: None,
            line_height: None,
            tabular_nums: false,
            ..Default::default()
        }),
    );
    action_paint.push(
        7,
        nana_ui_scene_ir::WidgetPaintOp::FocusRing {
            bounds: LayoutBox {
                x: 0.0,
                y: 0.0,
                ..action.layout
            },
            color: [0.3, 0.6, 1.0, 1.0].into(),
            extra_outset: 0.0,
        },
    );
    action.widget_paint = Some(Arc::new(action_paint));

    let mut scene = UiScene::new();
    scene.apply_delta([empty, action], []);
    let content = ClipRegion::axis_aligned(scene_rect(content_clip), AffineTransform::IDENTITY);
    for primitive in [
        PrimitiveId {
            node: id(10),
            slot: 2,
        },
        PrimitiveId {
            node: id(10),
            slot: 3,
        },
        PrimitiveId {
            node: id(10),
            slot: 4,
        },
    ] {
        assert!(scene.primitive(primitive).unwrap().clips.contains(&content));
    }
    let root = ClipRegion::axis_aligned(
        SceneRect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 80.0,
        },
        AffineTransform::IDENTITY,
    );
    for primitive in [
        PrimitiveId {
            node: id(11),
            slot: 2,
        },
        PrimitiveId {
            node: id(11),
            slot: 7,
        },
    ] {
        let primitive = scene.primitive(primitive).unwrap();
        assert!(primitive.clips.contains(&root));
        assert!(!primitive.clips.contains(&content));
    }
    let ring = scene
        .primitive(PrimitiveId {
            node: id(11),
            slot: 7,
        })
        .unwrap();
    let ring = scene.primitive_layout_bounds(ring);
    assert_eq!(ring.y + ring.height, root.bounds.height);
}

fn scrollbar_chrome_slot(index: u32) -> u64 {
    nana_ui_scene_ir::scrollbar_chrome_slot(index as u64)
}

/// A scroll view's widget paint: one vertical axis whose chrome flag reflects `visibility`.
fn scrollbar_paint(
    visibility: nana_ui_core::ScrollbarVisibility,
    thumb_y: Option<f32>,
    track_background: Option<[f32; 4]>,
) -> nana_ui_scene_ir::WidgetPaintOutput {
    let mut out = nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::SCROLLBAR_CHROME
            .when(visibility != nana_ui_core::ScrollbarVisibility::Hidden),
        ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
    };
    let Some(thumb_y) = thumb_y else {
        return out;
    };
    if let Some(track_background) = track_background {
        out.push(
            scrollbar_chrome_slot(2),
            nana_ui_scene_ir::WidgetPaintOp::Quad(nana_ui_scene_ir::WidgetQuad {
                rect: LayoutBox {
                    x: 188.0,
                    y: 2.0,
                    width: 8.0,
                    height: 116.0,
                },
                fill: Some(track_background.into()),
                corner_radius: [4.0; 4],
                ..Default::default()
            }),
        );
    }
    out.push(
        scrollbar_chrome_slot(3),
        nana_ui_scene_ir::WidgetPaintOp::Quad(nana_ui_scene_ir::WidgetQuad {
            rect: LayoutBox {
                x: 189.0,
                y: thumb_y,
                width: 6.0,
                height: 70.0,
            },
            fill: Some([0.6, 0.6, 0.6, 1.0].into()),
            corner_radius: [3.0; 4],
            ..Default::default()
        }),
    );
    out
}

fn scroller(
    value: u64,
    children: &[u64],
    paint: nana_ui_scene_ir::WidgetPaintOutput,
) -> ExtractedNode {
    let mut scroller = node(value, None, children);
    scroller.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 120.0,
    };
    {
        let layout = Arc::make_mut(&mut scroller.source_style.layout);
        layout.overflow_x = nana_ui_core::OverflowSpec::Scroll;
        layout.overflow_y = nana_ui_core::OverflowSpec::Scroll;
    }
    scroller.widget_paint = Some(Arc::new(paint));
    scroller
}

fn filled(value: u64, parent: Option<u64>, color: [f32; 4]) -> ExtractedNode {
    let mut node = node(value, parent, &[]);
    node.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 40.0,
    };
    node.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb(color)),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    node
}

#[test]
fn scrollbar_chrome_paints_ordinary_quads_over_the_scrollport() {
    let scroller = scroller(
        1,
        &[],
        scrollbar_paint(
            nana_ui_core::ScrollbarVisibility::Always,
            Some(2.0),
            Some([0.1, 0.1, 0.1, 1.0]),
        ),
    );

    let mut scene = UiScene::new();
    scene.apply_delta([scroller], []);
    let track = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: scrollbar_chrome_slot(2),
        })
        .expect("resident track");
    let thumb = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: scrollbar_chrome_slot(3),
        })
        .expect("thumb");
    assert!(matches!(
        track.kind,
        ScenePrimitiveKind::Quad {
            background: Some(nana_ui_core::PaintColor::Srgb {
                rgba: [0.1, 0.1, 0.1, 1.0]
            }),
            corner_radius,
            ..
        } if corner_radius.iter().all(|r| (*r - 4.0).abs() < f32::EPSILON)
    ));
    assert_eq!((track.bounds.x, track.bounds.width), (188.0, 8.0));
    assert!(matches!(
        thumb.kind,
        ScenePrimitiveKind::Quad {
            background: Some(nana_ui_core::PaintColor::Srgb { rgba: [0.6, 0.6, 0.6, 1.0] }),
            corner_radius,
            ..
        } if corner_radius.iter().all(|r| (*r - 3.0).abs() < f32::EPSILON)
    ));
    assert_eq!(thumb.bounds.x, 189.0);
    assert_eq!(thumb.bounds.height, 70.0);
    // Both axes clip, so chrome shares the scrollport overflow clip and is
    // not cut by a tighter content clip.
    assert_eq!(
        track.clips.as_ref(),
        [ClipRegion::axis_aligned(
            SceneRect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 120.0,
            },
            AffineTransform::default(),
        )]
    );
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: scrollbar_chrome_slot(1),
            })
            .is_none(),
        "a vertical-only container emits no horizontal bar"
    );
}

#[test]
fn scrollbar_skin_thickness_still_paints_ordinary_quads() {
    let mut paint = nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::SCROLLBAR_CHROME,
        ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
    };
    paint.push(
        scrollbar_chrome_slot(2),
        nana_ui_scene_ir::WidgetPaintOp::Quad(nana_ui_scene_ir::WidgetQuad {
            rect: LayoutBox {
                x: 192.0,
                y: 0.0,
                width: 4.0,
                height: 120.0,
            },
            fill: Some([0.2, 0.2, 0.2, 1.0].into()),
            border: Some(([0.3, 0.3, 0.3, 0.5].into(), 1.0)),
            corner_radius: [2.0; 4],
            ..Default::default()
        }),
    );
    paint.push(
        scrollbar_chrome_slot(3),
        nana_ui_scene_ir::WidgetPaintOp::Quad(nana_ui_scene_ir::WidgetQuad {
            rect: LayoutBox {
                x: 192.0,
                y: 8.0,
                width: 4.0,
                height: 48.0,
            },
            fill: Some([1.0, 0.0, 0.0, 1.0].into()),
            border: Some(([0.0, 0.0, 0.0, 0.8].into(), 1.0)),
            corner_radius: [2.0; 4],
            ..Default::default()
        }),
    );
    let scroller = scroller(1, &[], paint);

    let mut scene = UiScene::new();
    scene.apply_delta([scroller], []);
    let track = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: scrollbar_chrome_slot(2),
        })
        .expect("skinned track");
    let thumb = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: scrollbar_chrome_slot(3),
        })
        .expect("skinned thumb");
    assert!(matches!(
        track.kind,
        ScenePrimitiveKind::Quad {
            background: Some(nana_ui_core::PaintColor::Srgb {
                rgba: [0.2, 0.2, 0.2, 1.0]
            }),
            border_color: Some(nana_ui_core::PaintColor::Srgb {
                rgba: [0.3, 0.3, 0.3, 0.5]
            }),
            border_width,
            ..
        } if (border_width - 1.0).abs() < f32::EPSILON
    ));
    assert_eq!(track.bounds.width, 4.0);
    assert!(matches!(
        thumb.kind,
        ScenePrimitiveKind::Quad {
            background: Some(nana_ui_core::PaintColor::Srgb { rgba: [1.0, 0.0, 0.0, 1.0] }),
            border_color: Some(nana_ui_core::PaintColor::Srgb {
                rgba: [0.0, 0.0, 0.0, 0.8]
            }),
            border_width,
            corner_radius,
            ..
        } if (border_width - 1.0).abs() < f32::EPSILON
            && corner_radius.iter().all(|r| (*r - 2.0).abs() < f32::EPSILON)
    ));
    assert_eq!(thumb.bounds.width, 4.0);
    assert_eq!(thumb.bounds.x, 192.0);
}

/// The report this redesign answers: content covered the bar. The bars
/// paint over everything the scroll view holds — an opaque row and a row
/// with z-index 100 alike — while a later sibling of the scroll view and a
/// viewport-fixed surface inside it still paint over the bars.
#[test]
fn scrollbar_chrome_paints_over_the_content_it_scrolls() {
    let mut scroll = scroller(
        1,
        &[2, 3, 5],
        scrollbar_paint(
            nana_ui_core::ScrollbarVisibility::AutoHide,
            Some(2.0),
            Some([0.1, 0.1, 0.1, 1.0]),
        ),
    );
    let row = filled(2, Some(1), [1.0, 0.0, 0.0, 1.0]);
    let mut raised = filled(3, Some(1), [0.0, 1.0, 0.0, 1.0]);
    raised.z_index = 100;
    let mut popover = filled(5, Some(1), [0.5, 0.5, 0.5, 1.0]);
    Arc::make_mut(&mut popover.source_style.layout).position = nana_ui_core::PositionSpec::Fixed;
    let sibling = filled(4, None, [0.0, 0.0, 1.0, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta([scroll.clone(), row, raised, popover, sibling], []);
    let order = |scene: &UiScene| {
        scene
            .primitives()
            .map(|primitive| (primitive.node.get(), primitive.id.slot))
            .collect::<Vec<_>>()
    };
    let track = (1, scrollbar_chrome_slot(2));
    let thumb = (1, scrollbar_chrome_slot(3));
    let position = |scene: &UiScene, entry: (u64, u64)| {
        order(scene)
            .iter()
            .position(|item| *item == entry)
            .expect("painted")
    };
    let first_of = |scene: &UiScene, node: u64| {
        order(scene)
            .iter()
            .position(|(painted, _)| *painted == node)
            .expect("painted")
    };
    assert!(position(&scene, track) < position(&scene, thumb));
    for content in [2, 3] {
        assert!(
            first_of(&scene, content) < position(&scene, track),
            "node {content} paints under the bars"
        );
    }
    assert!(
        position(&scene, thumb) < first_of(&scene, 4),
        "a later sibling covers the bars"
    );
    assert!(
        position(&scene, thumb) < first_of(&scene, 5),
        "a viewport-fixed surface covers the bars"
    );

    // Fading the bars or moving the thumb only repaints them.
    scroll.widget_paint = Some(Arc::new(scrollbar_paint(
        nana_ui_core::ScrollbarVisibility::AutoHide,
        Some(30.0),
        None,
    )));
    let delta = scene.apply_delta([scroll.clone()], []);
    assert!(!delta.order_changed, "a fade or a scroll must not re-sort");
    assert!(position(&scene, thumb) > first_of(&scene, 3));

    // A view whose bars never show stops grouping what it holds, so the
    // raised row escapes it again: that is the one change that re-sorts.
    scroll.widget_paint = Some(Arc::new(scrollbar_paint(
        nana_ui_core::ScrollbarVisibility::Hidden,
        None,
        None,
    )));
    let delta = scene.apply_delta([scroll], []);
    assert!(delta.order_changed);
    assert!(first_of(&scene, 3) > first_of(&scene, 4));
}

#[test]
fn focused_icon_does_not_paint_an_external_ring() {
    let mut icon = node(1, None, &[]);
    icon.layout = LayoutBox {
        x: 10.0,
        y: 20.0,
        width: 28.0,
        height: 28.0,
    };
    icon.focused = true;
    let mut paint = nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::REPLACES_FLOW_CONTENT,
        ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
    };
    paint.push(
        3,
        nana_ui_scene_ir::WidgetPaintOp::Icon(nana_ui_scene_ir::WidgetIcon {
            bounds: LayoutBox {
                x: 6.0,
                y: 6.0,
                width: 16.0,
                height: 16.0,
            },
            glyph: nana_ui_scene_ir::WidgetGlyph::Icon(test_icon_settings()),
            color: None,
            align_to_adjacent_text: true,
        }),
    );
    icon.widget_paint = Some(Arc::new(paint));
    style_mut(&mut icon).border_color = Some([0.2, 0.6, 1.0, 1.0]);
    style_mut(&mut icon).background = Some([0.2, 0.2, 0.2, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta([icon], []);
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 3
            })
            .is_some()
    );
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 7
            })
            .is_none()
    );
}

#[test]
fn focused_list_item_paints_an_external_keyboard_ring() {
    let mut item = node(1, None, &[]);
    item.layout = LayoutBox {
        x: 10.0,
        y: 20.0,
        width: 120.0,
        height: 32.0,
    };
    item.focused = true;
    let mut paint = nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::TEXT_HOST,
        ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
    };
    paint.push(
        7,
        nana_ui_scene_ir::WidgetPaintOp::FocusRing {
            bounds: LayoutBox {
                x: 0.0,
                y: 0.0,
                ..item.layout
            },
            color: [0.2, 0.6, 1.0, 1.0].into(),
            extra_outset: 0.0,
        },
    );
    item.widget_paint = Some(Arc::new(paint));
    item.text = Some(TextContent {
        value: "Open".into(),
    });

    let mut scene = UiScene::new();
    scene.apply_delta([item], []);

    let ring = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 7,
        })
        .expect("a focused list item must expose a keyboard focus ring");
    assert!(matches!(
        ring.kind,
        ScenePrimitiveKind::Quad {
            border_color: Some(nana_ui_core::PaintColor::Srgb {
                rgba: [0.2, 0.6, 1.0, 1.0]
            }),
            border_width: 2.0,
            ..
        }
    ));
    assert_eq!(
        scene.primitive_layout_bounds(ring),
        SceneRect {
            x: 7.0,
            y: 17.0,
            width: 126.0,
            height: 38.0,
        }
    );
}

#[test]
fn the_theme_focus_ring_sets_the_ring_stroke_and_offset() {
    let mut item = node(1, None, &[]);
    item.layout = LayoutBox {
        x: 10.0,
        y: 20.0,
        width: 120.0,
        height: 32.0,
    };
    item.focused = true;
    let mut paint = nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::TEXT_HOST,
        ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
    };
    paint.push(
        7,
        nana_ui_scene_ir::WidgetPaintOp::FocusRing {
            bounds: LayoutBox {
                x: 0.0,
                y: 0.0,
                ..item.layout
            },
            color: [0.2, 0.6, 1.0, 1.0].into(),
            extra_outset: 0.0,
        },
    );
    item.widget_paint = Some(Arc::new(paint));

    let mut scene = UiScene::new();
    let before = scene.instance_id();
    // A high-contrast theme: a 3 px stroke 2 px off the control.
    scene.set_focus_ring(nana_ui_core::FocusRingMetrics {
        width: 3.0,
        offset: 2.0,
    });
    assert_ne!(scene.instance_id(), before);
    scene.apply_delta([item], []);

    let ring = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 7,
        })
        .expect("a focused list item paints its ring");
    assert!(matches!(
        ring.kind,
        ScenePrimitiveKind::Quad {
            border_width: 3.0,
            ..
        }
    ));
    assert_eq!(
        scene.primitive_layout_bounds(ring),
        SceneRect {
            x: 5.0,
            y: 15.0,
            width: 130.0,
            height: 42.0,
        }
    );
}

#[test]
fn compact_leading_icon_centers_on_the_parent_text_line() {
    let mut row = node(1, None, &[2]);
    row.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 160.0,
        height: 28.0,
    };
    row.text = Some(TextContent {
        value: "舞台".into(),
    });
    row.widget_paint = Some(Arc::new(nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::TEXT_HOST,
        ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
    }));
    row.source_style.text_vertical_alignment = TextVerticalAlignment::Center;
    style_mut(&mut row).font_size = 12.0;
    style_mut(&mut row).line_height = Some(LineHeightSpec::Absolute(12.0));

    let mut icon = node(2, Some(1), &[]);
    icon.layout = LayoutBox {
        x: 8.0,
        y: 0.0,
        width: 12.0,
        height: 12.0,
    };
    let mut paint = nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::REPLACES_FLOW_CONTENT,
        ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
    };
    paint.push(
        3,
        nana_ui_scene_ir::WidgetPaintOp::Icon(nana_ui_scene_ir::WidgetIcon {
            bounds: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 12.0,
                height: 12.0,
            },
            glyph: nana_ui_scene_ir::WidgetGlyph::Icon(test_icon_workspace()),
            color: None,
            align_to_adjacent_text: true,
        }),
    );
    icon.widget_paint = Some(Arc::new(paint));

    let mut scene = UiScene::new();
    scene.apply_delta([row, icon], []);
    let primitive = scene
        .primitive(PrimitiveId {
            node: id(2),
            slot: 3,
        })
        .expect("leading icon");
    assert_eq!(
        scene.primitive_layout_bounds(primitive),
        SceneRect {
            x: 8.0,
            y: 8.0,
            width: 12.0,
            height: 12.0,
        }
    );
}

#[test]
fn subtree_membership_follows_retained_parent_links() {
    let scene = {
        let mut scene = UiScene::new();
        scene.apply_delta(
            [
                node(1, None, &[2]),
                node(2, Some(1), &[3]),
                node(3, Some(2), &[]),
            ],
            [],
        );
        scene
    };
    assert!(scene.is_node_in_subtree(id(1), id(3)));
    assert!(scene.is_node_in_subtree(id(2), id(2)));
    assert!(!scene.is_node_in_subtree(id(3), id(1)));
}

#[test]
fn scroll_offset_transforms_descendants_but_not_viewport_clip() {
    let mut scroller = node(1, None, &[2]);
    scroller.layout.height = 50.0;
    scroller.scroll_offset = nana_ui_scene_ir::ScrollOffset { x: 0.0, y: 60.0 };
    scroller.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            overflow_y: nana_ui_core::OverflowSpec::Scroll,
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut child = node(2, Some(1), &[]);
    child.layout.y = 80.0;
    child.text = Some(TextContent {
        value: "Visible".into(),
    });

    let mut scene = UiScene::new();
    scene.apply_delta([scroller, child], []);
    let text_id = PrimitiveId {
        node: id(2),
        slot: 2,
    };
    let text = scene.primitive(text_id).unwrap();
    assert_eq!(scene.draw_primitive(text_id).unwrap().transform.0[5], -60.0);
    assert_eq!(scene.primitive_layout_bounds(text).y, 80.0);
    assert_eq!(text.clips.len(), 1);
    assert_eq!(text.clips[0].bounds.height, 50.0);
    assert_eq!(text.clips[0].transform, AffineTransform::IDENTITY);
}

#[test]
fn scroll_offset_delta_updates_attributes_without_rebuilding_descendant_geometry() {
    let mut scroller = node(1, None, &[2]);
    scroller.layout.height = 50.0;
    scroller.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            overflow_y: nana_ui_core::OverflowSpec::Scroll,
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut child = node(2, Some(1), &[]);
    child.layout.y = 80.0;
    child.text = Some(TextContent {
        value: "Visible".into(),
    });

    let mut scene = UiScene::new();
    scene.apply_delta([scroller.clone(), child], []);
    scroller.scroll_offset = nana_ui_scene_ir::ScrollOffset { x: 0.0, y: 60.0 };
    let delta = scene.apply_delta([scroller], []);
    assert_eq!(delta.updated_nodes, 1);
    assert_eq!(delta.rebuilt_primitives, 0);
    let text = scene
        .draw_primitive(PrimitiveId {
            node: id(2),
            slot: 2,
        })
        .unwrap();
    assert_eq!(
        text.transform.0[5], -60.0,
        "extracting only the scroller must recompose descendant paint transforms"
    );
    assert_eq!(text.placed_bounds().y, 80.0);
}

fn visible_text_count(scene: &UiScene, nodes: &[StableNodeId]) -> usize {
    scene
        .primitives()
        .filter(|primitive| {
            nodes.contains(&primitive.node)
                && matches!(
                    &primitive.kind,
                    ScenePrimitiveKind::Text { content, .. } if !content.trim().is_empty()
                )
        })
        .count()
}

fn text_node(id: u64, parent: u64, value: &str) -> ExtractedNode {
    let mut child = node(id, Some(parent), &[]);
    child.kind = Arc::new(NodeKind::Text);
    child.text = Some(TextContent {
        value: value.into(),
    });
    child
}

#[test]
fn host_and_child_text_extract_one_visible_text_primitive() {
    let mut button = node(1, None, &[2]);
    button.kind = Arc::new(NodeKind::Element {
        tag: "button".into(),
    });
    button.text = Some(TextContent {
        value: "Open".into(),
    });
    let mut paint = nana_ui_scene_ir::WidgetPaintOutput::new();
    paint.push_tagged(styled_node_text(
        2,
        nana_ui_scene_ir::WidgetText {
            bounds: LayoutBox {
                x: 8.0,
                y: 8.0,
                width: 48.0,
                height: 20.0,
            },
            content: nana_ui_scene_ir::TextValue::from("Open"),
            color: Some([0.1, 0.1, 0.1, 1.0].into()),
            font_size: 13.0,
            font_weight: Some(500),
            horizontal_alignment: nana_ui_scene_ir::TextHorizontalAlignment::Center,
            vertical_alignment: nana_ui_scene_ir::TextVerticalAlignment::Center,
            ellipsis: true,
            wrap: false,
            max_lines: None,
            italic: None,
            underline: None,
            line_through: None,
            preserve_lines: None,
            line_height: None,
            tabular_nums: false,
            ..Default::default()
        },
        nana_ui_scene_ir::NodeTextAdopt::WhenRich,
        nana_ui_scene_ir::NodeTextClip::None,
        Some("Open"),
    ));
    button.widget_paint = Some(Arc::new(paint));
    let mut scene = UiScene::new();
    scene.apply_delta([button, text_node(2, 1, "Open")], []);
    assert_eq!(visible_text_count(&scene, &[id(1), id(2)]), 1);

    let mut heading = node(3, None, &[4]);
    heading.kind = Arc::new(NodeKind::Element { tag: "h1".into() });
    heading.text = Some(TextContent {
        value: "Title".into(),
    });
    scene.apply_delta([heading, text_node(4, 3, "Title")], []);
    assert_eq!(visible_text_count(&scene, &[id(3), id(4)]), 1);
}

#[test]
fn card_body_text_is_painted_independently_of_its_optional_title() {
    for title in [None, Some("Card heading")] {
        let mut card = node(1, None, &[2, 3]);
        let mut card_paint = nana_ui_scene_ir::WidgetPaintOutput {
            role: nana_ui_scene_ir::VisualRole::TITLE_TEXT,
            ..nana_ui_scene_ir::WidgetPaintOutput::new()
        };
        if let Some(content) = title {
            card_paint.push_tagged(styled_node_text(
                2,
                nana_ui_scene_ir::WidgetText {
                    bounds: LayoutBox {
                        x: 10.0,
                        y: 8.0,
                        width: 160.0,
                        height: 18.0,
                    },
                    content: nana_ui_scene_ir::TextValue::from(content),
                    color: None,
                    font_size: 13.0,
                    font_weight: None,
                    horizontal_alignment: TextHorizontalAlignment::Start,
                    vertical_alignment: TextVerticalAlignment::Center,
                    ellipsis: true,
                    wrap: false,
                    max_lines: Some(1),
                    italic: None,
                    underline: None,
                    line_through: None,
                    preserve_lines: Some(false),
                    line_height: Some(Some(nana_ui_core::LineHeightSpec::Absolute(18.0))),
                    tabular_nums: false,
                    ..Default::default()
                },
                nana_ui_scene_ir::NodeTextAdopt::Always,
                nana_ui_scene_ir::NodeTextClip::OnOverflow,
                None,
            ));
        }
        card.widget_paint = Some(Arc::new(card_paint));
        let mut scene = UiScene::new();
        scene.apply_delta(
            [
                card,
                text_node(2, 1, "Request title"),
                text_node(3, 1, "Request explanation"),
            ],
            [],
        );
        assert_eq!(visible_text_count(&scene, &[id(2), id(3)]), 2);
        let painted = scene
            .primitives()
            .filter_map(|primitive| match &primitive.kind {
                ScenePrimitiveKind::Text { content, .. } => Some(content.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(painted.contains(&"Request title"));
        assert!(painted.contains(&"Request explanation"));
    }
}

#[test]
fn a_visual_that_places_no_node_text_paints_its_text_children_itself() {
    // A dialog frame: no text of its own, the body string a `#text` child
    // the frame draws in a region.
    let mut frame = node(1, None, &[2]);
    frame.widget_paint = Some(Arc::new(nana_ui_scene_ir::WidgetPaintOutput::new()));
    let mut scene = UiScene::new();
    scene.apply_delta([frame, text_node(2, 1, "Body")], []);
    assert_eq!(visible_text_count(&scene, &[id(2)]), 0);

    // One that places its node's text follows the node: with no text of
    // its own the child is content and paints itself.
    let mut plain = node(3, None, &[4]);
    plain.widget_paint = Some(Arc::new(
        nana_ui_scene_ir::WidgetPaintOutput::with_node_text(),
    ));
    scene.apply_delta([plain, text_node(4, 3, "Body")], []);
    assert_eq!(visible_text_count(&scene, &[id(4)]), 1);
}

#[test]
fn a_titled_parent_paints_only_the_child_spelling_its_title() {
    let mut card = node(1, None, &[2, 3]);
    card.text = Some(TextContent {
        value: "Title".into(),
    });
    card.widget_paint = Some(Arc::new(nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::TITLE_TEXT,
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    }));
    let mut scene = UiScene::new();
    scene.apply_delta(
        [card, text_node(2, 1, "Title"), text_node(3, 1, "Body")],
        [],
    );
    assert_eq!(visible_text_count(&scene, &[id(2)]), 0);
    assert_eq!(visible_text_count(&scene, &[id(3)]), 1);
}

#[test]
fn a_styled_node_text_paints_the_nodes_string_in_the_components_typography() {
    let styled = || {
        let mut paint = nana_ui_scene_ir::WidgetPaintOutput::new();
        paint.push(
            7,
            nana_ui_scene_ir::WidgetPaintOp::NodeText(nana_ui_scene_ir::WidgetNodeText {
                bounds: nana_ui_scene_ir::NodeTextBounds::At(LayoutBox {
                    x: 4.0,
                    y: 2.0,
                    width: 60.0,
                    height: 20.0,
                }),
                style: Some(Box::new(nana_ui_scene_ir::WidgetTextStyleOverride {
                    font_size: 21.0,
                    ..Default::default()
                })),
                ..Default::default()
            }),
        );
        Arc::new(paint)
    };
    let mut labelled = node(1, None, &[]);
    labelled.text = Some(TextContent {
        value: "Save".into(),
    });
    labelled.widget_paint = Some(styled());
    // The same op on a node with no text places nothing.
    let mut empty = node(2, None, &[]);
    empty.widget_paint = Some(styled());
    let mut scene = UiScene::new();
    scene.apply_delta([labelled, empty], []);

    let run = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 7,
        })
        .expect("the node's text at the op's slot");
    match &run.kind {
        ScenePrimitiveKind::Text {
            content,
            fallback: Some(fb),
            ..
        } => {
            assert_eq!(content.as_str(), "Save");
            assert_eq!(fb.size, 21.0);
        }
        other => panic!("expected a text run, got {other:?}"),
    }
    assert_eq!(visible_text_count(&scene, &[id(2)]), 0);
}

#[test]
fn card_child_list_item_keeps_its_label() {
    let mut card = node(1, None, &[2]);
    card.text = Some(TextContent {
        value: "Outputs".into(),
    });
    let mut card_paint = nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::TITLE_TEXT,
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    card_paint.push_tagged(styled_node_text(
        2,
        nana_ui_scene_ir::WidgetText {
            bounds: LayoutBox {
                x: 10.0,
                y: 8.0,
                width: 80.0,
                height: 18.0,
            },
            content: nana_ui_scene_ir::TextValue::from("Outputs"),
            color: None,
            font_size: 13.0,
            font_weight: Some(600),
            horizontal_alignment: TextHorizontalAlignment::Start,
            vertical_alignment: TextVerticalAlignment::Center,
            ellipsis: true,
            wrap: false,
            max_lines: Some(1),
            italic: None,
            underline: None,
            line_through: None,
            preserve_lines: Some(false),
            line_height: Some(Some(nana_ui_core::LineHeightSpec::Absolute(18.0))),
            tabular_nums: false,
            ..Default::default()
        },
        nana_ui_scene_ir::NodeTextAdopt::Always,
        nana_ui_scene_ir::NodeTextClip::OnOverflow,
        Some("Outputs"),
    ));
    card.widget_paint = Some(Arc::new(card_paint));

    let mut item = node(2, Some(1), &[]);
    item.kind = Arc::new(NodeKind::Element {
        tag: "list-item".into(),
    });
    item.text = Some(TextContent {
        value: "Window".into(),
    });
    item.widget_paint = Some(Arc::new(nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::TEXT_HOST,
        ops: vec![nana_ui_scene_ir::WidgetTaggedOp::new(
            nana_ui_scene_ir::NODE_TEXT_SLOT,
            nana_ui_scene_ir::WidgetPaintOp::NodeText(nana_ui_scene_ir::WidgetNodeText::at(
                LayoutBox {
                    x: 10.0,
                    y: 36.0,
                    width: 160.0,
                    height: 36.0,
                },
            )),
        )],
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    }));

    let mut scene = UiScene::new();
    scene.apply_delta([card, item], []);
    assert_eq!(visible_text_count(&scene, &[id(1), id(2)]), 2);
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(2),
                slot: 2,
            })
            .map(|primitive| &primitive.kind),
        Some(ScenePrimitiveKind::Text { content, .. }) if content == "Window"
    ));
}

#[test]
fn css_gradient_and_clip_path_surface_paint_travels_on_quad() {
    let mut painted = node(1, None, &[]);
    painted.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 1.0, 1.0, 0.5])),
                ..Default::default()
            }
            .into(),
            paint: nana_ui_core::PaintStyle {
                background_layers: vec![nana_ui_core::BackgroundImage::Gradient(
                    nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                        angle_deg: 180.0,
                        stops: vec![
                            nana_ui_core::GradientStop {
                                position: 0.0,
                                color: [1.0, 1.0, 1.0, 1.0].into(),
                            },
                            nana_ui_core::GradientStop {
                                position: 1.0,
                                color: [1.0, 1.0, 1.0, 0.0].into(),
                            },
                        ],
                    }),
                )],
                clip_path: Some(nana_ui_core::ClipPath::Inset(nana_ui_core::ClipInset {
                    top: nana_ui_core::LengthSpec::Percent(50.0),
                    right: nana_ui_core::LengthSpec::Percent(50.0),
                    bottom: nana_ui_core::LengthSpec::Percent(50.0),
                    left: nana_ui_core::LengthSpec::Percent(50.0),
                    round: None,
                })),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut painted).background = Some([1.0, 1.0, 1.0, 0.5]);

    let mut scene = UiScene::new();
    scene.apply_delta([painted], []);
    let primitive = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("surface quad");
    assert_eq!(
        primitive.clips.len(),
        1,
        "inset clip-path adds a clip region"
    );
    let clip = &primitive.clips[0];
    assert!((clip.bounds.width - 0.0).abs() < 0.01);
    assert!((clip.bounds.height - 0.0).abs() < 0.01);
    match &primitive.kind {
        ScenePrimitiveKind::Quad { surface, .. } => {
            assert!(surface.background_image.is_some());
        }
        other => panic!("expected quad, got {other:?}"),
    }
}

#[test]
fn css_clip_path_inset_round_applies_surface_corner_radius() {
    let mut painted = node(1, None, &[]);
    painted.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 80.0,
    };
    painted.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint: nana_ui_core::PaintStyle {
                clip_path: Some(nana_ui_core::ClipPath::Inset(nana_ui_core::ClipInset {
                    top: nana_ui_core::LengthSpec::Px(10.0),
                    right: nana_ui_core::LengthSpec::Px(10.0),
                    bottom: nana_ui_core::LengthSpec::Px(10.0),
                    left: nana_ui_core::LengthSpec::Px(10.0),
                    round: Some(nana_ui_core::LengthSpec::Px(8.0)),
                })),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };

    let mut scene = UiScene::new();
    scene.apply_delta([painted], []);
    let primitive = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("surface quad");
    assert!(
        (primitive.clips[0].corner_radius() - 8.0).abs() < f32::EPSILON,
        "inset round travels on clip region"
    );
    match &primitive.kind {
        ScenePrimitiveKind::Quad { corner_radius, .. } => {
            assert!(
                corner_radius
                    .iter()
                    .all(|r| (*r - 8.0).abs() < f32::EPSILON),
                "inset round applies to owning quad radii, got {corner_radius:?}"
            );
        }
        other => panic!("expected quad, got {other:?}"),
    }
}

#[test]
fn css_clip_path_inset_clips_text_child() {
    let mut parent = node(1, None, &[2]);
    parent.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 80.0,
    };
    parent.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint: nana_ui_core::PaintStyle {
                clip_path: Some(nana_ui_core::ClipPath::Inset(nana_ui_core::ClipInset {
                    top: nana_ui_core::LengthSpec::Px(10.0),
                    right: nana_ui_core::LengthSpec::Px(10.0),
                    bottom: nana_ui_core::LengthSpec::Px(10.0),
                    left: nana_ui_core::LengthSpec::Px(10.0),
                    round: None,
                })),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut child = node(2, Some(1), &[]);
    child.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 80.0,
    };
    child.text = Some(TextContent {
        value: "child".into(),
    });

    let mut scene = UiScene::new();
    scene.apply_delta([parent, child], []);
    let text = scene
        .primitive(PrimitiveId {
            node: id(2),
            slot: 2,
        })
        .expect("text child");
    assert_eq!(text.clips.len(), 1);
    let clip = &text.clips[0];
    assert!((clip.bounds.x - 10.0).abs() < 0.01);
    assert!((clip.bounds.y - 10.0).abs() < 0.01);
    assert!((clip.bounds.width - 80.0).abs() < 0.01);
    assert!((clip.bounds.height - 60.0).abs() < 0.01);
}

#[test]
fn css_filter_group_omits_leaf_shader_on_parent_quad() {
    let mut parent = node(1, None, &[2]);
    parent.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 40.0,
    };
    parent.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            paint: nana_ui_core::PaintStyle {
                filter: Some(nana_ui_core::ColorFilter {
                    brightness: 0.5,
                    saturate: 1.0,
                    contrast: 1.0,
                    ..Default::default()
                }),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut parent).background = Some([1.0, 0.0, 0.0, 1.0]);
    let mut child = node(2, Some(1), &[]);
    child.layout = LayoutBox {
        x: 0.0,
        y: 40.0,
        width: 100.0,
        height: 20.0,
    };

    let mut scene = UiScene::new();
    scene.apply_delta([parent, child], []);
    let quad = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("parent quad");
    match &quad.kind {
        ScenePrimitiveKind::Quad { surface, .. } => {
            assert!(surface.filter.is_none(), "filter group owns parent filter");
        }
        other => panic!("expected quad, got {other:?}"),
    }
    assert_eq!(scene.filter_groups(id(2)).len(), 1);
    assert_eq!(
        scene.opacity_groups(id(2)).to_vec(),
        vec![OpacityGroup {
            node: id(1),
            opacity: 1.0,
            filter: nana_ui_core::ColorFilter {
                brightness: 0.5,
                saturate: 1.0,
                contrast: 1.0,
                ..Default::default()
            },
            mix_blend: MixBlendMode::Normal,
            inset_shadow: None,
            edge_fade: None,
            motion_streak: [0.0, 0.0],
            filter_motion_id: 0,
            opacity_motion_id: 0,
        }]
    );
}

#[test]
fn css_mix_blend_and_element_blur_isolate_dest_groups() {
    let mut blended = node(1, None, &[]);
    blended.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            paint: nana_ui_core::PaintStyle {
                mix_blend: MixBlendMode::Multiply,
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut blended).background = Some([1.0, 0.0, 0.0, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta([blended], []);
    assert_eq!(
        scene.opacity_groups(id(1)).to_vec(),
        vec![OpacityGroup {
            node: id(1),
            opacity: 1.0,
            filter: ColorFilter::default(),
            mix_blend: MixBlendMode::Multiply,
            inset_shadow: None,
            edge_fade: None,
            motion_streak: [0.0, 0.0],
            filter_motion_id: 0,
            opacity_motion_id: 0,
        }]
    );

    let mut blurred = node(2, None, &[]);
    blurred.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.0, 1.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            paint: nana_ui_core::PaintStyle {
                filter: Some(nana_ui_core::ColorFilter {
                    blur_radius: 8.0,
                    ..Default::default()
                }),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut blurred).background = Some([0.0, 1.0, 0.0, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta([blurred], []);
    let quad = scene
        .primitive(PrimitiveId {
            node: id(2),
            slot: 0,
        })
        .expect("blur quad");
    match &quad.kind {
        ScenePrimitiveKind::Quad { surface, .. } => {
            assert!(surface.filter.is_none(), "element blur is dest-group owned");
        }
        other => panic!("expected quad, got {other:?}"),
    }
    assert_eq!(scene.filter_groups(id(2)).len(), 1);
    assert_eq!(scene.opacity_groups(id(2))[0].filter.blur_radius, 8.0);
}

#[test]
fn css_drop_shadow_isolates_dest_group_not_box_shadow() {
    let mut painted = node(1, None, &[]);
    painted.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            paint: nana_ui_core::PaintStyle {
                filter: Some(nana_ui_core::ColorFilter {
                    drop_shadow: Some(nana_ui_core::FilterDropShadow {
                        offset_x: 4.0,
                        offset_y: 6.0,
                        blur_radius: 8.0,
                        color: [0.0, 0.0, 0.0, 0.5].into(),
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut painted).background = Some([1.0, 0.0, 0.0, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta([painted], []);
    let quad = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("drop-shadow quad");
    match &quad.kind {
        ScenePrimitiveKind::Quad {
            surface, shadow, ..
        } => {
            assert!(
                surface.filter.is_none(),
                "drop-shadow is dest-group owned, not leaf shader"
            );
            assert!(
                shadow.is_none(),
                "drop-shadow must not reuse box-shadow quads"
            );
        }
        other => panic!("expected quad, got {other:?}"),
    }
    assert_eq!(scene.filter_groups(id(1)).len(), 1);
    let group = &scene.opacity_groups(id(1))[0];
    let shadow = group.filter.drop_shadow.expect("dest-group drop-shadow");
    assert!((shadow.offset_x - 4.0).abs() < 0.01);
    assert!((shadow.offset_y - 6.0).abs() < 0.01);
    assert!((shadow.blur_radius - 8.0).abs() < 0.01);
}

#[test]
fn css_box_shadow_layers_outline_and_line_clamp_travel() {
    let mut painted = node(1, None, &[]);
    painted.text = Some(TextContent {
        value: "clamped".into(),
    });
    painted.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 1.0, 1.0, 1.0])),
                outline: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            text_ext: nana_ui_core::TextStyleExt {
                line_clamp: Some(2),
                ..Default::default()
            }
            .into(),
            text_overflow_ellipsis: true,
            paint: nana_ui_core::PaintStyle {
                box_shadows: vec![
                    nana_ui_core::BoxShadowSpec {
                        offset_x: 2.0,
                        offset_y: 2.0,
                        blur_radius: 4.0,
                        spread_radius: 0.0,
                        color: [0.0, 0.0, 0.0, 1.0].into(),
                        inset: true,
                    },
                    nana_ui_core::BoxShadowSpec {
                        offset_x: 0.0,
                        offset_y: 4.0,
                        blur_radius: 8.0,
                        spread_radius: 0.0,
                        color: [0.0, 0.0, 0.0, 0.5].into(),
                        inset: false,
                    },
                ],
                outline: nana_ui_core::OutlineSpec {
                    width: 2.0,
                    style: nana_ui_core::OutlineStyle::Solid,
                },
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut painted).background = Some([1.0, 1.0, 1.0, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta([painted], []);
    let quad = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("shadow quad");
    match &quad.kind {
        ScenePrimitiveKind::Quad {
            shadow, surface, ..
        } => {
            assert!(shadow.is_some_and(|s| s.inset));
            assert_eq!(surface.extra_shadows.len(), 1);
            assert!(!surface.extra_shadows[0].inset);
            assert!((surface.outline_width - 2.0).abs() < f32::EPSILON);
        }
        other => panic!("expected quad, got {other:?}"),
    }
    let text = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 2,
        })
        .expect("text");
    match &text.kind {
        ScenePrimitiveKind::Text {
            fallback: Some(fb), ..
        } => {
            assert_eq!(fb.max_lines, Some(2));
            assert!(fb.ellipsis);
            assert!(fb.wrap);
        }
        other => panic!("expected text, got {other:?}"),
    }
}

#[test]
fn inset_box_shadow_on_a_leaf_is_not_an_outset_elevation() {
    let mut painted = node(1, None, &[]);
    painted.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 1.0, 1.0, 1.0])),
                ..Default::default()
            }
            .into(),
            paint: nana_ui_core::PaintStyle {
                box_shadows: vec![nana_ui_core::BoxShadowSpec {
                    offset_x: 2.0,
                    offset_y: 4.0,
                    blur_radius: 6.0,
                    spread_radius: 1.0,
                    color: [0.0, 0.0, 0.0, 0.5].into(),
                    inset: true,
                }],
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut painted).background = Some([1.0, 1.0, 1.0, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([painted], []);
    let quad = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("leaf quad");
    match &quad.kind {
        ScenePrimitiveKind::Quad {
            shadow: Some(elevation),
            ..
        } => {
            assert!(
                elevation.inset,
                "leaf inset must travel as inset, not an outset drop shadow"
            );
            assert!((elevation.offset_y - 4.0).abs() < f32::EPSILON);
        }
        other => panic!("expected inset shadow quad, got {other:?}"),
    }
    assert!(
        scene.opacity_groups(id(1)).is_empty(),
        "a leaf inset does not open a dest group"
    );
}

#[test]
fn inset_box_shadow_with_children_is_a_dest_group_not_parent_quad() {
    let mut parent = node(1, None, &[2]);
    parent.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 40.0,
    };
    parent.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            paint: nana_ui_core::PaintStyle {
                box_shadows: vec![nana_ui_core::BoxShadowSpec {
                    offset_x: 0.0,
                    offset_y: 2.0,
                    blur_radius: 4.0,
                    spread_radius: 0.0,
                    color: [0.0, 0.0, 0.0, 0.4].into(),
                    inset: true,
                }],
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut parent).background = Some([1.0, 0.0, 0.0, 1.0]);
    let mut child = node(2, Some(1), &[]);
    child.layout = LayoutBox {
        x: 4.0,
        y: 4.0,
        width: 20.0,
        height: 20.0,
    };
    style_mut(&mut child).background = Some([0.0, 1.0, 0.0, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([parent, child], []);
    let quad = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("parent quad");
    match &quad.kind {
        ScenePrimitiveKind::Quad {
            shadow: Some(elevation),
            ..
        } => {
            assert!(
                elevation.inset,
                "origin paints inset on the parent quad (PAINT_SHADOW_INSET)"
            );
            assert!((elevation.offset_y - 2.0).abs() < f32::EPSILON);
        }
        other => panic!("expected inset shadow quad, got {other:?}"),
    }
    assert!(
        scene.opacity_groups(id(2)).is_empty(),
        "inset-only parents are not dest groups; origin opacity stacking is filter/opacity/mix-blend"
    );
}

#[test]
fn css_mask_and_gradient_both_travel_on_quad() {
    let mut painted = node(1, None, &[]);
    painted.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.2, 0.2, 0.2, 1.0])),
                ..Default::default()
            }
            .into(),
            paint: nana_ui_core::PaintStyle {
                background_layers: vec![nana_ui_core::BackgroundImage::Gradient(
                    nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                        angle_deg: 90.0,
                        stops: vec![nana_ui_core::GradientStop {
                            position: 0.0,
                            color: [1.0, 0.0, 0.0, 1.0].into(),
                        }],
                    }),
                )],
                mask: Some(nana_ui_core::MaskImage::Gradient(
                    nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                        angle_deg: 180.0,
                        stops: vec![nana_ui_core::GradientStop {
                            position: 0.0,
                            color: [0.0, 0.0, 0.0, 1.0].into(),
                        }],
                    }),
                )),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut painted).background = Some([0.2, 0.2, 0.2, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([painted], []);
    let primitive = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("surface quad");
    match &primitive.kind {
        ScenePrimitiveKind::Quad { surface, .. } => {
            assert!(surface.background_image.is_some());
            assert!(surface.mask.is_some());
        }
        other => panic!("expected quad, got {other:?}"),
    }
}

#[test]
fn css_backdrop_filter_travels_on_quad_surface() {
    let mut painted = node(1, None, &[]);
    painted.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 1.0, 1.0, 0.4])),
                ..Default::default()
            }
            .into(),
            paint: nana_ui_core::PaintStyle {
                backdrop_filter: Some(nana_ui_core::BackdropFilter {
                    blur_radius: 16.0,
                    saturate: 1.2,
                }),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut painted).background = Some([1.0, 1.0, 1.0, 0.4]);

    let mut scene = UiScene::new();
    scene.apply_delta([painted], []);
    let primitive = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("surface quad");
    match &primitive.kind {
        ScenePrimitiveKind::Quad { surface, .. } => {
            let backdrop = surface
                .backdrop_filter
                .expect("backdrop-filter must travel to scene quad");
            assert!((backdrop.blur_radius - 16.0).abs() < 0.01);
            assert!((backdrop.saturate - 1.2).abs() < 0.01);
        }
        other => panic!("expected quad, got {other:?}"),
    }
}

#[test]
fn img_content_image_and_two_background_layers_travel_on_quad() {
    let mut painted = node(1, None, &[]);
    painted.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint: nana_ui_core::PaintStyle {
                background_layers: vec![
                    nana_ui_core::BackgroundImage::url("fg.png"),
                    nana_ui_core::BackgroundImage::url("bg.png"),
                ],
                content_image: Some(nana_ui_core::BackgroundImage::url_with_fit(
                    "photo.png",
                    nana_ui_core::BackgroundImageFit::Contain,
                )),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut painted).background = Some([0.1, 0.1, 0.1, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([painted], []);
    let primitive = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("surface quad");
    match &primitive.kind {
        ScenePrimitiveKind::Quad { surface, .. } => {
            assert_eq!(
                surface
                    .background_image
                    .as_ref()
                    .and_then(|image| image.url_str()),
                Some("fg.png")
            );
            assert_eq!(surface.background_layers.len(), 1);
            assert_eq!(
                surface
                    .content_image
                    .as_ref()
                    .and_then(|image| image.url_str()),
                Some("photo.png")
            );
        }
        other => panic!("expected quad, got {other:?}"),
    }
}

/// A one-sided border whose colour comes from a semantic role strokes that
/// side only. The per-side widths used to be read without the resolved
/// colour, came back all zero, and the quad fell back to stroking every side
/// at the uniform width — a settings row's divider painted as a frame.
#[test]
fn a_role_coloured_bottom_border_strokes_only_the_bottom() {
    let mut painted = node(1, None, &[]);
    painted.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            border_width: Some(0.0),
            border_sides: nana_ui_core::BorderSides {
                bottom_width: Some(1.0),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut painted).border_color = Some([0.8, 0.9, 1.0, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([painted], []);
    let primitive = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("surface quad");
    match &primitive.kind {
        ScenePrimitiveKind::Quad { surface, .. } => {
            assert_eq!(surface.border_widths, [0.0, 0.0, 1.0, 0.0]);
        }
        other => panic!("expected quad, got {other:?}"),
    }
}

#[test]
fn border_image_travels_on_quad() {
    let mut painted = node(1, None, &[]);
    painted.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint: nana_ui_core::PaintStyle {
                border_image: Some(nana_ui_core::BorderImageSpec {
                    source: nana_ui_core::BackgroundImage::url("frame.png"),
                    slice: [nana_ui_core::BorderImageSlice::Number(30.0); 4],
                    fill: true,
                }),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut painted).background = Some([0.1, 0.1, 0.1, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([painted], []);
    let primitive = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("surface quad");
    match &primitive.kind {
        ScenePrimitiveKind::Quad { surface, .. } => {
            let spec = surface.border_image.as_ref().expect("border-image");
            assert_eq!(spec.source.url_str(), Some("frame.png"));
            assert!(spec.fill);
        }
        other => panic!("expected quad, got {other:?}"),
    }
}

#[test]
fn empty_border_image_does_not_travel_on_quad() {
    let mut painted = node(1, None, &[]);
    painted.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint: nana_ui_core::PaintStyle {
                border_image: None,
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut painted).background = Some([0.1, 0.1, 0.1, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([painted], []);
    let primitive = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("surface quad");
    match &primitive.kind {
        ScenePrimitiveKind::Quad { surface, .. } => {
            assert!(
                surface.border_image.is_none(),
                "border_image: None must not project a 9-slice"
            );
        }
        other => panic!("expected quad, got {other:?}"),
    }
}

#[test]
fn host_texture_custom_carries_css_mask() {
    let mut painted = node(1, None, &[]);
    painted.custom_render = Some(SceneGpuNode::HostTexture(HostTextureNode::new("preview")));
    painted.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint: nana_ui_core::PaintStyle {
                mask: Some(nana_ui_core::MaskImage::Gradient(
                    nana_ui_core::CssGradient::Linear(nana_ui_core::LinearGradient {
                        angle_deg: 180.0,
                        stops: vec![
                            nana_ui_core::GradientStop {
                                position: 0.0,
                                color: [1.0, 1.0, 1.0, 1.0].into(),
                            },
                            nana_ui_core::GradientStop {
                                position: 1.0,
                                color: [1.0, 1.0, 1.0, 0.0].into(),
                            },
                        ],
                    }),
                )),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta([painted], []);
    let primitive = scene
        .primitives()
        .find(|primitive| matches!(primitive.kind, ScenePrimitiveKind::HostTexture { .. }))
        .expect("host texture custom primitive");
    match &primitive.kind {
        ScenePrimitiveKind::HostTexture { mask, texture, .. } => {
            assert_eq!(texture.slot.as_ref(), "preview");
            assert!(mask.is_some(), "mask must travel on the primitive");
        }
        other => panic!("expected host texture, got {other:?}"),
    }
}

#[test]
fn css_mask_url_travels_on_quad_and_host_texture() {
    let mut painted = node(1, None, &[]);
    painted.custom_render = Some(SceneGpuNode::HostTexture(HostTextureNode::new("preview")));
    painted.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            paint: nana_ui_core::PaintStyle {
                mask: Some(nana_ui_core::MaskImage::Url("fade.png".into())),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut painted).background = Some([1.0, 0.0, 0.0, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta([painted], []);
    let quad = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("surface quad");
    match &quad.kind {
        ScenePrimitiveKind::Quad { surface, .. } => match &surface.mask {
            Some(nana_ui_core::MaskImage::Url(url)) => assert_eq!(url, "fade.png"),
            other => panic!("expected url mask on quad, got {other:?}"),
        },
        other => panic!("expected quad, got {other:?}"),
    }
    let custom = scene
        .primitives()
        .find(|primitive| matches!(primitive.kind, ScenePrimitiveKind::HostTexture { .. }))
        .expect("host texture custom");
    match &custom.kind {
        ScenePrimitiveKind::HostTexture { mask, .. } => match mask {
            Some(nana_ui_core::MaskImage::Url(url)) => assert_eq!(url, "fade.png"),
            other => panic!("expected url mask on host texture, got {other:?}"),
        },
        other => panic!("expected host texture, got {other:?}"),
    }
}

#[test]
fn rasterized_svg_host_texture_skips_vector_children() {
    let mut svg = node(1, None, &[2]);
    svg.kind = Arc::new(NodeKind::Element { tag: "svg".into() });
    svg.custom_render = Some(SceneGpuNode::HostTexture(
        HostTextureNode::new("svg:1").with_covers_subtree(true),
    ));
    let mut path = node(2, Some(1), &[]);
    path.kind = Arc::new(NodeKind::Element { tag: "path".into() });
    path.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut path).background = Some([1.0, 0.0, 0.0, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta([svg, path], []);
    assert!(
        scene.primitives().any(|primitive| matches!(
            primitive.kind,
            ScenePrimitiveKind::HostTexture { .. }
        ) && primitive.node == id(1)),
        "svg root still samples HostTexture"
    );
    assert!(
        scene.primitives().all(|primitive| primitive.node != id(2)),
        "path children of a rasterized svg must not paint as boxes"
    );
}

#[test]
fn icon_visual_skips_vector_children() {
    let mut icon = node(1, None, &[2]);
    let mut icon_paint = nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::REPLACES_FLOW_CONTENT,
        ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
    };
    icon_paint.push(
        3,
        nana_ui_scene_ir::WidgetPaintOp::Icon(nana_ui_scene_ir::WidgetIcon {
            bounds: LayoutBox {
                x: 42.0,
                y: 32.0,
                width: 16.0,
                height: 16.0,
            },
            glyph: nana_ui_scene_ir::WidgetGlyph::Icon(test_icon_search()),
            color: None,
            align_to_adjacent_text: true,
        }),
    );
    icon.widget_paint = Some(Arc::new(icon_paint));
    let mut path = node(2, Some(1), &[]);
    path.kind = Arc::new(NodeKind::Element { tag: "path".into() });
    path.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut path).background = Some([1.0, 0.0, 0.0, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta([icon, path], []);
    assert!(
        scene.primitives().any(|primitive| {
            primitive.node == id(1)
                && matches!(
                    primitive.kind,
                    ScenePrimitiveKind::Icon { icon, .. }
                        if icon == test_icon_search()
                )
        }),
        "icon root still paints the atlas glyph"
    );
    assert!(
        scene.primitives().all(|primitive| primitive.node != id(2)),
        "path children of an Icon visual must not paint as boxes"
    );
}

#[test]
fn an_icon_visual_still_paints_the_surface_it_only_hosts() {
    let mut icon = node(1, None, &[2]);
    let mut icon_paint = nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::REPLACES_FLOW_CONTENT,
        ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
    };
    icon_paint.push(
        3,
        nana_ui_scene_ir::WidgetPaintOp::Icon(nana_ui_scene_ir::WidgetIcon {
            bounds: LayoutBox {
                x: 42.0,
                y: 32.0,
                width: 16.0,
                height: 16.0,
            },
            glyph: nana_ui_scene_ir::WidgetGlyph::Icon(test_icon_search()),
            color: None,
            align_to_adjacent_text: true,
        }),
    );
    icon.widget_paint = Some(Arc::new(icon_paint));
    let mut tooltip = node(2, Some(1), &[]);
    tooltip.kind = Arc::new(NodeKind::Element {
        tag: "tooltip".into(),
    });
    tooltip.layout = LayoutBox {
        x: 54.0,
        y: 22.0,
        width: 70.0,
        height: 23.0,
    };
    tooltip.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            position: nana_ui_core::PositionSpec::Fixed,
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            z_index: Some(1_000),
            ..Default::default()
        }),
        ..Default::default()
    };
    style_mut(&mut tooltip).background = Some([1.0, 0.0, 0.0, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta([icon, tooltip], []);
    assert!(
        scene.primitives().any(|primitive| primitive.node == id(2)),
        "an out-of-flow surface hosted by an icon is not part of its glyph"
    );
}

fn widget_custom_gpu_paint(
    transition_until: Option<std::time::Duration>,
) -> nana_ui_scene_ir::WidgetPaintOutput {
    use nana_ui_scene_ir::{TextHorizontalAlignment, TextVerticalAlignment};
    use nana_ui_scene_ir::{WidgetPaintOp, WidgetPaintOutput, WidgetText};

    let custom = SceneGpuNode::InlineGpu(
        InlineGpuNode::new(42_u32)
            .with_transition_until(transition_until)
            .with_ink_bounds(Some(nana_ui_core::LogicalRect {
                x: -4.0,
                y: -4.0,
                width: 108.0,
                height: 88.0,
            })),
    );

    let mut output = WidgetPaintOutput {
        root_paint: nana_ui_scene_ir::RootSurfacePaint::CssOnly,
        ..WidgetPaintOutput::with_node_text()
    };
    output.push(
        11,
        WidgetPaintOp::CustomGpu {
            bounds: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 80.0,
            },
            node: custom,
        },
    );
    for (index, label) in ["Mon", "Tue", "Wed"].into_iter().enumerate() {
        output.push(
            (41_u64 << 32) | (index as u64),
            WidgetPaintOp::Text(WidgetText {
                bounds: LayoutBox {
                    x: index as f32 * 30.0,
                    y: 60.0,
                    width: 24.0,
                    height: 16.0,
                },
                content: label.into(),
                color: Some([1.0; 4].into()),
                font_size: 12.0,
                font_weight: None,
                horizontal_alignment: TextHorizontalAlignment::Start,
                vertical_alignment: TextVerticalAlignment::Center,
                ellipsis: false,
                wrap: false,
                max_lines: None,
                italic: None,
                underline: None,
                line_through: None,
                preserve_lines: None,
                line_height: None,
                tabular_nums: false,
                ..Default::default()
            }),
        );
    }
    output
}

#[test]
fn widget_custom_gpu_emits_one_custom_primitive_and_slotted_labels() {
    let mut widget = node(1, None, &[]);
    widget.widget_paint = Some(Arc::new(widget_custom_gpu_paint(None)));
    let mut scene = UiScene::new();
    scene.apply_delta([widget], []);
    let custom: Vec<_> = scene
        .primitives()
        .filter(|primitive| matches!(primitive.kind, ScenePrimitiveKind::InlineGpu { .. }))
        .collect();
    assert_eq!(custom.len(), 1, "every custom payload in one primitive");
    let ScenePrimitiveKind::InlineGpu { node: inline_node } = &custom[0].kind else {
        unreachable!()
    };
    assert_eq!(inline_node.downcast_ref::<u32>(), Some(&42));
    assert_eq!(inline_node.ink_bounds.map(|ink| ink.width), Some(108.0));
    // The marks draw in the built-in batches: no renderer to invoke.
    assert!(
        scene
            .frame_plan()
            .unwrap()
            .operations
            .iter()
            .all(|operation| matches!(operation, RenderOperation::Draw(_)))
    );
    let labels = scene
        .primitives()
        .filter(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Text { .. }))
        .count();
    assert_eq!(labels, 3);
    // Labels live in their own namespace, past the fixed slots.
    assert!(
        scene
            .primitives()
            .filter(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Text { .. }))
            .all(|primitive| primitive.id.slot > 255)
    );
    assert!(!scene.gpu_payload_live());
}

#[test]
fn widget_custom_gpu_in_motion_keeps_the_scene_ticking() {
    let mut widget = node(1, None, &[]);
    widget.widget_paint = Some(Arc::new(widget_custom_gpu_paint(Some(
        std::time::Duration::from_secs(3_600),
    ))));
    let mut scene = UiScene::new();
    scene.apply_delta([widget.clone()], []);
    assert!(scene.gpu_payload_live());
    assert!(scene.compositor_needs_tick());
    scene.apply_delta([], [widget.id]);
    assert!(!scene.gpu_payload_live());
}

/// Component text draws its node's first `text-shadow` and none of the
/// node's other effects, from the same `rich` every other text draws from.
#[test]
fn component_text_carries_its_first_shadow_as_rich_paint() {
    let shadow = |offset_x: f32| nana_ui_core::TextShadowSpec {
        offset_x,
        offset_y: -3.0,
        blur_radius: -1.0,
        color: nana_ui_core::PaintColor::srgb([0.0, 0.0, 0.0, 0.5]),
    };
    let mut widget = node(1, None, &[]);
    widget.widget_paint = Some(Arc::new(widget_custom_gpu_paint(None)));
    let mut layout = (*widget.source_style.layout).clone();
    layout.paint.text_shadows.push(shadow(2.0));
    layout.paint.text_shadows.push(shadow(9.0));
    layout.text_ext = nana_ui_core::shared::Shared::new(nana_ui_core::TextStyleExt {
        text_decoration: Some(nana_ui_core::TextDecorationLine {
            underline: true,
            line_through: false,
            overline: false,
        }),
        ..Default::default()
    });
    widget.source_style.layout = Arc::new(layout);
    let mut scene = UiScene::new();
    scene.apply_delta([widget.clone()], []);
    let mut labels = 0;
    for primitive in scene.primitives() {
        let ScenePrimitiveKind::Text { rich, .. } = &primitive.kind else {
            continue;
        };
        labels += 1;
        let rich = rich.as_ref().expect("the shadow is drawn from `rich`");
        assert!(rich.runs.is_empty());
        assert_eq!(
            rich.base,
            SceneTextEffects {
                shadows: Arc::from([nana_ui_core::RichTextShadow {
                    offset: [2.0, -3.0],
                    blur_px: 0.0,
                    spread_px: 0.0,
                    color: nana_ui_core::PaintColor::srgb([0.0, 0.0, 0.0, 0.5]),
                }]),
                ..Default::default()
            }
        );
        assert_eq!(rich.reach, 3.0);
    }
    assert_eq!(labels, 3);

    // Without a shadow there is nothing to carry.
    widget.source_style.layout = Arc::new(nana_ui_core::LayoutStyle::default());
    scene.apply_delta([widget], []);
    assert!(scene.primitives().all(|primitive| !matches!(
        &primitive.kind,
        ScenePrimitiveKind::Text { rich: Some(_), .. }
    )));
}

/// The public query and the graph must agree on every frame. If they drift, a
/// host asserting `conflicting_external_resource().is_none()` would pass while
/// the painter still refuses to draw anything.
#[test]
fn conflict_query_agrees_with_the_frame_plan() {
    let mut scene = UiScene::new();
    let mut first = node(1, None, &[]);
    first.custom_render = Some(SceneGpuNode::custom_pass("nana.gpu-view", "cover", 1));
    let mut second = node(2, None, &[]);
    second.custom_render = Some(SceneGpuNode::custom_pass("nana.gpu-view", "cover", 1));
    scene.apply_delta([first.clone(), second.clone()], []);
    assert!(
        scene.conflicting_external_resource().is_none(),
        "two views agreeing on one slot is the normal case"
    );
    assert!(scene.frame_plan().is_ok());

    // Only the second view is re-bound: the slot is now claimed twice with
    // different revisions, which rejects the whole frame.
    if let Some(SceneGpuNode::CustomPass(pass)) = &mut second.custom_render {
        pass.revision = 2;
    }
    scene.apply_delta([second], []);
    assert_eq!(
        scene.conflicting_external_resource().as_deref(),
        Some("cover")
    );
    assert!(matches!(
        scene.frame_plan(),
        Err(FramePlanError::ConflictingExternalResource(_))
    ));

    // Bringing the first view to the same revision heals the frame.
    if let Some(SceneGpuNode::CustomPass(pass)) = &mut first.custom_render {
        pass.revision = 2;
    }
    scene.apply_delta([first], []);
    assert!(scene.conflicting_external_resource().is_none());
    assert!(scene.frame_plan().is_ok());
}

#[test]
fn retained_descendants_follow_resized_scrollport_clips() {
    let mut scrollport = node(1, None, &[2]);
    scrollport.layout.height = 400.0;
    Arc::make_mut(&mut scrollport.source_style.layout).overflow_y =
        nana_ui_core::OverflowSpec::Scroll;
    let mut content = node(2, Some(1), &[]);
    content.layout.height = 600.0;
    style_mut(&mut content).background = Some([0.0, 1.0, 0.0, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta([scrollport.clone(), content.clone()], []);
    let primitive = scene.primitives().find(|p| p.node == id(2)).unwrap().id;
    assert_eq!(
        scene.draw_primitive(primitive).unwrap().clips[0]
            .bounds
            .height,
        400.0
    );
    for height in [250.0, 400.0, 160.0] {
        scrollport.layout.height = height;
        scene.apply_delta([scrollport.clone()], []);
        let mut fresh = UiScene::new();
        fresh.apply_delta([scrollport.clone(), content.clone()], []);
        assert_eq!(
            scene.draw_primitive(primitive).unwrap().clips,
            fresh.draw_primitive(primitive).unwrap().clips,
            "retained content must use the current scrollport, even without re-extraction"
        );
    }
    Arc::make_mut(&mut scrollport.source_style.layout).overflow_y =
        nana_ui_core::OverflowSpec::Visible;
    scene.apply_delta([scrollport], []);
    assert!(scene.draw_primitive(primitive).unwrap().clips.is_empty());
}

#[test]
fn viewport_fixed_draws_and_descendants_escape_outer_geometry_in_full_and_scroll_deltas() {
    let mut outer = node(1, None, &[2]);
    outer.layout.width = 30.0;
    outer.layout.height = 30.0;
    outer.source_style.layout = Arc::new(nana_ui_core::LayoutStyle {
        overflow_x: nana_ui_core::OverflowSpec::Hidden,
        overflow_y: nana_ui_core::OverflowSpec::Scroll,
        opacity: Some(0.5),
        transforms: nana_ui_core::TransformStyle {
            transform: Some(nana_ui_core::PaintTransform {
                e: 35.0,
                f: 25.0,
                ..Default::default()
            }),
            ..Default::default()
        }
        .into(),
        ..Default::default()
    });
    let mut fixed = node(2, Some(1), &[3]);
    fixed.layout = LayoutBox {
        x: 100.0,
        y: 100.0,
        width: 60.0,
        height: 60.0,
    };
    fixed.source_style.layout = Arc::new(nana_ui_core::LayoutStyle {
        position: nana_ui_core::PositionSpec::Fixed,
        transforms: nana_ui_core::TransformStyle {
            transform: Some(nana_ui_core::PaintTransform {
                e: 3.0,
                f: 4.0,
                ..Default::default()
            }),
            ..Default::default()
        }
        .into(),
        ..Default::default()
    });
    style_mut(&mut fixed).background = Some([1.0, 0.0, 0.0, 1.0]);
    let mut child = node(3, Some(2), &[]);
    child.layout = LayoutBox {
        x: 110.0,
        y: 110.0,
        width: 20.0,
        height: 20.0,
    };
    style_mut(&mut child).background = Some([0.0, 1.0, 0.0, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta([outer.clone(), fixed.clone(), child.clone()], []);
    let viewport = SceneRect {
        x: 100.0,
        y: 100.0,
        width: 80.0,
        height: 80.0,
    };
    let check = |scene: &UiScene, child_y| {
        assert_eq!(scene.draw_node_bounds(id(2)).unwrap().x, 103.0);
        assert_eq!(scene.draw_node_bounds(id(2)).unwrap().y, 104.0);
        assert_eq!(scene.draw_node_bounds(id(3)).unwrap().y, child_y);
        for node in [id(2), id(3)] {
            let primitive = scene.primitives().find(|p| p.node == node).unwrap();
            assert!(scene.draw_primitive(primitive.id).unwrap().clips.is_empty());
            assert!(
                scene
                    .opacity_groups(node)
                    .iter()
                    .any(|group| group.node == id(1) && group.opacity == 0.5)
            );
        }
        let visible = scene.visible_operations(viewport).unwrap();
        for node in [id(2), id(3)] {
            assert!(
                visible
                    .iter()
                    .any(|op| matches!(op, RenderOperation::Draw(p) if p.node == node))
            );
        }
    };
    check(&scene, 114.0);
    outer.scroll_offset.y = 70.0;
    scene.apply_delta([outer.clone()], []);
    check(&scene, 114.0);
    fixed.scroll_offset.y = 10.0;
    scene.apply_delta([fixed.clone()], []);
    check(&scene, 104.0);
    let mut fresh = UiScene::new();
    fresh.apply_delta([outer, fixed.clone(), child], []);
    check(&fresh, 104.0);
    // Changing the boundary invalidates the retained visibility ancestry too.
    Arc::make_mut(&mut fixed.source_style.layout).position = nana_ui_core::PositionSpec::Relative;
    scene.apply_delta([fixed.clone()], []);
    assert!(
        !scene
            .draw_primitive(scene.primitives().find(|p| p.node == id(2)).unwrap().id)
            .unwrap()
            .clips
            .is_empty()
    );
    let child_primitive = scene.primitives().find(|p| p.node == id(3)).unwrap().id;
    let child_draw = scene.draw_primitive(child_primitive).unwrap();
    assert_eq!(child_draw.transform.0[4], 38.0);
    assert_eq!(child_draw.transform.0[5], -51.0);
    assert!(
        !child_draw.clips.is_empty(),
        "unextracted child must inherit the restored outer clip"
    );
    Arc::make_mut(&mut fixed.source_style.layout).position = nana_ui_core::PositionSpec::Fixed;
    scene.apply_delta([fixed], []);
    let child_draw = scene.draw_primitive(child_primitive).unwrap();
    assert_eq!(child_draw.transform.0[4], 3.0);
    assert_eq!(child_draw.transform.0[5], -6.0);
    assert!(
        child_draw.clips.is_empty(),
        "returning to Fixed clears the retained outer clip"
    );
    check(&scene, 104.0);
}

#[test]
fn a_rebuilt_subtree_lands_in_the_order_a_full_sort_would_give_it() {
    // The rebuild pass reuses what it just computed for the node before, both
    // for what a node inherits and for where the chain puts it in paint order.
    // Two sibling containers that each open a stacking group at a different z
    // are what catches a reuse that crossed between them: their children
    // inherit different prefixes, and nothing else in the scene would notice.
    let stacked = |z: i32| {
        Arc::new(nana_ui_core::LayoutStyle {
            position: nana_ui_core::PositionSpec::Relative,
            z_index: Some(z),
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..nana_ui_core::LayoutStyle::default()
        })
    };
    let mut scene = UiScene::new();
    let mut nodes = vec![node(1, None, &[2, 3])];
    for (container, z) in [(2u64, 5i32), (3, 1)] {
        let children: Vec<u64> = (container * 10..container * 10 + 6).collect();
        let mut parent = node(container, Some(1), &children);
        parent.z_index = z;
        parent.source_style.layout = stacked(z);
        nodes.push(parent);
        for (index, child) in children.iter().enumerate() {
            let mut leaf = node(*child, Some(container), &[]);
            leaf.z_index = (index as i32 % 3) - 1;
            leaf.source_style.layout = stacked(leaf.z_index);
            nodes.push(leaf);
        }
    }
    scene.apply_delta(nodes.clone(), []);
    let incremental = scene.ordered.clone();
    scene.sort_primitives();
    assert_eq!(
        incremental, scene.ordered,
        "the keys the rebuild pass wrote must be the keys a full sort writes"
    );

    // And again after a style change on the root, which rebuilds both
    // subtrees through the same reuse, one container straight after the other.
    let mut moved = node(1, None, &[2, 3]);
    moved.source_style.layout = Arc::new(nana_ui_core::LayoutStyle {
        transforms: nana_ui_core::TransformStyle {
            transform: Some(nana_ui_core::PaintTransform {
                e: 12.0,
                ..nana_ui_core::PaintTransform::default()
            }),
            ..Default::default()
        }
        .into(),
        ..nana_ui_core::LayoutStyle::default()
    });
    scene.apply_delta([moved], []);
    let incremental = scene.ordered.clone();
    scene.sort_primitives();
    assert_eq!(
        incremental, scene.ordered,
        "a container style change rebuilds the subtree and must not reorder it"
    );
}

#[test]
fn the_rebuild_scratch_does_not_hand_one_parents_prefix_to_another() {
    // The scratch remembers prefixes while the rebuild pass runs. Two
    // containers that open stacking groups at different z put their children
    // in different places, so one's answer must never stand in for the
    // other's.
    let stacked = |z: i32| {
        Arc::new(nana_ui_core::LayoutStyle {
            position: nana_ui_core::PositionSpec::Relative,
            z_index: Some(z),
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..nana_ui_core::LayoutStyle::default()
        })
    };
    let mut scene = UiScene::new();
    let mut nodes = vec![node(1, None, &[2, 3])];
    for (container, z, leaf) in [(2u64, 5i32, 20u64), (3, 1, 30)] {
        let mut parent = node(container, Some(1), &[leaf]);
        parent.z_index = z;
        parent.source_style.layout = stacked(z);
        nodes.push(parent);
        nodes.push(node(leaf, Some(container), &[]));
    }
    scene.apply_delta(nodes, []);
    let mut scratch = RebuildScratch::default();
    scratch.begin();
    let under_two = scene.group_prefix_of(&mut scratch, VisualNode::Node(id(20)));
    let under_three = scene.group_prefix_of(&mut scratch, VisualNode::Node(id(30)));
    assert_ne!(
        under_two, under_three,
        "children of two different stacking containers cannot share a prefix"
    );
    assert_eq!(under_two.len(), 1);
    assert_eq!(under_two[0].0, 5, "the z of the container above it");
    assert_eq!(under_three[0].0, 1);
}

#[test]
fn what_a_parent_hands_down_is_what_walking_the_chain_gives() {
    // The rebuild pass remembers per parent what it hands a plain child, and
    // folds each parent's answer from its own parent's. Down a chain that
    // clips, fades, moves, scrolls and breaks out at a fixed box, that fold
    // has to land on what walking the whole chain from the root gives.
    const DEPTH: u64 = 12;
    let mut nodes = Vec::new();
    for value in 1..=DEPTH {
        let parent = (value > 1).then(|| value - 1);
        let children: &[u64] = if value < DEPTH { &[value + 1] } else { &[] };
        let mut node = node(value, parent, children);
        node.layout.x = value as f32;
        node.layout.y = 2.0 * value as f32;
        let mut layout = nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        };
        if value % 3 == 0 {
            layout.overflow_x = nana_ui_core::OverflowSpec::Hidden;
            layout.overflow_y = nana_ui_core::OverflowSpec::Hidden;
            node.scroll_offset = nana_ui_scene_ir::ScrollOffset { x: 1.0, y: 3.0 };
        }
        if value % 4 == 0 {
            layout.opacity = Some(0.75);
        }
        if value % 5 == 0 {
            layout.transforms.transform = Some(nana_ui_core::PaintTransform {
                e: 4.0,
                f: -2.0,
                ..Default::default()
            });
        }
        if value == 7 {
            layout.position = nana_ui_core::PositionSpec::Fixed;
        }
        node.source_style.layout = Arc::new(layout);
        nodes.push(node);
    }
    let mut scene = UiScene::new();
    scene.apply_delta(nodes, []);
    let mut scratch = RebuildScratch::default();
    scratch.begin();
    let mut visual_memo = NodeMap::default();
    let mut placement = placement::PlacementMemo::default();
    // Innermost first, so the answers above are settled on the way down
    // rather than asked for one at a time.
    for value in (2..=DEPTH).rev() {
        let held = Arc::clone(scene.nodes.get(&id(value)).unwrap());
        if held.position == nana_ui_core::PositionSpec::Fixed {
            continue;
        }
        let handed_logical = scene
            .handed_down_with(&mut scratch, held.parent.unwrap())
            .expect("a chain without a modal frame is the parent's alone");
        let (walked_logical, dependent_logical) = scene.compute_ancestor_state(&held, false, false);
        assert!(!dependent_logical);
        assert_eq!(handed_logical, walked_logical, "node {value}, visual false");

        let handed_visual = scene
            .resolve_handed_down(&mut visual_memo, &mut placement, held.parent.unwrap(), true)
            .expect("a chain without a modal frame is the parent's alone");
        let (walked_visual, dependent_visual) = scene.compute_ancestor_state(&held, true, false);
        assert!(!dependent_visual);
        assert_eq!(handed_visual, walked_visual, "node {value}, visual true");
    }
    scratch.end();
}

#[test]
fn a_rebuild_that_drops_a_primitive_takes_it_out_of_the_scene() {
    // A rebuild writes a node's primitives in place rather than clearing them
    // first, so the slots it does not write are the ones that have to go.
    let mut plain = node(1, None, &[]);
    plain.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut labelled = plain.clone();
    labelled.text = Some(TextContent {
        value: "hello".into(),
    });

    let mut scene = UiScene::new();
    scene.apply_delta([labelled], []);
    let slots = |scene: &UiScene| {
        scene
            .primitives()
            .map(|primitive| primitive.id.slot)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        slots(&scene),
        vec![0, 2],
        "a label paints its quad and its text"
    );
    // Compile the frame plan before the change, so the change has something
    // stale to leave behind.
    let viewport = SceneRect {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 200.0,
    };
    assert_eq!(scene.visible_operations(viewport).unwrap().len(), 2);

    scene.apply_delta([plain], []);
    assert_eq!(
        slots(&scene),
        vec![0],
        "the text the node no longer has must not still paint"
    );
    assert_eq!(
        scene.primitive_count(),
        1,
        "nor may it stay in the scene unpainted"
    );
    // The compiled frame plan is a list of primitives to draw. A dropped one
    // has to leave it too, or the painter keeps asking for a primitive the
    // scene no longer has.
    assert_eq!(
        scene.visible_operations(viewport).unwrap().len(),
        1,
        "the frame plan must be recompiled without it"
    );
}

/// `opacity_groups` now answers `[]` from a counter instead of a parent walk,
/// so the counter has to survive the whole node lifecycle. Drift in either
/// direction is silent: too low and an isolation group stops being painted,
/// too high and the walk comes back for every primitive.
#[test]
fn dest_group_candidate_count_tracks_inserts_updates_and_removals() {
    let translucent = |value: u64, parent: Option<u64>, children: &[u64]| {
        let mut node = node(value, parent, children);
        node.source_style = ExtractedStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                opacity: Some(0.5),
                ..Default::default()
            }),
            ..Default::default()
        };
        node
    };
    let rescan = |scene: &UiScene| {
        scene
            .nodes
            .values()
            .filter(|node| may_be_dest_group(node))
            .count()
    };

    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            node(1, None, &[2, 3]),
            node(2, Some(1), &[]),
            node(3, Some(1), &[]),
        ],
        [],
    );
    assert_eq!(scene.dest_group_candidates, 0);
    assert_eq!(rescan(&scene), 0);
    assert!(scene.opacity_groups(id(2)).is_empty());

    // Opaque -> translucent, then a second group, on nodes already retained.
    scene.apply_delta([translucent(1, None, &[2, 3])], []);
    assert_eq!(scene.dest_group_candidates, 1);
    assert_eq!(rescan(&scene), 1);
    assert_eq!(
        scene
            .opacity_groups(id(2))
            .iter()
            .map(|group| group.node)
            .collect::<Vec<_>>(),
        vec![id(1)]
    );
    scene.apply_delta([translucent(2, Some(1), &[])], []);
    assert_eq!(scene.dest_group_candidates, 2);
    assert_eq!(rescan(&scene), 2);

    // Re-extracting the same translucent node must not double count it.
    scene.apply_delta([translucent(2, Some(1), &[])], []);
    assert_eq!(scene.dest_group_candidates, 2);
    assert_eq!(rescan(&scene), 2);

    // Translucent -> opaque, and removal of the other one.
    scene.apply_delta([node(1, None, &[2, 3])], []);
    assert_eq!(scene.dest_group_candidates, 1);
    assert_eq!(rescan(&scene), 1);
    scene.apply_delta([], [id(2)]);
    assert_eq!(scene.dest_group_candidates, 0);
    assert_eq!(rescan(&scene), 0);
    assert!(scene.opacity_groups(id(3)).is_empty());
}

/// The counter is only sound while [`may_be_dest_group`] admits everything
/// [`is_opacity_group`] does, and that is not something the type system checks.
#[test]
fn every_opacity_group_is_a_dest_group_candidate() {
    let mut styles = vec![
        nana_ui_core::LayoutStyle {
            opacity: Some(0.5),
            ..Default::default()
        },
        nana_ui_core::LayoutStyle::default(),
        nana_ui_core::LayoutStyle::default(),
    ];
    styles[1].paint.filter = Some(ColorFilter {
        blur_radius: 4.0,
        ..Default::default()
    });
    styles[2].paint.mix_blend = MixBlendMode::Multiply;
    for style in styles {
        let mut parent = node(1, None, &[2]);
        parent.source_style = ExtractedStyle {
            layout: Arc::new(style),
            ..Default::default()
        };
        let child = node(2, Some(1), &[]);
        let nodes: SceneNodes = [(id(1), Arc::new(parent.clone())), (id(2), Arc::new(child))]
            .into_iter()
            .collect();
        assert!(is_opacity_group(&nodes, &nodes[&id(1)]));
        assert!(may_be_dest_group(&SceneNodeMeta::from_extracted(&parent)));
    }
}

/// A fade is a new opacity on the same node every frame. Opacity reaches the
/// paint-order key only as "is it translucent", so a fade between two
/// translucent values must keep the order, the frame plan and the visibility
/// index — and crossing out of translucency must drop all three, because the
/// group stops isolating and its children rejoin their parent's stack.
#[test]
fn fading_within_translucency_retains_the_projection_and_crossing_out_rebuilds_it() {
    let group = |opacity: Option<f32>| {
        let mut node = node(2, Some(1), &[3, 4]);
        node.source_style = ExtractedStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                opacity,
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([0.0, 0.0, 1.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        node
    };
    let leaf = |value: u64| {
        let mut node = node(value, Some(2), &[]);
        node.source_style = ExtractedStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        node
    };

    let mut scene = UiScene::new();
    scene.apply_delta(
        [node(1, None, &[2]), group(Some(0.35)), leaf(3), leaf(4)],
        [],
    );
    let plan = scene.frame_plan().expect("plan");
    let _ = scene
        .visible_operations(SceneRect {
            x: 0.0,
            y: 0.0,
            width: 1000.0,
            height: 1000.0,
        })
        .expect("index");
    assert!(scene.has_visibility_index());
    let order: Vec<_> = scene.primitives().map(|primitive| primitive.id).collect();

    // Fade, twice, staying translucent.
    for opacity in [0.6, 0.95] {
        let delta = scene.apply_delta([group(Some(opacity))], []);
        assert!(!delta.order_changed, "a fade reordered the scene");
        assert!(
            Arc::ptr_eq(&plan, &scene.frame_plan().expect("plan")),
            "a fade rebuilt the frame plan"
        );
        assert!(
            scene.has_visibility_index(),
            "a fade dropped the visibility index"
        );
        assert_eq!(
            scene.primitives().map(|p| p.id).collect::<Vec<_>>(),
            order,
            "a fade moved a primitive"
        );
        assert_eq!(
            scene
                .opacity_groups(id(3))
                .iter()
                .map(|found| (found.node, found.opacity))
                .collect::<Vec<_>>(),
            vec![(id(2), opacity)],
            "the group's own opacity must still follow the fade"
        );
    }

    // Out of translucency: the group stops isolating, so the order must move.
    let delta = scene.apply_delta([group(Some(1.0))], []);
    assert!(
        delta.order_changed,
        "leaving translucency kept the old order"
    );
    assert!(scene.opacity_groups(id(3)).is_empty());
    assert!(
        !Arc::ptr_eq(&plan, &scene.frame_plan().expect("plan")),
        "leaving translucency kept the old frame plan"
    );

    // And back in.
    let delta = scene.apply_delta([group(Some(0.5))], []);
    assert!(
        delta.order_changed,
        "entering translucency kept the old order"
    );
    assert_eq!(
        scene
            .opacity_groups(id(3))
            .iter()
            .map(|found| found.node)
            .collect::<Vec<_>>(),
        vec![id(2)]
    );
}

/// Rotating a container does move every descendant's bound, so the index has to
/// re-derive them — but from the frame plan it already holds. The bounds must
/// track the rotation (the audit inside `apply_delta` proves they equal a fresh
/// build), and culling must follow them out of the viewport and back.
#[test]
fn rotating_a_container_refreshes_bounds_without_rebuilding_the_index() {
    let container = |transform: Option<nana_ui_core::PaintTransform>| {
        let mut node = node(2, Some(1), &[3]);
        node.layout = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 80.0,
        };
        node.source_style = ExtractedStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                transforms: nana_ui_core::TransformStyle {
                    transform,
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        node
    };
    let mut leaf = node(3, Some(2), &[]);
    leaf.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };

    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[2]), container(None), leaf], []);
    let viewport = SceneRect {
        x: 0.0,
        y: 0.0,
        width: 1000.0,
        height: 1000.0,
    };
    let visible = scene.visible_operations(viewport).expect("index");
    assert!(!visible.is_empty());
    let plan = scene.frame_plan().expect("plan");

    // Translate the leaf's container far off-screen; the index must cull it.
    let offscreen = nana_ui_core::PaintTransform {
        e: 50_000.0,
        f: 50_000.0,
        ..nana_ui_core::PaintTransform::default()
    };
    scene.apply_delta([container(Some(offscreen))], []);
    assert!(
        Arc::ptr_eq(&plan, &scene.frame_plan().expect("plan")),
        "a transform change rebuilt the frame plan"
    );
    assert!(
        scene.has_visibility_index(),
        "a transform change dropped the visibility index"
    );
    assert!(
        scene
            .visible_operations(viewport)
            .expect("index")
            .is_empty(),
        "a container moved off-screen kept its descendant visible"
    );

    // And back: a stale bound would keep it culled.
    scene.apply_delta([container(None)], []);
    assert_eq!(
        scene.visible_operations(viewport).expect("index"),
        visible,
        "a container moved back on-screen stayed culled"
    );
}

/// Scroll a list, then apply an ordinary delta, and require the retained
/// index to answer every thin viewport exactly like a scene built from the
/// same final nodes.
///
/// The scroll fast path shifts retained bounds by an offset and leaves the
/// shift to be pushed down later, so the index stops matching a fresh build
/// bit for bit. That is a property of the index and lasts until something
/// re-derives it — the delta that did the shifting is long over by the time
/// the next one keeps the same index. Both halves are checked: the audit
/// inside `apply_delta` must not read a later delta as proof the index went
/// stale, and the index must still answer correctly.
fn a_scrolled_list_answers_like_a_fresh_build(rows: u64, scroll: f32, probe_to: f32) {
    let row = |value: u64| {
        let mut child = node(value, Some(1), &[]);
        child.layout = LayoutBox {
            x: 0.0,
            y: (value - 2) as f32 * 20.0,
            width: 100.0,
            height: 18.0,
        };
        style_mut(&mut child).background = Some([1.0, 0.0, 0.0, 1.0]);
        child
    };
    let all_nodes = |scroll: f32| {
        let mut scroller = node(1, None, &(2..2 + rows).collect::<Vec<_>>());
        scroller.layout = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        };
        scroller.scroll_offset.y = scroll;
        let mut all = vec![scroller];
        all.extend((2..2 + rows).map(row));
        all
    };
    let viewport = SceneRect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };
    let mut scene = UiScene::new();
    scene.apply_delta(all_nodes(0.0), []);
    // Only a query builds the index; without it nothing here is retained.
    let _ = scene.visible_operations(viewport);
    let plan = scene.frame_plan().expect("plan");

    let scrolled = scene.apply_delta([all_nodes(scroll).remove(0)], []);
    assert_eq!(
        scrolled.rebuilt_primitives, 0,
        "the scroll rebuilt primitives instead of taking the fast path"
    );
    assert!(
        Arc::ptr_eq(&plan, &scene.frame_plan().expect("plan")),
        "the scroll rebuilt the frame plan"
    );
    // An ordinary frame after the scroll, which is what a running app does
    // every frame. The audit runs on this one.
    scene.apply_delta([row(2)], []);
    assert!(
        scene.has_visibility_index(),
        "the delta rebuilt the index, so nothing here tested the retained one"
    );

    let mut fresh = UiScene::new();
    fresh.apply_delta(all_nodes(scroll), []);
    // Thin slices are the point: a viewport covering everything returns every
    // operation whatever the bounds say.
    let mut top = -20.0f32;
    while top < probe_to {
        let probe = SceneRect {
            x: 0.0,
            y: top,
            width: 100.0,
            height: 1.0,
        };
        assert_eq!(
            scene.visible_operations(probe),
            fresh.visible_operations(probe),
            "a viewport at y={top} disagrees with a fresh build"
        );
        top += 1.0;
    }
}

/// Two leaves, so the one push the later delta performs reaches both and the
/// only thing left over is a shift on a leaf, where nothing reads it.
#[test]
fn a_scroll_pushed_down_to_every_leaf_answers_like_a_fresh_build() {
    a_scrolled_list_answers_like_a_fresh_build(2, 30.0, 120.0);
}

/// Four leaves, so the half the later delta never descends into still holds
/// bounds from before the scroll, and only the shift recorded above them
/// makes a query come out right.
#[test]
fn a_scroll_left_unpushed_in_one_half_answers_like_a_fresh_build() {
    a_scrolled_list_answers_like_a_fresh_build(4, 30.0, 120.0);
}

/// The virtualised shape the big scrolling tests cover, sized to stay under
/// [`RETAINED_AUDIT_LIMIT`] so the audit actually runs on it.
///
/// Those tests build ten thousand nodes, and that is how a scrolled index
/// disagreeing with a fresh build stayed unnoticed: past the limit the audit
/// returns on its first line, so the only two tests exercising the scroll
/// fast path were the two it could not see.
#[test]
fn a_scrolled_virtualised_list_small_enough_to_audit_answers_like_a_fresh_build() {
    a_scrolled_list_answers_like_a_fresh_build(200, 1_000.0, 140.0);
}

/// A delta re-bases the nodes it did not re-extract under a record whose
/// hand-down it takes as changed, and re-basing goes through `inverse`,
/// which divides by the determinant. For
/// a rotation that round trip does not land back on the identity, so a node
/// that did not move would drift by an ulp — enough to cull a primitive a
/// pixel early, and enough for a self clip to stop matching its own bound.
///
/// A colour change on a parent has been enough to start one, so the
/// invariant is worth stating directly: it must not move a descendant at all.
#[test]
fn a_colour_change_on_a_rotated_parent_does_not_move_its_descendants() {
    let angle = 0.5f32;
    let rotation = nana_ui_core::PaintTransform {
        a: angle.cos(),
        b: angle.sin(),
        c: -angle.sin(),
        d: angle.cos(),
        ..nana_ui_core::PaintTransform::default()
    };
    let container = |background: [f32; 4]| {
        let mut node = node(2, Some(1), &[3]);
        node.layout = LayoutBox {
            x: 7.0,
            y: 11.0,
            width: 100.0,
            height: 80.0,
        };
        node.source_style = ExtractedStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                transforms: nana_ui_core::TransformStyle {
                    transform: Some(rotation),
                    ..Default::default()
                }
                .into(),
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb(background)),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        node
    };
    let mut leaf = node(3, Some(2), &[]);
    leaf.layout = LayoutBox {
        x: 13.0,
        y: 17.0,
        width: 40.0,
        height: 30.0,
    };
    leaf.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta(
        [node(1, None, &[2]), container([0.0, 0.0, 1.0, 1.0]), leaf],
        [],
    );
    let _ = scene.visible_operations(SceneRect {
        x: 0.0,
        y: 0.0,
        width: 1000.0,
        height: 1000.0,
    });
    let descendant = scene
        .primitives()
        .find(|primitive| primitive.node == id(3))
        .expect("leaf primitive")
        .id;
    let before = scene.draw_primitive(descendant).expect("draw").transform;
    let before_bounds = scene.draw_node_bounds(id(3)).expect("bounds");

    // Only the colour differs. It bumps the epoch without moving anything.
    scene.apply_delta([container([0.0, 1.0, 0.0, 1.0])], []);

    assert!(
        scene.has_visibility_index(),
        "the delta rebuilt the index, so nothing here tested the retained one"
    );
    assert_eq!(
        scene.draw_primitive(descendant).expect("draw").transform,
        before,
        "a colour change on the parent moved a descendant's draw transform"
    );
    assert_eq!(
        scene.draw_node_bounds(id(3)).expect("bounds"),
        before_bounds,
        "a colour change on the parent moved a descendant's bounds"
    );
}

/// A colour change on a rotated container keeps the retained visibility index
/// and evaluates the exact same forward draw transform and bounds bit-for-bit.
#[test]
fn a_colour_change_on_a_rotated_container_keeps_exact_forward_projection() {
    let angle = 0.5f32;
    let rotation = nana_ui_core::PaintTransform {
        a: angle.cos(),
        b: angle.sin(),
        c: -angle.sin(),
        d: angle.cos(),
        ..nana_ui_core::PaintTransform::default()
    };
    let mut container = node(2, Some(1), &[3]);
    container.layout = LayoutBox {
        x: 40.0,
        y: 80.0,
        width: 1200.0,
        height: 880.0,
    };
    container.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            transforms: nana_ui_core::TransformStyle {
                transform: Some(rotation),
                ..Default::default()
            }
            .into(),
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.0, 0.0, 1.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut leaf = node(3, Some(2), &[]);
    leaf.layout = LayoutBox {
        x: 784.0,
        y: 916.0,
        width: 217.0,
        height: 44.0,
    };
    leaf.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[2]), container.clone(), leaf], []);
    let _ = scene.visible_operations(SceneRect {
        x: 0.0,
        y: 0.0,
        width: 1400.0,
        height: 960.0,
    });

    let descendant = scene
        .primitives()
        .find(|primitive| primitive.node == id(3))
        .expect("leaf primitive")
        .id;
    let retained_leaf = scene.primitive(descendant).unwrap().clone();
    let before = scene.draw_primitive(descendant).expect("draw").transform;
    let before_bounds = scene.draw_node_bounds(id(3)).expect("bounds");
    container.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            transforms: nana_ui_core::TransformStyle {
                transform: Some(rotation),
                ..Default::default()
            }
            .into(),
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.0, 1.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let delta = scene.apply_delta([container], []);
    assert!(
        scene.has_visibility_index(),
        "the delta rebuilt the index, so nothing here tested the retained one"
    );
    assert_eq!(
        delta.stats.rebuilt_primitives,
        scene.primitives_for_node(id(2)).count()
    );
    assert_eq!(scene.primitive(descendant).unwrap(), &retained_leaf);
    let after = scene.draw_primitive(descendant).expect("draw").transform;
    assert_eq!(after.0.map(f32::to_bits), before.0.map(f32::to_bits));
    assert_eq!(after.1.map(f32::to_bits), before.1.map(f32::to_bits));
    assert_eq!(
        scene.draw_node_bounds(id(3)).expect("bounds"),
        before_bounds
    );
}

#[test]
fn subpixel_scroll_return_near_build_offset_keeps_visibility_audit_in_sync() {
    let mut scroller = node(2, Some(1), &[3]);
    scroller.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 400.0,
    };
    scroller.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            overflow_y: nana_ui_core::OverflowSpec::Scroll,
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut child = node(3, Some(2), &[]);
    child.layout = LayoutBox {
        x: 204.0,
        y: 63.0,
        width: 22.0,
        height: 22.0,
    };
    child.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };

    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[2]), scroller.clone(), child], []);

    scroller.scroll_offset.y = 164.30768;
    scene.apply_delta([scroller.clone()], []);
    let _ = scene.visible_operations(SceneRect {
        x: 0.0,
        y: 0.0,
        width: 800.0,
        height: 600.0,
    });

    scroller.scroll_offset.y = 0.03119;
    scene.apply_delta([scroller], []);
    assert!(
        scene.has_visibility_index(),
        "scroll fast path must keep and translate the retained visibility index"
    );
    let child_prim = scene
        .primitives()
        .find(|primitive| primitive.node == id(3))
        .expect("child primitive")
        .id;
    let ty = scene.draw_primitive(child_prim).expect("draw").transform.0[5];
    assert!(
        (ty - (-0.03119)).abs() < 1e-5,
        "expected sub-pixel scroll translation -0.03119, got {ty}"
    );
}

#[test]
fn retained_visibility_survives_many_smooth_scroll_frames_with_sibling_updates() {
    let mut scroller = node(2, Some(1), &[3, 5]);
    scroller.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 400.0,
    };
    scroller.scroll_offset.y = 317.3;
    scroller.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            overflow_y: nana_ui_core::OverflowSpec::Scroll,
            ..Default::default()
        }),
        ..Default::default()
    };

    let mut child = node(3, Some(2), &[]);
    child.layout = LayoutBox {
        x: 81.338524,
        y: 55.004475,
        width: 40.15985,
        height: 28.231415,
    };
    child.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };

    let mut scrolled_sibling = node(5, Some(2), &[]);
    scrolled_sibling.layout = LayoutBox {
        x: 81.338524,
        y: 90.0,
        width: 40.0,
        height: 20.0,
    };
    scrolled_sibling.source_style = child.source_style.clone();

    let mut thumb = node(4, Some(1), &[]);
    thumb.layout = LayoutBox {
        x: 392.0,
        y: 20.0,
        width: 6.0,
        height: 40.0,
    };
    thumb.source_style = child.source_style.clone();

    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            node(1, None, &[2, 4]),
            scroller.clone(),
            child,
            scrolled_sibling.clone(),
            thumb.clone(),
        ],
        [],
    );

    let viewport = SceneRect {
        x: 0.0,
        y: 0.0,
        width: 800.0,
        height: 600.0,
    };
    let _ = scene
        .visible_operations(viewport)
        .expect("initial visibility");

    let mut step = 0usize;
    for target in [800.0_f32, 1400.0, 2200.0, 1100.0, 400.0, 374.622] {
        for _ in 0..45 {
            step += 1;
            scroller.scroll_offset.y += (target - scroller.scroll_offset.y) * 0.18;
            let shade = ((step % 16) as f32) / 16.0;
            let updated_style = ExtractedStyle {
                layout: Arc::new(nana_ui_core::LayoutStyle {
                    paint_colors: nana_ui_core::PaintColorSlots {
                        background: Some(nana_ui_core::PaintColor::srgb([shade, 0.2, 0.4, 1.0])),
                        ..Default::default()
                    }
                    .into(),
                    ..Default::default()
                }),
                ..Default::default()
            };
            thumb.source_style = updated_style.clone();
            scrolled_sibling.source_style = updated_style;
            scene.apply_delta(
                [scroller.clone(), scrolled_sibling.clone(), thumb.clone()],
                [],
            );
        }
    }

    assert!(
        scene.has_visibility_index(),
        "scroll fast path must keep and translate the retained visibility index across many frames"
    );
    let visible = scene
        .visible_operations(viewport)
        .expect("visible operations");
    assert!(
        !visible.is_empty(),
        "visible operations should remain populated after smooth scroll"
    );
}

#[test]
fn retained_visibility_built_at_large_scroll_offset_survives_scroll_back_near_zero() {
    let mut scroller = node(2, Some(1), &[3, 5]);
    scroller.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 400.0,
    };
    scroller.scroll_offset.y = 5000.1234;
    scroller.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            overflow_y: nana_ui_core::OverflowSpec::Scroll,
            ..Default::default()
        }),
        ..Default::default()
    };

    let mut child = node(3, Some(2), &[]);
    child.layout = LayoutBox {
        x: 81.338524,
        y: 55.004475,
        width: 40.15985,
        height: 28.231415,
    };
    child.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };

    let mut scrolled_sibling = node(5, Some(2), &[]);
    scrolled_sibling.layout = LayoutBox {
        x: 81.338524,
        y: 90.0,
        width: 40.0,
        height: 20.0,
    };
    scrolled_sibling.source_style = child.source_style.clone();

    let mut thumb = node(4, Some(1), &[]);
    thumb.layout = LayoutBox {
        x: 392.0,
        y: 20.0,
        width: 6.0,
        height: 40.0,
    };
    thumb.source_style = child.source_style.clone();

    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            node(1, None, &[2, 4]),
            scroller.clone(),
            child,
            scrolled_sibling.clone(),
            thumb.clone(),
        ],
        [],
    );

    let viewport = SceneRect {
        x: 0.0,
        y: 0.0,
        width: 800.0,
        height: 600.0,
    };
    let _ = scene
        .visible_operations(viewport)
        .expect("initial visibility");

    scroller.scroll_offset.y = 57.322266;
    scrolled_sibling.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.2, 0.8, 0.4, 1.0])),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    thumb.source_style = scrolled_sibling.source_style.clone();
    scene.apply_delta([scroller, scrolled_sibling, thumb], []);

    assert!(
        scene.has_visibility_index(),
        "scroll fast path must keep and translate the retained visibility index when scrolling back near zero"
    );
}

// ---------------------------------------------------------------------------
// Issue #217: custom paint
// ---------------------------------------------------------------------------

mod custom_paint {
    use super::*;
    use nana_ui_scene_ir::{PaintOp, PaintPath, PaintRecording};

    fn rect(x: f32, y: f32, width: f32, height: f32) -> PaintPath {
        // Drawn edge by edge, so it stays a path: `PaintPath::rect` would be
        // drawn as a quad and these tests are about the path geometry.
        let mut path = PaintPath::new();
        path.move_to(x, y)
            .line_to(x + width, y)
            .line_to(x + width, y + height)
            .line_to(x, y + height)
            .close();
        path
    }

    fn fill(path: PaintPath, color: [f32; 4]) -> PaintOp {
        PaintOp::FillPath {
            path: Arc::new(path),
            paint: nana_ui_scene_ir::ResolvedPaint::Solid(color),
        }
    }

    fn painted(
        value: u64,
        parent: Option<u64>,
        children: &[u64],
        recording: PaintRecording,
    ) -> ExtractedNode {
        let mut painted = node(value, parent, children);
        painted.custom_paint = Some(Arc::new(recording));
        painted
    }

    fn with_background(mut node: ExtractedNode, color: [f32; 4]) -> ExtractedNode {
        style_mut(&mut node).background = Some(color);
        node
    }

    fn path_color(kind: &ScenePrimitiveKind) -> Option<[f32; 4]> {
        match kind {
            ScenePrimitiveKind::Path { mesh, .. } => mesh.vertices.first().map(|v| v.color),
            _ => None,
        }
    }

    const UNDER: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
    const CARD: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
    const BADGE: [f32; 4] = [1.0, 0.0, 1.0, 1.0];

    #[test]
    fn paint_phases_straddle_the_default_visual_and_the_children() {
        let parent = with_background(
            painted(
                1,
                None,
                &[2, 3],
                PaintRecording {
                    behind_children: vec![
                        fill(rect(0.0, 0.0, 100.0, 20.0), UNDER),
                        PaintOp::DrawDefault,
                        fill(rect(0.0, 10.0, 100.0, 70.0), CARD),
                    ],
                    over_children: vec![fill(rect(90.0, 0.0, 10.0, 10.0), BADGE)],
                },
            ),
            [1.0, 0.0, 0.0, 1.0],
        );
        let mut below = with_background(node(2, Some(1), &[]), [0.0, 1.0, 0.0, 1.0]);
        below.z_index = -5;
        let above = with_background(node(3, Some(1), &[]), [0.0, 0.5, 0.5, 1.0]);
        let mut scene = UiScene::new();
        scene.apply_delta([parent, below, above], []);
        let order: Vec<String> = scene
            .primitives()
            .map(|p| match (p.node.get(), path_color(&p.kind)) {
                (1, Some(UNDER)) => "under".to_owned(),
                (1, Some(CARD)) => "card".to_owned(),
                (1, Some(BADGE)) => "badge".to_owned(),
                (node, _) => format!("quad{node}"),
            })
            .collect();
        assert_eq!(
            order,
            ["under", "quad1", "card", "quad2", "quad3", "badge"],
            "a negative z-index child still paints above its parent's own paint"
        );
    }

    #[test]
    fn a_node_without_draw_default_paints_only_what_it_recorded() {
        let replaced = with_background(
            painted(
                1,
                None,
                &[],
                PaintRecording {
                    behind_children: vec![fill(rect(0.0, 0.0, 10.0, 10.0), CARD)],
                    over_children: Vec::new(),
                },
            ),
            [1.0, 0.0, 0.0, 1.0],
        );
        let mut scene = UiScene::new();
        scene.apply_delta([replaced], []);
        let kinds: Vec<_> = scene.primitives().map(|p| p.kind.clone()).collect();
        assert!(
            matches!(&kinds[..], [ScenePrimitiveKind::Path { .. }]),
            "{kinds:?}"
        );
    }

    #[test]
    fn a_painted_node_hands_its_gradient_mask_to_its_paths_but_not_a_url_mask() {
        let mask = nana_ui_core::MaskImage::Gradient(nana_ui_core::CssGradient::Linear(
            nana_ui_core::LinearGradient {
                angle_deg: 90.0,
                stops: vec![
                    nana_ui_core::GradientStop {
                        position: 0.0,
                        color: [1.0, 1.0, 1.0, 0.0].into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 1.0,
                        color: [1.0, 1.0, 1.0, 1.0].into(),
                    },
                ],
            },
        ));
        let recording = Arc::new(PaintRecording {
            behind_children: vec![fill(rect(0.0, 0.0, 10.0, 10.0), CARD)],
            over_children: Vec::new(),
        });
        let painted_with = |mask: Option<nana_ui_core::MaskImage>| {
            let mut node = node(1, None, &[]);
            node.custom_paint = Some(Arc::clone(&recording));
            Arc::make_mut(&mut node.source_style.layout).paint.mask = mask;
            let mut scene = UiScene::new();
            scene.apply_delta([node.clone()], []);
            let masks: Vec<_> = scene
                .primitives()
                .filter_map(|p| match &p.kind {
                    ScenePrimitiveKind::Path { node_mask, .. } => Some(node_mask.clone()),
                    _ => None,
                })
                .collect();
            (masks, [node.layout.width, node.layout.height])
        };
        let (masks, size) = painted_with(Some(mask.clone()));
        let [Some(node_mask)] = &masks[..] else {
            panic!("{masks:?}");
        };
        let nana_ui_core::MaskImage::Gradient(gradient) = &mask else {
            unreachable!()
        };
        assert_eq!(
            **node_mask,
            NodeMask {
                gradient: gradient.clone(),
                size,
            }
        );
        let (masks, _) = painted_with(Some(nana_ui_core::MaskImage::Url("fade.png".into())));
        assert!(matches!(&masks[..], [None]), "{masks:?}");
        let (masks, _) = painted_with(None);
        assert!(matches!(&masks[..], [None]), "{masks:?}");
    }

    #[test]
    fn a_moved_node_keeps_its_tessellation() {
        let recording = Arc::new(PaintRecording {
            behind_children: vec![fill(rect(0.0, 0.0, 100.0, 80.0), CARD)],
            over_children: Vec::new(),
        });
        let mut first = node(1, None, &[]);
        first.custom_paint = Some(Arc::clone(&recording));
        let mut scene = UiScene::new();
        scene.apply_delta([first.clone()], []);
        let mesh_of = |scene: &UiScene| {
            scene
                .primitives()
                .find_map(|p| match &p.kind {
                    ScenePrimitiveKind::Path { mesh, origin, .. } => {
                        Some((Arc::clone(mesh), *origin))
                    }
                    _ => None,
                })
                .unwrap()
        };
        let (mesh, origin) = mesh_of(&scene);
        assert_eq!(origin, [0.0, 0.0]);
        let mut moved = first;
        moved.layout.x += 30.0;
        // On the page, its local box is its page box.
        moved.local_layout = moved.layout;
        scene.apply_delta([moved], []);
        let (again, origin) = mesh_of(&scene);
        assert!(Arc::ptr_eq(&mesh, &again), "same recording, same triangles");
        assert_eq!(origin, [0.0, 0.0], "in the node's own coordinates");
        let path = scene
            .primitives()
            .find(|p| matches!(p.kind, ScenePrimitiveKind::Path { .. }))
            .unwrap();
        assert_eq!(
            scene.draw_primitive(path.id).unwrap().origin,
            [30.0, 0.0],
            "drawn where the node stands"
        );
    }

    #[test]
    fn a_path_clip_cuts_geometry_exactly_and_gives_text_a_gpu_clip() {
        let recording = PaintRecording {
            behind_children: vec![
                PaintOp::PushClip {
                    path: Arc::new(rect(0.0, 0.0, 50.0, 80.0)),
                },
                fill(rect(0.0, 0.0, 100.0, 80.0), CARD),
                PaintOp::Text {
                    rect: LayoutBox {
                        x: 0.0,
                        y: 0.0,
                        width: 100.0,
                        height: 20.0,
                    },
                    content: Arc::from("clipped"),
                    paint: nana_ui_scene_ir::ResolvedPaint::Solid(CARD),
                    size: 13.0,
                    weight: None,
                    family: None,
                    italic: false,
                    line_height: None,
                    letter_spacing: 0.0,
                    wrap: false,
                    max_lines: None,
                    horizontal: Default::default(),
                    vertical: Default::default(),
                    effects: None,
                },
                PaintOp::PopClip,
                fill(rect(0.0, 0.0, 100.0, 80.0), UNDER),
            ],
            over_children: Vec::new(),
        };
        let mut scene = UiScene::new();
        scene.apply_delta([painted(1, None, &[], recording)], []);
        let primitives: Vec<_> = scene.primitives().cloned().collect();
        let [clipped, text, unclipped] = &primitives[..] else {
            panic!("{primitives:?}");
        };
        let ScenePrimitiveKind::Path { mesh, .. } = &clipped.kind else {
            panic!("{clipped:?}");
        };
        assert!(mesh.bounds.width <= 50.0 + 1e-3, "{:?}", mesh.bounds);
        let ScenePrimitiveKind::Path { mesh, .. } = &unclipped.kind else {
            panic!("{unclipped:?}");
        };
        assert!(mesh.bounds.width >= 100.0 - 1e-3, "pop_clip ends the clip");
        assert!(matches!(text.kind, ScenePrimitiveKind::Text { .. }));
        let clip = text.clips.last().expect("text carries the path clip");
        assert_eq!(clip.bounds.width, 50.0);
        assert!(
            clipped.clips.is_empty(),
            "geometry was cut on the CPU instead"
        );
    }

    #[test]
    fn a_rounded_concave_corner_fills_its_fillet() {
        // An L: the inside corner of its cut-out at (40, 40) is concave.
        let mut path = PaintPath::new();
        path.move_to(0.0, 0.0)
            .line_to(40.0, 0.0)
            .arc_to(40.0, 40.0, 100.0, 40.0, 10.0)
            .line_to(100.0, 80.0)
            .line_to(0.0, 80.0)
            .close();
        let mut scene = UiScene::new();
        scene.apply_delta(
            [painted(
                1,
                None,
                &[],
                PaintRecording {
                    behind_children: vec![fill(path, CARD)],
                    over_children: Vec::new(),
                },
            )],
            [],
        );
        let ScenePrimitiveKind::Path { mesh, .. } = &scene.primitives().next().unwrap().kind else {
            panic!("a path");
        };
        let solid = |p: [f32; 2]| {
            mesh.indices.as_chunks::<3>().0.iter().any(|tri| {
                let v = [0, 1, 2].map(|k| mesh.vertices[tri[k] as usize]);
                if v.iter().any(|v| v.coverage < 1.0) {
                    return false;
                }
                let s = [0, 1, 2].map(|k| {
                    let (a, b) = (v[k].position, v[(k + 1) % 3].position);
                    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
                });
                s.iter().all(|s| *s >= 0.0) || s.iter().all(|s| *s <= 0.0)
            })
        };
        assert!(solid([42.0, 38.0]), "the fillet fills the inside corner");
        assert!(!solid([48.0, 32.0]), "but only up to the arc");
        assert!(!solid([70.0, 20.0]), "the cut-out itself stays empty");
    }

    #[test]
    fn painted_primitives_inherit_transform_opacity_and_clips_like_the_default_ones() {
        let mut parent = node(1, None, &[2]);
        Arc::make_mut(&mut parent.source_style.layout).overflow_x =
            nana_ui_core::OverflowSpec::Hidden;
        Arc::make_mut(&mut parent.source_style.layout).overflow_y =
            nana_ui_core::OverflowSpec::Hidden;
        let mut child = with_background(
            painted(
                2,
                Some(1),
                &[],
                PaintRecording {
                    behind_children: vec![
                        PaintOp::DrawDefault,
                        fill(rect(0.0, 0.0, 10.0, 10.0), CARD),
                    ],
                    over_children: Vec::new(),
                },
            ),
            [1.0, 0.0, 0.0, 1.0],
        );
        {
            let layout = Arc::make_mut(&mut child.source_style.layout);
            layout.transforms.transform = Some(nana_ui_core::PaintTransform {
                a: 1.0,
                b: 0.2,
                c: 0.0,
                d: 1.0,
                e: 5.0,
                f: 7.0,
            });
            layout.opacity = Some(0.5);
        }
        let mut scene = UiScene::new();
        scene.apply_delta([parent, child], []);
        let own: Vec<_> = scene
            .primitives()
            .filter(|p| p.node == id(2))
            .cloned()
            .collect();
        let [quad, path] = &own[..] else {
            panic!("{own:?}");
        };
        assert!(matches!(quad.kind, ScenePrimitiveKind::Quad { .. }));
        assert!(matches!(path.kind, ScenePrimitiveKind::Path { .. }));
        assert_eq!(path.transform, quad.transform);
        assert_eq!(path.opacity, quad.opacity);
        assert_eq!(path.opacity, 0.5);
        assert_eq!(path.clips, quad.clips);
        assert_eq!(path.clips.len(), 1, "the parent's overflow clip");
    }

    #[test]
    fn attaching_a_painter_to_a_live_node_reorders_its_children() {
        let parent = with_background(node(1, None, &[2]), [1.0, 0.0, 0.0, 1.0]);
        let mut child = with_background(node(2, Some(1), &[]), [0.0, 1.0, 0.0, 1.0]);
        child.z_index = 1;
        let mut scene = UiScene::new();
        scene.apply_delta([parent.clone(), child], []);
        // Only the parent is re-extracted; the child's key has to move with
        // it. The debug audit inside `apply_delta` re-derives every key.
        let mut repainted = parent;
        repainted.custom_paint = Some(Arc::new(PaintRecording {
            behind_children: vec![PaintOp::DrawDefault],
            over_children: vec![fill(rect(0.0, 0.0, 10.0, 10.0), BADGE)],
        }));
        let delta = scene.apply_delta([repainted], []);
        assert!(delta.order_changed);
        let last = scene.primitives().last().unwrap();
        assert_eq!(
            path_color(&last.kind),
            Some(BADGE),
            "over-children paint is last"
        );
    }

    #[test]
    fn moving_the_default_visual_over_the_children_reaches_the_frame_plan() {
        let behind = PaintRecording {
            behind_children: vec![PaintOp::DrawDefault],
            over_children: Vec::new(),
        };
        let over = PaintRecording {
            behind_children: Vec::new(),
            over_children: vec![PaintOp::DrawDefault],
        };
        let parent = with_background(painted(1, None, &[2], behind), [1.0, 0.0, 0.0, 1.0]);
        let child = with_background(node(2, Some(1), &[]), [0.0, 1.0, 0.0, 1.0]);
        let mut scene = UiScene::new();
        scene.apply_delta([parent.clone(), child], []);
        let order = |scene: &UiScene| -> Vec<u64> {
            scene
                .frame_plan()
                .unwrap()
                .operations
                .iter()
                .filter_map(|operation| match operation {
                    RenderOperation::Draw(id) => Some(id.node.get()),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(order(&scene), [1, 2]);
        // Only the recording changes: the same slots, re-keyed.
        let mut flipped = parent;
        flipped.custom_paint = Some(Arc::new(over));
        scene.apply_delta([flipped], []);
        assert_eq!(order(&scene), [2, 1], "the parent now draws over its child");
    }

    #[test]
    fn a_shrinking_recording_and_a_removed_painter_leave_nothing_behind() {
        let fills = |count: usize| PaintRecording {
            behind_children: (0..count)
                .map(|i| fill(rect(i as f32 * 10.0, 0.0, 5.0, 5.0), BADGE))
                .collect(),
            over_children: Vec::new(),
        };
        let mut scene = UiScene::new();
        scene.apply_delta([painted(1, None, &[], fills(3))], []);
        let paths = |scene: &UiScene| {
            scene
                .primitives()
                .filter(|p| matches!(p.kind, ScenePrimitiveKind::Path { .. }))
                .count()
        };
        assert_eq!(paths(&scene), 3);
        scene.apply_delta([painted(1, None, &[], fills(1))], []);
        assert_eq!(paths(&scene), 1);
        scene.apply_delta([node(1, None, &[])], []);
        assert_eq!(paths(&scene), 0);
        assert!(scene.custom_paint.is_empty());
    }

    #[test]
    fn changing_paint_geometry_rebuilds_retained_visibility_bounds() {
        let recording = |radius| {
            let mut path = PaintPath::new();
            path.rounded_rect(
                LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: 120.0,
                    height: 20.0,
                },
                [radius; 4],
            );
            PaintRecording {
                behind_children: vec![fill(path, BADGE)],
                over_children: Vec::new(),
            }
        };
        let mut scene = UiScene::new();
        scene.apply_delta([painted(1, None, &[], recording(4.0))], []);
        let viewport = SceneRect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        };
        let _ = scene.visible_operations(viewport).unwrap();

        scene.apply_delta([painted(1, None, &[], recording(18.0))], []);
        assert_eq!(
            scene.visible_operations(viewport).unwrap().len(),
            1,
            "the updated painted primitive remains visible after its bounds change"
        );
    }

    #[test]
    fn re_recording_a_painter_keeps_the_index_and_culls_like_a_cold_rebuild() {
        // An animated painter records new geometry every frame with the same
        // operations. Its slots are refreshed in place; the index for the
        // rest of the scene is kept.
        let recording = |y| PaintRecording {
            behind_children: vec![fill(rect(0.0, y, 120.0, 20.0), BADGE)],
            over_children: Vec::new(),
        };
        let viewport = SceneRect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        };
        let mut scene = UiScene::new();
        scene.apply_delta([painted(1, None, &[], recording(0.0))], []);
        assert_eq!(scene.visible_operations(viewport).unwrap().len(), 1);

        scene.apply_delta([painted(1, None, &[], recording(400.0))], []);
        assert!(
            scene.has_visibility_index(),
            "a new recording with the same operations must not drop the index"
        );
        let retained = scene.visible_operations(viewport).unwrap();
        let mut cold = UiScene::new();
        cold.apply_delta([painted(1, None, &[], recording(400.0))], []);
        assert_eq!(retained, cold.visible_operations(viewport).unwrap());
        assert!(
            retained.is_empty(),
            "the moved fill is outside the viewport"
        );

        scene.apply_delta([painted(1, None, &[], recording(10.0))], []);
        assert_eq!(scene.visible_operations(viewport).unwrap().len(), 1);
    }

    #[test]
    fn changing_paint_presence_rebuilds_retained_visibility_bounds() {
        let recording = PaintRecording {
            behind_children: vec![fill(rect(0.0, 0.0, 120.0, 20.0), BADGE)],
            over_children: Vec::new(),
        };
        let viewport = SceneRect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        };
        let mut scene = UiScene::new();
        scene.apply_delta([painted(1, None, &[], recording.clone())], []);
        let _ = scene.visible_operations(viewport).unwrap();

        scene.apply_delta([node(1, None, &[])], []);
        assert!(
            !scene.has_visibility_index(),
            "removing a painter must invalidate its retained visibility index"
        );
        assert!(scene.visible_operations(viewport).unwrap().is_empty());

        scene.apply_delta([painted(1, None, &[], recording)], []);
        assert!(
            !scene.has_visibility_index(),
            "adding a painter must invalidate its retained visibility index"
        );
        assert_eq!(scene.visible_operations(viewport).unwrap().len(), 1);
    }

    #[test]
    fn hiding_and_showing_a_painted_node_reuses_its_geometry() {
        let recording = PaintRecording {
            behind_children: vec![fill(rect(0.0, 0.0, 10.0, 10.0), BADGE)],
            over_children: Vec::new(),
        };
        let shown = painted(1, None, &[], recording);
        let mut hidden = shown.clone();
        Arc::make_mut(&mut hidden.style).visible = false;
        let mesh = |scene: &UiScene| {
            scene.primitives().find_map(|p| match &p.kind {
                ScenePrimitiveKind::Path { mesh, .. } => Some(Arc::clone(mesh)),
                _ => None,
            })
        };
        let mut scene = UiScene::new();
        scene.apply_delta([shown.clone()], []);
        let first = mesh(&scene).expect("drawn");
        scene.apply_delta([hidden], []);
        assert!(mesh(&scene).is_none(), "hidden draws nothing");
        scene.apply_delta([shown], []);
        assert!(
            Arc::ptr_eq(&first, &mesh(&scene).expect("drawn again")),
            "the same triangles"
        );
    }

    #[test]
    fn the_default_visual_is_adjusted_once_per_rebuild() {
        let recording = Arc::new(PaintRecording {
            behind_children: vec![PaintOp::SetOpacity(0.5), PaintOp::DrawDefault],
            over_children: Vec::new(),
        });
        let mut scene = UiScene::new();
        for color in [
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
        ] {
            let mut parent = with_background(node(1, None, &[]), color);
            parent.custom_paint = Some(Arc::clone(&recording));
            scene.apply_delta([parent], []);
            let quad = scene.primitives().next().unwrap();
            assert_eq!(quad.opacity, 0.5, "{color:?}");
        }
    }

    #[test]
    fn text_images_and_the_default_visual_follow_the_local_transform() {
        let turn = [0.0, 1.0, -1.0, 0.0, 20.0, 0.0];
        let mut node = with_background(
            painted(
                1,
                None,
                &[],
                PaintRecording {
                    behind_children: vec![
                        PaintOp::SetTransform(turn),
                        PaintOp::DrawDefault,
                        PaintOp::Image {
                            rect: LayoutBox {
                                x: 0.0,
                                y: 0.0,
                                width: 10.0,
                                height: 10.0,
                            },
                            source: Arc::from("data:image/png;base64,"),
                            fit: nana_ui_scene_ir::ImageFit::Cover,
                            sampling: nana_ui_core::ImageSampling::Resample,
                            radii: [2.0; 4],
                            src_rect: None,
                            nine_slice: None,
                            nine_slice_fill: false,
                        },
                    ],
                    over_children: Vec::new(),
                },
            ),
            [1.0, 0.0, 0.0, 1.0],
        );
        node.layout.x = 100.0;
        node.layout.y = 50.0;
        let mut scene = UiScene::new();
        scene.apply_delta([node], []);
        let own: Vec<_> = scene.primitives().cloned().collect();
        let [quad, image] = &own[..] else {
            panic!("{own:?}");
        };
        // A point one px right of the node's origin lands one px below
        // (x = 20 + origin) after a quarter turn about the node's origin.
        let map = |t: AffineTransform, p: [f32; 2]| {
            let [a, b, c, d, e, f] = t.0;
            [a * p[0] + c * p[1] + e, b * p[0] + d * p[1] + f]
        };
        for primitive in [quad, image] {
            let drawn = scene.draw_primitive(primitive.id).expect("draw");
            assert_eq!(map(drawn.transform, [101.0, 50.0]), [120.0, 51.0]);
        }
        let ScenePrimitiveKind::Quad { surface, .. } = &image.kind else {
            panic!("{image:?}");
        };
        assert!(surface.content_image.is_some());
    }

    #[test]
    fn a_layer_wraps_the_default_visual_and_closes_before_the_children() {
        let parent = with_background(
            painted(
                1,
                None,
                &[2],
                PaintRecording {
                    behind_children: vec![
                        PaintOp::PushLayer {
                            opacity: 0.5,
                            blend: nana_ui_scene_ir::BlendMode::Multiply,
                        },
                        PaintOp::DrawDefault,
                        fill(rect(0.0, 0.0, 10.0, 10.0), CARD),
                        PaintOp::PopLayer,
                    ],
                    over_children: Vec::new(),
                },
            ),
            [1.0, 0.0, 0.0, 1.0],
        );
        let child = with_background(node(2, Some(1), &[]), [0.0, 1.0, 0.0, 1.0]);
        let mut scene = UiScene::new();
        scene.apply_delta([parent, child], []);
        let order: Vec<&str> = scene
            .primitives()
            .map(|p| match (&p.kind, p.node.get()) {
                (ScenePrimitiveKind::LayerBegin { .. }, _) => "begin",
                (ScenePrimitiveKind::LayerEnd { .. }, _) => "end",
                (ScenePrimitiveKind::Path { .. }, _) => "fill",
                (_, 1) => "default",
                _ => "child",
            })
            .collect();
        assert_eq!(order, ["begin", "default", "fill", "end", "child"]);
    }
}

/// An outline takes its own colour, never the border's: with a border colour
/// in its paint slot and an outline colour set on the paint style, the
/// outline is the outline's colour.
#[test]
fn an_outline_is_not_painted_in_the_border_colour() {
    let mut painted = node(1, None, &[]);
    let red = nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0]);
    painted.source_style = ExtractedStyle {
        layout: Arc::new(
            nana_ui_core::LayoutStyle {
                border_width: Some(1.0),
                paint_colors: nana_ui_core::PaintColorSlots {
                    border: Some(red),
                    ..Default::default()
                }
                .into(),
                paint: nana_ui_core::PaintStyle {
                    outline: nana_ui_core::OutlineSpec {
                        width: 2.0,
                        style: nana_ui_core::OutlineStyle::Solid,
                    },
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            }
            .background([1.0, 1.0, 1.0, 1.0])
            .outline_color([0.0, 0.0, 1.0, 1.0]),
        ),
        ..Default::default()
    };
    style_mut(&mut painted).background = Some([1.0, 1.0, 1.0, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta([painted], []);
    let quad = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("quad");
    let ScenePrimitiveKind::Quad { surface, .. } = &quad.kind else {
        panic!("expected quad");
    };
    assert_ne!(surface.outline_color, Some(red));
    assert_eq!(
        surface.outline_color,
        Some(nana_ui_core::PaintColor::srgb([0.0, 0.0, 1.0, 1.0]))
    );
}

/// A ring is an outline in its theme role's colour: a node with nothing else
/// to paint still gets its quad, stroked in the resolved role, not in the
/// current text colour an outline without a colour falls back to.
#[test]
fn a_ring_paints_its_role_colour_as_the_outline() {
    let mut painted = node(1, None, &[]);
    let green = [0.0, 1.0, 0.0, 1.0];
    {
        let layout = Arc::make_mut(&mut painted.source_style.layout);
        layout.paint.outline = nana_ui_core::OutlineSpec {
            width: 2.0,
            style: nana_ui_core::OutlineStyle::Solid,
        };
    }
    style_mut(&mut painted).ring_color = Some(green);
    style_mut(&mut painted).color = Some([1.0, 0.0, 0.0, 1.0]);
    let mut scene = UiScene::new();
    scene.apply_delta([painted], []);
    let quad = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("a ring alone still paints a quad");
    let ScenePrimitiveKind::Quad {
        surface,
        border_width,
        ..
    } = &quad.kind
    else {
        panic!("expected quad");
    };
    assert_eq!(*border_width, 0.0);
    assert_eq!(surface.outline_width, 2.0);
    assert_eq!(
        surface.outline_color,
        Some(nana_ui_core::PaintColor::srgb(green))
    );
}

/// A toast paints what its recipe resolved to: a glyph mark is the tone's
/// icon in the tone colour where the dot was, a lift is the surface quad's
/// shadow, and a recipe without a mark paints nothing in that slot.
#[test]
fn a_toast_paints_its_recipe_mark_and_lift() {
    let tone = [0.25, 0.73, 0.31, 1.0];
    let lift = ComponentElevation {
        color: nana_ui_core::PaintColor::srgb([0.0, 0.0, 0.0, 0.3]),
        offset_x: 0.0,
        offset_y: 10.0,
        blur_radius: 30.0,
        spread_radius: -24.0,
        inset: false,
    };
    let toast = |mark: Option<nana_ui_core::Icon>, indicator: bool| {
        let mut toast = node(1, None, &[]);
        toast.layout = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 360.0,
            height: 45.0,
        };
        let mut paint = nana_ui_scene_ir::WidgetPaintOutput {
            root_surface: Some(nana_ui_scene_ir::WidgetRootSurface {
                fallback_elevation: Some(lift),
                ..Default::default()
            }),
            ..nana_ui_scene_ir::WidgetPaintOutput::new()
        };
        if indicator {
            let indicator_box = LayoutBox {
                x: 12.0,
                y: 14.5,
                width: 16.0,
                height: 16.0,
            };
            if let Some(glyph) = mark {
                paint.push(
                    1,
                    nana_ui_scene_ir::WidgetPaintOp::Icon(nana_ui_scene_ir::WidgetIcon {
                        bounds: indicator_box,
                        glyph: nana_ui_scene_ir::WidgetGlyph::Icon(glyph),
                        color: Some(tone.into()),
                        align_to_adjacent_text: false,
                    }),
                );
            } else {
                paint.push(
                    1,
                    nana_ui_scene_ir::WidgetPaintOp::Quad(nana_ui_scene_ir::WidgetQuad {
                        rect: indicator_box,
                        fill: Some(tone.into()),
                        corner_radius: [8.0; 4],
                        ..Default::default()
                    }),
                );
            }
        }
        paint.push(
            2,
            nana_ui_scene_ir::WidgetPaintOp::Text(nana_ui_scene_ir::WidgetText {
                bounds: LayoutBox {
                    x: 36.0,
                    y: 16.5,
                    width: 312.0,
                    height: 12.0,
                },
                content: nana_ui_scene_ir::TextValue::from("Saved"),
                color: Some([0.87, 0.87, 0.87, 1.0].into()),
                font_size: 12.0,
                font_weight: Some(600),
                horizontal_alignment: TextHorizontalAlignment::Start,
                vertical_alignment: TextVerticalAlignment::Center,
                ellipsis: false,
                wrap: false,
                max_lines: None,
                italic: None,
                underline: None,
                line_through: None,
                spans: nana_ui_scene_ir::WidgetTextSpans::None,
                preserve_lines: None,
                line_height: None,
                tabular_nums: false,
                ..Default::default()
            }),
        );
        toast.widget_paint = Some(Arc::new(paint));
        style_mut(&mut toast).background = Some([0.13, 0.13, 0.13, 1.0]);
        toast
    };

    let mut scene = UiScene::new();
    scene.apply_delta([toast(Some(test_icon_shield_check()), true)], []);
    let mark = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 1,
        })
        .expect("the tone mark");
    assert_eq!(primitive_icon(&mark.kind), Some(test_icon_shield_check()));
    match &mark.kind {
        ScenePrimitiveKind::Icon {
            color: Some(color), ..
        } => assert_eq!(*color, nana_ui_core::PaintColor::Srgb { rgba: tone }),
        other => panic!("{other:?}"),
    }
    match &scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 0,
        })
        .expect("the toast's surface")
        .kind
    {
        ScenePrimitiveKind::Quad {
            shadow: Some(shadow),
            ..
        } => assert_eq!(*shadow, lift),
        other => panic!("{other:?}"),
    }

    let mut scene = UiScene::new();
    scene.apply_delta([toast(None, false)], []);
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 1,
            })
            .is_none(),
        "no mark, nothing in its slot"
    );
}

/// An assembled toast's copy, progress and buttons are child nodes: the
/// toast itself paints its surface and its tone mark and no text of its
/// own, not even the dismiss box a leaf draws.
#[test]
fn an_assembled_toast_paints_no_text_regions_of_its_own() {
    let tone = [0.25, 0.73, 0.31, 1.0];
    let mut toast = node(1, None, &[]);
    toast.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 280.0,
        height: 38.0,
    };
    let mut paint = nana_ui_scene_ir::WidgetPaintOutput {
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    paint.push(
        1,
        nana_ui_scene_ir::WidgetPaintOp::Quad(nana_ui_scene_ir::WidgetQuad {
            rect: LayoutBox {
                x: 13.0,
                y: 16.0,
                width: 6.0,
                height: 6.0,
            },
            fill: Some(tone.into()),
            corner_radius: [3.0; 4],
            ..Default::default()
        }),
    );
    toast.widget_paint = Some(Arc::new(paint));
    style_mut(&mut toast).background = Some([0.13, 0.13, 0.13, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([toast], []);
    let primitive = |slot| scene.primitive(PrimitiveId { node: id(1), slot });
    assert!(primitive(0).is_some(), "the surface");
    assert!(primitive(1).is_some(), "the tone mark");
    for slot in [2, 3, 4] {
        assert!(
            primitive(slot).is_none(),
            "slot {slot}: the copy and the close button are child nodes"
        );
    }
    assert!(
        scene
            .primitives()
            .all(|primitive| !matches!(primitive.kind, ScenePrimitiveKind::Text { .. })),
        "no text at all on the toast node"
    );
}

#[test]
fn static_and_empty_glyph_effect_slots_do_not_request_looping_frames() {
    use nana_ui_core::{
        GlyphEffect, GlyphEffectChain, GlyphIntro, GlyphPresentation, RevealSchedule,
        RichSpanStyle, RichText,
    };
    let text = RichText::new("静止").with_span(0..6, RichSpanStyle::new().effect(0));
    assert!(
        SceneGlyphPresentation::new(
            text.text(),
            Some(&text),
            &GlyphPresentation::new(vec![GlyphEffect::shake(0.0)], None),
            nana_ui_core::WritingModeSpec::HorizontalTb,
        )
        .is_none()
    );
    assert!(
        SceneGlyphPresentation::new(
            text.text(),
            Some(&text),
            &GlyphPresentation::chains(vec![GlyphEffectChain::default()], None),
            nana_ui_core::WritingModeSpec::HorizontalTb,
        )
        .is_none()
    );
    let reveal =
        RevealSchedule::uniform(std::time::Duration::ZERO, 2, 0.1).intro(GlyphIntro::fade(0.2));
    let end = reveal.end();
    let scene = SceneGlyphPresentation::new(
        text.text(),
        Some(&text),
        &GlyphPresentation::chains(vec![GlyphEffectChain::default()], Some(reveal)),
        nana_ui_core::WritingModeSpec::HorizontalTb,
    )
    .unwrap();
    assert_eq!(scene.live_until(), Some(end));
    let scene = SceneGlyphPresentation::new(
        text.text(),
        Some(&text),
        &GlyphPresentation::chains(
            vec![GlyphEffectChain::new(vec![
                GlyphEffect::wave(2.0),
                GlyphEffect::rainbow(),
            ])],
            None,
        ),
        nana_ui_core::WritingModeSpec::HorizontalTb,
    )
    .unwrap();
    assert_eq!(scene.effects_of(0).len(), 2);
    assert_eq!(scene.live_until(), None);
}

#[test]
fn frozen_glyph_effect_keeps_its_pose_without_looping_frames() {
    use nana_ui_core::{GlyphEffect, GlyphPresentation, RichSpanStyle, RichText};
    let text = RichText::new("文字").with_span(0..6, RichSpanStyle::new().effect(0));
    let presentation = GlyphPresentation::new(vec![GlyphEffect::wave(2.0).frequency(0.0)], None);
    let scene = SceneGlyphPresentation::new(
        text.text(),
        Some(&text),
        &presentation,
        nana_ui_core::WritingModeSpec::HorizontalTb,
    )
    .unwrap();
    assert_eq!(scene.live_until(), Some(std::time::Duration::ZERO));
    assert_eq!(scene.effects_of(1).len(), 1);
}

#[test]
fn scene_extended_color_cache_tracks_wide_gamut_and_hdr_deltas() {
    let mut scene = UiScene::new();
    let mut card = node(1, None, &[]);
    card.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 80.0,
        height: 40.0,
    };
    style_mut(&mut card).background = Some([0.2, 0.4, 0.8, 1.0]);
    scene.apply_delta([card.clone()], []);
    assert!(
        !scene.has_extended_color(),
        "ordinary sRGB background must not request float working target"
    );

    // Updating the node to a wide-gamut OKLCH background invalidates the cache and reports true.
    let wide = nana_ui_core::PaintColor::Oklch {
        l: 0.7,
        c: 0.35,
        h: Some(150.0),
        alpha: 1.0,
    };
    style_mut(&mut card).paint_colors.background = Some(wide);
    scene.apply_delta([card.clone()], []);
    assert!(scene.has_extended_color());

    // Replacing it back with sRGB clears the extended-color flag.
    style_mut(&mut card).paint_colors.background = None;
    scene.apply_delta([card.clone()], []);
    assert!(!scene.has_extended_color());

    // Node-level box shadow in HDR linear-scRGB also marks the scene extended.
    Arc::make_mut(&mut card.source_style.layout)
        .paint
        .box_shadows
        .push(nana_ui_core::BoxShadowSpec {
            offset_x: 0.0,
            offset_y: 4.0,
            blur_radius: 8.0,
            spread_radius: 0.0,
            color: nana_ui_core::PaintColor::LinearScRgb {
                channels: [2.5, 1.2, 0.2],
                alpha: 0.5,
            },
            inset: false,
        });
    scene.apply_delta([card], []);
    assert!(scene.has_extended_color());
}

#[test]
fn paint_style_elevation_resolves_from_scene_effects_and_yields_to_box_shadow() {
    let mut scene = UiScene::new();
    let mut card = node(9910, None, &[]);
    card.layout = LayoutBox {
        x: 10.0,
        y: 20.0,
        width: 120.0,
        height: 44.0,
    };
    let card_id = card.id;
    // Elevation alone (no background, no border) must still emit a root quad with the resolved shadow.
    Arc::make_mut(&mut card.source_style.layout).paint.elevation =
        Some(nana_ui_core::ElevationRole::Overlay);
    scene.apply_delta([card.clone()], []);

    let dark_expected = ComponentElevation::from_shadow(
        nana_ui_core::EffectTokens::DARK.shadow(nana_ui_core::ElevationRole::Overlay),
    );
    let quad_shadow = |scene: &UiScene| {
        scene.primitives().find_map(|p| match &p.kind {
            ScenePrimitiveKind::Quad { shadow, .. } if p.node == card_id => *shadow,
            _ => None,
        })
    };
    assert_eq!(quad_shadow(&scene), Some(dark_expected));

    // Updating scene effects bumps instance_id and resolves new shadow tokens on re-extract.
    let before_id = scene.instance_id();
    scene.set_effects(nana_ui_core::EffectTokens::LIGHT);
    assert_ne!(scene.instance_id(), before_id);
    scene.apply_delta([card.clone()], []);
    let light_expected = ComponentElevation::from_shadow(
        nana_ui_core::EffectTokens::LIGHT.shadow(nana_ui_core::ElevationRole::Overlay),
    );
    assert_eq!(quad_shadow(&scene), Some(light_expected));

    // Explicit BoxShadowSpec takes precedence over PaintStyle::elevation.
    let explicit = nana_ui_core::BoxShadowSpec {
        offset_x: 1.0,
        offset_y: 2.0,
        blur_radius: 6.0,
        spread_radius: 0.0,
        color: nana_ui_core::PaintColor::srgb([0.2, 0.3, 0.4, 0.5]),
        inset: false,
    };
    Arc::make_mut(&mut card.source_style.layout)
        .paint
        .box_shadows
        .push(explicit);
    scene.apply_delta([card], []);
    assert_eq!(
        quad_shadow(&scene),
        Some(ComponentElevation::from_box_shadow(explicit))
    );
}

#[test]
fn leaf_sticky_node_inset_update_reprojects_while_scrolled() {
    let mut scroller = node(1, None, &[2]);
    scroller.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 100.0,
    };
    scroller.scroll_offset = nana_ui_scene_ir::ScrollOffset { x: 0.0, y: 80.0 };
    scroller.extracted_layout = Some(nana_ui_scene_ir::ExtractedLayout {
        generation: 1,
        clip_parent: None,
        scroll_metrics: None,
        atomic_inline: false,
        sticky_viewport: None,
        sticky_boxes: nana_ui_scene_ir::StickyBoxes {
            padding_box: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0,
            },
            content_box: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 400.0,
            },
            scroll_extent: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 400.0,
            },
        },
    });
    let scroller_layout = Arc::make_mut(&mut scroller.source_style.layout);
    scroller_layout.overflow_x = nana_ui_core::OverflowSpec::Hidden;
    scroller_layout.overflow_y = nana_ui_core::OverflowSpec::Hidden;

    let mut sticky = node(2, Some(1), &[]);
    sticky.layout = LayoutBox {
        x: 0.0,
        y: 20.0,
        width: 100.0,
        height: 30.0,
    };
    {
        let layout = Arc::make_mut(&mut sticky.source_style.layout);
        layout.position = nana_ui_core::PositionSpec::Sticky;
        layout.offset_top = Some(nana_ui_core::LengthSpec::Px(10.0));
    }
    style_mut(&mut sticky).background = Some([1.0, 0.0, 0.0, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([scroller, sticky.clone()], []);
    let prim_id = PrimitiveId {
        node: id(2),
        slot: 0,
    };
    // Warm derived projection tables and visibility index.
    let _ = scene
        .visible_operations(SceneRect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        })
        .unwrap();
    let before_tf = scene.draw_primitive(prim_id).unwrap().transform.0;
    assert_eq!(before_tf[5], -10.0);

    // Update only `offset_top` on the childless sticky leaf.
    Arc::make_mut(&mut sticky.source_style.layout).offset_top =
        Some(nana_ui_core::LengthSpec::Px(25.0));
    scene.apply_delta([sticky], []);
    let after_tf = scene.draw_primitive(prim_id).unwrap().transform.0;
    assert_eq!(after_tf[5], 5.0);
    #[cfg(debug_assertions)]
    scene.audit_retained_projection();
}

#[test]
fn leaf_opacity_group_filter_and_mix_blend_update_reprojects_groups() {
    let mut leaf = node(1, None, &[]);
    leaf.layout = LayoutBox {
        x: 10.0,
        y: 10.0,
        width: 80.0,
        height: 40.0,
    };
    leaf.custom_render = Some(SceneGpuNode::custom_pass("test", "slot", 0));
    {
        let layout = Arc::make_mut(&mut leaf.source_style.layout);
        layout.opacity = Some(0.5);
        layout.border_radius = Some(6.0);
        layout.paint.mix_blend = MixBlendMode::Multiply;
        layout.paint.filter = Some(ColorFilter {
            brightness: 1.5,
            ..ColorFilter::default()
        });
        layout.paint.box_shadows.push(nana_ui_core::BoxShadowSpec {
            offset_x: 0.0,
            offset_y: 2.0,
            blur_radius: 4.0,
            spread_radius: 0.0,
            color: nana_ui_core::PaintColor::srgb([0.0, 0.0, 0.0, 0.4]),
            inset: true,
        });
    }

    let mut scene = UiScene::new();
    scene.apply_delta([leaf.clone()], []);
    let prim_id = PrimitiveId {
        node: id(1),
        slot: 0,
    };
    let prim = scene.primitive(prim_id).unwrap();
    let before = scene.primitive_opacity_groups(prim);
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].mix_blend, MixBlendMode::Multiply);
    assert_eq!(before[0].filter.brightness, 1.5);
    assert_eq!(before[0].inset_shadow.unwrap().corner_radius, [6.0; 4]);

    // Update filter, mix_blend, and border_radius without changing opacity or children.
    {
        let layout = Arc::make_mut(&mut leaf.source_style.layout);
        layout.border_radius = Some(12.0);
        layout.paint.mix_blend = MixBlendMode::Screen;
        layout.paint.filter = Some(ColorFilter {
            brightness: 2.0,
            ..ColorFilter::default()
        });
    }
    scene.apply_delta([leaf], []);
    let prim = scene.primitive(prim_id).unwrap();
    let after = scene.primitive_opacity_groups(prim);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].mix_blend, MixBlendMode::Screen);
    assert_eq!(after[0].filter.brightness, 2.0);
    assert_eq!(after[0].inset_shadow.unwrap().corner_radius, [12.0; 4]);
    #[cfg(debug_assertions)]
    scene.audit_retained_projection();
}

#[test]
fn workspace_resize_handle_does_not_leak_dropped_overflow_clip_to_grandchild() {
    let mut parent = node(1, None, &[2]);
    parent.layout = LayoutBox {
        x: 10.0,
        y: 10.0,
        width: 200.0,
        height: 150.0,
    };
    {
        let ls = Arc::make_mut(&mut parent.source_style.layout);
        ls.overflow_x = nana_ui_core::OverflowSpec::Hidden;
        ls.overflow_y = nana_ui_core::OverflowSpec::Hidden;
    }

    let mut handle = node(2, Some(1), &[3]);
    handle.source_style.escapes_parent_clip = true;
    handle.layout = LayoutBox {
        x: 10.0,
        y: 10.0,
        width: 10.0,
        height: 150.0,
    };
    Arc::make_mut(&mut handle.style).background = Some([1.0; 4]);

    let mut grandchild = node(3, Some(2), &[]);
    grandchild.layout = LayoutBox {
        x: 12.0,
        y: 12.0,
        width: 20.0,
        height: 20.0,
    };
    Arc::make_mut(&mut grandchild.style).background = Some([0.0, 1.0, 0.0, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([parent, handle, grandchild], []);
    let handle_prim = PrimitiveId {
        node: id(2),
        slot: 0,
    };
    let grandchild_prim = PrimitiveId {
        node: id(3),
        slot: 0,
    };
    assert!(
        scene.draw_primitive(handle_prim).unwrap().clips.is_empty(),
        "a node whose painter escapes drops its parent's overflow clip"
    );
    assert_eq!(
        scene.draw_primitive(grandchild_prim).unwrap().clips.len(),
        1,
        "plain grandchild of an escaping node must still inherit grandparent's overflow clip"
    );
    #[cfg(debug_assertions)]
    scene.audit_retained_projection();
}

#[test]
fn delta_updates_dest_group_for_motion_group_clip_path_and_record_on_page() {
    let mut leaf = node(1, None, &[]);
    leaf.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 80.0,
    };
    {
        let ls = Arc::make_mut(&mut leaf.source_style.layout);
        ls.paint.box_shadows.push(nana_ui_core::BoxShadowSpec {
            offset_x: 0.0,
            offset_y: 2.0,
            blur_radius: 4.0,
            spread_radius: 0.0,
            color: [0.0, 0.0, 0.0, 0.5].into(),
            inset: true,
        });
    }
    Arc::make_mut(&mut leaf.style).background = Some([1.0; 4]);

    let mut scene = UiScene::new();
    scene.apply_delta([leaf.clone()], []);
    // Put leaf in `filter_motion` without any static opacity/filter/mix_blend (`may_be_dest_group == false`).
    let mut track = nana_ui_core::motion::MotionTrack::transition(
        nana_ui_core::motion::MotionTrackId::new(1).unwrap(),
        nana_ui_core::motion::MotionTargetId::new(1).unwrap(),
        nana_ui_core::motion::AnimatableProperty::Filter,
        nana_ui_core::motion::MotionValue::Filter(nana_ui_core::ColorFilter::default().into()),
        nana_ui_core::motion::MotionValue::Filter(
            nana_ui_core::ColorFilter {
                brightness: 0.5,
                ..nana_ui_core::ColorFilter::default()
            }
            .into(),
        ),
        nana_ui_core::motion::MotionTiming::new(
            std::time::Duration::ZERO,
            std::time::Duration::from_millis(100),
            std::time::Duration::from_millis(16),
        ),
        nana_ui_core::motion::MotionCurve::Easing(nana_ui_core::motion::Easing::Linear),
        nana_ui_core::motion::AnimationPlayback::default(),
    );
    track.playback.fill_mode = nana_ui_core::motion::AnimationFillMode::Forwards;
    let mut store = nana_ui_core::motion::PresentationStore::new();
    store.insert(
        track,
        nana_ui_core::motion::MotionValue::Filter(nana_ui_core::ColorFilter::default().into()),
    );
    scene.apply_presentation(&store, std::time::Duration::from_millis(50), None);
    let before = scene.opacity_groups(id(1));
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].inset_shadow.unwrap().corner_radius, [0.0; 4]);

    // Update only `paint.clip_path` on the leaf while it is in `filter_motion`.
    Arc::make_mut(&mut leaf.source_style.layout).paint.clip_path =
        Some(nana_ui_core::ClipPath::Inset(nana_ui_core::ClipInset {
            top: nana_ui_core::LengthSpec::Px(0.0),
            right: nana_ui_core::LengthSpec::Px(0.0),
            bottom: nana_ui_core::LengthSpec::Px(0.0),
            left: nana_ui_core::LengthSpec::Px(0.0),
            round: Some(nana_ui_core::LengthSpec::Px(10.0)),
        }));
    scene.apply_delta([leaf], []);
    let after = scene.opacity_groups(id(1));
    assert_eq!(after.len(), 1);
    assert_eq!(
        after[0].inset_shadow.unwrap().corner_radius,
        [10.0; 4],
        "dest_group_style_changed must refresh motion leaf group's inset_shadow corner_radius on clip_path change"
    );
    #[cfg(debug_assertions)]
    scene.audit_retained_projection();
}

#[test]
fn a_move_that_changes_the_clip_parent_classifies_the_kept_record_again() {
    let result = |clip_parent: u64| {
        let whole = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 80.0,
        };
        Some(nana_ui_scene_ir::ExtractedLayout {
            generation: 1,
            clip_parent: Some(id(clip_parent)),
            scroll_metrics: None,
            atomic_inline: false,
            sticky_viewport: None,
            sticky_boxes: nana_ui_scene_ir::StickyBoxes {
                padding_box: whole,
                content_box: whole,
                scroll_extent: whole,
            },
        })
    };
    let mut child = node(3, Some(2), &[]);
    child.extracted_layout = result(2);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [node(1, None, &[2]), node(2, Some(1), &[3]), child.clone()],
        [],
    );
    let escapes = |scene: &UiScene| {
        SceneTraits::has(scene.nodes.get(&id(3)).unwrap(), SceneTraits::ESCAPES_CLIP)
    };
    assert!(!escapes(&scene));

    // The move gives the kept record another result, which names another
    // clip parent: the record now escapes its parent's clips. The move
    // writes the kept record in place, which classifies it again.
    let moved = |clip_parent: u64| nana_ui_scene_ir::ExtractedMove {
        id: id(3),
        layout: child.layout,
        local_layout: child.local_layout,
        layout_frame: child.layout_frame,
        extracted_layout: result(clip_parent),
    };
    scene.apply_delta_with_moves([], [moved(1)], []);
    assert!(escapes(&scene));
    scene.apply_delta_with_moves([], [moved(2)], []);
    assert!(!escapes(&scene));
}

/// Where `node`'s first primitive is drawn on the page, and the clips that
/// cut it there. The scenes asking have no transform.
fn drawn(scene: &UiScene, node: u64) -> (SceneRect, Vec<SceneRect>) {
    let primitive = scene
        .primitives()
        .find(|primitive| primitive.node == id(node))
        .expect("the node paints")
        .id;
    let draw = scene.draw_primitive(primitive).unwrap();
    assert_eq!(draw.transform, AffineTransform::IDENTITY);
    (
        offset_rect(draw.bounds, draw.origin),
        draw.clips.iter().map(|clip| clip.bounds).collect(),
    )
}

#[test]
fn a_record_that_becomes_a_resize_handle_is_no_longer_cut_by_its_parent() {
    let mut region = node(1, None, &[2]);
    region.layout = LayoutBox {
        x: 200.0,
        y: 0.0,
        width: 180.0,
        height: 400.0,
    };
    let layout = Arc::make_mut(&mut region.source_style.layout);
    layout.overflow_x = nana_ui_core::OverflowSpec::Hidden;
    layout.overflow_y = nana_ui_core::OverflowSpec::Hidden;
    let mut bar = node(2, Some(1), &[]);
    bar.layout = LayoutBox {
        x: 196.0,
        y: 0.0,
        width: 8.0,
        height: 400.0,
    };
    style_mut(&mut bar).background = Some([0.5, 0.5, 0.5, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([region, bar.clone()], []);
    assert_eq!(
        drawn(&scene, 2).1.len(),
        1,
        "a plain box is cut by the region"
    );

    // Nothing of the record changes but what it is: the old record and the
    // new one differ only in their classification.
    bar.source_style.escapes_parent_clip = true;
    scene.apply_delta([bar.clone()], []);
    assert!(drawn(&scene, 2).1.is_empty(), "a handle straddles the edge");

    bar.source_style.escapes_parent_clip = false;
    scene.apply_delta([bar], []);
    assert_eq!(drawn(&scene, 2).1.len(), 1, "a plain box is cut again");
}

#[test]
fn a_modal_frame_whose_record_goes_on_the_page_cuts_its_children_where_the_record_says() {
    // The frame's box is away from the page's origin, so a surface given in
    // the frame's own coordinates and the same numbers given on the page are
    // two different rectangles.
    let surface = LayoutBox {
        x: 10.0,
        y: 20.0,
        width: 200.0,
        height: 100.0,
    };
    let frame_paint = |on_page: bool| {
        Some(Arc::new(nana_ui_scene_ir::WidgetPaintOutput {
            role: nana_ui_scene_ir::VisualRole::READS_PAGE.when(on_page),
            modal_frame: Some(nana_ui_scene_ir::WidgetModalFrame {
                surface,
                body: surface,
                body_root: None,
            }),
            ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
        }))
    };
    let mut frame = node(1, None, &[2]);
    frame.layout = LayoutBox {
        x: 300.0,
        y: 40.0,
        width: 400.0,
        height: 300.0,
    };
    frame.widget_paint = frame_paint(false);
    let mut child = node(2, Some(1), &[]);
    child.layout = LayoutBox {
        x: 320.0,
        y: 70.0,
        width: 50.0,
        height: 20.0,
    };
    style_mut(&mut child).background = Some([0.5, 0.5, 0.5, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([frame.clone(), child], []);
    let own = SceneRect {
        x: 310.0,
        y: 60.0,
        width: 200.0,
        height: 100.0,
    };
    assert_eq!(
        drawn(&scene, 2).1,
        [own],
        "the surface, from the frame's box"
    );

    // Only the frame is extracted again; the child is cut by what the frame
    // hands down, which reads whether the frame's record is on the page.
    frame.widget_paint = frame_paint(true);
    scene.apply_delta([frame.clone()], []);
    assert_eq!(
        drawn(&scene, 2).1,
        [scene_rect(surface)],
        "the surface, on the page"
    );

    frame.widget_paint = frame_paint(false);
    scene.apply_delta([frame], []);
    assert_eq!(drawn(&scene, 2).1, [own]);
}

#[test]
fn a_record_on_the_page_that_moves_is_built_again() {
    // A record in its own coordinates that only moved keeps its primitives;
    // one on the page has its box in them.
    let moved = |on_page: bool| {
        let mut host = node(1, None, &[]);
        host.layout.x = 10.0;
        host.local_layout = host.layout;
        host.widget_paint = Some(Arc::new(nana_ui_scene_ir::WidgetPaintOutput {
            role: nana_ui_scene_ir::VisualRole::READS_PAGE.when(on_page),
            ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
        }));
        style_mut(&mut host).background = Some([0.5, 0.5, 0.5, 1.0]);
        let mut scene = UiScene::new();
        scene.apply_delta([host.clone()], []);
        host.layout.x = 30.0;
        host.local_layout = host.layout;
        let delta = scene.apply_delta([host], []);
        let primitive = scene.primitives().next().unwrap();
        (
            delta.stats.rebuilt_primitives,
            drawn(&scene, 1).0.x,
            scene.primitive_layout_bounds(primitive).x,
        )
    };
    assert_eq!(moved(false), (0, 30.0, 30.0), "its primitives move with it");
    assert_eq!(
        moved(true),
        (1, 30.0, 30.0),
        "its primitives are built where it is"
    );
}

/// A bare modal frame: a record that says where its surface and body are and
/// paints nothing of its own.
fn modal_frame_paint() -> Option<Arc<nana_ui_scene_ir::WidgetPaintOutput>> {
    let whole = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 80.0,
    };
    Some(Arc::new(nana_ui_scene_ir::WidgetPaintOutput {
        modal_frame: Some(nana_ui_scene_ir::WidgetModalFrame {
            surface: whole,
            body: whole,
            body_root: None,
        }),
        ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
    }))
}

#[test]
fn a_modal_frame_keeps_a_high_z_child_from_painting_over_a_later_sibling() {
    let painted = |value: u64, parent: Option<u64>, children: &[u64], z_index: i32| {
        let mut node = node(value, parent, children);
        node.z_index = z_index;
        node.source_style = ExtractedStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    background: Some(nana_ui_core::PaintColor::srgb([0.0, 0.0, 1.0, 1.0])),
                    ..Default::default()
                }
                .into(),
                z_index: (z_index != 0).then_some(z_index),
                ..Default::default()
            }),
            ..Default::default()
        };
        node
    };
    let order = |frame: bool| {
        let mut parent = painted(1, None, &[2], 0);
        if frame {
            parent.widget_paint = modal_frame_paint();
        }
        let mut scene = UiScene::new();
        scene.apply_delta(
            [
                parent,
                painted(2, Some(1), &[], 10),
                painted(3, None, &[], 0),
            ],
            [],
        );
        scene
            .primitives()
            .map(|primitive| primitive.node.get())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        order(false),
        [1, 3, 2],
        "a plain parent lets its high-z child out"
    );
    assert_eq!(
        order(true),
        [1, 2, 3],
        "a modal frame bounds the stacking of what it holds"
    );
}

#[test]
fn an_overlay_without_a_mount_of_its_own_hangs_from_the_nearest_modal_frame() {
    use nana_ui_scene_ir::VisualParent;
    let mount = |frame: bool| {
        let mut outer = node(1, None, &[2]);
        if frame {
            outer.widget_paint = modal_frame_paint();
        }
        let mut scene = UiScene::new();
        scene.apply_delta([outer, node(2, Some(1), &[3]), node(3, Some(2), &[])], []);
        let item = Arc::clone(scene.nodes.get(&id(3)).unwrap());
        effective_overlay_visual_parent(&scene.nodes, &item)
    };
    assert_eq!(mount(false), VisualParent::Root);
    assert_eq!(mount(true), VisualParent::Modal(id(1)));
}

/// Every widget slot paints the colour its painter gave it, in the space it
/// was given in. The node's own authored colours are not read back onto a
/// slot, whether or not they project onto the same sRGB value.
#[test]
fn a_widget_slot_paints_the_colour_its_painter_gave_it() {
    use nana_ui_core::PaintColor;
    use nana_ui_scene_ir::{
        WidgetBatchColors, WidgetPaintOp, WidgetPaintOutput, WidgetQuadBatch, WidgetRootSurface,
        WidgetStroke,
    };

    let wide = PaintColor::Oklch {
        l: 0.7,
        c: 0.3,
        h: Some(150.0),
        alpha: 1.0,
    };
    let linear = PaintColor::LinearScRgb {
        channels: [0.5, 0.3, 0.7],
        alpha: 1.0,
    };
    // What the component chose: the same sRGB value as the node's colour.
    let chosen = PaintColor::srgb(linear.to_srgb());
    let rect = LayoutBox {
        x: 4.0,
        y: 4.0,
        width: 8.0,
        height: 8.0,
    };

    let mut item = node(1, None, &[]);
    {
        let style = style_mut(&mut item);
        let mut colors = (*style.paint_colors).clone();
        colors.color = Some(linear);
        colors.background = Some(linear);
        colors.border = Some(linear);
        colors.selection_background = Some(linear);
        style.paint_colors = colors.into();
        style.color = Some(linear.to_srgb());
        style.background = Some(linear.to_srgb());
        style.border_color = Some(linear.to_srgb());
    }
    let mut paint = WidgetPaintOutput {
        root_surface: Some(WidgetRootSurface {
            background: Some(Some(wide)),
            border_color: Some(Some(chosen)),
            border_width: Some(1.0),
            ..Default::default()
        }),
        ..WidgetPaintOutput::with_node_text()
    };
    paint.push(
        1,
        WidgetPaintOp::QuadBatch(WidgetQuadBatch {
            bounds: rect,
            rects: Arc::from([rect]),
            colors: WidgetBatchColors::Uniform(wide),
            border: Some((wide, 1.0)),
            corner_radius: [0.0; 4],
        }),
    );
    paint.push(
        2,
        WidgetPaintOp::QuadBatch(WidgetQuadBatch {
            bounds: rect,
            rects: Arc::from([rect]),
            colors: WidgetBatchColors::Selection(chosen),
            border: None,
            corner_radius: [0.0; 4],
        }),
    );
    paint.push(
        3,
        WidgetPaintOp::QuadBatch(WidgetQuadBatch {
            bounds: rect,
            rects: Arc::from([rect]),
            colors: WidgetBatchColors::PerQuad(Arc::from([[0.1, 0.2, 0.3, 1.0]])),
            border: Some((wide, 1.0)),
            corner_radius: [0.0; 4],
        }),
    );
    paint.push(
        4,
        WidgetPaintOp::IconBatch {
            bounds: rect,
            rects: Arc::from([rect]),
            icon: test_icon_search(),
            color: Some(wide),
        },
    );
    paint.push(
        5,
        WidgetPaintOp::Stroke(WidgetStroke {
            points: vec![[0.0, 0.0], [8.0, 8.0]],
            width: 1.0,
            color: wide,
            cap: nana_ui_scene_ir::LineCap::Butt,
            dash: None,
            snap_hairline: false,
        }),
    );
    paint.push(
        6,
        WidgetPaintOp::FocusRing {
            bounds: rect,
            color: wide,
            extra_outset: 0.0,
        },
    );
    paint.push(
        7,
        WidgetPaintOp::FocusRing {
            bounds: rect,
            color: chosen,
            extra_outset: 0.0,
        },
    );
    item.widget_paint = Some(Arc::new(paint));

    let mut scene = UiScene::new();
    scene.apply_delta([item], []);
    let kind = |slot| {
        scene
            .primitive(PrimitiveId { node: id(1), slot })
            .unwrap_or_else(|| panic!("slot {slot} paints"))
            .kind
            .clone()
    };

    let ScenePrimitiveKind::Quad {
        background,
        border_color,
        ..
    } = kind(0)
    else {
        panic!("the root surface is a quad");
    };
    assert_eq!(background, Some(wide));
    assert_eq!(border_color, Some(chosen));

    let ScenePrimitiveKind::QuadBatch {
        background,
        border_color,
        ..
    } = kind(1)
    else {
        panic!("a uniform batch");
    };
    assert_eq!((background, border_color), (Some(wide), Some(wide)));

    let ScenePrimitiveKind::QuadBatch { background, .. } = kind(2) else {
        panic!("a selection batch");
    };
    assert_eq!(background, Some(chosen));

    let ScenePrimitiveKind::QuadColorBatch {
        colors,
        border_color,
        ..
    } = kind(3)
    else {
        panic!("a per-quad batch");
    };
    assert_eq!(colors, vec![[0.1, 0.2, 0.3, 1.0]]);
    assert_eq!(border_color, Some(wide));

    let ScenePrimitiveKind::IconBatch { color, .. } = kind(4) else {
        panic!("an icon batch");
    };
    assert_eq!(color, Some(wide));

    let ScenePrimitiveKind::Stroke { color, .. } = kind(5) else {
        panic!("a stroke");
    };
    assert_eq!(color, wide);

    for (slot, expected) in [(6, wide), (7, chosen)] {
        let ScenePrimitiveKind::Quad {
            background,
            border_color,
            ..
        } = kind(slot)
        else {
            panic!("a focus ring is a quad");
        };
        assert_eq!(background, None);
        assert_eq!(border_color, Some(expected), "slot {slot}");
    }
}

#[test]
fn inline_gpu_delta_detects_payload_bounds_and_transition_changes() {
    #[derive(Debug, PartialEq)]
    struct TestInlinePayload(u32);

    let mut scene = UiScene::new();
    let mut item = node(1, None, &[]);
    item.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 40.0,
        height: 40.0,
    };
    item.custom_render = Some(SceneGpuNode::InlineGpu(InlineGpuNode::new(
        TestInlinePayload(1),
    )));

    scene.apply_delta([item.clone()], []);
    let read_inline = |scene: &UiScene| {
        scene
            .primitives()
            .find_map(|p| {
                if p.id.node == id(1)
                    && let ScenePrimitiveKind::InlineGpu { node } = &p.kind
                {
                    Some(node.clone())
                } else {
                    None
                }
            })
            .expect("inline gpu primitive")
    };
    assert_eq!(
        read_inline(&scene).downcast_ref::<TestInlinePayload>(),
        Some(&TestInlinePayload(1))
    );

    // Payload update must invalidate non_placement_hash and replace the retained node.
    item.custom_render = Some(SceneGpuNode::InlineGpu(InlineGpuNode::new(
        TestInlinePayload(2),
    )));
    scene.apply_delta([item.clone()], []);
    assert_eq!(
        read_inline(&scene).downcast_ref::<TestInlinePayload>(),
        Some(&TestInlinePayload(2))
    );

    // `ink_bounds` and `transition_until` updates must also trigger delta materialization.
    let updated_bounds = Some(nana_ui_core::LogicalRect::new(2.0, 4.0, 24.0, 16.0));
    let updated_transition = Some(std::time::Duration::from_millis(75));
    item.custom_render = Some(SceneGpuNode::InlineGpu(
        InlineGpuNode::new(TestInlinePayload(2))
            .with_ink_bounds(updated_bounds)
            .with_transition_until(updated_transition),
    ));
    scene.apply_delta([item], []);
    let retained = read_inline(&scene);
    assert_eq!(
        retained.downcast_ref::<TestInlinePayload>(),
        Some(&TestInlinePayload(2))
    );
    assert_eq!(retained.ink_bounds, updated_bounds);
    assert_eq!(retained.transition_until, updated_transition);
}

#[cfg(debug_assertions)]
mod change;
mod classification;
#[cfg(debug_assertions)]
mod rows;

/// A node first built while invisible holds the clips of the parent chain it
/// was built under as inherited, so showing it later under a moved clipping
/// parent replaces that chain rather than stacking the new one on the stale.
#[test]
fn node_built_invisible_takes_the_moved_parent_clip_when_shown() {
    let parent_at = |x: f32, opacity: f32| {
        let mut parent = node(1, None, &[2]);
        parent.layout = LayoutBox {
            x,
            y: 0.0,
            width: 100.0,
            height: 80.0,
        };
        parent.local_layout = parent.layout;
        let layout = Arc::make_mut(&mut parent.source_style.layout);
        layout.overflow_x = nana_ui_core::OverflowSpec::Hidden;
        layout.overflow_y = nana_ui_core::OverflowSpec::Hidden;
        layout.opacity = Some(opacity);
        parent
    };
    let mut child = node(2, Some(1), &[]);
    child.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 60.0,
        height: 40.0,
    };
    style_mut(&mut child).background = Some([1.0, 1.0, 1.0, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([parent_at(0.0, 0.0), child], []);
    assert!(scene.primitives().all(|primitive| primitive.node != id(2)));

    scene.apply_delta([parent_at(30.0, 1.0)], []);
    let shown = scene
        .primitives()
        .find(|primitive| primitive.node == id(2))
        .expect("the child is shown");
    let clips: Vec<_> = shown.clips.iter().map(|clip| clip.bounds).collect();
    assert_eq!(clips.len(), 1, "one parent clip, none stale: {clips:?}");
    assert_eq!(clips[0].x, 30.0, "the moved parent's clip: {clips:?}");
}

#[test]
fn repaint_after_placement_restoration_keeps_geometry_correct() {
    let viewport = SceneRect {
        x: 0.,
        y: 0.,
        width: 400.,
        height: 400.,
    };
    let mut scene = UiScene::new();
    let mut root = node(1, None, &[2]);
    root.local_layout = root.layout;
    let leaf = |red, y| {
        let mut leaf = filled(2, Some(1), [red, 0., 0., 1.]);
        leaf.layout_frame = nana_ui_scene_ir::LayoutFrame::Parent;
        leaf.local_layout = leaf.layout;
        leaf.layout.y = y;
        leaf.local_layout.y = 0.;
        leaf
    };
    scene.apply_delta([root.clone(), leaf(0., 0.)], []);
    for y in [0., 22., 0., 12., 0.] {
        root.layout.y = y;
        root.local_layout = root.layout;
        scene.apply_delta([root.clone()], []);
        // Materialize the full projection before the next delta takes it out
        // of SceneDerived. Rebuilding this paint-only record must use the
        // pass-local placement resolver instead of constructing a transient
        // projection which store_derived would overwrite.
        assert_eq!(scene.node_layout_bounds(id(2)).unwrap().y, y);
        // Refresh the retained extraction's page box after the ancestor
        // move. Only the following deltas change paint alone.
        scene.apply_delta([leaf(0., y)], []);
        let expected = scene.visible_operations(viewport).unwrap();
        assert!(!expected.is_empty());
        assert!(y == 0. || scene.placement_live);
        for red in [1., 0.] {
            derived_counts::take();
            scene.apply_delta([leaf(red, y)], []);
            let update = derived_counts::take();
            assert_eq!(update.delta.runs, 1);
            assert_eq!(
                update.delta.projection.built_inside, 0,
                "{y} {red} {update:?}"
            );
            assert_eq!(update.delta.projection.kept, 1);
            assert_eq!(scene.visible_operations(viewport).unwrap(), expected);
            assert_eq!(scene.node_layout_bounds(id(2)).unwrap().y, y);
            let read = derived_counts::take();
            assert_eq!(read.lazy_projection.from_nothing, 0);
            assert_eq!(read.lazy_writes.built, 0);
        }
    }
}

#[test]
fn sparse_placement_matches_dense_and_cold_coordinates() {
    // Query children first. The large x offsets distinguish the runtime's
    // parent-first f32 additions from a sum accumulated toward the root.
    let frames = [
        (LayoutFrame::Page, 16777216., 3.),
        (LayoutFrame::Parent, -16777216., 5.),
        (LayoutFrame::Block(id(2)), 1., 7.),
        (LayoutFrame::Block(id(2)), 2., 9.),
        (LayoutFrame::Block(id(99)), 0., 0.),
        (LayoutFrame::Block(id(6)), 4., 6.),
        (LayoutFrame::Block(id(8)), 1., 2.),
        (LayoutFrame::Block(id(7)), 3., 4.),
    ];
    let mut scene = UiScene::new();
    scene.placement_live = true;
    scene.nodes = frames
        .into_iter()
        .enumerate()
        .map(|(i, (frame, x, y))| {
            let mut n = node(i as u64 + 1, (i == 1).then_some(1), &[]);
            n.layout_frame = frame;
            n.local_layout.x = x;
            n.local_layout.y = y;
            n.layout.x = 12.;
            n.layout.y = 34.;
            (n.id, Arc::new(n))
        })
        .collect();
    let order = [3, 4, 2, 1, 5, 6, 7, 8].map(id);
    let nodes = order.map(|k| scene.nodes[&k].clone());
    let tables = scene.fill_projection(None, super::rows::StaleRows::default());
    let dense = order.map(|k| tables.placed_origin(k).expect("a held node"));
    let expected: [[f32; 2]; 8] = [
        [1., 15.],
        [2., 17.],
        [0., 8.],
        [16777216., 3.],
        [12., 34.],
        [4., 6.],
        [4., 6.],
        [3., 4.],
    ];
    scene.rebuild_scratch.begin();
    for (i, n) in nodes.iter().enumerate() {
        let point = expected[i].map(f32::to_bits);
        assert_eq!(dense[i].map(f32::to_bits), point);
        assert_eq!(
            scene.rebuild_origin(n).map(f32::to_bits),
            placement::placed_origin_uncached(&scene.nodes, n).map(f32::to_bits)
        );
        if i < 5 {
            assert_eq!(scene.rebuild_origin(n).map(f32::to_bits), point);
        }
    }
    scene.rebuild_scratch.end();
}

#[test]
fn placement_depth_limit_keeps_the_two_existing_fallbacks() {
    let mut scene = UiScene::new();
    scene.placement_live = true;
    let limit = MAX_ANCESTOR_DEPTH as u64;
    scene.nodes = (1..=limit + 1)
        .map(|i| {
            let mut n = node(i, None, &[]);
            n.local_layout.y = 1.;
            n.layout_frame = LayoutFrame::Block(id(i + 1));
            (n.id, Arc::new(n))
        })
        .collect();
    let leaf = scene.nodes[&id(1)].clone();
    // The full table stops at zero. Single reads include the cutoff box.
    let tables = scene.fill_projection(None, super::rows::StaleRows::default());
    assert_eq!(tables.placed_origin(id(1)).unwrap()[1], limit as f32);
    assert_eq!(
        placement::placed_origin_uncached(&scene.nodes, &leaf)[1],
        limit as f32 + 1.
    );
    scene.rebuild_scratch.begin();
    assert_eq!(scene.rebuild_origin(&leaf)[1], limit as f32 + 1.);
    scene.rebuild_scratch.end();
}

#[test]
fn placement_memo_preserves_query_order_on_limit_and_cycles() {
    let limit = MAX_ANCESTOR_DEPTH as u64;
    let build = || {
        let mut scene = UiScene::new();
        scene.placement_live = true;
        scene.nodes = (1..=limit + 1)
            .map(|i| {
                let mut n = node(i, None, &[]);
                n.local_layout.y = 1.;
                n.layout.y = 10.;
                n.layout_frame = LayoutFrame::Block(id(i + 1));
                (n.id, Arc::new(n))
            })
            .collect();
        scene
    };
    let mut forward = build();
    let pre = forward.nodes[&id(10)].clone();
    let leaf = forward.nodes[&id(1)].clone();
    let cold_pre = placement::placed_origin_uncached(&forward.nodes, &pre);
    let cold_leaf = placement::placed_origin_uncached(&forward.nodes, &leaf);
    forward.rebuild_scratch.begin();
    assert_eq!(forward.rebuild_origin(&pre), cold_pre);
    assert_eq!(forward.rebuild_origin(&leaf), cold_leaf);
    forward.rebuild_scratch.end();

    let mut backward = build();
    backward.rebuild_scratch.begin();
    assert_eq!(backward.rebuild_origin(&leaf), cold_leaf);
    assert_eq!(backward.rebuild_origin(&pre), cold_pre);
    backward.rebuild_scratch.end();

    let mut cyclic = UiScene::new();
    cyclic.placement_live = true;
    cyclic.nodes = (1..=3)
        .map(|i| {
            let mut n = node(i, None, &[]);
            n.local_layout.y = 1.;
            n.layout.y = 10.;
            n.layout_frame = LayoutFrame::Block(id(i % 3 + 1));
            (n.id, Arc::new(n))
        })
        .collect();
    let expected: Vec<_> = (1..=3)
        .map(|i| placement::placed_origin_uncached(&cyclic.nodes, &cyclic.nodes[&id(i)]))
        .collect();
    for order in [[1, 2, 3], [3, 2, 1]] {
        cyclic.rebuild_scratch.begin();
        for value in order {
            let node = cyclic.nodes[&id(value)].clone();
            assert_eq!(
                cyclic.rebuild_origin(&node)[1],
                expected[(value - 1) as usize][1]
            );
        }
        cyclic.rebuild_scratch.end();
    }
}

#[test]
fn rebuilding_reads_share_the_pass_origin_memo() {
    let depth = 32;
    let mut records = Vec::new();
    for value in 1..=depth {
        let parent = (value < depth).then_some(value + 1);
        let mut record = node(value, parent, &[]);
        record.layout_frame = if value == depth {
            LayoutFrame::Page
        } else {
            LayoutFrame::Parent
        };
        record.local_layout.y = 1.0;
        record.layout.y = 10.0;
        if value == 1 {
            Arc::make_mut(&mut record.source_style.layout).position =
                nana_ui_core::PositionSpec::Sticky;
            Arc::make_mut(&mut record.source_style.layout).offset_top =
                Some(nana_ui_core::LengthSpec::Px(10.0));
        }
        records.push(record);
    }
    let mut scene = UiScene::new();
    scene.placement_live = true;
    let mut nodes = SceneNodes::default();
    for record in &records {
        let meta = SceneNodeMeta::from_extracted(record);
        nodes.insert(meta.id, Arc::new(meta));
    }
    scene.nodes = nodes;
    let leaf = scene.nodes[&id(1)].clone();
    scene.rebuild_scratch.begin();
    let _ = placement::take_uncached_origin_walks();
    let page_layout = scene.rebuild_layout(&leaf);
    let _ = scene.rebuild_logical_transform(&leaf, page_layout, false, None);
    let _ = scene.ancestor_state_mut(&leaf);
    assert_eq!(
        placement::take_uncached_origin_walks(),
        0,
        "rebuilding reads escaped the pass memo"
    );
    scene.rebuild_scratch.end();
}

#[test]
fn shared_origin_runs_move_in_order_and_fold_at_the_history_limit() {
    let mut root = node(1, None, &[2, 3]);
    root.kind = Arc::new(NodeKind::Document);
    root.local_layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 80.0,
    };
    let row = |raw, y| {
        let mut entry = node(raw, Some(1), &[]);
        entry.layout_frame = nana_ui_scene_ir::LayoutFrame::Parent;
        entry.local_layout = LayoutBox {
            x: 5.0,
            y,
            width: 90.0,
            height: 20.0,
        };
        entry.layout = LayoutBox {
            x: 5.0,
            y,
            width: 90.0,
            height: 20.0,
        };
        entry
    };
    let mut scene = UiScene::new();
    scene.apply_delta([root, row(2, 0.0), row(3, 20.0)], []);
    scene
        .visible_operations(SceneRect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 80.0,
        })
        .unwrap();
    let members: Arc<[StableNodeId]> = [id(2), id(3)].into();

    let stream = scene.scene_stream_id();
    let revision = scene.damage_revision();
    let first = nana_ui_scene_ir::ExtractedMoveRun {
        id: 7,
        members: Arc::clone(&members),
        delta: [0.0, 2.0],
    };
    scene.apply_delta_with_move_runs([], [], [first], [], []);
    assert!(
        scene.damage_since(stream, revision).is_some(),
        "an exact run reports bounded damage instead of invalidating everything"
    );
    assert_eq!(scene.node_layout_bounds(id(2)).unwrap().y, 2.0);
    assert_eq!(scene.node_layout_bounds(id(3)).unwrap().y, 22.0);
    assert_eq!(
        scene.nodes[&id(2)].local_layout.y,
        0.0,
        "members retain their base until materialization"
    );
    assert_eq!(scene.nodes[&id(2)].effective_local_layout().y, 2.0);

    // Exactly eight pending additions materialize in order.
    for step in 0..7 {
        let revision = scene.damage_revision();
        scene.apply_delta_with_move_runs(
            [],
            [],
            [nana_ui_scene_ir::ExtractedMoveRun {
                id: 7,
                members: if step == 0 {
                    [id(2), id(3)].into()
                } else {
                    Arc::clone(&members)
                },
                delta: [0.0, if step == 0 { -2.0 } else { 1.0 }],
            }],
            [],
            [],
        );
        assert!(scene.damage_since(stream, revision).is_some());
    }
    assert_eq!(scene.node_layout_bounds(id(2)).unwrap().y, 6.0);
    assert_eq!(scene.node_layout_bounds(id(3)).unwrap().y, 26.0);
    assert_eq!(scene.move_runs.run_ids().count(), 0);
    assert_eq!(scene.nodes[&id(2)].local_layout.y, 6.0);
    assert_eq!(scene.nodes[&id(3)].local_layout.y, 26.0);
}

#[test]
fn a_run_with_an_own_primitive_falls_back_to_ordinary_moves() {
    let mut root = node(1, None, &[2, 3]);
    root.kind = Arc::new(NodeKind::Document);
    root.local_layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 80.0,
    };
    let mut text = text_node(2, 1, "Owned text");
    text.layout_frame = nana_ui_scene_ir::LayoutFrame::Parent;
    text.local_layout = LayoutBox {
        x: 0.0,
        y: 10.0,
        width: 80.0,
        height: 20.0,
    };
    text.layout = LayoutBox {
        x: 0.0,
        y: 10.0,
        width: 80.0,
        height: 20.0,
    };
    let mut plain = node(3, Some(1), &[]);
    plain.layout_frame = nana_ui_scene_ir::LayoutFrame::Parent;
    plain.local_layout = LayoutBox {
        x: 0.0,
        y: 30.0,
        width: 80.0,
        height: 20.0,
    };
    plain.layout = plain.local_layout;
    let mut scene = UiScene::new();
    scene.apply_delta([root, text, plain], []);
    assert!(scene.node_primitive_count(id(2)) > 0);
    let members: Arc<[StableNodeId]> = [id(2), id(3)].into();
    scene.apply_delta_with_move_runs(
        [],
        [],
        [nana_ui_scene_ir::ExtractedMoveRun {
            id: 9,
            members,
            delta: [0.0, 3.0],
        }],
        [],
        [],
    );
    assert_eq!(scene.node_layout_bounds(id(2)).unwrap().y, 13.0);
    assert_eq!(scene.node_layout_bounds(id(3)).unwrap().y, 33.0);
    assert_eq!(scene.move_runs.run_ids().count(), 0);
}

/// Two layout passes in one frame send one run twice. A run that cannot
/// share its placement moves its members by both, as a shared one does.
#[test]
fn a_run_sent_twice_in_one_delta_falls_back_by_both_moves() {
    let mut root = node(1, None, &[2, 3]);
    root.kind = Arc::new(NodeKind::Document);
    root.local_layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 300.0,
    };
    let placed = |mut entry: ExtractedNode, y: f32| {
        entry.layout_frame = nana_ui_scene_ir::LayoutFrame::Parent;
        entry.local_layout = LayoutBox {
            x: 0.0,
            y,
            width: 80.0,
            height: 20.0,
        };
        entry.layout = entry.local_layout;
        entry
    };
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            root,
            placed(text_node(2, 1, "Owned text"), 10.0),
            placed(node(3, Some(1), &[]), 30.0),
        ],
        [],
    );
    let members: Arc<[StableNodeId]> = [id(2), id(3)].into();
    let run = |delta| nana_ui_scene_ir::ExtractedMoveRun {
        id: 9,
        members: Arc::clone(&members),
        delta: [0.0, delta],
    };
    scene.apply_delta_with_move_runs([], [], [run(134.0), run(-18.0)], [], []);
    assert_eq!(
        scene.move_runs.run_ids().count(),
        0,
        "a member that paints keeps the run off the shared path"
    );
    assert_eq!(scene.node_layout_bounds(id(2)).unwrap().y, 126.0);
    assert_eq!(scene.node_layout_bounds(id(3)).unwrap().y, 146.0);
}

#[test]
fn reusing_a_run_id_with_other_members_rebuilds_culling_ranges() {
    let mut root = node(1, None, &[2, 3, 4, 5]);
    root.kind = Arc::new(NodeKind::Document);
    root.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 300.0,
    };
    let row = |value: u64, y: f32, text: u64| {
        let mut row = node(value, Some(1), &[text]);
        row.layout_frame = LayoutFrame::Parent;
        row.layout = LayoutBox {
            x: 0.0,
            y,
            width: 100.0,
            height: 20.0,
        };
        row.local_layout = row.layout;
        let mut label = text_node(text, value, "row");
        label.layout_frame = LayoutFrame::Parent;
        label.layout = LayoutBox {
            x: 5.0,
            y: y + 2.0,
            width: 40.0,
            height: 16.0,
        };
        label.local_layout = LayoutBox {
            x: 5.0,
            y: 2.0,
            width: 40.0,
            height: 16.0,
        };
        (row, label)
    };
    let (row2, label2) = row(2, 0.0, 10);
    let (row3, label3) = row(3, 30.0, 11);
    let (row4, label4) = row(4, 60.0, 12);
    let (row5, label5) = row(5, 90.0, 13);
    let mut scene = UiScene::new();
    scene.apply_delta(
        [root, row2, row3, row4, row5, label2, label3, label4, label5],
        [],
    );
    let _ = scene
        .visible_operations(SceneRect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 300.0,
        })
        .unwrap();

    let first: Arc<[StableNodeId]> = [id(2), id(3)].into();
    scene.apply_delta_with_move_runs(
        [],
        [],
        [nana_ui_scene_ir::ExtractedMoveRun {
            id: 7,
            members: first,
            delta: [0.0, 10.0],
        }],
        [],
        [],
    );
    assert_eq!(scene.node_layout_bounds(id(2)).unwrap().y, 10.0);
    assert_eq!(scene.node_layout_bounds(id(3)).unwrap().y, 40.0);
    assert_eq!(scene.node_layout_bounds(id(4)).unwrap().y, 60.0);
    assert_eq!(scene.node_layout_bounds(id(5)).unwrap().y, 90.0);

    let second: Arc<[StableNodeId]> = [id(4), id(5)].into();
    scene.apply_delta_with_move_runs(
        [],
        [],
        [nana_ui_scene_ir::ExtractedMoveRun {
            id: 7,
            members: second,
            delta: [0.0, 20.0],
        }],
        [],
        [],
    );
    assert_eq!(scene.node_layout_bounds(id(2)).unwrap().y, 10.0);
    assert_eq!(scene.node_layout_bounds(id(3)).unwrap().y, 40.0);
    assert_eq!(scene.node_layout_bounds(id(4)).unwrap().y, 80.0);
    assert_eq!(scene.node_layout_bounds(id(5)).unwrap().y, 110.0);
    for (text, y) in [(10, 12.0), (11, 42.0), (12, 82.0), (13, 112.0)] {
        let visible = scene
            .visible_operations(SceneRect {
                x: 0.0,
                y,
                width: 200.0,
                height: 1.0,
            })
            .unwrap();
        assert!(
            visible.iter().any(|operation| {
                let primitive = match operation {
                    RenderOperation::Draw(id) | RenderOperation::InvokeCustom(id) => *id,
                };
                scene
                    .primitive(primitive)
                    .is_some_and(|primitive| primitive.node == id(text))
            }),
            "row text {text} is visible at its new position"
        );
    }
}

#[test]
fn a_changed_parent_transform_rejects_a_new_run_in_the_same_delta() {
    let mut root = node(1, None, &[2]);
    root.kind = Arc::new(NodeKind::Document);
    root.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 200.0,
    };
    let mut parent = node(2, Some(1), &[3, 4]);
    parent.layout_frame = LayoutFrame::Parent;
    parent.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };
    parent.local_layout = parent.layout;
    let row = |value: u64, y: f32, text: u64| {
        let mut row = node(value, Some(2), &[text]);
        row.layout_frame = LayoutFrame::Parent;
        row.layout = LayoutBox {
            x: 0.0,
            y,
            width: 80.0,
            height: 20.0,
        };
        row.local_layout = row.layout;
        let mut label = text_node(text, value, "row");
        label.layout_frame = LayoutFrame::Parent;
        label.layout = LayoutBox {
            x: 4.0,
            y: y + 2.0,
            width: 40.0,
            height: 16.0,
        };
        label.local_layout = LayoutBox {
            x: 4.0,
            y: 2.0,
            width: 40.0,
            height: 16.0,
        };
        (row, label)
    };
    let (row3, label3) = row(3, 0.0, 10);
    let (row4, label4) = row(4, 30.0, 11);
    let mut scene = UiScene::new();
    scene.apply_delta([root, parent.clone(), row3, row4, label3, label4], []);
    let _ = scene
        .visible_operations(SceneRect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        })
        .unwrap();

    let mut changed = parent;
    changed.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            transforms: nana_ui_core::TransformStyle {
                transform: Some(nana_ui_core::PaintTransform {
                    a: 0.0,
                    b: 1.0,
                    c: -1.0,
                    d: 0.0,
                    e: 0.0,
                    f: 0.0,
                }),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    scene.apply_delta_with_move_runs(
        [changed],
        [],
        [nana_ui_scene_ir::ExtractedMoveRun {
            id: 9,
            members: [id(3), id(4)].into(),
            delta: [0.0, 10.0],
        }],
        [],
        [],
    );
    assert_eq!(
        scene.move_runs.run_ids().count(),
        0,
        "a parent transform change in the same delta rejects the new run"
    );
    assert_eq!(scene.node_layout_bounds(id(3)).unwrap().y, 10.0);
    assert_eq!(scene.node_layout_bounds(id(4)).unwrap().y, 40.0);
}

#[test]
fn duplicate_run_members_fall_back_and_move_once() {
    let mut root = node(1, None, &[2, 3]);
    root.kind = Arc::new(NodeKind::Document);
    root.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };
    let row = |value: u64, y: f32| {
        let mut row = node(value, Some(1), &[]);
        row.layout_frame = LayoutFrame::Parent;
        row.layout = LayoutBox {
            x: 0.0,
            y,
            width: 80.0,
            height: 20.0,
        };
        row.local_layout = row.layout;
        row
    };
    let mut scene = UiScene::new();
    scene.apply_delta([root, row(2, 0.0), row(3, 30.0)], []);
    scene.apply_delta_with_move_runs(
        [],
        [],
        [nana_ui_scene_ir::ExtractedMoveRun {
            id: 12,
            members: [id(2), id(2), id(3), id(3)].into(),
            delta: [0.0, 5.0],
        }],
        [],
        [],
    );
    assert_eq!(scene.move_runs.run_ids().count(), 0);
    assert_eq!(scene.node_layout_bounds(id(2)).unwrap().y, 5.0);
    assert_eq!(scene.node_layout_bounds(id(3)).unwrap().y, 35.0);
}

#[test]
fn shared_run_under_a_shifted_parent_uses_member_page_origins() {
    let parent_y = -236.875_76_f32;
    let row3_y = 92.73069_f32;
    let row4_y = 40.0_f32;
    let delta_y = 9.663_132_f32;
    let child_offset = 13.37_f32;
    let mut root = node(1, None, &[2]);
    root.kind = Arc::new(NodeKind::Document);
    root.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 400.0,
        height: 400.0,
    };
    let mut parent = node(2, Some(1), &[3, 4]);
    parent.layout_frame = LayoutFrame::Parent;
    parent.layout = LayoutBox {
        x: 0.0,
        y: parent_y,
        width: 200.0,
        height: 400.0,
    };
    parent.local_layout = parent.layout;
    let row = |value: u64, local_y: f32, text: u64| {
        let mut row = node(value, Some(2), &[text]);
        row.layout_frame = LayoutFrame::Parent;
        row.layout = LayoutBox {
            x: 0.0,
            y: parent_y + local_y,
            width: 160.0,
            height: 20.0,
        };
        row.local_layout = LayoutBox {
            x: 0.0,
            y: local_y,
            width: 160.0,
            height: 20.0,
        };
        let mut label = text_node(text, value, "row");
        label.layout_frame = LayoutFrame::Parent;
        label.layout = LayoutBox {
            x: row.layout.x + child_offset,
            y: row.layout.y + 2.0,
            width: 40.0,
            height: 16.0,
        };
        label.local_layout = LayoutBox {
            x: child_offset,
            y: 2.0,
            width: 40.0,
            height: 16.0,
        };
        (row, label)
    };
    let (row3, label3) = row(3, row3_y, 10);
    let (row4, label4) = row(4, row4_y, 11);
    let mut scene = UiScene::new();
    scene.apply_delta([root, parent, row3, row4, label3, label4], []);
    let viewport = SceneRect {
        x: -300.0,
        y: -300.0,
        width: 600.0,
        height: 600.0,
    };
    let before = scene.visible_operations(viewport).unwrap();
    assert!(!before.is_empty());

    scene.apply_delta_with_move_runs(
        [],
        [],
        [nana_ui_scene_ir::ExtractedMoveRun {
            id: 20,
            members: [id(3), id(4)].into(),
            delta: [0.0, delta_y],
        }],
        [],
        [],
    );
    let expected3 = parent_y + (row3_y + delta_y);
    let expected4 = parent_y + (row4_y + delta_y);
    assert_eq!(
        scene.node_layout_bounds(id(3)).unwrap().y.to_bits(),
        expected3.to_bits()
    );
    assert_eq!(
        scene.node_layout_bounds(id(4)).unwrap().y.to_bits(),
        expected4.to_bits()
    );
    assert_eq!(
        scene.visible_operations(viewport).unwrap().len(),
        before.len()
    );
}
