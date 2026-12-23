//! Splits a file into blocks and reads the template block into elements.
//!
//! `nana-ui-sfc` has a parser for the same syntax, but it is a compiler's:
//! it produces Rust tokens through `syn` and `proc-macro2`, expects a script,
//! recurses as deep as its input and has no limits. None of that belongs in
//! an application reading files it does not trust, so this one stands alone:
//! one pass, an explicit stack, no Rust syntax.

use std::ops::Range;

use crate::diagnostic::{DiagnosticKind, Findings, quoted};
use crate::limits::Limits;

pub(crate) struct Blocks {
    /// What `<template>` holds.
    pub template: Vec<RawNode>,
    /// Byte ranges of the `<style>` contents, in file order.
    pub styles: Vec<Range<usize>>,
}

pub(crate) enum RawNode {
    Element(RawElement),
    /// Text between tags, as a byte range of the file. Not decoded yet.
    Text(Range<usize>),
}

pub(crate) struct RawElement {
    pub name: String,
    pub at: usize,
    pub attrs: Vec<RawAttr>,
    pub children: Vec<RawNode>,
}

pub(crate) struct RawAttr {
    pub name: String,
    pub at: usize,
    /// Byte range of the value inside its quotes.
    pub value: Option<Range<usize>>,
}

/// Read the blocks of `source`. `None` when it is too broken to go on; the
/// reason is then in `findings`.
pub(crate) fn read(source: &str, limits: &Limits, findings: &mut Findings) -> Option<Blocks> {
    let mut reader = Reader {
        source,
        at: 0,
        limits,
        elements: 0,
    };
    let mut template = None;
    let mut styles = Vec::new();
    let failed = loop {
        match reader.block(&mut template, &mut styles, findings) {
            Ok(true) => {}
            Ok(false) => break false,
            Err((at, kind, message)) => {
                findings.push(at, kind, message);
                break true;
            }
        }
    };
    if failed {
        return None;
    }
    if template.is_none() {
        findings.push(0, DiagnosticKind::Block, "the file has no `<template>`");
    }
    Some(Blocks {
        template: template?,
        styles,
    })
}

/// An error nothing after can be trusted past.
type Fatal = (usize, DiagnosticKind, String);

fn syntax(at: usize, message: impl Into<String>) -> Fatal {
    (at, DiagnosticKind::Syntax, message.into())
}

struct Reader<'a> {
    source: &'a str,
    at: usize,
    limits: &'a Limits,
    elements: usize,
}

/// `<name attrs>` or `<name attrs/>`.
struct OpenTag {
    element: RawElement,
    closed: bool,
}

impl Reader<'_> {
    fn rest(&self) -> &str {
        &self.source[self.at..]
    }

    fn skip_space(&mut self) {
        let rest = self.rest();
        self.at += rest.len() - rest.trim_start().len();
    }

    /// Step over the comment starting here.
    fn comment(&mut self) -> Result<(), Fatal> {
        let end = self
            .rest()
            .find("-->")
            .ok_or_else(|| syntax(self.at, "comment is not closed"))?;
        self.at += end + 3;
        Ok(())
    }

    /// Read one top-level block. `false` at the end of the file.
    fn block(
        &mut self,
        template: &mut Option<Vec<RawNode>>,
        styles: &mut Vec<Range<usize>>,
        findings: &mut Findings,
    ) -> Result<bool, Fatal> {
        self.skip_space();
        if self.at == 0 && self.rest().starts_with('\u{feff}') {
            self.at += '\u{feff}'.len_utf8();
            return Ok(true);
        }
        if self.rest().is_empty() {
            return Ok(false);
        }
        if self.rest().starts_with("<!--") {
            self.comment()?;
            return Ok(true);
        }
        if !self.rest().starts_with('<') {
            return Err(syntax(self.at, "text outside `<template>` and `<style>`"));
        }
        let at = self.at;
        let OpenTag { element, closed } = self.open_tag()?;
        let mut block = |message: String| findings.push(at, DiagnosticKind::Block, message);
        match element.name.as_str() {
            "template" => {
                if template.is_some() {
                    block("the file has more than one `<template>`".into());
                }
                for attr in &element.attrs {
                    block(format!(
                        "`<template>` takes no attribute {}",
                        quoted(&attr.name)
                    ));
                }
                let nodes = if closed {
                    Vec::new()
                } else {
                    self.children(at)?
                };
                template.get_or_insert(nodes);
            }
            "style" => {
                for attr in &element.attrs {
                    let value = attr.value.clone().map_or("", |value| &self.source[value]);
                    match (attr.name.as_str(), value) {
                        // Styles only ever reach their own template.
                        ("scoped", "") | ("lang", "css") => {}
                        ("lang", _) => block("styles are plain CSS; `lang` must be `css`".into()),
                        _ => block(format!(
                            "`<style>` takes no attribute {}",
                            quoted(&attr.name)
                        )),
                    }
                }
                if !closed {
                    styles.push(self.raw_text("style", at)?);
                }
            }
            "script" => {
                findings.push(
                    at,
                    DiagnosticKind::Script,
                    "a template cannot hold a script",
                );
                if !closed {
                    self.raw_text("script", at)?;
                }
            }
            name => {
                block(format!("{} is not a block a template has", quoted(name)));
                if !closed {
                    let name = name.to_owned();
                    self.raw_text(&name, at)?;
                }
            }
        }
        Ok(true)
    }

    /// Everything up to `</name>`, stepping over it.
    fn raw_text(&mut self, name: &str, opened: usize) -> Result<Range<usize>, Fatal> {
        let start = self.at;
        let mut from = start;
        while let Some(offset) = self.source[from..].find("</") {
            let end = from + offset;
            let after = &self.source[end + 2..];
            if after
                .get(..name.len())
                .is_some_and(|found| found.eq_ignore_ascii_case(name))
                && let Some(close) = after[name.len()..].find('>')
                && after[name.len()..][..close].trim().is_empty()
            {
                self.at = end + 2 + name.len() + close + 1;
                return Ok(start..end);
            }
            from = end + 2;
        }
        Err(syntax(opened, format!("{} is not closed", quoted(name))))
    }

    /// The nodes up to the `</template>` closing the block opened at
    /// `opened`. Open elements sit on a stack, so nesting costs no recursion
    /// here, and the depth limit covers whoever walks the tree afterwards.
    fn children(&mut self, opened: usize) -> Result<Vec<RawNode>, Fatal> {
        let mut root = Vec::new();
        let mut stack: Vec<RawElement> = Vec::new();
        loop {
            if self.rest().is_empty() {
                let (at, name) = match stack.last() {
                    Some(element) => (element.at, element.name.as_str()),
                    None => (opened, "template"),
                };
                return Err(syntax(at, format!("{} is not closed", quoted(name))));
            }
            if self.rest().starts_with("<!--") {
                self.comment()?;
                continue;
            }
            if self.rest().starts_with("</") {
                let at = self.at;
                let name = self.close_tag()?;
                let open = stack.last().map_or("template", |open| open.name.as_str());
                if name != open {
                    return Err(syntax(
                        at,
                        format!("expected `</{}>`, found `</{}>`", short(open), short(&name)),
                    ));
                }
                let Some(element) = stack.pop() else {
                    return Ok(root);
                };
                siblings(&mut stack, &mut root).push(RawNode::Element(element));
                continue;
            }
            if self.starts_tag() {
                let at = self.at;
                let OpenTag { element, closed } = self.open_tag()?;
                self.elements += 1;
                if self.elements > self.limits.elements {
                    let limit = self.limits.elements;
                    return Err((
                        at,
                        DiagnosticKind::Limit,
                        format!("the template has more than {limit} elements"),
                    ));
                }
                if stack.len() >= self.limits.tag_depth {
                    let limit = self.limits.tag_depth;
                    return Err((
                        at,
                        DiagnosticKind::Limit,
                        format!("elements nest deeper than {limit} levels"),
                    ));
                }
                if closed {
                    siblings(&mut stack, &mut root).push(RawNode::Element(element));
                } else {
                    stack.push(element);
                }
                continue;
            }
            let start = self.at;
            self.text()?;
            siblings(&mut stack, &mut root).push(RawNode::Text(start..self.at));
        }
    }

    fn starts_tag(&self) -> bool {
        let mut chars = self.rest().chars();
        chars.next() == Some('<') && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
    }

    /// Step over text up to the next tag or comment. `<` inside `{{ }}` is a
    /// comparison, and a `<` that starts no tag is itself.
    fn text(&mut self) -> Result<(), Fatal> {
        loop {
            let rest = self.rest();
            let Some(next) = rest.find(['<', '{']) else {
                self.at = self.source.len();
                return Ok(());
            };
            self.at += next;
            let rest = self.rest();
            if rest.starts_with("{{") {
                let end = rest
                    .find("}}")
                    .ok_or_else(|| syntax(self.at, "`{{` is not closed"))?;
                self.at += end + 2;
            } else if rest.starts_with("</") || rest.starts_with("<!--") || self.starts_tag() {
                return Ok(());
            } else {
                self.at += 1;
            }
        }
    }

    fn close_tag(&mut self) -> Result<String, Fatal> {
        let at = self.at;
        self.at += 2;
        let name = self.name();
        self.skip_space();
        if !self.rest().starts_with('>') {
            return Err(syntax(at, "malformed closing tag"));
        }
        self.at += 1;
        Ok(name)
    }

    fn name(&mut self) -> String {
        let rest = self.rest();
        let end = rest
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | '.')))
            .unwrap_or(rest.len());
        let name = rest[..end].to_owned();
        self.at += end;
        name
    }

    fn open_tag(&mut self) -> Result<OpenTag, Fatal> {
        let at = self.at;
        self.at += 1;
        let name = self.name();
        if name.is_empty() {
            return Err(syntax(at, "expected a tag name after `<`"));
        }
        let mut element = RawElement {
            name,
            at,
            attrs: Vec::new(),
            children: Vec::new(),
        };
        loop {
            self.skip_space();
            let rest = self.rest();
            if rest.starts_with('>') {
                self.at += 1;
                return Ok(OpenTag {
                    element,
                    closed: false,
                });
            }
            if rest.starts_with("/>") {
                self.at += 2;
                return Ok(OpenTag {
                    element,
                    closed: true,
                });
            }
            if rest.is_empty() {
                return Err(syntax(
                    at,
                    format!("tag {} is not finished", quoted(&element.name)),
                ));
            }
            element.attrs.push(self.attr()?);
        }
    }

    fn attr(&mut self) -> Result<RawAttr, Fatal> {
        let at = self.at;
        let rest = self.rest();
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '=' | '>' | '/' | '"' | '\'' | '<'))
            .unwrap_or(rest.len());
        if end == 0 {
            return Err(syntax(at, "expected an attribute"));
        }
        let name = rest[..end].to_owned();
        self.at += end;
        self.skip_space();
        if !self.rest().starts_with('=') {
            return Ok(RawAttr {
                name,
                at,
                value: None,
            });
        }
        self.at += 1;
        self.skip_space();
        let quote = match self.rest().chars().next() {
            Some(quote @ ('"' | '\'')) => quote,
            _ => {
                return Err(syntax(
                    self.at,
                    format!("value of {} needs quotes", quoted(&name)),
                ));
            }
        };
        let start = self.at + 1;
        let length = self.source[start..]
            .find(quote)
            .ok_or_else(|| syntax(self.at, format!("value of {} is not closed", quoted(&name))))?;
        self.at = start + length + 1;
        Ok(RawAttr {
            name,
            at,
            value: Some(start..start + length),
        })
    }
}

/// Where the next finished node goes: into the innermost open element.
fn siblings<'a>(stack: &'a mut [RawElement], root: &'a mut Vec<RawNode>) -> &'a mut Vec<RawNode> {
    match stack.last_mut() {
        Some(open) => &mut open.children,
        None => root,
    }
}

fn short(name: &str) -> &str {
    name.char_indices()
        .nth(40)
        .map_or(name, |(end, _)| &name[..end])
}

/// `raw` with the entities XML names and numeric ones replaced. Anything
/// else starting with `&` is itself.
pub(crate) fn decode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        // The longest entity known here is far shorter than this.
        let entity = rest
            .char_indices()
            .take(12)
            .find(|(_, c)| *c == ';')
            .and_then(|(end, _)| Some((entity(&rest[1..end])?, end + 1)));
        match entity {
            Some((c, length)) => {
                out.push(c);
                rest = &rest[length..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(code).filter(|c| *c != '\0');
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        _ => return None,
    })
}
