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

/// A stage listening for both events, all over the window, that holds what
/// `inside` builds; answers with the presses and turns it heard.
fn stage(
    inside: impl FnOnce(&mut AppContext, crate::Entity<Stack>),
) -> (AppContext, HeadlessInput, Arc<Mutex<Vec<&'static str>>>) {
    let mut cx = AppContext::new();
    let doc = DocumentId::new(1).unwrap();
    let stage = cx
        .create_component(
            doc,
            Stack::column(0.0).hittable().with_layout(|layout| {
                layout.width = Some(LengthSpec::Fill);
                layout.height = Some(LengthSpec::Px(480.0));
            }),
        )
        .unwrap();
    let heard = Arc::<Mutex<Vec<&'static str>>>::default();
    let presses = Arc::clone(&heard);
    let turns = Arc::clone(&heard);
    cx.on(stage, move |_, _: &PointerPressed, _| {
        presses.lock().unwrap().push("press")
    })
    .unwrap();
    cx.on(stage, move |_, event: &WheelTurned, _| {
        turns.lock().unwrap().push("wheel");
        event.take();
    })
    .unwrap();
    inside(&mut cx, stage);
    let input = HeadlessInput::bind(&mut cx, doc);
    cx.layout_document(doc, LayoutViewport::new(640.0, 480.0))
        .unwrap();
    (cx, input, heard)
}

fn turn_at(x: f32, y: f32) -> InputPayload {
    InputPayload::Wheel(WheelInput {
        pointer_id: PointerId(1),
        x,
        y,
        delta_x: 0.0,
        delta_y: -4.0,
        unit: WheelUnit::Lines,
        modifiers: InputModifiers::empty(),
    })
}

fn down_at(x: f32, y: f32) -> InputPayload {
    InputPayload::Pointer(PointerInput::mouse(PointerPhase::Down, x, y))
}

/// What hangs over the page is not part of the node its trigger sits in: the
/// menu scrolls itself and the stage under it hears nothing.
#[test]
fn an_open_menu_keeps_its_turns_and_presses_from_the_listener_around_it() {
    let mut open = None;
    let (mut cx, mut input, heard) = stage(|cx, stage| {
        let doc = DocumentId::new(1).unwrap();
        let menu = cx
            .create_component(doc, crate::ActionMenu::new().trigger("M").open(true))
            .unwrap();
        for row in 0..28 {
            let item = cx
                .create_component(doc, crate::ActionMenuItem::new(format!("Row {row}")))
                .unwrap();
            cx.append_child(menu, item).unwrap();
        }
        cx.append_child(stage, menu).unwrap();
        open = Some(menu);
    });
    let menu = open.unwrap().stable_id();
    let surface = crate::popover::hanging_surface(cx.world(), menu).unwrap();
    let (x, y) = (surface.x + 40.0, surface.y + 40.0);
    input.route(&mut cx, turn_at(x, y)).unwrap();
    for ms in [100, 500] {
        cx.advance_animations(Duration::from_millis(ms));
    }
    let port = cx.menu_scroll_port(menu).unwrap();
    assert!(cx.world().scroll_offset(port).unwrap().y > 0.0);
    // The surface's own padding, no row of it.
    input
        .route(&mut cx, down_at(surface.x + 1.0, surface.y + 1.0))
        .unwrap();
    assert!(heard.lock().unwrap().is_empty());

    input.route(&mut cx, turn_at(600.0, 400.0)).unwrap();
    assert_eq!(*heard.lock().unwrap(), ["wheel"]);
}

/// So with the gestures: a move, a drag or a pinch on an open menu is not on
/// the listener the menu's trigger sits in.
#[test]
fn an_open_menu_keeps_its_gestures_from_the_listener_around_it() {
    use crate::{PointerDragged, PointerMoved, PointerPinched};
    let gestures = Arc::<Mutex<Vec<&'static str>>>::default();
    let mut open = None;
    let (mut cx, mut input, _) = stage(|cx, stage| {
        let doc = DocumentId::new(1).unwrap();
        let menu = cx
            .create_component(doc, crate::ActionMenu::new().trigger("M").open(true))
            .unwrap();
        let item = cx
            .create_component(doc, crate::ActionMenuItem::new("Row"))
            .unwrap();
        cx.append_child(menu, item).unwrap();
        cx.append_child(stage, menu).unwrap();
        open = Some(menu);
        let heard = Arc::clone(&gestures);
        cx.on(stage, move |_, _: &PointerMoved, _| {
            heard.lock().unwrap().push("moved")
        })
        .unwrap();
        let heard = Arc::clone(&gestures);
        cx.on(stage, move |_, _: &PointerDragged, _| {
            heard.lock().unwrap().push("dragged")
        })
        .unwrap();
        let heard = Arc::clone(&gestures);
        cx.on(stage, move |_, _: &PointerPinched, _| {
            heard.lock().unwrap().push("pinched")
        })
        .unwrap();
    });
    let surface = crate::popover::hanging_surface(cx.world(), open.unwrap().stable_id()).unwrap();
    let mut gesture = |x: f32, y: f32| {
        gestures.lock().unwrap().clear();
        for (phase, by) in [
            (PointerPhase::Move, 0.0),
            (PointerPhase::Down, 0.0),
            (PointerPhase::Move, 20.0),
            (PointerPhase::Up, 20.0),
        ] {
            let pointer = PointerInput::mouse(phase, x + by, y);
            input
                .route(&mut cx, InputPayload::Pointer(pointer))
                .unwrap();
        }
        for (phase, scale) in [(PointerPhase::Down, 1.0), (PointerPhase::Up, 2.0)] {
            let pinch = nana_ui_input::PinchInput {
                pointer_id: PointerId(1),
                phase,
                x,
                y,
                scale,
                modifiers: InputModifiers::empty(),
            };
            input.route(&mut cx, InputPayload::Pinch(pinch)).unwrap();
        }
        let mut heard = gestures.lock().unwrap().clone();
        heard.dedup();
        heard
    };
    // The surface's own padding, no row of it.
    assert_eq!(gesture(surface.x + 60.0, surface.y + 1.0), [""; 0]);
    // The first press beside the menu only closes it.
    gesture(560.0, 400.0);
    assert_eq!(gesture(560.0, 400.0), ["moved", "dragged", "pinched"]);
}

#[test]
fn a_press_with_another_job_is_not_the_listeners() {
    // One that places a caret.
    let mut field = None;
    let (mut cx, _, heard) = stage(|cx, stage| {
        let doc = DocumentId::new(1).unwrap();
        let text = cx
            .create_component(doc, crate::TextInput::new("some words"))
            .unwrap();
        cx.append_child(stage, text).unwrap();
        field = Some(text);
    });
    let bounds = cx.world().layout_box(field.unwrap().stable_id()).unwrap();
    TestInput::default()
        .dispatch_with_shaper(
            &mut cx,
            DocumentId::new(1).unwrap(),
            &Gesture::Event(down_at(bounds.x + 20.0, bounds.y + 10.0)),
            Duration::ZERO,
            Some(&mut crate::MeasureTextShaper),
        )
        .unwrap();
    assert!(heard.lock().unwrap().is_empty());

    // One that only brings the window to the front.
    let (mut cx, mut input, heard) = stage(|_, _| {});
    let waking = PointerInput {
        activation_click: true,
        ..PointerInput::mouse(PointerPhase::Down, 50.0, 50.0)
    };
    input.route(&mut cx, InputPayload::Pointer(waking)).unwrap();
    assert!(heard.lock().unwrap().is_empty());

    // One outside an open menu, which closes it.
    let mut open = None;
    let (mut cx, mut input, heard) = stage(|cx, stage| {
        let doc = DocumentId::new(1).unwrap();
        let host = cx.create_component(doc, crate::OverlayHost::new()).unwrap();
        cx.append_child(stage, host).unwrap();
        let menu = cx
            .create_component(doc, crate::AnchoredActionMenu::new(10.0, 10.0))
            .unwrap();
        let item = cx
            .create_component(doc, crate::ActionMenuItem::new("Row"))
            .unwrap();
        cx.append_child(host, menu).unwrap();
        cx.append_child(menu, item).unwrap();
        cx.activate_overlay(host, menu).unwrap();
        open = Some((host, menu));
    });
    let (_, menu) = open.unwrap();
    input.route(&mut cx, down_at(600.0, 400.0)).unwrap();
    let release = PointerInput::mouse(PointerPhase::Up, 600.0, 400.0);
    input
        .route(&mut cx, InputPayload::Pointer(release))
        .unwrap();
    assert!(cx.world().surface_closed(menu.stable_id()));
    assert!(heard.lock().unwrap().is_empty());
}

#[test]
fn a_listener_may_remove_itself_or_all_around_it() {
    for all in [false, true] {
        let mut f = Fixture::new();
        let doc = DocumentId::new(1).unwrap();
        let stage = f.cx.world().node(f.scroll).unwrap().children[0];
        let victim = if all { f.scroll } else { stage };
        let stage = crate::Entity::<Stack>::from_stable_id(stage);
        f.cx.on(stage, move |_, _: &WheelTurned, cx| {
            cx.mutations().despawn_subtree(victim);
        })
        .unwrap();
        f.input.route(&mut f.cx, turn_at(200.0, 50.0)).unwrap();
        assert!(!f.cx.world().contains(victim));
        f.cx.layout_document(doc, LayoutViewport::new(300.0, 200.0))
            .unwrap();

        let mut f = Fixture::new();
        let stage = f.cx.world().node(f.scroll).unwrap().children[0];
        let victim = if all { f.scroll } else { stage };
        let stage = crate::Entity::<Stack>::from_stable_id(stage);
        f.cx.on(stage, move |_, _: &PointerPressed, cx| {
            cx.mutations().despawn_subtree(victim);
        })
        .unwrap();
        f.input.route(&mut f.cx, down_at(200.0, 50.0)).unwrap();
        assert!(!f.cx.world().contains(victim));
    }
}
