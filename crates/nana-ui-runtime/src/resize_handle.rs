//! What every resize handle shares: the bar between two panes of a split
//! pane, of a dock, or beside a workspace region.
//!
//! Each kind registers a [`ResizeHandleOps`] and keeps its own drag; the
//! reach around a handle and how a point is compared with it live here.

use crate::framework::AppContext;
pub(crate) use crate::framework::ResizeHandleOps;
use crate::{LayoutBox, StableNodeId};

/// How far past its edges a handle still takes the pointer.
pub(crate) const HANDLE_HIT_SLOP: f32 = nana_ui_core::space::SM;

/// Ranks for [`ResizeHandleOps::rank`]: the innermost container first, since
/// a split pane sits inside a dock panel and a dock inside a workspace.
pub(crate) const SPLIT_PANE_RANK: u8 = 0;
#[cfg(feature = "dock")]
pub(crate) const DOCK_RANK: u8 = 1;
pub(crate) const WORKSPACE_RANK: u8 = 2;

fn point_near_box(bounds: LayoutBox, x: f32, y: f32, slop: f32) -> bool {
    x >= bounds.x - slop
        && y >= bounds.y - slop
        && x <= bounds.x + bounds.width + slop
        && y <= bounds.y + bounds.height + slop
}

impl AppContext {
    /// Whether the window point is within [`HANDLE_HIT_SLOP`] of `handle`,
    /// compared in the handle's layout space (through the scroll and
    /// transforms above it).
    pub(crate) fn point_near_handle(&self, handle: StableNodeId, x: f32, y: f32) -> bool {
        let Some(bounds) = self.world().component_layout_box(handle) else {
            return false;
        };
        let (x, y) = self
            .world()
            .pointer_layout_position(handle, x, y)
            .unwrap_or((x, y));
        point_near_box(bounds, x, y, HANDLE_HIT_SLOP)
    }
}
