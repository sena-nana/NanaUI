//! A template's own style sheet: compiled when the template is parsed,
//! matched against its elements, and freed with it.
//!
//! The view layer's stylesheets (`nana_ui_runtime::view::Sheet`) are data a
//! compiler put in the executable, and resolving one keeps its results for
//! the life of the process. A plugin's styles come and go, so nothing here
//! goes through them: rules, composed layouts and their cache all belong to
//! the [`Styles`] value.

mod check;
mod select;

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

use nana_ui_core::StyleOp;
use nana_ui_css::syntax::parser::{
    Rule, StyleBlockItem, parse_component_values, parse_style_block, parse_stylesheet,
};
use nana_ui_css::syntax::selector::parse_selector_list;
use nana_ui_css::{
    CompileContext, ComponentValue, CssDiag, Declaration, Span, Specificity, VarScope,
    apply_style_ops, compile_declarations, expand_vars,
};
use nana_ui_runtime::LayoutStyle;

use crate::allow::AllowList;
use crate::diagnostic::{DiagnosticKind, Findings};
use crate::limits::{Limits, MAX_CLASSES, MAX_DECLARATIONS};

use select::Selector;
pub(crate) use select::{ClassId, Level};

/// Composed layouts kept per template. A `:class` built from data could
/// otherwise add one per value ever seen.
const MAX_CACHED_LAYOUTS: usize = 1024;

/// Starting layouts remembered per match. A host may give a component a
/// starting layout that changes all the time.
const MAX_CACHED_BASES: usize = 8;

/// The declarations of one rule that share an importance, in the order they
/// apply.
struct Block {
    ops: Vec<StyleOp>,
}

/// One selector of a rule.
struct Entry {
    selector: Selector,
    specificity: Specificity,
    /// Rule number: later wins between equals.
    rule: u32,
}

/// The blocks an element takes, lowest priority first. Two elements with
/// the same list and the same starting layout look the same.
pub(crate) type Matched = Arc<[u32]>;

/// Layouts composed so far: for a match, each starting layout met and what
/// it became. A control type has one starting layout, so the inner list
/// stays at a few entries.
type LayoutCache = HashMap<Matched, Vec<(Arc<LayoutStyle>, Arc<LayoutStyle>)>>;

#[derive(Default)]
pub(crate) struct Styles {
    /// Two per rule: its normal declarations, then its `!important` ones.
    blocks: Vec<Block>,
    /// For each rule, the first property that has no place inside a line of
    /// text, if it sets one.
    not_inline: Vec<Option<String>>,
    entries: Vec<Entry>,
    /// Entries by the class or element name their last part needs, so an
    /// element looks only at rules that could apply to it.
    by_class: Vec<Vec<u32>>,
    /// Numbers of the class names selectors mention.
    class_ids: HashMap<String, ClassId>,
    by_tag: HashMap<String, Vec<u32>>,
    anywhere: Vec<u32>,
    cache: Mutex<LayoutCache>,
}

impl Styles {
    /// Compile the `<style>` blocks of `source` found at `ranges`. What is
    /// refused goes to `findings`; the result is then not used.
    pub fn parse(
        source: &str,
        ranges: &[Range<usize>],
        allow: &AllowList,
        limits: &Limits,
        findings: &mut Findings,
    ) -> Self {
        let mut variables = VarScope::new();
        for (name, value) in &allow.variables {
            variables.set(name.clone(), value.clone());
        }
        let mut styles = Self::default();
        for range in ranges {
            let mut sheet = SheetReader {
                css: &source[range.clone()],
                base: range.start,
                variables: &variables,
                allow,
                limits,
                findings,
            };
            if !sheet.read(&mut styles) {
                // Refused and half read: nothing should match against it.
                return Self::default();
            }
        }
        styles
    }

    /// Whether what an element takes can depend on the elements around it.
    pub fn reads_ancestors(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.selector.reads_ancestors())
    }

    /// Whether any rule could apply to anything.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The blocks the last of `path` takes, `path` being its ancestors from
    /// the root and itself.
    ///
    /// Cascade order: every `!important` block after every normal one, then
    /// specificity, then file order. A rule counts once, at the highest
    /// specificity of its selectors that match.
    pub fn matching(&self, path: &[Level<'_>]) -> Matched {
        let Some(element) = path.last() else {
            return Arc::default();
        };
        let mut rules: Vec<(u32, Specificity)> = Vec::new();
        let candidates = self
            .candidates(element.tag, element.fixed)
            .chain(self.of_classes(element.bound));
        for entry in candidates.map(|at| &self.entries[at as usize]) {
            if entry.selector.matches(path) {
                rules.push((entry.rule, entry.specificity));
            }
        }
        rules.sort_unstable();
        // The last of a run is the rule's highest specificity.
        rules.reverse();
        rules.dedup_by_key(|(rule, _)| *rule);
        rules.sort_unstable_by_key(|(rule, specificity)| (*specificity, *rule));
        let important = |important: u32| {
            rules
                .iter()
                .map(move |(rule, _)| rule * 2 + important)
                .filter(|block| !self.blocks[*block as usize].ops.is_empty())
        };
        important(0).chain(important(1)).collect()
    }

    fn of_classes(&self, classes: &[ClassId]) -> impl Iterator<Item = u32> {
        classes
            .iter()
            .flat_map(|class| &self.by_class[*class as usize])
            .copied()
    }

    /// Selectors that could apply to an element with this name and classes.
    fn candidates(&self, tag: &str, classes: &[ClassId]) -> impl Iterator<Item = u32> {
        self.anywhere
            .iter()
            .chain(self.by_tag.get(tag).into_iter().flatten())
            .copied()
            .chain(self.of_classes(classes))
    }

    /// How many selectors [`Self::matching`] tries for an element. `any`
    /// when its classes come from data and could be any.
    pub fn tries(&self, tag: &str, classes: &[ClassId], any: bool) -> usize {
        if any {
            self.entries.len()
        } else {
            self.candidates(tag, classes).count()
        }
    }

    /// The numbers of the classes in `names`, sorted, and whether some were
    /// left out because there are too many.
    pub fn classes(&self, names: &str) -> (Vec<ClassId>, bool) {
        let mut cut = false;
        let mut seen: Vec<&str> = Vec::new();
        for name in names.split_whitespace() {
            if seen.contains(&name) {
                continue;
            }
            if seen.len() == MAX_CLASSES {
                cut = true;
                break;
            }
            seen.push(name);
        }
        let mut ids: Vec<ClassId> = seen
            .into_iter()
            .filter_map(|name| self.class_ids.get(name).copied())
            .collect();
        ids.sort_unstable();
        (ids, cut)
    }

    /// A property that could reach the last of `path` and has no place
    /// inside a line of text.
    pub fn not_inline(&self, path: &[Level<'_>]) -> Option<&str> {
        self.entries.iter().find_map(|entry| {
            let property = self.not_inline[entry.rule as usize].as_deref()?;
            entry.selector.matches(path).then_some(property)
        })
    }

    /// `base` with the matched blocks applied. The same pair of arguments
    /// gives the same shared layout, whichever element or instance asks.
    pub fn layout(&self, base: &Arc<LayoutStyle>, matched: &Matched) -> Arc<LayoutStyle> {
        if matched.is_empty() {
            return Arc::clone(base);
        }
        // Poisoning means a panic mid-insert elsewhere; the map is still a
        // valid cache.
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = cache.get(matched)
            && let Some((_, layout)) = known
                .iter()
                .find(|(from, _)| Arc::ptr_eq(from, base) || **from == **base)
        {
            return Arc::clone(layout);
        }
        let mut layout = LayoutStyle::clone(base);
        for block in matched.iter() {
            apply_style_ops(&mut layout, &self.blocks[*block as usize].ops);
        }
        let layout = Arc::new(layout);
        let room = cache.len() < MAX_CACHED_LAYOUTS;
        let known = match cache.get_mut(matched) {
            Some(known) => Some(known),
            None if room => Some(cache.entry(Arc::clone(matched)).or_default()),
            None => None,
        };
        if let Some(known) = known
            && known.len() < MAX_CACHED_BASES
        {
            known.push((Arc::clone(base), Arc::clone(&layout)));
        }
        layout
    }

    #[cfg(test)]
    pub fn cached(&self) -> usize {
        self.cache.lock().unwrap().len()
    }

    fn class_id(&mut self, name: &str) -> ClassId {
        if let Some(id) = self.class_ids.get(name) {
            return *id;
        }
        let id = self.by_class.len() as ClassId;
        self.by_class.push(Vec::new());
        self.class_ids.insert(name.to_owned(), id);
        id
    }

    fn index(&mut self, selector: Selector, specificity: Specificity, rule: u32) {
        let at = self.entries.len() as u32;
        let (tag, class) = selector.subject();
        match (class, tag) {
            (Some(class), _) => self.by_class[class as usize].push(at),
            (None, Some(tag)) => self.by_tag.entry(tag.to_owned()).or_default().push(at),
            (None, None) => self.anywhere.push(at),
        }
        self.entries.push(Entry {
            selector,
            specificity,
            rule,
        });
    }
}

/// Reads one `<style>` block into a [`Styles`].
struct SheetReader<'a> {
    css: &'a str,
    /// Where `css` starts in the file.
    base: usize,
    variables: &'a VarScope,
    allow: &'a AllowList,
    limits: &'a Limits,
    findings: &'a mut Findings,
}

impl SheetReader<'_> {
    fn refuse(&mut self, span: Span, message: impl Into<String>) {
        self.findings
            .push(self.base + span.start, DiagnosticKind::Style, message);
    }

    /// The engine only warns about some of what it ignores. A template is
    /// checked by whoever installs it, so here everything counts.
    fn report(&mut self, diags: Vec<CssDiag>) {
        for diag in diags {
            self.refuse(diag.span, diag.message);
        }
    }

    /// `false` once a limit is passed and reading should stop.
    ///
    /// The engine's own `parse_stylesheet` in `cascade` is not used: it
    /// expands nested rules, whose number can grow exponentially with the
    /// text. This reads the plain syntax tree, which cannot.
    fn read(&mut self, styles: &mut Styles) -> bool {
        let sheet = parse_stylesheet(self.css);
        self.report(sheet.diags);
        for rule in sheet.rules {
            let rule = match rule {
                Rule::Qualified(rule) => rule,
                Rule::At(rule) => {
                    self.refuse(
                        rule.span,
                        format!("`@{}` is not available in templates", short(&rule.name)),
                    );
                    continue;
                }
            };
            let number = (styles.blocks.len() / 2) as u32;
            if number as usize >= self.limits.style_rules {
                let limit = self.limits.style_rules;
                self.over(rule.span, format!("more than {limit} style rules"));
                return false;
            }
            let mut diags = Vec::new();
            let selectors = parse_selector_list(&rule.prelude, &mut diags);
            let items = parse_style_block(&rule.block, &mut diags);
            self.report(diags);
            for selector in selectors.iter().flat_map(|list| &list.0) {
                if styles.entries.len() >= self.limits.selectors {
                    let limit = self.limits.selectors;
                    self.over(selector.span, format!("more than {limit} selectors"));
                    return false;
                }
                match Selector::new(selector, &mut |name| styles.class_id(name)) {
                    Ok(checked) => styles.index(checked, selector.specificity(), number),
                    Err(reason) => self.refuse(selector.span, reason),
                }
            }
            if items.len() > MAX_DECLARATIONS {
                self.over(
                    rule.span,
                    format!("a rule has at most {MAX_DECLARATIONS} declarations"),
                );
                return false;
            }
            let mut not_inline = None;
            let mut normal = Vec::new();
            let mut important = Vec::new();
            for item in items {
                match item {
                    StyleBlockItem::Declaration(declaration) => {
                        if let Some(declaration) = self.declaration(declaration) {
                            if not_inline.is_none() && !check::fits_inline(&declaration) {
                                not_inline = Some(declaration.name.clone());
                            }
                            if declaration.important {
                                important.push(declaration);
                            } else {
                                normal.push(declaration);
                            }
                        }
                    }
                    StyleBlockItem::NestedRule(rule) => {
                        self.refuse(rule.span(), "nested rules are not available in templates");
                    }
                }
            }
            styles.not_inline.push(not_inline);
            for declarations in [normal, important] {
                let block = self.compile(&declarations);
                styles.blocks.push(block);
            }
        }
        true
    }

    fn over(&mut self, span: Span, message: String) {
        self.findings
            .push(self.base + span.start, DiagnosticKind::Limit, message);
    }

    /// A checked declaration with its variables replaced, or `None` when it
    /// is refused.
    fn declaration(&mut self, mut declaration: Declaration) -> Option<Declaration> {
        if let Err(reason) = check::property(&declaration.name) {
            self.refuse(declaration.name_span, reason);
            return None;
        }
        if let Some((span, name)) = check::unknown_variable(&declaration.value, self.allow) {
            self.findings.push(
                self.base + span.start,
                DiagnosticKind::UnknownVariable,
                format!("`{}` is not a variable the host provides", short(name)),
            );
            return None;
        }
        if let Some((span, name)) = check::role_name(&declaration.value) {
            self.findings.push(
                self.base + span.start,
                DiagnosticKind::UnknownVariable,
                format!("`{name}` is a colour of the theme; use a variable the host provides"),
            );
            return None;
        }
        if let Err((span, reason)) = check::written(&declaration.value) {
            self.refuse(span, reason);
            return None;
        }
        let mut diags = Vec::new();
        let expanded = expand_vars(&declaration.value, self.variables, false, &mut diags);
        self.report(diags);
        let expanded = expanded.ok()?;
        if let Err(reason) = check::expanded(&declaration.name, &expanded) {
            self.refuse(declaration.value_span, reason);
            return None;
        }
        declaration.value = expanded;
        Some(declaration)
    }

    fn compile(&mut self, declarations: &[Declaration]) -> Block {
        let mut diags = Vec::new();
        let compiled = compile_declarations(
            declarations,
            &VarScope::new(),
            None,
            &CompileContext::default(),
            &mut diags,
        );
        self.report(diags);
        Block { ops: compiled.ops }
    }
}

fn short(name: &str) -> &str {
    name.char_indices()
        .nth(40)
        .map_or(name, |(end, _)| &name[..end])
}

/// Check a host's value for a variable.
pub(crate) fn variable_value(value: &str) -> Result<Vec<ComponentValue>, String> {
    let mut diags = Vec::new();
    let values = parse_component_values(value, &mut diags);
    if let Some(diag) = diags.first() {
        return Err(diag.message.clone());
    }
    if values.iter().all(ComponentValue::is_whitespace) {
        return Err("it is empty".to_owned());
    }
    check::host_value(&values)?;
    Ok(values)
}
