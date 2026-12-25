//! What a [`Table`] does with the pointer and the keyboard: column resizing
//! from the header, cell navigation, and the selection requests a press or a
//! key raises. `nana-ui-widgets` presents it as `DataTable`.
//!
//! `Table` and `TableCell` install this with their first node, so a program
//! without tables links none of it.

use std::sync::Arc;

use nana_ui_core::{SelectionGesture, SelectionModifiers};
use nana_ui_input::InputModifiers;

use crate::framework::hooks::{CapabilityRegistry, CollectionNavOps, PointerOps};
use crate::{
    AppContext, DocumentId, Entity, FrameworkError, NodeKind, NodePointer, NodePointerHooks,
    StableNodeId, Table, TableCell, TableCellFocused, TableRow,
};

/// `Table`'s keyboard navigation.
pub(crate) fn install_table_capabilities(caps: &mut CapabilityRegistry) {
    caps.add_collection_nav(&TABLE_COLLECTION_NAV);
}

/// `TableCell`'s presses and column drags.
pub(crate) fn install_table_cell_capabilities(caps: &mut CapabilityRegistry) {
    caps.add_drag_canceller(cancel_column_resize);
    caps.add_pointer_hooks::<TableCell>(&TABLE_CELL_POINTER);
    caps.add_pointer_ops::<TableCell>(&TABLE_CELL_POINTER_OPS);
}

/// How far in from a header cell's trailing edge a press grabs the column
/// boundary, px.
pub const TABLE_RESIZE_HANDLE: f32 = 5.0;

/// Rows a Page Up / Page Down with Shift extends by, as the plain keys move.
const TABLE_PAGE_ROWS: usize = 10;

/// A header drag set `column` to `extent` px, already clamped to the limits
/// the header cell carries. Emitted on the [`Table`] on every move of the
/// drag (`finished: false`) and once more when it ends (`finished: true`); a
/// cancelled drag ends at the width it started from.
#[derive(Debug, Clone, PartialEq)]
pub struct TableColumnResized {
    pub column: Arc<str>,
    pub extent: f32,
    pub finished: bool,
}

/// A press on a body cell or a selection key asked for the selection to
/// change. Emitted on the [`Table`]; `row` is the [`TableRow`] node the
/// gesture is about and `cell` the cell it came from. Column-header rows
/// raise none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableSelectionRequested {
    pub row: StableNodeId,
    pub cell: StableNodeId,
    pub gesture: SelectionGesture,
}

/// What the modifier keys held with a press or a key mean to a selection:
/// Ctrl or Cmd toggles, Shift extends.
pub fn selection_modifiers(modifiers: InputModifiers) -> SelectionModifiers {
    SelectionModifiers {
        toggle: modifiers.control || modifiers.meta,
        extend: modifiers.shift,
    }
}

/// A header cell's column drag in progress, in the cell's own px.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ColumnResizeDrag {
    origin_x: f32,
    start: f32,
    last: f32,
}

/// Whether a press at `x` (the cell's own px) grabs the column boundary.
fn grabs_column_edge(cell: &TableCell, x: f32, width: f32) -> bool {
    cell.column_header
        && cell.resizable
        && cell.column.is_some()
        && x >= width - TABLE_RESIZE_HANDLE
        && x <= width
}

fn clamp_extent(cell: &TableCell, extent: f32) -> f32 {
    let (min, max) = cell.extent_limits;
    let extent = if extent.is_finite() { extent } else { 0.0 };
    extent.max(min).min(max).max(0.0)
}

/// The table and row a cell sits in, when it sits in one.
fn table_of_cell(cx: &AppContext, cell: StableNodeId) -> Option<(Entity<Table>, Entity<TableRow>)> {
    let row = cx.world().parent_id(cell)?;
    let table = cx.world().parent_id(row)?;
    let row = Entity::<TableRow>::from_stable_id(row);
    let table = Entity::<Table>::from_stable_id(table);
    (cx.read(row, |_| ()).is_ok() && cx.read(table, |_| ()).is_ok()).then_some((table, row))
}

const TABLE_CELL_POINTER: NodePointerHooks<TableCell> = NodePointerHooks {
    moved: table_cell_moved,
    left: table_cell_left,
    pressed: table_cell_pressed,
    released: table_cell_released,
    wheel: |_, _, _| Ok(false),
};

fn table_cell_pressed(
    cx: &mut AppContext,
    cell: Entity<TableCell>,
    pointer: NodePointer,
) -> Result<bool, FrameworkError> {
    if pointer.button != 0 {
        return Ok(false);
    }
    let Some((table, row)) = table_of_cell(cx, cell.stable_id()) else {
        return Ok(false);
    };
    let Some(bounds) = cx.world().component_layout_box(cell.stable_id()) else {
        return Ok(false);
    };
    let (header, grabs) = cx.read(cell, |c| {
        (
            c.column_header,
            grabs_column_edge(c, pointer.x, bounds.width),
        )
    })?;
    if grabs {
        cx.side_table_mut::<crate::framework::NodeSideMap<ColumnResizeDrag>>()
            .insert(
                cell.stable_id(),
                ColumnResizeDrag {
                    origin_x: pointer.x,
                    start: bounds.width,
                    last: bounds.width,
                },
            );
        return Ok(true);
    }
    if !header {
        let gesture = SelectionGesture::Press(selection_modifiers(pointer.modifiers));
        cx.update_component(table, |_, view| {
            view.emit(TableSelectionRequested {
                row: row.stable_id(),
                cell: cell.stable_id(),
                gesture,
            });
        })?;
    }
    // The press goes on to focus the cell as before.
    Ok(false)
}

fn table_cell_moved(
    cx: &mut AppContext,
    cell: Entity<TableCell>,
    pointer: NodePointer,
) -> Result<bool, FrameworkError> {
    if !pointer.captured {
        return Ok(false);
    }
    let Some(drag) = cx
        .side_table::<crate::framework::NodeSideMap<ColumnResizeDrag>>()
        .and_then(|table| table.get(&cell.stable_id()).copied())
    else {
        return Ok(false);
    };
    let extent = cx.read(cell, |c| {
        clamp_extent(c, drag.start + pointer.x - drag.origin_x)
    })?;
    if extent != drag.last {
        report_resize(cx, cell, extent, false)?;
    }
    Ok(true)
}

fn table_cell_released(
    cx: &mut AppContext,
    cell: Entity<TableCell>,
    pointer: NodePointer,
) -> Result<bool, FrameworkError> {
    let Some(drag) = cx
        .side_table::<crate::framework::NodeSideMap<ColumnResizeDrag>>()
        .and_then(|table| table.get(&cell.stable_id()).copied())
    else {
        return Ok(false);
    };
    let extent = cx.read(cell, |c| {
        clamp_extent(c, drag.start + pointer.x - drag.origin_x)
    })?;
    report_resize(cx, cell, extent, true)?;
    Ok(true)
}

/// A cancelled drag puts the column back.
fn table_cell_left(cx: &mut AppContext, cell: Entity<TableCell>) -> Result<(), FrameworkError> {
    let Some(start) = cx
        .side_table::<crate::framework::NodeSideMap<ColumnResizeDrag>>()
        .and_then(|table| table.get(&cell.stable_id()).map(|drag| drag.start))
    else {
        return Ok(());
    };
    report_resize(cx, cell, start, true)
}

fn report_resize(
    cx: &mut AppContext,
    cell: Entity<TableCell>,
    extent: f32,
    finished: bool,
) -> Result<(), FrameworkError> {
    let drags = cx.side_table_mut::<crate::framework::NodeSideMap<ColumnResizeDrag>>();
    if finished {
        drags.remove(&cell.stable_id());
    } else if let Some(drag) = drags.get_mut(&cell.stable_id()) {
        drag.last = extent;
    }
    let column = cx.read(cell, |c| c.column.clone())?;
    let (Some(column), Some((table, _))) = (column, table_of_cell(cx, cell.stable_id())) else {
        return Ok(());
    };
    cx.update_component(table, |_, view| {
        view.emit(TableColumnResized {
            column,
            extent,
            finished,
        });
    })
}

static TABLE_CELL_POINTER_OPS: PointerOps = PointerOps {
    column_edge_at: Some(column_edge_at),
    cursor_at: Some(|cx, id, x, y| {
        column_edge_at(cx, id, x, y).then_some(nana_ui_input::CursorIcon::EwResize)
    }),
    ..PointerOps::EMPTY
};

static TABLE_COLLECTION_NAV: CollectionNavOps = CollectionNavOps {
    rank: 2,
    fallback_on_plain_navigation: false,
    navigate: Some(navigate_focused_key),
    selection_key: Some(selection_key),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableCursor {
    pub row: usize,
    pub column: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableNavigation {
    PreviousRow,
    NextRow,
    PreviousColumn,
    NextColumn,
    RowStart,
    RowEnd,
    FirstRow,
    LastRow,
    PageUp,
    PageDown,
}

impl TableCursor {
    pub fn navigate(
        &mut self,
        navigation: TableNavigation,
        row_count: usize,
        column_count: usize,
        page_rows: usize,
    ) -> bool {
        if row_count == 0 || column_count == 0 {
            return false;
        }
        self.row = self.row.min(row_count - 1);
        self.column = self.column.min(column_count - 1);
        let previous = *self;
        match navigation {
            TableNavigation::PreviousRow => self.row = self.row.saturating_sub(1),
            TableNavigation::NextRow => self.row = (self.row + 1).min(row_count - 1),
            TableNavigation::PreviousColumn => self.column = self.column.saturating_sub(1),
            TableNavigation::NextColumn => {
                self.column = (self.column + 1).min(column_count - 1);
            }
            TableNavigation::RowStart => self.column = 0,
            TableNavigation::RowEnd => self.column = column_count - 1,
            TableNavigation::FirstRow => self.row = 0,
            TableNavigation::LastRow => self.row = row_count - 1,
            TableNavigation::PageUp => self.row = self.row.saturating_sub(page_rows.max(1)),
            TableNavigation::PageDown => {
                self.row = self.row.saturating_add(page_rows.max(1)).min(row_count - 1);
            }
        }
        *self != previous
    }
}

fn cancel_column_resize(cx: &mut AppContext, document: DocumentId) -> Result<bool, FrameworkError> {
    let captures = cx.world().pointer_captures(document);
    let mut cancelled = false;
    for (pointer_id, node) in captures {
        let cell = Entity::<TableCell>::from_stable_id(node);
        let Some(start) = cx
            .side_table::<crate::framework::NodeSideMap<ColumnResizeDrag>>()
            .and_then(|table| table.get(&node).map(|drag| drag.start))
        else {
            continue;
        };
        let _ = cx.cancel_pointer_hook(document, pointer_id)?;
        report_resize(cx, cell, start, true)?;
        cancelled = true;
    }
    Ok(cancelled)
}

pub fn column_edge_at(cx: &AppContext, node: StableNodeId, x: f32, y: f32) -> bool {
    let cell = Entity::<TableCell>::from_stable_id(node);
    let dragging = cx
        .side_table::<crate::framework::NodeSideMap<ColumnResizeDrag>>()
        .is_some_and(|table| table.contains_key(&node));
    if dragging {
        return true;
    }
    let Ok(candidate) = cx.read(cell, |c| {
        c.column_header && c.resizable && c.column.is_some()
    }) else {
        return false;
    };
    if !candidate {
        return false;
    }
    let (Some((x, _)), Some(bounds)) = (
        cx.world().pointer_layout_position(node, x, y),
        cx.world().component_layout_box(node),
    ) else {
        return false;
    };
    cx.read(cell, |c| grabs_column_edge(c, x - bounds.x, bounds.width))
        .unwrap_or(false)
}

fn focused_cell(
    cx: &AppContext,
    document: DocumentId,
) -> Option<(Entity<Table>, Entity<TableRow>, Entity<TableCell>)> {
    let id = cx.world().focused(document)?;
    let cell = Entity::<TableCell>::from_stable_id(id);
    cx.read(cell, |_| ()).ok()?;
    let (table, row) = table_of_cell(cx, id)?;
    Some((table, row, cell))
}

fn navigate_focused_key(
    cx: &mut AppContext,
    document: DocumentId,
    key: &str,
    primary: bool,
    page_rows: usize,
) -> Result<bool, FrameworkError> {
    let navigation = match (key, primary) {
        ("ArrowUp", false) => TableNavigation::PreviousRow,
        ("ArrowDown", false) => TableNavigation::NextRow,
        ("ArrowLeft", false) => TableNavigation::PreviousColumn,
        ("ArrowRight", false) => TableNavigation::NextColumn,
        ("Home", false) => TableNavigation::RowStart,
        ("End", false) => TableNavigation::RowEnd,
        ("Home", true) => TableNavigation::FirstRow,
        ("End", true) => TableNavigation::LastRow,
        ("PageUp", false) => TableNavigation::PageUp,
        ("PageDown", false) => TableNavigation::PageDown,
        _ => return Ok(false),
    };
    let mut current = cx.world().focused(document);
    while let Some(id) = current {
        let table = Entity::<Table>::from_stable_id(id);
        if cx.read(table, |_| ()).is_ok() {
            return navigate_table_with(cx, table, navigation, page_rows, SelectionModifiers::NONE);
        }
        current = cx.world().parent_id(id);
    }
    Ok(false)
}

fn selection_key(
    cx: &mut AppContext,
    document: DocumentId,
    key: &str,
    modifiers: SelectionModifiers,
) -> Result<bool, FrameworkError> {
    let Some((table, row, cell)) = focused_cell(cx, document) else {
        return Ok(false);
    };
    if modifiers.extend {
        let navigation = match key {
            "ArrowUp" => TableNavigation::PreviousRow,
            "ArrowDown" => TableNavigation::NextRow,
            "ArrowLeft" => TableNavigation::PreviousColumn,
            "ArrowRight" => TableNavigation::NextColumn,
            "Home" => TableNavigation::FirstRow,
            "End" => TableNavigation::LastRow,
            "PageUp" => TableNavigation::PageUp,
            "PageDown" => TableNavigation::PageDown,
            _ => return Ok(false),
        };
        return navigate_table_with(cx, table, navigation, TABLE_PAGE_ROWS, modifiers);
    }
    if !modifiers.toggle || modifiers.extend {
        return Ok(false);
    }
    let gesture = match key {
        "ArrowUp" => {
            return navigate_table_with(
                cx,
                table,
                TableNavigation::PreviousRow,
                TABLE_PAGE_ROWS,
                modifiers,
            );
        }
        "ArrowDown" => {
            return navigate_table_with(
                cx,
                table,
                TableNavigation::NextRow,
                TABLE_PAGE_ROWS,
                modifiers,
            );
        }
        " " | "Space" => SelectionGesture::Toggle,
        _ if key.eq_ignore_ascii_case("a") => SelectionGesture::SelectAll,
        _ => return Ok(false),
    };
    if cx.read(cell, |c| c.column_header)? && gesture == SelectionGesture::Toggle {
        return Ok(false);
    }
    cx.update_component(table, |_, view| {
        view.emit(TableSelectionRequested {
            row: row.stable_id(),
            cell: cell.stable_id(),
            gesture,
        });
    })?;
    Ok(true)
}

pub fn navigate_table_with(
    cx: &mut AppContext,
    table: Entity<Table>,
    navigation: TableNavigation,
    page_rows: usize,
    modifiers: SelectionModifiers,
) -> Result<bool, FrameworkError> {
    cx.read(table, |_| ())?;
    let table_node = cx
        .world()
        .node(table.stable_id())
        .ok_or(FrameworkError::MissingView(table.stable_id()))?;
    let rows = table_node
        .children
        .iter()
        .filter_map(|row| {
            let row = cx.world().node(*row)?;
            matches!(&row.kind, NodeKind::Element { tag } if tag == "tr").then(|| {
                row.children
                    .iter()
                    .copied()
                    .filter(|cell| {
                        cx.world().node(*cell).is_some_and(|cell| {
                            matches!(&cell.kind, NodeKind::Element { tag } if tag == "td" || tag == "th")
                        })
                    })
                    .collect::<Vec<_>>()
            })
        })
        .filter(|cells| !cells.is_empty())
        .collect::<Vec<_>>();
    let column_count = rows.iter().map(Vec::len).max().unwrap_or_default();
    if rows.is_empty() || column_count == 0 {
        return Ok(false);
    }
    let focused = cx.world().focused(table_node.document);
    let current = focused.and_then(|focused| {
        rows.iter().enumerate().find_map(|(row, cells)| {
            cells
                .iter()
                .position(|cell| *cell == focused)
                .map(|column| TableCursor { row, column })
        })
    });
    let mut cursor = current.unwrap_or(TableCursor { row: 0, column: 0 });
    let moved =
        current.is_none() || cursor.navigate(navigation, rows.len(), column_count, page_rows);
    if !moved {
        return Ok(false);
    }
    cursor.column = cursor.column.min(rows[cursor.row].len() - 1);
    let cell = rows[cursor.row][cursor.column];
    cx.update_component(table, |_table, vcx| {
        vcx.mutations()
            .request_focus(table_node.document, Some(cell));
        vcx.emit(TableCellFocused {
            row: cursor.row,
            column: cursor.column,
            cell,
        });
    })?;
    request_move_selection(cx, table, cell, modifiers)?;
    Ok(true)
}

pub fn request_move_selection(
    cx: &mut AppContext,
    table: Entity<Table>,
    cell: StableNodeId,
    modifiers: SelectionModifiers,
) -> Result<(), FrameworkError> {
    let cell_entity = Entity::<TableCell>::from_stable_id(cell);
    if cx.read(cell_entity, |c| c.column_header).unwrap_or(true) {
        return Ok(());
    }
    let Some(row) = cx.world().parent_id(cell) else {
        return Ok(());
    };
    cx.update_component(table, |_, view| {
        view.emit(TableSelectionRequested {
            row,
            cell,
            gesture: SelectionGesture::Move(modifiers),
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::framework::hooks::{CollectionNavOps, EditCancellerHook};
    use crate::{List, ListItem};

    fn nav_ranks(cx: &AppContext) -> Vec<u8> {
        cx.capabilities
            .handlers::<&'static CollectionNavOps>()
            .iter()
            .map(|ops| ops.rank)
            .collect()
    }

    #[test]
    fn tables_and_lists_bring_their_interaction_with_their_first_node() {
        let mut cx = AppContext::new();
        let doc = DocumentId::new(1).unwrap();
        cx.create_component(doc, ListItem::new("Row")).unwrap();
        assert!(nav_ranks(&cx).is_empty());
        // The table answers first even when the list was there before it.
        cx.create_component(doc, List::new()).unwrap();
        assert_eq!(nav_ranks(&cx), [3]);
        cx.create_component(doc, Table::new()).unwrap();
        assert_eq!(nav_ranks(&cx), [2, 3]);
        cx.create_component(doc, List::new()).unwrap();
        assert_eq!(nav_ranks(&cx), [2, 3]);
        assert!(
            cx.capabilities
                .pointer_ops_for(std::any::TypeId::of::<TableCell>())
                .is_none()
        );
        cx.create_component(doc, TableCell::new("a")).unwrap();
        assert!(
            cx.capabilities
                .pointer_ops_for(std::any::TypeId::of::<TableCell>())
                .is_some()
        );
    }

    #[test]
    fn escape_ends_a_column_drag_before_an_edit_whoever_came_first() {
        fn other(_: &mut AppContext, _: DocumentId) -> Result<bool, FrameworkError> {
            Ok(false)
        }
        let mut cx = AppContext::new();
        cx.capabilities.add_edit_canceller(other);
        cx.create_component(DocumentId::new(1).unwrap(), TableCell::new("a"))
            .unwrap();
        let order: Vec<usize> = cx
            .capabilities
            .handlers::<EditCancellerHook>()
            .iter()
            .map(|hook| hook.0 as usize)
            .collect();
        assert_eq!(
            order,
            [
                cancel_column_resize as *const () as usize,
                other as *const () as usize
            ]
        );
    }
}
