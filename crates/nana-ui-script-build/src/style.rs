//! `:style`: how a property takes a value known only at run time.
//!
//! No property is described here. The CSS engine compiles each one with
//! probe values, and the statements it gives become code by putting the
//! runtime's value where the probe's stands. Code is kept only when it gives
//! what the engine gives for a second probe, so a property that does more
//! with its value than store it is refused instead of being approximated.

use std::collections::{BTreeMap, BTreeSet};

use nana_ui_view_codegen::compile_declaration;
use proc_macro2::TokenStream;
use quote::quote;
use serde::Deserialize;

/// What `:style` may be given, as `js/compile.mjs` found it.
#[derive(Deserialize, Default)]
pub(crate) struct Computed {
    /// Property names that styles made in scripts may have. Any name an
    /// object there has is one, so most are no property at all.
    #[serde(default)]
    keys: Vec<String>,
    /// The application's string literals.
    #[serde(default)]
    words: Vec<String>,
}

/// One property of an object written in the template: its name, its place,
/// and its value when that is a literal.
pub(crate) type Written = (String, String, Option<String>);

const NUMBER: &str = "__n";

/// Code after a number, and what it does.
type Scale = (&'static str, fn(f32) -> f32);

fn parse(statements: &str) -> TokenStream {
    statements.parse().expect("compiled statements are Rust")
}

/// `property` compiled with `value`, or nothing.
fn probe(property: &str, value: &str) -> Option<String> {
    compile_declaration(property, value).ok()
}

/// The statements for `{number}{unit}` with [`NUMBER`] in place of the
/// number.
fn with_number(property: &str, unit: &str) -> Option<String> {
    // A font size is stored in pixels, an opacity as a fraction.
    let scales: [Scale; 4] = [
        ("", |n| n),
        (" / 100.0", |n| n / 100.0),
        (" * 16.0", |n| n * 16.0),
        (" / 100.0 * 16.0", |n| n / 100.0 * 16.0),
    ];
    let (first, second) = (0.4375_f32, 0.3125_f32);
    let given = probe(property, &format!("{first}{unit}"))?;
    let expected = probe(property, &format!("{second}{unit}"))?;
    scales.iter().find_map(|(code, scale)| {
        let at = |n: f32| format!("{:?}f32", scale(n));
        let made = given.replace(&at(first), &format!("({NUMBER}{code})"));
        let same = made.replace(&format!("({NUMBER}{code})"), &at(second)) == expected;
        (made != given && same).then_some(made)
    })
}

fn with_integer(property: &str) -> Option<String> {
    let given = probe(property, "437")?;
    let expected = probe(property, "521")?;
    ["i32", "u16", "u32", "u8", "usize"].iter().find_map(|ty| {
        let made = given.replace(&format!("437{ty}"), &format!("({NUMBER} as {ty})"));
        let same = made.replace(&format!("({NUMBER} as {ty})"), &format!("521{ty}")) == expected;
        (made != given && same).then_some(made)
    })
}

/// The arms for numbers with `unit`, which keep the range the property has.
fn number_arm(property: &str, unit: &str) -> Option<TokenStream> {
    let n = quote!(__n);
    let pattern = match unit {
        "" => quote!(Css::Number(#n)),
        unit => quote!(Css::Length { number: #n, unit: #unit, .. }),
    };
    if let Some(made) = with_number(property, unit) {
        let clamped = made.replace(&format!("({NUMBER})"), "1.0f32");
        let clamps = probe(property, &format!("7.5{unit}")).is_some_and(|big| big == clamped);
        let negative = probe(property, &format!("-0.4375{unit}")).is_some();
        let body = parse(&made);
        let guard = (!negative && !clamps).then(|| quote!(if #n >= 0.0));
        let clamp = clamps.then(|| quote!(let #n = #n.clamp(0.0, 1.0);));
        return Some(quote!(#pattern #guard => { #clamp #body }));
    }
    let made = (unit.is_empty()).then(|| with_integer(property))??;
    let negative = probe(property, "-437").is_some();
    let body = parse(&made);
    let guard = (!negative).then(|| quote!(&& #n >= 0.0));
    Some(quote!(#pattern if #n.fract() == 0.0 #guard => { #body }))
}

/// The arm for every length at once, when the property stores a
/// `LengthSpec` and nothing else of it.
fn length_arm(property: &str) -> Option<TokenStream> {
    let made = |value: &str, stored: &str| {
        let given = probe(property, value)?;
        let made = given.replace(stored, "__spec");
        (made != given).then_some(made)
    };
    let px = made("7.25px", "__nana_patch::LengthSpec::Px(7.25f32)")?;
    let percent = made("9.5%", "__nana_patch::LengthSpec::Percent(9.5f32)")?;
    if px != percent || px.contains("7.25f32") {
        return None;
    }
    let negative = probe(property, "-7.25px").is_some();
    let body = parse(&px);
    let guard = (!negative).then(|| quote!(if __n >= 0.0));
    let number = (!negative).then(|| quote!(number: __n,));
    Some(quote!(Css::Length { #number spec: __spec, .. } #guard => { #body }))
}

fn color_arm(property: &str) -> Option<TokenStream> {
    let stored = |[r, g, b]: [f32; 3]| {
        let part = |n: f32| format!("{:?}f32", n / 255.0);
        let (r, g, b) = (part(r), part(g), part(b));
        format!("__nana_patch::PaintColor::Srgb{{rgba: [{r},{g},{b},1.0f32]}}")
    };
    let given = probe(property, "#112233")?;
    let made = given.replace(&stored([17.0, 34.0, 51.0]), "__color");
    let same = made.replace("__color", &stored([68.0, 85.0, 102.0]));
    if made == given || same != probe(property, "#445566")? {
        return None;
    }
    let body = parse(&made);
    Some(quote!(Css::Color(__color) => { #body }))
}

fn transform_arm(property: &str) -> Option<TokenStream> {
    let given = probe(property, "matrix(2, 3, 4, 5, 6, 7)")?;
    let stored = "Some(__nana_patch::PaintTransform{a: 2.0f32,b: 3.0f32,c: 4.0f32,\
                  d: 5.0f32,e: 6.0f32,f: 7.0f32})";
    let made = given.replace(stored, "Some(__transform.px)");
    let moved = made.replace(
        "relative_translation(__nana_layout,None)",
        "relative_translation(__nana_layout,__relative)",
    );
    if made == given || moved == made {
        return None;
    }
    let body = parse(&moved);
    Some(quote!(Css::Transform(__transform) => {
        let __relative = (!__transform.relative.is_zero()).then_some(__transform.relative);
        #body
    }))
}

/// Everything `property` can be given, as one arm of `style`; nothing when
/// that is nothing.
fn arm(property: &str, words: &BTreeSet<&str>) -> Option<TokenStream> {
    if compile_declaration(property, "none").is_err_and(|why| why.starts_with("unknown")) {
        return None;
    }
    let written: Vec<_> = words
        .iter()
        .filter_map(|word| {
            let body = parse(&probe(property, word)?);
            Some(quote!(Some(#word) => { #body }))
        })
        .collect();
    let mut forms = Vec::new();
    match length_arm(property) {
        Some(arm) => forms.push(arm),
        None => forms.extend(
            ["px", "%", "em", "rem"]
                .map(|unit| number_arm(property, unit))
                .into_iter()
                .flatten(),
        ),
    }
    forms.extend(number_arm(property, ""));
    forms.extend(color_arm(property));
    forms.extend(transform_arm(property));
    if written.is_empty() && forms.is_empty() {
        return None;
    }
    Some(quote! {
        #property => match __text {
            #(#written)*
            _ => match __value {
                #(#forms)*
                _ => return false,
            },
        },
    })
}

/// The body of `Controls::style`, with an error for each thing a template
/// writes that no property takes.
pub(crate) fn compile<'a>(
    computed: &Computed,
    written: impl Iterator<Item = &'a Written>,
    runtime: &TokenStream,
    errors: &mut Vec<String>,
) -> TokenStream {
    let words: BTreeSet<&str> = computed.words.iter().map(String::as_str).collect();
    let mut names: BTreeMap<&str, Option<TokenStream>> = BTreeMap::new();
    for name in &computed.keys {
        names.entry(name).or_insert_with(|| arm(name, &words));
    }
    for (name, at, value) in written {
        let known = names.entry(name).or_insert_with(|| arm(name, &words));
        if let Some(value) = value {
            if let Err(why) = compile_declaration(name, value) {
                errors.push(format!("{at}: `{value}` in :style: {why}"));
            }
        } else if known.is_none() {
            let why = compile_declaration(name, "none").err().unwrap_or_default();
            errors.push(
                if why.starts_with("unknown") || why.contains("stylesheet") {
                    format!("{at}: :style: {why}")
                } else {
                    format!(
                        "{at}: :style cannot work out `{name}`: use whole strings as its values"
                    )
                },
            );
        }
    }
    let arms: Vec<_> = names.into_values().flatten().collect();
    if arms.is_empty() {
        return quote!(false);
    }
    quote! {
        use ::nana_ui_script::bind::Css;
        use #runtime::view::__patch as __nana_patch;
        match name {
            #(#arms)*
            _ => return false,
        }
        true
    }
}
