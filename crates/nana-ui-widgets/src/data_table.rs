//! The interactive half of a data table: column resizing from the header,
//! and the selection requests a press or a key in the table raises.
//!
//! The table still owns no data and no selection. A drag on a resizable
//! header's trailing edge reports [`TableColumnResized`]; the application
//! applies it to its [`crate::VirtualTableLayout`] (header and body cells are
//! placed from the same column extents, so they stay aligned, frozen columns
//! included). A press on a body cell, or a selection key while a cell has
//! focus, reports [`TableSelectionRequested`] with the row node and the
//! [`SelectionGesture`]; the application maps the row to its key
//! ([`crate::VirtualTableItems::row_key_of`]), applies the gesture to its
//! [`nana_ui_core::SelectionState`] and projects the result onto the mounted
//! rows with [`crate::DataTable::sync_virtual_selection`].

use nana_ui_core::SelectionModifiers;

use crate::virtual_table::TableNavigation;
use crate::virtualize_retained::VirtualTableItems;
pub use nana_ui_runtime::__framework::table_interaction::{
    TABLE_RESIZE_HANDLE, TableColumnResized, TableSelectionRequested, selection_modifiers,
};
use nana_ui_runtime::__framework::table_interaction::{
    navigate_table_with, request_move_selection,
};
use nana_ui_runtime::{AppContext, Entity, FrameworkError, StableNodeId, Table, TableCell};

/// Namespace and short-lived controller for [`Table`] operations.
pub struct DataTable;

/// Short-lived borrowed controller for a mounted [`Table`].
pub struct DataTableBind<'a> {
    cx: &'a mut AppContext,
    table: Entity<Table>,
}

impl<'a> DataTableBind<'a> {
    pub fn request_move_selection(
        &mut self,
        cell: StableNodeId,
        modifiers: SelectionModifiers,
    ) -> Result<(), FrameworkError> {
        request_move_selection(self.cx, self.table, cell, modifiers)
    }
}

impl DataTable {
    /// Bind `table` to `cx` for chained table operations.
    pub fn bind<'a>(cx: &'a mut AppContext, table: Entity<Table>) -> DataTableBind<'a> {
        DataTableBind { cx, table }
    }

    pub fn navigate_with(
        cx: &mut AppContext,
        table: Entity<Table>,
        navigation: TableNavigation,
        page_rows: usize,
        modifiers: SelectionModifiers,
    ) -> Result<bool, FrameworkError> {
        navigate_table_with(cx, table, navigation, page_rows, modifiers)
    }

    pub fn sync_virtual_selection<R, C>(
        cx: &mut AppContext,
        items: &VirtualTableItems<R, C>,
        mut is_selected: impl FnMut(&R) -> bool,
    ) -> Result<usize, FrameworkError>
    where
        R: Clone + Eq + std::hash::Hash,
        C: Clone + Eq + std::hash::Hash,
    {
        let mut changed = 0;
        for (key, row) in items.rows() {
            let selected = is_selected(key);
            let current = cx.read(*row, |row| row.selected)?;
            let cells = cx
                .world()
                .node(row.stable_id())
                .map_or_else(Vec::new, |node| node.children.clone());
            if cells.iter().any(|cell| {
                cx.read(Entity::<TableCell>::from_stable_id(*cell), |c| c.selected)
                    .is_ok_and(|cell_selected| cell_selected != selected)
            }) {
                // cells differ
            } else if current == selected {
                continue;
            }
            changed += 1;
            cx.update_component(*row, |row, _| row.selected = selected)?;
            for cell in cells {
                let cell = Entity::<TableCell>::from_stable_id(cell);
                if cx.read(cell, |c| c.selected != selected).unwrap_or(false) {
                    cx.update_component(cell, |c, _| c.selected = selected)?;
                }
            }
        }
        Ok(changed)
    }
}

impl<R, C> VirtualTableItems<R, C>
where
    R: Clone + Eq + std::hash::Hash,
    C: Clone + Eq + std::hash::Hash,
{
    /// The key of the mounted row `node` is, or is inside: the row of a
    /// [`TableSelectionRequested`] or of a focused cell.
    pub fn row_key_of(&self, cx: &AppContext, node: StableNodeId) -> Option<&R> {
        let mut current = Some(node);
        while let Some(id) = current {
            if let Some(key) = self
                .rows()
                .find_map(|(key, row)| (row.stable_id() == id).then_some(key))
            {
                return Some(key);
            }
            current = cx.world().parent_id(id);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use nana_ui_core::{
        LengthSpec, SelectionGesture, SelectionModifiers, SelectionState, SemanticColorRole,
    };
    use nana_ui_input::{
        InputModifiers, InputPayload, KeyInput, KeyState, LogicalKey, PhysicalKey, PointerInput,
        PointerPhase,
    };

    use super::{DataTable, TableColumnResized, TableSelectionRequested};
    use crate::virtual_table::{TableColumn, VirtualTableLayout};
    use crate::virtualize_retained::VirtualTableItems;
    use nana_ui_runtime::__framework::world_component_layout_box;
    use nana_ui_runtime::{
        AccessibilityRole, AppContext, DocumentId, Entity, HeadlessInput, LayoutViewport,
        ScrollAxes, ScrollView, Table, TableCell, TableRow,
    };

    fn header_cell(col: &TableColumn) -> TableCell {
        let mut cell = TableCell::new(col.key.clone());
        cell.column_header = true;
        cell.column = Some(std::sync::Arc::from(col.key.as_str()));
        cell.resizable = col.resizable;
        cell.extent_limits = (col.min_extent, col.max_extent);
        cell
    }

    const WIDTH: f32 = 400.0;
    const HEIGHT: f32 = 200.0;

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    /// A 100-row table of six 60 px columns, header row and first column
    /// frozen, under a scroll port, synced and laid out.
    struct Grid {
        cx: AppContext,
        scroll: Entity<ScrollView>,
        table: Entity<Table>,
        layout: VirtualTableLayout,
        items: VirtualTableItems<usize, usize>,
        selection: SelectionState<usize>,
    }

    impl Grid {
        fn new() -> Self {
            let mut cx = AppContext::new();
            crate::register_builtins(&mut cx);
            let scroll = cx
                .create_component(
                    document(),
                    ScrollView::new(ScrollAxes::Both).with_layout(|layout| {
                        layout.width = Some(LengthSpec::Px(WIDTH));
                        layout.height = Some(LengthSpec::Px(HEIGHT));
                    }),
                )
                .unwrap();
            let table = cx
                .create_component(
                    document(),
                    Table::new().label("Files").multiselectable(true),
                )
                .unwrap();
            cx.append_child(scroll, table).unwrap();
            let layout = VirtualTableLayout::new(
                std::iter::repeat_n(20.0, 100),
                (0..6)
                    .map(|column| TableColumn::new(format!("c{column}"), 60.0).limits(30.0, 200.0)),
            );
            let mut grid = Self {
                cx,
                scroll,
                table,
                layout,
                items: VirtualTableItems::default(),
                selection: SelectionState::multiple(),
            };
            // The viewport is known once the scroll port is laid out.
            grid.relayout();
            grid.sync();
            grid
        }

        fn relayout(&mut self) {
            let work = self.cx.take_system_work();
            self.cx.resolve_styles(&work.style).unwrap();
            self.cx
                .layout_document(document(), LayoutViewport::new(WIDTH, HEIGHT))
                .unwrap();
            self.cx.rebuild_hit_test(document());
        }

        fn sync(&mut self) {
            let selection = &self.selection;
            let columns = self.layout.columns().to_vec();
            crate::VirtualTable::sync_retained_in(
                &mut self.cx,
                self.scroll,
                self.table,
                &mut self.items,
                &self.layout,
                [0.0, 0.0],
                0,
                [1, 1],
                &[],
                |index| index,
                |key| Some(*key),
                |index| index,
                |key| Some(*key),
                |_, row| TableRow::new().selected(selection.is_selected(row)),
                |row, _, column, _| {
                    if row == 0 {
                        header_cell(&columns[column])
                    } else {
                        TableCell::new(format!("{row}/{column}"))
                    }
                },
            )
            .unwrap();
            DataTable::sync_virtual_selection(&mut self.cx, &self.items, |key| {
                selection.is_selected(key)
            })
            .unwrap();
            self.relayout();
        }

        fn cell(&self, row: usize, column: usize) -> nana_ui_runtime::LayoutBox {
            let cell = self.items.cell_entity(&row, &column).unwrap();
            world_component_layout_box(self.cx.world(), cell.stable_id()).unwrap()
        }

        /// Rows `0..` in data order, header first: what the selection is
        /// over is the body, row 1 on.
        fn order(&self) -> Vec<usize> {
            (1..self.layout.row_count()).collect()
        }
    }

    fn pointer(phase: PointerPhase, (x, y): (f32, f32), modifiers: InputModifiers) -> InputPayload {
        InputPayload::Pointer(PointerInput {
            modifiers,
            ..PointerInput::mouse(phase, x, y)
        })
    }

    fn key(name: &'static str, modifiers: InputModifiers) -> InputPayload {
        InputPayload::Key(KeyInput {
            physical: PhysicalKey(name.into()),
            logical: LogicalKey(name.into()),
            state: KeyState::Pressed,
            repeat: false,
            modifiers,
        })
    }

    const CTRL: InputModifiers = InputModifiers {
        control: true,
        ..InputModifiers::empty()
    };
    const SHIFT: InputModifiers = InputModifiers {
        shift: true,
        ..InputModifiers::empty()
    };

    #[test]
    fn dragging_a_header_edge_resizes_the_column_and_the_body_follows() {
        let mut grid = Grid::new();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&heard);
        grid.cx
            .on(grid.table, move |_, event: &TableColumnResized, _| {
                sink.lock().unwrap().push(event.clone());
            })
            .unwrap();
        let header = grid.cell(0, 1);
        assert_eq!((header.x, header.width), (60.0, 60.0));

        // The edge shows the resize cursor; the middle of the header does not.
        let edge = (
            header.x + header.width - 2.0,
            header.y + header.height / 2.0,
        );
        let cell = grid.items.cell_entity(&0, &1).unwrap().stable_id();
        assert!(
            nana_ui_runtime::__framework::table_interaction::column_edge_at(
                &grid.cx, cell, edge.0, edge.1
            )
        );
        assert!(
            !nana_ui_runtime::__framework::table_interaction::column_edge_at(
                &grid.cx,
                cell,
                header.x + 10.0,
                edge.1
            )
        );

        let mut input = HeadlessInput::bind(&mut grid.cx, document());
        let none = InputModifiers::empty();
        input
            .route(&mut grid.cx, pointer(PointerPhase::Down, edge, none))
            .unwrap();
        input
            .route(
                &mut grid.cx,
                pointer(PointerPhase::Move, (edge.0 + 30.0, edge.1), none),
            )
            .unwrap();
        // Far past the column's maximum: the report is clamped.
        input
            .route(
                &mut grid.cx,
                pointer(PointerPhase::Move, (edge.0 + 500.0, edge.1), none),
            )
            .unwrap();
        input
            .route(
                &mut grid.cx,
                pointer(PointerPhase::Up, (edge.0 + 40.0, edge.1), none),
            )
            .unwrap();
        let heard = std::mem::take(&mut *heard.lock().unwrap());
        assert_eq!(
            heard
                .iter()
                .map(|event| (event.column.as_ref(), event.extent, event.finished))
                .collect::<Vec<_>>(),
            // The release moves the pointer there first: a last preview,
            // then the same width finished.
            [
                ("c1", 90.0, false),
                ("c1", 200.0, false),
                ("c1", 100.0, false),
                ("c1", 100.0, true)
            ]
        );

        // The application applies it; header and body cells of the column,
        // and every column after it, line up again.
        let last = heard.last().unwrap();
        assert!(grid.layout.resize_column_by_key(&last.column, last.extent));
        grid.sync();
        for column in 0..4 {
            let head = grid.cell(0, column);
            let body = grid.cell(5, column);
            assert_eq!(
                (head.x, head.width),
                (body.x, body.width),
                "column {column}"
            );
        }
        assert_eq!(grid.cell(5, 1).width, 100.0);
        assert_eq!(grid.cell(5, 2).x, 160.0);
    }

    #[test]
    fn presses_and_keys_request_selection_and_the_projection_shows_it() {
        let mut grid = Grid::new();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&heard);
        grid.cx
            .on(grid.table, move |_, event: &TableSelectionRequested, _| {
                sink.lock().unwrap().push(*event);
            })
            .unwrap();
        let mut input = HeadlessInput::bind(&mut grid.cx, document());
        let at = |grid: &Grid, row: usize| {
            let cell = grid.cell(row, 2);
            (cell.x + cell.width / 2.0, cell.y + cell.height / 2.0)
        };
        // Apply every request to the selection, as an application would.
        let drain = |grid: &mut Grid| {
            let order = grid.order();
            for event in std::mem::take(&mut *heard.lock().unwrap()) {
                let row = *grid.items.row_key_of(&grid.cx, event.row).unwrap();
                grid.selection.apply(event.gesture, row, &order);
            }
            grid.sync();
        };
        let click = |input: &mut HeadlessInput, grid: &mut Grid, row, modifiers| {
            let at = at(grid, row);
            input
                .route(&mut grid.cx, pointer(PointerPhase::Down, at, modifiers))
                .unwrap();
            input
                .route(&mut grid.cx, pointer(PointerPhase::Up, at, modifiers))
                .unwrap();
        };
        let selected = |grid: &Grid| {
            let mut rows = grid.selection.iter().copied().collect::<Vec<_>>();
            rows.sort_unstable();
            rows
        };

        click(&mut input, &mut grid, 2, InputModifiers::empty());
        drain(&mut grid);
        assert_eq!(selected(&grid), [2]);
        click(&mut input, &mut grid, 5, SHIFT);
        drain(&mut grid);
        assert_eq!(selected(&grid), [2, 3, 4, 5]);
        click(&mut input, &mut grid, 3, CTRL);
        drain(&mut grid);
        assert_eq!(selected(&grid), [2, 4, 5]);

        // A press on the header row asks for nothing.
        click(&mut input, &mut grid, 0, InputModifiers::empty());
        assert!(heard.lock().unwrap().is_empty());

        // The keyboard, from a focused body cell.
        let start = grid.items.cell_entity(&5, &2).unwrap().stable_id();
        grid.cx.focus_node(document(), start).unwrap();
        input.route(&mut grid.cx, key("ArrowDown", SHIFT)).unwrap();
        drain(&mut grid);
        assert_eq!(
            selected(&grid),
            [3, 4, 5, 6],
            "Shift extends from the anchor at 3"
        );
        input.route(&mut grid.cx, key("ArrowDown", CTRL)).unwrap();
        drain(&mut grid);
        assert_eq!(grid.selection.current(), Some(&7));
        assert_eq!(
            selected(&grid),
            [3, 4, 5, 6],
            "Ctrl moves without selecting"
        );
        input.route(&mut grid.cx, key(" ", CTRL)).unwrap();
        drain(&mut grid);
        assert_eq!(selected(&grid), [3, 4, 5, 6, 7]);
        input
            .route(&mut grid.cx, key("ArrowDown", InputModifiers::empty()))
            .unwrap();
        drain(&mut grid);
        assert_eq!(selected(&grid), [8]);
        input.route(&mut grid.cx, key("a", CTRL)).unwrap();
        drain(&mut grid);
        assert_eq!(grid.selection.len(), grid.order().len());
        assert!(grid.selection.apply(
            SelectionGesture::Press(SelectionModifiers::NONE),
            4,
            &grid.order()
        ));
        grid.sync();

        // Mounted rows show it: highlighted and reported selected.
        let row = grid.items.row_entity(&4).unwrap().stable_id();
        let cell = grid.items.cell_entity(&4, &2).unwrap().stable_id();
        let other = grid.items.cell_entity(&5, &2).unwrap().stable_id();
        assert_eq!(
            grid.cx.world().accessibility(row).unwrap().selected,
            Some(true)
        );
        assert_eq!(
            grid.cx.world().node_style(cell).unwrap().background_role(),
            Some(SemanticColorRole::Selected)
        );
        assert_eq!(
            grid.cx.world().node_style(other).unwrap().background_role(),
            Some(SemanticColorRole::Surface)
        );
        let spoken = grid.cx.world().project_accessibility(document());
        let table = spoken
            .iter()
            .find(|node| node.role == AccessibilityRole::Table)
            .unwrap();
        assert!(table.multiselectable);
    }

    #[test]
    fn ctrl_shift_arrow_adds_disjoint_range_in_table() {
        let mut grid = Grid::new();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&heard);
        grid.cx
            .on(grid.table, move |_, event: &TableSelectionRequested, _| {
                sink.lock().unwrap().push(*event);
            })
            .unwrap();
        let mut input = HeadlessInput::bind(&mut grid.cx, document());
        let order = grid.order();
        let drain = |grid: &mut Grid| {
            for event in std::mem::take(&mut *heard.lock().unwrap()) {
                let row = *grid.items.row_key_of(&grid.cx, event.row).unwrap();
                grid.selection.apply(event.gesture, row, &order);
            }
            grid.sync();
        };
        let click = |input: &mut HeadlessInput, grid: &mut Grid, row, modifiers| {
            let cell = grid.cell(row, 2);
            let at = (cell.x + cell.width / 2.0, cell.y + cell.height / 2.0);
            input
                .route(&mut grid.cx, pointer(PointerPhase::Down, at, modifiers))
                .unwrap();
            input
                .route(&mut grid.cx, pointer(PointerPhase::Up, at, modifiers))
                .unwrap();
        };
        let selected = |grid: &Grid| {
            let mut rows = grid.selection.iter().copied().collect::<Vec<_>>();
            rows.sort_unstable();
            rows
        };

        click(&mut input, &mut grid, 2, InputModifiers::empty());
        drain(&mut grid);
        click(&mut input, &mut grid, 6, CTRL);
        drain(&mut grid);
        assert_eq!(selected(&grid), [2, 6]);

        let ctrl_shift = InputModifiers {
            control: true,
            shift: true,
            ..InputModifiers::empty()
        };
        let focus = grid.items.cell_entity(&6, &2).unwrap().stable_id();
        grid.cx.focus_node(document(), focus).unwrap();
        input
            .route(&mut grid.cx, key("ArrowDown", ctrl_shift))
            .unwrap();
        drain(&mut grid);
        assert_eq!(selected(&grid), [2, 6, 7]);
    }

    #[test]
    fn scrolled_frozen_table_hits_drags_resizes_and_reorders_without_fingerprint_bump() {
        let mut grid = Grid::new();
        let selection_events = Arc::new(Mutex::new(Vec::new()));
        let sel_sink = Arc::clone(&selection_events);
        grid.cx
            .on(grid.table, move |_, event: &TableSelectionRequested, _| {
                sel_sink.lock().unwrap().push(*event);
            })
            .unwrap();
        let resize_events = Arc::new(Mutex::new(Vec::new()));
        let res_sink = Arc::clone(&resize_events);
        grid.cx
            .on(grid.table, move |_, event: &TableColumnResized, _| {
                res_sink.lock().unwrap().push(event.clone());
            })
            .unwrap();

        // Scroll both axes and resync frozen corner/header/column.
        grid.cx
            .scroll_to(
                grid.scroll,
                nana_ui_runtime::ScrollOffset { x: 120.0, y: 200.0 },
            )
            .unwrap();
        grid.sync();

        let mut input = HeadlessInput::bind(&mut grid.cx, document());
        let visual_center = |grid: &Grid, row: usize, column: usize| {
            let id = grid.items.cell_entity(&row, &column).unwrap().stable_id();
            let b = grid.cx.world().presentation_input_bounds(id).unwrap();
            (b.x + b.width / 2.0, b.y + b.height / 2.0)
        };
        let click = |input: &mut HeadlessInput, grid: &mut Grid, row, column| {
            let at = visual_center(grid, row, column);
            input
                .route(
                    &mut grid.cx,
                    pointer(PointerPhase::Down, at, InputModifiers::empty()),
                )
                .unwrap();
            input
                .route(
                    &mut grid.cx,
                    pointer(PointerPhase::Up, at, InputModifiers::empty()),
                )
                .unwrap();
        };

        // Corner and scrolled header raise no selection request; frozen column & body do.
        click(&mut input, &mut grid, 0, 0);
        click(&mut input, &mut grid, 0, 3);
        assert!(selection_events.lock().unwrap().is_empty());

        click(&mut input, &mut grid, 12, 0);
        click(&mut input, &mut grid, 14, 3);
        let rows: Vec<_> = std::mem::take(&mut *selection_events.lock().unwrap())
            .into_iter()
            .map(|e| *grid.items.row_key_of(&grid.cx, e.row).unwrap())
            .collect();
        assert_eq!(rows, [12, 14]);

        // Drag trailing edge of scrolled header (0, 3) and apply without changing fingerprint.
        let h3_id = grid.items.cell_entity(&0, &3).unwrap().stable_id();
        let h3 = grid.cx.world().presentation_input_bounds(h3_id).unwrap();
        let edge3 = (h3.x + h3.width - 2.0, h3.y + h3.height / 2.0);
        input
            .route(
                &mut grid.cx,
                pointer(PointerPhase::Down, edge3, InputModifiers::empty()),
            )
            .unwrap();
        input
            .route(
                &mut grid.cx,
                pointer(
                    PointerPhase::Move,
                    (edge3.0 + 35.0, edge3.1),
                    InputModifiers::empty(),
                ),
            )
            .unwrap();
        input
            .route(
                &mut grid.cx,
                pointer(
                    PointerPhase::Up,
                    (edge3.0 + 35.0, edge3.1),
                    InputModifiers::empty(),
                ),
            )
            .unwrap();
        let last = resize_events.lock().unwrap().pop().unwrap();
        assert_eq!(
            (last.column.as_ref(), last.extent, last.finished),
            ("c3", 95.0, true)
        );
        assert!(grid.layout.resize_column_by_key(&last.column, last.extent));
        // Equal-width column move preserves total_extent, detected via VirtualTableLayout::revision().
        assert!(grid.layout.move_column(2, 4));
        assert_eq!(grid.layout.column_index("c3"), Some(2));
        grid.sync();
        assert_eq!(grid.cell(0, 2).width, 95.0);
        assert_eq!(grid.cell(14, 2).width, 95.0);
        for column in [0, 2, 3, 4] {
            let head = grid.cell(0, column);
            let body = grid.cell(14, column);
            assert_eq!((head.x, head.width), (body.x, body.width));
        }
    }

    #[test]
    fn escape_and_pointer_cancel_restore_column_width_and_table_below_sibling_aligns() {
        let mut grid = Grid::new();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&heard);
        grid.cx
            .on(grid.table, move |_, event: &TableColumnResized, _| {
                sink.lock().unwrap().push(event.clone());
            })
            .unwrap();
        let header = grid.cell(0, 1);
        let edge = (
            header.x + header.width - 2.0,
            header.y + header.height / 2.0,
        );
        let mut input = HeadlessInput::bind(&mut grid.cx, document());
        let none = InputModifiers::empty();

        // Escape cancels drag back to initial width and drops capture.
        input
            .route(&mut grid.cx, pointer(PointerPhase::Down, edge, none))
            .unwrap();
        input
            .route(
                &mut grid.cx,
                pointer(PointerPhase::Move, (edge.0 + 30.0, edge.1), none),
            )
            .unwrap();
        input.route(&mut grid.cx, key("Escape", none)).unwrap();
        let events = std::mem::take(&mut *heard.lock().unwrap());
        assert_eq!(
            events.last().map(|e| (e.extent, e.finished)),
            Some((60.0, true))
        );
        assert!(grid.cx.world().pointer_captures(document()).is_empty());

        // PointerPhase::Cancel also cancels drag back to initial width.
        input
            .route(&mut grid.cx, pointer(PointerPhase::Down, edge, none))
            .unwrap();
        input
            .route(
                &mut grid.cx,
                pointer(PointerPhase::Move, (edge.0 + 25.0, edge.1), none),
            )
            .unwrap();
        input
            .route(&mut grid.cx, pointer(PointerPhase::Cancel, edge, none))
            .unwrap();
        let events = std::mem::take(&mut *heard.lock().unwrap());
        assert_eq!(
            events.last().map(|e| (e.extent, e.finished)),
            Some((60.0, true))
        );
        assert!(grid.cx.world().pointer_captures(document()).is_empty());

        // Table below an 80 px sibling inside a ScrollView offsets viewport & pinned header.
        let mut cx = AppContext::new();
        let scroll = cx
            .create_component(
                document(),
                ScrollView::new(ScrollAxes::Both).with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(WIDTH));
                    layout.height = Some(LengthSpec::Px(HEIGHT));
                }),
            )
            .unwrap();
        let wrapper = cx
            .create_component(document(), nana_ui_runtime::Stack::column(0.0))
            .unwrap();
        let banner = cx
            .create_component(
                document(),
                nana_ui_runtime::Stack::row(0.0).height(LengthSpec::Px(80.0)),
            )
            .unwrap();
        let table = cx.create_component(document(), Table::new()).unwrap();
        cx.append_child(scroll, wrapper).unwrap();
        cx.append_child(wrapper, banner).unwrap();
        cx.append_child(wrapper, table).unwrap();

        let layout = VirtualTableLayout::new(
            std::iter::repeat_n(20.0, 50),
            (0..3).map(|c| TableColumn::new(format!("c{c}"), 80.0)),
        );
        let mut items: VirtualTableItems<usize, usize> = VirtualTableItems::default();
        let sync_once = |cx: &mut AppContext, items: &mut VirtualTableItems<usize, usize>| {
            let work = cx.take_system_work();
            cx.resolve_styles(&work.style).unwrap();
            cx.layout_document(document(), LayoutViewport::new(WIDTH, HEIGHT))
                .unwrap();
            crate::VirtualTable::sync_retained_in(
                cx,
                scroll,
                table,
                items,
                &layout,
                [0.0, 0.0],
                0,
                [0, 1],
                &[],
                |i| i,
                |k| Some(*k),
                |i| i,
                |k| Some(*k),
                |_, _| TableRow::new(),
                |row, _, col, _| TableCell::new(format!("{row}/{col}")),
            )
            .unwrap();
            let work = cx.take_system_work();
            cx.resolve_styles(&work.style).unwrap();
            cx.layout_document(document(), LayoutViewport::new(WIDTH, HEIGHT))
                .unwrap();
        };

        sync_once(&mut cx, &mut items);
        let head = items.row_entity(&0).unwrap().stable_id();
        assert_eq!(
            cx.world()
                .node_style(head)
                .unwrap()
                .layout
                .transforms
                .transform
                .unwrap()
                .f,
            0.0
        );

        cx.scroll_to(scroll, nana_ui_runtime::ScrollOffset { x: 0.0, y: 120.0 })
            .unwrap();
        sync_once(&mut cx, &mut items);
        assert_eq!(
            cx.world()
                .node_style(head)
                .unwrap()
                .layout
                .transforms
                .transform
                .unwrap()
                .f,
            40.0
        );
    }
}
