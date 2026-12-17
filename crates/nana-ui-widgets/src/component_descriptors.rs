//! Builtin identity declarations and capability registration for `nana-ui-widgets`.

use nana_ui_runtime::__framework::cx_capabilities_mut;
#[cfg(feature = "rich-text")]
use nana_ui_runtime::__framework::hooks::RichTextMeasureOps;
use nana_ui_runtime::__framework::hooks::{EditControlHook, InspectControlHook};
pub use nana_ui_runtime::component_descriptors::ComponentDescriptor;
use nana_ui_runtime::{AppContext, normalize_tag};

macro_rules! descriptors {
    ($($name:ident => { type_id: $id:literal, tags: $tags:expr $(, feature: $feature:literal)? }),* $(,)?) => {
        $(pub const $name: ComponentDescriptor = ComponentDescriptor {
            type_id: $id,
            tags: $tags,
            required_feature: descriptors!(@feature $($feature)?),
            compiled: descriptors!(@compiled $($feature)?),
        };)*
        pub const WIDGET_COMPONENTS: &[ComponentDescriptor] = &[$($name),*];
    };
    (@feature) => { None };
    (@feature $feature:literal) => { Some($feature) };
    (@compiled) => { true };
    (@compiled $feature:literal) => { cfg!(feature = $feature) };
}

descriptors! {
    NUMBER_INPUT => { type_id: "nana.number-input", tags: &["number-input"] },
    INTERACTION_REQUEST_CARD => { type_id: "nana.interaction-request-card", tags: &["interaction-request-card", "request-card"] },
    CHIP => { type_id: "nana.chip", tags: &["chip"] },
    DATE_PICKER => { type_id: "nana.date-picker", tags: &["date-picker"] },
    MEDIA_TRANSPORT_BAR => { type_id: "nana.media-transport-bar", tags: &["media-transport-bar"] },
    TERMINAL => { type_id: "nana.terminal", tags: &["terminal"], feature: "terminal" },
    DIFF => { type_id: "nana.diff", tags: &["diff"], feature: "diff-view" },
    RANGE_FIELD => { type_id: "nana.range-field", tags: &["range-field"] },
    TOAST => { type_id: "nana.toast", tags: &["toast"] },
    X_Y_PAD => { type_id: "nana.xy-pad", tags: &["xy-pad"] },
    QR_CODE => { type_id: "nana.qr-code", tags: &["qr-code"], feature: "qr-code" },
    SIZE_FIELD => { type_id: "nana.size-field", tags: &["size-field"] },
    COLOR_FIELD => { type_id: "nana.color-field", tags: &["color-field"] },
    PATH_FIELD => { type_id: "nana.path-field", tags: &["path-field"] },
    COMMAND_PALETTE => { type_id: "nana.command-palette", tags: &["command-palette"] },
    TREE_VIEW => { type_id: "nana.tree-view", tags: &["tree-view"] },
    CALENDAR_HEATMAP => { type_id: "nana.calendar-heatmap", tags: &["calendar-heatmap"], feature: "calendar" },
    IMAGE_VIEWER => { type_id: "nana.image-viewer", tags: &["image-viewer"], feature: "image-viewer" },
    NATIVE_MARKDOWN => { type_id: "nana.native-markdown", tags: &["native-markdown"], feature: "rich-text" },
    RICH_TEXT_VIEW => { type_id: "nana.rich-text", tags: &["rich-text"], feature: "rich-text" },
    DIAGRAM_VIEW => { type_id: "nana.diagram-view", tags: &["diagram-view"], feature: "diagram" },
    GRAPH_CANVAS => { type_id: "nana.graph-canvas", tags: &["graph-canvas"], feature: "graph-canvas" },
    REORDER_LIST => { type_id: "nana.reorder-list", tags: &["reorder-list"], feature: "reorder-list" },
    CHART => { type_id: "nana.chart", tags: &[], feature: "charts" },
    VIDEO => { type_id: "nana.video", tags: &["video"] },
}

/// Looks up a declared widget tag even when its implementation is compiled out.
pub fn builtin_component(tag: &str) -> Option<&'static ComponentDescriptor> {
    let normalized = normalize_tag(tag);
    WIDGET_COMPONENTS
        .iter()
        .find(|entry| entry.type_id == tag || entry.tags.contains(&normalized.as_str()))
}

/// Registers widget descriptors and widget capability hooks on `cx`.
pub fn register_builtins(cx: &mut AppContext) {
    cx.register_component_descriptors(WIDGET_COMPONENTS);
    let caps = cx_capabilities_mut(cx);
    caps.add_inspect_control(InspectControlHook(crate::view::controls::inspect_control));
    caps.add_edit_control(EditControlHook(crate::view::controls::edit_control));
    caps.add_collection_nav(&crate::data_table::TABLE_COLLECTION_NAV);
    caps.add_edit_canceller(crate::data_table::DataTable::cancel_column_resize);
    caps.add_pointer_hooks::<nana_ui_runtime::TableCell>(&crate::data_table::TABLE_CELL_POINTER);
    caps.add_pointer_ops::<nana_ui_runtime::TableCell>(&crate::data_table::TABLE_CELL_POINTER_OPS);
    crate::list_selection::install_list_selection_capabilities(caps);
    crate::toast::install_toast_capabilities(caps);
    crate::value_input::install_number_input_capabilities(caps);
    crate::media_transport::install_media_transport_capabilities(caps);
    crate::color_field::install_color_picker_capabilities(caps);
    #[cfg(feature = "charts")]
    caps.add_post_layout_doc(crate::charts_tooltip::position_chart_tooltips);
    #[cfg(feature = "rich-text")]
    {
        static RICH_TEXT_MEASURE_OPS: RichTextMeasureOps = RichTextMeasureOps {
            text_selection_bounds: crate::rich_text::rich_text_selection_bounds,
            focused_selected_text: crate::rich_text::focused_selected_text,
        };
        caps.set_rich_text_measure_ops(&RICH_TEXT_MEASURE_OPS);
    }
}
