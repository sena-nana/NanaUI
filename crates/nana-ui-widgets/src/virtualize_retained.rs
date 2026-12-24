//! Sparse virtual placement, with the same keyed materializer and Runtime authority.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::ops::Range;
use std::sync::Arc;

use nana_ui_core::{LengthSpec, PositionSpec};
use nana_ui_runtime::__framework::{
    VirtualRowCounts, cx_allocate_id, cx_commit_mutations, cx_commit_mutations_ref,
    cx_forget_subtree, cx_install_view, cx_store_view, cx_view_mut, cx_world_note_virtual_list,
    cx_world_note_virtual_rows, world_component_layout_box, world_document_of, world_node_style,
};
use nana_ui_runtime::{
    AppContext, ComponentView, Entity, FrameworkError, List, MutationQueue, ScrollMetrics,
    ScrollOffset, ScrollView, StableNodeId, Stack, Table, TableCell, TableRow, UiWorld,
};

use crate::virtual_list::{
    VirtualListLayout, VirtualListMaterializer, VirtualListWindow, VirtualViewport,
};
use crate::virtual_table::{
    VirtualTableFrozenWindow, VirtualTableLayout, VirtualTableMaterializer, VirtualTableWindow,
};
use crate::virtual_tree::VirtualTreeLayout;

#[cfg(test)]
mod tests;

/// Published list gate state for retained sync.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct VirtualListPublished {
    range: Range<usize>,
    len: usize,
    total_extent: f32,
    activity: HashSet<StableNodeId>,
    fingerprint: u64,
}

/// Published table gate state for retained sync.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct VirtualTablePublished {
    rows: Range<usize>,
    columns: Range<usize>,
    frozen_rows: Range<usize>,
    frozen_columns: Range<usize>,
    row_len: usize,
    column_len: usize,
    row_extent: f32,
    column_extent: f32,
    layout_revision: u64,
    activity: HashSet<StableNodeId>,
    fingerprint: u64,
}

/// Application-owned mapping between visible data keys and retained component
/// entities. Positioned materialization also keeps explicitly retained and active
/// editing items, each under a bounded placement container.
#[derive(Debug)]
pub struct VirtualListItems<K, C: ComponentView> {
    pub(crate) materializer: VirtualListMaterializer<K>,
    pub(crate) entities: HashMap<K, Entity<C>>,
    pub(crate) containers: HashMap<K, Entity<Stack>>,
    pub(crate) ime_owner: Option<StableNodeId>,
    pub(crate) published: Option<VirtualListPublished>,
    pub(crate) measured: bool,
    pub(crate) pending_measure: bool,
    pub(crate) measurements: u64,
    pub(crate) placed_under: Option<(u64, usize)>,
    pub(crate) index_writes_seen: u64,
}

impl<K, C: ComponentView> Default for VirtualListItems<K, C> {
    fn default() -> Self {
        Self {
            materializer: VirtualListMaterializer::default(),
            entities: HashMap::new(),
            containers: HashMap::new(),
            ime_owner: None,
            published: None,
            measured: false,
            pending_measure: false,
            measurements: 0,
            placed_under: None,
            index_writes_seen: 0,
        }
    }
}

impl<K, C> VirtualListItems<K, C>
where
    K: Clone + Eq + Hash,
    C: ComponentView,
{
    pub fn measured() -> Self {
        Self {
            measured: true,
            ..Self::default()
        }
    }

    pub fn pending_measure(&self) -> bool {
        self.pending_measure
    }

    pub fn measurements(&self) -> u64 {
        self.measurements
    }

    pub fn mounted_keys(&self) -> &[K] {
        self.materializer.mounted()
    }

    pub fn entity(&self, key: &K) -> Option<Entity<C>> {
        self.entities.get(key).copied()
    }

    pub(crate) fn publish_list(
        &mut self,
        layout: &VirtualListLayout,
        window: &VirtualListWindow,
        activity: HashSet<StableNodeId>,
        fingerprint: u64,
    ) {
        self.published = Some(VirtualListPublished {
            range: window.range.clone(),
            len: layout.len(),
            total_extent: layout.total_extent(),
            activity,
            fingerprint,
        });
    }

    pub(crate) fn list_range_unchanged(
        &self,
        layout: &VirtualListLayout,
        window: &VirtualListWindow,
        activity: &HashSet<StableNodeId>,
        fingerprint: u64,
    ) -> bool {
        self.published.as_ref().is_some_and(|published| {
            published.range == window.range
                && published.len == layout.len()
                && published.total_extent == layout.total_extent()
                && published.activity == *activity
                && published.fingerprint == fingerprint
        })
    }
}

/// Application-owned visible row/cell identities for a virtual Table. The
/// retained tree contains only the cross-product of the current row and column
/// windows.
#[derive(Debug)]
pub struct VirtualTableItems<R, C> {
    pub(crate) materializer: VirtualTableMaterializer<R, C>,
    pub(crate) rows: HashMap<R, Entity<TableRow>>,
    pub(crate) cells: HashMap<(R, C), Entity<TableCell>>,
    pub(crate) frozen_rows: Vec<Entity<TableRow>>,
    pub(crate) frozen_cells: Vec<Entity<TableCell>>,
    pub(crate) pin_mutations: MutationQueue,
    pub(crate) ime_owner: Option<StableNodeId>,
    pub(crate) published: Option<VirtualTablePublished>,
}

impl<R, C> Default for VirtualTableItems<R, C> {
    fn default() -> Self {
        Self {
            materializer: VirtualTableMaterializer::default(),
            rows: HashMap::new(),
            cells: HashMap::new(),
            frozen_rows: Vec::new(),
            frozen_cells: Vec::new(),
            pin_mutations: MutationQueue::new(),
            ime_owner: None,
            published: None,
        }
    }
}

impl<R, C> VirtualTableItems<R, C>
where
    R: Clone + Eq + Hash,
    C: Clone + Eq + Hash,
{
    pub fn mounted_rows(&self) -> &[R] {
        self.materializer.mounted_rows()
    }

    pub fn mounted_columns(&self) -> &[C] {
        self.materializer.mounted_columns()
    }

    pub fn row_entity(&self, key: &R) -> Option<Entity<TableRow>> {
        self.rows.get(key).copied()
    }

    pub(crate) fn rows(&self) -> impl Iterator<Item = (&R, &Entity<TableRow>)> {
        self.rows.iter()
    }

    pub fn cell_entity(&self, row: &R, column: &C) -> Option<Entity<TableCell>> {
        self.cells.get(&(row.clone(), column.clone())).copied()
    }

    pub(crate) fn publish_table(
        &mut self,
        layout: &VirtualTableLayout,
        pane: &VirtualTableFrozenWindow,
        activity: HashSet<StableNodeId>,
        fingerprint: u64,
    ) {
        self.published = Some(VirtualTablePublished {
            rows: pane.rows.body.range.clone(),
            columns: pane.columns.body.range.clone(),
            frozen_rows: pane.rows.frozen.clone(),
            frozen_columns: pane.columns.frozen.clone(),
            row_len: layout.row_count(),
            column_len: layout.column_count(),
            row_extent: layout.row_layout().total_extent(),
            column_extent: layout.column_layout().total_extent(),
            layout_revision: layout.revision(),
            activity,
            fingerprint,
        });
    }

    pub(crate) fn table_range_unchanged(
        &self,
        layout: &VirtualTableLayout,
        pane: &VirtualTableFrozenWindow,
        activity: &HashSet<StableNodeId>,
        fingerprint: u64,
    ) -> bool {
        self.published.as_ref().is_some_and(|published| {
            published.rows == pane.rows.body.range
                && published.columns == pane.columns.body.range
                && published.frozen_rows == pane.rows.frozen
                && published.frozen_columns == pane.columns.frozen
                && published.row_len == layout.row_count()
                && published.column_len == layout.column_count()
                && published.row_extent == layout.row_layout().total_extent()
                && published.column_extent == layout.column_layout().total_extent()
                && published.layout_revision == layout.revision()
                && published.activity == *activity
                && published.fingerprint == fingerprint
        })
    }
}

/// Application-owned mapping between visible flattened tree keys and retained
/// row entities. Collapsed descendants are not kept in the Runtime tree.
#[derive(Debug)]
pub struct VirtualTreeItems<K, C: ComponentView> {
    pub(crate) items: VirtualListItems<K, C>,
}

impl<K, C: ComponentView> Default for VirtualTreeItems<K, C> {
    fn default() -> Self {
        Self {
            items: VirtualListItems::default(),
        }
    }
}

impl<K, C> VirtualTreeItems<K, C>
where
    K: Clone + Eq + Hash,
    C: ComponentView,
{
    pub fn mounted_keys(&self) -> &[K] {
        self.items.mounted_keys()
    }

    pub fn entity(&self, key: &K) -> Option<Entity<C>> {
        self.items.entity(key)
    }
}

/// Host entry points for retained virtual list synchronization.
pub struct VirtualList;

/// Host entry points for retained virtual table synchronization.
pub struct VirtualTable;

/// Host entry points for retained virtual tree synchronization.
pub struct VirtualTree;

impl VirtualList {
    /// Materialize a positioned content list inside a ScrollView. Each mounted
    /// component has one framework-owned placement container at its logical Y.
    /// The List's height is the full data extent; its width remains caller-owned.
    /// Item content, including editable state and children, is never reprojected
    /// just because its index changes.
    ///
    /// Focus and a previously observed IME owner are retained automatically.
    /// `retained_keys` additionally protects application editing sessions. The
    /// inverse must resolve current data indices; missing or mismatched keys are
    /// released. Selection reads only mounted items, active ancestors and requested
    /// keys; removal uses the framework's existing event-handler cleanup.
    #[allow(clippy::too_many_arguments)]
    pub fn materialize_retained_in<K, C>(
        cx: &mut AppContext,
        list: Entity<List>,
        items: &mut VirtualListItems<K, C>,
        layout: &VirtualListLayout,
        viewport: VirtualViewport,
        retained_keys: &[K],
        key_at: impl FnMut(usize) -> K,
        index_of_key: impl FnMut(&K) -> Option<usize>,
        build: impl FnMut(usize, &K) -> C,
    ) -> Result<VirtualListWindow, FrameworkError>
    where
        K: Clone + Eq + Hash,
        C: ComponentView,
    {
        Self::materialize_retained_with(
            cx,
            list,
            items,
            layout,
            viewport,
            retained_keys,
            key_at,
            index_of_key,
            build,
            |_, _, _, _| Ok(()),
        )
    }

    /// [`Self::materialize_retained_in`] with a mount hook.
    ///
    /// `on_mount` runs once for each row this pass newly created, after the
    /// commit that published it, so it can bind handlers with
    /// [`AppContext::on`] / [`AppContext::observe`]. Rows that scrolled back into an
    /// already-mounted window are not reported again, and a row released by
    /// scrolling away loses its handlers with the node.
    #[allow(clippy::too_many_arguments)]
    pub fn materialize_retained_with<K, C>(
        cx: &mut AppContext,
        list: Entity<List>,
        items: &mut VirtualListItems<K, C>,
        layout: &VirtualListLayout,
        viewport: VirtualViewport,
        retained_keys: &[K],
        key_at: impl FnMut(usize) -> K,
        index_of_key: impl FnMut(&K) -> Option<usize>,
        build: impl FnMut(usize, &K) -> C,
        on_mount: impl FnMut(&mut AppContext, Entity<C>, usize, &K) -> Result<(), FrameworkError>,
    ) -> Result<VirtualListWindow, FrameworkError>
    where
        K: Clone + Eq + Hash,
        C: ComponentView,
    {
        Self::place(
            cx,
            list,
            items,
            layout,
            viewport,
            None,
            retained_keys,
            key_at,
            index_of_key,
            build,
            on_mount,
        )
    }

    /// [`Self::materialize_retained_with`] for a caller that
    /// knows the `data` fingerprint. While it and the row count hold, the
    /// indices the mounted rows were placed at are current: a window over
    /// the same indices -- a measurement moved rows, not the window -- is
    /// placed without looking any key up again.
    #[allow(clippy::too_many_arguments)]
    fn place<K, C>(
        cx: &mut AppContext,
        list: Entity<List>,
        items: &mut VirtualListItems<K, C>,
        layout: &VirtualListLayout,
        viewport: VirtualViewport,
        data: Option<u64>,
        retained_keys: &[K],
        mut key_at: impl FnMut(usize) -> K,
        mut index_of_key: impl FnMut(&K) -> Option<usize>,
        mut build: impl FnMut(usize, &K) -> C,
        mut on_mount: impl FnMut(&mut AppContext, Entity<C>, usize, &K) -> Result<(), FrameworkError>,
    ) -> Result<VirtualListWindow, FrameworkError>
    where
        K: Clone + Eq + Hash,
        C: ComponentView,
    {
        let mut content = cx.read(list, Clone::clone)?;
        let root = cx
            .world()
            .node(list.stable_id())
            .ok_or(FrameworkError::MissingView(list.stable_id()))?;
        // Localized text resolved under the list counts as virtual rows.
        cx_world_note_virtual_list(cx, list.stable_id());
        let mounted = items.materializer.mounted();
        let owned = items
            .containers
            .iter()
            .map(|(key, entity)| (entity.stable_id(), key))
            .collect::<HashMap<_, _>>();
        if mounted.len() != items.entities.len()
            || mounted.len() != items.containers.len()
            || owned.len() != mounted.len()
            || root.children.len() != owned.len()
            || root.children.iter().any(|id| !owned.contains_key(id))
        {
            return Err(FrameworkError::InvalidVirtualization);
        }
        for key in mounted {
            let container = items
                .containers
                .get(key)
                .ok_or(FrameworkError::InvalidVirtualization)?;
            let entity = items
                .entities
                .get(key)
                .ok_or(FrameworkError::InvalidVirtualization)?;
            if cx.world().node(container.stable_id()).is_none_or(|node| {
                node.parent != Some(list.stable_id()) || node.children != [entity.stable_id()]
            }) || cx
                .world()
                .node(entity.stable_id())
                .is_none_or(|node| node.parent != Some(container.stable_id()))
                || cx.read(*container, |_| ()).is_err()
                || cx.read(*entity, |_| ()).is_err()
            {
                return Err(FrameworkError::InvalidVirtualization);
            }
        }

        // Every logical row the pass looks up, by index or by key.
        let scanned = Cell::new(0usize);
        let mut key_at = |index: usize| {
            scanned.set(scanned.get() + 1);
            key_at(index)
        };
        let mut index_of_key = |key: &K| {
            scanned.set(scanned.get() + 1);
            index_of_key(key)
        };
        let focused = cx.world().focused(root.document);
        let ime_owner = focused
            .filter(|id| cx.world().ime(*id).is_some())
            .or_else(|| items.ime_owner.filter(|id| cx.world().ime(*id).is_some()));
        let activity = activity_items(
            cx.world(),
            list.stable_id(),
            owned.keys().copied(),
            focused,
            ime_owner,
        );
        let mut active = retained_keys.to_vec();
        for target in [focused, ime_owner].into_iter().flatten() {
            let mut current = Some(target);
            while let Some(id) = current {
                if id == list.stable_id() {
                    break;
                }
                if let Some(key) = owned.get(&id) {
                    active.push((*key).clone());
                    break;
                }
                current = cx.world().parent_id(id);
            }
        }
        let retained = active
            .iter()
            .collect::<HashSet<_>>()
            .into_iter()
            .filter_map(|key| {
                let index = index_of_key(key)?;
                (index < layout.len() && key_at(index) == *key).then_some(index)
            })
            .collect::<Vec<_>>();
        let placed_under = data.map(|fingerprint| (fingerprint, layout.len()));
        let window = layout.window_for(viewport);
        let unchanged = placed_under
            .filter(|current| items.placed_under == Some(*current))
            .and_then(|_| {
                let indices = layout
                    .retained_ranges(&window, retained.iter().copied())
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>();
                items
                    .materializer
                    .prepare_unchanged(window.clone(), &indices)
            });
        let plan = match unchanged {
            Some(plan) => plan,
            None => items
                .materializer
                .prepare_retained_window(layout, window, retained.iter().copied(), &mut key_at)
                .map_err(|_| FrameworkError::InvalidVirtualization)?,
        };

        let mut mutations = MutationQueue::new();
        let mut next_entities = items.entities.clone();
        let mut next_containers = items.containers.clone();
        let mut removed = HashSet::new();
        for key in &plan.unmounts {
            let id = items.containers[key].stable_id();
            let mut stack = vec![id];
            while let Some(id) = stack.pop() {
                let node = cx
                    .world()
                    .node(id)
                    .ok_or(FrameworkError::InvalidVirtualization)?;
                stack.extend(node.children);
                removed.insert(id);
            }
            mutations.despawn_subtree(id);
            next_entities.remove(key);
            next_containers.remove(key);
        }
        let mut staged_items = Vec::new();
        // Items created by this pass, reported to `on_mount` after the commit.
        let mut mounted_now: Vec<(StableNodeId, usize, K)> = Vec::new();
        let mut staged_containers = Vec::new();
        // Existing rows whose placement moved. Their views share the authored
        // layout arc after commit so a later reproject does not restore the
        // previous top.
        let mut patched_containers = Vec::new();
        // Rows given a new imposed height, which lay out again at it.
        let mut remeasured = 0;
        for (&index, key) in plan.indices.iter().zip(&plan.order) {
            let top = layout.extent(0..index);
            let height = layout.extent(index..index + 1);
            // A measured row sizes to its content; its extent is read back
            // after layout instead of imposed on it.
            let imposed_height = (!items.measured).then_some(height);
            if let Some(entity) = next_containers.get(key).copied() {
                let (top_held, height_held) = world_node_style(cx.world(), entity.stable_id())
                    .map_or((false, false), |style| {
                        placement_held(style.layout.as_ref(), top, imposed_height)
                    });
                if !(top_held && height_held) {
                    mutations.patch_placement(entity.stable_id(), top, imposed_height);
                    patched_containers.push(entity.stable_id());
                    items.pending_measure |= items.measured;
                    remeasured += usize::from(!height_held);
                }
            } else {
                let container = placement_container(top, imposed_height);
                items.pending_measure |= items.measured;
                let component = build(index, key);
                let container_id = cx_allocate_id(cx);
                let item_id = cx_allocate_id(cx);
                mounted_now.push((item_id, index, key.clone()));
                mutations.create(container_id, root.document, container.node_kind());
                container.project(container_id, cx.world(), &mut mutations);
                mutations.create(item_id, root.document, component.node_kind());
                component.project(item_id, cx.world(), &mut mutations);
                mutations.insert(container_id, item_id, None);
                next_containers.insert(key.clone(), Entity::from_stable_id(container_id));
                next_entities.insert(key.clone(), Entity::from_stable_id(item_id));
                staged_containers.push((container_id, container));
                staged_items.push((item_id, component));
            }
        }
        let desired = plan
            .order
            .iter()
            .map(|key| next_containers[key].stable_id())
            .collect::<Vec<_>>();
        if desired != root.children {
            for id in desired {
                mutations.insert(list.stable_id(), id, None);
            }
        }
        let content_layout = Arc::make_mut(&mut content.style.layout);
        // The rows are absolute: the content box they stand in is their
        // containing block.
        if !content_layout.position.establishes_containing_block() {
            content_layout.position = PositionSpec::Relative;
        }
        content_layout.height = Some(LengthSpec::Px(layout.total_extent()));
        content_layout.min_height = content_layout.height;
        content_layout.max_height = content_layout.height;
        content_layout.flex_shrink = Some(0.0);
        let (restyled, extent_moved) = cx.read(list, |old| {
            (
                old.style.layout != content.style.layout,
                old.style.layout.height != content.style.layout.height,
            )
        })?;
        if restyled {
            content.project(list.stable_id(), cx.world(), &mut mutations);
        }
        let repositioned = patched_containers.len();

        // Publish external identities and component data only after atomic commit.
        if !mutations.is_empty() {
            cx_commit_mutations(cx, mutations)?;
        }
        if !removed.is_empty() {
            // Everything a despawned row owned goes with it: handlers,
            // views, and the scopes and bindings of a row built as a view.
            cx_forget_subtree(cx, &removed);
        }
        cx_store_view(cx, list.stable_id(), content);
        for (id, component) in staged_items {
            cx_install_view(cx, id, component);
        }
        for (id, container) in staged_containers {
            cx_install_view(cx, id, container);
        }
        for id in patched_containers {
            let Some(layout) =
                world_node_style(cx.world(), id).map(|style| Arc::clone(&style.layout))
            else {
                continue;
            };
            if let Some(stack) = cx_view_mut::<Stack>(cx, id) {
                use nana_ui_runtime::view::StyledComponent;
                stack.node_style_mut().layout = layout;
            }
        }
        items.entities = next_entities;
        items.containers = next_containers;
        items.ime_owner = ime_owner.or(focused).filter(|id| !removed.contains(id));
        let window = plan.window.clone();
        items
            .materializer
            .commit(plan)
            .map_err(|_| FrameworkError::InvalidVirtualization)?;
        items.publish_list(layout, &window, activity, 0);
        items.placed_under = placed_under;
        // Row index writes since the list last placed its rows: its own
        // measurements, and the caller's inserts, removals and measurements.
        // A layout younger than the one last seen counts all it holds.
        let touched = layout.index_entries_touched();
        let index_writes = touched
            .checked_sub(items.index_writes_seen)
            .unwrap_or(touched);
        items.index_writes_seen = touched;
        cx_world_note_virtual_rows(
            cx,
            VirtualRowCounts {
                prefix_index_updates: usize::try_from(index_writes).unwrap_or(usize::MAX),
                rows_remeasured: remeasured,
                rows_repositioned: repositioned,
                logical_rows_scanned: scanned.get(),
                scroll_extent_updates: usize::from(extent_moved),
                rows_materialized: mounted_now.len(),
                ..VirtualRowCounts::default()
            },
        );
        for (id, index, key) in mounted_now {
            on_mount(cx, Entity::from_stable_id(id), index, &key)?;
        }
        Ok(window)
    }

    /// Range-gated list sync from the ScrollView offset. Call from a frame hook;
    /// data and retained-key changes are represented by `fingerprint`.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_retained_in<K, C>(
        cx: &mut AppContext,
        scroll: Entity<ScrollView>,
        list: Entity<List>,
        items: &mut VirtualListItems<K, C>,
        layout: &VirtualListLayout,
        overscan: f32,
        fingerprint: u64,
        retained_keys: &[K],
        key_at: impl FnMut(usize) -> K,
        index_of_key: impl FnMut(&K) -> Option<usize>,
        build: impl FnMut(usize, &K) -> C,
    ) -> Result<VirtualListWindow, FrameworkError>
    where
        K: Clone + Eq + Hash,
        C: ComponentView,
    {
        Self::sync_retained_with(
            cx,
            scroll,
            list,
            items,
            layout,
            overscan,
            fingerprint,
            retained_keys,
            key_at,
            index_of_key,
            build,
            |_, _, _, _| Ok(()),
        )
    }

    /// Range-gated list sync with a post-commit mount hook.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_retained_with<K, C>(
        cx: &mut AppContext,
        scroll: Entity<ScrollView>,
        list: Entity<List>,
        items: &mut VirtualListItems<K, C>,
        layout: &VirtualListLayout,
        overscan: f32,
        fingerprint: u64,
        retained_keys: &[K],
        key_at: impl FnMut(usize) -> K,
        index_of_key: impl FnMut(&K) -> Option<usize>,
        build: impl FnMut(usize, &K) -> C,
        on_mount: impl FnMut(&mut AppContext, Entity<C>, usize, &K) -> Result<(), FrameworkError>,
    ) -> Result<VirtualListWindow, FrameworkError>
    where
        K: Clone + Eq + Hash,
        C: ComponentView,
    {
        Self::sync_retained_at(
            cx,
            scroll,
            list,
            items,
            layout,
            overscan,
            None,
            fingerprint,
            retained_keys,
            key_at,
            index_of_key,
            build,
            on_mount,
        )
    }

    /// [`Self::sync_retained_with`], placing the window at
    /// `at` (the list's own offset) instead of the one the ScrollView holds:
    /// the caller is about to scroll there, and the ScrollView may not reach
    /// it until the next layout gives it the list's new extent.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sync_retained_at<K, C>(
        cx: &mut AppContext,
        scroll: Entity<ScrollView>,
        list: Entity<List>,
        items: &mut VirtualListItems<K, C>,
        layout: &VirtualListLayout,
        overscan: f32,
        at: Option<f32>,
        fingerprint: u64,
        retained_keys: &[K],
        key_at: impl FnMut(usize) -> K,
        index_of_key: impl FnMut(&K) -> Option<usize>,
        build: impl FnMut(usize, &K) -> C,
        on_mount: impl FnMut(&mut AppContext, Entity<C>, usize, &K) -> Result<(), FrameworkError>,
    ) -> Result<VirtualListWindow, FrameworkError>
    where
        K: Clone + Eq + Hash,
        C: ComponentView,
    {
        let mut viewport = Self::viewport(cx, scroll, list, overscan)?;
        if let Some(at) = at {
            viewport.offset[1] = at.max(0.0);
        }
        Self::sync_in_viewport(
            cx,
            list,
            items,
            layout,
            viewport,
            fingerprint,
            retained_keys,
            key_at,
            index_of_key,
            build,
            on_mount,
        )
    }

    /// The range gate and commit of [`Self::sync_retained_with`]
    /// against a viewport the caller already read from the ScrollView.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sync_in_viewport<K, C>(
        cx: &mut AppContext,
        list: Entity<List>,
        items: &mut VirtualListItems<K, C>,
        layout: &VirtualListLayout,
        viewport: VirtualViewport,
        fingerprint: u64,
        retained_keys: &[K],
        key_at: impl FnMut(usize) -> K,
        index_of_key: impl FnMut(&K) -> Option<usize>,
        build: impl FnMut(usize, &K) -> C,
        on_mount: impl FnMut(&mut AppContext, Entity<C>, usize, &K) -> Result<(), FrameworkError>,
    ) -> Result<VirtualListWindow, FrameworkError>
    where
        K: Clone + Eq + Hash,
        C: ComponentView,
    {
        let window = layout.window_for(viewport);
        let activity = Self::activity(cx.world(), list, items)?;
        if items.list_range_unchanged(layout, &window, &activity, fingerprint) {
            return Ok(window);
        }
        let result = Self::place(
            cx,
            list,
            items,
            layout,
            viewport,
            Some(fingerprint),
            retained_keys,
            key_at,
            index_of_key,
            build,
            on_mount,
        );
        if result.is_ok() {
            items.publish_list(layout, &window, activity, fingerprint);
        }
        result
    }

    /// [`Self::sync_retained_with`] for rows that size to their
    /// content ([`VirtualListItems::measured`]).
    ///
    /// Before placing the window it reads every mounted row's height from the
    /// last layout pass into `layout`, keeping the row at the top of the
    /// viewport where it is: a row above it that measured taller moves the
    /// scroll offset by the difference instead of pushing the content down.
    /// Rows mounted by this call are measured by the next one; while
    /// [`VirtualListItems::pending_measure`] holds, request another frame.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_measured_with<K, C>(
        cx: &mut AppContext,
        scroll: Entity<ScrollView>,
        list: Entity<List>,
        items: &mut VirtualListItems<K, C>,
        layout: &mut VirtualListLayout,
        overscan: f32,
        fingerprint: u64,
        retained_keys: &[K],
        key_at: impl FnMut(usize) -> K,
        index_of_key: impl FnMut(&K) -> Option<usize>,
        build: impl FnMut(usize, &K) -> C,
        on_mount: impl FnMut(&mut AppContext, Entity<C>, usize, &K) -> Result<(), FrameworkError>,
    ) -> Result<VirtualListWindow, FrameworkError>
    where
        K: Clone + Eq + Hash,
        C: ComponentView,
    {
        Self::sync_measured_at(
            cx,
            scroll,
            list,
            items,
            layout,
            overscan,
            None,
            fingerprint,
            retained_keys,
            key_at,
            index_of_key,
            build,
            on_mount,
        )
        .map(|(window, _)| window)
    }

    /// [`Self::sync_measured_with`] with the window at `at`,
    /// the list's own offset the caller is about to scroll to (see
    /// [`Self::sync_retained_at`]). Measuring keeps the row at
    /// the top of that offset where it is, so it may move: the offset the
    /// window was placed at comes back with it, for the caller to scroll to.
    /// With no `at`, the ScrollView's offset is moved here as before.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sync_measured_at<K, C>(
        cx: &mut AppContext,
        scroll: Entity<ScrollView>,
        list: Entity<List>,
        items: &mut VirtualListItems<K, C>,
        layout: &mut VirtualListLayout,
        overscan: f32,
        at: Option<f32>,
        fingerprint: u64,
        retained_keys: &[K],
        key_at: impl FnMut(usize) -> K,
        mut index_of_key: impl FnMut(&K) -> Option<usize>,
        build: impl FnMut(usize, &K) -> C,
        on_mount: impl FnMut(&mut AppContext, Entity<C>, usize, &K) -> Result<(), FrameworkError>,
    ) -> Result<(VirtualListWindow, f32), FrameworkError>
    where
        K: Clone + Eq + Hash,
        C: ComponentView,
    {
        if !items.measured {
            return Err(FrameworkError::InvalidVirtualization);
        }
        let mut viewport = Self::viewport(cx, scroll, list, overscan)?;
        if let Some(at) = at {
            viewport.offset[1] = at.max(0.0);
        }
        let before = viewport.offset[1];
        let mut unmeasured = false;
        let mut counts = VirtualRowCounts::default();
        // Rows sit at the indices they were placed at while the data they
        // were placed under holds; otherwise each is looked up again.
        let trusted = items.placed_under == Some((fingerprint, layout.len()));
        let placed = items.materializer.mounted_indices();
        for (at, key) in items.materializer.mounted().iter().enumerate() {
            let index = match placed.get(at) {
                Some(&index) if trusted => index,
                _ => {
                    let Some(index) = index_of_key(key) else {
                        continue;
                    };
                    index
                }
            };
            match items
                .containers
                .get(key)
                .and_then(|container| world_component_layout_box(cx.world(), container.stable_id()))
            {
                Some(bounds) if bounds.height > 0.0 => {
                    if layout.measure_anchored(index, bounds.height, &mut viewport) {
                        counts.metric_updates += 1;
                        counts.rows_remeasured += 1;
                    }
                }
                _ => unmeasured = true,
            }
        }
        cx_world_note_virtual_rows(cx, counts);
        if counts.metric_updates > 0 {
            // Rows move with the new extents even when the window is the same.
            items.published = None;
            items.measurements = items.measurements.wrapping_add(1);
        }
        if at.is_none() && viewport.offset[1] != before {
            let current = cx
                .world()
                .scroll_offset(scroll.stable_id())
                .unwrap_or_default();
            let mut mutations = MutationQueue::new();
            mutations.set_scroll_offset(
                scroll.stable_id(),
                ScrollOffset {
                    x: current.x,
                    y: current.y + (viewport.offset[1] - before),
                },
            );
            cx_commit_mutations(cx, mutations)?;
            // The world clamps the offset to the extent it knows, so the
            // window follows the offset it actually kept.
            viewport = Self::viewport(cx, scroll, list, overscan)?;
        }
        items.pending_measure = unmeasured;
        let offset = viewport.offset[1];
        Self::sync_in_viewport(
            cx,
            list,
            items,
            layout,
            viewport,
            fingerprint,
            retained_keys,
            key_at,
            index_of_key,
            build,
            on_mount,
        )
        .map(|window| (window, offset))
    }

    fn activity<K, C>(
        world: &UiWorld,
        list: Entity<List>,
        items: &VirtualListItems<K, C>,
    ) -> Result<HashSet<StableNodeId>, FrameworkError>
    where
        K: Clone + Eq + Hash,
        C: ComponentView,
    {
        let document = world
            .node(list.stable_id())
            .ok_or(FrameworkError::MissingView(list.stable_id()))?
            .document;
        let focused = world.focused(document);
        let ime = virtual_ime_target(world, focused, items.ime_owner);
        Ok(activity_items(
            world,
            list.stable_id(),
            items.containers.values().map(|entity| entity.stable_id()),
            focused,
            ime,
        ))
    }

    /// The part of `scroll`'s viewport that falls on `list`, in the list's
    /// own coordinates. A list need not be the whole scroll content: one below
    /// a page header starts that far down, and only the rows under the
    /// visible part of the viewport are its window. Before the first layout
    /// pass the list is taken to start at the content's top.
    pub(crate) fn viewport(
        cx: &AppContext,
        scroll: Entity<ScrollView>,
        list: Entity<List>,
        overscan: f32,
    ) -> Result<VirtualViewport, FrameworkError> {
        let mut viewport = virtual_viewport_from_scroll(cx, scroll, [0.0, overscan])?;
        let start = match (
            world_component_layout_box(cx.world(), list.stable_id()),
            world_component_layout_box(cx.world(), scroll.stable_id()),
        ) {
            // Layout boxes are unscrolled, so this is where the list sits in
            // the scroll content, padding and preceding siblings included.
            (Some(list), Some(scroll)) => list.y - scroll.y,
            _ => 0.0,
        };
        let top = viewport.offset[1] - start;
        // A list starting below the viewport's top sees only the rest of it.
        viewport.offset[1] = top.max(0.0);
        viewport.extent[1] = (viewport.extent[1] + top.min(0.0)).max(0.0);
        Ok(viewport)
    }
}

impl VirtualTable {
    /// Materialize both axes, frozen prefixes and active cells in one commit.
    /// Table/row/cell positioning is managed by this entry; nested editor content
    /// remains application-owned. Missing keys end retention. Frozen cells use
    /// the Surface token when no explicit background is supplied.
    #[allow(clippy::too_many_arguments)]
    pub fn materialize_retained_in<R, C>(
        cx: &mut AppContext,
        table: Entity<Table>,
        items: &mut VirtualTableItems<R, C>,
        layout: &VirtualTableLayout,
        viewport: VirtualViewport,
        frozen: [usize; 2],
        retained_cells: &[(R, C)],
        mut row_key_at: impl FnMut(usize) -> R,
        mut row_index_of_key: impl FnMut(&R) -> Option<usize>,
        mut column_key_at: impl FnMut(usize) -> C,
        mut column_index_of_key: impl FnMut(&C) -> Option<usize>,
        build_row: impl FnMut(usize, &R) -> TableRow,
        build_cell: impl FnMut(usize, &R, usize, &C) -> TableCell,
    ) -> Result<VirtualTableWindow, FrameworkError>
    where
        R: Clone + Eq + Hash,
        C: Clone + Eq + Hash,
    {
        let viewport = clamp_virtual_table_viewport(layout, viewport);
        cx.read(table, |_| ())?;
        let document = cx
            .world()
            .node(table.stable_id())
            .ok_or(FrameworkError::MissingView(table.stable_id()))?
            .document;
        // Localized text resolved under the table counts as virtual rows.
        cx_world_note_virtual_list(cx, table.stable_id());
        let focused = cx.world().focused(document);
        let ime = focused
            .filter(|id| cx.world().ime(*id).is_some())
            .or_else(|| items.ime_owner.filter(|id| cx.world().ime(*id).is_some()));
        let cell_keys = items
            .cells
            .iter()
            .map(|(key, entity)| (entity.stable_id(), key))
            .collect::<HashMap<_, _>>();
        let mut active = retained_cells.iter().cloned().collect::<HashSet<_>>();
        for target in [focused, ime].into_iter().flatten() {
            let mut current = Some(target);
            while let Some(id) = current {
                if id == table.stable_id() {
                    break;
                }
                if let Some(key) = cell_keys.get(&id) {
                    active.insert((*key).clone());
                    break;
                }
                current = cx.world().parent_id(id);
            }
        }
        let mut rows = Vec::new();
        let mut columns = Vec::new();
        for (row, column) in active {
            if let (Some(r), Some(c)) = (row_index_of_key(&row), column_index_of_key(&column))
                && r < layout.row_count()
                && c < layout.column_count()
                && row_key_at(r) == row
                && column_key_at(c) == column
            {
                rows.push(r);
                columns.push(c);
            }
        }
        let plan = items
            .materializer
            .prepare_retained(
                layout,
                viewport,
                frozen,
                rows,
                columns,
                row_key_at,
                column_key_at,
            )
            .map_err(|_| FrameworkError::InvalidVirtualization)?;
        let activity = activity_items(
            cx.world(),
            table.stable_id(),
            cell_keys.keys().copied(),
            focused,
            ime,
        );
        let window = Self::commit(
            cx,
            table,
            items,
            plan,
            Some((layout, viewport, frozen)),
            build_row,
            build_cell,
        )?;
        items.ime_owner = ime.or(focused).filter(|id| cx.world().contains(*id));
        items.publish_table(
            layout,
            &layout.window_with_frozen(viewport, frozen),
            activity,
            0,
        );
        Ok(window)
    }

    /// Range-gated table sync from the ScrollView offset. Frozen transforms are
    /// updated on an unchanged window when the offset changes.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_retained_in<R, C>(
        cx: &mut AppContext,
        scroll: Entity<ScrollView>,
        table: Entity<Table>,
        items: &mut VirtualTableItems<R, C>,
        layout: &VirtualTableLayout,
        overscan: [f32; 2],
        fingerprint: u64,
        frozen: [usize; 2],
        retained_cells: &[(R, C)],
        row_key_at: impl FnMut(usize) -> R,
        row_index_of_key: impl FnMut(&R) -> Option<usize>,
        column_key_at: impl FnMut(usize) -> C,
        column_index_of_key: impl FnMut(&C) -> Option<usize>,
        build_row: impl FnMut(usize, &R) -> TableRow,
        build_cell: impl FnMut(usize, &R, usize, &C) -> TableCell,
    ) -> Result<VirtualTableWindow, FrameworkError>
    where
        R: Clone + Eq + Hash,
        C: Clone + Eq + Hash,
    {
        let viewport =
            clamp_virtual_table_viewport(layout, Self::viewport(cx, scroll, table, overscan)?);
        let pane = layout.window_with_frozen(viewport, frozen);
        let activity = Self::activity(cx.world(), table, items)?;
        if items.table_range_unchanged(layout, &pane, &activity, fingerprint) {
            if frozen != [0, 0] {
                Self::pin_frozen(cx, items, viewport)?;
            }
            return Ok(VirtualTableWindow {
                rows: pane.rows.body,
                columns: pane.columns.body,
            });
        }
        let result = Self::materialize_retained_in(
            cx,
            table,
            items,
            layout,
            viewport,
            frozen,
            retained_cells,
            row_key_at,
            row_index_of_key,
            column_key_at,
            column_index_of_key,
            build_row,
            build_cell,
        );
        if result.is_ok() {
            let pane = layout.window_with_frozen(viewport, frozen);
            items.publish_table(layout, &pane, activity, fingerprint);
        }
        result
    }

    fn activity<R, C>(
        world: &UiWorld,
        table: Entity<Table>,
        items: &VirtualTableItems<R, C>,
    ) -> Result<HashSet<StableNodeId>, FrameworkError>
    where
        R: Clone + Eq + Hash,
        C: Clone + Eq + Hash,
    {
        // Asked on every sync, so it allocates nothing unless a cell is
        // active: the document comes without a node snapshot, and a cell is
        // told by where it sits (a row's child under the table; commits
        // keep exactly those) instead of a set of every mounted cell.
        let document = world_document_of(world, table.stable_id())
            .ok_or(FrameworkError::MissingView(table.stable_id()))?;
        let focused = world.focused(document);
        let ime = virtual_ime_target(world, focused, items.ime_owner);
        let mut activity = HashSet::new();
        for target in [focused, ime].into_iter().flatten() {
            let mut current = Some(target);
            while let Some(id) = current {
                if id == table.stable_id() {
                    break;
                }
                let parent = world.parent_id(id);
                if parent.and_then(|row| world.parent_id(row)) == Some(table.stable_id()) {
                    activity.insert(id);
                    break;
                }
                current = parent;
            }
        }
        Ok(activity)
    }

    /// The part of `scroll`'s viewport that falls on `table`, in the table's
    /// own coordinates.
    pub(crate) fn viewport(
        cx: &AppContext,
        scroll: Entity<ScrollView>,
        table: Entity<Table>,
        overscan: [f32; 2],
    ) -> Result<VirtualViewport, FrameworkError> {
        let mut viewport = virtual_viewport_from_scroll(cx, scroll, overscan)?;
        let (start_x, start_y) = match (
            world_component_layout_box(cx.world(), table.stable_id()),
            world_component_layout_box(cx.world(), scroll.stable_id()),
        ) {
            (Some(table), Some(scroll)) => (table.x - scroll.x, table.y - scroll.y),
            _ => (0.0, 0.0),
        };
        let left = viewport.offset[0] - start_x;
        viewport.offset[0] = left.max(0.0);
        viewport.extent[0] = (viewport.extent[0] + left.min(0.0)).max(0.0);
        let top = viewport.offset[1] - start_y;
        viewport.offset[1] = top.max(0.0);
        viewport.extent[1] = (viewport.extent[1] + top.min(0.0)).max(0.0);
        Ok(viewport)
    }

    fn pin_frozen<R, C>(
        cx: &mut AppContext,
        items: &mut VirtualTableItems<R, C>,
        viewport: VirtualViewport,
    ) -> Result<(), FrameworkError>
    where
        R: Clone + Eq + Hash,
        C: Clone + Eq + Hash,
    {
        items.pin_mutations.clear();
        for &entity in &items.frozen_rows {
            let Some(transform) = cx
                .read(entity, |row| row.style.layout.transforms.transform)?
                .filter(|transform| transform.f != viewport.offset[1])
            else {
                continue;
            };
            let next = nana_ui_core::PaintTransform {
                f: viewport.offset[1],
                ..transform
            };
            if let Some(view) = cx_view_mut::<TableRow>(cx, entity.stable_id()) {
                Arc::make_mut(&mut view.style.layout).transforms.transform = Some(next);
            }
            items
                .pin_mutations
                .patch_transform(entity.stable_id(), Some(next));
        }
        for &entity in &items.frozen_cells {
            let Some(transform) = cx
                .read(entity, |cell| cell.style.layout.transforms.transform)?
                .filter(|transform| transform.e != viewport.offset[0])
            else {
                continue;
            };
            let next = nana_ui_core::PaintTransform {
                e: viewport.offset[0],
                ..transform
            };
            if let Some(view) = cx_view_mut::<TableCell>(cx, entity.stable_id()) {
                Arc::make_mut(&mut view.style.layout).transforms.transform = Some(next);
            }
            items
                .pin_mutations
                .patch_transform(entity.stable_id(), Some(next));
        }
        if items.pin_mutations.is_empty() {
            return Ok(());
        }
        cx_commit_mutations_ref(cx, &items.pin_mutations)?;
        Ok(())
    }
}

impl VirtualTree {
    /// Positioned virtualization over only the tree's expanded row sequence.
    #[allow(clippy::too_many_arguments)]
    pub fn materialize_retained_in<K, C>(
        cx: &mut AppContext,
        tree: Entity<List>,
        items: &mut VirtualTreeItems<K, C>,
        layout: &VirtualTreeLayout,
        viewport: VirtualViewport,
        retained_keys: &[K],
        key_at: impl FnMut(usize) -> K,
        index_of_key: impl FnMut(&K) -> Option<usize>,
        build: impl FnMut(usize, &K) -> C,
    ) -> Result<VirtualListWindow, FrameworkError>
    where
        K: Clone + Eq + Hash,
        C: ComponentView,
    {
        VirtualList::materialize_retained_in(
            cx,
            tree,
            &mut items.items,
            layout.row_layout(),
            viewport,
            retained_keys,
            key_at,
            index_of_key,
            build,
        )
    }

    /// Range-gated sync over a tree's expanded row sequence.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_retained_in<K, C>(
        cx: &mut AppContext,
        scroll: Entity<ScrollView>,
        tree: Entity<List>,
        items: &mut VirtualTreeItems<K, C>,
        layout: &VirtualTreeLayout,
        overscan: f32,
        fingerprint: u64,
        retained_keys: &[K],
        key_at: impl FnMut(usize) -> K,
        index_of_key: impl FnMut(&K) -> Option<usize>,
        build: impl FnMut(usize, &K) -> C,
    ) -> Result<VirtualListWindow, FrameworkError>
    where
        K: Clone + Eq + Hash,
        C: ComponentView,
    {
        VirtualList::sync_retained_in(
            cx,
            scroll,
            tree,
            &mut items.items,
            layout.row_layout(),
            overscan,
            fingerprint,
            retained_keys,
            key_at,
            index_of_key,
            build,
        )
    }
}

fn virtual_ime_target(
    world: &UiWorld,
    focused: Option<StableNodeId>,
    stored: Option<StableNodeId>,
) -> Option<StableNodeId> {
    focused
        .filter(|id| world.ime(*id).is_some())
        .or_else(|| stored.filter(|id| world.ime(*id).is_some()))
}

fn activity_items(
    world: &UiWorld,
    root: StableNodeId,
    owned: impl IntoIterator<Item = StableNodeId>,
    focused: Option<StableNodeId>,
    ime: Option<StableNodeId>,
) -> HashSet<StableNodeId> {
    let owned = owned.into_iter().collect::<HashSet<_>>();
    [focused, ime]
        .into_iter()
        .flatten()
        .filter_map(|target| {
            let mut current = Some(target);
            while let Some(id) = current {
                if id == root {
                    break;
                }
                if owned.contains(&id) {
                    return Some(id);
                }
                current = world.parent_id(id);
            }
            None
        })
        .collect()
}

fn virtual_viewport_from_scroll(
    cx: &AppContext,
    scroll: Entity<ScrollView>,
    overscan: [f32; 2],
) -> Result<VirtualViewport, FrameworkError> {
    cx.read(scroll, |_| ())?;
    let offset = cx
        .world()
        .scroll_offset(scroll.stable_id())
        .unwrap_or_default();
    let bounds = world_component_layout_box(cx.world(), scroll.stable_id());
    let metrics = cx.world().scroll_metrics(scroll.stable_id());
    let width = bounds
        .and_then(|bounds| (bounds.width > 0.0).then_some(bounds.width))
        .or_else(|| metrics.map(|metrics| metrics.viewport_width))
        .unwrap_or(0.0)
        .max(0.0);
    let height = bounds
        .and_then(|bounds| (bounds.height > 0.0).then_some(bounds.height))
        .or_else(|| metrics.map(|metrics| metrics.viewport_height))
        .unwrap_or(0.0)
        .max(0.0);
    // Virtual content is indexed from the scrolling area's left / top
    // edge. That is the offset itself, except on an axis starting at the
    // right / bottom, whose offsets run negative from its origin there.
    let origin = metrics.map_or_else(ScrollOffset::default, ScrollMetrics::min_offset);
    Ok(VirtualViewport {
        offset: [offset.x - origin.x, offset.y - origin.y],
        extent: [width, height],
        overscan,
    })
}

fn placement_container(top: f32, height: Option<f32>) -> Stack {
    Stack::column(0.0).style(nana_ui_runtime::NodeStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            position: PositionSpec::Absolute,
            offset_top: Some(LengthSpec::Px(top)),
            offset_left: Some(LengthSpec::Px(0.0)),
            width: Some(LengthSpec::Percent(100.0)),
            height: height.map(LengthSpec::Px),
            flex_shrink: Some(0.0),
            ..Default::default()
        }),
        ..Default::default()
    })
}

/// Whether a placement container already sits at `top`, and already has
/// `height` imposed (or none, for a row that sizes to its content).
fn placement_held(
    layout: &nana_ui_core::LayoutStyle,
    top: f32,
    height: Option<f32>,
) -> (bool, bool) {
    let top_matches = matches!(
        layout.offset_top,
        Some(LengthSpec::Px(current)) if current.to_bits() == top.to_bits()
    );
    let height_matches = match (layout.height, height) {
        (None, None) => true,
        (Some(LengthSpec::Px(current)), Some(next)) => current.to_bits() == next.to_bits(),
        _ => false,
    };
    (top_matches, height_matches)
}

fn clamp_virtual_table_viewport(
    layout: &VirtualTableLayout,
    mut viewport: VirtualViewport,
) -> VirtualViewport {
    for (axis, total) in [
        layout.column_layout().total_extent(),
        layout.row_layout().total_extent(),
    ]
    .into_iter()
    .enumerate()
    {
        let extent = viewport.extent[axis];
        viewport.extent[axis] = if extent.is_finite() {
            extent.max(0.0)
        } else {
            0.0
        };
        let offset = viewport.offset[axis];
        viewport.offset[axis] = if offset.is_finite() {
            offset
                .max(0.0)
                .min((total - viewport.extent[axis]).max(0.0))
        } else {
            0.0
        };
    }
    viewport
}

pub(super) fn position_table_row(
    row: &mut TableRow,
    layout: &VirtualTableLayout,
    viewport: VirtualViewport,
    frozen: [usize; 2],
    index: usize,
) {
    let style = Arc::make_mut(&mut row.style.layout);
    style.position = PositionSpec::Absolute;
    style.offset_top = Some(LengthSpec::Px(layout.row_layout().extent(0..index)));
    style.offset_left = Some(LengthSpec::Px(0.0));
    style.width = Some(LengthSpec::Px(layout.column_layout().total_extent()));
    style.height = Some(LengthSpec::Px(layout.row_layout().extent(index..index + 1)));
    style.flex_shrink = Some(0.0);
    style.z_index = Some(if index < frozen[1] { 2 } else { 0 });
    if index < frozen[1] {
        style.transforms.transform = Some(nana_ui_core::PaintTransform {
            f: viewport.offset[1],
            ..Default::default()
        });
    } else if style.transforms.transform.is_some() {
        style.transforms.transform = None;
    }
}

pub(super) fn position_table_cell(
    cell: &mut TableCell,
    layout: &VirtualTableLayout,
    viewport: VirtualViewport,
    frozen: [usize; 2],
    row: usize,
    column: usize,
) {
    let style = Arc::make_mut(&mut cell.style.layout);
    style.position = PositionSpec::Absolute;
    style.offset_left = Some(LengthSpec::Px(layout.column_layout().extent(0..column)));
    style.offset_top = Some(LengthSpec::Px(0.0));
    style.width = Some(LengthSpec::Px(
        layout.column_layout().extent(column..column + 1),
    ));
    style.height = Some(LengthSpec::Px(layout.row_layout().extent(row..row + 1)));
    style.flex_shrink = Some(0.0);
    style.z_index = Some(if column < frozen[0] { 1 } else { 0 });
    if column < frozen[0] {
        style.transforms.transform = Some(nana_ui_core::PaintTransform {
            e: viewport.offset[0],
            ..Default::default()
        });
    } else if style.transforms.transform.is_some() {
        style.transforms.transform = None;
    }
    if cell.style.background_role().is_none() {
        cell.style
            .set_background(Some(nana_ui_core::SemanticColorRole::Surface));
    }
}
