//! Rust components (`#[component]` functions) as tags in templates with
//! TypeScript scripts: what their signatures say, and the arms that build
//! them.

use std::fmt::Write as _;

use proc_macro2::TokenStream;
use quote::{ToTokens as _, format_ident, quote};
use syn::ext::IdentExt as _;
use syn::punctuated::Punctuated;
use syn::{
    Attribute, FnArg, GenericArgument, GenericParam, ItemFn, Pat, PathArguments, ReturnType, Token,
    TraitBound, Type, TypeParamBound, Visibility, WherePredicate,
};

use crate::{Given, Used};

/// A function a template can use as a tag.
pub struct RustComponent {
    /// `UserCard`.
    pub tag: String,
    /// The module it is in, as the application names it.
    module: syn::Path,
    function: syn::Ident,
    parameters: Vec<Parameter>,
}

struct Parameter {
    /// As a template names it; events without their `on_`.
    name: String,
    ident: syn::Ident,
    default: bool,
    kind: Kind,
}

enum Kind {
    /// Read when the component is built. With the type of an `impl Into<T>`.
    Once { ty: Type, into: bool },
    /// `impl IntoProp<T>`.
    Bound(Type),
    /// `impl Fn()` or `impl Fn(T)`: with a payload or without.
    Event(Option<Type>),
    /// `impl IntoView` or `AnyView`; or an `Option<AnyView>`.
    Slot { option: bool },
    /// `impl Fn(T) -> V` of a view, or without `T`: filled at every call.
    Scoped(Option<Type>),
    /// Why a script cannot give it.
    Unsupported(String),
}

const MODEL: &str = "model_value";
const UPDATE: &str = "update_model_value";

/// The components of a source file: its `#[component]` functions that other
/// modules can call.
pub fn read(source: &str, module: &str) -> syn::Result<Vec<RustComponent>> {
    let module: syn::Path = syn::parse_str(module)?;
    let file = syn::parse_file(source)?;
    let functions = file.items.iter().filter_map(|item| match item {
        syn::Item::Fn(item) => Some(item),
        _ => None,
    });
    Ok(functions
        .filter(|item| !matches!(item.vis, Visibility::Inherited))
        .filter(|item| {
            let marked = |attr: &Attribute| {
                let last = attr.path().segments.last();
                last.is_some_and(|last| last.ident == "component")
            };
            item.attrs.iter().any(marked)
        })
        .map(|item| RustComponent {
            tag: pascal(&item.sig.ident.unraw().to_string()),
            module: module.clone(),
            function: item.sig.ident.clone(),
            parameters: item
                .sig
                .inputs
                .iter()
                .filter_map(|input| parameter(input, item))
                .collect(),
        })
        .collect())
}

fn pascal(name: &str) -> String {
    let parts = name.split('_').filter(|part| !part.is_empty());
    parts
        .map(|part| part[..1].to_uppercase() + &part[1..])
        .collect()
}

fn parameter(input: &FnArg, item: &ItemFn) -> Option<Parameter> {
    let FnArg::Typed(input) = input else {
        return None;
    };
    let Pat::Ident(pat) = &*input.pat else {
        return None;
    };
    let name = pat.ident.unraw().to_string();
    let kind = kind(&input.ty, item);
    let name = match kind {
        Kind::Event(_) => name.strip_prefix("on_").unwrap_or(&name).to_owned(),
        _ => name,
    };
    Some(Parameter {
        name,
        ident: pat.ident.clone(),
        default: input.attrs.iter().any(|attr| attr.path().is_ident("prop")),
        kind,
    })
}

/// The traits of an `impl Trait` type, or of a type parameter.
fn bounds(ty: &Type, item: &ItemFn) -> Option<Vec<TraitBound>> {
    let traits = |bounds: &Punctuated<TypeParamBound, Token![+]>| {
        let bounds = bounds.iter().filter_map(|bound| match bound {
            TypeParamBound::Trait(bound) => Some(bound.clone()),
            _ => None,
        });
        bounds.collect::<Vec<_>>()
    };
    if let Type::ImplTrait(ty) = ty {
        return Some(traits(&ty.bounds));
    }
    let Type::Path(path) = ty else {
        return None;
    };
    let ident = path.path.get_ident()?;
    let generics = &item.sig.generics;
    let own = generics.params.iter().find_map(|param| match param {
        GenericParam::Type(param) if param.ident == *ident => Some(traits(&param.bounds)),
        _ => None,
    });
    let mut own = own?;
    for predicate in generics.where_clause.iter().flat_map(|w| &w.predicates) {
        if let WherePredicate::Type(predicate) = predicate
            && tokens(&predicate.bounded_ty) == tokens(ty)
        {
            own.extend(traits(&predicate.bounds));
        }
    }
    Some(own)
}

/// The type in `Name<T>`, and `Name`.
pub(crate) fn generic(path: &syn::Path) -> Option<(String, Option<Type>)> {
    let last = path.segments.last()?;
    let inner = match &last.arguments {
        PathArguments::AngleBracketed(arguments) => {
            arguments.args.iter().find_map(|argument| match argument {
                GenericArgument::Type(ty) => Some(ty.clone()),
                _ => None,
            })
        }
        _ => None,
    };
    Some((last.ident.to_string(), inner))
}

fn kind(ty: &Type, item: &ItemFn) -> Kind {
    let shown = || tokens(ty).replace("'static", "'static ");
    let unsupported = |instead: &str| Kind::Unsupported(format!("`{}`{instead}", shown()));
    let Some(bounds) = bounds(ty, item) else {
        return match ty {
            Type::Path(path) => match generic(&path.path) {
                Some((name, _)) if name == "AnyView" => Kind::Slot { option: false },
                Some((name, Some(Type::Path(inner))))
                    if name == "Option"
                        && generic(&inner.path).is_some_and(|(name, _)| name == "AnyView") =>
                {
                    Kind::Slot { option: true }
                }
                Some((name, _)) if name == "Signal" || name == "Computed" => {
                    unsupported(": take an `impl IntoProp<…>` to follow a value of a script")
                }
                _ => Kind::Once {
                    ty: ty.clone(),
                    into: false,
                },
            },
            Type::Tuple(_) | Type::Array(_) => Kind::Once {
                ty: ty.clone(),
                into: false,
            },
            Type::Reference(reference) if crate::is_one_of(&["str"], &tokens(&reference.elem)) => {
                unsupported(": take a `String` or an `Arc<str>`")
            }
            _ => unsupported(""),
        };
    };
    for bound in &bounds {
        let Some(last) = bound.path.segments.last() else {
            continue;
        };
        let name = last.ident.to_string();
        if let PathArguments::Parenthesized(call) = &last.arguments {
            let silent = matches!(&call.output, ReturnType::Default)
                || matches!(&call.output, ReturnType::Type(_, ty) if tokens(ty) == "()");
            let shown = match &call.output {
                ReturnType::Type(_, output) => {
                    matches!(kind(output, item), Kind::Slot { option: false })
                }
                ReturnType::Default => false,
            };
            return match call.inputs.len() {
                0 | 1 if shown => Kind::Scoped(call.inputs.first().cloned()),
                _ if !silent => unsupported(": a handler of a script returns nothing to Rust"),
                0 => Kind::Event(None),
                1 => Kind::Event(call.inputs.first().cloned()),
                _ => unsupported(": an event has one payload, which can be an object"),
            };
        }
        match (name.as_str(), generic(&bound.path)) {
            ("IntoView", _) => return Kind::Slot { option: false },
            ("IntoProp", Some((_, Some(ty)))) => return Kind::Bound(ty),
            ("Into", Some((_, Some(ty)))) if plain(&ty) => return Kind::Once { ty, into: true },
            _ => {}
        }
    }
    unsupported("")
}

fn tokens(ty: &Type) -> String {
    crate::types::bare(&ty.to_token_stream().to_string())
}

/// Types that can be named where the bindings are.
fn plain(ty: &Type) -> bool {
    crate::is_one_of(&["String", "Arc<str>", "f32", "f64", "bool"], &tokens(ty))
}

fn is_option(ty: &Type) -> bool {
    matches!(ty, Type::Path(path) if generic(&path.path).is_some_and(|(name, _)| name == "Option"))
}

impl Parameter {
    fn is_slot(&self) -> bool {
        matches!(self.kind, Kind::Slot { .. } | Kind::Scoped(_))
    }

    /// Whether a template may leave it out.
    fn optional(&self) -> bool {
        self.default
            || match &self.kind {
                Kind::Once { ty, .. } | Kind::Bound(ty) => is_option(ty),
                Kind::Event(_) | Kind::Slot { .. } | Kind::Scoped(_) => true,
                Kind::Unsupported(_) => false,
            }
    }
}

impl RustComponent {
    /// Why no template can use it.
    pub fn unsupported(&self) -> Option<String> {
        let parameter = self.parameters.iter().find(|parameter| {
            matches!(parameter.kind, Kind::Unsupported(_)) && !parameter.optional()
        })?;
        let Kind::Unsupported(why) = &parameter.kind else {
            return None;
        };
        let (tag, name) = (&self.tag, &parameter.name);
        Some(format!(
            "<{tag}> needs `{name}`, which a script cannot give as {why}"
        ))
    }

    fn slot(&self, name: &str) -> bool {
        let mut parameters = self.parameters.iter();
        parameters.any(|p| p.name == name && p.is_slot())
    }

    /// What is wrong with a use of it.
    pub(crate) fn check(&self, used: &Used, given: &Given, wrong: &mut Vec<String>) {
        let tag = &self.tag;
        if let Some(why) = self.unsupported() {
            wrong.push(format!("{}: {why}", used.loc));
            return;
        }
        let property = |name: &str| {
            let mut parameters = self.parameters.iter();
            parameters.find(|p| p.name == name && !matches!(p.kind, Kind::Event(_)))
        };
        let event = |name: &str| {
            let mut parameters = self.parameters.iter();
            parameters.any(|p| p.name == name && matches!(p.kind, Kind::Event(_)))
        };
        for (name, at) in &used.attrs {
            match property(name).map(|p| &p.kind) {
                Some(Kind::Once { .. } | Kind::Bound(_)) => {}
                Some(Kind::Unsupported(why)) => {
                    wrong.push(format!("{at}: a script cannot give `{name}` as {why}"));
                }
                Some(_) => wrong.push(format!(
                    "{at}: `{name}` of <{tag}> is a slot: write <template #{name}>"
                )),
                None => wrong.push(format!("{at}: <{tag}> has no property `{name}`")),
            }
        }
        for (name, at) in &used.events {
            if !event(name) {
                wrong.push(format!("{at}: <{tag}> has no event `@{name}`"));
            }
        }
        if let Some(at) = &used.model
            && (property(MODEL).is_none() || !event(UPDATE))
        {
            wrong.push(format!(
                "{at}: <{tag}> has no v-model: it takes `{MODEL}` and `on_{UPDATE}`"
            ));
        }
        for (name, at) in &used.slots {
            if !self.slot(name) {
                wrong.push(format!("{at}: <{tag}> has no slot `{name}`"));
            }
        }
        for (name, at) in &used.scoped {
            let passes =
                |p: &&Parameter| p.name == *name && matches!(p.kind, Kind::Scoped(Some(_)));
            if self.slot(name) && self.parameters.iter().find(passes).is_none() {
                wrong.push(format!(
                    "{at}: the slot `{name}` of <{tag}> passes nothing to the template"
                ));
            }
        }
        if (used.text || used.children) && !self.slot("children") {
            wrong.push(format!("{}: <{tag}> has no children", used.loc));
        }
        for (name, at) in &used.held {
            wrong.push(format!(
                "{at}: .{name}: <{tag}> tells what happened, not the keys held: \
                 give the component an event for it"
            ));
        }
        for (name, at) in &used.outer {
            wrong.push(format!(
                "{at}: {name} is not supported on a component: put it on an element around it"
            ));
        }
        for parameter in self.parameters.iter().filter(|p| !p.optional()) {
            let name = &parameter.name;
            let model = name == MODEL && used.model.is_some();
            if !model && !used.may_have(name, given) {
                wrong.push(format!("{}: <{tag}> needs `{name}`", used.loc));
            }
        }
    }

    /// The arm that builds it.
    pub fn arm(&self, runtime: &TokenStream) -> TokenStream {
        let (tag, module, function) = (&self.tag, &self.module, &self.function);
        let names = |wanted: &dyn Fn(&Parameter) -> bool| {
            let named = self.parameters.iter().filter(|p| wanted(p));
            let names = named.map(|p| &p.name).collect::<Vec<_>>();
            quote!(&[#(#names),*])
        };
        let once = names(&|p| matches!(p.kind, Kind::Once { .. }));
        let bound = names(&|p| matches!(p.kind, Kind::Bound(_)));
        let needed = names(&|p| matches!(p.kind, Kind::Bound(_)) && !p.optional());
        let events = names(&|p| matches!(p.kind, Kind::Event(_)));
        let slots = names(&Parameter::is_slot);
        let setters = self.parameters.iter().filter_map(|parameter| {
            let (name, ident) = (&parameter.name, &parameter.ident);
            // The default is written beside the function; `#[component]`
            // hands it out through this trait.
            let taker = format_ident!("__{}Props_{}", tag, ident.unraw());
            let unset = quote!(#runtime::view::__component::Unset);
            let default = quote!(<#unset as #module::#taker>::__take(#unset));
            let value = match &parameter.kind {
                Kind::Unsupported(_) => return None,
                Kind::Once { ty, into: true } if parameter.default => {
                    quote!(c.value_or::<#ty>(#name, || #default.into()))
                }
                Kind::Once { .. } if parameter.default => {
                    quote!(c.value_or(#name, || #default))
                }
                Kind::Once { ty, into: true } => quote!(c.value::<#ty>(#name)?),
                Kind::Once { .. } => quote!(c.value(#name)?),
                Kind::Bound(_) if parameter.default => {
                    quote!(c.bound(#name, Some(view::IntoProp::into_source(#default)))?)
                }
                Kind::Bound(_) => quote!(c.bound(#name, None)?),
                Kind::Event(payload) => {
                    let send = quote!(let send = c.event(#name););
                    if payload.is_some() {
                        quote!({ #send move |payload| send(payload.into()) })
                    } else {
                        quote!({ #send move || send(::nana_ui_script::Value::Null) })
                    }
                }
                Kind::Scoped(Some(_)) => quote!({
                    let slot = c.scoped(#name);
                    move |given| slot(given.into())
                }),
                Kind::Scoped(None) => quote!({
                    let slot = c.scoped(#name);
                    move || slot(::nana_ui_script::Value::Null)
                }),
                Kind::Slot { option: true } if parameter.default => {
                    quote!(c.slot(#name).or_else(|| #default))
                }
                Kind::Slot { option: true } => quote!(c.slot(#name)),
                Kind::Slot { .. } if parameter.default => {
                    quote!(c.slot(#name).unwrap_or_else(|| #default.into_any()))
                }
                Kind::Slot { .. } => quote!(c.slot(#name).unwrap_or_else(|| ().into_any())),
            };
            Some(quote!(.#ident(#value)))
        });
        let imports = crate::imports(runtime);
        quote! {
            #tag => {
                fn build(e: &::nana_ui_script::bind::Element<'_>) -> view::AnyView {
                    #imports
                static SHAPE: ::nana_ui_script::component::Shape =
                    ::nana_ui_script::component::Shape {
                        once: #once,
                        bound: #bound,
                        needed: #needed,
                        events: #events,
                        slots: #slots,
                    };
                e.component(&SHAPE, |c| {
                    Some(#module::#function::Props::__new() #(#setters)* .__build().into_any())
                })
                }
                build(e)
            }
        }
    }

    /// Its line in `controls.d.ts`.
    pub fn declaration(&self) -> String {
        let mut props = String::new();
        let mut slots = String::new();
        for parameter in &self.parameters {
            let name = crate::camel(&parameter.name);
            let optional = if parameter.optional() { "?" } else { "" };
            match &parameter.kind {
                Kind::Once { ty, .. } | Kind::Bound(ty) => {
                    _ = write!(props, "{name}{optional}: {}; ", typescript(ty));
                }
                Kind::Event(payload) => {
                    let event = match payload {
                        Some(ty) => format!("value: {}", typescript(ty)),
                        None => String::new(),
                    };
                    if parameter.name == UPDATE {
                        _ = write!(props, "\"onUpdate:modelValue\"?: ({event}) => void; ");
                    } else {
                        let name = name[..1].to_uppercase() + &name[1..];
                        _ = write!(props, "on{name}?: ({event}) => void; ");
                    }
                }
                Kind::Slot { .. } | Kind::Scoped(_) => {
                    let name = match &*parameter.name {
                        "children" => "default",
                        _ => &name,
                    };
                    let given = match &parameter.kind {
                        Kind::Scoped(Some(ty)) => format!("props: {}", typescript(ty)),
                        _ => String::new(),
                    };
                    _ = write!(slots, "{name}?: ({given}) => unknown; ");
                }
                Kind::Unsupported(_) => {}
            }
        }
        format!("    {}: Component<{{ {props}}}, {{ {slots}}}>;\n", self.tag)
    }
}

/// How a script writes a Rust type; `any` for one of the application's.
pub(crate) fn typescript(ty: &Type) -> String {
    let ty = match ty {
        Type::Reference(reference) => &*reference.elem,
        ty => ty,
    };
    let Type::Path(path) = ty else {
        return "any".into();
    };
    let inner = |ty: Option<Type>| ty.map_or_else(|| "any".into(), |ty| typescript(&ty));
    match generic(&path.path) {
        Some((name, of)) => match (name.as_str(), of) {
            ("Option", of) => format!("{} | null", inner(of)),
            ("Vec", of) => format!("({})[]", inner(of)),
            ("Arc", Some(of)) => typescript(&of),
            ("bool", _) => "boolean".into(),
            ("String" | "str" | "Icon", _) => "string".into(),
            ("LengthSpec", _) => "number | string".into(),
            (
                "f32" | "f64" | "i8" | "i16" | "i32" | "i64" | "isize" | "u8" | "u16" | "u32"
                | "u64" | "usize",
                _,
            ) => "number".into(),
            _ => "any".into(),
        },
        None => "any".into(),
    }
}
