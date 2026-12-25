//! Which elements a selector applies to.

use nana_ui_css::{Combinator, ComplexSelector, CompoundSelector, TypeSelector};

use crate::limits::MAX_SELECTOR_PARTS;

/// Number of a class name some selector mentions. Names no selector
/// mentions have none: they cannot change what matches.
pub(crate) type ClassId = u32;

/// One element on the way from the root of a template.
pub(crate) struct Level<'a> {
    pub tag: &'a str,
    /// Classes from `class`, sorted.
    pub fixed: &'a [ClassId],
    /// Classes from `:class`, sorted.
    pub bound: &'a [ClassId],
    /// Whether it may have any class at all: asks what could match some
    /// day instead of what does.
    pub any: bool,
}

impl Level<'_> {
    fn has(&self, class: ClassId) -> bool {
        self.any
            || self.fixed.binary_search(&class).is_ok()
            || self.bound.binary_search(&class).is_ok()
    }
}

/// Conditions on one element: a name and classes.
struct Part {
    tag: Option<String>,
    classes: Vec<ClassId>,
}

impl Part {
    fn new(
        compound: &CompoundSelector,
        class: &mut dyn FnMut(&str) -> ClassId,
    ) -> Result<Self, &'static str> {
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
        let mut classes: Vec<ClassId> = Vec::new();
        for name in &compound.classes {
            let id = class(name);
            if !classes.contains(&id) {
                classes.push(id);
            }
            if classes.len() > MAX_SELECTOR_PARTS {
                return Err("a selector can ask for at most 4 classes on one element");
            }
        }
        Ok(Self {
            tag: match &compound.type_sel {
                Some(TypeSelector::Tag(tag)) => Some(tag.clone()),
                Some(TypeSelector::Universal) | None => None,
            },
            classes,
        })
    }

    fn matches(&self, level: &Level<'_>) -> bool {
        self.tag.as_deref().is_none_or(|tag| tag == level.tag)
            && self.classes.iter().all(|class| level.has(*class))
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
    /// `class` gives the number of a class name.
    pub fn new(
        selector: &ComplexSelector,
        class: &mut dyn FnMut(&str) -> ClassId,
    ) -> Result<Self, &'static str> {
        if selector.rest.len() >= MAX_SELECTOR_PARTS {
            return Err("a selector can name at most 4 elements, one inside another");
        }
        let mut parts = vec![Part::new(&selector.head, class)?];
        let mut direct = Vec::new();
        for (combinator, compound) in &selector.rest {
            direct.push(match combinator {
                Combinator::Child => true,
                Combinator::Descendant => false,
                _ => return Err("sibling selectors are not available in templates"),
            });
            parts.push(Part::new(compound, class)?);
        }
        let subject = parts.pop().ok_or("selector is empty")?;
        let outer = direct.into_iter().zip(parts).rev().collect();
        Ok(Self { subject, outer })
    }

    pub fn reads_ancestors(&self) -> bool {
        !self.outer.is_empty()
    }

    /// The element name and one class the subject needs.
    pub fn subject(&self) -> (Option<&str>, Option<ClassId>) {
        (
            self.subject.tag.as_deref(),
            self.subject.classes.first().copied(),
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
