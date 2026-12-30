//! Where focus goes once an overlay closes and the control it was opened from
//! cannot take it: gone, disabled, hidden, or a row of a menu that closed too.

use super::*;

/// One opened overlay's way back, kept while it is open and, once focus has
/// gone back, while focus stays there.
pub(super) struct FocusReturn {
    document: DocumentId,
    /// The host and the overlay open in it; `None` once focus went back.
    overlay: Option<(StableNodeId, StableNodeId)>,
    /// The node focus is to be on, or is on, after the overlay.
    target: StableNodeId,
    /// `target` as it was when the overlay opened, then what it stood in,
    /// from the inside out.
    trail: Vec<StableNodeId>,
    /// Nothing in `trail` could take focus last time: it is to have it as
    /// soon as something can.
    waiting: bool,
}

impl AppContext {
    /// Name the control the overlay open in `host` belongs to, for focus to
    /// go back to when it closes, in place of the one that had focus when it
    /// opened: a row right-clicked without taking focus, say. `None` leaves
    /// focus unset. Returns `false` when nothing is open in `host`.
    ///
    /// A node that cannot take focus at that time hands over to what is in
    /// it and what it stands in, as any opener does. To name one only for the
    /// case that nothing had focus, use
    /// [`Self::set_default_overlay_return_focus`].
    pub fn set_overlay_return_focus(
        &mut self,
        host: Entity<crate::OverlayHost>,
        node: Option<StableNodeId>,
    ) -> Result<bool, FrameworkError> {
        let state = self
            .world
            .overlay_host(host.id)
            .ok_or(FrameworkError::MissingView(host.id))?;
        let document = self
            .world
            .document_of(host.id)
            .ok_or(FrameworkError::MissingView(host.id))?;
        let Some(surface) = state
            .active
            .filter(|surface| !self.world.surface_closed(*surface))
        else {
            return Ok(false);
        };
        let mut mutations = MutationQueue::new();
        mutations.set_overlay_host(
            host.id,
            crate::OverlayHostState {
                restore_focus: node,
                ..state
            },
        );
        self.commit_mutations(mutations)?;
        let trail = node.map(|node| self.focus_trail(node)).unwrap_or_default();
        self.remember_focus_return(document, host.id, surface, trail);
        Ok(true)
    }

    /// [`Self::set_overlay_return_focus`] for an overlay that opened while
    /// nothing had focus: a menu or shortcut pressed on an unfocused page
    /// brings focus to `node`, or to the selected or first control in it.
    /// Returns `false`, changing nothing, when the overlay has an opener to
    /// go back to or nothing is open in `host`.
    pub fn set_default_overlay_return_focus(
        &mut self,
        host: Entity<crate::OverlayHost>,
        node: StableNodeId,
    ) -> Result<bool, FrameworkError> {
        if self.focus_return_of(host.id).is_some() {
            return Ok(false);
        }
        self.set_overlay_return_focus(host, Some(node))
    }

    /// Make `node` as far out as focus goes on its way back from an overlay
    /// opened inside it, or, with `false`, no longer so. While nothing in it
    /// can take focus (its list is being read again, the panel is collapsed),
    /// focus stays unset until something can, instead of going to the window's
    /// first control; it is given up once focus is put elsewhere. The
    /// innermost region around the opener counts, as of when the overlay
    /// opened. The declaration goes with the node.
    pub fn set_focus_return_region(
        &mut self,
        node: StableNodeId,
        region: bool,
    ) -> Result<(), FrameworkError> {
        if !self.world.contains(node) {
            return Err(FrameworkError::MissingView(node));
        }
        if region {
            self.lifecycle.focus_return_regions.insert(node);
        } else {
            self.lifecycle.focus_return_regions.remove(&node);
        }
        Ok(())
    }

    /// `from` and what it stands in, as far as its region goes. Inside an
    /// overlay the way on is that overlay's own: a dialog opened from a menu
    /// item goes back to what the menu was opened from.
    pub(super) fn focus_trail(&self, from: StableNodeId) -> Vec<StableNodeId> {
        let mut trail = Vec::new();
        let mut current = Some(from);
        let mut bounded = false;
        while let Some(node) = current {
            if !bounded {
                trail.push(node);
                bounded = self.lifecycle.focus_return_regions.contains(&node);
            }
            let parent = self.world.parent_id(node);
            if let Some(host) = parent
                && self.world.overlay_host(host).is_some()
            {
                if let Some(entry) = self.focus_return_of(host) {
                    trail.extend_from_slice(&entry.trail);
                }
                break;
            }
            current = parent;
        }
        trail
    }

    /// The trail of the overlay `host` shows, for one that replaces it.
    pub(super) fn overlay_focus_trail(&self, host: StableNodeId) -> Option<Vec<StableNodeId>> {
        self.focus_return_of(host).map(|entry| entry.trail.clone())
    }

    fn focus_return_of(&self, host: StableNodeId) -> Option<&FocusReturn> {
        self.component_lifecycle
            .focus_returns
            .iter()
            .find(|entry| entry.overlay.is_some_and(|(of, _)| of == host))
    }

    /// Keep `trail` for `surface`, just opened in `host`, in place of what
    /// the host had. An empty one keeps nothing: focus was nowhere.
    pub(super) fn remember_focus_return(
        &mut self,
        document: DocumentId,
        host: StableNodeId,
        surface: StableNodeId,
        trail: Vec<StableNodeId>,
    ) {
        let returns = &mut self.component_lifecycle.focus_returns;
        returns.retain(|entry| entry.overlay.is_none_or(|(of, _)| of != host));
        if let Some(target) = trail.first().copied() {
            returns.push(FocusReturn {
                document,
                overlay: Some((host, surface)),
                target,
                trail,
                waiting: false,
            });
        }
    }

    /// A panel moved from `source` to `destination` takes its way back along,
    /// unless the destination has one.
    pub(super) fn move_focus_return(
        &mut self,
        source: StableNodeId,
        destination: StableNodeId,
        surface: StableNodeId,
    ) {
        let kept = self.focus_return_of(destination).is_some();
        let returns = &mut self.component_lifecycle.focus_returns;
        returns.retain(|entry| !kept || entry.overlay.is_none_or(|(host, _)| host != source));
        for entry in returns {
            if let Some((host, active)) = &mut entry.overlay
                && (*host == source || *host == destination)
            {
                (*host, *active) = (destination, surface);
            }
        }
    }

    /// Where focus goes when the overlay in `host` closes and its opener
    /// cannot take it.
    pub(super) fn focus_return_fallback(
        &self,
        document: DocumentId,
        host: StableNodeId,
    ) -> Option<StableNodeId> {
        let entry = self.focus_return_of(host)?;
        let (_, surface) = entry.overlay?;
        self.nearest_focus_stop(document, &entry.trail, Some(surface))
    }

    /// The first node of `trail` that is, or has inside it, a stop focus can
    /// go to: the selected one there, or the first. Nothing inside `leaving`
    /// counts, nor anything behind a modal that stays open.
    fn nearest_focus_stop(
        &self,
        document: DocumentId,
        trail: &[StableNodeId],
        leaving: Option<StableNodeId>,
    ) -> Option<StableNodeId> {
        let modal = self
            .active_runtime_overlays(document)
            .into_iter()
            .filter(|overlay| Some(overlay.root) != leaving)
            .find(|overlay| {
                self.world
                    .accessibility(overlay.root)
                    .is_some_and(|accessibility| accessibility.modal)
            });
        let stops: Vec<_> = self
            .sequential_focus_candidates(document)
            .into_iter()
            .filter(|stop| leaving.is_none_or(|root| !self.overlay_descendant(root, *stop)))
            .filter(|stop| modal.is_none_or(|modal| self.overlay_descendant(modal.root, *stop)))
            .collect();
        trail
            .iter()
            .filter(|within| self.world.is_mounted(**within))
            .find_map(|within| {
                let mut inside = stops
                    .iter()
                    .copied()
                    .filter(|stop| self.world.is_descendant_or_self(*stop, *within));
                let first = inside.next()?;
                std::iter::once(first)
                    .chain(inside)
                    .find(|stop| {
                        self.world
                            .accessibility(*stop)
                            .is_some_and(|state| state.selected == Some(true))
                    })
                    .or(Some(first))
            })
    }

    /// Before a layout of `document`: give focus back where closing could
    /// not, and again where the control it went back to has gone since. A
    /// list read again after a deletion drops the row that opened the
    /// confirmation only once the dialog is closed, and by now its new rows
    /// are in place.
    pub(super) fn settle_focus_returns(
        &mut self,
        document: DocumentId,
    ) -> Result<(), FrameworkError> {
        if self.component_lifecycle.focus_returns.is_empty() {
            return Ok(());
        }
        let shown = |world: &UiWorld, entry: &FocusReturn| {
            entry.overlay.is_some_and(|(host, surface)| {
                !world.surface_closed(surface)
                    && world
                        .overlay_host(host)
                        .is_some_and(|state| state.active == Some(surface))
            })
        };
        let returns = std::mem::take(&mut self.component_lifecycle.focus_returns);
        let (mut keep, mut ended): (Vec<_>, Vec<_>) = returns
            .into_iter()
            .partition(|entry| entry.document != document || shown(&self.world, entry));
        // The overlay opened last closed on top of the others, and its trail
        // runs on into theirs; one that focus came back from ranks below.
        let last = ended
            .iter()
            .rposition(|entry| entry.overlay.is_some())
            .or_else(|| ended.len().checked_sub(1))
            .map(|index| ended.swap_remove(index));
        let Some(mut entry) = last else {
            self.component_lifecycle.focus_returns = keep;
            return Ok(());
        };
        let went_back = entry.overlay.take().is_none();
        let mut focus = None;
        let watch = match self.world.focused(document) {
            Some(focused) if focused == entry.target => true,
            // Closing found another control, unless the user moved on.
            Some(focused) if !went_back => {
                entry.target = focused;
                self.nearest_focus_stop(document, &entry.trail, None) == Some(focused)
            }
            Some(_) => false,
            // Taken away on purpose while the control could still have it.
            None if !entry.waiting
                && self.overlay_focus_candidate(document, entry.target)
                && self.world.is_overlay_reachable(entry.target) =>
            {
                false
            }
            None => {
                focus = self.nearest_focus_stop(document, &entry.trail, None);
                if let Some(target) = focus {
                    entry.target = target;
                }
                entry.waiting = focus.is_none();
                // Nothing there yet: what comes in its place may.
                focus.is_some() || entry.trail.iter().any(|node| self.world.contains(*node))
            }
        };
        if watch {
            keep.push(entry);
        }
        self.component_lifecycle.focus_returns = keep;
        if let Some(target) = focus {
            self.focus_node(document, target)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        ActionMenuItem, AnchoredActionMenu, AppContext, Button, Dialog, DocumentId, Entity,
        LayoutViewport, MutationQueue, OverlayHost, StableNodeId, Stack,
    };

    struct Fixture {
        cx: AppContext,
        document: DocumentId,
        page: Entity<Stack>,
        list: Entity<Stack>,
        rows: Vec<Entity<Button>>,
        host: Entity<OverlayHost>,
        dialog: Entity<Dialog>,
    }

    /// A toolbar button, a list of three rows, and a dialog under a host.
    fn fixture() -> Fixture {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let page = cx.create_component(document, Stack::column(0.0)).unwrap();
        let tool = cx.create_component(document, Button::new("tool")).unwrap();
        cx.append_child(page, tool).unwrap();
        let list = cx.create_component(document, Stack::column(0.0)).unwrap();
        cx.append_child(page, list).unwrap();
        let rows = ["a", "b", "c"].map(|name| {
            let row = cx.create_component(document, Button::new(name)).unwrap();
            cx.append_child(list, row).unwrap();
            row
        });
        let host = cx.create_component(document, OverlayHost::new()).unwrap();
        cx.append_child(page, host).unwrap();
        let dialog = cx.create_component(document, Dialog::new("d")).unwrap();
        cx.append_child(host, dialog).unwrap();
        Fixture {
            cx,
            document,
            page,
            list,
            rows: rows.to_vec(),
            host,
            dialog,
        }
    }

    impl Fixture {
        fn focus(&mut self, id: StableNodeId) {
            assert!(self.cx.focus_node(self.document, id).unwrap());
        }

        fn focused(&self) -> Option<StableNodeId> {
            self.cx.world().focused(self.document)
        }

        fn remove(&mut self, id: StableNodeId) {
            let mut queue = MutationQueue::new();
            queue.despawn_subtree(id);
            self.cx.commit_mutations(queue).unwrap();
        }

        fn layout(&mut self) {
            self.cx
                .layout_document(self.document, LayoutViewport::new(400.0, 300.0))
                .unwrap();
        }
    }

    #[test]
    fn an_opener_that_cannot_take_focus_hands_over_to_its_list() {
        let mut f = fixture();
        let (first, second) = (f.rows[0].stable_id(), f.rows[1].stable_id());
        f.focus(second);
        f.cx.activate_overlay(f.host, f.dialog).unwrap();
        f.cx.update_component(f.rows[1], |row, _| row.disabled = true)
            .unwrap();
        f.cx.dismiss_overlay(f.host).unwrap();
        assert_eq!(f.focused(), Some(first), "not the toolbar before the list");
    }

    #[test]
    fn a_row_deleted_after_its_dialog_closed_hands_focus_to_the_rows_left() {
        let mut f = fixture();
        let second = f.rows[1].stable_id();
        f.focus(second);
        f.cx.activate_overlay(f.host, f.dialog).unwrap();
        f.cx.dismiss_overlay(f.host).unwrap();
        assert_eq!(f.focused(), Some(second));
        f.layout();
        f.remove(second);
        assert_eq!(f.focused(), None);
        f.layout();
        assert_eq!(f.focused(), Some(f.rows[0].stable_id()));

        // The whole list goes: out to the page.
        f.remove(f.list.stable_id());
        f.layout();
        let tool = f.cx.world().node(f.page.stable_id()).unwrap().children[0];
        assert_eq!(f.focused(), Some(tool));
    }

    #[test]
    fn focus_the_user_moved_or_cleared_is_left_alone() {
        let mut f = fixture();
        f.focus(f.rows[1].stable_id());
        f.cx.activate_overlay(f.host, f.dialog).unwrap();
        f.cx.dismiss_overlay(f.host).unwrap();
        f.layout();
        let mut queue = MutationQueue::new();
        queue.request_focus(f.document, None);
        f.cx.commit_mutations(queue).unwrap();
        f.layout();
        assert_eq!(f.focused(), None);
        f.remove(f.rows[1].stable_id());
        f.layout();
        assert_eq!(f.focused(), None);
    }

    /// The menu is hosted elsewhere, so the dialog cannot learn its opener
    /// from the host it opens in.
    #[test]
    fn a_dialog_opened_from_a_menu_item_goes_back_to_what_opened_the_menu() {
        let mut f = fixture();
        let menus =
            f.cx.create_component(f.document, OverlayHost::new())
                .unwrap();
        f.cx.append_child(f.page, menus).unwrap();
        let menu =
            f.cx.create_component(f.document, AnchoredActionMenu::new(10.0, 10.0))
                .unwrap();
        f.cx.append_child(menus, menu).unwrap();
        let item =
            f.cx.create_component(f.document, ActionMenuItem::new("Delete"))
                .unwrap();
        f.cx.append_child(menu, item).unwrap();
        let opener = f.rows[2].stable_id();
        f.focus(opener);
        f.cx.activate_overlay(menus, menu).unwrap();
        assert_eq!(f.focused(), Some(item.stable_id()));

        // The dialog opens first, then the menu goes.
        f.cx.activate_overlay(f.host, f.dialog).unwrap();
        f.cx.dismiss_overlay(menus).unwrap();
        assert!(f.cx.world().is_descendant_or_self(
            f.focused().unwrap_or(f.dialog.stable_id()),
            f.dialog.stable_id()
        ));
        f.cx.dismiss_overlay(f.host).unwrap();
        assert_eq!(f.focused(), Some(opener));
    }

    impl Fixture {
        fn hide(&mut self, node: Entity<Stack>, hidden: bool) {
            self.cx
                .update_component(node, |stack, _| {
                    *stack = Stack::column(0.0).with_layout(|layout| layout.hidden = hidden);
                })
                .unwrap();
        }

        fn clear_focus(&mut self) {
            let mut queue = MutationQueue::new();
            queue.request_focus(self.document, None);
            self.cx.commit_mutations(queue).unwrap();
        }
    }

    /// The deletion a dialog confirmed reads the list again: it is empty for
    /// a while, and then has other rows.
    #[test]
    fn focus_waits_in_its_region_until_there_is_something_to_focus() {
        let mut f = fixture();
        f.cx.set_focus_return_region(f.list.stable_id(), true)
            .unwrap();
        f.focus(f.rows[1].stable_id());
        f.cx.activate_overlay(f.host, f.dialog).unwrap();
        for row in f.rows.clone() {
            f.remove(row.stable_id());
        }
        f.cx.dismiss_overlay(f.host).unwrap();
        f.layout();
        assert_eq!(f.focused(), None, "not the toolbar");
        f.layout();
        let row =
            f.cx.create_component(f.document, Button::new("new"))
                .unwrap();
        f.cx.append_child(f.list, row).unwrap();
        f.layout();
        assert_eq!(f.focused(), Some(row.stable_id()));
    }

    /// The opener itself is there all along, in a panel that is collapsed
    /// when the dialog closes, or only after focus went back.
    #[test]
    fn focus_returns_with_the_panel_its_opener_is_in_unless_the_user_moved_on() {
        for collapsed_after in [false, true] {
            for moved in [false, true] {
                let mut f = fixture();
                let opener = f.rows[1].stable_id();
                f.cx.set_focus_return_region(f.list.stable_id(), true)
                    .unwrap();
                f.focus(opener);
                f.cx.activate_overlay(f.host, f.dialog).unwrap();
                if !collapsed_after {
                    f.hide(f.list, true);
                }
                f.cx.dismiss_overlay(f.host).unwrap();
                f.layout();
                if collapsed_after {
                    assert_eq!(f.focused(), Some(opener));
                    f.hide(f.list, true);
                    f.layout();
                }
                if !collapsed_after {
                    assert_eq!(f.focused(), None);
                }
                let tool = f.cx.world().node(f.page.stable_id()).unwrap().children[0];
                if moved {
                    f.focus(tool);
                    f.layout();
                }
                f.hide(f.list, false);
                f.layout();
                f.layout();
                assert_eq!(f.focused(), Some(if moved { tool } else { opener }));
            }
        }
    }

    #[test]
    fn a_default_opener_stands_in_only_where_nothing_had_focus() {
        let mut f = fixture();
        let row = f.rows[2].stable_id();
        f.focus(row);
        f.cx.activate_overlay(f.host, f.dialog).unwrap();
        let list = f.list.stable_id();
        assert!(!f.cx.set_default_overlay_return_focus(f.host, list).unwrap());
        f.cx.dismiss_overlay(f.host).unwrap();
        assert_eq!(f.focused(), Some(row));

        f.layout();
        f.clear_focus();
        f.layout();
        f.cx.set_reduced_motion(true);
        f.cx.advance_animations(std::time::Duration::from_secs(5));
        f.cx.activate_overlay(f.host, f.dialog).unwrap();
        assert!(f.cx.set_default_overlay_return_focus(f.host, list).unwrap());
        f.cx.dismiss_overlay(f.host).unwrap();
        f.layout();
        assert_eq!(f.focused(), Some(f.rows[0].stable_id()));
    }

    #[test]
    fn an_application_names_the_opener_of_an_overlay() {
        let mut f = fixture();
        let row = f.rows[2].stable_id();
        assert!(!f.cx.set_overlay_return_focus(f.host, Some(row)).unwrap());
        f.cx.activate_overlay(f.host, f.dialog).unwrap();
        assert!(f.cx.set_overlay_return_focus(f.host, Some(row)).unwrap());
        f.cx.dismiss_overlay(f.host).unwrap();
        assert_eq!(f.focused(), Some(row));
    }
}
