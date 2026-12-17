//! Host text measurement and font registration forwarding to `nana-ui-headless`.

pub use nana_ui_headless::nana_text::*;

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_runtime::{TextContent, TextShapeConstraints, TextShaper, TextShaping};
    use std::sync::Mutex;

    static FONT_TESTS: Mutex<()> = Mutex::new(());

    #[test]
    #[cfg(feature = "bundled-fonts")]
    fn breadcrumb_segments_fit_wide_center_and_ellipsis_in_narrow_center() {
        let _font_test = FONT_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        for center_width in [440.0, 90.0] {
            let mut context = nana_ui_runtime::AppContext::new();
            let document = nana_ui_runtime::DocumentId::new(1).unwrap();
            let breadcrumb = context
                .create_component(document, nana_ui_widgets::Breadcrumb::new())
                .unwrap();
            nana_ui_widgets::Breadcrumb::set_items(
                &mut context,
                breadcrumb,
                vec![
                    nana_ui_widgets::BreadcrumbItem::new("未命名 1")
                        .tone(nana_ui_widgets::BreadcrumbTone::Parent),
                    nana_ui_widgets::BreadcrumbItem::new("shade")
                        .tone(nana_ui_widgets::BreadcrumbTone::Current)
                        .interactive(true),
                ],
            )
            .unwrap();
            let bar = context
                .create_component(
                    document,
                    nana_ui_shell::AppTitleBar::new("Nana")
                        .center(breadcrumb.stable_id())
                        .center_width(center_width),
                )
                .unwrap();
            nana_ui_shell::AppTitleBar::assemble(&mut context, bar).unwrap();

            let mut shaper = NanaTextShaper::default();
            let order = context.world().document_order(document);
            context.shape_text(&order, &mut shaper).unwrap();
            context
                .layout_document(document, nana_ui_runtime::LayoutViewport::new(800.0, 400.0))
                .unwrap();
            let reshaped = context
                .shape_text_for_layout(document, &mut shaper)
                .unwrap();
            if reshaped {
                context
                    .layout_document(document, nana_ui_runtime::LayoutViewport::new(800.0, 400.0))
                    .unwrap();
            }

            let segments = context
                .read(breadcrumb, |bar| bar.segment_nodes().to_vec())
                .unwrap();
            assert_eq!(segments.len(), 2);
            let mut truncated = false;
            for segment in segments {
                let label = context
                    .world()
                    .text(segment)
                    .expect("segment text")
                    .to_owned();
                let style = context
                    .world()
                    .computed_style(segment)
                    .expect("segment style")
                    .clone();
                let metrics = context
                    .world()
                    .text_metrics(segment)
                    .expect("segment metrics");
                let natural = shaper.shape(
                    segment,
                    &TextContent {
                        value: label.clone().into(),
                    },
                    &style,
                    TextShapeConstraints {
                        wrap: false,
                        shaping: TextShaping::Advanced,
                        ..TextShapeConstraints::default()
                    },
                );
                let bounds = context.world().layout_box(segment).expect("segment layout");
                if center_width == 440.0 {
                    assert!(
                        (metrics.width - natural.width).abs() < 0.5,
                        "short breadcrumb {label:?} must keep natural width: metrics={} natural={}",
                        metrics.width,
                        natural.width
                    );
                } else {
                    assert!(
                        (metrics.width - natural.width).abs() < 0.5,
                        "narrow segment {label:?} must still ask for its whole line: metrics={} natural={}",
                        metrics.width,
                        natural.width
                    );
                    let (_, painted) = context
                        .world()
                        .text_layout(segment)
                        .expect("segment retains its layout");
                    assert!(
                        painted.bounds.width <= bounds.width + 0.5,
                        "narrow segment {label:?} must paint inside its box: painted={} box={}",
                        painted.bounds.width,
                        bounds.width
                    );
                    truncated |= painted
                        .overflow
                        .contains(nana_text::OverflowFlags::ELLIPSIZED)
                        && painted.bounds.width + 0.5 < natural.width;
                }
            }
            if center_width < 440.0 {
                assert!(
                    truncated,
                    "narrow breadcrumb center must shrink overflowing text"
                );
            }
        }
    }
}
