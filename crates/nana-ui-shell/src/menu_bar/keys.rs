//! The keys an in-app menu bar answers to: Alt pressed and released alone
//! or F10 give it the keyboard, and while it is open or holds the keyboard
//! the arrows, Enter and Escape are its own. See [`crate::AppMenuBar`].

use std::collections::{HashMap, HashSet};

use nana_ui_input::InputModifiers;
use nana_ui_runtime::__framework::hooks::PreBarrierKeyOps;
use nana_ui_runtime::__framework::{
    DespawnTable, cx_capabilities, cx_side_table, cx_side_table_mut, cx_view_is, cx_world,
    world_document_of, world_is_mounted,
};
use nana_ui_runtime::{AppContext, DocumentId, Entity, FrameworkError, StableNodeId};

use crate::app_menu_bar::{AppMenuBar, MenuBarScrim};

#[derive(Default)]
struct MenuBarKeyTable {
    menu_bars: HashMap<DocumentId, StableNodeId>,
    known_bars: Vec<StableNodeId>,
    menu_alt: bool,
}

impl DespawnTable for MenuBarKeyTable {
    fn forget_nodes(&mut self, removed: &HashSet<StableNodeId>) {
        self.menu_bars.retain(|_, bar| !removed.contains(bar));
        self.known_bars.retain(|bar| !removed.contains(bar));
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// Keyboard routing and active-bar tracking for [`AppMenuBar`].
pub struct MenuBarKeys;

impl MenuBarKeys {
    pub(crate) fn register_bar(cx: &mut AppContext, bar: StableNodeId) {
        let table = cx_side_table_mut::<MenuBarKeyTable>(cx);
        if !table.known_bars.contains(&bar) {
            table.known_bars.push(bar);
        }
    }

    /// Remember whether `bar` is `document`'s active menu bar.
    pub fn note_bar(cx: &mut AppContext, document: DocumentId, bar: StableNodeId, active: bool) {
        let table = cx_side_table_mut::<MenuBarKeyTable>(cx);
        if !table.known_bars.contains(&bar) {
            table.known_bars.push(bar);
        }
        if active {
            table.menu_bars.insert(document, bar);
        } else if table.menu_bars.get(&document) == Some(&bar) {
            table.menu_bars.remove(&document);
        }
    }

    /// A menu bar or its layer: a press there leaves the focus where it is.
    pub fn is_menu_bar_node(cx: &AppContext, id: StableNodeId) -> bool {
        cx_view_is::<AppMenuBar>(cx, id) || cx_view_is::<MenuBarScrim>(cx, id)
    }

    /// A press anywhere ends an Alt that was going to reach the menu bar.
    pub fn cancel_alt(cx: &mut AppContext) {
        if let Some(table) = cx_side_table::<MenuBarKeyTable>(cx)
            && !table.menu_alt
        {
            return;
        }
        cx_side_table_mut::<MenuBarKeyTable>(cx).menu_alt = false;
    }

    /// A key transition before anything else sees it. Answers whether a
    /// menu bar took it.
    pub fn route_key(
        cx: &mut AppContext,
        document: DocumentId,
        key: &str,
        pressed: bool,
        repeat: bool,
        modifiers: InputModifiers,
    ) -> Result<bool, FrameworkError> {
        if key == "Alt" {
            if pressed {
                if !repeat {
                    cx_side_table_mut::<MenuBarKeyTable>(cx).menu_alt = true;
                }
                return Ok(false);
            }
            let alt_armed = {
                let table = cx_side_table_mut::<MenuBarKeyTable>(cx);
                std::mem::take(&mut table.menu_alt)
            };
            if !alt_armed {
                return Ok(false);
            }
            let Some(bar) = Self::keyed_menu_bar(cx, document) else {
                return Ok(false);
            };
            let alt_key = cx.read(bar, |bar| bar.alt_key || bar.is_active())?;
            return if alt_key
                && let Some(ops) = cx_capabilities(cx).handler_at::<&'static PreBarrierKeyOps>(0)
            {
                (ops.toggle_keyboard)(cx, bar.stable_id())
            } else {
                Ok(false)
            };
        }
        if !pressed {
            return Ok(false);
        }
        Self::cancel_alt(cx);
        let plain = !modifiers.alt && !modifiers.control && !modifiers.meta && !modifiers.shift;
        if key == "F10" && plain {
            return match (
                Self::keyed_menu_bar(cx, document),
                cx_capabilities(cx).handler_at::<&'static PreBarrierKeyOps>(0),
            ) {
                (Some(bar), Some(ops)) => (ops.toggle_keyboard)(cx, bar.stable_id()),
                _ => Ok(false),
            };
        }
        let active_id = cx_side_table::<MenuBarKeyTable>(cx)
            .and_then(|table| table.menu_bars.get(&document).copied());
        let Some(bar) = active_id.and_then(|id| AppMenuBar::active(cx, id)) else {
            return Ok(false);
        };
        AppMenuBar::handle_key(cx, bar, key)
    }

    /// The active menu bar of `document`, or its first.
    fn keyed_menu_bar(cx: &AppContext, document: DocumentId) -> Option<Entity<AppMenuBar>> {
        let table = cx_side_table::<MenuBarKeyTable>(cx)?;
        let active = table.menu_bars.get(&document).copied();
        let candidates: Vec<StableNodeId> = table
            .known_bars
            .iter()
            .copied()
            .filter(|id| {
                cx_view_is::<AppMenuBar>(cx, *id)
                    && world_document_of(cx_world(cx), *id) == Some(document)
                    && world_is_mounted(cx_world(cx), *id)
            })
            .collect();
        AppMenuBar::for_keys(cx, document, active, candidates.into_iter())
    }
}
