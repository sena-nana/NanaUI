use crate::graph_canvas::{CURVE_FLATNESS, graph_edge_stroke_color, sample_curve};
use crate::graph_model::cubic_point;
use crate::{
    GraphMinimap, GraphMinimapEvent, GraphModel, GraphNode, GraphPoint, GraphSize, GraphViewport,
};
use nana_ui_core::SemanticPalette;
use nana_ui_input::{PointerPhase, PointerType};
use nana_ui_runtime::__framework::test_input::{Gesture, PointerFixture, TestInput};
use nana_ui_runtime::{DocumentId, InputModifiers, LayoutBox, MutationQueue};
use std::sync::{Arc, Mutex};

fn pointer(phase: PointerPhase, x: f32, y: f32) -> Gesture {
    pointer_with(phase, x, y, false)
}

fn pointer_with(phase: PointerPhase, x: f32, y: f32, activation_click: bool) -> Gesture {
    Gesture::from(PointerFixture {
        phase,
        pointer_id: 1,
        pointer_type: PointerType::Mouse,
        x,
        y,
        screen_x: x,
        screen_y: y,
        button: 0,
        buttons: u16::from(phase == PointerPhase::Down),
        pressure: 0.0,
        tangential_pressure: 0.0,
        tilt_x: 0,
        tilt_y: 0,
        twist: 0,
        is_primary: true,
        activation_click,
        modifiers: InputModifiers::default(),
    })
}

#[test]
#[cfg(feature = "graph-canvas")]
fn pointer_drag_on_a_graph_minimap_requests_viewport_navigation() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let model = GraphModel::new(
        vec![GraphNode::new(
            "node",
            "Node",
            GraphPoint::ZERO,
            GraphSize::new(200.0, 100.0),
        )],
        Vec::new(),
    )
    .expect("valid graph");
    let minimap = context
        .create_component(
            document,
            GraphMinimap::new(model).canvas_size(GraphSize::new(400.0, 200.0)),
        )
        .unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&events);
    context
        .on(minimap, move |_minimap, event: &GraphMinimapEvent, _cx| {
            observed.lock().unwrap().push(event.clone());
        })
        .unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        minimap.stable_id(),
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 50.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.take_system_work();
    context.rebuild_hit_test(document);

    let mut adapter = TestInput::default();
    for (phase, x, y) in [
        (PointerPhase::Down, 50.0, 25.0),
        (PointerPhase::Move, 60.0, 30.0),
        (PointerPhase::Up, 60.0, 30.0),
    ] {
        assert!(
            adapter
                .dispatch(&mut context, document, &pointer(phase, x, y))
                .unwrap()
                .prevent_default
        );
    }
    assert_eq!(
        *events.lock().unwrap(),
        [
            GraphMinimapEvent::ViewportRequested(GraphViewport::new(
                GraphPoint::new(100.0, 50.0),
                1.0
            )),
            GraphMinimapEvent::ViewportRequested(GraphViewport::new(
                GraphPoint::new(80.0, 40.0),
                1.0
            )),
        ]
    );
    assert!(context.world().pointer_capture(document, 1).is_none());
}

#[test]
#[cfg(feature = "graph-canvas")]
fn diagonal_stroke_segments_overlap_so_curves_do_not_break() {
    let bounds = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 120.0,
    };
    let curve = [
        GraphPoint::new(10.0, 40.0),
        GraphPoint::new(80.0, 40.0),
        GraphPoint::new(120.0, 80.0),
        GraphPoint::new(190.0, 80.0),
    ];
    let points = sample_curve(bounds, curve);
    assert_curve_connected_and_flat(bounds, curve, &points);
}

#[test]
#[cfg(feature = "graph-canvas")]
fn long_zoomed_curves_keep_segment_spacing() {
    let bounds = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 4000.0,
        height: 800.0,
    };
    let curve = [
        GraphPoint::new(0.0, 40.0),
        GraphPoint::new(800.0, 40.0),
        GraphPoint::new(1600.0, 760.0),
        GraphPoint::new(2400.0, 760.0),
    ];
    let points = sample_curve(bounds, curve);
    assert_curve_connected_and_flat(bounds, curve, &points);
    let max_chord = max_polyline_chord(&points);
    assert!(
        max_chord > 8.0,
        "flat pieces may be longer than 8px, max chord {max_chord}"
    );
    assert!(
        points.len() < 96,
        "flatness-only flattening must not explode instances, got {}",
        points.len()
    );

    let straight = [
        GraphPoint::new(0.0, 40.0),
        GraphPoint::new(800.0, 40.0),
        GraphPoint::new(1600.0, 40.5),
        GraphPoint::new(2400.0, 40.0),
    ];
    let straight_points = sample_curve(bounds, straight);
    assert_curve_connected_and_flat(bounds, straight, &straight_points);
    assert!(
        straight_points.len() < 8,
        "a long nearly-straight cubic should stay a handful of capsules, got {}",
        straight_points.len()
    );
    assert!(max_polyline_chord(&straight_points) > 8.0);
}

#[cfg(feature = "graph-canvas")]
fn assert_curve_connected_and_flat(bounds: LayoutBox, curve: [GraphPoint; 4], points: &[[f32; 2]]) {
    assert!(points.len() > 1);
    let origin = [bounds.x, bounds.y];
    let start = [origin[0] + curve[0].x, origin[1] + curve[0].y];
    let end = [origin[0] + curve[3].x, origin[1] + curve[3].y];
    assert_eq!(points[0], start);
    let last = *points.last().expect("polyline");
    assert!((last[0] - end[0]).abs() < 1e-3 && (last[1] - end[1]).abs() < 1e-3);
    assert!(points.windows(2).all(|pair| {
        let chord = (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
        chord.is_finite() && chord > 0.0
    }));
    for index in 0..=64 {
        let sample = cubic_point(curve, index as f32 / 64.0);
        let point = [origin[0] + sample.x, origin[1] + sample.y];
        let distance = points
            .windows(2)
            .map(|pair| distance_to_segment(point, pair[0], pair[1]))
            .fold(f32::INFINITY, f32::min);
        assert!(
            distance <= CURVE_FLATNESS + 0.05,
            "cubic sample t={} is {distance}px off the polyline",
            index as f32 / 64.0
        );
    }
}

#[cfg(feature = "graph-canvas")]
fn max_polyline_chord(points: &[[f32; 2]]) -> f32 {
    points
        .windows(2)
        .map(|pair| (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]))
        .fold(0.0_f32, f32::max)
}

#[cfg(feature = "graph-canvas")]
fn distance_to_segment(point: [f32; 2], start: [f32; 2], end: [f32; 2]) -> f32 {
    let abx = end[0] - start[0];
    let aby = end[1] - start[1];
    let length_sq = abx * abx + aby * aby;
    if length_sq <= f32::EPSILON {
        return (point[0] - start[0]).hypot(point[1] - start[1]);
    }
    let t = ((point[0] - start[0]) * abx + (point[1] - start[1]) * aby) / length_sq;
    let t = t.clamp(0.0, 1.0);
    (point[0] - (start[0] + abx * t)).hypot(point[1] - (start[1] + aby * t))
}

#[test]
#[cfg(feature = "graph-canvas")]
fn hovered_graph_edge_uses_muted_gray_instead_of_accent() {
    let paint = |hovered, selected| crate::GraphEdgePaint {
        selected,
        hovered,
        ..crate::GraphEdgePaint::default()
    };
    let dark = SemanticPalette::dark();
    assert_eq!(
        graph_edge_stroke_color(&dark, &paint(true, false)),
        dark.muted.as_rgba_array()
    );
    assert_ne!(
        graph_edge_stroke_color(&dark, &paint(true, false)),
        dark.accent.as_rgba_array()
    );
    assert_eq!(
        graph_edge_stroke_color(&dark, &paint(false, true)),
        dark.text.as_rgba_array()
    );
    let light = SemanticPalette::light();
    assert_eq!(
        graph_edge_stroke_color(&light, &paint(true, false)),
        light.muted.as_rgba_array()
    );
    assert_ne!(
        graph_edge_stroke_color(&light, &paint(true, false)),
        light.accent.as_rgba_array()
    );
}
