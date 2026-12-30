//! The timer behind an in-app menu bar's submenu aim: a pointer that rests
//! inside the triangle on its way to a submenu hands the highlight to the row
//! under it once the grace period runs out. See
//! [`nana_ui_runtime::__framework::submenu_aim`].

use std::time::Duration;

use nana_ui_runtime::__framework::{
    NodeSideMap, cx_side_table, cx_side_table_mut, cx_world, world_is_mounted,
};
use nana_ui_runtime::{AppContext, StableNodeId};

use crate::app_menu_bar::AppMenuBar;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MenuAim(pub(crate) Duration);

/// Frame-driven submenu aim controller for [`AppMenuBar`].
pub struct MenuBarAim;

impl MenuBarAim {
    /// The clock pointer input was last stamped with.
    pub fn clock(cx: &AppContext) -> Duration {
        cx.animation_now()
    }

    /// Remember when `bar`'s aim runs out, or that it has none.
    pub fn note(cx: &mut AppContext, bar: StableNodeId, until: Option<Duration>) {
        let aims = cx_side_table_mut::<NodeSideMap<MenuAim>>(cx);
        match until {
            Some(until) => {
                aims.insert(bar, MenuAim(until));
            }
            None => {
                aims.remove(&bar);
            }
        }
    }

    /// Earliest active aim deadline across mounted menu bars.
    pub fn deadline(cx: &AppContext) -> Option<Duration> {
        let world = cx_world(cx);
        cx_side_table::<NodeSideMap<MenuAim>>(cx)?
            .iter()
            .filter(|(bar, _)| world_is_mounted(world, **bar))
            .map(|(_, until)| until.0)
            .min()
    }

    /// Settle the aims that ran out by `now`. Returns the bars that changed.
    pub fn settle(cx: &mut AppContext, now: Duration) -> Vec<StableNodeId> {
        let due: Vec<_> = {
            let Some(aims) = cx_side_table::<NodeSideMap<MenuAim>>(cx) else {
                return Vec::new();
            };
            let world = cx_world(cx);
            aims.iter()
                .filter(|(bar, until)| until.0 <= now || !world_is_mounted(world, **bar))
                .map(|(bar, _)| *bar)
                .collect()
        };
        let mut settled = Vec::with_capacity(due.len());
        for id in due {
            let bar = cx
                .view_entity::<AppMenuBar>(id)
                .filter(|_| world_is_mounted(cx_world(cx), id));
            let Some(bar) = bar else {
                cx_side_table_mut::<NodeSideMap<MenuAim>>(cx).remove(&id);
                continue;
            };
            let changed = AppMenuBar::drive(cx, bar, |bar| {
                let before = bar.state.clone();
                bar.settle_aim(now);
                bar.state != before
            })
            .unwrap_or(false);
            if changed {
                settled.push(id);
            }
            // The bar's own state is the authority: a model swapped under an
            // aim leaves an entry that must not keep waking frames.
            let until = cx
                .read(bar, |bar| bar.state.aim.map(|aim| aim.aim.until()))
                .ok()
                .flatten();
            Self::note(cx, id, until);
        }
        settled
    }
}
