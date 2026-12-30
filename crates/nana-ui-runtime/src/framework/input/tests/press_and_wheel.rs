//! `PointerPressed` and `WheelTurned`: a plain node hears the press as it
//! lands and the wheel before anything scrolls.

use std::sync::{Arc, Mutex};

use super::*;
use crate::view::{entity_ref, widget, with_refs};
use crate::{LayoutViewport, LengthSpec, PointerPressed, ScrollView, Stack, WheelTurned};

type Heard<E> = Arc<Mutex<Vec<(&'static str, E)>>>;

/// A stage 300 x 900 listening for both events in a 300 x 200 scroll view,
/// holding an inner listener 100 x 100 at its top and a button under that.
/// The inner one takes every turn with Control held, the stage every turn
/// with Shift.
struct Fixture {
    cx: AppContext,
    input: HeadlessInput,
    ms: u64,
    scroll: StableNodeId,
    button: StableNodeId,
    presses: Heard<PointerPressed>,
    wheels: Heard<WheelTurned>,
}

impl Fixture {
    fn new() -> Self {
        let mut cx = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        let root = cx.create_component(doc, Stack::column(0.0)).unwrap();
        let presses = Heard::<PointerPressed>::default();
        let wheels = Heard::<WheelTurned>::default();
        let listener = |name: &'static str, width: f32, height: f32| {
            let pressed = Arc::clone(&presses);
            let turned = Arc::clone(&wheels);
            widget(Stack::column(0.0).hittable().with_layout(move |layout| {
                layout.width = Some(LengthSpec::Px(width));
                layout.height = Some(LengthSpec::Px(height));
            }))
            .on(move |event: &PointerPressed| pressed.lock().unwrap().push((name, *event)))
            .on(move |event: &WheelTurned| {
                turned.lock().unwrap().push((name, event.clone()));
                if (name == "inner" && event.modifiers.control)
                    || (name == "stage" && event.modifiers.shift)
                {
                    event.take();
                }
            })
        };
        let (stage, inner) = (
            listener("stage", 300.0, 900.0),
            listener("inner", 100.0, 100.0),
        );
        let (_, (scroll, button)) = cx
            .mount_view(root.stable_id(), move || {
                let scroll = entity_ref::<ScrollView>();
                let button = entity_ref::<crate::Button>();
                let view = widget(ScrollView::new(crate::ScrollAxes::Vertical).with_layout(
                    |layout| {
                        layout.width = Some(LengthSpec::Px(300.0));
                        layout.height = Some(LengthSpec::Px(200.0));
                    },
                ))
                .entity_ref(scroll)
                .children(stage.children((inner, crate::view::button("Tap").entity_ref(button))));
                with_refs(view, (scroll, button))
            })
            .unwrap();
        let input = HeadlessInput::bind(&mut cx, doc);
        let mut fixture = Self {
            cx,
            input,
            ms: 0,
            scroll: scroll.stable_id(),
            button: button.stable_id(),
            presses,
            wheels,
        };
        fixture.layout();
        fixture
    }

    fn layout(&mut self) {
        let doc = DocumentId::new(1).unwrap();
        self.cx
            .layout_document(doc, LayoutViewport::new(300.0, 200.0))
            .unwrap();
        self.cx.rebuild_hit_test(doc);
    }

    fn route(&mut self, ms: u64, payload: InputPayload) -> bool {
        self.ms += ms;
        self.input.set_now(Duration::from_millis(self.ms));
        let handled = self.input.route(&mut self.cx, payload).unwrap().handled;
        self.layout();
        handled
    }

    fn click(&mut self, wait: u64, x: f32, y: f32) {
        let press = PointerInput::mouse(PointerPhase::Down, x, y);
        self.route(wait, InputPayload::Pointer(press));
        let release = PointerInput::mouse(PointerPhase::Up, x, y);
        self.route(10, InputPayload::Pointer(release));
    }

    /// The names that heard a press since last asked, with where and which of
    /// a run it was.
    fn pressed(&self) -> Vec<(&'static str, (f32, f32), u8)> {
        std::mem::take(&mut *self.presses.lock().unwrap())
            .into_iter()
            .map(|(name, event)| (name, (event.x, event.y), event.click_count))
            .collect()
    }

    fn wheel(&mut self, y: f32, unit: WheelUnit, modifiers: InputModifiers) -> Vec<&'static str> {
        self.route(
            10,
            InputPayload::Wheel(WheelInput {
                pointer_id: PointerId(1),
                x: 20.0,
                y,
                delta_x: 0.0,
                delta_y: -2.0,
                unit,
                modifiers,
            }),
        );
        let heard = std::mem::take(&mut *self.wheels.lock().unwrap());
        for (_, event) in &heard {
            assert_eq!((event.delta_y, event.unit), (-2.0, unit));
            assert_eq!(event.modifiers, modifiers);
        }
        heard.into_iter().map(|(name, _)| name).collect()
    }

    fn scrolled(&self) -> f32 {
        self.cx.world().scroll_offset(self.scroll).unwrap().y
    }
}

#[test]
fn a_press_reaches_the_innermost_listener_with_its_place_in_a_run() {
    let mut f = Fixture::new();
    f.click(0, 30.0, 40.0);
    f.click(100, 30.0, 40.0);
    f.click(5_000, 30.0, 40.0);
    // Beside the inner listener, in the stage alone.
    f.click(5_000, 200.0, 50.0);
    assert_eq!(
        f.pressed(),
        [
            ("inner", (30.0, 40.0), 1),
            ("inner", (30.0, 40.0), 2),
            ("inner", (30.0, 40.0), 1),
            ("stage", (200.0, 50.0), 1),
        ]
    );
}

#[test]
fn a_button_inside_a_listener_keeps_its_own_press() {
    let mut f = Fixture::new();
    let button = f.cx.world().layout_box(f.button).unwrap();
    f.click(
        0,
        button.x + button.width / 2.0,
        button.y + button.height / 2.0,
    );
    assert!(f.pressed().is_empty());
}

#[test]
fn a_secondary_press_is_not_a_press_of_the_listener() {
    let mut f = Fixture::new();
    f.route(
        10,
        InputPayload::Pointer(PointerInput {
            button: 2,
            ..PointerInput::mouse(PointerPhase::Down, 30.0, 40.0)
        }),
    );
    assert!(f.pressed().is_empty());
}

#[test]
fn a_wheel_turn_scrolls_unless_a_listener_takes_it() {
    let mut f = Fixture::new();
    let none = InputModifiers::empty();
    // Nobody takes it: both hear, innermost first, and the content scrolls.
    let heard = f.wheel(30.0, WheelUnit::Pixels, none);
    assert_eq!(heard, ["inner", "stage"]);
    let at = f.scrolled();
    assert!(at > 0.0);

    let control = InputModifiers {
        control: true,
        ..none
    };
    assert_eq!(f.wheel(30.0, WheelUnit::Lines, control), ["inner"]);
    assert_eq!(f.scrolled(), at);

    let shift = InputModifiers {
        shift: true,
        ..none
    };
    let heard = f.wheel(30.0, WheelUnit::Lines, shift);
    assert_eq!(heard, ["inner", "stage"]);
    assert_eq!(f.scrolled(), at);
}
