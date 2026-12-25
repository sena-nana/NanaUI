//! Virtual accessibility node slot lookups.

use super::*;

impl UiWorld {
    /// The row of `menu` (or open select field) that holds accessibility `slot` now.
    pub(crate) fn virtual_menu_row_index(&self, menu: StableNodeId, slot: u16) -> Option<usize> {
        self.widget_visual_ref(menu)?.virtual_menu_row_index(slot)
    }
}
