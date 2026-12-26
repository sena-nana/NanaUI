//! What a script writes for each type of the control table: which types have
//! no JS form, how the others are read, and `controls.d.ts`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use proc_macro2::TokenStream;
use quote::quote;
use syn::Type;

use crate::component::{self, RustComponent};
use crate::{CONTROLS, Control, LAYOUT, camel, event_name};

/// Field types no script can give, on purpose.
pub(crate) const NOT_FROM_JS: &[&str] = &[
    // A Rust function that paints.
    "Option<NodePainter>",
    // Whether the pointer and the focus are on a row: the framework writes
    // it, and `keep_tools` is what an application says.
    "RowToolsPresence",
];

/// Events no script can hear, on purpose.
pub(crate) const NOT_TO_JS: &[&str] = &[
    // It names an item by its node only, and a handler cannot ask the tree
    // which item that is.
    "ListSelectionRequested",
];

macro_rules! words {
    ($($krate:ident::$ty:ident { $($variant:ident),* })*) => {
        /// Types whose values are words, by their variants.
        const WORDS: &[(&str, &[&str])] =
            &[$((stringify!($ty), &[$(stringify!($variant)),*])),*];
    };
}

nana_ui_view_schema::for_each_word_type!(words);

/// Types that are text in JS and have no name there.
const TEXT: &[&str] = &[
    "InlineContent",
    "SemanticColorRole",
    "TextValue",
    "TextureSlotName",
];

type Fields = &'static [(&'static str, &'static str)];

/// The JS form of an entry of the tables.
enum Form {
    Object {
        /// In TypeScript, empty for none.
        short: &'static str,
        required: Fields,
        optional: Fields,
    },
    /// In TypeScript.
    ByHand(&'static str),
}

macro_rules! data {
    (objects {$(
        $krate:ident::$ty:ident $(<$of:ty>)? $(($($short:literal |)? $($must:ident: $must_ty:ty),*))? {
            $($field:ident: $field_ty:ty),* $(; without $($skipped:ident),*)?
        }
    )*} by_hand {$($hand_krate:ident::$hand:ident = $($text:literal)+)*}) => {
        /// The other types with a `FromScript` of their own.
        const DATA: &[(&str, Form)] = &[
            $((stringify!($ty), Form::Object {
                short: concat!($($($short)?)?),
                required: &[$($((stringify!($must), stringify!($must_ty))),*)?],
                optional: &[$((stringify!($field), stringify!($field_ty))),*],
            }),)*
            $((stringify!($hand), Form::ByHand(concat!($($text),+))),)*
        ];
    };
}

nana_ui_view_schema::for_each_data_type!(data);

macro_rules! events {
    (objects {$(
        $krate:ident::$ty:ident {
            $($field:ident: $field_ty:ty $(=> |$value:ident| $as:expr)?),*
            $(; without $($skipped:ident),*)?
        }
    )*} by_hand {$($hand_krate:ident::$hand:ident = $($text:literal)+)*}) => {
        /// What handlers get.
        const EVENTS: &[(&str, Form)] = &[
            $((stringify!($ty), Form::Object {
                short: "",
                required: &[$((stringify!($field), stringify!($field_ty))),*],
                optional: &[],
            }),)*
            $((stringify!($hand), Form::ByHand(concat!($($text),+))),)*
        ];
    };
}

nana_ui_view_schema::for_each_event_type!(events);

impl Form {
    fn typescript(&self) -> String {
        let (short, required, optional) = match self {
            Self::ByHand(text) => return (*text).to_owned(),
            Self::Object {
                short,
                required,
                optional,
            } => (short, required.iter(), optional.iter()),
        };
        let required = required.map(|(name, ty)| {
            let null = if bare(ty).starts_with("Option<") {
                " | null"
            } else {
                ""
            };
            format!("{}: {}{null}", camel(name), typescript(&parse(ty)))
        });
        let optional =
            optional.map(|(name, ty)| format!("{}?: {}", camel(name), typescript(&parse(ty))));
        let fields: Vec<_> = required.chain(optional).collect();
        let or = if short.is_empty() { "" } else { " | " };
        format!("{short}{or}{{ {} }}", fields.join("; "))
    }
}

/// `stringify!` spaces a type as it was written or passed on.
pub(crate) fn bare(ty: &str) -> String {
    ty.split_whitespace().collect()
}

pub(crate) fn is_one_of(types: &[&str], ty: &str) -> bool {
    types.iter().any(|known| bare(known) == bare(ty))
}

fn parse(ty: &str) -> Type {
    syn::parse_str(ty).expect("a type of the table")
}

/// Whether the table's type `ty` has a `FromScript` of its own. Any other
/// type reads the text a template would hold.
pub(crate) fn is_data(ty: &str) -> bool {
    data(&parse(ty))
}

fn data(ty: &Type) -> bool {
    match ty {
        Type::Array(_) => true,
        Type::Slice(items) => data(&items.elem),
        Type::Path(path) => match component::generic(&path.path) {
            Some((name, _)) if is_declared(&name) => true,
            Some((name, Some(of))) if ["Arc", "Option", "Vec"].contains(&&*name) => data(&of),
            _ => false,
        },
        _ => false,
    }
}

fn is_declared(name: &str) -> bool {
    WORDS.iter().any(|(known, _)| *known == name) || DATA.iter().any(|(known, _)| *known == name)
}

/// The words of an enum, in TypeScript.
fn words(variants: &[&str]) -> String {
    let words = variants
        .iter()
        .map(|variant| format!("\"{}\"", kebab(variant)));
    words.collect::<Vec<_>>().join(" | ")
}

/// `AutoHide` → `auto-hide`.
fn kebab(variant: &str) -> String {
    let mut word = String::new();
    for (at, letter) in variant.char_indices() {
        if at > 0 && letter.is_ascii_uppercase() {
            word.push('-');
        }
        word.push(letter.to_ascii_lowercase());
    }
    word
}

/// A field's type where it can be named without its crate. Some fields are
/// written as two types, which leaves nothing to infer from.
pub(crate) fn spelled(ty: &str) -> TokenStream {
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
    let ty = parse(ty);
    quote!(#ty)
}

/// How a script writes a field of the type `ty`; leaving it out is what
/// `None` is. `any` for a type this file does not know.
fn typescript(ty: &Type) -> String {
    match ty {
        Type::Tuple(parts) => {
            let parts: Vec<_> = parts.elems.iter().map(typescript).collect();
            format!("[{}]", parts.join(", "))
        }
        Type::Array(parts) if matches!(&*parts.elem, Type::Path(of) if of.path.is_ident("f32")) => {
            "Color".into()
        }
        Type::Array(_) => "Size".into(),
        Type::Slice(items) => format!("{}[]", typescript(&items.elem)),
        Type::Path(path) => match component::generic(&path.path) {
            Some((name, Some(of))) if name == "Option" => typescript(&of),
            Some((name, Some(of))) if name == "Vec" => format!("{}[]", typescript(&of)),
            Some((name, Some(of @ Type::Slice(_)))) if name == "Arc" => typescript(&of),
            Some((name, _)) if is_declared(&name) => name,
            Some((name, _)) if TEXT.contains(&&*name) => "string".into(),
            _ => component::typescript(ty),
        },
        _ => "any".into(),
    }
}

/// `controls.d.ts`: the tags, attributes and events for Volar and `vue-tsc`.
pub(crate) fn declarations(rust: &[RustComponent]) -> String {
    let mut out = String::from(
        "// Generated by nana-ui-script-build from the control table.\n\
         import type { DefineComponent, StyleValue } from \"vue\";\n\n\
         type Control<P> = DefineComponent<P & { class?: unknown; style?: StyleValue }>;\n\
         type Component<P, S> = new () => { $props: P & { key?: PropertyKey }; $slots: S };\n\n\
         /** A number, which an attribute may write as text: `gap=\"4\"`. */\n\
         export type Numeric = number | `${number}`;\n\
         /** A CSS colour; events give `#rrggbb`, or `#rrggbbaa` where it is not opaque. */\n\
         export type Color = string;\n\
         /** Width and height. */\n\
         export type Size = [number, number];\n",
    );
    for (name, variants) in WORDS {
        _ = writeln!(out, "export type {name} = {};", words(variants));
    }
    for (name, form) in DATA.iter().chain(EVENTS) {
        _ = writeln!(out, "export type {name} = {};", form.typescript());
    }
    out.push_str("\ndeclare module \"vue\" {\n  export interface GlobalComponents {\n");
    for (tag, _) in LAYOUT {
        _ = writeln!(out, "    {tag}: Control<{{ gap?: Numeric }}>;");
    }
    _ = writeln!(
        out,
        "    Virtual: Control<{{ rowHeight: number | string; height?: number | string; \
         width?: number | string; overscan?: number | string; measured?: boolean; grow?: boolean }}>;"
    );
    for control in CONTROLS.iter().filter(|c| c.unsupported().is_none()) {
        let props = properties(control);
        let props = props.iter().map(|(name, ty)| format!("{name}?: {ty}"));
        let props = props.collect::<Vec<_>>().join("; ");
        _ = writeln!(out, "    {}: Control<{{ {props} }}>;", control.tag);
    }
    for component in rust.iter().filter(|c| c.unsupported().is_none()) {
        out.push_str(&component.declaration());
    }
    // Vue's own, and what they take here besides.
    out.push_str(
        "  }\n  export interface TransitionProps {\n    \
         /** Milliseconds a moved row of a `<TransitionGroup>` travels for. */\n    \
         move?: Numeric;\n    \
         /** Of the `tag` of a `<TransitionGroup>`. */\n    \
         gap?: Numeric;\n  }\n}\n\nexport {};\n",
    );
    out
}

/// What an attribute of the type takes, given that it may be text.
fn attribute(typescript: String) -> String {
    match &*typescript {
        "number" => "Numeric".into(),
        _ => typescript,
    }
}

/// The attributes, events and `v-model` of `control`, by their names in JS.
fn properties(control: &Control) -> BTreeMap<String, String> {
    let mut props = BTreeMap::new();
    for (name, kind) in control.arguments {
        let ty = match *kind {
            "text" => "string",
            "expr" => "number | string",
            _ => "Numeric",
        };
        props.insert(camel(name), ty.to_owned());
    }
    let fields = control.fields.iter();
    for (name, ty) in fields.filter(|(_, ty)| !is_one_of(NOT_FROM_JS, ty)) {
        props.insert(camel(name), attribute(typescript(&parse(ty))));
    }
    for (on, event, with) in control.events() {
        if with && NOT_TO_JS.contains(&event) {
            continue;
        }
        let event = match EVENTS.iter().find(|(known, _)| *known == event) {
            _ if !with => String::new(),
            Some(_) => format!("event: {event}"),
            None => "event: any".into(),
        };
        let name = event_name(on);
        let name = format!("on{}{}", name[..1].to_uppercase(), camel(&name[1..]));
        props.insert(name, format!("({event}) => void"));
    }
    if let Some((field, ..)) = control.model {
        let ty = control.fields.iter().find(|(name, _)| *name == field);
        let ty = ty.map_or_else(|| "any".into(), |(_, ty)| typescript(&parse(ty)));
        let update = format!("(value: {ty}) => void");
        props.insert("\"onUpdate:modelValue\"".into(), update);
        // A field shows the number that `v-model.number` makes of its text.
        let shown = match &*ty {
            "string" => "string | number".into(),
            _ => attribute(ty),
        };
        props.insert("modelValue".into(), shown);
        let modifiers = "{ trim?: true; number?: true; lazy?: true }";
        props.insert("modelModifiers".into(), modifiers.into());
    }
    props
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new type of the table has to be written down here, or a template
    /// that uses it would neither be checked nor read.
    #[test]
    fn every_type_of_the_table_is_known() {
        let declared = declarations(&[]);
        let unknown: Vec<_> = declared
            .lines()
            .filter(|line| line.contains("any"))
            .collect();
        assert_eq!(unknown, [""; 0]);
        for closed in NOT_FROM_JS {
            let mut fields = CONTROLS.iter().flat_map(|control| control.fields);
            assert!(
                fields.any(|(_, ty)| bare(ty) == *closed),
                "{closed} is gone"
            );
        }
    }

    #[test]
    fn a_field_is_declared_as_a_script_writes_it() {
        let declared = declarations(&[]);
        for line in [
            "export type TooltipPlacement = \"follow-cursor\" | \"top\" | \"right\" | \"bottom\" | \"left\";",
            "Breadcrumb: Control<{ items?: BreadcrumbItem[]; onSelect?: (event: BreadcrumbEvent) => void }>;",
            "Tooltip: Control<{ config?: TooltipConfig; label?: string }>;",
            "; value?: Color }>;",
            "ticks?: RangeTick[];",
            "resizeBounds?: [number, number]",
            "onClick?: () => void;",
        ] {
            assert!(declared.contains(line), "{line} in {declared}");
        }
    }
}
