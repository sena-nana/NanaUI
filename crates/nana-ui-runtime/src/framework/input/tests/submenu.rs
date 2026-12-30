//! Submenus beside a menu's rows, menus sized to their content, and what
//! puts a pointer menu away when its anchor goes stale.

use std::sync::{Arc, Mutex};

use super::action_menu_items::{pointer_gesture, wheel_gesture};
use super::*;
use crate::{
    ActionMenu, ActionMenuItem, AnchoredActionMenu, AnchoredMenuDismissed, ComponentView, Divider,
    Entity, LayoutBox, LayoutViewport, MenuDismissOn, OverlayHost, ScrollView, Stack,
};

const VIEWPORT: LayoutViewport = LayoutViewport {
    width: 900.0,
    height: 600.0,
};

/// A pointer menu: copy, "Move to" (a submenu holding "Inbox" and the
/// submenu "Archive" with "2024"), "Convert" (a submenu), delete.
struct Fixture {
    cx: AppContext,
    input: TestInput,
    doc: DocumentId,
    viewport: LayoutViewport,
    opener: StableNodeId,
    scroller: Entity<ScrollView>,
    root: Entity<AnchoredActionMenu>,
    copy: StableNodeId,
    move_to: Entity<ActionMenu>,
    inbox: StableNodeId,
    archive: Entity<ActionMenu>,
    year: StableNodeId,
    convert: Entity<ActionMenu>,
    text: StableNodeId,
    delete: StableNodeId,
    dismissed: Arc<Mutex<u32>>,
}

impl Fixture {
    fn new(menu: AnchoredActionMenu) -> Self {
        let mut cx = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        fn add<C: ComponentView, P: ComponentView>(
            cx: &mut AppContext,
            doc: DocumentId,
            parent: Entity<P>,
            view: C,
        ) -> Entity<C> {
            let entity = cx.create_component(doc, view).unwrap();
            cx.append_child(parent, entity).unwrap();
            entity
        }
        let page = cx.create_component(doc, Stack::column(0.0)).unwrap();
        let opener = add(&mut cx, doc, page, crate::Button::new("open"));
        let height = |px: f32| {
            move |layout: &mut crate::LayoutStyle| layout.height = Some(crate::LengthSpec::Px(px))
        };
        let list = ScrollView::new(crate::ScrollAxes::Vertical).with_layout(height(100.0));
        let scroller = add(&mut cx, doc, page, list);
        let tall = Stack::column(0.0).with_layout(height(900.0));
        add(&mut cx, doc, scroller, tall);
        let host = add(&mut cx, doc, page, OverlayHost::new());
        let root = add(&mut cx, doc, host, menu);
        let copy = add(&mut cx, doc, root, ActionMenuItem::new("Copy"));
        let move_to = add(&mut cx, doc, root, ActionMenu::submenu(None, "Move to"));
        let inbox = add(&mut cx, doc, move_to, ActionMenuItem::new("Inbox"));
        let archive = add(&mut cx, doc, move_to, ActionMenu::submenu(None, "Archive"));
        let year = add(&mut cx, doc, archive, ActionMenuItem::new("2024"));
        add(&mut cx, doc, root, Divider::horizontal());
        let convert = add(&mut cx, doc, root, ActionMenu::submenu(None, "Convert"));
        let text = add(&mut cx, doc, convert, ActionMenuItem::new("Text"));
        let delete = add(&mut cx, doc, root, ActionMenuItem::new("Delete"));
        let dismissed = Arc::new(Mutex::new(0));
        let heard = Arc::clone(&dismissed);
        cx.on(root, move |_, _: &AnchoredMenuDismissed, _| {
            *heard.lock().unwrap() += 1;
        })
        .unwrap();
        cx.focus_node(doc, opener.stable_id()).unwrap();
        let mut fixture = Self {
            cx,
            input: TestInput::default(),
            doc,
            viewport: VIEWPORT,
            opener: opener.stable_id(),
            scroller,
            root,
            copy: copy.stable_id(),
            move_to,
            inbox: inbox.stable_id(),
            archive,
            year: year.stable_id(),
            convert,
            text: text.stable_id(),
            delete: delete.stable_id(),
            dismissed,
        };
        fixture.layout();
        fixture.cx.activate_overlay(host, root).unwrap();
        fixture.layout();
        fixture.cx.advance_animations(Duration::from_millis(500));
        fixture.layout();
        fixture
    }

    fn at(x: f32) -> Self {
        Self::new(AnchoredActionMenu::new(x, 120.0))
    }

    fn layout(&mut self) {
        self.cx.layout_document(self.doc, self.viewport).unwrap();
        self.cx
            .shape_text_for_layout(self.doc, &mut crate::MeasureTextShaper)
            .unwrap();
        self.cx.layout_document(self.doc, self.viewport).unwrap();
    }

    fn bounds(&self, id: StableNodeId) -> LayoutBox {
        self.cx.world().layout_box(id).unwrap()
    }

    fn centre(&self, id: StableNodeId) -> (f32, f32) {
        let bounds = self.bounds(id);
        (
            bounds.x + bounds.width * 0.5,
            bounds.y + bounds.height * 0.5,
        )
    }

    fn pointer(&mut self, phase: PointerPhase, at: (f32, f32), now: u64) {
        self.input
            .dispatch_at(
                &mut self.cx,
                self.doc,
                &pointer_gesture(phase, at.0, at.1),
                Duration::from_millis(500 + now),
            )
            .unwrap();
        self.layout();
    }

    fn hover(&mut self, id: StableNodeId, now: u64) {
        self.pointer(PointerPhase::Move, self.centre(id), now);
    }

    fn click(&mut self, id: StableNodeId, now: u64) {
        let at = self.centre(id);
        self.pointer(PointerPhase::Down, at, now);
        self.pointer(PointerPhase::Up, at, now);
    }

    fn key(&mut self, key: &str) {
        self.input
            .dispatch(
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
            )
            .unwrap();
        self.layout();
    }

    fn open(&self, menu: Entity<ActionMenu>) -> bool {
        self.cx.read(menu, |menu| menu.popover.open).unwrap()
    }

    fn root_open(&self) -> bool {
        self.cx.read(self.root, |menu| menu.open).unwrap()
    }

    fn focused(&self) -> Option<StableNodeId> {
        self.cx.world().focused(self.doc)
    }

    fn surface(&self, menu: Entity<ActionMenu>) -> LayoutBox {
        crate::popover::hanging_surface(self.cx.world(), menu.stable_id()).unwrap()
    }
}

#[test]
fn resting_on_a_row_opens_its_submenu_beside_it() {
    let mut f = Fixture::at(40.0);
    assert!(f.root_open());
    f.hover(f.move_to.stable_id(), 10);
    assert!(f.open(f.move_to));
    let (row, first, surface) = (
        f.bounds(f.move_to.stable_id()),
        f.bounds(f.inbox),
        f.surface(f.move_to),
    );
    assert!(surface.x >= row.x + row.width, "{surface:?} beside {row:?}");
    assert!(
        (first.y - row.y).abs() < 1.0,
        "the first item lines up with the row: {first:?} {row:?}"
    );

    // A deeper level opens the same way and leaves this one open; back on a
    // row of the root both go.
    f.hover(f.archive.stable_id(), 20);
    assert!(f.open(f.move_to) && f.open(f.archive));
    f.hover(f.year, 30);
    assert!(f.open(f.archive));
    f.pointer(PointerPhase::Move, f.centre(f.copy), 1000);
    assert!(!f.open(f.move_to) && !f.open(f.archive));
    assert!(f.root_open());
}

/// The items are a menu's, as `menu > menuitem > menu > menuitem`.
#[test]
fn a_screen_reader_finds_a_menu_between_a_row_and_its_submenu_s_items() {
    let mut f = Fixture::at(100.0);
    let menu_above = |f: &Fixture| {
        let port = f.cx.world().parent_id(f.inbox).unwrap();
        let state = f.cx.world().accessibility(port).unwrap();
        (port, state.role, state.label.clone())
    };
    f.hover(f.move_to.stable_id(), 10);
    let (port, role, label) = menu_above(&f);
    assert_eq!(role, crate::AccessibilityRole::Menu);
    assert_eq!(label.as_deref(), Some("Move to"));
    assert_eq!(f.cx.world().parent_id(port), Some(f.move_to.stable_id()));
    f.cx.update_component(f.move_to, |menu, _| {
        menu.popover.trigger = "Send to".into();
    })
    .unwrap();
    assert_eq!(menu_above(&f).2.as_deref(), Some("Send to"));
}

#[test]
fn a_submenu_flips_to_the_side_with_room() {
    let mut f = Fixture::at(660.0);
    f.hover(f.move_to.stable_id(), 10);
    let row = f.bounds(f.move_to.stable_id());
    let surface = f.surface(f.move_to);
    assert!(
        surface.x + surface.width <= row.x + 0.5,
        "{surface:?} {row:?}"
    );
}

#[test]
fn rows_crossed_on_the_way_to_the_submenu_wait_until_the_pointer_rests() {
    let mut f = Fixture::at(40.0);
    let row = f.bounds(f.move_to.stable_id());
    let convert = f.bounds(f.convert.stable_id());
    f.pointer(
        PointerPhase::Move,
        (row.x + row.width * 0.5, row.y + row.height - 1.0),
        10,
    );
    assert!(f.open(f.move_to));
    let surface = f.surface(f.move_to);
    assert!(
        surface.y + surface.height > convert.y,
        "the fixture's surface reaches the row"
    );
    let on_the_way = (row.x + row.width - 6.0, convert.y + 2.0);
    f.pointer(PointerPhase::Move, on_the_way, 30);
    assert!(f.open(f.move_to), "heading for the submenu");
    assert!(!f.open(f.convert));

    // Stopping there hands over to the row under the pointer.
    let deadline =
        f.cx.submenu_aim_deadline()
            .expect("the pointer is still heading for the submenu");
    assert!(
        f.cx.next_animation_deadline()
            .is_some_and(|next| next <= deadline),
        "the aim wakes a frame"
    );
    f.cx.advance_animations(deadline);
    assert!(!f.open(f.move_to));
    assert!(f.open(f.convert));
    let _ = f.text;
}

#[test]
fn arrow_keys_walk_into_and_out_of_submenus_one_level_at_a_time() {
    let mut f = Fixture::at(40.0);
    f.key("Home");
    assert_eq!(f.focused(), Some(f.copy));
    f.key("ArrowDown");
    assert_eq!(f.focused(), Some(f.move_to.stable_id()));
    f.key("ArrowRight");
    assert!(f.open(f.move_to));
    assert_eq!(f.focused(), Some(f.inbox));
    f.key("ArrowDown");
    assert_eq!(f.focused(), Some(f.archive.stable_id()));
    f.key("Enter");
    assert!(f.open(f.archive));
    assert_eq!(f.focused(), Some(f.year));

    f.key("Escape");
    assert!(!f.open(f.archive) && f.open(f.move_to) && f.root_open());
    assert_eq!(f.focused(), Some(f.archive.stable_id()));
    f.key("ArrowLeft");
    assert!(!f.open(f.move_to) && f.root_open());
    assert_eq!(f.focused(), Some(f.move_to.stable_id()));

    // The root's arrows pass over the closed submenus' items.
    f.key("ArrowDown");
    assert_eq!(f.focused(), Some(f.convert.stable_id()));
    f.key("ArrowDown");
    assert_eq!(f.focused(), Some(f.delete));
    f.key("Escape");
    assert!(!f.root_open());
    assert_eq!(f.focused(), Some(f.opener));
}

#[test]
fn choosing_in_a_submenu_closes_every_level_and_a_press_on_its_row_does_not() {
    let mut f = Fixture::at(40.0);
    f.hover(f.move_to.stable_id(), 10);
    f.click(f.move_to.stable_id(), 20);
    assert!(f.open(f.move_to), "a press on the row leaves it open");
    f.hover(f.archive.stable_id(), 30);
    f.click(f.year, 40);
    assert!(!f.open(f.archive) && !f.open(f.move_to) && !f.root_open());
    assert_eq!(*f.dismissed.lock().unwrap(), 1);
}

#[test]
fn a_press_on_a_sibling_row_is_not_swallowed_by_the_open_submenu() {
    let mut f = Fixture::at(40.0);
    f.cx.press_submenu(f.move_to.stable_id()).unwrap();
    f.layout();
    f.click(f.delete, 10);
    assert!(!f.root_open(), "the item ran");
    assert!(!f.open(f.move_to));
}

#[test]
fn a_disabled_submenu_does_not_open() {
    let mut f = Fixture::at(40.0);
    f.cx.update_component(f.move_to, |menu, _| menu.disabled = true)
        .unwrap();
    f.layout();
    f.hover(f.move_to.stable_id(), 10);
    assert!(!f.open(f.move_to));
    f.key("Home");
    f.key("ArrowDown");
    assert_eq!(f.focused(), Some(f.convert.stable_id()));
}

#[test]
fn a_fitted_menu_is_as_wide_as_its_widest_row() {
    let width = |label: &str, fit: bool| {
        let mut f = Fixture::new(AnchoredActionMenu::new(40.0, 120.0).fit_content(fit));
        f.cx.update_component(
            Entity::<ActionMenuItem>::from_stable_id(f.delete),
            |item, _| {
                item.label = label.into();
                item.hint = Some("Ctrl+Shift+Backspace".into());
            },
        )
        .unwrap();
        f.layout();
        f.bounds(f.root.stable_id()).width
    };
    let long = "Delete this conversation and everything in it for good";
    assert_eq!(width("Delete", false), width(long, false));
    let (short, wide) = (width("Delete", true), width(long, true));
    assert!(wide > short + 100.0, "{short} {wide}");
    assert!(wide <= VIEWPORT.width);
}

#[test]
fn an_open_fitted_menu_follows_a_label_that_changes() {
    let mut f = Fixture::new(AnchoredActionMenu::new(40.0, 120.0).fit_content(true));
    f.hover(f.move_to.stable_id(), 10);
    let mut shaper = crate::world::product_frame::bundled_face_shaper();
    let mut frame = |f: &mut Fixture| {
        crate::world::product_frame::product_frame(&mut f.cx, f.doc, f.viewport, &mut shaper);
        (
            f.bounds(f.root.stable_id()).width,
            f.surface(f.move_to).width,
        )
    };
    let relabel = |f: &mut Fixture, item: StableNodeId, label: &str| {
        f.cx.update_component(Entity::<ActionMenuItem>::from_stable_id(item), |item, _| {
            item.label = label.into()
        })
        .unwrap();
    };
    let before = frame(&mut f);
    let (delete, inbox) = (f.delete, f.inbox);
    let long = "Everything this conversation has in it, for good";
    relabel(&mut f, delete, long);
    relabel(&mut f, inbox, long);
    let wide = frame(&mut f);
    assert!(
        wide.0 > before.0 + 100.0 && wide.1 > before.1 + 100.0,
        "{before:?} {wide:?}"
    );
    relabel(&mut f, delete, "Delete");
    relabel(&mut f, inbox, "Inbox");
    assert_eq!(frame(&mut f), before);
}

#[test]
fn a_pointer_menu_goes_with_a_scroll_a_resize_or_a_blur_only_when_asked() {
    fn scroll(f: &mut Fixture) {
        f.cx.scroll_to(f.scroller, crate::ScrollOffset { x: 0.0, y: 40.0 })
            .unwrap();
    }
    fn wheel(f: &mut Fixture) {
        f.input
            .dispatch(&mut f.cx, f.doc, &wheel_gesture(850.0, 560.0, -1.0))
            .unwrap();
    }
    fn resize(f: &mut Fixture) {
        f.viewport.width += 0.2;
        f.layout();
        assert!(f.root_open(), "a fraction of a pixel is no resize");
        f.viewport.width += 50.0;
        f.layout();
    }
    fn blur(f: &mut Fixture) {
        f.input
            .dispatch(
                &mut f.cx,
                f.doc,
                &Gesture::Event(InputPayload::Focus { focused: false }),
            )
            .unwrap();
    }
    let acts: [(fn(&mut Fixture), MenuDismissOn); 4] = [
        (
            scroll,
            MenuDismissOn {
                scroll: true,
                ..MenuDismissOn::NONE
            },
        ),
        (
            wheel,
            MenuDismissOn {
                scroll: true,
                ..MenuDismissOn::NONE
            },
        ),
        (
            resize,
            MenuDismissOn {
                resize: true,
                ..MenuDismissOn::NONE
            },
        ),
        (
            blur,
            MenuDismissOn {
                blur: true,
                ..MenuDismissOn::NONE
            },
        ),
    ];
    for (act, on) in acts {
        let mut kept = Fixture::at(40.0);
        act(&mut kept);
        assert!(kept.root_open(), "{on:?} not asked for");
        let mut f = Fixture::new(AnchoredActionMenu::new(40.0, 120.0).dismiss_on(on));
        f.hover(f.move_to.stable_id(), 10);
        act(&mut f);
        assert!(!f.root_open(), "{on:?}");
        assert!(!f.open(f.move_to));
        assert_eq!(*f.dismissed.lock().unwrap(), 1, "{on:?}");
    }
}
