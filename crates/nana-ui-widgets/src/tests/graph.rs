use crate::graph_canvas::{CURVE_FLATNESS, graph_edge_stroke_color, sample_curve};
use crate::graph_model::cubic_point;
use crate::{
    GraphCanvas, GraphCanvasEvent, GraphEndpoint, GraphInteraction, GraphMinimap,
    GraphMinimapEvent, GraphModel, GraphNode, GraphPoint, GraphPort, GraphPortKind, GraphPortSide,
    GraphSelection, GraphSize, GraphViewport,
};
use nana_ui_core::SemanticPalette;
use nana_ui_input::{PointerPhase, PointerType};
use nana_ui_runtime::__framework::test_input::{Gesture, PointerFixture, TestInput};
use nana_ui_runtime::{AppContext, DocumentId, Entity, InputModifiers, LayoutBox, MutationQueue};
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

/// A canvas over an unconnected `source.out` (130, 60) and `target.in`
/// (250, 60), laid out at the window origin, and the events it emits.
#[cfg(feature = "graph-canvas")]
fn routed_graph_canvas(
    context: &mut AppContext,
    document: DocumentId,
) -> (Entity<GraphCanvas>, Arc<Mutex<Vec<GraphCanvasEvent>>>) {
    let node = |id: &str, x: f32, port: GraphPort| {
        GraphNode::new(
            id,
            id,
            GraphPoint::new(x, 20.0),
            GraphSize::new(120.0, 80.0),
        )
        .with_port(port)
    };
    let model = GraphModel::new(
        vec![
            node(
                "source",
                10.0,
                GraphPort::new("out", "Out", GraphPortKind::Output, GraphPortSide::Right),
            ),
            node(
                "target",
                250.0,
                GraphPort::new("in", "In", GraphPortKind::Input, GraphPortSide::Left),
            ),
        ],
        Vec::new(),
    )
    .expect("valid graph");
    let canvas = context
        .create_component(document, GraphCanvas::new("canvas", model))
        .unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&events);
    context
        .on(canvas, move |_canvas, event: &GraphCanvasEvent, _cx| {
            observed.lock().unwrap().push(event.clone());
        })
        .unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        canvas.stable_id(),
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 300.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.take_system_work();
    context.rebuild_hit_test(document);
    (canvas, events)
}

/// Routes one press, several moves and a final phase the way a host does.
#[cfg(feature = "graph-canvas")]
fn route_drag(
    context: &mut AppContext,
    document: DocumentId,
    points: &[(f32, f32)],
    last: PointerPhase,
) {
    let mut adapter = TestInput::default();
    let end = points.len() - 1;
    for (index, &(x, y)) in points.iter().enumerate() {
        let phase = match index {
            0 => PointerPhase::Down,
            _ if index == end => last,
            _ => PointerPhase::Move,
        };
        assert!(
            adapter
                .dispatch(context, document, &pointer(phase, x, y))
                .unwrap()
                .prevent_default,
            "{phase:?} at step {index} must reach the canvas"
        );
    }
}

#[test]
#[cfg(feature = "graph-canvas")]
fn routed_node_drag_follows_every_move_and_commits_on_release() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let (canvas, events) = routed_graph_canvas(&mut context, document);

    route_drag(
        &mut context,
        document,
        &[
            (70.0, 60.0),
            (75.0, 62.0),
            (85.0, 66.0),
            (100.0, 80.0),
            (100.0, 80.0),
        ],
        PointerPhase::Up,
    );

    let input = |x, y| GraphCanvasEvent::NodePositionInput {
        node: "source".into(),
        position: GraphPoint::new(x, y),
    };
    assert_eq!(
        *events.lock().unwrap(),
        [
            GraphCanvasEvent::SelectionChanged(Some(GraphSelection::Node("source".into()))),
            input(15.0, 22.0),
            input(25.0, 26.0),
            input(40.0, 40.0),
            GraphCanvasEvent::NodePositionChanged {
                node: "source".into(),
                position: GraphPoint::new(40.0, 40.0),
            },
        ]
    );
    assert_eq!(
        context
            .read(canvas, |canvas| canvas.interaction.clone())
            .unwrap(),
        GraphInteraction::None
    );
    assert!(context.world().pointer_capture(document, 1).is_none());
}

#[test]
#[cfg(feature = "graph-canvas")]
fn routed_port_drag_connects_after_several_moves() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let (_canvas, events) = routed_graph_canvas(&mut context, document);

    route_drag(
        &mut context,
        document,
        &[
            (130.0, 60.0),
            (150.0, 70.0),
            (200.0, 70.0),
            (250.0, 60.0),
            (250.0, 60.0),
        ],
        PointerPhase::Up,
    );

    assert_eq!(
        events.lock().unwrap().last(),
        Some(&GraphCanvasEvent::ConnectionRequested {
            source: GraphEndpoint::new("source", "out"),
            target: GraphEndpoint::new("target", "in"),
        })
    );
    assert!(context.world().pointer_capture(document, 1).is_none());
}

#[test]
#[cfg(feature = "graph-canvas")]
fn routed_pan_cancel_restores_the_viewport_after_several_moves() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let (canvas, events) = routed_graph_canvas(&mut context, document);

    route_drag(
        &mut context,
        document,
        &[
            (190.0, 200.0),
            (200.0, 205.0),
            (220.0, 215.0),
            (220.0, 215.0),
        ],
        PointerPhase::Cancel,
    );

    let panned =
        |x, y| GraphCanvasEvent::ViewportInput(GraphViewport::new(GraphPoint::new(x, y), 1.0));
    assert_eq!(
        *events.lock().unwrap(),
        [
            GraphCanvasEvent::SelectionChanged(None),
            panned(10.0, 5.0),
            panned(30.0, 15.0),
        ]
    );
    assert_eq!(
        context.read(canvas, |canvas| canvas.viewport).unwrap(),
        GraphViewport::default()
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
