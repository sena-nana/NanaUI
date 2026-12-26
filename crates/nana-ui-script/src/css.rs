//! The values of `:style`, told apart. Which property takes which is in the
//! code `nana-ui-script-build` generates; there is no CSS engine here.

use nana_ui_core::{LengthSpec, PaintColor, SizedTransform, ViewportAxis};

use nana_ui_script_engine::Value;

/// One value of a `:style`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Css {
    Number(f32),
    Length {
        /// Before the unit; 0 for `calc()`.
        number: f32,
        unit: &'static str,
        spec: LengthSpec,
    },
    Color(PaintColor),
    Transform(SizedTransform),
    /// None of these: a word, or several values.
    Other,
}

impl Css {
    pub(crate) fn read(value: &Value) -> Self {
        match value {
            Value::Number(number) => Self::Number(*number as f32),
            Value::Text(text) => {
                let text = text.trim();
                number(text)
                    .or_else(|| calc(text))
                    .or_else(|| color(text).map(Self::Color))
                    .or_else(|| transform(text).map(Self::Transform))
                    .unwrap_or(Self::Other)
            }
            _ => Self::Other,
        }
    }

    /// `:style="{ width: 12 }"`: pixels, where a plain number means nothing.
    pub(crate) fn in_px(self) -> Option<Self> {
        match self {
            Self::Number(number) => Some(Self::Length {
                number,
                unit: "px",
                spec: LengthSpec::Px(number),
            }),
            _ => None,
        }
    }
}

/// `12.5px` in its number and what follows.
fn split(text: &str) -> Option<(f32, &str)> {
    let end = text
        .find(|c: char| !c.is_ascii_digit() && !matches!(c, '.' | '-' | '+'))
        .unwrap_or(text.len());
    // `1e-7px` is what JS makes of a very small number.
    let exponent = text[end..].strip_prefix('e').map_or(0, |rest| {
        let sign = usize::from(rest.starts_with(['-', '+']));
        let digits = rest[sign..].bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 { 0 } else { 1 + sign + digits }
    });
    let (number, unit) = text.split_at(end + exponent);
    let number: f32 = number.parse().ok()?;
    number.is_finite().then_some((number, unit))
}

fn number(text: &str) -> Option<Css> {
    let (number, unit) = split(text)?;
    let viewport = |axis| LengthSpec::Viewport {
        axis,
        value: number,
    };
    let (unit, spec) = match unit {
        "" => return Some(Css::Number(number)),
        "px" => ("px", LengthSpec::Px(number)),
        "%" => ("%", LengthSpec::Percent(number)),
        "em" => ("em", LengthSpec::Em(number)),
        "rem" => ("rem", LengthSpec::Rem(number)),
        "vw" => ("vw", viewport(ViewportAxis::Width)),
        "vh" => ("vh", viewport(ViewportAxis::Height)),
        "vmin" => ("vmin", viewport(ViewportAxis::Min)),
        "vmax" => ("vmax", viewport(ViewportAxis::Max)),
        _ => return None,
    };
    Some(Css::Length { number, unit, spec })
}

/// `calc(100% - 24px)`: one share and one offset.
fn calc(text: &str) -> Option<Css> {
    let inner = text.strip_prefix("calc(")?.strip_suffix(')')?;
    let mut parts = inner.split_whitespace();
    let (first, sign, second) = (parts.next()?, parts.next()?, parts.next()?);
    let sign = match sign {
        "+" => 1.0,
        "-" => -1.0,
        _ => return None,
    };
    let (first, second) = (split(first)?, split(second)?);
    let (percent, offset) = match (first, second) {
        ((percent, "%"), (px, "px")) => (percent, px * sign),
        ((px, "px"), (percent, "%")) => (percent * sign, px),
        _ => return None,
    };
    parts.next().is_none().then(|| Css::Length {
        number: 0.0,
        unit: "calc",
        spec: LengthSpec::percent_offset(percent, offset),
    })
}

/// The arguments of `name(…)`, by commas, spaces or `/`.
fn arguments(text: &str) -> Vec<&str> {
    let parts = text.split([',', ' ', '/']);
    parts.filter(|part| !part.is_empty()).collect()
}

fn color(text: &str) -> Option<PaintColor> {
    if let Some(hex) = text.strip_prefix('#') {
        return hex_color(hex);
    }
    let (name, inner) = text.strip_suffix(')')?.split_once('(')?;
    let parts = arguments(inner);
    let ([a, b, c], alpha) = match parts[..] {
        [a, b, c] => ([a, b, c], 1.0),
        [a, b, c, alpha] => ([a, b, c], share(alpha, 1.0)?),
        _ => return None,
    };
    let alpha = alpha.clamp(0.0, 1.0);
    let [r, g, b] = match name {
        "rgb" | "rgba" => {
            let part = |text| Some((share(text, 255.0)? / 255.0).clamp(0.0, 1.0));
            [part(a)?, part(b)?, part(c)?]
        }
        "hsl" | "hsla" => {
            let hue = a.strip_suffix("deg").unwrap_or(a).parse::<f32>().ok()?;
            let part = |text: &str| {
                let percent = text.strip_suffix('%').unwrap_or(text);
                Some((percent.parse::<f32>().ok()? / 100.0).clamp(0.0, 1.0))
            };
            hsl(hue, part(b)?, part(c)?)
        }
        _ => return None,
    };
    let rgba = [r, g, b, alpha];
    let finite = rgba.iter().all(|part| part.is_finite());
    finite.then_some(PaintColor::Srgb { rgba })
}

/// A number, or a percentage of `whole`.
fn share(text: &str, whole: f32) -> Option<f32> {
    match split(text)? {
        (number, "") => Some(number),
        (percent, "%") => Some(percent / 100.0 * whole),
        _ => None,
    }
}

fn hex_color(hex: &str) -> Option<PaintColor> {
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let wide = match hex.len() {
        3 | 4 => 1,
        6 | 8 => 2,
        _ => return None,
    };
    let mut rgba = [1.0; 4];
    for (part, at) in rgba.iter_mut().zip((0..hex.len()).step_by(wide)) {
        let value = u8::from_str_radix(&hex[at..at + wide], 16).ok()?;
        *part = f32::from(value) / if wide == 1 { 15.0 } else { 255.0 };
    }
    Some(PaintColor::Srgb { rgba })
}

fn hsl(hue: f32, saturation: f32, lightness: f32) -> [f32; 3] {
    let reach = saturation * lightness.min(1.0 - lightness);
    [0.0, 8.0, 4.0].map(|turn| {
        let at = (turn + hue / 30.0).rem_euclid(12.0);
        lightness - reach * (at - 3.0).min(9.0 - at).clamp(-1.0, 1.0)
    })
}

/// `translate(12px, 50%) rotate(45deg) scale(1.2)`, in CSS order.
fn transform(text: &str) -> Option<SizedTransform> {
    let mut rest = text;
    let mut made: Option<SizedTransform> = None;
    while !rest.is_empty() {
        let (name, after) = rest.split_once('(')?;
        let (inner, after) = after.split_once(')')?;
        let one = function(name.trim(), &arguments(inner))?;
        made = Some(made.map_or(one, |before| before.then(one)));
        rest = after.trim_start();
    }
    made
}

fn function(name: &str, arguments: &[&str]) -> Option<SizedTransform> {
    let matrix = |a, b, c, d, e, f| SizedTransform {
        px: nana_ui_core::PaintTransform { a, b, c, d, e, f },
        ..SizedTransform::translate_percent(0.0, 0.0)
    };
    let shift = |x: &str, y: &str| {
        let (x, y) = (split(x)?, split(y)?);
        let known = |(number, unit): (f32, &str)| match unit {
            "px" => Some((number, 0.0)),
            "%" => Some((0.0, number)),
            "" if number == 0.0 => Some((0.0, 0.0)),
            _ => None,
        };
        let ((x, across), (y, down)) = (known(x)?, known(y)?);
        let mut made = SizedTransform::translate_percent(across, down);
        (made.px.e, made.px.f) = (x, y);
        Some(made)
    };
    let plain = |text: &str| share(text, 1.0);
    let radians = |text: &str| {
        let (number, unit) = split(text)?;
        match unit {
            "deg" => Some(number.to_radians()),
            "rad" => Some(number),
            "turn" => Some(number * std::f32::consts::TAU),
            "" if number == 0.0 => Some(0.0),
            _ => None,
        }
    };
    Some(match (name, arguments) {
        ("translate", [x]) | ("translateX", [x]) => shift(x, "0")?,
        ("translate", [x, y]) => shift(x, y)?,
        ("translateY", [y]) => shift("0", y)?,
        ("scale", [both]) => matrix(plain(both)?, 0.0, 0.0, plain(both)?, 0.0, 0.0),
        ("scale", [x, y]) => matrix(plain(x)?, 0.0, 0.0, plain(y)?, 0.0, 0.0),
        ("scaleX", [x]) => matrix(plain(x)?, 0.0, 0.0, 1.0, 0.0, 0.0),
        ("scaleY", [y]) => matrix(1.0, 0.0, 0.0, plain(y)?, 0.0, 0.0),
        ("rotate", [angle]) => {
            let (sin, cos) = radians(angle)?.sin_cos();
            matrix(cos, sin, -sin, cos, 0.0, 0.0)
        }
        ("skewX", [angle]) => matrix(1.0, 0.0, radians(angle)?.tan(), 1.0, 0.0, 0.0),
        ("skewY", [angle]) => matrix(1.0, radians(angle)?.tan(), 0.0, 1.0, 0.0, 0.0),
        _ => return None,
    })
}

/// Against the engine that reads the same text in a stylesheet.
#[cfg(all(test, feature = "dev"))]
mod tests {
    use nana_ui_core::LayoutStyle;
    use nana_ui_view_codegen::declaration_patch;

    use super::*;

    fn engine(name: &str, text: &str) -> LayoutStyle {
        let mut layout = LayoutStyle::default();
        declaration_patch(name, text).unwrap().apply(&mut layout);
        layout
    }

    fn read(text: &str) -> Css {
        Css::read(&Value::from(text))
    }

    #[test]
    fn values_read_as_the_css_engine_reads_them() {
        for text in [
            "12px",
            "-3.5px",
            "50%",
            "2em",
            "1.5rem",
            "10vw",
            "10vh",
            "3vmin",
            "3vmax",
            "1e-7px",
            "calc(100% - 24.5px)",
            "calc(8px + 50%)",
            "calc(8px - 50%)",
        ] {
            let Css::Length { spec, .. } = read(text) else {
                panic!("{text}");
            };
            assert_eq!(Some(spec), engine("margin", text).margin, "{text}");
        }
        for text in [
            "#abc",
            "#abcd",
            "#12345678",
            "#A1B2C3",
            "rgb(1, 2, 3)",
            "rgba(1, 2, 3, 0.5)",
            "rgb(10 20 30 / 50%)",
            "rgb(10% 20% 30%)",
            "hsl(200, 40%, 60%)",
            "hsla(-30deg 100% 25% / 0.25)",
            "hsl(300 0% 10%)",
        ] {
            let Css::Color(PaintColor::Srgb { rgba }) = read(text) else {
                panic!("{text}");
            };
            let Some(PaintColor::Srgb { rgba: wanted }) = engine("color", text).paint_colors.color
            else {
                panic!("{text}");
            };
            let near = rgba.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 1e-3);
            assert!(near, "{text}: {rgba:?} {wanted:?}");
        }
        for text in [
            "translate(4px)",
            "translate(4px, 50%)",
            "translateX(-50%) translateY(3px)",
            "rotate(30deg) translate(10px, 25%) scale(2, 3)",
            "rotate(0.25turn)",
            "rotate(1rad)",
            "scale(1.5)",
            "scaleX(2) scaleY(50%)",
            "skewX(10deg) skewY(5deg)",
        ] {
            let Css::Transform(made) = read(text) else {
                panic!("{text}");
            };
            let wanted = engine("transform", text).transforms;
            let px = wanted.transform.unwrap();
            let parts = |t: nana_ui_core::PaintTransform| [t.a, t.b, t.c, t.d, t.e, t.f];
            let near = parts(made.px).into_iter().zip(parts(px));
            assert!(
                near.into_iter().all(|(a, b)| (a - b).abs() < 1e-3),
                "{text}"
            );
            let relative = wanted.relative_translation.unwrap_or_default();
            let (a, b) = (made.relative, relative);
            let shares = [a.ew - b.ew, a.eh - b.eh, a.fw - b.fw, a.fh - b.fh];
            assert!(shares.iter().all(|by| by.abs() < 1e-3), "{text}");
        }
        for text in [
            "auto",
            "1px 2px",
            "",
            "12parsecs",
            "#ab",
            "rgb(1, 2)",
            "calc(1px)",
            "spin(3deg)",
        ] {
            assert_eq!(read(text), Css::Other, "{text}");
        }
    }
}
