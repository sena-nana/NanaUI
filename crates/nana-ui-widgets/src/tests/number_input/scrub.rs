use crate::{NumberInput, ScrubDragging};
use nana_ui_input::{PointerPhase, PointerType};
use nana_ui_runtime::__framework::test_input::{Gesture, KeyFixture, PointerFixture, TestInput};
use nana_ui_runtime::{
    AppContext, DocumentId, Entity, InputModifiers, LayoutBox, MeasureTextShaper, MutationQueue,
    NumberChanged, NumberScrubbing,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ROW: f32 = 56.0;

#[derive(Default)]
struct Heard {
    changed: Vec<f64>,
    scrubbing: Vec<f64>,
    dragging: Vec<bool>,
}

struct Field {
    context: AppContext,
    document: DocumentId,
    input: Entity<NumberInput>,
    heard: Arc<Mutex<Heard>>,
    adapter: TestInput,
    shaper: MeasureTextShaper,
    at: u64,
}

impl Field {
    fn new(input: NumberInput) -> Self {
        let mut context = crate::tests::context();
        let document = DocumentId::new(1).unwrap();
        let input = context.create_component(document, input).unwrap();
        let node = input.stable_id();
        let mut layout = MutationQueue::new();
        layout.write_layout(
            node,
            LayoutBox {
                x: 0.0,
                y: 40.0,
                width: 160.0,
                height: 32.0,
            },
        );
        context.commit_mutations(layout).unwrap();
        context.take_system_work();
        context.rebuild_hit_test(document);
        let mut shaper = MeasureTextShaper;
        context.resolve_styles(&[node]).unwrap();
        context.shape_text(&[node], &mut shaper).unwrap();
        let heard = Arc::new(Mutex::new(Heard::default()));
        let log = heard.clone();
        context
            .on(input, move |_: &mut NumberInput, e: &NumberChanged, _| {
                log.lock().unwrap().changed.push(e.value);
            })
            .unwrap();
        let log = heard.clone();
        context
            .on(input, move |_: &mut NumberInput, e: &NumberScrubbing, _| {
                log.lock().unwrap().scrubbing.push(e.value);
            })
            .unwrap();
        let log = heard.clone();
        context
            .on(input, move |_: &mut NumberInput, e: &ScrubDragging, _| {
                log.lock().unwrap().dragging.push(e.dragging);
            })
            .unwrap();
        Self {
            context,
            document,
            input,
            heard,
            adapter: TestInput::default(),
            shaper,
            at: 100,
        }
    }

    fn send(&mut self, gesture: Gesture) {
        self.at += 10;
        self.adapter
            .dispatch_with_shaper(
                &mut self.context,
                self.document,
                &gesture,
                Duration::from_millis(self.at),
                Some(&mut self.shaper),
            )
            .unwrap();
    }

    fn down(&mut self, x: f32) {
        self.send(pointer(PointerPhase::Down, x, InputModifiers::default()));
    }

    fn to(&mut self, x: f32) {
        self.move_with(x, InputModifiers::default());
    }

    fn move_with(&mut self, x: f32, modifiers: InputModifiers) {
        self.send(pointer(PointerPhase::Move, x, modifiers));
    }

    fn up(&mut self, x: f32) {
        self.send(pointer(PointerPhase::Up, x, InputModifiers::default()));
    }

    fn drag(&mut self, from: f32, to: f32) {
        self.down(from);
        self.to(to);
        self.up(to);
    }

    fn value(&self) -> f64 {
        self.context.read(self.input, NumberInput::value).unwrap()
    }

    fn text(&self) -> String {
        self.context
            .world()
            .text_input(self.input.stable_id())
            .unwrap()
            .value
            .to_owned()
    }

    fn focused(&self) -> bool {
        self.context.world().focused(self.document) == Some(self.input.stable_id())
    }

    fn heard(&self) -> std::sync::MutexGuard<'_, Heard> {
        self.heard.lock().unwrap()
    }
}

fn pointer(phase: PointerPhase, x: f32, modifiers: InputModifiers) -> Gesture {
    Gesture::from(PointerFixture {
        phase,
        pointer_id: 7,
        pointer_type: PointerType::Mouse,
        x,
        y: ROW,
        screen_x: x,
        screen_y: ROW,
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
    })
}

fn escape() -> Gesture {
    Gesture::from(KeyFixture {
        pressed: true,
        key: "Escape".into(),
        text: None,
        code: "Escape".into(),
        repeat: false,
        modifiers: InputModifiers::default(),
    })
}

#[test]
fn a_drag_across_an_unfocused_field_previews_and_commits_once() {
    let mut f = Field::new(NumberInput::new(10.0).range(0.0, 1000.0));
    f.down(12.0);
    f.to(13.0);
    assert_eq!(f.value(), 10.0, "within the slop a press is still a click");
    f.to(42.0);
    assert_eq!(
        f.value(),
        40.0,
        "one step per pixel, measured from the press"
    );
    assert_eq!(f.text(), "40");
    assert!(f.context.read(f.input, NumberInput::scrubbing).unwrap());
    f.to(52.0);
    f.up(52.0);
    assert_eq!(f.value(), 50.0);
    assert!(!f.focused(), "a drag leaves the focus where it was");
    let heard = f.heard();
    assert_eq!(heard.scrubbing, [40.0, 50.0]);
    assert_eq!(heard.changed, [50.0], "one commit for the whole drag");
    assert_eq!(heard.dragging, [true, false]);
}

#[test]
fn a_press_that_does_not_move_focuses_and_selects_all() {
    let mut f = Field::new(NumberInput::new(42.0).range(0.0, 100.0));
    f.down(12.0);
    assert!(!f.focused(), "the press waits to see whether it drags");
    f.up(12.0);
    assert!(f.focused());
    let state = f.context.world().text_input(f.input.stable_id()).unwrap();
    let (anchor, focus) = (state.selection.anchor, state.selection.focus);
    assert_eq!((anchor.min(focus), anchor.max(focus)), (0, 2));
    assert!(f.heard().changed.is_empty());
    assert!(f.heard().dragging.is_empty());
}

#[test]
fn shift_drags_coarser_and_ctrl_finer() {
    let mut f = Field::new(NumberInput::new(10.0).range(0.0, 1000.0));
    f.down(12.0);
    let shift = InputModifiers {
        shift: true,
        ..InputModifiers::default()
    };
    f.move_with(22.0, shift);
    assert_eq!(f.value(), 110.0);
    let control = InputModifiers {
        control: true,
        ..InputModifiers::default()
    };
    f.move_with(32.0, control);
    assert_eq!(
        f.value(),
        111.0,
        "a key pressed mid-drag changes the rate, not the value"
    );
    f.up(32.0);
    assert_eq!(f.heard().changed, [111.0]);
}

#[test]
fn a_short_range_is_dragged_over_its_span_of_pixels() {
    let mut f = Field::new(NumberInput::new(1.0).range(1.0, 10.0));
    f.down(5.0);
    f.to(65.0);
    assert_eq!(f.value(), 5.0, "60 px of 150 across 1–10");
    f.to(155.0);
    assert_eq!(f.value(), 10.0);
    f.to(400.0);
    assert_eq!(f.value(), 10.0, "held at the bound");
    f.to(390.0);
    assert_eq!(
        f.value(),
        9.0,
        "the bound holds the drag, so it turns back at once"
    );
    f.up(390.0);
}

#[test]
fn a_continuous_field_drags_on_its_step_grid() {
    let mut f = Field::new(NumberInput::continuous(1.0).range(0.5, 3.0).step(0.05));
    f.down(12.0);
    f.to(22.0);
    assert_eq!(f.value(), 1.15);
    f.up(22.0);
    assert_eq!(f.heard().changed, [1.15]);
}

#[test]
#[ignore = "suspected regression: since 1c2a7bc91 nothing calls NumberInput::cancel_scrub_on_escape"]
fn escape_puts_a_drag_back_without_a_commit() {
    let mut f = Field::new(NumberInput::new(10.0).range(0.0, 1000.0));
    f.down(12.0);
    f.to(42.0);
    assert_eq!(f.value(), 40.0);
    f.send(escape());
    assert_eq!(f.value(), 10.0);
    assert_eq!(f.text(), "10");
    f.to(80.0);
    f.up(80.0);
    assert_eq!(
        f.value(),
        10.0,
        "the cancelled drag no longer follows the pointer"
    );
    assert!(!f.focused(), "nor does its release count as a click");
    let heard = f.heard();
    assert_eq!(heard.scrubbing, [40.0, 10.0]);
    assert!(heard.changed.is_empty());
    assert_eq!(heard.dragging, [true, false]);
}

#[test]
fn a_focused_field_selects_across_its_text_and_drags_from_its_unit() {
    let mut f = Field::new(NumberInput::new(10.0).range(0.0, 1000.0).unit("px"));
    f.down(12.0);
    f.up(12.0);
    assert!(f.focused());
    f.drag(6.0, 40.0);
    assert_eq!(
        f.value(),
        10.0,
        "a drag across the text of a focused field selects"
    );
    assert!(f.heard().dragging.is_empty());
    let unit = nana_ui_runtime::__framework::world_text_input_geometry(
        f.context.world(),
        f.input.stable_id(),
    )
    .and_then(|g| g.suffix.map(|s| s.text.bounds))
    .expect("unit geometry");
    let on_unit = unit.x + unit.width / 2.0;
    f.drag(on_unit, on_unit + 20.0);
    assert_eq!(f.value(), 30.0);
    assert!(f.focused());
    assert_eq!(f.heard().changed, [30.0]);
}

#[test]
fn disabled_read_only_and_opted_out_fields_do_not_drag() {
    for input in [
        NumberInput::new(10.0).range(0.0, 100.0).disabled(true),
        NumberInput::new(10.0).range(0.0, 100.0).read_only(true),
        NumberInput::new(10.0).range(0.0, 100.0).scrub(false),
    ] {
        let mut f = Field::new(input);
        f.drag(12.0, 60.0);
        assert_eq!(f.value(), 10.0);
        assert!(f.heard().scrubbing.is_empty());
    }
}

#[test]
fn an_application_value_waits_for_the_drag_to_end() {
    let mut input = NumberInput::new(5.0).range(0.0, 1000.0);
    input.hold_scrub(0.0);
    input.drag_scrub(10.0, 1.0);
    assert_eq!(input.value(), 15.0);
    assert!(!input.assign(5.0), "the drag owns what the field shows");
    assert_eq!(input.value(), 15.0);
    assert!(matches!(
        input.end_scrub(),
        Some(crate::ScrubEnd::Moved {
            start: 5.0,
            value: 15.0
        })
    ));
    assert!(input.assign(20.0));
    assert_eq!(input.value(), 20.0);
}

#[test]
fn the_rate_follows_the_step_unless_the_range_is_short() {
    assert_eq!(NumberInput::new(0.0).range(0.0, 5000.0).scrub_rate(), 1.0);
    assert_eq!(NumberInput::new(0.0).scrub_rate(), 1.0);
    assert!((NumberInput::new(1.0).range(1.0, 10.0).scrub_rate() - 0.06).abs() < 1e-12);
    assert_eq!(
        NumberInput::new(0.0)
            .range(0.0, 10.0)
            .drag_rate(2.0)
            .scrub_rate(),
        2.0
    );
}
