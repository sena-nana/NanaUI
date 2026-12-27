//! What hangs from a box follows it when an ancestor only moves: the box
//! itself keeps its place in that ancestor, so nothing at it changed.
#![cfg(test)]

use std::time::Duration;

use nana_ui_core::{DisplaySpec, LengthSpec, TooltipConfig, TooltipPlacement};

use super::reflow_oracle::{bundled_face_shaper, product_frame, resize_frame};
use crate::{
    ActionMenu, ActionMenuItem, AppContext, DocumentId, Entity, IconButton, LayoutBox,
    LayoutViewport, NanaTextEngineShaper, Popover, Select, SelectOption, StableNodeId, Stack,
};

fn document() -> DocumentId {
    DocumentId::new(1).unwrap()
}

/// What `fill` adds stands in a wrapper of its own size at the end of a row across
/// the window, below a spacer: a narrower window and a taller spacer each
/// move the wrapper and leave everything in it alone.
struct Page {
    cx: AppContext,
    shaper: NanaTextEngineShaper,
    spacer: Entity<Stack>,
    width: f32,
}

impl Page {
    fn new(width: f32, fill: impl FnOnce(&mut AppContext, Entity<Stack>)) -> Self {
        let mut cx = AppContext::new();
        let page = cx
            .create_component(document(), Stack::column(0.0).width(LengthSpec::Fill))
            .unwrap();
        let spacer = cx
            .create_component(document(), Stack::column(0.0).height(LengthSpec::Px(10.0)))
            .unwrap();
        let row = cx
            .create_component(document(), Stack::row(0.0).width(LengthSpec::Fill))
            .unwrap();
        let rest = cx
            .create_component(document(), Stack::column(0.0).grow(1.0))
            .unwrap();
        let outer = cx.create_component(document(), Stack::row(0.0)).unwrap();
        let wrapper = cx.create_component(document(), Stack::row(0.0)).unwrap();
        cx.append_child(page, spacer).unwrap();
        cx.append_child(page, row).unwrap();
        cx.append_child(row, rest).unwrap();
        cx.append_child(row, outer).unwrap();
        cx.append_child(outer, wrapper).unwrap();
        fill(&mut cx, wrapper);
        let mut page = Self {
            cx,
            shaper: bundled_face_shaper(),
            spacer,
            width,
        };
        page.frame();
        page
    }

    fn viewport(&self) -> LayoutViewport {
        LayoutViewport::new(self.width, 600.0)
    }

    fn frame(&mut self) {
        let viewport = self.viewport();
        product_frame(&mut self.cx, document(), viewport, &mut self.shaper);
    }

    fn resize(&mut self, width: f32) {
        self.width = width;
        let viewport = self.viewport();
        resize_frame(&mut self.cx, document(), viewport, &mut self.shaper);
    }

    fn push_down(&mut self, height: f32) {
        self.cx
            .update_component(self.spacer, |spacer, _| {
                *spacer = Stack::column(0.0).height(LengthSpec::Px(height));
            })
            .unwrap();
        self.frame();
    }

    fn at(&self, id: StableNodeId) -> LayoutBox {
        self.cx.world().layout_box(id).unwrap()
    }
}

fn toggle(page: &mut Page, menu: StableNodeId) {
    page.cx
        .toggle_action_menu(Entity::from_stable_id(menu))
        .unwrap();
    page.frame();
}

fn menu_page(width: f32) -> (Page, StableNodeId, StableNodeId) {
    let mut ids = None;
    let page = Page::new(width, |cx, wrapper| {
        let menu = cx
            .create_component(document(), ActionMenu::new().trigger("More"))
            .unwrap();
        let item = cx
            .create_component(document(), ActionMenuItem::new("Rename"))
            .unwrap();
        cx.append_child(menu, item).unwrap();
        cx.append_child(wrapper, menu).unwrap();
        ids = Some([menu.stable_id(), item.stable_id()]);
    });
    let [menu, item] = ids.unwrap();
    (page, menu, item)
}

/// Where the item stands in a window that always had this width.
fn fresh_item(width: f32) -> LayoutBox {
    let (mut page, menu, item) = menu_page(width);
    toggle(&mut page, menu);
    page.at(item)
}

#[test]
fn an_open_menu_follows_its_trigger_through_a_resize() {
    let (mut page, menu, item) = menu_page(1280.0);
    toggle(&mut page, menu);
    for width in [560.0, 900.0] {
        page.resize(width);
        assert_eq!(page.at(item), fresh_item(width));
    }
}

#[test]
fn a_menu_opens_at_its_trigger_after_a_resize() {
    // While the exit plays, and once it is over.
    for wait in [Duration::ZERO, Duration::from_secs(10)] {
        let (mut page, menu, item) = menu_page(1280.0);
        toggle(&mut page, menu);
        toggle(&mut page, menu);
        page.cx.advance_animations(wait);
        page.resize(560.0);
        toggle(&mut page, menu);
        assert_eq!(page.at(item), fresh_item(560.0));
    }
}

#[test]
fn an_open_menu_follows_its_trigger_when_what_is_above_it_grows() {
    let (mut page, menu, item) = menu_page(800.0);
    toggle(&mut page, menu);
    let before = page.at(item);
    page.push_down(60.0);
    let after = page.at(item);
    assert_eq!((after.x, after.y), (before.x, before.y + 50.0));
}

/// A popover with an action menu among its content: popover, menu, item.
fn add_nested(cx: &mut AppContext, parent: Entity<Stack>, open: bool) -> [StableNodeId; 3] {
    let popover = cx
        .create_component(document(), Popover::new().trigger("Filter").open(open))
        .unwrap();
    let content = cx.create_component(document(), Stack::row(0.0)).unwrap();
    let menu = cx
        .create_component(document(), ActionMenu::new().trigger("More"))
        .unwrap();
    let item = cx
        .create_component(document(), ActionMenuItem::new("Rename"))
        .unwrap();
    cx.append_child(menu, item).unwrap();
    cx.append_child(content, menu).unwrap();
    cx.append_child(popover, content).unwrap();
    cx.append_child(parent, popover).unwrap();
    [popover.stable_id(), menu.stable_id(), item.stable_id()]
}

#[test]
fn a_menu_inside_an_open_popover_follows_with_it() {
    let mut ids = None;
    let mut page = Page::new(1280.0, |cx, wrapper| {
        ids = Some(add_nested(cx, wrapper, true))
    });
    let [_, menu, item] = ids.unwrap();
    page.cx.advance_animations(Duration::from_secs(10));
    toggle(&mut page, menu);
    let before = [menu, item].map(|id| page.at(id));
    page.push_down(60.0);
    for (id, before) in [menu, item].into_iter().zip(before) {
        assert_eq!(page.at(id).y, before.y + 50.0);
    }
}

#[test]
fn a_menu_without_a_box_has_no_items() {
    let (mut page, menu, item) = menu_page(1280.0);
    toggle(&mut page, menu);
    let wrapper = page.cx.world().parent_id(menu).unwrap();
    page.cx
        .update_component(Entity::<Stack>::from_stable_id(wrapper), |wrapper, _| {
            wrapper.layout_mut().display = Some(DisplaySpec::None);
        })
        .unwrap();
    page.frame();
    assert_eq!((page.at(item).width, page.at(item).height), (0.0, 0.0));

    // And with the popover it was in closed for good.
    let mut ids = None;
    let mut page = Page::new(1280.0, |cx, wrapper| {
        ids = Some(add_nested(cx, wrapper, true))
    });
    let [popover, menu, item] = ids.unwrap();
    toggle(&mut page, menu);
    page.cx
        .update_component(Entity::<Popover>::from_stable_id(popover), |popover, _| {
            popover.open = false;
        })
        .unwrap();
    page.frame();
    page.cx.advance_animations(Duration::from_secs(10));
    page.frame();
    assert_eq!((page.at(item).width, page.at(item).height), (0.0, 0.0));
}

#[test]
fn items_that_waited_for_a_later_slice_wait_no_more_once_placed() {
    let mut ids = Vec::new();
    let mut page = Page::new(1280.0, |cx, wrapper| {
        for _ in 0..2 {
            let row = cx.create_component(document(), Stack::row(0.0)).unwrap();
            cx.append_child(wrapper, row).unwrap();
            ids.push(add_nested(cx, row, false));
        }
    });
    page.cx
        .set_layout_slice_budget(Some(crate::LayoutSliceBudget {
            placement_nodes: Some(1),
            time: None,
        }));
    let open = |page: &mut Page, popover: StableNodeId| {
        page.cx
            .update_component(Entity::<Popover>::from_stable_id(popover), |popover, _| {
                popover.open = true;
            })
            .unwrap();
    };
    toggle(&mut page, ids[1][1]);
    open(&mut page, ids[1][0]);
    page.frame();
    open(&mut page, ids[0][0]);
    page.resize(900.0);
    let [_, menu, item] = ids[1].map(|id| page.at(id));
    assert!(item.width > 0.0 && item.y >= menu.y + menu.height);
}

#[test]
#[should_panic(expected = "InvalidLayout")]
fn a_menu_at_no_place_at_all_is_an_error() {
    let (mut page, menu, _) = menu_page(1280.0);
    toggle(&mut page, menu);
    let wrapper = page.cx.world().parent_id(menu).unwrap();
    page.cx
        .update_component(Entity::<Stack>::from_stable_id(wrapper), |wrapper, _| {
            wrapper.layout_mut().margin_left = Some(LengthSpec::Px(f32::NAN));
        })
        .unwrap();
    page.frame();
}

#[test]
fn a_pinned_tooltip_follows_its_target() {
    let mut target = None;
    let config = TooltipConfig {
        placement: TooltipPlacement::Bottom,
        delay_ms: 0,
        ..TooltipConfig::default()
    };
    let mut page = Page::new(1280.0, |cx, wrapper| {
        let button = cx
            .create_component(
                document(),
                IconButton::new(crate::Icons::About, "Save").tooltip("Saves", config),
            )
            .unwrap();
        cx.append_child(wrapper, button).unwrap();
        target = Some(button);
    });
    let target = target.unwrap();
    let tooltip = page.cx.icon_button_tooltip(target).unwrap().unwrap();
    assert!(page.cx.pin_tooltip(target.stable_id(), true).unwrap());
    page.frame();
    let below = |page: &Page| {
        let (tip, target) = (page.at(tooltip.stable_id()), page.at(target.stable_id()));
        (tip.x + tip.width - target.x, tip.y - target.y)
    };
    let gap = below(&page);
    page.push_down(60.0);
    assert_eq!(below(&page), gap);
    page.resize(560.0);
    assert_eq!(below(&page), gap);
}

#[test]
fn an_open_select_list_follows_its_field() {
    let mut select = None;
    let mut page = Page::new(1280.0, |cx, wrapper| {
        let options = ["One", "Two"].map(|name| SelectOption::new(name, name));
        let field = cx
            .create_component(document(), Select::new(Some("One")).options(options))
            .unwrap();
        cx.append_child(wrapper, field).unwrap();
        select = Some(field);
    });
    let select = select.unwrap();
    page.cx.toggle_select(select).unwrap();
    page.frame();
    page.resize(560.0);
    page.push_down(60.0);
    let list = page.cx.open_select_menu(select.stable_id()).unwrap();
    let field = page.at(select.stable_id());
    assert_eq!(
        (list.surface.x, list.surface.y),
        (field.x, field.y + field.height)
    );
}
