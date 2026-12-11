//! The capture phase: an event the program claims before dispatch reaches no
//! control, and the release and cancel of a claimed press follow it.

use std::sync::{Arc, Mutex};

use nana_ui_input::{CommittedText, InputClaim};

use super::*;
use crate::{
    Activate, Button, LayoutBox, MutationQueue, ScrollAxes, ScrollView, SecondaryPress, TableCell,
    TextInput,
};

fn place(context: &mut AppContext, node: StableNodeId, x: f32, y: f32, width: f32, height: f32) {
    let mut layout = MutationQueue::new();
    layout.write_layout(
        node,
        LayoutBox {
            x,
            y,
            width,
            height,
        },
    );
    context.commit_mutations(layout).unwrap();
}

/// A "Build" button at (10, 20) that reads "Running" once activated.
fn button(context: &mut AppContext, document: DocumentId) -> crate::Entity<Button> {
    let button = context
        .create_component(document, Button::new("Build"))
        .unwrap();
    context
        .on(button, |button, _event: &Activate, _cx| {
            button.label = "Running".into();
        })
        .unwrap();
    place(context, button.stable_id(), 10.0, 20.0, 120.0, 32.0);
    context.take_system_work();
    context.rebuild_hit_test(document);
    button
}

fn mouse(phase: PointerPhase, button: i16, x: f32, y: f32) -> InputPayload {
    let buttons = match (phase, button) {
        (PointerPhase::Down, 0) => 1,
        (PointerPhase::Down, 2) => 2,
        _ => 0,
    };
    InputPayload::Pointer(PointerInput {
        pointer_id: PointerId(1),
        button,
        buttons,
        ..PointerInput::mouse(phase, x, y)
    })
}

fn key(logical: &'static str, state: KeyState) -> InputPayload {
    InputPayload::Key(KeyInput::named(
        logical,
        logical,
        state,
        InputModifiers::default(),
    ))
}

/// Run `payload` through the capture phase as a host does: claim it when
/// `claim` is set and the router offers it, then route it with the answer.
fn route(
    adapter: &mut TestInput,
    context: &mut AppContext,
    document: DocumentId,
    payload: InputPayload,
    claim: bool,
) -> (CanonicalInputEvent, InputRouteOutcome) {
    let event = adapter.source(context, document).stamp(payload);
    let offered = context.probe_input(&event).is_some();
    let claim = if claim && offered {
        InputClaim::Claim
    } else {
        InputClaim::Pass
    };
    let outcome = context
        .route_input_with_claim(&event, claim, &mut adapter.services, None)
        .unwrap();
    (event, outcome)
}

#[test]
fn a_claimed_press_never_activates_and_its_release_is_claimed() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let button = button(&mut context, document);
    let mut adapter = TestInput::default();

    // The probe sees what the press is over and changes nothing.
    let event =
        adapter
            .source(&mut context, document)
            .stamp(mouse(PointerPhase::Down, 0, 30.0, 30.0));
    let counters = context.input_counters();
    let probe = context.probe_input(&event).expect("a press is offered");
    assert_eq!(probe.pointer_hit, Some(button.stable_id()));
    assert_eq!(context.input_counters(), counters);
    let down = context
        .route_input_with_claim(&event, InputClaim::Claim, &mut adapter.services, None)
        .unwrap();
    assert!(down.claimed && down.handled && down.prevent_default);
    assert_eq!(down.pointer_hit, Some(button.stable_id()));
    assert_eq!(
        context
            .world()
            .pointer_press(document, down.pointer_id.unwrap()),
        None
    );
    assert_eq!(
        context.world().focused(document),
        None,
        "a claimed press focuses nothing"
    );
    // Hover still follows the pointer.
    assert_eq!(
        context
            .world()
            .pointer_hover(document, down.pointer_id.unwrap()),
        Some(button.stable_id())
    );

    // Moves are not offered and route as hover.
    let (_, moved) = route(
        &mut adapter,
        &mut context,
        document,
        mouse(PointerPhase::Move, 0, 32.0, 30.0),
        true,
    );
    assert!(!moved.claimed);
    // The release is not offered either; it is claimed because its press was.
    let up_event =
        adapter
            .source(&mut context, document)
            .stamp(mouse(PointerPhase::Up, 0, 32.0, 30.0));
    assert!(context.probe_input(&up_event).is_none());
    let up = context
        .route_input_with_claim(&up_event, InputClaim::Pass, &mut adapter.services, None)
        .unwrap();
    assert!(up.claimed);
    assert_eq!(up.disposition(), InputDisposition::CLAIMED);
    assert_eq!(context.world().text(button.stable_id()), Some("Build"));

    // The next press is the program's to decide again: passed, it activates.
    let (_, down) = route(
        &mut adapter,
        &mut context,
        document,
        mouse(PointerPhase::Down, 0, 30.0, 30.0),
        false,
    );
    let (_, up) = route(
        &mut adapter,
        &mut context,
        document,
        mouse(PointerPhase::Up, 0, 30.0, 30.0),
        false,
    );
    assert!(!down.claimed && !up.claimed);
    assert_eq!(context.world().text(button.stable_id()), Some("Running"));
}

#[test]
fn a_host_cancel_of_a_claimed_press_is_claimed_and_leaves_nothing_pressed() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let button = button(&mut context, document);
    let mut adapter = TestInput::default();

    let (_, down) = route(
        &mut adapter,
        &mut context,
        document,
        mouse(PointerPhase::Down, 0, 30.0, 30.0),
        true,
    );
    assert!(down.claimed);
    // A host cancel names no button.
    let (_, cancel) = route(
        &mut adapter,
        &mut context,
        document,
        mouse(PointerPhase::Cancel, -1, 30.0, 30.0),
        true,
    );
    assert!(cancel.claimed && cancel.prevent_default);
    let local = down.pointer_id.unwrap();
    assert_eq!(context.world().pointer_press(document, local), None);
    assert_eq!(context.world().pointer_capture(document, local), None);
    // A release after the cancel belongs to no claimed press.
    let (_, stray) = route(
        &mut adapter,
        &mut context,
        document,
        mouse(PointerPhase::Up, 0, 30.0, 30.0),
        false,
    );
    assert!(!stray.claimed);
    assert_eq!(context.world().text(button.stable_id()), Some("Build"));

    let (_, down) = route(
        &mut adapter,
        &mut context,
        document,
        mouse(PointerPhase::Down, 0, 30.0, 30.0),
        false,
    );
    let (_, up) = route(
        &mut adapter,
        &mut context,
        document,
        mouse(PointerPhase::Up, 0, 30.0, 30.0),
        false,
    );
    assert!(!down.claimed && !up.claimed);
    assert_eq!(context.world().text(button.stable_id()), Some("Running"));
}

#[test]
fn a_claimed_wheel_does_not_scroll() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let scroll = context
        .create_component(document, ScrollView::new(ScrollAxes::Vertical))
        .unwrap();
    let cell = context
        .create_component(document, TableCell::new("row"))
        .unwrap();
    context.append_child(scroll, cell).unwrap();
    place(&mut context, scroll.stable_id(), 0.0, 0.0, 200.0, 80.0);
    place(&mut context, cell.stable_id(), 0.0, 0.0, 180.0, 300.0);
    context.take_system_work();
    context.rebuild_hit_test(document);
    let mut adapter = TestInput::default();
    let wheel = || {
        InputPayload::Wheel(WheelInput {
            pointer_id: PointerId(1),
            x: 10.0,
            y: 10.0,
            delta_x: 0.0,
            delta_y: -1.0,
            unit: WheelUnit::Lines,
            modifiers: InputModifiers::default(),
        })
    };
    let offset =
        |context: &AppContext| context.world().scroll_offset(scroll.stable_id()).unwrap().y;

    let (_, claimed) = route(&mut adapter, &mut context, document, wheel(), true);
    assert!(claimed.claimed && claimed.pointer_hit.is_some());
    context.advance_animations(context.animation_now() + Duration::from_millis(180));
    assert_eq!(offset(&context), 0.0);

    let (_, passed) = route(&mut adapter, &mut context, document, wheel(), false);
    assert!(!passed.claimed && passed.prevent_default);
    context.advance_animations(context.animation_now() + Duration::from_millis(180));
    assert_eq!(offset(&context), 60.0);
}

#[test]
fn a_claimed_key_neither_activates_the_focused_button_nor_types() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let button = button(&mut context, document);
    assert!(context.focus_node(document, button.stable_id()).unwrap());
    let mut adapter = TestInput::default();

    for payload in [
        key("Enter", KeyState::Pressed),
        key("Enter", KeyState::Released),
    ] {
        let event = adapter.source(&mut context, document).stamp(payload);
        let probe = context.probe_input(&event).expect("keys are offered");
        assert_eq!(
            (probe.pointer_hit, probe.focused),
            (None, Some(button.stable_id()))
        );
        let outcome = context
            .route_input_with_claim(&event, InputClaim::Claim, &mut adapter.services, None)
            .unwrap();
        assert!(outcome.claimed);
    }
    assert_eq!(context.world().text(button.stable_id()), Some("Build"));
    // Passed, the same key activates it.
    let (_, passed) = route(
        &mut adapter,
        &mut context,
        document,
        key("Enter", KeyState::Pressed),
        false,
    );
    assert!(!passed.claimed);
    assert_eq!(context.world().text(button.stable_id()), Some("Running"));

    // The text a claimed press typed is dropped, as a handled key's is.
    let input = context
        .create_component(document, TextInput::new("ab"))
        .unwrap();
    place(&mut context, input.stable_id(), 10.0, 80.0, 180.0, 28.0);
    assert!(context.focus_node(document, input.stable_id()).unwrap());
    let (pressed, outcome) = route(
        &mut adapter,
        &mut context,
        document,
        key("c", KeyState::Pressed),
        true,
    );
    assert!(outcome.claimed);
    let text = adapter
        .source(&mut context, document)
        .stamp(InputPayload::Text(CommittedText {
            text: "c".into(),
            key: Some(pressed.metadata.sequence),
        }));
    let typed = context
        .route_input_with_claim(&text, InputClaim::Pass, &mut adapter.services, None)
        .unwrap();
    assert!(typed.prevent_default && !typed.claimed);
    assert_eq!(
        context
            .world()
            .text_input(input.stable_id())
            .map(|state| state.value),
        Some("ab")
    );
    // Passed, the next press types.
    let (pressed, _) = route(
        &mut adapter,
        &mut context,
        document,
        key("d", KeyState::Pressed),
        false,
    );
    let text = adapter
        .source(&mut context, document)
        .stamp(InputPayload::Text(CommittedText {
            text: "d".into(),
            key: Some(pressed.metadata.sequence),
        }));
    context
        .route_input_with_claim(&text, InputClaim::Pass, &mut adapter.services, None)
        .unwrap();
    assert_ne!(
        context
            .world()
            .text_input(input.stable_id())
            .map(|state| state.value),
        Some("ab")
    );
}

#[test]
fn a_claimed_secondary_press_opens_no_context_menu() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let button = button(&mut context, document);
    let presses = Arc::new(Mutex::new(0));
    let observed = Arc::clone(&presses);
    context
        .on(button, move |_button, _press: &SecondaryPress, _cx| {
            *observed.lock().unwrap() += 1;
        })
        .unwrap();
    let mut adapter = TestInput::default();

    let (_, down) = route(
        &mut adapter,
        &mut context,
        document,
        mouse(PointerPhase::Down, 2, 30.0, 30.0),
        true,
    );
    let (_, up) = route(
        &mut adapter,
        &mut context,
        document,
        mouse(PointerPhase::Up, 2, 30.0, 30.0),
        false,
    );
    assert!(down.claimed && up.claimed);
    assert_eq!(down.pointer_hit, Some(button.stable_id()));
    assert_eq!(*presses.lock().unwrap(), 0);

    // Passed, the same press asks for the context menu.
    let (_, down) = route(
        &mut adapter,
        &mut context,
        document,
        mouse(PointerPhase::Down, 2, 30.0, 30.0),
        false,
    );
    assert!(!down.claimed);
    assert_eq!(*presses.lock().unwrap(), 1);
}
