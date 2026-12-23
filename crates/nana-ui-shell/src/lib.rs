//! Application shell, workspace, dock, menu bar, and settings UI for NanaUI.

#![allow(
    clippy::collapsible_if,
    clippy::derivable_impls,
    clippy::doc_markdown,
    clippy::field_reassign_with_default,
    clippy::manual_let_else,
    clippy::map_unwrap_or,
    clippy::needless_return,
    clippy::option_as_ref_cloned,
    clippy::redundant_closure,
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::uninlined_format_args,
    dead_code
)]

// ---------------------------------------------------------------------------
// Core shell layout / workspace / settings models (migrated from nana-ui-core)
// ---------------------------------------------------------------------------

pub mod geometry;
pub mod layout;
pub mod settings_model;
pub mod split_pane_model;
pub mod workspace_model;

pub use geometry::*;
pub use layout::*;
pub use nana_ui_core::tab_drag::{
    TabDragGroup, TabDragLease, TabDragRect, TabDragSurface, TabDropIndicator, TabStripPaint,
    reorder_changes_position,
};
pub use settings_model::*;
pub use split_pane_model::*;
pub use workspace_model::*;

// ---------------------------------------------------------------------------
// Shell components and controllers
// ---------------------------------------------------------------------------

pub mod app_menu_bar;
#[cfg(feature = "area-layout")]
pub mod area_layout;
#[cfg(feature = "dock")]
pub mod dock;
pub mod docked_callout;
pub mod dynamic_form;
pub mod menu_bar;
pub mod pane;
pub mod pane_section;
pub mod panel;
pub mod settings;
pub mod shell;
pub mod sidebar;
pub mod split_pane;
pub mod spotlight;
pub mod workspace;

pub use app_menu_bar::*;
#[cfg(feature = "area-layout")]
pub use area_layout::*;
#[cfg(feature = "dock")]
pub use dock::*;
pub use docked_callout::*;
pub use dynamic_form::*;
pub use menu_bar::aim::MenuBarAim;
pub use menu_bar::keys::MenuBarKeys;
pub use pane::*;
pub use pane_section::*;
pub use panel::*;
pub use settings::*;
pub use shell::*;
pub use sidebar::*;
pub use split_pane::*;
pub use spotlight::*;
pub use workspace::*;

// ---------------------------------------------------------------------------
// Component descriptors & declarative views
// ---------------------------------------------------------------------------

pub mod component_descriptors;
pub mod view;

pub use component_descriptors::{
    ComponentDescriptor, SHELL_COMPONENTS, builtin_component, register_builtins,
};

#[cfg(test)]
mod tests;
