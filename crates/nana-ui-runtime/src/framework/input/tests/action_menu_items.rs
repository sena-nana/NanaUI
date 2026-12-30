//! An action menu whose commands come from a keyed list: as many as the data
//! has, with activation, disabled state, spoken names and keyboard focus that
//! follow rows inserted and removed while the menu is open.

use std::sync::{Arc, Mutex};

use super::*;
use crate::view::{
    Signal, action_menu, action_menu_item, each, entity_ref, signal, text, watch_effect, widget,
    with_refs,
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

#[test]
fn context_menu_wheel_scrollbar_drag_hover_and_keyboard_isolate_background() {
    use nana_ui_core::LengthSpec;
    use std::time::Duration;

    let mut cx = AppContext::new();
    let doc = DocumentId::new(1).unwrap();
    let viewport = LayoutViewport::new(640.0, 360.0);

    let mut page_props = crate::ScrollView::new(crate::ScrollAxes::Vertical);
    page_props.style.layout_mut().width = Some(LengthSpec::Px(640.0));
    page_props.style.layout_mut().height = Some(LengthSpec::Px(360.0));
    let page = cx.create_component(doc, page_props).unwrap();
    let tall = cx
        .create_component(
            doc,
            Stack::column(0.0)
                .width(LengthSpec::Px(600.0))
                .height(LengthSpec::Px(1600.0)),
        )
        .unwrap();
    cx.append_child(page, tall).unwrap();

    let host = cx.create_component(doc, crate::OverlayHost::new()).unwrap();
    let items = (0..60)
        .map(|i| crate::ContextMenuItem::new(format!("cmd-{i}"), format!("Command {i}")))
        .collect::<Vec<_>>();
    let menu = cx
        .create_component(doc, crate::ContextMenu::new(120.0, 240.0).items(items))
        .unwrap();
    cx.append_child(host, menu).unwrap();
    cx.activate_overlay(host, menu).unwrap();
    cx.layout_document(doc, viewport).unwrap();
    let mut now_ms = 500u64;
    cx.advance_animations(Duration::from_millis(now_ms));
    cx.layout_document(doc, viewport).unwrap();
    cx.rebuild_hit_test(doc);

    let geom0 = cx
        .world()
        .menu_surface_geometry(menu.stable_id())
        .expect("context menu geometry");
    assert!(geom0.max_scroll > 0.0);
    assert!(
        geom0.surface.y + geom0.surface.height <= 240.0 + 0.01 && geom0.surface.y >= 0.0,
        "should flip above anchor when more room above and cap inside viewport: {:?}",
        geom0.surface
    );
    let bar = geom0.scrollbar.expect("overflowing context menu scrollbar");

    let mut input = TestInput::default();
    let first_row = geom0.options[0].bounds;
    let pt_row = (
        first_row.x + first_row.width * 0.4,
        first_row.y + first_row.height * 0.5,
    );
    input
        .dispatch_at(
            &mut cx,
            doc,
            &pointer_gesture(PointerPhase::Move, pt_row.0, pt_row.1),
            Duration::from_millis(now_ms),
        )
        .unwrap();
    assert_eq!(cx.read(menu, |m| m.highlighted).unwrap(), Some(0));

    // Wheel over menu smooth-scrolls and keeps background page at 0 even at bottom clamp.
    for _ in 0..24 {
        let out = input
            .dispatch_at(
                &mut cx,
                doc,
                &wheel_gesture(pt_row.0, pt_row.1, -4.0),
                Duration::from_millis(now_ms),
            )
            .unwrap();
        assert!(out.prevent_default);
        now_ms += 250;
        cx.advance_animations(Duration::from_millis(now_ms));
    }
    cx.layout_document(doc, viewport).unwrap();
    cx.rebuild_hit_test(doc);
    let geom_bottom = cx.world().menu_surface_geometry(menu.stable_id()).unwrap();
    assert!(
        (geom_bottom.scroll - geom_bottom.max_scroll).abs() < 0.5,
        "wheel should clamp at max_scroll: {:?}",
        geom_bottom
    );
    assert_eq!(cx.world().scroll_offset(page.stable_id()).unwrap().y, 0.0);

    // Moving pointer onto a scrolled row highlights it; moving onto the scrollbar lane heats
    // the bar without highlighting the row underneath; leaving the menu clears highlight.
    let bar_bottom = geom_bottom.scrollbar.unwrap();
    let scrolled_row_pt = (
        bar_bottom.lane.x - 24.0,
        bar_bottom.thumb.y + bar_bottom.thumb.height * 0.5,
    );
    now_ms += 20;
    input
        .dispatch_at(
            &mut cx,
            doc,
            &pointer_gesture(PointerPhase::Move, scrolled_row_pt.0, scrolled_row_pt.1),
            Duration::from_millis(now_ms),
        )
        .unwrap();
    let hovered_bottom_row = cx
        .read(menu, |m| m.highlighted)
        .unwrap()
        .expect("scrolled row highlighted");
    assert!(
        hovered_bottom_row > 40,
        "expected scrolled row > 40, got {hovered_bottom_row}"
    );

    let lane_pt = (
        bar_bottom.lane.x + bar_bottom.lane.width * 0.5,
        bar_bottom.track.y + 8.0,
    );
    now_ms += 20;
    input
        .dispatch_at(
            &mut cx,
            doc,
            &pointer_gesture(PointerPhase::Move, lane_pt.0, lane_pt.1),
            Duration::from_millis(now_ms),
        )
        .unwrap();
    assert!(cx.read(menu, |m| m.scroll.hot).unwrap());
    assert_eq!(
        cx.read(menu, |m| m.highlighted).unwrap(),
        Some(hovered_bottom_row)
    );

    let thumb_pt = (
        bar_bottom.lane.x + bar_bottom.lane.width * 0.5,
        bar_bottom.thumb.y + bar_bottom.thumb.height * 0.5,
    );
    now_ms += 20;
    input
        .dispatch_at(
            &mut cx,
            doc,
            &pointer_gesture(PointerPhase::Move, thumb_pt.0, thumb_pt.1),
            Duration::from_millis(now_ms),
        )
        .unwrap();

    // Dragging the scrollbar thumb upward scrolls without dismissing the menu.
    now_ms += 20;
    input
        .dispatch_at(
            &mut cx,
            doc,
            &pointer_gesture(PointerPhase::Down, thumb_pt.0, thumb_pt.1),
            Duration::from_millis(now_ms),
        )
        .unwrap();
    now_ms += 20;
    input
        .dispatch_at(
            &mut cx,
            doc,
            &pointer_gesture(
                PointerPhase::Move,
                thumb_pt.0,
                (thumb_pt.1 - 45.0).max(bar.track.y),
            ),
            Duration::from_millis(now_ms),
        )
        .unwrap();
    now_ms += 20;
    input
        .dispatch_at(
            &mut cx,
            doc,
            &pointer_gesture(
                PointerPhase::Up,
                thumb_pt.0,
                (thumb_pt.1 - 45.0).max(bar.track.y),
            ),
            Duration::from_millis(now_ms),
        )
        .unwrap();
    cx.layout_document(doc, viewport).unwrap();
    assert!(cx.read(menu, |m| m.open).unwrap());
    let geom_dragged = cx.world().menu_surface_geometry(menu.stable_id()).unwrap();
    assert!(
        geom_dragged.scroll < geom_bottom.scroll,
        "dragging thumb up should reduce scroll: {} vs {}",
        geom_dragged.scroll,
        geom_bottom.scroll
    );

    // Keyboard End / Home / ArrowDown / ArrowUp scroll highlighted rows into view.
    let send_key = |cx: &mut AppContext, input: &mut TestInput, now: &mut u64, key: &str| {
        *now += 20;
        input
            .dispatch_at(
                cx,
                doc,
                &key_fixture! {
                    pressed: true,
                    key: key.into(),
                    code: key.into(),
                    text: None,
                    repeat: false,
                    modifiers: InputModifiers::default(),
                },
                Duration::from_millis(*now),
            )
            .unwrap();
        cx.layout_document(doc, viewport).unwrap();
    };
    send_key(&mut cx, &mut input, &mut now_ms, "End");
    assert_eq!(cx.read(menu, |m| m.highlighted).unwrap(), Some(59));
    let geom_end = cx.world().menu_surface_geometry(menu.stable_id()).unwrap();
    assert!((geom_end.scroll - geom_end.max_scroll).abs() < 1.0);

    send_key(&mut cx, &mut input, &mut now_ms, "Home");
    assert_eq!(cx.read(menu, |m| m.highlighted).unwrap(), Some(0));
    let geom_home = cx.world().menu_surface_geometry(menu.stable_id()).unwrap();
    assert_eq!(geom_home.scroll, 0.0);

    send_key(&mut cx, &mut input, &mut now_ms, "ArrowDown");
    assert_eq!(cx.read(menu, |m| m.highlighted).unwrap(), Some(1));
    send_key(&mut cx, &mut input, &mut now_ms, "ArrowUp");
    assert_eq!(cx.read(menu, |m| m.highlighted).unwrap(), Some(0));
    assert_eq!(cx.world().scroll_offset(page.stable_id()).unwrap().y, 0.0);
}

#[test]
fn anchored_action_menu_caps_flips_scrolls_navigates_and_dismisses() {
    use nana_ui_core::LengthSpec;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    let mut cx = AppContext::new();
    let doc = DocumentId::new(1).unwrap();
    let viewport = LayoutViewport::new(640.0, 360.0);

    let mut page_props = crate::ScrollView::new(crate::ScrollAxes::Vertical);
    page_props.style.layout_mut().width = Some(LengthSpec::Px(640.0));
    page_props.style.layout_mut().height = Some(LengthSpec::Px(360.0));
    let page = cx.create_component(doc, page_props).unwrap();
    let tall = cx
        .create_component(
            doc,
            Stack::column(0.0)
                .width(LengthSpec::Px(600.0))
                .height(LengthSpec::Px(1600.0)),
        )
        .unwrap();
    cx.append_child(page, tall).unwrap();

    let host = cx.create_component(doc, crate::OverlayHost::new()).unwrap();
    let menu = cx
        .create_component(doc, crate::AnchoredActionMenu::new(120.0, 260.0))
        .unwrap();
    let dismissed = Arc::new(Mutex::new(0usize));
    let dismissed_seen = Arc::clone(&dismissed);
    cx.on(menu, move |_m, toggled: &crate::DialogToggled, _cx| {
        if !toggled.open {
            *dismissed_seen.lock().unwrap() += 1;
        }
    })
    .unwrap();
    let mut items = Vec::new();
    for i in 0..40 {
        let item = cx
            .create_component(doc, ActionMenuItem::new(format!("Action {i}")))
            .unwrap();
        cx.append_child(menu, item).unwrap();
        items.push(item);
    }
    cx.append_child(host, menu).unwrap();
    cx.activate_overlay(host, menu).unwrap();
    cx.layout_document(doc, viewport).unwrap();
    let mut now_ms = 500u64;
    cx.advance_animations(Duration::from_millis(now_ms));
    cx.layout_document(doc, viewport).unwrap();
    cx.rebuild_hit_test(doc);

    let surface = cx.world().layout_box(menu.stable_id()).unwrap();
    assert!(
        surface.y + surface.height <= 260.0 + 0.01 && surface.y >= 0.0,
        "AnchoredActionMenu should flip above 260 and cap inside viewport: {surface:?}"
    );
    let port = cx
        .menu_scroll_port(menu.stable_id())
        .expect("anchored menu scroll port");
    let port_radius = cx
        .world()
        .layout_style(port)
        .unwrap()
        .border_radius
        .unwrap_or(0.0);
    assert!(
        port_radius > 0.0,
        "anchored menu scroll port should receive rounded surface clip: {port_radius}"
    );
    let metrics = cx.world().scroll_metrics(port).unwrap();
    assert!(metrics.max_offset().y > 0.0);

    // Hit-test an item inside scroll_port (not the menu root) and wheel-scroll.
    let mut input = TestInput::default();
    let first_bounds = cx
        .world()
        .presentation_input_bounds(items[0].stable_id())
        .unwrap();
    let pt_first = (
        first_bounds.x + first_bounds.width * 0.4,
        first_bounds.y + first_bounds.height * 0.5,
    );
    assert_eq!(
        cx.pointer_target(doc, pt_first.0, pt_first.1),
        Some(items[0].stable_id())
    );
    for _ in 0..24 {
        let port_box = cx.world().layout_box(port).unwrap();
        let target_pt = (port_box.x + port_box.width * 0.4, port_box.y + 12.0);
        let out = input
            .dispatch_at(
                &mut cx,
                doc,
                &wheel_gesture(target_pt.0, target_pt.1, -4.0),
                Duration::from_millis(now_ms),
            )
            .unwrap();
        assert!(out.prevent_default);
        now_ms += 250;
        cx.advance_animations(Duration::from_millis(now_ms));
    }
    cx.layout_document(doc, viewport).unwrap();
    let scrolled_y = cx.world().scroll_offset(port).unwrap().y;
    assert!(
        (scrolled_y - metrics.max_offset().y).abs() < 0.5,
        "wheel should scroll anchored menu to max_offset: {scrolled_y} vs {}",
        metrics.max_offset().y
    );
    assert_eq!(cx.world().scroll_offset(page.stable_id()).unwrap().y, 0.0);

    // Keyboard Home / End / ArrowDown / ArrowUp scroll focused items into view.
    let send_key = |cx: &mut AppContext, input: &mut TestInput, now: &mut u64, key: &str| {
        *now += 20;
        input
            .dispatch_at(
                cx,
                doc,
                &key_fixture! {
                    pressed: true,
                    key: key.into(),
                    code: key.into(),
                    text: None,
                    repeat: false,
                    modifiers: InputModifiers::default(),
                },
                Duration::from_millis(*now),
            )
            .unwrap();
        cx.layout_document(doc, viewport).unwrap();
    };
    send_key(&mut cx, &mut input, &mut now_ms, "Home");
    assert_eq!(cx.world().focused(doc), Some(items[0].stable_id()));
    assert_eq!(cx.world().scroll_offset(port).unwrap().y, 0.0);
    cx.rebuild_hit_test(doc);

    send_key(&mut cx, &mut input, &mut now_ms, "End");
    assert_eq!(cx.world().focused(doc), Some(items[39].stable_id()));
    assert!(cx.world().scroll_offset(port).unwrap().y > 0.0);

    send_key(&mut cx, &mut input, &mut now_ms, "Home");
    assert_eq!(cx.world().focused(doc), Some(items[0].stable_id()));
    assert_eq!(cx.world().scroll_offset(port).unwrap().y, 0.0);
    cx.rebuild_hit_test(doc);

    // Clicking an item closes the owning AnchoredActionMenu and emits DialogToggled.
    let click_bounds = cx
        .world()
        .presentation_input_bounds(items[0].stable_id())
        .unwrap();
    let click_pt = (
        click_bounds.x + click_bounds.width * 0.4,
        click_bounds.y + click_bounds.height * 0.5,
    );
    now_ms += 20;
    input
        .dispatch_at(
            &mut cx,
            doc,
            &pointer_gesture(PointerPhase::Down, click_pt.0, click_pt.1),
            Duration::from_millis(now_ms),
        )
        .unwrap();
    now_ms += 20;
    input
        .dispatch_at(
            &mut cx,
            doc,
            &pointer_gesture(PointerPhase::Up, click_pt.0, click_pt.1),
            Duration::from_millis(now_ms),
        )
        .unwrap();
    assert!(!cx.read(menu, |m| m.open).unwrap());
    assert_eq!(*dismissed.lock().unwrap(), 1);

    // Reopening resets scroll back to 0.
    cx.update_component(menu, |m, _| m.open = true).unwrap();
    cx.activate_overlay(host, menu).unwrap();
    cx.layout_document(doc, viewport).unwrap();
    assert_eq!(cx.world().scroll_offset(port).unwrap().y, 0.0);
}

#[test]
fn anchored_action_menu_wants_child_reproject_and_resets_scroll_on_dynamic_switch() {
    #[derive(Clone, PartialEq)]
    struct Row {
        id: u32,
        label: String,
        switch: bool,
    }

    let mut cx = AppContext::new();
    let doc = DocumentId::new(1).unwrap();
    let viewport = LayoutViewport::new(480.0, 260.0);
    let host = cx.create_component(doc, crate::OverlayHost::new()).unwrap();
    let menu_ref = std::cell::Cell::new(None);

    let _ = cx
        .mount_view(host.stable_id(), || {
            let sig = signal(
                (0..30)
                    .map(|i| Row {
                        id: i,
                        label: if i == 10 {
                            "Switch ›".into()
                        } else {
                            format!("Item {i}")
                        },
                        switch: i == 10,
                    })
                    .collect::<Vec<_>>(),
            );
            let menu = entity_ref::<crate::AnchoredActionMenu>();
            menu_ref.set(Some(menu));
            let view = widget(crate::AnchoredActionMenu::new(80.0, 40.0))
                .entity_ref(menu)
                .children(each(
                    sig,
                    |r: &Row| r.id,
                    move |r: Row| {
                        let switch = r.switch;
                        widget(ActionMenuItem::new(r.label.clone()).keep_open(switch)).on(
                            move |_: &Activate| {
                                if switch {
                                    // Keep key 0 in common so reset proves pending_keep_open
                                    // survived and AnchoredActionMenu::wants_child_reproject fired.
                                    let mut next = vec![Row {
                                        id: 0,
                                        label: "‹ Back".into(),
                                        switch: false,
                                    }];
                                    next.extend((100..130).map(|j| Row {
                                        id: j,
                                        label: format!("Sub {j}"),
                                        switch: false,
                                    }));
                                    sig.set(next);
                                }
                            },
                        )
                    },
                ));
            with_refs(view, menu)
        })
        .unwrap();

    let menu = menu_ref
        .get()
        .and_then(|r| r.get())
        .expect("anchored menu mounted");
    cx.activate_overlay(host, menu).unwrap();
    cx.layout_document(doc, viewport).unwrap();

    let port = cx
        .menu_scroll_port(menu.stable_id())
        .expect("anchored menu scroll_port");
    let port_entity = Entity::<crate::ScrollView>::from_stable_id(port);
    cx.scroll_to(port_entity, crate::ScrollOffset { x: 0.0, y: 120.0 })
        .unwrap();
    cx.layout_document(doc, viewport).unwrap();
    assert!((cx.world().scroll_offset(port).unwrap().y - 120.0).abs() < 1.0);

    let switch_id = cx
        .world()
        .node(port)
        .unwrap()
        .children
        .iter()
        .copied()
        .find(|&id| {
            cx.world()
                .widget_visual_as::<crate::ActionMenuItemVisual>(id)
                .is_some_and(|v| v.label.as_ref() == "Switch ›")
        })
        .expect("switch item inside scroll_port");
    assert!(cx.activate_node(switch_id).unwrap());
    cx.flush_reactive().unwrap();
    cx.layout_document(doc, viewport).unwrap();

    assert!(cx.read(menu, |m| m.open).unwrap());
    assert_eq!(
        cx.world().scroll_offset(port).unwrap().y,
        0.0,
        "AnchoredActionMenu must reproject on child list update and reset scroll to 0"
    );
    assert_eq!(cx.world().node(port).unwrap().children.len(), 31);
}

#[test]
fn keep_open_pending_reset_clears_after_noop_flush_and_survives_multi_round_effect() {
    #[derive(Clone, PartialEq)]
    struct Row {
        id: u32,
        label: String,
        kind: u8, // 0 = keep_open no-op, 1 = keep_open triggers round-2 watch_effect, 2 = plain
    }

    let mut cx = AppContext::new();
    let doc = DocumentId::new(1).unwrap();
    let viewport = LayoutViewport::new(640.0, 480.0);
    let root = cx.create_component(doc, Stack::column(0.0)).unwrap();
    let rows_sig = std::cell::Cell::new(None);
    let menu_ref = std::cell::Cell::new(None);

    let _ = cx
        .mount_view(root.stable_id(), || {
            let initial: Vec<Row> = (0..26)
                .map(|i| Row {
                    id: i,
                    label: match i {
                        2 => "No-op KeepOpen".into(),
                        3 => "MultiRound Submenu".into(),
                        _ => format!("Row {i}"),
                    },
                    kind: match i {
                        2 => 0,
                        3 => 1,
                        _ => 2,
                    },
                })
                .collect();
            let sig = signal(initial);
            let round1_trigger = signal(0u32);
            rows_sig.set(Some(sig));
            watch_effect(move || {
                if round1_trigger.get() > 0 {
                    // Preserve key 0 so replaced_all is false: only pending_keep_open resets scroll.
                    let mut next = vec![Row {
                        id: 0,
                        label: "Row 0".into(),
                        kind: 2,
                    }];
                    next.extend((200..228).map(|j| Row {
                        id: j,
                        label: format!("Round2 {j}"),
                        kind: 2,
                    }));
                    sig.set(next);
                }
            });
            let menu = entity_ref::<ActionMenu>();
            menu_ref.set(Some(menu));
            let badge = text(move || format!("rev {}", round1_trigger.get()));
            let menu_view = action_menu("菜单").entity_ref(menu).children(each(
                sig,
                |r: &Row| r.id,
                move |r: Row| {
                    let kind = r.kind;
                    widget(ActionMenuItem::new(r.label.clone()).keep_open(kind != 2)).on(
                        move |_: &Activate| {
                            if kind == 1 {
                                round1_trigger.set(1);
                            }
                        },
                    )
                },
            ));
            with_refs((badge, menu_view), menu)
        })
        .unwrap();

    let sig = rows_sig.get().unwrap();
    let menu = menu_ref.get().and_then(|r| r.get()).unwrap();
    cx.toggle_action_menu(menu).unwrap();
    cx.layout_document(doc, viewport).unwrap();
    let port = cx.menu_scroll_port(menu.stable_id()).unwrap();
    let port_entity = Entity::<crate::ScrollView>::from_stable_id(port);
    cx.scroll_to(port_entity, crate::ScrollOffset { x: 0.0, y: 110.0 })
        .unwrap();
    cx.layout_document(doc, viewport).unwrap();

    // 1. Activate keep_open no-op (produces no reactive work at all), then flush_reactive().
    let items = cx.action_menu_items(menu);
    assert!(cx.activate_node(items[2]).unwrap());
    cx.flush_reactive().unwrap();
    // Subsequent partial list edit (removing 1 tail row) must NOT see stale pending_keep_open.
    sig.update(|rows| {
        rows.pop();
    });
    cx.flush_reactive().unwrap();
    cx.layout_document(doc, viewport).unwrap();
    assert!(
        cx.world().scroll_offset(port).unwrap().y > 70.0,
        "no-op keep_open must clear pending reset before later partial list edit"
    );

    // 2. Activate keep_open triggering round-1 patch_bound_nodes + round-2 watch_effect.
    let items = cx.action_menu_items(menu);
    assert!(cx.activate_node(items[3]).unwrap());
    cx.flush_reactive().unwrap();
    cx.layout_document(doc, viewport).unwrap();
    assert_eq!(
        cx.world().scroll_offset(port).unwrap().y,
        0.0,
        "multi-round watch_effect submenu switch must still reset scroll to top"
    );
}

#[test]
fn scrollable_menus_reserve_scrollbar_lane_without_narrowing_short_menus() {
    let viewport = LayoutViewport::new(480.0, 240.0);
    let build = |count: u32| {
        let mut cx = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        let host = cx.create_component(doc, crate::OverlayHost::new()).unwrap();
        let list = std::cell::Cell::new(None);
        let menu_ref = std::cell::Cell::new(None);
        let items_vec: Vec<u32> = (0..count).collect();
        let _ = cx
            .mount_view(host.stable_id(), || {
                let sig = signal(items_vec);
                list.set(Some(sig));
                let menu = entity_ref::<crate::AnchoredActionMenu>();
                menu_ref.set(Some(menu));
                let view = widget(crate::AnchoredActionMenu::new(80.0, 20.0))
                    .entity_ref(menu)
                    .children(each(
                        sig,
                        |i: &u32| *i,
                        move |i: u32| {
                            widget(
                                ActionMenuItem::new(format!("Item {i}"))
                                    .hint(format!("ParamAngle{i}")),
                            )
                        },
                    ));
                with_refs(view, menu)
            })
            .unwrap();
        let menu = menu_ref.get().and_then(|r| r.get()).unwrap();
        cx.activate_overlay(host, menu).unwrap();
        cx.layout_document(doc, viewport).unwrap();
        (cx, doc, menu, list.get().unwrap())
    };

    // Overflowing AnchoredActionMenu narrows rows by reserved_gutter and clears bar.lane + hint.
    let (mut cx, doc, menu, list) = build(30);
    let port = cx.menu_scroll_port(menu.stable_id()).unwrap();
    let port_box = cx.world().layout_box(port).unwrap();
    let first_id = cx.world().node(port).unwrap().children[0];
    let first_box = cx.world().layout_box(first_id).unwrap();
    let bars = cx
        .world()
        .scrollbar_bars(port)
        .expect("overflowing menu has scrollbar");
    let vertical_bar = bars.vertical.expect("vertical scrollbar present");
    let expected_reserve = cx.world().theme_metrics().scrollbar.reserved_gutter();
    assert!(
        (port_box.width - first_box.width - expected_reserve).abs() < 0.01,
        "overflowing rows should shrink by reserved_gutter {expected_reserve}: port={port_box:?} row={first_box:?}"
    );
    assert!(
        first_box.x + first_box.width <= vertical_bar.lane.x + 0.01,
        "row {first_box:?} must stay left of vertical bar lane {:?}",
        vertical_bar.lane
    );
    let geom = cx
        .world()
        .action_menu_item_geometry(first_id)
        .expect("ActionMenuItem geometry");
    let hint = geom.hint.expect("hint text");
    assert!(
        hint.bounds.x + hint.bounds.width < vertical_bar.lane.x,
        "hint {:?} must clear bar.lane {:?}",
        hint.bounds,
        vertical_bar.lane
    );

    // Triggered overflowing ActionMenu clears bar.lane too.
    let mut f = Fixture::new(30);
    f.cx.toggle_action_menu(f.menu).unwrap();
    f.cx.layout_document(f.doc, LayoutViewport::new(480.0, 240.0))
        .unwrap();
    let trig_port = f.cx.menu_scroll_port(f.menu.stable_id()).unwrap();
    let trig_port_box = f.cx.world().layout_box(trig_port).unwrap();
    let first_item = f.items()[0];
    let trig_item_box = f.cx.world().layout_box(first_item).unwrap();
    let trig_bar =
        f.cx.world()
            .scrollbar_bars(trig_port)
            .unwrap()
            .vertical
            .unwrap();
    assert!(
        trig_item_box.x + trig_item_box.width <= trig_bar.lane.x + 0.01
            && (trig_port_box.width - trig_item_box.width - expected_reserve).abs() < 0.01
    );

    // Shrinking back to 3 items restores full width without narrowing, matching cold layout.
    list.set(vec![0, 1, 2]);
    cx.flush_reactive().unwrap();
    cx.layout_document(doc, viewport).unwrap();
    let shrunk_port_box = cx.world().layout_box(port).unwrap();
    let shrunk_first_box = cx
        .world()
        .layout_box(cx.world().node(port).unwrap().children[0])
        .unwrap();
    assert!(cx.world().scrollbar_bars(port).is_none());
    assert!(
        (shrunk_port_box.width - shrunk_first_box.width).abs() < 0.01,
        "non-overflowing menu rows must keep full port width: port={shrunk_port_box:?} row={shrunk_first_box:?}"
    );

    let (cold_cx, _cold_doc, cold_menu, _) = build(3);
    let cold_port = cold_cx.menu_scroll_port(cold_menu.stable_id()).unwrap();
    let cold_first_box = cold_cx
        .world()
        .layout_box(cold_cx.world().node(cold_port).unwrap().children[0])
        .unwrap();
    assert_eq!(shrunk_first_box.width, cold_first_box.width);
}

#[test]
fn unstyled_rounded_scroll_port_omits_root_quad_while_styled_scroll_view_keeps_it() {
    let mut f = Fixture::new(2);
    f.cx.toggle_action_menu(f.menu).unwrap();
    f.cx.layout_document(f.doc, LayoutViewport::new(480.0, 240.0))
        .unwrap();
    let port = f.cx.menu_scroll_port(f.menu.stable_id()).unwrap();
    let extracted = f.cx.world().extract_nodes(&[port]);
    let port_paint = extracted[0]
        .widget_paint
        .as_deref()
        .expect("scroll port widget_paint");
    assert_eq!(port_paint.root_paint, crate::RootSurfacePaint::None);

    let mut styled = crate::ScrollView::new(crate::ScrollAxes::Vertical);
    styled
        .style
        .set_background(Some(nana_ui_core::SemanticColorRole::Surface));
    let styled_node = f.cx.create_component(f.doc, styled).unwrap();
    f.cx.layout_document(f.doc, LayoutViewport::new(480.0, 240.0))
        .unwrap();
    let styled_extracted = f.cx.world().extract_nodes(&[styled_node.stable_id()]);
    let styled_paint = styled_extracted[0]
        .widget_paint
        .as_deref()
        .expect("styled scroll view widget_paint");
    assert_eq!(styled_paint.root_paint, crate::RootSurfacePaint::Style);
}
