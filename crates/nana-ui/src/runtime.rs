//! Canonical application API.
//!
//! Prefer this module over crate-root widget re-exports. New trees use
//! `AppContext::mount_view_root` and `AppContext::mount_view`. See
//! [`docs/reference/l3-authoring.md`](../../../docs/reference/l3-authoring.md) and
//! [`docs/reference/application-api.md`](../../../docs/reference/application-api.md).
//!
//! Typed views and `register_component` live here. Scene types are also under
//! [`host`]; frame counters under [`perf`]. [`internal`] is reserved for host
//! adapters and migration checks — not a second product contract.

/// Scene host: retained document, render scene, opaque GPU slot keys.
pub mod host {
    pub use nana_ui_headless::{RuntimeDocument, RuntimeFrameUpdate};
    pub use nana_ui_scene::{SceneChangeMark, SceneChangeStamp, SceneChanges, SceneDelta, UiScene};
    #[cfg(feature = "graph-canvas")]
    pub use nana_ui_scene_ir::GRAPH_CANVAS_RENDERER;
    pub use nana_ui_scene_ir::{
        CustomPassNode, ExtractedNode, ExtractedTextSpan, GPU_VIEW_RENDERER, HostTextureNode,
        InlineGpuNode, InlineGpuPayload, NATIVE_CONTENT_RENDERER, SceneGpuNode, pack_gpu_revision,
        unpack_gpu_revision,
    };
}

/// Rich text vocabulary: the application-owned value [`RichTextView`] shows,
/// its sparse span styles, and the authoring-space colour they paint in.
///
/// Its own module because `PaintColor` here is the Style Model's colour value,
/// not the painter's [`crate::runtime::PaintColor`] (which also takes theme
/// roles).
pub mod rich {
    pub use nana_ui_core::{
        AttributedRanges, GlyphEasing, GlyphEffect, GlyphEffectKind, GlyphIntro, GlyphPresentation,
        GlyphSample, MAX_TEXT_SHADOWS, OBJECT_REPLACEMENT, PaintColor, RevealSchedule, RichObject,
        RichObjectContent, RichObjectFlow, RichPaintStyle, RichShapeStyle, RichSpanStyle, RichText,
        RichTextBuilder, RichTextShadow, RichTextStroke, TextDecorationLine, TextStrokeJoin,
        TextStrokePlacement, evaluate_glyph,
    };
}

/// Work counters and frame profiler for benches and Issue #8 — not view state.
pub mod perf {
    #[cfg(feature = "gpu")]
    pub use crate::GpuWorkObservation;
    pub use nana_ui_runtime::{
        FrameProfile, FrameProfiler, FrameStage, StageStatus, StageTiming, SystemWork,
        ThemeWorkCounters, WorkCounters,
    };
}

/// Full `nana-ui-runtime` + extracted widget/shell/editor surface for host
/// adapters and migration checks.
///
/// This is a compatibility escape hatch, not a second application API. New
/// product code should import from [`crate::runtime`] directly.
#[doc(hidden)]
pub mod internal {
    pub use super::component_descriptors;
    pub use super::view;
    pub use super::{builtin_component, register_builtins};
    pub use nana_ui_code_editor::*;
    pub use nana_ui_headless::{RuntimeDocument, RuntimeFrameUpdate};
    pub use nana_ui_runtime::ListSelectionRequested;
    pub use nana_ui_runtime::*;
    pub use nana_ui_scene::{SceneChangeMark, SceneChangeStamp, SceneChanges, SceneDelta, UiScene};
    pub use nana_ui_scene_ir::*;
    pub use nana_ui_shell::AppearanceEvent;
    pub use nana_ui_shell::geometry;
    pub use nana_ui_shell::*;
    pub use nana_ui_widgets::*;
}

/// Merged component descriptors across `nana-ui-runtime`, `nana-ui-widgets`,
/// `nana-ui-shell`, and `nana-ui-code-editor`.
pub mod component_descriptors {
    pub use nana_ui_code_editor::{CODE_EDITOR_COMPONENTS, FIND_REPLACE_BAR, RICH_TEXT_EDITOR};
    pub use nana_ui_runtime::component_descriptors::{BUILTIN_COMPONENTS, ComponentDescriptor};
    pub use nana_ui_shell::component_descriptors::SHELL_COMPONENTS;
    pub use nana_ui_widgets::component_descriptors::WIDGET_COMPONENTS;

    pub fn builtin_component(tag: &str) -> Option<&'static ComponentDescriptor> {
        nana_ui_runtime::component_descriptors::builtin_component(tag)
            .or_else(|| nana_ui_widgets::component_descriptors::builtin_component(tag))
            .or_else(|| nana_ui_shell::component_descriptors::builtin_component(tag))
            .or_else(|| nana_ui_code_editor::builtin_component(tag))
    }
}

pub use component_descriptors::builtin_component;

/// Registers all built-in widget, shell, and code-editor component descriptors
/// and capability hooks on `cx`.
pub fn register_builtins(cx: &mut nana_ui_runtime::AppContext) {
    nana_ui_shell::register_builtins(cx);
    nana_ui_code_editor::register_capabilities(cx);
}

#[doc(hidden)]
#[macro_export]
macro_rules! __runtime_text {
    ($($arg:tt)*) => {
        $crate::runtime::view::text(move || ::std::format!($($arg)*))
    };
}

#[cfg(feature = "view-macro")]
#[doc(hidden)]
#[macro_export]
macro_rules! __runtime_css {
    ($($declarations:tt)*) => {
        $crate::runtime::view::__css!(crate = $crate::runtime; $($declarations)*)
    };
}

#[cfg(feature = "view-macro")]
#[doc(hidden)]
#[macro_export]
macro_rules! __runtime_stylesheet {
    ($($sheet:tt)*) => {
        $crate::runtime::view::__stylesheet!(crate = $crate::runtime; $($sheet)*);
    };
}

#[cfg(feature = "view-macro")]
#[doc(hidden)]
#[macro_export]
macro_rules! __runtime_view {
    ($($template:tt)*) => {
        $crate::runtime::view::__view!(crate = $crate::runtime; $($template)*)
    };
}

/// Declarative views over the retained tree, merging `nana-ui-runtime`,
/// `nana-ui-widgets`, and `nana-ui-shell`.
pub mod view {
    #[doc(hidden)]
    pub mod __ext {
        #[allow(unused_imports)]
        pub use nana_ui_runtime::view::__ext::*;
        pub use nana_ui_shell::view::__ext::*;
        pub use nana_ui_widgets::view::__ext::*;
    }

    pub mod fields {
        #[doc(hidden)]
        pub mod __el_public {}
        pub use nana_ui_runtime::view::fields::*;
        pub use nana_ui_shell::view::fields::*;
        pub use nana_ui_widgets::view::fields::*;

        #[doc(hidden)]
        pub mod __el {
            pub use nana_ui_runtime::view::fields::__el::*;
            pub use nana_ui_shell::view::fields::__el::*;
            pub use nana_ui_widgets::view::fields::__el::*;
        }
    }

    pub use nana_ui_runtime::view::*;
    pub use nana_ui_shell::view::{
        AppShellElExt, AppTitleBarElExt, AppTitleBarSlotsElExt, CapsuleBar, CapsuleColor,
        CapsuleItem, CapsuleOrientation, DEFAULT_SNAP_GAP, DEFAULT_SNAP_THRESHOLD,
        DesktopShellElExt, EnvelopeInsets, ExpandingTabBar, FloatingPane,
        FloatingPaneGeometryMemory, FloatingPaneRect, FloatingPaneStack, FloatingResizeHandles,
        GroupBlock, PaneChromeElExt, PaneSectionElExt, PanelElExt, ResizeCorner, ResizeEdges,
        ResizeHandleInsets, SettingsCardElExt, SettingsCollapsibleCardElExt, SettingsGroupElExt,
        SettingsGroupView, SettingsPageElExt, SettingsRowElExt, SidebarFrameElExt, SidebarRowElExt,
        SidebarRowSlotsElExt, SidebarSectionElExt, SnapAxis, SnapGuide, SnapGuidesOverlay,
        SnapKind, SnapResult, SplitPaneElExt, WorkbenchSlots, WorkspaceElExt, app_title_bar,
        capsule_bar, clamp_rect_with_envelope, expanding_tab_bar, expansion_body, floating_pane,
        floating_resize_handles, group_block, next_capsule_selection, panel, panes,
        resize_anchored_to_nearest_edge, resize_keeping_edge, settings, settings_card,
        settings_group, settings_row, shell, sidebar, sidebar_row, snap_dragged_rect,
        snap_guides_overlay, snap_resized_rect, workbench_slots,
    };
    #[cfg(feature = "reorder-list")]
    pub use nana_ui_widgets::view::ReorderListElExt;
    pub use nana_ui_widgets::view::{
        BreadcrumbElExt, ChipElExt, ColorFieldElExt, CurveElExt, EachVirtual,
        MediaTransportBarElExt, MediaTransportBarSlotsElExt, NumberInputElExt, RangeSpanElExt,
        ScrubFieldElExt, SizeFieldElExt, SliderElExt, TreeViewElExt, VideoElExt, VirtualItem,
        VirtualListRef, VirtualSelectionRequest, breadcrumb, chip, color_field, curve,
        each_virtual, media_transport_bar, number_input, range_span, scrub_field, size_field,
        slider, tree_view, video, virtual_list_ref,
    };

    #[cfg(feature = "view-macro")]
    pub use crate::__runtime_css as css;
    #[cfg(feature = "view-macro")]
    pub use crate::__runtime_stylesheet as stylesheet;
    pub use crate::__runtime_text as text;
    #[cfg(feature = "view-macro")]
    pub use crate::__runtime_view as view;
}

pub use nana_ui_code_editor::*;
pub use nana_ui_headless::{RuntimeDocument, RuntimeFrameUpdate};
pub use nana_ui_runtime::ListSelectionRequested;
pub use nana_ui_runtime::*;
pub use nana_ui_scene::{SceneChangeMark, SceneChangeStamp, SceneChanges, SceneDelta, UiScene};
pub use nana_ui_scene_ir::{
    CustomPassNode, HostTextureNode, InlineGpuNode, InlineGpuPayload, SceneGpuNode,
};
pub use nana_ui_shell::AppearanceEvent;
pub use nana_ui_shell::*;
pub use nana_ui_widgets::*;

pub use crate::__runtime_text as text;
#[cfg(feature = "view-macro")]
pub use crate::{__runtime_css as css, __runtime_stylesheet as stylesheet, __runtime_view as view};
