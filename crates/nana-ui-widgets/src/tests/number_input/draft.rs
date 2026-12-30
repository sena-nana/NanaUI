use crate::{NumberInput, RangeField};
use nana_ui_code_editor::CodeEditor;
use nana_ui_input::{
    CanonicalInputEvent, CursorIcon, DeviceId, EndpointGeneration, HeadlessHostServices,
    InputMetadata, InputPayload, InputSequence, InputSourceId, InputTimestamp, PointerId,
    PointerInput, PointerPhase,
};
use nana_ui_runtime::__framework::test_input::{Gesture, KeyFixture, TestInput};
use nana_ui_runtime::view::{column, entity_ref, list_item, widget, with_refs};
use nana_ui_runtime::{
    AccessibilityAction, AccessibilityActionRequest, AppContext, Button, DocumentId, Entity,
    InputModifiers, LayoutBox, LayoutViewport, LengthSpec, ListItem, MutationQueue, NodeStyle,
    RovingFocusEdge, RovingFocusGroup, SecondaryPress, StableNodeId, Stack, TextSelection, View,
};
use std::sync::{Arc, Mutex};

#[test]
fn a_number_input_steps_snaps_and_settles_its_draft() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(
            document,
            crate::NumberInput::new(1.0)
                .range(0.0, 2.0)
                .step(0.5)
                .precision(1)
                .label("Scale"),
        )
        .unwrap();
    let values = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&values);
    context
        .on(
            input,
            move |_input, event: &nana_ui_runtime::NumberChanged, _cx| {
                observed.lock().unwrap().push(event.value);
            },
        )
        .unwrap();

    assert_eq!(
        context.world().text_input(input.stable_id()).unwrap().value,
        "1.0"
    );
    assert!(NumberInput::step_value_in(&mut context, input, 1).unwrap());
    assert_eq!(context.read(input, crate::NumberInput::value).unwrap(), 1.5);
    assert!(NumberInput::step_value_in(&mut context, input, 2).unwrap());
    assert_eq!(context.read(input, crate::NumberInput::value).unwrap(), 2.0);
    // Already at the maximum: no event, no phantom change.
    assert!(!NumberInput::step_value_in(&mut context, input, 1).unwrap());

    // A draft is only adopted on commit, and it snaps to the step grid.
    context
        .update_component(input, |input, _| {
            input.state.replace_value("0.7".to_owned());
        })
        .unwrap();
    assert_eq!(context.read(input, crate::NumberInput::value).unwrap(), 2.0);
    assert!(NumberInput::commit(&mut context, input).unwrap());
    assert_eq!(context.read(input, crate::NumberInput::value).unwrap(), 0.5);

    // Nonsense restores the committed value instead of inventing one.
    context
        .update_component(input, |input, _| {
            input.state.replace_value("banana".to_owned());
        })
        .unwrap();
    assert!(NumberInput::commit(&mut context, input).unwrap());
    assert_eq!(context.read(input, crate::NumberInput::value).unwrap(), 0.5);
    assert_eq!(
        context.world().text_input(input.stable_id()).unwrap().value,
        "0.5"
    );

    assert_eq!(*values.lock().unwrap(), vec![1.5, 2.0, 0.5]);
    let accessibility = context.world().project_accessibility(document);
    assert_eq!(
        accessibility[0].role,
        nana_ui_runtime::AccessibilityRole::TextInput
    );
    assert_eq!(accessibility[0].numeric_value, Some(0.5));
    assert_eq!(accessibility[0].numeric_minimum, Some(0.0));
    assert_eq!(accessibility[0].numeric_maximum, Some(2.0));
    assert_eq!(accessibility[0].numeric_step, Some(0.5));
}

#[test]
fn a_disabled_number_input_refuses_both_steppers() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(
            document,
            crate::NumberInput::new(4.0).range(0.0, 10.0).disabled(true),
        )
        .unwrap();
    assert!(!NumberInput::step_value_in(&mut context, input, 1).unwrap());
    assert_eq!(context.read(input, crate::NumberInput::value).unwrap(), 4.0);
    let read_only = context
        .create_component(
            document,
            crate::NumberInput::new(4.0)
                .range(0.0, 10.0)
                .read_only(true),
        )
        .unwrap();
    assert!(!NumberInput::step_value_in(&mut context, read_only, 1).unwrap());
}

#[test]
fn pressing_the_spinner_steps_and_pressing_the_text_does_not() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(
            document,
            crate::NumberInput::new(4.0).range(0.0, 10.0).step(1.0),
        )
        .unwrap();
    let mut mutations = MutationQueue::new();
    mutations.write_layout(
        input.stable_id(),
        nana_ui_runtime::LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 160.0,
            height: 32.0,
        },
    );
    context.commit_mutations(mutations).unwrap();
    let work = context.take_system_work();
    context.resolve_styles(&work.style).unwrap();
    context
        .shape_text(&work.text, &mut nana_ui_runtime::MeasureTextShaper)
        .unwrap();

    let steppers = match nana_ui_runtime::__framework::world_text_input_geometry(
        context.world(),
        input.stable_id(),
    ) {
        Some(nana_ui_runtime::TextInputGeometry {
            steppers: Some(steppers),
            ..
        }) => steppers,
        other => panic!("expected spinner geometry, got {other:?}"),
    };
    let point = |bounds: nana_ui_runtime::LayoutBox| {
        (
            bounds.x + bounds.width / 2.0,
            bounds.y + bounds.height / 2.0,
        )
    };
    let (up_x, up_y) = point(steppers.increment);
    let (down_x, down_y) = point(steppers.decrement);
    assert_eq!(
        NumberInput::stepper_at(&context, input.stable_id(), up_x, up_y),
        Some(1)
    );
    assert_eq!(
        NumberInput::stepper_at(&context, input.stable_id(), down_x, down_y),
        Some(-1)
    );
    // The editable text area is not a stepper, so caret placement still wins.
    assert_eq!(
        NumberInput::stepper_at(&context, input.stable_id(), 8.0, 16.0),
        None
    );

    // Focused, a press on the spinner places no caret; one on the text does.
    assert!(context.focus_node(document, input.stable_id()).unwrap());
    let caret = |context: &AppContext| {
        context
            .world()
            .text_input(input.stable_id())
            .unwrap()
            .selection
    };
    let before = caret(&context);
    for (x, y) in [(up_x, up_y), (down_x, down_y)] {
        // The editor owns the press (no document selection starts there),
        // but places no caret.
        assert!(
            context
                .text_editor_pointer_press(
                    document,
                    input.stable_id(),
                    1,
                    x,
                    y,
                    false,
                    false,
                    std::time::Duration::ZERO,
                    &mut nana_ui_runtime::MeasureTextShaper,
                )
                .unwrap()
        );
        assert_eq!(caret(&context), before);
    }
    context.text_editor_pointer_release(1);
    assert!(
        context
            .text_editor_pointer_press(
                document,
                input.stable_id(),
                1,
                0.0,
                16.0,
                false,
                false,
                std::time::Duration::from_secs(1),
                &mut nana_ui_runtime::MeasureTextShaper,
            )
            .unwrap()
    );
    assert_eq!(caret(&context), TextSelection::caret(0));
    context.text_editor_pointer_release(1);

    // Text, spinner, text again inside the double-click window: two single
    // clicks, so the second places a caret rather than selecting a word.
    for (x, y, at) in [(0.0, 16.0, 2000), (up_x, up_y, 2100), (0.0, 16.0, 2200)] {
        context
            .text_editor_pointer_press(
                document,
                input.stable_id(),
                1,
                x,
                y,
                false,
                false,
                std::time::Duration::from_millis(at),
                &mut nana_ui_runtime::MeasureTextShaper,
            )
            .unwrap();
        context.text_editor_pointer_release(1);
    }
    assert!(caret(&context).is_collapsed());

    assert!(NumberInput::press_stepper(&mut context, input.stable_id(), up_x, up_y).unwrap());
    assert_eq!(context.read(input, crate::NumberInput::value).unwrap(), 5.0);
    assert!(NumberInput::press_stepper(&mut context, input.stable_id(), down_x, down_y).unwrap());
    assert_eq!(context.read(input, crate::NumberInput::value).unwrap(), 4.0);
    assert!(!NumberInput::press_stepper(&mut context, input.stable_id(), 8.0, 16.0).unwrap());
}

#[test]
fn the_spinner_follows_the_draft_and_owns_presses_on_its_inert_half() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(document, crate::NumberInput::new(100.0).range(0.0, 100.0))
        .unwrap();
    let node = input.stable_id();
    let mut mutations = MutationQueue::new();
    mutations.write_layout(
        node,
        nana_ui_runtime::LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 160.0,
            height: 32.0,
        },
    );
    context.commit_mutations(mutations).unwrap();
    assert!(context.focus_node(document, node).unwrap());
    let settle = |context: &mut AppContext| {
        let work = context.take_system_work();
        context.resolve_styles(&work.style).unwrap();
        context
            .shape_text(&work.text, &mut nana_ui_runtime::MeasureTextShaper)
            .unwrap();
        match nana_ui_runtime::__framework::world_text_input_geometry(context.world(), node) {
            Some(nana_ui_runtime::TextInputGeometry {
                steppers: Some(steppers),
                ..
            }) => steppers,
            other => panic!("expected spinner geometry, got {other:?}"),
        }
    };
    let steppers = settle(&mut context);
    let (up_x, up_y) = (
        steppers.increment.x + steppers.increment.width / 2.0,
        steppers.increment.y + steppers.increment.height / 2.0,
    );
    assert!(!steppers.increment_enabled, "at the maximum");
    assert_eq!(NumberInput::stepper_at(&context, node, up_x, up_y), None);

    // A press on the inert half is still the spinner's: no caret, no drag.
    let caret = |context: &AppContext| context.world().text_input(node).unwrap().selection;
    CodeEditor::select_range(&mut context, document, 0, 0).unwrap();
    assert!(
        context
            .text_editor_pointer_press(
                document,
                node,
                1,
                up_x,
                up_y,
                false,
                false,
                std::time::Duration::ZERO,
                &mut nana_ui_runtime::MeasureTextShaper,
            )
            .unwrap()
    );
    assert_eq!(caret(&context), TextSelection::caret(0));
    context.text_editor_pointer_release(1);

    // A typed draft moves the spinner with it: the pointer, the keyboard and
    // the drawn state all step from 50, not from the committed 100.
    context.select_all_focused_text(document).unwrap();
    context.replace_focused_text(document, "50").unwrap();
    let steppers = settle(&mut context);
    assert!(steppers.increment_enabled);
    assert_eq!(NumberInput::stepper_at(&context, node, up_x, up_y), Some(1));
    assert_eq!(
        context.world().accessibility(node).unwrap().numeric_value,
        Some(50.0)
    );
    assert!(NumberInput::press_stepper(&mut context, node, up_x, up_y).unwrap());
    assert_eq!(
        context.read(input, crate::NumberInput::value).unwrap(),
        51.0
    );
}

#[test]
fn a_continuous_draft_publishes_its_clamped_step_base() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(
            document,
            crate::NumberInput::continuous(3.0).range(0.0, 100.0),
        )
        .unwrap();
    context.focus_node(document, input.stable_id()).unwrap();
    context.select_all_focused_text(document).unwrap();
    context.replace_focused_text(document, "500").unwrap();
    // The spinner and the accessible value read what a step would start
    // from: the draft clamped as a commit would clamp it.
    assert_eq!(
        context
            .world()
            .accessibility(input.stable_id())
            .unwrap()
            .numeric_value,
        Some(100.0)
    );
    assert!(!NumberInput::step_value_in(&mut context, input, 1).unwrap());
    assert_eq!(context.read(input, crate::NumberInput::value).unwrap(), 3.0);
    assert!(NumberInput::step_value_in(&mut context, input, -1).unwrap());
    assert_eq!(
        context.read(input, crate::NumberInput::value).unwrap(),
        99.0
    );
}

#[test]
fn a_step_that_snaps_back_onto_its_base_is_no_step_and_the_spinner_agrees() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(
            document,
            crate::NumberInput::new(3.0).range(0.0, 10.0).step(3.0),
        )
        .unwrap();
    context.focus_node(document, input.stable_id()).unwrap();
    context.select_all_focused_text(document).unwrap();
    context.replace_focused_text(document, "9").unwrap();
    // 9 + 3 clamps to 10, which snaps back to 9: nothing moves or commits.
    assert!(!NumberInput::step_value_in(&mut context, input, 1).unwrap());
    assert_eq!(context.read(input, crate::NumberInput::value).unwrap(), 3.0);
    // The published maximum is the reachable one, so the up half is inert.
    let state = context.world().accessibility(input.stable_id()).unwrap();
    assert_eq!(state.numeric_maximum, Some(9.0));
    assert_eq!(state.numeric_value, Some(9.0));
}

#[test]
fn an_infinite_bound_publishes_no_bound() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(
            document,
            crate::NumberInput::new(5.0).range(f64::NEG_INFINITY, f64::INFINITY),
        )
        .unwrap();
    let state = context.world().accessibility(input.stable_id()).unwrap();
    assert_eq!((state.numeric_minimum, state.numeric_maximum), (None, None));
    assert!(NumberInput::step_value_in(&mut context, input, 1).unwrap());
    assert!(NumberInput::step_value_in(&mut context, input, -3).unwrap());
    assert_eq!(context.read(input, crate::NumberInput::value).unwrap(), 3.0);
}

#[test]
fn find_and_replace_cannot_put_a_control_character_in_a_number_draft() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(document, crate::NumberInput::new(15.0))
        .unwrap();
    context.focus_node(document, input.stable_id()).unwrap();
    context.select_all_focused_text(document).unwrap();
    assert!(
        !CodeEditor::replace_match(
            &mut context,
            input.stable_id(),
            "15",
            nana_ui_runtime::TextSearchOptions::default(),
            "15\n",
            false,
        )
        .unwrap()
    );
    assert_eq!(
        context
            .read(input, |input| input.state.value.to_string())
            .unwrap(),
        "15"
    );
}

#[test]
fn a_read_only_number_input_draws_an_inert_spinner() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(
            document,
            crate::NumberInput::new(5.0)
                .range(0.0, 10.0)
                .read_only(true),
        )
        .unwrap();
    let mut mutations = MutationQueue::new();
    mutations.write_layout(
        input.stable_id(),
        nana_ui_runtime::LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 160.0,
            height: 32.0,
        },
    );
    context.commit_mutations(mutations).unwrap();
    let work = context.take_system_work();
    context.resolve_styles(&work.style).unwrap();
    context
        .shape_text(&work.text, &mut nana_ui_runtime::MeasureTextShaper)
        .unwrap();
    let Some(nana_ui_runtime::TextInputGeometry {
        steppers: Some(steppers),
        ..
    }) =
        nana_ui_runtime::__framework::world_text_input_geometry(context.world(), input.stable_id())
    else {
        panic!("expected spinner geometry");
    };
    assert!(!steppers.increment_enabled && !steppers.decrement_enabled);
    let (x, y) = (
        steppers.increment.x + steppers.increment.width / 2.0,
        steppers.increment.y + steppers.increment.height / 2.0,
    );
    assert_eq!(
        NumberInput::stepper_at(&context, input.stable_id(), x, y),
        None
    );

    // Flipping read-only alone changes no text, yet the spinner repaints.
    context
        .update_component(input, |input, _| input.read_only = false)
        .unwrap();
    let work = context.take_system_work();
    assert!(work.render_extraction.contains(&input.stable_id()));
    context.resolve_styles(&work.style).unwrap();
    context
        .shape_text(&work.text, &mut nana_ui_runtime::MeasureTextShaper)
        .unwrap();
    assert_eq!(
        NumberInput::stepper_at(&context, input.stable_id(), x, y),
        Some(1)
    );
}

#[test]
fn accessibility_set_value_reaches_the_maximum_through_float_noise() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(
            document,
            crate::NumberInput::new(0.2)
                .range(0.0, 0.3)
                .step(0.1)
                .precision(1),
        )
        .unwrap();
    // What a client computes as value + step, and an f32 bridge's 0.3.
    for request in [format!("{}", 0.2 + 0.1), format!("{}", f64::from(0.3_f32))] {
        assert!(
            context
                .apply_accessibility_action(
                    document,
                    AccessibilityActionRequest {
                        target: input.stable_id(),
                        action: AccessibilityAction::SetValue(request.clone()),
                    },
                )
                .unwrap(),
            "{request}"
        );
        assert_eq!(context.read(input, crate::NumberInput::value).unwrap(), 0.3);
    }
}

#[test]
fn a_hover_card_keeps_a_focused_number_input_editing() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let card = context
        .create_component(
            document,
            nana_ui_runtime::HoverCard::new()
                .trigger("account")
                .preserve_editor_focus(true),
        )
        .unwrap();
    let action = context
        .create_component(document, nana_ui_runtime::Button::new("refresh"))
        .unwrap();
    context.append_child(card, action).unwrap();
    let input = context
        .create_component(document, crate::NumberInput::new(1.0))
        .unwrap();
    context.focus_node(document, input.stable_id()).unwrap();
    assert!(context.preserves_hover_card_editor_focus(action.stable_id()));
}

#[test]
fn moving_focus_away_settles_a_pending_numeric_draft() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(
            document,
            crate::NumberInput::new(1.0).range(0.0, 9.0).step(1.0),
        )
        .unwrap();
    let elsewhere = context
        .create_component(document, Button::new("Done"))
        .unwrap();
    assert!(context.focus_node(document, input.stable_id()).unwrap());
    context
        .update_component(input, |input, _| {
            input.state.replace_value("7".to_owned());
        })
        .unwrap();
    assert_eq!(context.read(input, crate::NumberInput::value).unwrap(), 1.0);

    assert!(context.focus_node(document, elsewhere.stable_id()).unwrap());
    assert_eq!(context.read(input, crate::NumberInput::value).unwrap(), 7.0);
}

#[test]
fn accessibility_actions_edit_a_number_input_through_its_numeric_policy() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(
            document,
            crate::NumberInput::new(1.0)
                .range(0.0, 10.0)
                .step(0.5)
                .precision(1),
        )
        .unwrap();
    let node = input.stable_id();
    let values = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&values);
    context
        .on(
            input,
            move |_input, event: &nana_ui_runtime::NumberChanged, _cx| {
                observed.lock().unwrap().push(event.value);
            },
        )
        .unwrap();
    let act = |context: &mut AppContext, action| {
        context
            .apply_accessibility_action(
                document,
                AccessibilityActionRequest {
                    target: node,
                    action,
                },
            )
            .unwrap()
    };
    let draft = |context: &AppContext| {
        context
            .read(input, |input| input.state.value.to_string())
            .unwrap()
    };

    // Click focuses the field so an IME / TalkBack session can attach.
    assert!(act(&mut context, AccessibilityAction::Click));
    assert_eq!(context.world().focused(document), Some(node));

    // SetValue commits a number within bounds, snapped to the step grid.
    assert!(act(
        &mut context,
        AccessibilityAction::SetValue("7.3".into())
    ));
    assert_eq!(context.read(input, crate::NumberInput::value).unwrap(), 7.5);
    assert_eq!(draft(&context), "7.5");
    assert!(act(
        &mut context,
        AccessibilityAction::SetValue("10".into())
    ));
    assert_eq!(*values.lock().unwrap(), vec![7.5, 10.0]);

    // A number the field already holds is taken: success, nothing emitted.
    assert!(act(
        &mut context,
        AccessibilityAction::SetValue("10".into())
    ));
    assert_eq!(*values.lock().unwrap(), vec![7.5, 10.0]);

    // Out of bounds is refused and changes nothing, a pending draft included.
    context
        .update_component(input, |input, _| input.state.replace_value("7"))
        .unwrap();
    for request in ["150", "-1", "abc"] {
        assert!(
            !act(&mut context, AccessibilityAction::SetValue(request.into())),
            "{request}"
        );
        assert_eq!(draft(&context), "7", "{request}");
    }
    assert_eq!(
        context.read(input, crate::NumberInput::value).unwrap(),
        10.0
    );
    assert_eq!(*values.lock().unwrap(), vec![7.5, 10.0]);
    context
        .update_component(input, |input, _| input.state.replace_value("10.0"))
        .unwrap();

    // SetSelection selects inside the draft; out-of-range selections refuse.
    assert!(act(
        &mut context,
        AccessibilityAction::SetSelection(TextSelection::new(0, 2))
    ));
    let selection = context.world().text_input(node).unwrap().selection;
    assert_eq!((selection.anchor, selection.focus), (0, 2));
    assert!(!act(
        &mut context,
        AccessibilityAction::SetSelection(TextSelection::new(0, 99))
    ));

    // A read-only field refuses SetValue but still selects, so its text can
    // be copied.
    context
        .update_component(input, |input, _| input.read_only = true)
        .unwrap();
    assert!(!act(
        &mut context,
        AccessibilityAction::SetValue("3".into())
    ));
    assert_eq!(
        context.read(input, crate::NumberInput::value).unwrap(),
        10.0
    );
    assert!(act(
        &mut context,
        AccessibilityAction::SetSelection(TextSelection::new(0, 4))
    ));
}

#[test]
fn range_field_can_hide_the_value_readout_and_still_expose_the_numeric_value() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let mut style = NodeStyle::default();
    {
        let layout = Arc::make_mut(&mut style.layout);
        layout.width = Some(LengthSpec::Px(300.0));
        layout.height = Some(LengthSpec::Px(32.0));
    }
    let range = context
        .create_component(
            document,
            RangeField::new(40.0, 0.0, 100.0, 1.0)
                .label("Seek")
                .show_value(false)
                .style(style),
        )
        .unwrap();
    context
        .layout_document(document, nana_ui_runtime::LayoutViewport::new(640.0, 480.0))
        .unwrap();
    let bounds = context.world().layout_box(range.stable_id()).unwrap();
    let crate::RangeGeometry {
        value, unit, track, ..
    } = RangeField::geometry(context.world(), range.stable_id()).expect("range geometry expected");
    assert!(value.content.is_empty());
    assert!(unit.is_none());
    assert!(
        track.width > bounds.width * 0.5,
        "track={track:?} bounds={bounds:?}"
    );
    assert_eq!(
        crate::RangeVisual::in_world(context.world(), range.stable_id()),
        Some(&crate::RangeVisual {
            caution: None,
            label: Some(Arc::from("Seek")),
            value: Arc::from(""),
            limits: None,
            unit: None,
            size: nana_ui_core::ControlSize::Medium,
            ratio: 0.4,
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
        })
    );
    let accessibility = context.world().project_accessibility(document);
    let slider = accessibility
        .iter()
        .find(|node| node.id == range.stable_id())
        .unwrap();
    assert_eq!(slider.numeric_value, Some(40.0));
}

struct Fixture {
    cx: AppContext,
    input: TestInput,
    doc: DocumentId,
    root: StableNodeId,
}

impl Fixture {
    fn new() -> Self {
        let mut cx = crate::tests::context();
        let doc = DocumentId::new(1).unwrap();
        let root = cx
            .create_component(doc, Stack::column(0.0))
            .unwrap()
            .stable_id();
        Self {
            cx,
            input: TestInput::default(),
            doc,
            root,
        }
    }

    fn layout(&mut self) {
        self.cx
            .layout_document(self.doc, LayoutViewport::new(800.0, 600.0))
            .unwrap();
        self.cx.rebuild_hit_test(self.doc);
    }

    fn focus(&mut self, id: StableNodeId) {
        assert!(self.cx.focus_node(self.doc, id).unwrap());
    }

    fn focused(&self) -> Option<StableNodeId> {
        self.cx.world().focused(self.doc)
    }

    fn key_with(&mut self, key: &str, modifiers: InputModifiers, repeat: bool) -> bool {
        let disposition = self
            .input
            .dispatch(
                &mut self.cx,
                self.doc,
                &Gesture::from(KeyFixture {
                    pressed: true,
                    key: key.into(),
                    code: key.into(),
                    text: None,
                    repeat,
                    modifiers,
                }),
            )
            .unwrap();
        self.layout();
        disposition.prevent_default
    }

    fn key(&mut self, key: &str) -> bool {
        self.key_with(key, InputModifiers::default(), false)
    }

    fn shift(&mut self, key: &str) -> bool {
        self.key_with(
            key,
            InputModifiers {
                shift: true,
                ..InputModifiers::default()
            },
            false,
        )
    }

    fn presses<V: View>(&mut self, entity: Entity<V>) -> Arc<Mutex<Vec<SecondaryPress>>> {
        let presses = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&presses);
        self.cx
            .on(entity, move |_, press: &SecondaryPress, _| {
                heard.lock().unwrap().push(*press);
            })
            .unwrap();
        presses
    }

    fn edges<V: View>(&mut self, entity: Entity<V>) -> Arc<Mutex<Vec<RovingFocusEdge>>> {
        let edges = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&edges);
        self.cx
            .on(entity, move |_, edge: &RovingFocusEdge, _| {
                heard.lock().unwrap().push(*edge);
            })
            .unwrap();
        edges
    }
}

#[test]
fn a_field_in_a_group_keeps_its_own_arrows() {
    let mut f = Fixture::new();
    let (_, (field, after)) =
        f.cx.mount_view(f.root, || {
            let field = entity_ref::<NumberInput>();
            let after = entity_ref::<ListItem>();
            let view = column()
                .roving_focus(RovingFocusGroup::vertical())
                .children((
                    widget(NumberInput::new(1.0)).entity_ref(field),
                    list_item("下一项").entity_ref(after),
                ));
            with_refs(view, (field, after))
        })
        .unwrap();
    f.layout();
    f.focus(field.stable_id());
    assert!(f.key("ArrowDown"));
    assert_eq!(f.focused(), Some(field.stable_id()), "the field stepped");
    // From the next item the group walks back into the field.
    f.focus(after.stable_id());
    assert!(f.key("ArrowUp"));
    assert_eq!(f.focused(), Some(field.stable_id()));
}

fn document(id: u64) -> DocumentId {
    DocumentId::new(id).unwrap()
}

fn event(
    source: InputSourceId,
    generation: EndpointGeneration,
    sequence: u64,
    payload: InputPayload,
) -> CanonicalInputEvent {
    CanonicalInputEvent {
        metadata: InputMetadata {
            source,
            device: DeviceId(1),
            generation,
            sequence: InputSequence(sequence),
            timestamp: InputTimestamp(sequence),
        },
        payload,
    }
}

fn pointer(phase: PointerPhase, x: f32, y: f32) -> InputPayload {
    InputPayload::Pointer(PointerInput {
        pointer_id: PointerId(42),
        ..PointerInput::mouse(phase, x, y)
    })
}

/// A numeric field shows a text beam over its text, but its spinner is a
/// button: the default arrow there.
#[test]
fn a_number_input_spinner_shows_the_default_cursor() {
    let mut context = crate::tests::context();
    let doc = document(18);
    let source = InputSourceId(22);
    let generation = EndpointGeneration(1);
    context.bind_input_source(source, generation, doc).unwrap();
    let input = context
        .create_component(doc, crate::NumberInput::new(4.0).range(0.0, 10.0))
        .unwrap()
        .stable_id();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        input,
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 160.0,
            height: 32.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    let work = context.take_system_work();
    context.resolve_styles(&work.style).unwrap();
    context
        .shape_text(&work.text, &mut nana_ui_runtime::MeasureTextShaper)
        .unwrap();
    context.rebuild_hit_test(doc);
    let increment =
        match nana_ui_runtime::__framework::world_text_input_geometry(context.world(), input) {
            Some(nana_ui_runtime::TextInputGeometry {
                steppers: Some(steppers),
                ..
            }) => steppers.increment,
            other => panic!("expected spinner geometry, got {other:?}"),
        };
    let mut services = HeadlessHostServices::new();
    let mut at = |sequence, x, y, services: &mut HeadlessHostServices| {
        context
            .route_input(
                &event(
                    source,
                    generation,
                    sequence,
                    pointer(PointerPhase::Move, x, y),
                ),
                services,
                None,
            )
            .unwrap();
        services.cursor()
    };
    // unfocused, the field drags sideways from its text
    assert_eq!(at(1, 8.0, 16.0, &mut services), CursorIcon::EwResize);
    assert_eq!(
        at(
            2,
            increment.x + increment.width / 2.0,
            increment.y + increment.height / 2.0,
            &mut services,
        ),
        CursorIcon::Default
    );
    assert_eq!(at(3, 8.0, 16.0, &mut services), CursorIcon::EwResize);
    // focused, its text is for typing
    assert!(context.focus_node(doc, input).unwrap());
    let mut at = |sequence, x, y, services: &mut HeadlessHostServices| {
        context
            .route_input(
                &event(
                    source,
                    generation,
                    sequence,
                    pointer(PointerPhase::Move, x, y),
                ),
                services,
                None,
            )
            .unwrap();
        services.cursor()
    };
    assert_eq!(at(4, 9.0, 16.0, &mut services), CursorIcon::Text);
}

#[test]
fn continuous_number_input_preserves_fractions_through_commit_step_and_revert() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(
            document,
            NumberInput::continuous(0.5)
                .range(-1.0, 1.0)
                .step(0.25)
                .precision(0),
        )
        .unwrap();
    assert_eq!(context.read(input, NumberInput::value).unwrap(), 0.5);
    assert!(NumberInput::set_value(&mut context, input, 0.123456789123).unwrap());
    assert_eq!(
        context
            .read(input, |field| field.state.value.clone())
            .unwrap(),
        "0.123456789123"
    );
    assert!(!NumberInput::step_value_in(&mut context, input, 0).unwrap());
    assert!(NumberInput::step_value_in(&mut context, input, 1).unwrap());
    assert_eq!(
        context.read(input, NumberInput::value).unwrap(),
        0.373456789123
    );
    assert_eq!(
        context
            .world()
            .accessibility(input.stable_id())
            .unwrap()
            .numeric_step,
        Some(0.25)
    );
    context
        .update_component(input, |field, _| {
            field.state.replace_value("0.000000123456789");
        })
        .unwrap();
    assert!(NumberInput::commit(&mut context, input).unwrap());
    assert_eq!(
        context.read(input, NumberInput::value).unwrap(),
        0.000000123456789
    );
    context
        .update_component(input, |field, _| {
            field.state.replace_value("-");
        })
        .unwrap();
    NumberInput::commit(&mut context, input).unwrap();
    assert_eq!(
        context
            .read(input, |field| field.state.value.parse::<f64>().unwrap())
            .unwrap(),
        0.000000123456789
    );
    let mut focus = MutationQueue::new();
    focus.request_focus(document, Some(input.stable_id()));
    context.commit_mutations(focus).unwrap();
    context
        .update_component(input, |field, _| {
            field.state.replace_value("uncommitted");
        })
        .unwrap();
    assert!(NumberInput::revert_focused(&mut context, document).unwrap());
    assert_eq!(
        context
            .read(input, |field| field.state.value.parse::<f64>().unwrap())
            .unwrap(),
        0.000000123456789
    );
    NumberInput::set_value(&mut context, input, 2.0).unwrap();
    assert_eq!(context.read(input, NumberInput::value).unwrap(), 1.0);
    assert_eq!(
        NumberInput::new(0.5).value(),
        1.0,
        "discrete defaults remain compatible"
    );
}

#[test]
fn a_number_input_builder_normalizes_against_its_finished_rules() {
    let tenth = NumberInput::new(0.0).range(0.1, 5.0).step(0.1).precision(1);
    assert_eq!((tenth.value(), tenth.state.value.as_ref()), (0.1, "0.1"));
    let quarter = NumberInput::new(0.0)
        .range(0.25, 1.0)
        .step(0.25)
        .precision(2);
    assert_eq!(
        (quarter.value(), quarter.state.value.as_ref()),
        (0.25, "0.25")
    );
}

#[test]
fn number_input_steps_from_the_value_published_by_the_application() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(
            document,
            NumberInput::new(1.0)
                .range(0.0, 10.0)
                .step(0.5)
                .precision(1),
        )
        .unwrap();
    context
        .update_component(input, |input, _| {
            input.assign(7.0);
        })
        .unwrap();
    assert!(NumberInput::step_value_in(&mut context, input, 1).unwrap());
    assert_eq!(context.read(input, NumberInput::value).unwrap(), 7.5);
    let nodes = context.world().project_accessibility(document);
    assert_eq!(nodes[0].numeric_value, Some(7.5));
}
