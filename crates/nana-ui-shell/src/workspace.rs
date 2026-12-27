use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use nana_ui_core::{
    AlignSpec, CursorSpec, FlexDirection, LengthSpec, OverflowSpec, PositionSpec,
    RESIZE_HANDLE_SIZE, SemanticColorRole,
};

use crate::layout::{
    RegionId, RegionPlacement, RegionRole, RegionScope, RegionState, WorkspaceLayout,
};
use crate::workspace_model::{WorkspaceModel, WorkspaceMutation};
use nana_ui_runtime::__framework::hooks::{ResizeHandleOps, TypeBehavior};
use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::__framework::{
    ActiveDragOps, cx_assembled_slot, cx_begin_active_drag, cx_clear_active_drag,
    cx_commit_mutations, cx_set_assembled_slot, reconcile_child_order,
    world_animation_timing_start, world_is_mounted, world_nodes_of_component,
    world_pointer_capture, world_widget_visual_ref,
};
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, AnimationSpec, AppContext, BoxPaint, ComponentView,
    DocumentId, Easing, Entity, FrameworkError, InteractionState, LayoutBox, List, MutationQueue,
    NodeKind, NodePainter, NodeStyle, PaintContext, Painter, StableNodeId, TextContent, UiWorld,
    component_animation_id, component_animation_kinds,
};
use nana_ui_widgets::resize_handle::WORKSPACE_RANK;

use crate::shell::DesktopShell;
use crate::split_pane::point_near_handle;

fn workspace_animation(id: StableNodeId, start: Duration) -> Option<AnimationSpec> {
    let animation = component_animation_id(component_animation_kinds::WORKSPACE, id)?;
    Some(AnimationSpec::new(
        animation,
        id,
        start,
        crate::workspace_model::WORKSPACE_REGION_TRANSITION_DURATION,
        Duration::from_millis(16),
        Easing::EaseInOutCubic,
    ))
}

const REGION_SEPARATOR_PX: f32 = nana_ui_core::HAIRLINE;

/// The hairline between adjacent region tracks, as theme intent beside
/// [`REGION_SEPARATOR_PX`]: the separator is the theme's border hairline.
fn region_separator() -> nana_ui_core::ThemeExpr {
    nana_ui_core::ThemeToken::Border(nana_ui_core::BorderWidth::Hairline).into()
}
const HANDLE_INDICATOR_PX: f32 = nana_ui_core::space::XXS;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct RegionEdges {
    start: bool,
    end: bool,
}

fn primary_edges(expanded: bool, has_track_before: bool, has_track_after: bool) -> RegionEdges {
    RegionEdges {
        start: expanded && !has_track_before,
        end: expanded && !has_track_after,
    }
}

/// Host-mounted region surface. Application content stays a child of `content`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceRegionSlot {
    pub id: RegionId,
    pub content: Option<StableNodeId>,
    /// The supplied component retains ownership of input and accessibility.
    pub borrowed: bool,
}

impl WorkspaceRegionSlot {
    pub fn new(id: RegionId, content: StableNodeId) -> Self {
        Self {
            id,
            content: Some(content),
            borrowed: false,
        }
    }

    /// Lend an existing component as the region surface without replacing its
    /// current input or accessibility semantics. Workspace owns its region layout and surface paint.
    pub fn borrowed(id: RegionId, content: StableNodeId) -> Self {
        Self {
            id,
            content: Some(content),
            borrowed: true,
        }
    }
}

/// 8px inner-edge hit target. Painted by [`Workspace`]; this type only owns identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceResizeHandle {
    pub region: RegionId,
}

impl WorkspaceResizeHandle {
    pub fn new(region: RegionId) -> Self {
        Self { region }
    }
}

impl ComponentView for WorkspaceResizeHandle {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "workspace-resize-handle".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        if world.text(id) != Some("") {
            mutations.set_text(
                id,
                TextContent {
                    value: String::new().into(),
                },
            );
        }
        if world_widget_visual_ref(world, id).is_some() {
            mutations.set_widget_visual_handle(id, None);
        }
        project_common(
            id,
            world,
            mutations,
            &default_handle_style(false),
            InteractionState {
                pointer_events: true,
                focusable: true,
            },
            handle_accessibility(&self.region),
        );
    }
}

/// Framework-assembled child containers and resize handles for [`Workspace`],
/// kept on `AppContext::assembled_slots` rather than on the component value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct WorkspaceSlots {
    pub(crate) handles: HashMap<RegionId, StableNodeId>,
    pub(crate) middle: Option<StableNodeId>,
    pub(crate) primary_column: Option<StableNodeId>,
    pub(crate) primary_row: Option<StableNodeId>,
    pub(crate) editor_stack: Option<StableNodeId>,
}

/// Backend-neutral workspace chrome. Snapshot the model; `project` never owns a clock.
///
/// Region visibility / overlay / extent / resize-highlight are queried through
/// [`Self::model`] directly — no mirrored caches (`WorkspaceModel` is the
/// single authority for that derived state).
#[derive(Debug, Clone, PartialEq)]
pub struct Workspace {
    pub slots: Vec<WorkspaceRegionSlot>,
    pub style: NodeStyle,
    pub layout: WorkspaceLayout,
    pub workspace_corners: bool,
    pub model: WorkspaceModel,
}

impl Workspace {
    pub fn new() -> Self {
        Self::from_model(&WorkspaceModel::new(), [])
    }

    pub fn from_model(
        model: &WorkspaceModel,
        slots: impl IntoIterator<Item = WorkspaceRegionSlot>,
    ) -> Self {
        Self {
            slots: slots.into_iter().collect(),
            style: NodeStyle::default(),
            layout: model.layout().clone(),
            workspace_corners: true,
            model: model.clone(),
        }
    }

    /// Refresh model-derived fields without replacing host slots or chrome.
    pub fn refresh_from_model(&mut self, model: &WorkspaceModel) {
        self.model = model.clone();
        self.layout = model.layout().clone();
    }

    pub fn apply(&mut self, mutation: WorkspaceMutation, now: Duration) -> bool {
        if !self.model.update(mutation, now) {
            return false;
        }
        self.layout = self.model.layout().clone();
        true
    }

    pub fn slot(mut self, id: RegionId, content: StableNodeId) -> Self {
        if let Some(existing) = self.slots.iter_mut().find(|slot| slot.id == id) {
            *existing = WorkspaceRegionSlot::new(id, content);
        } else {
            self.slots.push(WorkspaceRegionSlot::new(id, content));
        }
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    pub fn middle_track() -> List {
        track_host(FlexDirection::Row, true)
    }

    pub fn primary_stack() -> List {
        track_host(FlexDirection::Column, true)
    }

    pub fn primary_track() -> List {
        track_host(FlexDirection::Row, true)
    }

    pub fn editor_stack() -> List {
        track_host(FlexDirection::Column, true)
    }

    pub fn region_extent(&self, id: &RegionId) -> f32 {
        self.model.region_extent(id)
    }

    pub fn shows_resize_handle(&self, id: &RegionId) -> bool {
        let Some(state) = self.layout.region(id) else {
            return false;
        };
        wants_resize_handle(state)
            && !self.model.region_transitioning(id)
            && self.region_visible(state)
    }

    fn region_visible(&self, state: &RegionState) -> bool {
        self.model.region_visible(state)
    }

    fn region_overlay(&self, state: &RegionState) -> bool {
        self.model.region_overlay(state)
    }

    fn slot_content(&self, id: &RegionId) -> Option<StableNodeId> {
        self.slots
            .iter()
            .find(|slot| &slot.id == id)
            .and_then(|slot| slot.content)
    }

    fn effective_root_style(&self) -> NodeStyle {
        let mut style = self.style.clone();
        style.set_background(Some(
            style
                .background_role()
                .unwrap_or(SemanticColorRole::Surface),
        ));
        style.set_foreground(Some(
            style.foreground_role().unwrap_or(SemanticColorRole::Text),
        ));
        let layout = Arc::make_mut(&mut style.layout);
        layout.direction = Some(FlexDirection::Column);
        layout.align_items = AlignSpec::Stretch;
        layout.width = Some(layout.width.unwrap_or(LengthSpec::Fill));
        layout.height = Some(layout.height.unwrap_or(LengthSpec::Fill));
        layout.overflow_x = OverflowSpec::Hidden;
        layout.overflow_y = OverflowSpec::Hidden;
        layout.position = PositionSpec::Relative;
        style
    }

    fn project_root(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        if world.text(id) != Some("") {
            mutations.set_text(
                id,
                TextContent {
                    value: String::new().into(),
                },
            );
        }
        if world_widget_visual_ref(world, id).is_some() {
            mutations.set_widget_visual_handle(id, None);
        }
        project_common(
            id,
            world,
            mutations,
            &self.effective_root_style(),
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                ..AccessibilityState::default()
            },
        );
    }

    fn project_track_host(
        &self,
        id: Option<StableNodeId>,
        direction: FlexDirection,
        fill: bool,
        world: &UiWorld,
        mutations: &mut MutationQueue,
    ) {
        let Some(id) = id else {
            return;
        };
        if !world.contains(id) {
            return;
        }
        if world.text(id) != Some("") {
            mutations.set_text(
                id,
                TextContent {
                    value: String::new().into(),
                },
            );
        }
        if world_widget_visual_ref(world, id).is_some() {
            mutations.set_widget_visual_handle(id, None);
        }
        project_common(
            id,
            world,
            mutations,
            &track_host_style(direction, fill),
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                ..AccessibilityState::default()
            },
        );
    }

    fn project_region(
        &self,
        state: &RegionState,
        content: StableNodeId,
        edges: RegionEdges,
        handle: Option<StableNodeId>,
        world: &UiWorld,
        mutations: &mut MutationQueue,
    ) {
        let overlay = self.region_overlay(state);
        let mut region = region_style(
            state,
            self.region_extent(state.id()),
            overlay,
            edges,
            self.workspace_corners,
            self.model.region_transitioning(state.id()),
        );
        // 8px bar is centered on the painted edge, so half sits in the
        // neighboring track and must not be clipped by this region.
        if self.shows_resize_handle(state.id()) {
            let layout = Arc::make_mut(&mut region.layout);
            layout.overflow_x = OverflowSpec::Visible;
            layout.overflow_y = OverflowSpec::Visible;
        }
        let style = overlay_region_style(world.node_style(content), region);
        let borrowed = self
            .slots
            .iter()
            .any(|slot| slot.id == *state.id() && slot.content == Some(content) && slot.borrowed);
        if borrowed {
            // Do not replay a captured interaction/a11y snapshot: the borrowed
            // component's own projection remains the live source of truth.
            if world.node_style(content) != Some(&style) {
                mutations.set_style(content, style);
            }
        } else {
            project_common(
                content,
                world,
                mutations,
                &style,
                InteractionState {
                    pointer_events: false,
                    focusable: false,
                },
                AccessibilityState {
                    role: AccessibilityRole::Generic,
                    label: Some(Arc::from(state.id().as_str())),
                    ..AccessibilityState::default()
                },
            );
        }
        self.project_handle(state, content, handle, world, mutations);
    }

    fn project_handle(
        &self,
        state: &RegionState,
        region: StableNodeId,
        handle: Option<StableNodeId>,
        world: &UiWorld,
        mutations: &mut MutationQueue,
    ) {
        let Some(handle) = handle else {
            return;
        };
        if !world.contains(handle) {
            return;
        }
        let show = self.shows_resize_handle(state.id());
        if show {
            if world
                .node(region)
                .is_none_or(|node| !node.children.contains(&handle))
            {
                mutations.insert(region, handle, None);
            }
            let highlighted = self.model.resize_highlighted(state.id());
            if world.text(handle) != Some("") {
                mutations.set_text(
                    handle,
                    TextContent {
                        value: String::new().into(),
                    },
                );
            }
            if world_widget_visual_ref(world, handle).is_some() {
                mutations.set_widget_visual_handle(handle, None);
            }
            project_common(
                handle,
                world,
                mutations,
                &handle_style(state.placement_value(), highlighted),
                InteractionState {
                    pointer_events: true,
                    focusable: true,
                },
                handle_accessibility(state.id()),
            );
        } else if world
            .node(handle)
            .is_some_and(|node| node.parent == Some(region))
        {
            mutations.park_subtree(handle);
        }
    }

    fn visible_groups(&self) -> VisibleGroups<'_> {
        let mut groups = VisibleGroups::default();
        let mut starts_expanded = false;
        let mut ends_expanded = false;
        let mut primary_expanded = 0usize;
        for state in self.layout.regions() {
            if self.slot_content(state.id()).is_none() || !self.region_visible(state) {
                continue;
            }
            if self.region_overlay(state) {
                continue;
            }
            match state.placement_value() {
                RegionPlacement::Start => starts_expanded |= !state.collapsed_value(),
                RegionPlacement::End => ends_expanded |= !state.collapsed_value(),
                RegionPlacement::Primary => {
                    primary_expanded += usize::from(!state.collapsed_value());
                }
                RegionPlacement::Top | RegionPlacement::Bottom => {}
            }
        }

        let mut has_track_before = starts_expanded;
        let mut expanded_after = primary_expanded;
        for state in self.layout.regions() {
            let Some(content) = self.slot_content(state.id()) else {
                continue;
            };
            if !self.region_visible(state) {
                continue;
            }
            let overlay = self.region_overlay(state);
            let mut edges = RegionEdges::default();
            if !overlay && state.role() == RegionRole::Primary {
                let expanded = !state.collapsed_value();
                expanded_after = expanded_after.saturating_sub(usize::from(expanded));
                edges = primary_edges(
                    expanded,
                    has_track_before,
                    expanded_after > 0 || ends_expanded,
                );
                has_track_before |= expanded;
            }
            let item = VisibleRegion {
                state,
                content,
                edges,
            };
            if overlay {
                groups.overlays.push(item);
                continue;
            }
            match (state.placement_value(), state.scope_value()) {
                (RegionPlacement::Start, _) => groups.starts.push(item),
                (RegionPlacement::Primary, _) => groups.primaries.push(item),
                (RegionPlacement::End, _) => groups.ends.push(item),
                (RegionPlacement::Top, RegionScope::Workspace) => groups.workspace_top.push(item),
                (RegionPlacement::Top, RegionScope::Primary) => groups.primary_top.push(item),
                (RegionPlacement::Bottom, RegionScope::Workspace) => {
                    groups.workspace_bottom.push(item)
                }
                (RegionPlacement::Bottom, RegionScope::Primary) => groups.primary_bottom.push(item),
            }
        }
        groups
    }
}

impl Default for Workspace {
    fn default() -> Self {
        Self::new()
    }
}

impl ComponentView for Workspace {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::WORKSPACE.type_id);

    const BEHAVIOR: TypeBehavior<Self> = TypeBehavior {
        lifecycle: Some(Self::sync_transition),
        capabilities: Some(|caps| caps.add_resize_handles(&WORKSPACE_HANDLES)),
        animation_sample: Some(|cx, id, _, now| {
            cx.update_component(Entity::<Self>::from_stable_id(id), |workspace, _| {
                workspace.apply(WorkspaceMutation::AdvanceAnimations, now)
            })
            .unwrap_or(false)
        }),
        slot_assembler: Some(Self::assemble),
        slot_projector: Some(Self::project_with_slots),
        ..TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    /// Writes region styles onto the content nodes the application puts in its regions.
    const ALWAYS_REPROJECT: bool = true;

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "workspace".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        self.project_with_assembled_slots(id, world, mutations, None);
    }
}

impl Workspace {
    fn project_with_slots(
        cx: &AppContext,
        id: StableNodeId,
        view: &Self,
        world: &UiWorld,
        mutations: &mut MutationQueue,
    ) {
        view.project_with_assembled_slots(
            id,
            world,
            mutations,
            cx_assembled_slot::<WorkspaceSlots>(cx, id),
        );
    }

    fn project_with_assembled_slots(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        mutations: &mut MutationQueue,
        assembled: Option<&WorkspaceSlots>,
    ) {
        self.project_root(id, world, mutations);
        let groups = self.visible_groups();
        let chrome = assembled.and_then(|slots| {
            match (
                slots.middle,
                slots.primary_column,
                slots.primary_row,
                slots.editor_stack,
            ) {
                (Some(middle), Some(primary_column), Some(primary_row), Some(editor_stack))
                    if world.contains(middle)
                        && world.contains(primary_column)
                        && world.contains(primary_row)
                        && world.contains(editor_stack) =>
                {
                    Some((middle, primary_column, primary_row, editor_stack))
                }
                _ => None,
            }
        });
        if let Some((middle, primary_column, primary_row, editor_stack)) = chrome {
            self.project_track_host(Some(middle), FlexDirection::Row, true, world, mutations);
            self.project_track_host(
                Some(primary_column),
                FlexDirection::Column,
                true,
                world,
                mutations,
            );
            self.project_track_host(
                Some(primary_row),
                FlexDirection::Row,
                true,
                world,
                mutations,
            );
            self.project_track_host(
                Some(editor_stack),
                FlexDirection::Column,
                true,
                world,
                mutations,
            );
        }

        for item in groups.iter() {
            if world.contains(item.content) {
                let handle =
                    assembled.and_then(|slots| slots.handles.get(item.state.id()).copied());
                self.project_region(
                    item.state,
                    item.content,
                    item.edges,
                    handle,
                    world,
                    mutations,
                );
            }
        }

        if let Some((middle, primary_column, primary_row, editor_stack)) = chrome {
            reconcile_children(
                id,
                &chain_ids([
                    contents(&groups.workspace_top),
                    vec![middle],
                    contents(&groups.workspace_bottom),
                    contents(&groups.overlays),
                ]),
                world,
                mutations,
            );
            reconcile_children(
                middle,
                &chain_ids([contents(&groups.starts), vec![primary_column]]),
                world,
                mutations,
            );
            reconcile_children(
                primary_column,
                &chain_ids([contents(&groups.primary_top), vec![primary_row]]),
                world,
                mutations,
            );
            reconcile_children(
                primary_row,
                &chain_ids([vec![editor_stack], contents(&groups.ends)]),
                world,
                mutations,
            );
            reconcile_children(
                editor_stack,
                &chain_ids([
                    contents(&groups.primaries),
                    contents(&groups.primary_bottom),
                ]),
                world,
                mutations,
            );
        } else {
            // Placement order so unique slots stay Start / Primary / End / Top / Bottom.
            reconcile_children(
                id,
                &chain_ids([
                    contents(&groups.starts),
                    contents(&groups.primaries),
                    contents(&groups.ends),
                    contents(&groups.workspace_top),
                    contents(&groups.primary_top),
                    contents(&groups.workspace_bottom),
                    contents(&groups.primary_bottom),
                    contents(&groups.overlays),
                ]),
                world,
                mutations,
            );
        }
    }
}

#[derive(Clone, Copy)]
struct VisibleRegion<'a> {
    state: &'a RegionState,
    content: StableNodeId,
    edges: RegionEdges,
}

#[derive(Default)]
struct VisibleGroups<'a> {
    starts: Vec<VisibleRegion<'a>>,
    primaries: Vec<VisibleRegion<'a>>,
    ends: Vec<VisibleRegion<'a>>,
    workspace_top: Vec<VisibleRegion<'a>>,
    primary_top: Vec<VisibleRegion<'a>>,
    workspace_bottom: Vec<VisibleRegion<'a>>,
    primary_bottom: Vec<VisibleRegion<'a>>,
    overlays: Vec<VisibleRegion<'a>>,
}

impl<'a> VisibleGroups<'a> {
    fn iter(&self) -> impl Iterator<Item = VisibleRegion<'a>> {
        self.starts
            .iter()
            .copied()
            .chain(self.primaries.iter().copied())
            .chain(self.ends.iter().copied())
            .chain(self.workspace_top.iter().copied())
            .chain(self.primary_top.iter().copied())
            .chain(self.workspace_bottom.iter().copied())
            .chain(self.primary_bottom.iter().copied())
            .chain(self.overlays.iter().copied())
    }
}

fn contents(regions: &[VisibleRegion<'_>]) -> Vec<StableNodeId> {
    regions.iter().map(|region| region.content).collect()
}

fn chain_ids(parts: impl IntoIterator<Item = Vec<StableNodeId>>) -> Vec<StableNodeId> {
    parts.into_iter().flatten().collect()
}

fn track_host(direction: FlexDirection, fill: bool) -> List {
    let mut host = List::new();
    host.style = track_host_style(direction, fill);
    host
}

fn track_host_style(direction: FlexDirection, fill: bool) -> NodeStyle {
    let mut style = NodeStyle::default();
    let layout = Arc::make_mut(&mut style.layout);
    layout.direction = Some(direction);
    layout.align_items = AlignSpec::Stretch;
    layout.width = Some(LengthSpec::Fill);
    layout.height = Some(LengthSpec::Fill);
    layout.overflow_x = OverflowSpec::Hidden;
    layout.overflow_y = OverflowSpec::Hidden;
    layout.gap = Some(LengthSpec::Px(REGION_SEPARATOR_PX));
    layout.theme.gap = Some(region_separator());
    if fill {
        layout.flex_grow = Some(1.0);
        layout.flex_shrink = Some(1.0);
        layout.min_width = Some(LengthSpec::Px(0.0));
        layout.min_height = Some(LengthSpec::Px(0.0));
    }
    style
}

fn keep_if_unset<T: Copy>(slot: &mut Option<T>, kept: Option<T>) {
    if slot.is_none() {
        *slot = kept;
    }
}

/// Region chrome owns size, overflow, and flex. Content such as SidebarFrame
/// keeps padding, gap, and direction unless the region set those edges. A kept
/// edge keeps the theme expression it was written from too: the number alone
/// would freeze the content's token at the theme it was first resolved under.
fn overlay_region_style(existing: Option<&NodeStyle>, mut region: NodeStyle) -> NodeStyle {
    let Some(existing) = existing else {
        return region;
    };
    let layout = Arc::make_mut(&mut region.layout);
    let kept = &*existing.layout;
    keep_if_unset(&mut layout.direction, kept.direction);
    macro_rules! keep_length {
        ($($field:ident),*) => {$(
            if layout.$field.is_none() && layout.theme.$field.is_none() {
                layout.$field = kept.$field;
                if let Some(expr) = &kept.theme.$field {
                    layout.theme.$field = Some(expr.clone());
                }
            }
        )*};
    }
    keep_length!(
        gap,
        padding,
        padding_top,
        padding_right,
        padding_bottom,
        padding_left
    );
    region
}

fn region_style(
    state: &RegionState,
    extent: f32,
    overlay: bool,
    edges: RegionEdges,
    workspace_corners: bool,
    transitioning: bool,
) -> NodeStyle {
    let horizontal = matches!(
        state.placement_value(),
        RegionPlacement::Start | RegionPlacement::Primary | RegionPlacement::End
    );
    let fill = state.fill_priority_value() > 0;
    let track = if fill {
        LengthSpec::Fill
    } else if state.size_value().is_some() {
        LengthSpec::Px(extent)
    } else {
        LengthSpec::Shrink
    };
    let mut style = NodeStyle::default();
    style.set_foreground(Some(SemanticColorRole::Text));
    style.set_background(Some(if state.role() == RegionRole::Primary {
        SemanticColorRole::Background
    } else {
        SemanticColorRole::Surface
    }));
    {
        let layout = Arc::make_mut(&mut style.layout);
        layout.overflow_x = OverflowSpec::Hidden;
        layout.overflow_y = OverflowSpec::Hidden;
        layout.align_items = AlignSpec::Stretch;
        if overlay {
            layout.position = PositionSpec::Absolute;
            layout.z_index = Some(1);
            layout.flex_grow = Some(0.0);
            layout.flex_shrink = Some(0.0);
            match state.placement_value() {
                RegionPlacement::Start | RegionPlacement::Primary => {
                    layout.offset_left = Some(LengthSpec::Px(0.0));
                    layout.offset_top = Some(LengthSpec::Px(0.0));
                    layout.offset_bottom = Some(LengthSpec::Px(0.0));
                    layout.width = Some(track);
                    layout.height = Some(LengthSpec::Fill);
                }
                RegionPlacement::End => {
                    layout.offset_right = Some(LengthSpec::Px(0.0));
                    layout.offset_top = Some(LengthSpec::Px(0.0));
                    layout.offset_bottom = Some(LengthSpec::Px(0.0));
                    layout.width = Some(track);
                    layout.height = Some(LengthSpec::Fill);
                }
                RegionPlacement::Top => {
                    layout.offset_top = Some(LengthSpec::Px(0.0));
                    layout.offset_left = Some(LengthSpec::Px(0.0));
                    layout.offset_right = Some(LengthSpec::Px(0.0));
                    layout.width = Some(LengthSpec::Fill);
                    layout.height = Some(track);
                }
                RegionPlacement::Bottom => {
                    layout.offset_bottom = Some(LengthSpec::Px(0.0));
                    layout.offset_left = Some(LengthSpec::Px(0.0));
                    layout.offset_right = Some(LengthSpec::Px(0.0));
                    layout.width = Some(LengthSpec::Fill);
                    layout.height = Some(track);
                }
            }
        } else {
            layout.position = PositionSpec::Relative;
            if fill {
                layout.flex_grow = Some(f32::from(state.fill_priority_value()));
                layout.flex_shrink = Some(1.0);
                layout.allow_shrink = true;
            } else {
                layout.flex_grow = Some(0.0);
                layout.flex_shrink = Some(0.0);
            }
            // 尺寸约束只为展开态的交互钳制服务：过渡中的区域必须能缩到 0，
            // 否则 min_size 会把收起动画整个钳死在最小宽度上。
            let min_size = if transitioning {
                0.0
            } else {
                state.min_size_value()
            };
            if horizontal {
                layout.width = Some(track);
                layout.height = Some(LengthSpec::Fill);
                layout.min_width = Some(LengthSpec::Px(min_size));
                layout.max_width = Some(LengthSpec::Px(state.max_size_value()));
            } else {
                layout.width = Some(LengthSpec::Fill);
                layout.height = Some(track);
                layout.min_height = Some(LengthSpec::Px(min_size));
                layout.max_height = Some(LengthSpec::Px(state.max_size_value()));
            }
        }
        if state.role() == RegionRole::Inspector {
            layout.direction = Some(FlexDirection::Column);
            layout.padding_left = Some(LengthSpec::Px(REGION_SEPARATOR_PX));
            layout.theme.padding_left = Some(region_separator());
        }
    }
    if state.role() == RegionRole::Primary {
        let rounded_start = !edges.start;
        let rounded_end = !edges.end;
        if workspace_corners && (rounded_start || rounded_end) {
            style.set_radius(Some(nana_ui_core::RadiusTier::Lg));
        }
    }
    style
}

fn default_handle_style(highlighted: bool) -> NodeStyle {
    handle_style(RegionPlacement::Start, highlighted)
}

struct ResizeHandleIndicatorPainter {
    horizontal: bool,
    highlighted: bool,
}

impl Painter for ResizeHandleIndicatorPainter {
    fn escapes_parent_clip(&self) -> bool {
        true
    }

    fn paint(&self, cx: &mut PaintContext<'_>) {
        cx.draw_default();
        if !(self.highlighted || cx.state().hovered) {
            return;
        }
        let [width, height] = cx.size();
        let rect = if self.horizontal {
            let thickness = HANDLE_INDICATOR_PX.min(width);
            LayoutBox {
                x: (width - thickness) * 0.5,
                y: 0.0,
                width: thickness,
                height,
            }
        } else {
            let thickness = HANDLE_INDICATOR_PX.min(height);
            LayoutBox {
                x: 0.0,
                y: (height - thickness) * 0.5,
                width,
                height: thickness,
            }
        };
        cx.rounded_rect(rect, 0.0, BoxPaint::fill(SemanticColorRole::BorderStrong));
    }

    fn paint_key(&self) -> u64 {
        (u64::from(self.horizontal) << 1) | u64::from(self.highlighted)
    }
}

/// 8px transparent hit area centered on the painted edge, drawing a centered
/// 2px indicator on hover or active resize. The region is its containing block,
/// so the insets are measured from its padding box.
fn handle_style(placement: RegionPlacement, highlighted: bool) -> NodeStyle {
    let horizontal = matches!(
        placement,
        RegionPlacement::Start | RegionPlacement::Primary | RegionPlacement::End
    );
    let half = RESIZE_HANDLE_SIZE / 2.0;
    let mut style = NodeStyle::default();
    style.painter = Some(NodePainter::new(ResizeHandleIndicatorPainter {
        horizontal,
        highlighted,
    }));
    let layout = Arc::make_mut(&mut style.layout);
    layout.position = PositionSpec::Absolute;
    layout.z_index = Some(2);
    layout.flex_grow = Some(0.0);
    layout.flex_shrink = Some(0.0);
    layout.cursor = Some(if horizontal {
        CursorSpec::EwResize
    } else {
        CursorSpec::NsResize
    });
    if horizontal {
        layout.width = Some(LengthSpec::Px(RESIZE_HANDLE_SIZE));
        layout.height = Some(LengthSpec::Fill);
        layout.min_width = Some(LengthSpec::Px(RESIZE_HANDLE_SIZE));
        layout.offset_top = Some(LengthSpec::Px(0.0));
        layout.offset_bottom = Some(LengthSpec::Px(0.0));
        match placement {
            RegionPlacement::End => {
                layout.offset_left = Some(LengthSpec::Px(-half));
            }
            _ => layout.offset_right = Some(LengthSpec::Px(-half)),
        }
    } else {
        layout.width = Some(LengthSpec::Fill);
        layout.height = Some(LengthSpec::Px(RESIZE_HANDLE_SIZE));
        layout.min_height = Some(LengthSpec::Px(RESIZE_HANDLE_SIZE));
        layout.offset_left = Some(LengthSpec::Px(0.0));
        layout.offset_right = Some(LengthSpec::Px(0.0));
        match placement {
            RegionPlacement::Bottom => {
                layout.offset_top = Some(LengthSpec::Px(-half));
            }
            _ => layout.offset_bottom = Some(LengthSpec::Px(-half)),
        }
    }
    style
}

pub struct WorkspaceBind<'a> {
    cx: &'a mut AppContext,
    workspace: Entity<Workspace>,
}

impl<'a> WorkspaceBind<'a> {
    pub fn assemble(&mut self) -> Result<bool, FrameworkError> {
        Workspace::assemble(self.cx, self.workspace)
    }

    pub fn apply(
        &mut self,
        mutation: WorkspaceMutation,
        now: Duration,
    ) -> Result<bool, FrameworkError> {
        let changed = self.cx.update_component(self.workspace, |workspace, _| {
            workspace.apply(mutation, now)
        })?;
        if changed {
            write_back_shell_model(self.cx, self.workspace)?;
        }
        Ok(changed)
    }
}

impl Workspace {
    pub fn bind(cx: &mut AppContext, workspace: Entity<Workspace>) -> WorkspaceBind<'_> {
        WorkspaceBind { cx, workspace }
    }

    /// Start or stop the workspace transition animation to match the model.
    pub(crate) fn sync_transition(
        cx: &mut AppContext,
        entity: Entity<Workspace>,
    ) -> Result<(), FrameworkError> {
        let id = entity.stable_id();
        let origin = cx
            .read(entity, |workspace| workspace.model.transition_origin())
            .ok()
            .flatten();
        if let Some(origin) = origin {
            if world_is_mounted(cx.world(), id)
                && let Some(spec) = workspace_animation(id, origin)
            {
                let restart = world_animation_timing_start(cx.world(), spec.id)
                    .is_none_or(|start| start != origin);
                if restart {
                    let mut mutations = MutationQueue::new();
                    mutations.start_animation(spec);
                    cx_commit_mutations(cx, mutations)?;
                }
            }
        } else if let Some(spec) = workspace_animation(id, Duration::ZERO)
            && cx.world().animation_is_active(spec.id)
        {
            let mut mutations = MutationQueue::new();
            mutations.stop_animation(spec.id);
            cx_commit_mutations(cx, mutations)?;
        }
        Ok(())
    }

    /// Mount start | primary-column chrome, with the inspector beside the editor stack.
    pub fn assemble(
        cx: &mut AppContext,
        workspace: Entity<Workspace>,
    ) -> Result<bool, FrameworkError> {
        let document = cx
            .world()
            .node(workspace.stable_id())
            .map(|node| node.document)
            .ok_or(FrameworkError::MissingView(workspace.stable_id()))?;
        let mut assembled = cx_assembled_slot::<WorkspaceSlots>(cx, workspace.stable_id())
            .cloned()
            .unwrap_or_default();
        let (layout, slots) = cx.read(workspace, |workspace| {
            (workspace.layout.clone(), workspace.slots.clone())
        })?;
        let mut chrome_changed = false;
        if assembled.middle.is_none() {
            assembled.middle = Some(
                cx.create_detached_component(document, Workspace::middle_track())?
                    .stable_id(),
            );
            chrome_changed = true;
        }
        if assembled.primary_column.is_none() {
            assembled.primary_column = Some(
                cx.create_detached_component(document, Workspace::primary_stack())?
                    .stable_id(),
            );
            chrome_changed = true;
        }
        if assembled.primary_row.is_none() {
            assembled.primary_row = Some(
                cx.create_detached_component(document, Workspace::primary_track())?
                    .stable_id(),
            );
            chrome_changed = true;
        }
        if assembled.editor_stack.is_none() {
            assembled.editor_stack = Some(
                cx.create_detached_component(document, Workspace::editor_stack())?
                    .stable_id(),
            );
            chrome_changed = true;
        }
        let mut handles_changed = false;
        for slot in &slots {
            let Some(state) = layout.region(&slot.id) else {
                continue;
            };
            if !wants_resize_handle(state) {
                continue;
            }
            let existing = assembled
                .handles
                .get(&slot.id)
                .copied()
                .filter(|id| cx.world().contains(*id));
            if existing.is_some() {
                continue;
            }
            let handle = create_workspace_handle(cx, document, slot.id.clone())?;
            assembled.handles.insert(slot.id.clone(), handle);
            handles_changed = true;
        }
        if chrome_changed || handles_changed {
            cx_set_assembled_slot(cx, workspace.stable_id(), assembled);
            cx.reproject_component(workspace)?;
        }
        Ok(chrome_changed || handles_changed)
    }

    pub fn is_resize_handle(cx: &AppContext, id: StableNodeId) -> bool {
        Self::handle_id(cx, id).is_some()
    }

    /// Handle under the pointer, including a few pixels of slop around the 8px bar.
    pub fn handle_near(
        cx: &AppContext,
        document: DocumentId,
        x: f32,
        y: f32,
    ) -> Option<StableNodeId> {
        Self::handle_near_hit(cx, document, x, y, cx.pointer_target(document, x, y))
    }

    /// [`Self::handle_near`] with the point already hit-tested.
    pub fn handle_near_hit(
        cx: &AppContext,
        document: DocumentId,
        x: f32,
        y: f32,
        hit: Option<StableNodeId>,
    ) -> Option<StableNodeId> {
        if let Some(target) = hit
            && let Some(handle) = Self::handle_id(cx, target)
        {
            return Some(handle);
        }
        // Every pointer move off a handle reaches here, so ask the
        // workspaces for their handles instead of walking the document.
        world_nodes_of_component(
            cx.world(),
            document,
            crate::component_descriptors::WORKSPACE.type_id,
        )
        .find_map(|workspace| {
            cx_assembled_slot::<WorkspaceSlots>(cx, workspace).and_then(|slots| {
                slots.handles.values().copied().find(|&handle| {
                    Self::handle_id(cx, handle).is_some() && point_near_handle(cx, handle, x, y)
                })
            })
        })
    }

    pub fn begin_resize(
        cx: &mut AppContext,
        document: DocumentId,
        pointer_id: u64,
        target: StableNodeId,
        x: f32,
        y: f32,
        now: Duration,
    ) -> Result<bool, FrameworkError> {
        let Some(handle) = Self::handle_id(cx, target) else {
            return Ok(false);
        };
        let Some(workspace) = Self::for_handle(cx, handle) else {
            return Ok(false);
        };
        let Some(region) = Self::handle_region(cx, handle) else {
            return Ok(false);
        };
        let changed = cx.update_component(workspace, |workspace, vcx| {
            let started = workspace.apply(WorkspaceMutation::ResizeStart(region), now);
            let moved = workspace.apply(WorkspaceMutation::ResizeMove { x, y }, now);
            if started || moved {
                vcx.mutations().request_focus(document, Some(handle));
                vcx.mutations().capture_pointer(pointer_id, handle);
            }
            started || moved
        })?;
        if changed {
            write_back_shell_model(cx, workspace)?;
            cx_begin_active_drag(
                cx,
                document,
                pointer_id,
                workspace.stable_id(),
                &WORKSPACE_DRAG_OPS,
            );
        }
        Ok(changed)
    }

    pub fn update_resize(
        cx: &mut AppContext,
        document: DocumentId,
        pointer_id: u64,
        x: f32,
        y: f32,
        now: Duration,
    ) -> Result<bool, FrameworkError> {
        let Some(target) = world_pointer_capture(cx.world(), document, pointer_id) else {
            return Ok(false);
        };
        let Some(handle) = Self::handle_id(cx, target) else {
            return Ok(false);
        };
        let Some(workspace) = Self::for_handle(cx, handle) else {
            return Ok(false);
        };
        let changed = cx.update_component(workspace, |workspace, _| {
            workspace.apply(WorkspaceMutation::ResizeMove { x, y }, now)
        })?;
        if changed {
            write_back_shell_model(cx, workspace)?;
        }
        Ok(changed)
    }

    pub fn end_resize(
        cx: &mut AppContext,
        document: DocumentId,
        pointer_id: u64,
        now: Duration,
    ) -> Result<bool, FrameworkError> {
        let Some(target) = world_pointer_capture(cx.world(), document, pointer_id) else {
            return Ok(false);
        };
        let Some(handle) = Self::handle_id(cx, target) else {
            return Ok(false);
        };
        let Some(workspace) = Self::for_handle(cx, handle) else {
            return Ok(false);
        };
        cx_clear_active_drag(cx, document, pointer_id, workspace.stable_id());
        let changed = cx.update_component(workspace, |workspace, vcx| {
            let changed = workspace.apply(WorkspaceMutation::ResizeEnd, now);
            vcx.mutations().release_pointer(pointer_id, handle);
            changed
        })?;
        if changed {
            write_back_shell_model(cx, workspace)?;
        }
        Ok(changed)
    }

    fn handle_id(cx: &AppContext, id: StableNodeId) -> Option<StableNodeId> {
        cx.read(Entity::<WorkspaceResizeHandle>::from_stable_id(id), |_| ())
            .ok()
            .map(|_| id)
    }

    fn handle_region(cx: &AppContext, handle: StableNodeId) -> Option<RegionId> {
        cx.read(
            Entity::<WorkspaceResizeHandle>::from_stable_id(handle),
            |handle| handle.region.clone(),
        )
        .ok()
    }

    fn for_handle(cx: &AppContext, handle: StableNodeId) -> Option<Entity<Workspace>> {
        let mut current = Some(handle);
        while let Some(id) = current {
            if cx
                .read(Entity::<Workspace>::from_stable_id(id), |_| ())
                .is_ok()
            {
                let entity = Entity::<Workspace>::from_stable_id(id);
                let owns = cx_assembled_slot::<WorkspaceSlots>(cx, id)
                    .is_some_and(|slots| slots.handles.values().any(|&h| h == handle));
                if owns {
                    return Some(entity);
                }
            }
            current = cx.world().parent_id(id);
        }
        None
    }
}

fn wants_resize_handle(state: &RegionState) -> bool {
    state.resizable_value() && !state.disabled_value() && state.fill_priority_value() == 0
}

fn create_workspace_handle(
    context: &mut AppContext,
    document: DocumentId,
    region: RegionId,
) -> Result<StableNodeId, FrameworkError> {
    Ok(context
        .create_detached_component(document, WorkspaceResizeHandle::new(region))?
        .stable_id())
}

fn write_back_shell_model(
    context: &mut AppContext,
    workspace: Entity<Workspace>,
) -> Result<(), FrameworkError> {
    let Some(parent) = context
        .world()
        .node(workspace.stable_id())
        .and_then(|node| node.parent)
    else {
        return Ok(());
    };
    if context
        .read(Entity::<DesktopShell>::from_stable_id(parent), |_| ())
        .is_err()
    {
        return Ok(());
    }
    let model = context.read(workspace, |workspace| workspace.model.clone())?;
    context.update_component(
        Entity::<DesktopShell>::from_stable_id(parent),
        |shell, _| {
            shell.model = model;
        },
    )?;
    Ok(())
}

fn handle_accessibility(region: &RegionId) -> AccessibilityState {
    AccessibilityState {
        role: AccessibilityRole::Generic,
        label: Some(Arc::from(format!("resize {region}"))),
        ..AccessibilityState::default()
    }
}

fn reconcile_children(
    parent: StableNodeId,
    desired: &[StableNodeId],
    world: &UiWorld,
    mutations: &mut MutationQueue,
) {
    reconcile_child_order(parent, desired, world, mutations);
}

static WORKSPACE_DRAG_OPS: ActiveDragOps = ActiveDragOps {
    pre_gesture: false,
    cancel_on_touch_scroll: false,
    cancel_on_escape: false,
    update: |cx, document, _, pointer_id, x, y, now| {
        Workspace::update_resize(cx, document, pointer_id, x, y, now)
    },
    end: |cx, document, _, pointer_id, _, _, now, _| {
        Workspace::end_resize(cx, document, pointer_id, now)
    },
};

/// The router reaches workspace resize handles only once a workspace exists.
static WORKSPACE_HANDLES: ResizeHandleOps = ResizeHandleOps {
    rank: WORKSPACE_RANK,
    owner_type: crate::component_descriptors::WORKSPACE.type_id,
    near_hit: Workspace::handle_near_hit,
    is_handle: Workspace::is_resize_handle,
    begin: Workspace::begin_resize,
    adjust_focused: None,
};

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::layout::{NarrowBehavior, RegionRole, RegionScope};
    use crate::workspace_model::{WORKSPACE_REGION_TRANSITION_DURATION, WorkspaceMutation};
    use nana_ui_runtime::__framework::cx_set_assembled_slot;
    use nana_ui_runtime::{
        AppContext, DocumentId, LayoutViewport, MountState, PositionSpec, Text, TextInput,
    };

    use super::*;
    use crate::sidebar::SidebarFrame;

    fn new_context() -> AppContext {
        let mut context = AppContext::new();
        crate::register_builtins(&mut context);
        context
    }

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    #[test]
    fn borrowed_regions_keep_live_component_semantics_after_reassembly() {
        let mut context = new_context();
        let text = context
            .create_detached_component(document(), Text::new("before"))
            .unwrap();
        let input = context
            .create_detached_component(document(), TextInput::new("value").label("before label"))
            .unwrap();
        let model = WorkspaceModel::with_layout(
            WorkspaceLayout::new([
                RegionState::new(RegionId::Primary, RegionRole::Primary).fill_priority(1),
                RegionState::new(RegionId::Inspector, RegionRole::Inspector).size(180.0),
            ])
            .unwrap(),
        );
        let workspace = context
            .create_component(
                document(),
                Workspace::from_model(
                    &model,
                    [
                        WorkspaceRegionSlot::borrowed(RegionId::Primary, text.stable_id()),
                        WorkspaceRegionSlot::borrowed(RegionId::Inspector, input.stable_id()),
                    ],
                ),
            )
            .unwrap();
        Workspace::assemble(&mut context, workspace).unwrap();
        assert_eq!(
            context
                .world()
                .accessibility(text.stable_id())
                .unwrap()
                .role,
            AccessibilityRole::Text
        );
        assert!(
            context
                .world()
                .interaction(input.stable_id())
                .unwrap()
                .focusable
        );
        context
            .update_component(text, |view, _| view.value = "after".into())
            .unwrap();
        context
            .update_component(input, |view, _| {
                view.disabled = true;
                view.label = Some("after label".into());
            })
            .unwrap();
        Workspace::assemble(&mut context, workspace).unwrap();
        context.reproject_component(workspace).unwrap();
        assert_eq!(context.world().text(text.stable_id()), Some("after"));
        assert_eq!(
            context
                .world()
                .accessibility(text.stable_id())
                .unwrap()
                .role,
            AccessibilityRole::Text
        );
        let accessibility = context.world().accessibility(input.stable_id()).unwrap();
        assert_eq!(accessibility.label.as_deref(), Some("after label"));
        assert!(accessibility.disabled);
        assert!(
            !context
                .world()
                .interaction(input.stable_id())
                .unwrap()
                .focusable
        );
    }

    fn five_region_layout() -> WorkspaceLayout {
        WorkspaceLayout::new([
            RegionState::new(RegionId::Resources, RegionRole::Resources)
                .size(200.0)
                .resizable(true),
            RegionState::new(RegionId::Primary, RegionRole::Primary)
                .min_size(120.0)
                .fill_priority(1),
            RegionState::new(RegionId::Inspector, RegionRole::Inspector)
                .size(180.0)
                .resizable(true),
            RegionState::new(RegionId::PrimaryToolbar, RegionRole::Utility)
                .placement(RegionPlacement::Top)
                .scope(RegionScope::Workspace)
                .size(34.0),
            RegionState::new(RegionId::Diagnostics, RegionRole::Console)
                .placement(RegionPlacement::Bottom)
                .scope(RegionScope::Workspace)
                .size(80.0)
                .resizable(true),
        ])
        .expect("unique placements")
    }

    /// Content kept under a region keeps the theme expressions its padding
    /// and gap were written from; an edge the region sets stays the region's.
    #[test]
    fn overlay_region_style_keeps_the_contents_theme_expressions() {
        use nana_ui_core::SpacingStep;
        let space = nana_ui_runtime::__framework::theme_intent::space;
        let mut content = NodeStyle::default();
        {
            let layout = Arc::make_mut(&mut content.layout);
            layout.gap = Some(LengthSpec::Px(4.0));
            layout.theme.gap = Some(space(SpacingStep::Xs));
            layout.padding_top = Some(LengthSpec::Px(10.0));
            layout.theme.padding_top = Some(space(SpacingStep::Lg));
            layout.padding_left = Some(LengthSpec::Px(12.0));
            layout.theme.padding_left = Some(space(SpacingStep::Xl));
        }
        let mut region = NodeStyle::default();
        {
            let layout = Arc::make_mut(&mut region.layout);
            layout.padding_left = Some(LengthSpec::Px(REGION_SEPARATOR_PX));
            layout.theme.padding_left = Some(region_separator());
        }
        let merged = overlay_region_style(Some(&content), region);
        let layout = &merged.layout;
        assert_eq!(layout.gap, Some(LengthSpec::Px(4.0)));
        assert_eq!(layout.theme.gap, Some(space(SpacingStep::Xs)));
        assert_eq!(layout.padding_top, Some(LengthSpec::Px(10.0)));
        assert_eq!(layout.theme.padding_top, Some(space(SpacingStep::Lg)));
        assert_eq!(
            layout.padding_left,
            Some(LengthSpec::Px(REGION_SEPARATOR_PX))
        );
        assert_eq!(layout.theme.padding_left, Some(region_separator()));
        assert_eq!(layout.theme.padding_right, None);
    }

    fn surface(context: &mut AppContext) -> StableNodeId {
        context
            .create_component(document(), List::new())
            .expect("region surface")
            .stable_id()
    }

    fn mount(context: &mut AppContext, workspace: Workspace) -> Entity<Workspace> {
        context
            .create_component(document(), workspace)
            .expect("workspace")
    }

    #[test]
    fn unique_region_slots_project_visible_children_in_start_primary_end_top_bottom_order() {
        let mut context = new_context();
        let start = surface(&mut context);
        let primary = surface(&mut context);
        let end = surface(&mut context);
        let top = surface(&mut context);
        let bottom = surface(&mut context);
        let model = WorkspaceModel::with_layout(five_region_layout());
        let workspace = Workspace::from_model(
            &model,
            [
                WorkspaceRegionSlot::new(RegionId::Resources, start),
                WorkspaceRegionSlot::new(RegionId::Primary, primary),
                WorkspaceRegionSlot::new(RegionId::Inspector, end),
                WorkspaceRegionSlot::new(RegionId::PrimaryToolbar, top),
                WorkspaceRegionSlot::new(RegionId::Diagnostics, bottom),
            ],
        );
        let entity = mount(&mut context, workspace);
        assert_eq!(
            context.world().node(entity.stable_id()).unwrap().kind,
            NodeKind::Element {
                tag: "workspace".into(),
            }
        );
        assert_eq!(
            context.world().node(entity.stable_id()).unwrap().children,
            vec![start, primary, end, top, bottom]
        );
        assert_eq!(
            context
                .world()
                .node_style(entity.stable_id())
                .unwrap()
                .background_role(),
            Some(SemanticColorRole::Surface)
        );
        let root_layout = &context
            .world()
            .node_style(entity.stable_id())
            .unwrap()
            .layout;
        assert!(root_layout.padding.is_none());
        assert!(
            root_layout.padding_left.is_none()
                && root_layout.padding_right.is_none()
                && root_layout.padding_top.is_none()
                && root_layout.padding_bottom.is_none()
        );
        assert_eq!(
            context
                .world()
                .accessibility(entity.stable_id())
                .unwrap()
                .role,
            AccessibilityRole::Generic
        );
        assert_eq!(
            context
                .world()
                .accessibility(start)
                .unwrap()
                .label
                .as_deref(),
            Some("resources")
        );
        assert_eq!(
            context.world().node_style(start).unwrap().layout.width,
            Some(LengthSpec::Px(200.0))
        );
        assert_eq!(
            context.world().node_style(primary).unwrap().layout.width,
            Some(LengthSpec::Fill)
        );
        assert_eq!(
            context.world().node_style(top).unwrap().layout.height,
            Some(LengthSpec::Px(34.0))
        );
        assert_eq!(
            context.world().node_style(bottom).unwrap().layout.height,
            Some(LengthSpec::Px(80.0))
        );
    }

    #[test]
    fn switching_primary_slot_parks_previous_content_and_remounts_it() {
        let mut context = new_context();
        let first = surface(&mut context);
        let second = surface(&mut context);
        let layout =
            WorkspaceLayout::new([
                RegionState::new(RegionId::Primary, RegionRole::Primary).fill_priority(1)
            ])
            .expect("layout");
        let model = WorkspaceModel::with_layout(layout);
        let entity = mount(
            &mut context,
            Workspace::from_model(&model, [WorkspaceRegionSlot::new(RegionId::Primary, first)]),
        );
        assert_eq!(
            context.world().node(entity.stable_id()).unwrap().children,
            vec![first]
        );

        context
            .update_component(entity, |workspace, _| {
                workspace.slots = vec![WorkspaceRegionSlot::new(RegionId::Primary, second)];
            })
            .unwrap();
        assert_eq!(
            context.world().node(entity.stable_id()).unwrap().children,
            vec![second]
        );
        assert_eq!(context.world().mount_state(first), Some(MountState::Parked));
        assert!(context.world().is_mounted(second));
        assert!(!context.world().document_order(document()).contains(&first));

        context
            .update_component(entity, |workspace, _| {
                workspace.slots = vec![WorkspaceRegionSlot::new(RegionId::Primary, first)];
            })
            .unwrap();
        assert_eq!(
            context.world().node(entity.stable_id()).unwrap().children,
            vec![first]
        );
        assert!(context.world().is_mounted(first));
        assert_eq!(
            context.world().mount_state(second),
            Some(MountState::Parked)
        );
        assert!(context.world().document_order(document()).contains(&first));
    }

    #[test]
    fn collapsed_and_hidden_regions_omit_content_from_the_track() {
        let mut context = new_context();
        let start = surface(&mut context);
        let primary = surface(&mut context);
        let hidden = surface(&mut context);
        let layout = WorkspaceLayout::new([
            RegionState::new(RegionId::Resources, RegionRole::Resources)
                .size(200.0)
                .collapsible(true)
                .collapsed(true),
            RegionState::new(RegionId::Primary, RegionRole::Primary).fill_priority(1),
            RegionState::new(RegionId::Inspector, RegionRole::Inspector)
                .size(180.0)
                .hidden(true),
        ])
        .expect("layout");
        let model = WorkspaceModel::with_layout(layout);
        let entity = mount(
            &mut context,
            Workspace::from_model(
                &model,
                [
                    WorkspaceRegionSlot::new(RegionId::Resources, start),
                    WorkspaceRegionSlot::new(RegionId::Primary, primary),
                    WorkspaceRegionSlot::new(RegionId::Inspector, hidden),
                ],
            ),
        );
        assert_eq!(
            context.world().node(entity.stable_id()).unwrap().children,
            vec![primary]
        );
        assert!(context.world().node(start).unwrap().parent.is_none());
        assert!(context.world().node(hidden).unwrap().parent.is_none());
    }

    #[test]
    fn a_transitioning_region_is_not_clamped_by_its_min_size() {
        let mut context = new_context();
        let start = surface(&mut context);
        let primary = surface(&mut context);
        let layout = WorkspaceLayout::new([
            RegionState::new(RegionId::Resources, RegionRole::Resources)
                .size(235.0)
                .min_size(180.0)
                .collapsible(true),
            RegionState::new(RegionId::Primary, RegionRole::Primary).fill_priority(1),
        ])
        .expect("layout");
        let model = WorkspaceModel::with_layout(layout);
        let entity = mount(
            &mut context,
            Workspace::from_model(
                &model,
                [
                    WorkspaceRegionSlot::new(RegionId::Resources, start),
                    WorkspaceRegionSlot::new(RegionId::Primary, primary),
                ],
            ),
        );
        // 展开态：min_size 照常钳制交互尺寸。
        assert_eq!(
            context.world().node_style(start).unwrap().layout.min_width,
            Some(LengthSpec::Px(180.0))
        );
        // 收起过渡采样期：min_size 必须让位，否则动画被钳死在最小宽度。
        context
            .update_component(entity, |workspace, _| {
                assert!(workspace.apply(
                    WorkspaceMutation::SetRegionCollapsed(RegionId::Resources, true),
                    Duration::from_millis(40),
                ));
            })
            .unwrap();
        let style = context.world().node_style(start).unwrap();
        assert_eq!(style.layout.min_width, Some(LengthSpec::Px(0.0)));
        assert_eq!(style.layout.width, Some(LengthSpec::Px(235.0)));
        // 结算后区域内容停靠，不再占据 track。
        context
            .update_component(entity, |workspace, _| {
                assert!(workspace.apply(
                    WorkspaceMutation::AdvanceAnimations,
                    Duration::from_millis(40) + WORKSPACE_REGION_TRANSITION_DURATION,
                ));
            })
            .unwrap();
        assert_eq!(context.world().mount_state(start), Some(MountState::Parked));
    }

    #[test]
    fn overlay_regions_do_not_steal_flex_space() {
        let mut context = new_context();
        let start = surface(&mut context);
        let primary = surface(&mut context);
        let overlay = surface(&mut context);
        let layout = WorkspaceLayout::new([
            RegionState::new(RegionId::Resources, RegionRole::Resources).size(200.0),
            RegionState::new(RegionId::Primary, RegionRole::Primary).fill_priority(1),
            RegionState::new(RegionId::Inspector, RegionRole::Inspector)
                .size(180.0)
                .narrow_behavior(NarrowBehavior::Overlay)
                .collapse_below(2000.0),
        ])
        .expect("layout");
        let model = WorkspaceModel::with_layout(layout);
        assert!(
            model
                .layout()
                .region(&RegionId::Inspector)
                .unwrap()
                .responsive_overlay(model.inline_size())
        );
        let entity = mount(
            &mut context,
            Workspace::from_model(
                &model,
                [
                    WorkspaceRegionSlot::new(RegionId::Resources, start),
                    WorkspaceRegionSlot::new(RegionId::Primary, primary),
                    WorkspaceRegionSlot::new(RegionId::Inspector, overlay),
                ],
            ),
        );
        assert_eq!(
            context.world().node(entity.stable_id()).unwrap().children,
            vec![start, primary, overlay]
        );
        let overlay_layout = &context.world().node_style(overlay).unwrap().layout;
        assert_eq!(overlay_layout.position, PositionSpec::Absolute);
        assert_eq!(overlay_layout.flex_grow, Some(0.0));
        assert_eq!(overlay_layout.width, Some(LengthSpec::Px(180.0)));
        let start_layout = &context.world().node_style(start).unwrap().layout;
        assert_eq!(start_layout.position, PositionSpec::Relative);
        assert_eq!(start_layout.flex_grow, Some(0.0));
        let primary_layout = &context.world().node_style(primary).unwrap().layout;
        assert_eq!(primary_layout.width, Some(LengthSpec::Fill));
        assert!(primary_layout.flex_grow.unwrap_or(0.0) > 0.0);
    }

    #[test]
    fn from_model_uses_region_extent_after_collapse_and_resize() {
        let mut model = WorkspaceModel::new();
        assert!(model.update(
            WorkspaceMutation::SetRegionSize(RegionId::Resources, 300.0),
            Duration::ZERO,
        ));
        let resized = Workspace::from_model(&model, []);
        assert_eq!(resized.region_extent(&RegionId::Resources), 300.0);
        assert_eq!(
            resized.region_extent(&RegionId::Resources),
            model.region_extent(&RegionId::Resources)
        );

        assert!(model.update(
            WorkspaceMutation::SetRegionCollapsed(RegionId::Resources, true),
            Duration::from_millis(40),
        ));
        let collapsing = Workspace::from_model(&model, []);
        assert_eq!(
            collapsing.region_extent(&RegionId::Resources),
            model.region_extent(&RegionId::Resources)
        );
        assert!(collapsing.model.region_transitioning(&RegionId::Resources));
        assert!(collapsing.region_extent(&RegionId::Resources) > 0.0);

        assert!(model.update(
            WorkspaceMutation::AdvanceAnimations,
            Duration::from_millis(40) + WORKSPACE_REGION_TRANSITION_DURATION,
        ));
        let collapsed = Workspace::from_model(&model, []);
        assert_eq!(collapsed.region_extent(&RegionId::Resources), 0.0);
        assert!(!collapsed.model.region_transitioning(&RegionId::Resources));
        assert!(
            !collapsed.region_visible(
                collapsed
                    .layout
                    .region(&RegionId::Resources)
                    .expect("resources")
            )
        );
    }

    #[test]
    fn layout_json_round_trips_unchanged_through_from_model() {
        let mut model = WorkspaceModel::new();
        assert!(model.update(
            WorkspaceMutation::SetRegionSize(RegionId::Inspector, 312.0),
            Duration::ZERO,
        ));
        assert!(model.update(
            WorkspaceMutation::SetRegionCollapsed(RegionId::Diagnostics, true),
            Duration::from_millis(500),
        ));
        assert!(model.update(
            WorkspaceMutation::AdvanceAnimations,
            Duration::from_millis(500) + WORKSPACE_REGION_TRANSITION_DURATION,
        ));
        let json = model.layout_json().expect("layout json");
        let view = Workspace::from_model(&model, []);
        assert_eq!(model.layout_json().expect("layout json after view"), json);
        assert_eq!(view.layout.to_json().expect("cloned layout"), json);
    }

    #[test]
    fn workspace_region_queries_match_model_during_transitions() {
        // The view holds no mirrored caches: every region query must agree
        // with the model mid-transition (collapsing) and after it settles.
        let mut model = WorkspaceModel::new();
        assert!(model.update(
            WorkspaceMutation::SetRegionCollapsed(RegionId::Resources, true),
            Duration::ZERO,
        ));
        let view = Workspace::from_model(&model, []);
        for state in view.layout.regions() {
            let id = state.id();
            assert_eq!(view.region_visible(state), model.region_visible(state));
            assert_eq!(view.region_overlay(state), model.region_overlay(state));
            assert_eq!(view.region_extent(id), model.region_extent(id));
            assert_eq!(
                view.shows_resize_handle(id),
                wants_resize_handle(state)
                    && !model.region_transitioning(id)
                    && model.region_visible(state)
            );
        }
        assert!(model.update(
            WorkspaceMutation::AdvanceAnimations,
            Duration::ZERO + WORKSPACE_REGION_TRANSITION_DURATION,
        ));
        let settled = Workspace::from_model(&model, []);
        for state in settled.layout.regions() {
            assert_eq!(settled.region_visible(state), model.region_visible(state));
            assert_eq!(settled.region_overlay(state), model.region_overlay(state));
        }
    }

    #[test]
    fn resize_handle_is_omitted_when_fill_disabled_or_transitioning() {
        let mut context = new_context();
        let disabled_id = RegionId::custom("tools");
        let layout = WorkspaceLayout::new([
            RegionState::new(RegionId::Resources, RegionRole::Resources)
                .size(200.0)
                .collapsible(true)
                .resizable(true),
            RegionState::new(RegionId::Primary, RegionRole::Primary)
                .fill_priority(1)
                .resizable(true),
            RegionState::new(disabled_id.clone(), RegionRole::Utility)
                .size(120.0)
                .resizable(true)
                .disabled(true),
        ])
        .expect("layout");
        let mut model = WorkspaceModel::with_layout(layout);
        let resources = surface(&mut context);
        let primary = surface(&mut context);
        let disabled = surface(&mut context);
        let resources_handle = context
            .create_component(document(), WorkspaceResizeHandle::new(RegionId::Resources))
            .unwrap()
            .stable_id();
        let primary_handle = context
            .create_component(document(), WorkspaceResizeHandle::new(RegionId::Primary))
            .unwrap()
            .stable_id();
        let disabled_handle = context
            .create_component(document(), WorkspaceResizeHandle::new(disabled_id.clone()))
            .unwrap()
            .stable_id();

        let idle = Workspace::from_model(
            &model,
            [
                WorkspaceRegionSlot::new(RegionId::Resources, resources),
                WorkspaceRegionSlot::new(RegionId::Primary, primary),
                WorkspaceRegionSlot::new(disabled_id.clone(), disabled),
            ],
        );
        assert!(idle.shows_resize_handle(&RegionId::Resources));
        assert!(!idle.shows_resize_handle(&RegionId::Primary));
        assert!(!idle.shows_resize_handle(&disabled_id));

        let entity = mount(&mut context, idle);
        let mut slots = WorkspaceSlots::default();
        slots.handles.insert(RegionId::Resources, resources_handle);
        slots.handles.insert(RegionId::Primary, primary_handle);
        slots.handles.insert(disabled_id.clone(), disabled_handle);
        cx_set_assembled_slot(&mut context, entity.stable_id(), slots);
        context.reproject_component(entity).unwrap();
        assert_eq!(
            context.world().node(resources).unwrap().children,
            vec![resources_handle]
        );
        assert!(
            context
                .world()
                .interaction(resources_handle)
                .unwrap()
                .focusable
        );
        assert!(
            context
                .world()
                .interaction(resources_handle)
                .unwrap()
                .pointer_events
        );
        assert!(context.world().node(primary).unwrap().children.is_empty());
        assert!(context.world().node(disabled).unwrap().children.is_empty());

        assert!(model.update(
            WorkspaceMutation::SetRegionCollapsed(RegionId::Resources, true),
            Duration::ZERO,
        ));
        context
            .update_component(entity, |workspace, _| {
                workspace.refresh_from_model(&model);
            })
            .unwrap();
        assert!(
            context
                .read(entity, |workspace| {
                    workspace.model.region_transitioning(&RegionId::Resources)
                        && !workspace.shows_resize_handle(&RegionId::Resources)
                })
                .unwrap()
        );
        assert!(context.world().node(resources).unwrap().children.is_empty());
    }

    #[test]
    fn inspector_stays_separated_from_primary_toolbar() {
        let mut context = new_context();
        let start = surface(&mut context);
        let primary = surface(&mut context);
        let inspector = surface(&mut context);
        let toolbar = surface(&mut context);
        let layout = WorkspaceLayout::new([
            RegionState::new(RegionId::Resources, RegionRole::Resources).size(200.0),
            RegionState::new(RegionId::PrimaryToolbar, RegionRole::Utility)
                .placement(RegionPlacement::Top)
                .scope(RegionScope::Primary)
                .size(34.0),
            RegionState::new(RegionId::Primary, RegionRole::Primary).fill_priority(1),
            RegionState::new(RegionId::Inspector, RegionRole::Inspector).size(180.0),
        ])
        .expect("layout");
        let model = WorkspaceModel::with_layout(layout);
        let entity = mount(
            &mut context,
            Workspace::from_model(
                &model,
                [
                    WorkspaceRegionSlot::new(RegionId::Resources, start),
                    WorkspaceRegionSlot::new(RegionId::Primary, primary),
                    WorkspaceRegionSlot::new(RegionId::Inspector, inspector),
                    WorkspaceRegionSlot::new(RegionId::PrimaryToolbar, toolbar),
                ],
            ),
        );
        Workspace::assemble(&mut context, entity).unwrap();
        context
            .layout_document(document(), LayoutViewport::new(800.0, 400.0))
            .unwrap();

        let toolbar_box = context.world().canonical_layout_box(toolbar).unwrap();
        let primary_box = context.world().canonical_layout_box(primary).unwrap();
        let inspector_box = context.world().canonical_layout_box(inspector).unwrap();
        assert!(
            inspector_box.y + 0.5 >= toolbar_box.y + toolbar_box.height,
            "inspector header must sit below the toolbar row, not on it"
        );
        assert!(
            inspector_box.x + 0.5 >= primary_box.x + primary_box.width,
            "inspector must be a right column beside the editor"
        );
        assert!(
            (toolbar_box.width - (primary_box.width + inspector_box.width)).abs() < 2.0,
            "toolbar spans editor + inspector, got toolbar {} vs columns {}",
            toolbar_box.width,
            primary_box.width + inspector_box.width
        );
        let inspector_style = &context.world().node_style(inspector).unwrap().layout;
        assert_eq!(inspector_style.direction, Some(FlexDirection::Column));
        assert_eq!(
            inspector_style.padding_left,
            Some(LengthSpec::Px(REGION_SEPARATOR_PX))
        );
    }

    #[test]
    fn assemble_creates_resize_handles_for_resizable_regions() {
        let mut context = new_context();
        let resources = surface(&mut context);
        let primary = surface(&mut context);
        let inspector = surface(&mut context);
        let model = WorkspaceModel::with_layout(five_region_layout());
        let entity = mount(
            &mut context,
            Workspace::from_model(
                &model,
                [
                    WorkspaceRegionSlot::new(RegionId::Resources, resources),
                    WorkspaceRegionSlot::new(RegionId::Primary, primary),
                    WorkspaceRegionSlot::new(RegionId::Inspector, inspector),
                ],
            ),
        );
        assert!(Workspace::assemble(&mut context, entity).unwrap());
        let handles = cx_assembled_slot::<WorkspaceSlots>(&context, entity.stable_id())
            .unwrap()
            .handles
            .clone();
        let resources_handle = *handles.get(&RegionId::Resources).expect("resources handle");
        let inspector_handle = *handles.get(&RegionId::Inspector).expect("inspector handle");
        assert!(!handles.contains_key(&RegionId::Primary));
        assert!(
            context
                .world()
                .node(resources)
                .unwrap()
                .children
                .contains(&resources_handle)
        );
        assert!(
            context
                .world()
                .node(inspector)
                .unwrap()
                .children
                .contains(&inspector_handle)
        );
        assert_eq!(
            context.world().node(resources_handle).unwrap().kind,
            NodeKind::Element {
                tag: "workspace-resize-handle".into(),
            }
        );
        assert!(!Workspace::assemble(&mut context, entity).unwrap());
    }

    #[test]
    fn pointer_drag_resizes_resources_and_keeps_size_after_assemble() {
        let mut context = new_context();
        let resources = surface(&mut context);
        let primary = surface(&mut context);
        let model = WorkspaceModel::with_layout(five_region_layout());
        let entity = mount(
            &mut context,
            Workspace::from_model(
                &model,
                [
                    WorkspaceRegionSlot::new(RegionId::Resources, resources),
                    WorkspaceRegionSlot::new(RegionId::Primary, primary),
                ],
            ),
        );
        Workspace::assemble(&mut context, entity).unwrap();
        let handle = cx_assembled_slot::<WorkspaceSlots>(&context, entity.stable_id())
            .and_then(|slots| slots.handles.get(&RegionId::Resources).copied())
            .expect("resources handle");
        context
            .commit_mutations({
                let mut mutations = MutationQueue::new();
                mutations.write_layout(
                    handle,
                    LayoutBox {
                        x: 196.0,
                        y: 0.0,
                        width: RESIZE_HANDLE_SIZE,
                        height: 200.0,
                    },
                );
                mutations
            })
            .unwrap();
        context.rebuild_hit_test(document());

        assert_eq!(
            Workspace::handle_near(&context, document(), 200.0, 20.0),
            Some(handle)
        );
        assert!(
            Workspace::begin_resize(
                &mut context,
                document(),
                1,
                handle,
                200.0,
                20.0,
                Duration::ZERO
            )
            .unwrap()
        );
        assert!(
            Workspace::update_resize(&mut context, document(), 1, 240.0, 20.0, Duration::ZERO)
                .unwrap()
        );
        assert!(Workspace::end_resize(&mut context, document(), 1, Duration::ZERO).unwrap());
        assert_eq!(
            context
                .read(entity, |workspace| workspace
                    .region_extent(&RegionId::Resources))
                .unwrap(),
            240.0
        );
        assert!(context.world().pointer_capture(document(), 1).is_none());

        Workspace::assemble(&mut context, entity).unwrap();
        assert_eq!(
            context
                .read(entity, |workspace| workspace
                    .region_extent(&RegionId::Resources))
                .unwrap(),
            240.0
        );
    }

    #[test]
    fn resize_handle_covers_the_painted_edge() {
        let mut context = new_context();
        let sidebar = context
            .create_component(document(), SidebarFrame::new())
            .expect("sidebar")
            .stable_id();
        let inspector = context
            .create_component(document(), SidebarFrame::new())
            .expect("inspector")
            .stable_id();
        let primary = surface(&mut context);
        let layout = WorkspaceLayout::new([
            RegionState::new(RegionId::Resources, RegionRole::Resources)
                .size(200.0)
                .resizable(true),
            RegionState::new(RegionId::Primary, RegionRole::Primary).fill_priority(1),
            RegionState::new(RegionId::Inspector, RegionRole::Inspector)
                .size(200.0)
                .resizable(true),
        ])
        .expect("layout");
        let entity = mount(
            &mut context,
            Workspace::from_model(
                &WorkspaceModel::with_layout(layout),
                [
                    WorkspaceRegionSlot::new(RegionId::Resources, sidebar),
                    WorkspaceRegionSlot::new(RegionId::Primary, primary),
                    WorkspaceRegionSlot::new(RegionId::Inspector, inspector),
                ],
            ),
        );
        Workspace::assemble(&mut context, entity).unwrap();
        context
            .layout_document(document(), LayoutViewport::new(800.0, 400.0))
            .unwrap();

        let handles = cx_assembled_slot::<WorkspaceSlots>(&context, entity.stable_id())
            .unwrap()
            .handles
            .clone();
        for (id, content, start_edge) in [
            (RegionId::Resources, sidebar, false),
            (RegionId::Inspector, inspector, true),
        ] {
            let handle = *handles.get(&id).expect("handle");
            let region = context.world().canonical_layout_box(content).unwrap();
            let bar = context.world().canonical_layout_box(handle).unwrap();
            let edge = if start_edge {
                region.x
            } else {
                region.x + region.width
            };
            assert!((bar.x + bar.width / 2.0 - edge).abs() < 0.5);
            assert!((bar.width - RESIZE_HANDLE_SIZE).abs() < 0.5);
            assert!((bar.height - region.height).abs() < 0.5);
            assert!(
                !context
                    .world()
                    .node_style(content)
                    .unwrap()
                    .layout
                    .clips_overflow()
            );
        }
    }

    #[test]
    fn resize_handle_uses_transparent_box_with_indicator_painter_and_resize_cursor() {
        let mut context = new_context();
        let resources = surface(&mut context);
        let primary = surface(&mut context);
        let inspector = surface(&mut context);
        let bottom = surface(&mut context);
        let model = WorkspaceModel::with_layout(five_region_layout());
        let entity = mount(
            &mut context,
            Workspace::from_model(
                &model,
                [
                    WorkspaceRegionSlot::new(RegionId::Resources, resources),
                    WorkspaceRegionSlot::new(RegionId::Primary, primary),
                    WorkspaceRegionSlot::new(RegionId::Inspector, inspector),
                    WorkspaceRegionSlot::new(RegionId::Diagnostics, bottom),
                ],
            ),
        );
        Workspace::assemble(&mut context, entity).unwrap();
        context
            .layout_document(document(), LayoutViewport::new(800.0, 400.0))
            .unwrap();

        let handles = cx_assembled_slot::<WorkspaceSlots>(&context, entity.stable_id())
            .unwrap()
            .handles
            .clone();
        let resources_handle = *handles.get(&RegionId::Resources).expect("resources handle");
        let inspector_handle = *handles.get(&RegionId::Inspector).expect("inspector handle");
        let bottom_handle = *handles.get(&RegionId::Diagnostics).expect("bottom handle");

        let idle_resources_style = context
            .world()
            .node_style(resources_handle)
            .expect("resources handle style")
            .clone();
        assert_eq!(idle_resources_style.background_role(), None);
        assert_eq!(
            idle_resources_style.layout.cursor,
            Some(CursorSpec::EwResize)
        );
        assert!(idle_resources_style.painter.is_some());

        let inspector_style = context
            .world()
            .node_style(inspector_handle)
            .expect("inspector handle style");
        assert_eq!(inspector_style.background_role(), None);
        assert_eq!(inspector_style.layout.cursor, Some(CursorSpec::EwResize));

        let bottom_style = context
            .world()
            .node_style(bottom_handle)
            .expect("bottom handle style");
        assert_eq!(bottom_style.background_role(), None);
        assert_eq!(bottom_style.layout.cursor, Some(CursorSpec::NsResize));

        let box_rect = context
            .world()
            .canonical_layout_box(resources_handle)
            .expect("resources handle box");
        assert!(
            Workspace::begin_resize(
                &mut context,
                document(),
                1,
                resources_handle,
                box_rect.x + box_rect.width * 0.5,
                box_rect.y + 10.0,
                Duration::ZERO,
            )
            .unwrap()
        );
        let active_resources_style = context
            .world()
            .node_style(resources_handle)
            .expect("active handle style")
            .clone();
        assert_eq!(active_resources_style.background_role(), None);
        assert_ne!(active_resources_style.painter, idle_resources_style.painter);

        assert!(Workspace::end_resize(&mut context, document(), 1, Duration::ZERO).unwrap());
        let ended_resources_style = context
            .world()
            .node_style(resources_handle)
            .expect("ended handle style")
            .clone();
        assert_eq!(ended_resources_style.background_role(), None);
        assert_eq!(ended_resources_style.painter, idle_resources_style.painter);
    }
}
