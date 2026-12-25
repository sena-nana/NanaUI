//! Ceilings a file and its instances must stay under.

/// Deepest nesting of elements any configuration allows. Checking, building
/// and dropping a template recurse this deep and no deeper. Layout measures
/// some boxes more than once per level, so its time multiplies with depth:
/// the styles `style::check` accepts are tested to stay fast at this one.
pub(crate) const HARD_TAG_DEPTH: usize = 12;

/// Deepest expression any configuration allows.
pub(crate) const HARD_EXPRESSION_DEPTH: usize = 64;

/// Most text one node or attribute shows and one expression produces, in
/// bytes. Without it `a + a` over a long value grows as fast as the
/// expression nests.
pub(crate) const MAX_TEXT_BYTES: usize = 4 * 1024;

/// Most attributes on one element.
pub(crate) const MAX_ATTRIBUTES: usize = 64;

/// Most different classes on one element, `class` and `:class` each.
pub(crate) const MAX_CLASSES: usize = 32;

/// Most elements a selector names (`.a .b > .c` names three), and most
/// classes it wants of one.
pub(crate) const MAX_SELECTOR_PARTS: usize = 4;

/// Most declarations in one rule.
pub(crate) const MAX_DECLARATIONS: usize = 64;

/// Most selectors tried against elements while a file is checked, over all
/// of them.
pub(crate) const MAX_MATCHES: usize = 200_000;

/// Most local state names a host declares for one kind of template.
pub(crate) const MAX_STATE_KEYS: usize = 64;

/// Most local state one instance holds, in bytes of JSON.
pub(crate) const MAX_STATE_BYTES: usize = 64 * 1024;

/// Longest event name, in bytes.
pub(crate) const MAX_EVENT_NAME: usize = 64;

/// Most arguments of one event.
pub(crate) const MAX_EVENT_ARGS: usize = 8;

/// Most an event carries, over all its arguments, in bytes of JSON.
pub(crate) const MAX_EVENT_BYTES: usize = 16 * 1024;

/// Most options of a `Select` or `Segmented`.
pub(crate) const MAX_OPTIONS: usize = 500;

/// Most columns of a `Table`.
pub(crate) const MAX_COLUMNS: usize = 32;

/// Most rows of a `VirtualList`: reading them and their keys goes with their
/// number even though only the ones in view are built.
pub(crate) const MAX_VIRTUAL_ROWS: usize = 10_000;

/// Least and most height of a row of a `VirtualList`, in px.
pub(crate) const VIRTUAL_ROW_HEIGHT: std::ops::RangeInclusive<f64> = 16.0..=2_000.0;

/// Most rows of a `VirtualList` in view. It is never higher than this many,
/// so that what it builds has an end whatever height it is given.
pub(crate) const VIRTUAL_ROWS_IN_VIEW: usize = 100;

/// Most rows of a `VirtualList` that exist at a time: those in view, the
/// ones kept ready around them and one that holds the focus.
pub(crate) const VIRTUAL_ROWS_BUILT: usize = VIRTUAL_ROWS_IN_VIEW + 12;

/// Rows of a `VirtualList` that count as a binding for being kept track of.
pub(crate) const VIRTUAL_ROWS_PER_BINDING: usize = 8;

/// Bindings an instance may hold for every node it may show.
pub(crate) const BINDINGS_PER_NODE: usize = 4;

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
    /// Elements inside one another, the root counting as one. More than 12
    /// counts as 12.
    pub tag_depth: usize,
    /// Operators, accesses and brackets inside one another in one
    /// expression. More than 64 counts as 64.
    pub expression_depth: usize,
    /// Elements written in the file.
    pub elements: usize,
    /// Nodes one instance shows, rows of `v-for` included. It also bounds
    /// what an instance keeps besides nodes: four times as many bindings,
    /// which are conditions, loops, their rows, bound attributes and texts,
    /// events, their arguments and `v-model`s, a long expression counting as
    /// several.
    pub nodes: usize,
    /// Bytes of text one instance shows, text attributes included. A single
    /// text is cut at 4 KB.
    pub text_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            source_bytes: 256 * 1024,
            style_rules: 500,
            selectors: 2_000,
            tag_depth: HARD_TAG_DEPTH,
            expression_depth: 16,
            elements: 5_000,
            nodes: 5_000,
            text_bytes: 32 * 1024,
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
