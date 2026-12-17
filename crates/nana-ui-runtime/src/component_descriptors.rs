//! Builtin identity declarations shared by registration and capability queries.
//! These are metadata only; ComponentRegistry remains the sole instantiation ABI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComponentDescriptor {
    pub type_id: &'static str,
    pub tags: &'static [&'static str],
    pub required_feature: Option<&'static str>,
    pub compiled: bool,
}
macro_rules! descriptors {
    ($($name:ident => { type_id: $id:literal, tags: $tags:expr $(, feature: $feature:literal)? }),* $(,)?) => {
        $(pub const $name: ComponentDescriptor = ComponentDescriptor {
            type_id: $id,
            tags: $tags,
            required_feature: descriptors!(@feature $($feature)?),
            compiled: descriptors!(@compiled $($feature)?),
        };)*
        pub const BUILTIN_COMPONENTS: &[ComponentDescriptor] = &[$($name),*];
    };
    (@feature) => { None };
    (@feature $feature:literal) => { Some($feature) };
    (@compiled) => { true };
    (@compiled $feature:literal) => { cfg!(feature = $feature) };
}
descriptors! {
    STACK => { type_id: "nana.stack", tags: &["stack"] },
    COLUMN => { type_id: "nana.column", tags: &["column"] },
    ROW => { type_id: "nana.row", tags: &["row"] },
    BOX => { type_id: "nana.box", tags: &["box"] },
    DROP_TARGET => { type_id: "nana.drop-target", tags: &["drop-target"] },
    INLINE_FLOW => { type_id: "nana.inline-flow", tags: &["inline"] },
    TEXT => { type_id: "nana.text", tags: &["text"] },
    BUTTON => { type_id: "nana.button", tags: &["button"] },
    ICON_BUTTON => { type_id: "nana.icon-button", tags: &["icon-button"] },
    ICON_GLYPH => { type_id: "nana.icon", tags: &["icon", "i"] },
    CHECKBOX => { type_id: "nana.checkbox", tags: &["checkbox"] },
    DIVIDER => { type_id: "nana.divider", tags: &["divider"] },
    SWITCH => { type_id: "nana.switch", tags: &["switch"] },
    CARD => { type_id: "nana.card", tags: &["card"] },
    LIST_ITEM => { type_id: "nana.list-item", tags: &["list-item"] },
    THUMBNAIL => { type_id: "nana.thumbnail", tags: &["thumbnail"] },
    TOOLBAR => { type_id: "nana.toolbar", tags: &["toolbar"] },
    STATUS_BAR => { type_id: "nana.status-bar", tags: &["status-bar"] },
    AVATAR => { type_id: "nana.avatar", tags: &["avatar"] },
    TEXT_INPUT => { type_id: "nana.text-input", tags: &["text-input"] },
    TEXT_AREA => { type_id: "nana.textarea", tags: &["textarea"] },
    HOSTED_TEXTAREA => { type_id: "nana.hosted-textarea", tags: &["hosted-textarea"] },
    PROGRESS => { type_id: "nana.progress", tags: &["progress"] },
    SPINNER => { type_id: "nana.spinner", tags: &["spinner"] },
    STATUS_BADGE => { type_id: "nana.status-badge", tags: &["status-badge"] },
    STATUS_DOT => { type_id: "nana.status-dot", tags: &["status-dot"] },
    VALIDATION_MESSAGE => { type_id: "nana.validation-message", tags: &["validation-message"] },
    EMPTY_STATE => { type_id: "nana.empty-state", tags: &["empty-state"] },
    PATH_TEXT => { type_id: "nana.path-text", tags: &["path-text"] },
    LABELED_VALUE => { type_id: "nana.labeled-value", tags: &["labeled-value"] },
    DIALOG => { type_id: "nana.dialog", tags: &["dialog"] },
    CONFIRM_DIALOG => { type_id: "nana.confirm-dialog", tags: &["confirm-dialog"] },
    SELECT => { type_id: "nana.select", tags: &["select"] },
    TABS => { type_id: "nana.tabs", tags: &["tabs"] },
    SEGMENTED_CONTROL => { type_id: "nana.segmented", tags: &["segmented"] },
    DROPDOWN => { type_id: "nana.dropdown", tags: &["dropdown"] },
    SEARCH_DROPDOWN => { type_id: "nana.search-dropdown", tags: &["search-dropdown"] },
    DRAWER => { type_id: "nana.drawer", tags: &["drawer"] },
    POPOVER => { type_id: "nana.popover", tags: &["popover"] },
    CONTEXT_MENU => { type_id: "nana.context-menu", tags: &["context-menu"] },
    ACTION_MENU => { type_id: "nana.action-menu", tags: &["action-menu"] },
    ACTION_MENU_ITEM => { type_id: "nana.action-menu-item", tags: &["action-menu-item"] },
    TOOLTIP => { type_id: "nana.tooltip", tags: &["tooltip"] },
    FORM_FIELD => { type_id: "nana.form-field", tags: &["form-field"] },
    INTERACTIVE_CARD => { type_id: "nana.interactive-card", tags: &["interactive-card"] },
    SKELETON => { type_id: "nana.skeleton", tags: &["skeleton"] },
    LEVEL_METER => { type_id: "nana.level-meter", tags: &["level-meter"] },
    LIST => { type_id: "nana.list", tags: &["list"] },
    SCROLL_VIEW => { type_id: "nana.scroll-view", tags: &["scroll-view"] },
    TABLE => { type_id: "nana.table", tags: &["table"] },
    TABLE_ROW => { type_id: "nana.table-row", tags: &["tr"] },
    TABLE_CELL => { type_id: "nana.table-cell", tags: &["td"] },
    GPU_TEXTURE_VIEW => { type_id: "nana.gpu", tags: &["gpu"] },
    HOST_SURFACE => { type_id: "nana.host-surface", tags: &["host-surface"] },
    GPU_VIEW => { type_id: "nana.gpu-view", tags: &["gpu-view"] },
    BROWSER_VIEW => { type_id: "nana.browser-view", tags: &["browser-view"] },
    NATIVE_CONTENT => { type_id: "nana.native-content", tags: &["native-content"] },
}
/// Looks up a declared tag even when its implementation is compiled out.
pub fn builtin_component(tag: &str) -> Option<&'static ComponentDescriptor> {
    let normalized = crate::normalize_tag(tag);
    // Declared tags are already canonical; normalize only the input.
    BUILTIN_COMPONENTS
        .iter()
        .find(|entry| entry.type_id == tag || entry.tags.contains(&normalized.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The other direction (#292): every builtin the registry installs has
    /// a declaration, so capability queries know every builtin there is.
    #[test]
    fn every_installed_builtin_is_declared() {
        let context = crate::AppContext::new();
        let undeclared: Vec<_> = context
            .component_type_ids()
            .filter(|type_id| builtin_component(type_id.as_str()).is_none())
            .map(|type_id| type_id.as_str().to_owned())
            .collect();
        assert!(undeclared.is_empty(), "undeclared builtins: {undeclared:?}");
    }

    #[test]
    fn declarations_match_installed_component_registry() {
        let context = crate::AppContext::new();
        for descriptor in BUILTIN_COMPONENTS {
            for tag in descriptor.tags {
                assert_eq!(
                    context
                        .resolve_component_tag(tag)
                        .map(crate::ComponentTypeId::as_str),
                    descriptor.compiled.then_some(descriptor.type_id),
                    "{tag}"
                );
            }
        }
    }
}
