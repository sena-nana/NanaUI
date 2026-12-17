//! A tooltip stays out of the way of the pointer and the keyboard: it never
//! takes the hover from its own target, the trigger of an open surface shows
//! none, and Escape reaches what is under it.

use super::*;
use crate::Icons;
use crate::view::{StyledComponent, button, entity_ref, row, widget, with_refs};
use crate::{
    Entity, IconButton, LayoutBox, LayoutViewport, LengthSpec, MeasureTextShaper, Popover, Stack,
};
use nana_ui_core::{TooltipConfig, TooltipPlacement};

/// An icon button whose tip shows `delay_ms` after the pointer arrives.
fn tipped(label: &str, placement: TooltipPlacement, delay_ms: u64) -> IconButton {
    IconButton::new(Icons::About, label).tooltip(
        format!("{label}: a tip wide enough to need room"),
        TooltipConfig {
            placement,
            delay_ms,
            ..TooltipConfig::default()
        },
    )
}

fn spacer(width: f32) -> crate::view::El<Stack> {
    widget(Stack::row(0.0).with_layout(move |layout| {
        layout.width = Some(LengthSpec::Px(width));
        layout.height = Some(LengthSpec::Px(16.0));
    }))
}

struct Fixture {
    cx: AppContext,
    input: TestInput,
    doc: DocumentId,
    viewport: LayoutViewport,
    /// The button whose tip the test watches.
    button: Entity<IconButton>,
    popover: Option<Entity<Popover>>,
}

impl Fixture {
    /// A bar the height of a toolbar window, its one button in the top-right
    /// corner: no room for the tip above the button or below it, room for it
    /// beside the button.
    fn toolbar(placement: TooltipPlacement) -> Self {
        let mut cx = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        let root = cx.create_component(doc, Stack::column(0.0)).unwrap();
        let (_, button) = cx
            .mount_view(root.stable_id(), || {
                let button = entity_ref::<IconButton>();
                let view = row().children((
                    spacer(564.0),
                    widget(tipped("Pin", placement, 0)).entity_ref(button),
                ));
                with_refs(view, button)
            })
            .unwrap();
        let mut fixture = Self {
            cx,
            input: TestInput::default(),
            doc,
            viewport: LayoutViewport::new(600.0, 40.0),
            button,
            popover: None,
        };
        fixture.layout();
        fixture
    }

    /// A popover whose trigger is drawn by a tipped icon button, next to a
    /// second tipped button that opens nothing. `button` is the trigger's
    /// when `watch_trigger`, the other one otherwise.
    fn with_popover(watch_trigger: bool, delay_ms: u64) -> Self {
        let mut cx = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        let root = cx.create_component(doc, Stack::column(0.0)).unwrap();
        let (_, (popover, face, other)) = cx
            .mount_view(root.stable_id(), || {
                let popover = entity_ref::<Popover>();
                let face = entity_ref::<IconButton>();
                let other = entity_ref::<IconButton>();
                let view = row().gap(24.0).children((
                    widget(Popover::new().trigger("Layers").bare_trigger(true))
                        .entity_ref(popover)
                        .trigger(
                            widget(tipped("Layers", TooltipPlacement::FollowCursor, delay_ms))
                                .entity_ref(face),
                        )
                        .children(button("Add a layer")),
                    widget(tipped("Help", TooltipPlacement::FollowCursor, delay_ms))
                        .entity_ref(other),
                ));
                with_refs(view, (popover, face, other))
            })
            .unwrap();
        let mut fixture = Self {
            cx,
            input: TestInput::default(),
            doc,
            viewport: LayoutViewport::new(800.0, 600.0),
            button: if watch_trigger { face } else { other },
            popover: Some(popover),
        };
        fixture.layout();
        fixture
    }

    fn layout(&mut self) {
        self.cx.layout_document(self.doc, self.viewport).unwrap();
        self.cx
            .shape_text_for_layout(self.doc, &mut MeasureTextShaper)
            .unwrap();
        self.cx.layout_document(self.doc, self.viewport).unwrap();
        self.cx.rebuild_hit_test(self.doc);
    }

    fn tip(&self) -> StableNodeId {
        self.cx
            .component_tooltip(self.button)
            .unwrap()
            .expect("the button has a tip")
            .stable_id()
    }

    fn tip_shown(&self) -> bool {
        let tip = self.tip();
        self.cx
            .world()
            .overlay_host(self.button.stable_id())
            .is_some_and(|state| state.active == Some(tip))
    }

    fn bounds(&self, id: StableNodeId) -> LayoutBox {
        self.cx.world().layout_box(id).unwrap()
    }

    fn center(&self, id: StableNodeId) -> (f32, f32) {
        let b = self.bounds(id);
        (b.x + b.width / 2.0, b.y + b.height / 2.0)
    }

    fn hovered(&self) -> Option<StableNodeId> {
        self.cx.world().pointer_hover(self.doc, 1)
    }

    fn move_to(&mut self, (x, y): (f32, f32), ms: u64) {
        self.input
            .dispatch_at(
                &mut self.cx,
                self.doc,
                &pointer_fixture! {
                    phase: PointerPhase::Move,
                    pointer_id: 1,
                    pointer_type: PointerType::Mouse,
                    x,
                    y,
                    screen_x: x,
                    screen_y: y,
                    button: 0,
                    buttons: 0,
                    pressure: 0.0,
                    tangential_pressure: 0.0,
                    tilt_x: 0,
                    tilt_y: 0,
                    twist: 0,
                    is_primary: true,
                    activation_click: false,
                    modifiers: Default::default(),
                },
                Duration::from_millis(ms),
            )
            .unwrap();
        self.layout();
    }

    fn escape(&mut self) -> InputDisposition {
        let disposition = self
            .input
            .dispatch(
                &mut self.cx,
                self.doc,
                &key_fixture! {
                    pressed: true,
                    key: "Escape".into(),
                    code: "Escape".into(),
                    text: None,
                    repeat: false,
                    modifiers: InputModifiers::default(),
                },
            )
            .unwrap();
        self.layout();
        disposition
    }

    fn set_open(&mut self, open: bool) {
        let popover = self.popover.expect("a fixture with a popover");
        self.cx
            .update_component(popover, |popover, _| popover.open = open)
            .unwrap();
        self.layout();
    }

    fn popover_open(&self) -> bool {
        let popover = self.popover.expect("a fixture with a popover");
        self.cx.read(popover, |popover| popover.open).unwrap()
    }
}

fn holds(bounds: LayoutBox, (x, y): (f32, f32)) -> bool {
    x >= bounds.x && x <= bounds.x + bounds.width && y >= bounds.y && y <= bounds.y + bounds.height
}

/// A window too short for the tip above or below its button clamps the tip
/// over the button. The pointer on the button is then on the tip as well:
/// were the tip to take the hit, the hover would leave the button, the tip
/// would close, the button would be hovered again and the tip reopen, on
/// every move.
#[test]
fn a_tip_clamped_over_its_button_leaves_the_hover_with_the_button() {
    let mut f = Fixture::toolbar(TooltipPlacement::Top);
    let button = f.button.stable_id();
    let on_button = f.center(button);
    f.move_to(on_button, 0);
    assert_eq!(f.hovered(), Some(button));
    assert!(f.tip_shown());
    let tip = f.bounds(f.tip());
    assert!(
        holds(tip, on_button),
        "the fixture leaves no room: the tip {tip:?} lies over the pointer {on_button:?}"
    );

    for (step, ms) in [(1.0, 16), (-1.0, 32), (2.0, 48)] {
        f.move_to((on_button.0 + step, on_button.1), ms);
        assert_eq!(
            f.hovered(),
            Some(button),
            "the tip must not take the pointer from its button"
        );
        assert!(f.tip_shown(), "and so it stays up as the pointer moves");
    }
    assert_ne!(
        f.cx.pointer_target(f.doc, tip.x + 2.0, tip.y + 2.0),
        Some(f.tip()),
        "no point of a tip takes a hit"
    );
}

/// The default tip follows the pointer. With no room above or below, it
/// stands beside the pointer instead of on it.
#[test]
fn a_following_tip_with_no_room_above_or_below_stands_beside_the_pointer() {
    let mut f = Fixture::toolbar(TooltipPlacement::FollowCursor);
    let button = f.button.stable_id();
    let on_button = f.center(button);
    f.move_to(on_button, 0);
    assert!(f.tip_shown());
    let tip = f.bounds(f.tip());
    assert!(
        !holds(tip, on_button),
        "the tip {tip:?} must not cover the pointer {on_button:?}"
    );
    assert!(
        tip.x >= TooltipConfig::default().viewport_padding - 0.01
            && tip.x + tip.width <= f.viewport.width + 0.01,
        "and it stays in the window: {tip:?}"
    );

    f.move_to((on_button.0 + 1.0, on_button.1 + 1.0), 16);
    assert_eq!(f.hovered(), Some(button));
    assert!(f.tip_shown());
    let pointer = (on_button.0 + 1.0, on_button.1 + 1.0);
    assert!(!holds(f.bounds(f.tip()), pointer));
}

/// The trigger's tip names the surface. Once the surface is open the tip
/// leaves, and hovering the trigger again does not bring it back until the
/// surface has closed.
#[test]
fn the_trigger_of_an_open_popover_shows_no_tip() {
    let mut f = Fixture::with_popover(true, 0);
    let face = f.button.stable_id();
    let on_face = f.center(face);
    let away = (400.0, 300.0);
    f.move_to(on_face, 0);
    assert!(f.tip_shown(), "closed, the trigger tips as any button does");

    // The application opens the surface, as an `Activate` handler would.
    f.set_open(true);
    assert!(f.popover_open());
    assert!(!f.tip_shown(), "the tip leaves when the surface opens");

    f.move_to(away, 16);
    f.move_to(on_face, 32);
    assert!(f.popover_open(), "moving the pointer closes nothing");
    assert!(!f.tip_shown(), "and the tip stays away while it is open");

    f.set_open(false);
    f.move_to(away, 48);
    f.move_to(on_face, 64);
    assert!(f.tip_shown(), "closed again, the trigger tips again");
}

/// A tip still waiting out its delay when the surface opens never shows.
#[test]
fn a_tip_waiting_out_its_delay_is_dropped_when_the_surface_opens() {
    let mut f = Fixture::with_popover(true, 300);
    let on_face = f.center(f.button.stable_id());
    f.move_to(on_face, 0);
    assert!(!f.tip_shown());
    f.set_open(true);
    f.cx.advance_animations(Duration::from_millis(400));
    f.layout();
    assert!(!f.tip_shown());
}

/// An item of the open surface is not its trigger: it tips as usual.
#[test]
fn a_button_beside_an_open_popover_still_tips() {
    let mut f = Fixture::with_popover(false, 0);
    f.set_open(true);
    let on_other = f.center(f.button.stable_id());
    f.move_to(on_other, 0);
    assert!(f.tip_shown());
}

/// A tip is the topmost overlay while it shows. Escape was not pressed for
/// it: the tip leaves and the same press closes the popover underneath.
#[test]
fn escape_closes_the_popover_under_a_tip_in_one_press() {
    let mut f = Fixture::with_popover(false, 0);
    f.set_open(true);
    let on_other = f.center(f.button.stable_id());
    f.move_to(on_other, 0);
    assert!(f.tip_shown() && f.popover_open());

    let disposition = f.escape();
    assert!(!f.popover_open(), "one press closes the popover");
    assert!(!f.tip_shown(), "and the tip leaves with it");
    assert!(disposition.handled && disposition.prevent_default);
}

/// With nothing under it, a tip that only followed the pointer leaves on
/// Escape and lets the key go on to the application.
#[test]
fn escape_hides_a_hover_tip_without_keeping_the_key() {
    let mut f = Fixture::with_popover(false, 0);
    let on_other = f.center(f.button.stable_id());
    f.move_to(on_other, 0);
    assert!(f.tip_shown());

    let disposition = f.escape();
    assert!(!f.tip_shown());
    assert!(
        !disposition.prevent_default,
        "the key is still the application's: {disposition:?}"
    );
}

impl Fixture {
    /// Writes the layout style of the row the button sits in, as a host does
    /// to the window it closes.
    fn restyle_row(&mut self, edit: impl FnOnce(&mut nana_ui_core::LayoutStyle)) {
        let row = self.cx.world().parent_id(self.button.stable_id()).unwrap();
        self.cx
            .update_component(Entity::<Stack>::from_stable_id(row), |row, _| {
                edit(row.node_style_mut().layout_mut());
            })
            .unwrap();
        // The frame resolves inherited inertness before it places the hits.
        let work = self.cx.world_mut().take_system_work();
        self.cx.world_mut().resolve_styles(&work.style).unwrap();
        self.layout();
    }
}

/// A window closed by its own button goes inert under the pointer and is
/// shown again later. Going inert takes the hover from the button with no
/// pointer event to say so, and the tip goes with it: left open, it would
/// show with the window's next opening, and no pointer would be there to
/// leave it.
#[test]
fn a_tip_leaves_with_the_hover_its_button_loses_to_an_inert_window() {
    let mut fixture = Fixture::toolbar(TooltipPlacement::FollowCursor);
    fixture.move_to(fixture.center(fixture.button.stable_id()), 10);
    assert!(fixture.tip_shown());

    fixture.restyle_row(|layout| layout.inert = true);
    assert_eq!(fixture.hovered(), None);
    assert!(!fixture.tip_shown(), "the tip leaves with the hover");

    fixture.restyle_row(|layout| layout.hidden = true);
    fixture.move_to((1.0, 1.0), 20);
    fixture.restyle_row(|layout| {
        layout.hidden = false;
        layout.inert = false;
    });
    fixture.cx.advance_animations(Duration::from_secs(1));
    assert!(!fixture.tip_shown(), "the window opens without the tip");

    // The button tips again once it is hovered again.
    fixture.move_to(fixture.center(fixture.button.stable_id()), 1100);
    assert!(fixture.tip_shown());
}

/// The same for a tip still waiting out its delay: it has nothing to open
/// for once the hover is gone.
#[test]
fn a_waiting_tip_is_dropped_with_the_hover_its_button_loses() {
    let mut fixture = Fixture::with_popover(false, 500);
    fixture.move_to(fixture.center(fixture.button.stable_id()), 10);
    fixture.restyle_row(|layout| layout.inert = true);
    fixture.cx.advance_animations(Duration::from_secs(1));
    assert!(!fixture.tip_shown());
}
