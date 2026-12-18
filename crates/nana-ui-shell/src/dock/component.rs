use std::sync::{Arc, Mutex};

use nana_ui_core::{
    AlignSpec, BorderWidth, ControlSize, ElevationRole, FlexDirection, HAIRLINE, JustifySpec,
    LengthSpec, OverflowSpec, PositionSpec, RadiusTier, SemanticColorRole, ThemeToken, space,
};

use super::model::{
    DEFAULT_FLOATING_HEIGHT, DEFAULT_FLOATING_WIDTH, DEFAULT_FLOATING_X, DEFAULT_FLOATING_Y,
    DOCK_DIVIDER_HIT_SIZE, DockAxis, DockDropZone, DockFloatingSurface, DockNode,
    activate_runtime_dock_tab, can_hide_id, clamp_ratio, collect_contents, effective_active,
    extract_item, filter_hidden, finite, hide_id, insert_dock_item, is_hidden, reorder_dock_tab,
    show_id, visible_branch,
};
use nana_ui_runtime::__framework::hooks::TypeBehavior;
use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::__framework::{cx_assembled_slot, theme_intent, world_widget_visual_ref};
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentView, InteractionState,
    InteractionStyle, LayoutBox, MutationQueue, NodeKind, NodeStyle, SemanticPaint, StableNodeId,
    Tabs, TextContent, TextVerticalAlignment, UiWorld,
};

pub(super) const DOCK_TITLE_BAR_HEIGHT: f32 =
    ControlSize::Small.height_in(nana_ui_core::UI_METRICS);
const HANDLE_INDICATOR: f32 = nana_ui_core::space::XXS;
const TITLE_PADDING_X: f32 = nana_ui_core::space::SM;
const TAB_OVERLAY_THICKNESS: f32 = nana_ui_core::space::XS;

pub(super) fn chrome_has_handle(chrome: &DockChrome, handle: StableNodeId) -> bool {
    match chrome {
        DockChrome::Split {
            handle: current,
            first,
            second,
            ..
        } => {
            *current == handle
                || chrome_has_handle(first, handle)
                || chrome_has_handle(second, handle)
        }
        DockChrome::Item { .. } | DockChrome::Tabs { .. } => false,
    }
}

/// The first node `pick` answers for, depth first, splits before their panes.
pub(super) fn chrome_find(
    chrome: &DockChrome,
    pick: &mut impl FnMut(&DockChrome) -> Option<StableNodeId>,
) -> Option<StableNodeId> {
    if let Some(found) = pick(chrome) {
        return Some(found);
    }
    match chrome {
        DockChrome::Split { first, second, .. } => {
            chrome_find(first, pick).or_else(|| chrome_find(second, pick))
        }
        DockChrome::Item { .. } | DockChrome::Tabs { .. } => None,
    }
}

pub(super) fn chrome_has_strip(chrome: &DockChrome, strip: StableNodeId) -> bool {
    match chrome {
        DockChrome::Tabs { strip: current, .. } => *current == strip,
        DockChrome::Split { first, second, .. } => {
            chrome_has_strip(first, strip) || chrome_has_strip(second, strip)
        }
        DockChrome::Item { .. } => false,
    }
}

pub(super) fn chrome_has_title(chrome: &DockChrome, title: StableNodeId) -> bool {
    match chrome {
        DockChrome::Item {
            header,
            title: current,
            close,
            ..
        } => *close != Some(title) && (*current == Some(title) || *header == Some(title)),
        DockChrome::Split { first, second, .. } => {
            chrome_has_title(first, title) || chrome_has_title(second, title)
        }
        DockChrome::Tabs { .. } => false,
    }
}

pub(super) fn split_info_for_handle(
    chrome: &DockChrome,
    node: &DockNode,
    handle: StableNodeId,
) -> Option<(StableNodeId, DockAxis, f32, Vec<Arc<str>>)> {
    match (chrome, node) {
        (
            DockChrome::Split {
                handle: current,
                frame,
                first,
                second,
                ..
            },
            DockNode::Split {
                axis,
                ratio,
                first: first_node,
                second: second_node,
            },
        ) => {
            if *current == handle {
                return Some((*frame, *axis, *ratio, first_node.flatten()));
            }
            split_info_for_handle(first, first_node, handle)
                .or_else(|| split_info_for_handle(second, second_node, handle))
        }
        _ => None,
    }
}

pub(super) fn title_item_id(
    chrome: &DockChrome,
    node: &DockNode,
    title: StableNodeId,
) -> Option<Arc<str>> {
    match (chrome, node) {
        (
            DockChrome::Item {
                header,
                title: current,
                close,
                ..
            },
            DockNode::Item { id, .. },
        ) if *close != Some(title) && (*current == Some(title) || *header == Some(title)) => {
            Some(Arc::clone(id))
        }
        (
            DockChrome::Split { first, second, .. },
            DockNode::Split {
                first: first_node,
                second: second_node,
                ..
            },
        ) => title_item_id(first, first_node, title)
            .or_else(|| title_item_id(second, second_node, title)),
        _ => None,
    }
}

pub(super) fn strip_containing_item(
    chrome: &DockChrome,
    node: &DockNode,
    id: &str,
) -> Option<StableNodeId> {
    match (chrome, node) {
        (DockChrome::Tabs { strip, .. }, DockNode::Tabs { tabs, .. })
            if tabs.iter().any(|tab| tab.as_ref() == id) =>
        {
            Some(*strip)
        }
        (
            DockChrome::Split { first, second, .. },
            DockNode::Split {
                first: first_node,
                second: second_node,
                ..
            },
        ) => strip_containing_item(first, first_node, id)
            .or_else(|| strip_containing_item(second, second_node, id)),
        _ => None,
    }
}

pub(super) fn strip_for_tabs(
    chrome: &DockChrome,
    node: &DockNode,
    strip: StableNodeId,
) -> Option<Arc<str>> {
    match (chrome, node) {
        (DockChrome::Tabs { strip: current, .. }, DockNode::Tabs { active, tabs, .. })
            if *current == strip =>
        {
            Some(effective_active(tabs, active))
        }
        (
            DockChrome::Split { first, second, .. },
            DockNode::Split {
                first: first_node,
                second: second_node,
                ..
            },
        ) => strip_for_tabs(first, first_node, strip)
            .or_else(|| strip_for_tabs(second, second_node, strip)),
        _ => None,
    }
}

pub(super) fn collect_drop_leaves(
    chrome: &DockChrome,
    node: &DockNode,
    output: &mut Vec<(Arc<str>, StableNodeId)>,
) {
    match (chrome, node) {
        (DockChrome::Item { frame, .. }, DockNode::Item { id, .. }) => {
            output.push((Arc::clone(id), *frame));
        }
        (DockChrome::Tabs { frame, .. }, DockNode::Tabs { tabs, .. }) => {
            if let Some(id) = tabs.first() {
                output.push((Arc::clone(id), *frame));
            }
        }
        (
            DockChrome::Split { first, second, .. },
            DockNode::Split {
                first: first_node,
                second: second_node,
                ..
            },
        ) => {
            collect_drop_leaves(first, first_node, output);
            collect_drop_leaves(second, second_node, output);
        }
        _ => {}
    }
}

pub(super) fn drop_zone_at(bounds: LayoutBox, x: f32, y: f32) -> Option<DockDropZone> {
    if bounds.width <= 0.0 || bounds.height <= 0.0 || !bounds.contains(x, y) {
        return None;
    }
    let local_x = (x - bounds.x) / bounds.width;
    let local_y = (y - bounds.y) / bounds.height;
    Some(if local_x <= 0.25 {
        DockDropZone::Left
    } else if local_x >= 0.75 {
        DockDropZone::Right
    } else if local_y <= 0.25 {
        DockDropZone::Top
    } else if local_y >= 0.75 {
        DockDropZone::Bottom
    } else {
        DockDropZone::Tab
    })
}

#[derive(Debug, Clone)]
pub(super) struct CloseTarget(pub(super) Arc<Mutex<Arc<str>>>);

impl PartialEq for CloseTarget {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum DockChrome {
    Item {
        frame: StableNodeId,
        header: Option<StableNodeId>,
        title: Option<StableNodeId>,
        close: Option<StableNodeId>,
        close_target: Option<CloseTarget>,
        overlay: Option<StableNodeId>,
    },
    Tabs {
        frame: StableNodeId,
        header: Option<StableNodeId>,
        strip: StableNodeId,
        close: Option<StableNodeId>,
        close_target: Option<CloseTarget>,
        overlay: Option<StableNodeId>,
    },
    Split {
        frame: StableNodeId,
        handle: StableNodeId,
        indicator: StableNodeId,
        first: Box<DockChrome>,
        second: Box<DockChrome>,
    },
}

/// Emitted by [`Dock`] when user interaction changes pane visibility, active tab, or split/tab layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockEvent {
    Hidden(Arc<str>),
    Activated(Arc<str>),
    LayoutChanged,
}

impl DockChrome {
    pub(super) fn frame(&self) -> StableNodeId {
        match self {
            Self::Item { frame, .. } | Self::Tabs { frame, .. } | Self::Split { frame, .. } => {
                *frame
            }
        }
    }

    #[cfg(test)]
    pub(super) fn split_children(&self) -> Option<(StableNodeId, StableNodeId, StableNodeId)> {
        match self {
            Self::Split {
                handle,
                first,
                second,
                ..
            } => Some((first.frame(), *handle, second.frame())),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct DockSplitResize {
    pub(super) handle: StableNodeId,
    pub(super) frame: StableNodeId,
    pub(super) axis: DockAxis,
    pub(super) start: Option<f32>,
    pub(super) start_ratio: f32,
    pub(super) first_ids: Vec<Arc<str>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct DockItemDrag {
    pub(super) id: Arc<str>,
    pub(super) reorder: Option<(Arc<str>, bool)>,
}

/// Recursive split / tabs / item surface.
#[derive(Debug, Clone, PartialEq)]
pub struct Dock {
    pub root: DockNode,
    pub drop_target: Option<(Arc<str>, DockDropZone)>,
    pub locked: bool,
    pub hide_primary_title: bool,
    pub closable: bool,
    pub allow_float: bool,
    pub card_panes: bool,
    pub titles: Vec<(Arc<str>, Arc<str>)>,
    pub style: NodeStyle,
    /// Items omitted from assemble / flatten until [`Self::show`].
    pub hidden: Vec<Arc<str>>,
    /// Center item that cannot hide, matching Gallery `gallery.primary`.
    pub primary: Option<Arc<str>>,
    pub(super) split_resize: Option<DockSplitResize>,
    pub(super) item_drag: Option<DockItemDrag>,
}

impl Dock {
    pub fn new(mut root: DockNode) -> Self {
        root.fold_past_split_depth();
        root.clamp_ratios();
        Self {
            root,
            drop_target: None,
            locked: false,
            hide_primary_title: false,
            closable: false,
            allow_float: true,
            card_panes: false,
            titles: Vec::new(),
            style: NodeStyle::default(),
            hidden: Vec::new(),
            primary: None,
            split_resize: None,
            item_drag: None,
        }
    }

    pub fn primary(mut self, id: impl Into<Arc<str>>) -> Self {
        self.primary = Some(id.into());
        self
    }

    pub fn hide_primary_title(mut self, hide: bool) -> Self {
        self.hide_primary_title = hide;
        self
    }

    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }

    pub fn allow_float(mut self, allow: bool) -> Self {
        self.allow_float = allow;
        self
    }

    pub fn card_panes(mut self, card_panes: bool) -> Self {
        self.card_panes = card_panes;
        self
    }

    pub fn drop_target(mut self, id: impl Into<Arc<str>>, zone: DockDropZone) -> Self {
        self.drop_target = Some((id.into(), zone));
        self
    }

    pub fn locked(mut self, locked: bool) -> Self {
        self.locked = locked;
        self
    }

    pub fn title(mut self, id: impl Into<Arc<str>>, title: impl Into<Arc<str>>) -> Self {
        let id = id.into();
        let title = title.into();
        if let Some(existing) = self.titles.iter_mut().find(|(key, _)| key == &id) {
            existing.1 = title;
        } else {
            self.titles.push((id, title));
        }
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    pub fn flatten(&self) -> Vec<Arc<str>> {
        visible_branch(&self.root, &self.hidden)
            .map(|node| node.flatten())
            .unwrap_or_default()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.root.contains(id)
    }

    pub fn visible_root(&self) -> Option<DockNode> {
        filter_hidden(&self.root, &self.hidden)
    }

    pub fn hide(&mut self, id: impl AsRef<str>) -> bool {
        let changed = hide_id(
            &self.root.flatten(),
            &mut self.hidden,
            self.primary.as_deref(),
            id.as_ref(),
        );
        if changed {
            self.clear_drop_if_missing();
        }
        changed
    }

    pub fn show(&mut self, id: impl AsRef<str>) -> bool {
        show_id(&mut self.hidden, id.as_ref())
    }

    pub fn is_visible(&self, id: &str) -> bool {
        self.contains(id) && !is_hidden(&self.hidden, id)
    }

    /// Make `id` the active tab in its enclosing `Tabs` container, returning whether active changed.
    pub fn activate(&mut self, id: impl AsRef<str>) -> bool {
        let id = id.as_ref();
        if node_already_active(&self.root, id) {
            return false;
        }
        activate_runtime_dock_tab(&mut self.root, id)
    }

    /// Move a tab before or after a sibling in the same strip. Locked docks refuse.
    pub fn reorder_tab(
        &mut self,
        dragged_id: impl AsRef<str>,
        target_id: impl AsRef<str>,
        before: bool,
    ) -> bool {
        if self.locked {
            return false;
        }
        reorder_dock_tab(
            &mut self.root,
            dragged_id.as_ref(),
            target_id.as_ref(),
            before,
        )
    }

    /// Move `id` onto `target`'s `zone`. Fails when extract or insert cannot apply.
    pub fn retarget(
        &mut self,
        id: impl AsRef<str>,
        target: impl AsRef<str>,
        zone: DockDropZone,
    ) -> bool {
        let id = id.as_ref();
        let target = target.as_ref();
        if id == target || self.primary.as_deref() == Some(id) || !self.can_take(id) {
            return false;
        }
        let before = self.root.clone();
        let Some(taken) = extract_item(&mut self.root, id) else {
            return false;
        };
        self.hidden.retain(|hidden| hidden.as_ref() != id);
        if !insert_dock_item(&mut self.root, target, taken, zone) {
            self.root = before;
            return false;
        }
        self.clear_drop_if_missing();
        true
    }

    fn can_take(&self, id: &str) -> bool {
        can_hide_id(
            &self.root.flatten(),
            &self.hidden,
            self.primary.as_deref(),
            id,
        )
    }

    pub(super) fn clear_drop_if_missing(&mut self) {
        if let Some((target, _)) = &self.drop_target
            && !self.is_visible(target.as_ref())
        {
            self.drop_target = None;
        }
    }

    /// Remove `id` from this surface. Fails when the id is missing or last.
    pub fn float_item(&mut self, id: impl AsRef<str>) -> Option<DockFloatingSurface> {
        self.float_item_at(
            id,
            DEFAULT_FLOATING_X,
            DEFAULT_FLOATING_Y,
            DEFAULT_FLOATING_WIDTH,
            DEFAULT_FLOATING_HEIGHT,
        )
    }

    pub fn float_item_at(
        &mut self,
        id: impl AsRef<str>,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> Option<DockFloatingSurface> {
        let id = id.as_ref();
        if !self.can_take(id) {
            return None;
        }
        let taken = extract_item(&mut self.root, id)?;
        self.hidden.retain(|hidden| hidden.as_ref() != id);
        self.clear_drop_if_missing();
        Some(DockFloatingSurface {
            id: Arc::from(id),
            root: taken,
            x: finite(x, DEFAULT_FLOATING_X),
            y: finite(y, DEFAULT_FLOATING_Y),
            width: finite(width, DEFAULT_FLOATING_WIDTH),
            height: finite(height, DEFAULT_FLOATING_HEIGHT),
        })
    }

    pub(super) fn title_for(&self, id: &str) -> Arc<str> {
        self.titles
            .iter()
            .find(|(key, _)| key.as_ref() == id)
            .map(|(_, title)| Arc::clone(title))
            .unwrap_or_else(|| Arc::from(id))
    }

    fn drop_for(&self, id: &str) -> Option<DockDropZone> {
        self.drop_target
            .as_ref()
            .filter(|(target, _)| target.as_ref() == id)
            .map(|(_, zone)| *zone)
    }

    pub(super) fn node_drop(&self, node: &DockNode) -> Option<DockDropZone> {
        match node {
            DockNode::Item { id, .. } => self.drop_for(id),
            DockNode::Tabs { tabs, .. } => tabs.iter().find_map(|id| self.drop_for(id)),
            DockNode::Split { .. } => None,
        }
    }
}

impl ComponentView for Dock {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::DOCK.type_id);

    const BEHAVIOR: TypeBehavior<Self> = TypeBehavior {
        capabilities: Some(|caps| {
            caps.add_press_drag_source(&super::assemble::DOCK_DRAG_SOURCE_OPS);
            caps.add_resize_handles(&super::assemble::DOCK_HANDLES);
        }),
        slot_assembler: Some(Self::assemble_panels),
        slot_projector: Some(Self::project_with_slots),
        ..TypeBehavior::NONE
    };

    fn fit_framework_limits(&mut self) {
        self.root.fold_past_split_depth();
    }

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element { tag: "dock".into() }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        self.project_with_chrome(id, world, mutations, None);
    }
}

impl Dock {
    fn project_with_slots(
        cx: &AppContext,
        id: StableNodeId,
        view: &Self,
        world: &UiWorld,
        mutations: &mut MutationQueue,
    ) {
        view.project_with_chrome(
            id,
            world,
            mutations,
            cx_assembled_slot::<DockChrome>(cx, id),
        );
    }

    fn project_with_chrome(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        mutations: &mut MutationQueue,
        chrome: Option<&DockChrome>,
    ) {
        let visible = visible_branch(&self.root, &self.hidden);
        let root = visible.as_deref().unwrap_or(&self.root);
        if let Some(chrome) = chrome {
            project_chrome(self, chrome, root, None, world, mutations);
        } else {
            project_common(
                id,
                world,
                mutations,
                &dock_root_style(root, &self.style, self.card_panes),
                InteractionState {
                    pointer_events: false,
                    focusable: false,
                },
                dock_root_accessibility(root),
            );
            project_content_slots(root, None, id, world, mutations);
        }
    }
}

pub(super) fn dock_root_style(root: &DockNode, base: &NodeStyle, transparent: bool) -> NodeStyle {
    let mut style = fill_surface(base.clone());
    if transparent {
        style.set_background(None);
    }
    let layout = Arc::make_mut(&mut style.layout);
    match root {
        DockNode::Split { axis, .. } => {
            layout.direction = Some(split_direction(*axis));
            layout.align_items = AlignSpec::Stretch;
        }
        DockNode::Item { .. } | DockNode::Tabs { .. } => {
            layout.direction = Some(FlexDirection::Column);
            layout.align_items = AlignSpec::Stretch;
            layout.position = PositionSpec::Relative;
        }
    }
    style
}

fn dock_root_accessibility(root: &DockNode) -> AccessibilityState {
    let label = match root {
        DockNode::Item { id, .. } => Some(Arc::clone(id)),
        DockNode::Tabs { active, .. } => Some(Arc::clone(active)),
        DockNode::Split { .. } => None,
    };
    AccessibilityState {
        role: AccessibilityRole::Generic,
        label,
        ..AccessibilityState::default()
    }
}

fn fill_surface(mut style: NodeStyle) -> NodeStyle {
    style.set_background(Some(SemanticColorRole::Surface));
    style.set_foreground(Some(SemanticColorRole::Text));
    let layout = Arc::make_mut(&mut style.layout);
    layout.width = Some(layout.width.unwrap_or(LengthSpec::Fill));
    layout.height = Some(layout.height.unwrap_or(LengthSpec::Fill));
    layout.min_width = Some(layout.min_width.unwrap_or(LengthSpec::Px(0.0)));
    layout.min_height = Some(layout.min_height.unwrap_or(LengthSpec::Px(0.0)));
    layout.overflow_x = OverflowSpec::Hidden;
    layout.overflow_y = OverflowSpec::Hidden;
    style
}

fn split_direction(axis: DockAxis) -> FlexDirection {
    match axis {
        DockAxis::Horizontal => FlexDirection::Row,
        DockAxis::Vertical => FlexDirection::Column,
    }
}

fn project_chrome(
    dock: &Dock,
    chrome: &DockChrome,
    node: &DockNode,
    parent_axis: Option<DockAxis>,
    world: &UiWorld,
    mutations: &mut MutationQueue,
) {
    match (chrome, node) {
        (
            DockChrome::Item {
                frame,
                header,
                title,
                close,
                overlay,
                ..
            },
            DockNode::Item { id, content },
        ) => {
            let is_primary = dock.primary.as_deref() == Some(id.as_ref());
            let transparent = dock.card_panes && is_primary && dock.hide_primary_title;
            let card = dock.card_panes && !transparent;
            if let Some(header) = header {
                DockHeader {
                    in_card: dock.card_panes,
                }
                .project(*header, world, mutations);
            }
            if let Some(title) = title {
                let label = dock.title_for(id);
                DockTitle {
                    label: Arc::clone(&label),
                    locked: dock.locked,
                    in_header: header.is_some(),
                }
                .project(*title, world, mutations);
            }
            let _ = close;
            DockItemFrame {
                id: Arc::clone(id),
                card,
                transparent,
                split_axis: parent_axis,
            }
            .project(*frame, world, mutations);
            project_content_slots(node, *content, *frame, world, mutations);
            project_overlay(*overlay, dock.node_drop(node), world, mutations);
        }
        (
            DockChrome::Tabs {
                frame,
                header,
                strip,
                close,
                overlay,
                ..
            },
            DockNode::Tabs {
                tabs,
                active,
                contents,
            },
        ) => {
            if let Some(header) = header {
                DockHeader {
                    in_card: dock.card_panes,
                }
                .project(*header, world, mutations);
            }
            let _ = close;
            DockTabsFrame {
                card: dock.card_panes,
                split_axis: parent_axis,
            }
            .project(*frame, world, mutations);
            if let Some(style) = world.node_style(*strip).cloned() {
                let mut tabs_view = Tabs::new(effective_active(tabs, active))
                    .label("Dock tabs")
                    .fill(true);
                tabs_view.style = style;
                tabs_view.project(*strip, world, mutations);
            }
            project_tab_bodies(tabs, active, contents, *frame, world, mutations);
            project_overlay(*overlay, dock.node_drop(node), world, mutations);
        }
        (
            DockChrome::Split {
                frame,
                handle,
                indicator,
                first,
                second,
            },
            DockNode::Split {
                axis,
                ratio,
                first: first_node,
                second: second_node,
            },
        ) => {
            let ratio = clamp_ratio(*ratio);
            DockSplitFrame {
                axis: *axis,
                transparent: dock.card_panes,
            }
            .project(*frame, world, mutations);
            DockHandle {
                axis: *axis,
                locked: dock.locked,
                subtle: dock.card_panes,
            }
            .project(*handle, world, mutations);
            DockHandleMark {
                axis: *axis,
                pill: dock.card_panes,
            }
            .project(*indicator, world, mutations);
            project_chrome(dock, first, first_node, Some(*axis), world, mutations);
            project_chrome(dock, second, second_node, Some(*axis), world, mutations);
            apply_split_grow(first.frame(), ratio, world, mutations);
            apply_split_grow(second.frame(), 1.0 - ratio, world, mutations);
        }
        _ => project_content_slots(node, None, chrome.frame(), world, mutations),
    }
}

fn project_content_slots(
    node: &DockNode,
    single: Option<StableNodeId>,
    parent: StableNodeId,
    world: &UiWorld,
    mutations: &mut MutationQueue,
) {
    match node {
        DockNode::Item { content, .. } => {
            if let Some(content) = single.or(*content) {
                apply_body_slot(content, false, parent, world, mutations);
            }
        }
        DockNode::Tabs {
            tabs,
            active,
            contents,
        } => project_tab_bodies(tabs, active, contents, parent, world, mutations),
        DockNode::Split { first, second, .. } => {
            let mut slots = Vec::new();
            collect_contents(first, &mut slots);
            collect_contents(second, &mut slots);
            for (_, content) in slots {
                if let Some(content) = content {
                    apply_body_slot(content, false, parent, world, mutations);
                }
            }
        }
    }
}

fn project_tab_bodies(
    tabs: &[Arc<str>],
    active: &Arc<str>,
    contents: &[(Arc<str>, Option<StableNodeId>)],
    parent: StableNodeId,
    world: &UiWorld,
    mutations: &mut MutationQueue,
) {
    let active = effective_active(tabs, active);
    for (id, content) in contents {
        if let Some(content) = *content {
            apply_body_slot(
                content,
                id.as_ref() != active.as_ref(),
                parent,
                world,
                mutations,
            );
        }
    }
}

pub(super) fn apply_body_slot(
    id: StableNodeId,
    hidden: bool,
    parent: StableNodeId,
    world: &UiWorld,
    mutations: &mut MutationQueue,
) {
    if !world.contains(id) {
        return;
    }
    if world
        .node(id)
        .is_some_and(|node| node.parent != Some(parent))
    {
        mutations.insert(parent, id, None);
    }
    let mut style = world.node_style(id).cloned().unwrap_or_default();
    let layout = Arc::make_mut(&mut style.layout);
    let mut changed = layout.hidden != hidden;
    layout.hidden = hidden;
    if layout.flex_grow.is_none() {
        layout.flex_grow = Some(1.0);
        changed = true;
    }
    if layout.flex_shrink.is_none() {
        layout.flex_shrink = Some(1.0);
        changed = true;
    }
    if layout.width.is_none() {
        layout.width = Some(LengthSpec::Fill);
        changed = true;
    }
    if layout.height.is_none() {
        layout.height = Some(LengthSpec::Fill);
        changed = true;
    }
    if layout.min_width.is_none() {
        layout.min_width = Some(LengthSpec::Px(0.0));
        changed = true;
    }
    if layout.min_height.is_none() {
        layout.min_height = Some(LengthSpec::Px(0.0));
        changed = true;
    }
    if changed {
        mutations.set_style(id, style);
    }
}

fn apply_split_grow(id: StableNodeId, grow: f32, world: &UiWorld, mutations: &mut MutationQueue) {
    let Some(current) = world.node_style(id) else {
        return;
    };
    if current.layout.flex_grow == Some(grow) {
        return;
    }
    let mut style = current.clone();
    Arc::make_mut(&mut style.layout).flex_grow = Some(grow);
    mutations.set_style(id, style);
}

fn project_overlay(
    overlay: Option<StableNodeId>,
    zone: Option<DockDropZone>,
    world: &UiWorld,
    mutations: &mut MutationQueue,
) {
    let Some(id) = overlay else {
        return;
    };
    if !world.contains(id) {
        return;
    }
    if let Some(zone) = zone {
        DockDropOverlay {
            zone,
            visible: true,
        }
        .project(id, world, mutations);
    } else if let Some(current) = world.node_style(id)
        && !current.layout.hidden
    {
        let mut style = current.clone();
        Arc::make_mut(&mut style.layout).hidden = true;
        mutations.set_style(id, style);
    }
}

fn apply_card_frame_style(style: &mut NodeStyle, split_axis: Option<DockAxis>) {
    style.set_background(Some(SemanticColorRole::Raised));
    style.set_border(Some(SemanticColorRole::BorderSoft));
    style.set_radius(Some(RadiusTier::Lg));
    style.set_elevation(Some(ElevationRole::Surface));
    let layout = Arc::make_mut(&mut style.layout);
    layout.border_width = Some(HAIRLINE);
    layout.overflow_x = OverflowSpec::Hidden;
    layout.overflow_y = OverflowSpec::Hidden;
    layout.margin_top = Some(LengthSpec::Px(space::SM));
    layout.margin_right = Some(LengthSpec::Px(space::MD));
    layout.margin_bottom = Some(LengthSpec::Px(space::MD));
    layout.margin_left = Some(LengthSpec::Px(space::XS));
    match split_axis {
        Some(DockAxis::Horizontal) => {
            layout.width = Some(LengthSpec::Px(0.0));
            layout.height = None;
        }
        Some(DockAxis::Vertical) => {
            layout.width = None;
            layout.height = Some(LengthSpec::Px(0.0));
        }
        None => {
            layout.width = Some(LengthSpec::Fill);
            layout.height = Some(LengthSpec::Fill);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct DockItemFrame {
    pub(super) id: Arc<str>,
    pub(super) card: bool,
    pub(super) transparent: bool,
    pub(super) split_axis: Option<DockAxis>,
}

impl ComponentView for DockItemFrame {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "dock-item".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &item_frame_style(
                world
                    .node_style(id)
                    .and_then(|style| style.layout.flex_grow),
                self.card,
                self.transparent,
                self.split_axis,
            ),
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                label: Some(Arc::clone(&self.id)),
                ..AccessibilityState::default()
            },
        );
    }
}

fn item_frame_style(
    grow: Option<f32>,
    card: bool,
    transparent: bool,
    split_axis: Option<DockAxis>,
) -> NodeStyle {
    let mut style = fill_surface(NodeStyle::default());
    {
        let layout = Arc::make_mut(&mut style.layout);
        layout.direction = Some(FlexDirection::Column);
        layout.align_items = AlignSpec::Stretch;
        layout.position = PositionSpec::Relative;
        layout.flex_grow = grow;
        layout.flex_shrink = Some(1.0);
    }
    if transparent {
        style.set_background(None);
    } else if card {
        apply_card_frame_style(&mut style, split_axis);
    }
    style
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct DockHeader {
    pub(super) in_card: bool,
}

impl ComponentView for DockHeader {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "dock-header".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &header_style(self.in_card),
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

fn header_style(in_card: bool) -> NodeStyle {
    let mut style = NodeStyle::default();
    if !in_card {
        style.set_background(Some(SemanticColorRole::Header));
    }
    style.set_border(Some(SemanticColorRole::BorderSoft));
    let height = if in_card {
        DOCK_TITLE_BAR_HEIGHT + space::XS
    } else {
        DOCK_TITLE_BAR_HEIGHT
    };
    let layout = Arc::make_mut(&mut style.layout);
    layout.direction = Some(FlexDirection::Row);
    layout.align_items = AlignSpec::Center;
    layout.width = Some(LengthSpec::Fill);
    layout.height = Some(LengthSpec::Px(height));
    layout.min_height = Some(LengthSpec::Px(height));
    layout.flex_grow = Some(0.0);
    layout.flex_shrink = Some(0.0);
    if in_card {
        layout.padding_left = Some(LengthSpec::Px(space::SM));
        layout.padding_right = Some(LengthSpec::Px(space::SM));
    } else {
        layout.padding_right = Some(LengthSpec::Px(space::XS));
    }
    layout.border_sides.bottom_width = Some(HAIRLINE);
    layout.theme.border_bottom_width = Some(ThemeToken::Border(BorderWidth::Hairline).into());
    style
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct DockTitle {
    pub(super) label: Arc<str>,
    pub(super) locked: bool,
    pub(super) in_header: bool,
}

impl ComponentView for DockTitle {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "dock-title".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        if world.text(id) != Some(self.label.as_ref()) {
            mutations.set_text(
                id,
                TextContent {
                    value: self.label.to_string().into(),
                },
            );
        }
        project_common(
            id,
            world,
            mutations,
            &title_style(self.in_header),
            InteractionState {
                pointer_events: !self.locked,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                label: Some(Arc::clone(&self.label)),
                ..AccessibilityState::default()
            },
        );
    }
}

fn title_style(in_header: bool) -> NodeStyle {
    let mut style = NodeStyle::default();
    if !in_header {
        style.set_background(Some(SemanticColorRole::Surface));
    }
    style.set_foreground(Some(SemanticColorRole::Muted));
    style.text_vertical_alignment = TextVerticalAlignment::Center;
    let layout = Arc::make_mut(&mut style.layout);
    if in_header {
        layout.flex_grow = Some(1.0);
        layout.flex_shrink = Some(1.0);
        layout.min_width = Some(LengthSpec::Px(0.0));
    } else {
        layout.width = Some(LengthSpec::Fill);
        layout.flex_grow = Some(0.0);
        layout.flex_shrink = Some(0.0);
    }
    layout.height = Some(LengthSpec::Px(DOCK_TITLE_BAR_HEIGHT));
    layout.min_height = Some(LengthSpec::Px(DOCK_TITLE_BAR_HEIGHT));
    layout.padding_left = Some(LengthSpec::Px(TITLE_PADDING_X));
    layout.padding_right = Some(LengthSpec::Px(TITLE_PADDING_X));
    theme_intent::font(layout, nana_ui_core::TypeRole::Hint);
    theme_intent::weight(layout, nana_ui_core::TextWeight::Semibold);
    layout.white_space = nana_ui_core::WhiteSpaceSpec::Nowrap;
    layout.text_overflow_ellipsis = true;
    style
}

fn node_already_active(node: &DockNode, id: &str) -> bool {
    match node {
        DockNode::Item { .. } => false,
        DockNode::Tabs { tabs, active, .. } => {
            tabs.iter().any(|t| t.as_ref() == id) && active.as_ref() == id
        }
        DockNode::Split { first, second, .. } => {
            node_already_active(first, id) || node_already_active(second, id)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct DockTabsFrame {
    pub(super) card: bool,
    pub(super) split_axis: Option<DockAxis>,
}

impl ComponentView for DockTabsFrame {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "dock-tabs".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let mut style = fill_surface(NodeStyle::default());
        {
            let layout = Arc::make_mut(&mut style.layout);
            layout.direction = Some(FlexDirection::Column);
            layout.align_items = AlignSpec::Stretch;
            layout.position = PositionSpec::Relative;
            layout.flex_grow = world
                .node_style(id)
                .and_then(|style| style.layout.flex_grow);
            layout.flex_shrink = Some(1.0);
        }
        if self.card {
            apply_card_frame_style(&mut style, self.split_axis);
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

#[derive(Debug, Clone, PartialEq)]
pub(super) struct DockSplitFrame {
    pub(super) axis: DockAxis,
    pub(super) transparent: bool,
}

impl ComponentView for DockSplitFrame {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "dock-split".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &split_frame_style(
                self.axis,
                world
                    .node_style(id)
                    .and_then(|style| style.layout.flex_grow),
                self.transparent,
            ),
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

fn split_frame_style(axis: DockAxis, grow: Option<f32>, transparent: bool) -> NodeStyle {
    let mut style = fill_surface(NodeStyle::default());
    if transparent {
        style.set_background(None);
    }
    let layout = Arc::make_mut(&mut style.layout);
    layout.direction = Some(split_direction(axis));
    layout.align_items = AlignSpec::Stretch;
    layout.flex_grow = grow;
    layout.flex_shrink = Some(1.0);
    style
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct DockHandle {
    pub(super) axis: DockAxis,
    pub(super) locked: bool,
    pub(super) subtle: bool,
}

impl ComponentView for DockHandle {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "dock-handle".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &handle_style(self.axis, self.subtle),
            handle_interaction(self.locked),
            AccessibilityState {
                role: AccessibilityRole::Generic,
                label: Some(Arc::from("Resize")),
                ..AccessibilityState::default()
            },
        );
    }
}

fn handle_style(axis: DockAxis, subtle: bool) -> NodeStyle {
    let mut style = NodeStyle::default();
    style.interaction = InteractionStyle {
        focused: SemanticPaint::FOCUS_SURFACE,
        hovered: if subtle {
            SemanticPaint::default()
        } else {
            SemanticPaint {
                background: Some(SemanticColorRole::Hover),
                ..SemanticPaint::default()
            }
        },
        ..InteractionStyle::default()
    }
    .into();
    let layout = Arc::make_mut(&mut style.layout);
    layout.direction = Some(split_direction(axis));
    layout.align_items = AlignSpec::Center;
    layout.justify_content = JustifySpec::Center;
    layout.flex_grow = Some(0.0);
    layout.flex_shrink = Some(0.0);
    match axis {
        DockAxis::Horizontal => {
            layout.width = Some(LengthSpec::Px(DOCK_DIVIDER_HIT_SIZE));
            layout.min_width = Some(LengthSpec::Px(DOCK_DIVIDER_HIT_SIZE));
            layout.height = Some(LengthSpec::Fill);
        }
        DockAxis::Vertical => {
            layout.height = Some(LengthSpec::Px(DOCK_DIVIDER_HIT_SIZE));
            layout.min_height = Some(LengthSpec::Px(DOCK_DIVIDER_HIT_SIZE));
            layout.width = Some(LengthSpec::Fill);
        }
    }
    style
}

fn handle_interaction(locked: bool) -> InteractionState {
    InteractionState {
        pointer_events: !locked,
        focusable: !locked,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct DockHandleMark {
    pub(super) axis: DockAxis,
    pub(super) pill: bool,
}

impl ComponentView for DockHandleMark {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "dock-handle-mark".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &handle_mark_style(self.axis, self.pill),
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState::default(),
        );
    }
}

fn handle_mark_style(axis: DockAxis, pill: bool) -> NodeStyle {
    let mut style = NodeStyle::default();
    if pill {
        style.set_background(Some(SemanticColorRole::BorderSoft));
        style.set_radius(Some(RadiusTier::Full));
        let layout = Arc::make_mut(&mut style.layout);
        layout.flex_grow = Some(0.0);
        layout.flex_shrink = Some(0.0);
        match axis {
            DockAxis::Horizontal => {
                layout.width = Some(LengthSpec::Px(3.0));
                layout.height = Some(LengthSpec::Px(36.0));
            }
            DockAxis::Vertical => {
                layout.height = Some(LengthSpec::Px(3.0));
                layout.width = Some(LengthSpec::Px(36.0));
            }
        }
        return style;
    }
    style.set_background(Some(SemanticColorRole::BorderStrong));
    let layout = Arc::make_mut(&mut style.layout);
    layout.flex_grow = Some(0.0);
    layout.flex_shrink = Some(0.0);
    match axis {
        DockAxis::Horizontal => {
            layout.width = Some(LengthSpec::Px(HANDLE_INDICATOR));
            layout.height = Some(LengthSpec::Fill);
        }
        DockAxis::Vertical => {
            layout.height = Some(LengthSpec::Px(HANDLE_INDICATOR));
            layout.width = Some(LengthSpec::Fill);
        }
    }
    style
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct DockDropOverlay {
    pub(super) zone: DockDropZone,
    pub(super) visible: bool,
}

impl ComponentView for DockDropOverlay {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "dock-drop-overlay".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &overlay_style(self.zone, self.visible),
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

fn overlay_style(zone: DockDropZone, visible: bool) -> NodeStyle {
    let mut style = NodeStyle::default();
    style.set_background(Some(SemanticColorRole::AccentSoft));
    let layout = Arc::make_mut(&mut style.layout);
    layout.position = PositionSpec::Absolute;
    layout.z_index = Some(1);
    layout.hidden = !visible;
    match zone {
        DockDropZone::Left => {
            layout.offset_left = Some(LengthSpec::Px(0.0));
            layout.offset_top = Some(LengthSpec::Px(0.0));
            layout.offset_bottom = Some(LengthSpec::Px(0.0));
            layout.width = Some(LengthSpec::Percent(50.0));
            layout.height = Some(LengthSpec::Fill);
        }
        DockDropZone::Right => {
            layout.offset_right = Some(LengthSpec::Px(0.0));
            layout.offset_top = Some(LengthSpec::Px(0.0));
            layout.offset_bottom = Some(LengthSpec::Px(0.0));
            layout.width = Some(LengthSpec::Percent(50.0));
            layout.height = Some(LengthSpec::Fill);
        }
        DockDropZone::Top => {
            layout.offset_left = Some(LengthSpec::Px(0.0));
            layout.offset_right = Some(LengthSpec::Px(0.0));
            layout.offset_top = Some(LengthSpec::Px(0.0));
            layout.width = Some(LengthSpec::Fill);
            layout.height = Some(LengthSpec::Percent(50.0));
        }
        DockDropZone::Bottom => {
            layout.offset_left = Some(LengthSpec::Px(0.0));
            layout.offset_right = Some(LengthSpec::Px(0.0));
            layout.offset_bottom = Some(LengthSpec::Px(0.0));
            layout.width = Some(LengthSpec::Fill);
            layout.height = Some(LengthSpec::Percent(50.0));
        }
        DockDropZone::Tab => {
            layout.offset_left = Some(LengthSpec::Px(0.0));
            layout.offset_right = Some(LengthSpec::Px(0.0));
            layout.offset_top = Some(LengthSpec::Px(0.0));
            layout.width = Some(LengthSpec::Fill);
            layout.height = Some(LengthSpec::Px(TAB_OVERLAY_THICKNESS));
        }
    }
    style
}

/// Flat bordered inspector / dock content surface.
#[derive(Debug, Clone, PartialEq)]
pub struct DockPanel {
    pub content: Option<StableNodeId>,
    pub padding: f32,
    pub style: NodeStyle,
}

impl DockPanel {
    pub fn new() -> Self {
        Self {
            content: None,
            padding: 0.0,
            style: NodeStyle::default(),
        }
    }

    pub fn content(mut self, content: StableNodeId) -> Self {
        self.content = Some(content);
        self
    }

    pub fn padding(mut self, padding: f32) -> Self {
        self.padding = padding.max(0.0);
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    fn effective_style(&self) -> NodeStyle {
        let mut style = self.style.clone();
        style.set_background(Some(SemanticColorRole::Surface));
        style.set_foreground(Some(SemanticColorRole::Text));
        style.set_border(Some(SemanticColorRole::BorderSoft));
        let layout = Arc::make_mut(&mut style.layout);
        layout.width = Some(LengthSpec::Fill);
        layout.height = Some(layout.height.unwrap_or(LengthSpec::Shrink));
        layout.border_width = Some(nana_ui_core::HAIRLINE);
        layout.border_radius = Some(0.0);
        let pad = LengthSpec::Px(self.padding);
        layout.padding_left = Some(pad);
        layout.padding_right = Some(pad);
        layout.padding_top = Some(pad);
        layout.padding_bottom = Some(pad);
        style
    }
}

impl Default for DockPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl ComponentView for DockPanel {
    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "dock-panel".into(),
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
            &self.effective_style(),
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                ..AccessibilityState::default()
            },
        );
        if let Some(content) = self.content {
            apply_body_slot(content, false, id, world, mutations);
        }
    }
}
