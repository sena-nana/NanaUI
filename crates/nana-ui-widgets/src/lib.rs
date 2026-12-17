//! Higher-level retained widgets and data models for NanaUI.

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

pub(crate) mod internal;

// ---------------------------------------------------------------------------
// Core layout/data models migrated from nana-ui-core
// ---------------------------------------------------------------------------

pub mod graph_model;
pub mod number_field;
pub mod virtual_list;
pub mod virtual_table;
pub mod virtual_tree;

pub use graph_model as graph;
pub use graph_model::*;
pub use number_field::*;
pub use virtual_list::*;
pub use virtual_table::*;
pub use virtual_tree::*;

// ---------------------------------------------------------------------------
// Retained virtualization helpers
// ---------------------------------------------------------------------------

pub mod virtualize;
pub mod virtualize_retained;

pub use virtualize_retained::{VirtualList, VirtualTable, VirtualTree};

// ---------------------------------------------------------------------------
// Always-compiled widgets
// ---------------------------------------------------------------------------

pub mod breadcrumb;
pub mod chip;
pub mod color_field;
pub mod command_palette;
pub mod curve_field;
pub mod data_table;
pub mod date_picker;
pub mod file_tab;
pub mod interaction_request_card;
pub mod list_selection;
pub mod media_transport;
pub mod path_field;
pub mod range;
pub mod range_field;
pub mod range_span;
pub mod resize_handle;
pub mod scrub_field;
pub mod size_field;
pub mod toast;
pub mod toast_stack;
pub mod tree_view;
pub mod value_input;
pub mod video;
pub mod xy_pad;

pub use breadcrumb::*;
pub use chip::*;
pub use color_field::*;
pub use command_palette::*;
pub use curve_field::*;
pub use data_table::*;
pub use date_picker::*;
pub use file_tab::*;
pub use interaction_request_card::*;
pub use list_selection::*;
pub use media_transport::*;
pub use path_field::*;
pub use range::*;
pub use range_span::*;
pub use resize_handle::*;
pub use scrub_field::*;
pub use size_field::*;
pub use toast::*;
pub use toast_stack::*;
pub use tree_view::*;
pub use value_input::*;
pub use video::*;
pub use xy_pad::*;

// ---------------------------------------------------------------------------
// Feature-gated widgets
// ---------------------------------------------------------------------------

#[cfg(feature = "calendar")]
pub mod calendar;
#[cfg(feature = "calendar")]
pub use calendar::*;

#[cfg(feature = "charts")]
pub mod charts;
#[cfg(feature = "charts")]
pub mod charts_tooltip;
#[cfg(feature = "charts")]
pub use charts::*;
#[cfg(feature = "charts")]
pub use nana_ui_charts as chart;

#[cfg(feature = "diagram")]
pub mod diagram_record;
#[cfg(feature = "diagram")]
pub mod diagram_view;
#[cfg(feature = "diagram")]
pub use diagram_view::*;
#[cfg(feature = "diagram")]
pub use nana_ui_diagram as diagram;

#[cfg(feature = "diff-view")]
pub mod diff_view;
#[cfg(feature = "diff-view")]
pub use diff_view::*;

#[cfg(feature = "graph-canvas")]
pub mod graph_canvas;
#[cfg(feature = "graph-canvas")]
pub mod graph_minimap;
#[cfg(feature = "graph-canvas")]
pub use graph_canvas::*;
#[cfg(feature = "graph-canvas")]
pub use graph_minimap::*;

#[cfg(feature = "image-viewer")]
pub mod image_viewer;
#[cfg(feature = "image-viewer")]
pub use image_viewer::*;

#[cfg(feature = "paint-script")]
pub mod paint_script;
#[cfg(feature = "paint-script")]
pub use paint_script::*;

#[cfg(feature = "property-grid")]
pub mod property_grid;
#[cfg(feature = "property-grid")]
pub use property_grid::*;

#[cfg(feature = "qr-code")]
pub mod qr_code;
#[cfg(feature = "qr-code")]
pub use qr_code::*;

#[cfg(feature = "reorder-list")]
pub mod reorder_list;
#[cfg(feature = "reorder-list")]
pub use reorder_list::*;

#[cfg(feature = "rich-text")]
pub mod markdown_diagram;
#[cfg(feature = "rich-text")]
pub mod markdown_drawing;
#[cfg(feature = "rich-text")]
pub mod rich_text;
#[cfg(feature = "rich-text")]
pub mod rich_text_view;
#[cfg(feature = "rich-text")]
pub use rich_text::*;
#[cfg(feature = "rich-text")]
pub use rich_text_view::*;

#[cfg(feature = "terminal")]
pub mod terminal;
#[cfg(feature = "terminal")]
pub use terminal::*;

#[cfg(feature = "timeline")]
pub mod timeline;
#[cfg(feature = "timeline")]
pub use timeline::*;

// ---------------------------------------------------------------------------
// Component descriptors & declarative views
// ---------------------------------------------------------------------------

pub mod component_descriptors;
pub mod view;

pub use component_descriptors::{
    ComponentDescriptor, WIDGET_COMPONENTS, builtin_component, register_builtins,
};
