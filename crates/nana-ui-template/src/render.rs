//! Builds the view of an instance from its template.
//!
//! Everything goes through the public view layer, the way `view!` output
//! does: a control per element, a binding per value that can change,
//! `dynamic` for `v-if` and `each` for `v-for`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use nana_ui_runtime::view::{
    AnyView, Computed, IntoView, PropSource, StyledComponent, column, computed, dynamic, each,
    inline_pieces, row, text, widget,
};
use nana_ui_runtime::{
    InlineFlow, LayoutStyle, LengthSpec, OverflowSpec, PositionSpec, ScrollAxes, ScrollView, Stack,
};
use nana_ui_widgets::view::each_virtual;
use serde_json::Value;

use crate::env::{ClassPath, Env, Row};
use crate::expr::{Expr, Local, Val, text_of};
use crate::instance::Signals;
use crate::limits::{MAX_VIRTUAL_ROWS, VIRTUAL_ROWS_IN_VIEW};
use crate::node::{Branch, Element, Kind, Node, Piece, Repeat, TextRun};
use crate::props::{Props, styled};
use crate::template::Template;

/// The view of an instance: the template's root in a container that keeps it
/// in its place. The container cuts off what the template paints outside of
/// it, and orders the template's layers among themselves instead of among
/// the host's.
///
/// `fill` gives the container the size of the space it is put in, so that a
/// root of 100% height covers it. Otherwise it is as high as its content.
pub(crate) fn instance(template: &Template, signals: Signals, fill: bool) -> AnyView {
    static FRAME: LazyLock<Arc<LayoutStyle>> = LazyLock::new(|| {
        let mut layout = LayoutStyle::clone(&Stack::column(0.0).node_style().layout);
        layout.position = PositionSpec::Relative;
        layout.isolation = true;
        layout.overflow_x = OverflowSpec::Hidden;
        layout.overflow_y = OverflowSpec::Hidden;
        Arc::new(layout)
    });
    let env = Env {
        template: Arc::clone(&template.0),
        signals,
        row: None,
        classes: None,
    };
    let mut frame = Stack::column(0.0);
    frame.node_style_mut().layout = Arc::clone(&FRAME);
    if fill {
        frame = frame.width(LengthSpec::Fill).height(LengthSpec::Fill);
    }
    widget(frame)
        .children(element(&template.0.root, &env))
        .into_any()
}

/// Build `element`. Recurses as deep as the markup nests, which the reader
/// has limited.
pub(crate) fn element(element: &Arc<Element>, env: &Env) -> AnyView {
    let env = enter(element, env);
    match &element.kind {
        Kind::Column(nodes) => styled(column(), &env, element)
            .children(children(nodes, &env))
            .into_any(),
        Kind::Row(nodes) => styled(row(), &env, element)
            .children(children(nodes, &env))
            .into_any(),
        Kind::Scroll(nodes) => styled(
            widget(ScrollView::fill(ScrollAxes::Vertical)),
            &env,
            element,
        )
        .children(children(nodes, &env))
        .into_any(),
        Kind::Virtual(repeat, row_height) => {
            // The template sizes the box around, not the part that scrolls:
            // that one has to keep an end.
            let around = Stack::column(0.0).with_layout(fills);
            styled(widget(around), &env, element)
                .children((virtual_rows(repeat, *row_height, &env),))
                .into_any()
        }
        Kind::Text(run) => styled(text(run_source(run, &env)), &env, element).into_any(),
        Kind::Inline(pieces) => {
            let mut content = inline_pieces();
            for piece in pieces {
                content = match piece {
                    Piece::Text(run) => content.text(run_source(run, &env)),
                    Piece::Node(child) => content.child(node(child, &env)),
                };
            }
            styled(widget(InlineFlow::new("")), &env, element)
                .inline_children(content)
                .into_any()
        }
        Kind::Component(component, _) => (component.build)(&Props {
            env,
            element: Arc::clone(element),
        }),
    }
}

/// `env` for `element` and what is inside it.
fn enter(element: &Arc<Element>, env: &Env) -> Env {
    let mut inner = env.clone();
    if env.template.follows_classes {
        let bound = element.bound_class.as_ref().map(|_| {
            let element = Arc::clone(element);
            let env = env.clone();
            computed(move || {
                element
                    .bound_class
                    .as_ref()
                    .map_or_else(Vec::new, |class| env.classes(class))
            })
        });
        inner.classes = Some(Arc::new(ClassPath {
            outer: env.classes.clone(),
            element: Arc::clone(element),
            bound,
        }));
    }
    inner
}

fn children(nodes: &[Node], env: &Env) -> Vec<AnyView> {
    nodes.iter().map(|child| node(child, env)).collect()
}

fn node(node: &Node, env: &Env) -> AnyView {
    match node {
        Node::Element(child) => element(child, env),
        Node::Choice(branches) => choice(branches, env),
        Node::Repeat(repeat) => rows(repeat, env),
    }
}

fn run_source(run: &Arc<TextRun>, env: &Env) -> PropSource<String> {
    if run.is_constant() {
        return PropSource::Const(env.text(run));
    }
    let run = Arc::clone(run);
    let env = env.clone();
    PropSource::Dyn(Box::new(move || env.text(&run)))
}

/// `v-if`: the number of the branch that holds is what the block switches
/// on, so data that changes without changing it rebuilds nothing.
fn choice(branches: &Arc<[Branch]>, env: &Env) -> AnyView {
    let tests = Arc::clone(branches);
    let tests_env = env.clone();
    let branches = Arc::clone(branches);
    let env = env.clone();
    let chosen = move || {
        tests.iter().position(|branch| {
            branch
                .test
                .as_ref()
                .is_none_or(|test| tests_env.eval(test, |value| value.truthy()))
        })
    };
    dynamic(chosen, move |chosen: &Option<usize>| {
        match chosen.and_then(|at| branches.get(at)) {
            Some(branch) => element(&branch.element, &env),
            None => ().into_any(),
        }
    })
    .into_any()
}

/// What `:key` identifies a row by.
#[derive(Clone, PartialEq, Eq, Hash)]
enum RowKey {
    Text(Arc<str>),
    Number(Arc<str>),
    Bool(bool),
    /// The key was missing, so the row goes by its place.
    Place(usize),
}

/// The rows of a `v-for` right now.
#[derive(Clone, Default, PartialEq)]
struct Rows {
    order: Vec<RowKey>,
    by_key: HashMap<RowKey, Local>,
}

/// `v-for`. The list is read once per change into `rows`; each row then
/// looks its own item up by key, so a change to one item reaches one row,
/// and a move reaches none.
fn rows(repeat: &Arc<Repeat>, env: &Env) -> AnyView {
    let (order, row) = keyed(repeat, env, usize::MAX);
    each(order, RowKey::clone, row).into_any()
}

/// The rows of a `VirtualList`: the same, but only those in view exist.
fn virtual_rows(repeat: &Arc<Repeat>, row_height: f32, env: &Env) -> AnyView {
    let (order, row) = keyed(repeat, env, MAX_VIRTUAL_ROWS);
    let scroll = ScrollView::fill(ScrollAxes::Vertical).with_layout(|layout| {
        layout.max_height = Some(LengthSpec::Px(row_height * VIRTUAL_ROWS_IN_VIEW as f32));
    });
    each_virtual(order, RowKey::clone, row_height, row)
        .scroll_view(scroll)
        .into_any()
}

/// As large as the space there is, or as the content where that has no end.
fn fills(layout: &mut LayoutStyle) {
    let fill = ScrollView::fill(ScrollAxes::Vertical).style.layout;
    *layout = LayoutStyle {
        width: fill.width,
        height: fill.height,
        min_width: fill.min_width,
        min_height: fill.min_height,
        flex_grow: fill.flex_grow,
        flex_shrink: fill.flex_shrink,
        allow_shrink: fill.allow_shrink,
        ..layout.clone()
    };
}

/// The keys of a loop's first `most` rows in order, and what builds the row
/// of one.
fn keyed(
    repeat: &Arc<Repeat>,
    env: &Env,
    most: usize,
) -> (
    Computed<Vec<RowKey>>,
    impl Fn(RowKey) -> AnyView + Send + 'static,
) {
    let rows = {
        let repeat = Arc::clone(repeat);
        let env = env.clone();
        let last = RefCell::new(Rows::default());
        computed(move || {
            let rows = read_rows(&repeat, &env, &last.borrow(), most);
            last.replace(rows.clone());
            rows
        })
    };
    let order = computed(move || rows.with(|rows| rows.order.clone()));
    let repeat = Arc::clone(repeat);
    let env = env.clone();
    let build = move |key: RowKey| {
        // A row about to go may be read once more after its item has left:
        // it keeps showing what it showed.
        let last = RefCell::new(Local {
            item: Arc::new(Value::Null),
            index: 0,
        });
        let local = computed(move || {
            if let Some(local) = rows.with(|rows| rows.by_key.get(&key).cloned()) {
                last.replace(local);
            }
            last.borrow().clone()
        });
        let mut env = env.clone();
        env.row = Some(Arc::new(Row {
            outer: env.row.take(),
            local,
        }));
        element(&repeat.element, &env)
    };
    (order, build)
}

/// Read the list and give every item its key. Items equal to the ones they
/// replace keep their allocation, which is what lets rows compare cheaply.
fn read_rows(repeat: &Repeat, env: &Env, last: &Rows, most: usize) -> Rows {
    let items: Vec<Arc<Value>> = env.eval(&repeat.list, |list| match list {
        Val::Null => Vec::new(),
        Val::Json(Value::Array(items)) => {
            if items.len() > most {
                env.template
                    .warn(&repeat.list, "the list is too long; its end is left out");
            }
            items
                .iter()
                .take(most)
                .enumerate()
                .map(|(at, item)| {
                    let same = last
                        .order
                        .get(at)
                        .and_then(|key| last.by_key.get(key))
                        .filter(|local| *local.item == *item);
                    same.map_or_else(|| Arc::new(item.clone()), |local| Arc::clone(&local.item))
                })
                .collect()
        }
        _ => {
            env.template.warn(&repeat.list, "`v-for` needs a list");
            Vec::new()
        }
    });
    let mut rows = Rows::default();
    for (index, item) in items.into_iter().enumerate() {
        let local = Local { item, index };
        let key = row_key(repeat, env, &local);
        if rows.by_key.contains_key(&key) {
            env.template
                .warn(&repeat.key, "two items have the same key; one is not shown");
            continue;
        }
        rows.by_key.insert(key.clone(), local);
        rows.order.push(key);
    }
    rows
}

fn row_key(repeat: &Repeat, env: &Env, local: &Local) -> RowKey {
    env.eval_row(&repeat.key, local, |key| match key {
        Val::Bool(value) => RowKey::Bool(value),
        Val::Text(key) => RowKey::Text(key.into()),
        Val::Null => place(&repeat.key, env, local.index),
        key => match text_of(&key) {
            Some(number) => RowKey::Number(number.into()),
            None => place(&repeat.key, env, local.index),
        },
    })
}

fn place(key: &Expr, env: &Env, index: usize) -> RowKey {
    env.template
        .warn(key, "an item has no key; its place in the list is used");
    RowKey::Place(index)
}
