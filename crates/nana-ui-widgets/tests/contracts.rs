#[cfg(feature = "charts")]
#[path = "contracts/chart_api.rs"]
mod chart_api;

#[path = "contracts/each_virtual_focus.rs"]
mod each_virtual_focus;

#[cfg(feature = "rich-text")]
#[path = "contracts/rich_text_view_api.rs"]
mod rich_text_view_api;
