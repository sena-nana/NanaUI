//! An action menu whose commands come from a keyed list: as many as the data
//! has, with activation, disabled state, spoken names and keyboard focus that
//! follow rows inserted and removed while the menu is open.

use std::sync::{Arc, Mutex};

use super::*;
use crate::view::{
    Signal, action_menu, action_menu_item, each, entity_ref, signal, widget, with_refs,
};
use crate::{ActionMenu, ActionMenuItem, Activate, Entity, LayoutViewport, Stack};

#[derive(Clone, PartialEq)]
struct Entry {
    id: u32,
    label: String,
    disabled: bool,
}

fn entry(id: u32) -> Entry {
    Entry {
        id,
        label: format!("预设 {id}"),
        disabled: false,
    }
}

struct Fixture {
    cx: AppContext,
    input: TestInput,
    doc: DocumentId,
    menu: Entity<ActionMenu>,
    manage: StableNodeId,
    entries: Signal<Vec<Entry>>,
    chosen: Arc<Mutex<Vec<u32>>>,
}

impl Fixture {
    fn new(count: u32) -> Self {
        let mut cx = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        let root = cx.create_component(doc, Stack::column(0.0)).unwrap();
        let chosen = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&chosen);
        let list = std::cell::Cell::new(None);
        let (_, (menu, manage)) = cx
            .mount_view(root.stable_id(), || {
                let entries = signal((1..=count).map(entry).collect::<Vec<_>>());
                list.set(Some(entries));
                let menu = entity_ref::<ActionMenu>();
                let manage = entity_ref::<ActionMenuItem>();
                let view = action_menu("预设").entity_ref(menu).children((
                    each(
                        entries,
                        |entry: &Entry| entry.id,
                        move |entry: Entry| {
                            let heard = Arc::clone(&heard);
                            let id = entry.id;
                            // A row follows its data through bindings,
                            // not by being rebuilt.
                            action_menu_item(entry.label.clone())
                                .accessible_name(format!("切换到{}", entry.label))
                                .disabled(move || {
                                    entries.with(|all| {
                                        all.iter()
                                            .find(|entry| entry.id == id)
                                            .is_none_or(|entry| entry.disabled)
                                    })
                                })
                                .on(move |_: &Activate| heard.lock().unwrap().push(id))
                        },
                    ),
                    widget(ActionMenuItem::new("管理预设…")).entity_ref(manage),
                ));
                with_refs(view, (menu, manage))
            })
            .unwrap();
        let mut fixture = Self {
            cx,
            input: TestInput::default(),
            doc,
            menu,
            manage: manage.stable_id(),
            entries: list.get().unwrap(),
            chosen,
        };
        fixture.layout();
        fixture
    }

    fn layout(&mut self) {
        self.cx
            .layout_document(self.doc, LayoutViewport::new(800.0, 4000.0))
            .unwrap();
        self.cx.rebuild_hit_test(self.doc);
    }

    fn open(&mut self) {
        self.cx
            .update_component(self.menu, |menu, _| menu.popover.open = true)
            .unwrap();
        self.cx.focus_node(self.doc, self.menu.stable_id()).unwrap();
        self.layout();
    }

    fn is_open(&self) -> bool {
        self.cx.read(self.menu, |menu| menu.popover.open).unwrap()
    }

    fn items(&self) -> Vec<StableNodeId> {
        self.cx.action_menu_items(self.menu)
    }

    fn focused(&self) -> Option<StableNodeId> {
        self.cx.world().focused(self.doc)
    }

    fn label(&self, id: StableNodeId) -> String {
        self.cx
            .read(Entity::<ActionMenuItem>::from_stable_id(id), |item| {
                item.label.to_string()
            })
            .unwrap()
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

    fn update(&mut self, change: impl FnOnce(&mut Vec<Entry>)) {
        self.entries.update(change);
        self.cx.flush_reactive().unwrap();
        self.layout();
    }
}

#[test]
fn every_row_of_a_long_list_is_a_command_spaced_like_the_fixed_ones() {
    let mut f = Fixture::new(40);
    f.open();
    let items = f.items();
    assert_eq!(items.len(), 41, "no cap on the rows a menu can hold");
    assert_eq!(
        *items.last().unwrap(),
        f.manage,
        "the fixed command keeps its place"
    );
    let boxes: Vec<_> = items
        .iter()
        .map(|item| f.cx.world().layout_box(*item).unwrap())
        .collect();
    let default_item_gap =
        nana_ui_core::SpacingTokens::DEFAULT.resolve(nana_ui_core::MenuRecipe::DEFAULT.item_gap);
    for pair in boxes.windows(2) {
        let gap = pair[1].y - (pair[0].y + pair[0].height);
        assert!(
            (gap - default_item_gap).abs() < 0.01,
            "rows and the fixed command are spaced as menu items: {gap}"
        );
        assert!(pair[0].width > 0.0 && (pair[0].width - pair[1].width).abs() < 0.01);
    }
    // Spoken names come from each row's own binding.
    assert_eq!(
        f.cx.world()
            .accessibility(items[6])
            .and_then(|state| state.label.clone())
            .as_deref(),
        Some("切换到预设 7")
    );

    // A command from deep in the list runs and closes the menu.
    assert!(f.cx.activate_node(items[35]).unwrap());
    assert_eq!(*f.chosen.lock().unwrap(), vec![36]);
    assert!(!f.is_open());
}

#[test]
fn rows_inserted_and_removed_while_open_keep_focus_and_keys_on_real_commands() {
    let mut f = Fixture::new(3);
    f.open();
    f.key("ArrowDown");
    assert_eq!(f.focused(), Some(f.items()[0]));
    f.key("ArrowDown");
    let second = f.items()[1];
    assert_eq!(f.focused(), Some(second));

    // A row arrives above the focused one while the menu is open: focus stays
    // on the same command, and the keys walk the new order.
    f.update(|entries| entries.insert(0, entry(9)));
    assert!(f.is_open());
    assert_eq!(f.focused(), Some(second));
    assert_eq!(f.items().len(), 5);
    f.key("ArrowUp");
    assert_eq!(f.label(f.focused().unwrap()), "预设 1");
    f.key("Home");
    assert_eq!(f.label(f.focused().unwrap()), "预设 9");
    f.key("ArrowUp");
    assert_eq!(f.focused(), Some(f.manage), "wraps to the end");

    // A disabled row is skipped by the keys and cannot run.
    f.update(|entries| entries[1].disabled = true);
    f.key("Home");
    f.key("ArrowDown");
    assert_eq!(
        f.label(f.focused().unwrap()),
        "预设 2",
        "skips the disabled 预设 1"
    );
    let disabled = f.items()[1];
    assert!(!f.cx.activate_node(disabled).unwrap());
    assert!(f.chosen.lock().unwrap().is_empty());

    // The focused row goes: the command now in its place takes focus.
    f.update(|entries| entries.retain(|entry| entry.id != 2));
    assert!(f.is_open());
    let focused = f.focused().expect("focus stays in the open menu");
    assert_eq!(f.label(focused), "预设 3");
    // The last row goes while focused: the one above it (the fixed command
    // stays reachable) takes over.
    f.key("ArrowDown");
    assert_eq!(f.focused(), Some(f.manage));
    f.update(|entries| entries.clear());
    assert_eq!(f.items(), vec![f.manage]);
    assert_eq!(f.focused(), Some(f.manage));
    let manage = f.cx.world().layout_box(f.manage).unwrap();
    assert!(
        manage.height > 0.0,
        "an empty list leaves the fixed command shown"
    );

    // Enter runs the focused command and closes the menu.
    f.update(|entries| entries.push(entry(5)));
    f.key("Home");
    f.key("Enter");
    assert_eq!(*f.chosen.lock().unwrap(), vec![5]);
    assert!(!f.is_open());
}

fn pointer_gesture(phase: PointerPhase, x: f32, y: f32) -> Gesture {
    pointer_fixture! {
        phase,
        pointer_id: 1,
        pointer_type: PointerType::Mouse,
        x,
        y,
        screen_x: x,
        screen_y: y,
        button: 0,
        buttons: u16::from(matches!(phase, PointerPhase::Down | PointerPhase::Move)),
        pressure: 0.0,
        tangential_pressure: 0.0,
        tilt_x: 0,
        tilt_y: 0,
        twist: 0,
        is_primary: true,
        activation_click: false,
        modifiers: InputModifiers::default(),
    }
}

fn wheel_gesture(x: f32, y: f32, delta_y: f32) -> Gesture {
    wheel_fixture! {
        x,
        y,
        delta_x: 0.0,
        delta_y,
        line_delta: true,
        modifiers: InputModifiers::default(),
    }
}

#[test]
fn long_action_menu_caps_to_viewport_flips_scrolls_and_isolates_background_wheel() {
    use nana_ui_core::LengthSpec;

    let mut cx = AppContext::new();
    let doc = DocumentId::new(1).unwrap();
    let viewport = LayoutViewport::new(640.0, 480.0);
    let page = cx
        .create_component(
            doc,
            crate::ScrollView::new(crate::ScrollAxes::Vertical).style(
                Stack::column(0.0)
                    .width(LengthSpec::Fill)
                    .height(LengthSpec::Px(480.0))
                    .node_style(),
            ),
        )
        .unwrap();
    let column = cx
        .create_component(doc, Stack::column(0.0).width(LengthSpec::Fill))
        .unwrap();
    let top_menu = cx
        .create_component(doc, ActionMenu::new().trigger("TopMenu").open(true))
        .unwrap();
    for i in 0..28 {
        let item = cx
            .create_component(doc, ActionMenuItem::new(format!("Top Item {i}")))
            .unwrap();
        cx.append_child(top_menu, item).unwrap();
    }
    let filler = cx
        .create_component(doc, Stack::column(0.0).height(LengthSpec::Px(370.0)))
        .unwrap();
    let bottom_menu = cx
        .create_component(doc, ActionMenu::new().trigger("BottomMenu").open(true))
        .unwrap();
    for i in 0..28 {
        let item = cx
            .create_component(doc, ActionMenuItem::new(format!("Bot Item {i}")))
            .unwrap();
        cx.append_child(bottom_menu, item).unwrap();
    }
    let below_tail = cx
        .create_component(doc, Stack::column(0.0).height(LengthSpec::Px(400.0)))
        .unwrap();
    cx.append_child(page, column).unwrap();
    cx.append_child(column, top_menu).unwrap();
    cx.append_child(column, filler).unwrap();
    cx.append_child(column, bottom_menu).unwrap();
    cx.append_child(column, below_tail).unwrap();
    cx.layout_document(doc, viewport).unwrap();
    cx.rebuild_hit_test(doc);

    // Top menu opens below trigger, capped cleanly within viewport.
    let top_trig = cx.world().layout_box(top_menu.stable_id()).unwrap();
    let top_surface = crate::popover::hanging_surface(cx.world(), top_menu.stable_id()).unwrap();
    assert!(
        top_surface.y >= top_trig.y + top_trig.height,
        "top menu must open below trigger: trig={top_trig:?} surf={top_surface:?}"
    );
    assert!(
        top_surface.y + top_surface.height <= viewport.height,
        "top menu must stay inside viewport: {top_surface:?}"
    );
    let top_port = cx.menu_scroll_port(top_menu.stable_id()).unwrap();
    let top_metrics = cx.world().scroll_metrics(top_port).unwrap();
    assert!(top_metrics.max_offset().y > 0.0, "{top_metrics:?}");
    assert!(
        cx.world()
            .widget_visual_as::<crate::ScrollbarVisual>(top_port)
            .is_some_and(crate::ScrollbarVisual::is_shown)
    );

    // Bottom menu has more room above trigger than below: flips above and caps inside [0, trig.y].
    let bot_trig = cx.world().layout_box(bottom_menu.stable_id()).unwrap();
    let bot_surface = crate::popover::hanging_surface(cx.world(), bottom_menu.stable_id()).unwrap();
    assert!(
        bot_surface.y + bot_surface.height <= bot_trig.y + 0.01,
        "bottom menu must flip above trigger: trig={bot_trig:?} surf={bot_surface:?}"
    );
    assert!(bot_surface.y >= 0.0, "{bot_surface:?}");
    assert!(
        cx.world()
            .scroll_metrics(cx.menu_scroll_port(bottom_menu.stable_id()).unwrap())
            .unwrap()
            .max_offset()
            .y
            > 0.0
    );

    // Wheel over top_menu scrolls top_port and never leaks to background page even after hitting bottom.
    cx.update_component(bottom_menu, |m, _| m.popover.open = false)
        .unwrap();
    cx.advance_animations(std::time::Duration::from_millis(500));
    cx.layout_document(doc, viewport).unwrap();
    cx.rebuild_hit_test(doc);

    let mut input = TestInput::default();
    let pt = (top_surface.x + 40.0, top_surface.y + 40.0);
    let mut now_ms = 500u64;
    for _ in 0..4 {
        let out = input
            .dispatch(&mut cx, doc, &wheel_gesture(pt.0, pt.1, -4.0))
            .unwrap();
        assert!(out.prevent_default);
        now_ms += 250;
        cx.advance_animations(std::time::Duration::from_millis(now_ms));
    }
    let scrolled = cx.world().scroll_offset(top_port).unwrap().y;
    assert!(scrolled > 0.0, "expected wheel to scroll menu: {scrolled}");
    assert_eq!(cx.world().scroll_offset(page.stable_id()).unwrap().y, 0.0);

    // Scrolling all the way past the menu bottom clamps at max_offset and never leaks to background page.
    for _ in 0..20 {
        let out = input
            .dispatch(&mut cx, doc, &wheel_gesture(pt.0, pt.1, -4.0))
            .unwrap();
        assert!(out.prevent_default);
        now_ms += 250;
        cx.advance_animations(std::time::Duration::from_millis(now_ms));
    }
    let at_bottom = cx.world().scroll_offset(top_port).unwrap().y;
    assert!(
        (at_bottom - top_metrics.max_offset().y).abs() < 0.5,
        "menu must clamp at bottom: {at_bottom} vs {}",
        top_metrics.max_offset().y
    );
    assert_eq!(
        cx.world().scroll_offset(page.stable_id()).unwrap().y,
        0.0,
        "wheel at clamped bottom of open menu must not scroll page underneath"
    );

    // Closing and reopening resets scroll back to top.
    cx.toggle_action_menu(top_menu).unwrap();
    assert_eq!(cx.world().scroll_offset(top_port).unwrap().y, 0.0);
    cx.toggle_action_menu(top_menu).unwrap();
    assert_eq!(cx.world().scroll_offset(top_port).unwrap().y, 0.0);
}

#[test]
fn arrow_keys_home_end_scroll_focused_action_menu_item_into_view() {
    let mut f = Fixture::new(30);
    let viewport = LayoutViewport::new(640.0, 480.0);
    f.cx.update_component(f.menu, |m, _| m.popover.open = true)
        .unwrap();
    f.cx.focus_node(f.doc, f.menu.stable_id()).unwrap();
    f.cx.layout_document(f.doc, viewport).unwrap();
    f.cx.rebuild_hit_test(f.doc);

    let scroll_port = f.cx.menu_scroll_port(f.menu.stable_id()).unwrap();
    assert!(
        f.cx.world()
            .scroll_metrics(scroll_port)
            .unwrap()
            .max_offset()
            .y
            > 0.0
    );
    assert_eq!(f.cx.world().scroll_offset(scroll_port).unwrap().y, 0.0);

    fn dispatch(f: &mut Fixture, viewport: LayoutViewport, key_name: &str) {
        f.input
            .dispatch(
                &mut f.cx,
                f.doc,
                &key_fixture! {
                    pressed: true,
                    key: key_name.into(),
                    code: key_name.into(),
                    text: None,
                    repeat: false,
                    modifiers: InputModifiers::default(),
                },
            )
            .unwrap();
        f.cx.layout_document(f.doc, viewport).unwrap();
        f.cx.rebuild_hit_test(f.doc);
    }

    dispatch(&mut f, viewport, "ArrowDown");
    assert_eq!(f.focused(), Some(f.items()[0]));
    dispatch(&mut f, viewport, "ArrowUp");
    assert_eq!(f.focused(), Some(f.manage));
    let port_box = f.cx.world().layout_box(scroll_port).unwrap();
    let offset_bottom = f.cx.world().scroll_offset(scroll_port).unwrap().y;
    assert!(
        offset_bottom > 0.0,
        "wrapping to bottom item must scroll port: {offset_bottom}"
    );
    let manage_bounds = f.cx.world().presentation_input_bounds(f.manage).unwrap();
    assert!(
        manage_bounds.y >= port_box.y - 0.5
            && manage_bounds.y + manage_bounds.height <= port_box.y + port_box.height + 0.5,
        "focused manage item must be revealed inside scroll_port {port_box:?}: {manage_bounds:?}"
    );

    // Home returns to the first item and scrolls back to top.
    dispatch(&mut f, viewport, "Home");
    assert_eq!(f.focused(), Some(f.items()[0]));
    assert!(
        f.cx.world().scroll_offset(scroll_port).unwrap().y < 0.5,
        "Home must scroll back to top"
    );

    // End jumps to the bottom item again and Enter activates + closes menu.
    dispatch(&mut f, viewport, "End");
    assert_eq!(f.focused(), Some(f.manage));
    assert!(f.cx.world().scroll_offset(scroll_port).unwrap().y > 0.0);
    let third_from_end = f.items()[f.items().len() - 3];
    dispatch(&mut f, viewport, "ArrowUp");
    dispatch(&mut f, viewport, "ArrowUp");
    assert_eq!(f.focused(), Some(third_from_end));
    dispatch(&mut f, viewport, "Enter");
    assert!(!f.is_open());
}

#[test]
fn keep_open_submenu_switch_resets_scroll_while_toggle_preserves_scroll() {
    #[derive(Clone, PartialEq)]
    struct Row {
        id: u32,
        label: String,
        kind: u8, // 0 = toggle (keep_open), 1 = submenu switch (keep_open), 2 = normal
    }

    let mut cx = AppContext::new();
    let doc = DocumentId::new(1).unwrap();
    let viewport = LayoutViewport::new(640.0, 480.0);
    let root = cx.create_component(doc, Stack::column(0.0)).unwrap();
    let rows_sig = std::cell::Cell::new(None);
    let menu_ref = std::cell::Cell::new(None);
    let toggle_hits = Arc::new(Mutex::new(0usize));
    let toggle_hits_cb = Arc::clone(&toggle_hits);

    let (_, menu) = cx
        .mount_view(root.stable_id(), || {
            let mut initial: Vec<Row> = (0..25)
                .map(|i| Row {
                    id: i,
                    label: if i == 8 {
                        "Toggle Stay".into()
                    } else if i == 12 {
                        "设参数 ›".into()
                    } else {
                        format!("Row {i}")
                    },
                    kind: if i == 8 {
                        0
                    } else if i == 12 {
                        1
                    } else {
                        2
                    },
                })
                .collect();
            let sig = signal(std::mem::take(&mut initial));
            rows_sig.set(Some(sig));
            let menu = entity_ref::<ActionMenu>();
            menu_ref.set(Some(menu));
            let view = action_menu("菜单").entity_ref(menu).children(each(
                sig,
                |r: &Row| r.id,
                move |r: Row| {
                    let toggle_cb = Arc::clone(&toggle_hits_cb);
                    let id = r.id;
                    let kind = r.kind;
                    widget(ActionMenuItem::new(r.label.clone()).keep_open(kind != 2)).on(
                        move |_: &Activate| {
                            if kind == 0 {
                                *toggle_cb.lock().unwrap() += 1;
                            } else if kind == 1 {
                                let sub: Vec<Row> = (100..130)
                                    .map(|j| Row {
                                        id: j,
                                        label: format!("Param {j}"),
                                        kind: 2,
                                    })
                                    .collect();
                                sig.set(sub);
                            }
                            let _ = id;
                        },
                    )
                },
            ));
            with_refs(view, menu)
        })
        .unwrap();

    cx.toggle_action_menu(menu).unwrap();
    cx.layout_document(doc, viewport).unwrap();
    let scroll_port = cx.menu_scroll_port(menu.stable_id()).unwrap();
    let scroll_entity = Entity::<crate::ScrollView>::from_stable_id(scroll_port);
    cx.scroll_to(scroll_entity, crate::ScrollOffset { x: 0.0, y: 120.0 })
        .unwrap();
    cx.layout_document(doc, viewport).unwrap();
    assert!((cx.world().scroll_offset(scroll_port).unwrap().y - 120.0).abs() < 1.0);

    // Clicking a keep_open toggle item preserves open state AND preserves scroll offset.
    let items = cx.action_menu_items(menu);
    assert!(cx.activate_node(items[8]).unwrap());
    cx.flush_reactive().unwrap();
    cx.layout_document(doc, viewport).unwrap();
    assert_eq!(*toggle_hits.lock().unwrap(), 1);
    assert!(cx.read(menu, |m| m.popover.open).unwrap());
    assert!(
        cx.world().scroll_offset(scroll_port).unwrap().y > 80.0,
        "keep_open toggle with same children must preserve scroll"
    );

    // Clicking keep_open submenu drill-down swaps children and resets scroll to top (0.0).
    let items = cx.action_menu_items(menu);
    assert!(cx.activate_node(items[12]).unwrap());
    cx.flush_reactive().unwrap();
    cx.layout_document(doc, viewport).unwrap();
    assert!(cx.read(menu, |m| m.popover.open).unwrap());
    assert_eq!(
        cx.world().scroll_offset(scroll_port).unwrap().y,
        0.0,
        "keep_open submenu switch must reset scroll to top"
    );
    assert_eq!(cx.action_menu_items(menu).len(), 30);
}

#[test]
fn overflowing_popover_drags_scrollbar_clips_hit_and_a11y_and_preserves_transform() {
    use nana_ui_core::LengthSpec;

    let mut cx = AppContext::new();
    let doc = DocumentId::new(1).unwrap();
    let viewport = LayoutViewport::new(640.0, 480.0);
    let popover = cx
        .create_component(
            doc,
            crate::Popover::new()
                .trigger("Details")
                .width(220.0)
                .open(true),
        )
        .unwrap();
    let mut rows = Vec::new();
    for i in 0..20 {
        let btn = cx
            .create_component(
                doc,
                crate::Button::new(format!("Entry {i}")).style(
                    Stack::row(0.0)
                        .width(LengthSpec::Fill)
                        .height(LengthSpec::Px(36.0))
                        .node_style(),
                ),
            )
            .unwrap();
        cx.append_child(popover, btn).unwrap();
        rows.push(btn);
    }
    cx.layout_document(doc, viewport).unwrap();
    cx.advance_animations(std::time::Duration::from_millis(400));
    cx.layout_document(doc, viewport).unwrap();
    cx.rebuild_hit_test(doc);

    let scroll_port = cx.menu_scroll_port(popover.stable_id()).unwrap();
    assert!(
        cx.world()
            .scroll_metrics(scroll_port)
            .unwrap()
            .max_offset()
            .y
            > 0.0
    );

    // Drag vertical scrollbar thumb down without dismissing popover.
    let bar = cx
        .world()
        .scrollbar_bars(scroll_port)
        .and_then(|b| b.vertical)
        .expect("visible vertical scrollbar");
    let thumb_cx = bar.thumb.x + bar.thumb.width / 2.0;
    let thumb_cy = bar.thumb.y + bar.thumb.height / 2.0;
    let mut input = TestInput::default();
    assert!(
        input
            .dispatch(
                &mut cx,
                doc,
                &pointer_gesture(PointerPhase::Down, thumb_cx, thumb_cy),
            )
            .unwrap()
            .prevent_default
    );
    assert!(
        input
            .dispatch(
                &mut cx,
                doc,
                &pointer_gesture(PointerPhase::Move, thumb_cx, thumb_cy + 80.0),
            )
            .unwrap()
            .prevent_default
    );
    assert!(
        input
            .dispatch(
                &mut cx,
                doc,
                &pointer_gesture(PointerPhase::Up, thumb_cx, thumb_cy + 80.0),
            )
            .unwrap()
            .prevent_default
    );
    assert!(cx.read(popover, |p| p.open).unwrap());
    let scrolled = cx.world().scroll_offset(scroll_port).unwrap().y;
    assert!(
        scrolled > 40.0,
        "thumb drag must scroll popover: {scrolled}"
    );

    cx.layout_document(doc, viewport).unwrap();
    cx.rebuild_hit_test(doc);

    // Row 0 is scrolled above the scrollport viewport: hit test does not hit row 0 at port's top,
    // and accessibility bounds/clip reflect the scrollport clip.
    let port_box = cx.world().layout_box(scroll_port).unwrap();
    let row0_hit = cx.pointer_target(doc, port_box.x + 20.0, port_box.y + 8.0);
    assert_ne!(
        row0_hit,
        Some(rows[0].stable_id()),
        "scrolled-off row 0 must not hit inside viewport"
    );
    let a11y_nodes = cx.world().project_accessibility_in_viewport(doc);
    let row0_a11y = a11y_nodes
        .iter()
        .find(|n| n.id == rows[0].stable_id())
        .unwrap();
    assert!(row0_a11y.clip.is_some());

    // Scrolled-in item near middle hits cleanly even with active presentation scale transform.
    let visible_row = rows
        .iter()
        .find(|&&r| {
            cx.world()
                .presentation_input_bounds(r.stable_id())
                .is_some_and(|b| {
                    b.y >= port_box.y + 12.0
                        && b.y + b.height <= port_box.y + port_box.height - 12.0
                })
        })
        .copied()
        .expect("visible row");
    let vis_bounds = cx
        .world()
        .presentation_input_bounds(visible_row.stable_id())
        .unwrap();
    assert_eq!(
        cx.pointer_target(
            doc,
            vis_bounds.x + vis_bounds.width / 2.0,
            vis_bounds.y + vis_bounds.height / 2.0
        ),
        Some(visible_row.stable_id())
    );
}
