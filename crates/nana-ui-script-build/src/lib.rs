//! Generates the Rust side of `.vue` files with TypeScript scripts, from a
//! `build.rs`: one arm per control and attribute, taken from the control
//! table of `nana-ui-view-schema`, and the compiled styles.
//!
//! ```ignore
//! // build.rs
//! nana_ui_script_build::Bindings::new("dist").build().unwrap_or_else(|e| panic!("{e}"));
//!
//! // src/lib.rs
//! pub mod ui {
//!     include!(concat!(env!("OUT_DIR"), "/nana_script.rs"));
//! }
//! ```
//!
//! A release build has the controls and attributes its templates use and no
//! others, so the linker drops the rest. A debug build has the whole table,
//! so a template edited while the application runs may use any of it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use serde::Deserialize;

mod component;
mod style;
mod types;

use component::RustComponent;
use nana_ui_script_engine::protocol::check_format;
use nana_ui_view_schema::camel;
use types::{NOT_FROM_JS, NOT_TO_JS, declarations, is_data, is_one_of, spelled};

/// One control of the table.
struct Control {
    tag: &'static str,
    function: &'static str,
    arguments: &'static [(&'static str, &'static str)],
    children: bool,
    extended: bool,
    fields: &'static [(&'static str, &'static str)],
    /// Events whose handler takes nothing.
    plain: &'static [(&'static str, &'static str)],
    /// Events whose handler takes the event.
    with: &'static [(&'static str, &'static str)],
    /// Field, event, the name the event has in the last part, new value.
    model: Option<(&'static str, &'static str, &'static str, &'static str)>,
    /// The field a screen reader names it by, when it has no text.
    named_by: Option<&'static str>,
}

macro_rules! table {
    ($(
        $tag:ident => $function:ident ($($argument:ident: $kind:ident),*) $([$($flag:ident),*])? for $component:ident {
            $($field:ident: $ty:ty = $write:ident),* $(,)?
        }
        $(on { $($on:ident: $on_event:ident),* $(,)? })?
        $(with { $($with:ident: $with_event:ident),* $(,)? })?
        $(model $model:ident: $model_ty:ty => $model_event:ident |$event:ident| $from_event:expr)?
        ;
    )*) => {
        const CONTROLS: &[Control] = &[$(Control {
            tag: stringify!($tag),
            function: stringify!($function),
            arguments: &[$((stringify!($argument), stringify!($kind))),*],
            children: table!(@has children $($($flag)*)?),
            extended: table!(@has extended $($($flag)*)?),
            fields: &[$((stringify!($field), stringify!($ty))),*],
            plain: &[$($((stringify!($on), stringify!($on_event))),*)?],
            with: &[$($((stringify!($with), stringify!($with_event))),*)?],
            model: table!(@model $($model, $model_event, $event, $from_event)?),
            named_by: {
                let names: &[Option<&str>] = &[$(table!(@name $write $field)),*];
                let mut at = 0;
                while at < names.len() && names[at].is_none() {
                    at += 1;
                }
                if at < names.len() { names[at] } else { None }
            },
        }),*];
    };
    (@has children children $($rest:ident)*) => { true };
    (@has extended extended $($rest:ident)*) => { true };
    (@has $flag:ident $other:ident $($rest:ident)*) => { table!(@has $flag $($rest)*) };
    (@has $flag:ident) => { false };
    (@name name $field:ident) => { Some(stringify!($field)) };
    (@name $other:ident $field:ident) => { None };
    (@model) => { None };
    (@model $model:ident, $on:ident, $event:ident, $from:expr) => {
        Some((stringify!($model), stringify!($on), stringify!($event), stringify!($from)))
    };
}

nana_ui_view_schema::for_each_control!(table);

/// `Column` and `Row` are functions of the view module, not controls of the
/// table; their one attribute is a layout field.
const LAYOUT: [(&str, &str); 2] = [("Column", "column"), ("Row", "row")];

impl Control {
    fn named(tag: &str) -> Option<&'static Self> {
        CONTROLS.iter().find(|control| control.tag == tag)
    }

    /// Why no template can create it from a script yet.
    fn unsupported(&self) -> Option<String> {
        let made_of = self
            .arguments
            .iter()
            .find(|(name, kind)| *kind == "expr" && self.made_with(name).is_none())?;
        Some(format!(
            "<{}> is made with a Rust value (`{}`), which has no JS form yet",
            self.tag, made_of.0
        ))
    }

    /// How a Rust value the control is made with is read: an icon is bound
    /// afterwards like any field, a width is read once.
    fn made_with(&self, argument: &str) -> Option<TokenStream> {
        let field = self.fields.iter().find(|(name, _)| *name == argument);
        match field {
            Some((_, ty)) if is_one_of(&["Icon"], ty) => Some(quote!(e.no_icon())),
            None if argument == "width" => Some(quote!(e.length(#argument))),
            _ => None,
        }
    }

    fn has_text(&self) -> bool {
        self.arguments.iter().any(|(_, kind)| *kind == "text")
    }

    fn events(&self) -> impl Iterator<Item = (&'static str, &'static str, bool)> {
        let plain = self.plain.iter().map(|(on, event)| (*on, *event, false));
        let with = self.with.iter().map(|(on, event)| (*on, *event, true));
        plain.chain(with)
    }
}

/// What Vue's built-in components in `js/builtin` are made of, and the
/// functions of `nana_ui_script::builtin` that build it.
const BUILTIN: &[(&str, &str)] = &[
    ("nana:teleport", "teleport"),
    ("nana:suspense", "suspense_of"),
    ("nana:error-boundary", "error_boundary_of"),
];

/// `on_activate` is `@click` everywhere; the rest keep their names.
fn event_name(method: &str) -> &str {
    match method {
        "on_activate" => "click",
        _ => method.strip_prefix("on_").unwrap_or(method),
    }
}

// ---- What js/compile.mjs found ----

#[derive(Deserialize)]
struct Manifest {
    components: BTreeMap<String, Component>,
    #[serde(default)]
    given: Given,
    #[serde(default)]
    style: style::Computed,
}

/// What reaches elements by other ways than being written on them: from a
/// component's parent to its root element, and with `v-bind="object"`.
#[derive(Deserialize, Default)]
struct Given {
    parent: Names,
    object: Names,
}

#[derive(Deserialize, Default)]
struct Names {
    attrs: Vec<String>,
    events: Vec<String>,
}

/// Which names of [`Given`] an element may have, too.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Open {
    Parent,
    Object,
}

impl Given {
    fn of(&self, open: Option<Open>) -> Option<&Names> {
        Some(match open? {
            Open::Parent => &self.parent,
            Open::Object => &self.object,
        })
    }
}

#[derive(Deserialize)]
struct Component {
    css: String,
    line: usize,
    classes: Vec<String>,
    #[serde(default)]
    inline: Vec<String>,
    controls: Vec<Used>,
}

#[derive(Deserialize)]
struct Used {
    tag: String,
    attrs: Vec<(String, String)>,
    events: Vec<(String, String)>,
    loc: String,
    #[serde(default)]
    text: bool,
    #[serde(default)]
    children: bool,
    model: Option<String>,
    open: Option<Open>,
    /// `<template #name>` inside it.
    #[serde(default)]
    slots: Vec<(String, String)>,
    /// Those of them, and `children`, that take properties.
    #[serde(default)]
    scoped: Vec<(String, String)>,
    /// `class`, `style` and `v-show`.
    #[serde(default)]
    outer: Vec<(String, String)>,
    /// The properties of a `:style` that is written as an object.
    #[serde(default)]
    style: Vec<style::Written>,
    /// Events and those of their modifiers that ask for held keys.
    #[serde(default)]
    held: Vec<(String, String)>,
}

impl Used {
    /// Whether attribute `name` is there, or may be by the time it runs.
    fn may_have(&self, name: &str, given: &Given) -> bool {
        self.attrs.iter().any(|(attr, _)| attr == name)
            || given
                .of(self.open)
                .is_some_and(|given| given.attrs.iter().any(|attr| attr == name))
    }
}

/// What one control needs bound.
#[derive(Default, Clone)]
struct Needs {
    fields: BTreeSet<String>,
    /// Those of them that are bound only because everything is.
    debug_only: BTreeSet<String>,
    events: BTreeSet<String>,
    model: bool,
    children: bool,
}

/// Mistakes in the templates, one line each with file, line and column.
#[derive(Debug)]
pub struct BuildError(Vec<String>);

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.join("\n"))
    }
}

impl std::error::Error for BuildError {}

/// Compiles the output of `js/compile.mjs` in a directory.
pub struct Bindings {
    dir: PathBuf,
    all: Option<bool>,
    output: String,
    /// A source file and the path of its module.
    components: Vec<(PathBuf, String)>,
}

impl Bindings {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            all: None,
            output: "nana_script.rs".into(),
            components: Vec::new(),
        }
    }

    /// Bind the whole table instead of what templates use. The default is
    /// to do so in debug builds.
    pub fn all(mut self, all: bool) -> Self {
        self.all = Some(all);
        self
    }

    /// Let templates use the public `#[component]` functions of a source
    /// file as tags: `fn user_card` is `<UserCard>`. `module` is the path of
    /// that file's module where the bindings are included.
    ///
    /// ```ignore
    /// Bindings::new("dist").components("src/widgets.rs", "crate::widgets")
    /// ```
    pub fn components(mut self, file: impl Into<PathBuf>, module: &str) -> Self {
        self.components.push((file.into(), module.into()));
        self
    }

    /// Another file name than `nana_script.rs`, for a second bundle.
    pub fn output(mut self, name: &str) -> Self {
        self.output = name.into();
        self
    }

    /// Write `$OUT_DIR/nana_script.rs`: `BUNDLE` and `CONTROLS`.
    pub fn build(self) -> Result<(), BuildError> {
        let fail = |error: String| BuildError(vec![error]);
        let root = std::env::var("CARGO_MANIFEST_DIR").map_err(|e| fail(e.to_string()))?;
        let root = PathBuf::from(root);
        let dir = root.join(&self.dir);
        let mut components = Vec::new();
        for (file, module) in &self.components {
            println!("cargo:rerun-if-changed={}", root.join(file).display());
            let source = std::fs::read_to_string(root.join(file))
                .map_err(|e| fail(format!("{}: {e}", file.display())))?;
            let read = component::read(&source, module).map_err(|e| {
                let at = e.span().start();
                fail(format!("{}:{}: {e}", file.display(), at.line))
            })?;
            components.extend(read);
        }
        for name in ["manifest.json", "scripts.js", "templates.js"] {
            println!("cargo:rerun-if-changed={}", dir.join(name).display());
        }
        let manifest = std::fs::read_to_string(dir.join("manifest.json"))
            .map_err(|e| fail(format!("{}: {e}", dir.join("manifest.json").display())))?;
        let all = self
            .all
            .unwrap_or_else(|| std::env::var("PROFILE").as_deref() == Ok("debug"));
        let (bindings, warnings) = generate(&manifest, all, &components)?;
        for warning in warnings {
            println!("cargo:warning={warning}");
        }
        // Beside the bundle, where a tsconfig can name it.
        let types = dir.join("controls.d.ts");
        let declared = declarations(&components);
        if std::fs::read_to_string(&types).ok().as_deref() != Some(&declared) {
            std::fs::write(&types, declared)
                .map_err(|e| fail(format!("{}: {e}", types.display())))?;
        }
        let out = std::env::var("OUT_DIR").map_err(|e| fail(e.to_string()))?;
        let out = PathBuf::from(out);
        let code = |name: &str| {
            let path = dir.join(name);
            let failed = |e: String| fail(format!("{}: {e}", path.display()));
            let text = std::fs::read_to_string(&path).map_err(|e| failed(e.to_string()))?;
            let code = nana_ui_script_engine::compile(name, &text).map_err(failed)?;
            let file = format!("{}.{name}.compiled", self.output);
            std::fs::write(out.join(&file), code).map_err(|e| failed(e.to_string()))?;
            Ok(quote!(::nana_ui_script::Code::Compiled(include_bytes!(
                concat!(env!("OUT_DIR"), "/", #file)
            ))))
        };
        let (scripts, templates) = (code("scripts.js")?, code("templates.js")?);
        let text = |name: &str| {
            let path = dir.join(name).display().to_string();
            quote!(::std::borrow::Cow::Borrowed(include_str!(#path)))
        };
        // What a running application compares edited styles with.
        let styles = if all {
            text("manifest.json")
        } else {
            quote!(::std::borrow::Cow::Borrowed(""))
        };
        let code = quote! {
            pub const BUNDLE: ::nana_ui_script::Bundle = ::nana_ui_script::Bundle {
                vendor: ::nana_ui_script::Code::Text(::std::borrow::Cow::Borrowed("")),
                scripts: #scripts,
                templates: #templates,
                styles: #styles,
                scripts_map: ::std::borrow::Cow::Borrowed(""),
                templates_map: ::std::borrow::Cow::Borrowed(""),
            };
            #bindings
        };
        std::fs::write(out.join(&self.output), code.to_string()).map_err(|e| fail(e.to_string()))
    }
}

fn needs(
    components: &BTreeMap<String, Component>,
    given: &Given,
    all: bool,
    rust: &[RustComponent],
) -> Result<BTreeMap<String, Needs>, BuildError> {
    let mut needs: BTreeMap<String, Needs> = BTreeMap::new();
    let mut wrong = Vec::new();
    for used in components
        .values()
        .flat_map(|component| &component.controls)
    {
        if let Some(component) = rust.iter().find(|component| component.tag == used.tag) {
            component.check(used, given, &mut wrong);
            continue;
        }
        if BUILTIN.iter().any(|(tag, _)| *tag == used.tag) {
            continue;
        }
        let layout = LAYOUT.iter().any(|(tag, _)| *tag == used.tag);
        let control = Control::named(&used.tag);
        if control.is_none() && !layout {
            wrong.push(format!(
                "{}: no control or component is named <{}>",
                used.loc, used.tag
            ));
            continue;
        }
        if let Some(why) = control.and_then(Control::unsupported) {
            wrong.push(format!("{}: {why}", used.loc));
            continue;
        }
        let entry = needs.entry(used.tag.clone()).or_default();
        for (name, at) in &used.attrs {
            let argument = control.is_some_and(|c| c.arguments.iter().any(|(a, _)| a == name));
            let field = control.and_then(|c| c.fields.iter().find(|(field, _)| field == name));
            match field {
                Some((_, ty)) if is_one_of(NOT_FROM_JS, ty) => {
                    wrong.push(format!(
                        "{at}: `{name}` is a Rust `{ty}`, which has no JS form"
                    ));
                }
                Some(_) => _ = entry.fields.insert(name.clone()),
                None if argument => {}
                None if layout && name == "gap" => _ = entry.fields.insert(name.clone()),
                None => wrong.push(format!("{at}: <{}> has no attribute `{name}`", used.tag)),
            }
        }
        let made_of = control.map_or(&[][..], |c| c.arguments).iter();
        for (name, _) in made_of.filter(|(_, kind)| *kind == "expr") {
            if !used.may_have(name, given) {
                wrong.push(format!("{}: <{}> needs `{name}`", used.loc, used.tag));
            }
        }
        for (name, at) in &used.slots {
            wrong.push(format!("{at}: <{}> has no slot `{name}`", used.tag));
        }
        for (_, at) in &used.scoped {
            wrong.push(format!("{at}: <{}> has no slot with properties", used.tag));
        }
        for (name, at) in &used.events {
            let event = control.and_then(|c| c.events().find(|(on, ..)| event_name(on) == name));
            match event {
                Some((_, event, true)) if NOT_TO_JS.contains(&event) => {
                    wrong.push(format!("{at}: `@{name}` has no JS form"));
                }
                Some(_) => _ = entry.events.insert(name.clone()),
                None => wrong.push(format!("{at}: <{}> has no event `@{name}`", used.tag)),
            }
        }
        if let Some(at) = &used.model {
            if control.is_none_or(|c| c.model.is_none()) {
                wrong.push(format!("{at}: <{}> has no v-model", used.tag));
            }
            entry.model = true;
        }
        if used.text && !control.is_some_and(Control::has_text) {
            wrong.push(format!(
                "{}: <{}> takes no text: put a <Text> in it",
                used.loc, used.tag
            ));
        }
        if used.children {
            if control.is_some_and(|c| !c.children) {
                wrong.push(format!("{}: <{}> has no children", used.loc, used.tag));
            }
            entry.children = true;
        }
        if let Some(given) = given.of(used.open) {
            let field = |name: &&String| match control {
                Some(c) => c
                    .fields
                    .iter()
                    .any(|(field, ty)| field == name && !is_one_of(NOT_FROM_JS, ty)),
                None => *name == "gap",
            };
            let event = |name: &&String| {
                let mut events = control.into_iter().flat_map(Control::events);
                events.any(|(on, event, with)| {
                    event_name(on) == *name && !(with && NOT_TO_JS.contains(&event))
                })
            };
            entry
                .fields
                .extend(given.attrs.iter().filter(field).cloned());
            entry
                .events
                .extend(given.events.iter().filter(event).cloned());
        }
    }
    if !wrong.is_empty() {
        return Err(BuildError(wrong));
    }
    if all {
        for control in CONTROLS.iter().filter(|c| c.unsupported().is_none()) {
            let fields = control
                .fields
                .iter()
                .filter(|(_, ty)| !is_one_of(NOT_FROM_JS, ty));
            let events = control
                .events()
                .filter(|(_, event, with)| !with || !NOT_TO_JS.contains(event));
            let fields: BTreeSet<_> = fields.map(|(name, _)| (*name).to_owned()).collect();
            let used = needs.get(control.tag).map(|needs| &needs.fields);
            let unused = |name: &&String| used.is_none_or(|used| !used.contains(*name));
            needs.insert(
                control.tag.to_owned(),
                Needs {
                    debug_only: fields.iter().filter(unused).cloned().collect(),
                    fields,
                    events: events.map(|(on, ..)| event_name(on).to_owned()).collect(),
                    model: control.model.is_some(),
                    children: control.children,
                },
            );
        }
        for (tag, _) in LAYOUT {
            let entry = needs.entry(tag.to_owned()).or_default();
            entry.fields.insert("gap".into());
            entry.children = true;
        }
    }
    Ok(needs)
}

/// What the code of an arm names.
fn imports(runtime: &TokenStream) -> TokenStream {
    quote! {
        use ::std::sync::Arc;
        use #runtime::{self as runtime, view::{self, IntoView as _, __ext::*}};
    }
}

/// The arm that builds `tag`.
fn arm(tag: &str, needs: &Needs, runtime: &TokenStream) -> TokenStream {
    let ident = |name: &str| {
        syn::parse_str::<syn::Ident>(name)
            .unwrap_or_else(|_| syn::Ident::new_raw(name, Span::call_site()))
    };
    let control = Control::named(tag);
    let function = ident(control.map_or_else(
        || {
            LAYOUT
                .iter()
                .find(|(layout, _)| *layout == tag)
                .map_or("column", |(_, f)| f)
        },
        |control| control.function,
    ));
    let arguments =
        control
            .map_or(&[][..], |c| c.arguments)
            .iter()
            .map(|(name, kind)| match *kind {
                "text" => quote!(e.text(#name)),
                "expr" => control
                    .and_then(|control| control.made_with(name))
                    .unwrap_or_else(|| quote!(compile_error!("no JS form"))),
                kind => {
                    let kind = ident(kind);
                    quote!(e.number(#name) as #kind)
                }
            });
    let path = match control {
        Some(control) if control.extended => quote!(view::fields::__el::#function),
        _ => quote!(view::#function),
    };
    let fields = needs.fields.iter().map(|name| {
        let field = ident(name);
        let ty = control.and_then(|c| c.fields.iter().find(|(field, _)| field == name));
        let writer = match ty {
            Some(_) => quote!(view::fields::#function::#field),
            None => quote!(view::fields::layout::#field),
        };
        let method = match ty {
            Some((_, ty)) if !is_data(ty) => quote!(set),
            _ => quote!(data),
        };
        let ty = ty.map_or_else(|| quote!(_), |(_, ty)| spelled(ty));
        let attr = if needs.debug_only.contains(name) {
            quote!(a.debug_only())
        } else {
            quote!(a)
        };
        quote!(#name => #attr.#method::<_, #ty, #writer>(x),)
    });
    // Read above, once.
    let read = control.map_or(&[][..], |c| c.arguments).iter();
    let read = read
        .filter(|(name, _)| !control.is_some_and(|c| c.fields.iter().any(|(f, _)| f == name)))
        .map(|(name, _)| quote!(#name => x,));
    let events = needs.events.iter().filter_map(|name| {
        let (_, event, with) = control?.events().find(|(on, ..)| event_name(on) == name)?;
        let event = ident(event);
        let method = if with { quote!(with) } else { quote!(plain) };
        Some(quote!(#name => o.#method::<_, runtime::#event>(x),))
    });
    let model = control.and_then(|c| c.model).filter(|_| needs.model);
    let model = model.map(|(field, event, name, value)| {
        let ty = control.and_then(|c| c.fields.iter().find(|(name, _)| *name == field));
        let ty = ty.map_or_else(|| quote!(_), |(_, ty)| spelled(ty));
        let (field, event, name) = (ident(field), ident(event), ident(name));
        let value: syn::Expr = syn::parse_str(value).expect("the table's own expression");
        quote! {
            if let Some(m) = e.model() {
                x = m.read::<_, #ty, view::fields::#function::#field>(x)
                    .on(m.write(|#name: &runtime::#event| #value));
            }
        }
    });
    let imports = imports(runtime);
    let children = needs.children.then(|| quote!(.children(e.children())));
    quote! {
        #tag => {
            fn build(e: &::nana_ui_script::bind::Element<'_>) -> view::AnyView {
                #imports
            let mut x = #path(#(#arguments),*);
            for a in e.attrs() {
                x = match a.name() { #(#fields)* #(#read)* _ => a.unknown(x) };
            }
            for o in e.events() {
                x = match o.name() { #(#events)* _ => o.unknown(x) };
            }
            #model
            e.style(x) #children.into_any()
            }
            build(e)
        }
    }
}

fn read(manifest: &str) -> Result<Manifest, String> {
    #[derive(Deserialize)]
    struct Made {
        // Any type: it was a number once.
        #[serde(default)]
        format: serde_json::Value,
    }
    // First: a manifest of another format may read as anything.
    let made: Made = serde_json::from_str(manifest).map_err(|e| e.to_string())?;
    check_format(made.format.as_str())?;
    serde_json::from_str(manifest).map_err(|e| e.to_string())
}

fn generate(
    manifest: &str,
    all: bool,
    rust: &[RustComponent],
) -> Result<(TokenStream, Vec<String>), BuildError> {
    let manifest = read(manifest).map_err(|e| BuildError(vec![format!("manifest.json: {e}")]))?;
    let runtime = quote!(::nana_ui::runtime);
    let mut warnings = Vec::new();
    let mut errors = Vec::new();
    for (at, component) in rust.iter().enumerate() {
        let tag = &component.tag;
        let layout = LAYOUT.iter().any(|(layout, _)| layout == tag);
        if Control::named(tag).is_some() || layout || tag == "Virtual" {
            errors.push(format!(
                "the component `{tag}` has the name of a control: rename it"
            ));
        }
        if rust[..at].iter().any(|other| other.tag == *tag) {
            errors.push(format!("two components are named `{tag}`"));
        }
    }
    let (mut sheets, mut classes) = (Vec::new(), Vec::new());
    for (at, (id, component)) in manifest.components.iter().enumerate() {
        if component.css.trim().is_empty() {
            continue;
        }
        let module = format_ident!("sheet_{at}");
        let sheet = nana_ui_view_codegen::compile_stylesheet(
            &component.css,
            &module,
            true,
            &runtime,
            &|_| Span::call_site(),
        );
        let located = |found: &nana_ui_view_codegen::StyleWarning| {
            let start = match &found.at {
                nana_ui_view_codegen::StyleAt::Sheet(range) => range.start.min(component.css.len()),
                nana_ui_view_codegen::StyleAt::Template(_) => 0,
            };
            let line = component.line + component.css[..start].matches('\n').count();
            format!("{id}:{line}: {}", found.message)
        };
        warnings.extend(sheet.warnings.iter().map(located));
        errors.extend(sheet.errors.iter().map(located));
        // A class only an ignored selector names has no constant.
        let known = component.classes.iter();
        let entries = known
            .filter(|class| sheet.classes.contains(class))
            .map(|class| {
                let name = class.replace('-', "_");
                let name = syn::parse_str::<syn::Ident>(&name)
                    .unwrap_or_else(|_| syn::Ident::new_raw(&name, Span::call_site()));
                quote!((#class, #module::#name))
            });
        classes.push(quote!(#id => &[#(#entries),*],));
        // Classes that no template and no script names.
        let tokens = sheet.tokens;
        sheets.push(quote!(#[allow(dead_code)] #tokens));
    }
    let inline: BTreeSet<&String> = manifest
        .components
        .values()
        .flat_map(|c| &c.inline)
        .collect();
    let inline = inline.into_iter().map(|text| {
        let compiled = nana_ui_view_codegen::compile_inline(text, &runtime);
        warnings.extend(
            compiled
                .warnings
                .iter()
                .map(|w| format!("style=\"{text}\": {}", w.message)),
        );
        errors.extend(
            compiled
                .errors
                .iter()
                .map(|e| format!("style=\"{text}\": {}", e.message)),
        );
        let tokens = compiled.tokens;
        quote!(#text => Some(#tokens),)
    });
    let inline: Vec<_> = inline.collect();
    for used in manifest
        .components
        .values()
        .flat_map(|component| &component.controls)
    {
        let name = Control::named(&used.tag).and_then(|control| control.named_by);
        if let Some(name) = name.filter(|name| !used.text && !used.may_have(name, &manifest.given))
        {
            warnings.push(format!(
                "{}: <{}> has no `{name}`: a screen reader cannot say what it is for",
                used.loc, used.tag
            ));
        }
    }
    let written = manifest.components.values();
    let written = written.flat_map(|c| &c.controls).flat_map(|c| &c.style);
    let restyle = style::compile(&manifest.style, written, &runtime, &mut errors);
    let needs = needs(&manifest.components, &manifest.given, all, rust);
    match &needs {
        Err(BuildError(more)) => errors.extend(more.iter().cloned()),
        Ok(_) if errors.is_empty() => {}
        Ok(_) => return Err(BuildError(errors)),
    }
    if !errors.is_empty() {
        return Err(BuildError(errors));
    }
    let needs = needs?;
    let arms = needs.iter().map(|(tag, needs)| arm(tag, needs, &runtime));
    let used = |tag: &str| {
        let mut components = manifest.components.values();
        components.any(|component| component.controls.iter().any(|used| used.tag == tag))
    };
    let components = rust
        .iter()
        .filter(|component| component.unsupported().is_none() && (all || used(&component.tag)))
        .map(|component| component.arm(&runtime));
    let builtin = BUILTIN.iter().filter(|(tag, _)| all || used(tag));
    let builtin = builtin.map(|(tag, function)| {
        let function = format_ident!("{function}");
        quote!(#tag => ::nana_ui_script::builtin::#function(e),)
    });
    let code = quote! {
        #(#sheets)*

        /// The controls and styles of the templates.
        pub const CONTROLS: ::nana_ui_script::bind::Controls = ::nana_ui_script::bind::Controls {
            build,
            classes,
            css,
            style,
        };

        #[allow(unused_mut, unused_variables, unused_imports, clippy::all)]
        fn build(e: &::nana_ui_script::bind::Element<'_>) -> Option<#runtime::view::AnyView> {
            use #runtime::view;
            // One function each: a page inside a page nests these calls, and
            // the locals of all the arms together would fill the stack.
            Some(match e.tag() {
                #(#arms)*
                #(#components)*
                #(#builtin)*
                _ => return None,
            })
        }

        // Without a class or a `style` in any template there is one arm.
        #[allow(clippy::match_single_binding)]
        fn classes(of: &str) -> &'static [(&'static str, #runtime::view::Class)] {
            match of {
                #(#classes)*
                _ => &[],
            }
        }

        #[allow(clippy::match_single_binding)]
        fn css(text: &str) -> Option<#runtime::view::InlineStyle> {
            match text {
                #(#inline)*
                _ => None,
            }
        }

        #[allow(unused_parens, unused_variables, unreachable_code, clippy::all)]
        fn style(
            name: &str,
            __text: Option<&str>,
            __value: ::nana_ui_script::bind::Css,
            __nana_layout: &mut #runtime::LayoutStyle,
        ) -> bool {
            #restyle
        }
    };
    Ok((code, warnings))
}

#[cfg(test)]
mod tests {
    use nana_ui_script_engine::protocol::FORMAT;

    use super::*;

    fn manifest(control: &str) -> String {
        format!(
            r#"{{"format":"{FORMAT}","components":{{"A.vue":{{"css":"","line":1,"classes":[],"controls":[{control}]}}}}}}"#
        )
    }

    fn errors(control: &str) -> String {
        generate(&manifest(control), false, &[])
            .unwrap_err()
            .to_string()
    }

    const BUTTON: &str = r#"{"tag":"Button","attrs":[["disabled","A.vue:2:9"]],
        "events":[["click","A.vue:2:20"]],"loc":"A.vue:2:1","text":true,"model":null}"#;

    #[test]
    fn what_another_version_compiled_is_refused() {
        let other = manifest(BUTTON).replace(FORMAT, "another");
        let old = r#"{"format":1,"scripts":[]}"#;
        for (made, found) in [(&*other, "format another"), (old, "format none")] {
            let error = generate(made, false, &[]).unwrap_err().to_string();
            assert!(error.contains(found) && error.contains("again"), "{error}");
        }
    }

    #[test]
    fn a_release_build_binds_only_what_templates_use() {
        let (code, _) = generate(&manifest(BUTTON), false, &[]).unwrap();
        let code = code.to_string();
        assert!(code.contains("\"Button\"") && code.contains("\"disabled\""));
        for absent in ["\"loading\"", "\"Checkbox\"", "\"Select\""] {
            assert!(!code.contains(absent), "{absent} was bound");
        }
        let (code, _) = generate(&manifest(BUTTON), true, &[]).unwrap();
        let code = code.to_string();
        for control in CONTROLS.iter().filter(|c| c.unsupported().is_none()) {
            assert!(
                code.contains(&format!("\"{}\"", control.tag)),
                "{}",
                control.tag
            );
        }
    }

    #[test]
    fn mistakes_name_their_place() {
        let used = |tag: &str, attr: &str, event: &str| {
            format!(
                r#"{{"tag":"{tag}","attrs":[["{attr}","A.vue:2:9"]],"events":[["{event}","A.vue:2:20"]],"loc":"A.vue:2:1","text":true,"model":null}}"#
            )
        };
        assert_eq!(
            errors(&used("Buton", "disabled", "click")),
            "A.vue:2:1: no control or component is named <Buton>"
        );
        assert_eq!(
            errors(&used("Button", "knd", "hover")),
            "A.vue:2:9: <Button> has no attribute `knd`\n\
             A.vue:2:20: <Button> has no event `@hover`"
        );
    }

    /// `:style` as the CSS engine reads it, with the value left open.
    #[test]
    fn a_bound_style_is_what_the_engine_makes_of_it() {
        let row = |style: &str| {
            format!(
                r#"{{"format":"{FORMAT}","components":{{"A.vue":{{"css":"","line":1,"classes":[],"controls":[
                {{"tag":"Row","attrs":[],"events":[],"loc":"A.vue:2:1","model":null,
                "style":[{style}]}}]}}}},
                "style":{{"keys":["max","width","count"],"words":["auto","row-reverse","1px solid red"]}}}}"#
            )
        };
        let code = |style: &str| {
            let (code, _) = generate(&row(style), false, &[]).unwrap();
            code.to_string().replace(' ', "")
        };
        let made = code(
            r#"["flex-direction","A.vue:2:9",null],["opacity","A.vue:2:10",null],
               ["border","A.vue:2:11",null],["font-size","A.vue:2:12",null],
               ["font-weight","A.vue:2:13",null],["margin","A.vue:2:14",null]"#,
        );
        for expected in [
            "\"width\"=>match__text{Some(\"auto\")=>{",
            "Some(\"row-reverse\")=>{",
            "Some(\"1pxsolidred\")=>{",
            "Css::Length{number:__n,spec:__spec,..}if__n>=0.0=>{__nana_patch::set::width(__nana_layout,Some(__spec));",
            // Negative margins are fine.
            "Css::Length{spec:__spec,..}=>{",
            "let__n=__n.clamp(0.0,1.0);__nana_patch::set::opacity(__nana_layout,Some((__n)));",
            "set::font_size(__nana_layout,Some((__n/100.0*16.0)));",
            "Css::Number(__n)if__n.fract()==0.0",
        ] {
            assert!(made.contains(expected), "{expected} in {made}");
        }
        // Names of scripts that no property has cost nothing.
        assert!(!made.contains("\"max\"") && !made.contains("\"count\""));
        let error = |style: &str| generate(&row(style), false, &[]).unwrap_err().to_string();
        assert_eq!(
            error(
                r#"["widht","A.vue:2:9",null],["width","A.vue:2:10","12"],
                   ["transition","A.vue:2:11",null],["box-shadow","A.vue:2:12",null],
                   ["display","A.vue:2:13","flx"]"#
            ),
            "A.vue:2:9: :style: unknown CSS property `widht`\n\
             A.vue:2:10: `12` in :style: invalid size value\n\
             A.vue:2:11: :style: `transition` takes effect in a stylesheet only\n\
             A.vue:2:12: :style cannot work out `box-shadow`: use whole strings as its values\n\
             A.vue:2:13: `flx` in :style: unsupported `display: flx`"
        );
        // Without a `:style` there is no code for one.
        let (none, _) = generate(&manifest(BUTTON), false, &[]).unwrap();
        assert!(!none.to_string().contains("__nana_patch"));
    }

    const WIDGETS: &str = r#"
        #[component]
        pub fn user_card<V>(
            user: impl IntoProp<User>,
            age: u32,
            #[prop(default = "x")] unit: &'static str,
            note: Option<Arc<str>>,
            on_pick: impl Fn(User) + Send + 'static,
            header: impl IntoView,
            children: V,
        ) -> impl IntoView where V: IntoView {}

        #[nana_ui::runtime::view::component]
        pub(crate) fn needs_signal(open: Signal<bool>) -> impl IntoView {}

        #[component]
        fn private() -> impl IntoView {}
        pub fn no_component() {}
    "#;

    #[test]
    fn a_component_is_its_signature() {
        let rust = component::read(WIDGETS, "crate::widgets").unwrap();
        let tags: Vec<_> = rust.iter().map(|component| &*component.tag).collect();
        assert_eq!(tags, ["UserCard", "NeedsSignal"]);
        assert_eq!(
            rust[0].declaration().trim(),
            "UserCard: Component<{ user: any; age: number; note?: string | null; \
             onPick?: (value: any) => void; }, \
             { header?: () => unknown; default?: () => unknown; }>;"
        );
        let errors = |control: &str| {
            let made = generate(&manifest(control), false, &rust);
            made.unwrap_err().to_string()
        };
        let wrong = r#"{"tag":"UserCard","loc":"A.vue:2:1","children":true,"model":"A.vue:2:3",
            "attrs":[["age","A.vue:2:9"],["agee","A.vue:2:10"],["unit","A.vue:2:11"]],
            "events":[["pick","A.vue:2:12"],["pik","A.vue:2:13"]],
            "slots":[["header","A.vue:3:1"],["footer","A.vue:4:1"]],
            "held":[["ctrl","A.vue:2:12"]],
            "outer":[["class","A.vue:2:14"]]}"#;
        assert_eq!(
            errors(wrong),
            "A.vue:2:10: <UserCard> has no property `agee`\n\
             A.vue:2:11: a script cannot give `unit` as `&'static str`: \
             take a `String` or an `Arc<str>`\n\
             A.vue:2:13: <UserCard> has no event `@pik`\n\
             A.vue:2:3: <UserCard> has no v-model: \
             it takes `model_value` and `on_update_model_value`\n\
             A.vue:4:1: <UserCard> has no slot `footer`\n\
             A.vue:2:12: .ctrl: <UserCard> tells what happened, not the keys held: \
             give the component an event for it\n\
             A.vue:2:14: class is not supported on a component: put it on an element around it\n\
             A.vue:2:1: <UserCard> needs `user`"
        );
        assert_eq!(
            errors(
                r#"{"tag":"NeedsSignal","loc":"A.vue:2:1","attrs":[],"events":[],"model":null}"#
            ),
            "A.vue:2:1: <NeedsSignal> needs `open`, which a script cannot give as \
             `Signal<bool>`: take an `impl IntoProp<…>` to follow a value of a script"
        );
        // Only what templates use, and in a debug build all that can be.
        let bound = |all: bool| {
            generate(&manifest(BUTTON), all, &rust)
                .unwrap()
                .0
                .to_string()
        };
        assert!(!bound(false).contains("UserCard"));
        assert!(bound(true).contains("UserCard") && !bound(true).contains("NeedsSignal"));
        // The name of a control.
        let rust = component::read("#[component] pub fn button() {}", "crate").unwrap();
        let error = generate(&manifest(BUTTON), false, &rust).unwrap_err();
        assert!(error.to_string().contains("rename it"), "{error}");
    }

    /// The script layer follows the control table; what it cannot carry yet
    /// is this list and no more.
    #[test]
    fn every_other_control_has_a_binding() {
        let missing: Vec<_> = CONTROLS
            .iter()
            .filter(|control| control.unsupported().is_some())
            .map(|control| control.tag)
            .collect();
        assert_eq!(missing, [""; 0]);
    }
}
