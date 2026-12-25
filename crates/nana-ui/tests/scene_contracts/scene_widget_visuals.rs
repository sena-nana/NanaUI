//! Runtime widget-visual (`TextInputVisual`, `ModalFrameVisual`, `SpinnerVisual`,
//! `NativeMarkdownLayout`, `AppContext`) -> `UiScene` contract tests moved from `nana-ui-scene`.

use std::sync::Arc;

use nana_ui::icons::Icons;
use nana_ui::scene::{
    AffineTransform, PrimitiveId, RenderOperation, ScenePrimitiveKind, SceneRect, SceneTextSpan,
    UiScene,
};
use nana_ui_core::{BackgroundImage, Icon, UI_METRICS, type_scale};
use nana_ui_runtime::scene_contract::{
    ComponentTriggerSurface, ContrastRing, MenuItemMark, MenuSurfaceKind, WidgetPaintCtx,
    WidgetVisual as _,
};
use nana_ui_runtime::{
    ComputedStyle, DrawerSide, LayoutBox, NodeKind, NodeStyle, RangeCaution, StableNodeId,
    TextContent, TextHorizontalAlignment, TextMatchMarker, TextVerticalAlignment,
};
use nana_ui_scene_ir::{
    ComponentElevation, ComponentTextRegion, ExtractedNode, ExtractedStyle, LayoutFrame,
    widget_collection_slot as collection_slot,
};

fn primitive_icon(kind: &ScenePrimitiveKind) -> Option<Icon> {
    match kind {
        ScenePrimitiveKind::Icon { icon, .. } => Some(*icon),
        _ => None,
    }
}

const fn corner_radii(r: f32) -> [f32; 4] {
    [r; 4]
}

fn scene_rect(bounds: LayoutBox) -> SceneRect {
    SceneRect {
        x: bounds.x,
        y: bounds.y,
        width: bounds.width,
        height: bounds.height,
    }
}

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

fn id(value: u64) -> StableNodeId {
    StableNodeId::new(value).unwrap()
}

fn style_mut(node: &mut ExtractedNode) -> &mut ComputedStyle {
    Arc::make_mut(&mut node.style)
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
        layout_frame: LayoutFrame::Page,
        scroll_offset: Default::default(),
        source_style: ExtractedStyle::default(),
        style: Arc::new(ComputedStyle {
            background: Some([0.0, 1.0, 0.0, 1.0]),
            ..Default::default()
        }),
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

#[test]
fn unlabeled_spinner_centers_in_the_node_labeled_spinner_stays_leading() {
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
fn text_input_clip_em_padding_uses_computed_font_size() {
    let mut input = node(1, None, &[]);
    input.layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 80.0,
    };
    input.source_style = ExtractedStyle {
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
        text: nana_ui_scene_ir::ComponentTextRegion {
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

fn editor_input_with_markers_and_line_labels() -> (ExtractedNode, nana_ui_runtime::TextInputGeometry)
{
    let mut input = node(1, None, &[]);
    input.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            padding_left: Some(nana_ui_core::LengthSpec::Px(40.0)),
            ..nana_ui_core::LayoutStyle::default()
        }),
        ..ExtractedStyle::default()
    };
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: nana_ui_scene_ir::ComponentTextRegion {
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
        .map(|index| nana_ui_scene_ir::ComponentTextRegion {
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
        })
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
        text: nana_ui_scene_ir::ComponentTextRegion {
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
        collection_slot(nana_ui_scene_ir::TEXT_DIAGNOSTIC_MARKERS_NS, 0),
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
        collection_slot(nana_ui_scene_ir::TEXT_DIAGNOSTIC_MARKERS_NS, 1),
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
                primitive.id.slot == collection_slot(nana_ui_scene_ir::TEXT_LINE_LABELS_NS, 1)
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
        text: nana_ui_scene_ir::ComponentTextRegion {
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
            slot: collection_slot(nana_ui_scene_ir::TEXT_DIAGNOSTIC_MARKERS_NS, 0),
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
        text: nana_ui_scene_ir::ComponentTextRegion {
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
        text: nana_ui_scene_ir::ComponentTextRegion {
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
        text: nana_ui_scene_ir::ComponentTextRegion {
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
    assert_eq!(*icon, Icons::ArrowRight);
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
        text: nana_ui_scene_ir::ComponentTextRegion {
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
    input.source_style = ExtractedStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            padding_left: Some(nana_ui_core::LengthSpec::Px(46.0)),
            ..nana_ui_core::LayoutStyle::default()
        }),
        ..ExtractedStyle::default()
    };
    let geometry = nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline: true,
        scroll: None,
        text: nana_ui_scene_ir::ComponentTextRegion {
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
        batch(collection_slot(nana_ui_scene_ir::TEXT_LINE_LABELS_NS, 0)).is_some(),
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
        text: nana_ui_scene_ir::ComponentTextRegion {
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
        text: nana_ui_scene_ir::ComponentTextRegion {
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
        text: nana_ui_scene_ir::ComponentTextRegion {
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
    assert_eq!(*icon, Icons::ArrowRight);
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
        text: nana_ui_scene_ir::ComponentTextRegion {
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
        text: nana_ui_scene_ir::ComponentTextRegion {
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
    input.source_style = ExtractedStyle {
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
        text: nana_ui_scene_ir::ComponentTextRegion {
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
            vertical_alignment: TextVerticalAlignment::Top,
            fallback: Some(ref fb),
            ..
        } if content == "release/next" && fb.wrap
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
            vertical_alignment: TextVerticalAlignment::Center,
            fallback: Some(ref fb),
            ..
        } if !fb.wrap
    ));
}

fn input_text_geometry(multiline: bool) -> nana_ui_runtime::TextInputGeometry {
    nana_ui_runtime::TextInputGeometry {
        resize_grip: None,
        character_counter: None,
        suffix: None,
        multiline,
        scroll: None,
        text: nana_ui_scene_ir::ComponentTextRegion {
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
        body_line_height: None,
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
            fallback: Some(ref fb),
            ..
        } if fb.wrap && fb.horizontal_alignment == TextHorizontalAlignment::Start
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
        body_line_height: None,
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
        body_line_height: None,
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
    scene.apply_presentation(&store, nana_ui::scene::LAYER_PROMOTE_HOLD, None);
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
        body_line_height: None,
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
    let layout = nana_ui_widgets::NativeMarkdownLayout {
        drawing: nana_ui_widgets::NativeMarkdown::from_source("hello").drawing(markdown.layout),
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
            fallback: Some(fb),
            ..
        }) if content == "hello" && !fb.wrap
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
        nana_ui_scene_ir::ExtractedTextSpan {
            start: 0,
            end: 4,
            color: [1.0, 0.0, 0.0, 1.0].into(),
        },
        nana_ui_scene_ir::ExtractedTextSpan {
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
        spans_of(collection_slot(nana_ui_scene_ir::TEXT_LINE_LABELS_NS, 0)).is_empty(),
        "标签区域不承载编辑器显示空间 span"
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
            IconButton::new(nana_ui::Icons::Close, "Send").size(nana_ui_core::ControlSize::Small),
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
            slot: nana_ui_scene_ir::widget_collection_slot(
                nana_ui_scene_ir::CONTEXT_MENU_IMAGE_BACKDROPS,
                1,
            ),
        })
        .expect("placeholder backdrop row");
    assert_eq!(picture_placeholders(&scene, menu, empty_backdrop.bounds), 1);
    assert!(
        scene
            .primitive(PrimitiveId {
                node: menu,
                slot: nana_ui_scene_ir::widget_collection_slot(
                    nana_ui_scene_ir::CONTEXT_MENU_IMAGES,
                    1,
                ),
            })
            .is_none()
    );
    assert!(
        scene
            .primitive(PrimitiveId {
                node: menu,
                slot: nana_ui_scene_ir::widget_collection_slot(
                    nana_ui_scene_ir::CONTEXT_MENU_IMAGE_BACKDROPS,
                    2,
                ),
            })
            .is_none()
    );
    assert!(
        scene
            .primitive(PrimitiveId {
                node: menu,
                slot: nana_ui_scene_ir::widget_collection_slot(
                    nana_ui_scene_ir::CONTEXT_MENU_IMAGES,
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
fn a_tag_hint_is_painted_over_its_pill() {
    use nana_ui_runtime::{
        ActionMenuItem, SearchDropdown, SearchDropdownOption, SemanticColorRole,
    };
    let fill = SemanticColorRole::BorderSoft;
    let (scene, _) = host_texture_pictures(|cx, document| {
        let column = cx
            .create_component(document, nana_ui_runtime::Stack::column(0.0))
            .unwrap();
        let item = cx
            .create_component(
                document,
                ActionMenuItem::new("Camera")
                    .hint("item tag")
                    .hint_fill(fill),
            )
            .unwrap();
        let dropdown = cx
            .create_component(
                document,
                SearchDropdown::new(None::<&str>)
                    .options([SearchDropdownOption::new("cam", "Camera")
                        .hint("row tag")
                        .hint_fill(fill)])
                    .opened(true),
            )
            .unwrap();
        cx.append_child(column, item).unwrap();
        cx.append_child(column, dropdown).unwrap();
    });
    let painted: Vec<_> = scene.primitives().collect();
    for tag in ["item tag", "row tag"] {
        let text = painted
            .iter()
            .position(|primitive| {
                matches!(&primitive.kind, ScenePrimitiveKind::Text { content, .. } if &**content == tag)
            })
            .expect("the tag's text");
        let (node, bounds) = (painted[text].node, painted[text].bounds);
        // The pill: the rounded quad of the same node around the text's
        // middle that is narrower than a row.
        let pill = painted
            .iter()
            .position(|primitive| {
                primitive.node == node
                    && matches!(primitive.kind, ScenePrimitiveKind::Quad { .. })
                    && primitive.bounds.x < bounds.x
                    && primitive.bounds.width < bounds.width * 2.0
                    && primitive.bounds.x + primitive.bounds.width > bounds.x + bounds.width
            })
            .expect("its pill");
        assert!(pill < text, "{tag}: the pill is painted under the text");
    }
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
        nana_ui_scene_ir::is_select_menu_slot(picture.id.slot),
        "drawn with the menu's rows"
    );
    assert!(picture.z_index >= 1_000);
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
        body_line_height: None,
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
        text: nana_ui_scene_ir::ComponentTextRegion {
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
            if let nana_ui_scene_ir::WidgetPaintOp::Text(text) = &tagged.op {
                let placed = styled_node_text(
                    tagged.slot,
                    text.clone(),
                    nana_ui_scene_ir::NodeTextAdopt::Always,
                    nana_ui_scene_ir::NodeTextClip::OnOverflow,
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
    let exact = scene
        .__exact_primitive_rect(text_prim.id)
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
        visible.contains(&nana_ui::scene::RenderOperation::Draw(text_prim.id)),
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
        !outside_self_clip.contains(&nana_ui::scene::RenderOperation::Draw(text_prim.id)),
        "scrolled glyphs translated outside stationary self-clip must be culled"
    );
    scene.__audit_retained_projection();
}

type QuadParts = (
    SceneRect,
    Option<nana_ui_core::PaintColor>,
    Option<nana_ui_core::PaintColor>,
    f32,
    nana_ui::scene::QuadSurfacePaint,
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

const TEST_RING: ContrastRing = ContrastRing {
    ring: [1.0, 1.0, 1.0, 1.0],
    edge: [0.0, 0.0, 0.0, 0.9],
};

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
            kind: MenuSurfaceKind::ContextMenu,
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
            kind: MenuSurfaceKind::Popover,
            trigger: None,
            trigger_icon: Some(nana_ui::Icons::Add),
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
            trigger_surface: Some(ComponentTriggerSurface {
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
        kind: MenuSurfaceKind::ContextMenu,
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
                hint_fill: None,
                disabled: false,
                checked: false,
                icon: Some(nana_ui::Icons::Add),
                image: None,
                accessible_name: None,
                mark: MenuItemMark::Command,
            },
            nana_ui_runtime::SelectOptionData {
                key: None,
                label: Arc::from("Rename"),
                content: None,
                hint: None,
                hint_fill: None,
                disabled: false,
                checked: false,
                icon: None,
                image: None,
                accessible_name: None,
                mark: MenuItemMark::Command,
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
                    content: nana_ui_scene_ir::TextValue::from("Add"),
                    color: Some([1.0, 1.0, 1.0, 1.0].into()),
                    font_size: 12.0,
                    font_weight: Some(500),
                },
                rich_content: None,
                hint: None,
                hint_fill: None,
                selected: false,
                checked: false,
                disabled: false,
                background: None,
                image: None,
                icon: Some((
                    nana_ui::Icons::Add,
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
                    content: nana_ui_scene_ir::TextValue::from("Rename"),
                    color: Some([1.0, 1.0, 1.0, 1.0].into()),
                    font_size: 12.0,
                    font_weight: Some(500),
                },
                rich_content: None,
                hint: None,
                hint_fill: None,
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
                    slot: nana_ui_runtime::scene_contract::widget_collection_slot(
                        nana_ui_runtime::scene_contract::CONTEXT_MENU_ICONS,
                        0
                    )
                })
                .unwrap()
                .kind
        ),
        Some(nana_ui::Icons::Add)
    );
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(3),
                slot: nana_ui_runtime::scene_contract::widget_collection_slot(
                    nana_ui_runtime::scene_contract::CONTEXT_MENU_LABELS,
                    0
                )
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text { .. }
    ));
    assert!(matches!(
        scene
            .primitive(PrimitiveId {
                node: id(3),
                slot: nana_ui_runtime::scene_contract::widget_collection_slot(
                    nana_ui_runtime::scene_contract::CONTEXT_MENU_LABELS,
                    1
                )
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text { .. }
    ));
    assert!(
        scene
            .primitive(PrimitiveId {
                node: id(3),
                slot: nana_ui_runtime::scene_contract::widget_collection_slot(
                    nana_ui_runtime::scene_contract::CONTEXT_MENU_ICONS,
                    1
                )
            })
            .is_none()
    );
}

fn default_range_geometry(bounds: LayoutBox, track_girth: f32) -> nana_ui_widgets::RangeGeometry {
    nana_ui_widgets::RangeGeometry {
        edges: [0.0, 0.0],
        paint: nana_ui_widgets::RangePaint::default(),
        caution: None,
        label: None,
        value: nana_ui_scene_ir::ComponentTextRegion {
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
    visual: &nana_ui_widgets::RangeVisual,
    geometry: &nana_ui_widgets::RangeGeometry,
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
    let mut checkbox_paint = nana_ui_scene_ir::WidgetPaintOutput {
        root_paint: nana_ui_scene_ir::RootSurfacePaint::CssOnly,
        ops: vec![nana_ui_scene_ir::WidgetTaggedOp::new(
            nana_ui_scene_ir::NODE_TEXT_SLOT,
            nana_ui_scene_ir::WidgetPaintOp::NodeText(nana_ui_scene_ir::WidgetNodeText::at(
                LayoutBox {
                    x: 24.0,
                    y: 0.0,
                    width: 76.0,
                    height: 80.0,
                },
            )),
        )],
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    checkbox_paint.push(
        3,
        nana_ui_scene_ir::WidgetPaintOp::Quad(nana_ui_scene_ir::WidgetQuad {
            rect: indicator_rect,
            fill: Some([0.2, 0.5, 0.9, 1.0].into()),
            border: Some(([0.1, 0.2, 0.3, 1.0].into(), 1.0)),
            ..Default::default()
        }),
    );
    checkbox_paint.push(
        4,
        nana_ui_scene_ir::WidgetPaintOp::Text(nana_ui_scene_ir::WidgetText {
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
            spans: nana_ui_scene_ir::WidgetTextSpans::None,
            preserve_lines: None,
            line_height: None,
            tabular_nums: false,
            ..Default::default()
        }),
    );
    checkbox.widget_paint = Some(Arc::new(checkbox_paint));
    style_mut(&mut checkbox).background = Some([0.2, 0.5, 0.9, 1.0]);
    style_mut(&mut checkbox).border_color = Some([0.1, 0.2, 0.3, 1.0]);

    let mut slider = node(2, None, &[]);
    let slider_visual = nana_ui_widgets::RangeVisual {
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
        reset: None,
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
    let visual = nana_ui_widgets::RangeVisual {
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
        reset: None,
    };
    let geometry = nana_ui_widgets::RangeGeometry {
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
        let visual = nana_ui_widgets::RangeVisual {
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
            reset: None,
        };
        let geometry = nana_ui_widgets::RangeGeometry {
            caution: Some(RangeCaution {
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
    let visual = nana_ui_widgets::RangeVisual {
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
        reset: None,
    };
    let geometry = nana_ui_widgets::RangeGeometry {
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
    let layout = nana_ui_widgets::XYPadLayout {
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
        domain: nana_ui_widgets::XYPadDomain::Rect,
        backdrop_paint: None,
        markers: Vec::new(),
    };
    let pad_source_style = NodeStyle {
        layout: Arc::clone(&pad.source_style.layout),
        ..NodeStyle::default()
    };
    pad.widget_paint = Some(Arc::new(
        layout.to_widget_paint(&pad.style, &pad_source_style),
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
        quad_parts(&scene, 1, 6).expect("the frame over the paint");
    assert_eq!((frame.width, frame.height), (200.0, 120.0));
    assert_eq!(frame_fill, None);
    assert_eq!(
        frame_color,
        Some(nana_ui_core::PaintColor::srgb([0.4, 0.4, 0.4, 1.0]))
    );
    assert_eq!(frame_width, 1.0);
    assert!(
        quad_parts(&scene, 1, 3).is_none() && quad_parts(&scene, 1, 4).is_none(),
        "no axes"
    );
    let (ring, ring_fill, ring_edge, _, _) = quad_parts(&scene, 1, 7).expect("ring");
    assert_eq!((ring.x, ring.y, ring.width), (93.0, 53.0, 14.0));
    assert_eq!(ring_fill, None);
    assert_eq!(
        ring_edge,
        Some(nana_ui_core::PaintColor::srgb(TEST_RING.edge))
    );
    assert!(quad_parts(&scene, 1, 8).is_some() && quad_parts(&scene, 1, 9).is_some());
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
        kind: MenuSurfaceKind::ActionMenu,
        trigger: None,
        trigger_icon: Some(nana_ui::Icons::Add),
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
        trigger_surface: Some(ComponentTriggerSurface {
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
            nana_ui::Icons::Add,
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
    assert_eq!(primitive_icon(&glyph.kind), Some(nana_ui::Icons::Add));
}

#[test]
fn a_focused_range_adds_a_thumb_focus_ring_and_keeps_the_rail_untouched() {
    let range = |focused: bool| {
        let mut range = node(1, None, &[]);
        range.focused = focused;
        let visual = nana_ui_widgets::RangeVisual {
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
            reset: None,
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
    let visual = nana_ui_widgets::RangeVisual {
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
        reset: None,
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
    let mut icon_paint = nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::REPLACES_FLOW_CONTENT,
        ..nana_ui_scene_ir::WidgetPaintOutput::with_node_text()
    };
    icon_paint.push(
        3,
        nana_ui_scene_ir::WidgetPaintOp::Icon(nana_ui_scene_ir::WidgetIcon {
            bounds: LayoutBox {
                x: 8.0,
                y: 8.0,
                width: 16.0,
                height: 16.0,
            },
            glyph: nana_ui_scene_ir::WidgetGlyph::Icon(nana_ui::Icons::Search),
            color: Some([0.1, 0.6, 0.9, 1.0].into()),
            align_to_adjacent_text: true,
        }),
    );
    icon.widget_paint = Some(Arc::new(icon_paint));
    style_mut(&mut icon).background = Some([0.2, 0.3, 0.4, 1.0]);
    style_mut(&mut icon).border_color = Some([0.4, 0.5, 0.6, 1.0]);
    style_mut(&mut icon).color = Some([0.9, 0.9, 0.9, 1.0]);

    let mut switch = node(2, None, &[]);
    let mut switch_paint = nana_ui_scene_ir::WidgetPaintOutput {
        root_surface: Some(nana_ui_scene_ir::WidgetRootSurface {
            border_color: Some(None),
            border_width: Some(0.0),
            ..Default::default()
        }),
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    switch_paint.push(
        2,
        nana_ui_scene_ir::WidgetPaintOp::Text(nana_ui_scene_ir::WidgetText {
            bounds: LayoutBox {
                x: 0.0,
                y: 8.0,
                width: 100.0,
                height: 18.0,
            },
            content: nana_ui_scene_ir::TextValue::from("Enabled"),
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
        }),
    );
    switch_paint.push(
        3,
        nana_ui_scene_ir::WidgetPaintOp::Text(nana_ui_scene_ir::WidgetText {
            bounds: LayoutBox {
                x: 0.0,
                y: 28.0,
                width: 150.0,
                height: 16.0,
            },
            content: nana_ui_scene_ir::TextValue::from("Starts with the workspace"),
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
        }),
    );
    switch_paint.push(
        4,
        nana_ui_scene_ir::WidgetPaintOp::Quad(nana_ui_scene_ir::WidgetQuad {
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
        }),
    );
    switch_paint.push(
        5,
        nana_ui_scene_ir::WidgetPaintOp::Quad(nana_ui_scene_ir::WidgetQuad {
            rect: LayoutBox {
                x: 187.0,
                y: 21.0,
                width: 10.0,
                height: 10.0,
            },
            fill: Some([1.0, 1.0, 1.0, 1.0].into()),
            corner_radius: [5.0; 4],
            ..Default::default()
        }),
    );
    switch_paint.push(
        7,
        nana_ui_scene_ir::WidgetPaintOp::Quad(nana_ui_scene_ir::WidgetQuad {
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
        }),
    );
    switch.widget_paint = Some(Arc::new(switch_paint));
    switch.layout.width = 200.0;
    switch.layout.height = 52.0;
    switch.focused = true;

    let mut range = node(3, None, &[]);
    let range_visual = nana_ui_widgets::RangeVisual {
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
        reset: None,
    };
    let range_geometry = nana_ui_widgets::RangeGeometry {
        edges: [0.0, 0.0],
        paint: nana_ui_widgets::RangePaint::default(),
        caution: None,
        label: Some(ComponentTextRegion {
            bounds: LayoutBox {
                x: 0.0,
                y: 11.0,
                width: 52.0,
                height: 18.0,
            },
            content: nana_ui_scene_ir::TextValue::from("Opacity"),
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
            content: nana_ui_scene_ir::TextValue::from("25"),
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
            content: nana_ui_scene_ir::TextValue::from("%"),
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
    let mut card_paint = nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::TITLE_TEXT,
        root_surface: Some(nana_ui_scene_ir::WidgetRootSurface {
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
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    };
    card_paint.push_tagged(styled_node_text(
        2,
        nana_ui_scene_ir::WidgetText {
            bounds: LayoutBox {
                x: 10.0,
                y: 8.0,
                width: 50.0,
                height: 18.0,
            },
            content: nana_ui_scene_ir::TextValue::from("Actions"),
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
    card_paint.push(
        3,
        nana_ui_scene_ir::WidgetPaintOp::Icon(nana_ui_scene_ir::WidgetIcon {
            bounds: LayoutBox {
                x: 68.0,
                y: 10.0,
                width: 14.0,
                height: 14.0,
            },
            glyph: nana_ui_scene_ir::WidgetGlyph::Spinner { phase: 4 },
            color: None,
            align_to_adjacent_text: false,
        }),
    );
    card.widget_paint = Some(Arc::new(card_paint));

    let mut list_item = node(5, None, &[]);
    list_item.text = Some(TextContent {
        value: "Project".into(),
    });
    list_item.widget_paint = Some(Arc::new(nana_ui_scene_ir::WidgetPaintOutput {
        role: nana_ui_scene_ir::VisualRole::TEXT_HOST,
        ops: vec![nana_ui_scene_ir::WidgetTaggedOp::new(
            nana_ui_scene_ir::NODE_TEXT_SLOT,
            nana_ui_scene_ir::WidgetPaintOp::NodeText(nana_ui_scene_ir::WidgetNodeText::at(
                LayoutBox {
                    x: 30.0,
                    y: 6.0,
                    width: 55.0,
                    height: 22.0,
                },
            )),
        )],
        ..nana_ui_scene_ir::WidgetPaintOutput::new()
    }));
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
    assert_eq!(primitive_icon(&icon.kind), Some(nana_ui::Icons::Search));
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
                slot: nana_ui_widgets::RANGE_VALUE_TEXT_SLOT,
            })
            .unwrap()
            .kind,
        ScenePrimitiveKind::Text {
            fallback: Some(ref fb),
            ..
        } if fb.horizontal_alignment == TextHorizontalAlignment::End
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
        ScenePrimitiveKind::Text {
            fallback: Some(ref fb),
            ..
        } if fb.ellipsis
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
fn command_palette_title_and_query_sort_above_surface_quads() {
    let mut palette = node(60, None, &[]);
    let text = |content: &'static str, y, height, size, weight| ComponentTextRegion {
        bounds: LayoutBox {
            x: 24.0,
            y,
            width: 360.0,
            height,
        },
        content: nana_ui_scene_ir::TextValue::from(content),
        color: Some([1.0; 4].into()),
        font_size: size,
        font_weight: weight,
    };
    let layout = nana_ui_widgets::CommandPaletteLayout {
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
            nana_ui_widgets::GraphCanvasLayout {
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
            nana_ui_widgets::GraphCanvasLayout {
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
