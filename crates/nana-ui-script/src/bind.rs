//! What the bindings `nana-ui-script-build` generates call. They name every
//! control and attribute; this module knows types only.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::{Arc, Mutex, PoisonError};

use nana_ui_core::{Icon, LayoutStyle, icon::IconData};
use nana_ui_runtime::__framework::FieldText;
use nana_ui_runtime::view::{
    AnyView, Class, El, FieldWrite, InlineStyle, PropSource, StyledComponent,
};
use nana_ui_runtime::{ComponentView, InputModifiers, LengthSpec, SelectOption, ViewContext};
use nana_ui_widgets::MediaTransportIcons;

pub use crate::css::Css;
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
    /// Write one property of a `:style`: its name, its value as text, and
    /// that text read. `false`: it takes no such value.
    pub style: fn(&str, Option<&str>, Css, &mut LayoutStyle) -> bool,
}

/// An element of a template, being built.
pub struct Element<'a> {
    pub(crate) scope: &'a Scope,
    pub(crate) control: &'a Arc<Control>,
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

    /// A length the control is made with. Read once.
    pub fn length(&self, name: &str) -> LengthSpec {
        let otherwise = || LengthSpec::Px(0.0);
        self.argument(name, LengthSpec::from_script, otherwise)
            .get()
    }

    /// What a control that needs an icon is made with before its `icon` is
    /// bound.
    pub fn no_icon(&self) -> Icon {
        static NONE: IconData = IconData {
            name: "",
            shapes: &[],
            svg: r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"/>"#,
        };
        Icon::from_data(&NONE)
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
        if let Some(slot) = self.control.style_slot.and_then(|at| self.scope.slot(at)) {
            let (scope, control) = (self.scope.clone(), Arc::clone(self.control));
            // The element's other bindings run this again: say it once.
            let refused = Mutex::new(Value::Null);
            el = el.css_with(move |layout| {
                let wrong = slot.with(|style| restyle(&scope, style, layout));
                let mut refused = refused.lock().unwrap_or_else(PoisonError::into_inner);
                if wrong != *refused {
                    if let Value::Object(wrong) = &wrong {
                        for (name, value) in wrong.iter() {
                            refuse(&scope, &control, &format!("{name}` in `:style"), value);
                        }
                    }
                    *refused = wrong;
                }
            });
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

/// Write `style` into `layout`; what no property takes comes back.
fn restyle(scope: &Scope, style: &Value, layout: &mut LayoutStyle) -> Value {
    let (Value::Object(fields), Some(inner)) = (style, scope.script.get()) else {
        return Value::Null;
    };
    let mut wrong = Vec::new();
    for (name, value) in fields.iter() {
        let text = value.as_str().map(str::trim);
        let css = Css::read(value);
        let mut write = |css| (inner.controls.style)(name, text, css, layout);
        if !write(css)
            && !css.in_px().is_some_and(write)
            && !inner.restyle(name, value, css, layout)
        {
            wrong.push((Arc::clone(name), value.clone()));
        }
    }
    if wrong.is_empty() {
        Value::Null
    } else {
        Value::object(wrong)
    }
}

pub(crate) fn say(scope: &Scope, control: &Control, what: &str) {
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
    control: &'a Arc<Control>,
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
        bind::<C, T, W>(self.scope, self.control, el, &self.attr.value, convert)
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

/// Say that `value` is not a `name`.
pub(crate) fn refuse(scope: &Scope, control: &Control, name: &str, value: &Value) {
    let what = match value {
        Value::Text(text) => format!("does not take \"{text}\" as `{name}`"),
        value => format!("does not take {value:?} as `{name}`"),
    };
    say(scope, control, &what);
}

fn bind<C, T, W>(
    scope: &Scope,
    control: &Arc<Control>,
    el: El<C>,
    source: &Source,
    convert: fn(&Value) -> Option<T>,
) -> El<C>
where
    C: ComponentView,
    T: Clone + Send + 'static,
    W: FieldWrite<C, T> + 'static,
{
    let read = {
        let (scope, control) = (scope.clone(), Arc::clone(control));
        move |value: &Value| {
            let read = convert(value);
            if read.is_none() && *value != Value::Null {
                // `Icon.icon`: the field, without its component.
                let field = W::FIELD.rsplit('.').next().unwrap_or(W::FIELD);
                refuse(&scope, &control, field, value);
            }
            read
        }
    };
    let source = match source {
        Source::Const(value) => PropSource::Const(read(value)),
        Source::Slot(slot) => match scope.slot(*slot) {
            Some(slot) => PropSource::Dyn(Box::new(move || slot.with(&read))),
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
    control: &'a Arc<Control>,
    name: &'a str,
    handler: u32,
}

/// Calls `handler` of the block `scope` with a payload and the keys held,
/// which event modifiers ask for.
pub(crate) fn sender(
    scope: &Scope,
    handler: u32,
) -> impl Fn(Value, InputModifiers) + Copy + Send + Sync + 'static {
    let (script, epoch, id) = (scope.script, scope.epoch, scope.id);
    move |payload, keys| {
        // As `HELD` in js/runtime.js numbers them.
        let keys = [keys.control, keys.shift, keys.alt, keys.meta];
        let held = (0..).zip(keys).map(|(bit, held)| u32::from(held) << bit);
        let held: u32 = held.sum();
        if let Some(inner) = script.get().filter(|inner| inner.epoch() == epoch) {
            let sent = [id.into(), handler.into(), payload, held.into()];
            inner.call(Entry::Event, &sent);
        }
    }
}

impl EventOf<'_> {
    pub fn name(&self) -> &str {
        self.name
    }

    /// An event with nothing to tell.
    pub fn plain<C: ComponentView, E: Send + 'static>(&self, el: El<C>) -> El<C> {
        let send = sender(self.scope, self.handler);
        el.on_cx(move |_, _: &E, cx: &mut ViewContext<'_, C>| send(Value::Null, cx.modifiers()))
    }

    pub fn with<C: ComponentView, E: Payload + Send>(&self, el: El<C>) -> El<C> {
        let send = sender(self.scope, self.handler);
        el.on_cx(move |_, event: &E, cx: &mut ViewContext<'_, C>| {
            send(event.payload(), cx.modifiers());
        })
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
        bind::<C, T, W>(
            self.event.scope,
            self.event.control,
            el,
            &self.slot,
            convert::<T>,
        )
    }

    pub fn write<E, T: Into<Value>>(
        &self,
        value: impl Fn(&E) -> T + Send + 'static,
    ) -> impl FnMut(&E) + Send + 'static {
        let send = sender(self.event.scope, self.event.handler);
        move |event| send(value(event).into(), InputModifiers::default())
    }
}

// ---- Values into fields ----

/// A Rust type read from a JS value: attributes that are not plain text, and
/// the properties of Rust components. Implement it for a type of your own to
/// take it as an object:
///
/// ```ignore
/// impl FromScript for Point {
///     fn from_script(value: &Value) -> Option<Self> {
///         let field = |name| f64::from_script(value.get(name));
///         Some(Self { x: field("x")?, y: field("y")? })
///     }
/// }
/// ```
///
/// `None` says that the value is none of the type's.
#[diagnostic::on_unimplemented(
    message = "a script cannot give a `{Self}`",
    label = "implement `nana_ui_script::bind::FromScript` for it"
)]
pub trait FromScript: Sized {
    fn from_script(value: &Value) -> Option<Self>;
}

impl FromScript for LengthSpec {
    /// Logical pixels, or a percentage such as `"50%"`.
    fn from_script(value: &Value) -> Option<Self> {
        let percent = value
            .as_str()
            .and_then(|text| text.trim().strip_suffix('%'));
        match percent {
            Some(percent) => percent.trim().parse().ok().map(Self::Percent),
            None => f32::from_script(value).map(Self::Px),
        }
    }
}

impl FromScript for SelectOption {
    /// `{ value, label?, disabled? }`, or a string.
    fn from_script(item: &Value) -> Option<Self> {
        if let Some(text) = item.as_str() {
            return Some(Self::new(text, text));
        }
        let value: Arc<str> = convert(item.get("value"))?;
        let label: Option<Arc<str>> = convert(item.get("label"))?;
        let label = label.unwrap_or_else(|| Arc::clone(&value));
        let mut option = Self::new(value, label);
        option.disabled = item.get("disabled").truthy();
        Some(option)
    }
}

impl FromScript for Value {
    fn from_script(value: &Value) -> Option<Self> {
        Some(value.clone())
    }
}

impl FromScript for bool {
    fn from_script(value: &Value) -> Option<Self> {
        convert(value)
    }
}

macro_rules! plain {
    ($($ty:ty),*) => {$(
        impl FromScript for $ty {
            fn from_script(value: &Value) -> Option<Self> {
                (*value != Value::Null).then(|| convert(value)).flatten()
            }
        }
    )*};
}

plain!(String, Arc<str>, f32, f64);

macro_rules! integers {
    ($($ty:ty),*) => {$(
        impl FromScript for $ty {
            fn from_script(value: &Value) -> Option<Self> {
                let number = f64::from_script(value)?;
                let whole = number as $ty;
                (whole as f64 == number).then_some(whole)
            }
        }
    )*};
}

integers!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl<T: FromScript> FromScript for Option<T> {
    /// `undefined` and `null` are `None`.
    fn from_script(value: &Value) -> Option<Self> {
        match value {
            Value::Null => Some(None),
            value => T::from_script(value).map(Some),
        }
    }
}

impl<T: FromScript> FromScript for Vec<T> {
    fn from_script(value: &Value) -> Option<Self> {
        match value {
            Value::List(items) => items.iter().map(T::from_script).collect(),
            _ => None,
        }
    }
}

thread_local! {
    /// What [`ScriptBuilder::icon`](crate::ScriptBuilder::icon) named.
    static ICONS: RefCell<HashMap<String, Icon>> = RefCell::default();
}

pub(crate) fn name_icon(name: &str, icon: Icon) {
    ICONS.with(|icons| icons.borrow_mut().insert(name.to_owned(), icon));
}

impl FromScript for MediaTransportIcons {
    /// The icons to replace: `{ play, volumeMuted, … }`.
    fn from_script(value: &Value) -> Option<Self> {
        let Value::Object(_) = value else {
            return None;
        };
        let mut icons = Self::default();
        for (name, icon) in [
            ("play", &mut icons.play),
            ("pause", &mut icons.pause),
            ("volume", &mut icons.volume),
            ("volumeMuted", &mut icons.volume_muted),
            ("fullscreen", &mut icons.fullscreen),
            ("fullscreenExit", &mut icons.fullscreen_exit),
            ("settings", &mut icons.settings),
        ] {
            if let Some(given) = Option::<Icon>::from_script(value.get(name))? {
                *icon = given;
            }
        }
        Some(icons)
    }
}

impl FromScript for Icon {
    /// A name of the application's, then of the framework's.
    fn from_script(value: &Value) -> Option<Self> {
        let name = value.as_str()?;
        let named = ICONS.with(|icons| icons.borrow().get(name).copied());
        named.or_else(|| Self::parse_name(name))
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
