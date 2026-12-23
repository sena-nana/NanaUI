//! Which elements a selector applies to.

use nana_ui_css::{Combinator, ComplexSelector, CompoundSelector, TypeSelector};

/// One element on the way from the root of a template.
pub(crate) struct Level<'a> {
    pub tag: &'a str,
    /// Classes from `class`.
    pub fixed: &'a [String],
    /// Classes from `:class`, separated by spaces.
    pub bound: &'a str,
}

impl Level<'_> {
    pub fn classes(&self) -> impl Iterator<Item = &str> {
        self.fixed
            .iter()
            .map(String::as_str)
            .chain(self.bound.split_whitespace())
    }
}

/// Conditions on one element: a name and classes.
struct Part {
    tag: Option<String>,
    classes: Vec<String>,
}

impl Part {
    fn new(compound: &CompoundSelector) -> Result<Self, &'static str> {
        if compound.id.is_some() || !compound.extra_ids.is_empty() {
            return Err("`#id` selectors are not available in templates; use a class");
        }
        if !compound.attrs.is_empty() {
            return Err("attribute selectors are not available in templates; use a class");
        }
        if !compound.pseudos.is_empty() || compound.pseudo_element.is_some() {
            return Err("`:` selectors are not available in templates");
        }
        if compound.nesting {
            return Err("`&` is not available in templates");
        }
        Ok(Self {
            tag: match &compound.type_sel {
                Some(TypeSelector::Tag(tag)) => Some(tag.clone()),
                Some(TypeSelector::Universal) | None => None,
            },
            classes: compound.classes.clone(),
        })
    }

    fn matches(&self, level: &Level<'_>) -> bool {
        self.tag.as_deref().is_none_or(|tag| tag == level.tag)
            && self
                .classes
                .iter()
                .all(|class| level.classes().any(|found| found == class))
    }
}

/// A checked selector, read from the element outwards.
pub(super) struct Selector {
    subject: Part,
    /// Outer parts, nearest first, each with whether it must be the direct
    /// parent of the one before.
    outer: Vec<(bool, Part)>,
}

impl Selector {
    pub fn new(selector: &ComplexSelector) -> Result<Self, &'static str> {
        let mut parts = vec![Part::new(&selector.head)?];
        let mut direct = Vec::new();
        for (combinator, compound) in &selector.rest {
            direct.push(match combinator {
                Combinator::Child => true,
                Combinator::Descendant => false,
                _ => return Err("sibling selectors are not available in templates"),
            });
            parts.push(Part::new(compound)?);
        }
        let subject = parts.pop().ok_or("selector is empty")?;
        let outer = direct.into_iter().zip(parts).rev().collect();
        Ok(Self { subject, outer })
    }

    pub fn reads_ancestors(&self) -> bool {
        !self.outer.is_empty()
    }

    /// The element name and one class the subject needs.
    pub fn subject(&self) -> (Option<&str>, Option<&str>) {
        (
            self.subject.tag.as_deref(),
            self.subject.classes.first().map(String::as_str),
        )
    }

    /// Whether the last of `path` matches.
    ///
    /// Walks outwards keeping every level the parts so far could sit on, as
    /// bits: the cost is parts times depth, where trying one place at a time
    /// and backing out could take exponentially many tries. A path has at
    /// most [`HARD_TAG_DEPTH`](crate::limits::HARD_TAG_DEPTH) levels, far fewer
    /// than bits.
    pub fn matches(&self, path: &[Level<'_>]) -> bool {
        let Some((element, ancestors)) = path.split_last() else {
            return false;
        };
        if !self.subject.matches(element) {
            return false;
        }
        let mut places: u64 = 1 << ancestors.len().min(63);
        for (direct, part) in &self.outer {
            let reachable = if *direct {
                places >> 1
            } else {
                // Every level above the innermost place.
                (1u64 << (63 - places.leading_zeros())) - 1
            };
            places = 0;
            for (at, level) in ancestors.iter().enumerate() {
                if reachable & (1 << at) != 0 && part.matches(level) {
                    places |= 1 << at;
                }
            }
            if places == 0 {
                return false;
            }
        }
        true
    }
}
