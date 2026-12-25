//! Checks the elements of a file against the allow list and turns them into
//! [`Node`]s. Everything a file can get wrong is found here, so mounting has
//! nothing left to refuse.

mod interact;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::Range;
use std::sync::Arc;

use serde_json::{Number, Value};

use crate::allow::{AllowList, Attr, AttrKind, Component, is_name};
use crate::control::{self, BUILTIN_ELEMENTS, INTERACTIVE_ELEMENTS, check_list};
use crate::diagnostic::{DiagnosticKind, Findings, quoted};
use crate::expr::{self, Expr, Names};
use crate::limits::{
    Limits, MAX_ATTRIBUTES, MAX_CLASSES, MAX_MATCHES, MAX_TEXT_BYTES, VIRTUAL_ROW_HEIGHT,
};
use crate::markup::{RawAttr, RawElement, RawNode, decode};
use crate::node::{
    AttrSource, AttrValue, Branch, Element, ElementStyle, Kind, ModelBinding, Node, Piece, Repeat,
    TextPart, TextRun,
};
use crate::paths::DataPath;
use crate::style::{ClassId, Level, Styles};

/// What checking the elements gives besides the elements.
#[derive(Default)]
pub(crate) struct Notes {
    pub paths: Vec<DataPath>,
    /// Names of local state read or written.
    pub state: BTreeSet<String>,
    /// Names of events sent.
    pub events: BTreeSet<String>,
    /// Byte offset of every expression, by [`Expr::site`].
    pub sites: Vec<usize>,
}

/// Compile the contents of `<template>`. `None` when it has no usable root.
pub(crate) fn compile(
    source: &str,
    nodes: &[RawNode],
    allow: &AllowList,
    limits: &Limits,
    styles: &Styles,
    findings: &mut Findings,
) -> (Option<Arc<Element>>, Notes) {
    let mut compiler = Compiler {
        source,
        allow,
        limits,
        styles,
        styles_read_ancestors: styles.reads_ancestors(),
        controls: control::components(allow),
        findings,
        notes: Notes::default(),
        loops: Vec::new(),
        outer: Vec::new(),
        in_line: false,
        tries: 0,
    };
    let root = compiler.root(nodes);
    (root, compiler.notes)
}

/// How many of the values an attribute takes a message names.
const NAMED_CHOICES: usize = 20;

/// Selectors tried against an element while it is shown count as a binding
/// per this many.
const TRIES_PER_BINDING: usize = 32;

/// An enclosing element, for matching selectors.
struct Outer {
    tag: String,
    classes: Vec<ClassId>,
    bound: bool,
}

impl Outer {
    fn level(&self, any: bool) -> Level<'_> {
        Level {
            tag: &self.tag,
            fixed: &self.classes,
            bound: &[],
            any,
        }
    }
}

struct Compiler<'a> {
    source: &'a str,
    allow: &'a AllowList,
    limits: &'a Limits,
    styles: &'a Styles,
    styles_read_ancestors: bool,
    controls: BTreeMap<String, Arc<Component>>,
    findings: &'a mut Findings,
    notes: Notes,
    /// Item and index names of the enclosing `v-for`s.
    loops: Vec<(String, Option<String>)>,
    outer: Vec<Outer>,
    /// Whether the element at hand is inside an `Inline`.
    in_line: bool,
    /// Selectors tried so far.
    tries: usize,
}

/// The attributes of one element, sorted by what they do.
#[derive(Default)]
struct Attrs<'a> {
    repeat: Option<&'a RawAttr>,
    key: Option<&'a RawAttr>,
    /// `v-if`, `v-else-if` or `v-else`.
    choice: Option<&'a RawAttr>,
    class: Option<&'a RawAttr>,
    bound_class: Option<&'a RawAttr>,
    model: Option<&'a RawAttr>,
    /// Name after the `@`.
    events: Vec<(&'a str, &'a RawAttr)>,
    /// The rest: name without `:`, and whether it had one.
    plain: Vec<(&'a str, bool, &'a RawAttr)>,
}

impl<'a> Compiler<'a> {
    fn root(&mut self, nodes: &'a [RawNode]) -> Option<Arc<Element>> {
        let mut roots = Vec::new();
        for node in nodes {
            match node {
                RawNode::Element(element) => roots.push(element),
                RawNode::Text(range) => self.refuse_text(range, "directly in `<template>`"),
            }
        }
        let Some((root, more)) = roots.split_first() else {
            self.findings.push(
                0,
                DiagnosticKind::Block,
                "`<template>` needs one root element",
            );
            return None;
        };
        for extra in more {
            self.findings.push(
                extra.at,
                DiagnosticKind::Block,
                "`<template>` has more than one root element",
            );
        }
        let attrs = self.attrs(root);
        for directive in [attrs.repeat, attrs.choice].into_iter().flatten() {
            self.findings.push(
                directive.at,
                DiagnosticKind::Directive,
                format!("the root element cannot have `{}`", directive.name),
            );
        }
        self.stray_key(&attrs);
        Some(self.element(root, &attrs))
    }

    fn refuse_text(&mut self, range: &Range<usize>, place: &str) {
        let text = &self.source[range.clone()];
        let blank = text.len() - text.trim_start().len();
        if blank < text.len() {
            self.findings.push(
                range.start + blank,
                DiagnosticKind::Syntax,
                format!("text cannot stand {place}; put it in `<Text>`"),
            );
        }
    }

    /// The nodes among `children`, `v-if` chains joined.
    fn nodes(&mut self, children: &'a [RawNode], place: &str) -> Vec<Node> {
        let mut nodes = Vec::new();
        let mut chain: Vec<Branch> = Vec::new();
        for child in children {
            match child {
                RawNode::Text(range) => self.refuse_text(range, place),
                RawNode::Element(raw) => self.child(raw, &mut chain, &mut nodes),
            }
        }
        close(&mut chain, &mut nodes);
        nodes
    }

    /// Compile `raw` into `nodes`, or into the open `v-if` chain. A chain
    /// stays in `chain` until something that is not part of it comes.
    fn child(&mut self, raw: &'a RawElement, chain: &mut Vec<Branch>, nodes: &mut Vec<Node>) {
        let attrs = self.attrs(raw);
        if let (Some(repeat), Some(choice)) = (attrs.repeat, attrs.choice) {
            self.findings.push(
                repeat.at.max(choice.at),
                DiagnosticKind::Directive,
                format!(
                    "`v-for` and `{}` cannot share an element; put one on an element around it",
                    choice.name
                ),
            );
        }
        if let Some(directive) = attrs.choice {
            let first = directive.name == "v-if";
            if first {
                close(chain, nodes);
            } else if chain.last().is_none_or(|branch| branch.test.is_none()) {
                self.findings.push(
                    directive.at,
                    DiagnosticKind::Directive,
                    format!("`{}` has no `v-if` before it", directive.name),
                );
            }
            let test = if directive.name == "v-else" {
                if directive.value.is_some() {
                    self.findings.push(
                        directive.at,
                        DiagnosticKind::Directive,
                        "`v-else` takes no value",
                    );
                }
                None
            } else {
                Some(self.expression(directive).unwrap_or_else(Expr::refused))
            };
            self.stray_key(&attrs);
            let element = self.element(raw, &attrs);
            chain.push(Branch { test, element });
            return;
        }
        close(chain, nodes);
        nodes.push(match attrs.repeat {
            Some(repeat) => match self.repeat(raw, &attrs, repeat) {
                Some(repeat) => Node::Repeat(Arc::new(repeat)),
                None => return,
            },
            None => {
                self.stray_key(&attrs);
                Node::Element(self.element(raw, &attrs))
            }
        });
    }

    fn stray_key(&mut self, attrs: &Attrs<'_>) {
        if let (Some(key), None) = (attrs.key, attrs.repeat) {
            self.findings.push(
                key.at,
                DiagnosticKind::Directive,
                "`:key` belongs on an element with `v-for`",
            );
        }
    }

    /// `v-for="item in list"` or `v-for="(item, index) in list"`.
    fn repeat(
        &mut self,
        raw: &'a RawElement,
        attrs: &Attrs<'a>,
        directive: &RawAttr,
    ) -> Option<Repeat> {
        let malformed = "expected `v-for=\"item in list\"` or `v-for=\"(item, index) in list\"`";
        let range = directive
            .value
            .clone()
            .unwrap_or(directive.at..directive.at);
        let text = &self.source[range.clone()];
        let head = text.find(" in ").and_then(|split| {
            let names = text[..split].trim();
            let (item, index) = match names.strip_prefix('(').and_then(|n| n.strip_suffix(')')) {
                Some(pair) => match pair.split_once(',') {
                    Some((item, index)) => (item.trim(), Some(index.trim())),
                    None => (pair.trim(), None),
                },
                None => (names, None),
            };
            let valid = is_name(item) && index.is_none_or(|index| is_name(index) && index != item);
            valid.then(|| ((item.to_owned(), index.map(str::to_owned)), split + 4))
        });
        let Some((names, list_at)) = head else {
            self.findings
                .push(directive.at, DiagnosticKind::Directive, malformed);
            return None;
        };
        let list = self.expression_at(range.start + list_at..range.end);
        self.loops.push(names);
        let key = match attrs.key {
            Some(key) => self.expression(key),
            None => {
                self.findings.push(
                    directive.at,
                    DiagnosticKind::Directive,
                    "`v-for` needs a `:key` that is different for every item",
                );
                None
            }
        };
        let element = self.element(raw, attrs);
        self.loops.pop();
        Some(Repeat {
            list: list?,
            key: key?,
            element,
        })
    }

    /// Sort the attributes of `raw`, refusing directives there are none of.
    fn attrs(&mut self, raw: &'a RawElement) -> Attrs<'a> {
        let mut attrs = Attrs::default();
        if let Some(more) = raw.attrs.get(MAX_ATTRIBUTES) {
            self.findings.push(
                more.at,
                DiagnosticKind::Limit,
                format!("an element has at most {MAX_ATTRIBUTES} attributes"),
            );
        }
        let mut seen = HashSet::new();
        for attr in raw.attrs.iter().take(MAX_ATTRIBUTES) {
            if !seen.insert(attr.name.as_str()) {
                self.findings.push(
                    attr.at,
                    DiagnosticKind::Attribute,
                    format!("{} is given twice", quoted(&attr.name)),
                );
                continue;
            }
            let refusal = match attr.name.as_str() {
                "v-for" => {
                    attrs.repeat = Some(attr);
                    continue;
                }
                "v-if" | "v-else-if" | "v-else" => {
                    if let Some(other) = attrs.choice {
                        format!(
                            "`{}` and `{}` cannot share an element",
                            other.name, attr.name
                        )
                    } else {
                        attrs.choice = Some(attr);
                        continue;
                    }
                }
                ":key" => {
                    attrs.key = Some(attr);
                    continue;
                }
                "key" => "write the key as `:key=\"…\"`".to_owned(),
                "class" => {
                    attrs.class = Some(attr);
                    continue;
                }
                ":class" => {
                    attrs.bound_class = Some(attr);
                    continue;
                }
                "v-model" if self.allow.state.is_empty() => {
                    "`v-model` is not available: this template keeps no local state".to_owned()
                }
                "v-model" => {
                    attrs.model = Some(attr);
                    continue;
                }
                name if !self.allow.events
                    && (name.starts_with('@') || name.starts_with("v-on:")) =>
                {
                    "events are not available in this template".to_owned()
                }
                name if name.starts_with("v-on:") => {
                    let on = &name["v-on:".len()..];
                    format!("write `v-on:` as {}", quoted(&format!("@{on}")))
                }
                name if name.starts_with("v-bind:") => {
                    format!("write `v-bind:` as {}", quoted(&name["v-bind".len()..]))
                }
                name if name.starts_with("v-") || name.starts_with('#') => {
                    format!("{} is not a directive templates have", quoted(name))
                }
                name => {
                    if let Some(on) = name.strip_prefix('@') {
                        attrs.events.push((on, attr));
                        continue;
                    }
                    match name.strip_prefix(':') {
                        Some(name) => attrs.plain.push((name, true, attr)),
                        None => attrs.plain.push((name, false, attr)),
                    }
                    continue;
                }
            };
            self.findings
                .push(attr.at, DiagnosticKind::Directive, refusal);
        }
        attrs
    }

    /// Compile one element and what is inside it. Recurses as deep as the
    /// markup nests, which the reader has limited.
    fn element(&mut self, raw: &'a RawElement, attrs: &Attrs<'a>) -> Arc<Element> {
        let classes = attrs.class.map_or_else(Vec::new, |class| {
            let (classes, too_many) = self.styles.classes(&self.value(class));
            if too_many {
                self.findings.push(
                    class.at,
                    DiagnosticKind::Limit,
                    format!("an element has at most {MAX_CLASSES} classes"),
                );
            }
            classes
        });
        let bound_class = attrs.bound_class.and_then(|class| self.expression(class));
        self.outer.push(Outer {
            tag: raw.name.clone(),
            classes: classes.clone(),
            bound: attrs.bound_class.is_some(),
        });
        let style = self.style(raw.at);
        if self.in_line {
            self.check_in_line(raw);
        }
        let around = std::mem::replace(&mut self.in_line, raw.name == "Inline");
        let (events, model) = self.interactions(raw, attrs);
        let kind = self.kind(raw, attrs, model.as_ref());
        self.in_line = around;
        self.outer.pop();
        Arc::new(Element {
            tag: raw.name.clone(),
            classes,
            bound_class,
            style,
            events,
            model,
            kind,
        })
    }

    /// Match the innermost open element now if the file decides its classes.
    fn style(&mut self, at: usize) -> ElementStyle {
        let Some(element) = self.outer.last() else {
            return ElementStyle::Fixed(Arc::default());
        };
        let own = element.bound;
        let outside = self.styles_read_ancestors && self.outer.iter().any(|element| element.bound);
        let tries = self.styles.tries(&element.tag, &element.classes, own);
        if !self.styles.is_empty() && (own || outside) {
            return ElementStyle::Bound {
                cost: 1 + tries / TRIES_PER_BINDING,
            };
        }
        if !self.spend(tries, at) {
            return ElementStyle::Fixed(Arc::default());
        }
        let path: Vec<Level<'_>> = self.outer.iter().map(|outer| outer.level(false)).collect();
        ElementStyle::Fixed(self.styles.matching(&path))
    }

    /// Take `tries` from the selectors a file may have tried. Without an end
    /// to them, the time goes with elements times selectors.
    fn spend(&mut self, tries: usize, at: usize) -> bool {
        let had = self.tries <= MAX_MATCHES;
        self.tries = self.tries.saturating_add(tries);
        let has = self.tries <= MAX_MATCHES;
        if had && !has {
            self.findings.push(
                at,
                DiagnosticKind::Limit,
                "too many selectors apply to too many elements",
            );
        }
        has
    }

    /// Refuse what the runtime cannot place in a line of text. It fails the
    /// host's whole frame over it, so what a `:class` could bring some day
    /// counts as well.
    fn check_in_line(&mut self, raw: &RawElement) {
        // Something unknown is refused for that already.
        let known = BUILTIN_ELEMENTS.contains(&raw.name.as_str())
            || self.allow.components.contains_key(&raw.name);
        if raw.name != "Text" {
            if known {
                self.findings.push(
                    raw.at,
                    DiagnosticKind::Syntax,
                    "`<Inline>` holds only text and `<Text>`",
                );
            }
            return;
        }
        if !self.spend(self.styles.tries("", &[], true), raw.at) {
            return;
        }
        let path: Vec<Level<'_>> = self
            .outer
            .iter()
            .map(|outer| outer.level(outer.bound))
            .collect();
        if let Some(property) = self.styles.not_inline(&path) {
            let message = format!("`{property}` cannot apply to `<Text>` inside `<Inline>`");
            self.findings.push(raw.at, DiagnosticKind::Style, message);
        }
    }

    fn component(&self, raw: &RawElement) -> Option<Arc<Component>> {
        let controls = self.controls.get(&raw.name);
        controls
            .or_else(|| self.allow.components.get(&raw.name))
            .cloned()
    }

    fn kind(
        &mut self,
        raw: &'a RawElement,
        attrs: &Attrs<'a>,
        model: Option<&ModelBinding>,
    ) -> Kind {
        if let Some(component) = self.component(raw) {
            let inert = INTERACTIVE_ELEMENTS.contains(&raw.name.as_str())
                && !self.allow.events
                && self.allow.state.is_empty();
            if inert {
                self.findings.push(
                    raw.at,
                    DiagnosticKind::UnknownElement,
                    format!(
                        "{} is not available: this template has no events and no local state",
                        quoted(&raw.name)
                    ),
                );
            }
            for child in raw.children.iter().filter(|_| !inert) {
                let at = match child {
                    RawNode::Element(child) => child.at,
                    RawNode::Text(text) => {
                        let text_source = &self.source[text.clone()];
                        if text_source.trim().is_empty() {
                            continue;
                        }
                        text.start + (text_source.len() - text_source.trim_start().len())
                    }
                };
                let labelled = component.attrs.iter().any(|attr| attr.name == "label");
                let hint = if labelled {
                    "; give its text as `label`"
                } else {
                    ""
                };
                self.findings.push(
                    at,
                    DiagnosticKind::Syntax,
                    format!("{} holds nothing{hint}", quoted(&raw.name)),
                );
                break;
            }
            let values = self.component_attrs(raw, attrs, &component, model);
            return Kind::Component(component, values);
        }
        if raw.name == "VirtualList" {
            return self.virtual_list(raw, attrs);
        }
        if BUILTIN_ELEMENTS.contains(&raw.name.as_str()) {
            for (_, _, attr) in &attrs.plain {
                self.unknown_attr(raw, attr);
            }
        }
        match raw.name.as_str() {
            "Column" => Kind::Column(self.nodes(&raw.children, "in `<Column>`")),
            "Row" => Kind::Row(self.nodes(&raw.children, "in `<Row>`")),
            "Scroll" => Kind::Scroll(self.nodes(&raw.children, "in `<Scroll>`")),
            "Inline" => Kind::Inline(self.pieces(&raw.children)),
            "Text" => {
                let mut run = TextRun::default();
                for child in &raw.children {
                    match child {
                        RawNode::Text(range) => self.text(range, &mut run),
                        RawNode::Element(element) => self.findings.push(
                            element.at,
                            DiagnosticKind::Syntax,
                            "`<Text>` holds only text; use `<Inline>` for elements inside text",
                        ),
                    }
                }
                trim(&mut run, true, true);
                Kind::Text(Arc::new(run))
            }
            name => {
                let kind = if name.eq_ignore_ascii_case("script") {
                    DiagnosticKind::Script
                } else {
                    DiagnosticKind::UnknownElement
                };
                self.findings.push(
                    raw.at,
                    kind,
                    format!("{} is not an element this template has", quoted(name)),
                );
                // Go on, so one unknown tag does not hide what is under it.
                // Its text is not a second mistake.
                let mut chain = Vec::new();
                let mut nodes = Vec::new();
                for child in &raw.children {
                    if let RawNode::Element(child) = child {
                        self.child(child, &mut chain, &mut nodes);
                    }
                }
                Kind::Column(nodes)
            }
        }
    }

    /// A `VirtualList` has rows of one height, which the file says, and holds
    /// the loop that makes them.
    fn virtual_list(&mut self, raw: &'a RawElement, attrs: &Attrs<'a>) -> Kind {
        let mut row_height = None;
        for (name, bound, attr) in &attrs.plain {
            if *name != "row-height" {
                self.unknown_attr(raw, attr);
                continue;
            }
            row_height = Some(1.0);
            let height = self.value(attr).trim().parse::<f64>();
            match height {
                Ok(height) if !bound && VIRTUAL_ROW_HEIGHT.contains(&height) => {
                    row_height = Some(height as f32);
                }
                _ => self.findings.push(
                    attr.at,
                    DiagnosticKind::Attribute,
                    format!(
                        "`row-height` takes a number of px from {} to {}, written as \
                         `row-height=\"48\"`",
                        VIRTUAL_ROW_HEIGHT.start(),
                        VIRTUAL_ROW_HEIGHT.end()
                    ),
                ),
            }
        }
        if row_height.is_none() {
            self.findings.push(
                raw.at,
                DiagnosticKind::Attribute,
                "`VirtualList` needs a `row-height`",
            );
        }
        let found = self.findings.len();
        let nodes = self.nodes(&raw.children, "in `<VirtualList>`");
        match (nodes.as_slice(), row_height) {
            ([Node::Repeat(repeat)], Some(height)) => Kind::Virtual(Arc::clone(repeat), height),
            _ => {
                // A loop that is wrong itself has been refused for that.
                if !matches!(nodes.as_slice(), [Node::Repeat(_)]) && self.findings.len() == found {
                    self.findings.push(
                        raw.at,
                        DiagnosticKind::Syntax,
                        "`<VirtualList>` holds one element, and that one has `v-for`",
                    );
                }
                Kind::Column(nodes)
            }
        }
    }

    fn unknown_attr(&mut self, raw: &RawElement, attr: &RawAttr) {
        self.findings.push(
            attr.at,
            DiagnosticKind::Attribute,
            format!(
                "{} has no attribute {}",
                quoted(&raw.name),
                quoted(attr.name.trim_start_matches(':'))
            ),
        );
    }

    /// The contents of an `Inline`: text and elements in reading order.
    fn pieces(&mut self, children: &'a [RawNode]) -> Vec<Piece> {
        let mut pieces = Vec::new();
        let mut chain = Vec::new();
        let mut nodes = Vec::new();
        for (at, child) in children.iter().enumerate() {
            match child {
                RawNode::Element(raw) => {
                    self.child(raw, &mut chain, &mut nodes);
                    pieces.extend(nodes.drain(..).map(Piece::Node));
                }
                RawNode::Text(range) => {
                    let text = &self.source[range.clone()];
                    // A line break between two elements is layout of the
                    // file, not a space in the text. Neither is a blank
                    // inside a `v-if` chain, or at either end.
                    let blank = text.trim().is_empty();
                    let ends = at == 0 || at + 1 == children.len();
                    let chained = children.get(at + 1).is_some_and(continues_choice);
                    if blank && (ends || chained || text.contains('\n')) {
                        continue;
                    }
                    close(&mut chain, &mut nodes);
                    pieces.extend(nodes.drain(..).map(Piece::Node));
                    let mut run = TextRun::default();
                    self.text(range, &mut run);
                    trim(&mut run, at == 0, at + 1 == children.len());
                    pieces.push(Piece::Text(Arc::new(run)));
                }
            }
        }
        close(&mut chain, &mut nodes);
        pieces.extend(nodes.drain(..).map(Piece::Node));
        pieces
    }

    /// Add the text at `range` to `run`, splitting at `{{ }}`.
    fn text(&mut self, range: &Range<usize>, run: &mut TextRun) {
        let start = range.start;
        let mut at = range.start;
        while at < range.end {
            let rest = &self.source[at..range.end];
            let open = rest.find("{{").unwrap_or(rest.len());
            if open > 0 {
                let literal = decode(&condense(&rest[..open]));
                run.0.push(TextPart::Literal(literal));
            }
            at += open;
            if let Some(close) = self.source[at..range.end].find("}}") {
                if let Some(expr) = self.expression_at(at + 2..at + close) {
                    run.0.push(TextPart::Value(expr));
                }
                at += close + 2;
            } else {
                break;
            }
        }
        if run.literal_bytes() > MAX_TEXT_BYTES {
            self.findings.push(
                start,
                DiagnosticKind::Limit,
                format!("one text has at most {MAX_TEXT_BYTES} bytes"),
            );
        }
    }

    /// The attribute's text, decoded; empty without a value.
    fn value(&self, attr: &RawAttr) -> String {
        attr.value
            .clone()
            .map_or_else(String::new, |value| decode(&self.source[value]))
    }

    fn expression(&mut self, attr: &RawAttr) -> Option<Expr> {
        match &attr.value {
            Some(value) => self.expression_at(value.clone()),
            None => {
                self.findings.push(
                    attr.at,
                    DiagnosticKind::Expression,
                    format!("{} needs an expression", quoted(&attr.name)),
                );
                None
            }
        }
    }

    fn expression_at(&mut self, range: Range<usize>) -> Option<Expr> {
        let expr = self.parse(range)?;
        expr.node.collect_paths(&mut self.notes.paths);
        Some(expr)
    }

    /// Parse an expression without noting what it reads.
    fn parse(&mut self, range: Range<usize>) -> Option<Expr> {
        let names = Names {
            data: &self.allow.data,
            formatters: &self.allow.formatters,
            loops: &self.loops,
            state: &self.allow.state,
            max_depth: self.limits.expression_depth,
        };
        let site = self.notes.sites.len();
        match expr::parse(&self.source[range.clone()], names, site) {
            Ok(mut expr) => {
                self.notes.sites.push(range.start);
                self.notes.state.extend(expr.state_keys.drain(..));
                Some(expr)
            }
            Err((offset, kind, message)) => {
                self.findings.push(range.start + offset, kind, message);
                None
            }
        }
    }

    /// The component's attributes in its own order, defaults filled in.
    fn component_attrs(
        &mut self,
        raw: &RawElement,
        attrs: &Attrs<'a>,
        component: &Component,
        model: Option<&ModelBinding>,
    ) -> Vec<AttrValue> {
        for (name, _, attr) in &attrs.plain {
            if !component.attrs.iter().any(|known| known.name == *name) {
                self.unknown_attr(raw, attr);
            }
        }
        component
            .attrs
            .iter()
            .map(|known| {
                let modelled = component.model.as_ref() == Some(&known.name);
                let mut given = attrs.plain.iter().filter(|(name, ..)| *name == known.name);
                let source = if modelled && attrs.model.is_some() {
                    model.map(|model| AttrSource::Bound(Expr::state(&model.key, model.site)))
                } else {
                    given
                        .next()
                        .and_then(|(_, bound, attr)| self.attr_source(known, *bound, attr))
                };
                let source = source.unwrap_or_else(|| AttrSource::Fixed(known.default.clone()));
                if let Some((_, _, attr)) = given.next() {
                    self.findings.push(
                        attr.at,
                        DiagnosticKind::Attribute,
                        format!("{} is given twice", quoted(&known.name)),
                    );
                }
                AttrValue {
                    name: known.name.clone(),
                    kind: known.kind.clone(),
                    default: known.default.clone(),
                    source,
                }
            })
            .collect()
    }

    fn attr_source(&mut self, known: &Attr, bound: bool, attr: &RawAttr) -> Option<AttrSource> {
        if bound {
            let Some(range) = attr.value.clone() else {
                self.expression(attr);
                return None;
            };
            let expr = self.parse(range)?;
            // A component that says which fields it looks at depends on
            // those, not on the whole value it is handed.
            match (&known.reads, expr.node.data_path()) {
                (Some(fields), Some(path)) => {
                    let fields = fields.iter().map(|field| path.join(field));
                    self.notes.paths.extend(fields);
                }
                _ => expr.node.collect_paths(&mut self.notes.paths),
            }
            return Some(AttrSource::Bound(expr));
        }
        let text = self.value(attr);
        let value = match &known.kind {
            AttrKind::Text if text.len() > MAX_TEXT_BYTES => {
                Err(format!("takes at most {MAX_TEXT_BYTES} bytes of text"))
            }
            AttrKind::Text => Ok(Value::String(text)),
            AttrKind::Number => text
                .trim()
                .parse::<f64>()
                .ok()
                .and_then(Number::from_f64)
                .map(Value::Number)
                .ok_or_else(|| "takes a number".to_owned()),
            AttrKind::Bool => match text.as_str() {
                "" | "true" => Ok(Value::Bool(true)),
                "false" => Ok(Value::Bool(false)),
                _ => Err("takes `true` or `false`".to_owned()),
            },
            AttrKind::OneOf(values) if values.contains(&text) => Ok(Value::String(text)),
            AttrKind::OneOf(values) if values.is_empty() => {
                Err("has nothing to choose from here".to_owned())
            }
            AttrKind::OneOf(values) => {
                let more = if values.len() > NAMED_CHOICES {
                    ", …"
                } else {
                    ""
                };
                let named = &values[..values.len().min(NAMED_CHOICES)];
                Err(format!("takes one of {}{more}", named.join(", ")))
            }
            AttrKind::Options | AttrKind::Columns => serde_json::from_str(&text)
                .map_err(|_| {
                    format!(
                        "takes a list; write it as JSON, or as `:{}` from data",
                        known.name
                    )
                })
                .and_then(|value| match check_list(&known.kind, &value) {
                    Ok(()) => Ok(value),
                    Err(problem) => Err(format!("is not right: {problem}")),
                }),
            AttrKind::Json => Err(format!("takes data; write it as `:{}`", known.name)),
        };
        match value {
            Ok(value) => Some(AttrSource::Fixed(value)),
            Err(reason) => {
                self.findings.push(
                    attr.at,
                    DiagnosticKind::Attribute,
                    format!("{} {reason}", quoted(&attr.name)),
                );
                None
            }
        }
    }
}

/// End the open `v-if` chain, if any.
fn close(chain: &mut Vec<Branch>, nodes: &mut Vec<Node>) {
    if !chain.is_empty() {
        nodes.push(Node::Choice(std::mem::take(chain).into()));
    }
}

/// Whether `node` is a `v-else-if` or `v-else`.
fn continues_choice(node: &RawNode) -> bool {
    matches!(node, RawNode::Element(raw)
        if raw.attrs.iter().any(|attr| matches!(attr.name.as_str(), "v-else-if" | "v-else")))
}

/// `text` with every run of ASCII white space as one space. Done before
/// entities are decoded, so `&#32;` and `&nbsp;` stay.
fn condense(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = false;
    for c in text.chars() {
        if c.is_ascii_whitespace() {
            if !blank {
                out.push(' ');
            }
            blank = true;
        } else {
            out.push(c);
            blank = false;
        }
    }
    out
}

/// Drop the space the file's own line breaks leave at the ends of a text.
fn trim(run: &mut TextRun, start: bool, end: bool) {
    if start && let Some(TextPart::Literal(text)) = run.0.first_mut() {
        *text = text.trim_start_matches(' ').to_owned();
    }
    if end && let Some(TextPart::Literal(text)) = run.0.last_mut() {
        *text = text.trim_end_matches(' ').to_owned();
    }
    run.0
        .retain(|part| !matches!(part, TextPart::Literal(text) if text.is_empty()));
}
