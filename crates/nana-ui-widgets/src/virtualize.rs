//! Retained virtual table commit helper.
//!
//! All public virtualization flows through [`crate::virtualize_retained`].

use nana_ui_runtime::__framework::{
    cx_allocate_id, cx_commit_mutations, cx_forget_subtree, cx_install_view, cx_store_view,
    cx_view_is,
};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::Arc;

use nana_ui_core::LengthSpec;
use nana_ui_runtime::{
    AppContext, ComponentView, Entity, FrameworkError, MutationQueue, Table, TableCell, TableRow,
};

use crate::virtual_list::VirtualViewport;
use crate::virtual_table::{VirtualTableLayout, VirtualTableMaterialization, VirtualTableWindow};
use crate::virtualize_retained::VirtualTableItems;

impl crate::virtualize_retained::VirtualTable {
    pub fn commit<R, C>(
        cx: &mut AppContext,
        table: Entity<Table>,
        items: &mut VirtualTableItems<R, C>,
        plan: VirtualTableMaterialization<R, C>,
        placement: Option<(&VirtualTableLayout, VirtualViewport, [usize; 2])>,
        mut build_row: impl FnMut(usize, &R) -> TableRow,
        mut build_cell: impl FnMut(usize, &R, usize, &C) -> TableCell,
    ) -> Result<VirtualTableWindow, FrameworkError>
    where
        R: Clone + Eq + Hash,
        C: Clone + Eq + Hash,
    {
        let table_node = cx
            .world()
            .node(table.stable_id())
            .ok_or(FrameworkError::MissingView(table.stable_id()))?;
        let mounted_rows = items
            .materializer
            .mounted_rows()
            .iter()
            .cloned()
            .collect::<HashSet<_>>();
        let mounted_columns = items
            .materializer
            .mounted_columns()
            .iter()
            .cloned()
            .collect::<HashSet<_>>();
        let row_ids = items
            .rows
            .values()
            .map(|entity| entity.stable_id())
            .collect::<HashSet<_>>();
        let cell_ids = items
            .cells
            .values()
            .map(|entity| entity.stable_id())
            .collect::<HashSet<_>>();
        let expected_cell_count = items
            .rows
            .len()
            .checked_mul(mounted_columns.len())
            .ok_or(FrameworkError::InvalidVirtualization)?;
        let invalid_rows = mounted_rows.len() != items.materializer.mounted_rows().len()
            || mounted_rows.len() != items.rows.len()
            || items.rows.keys().any(|key| !mounted_rows.contains(key))
            || row_ids.len() != items.rows.len()
            || table_node.children.len() != row_ids.len()
            || table_node
                .children
                .iter()
                .any(|child| !row_ids.contains(child));
        let invalid_columns = mounted_columns.len() != items.materializer.mounted_columns().len()
            || items.cells.len() != expected_cell_count
            || cell_ids.len() != items.cells.len()
            || items.cells.keys().any(|(row, column)| {
                !mounted_rows.contains(row) || !mounted_columns.contains(column)
            });
        if invalid_rows || invalid_columns {
            return Err(FrameworkError::InvalidVirtualization);
        }
        for (row_key, row_entity) in &items.rows {
            let Some(row_node) = cx.world().node(row_entity.stable_id()) else {
                return Err(FrameworkError::InvalidVirtualization);
            };
            if row_node.parent != Some(table.stable_id())
                || !cx_view_is::<TableRow>(cx, row_entity.stable_id())
                || row_node.children.len() != mounted_columns.len()
            {
                return Err(FrameworkError::InvalidVirtualization);
            }
            for column_key in &mounted_columns {
                let Some(cell) = items.cells.get(&(row_key.clone(), column_key.clone())) else {
                    return Err(FrameworkError::InvalidVirtualization);
                };
                if !row_node.children.contains(&cell.stable_id())
                    || cx
                        .world()
                        .node(cell.stable_id())
                        .is_none_or(|node| node.parent != Some(row_entity.stable_id()))
                    || !cx_view_is::<TableCell>(cx, cell.stable_id())
                {
                    return Err(FrameworkError::InvalidVirtualization);
                }
            }
        }

        let desired_rows = plan
            .rows
            .order
            .iter()
            .map(|key| {
                items
                    .rows
                    .get(key)
                    .map(|entity| entity.stable_id())
                    .ok_or(FrameworkError::InvalidVirtualization)
            })
            .collect::<Result<Vec<_>, _>>();
        if placement.is_none()
            && plan.rows.mounts.is_empty()
            && plan.rows.unmounts.is_empty()
            && plan.columns.mounts.is_empty()
            && plan.columns.unmounts.is_empty()
            && desired_rows
                .as_ref()
                .is_ok_and(|rows| *rows == table_node.children)
            && plan.rows.order.iter().all(|row| {
                let Some(row_entity) = items.rows.get(row) else {
                    return false;
                };
                let desired_cells = plan
                    .columns
                    .order
                    .iter()
                    .filter_map(|column| items.cells.get(&(row.clone(), column.clone())))
                    .map(|entity| entity.stable_id())
                    .collect::<Vec<_>>();
                cx.world()
                    .node(row_entity.stable_id())
                    .is_some_and(|node| node.children == desired_cells)
            })
        {
            let window = plan.window.clone();
            items
                .materializer
                .commit(plan)
                .map_err(|_| FrameworkError::InvalidVirtualization)?;
            return Ok(window);
        }

        let removed_rows = plan.rows.unmounts.iter().cloned().collect::<HashSet<_>>();
        let mut removed_nodes = HashSet::new();
        for row in &plan.rows.unmounts {
            let mut stack = vec![items.rows[row].stable_id()];
            while let Some(id) = stack.pop() {
                let node = cx
                    .world()
                    .node(id)
                    .ok_or(FrameworkError::InvalidVirtualization)?;
                stack.extend(node.children);
                removed_nodes.insert(id);
            }
        }
        for row in items.rows.keys().filter(|row| !removed_rows.contains(*row)) {
            for column in &plan.columns.unmounts {
                let cell = items
                    .cells
                    .get(&(row.clone(), column.clone()))
                    .ok_or(FrameworkError::InvalidVirtualization)?;
                let mut stack = vec![cell.stable_id()];
                while let Some(id) = stack.pop() {
                    let node = cx
                        .world()
                        .node(id)
                        .ok_or(FrameworkError::InvalidVirtualization)?;
                    stack.extend(node.children);
                    removed_nodes.insert(id);
                }
            }
        }

        let mut mutations = MutationQueue::new();
        for row in &plan.rows.unmounts {
            mutations.despawn_subtree(items.rows[row].stable_id());
        }
        for row in items.rows.keys().filter(|row| !removed_rows.contains(*row)) {
            for column in &plan.columns.unmounts {
                mutations.despawn_subtree(items.cells[&(row.clone(), column.clone())].stable_id());
            }
        }

        let row_indices = plan
            .rows
            .indices
            .iter()
            .copied()
            .zip(plan.rows.order.iter().cloned())
            .map(|(index, key)| (key, index))
            .collect::<HashMap<_, _>>();
        let column_indices = plan
            .columns
            .indices
            .iter()
            .copied()
            .zip(plan.columns.order.iter().cloned())
            .map(|(index, key)| (key, index))
            .collect::<HashMap<_, _>>();
        let new_rows = plan
            .rows
            .mounts
            .iter()
            .map(|mount| mount.key.clone())
            .collect::<HashSet<_>>();
        let new_columns = plan
            .columns
            .mounts
            .iter()
            .map(|mount| mount.key.clone())
            .collect::<HashSet<_>>();
        let mut next_rows = items.rows.clone();
        let mut next_cells = items.cells.clone();
        for row in &plan.rows.unmounts {
            next_rows.remove(row);
            next_cells.retain(|(cell_row, _), _| cell_row != row);
        }
        for column in &plan.columns.unmounts {
            next_cells.retain(|(_, cell_column), _| cell_column != column);
        }

        let mut staged_rows = Vec::with_capacity(plan.rows.mounts.len());
        for mount in &plan.rows.mounts {
            let component = build_row(mount.index, &mount.key);
            let id = cx_allocate_id(cx);
            mutations.create(id, table_node.document, component.node_kind());
            component.project(id, cx.world(), &mut mutations);
            let entity = Entity::from_stable_id(id);
            next_rows.insert(mount.key.clone(), entity);
            staged_rows.push((entity, component));
        }

        let mut staged_cells = Vec::new();
        for row in &plan.rows.order {
            for column in &plan.columns.order {
                if !new_rows.contains(row) && !new_columns.contains(column) {
                    continue;
                }
                let row_index = row_indices[row];
                let column_index = column_indices[column];
                let component = build_cell(row_index, row, column_index, column);
                let id = cx_allocate_id(cx);
                mutations.create(id, table_node.document, component.node_kind());
                component.project(id, cx.world(), &mut mutations);
                let entity = Entity::from_stable_id(id);
                next_cells.insert((row.clone(), column.clone()), entity);
                staged_cells.push((entity, component));
            }
        }
        let desired_rows = plan
            .rows
            .order
            .iter()
            .map(|row| next_rows[row].stable_id())
            .collect::<Vec<_>>();
        if desired_rows != table_node.children {
            for id in desired_rows {
                mutations.insert(table.stable_id(), id, None);
            }
        }
        for row in &plan.rows.order {
            let row_entity = next_rows[row];
            let desired = plan
                .columns
                .order
                .iter()
                .map(|column| next_cells[&(row.clone(), column.clone())].stable_id())
                .collect::<Vec<_>>();
            if cx
                .world()
                .node(row_entity.stable_id())
                .is_none_or(|node| node.children != desired)
            {
                for id in desired {
                    mutations.insert(row_entity.stable_id(), id, None);
                }
            }
        }

        let mut positioned_rows = Vec::new();
        let mut positioned_cells = Vec::new();
        let mut positioned_table = None;
        if let Some((layout, viewport, frozen)) = placement {
            let fresh_rows = staged_rows
                .iter()
                .map(|(entity, value)| (entity.stable_id(), value))
                .collect::<HashMap<_, _>>();
            let fresh_cells = staged_cells
                .iter()
                .map(|(entity, value)| (entity.stable_id(), value))
                .collect::<HashMap<_, _>>();
            for row in &plan.rows.order {
                let entity = next_rows[row];
                let index = row_indices[row];
                let mut component = match fresh_rows.get(&entity.stable_id()) {
                    Some(value) => (*value).clone(),
                    None => cx.read(entity, Clone::clone)?,
                };
                let old = component.clone();
                crate::virtualize_retained::position_table_row(
                    &mut component,
                    layout,
                    viewport,
                    frozen,
                    index,
                );
                if component != old || new_rows.contains(row) {
                    component.project(entity.stable_id(), cx.world(), &mut mutations);
                    positioned_rows.push((entity, component));
                }
                for column in &plan.columns.order {
                    let cell = next_cells[&(row.clone(), column.clone())];
                    let column_index = column_indices[column];
                    let mut component = match fresh_cells.get(&cell.stable_id()) {
                        Some(value) => (*value).clone(),
                        None => cx.read(cell, Clone::clone)?,
                    };
                    let old = component.clone();
                    crate::virtualize_retained::position_table_cell(
                        &mut component,
                        layout,
                        viewport,
                        frozen,
                        index,
                        column_index,
                    );
                    if component != old || new_rows.contains(row) || new_columns.contains(column) {
                        component.project(cell.stable_id(), cx.world(), &mut mutations);
                        positioned_cells.push((cell, component));
                    }
                }
            }
            let mut component = cx.read(table, Clone::clone)?;
            let old = component.clone();
            let style = Arc::make_mut(&mut component.style.layout);
            // The rows are absolute: the table is their containing block.
            if !style.position.establishes_containing_block() {
                style.position = nana_ui_core::PositionSpec::Relative;
            }
            style.width = Some(LengthSpec::Px(layout.column_layout().total_extent()));
            style.height = Some(LengthSpec::Px(layout.row_layout().total_extent()));
            style.min_height = style.height;
            style.flex_shrink = Some(0.0);
            if component != old {
                component.project(table.stable_id(), cx.world(), &mut mutations);
                positioned_table = Some(component);
            }
        }
        cx_commit_mutations(cx, mutations)?;
        cx_forget_subtree(cx, &removed_nodes);
        for (entity, component) in staged_rows {
            cx_install_view(cx, entity.stable_id(), component);
        }
        for (entity, component) in staged_cells {
            cx_install_view(cx, entity.stable_id(), component);
        }
        for (entity, component) in positioned_rows {
            cx_store_view(cx, entity.stable_id(), component);
        }
        for (entity, component) in positioned_cells {
            cx_store_view(cx, entity.stable_id(), component);
        }
        if let Some(component) = positioned_table {
            cx_store_view(cx, table.stable_id(), component);
        }
        items.rows = next_rows;
        items.cells = next_cells;
        items.frozen_rows.clear();
        items.frozen_cells.clear();
        if let Some((_, _, frozen)) = placement {
            for row in &plan.rows.order {
                let entity = items.rows[row];
                if row_indices[row] < frozen[1] {
                    items.frozen_rows.push(entity);
                }
                for column in &plan.columns.order {
                    if column_indices[column] < frozen[0] {
                        items
                            .frozen_cells
                            .push(items.cells[&(row.clone(), column.clone())]);
                    }
                }
            }
        }
        let window = plan.window.clone();
        items
            .materializer
            .commit(plan)
            .map_err(|_| FrameworkError::InvalidVirtualization)?;
        Ok(window)
    }
}
