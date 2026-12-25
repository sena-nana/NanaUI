//! What a template's declarations may say.
//!
//! Three reasons decide the lists here. A template may only affect its own
//! box: nothing fixed to the window, nothing that loads or animates. It
//! must go away when unloaded: the engine keeps `calc()` lengths and
//! `light-dark()` colour pairs for the life of the process, so whatever
//! would make one is refused before the engine sees it. And it must not be
//! able to stop the host's frames: one infinite box fails a whole layout,
//! and some combinations take twice as long with every level of nesting.

use nana_ui_core::SemanticColorRole;
use nana_ui_css::syntax::Token;
use nana_ui_css::syntax::parser::{split_comma_groups, split_whitespace_items, trim_ws};
use nana_ui_css::{ComponentValue, Declaration, Span};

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

/// The first bare name of a theme colour (`accent`). The engine knows them
/// all; a template only knows the variables its host gives it.
pub(super) fn role_name(values: &[ComponentValue]) -> Option<(Span, &str)> {
    values.iter().find_map(|value| match value {
        // The name of a variable is checked as one.
        ComponentValue::Function { name, args, .. } if name.eq_ignore_ascii_case("var") => {
            role_name(trim_ws(args).get(1..)?)
        }
        // Refused as a whole.
        ComponentValue::Function { name, .. } if name.eq_ignore_ascii_case("theme") => None,
        ComponentValue::Function { args, .. } => role_name(args),
        ComponentValue::SimpleBlock { values, .. } => role_name(values),
        ComponentValue::Token(token) => {
            names_role(value).then_some((token.span, value.as_ident()?))
        }
    })
}

/// What the numbers of a property may be: from, up to.
#[derive(Clone, Copy)]
struct Range {
    /// Bare numbers.
    number: (f64, f64),
    /// Pixels.
    px: (f64, f64),
    /// Sizes of the element's or the root's text (`em`, `rem`).
    em: (f64, f64),
    percent: (f64, f64),
}

const NONE: (f64, f64) = (0.0, 0.0);

/// The ranges of `property`.
///
/// Percentages of the parent stop at the parent, so nesting them cannot
/// multiply. A size of text is never relative to the text around it for the
/// same reason. Boxes that take a share of their parent in spacing or as a
/// minimum are what makes layout measure a level twice, so those are given
/// in lengths. Negative values would reach out of the element's place.
fn range(property: &str) -> Range {
    let length = Range {
        number: (0.0, 1_000.0),
        px: (0.0, 2_000.0),
        em: (0.0, 20.0),
        percent: (0.0, 100.0),
    };
    if property.starts_with("margin")
        || property.starts_with("padding")
        || property.starts_with("min-")
        || property.ends_with("gap")
    {
        return Range {
            percent: NONE,
            ..length
        };
    }
    match property {
        "font-size" => Range {
            number: NONE,
            px: (1.0, 200.0),
            em: (0.1, 12.5),
            percent: NONE,
        },
        "letter-spacing" => Range {
            number: NONE,
            px: (-20.0, 100.0),
            em: (-1.0, 5.0),
            percent: NONE,
        },
        "line-height" => Range {
            number: (0.0, 10.0),
            ..length
        },
        "z-index" => Range {
            number: (0.0, 10.0),
            ..length
        },
        "order" => Range {
            number: (-1_000.0, 1_000.0),
            ..length
        },
        "aspect-ratio" => Range {
            number: (0.0, 10_000.0),
            ..length
        },
        _ => length,
    }
}

/// Numbers inside a colour: hues turn either way.
const COLOR: Range = Range {
    number: (-1_000.0, 1_000.0),
    px: NONE,
    em: NONE,
    percent: (0.0, 100.0),
};

fn numbers(values: &[ComponentValue], range: &Range) -> Result<(), String> {
    for value in values {
        if let ComponentValue::Function { name, args, .. } = value {
            // `theme()` takes names; everything else left is a colour.
            if !name.eq_ignore_ascii_case("theme") {
                numbers(args, &COLOR)?;
            }
        }
        let (number, (least, most), unit) = match value.as_token() {
            Some(Token::Number { value, .. }) => (*value, range.number, ""),
            Some(Token::Percentage(value)) => (*value, range.percent, "%"),
            Some(Token::Dimension { value, unit, .. }) => {
                match unit.to_ascii_lowercase().as_str() {
                    "px" => (*value, range.px, "px"),
                    "em" => (*value, range.em, "em"),
                    "rem" => (*value, range.em, "rem"),
                    // An angle: only colours take one.
                    "deg" => (*value, COLOR.number, "deg"),
                    other => {
                        return Err(format!(
                            "the unit `{}` is not available in templates; use `px`, `em`, `rem` or `%`",
                            super::short(other)
                        ));
                    }
                }
            }
            _ => continue,
        };
        // Zero is the same in every unit, also where one is not available.
        if number == 0.0 && least <= 0.0 && range.px.0 <= 0.0 {
            continue;
        }
        if (least, most) == NONE {
            let what = if unit.is_empty() {
                "a bare number"
            } else {
                unit
            };
            return Err(format!("{what} is not available here"));
        }
        // Not a number is in no range.
        if !(least..=most).contains(&number) {
            return Err(format!(
                "the value is out of range: from {least}{unit} to {most}{unit}"
            ));
        }
    }
    Ok(())
}

/// Boxes ten times as wide as high, or the other way round, at most.
fn ratio(values: &[ComponentValue]) -> Result<(), String> {
    let mut numbers = values.iter().filter_map(|value| match value.as_token() {
        Some(Token::Number { value, .. }) => Some(*value),
        _ => None,
    });
    let Some(width) = numbers.next() else {
        return Ok(());
    };
    let ratio = width / numbers.next().unwrap_or(1.0);
    if (0.1..=10.0).contains(&ratio) {
        Ok(())
    } else {
        Err("`aspect-ratio` goes from 1 / 10 to 10 / 1".to_owned())
    }
}

/// Check a value with its variables replaced: keywords some properties take
/// and templates do not, sizes out of any range, and mixes the engine would
/// keep for good.
pub(super) fn expanded(property: &str, values: &[ComponentValue]) -> Result<(), String> {
    numbers(values, &range(property))?;
    if property == "aspect-ratio" {
        ratio(values)?;
    }
    let is_em = |value: &ComponentValue| matches!(value.as_token(), Some(Token::Dimension { unit, .. }) if unit.eq_ignore_ascii_case("em"));
    if property == "font-size" && values.iter().any(is_em) {
        return Err("`em` multiplies with every level here; use `rem`".to_owned());
    }
    let refused: &[&str] = match property {
        "position" => &["fixed", "sticky"],
        // Boxes sized as pieces of a line are measured twice per level.
        "display" => &[
            "grid",
            "inline-grid",
            "inline",
            "inline-block",
            "inline-flex",
            "contents",
        ],
        "overflow" | "overflow-x" | "overflow-y" => &["auto", "scroll", "overlay"],
        // Aligning by text lines lays every item out once more per level.
        "align-items" | "align-self" | "align-content" | "place-items" | "place-self"
        | "place-content" => &["baseline"],
        // `larger` grows with every level.
        "font-size" => &["larger", "smaller"],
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

/// Whether a declaration can apply to `<Text>` inside a line of text. Such
/// a piece is sized by the line: the runtime refuses the whole frame when
/// one asks for a share of a height or leaves the line.
pub(super) fn fits_inline(declaration: &Declaration) -> bool {
    let name = declaration.name.as_str();
    [
        "font-",
        "text-decoration",
        "border",
        "background",
        "padding",
        "margin",
    ]
    .iter()
    .any(|known| name.starts_with(known))
        || matches!(
            name,
            "color"
                | "opacity"
                | "line-height"
                | "letter-spacing"
                | "white-space"
                | "word-break"
                | "overflow-wrap"
        )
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
