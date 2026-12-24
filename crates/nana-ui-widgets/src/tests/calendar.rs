use crate::{CalendarHeatmap, CalendarHeatmapDatum};
use nana_ui_input::{PointerPhase, PointerType};
use nana_ui_runtime::__framework::test_input::{Gesture, PointerFixture, TestInput};
use nana_ui_runtime::{
    DocumentId, InputModifiers, LayoutBox, MutationQueue, NodeKind, StableNodeId, UiWorld,
};
use std::sync::Arc;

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
#[cfg(feature = "calendar")]
fn pointer_on_calendar_heatmap_sets_active_cell() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let heatmap = context
        .create_component(
            document,
            CalendarHeatmap::new([
                CalendarHeatmapDatum::<()>::new("2026-06-01", 2.0),
                CalendarHeatmapDatum::<()>::new("2026-06-03", 8.0),
            ]),
        )
        .unwrap();
    let model = context.read(heatmap, CalendarHeatmap::model).unwrap();
    let cell = model
        .cells
        .iter()
        .find(|cell| cell.date == "2026-06-03")
        .expect("June 3");
    context
        .commit_mutations({
            let mut mutations = MutationQueue::new();
            mutations.write_layout(
                heatmap.stable_id(),
                LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: model.width,
                    height: model.height,
                },
            );
            mutations
        })
        .unwrap();
    context.rebuild_hit_test(document);

    assert!(
        TestInput::default()
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Move, cell.x + 1.0, cell.y + 1.0)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        context.read(heatmap, |calendar| calendar.active).unwrap(),
        Some(
            model
                .cells
                .iter()
                .position(|item| item.date == "2026-06-03")
                .expect("index")
        )
    );
    assert!(
        TestInput::default()
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Move, 400.0, 400.0)
            )
            .unwrap()
            .prevent_default
    );
    assert!(
        context
            .read(heatmap, |calendar| calendar.active)
            .unwrap()
            .is_none()
    );
}

fn node(value: u64) -> StableNodeId {
    StableNodeId::new(value).unwrap()
}

fn document(value: u64) -> DocumentId {
    DocumentId::new(value).unwrap()
}

#[test]
#[cfg(feature = "calendar")]
fn new_widget_visuals_derive_scene_geometry() {
    let mut world = UiWorld::new();
    let mut queue = MutationQueue::new();
    queue.create(
        node(1),
        document(1),
        NodeKind::Element {
            tag: "calendar-heatmap".into(),
        },
    );
    queue.write_layout(
        node(1),
        LayoutBox {
            x: 10.0,
            y: 20.0,
            width: 200.0,
            height: 120.0,
        },
    );
    queue.set_widget_visual(
        node(1),
        Some(crate::CalendarHeatmapVisual {
            cells: Arc::from([
                crate::CalendarHeatmapCellPaint {
                    x: 42.0,
                    y: 14.0,
                    level: 0,
                },
                crate::CalendarHeatmapCellPaint {
                    x: 42.0,
                    y: 28.0,
                    level: 4,
                },
            ]),
            month_labels: Arc::from([crate::CalendarHeatmapLabelPaint {
                text: Arc::from("6月"),
                x: 47.5,
                y: 0.0,
            }]),
            day_labels: Arc::from([crate::CalendarHeatmapLabelPaint {
                text: Arc::from("周一"),
                x: 0.0,
                y: 24.0,
            }]),
            cell_size: crate::CalendarHeatmap::<()>::CELL_SIZE,
            cell_radius: crate::CalendarHeatmap::<()>::CELL_RADIUS,
            max_level: 4,
            active: Some(1),
            active_title: Some(Arc::from("2026-06-03: 8")),
        }),
    );
    world.commit(queue).unwrap();

    let crate::CalendarHeatmapLayout {
        cells,
        labels,
        hover,
    } = CalendarHeatmap::layout(&world, node(1)).expect("calendar layout");
    assert_eq!(cells.len(), 2);
    assert_eq!(
        cells[0].0,
        LayoutBox {
            x: 52.0,
            y: 34.0,
            width: 11.0,
            height: 11.0,
        }
    );
    assert_eq!(
        cells[1].0,
        LayoutBox {
            x: 52.0,
            y: 48.0,
            width: 11.0,
            height: 11.0,
        }
    );
    assert_ne!(
        cells[0].1, cells[1].1,
        "active cell uses a stronger fill than the idle cell"
    );
    assert_eq!(labels.len(), 2);
    assert_eq!(labels[0].content.as_ref(), "6月");
    assert_eq!(labels[0].bounds.y, 20.0);
    assert!(
        (labels[0].bounds.x + labels[0].bounds.width * 0.5 - 57.5).abs() < 0.01,
        "month labels stay centered on the first week cell"
    );
    assert!(
        labels[0].bounds.width >= 10.0 + 10.0 * 0.62,
        "month CJK must not use the Latin 0.62em estimate"
    );
    assert_eq!(labels[1].bounds.x, 10.0);
    assert_eq!(labels[1].content.as_ref(), "周一");
    assert!(
        labels[1].bounds.width >= 22.0,
        "weekday CJK must keep a full-em box so 周一 is not clipped"
    );
    let hover = hover.expect("active cell paints hover chrome");
    assert_eq!(hover.title.content.as_ref(), "2026-06-03: 8");
    assert!(hover.tooltip.width < 176.0);
}
