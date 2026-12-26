//! What the bindings `nana-ui-script-build` generates call. They name every
//! control and attribute; this module knows types only.

use std::marker::PhantomData;
use std::sync::{Arc, Mutex, PoisonError};

use nana_ui_core::{Icon, LayoutStyle, icon::IconData};
use nana_ui_runtime::__framework::FieldText;
use nana_ui_runtime::view::{
    AnyView, Class, El, FieldWrite, InlineStyle, PropSource, Signal, StyledComponent, node_ref,
};
use nana_ui_runtime::{ComponentView, InputModifiers, LengthSpec, ViewContext};

pub use crate::css::Css;
pub(crate) use crate::data::convert;
pub use crate::data::{FromScript, Payload};
use crate::ir::{Attr, Control, Source};
use crate::render::{self, Scope};
use crate::script::{Inner, Level};
use nana_ui_script_engine::Entry;
use nana_ui_script_engine::Value;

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
        let source = named(name).or_else(|| named("$text")).map(|a| &a.value);
        if let Some(bound) = source.and_then(|source| self.scope.bound(source)) {
            let read = move || bound.with(convert).unwrap_or_else(otherwise);
            return PropSource::Dyn(Box::new(read));
        }
        PropSource::Const(match source {
            Some(Source::Const(value)) => convert(value).unwrap_or_else(otherwise),
            _ => otherwise(),
        })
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

    /// `class`, `style`, `v-show`, `key` and `ref`, its own and those given.
    pub fn style<C: StyledComponent + ComponentView>(&self, mut el: El<C>) -> El<C> {
        let Some(inner) = self.scope.script.get() else {
            return el;
        };
        if let Some(key) = &self.control.key {
            el = el.key(key.to_string());
        }
        if let Some(at) = self.control.reference {
            let node = node_ref();
            Inner::name_node(self.scope.script, self.scope.id, at, node);
            el = el.node_ref(node);
        }
        let given = self.control.spread.and_then(|at| self.scope.slot(at));
        let given = given.filter(|slot| slot.with_untracked(|v| *v != Value::Null));
        // Whether the spread has a part; that does not change (`s` in
        // `given` of js/components.js).
        let has = |part: &str| {
            let there = |slot: &Signal<Value>| slot.with_untracked(|v| *v.get(part) != Value::Null);
            given.filter(there)
        };
        let known = inner.classes(&self.scope.template);
        let own = |name: &str| self.control.classes.iter().any(|own| **own == *name);
        for (_, class) in known.iter().filter(|(name, _)| own(name)) {
            el = el.class(*class);
        }
        if let Some(slot) = self.control.class_slot.and_then(|at| self.scope.slot(at)) {
            let only = self.control.class_names.as_deref();
            let may = |name: &str| only.is_none_or(|only| only.iter().any(|one| **one == *name));
            for (name, class) in known.iter().filter(|(name, _)| may(name) && !own(name)) {
                el = el.class_when(*class, move || slot.with(|value| names(value, name)));
            }
        }
        let looks = has("k").map(|slot| (slot, slot.with_untracked(|v| v.get("k").clone())));
        for (at, slot, look) in looks.iter().flat_map(|(slot, looks)| {
            let looks = looks.items().iter().enumerate();
            looks.map(move |(at, look)| (at, *slot, look))
        }) {
            let [template, text, only] = look.items() else {
                continue;
            };
            let known = inner.classes(template.as_str().unwrap_or_default());
            // `merged` of js/components.js says what `only` is.
            let fixed = *only == Value::Bool(true);
            let may = |name: &str| match only {
                Value::List(only) => only.iter().any(|one| one.as_str() == Some(name)),
                _ => !fixed || names(text, name),
            };
            for (name, class) in known.iter().filter(|(name, _)| may(name)) {
                el = if fixed {
                    el.class(*class)
                } else {
                    el.class_when(*class, move || {
                        slot.with(|given| names(&given.get("k").items()[at].items()[1], name))
                    })
                };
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
        let own = self.control.style_slot.and_then(|at| self.scope.slot(at));
        let styles = [
            own.map(|slot| (slot, false)),
            has("y").map(|slot| (slot, true)),
        ];
        for (slot, spread) in styles.into_iter().flatten() {
            let (scope, control) = (self.scope.clone(), Arc::clone(self.control));
            // The element's other bindings run this again: say it once.
            let refused = Mutex::new(Value::Null);
            el = el.css_with(move |layout| {
                let style = |value: &Value| {
                    let style = if spread { value.get("y") } else { value };
                    restyle(&scope, style, layout)
                };
                let wrong = slot.with(style);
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
        let own = self.control.show.and_then(|at| self.scope.slot(at));
        match (own, has("v")) {
            (None, None) => {}
            (own, given) => {
                el = el.visible(move || {
                    own.is_none_or(|slot| slot.with(Value::truthy))
                        && given.is_none_or(|slot| slot.with(|given| given.get("v").truthy()))
                });
            }
        }
        el
    }

    fn say(&self, what: &str) {
        say(self.scope, self.control, what);
    }
}

/// Whether the text of a `class` has `name`.
fn names(classes: &Value, name: &str) -> bool {
    let all = classes.as_str().unwrap_or_default();
    all.split_whitespace().any(|one| one == name)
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

    /// For an attribute that a debug build binds and a release would not:
    /// say so when it came by a name that no template or script has.
    pub fn debug_only(&self) -> &Self {
        if matches!(self.attr.value, Source::Given(..))
            && let Some(inner) = self.scope.script.get()
        {
            let what = format!(
                "{}: <{}> is given `{}` by an object, and nothing in the scripts names it: a \
                 release will not have it. Write it in the template or name it in a script",
                self.control.at, self.control.tag, self.attr.name
            );
            inner.say(Level::Warn, &what);
        }
        self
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
    let source = match (source, scope.bound(source)) {
        (Source::Const(value), _) => PropSource::Const(read(value)),
        (_, Some(bound)) => PropSource::Dyn(Box::new(move || bound.with(&read))),
        (_, None) => return el,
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
        // As `HELD` in js/events.js numbers them.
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
