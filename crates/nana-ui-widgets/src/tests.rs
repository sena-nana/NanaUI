#[cfg(feature = "calendar")]
mod calendar;
#[cfg(feature = "charts")]
mod charts;
mod composites;
mod each_virtual;
#[cfg(feature = "graph-canvas")]
mod graph;
mod hover_fade;
#[cfg(feature = "image-viewer")]
mod image_viewer;
#[cfg(feature = "rich-text")]
mod markdown;
mod number_input;
mod overlay_visibility;
#[cfg(feature = "property-grid")]
mod property_grid;
mod range;
#[cfg(feature = "reorder-list")]
mod reorder;
mod scrub_field;
mod table_keys;
#[cfg(feature = "terminal")]
mod terminal;
#[cfg(feature = "timeline")]
mod timeline;
mod toast;
mod tree_view;
mod virtual_rows;

/// A context wired the way a host wires one before it mounts anything.
pub(crate) fn context() -> nana_ui_runtime::AppContext {
    let mut cx = nana_ui_runtime::AppContext::new();
    crate::register_builtins(&mut cx);
    cx
}
