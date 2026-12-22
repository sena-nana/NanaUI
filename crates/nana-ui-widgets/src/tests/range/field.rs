use crate::{RangeField, RangeMarker};
use nana_ui_runtime::{
    AccessibilityAction, AccessibilityActionRequest, AppContext, DocumentId, Entity, LengthSpec,
    MutationQueue, NodeStyle, RangeAdjustment, RangeChanged, RangeDragging, RangeInput,
};
use std::sync::{Arc, Mutex};

struct Increment(usize);

#[test]
fn range_accessibility_set_value_uses_quantized_typed_action() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let range = context
        .create_component(
            document,
            RangeField::new(0.25, 0.0, 1.0, 0.25)
                .label("Opacity")
                .unit("%"),
        )
        .unwrap();
    let values = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&values);
    context
        .on(range, move |_range, event: &RangeChanged, _cx| {
            observed.lock().unwrap().push(event.value);
        })
        .unwrap();

    assert!(
        context
            .apply_accessibility_action(
                document,
                AccessibilityActionRequest {
                    target: range.stable_id(),
                    action: AccessibilityAction::SetValue("0.62".into()),
                },
            )
            .unwrap()
    );
    assert_eq!(*values.lock().unwrap(), vec![0.5]);
    let node = context.world().project_accessibility(document).remove(0);
    assert_eq!(node.numeric_minimum, Some(0.0));
    assert_eq!(node.numeric_maximum, Some(1.0));
    assert_eq!(node.numeric_step, Some(0.25));
    assert_eq!(node.numeric_value, Some(0.5));
}

#[test]
fn accessibility_step_actions_move_a_range_by_one_step() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let range = context
        .create_component(document, RangeField::new(0.5, 0.0, 1.0, 0.25))
        .unwrap();
    let action = |context: &mut AppContext, action| {
        context
            .apply_accessibility_action(
                document,
                AccessibilityActionRequest {
                    target: range.stable_id(),
                    action,
                },
            )
            .unwrap()
    };
    assert!(action(&mut context, AccessibilityAction::Increment));
    assert_eq!(context.read(range, |range| range.value).unwrap(), 0.75);
    assert!(action(&mut context, AccessibilityAction::Decrement));
    assert_eq!(context.read(range, |range| range.value).unwrap(), 0.5);
}

#[test]
fn failed_component_projection_keeps_typed_state_and_world_unchanged() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let slider = context
        .create_component(document, RangeField::new(25.0, 0.0, 100.0, 1.0))
        .unwrap();
    let generation = context.world().generation();
    let visual = context.world().widget_visual(slider.stable_id());

    assert!(
        context
            .update_component(slider, |slider, _cx| slider.value = f64::NAN)
            .is_err()
    );
    assert_eq!(context.read(slider, |slider| slider.value).unwrap(), 25.0);
    assert_eq!(context.world().generation(), generation);
    assert_eq!(context.world().widget_visual(slider.stable_id()), visual);
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum RangeEvent {
    Input(f64),
    Changed(f64),
}

fn record_range_events(
    context: &mut AppContext,
    range: Entity<RangeField>,
) -> Arc<Mutex<Vec<RangeEvent>>> {
    let events = Arc::new(Mutex::new(Vec::new()));
    let input = Arc::clone(&events);
    context
        .on(range, move |_, event: &RangeInput, _| {
            input.lock().unwrap().push(RangeEvent::Input(event.value));
        })
        .unwrap();
    let changed = Arc::clone(&events);
    context
        .on(range, move |_, event: &RangeChanged, _| {
            changed
                .lock()
                .unwrap()
                .push(RangeEvent::Changed(event.value));
        })
        .unwrap();
    events
}

fn laid_out_range(
    context: &mut AppContext,
    document: DocumentId,
) -> (Entity<RangeField>, f32, f32) {
    let range = context
        .create_component(document, RangeField::new(0.0, 0.0, 100.0, 1.0))
        .unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        range.stable_id(),
        nana_ui_runtime::LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 32.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    let track = RangeField::geometry(context.world(), range.stable_id())
        .expect("range geometry must expose the interaction axis")
        .track;
    (range, track.x, track.width)
}

#[test]
fn a_range_drag_previews_with_input_and_commits_once_on_release() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let (range, x, width) = laid_out_range(&mut context, document);
    let events = record_range_events(&mut context, range);

    RangeField::begin_drag(
        &mut context,
        document,
        7,
        range.stable_id(),
        x + width * 0.25,
    )
    .unwrap();
    RangeField::update_drag(&mut context, document, 7, x + width * 0.5).unwrap();
    assert_eq!(
        *events.lock().unwrap(),
        vec![RangeEvent::Input(25.0), RangeEvent::Input(50.0)],
        "a drag in flight only previews"
    );
    assert!(RangeField::end_drag(&mut context, document, 7, false).unwrap());
    assert_eq!(
        events.lock().unwrap().last(),
        Some(&RangeEvent::Changed(50.0)),
        "release commits the dragged value once"
    );
    assert_eq!(context.world().pointer_capture(document, 7), None);

    events.lock().unwrap().clear();
    RangeField::begin_drag(
        &mut context,
        document,
        8,
        range.stable_id(),
        x + width * 0.5,
    )
    .unwrap();
    assert!(RangeField::end_drag(&mut context, document, 8, false).unwrap());
    assert!(
        events.lock().unwrap().is_empty(),
        "a press that does not move the value commits nothing"
    );
}

/// A field parked mid-drag loses its capture without a release: the drag
/// still ends, as a cancel, so whoever paused on it hears it end.
#[test]
fn a_range_drag_ends_when_its_field_is_parked_mid_drag() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let (range, x, width) = laid_out_range(&mut context, document);
    let events = record_range_events(&mut context, range);
    let dragging = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&dragging);
    context
        .on(range, move |_, event: &RangeDragging, _| {
            seen.lock().unwrap().push(event.dragging);
        })
        .unwrap();
    RangeField::begin_drag(
        &mut context,
        document,
        7,
        range.stable_id(),
        x + width * 0.5,
    )
    .unwrap();
    let mut park = MutationQueue::new();
    park.park_subtree(range.stable_id());
    context.commit_mutations(park).unwrap();
    assert_eq!(*dragging.lock().unwrap(), vec![true, false]);
    assert!(
        context
            .read(range, |range| range.dragging.is_none())
            .unwrap()
    );
    assert_eq!(
        events.lock().unwrap().last(),
        Some(&RangeEvent::Input(0.0)),
        "the drag is cancelled back to where it started"
    );
}

#[test]
fn a_press_near_a_range_marker_lands_on_that_marker() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let (range, x, width) = laid_out_range(&mut context, document);
    context
        .update_component(range, |range, _| {
            range.markers = Arc::from([RangeMarker::new(40.0, "章节")]);
        })
        .unwrap();
    // A press 5px left of the marker snaps to it, whatever the track width.
    let marker_x = x + width * 0.4;
    RangeField::begin_drag(&mut context, document, 7, range.stable_id(), marker_x - 5.0).unwrap();
    assert_eq!(context.read(range, |range| range.value).unwrap(), 40.0);
    RangeField::end_drag(&mut context, document, 7, true).unwrap();

    // Pick a value outside the marker's pixel snap radius without assuming
    // a fixed track width: the value readout reserves part of the control.
    let unsnapped_x = x + width * 0.35;
    assert!(marker_x - unsnapped_x > nana_ui_core::space::SM);
    RangeField::begin_drag(&mut context, document, 8, range.stable_id(), unsnapped_x).unwrap();
    assert_eq!(context.read(range, |range| range.value).unwrap(), 35.0);
    RangeField::end_drag(&mut context, document, 8, true).unwrap();

    context
        .update_component(range, |range, _| {
            range.markers = Arc::from([RangeMarker::new(150.0, "")]);
        })
        .unwrap();
    RangeField::begin_drag(
        &mut context,
        document,
        9,
        range.stable_id(),
        x + width * 0.4,
    )
    .unwrap();
    assert_eq!(
        context.read(range, |range| range.value).unwrap(),
        40.0,
        "a marker outside the range does not steal the press"
    );
}

/// A caution zone reaches the geometry as where it begins along the track
/// and the theme's warning colour; one that begins outside the range, a
/// rail or a gradient track has none.
#[test]
fn a_range_caution_zone_is_measured_along_the_track_in_the_warning_colour() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let caution = |context: &mut AppContext, field: RangeField| {
        let range = context.create_component(document, field).unwrap();
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(640.0, 480.0))
            .unwrap();
        RangeField::geometry(context.world(), range.stable_id())
            .expect("range geometry expected")
            .caution
    };
    let zone = caution(
        &mut context,
        RangeField::new(50.0, 0.0, 400.0, 1.0)
            .value_thumb(true)
            .caution_from(100.0),
    )
    .expect("a caution zone");
    assert_eq!(zone.from, 0.25);
    let warning = context
        .world()
        .style_model()
        .color(nana_ui_core::SemanticColorRole::Warning)
        .as_rgba_array();
    assert_eq!(zone.color, warning);
    assert!(!zone.thumb, "the value is short of the zone");
    let inside = caution(
        &mut context,
        RangeField::new(250.0, 0.0, 400.0, 1.0)
            .value_thumb(true)
            .caution_from(100.0),
    )
    .expect("a caution zone");
    assert!(inside.thumb, "inside it the thumb warns");
    let mut off = RangeField::new(250.0, 0.0, 400.0, 1.0).caution_from(100.0);
    off.disabled = true;
    assert!(
        !caution(&mut context, off).expect("a caution zone").thumb,
        "a disabled range keeps its disabled thumb"
    );

    for field in [
        RangeField::new(50.0, 0.0, 100.0, 1.0).caution_from(100.0),
        RangeField::new(50.0, 0.0, 100.0, 1.0).caution_from(-1.0),
        RangeField::new(50.0, 0.0, 100.0, 1.0).caution_from(f64::NAN),
        RangeField::new(50.0, 0.0, 400.0, 1.0)
            .rail(2.0)
            .caution_from(100.0),
        RangeField::new(50.0, 0.0, 400.0, 1.0)
            .track_gradient(crate::color_field::hue_spectrum())
            .caution_from(100.0),
    ] {
        assert_eq!(caution(&mut context, field), None);
    }
}

#[test]
fn a_cancelled_or_disabled_range_drag_restores_without_committing() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let (range, x, width) = laid_out_range(&mut context, document);
    let events = record_range_events(&mut context, range);

    RangeField::begin_drag(
        &mut context,
        document,
        7,
        range.stable_id(),
        x + width * 0.75,
    )
    .unwrap();
    assert!(RangeField::end_drag(&mut context, document, 7, true).unwrap());
    assert_eq!(
        *events.lock().unwrap(),
        vec![RangeEvent::Input(75.0), RangeEvent::Input(0.0)]
    );
    assert_eq!(context.read(range, |range| range.value).unwrap(), 0.0);

    events.lock().unwrap().clear();
    RangeField::begin_drag(
        &mut context,
        document,
        8,
        range.stable_id(),
        x + width * 0.75,
    )
    .unwrap();
    context
        .update_component(range, |range, _| range.disabled = true)
        .unwrap();
    assert!(RangeField::end_drag(&mut context, document, 8, false).unwrap());
    assert_eq!(
        *events.lock().unwrap(),
        vec![RangeEvent::Input(75.0), RangeEvent::Input(0.0)],
        "a field disabled mid-drag must not commit the stale drag"
    );
    assert_eq!(context.read(range, |range| range.value).unwrap(), 0.0);
}

#[test]
fn a_keyboard_step_commits_and_becomes_the_drag_cancel_target() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let (range, x, width) = laid_out_range(&mut context, document);
    let events = record_range_events(&mut context, range);

    assert!(RangeField::adjust(&mut context, range, RangeAdjustment::PageIncrement).unwrap());
    let stepped = context.read(range, |range| range.value).unwrap();
    assert_eq!(
        *events.lock().unwrap(),
        vec![RangeEvent::Input(stepped), RangeEvent::Changed(stepped)]
    );

    events.lock().unwrap().clear();
    RangeField::begin_drag(
        &mut context,
        document,
        7,
        range.stable_id(),
        x + width * 0.75,
    )
    .unwrap();
    assert!(RangeField::adjust(&mut context, range, RangeAdjustment::Minimum).unwrap());
    assert!(RangeField::end_drag(&mut context, document, 7, true).unwrap());
    assert_eq!(
        *events.lock().unwrap(),
        vec![
            RangeEvent::Input(75.0),
            RangeEvent::Input(0.0),
            RangeEvent::Changed(0.0),
        ],
        "cancel keeps a value committed during the drag"
    );
    assert_eq!(context.read(range, |range| range.value).unwrap(), 0.0);
}

#[test]
fn a_focused_range_keeps_its_rail_interaction_free() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let range = context
        .create_component(
            document,
            RangeField::new(25.0, 0.0, 100.0, 1.0)
                .label("Volume")
                .unit("%"),
        )
        .unwrap();
    context
        .layout_document(document, nana_ui_runtime::LayoutViewport::new(640.0, 480.0))
        .unwrap();
    context.focus_node(document, range.stable_id()).unwrap();
    let work = context.take_system_work();
    context.resolve_styles(&work.style).unwrap();
    let focused = context
        .world()
        .extract_nodes(&[range.stable_id()])
        .pop()
        .unwrap();
    // The rail paints with the resolved border colour, so focus must not
    // touch it: the thumb carries the focus ring instead (LiliaUI).
    assert_eq!(
        focused.style.border_color,
        Some(
            nana_ui_core::SemanticPalette::dark()
                .border_strong
                .as_rgba_array()
        ),
    );
}

#[test]
fn a_gradient_range_is_a_bare_strip_with_a_ring_thumb_and_keeps_its_slider_semantics() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let mut style = NodeStyle::default();
    {
        let layout = Arc::make_mut(&mut style.layout);
        layout.width = Some(LengthSpec::Px(300.0));
        layout.height = Some(LengthSpec::Px(32.0));
    }
    let spectrum = crate::color_field::hue_spectrum();
    let range = context
        .create_component(
            document,
            RangeField::new(90.0, 0.0, 360.0, 1.0)
                .label("Hue")
                .show_label(false)
                .show_value(false)
                .track_gradient(Arc::clone(&spectrum))
                .style(style),
        )
        .unwrap();
    context
        .layout_document(document, nana_ui_runtime::LayoutViewport::new(640.0, 480.0))
        .unwrap();
    let bounds = context.world().layout_box(range.stable_id()).unwrap();
    let crate::RangeGeometry {
        label,
        value,
        unit,
        track,
        thumb_ring,
        ..
    } = RangeField::geometry(context.world(), range.stable_id()).expect("range geometry expected");
    assert!(label.is_none() && unit.is_none() && value.content.is_empty());
    // No field padding: the band is inset only by half the ring, so the
    // ring stays in the box at either end.
    let ring = nana_ui_core::space::XXXL;
    assert_eq!(track.x, bounds.x + ring / 2.0);
    assert_eq!(track.width, bounds.width - ring);
    assert_eq!(track.height, ring);
    assert_eq!(
        thumb_ring,
        Some(nana_ui_runtime::scene_contract::ContrastRing::from_effects(
            context.world().theme().effects()
        ))
    );
    let ring = thumb_ring.unwrap();
    assert!(
        ring.ring[..3].iter().all(|channel| *channel > 0.9)
            && ring.edge[..3].iter().all(|channel| *channel < 0.1),
        "a light ring with dark edges reads on any stop: {ring:?}"
    );
    assert!(matches!(
        crate::RangeVisual::in_world(context.world(), range.stable_id()),
        Some(crate::RangeVisual {
            value,
            track_gradient: Some(stops),
            rail: None,
            ..
        }) if value.is_empty() && stops == &spectrum
    ));
    // Still a slider: pointer, keyboard and the numeric value all work.
    RangeField::begin_drag(
        &mut context,
        document,
        7,
        range.stable_id(),
        track.x + track.width,
    )
    .unwrap();
    assert_eq!(context.read(range, |range| range.value).unwrap(), 360.0);
    RangeField::end_drag(&mut context, document, 7, false).unwrap();
    let accessibility = context.world().project_accessibility(document);
    let slider = accessibility
        .iter()
        .find(|node| node.id == range.stable_id())
        .unwrap();
    assert_eq!(slider.role, nana_ui_runtime::AccessibilityRole::Slider);
    assert_eq!(slider.label.as_deref(), Some("Hue"));
    assert_eq!(slider.numeric_value, Some(360.0));
    assert_eq!(slider.numeric_maximum, Some(360.0));

    // Fewer than two stops keep the regular track.
    assert!(
        RangeField::new(0.0, 0.0, 1.0, 0.1)
            .track_gradient(spectrum[..1].to_vec())
            .track_gradient
            .is_none()
    );
}

#[test]
fn a_rail_range_maps_its_whole_box_and_names_itself_only_for_assistive_technology() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let mut style = NodeStyle::default();
    {
        let layout = Arc::make_mut(&mut style.layout);
        layout.width = Some(LengthSpec::Px(300.0));
        layout.height = Some(LengthSpec::Px(16.0));
    }
    let range = context
        .create_component(
            document,
            RangeField::new(40.0, 0.0, 100.0, 1.0)
                .label("Seek")
                .rail(2.0)
                .style(style),
        )
        .unwrap();
    context
        .layout_document(document, nana_ui_runtime::LayoutViewport::new(640.0, 480.0))
        .unwrap();
    let bounds = context.world().layout_box(range.stable_id()).unwrap();
    let crate::RangeGeometry { label, track, .. } =
        RangeField::geometry(context.world(), range.stable_id()).expect("range geometry expected");
    assert!(label.is_none());
    assert_eq!((track.x, track.width), (bounds.x, bounds.width));
    assert!(matches!(
        crate::RangeVisual::in_world(context.world(), range.stable_id()),
        Some(crate::RangeVisual {
            label: None,
            rail: Some(2.0),
            ..
        })
    ));
    RangeField::begin_drag(&mut context, document, 7, range.stable_id(), bounds.x).unwrap();
    assert_eq!(context.read(range, |range| range.value).unwrap(), 0.0);
    RangeField::update_drag(&mut context, document, 7, bounds.x + bounds.width).unwrap();
    assert_eq!(context.read(range, |range| range.value).unwrap(), 100.0);
    let accessibility = context.world().project_accessibility(document);
    let slider = accessibility
        .iter()
        .find(|node| node.id == range.stable_id())
        .unwrap();
    assert_eq!(slider.label.as_deref(), Some("Seek"));
}
