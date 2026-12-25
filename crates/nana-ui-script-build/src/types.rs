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

/// The other types with a `FromScript` of their own, in TypeScript.
const DATA: &[(&str, &str)] = &[
    (
        "BreadcrumbItem",
        "string | { label: string; tone?: BreadcrumbTone; interactive?: boolean }",
    ),
    (
        "DialogClosePolicy",
        "{ closeOnEscape?: boolean; closeOnOutside?: boolean; closeDisabled?: boolean }",
    ),
    (
        "DialogSize",
        "\"compact\" | \"default\" | \"medium\" | \"wide\" | \"workspace\" | number | \
         `${number}${\"px\" | \"%\" | \"em\" | \"rem\" | \"vw\" | \"vh\"}` | \
         `min(${number}px, ${number}vw)`",
    ),
    ("GpuViewPalette", "{ background?: Color; accent?: Color }"),
    ("Icon", "string"),
    (
        "MediaTimeMapping",
        "number | { origin?: number; inPoint?: number; rate?: number; outPoint?: number | null }",
    ),
    (
        "MediaTransportIcons",
        "{ play?: Icon; pause?: Icon; volume?: Icon; volumeMuted?: Icon; fullscreen?: Icon; \
         fullscreenExit?: Icon; settings?: Icon }",
    ),
    (
        "MenuItemMark",
        "\"command\" | { check: boolean } | { radio: boolean }",
    ),
    ("ModalInitialFocus", "\"surface\" | \"first-action\""),
    ("RangeMarker", "number | { value: number; label?: string }"),
    (
        "RangeTick",
        "number | { value: number; shape?: RangeTickShape; filled?: boolean; tone?: string; \
         color?: Color }",
    ),
    (
        "SelectOption",
        "string | { value: string; label?: string; hint?: string; image?: string; \
         disabled?: boolean }",
    ),
    (
        "SizePreset",
        "Size | { value: Size; label?: string; disabled?: boolean }",
    ),
    (
        "TooltipConfig",
        "{ placement?: TooltipPlacement; delayMs?: number; gap?: number; \
         viewportPadding?: number; maxWidth?: number; overlayMount?: OverlayMount }",
    ),
    (
        "TreeNode",
        "{ id: string; label?: string; icon?: Icon; disabled?: boolean; expanded?: boolean; \
         children?: TreeNode[] }",
    ),
    ("TreeSelection", "string | string[] | null"),
];

/// What handlers get, in TypeScript.
const EVENTS: &[(&str, &str)] = &[
    ("BreadcrumbEvent", "{ index: number }"),
    ("ColorChanged", "{ value: Color }"),
    ("ColorSubmitted", "{ value: Color }"),
    ("CurveChanged", "{ point: number | null; values: number[] }"),
    ("CurveInput", "{ point: number | null; values: number[] }"),
    ("DialogToggled", "{ open: boolean }"),
    (
        "MediaTransportEvent",
        "{ type: \"play-pause\" | \"seek-started\" | \"seek-ended\" | \"fullscreen\" | \
         \"menu-opened\" | \"menu-closed\" } | { type: \"seek\"; position: number } | \
         { type: \"volume\"; volume: number } | { type: \"mute\"; muted: boolean }",
    ),
    ("NumberChanged", "{ value: number }"),
    ("NumberSubmitted", "{ value: number }"),
    ("OverlayChanged", "{ open: boolean }"),
    ("OverlayClosing", "null"),
    ("PanelResized", "{ width: number }"),
    ("RangeChanged", "{ value: number }"),
    ("RangeInput", "{ value: number }"),
    ("RangeSpanChanged", "{ low: number; high: number }"),
    (
        "RangeSpanEntered",
        "{ thumb: \"low\" | \"high\"; value: number }",
    ),
    ("RangeSpanInput", "{ low: number; high: number }"),
    ("ScrollChanged", "{ offset: { x: number; y: number } }"),
    ("SelectChanged", "{ value: string }"),
    ("SelectToggled", "{ open: boolean }"),
    ("SizeFieldChanged", "{ value: Size }"),
    ("SizeFieldSubmitted", "{ value: Size }"),
    (
        "TabsEvent",
        "{ type: \"select\" | \"reorder\" | \"close\" | \"transfer\"; value: string }",
    ),
    ("TextChanged", "{ value: string }"),
    ("TextSubmitted", "{ value: string }"),
    (
        "ThumbnailPick",
        "{ type: \"leave\" } | { type: \"hover\"; x: number; y: number } | { type: \"press\"; \
         x: number; y: number; altKey: boolean; ctrlKey: boolean; metaKey: boolean; \
         shiftKey: boolean }",
    ),
    ("ToggleChanged", "{ checked: boolean }"),
    (
        "TreeSelectionRequested",
        "{ type: \"press\" | \"move\" | \"toggle\" | \"select-all\"; id: string; \
         toggle: boolean; extend: boolean }",
    ),
];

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
            Some((name, _)) if declared(&name).is_some() => true,
            Some((name, Some(of))) if ["Arc", "Option", "Vec"].contains(&&*name) => data(&of),
            _ => false,
        },
        _ => false,
    }
}

/// The type `name` of [`WORDS`] or [`DATA`], in TypeScript.
fn declared(name: &str) -> Option<String> {
    if let Some((_, ty)) = DATA.iter().find(|(known, _)| *known == name) {
        return Some((*ty).to_owned());
    }
    let (_, variants) = WORDS.iter().find(|(known, _)| *known == name)?;
    let words = variants
        .iter()
        .map(|variant| format!("\"{}\"", kebab(variant)));
    Some(words.collect::<Vec<_>>().join(" | "))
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
            Some((name, _)) if declared(&name).is_some() => name,
            Some((name, _))
                if ["InlineContent", "SemanticColorRole", "TextureSlotName"].contains(&&*name) =>
            {
                "string".into()
            }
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
         /** A CSS colour; events give `#rrggbb`, or `#rrggbbaa` where it is not opaque. */\n\
         export type Color = string;\n\
         /** Width and height. */\n\
         export type Size = [number, number];\n",
    );
    let named = WORDS
        .iter()
        .map(|(name, _)| *name)
        .chain(DATA.iter().map(|(name, _)| *name));
    for name in named {
        let ty = declared(name).unwrap_or_default();
        _ = writeln!(out, "export type {name} = {ty};");
    }
    for (name, ty) in EVENTS {
        _ = writeln!(out, "export type {name} = {ty};");
    }
    out.push_str("\ndeclare module \"vue\" {\n  export interface GlobalComponents {\n");
    for (tag, _) in LAYOUT {
        _ = writeln!(out, "    {tag}: Control<{{ gap?: number }}>;");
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
    out.push_str("  }\n}\n\nexport {};\n");
    out
}

/// The attributes, events and `v-model` of `control`, by their names in JS.
fn properties(control: &Control) -> BTreeMap<String, String> {
    let mut props = BTreeMap::new();
    for (name, kind) in control.arguments {
        let ty = match *kind {
            "text" => "string",
            "expr" => "number | string",
            _ => "number",
        };
        props.insert(camel(name), ty.to_owned());
    }
    let fields = control.fields.iter();
    for (name, ty) in fields.filter(|(_, ty)| !is_one_of(NOT_FROM_JS, ty)) {
        props.insert(camel(name), typescript(&parse(ty)));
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
        props.insert("modelValue".into(), ty);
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
