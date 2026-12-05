//! Compatibility component re-exports.
//!
//! Product types live in `nana-ui-runtime` and are re-exported here only for
//! in-crate catalog checks and downstream migration. New code should use
//! [`crate::runtime`] instead.

pub use nana_ui_core::ControlSize;
pub use nana_ui_core::{AppearanceEvent, CommandPaletteEvent, CommandPaletteItem};
pub use nana_ui_core::{DrawerSide, PopoverAlignment, PopoverPlacement};
pub use nana_ui_core::{XYPadEvent, XYPadValue};
pub use nana_ui_runtime::HostedTextarea;
#[cfg(feature = "image-viewer")]
pub use nana_ui_runtime::ImageViewer;
pub use nana_ui_runtime::{
    AboutMetadata, AboutSection, ActionMenu, ActionMenuItem, AnchoredActionMenu, AppearanceSection,
    Avatar, Button, Card, Checkbox, Chip, ChipDismissed, CollapsibleHeaderChrome, CommandPalette,
    ConfirmDialog, ContextMenu, ContextMenuEvent, ContextMenuItem, Dialog, DisclosurePlacement,
    Drawer, Dropdown, DropdownEvent,
    DropdownOption, DropdownSelection, DynamicForm, DynamicFormEvent, DynamicFormField,
    DynamicFormOption, DynamicFormPhase, DynamicFormPresentation, EmptyState, FindReplaceBar, FindReplaceEvent, FormField,
    IconButton,
    InteractionRequestCard, InteractionRequestField, InteractiveCard, LabeledValue, LevelMeter,
    ListItem, ListSelectionRequested, MediaTransportBar, MediaTransportDensity,
    MediaTransportEvent, MediaTransportIcons, MediaTransportPlacement, MediaTransportSlots,
    OVERLAY_IDLE, OverlayHost, OverlayLocks, OverlayVisibility, OverlayVisibilityChanged,
    OverlayVisibilityConfig, Popover, Progress, ProgressCancelled, QrCode, RangeField,
    RichTextView, SearchDropdown, SearchDropdownEvent, SearchDropdownOption, SegmentedControl,
    Select, SelectOption, SettingsCard, SettingsCollapsibleCard, SettingsRow, SidebarFooter,
    SidebarFooterButton, SidebarFrame, SidebarRow, SidebarRowState, SidebarRowTone, SidebarSection,
    SidebarSectionSlots, SidebarSectionState, Skeleton, Spinner, StatusBadge, Switch, TabDragGroup,
    TabDragSurface, TabOption, Tabs, TabsEvent, Text, TextArea, TextInput, TextSearchBar,
    Thumbnail, ThumbnailPick, ThumbnailPoint, ThumbnailState, Toast, ToastStack, Tooltip,
    TreeNavigation, TreeNode, TreeOrder, TreeSelection, TreeSelectionRequested, TreeView,
    TreeViewEvent, ValidationMessage, VirtualSelectionRequest, XYPad, XYPadDomain, XYPadMarker,
    XYPadMarkerShape, media_clock, tree_navigation_event,
};
#[cfg(feature = "calendar")]
pub use nana_ui_runtime::{
    CalendarHeatmap, CalendarHeatmapActiveCell, CalendarHeatmapCell, CalendarHeatmapDatum,
    CalendarHeatmapDayLabel, CalendarHeatmapEvent, CalendarHeatmapModel, CalendarHeatmapMonthLabel,
    CalendarHeatmapOptions, CalendarLevelResolver, CalendarLevelStrategy, CalendarTitleFormatter,
    build_calendar_heatmap_model,
};
#[cfg(feature = "charts")]
pub use nana_ui_runtime::{Chart, ChartEvent, chart};
#[cfg(feature = "graph-canvas")]
pub use nana_ui_runtime::{GraphCanvas, GraphCanvasEvent, GraphNodeContent};
pub use nana_ui_runtime::{KeyCaptureEvent, KeyCaptureLayer, KeymapLayer};
#[cfg(feature = "rich-text")]
pub use nana_ui_runtime::{
    MarkdownAlertKind, MarkdownBlock, MarkdownBlockKind, MarkdownDiagram, MarkdownDiagramPlacement,
    MarkdownImage, MarkdownSpan, MarkdownTable, MarkdownTableAlignment, NativeMarkdown,
    RichTextEvent, SelectableRichText, TextSelectionGroup, TextSelectionSnapshot,
};
#[cfg(feature = "controls")]
pub use nana_ui_runtime::{
    ReorderAccepts, ReorderDragPreview, ReorderExternalDrag, ReorderGapPlan, ReorderItem,
    ReorderKeyMove, ReorderLayout, ReorderList, TreeDropIntent, TreeDropPosition,
};
pub use nana_ui_runtime::{StatusTone, ToastTone, ValidationIntent};
