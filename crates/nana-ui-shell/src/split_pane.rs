use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use nana_ui_core::{
    AlignSpec, CursorSpec, FlexDirection, JustifySpec, LengthSpec, OverflowSpec, SemanticColorRole,
};

use crate::split_pane_model::{SplitAxis, SplitPaneModel, SplitPaneMutation};
use nana_ui_runtime::__framework::hooks::{ResizeHandleOps, TypeBehavior};
use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::__framework::{
    ActiveDragOps, DespawnTable, cx_begin_active_drag, cx_clear_active_drag, cx_side_table_mut,
    world_component_layout_box, world_nodes_of_component, world_pointer_capture,
    world_pointer_layout_position, world_widget_visual_ref,
};
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentView, DocumentId, Entity,
    FrameworkError, InteractionState, MutationQueue, NodeKind, NodeStyle, StableNodeId,
    TextContent, UiWorld,
};
use nana_ui_widgets::resize_handle::{HANDLE_HIT_SLOP, SPLIT_PANE_RANK};

pub(crate) const HANDLE_SIZE: f32 = nana_ui_core::space::MD;
pub(crate) const INDICATOR_SIZE: f32 = nana_ui_core::space::XXS;

/// Visual style of a [`SplitPane`] divider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SplitDividerStyle {
    /// Default 8px hit strip with a 2px centered indicator (`Border` / `BorderStrong`).
    #[default]
    Standard,
    /// Minimal 1px hairline (`BorderSoft` -> `BorderStrong` on hover -> `Accent` while
    /// dragging) with the shared [`HANDLE_HIT_SLOP`] hit band around it.
    Hairline,
}

/// Emitted by [`SplitPane`] when its sized pane width/height changes during a drag,
/// keyboard adjustment, or container clamping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplitSizeChanged {
    pub size: f32,
    pub effective_size: f32,
}

/// Emitted by [`SplitPane`] when a resize gesture commits (pointer release or
/// keyboard adjustment), carrying the persisted preferred size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplitResizeCommitted {
    pub size: f32,
}

/// Two children and a resize handle. Size comes from [`SplitPaneModel`].
///
/// Host applies [`SplitPaneMutation`]; this view reflects the model. Application
/// content stays in the `first` / `second` slots. [`SplitPane::assemble`] wraps
/// each slot in a split-owned shell so pane geometry has a single writer: host
/// content (a [`ScrollView`](nana_ui_runtime::ScrollView), for one) keeps projecting its
/// own node without fighting the split over pane sizing. Assign `handle` to a
/// host-created node; its optional first child is the divider indicator. Host paint
/// set through [`SplitPane::surface`] survives re-projection; geometry stays
/// model-driven.
#[derive(Debug, Clone, PartialEq)]
pub struct SplitPane {
    pub first: Option<StableNodeId>,
    pub second: Option<StableNodeId>,
    pub handle: Option<StableNodeId>,
    pub first_slot: Option<StableNodeId>,
    pub second_slot: Option<StableNodeId>,
    pub model: SplitPaneModel,
    pub divider_style: SplitDividerStyle,
    pub style: NodeStyle,
}

impl SplitPane {
    /// Replaces the node style wholesale.
    ///
    /// Builders that derive layout from other props (such as `size`) overwrite
    /// only the fields they own, so call those after this one.
    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }
    /// A split with no content yet; a view gives it with `.first(..)` and
    /// `.second(..)`.
    pub fn new(model: &SplitPaneModel) -> Self {
        Self {
            first: None,
            second: None,
            handle: None,
            first_slot: None,
            second_slot: None,
            model: model.clone(),
            divider_style: SplitDividerStyle::Standard,
            style: NodeStyle::default(),
        }
    }

    pub fn from_model(model: &SplitPaneModel, first: StableNodeId, second: StableNodeId) -> Self {
        Self {
            first: Some(first),
            second: Some(second),
            handle: None,
            first_slot: None,
            second_slot: None,
            model: model.clone(),
            divider_style: SplitDividerStyle::Standard,
            style: NodeStyle::default(),
        }
    }

    pub fn divider_style(mut self, style: SplitDividerStyle) -> Self {
        self.divider_style = style;
        self
    }

    pub fn divider_extent(&self) -> f32 {
        match self.divider_style {
            SplitDividerStyle::Standard => HANDLE_SIZE,
            SplitDividerStyle::Hairline => nana_ui_core::HAIRLINE,
        }
    }

    pub fn handle(mut self, handle: StableNodeId) -> Self {
        self.handle = Some(handle);
        self
    }

    /// 语义背景色。装配重投影时保留，宿主借此承载工作区区域底色。
    pub fn surface(mut self, role: SemanticColorRole) -> Self {
        self.style.set_background(Some(role));
        self
    }

    pub fn apply(&mut self, mutation: SplitPaneMutation) -> bool {
        self.model.update(mutation)
    }

    fn first_is_sized(&self) -> bool {
        !self.model.from_end()
    }

    fn handle_color(&self) -> SemanticColorRole {
        match self.divider_style {
            SplitDividerStyle::Standard => {
                if self.model.is_active() {
                    SemanticColorRole::BorderStrong
                } else {
                    SemanticColorRole::Border
                }
            }
            SplitDividerStyle::Hairline => {
                if self.model.is_dragging() {
                    SemanticColorRole::Accent
                } else if self.model.hovered() || self.model.focused() {
                    SemanticColorRole::BorderStrong
                } else {
                    SemanticColorRole::BorderSoft
                }
            }
        }
    }

    fn handle_focusable(&self) -> bool {
        true
    }

    fn root_style(&self) -> NodeStyle {
        let mut style = self.style.clone();
        let layout = Arc::make_mut(&mut style.layout);
        layout.direction = Some(split_direction(self.model.axis()));
        layout.align_items = AlignSpec::Stretch;
        layout.width = Some(LengthSpec::Fill);
        layout.height = Some(LengthSpec::Fill);
        layout.flex_shrink.get_or_insert(1.0);
        layout.min_width.get_or_insert(LengthSpec::Px(0.0));
        layout.min_height.get_or_insert(LengthSpec::Px(0.0));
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
            &self.root_style(),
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

    /// Pane geometry lives on the split-owned slot shell, so no other
    /// component's projection can move the divider.
    fn project_pane(
        &self,
        slot: Option<StableNodeId>,
        sized: bool,
        world: &UiWorld,
        mutations: &mut MutationQueue,
    ) {
        let Some(id) = slot else {
            return;
        };
        if world.node(id).is_none() {
            return;
        }
        let horizontal = self.model.axis() == SplitAxis::Horizontal;
        let size = self.model.effective_size(self.divider_extent());
        let (min_size, max_size) = self.model.limits();
        let mut style = NodeStyle::default();
        let layout = Arc::make_mut(&mut style.layout);
        layout.overflow_x = OverflowSpec::Hidden;
        layout.overflow_y = OverflowSpec::Hidden;
        layout.flex_grow = Some(if sized { 0.0 } else { 1.0 });
        layout.flex_shrink = Some(if sized { 0.0 } else { 1.0 });
        if horizontal {
            layout.width = Some(if sized {
                LengthSpec::Px(size)
            } else {
                LengthSpec::Fill
            });
            layout.height = Some(LengthSpec::Fill);
            if sized {
                layout.min_width = Some(LengthSpec::Px(min_size));
                layout.max_width = Some(LengthSpec::Px(max_size));
            } else {
                layout.min_width = Some(LengthSpec::Px(0.0));
                layout.max_width = None;
            }
        } else {
            layout.width = Some(LengthSpec::Fill);
            layout.height = Some(if sized {
                LengthSpec::Px(size)
            } else {
                LengthSpec::Fill
            });
            if sized {
                layout.min_height = Some(LengthSpec::Px(min_size));
                layout.max_height = Some(LengthSpec::Px(max_size));
            } else {
                layout.min_height = Some(LengthSpec::Px(0.0));
                layout.max_height = None;
            }
        }
        if world.node_style(id) != Some(&style) {
            mutations.set_style(id, style);
        }
    }

    fn project_handle(&self, world: &UiWorld, mutations: &mut MutationQueue) {
        let Some(id) = self.handle else {
            return;
        };
        if world.node(id).is_none() {
            return;
        }
        let horizontal = self.model.axis() == SplitAxis::Horizontal;
        let indicator = world
            .node(id)
            .and_then(|node| node.children.first().copied());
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
        let color = self.handle_color();
        let extent = self.divider_extent();
        let mut style = NodeStyle::default();
        style.set_background(indicator.is_none().then_some(color));
        let layout = Arc::make_mut(&mut style.layout);
        layout.direction = Some(if horizontal {
            FlexDirection::Row
        } else {
            FlexDirection::Column
        });
        layout.align_items = AlignSpec::Center;
        layout.justify_content = JustifySpec::Center;
        layout.flex_grow = Some(0.0);
        layout.flex_shrink = Some(0.0);
        layout.cursor = Some(if horizontal {
            CursorSpec::EwResize
        } else {
            CursorSpec::NsResize
        });
        if horizontal {
            layout.width = Some(LengthSpec::Px(extent));
            layout.min_width = Some(LengthSpec::Px(extent));
            layout.max_width = Some(LengthSpec::Px(extent));
            layout.height = Some(LengthSpec::Fill);
        } else {
            layout.width = Some(LengthSpec::Fill);
            layout.height = Some(LengthSpec::Px(extent));
            layout.min_height = Some(LengthSpec::Px(extent));
            layout.max_height = Some(LengthSpec::Px(extent));
        }
        project_common(
            id,
            world,
            mutations,
            &style,
            InteractionState {
                pointer_events: true,
                focusable: self.handle_focusable(),
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                label: Some(Arc::from("Resize")),
                ..AccessibilityState::default()
            },
        );
        if let Some(indicator) = indicator {
            self.project_indicator(indicator, horizontal, color, world, mutations);
        }
    }

    fn project_indicator(
        &self,
        id: StableNodeId,
        horizontal: bool,
        color: SemanticColorRole,
        world: &UiWorld,
        mutations: &mut MutationQueue,
    ) {
        if world.node(id).is_none() {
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
        let thickness = match self.divider_style {
            SplitDividerStyle::Standard => INDICATOR_SIZE,
            SplitDividerStyle::Hairline => nana_ui_core::HAIRLINE,
        };
        let mut style = NodeStyle::default();
        style.set_background(Some(color));
        let layout = Arc::make_mut(&mut style.layout);
        layout.flex_grow = Some(0.0);
        layout.flex_shrink = Some(0.0);
        if horizontal {
            layout.width = Some(LengthSpec::Px(thickness));
            layout.min_width = Some(LengthSpec::Px(thickness));
            layout.max_width = Some(LengthSpec::Px(thickness));
            layout.height = Some(LengthSpec::Fill);
        } else {
            layout.width = Some(LengthSpec::Fill);
            layout.height = Some(LengthSpec::Px(thickness));
            layout.min_height = Some(LengthSpec::Px(thickness));
            layout.max_height = Some(LengthSpec::Px(thickness));
        }
        project_common(
            id,
            world,
            mutations,
            &style,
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
}

pub(crate) fn split_direction(axis: SplitAxis) -> FlexDirection {
    match axis {
        SplitAxis::Horizontal => FlexDirection::Row,
        SplitAxis::Vertical => FlexDirection::Column,
    }
}

static SPLIT_PANE_DRAG_OPS: ActiveDragOps = ActiveDragOps {
    pre_gesture: false,
    cancel_on_touch_scroll: false,
    cancel_on_escape: true,
    update: |cx, doc, _, ptr, x, y, _| SplitPane::update_resize(cx, doc, ptr, x, y),
    end: |cx, doc, _, ptr, x, y, _, cancel| {
        if !cancel {
            let _ = SplitPane::update_resize(cx, doc, ptr, x, y);
        }
        SplitPane::end_resize(cx, doc, ptr, cancel)
    },
};

static SPLIT_PANE_HANDLES: ResizeHandleOps = ResizeHandleOps {
    rank: SPLIT_PANE_RANK,
    owner_type: crate::component_descriptors::SPLIT_PANE.type_id,
    near_hit: SplitPane::handle_near_hit,
    is_handle: SplitPane::is_handle,
    begin: |cx, document, pointer, target, x, y, _| {
        SplitPane::begin_resize(cx, document, pointer, target, x, y)
    },
    adjust_focused: Some(SplitPane::adjust_focused),
};

impl ComponentView for SplitPane {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::SPLIT_PANE.type_id);

    const BEHAVIOR: TypeBehavior<Self> = TypeBehavior {
        capabilities: Some(|caps| {
            caps.add_resize_handles(&SPLIT_PANE_HANDLES);
            caps.add_hover_move(|cx, doc, target, x, y, now| {
                SplitPane::sync_handle_hover_near_hit(cx, doc, x, y, target, now)
            });
            caps.add_hover_clear(|cx, doc| SplitPane::sync_handle_hover(cx, doc, None));
        }),
        slot_assembler: Some(SplitPane::assemble),
        post_layout: Some(SplitPane::refresh_container_size),
        ..TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "split-pane".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        self.project_root(id, world, mutations);
        self.project_pane(self.first_slot, self.first_is_sized(), world, mutations);
        self.project_handle(world, mutations);
        self.project_pane(self.second_slot, !self.first_is_sized(), world, mutations);
    }
}

const HOVER_PROBE_INTERVAL: Duration = Duration::from_millis(8);

#[derive(Default)]
struct SplitHoverProbeLast(HashMap<DocumentId, Duration>);

impl DespawnTable for SplitHoverProbeLast {
    fn forget_nodes(&mut self, _removed: &HashSet<StableNodeId>) {}

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

fn begin_split_hover_probe(cx: &mut AppContext, document: DocumentId, now: Duration) -> bool {
    let table = cx_side_table_mut::<SplitHoverProbeLast>(cx);
    if let Some(last) = table.0.get(&document)
        && now.saturating_sub(*last) < HOVER_PROBE_INTERVAL
    {
        return false;
    }
    table.0.insert(document, now);
    true
}

pub(crate) fn point_near_handle(cx: &AppContext, handle: StableNodeId, x: f32, y: f32) -> bool {
    let world = cx.world();
    let Some(bounds) = world_component_layout_box(world, handle) else {
        return false;
    };
    let (x, y) = world_pointer_layout_position(world, handle, x, y).unwrap_or((x, y));
    x >= bounds.x - HANDLE_HIT_SLOP
        && y >= bounds.y - HANDLE_HIT_SLOP
        && x <= bounds.x + bounds.width + HANDLE_HIT_SLOP
        && y <= bounds.y + bounds.height + HANDLE_HIT_SLOP
}

pub struct SplitPaneBind<'a> {
    cx: &'a mut AppContext,
    pane: Entity<SplitPane>,
}

impl<'a> SplitPaneBind<'a> {
    pub fn assemble(&mut self) -> Result<bool, FrameworkError> {
        SplitPane::assemble(self.cx, self.pane)
    }

    pub fn begin_resize(
        &mut self,
        pointer_id: u64,
        x: f32,
        y: f32,
    ) -> Result<bool, FrameworkError> {
        let Some(handle) = self.cx.read(self.pane, |pane| pane.handle)? else {
            return Ok(false);
        };
        let doc = document_of(self.cx, self.pane.stable_id())?;
        SplitPane::begin_resize(self.cx, doc, pointer_id, handle, x, y)
    }

    pub fn update_resize(
        &mut self,
        pointer_id: u64,
        x: f32,
        y: f32,
    ) -> Result<bool, FrameworkError> {
        let doc = document_of(self.cx, self.pane.stable_id())?;
        SplitPane::update_resize(self.cx, doc, pointer_id, x, y)
    }

    pub fn end_resize(&mut self, pointer_id: u64, cancel: bool) -> Result<bool, FrameworkError> {
        let doc = document_of(self.cx, self.pane.stable_id())?;
        SplitPane::end_resize(self.cx, doc, pointer_id, cancel)
    }

    pub fn adjust(&mut self, direction: f32) -> Result<bool, FrameworkError> {
        self.apply(SplitPaneMutation::Adjust(direction))
    }

    pub fn apply(&mut self, mutation: SplitPaneMutation) -> Result<bool, FrameworkError> {
        self.cx
            .update_component(self.pane, |pane, _| pane.apply(mutation))
    }
}

impl SplitPane {
    pub fn bind(cx: &mut AppContext, pane: Entity<SplitPane>) -> SplitPaneBind<'_> {
        SplitPaneBind { cx, pane }
    }

    /// Mount the 8px resize handle between split-owned slot shells, then
    /// re-project.
    ///
    /// Created handle and slot identities are reused. Host first/second content
    /// is reparented into the slots, not recreated, and stays untouched by
    /// split projection so its own component views cannot fight pane sizing.
    pub fn assemble(cx: &mut AppContext, pane: Entity<SplitPane>) -> Result<bool, FrameworkError> {
        let parent = pane.stable_id();
        let document = document_of(cx, parent)?;
        let (first, second, handle, first_slot, second_slot) = cx.read(pane, |pane| {
            (
                pane.first,
                pane.second,
                pane.handle,
                pane.first_slot,
                pane.second_slot,
            )
        })?;
        let first = first.filter(|id| cx.world().contains(*id));
        let second = second.filter(|id| cx.world().contains(*id));
        let first_slot = ensure_split_slot(cx, first_slot, document)?;
        let second_slot = ensure_split_slot(cx, second_slot, document)?;
        let handle = match recover_handle(
            cx,
            parent,
            &[first, second, Some(first_slot), Some(second_slot)],
            handle,
        ) {
            Some(id) => id,
            None => create_split_handle(cx, document)?,
        };
        cx.update_component(pane, |pane, _| {
            pane.first = first;
            pane.second = second;
            pane.handle = Some(handle);
            pane.first_slot = Some(first_slot);
            pane.second_slot = Some(second_slot);
        })?;
        let mut children = Vec::new();
        if first.is_some() {
            children.push(first_slot);
        }
        children.push(handle);
        if second.is_some() {
            children.push(second_slot);
        }
        let mut changed = reconcile_ids(cx, parent, &children)?;
        if let Some(first) = first {
            changed |= reconcile_ids(cx, first_slot, &[first])?;
        }
        if let Some(second) = second {
            changed |= reconcile_ids(cx, second_slot, &[second])?;
        }
        cx.reproject_component(pane)?;
        Ok(changed)
    }

    pub fn is_split_pane(cx: &AppContext, id: StableNodeId) -> bool {
        cx.read(Entity::<SplitPane>::from_stable_id(id), |_| ())
            .is_ok()
    }

    pub fn is_handle(cx: &AppContext, id: StableNodeId) -> bool {
        Self::split_for_handle(cx, id).is_some()
    }

    pub fn handle_axis(cx: &AppContext, id: StableNodeId) -> Option<SplitAxis> {
        let entity = Self::split_for_handle(cx, id)?;
        cx.read(entity, |pane| pane.model.axis()).ok()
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

    /// [`Self::handle_near`] for a caller that already hit-tested the
    /// point: `hit` is the topmost node there.
    pub fn handle_near_hit(
        cx: &AppContext,
        document: DocumentId,
        x: f32,
        y: f32,
        hit: Option<StableNodeId>,
    ) -> Option<StableNodeId> {
        if let Some(target) = hit {
            if Self::is_handle(cx, target) {
                return Some(target);
            }
            let mut ancestor = cx.world().parent_id(target);
            while let Some(node) = ancestor {
                if Self::is_handle(cx, node) {
                    return Some(node);
                }
                if let Some(handle) = Self::handle_of_split(cx, node)
                    && point_near_handle(cx, handle, x, y)
                {
                    return Some(handle);
                }
                ancestor = cx.world().parent_id(node);
            }
        }
        // Every pointer move that is not inside a split reaches here, so walk
        // the pane index rather than the document: a tree with no split panes
        // answers without touching a node, and one with splits costs pane count
        // instead of world size.
        Self::panes_in(cx, document).find_map(|pane| {
            let handle = Self::handle_of_split(cx, pane)?;
            point_near_handle(cx, handle, x, y).then_some(handle)
        })
    }

    /// Live `SplitPane` nodes in `document`, in no particular order.
    fn panes_in<'a>(
        cx: &'a AppContext,
        document: DocumentId,
    ) -> impl Iterator<Item = StableNodeId> + 'a {
        world_nodes_of_component(
            cx.world(),
            document,
            crate::component_descriptors::SPLIT_PANE.type_id,
        )
    }

    fn handle_of_split(cx: &AppContext, id: StableNodeId) -> Option<StableNodeId> {
        let entity = Self::split_pane_entity(cx, id)?;
        cx.read(entity, |pane| pane.handle).ok().flatten()
    }

    fn refresh_container_size(
        cx: &mut AppContext,
        id: StableNodeId,
    ) -> Result<bool, FrameworkError> {
        let Some(bounds) = world_component_layout_box(cx.world(), id) else {
            return Ok(false);
        };
        let entity = Entity::<SplitPane>::from_stable_id(id);
        let Ok((axis, divider, current)) = cx.read(entity, |pane| {
            (
                pane.model.axis(),
                pane.divider_extent(),
                pane.model.container_size(),
            )
        }) else {
            return Ok(false);
        };
        let extent = match axis {
            SplitAxis::Horizontal => bounds.width,
            SplitAxis::Vertical => bounds.height,
        };
        if !extent.is_finite() || extent <= 0.0 || current == Some(extent) {
            return Ok(false);
        }
        cx.update_component(entity, |pane, vcx| {
            let before = pane.model.effective_size(divider);
            pane.model.set_container_size(Some(extent));
            let after = pane.model.effective_size(divider);
            if (after - before).abs() > f32::EPSILON {
                vcx.emit(SplitSizeChanged {
                    size: pane.model.size(),
                    effective_size: after,
                });
                true
            } else {
                false
            }
        })
    }

    pub fn begin_resize(
        cx: &mut AppContext,
        document: DocumentId,
        pointer_id: u64,
        target: StableNodeId,
        x: f32,
        y: f32,
    ) -> Result<bool, FrameworkError> {
        let Some(entity) = Self::split_for_handle(cx, target) else {
            return Ok(false);
        };
        let started = cx.update_component(entity, |pane, vcx| {
            let divider = pane.divider_extent();
            vcx.mutations().request_focus(document, Some(target));
            vcx.mutations().capture_pointer(pointer_id, target);
            pane.apply(SplitPaneMutation::Focus);
            pane.model.begin_resize(divider);
            pane.model.move_resize(x, y, divider);
            true
        })?;
        if started {
            cx_begin_active_drag(
                cx,
                document,
                pointer_id,
                entity.stable_id(),
                &SPLIT_PANE_DRAG_OPS,
            );
        }
        Ok(started)
    }

    pub fn update_resize(
        cx: &mut AppContext,
        document: DocumentId,
        pointer_id: u64,
        x: f32,
        y: f32,
    ) -> Result<bool, FrameworkError> {
        let Some(target) = world_pointer_capture(cx.world(), document, pointer_id) else {
            return Ok(false);
        };
        let Some(entity) = Self::split_for_handle(cx, target) else {
            return Ok(false);
        };
        cx.update_component(entity, |pane, vcx| {
            let divider = pane.divider_extent();
            let changed = pane.model.move_resize(x, y, divider);
            if changed {
                vcx.emit(SplitSizeChanged {
                    size: pane.model.size(),
                    effective_size: pane.model.effective_size(divider),
                });
            }
            changed
        })
    }

    pub fn end_resize(
        cx: &mut AppContext,
        document: DocumentId,
        pointer_id: u64,
        cancel: bool,
    ) -> Result<bool, FrameworkError> {
        let Some(target) = world_pointer_capture(cx.world(), document, pointer_id) else {
            return Ok(false);
        };
        let Some(entity) = Self::split_for_handle(cx, target) else {
            return Ok(false);
        };
        cx_clear_active_drag(cx, document, pointer_id, entity.stable_id());
        cx.update_component(entity, |pane, vcx| {
            let divider = pane.divider_extent();
            let before_size = pane.model.size();
            let before = pane.model.effective_size(divider);
            if cancel {
                pane.apply(SplitPaneMutation::CancelResize);
                let after = pane.model.effective_size(divider);
                if (pane.model.size() - before_size).abs() > f32::EPSILON
                    || (after - before).abs() > f32::EPSILON
                {
                    vcx.emit(SplitSizeChanged {
                        size: pane.model.size(),
                        effective_size: after,
                    });
                }
            } else {
                pane.apply(SplitPaneMutation::ResizeEnd);
                vcx.emit(SplitResizeCommitted {
                    size: pane.model.size(),
                });
            }
            vcx.mutations().release_pointer(pointer_id, target);
            true
        })
    }

    /// Throttled pointermove entry: probe the handle near the pointer and sync
    /// hover highlights at most once per frame interval.
    ///
    /// A move outside every handle slop makes [`Self::handle_near`] walk
    /// the whole document, and moves arrive faster than frames, so the probe is
    /// gated here. The highlight lags at most one frame. Cancel/leave paths
    /// call [`Self::sync_handle_hover`] directly — releasing a highlight
    /// must not be throttled.
    pub fn sync_handle_hover_near(
        cx: &mut AppContext,
        document: DocumentId,
        x: f32,
        y: f32,
        now: Duration,
    ) -> Result<bool, FrameworkError> {
        Self::sync_handle_hover_near_hit(cx, document, x, y, cx.pointer_target(document, x, y), now)
    }

    /// [`Self::sync_handle_hover_near`] with the point already hit-tested.
    pub fn sync_handle_hover_near_hit(
        cx: &mut AppContext,
        document: DocumentId,
        x: f32,
        y: f32,
        hit: Option<StableNodeId>,
        now: Duration,
    ) -> Result<bool, FrameworkError> {
        if !begin_split_hover_probe(cx, document, now) {
            return Ok(false);
        }
        let near = Self::handle_near_hit(cx, document, x, y, hit);
        Self::sync_handle_hover(cx, document, near)
    }

    /// Reflect the slop-zone hover onto the split handle highlight.
    ///
    /// `None` — or a target that is not a split handle — releases every hovered
    /// split in the document: the pointermove chain has no exact handle target
    /// to key a leave off once the pointer drifts out of the handle's slop.
    pub fn sync_handle_hover(
        cx: &mut AppContext,
        document: DocumentId,
        target: Option<StableNodeId>,
    ) -> Result<bool, FrameworkError> {
        let active = target.filter(|id| Self::is_handle(cx, *id));
        // Same index, same reason as `handle_near`: this runs on every
        // pointer move that clears the slop zone, and the panes it has to
        // release are panes, not arbitrary nodes.
        let hovered: Vec<Entity<SplitPane>> = Self::panes_in(cx, document)
            .filter_map(|id| Self::split_pane_entity(cx, id))
            .filter(|entity| {
                cx.read(*entity, |pane| pane.model.hovered())
                    .unwrap_or(false)
            })
            .collect();
        let mut changed = false;
        if let Some(handle) = active
            && let Some(entity) = Self::split_for_handle(cx, handle)
        {
            changed |=
                cx.update_component(entity, |pane, _| pane.apply(SplitPaneMutation::Hover(true)))?;
        }
        for entity in hovered {
            let keep_hovered = active.is_some_and(|handle| {
                cx.read(entity, |pane| pane.handle == Some(handle))
                    .unwrap_or(false)
            });
            if keep_hovered {
                continue;
            }
            changed |= cx.update_component(entity, |pane, _| {
                pane.apply(SplitPaneMutation::Hover(false))
            })?;
        }
        Ok(changed)
    }

    pub fn adjust_focused(
        cx: &mut AppContext,
        document: DocumentId,
        direction: f32,
    ) -> Result<bool, FrameworkError> {
        let Some(focused) = cx.world().focused(document) else {
            return Ok(false);
        };
        let Some(entity) =
            Self::split_for_handle(cx, focused).or_else(|| Self::split_pane_entity(cx, focused))
        else {
            return Ok(false);
        };
        cx.update_component(entity, |pane, vcx| {
            let divider = pane.divider_extent();
            let changed = pane.model.adjust_clamped(direction, divider);
            if changed {
                let size = pane.model.size();
                vcx.emit(SplitSizeChanged {
                    size,
                    effective_size: pane.model.effective_size(divider),
                });
                vcx.emit(SplitResizeCommitted { size });
            }
            changed
        })
    }

    fn split_for_handle(cx: &AppContext, id: StableNodeId) -> Option<Entity<SplitPane>> {
        let parent = cx.world().parent_id(id)?;
        let entity = Self::split_pane_entity(cx, parent)?;
        cx.read(entity, |pane| pane.handle == Some(id))
            .ok()
            .filter(|matches| *matches)
            .map(|_| entity)
    }

    fn split_pane_entity(cx: &AppContext, id: StableNodeId) -> Option<Entity<SplitPane>> {
        Self::is_split_pane(cx, id).then(|| Entity::from_stable_id(id))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct SplitHandle;

impl ComponentView for SplitHandle {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "split-handle".into(),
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
            &NodeStyle::default(),
            InteractionState {
                pointer_events: true,
                focusable: true,
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                label: Some(Arc::from("Resize")),
                ..AccessibilityState::default()
            },
        );
    }
}

#[derive(Debug, Clone, PartialEq)]
struct SplitHandleMark;

impl ComponentView for SplitHandleMark {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "split-handle-mark".into(),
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
            &NodeStyle::default(),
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
}

/// Split-owned shell around one host pane. [`SplitPane::project_pane`] writes
/// all pane geometry here; this view is projected once at creation and never
/// touches style again, so the split stays the single style writer.
#[derive(Debug, Clone, PartialEq)]
struct SplitPaneSlot;

impl ComponentView for SplitPaneSlot {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "split-pane-slot".into(),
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
            &NodeStyle::default(),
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
}

fn document_of(context: &AppContext, id: StableNodeId) -> Result<DocumentId, FrameworkError> {
    context
        .world()
        .node(id)
        .map(|node| node.document)
        .ok_or(FrameworkError::MissingView(id))
}

fn recover_handle(
    context: &AppContext,
    parent: StableNodeId,
    owned: &[Option<StableNodeId>],
    stored: Option<StableNodeId>,
) -> Option<StableNodeId> {
    if let Some(id) = stored.filter(|id| context.world().contains(*id)) {
        return Some(id);
    }
    let extras = context
        .world()
        .node(parent)
        .map(|node| {
            node.children
                .into_iter()
                .filter(|id| !owned.contains(&Some(*id)))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    extras
        .iter()
        .copied()
        .find(|id| is_handle_node(context, *id))
        .or_else(|| extras.first().copied())
}

fn ensure_split_slot(
    context: &mut AppContext,
    stored: Option<StableNodeId>,
    document: DocumentId,
) -> Result<StableNodeId, FrameworkError> {
    if let Some(id) = stored.filter(|id| context.world().contains(*id)) {
        return Ok(id);
    }
    Ok(context
        .create_detached_component(document, SplitPaneSlot)?
        .stable_id())
}

fn is_handle_node(context: &AppContext, id: StableNodeId) -> bool {
    matches!(
        context.world().node(id).map(|node| node.kind),
        Some(NodeKind::Element { tag }) if tag == "split-handle" || tag.contains("handle")
    ) || context
        .world()
        .accessibility(id)
        .is_some_and(|state| state.label.as_deref() == Some("Resize"))
}

fn create_split_handle(
    context: &mut AppContext,
    document: DocumentId,
) -> Result<StableNodeId, FrameworkError> {
    let handle = context
        .create_detached_component(document, SplitHandle)?
        .stable_id();
    let indicator = context
        .create_detached_component(document, SplitHandleMark)?
        .stable_id();
    reconcile_ids(context, handle, &[indicator])?;
    Ok(handle)
}

fn reconcile_ids(
    context: &mut AppContext,
    parent: StableNodeId,
    ordered: &[StableNodeId],
) -> Result<bool, FrameworkError> {
    let ordered = ordered
        .iter()
        .copied()
        .filter(|id| *id != parent && context.world().contains(*id))
        .collect::<Vec<_>>();
    let current = context
        .world()
        .node(parent)
        .ok_or(FrameworkError::MissingView(parent))?
        .children
        .clone();
    if current.as_slice() == ordered.as_slice() {
        return Ok(false);
    }
    let keep = ordered.iter().copied().collect::<HashSet<_>>();
    let mut mutations = MutationQueue::new();
    for child in &current {
        if !keep.contains(child) {
            mutations.park_subtree(*child);
        }
    }
    for child in ordered {
        mutations.insert(parent, child, None);
    }
    context.commit_mutations(mutations)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_runtime::__framework::cx_reachable_handle_near;
    use nana_ui_runtime::{
        AppContext, DocumentId, LayoutBox, MutationQueue, ScrollAxes, ScrollView, Stack,
    };

    fn new_context() -> AppContext {
        let mut context = AppContext::new();
        crate::register_builtins(&mut context);
        context
    }

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    fn slot(context: &mut AppContext, tag: &str) -> StableNodeId {
        context
            .create_view(document(), NodeKind::Element { tag: tag.into() }, ())
            .unwrap()
            .stable_id()
    }

    fn mount(
        context: &mut AppContext,
        model: &SplitPaneModel,
        first: StableNodeId,
        second: StableNodeId,
        handle: StableNodeId,
    ) -> Entity<SplitPane> {
        context
            .create_component(
                document(),
                SplitPane::from_model(model, first, second).handle(handle),
            )
            .unwrap()
    }

    enum SlotSide {
        First,
        Second,
    }

    fn pane_slot(context: &AppContext, split: Entity<SplitPane>, side: SlotSide) -> StableNodeId {
        context
            .read(split, |pane| match side {
                SlotSide::First => pane.first_slot,
                SlotSide::Second => pane.second_slot,
            })
            .unwrap()
            .expect("assembled split owns a slot shell")
    }

    #[test]
    fn from_model_horizontal_size_goes_to_first() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let handle = slot(&mut context, "handle");
        let mut model = SplitPaneModel::new(SplitAxis::Horizontal, 200.0, 140.0, 260.0);
        model.update(SplitPaneMutation::SetSize(400.0));
        assert_eq!(model.size(), 260.0);
        let split = mount(&mut context, &model, first, second, handle);
        SplitPane::assemble(&mut context, split).unwrap();
        let first_slot = pane_slot(&context, split, SlotSide::First);
        let second_slot = pane_slot(&context, split, SlotSide::Second);

        assert_eq!(
            context.world().node(split.stable_id()).unwrap().kind,
            NodeKind::Element {
                tag: "split-pane".into(),
            }
        );
        assert_eq!(
            context
                .world()
                .accessibility(split.stable_id())
                .unwrap()
                .role,
            AccessibilityRole::Generic
        );
        let first_layout = &context.world().node_style(first_slot).unwrap().layout;
        assert_eq!(first_layout.width, Some(LengthSpec::Px(260.0)));
        assert_eq!(first_layout.min_width, Some(LengthSpec::Px(140.0)));
        assert_eq!(first_layout.max_width, Some(LengthSpec::Px(260.0)));
        assert_eq!(first_layout.height, Some(LengthSpec::Fill));
        assert_eq!(first_layout.flex_grow, Some(0.0));
        let second_layout = &context.world().node_style(second_slot).unwrap().layout;
        assert_eq!(second_layout.width, Some(LengthSpec::Fill));
        assert_eq!(second_layout.flex_grow, Some(1.0));
        assert_eq!(
            context
                .world()
                .node_style(split.stable_id())
                .unwrap()
                .layout
                .direction,
            Some(FlexDirection::Row)
        );
        // Host content keeps its own style; the split only sizes the shells.
        assert_eq!(
            context
                .world()
                .node_style(first)
                .cloned()
                .unwrap_or_default()
                .layout
                .width,
            None
        );
    }

    #[test]
    fn from_end_assigns_size_to_second() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let handle = slot(&mut context, "handle");
        let model =
            SplitPaneModel::new(SplitAxis::Horizontal, 180.0, 120.0, 240.0).with_from_end(true);
        let split = mount(&mut context, &model, first, second, handle);
        SplitPane::assemble(&mut context, split).unwrap();
        let second_slot = pane_slot(&context, split, SlotSide::Second);

        let first_slot_layout = &context
            .world()
            .node_style(pane_slot(&context, split, SlotSide::First))
            .unwrap()
            .layout;
        assert_eq!(first_slot_layout.width, Some(LengthSpec::Fill));
        assert_eq!(first_slot_layout.flex_grow, Some(1.0));
        let second_layout = &context.world().node_style(second_slot).unwrap().layout;
        assert_eq!(second_layout.width, Some(LengthSpec::Px(180.0)));
        assert_eq!(second_layout.min_width, Some(LengthSpec::Px(120.0)));
        assert_eq!(second_layout.max_width, Some(LengthSpec::Px(240.0)));
        assert_eq!(second_layout.flex_grow, Some(0.0));
    }

    #[test]
    fn assemble_reprojection_keeps_host_surface() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let handle = slot(&mut context, "handle");
        let model = SplitPaneModel::new(SplitAxis::Horizontal, 200.0, 140.0, 260.0);
        let split = context
            .create_component(
                document(),
                SplitPane::from_model(&model, first, second)
                    .handle(handle)
                    .surface(SemanticColorRole::Background),
            )
            .unwrap();

        SplitPane::assemble(&mut context, split).unwrap();

        let style = context.world().node_style(split.stable_id()).unwrap();
        assert_eq!(style.background_role(), Some(SemanticColorRole::Background));
        assert_eq!(style.layout.direction, Some(FlexDirection::Row));
        assert_eq!(style.layout.width, Some(LengthSpec::Fill));
    }

    #[test]
    fn handle_stays_a_pointer_target_when_not_focused() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let handle = slot(&mut context, "handle");
        let model = SplitPaneModel::new(SplitAxis::Horizontal, 200.0, 140.0, 260.0);
        let split = mount(&mut context, &model, first, second, handle);

        assert!(!model.focused());
        assert_eq!(
            context.world().interaction(handle),
            Some(InteractionState {
                pointer_events: true,
                focusable: true,
            })
        );
        assert_eq!(
            context
                .world()
                .accessibility(handle)
                .unwrap()
                .label
                .as_deref(),
            Some("Resize")
        );
        let handle_layout = &context.world().node_style(handle).unwrap().layout;
        assert_eq!(handle_layout.width, Some(LengthSpec::Px(HANDLE_SIZE)));
        assert_eq!(handle_layout.height, Some(LengthSpec::Fill));

        context
            .update_component(split, |pane, _| {
                pane.apply(SplitPaneMutation::Focus);
            })
            .unwrap();
        assert_eq!(
            context.world().interaction(handle),
            Some(InteractionState {
                pointer_events: true,
                focusable: true,
            })
        );
    }

    #[test]
    fn handle_active_style_uses_border_strong() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let handle = slot(&mut context, "handle");
        let model = SplitPaneModel::new(SplitAxis::Vertical, 160.0, 80.0, 280.0);
        let split = mount(&mut context, &model, first, second, handle);

        assert_eq!(
            context
                .world()
                .node_style(handle)
                .unwrap()
                .background_role(),
            Some(SemanticColorRole::Border)
        );
        let handle_layout = &context.world().node_style(handle).unwrap().layout;
        assert_eq!(handle_layout.height, Some(LengthSpec::Px(HANDLE_SIZE)));
        assert_eq!(
            context
                .world()
                .node_style(split.stable_id())
                .unwrap()
                .layout
                .direction,
            Some(FlexDirection::Column)
        );

        context
            .update_component(split, |pane, _| {
                pane.apply(SplitPaneMutation::Hover(true));
            })
            .unwrap();
        assert_eq!(
            context
                .world()
                .node_style(handle)
                .unwrap()
                .background_role(),
            Some(SemanticColorRole::BorderStrong)
        );
        assert_eq!(
            context.world().interaction(handle),
            Some(InteractionState {
                pointer_events: true,
                focusable: true,
            })
        );
    }

    #[test]
    fn pointer_drag_resizes_the_first_pane() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let handle = slot(&mut context, "handle");
        let model = SplitPaneModel::new(SplitAxis::Horizontal, 200.0, 140.0, 260.0);
        let split = mount(&mut context, &model, first, second, handle);
        context
            .commit_mutations({
                let mut mutations = MutationQueue::new();
                mutations.insert(split.stable_id(), handle, None);
                mutations.write_layout(
                    split.stable_id(),
                    LayoutBox {
                        x: 0.0,
                        y: 0.0,
                        width: 400.0,
                        height: 200.0,
                    },
                );
                mutations.write_layout(
                    handle,
                    LayoutBox {
                        x: 200.0,
                        y: 0.0,
                        width: HANDLE_SIZE,
                        height: 200.0,
                    },
                );
                mutations
            })
            .unwrap();

        assert!(SplitPane::begin_resize(&mut context, document(), 1, handle, 204.0, 20.0).unwrap());
        assert!(SplitPane::update_resize(&mut context, document(), 1, 240.0, 20.0).unwrap());
        assert!(SplitPane::end_resize(&mut context, document(), 1, false).unwrap());
        assert_eq!(
            context.read(split, |pane| pane.model.size()).unwrap(),
            236.0
        );
        assert!(context.world().pointer_capture(document(), 1).is_none());
    }

    #[test]
    fn nearby_pointer_still_resolves_the_resize_handle() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let handle = slot(&mut context, "handle");
        let model = SplitPaneModel::new(SplitAxis::Horizontal, 200.0, 140.0, 260.0);
        let split = mount(&mut context, &model, first, second, handle);
        context
            .commit_mutations({
                let mut mutations = MutationQueue::new();
                mutations.insert(split.stable_id(), handle, None);
                mutations.write_layout(
                    handle,
                    LayoutBox {
                        x: 200.0,
                        y: 0.0,
                        width: HANDLE_SIZE,
                        height: 200.0,
                    },
                );
                mutations
            })
            .unwrap();
        context.rebuild_hit_test(document());
        assert_eq!(
            SplitPane::handle_near(&context, document(), 204.0, 20.0),
            Some(handle)
        );
        assert_eq!(
            SplitPane::handle_near(&context, document(), 196.0, 20.0),
            Some(handle)
        );
        assert_eq!(
            SplitPane::handle_near(&context, document(), 40.0, 20.0),
            None
        );
    }

    /// A node painted over the split near its handle keeps a press there;
    /// a press in one of the panes beside the handle still reaches it.
    #[test]
    fn a_node_over_the_handles_slop_keeps_the_press() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let handle = slot(&mut context, "handle");
        let card = slot(&mut context, "card");
        let model = SplitPaneModel::new(SplitAxis::Horizontal, 200.0, 140.0, 260.0);
        let split = mount(&mut context, &model, first, second, handle);
        context
            .commit_mutations({
                let mut mutations = MutationQueue::new();
                mutations.insert(split.stable_id(), first, None);
                mutations.insert(split.stable_id(), handle, None);
                mutations.insert(split.stable_id(), second, None);
                mutations.write_layout(
                    handle,
                    LayoutBox {
                        x: 200.0,
                        y: 0.0,
                        width: HANDLE_SIZE,
                        height: 200.0,
                    },
                );
                mutations.write_layout(
                    card,
                    LayoutBox {
                        x: 203.0,
                        y: 0.0,
                        width: 60.0,
                        height: 40.0,
                    },
                );
                mutations
            })
            .unwrap();
        context.rebuild_hit_test(document());
        let over_card = cx_reachable_handle_near(&context, document(), 205.0, 20.0, Some(card));
        assert_eq!(over_card, None);
        let in_pane = cx_reachable_handle_near(&context, document(), 205.0, 20.0, Some(second));
        assert_eq!(in_pane, Some(handle));
        let nothing_hit = cx_reachable_handle_near(&context, document(), 205.0, 20.0, None);
        assert_eq!(nothing_hit, Some(handle));
    }

    #[test]
    fn idle_project_does_not_dirty() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let handle = slot(&mut context, "handle");
        let model = SplitPaneModel::new(SplitAxis::Horizontal, 200.0, 140.0, 260.0);
        let split = mount(&mut context, &model, first, second, handle);
        let _ = context.take_system_work();
        context.reproject_component(split).unwrap();
        assert!(context.take_system_work().is_empty());
    }

    fn mount_without_handle(
        context: &mut AppContext,
        model: &SplitPaneModel,
        first: StableNodeId,
        second: StableNodeId,
    ) -> Entity<SplitPane> {
        context
            .create_component(document(), SplitPane::from_model(model, first, second))
            .unwrap()
    }

    #[test]
    fn assemble_creates_handle_when_none_was_set() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let model = SplitPaneModel::new(SplitAxis::Horizontal, 200.0, 140.0, 260.0);
        let split = mount_without_handle(&mut context, &model, first, second);
        assert!(context.read(split, |pane| pane.handle).unwrap().is_none());

        assert!(SplitPane::assemble(&mut context, split).unwrap());
        let handle = context
            .read(split, |pane| pane.handle)
            .unwrap()
            .expect("assemble creates a handle");
        let first_slot = pane_slot(&context, split, SlotSide::First);
        let second_slot = pane_slot(&context, split, SlotSide::Second);
        assert_eq!(
            context.world().node(split.stable_id()).unwrap().children,
            vec![first_slot, handle, second_slot]
        );
        assert_eq!(
            context.world().node(first_slot).unwrap().children,
            vec![first]
        );
        assert_eq!(
            context.world().node(second_slot).unwrap().children,
            vec![second]
        );
        assert_eq!(
            context.world().node(handle).unwrap().kind,
            NodeKind::Element {
                tag: "split-handle".into(),
            }
        );
        let handle_layout = &context.world().node_style(handle).unwrap().layout;
        assert_eq!(handle_layout.width, Some(LengthSpec::Px(HANDLE_SIZE)));
        assert_eq!(handle_layout.height, Some(LengthSpec::Fill));
    }

    #[test]
    fn assemble_is_idempotent() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let model = SplitPaneModel::new(SplitAxis::Horizontal, 200.0, 140.0, 260.0);
        let split = mount_without_handle(&mut context, &model, first, second);
        SplitPane::assemble(&mut context, split).unwrap();
        let handle = context
            .read(split, |pane| pane.handle)
            .unwrap()
            .expect("handle");
        let first_slot = pane_slot(&context, split, SlotSide::First);
        let second_slot = pane_slot(&context, split, SlotSide::Second);

        assert!(!SplitPane::assemble(&mut context, split).unwrap());
        assert_eq!(
            context.read(split, |pane| pane.handle).unwrap(),
            Some(handle)
        );
        assert_eq!(
            context.read(split, |pane| pane.first_slot).unwrap(),
            Some(first_slot)
        );
        assert_eq!(
            context.read(split, |pane| pane.second_slot).unwrap(),
            Some(second_slot)
        );
        assert_eq!(
            context.world().node(split.stable_id()).unwrap().children,
            vec![first_slot, handle, second_slot]
        );
    }

    #[test]
    fn assemble_keeps_first_second_host_slots() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let model = SplitPaneModel::new(SplitAxis::Vertical, 160.0, 80.0, 280.0);
        let split = mount_without_handle(&mut context, &model, first, second);
        SplitPane::assemble(&mut context, split).unwrap();
        let first_slot = pane_slot(&context, split, SlotSide::First);
        let second_slot = pane_slot(&context, split, SlotSide::Second);

        let (bound_first, bound_second) = context
            .read(split, |pane| (pane.first, pane.second))
            .unwrap();
        assert_eq!(bound_first, Some(first));
        assert_eq!(bound_second, Some(second));
        assert_eq!(
            context.world().node(first).unwrap().kind,
            NodeKind::Element {
                tag: "first".into(),
            }
        );
        assert_eq!(
            context.world().node(second).unwrap().kind,
            NodeKind::Element {
                tag: "second".into(),
            }
        );
        // Sizing lands on the split-owned shells; host content is untouched.
        let first_layout = &context.world().node_style(first_slot).unwrap().layout;
        assert_eq!(first_layout.height, Some(LengthSpec::Px(160.0)));
        assert_eq!(first_layout.flex_grow, Some(0.0));
        let second_layout = &context.world().node_style(second_slot).unwrap().layout;
        assert_eq!(second_layout.height, Some(LengthSpec::Fill));
        assert_eq!(second_layout.flex_grow, Some(1.0));
        assert_eq!(
            context
                .world()
                .node_style(first)
                .cloned()
                .unwrap_or_default()
                .layout
                .height,
            None
        );
    }

    #[test]
    fn scroll_view_reprojection_leaves_pane_sizing_to_the_split() {
        let mut context = new_context();
        let scroll = context
            .create_detached_component(
                document(),
                ScrollView::new(ScrollAxes::Vertical).style(Stack::fill_column(0.0).node_style()),
            )
            .unwrap()
            .stable_id();
        let second = slot(&mut context, "second");
        let model = SplitPaneModel::new(SplitAxis::Vertical, 180.0, 72.0, 420.0);
        let split = mount_without_handle(&mut context, &model, scroll, second);
        SplitPane::assemble(&mut context, split).unwrap();
        let first_slot = pane_slot(&context, split, SlotSide::First);

        // Hover plumbing re-projects the scroll view through its own component.
        context
            .update_component(
                Entity::<ScrollView>::from_stable_id(scroll),
                |scroll_view, _| scroll_view.hovered = true,
            )
            .unwrap();

        // The shell keeps the model-driven pane size; the scroll view keeps
        // projecting itself without deciding the divider position.
        let slot_layout = &context.world().node_style(first_slot).unwrap().layout;
        assert_eq!(slot_layout.height, Some(LengthSpec::Px(180.0)));
        assert_eq!(slot_layout.flex_grow, Some(0.0));
        let scroll_layout = &context.world().node_style(scroll).unwrap().layout;
        assert_eq!(scroll_layout.flex_grow, Some(1.0));
        assert_eq!(scroll_layout.height, Some(LengthSpec::Fill));
        let handle = context
            .read(split, |pane| pane.handle)
            .unwrap()
            .expect("handle");
        let second_slot = pane_slot(&context, split, SlotSide::Second);
        assert_eq!(
            context.world().node(split.stable_id()).unwrap().children,
            vec![first_slot, handle, second_slot]
        );
    }

    #[test]
    fn assemble_marks_handle_as_split_handle() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let model = SplitPaneModel::new(SplitAxis::Horizontal, 200.0, 140.0, 260.0);
        let split = mount_without_handle(&mut context, &model, first, second);
        SplitPane::assemble(&mut context, split).unwrap();
        let handle = context
            .read(split, |pane| pane.handle)
            .unwrap()
            .expect("handle");
        assert!(SplitPane::is_handle(&context, handle));
        assert_eq!(
            SplitPane::handle_axis(&context, handle),
            Some(SplitAxis::Horizontal)
        );
    }

    #[test]
    fn leaving_the_handle_slop_releases_the_hover_highlight() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let model = SplitPaneModel::new(SplitAxis::Horizontal, 200.0, 140.0, 260.0);
        let split = mount_without_handle(&mut context, &model, first, second);
        SplitPane::assemble(&mut context, split).unwrap();
        let handle = context
            .read(split, |pane| pane.handle)
            .unwrap()
            .expect("handle");

        assert!(SplitPane::sync_handle_hover(&mut context, document(), Some(handle)).unwrap());
        assert!(context.read(split, |pane| pane.model.hovered()).unwrap());

        assert!(SplitPane::sync_handle_hover(&mut context, document(), None).unwrap());
        assert!(!context.read(split, |pane| pane.model.hovered()).unwrap());
    }

    #[test]
    fn split_hover_probe_is_throttled_to_one_per_interval() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let model = SplitPaneModel::new(SplitAxis::Horizontal, 200.0, 140.0, 260.0);
        let split = mount_without_handle(&mut context, &model, first, second);
        SplitPane::assemble(&mut context, split).unwrap();
        let handle = context
            .read(split, |pane| pane.handle)
            .unwrap()
            .expect("handle");
        context
            .commit_mutations({
                let mut mutations = MutationQueue::new();
                mutations.write_layout(
                    handle,
                    LayoutBox {
                        x: 200.0,
                        y: 0.0,
                        width: HANDLE_SIZE,
                        height: 200.0,
                    },
                );
                mutations
            })
            .unwrap();
        context.rebuild_hit_test(document());

        let t0 = Duration::from_millis(1_000);
        assert!(
            SplitPane::sync_handle_hover_near(&mut context, document(), 204.0, 20.0, t0).unwrap()
        );
        assert!(context.read(split, |pane| pane.model.hovered()).unwrap());

        // Moves within the frame interval skip the probe and keep the
        // highlight even though the pointer has left the slop.
        assert!(
            !SplitPane::sync_handle_hover_near(
                &mut context,
                document(),
                600.0,
                20.0,
                t0 + Duration::from_millis(4)
            )
            .unwrap()
        );
        assert!(context.read(split, |pane| pane.model.hovered()).unwrap());

        // After the interval the probe runs and releases the highlight.
        assert!(
            SplitPane::sync_handle_hover_near(
                &mut context,
                document(),
                600.0,
                20.0,
                t0 + Duration::from_millis(16)
            )
            .unwrap()
        );
        assert!(!context.read(split, |pane| pane.model.hovered()).unwrap());
    }

    #[test]
    fn hovering_a_second_split_releases_the_first() {
        let mut context = new_context();
        let model = SplitPaneModel::new(SplitAxis::Horizontal, 200.0, 140.0, 260.0);
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let third = slot(&mut context, "third");
        let fourth = slot(&mut context, "fourth");
        let split_a = mount_without_handle(&mut context, &model, first, second);
        let split_b = mount_without_handle(&mut context, &model, third, fourth);
        SplitPane::assemble(&mut context, split_a).unwrap();
        SplitPane::assemble(&mut context, split_b).unwrap();
        let handle_a = context
            .read(split_a, |pane| pane.handle)
            .unwrap()
            .expect("handle");
        let handle_b = context
            .read(split_b, |pane| pane.handle)
            .unwrap()
            .expect("handle");

        SplitPane::sync_handle_hover(&mut context, document(), Some(handle_a)).unwrap();
        assert!(context.read(split_a, |pane| pane.model.hovered()).unwrap());

        SplitPane::sync_handle_hover(&mut context, document(), Some(handle_b)).unwrap();
        assert!(!context.read(split_a, |pane| pane.model.hovered()).unwrap());
        assert!(context.read(split_b, |pane| pane.model.hovered()).unwrap());
    }

    #[test]
    fn hairline_divider_uses_hairline_width_three_state_colors_and_cancel_restores() {
        let mut context = new_context();
        let first = slot(&mut context, "first");
        let second = slot(&mut context, "second");
        let model = SplitPaneModel::new(SplitAxis::Horizontal, 168.0, 136.0, 320.0)
            .with_other_min_size(300.0);
        let split = context
            .create_component(
                document(),
                SplitPane::from_model(&model, first, second)
                    .divider_style(SplitDividerStyle::Hairline),
            )
            .unwrap();
        SplitPane::assemble(&mut context, split).unwrap();
        let handle = context
            .read(split, |pane| pane.handle)
            .unwrap()
            .expect("handle");
        let indicator = context.world().node(handle).unwrap().children[0];

        assert_eq!(
            context.world().node_style(handle).unwrap().layout.width,
            Some(LengthSpec::Px(nana_ui_core::HAIRLINE))
        );
        assert_eq!(
            context.world().node_style(handle).unwrap().layout.cursor,
            Some(CursorSpec::EwResize)
        );
        assert_eq!(
            context
                .world()
                .node_style(indicator)
                .unwrap()
                .background_role(),
            Some(SemanticColorRole::BorderSoft)
        );

        SplitPane::sync_handle_hover(&mut context, document(), Some(handle)).unwrap();
        assert_eq!(
            context
                .world()
                .node_style(indicator)
                .unwrap()
                .background_role(),
            Some(SemanticColorRole::BorderStrong)
        );

        context
            .commit_mutations({
                let mut mutations = MutationQueue::new();
                mutations.write_layout(
                    split.stable_id(),
                    LayoutBox {
                        x: 0.0,
                        y: 0.0,
                        width: 600.0,
                        height: 400.0,
                    },
                );
                mutations.write_layout(
                    handle,
                    LayoutBox {
                        x: 168.0,
                        y: 0.0,
                        width: nana_ui_core::HAIRLINE,
                        height: 400.0,
                    },
                );
                mutations
            })
            .unwrap();
        context.rebuild_hit_test(document());

        // Nearby slop around the 1px hairline still resolves the handle.
        assert_eq!(
            SplitPane::handle_near(&context, document(), 171.0, 40.0),
            Some(handle)
        );

        let committed = std::sync::Arc::new(std::sync::Mutex::new(Vec::<f32>::new()));
        let committed_hook = std::sync::Arc::clone(&committed);
        context
            .on::<SplitPane, SplitResizeCommitted>(split, move |_, ev, _| {
                committed_hook.lock().unwrap().push(ev.size);
            })
            .unwrap();

        assert!(SplitPane::begin_resize(&mut context, document(), 1, handle, 168.0, 40.0).unwrap());
        assert_eq!(
            context
                .world()
                .node_style(indicator)
                .unwrap()
                .background_role(),
            Some(SemanticColorRole::Accent)
        );
        assert!(SplitPane::update_resize(&mut context, document(), 1, 228.0, 40.0).unwrap());
        assert_eq!(
            context.read(split, |pane| pane.model.size()).unwrap(),
            228.0
        );

        // Cancel restores pre-drag size and emits no commit event.
        assert!(SplitPane::end_resize(&mut context, document(), 1, true).unwrap());
        assert_eq!(
            context.read(split, |pane| pane.model.size()).unwrap(),
            168.0
        );
        assert!(committed.lock().unwrap().is_empty());

        // Committing emits SplitResizeCommitted.
        assert!(SplitPane::begin_resize(&mut context, document(), 1, handle, 168.0, 40.0).unwrap());
        assert!(SplitPane::update_resize(&mut context, document(), 1, 208.0, 40.0).unwrap());
        assert!(SplitPane::end_resize(&mut context, document(), 1, false).unwrap());
        assert_eq!(*committed.lock().unwrap(), vec![208.0]);

        // Cancelling a drag started while container-clamped restores preferred
        // size and emits SplitSizeChanged even if effective_size changes.
        let mut clamped_model = SplitPaneModel::new(SplitAxis::Horizontal, 280.0, 136.0, 320.0)
            .with_other_min_size(300.0);
        clamped_model.set_container_size(Some(500.0));
        let clamped_first = slot(&mut context, "c1");
        let clamped_second = slot(&mut context, "c2");
        let clamped_split = context
            .create_component(
                document(),
                SplitPane::from_model(&clamped_model, clamped_first, clamped_second)
                    .divider_style(SplitDividerStyle::Hairline),
            )
            .unwrap();
        SplitPane::assemble(&mut context, clamped_split).unwrap();
        let clamped_handle = context
            .read(clamped_split, |pane| pane.handle)
            .unwrap()
            .expect("handle");
        let size_events =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::<SplitSizeChanged>::new()));
        let size_events_hook = std::sync::Arc::clone(&size_events);
        context
            .on::<SplitPane, SplitSizeChanged>(clamped_split, move |_, ev, _| {
                size_events_hook.lock().unwrap().push(*ev);
            })
            .unwrap();
        let clamped_cap = 500.0 - 300.0 - nana_ui_core::HAIRLINE;
        assert!(
            SplitPane::begin_resize(
                &mut context,
                document(),
                2,
                clamped_handle,
                clamped_cap,
                40.0
            )
            .unwrap()
        );
        assert!(
            SplitPane::update_resize(&mut context, document(), 2, clamped_cap - 20.0, 40.0)
                .unwrap()
        );
        assert_eq!(
            context
                .read(clamped_split, |pane| pane.model.size())
                .unwrap(),
            clamped_cap - 20.0
        );
        assert!(SplitPane::end_resize(&mut context, document(), 2, true).unwrap());
        assert_eq!(
            context
                .read(clamped_split, |pane| pane.model.size())
                .unwrap(),
            280.0
        );
        let emitted = size_events.lock().unwrap();
        assert_eq!(emitted.last().unwrap().size, 280.0);
        assert_eq!(emitted.last().unwrap().effective_size, clamped_cap);
    }
}
