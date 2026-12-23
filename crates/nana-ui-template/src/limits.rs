//! Ceilings a file and its instances must stay under.

/// Deepest nesting of elements any configuration allows. Checking, building
/// and dropping a template recurse this deep and no deeper. It also bounds
/// how far nested percentages multiply: with the ranges `style::check` sets,
/// boxes this deep are still finite, which the runtime insists on.
pub(crate) const HARD_TAG_DEPTH: usize = 32;

/// Deepest expression any configuration allows, for the same reason.
pub(crate) const HARD_EXPRESSION_DEPTH: usize = 64;

/// Most text one node shows and one expression produces, in bytes. Without
/// it `a + a` over a long value grows as fast as the expression nests.
pub(crate) const MAX_TEXT_BYTES: usize = 64 * 1024;

/// What a template may cost. Going over any of them is an error, never a
/// panic. The defaults suit a page-sized template; a slot shown a thousand
/// times over sets a small [`Self::nodes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Bytes of the whole file.
    pub source_bytes: usize,
    /// Style rules over every `<style>` block.
    pub style_rules: usize,
    /// Selectors over every rule: `.a, .b` is two.
    pub selectors: usize,
    /// Elements inside one another, the root counting as one. A larger value
    /// than the default, 32, counts as 32.
    pub tag_depth: usize,
    /// Operators, accesses and brackets inside one another in one
    /// expression. More than 64 counts as 64.
    pub expression_depth: usize,
    /// Elements written in the file.
    pub elements: usize,
    /// Nodes one instance shows, rows of `v-for` included.
    pub nodes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            source_bytes: 256 * 1024,
            style_rules: 500,
            selectors: 2_000,
            tag_depth: 32,
            expression_depth: 16,
            elements: 5_000,
            nodes: 5_000,
        }
    }
}

impl Limits {
    /// The same limits with the depths held under what is safe.
    pub(crate) fn bounded(self) -> Self {
        Self {
            tag_depth: self.tag_depth.min(HARD_TAG_DEPTH),
            expression_depth: self.expression_depth.min(HARD_EXPRESSION_DEPTH),
            ..self
        }
    }
}
