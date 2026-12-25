//! What is wrong with a file, and where.

use std::fmt;

/// Most diagnostics one parse reports. A file with more is broken as a
/// whole, and a hostile one must not turn into an unbounded report.
const MAX_DIAGNOSTICS: usize = 50;

/// What a [`Diagnostic`] is about, for a host that words or groups them its
/// own way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DiagnosticKind {
    /// The file or a tag is malformed.
    Syntax,
    /// Over one of the [`Limits`](crate::Limits).
    Limit,
    /// A `<script>` block.
    Script,
    /// A block other than `<template>` and `<style>`, or one that is missing
    /// or doubled.
    Block,
    /// An element the allow list does not have.
    UnknownElement,
    /// An attribute its element does not have, or a value it does not take.
    Attribute,
    /// A directive that is unknown, misplaced or incomplete.
    Directive,
    /// A malformed expression, or one that uses what expressions do not have.
    Expression,
    /// A name that is neither data, a loop variable nor a formatter.
    UnknownName,
    /// A rule, selector, property or value the styles do not support.
    Style,
    /// A `var()` the host gave no value.
    UnknownVariable,
    /// Data of the wrong type reached an expression or attribute, which used
    /// its default instead. Reported while running, once per place.
    Type,
}

/// One finding, at a one-based line and column (in characters) of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub kind: DiagnosticKind,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}: {}", self.line, self.column, self.message)
    }
}

/// Collects findings by byte offset while a file is parsed.
#[derive(Default)]
pub(crate) struct Findings(Vec<(usize, DiagnosticKind, String)>);

impl Findings {
    pub fn push(&mut self, at: usize, kind: DiagnosticKind, message: impl Into<String>) {
        if self.0.len() < MAX_DIAGNOSTICS {
            self.0.push((at, kind, message.into()));
        }
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Diagnostics in file order. Offsets are sorted first, so every
    /// position comes from one pass over the source.
    pub fn finish(mut self, source: &str) -> Vec<Diagnostic> {
        self.0.sort_by_key(|(at, ..)| *at);
        let mut positions = Positions::new(source);
        self.0
            .into_iter()
            .map(|(at, kind, message)| {
                let (line, column) = positions.at(at);
                Diagnostic {
                    kind,
                    line,
                    column,
                    message,
                }
            })
            .collect()
    }
}

/// Turns ascending byte offsets into lines and columns in one pass.
pub(crate) struct Positions<'a> {
    source: &'a str,
    offset: usize,
    line: u32,
    column: u32,
}

impl<'a> Positions<'a> {
    pub fn new(source: &'a str) -> Self {
        Self {
            source,
            offset: 0,
            line: 1,
            column: 1,
        }
    }

    /// Position of `at`; offsets must not decrease from one call to the next.
    pub fn at(&mut self, at: usize) -> (u32, u32) {
        while self.offset < at {
            let Some(next) = self.source[self.offset..].chars().next() else {
                break;
            };
            self.offset += next.len_utf8();
            if next == '\n' {
                self.line += 1;
                self.column = 1;
            } else {
                self.column += 1;
            }
        }
        (self.line, self.column)
    }
}

/// `name` as shown in a message: quoted, and short however long it is.
pub(crate) fn quoted(name: &str) -> String {
    const MAX: usize = 40;
    match name.char_indices().nth(MAX) {
        Some((end, _)) => format!("`{}…`", &name[..end]),
        None => format!("`{name}`"),
    }
}
