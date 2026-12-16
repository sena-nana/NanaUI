use nana_ui_core::{UI_METRICS, type_scale};
use std::sync::Arc;

use nana_ui_runtime::scene_contract::ComponentTextRegion;
use nana_ui_runtime::{
    ComputedStyle, CustomRenderNode, LayoutBox, NodeKind, NodeStyle, TextContent, TextMatchMarker,
};

use super::*;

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

fn set_text_input_paint(input: &mut ExtractedNode, geometry: &nana_ui_runtime::TextInputGeometry) {
    let padding = input
        .source_style
        .layout
        .resolved_padding_against(Some(input.layout.width));
    let border = input.source_style.layout.resolved_border_width();
    input.widget_paint = Some(Arc::new(
        nana_ui_runtime::TextInputVisual::paint_with_geometry(
            geometry,
            input.layout,
            padding,
            border,
        ),
    ));
}

/// The op a component pushes for a label in its own typography: the node's
/// text placed in that style when `node_text` is the label, else a run of
/// the component's own.
fn styled_node_text(
    slot: u64,
    text: nana_ui_runtime::scene_contract::WidgetText,
    adopt: nana_ui_runtime::scene_contract::NodeTextAdopt,
    clip: nana_ui_runtime::scene_contract::NodeTextClip,
    node_text: Option<&str>,
) -> nana_ui_runtime::scene_contract::WidgetTaggedOp {
    nana_ui_runtime::scene_contract::WidgetNodeText {
        bounds: nana_ui_runtime::scene_contract::NodeTextBounds::At(text.bounds),
        clip,
        adopt,
        style: Some(Box::new(
            nana_ui_runtime::scene_contract::WidgetTextStyleOverride {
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
            },
        )),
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
        layout_frame: nana_ui_runtime::LayoutFrame::Page,
        scroll_offset: nana_ui_runtime::ScrollOffset::default(),
        source_style: NodeStyle::default(),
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
fn unlabeled_spinner_centers_in_the_node_labeled_spinner_stays_leading() {
    use nana_ui_runtime::scene_contract::{WidgetPaintCtx, WidgetVisual as _};
    use nana_ui_runtime::{SpinnerVisual, UiWorld};

    let world = UiWorld::new();
    let theme = world.theme();
    let style_model = world.style_model();
    let paint_spinner = |id, width, height, label: &str, size| {
        let bounds = LayoutBox {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        let style = ComputedStyle::default();
        let source_style = NodeStyle::default();
        Arc::new(
            SpinnerVisual {
                label: Arc::from(label),
                size,
                phase: 0.0,
            }
            .paint(&WidgetPaintCtx {
                id,
                world: &world,
                bounds,
                content: bounds,
                style: &style,
                source_style: &source_style,
                style_model,
                theme,
                chrome_radii: Default::default(),
            }),
        )
    };

    let mut cover = node(1, None, &[]);
    cover.layout = LayoutBox {
        x: 10.0,
        y: 20.0,
        width: 160.0,
        height: 90.0,
    };
    cover.widget_paint = Some(paint_spinner(cover.id, 160.0, 90.0, "", 28.0));
    let mut caption = node(2, None, &[]);
    caption.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 120.0,
        height: 14.0,
    };
    caption.widget_paint = Some(paint_spinner(caption.id, 120.0, 14.0, "Loading", 14.0));
    let mut scene = UiScene::new();
    scene.apply_delta([cover, caption], []);
    assert_eq!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 3
            })
            .map(|primitive| scene.primitive_layout_bounds(primitive))
            .unwrap(),
        SceneRect {
            x: 76.0,
            y: 51.0,
            width: 28.0,
            height: 28.0,
        }
    );
    assert_eq!(
        scene
            .primitive(PrimitiveId {
                node: id(2),
                slot: 3
            })
            .map(|primitive| scene.primitive_layout_bounds(primitive))
            .unwrap(),
        SceneRect {
            x: 0.0,
            y: 0.0,
            width: 14.0,
            height: 14.0,
        }
    );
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
    first.custom_render = Some(CustomRenderNode::new("nana.host-texture", "preview", 1));
    scene.apply_delta([first.clone()], []);
    let with_texture = scene.frame_plan().unwrap();
    assert!(!Arc::ptr_eq(&plan, &with_texture));
    first.custom_render.as_mut().unwrap().revision = 2;
    scene.apply_delta([first.clone()], []);
    assert!(Arc::ptr_eq(&with_texture, &scene.frame_plan().unwrap()));
    // The same slot, drawn by a different renderer against a different
    // resource: the plan names custom nodes by those two, so it has to be
    // compiled again even though nothing was added or dropped.
    first.custom_render = Some(CustomRenderNode::new("nana.gpu-view", "camera", 1));
    scene.apply_delta([first.clone()], []);
    let rebound = scene.frame_plan().unwrap();
    assert!(
        !Arc::ptr_eq(&with_texture, &rebound),
        "rebinding a custom node must recompile the plan"
    );
    first.custom_render = Some(CustomRenderNode::new("nana.host-texture", "preview", 2));
    scene.apply_delta([first.clone()], []);
    assert!(!Arc::ptr_eq(&rebound, &scene.frame_plan().unwrap()));
    let mut second = node(2, None, &[]);
    second.custom_render = first.custom_render.clone();
    scene.apply_delta([second], []);
    scene.frame_plan().unwrap();
    first.custom_render.as_mut().unwrap().revision = 3;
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
    handle.source_style.painter = Some(escaping_painter());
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
    labeled.text_spans = vec![nana_ui_runtime::scene_contract::ExtractedTextSpan {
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
    labeled.source_style = NodeStyle {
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
fn text_input_clip_em_padding_uses_computed_font_size() {
    let mut input = node(1, None, &[]);
    input.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 80.0,
    };
    input.source_style = NodeStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            font_size: Some(32.0),
            padding: Some(nana_ui_core::LengthSpec::Em(1.0)),
            ..Default::default()
        }),
        ..Default::default()
    };
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 32.0,
                y: 32.0,
                width: 136.0,
                height: 16.0,
            },
            content: nana_ui_runtime::TextValue::from("hi"),
            color: Some([1.0; 4].into()),
            font_size: 32.0,
            font_weight: None,
        },
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        occurrence_markers: Vec::new(),
        drop_indicator: None,
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        steppers: None,
        minimap: None,
        sticky_line: None,
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        indent_guides: Vec::new(),
        line_labels: Vec::new(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
    };
    set_text_input_paint(&mut input, &geometry);
    let mut scene = UiScene::new();
    scene.apply_delta([input], []);
    let text = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 2,
        })
        .expect("text input text");
    assert_eq!(text.clips.len(), 1);
    assert_eq!(
        text.clips[0].bounds,
        SceneRect {
            x: 32.0,
            y: 32.0,
            width: 136.0,
            height: 16.0,
        },
        "1em padding at font-size 32px must clip the field 32px inset, not 16px"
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
            child.custom_render = Some(CustomRenderNode::new(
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
    root.source_style = NodeStyle {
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
    child.custom_render = Some(CustomRenderNode::new("host-texture", "preview", 3));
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
    changed_child.custom_render = Some(CustomRenderNode::new("host-texture", "preview", 4));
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
    option.source_style = NodeStyle {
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
    let mut paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    paint.push(
        2,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
            nana_ui_runtime::scene_contract::WidgetText {
                bounds: LayoutBox {
                    x: 29.0,
                    y: 0.0,
                    width: 57.0,
                    height: 26.0,
                },
                content: nana_ui_runtime::TextValue::from("Preview"),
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
                spans: nana_ui_runtime::scene_contract::WidgetTextSpans::None,
                preserve_lines: None,
                line_height: None,
                tabular_nums: false,
                ..Default::default()
            },
        ),
    );
    paint.push(
        3,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
            nana_ui_runtime::scene_contract::WidgetIcon {
                bounds: LayoutBox {
                    x: 10.0,
                    y: 6.0,
                    width: 14.0,
                    height: 14.0,
                },
                glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Icon(
                    nana_ui_core::Icon::Search,
                ),
                color: Some([0.8, 0.8, 0.8, 1.0].into()),
                align_to_adjacent_text: false,
            },
        ),
    );
    paint.push(
        7,
        nana_ui_runtime::scene_contract::WidgetPaintOp::FocusRing {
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
        ScenePrimitiveKind::Text { ref content, wrap: false, .. } if content == "Preview"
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
        Some(nana_ui_core::Icon::Search)
    );
}

/// Issue #101 F1: framework chrome follows the installed theme.
///
/// A menu surface's corner radius is painted by the Scene for a node that
/// never authored one, so it used to come from the `UI_METRICS` constant and
/// a themed radius could not reach it. It is now the menu recipe's radius
/// tier, resolved against the metrics of the theme the node is painted
/// under, and this is the assertion that the Scene paints the value it was
/// given rather than a constant it looked up.
#[test]
fn a_menu_surface_paints_the_radius_it_was_handed_not_the_constant() {
    let surface = LayoutBox {
        x: 8.0,
        y: 12.0,
        width: 200.0,
        height: 72.0,
    };
    let menu_with = |md: f32| {
        let mut menu = node(3, None, &[]);
        menu.layout = surface;
        let theme = nana_ui_core::CompiledTheme::default();
        assert_eq!(
            theme.recipes().menu().surface_radius,
            nana_ui_core::RadiusTier::Md
        );
        let style_model = nana_ui_core::StyleModelRef {
            metrics: nana_ui_core::ThemeMetrics {
                radius_md: md,
                ..UI_METRICS
            },
            ..nana_ui_core::StyleModelRef::new(nana_ui_core::ThemeAppearance::Dark)
        };
        let visual = nana_ui_runtime::MenuSurfaceVisual {
            trigger_image: None,
            open: true,
            kind: nana_ui_runtime::scene_contract::MenuSurfaceKind::ContextMenu,
            trigger: None,
            trigger_icon: None,
            trigger_trailing_icon: None,
            gap: 0.0,
            overlay: None,
            query: None,
            rows: Arc::from([]),
            highlighted: None,
            scroll: Default::default(),
        };
        let geometry = nana_ui_runtime::MenuSurfaceGeometry {
            trigger_image: None,
            trigger_surface: None,
            trigger: None,
            trigger_icon: None,
            trigger_trailing_icon: None,
            surface,
            viewport: surface,
            search: None,
            search_field: None,
            options: Vec::new(),
            scroll: 0.0,
            max_scroll: 0.0,
            scrollbar: None,
            elevation: ComponentElevation {
                color: nana_ui_core::PaintColor::Srgb {
                    rgba: [0.0, 0.0, 0.0, 0.55],
                },
                offset_x: 0.0,
                offset_y: 4.0,
                blur_radius: 18.0,
                spread_radius: 0.0,
                inset: false,
            },
            background: [0.1, 0.1, 0.1, 1.0],
            border: [0.2, 0.2, 0.2, 1.0],
        };
        menu.widget_paint = Some(Arc::new(visual.paint_with_geometry(
            &geometry,
            menu.source_style.layout.as_ref(),
            &menu.style,
            style_model,
            &theme,
            menu.chrome_radii,
        )));
        let mut scene = UiScene::new();
        scene.apply_delta([menu], []);
        match scene
            .primitive(PrimitiveId {
                node: id(3),
                slot: 0,
            })
            .expect("menu surface quad")
            .kind
        {
            ScenePrimitiveKind::Quad { corner_radius, .. } => corner_radius,
            ref other => panic!("menu surface is a quad, got {other:?}"),
        }
    };

    assert_eq!(menu_with(UI_METRICS.radius_md), [UI_METRICS.radius_md; 4]);
    assert_eq!(
        menu_with(3.0),
        [3.0; 4],
        "the Scene must paint the resolved radius it was handed"
    );
}

/// A popover trigger's chrome paints the corners its style resolved to: the
/// recipe's compact radius, or the radius the application wrote over it,
/// whole or per corner. A trigger whose style has none keeps the compact
/// radius, and an avatar trigger its circle.
#[test]
fn a_menu_trigger_paints_the_corners_its_style_resolved_to() {
    let bounds = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 36.0,
        height: 36.0,
    };
    let trigger_corners = |radius: Option<f32>, corners: Option<[f32; 4]>, image: bool| {
        let mut menu = node(1, None, &[]);
        menu.layout = bounds;
        menu.chrome_radii.sm = 5.0;
        let layout = Arc::make_mut(&mut menu.source_style.layout);
        layout.border_radius = radius;
        layout.paint.border_radii =
            corners.map(|corners| corners.map(nana_ui_core::LengthSpec::Px));
        let image = image.then(|| Arc::<str>::from("avatar"));
        let visual = nana_ui_runtime::MenuSurfaceVisual {
            trigger_image: image.clone(),
            open: false,
            kind: nana_ui_runtime::scene_contract::MenuSurfaceKind::Popover,
            trigger: None,
            trigger_icon: Some(nana_ui_core::Icon::Add),
            trigger_trailing_icon: None,
            gap: 0.0,
            overlay: None,
            query: None,
            rows: Arc::from([]),
            highlighted: None,
            scroll: Default::default(),
        };
        let geometry = nana_ui_runtime::MenuSurfaceGeometry {
            trigger_image: image,
            trigger_surface: Some(nana_ui_runtime::scene_contract::ComponentTriggerSurface {
                bounds,
                background: Some([0.18, 0.18, 0.2, 1.0]),
                border: None,
            }),
            trigger: None,
            trigger_icon: None,
            trigger_trailing_icon: None,
            surface: LayoutBox::default(),
            viewport: LayoutBox::default(),
            search: None,
            search_field: None,
            options: Vec::new(),
            scroll: 0.0,
            max_scroll: 0.0,
            scrollbar: None,
            elevation: ComponentElevation {
                color: nana_ui_core::PaintColor::Srgb { rgba: [0.0; 4] },
                offset_x: 0.0,
                offset_y: 0.0,
                blur_radius: 0.0,
                spread_radius: 0.0,
                inset: false,
            },
            background: [0.0; 4],
            border: [0.0; 4],
        };
        menu.widget_paint = Some(Arc::new(visual.paint_with_geometry(
            &geometry,
            menu.source_style.layout.as_ref(),
            &menu.style,
            nana_ui_core::StyleModelRef::new(nana_ui_core::ThemeAppearance::Dark),
            &nana_ui_core::CompiledTheme::default(),
            menu.chrome_radii,
        )));
        let mut scene = UiScene::new();
        scene.apply_delta([menu], []);
        match scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 1,
            })
            .expect("trigger chrome")
            .kind
        {
            ScenePrimitiveKind::Quad { corner_radius, .. } => corner_radius,
            ref other => panic!("trigger chrome is a quad, got {other:?}"),
        }
    };

    assert_eq!(trigger_corners(None, None, false), [5.0; 4]);
    assert_eq!(trigger_corners(Some(5.0), None, false), [5.0; 4]);
    assert_eq!(trigger_corners(Some(18.0), None, false), [18.0; 4]);
    assert_eq!(trigger_corners(Some(0.0), None, false), [0.0; 4]);
    assert_eq!(
        trigger_corners(Some(18.0), Some([2.0, 4.0, 6.0, 8.0]), false),
        [2.0, 4.0, 6.0, 8.0],
    );
    assert_eq!(trigger_corners(Some(5.0), None, true), [18.0; 4]);
}

#[test]
fn menu_surface_paints_row_icon_and_iconless_labels() {
    let mut menu = node(3, None, &[]);
    menu.layout = LayoutBox {
        x: 8.0,
        y: 12.0,
        width: 200.0,
        height: 72.0,
    };
    let visual = nana_ui_runtime::MenuSurfaceVisual {
        trigger_image: None,
        open: true,
        kind: nana_ui_runtime::scene_contract::MenuSurfaceKind::ContextMenu,
        trigger: None,
        trigger_icon: None,
        trigger_trailing_icon: None,
        gap: 0.0,
        overlay: None,
        query: None,
        rows: Arc::from([
            nana_ui_runtime::SelectOptionData {
                key: None,
                label: Arc::from("Add"),
                content: None,
                hint: None,
                disabled: false,
                checked: false,
                icon: Some(nana_ui_core::Icon::Add),
                image: None,
                accessible_name: None,
                mark: nana_ui_runtime::scene_contract::MenuItemMark::Command,
            },
            nana_ui_runtime::SelectOptionData {
                key: None,
                label: Arc::from("Rename"),
                content: None,
                hint: None,
                disabled: false,
                checked: false,
                icon: None,
                image: None,
                accessible_name: None,
                mark: nana_ui_runtime::scene_contract::MenuItemMark::Command,
            },
        ]),
        highlighted: None,
        scroll: Default::default(),
    };
    let geometry = nana_ui_runtime::MenuSurfaceGeometry {
        trigger_image: None,
        trigger_surface: None,
        trigger: None,
        trigger_icon: None,
        trigger_trailing_icon: None,
        surface: LayoutBox {
            x: 8.0,
            y: 12.0,
            width: 200.0,
            height: 72.0,
        },
        viewport: LayoutBox {
            x: 8.0,
            y: 12.0,
            width: 200.0,
            height: 72.0,
        },
        search: None,
        search_field: None,
        options: vec![
            nana_ui_runtime::SelectOptionGeometry {
                bounds: LayoutBox {
                    x: 12.0,
                    y: 16.0,
                    width: 192.0,
                    height: 26.0,
                },
                label: ComponentTextRegion {
                    bounds: LayoutBox {
                        x: 33.0,
                        y: 16.0,
                        width: 163.0,
                        height: 26.0,
                    },
                    content: nana_ui_runtime::TextValue::from("Add"),
                    color: Some([1.0, 1.0, 1.0, 1.0].into()),
                    font_size: 12.0,
                    font_weight: Some(500),
                },
                rich_content: None,
                hint: None,
                selected: false,
                checked: false,
                disabled: false,
                background: None,
                image: None,
                icon: Some((
                    nana_ui_core::Icon::Add,
                    LayoutBox {
                        x: 20.0,
                        y: 22.0,
                        width: 13.0,
                        height: 13.0,
                    },
                    [0.7, 0.7, 0.7, 1.0],
                )),
            },
            nana_ui_runtime::SelectOptionGeometry {
                bounds: LayoutBox {
                    x: 12.0,
                    y: 43.0,
                    width: 192.0,
                    height: 26.0,
                },
                label: ComponentTextRegion {
                    bounds: LayoutBox {
                        x: 20.0,
                        y: 43.0,
                        width: 176.0,
                        height: 26.0,
                    },
                    content: nana_ui_runtime::TextValue::from("Rename"),
                    color: Some([1.0, 1.0, 1.0, 1.0].into()),
                    font_size: 12.0,
                    font_weight: Some(500),
                },
                rich_content: None,
                hint: None,
                selected: false,
                checked: false,
                disabled: false,
                background: None,
                image: None,
                icon: None,
            },
        ],
        scroll: 0.0,
        max_scroll: 0.0,
        scrollbar: None,
        elevation: ComponentElevation {
            color: nana_ui_core::PaintColor::Srgb {
                rgba: [0.0, 0.0, 0.0, 0.55],
            },
            offset_x: 0.0,
            offset_y: 4.0,
            blur_radius: 18.0,
            spread_radius: 0.0,
            inset: false,
        },
        background: [0.1, 0.1, 0.1, 1.0],
        border: [0.2, 0.2, 0.2, 1.0],
    };
    menu.widget_paint = Some(Arc::new(visual.paint_with_geometry(
        &geometry,
        menu.source_style.layout.as_ref(),
        &menu.style,
        nana_ui_core::StyleModelRef::new(nana_ui_core::ThemeAppearance::Dark),
        &nana_ui_core::CompiledTheme::default(),
        menu.chrome_radii,
    )));
    let mut scene = UiScene::new();
    scene.apply_delta([menu], []);
    assert_eq!(
        primitive_icon(
            &scene
                .primitive(PrimitiveId {
                    node: id(3),
                    slot: 80
                })
                .unwrap()
                .kind
        ),
        Some(nana_ui_core::Icon::Add)
    );
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(3),
                slot: 40
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text { .. }
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(3),
                slot: 41
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text { .. }
    ));
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(3),
                slot: 81
            })
            .is_none()
    );
}

#[test]
fn frame_plan_rejects_conflicting_revisions_of_one_external_resource() {
    let mut first = node(1, None, &[]);
    first.custom_render = Some(CustomRenderNode::new("nana.host-texture", "program", 7));
    let mut second = node(2, None, &[]);
    second.custom_render = Some(CustomRenderNode::new("nana.host-texture", "program", 8));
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
    centered.custom_render = Some(CustomRenderNode::new("test", "resource", 0));
    centered.source_style = NodeStyle {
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
    corner.custom_render = Some(CustomRenderNode::new("test", "resource", 1));
    corner.source_style = NodeStyle {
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
    card.custom_render = Some(CustomRenderNode::new("test", "resource", 0));
    card.source_style = NodeStyle {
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
    parent.source_style = NodeStyle {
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
    child.custom_render = Some(CustomRenderNode::new("test", "resource", 0));
    child.source_style = NodeStyle {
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
    parent.source_style = NodeStyle {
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
    child.custom_render = Some(CustomRenderNode::new("test", "resource", 0));
    child.source_style = NodeStyle {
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
    grandchild.custom_render = Some(CustomRenderNode::new("test", "resource", 1));
    grandchild.source_style = NodeStyle {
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
        parent.source_style = NodeStyle {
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
        card.custom_render = Some(CustomRenderNode::new("test", "card", 0));
        card.source_style = NodeStyle {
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
        child.custom_render = Some(CustomRenderNode::new("test", "child", 1));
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
        picture.custom_render = Some(CustomRenderNode::new("test", "resource", 0));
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
    frame.custom_render = Some(CustomRenderNode::new("test", "resource", 0));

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
    root.source_style = NodeStyle {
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
    child.custom_render = Some(CustomRenderNode::new("test", "resource", 0));
    child.source_style = NodeStyle {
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
    leaf.source_style = NodeStyle {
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
    parent.source_style = NodeStyle {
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
    child.source_style = NodeStyle {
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
    sibling.source_style = NodeStyle {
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
    let solid = |color: [f32; 4], opacity: Option<f32>| NodeStyle {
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
    let solid = |color: [f32; 4], opacity: Option<f32>| NodeStyle {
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
        node.source_style = NodeStyle {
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
        node.source_style = NodeStyle {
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
        panel.source_style = NodeStyle {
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
            row.source_style = NodeStyle {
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
        root.source_style = NodeStyle {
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
        scroller.source_style = NodeStyle {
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
        inner.source_style = NodeStyle {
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
        leaf.source_style = NodeStyle {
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
    let solid = |color: [f32; 4], opacity: Option<f32>| NodeStyle {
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
    let solid = |color: [f32; 4], opacity: Option<f32>| NodeStyle {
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
    parent.source_style = NodeStyle {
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
    child.source_style = NodeStyle {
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
    sibling.source_style = NodeStyle {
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
    parent.source_style = NodeStyle {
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
    child.source_style = NodeStyle {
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
    sibling.source_style = NodeStyle {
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

    parent.source_style = NodeStyle {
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
    parent.source_style = NodeStyle {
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
    overlay.source_style = NodeStyle {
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
    sibling.source_style = NodeStyle {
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
    text.source_style = NodeStyle {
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
            line_height: Some(LineHeightSpec::Absolute(18.0)),
            wrap: false,
            ellipsis: true,
            horizontal_alignment: TextHorizontalAlignment::Center,
            vertical_alignment: TextVerticalAlignment::Center,
            color: Some(nana_ui_core::PaintColor::Oklch { .. }),
            ..
        }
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
    text.custom_render = Some(CustomRenderNode::new("nana.host-texture", "preview", 1));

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

fn editor_input_with_markers_and_line_labels() -> (ExtractedNode, nana_ui_runtime::TextInputGeometry)
{
    let mut input = node(1, None, &[]);
    input.source_style = NodeStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            padding_left: Some(nana_ui_core::LengthSpec::Px(40.0)),
            ..nana_ui_core::LayoutStyle::default()
        }),
        ..NodeStyle::default()
    };
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 40.0,
                y: 0.0,
                width: 84.0,
                height: 48.0,
            },
            content: nana_ui_runtime::TextValue::from("a\nb\nc"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
        },
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        diagnostic_markers: vec![
            (
                LayoutBox {
                    x: 40.0,
                    y: 12.0,
                    width: 10.0,
                    height: 2.0,
                },
                [0.9, 0.1, 0.1, 1.0],
            ),
            (
                LayoutBox {
                    x: 40.0,
                    y: 30.0,
                    width: 10.0,
                    height: 2.0,
                },
                [0.9, 0.7, 0.1, 1.0],
            ),
        ],
        diagnostic_labels: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        drop_indicator: None,
        indent_guides: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        line_labels: vec![
            nana_ui_runtime::LineLabel {
                y: 0.0,
                height: 16.0,
                number: 1,
            },
            nana_ui_runtime::LineLabel {
                y: 16.0,
                height: 16.0,
                number: 2,
            },
        ],
        line_labels_color: [0.6, 0.6, 0.6, 1.0],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        occurrence_markers: Vec::new(),
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        steppers: None,
        minimap: None,
        sticky_line: None,
    };
    set_text_input_paint(&mut input, &geometry);

    (input, geometry)
}

#[test]
fn long_editor_line_numbers_and_diagnostics_survive_updates_without_collisions() {
    let (mut input, mut geometry) = editor_input_with_markers_and_line_labels();
    let line_labels = &mut geometry.line_labels;
    let diagnostic_markers = &mut geometry.diagnostic_markers;
    let diagnostic_labels = &mut geometry.diagnostic_labels;
    let sticky_line = &mut geometry.sticky_line;
    *line_labels = (0..320)
        .map(|index| nana_ui_runtime::LineLabel {
            y: index as f32 * 16.0,
            height: 16.0,
            number: index + 1,
        })
        .collect();
    *diagnostic_markers = (0..320)
        .map(|index| {
            (
                LayoutBox {
                    x: 40.0,
                    y: index as f32 * 16.0 + 12.0,
                    width: 10.0,
                    height: 2.0,
                },
                [0.9, 0.1, 0.1, 1.0],
            )
        })
        .collect();
    *diagnostic_labels = (0..320)
        .map(
            |index| nana_ui_runtime::scene_contract::ComponentTextRegion {
                bounds: LayoutBox {
                    x: 64.0,
                    y: index as f32 * 16.0,
                    width: 60.0,
                    height: 16.0,
                },
                content: nana_ui_runtime::TextValue::from(format!("error {index}")),
                color: Some([1.0; 4].into()),
                font_size: type_scale::HINT,
                font_weight: None,
            },
        )
        .collect();
    *sticky_line = Some(nana_ui_runtime::TextStickyLineGeometry {
        panel: LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 124.0,
            height: 16.0,
        },
        divider: LayoutBox {
            x: 0.0,
            y: 15.0,
            width: 124.0,
            height: 1.0,
        },
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 40.0,
                y: 0.0,
                width: 84.0,
                height: 16.0,
            },
            content: nana_ui_runtime::TextValue::from("sticky"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
        },
        background: [1.0; 4],
        divider_color: [0.2, 0.2, 0.2, 1.0],
    });
    set_text_input_paint(&mut input, &geometry);
    let mut scene = UiScene::new();
    scene.apply_delta([input.clone()], []);
    let text_count = |scene: &UiScene, diagnostic: bool| {
        scene.primitives().filter(|primitive| {
        matches!(&primitive.kind, ScenePrimitiveKind::Text { content, .. }
            if if diagnostic { content.starts_with("error ") } else { content.parse::<u32>().is_ok() })
    }).count()
    };
    assert_eq!(
        text_count(&scene, false),
        320,
        "every line number remains drawable"
    );
    assert_eq!(
        text_count(&scene, true),
        320,
        "every inline diagnostic remains drawable"
    );
    let painted: Vec<_> = scene.primitives().collect();
    let sticky_position = painted
        .iter()
        .position(|primitive| primitive.id.slot == 80)
        .unwrap();
    assert!(
        painted
            .iter()
            .enumerate()
            .filter(|(_, primitive)| primitive.id.slot > 255)
            .all(|(position, _)| position < sticky_position),
        "scrolling labels and markers paint below the opaque sticky header"
    );
    assert_eq!(
        scene
            .primitives()
            .filter(|primitive| matches!(
                primitive.kind,
                ScenePrimitiveKind::Quad {
                    background: Some(nana_ui_core::PaintColor::Srgb {
                        rgba: [0.9, 0.1, 0.1, 1.0]
                    }),
                    ..
                }
            ))
            .count(),
        320
    );
    geometry.line_labels.truncate(3);
    geometry.diagnostic_markers.truncate(2);
    geometry.diagnostic_labels.truncate(2);
    set_text_input_paint(&mut input, &geometry);
    scene.apply_delta([input], []);
    assert_eq!(
        text_count(&scene, false),
        3,
        "shortening removes obsolete line labels"
    );
    assert_eq!(
        text_count(&scene, true),
        2,
        "diagnostic replacement removes obsolete labels"
    );
    scene.apply_delta([], [id(1)]);
    assert_eq!(
        scene.primitive_count(),
        0,
        "removing the editor removes all collection primitives"
    );
}

#[test]
fn text_input_editor_markers_and_line_labels_paint() {
    let (input, _) = editor_input_with_markers_and_line_labels();
    let mut scene = UiScene::new();
    scene.apply_delta([input], []);
    // 每个标记一条 quad（颜色不同）。
    let marker = |slot: u64, y: f64| {
        scene
            .primitives()
            .find(|primitive| {
                primitive.id.slot == slot && (primitive.bounds.y - y as f32).abs() < 0.5
            })
            .expect("marker quad")
    };
    let error_quad = marker(
        collection_slot(
            nana_ui_runtime::scene_contract::TEXT_DIAGNOSTIC_MARKERS_NS,
            0,
        ),
        12.0,
    );
    let ScenePrimitiveKind::Quad { background, .. } = &error_quad.kind else {
        panic!("expected quad");
    };
    assert_eq!(
        *background,
        Some(nana_ui_core::PaintColor::srgb([0.9, 0.1, 0.1, 1.0]))
    );
    let warning_quad = marker(
        collection_slot(
            nana_ui_runtime::scene_contract::TEXT_DIAGNOSTIC_MARKERS_NS,
            1,
        ),
        30.0,
    );
    let ScenePrimitiveKind::Quad { background, .. } = &warning_quad.kind else {
        panic!("expected quad");
    };
    assert_eq!(
        *background,
        Some(nana_ui_core::PaintColor::srgb([0.9, 0.7, 0.1, 1.0]))
    );
    // 行号标签为右对齐文本图元。
    let label = scene
            .primitives()
            .find(|primitive| {
                primitive.id.slot == collection_slot(nana_ui_runtime::scene_contract::TEXT_LINE_LABELS_NS, 1)
                    && matches!(&primitive.kind, ScenePrimitiveKind::Text { content, .. } if content == "2")
            })
            .expect("line label");
    let ScenePrimitiveKind::Text { content, .. } = &label.kind else {
        unreachable!()
    };
    assert_eq!(&**content, "2");
}

#[test]
fn text_input_match_markers_paint_as_batches_and_current_match_emphasizes() {
    let mut input = node(1, None, &[]);
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 8.0,
                y: 0.0,
                width: 84.0,
                height: 32.0,
            },
            content: nana_ui_runtime::TextValue::from("ab ab"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
        },
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        diagnostic_markers: vec![(
            LayoutBox {
                x: 8.0,
                y: 12.0,
                width: 10.0,
                height: 2.0,
            },
            [0.9, 0.1, 0.1, 1.0],
        )],
        diagnostic_labels: Vec::new(),
        match_markers: vec![
            TextMatchMarker {
                rect: LayoutBox {
                    x: 8.0,
                    y: 0.0,
                    width: 12.0,
                    height: 14.0,
                },
                color: [0.48, 0.73, 0.94, 0.20],
                current: false,
            },
            TextMatchMarker {
                rect: LayoutBox {
                    x: 8.0,
                    y: 16.0,
                    width: 12.0,
                    height: 14.0,
                },
                color: [0.48, 0.73, 0.94, 0.45],
                current: true,
            },
        ],
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        drop_indicator: None,
        indent_guides: Vec::new(),
        line_labels: Vec::new(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        occurrence_markers: Vec::new(),
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        steppers: None,
        minimap: None,
        sticky_line: None,
    };
    set_text_input_paint(&mut input, &geometry);

    let mut scene = UiScene::new();
    scene.apply_delta([input], []);
    // 普通匹配为 slot 3 的 quad 批次，当前匹配为更强的 slot 6 批次。
    let batch = |slot: u64| {
        scene
            .primitive(PrimitiveId { node: id(1), slot })
            .expect("match batch")
    };
    let normal = batch(3);
    let ScenePrimitiveKind::QuadBatch {
        bounds, background, ..
    } = &normal.kind
    else {
        panic!("expected quad batch");
    };
    assert_eq!(bounds.len(), 1);
    assert_eq!(
        *background,
        Some(nana_ui_core::PaintColor::srgb([0.48, 0.73, 0.94, 0.20]))
    );
    let current = batch(6);
    let ScenePrimitiveKind::QuadBatch {
        bounds, background, ..
    } = &current.kind
    else {
        panic!("expected quad batch");
    };
    assert_eq!(bounds.len(), 1);
    assert_eq!(
        *background,
        Some(nana_ui_core::PaintColor::srgb([0.48, 0.73, 0.94, 0.45]))
    );
    // 诊断下划线（slot 20）与匹配高亮共存。
    let diagnostic = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: collection_slot(
                nana_ui_runtime::scene_contract::TEXT_DIAGNOSTIC_MARKERS_NS,
                0,
            ),
        })
        .expect("diagnostic quad");
    let ScenePrimitiveKind::Quad { background, .. } = &diagnostic.kind else {
        panic!("expected quad");
    };
    assert_eq!(
        *background,
        Some(nana_ui_core::PaintColor::srgb([0.9, 0.1, 0.1, 1.0]))
    );
}

#[test]
fn text_input_color_swatches_paint_as_one_per_item_color_batch_and_clear_with_feed() {
    let mut input = node(1, None, &[]);
    let mut geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 8.0,
                y: 0.0,
                width: 84.0,
                height: 32.0,
            },
            content: nana_ui_runtime::TextValue::from("red green"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
        },
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: vec![
            (
                LayoutBox {
                    x: 20.0,
                    y: 3.0,
                    width: 9.0,
                    height: 9.0,
                },
                [0.9, 0.2, 0.2, 0.5],
            ),
            (
                LayoutBox {
                    x: 60.0,
                    y: 19.0,
                    width: 9.0,
                    height: 9.0,
                },
                [0.2, 0.9, 0.3, 1.0],
            ),
        ],
        swatch_border_color: [0.5, 0.5, 0.5, 1.0],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        drop_indicator: None,
        indent_guides: Vec::new(),
        line_labels: Vec::new(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        occurrence_markers: Vec::new(),
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        steppers: None,
        minimap: None,
        sticky_line: None,
    };
    set_text_input_paint(&mut input, &geometry);

    let mut scene = UiScene::new();
    scene.apply_delta([input.clone()], []);
    // 全部 swatch 合并为一个 slot 23 的逐项颜色批次（数量与颜色种数都
    // 不占额外 slot），半透明颜色按宿主给定值直传，带 1px 细描边。
    let batch = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 23,
        })
        .expect("swatch batch");
    let ScenePrimitiveKind::QuadColorBatch {
        bounds,
        colors,
        border_color,
        border_width,
        ..
    } = &batch.kind
    else {
        panic!("expected quad color batch");
    };
    assert_eq!(bounds.len(), 2);
    assert_eq!(colors, &vec![[0.9, 0.2, 0.2, 0.5], [0.2, 0.9, 0.3, 1.0]]);
    assert_eq!(*border_color, Some([0.5, 0.5, 0.5, 1.0].into()));
    assert_eq!(*border_width, 1.0);

    // 清空宿主 feed 后 swatch 图元消失。
    geometry.swatch_markers.clear();
    set_text_input_paint(&mut input, &geometry);
    scene.apply_delta([input], []);
    assert!(!scene.primitives().any(|primitive| primitive.id.slot == 23));
}

#[test]
fn text_input_minimap_paints_panel_bars_and_indicator_batches() {
    let mut input = node(1, None, &[]);
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 80.0,
            },
            content: nana_ui_runtime::TextValue::from("a\nb"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
        },
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        drop_indicator: None,
        occurrence_markers: Vec::new(),
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        indent_guides: Vec::new(),
        line_labels: Vec::new(),
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
        minimap: Some(nana_ui_runtime::TextMinimapGeometry {
            panel: LayoutBox {
                x: 136.0,
                y: 0.0,
                width: 64.0,
                height: 80.0,
            },
            separator: LayoutBox {
                x: 135.0,
                y: 0.0,
                width: 1.0,
                height: 80.0,
            },
            bars: vec![
                LayoutBox {
                    x: 136.0,
                    y: 0.0,
                    width: 32.0,
                    height: 2.0,
                },
                LayoutBox {
                    x: 136.0,
                    y: 2.0,
                    width: 64.0,
                    height: 2.0,
                },
            ],
            indicator: Some(LayoutBox {
                x: 136.0,
                y: 4.0,
                width: 64.0,
                height: 12.0,
            }),
            panel_color: [0.12, 0.12, 0.14, 1.0],
            bar_color: [0.5, 0.5, 0.5, 1.0],
            indicator_color: [1.0, 0.2, 0.2, 0.2],
            stride: 1,
            line_count: 5,
        }),
        sticky_line: None,
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        steppers: None,
    };
    set_text_input_paint(&mut input, &geometry);
    let mut scene = UiScene::new();
    scene.apply_delta([input], []);

    // 面板（70）与指示器（72）各一个 quad，行条 + 分隔线共享 slot 71
    // 的一个批次（faint 同色）。
    let panel = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 70,
        })
        .expect("minimap panel");
    let ScenePrimitiveKind::Quad { background, .. } = &panel.kind else {
        panic!("expected panel quad");
    };
    assert_eq!(
        *background,
        Some(nana_ui_core::PaintColor::srgb([0.12, 0.12, 0.14, 1.0]))
    );
    assert_eq!(
        panel.bounds,
        SceneRect {
            x: 136.0,
            y: 0.0,
            width: 64.0,
            height: 80.0
        }
    );

    let bars = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 71,
        })
        .expect("minimap bars batch");
    let ScenePrimitiveKind::QuadBatch {
        bounds, background, ..
    } = &bars.kind
    else {
        panic!("expected bars batch");
    };
    assert_eq!(bounds.len(), 3, "separator + two bars share one batch");
    assert_eq!(
        bounds[0],
        SceneRect {
            x: 135.0,
            y: 0.0,
            width: 1.0,
            height: 80.0
        }
    );
    assert_eq!(
        *background,
        Some(nana_ui_core::PaintColor::srgb([0.5, 0.5, 0.5, 1.0]))
    );

    let indicator = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 72,
        })
        .expect("minimap indicator");
    let ScenePrimitiveKind::Quad { background, .. } = &indicator.kind else {
        panic!("expected indicator quad");
    };
    assert_eq!(
        *background,
        Some(nana_ui_core::PaintColor::srgb([1.0, 0.2, 0.2, 0.2]))
    );
}

#[test]
fn occurrence_whitespace_and_wrap_guides_paint_in_dedicated_slots() {
    let occurrence_color = [0.48, 0.73, 0.94, 0.14];
    let faint = [0.35, 0.35, 0.35, 1.0];
    let mut input = node(1, None, &[]);
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 42.0,
            },
            content: nana_ui_runtime::TextValue::from("a b\tc"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
        },
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        drop_indicator: None,
        // 出现高亮：两条淡底色填充（slot 11 批次）。
        occurrence_markers: vec![
            (
                LayoutBox {
                    x: 20.0,
                    y: 0.0,
                    width: 20.0,
                    height: 14.0,
                },
                occurrence_color,
            ),
            (
                LayoutBox {
                    x: 60.0,
                    y: 14.0,
                    width: 20.0,
                    height: 14.0,
                },
                occurrence_color,
            ),
        ],
        // 空白显示：两个空格（slot 16 圆点批次）+ 一个 Tab（slot 60+
        // 箭头图标）。
        whitespace_marks: vec![
            (
                LayoutBox {
                    x: 10.0,
                    y: 0.0,
                    width: 10.0,
                    height: 14.0,
                },
                nana_ui_runtime::TextWhitespaceKind::Space,
            ),
            (
                LayoutBox {
                    x: 40.0,
                    y: 0.0,
                    width: 10.0,
                    height: 14.0,
                },
                nana_ui_runtime::TextWhitespaceKind::Space,
            ),
            (
                LayoutBox {
                    x: 30.0,
                    y: 0.0,
                    width: 10.0,
                    height: 14.0,
                },
                nana_ui_runtime::TextWhitespaceKind::Tab,
            ),
        ],
        whitespace_color: faint,
        // wrap guide：列 5、10 的全高竖线（slot 17 批次）。
        wrap_guides: vec![
            (
                LayoutBox {
                    x: 50.0,
                    y: 0.0,
                    width: 1.0,
                    height: 42.0,
                },
                faint,
            ),
            (
                LayoutBox {
                    x: 100.0,
                    y: 0.0,
                    width: 1.0,
                    height: 42.0,
                },
                faint,
            ),
        ],
        indent_guides: Vec::new(),
        line_labels: Vec::new(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        steppers: None,
        minimap: None,
        sticky_line: None,
    };
    set_text_input_paint(&mut input, &geometry);

    let mut scene = UiScene::new();
    scene.apply_delta([input], []);
    let batch = |slot: u64| {
        scene
            .primitive(PrimitiveId { node: id(1), slot })
            .unwrap_or_else(|| panic!("slot {slot} primitive"))
    };
    // 出现高亮批次：两条，共用淡底色。
    let ScenePrimitiveKind::QuadBatch {
        bounds, background, ..
    } = &batch(11).kind
    else {
        panic!("expected occurrence quad batch");
    };
    assert_eq!(bounds.len(), 2);
    assert_eq!(
        *background,
        Some(nana_ui_core::PaintColor::srgb(occurrence_color))
    );
    // 空格圆点批次：两条小圆点。
    let ScenePrimitiveKind::QuadBatch { bounds, .. } = &batch(16).kind else {
        panic!("expected whitespace dot batch");
    };
    assert_eq!(bounds.len(), 2);
    // Tab 箭头：单一批次（slot 60），箭头图标图元。
    let tab = batch(60);
    let ScenePrimitiveKind::IconBatch {
        bounds: arrow_bounds,
        icon,
        color,
    } = &tab.kind
    else {
        panic!("expected tab arrow icon batch");
    };
    assert_eq!(arrow_bounds.len(), 1);
    assert_eq!(*icon, Icon::ArrowRight);
    assert_eq!(*color, Some(faint.into()));
    // wrap guide 批次：两条全高竖线。
    let ScenePrimitiveKind::QuadBatch {
        bounds, background, ..
    } = &batch(17).kind
    else {
        panic!("expected wrap guide batch");
    };
    assert_eq!(bounds.len(), 2);
    assert_eq!(bounds[0].height, 42.0);
    assert_eq!(*background, Some(nana_ui_core::PaintColor::srgb(faint)));
}

#[test]
fn text_input_without_editor_extras_paints_no_occurrence_whitespace_or_wrap_slots() {
    let mut input = node(1, None, &[]);
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 14.0,
            },
            content: nana_ui_runtime::TextValue::from("plain"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
        },
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        drop_indicator: None,
        occurrence_markers: Vec::new(),
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        indent_guides: Vec::new(),
        line_labels: Vec::new(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        steppers: None,
        minimap: None,
        sticky_line: None,
    };
    set_text_input_paint(&mut input, &geometry);

    let mut scene = UiScene::new();
    scene.apply_delta([input], []);
    for slot in [11, 16, 17, 60] {
        assert!(
            scene.primitive(PrimitiveId { node: id(1), slot }).is_none(),
            "slot {slot} must stay empty"
        );
    }
}

/// git gutter 批次测试的输入节点：多行 TextInput + 指定 git 几何。
fn git_gutter_input(
    node_id: u64,
    git: nana_ui_runtime::TextGitGutterGeometry,
) -> (ExtractedNode, nana_ui_runtime::TextInputGeometry) {
    let mut input = node(node_id, None, &[]);
    // 宿主预留的 gutter 宽度（行号标签按它门控）。
    input.source_style = NodeStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            padding_left: Some(nana_ui_core::LengthSpec::Px(46.0)),
            ..nana_ui_core::LayoutStyle::default()
        }),
        ..NodeStyle::default()
    };
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 46.0,
                y: 0.0,
                width: 154.0,
                height: 56.0,
            },
            content: nana_ui_runtime::TextValue::from("a\nb\nc\nd"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
        },
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        drop_indicator: None,
        indent_guides: Vec::new(),
        line_labels: vec![
            nana_ui_runtime::LineLabel {
                y: 0.0,
                height: 14.0,
                number: 1,
            },
            nana_ui_runtime::LineLabel {
                y: 14.0,
                height: 14.0,
                number: 2,
            },
        ],
        line_labels_color: [0.5, 0.5, 0.5, 1.0],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry {
            gutters: vec![nana_ui_runtime::TextFoldGutter {
                bounds: LayoutBox {
                    x: 2.0,
                    y: 0.0,
                    width: 14.0,
                    height: 14.0,
                },
                fold: nana_ui_runtime::TextCodeFold::new(0, 8),
                collapsed: true,
                color: [0.5, 0.5, 0.5, 0.4],
            }],
            markers: Vec::new(),
        },
        git_marks: git,
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        occurrence_markers: Vec::new(),
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        steppers: None,
        minimap: None,
        sticky_line: None,
    };
    set_text_input_paint(&mut input, &geometry);
    (input, geometry)
}

#[test]
fn text_input_git_gutter_renders_kind_batches_and_coexists_with_gutter_slots() {
    let git = nana_ui_runtime::TextGitGutterGeometry {
        added: vec![
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 2.0,
                height: 14.0,
            },
            LayoutBox {
                x: 0.0,
                y: 28.0,
                width: 2.0,
                height: 14.0,
            },
        ],
        modified: vec![LayoutBox {
            x: 0.0,
            y: 14.0,
            width: 2.0,
            height: 14.0,
        }],
        deleted: vec![LayoutBox {
            x: 0.0,
            y: 42.0,
            width: 2.0,
            height: 14.0,
        }],
        added_color: [0.2, 0.8, 0.3, 1.0],
        modified_color: [0.9, 0.7, 0.2, 1.0],
        deleted_color: [0.9, 0.3, 0.3, 1.0],
    };
    let mut scene = UiScene::new();
    scene.apply_delta([git_gutter_input(1, git).0], []);

    // 三类各一个 quad 批次（slot 18 新增 / 19 修改 / 8 删除），批次内
    // 同色合批、bounds 逐一对应。
    let batch = |slot: u64| scene.primitive(PrimitiveId { node: id(1), slot });
    let added = batch(18).expect("added batch");
    match &added.kind {
        ScenePrimitiveKind::QuadBatch {
            bounds,
            background,
            border_color,
            ..
        } => {
            assert_eq!(bounds.len(), 2);
            assert_eq!(
                *background,
                Some(nana_ui_core::PaintColor::srgb([0.2, 0.8, 0.3, 1.0]))
            );
            assert_eq!(*border_color, None);
            assert_eq!(
                bounds[0],
                SceneRect {
                    x: 0.0,
                    y: 0.0,
                    width: 2.0,
                    height: 14.0
                }
            );
            assert_eq!(
                bounds[1],
                SceneRect {
                    x: 0.0,
                    y: 28.0,
                    width: 2.0,
                    height: 14.0
                }
            );
        }
        _ => panic!("expected added git gutter quad batch"),
    }
    let modified = batch(19).expect("modified batch");
    match &modified.kind {
        ScenePrimitiveKind::QuadBatch {
            bounds, background, ..
        } => {
            assert_eq!(bounds.len(), 1);
            assert_eq!(
                *background,
                Some(nana_ui_core::PaintColor::srgb([0.9, 0.7, 0.2, 1.0]))
            );
        }
        _ => panic!("expected modified git gutter quad batch"),
    }
    let deleted = batch(8).expect("deleted batch");
    match &deleted.kind {
        ScenePrimitiveKind::QuadBatch {
            bounds, background, ..
        } => {
            assert_eq!(bounds.len(), 1);
            assert_eq!(
                *background,
                Some(nana_ui_core::PaintColor::srgb([0.9, 0.3, 0.3, 1.0]))
            );
        }
        _ => panic!("expected deleted git gutter quad batch"),
    }

    // 与行号（slot 40+）、折叠箭头（slot 14/15）共存，slot 互不冲突。
    assert!(
        batch(collection_slot(
            nana_ui_runtime::scene_contract::TEXT_LINE_LABELS_NS,
            0
        ))
        .is_some(),
        "line number label"
    );
    assert!(batch(14).is_some(), "collapsed fold gutter");
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 15
            })
            .is_none(),
        "no expanded fold gutter"
    );

    // 空种类不产生批次：只喂修改标记时 slot 8/18 无图元。
    let only_modified = nana_ui_runtime::TextGitGutterGeometry {
        modified: vec![LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 2.0,
            height: 14.0,
        }],
        modified_color: [0.9, 0.7, 0.2, 1.0],
        ..nana_ui_runtime::TextGitGutterGeometry::default()
    };
    let mut scene = UiScene::new();
    scene.apply_delta([git_gutter_input(1, only_modified).0], []);
    for slot in [8, 18] {
        assert!(
            scene.primitive(PrimitiveId { node: id(1), slot }).is_none(),
            "empty kind slot {slot} must stay empty"
        );
    }
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 19
            })
            .is_some()
    );
}

#[test]
fn text_input_sticky_line_paints_panel_divider_and_head_text() {
    let mut scene = UiScene::new();
    let (mut input, mut geometry) =
        git_gutter_input(1, nana_ui_runtime::TextGitGutterGeometry::default());
    geometry.sticky_line = Some(nana_ui_runtime::TextStickyLineGeometry {
        panel: LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 14.0,
        },
        divider: LayoutBox {
            x: 0.0,
            y: 13.0,
            width: 200.0,
            height: 1.0,
        },
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 14.0,
            },
            content: nana_ui_runtime::TextValue::from("fn outer() {"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
        },
        background: [1.0, 1.0, 1.0, 1.0],
        divider_color: [0.2, 0.2, 0.2, 1.0],
    });
    set_text_input_paint(&mut input, &geometry);
    scene.apply_delta([input], []);

    // 背景条与底缘分割线各一个 quad，头行文本复用正文字形管线；
    // 无钉住几何时三个 slot 全部为空。
    let primitive = |slot: u64| scene.primitive(PrimitiveId { node: id(1), slot });
    let panel = primitive(80).expect("sticky panel");
    match &panel.kind {
        ScenePrimitiveKind::Quad { background, .. } => {
            assert_eq!(
                *background,
                Some(nana_ui_core::PaintColor::srgb([1.0, 1.0, 1.0, 1.0]))
            )
        }
        other => panic!("expected panel quad, got {other:?}"),
    }
    let divider = primitive(81).expect("sticky divider");
    match &divider.kind {
        ScenePrimitiveKind::Quad { background, .. } => {
            assert_eq!(
                *background,
                Some(nana_ui_core::PaintColor::srgb([0.2, 0.2, 0.2, 1.0]))
            )
        }
        other => panic!("expected divider quad, got {other:?}"),
    }
    let text = primitive(82).expect("sticky text");
    match &text.kind {
        ScenePrimitiveKind::Text { content, .. } => {
            assert_eq!(content, "fn outer() {")
        }
        other => panic!("expected sticky text primitive, got {other:?}"),
    }

    let mut scene = UiScene::new();
    scene.apply_delta(
        [git_gutter_input(1, nana_ui_runtime::TextGitGutterGeometry::default()).0],
        [],
    );
    for slot in [80, 81, 82] {
        assert!(
            scene.primitive(PrimitiveId { node: id(1), slot }).is_none(),
            "sticky slot {slot} must stay empty without geometry"
        );
    }
}

#[test]
fn fold_gutter_marks_paint_as_two_batches_and_survive_beyond_the_slot_cap() {
    const FOLDS: usize = 25;
    let mut gutters = Vec::with_capacity(FOLDS);
    for index in 0..FOLDS {
        gutters.push(nana_ui_runtime::TextFoldGutter {
            bounds: LayoutBox {
                x: 2.0,
                y: index as f32 * 14.0,
                width: 14.0,
                height: 14.0,
            },
            fold: nana_ui_runtime::TextCodeFold::new(index * 10, index * 10 + 8),
            collapsed: index % 2 == 0,
            color: [0.5, 0.5, 0.5, 0.4],
        });
    }
    let mut input = node(1, None, &[]);
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 18.0,
                y: 0.0,
                width: 180.0,
                height: 350.0,
            },
            content: nana_ui_runtime::TextValue::from("fn a() {}"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
        },
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        drop_indicator: None,
        indent_guides: Vec::new(),
        line_labels: Vec::new(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry {
            gutters,
            markers: Vec::new(),
        },
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        occurrence_markers: Vec::new(),
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        steppers: None,
        minimap: None,
        sticky_line: None,
    };
    set_text_input_paint(&mut input, &geometry);

    let mut scene = UiScene::new();
    scene.apply_delta([input], []);
    // 折叠态（slot 14，实心）与展开态（slot 15，描边）各一个批次，
    // 超过旧 slot 上限（21）后仍全部渲染。
    let batch = |slot: u64| {
        scene
            .primitive(PrimitiveId { node: id(1), slot })
            .expect("gutter batch")
    };
    let collapsed = batch(14);
    let collapsed_len = match &collapsed.kind {
        ScenePrimitiveKind::QuadBatch {
            bounds, background, ..
        } => {
            assert_eq!(bounds.len(), 13);
            assert_eq!(
                *background,
                Some(nana_ui_core::PaintColor::srgb([0.5, 0.5, 0.5, 0.4]))
            );
            assert_eq!(
                bounds[0],
                SceneRect {
                    x: 2.0,
                    y: 0.0,
                    width: 14.0,
                    height: 14.0,
                }
            );
            bounds.len()
        }
        _ => panic!("expected collapsed gutter quad batch"),
    };
    let expanded = batch(15);
    let expanded_len = match &expanded.kind {
        ScenePrimitiveKind::QuadBatch {
            bounds,
            background,
            border_color,
            border_width,
            ..
        } => {
            assert_eq!(bounds.len(), 12);
            assert_eq!(*background, None);
            assert_eq!(
                *border_color,
                Some(nana_ui_core::PaintColor::srgb([0.5, 0.5, 0.5, 0.4]))
            );
            assert_eq!(*border_width, 1.0);
            assert_eq!(
                bounds[11],
                SceneRect {
                    x: 2.0,
                    y: 23.0 * 14.0,
                    width: 14.0,
                    height: 14.0,
                }
            );
            bounds.len()
        }
        _ => panic!("expected expanded gutter quad batch"),
    };
    // 全部 25 个箭头（>21）都渲染为批次内的 quad，不再互相覆盖。
    assert_eq!(collapsed_len + expanded_len, FOLDS);
}

#[test]
fn tab_arrows_paint_as_one_batch_and_survive_beyond_the_slot_cap() {
    const TABS: usize = 300;
    let mut marks = Vec::with_capacity(TABS);
    for index in 0..TABS {
        marks.push((
            LayoutBox {
                x: 10.0 + (index % 40) as f32 * 10.0,
                y: (index / 40) as f32 * 14.0,
                width: 10.0,
                height: 14.0,
            },
            nana_ui_runtime::TextWhitespaceKind::Tab,
        ));
    }
    let mut input = node(1, None, &[]);
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 18.0,
                y: 0.0,
                width: 180.0,
                height: 350.0,
            },
            content: nana_ui_runtime::TextValue::from("\t".repeat(TABS)),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
        },
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        drop_indicator: None,
        occurrence_markers: Vec::new(),
        whitespace_marks: marks,
        whitespace_color: [0.5, 0.5, 0.5, 1.0],
        wrap_guides: Vec::new(),
        indent_guides: Vec::new(),
        line_labels: Vec::new(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        steppers: None,
        minimap: None,
        sticky_line: None,
    };
    set_text_input_paint(&mut input, &geometry);

    let mut scene = UiScene::new();
    scene.apply_delta([input], []);
    // 单一批次（slot 60）装下全部 300 个 Tab 箭头；旧实现按
    // 60 + index 分配 slot，超过 195 个后在 u8 上回绕互相覆盖。
    let batch = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 60,
        })
        .expect("tab arrow batch");
    let ScenePrimitiveKind::IconBatch {
        bounds: arrows,
        icon,
        color,
    } = &batch.kind
    else {
        panic!("expected tab arrow icon batch");
    };
    assert_eq!(arrows.len(), TABS);
    assert_eq!(*icon, Icon::ArrowRight);
    assert_eq!(*color, Some([0.5, 0.5, 0.5, 1.0].into()));
    for (index, arrow) in arrows.iter().enumerate() {
        let expected_cell_x = 10.0 + (index % 40) as f32 * 10.0;
        let expected_cell_y = (index / 40) as f32 * 14.0;
        // 箭头按字符单元高度的 0.55 居中放置。
        let extent = (14.0f32 * 0.55).clamp(6.0, 14.0);
        assert!((arrow.width - extent).abs() < f32::EPSILON);
        assert!(
            (arrow.x - (expected_cell_x + (10.0 - extent) / 2.0)).abs() < f32::EPSILON,
            "arrow {index} x mismatch"
        );
        assert!(
            (arrow.y - (expected_cell_y + (14.0 - extent) / 2.0)).abs() < f32::EPSILON,
            "arrow {index} y mismatch"
        );
    }
    // 批次外的任何 slot 都不承载 Tab 箭头。
    for slot in [61u64, 100, 200, 255] {
        assert!(
            scene.primitive(PrimitiveId { node: id(1), slot }).is_none(),
            "slot {slot} must stay empty"
        );
    }
}

#[test]
fn text_input_paints_additional_cursors_as_a_batch_beside_the_primary_caret() {
    let mut input = node(1, None, &[]);
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 40.0,
                y: 0.0,
                width: 84.0,
                height: 48.0,
            },
            content: nana_ui_runtime::TextValue::from("a\nb\nc"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
        },
        selection: Vec::new(),
        caret: Some(LayoutBox {
            x: 48.0,
            y: 8.0,
            width: 1.0,
            height: 16.0,
        }),
        additional_carets: vec![
            LayoutBox {
                x: 8.0,
                y: 24.0,
                width: 1.0,
                height: 16.0,
            },
            LayoutBox {
                x: 20.0,
                y: 40.0,
                width: 1.0,
                height: 16.0,
            },
        ],
        additional_caret_color: [0.2, 0.2, 0.2, 0.55],
        preedit: Vec::new(),
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        occurrence_markers: Vec::new(),
        drop_indicator: None,
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        steppers: None,
        minimap: None,
        sticky_line: None,
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        indent_guides: Vec::new(),
        line_labels: Vec::new(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
    };
    set_text_input_paint(&mut input, &geometry);

    let mut scene = UiScene::new();
    scene.apply_delta([input], []);

    // 主光标保持单矩形 slot 4。
    let caret = scene
        .primitives()
        .find(|primitive| primitive.id.slot == 4)
        .expect("primary caret");
    assert_eq!(caret.bounds.y, 8.0);

    // 附加光标合并为一个半透明 quad 批次（slot 13）。
    let batch = scene
        .primitives()
        .find(|primitive| primitive.id.slot == 13)
        .expect("additional caret batch");
    let ScenePrimitiveKind::QuadBatch {
        bounds: rects,
        background,
        ..
    } = &batch.kind
    else {
        panic!("expected quad batch");
    };
    assert_eq!(rects.len(), 2);
    assert_eq!(rects[0].y, 24.0);
    assert_eq!(rects[1].y, 40.0);
    assert_eq!(
        *background,
        Some(nana_ui_core::PaintColor::srgb([0.2, 0.2, 0.2, 0.55]))
    );
}

#[test]
fn text_input_editor_chrome_paints_caret_line_brackets_and_indent_guides() {
    let mut input = node(1, None, &[]);
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 8.0,
                y: 0.0,
                width: 84.0,
                height: 48.0,
            },
            content: nana_ui_runtime::TextValue::from("ab"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
        },
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        // 当前行条与选区同层（slot 1）。
        caret_line: Some((
            LayoutBox {
                x: 8.0,
                y: 0.0,
                width: 84.0,
                height: 16.0,
            },
            [0.18, 0.18, 0.18, 1.0],
        )),
        // 括号匹配两端共用 accent 描边。
        bracket_markers: vec![
            (
                LayoutBox {
                    x: 8.0,
                    y: 0.0,
                    width: 6.0,
                    height: 16.0,
                },
                [0.48, 0.73, 0.94, 1.0],
            ),
            (
                LayoutBox {
                    x: 20.0,
                    y: 16.0,
                    width: 6.0,
                    height: 16.0,
                },
                [0.48, 0.73, 0.94, 1.0],
            ),
        ],
        // 缩进参考线：两条 1px 竖线一个批次。
        indent_guides: vec![
            (
                LayoutBox {
                    x: 10.0,
                    y: 0.0,
                    width: 1.0,
                    height: 16.0,
                },
                [0.16, 0.16, 0.16, 1.0],
            ),
            (
                LayoutBox {
                    x: 10.0,
                    y: 16.0,
                    width: 1.0,
                    height: 16.0,
                },
                [0.16, 0.16, 0.16, 1.0],
            ),
        ],
        line_labels: Vec::new(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        occurrence_markers: Vec::new(),
        drop_indicator: None,
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        steppers: None,
        minimap: None,
        sticky_line: None,
    };
    set_text_input_paint(&mut input, &geometry);

    let mut scene = UiScene::new();
    scene.apply_delta([input], []);
    let primitive = |slot: u64| {
        scene
            .primitive(PrimitiveId { node: id(1), slot })
            .expect("chrome primitive")
    };
    // 当前行条是 slot 1 的单个填充 quad。
    let line = primitive(1);
    let ScenePrimitiveKind::Quad { background, .. } = &line.kind else {
        panic!("expected caret line quad");
    };
    assert_eq!(
        *background,
        Some(nana_ui_core::PaintColor::srgb([0.18, 0.18, 0.18, 1.0]))
    );
    assert_eq!(line.bounds.width, 84.0);
    // 缩进参考线是 slot 10 的填充批次，同一颜色合并。
    let guides = primitive(10);
    let ScenePrimitiveKind::QuadBatch {
        bounds, background, ..
    } = &guides.kind
    else {
        panic!("expected indent guide batch");
    };
    assert_eq!(bounds.len(), 2);
    assert_eq!(
        *background,
        Some(nana_ui_core::PaintColor::srgb([0.16, 0.16, 0.16, 1.0]))
    );
    // 括号匹配是 slot 12 的描边批次（无填充，不遮挡字形）。
    let brackets = primitive(12);
    let ScenePrimitiveKind::QuadBatch {
        bounds,
        background,
        border_color,
        border_width,
        ..
    } = &brackets.kind
    else {
        panic!("expected bracket batch");
    };
    assert_eq!(bounds.len(), 2);
    assert_eq!(*background, None);
    assert_eq!(
        *border_color,
        Some(nana_ui_core::PaintColor::srgb([0.48, 0.73, 0.94, 1.0]))
    );
    assert_eq!(*border_width, 1.0);
}

#[test]
fn text_input_geometry_paints_selection_text_caret_preedit_and_focus_in_order() {
    let mut input = node(1, None, &[]);
    input.source_style = NodeStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint_colors: nana_ui_core::PaintColorSlots {
                background: Some(nana_ui_core::PaintColor::srgb([0.1, 0.1, 0.1, 1.0])),
                border: Some(nana_ui_core::PaintColor::srgb([0.3, 0.3, 0.3, 1.0])),
                ..Default::default()
            }
            .into(),
            border_width: Some(1.0),
            border_radius: Some(6.0),
            overflow_x: nana_ui_core::OverflowSpec::Hidden,
            opacity: Some(0.5),
            transforms: nana_ui_core::TransformStyle {
                transform: Some(nana_ui_core::PaintTransform {
                    e: 4.0,
                    f: 6.0,
                    ..Default::default()
                }),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 8.0,
                y: 0.0,
                width: 84.0,
                height: 32.0,
            },
            content: nana_ui_runtime::TextValue::from("release/next"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
        },
        selection: (0..10)
            .map(|line| LayoutBox {
                x: 8.0,
                y: 8.0 + line as f32 * 16.0,
                width: 40.0 + line as f32,
                height: 16.0,
            })
            .collect(),
        caret: Some(LayoutBox {
            x: 48.0,
            y: 8.0,
            width: 1.0,
            height: 16.0,
        }),
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: vec![
            LayoutBox {
                x: 48.0,
                y: 23.0,
                width: 18.0,
                height: 1.0,
            },
            LayoutBox {
                x: 8.0,
                y: 39.0,
                width: 24.0,
                height: 1.0,
            },
        ],
        background: Some([0.1, 0.1, 0.1, 1.0].into()),
        border: Some([0.3, 0.3, 0.3, 1.0].into()),
        border_width: 1.0,
        focus_ring: Some([0.2, 0.6, 1.0, 1.0].into()),
        selection_color: [0.2, 0.4, 0.7, 0.4].into(),
        caret_color: [0.2, 0.6, 1.0, 1.0],
        preedit_color: [0.2, 0.6, 1.0, 1.0],
        occurrence_markers: Vec::new(),
        drop_indicator: None,
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        steppers: None,
        minimap: None,
        sticky_line: None,
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        indent_guides: Vec::new(),
        line_labels: Vec::new(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
    };
    set_text_input_paint(&mut input, &geometry);

    let mut scene = UiScene::new();
    scene.apply_delta([input], []);
    assert_eq!(scene.primitives().count(), 6);
    for slot in [0, 1, 2, 4, 5, 7] {
        assert!(scene.primitive(PrimitiveId { node: id(1), slot }).is_some());
    }
    assert!(matches!(
        scene.primitive(PrimitiveId { node: id(1), slot: 2 }).unwrap().kind,
        ScenePrimitiveKind::Text {
            ref content,
            wrap: true,
            vertical_alignment: TextVerticalAlignment::Top,
            ..
        } if content == "release/next"
    ));
    for slot in [1, 5] {
        let id = PrimitiveId { node: id(1), slot };
        let primitive = scene.primitive(id).unwrap();
        assert_eq!(
            scene.draw_primitive(id).unwrap().transform.0[4..],
            [4.0, 6.0]
        );
        assert_eq!(primitive.opacity, 0.5);
        assert_eq!(primitive.clips.len(), 2);
        let expected_count = if slot == 1 { 10 } else { 2 };
        assert!(matches!(
            primitive.kind,
            ScenePrimitiveKind::QuadBatch { ref bounds, .. }
                if bounds.len() == expected_count
        ));
    }

    let mut single_line = node(2, None, &[]);
    set_text_input_paint(&mut single_line, &input_text_geometry(false));
    scene.apply_delta([single_line], []);
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(2),
                slot: 2
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text {
            wrap: false,
            vertical_alignment: TextVerticalAlignment::Center,
            ..
        }
    ));
}

fn input_text_geometry(multiline: bool) -> nana_ui_runtime::TextInputGeometry {
    nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline,
        scroll: None,
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 8.0,
                y: 0.0,
                width: 84.0,
                height: 32.0,
            },
            content: nana_ui_runtime::TextValue::from("release/next"),
            color: Some([1.0; 4].into()),
            font_size: 13.0,
            font_weight: None,
        },
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: [0.2, 0.4, 0.7, 0.4].into(),
        caret_color: [0.2, 0.6, 1.0, 1.0],
        preedit_color: [0.2, 0.6, 1.0, 1.0],
        occurrence_markers: Vec::new(),
        drop_indicator: None,
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        steppers: None,
        minimap: None,
        sticky_line: None,
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        indent_guides: Vec::new(),
        line_labels: Vec::new(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
    }
}

#[test]
fn feedback_geometry_emits_semantic_quad_text_and_icon_primitives() {
    let widget_text = |content: &str, y: f32, size: f32, weight: Option<u16>| {
        nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
            nana_ui_runtime::scene_contract::WidgetText {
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
                spans: nana_ui_runtime::scene_contract::WidgetTextSpans::None,
                preserve_lines: None,
                line_height: None,
                tabular_nums: false,
                ..Default::default()
            },
        )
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
    let mut badge_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        root_surface: Some(nana_ui_runtime::scene_contract::WidgetRootSurface {
            background: Some(Some([0.1, 0.8, 0.4, 0.12].into())),
            ..Default::default()
        }),
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    badge_paint.push(2, widget_text("Online", 0.0, 11.0, Some(500)));
    badge_paint.push(
        3,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
            nana_ui_runtime::scene_contract::WidgetQuad {
                rect: LayoutBox {
                    x: 8.0,
                    y: 8.0,
                    width: 3.0,
                    height: 3.0,
                },
                fill: Some([0.1, 0.8, 0.4, 1.0].into()),
                corner_radius: [1.5; 4],
                ..Default::default()
            },
        ),
    );
    badge.widget_paint = Some(Arc::new(badge_paint));

    let mut validation = node(2, None, &[]);
    let mut validation_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    validation_paint.push(2, widget_text("Required", 0.0, 11.0, None));
    validation_paint.push(
        3,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
            nana_ui_runtime::scene_contract::WidgetQuad {
                rect: LayoutBox {
                    x: 4.0,
                    y: 7.0,
                    width: 5.0,
                    height: 5.0,
                },
                border: Some(([0.9, 0.2, 0.2, 1.0].into(), 1.0)),
                corner_radius: [2.5; 4],
                ..Default::default()
            },
        ),
    );
    validation.widget_paint = Some(Arc::new(validation_paint));

    let mut empty = node(3, None, &[]);
    let empty_clip = LayoutBox {
        x: 16.0,
        y: 24.0,
        width: 68.0,
        height: 52.0,
    };
    let mut empty_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        root_paint: nana_ui_runtime::scene_contract::RootSurfacePaint::CssOnly,
        role: nana_ui_runtime::scene_contract::VisualRole::CLIPS_DESCENDANTS,
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    empty_paint.push_tagged(
        nana_ui_runtime::scene_contract::WidgetTaggedOp::new(
            2,
            nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
                nana_ui_runtime::scene_contract::WidgetText {
                    wrap: true,
                    vertical_alignment: nana_ui_runtime::TextVerticalAlignment::Top,
                    line_height: Some(None),
                    ..match widget_text("No files", 26.0, 13.0, Some(600)) {
                        nana_ui_runtime::scene_contract::WidgetPaintOp::Text(text) => text,
                        _ => unreachable!(),
                    }
                },
            ),
        )
        .with_extra_clip(empty_clip),
    );
    empty_paint.push_tagged(
        nana_ui_runtime::scene_contract::WidgetTaggedOp::new(
            3,
            nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
                nana_ui_runtime::scene_contract::WidgetIcon {
                    bounds: LayoutBox {
                        x: 40.0,
                        y: 2.0,
                        width: 22.0,
                        height: 22.0,
                    },
                    glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Icon(
                        nana_ui_core::Icon::Folder,
                    ),
                    color: Some([0.5, 0.5, 0.5, 1.0].into()),
                    align_to_adjacent_text: false,
                },
            ),
        )
        .with_extra_clip(empty_clip),
    );
    empty_paint.push_tagged(
        nana_ui_runtime::scene_contract::WidgetTaggedOp::new(
            4,
            nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
                nana_ui_runtime::scene_contract::WidgetText {
                    wrap: true,
                    vertical_alignment: nana_ui_runtime::TextVerticalAlignment::Top,
                    line_height: Some(None),
                    ..match widget_text("Create one", 46.0, 12.0, None) {
                        nana_ui_runtime::scene_contract::WidgetPaintOp::Text(text) => text,
                        _ => unreachable!(),
                    }
                },
            ),
        )
        .with_extra_clip(empty_clip),
    );
    empty.widget_paint = Some(Arc::new(empty_paint));

    let mut labeled = node(4, None, &[]);
    let mut labeled_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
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
    let mut compact_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        root_paint: nana_ui_runtime::scene_contract::RootSurfacePaint::CssOnly,
        role: nana_ui_runtime::scene_contract::VisualRole::CLIPS_DESCENDANTS,
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    compact_paint.push_tagged(
        nana_ui_runtime::scene_contract::WidgetTaggedOp::new(
            2,
            nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
                nana_ui_runtime::scene_contract::WidgetText {
                    wrap: true,
                    vertical_alignment: nana_ui_runtime::TextVerticalAlignment::Top,
                    line_height: Some(None),
                    ..match widget_text("空状态", 2.0, 12.0, Some(600)) {
                        nana_ui_runtime::scene_contract::WidgetPaintOp::Text(text) => text,
                        _ => unreachable!(),
                    }
                },
            ),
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
        Some(nana_ui_core::Icon::Folder)
    );
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(3),
                slot: 4
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text { size: 12.0, .. }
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
            wrap: true,
            horizontal_alignment: TextHorizontalAlignment::Start,
            vertical_alignment: TextVerticalAlignment::Top,
            ..
        }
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
            wrap: true,
            horizontal_alignment: TextHorizontalAlignment::Start,
            vertical_alignment: TextVerticalAlignment::Top,
            ..
        }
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
            size: type_scale::HINT,
            weight: None,
            ..
        }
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
            size: 12.0,
            weight: Some(600),
            ..
        }
    ));
}

#[test]
fn labeled_value_and_card_text_primitives_enable_ellipsis() {
    // 长文本区域(label/value/标题)必须开启省略截断,否则 Start/End 对齐
    // 的溢出会盖过属性行对侧内容(如完整文件路径)。
    let long_path: Arc<str> = Arc::from("/Users/dev/workspace/very-long-project/assets/textures");

    let mut labeled = node(1, None, &[]);
    let mut labeled_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    let widget_region =
        |content: Arc<str>, y: f32, horizontal_alignment: TextHorizontalAlignment| {
            nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
                nana_ui_runtime::scene_contract::WidgetText {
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
                    spans: nana_ui_runtime::scene_contract::WidgetTextSpans::None,
                    preserve_lines: None,
                    line_height: None,
                    tabular_nums: false,
                    ..Default::default()
                },
            )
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
    let mut card_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        role: nana_ui_runtime::scene_contract::VisualRole::TITLE_TEXT,
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    card_paint.push_tagged(styled_node_text(
        2,
        nana_ui_runtime::scene_contract::WidgetText {
            bounds: LayoutBox {
                x: 10.0,
                y: 8.0,
                width: 60.0,
                height: 18.0,
            },
            content: nana_ui_runtime::TextValue::from("渲染管线 / Render Pipeline Settings"),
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
        nana_ui_runtime::scene_contract::NodeTextAdopt::Always,
        nana_ui_runtime::scene_contract::NodeTextClip::OnOverflow,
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
            ellipsis: true,
            horizontal_alignment: TextHorizontalAlignment::Start,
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
        ScenePrimitiveKind::Text {
            ellipsis: true,
            horizontal_alignment: TextHorizontalAlignment::End,
            ..
        }
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(2),
                slot: 2
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text { ellipsis: true, .. }
    ));
}

#[test]
fn action_menu_item_label_and_hint_text_primitives_enable_ellipsis() {
    let text = |content: &'static str, x, width, align| {
        nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
            nana_ui_runtime::scene_contract::WidgetText {
                bounds: LayoutBox {
                    x,
                    y: 4.0,
                    width,
                    height: 18.0,
                },
                content: nana_ui_runtime::TextValue::from(content),
                color: None,
                font_size: 13.0,
                font_weight: None,
                horizontal_alignment: align,
                vertical_alignment: TextVerticalAlignment::Center,
                ellipsis: true,
                ..Default::default()
            },
        )
    };

    let mut item = node(1, None, &[]);
    let mut paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    paint.push(
        3,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
            nana_ui_runtime::scene_contract::WidgetIcon {
                bounds: LayoutBox {
                    x: 8.0,
                    y: 6.0,
                    width: 16.0,
                    height: 16.0,
                },
                glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Icon(
                    nana_ui_core::Icon::Folder,
                ),
                color: Some([0.8, 0.8, 0.8, 1.0].into()),
                align_to_adjacent_text: false,
            },
        ),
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
            ellipsis: true,
            horizontal_alignment: TextHorizontalAlignment::Start,
            ..
        }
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
            ellipsis: true,
            horizontal_alignment: TextHorizontalAlignment::End,
            ..
        }
    ));
}

#[test]
fn modal_frame_emits_distinct_scrim_surface_and_intrinsic_text_slots() {
    let mut modal = node(50, None, &[]);
    let visual = nana_ui_runtime::ModalFrameVisual {
        title: Arc::from("Delete project"),
        description: Some(Arc::from("This cannot be undone")),
        body_text: None,
        kind: nana_ui_runtime::ModalSurfaceKind::Confirm(nana_ui_core::DialogSize::Compact),
        busy: false,
        danger: false,
        slots: nana_ui_runtime::ModalSlots::default(),
        surface_painter: None,
    };
    let text = |content: &'static str, y, height, size, weight| ComponentTextRegion {
        bounds: LayoutBox {
            x: 206.0,
            y,
            width: 388.0,
            height,
        },
        content: nana_ui_runtime::TextValue::from(content),
        color: Some([1.0; 4].into()),
        font_size: size,
        font_weight: weight,
    };
    let mut geometry = nana_ui_runtime::ModalFrameGeometry {
        scrim: LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0,
        },
        surface: LayoutBox {
            x: 190.0,
            y: 72.0,
            width: 420.0,
            height: 180.0,
        },
        body: LayoutBox {
            x: 206.0,
            y: 130.0,
            width: 388.0,
            height: 80.0,
        },
        title: text("Delete project", 86.0, 20.0, 14.0, Some(600)),
        description: Some(text("This cannot be undone", 110.0, 18.0, 12.0, None)),
        body_text: None,
        background: [0.1, 0.1, 0.1, 1.0],
        border: [0.3, 0.3, 0.3, 1.0],
        elevation: ComponentElevation {
            color: nana_ui_core::PaintColor::Srgb {
                rgba: [0.0, 0.0, 0.0, 0.24],
            },
            offset_x: 0.0,
            offset_y: 8.0,
            blur_radius: 24.0,
            spread_radius: 0.0,
            inset: false,
        },
        corner_radius: 10.0,
        header_divider: None,
        footer_divider: None,
        scrim_color: [0.0, 0.0, 0.0, 0.45],
        scrim_blur: 0.0,
        scrim_opacity: 1.0,
        surface_paint: None,
    };
    modal.widget_paint = Some(Arc::new(visual.paint_with_geometry(
        &geometry,
        modal.layout,
        None,
    )));
    let mut scene = UiScene::default();
    scene.apply_delta([modal.clone()], []);
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(50),
                slot: 10
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Quad {
            background: Some(nana_ui_core::PaintColor::Srgb {
                rgba: [0.0, 0.0, 0.0, 0.45]
            }),
            ..
        }
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(50),
                slot: 11
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Quad {
            border_color: None,
            border_width: 0.0,
            corner_radius,
            shadow: Some(_),
            ..
        } if corner_radius
            .iter()
            .all(|r| (*r - UI_METRICS.radius_md).abs() < f32::EPSILON)
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(50),
                slot: 12
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text {
            wrap: true,
            horizontal_alignment: TextHorizontalAlignment::Start,
            ..
        }
    ));
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(50),
                slot: 13
            })
            .is_some()
    );

    // A title content slot leaves the title text empty: nothing is drawn
    // for it, and the description stays.
    geometry.title.content = nana_ui_runtime::TextValue::from("");
    modal.widget_paint = Some(Arc::new(visual.paint_with_geometry(
        &geometry,
        modal.layout,
        None,
    )));
    scene.apply_delta([modal], []);
    let slot = |slot| scene.primitive(PrimitiveId { node: id(50), slot });
    assert!(slot(12).is_none());
    assert!(slot(13).is_some());
}

/// A dialog card is rounded and divided as its geometry says: the radius
/// the theme's recipe resolved, and a hairline quad per divider, in the
/// divider's colour, over the card.
#[test]
fn modal_frame_paints_the_recipe_radius_and_section_dividers() {
    let mut modal = node(51, None, &[]);
    let visual = nana_ui_runtime::ModalFrameVisual {
        title: Arc::from("新建文件夹"),
        description: None,
        body_text: None,
        kind: nana_ui_runtime::ModalSurfaceKind::Dialog(nana_ui_core::DialogSize::Default),
        busy: false,
        danger: false,
        slots: nana_ui_runtime::ModalSlots::default(),
        surface_painter: None,
    };
    let surface = LayoutBox {
        x: 140.0,
        y: 72.0,
        width: 520.0,
        height: 200.0,
    };
    let header_rule = LayoutBox {
        y: 112.0,
        height: 1.0,
        ..surface
    };
    let footer_rule = LayoutBox {
        y: 219.0,
        height: 1.0,
        ..surface
    };
    let rule_color = [0.2, 0.2, 0.2, 1.0];
    let geometry = nana_ui_runtime::ModalFrameGeometry {
        scrim: LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0,
        },
        surface,
        body: LayoutBox {
            y: 125.0,
            height: 80.0,
            ..surface
        },
        title: ComponentTextRegion {
            bounds: LayoutBox {
                x: 154.0,
                y: 84.0,
                width: 492.0,
                height: 17.0,
            },
            content: nana_ui_runtime::TextValue::from("新建文件夹"),
            color: Some([1.0; 4].into()),
            font_size: 14.0,
            font_weight: Some(600),
        },
        description: None,
        body_text: None,
        background: [0.1, 0.1, 0.1, 1.0],
        border: [0.0; 4],
        elevation: ComponentElevation {
            color: nana_ui_core::PaintColor::Srgb {
                rgba: [0.0, 0.0, 0.0, 0.45],
            },
            offset_x: 0.0,
            offset_y: 14.0,
            blur_radius: 40.0,
            spread_radius: 0.0,
            inset: false,
        },
        corner_radius: 20.0,
        header_divider: Some((header_rule, rule_color)),
        footer_divider: Some((footer_rule, rule_color)),
        scrim_color: [0.0, 0.0, 0.0, 0.73],
        scrim_blur: 2.0,
        scrim_opacity: 1.0,
        surface_paint: None,
    };
    modal.widget_paint = Some(Arc::new(visual.paint_with_geometry(
        &geometry,
        modal.layout,
        None,
    )));
    let mut scene = UiScene::default();
    scene.apply_delta([modal], []);
    let quad = |slot| {
        let primitive = scene
            .primitive(PrimitiveId { node: id(51), slot })
            .unwrap_or_else(|| panic!("slot {slot}"));
        (primitive.bounds, primitive.kind.clone())
    };
    assert!(matches!(
        quad(11).1,
        ScenePrimitiveKind::Quad { corner_radius, .. }
            if corner_radius.iter().all(|r| (*r - 20.0).abs() < f32::EPSILON)
    ));
    // The theme's scrim: its colour, over the window blurred by its blur.
    assert!(matches!(
        quad(10).1,
        ScenePrimitiveKind::Quad {
            background: Some(nana_ui_core::PaintColor::Srgb { rgba }),
            surface,
            ..
        } if rgba == [0.0, 0.0, 0.0, 0.73]
            && matches!(
                surface.backdrop_filter,
                Some(nana_ui_core::BackdropFilter { blur_radius, saturate })
                    if blur_radius == 2.0 && saturate == 1.0
            )
    ));
    for (slot, rule) in [(15, header_rule), (16, footer_rule)] {
        let (bounds, kind) = quad(slot);
        assert_eq!(
            (bounds.x, bounds.y, bounds.width, bounds.height),
            (rule.x, rule.y, rule.width, rule.height)
        );
        assert!(matches!(
            kind,
            ScenePrimitiveKind::Quad {
                background: Some(nana_ui_core::PaintColor::Srgb { rgba }),
                ..
            } if rgba == rule_color
        ));
    }
}

/// A modal frame's node layer is its card's: the card and its text fade
/// with it, the scrim shows by its own `scrim_opacity` instead, and the
/// layer's transform turns about the card's centre, not the window's.
#[test]
fn a_modal_frames_layer_fades_and_turns_its_card_not_its_scrim() {
    use nana_ui_core::motion::{
        AnimationPlayback, Easing, MotionCurve, MotionTargetId, MotionTiming, MotionTrack,
        MotionTrackId, MotionValue, PresentationStore,
    };
    let mut modal = node(52, None, &[]);
    modal.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 800.0,
        height: 600.0,
    };
    let visual = nana_ui_runtime::ModalFrameVisual {
        title: Arc::from("导出"),
        description: None,
        body_text: None,
        kind: nana_ui_runtime::ModalSurfaceKind::Dialog(nana_ui_core::DialogSize::Default),
        busy: false,
        danger: false,
        slots: nana_ui_runtime::ModalSlots::default(),
        surface_painter: None,
    };
    let surface = LayoutBox {
        x: 140.0,
        y: 72.0,
        width: 520.0,
        height: 200.0,
    };
    let geometry = nana_ui_runtime::ModalFrameGeometry {
        scrim: modal.layout,
        surface,
        body: surface,
        title: ComponentTextRegion {
            bounds: surface,
            content: nana_ui_runtime::TextValue::from("导出"),
            color: Some([1.0; 4].into()),
            font_size: 14.0,
            font_weight: Some(600),
        },
        description: None,
        body_text: None,
        background: [0.1, 0.1, 0.1, 1.0],
        border: [0.0; 4],
        elevation: ComponentElevation {
            color: nana_ui_core::PaintColor::Srgb {
                rgba: [0.0, 0.0, 0.0, 0.45],
            },
            offset_x: 0.0,
            offset_y: 14.0,
            blur_radius: 40.0,
            spread_radius: 0.0,
            inset: false,
        },
        corner_radius: 10.0,
        header_divider: None,
        footer_divider: None,
        scrim_color: [0.0, 0.0, 0.0, 0.45],
        scrim_blur: 0.0,
        scrim_opacity: 0.4,
        surface_paint: None,
    };
    modal.widget_paint = Some(Arc::new(visual.paint_with_geometry(
        &geometry,
        modal.layout,
        None,
    )));
    let mut scene = UiScene::default();
    scene.apply_delta([modal], []);
    let track = |track, property, from, to| {
        MotionTrack::transition(
            MotionTrackId::new(track).unwrap(),
            MotionTargetId::new(52).unwrap(),
            property,
            from,
            to,
            MotionTiming::new(
                std::time::Duration::ZERO,
                std::time::Duration::from_millis(100),
                std::time::Duration::from_millis(16),
            ),
            MotionCurve::Easing(Easing::Linear),
            AnimationPlayback::default(),
        )
    };
    let half = nana_ui_core::PaintTransform {
        a: 0.5,
        d: 0.5,
        ..nana_ui_core::PaintTransform::default()
    };
    let mut store = PresentationStore::new();
    store.insert(
        track(
            7,
            nana_ui_core::motion::AnimatableProperty::Opacity,
            MotionValue::Scalar(0.0),
            MotionValue::Scalar(1.0),
        ),
        MotionValue::Scalar(1.0),
    );
    store.insert(
        track(
            8,
            nana_ui_core::motion::AnimatableProperty::Transform,
            MotionValue::Transform(half),
            MotionValue::Transform(half),
        ),
        MotionValue::Transform(nana_ui_core::PaintTransform::default()),
    );
    scene.apply_presentation(&store, crate::LAYER_PROMOTE_HOLD, None);
    let draw = |slot| {
        scene
            .draw_primitive(PrimitiveId { node: id(52), slot })
            .unwrap_or_else(|| panic!("slot {slot}"))
    };
    let faded = 16.0 / 100.0;
    assert!(
        (draw(11).paint_opacity - 1.0).abs() < 1e-3,
        "the card paints inside its opacity group"
    );
    assert!(
        (draw(12).paint_opacity - 1.0).abs() < 1e-3,
        "its title shares the group"
    );
    assert!((scene.primitive_opacity_groups(draw(11).primitive)[0].opacity - faded).abs() < 1e-3);
    assert!(
        scene
            .primitive_opacity_groups(draw(10).primitive)
            .is_empty(),
        "the scrim is outside the card group"
    );
    assert!(
        (draw(10).paint_opacity - 0.4).abs() < 1e-6,
        "the scrim fades by its own opacity, not the card's"
    );
    let scrim = draw(10);
    let encode =
        scene.compositor_primitive_encode(scrim.primitive, scrim.transform, scrim.paint_opacity);
    assert!((encode.opacity - 0.4).abs() < 1e-6);
    let layer = scene.compositor_layer(id(52)).expect("the card's layer");
    let [a, b, c, d, e, f] = layer.transform.0;
    let (cx, cy) = (
        surface.x + surface.width / 2.0,
        surface.y + surface.height / 2.0,
    );
    let (x, y) = (a * cx + c * cy + e, b * cx + d * cy + f);
    assert!(
        (x - cx).abs() < 1e-3 && (y - cy).abs() < 1e-3,
        "the card's centre stays put: ({x}, {y})"
    );
}

#[test]
fn command_palette_title_and_query_sort_above_surface_quads() {
    let mut palette = node(60, None, &[]);
    let text = |content: &'static str, y, height, size, weight| ComponentTextRegion {
        bounds: LayoutBox {
            x: 24.0,
            y,
            width: 360.0,
            height,
        },
        content: nana_ui_runtime::TextValue::from(content),
        color: Some([1.0; 4].into()),
        font_size: size,
        font_weight: weight,
    };
    let layout = nana_ui_runtime::CommandPaletteLayout {
        scrim: LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0,
        },
        surface: LayoutBox {
            x: 160.0,
            y: 80.0,
            width: 480.0,
            height: 240.0,
        },
        title: text("命令", 96.0, 22.0, 16.0, Some(600)),
        input_box: LayoutBox {
            x: 12.0,
            y: 132.0,
            width: 384.0,
            height: 32.0,
        },
        input: text("工作区", 132.0, 32.0, 13.0, None),
        empty: Some(text("没有可用操作", 176.0, 40.0, 12.0, None)),
        rows: Vec::new(),
        background: [0.1, 0.1, 0.1, 1.0],
        input_background: [0.08, 0.08, 0.08, 1.0],
        input_border: [0.3, 0.3, 0.3, 1.0],
        elevation: ComponentElevation {
            color: nana_ui_core::PaintColor::Srgb {
                rgba: [0.0, 0.0, 0.0, 0.4],
            },
            offset_x: 0.0,
            offset_y: 12.0,
            blur_radius: 24.0,
            spread_radius: 0.0,
            inset: false,
        },
    };
    palette.widget_paint = Some(Arc::new(layout.to_widget_paint(palette.chrome_radii)));

    let mut scene = UiScene::default();
    scene.apply_delta([palette], []);
    let node = id(60);
    let ordered = scene
        .primitives()
        .filter(|primitive| primitive.node == node)
        .collect::<Vec<_>>();
    let position = |slot: u64| {
        ordered
            .iter()
            .position(|primitive| primitive.id.slot == slot)
            .unwrap_or_else(|| panic!("missing command-palette slot {slot}"))
    };
    let surface = scene.primitive(PrimitiveId { node, slot: 11 }).unwrap();
    let input_quad = scene.primitive(PrimitiveId { node, slot: 12 }).unwrap();
    let title = scene.primitive(PrimitiveId { node, slot: 20 }).unwrap();
    let query = scene.primitive(PrimitiveId { node, slot: 21 }).unwrap();
    let empty = scene.primitive(PrimitiveId { node, slot: 22 }).unwrap();

    assert!(matches!(surface.kind, ScenePrimitiveKind::Quad { .. }));
    assert!(matches!(input_quad.kind, ScenePrimitiveKind::Quad { .. }));
    assert!(matches!(
        &title.kind,
        ScenePrimitiveKind::Text { content, .. } if content == "命令"
    ));
    assert!(matches!(
        &query.kind,
        ScenePrimitiveKind::Text { content, .. } if content == "工作区"
    ));
    assert!(matches!(&empty.kind, ScenePrimitiveKind::Text { .. }));
    assert_eq!(title.z_index, surface.z_index);
    assert_eq!(query.z_index, input_quad.z_index);
    assert_eq!(title.document_order, surface.document_order);
    assert_eq!(query.document_order, input_quad.document_order);
    assert!(
        position(20) > position(11) && position(20) > position(12),
        "title must sort after surface and input quads"
    );
    assert!(
        position(21) > position(11) && position(21) > position(12),
        "query must sort after surface and input quads"
    );
    assert!(
        position(22) > position(11) && position(22) > position(12),
        "empty text must sort after surface and input quads"
    );
    assert!(scene.primitive(PrimitiveId { node, slot: 2 }).is_none());
    assert!(scene.primitive(PrimitiveId { node, slot: 3 }).is_none());
    assert!(scene.primitive(PrimitiveId { node, slot: 4 }).is_none());
}

#[test]
fn docked_drawer_extends_the_flush_edge_so_clipping_squares_that_side() {
    let mut drawer = node(52, None, &[]);
    let visual = nana_ui_runtime::ModalFrameVisual {
        title: Arc::from("Inspector"),
        description: None,
        body_text: None,
        kind: nana_ui_runtime::ModalSurfaceKind::Drawer(DrawerSide::Right),
        busy: false,
        danger: false,
        slots: nana_ui_runtime::ModalSlots::default(),
        surface_painter: None,
    };
    let geometry = nana_ui_runtime::ModalFrameGeometry {
        scrim: LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 420.0,
            height: 240.0,
        },
        surface: LayoutBox {
            x: 60.0,
            y: 0.0,
            width: 360.0,
            height: 240.0,
        },
        body: LayoutBox {
            x: 76.0,
            y: 64.0,
            width: 328.0,
            height: 160.0,
        },
        title: ComponentTextRegion {
            bounds: LayoutBox {
                x: 76.0,
                y: 14.0,
                width: 280.0,
                height: 17.0,
            },
            content: nana_ui_runtime::TextValue::from("Inspector"),
            color: Some([1.0; 4].into()),
            font_size: 14.0,
            font_weight: Some(600),
        },
        description: None,
        body_text: None,
        background: [0.1, 0.1, 0.1, 1.0],
        border: [0.0; 4],
        elevation: ComponentElevation {
            color: nana_ui_core::PaintColor::Srgb {
                rgba: [0.0, 0.0, 0.0, 0.45],
            },
            offset_x: 0.0,
            offset_y: 14.0,
            blur_radius: 30.0,
            spread_radius: 0.0,
            inset: false,
        },
        corner_radius: 10.0,
        header_divider: None,
        footer_divider: None,
        scrim_color: [0.0, 0.0, 0.0, 0.45],
        scrim_blur: 0.0,
        scrim_opacity: 1.0,
        surface_paint: None,
    };
    drawer.widget_paint = Some(Arc::new(visual.paint_with_geometry(
        &geometry,
        drawer.layout,
        None,
    )));
    let mut scene = UiScene::default();
    scene.apply_delta([drawer], []);
    let surface = scene
        .primitive(PrimitiveId {
            node: id(52),
            slot: 11,
        })
        .unwrap();
    assert!((surface.bounds.width - (360.0 + UI_METRICS.radius_md)).abs() < f32::EPSILON);
    assert!((surface.bounds.x - 60.0).abs() < f32::EPSILON);
    assert_eq!(surface.clips.len(), 1);
    assert!((surface.clips[0].bounds.width - 420.0).abs() < f32::EPSILON);
}

#[test]
fn confirm_action_scene_restores_label_after_busy_spinner_clears() {
    let mut action = node(51, None, &[]);
    let label_op = |bounds| {
        nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
            nana_ui_runtime::scene_contract::WidgetText {
                bounds,
                content: nana_ui_runtime::TextValue::from("Delete"),
                color: Some([1.0; 4].into()),
                font_size: 13.0,
                font_weight: Some(500),
                horizontal_alignment: TextHorizontalAlignment::Center,
                vertical_alignment: nana_ui_runtime::TextVerticalAlignment::Center,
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
        )
    };
    let label_bounds = LayoutBox {
        x: 10.0,
        y: 10.0,
        width: 80.0,
        height: 24.0,
    };
    let mut busy_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        root_surface: Some(nana_ui_runtime::scene_contract::WidgetRootSurface {
            background: Some(Some([0.8, 0.1, 0.1, 1.0].into())),
            border_color: Some(None),
            border_width: Some(0.0),
            ..Default::default()
        }),
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    busy_paint.push(2, label_op(label_bounds));
    busy_paint.push(
        3,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
            nana_ui_runtime::scene_contract::WidgetIcon {
                bounds: LayoutBox {
                    x: 42.0,
                    y: 14.0,
                    width: 16.0,
                    height: 16.0,
                },
                glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Spinner { phase: 4 },
                color: None,
                align_to_adjacent_text: false,
            },
        ),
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

    let mut restored_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        root_surface: Some(nana_ui_runtime::scene_contract::WidgetRootSurface {
            background: Some(Some([0.2, 0.4, 0.8, 1.0].into())),
            border_color: Some(None),
            border_width: Some(0.0),
            ..Default::default()
        }),
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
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
    let mut empty_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        root_paint: nana_ui_runtime::scene_contract::RootSurfacePaint::CssOnly,
        role: nana_ui_runtime::scene_contract::VisualRole::CLIPS_DESCENDANTS,
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    empty_paint.push_tagged(
        nana_ui_runtime::scene_contract::WidgetTaggedOp::new(
            2,
            nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
                nana_ui_runtime::scene_contract::WidgetText {
                    bounds: LayoutBox {
                        x: 0.0,
                        y: 22.0,
                        width: 40.0,
                        height: 30.0,
                    },
                    content: nana_ui_runtime::TextValue::from("Title"),
                    color: Some([1.0; 4].into()),
                    font_size: 13.0,
                    font_weight: Some(600),
                    horizontal_alignment: nana_ui_runtime::TextHorizontalAlignment::Start,
                    vertical_alignment: nana_ui_runtime::TextVerticalAlignment::Top,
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
                },
            ),
        )
        .with_extra_clip(content_clip),
    );
    empty_paint.push_tagged(
        nana_ui_runtime::scene_contract::WidgetTaggedOp::new(
            3,
            nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
                nana_ui_runtime::scene_contract::WidgetIcon {
                    bounds: LayoutBox {
                        x: 0.0,
                        y: 0.0,
                        width: 22.0,
                        height: 22.0,
                    },
                    glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Icon(
                        nana_ui_core::Icon::Folder,
                    ),
                    color: Some([0.5, 0.5, 0.5, 1.0].into()),
                    align_to_adjacent_text: false,
                },
            ),
        )
        .with_extra_clip(content_clip),
    );
    empty_paint.push_tagged(
        nana_ui_runtime::scene_contract::WidgetTaggedOp::new(
            4,
            nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
                nana_ui_runtime::scene_contract::WidgetText {
                    bounds: LayoutBox {
                        x: 0.0,
                        y: 58.0,
                        width: 60.0,
                        height: 40.0,
                    },
                    content: nana_ui_runtime::TextValue::from("Message"),
                    color: Some(([0.7; 4]).into()),
                    font_size: 12.0,
                    font_weight: None,
                    horizontal_alignment: nana_ui_runtime::TextHorizontalAlignment::Start,
                    vertical_alignment: nana_ui_runtime::TextVerticalAlignment::Top,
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
                },
            ),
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
    let mut action_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        root_surface: Some(nana_ui_runtime::scene_contract::WidgetRootSurface {
            background: Some(Some([0.2, 0.4, 0.8, 1.0].into())),
            border_color: Some(None),
            border_width: Some(0.0),
            ..Default::default()
        }),
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    action_paint.push(
        2,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
            nana_ui_runtime::scene_contract::WidgetText {
                bounds: LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    ..action.layout
                },
                content: nana_ui_runtime::TextValue::from("Action"),
                color: Some([1.0; 4].into()),
                font_size: 13.0,
                font_weight: None,
                horizontal_alignment: TextHorizontalAlignment::Center,
                vertical_alignment: nana_ui_runtime::TextVerticalAlignment::Center,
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
        ),
    );
    action_paint.push(
        7,
        nana_ui_runtime::scene_contract::WidgetPaintOp::FocusRing {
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

fn default_range_geometry(bounds: LayoutBox, track_girth: f32) -> nana_ui_runtime::RangeGeometry {
    nana_ui_runtime::RangeGeometry {
        caution: None,
        label: None,
        value: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox::default(),
            content: Arc::<str>::from("").into(),
            color: None,
            font_size: 12.0,
            font_weight: None,
        },
        unit: None,
        track: LayoutBox {
            x: bounds.x + 7.0,
            y: bounds.y + (bounds.height - 14.0) / 2.0,
            width: (bounds.width - 14.0).max(0.0),
            height: 14.0,
        },
        track_girth,
        border_width: 1.0,
        thumb_ring: None,
        indicator_color: None,
        ticks: Arc::from([]),
        bounds: None,
        value_thumb: None,
    }
}

fn apply_range_paint(
    node: &mut ExtractedNode,
    visual: &nana_ui_runtime::RangeVisual,
    geometry: &nana_ui_runtime::RangeGeometry,
    focus_color: [f32; 4],
) {
    node.widget_paint = Some(Arc::new(visual.paint_with_geometry(
        geometry,
        node.layout.width,
        &node.style,
        node.focused,
        focus_color,
        nana_ui_core::FOCUS_RING_METRICS,
    )));
}

#[test]
fn standard_control_visuals_expand_without_backend_tag_matching() {
    let mut checkbox = node(1, None, &[]);
    checkbox.text = Some(TextContent {
        value: "Notifications".into(),
    });
    // The boxes Runtime publishes as the checkbox's Indicator and
    // TextContent parts; the scene draws them and places neither itself.
    let indicator = nana_ui_core::ControlSize::Medium.indicator_size();
    let indicator_rect = LayoutBox {
        x: 0.0,
        y: (80.0 - indicator) / 2.0,
        width: indicator,
        height: indicator,
    };
    let mut checkbox_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        root_paint: nana_ui_runtime::scene_contract::RootSurfacePaint::CssOnly,
        ops: vec![nana_ui_runtime::scene_contract::WidgetTaggedOp::new(
            nana_ui_runtime::scene_contract::NODE_TEXT_SLOT,
            nana_ui_runtime::scene_contract::WidgetPaintOp::NodeText(
                nana_ui_runtime::scene_contract::WidgetNodeText::at(LayoutBox {
                    x: 24.0,
                    y: 0.0,
                    width: 76.0,
                    height: 80.0,
                }),
            ),
        )],
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    checkbox_paint.push(
        3,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
            nana_ui_runtime::scene_contract::WidgetQuad {
                rect: indicator_rect,
                fill: Some([0.2, 0.5, 0.9, 1.0].into()),
                border: Some(([0.1, 0.2, 0.3, 1.0].into(), 1.0)),
                ..Default::default()
            },
        ),
    );
    checkbox_paint.push(
        4,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
            nana_ui_runtime::scene_contract::WidgetText {
                bounds: indicator_rect,
                content: "✓".into(),
                color: None,
                font_size: indicator * 0.75,
                font_weight: Some(700),
                horizontal_alignment: TextHorizontalAlignment::Center,
                vertical_alignment: TextVerticalAlignment::Center,
                ellipsis: false,
                wrap: false,
                max_lines: None,
                italic: None,
                underline: None,
                line_through: None,
                spans: nana_ui_runtime::scene_contract::WidgetTextSpans::None,
                preserve_lines: None,
                line_height: None,
                tabular_nums: false,
                ..Default::default()
            },
        ),
    );
    checkbox.widget_paint = Some(Arc::new(checkbox_paint));
    style_mut(&mut checkbox).background = Some([0.2, 0.5, 0.9, 1.0]);
    style_mut(&mut checkbox).border_color = Some([0.1, 0.2, 0.3, 1.0]);

    let mut slider = node(2, None, &[]);
    let slider_visual = nana_ui_runtime::RangeVisual {
        caution: None,
        label: None,
        value: Arc::from("25"),
        limits: None,
        unit: None,
        size: nana_ui_core::ControlSize::Medium,
        ratio: 0.25,
        markers: Arc::from([]),
        ticks: Arc::from([]),
        indicator: None,
        invalid: false,
        rail: None,
        track_gradient: None,
        value_thumb: None,
        editing: false,
        bounds: None,
        reset: false,
    };
    let slider_geometry = default_range_geometry(slider.layout, 4.0);
    style_mut(&mut slider).background = Some([0.2, 0.5, 0.9, 1.0]);
    style_mut(&mut slider).border_color = Some([0.4, 0.4, 0.4, 1.0]);
    apply_range_paint(&mut slider, &slider_visual, &slider_geometry, [0.0; 4]);

    let mut scene = UiScene::new();
    scene.apply_delta([checkbox, slider], []);
    assert_eq!(scene.primitives().count(), 6);
    let checkbox_text = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 2,
        })
        .unwrap();
    assert_eq!(checkbox_text.bounds.x, 24.0);
    assert_eq!(checkbox_text.bounds.width, 76.0);
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 4,
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text { ref content, .. } if content == "✓"
    ));
    assert_eq!(
        scene
            .primitive(PrimitiveId {
                node: id(2),
                slot: 4,
            })
            .unwrap()
            .bounds
            .width,
        21.5
    );
}

#[test]
fn a_rail_range_draws_its_girth_and_shows_the_thumb_only_with_visible_focus() {
    let mut range = node(1, None, &[]);
    range.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 16.0,
    };
    let visual = nana_ui_runtime::RangeVisual {
        caution: None,
        label: None,
        value: Arc::from(""),
        limits: None,
        unit: None,
        size: nana_ui_core::ControlSize::Small,
        ratio: 0.5,
        markers: Arc::from([]),
        ticks: Arc::from([]),
        indicator: None,
        invalid: false,
        rail: Some(2.0),
        track_gradient: None,
        value_thumb: None,
        editing: false,
        bounds: None,
        reset: false,
    };
    let geometry = nana_ui_runtime::RangeGeometry {
        track: range.layout,
        track_girth: 2.0,
        ..default_range_geometry(range.layout, 2.0)
    };
    style_mut(&mut range).background = Some([0.2, 0.5, 0.9, 1.0]);
    style_mut(&mut range).border_color = Some([0.4, 0.4, 0.4, 1.0]);
    apply_range_paint(&mut range, &visual, &geometry, [0.0; 4]);
    let slot = |scene: &UiScene, slot| {
        scene
            .primitive(PrimitiveId { node: id(1), slot })
            .map(|primitive| primitive.bounds)
    };

    let mut scene = UiScene::new();
    scene.apply_delta([range.clone()], []);
    let rail = slot(&scene, 3).expect("rail");
    assert_eq!(
        (rail.x, rail.y, rail.width, rail.height),
        (0.0, 7.0, 200.0, 2.0)
    );
    assert_eq!(slot(&scene, 4).expect("fill").width, 100.0);
    assert!(slot(&scene, 5).is_none(), "no thumb without visible focus");

    range.focused = true;
    apply_range_paint(&mut range, &visual, &geometry, [0.0; 4]);
    let mut scene = UiScene::new();
    scene.apply_delta([range], []);
    assert!(slot(&scene, 5).is_some(), "the thumb marks visible focus");
    assert!(slot(&scene, 6).is_some(), "with its ring");
}

/// A caution zone repaints its stretch of the rail and of the fill, over
/// them and under the markers and the thumb, which move two slots on.
#[test]
fn a_ranges_caution_zone_repaints_the_rail_and_the_fill_past_where_it_begins() {
    let range_at = |ratio: f32| {
        let mut range = node(1, None, &[]);
        range.layout = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 16.0,
        };
        let visual = nana_ui_runtime::RangeVisual {
            caution: Some(0.25),
            label: None,
            value: Arc::from(""),
            limits: None,
            unit: None,
            size: nana_ui_core::ControlSize::Small,
            ratio,
            markers: Arc::from([0.1, 0.25]),
            ticks: Arc::from([]),
            indicator: None,
            invalid: false,
            rail: None,
            track_gradient: None,
            value_thumb: None,
            editing: false,
            bounds: None,
            reset: false,
        };
        let geometry = nana_ui_runtime::RangeGeometry {
            caution: Some(nana_ui_runtime::RangeCaution {
                from: 0.25,
                color: [0.9, 0.7, 0.1, 1.0],
                thumb: ratio >= 0.25,
            }),
            track: range.layout,
            track_girth: 2.0,
            ..default_range_geometry(range.layout, 2.0)
        };
        style_mut(&mut range).background = Some([0.2, 0.5, 0.9, 1.0]);
        style_mut(&mut range).border_color = Some([0.4, 0.4, 0.4, 1.0]);
        apply_range_paint(&mut range, &visual, &geometry, [0.0; 4]);
        let mut scene = UiScene::new();
        scene.apply_delta([range], []);
        scene
    };
    let span = |scene: &UiScene, slot| {
        scene
            .primitive(PrimitiveId { node: id(1), slot })
            .map(|primitive| (primitive.bounds.x, primitive.bounds.width))
    };

    // The value inside the zone: the rail past it and the fill from where
    // the zone begins.
    let scene = range_at(0.5);
    assert_eq!(
        span(&scene, 3),
        Some((0.0, 50.0)),
        "the plain rail up to it"
    );
    assert_eq!(span(&scene, 4), Some((0.0, 100.0)), "the fill as ever");
    assert_eq!(
        span(&scene, 5),
        Some((100.0, 100.0)),
        "the rail in the zone"
    );
    assert_eq!(span(&scene, 6), Some((50.0, 50.0)), "the fill in the zone");
    let (bounds, background, ..) = quad_parts(&scene, 1, 6).expect("the zone's fill");
    assert_eq!(
        (bounds.y, bounds.height),
        (7.0, 2.0),
        "as thick as the rail"
    );
    assert!(background.is_some());
    assert!(span(&scene, 7).is_some(), "the markers, two slots on");
    assert!(span(&scene, 9).is_some(), "and the thumb after them");
    assert!(span(&scene, 10).is_none());
    let fill_of = |scene: &UiScene, slot| quad_parts(scene, 1, slot).expect("a quad").1;
    assert_eq!(
        fill_of(&scene, 8),
        fill_of(&scene, 6),
        "the marker where the zone begins is the zone's colour"
    );
    assert_ne!(
        fill_of(&scene, 7),
        fill_of(&scene, 6),
        "the one short of it is not"
    );
    let thumb_fill = |scene: &UiScene| quad_parts(scene, 1, 9).expect("the thumb").1;
    let in_zone = thumb_fill(&scene);
    assert_eq!(
        in_zone,
        quad_parts(&scene, 1, 6).unwrap().1,
        "inside the zone the thumb is the zone's fill colour"
    );

    // The value short of the zone: only the rail is in it.
    let scene = range_at(0.1);
    assert_eq!(span(&scene, 5), Some((50.0, 150.0)));
    assert!(span(&scene, 6).is_none(), "the fill ends before the zone");
    assert_ne!(thumb_fill(&scene), in_zone, "short of it, the accent");
}

/// A quad's bounds, fill, border colour, border width and surface paint.
type QuadParts = (
    SceneRect,
    Option<nana_ui_core::PaintColor>,
    Option<nana_ui_core::PaintColor>,
    f32,
    QuadSurfacePaint,
);

fn quad_parts(scene: &UiScene, node: u64, slot: u64) -> Option<QuadParts> {
    let primitive = scene.primitive(PrimitiveId {
        node: id(node),
        slot,
    })?;
    match &primitive.kind {
        ScenePrimitiveKind::Quad {
            background,
            border_color,
            border_width,
            surface,
            ..
        } => Some((
            primitive.bounds,
            *background,
            *border_color,
            *border_width,
            (**surface).clone(),
        )),
        _ => None,
    }
}

const TEST_RING: nana_ui_runtime::scene_contract::ContrastRing =
    nana_ui_runtime::scene_contract::ContrastRing {
        ring: [1.0, 1.0, 1.0, 1.0],
        edge: [0.0, 0.0, 0.0, 0.9],
    };

/// A gradient track paints its stops as a strip, draws no fill, and marks the
/// value with a contrast ring (dark edge, light ring, dark edge) that stands
/// proud of the strip; focus still rings the thumb.
#[test]
fn a_gradient_range_paints_its_stops_and_rings_the_value() {
    let stops: Arc<[nana_ui_core::GradientStop]> = Arc::from(
        [
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
        ]
        .iter()
        .enumerate()
        .map(|(index, color)| nana_ui_core::GradientStop {
            position: index as f32 / 2.0,
            color: (*color).into(),
        })
        .collect::<Vec<_>>(),
    );
    let mut range = node(1, None, &[]);
    range.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 24.0,
    };
    let visual = nana_ui_runtime::RangeVisual {
        caution: None,
        label: None,
        value: Arc::from(""),
        limits: None,
        unit: None,
        size: nana_ui_core::ControlSize::Medium,
        ratio: 0.25,
        markers: Arc::from([]),
        ticks: Arc::from([]),
        indicator: None,
        invalid: false,
        rail: None,
        track_gradient: Some(Arc::clone(&stops)),
        value_thumb: None,
        editing: false,
        bounds: None,
        reset: false,
    };
    let geometry = nana_ui_runtime::RangeGeometry {
        track: LayoutBox {
            x: 8.0,
            y: 4.0,
            width: 184.0,
            height: 16.0,
        },
        track_girth: nana_ui_core::space::XL,
        thumb_ring: Some(TEST_RING),
        ..default_range_geometry(range.layout, nana_ui_core::space::XL)
    };
    style_mut(&mut range).background = Some([0.2, 0.5, 0.9, 1.0]);
    style_mut(&mut range).border_color = Some([0.4, 0.4, 0.4, 1.0]);
    apply_range_paint(&mut range, &visual, &geometry, [0.0; 4]);

    let mut scene = UiScene::new();
    scene.apply_delta([range.clone()], []);
    let (strip, background, _, _, surface) = quad_parts(&scene, 1, 3).expect("strip");
    let girth = nana_ui_core::space::XL;
    assert_eq!(
        (strip.x, strip.y, strip.width, strip.height),
        (8.0, 4.0 + (16.0 - girth) / 2.0, 184.0, girth)
    );
    assert_eq!(
        background, None,
        "the strip is the gradient, not the accent"
    );
    let Some(BackgroundImage::Gradient(nana_ui_core::CssGradient::Linear(gradient))) =
        surface.background_image
    else {
        panic!(
            "the strip paints a linear gradient: {:?}",
            surface.background_image
        );
    };
    assert_eq!(gradient.angle_deg, 90.0, "minimum end to maximum end");
    assert_eq!(gradient.stops, stops.to_vec());
    assert!(
        quad_parts(&scene, 1, 4).is_none(),
        "no fill up to the value"
    );

    let thumb = |slot| quad_parts(&scene, 1, slot).expect("ring quad");
    let (outer, outer_fill, outer_edge, _, _) = thumb(5);
    assert_eq!(
        (outer.x, outer.y, outer.width, outer.height),
        (8.0 + 184.0 * 0.25 - 8.0, 4.0, 16.0, 16.0),
        "the ring is centred on the value and as tall as the band"
    );
    assert_eq!(outer_fill, None, "open, so the colour shows through");
    assert_eq!(
        outer_edge,
        Some(nana_ui_core::PaintColor::srgb(TEST_RING.edge))
    );
    let (ring, _, ring_color, ring_width, _) = thumb(6);
    assert!(ring.width < outer.width);
    assert_eq!(
        ring_color,
        Some(nana_ui_core::PaintColor::srgb(TEST_RING.ring))
    );
    assert_eq!(ring_width, nana_ui_core::space::XXS);
    let (inner, _, inner_edge, _, _) = thumb(7);
    assert!(inner.width < ring.width);
    assert_eq!(
        inner_edge,
        Some(nana_ui_core::PaintColor::srgb(TEST_RING.edge))
    );
    assert!(
        quad_parts(&scene, 1, 8).is_none(),
        "no focus ring unfocused"
    );

    range.focused = true;
    apply_range_paint(&mut range, &visual, &geometry, [0.0; 4]);
    let mut scene = UiScene::new();
    scene.apply_delta([range], []);
    let (focus, ..) = quad_parts(&scene, 1, 8).expect("focus rings the thumb");
    assert!(focus.width > outer.width);
}

/// A picture pad's paint (fill plus background layers) stays on the surface
/// quad; the pad draws no axes, strokes its frame again above the layers and
/// marks the value with a contrast ring.
#[test]
fn a_picture_xy_pad_strokes_its_frame_over_the_paint_and_rings_the_value() {
    let pad_box = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 120.0,
    };
    let gradient = |angle_deg: f32, from: [f32; 4], to: [f32; 4]| {
        BackgroundImage::Gradient(nana_ui_core::CssGradient::Linear(
            nana_ui_core::LinearGradient {
                angle_deg,
                stops: vec![
                    nana_ui_core::GradientStop {
                        position: 0.0,
                        color: from.into(),
                    },
                    nana_ui_core::GradientStop {
                        position: 1.0,
                        color: to.into(),
                    },
                ],
            },
        ))
    };
    let mut pad = node(1, None, &[]);
    pad.layout = pad_box;
    {
        let layout = Arc::make_mut(&mut pad.source_style.layout);
        layout.paint_colors.background = Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0]));
        layout.border_width = Some(1.0);
        layout.paint.background_layers = vec![
            gradient(180.0, [0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
            gradient(90.0, [1.0, 1.0, 1.0, 1.0], [1.0, 1.0, 1.0, 0.0]),
        ];
    }
    style_mut(&mut pad).background = Some([1.0, 0.0, 0.0, 1.0]);
    style_mut(&mut pad).border_color = Some([0.4, 0.4, 0.4, 1.0]);
    let layout = nana_ui_runtime::XYPadLayout {
        pad: pad_box,
        thumb: LayoutBox {
            x: 93.0,
            y: 53.0,
            width: 14.0,
            height: 14.0,
        },
        h_axis: None,
        v_axis: None,
        thumb_ring: Some(TEST_RING),
        background: Some([1.0, 0.0, 0.0, 1.0]),
        border: Some([0.4, 0.4, 0.4, 1.0]),
        border_width: 1.0,
        thumb_color: [0.2, 0.5, 0.9, 1.0],
        axis_color: [0.4, 0.4, 0.4, 1.0],
        domain: nana_ui_runtime::XYPadDomain::Rect,
        backdrop_paint: None,
        markers: Vec::new(),
    };
    pad.widget_paint = Some(Arc::new(
        layout.to_widget_paint(&pad.style, &pad.source_style),
    ));

    let mut scene = UiScene::new();
    scene.apply_delta([pad], []);
    let (_, fill, _, _, surface) = quad_parts(&scene, 1, 0).expect("surface");
    assert_eq!(
        fill,
        Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0]))
    );
    assert!(surface.background_image.is_some());
    assert_eq!(surface.background_layers.len(), 1);
    let (frame, frame_fill, frame_color, frame_width, _) =
        quad_parts(&scene, 1, 1).expect("the frame over the paint");
    assert_eq!((frame.width, frame.height), (200.0, 120.0));
    assert_eq!(frame_fill, None);
    assert_eq!(
        frame_color,
        Some(nana_ui_core::PaintColor::srgb([0.4, 0.4, 0.4, 1.0]))
    );
    assert_eq!(frame_width, 1.0);
    assert!(quad_parts(&scene, 1, 2).is_none(), "no axes");
    let (ring, ring_fill, ring_edge, _, _) = quad_parts(&scene, 1, 3).expect("ring");
    assert_eq!((ring.x, ring.y, ring.width), (93.0, 53.0, 14.0));
    assert_eq!(ring_fill, None);
    assert_eq!(
        ring_edge,
        Some(nana_ui_core::PaintColor::srgb(TEST_RING.edge))
    );
    assert!(quad_parts(&scene, 1, 4).is_some() && quad_parts(&scene, 1, 5).is_some());
}

fn scrollbar_chrome_slot(index: u32) -> u64 {
    nana_ui_runtime::scene_contract::scrollbar_chrome_slot(index as u64)
}

/// A scroll view's widget paint: one vertical axis whose chrome flag reflects `visibility`.
fn scrollbar_paint(
    visibility: nana_ui_core::ScrollbarVisibility,
    thumb_y: Option<f32>,
    track_background: Option<[f32; 4]>,
) -> nana_ui_runtime::scene_contract::WidgetPaintOutput {
    let mut out = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        role: nana_ui_runtime::scene_contract::VisualRole::SCROLLBAR_CHROME
            .when(visibility != nana_ui_core::ScrollbarVisibility::Hidden),
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
    };
    let Some(thumb_y) = thumb_y else {
        return out;
    };
    if let Some(track_background) = track_background {
        out.push(
            scrollbar_chrome_slot(2),
            nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
                nana_ui_runtime::scene_contract::WidgetQuad {
                    rect: LayoutBox {
                        x: 188.0,
                        y: 2.0,
                        width: 8.0,
                        height: 116.0,
                    },
                    fill: Some(track_background.into()),
                    corner_radius: [4.0; 4],
                    ..Default::default()
                },
            ),
        );
    }
    out.push(
        scrollbar_chrome_slot(3),
        nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
            nana_ui_runtime::scene_contract::WidgetQuad {
                rect: LayoutBox {
                    x: 189.0,
                    y: thumb_y,
                    width: 6.0,
                    height: 70.0,
                },
                fill: Some([0.6, 0.6, 0.6, 1.0].into()),
                corner_radius: [3.0; 4],
                ..Default::default()
            },
        ),
    );
    out
}

fn scroller(
    value: u64,
    children: &[u64],
    paint: nana_ui_runtime::scene_contract::WidgetPaintOutput,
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
    node.source_style = NodeStyle {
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
    let mut paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        role: nana_ui_runtime::scene_contract::VisualRole::SCROLLBAR_CHROME,
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
    };
    paint.push(
        scrollbar_chrome_slot(2),
        nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
            nana_ui_runtime::scene_contract::WidgetQuad {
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
            },
        ),
    );
    paint.push(
        scrollbar_chrome_slot(3),
        nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
            nana_ui_runtime::scene_contract::WidgetQuad {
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
            },
        ),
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
    let mut paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        role: nana_ui_runtime::scene_contract::VisualRole::REPLACES_FLOW_CONTENT,
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
    };
    paint.push(
        3,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
            nana_ui_runtime::scene_contract::WidgetIcon {
                bounds: LayoutBox {
                    x: 6.0,
                    y: 6.0,
                    width: 16.0,
                    height: 16.0,
                },
                glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Icon(
                    nana_ui_core::Icon::Settings,
                ),
                color: None,
                align_to_adjacent_text: true,
            },
        ),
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
    let mut paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        role: nana_ui_runtime::scene_contract::VisualRole::TEXT_HOST,
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
    };
    paint.push(
        7,
        nana_ui_runtime::scene_contract::WidgetPaintOp::FocusRing {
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
    let mut paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        role: nana_ui_runtime::scene_contract::VisualRole::TEXT_HOST,
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
    };
    paint.push(
        7,
        nana_ui_runtime::scene_contract::WidgetPaintOp::FocusRing {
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
    row.widget_paint = Some(Arc::new(
        nana_ui_runtime::scene_contract::WidgetPaintOutput {
            role: nana_ui_runtime::scene_contract::VisualRole::TEXT_HOST,
            ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
        },
    ));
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
    let mut paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        role: nana_ui_runtime::scene_contract::VisualRole::REPLACES_FLOW_CONTENT,
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
    };
    paint.push(
        3,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
            nana_ui_runtime::scene_contract::WidgetIcon {
                bounds: LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: 12.0,
                    height: 12.0,
                },
                glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Icon(
                    nana_ui_core::Icon::Workspace,
                ),
                color: None,
                align_to_adjacent_text: true,
            },
        ),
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
fn an_icon_trigger_paints_a_centered_glyph_instead_of_label_text() {
    let mut menu = node(1, None, &[]);
    menu.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 28.0,
        height: 28.0,
    };
    let visual = nana_ui_runtime::MenuSurfaceVisual {
        trigger_image: None,
        open: false,
        kind: nana_ui_runtime::scene_contract::MenuSurfaceKind::ActionMenu,
        trigger: None,
        trigger_icon: Some(nana_ui_core::Icon::Add),
        trigger_trailing_icon: None,
        gap: 0.0,
        overlay: None,
        query: None,
        rows: Arc::from([]),
        highlighted: None,
        scroll: Default::default(),
    };
    let geometry = nana_ui_runtime::MenuSurfaceGeometry {
        trigger_image: None,
        trigger_surface: Some(nana_ui_runtime::scene_contract::ComponentTriggerSurface {
            bounds: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 28.0,
                height: 28.0,
            },
            background: Some([0.18, 0.18, 0.2, 1.0]),
            border: Some([0.4, 0.4, 0.45, 1.0]),
        }),
        trigger: None,
        trigger_icon: Some((
            nana_ui_core::Icon::Add,
            LayoutBox {
                x: 7.5,
                y: 7.5,
                width: 13.0,
                height: 13.0,
            },
        )),
        trigger_trailing_icon: None,
        surface: LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        },
        viewport: LayoutBox::default(),
        search: None,
        search_field: None,
        options: Vec::new(),
        scroll: 0.0,
        max_scroll: 0.0,
        scrollbar: None,
        elevation: ComponentElevation {
            color: nana_ui_core::PaintColor::Srgb {
                rgba: [0.0, 0.0, 0.0, 0.0],
            },
            offset_x: 0.0,
            offset_y: 0.0,
            blur_radius: 0.0,
            spread_radius: 0.0,
            inset: false,
        },
        background: [0.1, 0.1, 0.1, 1.0],
        border: [0.3, 0.3, 0.3, 1.0],
    };
    menu.widget_paint = Some(Arc::new(visual.paint_with_geometry(
        &geometry,
        menu.source_style.layout.as_ref(),
        &menu.style,
        nana_ui_core::StyleModelRef::new(nana_ui_core::ThemeAppearance::Dark),
        &nana_ui_core::CompiledTheme::default(),
        menu.chrome_radii,
    )));

    let mut scene = UiScene::new();
    scene.apply_delta([menu], []);
    let glyph = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 2,
        })
        .expect("icon trigger glyph");
    assert_eq!(
        glyph.bounds,
        SceneRect {
            x: 7.5,
            y: 7.5,
            width: 13.0,
            height: 13.0,
        }
    );
    assert_eq!(primitive_icon(&glyph.kind), Some(nana_ui_core::Icon::Add));
}

#[test]
fn a_focused_range_adds_a_thumb_focus_ring_and_keeps_the_rail_untouched() {
    let range = |focused: bool| {
        let mut range = node(1, None, &[]);
        range.focused = focused;
        let visual = nana_ui_runtime::RangeVisual {
            caution: None,
            label: None,
            value: Arc::from("50"),
            limits: None,
            unit: None,
            size: nana_ui_core::ControlSize::Medium,
            ratio: 0.5,
            markers: Arc::from([]),
            ticks: Arc::from([]),
            indicator: None,
            invalid: false,
            rail: None,
            track_gradient: None,
            value_thumb: None,
            editing: false,
            bounds: None,
            reset: false,
        };
        let geometry = default_range_geometry(range.layout, 4.0);
        style_mut(&mut range).border_color = Some([0.4, 0.4, 0.45, 1.0]);
        apply_range_paint(&mut range, &visual, &geometry, [0.2, 0.5, 1.0, 1.0]);
        range
    };

    let mut idle = UiScene::new();
    idle.apply_delta([range(false)], []);
    assert!(
        idle.primitive(PrimitiveId {
            node: id(1),
            slot: 6
        })
        .is_none(),
        "an unfocused range paints no focus ring"
    );

    let mut focused = UiScene::new();
    focused.apply_delta([range(true)], []);
    let ring = focused
        .primitive(PrimitiveId {
            node: id(1),
            slot: 6,
        })
        .expect("focused range paints a thumb focus ring");
    // Thumb centre for ratio 0.5 on the fallback track band (7..93).
    assert_eq!(
        ring.bounds,
        SceneRect {
            x: 40.0,
            y: 30.0,
            width: 20.0,
            height: 20.0,
        }
    );
    match &ring.kind {
        ScenePrimitiveKind::Quad {
            background: None,
            border_color:
                Some(nana_ui_core::PaintColor::Srgb {
                    rgba: [0.2, 0.5, 1.0, 1.0],
                }),
            border_width: 2.0,
            ..
        } => {}
        other => panic!("focus ring must outline the thumb in accent, got {other:?}"),
    }
    // The rail (slot 3) keeps the interaction-free border colour.
    match &focused
        .primitive(PrimitiveId {
            node: id(1),
            slot: 3,
        })
        .expect("range rail")
        .kind
    {
        ScenePrimitiveKind::Quad {
            background:
                Some(nana_ui_core::PaintColor::Srgb {
                    rgba: [0.4, 0.4, 0.45, 1.0],
                }),
            ..
        } => {}
        other => panic!("rail must stay on the base border colour, got {other:?}"),
    }
}

#[test]
fn a_range_marker_paints_on_the_track_under_the_thumb() {
    let mut range = node(1, None, &[]);
    let visual = nana_ui_runtime::RangeVisual {
        caution: None,
        label: None,
        value: Arc::from("50"),
        limits: None,
        unit: None,
        size: nana_ui_core::ControlSize::Medium,
        ratio: 0.5,
        markers: Arc::from([0.25]),
        ticks: Arc::from([]),
        indicator: None,
        invalid: false,
        rail: None,
        track_gradient: None,
        value_thumb: None,
        editing: false,
        bounds: None,
        reset: false,
    };
    let geometry = default_range_geometry(range.layout, 4.0);
    style_mut(&mut range).background = Some([0.2, 0.5, 0.9, 1.0]);
    style_mut(&mut range).border_color = Some([0.4, 0.4, 0.45, 1.0]);
    apply_range_paint(&mut range, &visual, &geometry, [0.0; 4]);
    let mut scene = UiScene::new();
    scene.apply_delta([range], []);
    let tick = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 5,
        })
        .expect("marker");
    assert!(tick.bounds.width > 0.0 && tick.bounds.height > 4.0);
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 6,
            })
            .is_some(),
        "the thumb moves past the marker slots"
    );
}

#[test]
fn migrated_components_consume_runtime_subregion_geometry() {
    let mut icon = node(1, None, &[]);
    icon.layout = LayoutBox {
        x: 10.0,
        y: 20.0,
        width: 32.0,
        height: 32.0,
    };
    let mut icon_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        role: nana_ui_runtime::scene_contract::VisualRole::REPLACES_FLOW_CONTENT,
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
    };
    icon_paint.push(
        3,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
            nana_ui_runtime::scene_contract::WidgetIcon {
                bounds: LayoutBox {
                    x: 8.0,
                    y: 8.0,
                    width: 16.0,
                    height: 16.0,
                },
                glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Icon(
                    nana_ui_core::Icon::Search,
                ),
                color: Some([0.1, 0.6, 0.9, 1.0].into()),
                align_to_adjacent_text: true,
            },
        ),
    );
    icon.widget_paint = Some(Arc::new(icon_paint));
    style_mut(&mut icon).background = Some([0.2, 0.3, 0.4, 1.0]);
    style_mut(&mut icon).border_color = Some([0.4, 0.5, 0.6, 1.0]);
    style_mut(&mut icon).color = Some([0.9, 0.9, 0.9, 1.0]);

    let mut switch = node(2, None, &[]);
    let mut switch_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        root_surface: Some(nana_ui_runtime::scene_contract::WidgetRootSurface {
            border_color: Some(None),
            border_width: Some(0.0),
            ..Default::default()
        }),
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    switch_paint.push(
        2,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
            nana_ui_runtime::scene_contract::WidgetText {
                bounds: LayoutBox {
                    x: 0.0,
                    y: 8.0,
                    width: 100.0,
                    height: 18.0,
                },
                content: nana_ui_runtime::TextValue::from("Enabled"),
                color: Some([0.9, 0.9, 0.9, 1.0].into()),
                font_size: 13.0,
                font_weight: Some(500),
                horizontal_alignment: TextHorizontalAlignment::Start,
                vertical_alignment: TextVerticalAlignment::Center,
                ellipsis: true,
                wrap: false,
                max_lines: None,
                italic: None,
                underline: None,
                line_through: None,
                preserve_lines: None,
                line_height: Some(Some(nana_ui_core::LineHeightSpec::Absolute(18.0))),
                tabular_nums: false,
                ..Default::default()
            },
        ),
    );
    switch_paint.push(
        3,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
            nana_ui_runtime::scene_contract::WidgetText {
                bounds: LayoutBox {
                    x: 0.0,
                    y: 28.0,
                    width: 150.0,
                    height: 16.0,
                },
                content: nana_ui_runtime::TextValue::from("Starts with the workspace"),
                color: Some([0.6, 0.6, 0.6, 1.0].into()),
                font_size: 12.0,
                font_weight: Some(400),
                horizontal_alignment: TextHorizontalAlignment::Start,
                vertical_alignment: TextVerticalAlignment::Center,
                ellipsis: true,
                wrap: false,
                max_lines: None,
                italic: None,
                underline: None,
                line_through: None,
                preserve_lines: None,
                line_height: Some(Some(nana_ui_core::LineHeightSpec::Absolute(16.0))),
                tabular_nums: false,
                ..Default::default()
            },
        ),
    );
    switch_paint.push(
        4,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
            nana_ui_runtime::scene_contract::WidgetQuad {
                rect: LayoutBox {
                    x: 170.0,
                    y: 18.0,
                    width: 30.0,
                    height: 16.0,
                },
                fill: Some([0.2, 0.5, 0.9, 1.0].into()),
                border: Some(([0.1, 0.4, 0.8, 1.0].into(), 1.0)),
                corner_radius: [8.0; 4],
                ..Default::default()
            },
        ),
    );
    switch_paint.push(
        5,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
            nana_ui_runtime::scene_contract::WidgetQuad {
                rect: LayoutBox {
                    x: 187.0,
                    y: 21.0,
                    width: 10.0,
                    height: 10.0,
                },
                fill: Some([1.0, 1.0, 1.0, 1.0].into()),
                corner_radius: [5.0; 4],
                ..Default::default()
            },
        ),
    );
    switch_paint.push(
        7,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
            nana_ui_runtime::scene_contract::WidgetQuad {
                rect: LayoutBox {
                    x: 166.0,
                    y: 14.0,
                    width: 38.0,
                    height: 24.0,
                },
                fill: None,
                border: Some(([0.3, 0.6, 1.0, 1.0].into(), 2.0)),
                corner_radius: [12.0; 4],
                ..Default::default()
            },
        ),
    );
    switch.widget_paint = Some(Arc::new(switch_paint));
    switch.layout.width = 200.0;
    switch.layout.height = 52.0;
    switch.focused = true;

    let mut range = node(3, None, &[]);
    let range_visual = nana_ui_runtime::RangeVisual {
        caution: None,
        label: Some(Arc::from("Opacity")),
        value: Arc::from("25"),
        limits: None,
        unit: Some(Arc::from("%")),
        size: nana_ui_core::ControlSize::Medium,
        ratio: 0.25,
        markers: Arc::from([]),
        ticks: Arc::from([]),
        indicator: None,
        invalid: false,
        rail: None,
        track_gradient: None,
        value_thumb: None,
        editing: false,
        bounds: None,
        reset: false,
    };
    let range_geometry = nana_ui_runtime::RangeGeometry {
        caution: None,
        label: Some(ComponentTextRegion {
            bounds: LayoutBox {
                x: 0.0,
                y: 11.0,
                width: 52.0,
                height: 18.0,
            },
            content: nana_ui_runtime::TextValue::from("Opacity"),
            color: None,
            font_size: 13.0,
            font_weight: Some(500),
        }),
        value: ComponentTextRegion {
            bounds: LayoutBox {
                x: 210.0,
                y: 11.0,
                width: 20.0,
                height: 18.0,
            },
            content: nana_ui_runtime::TextValue::from("25"),
            color: None,
            font_size: 13.0,
            font_weight: None,
        },
        unit: Some(ComponentTextRegion {
            bounds: LayoutBox {
                x: 232.0,
                y: 11.0,
                width: 8.0,
                height: 18.0,
            },
            content: nana_ui_runtime::TextValue::from("%"),
            color: None,
            font_size: 13.0,
            font_weight: None,
        }),
        track: LayoutBox {
            x: 80.0,
            y: 12.0,
            width: 120.0,
            height: 16.0,
        },
        track_girth: 4.0,
        border_width: 1.0,
        thumb_ring: None,
        indicator_color: None,
        ticks: Arc::from([]),
        bounds: None,
        value_thumb: None,
    };
    range.layout.width = 240.0;
    range.layout.height = 40.0;
    style_mut(&mut range).background = Some([0.2, 0.5, 0.9, 1.0]);
    style_mut(&mut range).border_color = Some([0.4, 0.4, 0.4, 1.0]);
    apply_range_paint(&mut range, &range_visual, &range_geometry, [0.0; 4]);

    let mut card = node(4, None, &[]);
    style_mut(&mut card).background = Some([0.12, 0.12, 0.12, 1.0]);
    style_mut(&mut card).border_color = Some([0.3, 0.3, 0.3, 1.0]);
    let mut card_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        role: nana_ui_runtime::scene_contract::VisualRole::TITLE_TEXT,
        root_surface: Some(nana_ui_runtime::scene_contract::WidgetRootSurface {
            background: None,
            border_color: None,
            border_width: None,
            fallback_elevation: Some(ComponentElevation {
                color: nana_ui_core::PaintColor::Srgb {
                    rgba: [0.0, 0.0, 0.0, 0.25],
                },
                offset_x: 0.0,
                offset_y: 3.0,
                blur_radius: 8.0,
                spread_radius: 0.0,
                inset: false,
            }),
        }),
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    card_paint.push_tagged(styled_node_text(
        2,
        nana_ui_runtime::scene_contract::WidgetText {
            bounds: LayoutBox {
                x: 10.0,
                y: 8.0,
                width: 50.0,
                height: 18.0,
            },
            content: nana_ui_runtime::TextValue::from("Actions"),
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
        nana_ui_runtime::scene_contract::NodeTextAdopt::Always,
        nana_ui_runtime::scene_contract::NodeTextClip::OnOverflow,
        None,
    ));
    card_paint.push(
        3,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
            nana_ui_runtime::scene_contract::WidgetIcon {
                bounds: LayoutBox {
                    x: 68.0,
                    y: 10.0,
                    width: 14.0,
                    height: 14.0,
                },
                glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Spinner { phase: 4 },
                color: None,
                align_to_adjacent_text: false,
            },
        ),
    );
    card.widget_paint = Some(Arc::new(card_paint));

    let mut list_item = node(5, None, &[]);
    list_item.text = Some(TextContent {
        value: "Project".into(),
    });
    list_item.widget_paint = Some(Arc::new(
        nana_ui_runtime::scene_contract::WidgetPaintOutput {
            role: nana_ui_runtime::scene_contract::VisualRole::TEXT_HOST,
            ops: vec![nana_ui_runtime::scene_contract::WidgetTaggedOp::new(
                nana_ui_runtime::scene_contract::NODE_TEXT_SLOT,
                nana_ui_runtime::scene_contract::WidgetPaintOp::NodeText(
                    nana_ui_runtime::scene_contract::WidgetNodeText::at(LayoutBox {
                        x: 30.0,
                        y: 6.0,
                        width: 55.0,
                        height: 22.0,
                    }),
                ),
            )],
            ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
        },
    ));
    style_mut(&mut list_item).background = Some([0.15, 0.15, 0.15, 1.0]);

    let mut scene = UiScene::new();
    scene.apply_delta([icon, switch, range, card, list_item], []);

    let icon = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 3,
        })
        .unwrap();
    assert_eq!(
        scene.primitive_layout_bounds(icon),
        SceneRect {
            x: 18.0,
            y: 28.0,
            width: 16.0,
            height: 16.0,
        }
    );
    assert_eq!(primitive_icon(&icon.kind), Some(nana_ui_core::Icon::Search));
    match &icon.kind {
        ScenePrimitiveKind::Icon {
            color: Some(color), ..
        } => assert_eq!(
            *color,
            nana_ui_core::PaintColor::Srgb {
                rgba: [0.1, 0.6, 0.9, 1.0]
            }
        ),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 0,
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Quad {
            background: Some(nana_ui_core::PaintColor::Srgb {
                rgba: [0.2, 0.3, 0.4, 1.0]
            }),
            border_color: Some(nana_ui_core::PaintColor::Srgb {
                rgba: [0.4, 0.5, 0.6, 1.0]
            }),
            ..
        }
    ));

    let switch_track = scene
        .primitive(PrimitiveId {
            node: id(2),
            slot: 4,
        })
        .unwrap();
    assert_eq!(switch_track.bounds.width, 30.0);
    assert_eq!(switch_track.bounds.height, 16.0);
    assert_eq!(switch_track.bounds.x, 170.0);
    let switch_thumb = scene
        .primitive(PrimitiveId {
            node: id(2),
            slot: 5,
        })
        .unwrap();
    assert_eq!(switch_thumb.bounds.width, 10.0);
    assert_eq!(switch_thumb.bounds.x, 187.0);
    assert_eq!(
        scene
            .primitive(PrimitiveId {
                node: id(2),
                slot: 2,
            })
            .unwrap()
            .bounds
            .height,
        18.0
    );
    assert_eq!(
        scene
            .primitive(PrimitiveId {
                node: id(2),
                slot: 3,
            })
            .unwrap()
            .bounds
            .y,
        28.0
    );
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(2),
                slot: 7,
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Quad {
            border_width: 2.0,
            ..
        }
    ));

    assert_eq!(
        scene
            .primitive(PrimitiveId {
                node: id(3),
                slot: 4,
            })
            .unwrap()
            .bounds
            .width,
        30.0
    );
    assert_eq!(
        scene
            .primitive(PrimitiveId {
                node: id(3),
                slot: 5,
            })
            .unwrap()
            .bounds
            .x,
        // The resolved 16px thumb band owns the knob extent: center 110 - 8.
        102.0
    );
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(3),
                slot: 6,
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text {
            horizontal_alignment: TextHorizontalAlignment::End,
            ..
        }
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(4),
                slot: 3,
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Spinner { phase: 4, .. }
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(4),
                slot: 0,
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Quad {
            shadow: Some(ComponentElevation {
                offset_x: 0.0,
                offset_y: 3.0,
                blur_radius: 8.0,
                ..
            }),
            ..
        }
    ));
    assert_eq!(
        scene
            .primitive(PrimitiveId {
                node: id(4),
                slot: 2,
            })
            .unwrap()
            .bounds
            .y,
        8.0
    );
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(4),
                slot: 2,
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text { ellipsis: true, .. }
    ));
    assert_eq!(
        scene
            .primitive(PrimitiveId {
                node: id(5),
                slot: 2,
            })
            .unwrap()
            .bounds,
        SceneRect {
            x: 30.0,
            y: 6.0,
            width: 55.0,
            height: 22.0,
        }
    );
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(5),
                slot: 0,
            })
            .is_some()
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
    scroller.scroll_offset = nana_ui_runtime::ScrollOffset { x: 0.0, y: 60.0 };
    scroller.source_style = NodeStyle {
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
    scroller.source_style = NodeStyle {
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
    scroller.scroll_offset = nana_ui_runtime::ScrollOffset { x: 0.0, y: 60.0 };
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

#[test]
#[cfg(feature = "graph-canvas")]
fn graph_canvas_high_slots_stay_in_paint_order_across_incremental_updates() {
    let edge = vec![[8.0, 20.0], [48.0, 22.0]];
    let layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 120.0,
    };
    let chrome_radii = nana_ui_core::ChromeRadii::default();
    let paint = |edges: Vec<(Vec<[f32; 2]>, [f32; 4])>| {
        Arc::new(
            nana_ui_runtime::GraphCanvasLayout {
                nodes: Vec::new(),
                separators: Vec::new(),
                ports: Vec::new(),
                port_labels: Vec::new(),
                edges,
                edge_labels: Vec::new(),
                grid: Vec::new(),
                background: [0.1, 0.1, 0.1, 1.0],
                grid_color: [0.2, 0.2, 0.2, 0.5],
                separator_color: [0.2, 0.2, 0.2, 1.0],
                ..Default::default()
            }
            .to_widget_paint(layout, chrome_radii),
        )
    };
    let mut canvas = node(1, None, &[]);
    canvas.layout = layout;
    canvas.widget_paint = Some(paint(vec![(edge.clone(), [0.5, 0.5, 0.5, 1.0])]));

    let mut scene = UiScene::new();
    scene.apply_delta([canvas.clone()], []);
    assert!(
        scene
            .primitives()
            .any(|primitive| primitive.id.slot == (1u64 << 32))
    );
    assert!(
        !scene
            .primitives()
            .any(|primitive| primitive.id.slot == (1u64 << 32) + 1)
    );

    canvas.widget_paint = Some(paint(vec![
        (edge.clone(), [0.5, 0.5, 0.5, 1.0]),
        (edge.clone(), [0.2, 0.6, 1.0, 1.0]),
    ]));
    scene.apply_delta([canvas.clone()], []);
    assert!(
        scene
            .primitives()
            .any(|primitive| primitive.id.slot == (1u64 << 32)),
        "base edge batch must remain in paint order"
    );
    assert!(
        scene
            .primitives()
            .any(|primitive| primitive.id.slot == (1u64 << 32) + 1),
        "selected/connecting overlay must enter paint order on the next extract"
    );

    canvas.widget_paint = Some(paint(vec![(edge, [0.5, 0.5, 0.5, 1.0])]));
    scene.apply_delta([canvas], []);
    assert!(
        scene
            .primitives()
            .any(|primitive| primitive.id.slot == (1u64 << 32))
    );
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: (1u64 << 32) + 1
            })
            .is_none(),
        "unused high slots must be removed instead of leaving a stale overlay"
    );
}

#[test]
#[cfg(feature = "rich-text")]
fn new_component_geometry_paints_owned_quads_and_skips_generic_text() {
    let mut markdown = node(2, None, &[]);
    markdown.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 120.0,
        height: 48.0,
    };
    markdown.text = Some(TextContent {
        value: "hello".into(),
    });
    let layout = nana_ui_runtime::NativeMarkdownLayout {
        drawing: nana_ui_runtime::NativeMarkdown::from_source("hello").drawing(markdown.layout),
        text: ComponentTextRegion {
            bounds: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 120.0,
                height: 48.0,
            },
            content: nana_ui_runtime::TextValue::from("hello"),
            color: Some([1.0, 1.0, 1.0, 1.0].into()),
            font_size: 13.0,
            font_weight: None,
        },
        selection: vec![LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 120.0,
            height: 48.0,
        }],
        selection_color: [0.2, 0.4, 0.8, 0.14],
    };
    markdown.widget_paint = Some(Arc::new(layout.to_widget_paint(&markdown.style)));

    let mut scene = UiScene::new();
    scene.apply_delta([markdown], []);

    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(2),
                slot: 1
            })
            .map(|primitive| &primitive.kind),
        Some(ScenePrimitiveKind::QuadBatch {
            background: Some(nana_ui_core::PaintColor::Srgb {
                rgba: [0.2, 0.4, 0.8, 0.14]
            }),
            ..
        })
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(2),
                slot: 1025
            })
            .map(|primitive| &primitive.kind),
        Some(ScenePrimitiveKind::Text {
            content,
            wrap: false,
            ..
        }) if content == "hello"
    ));
    let text_primitives = scene
        .primitives()
        .filter(|primitive| {
            primitive.node == id(2) && matches!(primitive.kind, ScenePrimitiveKind::Text { .. })
        })
        .count();
    assert_eq!(
        text_primitives, 1,
        "markdown must not double-paint generic text"
    );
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
    let mut paint = nana_ui_runtime::scene_contract::WidgetPaintOutput::new();
    paint.push_tagged(styled_node_text(
        2,
        nana_ui_runtime::scene_contract::WidgetText {
            bounds: LayoutBox {
                x: 8.0,
                y: 8.0,
                width: 48.0,
                height: 20.0,
            },
            content: nana_ui_runtime::TextValue::from("Open"),
            color: Some([0.1, 0.1, 0.1, 1.0].into()),
            font_size: 13.0,
            font_weight: Some(500),
            horizontal_alignment: nana_ui_runtime::TextHorizontalAlignment::Center,
            vertical_alignment: nana_ui_runtime::TextVerticalAlignment::Center,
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
        nana_ui_runtime::scene_contract::NodeTextAdopt::WhenRich,
        nana_ui_runtime::scene_contract::NodeTextClip::None,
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
        let mut card_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
            role: nana_ui_runtime::scene_contract::VisualRole::TITLE_TEXT,
            ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
        };
        if let Some(content) = title {
            card_paint.push_tagged(styled_node_text(
                2,
                nana_ui_runtime::scene_contract::WidgetText {
                    bounds: LayoutBox {
                        x: 10.0,
                        y: 8.0,
                        width: 160.0,
                        height: 18.0,
                    },
                    content: nana_ui_runtime::TextValue::from(content),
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
                nana_ui_runtime::scene_contract::NodeTextAdopt::Always,
                nana_ui_runtime::scene_contract::NodeTextClip::OnOverflow,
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
    frame.widget_paint = Some(Arc::new(
        nana_ui_runtime::scene_contract::WidgetPaintOutput::new(),
    ));
    let mut scene = UiScene::new();
    scene.apply_delta([frame, text_node(2, 1, "Body")], []);
    assert_eq!(visible_text_count(&scene, &[id(2)]), 0);

    // One that places its node's text follows the node: with no text of
    // its own the child is content and paints itself.
    let mut plain = node(3, None, &[4]);
    plain.widget_paint = Some(Arc::new(
        nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text(),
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
    card.widget_paint = Some(Arc::new(
        nana_ui_runtime::scene_contract::WidgetPaintOutput {
            role: nana_ui_runtime::scene_contract::VisualRole::TITLE_TEXT,
            ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
        },
    ));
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
        let mut paint = nana_ui_runtime::scene_contract::WidgetPaintOutput::new();
        paint.push(
            7,
            nana_ui_runtime::scene_contract::WidgetPaintOp::NodeText(
                nana_ui_runtime::scene_contract::WidgetNodeText {
                    bounds: nana_ui_runtime::scene_contract::NodeTextBounds::At(LayoutBox {
                        x: 4.0,
                        y: 2.0,
                        width: 60.0,
                        height: 20.0,
                    }),
                    style: Some(Box::new(
                        nana_ui_runtime::scene_contract::WidgetTextStyleOverride {
                            font_size: 21.0,
                            ..Default::default()
                        },
                    )),
                    ..Default::default()
                },
            ),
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
        ScenePrimitiveKind::Text { content, size, .. } => {
            assert_eq!(content.as_str(), "Save");
            assert_eq!(*size, 21.0);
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
    let mut card_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        role: nana_ui_runtime::scene_contract::VisualRole::TITLE_TEXT,
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    card_paint.push_tagged(styled_node_text(
        2,
        nana_ui_runtime::scene_contract::WidgetText {
            bounds: LayoutBox {
                x: 10.0,
                y: 8.0,
                width: 80.0,
                height: 18.0,
            },
            content: nana_ui_runtime::TextValue::from("Outputs"),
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
        nana_ui_runtime::scene_contract::NodeTextAdopt::Always,
        nana_ui_runtime::scene_contract::NodeTextClip::OnOverflow,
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
    item.widget_paint = Some(Arc::new(
        nana_ui_runtime::scene_contract::WidgetPaintOutput {
            role: nana_ui_runtime::scene_contract::VisualRole::TEXT_HOST,
            ops: vec![nana_ui_runtime::scene_contract::WidgetTaggedOp::new(
                nana_ui_runtime::scene_contract::NODE_TEXT_SLOT,
                nana_ui_runtime::scene_contract::WidgetPaintOp::NodeText(
                    nana_ui_runtime::scene_contract::WidgetNodeText::at(LayoutBox {
                        x: 10.0,
                        y: 36.0,
                        width: 160.0,
                        height: 36.0,
                    }),
                ),
            )],
            ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
        },
    ));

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
    painted.source_style = NodeStyle {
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
    painted.source_style = NodeStyle {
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
    parent.source_style = NodeStyle {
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
    parent.source_style = NodeStyle {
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
    blended.source_style = NodeStyle {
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
    blurred.source_style = NodeStyle {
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
    painted.source_style = NodeStyle {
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
    painted.source_style = NodeStyle {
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
            max_lines,
            ellipsis,
            wrap,
            ..
        } => {
            assert_eq!(*max_lines, Some(2));
            assert!(*ellipsis);
            assert!(*wrap);
        }
        other => panic!("expected text, got {other:?}"),
    }
}

#[test]
fn inset_box_shadow_on_a_leaf_is_not_an_outset_elevation() {
    let mut painted = node(1, None, &[]);
    painted.source_style = NodeStyle {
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
    parent.source_style = NodeStyle {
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
    painted.source_style = NodeStyle {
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
    painted.source_style = NodeStyle {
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
    painted.source_style = NodeStyle {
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
    painted.source_style = NodeStyle {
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
    painted.source_style = NodeStyle {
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
fn unsupported_border_image_does_not_travel_on_quad() {
    let mut painted = node(1, None, &[]);
    painted.source_style = NodeStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            paint: nana_ui_core::PaintStyle {
                unsupported_border_image: true,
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
            assert!(
                surface.border_image.is_none(),
                "sticky unsupported must not project a 9-slice"
            );
        }
        other => panic!("expected quad, got {other:?}"),
    }
}

#[test]
fn host_texture_custom_carries_css_mask() {
    let mut painted = node(1, None, &[]);
    painted.custom_render = Some(CustomRenderNode::new("nana.host-texture", "preview", 1));
    painted.source_style = NodeStyle {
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
    painted.custom_render = Some(CustomRenderNode::new("nana.host-texture", "preview", 1));
    painted.source_style = NodeStyle {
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
    svg.custom_render =
        Some(CustomRenderNode::new("nana.host-texture", "svg:1", 1).with_covers_subtree(true));
    let mut path = node(2, Some(1), &[]);
    path.kind = Arc::new(NodeKind::Element { tag: "path".into() });
    path.source_style = NodeStyle {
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
    let mut icon_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        role: nana_ui_runtime::scene_contract::VisualRole::REPLACES_FLOW_CONTENT,
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
    };
    icon_paint.push(
        3,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
            nana_ui_runtime::scene_contract::WidgetIcon {
                bounds: LayoutBox {
                    x: 42.0,
                    y: 32.0,
                    width: 16.0,
                    height: 16.0,
                },
                glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Icon(
                    nana_ui_core::Icon::Search,
                ),
                color: None,
                align_to_adjacent_text: true,
            },
        ),
    );
    icon.widget_paint = Some(Arc::new(icon_paint));
    let mut path = node(2, Some(1), &[]);
    path.kind = Arc::new(NodeKind::Element { tag: "path".into() });
    path.source_style = NodeStyle {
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
                        if icon == nana_ui_core::Icon::Search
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
    let mut icon_paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        role: nana_ui_runtime::scene_contract::VisualRole::REPLACES_FLOW_CONTENT,
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
    };
    icon_paint.push(
        3,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
            nana_ui_runtime::scene_contract::WidgetIcon {
                bounds: LayoutBox {
                    x: 42.0,
                    y: 32.0,
                    width: 16.0,
                    height: 16.0,
                },
                glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Icon(
                    nana_ui_core::Icon::Search,
                ),
                color: None,
                align_to_adjacent_text: true,
            },
        ),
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
    tooltip.source_style = NodeStyle {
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

#[test]
fn completion_and_hover_overlays_paint_above_editor_layers() {
    let mut input = node(1, None, &[]);
    let row_rect = |index: usize| LayoutBox {
        x: 10.0,
        y: 20.0 + index as f32 * 14.0,
        width: 120.0,
        height: 14.0,
    };
    let text_region = |content: &str, bounds: LayoutBox| ComponentTextRegion {
        bounds,
        content: nana_ui_runtime::TextValue::from(content),
        color: Some([0.9, 0.9, 0.9, 1.0].into()),
        font_size: 12.0,
        font_weight: None,
    };
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: text_region("fn", LayoutBox::default()),
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        drop_indicator: None,
        indent_guides: Vec::new(),
        line_labels: Vec::new(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: Some(nana_ui_runtime::TextCompletionPopup {
            panel: LayoutBox {
                x: 8.0,
                y: 18.0,
                width: 120.0,
                height: 32.0,
            },
            selected: 1,
            first_row: 0,
            rows: (0..2)
                .map(|index| nana_ui_runtime::TextCompletionRow {
                    bounds: row_rect(index),
                    label: text_region("label", row_rect(index)),
                    detail: None,
                    kind: Some(text_region("fn", row_rect(index))),
                    doc: None,
                })
                .collect(),
            background: [0.1, 0.1, 0.1, 1.0],
            border: [0.3, 0.3, 0.3, 1.0],
            selected_background: [0.2, 0.2, 0.2, 1.0],
            label_color: [1.0; 4],
            detail_color: [0.5; 4],
            kind_color: [0.4; 4],
        }),
        hover_popup: Some(nana_ui_runtime::TextHoverPopup {
            panel: LayoutBox {
                x: 8.0,
                y: 80.0,
                width: 120.0,
                height: 28.0,
            },
            title: text_region("hover", row_rect(0)),
            body_rows: vec![text_region("body", row_rect(1))],
            background: [0.1, 0.1, 0.1, 1.0],
            border: [0.3, 0.3, 0.3, 1.0],
            title_color: [1.0; 4],
            body_color: [0.6; 4],
        }),
        signature_popup: Some(nana_ui_runtime::TextSignaturePopup {
            panel: LayoutBox {
                x: 8.0,
                y: 140.0,
                width: 160.0,
                height: 32.0,
            },
            prefix: text_region("mix(", row_rect(0)),
            active: Some(text_region("a", row_rect(0))),
            suffix: text_region(", b)", row_rect(0)),
            doc: Some(text_region("blend", row_rect(1))),
            background: [0.1, 0.1, 0.1, 1.0],
            border: [0.3, 0.3, 0.3, 1.0],
            active_background: [0.2, 0.2, 0.2, 1.0],
        }),
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        occurrence_markers: Vec::new(),
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        steppers: None,
        minimap: None,
        sticky_line: None,
    };
    set_text_input_paint(&mut input, &geometry);
    let mut scene = UiScene::new();
    scene.apply_delta([input], []);

    let kind = |slot: u64| {
        scene
            .primitive(PrimitiveId { node: id(1), slot })
            .map(|primitive| primitive.kind.clone())
            .expect("overlay primitive")
    };
    // 面板底 + 选中行高亮 + 行文本（label/kind 各一层；detail 为空
    // 的候选不产生文本层）。
    assert!(matches!(kind(90), ScenePrimitiveKind::Quad { .. }));
    assert!(matches!(kind(91), ScenePrimitiveKind::Quad { .. }));
    assert!(matches!(kind(92), ScenePrimitiveKind::Text { content, .. } if content == "label"));
    assert!(matches!(kind(93), ScenePrimitiveKind::Text { content, .. } if content == "label"));
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 100
            })
            .is_none()
    );
    assert!(matches!(kind(108), ScenePrimitiveKind::Text { content, .. } if content == "fn"));
    // hover 浮窗：面板 + 标题 + 正文。
    assert!(matches!(kind(120), ScenePrimitiveKind::Quad { .. }));
    assert!(matches!(kind(121), ScenePrimitiveKind::Text { content, .. } if content == "hover"));
    assert!(matches!(kind(122), ScenePrimitiveKind::Text { content, .. } if content == "body"));
    // 签名帮助 slot 140+：与 hover 120-131、补全 doc 132-139 不相交。
    assert!(matches!(kind(140), ScenePrimitiveKind::Quad { .. }));
    assert!(matches!(kind(141), ScenePrimitiveKind::Quad { .. }));
    assert!(matches!(kind(142), ScenePrimitiveKind::Text { content, .. } if content == "mix("));
    assert!(matches!(kind(143), ScenePrimitiveKind::Text { content, .. } if content == "a"));
    assert!(matches!(kind(144), ScenePrimitiveKind::Text { content, .. } if content == ", b)"));
    assert!(matches!(kind(145), ScenePrimitiveKind::Text { content, .. } if content == "blend"));
    // 两行之外没有多余文本层。
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 94
            })
            .is_none()
    );
}

/// 文档行 slot 带(132+)与 hover 浮窗(120-131)独立共存:满 8 行带
/// doc 的候选 + hover 同屏时,全部 doc 图元与 hover 图元俱在——锁
/// 定"insert_primitive 按 (node,slot) 覆盖"下带不相交的约束。
#[test]
fn completion_doc_rows_and_hover_overlay_coexist_without_slot_clashes() {
    let mut input = node(1, None, &[]);
    let row_rect = |index: usize| LayoutBox {
        x: 10.0,
        y: 20.0 + index as f32 * 28.0,
        width: 120.0,
        height: 28.0,
    };
    let text_region = |content: &str, bounds: LayoutBox| ComponentTextRegion {
        bounds,
        content: nana_ui_runtime::TextValue::from(content),
        color: Some([0.9, 0.9, 0.9, 1.0].into()),
        font_size: 12.0,
        font_weight: None,
    };
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: text_region("fn", LayoutBox::default()),
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        drop_indicator: None,
        indent_guides: Vec::new(),
        line_labels: Vec::new(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: Some(nana_ui_runtime::TextCompletionPopup {
            panel: LayoutBox {
                x: 8.0,
                y: 18.0,
                width: 120.0,
                height: 224.0,
            },
            selected: 0,
            first_row: 0,
            rows: (0..8)
                .map(|index| nana_ui_runtime::TextCompletionRow {
                    bounds: row_rect(index),
                    label: text_region("label", row_rect(index)),
                    detail: None,
                    kind: None,
                    doc: Some(text_region("doc", row_rect(index))),
                })
                .collect(),
            background: [0.1, 0.1, 0.1, 1.0],
            border: [0.3, 0.3, 0.3, 1.0],
            selected_background: [0.2, 0.2, 0.2, 1.0],
            label_color: [1.0; 4],
            detail_color: [0.5; 4],
            kind_color: [0.4; 4],
        }),
        hover_popup: Some(nana_ui_runtime::TextHoverPopup {
            panel: LayoutBox {
                x: 8.0,
                y: 260.0,
                width: 120.0,
                height: 28.0,
            },
            title: text_region("hover", row_rect(0)),
            body_rows: vec![text_region("body", row_rect(1))],
            background: [0.1, 0.1, 0.1, 1.0],
            border: [0.3, 0.3, 0.3, 1.0],
            title_color: [1.0; 4],
            body_color: [0.6, 0.6, 0.6, 1.0],
        }),
        signature_popup: None,
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        occurrence_markers: Vec::new(),
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        steppers: None,
        minimap: None,
        sticky_line: None,
    };
    set_text_input_paint(&mut input, &geometry);
    let mut scene = UiScene::new();
    scene.apply_delta([input], []);

    // slot 形参不写死类型:经 PrimitiveId 推断,在 slot u8 与 u32 两种
    // 基线下都编译(他人 slot 拓宽重构在途,本测试不得绑定其任一侧)。
    let content = |slot| {
        scene
            .primitive(PrimitiveId { node: id(1), slot })
            .and_then(|primitive| match &primitive.kind {
                ScenePrimitiveKind::Text { content, .. } => Some(content.clone()),
                _ => None,
            })
    };
    // 满 8 行 doc 全部在场(132..139),不被 hover 覆盖。
    for slot in 132..=139 {
        assert_eq!(
            content(slot).as_deref(),
            Some("doc"),
            "doc slot {slot} 在场"
        );
    }
    // hover 图元同屏俱在(面板/标题/正文)。
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 120
            })
            .map(|primitive| primitive.kind.clone()),
        Some(ScenePrimitiveKind::Quad { .. })
    ));
    assert_eq!(content(121).as_deref(), Some("hover"));
    assert_eq!(content(122).as_deref(), Some("body"));
}

#[test]
fn editor_completion_popup_paints_above_following_siblings() {
    let parent = node(1, None, &[2, 3]);
    let mut input = node(2, Some(1), &[]);
    let mut sibling = node(3, Some(1), &[]);
    style_mut(&mut sibling).background = Some([0.8, 0.2, 0.2, 1.0]);
    let row_rect = |index: usize| LayoutBox {
        x: 8.0,
        y: 8.0 + index as f32 * 14.0,
        width: 120.0,
        height: 14.0,
    };
    let text_region = |content: &str, bounds: LayoutBox| ComponentTextRegion {
        bounds,
        content: nana_ui_runtime::TextValue::from(content),
        color: Some([0.9, 0.9, 0.9, 1.0].into()),
        font_size: 12.0,
        font_weight: None,
    };
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: text_region("/p", LayoutBox::default()),
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        drop_indicator: None,
        indent_guides: Vec::new(),
        line_labels: Vec::new(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: Some(nana_ui_runtime::TextCompletionPopup {
            panel: LayoutBox {
                x: 4.0,
                y: -40.0,
                width: 128.0,
                height: 36.0,
            },
            selected: 0,
            first_row: 0,
            rows: vec![nana_ui_runtime::TextCompletionRow {
                bounds: row_rect(0),
                label: text_region("/plan", row_rect(0)),
                detail: None,
                kind: None,
                doc: None,
            }],
            background: [0.1, 0.1, 0.1, 1.0],
            border: [0.3, 0.3, 0.3, 1.0],
            selected_background: [0.2, 0.2, 0.2, 1.0],
            label_color: [1.0; 4],
            detail_color: [0.5; 4],
            kind_color: [0.4; 4],
        }),
        hover_popup: None,
        signature_popup: None,
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        occurrence_markers: Vec::new(),
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        steppers: None,
        minimap: None,
        sticky_line: None,
    };
    set_text_input_paint(&mut input, &geometry);
    let mut scene = UiScene::new();
    scene.apply_delta([parent, input, sibling], []);

    let ops = scene
        .visible_operations(SceneRect {
            x: -100.0,
            y: -100.0,
            width: 400.0,
            height: 400.0,
        })
        .unwrap();
    let sibling_pos = ops
        .iter()
        .position(|op| matches!(op, RenderOperation::Draw(prim) if prim.node == id(3)))
        .expect("following sibling should render");
    let popup_panel_pos = ops
        .iter()
        .position(|op| {
            matches!(
                op,
                RenderOperation::Draw(prim)
                    if *prim
                        == PrimitiveId {
                            node: id(2),
                            slot: 90,
                        }
            )
        })
        .expect("completion popup panel should render");
    assert!(
        popup_panel_pos > sibling_pos,
        "completion popup (pos={popup_panel_pos}) must paint after following sibling (pos={sibling_pos})"
    );
}

#[cfg(feature = "rich-text")]
#[path = "markdown_contract_tests.rs"]
mod markdown_contract_tests;

/// Wave 4b-1 守卫端点：TextInput 主文本区域携带折叠重映射后的显示空间
/// span（值串 ≠ 显示串时不再整批丢弃）；同一节点的行号标签区域不承载
/// 编辑器 span（内容与 span 空间不一致，整批丢弃）。
#[test]
fn text_input_main_text_region_keeps_display_space_spans_but_labels_do_not() {
    let value = "fn a() {\n    x();\n    y();\n}\nfn b() {}";
    let display = "fn a() { …3\nfn b() {}";
    let text_region = |content: &str| ComponentTextRegion {
        bounds: LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 60.0,
        },
        content: nana_ui_runtime::TextValue::from(content),
        color: Some([0.9, 0.9, 0.9, 1.0].into()),
        font_size: 12.0,
        font_weight: None,
    };
    let mut input = node(1, None, &[]);
    input.text = Some(TextContent {
        value: value.into(),
    });
    // 行号标签绘制在左内边距区域：预留 gutter 宽度让标签层真实发出。
    Arc::make_mut(&mut input.source_style.layout).padding_left =
        Some(nana_ui_core::LengthSpec::Px(46.0));
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: text_region(display),
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        drop_indicator: None,
        indent_guides: Vec::new(),
        line_labels: vec![nana_ui_runtime::LineLabel {
            y: 0.0,
            height: 14.0,
            number: 1,
        }],
        line_labels_color: [0.5; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        occurrence_markers: Vec::new(),
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        steppers: None,
        minimap: None,
        sticky_line: None,
    };
    set_text_input_paint(&mut input, &geometry);
    input.text_spans = vec![
        nana_ui_runtime::scene_contract::ExtractedTextSpan {
            start: 0,
            end: 4,
            color: [1.0, 0.0, 0.0, 1.0].into(),
        },
        nana_ui_runtime::scene_contract::ExtractedTextSpan {
            start: 13,
            end: 16,
            color: [0.0, 1.0, 0.0, 1.0].into(),
        },
    ];

    let mut scene = UiScene::new();
    scene.apply_delta([input], []);
    // slot 形参经 PrimitiveId 推断,u8/u32 基线都编译(同前,不绑定
    // 在途的 slot 拓宽重构)。
    let spans_of = |slot| {
        scene
            .primitive(PrimitiveId { node: id(1), slot })
            .map(|primitive| match &primitive.kind {
                ScenePrimitiveKind::Text { spans, .. } => spans.clone(),
                _ => panic!("text primitive"),
            })
            .expect("text primitive")
    };
    // 主文本区域（slot 2）：显示空间 span 原样生效（旧守卫在此整批丢弃）。
    assert_eq!(
        spans_of(2),
        vec![
            SceneTextSpan {
                start: 0,
                end: 4,
                color: nana_ui_core::PaintColor::Srgb {
                    rgba: [1.0, 0.0, 0.0, 1.0]
                },
            },
            SceneTextSpan {
                start: 13,
                end: 16,
                color: nana_ui_core::PaintColor::Srgb {
                    rgba: [0.0, 1.0, 0.0, 1.0]
                },
            }
        ]
    );
    // 行号标签区域（slot 40）：内容 "1" 与 span 空间不一致，不带 span。
    assert!(
        spans_of(collection_slot(
            nana_ui_runtime::scene_contract::TEXT_LINE_LABELS_NS,
            0
        ))
        .is_empty(),
        "标签区域不承载编辑器显示空间 span"
    );
}

fn widget_custom_gpu_paint(
    transition_until: Option<std::time::Duration>,
) -> nana_ui_runtime::scene_contract::WidgetPaintOutput {
    use nana_ui_runtime::scene_contract::{
        CustomGpuPayload, WidgetPaintOp, WidgetPaintOutput, WidgetText,
    };
    use nana_ui_runtime::{TextHorizontalAlignment, TextVerticalAlignment};

    let mut custom = CustomRenderNode::new(nana_ui_runtime::scene_contract::CHART_RENDERER, "", 0);
    custom.payload = Some(CustomGpuPayload::new(42_u32));
    custom.transition_until = transition_until;
    custom.ink_bounds = Some(nana_ui_core::LogicalRect {
        x: -4.0,
        y: -4.0,
        width: 108.0,
        height: 88.0,
    });

    let mut output = WidgetPaintOutput {
        root_paint: nana_ui_runtime::scene_contract::RootSurfacePaint::CssOnly,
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
        .filter(|primitive| matches!(primitive.kind, ScenePrimitiveKind::Chart { .. }))
        .collect();
    assert_eq!(custom.len(), 1, "every custom payload in one primitive");
    let ScenePrimitiveKind::Chart {
        payload,
        ink_bounds,
    } = &custom[0].kind
    else {
        unreachable!()
    };
    assert_eq!(payload.downcast_ref::<u32>(), Some(&42));
    assert_eq!(ink_bounds.map(|ink| ink.width), Some(108.0));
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
        let ScenePrimitiveKind::Text {
            text_shadow, rich, ..
        } = &primitive.kind
        else {
            continue;
        };
        labels += 1;
        assert_eq!(*text_shadow, Some(shadow(2.0)));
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

#[cfg(feature = "graph-canvas")]
#[test]
fn large_graph_primitive_families_do_not_overwrite_each_other() {
    let bounds = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 30.0,
    };
    let text = ComponentTextRegion {
        bounds,
        content: "label".into(),
        color: Some([1.0; 4].into()),
        font_size: 13.0,
        font_weight: None,
    };
    let mut canvas = node(993, None, &[]);
    canvas.layout = bounds;
    let paint = |count| {
        Arc::new(
            nana_ui_runtime::GraphCanvasLayout {
                nodes: vec![(bounds, text.clone(), [0.2; 4], Some([1.0; 4])); count],
                separators: vec![bounds],
                ports: vec![(bounds, [0.3; 4], [1.0; 4], 1.0); count],
                port_labels: vec![(text.clone(), TextHorizontalAlignment::Start); count],
                edges: vec![(vec![[0.0, 0.0], [100.0, 20.0]], [0.4; 4]); count],
                edge_labels: vec![text.clone(); count],
                grid: vec![bounds],
                background: [0.1; 4],
                grid_color: [0.2; 4],
                separator_color: [0.3; 4],
                ..Default::default()
            }
            .to_widget_paint(bounds, canvas.chrome_radii),
        )
    };
    let mut scene = UiScene::new();
    for count in [300, 2, 300, 0] {
        canvas.widget_paint = Some(paint(count));
        scene.apply_delta([canvas.clone()], []);
        let primitives = scene
            .primitives()
            .filter(|p| p.node == id(993))
            .collect::<Vec<_>>();
        assert_eq!(primitives.len(), count * 6 + 3);
        assert_eq!(
            primitives
                .iter()
                .map(|p| p.id)
                .collect::<std::collections::HashSet<_>>()
                .len(),
            count * 6 + 3
        );
        assert_eq!(
            primitives
                .iter()
                .filter(|p| matches!(p.kind, ScenePrimitiveKind::Text { .. }))
                .count(),
            count * 3
        );
    }
    scene.apply_delta([], [id(993)]);
    assert!(scene.primitives().all(|p| p.node != id(993)));
}

/// The public query and the graph must agree on every frame. If they drift, a
/// host asserting `conflicting_external_resource().is_none()` would pass while
/// the painter still refuses to draw anything.
#[test]
fn conflict_query_agrees_with_the_frame_plan() {
    let mut scene = UiScene::new();
    let mut first = node(1, None, &[]);
    first.custom_render = Some(CustomRenderNode::new("nana.host-texture", "cover", 1));
    let mut second = node(2, None, &[]);
    second.custom_render = Some(CustomRenderNode::new("nana.host-texture", "cover", 1));
    scene.apply_delta([first.clone(), second.clone()], []);
    assert!(
        scene.conflicting_external_resource().is_none(),
        "two views agreeing on one slot is the normal case"
    );
    assert!(scene.frame_plan().is_ok());

    // Only the second view is re-bound: the slot is now claimed twice with
    // different revisions, which rejects the whole frame.
    second.custom_render.as_mut().unwrap().revision = 2;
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
    first.custom_render.as_mut().unwrap().revision = 2;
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
            node.scroll_offset = nana_ui_runtime::ScrollOffset { x: 1.0, y: 3.0 };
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
    // Innermost first, so the answers above are settled on the way down
    // rather than asked for one at a time.
    for value in (2..=DEPTH).rev() {
        let held = Arc::clone(scene.nodes.get(&id(value)).unwrap());
        if held.source_style.layout.position == nana_ui_core::PositionSpec::Fixed {
            continue;
        }
        let handed_logical = scene
            .handed_down_with(&mut scratch, held.parent.unwrap())
            .expect("a chain without a modal frame is the parent's alone");
        let (walked_logical, dependent_logical) = scene.compute_ancestor_state(&held, false, false);
        assert!(!dependent_logical);
        assert_eq!(handed_logical, walked_logical, "node {value}, visual false");

        let handed_visual = scene
            .resolve_handed_down(&mut visual_memo, held.parent.unwrap(), true)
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
    plain.source_style = NodeStyle {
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
        node.source_style = NodeStyle {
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
        parent.source_style = NodeStyle {
            layout: Arc::new(style),
            ..Default::default()
        };
        let child = node(2, Some(1), &[]);
        let nodes: SceneNodes = [(id(1), Arc::new(parent.clone())), (id(2), Arc::new(child))]
            .into_iter()
            .collect();
        assert!(is_opacity_group(&nodes, &nodes[&id(1)]));
        assert!(may_be_dest_group(&parent));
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
        node.source_style = NodeStyle {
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
        node.source_style = NodeStyle {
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
        node.source_style = NodeStyle {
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
    leaf.source_style = NodeStyle {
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
        node.source_style = NodeStyle {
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
    leaf.source_style = NodeStyle {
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
    container.source_style = NodeStyle {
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
    leaf.source_style = NodeStyle {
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
    container.source_style = NodeStyle {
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
    scroller.source_style = NodeStyle {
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
    child.source_style = NodeStyle {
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
    scroller.source_style = NodeStyle {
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
    child.source_style = NodeStyle {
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
            let updated_style = NodeStyle {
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
    scroller.source_style = NodeStyle {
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
    child.source_style = NodeStyle {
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
    scrolled_sibling.source_style = NodeStyle {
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
    use nana_ui_runtime::{PaintOp, PaintPath, PaintRecording};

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
            paint: nana_ui_runtime::ResolvedPaint::Solid(color),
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
                    paint: nana_ui_runtime::ResolvedPaint::Solid(CARD),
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
                            fit: nana_ui_runtime::ImageFit::Cover,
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
                            blend: nana_ui_runtime::BlendMode::Multiply,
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
    painted.source_style = NodeStyle {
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
    painted.source_style = NodeStyle::default().ring(nana_ui_core::SemanticColorRole::Accent, 2.0);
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
        let mut paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
            root_surface: Some(nana_ui_runtime::scene_contract::WidgetRootSurface {
                fallback_elevation: Some(lift),
                ..Default::default()
            }),
            ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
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
                    nana_ui_runtime::scene_contract::WidgetPaintOp::Icon(
                        nana_ui_runtime::scene_contract::WidgetIcon {
                            bounds: indicator_box,
                            glyph: nana_ui_runtime::scene_contract::WidgetGlyph::Icon(glyph),
                            color: Some(tone.into()),
                            align_to_adjacent_text: false,
                        },
                    ),
                );
            } else {
                paint.push(
                    1,
                    nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
                        nana_ui_runtime::scene_contract::WidgetQuad {
                            rect: indicator_box,
                            fill: Some(tone.into()),
                            corner_radius: [8.0; 4],
                            ..Default::default()
                        },
                    ),
                );
            }
        }
        paint.push(
            2,
            nana_ui_runtime::scene_contract::WidgetPaintOp::Text(
                nana_ui_runtime::scene_contract::WidgetText {
                    bounds: LayoutBox {
                        x: 36.0,
                        y: 16.5,
                        width: 312.0,
                        height: 12.0,
                    },
                    content: nana_ui_runtime::TextValue::from("Saved"),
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
                    spans: nana_ui_runtime::scene_contract::WidgetTextSpans::None,
                    preserve_lines: None,
                    line_height: None,
                    tabular_nums: false,
                    ..Default::default()
                },
            ),
        );
        toast.widget_paint = Some(Arc::new(paint));
        style_mut(&mut toast).background = Some([0.13, 0.13, 0.13, 1.0]);
        toast
    };

    let mut scene = UiScene::new();
    scene.apply_delta([toast(Some(nana_ui_core::Icon::ShieldCheck), true)], []);
    let mark = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 1,
        })
        .expect("the tone mark");
    assert_eq!(
        primitive_icon(&mark.kind),
        Some(nana_ui_core::Icon::ShieldCheck)
    );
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
    let mut paint = nana_ui_runtime::scene_contract::WidgetPaintOutput {
        ..nana_ui_runtime::scene_contract::WidgetPaintOutput::new()
    };
    paint.push(
        1,
        nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(
            nana_ui_runtime::scene_contract::WidgetQuad {
                rect: LayoutBox {
                    x: 13.0,
                    y: 16.0,
                    width: 6.0,
                    height: 6.0,
                },
                fill: Some(tone.into()),
                corner_radius: [3.0; 4],
                ..Default::default()
            },
        ),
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
fn character_counter_paints_outside_the_shared_editor_clip_and_updates_incrementally() {
    let mut input = node(1, None, &[]);
    let mut geometry = input_text_geometry(false);
    let editor_bounds = LayoutBox {
        x: 8.0,
        y: 4.0,
        width: 40.0,
        height: 24.0,
    };
    let label_bounds = LayoutBox {
        x: 52.0,
        y: 4.0,
        width: 40.0,
        height: 24.0,
    };
    geometry.character_counter = Some(nana_ui_runtime::TextInputCharacterCounter {
        text: ComponentTextRegion {
            bounds: label_bounds,
            content: "40/40".into(),
            color: Some([0.5, 0.5, 0.5, 1.0].into()),
            font_size: 11.0,
            font_weight: None,
        },
        editor_bounds,
    });
    geometry.selection = vec![LayoutBox {
        width: 100.0,
        ..editor_bounds
    }];
    geometry.caret = Some(LayoutBox {
        width: 1.0,
        ..editor_bounds
    });
    geometry.preedit = vec![LayoutBox {
        width: 100.0,
        ..editor_bounds
    }];
    set_text_input_paint(&mut input, &geometry);
    let mut scene = UiScene::new();
    scene.apply_delta([input.clone()], []);
    for slot in [1, 2, 4, 5] {
        let primitive = scene.primitive(PrimitiveId { node: id(1), slot }).unwrap();
        assert_eq!(
            primitive.clips.last().unwrap().bounds,
            scene_rect(editor_bounds)
        );
    }
    let primitive = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 26,
        })
        .unwrap();
    assert_eq!(primitive.bounds, scene_rect(label_bounds));
    assert_eq!(
        primitive.clips.last().unwrap().bounds,
        scene_rect(label_bounds)
    );
    assert!(
        matches!(&primitive.kind, ScenePrimitiveKind::Text { content, .. } if content == "40/40")
    );
    if let Some(counter) = geometry.character_counter.as_mut() {
        counter.text.content = "41/40".into();
        counter.text.color = Some([1.0, 0.0, 0.0, 1.0].into());
    }
    set_text_input_paint(&mut input, &geometry);
    scene.apply_delta([input.clone()], []);
    let primitive = scene
        .primitive(PrimitiveId {
            node: id(1),
            slot: 26,
        })
        .unwrap();
    assert!(
        matches!(&primitive.kind, ScenePrimitiveKind::Text { content, color: Some(color), .. } if content == "41/40" && color.to_srgb() == [1.0,0.0,0.0,1.0])
    );
    geometry.character_counter = None;
    set_text_input_paint(&mut input, &geometry);
    scene.apply_delta([input], []);
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(1),
                slot: 26
            })
            .is_none()
    );
}

#[test]
fn composer_trailing_action_icon_survives_editor_clip_in_the_bottom_footer() {
    use nana_ui_runtime::{AppContext, DocumentId, IconButton, LayoutViewport, TextArea};
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let action = cx
        .create_detached_component(
            document,
            IconButton::new(nana_ui_core::Icon::Close, "Send")
                .size(nana_ui_core::ControlSize::Small),
        )
        .unwrap();
    let area = cx
        .create_component(
            document,
            TextArea::new("first\nsecond")
                .auto_grow(1, 6)
                .character_counter(40)
                .trailing_action(action.stable_id()),
        )
        .unwrap();
    cx.assemble_text_area(area).unwrap();
    for _ in 0..3 {
        cx.layout_document(document, LayoutViewport::new(260.0, 200.0))
            .unwrap();
        cx.shape_text(&[area.stable_id()], &mut nana_ui_runtime::MeasureTextShaper)
            .unwrap();
    }
    let nana_ui_runtime::TextInputGeometry {
        character_counter: Some(counter),
        ..
    } = cx.world().text_input_geometry(area.stable_id()).unwrap()
    else {
        panic!("missing counter")
    };
    let editor = counter.editor_bounds;
    let frame = cx.world().layout_box(area.stable_id()).unwrap();
    assert!(
        editor.width > frame.width - 24.0,
        "editor has normal field padding only"
    );
    let mut scene = UiScene::new();
    scene.apply_delta(cx.world().extract_document(document), []);
    let icon = scene
        .primitives()
        .find(|primitive| {
            primitive.node == action.stable_id()
                && matches!(primitive.kind, ScenePrimitiveKind::Icon { .. })
        })
        .expect("the real action paints its icon");
    assert!(icon.opacity > 0.0);
    let drawn = scene.draw_primitive(icon.id).unwrap();
    let icon = drawn.placed_bounds();
    let x = icon.x + icon.width / 2.0;
    let y = icon.y + icon.height / 2.0;
    for clip in drawn.clips.iter() {
        assert!(
            x >= clip.bounds.x
                && x <= clip.bounds.x + clip.bounds.width
                && y >= clip.bounds.y
                && y <= clip.bounds.y + clip.bounds.height,
            "action {icon:?} must remain inside ancestor clip {clip:?}"
        );
    }
    let counter = scene.primitives().find(|primitive| primitive.node == area.stable_id()
        && matches!(&primitive.kind, ScenePrimitiveKind::Text { content, .. } if content == "12/40")).unwrap();
    let counter = scene.primitive_layout_bounds(counter);
    assert!(counter.x + counter.width <= icon.x);
    assert!(editor.y + editor.height <= counter.y);
    assert!(editor.y + editor.height <= icon.y);
    assert!(editor.x + editor.width >= icon.x + icon.width);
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

/// Lays `build`'s document out, extracts it, and returns the scene with the
/// host-texture primitives each node paints: `(node, slot resource,
/// bounds)`.
fn host_texture_pictures(
    build: impl FnOnce(&mut nana_ui_runtime::AppContext, nana_ui_runtime::DocumentId),
) -> (UiScene, Vec<(StableNodeId, Arc<str>, SceneRect)>) {
    use nana_ui_runtime::{AppContext, DocumentId, LayoutViewport};
    let mut cx = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    build(&mut cx, document);
    cx.layout_document(document, LayoutViewport::new(320.0, 320.0))
        .unwrap();
    let mut scene = UiScene::new();
    scene.apply_delta(cx.world().extract_document(document), []);
    let pictures = scene
        .primitives()
        .filter_map(|primitive| match &primitive.kind {
            ScenePrimitiveKind::HostTexture { texture, .. } => {
                Some((primitive.node, Arc::clone(&texture.slot), primitive.bounds))
            }
            _ => None,
        })
        .collect();
    (scene, pictures)
}

/// The circle placeholder quads `node` paints the size of `bounds`.
fn picture_placeholders(scene: &UiScene, node: StableNodeId, bounds: SceneRect) -> usize {
    scene
        .primitives()
        .filter(|primitive| {
            primitive.node == node
                && primitive.bounds == bounds
                && matches!(
                    &primitive.kind,
                    ScenePrimitiveKind::Quad { corner_radius, .. }
                        if *corner_radius == corner_radii(bounds.width * 0.5)
                )
        })
        .count()
}

#[test]
fn menu_row_pictures_paint_their_host_texture_slot_over_a_placeholder_circle() {
    use nana_ui_runtime::{ActionMenuItem, ContextMenu, ContextMenuItem};
    let mut ids = Vec::new();
    let (scene, pictures) = host_texture_pictures(|cx, document| {
        for item in [
            ActionMenuItem::new("Alice").leading_image("thumb.alice"),
            ActionMenuItem::new("Nobody").leading_image(""),
        ] {
            ids.push(cx.create_component(document, item).unwrap().stable_id());
        }
        ids.push(
            cx.create_component(
                document,
                ContextMenu::new(8.0, 12.0).items([
                    ContextMenuItem::new("bob", "Bob").image("thumb.bob"),
                    ContextMenuItem::new("nobody", "Nobody").image(""),
                    ContextMenuItem::new("plain", "Plain"),
                ]),
            )
            .unwrap()
            .stable_id(),
        );
    });
    let [alice, nobody, menu] = ids[..] else {
        unreachable!()
    };
    // Each picture is the slot's own resource string on its node, as an
    // Avatar of that slot paints it; empty slots paint none.
    assert_eq!(
        pictures
            .iter()
            .map(|(node, resource, _)| (*node, resource.as_ref()))
            .collect::<Vec<_>>(),
        [(alice, "thumb.alice"), (menu, "thumb.bob")]
    );
    for (node, _, bounds) in &pictures {
        assert_eq!(bounds.width, bounds.height);
        assert_eq!(picture_placeholders(&scene, *node, *bounds), 1);
        let custom = scene
            .primitives()
            .find(|primitive| {
                primitive.node == *node
                    && matches!(primitive.kind, ScenePrimitiveKind::HostTexture { .. })
            })
            .unwrap();
        let ScenePrimitiveKind::HostTexture {
            texture: custom,
            corner_radius,
            ..
        } = &custom.kind
        else {
            unreachable!()
        };
        assert_eq!(custom.fit, nana_ui_core::ContentFit::Cover);
        assert_eq!(custom.revision, 0);
        assert_eq!(*corner_radius, corner_radii(bounds.width * 0.5));
    }
    assert_eq!(scene.conflicting_external_resource(), None);
    // A host reads every picture the scene needs, one node's several too.
    assert_eq!(
        scene.custom_resources().collect::<Vec<_>>(),
        ["thumb.alice", "thumb.bob"]
    );
    // The empty slots still paint their circle.
    let empty_bounds = scene
        .primitive(PrimitiveId {
            node: nobody,
            slot: 5,
        })
        .expect("placeholder backdrop")
        .bounds;
    assert_eq!(picture_placeholders(&scene, nobody, empty_bounds), 1);
    let empty_backdrop = scene
        .primitive(PrimitiveId {
            node: menu,
            slot: nana_ui_runtime::scene_contract::widget_collection_slot(
                nana_ui_runtime::scene_contract::CONTEXT_MENU_IMAGE_BACKDROPS,
                1,
            ),
        })
        .expect("placeholder backdrop row");
    assert_eq!(picture_placeholders(&scene, menu, empty_backdrop.bounds), 1);
    assert!(
        scene
            .primitive(PrimitiveId {
                node: menu,
                slot: nana_ui_runtime::scene_contract::widget_collection_slot(
                    nana_ui_runtime::scene_contract::CONTEXT_MENU_IMAGES,
                    1,
                ),
            })
            .is_none()
    );
    assert!(
        scene
            .primitive(PrimitiveId {
                node: menu,
                slot: nana_ui_runtime::scene_contract::widget_collection_slot(
                    nana_ui_runtime::scene_contract::CONTEXT_MENU_IMAGE_BACKDROPS,
                    2,
                ),
            })
            .is_none()
    );
    assert!(
        scene
            .primitive(PrimitiveId {
                node: menu,
                slot: nana_ui_runtime::scene_contract::widget_collection_slot(
                    nana_ui_runtime::scene_contract::CONTEXT_MENU_IMAGES,
                    2,
                ),
            })
            .is_none()
    );
}

#[test]
fn a_closed_select_paints_the_shown_options_picture() {
    use nana_ui_runtime::{Select, SelectOption};
    let options = || {
        [
            SelectOption::new("a", "Alice").image("thumb.alice"),
            SelectOption::new("b", "Bob"),
        ]
    };
    let mut ids = Vec::new();
    let (scene, pictures) = host_texture_pictures(|cx, document| {
        let column = cx
            .create_component(document, nana_ui_runtime::Stack::column(0.0))
            .unwrap();
        for value in ["a", "b"] {
            let select = cx
                .create_component(document, Select::new(Some(value)).options(options()))
                .unwrap();
            cx.append_child(column, select).unwrap();
            ids.push(select.stable_id());
        }
    });
    assert_eq!(
        pictures
            .iter()
            .map(|(node, resource, _)| (*node, resource.as_ref()))
            .collect::<Vec<_>>(),
        [(ids[0], "thumb.alice")],
        "only the field showing Alice paints a picture"
    );
    assert_eq!(picture_placeholders(&scene, ids[0], pictures[0].2), 1);
}

#[test]
fn an_open_select_menu_paints_row_pictures_in_its_own_layer() {
    use nana_ui_runtime::{Select, SelectOption};
    let mut select = None;
    let (scene, pictures) = host_texture_pictures(|cx, document| {
        select = Some(
            cx.create_component(
                document,
                Select::new(Some("b"))
                    .options([
                        SelectOption::new("a", "Alice").image("thumb.alice"),
                        SelectOption::new("b", "Bob"),
                    ])
                    .opened(true),
            )
            .unwrap()
            .stable_id(),
        );
    });
    let select = select.unwrap();
    assert_eq!(pictures.len(), 1);
    assert_eq!(
        (pictures[0].0, pictures[0].1.as_ref()),
        (select, "thumb.alice")
    );
    let picture = scene
        .primitives()
        .find(|primitive| matches!(primitive.kind, ScenePrimitiveKind::HostTexture { .. }))
        .unwrap();
    assert!(
        nana_ui_runtime::scene_contract::is_select_menu_slot(picture.id.slot),
        "drawn with the menu's rows"
    );
    assert!(picture.z_index >= 1_000);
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
    scroller.scroll_offset = nana_ui_runtime::ScrollOffset { x: 0.0, y: 80.0 };
    scroller.extracted_layout = Some(nana_ui_runtime::scene_contract::ExtractedLayout {
        generation: 1,
        clip_parent: None,
        scroll_metrics: None,
        atomic_inline: false,
        sticky_boxes: nana_ui_runtime::StickyBoxes {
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
    leaf.custom_render = Some(CustomRenderNode::new("test", "slot", 0));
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
    scene.audit_retained_projection();
}

#[test]
fn modal_frame_child_focus_change_updates_focus_inset_clip() {
    let mut modal = node(1, None, &[2]);
    modal.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 800.0,
        height: 600.0,
    };
    let surface = LayoutBox {
        x: 100.0,
        y: 100.0,
        width: 400.0,
        height: 300.0,
    };
    let body = LayoutBox {
        x: 110.0,
        y: 140.0,
        width: 380.0,
        height: 220.0,
    };
    let visual = nana_ui_runtime::ModalFrameVisual {
        title: Arc::from("Modal"),
        description: None,
        body_text: None,
        kind: nana_ui_runtime::ModalSurfaceKind::Dialog(nana_ui_core::DialogSize::Default),
        busy: false,
        danger: false,
        slots: nana_ui_runtime::ModalSlots::default(),
        surface_painter: None,
    };
    let geometry = nana_ui_runtime::ModalFrameGeometry {
        scrim: modal.layout,
        surface,
        body,
        title: ComponentTextRegion {
            bounds: surface,
            content: nana_ui_runtime::TextValue::from("Modal"),
            color: Some([1.0; 4].into()),
            font_size: 14.0,
            font_weight: None,
        },
        description: None,
        body_text: None,
        background: [0.1, 0.1, 0.1, 1.0],
        border: [0.0; 4],
        elevation: ComponentElevation {
            color: nana_ui_core::PaintColor::Srgb {
                rgba: [0.0, 0.0, 0.0, 0.45],
            },
            offset_x: 0.0,
            offset_y: 8.0,
            blur_radius: 20.0,
            spread_radius: 0.0,
            inset: false,
        },
        corner_radius: 8.0,
        header_divider: None,
        footer_divider: None,
        scrim_color: [0.0, 0.0, 0.0, 0.45],
        scrim_blur: 0.0,
        scrim_opacity: 0.4,
        surface_paint: None,
    };
    let mut paint = visual.paint_with_geometry(&geometry, modal.layout, None);
    // Point `body_root` at grandchild (3) so wrapper (2) stays outside body while grandchild (3) is inside.
    if let Some(modal_clip) = paint.modal_frame.as_mut() {
        modal_clip.body_root = Some(id(3));
    }
    modal.widget_paint = Some(Arc::new(paint));

    let mut wrapper = node(2, Some(1), &[3]);
    wrapper.layout = LayoutBox {
        x: 120.0,
        y: 120.0,
        width: 200.0,
        height: 120.0,
    };
    Arc::make_mut(&mut wrapper.style).background = Some([1.0; 4]);

    let mut grandchild = node(3, Some(2), &[]);
    grandchild.layout = LayoutBox {
        x: 130.0,
        y: 150.0,
        width: 100.0,
        height: 40.0,
    };
    Arc::make_mut(&mut grandchild.style).background = Some([0.5; 4]);

    let mut scene = UiScene::new();
    scene.apply_delta([modal.clone(), wrapper.clone(), grandchild.clone()], []);
    let wrapper_prim = PrimitiveId {
        node: id(2),
        slot: 0,
    };
    let grandchild_prim = PrimitiveId {
        node: id(3),
        slot: 0,
    };
    let unfocus_wrapper = scene.draw_primitive(wrapper_prim).unwrap().clips.clone();
    let unfocus_grandchild = scene.draw_primitive(grandchild_prim).unwrap().clips.clone();
    assert_eq!(
        unfocus_wrapper.len(),
        1,
        "wrapper outside body_root gets only surface clip"
    );
    assert_eq!(
        unfocus_grandchild.len(),
        2,
        "grandchild inside body_root gets surface + body clip"
    );
    assert_eq!(
        unfocus_grandchild[0].bounds,
        SceneRect {
            x: 100.0,
            y: 100.0,
            width: 400.0,
            height: 300.0,
        }
    );
    assert_eq!(
        unfocus_grandchild[1].bounds,
        SceneRect {
            x: 110.0,
            y: 140.0,
            width: 380.0,
            height: 220.0,
        }
    );

    // Toggle `focused` on the grandchild without changing wrapper or layout/style fields.
    grandchild.focused = true;
    scene.apply_delta([grandchild.clone()], []);
    let focus_grandchild = scene.draw_primitive(grandchild_prim).unwrap().clips.clone();
    assert_eq!(
        focus_grandchild[0].bounds,
        SceneRect {
            x: 97.0,
            y: 97.0,
            width: 406.0,
            height: 306.0,
        }
    );
    assert_eq!(
        scene.draw_primitive(wrapper_prim).unwrap().clips[0].bounds,
        SceneRect {
            x: 100.0,
            y: 100.0,
            width: 400.0,
            height: 300.0,
        }
    );

    // Focus wrapper while unfocusing grandchild: wrapper's focus_inset must NOT leak to grandchild!
    wrapper.focused = true;
    grandchild.focused = false;
    scene.apply_delta([wrapper.clone(), grandchild.clone()], []);
    assert_eq!(
        scene.draw_primitive(wrapper_prim).unwrap().clips[0].bounds,
        SceneRect {
            x: 97.0,
            y: 97.0,
            width: 406.0,
            height: 306.0,
        }
    );
    assert_eq!(
        scene.draw_primitive(grandchild_prim).unwrap().clips[0].bounds,
        SceneRect {
            x: 100.0,
            y: 100.0,
            width: 400.0,
            height: 300.0,
        },
        "wrapper focus_inset must never leak to grandchild via handed_down"
    );
    assert_eq!(
        scene.draw_primitive(grandchild_prim).unwrap().clips.len(),
        2,
        "grandchild must keep its body_root clip even when wrapper is outside body_root"
    );
    // A frame whose record goes on the page is not turned here: this one
    // stands at the page's origin, where both readings of its record are
    // the same rectangles. The frame of
    // `a_modal_frame_whose_record_goes_on_the_page_cuts_its_children_where_the_record_says`
    // stands away from it.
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
    handle.source_style.painter = Some(escaping_painter());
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
    scene.audit_retained_projection();
}

#[test]
fn scrolled_text_input_with_stationary_self_clip_is_not_culled_by_local_translation() {
    use nana_text::TextEngine as _;

    let mut policy = nana_text::font::FallbackPolicy::empty();
    policy.set_generic(nana_text::font::GenericFamily::SansSerif, ["Noto Sans SC"]);
    let mut fonts = nana_text::font::FontSystem::with_policy(policy);
    fonts
        .register_bytes(
            Arc::new(nana_ui_core::fonts::UI_FONT_REGULAR),
            &nana_text::font::FaceDescriptor::default(),
        )
        .expect("bundled font registers");
    let mut engine = nana_text::NativeTextEngine::new(fonts);
    let mut counters = nana_text::TextWorkCounters::default();
    let content_string = "0123456789".repeat(5);
    let content = content_string.as_str();
    let layout = engine.layout(
        nana_text::TextKind::Label,
        &nana_text::TextSource::new(content),
        &nana_text::TextStyle {
            font_size_px: 14.0,
            ..nana_text::TextStyle::default()
        },
        &nana_text::TextConstraints {
            max_width_px: Some(500.0),
            ..nana_text::TextConstraints::default()
        },
        &mut counters,
    );

    let mut input = node(1, None, &[]);
    input.kind = Arc::new(NodeKind::Element {
        tag: "input".into(),
    });
    input.layout = LayoutBox {
        x: 20.0,
        y: 20.0,
        width: 100.0,
        height: 30.0,
    };
    Arc::make_mut(&mut input.source_style.layout).overflow_x = nana_ui_core::OverflowSpec::Hidden;
    Arc::make_mut(&mut input.source_style.layout).overflow_y = nana_ui_core::OverflowSpec::Hidden;
    input.text = Some(nana_ui_runtime::TextContent {
        value: nana_ui_runtime::TextValue::from(content),
    });
    input.text_layout = Some(nana_ui_runtime::RetainedTextLayout {
        id: layout.id,
        layout,
    });

    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: false,
        scroll: Some(nana_ui_runtime::TextInputScroll {
            offset_x: -250.0,
            text_x: 20.0,
        }),
        text: nana_ui_runtime::scene_contract::ComponentTextRegion {
            bounds: LayoutBox {
                x: 20.0,
                y: 20.0,
                width: 500.0,
                height: 30.0,
            },
            content: nana_ui_runtime::TextValue::from(content),
            color: Some([1.0; 4].into()),
            font_size: 14.0,
            font_weight: None,
        },
        selection: Vec::new(),
        caret: None,
        additional_carets: Vec::new(),
        additional_caret_color: [0.0; 4],
        preedit: Vec::new(),
        background: None,
        border: None,
        border_width: 0.0,
        focus_ring: None,
        selection_color: ([0.0; 4]).into(),
        caret_color: [0.0; 4],
        preedit_color: [0.0; 4],
        occurrence_markers: Vec::new(),
        drop_indicator: None,
        whitespace_marks: Vec::new(),
        whitespace_color: [0.0; 4],
        wrap_guides: Vec::new(),
        steppers: None,
        minimap: None,
        sticky_line: None,
        diagnostic_markers: Vec::new(),
        diagnostic_labels: Vec::new(),
        match_markers: Vec::new(),
        swatch_markers: Vec::new(),
        swatch_border_color: [0.0; 4],
        atom_chips: Vec::new(),
        caret_line: None,
        bracket_markers: Vec::new(),
        indent_guides: Vec::new(),
        line_labels: Vec::new(),
        line_labels_color: [0.0; 4],
        line_labels_font_size: type_scale::HINT,
        folds: nana_ui_runtime::TextFoldGeometry::default(),
        git_marks: nana_ui_runtime::TextGitGutterGeometry::default(),
        completion_popup: None,
        hover_popup: None,
        signature_popup: None,
    };
    set_text_input_paint(&mut input, &geometry);
    let node_text = input.text.as_ref().map(|text| text.value.to_string());
    if let Some(wp) = input.widget_paint.as_mut() {
        for tagged in &mut std::sync::Arc::make_mut(wp).ops {
            if let nana_ui_runtime::scene_contract::WidgetPaintOp::Text(text) = &tagged.op {
                let placed = styled_node_text(
                    tagged.slot,
                    text.clone(),
                    nana_ui_runtime::scene_contract::NodeTextAdopt::Always,
                    nana_ui_runtime::scene_contract::NodeTextClip::OnOverflow,
                    node_text.as_deref(),
                );
                tagged.op = placed.op;
            }
        }
    }

    let mut scene = UiScene::new();
    scene.apply_delta([input], []);
    let text_prim = scene
        .primitives()
        .find(|p| matches!(p.kind, ScenePrimitiveKind::Text { .. }))
        .expect("scrolled TextInput produces a Text primitive");
    assert_ne!(
        text_prim.transform,
        AffineTransform::IDENTITY,
        "scrolled TextInput must carry non-identity local_translation"
    );
    match &text_prim.kind {
        ScenePrimitiveKind::Text { layout, .. } => {
            assert!(
                layout.is_some(),
                "Text primitive must retain layout so text_primitive_bounds branch executes"
            );
        }
        other => panic!("expected Text primitive, got {other:?}"),
    }
    let exact = super::visibility::exact_primitive_rect(&scene, text_prim.id)
        .expect("exact_primitive_rect succeeds");
    assert!(
        exact.x >= 20.0 && exact.x + exact.width <= 120.0,
        "clamped world bounds must lie inside stationary self-clip [20..120], got {exact:?}"
    );
    let visible = scene
        .visible_operations(SceneRect {
            x: 20.0,
            y: 20.0,
            width: 100.0,
            height: 30.0,
        })
        .expect("visibility query succeeds");
    assert!(
        visible.contains(&crate::RenderOperation::Draw(text_prim.id)),
        "scrolled TextInput with local_translation(-250, 0) must stay visible inside stationary overflow clip"
    );
    let outside_self_clip = scene
        .visible_operations(SceneRect {
            x: -200.0,
            y: 20.0,
            width: 100.0,
            height: 30.0,
        })
        .expect("visibility query succeeds");
    assert!(
        !outside_self_clip.contains(&crate::RenderOperation::Draw(text_prim.id)),
        "scrolled glyphs translated outside stationary self-clip must be culled"
    );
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
        Some(nana_ui_runtime::scene_contract::ExtractedLayout {
            generation: 1,
            clip_parent: Some(id(clip_parent)),
            scroll_metrics: None,
            atomic_inline: false,
            sticky_boxes: nana_ui_runtime::StickyBoxes {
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
    let moved = |clip_parent: u64| nana_ui_runtime::scene_contract::ExtractedMove {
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
    bar.source_style.painter = Some(escaping_painter());
    scene.apply_delta([bar.clone()], []);
    assert!(drawn(&scene, 2).1.is_empty(), "a handle straddles the edge");

    bar.source_style.painter = None;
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
        Some(Arc::new(
            nana_ui_runtime::scene_contract::WidgetPaintOutput {
                role: nana_ui_runtime::scene_contract::VisualRole::READS_PAGE.when(on_page),
                modal_frame: Some(nana_ui_runtime::scene_contract::WidgetModalFrame {
                    surface,
                    body: surface,
                    body_root: None,
                }),
                ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
            },
        ))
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
        host.widget_paint = Some(Arc::new(
            nana_ui_runtime::scene_contract::WidgetPaintOutput {
                role: nana_ui_runtime::scene_contract::VisualRole::READS_PAGE.when(on_page),
                ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
            },
        ));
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
fn modal_frame_paint() -> Option<Arc<nana_ui_runtime::scene_contract::WidgetPaintOutput>> {
    let whole = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 80.0,
    };
    Some(Arc::new(
        nana_ui_runtime::scene_contract::WidgetPaintOutput {
            modal_frame: Some(nana_ui_runtime::scene_contract::WidgetModalFrame {
                surface: whole,
                body: whole,
                body_root: None,
            }),
            ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
        },
    ))
}

#[test]
fn a_modal_frame_keeps_a_high_z_child_from_painting_over_a_later_sibling() {
    let painted = |value: u64, parent: Option<u64>, children: &[u64], z_index: i32| {
        let mut node = node(value, parent, children);
        node.z_index = z_index;
        node.source_style = NodeStyle {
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
    use nana_ui_runtime::scene_contract::VisualParent;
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
    use nana_ui_runtime::scene_contract::{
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
            icon: nana_ui_core::Icon::Search,
            color: Some(wide),
        },
    );
    paint.push(
        5,
        WidgetPaintOp::Stroke(WidgetStroke {
            points: vec![[0.0, 0.0], [8.0, 8.0]],
            width: 1.0,
            color: wide,
            cap: nana_ui_runtime::LineCap::Butt,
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

#[cfg(debug_assertions)]
mod change;
mod classification;

/// A painter that says its node is not cut by its parent's overflow, as a
/// workspace resize handle's does.
fn escaping_painter() -> nana_ui_runtime::NodePainter {
    struct Escaping;
    impl nana_ui_runtime::Painter for Escaping {
        fn paint(&self, cx: &mut nana_ui_runtime::PaintContext<'_>) {
            cx.draw_default();
        }
        fn escapes_parent_clip(&self) -> bool {
            true
        }
        fn paint_key(&self) -> u64 {
            0
        }
    }
    nana_ui_runtime::NodePainter::new(Escaping)
}
