//! What a template's declarations may say.
//!
//! Two reasons decide the lists here. A template may only affect its own
//! box: nothing fixed to the window, nothing that loads or animates. And it
//! must go away when unloaded: the engine keeps `calc()` lengths and
//! `light-dark()` colour pairs for the life of the process, so whatever
//! would make one is refused before the engine sees it.

use nana_ui_core::SemanticColorRole;
use nana_ui_css::ComponentValue;
use nana_ui_css::Span;
use nana_ui_css::syntax::Token;
use nana_ui_css::syntax::parser::{split_comma_groups, split_whitespace_items, trim_ws};

use crate::allow::AllowList;

/// Colour functions that give one fixed colour.
const COLOR_FUNCTIONS: [&str; 6] = ["rgb", "rgba", "hsl", "hsla", "oklch", "color-mix"];

/// Whether `name` is a property templates have.
pub(super) fn property(name: &str) -> Result<(), String> {
    if name.starts_with("--") {
        return Err("templates cannot define variables; the host provides them".to_owned());
    }
    let known = matches!(
        name,
        // Layout.
        "display" | "flex" | "flex-direction" | "flex-flow" | "flex-wrap" | "flex-grow"
            | "flex-shrink" | "flex-basis" | "order" | "align-items" | "align-self"
            | "align-content" | "justify-content" | "place-content" | "place-items" | "place-self"
            | "width" | "height" | "min-width" | "min-height" | "max-width" | "max-height"
            | "aspect-ratio" | "box-sizing" | "overflow" | "overflow-x" | "overflow-y"
            | "position" | "top" | "right" | "bottom" | "left" | "inset" | "z-index"
            | "object-fit" | "object-position"
            // Spacing.
            | "gap" | "row-gap" | "column-gap" | "padding" | "padding-top" | "padding-right"
            | "padding-bottom" | "padding-left" | "padding-block" | "padding-inline" | "margin"
            | "margin-top" | "margin-right" | "margin-bottom" | "margin-left" | "margin-block"
            | "margin-inline"
            // Text.
            | "font-size" | "font-weight" | "font-style" | "line-height" | "letter-spacing"
            | "text-align" | "text-decoration" | "text-decoration-line" | "text-overflow"
            | "white-space" | "word-break" | "overflow-wrap" | "line-clamp"
            // Colour.
            | "color" | "background" | "background-color" | "opacity"
            // Border.
            | "border" | "border-top" | "border-right" | "border-bottom" | "border-left"
            | "border-color" | "border-top-color" | "border-right-color" | "border-bottom-color"
            | "border-left-color" | "border-style" | "border-top-style" | "border-right-style"
            | "border-bottom-style" | "border-left-style" | "border-width" | "border-top-width"
            | "border-right-width" | "border-bottom-width" | "border-left-width"
            // Corners.
            | "border-radius" | "border-top-left-radius" | "border-top-right-radius"
            | "border-bottom-left-radius" | "border-bottom-right-radius"
    );
    if known {
        Ok(())
    } else {
        Err(format!(
            "property `{}` is not available in templates",
            super::short(name)
        ))
    }
}

/// The first `var()` whose name the host gave no value. A fallback does not
/// excuse one: it would hide a typo or a variable the host dropped.
pub(super) fn unknown_variable<'a>(
    values: &'a [ComponentValue],
    allow: &AllowList,
) -> Option<(Span, &'a str)> {
    values.iter().find_map(|value| match value {
        ComponentValue::Function { name, args, span } if name.eq_ignore_ascii_case("var") => {
            match trim_ws(args).first().and_then(ComponentValue::as_ident) {
                Some(name) if !allow.variables.contains_key(name) => Some((*span, name)),
                _ => unknown_variable(args, allow),
            }
        }
        ComponentValue::Function { args, .. } => unknown_variable(args, allow),
        ComponentValue::SimpleBlock { values, .. } => unknown_variable(values, allow),
        ComponentValue::Token(_) => None,
    })
}

/// Check a value as the author wrote it.
pub(super) fn written(values: &[ComponentValue]) -> Result<(), (Span, String)> {
    functions(values, &|name| {
        name.eq_ignore_ascii_case("var") || is_color_function(name)
    })
}

/// Check a host's value for a variable.
pub(super) fn host_value(values: &[ComponentValue]) -> Result<(), String> {
    functions(values, &|name| {
        name.eq_ignore_ascii_case("theme") || is_color_function(name)
    })
    .map_err(|(_, reason)| reason)?;
    mixes(values)
}

fn is_color_function(name: &str) -> bool {
    COLOR_FUNCTIONS
        .iter()
        .any(|known| name.eq_ignore_ascii_case(known))
}

/// Refuse every function `allowed` does not take, and every URL.
fn functions(
    values: &[ComponentValue],
    allowed: &dyn Fn(&str) -> bool,
) -> Result<(), (Span, String)> {
    for value in values {
        match value {
            ComponentValue::Function { name, args, span } => {
                if !allowed(name) {
                    let message = if name.eq_ignore_ascii_case("url") {
                        "styles cannot load anything".to_owned()
                    } else {
                        format!("`{}()` is not available here", super::short(name))
                    };
                    return Err((*span, message));
                }
                functions(args, allowed)?;
            }
            ComponentValue::SimpleBlock { span, .. } => {
                return Err((*span, "brackets are not available in values".to_owned()));
            }
            ComponentValue::Token(token) => {
                if matches!(token.token, Token::Url(_)) {
                    return Err((token.span, "styles cannot load anything".to_owned()));
                }
            }
        }
    }
    Ok(())
}

/// Largest length or bare number a value may hold.
const MAX_NUMBER: f64 = 10_000.0;

/// Largest percentage. Nested ones multiply, and one infinite box fails the
/// layout of the whole document: at this size
/// [`HARD_TAG_DEPTH`](crate::limits::HARD_TAG_DEPTH) of them still give a
/// finite one, padding and negative margins on top.
const MAX_PERCENTAGE: f64 = 200.0;

/// The number `value` holds and the largest it may be.
fn number_of(value: &ComponentValue) -> Option<(f64, f64)> {
    match value.as_token()? {
        Token::Number { value, .. } | Token::Dimension { value, .. } => Some((*value, MAX_NUMBER)),
        Token::Percentage(value) => Some((*value, MAX_PERCENTAGE)),
        _ => None,
    }
}

fn numbers(values: &[ComponentValue]) -> Result<(), String> {
    for value in values {
        if let ComponentValue::Function { args, .. } = value {
            numbers(args)?;
        }
        if let Some((number, most)) = number_of(value)
            && (number.is_nan() || number.abs() > most)
        {
            let unit = if most == MAX_PERCENTAGE { "%" } else { "" };
            return Err(format!(
                "the value is out of range; {most}{unit} is the most"
            ));
        }
    }
    Ok(())
}

/// Check a value with its variables replaced: keywords some properties take
/// and templates do not, sizes out of any range, and mixes the engine would
/// keep for good.
pub(super) fn expanded(property: &str, values: &[ComponentValue]) -> Result<(), String> {
    numbers(values)?;
    // The runtime refuses a node whose text has no size.
    if property == "font-size"
        && values
            .iter()
            .filter_map(number_of)
            .any(|(size, _)| size <= 0.0)
    {
        return Err("`font-size` must be more than 0".to_owned());
    }
    let refused: &[&str] = match property {
        "position" => &["fixed", "sticky"],
        "display" => &["grid", "inline-grid"],
        "overflow" | "overflow-x" | "overflow-y" => &["auto", "scroll", "overlay"],
        _ => &[],
    };
    for word in values.iter().filter_map(ComponentValue::as_ident) {
        if refused.iter().any(|known| word.eq_ignore_ascii_case(known)) {
            return Err(format!(
                "`{property}: {}` is not available in templates",
                word.to_ascii_lowercase()
            ));
        }
    }
    mixes(values)
}

/// A `color-mix()` of a theme colour follows the theme only as a mix of two
/// theme colours whose shares add up to the whole, or of one with
/// `transparent`. The engine turns any other into a `light-dark()` pair,
/// which is never freed.
fn mixes(values: &[ComponentValue]) -> Result<(), String> {
    for value in values {
        let ComponentValue::Function { name, args, .. } = value else {
            continue;
        };
        if !name.eq_ignore_ascii_case("color-mix") {
            continue;
        }
        let groups = split_comma_groups(args);
        let operands = groups.get(1..).unwrap_or_default();
        if !operands.iter().any(|operand| names_theme(operand)) {
            continue;
        }
        let shares = operands
            .iter()
            .filter(|operand| {
                operand
                    .iter()
                    .any(|value| matches!(value.as_token(), Some(Token::Percentage(_))))
            })
            .count();
        let roles = operands.iter().filter(|operand| is_theme(operand)).count();
        let clear = operands
            .iter()
            .filter(|operand| {
                operand
                    .iter()
                    .filter_map(ComponentValue::as_ident)
                    .any(|word| word.eq_ignore_ascii_case("transparent"))
            })
            .count();
        let follows = (roles == 2 && shares < 2) || (roles == 1 && clear == 1);
        if operands.len() != 2 || !follows {
            return Err(
                "a theme colour can only be mixed with `transparent`, or with another theme \
                 colour using one percentage"
                    .to_owned(),
            );
        }
    }
    Ok(())
}

/// Whether an operand is a theme colour itself, give or take its share.
fn is_theme(operand: &[ComponentValue]) -> bool {
    split_whitespace_items(operand).iter().any(|item| {
        matches!(item, [value] if match value {
            ComponentValue::Function { name, .. } => name.eq_ignore_ascii_case("theme"),
            other => names_role(other),
        })
    })
}

/// Whether anything inside depends on the theme.
fn names_theme(values: &[ComponentValue]) -> bool {
    values.iter().any(|value| match value {
        ComponentValue::Function { name, args, .. } => {
            name.eq_ignore_ascii_case("theme") || names_theme(args)
        }
        other => names_role(other),
    })
}

/// The engine also reads bare role names (`accent`) as theme colours.
fn names_role(value: &ComponentValue) -> bool {
    value.as_ident().is_some_and(|word| {
        SemanticColorRole::from_token_name(&word.to_ascii_lowercase()).is_some()
    })
}
