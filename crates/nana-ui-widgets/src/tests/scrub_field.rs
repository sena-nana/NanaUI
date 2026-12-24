use crate::view::fields;
use crate::view::*;
use crate::{
    ColorField, CurveField, NumberInput, RangeDragState, RangeField, ScrubChanged, ScrubDragging,
    ScrubField, ScrubInput,
};
use nana_ui_runtime::view::{NonEmpty, WhileIdle, node_ref, signal, widget};
use nana_ui_runtime::{AppContext, DocumentId, Entity};
use std::sync::{Arc, Mutex};

#[test]
fn scrub_field_drags_types_steps_and_shows_mixed_values() {
    use nana_ui_input::{
        InputModifiers, InputPayload, KeyInput, KeyState, LogicalKey, PhysicalKey, PointerInput,
        PointerPhase,
    };

    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let field = context
        .create_component(
            document,
            ScrubField::new(1.0)
                .range(0.0, 10.0)
                .step(0.1)
                .precision(2)
                .label("X")
                .unit("px"),
        )
        .unwrap();
    // a view assembles on build; a component created by hand is assembled by its creator
    assert!(ScrubField::assemble(&mut context, field).unwrap());
    context
        .on(field, |_, e: &ScrubInput, _| {
            HEARD.lock().unwrap().push(format!("input {:.2}", e.value))
        })
        .unwrap();
    context
        .on(field, |_, e: &ScrubChanged, _| {
            HEARD
                .lock()
                .unwrap()
                .push(format!("changed {:.2}", e.value))
        })
        .unwrap();
    context
        .on(field, |_, e: &ScrubDragging, _| {
            HEARD
                .lock()
                .unwrap()
                .push(format!("dragging {}", e.dragging))
        })
        .unwrap();
    let relayout = |context: &mut AppContext| {
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(300.0, 100.0))
            .unwrap();
        context.rebuild_hit_test(document);
    };
    relayout(&mut context);
    let texts =
        |context: &AppContext| -> Vec<String> {
            let parts = nana_ui_runtime::__framework::cx_assembled_slot::<
                crate::scrub_field::ScrubParts,
            >(context, field.stable_id())
            .copied()
            .unwrap();
            [parts.label, parts.value]
                .iter()
                .map(|id| context.world().text(*id).unwrap_or("").to_owned())
                .collect()
        };
    assert_eq!(texts(&context), ["X", "1.00 px"]);
    let take = || std::mem::take(&mut *HEARD.lock().unwrap());
    let mut input = nana_ui_runtime::HeadlessInput::bind(&mut context, document);
    let ctrl = InputModifiers {
        control: true,
        ..InputModifiers::empty()
    };
    let at = |phase, x: f32, modifiers| {
        InputPayload::Pointer(PointerInput {
            modifiers,
            ..PointerInput::mouse(phase, x, 10.0)
        })
    };
    let none = InputModifiers::empty();

    // drag: 10 px at 0.1 per px, then 10 px finer with Ctrl; one commit at the end
    input
        .route(&mut context, at(PointerPhase::Down, 50.0, none))
        .unwrap();
    input
        .route(&mut context, at(PointerPhase::Move, 51.0, none))
        .unwrap();
    assert!(take().is_empty(), "inside the click slop");
    input
        .route(&mut context, at(PointerPhase::Move, 60.0, none))
        .unwrap();
    input
        .route(&mut context, at(PointerPhase::Move, 70.0, ctrl))
        .unwrap();
    input
        .route(&mut context, at(PointerPhase::Up, 70.0, ctrl))
        .unwrap();
    assert_eq!(
        take(),
        [
            "dragging true",
            "input 2.00",
            "input 2.10",
            "dragging false",
            "changed 2.10"
        ]
    );
    assert_eq!(context.read(field, |f| f.value).unwrap(), 2.1);

    // the bounds hold
    input
        .route(&mut context, at(PointerPhase::Down, 50.0, none))
        .unwrap();
    input
        .route(&mut context, at(PointerPhase::Move, 290.0, none))
        .unwrap();
    input
        .route(&mut context, at(PointerPhase::Up, 290.0, none))
        .unwrap();
    assert_eq!(context.read(field, |f| f.value).unwrap(), 10.0);
    take();

    // a click types: the input takes the focus; Enter commits and gives it back
    input
        .route(&mut context, at(PointerPhase::Down, 50.0, none))
        .unwrap();
    input
        .route(&mut context, at(PointerPhase::Up, 50.0, none))
        .unwrap();
    let parts = nana_ui_runtime::__framework::cx_assembled_slot::<crate::scrub_field::ScrubParts>(
        &context,
        field.stable_id(),
    )
    .copied()
    .unwrap();
    assert!(context.read(field, |f| f.editing).unwrap());
    assert_eq!(context.world().focused(document), Some(parts.input));
    // typing replaces the selected value
    let typed =
        |input: &mut nana_ui_runtime::HeadlessInput, context: &mut AppContext, text: &str| {
            input
                .route(
                    context,
                    InputPayload::Text(nana_ui_input::CommittedText {
                        text: text.to_owned(),
                        key: None,
                    }),
                )
                .unwrap();
        };
    typed(&mut input, &mut context, "3.5");
    let key = |name: &'static str| KeyInput {
        physical: PhysicalKey(name.into()),
        logical: LogicalKey(name.into()),
        state: KeyState::Pressed,
        repeat: false,
        modifiers: InputModifiers::empty(),
    };
    input
        .route(&mut context, InputPayload::Key(key("Enter")))
        .unwrap();
    assert_eq!(take(), ["changed 3.50"]);
    assert!(!context.read(field, |f| f.editing).unwrap());
    assert_eq!(context.world().focused(document), Some(field.stable_id()));

    // Escape reverts the typing: no change
    ScrubField::begin_edit(&mut context, field).unwrap();
    typed(&mut input, &mut context, "9");
    input
        .route(&mut context, InputPayload::Key(key("Escape")))
        .unwrap();
    assert!(take().is_empty());
    assert!(!context.read(field, |f| f.editing).unwrap());
    assert_eq!(context.read(field, |f| f.value).unwrap(), 3.5);

    // a mixed field shows a dash; a step sets every object to one value
    ScrubField::set_value_in(&mut context, field, 3.5, true).unwrap();
    relayout(&mut context);
    assert_eq!(texts(&context), ["X", "—"]);
    assert_eq!(context.world().focused(document), Some(field.stable_id()));
    input
        .route(&mut context, InputPayload::Key(key("ArrowUp")))
        .unwrap();
    assert_eq!(take(), ["changed 3.60"]);
    relayout(&mut context);
    assert_eq!(texts(&context), ["X", "3.60 px"]);
}

#[test]
fn interactive_value_bindings_skip_writes_during_live_interaction_and_quantize() {
    // RangeField: quantize on idle, skip while dragging or inline-editing.
    let mut range = RangeField::new(0.0, 0.0, 1.0, 0.25);
    fields::slider::value::write(&mut range, 0.26);
    assert_eq!(range.value, 0.25);
    range.dragging = Some(RangeDragState::new(1, 0.25));
    assert!(!range.is_idle());
    assert!(!fields::slider::value::differs(&range, &0.75));
    fields::slider::value::write(&mut range, 0.75);
    assert_eq!(range.value, 0.25);

    // ColorField: skip while HSV picker popover is open.
    let mut color = ColorField::new([0.1, 0.2, 0.3, 1.0]);
    color.opened = true;
    assert!(!color.is_idle());
    assert!(!fields::color_field::value::differs(
        &color,
        &[0.9, 0.8, 0.7, 1.0]
    ));
    fields::color_field::value::write(&mut color, [0.9, 0.8, 0.7, 1.0]);
    assert_eq!(color.value, [0.1, 0.2, 0.3, 1.0]);

    // NumberInput: an uncommitted draft stays on screen while the
    // committed number follows the application; cancelling the draft
    // shows the application's latest value.
    let mut number = NumberInput::new(10.0);
    number.state.replace_value("12.".to_owned());
    assert!(!number.is_idle());
    assert!(fields::number_input::value::differs(&number, &50.0));
    fields::number_input::value::write(&mut number, 50.0);
    assert_eq!(number.state.value, "12.");
    assert_eq!(number.value(), 50.0);
    assert!(number.revert_draft());
    assert_eq!(number.state.value, number.formatted_value());
    assert_eq!(number.value(), 50.0);

    // CurveField: skip while dragging.
    let mut curve = CurveField::new(vec![0.0, 0.5, 1.0], 0.05);
    curve.dragging = Some(crate::CurveDragState {
        pointer_id: 1,
        point: 1,
        grab_offset: 0.0,
        initial: vec![0.0, 0.5, 1.0],
    });
    assert!(!curve.is_idle());
    fields::curve::values::write(&mut curve, vec![0.0, 0.9, 1.0]);
    assert_eq!(curve.values, vec![0.0, 0.5, 1.0]);

    // Generic WhileIdle<W> and NonEmpty<W>.
    let mut idle_range = RangeField::new(0.0, 0.0, 1.0, 0.1);
    NonEmpty::<fields::slider::unit>::write(&mut idle_range, Arc::from(""));
    assert_eq!(idle_range.unit, None);
    NonEmpty::<fields::slider::unit>::write(&mut idle_range, Arc::from("%"));
    assert_eq!(idle_range.unit.as_deref(), Some("%"));
    idle_range.editing = true;
    WhileIdle::<fields::slider::disabled>::write(&mut idle_range, true);
    assert!(!idle_range.disabled);
}

#[test]
fn scrub_field_view_builder_supports_continuous_binding() {
    let mut cx = crate::tests::context();
    let doc = DocumentId::new(1).unwrap();
    let scrub_ref = node_ref();
    let is_continuous = signal(true);
    cx.mount_view_root(doc, move || {
        widget(crate::ScrubField::continuous(1.2345).precision(1))
            .continuous(move || is_continuous.get())
            .node_ref(scrub_ref)
    })
    .unwrap();
    cx.flush_reactive().unwrap();
    let id = scrub_ref.get_untracked().unwrap();
    let entity = Entity::<crate::ScrubField>::from_stable_id(id);
    assert_eq!(
        cx.read(entity, |f| (f.continuous, f.value)).unwrap(),
        (true, 1.2345)
    );

    is_continuous.set(false);
    cx.flush_reactive().unwrap();
    assert!(!cx.read(entity, |f| f.continuous).unwrap());
}
