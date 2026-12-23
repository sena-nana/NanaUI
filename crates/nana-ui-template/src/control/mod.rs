//! The controls a template has: NanaUI's own, declared the way a host
//! declares its components.

mod fields;
mod lists;
mod table;

use std::collections::BTreeMap;
use std::sync::Arc;

use nana_ui_core::{ButtonKind, Icon};
use nana_ui_runtime::Progress;
use nana_ui_runtime::view::{FieldWrite, IntoView, progress};
use serde_json::Value;

use crate::allow::{AllowList, Attr, AttrKind, Component};
use crate::node::Cost;

pub(crate) use lists::cell_text;

/// Elements every template has.
pub(crate) const BUILTIN_ELEMENTS: [&str; 15] = [
    "Column",
    "Row",
    "Inline",
    "Text",
    "Scroll",
    "VirtualList",
    "Progress",
    "Button",
    "TextInput",
    "TextArea",
    "Switch",
    "Select",
    "Segmented",
    "Slider",
    "Table",
];

/// Those among them that only make sense where something can come of using
/// them.
pub(crate) const INTERACTIVE_ELEMENTS: [&str; 7] = [
    "Button",
    "TextInput",
    "TextArea",
    "Switch",
    "Select",
    "Segmented",
    "Slider",
];

/// The built-in controls, for templates `allow` is for.
pub(crate) fn components(allow: &AllowList) -> BTreeMap<String, Arc<Component>> {
    [
        progress_component(),
        fields::button(&allow.icons),
        fields::text_input(),
        fields::text_area(),
        fields::switch(),
        fields::select(),
        fields::segmented(),
        fields::slider(),
        table::table(),
    ]
    .into_iter()
    .map(|component| (component.name.clone(), Arc::new(component)))
    .collect()
}

/// How the size of a component goes with its data, over what
/// [`Component::nodes`] says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Grows {
    /// By what its `options` list.
    Options,
    /// By a cell for each of its `columns` in each of its `rows`.
    Table,
}

/// What looks at a list an attribute holds now.
pub(crate) type ReadList<'a> = dyn FnMut(&Value) + 'a;

/// What a component that grows takes for the lists it is given. `list` reads
/// one of its attributes. Stops counting past `limit`.
pub(crate) fn grown(
    grows: Grows,
    limit: Cost,
    list: &mut dyn FnMut(&str, &mut ReadList<'_>),
) -> Cost {
    let mut cost = Cost::default();
    match grows {
        Grows::Options => list("options", &mut |options| {
            let (options, _) = lists::choices(options);
            cost.nodes = options.len();
            cost.bindings = options.len();
            cost.text = options.iter().map(|option| option.label.len()).sum();
        }),
        Grows::Table => {
            let mut columns = Vec::new();
            list("columns", &mut |value| (columns, _) = lists::columns(value));
            cost.nodes = 1 + columns.len();
            cost.text = columns.iter().map(|column| column.label.len()).sum();
            list("rows", &mut |rows| {
                for row in rows.as_array().into_iter().flatten() {
                    cost.nodes += 1 + columns.len();
                    cost.bindings += columns.len();
                    if !cost.within(limit) {
                        return;
                    }
                    cost.text += columns
                        .iter()
                        .filter_map(|column| cell_text(row.get(&column.key)?))
                        .map(|text| text.len())
                        .sum::<usize>();
                }
            });
        }
    }
    cost
}

/// What is wrong with a list written in the file for an attribute of `kind`.
pub(crate) fn check_list(kind: &AttrKind, value: &Value) -> Result<(), &'static str> {
    let problem = match kind {
        AttrKind::Options => lists::choices(value).1,
        AttrKind::Columns => lists::columns(value).1,
        _ => None,
    };
    problem.map_or(Ok(()), Err)
}

/// The kinds a button can be, by the names templates use.
const BUTTON_KINDS: [(&str, ButtonKind); 6] = [
    ("ghost", ButtonKind::Ghost),
    ("subtle", ButtonKind::Subtle),
    ("primary", ButtonKind::Primary),
    ("warning", ButtonKind::Warning),
    ("danger", ButtonKind::Danger),
    ("text", ButtonKind::Text),
];

/// Icons by the names a host gives them.
pub(crate) type Icons = BTreeMap<String, Icon>;

/// Text as a name a control may do without.
fn name(text: &Value) -> Option<Arc<str>> {
    let text = text.as_str().unwrap_or_default();
    (!text.is_empty()).then(|| Arc::from(text))
}

/// Writes how much is complete. The control clamps what it is constructed
/// with, but a changed field it takes as it is.
struct ProgressMax;

impl FieldWrite<Progress, f64> for ProgressMax {
    const FIELD: &'static str = "Progress.max";

    fn write(target: &mut Progress, value: f64) {
        target.max = Progress::new(0.0, value).max;
    }

    fn differs(target: &Progress, value: &f64) -> bool {
        target.max != Progress::new(0.0, *value).max
    }
}

fn progress_component() -> Component {
    Component::new("Progress", |props| {
        let thickness = props
            .get("thickness")
            .map(|thickness| thickness.as_f64().map(|thickness| thickness as f32));
        props
            .style(progress(1.0), |progress| {
                progress
                    .prop::<f64, ProgressMax>(props.get("max").number())
                    .value(props.get("value").number())
                    .label(props.get("label").map(name))
                    .indeterminate(props.get("indeterminate").bool())
                    .thickness(thickness)
            })
            .into_any()
    })
    .attr(Attr::number("value"))
    .attr(Attr::number("max").default_value(1))
    .attr(Attr::text("label"))
    .attr(Attr::bool("indeterminate"))
    .attr(Attr::number("thickness").default_value(Value::Null))
}
