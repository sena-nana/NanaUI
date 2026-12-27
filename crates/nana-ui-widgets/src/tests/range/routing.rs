use crate::RangeField;
use crate::tests::unchanged_drags;
use nana_ui_input::{PointerPhase, PointerType};
use nana_ui_runtime::__framework::test_input::{Gesture, KeyFixture, PointerFixture, TestInput};
use nana_ui_runtime::{
    DocumentId, InputModifiers, LayoutBox, MutationQueue, NodeStyle, ScrollAxes, ScrollView,
};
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
fn range_field_quantizes_keyboard_and_cancels_captured_drag() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let range = context
        .create_component(document, RangeField::new(0.5, 0.0, 1.0, 0.1))
        .unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        range.stable_id(),
        LayoutBox {
            x: 10.0,
            y: 10.0,
            width: 300.0,
            height: 32.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.rebuild_hit_test(document);
    assert!(context.focus_node(document, range.stable_id()).unwrap());

    let key = |key: &str| {
        Gesture::from(KeyFixture {
            pressed: true,
            key: key.into(),
            text: None,
            code: key.into(),
            repeat: false,
            modifiers: InputModifiers::default(),
        })
    };
    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch(&mut context, document, &key("ArrowRight"))
            .unwrap()
            .prevent_default
    );
    assert!((context.read(range, |range| range.value).unwrap() - 0.6).abs() < 1e-12);
    assert!(
        adapter
            .dispatch(&mut context, document, &key("Home"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.read(range, |range| range.value).unwrap(), 0.0);

    let track = RangeField::geometry(context.world(), range.stable_id())
        .expect("range geometry expected")
        .track;
    let drag_x = track.x + track.width * 0.8;
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Down, drag_x, 20.0)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.read(range, |range| range.value).unwrap(), 0.8);
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Cancel, drag_x, 20.0)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.read(range, |range| range.value).unwrap(), 0.0);
    assert_eq!(context.world().pointer_capture(document, 1), None);
}

#[test]
fn a_pointer_drag_on_a_range_commits_once_on_release() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let range = context
        .create_component(document, RangeField::new(0.0, 0.0, 1.0, 0.1))
        .unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        range.stable_id(),
        LayoutBox {
            x: 10.0,
            y: 10.0,
            width: 300.0,
            height: 32.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.rebuild_hit_test(document);
    let previews = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&previews);
    context
        .on(range, move |_, event: &nana_ui_runtime::RangeInput, _| {
            observed.lock().unwrap().push(event.value);
        })
        .unwrap();
    let commits = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&commits);
    context
        .on(range, move |_, event: &nana_ui_runtime::RangeChanged, _| {
            observed.lock().unwrap().push(event.value);
        })
        .unwrap();
    let track = RangeField::geometry(context.world(), range.stable_id())
        .expect("range geometry expected")
        .track;
    let mut adapter = TestInput::default();
    for (phase, fraction) in [
        (PointerPhase::Down, 0.2),
        (PointerPhase::Move, 0.5),
        (PointerPhase::Move, 0.7),
        (PointerPhase::Up, 0.7),
    ] {
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(phase, track.x + track.width * fraction, 20.0),
            )
            .unwrap();
    }
    assert_eq!(previews.lock().unwrap().len(), 3);
    let commits = commits.lock().unwrap();
    assert_eq!(commits.len(), 1, "one commit per drag: {commits:?}");
    assert!((commits[0] - 0.7).abs() < 1e-9);
    assert_eq!(context.world().pointer_capture(document, 1), None);
}

/// Escape ends a live drag the way a cancelled pointer does, and only that:
/// the rest of the gesture does nothing, and the next Escape is free for
/// whatever encloses the slider.
#[test]
fn escape_ends_a_range_drag_at_the_value_it_started_from() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let range = context
        .create_component(
            document,
            RangeField::new(0.25, 0.0, 1.0, 0.25).value_thumb(true),
        )
        .unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        range.stable_id(),
        LayoutBox {
            x: 10.0,
            y: 10.0,
            width: 300.0,
            height: 32.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.rebuild_hit_test(document);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&seen);
    context
        .on(range, move |_, event: &nana_ui_runtime::RangeInput, _| {
            observed.lock().unwrap().push(("input", event.value));
        })
        .unwrap();
    let observed = Arc::clone(&seen);
    context
        .on(range, move |_, event: &nana_ui_runtime::RangeChanged, _| {
            observed.lock().unwrap().push(("changed", event.value));
        })
        .unwrap();
    let observed = Arc::clone(&seen);
    context
        .on(
            range,
            move |_, event: &nana_ui_runtime::RangeDragging, _| {
                observed
                    .lock()
                    .unwrap()
                    .push(("dragging", f64::from(u8::from(event.dragging))));
            },
        )
        .unwrap();
    let track = RangeField::geometry(context.world(), range.stable_id())
        .expect("range geometry expected")
        .track;
    let at = |fraction: f32| track.x + track.width * fraction;
    let escape = Gesture::from(KeyFixture {
        pressed: true,
        key: "Escape".into(),
        text: None,
        code: "Escape".into(),
        repeat: false,
        modifiers: InputModifiers::default(),
    });
    let drags = unchanged_drags(&mut context);
    let told = || drags.swap(0, std::sync::atomic::Ordering::Relaxed);
    let mut adapter = TestInput::default();
    for (phase, fraction) in [(PointerPhase::Down, 0.75), (PointerPhase::Move, 1.0)] {
        adapter
            .dispatch(&mut context, document, &pointer(phase, at(fraction), 20.0))
            .unwrap();
    }
    assert_eq!(context.read(range, |range| range.value).unwrap(), 1.0);
    seen.lock().unwrap().clear();
    assert_eq!(told(), 0, "it still goes on");

    let first = adapter.dispatch(&mut context, document, &escape).unwrap();
    assert!(first.prevent_default, "the drag takes the first Escape");
    assert_eq!(
        *seen.lock().unwrap(),
        [("input", 0.25), ("dragging", 0.0)],
        "a preview goes back, nothing is committed"
    );
    assert_eq!(context.world().pointer_capture(document, 1), None);

    for (phase, fraction) in [(PointerPhase::Move, 0.5), (PointerPhase::Up, 0.25)] {
        adapter
            .dispatch(&mut context, document, &pointer(phase, at(fraction), 20.0))
            .unwrap();
    }
    assert_eq!(context.read(range, |range| range.value).unwrap(), 0.25);
    assert!(!context.read(range, |range| range.editing).unwrap());
    assert_eq!(seen.lock().unwrap().len(), 2);

    let second = adapter.dispatch(&mut context, document, &escape).unwrap();
    assert!(
        !second.prevent_default,
        "the next Escape is not the slider's"
    );

    assert_eq!(told(), 1, "it is told of once");
    // Let go somewhere else, and let go where it was picked up.
    for (end, unchanged) in [(1.0, false), (1.0, true)] {
        for (phase, fraction) in [
            (PointerPhase::Down, 0.5),
            (PointerPhase::Move, end),
            (PointerPhase::Up, end),
        ] {
            adapter
                .dispatch(&mut context, document, &pointer(phase, at(fraction), 20.0))
                .unwrap();
        }
        assert_eq!(told(), usize::from(unchanged));
    }
}

/// A mouse is one pointer for all its buttons: the middle button going down
/// and up during a left drag neither ends the drag nor commits it.
#[test]
fn another_button_does_not_end_a_left_drag() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let range = context
        .create_component(document, RangeField::new(0.0, 0.0, 1.0, 0.1))
        .unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        range.stable_id(),
        LayoutBox {
            x: 10.0,
            y: 10.0,
            width: 300.0,
            height: 32.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.rebuild_hit_test(document);
    let commits = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&commits);
    context
        .on(range, move |_, event: &nana_ui_runtime::RangeChanged, _| {
            observed.lock().unwrap().push(event.value);
        })
        .unwrap();
    let track = RangeField::geometry(context.world(), range.stable_id())
        .expect("range geometry expected")
        .track;
    let at = |fraction: f32| track.x + track.width * fraction;
    let middle = |phase: PointerPhase, x: f32| {
        Gesture::from(PointerFixture {
            phase,
            pointer_id: 1,
            pointer_type: PointerType::Mouse,
            x,
            y: 20.0,
            screen_x: x,
            screen_y: 20.0,
            button: 1,
            buttons: 4,
            pressure: 0.0,
            tangential_pressure: 0.0,
            tilt_x: 0,
            tilt_y: 0,
            twist: 0,
            is_primary: true,
            activation_click: false,
            modifiers: InputModifiers::default(),
        })
    };
    let mut adapter = TestInput::default();
    for gesture in [
        pointer(PointerPhase::Down, at(0.2), 20.0),
        pointer(PointerPhase::Move, at(0.5), 20.0),
        middle(PointerPhase::Down, at(0.5)),
        middle(PointerPhase::Up, at(0.5)),
    ] {
        adapter.dispatch(&mut context, document, &gesture).unwrap();
    }
    assert!(commits.lock().unwrap().is_empty(), "the drag goes on");
    assert_eq!(
        context.world().pointer_capture(document, 1),
        Some(range.stable_id())
    );
    adapter
        .dispatch(
            &mut context,
            document,
            &pointer(PointerPhase::Up, at(0.6), 20.0),
        )
        .unwrap();
    assert_eq!(commits.lock().unwrap().len(), 1);
}

/// A range in a horizontally scrolled view takes the value under the
/// pointer where the track shows, not where its unscrolled box would be.
#[test]
fn a_range_in_a_scrolled_view_follows_the_pointer_where_it_shows() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let mut viewport = NodeStyle::default();
    {
        let layout = std::sync::Arc::make_mut(&mut viewport.layout);
        layout.width = Some(nana_ui_core::LengthSpec::Px(200.0));
        layout.height = Some(nana_ui_core::LengthSpec::Px(60.0));
        layout.direction = Some(nana_ui_core::FlexDirection::Row);
    }
    let scroll = context
        .create_component(
            document,
            ScrollView::new(ScrollAxes::Horizontal).style(viewport),
        )
        .unwrap();
    let spacer = nana_ui_runtime::Stack::column(0.0).with_layout(|layout| {
        layout.width = Some(nana_ui_core::LengthSpec::Px(300.0));
        layout.height = Some(nana_ui_core::LengthSpec::Px(32.0));
        layout.flex_shrink = Some(0.0);
    });
    let spacer = context.create_component(document, spacer).unwrap();
    context.append_child(scroll, spacer).unwrap();
    let mut field = RangeField::new(0.0, 0.0, 1.0, 0.01);
    {
        let layout = std::sync::Arc::make_mut(&mut field.style.layout);
        layout.width = Some(nana_ui_core::LengthSpec::Px(200.0));
        layout.flex_shrink = Some(0.0);
    }
    let range = context.create_component(document, field).unwrap();
    context.append_child(scroll, range).unwrap();
    let layout_viewport = nana_ui_runtime::LayoutViewport::new(400.0, 200.0);
    context.layout_document(document, layout_viewport).unwrap();
    context
        .scroll_to(scroll, nana_ui_runtime::ScrollOffset { x: 300.0, y: 0.0 })
        .unwrap();
    context.layout_document(document, layout_viewport).unwrap();
    context.rebuild_hit_test(document);
    let track = RangeField::geometry(context.world(), range.stable_id())
        .expect("range geometry expected")
        .track;
    // Shown 300 px left of its layout box.
    let shown_x = |fraction: f32| track.x - 300.0 + track.width * fraction;
    let y = track.y + track.height / 2.0;
    let mut adapter = TestInput::default();
    for (phase, fraction) in [
        (PointerPhase::Down, 0.25),
        (PointerPhase::Move, 0.75),
        (PointerPhase::Up, 0.75),
    ] {
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(phase, shown_x(fraction), y),
            )
            .unwrap();
    }
    let value = context.read(range, |range| range.value).unwrap();
    assert!((value - 0.75).abs() < 0.02, "value {value}");
}
