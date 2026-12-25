//! Shell component identity declarations shared by registration and capability queries.
//! These are metadata only; `ComponentRegistry` remains the sole instantiation ABI.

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
        pub const SHELL_COMPONENTS: &[ComponentDescriptor] = &[$($name),*];
    };
    (@feature) => { None };
    (@feature $feature:literal) => { Some($feature) };
    (@compiled) => { true };
    (@compiled $feature:literal) => { cfg!(feature = $feature) };
}

descriptors! {
    PANEL => { type_id: "nana.panel", tags: &["panel"] },
    DYNAMIC_FORM => { type_id: "nana.dynamic-form", tags: &["dynamic-form", "property-surface"] },
    AREA_LAYOUT => { type_id: "nana.area-layout", tags: &["area-layout"], feature: "area-layout" },
    WORKSPACE => { type_id: "nana.workspace", tags: &["workspace"] },
    DOCK => { type_id: "nana.dock", tags: &["dock"], feature: "dock" },
    SPLIT_PANE => { type_id: "nana.split-pane", tags: &["split-pane"] },
    APP_SHELL => { type_id: "nana.app-shell", tags: &["app-shell"] },
    SIDEBAR_FRAME => { type_id: "nana.sidebar-frame", tags: &["sidebar-frame"] },
    SIDEBAR_ROW => { type_id: "nana.sidebar-row", tags: &["sidebar-row"] },
    SETTINGS_ROW => { type_id: "nana.settings-row", tags: &["settings-row"] },
    SETTINGS_CARD => { type_id: "nana.settings-card", tags: &["settings-card"] },
    SETTINGS_PAGE => { type_id: "nana.settings-page", tags: &["settings-page"] },
    SETTINGS_COLLAPSIBLE_CARD => { type_id: "nana.settings-collapsible-card", tags: &["settings-collapsible-card"] },
    DESKTOP_SHELL => { type_id: "nana.desktop-shell", tags: &["desktop-shell"] },
    APP_TITLE_BAR => { type_id: "nana.app-title-bar", tags: &["app-title-bar"] },
    PANE_CHROME => { type_id: "nana.pane-chrome", tags: &["pane-chrome"] },
    SIDEBAR_SECTION => { type_id: "nana.sidebar-section", tags: &["sidebar-section"] },
    SIDEBAR_FOOTER => { type_id: "nana.sidebar-footer", tags: &["sidebar-footer"] },
}

/// Looks up a declared shell tag even when its implementation is compiled out.
pub fn builtin_component(tag: &str) -> Option<&'static ComponentDescriptor> {
    let normalized = normalize_tag(tag);
    SHELL_COMPONENTS
        .iter()
        .find(|entry| entry.type_id == tag || entry.tags.contains(&normalized.as_str()))
}

/// Registers widget and shell component descriptors on `cx`.
///
/// A shell component's capabilities come with its first node
/// ([`TypeBehavior::capabilities`]), so a program links only those of the
/// components it creates.
///
/// [`TypeBehavior::capabilities`]: nana_ui_runtime::scene_contract::TypeBehavior::capabilities
pub fn register_builtins(cx: &mut AppContext) {
    nana_ui_widgets::register_builtins(cx);
    cx.register_component_descriptors(SHELL_COMPONENTS);
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_runtime::__framework::cx_capabilities;
    use nana_ui_runtime::__framework::hooks::MenuBarOps;
    use nana_ui_runtime::DocumentId;

    #[test]
    fn area_layout_descriptor_matches_feature_gate() {
        assert_eq!(AREA_LAYOUT.type_id, "nana.area-layout");
        assert_eq!(AREA_LAYOUT.tags, &["area-layout"]);
        assert_eq!(AREA_LAYOUT.required_feature, Some("area-layout"));
        assert_eq!(AREA_LAYOUT.compiled, cfg!(feature = "area-layout"));
        assert_eq!(builtin_component("area-layout"), Some(&AREA_LAYOUT));
        assert_eq!(builtin_component("nana.area-layout"), Some(&AREA_LAYOUT));
    }

    #[test]
    fn menu_bar_ops_come_with_the_first_menu_bar() {
        let mut cx = AppContext::new();
        register_builtins(&mut cx);
        assert!(cx_capabilities(&cx).get::<MenuBarOps>().is_none());

        let doc = DocumentId::new(1).unwrap();
        let bar = cx
            .create_component(
                doc,
                crate::AppMenuBar::new(nana_ui_core::MenuBar::default()),
            )
            .unwrap();
        let ops = cx_capabilities(&cx)
            .get::<MenuBarOps>()
            .copied()
            .expect("AppMenuBar::BEHAVIOR wires MenuBarOps");
        assert!((ops.is_menu_bar_node)(&cx, bar.stable_id()));
        (ops.cancel_alt)(&mut cx);
        assert!((ops.menu_aim_deadline)(&cx).is_none());
    }

    #[test]
    fn a_shell_control_is_inspected_and_edited_through_its_type() {
        let mut cx = AppContext::new();
        register_builtins(&mut cx);
        let doc = DocumentId::new(1).unwrap();
        let panel = cx
            .create_component(doc, crate::Panel::new("Files"))
            .unwrap();
        let node = panel.stable_id();

        let inspection = cx.inspect(node).unwrap();
        assert_eq!(inspection.control, Some("Panel"));
        let label = |cx: &AppContext| {
            let fields = cx.inspect(node).unwrap().fields;
            let field = fields.into_iter().find(|field| field.name == "label");
            field.expect("label").value
        };
        assert_eq!(label(&cx), "\"Files\"");
        cx.set_field(node, "label", "Search").unwrap();
        assert_eq!(label(&cx), "\"Search\"");
        assert!(
            cx.set_field(node, "nope", "1")
                .unwrap_err()
                .contains("nope")
        );
    }

    #[test]
    fn a_number_field_of_a_form_cancels_before_the_form_does() {
        use nana_ui_runtime::__framework::hooks::EditCancellerHook;
        let doc = DocumentId::new(1).unwrap();
        let cancellers = |cx: &AppContext| {
            cx_capabilities(cx)
                .handlers::<EditCancellerHook>()
                .iter()
                .map(|hook| hook.0 as usize)
                .collect::<Vec<_>>()
        };
        let mut numbers = AppContext::new();
        numbers
            .create_component(doc, nana_ui_widgets::NumberInput::new(1.0))
            .unwrap();
        let number = cancellers(&numbers)[0];

        let mut cx = AppContext::new();
        cx.create_component(doc, crate::DynamicForm::default())
            .unwrap();
        let order = cancellers(&cx);
        let form = crate::DynamicForm::cancel_focused_draft
            as fn(&mut AppContext, DocumentId) -> Result<bool, nana_ui_runtime::FrameworkError>
            as usize;
        let at = |hook| order.iter().position(|entry| *entry == hook).unwrap();
        assert!(at(number) < at(form));
    }
}
