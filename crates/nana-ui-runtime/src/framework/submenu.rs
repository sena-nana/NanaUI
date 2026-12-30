//! Menus that open beside a row of another menu ([`ActionMenu::submenu`]),
//! and what puts a pointer menu away because its anchor went stale
//! ([`crate::MenuDismissOn`]).
//!
//! A submenu is an ordinary nested [`ActionMenu`]; this module adds the
//! behaviour of a row: resting on it opens it, moving to another row of the
//! same menu closes it unless the pointer is heading for the open surface
//! ([`SubmenuAim`]), and a level closes together with the menu it hangs from.

use std::time::Duration;

use super::{AppContext, FrameworkError, NodeSideMap};
use crate::submenu_aim::SubmenuAim;
use crate::{
    ActionMenu, ActionMenuItem, AnchoredActionMenu, DocumentId, Entity, LayoutViewport,
    MenuDismissOn, Popover, PopoverClosed, PopoverToggled, StableNodeId,
};

/// An open submenu and the pointer on its way to it.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SubmenuHold {
    /// Where the pointer was at its last move.
    last: Option<(f32, f32)>,
    aim: Option<SubmenuAim>,
    /// The row of the owner the pointer rests on while it aims.
    waiting: Option<StableNodeId>,
}

/// An open [`AnchoredActionMenu`] that closes by itself.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DismissWatch(MenuDismissOn);

impl AppContext {
    fn submenu_holds(&self) -> impl Iterator<Item = (StableNodeId, SubmenuHold)> + '_ {
        self.component_lifecycle
            .table::<NodeSideMap<SubmenuHold>>()
            .into_iter()
            .flat_map(|holds| holds.0.iter().map(|(id, hold)| (*id, *hold)))
    }

    fn submenu_hold_mut(&mut self, id: StableNodeId) -> Option<&mut SubmenuHold> {
        self.component_lifecycle
            .table_mut::<NodeSideMap<SubmenuHold>>()
            .get_mut(&id)
    }

    /// Whether `id` is the row of a menu nested in another
    /// ([`ActionMenu::submenu`]).
    pub(crate) fn is_submenu(&self, id: StableNodeId) -> bool {
        self.action_menu_ref(id).is_some_and(|menu| menu.submenu)
    }

    fn action_menu_ref(&self, id: StableNodeId) -> Option<&ActionMenu> {
        self.store
            .views
            .get(&id)
            .and_then(|view| view.downcast_ref::<ActionMenu>())
    }

    /// Whether `node` is in the menu `submenu`'s row belongs to.
    pub(crate) fn owner_menu_holds(&self, submenu: StableNodeId, node: StableNodeId) -> bool {
        self.owning_menu_id(submenu)
            .is_some_and(|owner| self.world.is_descendant_or_self(node, owner))
    }

    /// The menus some submenu is open from, however deep it is.
    pub(crate) fn menus_with_open_submenus(&self) -> Vec<StableNodeId> {
        let mut holders = Vec::new();
        for (id, _) in self.submenu_holds() {
            let mut from = id;
            while let Some(owner) = self.owning_menu_id(from) {
                holders.push(owner);
                if !self.is_submenu(owner) {
                    break;
                }
                from = owner;
            }
        }
        holders
    }

    /// The row of a menu under a pointer at `(x, y)` whose hit is `target`,
    /// and the menu it belongs to. The surface around the rows is no row.
    fn menu_row_at(
        &self,
        target: StableNodeId,
        x: f32,
        y: f32,
    ) -> Option<(StableNodeId, StableNodeId)> {
        let mut current = Some(target);
        while let Some(id) = current {
            if self.view_is::<ActionMenuItem>(id)
                || (id == target
                    && self.is_submenu(id)
                    && !self.world.hanging_surface_contains(id, x, y))
            {
                return Some((id, self.owning_menu_id(id)?));
            }
            if self.view_is::<ActionMenu>(id)
                || self.view_is::<Popover>(id)
                || self.view_is::<AnchoredActionMenu>(id)
            {
                return None;
            }
            current = self.world.parent_id(id);
        }
        None
    }

    /// The pointer moved: open the submenu whose row it is on, and close the
    /// ones whose menu it is on another row of. Returns whether a menu
    /// changed.
    pub(crate) fn hover_submenus(
        &mut self,
        document: DocumentId,
        target: Option<StableNodeId>,
        x: f32,
        y: f32,
        now: Duration,
    ) -> Result<bool, FrameworkError> {
        let row = target.and_then(|target| self.menu_row_at(target, x, y));
        let enters = row.filter(|(row, _)| self.is_submenu(*row));
        let open: Vec<_> = self
            .submenu_holds()
            .filter(|(id, _)| self.world.document_of(*id) == Some(document))
            .collect();
        if open.is_empty() && enters.is_none() {
            return Ok(false);
        }
        let mut changed = false;
        // The row waits while the pointer aims at a submenu beside it.
        let mut waits = false;
        for (id, mut hold) in open {
            let within = target.is_some_and(|target| self.world.is_descendant_or_self(target, id));
            let sibling = row.filter(|(_, owner)| self.owning_menu_id(id) == Some(*owner));
            if within {
                hold.aim = None;
                hold.waiting = None;
            } else {
                if hold.aim.is_none()
                    && sibling.is_some()
                    && let Some(last) = hold.last
                {
                    hold.aim = crate::popover::hanging_surface(&self.world, id)
                        .map(|surface| SubmenuAim::begin(last, surface, now));
                }
                hold.aim = hold
                    .aim
                    .and_then(|mut aim| aim.track((x, y), now).then_some(aim));
                hold.waiting = hold.aim.and(sibling).map(|(row, _)| row);
                if sibling.is_some() {
                    if hold.aim.is_none() {
                        changed |= self.set_submenu_open(id, false)?;
                    } else {
                        waits = true;
                    }
                }
            }
            hold.last = Some((x, y));
            if let Some(held) = self.submenu_hold_mut(id) {
                *held = hold;
            }
        }
        if let Some((row, _)) = enters
            && !waits
        {
            changed |= self.set_submenu_open(row, true)?;
            if let Some(hold) = self.submenu_hold_mut(row) {
                hold.last = Some((x, y));
            }
        }
        Ok(changed)
    }

    /// The next time a pointer resting short of a submenu gives it up.
    pub(crate) fn submenu_aim_deadline(&self) -> Option<Duration> {
        self.submenu_holds()
            .filter(|(id, _)| self.world.is_mounted(*id))
            .filter_map(|(_, hold)| hold.aim.map(|aim| aim.until()))
            .min()
    }

    /// Give up the aims that ran out by `now`: the row under the pointer
    /// takes over. Returns the menus that changed.
    pub(crate) fn settle_submenu_aims(&mut self, now: Duration) -> Vec<StableNodeId> {
        let due: Vec<_> = self
            .submenu_holds()
            .filter(|(_, hold)| hold.aim.is_some_and(|aim| aim.until() <= now))
            .collect();
        let mut changed = Vec::new();
        for (id, hold) in due {
            if let Some(held) = self.submenu_hold_mut(id) {
                held.aim = None;
                held.waiting = None;
            }
            let Some(row) = hold.waiting.filter(|row| self.world.is_mounted(*row)) else {
                continue;
            };
            if self.set_submenu_open(id, false).unwrap_or(false) {
                changed.push(id);
            }
            if self.is_submenu(row) && self.set_submenu_open(row, true).unwrap_or(false) {
                changed.push(row);
            }
        }
        changed
    }

    /// Open or close the submenu `id`. A disabled one does not open. Returns
    /// whether it changed.
    fn set_submenu_open(&mut self, id: StableNodeId, open: bool) -> Result<bool, FrameworkError> {
        let Some(entity) = self.view_entity::<ActionMenu>(id) else {
            return Ok(false);
        };
        if self.read(entity, |menu| {
            menu.popover.open == open || (open && menu.disabled)
        })? {
            return Ok(false);
        }
        self.update_component(entity, |menu, cx| {
            menu.popover.open = open;
            cx.emit(PopoverToggled { open });
            if !open {
                cx.emit(PopoverClosed);
            }
        })?;
        Ok(true)
    }

    /// Enter, Space or an assistive click on a menu's trigger: a menu button
    /// toggles; a submenu's row opens and its first item takes focus.
    pub(crate) fn activate_action_menu(
        &mut self,
        entity: Entity<ActionMenu>,
    ) -> Result<bool, FrameworkError> {
        if self.is_submenu(entity.stable_id()) {
            return self.enter_submenu(entity.stable_id());
        }
        self.toggle_action_menu(entity)
    }

    /// A press on a submenu's row opens it, and leaves it open: the pointer
    /// that rested there already did.
    pub(crate) fn press_submenu(&mut self, id: StableNodeId) -> Result<bool, FrameworkError> {
        self.close_sibling_submenus(id)?;
        self.set_submenu_open(id, true)
    }

    fn enter_submenu(&mut self, id: StableNodeId) -> Result<bool, FrameworkError> {
        self.press_submenu(id)?;
        let menu = Entity::<ActionMenu>::from_stable_id(id);
        if !self.read(menu, |menu| menu.popover.open)? {
            return Ok(false);
        }
        if let Some(document) = self.world.document_of(id)
            && let Some(first) = self.reachable_action_menu_items(menu).first().copied()
        {
            self.focus_menu_stop(document, first)?;
        }
        Ok(true)
    }

    /// Close the submenus open from the menu `row` is in, but not `row`'s own.
    pub(crate) fn close_sibling_submenus(
        &mut self,
        row: StableNodeId,
    ) -> Result<(), FrameworkError> {
        let owner = self.owning_menu_id(row);
        self.close_submenus(|cx, id| id != row && cx.owning_menu_id(id) == owner)
    }

    fn close_submenus(
        &mut self,
        which: impl Fn(&Self, StableNodeId) -> bool,
    ) -> Result<(), FrameworkError> {
        let open: Vec<_> = self
            .submenu_holds()
            .map(|(id, _)| id)
            .filter(|id| which(self, *id))
            .collect();
        for id in open {
            self.set_submenu_open(id, false)?;
        }
        Ok(())
    }

    /// `menu` opened or closed: a submenu that opened is tracked, and one
    /// that closed takes the submenus open from it along, so that they are
    /// not still open the next time.
    pub(crate) fn settle_submenus_of(
        &mut self,
        menu: StableNodeId,
        open: bool,
    ) -> Result<(), FrameworkError> {
        let nested = self.is_submenu(menu);
        if open {
            if nested {
                self.component_lifecycle
                    .table_mut::<NodeSideMap<SubmenuHold>>()
                    .entry(menu)
                    .or_default();
            }
            return Ok(());
        }
        if self.submenu_holds().next().is_none() {
            return Ok(());
        }
        self.component_lifecycle
            .table_mut::<NodeSideMap<SubmenuHold>>()
            .remove(&menu);
        self.close_submenus(|cx, id| cx.owning_menu_id(id) == Some(menu))
    }

    /// Right Arrow on a submenu's row opens it and enters it; Left Arrow in
    /// an open submenu closes that level and goes back to its row. Returns
    /// whether the key was a submenu's.
    pub(crate) fn navigate_submenu(
        &mut self,
        document: DocumentId,
        key: &str,
    ) -> Result<bool, FrameworkError> {
        if !matches!(key, "ArrowLeft" | "ArrowRight")
            || self.world.focused_text_input(document).is_some()
        {
            return Ok(false);
        }
        let Some(focused) = self.world.focused(document) else {
            return Ok(false);
        };
        let row = self.is_submenu(focused);
        if key == "ArrowRight" {
            return if row {
                self.enter_submenu(focused)
            } else {
                Ok(false)
            };
        }
        let from = if row {
            self.world.parent_id(focused)
        } else {
            Some(focused)
        };
        let Some(menu) = from
            .and_then(|from| self.open_action_menu_of(from))
            .map(|menu| menu.stable_id())
            .filter(|menu| self.is_submenu(*menu))
        else {
            return Ok(false);
        };
        // Focus returns to the row as it closes around it.
        self.set_submenu_open(menu, false)
    }

    /// An [`AnchoredActionMenu`] was written: watch what closes it while it
    /// is open, and take its submenus along when it is not.
    pub(crate) fn settle_anchored_menu(
        &mut self,
        entity: Entity<AnchoredActionMenu>,
    ) -> Result<(), FrameworkError> {
        let (open, on) = self.read(entity, |menu| (menu.open, menu.dismiss_on))?;
        let id = entity.stable_id();
        if open && on != MenuDismissOn::NONE {
            self.component_lifecycle
                .table_mut::<NodeSideMap<DismissWatch>>()
                .insert(id, DismissWatch(on));
        } else if self.has_dismiss_watches() {
            self.component_lifecycle
                .table_mut::<NodeSideMap<DismissWatch>>()
                .remove(&id);
        }
        self.settle_submenus_of(id, open)
    }

    pub(crate) fn has_dismiss_watches(&self) -> bool {
        self.component_lifecycle
            .table::<NodeSideMap<DismissWatch>>()
            .is_some_and(|watches| !watches.0.is_empty())
    }

    fn dismiss_watched_menus(
        &mut self,
        document: DocumentId,
        which: impl Fn(&Self, StableNodeId, MenuDismissOn) -> bool,
    ) -> Result<(), FrameworkError> {
        let due: Vec<_> = self
            .component_lifecycle
            .table::<NodeSideMap<DismissWatch>>()
            .into_iter()
            .flat_map(|watches| watches.0.iter().map(|(id, watch)| (*id, watch.0)))
            .filter(|(id, on)| {
                self.world.document_of(*id) == Some(document) && which(self, *id, *on)
            })
            .map(|(id, _)| id)
            .collect();
        for id in due {
            self.dismiss_anchored_menu(Entity::from_stable_id(id))?;
        }
        Ok(())
    }

    /// `scroller` moved, or a wheel turned over it: menus that go with a
    /// scroll close, unless it is their own.
    pub(crate) fn dismiss_menus_on_scroll(
        &mut self,
        document: DocumentId,
        scroller: Option<StableNodeId>,
    ) -> Result<(), FrameworkError> {
        if !self.has_dismiss_watches() {
            return Ok(());
        }
        self.dismiss_watched_menus(document, |cx, menu, on| {
            on.scroll
                && !scroller.is_some_and(|scroller| cx.world.is_descendant_or_self(scroller, menu))
        })
    }

    /// The scroll container `scroller` changed its offset.
    pub(crate) fn dismiss_menus_scrolled(
        &mut self,
        scroller: StableNodeId,
    ) -> Result<(), FrameworkError> {
        match self.world.document_of(scroller) {
            Some(document) => self.dismiss_menus_on_scroll(document, Some(scroller)),
            None => Ok(()),
        }
    }

    /// `document` is about to be laid out at `viewport`: menus that go with
    /// a resize close when its size in whole logical pixels changed.
    pub(crate) fn dismiss_menus_on_resize(
        &mut self,
        document: DocumentId,
        viewport: LayoutViewport,
    ) -> Result<(), FrameworkError> {
        if !self.has_dismiss_watches() {
            return Ok(());
        }
        let size = |viewport: LayoutViewport| (viewport.width.round(), viewport.height.round());
        if self
            .world
            .document_viewport(document)
            .is_none_or(|previous| size(previous) == size(viewport))
        {
            return Ok(());
        }
        self.dismiss_watched_menus(document, |_, _, on| on.resize)
    }

    /// No window shows `document` with the keyboard focus any more.
    pub(crate) fn dismiss_menus_on_blur(
        &mut self,
        document: DocumentId,
    ) -> Result<(), FrameworkError> {
        self.dismiss_watched_menus(document, |_, _, on| on.blur)
    }
}
