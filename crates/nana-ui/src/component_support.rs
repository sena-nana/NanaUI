//! Public, read-only component capabilities.
//!
//! This catalog projects build availability and behavior and is the single
//! source for NanaUI's internal default-backend decision. It must not be used
//! to maintain parallel application state.

use std::fmt;

/// Stable semantic identity of a NanaUI component across backend migrations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ComponentId(&'static str);

impl ComponentId {
    pub const fn new(value: &'static str) -> Self {
        Self(value)
    }

    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for ComponentId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

/// Stable behavior that consumers can rely on for a component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ComponentCapability {
    Render,
    Pointer,
    Keyboard,
    Focus,
    Ime,
    Accessibility,
    Animation,
    Overlay,
    Gpu,
    Persistence,
}

/// Broad catalog grouping; this does not own application navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ComponentFamily {
    Primitive,
    Control,
    Data,
    Feedback,
    Navigation,
    Overlay,
    Workspace,
    Media,
    Gpu,
}

/// Immutable support facts for one public component identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComponentSupport {
    pub id: ComponentId,
    pub name: &'static str,
    pub family: ComponentFamily,
    /// Cargo feature required by the current public implementation, if any.
    pub required_feature: Option<&'static str>,
    /// Whether the required implementation is compiled in this build.
    pub compiled: bool,
    pub capabilities: &'static [ComponentCapability],
}

impl ComponentSupport {
    pub fn supports(&self, capability: ComponentCapability) -> bool {
        self.capabilities.contains(&capability)
    }
}

macro_rules! component_catalog {
    ($(
        $constant:ident => {
            id: $id:literal,
            name: $name:literal,
            family: $family:ident,
            feature: $feature:expr,
            compiled: $compiled:expr,
            capabilities: [$($capability:ident),* $(,)?]
        }
    ),* $(,)?) => {
        /// Stable component identities. New identities are additive; existing
        /// values must not be renamed as part of a backend migration.
        pub mod component_ids {
            use super::ComponentId;

            $(pub const $constant: ComponentId = ComponentId::new($id);)*
        }

        static COMPONENT_CATALOG: &[ComponentSupport] = &[
            $(ComponentSupport {
                id: component_ids::$constant,
                name: $name,
                family: ComponentFamily::$family,
                required_feature: $feature,
                compiled: $compiled,
                capabilities: &[$(ComponentCapability::$capability),*],
            }),*
        ];
    };
}

component_catalog! {
    TEXT => { id: "text", name: "Text", family: Primitive, feature: None, compiled: true, capabilities: [Render, Accessibility] },
    BUTTON => { id: "button", name: "Button", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    TEXT_INPUT => { id: "text-input", name: "TextInput", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Ime, Accessibility] },
    CHECKBOX => { id: "checkbox", name: "Checkbox", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    ICON_BUTTON => { id: "icon-button", name: "IconButton", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Overlay] },
    CARD => { id: "card", name: "Card", family: Primitive, feature: None, compiled: true, capabilities: [Render, Accessibility, Animation] },
    SWITCH => { id: "switch", name: "Switch", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Animation] },
    TEXTAREA => { id: "textarea", name: "Textarea", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Ime, Accessibility] },
    HOSTED_TEXTAREA => { id: "hosted-textarea", name: "HostedTextarea", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Ime, Accessibility] },
    TERMINAL => { id: "terminal", name: "TerminalView", family: Data, feature: Some("terminal"), compiled: nana_ui_widgets::component_descriptors::TERMINAL.compiled, capabilities: [Render, Pointer, Keyboard, Focus, Ime, Accessibility] },
    DIFF_VIEW => { id: "diff", name: "DiffView", family: Data, feature: Some("diff-view"), compiled: nana_ui_widgets::component_descriptors::DIFF.compiled, capabilities: [Render, Pointer, Accessibility] },
    PAINT_SCRIPT => { id: "paint-script", name: "PaintScript", family: Primitive, feature: Some("paint-script"), compiled: cfg!(feature = "paint-script"), capabilities: [Render] },
    RANGE_FIELD => { id: "range-field", name: "RangeField", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    SCRUB_FIELD => { id: "scrub-field", name: "ScrubField", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Ime, Accessibility] },
    TIMELINE_EDITOR => { id: "timeline-editor", name: "TimelineEditor", family: Data, feature: Some("timeline"), compiled: cfg!(feature = "timeline"), capabilities: [Render, Pointer, Accessibility, Persistence] },
    PROPERTY_GRID => { id: "property-grid", name: "PropertyGrid", family: Data, feature: Some("property-grid"), compiled: cfg!(feature = "property-grid"), capabilities: [Render, Pointer, Keyboard, Accessibility, Persistence] },
    AREA_LAYOUT => { id: "area-layout", name: "AreaLayout", family: Workspace, feature: Some("area-layout"), compiled: cfg!(feature = "area-layout"), capabilities: [Render, Pointer, Accessibility, Persistence] },
    APP_MENU_BAR => { id: "app-menu-bar", name: "AppMenuBar", family: Navigation, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Accessibility, Overlay] },
    SELECT => { id: "select", name: "Select", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Overlay] },
    SEGMENTED_CONTROL => { id: "segmented-control", name: "SegmentedControl", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    TABS => { id: "tabs", name: "Tabs", family: Navigation, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    REORDER_LIST => { id: "reorder-list", name: "ReorderList", family: Navigation, feature: Some("reorder-list"), compiled: nana_ui_widgets::component_descriptors::REORDER_LIST.compiled, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    CALENDAR_HEATMAP => { id: "calendar-heatmap", name: "CalendarHeatmap", family: Data, feature: Some("calendar"), compiled: nana_ui_widgets::component_descriptors::CALENDAR_HEATMAP.compiled, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    CHART => { id: "chart", name: "Chart", family: Data, feature: Some("charts"), compiled: nana_ui_widgets::component_descriptors::CHART.compiled, capabilities: [Render, Accessibility, Pointer, Animation, Overlay] },
    PROGRESS => { id: "progress", name: "Progress", family: Feedback, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    SPINNER => { id: "spinner", name: "Spinner", family: Feedback, feature: None, compiled: true, capabilities: [Render, Animation, Accessibility] },
    SKELETON => { id: "skeleton", name: "Skeleton", family: Feedback, feature: None, compiled: true, capabilities: [Render, Animation] },
    LEVEL_METER => { id: "level-meter", name: "LevelMeter", family: Feedback, feature: None, compiled: true, capabilities: [Render, Accessibility] },
    STATUS_BADGE => { id: "status-badge", name: "StatusBadge", family: Feedback, feature: None, compiled: true, capabilities: [Render, Accessibility] },
    STATUS_DOT => { id: "status-dot", name: "StatusDot", family: Feedback, feature: None, compiled: true, capabilities: [Render, Accessibility] },
    VALIDATION_MESSAGE => { id: "validation-message", name: "ValidationMessage", family: Feedback, feature: None, compiled: true, capabilities: [Render, Accessibility] },
    TOAST => { id: "toast", name: "Toast", family: Feedback, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Overlay] },
    TOAST_STACK => { id: "toast-stack", name: "ToastStack", family: Feedback, feature: None, compiled: true, capabilities: [Render, Pointer, Accessibility, Animation, Overlay] },
    COMMAND_PALETTE => { id: "command-palette", name: "CommandPalette", family: Overlay, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Ime, Accessibility, Overlay] },
    DIALOG => { id: "dialog", name: "Dialog", family: Overlay, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Overlay] },
    CONFIRM_DIALOG => { id: "confirm-dialog", name: "ConfirmDialog", family: Overlay, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Overlay] },
    DRAWER => { id: "drawer", name: "Drawer", family: Overlay, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Overlay] },
    TOOLTIP => { id: "tooltip", name: "Tooltip", family: Overlay, feature: None, compiled: true, capabilities: [Render, Accessibility, Overlay] },
    POPOVER => { id: "popover", name: "Popover", family: Overlay, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Overlay] },
    ACTION_MENU => { id: "action-menu", name: "ActionMenu", family: Overlay, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Overlay] },
    CONTEXT_MENU => { id: "context-menu", name: "ContextMenu", family: Overlay, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Overlay] },
    ACTION_MENU_ITEM => { id: "action-menu-item", name: "ActionMenuItem", family: Overlay, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Overlay] },
    ANCHORED_ACTION_MENU => { id: "anchored-action-menu", name: "AnchoredActionMenu", family: Overlay, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Overlay] },
    OVERLAY_HOST => { id: "overlay-host", name: "OverlayHost", family: Overlay, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Overlay] },
    DROPDOWN => { id: "dropdown", name: "Dropdown", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Overlay] },
    SEARCH_DROPDOWN => { id: "search-dropdown", name: "SearchDropdown", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Ime, Accessibility, Overlay] },
    TREE_VIEW => { id: "tree-view", name: "TreeView", family: Navigation, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    SIDEBAR_FRAME => { id: "sidebar-frame", name: "SidebarFrame", family: Navigation, feature: None, compiled: true, capabilities: [Render, Accessibility] },
    SIDEBAR_SECTION => { id: "sidebar-section", name: "SidebarSection", family: Navigation, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Animation] },
    SIDEBAR_ROW => { id: "sidebar-row", name: "SidebarRow", family: Navigation, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    SIDEBAR_FOOTER => { id: "sidebar-footer", name: "SidebarFooter", family: Navigation, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    KEY_CAPTURE_LAYER => { id: "key-capture-layer", name: "KeyCaptureLayer", family: Control, feature: None, compiled: true, capabilities: [Keyboard, Focus, Accessibility] },
    KEYMAP_LAYER => { id: "keymap-layer", name: "KeymapLayer", family: Control, feature: None, compiled: true, capabilities: [Keyboard, Focus] },
    NATIVE_MARKDOWN => { id: "native-markdown", name: "NativeMarkdown", family: Data, feature: Some("rich-text"), compiled: nana_ui_widgets::component_descriptors::NATIVE_MARKDOWN.compiled, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    SELECTABLE_RICH_TEXT => { id: "selectable-rich-text", name: "SelectableRichText", family: Data, feature: Some("rich-text"), compiled: nana_ui_widgets::component_descriptors::NATIVE_MARKDOWN.compiled, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    DIAGRAM_VIEW => { id: "diagram-view", name: "DiagramView", family: Data, feature: Some("diagram"), compiled: nana_ui_widgets::component_descriptors::DIAGRAM_VIEW.compiled, capabilities: [Render, Accessibility] },
    QR_CODE => { id: "qr-code", name: "QrCodeCanvas", family: Data, feature: None, compiled: true, capabilities: [Render, Accessibility] },
    GRAPH_CANVAS => { id: "graph-canvas", name: "GraphCanvas", family: Data, feature: Some("graph-canvas"), compiled: nana_ui_widgets::component_descriptors::GRAPH_CANVAS.compiled, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Gpu] },
    GRAPH_MINIMAP => { id: "graph-minimap", name: "GraphMinimap", family: Data, feature: Some("graph-canvas"), compiled: nana_ui_widgets::component_descriptors::GRAPH_CANVAS.compiled, capabilities: [Render, Pointer, Accessibility] },
    IMAGE_VIEWER => { id: "image-viewer", name: "ImageViewer", family: Media, feature: Some("image-viewer"), compiled: nana_ui_widgets::component_descriptors::IMAGE_VIEWER.compiled, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    XY_PAD => { id: "xy-pad", name: "XYPad", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    FORM_FIELD => { id: "form-field", name: "FormField", family: Control, feature: None, compiled: true, capabilities: [Render, Accessibility] },
    DYNAMIC_FORM => { id: "dynamic-form", name: "DynamicForm", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Ime, Accessibility] },
    LABELED_VALUE => { id: "labeled-value", name: "LabeledValue", family: Data, feature: None, compiled: true, capabilities: [Render, Accessibility] },
    EMPTY_STATE => { id: "empty-state", name: "EmptyState", family: Feedback, feature: None, compiled: true, capabilities: [Render, Accessibility] },
    INTERACTIVE_CARD => { id: "interactive-card", name: "InteractiveCard", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    LIST_ITEM => { id: "list-item", name: "ListItem", family: Navigation, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    THUMBNAIL => { id: "thumbnail", name: "Thumbnail", family: Primitive, feature: None, compiled: true, capabilities: [Render, Gpu, Animation, Accessibility] },
    CHIP => { id: "chip", name: "Chip", family: Control, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    AVATAR => { id: "avatar", name: "Avatar", family: Primitive, feature: None, compiled: true, capabilities: [Render, Gpu, Accessibility] },
    DOCK_PANEL => { id: "dock-panel", name: "DockPanel", family: Workspace, feature: Some("dock"), compiled: nana_ui_shell::component_descriptors::DOCK.compiled, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Persistence] },
    WORKSPACE => { id: "workspace", name: "Workspace", family: Workspace, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Animation, Persistence] },
    DOCK => { id: "dock", name: "Dock", family: Workspace, feature: Some("dock"), compiled: nana_ui_shell::component_descriptors::DOCK.compiled, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Animation, Persistence] },
    SPLIT_PANE => { id: "split-pane", name: "SplitPane", family: Workspace, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Persistence] },
    PANE_CHROME => { id: "pane-chrome", name: "PaneChrome", family: Workspace, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    PANE_TREE => { id: "pane-tree", name: "PaneTree", family: Workspace, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Persistence] },
    APP_SHELL => { id: "app-shell", name: "AppShell", family: Workspace, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    APP_TITLE_BAR => { id: "app-title-bar", name: "AppTitleBar", family: Workspace, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility] },
    SETTINGS => { id: "settings", name: "Settings", family: Workspace, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Persistence] },
    APPEARANCE_SECTION => { id: "appearance-section", name: "AppearanceSection", family: Workspace, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Persistence] },
    ABOUT_SECTION => { id: "about-section", name: "AboutSection", family: Workspace, feature: None, compiled: true, capabilities: [Render, Accessibility] },
    SETTINGS_COLLAPSIBLE_CARD => { id: "settings-collapsible-card", name: "SettingsCollapsibleCard", family: Workspace, feature: None, compiled: true, capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Persistence] },
    GPU_VIEW => { id: "gpu-view", name: "GpuView", family: Gpu, feature: Some("gpu"), compiled: cfg!(feature = "gpu"), capabilities: [Render, Pointer, Gpu] },
    GPU_TEXTURE_VIEW => { id: "gpu-texture-view", name: "GpuTextureView", family: Gpu, feature: Some("gpu"), compiled: cfg!(feature = "gpu"), capabilities: [Render, Pointer, Focus, Accessibility, Gpu] },
    HOST_SURFACE => { id: "host-surface", name: "HostSurface", family: Gpu, feature: Some("gpu"), compiled: cfg!(feature = "gpu"), capabilities: [Render, Pointer, Keyboard, Focus, Accessibility, Gpu] },
}

/// Complete catalog for this NanaUI build.
pub const fn component_catalog() -> &'static [ComponentSupport] {
    COMPONENT_CATALOG
}

/// Look up support facts without selecting or changing a renderer.
pub fn component_support(id: ComponentId) -> Option<&'static ComponentSupport> {
    COMPONENT_CATALOG.iter().find(|support| support.id == id)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn catalog_has_unique_stable_identities_and_real_capabilities() {
        let mut ids = BTreeSet::new();
        for support in component_catalog() {
            assert!(!support.id.as_str().is_empty());
            assert!(!support.name.is_empty());
            assert!(!support.capabilities.is_empty());
            assert!(ids.insert(support.id));
            assert_eq!(component_support(support.id), Some(support));
        }
    }

    #[test]
    fn overlapping_runtime_descriptors_keep_build_availability_in_sync() {
        for support in component_catalog() {
            let Some(descriptor) =
                nana_ui_runtime::component_descriptors::builtin_component(support.id.as_str())
            else {
                // The public catalog also contains composite, host-only, and
                // facade entries which intentionally have no runtime
                // descriptor. Only compare identities that both layers own.
                continue;
            };
            // `gpu` gates only nana-ui's half of an always-declared GPU node.
            if support.required_feature == Some("gpu") {
                continue;
            }

            assert_eq!(
                (support.required_feature, support.compiled),
                (descriptor.required_feature, descriptor.compiled),
                "component availability drift for {}",
                support.id
            );
        }
    }

    #[test]
    fn qualified_components_route_only_reviewed_runtime_paths() {
        for id in [
            component_ids::TEXT,
            component_ids::BUTTON,
            component_ids::TEXT_INPUT,
            component_ids::CHECKBOX,
            component_ids::ICON_BUTTON,
            component_ids::SWITCH,
            component_ids::CARD,
            component_ids::LIST_ITEM,
            component_ids::THUMBNAIL,
            component_ids::CHIP,
            component_ids::AVATAR,
            component_ids::RANGE_FIELD,
            component_ids::SEGMENTED_CONTROL,
            component_ids::STATUS_BADGE,
            component_ids::VALIDATION_MESSAGE,
            component_ids::EMPTY_STATE,
            component_ids::LABELED_VALUE,
            component_ids::PROGRESS,
            component_ids::SPINNER,
            component_ids::TABS,
            component_ids::SKELETON,
            component_ids::LEVEL_METER,
            component_ids::FORM_FIELD,
            component_ids::DYNAMIC_FORM,
            component_ids::INTERACTIVE_CARD,
            component_ids::TEXTAREA,
            component_ids::HOSTED_TEXTAREA,
            component_ids::REORDER_LIST,
            component_ids::CALENDAR_HEATMAP,
            component_ids::CHART,
            component_ids::KEY_CAPTURE_LAYER,
            component_ids::KEYMAP_LAYER,
            component_ids::NATIVE_MARKDOWN,
            component_ids::SELECTABLE_RICH_TEXT,
            component_ids::IMAGE_VIEWER,
            component_ids::GRAPH_CANVAS,
            component_ids::GPU_VIEW,
            component_ids::GPU_TEXTURE_VIEW,
            component_ids::HOST_SURFACE,
            component_ids::TOOLTIP,
            component_ids::DIALOG,
            component_ids::CONFIRM_DIALOG,
            component_ids::DRAWER,
            component_ids::TOAST,
            component_ids::TOAST_STACK,
            component_ids::XY_PAD,
            component_ids::QR_CODE,
            component_ids::DIAGRAM_VIEW,
            component_ids::SELECT,
            component_ids::POPOVER,
            component_ids::ACTION_MENU,
            component_ids::ACTION_MENU_ITEM,
            component_ids::ANCHORED_ACTION_MENU,
            component_ids::CONTEXT_MENU,
            component_ids::OVERLAY_HOST,
            component_ids::DROPDOWN,
            component_ids::SEARCH_DROPDOWN,
            component_ids::COMMAND_PALETTE,
            component_ids::TREE_VIEW,
            component_ids::SIDEBAR_ROW,
            component_ids::SETTINGS,
            component_ids::SIDEBAR_FRAME,
            component_ids::SIDEBAR_SECTION,
            component_ids::SIDEBAR_FOOTER,
            component_ids::APPEARANCE_SECTION,
            component_ids::ABOUT_SECTION,
            component_ids::SETTINGS_COLLAPSIBLE_CARD,
            component_ids::WORKSPACE,
            component_ids::DOCK,
            component_ids::DOCK_PANEL,
            component_ids::SPLIT_PANE,
            component_ids::PANE_CHROME,
            component_ids::PANE_TREE,
            component_ids::APP_SHELL,
            component_ids::APP_TITLE_BAR,
            component_ids::SCRUB_FIELD,
            component_ids::TIMELINE_EDITOR,
            component_ids::PROPERTY_GRID,
            component_ids::AREA_LAYOUT,
            component_ids::DIFF_VIEW,
            component_ids::PAINT_SCRIPT,
            component_ids::TERMINAL,
        ] {
            let support = component_support(id).expect("qualified component is cataloged");
            assert_eq!(support.id, id);
        }
    }

    #[test]
    fn hosted_textarea_public_export_is_the_runtime_highlighter() {
        let hosted = component_support(component_ids::HOSTED_TEXTAREA)
            .expect("hosted textarea is cataloged");

        assert!(hosted.compiled);
        let _: nana_ui_runtime::HostedTextarea =
            crate::runtime::HostedTextarea::new("fn main() {}", "rs");
        let _: nana_ui_runtime::KeyCaptureLayer = crate::runtime::KeyCaptureLayer::new();
        let _: nana_ui_runtime::KeymapLayer = crate::runtime::KeymapLayer::new(
            nana_ui_runtime::Keymap::new([]),
            nana_ui_core::KeyContext::default(),
            nana_ui_runtime::ActionRegistry::new(),
        );
    }

    #[cfg(all(
        feature = "calendar",
        feature = "charts",
        feature = "reorder-list",
        feature = "rich-text",
        feature = "image-viewer"
    ))]
    #[test]
    fn candidate_cutover_public_exports_include_new_runtime_leaves() {
        let _: nana_ui_widgets::CalendarHeatmap = crate::runtime::CalendarHeatmap::new([]);
        let _: nana_ui_widgets::Chart =
            crate::runtime::Chart::new(nana_ui_widgets::chart::ChartOption::new());
        let _: nana_ui_widgets::ReorderList = crate::runtime::ReorderList::new([]);
        let _: nana_ui_widgets::NativeMarkdown = crate::runtime::NativeMarkdown::new();
        let _: nana_ui_widgets::SelectableRichText = crate::runtime::SelectableRichText::new([]);
        let _: nana_ui_widgets::ImageViewer =
            crate::runtime::ImageViewer::new(nana_ui_widgets::ImageViewerContent::None);
    }

    #[cfg(feature = "diagram")]
    #[test]
    fn diagram_view_public_export_takes_typed_models() {
        use crate::runtime::diagram::typed::{Direction, StateDiagram, StateNode};
        let model = StateDiagram::new(Direction::LR).state(StateNode::new("idle"));
        let _: nana_ui_widgets::DiagramView = crate::runtime::DiagramView::state(model)
            .expect("one state builds")
            .emphasis(crate::runtime::diagram::Emphasis::new().node("idle"));
    }

    #[cfg(all(feature = "graph-canvas", feature = "gpu"))]
    #[test]
    fn graph_and_gpu_public_exports_are_runtime_components() {
        let _: nana_ui_widgets::GraphCanvas =
            crate::runtime::GraphCanvas::new("main", nana_ui_widgets::GraphModel::empty());
        let _: nana_ui_widgets::GraphMinimap =
            crate::runtime::GraphMinimap::new(nana_ui_widgets::GraphModel::empty());
        let _: nana_ui_runtime::GpuView = crate::runtime::GpuView::new(1);
        let _: nana_ui_runtime::GpuTextureView = crate::runtime::GpuTextureView::new("slot");
        let _: nana_ui_runtime::Thumbnail = crate::runtime::Thumbnail::empty();
    }

    #[test]
    fn runtime_facade_exports_all_runtime_controls() {
        let _: nana_ui_runtime::Text = crate::runtime::Text::new("Status");
        let _: nana_ui_runtime::Button = crate::runtime::Button::new("Run");
        let _: nana_ui_runtime::TextInput = crate::runtime::TextInput::new("main");
        let _: nana_ui_runtime::Checkbox = crate::runtime::Checkbox::new("Enabled", true);

        let _: nana_ui_runtime::StatusBadge =
            crate::runtime::StatusBadge::new("Ready", nana_ui_runtime::StatusTone::Neutral);
        let _: nana_ui_runtime::StatusDot =
            crate::runtime::StatusDot::new(nana_ui_runtime::StatusTone::Neutral);
        let _: nana_ui_runtime::ValidationMessage = crate::runtime::ValidationMessage::new(
            "Required",
            nana_ui_runtime::ValidationIntent::Danger,
        );
        let _: nana_ui_runtime::EmptyState = crate::runtime::EmptyState::new("Nothing here");
        let _: nana_ui_runtime::LabeledValue = crate::runtime::LabeledValue::new("Revision", "42");
        let _: nana_ui_runtime::SegmentedControl = crate::runtime::SegmentedControl::new();

        let _: nana_ui_runtime::Progress = crate::runtime::Progress::new(1.0, 2.0);
        let _: nana_ui_runtime::Spinner = crate::runtime::Spinner::new("Loading");
        let _: nana_ui_runtime::Thumbnail = crate::runtime::Thumbnail::empty();
        let _: nana_ui_runtime::Skeleton =
            crate::runtime::Skeleton::new(nana_ui_core::LengthSpec::Fill, 16.0);
        let _: nana_ui_runtime::LevelMeter = crate::runtime::LevelMeter::new(0.5);
        let _: nana_ui_runtime::FormField = crate::runtime::FormField::new("Name");
        let _: nana_ui_runtime::InteractiveCard = crate::runtime::InteractiveCard::new();
        let _: nana_ui_runtime::Tabs = crate::runtime::Tabs::new("code");

        let _: nana_ui_runtime::TextArea = crate::runtime::TextArea::new("notes");
        let _: nana_ui_runtime::Tooltip = crate::runtime::Tooltip::new("Hint");
        let _: nana_ui_runtime::Dialog = crate::runtime::Dialog::new("Rename");
        let _: nana_ui_runtime::ConfirmDialog =
            crate::runtime::ConfirmDialog::new("Delete", "This cannot be undone.");
        let _: nana_ui_runtime::Drawer = crate::runtime::Drawer::new("Inspector");
        let _: nana_ui_widgets::Toast =
            crate::runtime::Toast::new("Saved", nana_ui_core::ToastTone::Info);
        let _: nana_ui_widgets::ToastStack = crate::runtime::ToastStack::new();
        let _: nana_ui_widgets::XYPad =
            crate::runtime::XYPad::new(nana_ui_core::XYPadValue::new(0.5, 0.5));
        #[cfg(feature = "qr-code")]
        let _: nana_ui_widgets::QrCode = crate::runtime::QrCode::from_modules(vec![false], 1, 64.0)
            .expect("single module encodes");
        let _: nana_ui_runtime::Select = crate::runtime::Select::new(Some("code"));
        let _: nana_ui_runtime::Popover = crate::runtime::Popover::new();
        let _: nana_ui_runtime::ActionMenu = crate::runtime::ActionMenu::new();
        let _: nana_ui_runtime::ActionMenuItem = crate::runtime::ActionMenuItem::new("Rename");
        let _: nana_ui_runtime::AnchoredActionMenu =
            crate::runtime::AnchoredActionMenu::new(24.0, 36.0);
        let _: nana_ui_runtime::ContextMenu = crate::runtime::ContextMenu::new(24.0, 36.0);
        let _: nana_ui_runtime::OverlayHost = crate::runtime::OverlayHost::new();
        let _: nana_ui_runtime::Dropdown = crate::runtime::Dropdown::single(Some("code"));
        let _: nana_ui_runtime::SearchDropdown = crate::runtime::SearchDropdown::new(None::<&str>);
        let _: nana_ui_widgets::CommandPalette =
            crate::runtime::CommandPalette::new("命令面板", []);
        let _: nana_ui_widgets::TreeView = crate::runtime::TreeView::new([]);

        let _: nana_ui_shell::SidebarRow = crate::runtime::SidebarRow::new("工作区");
        let _: nana_ui_shell::SettingsRow = crate::runtime::SettingsRow::new("主题");
        let _: nana_ui_shell::SettingsCard = crate::runtime::SettingsCard::new("外观");
        let _: nana_ui_shell::SidebarFrame = crate::runtime::SidebarFrame::new();
        let _: nana_ui_shell::SidebarSection = crate::runtime::SidebarSection::new("资源");
        let _: nana_ui_shell::SidebarFooter = crate::runtime::SidebarFooter::new();
        let _: nana_ui_shell::AppearanceSection = crate::runtime::AppearanceSection::new(
            nana_ui_core::ThemeAppearance::Dark,
            nana_ui_shell::AppearanceSettings::default(),
        );
        let _: nana_ui_shell::AboutSection =
            crate::runtime::AboutSection::new(nana_ui_shell::AboutMetadata::new("NanaUI", "0"));
        let _: nana_ui_shell::SettingsCollapsibleCard =
            crate::runtime::SettingsCollapsibleCard::new(true);

        let _: nana_ui_shell::Workspace = crate::runtime::Workspace::new();
        #[cfg(feature = "dock")]
        {
            let _: nana_ui_shell::Dock =
                crate::runtime::Dock::new(nana_ui_shell::DockNode::item("main", None));
            let _: nana_ui_shell::DockPanel = crate::runtime::DockPanel::new();
        }
        let _: fn(
            &nana_ui_shell::SplitPaneModel,
            nana_ui_runtime::StableNodeId,
            nana_ui_runtime::StableNodeId,
        ) -> nana_ui_shell::SplitPane = crate::runtime::SplitPane::from_model;
        let _: nana_ui_shell::PaneChrome = crate::runtime::PaneChrome::new();
        let _: nana_ui_shell::PaneTree =
            crate::runtime::PaneTree::new(nana_ui_shell::PaneTreeNode::leaf("editor"));
        let _: nana_ui_shell::AppShell = crate::runtime::AppShell::new();
        let _: nana_ui_shell::AppTitleBar = crate::runtime::AppTitleBar::new("NanaUI");
    }

    /// A component another crate implements is compiled whenever this
    /// crate's feature asks for it. It may be compiled without it too: Cargo
    /// unifies features, so a package built alongside (devtools, the
    /// renderer) can enable that crate's feature directly.
    fn assert_forwarded(id: ComponentId, feature: &'static str, enabled: bool) {
        let support = component_support(id).unwrap();
        assert_eq!(support.required_feature, Some(feature));
        assert!(
            !enabled || support.compiled,
            "`{feature}` is enabled, so `{id}` must be compiled"
        );
    }

    #[test]
    fn feature_availability_reports_the_current_build() {
        let switch = component_support(component_ids::SWITCH).unwrap();
        assert_eq!(switch.required_feature, None);
        assert!(switch.compiled);

        let gpu = component_support(component_ids::GPU_VIEW).unwrap();
        assert_eq!(gpu.required_feature, Some("gpu"));
        assert_eq!(gpu.compiled, cfg!(feature = "gpu"));

        let area_layout = component_support(component_ids::AREA_LAYOUT).unwrap();
        assert_eq!(area_layout.required_feature, Some("area-layout"));
        assert_eq!(area_layout.compiled, cfg!(feature = "area-layout"));

        assert_forwarded(component_ids::DOCK, "dock", cfg!(feature = "dock"));

        let property_grid = component_support(component_ids::PROPERTY_GRID).unwrap();
        assert_eq!(property_grid.required_feature, Some("property-grid"));
        assert_eq!(property_grid.compiled, cfg!(feature = "property-grid"));

        let timeline = component_support(component_ids::TIMELINE_EDITOR).unwrap();
        assert_eq!(timeline.required_feature, Some("timeline"));
        assert_eq!(timeline.compiled, cfg!(feature = "timeline"));

        assert_forwarded(
            component_ids::DIAGRAM_VIEW,
            "diagram",
            cfg!(feature = "diagram"),
        );
        assert_forwarded(
            component_ids::DIFF_VIEW,
            "diff-view",
            cfg!(feature = "diff-view"),
        );

        let paint_script = component_support(component_ids::PAINT_SCRIPT).unwrap();
        assert_eq!(paint_script.required_feature, Some("paint-script"));
        assert_eq!(paint_script.compiled, cfg!(feature = "paint-script"));

        assert_forwarded(
            component_ids::TERMINAL,
            "terminal",
            cfg!(feature = "terminal"),
        );
    }

    #[test]
    fn register_builtins_resolves_extracted_descriptors_and_capabilities() {
        use nana_ui_runtime::__framework::cx_capabilities;
        #[cfg(feature = "rich-text")]
        use nana_ui_runtime::__framework::hooks::TouchTextDragOps;
        use nana_ui_runtime::__framework::hooks::{
            CodeEditorOps, MenuBarOps, NoteRichEditorScrollHook, RichEditorOps,
        };

        let rich = crate::runtime::component_descriptors::builtin_component("rich-text-editor")
            .expect("rich-text-editor descriptor");
        assert_eq!(rich.type_id, "nana.rich-text-editor");
        assert!(rich.compiled);

        let find = crate::runtime::component_descriptors::builtin_component("find-replace-bar")
            .expect("find-replace-bar descriptor");
        assert_eq!(find.type_id, "nana.find-replace-bar");
        assert!(find.compiled);

        let area = crate::runtime::component_descriptors::builtin_component("area-layout")
            .expect("area-layout descriptor");
        assert_eq!(area.type_id, "nana.area-layout");
        // The shell implements it: on with this crate's feature, and on too
        // when a package built alongside enables the shell's directly.
        assert!(!cfg!(feature = "area-layout") || area.compiled);

        let mut cx = crate::runtime::AppContext::new();
        crate::runtime::register_builtins(&mut cx);

        assert_eq!(
            cx.resolve_component_tag("rich-text-editor")
                .map(nana_ui_runtime::ComponentTypeId::as_str),
            Some("nana.rich-text-editor")
        );
        assert_eq!(
            cx.resolve_component_tag("find-replace-bar")
                .map(nana_ui_runtime::ComponentTypeId::as_str),
            Some("nana.find-replace-bar")
        );
        assert_eq!(
            cx.resolve_component_tag("area-layout")
                .map(nana_ui_runtime::ComponentTypeId::as_str),
            area.compiled.then_some("nana.area-layout")
        );

        let caps = cx_capabilities(&cx);
        assert!(caps.get::<MenuBarOps>().is_some(), "MenuBarOps registered");
        assert!(
            caps.get::<NoteRichEditorScrollHook>().is_some(),
            "NoteRichEditorScrollHook registered"
        );
        assert!(
            caps.get::<CodeEditorOps>().is_some(),
            "CodeEditorOps registered"
        );
        assert!(
            caps.get::<RichEditorOps>().is_some(),
            "RichEditorOps registered"
        );
        #[cfg(feature = "rich-text")]
        assert!(
            caps.get::<TouchTextDragOps>().is_some(),
            "TouchTextDragOps registered when rich-text is enabled"
        );
    }

    #[cfg(feature = "hosted")]
    #[test]
    fn hosted_application_window_wires_code_editor_and_shell_capabilities() {
        use nana_ui_runtime::__framework::cx_capabilities;
        use nana_ui_runtime::__framework::hooks::{
            CodeEditorOps, MenuBarOps, NoteRichEditorScrollHook, RichEditorOps,
        };

        let window = crate::ApplicationWindow::new();
        let cx = window.document.context();
        assert_eq!(
            cx.resolve_component_tag("rich-text-editor")
                .map(nana_ui_runtime::ComponentTypeId::as_str),
            Some("nana.rich-text-editor")
        );
        assert_eq!(
            cx.resolve_component_tag("find-replace-bar")
                .map(nana_ui_runtime::ComponentTypeId::as_str),
            Some("nana.find-replace-bar")
        );
        let caps = cx_capabilities(cx);
        assert!(caps.get::<MenuBarOps>().is_some(), "MenuBarOps registered");
        assert!(
            caps.get::<CodeEditorOps>().is_some(),
            "CodeEditorOps registered on hosted ApplicationWindow"
        );
        assert!(
            caps.get::<RichEditorOps>().is_some(),
            "RichEditorOps registered on hosted ApplicationWindow"
        );
        assert!(
            caps.get::<NoteRichEditorScrollHook>().is_some(),
            "NoteRichEditorScrollHook registered on hosted ApplicationWindow"
        );
    }
}
