//! Flattened disclosure tree. Application owns node identities and expansion.
//!
//! Which rows are selected is the application's: a
//! [`nana_ui_core::SelectionState`] handed to [`TreeView::selection`], the
//! same contract a table, a list or a grid uses (#117). The tree draws and
//! announces it, and asks for changes with [`TreeSelectionRequested`]: a
//! press asks for [`SelectionGesture::Press`] with its modifiers (Ctrl or
//! Cmd toggles, Shift ranges from the anchor), the arrow keys for
//! [`SelectionGesture::Move`] (Shift extends, Ctrl moves without selecting),
//! Ctrl+Space for [`SelectionGesture::Toggle`] and Ctrl+A for
//! [`SelectionGesture::SelectAll`]. The application applies the request over
//! [`TreeOrder::visible`] and hands the result back. [`TreeView::columns`] puts on
//! / off icons at the end of each row (visible, locked): a press flips one
//! without touching the selection, and dragging across rows sets the same
//! value on each ([`TreeToggleChanged`]). [`TreeView::reorderable`] lets rows
//! be dragged onto another row — before it, into it or after it, with a
//! preview — and reports a [`TreeDropRequested`] for the application to
//! accept or not. [`TreeView::renamable`] opens an in-place text input on F2
//! or a double click: Enter or leaving commits ([`TreeRenameRequested`]),
//! Escape cancels.
//!
//! For assistive technology the tree is a `Tree` named by
//! [`TreeView::label`], and each visible row is a virtual `TreeItem` under it
//! (#349, [`nana_ui_runtime::scene_contract::virtual_tree_item_id`]) with its level, expansion and
//! selection. Click, Focus, Expand and Collapse on a row do what a click, the
//! arrow keys and the disclosure do. Each of a row's toggles is a virtual
//! `Checkbox` under the row (#353, [`nana_ui_runtime::scene_contract::virtual_tree_toggle_id`]) named
//! by its column; Click on it does what a press on the toggle does.

use std::sync::Arc;

use nana_ui_core::{
    ControlSize, Icon, LengthSpec, PositionSpec, SelectionGesture, SelectionModifiers,
    SelectionState, TreeNavigation, TreeNode, TreeOrder, TreeViewEvent, tree_navigation_event,
    tree_preorder,
};
#[cfg(test)]
use nana_ui_runtime::Icons;

use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::scene_contract::{
    ComponentTextRegion, WidgetGlyph, WidgetIcon, WidgetPaintCtx, WidgetPaintOp, WidgetPaintOutput,
    WidgetQuad, WidgetVisual,
};
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentView, DocumentId, Entity,
    FocusWithinChanged, FrameworkError, InteractionState, LayoutBox, MutationQueue, NodeKind,
    NodePointer, NodePointerHooks, NodeStyle, ScrollChanged, ScrollLaidOut, ScrollView,
    ScrollViewportChanged, StableNodeId, TextHorizontalAlignment, TextValue, UiWorld,
};
use nana_ui_runtime::{TextChanged, TextInput};

use nana_ui_runtime::__framework::DRAG_SLOP;

/// Placement resolved for a tree drop target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeDropPosition {
    Before,
    Inside,
    After,
}

/// Framework-owned tree drop intent. Applications keep node semantics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeDropIntent {
    pub target: Arc<str>,
    pub position: TreeDropPosition,
}

/// A column of on / off icons at the end of every row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeToggleColumn {
    pub icon: Icon,
    /// What the column means, for assistive technology: `Visible`.
    pub label: Arc<str>,
}

impl TreeToggleColumn {
    pub fn new(icon: Icon, label: impl Into<Arc<str>>) -> Self {
        Self {
            icon,
            label: label.into(),
        }
    }
}

/// The selection a [`TreeView`] shows: the application's, shared. A new
/// value is a new `Arc`; an unchanged one compares by pointer.
pub type TreeSelection = Arc<SelectionState<Arc<str>>>;

/// A press, a key or an assistive-technology action on the row `id` asked
/// for the selection to change. Apply it to the application's
/// [`SelectionState`] over [`TreeOrder::visible`] and give the tree the
/// result ([`TreeView::selection`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeSelectionRequested {
    pub id: Arc<str>,
    pub gesture: SelectionGesture,
}

impl TreeSelectionRequested {
    /// Apply the request to `selection` over the rows `nodes` shows, as
    /// [`SelectionState::apply`] with [`TreeOrder::visible`]. Returns whether
    /// anything changed.
    pub fn apply_to(
        &self,
        selection: &mut SelectionState<Arc<str>>,
        nodes: &[TreeNode<Arc<str>>],
    ) -> bool {
        selection.apply(
            self.gesture,
            Arc::clone(&self.id),
            &TreeOrder::visible(nodes),
        )
    }
}

/// A row's toggle in `column` was set to `on`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeToggleChanged {
    pub id: Arc<str>,
    pub column: usize,
    pub on: bool,
}

/// `rows` were dropped at `intent`. The tree does not move them: the
/// application changes its nodes if it accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeDropRequested {
    pub rows: Vec<Arc<str>>,
    pub intent: TreeDropIntent,
}

/// `rows` were dragged out of the tree and let go at window `(x, y)`, the
/// coordinates a pointer event carries. Another part of the application
/// may take them there, say a list it maps the point into with
/// [`nana_ui_runtime::UiWorld::pointer_layout_position`].
#[derive(Debug, Clone, PartialEq)]
pub struct TreeDragReleased {
    pub rows: Vec<Arc<str>>,
    pub x: f32,
    pub y: f32,
}

/// `id` was renamed to `text`. The application renames the node if it
/// accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRenameRequested {
    pub id: Arc<str>,
    pub text: String,
}

/// A press held on the tree.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TreeGesture {
    /// On a row: a click, or the start of a drag.
    Press {
        row: Arc<str>,
        origin: (f32, f32),
        /// The row was already selected: a click without a drag selects it
        /// alone on release, a drag takes the whole selection.
        select_on_release: bool,
        dragging: bool,
    },
    /// Across a toggle column, setting each row to `on`.
    Swipe {
        column: usize,
        on: bool,
        touched: Vec<Arc<str>>,
    },
}

/// Visible-row tree. Hidden collapsed children are not projected.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeView {
    pub nodes: Vec<TreeNode<Arc<str>>>,
    pub size: ControlSize,
    pub style: NodeStyle,
    /// Which rows are selected and which is current: the application's.
    /// In [`nana_ui_core::SelectionMode::Multiple`] the tree is announced as
    /// multi-selectable.
    pub selection: TreeSelection,
    /// On / off icons at the end of each row; a node's states are its
    /// [`TreeNode::toggles`].
    pub columns: Vec<TreeToggleColumn>,
    /// Rows drag onto other rows.
    pub reorderable: bool,
    /// F2 or a double click renames a row in place.
    pub renamable: bool,
    /// The tree's name for assistive technology: `Layers`.
    pub label: Option<Arc<str>>,
    /// The row the keyboard last moved to, until the application's
    /// selection catches up with it (several keys in one frame).
    pub(crate) cursor: Option<Arc<str>>,
    pub(crate) gesture: Option<TreeGesture>,
    pub(crate) drop: Option<TreeDropIntent>,
    pub(crate) renaming: Option<Arc<str>>,
    /// What the rename input holds, for a commit by leaving.
    pub(crate) rename_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TreeRenameInput(pub(crate) StableNodeId);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TreeScrollHost(pub(crate) StableNodeId);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRowData {
    pub id: Arc<str>,
    pub label: Arc<str>,
    pub icon: Option<Icon>,
    pub depth: u8,
    pub branch: bool,
    pub expanded: bool,
    pub selected: bool,
    pub disabled: bool,
    pub toggles: Vec<bool>,
    /// Columns this row has no toggle in; see [`TreeNode::hidden_toggles`].
    pub hidden_toggles: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TreeRowGeometry {
    pub id: Arc<str>,
    pub bounds: LayoutBox,
    pub disclosure: Option<LayoutBox>,
    pub icon: Option<(Icon, LayoutBox, [f32; 4])>,
    pub label: ComponentTextRegion,
    pub selected: bool,
    pub disabled: bool,
    pub expanded: bool,
    pub background: Option<[f32; 4]>,
    /// The toggle icons at the end of the row, first column first.
    pub toggles: Vec<(Icon, LayoutBox, [f32; 4])>,
}

/// Where a drop would land: a line between rows, or a row outlined.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreeDropMark {
    pub bounds: LayoutBox,
    pub inside: bool,
    pub color: [f32; 4],
}

impl TreeView {
    /// Replaces the node style wholesale.
    ///
    /// Builders that derive layout from other props (such as `size`) overwrite
    /// only the fields they own, so call those after this one.
    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }
    pub fn new(nodes: impl IntoIterator<Item = TreeNode<Arc<str>>>) -> Self {
        Self {
            nodes: nodes.into_iter().collect(),
            size: ControlSize::Small,
            style: NodeStyle::default(),
            selection: TreeSelection::default(),
            columns: Vec::new(),
            reorderable: false,
            renamable: false,
            label: None,
            cursor: None,
            gesture: None,
            drop: None,
            renaming: None,
            rename_text: String::new(),
        }
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    /// The selection to show: the application's [`SelectionState`].
    pub fn selection(mut self, selection: impl Into<TreeSelection>) -> Self {
        self.selection = selection.into();
        self
    }

    pub fn columns(mut self, columns: impl IntoIterator<Item = TreeToggleColumn>) -> Self {
        self.columns = columns.into_iter().collect();
        self
    }

    pub fn reorderable(mut self, reorderable: bool) -> Self {
        self.reorderable = reorderable;
        self
    }

    pub fn renamable(mut self, renamable: bool) -> Self {
        self.renamable = renamable;
        self
    }

    /// Name the tree for assistive technology. Rows are named by their
    /// labels.
    pub fn label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn visible_rows(&self) -> Vec<TreeRowData> {
        let mut rows = Vec::new();
        collect_rows(&self.nodes, &self.selection, 0, &mut rows);
        rows
    }

    /// The row the keyboard is on: where it last moved, else the
    /// selection's current row.
    pub fn active_id(&self) -> Option<&Arc<str>> {
        self.cursor
            .as_ref()
            .filter(|id| find_node(&self.nodes, id).is_some())
            .or_else(|| {
                self.selection
                    .current()
                    .filter(|id| find_node(&self.nodes, id).is_some())
            })
    }

    /// The row being renamed.
    pub fn renaming(&self) -> Option<&Arc<str>> {
        self.renaming.as_ref()
    }

    /// Apply a navigation step: [`TreeViewEvent::Toggle`] opens or closes a
    /// branch, [`TreeViewEvent::Select`] moves the keyboard to a row (the
    /// selection is the application's). Returns whether anything moved.
    pub fn apply_event(&mut self, event: TreeViewEvent<Arc<str>>) -> bool {
        match event {
            TreeViewEvent::Toggle(id) => toggle_node(&mut self.nodes, &id),
            TreeViewEvent::Select(id) => {
                if find_node(&self.nodes, &id).is_none() {
                    return false;
                }
                let moved = self.active_id() != Some(&id);
                self.cursor = Some(id);
                moved
            }
        }
    }

    /// Step the keyboard by `navigation` from the active row.
    pub fn navigate(&mut self, navigation: TreeNavigation) -> Option<TreeViewEvent<Arc<str>>> {
        let from = self.active_id().cloned();
        let event = tree_navigation_event(&self.nodes, from.as_ref(), navigation)?;
        self.apply_event(event.clone());
        Some(event)
    }

    fn intrinsic_height_for(&self, row_count: usize, metrics: nana_ui_core::ThemeMetrics) -> f32 {
        let count = row_count.max(1) as f32;
        count * self.size.height_in(metrics) + (count - 1.0) * metrics.tree.row_gap
    }
}

impl ComponentView for TreeView {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::TREE_VIEW.type_id);

    const BEHAVIOR: nana_ui_runtime::scene_contract::TypeBehavior<Self> =
        nana_ui_runtime::scene_contract::TypeBehavior {
            activate_at: Some(TreeView::activate_at),
            assembler: Some(TreeView::assemble_rename),
            capabilities: Some(|caps| {
                caps.add_collection_nav(&TREE_COLLECTION_NAV);
                caps.add_inline_edit_key(TreeView::end_focused_rename);
                caps.add_hierarchy_key(&TREE_HIERARCHY_KEYS);
                caps.add_virtual_a11y(apply_tree_virtual_a11y_action);
            }),
            pointer: Some(&TREE_POINTER),
            control: Some(&crate::view::controls::control_fields::TreeView),
            ..nana_ui_runtime::scene_contract::TypeBehavior::NONE
        };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn reconcile(&mut self, mut next: Self) {
        // a gesture, a rename and the keyboard row are the tree's own; once
        // the application moves its current row, the keyboard follows it
        if next.selection.current() == self.selection.current() {
            next.cursor = self.cursor.take();
        }
        next.gesture = self.gesture.take();
        next.drop = self.drop.take();
        next.renaming = self.renaming.take();
        next.rename_text = std::mem::take(&mut self.rename_text);
        *self = next;
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element { tag: "tree".into() }
    }

    fn wants_metrics_reproject() -> bool {
        true
    }

    fn wants_recipe_reproject() -> bool {
        true
    }

    fn recipe_dependency_mask() -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::RECIPE_TREE_VIEW
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let rows = self.visible_rows();
        let row_count = rows.len();
        let visual = TreeViewVisual {
            rows: rows.into(),
            size: self.size,
            columns: self.columns.iter().map(|column| column.icon).collect(),
            column_labels: self
                .columns
                .iter()
                .map(|column| Arc::clone(&column.label))
                .collect(),
            drop: self.drop.clone(),
            active: self.active_id().cloned(),
            paint_window: world
                .widget_visual_as::<TreeViewVisual>(id)
                .and_then(|visual| visual.paint_window),
        };
        if world.widget_visual_as::<TreeViewVisual>(id) != Some(&visual) {
            mutations.set_widget_visual(id, Some(visual));
        }
        let mut style = self.style.clone();
        let layout = Arc::make_mut(&mut style.layout);
        if layout.width.is_none() {
            layout.width = Some(LengthSpec::Fill);
        }
        // the rename input is placed over its row
        if layout.position == PositionSpec::Static {
            layout.position = PositionSpec::Relative;
        }
        // Boxes are border-box, so declared padding has to be added on top of
        // the row stack; otherwise it eats the last row. A caller that sets its
        // own height (a tree inside a fixed viewport) keeps it.
        let padding = layout.resolved_padding();
        let content = self.intrinsic_height_for(row_count, world.node_theme(id).metrics())
            + padding.top
            + padding.bottom;
        if layout.height.is_none() {
            layout.height = Some(LengthSpec::Px(content));
        }
        if layout.min_height.is_none() {
            layout.min_height = Some(LengthSpec::Px(content));
        }
        project_common(
            id,
            world,
            mutations,
            &style,
            InteractionState {
                pointer_events: true,
                focusable: true,
            },
            AccessibilityState {
                role: AccessibilityRole::Tree,
                label: self.label.clone(),
                disabled: false,
                multiselectable: self.selection.mode() == nana_ui_core::SelectionMode::Multiple,
                ..AccessibilityState::default()
            },
        );
    }
}

// A tree's depth is its data's (a file system, a JSON document), so none of
// these walks recurses by it: the read-only ones go through
// `tree_preorder`, the others keep their open levels on the heap.

fn collect_rows(
    nodes: &[TreeNode<Arc<str>>],
    selection: &SelectionState<Arc<str>>,
    depth: u8,
    rows: &mut Vec<TreeRowData>,
) {
    for step in tree_preorder(nodes, |node| node.branch && node.expanded) {
        let node = step.node;
        rows.push(TreeRowData {
            id: Arc::clone(&node.id),
            label: Arc::from(node.label.as_str()),
            icon: node.icon,
            depth: depth.saturating_add(u8::try_from(step.depth).unwrap_or(u8::MAX)),
            branch: node.branch,
            expanded: node.expanded,
            selected: selection.is_selected(&node.id),
            disabled: node.disabled,
            toggles: node.toggles.clone(),
            hidden_toggles: node.hidden_toggles,
        });
    }
}

/// Every node, collapsed ones' children too.
fn every_node(nodes: &[TreeNode<Arc<str>>]) -> impl Iterator<Item = &TreeNode<Arc<str>>> {
    tree_preorder(nodes, |_| true).map(|step| step.node)
}

fn find_node<'a>(nodes: &'a [TreeNode<Arc<str>>], id: &Arc<str>) -> Option<&'a TreeNode<Arc<str>>> {
    every_node(nodes).find(|node| &node.id == id)
}

fn find_node_mut<'a>(
    nodes: &'a mut [TreeNode<Arc<str>>],
    id: &Arc<str>,
) -> Option<&'a mut TreeNode<Arc<str>>> {
    let mut open = vec![nodes.iter_mut()];
    while let Some(level) = open.last_mut() {
        let Some(node) = level.next() else {
            open.pop();
            continue;
        };
        if &node.id == id {
            return Some(node);
        }
        open.push(node.children.iter_mut());
    }
    None
}

/// `inner` is `outer` or one of its descendants.
fn is_within(nodes: &[TreeNode<Arc<str>>], outer: &Arc<str>, inner: &Arc<str>) -> bool {
    find_node(nodes, outer)
        .is_some_and(|node| &node.id == inner || find_node(&node.children, inner).is_some())
}

fn toggle_node(nodes: &mut [TreeNode<Arc<str>>], id: &Arc<str>) -> bool {
    match find_node_mut(nodes, id) {
        Some(node) if node.branch => {
            node.expanded = !node.expanded;
            true
        }
        _ => false,
    }
}

/// The drop mark paints over every row primitive: a fixed slot past their
/// layers (see [`nana_ui_runtime::scene_contract::SLOT_NAMESPACE_LAYERS`]).
const TREE_DROP_MARK_SLOT: u64 = u32::MAX as u64;

/// Resolved flattened rows and drop mark for a mounted [`TreeView`].
#[derive(Debug, Clone, PartialEq)]
pub struct TreeViewLayout {
    pub rows: Vec<TreeRowGeometry>,
    pub drop: Option<TreeDropMark>,
}

/// Widget visual projected by [`TreeView`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeViewVisual {
    pub rows: Arc<[TreeRowData]>,
    pub size: ControlSize,
    /// The toggle columns' icons.
    pub columns: Arc<[Icon]>,
    /// The toggle columns' names: what assistive technology calls each button.
    pub column_labels: Arc<[Arc<str>]>,
    pub drop: Option<TreeDropIntent>,
    /// The active row: the one assistive technology is on while the tree has focus.
    pub active: Option<Arc<str>>,
    /// Visible-row window `[start, end)` to paint when inside a `ScrollView`.
    pub paint_window: Option<(usize, usize)>,
}

impl WidgetVisual for TreeViewVisual {
    fn replaced_by(
        &self,
        world: &mut nana_ui_runtime::UiWorld,
        id: nana_ui_runtime::StableNodeId,
        next: Option<&nana_ui_runtime::scene_contract::WidgetVisualHandle>,
    ) -> nana_ui_runtime::scene_contract::VisualReplace {
        let _ = (world, id);
        // Rows and their toggles are virtual accessibility children: they
        // follow the visible rows, the active row and the column labels.
        let changed = next
            .and_then(|next| next.downcast_ref::<Self>())
            .is_none_or(|next| {
                self.rows != next.rows
                    || self.active != next.active
                    || self.column_labels != next.column_labels
            });
        nana_ui_runtime::scene_contract::VisualReplace {
            accessibility: changed,
            ..nana_ui_runtime::scene_contract::VisualReplace::NONE
        }
    }

    fn introduced(
        &self,
        world: &mut nana_ui_runtime::UiWorld,
        id: nana_ui_runtime::StableNodeId,
    ) -> nana_ui_runtime::scene_contract::VisualReplace {
        let _ = (world, id);
        nana_ui_runtime::scene_contract::VisualReplace {
            accessibility: true,
            ..nana_ui_runtime::scene_contract::VisualReplace::NONE
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn dyn_eq(&self, other: &dyn std::any::Any) -> bool {
        other.downcast_ref::<Self>() == Some(self)
    }

    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::COLOR_ANY
            .union(nana_ui_core::ThemeDependencyMask::METRICS)
            .union(nana_ui_core::ThemeDependencyMask::TYPOGRAPHY_ANY)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_TREE_VIEW)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_SHAPE)
    }

    fn role(&self) -> nana_ui_runtime::scene_contract::VisualRole {
        nana_ui_runtime::scene_contract::VisualRole::VIRTUAL_NODES
    }

    fn extend_virtual_accessibility_children(
        &self,
        id: StableNodeId,
        children: &mut Vec<StableNodeId>,
    ) {
        children.extend(
            (0..self.rows.len())
                .map_while(|index| u16::try_from(index + 1).ok())
                .filter_map(|slot| nana_ui_runtime::scene_contract::virtual_tree_item_id(id, slot)),
        );
    }

    fn project_virtual_accessibility(
        &self,
        world: &UiWorld,
        tree: &mut nana_ui_runtime::AccessibilityNode,
        pages: &mut Vec<LayoutBox>,
        to_viewport: &mut dyn FnMut(LayoutBox) -> Option<LayoutBox>,
    ) -> Vec<nana_ui_runtime::AccessibilityNode> {
        let rows = &self.rows;
        let active = &self.active;
        let column_labels = &self.column_labels;
        let geometry = TreeView::layout(world, tree.id)
            .map(|layout| layout.rows)
            .unwrap_or_default();
        let count = rows.len().max(1) as f32;
        let whole = nana_ui_runtime::__framework::world_component_layout_box(world, tree.id)
            .unwrap_or(tree.bounds);
        let mut nodes = Vec::with_capacity(rows.len() * (1 + column_labels.len()));
        for (index, row) in rows.iter().enumerate() {
            let Ok(slot) = u16::try_from(index + 1) else {
                break;
            };
            let Some(id) = nana_ui_runtime::scene_contract::virtual_tree_item_id(tree.id, slot)
            else {
                break;
            };
            let row_geometry = geometry.get(index);
            let page = row_geometry
                .map(|row| row.bounds)
                .unwrap_or_else(|| LayoutBox {
                    x: whole.x,
                    y: whole.y + whole.height * index as f32 / count,
                    width: whole.width,
                    height: whole.height / count,
                });
            let toggles = column_labels
                .iter()
                .enumerate()
                .filter_map(|(column, label)| {
                    if nana_ui_core::tree::toggle_hidden(row.hidden_toggles, column) {
                        return None;
                    }
                    let toggle = nana_ui_runtime::scene_contract::virtual_tree_toggle_id(
                        tree.id, slot, column,
                    )?;
                    let icon = row_geometry
                        .and_then(|row| row.toggles.get(column))
                        .map(|(_, icon, _)| *icon)
                        .unwrap_or_else(|| {
                            let side = page.height.min(page.width);
                            let from_end = (column_labels.len() - column) as f32;
                            LayoutBox {
                                x: page.x + page.width - side * from_end,
                                y: page.y,
                                width: side,
                                height: side,
                            }
                        });
                    Some((toggle, column, label, icon))
                })
                .collect::<Vec<_>>();
            let bounds = to_viewport(page).unwrap_or(page);
            pages.push(page);
            nodes.push(nana_ui_runtime::AccessibilityNode {
                id,
                parent: Some(tree.id),
                children: toggles.iter().map(|(toggle, ..)| *toggle).collect(),
                role: nana_ui_runtime::AccessibilityRole::TreeItem,
                secure: false,
                label: Some(Arc::clone(&row.label)),
                value: None,
                description: None,
                role_description: None,
                disabled: row.disabled,
                display_only: false,
                inert: tree.inert,
                checked: None,
                mixed: false,
                orientation: None,
                selected: Some(row.selected),
                level: Some(u32::from(row.depth) + 1),
                expanded: row.branch.then_some(row.expanded),
                active_descendant: None,
                position_in_set: None,
                set_size: None,
                multiselectable: false,
                has_popup: false,
                multiline: false,
                editable: false,
                selection: None,
                modal: false,
                busy: false,
                invalid: false,
                live: None,
                numeric_minimum: None,
                numeric_maximum: None,
                numeric_step: None,
                numeric_value: None,
                scroll_x: None,
                scroll_y: None,
                focused: tree.focused && active.as_ref() == Some(&row.id),
                bounds,
                transform: None,
                scroll: [0.0, 0.0],
                clip: tree.clip,
                writing: tree.writing,
            });
            nodes.extend(toggles.into_iter().map(|(toggle, column, label, icon)| {
                pages.push(icon);
                let icon = to_viewport(icon).unwrap_or(icon);
                nana_ui_runtime::AccessibilityNode {
                    id: toggle,
                    parent: Some(id),
                    children: Vec::new(),
                    role: nana_ui_runtime::AccessibilityRole::Checkbox,
                    secure: false,
                    label: (!label.is_empty()).then(|| Arc::clone(label)),
                    value: None,
                    description: None,
                    role_description: None,
                    disabled: row.disabled,
                    display_only: false,
                    inert: tree.inert,
                    checked: Some(row.toggles.get(column).copied().unwrap_or(false)),
                    mixed: false,
                    orientation: None,
                    selected: None,
                    level: None,
                    expanded: None,
                    active_descendant: None,
                    position_in_set: None,
                    set_size: None,
                    multiselectable: false,
                    has_popup: false,
                    multiline: false,
                    editable: false,
                    selection: None,
                    modal: false,
                    busy: false,
                    invalid: false,
                    live: None,
                    numeric_minimum: None,
                    numeric_maximum: None,
                    numeric_step: None,
                    numeric_value: None,
                    scroll_x: None,
                    scroll_y: None,
                    focused: false,
                    bounds: icon,
                    transform: None,
                    scroll: [0.0, 0.0],
                    clip: tree.clip,
                    writing: tree.writing,
                }
            }));
        }
        nodes
    }

    fn paint(&self, ctx: &WidgetPaintCtx<'_>) -> WidgetPaintOutput {
        let tree_recipe = ctx.theme.recipes().tree_view();
        let range = match self.paint_window {
            Some((start, end)) => start.min(self.rows.len())..end.min(self.rows.len()),
            None => 0..self.rows.len(),
        };
        let rows = tree_view_geometry_range(
            ctx.bounds,
            &self.rows,
            range,
            self.size,
            &self.columns,
            &ctx.style_model.palette,
            ctx.style_model.metrics,
            ctx.theme,
        );
        let drop_mark = self.drop.as_ref().and_then(|intent| {
            tree_drop_mark(
                ctx.bounds,
                &self.rows,
                intent,
                self.size,
                &ctx.style_model.palette,
                ctx.style_model.metrics,
                ctx.theme,
            )
        });
        let mut out = WidgetPaintOutput {
            ..WidgetPaintOutput::new()
        };
        // Each kind of row primitive has a namespace of its own, indexed by
        // row: a fixed base plus the row index lets one kind run into the
        // next once there are more rows than the gap between the bases.
        // Toggles take one slot per column of every row.
        let toggle_stride = self.columns.len().max(1);
        for (row_index, row) in rows {
            for (column, (icon, icon_bounds, color)) in row.toggles.iter().enumerate() {
                // a column this row has no toggle in
                if icon_bounds.width <= 0.0 {
                    continue;
                }
                out.push(
                    nana_ui_runtime::scene_contract::widget_collection_slot(
                        nana_ui_runtime::scene_contract::TREE_TOGGLES_NS,
                        row_index
                            .saturating_mul(toggle_stride)
                            .saturating_add(column),
                    ),
                    WidgetPaintOp::Icon(WidgetIcon {
                        bounds: *icon_bounds,
                        glyph: WidgetGlyph::Icon(*icon),
                        color: Some((*color).into()),
                        align_to_adjacent_text: false,
                    }),
                );
            }
            if let Some(background) = row.background {
                out.push(
                    nana_ui_runtime::scene_contract::widget_collection_slot(
                        nana_ui_runtime::scene_contract::TREE_ROW_BACKGROUNDS_NS,
                        row_index,
                    ),
                    WidgetPaintOp::Quad(WidgetQuad {
                        rect: row.bounds,
                        fill: Some(background.into()),
                        corner_radius: [ctx.chrome_radii.tree_row; 4],
                        ..WidgetQuad::default()
                    }),
                );
            }
            if let Some(disclosure) = row.disclosure {
                let region = ComponentTextRegion {
                    bounds: disclosure,
                    content: TextValue::from(if row.expanded { "▾" } else { "▸" }),
                    color: row.label.color,
                    font_size: row.label.font_size,
                    font_weight: None,
                };
                out.push(
                    nana_ui_runtime::scene_contract::widget_collection_slot(
                        nana_ui_runtime::scene_contract::TREE_DISCLOSURES_NS,
                        row_index,
                    ),
                    WidgetPaintOp::Text(
                        nana_ui_runtime::__framework::widget_visual::widget_text_region(
                            &region,
                            TextHorizontalAlignment::Center,
                            false,
                        ),
                    ),
                );
            }
            if let Some((icon, icon_bounds, color)) = row.icon {
                out.push(
                    nana_ui_runtime::scene_contract::widget_collection_slot(
                        nana_ui_runtime::scene_contract::TREE_ICONS_NS,
                        row_index,
                    ),
                    WidgetPaintOp::Icon(WidgetIcon {
                        bounds: icon_bounds,
                        glyph: WidgetGlyph::Icon(icon),
                        color: Some(color.into()),
                        align_to_adjacent_text: false,
                    }),
                );
            }
            out.push(
                nana_ui_runtime::scene_contract::widget_collection_slot(
                    nana_ui_runtime::scene_contract::TREE_LABELS_NS,
                    row_index,
                ),
                WidgetPaintOp::Text(
                    nana_ui_runtime::__framework::widget_visual::widget_text_region(
                        &row.label,
                        TextHorizontalAlignment::Start,
                        true,
                    ),
                ),
            );
        }
        // where a dragged row would land: a line between rows, or the row it would go into outlined
        if let Some(mark) = drop_mark {
            out.push(
                TREE_DROP_MARK_SLOT,
                WidgetPaintOp::Quad(WidgetQuad {
                    rect: mark.bounds,
                    fill: (!mark.inside).then_some(mark.color.into()),
                    border: mark
                        .inside
                        .then_some((mark.color.into(), tree_recipe.drop_outline_width)),
                    corner_radius: [ctx.chrome_radii.tree_row; 4],
                    ..WidgetQuad::default()
                }),
            );
        }
        out
    }
}

impl TreeView {
    /// Resolves `id`'s flattened tree row and drop-indicator layout when mounted as a [`TreeView`].
    #[must_use]
    pub fn layout(world: &UiWorld, id: StableNodeId) -> Option<TreeViewLayout> {
        let visual =
            nana_ui_runtime::__framework::world_widget_visual_as::<TreeViewVisual>(world, id)?;
        let bounds = nana_ui_runtime::__framework::world_component_layout_box(world, id)?;
        let style_model = nana_ui_runtime::__framework::world_node_style_model(world, id);
        let theme = nana_ui_runtime::__framework::world_node_theme(world, id);
        Some(tree_view_geometry(
            bounds,
            &visual.rows,
            visual.size,
            &visual.columns,
            visual.drop.as_ref(),
            &style_model.palette,
            style_model.metrics,
            theme,
        ))
    }

    /// Resolves the single tree row containing `(x, y)` in O(1) without materializing every row.
    #[must_use]
    pub fn row_at(
        world: &UiWorld,
        id: StableNodeId,
        x: f32,
        y: f32,
    ) -> Option<(usize, TreeRowGeometry)> {
        let visual =
            nana_ui_runtime::__framework::world_widget_visual_as::<TreeViewVisual>(world, id)?;
        if visual.rows.is_empty() {
            return None;
        }
        let bounds = nana_ui_runtime::__framework::world_component_layout_box(world, id)?;
        if y < bounds.y || x < bounds.x || x >= bounds.x + bounds.width {
            return None;
        }
        let style_model = nana_ui_runtime::__framework::world_node_style_model(world, id);
        let metrics = style_model.metrics;
        let stride = (visual.size.height_in(metrics) + metrics.tree.row_gap).max(1.0);
        let index = ((y - bounds.y) / stride).floor() as usize;
        if index >= visual.rows.len() {
            return None;
        }
        let theme = nana_ui_runtime::__framework::world_node_theme(world, id);
        let (_, row) = tree_view_geometry_range(
            bounds,
            &visual.rows,
            index..index + 1,
            visual.size,
            &visual.columns,
            &style_model.palette,
            metrics,
            theme,
        )
        .into_iter()
        .next()?;
        row.bounds.contains(x, y).then_some((index, row))
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn tree_view_geometry(
    bounds: LayoutBox,
    rows: &[TreeRowData],
    size: ControlSize,
    columns: &[Icon],
    drop: Option<&TreeDropIntent>,
    palette: &nana_ui_core::SemanticPalette,
    metrics: nana_ui_core::ThemeMetrics,
    theme: &nana_ui_core::CompiledTheme,
) -> TreeViewLayout {
    let geometry: Vec<TreeRowGeometry> = tree_view_geometry_range(
        bounds,
        rows,
        0..rows.len(),
        size,
        columns,
        palette,
        metrics,
        theme,
    )
    .into_iter()
    .map(|(_, row)| row)
    .collect();
    let drop =
        drop.and_then(|intent| tree_drop_mark(bounds, rows, intent, size, palette, metrics, theme));
    TreeViewLayout {
        rows: geometry,
        drop,
    }
}

fn tree_drop_mark(
    bounds: LayoutBox,
    rows: &[TreeRowData],
    intent: &TreeDropIntent,
    size: ControlSize,
    palette: &nana_ui_core::SemanticPalette,
    metrics: nana_ui_core::ThemeMetrics,
    theme: &nana_ui_core::CompiledTheme,
) -> Option<TreeDropMark> {
    let index = rows.iter().position(|row| row.id == intent.target)?;
    let recipe = theme.recipes().tree_view();
    let opacity = theme.style_model().opacity;
    let color = palette
        .get_in(recipe.drop_indicator, opacity)
        .as_rgba_array();
    let row_height = size.height_in(metrics);
    let tree = metrics.tree;
    let y = bounds.y + index as f32 * (row_height + tree.row_gap);
    let row_bounds = LayoutBox {
        x: bounds.x,
        y,
        width: bounds.width,
        height: row_height,
    };
    let line = recipe.drop_line_width;
    let mark_bounds = match intent.position {
        TreeDropPosition::Before => LayoutBox {
            y: row_bounds.y - (tree.row_gap + line) / 2.0,
            height: line,
            ..row_bounds
        },
        TreeDropPosition::After => LayoutBox {
            y: row_bounds.y + row_bounds.height + (tree.row_gap - line) / 2.0,
            height: line,
            ..row_bounds
        },
        TreeDropPosition::Inside => row_bounds,
    };
    Some(TreeDropMark {
        bounds: mark_bounds,
        inside: intent.position == TreeDropPosition::Inside,
        color,
    })
}

#[allow(clippy::too_many_arguments)]
fn tree_view_geometry_range(
    bounds: LayoutBox,
    rows: &[TreeRowData],
    range: std::ops::Range<usize>,
    size: ControlSize,
    columns: &[Icon],
    palette: &nana_ui_core::SemanticPalette,
    metrics: nana_ui_core::ThemeMetrics,
    theme: &nana_ui_core::CompiledTheme,
) -> Vec<(usize, TreeRowGeometry)> {
    let recipe = theme.recipes().tree_view();
    let opacity = theme.style_model().opacity;
    let color = |role| palette.get_in(role, opacity).as_rgba_array();
    let row_height = size.height_in(metrics);
    let tree = metrics.tree;
    // the toggle columns take the row's end, one icon and one inset each
    let toggles_width = columns.len() as f32 * (tree.icon + tree.inset);
    let clamped = range.start.min(rows.len())..range.end.min(rows.len());
    rows[clamped.clone()]
        .iter()
        .enumerate()
        .map(|(offset, row)| {
            let index = clamped.start + offset;
            let y = bounds.y + index as f32 * (row_height + tree.row_gap);
            let row_bounds = LayoutBox {
                x: bounds.x,
                y,
                width: bounds.width,
                height: row_height,
            };
            let indent = f32::from(row.depth) * tree.indent;
            let mut cursor = bounds.x + indent + tree.inset;
            let disclosure = row.branch.then(|| {
                let box_ = LayoutBox {
                    x: cursor,
                    y: y + (row_height - tree.disclosure) / 2.0,
                    width: tree.disclosure,
                    height: tree.disclosure,
                };
                cursor += tree.disclosure;
                box_
            });
            let icon = row.icon.map(|icon| {
                let box_ = LayoutBox {
                    x: cursor,
                    y: y + (row_height - tree.icon) / 2.0,
                    width: tree.icon,
                    height: tree.icon,
                };
                cursor += tree.icon + tree.inset;
                (
                    icon,
                    box_,
                    color(if row.disabled {
                        recipe.disabled_icon
                    } else {
                        recipe.icon
                    }),
                )
            });
            let toggles_x = bounds.x + bounds.width - toggles_width;
            let toggles = columns
                .iter()
                .enumerate()
                .map(|(column, icon)| {
                    let on = row.toggles.get(column).copied().unwrap_or(false);
                    // A hidden cell keeps its column index with an empty box:
                    // nothing is drawn or hit there.
                    let side = if nana_ui_core::tree::toggle_hidden(row.hidden_toggles, column) {
                        0.0
                    } else {
                        tree.icon
                    };
                    (
                        *icon,
                        LayoutBox {
                            x: toggles_x + column as f32 * (tree.icon + tree.inset),
                            y: y + (row_height - tree.icon) / 2.0,
                            width: side,
                            height: side,
                        },
                        color(if on {
                            recipe.toggle_on
                        } else {
                            recipe.toggle_off
                        }),
                    )
                })
                .collect();
            (
                index,
                TreeRowGeometry {
                    id: Arc::clone(&row.id),
                    bounds: row_bounds,
                    disclosure,
                    icon,
                    label: ComponentTextRegion {
                        bounds: LayoutBox {
                            x: cursor,
                            y,
                            width: (bounds.x + bounds.width - toggles_width - cursor - tree.inset)
                                .max(0.0),
                            height: row_height,
                        },
                        content: Arc::clone(&row.label).into(),
                        color: Some(
                            color(if row.disabled {
                                recipe.disabled_foreground
                            } else {
                                recipe.foreground
                            })
                            .into(),
                        ),
                        font_size: size.text_size(),
                        font_weight: row.selected.then_some(recipe.selected_weight),
                    },
                    selected: row.selected,
                    disabled: row.disabled,
                    expanded: row.expanded,
                    background: row.selected.then(|| color(recipe.selected_background)),
                    toggles,
                },
            )
        })
        .collect()
}

/// The toggle cell column at `x` within `row`: the row's full height around each icon.
pub(crate) fn tree_row_toggle_at(row: &TreeRowGeometry, x: f32) -> Option<usize> {
    row.toggles.iter().position(|(_, icon, _)| {
        let reach = (row.bounds.height - icon.height).max(0.0) / 2.0;
        icon.width > 0.0 && x >= icon.x - reach && x < icon.x + icon.width + reach
    })
}

/// The router reaches this picker's keyboard only once one exists.
static TREE_COLLECTION_NAV: nana_ui_runtime::__framework::hooks::CollectionNavOps =
    nana_ui_runtime::__framework::hooks::CollectionNavOps {
        rank: 0,
        fallback_on_plain_navigation: false,
        navigate: None,
        selection_key: Some(TreeView::focused_key),
    };

static TREE_HIERARCHY_KEYS: nana_ui_runtime::__framework::hooks::HierarchyKeyOps =
    nana_ui_runtime::__framework::hooks::HierarchyKeyOps {
        f2_action: Some(TreeView::focused_key),
        navigate: Some(TreeView::navigate_focused),
    };

fn apply_tree_virtual_a11y_action(
    cx: &mut AppContext,
    document: DocumentId,
    target: StableNodeId,
    action: &nana_ui_runtime::AccessibilityAction,
) -> Result<bool, FrameworkError> {
    if let Some((tree, slot)) = nana_ui_runtime::scene_contract::decode_virtual_tree_item(target) {
        if cx.world().document_of(tree) != Some(document) || cx.world().is_inert(tree) {
            return Ok(false);
        }
        return TreeView::apply_item_action(cx, document, tree, slot, action);
    }
    if let Some((tree, slot, column)) =
        nana_ui_runtime::scene_contract::decode_virtual_tree_toggle(target)
    {
        if cx.world().document_of(tree) != Some(document) || cx.world().is_inert(tree) {
            return Ok(false);
        }
        return TreeView::apply_toggle_action(cx, tree, slot, column, action);
    }
    Ok(false)
}

const TREE_POINTER: NodePointerHooks<TreeView> = NodePointerHooks {
    moved: tree_moved,
    left: |cx, tree| {
        // a cancelled press: nothing lands
        cx.update_component(tree, |tree, _| {
            tree.gesture = None;
            tree.drop = None;
        })
    },
    pressed: tree_pressed,
    released: tree_released,
    wheel: |_, _, _| Ok(false),
};

/// Pointer coordinates converted from tree-local px into document layout px.
fn tree_pointer_pos(
    cx: &AppContext,
    tree: Entity<TreeView>,
    pointer: &NodePointer,
) -> Option<(f32, f32)> {
    let origin =
        nana_ui_runtime::__framework::world_component_layout_box(cx.world(), tree.stable_id())?;
    Some((pointer.x + origin.x, pointer.y + origin.y))
}

fn tree_pressed(
    cx: &mut AppContext,
    tree: Entity<TreeView>,
    pointer: NodePointer,
) -> Result<bool, FrameworkError> {
    if pointer.button != 0 {
        return Ok(false);
    }
    let Some((x, y)) = tree_pointer_pos(cx, tree, &pointer) else {
        return Ok(false);
    };
    let Some((_, row)) = TreeView::row_at(cx.world(), tree.stable_id(), x, y) else {
        return Ok(false);
    };
    if row
        .disclosure
        .is_some_and(|disclosure| disclosure.contains(x, y))
    {
        let id = Arc::clone(&row.id);
        cx.update_component(tree, |tree, view| {
            apply_tree_event(tree, view, TreeViewEvent::Toggle(id))
        })?;
        return Ok(true);
    }
    if let Some(column) = tree_row_toggle_at(&row, x) {
        let id = Arc::clone(&row.id);
        cx.update_component(tree, |tree, view| {
            let on = flip_toggle(tree, view, &id, column);
            tree.gesture = Some(TreeGesture::Swipe {
                column,
                on,
                touched: vec![id],
            });
        })?;
        return Ok(true);
    }
    if row.disabled {
        return Ok(true);
    }
    let id = Arc::clone(&row.id);
    let rename = pointer.click_count >= 2;
    let modifiers = crate::selection_modifiers(pointer.modifiers);
    cx.update_component(tree, |tree, view| {
        // A plain press on a row of a several-row selection may start a
        // drag of all of them: it selects that row alone on release.
        let select_on_release = modifiers == SelectionModifiers::NONE
            && tree.reorderable
            && tree.selection.len() > 1
            && tree.selection.is_selected(&id);
        tree.cursor = Some(Arc::clone(&id));
        if !select_on_release {
            view.emit(TreeSelectionRequested {
                id: Arc::clone(&id),
                gesture: SelectionGesture::Press(modifiers),
            });
        }
        tree.gesture = Some(TreeGesture::Press {
            row: Arc::clone(&id),
            origin: (x, y),
            select_on_release,
            dragging: false,
        });
    })?;
    if rename && cx.read(tree, |tree| tree.renamable)? {
        cx.update_component(tree, |tree, _| tree.gesture = None)?;
        TreeView::begin_rename_focus(cx, tree, &id, false)?;
    }
    Ok(true)
}

fn tree_moved(
    cx: &mut AppContext,
    tree: Entity<TreeView>,
    pointer: NodePointer,
) -> Result<bool, FrameworkError> {
    if !pointer.captured {
        return Ok(false);
    }
    let Some((x, y)) = tree_pointer_pos(cx, tree, &pointer) else {
        return Ok(true);
    };
    let over = TreeView::row_at(cx.world(), tree.stable_id(), x, y);
    cx.update_component(tree, |tree, view| match tree.gesture.clone() {
        Some(TreeGesture::Swipe {
            column,
            on,
            mut touched,
        }) => {
            if let Some((_, ref target)) = over
                && !touched.contains(&target.id)
            {
                let id = Arc::clone(&target.id);
                if let Some(event) = set_toggle(tree, &id, column, on) {
                    view.emit(event);
                }
                touched.push(id);
                tree.gesture = Some(TreeGesture::Swipe {
                    column,
                    on,
                    touched,
                });
            }
        }
        Some(TreeGesture::Press {
            row,
            origin,
            select_on_release,
            dragging,
        }) => {
            if !tree.reorderable {
                return;
            }
            let moved = (x - origin.0).abs().max((y - origin.1).abs()) >= DRAG_SLOP;
            if !dragging && !moved {
                return;
            }
            tree.gesture = Some(TreeGesture::Press {
                row: Arc::clone(&row),
                origin,
                select_on_release,
                dragging: true,
            });
            let dragged = dragged_rows(tree, &row);
            tree.drop = over.as_ref().and_then(|(_, target)| {
                if target.disabled
                    || dragged
                        .iter()
                        .any(|dragged| is_within(&tree.nodes, dragged, &target.id))
                {
                    return None;
                }
                let fraction = (y - target.bounds.y) / target.bounds.height.max(1.0);
                let position = if fraction < 0.25 {
                    TreeDropPosition::Before
                } else if fraction > 0.75 {
                    TreeDropPosition::After
                } else {
                    TreeDropPosition::Inside
                };
                Some(TreeDropIntent {
                    target: Arc::clone(&target.id),
                    position,
                })
            });
        }
        None => {}
    })?;
    Ok(true)
}

fn tree_released(
    cx: &mut AppContext,
    tree: Entity<TreeView>,
    pointer: NodePointer,
) -> Result<bool, FrameworkError> {
    // Let go outside the tree: where, in window coordinates.
    let outside = tree_pointer_pos(cx, tree, &pointer).and_then(|(x, y)| {
        let bounds =
            nana_ui_runtime::__framework::world_component_layout_box(cx.world(), tree.stable_id())?;
        if bounds.contains(x, y) {
            return None;
        }
        cx.world().layout_pointer_position(tree.stable_id(), x, y)
    });
    cx.update_component(tree, |tree, view| {
        let gesture = tree.gesture.take();
        let drop = tree.drop.take();
        let Some(TreeGesture::Press {
            row,
            select_on_release,
            dragging,
            ..
        }) = gesture
        else {
            return;
        };
        if dragging {
            if let Some(intent) = drop {
                view.emit(TreeDropRequested {
                    rows: dragged_rows(tree, &row),
                    intent,
                });
            } else if let Some((x, y)) = outside {
                view.emit(TreeDragReleased {
                    rows: dragged_rows(tree, &row),
                    x,
                    y,
                });
            }
        } else if select_on_release {
            select_alone(tree, view, &row);
        }
    })?;
    Ok(true)
}

/// Apply `event` and report it when it changed the tree: a disclosure
/// press, a step of the arrow keys.
pub(crate) fn apply_tree_event(
    tree: &mut TreeView,
    view: &mut nana_ui_runtime::ViewContext<'_, TreeView>,
    event: TreeViewEvent<Arc<str>>,
) -> bool {
    if tree.apply_event(event.clone()) {
        view.emit(event);
        true
    } else {
        false
    }
}

/// Ask for `gesture` on `id`, the keyboard moving there too.
pub(crate) fn request_tree_selection(
    tree: &mut TreeView,
    view: &mut nana_ui_runtime::ViewContext<'_, TreeView>,
    id: &Arc<str>,
    gesture: SelectionGesture,
) {
    tree.cursor = Some(Arc::clone(id));
    view.emit(TreeSelectionRequested {
        id: Arc::clone(id),
        gesture,
    });
}

/// Ask for `id` alone, as a plain click does.
fn select_alone(
    tree: &mut TreeView,
    view: &mut nana_ui_runtime::ViewContext<'_, TreeView>,
    id: &Arc<str>,
) {
    request_tree_selection(
        tree,
        view,
        id,
        SelectionGesture::Press(SelectionModifiers::NONE),
    );
}

/// Step the keyboard by `navigation` and ask for the selection to follow
/// with `modifiers`; a branch it opens or closes is reported as before.
pub(crate) fn navigate_tree(
    tree: &mut TreeView,
    view: &mut nana_ui_runtime::ViewContext<'_, TreeView>,
    navigation: TreeNavigation,
    modifiers: SelectionModifiers,
) -> bool {
    match tree.navigate(navigation) {
        Some(TreeViewEvent::Select(id)) => {
            view.emit(TreeSelectionRequested {
                id,
                gesture: SelectionGesture::Move(modifiers),
            });
            true
        }
        Some(event @ TreeViewEvent::Toggle(_)) => {
            view.emit(event);
            true
        }
        None => false,
    }
}

/// What a drag from `row` carries: the selection, in tree order, when `row`
/// is in it.
fn dragged_rows(tree: &TreeView, row: &Arc<str>) -> Vec<Arc<str>> {
    if tree.selection.is_selected(row) {
        tree.selection.selected_in(&TreeOrder::all(&tree.nodes))
    } else {
        vec![Arc::clone(row)]
    }
}

/// Flip `id`'s toggle in `column`, as a press on it does, and report it;
/// the value it was set to.
fn flip_toggle(
    tree: &mut TreeView,
    view: &mut nana_ui_runtime::ViewContext<'_, TreeView>,
    id: &Arc<str>,
    column: usize,
) -> bool {
    let on = !find_node(&tree.nodes, id)
        .and_then(|node| node.toggles.get(column).copied())
        .unwrap_or(false);
    if let Some(event) = set_toggle(tree, id, column, on) {
        view.emit(event);
    }
    on
}

/// Set a row's toggle; the event when it changed.
fn set_toggle(
    tree: &mut TreeView,
    id: &Arc<str>,
    column: usize,
    on: bool,
) -> Option<TreeToggleChanged> {
    let node = find_node_mut(&mut tree.nodes, id)?;
    // a drag across the column passes over rows without one
    if node.toggle_hidden(column) {
        return None;
    }
    if node.toggles.len() <= column {
        node.toggles.resize(column + 1, false);
    }
    if node.toggles[column] == on {
        return None;
    }
    node.toggles[column] = on;
    Some(TreeToggleChanged {
        id: Arc::clone(id),
        column,
        on,
    })
}

fn virtual_tree_row(world: &UiWorld, tree: StableNodeId, slot: u16) -> Option<TreeRowData> {
    let index = usize::from(slot).checked_sub(1)?;
    world
        .widget_visual_as::<TreeViewVisual>(tree)
        .and_then(|visual| visual.rows.get(index).cloned())
}

fn virtual_tree_toggle_row(
    world: &UiWorld,
    tree: StableNodeId,
    slot: u16,
    column: usize,
) -> Option<TreeRowData> {
    let index = usize::from(slot).checked_sub(1)?;
    world
        .widget_visual_as::<TreeViewVisual>(tree)
        .filter(|visual| column < visual.columns.len())
        .and_then(|visual| visual.rows.get(index).cloned())
}

impl TreeView {
    pub fn activate_at(
        cx: &mut AppContext,
        entity: Entity<TreeView>,
        x: f32,
        y: f32,
    ) -> Result<bool, FrameworkError> {
        let Some((_, row)) = Self::row_at(cx.world(), entity.stable_id(), x, y) else {
            return Ok(false);
        };
        if row
            .disclosure
            .is_some_and(|disclosure| disclosure.contains(x, y))
        {
            let id = Arc::clone(&row.id);
            return cx.update_component(entity, |tree, cx| {
                apply_tree_event(tree, cx, TreeViewEvent::Toggle(id))
            });
        }
        if row.disabled {
            return Ok(false);
        }
        let id = Arc::clone(&row.id);
        cx.update_component(entity, |tree, cx| {
            request_tree_selection(
                tree,
                cx,
                &id,
                SelectionGesture::Press(SelectionModifiers::NONE),
            );
            true
        })
    }

    pub fn navigate_focused(
        cx: &mut AppContext,
        document: DocumentId,
        navigation: TreeNavigation,
    ) -> Result<bool, FrameworkError> {
        let Some(target) = cx.world().focused(document) else {
            return Ok(false);
        };
        if !nana_ui_runtime::__framework::cx_view_is::<TreeView>(cx, target) {
            return Ok(false);
        }
        cx.update_component(Entity::<TreeView>::from_stable_id(target), |tree, cx| {
            navigate_tree(tree, cx, navigation, SelectionModifiers::NONE)
        })
    }

    pub(crate) fn apply_item_action(
        cx: &mut AppContext,
        document: DocumentId,
        tree: StableNodeId,
        slot: u16,
        action: &nana_ui_runtime::AccessibilityAction,
    ) -> Result<bool, FrameworkError> {
        let Some(entity) = cx.view_entity::<TreeView>(tree) else {
            return Ok(false);
        };
        let Some(row) = virtual_tree_row(cx.world(), tree, slot) else {
            return Ok(false);
        };
        if row.disabled {
            return Ok(false);
        }
        let id = row.id;
        match action {
            nana_ui_runtime::AccessibilityAction::Click => {
                cx.focus_node(document, tree)?;
                cx.update_component(entity, |tree, view| select_alone(tree, view, &id))?;
                Ok(true)
            }
            nana_ui_runtime::AccessibilityAction::Focus => {
                let focused = cx.focus_node(document, tree)?;
                let moved = cx.update_component(entity, |tree, view| {
                    if tree.active_id() == Some(&id) {
                        return false;
                    }
                    request_tree_selection(
                        tree,
                        view,
                        &id,
                        SelectionGesture::Move(SelectionModifiers::NONE),
                    );
                    true
                })?;
                Ok(focused || moved)
            }
            nana_ui_runtime::AccessibilityAction::Expand
            | nana_ui_runtime::AccessibilityAction::Collapse => {
                let expand = matches!(action, nana_ui_runtime::AccessibilityAction::Expand);
                if !row.branch || row.expanded == expand {
                    return Ok(false);
                }
                cx.update_component(entity, |tree, view| {
                    apply_tree_event(tree, view, TreeViewEvent::Toggle(id))
                })
            }
            _ => Ok(false),
        }
    }

    pub(crate) fn apply_toggle_action(
        cx: &mut AppContext,
        tree: StableNodeId,
        slot: u16,
        column: usize,
        action: &nana_ui_runtime::AccessibilityAction,
    ) -> Result<bool, FrameworkError> {
        if !matches!(action, nana_ui_runtime::AccessibilityAction::Click) {
            return Ok(false);
        }
        let Some(entity) = cx.view_entity::<TreeView>(tree) else {
            return Ok(false);
        };
        let Some(row) = virtual_tree_toggle_row(cx.world(), tree, slot, column) else {
            return Ok(false);
        };
        if row.disabled {
            return Ok(false);
        }
        cx.update_component(entity, |tree, view| {
            if column >= tree.columns.len() || find_node(&tree.nodes, &row.id).is_none() {
                return false;
            }
            flip_toggle(tree, view, &row.id, column);
            true
        })
    }

    pub fn begin_rename(
        cx: &mut AppContext,
        tree: Entity<TreeView>,
        id: &Arc<str>,
    ) -> Result<bool, FrameworkError> {
        Self::begin_rename_focus(cx, tree, id, true)
    }

    fn begin_rename_focus(
        cx: &mut AppContext,
        tree: Entity<TreeView>,
        id: &Arc<str>,
        reveal: bool,
    ) -> Result<bool, FrameworkError> {
        let document =
            nana_ui_runtime::__framework::world_document_of(cx.world(), tree.stable_id())
                .ok_or(FrameworkError::MissingView(tree.stable_id()))?;
        let started = cx.update_component(tree, |tree, _| {
            if !tree.renamable || find_node(&tree.nodes, id).is_none_or(|node| node.disabled) {
                return false;
            }
            tree.renaming = Some(Arc::clone(id));
            tree.rename_text = find_node(&tree.nodes, id)
                .map(|node| node.label.clone())
                .unwrap_or_default();
            true
        })?;
        let Some(input) = nana_ui_runtime::__framework::cx_assembled_slot::<TreeRenameInput>(
            cx,
            tree.stable_id(),
        )
        .map(|input| input.0)
        .filter(|_| started) else {
            return Ok(false);
        };
        if reveal {
            cx.focus_node(document, input)?;
        } else {
            cx.focus_node_in_place(document, input)?;
        }
        cx.select_all_focused_text(document)?;
        Ok(true)
    }

    pub fn end_rename(
        cx: &mut AppContext,
        tree: Entity<TreeView>,
        commit: bool,
    ) -> Result<bool, FrameworkError> {
        let Some((id, input)) = cx.read(tree, |tree| tree.renaming.clone())?.zip(
            nana_ui_runtime::__framework::cx_assembled_slot::<TreeRenameInput>(
                cx,
                tree.stable_id(),
            )
            .map(|input| input.0),
        ) else {
            return Ok(false);
        };
        let text = cx.read(Entity::<TextInput>::from_stable_id(input), |input| {
            input.state.value.as_str().to_owned()
        })?;
        let document =
            nana_ui_runtime::__framework::world_document_of(cx.world(), tree.stable_id())
                .ok_or(FrameworkError::MissingView(tree.stable_id()))?;
        let focused = cx.world().focused(document) == Some(input);
        cx.update_component(tree, |tree, view| {
            tree.renaming = None;
            if commit {
                view.emit(TreeRenameRequested { id, text });
            }
        })?;
        if focused {
            cx.focus_node_in_place(document, tree.stable_id())?;
        }
        Ok(true)
    }

    pub(crate) fn end_focused_rename(
        cx: &mut AppContext,
        document: DocumentId,
        commit: bool,
    ) -> Result<bool, FrameworkError> {
        let Some(tree) = cx
            .world()
            .focused(document)
            .and_then(|input| cx.world().parent_id(input))
            .and_then(|parent| cx.view_entity::<TreeView>(parent))
        else {
            return Ok(false);
        };
        Self::end_rename(cx, tree, commit)
    }

    pub(crate) fn focused_key(
        cx: &mut AppContext,
        document: DocumentId,
        key: &str,
        modifiers: SelectionModifiers,
    ) -> Result<bool, FrameworkError> {
        let Some(tree) = cx
            .world()
            .focused(document)
            .and_then(|id| cx.view_entity::<TreeView>(id))
        else {
            return Ok(false);
        };
        if key == "F2" && modifiers == SelectionModifiers::NONE {
            let Some(active) = cx.read(tree, |tree| tree.active_id().cloned())? else {
                return Ok(false);
            };
            return Self::begin_rename(cx, tree, &active);
        }
        let navigation = match key {
            "ArrowUp" => Some(TreeNavigation::Previous),
            "ArrowDown" => Some(TreeNavigation::Next),
            "Home" if modifiers.extend => Some(TreeNavigation::First),
            "End" if modifiers.extend => Some(TreeNavigation::Last),
            _ => None,
        };
        if let Some(navigation) = navigation {
            if modifiers == SelectionModifiers::NONE {
                return Ok(false);
            }
            return cx.update_component(tree, |tree, view| {
                navigate_tree(tree, view, navigation, modifiers)
            });
        }
        if !modifiers.toggle || modifiers.extend {
            return Ok(false);
        }
        let gesture = match key {
            " " | "Space" => SelectionGesture::Toggle,
            _ if key.eq_ignore_ascii_case("a") => SelectionGesture::SelectAll,
            _ => return Ok(false),
        };
        cx.update_component(tree, |tree, view| {
            let id = tree
                .active_id()
                .cloned()
                .or_else(|| tree.nodes.first().map(|node| Arc::clone(&node.id)));
            let Some(id) = id else {
                return false;
            };
            if gesture == SelectionGesture::Toggle
                && find_node(&tree.nodes, &id).is_none_or(|node| node.disabled)
            {
                return false;
            }
            request_tree_selection(tree, view, &id, gesture);
            true
        })
    }

    fn sync_scroll_viewport(
        cx: &mut AppContext,
        tree: Entity<TreeView>,
    ) -> Result<(), FrameworkError> {
        let mut ancestor = cx.world().parent_id(tree.stable_id());
        let mut scroll_id = None;
        while let Some(id) = ancestor {
            if cx
                .read(Entity::<ScrollView>::from_stable_id(id), |_| ())
                .is_ok()
            {
                scroll_id = Some(id);
                break;
            }
            ancestor = cx.world().parent_id(id);
        }

        let prev_host =
            nana_ui_runtime::__framework::cx_assembled_slot::<TreeScrollHost>(cx, tree.stable_id())
                .map(|host| host.0);

        let (prev_window, size, row_count) =
            match nana_ui_runtime::__framework::world_widget_visual_as::<TreeViewVisual>(
                cx.world(),
                tree.stable_id(),
            ) {
                Some(visual) => (visual.paint_window, visual.size, visual.rows.len()),
                None => cx.read(tree, |t| (None, t.size, t.visible_rows().len()))?,
            };

        if scroll_id != prev_host {
            if let Some(old) = prev_host {
                nana_ui_runtime::__framework::cx_unobserve(cx, old, tree.stable_id());
            }
            if let Some(new_id) = scroll_id {
                let scroll = Entity::<ScrollView>::from_stable_id(new_id);
                cx.observe(scroll, tree, |_, _: &ScrollChanged, cx| cx.reassemble())?;
                cx.observe(scroll, tree, |_, _: &ScrollViewportChanged, cx| {
                    cx.reassemble()
                })?;
                cx.observe(scroll, tree, |_, _: &ScrollLaidOut, cx| cx.reassemble())?;
                nana_ui_runtime::__framework::cx_notify_laid_out(cx, scroll);
                nana_ui_runtime::__framework::cx_set_assembled_slot(
                    cx,
                    tree.stable_id(),
                    TreeScrollHost(new_id),
                );
            } else {
                nana_ui_runtime::__framework::cx_take_assembled_slot::<TreeScrollHost>(
                    cx,
                    tree.stable_id(),
                );
            }
        }

        let next_window = if let Some(scroll_id) = scroll_id
            && row_count > 0
        {
            let scroll_bounds =
                nana_ui_runtime::__framework::world_component_layout_box(cx.world(), scroll_id);
            let scroll_metrics = cx.world().scroll_metrics(scroll_id);
            let viewport_h = scroll_bounds
                .and_then(|b| (b.height > 0.0).then_some(b.height))
                .or_else(|| scroll_metrics.map(|m| m.viewport_height))
                .unwrap_or(0.0);
            if viewport_h > 0.0 {
                let metrics_theme =
                    nana_ui_runtime::__framework::world_node_theme(cx.world(), tree.stable_id())
                        .metrics();
                let row_height = size.height_in(metrics_theme);
                let stride = (row_height + metrics_theme.tree.row_gap).max(1.0);
                let offset_y = cx.world().scroll_offset(scroll_id).map_or(0.0, |o| o.y);
                let min_y = scroll_metrics.map_or(0.0, |m| m.min_offset().y);
                let scroll_top = offset_y - min_y;
                let tree_box = nana_ui_runtime::__framework::world_component_layout_box(
                    cx.world(),
                    tree.stable_id(),
                );
                let start_in_scroll = match (tree_box, scroll_bounds) {
                    (Some(tb), Some(sb)) => tb.y - sb.y,
                    _ => 0.0,
                };
                let local_top = (scroll_top - start_in_scroll).max(0.0);
                let local_bottom = ((scroll_top + viewport_h) - start_in_scroll).max(local_top);
                const OVERSCAN_ROWS: usize = 8;
                let first_vis = (local_top / stride).floor().max(0.0) as usize;
                let last_vis = (local_bottom / stride).ceil().max(0.0) as usize;
                if let Some((ps, pe)) = prev_window
                    && ps <= first_vis
                    && last_vis <= pe
                    && pe <= row_count
                    && (first_vis > 0 || ps == 0)
                {
                    Some((ps, pe))
                } else {
                    let start = first_vis.saturating_sub(OVERSCAN_ROWS).min(row_count);
                    let end = last_vis.saturating_add(OVERSCAN_ROWS).min(row_count);
                    Some((start, end))
                }
            } else {
                nana_ui_runtime::__framework::cx_notify_laid_out(
                    cx,
                    Entity::<ScrollView>::from_stable_id(scroll_id),
                );
                None
            }
        } else {
            None
        };

        if next_window != prev_window
            && let Some(mut visual) = nana_ui_runtime::__framework::world_widget_visual_as::<
                TreeViewVisual,
            >(cx.world(), tree.stable_id())
            .cloned()
        {
            visual.paint_window = next_window;
            let mut mutations = MutationQueue::new();
            mutations.set_widget_visual(tree.stable_id(), Some(visual));
            nana_ui_runtime::__framework::cx_commit_mutations(cx, mutations)?;
        }
        Ok(())
    }

    pub fn assemble_rename(
        cx: &mut AppContext,
        tree: Entity<TreeView>,
    ) -> Result<bool, FrameworkError> {
        Self::sync_scroll_viewport(cx, tree)?;
        let renaming = cx.read(tree, |tree| tree.renaming.clone())?;
        let input = nana_ui_runtime::__framework::cx_assembled_slot::<TreeRenameInput>(
            cx,
            tree.stable_id(),
        )
        .map(|input| input.0)
        .filter(|input| cx.world().contains(*input));
        let Some(id) = renaming else {
            if let Some(input) = input {
                let mut mutations = MutationQueue::new();
                mutations.despawn_subtree(input);
                nana_ui_runtime::__framework::cx_commit_mutations(cx, mutations)?;
            }
            nana_ui_runtime::__framework::cx_take_assembled_slot::<TreeRenameInput>(
                cx,
                tree.stable_id(),
            );
            return Ok(false);
        };
        let label = cx
            .read(tree, |tree| {
                find_node(&tree.nodes, &id).map(|node| node.label.clone())
            })?
            .unwrap_or_default();
        let bounds = match (
            Self::layout(cx.world(), tree.stable_id()),
            nana_ui_runtime::__framework::world_component_layout_box(cx.world(), tree.stable_id()),
        ) {
            (Some(TreeViewLayout { rows, .. }), Some(origin)) => {
                rows.iter().find(|row| row.id == id).map(|row| LayoutBox {
                    x: row.label.bounds.x - origin.x,
                    y: row.bounds.y - origin.y,
                    width: row.label.bounds.width,
                    height: row.bounds.height,
                })
            }
            _ => None,
        };
        let created = input.is_none();
        let input = match input {
            Some(input) => input,
            None => {
                let document =
                    nana_ui_runtime::__framework::world_document_of(cx.world(), tree.stable_id())
                        .ok_or(FrameworkError::MissingView(tree.stable_id()))?;
                let input = cx.create_detached_component(
                    document,
                    TextInput::new(label).size(ControlSize::Small),
                )?;
                cx.observe(input, tree, |tree, event: &TextChanged, _| {
                    tree.rename_text = event.value.as_str().to_owned();
                })?;
                cx.on(tree, |tree, event: &FocusWithinChanged, cx| {
                    if !event.focused
                        && let Some(id) = tree.renaming.take()
                    {
                        let text = tree.rename_text.clone();
                        cx.emit(TreeRenameRequested { id, text });
                    }
                })?;
                nana_ui_runtime::__framework::cx_set_assembled_slot(
                    cx,
                    tree.stable_id(),
                    TreeRenameInput(input.stable_id()),
                );
                input.stable_id()
            }
        };
        nana_ui_runtime::__framework::cx_append_children(cx, tree.stable_id(), &[input])?;
        if let Some(bounds) = bounds {
            cx.update_component(Entity::<TextInput>::from_stable_id(input), |input, _| {
                let layout = Arc::make_mut(&mut input.style.layout);
                layout.position = PositionSpec::Absolute;
                layout.offset_left = Some(LengthSpec::Px(bounds.x));
                layout.offset_top = Some(LengthSpec::Px(bounds.y));
                layout.width = Some(LengthSpec::Px(bounds.width.max(48.0)));
                layout.height = Some(LengthSpec::Px(bounds.height));
                layout.z_index = Some(1);
            })?;
        }
        Ok(created)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_core::SelectionMode;
    use nana_ui_runtime::AppContext;
    use nana_ui_runtime::DocumentId;

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    /// The application's selection: `ids` selected, the first current.
    fn selection(mode: SelectionMode, ids: &[&str]) -> TreeSelection {
        let mut selection = SelectionState::new(mode);
        selection.set_selection(ids.iter().map(|id| Arc::from(*id)));
        if let Some(first) = ids.first() {
            selection.set_current(Arc::from(*first));
        }
        Arc::new(selection)
    }

    fn sample() -> TreeView {
        TreeView::new([
            TreeNode::branch(
                Arc::from("src"),
                "src",
                true,
                [
                    TreeNode::leaf(Arc::from("lib"), "lib.rs"),
                    TreeNode::leaf(Arc::from("main"), "main.rs"),
                ],
            ),
            TreeNode::leaf(Arc::from("readme"), "README.md"),
        ])
        .selection(selection(SelectionMode::Single, &["src"]))
    }

    #[test]
    fn visible_rows_follow_expansion() {
        let mut tree = sample();
        assert_eq!(tree.visible_rows().len(), 4);
        assert!(tree.apply_event(TreeViewEvent::Toggle(Arc::from("src"))));
        assert_eq!(tree.visible_rows().len(), 2);
        let event = tree.navigate(TreeNavigation::Next).expect("next");
        assert_eq!(event, TreeViewEvent::Select(Arc::from("readme")));
        assert_eq!(tree.active_id().map(Arc::as_ref), Some("readme"));
        // the selection is the application's: the step only moved the keyboard
        assert!(tree.selection.is_selected(&Arc::from("src")));
    }

    /// A chain of `depth` expanded branches with a leaf at the bottom, built
    /// without recursion.
    fn chain(depth: usize) -> TreeNode<Arc<str>> {
        let mut node = TreeNode::leaf(Arc::from("leaf"), "leaf");
        for level in (0..depth).rev() {
            node = TreeNode::branch(Arc::from(format!("n{level}")), "branch", true, [node]);
        }
        node
    }

    #[test]
    fn data_deeper_than_the_stack_walks_clones_compares_and_drops() {
        // A JSON document or a file system can nest this deep; unguarded,
        // every walk, the clone, the comparison and the drop took one frame
        // per level and ran out of this 512 KiB stack.
        std::thread::Builder::new()
            .stack_size(512 << 10)
            .spawn(|| {
                let depth = 20_000;
                let mut tree = TreeView::new([chain(depth)])
                    .selection(selection(SelectionMode::Single, &["leaf"]));
                assert_eq!(tree.visible_rows().len(), depth + 1);
                assert!(tree.visible_rows()[depth].selected);
                assert_eq!(tree.active_id().map(Arc::as_ref), Some("leaf"));
                let copy = tree.clone();
                assert_eq!(copy, tree);
                assert!(tree.apply_event(TreeViewEvent::Select(Arc::from("n7"))));
                assert_ne!(copy, tree);
                assert!(tree.navigate(TreeNavigation::Next).is_some());
                let last = format!("n{}", depth - 1);
                assert!(tree.apply_event(TreeViewEvent::Toggle(Arc::from(last.as_str()))));
                assert_eq!(tree.visible_rows().len(), depth);
                drop(copy);
                drop(tree);
            })
            .unwrap()
            .join()
            .expect("a walk of the tree's data ran out of stack");
    }

    /// The tree's height and its rows' boxes and label starts, as laid out.
    fn rows(theme: Option<nana_ui_core::ThemeMetrics>) -> (f32, Vec<LayoutBox>, Vec<f32>) {
        let mut context = AppContext::new();
        if let Some(metrics) = theme {
            context
                .set_theme_definition(
                    &nana_ui_core::ThemeDefinition::NANA_DARK.with_metrics(metrics),
                )
                .unwrap();
        }
        let tree = context.create_component(document(), sample()).unwrap();
        context
            .layout_document(
                document(),
                nana_ui_runtime::LayoutViewport::new(300.0, 300.0),
            )
            .unwrap();
        let height = context.world().layout_box(tree.stable_id()).unwrap().height;
        let Some(TreeViewLayout { rows, .. }) = TreeView::layout(context.world(), tree.stable_id())
        else {
            panic!("tree geometry");
        };
        (
            height,
            rows.iter().map(|row| row.bounds).collect(),
            rows.iter().map(|row| row.label.bounds.x).collect(),
        )
    }

    #[test]
    fn rows_follow_the_installed_tree_metrics() {
        // the default theme: 28 px rows 2 px apart, 12 px per level
        let (height, bounds, labels) = rows(None);
        assert_eq!(height, 4.0 * 28.0 + 3.0 * 2.0);
        assert_eq!(bounds[1].y - bounds[0].y, 30.0);
        // `lib.rs` is a level in and has no disclosure; `src` has one
        assert_eq!(labels[1] - labels[0], 12.0 - nana_ui_core::type_scale::LINE);
        // the compact example: 20 px rows touching, 10 px per level
        let compact = nana_ui_core::COMPACT_METRICS;
        let (height, bounds, labels) = rows(Some(compact));
        assert_eq!(height, 4.0 * 20.0);
        assert_eq!(bounds[1].y - bounds[0].y, 20.0);
        assert_eq!(bounds[1].height, 20.0);
        assert_eq!(
            labels[1] - labels[0],
            compact.tree.indent - compact.tree.disclosure
        );
    }

    type Heard = Arc<std::sync::Mutex<Vec<String>>>;

    /// A selection request, short: `press+shift(main)`.
    fn describe(request: &TreeSelectionRequested) -> String {
        let (kind, modifiers) = match request.gesture {
            SelectionGesture::Press(modifiers) => ("press", modifiers),
            SelectionGesture::Move(modifiers) => ("move", modifiers),
            SelectionGesture::Toggle => ("toggle", SelectionModifiers::NONE),
            SelectionGesture::SelectAll => ("all", SelectionModifiers::NONE),
        };
        let ctrl = if modifiers.toggle { "+ctrl" } else { "" };
        let shift = if modifiers.extend { "+shift" } else { "" };
        format!("{kind}{ctrl}{shift}({})", request.id)
    }

    /// A laid-out tree, and every selection request, disclosure and toggle
    /// event it reports. Selection requests are applied as an application
    /// would: to its state, which it gives back to the tree.
    fn heard_tree(tree: TreeView) -> (AppContext, Entity<TreeView>, Heard) {
        let mut context = AppContext::new();
        let entity = context.create_component(document(), tree).unwrap();
        let heard = Heard::default();
        let events = Arc::clone(&heard);
        context
            .on(entity, move |_, event: &TreeViewEvent<Arc<str>>, _| {
                events.lock().unwrap().push(format!("{event:?}"));
            })
            .unwrap();
        let events = Arc::clone(&heard);
        context
            .on(entity, move |tree, event: &TreeSelectionRequested, _| {
                events.lock().unwrap().push(describe(event));
                let mut selection = SelectionState::clone(&tree.selection);
                if event.apply_to(&mut selection, &tree.nodes) {
                    tree.selection = Arc::new(selection);
                }
            })
            .unwrap();
        let events = Arc::clone(&heard);
        context
            .on(entity, move |_, event: &TreeToggleChanged, _| {
                events.lock().unwrap().push(format!("{event:?}"));
            })
            .unwrap();
        context
            .layout_document(
                document(),
                nana_ui_runtime::LayoutViewport::new(300.0, 300.0),
            )
            .unwrap();
        context.rebuild_hit_test(document());
        (context, entity, heard)
    }

    fn take(heard: &Heard) -> Vec<String> {
        std::mem::take(&mut *heard.lock().unwrap())
    }

    fn row_node(tree: Entity<TreeView>, slot: u16) -> StableNodeId {
        nana_ui_runtime::scene_contract::virtual_tree_item_id(tree.stable_id(), slot).unwrap()
    }

    fn act(
        context: &mut AppContext,
        target: StableNodeId,
        action: nana_ui_runtime::AccessibilityAction,
    ) -> bool {
        context
            .apply_accessibility_action(
                document(),
                nana_ui_runtime::AccessibilityActionRequest { target, action },
            )
            .unwrap()
    }

    /// The tree's own node and its rows' virtual nodes, in row order.
    fn semantics(
        context: &AppContext,
        tree: Entity<TreeView>,
    ) -> (
        nana_ui_runtime::AccessibilityNode,
        Vec<nana_ui_runtime::AccessibilityNode>,
    ) {
        let nodes = context.world().project_accessibility(document());
        let root = nodes
            .iter()
            .find(|node| node.id == tree.stable_id())
            .cloned()
            .expect("tree semantics");
        let rows = root
            .children
            .iter()
            .filter(|child| {
                nana_ui_runtime::scene_contract::decode_virtual_tree_item(**child).is_some()
            })
            .map(|child| {
                nodes
                    .iter()
                    .find(|node| node.id == *child)
                    .cloned()
                    .expect("a row node for every row child")
            })
            .collect();
        (root, rows)
    }

    fn row_geometry(context: &AppContext, tree: Entity<TreeView>) -> Vec<TreeRowGeometry> {
        TreeView::layout(context.world(), tree.stable_id())
            .expect("tree geometry")
            .rows
    }

    fn mid(bounds: LayoutBox) -> (f32, f32) {
        (
            bounds.x + bounds.width / 2.0,
            bounds.y + bounds.height / 2.0,
        )
    }

    fn pointer_click(context: &mut AppContext, (x, y): (f32, f32)) {
        use nana_ui_input::{InputPayload, PointerInput, PointerPhase};
        let mut input = nana_ui_runtime::HeadlessInput::bind(context, document());
        for phase in [PointerPhase::Down, PointerPhase::Up] {
            input
                .route(
                    context,
                    InputPayload::Pointer(PointerInput::mouse(phase, x, y)),
                )
                .unwrap();
        }
    }

    #[test]
    fn rows_project_as_tree_items_with_level_and_state() {
        let (mut context, tree, _) = heard_tree(sample().label("文件"));
        let (root, rows) = semantics(&context, tree);
        assert_eq!(root.role, nana_ui_runtime::AccessibilityRole::Tree);
        assert_eq!(root.label.as_deref(), Some("文件"));
        let labels = rows
            .iter()
            .map(|row| row.label.as_deref().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(labels, ["src", "lib.rs", "main.rs", "README.md"]);
        assert!(rows.iter().all(
            |row| row.role == nana_ui_runtime::AccessibilityRole::TreeItem
                && row.parent == Some(tree.stable_id())
        ));
        let levels = rows.iter().map(|row| row.level).collect::<Vec<_>>();
        assert_eq!(levels, [Some(1), Some(2), Some(2), Some(1)]);
        let expanded = rows.iter().map(|row| row.expanded).collect::<Vec<_>>();
        assert_eq!(expanded, [Some(true), None, None, None]);
        let selected = rows.iter().map(|row| row.selected).collect::<Vec<_>>();
        assert_eq!(
            selected,
            [Some(true), Some(false), Some(false), Some(false)]
        );
        let bounds = row_geometry(&context, tree)
            .into_iter()
            .map(|row| row.bounds)
            .collect::<Vec<_>>();
        assert_eq!(
            rows.iter().map(|row| row.bounds).collect::<Vec<_>>(),
            bounds
        );
        assert!(rows.iter().all(|row| !row.focused), "the tree has no focus");

        // with the focus, the active row is the focused one
        context.take_system_work();
        context.focus_node(document(), tree.stable_id()).unwrap();
        let (_, rows) = semantics(&context, tree);
        let focused = rows.iter().map(|row| row.focused).collect::<Vec<_>>();
        assert_eq!(focused, [true, false, false, false]);

        // a selection that moves nothing on screen still reaches the delta
        context.take_system_work();
        context
            .update_component(tree, |tree, _| {
                tree.selection = selection(SelectionMode::Single, &["main"]);
            })
            .unwrap();
        let work = context.take_system_work();
        let delta = context.world().project_accessibility_delta(&work);
        let main = delta
            .updated
            .iter()
            .find(|node| node.id == row_node(tree, 3))
            .expect("the newly active row is projected again");
        assert_eq!(main.selected, Some(true));
        assert!(main.focused);

        // collapsing the branch takes its rows out, in the next delta too
        context.take_system_work();
        context
            .update_component(tree, |tree, _| {
                tree.apply_event(TreeViewEvent::Toggle(Arc::from("src")))
            })
            .unwrap();
        let work = context.take_system_work();
        let delta = context.world().project_accessibility_delta(&work);
        let projected = delta
            .updated
            .iter()
            .find(|node| node.id == tree.stable_id())
            .expect("the tree is projected again when its rows change");
        let children = projected
            .children
            .iter()
            .copied()
            .filter(|child| {
                nana_ui_runtime::scene_contract::decode_virtual_tree_item(*child).is_some()
            })
            .collect::<Vec<_>>();
        assert_eq!(children, [row_node(tree, 1), row_node(tree, 2)]);
        let readme = delta
            .updated
            .iter()
            .find(|node| node.id == row_node(tree, 2))
            .expect("the rows come with the tree");
        assert_eq!(readme.label.as_deref(), Some("README.md"));
        assert_eq!(readme.level, Some(1));
        let (_, rows) = semantics(&context, tree);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].expanded, Some(false));
    }

    #[test]
    fn keys_ask_the_application_for_selection_changes() {
        use nana_ui_input::{
            InputModifiers, InputPayload, KeyInput, KeyState, LogicalKey, PhysicalKey,
        };
        let multiple = sample().selection(selection(SelectionMode::Multiple, &["src"]));
        let (mut context, tree, heard) = heard_tree(multiple);
        let (root, _) = semantics(&context, tree);
        assert!(root.multiselectable, "a multiple selection is announced");
        context.focus_node(document(), tree.stable_id()).unwrap();
        let mut input = nana_ui_runtime::HeadlessInput::bind(&mut context, document());
        let key = |name: &'static str, modifiers| {
            InputPayload::Key(KeyInput {
                physical: PhysicalKey(name.into()),
                logical: LogicalKey(name.into()),
                state: KeyState::Pressed,
                repeat: false,
                modifiers,
            })
        };
        let ctrl = InputModifiers {
            control: true,
            ..InputModifiers::empty()
        };
        let shift = InputModifiers {
            shift: true,
            ..InputModifiers::empty()
        };
        let selected = |context: &AppContext| {
            context
                .read(tree, |tree| {
                    tree.selection
                        .selected_in(&TreeOrder::all(&tree.nodes))
                        .iter()
                        .map(|id| id.to_string())
                        .collect::<Vec<_>>()
                })
                .unwrap()
        };

        // Ctrl with an arrow moves the keyboard without selecting
        input.route(&mut context, key("ArrowDown", ctrl)).unwrap();
        assert_eq!(take(&heard), ["move+ctrl(lib)"]);
        assert_eq!(selected(&context), ["src"]);
        // Ctrl+Space toggles the row the keyboard is on
        input.route(&mut context, key(" ", ctrl)).unwrap();
        assert_eq!(take(&heard), ["toggle(lib)"]);
        assert_eq!(selected(&context), ["src", "lib"]);
        // Shift with End extends from the anchor
        input.route(&mut context, key("End", shift)).unwrap();
        assert_eq!(take(&heard), ["move+shift(readme)"]);
        assert_eq!(selected(&context), ["lib", "main", "readme"]);
        // Ctrl+A selects every visible row
        input.route(&mut context, key("a", ctrl)).unwrap();
        assert_eq!(take(&heard), ["all(readme)"]);
        assert_eq!(selected(&context), ["src", "lib", "main", "readme"]);
        // a plain arrow moves and selects that row alone
        input
            .route(&mut context, key("ArrowUp", InputModifiers::empty()))
            .unwrap();
        assert_eq!(take(&heard), ["move(main)"]);
        assert_eq!(selected(&context), ["main"]);

        // a single selection is not announced as multi-selectable
        let (context, tree, _) = heard_tree(sample());
        assert!(!semantics(&context, tree).0.multiselectable);
    }

    #[test]
    fn collapsing_a_branch_keeps_the_selection_inside_it() {
        let mut tree = sample().selection(selection(SelectionMode::Multiple, &["main", "readme"]));
        assert!(tree.apply_event(TreeViewEvent::Toggle(Arc::from("src"))));
        let mut state = SelectionState::clone(&tree.selection);
        // the application checks its selection against every node, so a
        // hidden row stays selected; the visible order would drop it
        assert!(!state.reconcile(&TreeOrder::all(&tree.nodes)));
        assert!(state.is_selected(&Arc::from("main")));
        tree.selection = Arc::new(state);
        assert!(tree.apply_event(TreeViewEvent::Toggle(Arc::from("src"))));
        let rows = tree.visible_rows();
        assert!(rows[2].selected && rows[3].selected);
    }

    #[test]
    fn a_tree_without_a_label_has_no_name() {
        let (context, tree, _) = heard_tree(sample());
        let (root, _) = semantics(&context, tree);
        assert_eq!(root.label, None, "the active row's id is no name");
    }

    #[test]
    fn click_on_a_row_node_reports_what_a_click_on_the_row_does() {
        let (mut pointer, pointer_tree, pointer_heard) = heard_tree(sample());
        let main = mid(row_geometry(&pointer, pointer_tree)[2].bounds);
        pointer_click(&mut pointer, main);
        let clicked = take(&pointer_heard);
        assert_eq!(clicked, ["press(main)"]);

        let (mut reader, reader_tree, reader_heard) = heard_tree(sample());
        assert!(act(
            &mut reader,
            row_node(reader_tree, 3),
            nana_ui_runtime::AccessibilityAction::Click
        ));
        assert_eq!(take(&reader_heard), clicked);
        assert_eq!(
            reader.world().focused(document()),
            Some(reader_tree.stable_id()),
            "the tree takes the focus as a click gives it"
        );
        let (_, rows) = semantics(&reader, reader_tree);
        assert_eq!(rows[2].selected, Some(true));
        assert!(rows[2].focused);
    }

    #[test]
    fn focus_on_a_row_node_moves_the_active_row_as_the_arrow_keys_do() {
        use nana_ui_input::{
            InputModifiers, InputPayload, KeyInput, KeyState, LogicalKey, PhysicalKey,
        };
        let (mut keyboard, keyboard_tree, keyboard_heard) = heard_tree(sample());
        keyboard
            .focus_node(document(), keyboard_tree.stable_id())
            .unwrap();
        let mut input = nana_ui_runtime::HeadlessInput::bind(&mut keyboard, document());
        input
            .route(
                &mut keyboard,
                InputPayload::Key(KeyInput {
                    physical: PhysicalKey("ArrowDown".into()),
                    logical: LogicalKey("ArrowDown".into()),
                    state: KeyState::Pressed,
                    repeat: false,
                    modifiers: InputModifiers::empty(),
                }),
            )
            .unwrap();
        let stepped = take(&keyboard_heard);
        assert_eq!(stepped, ["move(lib)"]);

        let (mut reader, reader_tree, reader_heard) = heard_tree(sample());
        assert!(act(
            &mut reader,
            row_node(reader_tree, 2),
            nana_ui_runtime::AccessibilityAction::Focus
        ));
        assert_eq!(take(&reader_heard), stepped);
        assert_eq!(
            reader.world().focused(document()),
            Some(reader_tree.stable_id())
        );
        assert_eq!(
            reader
                .read(reader_tree, |tree| tree.active_id().cloned())
                .unwrap(),
            Some(Arc::from("lib"))
        );
        let (_, rows) = semantics(&reader, reader_tree);
        let focused = rows.iter().map(|row| row.focused).collect::<Vec<_>>();
        assert_eq!(focused, [false, true, false, false]);
        // already there: nothing moves
        assert!(!act(
            &mut reader,
            row_node(reader_tree, 2),
            nana_ui_runtime::AccessibilityAction::Focus
        ));
        assert!(take(&reader_heard).is_empty());
    }

    #[test]
    fn expand_and_collapse_on_a_row_node_toggle_as_its_disclosure_does() {
        let (mut pointer, pointer_tree, pointer_heard) = heard_tree(sample());
        let disclosure = row_geometry(&pointer, pointer_tree)[0]
            .disclosure
            .expect("a branch has a disclosure");
        pointer_click(&mut pointer, mid(disclosure));
        let toggled = take(&pointer_heard);
        assert_eq!(toggled, [r#"Toggle("src")"#]);

        let (mut reader, tree, heard) = heard_tree(sample());
        let src = row_node(tree, 1);
        assert!(!act(
            &mut reader,
            src,
            nana_ui_runtime::AccessibilityAction::Expand
        ));
        assert!(act(
            &mut reader,
            src,
            nana_ui_runtime::AccessibilityAction::Collapse
        ));
        assert_eq!(take(&heard), toggled);
        assert_eq!(semantics(&reader, tree).1.len(), 2);
        assert!(!act(
            &mut reader,
            src,
            nana_ui_runtime::AccessibilityAction::Collapse
        ));
        // README.md is the second row now, and a leaf
        assert!(!act(
            &mut reader,
            row_node(tree, 2),
            nana_ui_runtime::AccessibilityAction::Expand
        ));
        assert!(act(
            &mut reader,
            src,
            nana_ui_runtime::AccessibilityAction::Expand
        ));
        assert_eq!(take(&heard), toggled);
        assert_eq!(semantics(&reader, tree).1.len(), 4);
    }

    #[test]
    fn row_node_actions_refuse_wrong_targets() {
        let (mut context, tree, heard) = heard_tree(TreeView::new([
            TreeNode::leaf(Arc::from("a"), "a"),
            TreeNode::leaf(Arc::from("b"), "b").disabled(true),
        ]));
        let click = || nana_ui_runtime::AccessibilityAction::Click;
        // past the last row, a disabled row, another node's rows
        assert!(!act(&mut context, row_node(tree, 3), click()));
        assert!(!act(&mut context, row_node(tree, 2), click()));
        assert!(!act(
            &mut context,
            row_node(tree, 2),
            nana_ui_runtime::AccessibilityAction::Focus
        ));
        let elsewhere = StableNodeId::new(tree.stable_id().get() + 1000).unwrap();
        assert!(!act(
            &mut context,
            nana_ui_runtime::scene_contract::virtual_tree_item_id(elsewhere, 1).unwrap(),
            click()
        ));
        // an action a row cannot take, and a row of another document
        assert!(!act(
            &mut context,
            row_node(tree, 1),
            nana_ui_runtime::AccessibilityAction::Increment
        ));
        assert!(
            !context
                .apply_accessibility_action(
                    DocumentId::new(2).unwrap(),
                    nana_ui_runtime::AccessibilityActionRequest {
                        target: row_node(tree, 1),
                        action: click(),
                    },
                )
                .unwrap()
        );
        assert!(take(&heard).is_empty());
        assert!(act(&mut context, row_node(tree, 1), click()));
    }

    #[test]
    fn menu_rows_tree_rows_and_toggles_never_decode_as_each_other() {
        for owner in [1, 0x1234, 0x3f_ffff_ffff] {
            let owner = StableNodeId::new(owner).unwrap();
            for slot in [1, 0x8000, u16::MAX] {
                let menu =
                    nana_ui_runtime::scene_contract::virtual_menu_item_id(owner, slot).unwrap();
                let tree =
                    nana_ui_runtime::scene_contract::virtual_tree_item_id(owner, slot).unwrap();
                assert_ne!(menu, tree);
                assert_eq!(
                    nana_ui_runtime::scene_contract::decode_virtual_menu_item(menu),
                    Some((owner, slot))
                );
                assert_eq!(
                    nana_ui_runtime::scene_contract::decode_virtual_tree_item(menu),
                    None
                );
                assert_eq!(
                    nana_ui_runtime::scene_contract::decode_virtual_tree_toggle(menu),
                    None
                );
                assert_eq!(
                    nana_ui_runtime::scene_contract::decode_virtual_tree_item(tree),
                    Some((owner, slot))
                );
                assert_eq!(
                    nana_ui_runtime::scene_contract::decode_virtual_menu_item(tree),
                    None
                );
                assert_eq!(
                    nana_ui_runtime::scene_contract::decode_virtual_tree_toggle(tree),
                    None
                );
                let mut toggles = Vec::new();
                for column in [0, 1, 254] {
                    let toggle = nana_ui_runtime::scene_contract::virtual_tree_toggle_id(
                        owner, slot, column,
                    )
                    .unwrap();
                    assert_ne!(toggle, menu);
                    assert_ne!(toggle, tree);
                    assert!(!toggles.contains(&toggle));
                    toggles.push(toggle);
                    assert_eq!(
                        nana_ui_runtime::scene_contract::decode_virtual_tree_toggle(toggle),
                        Some((owner, slot, column))
                    );
                    assert_eq!(
                        nana_ui_runtime::scene_contract::decode_virtual_tree_item(toggle),
                        None
                    );
                    assert_eq!(
                        nana_ui_runtime::scene_contract::decode_virtual_menu_item(toggle),
                        None
                    );
                }
                assert_eq!(
                    nana_ui_runtime::scene_contract::virtual_tree_toggle_id(owner, slot, 255),
                    None
                );
                assert_eq!(
                    nana_ui_runtime::scene_contract::virtual_tree_toggle_id(
                        owner,
                        slot,
                        usize::MAX
                    ),
                    None
                );
            }
            assert_eq!(
                nana_ui_runtime::scene_contract::virtual_tree_item_id(owner, 0),
                None
            );
            assert_eq!(
                nana_ui_runtime::scene_contract::virtual_menu_item_id(owner, 0),
                None
            );
            assert_eq!(
                nana_ui_runtime::scene_contract::virtual_tree_toggle_id(owner, 0, 0),
                None
            );
        }
        let too_large = StableNodeId::new(0x40_0000_0000).unwrap();
        assert_eq!(
            nana_ui_runtime::scene_contract::virtual_menu_item_id(too_large, 1),
            None
        );
        assert_eq!(
            nana_ui_runtime::scene_contract::virtual_tree_item_id(too_large, 1),
            None
        );
        assert_eq!(
            nana_ui_runtime::scene_contract::virtual_tree_toggle_id(too_large, 1, 0),
            None
        );
        let retained = StableNodeId::new(42).unwrap();
        assert_eq!(
            nana_ui_runtime::scene_contract::decode_virtual_menu_item(retained),
            None
        );
        assert_eq!(
            nana_ui_runtime::scene_contract::decode_virtual_tree_item(retained),
            None
        );
        assert_eq!(
            nana_ui_runtime::scene_contract::decode_virtual_tree_toggle(retained),
            None
        );
        // a column on a menu row is no id any encoder makes
        let forged = StableNodeId::new(0x8000_0000_0000_0000 | (1 << 54) | (1 << 16) | 1).unwrap();
        assert_eq!(
            nana_ui_runtime::scene_contract::decode_virtual_menu_item(forged),
            None
        );
        assert_eq!(
            nana_ui_runtime::scene_contract::decode_virtual_tree_item(forged),
            None
        );
        assert_eq!(
            nana_ui_runtime::scene_contract::decode_virtual_tree_toggle(forged),
            None
        );
    }

    /// A tree whose rows end in a visible and a locked toggle: `scene`
    /// (selected) holds `model`, and `light` is disabled with only its
    /// first toggle written.
    fn toggled() -> TreeView {
        TreeView::new([
            TreeNode::branch(
                Arc::from("scene"),
                "scene",
                true,
                [TreeNode::leaf(Arc::from("model"), "model").toggles([false, true])],
            )
            .toggles([true, false]),
            TreeNode::leaf(Arc::from("light"), "light")
                .toggles([true])
                .disabled(true),
        ])
        .columns([
            TreeToggleColumn::new(Icons::Eye, "显示"),
            TreeToggleColumn::new(Icons::ShieldCheck, "锁定"),
        ])
        .selection(selection(SelectionMode::Single, &["scene"]))
    }

    fn toggle_node(tree: Entity<TreeView>, slot: u16, column: usize) -> StableNodeId {
        nana_ui_runtime::scene_contract::virtual_tree_toggle_id(tree.stable_id(), slot, column)
            .unwrap()
    }

    /// Each row's toggle nodes, in column order.
    fn toggle_semantics(
        context: &AppContext,
        tree: Entity<TreeView>,
    ) -> Vec<Vec<nana_ui_runtime::AccessibilityNode>> {
        let nodes = context
            .world()
            .project_accessibility_in_viewport(document());
        let (_, rows) = semantics(context, tree);
        rows.iter()
            .map(|row| {
                row.children
                    .iter()
                    .map(|child| {
                        nodes
                            .iter()
                            .find(|node| node.id == *child)
                            .cloned()
                            .expect("a toggle node for every toggle child")
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn toggles_project_as_checkboxes_under_their_row() {
        let (mut context, tree, _) = heard_tree(toggled());
        let (_, rows) = semantics(&context, tree);
        let toggles = toggle_semantics(&context, tree);
        assert_eq!(toggles.len(), 3);
        let geometry = row_geometry(&context, tree);
        for (index, row) in rows.iter().enumerate() {
            let slot = index as u16 + 1;
            assert_eq!(
                row.children,
                [toggle_node(tree, slot, 0), toggle_node(tree, slot, 1)]
            );
            for (column, toggle) in toggles[index].iter().enumerate() {
                assert_eq!(toggle.role, nana_ui_runtime::AccessibilityRole::Checkbox);
                assert_eq!(toggle.parent, Some(row.id));
                assert!(toggle.children.is_empty());
                assert_eq!(toggle.bounds, geometry[index].toggles[column].1);
                assert!(!toggle.focused);
                assert_eq!(toggle.selected, None);
            }
        }
        let names = toggles[0]
            .iter()
            .map(|toggle| toggle.label.as_deref())
            .collect::<Vec<_>>();
        assert_eq!(names, [Some("显示"), Some("锁定")]);
        let checked = toggles
            .iter()
            .map(|row| row.iter().map(|toggle| toggle.checked).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        assert_eq!(
            checked,
            [
                [Some(true), Some(false)],
                [Some(false), Some(true)],
                // a toggle the node does not write is off
                [Some(true), Some(false)],
            ]
        );
        let disabled = toggles
            .iter()
            .map(|row| row.iter().all(|toggle| toggle.disabled))
            .collect::<Vec<_>>();
        assert_eq!(disabled, [false, false, true]);
        // the toggles sit inside their row, the first column first
        assert!(
            geometry[0]
                .bounds
                .contains(toggles[0][0].bounds.x + 1.0, toggles[0][0].bounds.y + 1.0)
        );
        assert!(toggles[0][0].bounds.x < toggles[0][1].bounds.x);

        // the application writing a toggle back reaches the delta, with
        // nothing else changed
        context.take_system_work();
        context
            .update_component(tree, |tree, _| tree.nodes[0].toggles = vec![false, false])
            .unwrap();
        let work = context.take_system_work();
        let delta = context.world().project_accessibility_delta(&work);
        let visible = delta
            .updated
            .iter()
            .find(|node| node.id == toggle_node(tree, 1, 0))
            .expect("the written toggle is projected again");
        assert_eq!(visible.checked, Some(false));
        assert_eq!(visible.label.as_deref(), Some("显示"));
        assert_eq!(visible.parent, Some(row_node(tree, 1)));

        // renaming a column renames every row's toggle
        context.take_system_work();
        context
            .update_component(tree, |tree, _| {
                tree.columns[1].label = Arc::from("锁住");
            })
            .unwrap();
        let work = context.take_system_work();
        let delta = context.world().project_accessibility_delta(&work);
        let locked = delta
            .updated
            .iter()
            .find(|node| node.id == toggle_node(tree, 2, 1))
            .expect("a renamed column is projected again");
        assert_eq!(locked.label.as_deref(), Some("锁住"));
    }

    #[test]
    fn a_hidden_toggle_is_not_drawn_pressed_dragged_over_or_announced() {
        let (mut context, tree, heard) = heard_tree(
            TreeView::new([
                TreeNode::branch(
                    Arc::from("group"),
                    "group",
                    true,
                    [TreeNode::leaf(Arc::from("a"), "a").toggles([false, false])],
                )
                .hide_toggles(),
                TreeNode::leaf(Arc::from("b"), "b")
                    .toggles([false, false])
                    .hide_toggle(1),
                TreeNode::leaf(Arc::from("c"), "c").toggles([false, false]),
            ])
            .columns([
                TreeToggleColumn::new(Icons::Eye, "显示"),
                TreeToggleColumn::new(Icons::ShieldCheck, "锁定"),
            ]),
        );
        let geometry = row_geometry(&context, tree);
        let drawn = |row: usize| {
            geometry[row]
                .toggles
                .iter()
                .map(|(_, bounds, _)| bounds.width > 0.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(drawn(0), [false, false]);
        assert_eq!(drawn(1), [true, true]);
        assert_eq!(drawn(2), [true, false]);

        // a press where b's lock would be toggles nothing
        let lock_x = mid(geometry[1].toggles[1].1).0;
        pointer_click(&mut context, (lock_x, mid(geometry[2].bounds).1));
        assert!(
            take(&heard)
                .iter()
                .all(|event| !event.starts_with("TreeToggleChanged"))
        );

        // dragging down the lock column from a to c passes over b
        {
            use nana_ui_input::{InputPayload, PointerInput, PointerPhase};
            let mut input = nana_ui_runtime::HeadlessInput::bind(&mut context, document());
            for (phase, row) in [
                (PointerPhase::Down, 1),
                (PointerPhase::Move, 2),
                (PointerPhase::Move, 3),
                (PointerPhase::Up, 3),
            ] {
                let y = mid(geometry[row].bounds).1;
                input
                    .route(
                        &mut context,
                        InputPayload::Pointer(PointerInput::mouse(phase, lock_x, y)),
                    )
                    .unwrap();
            }
        }
        assert_eq!(
            take(&heard),
            [
                r#"TreeToggleChanged { id: "a", column: 1, on: true }"#,
                r#"TreeToggleChanged { id: "c", column: 1, on: true }"#,
            ]
        );
        assert_eq!(
            context
                .read(tree, |tree| tree.nodes[1].toggles.clone())
                .unwrap(),
            [false, false],
            "b keeps no lock"
        );

        let announced = toggle_semantics(&context, tree)
            .iter()
            .map(Vec::len)
            .collect::<Vec<_>>();
        assert_eq!(announced, [0, 2, 1, 2]);
    }

    #[test]
    fn a_toggle_column_without_a_name_has_none() {
        let (context, tree, _) = heard_tree(
            TreeView::new([TreeNode::leaf(Arc::from("a"), "a")])
                .columns([TreeToggleColumn::new(Icons::Eye, "")]),
        );
        let toggles = toggle_semantics(&context, tree);
        assert_eq!(toggles[0].len(), 1);
        assert_eq!(toggles[0][0].label, None);
        assert_eq!(toggles[0][0].checked, Some(false));
    }

    #[test]
    fn click_on_a_toggle_node_reports_what_a_press_on_the_toggle_does() {
        let (mut pointer, pointer_tree, pointer_heard) = heard_tree(toggled());
        let locked = row_geometry(&pointer, pointer_tree)[1].toggles[1].1;
        pointer_click(&mut pointer, mid(locked));
        let pressed = take(&pointer_heard);
        assert_eq!(
            pressed,
            [r#"TreeToggleChanged { id: "model", column: 1, on: false }"#]
        );

        let (mut reader, reader_tree, reader_heard) = heard_tree(toggled());
        assert!(act(
            &mut reader,
            toggle_node(reader_tree, 2, 1),
            nana_ui_runtime::AccessibilityAction::Click
        ));
        assert_eq!(take(&reader_heard), pressed);
        let read = |context: &AppContext, tree: Entity<TreeView>| {
            context
                .read(tree, |tree| (tree.nodes.clone(), tree.selection.clone()))
                .unwrap()
        };
        assert_eq!(read(&reader, reader_tree), read(&pointer, pointer_tree));
        let (_, rows) = semantics(&reader, reader_tree);
        let selected = rows.iter().map(|row| row.selected).collect::<Vec<_>>();
        assert_eq!(selected, [Some(true), Some(false), Some(false)]);
        assert_eq!(
            reader.world().focused(document()),
            None,
            "the focus stays where it was"
        );
        assert_eq!(
            toggle_semantics(&reader, reader_tree)[1][1].checked,
            Some(false)
        );

        // and back on, as a second press does
        assert!(act(
            &mut reader,
            toggle_node(reader_tree, 2, 1),
            nana_ui_runtime::AccessibilityAction::Click
        ));
        assert_eq!(
            take(&reader_heard),
            [r#"TreeToggleChanged { id: "model", column: 1, on: true }"#]
        );
        // a toggle the node does not write yet is set on
        assert!(act(
            &mut reader,
            toggle_node(reader_tree, 1, 1),
            nana_ui_runtime::AccessibilityAction::Click
        ));
        assert_eq!(
            take(&reader_heard),
            [r#"TreeToggleChanged { id: "scene", column: 1, on: true }"#]
        );
    }

    #[test]
    fn toggle_node_actions_refuse_wrong_targets() {
        let (mut context, tree, heard) = heard_tree(toggled());
        let click = || nana_ui_runtime::AccessibilityAction::Click;
        // a disabled row, past the last row, past the last column
        assert!(!act(&mut context, toggle_node(tree, 3, 0), click()));
        assert!(!act(&mut context, toggle_node(tree, 4, 0), click()));
        assert!(!act(&mut context, toggle_node(tree, 1, 2), click()));
        // another node's toggles, and a toggle of another document
        let elsewhere = StableNodeId::new(tree.stable_id().get() + 1000).unwrap();
        assert!(!act(
            &mut context,
            nana_ui_runtime::scene_contract::virtual_tree_toggle_id(elsewhere, 1, 0).unwrap(),
            click()
        ));
        assert!(
            !context
                .apply_accessibility_action(
                    DocumentId::new(2).unwrap(),
                    nana_ui_runtime::AccessibilityActionRequest {
                        target: toggle_node(tree, 1, 0),
                        action: click(),
                    },
                )
                .unwrap()
        );
        // actions a toggle cannot take
        for action in [
            nana_ui_runtime::AccessibilityAction::Focus,
            nana_ui_runtime::AccessibilityAction::Expand,
            nana_ui_runtime::AccessibilityAction::Collapse,
            nana_ui_runtime::AccessibilityAction::Increment,
        ] {
            assert!(!act(&mut context, toggle_node(tree, 1, 0), action));
        }
        // a row that is gone: collapsing `scene` leaves two rows
        assert!(act(
            &mut context,
            row_node(tree, 1),
            nana_ui_runtime::AccessibilityAction::Collapse
        ));
        take(&heard);
        assert!(!act(&mut context, toggle_node(tree, 3, 0), click()));
        assert!(take(&heard).is_empty());
        assert_eq!(
            context
                .read(tree, |tree| tree.nodes[1].toggles.clone())
                .unwrap(),
            [true],
            "the disabled row's toggles are untouched"
        );
        assert!(act(&mut context, toggle_node(tree, 1, 0), click()));

        // a tree without columns has no toggles to click
        let (mut plain, plain_tree, plain_heard) = heard_tree(sample());
        assert!(!act(&mut plain, toggle_node(plain_tree, 1, 0), click()));
        assert!(take(&plain_heard).is_empty());
        let (_, rows) = semantics(&plain, plain_tree);
        assert!(rows.iter().all(|row| row.children.is_empty()));
    }

    /// More visible rows than the gap between two fixed slot bases used to
    /// leave: every row keeps its background, disclosure, icon, toggles and
    /// label, each kind at its own layer.
    #[test]
    fn many_rows_paint_every_primitive_in_a_slot_of_its_own() {
        const CHILDREN: usize = 44;
        let children = (0..CHILDREN).map(|index| {
            TreeNode::leaf(
                Arc::from(format!("child-{index}")),
                format!("child {index}"),
            )
            .icon(Icons::Eye)
            .toggles([index % 2 == 0, true])
        });
        let ids = ["root", "child-0", "child-30", "child-43"];
        let tree = TreeView::new([TreeNode::branch(Arc::from("root"), "root", true, children)
            .icon(Icons::ShieldCheck)
            .toggles([true, false])])
        .columns([
            TreeToggleColumn::new(Icons::Eye, "显示"),
            TreeToggleColumn::new(Icons::ShieldCheck, "锁定"),
        ])
        .selection(selection(SelectionMode::Multiple, &ids));
        let mut context = AppContext::new();
        let tree = context.create_component(document(), tree).unwrap();
        context
            .layout_document(
                document(),
                nana_ui_runtime::LayoutViewport::new(400.0, 2000.0),
            )
            .unwrap();
        let rows = CHILDREN + 1;
        // through the handle, so the duplicate-slot check runs too
        let out = context
            .world()
            .widget_paint(tree.stable_id())
            .expect("tree paint");
        assert_eq!(out.first_duplicate_slot(), None);

        let slots_in = |namespace: u32| {
            out.ops
                .iter()
                .filter(|op| op.slot >> 32 == u64::from(namespace))
                .map(|op| op.slot)
                .collect::<Vec<_>>()
        };
        let labels = slots_in(nana_ui_runtime::scene_contract::TREE_LABELS_NS);
        let texts = out
            .ops
            .iter()
            .filter(|op| matches!(op.op, WidgetPaintOp::Text(_)))
            .count();
        // one label per row, plus the root's disclosure triangle
        assert_eq!(labels.len(), rows);
        assert_eq!(texts, rows + 1);
        assert_eq!(
            slots_in(nana_ui_runtime::scene_contract::TREE_ICONS_NS).len(),
            rows
        );
        assert_eq!(
            slots_in(nana_ui_runtime::scene_contract::TREE_TOGGLES_NS).len(),
            rows * 2
        );
        assert_eq!(
            slots_in(nana_ui_runtime::scene_contract::TREE_DISCLOSURES_NS).len(),
            1
        );
        assert_eq!(
            slots_in(nana_ui_runtime::scene_contract::TREE_ROW_BACKGROUNDS_NS).len(),
            ids.len()
        );
        let label_text = |row: usize| {
            out.ops
                .iter()
                .find(|op| {
                    op.slot
                        == nana_ui_runtime::scene_contract::widget_collection_slot(
                            nana_ui_runtime::scene_contract::TREE_LABELS_NS,
                            row,
                        )
                })
                .map(|op| match &op.op {
                    WidgetPaintOp::Text(text) => text.content.to_string(),
                    other => panic!("label slot holds {other:?}"),
                })
                .expect("every row has a label")
        };
        assert_eq!(label_text(0), "root");
        assert_eq!(label_text(1), "child 0");
        assert_eq!(label_text(rows - 1), format!("child {}", CHILDREN - 1));

        // background < disclosure < icon and toggles < label, on any row
        let layer = |namespace, row| {
            nana_ui_runtime::scene_contract::slot_paint_layer(
                nana_ui_runtime::scene_contract::widget_collection_slot(namespace, row),
            )
        };
        for row in [0, 31, rows - 1] {
            assert!(
                layer(
                    nana_ui_runtime::scene_contract::TREE_ROW_BACKGROUNDS_NS,
                    row
                ) < layer(nana_ui_runtime::scene_contract::TREE_DISCLOSURES_NS, row)
            );
            assert!(
                layer(nana_ui_runtime::scene_contract::TREE_DISCLOSURES_NS, row)
                    < layer(nana_ui_runtime::scene_contract::TREE_ICONS_NS, row)
            );
            assert!(
                layer(nana_ui_runtime::scene_contract::TREE_ICONS_NS, row)
                    < layer(nana_ui_runtime::scene_contract::TREE_LABELS_NS, row)
            );
            assert!(
                layer(
                    nana_ui_runtime::scene_contract::TREE_TOGGLES_NS,
                    row * 2 + 1
                ) < layer(nana_ui_runtime::scene_contract::TREE_LABELS_NS, row)
            );
        }
        // the last row's background still sits under the first row's label
        assert!(
            layer(
                nana_ui_runtime::scene_contract::TREE_ROW_BACKGROUNDS_NS,
                rows - 1
            ) < layer(nana_ui_runtime::scene_contract::TREE_LABELS_NS, 0)
        );
    }

    #[test]
    fn tree_projects_a_single_retained_surface() {
        let mut context = AppContext::new();
        let tree = context.create_component(document(), sample()).unwrap();
        let id = tree.stable_id();
        assert!(matches!(
            context.world().widget_visual_as::<TreeViewVisual>(id),
            Some(TreeViewVisual { rows, .. }) if rows.len() == 4
        ));
    }

    #[test]
    fn ctrl_shift_arrow_additively_extends_selection() {
        use nana_ui_input::{
            InputModifiers, InputPayload, KeyInput, KeyState, LogicalKey, PhysicalKey,
        };
        let (mut context, tree, heard) =
            heard_tree(sample().selection(selection(SelectionMode::Multiple, &["src"])));
        let mut input = nana_ui_runtime::HeadlessInput::bind(&mut context, document());
        let key = |name: &'static str, modifiers| {
            InputPayload::Key(KeyInput {
                physical: PhysicalKey(name.into()),
                logical: LogicalKey(name.into()),
                state: KeyState::Pressed,
                repeat: false,
                modifiers,
            })
        };
        let ctrl = InputModifiers {
            control: true,
            ..InputModifiers::empty()
        };
        let ctrl_shift = InputModifiers {
            control: true,
            shift: true,
            ..InputModifiers::empty()
        };
        let selected = |context: &AppContext| {
            context
                .read(tree, |tree| {
                    tree.selection
                        .selected_in(&TreeOrder::all(&tree.nodes))
                        .iter()
                        .map(|id| id.to_string())
                        .collect::<Vec<_>>()
                })
                .unwrap()
        };

        assert!(context.focus_node(document(), tree.stable_id()).unwrap());
        input.route(&mut context, key("ArrowDown", ctrl)).unwrap();
        input.route(&mut context, key("ArrowDown", ctrl)).unwrap();
        input.route(&mut context, key(" ", ctrl)).unwrap();
        take(&heard);
        input
            .route(&mut context, key("ArrowDown", ctrl_shift))
            .unwrap();
        assert_eq!(take(&heard), ["move+ctrl+shift(readme)"]);
        assert_eq!(selected(&context), ["src", "main", "readme"]);
    }

    #[test]
    fn tree_view_in_scroll_view_culls_paint_ops_to_viewport_window() {
        let mut context = AppContext::new();
        let nodes: Vec<TreeNode<Arc<str>>> = (0..500)
            .map(|i| TreeNode::leaf(Arc::from(format!("item-{i}")), format!("item-{i}.rs")))
            .collect();
        let root = context
            .create_component(document(), nana_ui_runtime::Stack::column(0.0))
            .unwrap()
            .stable_id();
        context
            .mount_view(root, move || {
                nana_ui_runtime::view::widget(
                    ScrollView::new(nana_ui_runtime::ScrollAxes::Vertical).with_layout(|layout| {
                        layout.width = Some(nana_ui_core::LengthSpec::Px(320.0));
                        layout.height = Some(nana_ui_core::LengthSpec::Px(200.0));
                    }),
                )
                .children(nana_ui_runtime::view::widget(TreeView::new(nodes)))
            })
            .unwrap();
        let order = context.world().document_order(document());
        let scroll_id = order
            .iter()
            .copied()
            .find(|&id| {
                context
                    .read(Entity::<ScrollView>::from_stable_id(id), |_| ())
                    .is_ok()
            })
            .expect("mounted scroll view");
        let tree_id = order
            .iter()
            .copied()
            .find(|&id| {
                context
                    .read(Entity::<TreeView>::from_stable_id(id), |_| ())
                    .is_ok()
            })
            .expect("mounted tree view");
        let scroll = Entity::<ScrollView>::from_stable_id(scroll_id);
        let tree = Entity::<TreeView>::from_stable_id(tree_id);

        let viewport = nana_ui_runtime::LayoutViewport::new(320.0, 200.0);
        context.layout_document(document(), viewport).unwrap();

        let (initial_window, initial_texts, rows_ptr_before) = {
            let visual = context
                .world()
                .widget_visual_as::<TreeViewVisual>(tree.stable_id())
                .expect("tree visual");
            let bounds = nana_ui_runtime::__framework::world_component_layout_box(
                context.world(),
                tree.stable_id(),
            )
            .expect("tree bounds");
            let content = nana_ui_runtime::__framework::world_component_content_box(
                context.world(),
                tree.stable_id(),
            )
            .unwrap_or(bounds);
            let style = context
                .world()
                .computed_style(tree.stable_id())
                .expect("tree style");
            let source_style = context
                .world()
                .node_style(tree.stable_id())
                .expect("node style");
            let style_model = context.world().node_style_model(tree.stable_id());
            let theme = context.world().node_theme(tree.stable_id());
            let out = visual.paint(&nana_ui_runtime::scene_contract::WidgetPaintCtx {
                id: tree.stable_id(),
                world: context.world(),
                bounds,
                content,
                style,
                source_style,
                style_model,
                theme,
                chrome_radii: nana_ui_core::ChromeRadii::resolve(
                    style_model.metrics,
                    *theme.recipes().shape(),
                ),
            });
            let text_count = out
                .ops
                .iter()
                .filter(|op| matches!(op.op, WidgetPaintOp::Text(_)))
                .count();
            (visual.paint_window, text_count, Arc::clone(&visual.rows))
        };
        let (start0, end0) = initial_window.expect("paint window populated inside ScrollView");
        assert_eq!(start0, 0);
        assert!(end0 < 40, "expected initial window < 40 rows, got {end0}");
        assert!(initial_texts > 0 && initial_texts < 40);

        // Small scroll within overscan reuses both rows Arc and existing paint_window without mutation.
        context
            .scroll_to(scroll, nana_ui_runtime::ScrollOffset { x: 0.0, y: 30.0 })
            .unwrap();
        context.layout_document(document(), viewport).unwrap();
        {
            let visual = context
                .world()
                .widget_visual_as::<TreeViewVisual>(tree.stable_id())
                .expect("tree visual");
            assert_eq!(visual.paint_window, Some((start0, end0)));
            assert!(Arc::ptr_eq(&rows_ptr_before, &visual.rows));
        }

        context
            .scroll_to(scroll, nana_ui_runtime::ScrollOffset { x: 0.0, y: 2000.0 })
            .unwrap();
        context.layout_document(document(), viewport).unwrap();

        let (scrolled_window, scrolled_texts, rows_ptr_after) = {
            let visual = context
                .world()
                .widget_visual_as::<TreeViewVisual>(tree.stable_id())
                .expect("tree visual");
            let bounds = nana_ui_runtime::__framework::world_component_layout_box(
                context.world(),
                tree.stable_id(),
            )
            .expect("tree bounds");
            let content = nana_ui_runtime::__framework::world_component_content_box(
                context.world(),
                tree.stable_id(),
            )
            .unwrap_or(bounds);
            let style = context
                .world()
                .computed_style(tree.stable_id())
                .expect("tree style");
            let source_style = context
                .world()
                .node_style(tree.stable_id())
                .expect("node style");
            let style_model = context.world().node_style_model(tree.stable_id());
            let theme = context.world().node_theme(tree.stable_id());
            let out = visual.paint(&nana_ui_runtime::scene_contract::WidgetPaintCtx {
                id: tree.stable_id(),
                world: context.world(),
                bounds,
                content,
                style,
                source_style,
                style_model,
                theme,
                chrome_radii: nana_ui_core::ChromeRadii::resolve(
                    style_model.metrics,
                    *theme.recipes().shape(),
                ),
            });
            let text_count = out
                .ops
                .iter()
                .filter(|op| matches!(op.op, WidgetPaintOp::Text(_)))
                .count();
            (visual.paint_window, text_count, Arc::clone(&visual.rows))
        };
        assert!(
            Arc::ptr_eq(&rows_ptr_before, &rows_ptr_after),
            "scrolling must update paint_window in O(1) without rebuilding rows"
        );
        let (start1, end1) = scrolled_window.expect("scrolled window");
        assert!(
            start1 > 20,
            "expected scrolled window start > 20, got {start1}"
        );
        assert!(end1 > start1 && (end1 - start1) < 40);
        assert!(scrolled_texts > 0 && scrolled_texts < 40);

        let full_layout = TreeView::layout(context.world(), tree.stable_id()).expect("full layout");
        let probe_row = &full_layout.rows[100];
        let (hit_index, hit_row) = TreeView::row_at(
            context.world(),
            tree.stable_id(),
            probe_row.bounds.x + 8.0,
            probe_row.bounds.y + probe_row.bounds.height * 0.5,
        )
        .expect("O(1) hit test should resolve row 100");
        assert_eq!(hit_index, 100);
        assert_eq!(hit_row.id, probe_row.id);
        assert_eq!(hit_row.bounds, probe_row.bounds);
    }
}
