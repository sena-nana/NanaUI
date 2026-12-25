//! Splits an expression into tokens.

use super::Binary;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Token {
    Name(String),
    Number(f64),
    Text(String),
    Operator(Binary),
    Not,
    Question,
    Colon,
    Dot,
    Comma,
    Open,
    Close,
    OpenSquare,
    CloseSquare,
}

/// A token and the byte it starts at.
pub(super) type Placed = (Token, usize);

/// Tokens of `source`, or the offset and reason the first bad one has.
pub(super) fn tokens(source: &str) -> Result<Vec<Placed>, (usize, String)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(first) = source[at..].chars().next() {
        let rest = &source[at..];
        if first.is_whitespace() {
            at += first.len_utf8();
            continue;
        }
        let (token, length) = if first.is_alphabetic() || matches!(first, '_' | '$') {
            let end = rest
                .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
                .unwrap_or(rest.len());
            (Token::Name(rest[..end].to_owned()), end)
        } else if first.is_ascii_digit() {
            number(rest).ok_or_else(|| (at, "malformed number".to_owned()))?
        } else if matches!(first, '"' | '\'') {
            text(rest, first).map_err(|(offset, reason)| (at + offset, reason.to_owned()))?
        } else {
            symbol(rest).ok_or_else(|| (at, unsupported(rest, first)))?
        };
        out.push((token, at));
        at += length;
    }
    Ok(out)
}

/// Decimal digits with an optional fraction and exponent.
fn number(rest: &str) -> Option<(Token, usize)> {
    let bytes = rest.as_bytes();
    let digits = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        at
    };
    let mut end = digits(0);
    if bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit) {
        end = digits(end + 1);
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let exponent = digits(end + 1 + sign);
        if exponent > end + 1 + sign {
            end = exponent;
        }
    }
    // `12px`, `0x1f` and `1.` are not numbers with something after them.
    if rest[end..].starts_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.')) {
        return None;
    }
    let value: f64 = rest[..end].parse().ok()?;
    value.is_finite().then_some((Token::Number(value), end))
}

fn text(rest: &str, quote: char) -> Result<(Token, usize), (usize, &'static str)> {
    let mut value = String::new();
    let mut chars = rest.char_indices().skip(1);
    while let Some((at, c)) = chars.next() {
        match c {
            _ if c == quote => return Ok((Token::Text(value), at + 1)),
            '\\' => match chars.next() {
                Some((_, 'n')) => value.push('\n'),
                Some((_, 't')) => value.push('\t'),
                Some((_, escaped @ ('\\' | '\'' | '"'))) => value.push(escaped),
                _ => return Err((at, "unknown escape in string")),
            },
            _ => value.push(c),
        }
    }
    Err((0, "string is not closed"))
}

fn symbol(rest: &str) -> Option<(Token, usize)> {
    // Longest first. `===` means what `==` means: no conversion either way.
    const SYMBOLS: &[(&str, Token)] = &[
        ("===", Token::Operator(Binary::Equal)),
        ("!==", Token::Operator(Binary::NotEqual)),
        ("==", Token::Operator(Binary::Equal)),
        ("!=", Token::Operator(Binary::NotEqual)),
        ("<=", Token::Operator(Binary::LessEqual)),
        (">=", Token::Operator(Binary::GreaterEqual)),
        ("&&", Token::Operator(Binary::And)),
        ("||", Token::Operator(Binary::Or)),
        ("<", Token::Operator(Binary::Less)),
        (">", Token::Operator(Binary::Greater)),
        ("+", Token::Operator(Binary::Add)),
        ("-", Token::Operator(Binary::Subtract)),
        ("*", Token::Operator(Binary::Multiply)),
        ("/", Token::Operator(Binary::Divide)),
        ("!", Token::Not),
        ("?", Token::Question),
        (":", Token::Colon),
        (".", Token::Dot),
        (",", Token::Comma),
        ("(", Token::Open),
        (")", Token::Close),
        ("[", Token::OpenSquare),
        ("]", Token::CloseSquare),
    ];
    // These start with a supported symbol but mean something expressions do
    // not have; read as two tokens they would give a misleading message.
    const REFUSED: &[&str] = &[
        "=>", "++", "--", "**", "?.", "??", "<<", ">>", "//", "/*", "...",
    ];
    if REFUSED.iter().any(|refused| rest.starts_with(refused)) {
        return None;
    }
    SYMBOLS
        .iter()
        .find(|(symbol, _)| rest.starts_with(symbol))
        .map(|(symbol, token)| (token.clone(), symbol.len()))
}

fn unsupported(rest: &str, first: char) -> String {
    match first {
        '=' if !rest.starts_with("=>") => {
            "assignment is not available in templates; compare with `==`".to_owned()
        }
        '=' => "functions are not available in templates".to_owned(),
        '`' => "template strings are not available; join text with `+`".to_owned(),
        '{' | '}' => "object literals are not available in templates".to_owned(),
        '?' if rest.starts_with("?.") => {
            "`?.` is not needed: reading a field of nothing gives nothing".to_owned()
        }
        '?' => "`??` is not available; use `||` or `? :`".to_owned(),
        _ => format!("{first:?} is not part of an expression here"),
    }
}
