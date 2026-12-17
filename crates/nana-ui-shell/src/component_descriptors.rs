//! Shell component identity declarations shared by registration and capability queries.
//! These are metadata only; `ComponentRegistry` remains the sole instantiation ABI.

use nana_ui_runtime::__framework::cx_capabilities_mut;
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

/// Registers widget + shell component descriptors and shell capability hooks on `cx`.
pub fn register_builtins(cx: &mut AppContext) {
    nana_ui_widgets::register_builtins(cx);
    cx.register_component_descriptors(SHELL_COMPONENTS);
    let caps = cx_capabilities_mut(cx);
    caps.add_inspect_control(InspectControlHook(crate::view::controls::inspect_control));
    caps.add_edit_control(EditControlHook(crate::view::controls::edit_control));
    caps.add_edit_canceller(crate::DynamicForm::cancel_focused_draft);
    caps.set_menu_bar_ops(&crate::app_menu_bar::MENU_BAR_OPS);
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
    fn menu_bar_ops_wired_by_register_builtins_and_component_behavior() {
        let mut cx = AppContext::new();
        assert!(cx_capabilities(&cx).get::<MenuBarOps>().is_none());
        register_builtins(&mut cx);
        let ops = cx_capabilities(&cx)
            .get::<MenuBarOps>()
            .copied()
            .expect("register_builtins wires MenuBarOps");
        assert!((ops.menu_aim_deadline)(&cx).is_none());

        let mut bare = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        let bar = bare
            .create_component(
                doc,
                crate::AppMenuBar::new(nana_ui_core::MenuBar::default()),
            )
            .unwrap();
        let behavior_ops = cx_capabilities(&bare)
            .get::<MenuBarOps>()
            .copied()
            .expect("AppMenuBar::BEHAVIOR wires MenuBarOps");
        assert!((behavior_ops.is_menu_bar_node)(&bare, bar.stable_id()));
        (behavior_ops.cancel_alt)(&mut bare);
        assert!((behavior_ops.menu_aim_deadline)(&bare).is_none());
    }
}
