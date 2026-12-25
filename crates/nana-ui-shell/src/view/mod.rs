//! Declarative view builders, field writers, and extension traits for shell controls.

pub mod capsule_bar;
pub mod controls;
pub mod floating_pane;
mod marks;
pub mod panes;
pub mod settings;
pub mod shell;
pub mod sidebar;

#[doc(hidden)]
pub mod __ext {
    pub use super::controls::generated::app_title_bar::ElExt as AppTitleBarElExt;
    pub use super::controls::generated::panel::ElExt as PanelElExt;
    pub use super::controls::generated::settings_card::ElExt as SettingsCardElExt;
    pub use super::controls::generated::settings_group::ElExt as SettingsGroupElExt;
    pub use super::controls::generated::sidebar_row::ElExt as SidebarRowElExt;
    pub use super::panes::{PaneChromeElExt, PaneSectionElExt, SplitPaneElExt};
    pub use super::settings::{SettingsCollapsibleCardElExt, SettingsPageElExt, SettingsRowElExt};
    pub use super::shell::{
        AppShellElExt, AppTitleBarSlotsElExt, DesktopShellElExt, WorkspaceElExt,
    };
    pub use super::sidebar::{SidebarFrameElExt, SidebarRowSlotsElExt, SidebarSectionElExt};
}

pub use __ext::*;

pub use capsule_bar::{
    CapsuleBar, CapsuleColor, CapsuleItem, CapsuleOrientation, ExpandingTabBar, WorkbenchSlots,
    capsule_bar, expanding_tab_bar, next_capsule_selection, workbench_slots,
};
pub use controls::{app_title_bar, fields, panel, settings_card, sidebar_row};
pub use floating_pane::{
    DEFAULT_SNAP_GAP, DEFAULT_SNAP_THRESHOLD, EnvelopeInsets, FloatingDragOut, FloatingPane,
    FloatingPaneGeometryMemory, FloatingPaneRect, FloatingPaneStack, FloatingResizeHandles,
    ResizeCorner, ResizeEdges, ResizeHandleInsets, SnapAxis, SnapGuide, SnapGuidesOverlay,
    SnapKind, SnapResult, clamp_rect_with_envelope, floating_pane, floating_resize_handles,
    resize_anchored_to_nearest_edge, resize_keeping_edge, snap_dragged_rect, snap_guides_overlay,
    snap_resized_rect,
};
pub use marks::{GroupBlock, SettingsGroupView, expansion_body, group_block, settings_group};
pub use nana_ui_runtime::view::{El, FieldWrite, InteractiveIdle, StyledComponent, widget};
pub use panes::{PaneChromeElExt, PaneSectionElExt, SplitPaneElExt};
pub use settings::{
    SettingsCollapsibleCardElExt, SettingsPageElExt, SettingsRowElExt, settings_row,
};
pub use shell::{AppShellElExt, AppTitleBarSlotsElExt, DesktopShellElExt, WorkspaceElExt};
pub use sidebar::{SidebarFrameElExt, SidebarRowSlotsElExt, SidebarSectionElExt};
