//! What the bindings `nana-ui-script-build` generates call. They name every
//! control and attribute; this module knows types only.

use std::any::Any;
use std::marker::PhantomData;
use std::sync::Arc;

use nana_ui_runtime::__framework::FieldText;
use nana_ui_runtime::view::{
    AnyView, Class, El, FieldWrite, InlineStyle, PropSource, StyledComponent,
};
use nana_ui_runtime::{ComponentView, LengthSpec, SelectOption};

use crate::engine::Entry;
use crate::ir::{Attr, Control, Source};
use crate::render::{self, Scope};
use crate::script::Level;
use crate::value::Value;

/// The controls and styles an application's templates use.
#[derive(Clone, Copy)]
pub struct Controls {
    pub build: fn(&Element<'_>) -> Option<AnyView>,
    /// The classes of a component's `<style>`, by the component's file.
    pub classes: fn(&str) -> &'static [(&'static str, Class)],
    pub css: fn(&str) -> Option<InlineStyle>,
}

/// An element of a template, being built.
pub struct Element<'a> {
    pub(crate) scope: &'a Scope,
    pub(crate) control: &'a Control,
}

impl<'a> Element<'a> {
    pub fn tag(&self) -> &str {
        &self.control.tag
    }

    pub fn attrs(&self) -> impl Iterator<Item = AttrOf<'a>> + use<'a> {
        let (scope, control) = (self.scope, self.control);
        control.attrs.iter().map(move |attr| AttrOf {
            scope,
            control,
            attr,
        })
    }

    pub fn events(&self) -> impl Iterator<Item = EventOf<'a>> + use<'a> {
        let (scope, control) = (self.scope, self.control);
        control.events.iter().map(move |(name, handler)| EventOf {
            scope,
            control,
            name,
            handler: *handler,
        })
    }

    pub fn model(&self) -> Option<ModelOf<'a>> {
        self.control.model.map(|(slot, handler)| ModelOf {
            slot: Source::Slot(slot),
            event: EventOf {
                scope: self.scope,
                control: self.control,
                name: "v-model",
                handler,
            },
        })
    }

    fn argument<T: 'static>(
        &self,
        name: &str,
        convert: fn(&Value) -> Option<T>,
        otherwise: fn() -> T,
    ) -> PropSource<T> {
        let named = |wanted: &str| self.control.attrs.iter().find(|attr| &*attr.name == wanted);
        match named(name).or_else(|| named("$text")).map(|a| &a.value) {
            Some(Source::Const(value)) => {
                PropSource::Const(convert(value).unwrap_or_else(otherwise))
            }
            Some(Source::Slot(slot)) => match self.scope.slot(*slot) {
                Some(slot) => PropSource::Dyn(Box::new(move || {
                    slot.with(convert).unwrap_or_else(otherwise)
                })),
                None => PropSource::Const(otherwise()),
            },
            None => PropSource::Const(otherwise()),
        }
    }

    /// The control's own text: its attribute `name`, or its text content.
    pub fn text<T: FieldText + Default + 'static>(&self, name: &str) -> PropSource<T> {
        self.argument(name, convert::<T>, T::default)
    }

    /// A number the control is made with: `min` of a slider. Read once.
    pub fn number(&self, name: &str) -> f64 {
        self.argument(name, convert::<f64>, f64::default).get()
    }

    pub fn children(&self) -> Vec<AnyView> {
        render::build(self.scope, &self.control.children)
    }

    /// `class`, `style`, `v-show` and `key`.
    pub fn style<C: StyledComponent + ComponentView>(&self, mut el: El<C>) -> El<C> {
        let Some(inner) = self.scope.script.get() else {
            return el;
        };
        if let Some(key) = &self.control.key {
            el = el.key(key.to_string());
        }
        let known = inner.classes(&self.scope.template);
        for name in &self.control.classes {
            if let Some((_, class)) = known.iter().find(|(known, _)| **known == **name) {
                el = el.class(*class);
            }
        }
        if let Some(slot) = self.control.class_slot.and_then(|at| self.scope.slot(at)) {
            for (name, class) in known {
                if self.control.classes.iter().any(|fixed| **fixed == **name) {
                    continue;
                }
                el = el.class_when(*class, move || {
                    slot.with(|value| {
                        value
                            .as_str()
                            .is_some_and(|all| all.split_whitespace().any(|one| one == *name))
                    })
                });
            }
        }
        if let Some(text) = &self.control.css {
            if let Some(class) = inner.inline(&self.scope.template, text) {
                el = el.class(class);
            } else if let Some(css) = (inner.controls.css)(text) {
                el = el.css(css);
            } else {
                self.say("this `style` is newer than this build");
            }
        }
        if let Some(slot) = self.control.show.and_then(|at| self.scope.slot(at)) {
            el = el.visible(move || slot.with(Value::truthy));
        }
        el
    }

    fn say(&self, what: &str) {
        say(self.scope, self.control, what);
    }
}

fn say(scope: &Scope, control: &Control, what: &str) {
    if let Some(inner) = scope.script.get() {
        inner.say(
            Level::Error,
            &format!("{}: <{}> {what}", control.at, control.tag),
        );
    }
}

/// One attribute of an element.
pub struct AttrOf<'a> {
    scope: &'a Scope,
    control: &'a Control,
    attr: &'a Attr,
}

impl AttrOf<'_> {
    pub fn name(&self) -> &str {
        &self.attr.name
    }

    /// Bind the field `W` writes, whatever its type: everything a template
    /// can write as text can come from JS.
    pub fn set<C, T, W>(&self, el: El<C>) -> El<C>
    where
        C: ComponentView,
        T: FieldText + Clone + Send + 'static,
        W: FieldWrite<C, T> + 'static,
    {
        self.write::<C, T, W>(el, convert::<T>)
    }

    /// [`Self::set`] for a field that takes a list of objects.
    pub fn data<C, T, W>(&self, el: El<C>) -> El<C>
    where
        C: ComponentView,
        T: FromScript + Clone + Send + 'static,
        W: FieldWrite<C, T> + 'static,
    {
        self.write::<C, T, W>(el, T::from_script)
    }

    fn write<C, T, W>(&self, el: El<C>, convert: fn(&Value) -> Option<T>) -> El<C>
    where
        C: ComponentView,
        T: Clone + Send + 'static,
        W: FieldWrite<C, T> + 'static,
    {
        if let Source::Const(value) = &self.attr.value
            && convert(value).is_none()
        {
            let what = format!("does not take {value:?} as `{}`", self.attr.name);
            say(self.scope, self.control, &what);
        }
        bind::<C, T, W>(self.scope, el, &self.attr.value, convert)
    }

    /// An attribute the bindings do not have.
    pub fn unknown<C: ComponentView>(&self, el: El<C>) -> El<C> {
        let argument = self.attr.name.starts_with('$');
        if !argument {
            let what = format!("has no `{}` in this build", self.attr.name);
            say(self.scope, self.control, &what);
        }
        el
    }
}

fn bind<C, T, W>(
    scope: &Scope,
    el: El<C>,
    source: &Source,
    convert: fn(&Value) -> Option<T>,
) -> El<C>
where
    C: ComponentView,
    T: Clone + Send + 'static,
    W: FieldWrite<C, T> + 'static,
{
    let source = match source {
        Source::Const(value) => PropSource::Const(convert(value)),
        Source::Slot(slot) => match scope.slot(*slot) {
            Some(slot) => PropSource::Dyn(Box::new(move || slot.with(convert))),
            None => return el,
        },
    };
    el.prop::<Option<T>, Given<W>>(source)
}

/// Writes what converts: `undefined` for a field with no empty value leaves
/// the control's own default, or what it last had.
struct Given<W>(PhantomData<W>);

impl<C, T, W: FieldWrite<C, T>> FieldWrite<C, Option<T>> for Given<W> {
    const FIELD: &'static str = W::FIELD;

    fn write(target: &mut C, value: Option<T>) {
        if let Some(value) = value {
            W::write(target, value);
        }
    }

    fn differs(target: &C, value: &Option<T>) -> bool {
        value
            .as_ref()
            .is_some_and(|value| W::differs(target, value))
    }
}

/// One event of an element.
pub struct EventOf<'a> {
    scope: &'a Scope,
    control: &'a Control,
    name: &'a str,
    handler: u32,
}

impl EventOf<'_> {
    pub fn name(&self) -> &str {
        self.name
    }

    fn sender(&self) -> impl Fn(Value) + Send + 'static {
        let (script, epoch, id) = (self.scope.script, self.scope.epoch, self.scope.id);
        let handler = self.handler;
        move |payload| {
            if let Some(inner) = script.get().filter(|inner| inner.epoch() == epoch) {
                inner.call(Entry::Event, &[id.into(), handler.into(), payload]);
            }
        }
    }

    pub fn plain(&self) -> impl FnMut() + Send + 'static {
        let send = self.sender();
        move || send(Value::Null)
    }

    pub fn with<E: Payload>(&self) -> impl FnMut(&E) + Send + 'static {
        let send = self.sender();
        move |event| send(event.payload())
    }

    /// An event the bindings do not have.
    pub fn unknown<C: ComponentView>(&self, el: El<C>) -> El<C> {
        let what = format!("has no `@{}` in this build", self.name);
        say(self.scope, self.control, &what);
        el
    }
}

/// `v-model` of an element.
pub struct ModelOf<'a> {
    slot: Source,
    event: EventOf<'a>,
}

impl ModelOf<'_> {
    pub fn read<C, T, W>(&self, el: El<C>) -> El<C>
    where
        C: ComponentView,
        T: FieldText + Clone + Send + 'static,
        W: FieldWrite<C, T> + 'static,
    {
        bind::<C, T, W>(self.event.scope, el, &self.slot, convert::<T>)
    }

    pub fn write<E, T: Into<Value>>(
        &self,
        value: impl Fn(&E) -> T + Send + 'static,
    ) -> impl FnMut(&E) + Send + 'static {
        let send = self.event.sender();
        move |event| send(value(event).into())
    }
}

// ---- Values into fields ----

/// A field type whose value is structured.
pub trait FromScript: Sized {
    fn from_script(value: &Value) -> Option<Self>;
}

impl FromScript for LengthSpec {
    /// Logical pixels.
    fn from_script(value: &Value) -> Option<Self> {
        convert::<f32>(value).map(Self::Px)
    }
}

impl FromScript for Vec<SelectOption> {
    /// `[{ value, label?, disabled? }]`, or strings.
    fn from_script(value: &Value) -> Option<Self> {
        let option = |item: &Value| {
            if let Some(text) = item.as_str() {
                return Some(SelectOption::new(text, text));
            }
            let value: Arc<str> = convert(item.get("value"))?;
            let label: Option<Arc<str>> = convert(item.get("label"))?;
            let label = label.unwrap_or_else(|| Arc::clone(&value));
            let mut option = SelectOption::new(value, label);
            option.disabled = item.get("disabled").truthy();
            Some(option)
        };
        value.items().iter().map(option).collect()
    }
}

/// Types whose values are words: `kind="ghost"`, `visibility="auto-hide"`.
/// The match makes a new variant ask for its word here; nothing else of the
/// script layer names one.
macro_rules! words {
    ($($krate:ident::$ty:ident { $($variant:ident),* })*) => {$(
        impl FromScript for $krate::$ty {
            fn from_script(value: &Value) -> Option<Self> {
                const ALL: &[(&str, $krate::$ty)] =
                    &[$((stringify!($variant), $krate::$ty::$variant)),*];
                const _: fn($krate::$ty) = |value| match value {
                    $($krate::$ty::$variant)|* => {}
                };
                let word = value.as_str()?;
                let same = |name: &str| {
                    let word = word.bytes().filter(|byte| *byte != b'-');
                    word.map(|byte| byte.to_ascii_lowercase())
                        .eq(name.bytes().map(|byte| byte.to_ascii_lowercase()))
                };
                ALL.iter().find(|(name, _)| same(name)).map(|(_, value)| *value)
            }
        }
    )*};
}

words! {
    nana_ui_core::ButtonKind { Ghost, Subtle, Selected, Primary, Warning, Danger, Text, Menu }
    nana_ui_core::CardKind { Surface, Outlined, Raised, Flat, Selected }
    nana_ui_core::ContentFit { Fill, Contain, Cover, None, ScaleDown }
    nana_ui_core::ControlSize { Small, Medium, Large }
    nana_ui_core::DrawerSide { Left, Right, Bottom }
    nana_ui_core::ScrollbarVisibility { AutoHide, Always, Hidden }
    nana_ui_core::StatusTone { Neutral, Info, Success, Warning, Danger }
    nana_ui_core::ValidationIntent { Warning, Danger }
    nana_ui_runtime::ListItemRole { ListItem, Button, ToggleButton }
    nana_ui_runtime::RowToolsRest { Yield, Reserve }
    nana_ui_runtime::ScrollAxes { Horizontal, Vertical, Both }
    nana_ui_runtime::SelectionOrientation { Horizontal, Vertical }
    nana_ui_runtime::ToolGroupMode { Actions, Exclusive, Toggles }
    nana_ui_widgets::MediaTransportDensity { Regular, Compact, Stacked, Mini }
    nana_ui_widgets::MediaTransportPlacement { Overlay, Inline }
    nana_ui_widgets::RangeSpanOrientation { Horizontal, Vertical }
}

impl FromScript for Option<nana_ui_core::ScrollbarVisibility> {
    fn from_script(value: &Value) -> Option<Self> {
        match value {
            Value::Null => Some(None),
            value => FromScript::from_script(value).map(Some),
        }
    }
}

impl FromScript for nana_ui_core::DialogSize {
    /// A preset's name, or a width in logical pixels.
    fn from_script(value: &Value) -> Option<Self> {
        Some(match value.as_str() {
            Some("compact") => Self::Compact,
            Some("default") => Self::Default,
            Some("medium") => Self::Medium,
            Some("wide") => Self::Wide,
            Some("workspace") => Self::Workspace,
            Some(_) => return None,
            None => Self::Width(LengthSpec::Px(value.as_f64()? as f32)),
        })
    }
}

fn cast<A: 'static, B: 'static>(value: A) -> Option<B> {
    let mut value = Some(value);
    let value: &mut dyn Any = &mut value;
    value.downcast_mut::<Option<B>>()?.take()
}

/// `value` as a field's type. The common types are taken as they are; the
/// rest read the text a template would hold.
fn convert<T: FieldText + 'static>(value: &Value) -> Option<T> {
    // A flag follows JS truthiness (`:disabled="list.length"`), but bare
    // `disabled` is on and the word `false` is off.
    let flag = match value {
        Value::Text(text) => &**text != "false",
        value => value.truthy(),
    };
    if let Some(flag) = cast(flag) {
        return Some(flag);
    }
    match value {
        // `undefined` and `null` are what empty text means.
        Value::Null => T::parse("").ok(),
        Value::Bool(value) => T::parse(&value.to_string()).ok(),
        Value::Number(value) => cast(*value)
            .or_else(|| cast(*value as f32))
            .or_else(|| T::parse(&value.to_string()).ok()),
        Value::Text(text) => cast(Arc::clone(text)).or_else(|| T::parse(text).ok()),
        Value::List(items) => {
            let mut parts = Vec::with_capacity(items.len());
            for item in items.iter() {
                parts.push(convert::<String>(item)?);
            }
            T::parse(&parts.join(",")).ok()
        }
        Value::Object(_) => None,
    }
}

// ---- Events into values ----

/// An event as the object a handler gets.
pub trait Payload: 'static {
    fn payload(&self) -> Value;
}

macro_rules! payloads {
    ($($krate:ident::$event:ident { $($field:ident $(=> |$value:ident| $as:expr)?),* })*) => {$(
        impl Payload for $krate::$event {
            fn payload(&self) -> Value {
                Value::object([$((
                    stringify!($field),
                    payloads!(@field self, $field $(, $value, $as)?),
                )),*])
            }
        }
    )*};
    (@field $event:expr, $field:ident) => { Value::from($event.$field.clone()) };
    (@field $event:expr, $field:ident, $value:ident, $as:expr) => {{
        let $value = &$event.$field;
        Value::from($as)
    }};
}

payloads! {
    nana_ui_runtime::DialogToggled { open }
    nana_ui_runtime::NumberChanged { value }
    nana_ui_runtime::NumberSubmitted { value }
    nana_ui_runtime::RangeChanged { value }
    nana_ui_runtime::RangeInput { value }
    nana_ui_runtime::ScrollChanged {
        offset => |offset| Value::object([("x", offset.x.into()), ("y", offset.y.into())])
    }
    nana_ui_runtime::SelectChanged { value }
    nana_ui_runtime::SelectToggled { open }
    nana_ui_runtime::TextChanged { value => |value| value.to_string() }
    nana_ui_runtime::TextSubmitted { value }
    nana_ui_runtime::ToggleChanged { checked }
    nana_ui_widgets::BreadcrumbEvent { index }
    nana_ui_widgets::ColorChanged { value }
    nana_ui_widgets::ColorSubmitted { value }
    nana_ui_widgets::CurveChanged { point, values }
    nana_ui_widgets::CurveInput { point, values }
    nana_ui_widgets::RangeSpanChanged { low, high }
    nana_ui_widgets::RangeSpanEntered { value }
    nana_ui_widgets::RangeSpanInput { low, high }
    nana_ui_widgets::SizeFieldChanged { value }
    nana_ui_widgets::SizeFieldSubmitted { value }
    nana_ui_widgets::TreeSelectionRequested { id }
}

impl Payload for nana_ui_runtime::TabsEvent {
    /// `type` says which event it is, and `value` the tab.
    fn payload(&self) -> Value {
        let (kind, value) = match self {
            Self::Select(value) => ("select", value),
            Self::Reorder { value, .. } => ("reorder", value),
            Self::Close(value) => ("close", value),
            Self::Transfer { value, .. } => ("transfer", value),
        };
        Value::object([("type", kind.into()), ("value", Arc::clone(value).into())])
    }
}
