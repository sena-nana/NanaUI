//! What a host component reads its attributes and styles through.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use nana_ui_runtime::LayoutStyle;
use nana_ui_runtime::view::{El, FieldWrite, PropSource, StyledComponent, signal};
use serde_json::{Number, Value};

use crate::allow::AttrKind;
use crate::env::Env;
use crate::event::{Emitter, Model};
use crate::expr::{Val, text_of};
use crate::limits::MAX_TEXT_BYTES;
use crate::node::{AttrSource, AttrValue, Element, ElementStyle, Kind};
use crate::style::Matched;
use crate::template::Compiled;

/// The attributes and styles of one place a component appears in.
pub struct Props {
    pub(crate) env: Env,
    pub(crate) element: Arc<Element>,
}

impl Props {
    /// The attribute `name`. One the component did not declare reads as
    /// `null`.
    pub fn get(&self, name: &str) -> Prop {
        let at = match &self.element.kind {
            Kind::Component(_, attrs) => attrs.iter().position(|attr| attr.name == name),
            _ => None,
        };
        Prop {
            env: self.env.clone(),
            element: Arc::clone(&self.element),
            at,
        }
    }

    /// Sends the event `name`, one of the component's
    /// [`Component::event`](crate::Component::event)s:
    ///
    /// ```ignore
    /// let select = props.emitter("select");
    /// button("…").on_cx(move |_, _: &Activate, cx| select.emit(id.clone(), cx))
    /// ```
    pub fn emitter(&self, name: &str) -> Emitter {
        Emitter {
            env: self.env.clone(),
            element: Arc::clone(&self.element),
            at: self
                .element
                .events
                .iter()
                .position(|event| event.on == name),
        }
    }

    /// Writes what `v-model` binds the component's
    /// [`Component::model`](crate::Component::model) attribute to. Reading
    /// it is [`Self::get`] of that attribute.
    pub fn model(&self) -> Model {
        Model {
            env: self.env.clone(),
            element: Arc::clone(&self.element),
        }
    }

    /// Build `element` with `build` and lay the styles the template gives it
    /// over the result: over the look `element` starts with and over
    /// whatever `build` binds, whenever either changes. Styles have no
    /// effect on a component that does not use this.
    ///
    /// ```ignore
    /// props.style(column(), |column| column.width(width))
    /// ```
    #[track_caller]
    pub fn style<C, K, K2>(
        &self,
        element: El<C, K>,
        build: impl FnOnce(El<C, K>) -> El<C, K2>,
    ) -> El<C, K2>
    where
        C: StyledComponent + nana_ui_runtime::ComponentView,
    {
        if let ElementStyle::Fixed(matched) = &self.element.style
            && matched.is_empty()
        {
            return build(element);
        }
        // Bindings of one node run together and in the order they were
        // added, so the host's sit between taking the template's styles off
        // and putting them back on.
        let layers = Arc::new(Layers::default());
        let element = element.prop::<Arc<Layers>, StylesOff>(signal(Arc::clone(&layers)));
        let env = self.env.clone();
        let own = Arc::clone(&self.element);
        build(element).prop::<Layered, StylesOn>(PropSource::Dyn(Box::new(move || Layered {
            template: Arc::clone(&env.template),
            matched: match &own.style {
                ElementStyle::Fixed(matched) => Arc::clone(matched),
                ElementStyle::Bound { .. } => env.matched(),
            },
            layers: Arc::clone(&layers),
        })))
    }
}

/// What lies under the template's styles on one node of a host component.
#[derive(Default)]
struct Layers(Mutex<Option<(Arc<LayoutStyle>, Matched)>>);

impl Layers {
    fn get(&self) -> MutexGuard<'_, Option<(Arc<LayoutStyle>, Matched)>> {
        // Holds one assignment at a time: a panic leaves nothing half done.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Clone)]
struct Layered {
    template: Arc<Compiled>,
    matched: Matched,
    layers: Arc<Layers>,
}

/// Puts back the layout the host left before the template's styles.
struct StylesOff;

impl<C: StyledComponent> FieldWrite<C, Arc<Layers>> for StylesOff {
    const FIELD: &'static str = "style.layout";

    fn write(target: &mut C, layers: Arc<Layers>) {
        if let Some((under, _)) = &*layers.get() {
            target.node_style_mut().layout = Arc::clone(under);
        }
    }

    /// Alone it changes nothing: [`StylesOn`] always follows.
    fn differs(_: &C, _: &Arc<Layers>) -> bool {
        false
    }
}

/// Lays the template's styles over what the host's bindings left.
struct StylesOn;

impl<C: StyledComponent> FieldWrite<C, Layered> for StylesOn {
    const FIELD: &'static str = "style.layout";

    fn write(target: &mut C, value: Layered) {
        let under = Arc::clone(&target.node_style().layout);
        target.node_style_mut().layout = value.template.styles.layout(&under, &value.matched);
        *value.layers.get() = Some((under, value.matched));
    }

    /// Other rules. A change of the host's own bindings shows in those.
    fn differs(_: &C, value: &Layered) -> bool {
        value
            .layers
            .get()
            .as_ref()
            .is_none_or(|(_, matched)| *matched != value.matched)
    }
}

/// One attribute, as a value that may change.
#[derive(Clone)]
pub struct Prop {
    env: Env,
    element: Arc<Element>,
    at: Option<usize>,
}

impl Prop {
    fn attr(&self) -> Option<&AttrValue> {
        match &self.element.kind {
            Kind::Component(_, attrs) => attrs.get(self.at?),
            _ => None,
        }
    }

    /// Read the value now, tracked like a signal. `null` and a value of the
    /// wrong type read as the attribute's default.
    pub fn with<R>(&self, read: impl FnOnce(&Value) -> R) -> R {
        let Some(attr) = self.attr() else {
            return read(&Value::Null);
        };
        let expr = match &attr.source {
            AttrSource::Fixed(value) => return read(value),
            AttrSource::Bound(expr) => expr,
        };
        self.env.eval(expr, |value| {
            if value.is_null() {
                return read(&attr.default);
            }
            // Handing over a field of the data copies nothing.
            if attr.kind.is_data()
                && let Val::Json(value) = value
            {
                return read(value);
            }
            match coerce(&attr.kind, value) {
                Ok(value) => read(&value),
                Err(what) => {
                    self.env.template.warn(expr, what);
                    read(&attr.default)
                }
            }
        })
    }

    /// `read` applied to the value, for a setter of the control: constant
    /// when the attribute is, otherwise followed as data changes.
    pub fn map<T: 'static>(&self, read: impl Fn(&Value) -> T + Send + 'static) -> PropSource<T> {
        let constant = match self.attr().map(|attr| &attr.source) {
            Some(AttrSource::Bound(expr)) => expr.is_constant(),
            Some(AttrSource::Fixed(_)) | None => true,
        };
        if constant {
            return PropSource::Const(self.with(read));
        }
        let prop = self.clone();
        PropSource::Dyn(Box::new(move || prop.with(&read)))
    }

    /// `read` applied to the attribute itself, again whenever what it read
    /// changes: for a value that takes more than this attribute, or that
    /// may have to be complained about.
    pub(crate) fn derive<T: 'static>(
        &self,
        read: impl Fn(&Self) -> T + Send + 'static,
    ) -> PropSource<T> {
        let prop = self.clone();
        PropSource::Dyn(Box::new(move || read(&prop)))
    }

    /// Note that the value is not what the control can use.
    pub(crate) fn warn(&self, message: &str) {
        if let Some(AttrSource::Bound(expr)) = self.attr().map(|attr| &attr.source) {
            self.env.template.warn(expr, message);
        }
    }

    /// The value of a text or one-of attribute.
    pub fn text(&self) -> PropSource<String> {
        self.map(|value| value.as_str().unwrap_or_default().to_owned())
    }

    /// The value of a number attribute.
    pub fn number(&self) -> PropSource<f64> {
        self.map(|value| value.as_f64().unwrap_or_default())
    }

    /// The value of a true-or-false attribute.
    pub fn bool(&self) -> PropSource<bool> {
        self.map(|value| value.as_bool().unwrap_or_default())
    }
}

/// `value` as what an attribute of `kind` holds.
pub(crate) fn coerce(kind: &AttrKind, value: Val<'_>) -> Result<Value, &'static str> {
    match kind {
        AttrKind::Json | AttrKind::Options | AttrKind::Columns => Ok(value.into_json()),
        AttrKind::Text => text_of(&value)
            .map(|text| {
                let end = text.floor_char_boundary(MAX_TEXT_BYTES);
                Value::String(text[..end].to_owned())
            })
            .ok_or("the attribute takes text"),
        AttrKind::Number => value
            .as_number()
            .and_then(Number::from_f64)
            .map(Value::Number)
            .ok_or("the attribute takes a number"),
        AttrKind::Bool => match value {
            Val::Bool(value) => Ok(Value::Bool(value)),
            _ => Err("the attribute takes `true` or `false`"),
        },
        AttrKind::OneOf(values) => match value {
            Val::Text(text) if values.iter().any(|known| *known == *text) => {
                Ok(Value::String(text.into_owned()))
            }
            _ => Err("the attribute does not take this value"),
        },
    }
}

/// The template's rules for one of its own elements, written over the layout the element
/// was built with.
#[derive(Clone)]
struct Composed {
    template: Arc<Compiled>,
    matched: Matched,
    /// The layout before any rule, kept when rules can change: the next set
    /// must start from it, not from the last result.
    base: Option<Arc<OnceLock<Arc<LayoutStyle>>>>,
}

impl Composed {
    fn over(&self, current: &Arc<LayoutStyle>) -> Arc<LayoutStyle> {
        let base = match &self.base {
            Some(base) => base.get_or_init(|| Arc::clone(current)),
            None => current,
        };
        self.template.styles.layout(base, &self.matched)
    }
}

/// Writes [`Composed`] into any control with a style.
struct ComposedLayout;

impl<C: StyledComponent> FieldWrite<C, Composed> for ComposedLayout {
    const FIELD: &'static str = "style.layout";

    fn write(target: &mut C, value: Composed) {
        let layout = value.over(&target.node_style().layout);
        target.node_style_mut().layout = layout;
    }

    fn differs(target: &C, value: &Composed) -> bool {
        let current = &target.node_style().layout;
        let next = value.over(current);
        !Arc::ptr_eq(current, &next) && **current != *next
    }
}

#[track_caller]
pub(crate) fn styled<C, K>(target: El<C, K>, env: &Env, element: &Element) -> El<C, K>
where
    C: StyledComponent + nana_ui_runtime::ComponentView,
{
    let source = match &element.style {
        ElementStyle::Fixed(matched) if matched.is_empty() => return target,
        ElementStyle::Fixed(matched) => PropSource::Const(Composed {
            template: Arc::clone(&env.template),
            matched: Arc::clone(matched),
            base: None,
        }),
        ElementStyle::Bound { .. } => {
            let env = env.clone();
            let base = Arc::new(OnceLock::new());
            PropSource::Dyn(Box::new(move || Composed {
                template: Arc::clone(&env.template),
                matched: env.matched(),
                base: Some(Arc::clone(&base)),
            }))
        }
    };
    target.prop::<Composed, ComposedLayout>(source)
}
