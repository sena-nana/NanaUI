use nana_ui_core::{SemanticColor, SemanticColorRole, TypographyPatch};
use nana_ui_runtime::{AppContext, DocumentId, LengthSpec, StableNodeId, ThemePatch};
use std::sync::Arc;

const ORANGE: SemanticColor = SemanticColor::rgb8(230, 120, 20);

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

fn patched_stack(patch: nana_ui_core::ThemePatch) -> nana_ui_runtime::Stack {
    nana_ui_runtime::Stack::column(0.0).style(nana_ui_runtime::NodeStyle {
        theme_patch: Some(Arc::new(patch)),
        ..Default::default()
    })
}

#[cfg(feature = "charts")]
#[test]
fn scoped_chart_and_chart_tooltip_reflect_theme_scope_tokens() {
    use nana_ui_charts::hit::{TooltipContent, TooltipRow};
    use nana_ui_charts::{Axis, ChartOption, LineSeries};

    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();

    let mut chart_style = nana_ui_runtime::NodeStyle::default();
    let layout_mut = Arc::make_mut(&mut chart_style.layout);
    layout_mut.width = Some(LengthSpec::Px(260.0));
    layout_mut.height = Some(LengthSpec::Px(160.0));

    let option = ChartOption::new()
        .x_axis(Axis::category(["Mon", "Tue"]))
        .y_axis(Axis::value())
        .series(LineSeries::new("v", [1.0, 3.0]));

    let scope = context
        .create_component(
            document,
            patched_stack(
                ThemePatch::default()
                    .with_color(SemanticColorRole::Text, ORANGE)
                    .with_color(SemanticColorRole::Muted, ORANGE)
                    .with_typography_patch(TypographyPatch {
                        regular: Some(500),
                        medium: Some(650),
                        ..Default::default()
                    }),
            ),
        )
        .unwrap();

    let scoped_chart = context
        .create_component(
            document,
            crate::Chart::new(option.clone()).style(chart_style.clone()),
        )
        .unwrap();
    let root_chart = context
        .create_component(document, crate::Chart::new(option).style(chart_style))
        .unwrap();

    let tip_content = Arc::new(TooltipContent {
        title: "Sample".into(),
        rows: vec![TooltipRow {
            color: Some([0.2, 0.6, 0.9, 1.0]),
            name: "Series".into(),
            value: "3.0".into(),
        }],
    });
    let scoped_tip = context
        .create_component(document, crate::ChartTooltip::new(tip_content.clone()))
        .unwrap();
    let root_tip = context
        .create_component(document, crate::ChartTooltip::new(tip_content))
        .unwrap();

    context.append_child(scope, scoped_chart).unwrap();
    context.append_child(scope, scoped_tip).unwrap();

    layout(&mut context, document);

    let first_text_color_and_weight = |id: StableNodeId| {
        let extracted = context.world().extract_nodes(&[id]);
        let paint = extracted[0].widget_paint.as_deref().unwrap();
        paint
            .ops
            .iter()
            .find_map(|tagged| match &tagged.op {
                nana_ui_runtime::scene_contract::WidgetPaintOp::Text(t) => {
                    Some((t.color, t.font_weight))
                }
                _ => None,
            })
            .expect("expected text paint op")
    };

    let (scoped_chart_color, _) = first_text_color_and_weight(scoped_chart.stable_id());
    let (root_chart_color, _) = first_text_color_and_weight(root_chart.stable_id());
    assert_eq!(
        scoped_chart_color,
        Some(ORANGE.as_rgba_array().into()),
        "scoped chart axis text reads ThemeScope's overridden Text role"
    );
    assert_ne!(scoped_chart_color, root_chart_color);

    let (scoped_tip_color, scoped_tip_weight) = first_text_color_and_weight(scoped_tip.stable_id());
    let (root_tip_color, root_tip_weight) = first_text_color_and_weight(root_tip.stable_id());
    assert_eq!(scoped_tip_color, Some(ORANGE.as_rgba_array().into()));
    assert_eq!(scoped_tip_weight, Some(650));
    assert_ne!(scoped_tip_color, root_tip_color);
    assert_ne!(scoped_tip_weight, root_tip_weight);
}
