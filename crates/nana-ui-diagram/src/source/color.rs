//! CSS colours authors write in `style` and `classDef`.

/// Straight-alpha sRGB in `0..=1`, or `None` for anything unreadable.
pub fn parse(value: &str) -> Option<[f32; 4]> {
    let value = value.trim().trim_end_matches(";").trim();
    let lower = value.to_ascii_lowercase();
    if let Some(hex) = lower.strip_prefix('#') {
        return parse_hex(hex);
    }
    if let Some(args) = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let parts: Vec<&str> = args
            .split([',', ' ', '/'])
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() < 3 {
            return None;
        }
        let channel = |p: &str| -> Option<f32> {
            if let Some(pct) = p.strip_suffix('%') {
                pct.parse::<f32>().ok().map(|v| v / 100.0)
            } else {
                p.parse::<f32>().ok().map(|v| v / 255.0)
            }
        };
        let alpha = match parts.get(3) {
            Some(p) => match p.strip_suffix('%') {
                Some(pct) => pct.parse::<f32>().ok()? / 100.0,
                None => p.parse::<f32>().ok()?,
            },
            None => 1.0,
        };
        let c = [
            channel(parts[0])?,
            channel(parts[1])?,
            channel(parts[2])?,
            alpha,
        ];
        return c
            .iter()
            .all(|v| v.is_finite())
            .then(|| c.map(|v| v.clamp(0.0, 1.0)));
    }
    if let Some(args) = lower
        .strip_prefix("hsla(")
        .or_else(|| lower.strip_prefix("hsl("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return hsl(args);
    }
    named(&lower)
}

/// `hsl()` arguments: hue in degrees, saturation and lightness in percent,
/// each clamped to its range, and an optional alpha.
fn hsl(args: &str) -> Option<[f32; 4]> {
    let parts: Vec<&str> = args
        .split([',', ' ', '/'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() < 3 {
        return None;
    }
    let num = |p: &str| {
        p.trim_end_matches(['%'])
            .trim_end_matches("deg")
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
    };
    let h = num(parts[0])?.rem_euclid(360.0) / 360.0;
    let s = (num(parts[1])? / 100.0).clamp(0.0, 1.0);
    let l = (num(parts[2])? / 100.0).clamp(0.0, 1.0);
    let a = match parts.get(3) {
        Some(p) if p.ends_with('%') => num(p)? / 100.0,
        Some(p) => num(p)?,
        None => 1.0,
    }
    .clamp(0.0, 1.0);
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let channel = |t: f32| {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    Some([
        channel(h + 1.0 / 3.0),
        channel(h),
        channel(h - 1.0 / 3.0),
        a,
    ])
}

fn parse_hex(hex: &str) -> Option<[f32; 4]> {
    let digit = |c: u8| -> Option<f32> { (c as char).to_digit(16).map(|d| d as f32) };
    let b = hex.as_bytes();
    match b.len() {
        3 | 4 => {
            let mut out = [1.0; 4];
            for (i, &c) in b.iter().enumerate() {
                out[i] = digit(c)? * 17.0 / 255.0;
            }
            Some(out)
        }
        6 | 8 => {
            let mut out = [1.0; 4];
            for i in 0..b.len() / 2 {
                out[i] = (digit(b[2 * i])? * 16.0 + digit(b[2 * i + 1])?) / 255.0;
            }
            Some(out)
        }
        _ => None,
    }
}

fn named(name: &str) -> Option<[f32; 4]> {
    let rgb =
        |r: u8, g: u8, b: u8| Some([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]);
    match name {
        "transparent" | "none" => Some([0.0; 4]),
        "black" => rgb(0, 0, 0),
        "white" => rgb(255, 255, 255),
        "red" => rgb(255, 0, 0),
        "green" => rgb(0, 128, 0),
        "lime" => rgb(0, 255, 0),
        "blue" => rgb(0, 0, 255),
        "yellow" => rgb(255, 255, 0),
        "orange" => rgb(255, 165, 0),
        "purple" => rgb(128, 0, 128),
        "pink" => rgb(255, 192, 203),
        "gray" | "grey" => rgb(128, 128, 128),
        "lightgray" | "lightgrey" => rgb(211, 211, 211),
        "darkgray" | "darkgrey" => rgb(169, 169, 169),
        "silver" => rgb(192, 192, 192),
        "brown" => rgb(165, 42, 42),
        "cyan" | "aqua" => rgb(0, 255, 255),
        "magenta" | "fuchsia" => rgb(255, 0, 255),
        "navy" => rgb(0, 0, 128),
        "teal" => rgb(0, 128, 128),
        "olive" => rgb(128, 128, 0),
        "maroon" => rgb(128, 0, 0),
        "gold" => rgb(255, 215, 0),
        "coral" => rgb(255, 127, 80),
        "salmon" => rgb(250, 128, 114),
        "violet" => rgb(238, 130, 238),
        "indigo" => rgb(75, 0, 130),
        "lightblue" => rgb(173, 216, 230),
        "lightgreen" => rgb(144, 238, 144),
        "darkgreen" => rgb(0, 100, 0),
        "darkblue" => rgb(0, 0, 139),
        "darkred" => rgb(139, 0, 0),
        "skyblue" => rgb(135, 206, 235),
        "steelblue" => rgb(70, 130, 180),
        "tomato" => rgb(255, 99, 71),
        "khaki" => rgb(240, 230, 140),
        "beige" => rgb(245, 245, 220),
        "ivory" => rgb(255, 255, 240),
        "lavender" => rgb(230, 230, 250),
        "crimson" => rgb(220, 20, 60),
        "turquoise" => rgb(64, 224, 208),
        "chocolate" => rgb(210, 105, 30),
        "tan" => rgb(210, 180, 140),
        _ => None,
    }
}

/// Relative luminance, for picking a readable text colour on an author fill.
pub fn luminance(c: [f32; 4]) -> f32 {
    let lin = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_hex_functional_and_named_colours() {
        assert_eq!(parse("#fff"), Some([1.0; 4]));
        assert_eq!(
            parse("#ff000080").map(|c| (c[3] * 255.0).round()),
            Some(128.0)
        );
        assert_eq!(parse("rgb(255, 0, 0)"), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(parse("rgba(0,0,255,0.5)"), Some([0.0, 0.0, 1.0, 0.5]));
        assert_eq!(parse("Red"), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(parse("#ggg"), None);
    }

    #[test]
    fn hsl_colours_convert() {
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
        assert!(near(
            parse("hsl(0, 100%, 50%)").unwrap(),
            [1.0, 0.0, 0.0, 1.0]
        ));
        assert!(near(
            parse("HSLA(120deg 100% 25% / 50%);").unwrap(),
            [0.0, 0.5, 0.0, 0.5]
        ));
        // Out-of-range arguments clamp; the hue wraps.
        assert!(near(
            parse("hsl(400, 200%, -5%)").unwrap(),
            [0.0, 0.0, 0.0, 1.0]
        ));
        assert_eq!(parse("hsl(0, 100%)"), None);
        assert_eq!(parse("hsl(red, 1%, 1%)"), None);
    }
}
