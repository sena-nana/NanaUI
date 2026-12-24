use crate::ColorField;
use nana_ui_runtime::{AppContext, Button, DocumentId};
use std::time::Duration;

fn tick(cx: &mut AppContext, ms: u64) {
    cx.advance_animations(Duration::from_millis(ms));
    let work = cx.take_system_work();
    cx.resolve_styles(&work.style).unwrap();
}

/// A range paints its own fill and thumb and keeps the root quad off. Its
/// hover fade reaches those through the computed style; it must not
/// become CSS surface paint, which would cover the whole slider in the
/// accent for the length of the fade. A button's root quad still fades.
#[test]
fn hover_fade_paints_no_root_surface_under_a_widget_that_owns_it() {
    let mut cx = crate::tests::context();
    let doc = DocumentId::new(1).unwrap();
    let root = cx
        .create_component(doc, nana_ui_runtime::Stack::column(0.0))
        .unwrap();
    let range = cx
        .create_component(doc, crate::RangeField::new(50.0, 0.0, 100.0, 1.0))
        .unwrap();
    let button = cx.create_component(doc, Button::new("Hover")).unwrap();
    cx.append_child(root, range).unwrap();
    cx.append_child(root, button).unwrap();
    cx.layout_document(doc, nana_ui_runtime::LayoutViewport::new(300.0, 120.0))
        .unwrap();
    tick(&mut cx, 0);
    let thumb_fill = |cx: &AppContext| {
        let node = cx.world().extract_nodes(&[range.stable_id()]).remove(0);
        let paint = node.widget_paint.expect("range paints itself");
        assert_eq!(
            paint.root_paint,
            nana_ui_runtime::scene_contract::RootSurfacePaint::CssOnly
        );
        let fill = paint
            .ops
            .iter()
            .rev()
            .find_map(|op| match &op.op {
                nana_ui_runtime::scene_contract::WidgetPaintOp::Quad(quad) => quad.fill,
                _ => None,
            })
            .expect("thumb fill");
        (node.source_style.layout.has_surface_paint(), fill)
    };
    let (_, idle_fill) = thumb_fill(&cx);
    for (pointer, id) in [(1, range.stable_id()), (2, button.stable_id())] {
        cx.set_pointer_hover_at(doc, pointer, Some(id), Duration::ZERO)
            .unwrap();
    }
    tick(&mut cx, 0);
    tick(&mut cx, 60);
    for id in [range.stable_id(), button.stable_id()] {
        assert!(
            nana_ui_runtime::__framework::test_state::has_active_hover_track(cx.world(), id),
            "mid-fade"
        );
    }
    let (surface, fading_fill) = thumb_fill(&cx);
    assert!(!surface, "the fade lays no surface over the range's box");
    assert_ne!(fading_fill, idle_fill, "the thumb still fades");

    let button_node = cx.world().extract_nodes(&[button.stable_id()]).remove(0);
    assert!(
        button_node
            .source_style
            .layout
            .paint_colors
            .background
            .is_some(),
        "a root quad that is painted still fades"
    );
}

/// The colour picker's hue slider is a range over a spectrum track. Its
/// hover fade must not cover the strip in the accent either.
#[test]
fn hue_slider_hover_fade_paints_no_root_surface() {
    let mut cx = crate::tests::context();
    let doc = DocumentId::new(1).unwrap();
    let root = cx
        .create_component(
            doc,
            nana_ui_runtime::Stack::column(0.0).width(nana_ui_core::LengthSpec::Px(280.0)),
        )
        .unwrap();
    let field = cx
        .create_component(
            doc,
            crate::ColorField::new([0.2, 0.4, 0.8, 1.0]).inline(true),
        )
        .unwrap();
    cx.append_child(root, field).unwrap();
    assert!(ColorField::assemble(&mut cx, field).unwrap());
    cx.layout_document(doc, nana_ui_runtime::LayoutViewport::new(400.0, 600.0))
        .unwrap();
    let hue = cx
        .read(field, |f| f.hue_slider)
        .unwrap()
        .expect("hue slider");
    tick(&mut cx, 0);
    let surface = |cx: &AppContext| {
        let node = cx.world().extract_nodes(&[hue]).remove(0);
        assert_eq!(
            node.widget_paint.expect("range paints itself").root_paint,
            nana_ui_runtime::scene_contract::RootSurfacePaint::CssOnly
        );
        (
            node.source_style.layout.has_surface_paint(),
            node.source_style.layout.paint_colors.background,
        )
    };
    assert!(!surface(&cx).0, "idle");
    cx.set_pointer_hover_at(doc, 1, Some(hue), Duration::ZERO)
        .unwrap();
    for ms in [0, 16, 60, 120] {
        tick(&mut cx, ms);
        let (has, bg) = surface(&cx);
        assert!(!has, "no surface at +{ms}ms: {bg:?}");
    }
}
