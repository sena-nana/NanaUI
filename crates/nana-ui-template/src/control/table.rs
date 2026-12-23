//! `Table`: a list of objects, a row each, a field of theirs per column. It
//! only shows; a press on a row is its `click`.

use std::sync::{Arc, LazyLock};

use nana_ui_core::{BorderSides, SelectionGesture, SemanticColorRole};
use nana_ui_runtime::view::{AnyView, IntoView, column, dynamic, entity_ref, widget};
use nana_ui_runtime::{
    DisplaySpec, FlexDirection, LayoutStyle, LengthSpec, NodeStyle, Table, TableCell, TableRow,
    WhiteSpaceSpec,
};
use nana_ui_widgets::TableSelectionRequested;
use serde_json::Value;

use super::Grows;
use super::lists::{Column, cell_text, columns};
use crate::allow::{Attr, AttrKind, Component};
use crate::props::Prop;

/// What the nodes of a table depend on; everything else is bound.
#[derive(Clone, PartialEq)]
struct Shape {
    columns: Vec<Column>,
    rows: usize,
}

pub(super) fn table() -> Component {
    Component::new("Table", |props| {
        let rows = props.get("rows");
        let shape = {
            let rows = rows.clone();
            props.get("columns").derive(move |given| {
                let (columns, problem) = given.with(columns);
                if let Some(problem) = problem {
                    given.warn(problem);
                }
                Shape {
                    columns,
                    rows: count(&rows),
                }
            })
        };
        let (label, click) = (props.get("label"), props.emitter("click"));
        let build = move |shape: &Shape| -> AnyView {
            let places: Arc<[_]> = (0..shape.rows).map(|_| entity_ref::<TableRow>()).collect();
            let head = widget(TableRow::new().style(row_style(true)))
                .children(shape.columns.iter().map(header).collect::<Vec<_>>());
            let mut views = vec![head];
            views.extend(places.iter().enumerate().map(|(at, place)| {
                let cells: Vec<_> = shape
                    .columns
                    .iter()
                    .map(|column| cell(&rows, at, column))
                    .collect();
                widget(TableRow::new().style(row_style(false)))
                    .entity_ref(*place)
                    .children(cells)
            }));
            let (label, click, rows) = (label.clone(), click.clone(), rows.clone());
            widget(Table::new())
                .bind(move |table: &mut Table| table.label = label.with(super::name))
                .children(views)
                .on_cx(move |_, asked: &TableSelectionRequested, cx| {
                    // The arrow keys only move between cells.
                    let pressed = matches!(
                        asked.gesture,
                        SelectionGesture::Press(_) | SelectionGesture::Toggle
                    );
                    let at = places.iter().position(|place| {
                        place.get().is_some_and(|row| row.stable_id() == asked.row)
                    });
                    if let (true, Some(at)) = (pressed, at)
                        && let Some(row) = rows.with(|rows| rows.get(at).cloned())
                    {
                        click.emit(row, cx);
                    }
                })
                .into_any()
        };
        props
            .style(column(), |around| around)
            .children((dynamic(shape, build),))
            .into_any()
    })
    .attr(Attr::of("columns", AttrKind::Columns))
    .attr(Attr::json("rows"))
    .attr(Attr::text("label"))
    .event("click")
    // The box around, the block that follows the columns, and the table.
    .nodes(3)
    .grows(Grows::Table)
}

fn count(rows: &Prop) -> usize {
    let count = rows.with(|rows| match rows {
        Value::Null => Some(0),
        Value::Array(rows) => Some(rows.len()),
        _ => None,
    });
    count.unwrap_or_else(|| {
        rows.warn("the attribute takes a list");
        0
    })
}

fn row_style(head: bool) -> NodeStyle {
    static ROW: LazyLock<Arc<LayoutStyle>> = LazyLock::new(|| {
        let mut layout = LayoutStyle {
            display: Some(DisplaySpec::Flex),
            direction: Some(FlexDirection::Row),
            min_height: Some(LengthSpec::Px(32.0)),
            flex_shrink: Some(0.0),
            ..LayoutStyle::default()
        };
        *layout.border_sides = BorderSides {
            bottom_width: Some(1.0),
            ..BorderSides::default()
        };
        Arc::new(layout)
    });
    let style = NodeStyle {
        layout: Arc::clone(&ROW),
        ..NodeStyle::default()
    };
    style.with_border_role(Some(if head {
        SemanticColorRole::Border
    } else {
        SemanticColorRole::BorderSoft
    }))
}

/// `cell` in the place of `column`.
fn placed(mut cell: TableCell, column: &Column) -> TableCell {
    let layout = Arc::make_mut(&mut cell.style.layout);
    layout.min_width = Some(LengthSpec::Px(0.0));
    layout.white_space = WhiteSpaceSpec::Nowrap;
    layout.text_overflow_ellipsis = true;
    match column.width {
        Some(width) => {
            layout.width = Some(LengthSpec::Px(width));
            layout.flex_shrink = Some(0.0);
        }
        None => {
            layout.flex_grow = Some(1.0);
            layout.flex_shrink = Some(1.0);
            layout.flex_basis = Some(LengthSpec::Px(0.0));
        }
    }
    cell.style.text_horizontal_alignment = column.align;
    cell
}

fn header(column: &Column) -> nana_ui_runtime::view::El<TableCell> {
    let mut cell = placed(TableCell::new(&*column.label).column_header(true), column);
    cell.style = cell.style.foreground(SemanticColorRole::Muted);
    widget(cell)
}

/// The cell of `column` in the row at `at`, which follows the data by
/// itself.
fn cell(rows: &Prop, at: usize, column: &Column) -> nana_ui_runtime::view::El<TableCell> {
    let mut cell = placed(TableCell::new(""), column);
    cell.style = cell.style.foreground(SemanticColorRole::Text);
    let (rows, key) = (rows.clone(), column.key.clone());
    widget(cell).bind(move |cell: &mut TableCell| {
        let (text, odd) = rows.with(|rows| {
            let value = rows.get(at).and_then(|row| row.get(&key));
            let text = value.map(cell_text);
            (text.clone().flatten(), text == Some(None))
        });
        if odd {
            rows.warn("a list or an object cannot be shown as text");
        }
        let text = text.unwrap_or_default();
        if *cell.value != *text {
            cell.value = text.as_ref().to_owned();
        }
    })
}
