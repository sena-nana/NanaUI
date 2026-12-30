//! Backend-neutral retained runtime for NanaUI.
//!
//! Applications and hosts use stable Nana IDs. The internal
//! node table is deliberately not part of the public contract, so changing
//! storage cannot invalidate held handles, diagnostics, snapshots, or persisted
//! data.

#![allow(clippy::field_reassign_with_default)]
#![allow(clippy::too_many_arguments)]
#![allow(clippy::type_complexity)]

#[doc(hidden)]
pub mod __framework;
mod animation;
mod avatar;
mod bars;
pub(crate) mod code_editor;
pub mod component_descriptors;
mod component_registry;
mod components;
mod custom_paint;
mod theme_intent;
/// The BCP 47 tag [`MutationQueue::set_language`] and
/// [`UiWorld::set_default_language`] take.
pub use nana_text::font::LanguageTag;
mod deadline_coalescer;
pub mod drag_overlay;
mod dropdown;
mod editor_commands;
mod editor_overlay;
mod feedback;
mod focus;
mod form_surfaces;
mod framework;
mod gpu_slots;
mod host_surface;
mod hover_card;
mod icon_data;
pub mod icons;
pub use icons::Icons;
mod inline_content;
mod inline_flow;
pub mod intrinsic_cache;
mod key_layers;
mod layout_edits;
mod layout_engine;
mod layout_frontier;
mod layout_node;
mod stack;
pub use inline_content::{
    InlineAtomic, InlineContent, InlineContentBuilder, InlineItem, InlineTextSemantics,
    MixedInlineContent,
};
pub use inline_flow::InlineFlow;
mod layout_result;
#[cfg(feature = "benchmark")]
pub use layout_engine::plan_stats;
pub use nana_ui_scene_ir;
pub use nana_ui_scene_ir::{StickyAncestor, StickyBoxes, StickyDependencies, sticky_translation};
mod browser_view;
pub mod fold;
mod menus;
pub mod modifier_hold;
mod motion_api;
mod mutation;
mod native_content;
pub use browser_view::BrowserView;
mod i18n;
mod overlay_surfaces;
mod overlay_visibility;
mod path_text;
mod placement;
pub use path_text::{PathText, PathTextVisual};
mod placeholders;
mod popover;
mod presence;
mod presentation;
mod profiler;
mod query;
mod responsive;
mod submenu_aim;
#[cfg(feature = "icu")]
pub use i18n::IcuFormatter;
pub use i18n::{
    DateStyle, FluentCatalog, FluentParseError, FluentResource, FormatterCounts, Locale,
    LocaleFormatter, LocalizedResolver, LocalizedText, MessageArg, MessageArgs, MessageCatalog,
    MessageDateTime, MessageId, MessagePattern, MessagePatternError, MessageTable, MissingMessage,
    NumberStyle, PlainFormatter, PluralCategory,
};
pub use responsive::{
    MAX_RESPONSIVE_BREAKPOINTS, ResponsiveAxis, ResponsiveContainer, ResponsiveRule, StyleVariant,
};
mod list_interaction;
mod media_time;
mod node_space;
mod presentation_clock;
mod schedule;
mod search_dropdown;
mod select;
mod selection;
mod store;
mod table_interaction;
mod tabs;
mod text_editing;
mod text_engine_shaper;
mod text_input_limit;
mod text_node;
#[cfg(any(test, feature = "benchmark"))]
pub mod text_shape_stats;
mod text_width;
mod thumbnail;
pub mod view;
mod view_components;
mod widget_visual;
mod world;
mod wrap_step;

pub use animation::{
    AnimatableProperty, AnimationClass, AnimationDirection, AnimationEvent, AnimationEventKind,
    AnimationFillMode, AnimationFrame, AnimationId, AnimationIteration, AnimationPlayState,
    AnimationPlayback, AnimationSample, AnimationSpec, ClipRectValue, CompiledMotion, DecayParams,
    Easing, FlipRect, Keyframe, MOTION_DESCRIPTOR_VERSION, MotionCodecError, MotionCodecId,
    MotionCodecInfo, MotionCodecRegistry, MotionCurve, MotionDescriptor, MotionDescriptorError,
    MotionDescriptorStore, MotionEvaluatorBackend, MotionGraph, MotionHandle, MotionInspectorEntry,
    MotionInterrupt, MotionLayer, MotionSample, MotionTargetId, MotionTiming, MotionTo,
    MotionTrack, MotionTrackId, MotionValue, MotionValueKind, MotionWorkCounters,
    PresentationOverlay, PresentationPair, PresentationSlot, PresentationStore, Spring,
    SpringParams, StepJump, Timeline, classify_animatable_property, compile_motion_descriptor,
    component_animation_id, component_animation_kinds, cpu_fallback_reason, decode_motion_track,
    evaluate_descriptor, evaluate_progress, evaluate_track, evaluate_track_at,
    invert_flip_translate, is_font_variation_settings, layout_flip_hold_spec,
    layout_flip_play_spec, layout_flip_spec, loading_animation, retarget_track,
    shared_element_morph_specs, toast_timeout_animation, track_completion_deadline,
};
pub use avatar::{Avatar, DEFAULT_SIZE as AVATAR_DEFAULT_SIZE};
pub use bars::{StatusBar, ToolGroup, ToolGroupMode, Toolbar};
pub use code_editor::{
    CodeEditorOverlayState, EditorExtensionSlot, SnippetExpansion, SnippetPlaceholder,
    SnippetTransform, TextEditorOverlay,
};
pub use component_registry::{
    ComponentRegistry, ComponentTypeId, RegisterableComponent, normalize_tag,
};
pub use components::{
    AccessibilityAction, AccessibilityActionRequest, AccessibilityDelta, AccessibilityLive,
    AccessibilityNode, AccessibilityPlacements, AccessibilityRole, AccessibilityScrollAxis,
    AccessibilityScrollDirection, AccessibilityScrollUnit, AccessibilityState, AccessibilityUpdate,
    ComputedStyle, CustomPassNode, DocumentTextSelection, EventListeners, EventRoute,
    ExtractedStyle, FontStrut, HostTextureNode, ImeComposition, ImeView, InheritedStyle,
    InheritedStyleExt, InlineGpuNode, InlineGpuPayload, InteractionState, InteractionStyle,
    LayoutBox, LayoutInput, LineLabel, ListboxState, MeasureTextShaper, MenuItemMark,
    ModalLayoutInput, MountState, NodeStyle, RangeCaution, RangeValueThumb, SceneGpuNode,
    SceneReuseInfo, SceneReuseOverlay, ScrollMetrics, ScrollOffset, SelectMenuDrag,
    SelectMenuGeometry, SelectMenuRoom, SelectMenuScroll, SelectOptionData, SelectOptionGeometry,
    SemanticPaint, TextAffinity, TextAtomChip, TextAtomClosed, TextAtomSpan, TextCodeFold,
    TextColorSwatchSpan, TextCompletion, TextCompletionAccepted, TextCompletionEdit,
    TextCompletionPopup, TextCompletionRow, TextCompletionSnapshot, TextContent,
    TextDiagnosticSeverity, TextDiagnosticSpan, TextEditorRenderOptions, TextFoldGeometry,
    TextFoldGutter, TextGitGutterGeometry, TextGitMark, TextGitMarkKind, TextHit,
    TextHorizontalAlignment, TextHover, TextHoverPopup, TextInlay, TextInputCharacterCounter,
    TextInputGeometry, TextInputScroll, TextInputState, TextInputSuffix, TextInputView,
    TextInputVisual, TextMatchMarker, TextMatchSpan, TextMetrics, TextMinimapGeometry,
    TextSelection, TextShapeConstraints, TextShaper, TextShaping, TextSignatureHelp,
    TextSignaturePopup, TextSnippet, TextStickyLineGeometry, TextValue, TextVerticalAlignment,
    TextWhitespaceKind, TooltipVisual,
};
pub use custom_paint::{
    AFFINE_IDENTITY, Affine, BlendMode, BoxPaint, ColorStop, CornerRadii, FillRule, Gradient,
    GradientColorSpace, GradientExtend, GradientShape, ImageFit, LineCap, LineJoin,
    MAX_PATH_COORDINATE, MaskKind, NodePainter, PATH_FLATTEN_TOLERANCE, Paint, PaintColor,
    PaintContext, PaintImage, PaintOp, PaintPath, PaintPattern, PaintPhase, PaintRecording,
    PaintShadow, PaintState, PaintText, PaintTextDecoration, PaintTextLineMetrics,
    PaintTextMetrics, PaintTextShadow, PaintTextStroke, Painter, PathBooleanOp, PathVerb,
    PatternRepeat, Radius, ResolvedGradient, ResolvedPaint, ResolvedPaintTextDecoration,
    ResolvedPaintTextEffects, ResolvedPaintTextStroke, ResolvedPattern, StrokeStyle, TextureRegion,
    affine_multiply, flatten_cubic, flatten_path, flatten_quad, record_modal_surface_paint,
    record_paint,
};
pub use deadline_coalescer::{DeadlineCoalescer, PeriodicTimer, coalesce_deadline, min_deadline};
pub use drag_overlay::{
    CrossWindowDragHandoff, CursorFollower, CursorFollowerPlacement, DragOverlay,
    DragSourcePresentation, DropZone, DropZoneConfig, DropZoneDecision, DropZoneRegistry,
    PendingDrop,
};
pub use dropdown::{Dropdown, DropdownOption};
pub use feedback::{
    EmptyState, EmptyStateGeometry, EmptyStateVisual, LabeledValue, LabeledValueVisual, Progress,
    ProgressCancelled, ProgressMode, ProgressVisual, Spinner, SpinnerVisual, StatusBadge,
    StatusBadgeVisual, StatusDot, StatusDotVisual, ValidationMessage, ValidationMessageVisual,
    ValueEmphasis,
};
pub use focus::{DirectionalFocusScope, FocusCounters, FocusNeighbors, FocusPolicy, FocusScope};
pub use form_surfaces::{FormField, FormFieldVisual, InteractiveCard};
pub use framework::MountedView;
pub(crate) use framework::UiBuilder;
pub use framework::{
    ASSEMBLY_PATH_SEPARATOR, ActiveDragSession, ActiveRuntimeOverlay, AppContext, AssemblyScope,
    DragSource, Entity, ExtensionRegistrar, FormValidity, FrameworkError, HeadlessInput,
    InputBindError, InputCounters, InputProbe, InputRouteError, InputRouteOutcome, NodePointer,
    NodePointerHooks, NodeWheel, OverlayKey, OverlayPointerDecision, OverlayPointerPhase,
    RoutedEvent, RuntimeOverlayKind, ScrollPhysics, Task, TextDeleteKind, TextEditAction,
    TextEditOrigin, TextFindScope, UiExtension, ValueDrag, View, ViewContext,
};
pub use gpu_slots::{
    GPU_VIEW_RENDERER, GpuTextureView, GpuView, GpuViewMode, GpuViewPalette, TextureSlotName,
    gpu_view_params, pack_gpu_revision, unpack_gpu_revision,
};
pub use host_surface::{HostSurface, HostSurfaceEvent, PointerButton, host_surface};
pub use hover_card::HoverCard;
pub use intrinsic_cache::{
    Baseline, ConstraintClass, FormattingContextId, IntrinsicCacheCounters, IntrinsicCacheKey,
    IntrinsicGeneration, IntrinsicMetrics, InvalidationReason, MaxBlockInput, PassIntrinsicFacts,
    UsedSize,
};
pub use key_layers::{
    ActionDescriptor, ActionMatch, ActionRegistry, ActionRegistryError, CONTEXT_IME_COMPOSING,
    CONTEXT_MODAL, CONTEXT_SURFACE_INPUT, CONTEXT_TEXT_INPUT, CapturedStroke, KeyBinding,
    KeyCaptureEvent, KeyCaptureLayer, KeyCaptureLayerLayout, KeyCaptureLayerVisual, KeyModifiers,
    Keymap, KeymapConflict, KeymapLayer, KeymapLayerLayout, KeymapLayerVisual, KeymapMatch,
    KeymapState, MenuActionMap, MenuActionMapError, StrokeParseError, format_key_sequence,
    parse_key_sequence,
};
pub use layout_engine::{
    LayoutSliceBudget, LayoutViewport, RetainedLayoutCache, RuntimeLayoutEngine, StyleLayoutNode,
};
pub use layout_frontier::{
    LayoutDependencyGraph, LayoutFrontier, LayoutFrontierSeed, LayoutFrontierStats,
};
pub use layout_node::{
    ExplicitRect, FormattingContextKind, LayoutContentKind, LayoutNode, ParticipationKind,
};
pub use layout_result::{
    LayoutChildPlacement, LayoutFragment, LayoutFragmentKind, LayoutFrame, LayoutPart,
    LayoutPartKind, LayoutResult, LayoutResultSource,
};
pub use media_time::{MediaPacing, MediaSampleRequest, MediaTimeMapping};
pub use menus::{
    ActionMenuItem, ActionMenuItemGeometry, ActionMenuItemVisual, AnchoredActionMenu,
    AnchoredMenuDismissed, ContextMenu, ContextMenuEvent, ContextMenuItem, MenuDismissOn,
    resolve_anchored_origin,
};
pub use modifier_hold::{
    ModifierHoldConfig, ModifierHoldState, ModifierHoldTracker, ModifierHoldTransition, ModifierKey,
};
pub use motion_api::{
    ClipMorphBuilder, FlipBuilder, FoldBuilder, NodeMotion, SharedElementBuilder, SpringBuilder,
    TimelineBuilder, TransitionBuilder,
};
pub use mutation::{MutationQueue, UiMutation};
pub use nana_ui_core::FrameworkStrings;
pub use nana_ui_core::{
    ActionId, ActionPickerNavigation, AlignSpec, AnchoredMenuPlacement, ClipCircle, ClipEllipse,
    ClipInset, ClipPath, ClipPoint, ClipShapeRadius, CommandPaletteEvent, CommandPaletteItem,
    CompiledTheme, ContentFit, ContextPredicate, ControlSize, CursorSpec, CustomCursorError,
    CustomCursorSpec, CustomCursorVariant, CustomCursorVector, DataFormat, DataFormatError,
    DataTransfer, DirSpec, DisplaySpec, DragCancelReason, DragSessionId, DrawerSide, DropAccepts,
    DropEffect, DropEffects, DropKind, DropdownEvent, DropdownSelection, DynamicLayoutCounters,
    ElevationRole, ExpansionState, FileDragKind, FlexDirection, FlexWrap, FontFeatureSetting,
    FontKerningSpec, FontVariationSetting, FrameStage, GpuWorkObservation, GridLine, GridPlacement,
    GridRepeatAuto, GridStyle, GridTemplateAreas, GridTrack, GridTrackListUnsupported,
    HitTestBehavior, I18nCounters, Icon, IconData, IconPathCommand, IconShape, ImageSampling,
    InputRegionOutcome, InputRegionRect, InputRegionSnapshot, InternalPayloadToken, JustifySpec,
    KeyContext, LayoutStyle, LazyFnProvider, LengthAtom, LengthSpec, LineBreakSpec, LineHeightSpec,
    LogicalPoint, LogicalRect, NativeHitTestClass, OutputWorkObservation, OverflowSpec,
    OverlayMount, PaintTransform, PhysicalEdge, PointerEventsSpec, PopoverAlignment,
    PopoverPlacement, PositionSpec, RadiusTier, ScopeGeneration, SemanticColorMix,
    SemanticColorRole, ShapeRecipe, ShapeRole, SharedElementKey, SharedElementSizeMode,
    SharedElementSnapshot, SharedElementTransition, SizedTransform, StatusTone,
    SwitchControlPosition, SystemCursor, TITLE_BAR_HEIGHT, TabDragGroup, TabDragLease, TabDragRect,
    TabDragSurface, TabDropIndicator, TabStripPaint, TextAlignSpec, TextShadowSpec,
    ThemeAppearance, ThemeCategoryGenerations, ThemeDependencyMask, ThemeId, ThemeMetricsPatch,
    ThemePackage, ThemePackageError, ThemePatch, ThemeRecipeFamily, ThemeRegistry, ThemeScopeId,
    ThemeWorkCounters, TransferAction, TransferCachePolicy, TransferEntryMeta, TransferError,
    TransferImage, TransferLifetime, TransferOrigin, TransferProvider, TransformOrigin,
    TreeNavigation, TreeNode, TreeOrder, TreeViewEvent, UserSelectSpec, ValidationIntent,
    VerticalAlignSpec, ViewportAxis, VisibilitySpec, WINDOW_CONTROL_GAP, WINDOW_CONTROL_WIDTH,
    WhiteSpaceSpec, WindowInteractionCapabilities, WindowResizeEdge, WordBreakSpec, WorkCounters,
    WritingContext, WritingModeSpec, custom_window_controls_width, file_uri_to_path,
    format_uri_list, parse_uri_list, path_to_file_uri, space, tree_navigation_event, type_scale,
};
pub use nana_ui_core::{
    KeyedOrder, SelectionGesture, SelectionMode, SelectionModifiers, SelectionMove, SelectionOrder,
    SelectionState, SelectionStep, SingleSelection, keyed_order,
};
pub use nana_ui_input::{
    FocusDirection, InputModifiers, LogicalKey, NavigationInput, NavigationIntent, NavigationSource,
};
pub use overlay_surfaces::{
    ConfirmDialog, ConfirmIntent, ConfirmSlots, Drawer, ModalBackdrop, ModalBackdropVisual,
    ModalBehavior, ModalFrameGeometry, ModalFrameVisual, ModalInitialFocus, ModalSlots,
    ModalSurface, ModalSurfaceKind, ModalSurfaceSections, PanelInsets,
};
pub use overlay_visibility::{
    OVERLAY_IDLE, OverlayLocks, OverlayVisibility, OverlayVisibilityChanged,
    OverlayVisibilityConfig,
};
pub use placeholders::{LevelMeter, LevelMeterVisual, Skeleton};
pub use popover::{
    ActionMenu, AnchorOverflow, MENU_OVERLAY_Z_INDEX, MenuSurfaceGeometry, MenuSurfaceVisual,
    Popover, PopoverClosed, PopoverToggled, TOP_LAYER_Z_INDEX, resolve_anchored_surface,
    resolve_popover_origin,
};
pub use presence::{
    PresenceGroup, PresenceHiddenMode, PresenceLifecycle, PresencePhase, PresenceSettled,
};
pub use presentation::{
    HIGHLIGHT_PRESENTER, HighlightRequest, TextPresentation, TextPresenter, TextPresenterFn,
    TextSpan,
};
pub use presentation_clock::PresentationPlayback;
pub use profiler::{FrameProfile, FrameProfiler, StageStatus, StageTiming};
pub use schedule::SystemWork;
pub use search_dropdown::{SearchDropdown, SearchDropdownEvent, SearchDropdownOption};
pub use select::{
    Select, SelectChanged, SelectGeometry, SelectOption, SelectToggled, SelectVisual,
};
pub use selection::{
    RovingEdge, RovingFocusEdge, RovingFocusGroup, RovingFocusIntent, RovingFocusPolicy,
    SegmentedControl, SegmentedControlVisual, SegmentedOption, SegmentedOptionChosen,
    SegmentedSelectionRequested, SelectionChrome, SelectionOptionVisual, SelectionOrientation,
};
pub use tabs::{TabOption, Tabs, TabsEvent};
pub use text_editing::{
    TextCaretIntent, TextLineDirection, TextSearchOptions, expanded_selection, find_matches,
    find_matches_capped, find_matches_in_range, find_next_match, find_previous_match,
    matching_bracket_pair, preserve_case_replacement, replace_all_matches,
    replace_all_matches_in_range, sort_lines,
};
pub use text_engine_shaper::NanaTextEngineShaper;
pub use text_node::{
    RetainedTextLayout, TextDirty, TextRevisions, TextWork, apply_used_typography, nana_font_family,
};
pub use thumbnail::{
    DEFAULT_ASPECT as THUMBNAIL_DEFAULT_ASPECT, Thumbnail, ThumbnailPick, ThumbnailPoint,
    ThumbnailState,
};
pub use view_components::{
    Activate, Button, ButtonVisual, Card, CardVisual, Checkbox, CheckboxVisual, CodeEditing,
    ComponentView, Dialog, DialogCloseRequested, DialogToggled, Divider, DragDropEvent,
    DragSourceEvent, FileDropEvent, FocusWithinChanged, HostedTextarea, IconButton,
    IconButtonTooltip, IconGlyph, IconVisual, List, ListItem, ListItemRole, ListItemSlots,
    ListItemVisual, ListSelectionRequested, NumberChanged, NumberScrubbing, OverlayChanged,
    OverlayClosing, OverlayHost, PointerDragPhase, PointerDragged, PointerHoverChanged,
    PointerMoved, PointerPinched, PointerPressed, RangeAdjustment, RangeChanged, RangeDragging,
    RangeInput, RowToolsPresence, RowToolsRest, ScrollAnchor, ScrollAxes, ScrollChanged,
    ScrollLaidOut, ScrollView, ScrollViewportChanged, ScrollbarDragState, ScrollbarVisual,
    SecondaryPress, SizeChanged, Stack, Switch, SwitchVisual, Table, TableCell, TableCellFocused,
    TableRow, Text, TextArea, TextChanged, TextClamped, TextInput, TextSubmitted, ToggleChanged,
    Tooltip, TrailingAlign, UserScroll, WheelTurned, WindowChromeRequested,
};
/// Scene and painter internal contract shared with `nana-ui-scene`, `nana-ui`,
/// `nana-ui-devtools`, and host benchmarks/snapshot tools.
#[doc(hidden)]
pub mod scene_contract {
    pub use crate::components::{
        ComponentElevation, ComponentImage, ComponentTextRegion, ComponentTriggerSurface,
        ContrastRing, DropHoverOverlay, ExtractedCompositor, ExtractedLayout, ExtractedMove,
        ExtractedNode, ExtractedStyle, ExtractedTextSpan, MenuItemMark, MenuSurfaceKind,
        NumberSteppers, OverlayHostState, PointerCaptureChange, RichEditorMarks, SceneReuseInfo,
        SceneReuseOverlay, ScrollbarBar, ScrollbarBars, TriggeredMenuOverlay, VisualParent,
        decode_virtual_menu_item, decode_virtual_tree_item, decode_virtual_tree_toggle,
        forms_stacking_context, menu_row_index, menu_row_slots, virtual_listbox_id,
        virtual_menu_item_id, virtual_tree_item_id, virtual_tree_toggle_id,
    };
    pub use crate::framework::{EditableHooks, InlineElisionOps, TypeBehavior};
    pub use crate::layout_engine::parts::{
        CONTENT_PART_SLOTS, ContentParts, LeadingParts, NO_CONTENT_PARTS,
    };
    pub use crate::widget_visual::{
        CONTEXT_MENU_BACKGROUNDS, CONTEXT_MENU_HINTS, CONTEXT_MENU_ICONS,
        CONTEXT_MENU_IMAGE_BACKDROPS, CONTEXT_MENU_IMAGES, CONTEXT_MENU_LABELS,
        CONTEXT_MENU_SCROLLBAR, DOCUMENT_TEXT_SELECTION_NS, EDITOR_COMPLETION_PANEL_SLOT,
        EDITOR_HOVER_PANEL_SLOT, EDITOR_SIGNATURE_PANEL_SLOT, MODAL_SCRIM_SLOT, NODE_TEXT_SLOT,
        NodeTextAdopt, NodeTextBounds, NodeTextClip, RetainedText, RootSurfacePaint,
        SCROLLBAR_CHROME_SLOT_BASE, SELECT_MENU_BACKGROUNDS, SELECT_MENU_HINTS,
        SELECT_MENU_IMAGE_BACKDROPS, SELECT_MENU_IMAGES, SELECT_MENU_LABELS, SELECT_MENU_MARKS,
        SELECT_MENU_SCROLLBAR, SELECT_MENU_SURFACE_SLOT, SLOT_NAMESPACE_LAYERS, TEXT_ATOM_ICONS_NS,
        TEXT_ATOM_LABELS_NS, TEXT_DIAGNOSTIC_LABELS_NS, TEXT_DIAGNOSTIC_MARKERS_NS,
        TEXT_EDITOR_CARET_NS, TEXT_INLINE_OBJECTS_NS, TEXT_LINE_LABELS_NS, TREE_DISCLOSURES_NS,
        TREE_ICONS_NS, TREE_LABELS_NS, TREE_ROW_BACKGROUNDS_NS, TREE_TOGGLES_NS,
        TRIGGERED_OVERLAY_SURFACE_SLOT, VisualReplace, VisualRole, WIDGET_VECTOR_LAYER_BASE,
        WidgetBatchColors, WidgetFloatingOverlay, WidgetFloatingOverlayKind, WidgetGlyph,
        WidgetIcon, WidgetImage, WidgetModalFrame, WidgetNodeText, WidgetPaintCtx, WidgetPaintOp,
        WidgetPaintOutput, WidgetQuad, WidgetQuadBatch, WidgetRootSurface, WidgetStroke,
        WidgetTaggedOp, WidgetText, WidgetTextInherit, WidgetTextSpans, WidgetTextStyleOverride,
        WidgetTextWriting, WidgetVisual, WidgetVisualContent, WidgetVisualHandle,
        is_floating_overlay_slot, is_select_menu_slot, scrollbar_chrome_slot, slot_paint_layer,
        widget_collection_slot,
    };
    pub use crate::world::inline_content::text_layout_origin;
}
pub(crate) use scene_contract::*;
pub use world::{
    BuildIdHasher, CommitReport, DocumentId, IdHasher, InputModality, InputRegionBackground,
    LastThemeInvalidation, LocaleGenerations, LocaleScope, MAX_SPLIT_DEPTH, MAX_TREE_DEPTH,
    NodeKind, NodeMap, NodeSet, NodeSnapshot, ReplacedMetadata, ReplacedResource, StableNodeId,
    ThemeDependencySummary, ThemeInteractionState, ThemeInvalidationTrigger, ThemeNodeInspection,
    ThemeNodeInvalidationStatus, ThemeResolvedToken, ThemeScopeChainEntry, ThemeTraceLayer,
    ThemeTransitionSource, UiWorld, UiWorldError, WindowInteractionRegionBuilder,
    WindowInteractionRegionConfig,
};

pub use native_content::{NATIVE_CONTENT_RENDERER, NativeContent};

/// Reported when Enter confirms an editable [`NumberInput`], after any
/// pending draft has been committed (or reverted if unparseable) and
/// excluding IME preedit. Fires even when the committed value did not change.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumberSubmitted {
    pub value: f64,
}

/// Reported when Escape cancels editing on an editable [`NumberInput`],
/// after any pending draft has been reverted and excluding IME preedit.
/// Fires even when no draft differed from the committed value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NumberCancelled;
