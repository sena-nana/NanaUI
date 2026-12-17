use std::sync::{Arc, Mutex};

use nana_ui_core::{LayoutStyle, OverflowSpec};

use super::*;
use crate::{
    ActionMenu, ActionMenuItem, Activate, Button, Card, Dialog, Entity, LayoutBox,
    MeasureTextShaper, ModalSlots, MutationQueue, NodeKind, NodeStyle, OverlayHost,
    OverlayHostState, ScrollAxes, ScrollMetrics, ScrollView, SegmentedControl, SegmentedOption,
    SegmentedSelectionRequested, TableCell, Text, TextArea, TextChanged, TextInput, TextSelection,
    UserSelectSpec,
};

fn wheel(x: f32, y: f32, delta_y: f32) -> Gesture {
    wheel_fixture! {
        x,
        y,
        delta_x: 0.0,
        delta_y,
        line_delta: true,
        modifiers: InputModifiers::default(),
    }
}

fn focused_untyped_text_input(
    context: &mut AppContext,
    value: &str,
) -> (DocumentId, crate::StableNodeId) {
    let document = DocumentId::new(1).unwrap();
    let id = crate::StableNodeId::new(1).unwrap();
    let mut create = MutationQueue::new();
    create.create(
        id,
        document,
        crate::NodeKind::Element {
            tag: "input".into(),
        },
    );
    create.set_interaction(
        id,
        crate::InteractionState {
            pointer_events: true,
            focusable: true,
        },
    );
    create.set_text_input(id, Some(crate::TextInputState::new(value)));
    create.set_accessibility(
        id,
        crate::AccessibilityState {
            role: crate::AccessibilityRole::TextInput,
            editable: true,
            ..crate::AccessibilityState::default()
        },
    );
    create.request_focus(document, Some(id));
    context.commit_mutations(create).unwrap();
    (document, id)
}

fn pointer(phase: PointerPhase, x: f32, y: f32) -> Gesture {
    pointer_with(phase, x, y, false)
}

fn pointer_with(phase: PointerPhase, x: f32, y: f32, activation_click: bool) -> Gesture {
    pointer_fixture! {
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
    }
}

#[test]
fn pointer_release_activates_the_retained_hit_target() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let button = context
        .create_component(document, Button::new("Build"))
        .unwrap();
    context
        .on(button, |button, _event: &Activate, _cx| {
            button.label = "Running".into();
        })
        .unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        button.stable_id(),
        LayoutBox {
            x: 10.0,
            y: 20.0,
            width: 120.0,
            height: 32.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.take_system_work();
    context.rebuild_hit_test(document);

    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Down, 30.0, 30.0)
            )
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Up, 30.0, 30.0)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().text(button.stable_id()), Some("Running"));
}

#[test]
fn text_area_resize_routes_grip_drag_cancel_and_park_without_editing_text() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(
            document,
            TextArea::new("retained text")
                .height(100.0)
                .resize_vertical(true),
        )
        .unwrap();
    let viewport = crate::LayoutViewport::new(320.0, 500.0);
    context.resolve_styles(&[area.stable_id()]).unwrap();
    context
        .shape_text(&[area.stable_id()], &mut MeasureTextShaper)
        .unwrap();
    context.layout_document(document, viewport).unwrap();
    context.rebuild_hit_test(document);
    let Some(grip) = context
        .world()
        .text_input_geometry(area.stable_id())
        .and_then(|g| g.resize_grip)
    else {
        panic!("resize grip must be projected")
    };
    let x = grip.x + grip.width / 2.0;
    let y = grip.y + grip.height / 2.0;
    let initial = context.world().layout_box(area.stable_id()).unwrap().height;
    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch(&mut context, document, &pointer(PointerPhase::Down, x, y))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        context.world().pointer_capture(document, 1),
        Some(area.stable_id())
    );
    adapter
        .dispatch(
            &mut context,
            document,
            &pointer(PointerPhase::Move, x, y + 45.0),
        )
        .unwrap();
    context.layout_document(document, viewport).unwrap();
    assert!(
        (context.world().layout_box(area.stable_id()).unwrap().height - initial - 45.0).abs()
            < 0.01
    );
    adapter
        .dispatch(
            &mut context,
            document,
            &pointer(PointerPhase::Cancel, x, y + 45.0),
        )
        .unwrap();
    context.layout_document(document, viewport).unwrap();
    context.rebuild_hit_test(document);
    assert_eq!(
        context.world().layout_box(area.stable_id()).unwrap().height,
        initial
    );
    assert_eq!(context.world().pointer_capture(document, 1), None);
    context.resolve_styles(&[area.stable_id()]).unwrap();
    adapter
        .dispatch(&mut context, document, &pointer(PointerPhase::Down, x, y))
        .unwrap();
    context
        .update_text_area_resize(document, 1, x, y + 30.0)
        .unwrap();
    let other = context
        .create_component(document, Button::new("other capture"))
        .unwrap();
    let mut steal = MutationQueue::new();
    steal.capture_pointer(1, other.stable_id());
    context.commit_mutations(steal).unwrap();
    assert!(context.end_text_area_resize(document, 1, false).unwrap());
    assert_eq!(
        context.world().pointer_capture(document, 1),
        Some(other.stable_id())
    );
    context.remove_view(other).unwrap();
    context.resolve_styles(&[area.stable_id()]).unwrap();
    context.layout_document(document, viewport).unwrap();
    context.rebuild_hit_test(document);
    assert_eq!(
        context.world().layout_box(area.stable_id()).unwrap().height,
        initial
    );
    adapter
        .dispatch(&mut context, document, &pointer(PointerPhase::Down, x, y))
        .unwrap();
    let mut queue = MutationQueue::new();
    queue.park_subtree(area.stable_id());
    context.commit_mutations(queue).unwrap();
    assert!(
        !context
            .update_text_area_resize(document, 1, x, y + 70.0)
            .unwrap()
    );
    assert_eq!(context.world().pointer_capture(document, 1), None);
    assert_eq!(
        context.read(area, |area| area.state.value.clone()).unwrap(),
        "retained text"
    );
}

#[test]
fn macos_activation_click_does_not_activate_the_hit_target() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let button = context
        .create_component(document, Button::new("Build"))
        .unwrap();
    context
        .on(button, |button, _event: &Activate, _cx| {
            button.label = "Running".into();
        })
        .unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        button.stable_id(),
        LayoutBox {
            x: 10.0,
            y: 20.0,
            width: 120.0,
            height: 32.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.take_system_work();
    context.rebuild_hit_test(document);

    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer_with(PointerPhase::Down, 30.0, 30.0, true)
            )
            .unwrap()
            .prevent_default
    );
    let _ = adapter.dispatch(
        &mut context,
        document,
        &pointer_with(PointerPhase::Up, 30.0, 30.0, true),
    );
    assert_eq!(context.world().text(button.stable_id()), Some("Build"));
}

#[test]
fn a_right_button_press_dispatches_a_secondary_press_without_activating() {
    use crate::SecondaryPress;
    use std::sync::{Arc, Mutex};

    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let button = context
        .create_component(document, Button::new("Build"))
        .unwrap();
    let presses = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&presses);
    context
        .on(button, move |_button, press: &SecondaryPress, _cx| {
            observed.lock().unwrap().push(*press);
        })
        .unwrap();
    context
        .on(button, |button, _event: &Activate, _cx| {
            button.label = "Running".into();
        })
        .unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        button.stable_id(),
        LayoutBox {
            x: 10.0,
            y: 20.0,
            width: 120.0,
            height: 32.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.take_system_work();
    context.rebuild_hit_test(document);

    let mut adapter = TestInput::default();
    let mut secondary = pointer(PointerPhase::Down, 30.0, 30.0);
    if let Gesture::Event(InputPayload::Pointer(PointerInput { button, .. })) = &mut secondary {
        *button = 2;
    }
    assert!(
        adapter
            .dispatch(&mut context, document, &secondary)
            .unwrap()
            .prevent_default
    );
    let press = *presses
        .lock()
        .unwrap()
        .first()
        .expect("one secondary press");
    assert_eq!(press.target, button.stable_id());
    assert_eq!((press.x, press.y), (30.0, 30.0));
    assert!(!press.keyboard);
    assert_eq!(press.focus, None, "a pointer press names no item to focus");

    // The release must not activate: no press was recorded for button 2.
    let mut release = pointer(PointerPhase::Up, 30.0, 30.0);
    if let Gesture::Event(InputPayload::Pointer(PointerInput { button, .. })) = &mut release {
        *button = 2;
    }
    adapter.dispatch(&mut context, document, &release).unwrap();
    assert_eq!(context.world().text(button.stable_id()), Some("Build"));
}

/// A press moves the focus to the text input it hits and shows it there, as
/// the web's `:focus-visible` holds for an element that takes typing. A
/// pressed button, or read-only field, is focused without saying so.
#[test]
fn pointer_down_moves_focus_to_the_hit_text_input() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let button = context
        .create_component(document, Button::new("Other"))
        .unwrap();
    let input = context
        .create_component(document, TextInput::new("NanaUI"))
        .unwrap();
    let read_only = context
        .create_component(document, TextInput::new("fixed").read_only(true))
        .unwrap();
    assert!(context.focus_node(document, button.stable_id()).unwrap());
    let mut layout = MutationQueue::new();
    for (node, y) in [
        (button.stable_id(), 0.0),
        (input.stable_id(), 40.0),
        (read_only.stable_id(), 80.0),
    ] {
        layout.write_layout(
            node,
            LayoutBox {
                x: 0.0,
                y,
                width: 160.0,
                height: 32.0,
            },
        );
    }
    context.commit_mutations(layout).unwrap();
    context.take_system_work();
    context.rebuild_hit_test(document);

    let mut adapter = TestInput::default();
    for (y, target, shown) in [
        (52.0, input.stable_id(), true),
        (12.0, button.stable_id(), false),
        (92.0, read_only.stable_id(), false),
    ] {
        assert!(
            adapter
                .dispatch(
                    &mut context,
                    document,
                    &pointer(PointerPhase::Down, 24.0, y)
                )
                .unwrap()
                .prevent_default
        );
        adapter
            .dispatch(&mut context, document, &pointer(PointerPhase::Up, 24.0, y))
            .unwrap();
        assert_eq!(context.world().focused(document), Some(target));
        assert_eq!(
            context.world().focus_visible(document),
            shown.then_some(target)
        );
    }
}

#[test]
fn focused_textarea_caret_uses_text_color_and_clears_on_outside_press() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let editor = context
        .create_component(document, TextArea::new("draft"))
        .unwrap();
    let surface = context.create_component(document, Card::new()).unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        editor.stable_id(),
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 72.0,
        },
    );
    layout.write_layout(
        surface.stable_id(),
        LayoutBox {
            x: 0.0,
            y: 90.0,
            width: 200.0,
            height: 80.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    assert!(context.focus_node(document, editor.stable_id()).unwrap());
    let work = context.take_system_work();
    context.world_mut().resolve_styles(&work.style).unwrap();
    context
        .world_mut()
        .shape_text(&work.text, &mut MeasureTextShaper)
        .unwrap();
    context.rebuild_hit_test(document);

    let Some(crate::TextInputGeometry {
        caret, caret_color, ..
    }) = context.world().text_input_geometry(editor.stable_id())
    else {
        panic!("expected text input geometry");
    };
    let palette = nana_ui_core::SemanticPalette::dark();
    assert!(caret.is_some());
    assert_eq!(caret_color, palette.text.as_rgba_array());
    assert_ne!(caret_color, palette.accent.as_rgba_array());

    TestInput::default()
        .dispatch(
            &mut context,
            document,
            &pointer(PointerPhase::Down, 24.0, 120.0),
        )
        .unwrap();
    assert_eq!(context.world().focused(document), None);
    assert!(matches!(
        context.world().text_input_geometry(editor.stable_id()),
        Some(crate::TextInputGeometry { caret: None, .. })
    ));

    assert!(context.focus_node(document, editor.stable_id()).unwrap());
    TestInput::default()
        .dispatch(
            &mut context,
            document,
            &pointer(PointerPhase::Down, 400.0, 400.0),
        )
        .unwrap();
    assert_eq!(context.world().focused(document), None);
}

#[test]
fn segmented_pointer_lease_consumes_release_and_only_requests_on_inside_up() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let control = context
        .create_component(document, SegmentedControl::new())
        .unwrap();
    let first = context
        .create_detached_component(document, SegmentedOption::new("Code"))
        .unwrap();
    let second = context
        .create_detached_component(document, SegmentedOption::new("Preview"))
        .unwrap();
    context
        .set_segmented_options(control, vec![first, second], Some(first))
        .unwrap();
    let requests = Arc::new(Mutex::new(0));
    let observed = Arc::clone(&requests);
    context
        .on(
            control,
            move |_control, _event: &SegmentedSelectionRequested, _cx| {
                *observed.lock().unwrap() += 1;
            },
        )
        .unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        control.stable_id(),
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 180.0,
            height: 32.0,
        },
    );
    layout.write_layout(
        first.stable_id(),
        LayoutBox {
            x: 4.0,
            y: 3.0,
            width: 70.0,
            height: 26.0,
        },
    );
    layout.write_layout(
        second.stable_id(),
        LayoutBox {
            x: 76.0,
            y: 3.0,
            width: 70.0,
            height: 26.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.rebuild_hit_test(document);
    let mut adapter = TestInput::default();

    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Down, 90.0, 12.0)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().focused(document), Some(second.stable_id()));
    assert_eq!(
        context
            .read(control, SegmentedControl::focus_target)
            .unwrap(),
        Some(second.stable_id())
    );
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Cancel, 90.0, 12.0)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(*requests.lock().unwrap(), 0);

    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Down, 20.0, 12.0)
            )
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Up, 140.0, 12.0)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(*requests.lock().unwrap(), 0);
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Down, 20.0, 12.0)
            )
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Up, 20.0, 12.0)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(*requests.lock().unwrap(), 1);
    assert!(context.read(first, SegmentedOption::selected).unwrap());
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Down, 20.0, 12.0)
            )
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Cancel, 20.0, 12.0)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(*requests.lock().unwrap(), 1);
}

#[test]
fn document_tab_order_uses_one_roving_entry_and_wraps_both_directions() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let before = context
        .create_component(document, Button::new("Before"))
        .unwrap();
    let control = context
        .create_component(document, SegmentedControl::new())
        .unwrap();
    let first = context
        .create_detached_component(document, SegmentedOption::new("Code"))
        .unwrap();
    let second = context
        .create_detached_component(document, SegmentedOption::new("Preview"))
        .unwrap();
    let after = context
        .create_component(document, Button::new("After"))
        .unwrap();
    context
        .set_segmented_options(control, vec![first, second], Some(first))
        .unwrap();
    context.focus_node(document, before.stable_id()).unwrap();
    let tab = |shift| {
        key_fixture! {
            pressed: true,
            key: "Tab".into(),
            text: None,
            code: "Tab".into(),
            repeat: false,
            modifiers: InputModifiers {
                shift,
                ..InputModifiers::default()
            },
        }
    };
    let mut adapter = TestInput::default();
    for expected in [first.stable_id(), after.stable_id(), before.stable_id()] {
        assert!(
            adapter
                .dispatch(&mut context, document, &tab(false))
                .unwrap()
                .prevent_default
        );
        assert_eq!(context.world().focused(document), Some(expected));
    }
    assert!(
        adapter
            .dispatch(&mut context, document, &tab(true))
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().focused(document), Some(after.stable_id()));
    assert!(context.focus_node(document, second.stable_id()).unwrap());
}

#[test]
fn focused_runtime_text_uses_keyboard_and_ime_state() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(document, TextInput::new("Nana"))
        .unwrap();
    assert!(context.focus_node(document, input.stable_id()).unwrap());
    let key = |key: &str| {
        key_fixture! {
            pressed: true,
            key: key.into(),
            text: (key.chars().count() == 1).then(|| key.into()),
            code: key.into(),
            repeat: false,
            modifiers: InputModifiers::default(),
        }
    };

    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch(&mut context, document, &key("U"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().text(input.stable_id()), Some("NanaU"));
    assert!(
        adapter
            .dispatch_ime(
                &mut context,
                document,
                &CompositionInput::Update {
                    text: "你".into(),
                    selection: None,
                },
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        context.world().ime(input.stable_id()).map(|ime| ime.text),
        Some("你")
    );
    assert!(
        adapter
            .dispatch_ime(
                &mut context,
                document,
                &CompositionInput::Commit("你".into())
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().text(input.stable_id()), Some("NanaU你"));
    assert_eq!(context.world().ime(input.stable_id()), None);
    assert!(
        adapter
            .dispatch(&mut context, document, &key("Backspace"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().text(input.stable_id()), Some("NanaU"));
}

#[test]
fn clipboard_shortcuts_move_text_between_the_editor_and_the_pasteboard() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(document, TextInput::new("Nana"))
        .unwrap();
    assert!(context.focus_node(document, input.stable_id()).unwrap());

    let mut adapter = TestInput::default();
    let primary = |key: &str| {
        key_fixture! {
            pressed: true,
            key: key.into(),
            text: None,
            code: key.into(),
            repeat: false,
            modifiers: InputModifiers {
                control: true,
                ..InputModifiers::default()
            },
        }
    };

    // Nothing is selected yet, so a copy must not clear the pasteboard.
    assert!(
        !adapter
            .dispatch(&mut context, document, &primary("c"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(adapter.clipboard(), None);

    assert!(
        adapter
            .dispatch(&mut context, document, &primary("a"))
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(&mut context, document, &primary("x"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().text(input.stable_id()), Some(""));
    assert_eq!(adapter.clipboard(), Some("Nana"));

    assert!(
        adapter
            .dispatch(&mut context, document, &primary("v"))
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(&mut context, document, &primary("v"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().text(input.stable_id()), Some("NanaNana"));

    assert!(
        adapter
            .dispatch(&mut context, document, &primary("a"))
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(&mut context, document, &primary("c"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().text(input.stable_id()), Some("NanaNana"));
    assert_eq!(adapter.clipboard(), Some("NanaNana"));
}

fn document_text_pointer(phase: PointerPhase, x: f32, y: f32) -> Gesture {
    pointer_fixture! {
        phase,
        pointer_id: 7,
        pointer_type: PointerType::Mouse,
        x,
        y,
        screen_x: x,
        screen_y: y,
        button: 0,
        buttons: u16::from(phase != PointerPhase::Up),
        pressure: 1.0,
        tangential_pressure: 0.0,
        tilt_x: 0,
        tilt_y: 0,
        twist: 0,
        is_primary: true,
        activation_click: false,
        modifiers: InputModifiers::default(),
    }
}

fn mount_document_text(
    context: &mut AppContext,
    value: &str,
    user_select: UserSelectSpec,
) -> (DocumentId, crate::StableNodeId) {
    let document = DocumentId::new(1).unwrap();
    let mut style = NodeStyle::default();
    Arc::make_mut(&mut style.layout).user_select = Some(user_select);
    let label = context
        .create_component(document, Text::new(value).style(style))
        .unwrap();
    let node = label.stable_id();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        node,
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 32.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.resolve_styles(&[node]).unwrap();
    (document, node)
}

#[expect(
    clippy::too_many_arguments,
    reason = "test helper: fixture plus one pointer event"
)]
fn dispatch_document_pointer(
    adapter: &mut TestInput,
    context: &mut AppContext,
    document: DocumentId,
    shaper: &mut MeasureTextShaper,
    phase: PointerPhase,
    x: f32,
    y: f32,
    millis: u64,
) {
    adapter
        .dispatch_with_shaper(
            context,
            document,
            &document_text_pointer(phase, x, y),
            Duration::from_millis(millis),
            Some(shaper),
        )
        .unwrap();
}

fn copy_shortcut() -> Gesture {
    key_fixture! {
        pressed: true,
        key: "c".into(),
        text: None,
        code: "c".into(),
        repeat: false,
        modifiers: InputModifiers {
            control: true,
            ..InputModifiers::default()
        },
    }
}

#[test]
fn user_select_text_drag_copies_and_empty_or_none_leave_the_pasteboard() {
    let primary = |key: &str| {
        key_fixture! {
            pressed: true,
            key: key.into(),
            text: None,
            code: key.into(),
            repeat: false,
            modifiers: InputModifiers {
                control: true,
                ..InputModifiers::default()
            },
        }
    };

    let mut context = AppContext::new();
    let (document, node) = mount_document_text(&mut context, "Hello copy", UserSelectSpec::Text);
    let mut shaper = MeasureTextShaper;
    let mut adapter = TestInput::with_clipboard("keep-me");
    dispatch_document_pointer(
        &mut adapter,
        &mut context,
        document,
        &mut shaper,
        PointerPhase::Down,
        2.0,
        16.0,
        1_000,
    );
    dispatch_document_pointer(
        &mut adapter,
        &mut context,
        document,
        &mut shaper,
        PointerPhase::Move,
        380.0,
        16.0,
        1_010,
    );
    dispatch_document_pointer(
        &mut adapter,
        &mut context,
        document,
        &mut shaper,
        PointerPhase::Up,
        380.0,
        16.0,
        1_020,
    );
    assert_eq!(
        context.document_selected_text(document).as_deref(),
        Some("Hello copy")
    );
    assert!(
        adapter
            .dispatch(&mut context, document, &primary("c"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(adapter.clipboard(), Some("Hello copy"));
    assert!(
        !adapter
            .dispatch(&mut context, document, &primary("x"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().text(node), Some("Hello copy"));

    let mut none_context = AppContext::new();
    let (none_document, _) =
        mount_document_text(&mut none_context, "Hello copy", UserSelectSpec::None);
    let mut none_shaper = MeasureTextShaper;
    let mut none_adapter = TestInput::with_clipboard("keep-me");
    dispatch_document_pointer(
        &mut none_adapter,
        &mut none_context,
        none_document,
        &mut none_shaper,
        PointerPhase::Down,
        2.0,
        16.0,
        2_000,
    );
    dispatch_document_pointer(
        &mut none_adapter,
        &mut none_context,
        none_document,
        &mut none_shaper,
        PointerPhase::Move,
        380.0,
        16.0,
        2_010,
    );
    dispatch_document_pointer(
        &mut none_adapter,
        &mut none_context,
        none_document,
        &mut none_shaper,
        PointerPhase::Up,
        380.0,
        16.0,
        2_020,
    );
    assert!(none_context.document_selected_text(none_document).is_none());
    assert!(
        !none_adapter
            .dispatch(&mut none_context, none_document, &primary("c"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(none_adapter.clipboard(), Some("keep-me"));

    let mut empty_context = AppContext::new();
    let (empty_document, _) =
        mount_document_text(&mut empty_context, "Hello copy", UserSelectSpec::Text);
    let mut empty_shaper = MeasureTextShaper;
    let mut empty_adapter = TestInput::with_clipboard("keep-me");
    dispatch_document_pointer(
        &mut empty_adapter,
        &mut empty_context,
        empty_document,
        &mut empty_shaper,
        PointerPhase::Down,
        2.0,
        16.0,
        3_000,
    );
    dispatch_document_pointer(
        &mut empty_adapter,
        &mut empty_context,
        empty_document,
        &mut empty_shaper,
        PointerPhase::Up,
        2.0,
        16.0,
        3_010,
    );
    assert!(
        empty_context
            .document_selected_text(empty_document)
            .is_none()
    );
    assert!(
        !empty_adapter
            .dispatch(&mut empty_context, empty_document, &primary("c"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(empty_adapter.clipboard(), Some("keep-me"));
}

#[test]
fn user_select_all_click_copies_without_drag() {
    let mut context = AppContext::new();
    let (document, _) = mount_document_text(&mut context, "Hello copy", UserSelectSpec::All);
    let mut shaper = MeasureTextShaper;
    let mut adapter = TestInput::with_clipboard("keep-me");
    dispatch_document_pointer(
        &mut adapter,
        &mut context,
        document,
        &mut shaper,
        PointerPhase::Down,
        2.0,
        16.0,
        1_000,
    );
    dispatch_document_pointer(
        &mut adapter,
        &mut context,
        document,
        &mut shaper,
        PointerPhase::Up,
        2.0,
        16.0,
        1_010,
    );
    assert_eq!(
        context.document_selected_text(document).as_deref(),
        Some("Hello copy")
    );
    let copied = adapter
        .dispatch(&mut context, document, &copy_shortcut())
        .unwrap();
    assert!(copied.prevent_default);
    assert_eq!(adapter.clipboard(), Some("Hello copy"));
}

#[test]
fn a_read_only_field_copies_but_never_loses_text_to_a_cut() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(document, TextInput::new("Nana").read_only(true))
        .unwrap();
    assert!(context.focus_node(document, input.stable_id()).unwrap());

    let mut adapter = TestInput::default();
    let primary = |key: &str| {
        key_fixture! {
            pressed: true,
            key: key.into(),
            text: None,
            code: key.into(),
            repeat: false,
            modifiers: InputModifiers {
                meta: true,
                ..InputModifiers::default()
            },
        }
    };

    assert!(
        adapter
            .dispatch(&mut context, document, &primary("a"))
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(&mut context, document, &primary("x"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(adapter.clipboard(), Some("Nana"));
    assert_eq!(context.world().text(input.stable_id()), Some("Nana"));

    adapter.set_clipboard("pasted");
    assert!(
        !adapter
            .dispatch(&mut context, document, &primary("v"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().text(input.stable_id()), Some("Nana"));
}

#[test]
fn focused_runtime_text_inserts_shifted_printable_characters() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("inspect "))
        .unwrap();
    assert!(context.focus_node(document, area.stable_id()).unwrap());
    let event = key_fixture! {
        pressed: true,
        key: "2".into(),
        text: Some("@".into()),
        code: "Digit2".into(),
        repeat: false,
        modifiers: InputModifiers {
            shift: true,
            ..InputModifiers::default()
        },
    };
    assert!(
        TestInput::default()
            .dispatch(&mut context, document, &event)
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().text(area.stable_id()), Some("inspect @"));
}

#[test]
fn focused_runtime_textarea_ime_updates_multiline_state() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("第一行\n"))
        .unwrap();
    assert!(context.focus_node(document, area.stable_id()).unwrap());

    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch_ime(
                &mut context,
                document,
                &CompositionInput::Update {
                    text: "第二".into(),
                    selection: Some((0, "第".len())),
                },
            )
            .unwrap()
            .prevent_default
    );
    let composition = context
        .world()
        .ime(area.stable_id())
        .expect("focused textarea keeps preedit on retained state");
    assert_eq!(composition.text, "第二");
    assert_eq!(composition.selection, Some((0, "第".len())));
    assert_eq!(context.world().text(area.stable_id()), Some("第一行\n"));

    assert!(
        adapter
            .dispatch_ime(
                &mut context,
                document,
                &CompositionInput::Commit("第二行".into())
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        context.world().text(area.stable_id()),
        Some("第一行\n第二行")
    );
    assert_eq!(context.world().ime(area.stable_id()), None);

    context
        .update_component(area, |area, _cx| area.disabled = true)
        .unwrap();
    assert!(
        !adapter
            .dispatch_ime(
                &mut context,
                document,
                &CompositionInput::Update {
                    text: "三".into(),
                    selection: None,
                },
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        context.world().text(area.stable_id()),
        Some("第一行\n第二行")
    );
    assert_eq!(context.world().ime(area.stable_id()), None);
}

#[test]
fn dispatch_ime_commits_a_focused_text_input_without_a_typed_view() {
    let mut context = AppContext::new();
    let (document, id) = focused_untyped_text_input(&mut context, "Nana");
    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch_ime(
                &mut context,
                document,
                &CompositionInput::Update {
                    text: "世".into(),
                    selection: Some((0, "世".len())),
                },
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().ime(id).map(|ime| ime.text), Some("世"));
    assert_eq!(
        context.world().text_input(id).map(|state| state.value),
        Some("Nana")
    );

    assert!(
        adapter
            .dispatch_ime(
                &mut context,
                document,
                &CompositionInput::Commit("世界".into())
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        context.world().text_input(id).map(|state| state.value),
        Some("Nana世界")
    );
    assert!(context.world().ime(id).is_none());
}

#[test]
fn dispatch_ime_disabled_commits_leftover_preedit_without_a_typed_view() {
    let mut context = AppContext::new();
    let (document, id) = focused_untyped_text_input(&mut context, "Nana");
    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch_ime(
                &mut context,
                document,
                &CompositionInput::Update {
                    text: "世".into(),
                    selection: Some((0, "世".len())),
                },
            )
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch_ime(&mut context, document, &CompositionInput::Disabled)
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        context.world().text_input(id).map(|state| state.value),
        Some("Nana世")
    );
    assert!(context.world().ime(id).is_none());
}

#[test]
fn dispatch_ime_cancelled_discards_leftover_preedit_without_commit() {
    let mut context = AppContext::new();
    let (document, id) = focused_untyped_text_input(&mut context, "Nana");
    let mut adapter = TestInput::default();
    adapter
        .dispatch_ime(
            &mut context,
            document,
            &CompositionInput::Update {
                text: "世".into(),
                selection: Some((0, "世".len())),
            },
        )
        .unwrap();
    assert!(
        adapter
            .dispatch_ime(&mut context, document, &CompositionInput::End)
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        context.world().text_input(id).map(|state| state.value),
        Some("Nana")
    );
    assert!(context.world().ime(id).is_none());
}

#[test]
fn dispatch_ime_deletes_surrounding_committed_text_and_skips_invalid_spans() {
    let mut context = AppContext::new();
    let (document, id) = focused_untyped_text_input(&mut context, "你好");
    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch_ime(
                &mut context,
                document,
                &CompositionInput::Update {
                    text: "世".into(),
                    selection: Some((0, "世".len())),
                },
            )
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch_ime(
                &mut context,
                document,
                &CompositionInput::DeleteSurrounding {
                    before_bytes: "好".len(),
                    after_bytes: 0,
                },
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        context.world().text_input(id).map(|state| state.value),
        Some("你")
    );
    assert_eq!(
        context.world().ime(id).map(|ime| ime.text),
        Some("世"),
        "delete surrounding must not clear preedit"
    );

    assert!(
        adapter
            .dispatch_ime(
                &mut context,
                document,
                &CompositionInput::DeleteSurrounding {
                    before_bytes: 1,
                    after_bytes: 0,
                },
            )
            .unwrap()
            .prevent_default,
        "focused editable still consumes an un-applicable span"
    );
    assert_eq!(
        context.world().text_input(id).map(|state| state.value),
        Some("你"),
        "invalid byte span must leave committed text unchanged"
    );
}

#[test]
fn wheel_routes_to_nearest_scrollview_and_bubbles_at_edge() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let outer = context
        .create_component(document, ScrollView::new(ScrollAxes::Vertical))
        .unwrap();
    let inner = context
        .create_component(document, ScrollView::new(ScrollAxes::Vertical))
        .unwrap();
    let cell = context
        .create_component(document, TableCell::new("row"))
        .unwrap();
    // Beside the inner scrollport, content reaching 300 down the outer.
    let tail = context
        .create_component(document, TableCell::new("tail"))
        .unwrap();
    context.append_child(outer, inner).unwrap();
    context.append_child(outer, tail).unwrap();
    context.append_child(inner, cell).unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        outer.stable_id(),
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        },
    );
    layout.write_layout(
        inner.stable_id(),
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 180.0,
            height: 80.0,
        },
    );
    // 140 of content in the inner's 80: it scrolls 60, the outer 200.
    layout.write_layout(
        cell.stable_id(),
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 160.0,
            height: 140.0,
        },
    );
    layout.write_layout(
        tail.stable_id(),
        LayoutBox {
            x: 190.0,
            y: 0.0,
            width: 10.0,
            height: 300.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.take_system_work();
    context.rebuild_hit_test(document);

    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch(&mut context, document, &wheel(10.0, 10.0, -1.0))
            .unwrap()
            .prevent_default
    );
    context.advance_animations(context.animation_now() + Duration::from_millis(180));
    assert_eq!(
        context.world().scroll_offset(inner.stable_id()).unwrap().y,
        60.0
    );
    assert_eq!(
        context.world().scroll_offset(outer.stable_id()).unwrap().y,
        0.0
    );
    context.take_system_work();
    context.rebuild_hit_test(document);

    assert!(
        adapter
            .dispatch(&mut context, document, &wheel(10.0, 10.0, -1.0))
            .unwrap()
            .prevent_default
    );
    context.advance_animations(context.animation_now() + Duration::from_millis(180));
    assert_eq!(
        context.world().scroll_offset(inner.stable_id()).unwrap().y,
        60.0
    );
    assert_eq!(
        context.world().scroll_offset(outer.stable_id()).unwrap().y,
        60.0
    );
}

/// A node outside any scroll area takes no wheel turn until it names one to
/// send them to; what scrolls inside it still comes first.
#[test]
fn wheel_over_a_node_goes_to_its_wheel_target() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let column = context
        .create_component(document, crate::Stack::column(0.0))
        .unwrap();
    // A header over a list: the header is no part of the list's scrollport.
    let header = context
        .create_component(document, TableCell::new("header"))
        .unwrap();
    let list = context
        .create_component(document, ScrollView::new(ScrollAxes::Vertical))
        .unwrap();
    let rows = context
        .create_component(document, TableCell::new("rows"))
        .unwrap();
    context.append_child(column, header).unwrap();
    context.append_child(column, list).unwrap();
    context.append_child(list, rows).unwrap();
    let mut layout = MutationQueue::new();
    let place = |x: f32, y: f32, width: f32, height: f32| LayoutBox {
        x,
        y,
        width,
        height,
    };
    layout.write_layout(column.stable_id(), place(0.0, 0.0, 200.0, 140.0));
    layout.write_layout(header.stable_id(), place(0.0, 0.0, 200.0, 40.0));
    layout.write_layout(list.stable_id(), place(0.0, 40.0, 200.0, 100.0));
    // 300 of rows in the list's 100: it scrolls 200.
    layout.write_layout(rows.stable_id(), place(0.0, 0.0, 200.0, 300.0));
    context.commit_mutations(layout).unwrap();
    context.take_system_work();
    context.rebuild_hit_test(document);
    let list_offset =
        |context: &AppContext| context.world().scroll_offset(list.stable_id()).unwrap().y;

    let mut adapter = TestInput::default();
    let over_header = wheel(10.0, 10.0, -1.0);
    assert!(
        !adapter
            .dispatch(&mut context, document, &over_header)
            .unwrap()
            .prevent_default
    );
    context.advance_animations(context.animation_now() + Duration::from_millis(180));
    assert_eq!(list_offset(&context), 0.0);

    context.set_wheel_target(header.stable_id(), Some(list));
    assert!(
        adapter
            .dispatch(&mut context, document, &over_header)
            .unwrap()
            .prevent_default
    );
    context.advance_animations(context.animation_now() + Duration::from_millis(180));
    let scrolled = list_offset(&context);
    assert!(scrolled > 0.0, "the header's turn scrolls the list");

    // Set back, the header bubbles to its own ancestors, which do not scroll.
    context.set_wheel_target(header.stable_id(), None);
    context.take_system_work();
    context.rebuild_hit_test(document);
    adapter
        .dispatch(&mut context, document, &over_header)
        .unwrap();
    context.advance_animations(context.animation_now() + Duration::from_millis(180));
    assert_eq!(list_offset(&context), scrolled);

    // A target that has left the tree is dropped.
    context.set_wheel_target(header.stable_id(), Some(list));
    let mut gone = MutationQueue::new();
    gone.despawn_subtree(list.stable_id());
    context.commit_mutations(gone).unwrap();
    context.take_system_work();
    context.rebuild_hit_test(document);
    assert!(
        !adapter
            .dispatch(&mut context, document, &over_header)
            .unwrap()
            .prevent_default
    );
}

#[test]
fn wheel_on_overflow_auto_updates_scroll_offset() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let scroller = crate::StableNodeId::new(1).unwrap();
    let child = crate::StableNodeId::new(2).unwrap();
    let mut create = MutationQueue::new();
    create.create(scroller, document, NodeKind::Element { tag: "div".into() });
    create.create(child, document, NodeKind::Element { tag: "item".into() });
    create.insert(scroller, child, None);
    create.set_style(
        scroller,
        NodeStyle {
            layout: Arc::new(LayoutStyle {
                overflow_y: OverflowSpec::Auto,
                ..LayoutStyle::default()
            }),
            ..NodeStyle::default()
        },
    );
    create.write_layout(
        scroller,
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0,
        },
    );
    create.write_layout(
        child,
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 300.0,
        },
    );
    context.commit_mutations(create).unwrap();
    let work = context.take_system_work();
    context.resolve_styles(&work.style).unwrap();
    context.rebuild_hit_test(document);

    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch(&mut context, document, &wheel(10.0, 10.0, -1.0))
            .unwrap()
            .prevent_default
    );
    context.advance_animations(context.animation_now() + Duration::from_millis(180));
    assert_eq!(context.world().scroll_offset(scroller).unwrap().y, 60.0);
    assert_eq!(context.world().scroll_offset(child).unwrap().y, 0.0);
    assert!(
        context
            .world()
            .node_style(scroller)
            .unwrap()
            .layout
            .overflow_y
            .scrolls()
    );
    assert!(
        !context.is_scroll_view(scroller),
        "L1 overflow must not stamp a ScrollView"
    );
}

/// A wheel that scrolls content under a resting pointer moves its hover to
/// what is under it once the frame shows it, without the pointer moving.
#[test]
fn a_wheel_scroll_moves_the_hover_to_what_is_under_the_pointer() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let scroller = crate::StableNodeId::new(1).unwrap();
    let first = crate::StableNodeId::new(2).unwrap();
    let second = crate::StableNodeId::new(3).unwrap();
    let mut create = MutationQueue::new();
    create.create(scroller, document, NodeKind::Element { tag: "div".into() });
    for (row, y) in [(first, 0.0), (second, 60.0)] {
        create.create(row, document, NodeKind::Element { tag: "item".into() });
        create.insert(scroller, row, None);
        create.write_layout(
            row,
            LayoutBox {
                x: 0.0,
                y,
                width: 200.0,
                height: 60.0,
            },
        );
    }
    create.set_style(
        scroller,
        NodeStyle {
            layout: Arc::new(LayoutStyle {
                overflow_y: OverflowSpec::Auto,
                ..LayoutStyle::default()
            }),
            ..NodeStyle::default()
        },
    );
    create.write_layout(
        scroller,
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 60.0,
        },
    );
    context.commit_mutations(create).unwrap();
    let work = context.take_system_work();
    context.resolve_styles(&work.style).unwrap();
    context.rebuild_hit_test(document);

    let mut adapter = TestInput::default();
    adapter
        .dispatch(&mut context, document, &pointer_move(10.0, 10.0))
        .unwrap();
    assert_eq!(context.world().pointer_hover(document, 1), Some(first));
    adapter
        .dispatch(&mut context, document, &wheel(10.0, 10.0, -1.0))
        .unwrap();
    context.advance_animations(Duration::from_millis(90));
    let offset = context.world().scroll_offset(scroller).unwrap().y;
    assert!(offset > 50.0 && offset < 60.0);
    // The frame that shows the scroll: hit index, then the host's refresh.
    context.rebuild_hit_test(document);
    context.refresh_input_effects(HeadlessInput::SOURCE, &mut adapter.services);
    assert_eq!(context.world().pointer_hover(document, 1), Some(second));
}

#[test]
fn segmented_keyboard_routing_precedes_generic_navigation_and_activation() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let control = context
        .create_component(document, SegmentedControl::new())
        .unwrap();
    let first = context
        .create_detached_component(document, SegmentedOption::new("Code"))
        .unwrap();
    let disabled = context
        .create_detached_component(document, SegmentedOption::new("Split").disabled(true))
        .unwrap();
    let last = context
        .create_detached_component(document, SegmentedOption::new("Preview"))
        .unwrap();
    context
        .set_segmented_options(control, vec![first, disabled, last], Some(first))
        .unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&requests);
    context
        .on(
            control,
            move |_control, event: &SegmentedSelectionRequested, _cx| {
                observed.lock().unwrap().push(event.option);
            },
        )
        .unwrap();
    context.focus_node(document, first.stable_id()).unwrap();
    let key = |key: &str, repeat: bool, modifiers: InputModifiers| {
        key_fixture! {
            pressed: true,
            key: key.into(),
            text: None,
            code: key.into(),
            repeat,
            modifiers,
        }
    };
    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &key("ArrowRight", false, InputModifiers::default()),
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().focused(document), Some(last.stable_id()));
    assert_eq!(
        context.read(control, SegmentedControl::selected).unwrap(),
        Some(first.stable_id())
    );
    assert_eq!(&*requests.lock().unwrap(), &[last.stable_id()]);
    for modifiers in [
        InputModifiers {
            alt: true,
            ..InputModifiers::default()
        },
        InputModifiers {
            control: true,
            ..InputModifiers::default()
        },
        InputModifiers {
            shift: true,
            ..InputModifiers::default()
        },
        InputModifiers {
            meta: true,
            ..InputModifiers::default()
        },
    ] {
        assert!(
            !adapter
                .dispatch(&mut context, document, &key("Home", true, modifiers))
                .unwrap()
                .prevent_default
        );
    }
    assert_eq!(context.world().focused(document), Some(last.stable_id()));
    assert_eq!(requests.lock().unwrap().as_slice(), [last.stable_id()]);
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &key("Home", true, InputModifiers::default()),
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(context.world().focused(document), Some(first.stable_id()));
    assert_eq!(
        requests.lock().unwrap().as_slice(),
        [last.stable_id(), first.stable_id()]
    );
    let count = requests.lock().unwrap().len();
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &key("Space", true, InputModifiers::default()),
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(requests.lock().unwrap().len(), count);
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &key("Enter", false, InputModifiers::default()),
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(requests.lock().unwrap().last(), Some(&first.stable_id()));
    assert_eq!(
        context.read(control, SegmentedControl::selected).unwrap(),
        Some(first.stable_id())
    );
    assert!(
        context
            .set_segmented_selection(control, Some(last))
            .unwrap()
    );
    assert_eq!(
        context.read(control, SegmentedControl::selected).unwrap(),
        Some(last.stable_id())
    );
}

#[test]
fn overlay_pointer_sequence_never_activates_the_underlay() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let underlay = context
        .create_component(document, Button::new("Underlay"))
        .unwrap();
    let host = context
        .create_component(document, OverlayHost::new())
        .unwrap();
    let dialog = context
        .create_component(document, Dialog::new("Dialog"))
        .unwrap();
    context.append_child(host, dialog).unwrap();
    let activations = Arc::new(Mutex::new(0));
    let observed = Arc::clone(&activations);
    context
        .on(underlay, move |_button, _event: &Activate, _cx| {
            *observed.lock().unwrap() += 1;
        })
        .unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        underlay.stable_id(),
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 300.0,
        },
    );
    layout.write_layout(
        dialog.stable_id(),
        LayoutBox {
            x: 100.0,
            y: 100.0,
            width: 100.0,
            height: 100.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.activate_overlay(host, dialog).unwrap();
    context.rebuild_hit_test(document);

    let mut adapter = TestInput::default();
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Down, 20.0, 20.0),
            )
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Up, 20.0, 20.0),
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(*activations.lock().unwrap(), 0);
}

/// Lays a popover over a button so the two never overlap, and reports the
/// shared activation counter of the button.
fn popover_over_button(
    context: &mut AppContext,
    document: DocumentId,
) -> (Entity<ActionMenu>, Arc<Mutex<u32>>) {
    let underlay = context
        .create_component(document, Button::new("Underlay"))
        .unwrap();
    let menu = context
        .create_component(document, ActionMenu::new().open(true))
        .unwrap();
    let activations = Arc::new(Mutex::new(0));
    let observed = Arc::clone(&activations);
    context
        .on(underlay, move |_button, _event: &Activate, _cx| {
            *observed.lock().unwrap() += 1;
        })
        .unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        underlay.stable_id(),
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 300.0,
            height: 60.0,
        },
    );
    layout.write_layout(
        menu.stable_id(),
        LayoutBox {
            x: 0.0,
            y: 100.0,
            width: 200.0,
            height: 100.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.rebuild_hit_test(document);
    (menu, activations)
}

#[test]
fn outside_press_closes_the_popover_without_reaching_the_underlay() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let (menu, activations) = popover_over_button(&mut context, document);
    let mut adapter = TestInput::default();

    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Down, 20.0, 20.0),
            )
            .unwrap()
            .prevent_default
    );
    adapter
        .dispatch(
            &mut context,
            document,
            &pointer(PointerPhase::Up, 20.0, 20.0),
        )
        .unwrap();

    assert!(!context.read(menu, |menu| menu.popover.open).unwrap());
    // An app-owned trigger button sits outside the popover too, so letting
    // this press through would toggle the menu straight back open.
    assert_eq!(*activations.lock().unwrap(), 0);
}

#[test]
fn outside_press_reports_no_reachable_hit_and_the_next_press_reaches_the_underlay() {
    for action_menu in [false, true] {
        for button in [0, 1, 2] {
            let mut context = AppContext::new();
            let document = DocumentId::new(1).unwrap();
            let underlay = context
                .create_component(document, Button::new("Underlay"))
                .unwrap();
            let popup = if action_menu {
                context
                    .create_component(document, ActionMenu::new().open(true))
                    .unwrap()
                    .stable_id()
            } else {
                // Media transport volume uses the same ordinary Popover.
                context
                    .create_component(document, crate::Popover::new().open(true))
                    .unwrap()
                    .stable_id()
            };
            let activations = Arc::new(Mutex::new(0));
            let observed = Arc::clone(&activations);
            context
                .on(underlay, move |_, _: &Activate, _| {
                    *observed.lock().unwrap() += 1;
                })
                .unwrap();
            let mut layout = MutationQueue::new();
            for (node, y) in [(underlay.stable_id(), 0.0), (popup, 100.0)] {
                layout.write_layout(
                    node,
                    LayoutBox {
                        x: 0.0,
                        y,
                        width: 300.0,
                        height: 60.0,
                    },
                );
            }
            context.commit_mutations(layout).unwrap();
            context.rebuild_hit_test(document);
            let mut input = crate::HeadlessInput::bind(&mut context, document);
            let payload = |phase| {
                InputPayload::Pointer(PointerInput {
                    button,
                    buttons: if phase == PointerPhase::Down {
                        match button {
                            0 => 1,
                            1 => 4,
                            _ => 2,
                        }
                    } else {
                        0
                    },
                    ..PointerInput::mouse(phase, 20.0, 20.0)
                })
            };
            let dismissed = input
                .route(&mut context, payload(PointerPhase::Down))
                .unwrap();
            assert!(dismissed.prevent_default);
            assert_eq!(dismissed.pointer_hit, None);
            assert_eq!(
                context
                    .world()
                    .pointer_press(document, dismissed.pointer_id.unwrap()),
                None
            );
            input
                .route(&mut context, payload(PointerPhase::Up))
                .unwrap();
            assert_eq!(*activations.lock().unwrap(), 0);
            let opened = if action_menu {
                context.read(Entity::<ActionMenu>::from_stable_id(popup), |menu| {
                    menu.popover.open
                })
            } else {
                context.read(Entity::<crate::Popover>::from_stable_id(popup), |menu| {
                    menu.open
                })
            }
            .unwrap();
            assert!(!opened);

            let next = input
                .pointer(&mut context, PointerPhase::Down, 20.0, 20.0)
                .unwrap();
            assert_eq!(next.pointer_hit, Some(underlay.stable_id()));
            input
                .pointer(&mut context, PointerPhase::Up, 20.0, 20.0)
                .unwrap();
            assert_eq!(*activations.lock().unwrap(), 1);
        }
    }
}

/// A press outside a dialog holds nothing (no press, no capture), yet the
/// overlay remembers its sequence. Cancelling the source forgets it too.
#[test]
fn cancelling_a_source_forgets_its_outside_press() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let host = context
        .create_component(document, OverlayHost::new())
        .unwrap();
    let dialog = context
        .create_component(document, Dialog::new("Dialog"))
        .unwrap();
    context.append_child(host, dialog).unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        dialog.stable_id(),
        LayoutBox {
            x: 100.0,
            y: 100.0,
            width: 100.0,
            height: 100.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.activate_overlay(host, dialog).unwrap();
    context.rebuild_hit_test(document);
    let mut adapter = TestInput::default();
    adapter
        .dispatch(
            &mut context,
            document,
            &pointer(PointerPhase::Down, 20.0, 20.0),
        )
        .unwrap();
    assert!(
        !context
            .component_lifecycle
            .overlay_pointer_sequences
            .is_empty()
    );

    adapter
        .dispatch(
            &mut context,
            document,
            &Gesture::Event(InputPayload::Focus { focused: false }),
        )
        .unwrap();

    assert!(
        context
            .component_lifecycle
            .overlay_pointer_sequences
            .is_empty()
    );
    assert!(
        context
            .component_lifecycle
            .overlay_outside_presses
            .is_empty()
    );
}

#[test]
fn press_inside_the_popover_leaves_it_open() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let (menu, _) = popover_over_button(&mut context, document);
    let item = context
        .create_component(document, ActionMenuItem::new("Rename"))
        .unwrap();
    context.append_child(menu, item).unwrap();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        item.stable_id(),
        LayoutBox {
            x: 4.0,
            y: 104.0,
            width: 192.0,
            height: 28.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.rebuild_hit_test(document);
    let mut adapter = TestInput::default();

    adapter
        .dispatch(
            &mut context,
            document,
            &pointer(PointerPhase::Down, 20.0, 110.0),
        )
        .unwrap();

    assert!(context.read(menu, |menu| menu.popover.open).unwrap());
}

/// A press on the open surface around a menu's items, where the surface
/// hangs out of a clipping pane over a later, higher sibling: the menu keeps
/// it (it stays open, it is not toggled shut) and the sibling under the
/// surface never sees it.
#[test]
fn a_press_on_the_hanging_surface_stays_in_the_menu() {
    use nana_ui_core::{LengthSpec, PositionSpec};
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let row = context
        .create_component(document, crate::Stack::fill_row(0.0))
        .unwrap();
    let pane = context
        .create_component(
            document,
            crate::Stack::column(0.0).with_layout(|layout| {
                layout.width = Some(LengthSpec::Px(200.0));
                layout.height = Some(LengthSpec::Px(480.0));
                layout.overflow_x = OverflowSpec::Hidden;
                layout.overflow_y = OverflowSpec::Hidden;
                layout.position = PositionSpec::Relative;
                layout.z_index = Some(1);
            }),
        )
        .unwrap();
    let underlay = context
        .create_component(
            document,
            Button::new("Underlay").layout(Arc::new(LayoutStyle {
                width: Some(LengthSpec::Px(440.0)),
                height: Some(LengthSpec::Px(480.0)),
                position: PositionSpec::Relative,
                z_index: Some(2),
                ..LayoutStyle::default()
            })),
        )
        .unwrap();
    let menu = context
        .create_component(document, ActionMenu::new().trigger("更多").width(280.0))
        .unwrap();
    let item = context
        .create_component(document, ActionMenuItem::new("稍后再看"))
        .unwrap();
    context.append_child(menu, item).unwrap();
    context.append_child(pane, menu).unwrap();
    context.append_child(row, pane).unwrap();
    context.append_child(row, underlay).unwrap();
    let activations = Arc::new(Mutex::new(0));
    let observed = Arc::clone(&activations);
    context
        .on(underlay, move |_button, _event: &Activate, _cx| {
            *observed.lock().unwrap() += 1;
        })
        .unwrap();
    let viewport = crate::LayoutViewport::new(640.0, 480.0);
    context.layout_document(document, viewport).unwrap();
    context
        .update_component(menu, |menu, _| menu.popover.open = true)
        .unwrap();
    context.layout_document(document, viewport).unwrap();
    // The surface takes the pointer where it paints: past its entrance, at
    // its full size, not scaled down about its pivot.
    context.advance_animations(std::time::Duration::from_secs(1));
    context.layout_document(document, viewport).unwrap();
    context.rebuild_hit_test(document);

    let item_box = context.world().layout_box(item.stable_id()).unwrap();
    let Some(crate::MenuSurfaceGeometry { surface, .. }) =
        context.world().menu_surface_geometry(menu.stable_id())
    else {
        panic!("the open menu's geometry");
    };
    let (x, y) = (
        (item_box.x + item_box.width + surface.x + surface.width) / 2.0,
        item_box.y + item_box.height / 2.0,
    );
    assert!(x > 200.0, "the press lands over the underlay: {surface:?}");
    let mut adapter = TestInput::default();
    for phase in [PointerPhase::Down, PointerPhase::Up] {
        adapter
            .dispatch(&mut context, document, &pointer(phase, x, y))
            .unwrap();
    }
    assert!(context.read(menu, |menu| menu.popover.open).unwrap());
    assert_eq!(*activations.lock().unwrap(), 0);
}

#[test]
fn escape_closes_focused_field_options_without_committing() {
    use crate::{
        Dropdown, DropdownOption, SearchDropdown, SearchDropdownEvent, SearchDropdownOption,
        Select, SelectOption,
    };
    use nana_ui_core::DropdownEvent;

    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let select = context
        .create_component(
            document,
            Select::new(Some("a"))
                .options([
                    SelectOption::new("a", "Alpha"),
                    SelectOption::new("b", "Beta"),
                ])
                .opened(true),
        )
        .unwrap();
    let dropdown = context
        .create_component(
            document,
            Dropdown::single(Some("a"))
                .options([
                    DropdownOption::new("a", "Alpha"),
                    DropdownOption::new("b", "Beta"),
                ])
                .opened(true),
        )
        .unwrap();
    let search = context
        .create_component(
            document,
            SearchDropdown::new(Some("a"))
                .options([
                    SearchDropdownOption::new("a", "Alpha"),
                    SearchDropdownOption::new("b", "Beta"),
                ])
                .query("Beta")
                .opened(true),
        )
        .unwrap();
    let dropdown_events = Arc::new(Mutex::new(Vec::new()));
    let events = Arc::clone(&dropdown_events);
    context
        .on(dropdown, move |_, event: &DropdownEvent<Arc<str>>, _| {
            events.lock().unwrap().push(event.clone());
        })
        .unwrap();
    let search_events = Arc::new(Mutex::new(Vec::new()));
    let events = Arc::clone(&search_events);
    context
        .on(search, move |_, event: &SearchDropdownEvent, _| {
            events.lock().unwrap().push(event.clone());
        })
        .unwrap();
    context
        .update_component(select, |field, _| field.menu.highlighted = Some(1))
        .unwrap();
    context
        .update_component(dropdown, |field, _| field.menu.highlighted = Some(1))
        .unwrap();
    let selection = context
        .read(dropdown, |field| field.selection.clone())
        .unwrap();
    let search_state = context.read(search, |field| field.state.clone()).unwrap();
    let mut adapter = TestInput::default();
    let escape = key_fixture! {
        pressed: true,
        key: "Escape".into(),
        text: None,
        code: "Escape".into(),
        repeat: false,
        modifiers: InputModifiers::default(),
    };
    for target in [select.stable_id(), dropdown.stable_id(), search.stable_id()] {
        assert!(context.focus_node(document, target).unwrap());
        assert!(
            adapter
                .dispatch(&mut context, document, &escape)
                .unwrap()
                .prevent_default
        );
        assert!(
            !adapter
                .dispatch(&mut context, document, &escape)
                .unwrap()
                .prevent_default
        );
    }
    assert_eq!(
        context
            .read(select, |field| (field.menu.opened, field.value.clone()))
            .unwrap(),
        (false, Some(Arc::from("a")))
    );
    assert_eq!(
        context
            .read(dropdown, |field| (
                field.menu.opened,
                field.selection.clone()
            ))
            .unwrap(),
        (false, selection)
    );
    assert_eq!(
        context
            .read(search, |field| (
                field.menu.opened,
                field.value.clone(),
                field.query_text().to_owned(),
                field.state.clone()
            ))
            .unwrap(),
        (false, Some(Arc::from("a")), "Beta".into(), search_state)
    );
    assert_eq!(
        *dropdown_events.lock().unwrap(),
        vec![DropdownEvent::Closed]
    );
    assert_eq!(
        *search_events.lock().unwrap(),
        vec![SearchDropdownEvent::Closed]
    );
}

#[test]
fn escape_closes_the_popover() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let (menu, _) = popover_over_button(&mut context, document);
    let mut adapter = TestInput::default();
    let escape = key_fixture! {
        pressed: true,
        key: "Escape".into(),
        text: None,
        code: "Escape".into(),
        repeat: false,
        modifiers: InputModifiers::default(),
    };

    assert!(
        adapter
            .dispatch(&mut context, document, &escape)
            .unwrap()
            .prevent_default
    );
    assert!(!context.read(menu, |menu| menu.popover.open).unwrap());
    // The next Escape belongs to the application navigation layer. A
    // host must pass the per-event result rather than cache overlay state.
    assert!(
        !adapter
            .dispatch(&mut context, document, &escape)
            .unwrap()
            .prevent_default
    );
}

#[test]
fn a_popover_that_opts_out_ignores_outside_presses_and_escape() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let (menu, _) = popover_over_button(&mut context, document);
    context
        .update_component(menu, |menu, _| {
            menu.popover.close_on_outside = false;
            menu.popover.close_on_escape = false;
        })
        .unwrap();
    let mut adapter = TestInput::default();

    adapter
        .dispatch(
            &mut context,
            document,
            &pointer(PointerPhase::Down, 20.0, 20.0),
        )
        .unwrap();
    adapter
        .dispatch(
            &mut context,
            document,
            &key_fixture! {
                pressed: true,
                key: "Escape".into(),
                text: None,
                code: "Escape".into(),
                repeat: false,
                modifiers: InputModifiers::default(),
            },
        )
        .unwrap();

    assert!(context.read(menu, |menu| menu.popover.open).unwrap());
}

#[test]
fn menu_item_can_close_during_activation_without_releasing_input_or_wheel_barrier() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let background = context
        .create_component(document, ScrollView::new(ScrollAxes::Vertical))
        .unwrap();
    let host = context
        .create_component(document, OverlayHost::new())
        .unwrap();
    let menu = context
        .create_component(document, ActionMenu::new().open(true))
        .unwrap();
    let item = context
        .create_component(document, ActionMenuItem::new("Build"))
        .unwrap();
    context.append_child(background, host).unwrap();
    context.append_child(host, menu).unwrap();
    context.append_child(menu, item).unwrap();
    let host_id = host.stable_id();
    context
        .on(item, move |_item, _event: &Activate, cx| {
            cx.mutations()
                .set_overlay_host(host_id, OverlayHostState::default());
        })
        .unwrap();
    let mut layout = MutationQueue::new();
    for (id, x, y, width, height) in [
        (background.stable_id(), 0.0, 0.0, 300.0, 300.0),
        (menu.stable_id(), 100.0, 100.0, 100.0, 100.0),
        (item.stable_id(), 110.0, 110.0, 80.0, 32.0),
    ] {
        layout.write_layout(
            id,
            LayoutBox {
                x,
                y,
                width,
                height,
            },
        );
    }
    context.commit_mutations(layout).unwrap();
    context
        .set_scroll_metrics(
            background,
            ScrollMetrics {
                viewport_width: 300.0,
                viewport_height: 300.0,
                content_width: 300.0,
                content_height: 900.0,
                origin_x: 0.0,
                origin_y: 0.0,
            },
        )
        .unwrap();
    context.activate_overlay(host, menu).unwrap();
    let work = context.take_system_work();
    context.resolve_styles(&work.style).unwrap();
    context.rebuild_hit_test(document);
    let mut adapter = TestInput::default();

    assert!(
        adapter
            .dispatch(&mut context, document, &wheel(20.0, 20.0, -1.0))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        context
            .world()
            .scroll_offset(background.stable_id())
            .unwrap()
            .y,
        0.0
    );
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Down, 120.0, 120.0),
            )
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &pointer(PointerPhase::Up, 120.0, 120.0),
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        context
            .world()
            .overlay_host(host.stable_id())
            .unwrap()
            .active,
        None
    );
}

#[test]
fn overlay_keyboard_ignores_primary_tab_and_repeated_escape() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let host = context
        .create_component(document, OverlayHost::new())
        .unwrap();
    let dialog = context
        .create_component(document, Dialog::new("Settings"))
        .unwrap();
    let button = context
        .create_detached_component(document, Button::new("Save"))
        .unwrap();
    context.append_child(host, dialog).unwrap();
    context
        .set_modal_slots(
            dialog,
            ModalSlots {
                actions: vec![button.stable_id()],
                ..ModalSlots::default()
            },
        )
        .unwrap();
    context.activate_overlay(host, dialog).unwrap();
    let mut adapter = TestInput::default();
    let key = |key: &str, repeat: bool, modifiers: InputModifiers| {
        key_fixture! {
            pressed: true,
            key: key.into(),
            text: None,
            code: key.into(),
            repeat,
            modifiers,
        }
    };

    let primary_tab = key(
        "Tab",
        false,
        InputModifiers {
            control: true,
            ..InputModifiers::default()
        },
    );
    assert!(
        adapter
            .dispatch(&mut context, document, &primary_tab)
            .unwrap()
            .prevent_default
    );
    let repeat_escape = key("Escape", true, InputModifiers::default());
    assert!(
        adapter
            .dispatch(&mut context, document, &repeat_escape)
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        context
            .world()
            .overlay_host(host.stable_id())
            .unwrap()
            .active,
        Some(dialog.stable_id())
    );
    let key_release = key_fixture! {
        pressed: false,
        key: "a".into(),
        text: None,
        code: "KeyA".into(),
        repeat: false,
        modifiers: InputModifiers::default(),
    };
    assert!(
        adapter
            .dispatch(&mut context, document, &key_release)
            .unwrap()
            .prevent_default
    );
    let escape = key("Escape", false, InputModifiers::default());
    assert!(
        adapter
            .dispatch(&mut context, document, &escape)
            .unwrap()
            .prevent_default
    );
    assert!(context.active_runtime_overlay(document).is_none());
    context.advance_animations(std::time::Duration::from_secs(1));
    assert_eq!(
        context
            .world()
            .overlay_host(host.stable_id())
            .unwrap()
            .active,
        None
    );
    assert!(
        !adapter
            .dispatch(&mut context, document, &primary_tab)
            .unwrap()
            .prevent_default
    );
}

fn edit_key(key: &str, text: Option<&str>, modifiers: InputModifiers) -> Gesture {
    key_fixture! {
        pressed: true,
        key: key.into(),
        text: text.map(str::to_string),
        code: key.into(),
        repeat: false,
        modifiers,
    }
}

fn plain_key(key: &str) -> Gesture {
    edit_key(key, None, InputModifiers::default())
}

fn shift_key(key: &str) -> Gesture {
    edit_key(
        key,
        None,
        InputModifiers {
            shift: true,
            ..InputModifiers::default()
        },
    )
}

fn meta_key(key: &str) -> Gesture {
    edit_key(
        key,
        None,
        InputModifiers {
            meta: true,
            ..InputModifiers::default()
        },
    )
}

fn textarea_selection(context: &AppContext, node: StableNodeId) -> (String, usize, usize) {
    let state = context.world().text_input(node).unwrap();
    (
        state.value.to_owned(),
        state.selection.anchor,
        state.selection.focus,
    )
}

#[test]
fn a_composing_text_input_keeps_its_navigation_keys() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(document, TextInput::new("abc"))
        .unwrap();
    let node = input.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    context
        .set_ime_preedit(document, "に".into(), None)
        .unwrap();
    let mut adapter = TestInput::default();
    for key in ["ArrowUp", "ArrowDown", "ArrowLeft", "Home"] {
        assert!(
            adapter
                .dispatch(&mut context, document, &plain_key(key))
                .unwrap()
                .prevent_default,
            "{key}"
        );
        assert_eq!(context.world().focused(document), Some(node));
        assert_eq!(textarea_selection(&context, node), ("abc".into(), 3, 3));
    }
}

#[test]
fn a_composing_search_dropdown_keeps_its_list_navigation() {
    use crate::{SearchDropdown, SearchDropdownOption};
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let search = context
        .create_component(
            document,
            SearchDropdown::new(None::<&str>)
                .options([
                    SearchDropdownOption::new("a", "Alpha"),
                    SearchDropdownOption::new("b", "Beta"),
                ])
                .opened(true),
        )
        .unwrap();
    assert!(context.focus_node(document, search.stable_id()).unwrap());
    context
        .set_ime_preedit(document, "に".into(), None)
        .unwrap();
    let before = context
        .read(search, |field| field.menu.highlighted)
        .unwrap();
    TestInput::default()
        .dispatch(&mut context, document, &plain_key("ArrowDown"))
        .unwrap();
    assert_ne!(
        context
            .read(search, |field| field.menu.highlighted)
            .unwrap(),
        before,
        "a composite surface is not a plain editor: its list still moves"
    );
}

#[test]
fn arrow_keys_move_and_extend_the_focused_textarea_caret() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("abcdef"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut adapter = TestInput::default();

    // The caret starts at the value end; Left steps back one grapheme.
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("ArrowLeft"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node), ("abcdef".into(), 5, 5));
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("Home"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node), ("abcdef".into(), 0, 0));
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("End"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node), ("abcdef".into(), 6, 6));

    // Shift+Left extends the selection; typing replaces it.
    assert!(
        adapter
            .dispatch(&mut context, document, &shift_key("ArrowLeft"))
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(&mut context, document, &shift_key("ArrowLeft"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node), ("abcdef".into(), 6, 4));
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &edit_key("x", Some("X"), InputModifiers::default())
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node), ("abcdX".into(), 5, 5));
}

#[test]
fn vertical_arrows_fall_back_to_logical_lines_without_a_shaper() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("abc\ndefg\nhi"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut adapter = TestInput::default();

    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("ArrowLeft"))
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("ArrowLeft"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("abc\ndefg\nhi".into(), 9, 9)
    );

    // Up keeps the grapheme column: column 0 lands on the line start.
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("ArrowUp"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("abc\ndefg\nhi".into(), 4, 4)
    );
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("ArrowDown"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("abc\ndefg\nhi".into(), 9, 9)
    );

    // Cmd+Up / Cmd+Down jump to the document edges.
    assert!(
        adapter
            .dispatch(&mut context, document, &meta_key("ArrowUp"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("abc\ndefg\nhi".into(), 0, 0)
    );
    assert!(
        adapter
            .dispatch(&mut context, document, &meta_key("ArrowDown"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("abc\ndefg\nhi".into(), 11, 11)
    );
}

#[test]
fn delete_keys_remove_selections_words_and_line_spans() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("one two three"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut adapter = TestInput::default();

    // Forward delete at the caret end is a no-op that still stays owned.
    let word_modifier = InputModifiers {
        alt: true,
        ..InputModifiers::default()
    };
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &edit_key("Backspace", None, word_modifier)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node).0, "one two ");

    let meta = InputModifiers {
        meta: true,
        ..InputModifiers::default()
    };
    assert!(
        adapter
            .dispatch(&mut context, document, &edit_key("Backspace", None, meta))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node).0, "");

    // Forward delete at the value end declines; typing still works.
    assert!(
        !adapter
            .dispatch(&mut context, document, &plain_key("Delete"))
            .unwrap()
            .prevent_default
    );
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &edit_key("h", Some("h"), InputModifiers::default())
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node).0, "h");
}

#[test]
fn plain_textarea_enter_inserts_a_bare_newline_without_pairing() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("ab"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut adapter = TestInput::default();

    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("Enter"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node).0, "ab\n");
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &edit_key("(", Some("("), InputModifiers::default())
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node).0, "ab\n(");
}

#[test]
fn pointer_press_places_the_caret_and_multi_click_selects() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(document, TextInput::new("hello world"))
        .unwrap();
    let node = input.stable_id();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        node,
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 32.0,
        },
    );
    layout.set_widget_visual(
        node,
        Some(crate::TextInputVisual {
            placeholder: std::sync::Arc::from(""),
            size: nana_ui_core::ControlSize::Medium,
            secure: false,
            invalid: false,
            steppers: false,
            character_counter: None,
            diagnostics: std::sync::Arc::from([]),
            matches: std::sync::Arc::from([]),
            color_swatches: std::sync::Arc::from([]),
            atoms: Arc::from([]),
            line_numbers: false,
            indent_guides: None,
            folds: std::sync::Arc::from([]),
            git_marks: std::sync::Arc::from([]),
            editor_options: Default::default(),
        }),
    );
    context.commit_mutations(layout).unwrap();
    context.take_system_work();
    context.rebuild_hit_test(document);

    let mut shaper = MeasureTextShaper;
    let mut adapter = TestInput::default();
    let click = |x: f32, y: f32, phase: PointerPhase| {
        pointer_fixture! {
            phase,
            pointer_id: 7,
            pointer_type: PointerType::Mouse,
            x,
            y,
            screen_x: x,
            screen_y: y,
            button: 0,
            buttons: u16::from(phase == PointerPhase::Down || phase == PointerPhase::Move),
            pressure: 1.0,
            tangential_pressure: 0.0,
            tilt_x: 0,
            tilt_y: 0,
            twist: 0,
            is_primary: true,
            activation_click: false,
            modifiers: InputModifiers::default(),
        }
    };

    // A press past the line end parks the caret on the line end.
    assert!(
        adapter
            .dispatch_with_shaper(
                &mut context,
                document,
                &click(190.0, 16.0, PointerPhase::Down),
                Duration::from_millis(1_000),
                Some(&mut shaper),
            )
            .unwrap()
            .prevent_default
    );
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &click(190.0, 16.0, PointerPhase::Up),
            Duration::from_millis(1_020),
            Some(&mut shaper),
        )
        .unwrap();
    assert_eq!(
        textarea_selection(&context, node),
        ("hello world".into(), 11, 11)
    );

    // A quick second press selects the word under the caret.
    assert!(
        adapter
            .dispatch_with_shaper(
                &mut context,
                document,
                &click(190.0, 16.0, PointerPhase::Down),
                Duration::from_millis(1_060),
                Some(&mut shaper),
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("hello world".into(), 6, 11)
    );
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &click(190.0, 16.0, PointerPhase::Up),
            Duration::from_millis(1_080),
            Some(&mut shaper),
        )
        .unwrap();
}

#[test]
fn pointer_drag_extends_the_selection_from_the_press_anchor() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(document, TextInput::new("hello world"))
        .unwrap();
    let node = input.stable_id();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        node,
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 32.0,
        },
    );
    layout.set_widget_visual(
        node,
        Some(crate::TextInputVisual {
            placeholder: std::sync::Arc::from(""),
            size: nana_ui_core::ControlSize::Medium,
            secure: false,
            invalid: false,
            steppers: false,
            character_counter: None,
            diagnostics: std::sync::Arc::from([]),
            matches: std::sync::Arc::from([]),
            color_swatches: std::sync::Arc::from([]),
            atoms: Arc::from([]),
            line_numbers: false,
            indent_guides: None,
            folds: std::sync::Arc::from([]),
            git_marks: std::sync::Arc::from([]),
            editor_options: Default::default(),
        }),
    );
    context.commit_mutations(layout).unwrap();
    context.take_system_work();
    context.rebuild_hit_test(document);

    let mut shaper = MeasureTextShaper;
    let mut adapter = TestInput::default();
    let pointer_event = |phase: PointerPhase, x: f32| {
        pointer_fixture! {
            phase,
            pointer_id: 3,
            pointer_type: PointerType::Mouse,
            x,
            y: 16.0,
            screen_x: x,
            screen_y: 16.0,
            button: 0,
            buttons: u16::from(phase != PointerPhase::Up),
            pressure: 1.0,
            tangential_pressure: 0.0,
            tilt_x: 0,
            tilt_y: 0,
            twist: 0,
            is_primary: true,
            activation_click: false,
            modifiers: InputModifiers::default(),
        }
    };

    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &pointer_event(PointerPhase::Down, 190.0),
            Duration::from_millis(2_000),
            Some(&mut shaper),
        )
        .unwrap();
    assert!(
        adapter
            .dispatch_with_shaper(
                &mut context,
                document,
                &pointer_event(PointerPhase::Move, 0.0),
                Duration::from_millis(2_010),
                Some(&mut shaper),
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selection(&context, node),
        ("hello world".into(), 11, 0)
    );
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &pointer_event(PointerPhase::Up, 0.0),
            Duration::from_millis(2_020),
            Some(&mut shaper),
        )
        .unwrap();
}

/// 挂一个收集 TextChanged 的观察者，供查找/替换命令断言事件发射。
fn track_text_changed(context: &mut AppContext, area: Entity<TextArea>) -> Arc<Mutex<Vec<String>>> {
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    context
        .on(area, move |_area, event: &TextChanged, _cx| {
            sink.lock().unwrap().push(event.value.to_string());
        })
        .unwrap();
    events
}

/// 多行编辑器拖拽移动测试的公共装配：两行 `abc\ndef`，字符宽 10、
/// 行高 12、零内边距（offset = 列×10 + 行×12 命中）。返回
/// `(context, document, node, 事件收集器)`。
fn drag_drop_editor() -> (
    AppContext,
    DocumentId,
    StableNodeId,
    Arc<Mutex<Vec<String>>>,
) {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(
            document,
            TextArea::new("abc\ndef").style(crate::NodeStyle {
                layout: std::sync::Arc::new(nana_ui_core::LayoutStyle {
                    padding: Some(nana_ui_core::LengthSpec::Px(0.0)),
                    font_size: Some(10.0),
                    line_height: Some(nana_ui_core::LineHeightSpec::Absolute(12.0)),
                    min_height: None,
                    ..nana_ui_core::LayoutStyle::default()
                }),
                ..crate::NodeStyle::default()
            }),
        )
        .unwrap();
    let node = area.stable_id();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        node,
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 64.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.take_system_work();
    context.rebuild_hit_test(document);
    assert!(context.focus_node(document, node).unwrap());
    let events = track_text_changed(&mut context, area);
    (context, document, node, events)
}

/// 带 x/y 与修饰键的指针事件构造器。
fn drag_pointer_event(phase: PointerPhase, x: f32, y: f32, modifiers: InputModifiers) -> Gesture {
    pointer_fixture! {
        phase,
        pointer_id: 3,
        pointer_type: PointerType::Mouse,
        x,
        y,
        screen_x: x,
        screen_y: y,
        button: 0,
        buttons: u16::from(phase != PointerPhase::Up),
        pressure: 1.0,
        tangential_pressure: 0.0,
        tilt_x: 0,
        tilt_y: 0,
        twist: 0,
        is_primary: true,
        activation_click: false,
        modifiers,
    }
}

/// 选中 `def`：End 到文档尾，Shift+Left 三次（偏移 7..4）。
fn select_trailing_def(
    adapter: &mut TestInput,
    context: &mut AppContext,
    document: DocumentId,
    shaper: &mut MeasureTextShaper,
) {
    adapter
        .dispatch_with_shaper(
            context,
            document,
            &plain_key("End"),
            Duration::from_millis(1_000),
            Some(shaper),
        )
        .unwrap();
    for _ in 0..3 {
        adapter
            .dispatch_with_shaper(
                context,
                document,
                &shift_key("ArrowLeft"),
                Duration::from_millis(1_000),
                Some(shaper),
            )
            .unwrap();
    }
}

/// 无修饰键的拖拽指针事件（按下/移动/释放）。
fn pointer_down(x: f32, y: f32) -> Gesture {
    drag_pointer_event(PointerPhase::Down, x, y, InputModifiers::default())
}

fn pointer_move(x: f32, y: f32) -> Gesture {
    drag_pointer_event(PointerPhase::Move, x, y, InputModifiers::default())
}

fn pointer_up(x: f32, y: f32) -> Gesture {
    drag_pointer_event(PointerPhase::Up, x, y, InputModifiers::default())
}

/// 拖拽移动主流程：选中 `def`（第二行 0..3 列 → 偏移 4..7），在选区
/// 内按下并拖到第一行行首释放 = 移动文本，选区落在插入文本上，整
/// 个移动只发一次变更（单步撤销的修订语义）。
#[test]
fn drag_selection_moves_text_in_one_revision() {
    let (mut context, document, node, events) = drag_drop_editor();
    let mut shaper = MeasureTextShaper;
    let mut adapter = TestInput::default();
    // 选中 "def"：End 到文档尾，Shift+Left 三次。
    select_trailing_def(&mut adapter, &mut context, document, &mut shaper);
    assert_eq!(
        textarea_selection(&context, node),
        ("abc\ndef".into(), 7, 4)
    );

    // 选区内按下（"e"，offset 5）→ 不塌缩选区。
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &pointer_down(15.0, 18.0),
            Duration::from_millis(2_000),
            Some(&mut shaper),
        )
        .unwrap();
    assert_eq!(
        textarea_selection(&context, node),
        ("abc\ndef".into(), 7, 4)
    );
    // 超过阈值拖到第一行行首（offset 0）。
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &pointer_move(0.0, 6.0),
            Duration::from_millis(2_010),
            Some(&mut shaper),
        )
        .unwrap();
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &pointer_up(0.0, 6.0),
            Duration::from_millis(2_020),
            Some(&mut shaper),
        )
        .unwrap();
    // "def" 移到文档头，选区落在插入文本上；单次变更（一步撤销）。
    assert_eq!(
        textarea_selection(&context, node),
        ("defabc\n".into(), 0, 3)
    );
    assert_eq!(*events.lock().unwrap(), vec!["defabc\n".to_owned()]);
}

/// 落点在源选区边界（target == start / target == end）是退化 no-op：
/// 文本与选区都保持原状，不产生变更事件。
#[test]
fn drag_to_selection_boundary_is_a_no_op() {
    let (mut context, document, node, events) = drag_drop_editor();
    let mut shaper = MeasureTextShaper;
    let mut adapter = TestInput::default();
    select_trailing_def(&mut adapter, &mut context, document, &mut shaper);
    // target == start（offset 4）：选区头。
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &pointer_down(15.0, 18.0),
            Duration::from_millis(2_000),
            Some(&mut shaper),
        )
        .unwrap();
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &pointer_move(2.0, 18.0),
            Duration::from_millis(2_010),
            Some(&mut shaper),
        )
        .unwrap();
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &pointer_up(2.0, 18.0),
            Duration::from_millis(2_020),
            Some(&mut shaper),
        )
        .unwrap();
    assert_eq!(
        textarea_selection(&context, node),
        ("abc\ndef".into(), 7, 4)
    );
    // target == end（offset 7）：选区尾。
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &pointer_down(15.0, 18.0),
            Duration::from_millis(3_000),
            Some(&mut shaper),
        )
        .unwrap();
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &pointer_move(35.0, 18.0),
            Duration::from_millis(3_010),
            Some(&mut shaper),
        )
        .unwrap();
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &pointer_up(35.0, 18.0),
            Duration::from_millis(3_020),
            Some(&mut shaper),
        )
        .unwrap();
    assert_eq!(
        textarea_selection(&context, node),
        ("abc\ndef".into(), 7, 4)
    );
    assert!(events.lock().unwrap().is_empty());
}

/// Alt 拖拽 = 复制：原文本保留，选区落在插入的副本上。
#[test]
fn alt_drag_selection_copies_text() {
    let (mut context, document, node, events) = drag_drop_editor();
    let mut shaper = MeasureTextShaper;
    let mut adapter = TestInput::default();
    select_trailing_def(&mut adapter, &mut context, document, &mut shaper);
    let alt = InputModifiers {
        alt: true,
        ..Default::default()
    };
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &drag_pointer_event(PointerPhase::Down, 15.0, 18.0, alt),
            Duration::from_millis(2_000),
            Some(&mut shaper),
        )
        .unwrap();
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &drag_pointer_event(PointerPhase::Move, 0.0, 6.0, alt),
            Duration::from_millis(2_010),
            Some(&mut shaper),
        )
        .unwrap();
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &drag_pointer_event(PointerPhase::Up, 0.0, 6.0, alt),
            Duration::from_millis(2_020),
            Some(&mut shaper),
        )
        .unwrap();
    assert_eq!(
        textarea_selection(&context, node),
        ("defabc\ndef".into(), 0, 3)
    );
    assert_eq!(*events.lock().unwrap(), vec!["defabc\ndef".to_owned()]);
}

/// 低于阈值：按下选区后小位移释放不移动文本，按原点击语义落 caret。
#[test]
fn selection_press_below_threshold_falls_back_to_click() {
    let (mut context, document, node, events) = drag_drop_editor();
    let mut shaper = MeasureTextShaper;
    let mut adapter = TestInput::default();
    select_trailing_def(&mut adapter, &mut context, document, &mut shaper);
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &drag_pointer_event(PointerPhase::Down, 15.0, 18.0, InputModifiers::default()),
            Duration::from_millis(2_000),
            Some(&mut shaper),
        )
        .unwrap();
    // 2px 位移，未过阈值。
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &drag_pointer_event(PointerPhase::Move, 13.0, 18.0, InputModifiers::default()),
            Duration::from_millis(2_010),
            Some(&mut shaper),
        )
        .unwrap();
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &drag_pointer_event(PointerPhase::Up, 13.0, 18.0, InputModifiers::default()),
            Duration::from_millis(2_020),
            Some(&mut shaper),
        )
        .unwrap();
    assert_eq!(
        textarea_selection(&context, node),
        ("abc\ndef".into(), 5, 5)
    );
    assert!(events.lock().unwrap().is_empty());
}

/// Esc 取消拖拽：文本与选区保持原状，后续释放不落文本。
#[test]
fn escape_cancels_selection_drag() {
    let (mut context, document, node, events) = drag_drop_editor();
    let mut shaper = MeasureTextShaper;
    let mut adapter = TestInput::default();
    select_trailing_def(&mut adapter, &mut context, document, &mut shaper);
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &drag_pointer_event(PointerPhase::Down, 15.0, 18.0, InputModifiers::default()),
            Duration::from_millis(2_000),
            Some(&mut shaper),
        )
        .unwrap();
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &drag_pointer_event(PointerPhase::Move, 0.0, 6.0, InputModifiers::default()),
            Duration::from_millis(2_010),
            Some(&mut shaper),
        )
        .unwrap();
    assert!(
        adapter
            .dispatch_with_shaper(
                &mut context,
                document,
                &plain_key("Escape"),
                Duration::from_millis(2_015),
                Some(&mut shaper),
            )
            .unwrap()
            .prevent_default
    );
    adapter
        .dispatch_with_shaper(
            &mut context,
            document,
            &pointer_up(0.0, 6.0),
            Duration::from_millis(2_020),
            Some(&mut shaper),
        )
        .unwrap();
    assert_eq!(
        textarea_selection(&context, node),
        ("abc\ndef".into(), 7, 4)
    );
    assert!(events.lock().unwrap().is_empty());
}

#[test]
fn line_transformation_keys_decline_on_single_line_fields() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(document, TextInput::new("abc"))
        .unwrap();
    let node = input.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut adapter = TestInput::default();

    // 单行字段没有行块语义：这些键不消费，留给通用路由。
    let ctrl_shift = InputModifiers {
        control: true,
        shift: true,
        ..InputModifiers::default()
    };
    assert!(
        !adapter
            .dispatch(&mut context, document, &edit_key("k", None, ctrl_shift))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node).0, "abc");
}

#[test]
fn page_keys_page_by_logical_lines_without_a_shaper() {
    let value = (0..40)
        .map(|index| format!("l{index}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new(value.clone()))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::caret(1);
        })
        .unwrap();
    let mut adapter = TestInput::default();

    // 无 shaper：固定 15 个逻辑行。第 15 行起点在 10 个 3 字节行 + 5 个
    // 4 字节行之后，保持第 1 列。
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("PageDown"))
            .unwrap()
            .prevent_default
    );
    let line15 = 10 * 3 + 5 * 4;
    assert_eq!(
        textarea_selection(&context, node),
        (value.clone(), line15 + 1, line15 + 1)
    );
    assert!(
        adapter
            .dispatch(&mut context, document, &plain_key("PageUp"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node), (value.clone(), 1, 1));

    // Shift+PageDown 扩展选区（锚点保留在原列）。
    assert!(
        adapter
            .dispatch(&mut context, document, &shift_key("PageDown"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node), (value, 1, line15 + 1));
}

#[test]
fn page_keys_with_a_shaper_move_one_viewport_and_clamp() {
    let value = (0..10)
        .map(|index| format!("l{index}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new(value.clone()))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut layout = MutationQueue::new();
    layout.write_layout(
        node,
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 300.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::caret(0);
        })
        .unwrap();
    let mut shaper = MeasureTextShaper;
    let mut adapter = TestInput::default();

    // 视口高于文档：一次 PageDown 钳制到文档末尾，PageUp 回到首行。
    assert!(
        adapter
            .dispatch_with_shaper(
                &mut context,
                document,
                &plain_key("PageDown"),
                Duration::ZERO,
                Some(&mut shaper),
            )
            .unwrap()
            .prevent_default
    );
    // 目标列保持 0：落在最后一行行首（而非文档末尾偏移）。
    assert_eq!(textarea_selection(&context, node), (value.clone(), 27, 27));
    assert!(
        adapter
            .dispatch_with_shaper(
                &mut context,
                document,
                &plain_key("PageUp"),
                Duration::ZERO,
                Some(&mut shaper),
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selection(&context, node), (value, 0, 0));
}

fn textarea_selections(
    context: &AppContext,
    node: StableNodeId,
) -> (String, (usize, usize), Vec<(usize, usize)>) {
    let state = context.world().text_input(node).unwrap();
    (
        state.value.to_owned(),
        (state.selection.anchor, state.selection.focus),
        state
            .additional_selections
            .iter()
            .map(|selection| (selection.anchor, selection.focus))
            .collect(),
    )
}

fn set_selections(
    context: &mut AppContext,
    area: Entity<TextArea>,
    primary: (usize, usize),
    additional: Vec<(usize, usize)>,
) {
    context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::new(primary.0, primary.1);
            area.state.additional_selections = additional
                .into_iter()
                .map(|(anchor, focus)| TextSelection::new(anchor, focus))
                .collect();
        })
        .unwrap();
}

#[test]
fn editor_render_options_default_off_and_opt_in_drives_derived_presentation() {
    // 四个渲染选项默认关闭：未开启时不产生任何派生标记。
    let defaults = TextArea::new("alpha beta\nalpha");
    assert!(!defaults.occurrence_highlight);
    assert!(!defaults.relative_line_numbers);
    assert!(!defaults.show_whitespace);
    assert!(defaults.wrap_guides.is_empty());

    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(
            document,
            TextArea::new("alpha beta\nalpha")
                .line_numbers(true)
                .relative_line_numbers(true)
                .occurrence_highlight(true)
                .show_whitespace(true)
                .wrap_guides(std::sync::Arc::from([4])),
        )
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut layout = MutationQueue::new();
    layout.write_layout(
        node,
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 40.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    let work = context.take_system_work();
    context.world_mut().resolve_styles(&work.style).unwrap();
    context
        .world_mut()
        .shape_text(&work.text, &mut MeasureTextShaper)
        .unwrap();

    let presentation = context
        .world()
        .text_input_presentation(node)
        .expect("presentation");
    // 出现高亮：光标（值末尾）停在第二行 "alpha" 上，该出现不画；
    // 全词匹配排除前缀，只剩第一行的 "alpha" 一条。
    assert_eq!(presentation.occurrence_marks.len(), 1);
    // 空白显示：行内一个空格（"alpha beta"），换行不标记。
    assert_eq!(presentation.whitespace_marks.len(), 1);
    // wrap guide：列 4 一个 x 位置。
    assert_eq!(presentation.wrap_guides.len(), 1);
    // 相对行号：光标（值末尾）在第 2 行，显示绝对 2；第 1 行距离 1。
    assert_eq!(presentation.line_numbers, vec![1, 2]);
}

#[test]
fn textarea_wheel_scrolls_internal_text_and_survives_projection() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("line\n".repeat(120)))
        .unwrap();
    let node = area.stable_id();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        node,
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 80.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    let work = context.take_system_work();
    context.world_mut().resolve_styles(&work.style).unwrap();
    context
        .world_mut()
        .shape_text(&work.text, &mut MeasureTextShaper)
        .unwrap();
    context.rebuild_hit_test(document);
    let event = wheel_fixture! {
        x: 60.0,
        y: 40.0,
        delta_x: 0.0,
        delta_y: -120.0,
        line_delta: false,
        modifiers: Default::default(),
    };
    assert!(
        TestInput::default()
            .dispatch(&mut context, document, &event)
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        context.read(area, |area| area.scroll_offset.y).unwrap(),
        120.0
    );
    context
        .update_component(area, |area, _| area.invalid = true)
        .unwrap();
    assert_eq!(context.world().scroll_offset(node).unwrap().y, 120.0);
}

#[test]
fn multi_cursor_typing_deleting_and_newline_edit_every_selection() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("ab\ncd"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let events = track_text_changed(&mut context, area);
    let mut adapter = TestInput::default();
    set_selections(&mut context, area, (1, 1), vec![(4, 4)]);

    // 打字：每个光标各插入一个字符，一次事件。
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &edit_key("x", Some("x"), InputModifiers::default())
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("axb\ncxd".into(), (2, 2), vec![(6, 6)])
    );
    assert_eq!(events.lock().unwrap().len(), 1);

    // 退格：每个光标各删除一个字符。
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &edit_key("Backspace", None, InputModifiers::default())
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        // 第二个光标删掉 c 后的 x，落在 c、d 之间（偏移 4）。
        ("ab\ncd".into(), (1, 1), vec![(4, 4)])
    );
    assert_eq!(events.lock().unwrap().len(), 2);

    // Enter：每个光标各换一行（无代码编辑，无自动缩进）。
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &edit_key("Enter", Some("\n"), InputModifiers::default())
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("a\nb\nc\nd".into(), (2, 2), vec![(6, 6)])
    );
    assert_eq!(events.lock().unwrap().len(), 3);
}

#[test]
fn copy_joins_multi_cursor_selections_and_paste_hits_every_cursor() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("ab cd"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut adapter = TestInput::default();
    let meta = |key: &str| {
        edit_key(
            key,
            None,
            InputModifiers {
                meta: true,
                ..InputModifiers::default()
            },
        )
    };
    set_selections(&mut context, area, (0, 2), vec![(3, 5)]);

    // Cmd+C：多选区按序拼接（Zed 语义，换行连接）。
    assert!(
        adapter
            .dispatch(&mut context, document, &meta("c"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(adapter.clipboard(), Some("ab\ncd"));

    // Cmd+V：同一段文本插入到每个光标。
    set_selections(&mut context, area, (0, 0), vec![(5, 5)]);
    assert!(
        adapter
            .dispatch(&mut context, document, &meta("v"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(
        textarea_selections(&context, node),
        ("ab\ncdab cdab\ncd".into(), (5, 5), vec![(15, 15)])
    );

    // Cmd+X：多选区剪切一并删除。
    set_selections(&mut context, area, (0, 2), vec![(8, 10)]);
    assert!(
        adapter
            .dispatch(&mut context, document, &meta("x"))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selections(&context, node).0, "\ncdab ab\ncd");
}

#[test]
fn ime_commit_scopes_to_the_primary_cursor_and_remaps_others() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("ab\ncd"))
        .unwrap();
    let node = area.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut adapter = TestInput::default();
    set_selections(&mut context, area, (2, 2), vec![(4, 4)]);

    assert!(
        adapter
            .dispatch_ime(
                &mut context,
                document,
                &CompositionInput::Commit("X".into())
            )
            .unwrap()
            .prevent_default
    );
    // 只有主光标收到提交文本，附加光标随编辑平移。
    assert_eq!(
        textarea_selections(&context, node),
        ("abX\ncd".into(), (3, 3), vec![(5, 5)])
    );
}

#[test]
fn single_line_fields_reject_multi_cursor_gestures() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let input = context
        .create_component(document, TextInput::new("hi"))
        .unwrap();
    let node = input.stable_id();
    assert!(context.focus_node(document, node).unwrap());
    let mut adapter = TestInput::default();
    let alt_cmd = InputModifiers {
        alt: true,
        meta: true,
        ..InputModifiers::default()
    };
    let meta = InputModifiers {
        meta: true,
        ..InputModifiers::default()
    };

    // Alt+Cmd+Down 回落到普通移动（meta=DocEnd），不加光标。
    // 先把光标挪到行首，DocEnd 才有位移。
    context
        .update_component(input, |input, _cx| {
            input.state.selection = TextSelection::caret(0);
        })
        .unwrap();
    assert!(
        adapter
            .dispatch(
                &mut context,
                document,
                &edit_key("ArrowDown", None, alt_cmd)
            )
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selections(&context, node).1, (2, 2));
    assert_eq!(textarea_selections(&context, node).2, vec![]);

    // Cmd+D 不消费、不产生附加光标。
    assert!(
        !adapter
            .dispatch(&mut context, document, &edit_key("d", None, meta))
            .unwrap()
            .prevent_default
    );
    assert_eq!(textarea_selections(&context, node).2, vec![]);
}

#[test]
fn alt_click_adds_and_removes_cursors_and_plain_click_collapses() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("first\nsecond"))
        .unwrap();
    let node = area.stable_id();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        node,
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 64.0,
        },
    );
    layout.set_widget_visual(
        node,
        Some(crate::TextInputVisual {
            placeholder: std::sync::Arc::from(""),
            size: nana_ui_core::ControlSize::Medium,
            secure: false,
            invalid: false,
            steppers: false,
            character_counter: None,
            diagnostics: std::sync::Arc::from([]),
            matches: std::sync::Arc::from([]),
            color_swatches: std::sync::Arc::from([]),
            atoms: Arc::from([]),
            line_numbers: false,
            indent_guides: None,
            folds: std::sync::Arc::from([]),
            git_marks: std::sync::Arc::from([]),
            editor_options: Default::default(),
        }),
    );
    context.commit_mutations(layout).unwrap();
    context.take_system_work();
    context.rebuild_hit_test(document);

    let mut shaper = MeasureTextShaper;
    let mut adapter = TestInput::default();
    let click = |x: f32, y: f32, alt: bool| {
        pointer_fixture! {
            phase: PointerPhase::Down,
            pointer_id: 7,
            pointer_type: PointerType::Mouse,
            x,
            y,
            screen_x: x,
            screen_y: y,
            button: 0,
            buttons: 1,
            pressure: 1.0,
            tangential_pressure: 0.0,
            tilt_x: 0,
            tilt_y: 0,
            twist: 0,
            is_primary: true,
            activation_click: false,
            modifiers: if alt {
                InputModifiers {
                    alt: true,
                    ..InputModifiers::default()
                }
            } else {
                InputModifiers::default()
            },
        }
    };
    struct Ctx<'a> {
        context: &'a mut AppContext,
        shaper: &'a mut MeasureTextShaper,
    }
    let mut ctx = Ctx {
        context: &mut context,
        shaper: &mut shaper,
    };
    let mut dispatch_down = |ctx: &mut Ctx, event: &Gesture, at: u64| -> bool {
        adapter
            .dispatch_with_shaper(
                ctx.context,
                document,
                event,
                Duration::from_millis(at),
                Some(&mut *ctx.shaper),
            )
            .unwrap()
            .prevent_default
    };

    // 先用普通点击探出 (2, 20) 落点的字符偏移（不依赖具体行高）。
    assert!(dispatch_down(&mut ctx, &click(2.0, 20.0, false), 1_000));
    let probe = textarea_selections(ctx.context, node).1;
    assert_eq!(probe.0, probe.1);
    // 把主光标挪到文档末尾，让目标点空出来。
    ctx.context
        .update_component(area, |area, _cx| {
            area.state.selection = TextSelection::caret("first\nsecond".len());
        })
        .unwrap();

    // Alt+点击同一点：新增一个光标。
    assert!(dispatch_down(&mut ctx, &click(2.0, 20.0, true), 2_000));
    assert_eq!(
        textarea_selections(ctx.context, node),
        ("first\nsecond".into(), (12, 12), vec![probe])
    );

    // 时间错开避免双击判定；再次 Alt+点击同一点：移除该光标。
    assert!(dispatch_down(&mut ctx, &click(2.0, 20.0, true), 3_000));
    assert_eq!(textarea_selections(ctx.context, node).2, vec![]);

    // Alt+点击第一行行首（主光标不在该处）：新增光标。
    assert!(dispatch_down(&mut ctx, &click(2.0, 4.0, true), 4_000));
    assert_eq!(textarea_selections(ctx.context, node).2, vec![(0, 0)]);

    // 普通点击：天然塌缩回单光标。
    assert!(dispatch_down(&mut ctx, &click(2.0, 4.0, false), 5_000));
    assert_eq!(
        textarea_selections(ctx.context, node),
        ("first\nsecond".into(), (0, 0), vec![])
    );
}

#[test]
fn arrow_keys_move_an_open_context_menu_and_enter_activates_it() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let trigger = context
        .create_component(document, Button::new("窗口"))
        .unwrap();
    context.focus_node(document, trigger.stable_id()).unwrap();
    let host = context
        .create_component(document, OverlayHost::new())
        .unwrap();
    let menu = context
        .create_component(
            document,
            crate::ContextMenu::new(8.0, 12.0)
                .items([
                    crate::ContextMenuItem::new("pin", "取消窗口置顶").disabled(true),
                    crate::ContextMenuItem::new("full", "全屏"),
                    crate::ContextMenuItem::new("close", "关闭"),
                ])
                .open(true),
        )
        .unwrap();
    context.append_child(host, menu).unwrap();
    context.activate_overlay(host, menu).unwrap();
    assert_eq!(
        context.active_runtime_overlay(document).unwrap().kind,
        crate::RuntimeOverlayKind::Menu
    );

    let mut input = TestInput::default();
    let press = |context: &mut AppContext, input: &mut TestInput, key: &str| {
        input
            .dispatch(context, document, &plain_key(key))
            .unwrap()
            .handled
    };
    assert!(press(&mut context, &mut input, "ArrowDown"));
    assert_eq!(
        context.read(menu, |menu| menu.highlighted).unwrap(),
        Some(1)
    );
    assert_eq!(context.world().focused(document), Some(trigger.stable_id()));
    let focused_label = context
        .world()
        .project_accessibility(document)
        .into_iter()
        .find(|node| node.role == crate::AccessibilityRole::MenuItem && node.focused)
        .and_then(|node| node.label.map(|label| label.to_string()));
    assert_eq!(focused_label.as_deref(), Some("全屏"));

    assert!(press(&mut context, &mut input, "ArrowDown"));
    assert_eq!(
        context.read(menu, |menu| menu.highlighted).unwrap(),
        Some(2)
    );
    assert!(press(&mut context, &mut input, "ArrowDown"));
    assert_eq!(
        context.read(menu, |menu| menu.highlighted).unwrap(),
        Some(1)
    );
    assert!(press(&mut context, &mut input, "ArrowUp"));
    assert_eq!(
        context.read(menu, |menu| menu.highlighted).unwrap(),
        Some(2)
    );
    assert!(press(&mut context, &mut input, "Home"));
    assert_eq!(
        context.read(menu, |menu| menu.highlighted).unwrap(),
        Some(1)
    );
    assert!(press(&mut context, &mut input, "End"));
    assert_eq!(
        context.read(menu, |menu| menu.highlighted).unwrap(),
        Some(2)
    );
    assert!(press(&mut context, &mut input, "Enter"));
    assert!(!context.read(menu, |menu| menu.open).unwrap());
    assert!(context.active_runtime_overlay(document).is_none());
}

/// The row under the pointer takes an open context menu's highlight, the one
/// the arrow keys move and a screen reader is on. A disabled row does not,
/// leaving the menu clears it, and a press still chooses the row.
#[test]
fn the_pointer_moves_an_open_context_menu_highlight() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let host = context
        .create_component(document, OverlayHost::new())
        .unwrap();
    let menu = context
        .create_component(
            document,
            crate::ContextMenu::new(8.0, 12.0)
                .items([
                    crate::ContextMenuItem::new("pin", "取消窗口置顶").disabled(true),
                    crate::ContextMenuItem::new("full", "全屏"),
                    crate::ContextMenuItem::new("close", "关闭"),
                ])
                .open(true),
        )
        .unwrap();
    context.append_child(host, menu).unwrap();
    context.activate_overlay(host, menu).unwrap();
    context
        .layout_document(document, crate::LayoutViewport::new(400.0, 300.0))
        .unwrap();
    context.rebuild_hit_test(document);
    let chosen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&chosen);
    context
        .on(menu, move |_, event: &crate::ContextMenuEvent, _| {
            sink.lock().unwrap().push(event.clone())
        })
        .unwrap();
    let Some(crate::MenuSurfaceGeometry { options, .. }) =
        context.world().menu_surface_geometry(menu.stable_id())
    else {
        panic!("an open context menu draws its rows");
    };
    let row = |index: usize| {
        let bounds = options[index].bounds;
        (
            bounds.x + bounds.width / 2.0,
            bounds.y + bounds.height / 2.0,
        )
    };
    let highlighted = |context: &AppContext| context.read(menu, |menu| menu.highlighted).unwrap();
    let mut input = TestInput::default();
    let mut send = |context: &mut AppContext, phase, (x, y): (f32, f32)| {
        input
            .dispatch(context, document, &pointer(phase, x, y))
            .unwrap();
    };
    send(&mut context, PointerPhase::Move, row(2));
    assert_eq!(highlighted(&context), Some(2));
    let focused = context
        .world()
        .project_accessibility(document)
        .into_iter()
        .find(|node| node.role == crate::AccessibilityRole::MenuItem && node.focused)
        .and_then(|node| node.label);
    assert_eq!(focused.as_deref(), Some("关闭"));
    send(&mut context, PointerPhase::Move, row(0));
    assert_eq!(highlighted(&context), Some(2));
    send(&mut context, PointerPhase::Move, (390.0, 290.0));
    assert_eq!(highlighted(&context), None);
    for phase in [PointerPhase::Move, PointerPhase::Down, PointerPhase::Up] {
        send(&mut context, phase, row(1));
    }
    assert_eq!(
        chosen.lock().unwrap().as_slice(),
        [crate::ContextMenuEvent::Select(Arc::from("full"))]
    );
}

/// A click on a row the scrollport half clips focuses it where it is: the
/// press does not scroll it into view, so the release lands on the same row
/// and the click activates it.
#[test]
fn a_click_on_a_half_clipped_row_does_not_scroll_it() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let mut viewport = NodeStyle::default();
    {
        let layout = std::sync::Arc::make_mut(&mut viewport.layout);
        layout.width = Some(nana_ui_core::LengthSpec::Px(200.0));
        layout.height = Some(nana_ui_core::LengthSpec::Px(130.0));
    }
    let scroll = context
        .create_component(
            document,
            ScrollView::new(ScrollAxes::Vertical).style(viewport),
        )
        .unwrap();
    let mut rows = Vec::new();
    for index in 0..5 {
        let mut row = Button::new(format!("Row {index}"));
        {
            let layout = std::sync::Arc::make_mut(&mut row.style.layout);
            layout.width = Some(nana_ui_core::LengthSpec::Fill);
            layout.height = Some(nana_ui_core::LengthSpec::Px(40.0));
            layout.min_height = Some(nana_ui_core::LengthSpec::Px(40.0));
            layout.max_height = Some(nana_ui_core::LengthSpec::Px(40.0));
        }
        row.style.set_control_height(None);
        let row = context.create_component(document, row).unwrap();
        context.append_child(scroll, row).unwrap();
        rows.push(row);
    }
    context
        .layout_document(document, crate::LayoutViewport::new(200.0, 130.0))
        .unwrap();
    context.rebuild_hit_test(document);
    let activated = Arc::new(Mutex::new(Vec::new()));
    for row in &rows {
        let seen = Arc::clone(&activated);
        let id = row.stable_id();
        context
            .on(*row, move |_, _: &Activate, _| {
                seen.lock().unwrap().push(id)
            })
            .unwrap();
    }
    let target = rows[3].stable_id();
    let row_box = context.world().component_layout_box(target).unwrap();
    let y = row_box.y + 5.0;
    assert!(y < 130.0, "the press lands on the visible part of row 3");
    let mut adapter = TestInput::default();
    for phase in [PointerPhase::Down, PointerPhase::Up] {
        adapter
            .dispatch(&mut context, document, &pointer(phase, 100.0, y))
            .unwrap();
    }
    assert_eq!(context.world().focused(document), Some(target));
    assert_eq!(
        context.world().scroll_offset(scroll.stable_id()).unwrap().y,
        0.0
    );
    assert_eq!(*activated.lock().unwrap(), vec![target]);
}

/// A field in a scrolled view places the caret where its text shows.
#[test]
fn a_press_in_a_scrolled_field_places_the_caret_where_the_text_shows() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let mut viewport = NodeStyle::default();
    {
        let layout = std::sync::Arc::make_mut(&mut viewport.layout);
        layout.width = Some(nana_ui_core::LengthSpec::Px(240.0));
        layout.height = Some(nana_ui_core::LengthSpec::Px(60.0));
        layout.direction = Some(nana_ui_core::FlexDirection::Row);
    }
    let scroll = context
        .create_component(
            document,
            ScrollView::new(ScrollAxes::Horizontal).style(viewport),
        )
        .unwrap();
    let spacer = crate::Stack::column(0.0).with_layout(|layout| {
        layout.width = Some(nana_ui_core::LengthSpec::Px(300.0));
        layout.height = Some(nana_ui_core::LengthSpec::Px(32.0));
        layout.flex_shrink = Some(0.0);
    });
    let spacer = context.create_component(document, spacer).unwrap();
    context.append_child(scroll, spacer).unwrap();
    let mut field = TextInput::new("hello world");
    {
        let layout = std::sync::Arc::make_mut(&mut field.style.layout);
        layout.width = Some(nana_ui_core::LengthSpec::Px(200.0));
        layout.flex_shrink = Some(0.0);
    }
    let input = context.create_component(document, field).unwrap();
    context.append_child(scroll, input).unwrap();
    let layout_viewport = crate::LayoutViewport::new(400.0, 200.0);
    let mut shaper = MeasureTextShaper;
    context.layout_document(document, layout_viewport).unwrap();
    context
        .scroll_to(scroll, crate::ScrollOffset { x: 300.0, y: 0.0 })
        .unwrap();
    context.layout_document(document, layout_viewport).unwrap();
    let work = context.take_system_work();
    context
        .world_mut()
        .shape_text(&work.text, &mut shaper)
        .unwrap();
    context.rebuild_hit_test(document);
    let node = input.stable_id();
    let field_box = context.world().layout_box(node).unwrap();
    // Near the field's right edge where it shows: 300 px left of its box.
    let (x, y) = (
        field_box.x - 300.0 + 190.0,
        field_box.y + field_box.height / 2.0,
    );
    let mut adapter = TestInput::default();
    for (phase, at) in [(PointerPhase::Down, 1_000), (PointerPhase::Up, 1_020)] {
        adapter
            .dispatch_with_shaper(
                &mut context,
                document,
                &pointer(phase, x, y),
                Duration::from_millis(at),
                Some(&mut shaper),
            )
            .unwrap();
    }
    assert_eq!(
        textarea_selection(&context, node),
        ("hello world".into(), 11, 11)
    );
}

#[test]
fn composer_enter_submits_shift_enter_wraps_and_ime_confirmation_does_not_submit() {
    use std::sync::{Arc, Mutex};
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let area = context
        .create_component(document, TextArea::new("你好").submit_on_enter(true))
        .unwrap();
    context.focus_node(document, area.stable_id()).unwrap();
    let submitted = Arc::new(Mutex::new(Vec::new()));
    let output = submitted.clone();
    context
        .on(area, move |_, event: &crate::TextSubmitted, _| {
            output.lock().unwrap().push(event.value.clone())
        })
        .unwrap();
    let mut input = TestInput::default();
    input
        .dispatch(&mut context, document, &plain_key("Enter"))
        .unwrap();
    assert_eq!(*submitted.lock().unwrap(), ["你好"]);
    assert_eq!(textarea_selection(&context, area.stable_id()).0, "你好");
    input
        .dispatch(&mut context, document, &shift_key("Enter"))
        .unwrap();
    assert_eq!(textarea_selection(&context, area.stable_id()).0, "你好\n");
    assert_eq!(submitted.lock().unwrap().len(), 1);
    context
        .set_ime_preedit(document, String::new(), None)
        .unwrap();
    input
        .dispatch(&mut context, document, &plain_key("Enter"))
        .unwrap();
    assert_eq!(textarea_selection(&context, area.stable_id()).0, "你好\n");
    assert_eq!(submitted.lock().unwrap().len(), 1);
    context
        .set_ime_preedit(document, "shi".into(), None)
        .unwrap();
    input
        .dispatch(&mut context, document, &plain_key("Enter"))
        .unwrap();
    assert_eq!(submitted.lock().unwrap().len(), 1);
    assert_eq!(textarea_selection(&context, area.stable_id()).0, "你好\n");
    context.commit_ime(document, "世").unwrap();
    context
        .update_component(area, |area, _| area.read_only = true)
        .unwrap();
    input
        .dispatch(&mut context, document, &plain_key("Enter"))
        .unwrap();
    assert_eq!(submitted.lock().unwrap().len(), 1);
}

/// An unfocused single-line field longer than its box shows its start, as a
/// browser's does, not the end its caret was left at; focused, it follows
/// the caret. The press that focuses it lands on the character the user
/// saw there, not on one of the hidden tail's.
#[test]
fn an_unfocused_field_shows_its_start_and_its_focusing_click_lands_there() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let value = "abcdefghijklmnopqrstuvwxyz0123456789";
    let input = context
        .create_component(
            document,
            TextInput::new(value).style(crate::NodeStyle {
                layout: std::sync::Arc::new(nana_ui_core::LayoutStyle {
                    padding: Some(nana_ui_core::LengthSpec::Px(0.0)),
                    font_size: Some(10.0),
                    line_height: Some(nana_ui_core::LineHeightSpec::Absolute(12.0)),
                    ..nana_ui_core::LayoutStyle::default()
                }),
                ..crate::NodeStyle::default()
            }),
        )
        .unwrap();
    let node = input.stable_id();
    let mut layout = MutationQueue::new();
    layout.write_layout(
        node,
        LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 60.0,
            height: 20.0,
        },
    );
    context.commit_mutations(layout).unwrap();
    context.take_system_work();
    context.rebuild_hit_test(document);
    let mut shaper = MeasureTextShaper;
    let mut text_x = |context: &mut AppContext| {
        context.resolve_styles(&[node]).unwrap();
        context.shape_text(&[node], &mut shaper).unwrap();
        let Some(text) = context.world().text_input_geometry(node).map(|g| g.text) else {
            panic!("no field geometry");
        };
        text.bounds.x
    };
    let start = text_x(&mut context);
    assert_eq!(
        context.world().text_input(node).unwrap().selection.focus,
        value.len(),
        "the caret is left at the end"
    );
    assert!(context.focus_node(document, node).unwrap());
    assert!(
        text_x(&mut context) < start,
        "focused, it shows the caret at the end"
    );
    assert!(context.clear_focus(document).unwrap());
    assert_eq!(
        text_x(&mut context),
        start,
        "unfocused, it shows its start again"
    );

    let mut adapter = TestInput::default();
    for (gesture, at) in [
        (pointer_down(3.0, 10.0), 1_000),
        (pointer_up(3.0, 10.0), 1_010),
    ] {
        adapter
            .dispatch_with_shaper(
                &mut context,
                document,
                &gesture,
                Duration::from_millis(at),
                Some(&mut shaper),
            )
            .unwrap();
    }
    assert_eq!(context.world().focused(document), Some(node));
    let caret = context.world().text_input(node).unwrap().selection.focus;
    assert!(
        caret <= 1,
        "the click lands at the start it saw, not at {caret}"
    );
}

#[test]
fn enter_clearing_focus_delivers_focus_within_immediately_before_reactive_update() {
    let mut context = AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let root = context
        .create_component(document, crate::Stack::column(0.0))
        .unwrap();
    let value = crate::view::signal(String::from("before"));
    let input_ref = crate::view::node_ref();
    let focus_within = Arc::new(Mutex::new(Vec::new()));
    let fw_log = focus_within.clone();
    context
        .mount_view(root.stable_id(), move || {
            crate::view::text_input()
                .node_ref(input_ref)
                .value(value)
                .on(move |ev: &crate::FocusWithinChanged| {
                    fw_log.lock().unwrap().push(ev.focused);
                })
                .on_cx(move |_: &mut TextInput, _: &crate::TextSubmitted, cx| {
                    cx.mutations().request_focus(document, None);
                })
        })
        .unwrap();

    let input_node = input_ref.get().expect("mounted text input");
    assert!(context.focus_node(document, input_node).unwrap());
    assert_eq!(*focus_within.lock().unwrap(), vec![true]);

    let mut adapter = TestInput::default();
    adapter
        .dispatch(&mut context, document, &plain_key("Enter"))
        .unwrap();
    assert_eq!(context.world().focused(document), None);
    assert_eq!(
        *focus_within.lock().unwrap(),
        vec![true, false],
        "FocusWithinChanged {{ focused: false }} must fire immediately on submit blur"
    );

    value.set(String::from("after"));
    context.flush_reactive().unwrap();
    assert_eq!(
        context.world().text_input(input_node).unwrap().value,
        "after"
    );
    assert_eq!(*focus_within.lock().unwrap(), vec![true, false]);
}
