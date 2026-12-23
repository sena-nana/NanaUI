//! What a host component reads its attributes and styles through.

use std::sync::{Arc, OnceLock};

use nana_ui_runtime::LayoutStyle;
use nana_ui_runtime::view::{El, FieldWrite, PropSource, StyledComponent};
use serde_json::{Number, Value};

use crate::allow::AttrKind;
use crate::env::Env;
use crate::expr::{Val, text_of};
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

    /// Apply the styles the template gives this element, on top of the look
    /// `element` has so far. Styles have no effect on a component that does
    /// not call this.
    #[track_caller]
    pub fn style<C, K>(&self, element: El<C, K>) -> El<C, K>
    where
        C: StyledComponent + nana_ui_runtime::ComponentView,
    {
        styled(element, &self.env, &self.element)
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
            if attr.kind == AttrKind::Json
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
fn coerce(kind: &AttrKind, value: Val<'_>) -> Result<Value, &'static str> {
    match kind {
        AttrKind::Json => Ok(value.into_json()),
        AttrKind::Text => text_of(&value)
            .map(|text| Value::String(text.into_owned()))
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

/// The template's rules for an element, written over the layout the element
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
        ElementStyle::Bound => {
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
