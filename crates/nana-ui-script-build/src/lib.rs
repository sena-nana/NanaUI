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
use std::fmt::{self, Write as _};
use std::path::PathBuf;

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use serde::Deserialize;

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

/// Field types that are Rust values with no text or data form yet. A type
/// missing here that has none fails to compile, in the arm that needs it.
const NOT_FROM_JS: &[&str] = &[
    "Arc<[RangeMarker]>",
    "Arc<[RangeTick]>",
    "Icon",
    "MediaTransportIcons",
    "Option<HintPlacement>",
    "Option<Icon>",
    "Option<MediaTimeMapping>",
    "Option<NodePainter>",
    "PanelEdge",
    "SidebarRowState",
    "SidebarRowTone",
    "TreeSelection",
    "Vec<BreadcrumbItem>",
    "Vec<SizePreset>",
    "Vec<TreeNode<Arc<str>>>",
    "[f32; 4]",
    "[f64; 2]",
    "DialogClosePolicy",
    "GpuViewMode",
    "GpuViewPalette",
    "MenuItemMark",
    "ModalInitialFocus",
    "Option<AccessibilityRole>",
    "RowToolsPresence",
    "TooltipConfig",
];

/// `stringify!` spaces a type as it was written or passed on.
fn is_one_of(types: &[&str], ty: &str) -> bool {
    let bare = |ty: &str| ty.split_whitespace().collect::<String>();
    types.iter().any(|known| bare(known) == bare(ty))
}

/// Field types with a `FromScript` of their own: words and arrays of
/// objects. Any other type reads the text a template would hold.
const DATA: &[&str] = &[
    "ButtonKind",
    "CardKind",
    "ContentFit",
    "ControlSize",
    "DialogSize",
    "DrawerSide",
    "ListItemRole",
    "MediaTransportDensity",
    "MediaTransportPlacement",
    "Option<ScrollbarVisibility>",
    "RangeSpanOrientation",
    "RowToolsRest",
    "ScrollAxes",
    "SelectionOrientation",
    "StatusTone",
    "ToolGroupMode",
    "ValidationIntent",
    "Vec<SelectOption>",
];

/// Events that name nodes or belong to a crate the script crate does not
/// know.
const NOT_TO_JS: &[&str] = &[
    "ListSelectionRequested",
    "MediaTransportEvent",
    "OverlayChanged",
    "OverlayClosing",
    "PanelResized",
    "ThumbnailPick",
];

impl Control {
    fn named(tag: &str) -> Option<&'static Self> {
        CONTROLS.iter().find(|control| control.tag == tag)
    }

    /// Why no template can create it from a script yet.
    fn unsupported(&self) -> Option<String> {
        let made_of = self.arguments.iter().find(|(_, kind)| *kind == "expr")?;
        Some(format!(
            "<{}> is made with a Rust value (`{}`), which has no JS form yet",
            self.tag, made_of.0
        ))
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
}

/// What one control needs bound.
#[derive(Default, Clone)]
struct Needs {
    fields: BTreeSet<String>,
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
}

impl Bindings {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            all: None,
            output: "nana_script.rs".into(),
        }
    }

    /// Bind the whole table instead of what templates use. The default is
    /// to do so in debug builds.
    pub fn all(mut self, all: bool) -> Self {
        self.all = Some(all);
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
        let dir = PathBuf::from(root).join(&self.dir);
        for name in ["manifest.json", "scripts.js", "templates.js"] {
            println!("cargo:rerun-if-changed={}", dir.join(name).display());
        }
        let manifest = std::fs::read_to_string(dir.join("manifest.json"))
            .map_err(|e| fail(format!("{}: {e}", dir.join("manifest.json").display())))?;
        let all = self
            .all
            .unwrap_or_else(|| std::env::var("PROFILE").as_deref() == Ok("debug"));
        let (bindings, warnings) = generate(&manifest, all)?;
        for warning in warnings {
            println!("cargo:warning={warning}");
        }
        // Beside the bundle, where a tsconfig can name it.
        let types = dir.join("controls.d.ts");
        let declared = declarations();
        if std::fs::read_to_string(&types).ok().as_deref() != Some(&declared) {
            std::fs::write(&types, declared)
                .map_err(|e| fail(format!("{}: {e}", types.display())))?;
        }
        let text = |name: &str| {
            let path = dir.join(name).display().to_string();
            quote!(::std::borrow::Cow::Borrowed(include_str!(#path)))
        };
        let (scripts, templates) = (text("scripts.js"), text("templates.js"));
        // What a running application compares edited styles with.
        let styles = if all {
            text("manifest.json")
        } else {
            quote!(::std::borrow::Cow::Borrowed(""))
        };
        let code = quote! {
            pub const BUNDLE: ::nana_ui_script::Bundle = ::nana_ui_script::Bundle {
                vendor: ::std::borrow::Cow::Borrowed(""),
                scripts: #scripts,
                templates: #templates,
                styles: #styles,
            };
            #bindings
        };
        let out = std::env::var("OUT_DIR").map_err(|e| fail(e.to_string()))?;
        std::fs::write(PathBuf::from(out).join(&self.output), code.to_string())
            .map_err(|e| fail(e.to_string()))
    }
}

fn needs(
    components: &BTreeMap<String, Component>,
    all: bool,
) -> Result<BTreeMap<String, Needs>, BuildError> {
    let mut needs: BTreeMap<String, Needs> = BTreeMap::new();
    let mut wrong = Vec::new();
    for used in components
        .values()
        .flat_map(|component| &component.controls)
    {
        let layout = LAYOUT.iter().any(|(tag, _)| *tag == used.tag);
        let control = Control::named(&used.tag);
        if control.is_none() && !layout {
            wrong.push(format!(
                "{}: no control or imported component is named <{}>",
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
                        "{at}: `{name}` is a Rust `{ty}`, which has no JS form yet"
                    ));
                }
                Some(_) => _ = entry.fields.insert(name.clone()),
                None if argument => {}
                None if layout && name == "gap" => _ = entry.fields.insert(name.clone()),
                None => wrong.push(format!("{at}: <{}> has no attribute `{name}`", used.tag)),
            }
        }
        for (name, at) in &used.events {
            let event = control.and_then(|c| c.events().find(|(on, ..)| event_name(on) == name));
            match event {
                Some((_, event, true)) if NOT_TO_JS.contains(&event) => {
                    wrong.push(format!("{at}: `@{name}` has no JS form yet"));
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
            needs.insert(
                control.tag.to_owned(),
                Needs {
                    fields: fields.map(|(name, _)| (*name).to_owned()).collect(),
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

/// A field's type where it can be named without its crate. Some fields are
/// written as two types, which leaves nothing to infer from.
fn spelled(ty: &str) -> TokenStream {
    let known = [
        "bool",
        "f32",
        "f64",
        "u64",
        "Arc<str>",
        "String",
        "Option<Arc<str>>",
    ];
    if !is_one_of(&known, ty) {
        return quote!(_);
    }
    let ty: syn::Type = syn::parse_str(ty).expect("a type of the table");
    quote!(#ty)
}

/// The arm that builds `tag`.
fn arm(tag: &str, needs: &Needs) -> TokenStream {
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
            Some((_, ty)) if !is_one_of(DATA, ty) => quote!(set),
            _ => quote!(data),
        };
        let ty = ty.map_or_else(|| quote!(_), |(_, ty)| spelled(ty));
        quote!(#name => a.#method::<_, #ty, #writer>(x),)
    });
    let events = needs.events.iter().filter_map(|name| {
        let (on, _, with) = control?.events().find(|(on, ..)| event_name(on) == name)?;
        let on = ident(on);
        let handler = if with {
            quote!(o.with())
        } else {
            quote!(o.plain())
        };
        Some(quote!(#name => x.#on(#handler),))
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
    let children = needs.children.then(|| quote!(.children(e.children())));
    quote! {
        #tag => {
            let mut x = #path(#(#arguments),*);
            for a in e.attrs() {
                x = match a.name() { #(#fields)* _ => a.unknown(x) };
            }
            for o in e.events() {
                x = match o.name() { #(#events)* _ => o.unknown(x) };
            }
            #model
            e.style(x) #children.into_any()
        }
    }
}

fn generate(manifest: &str, all: bool) -> Result<(TokenStream, Vec<String>), BuildError> {
    let manifest: Manifest =
        serde_json::from_str(manifest).map_err(|e| BuildError(vec![format!("manifest: {e}")]))?;
    let runtime = quote!(::nana_ui::runtime);
    let mut warnings = Vec::new();
    let mut errors = Vec::new();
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
        sheets.push(sheet.tokens);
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
        if let Some(name) =
            name.filter(|name| !used.text && !used.attrs.iter().any(|(a, _)| a == name))
        {
            warnings.push(format!(
                "{}: <{}> has no `{name}`: a screen reader cannot say what it is for",
                used.loc, used.tag
            ));
        }
    }
    let needs = needs(&manifest.components, all);
    match &needs {
        Err(BuildError(more)) => errors.extend(more.iter().cloned()),
        Ok(_) if errors.is_empty() => {}
        Ok(_) => return Err(BuildError(errors)),
    }
    if !errors.is_empty() {
        return Err(BuildError(errors));
    }
    let needs = needs?;
    let arms = needs.iter().map(|(tag, needs)| arm(tag, needs));
    let code = quote! {
        #(#sheets)*

        /// The controls and styles of the templates.
        pub const CONTROLS: ::nana_ui_script::bind::Controls = ::nana_ui_script::bind::Controls {
            build,
            classes,
            css,
        };

        #[allow(unused_mut, unused_variables, unused_imports, clippy::all)]
        fn build(e: &::nana_ui_script::bind::Element<'_>) -> Option<#runtime::view::AnyView> {
            use ::std::sync::Arc;
            use #runtime::{self as runtime, view::{self, IntoView as _, __ext::*}};
            Some(match e.tag() {
                #(#arms)*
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
    };
    Ok((code, warnings))
}

/// `controls.d.ts`: the tags, attributes and events for Volar and `vue-tsc`.
pub fn declarations() -> String {
    let ts = |ty: &str| match ty.split_whitespace().collect::<String>().as_str() {
        "bool" | "Option<bool>" => "boolean",
        "f32" | "f64" | "u16" | "u64" | "Option<f32>" | "Option<f64>" | "Option<usize>" => "number",
        "Vec<f64>" => "number[]",
        "(f64,f64)" | "Option<(f64,f64)>" | "Option<(f32,f32)>" => "[number, number]",
        "Vec<Arc<str>>" => "string[]",
        "Vec<SelectOption>" => "(string | { value: string; label?: string; disabled?: boolean })[]",
        _ => "string",
    };
    let camel = |name: &str| {
        let mut parts = name.split('_');
        let mut out = parts.next().unwrap_or_default().to_owned();
        for part in parts.filter(|part| !part.is_empty()) {
            out.push_str(&part[..1].to_uppercase());
            out.push_str(&part[1..]);
        }
        out
    };
    let mut out = String::from(
        "// Generated by nana-ui-script-build from the control table.\n\
         import type { DefineComponent } from \"vue\";\n\n\
         type Control<P> = DefineComponent<P & { class?: unknown; style?: string }>;\n\n\
         declare module \"vue\" {\n  export interface GlobalComponents {\n",
    );
    for (tag, _) in LAYOUT {
        _ = writeln!(out, "    {tag}: Control<{{ gap?: number }}>;");
    }
    _ = writeln!(
        out,
        "    Virtual: Control<{{ rowHeight: number | string; height?: number | string; \
         width?: number | string; overscan?: number | string; measured?: boolean; grow?: boolean }}>;"
    );
    for control in CONTROLS.iter().filter(|c| c.unsupported().is_none()) {
        let mut props = BTreeMap::new();
        for (name, kind) in control.arguments {
            let ty = if *kind == "text" { "string" } else { "number" };
            props.insert(camel(name), ty.to_owned());
        }
        for (name, ty) in control
            .fields
            .iter()
            .filter(|(_, ty)| !is_one_of(NOT_FROM_JS, ty))
        {
            props.insert(camel(name), ts(ty).to_owned());
        }
        for (on, event, with) in control.events() {
            if with && NOT_TO_JS.contains(&event) {
                continue;
            }
            let name = event_name(on);
            let name = format!("on{}{}", name[..1].to_uppercase(), camel(&name[1..]));
            props.insert(name, "(event: any) => void".to_owned());
        }
        if let Some((field, ..)) = control.model {
            let ty = control.fields.iter().find(|(name, _)| *name == field);
            let ty = ty.map_or("any", |(_, ty)| ts(ty));
            props.insert("modelValue".into(), ty.to_owned());
            props.insert(
                "\"onUpdate:modelValue\"".into(),
                format!("(value: {ty}) => void"),
            );
        }
        let props: Vec<_> = props
            .iter()
            .map(|(name, ty)| format!("{name}?: {ty}"))
            .collect();
        _ = writeln!(
            out,
            "    {}: Control<{{ {} }}>;",
            control.tag,
            props.join("; ")
        );
    }
    out.push_str("  }\n}\n\nexport {};\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(control: &str) -> String {
        format!(
            r#"{{"components":{{"A.vue":{{"css":"","line":1,"classes":[],"controls":[{control}]}}}}}}"#
        )
    }

    fn errors(control: &str) -> String {
        generate(&manifest(control), false).unwrap_err().to_string()
    }

    const BUTTON: &str = r#"{"tag":"Button","attrs":[["disabled","A.vue:2:9"]],
        "events":[["click","A.vue:2:20"]],"loc":"A.vue:2:1","text":true,"model":null}"#;

    #[test]
    fn a_release_build_binds_only_what_templates_use() {
        let (code, _) = generate(&manifest(BUTTON), false).unwrap();
        let code = code.to_string();
        assert!(code.contains("\"Button\"") && code.contains("\"disabled\""));
        for absent in ["\"loading\"", "\"Checkbox\"", "\"Select\""] {
            assert!(!code.contains(absent), "{absent} was bound");
        }
        let (code, _) = generate(&manifest(BUTTON), true).unwrap();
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
            "A.vue:2:1: no control or imported component is named <Buton>"
        );
        assert_eq!(
            errors(&used("Button", "knd", "hover")),
            "A.vue:2:9: <Button> has no attribute `knd`\n\
             A.vue:2:20: <Button> has no event `@hover`"
        );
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
        assert_eq!(missing, ["Icon", "IconButton", "Skeleton"]);
    }
}
