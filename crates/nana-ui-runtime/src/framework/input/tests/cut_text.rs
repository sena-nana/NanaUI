//! A control that cuts its text short tells the whole of it in a tooltip,
//! whether it takes the pointer or not, and changes nothing else about who
//! the pointer is with. One that cannot be used tells why in the same way
//! (`El::disabled_reason`).

use std::sync::Arc;

use super::*;
use crate::view::{column, widget};
use crate::world::product_frame::{bundled_face_shaper, product_frame};
use crate::{
    ActionMenu, Button, Entity, IconButton, LayoutViewport, LengthSpec, ListItem,
    NanaTextEngineShaper, ScrollAxes, ScrollView, StableNodeId, Stack, Text, Tooltip,
};
use nana_ui_core::TooltipConfig;

const LONG: &str = "Everything the bottom bar shows while it is folded away";
const NOTE: &str = "Kept for the rows that name a whole group of settings";
const DETAIL: &str = "Only where the display can show more than sixty frames a second";

struct Page {
    cx: AppContext,
    input: TestInput,
    doc: DocumentId,
    shaper: NanaTextEngineShaper,
    scroll: StableNodeId,
    base: StableNodeId,
    ms: u64,
}

impl Page {
    /// `rows` in a scrolling list 200 wide, one below the other.
    fn of(rows: Vec<ListItem>) -> Self {
        Self::with(move || {
            column().children(
                rows.iter()
                    .enumerate()
                    .map(|(at, row)| widget(row.clone()).key(format!("row{at}")))
                    .collect::<Vec<_>>(),
            )
        })
    }

    fn with<V: crate::view::IntoView + 'static>(view: impl FnMut() -> V + Send + 'static) -> Self {
        let mut cx = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        let mut scroll = ScrollView::new(ScrollAxes::Vertical);
        let layout = scroll.style.layout_mut();
        layout.width = Some(LengthSpec::Px(200.0));
        layout.height = Some(LengthSpec::Px(300.0));
        let scroll = cx.create_component(doc, scroll).unwrap().stable_id();
        let view = cx.mount_view(scroll, view).unwrap();
        let mut page = Self {
            cx,
            input: TestInput::default(),
            doc,
            shaper: bundled_face_shaper(),
            scroll,
            base: view.roots()[0],
            ms: 0,
        };
        page.frame();
        page
    }

    fn frame(&mut self) {
        let viewport = LayoutViewport::new(800.0, 600.0);
        product_frame(&mut self.cx, self.doc, viewport, &mut self.shaper);
        self.cx.rebuild_hit_test(self.doc);
    }

    fn row(&self, at: usize) -> Entity<ListItem> {
        Entity::from_stable_id(self.node(&format!("row{at}")))
    }

    fn node(&self, path: &str) -> StableNodeId {
        self.cx.resolve_assembly_path(self.base, path).unwrap()
    }

    fn center(&self, id: StableNodeId) -> (f32, f32) {
        let b = self.cx.world().layout_box(id).unwrap();
        (b.x + b.width / 2.0, b.y + b.height / 2.0)
    }

    fn pointer(&mut self, kind: PointerType, phase: PointerPhase, (x, y): (f32, f32)) {
        self.ms += 1;
        self.input
            .dispatch_at(
                &mut self.cx,
                self.doc,
                &pointer_fixture! {
                    phase,
                    pointer_id: 1,
                    pointer_type: kind,
                    x,
                    y,
                    screen_x: x,
                    screen_y: y,
                    button: 0,
                    buttons: u16::from(kind == PointerType::Touch),
                    pressure: 0.0,
                    tangential_pressure: 0.0,
                    tilt_x: 0,
                    tilt_y: 0,
                    twist: 0,
                    is_primary: true,
                    activation_click: false,
                    modifiers: Default::default(),
                },
                Duration::from_millis(self.ms),
            )
            .unwrap();
        self.frame();
    }

    fn move_to(&mut self, at: (f32, f32)) {
        self.pointer(PointerType::Mouse, PointerPhase::Move, at);
    }

    fn hover(&mut self, id: StableNodeId) {
        self.move_to(self.center(id));
    }

    fn key(&mut self, key: &str) -> InputDisposition {
        self.ms += 1;
        let disposition = self
            .input
            .dispatch_at(
                &mut self.cx,
                self.doc,
                &key_fixture! {
                    pressed: true,
                    key: key.into(),
                    code: key.into(),
                    text: None,
                    repeat: false,
                    modifiers: InputModifiers::default(),
                },
                Duration::from_millis(self.ms),
            )
            .unwrap();
        self.frame();
        disposition
    }

    /// Wait out any delay.
    fn wait(&mut self) {
        self.ms += 1000;
        self.cx.advance_animations(Duration::from_millis(self.ms));
        self.frame();
    }

    /// The one tooltip that shows, and what it says.
    fn told(&self) -> Option<String> {
        let table = self.cx.component_lifecycle.tooltips()?;
        let mut open = table.tooltips.values().filter(|tooltip| tooltip.open);
        let tip = open.next()?.overlay;
        assert!(open.next().is_none(), "one tooltip at a time");
        assert!(self.cx.world().is_overlay_reachable(tip));
        self.cx
            .read(Entity::<Tooltip>::from_stable_id(tip), |tip| {
                Some(tip.label.to_string())
            })
            .unwrap()
    }

    fn hover_told(&mut self, id: StableNodeId) -> Option<String> {
        self.hover(id);
        self.wait();
        self.told()
    }

    fn nodes(&self) -> usize {
        self.cx.world().len()
    }

    fn lookups(&self) -> u64 {
        self.cx.world().hit_test_queries()
    }
}

#[test]
fn a_row_tells_the_text_it_cut_short_and_nothing_when_all_fits() {
    let mut page = Page::of(vec![
        ListItem::new(LONG),
        ListItem::new("Short").detail("On"),
    ]);
    let nodes = page.nodes();
    let cut = page.row(0).stable_id();
    page.hover(cut);
    assert_eq!(page.told(), None, "it waits out its delay");
    assert_eq!(page.nodes(), nodes, "and crossing the row makes nothing");
    page.wait();
    assert_eq!(page.told().as_deref(), Some(LONG));

    let whole = page.row(1).stable_id();
    assert_eq!(page.hover_told(whole), None);
    assert_eq!(page.nodes(), nodes, "the tooltip left with the pointer");
}

#[test]
fn the_applications_tip_comes_first_and_only_what_it_leaves_out_follows() {
    let config = TooltipConfig::default();
    let mut page = Page::of(vec![
        ListItem::new(LONG).tooltip("Folds the bar", config),
        ListItem::new(LONG).tooltip(format!("{LONG}: folds the bar"), config),
        ListItem::new("Short").tooltip("Folds the bar", config),
        ListItem::new(LONG).note(NOTE).detail(DETAIL),
    ]);
    for (at, told) in [
        format!("Folds the bar\n{LONG}"),
        format!("{LONG}: folds the bar"),
        "Folds the bar".to_owned(),
        // The note has no room at all and is told with what is cut short.
        format!("{LONG}\n{DETAIL}\n{NOTE}"),
    ]
    .into_iter()
    .enumerate()
    {
        let row = page.row(at).stable_id();
        assert_eq!(page.hover_told(row), Some(told), "row {at}");
    }
}

/// Texts the row holds as children of its own (after `after_label`) are told
/// as its painted ones are.
#[test]
fn text_inside_the_row_is_told_too() {
    let mut page = Page::with(|| {
        column().children(
            widget(ListItem::new(LONG).disabled(true))
                .after_label(widget(Text::new("New")).key("mark"))
                .key("row0"),
        )
    });
    let row = page.row(0).stable_id();
    assert_eq!(page.hover_told(row).as_deref(), Some(LONG));
}

#[test]
fn a_disabled_row_tells_its_text_and_leaves_the_pointer_to_what_is_under_it() {
    for row in [
        ListItem::new(LONG)
            .disabled(true)
            .tooltip("Not now", TooltipConfig::default()),
        ListItem::new(LONG).read_only(true),
    ] {
        let mut page = Page::of(vec![row]);
        let (row, scroll) = (page.row(0).stable_id(), page.scroll);
        let at = page.center(row);
        assert_eq!(page.hover_told(row).as_deref(), Some(LONG));
        let world = page.cx.world();
        assert_eq!(world.hit_test(page.doc, at.0, at.1), Some(scroll));
        assert_eq!(world.hit_test_candidates(page.doc, at.0, at.1), [scroll]);
        assert_eq!(world.pointer_hover(page.doc, 1), Some(scroll));

        page.pointer(PointerType::Mouse, PointerPhase::Down, at);
        assert_ne!(page.cx.world().pointer_press(page.doc, 1), Some(row));
        page.pointer(PointerType::Mouse, PointerPhase::Up, at);

        page.move_to((500.0, 500.0));
        assert_eq!(page.told(), None, "gone with the pointer");
    }
}

#[test]
fn a_disabled_button_tells_its_label() {
    let mut narrow = Button::new(LONG).disabled(true);
    narrow.style.layout_mut().width = Some(LengthSpec::Px(120.0));
    let mut page = Page::with(move || column().children(widget(narrow.clone()).key("button")));
    let node = page.node("button");
    assert_eq!(page.hover_told(node).as_deref(), Some(LONG));

    // One as wide as its label shows all of it.
    let mut page =
        Page::with(|| crate::view::row().children(widget(Button::new("Reset all")).key("button")));
    let node = page.node("button");
    assert_eq!(page.hover_told(node), None);
}

/// A second lookup is made for a screen that has something to tell, and for
/// no other: a screen of disabled rows that fit is looked up once a move.
#[test]
fn a_move_is_looked_up_twice_only_where_disabled_text_is_cut() {
    for (rows, lookups) in [
        (
            vec![ListItem::new(LONG), ListItem::new("Fits").disabled(true)],
            1,
        ),
        (
            vec![ListItem::new("Fits"), ListItem::new(LONG).disabled(true)],
            2,
        ),
    ] {
        let mut page = Page::of(rows);
        page.move_to((20.0, 10.0));
        let before = page.lookups();
        page.move_to((30.0, 10.0));
        assert_eq!(page.lookups() - before, lookups);
    }
}

#[test]
fn a_finger_asks_for_no_cut_text() {
    let mut page = Page::of(vec![
        ListItem::new(LONG),
        ListItem::new(LONG).disabled(true),
    ]);
    for at in 0..2 {
        let on = page.center(page.row(at).stable_id());
        page.pointer(PointerType::Touch, PointerPhase::Down, on);
        page.wait();
        assert_eq!(page.told(), None, "row {at}");
        page.pointer(PointerType::Touch, PointerPhase::Up, on);
    }
}

#[test]
fn the_keyboard_focus_tells_cut_text_beside_the_row() {
    let mut page = Page::of(vec![
        ListItem::new("Short").tooltip("Its own", TooltipConfig::default()),
        ListItem::new("Also short"),
        ListItem::new(LONG),
        ListItem::new(LONG).disabled(true),
    ]);
    let mut told = Vec::new();
    for _ in 0..3 {
        page.key("Tab");
        page.wait();
        told.push(page.told());
    }
    assert_eq!(told, [None, None, Some(LONG.to_owned())]);
    let row = page.cx.world().layout_box(page.row(2).stable_id()).unwrap();
    let table = page.cx.component_lifecycle.tooltips().unwrap();
    let tip = table.tooltips[&page.row(2).stable_id()].overlay;
    let tip = page.cx.world().layout_box(tip).unwrap();
    assert!(
        tip.y + tip.height <= row.y || tip.y >= row.y + row.height,
        "{tip:?} stands off {row:?}"
    );

    page.key("Escape");
    assert_eq!(page.told(), None);
    page.wait();
    assert_eq!(page.told(), None, "put away until the focus comes back");

    // The disabled row takes no focus: its whole text is its name.
    page.key("Tab");
    page.wait();
    assert_eq!(page.told(), None);
    let name = page.cx.world().accessibility(page.row(3).stable_id());
    assert_eq!(name.unwrap().label.as_deref(), Some(LONG));
}

#[test]
fn the_pointers_tip_takes_over_from_the_focuss() {
    let mut page = Page::of(vec![
        ListItem::new(LONG),
        ListItem::new(NOTE).disabled(true),
    ]);
    page.key("Tab");
    page.wait();
    assert_eq!(page.told().as_deref(), Some(LONG));
    let disabled = page.row(1).stable_id();
    assert_eq!(page.hover_told(disabled).as_deref(), Some(NOTE));
}

#[test]
fn an_open_tip_follows_its_text() {
    let mut page = Page::of(vec![ListItem::new(LONG).disabled(true)]);
    let row = page.row(0);
    page.hover_told(row.stable_id());
    page.cx
        .update_component(row, |row, _| row.label = NOTE.into())
        .unwrap();
    page.frame();
    assert_eq!(page.told().as_deref(), Some(NOTE));
    page.cx
        .update_component(row, |row, _| row.label = "Fits".into())
        .unwrap();
    page.frame();
    assert_eq!(page.told(), None, "nothing is cut any more");
}

const WHY: &str = "Kept as it came";

/// A card saying why its controls cannot be used: one that is disabled, one
/// that is not, and a caption.
fn locked_card(why: impl crate::view::IntoProp<Arc<str>>) -> impl crate::view::IntoView {
    column()
        .children((
            widget(Button::new("Reset").disabled(true)).key("off"),
            widget(Button::new("Play")).key("on"),
            widget(Text::new("Made elsewhere")).key("caption"),
        ))
        .disabled_reason(why)
        .key("card")
}

#[test]
fn a_reason_is_told_on_all_that_cannot_be_used_and_on_nothing_that_can() {
    let mut page = Page::with(|| {
        column().children((
            locked_card(WHY),
            widget(Button::new("Outside").disabled(true)).key("outside"),
        ))
    });
    for (path, told) in [
        ("card/off", Some(WHY)),
        ("card/caption", Some(WHY)),
        ("card/on", None),
        ("outside", None),
    ] {
        let node = page.node(path);
        assert_eq!(page.hover_told(node).as_deref(), told, "{path}");
    }

    // Only the tooltip is with the disabled control.
    let off = page.node("card/off");
    let at = page.center(off);
    assert_eq!(page.hover_told(off).as_deref(), Some(WHY));
    let world = page.cx.world();
    assert_eq!(world.pointer_hover(page.doc, 1), Some(page.scroll));
    page.pointer(PointerType::Mouse, PointerPhase::Down, at);
    assert_ne!(page.cx.world().pointer_press(page.doc, 1), Some(off));
    page.pointer(PointerType::Mouse, PointerPhase::Up, at);
}

#[test]
fn the_nearest_reason_counts_and_cut_text_follows_it() {
    let row = || widget(ListItem::new(LONG).disabled(true));
    let mut page = Page::with(move || {
        column()
            .children((
                row().key("card's"),
                row().disabled_reason("Its own").key("its_own"),
                row().disabled_reason("").key("none"),
            ))
            .disabled_reason(WHY)
    });
    for (path, why) in [("card's", WHY), ("its_own", "Its own"), ("none", WHY)] {
        let node = page.node(path);
        assert_eq!(page.hover_told(node), Some(format!("{why}\n{LONG}")));
    }
}

#[test]
fn an_icon_buttons_own_tip_gives_way_to_its_reason() {
    let icon = || IconButton::new(crate::Icons::Add, "Add").with_tooltip("Add");
    let mut page = Page::with(move || {
        column().children((
            widget(icon().disabled(true))
                .disabled_reason(WHY)
                .key("off"),
            widget(icon()).disabled_reason(WHY).key("on"),
        ))
    });
    let (off, on) = (page.node("off"), page.node("on"));
    assert_eq!(page.hover_told(off).as_deref(), Some(WHY));
    assert_eq!(page.hover_told(on).as_deref(), Some("Add"));

    // It stops being usable, and can be used again, once its own was mounted.
    for (disabled, told) in [(true, WHY), (false, "Add"), (true, WHY)] {
        page.cx
            .update_component(Entity::<IconButton>::from_stable_id(on), |button, _| {
                button.disabled = disabled;
            })
            .unwrap();
        page.frame();
        page.move_to((500.0, 500.0));
        assert_eq!(page.hover_told(on).as_deref(), Some(told));
    }
}

#[test]
fn a_disabled_menu_tells_its_reason_over_what_its_trigger_draws() {
    let mut page = Page::with(|| {
        let menu = || {
            let menu = ActionMenu::new().compact_trigger(true).disabled(true);
            widget(menu).disabled_reason(WHY)
        };
        column().children((
            menu().trigger(widget(Text::new("Add"))).key("text"),
            menu()
                .trigger(widget(Stack::row(4.0)).children(widget(Text::new("Add").decorative())))
                .key("row"),
        ))
    });
    for path in ["text", "row"] {
        let node = page.node(path);
        assert_eq!(page.hover_told(node).as_deref(), Some(WHY), "{path}");
    }
}

#[test]
fn a_reason_follows_its_value_while_it_shows() {
    let why = crate::view::signal(Arc::<str>::from(WHY));
    let mut page = Page::with(move || locked_card(move || why.get()));
    let off = page.node("off");
    assert_eq!(page.hover_told(off).as_deref(), Some(WHY));
    let described = |page: &Page| {
        page.cx
            .world()
            .project_accessibility(page.doc)
            .into_iter()
            .find(|node| node.id == off)
            .unwrap()
            .description
    };
    assert_eq!(described(&page).as_deref(), Some(WHY));

    for (value, told) in [("Another", Some("Another")), ("", None)] {
        why.set(value.into());
        page.frame();
        page.wait();
        assert_eq!(page.told().as_deref(), told);
        assert_eq!(described(&page).as_deref(), told);
    }

    // It can be used again, with the pointer still on it.
    why.set(WHY.into());
    page.hover(page.node("on"));
    assert_eq!(page.hover_told(off).as_deref(), Some(WHY));
    page.cx
        .update_component(Entity::<Button>::from_stable_id(off), |button, _| {
            button.disabled = false;
        })
        .unwrap();
    page.frame();
    page.wait();
    assert_eq!(page.told(), None);
    assert_eq!(described(&page), None);
}
