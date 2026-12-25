//! Positions in the bundle as those of the files it was made from. The maps
//! are read when the first error comes.

use std::borrow::Cow;
use std::cell::OnceCell;

use crate::engine;
use crate::script::Bundle;

/// The names the engine runs the bundle's parts by.
pub(crate) const SCRIPTS: &str = "scripts.js";
pub(crate) const TEMPLATES: &str = "templates.js";

#[derive(Default)]
pub(crate) struct Origins {
    scripts: OnceCell<Option<Map>>,
    templates: OnceCell<Option<Map>>,
}

impl Origins {
    /// `message` with every `scripts.js:1:2` as its origin, or without a map
    /// counted as other tools do.
    pub fn name<'a>(&self, bundle: &Bundle, message: &'a str) -> Cow<'a, str> {
        let mut message = Cow::Borrowed(message);
        for (name, code, text, map) in [
            (SCRIPTS, &bundle.scripts, &bundle.scripts_map, &self.scripts),
            (
                TEMPLATES,
                &bundle.templates,
                &bundle.templates_map,
                &self.templates,
            ),
        ] {
            if !message.contains(name) {
                continue;
            }
            let map = map.get_or_init(|| (!text.is_empty()).then(|| Map::read(text)).flatten());
            message = Cow::Owned(rename(&message, name, |line, column| {
                let column = utf16(code.lines().nth(line)?, column)?;
                match map {
                    Some(map) => map.origin(line, column),
                    // As a tool reads it that has the map.
                    None => Some(format!("{name}:{}:{}", line + 1, column + 1)),
                }
            }));
        }
        message
    }
}

/// `message` with `name:line:column`, both from one, given to `origin` from
/// zero.
fn rename(message: &str, name: &str, origin: impl Fn(usize, usize) -> Option<String>) -> String {
    let number = |text: &str| {
        let end = text.find(|c: char| !c.is_ascii_digit());
        let digits = &text[..end.unwrap_or(text.len())];
        let from_one: usize = digits.parse().ok()?;
        Some((from_one.checked_sub(1)?, digits.len()))
    };
    let place = |text: &str| {
        let rest = text.strip_prefix(':')?;
        let (line, digits) = number(rest)?;
        let (column, more) = number(rest[digits..].strip_prefix(':')?)?;
        Some((origin(line, column)?, digits + more + 2))
    };
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(at) = rest.find(name) {
        let (before, found) = rest.split_at(at);
        out.push_str(before);
        rest = &found[name.len()..];
        match place(rest) {
            Some((origin, length)) => {
                out.push_str(&origin);
                rest = &rest[length..];
            }
            None => out.push_str(name),
        }
    }
    out + rest
}

/// The engine counts columns in bytes, a map in UTF-16 units.
fn utf16(line: &str, column: usize) -> Option<usize> {
    let before = line.get(..column)?;
    Some(before.encode_utf16().count())
}

struct Map {
    files: Vec<String>,
    /// By place in the code: its line and column, then file, line and column.
    places: Vec<([usize; 2], [usize; 3])>,
}

impl Map {
    /// Version 3 of <https://tc39.es/ecma426/>.
    fn read(text: &str) -> Option<Self> {
        let map = engine::json(text)?;
        let files = map.get("sources").items().iter();
        let mut places = Vec::new();
        let mut origin = [0_i64; 3];
        for (line, segments) in map.get("mappings").as_str()?.split(';').enumerate() {
            let mut column = 0;
            for segment in segments.split(',').filter(|segment| !segment.is_empty()) {
                let fields = vlq(segment)?;
                column += fields[0];
                // One without an origin ends the one before it.
                let [file, from, at] = if let [_, more @ ..] = &fields[..]
                    && more.len() >= 3
                {
                    for (sum, more) in origin.iter_mut().zip(more) {
                        *sum += more;
                    }
                    origin.map(|sum| usize::try_from(sum).unwrap_or(usize::MAX))
                } else {
                    [usize::MAX, 0, 0]
                };
                places.push(([line, usize::try_from(column).ok()?], [file, from, at]));
            }
        }
        Some(Self {
            files: files
                .map(|file| file.as_str().unwrap_or("?").into())
                .collect(),
            places,
        })
    }

    /// `file:line:column`, from one.
    fn origin(&self, line: usize, column: usize) -> Option<String> {
        let after = self
            .places
            .partition_point(|(place, _)| *place <= [line, column]);
        let ([mapped, _], [file, from, at]) = self.places.get(after.checked_sub(1)?)?;
        let file = self.files.get(*file)?;
        (*mapped == line).then(|| format!("{file}:{}:{}", from + 1, at + 1))
    }
}

/// Numbers in base 64, five bits a digit and the sign last.
fn vlq(segment: &str) -> Option<Vec<i64>> {
    const DIGITS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut numbers = Vec::with_capacity(5);
    let (mut number, mut shift) = (0_i64, 0);
    for digit in segment.chars() {
        let digit = DIGITS.find(digit)? as i64;
        number |= (digit & 31).checked_shl(shift)?;
        shift += 5;
        if digit & 32 == 0 {
            let value = number >> 1;
            numbers.push(if number & 1 == 1 { -value } else { value });
            (number, shift) = (0, 0);
        }
    }
    Some(numbers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_names_the_file_it_comes_from() {
        // `中x();\ny()`: `x` is from a.vue:1:1, `y` from b.ts:3:5.
        let map = r#"{"version":3,"sources":["a.vue","b.ts"],"mappings":"CAAA,G;ACEI"}"#;
        let bundle = Bundle {
            scripts: "中x(); z\ny()".into(),
            scripts_map: map.into(),
            ..Bundle::default()
        };
        let named = |text| Origins::default().name(&bundle, text).into_owned();
        assert_eq!(
            named("Error: no\n    at f (scripts.js:1:4)\n    at scripts.js:2:1"),
            "Error: no\n    at f (a.vue:1:1)\n    at b.ts:3:5"
        );
        let released = Bundle {
            scripts_map: "".into(),
            ..bundle.clone()
        };
        let place = Origins::default()
            .name(&released, "(scripts.js:1:5)")
            .into_owned();
        assert_eq!(place, "(scripts.js:1:3)");
        for same in [
            "scripts.js",
            "scripts.js:9:1",
            "scripts.js:0:0",
            "scripts.js:1:1",
            "vendor.js:1:4",
        ] {
            assert_eq!(named(same), same);
        }
    }
}
