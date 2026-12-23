//! Controls that take input: buttons, text, switches, choices and sliders.
//!
//! Each writes the state its `v-model` binds first and then sends its event,
//! so that the event's arguments see the new state. A write can be cut or
//! refused; the control then goes back to what the state says.

use std::sync::Arc;

use nana_ui_core::ButtonKind;
use nana_ui_runtime::view::{
    AnyView, FieldWrite, IntoView, button as button_view, column, dynamic, segmented as segments,
    segmented_option, select as select_view, switch as switch_view, text_area as text_area_view,
    text_input as text_input_view,
};
use nana_ui_runtime::{
    Activate, RangeChanged, RangeInput, SegmentedControl, SegmentedOption, SegmentedOptionChosen,
    Select, SelectChanged, SelectOption, Switch, TextArea, TextChanged, TextInput, TextInputState,
    TextSubmitted, ToggleChanged,
};
use nana_ui_widgets::RangeField;
use nana_ui_widgets::view::{SliderElExt, slider as slider_view};
use serde_json::Value;

use super::lists::{Choice, choices};
use super::{BUTTON_KINDS, Grows, Icons, name};
use crate::allow::{Attr, AttrKind, Component};
use crate::event::Model;
use crate::props::Prop;

pub(super) fn button(icons: &Icons) -> Component {
    let names = icons.keys().map(String::as_str);
    let icon = Attr::one_of("icon", names).default_value(Value::Null);
    let icons = icons.clone();
    Component::new("Button", move |props| {
        let icons = icons.clone();
        let icon = props
            .get("icon")
            .map(move |icon| icons.get(icon.as_str()?).copied());
        let kind = props.get("kind").map(|kind| {
            let known = BUTTON_KINDS.iter().find(|(name, _)| kind == name);
            known.map_or(ButtonKind::Ghost, |(_, kind)| *kind)
        });
        let click = props.emitter("click");
        props
            .style(button_view(props.get("label").text()), |button| {
                button
                    .icon(icon)
                    .kind(kind)
                    .accessible_name(props.get("name").text())
                    .disabled(props.get("disabled").bool())
            })
            .on_cx(move |_, _: &Activate, cx| click.emit(Value::Null, cx))
            .into_any()
    })
    .attr(Attr::text("label"))
    .attr(Attr::text("name"))
    .attr(icon)
    .attr(Attr::one_of("kind", BUTTON_KINDS.map(|(name, _)| name)))
    .attr(Attr::bool("disabled"))
    .event("click")
}

/// `typed` to the state, and what the control holds after that.
fn keep(state: &mut TextInputState, value: &Prop, model: &Model, typed: String) -> String {
    if !model.is_used() {
        return typed;
    }
    model.set(typed);
    let kept = value.with(|value| value.as_str().unwrap_or_default().to_owned());
    if state.value != kept {
        state.replace_value(kept.clone());
    }
    kept
}

fn text_field(component: Component) -> Component {
    component
        .attr(Attr::text("value"))
        .attr(Attr::text("label"))
        .attr(Attr::text("placeholder"))
        .attr(Attr::bool("disabled"))
        .event("change")
        .event("submit")
        .model("value")
}

pub(super) fn text_input() -> Component {
    text_field(Component::new("TextInput", |props| {
        let (value, model) = (props.get("value"), props.model());
        let (change, submit) = (props.emitter("change"), props.emitter("submit"));
        props
            .style(text_input_view(), |input| {
                input
                    .value(value.text())
                    .label(props.get("label").map(name))
                    .placeholder(props.get("placeholder").map(shared))
                    .disabled(props.get("disabled").bool())
            })
            .on_cx(move |input: &mut TextInput, event: &TextChanged, cx| {
                let typed = event.value.to_string();
                let kept = keep(&mut input.state, &value, &model, typed);
                change.emit(kept, cx);
            })
            .on_cx(move |_, event: &TextSubmitted, cx| submit.emit(event.value.clone(), cx))
            .into_any()
    }))
}

/// Enter submits where the template asks for `submit`, and breaks the line
/// everywhere else.
pub(super) fn text_area() -> Component {
    text_field(Component::new("TextArea", |props| {
        let (value, model) = (props.get("value"), props.model());
        let (change, submit) = (props.emitter("change"), props.emitter("submit"));
        let submits = submit.is_used();
        props
            .style(text_area_view(), |area| {
                area.value(value.text())
                    .label(props.get("label").map(name))
                    .placeholder(props.get("placeholder").map(shared))
                    .disabled(props.get("disabled").bool())
                    .submit_on_enter(submits)
            })
            .on_cx(move |area: &mut TextArea, event: &TextChanged, cx| {
                let typed = event.value.to_string();
                let kept = keep(&mut area.state, &value, &model, typed);
                change.emit(kept, cx);
            })
            .on_cx(move |_, event: &TextSubmitted, cx| submit.emit(event.value.clone(), cx))
            .into_any()
    }))
}

fn shared(text: &Value) -> Arc<str> {
    Arc::from(text.as_str().unwrap_or_default())
}

pub(super) fn switch() -> Component {
    Component::new("Switch", |props| {
        let (checked, model, change) =
            (props.get("checked"), props.model(), props.emitter("change"));
        props
            .style(switch_view(props.get("label").text()), |switch| {
                switch
                    .checked(checked.bool())
                    .disabled(props.get("disabled").bool())
            })
            .on_cx(move |switch: &mut Switch, event: &ToggleChanged, cx| {
                if model.is_used() {
                    model.set(event.checked);
                    switch.checked = checked.with(|checked| checked == true);
                }
                change.emit(event.checked, cx);
            })
            .into_any()
    })
    .attr(Attr::text("label"))
    .attr(Attr::bool("checked"))
    .attr(Attr::bool("disabled"))
    .event("change")
    .model("checked")
}

fn choosing(component: Component) -> Component {
    component
        .attr(Attr::text("value"))
        .attr(Attr::of("options", AttrKind::Options))
        .attr(Attr::text("label"))
        .attr(Attr::bool("disabled"))
        .event("change")
        .model("value")
        .grows(Grows::Options)
}

/// The options there are now, noting what could not be read of them.
fn offered(options: &Prop) -> Vec<Choice> {
    let (choices, problem) = options.with(choices);
    if let Some(problem) = problem {
        options.warn(problem);
    }
    choices
}

pub(super) fn select() -> Component {
    choosing(Component::new("Select", |props| {
        let (value, model, change) = (props.get("value"), props.model(), props.emitter("change"));
        let options = props.get("options");
        props
            .style(select_view(), |select| {
                select
                    .value(value.map(name))
                    .options(options.derive(|options| {
                        offered(options)
                            .into_iter()
                            .map(|choice| {
                                SelectOption::new(choice.value, choice.label)
                                    .disabled(choice.disabled)
                            })
                            .collect::<Vec<_>>()
                    }))
                    .label(props.get("label").map(name))
                    .placeholder(props.get("placeholder").map(name))
                    .disabled(props.get("disabled").bool())
            })
            .on_cx(move |select: &mut Select, event: &SelectChanged, cx| {
                if model.is_used() {
                    model.set(&*event.value);
                    select.value = value.with(name);
                }
                change.emit(&*event.value, cx);
            })
            .into_any()
    }))
    .attr(Attr::text("placeholder"))
}

/// The options are built again when they change: the control keeps them as
/// its own children and has none it could look up by value.
pub(super) fn segmented() -> Component {
    choosing(
        Component::new("Segmented", |props| {
            let options = props.get("options");
            let value = props.get("value");
            let label = props.get("label");
            let disabled = props.get("disabled");
            let (model, change) = (props.model(), props.emitter("change"));
            let build = move |choices: &Vec<Choice>| -> AnyView {
                let options: Vec<_> = choices
                    .iter()
                    .map(|choice| {
                        let (own, shown) = (Arc::clone(&choice.value), Arc::clone(&choice.value));
                        let (model, change, fixed) =
                            (model.clone(), change.clone(), choice.disabled);
                        let state = value.clone();
                        segmented_option(Arc::clone(&choice.label))
                            .selected(value.map(move |value| value.as_str() == Some(&*shown)))
                            .disabled(disabled.map(move |disabled| fixed || disabled == true))
                            .on_cx(
                                move |_: &mut SegmentedOption, _: &SegmentedOptionChosen, cx| {
                                    model.set(&*own);
                                    let sent = if model.is_used() {
                                        state.with(Value::clone)
                                    } else {
                                        Value::from(&*own)
                                    };
                                    change.emit(sent, cx);
                                },
                            )
                    })
                    .collect();
                let label = label.map(name);
                segments()
                    .prop::<Option<Arc<str>>, SegmentedLabel>(label)
                    .children(options)
                    .into_any()
            };
            props
                .style(column(), |around| around)
                .children((dynamic(options.derive(offered), build),))
                .into_any()
        })
        .nodes(3),
    )
}

struct SegmentedLabel;

impl FieldWrite<SegmentedControl, Option<Arc<str>>> for SegmentedLabel {
    const FIELD: &'static str = "SegmentedControl.label";

    fn write(target: &mut SegmentedControl, value: Option<Arc<str>>) {
        target.label = value;
    }

    fn differs(target: &SegmentedControl, value: &Option<Arc<str>>) -> bool {
        target.label != *value
    }
}

/// Farthest from zero a slider goes: past it steps are lost to rounding.
const SLIDER_REACH: f64 = 1e9;

/// Where a slider stands and between what. Written together, since the value
/// has to be held inside bounds that change as well.
#[derive(Clone, Copy, PartialEq)]
struct Track {
    value: f64,
    minimum: f64,
    maximum: f64,
    step: f64,
}

impl Track {
    /// As the control repairs it.
    fn field(self) -> RangeField {
        let held = |value: f64| value.clamp(-SLIDER_REACH, SLIDER_REACH);
        RangeField::new(
            self.value,
            held(self.minimum),
            held(self.maximum),
            self.step,
        )
    }
}

impl FieldWrite<RangeField, Self> for Track {
    const FIELD: &'static str = "RangeField.value";

    fn write(target: &mut RangeField, track: Self) {
        let next = track.field();
        target.minimum = next.minimum;
        target.maximum = next.maximum;
        target.step = next.step;
        target.page_step = next.page_step;
        // What is dragged stays under the pointer.
        target.value = if target.dragging.is_some() {
            next.quantize(target.value)
        } else {
            next.value
        };
    }

    fn differs(target: &RangeField, track: &Self) -> bool {
        let next = track.field();
        (target.minimum, target.maximum, target.step) != (next.minimum, next.maximum, next.step)
            || (target.dragging.is_none() && target.value != next.value)
    }
}

/// The state follows while the thumb is dragged; `change` comes once it is
/// let go.
pub(super) fn slider() -> Component {
    Component::new("Slider", |props| {
        let bounds = [props.get("min"), props.get("max"), props.get("step")];
        let track = props.get("value").derive(move |value| {
            let number = |prop: &Prop| prop.with(Value::as_f64);
            Track {
                value: number(value).unwrap_or(f64::NAN),
                minimum: number(&bounds[0]).unwrap_or(f64::NAN),
                maximum: number(&bounds[1]).unwrap_or(f64::NAN),
                step: number(&bounds[2]).unwrap_or(f64::NAN),
            }
        });
        let (live, model) = (props.model(), props.model());
        let change = props.emitter("change");
        props
            .style(slider_view(0.0, 1.0, 0.01), |slider| {
                slider
                    .prop::<Track, Track>(track)
                    .label(props.get("label").map(name))
                    .disabled(props.get("disabled").bool())
            })
            .on(move |event: &RangeInput| live.set(event.value))
            .on_cx(move |_, event: &RangeChanged, cx| {
                model.set(event.value);
                change.emit(event.value, cx);
            })
            .into_any()
    })
    .attr(Attr::number("value").default_value(Value::Null))
    .attr(Attr::number("min"))
    .attr(Attr::number("max").default_value(100))
    .attr(Attr::number("step").default_value(1))
    .attr(Attr::text("label"))
    .attr(Attr::bool("disabled"))
    .event("change")
    .model("value")
}
