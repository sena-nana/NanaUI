//! Which key a stroke names, and the text a stroke is saved as.
//!
//! A shortcut names a key, not the character it typed: Shift, Alt and the
//! keyboard layout change the character while the key stays the same one.

use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use nana_ui_input::KeyInput;

use super::{CapturedStroke, KeyModifiers, is_modifier_key};

/// Keys that type a symbol: the hardware position and what a US keyboard
/// types there without modifiers.
const SYMBOLS: [(&str, &str); 11] = [
    ("Minus", "-"),
    ("Equal", "="),
    ("BracketLeft", "["),
    ("BracketRight", "]"),
    ("Backslash", "\\"),
    ("Semicolon", ";"),
    ("Quote", "'"),
    ("Backquote", "`"),
    ("Comma", ","),
    ("Period", "."),
    ("Slash", "/"),
];

/// Symbols a US keyboard types with Shift, and the key each is on. `+` is not
/// one: it is the equals key with or without Shift.
const SHIFTED: [(&str, &str); 20] = [
    ("~", "`"),
    ("!", "1"),
    ("@", "2"),
    ("#", "3"),
    ("$", "4"),
    ("%", "5"),
    ("^", "6"),
    ("&", "7"),
    ("*", "8"),
    ("(", "9"),
    (")", "0"),
    ("_", "-"),
    ("{", "["),
    ("}", "]"),
    ("|", "\\"),
    (":", ";"),
    ("\"", "'"),
    ("<", ","),
    (">", "."),
    ("?", "/"),
];

/// Keys with a name of their own, as a key event gives it.
const NAMED: [&str; 27] = [
    "Escape",
    "Enter",
    "Tab",
    "Space",
    "Backspace",
    "Delete",
    "Insert",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "ArrowUp",
    "ArrowDown",
    "ArrowLeft",
    "ArrowRight",
    "ContextMenu",
    "PrintScreen",
    "Pause",
    "MediaPlayPause",
    "MediaStop",
    "MediaTrackNext",
    "MediaTrackPrevious",
    "AudioVolumeUp",
    "AudioVolumeDown",
    "AudioVolumeMute",
    "BrowserBack",
    "BrowserForward",
];

/// Other spellings of a key read as its own name.
const ALIASES: [(&str, &str); 17] = [
    ("+", "="),
    ("Plus", "="),
    ("NumpadAdd", "="),
    ("PgUp", "PageUp"),
    ("PgDn", "PageDown"),
    ("PgDown", "PageDown"),
    ("Menu", "ContextMenu"),
    ("PrtSc", "PrintScreen"),
    ("Esc", "Escape"),
    ("Up", "ArrowUp"),
    ("Down", "ArrowDown"),
    ("Left", "ArrowLeft"),
    ("Right", "ArrowRight"),
    ("Del", "Delete"),
    ("Ins", "Insert"),
    ("Return", "Enter"),
    ("Spacebar", "Space"),
];

/// The key `event` pressed, as far as possible the same whatever modifiers
/// are held and whatever the layout types there:
///
/// 1. The digit row is its digit, also where the layout needs Shift for it.
/// 2. A key that types a Latin letter is that letter, following the layout.
/// 3. Without Shift or Alt, an ASCII symbol is the key; `+` always is.
/// 4. What is left (a character a modifier made, a dead key, another script)
///    falls back to the hardware position, and to the event's own name where
///    the position types nothing.
///
/// `None` for a modifier alone and for a key the platform did not recognise.
pub(super) fn key_of(event: &KeyInput) -> Option<&str> {
    let (physical, logical) = (event.physical.0.as_ref(), event.logical.0.as_ref());
    if let Some(digit) = physical.strip_prefix("Digit") {
        return Some(digit);
    }
    let mut chars = logical.chars();
    let typed = chars.next().filter(|_| chars.next().is_none());
    let held = event.modifiers.shift || event.modifiers.alt;
    let settled = match typed {
        Some(typed) => typed == '+' || typed.is_ascii_alphabetic() || (typed.is_ascii() && !held),
        None => !unrecognised(logical),
    };
    let key = if settled {
        logical
    } else {
        physical_key(physical).unwrap_or(logical)
    };
    (!key.is_empty() && !unrecognised(key) && !names_modifier(key)).then_some(key)
}

fn physical_key(physical: &str) -> Option<&str> {
    physical
        .strip_prefix("Key")
        .filter(|letter| letter.len() == 1)
        .or_else(|| {
            SYMBOLS
                .iter()
                .find(|(name, _)| *name == physical)
                .map(|(_, key)| *key)
        })
        .or_else(|| (physical == "Space").then_some(physical))
}

fn unrecognised(key: &str) -> bool {
    matches!(key, "Dead" | "Process" | "Unidentified" | "Unknown")
}

fn names_modifier(key: &str) -> bool {
    is_modifier_key(key)
        || matches!(
            key,
            "Fn" | "FnLock" | "CapsLock" | "NumLock" | "ScrollLock" | "Symbol" | "SymbolLock"
        )
}

/// One stroke per press, however it is written. The equals key is one key
/// with and without Shift and on the number pad, so `Ctrl+=`, `Ctrl++` and
/// `Ctrl+Shift+=` are the same; a symbol typed with Shift is the key it is on.
pub(super) fn canonical(key: &str, mut modifiers: KeyModifiers) -> (Arc<str>, KeyModifiers) {
    let mut key = normalize(key);
    if modifiers.shift
        && let Some((_, unshifted)) = SHIFTED.iter().find(|(symbol, _)| **symbol == *key)
    {
        key = Arc::from(*unshifted);
    }
    modifiers.shift &= *key != *"=";
    (key, modifiers)
}

/// One spelling per key, whatever case and length it is written in: single
/// characters in lower case, named keys as a key event names them.
fn normalize(value: &str) -> Arc<str> {
    if value == " " {
        return Arc::from("Space");
    }
    let value = value.trim();
    if let Some((_, name)) = ALIASES
        .iter()
        .chain(&SYMBOLS)
        .find(|(alias, _)| alias.eq_ignore_ascii_case(value))
    {
        return Arc::from(*name);
    }
    if value.chars().count() == 1 {
        return Arc::from(value.to_lowercase());
    }
    if let Some(name) = NAMED.iter().find(|name| name.eq_ignore_ascii_case(value)) {
        return Arc::from(*name);
    }
    if let Some(number) = value.strip_prefix(['f', 'F'])
        && number.parse::<u8>().is_ok()
    {
        return Arc::from(format!("F{number}"));
    }
    Arc::from(value)
}

/// Why a text is no [`CapturedStroke`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StrokeParseError {
    /// There is no key after the modifiers, or no text at all.
    MissingKey,
    /// A part before the key is no modifier.
    UnknownModifier(String),
}

impl fmt::Display for StrokeParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingKey => formatter.write_str("the shortcut names no key"),
            Self::UnknownModifier(part) => write!(formatter, "`{part}` is not a modifier"),
        }
    }
}

impl std::error::Error for StrokeParseError {}

/// The text to save a stroke as: `Ctrl+Alt+Shift+Meta+Key` with only the held
/// modifiers, the same on every platform, and full key names (`Escape`,
/// `ArrowUp`). The plus key is the equals key, so `+` only ever separates.
/// [`FromStr`] reads it back to an equal stroke. For text to show, use
/// [`CapturedStroke::display`].
impl fmt::Display for CapturedStroke {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (held, name) in [
            (self.modifiers.control, "Ctrl+"),
            (self.modifiers.alt, "Alt+"),
            (self.modifiers.shift, "Shift+"),
            (self.modifiers.meta, "Meta+"),
        ] {
            if held {
                formatter.write_str(name)?;
            }
        }
        if self.key.chars().count() == 1 {
            formatter.write_str(&self.key.to_uppercase())
        } else {
            formatter.write_str(&self.key)
        }
    }
}

/// Reads what [`Display`](fmt::Display) writes, and what people write:
/// modifiers in any order and case, `Control`, `Option`, `Cmd`, `Command`,
/// `Super` and `Win`, and key names in any case, short (`Esc`, `Up`, `PgUp`)
/// or long. `Primary` (also `Mod`, `CmdOrCtrl`, `CommandOrControl`) is
/// Command on macOS and Ctrl elsewhere, as
/// [`KeyModifiers::primary`] is; it is written back as the one it was read as.
impl FromStr for CapturedStroke {
    type Err = StrokeParseError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        // The plus key is written as itself after its separator: `Ctrl++`.
        let (modifiers, key) = match text.strip_suffix('+') {
            Some("") => ("", "+"),
            Some(rest) => match rest.trim_end().strip_suffix('+') {
                Some(modifiers) => (modifiers, "+"),
                None => return Err(StrokeParseError::MissingKey),
            },
            None => text.rsplit_once('+').unwrap_or(("", text)),
        };
        let mut held = KeyModifiers::empty();
        for part in modifiers.split('+').map(str::trim) {
            if part.is_empty() && modifiers.trim().is_empty() {
                continue;
            }
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => held.control = true,
                "alt" | "option" => held.alt = true,
                "shift" => held.shift = true,
                "meta" | "cmd" | "command" | "super" | "win" => held.meta = true,
                "primary" | "mod" | "cmdorctrl" | "commandorcontrol" => {
                    let primary = KeyModifiers::primary();
                    held.control |= primary.control;
                    held.meta |= primary.meta;
                }
                _ => return Err(StrokeParseError::UnknownModifier(part.to_owned())),
            }
        }
        let stroke = Self::new(key, held);
        if stroke.key.is_empty() || names_modifier(&stroke.key) {
            return Err(StrokeParseError::MissingKey);
        }
        Ok(stroke)
    }
}

/// Read a sequence of strokes separated by spaces, as
/// [`KeyBinding`](super::KeyBinding) sequences are saved: `Ctrl+K Ctrl+S`.
pub fn parse_key_sequence(text: &str) -> Result<Vec<CapturedStroke>, StrokeParseError> {
    let strokes = text
        .split_whitespace()
        .map(CapturedStroke::from_str)
        .collect::<Result<Vec<_>, _>>()?;
    if strokes.is_empty() {
        return Err(StrokeParseError::MissingKey);
    }
    Ok(strokes)
}

/// The text to save a sequence as; [`parse_key_sequence`] reads it back.
pub fn format_key_sequence(sequence: &[CapturedStroke]) -> String {
    sequence
        .iter()
        .map(CapturedStroke::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use nana_ui_input::KeyState;

    use super::*;

    fn stroke(physical: &'static str, logical: &'static str, held: &str) -> Option<String> {
        let modifiers = KeyModifiers {
            control: held.contains('c'),
            alt: held.contains('a'),
            shift: held.contains('s'),
            meta: held.contains('m'),
        };
        let event = KeyInput {
            physical: nana_ui_input::PhysicalKey(Cow::Borrowed(physical)),
            logical: nana_ui_input::LogicalKey(Cow::Borrowed(logical)),
            state: KeyState::Pressed,
            repeat: false,
            modifiers,
        };
        CapturedStroke::from_canonical(&event).map(|stroke| stroke.to_string())
    }

    #[test]
    fn a_stroke_names_the_key_whatever_the_modifiers_and_layout_typed() {
        for (physical, logical, held, expected) in [
            ("Digit1", "!", "cs", "Ctrl+Shift+1"),
            // French: the digit row types letters with accents unshifted.
            ("Digit2", "é", "c", "Ctrl+2"),
            // The layout decides which key a Latin letter is on.
            ("KeyQ", "a", "c", "Ctrl+A"),
            ("KeyA", "å", "a", "Alt+A"),
            ("KeyA", "ф", "c", "Ctrl+A"),
            ("Slash", "?", "s", "Shift+/"),
            ("Minus", "ß", "c", "Ctrl+-"),
            ("Slash", "-", "c", "Ctrl+-"),
            ("BracketLeft", "Dead", "c", "Ctrl+["),
            ("Equal", "=", "c", "Ctrl+="),
            ("Equal", "+", "cs", "Ctrl+="),
            ("NumpadAdd", "+", "c", "Ctrl+="),
            // German: a plus key without Shift.
            ("BracketRight", "+", "c", "Ctrl+="),
            ("Space", " ", "c", "Ctrl+Space"),
            ("Escape", "Escape", "", "Escape"),
            ("F5", "F5", "m", "Meta+F5"),
        ] {
            assert_eq!(
                stroke(physical, logical, held).as_deref(),
                Some(expected),
                "{physical} {logical} {held}"
            );
        }
        for (physical, logical) in [
            ("ControlLeft", "Control"),
            ("CapsLock", "CapsLock"),
            ("Unidentified", "Unidentified"),
        ] {
            assert_eq!(stroke(physical, logical, "c"), None, "{logical}");
        }
    }

    #[test]
    fn saved_text_reads_back_to_the_same_stroke() {
        for text in [
            "Ctrl+Alt+Shift+Meta+K",
            "Shift+-",
            "Escape",
            "Ctrl+Space",
            "Alt+ArrowUp",
        ] {
            let stroke: CapturedStroke = text.parse().unwrap();
            assert_eq!(stroke.to_string(), text);
        }
        for (written, saved) in [
            ("shift + control + esc", "Ctrl+Shift+Escape"),
            ("ALT+up", "Alt+ArrowUp"),
            ("ctrl+PGDN", "Ctrl+PageDown"),
            ("cmd+f5", "Meta+F5"),
            ("Ctrl+Comma", "Ctrl+,"),
            ("Ctrl++", "Ctrl+="),
            ("Ctrl+Shift+=", "Ctrl+="),
            ("+", "="),
            ("Shift+?", "Shift+/"),
        ] {
            let stroke: CapturedStroke = written.parse().unwrap();
            assert_eq!(stroke.to_string(), saved, "{written}");
        }
        for written in ["Primary+S", "mod+s", "CmdOrCtrl+S"] {
            assert_eq!(
                written.parse::<CapturedStroke>().unwrap(),
                CapturedStroke::new("s", KeyModifiers::primary()),
                "{written}"
            );
        }
        assert_eq!(
            "".parse::<CapturedStroke>(),
            Err(StrokeParseError::MissingKey)
        );
        assert_eq!(
            "Ctrl+".parse::<CapturedStroke>(),
            Err(StrokeParseError::MissingKey)
        );
        assert_eq!(
            "Ctrl+Shift".parse::<CapturedStroke>(),
            Err(StrokeParseError::MissingKey)
        );
        assert_eq!(
            "Hyperspace+K".parse::<CapturedStroke>(),
            Err(StrokeParseError::UnknownModifier("Hyperspace".into()))
        );
        let sequence = parse_key_sequence("Ctrl+K  Ctrl+S").unwrap();
        assert_eq!(format_key_sequence(&sequence), "Ctrl+K Ctrl+S");
        assert!(parse_key_sequence("  ").is_err());
    }
}
