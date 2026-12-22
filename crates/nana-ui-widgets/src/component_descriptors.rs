//! Builtin identity declarations and capability registration for `nana-ui-widgets`.

use nana_ui_runtime::__framework::cx_capabilities_mut;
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
    QR_CODE => { type_id: "nana.qr-code", tags: &["qr-code"] },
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

/// Registers widget descriptors, and the capabilities widgets add to types of
/// the runtime (`TableCell`, `ListItem`).
///
/// A widget's own capabilities stay out: its [`TypeBehavior::capabilities`]
/// and [`TypeBehavior::control`] install them with its first node, so a
/// program links only those of the widgets it creates.
///
/// [`TypeBehavior::capabilities`]: nana_ui_runtime::scene_contract::TypeBehavior::capabilities
/// [`TypeBehavior::control`]: nana_ui_runtime::scene_contract::TypeBehavior::control
pub fn register_builtins(cx: &mut AppContext) {
    cx.register_component_descriptors(WIDGET_COMPONENTS);
    let caps = cx_capabilities_mut(cx);
    caps.add_collection_nav(&crate::data_table::TABLE_COLLECTION_NAV);
    caps.add_edit_canceller(crate::data_table::DataTable::cancel_column_resize);
    caps.add_pointer_hooks::<nana_ui_runtime::TableCell>(&crate::data_table::TABLE_CELL_POINTER);
    caps.add_pointer_ops::<nana_ui_runtime::TableCell>(&crate::data_table::TABLE_CELL_POINTER_OPS);
    crate::list_selection::install_list_selection_capabilities(caps);
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_runtime::__framework::cx_capabilities;
    use nana_ui_runtime::__framework::hooks::{
        AutoOverlayOps, ColorPickerOps, NumericStepOps, ToastOps,
    };
    use nana_ui_runtime::{ComponentTypeId, DocumentId};

    #[test]
    fn descriptors_resolve_before_any_widget_exists() {
        let mut cx = AppContext::new();
        register_builtins(&mut cx);
        for entry in WIDGET_COMPONENTS.iter().filter(|entry| entry.compiled) {
            for tag in entry.tags {
                assert_eq!(
                    cx.resolve_component_tag(tag).map(ComponentTypeId::as_str),
                    Some(entry.type_id)
                );
            }
        }
    }

    #[test]
    fn a_widgets_capabilities_come_with_its_first_node() {
        let mut cx = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        register_builtins(&mut cx);
        let caps = cx_capabilities(&cx);
        assert!(caps.get::<NumericStepOps>().is_none());
        assert!(caps.get::<ToastOps>().is_none());
        assert!(caps.get::<ColorPickerOps>().is_none());
        assert!(caps.get::<AutoOverlayOps>().is_none());

        cx.create_component(doc, crate::NumberInput::new(1.0))
            .unwrap();
        assert!(cx_capabilities(&cx).get::<NumericStepOps>().is_some());
        cx.create_component(doc, crate::Toast::new("Saved", crate::ToastTone::Info))
            .unwrap();
        assert!(cx_capabilities(&cx).get::<ToastOps>().is_some());
        cx.create_component(doc, crate::ColorField::new([0.0, 0.0, 0.0, 1.0]))
            .unwrap();
        assert!(cx_capabilities(&cx).get::<ColorPickerOps>().is_some());
        cx.create_component(doc, crate::MediaTransportBar::new())
            .unwrap();
        assert!(cx_capabilities(&cx).get::<AutoOverlayOps>().is_some());
    }

    #[cfg(feature = "rich-text")]
    #[test]
    fn rich_text_capabilities_come_with_its_first_node() {
        use nana_ui_runtime::__framework::hooks::{RichTextMeasureOps, TouchTextDragOps};
        let mut cx = AppContext::new();
        register_builtins(&mut cx);
        assert!(cx_capabilities(&cx).get::<TouchTextDragOps>().is_none());
        cx.create_component(DocumentId::new(1).unwrap(), crate::NativeMarkdown::new())
            .unwrap();
        assert!(cx_capabilities(&cx).get::<TouchTextDragOps>().is_some());
        assert!(cx_capabilities(&cx).get::<RichTextMeasureOps>().is_some());
    }

    #[test]
    fn a_widget_control_is_inspected_and_edited_through_its_type() {
        let mut cx = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        register_builtins(&mut cx);
        let chip = cx.create_component(doc, crate::Chip::new("Tag")).unwrap();
        let number = cx
            .create_component(doc, crate::NumberInput::new(1.0))
            .unwrap();

        assert_eq!(cx.inspect(chip.stable_id()).unwrap().control, Some("Chip"));
        let inspection = cx.inspect(number.stable_id()).unwrap();
        assert_eq!(inspection.control, Some("NumberInput"));
        assert!(!inspection.fields.is_empty());
        cx.set_field(number.stable_id(), "value", "4").unwrap();
        assert_eq!(cx.read(number, |input| input.value).unwrap(), 4.0);
        assert!(cx.set_field(chip.stable_id(), "nope", "1").is_err());
    }
}
