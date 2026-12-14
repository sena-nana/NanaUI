//! What the scene's generic passes have to know about a record that is not
//! how it is drawn, each defined once.
//!
//! Ancestor state, projection, clip chains, paint order and groups keep
//! asking the same few questions of a record: do its children hang from
//! different visual branches, does its parent's overflow cut it, does it
//! bound the stacking of what mounts on it, is its record on the page, is it
//! `fixed`, does its clip chain leave its parent. Each answer is one of [`SceneTraits`]' bits, and the one place
//! that knows which component or style gives it is [`SceneTraits::of`]: a
//! triggered menu, a modal frame, a workspace resize handle are recognised
//! there and nowhere else in those passes.
//!
//! The bits are a function of the record alone, and are kept with it: the
//! scene holds each record as a [`KeptNode`], the record and its bits in one
//! allocation, so whoever holds the record holds its classification and
//! asking is one read. A `KeptNode` is made by classifying
//! ([`KeptNode::new`]) and its record is written only through
//! [`KeptNode::edit`], which classifies again: there is no way to leave the
//! bits behind the record. A delta wraps the record it was handed before it
//! compares it with the one it holds, so both sides answer the same way.
//!
//! Like the runtime's `NodeSpace`, only what a node's own record decides is
//! here: nothing a change above it could alter. It is a type of the scene's
//! own rather than more bits of `NodeSpace`: that one classifies a
//! `NodeRecord` (resolved style, the visual handle) for hit testing and
//! accessibility and never leaves the runtime, where this classifies the
//! extracted record (source style, the visual's paint output, the layout
//! result's clip parent), which the scene also takes from producers that are
//! no `UiWorld`.
//!
//! What draws a record goes on reading more of it than a bit says: where its
//! boxes are ([`super::placement::record_on_page`]), which child is a menu's
//! trigger, the boxes a modal frame cuts each child to (a pass that cuts to
//! them has to read them, and that they are there is all "it clips each
//! child differently" would say, so that is no bit). So does
//! [`super::ancestors::clip_link`], which names the node a clip chain hangs
//! from where [`SceneTraits::ESCAPES_CLIP`] only says that it is not the
//! parent.

use nana_ui_runtime::scene_contract::{ExtractedNode, WidgetFloatingOverlayKind};

/// The classification ([module docs](self)): a set of bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) struct SceneTraits(u16);

impl SceneTraits {
    /// Its children hang from different visual branches: some draw its own
    /// content, the rest hang from a surface it floats (a triggered menu:
    /// the trigger content against the items of the hanging surface). Its
    /// presentation layers are that surface's, not its own box's.
    pub(super) const SPLITS_CHILDREN: Self = Self(1 << 0);
    /// Its parent's overflow does not cut it, by its painter's own word
    /// (a workspace resize handle, which straddles the edge of the region
    /// it resizes).
    pub(super) const DROPS_PARENT_CLIP: Self = Self(1 << 1);
    /// It bounds the stacking of overlays mounted on it
    /// (`OverlayMount::NearestModal` resolves to it), so it owns the order
    /// of what it holds as a stacking context does (a modal frame).
    pub(super) const STACKING_BOUNDARY: Self = Self(1 << 3);
    /// Its record -- its component geometry, and so its primitives -- is in
    /// page coordinates rather than its own.
    pub(super) const ON_PAGE: Self = Self(1 << 4);
    /// `position: fixed`, by its source style.
    pub(super) const FIXED: Self = Self(1 << 5);
    /// It is not `fixed`, and takes clips and scroll from a node other than
    /// its parent (an absolute box escaping to the clip parent its layout
    /// result names).
    pub(super) const ESCAPES_CLIP: Self = Self(1 << 6);

    /// Its texture holds everything below it, by its custom render's own
    /// word (a vector rasterized whole).
    pub(super) const PAINTS_OVER_ALL: Self = Self(1 << 8);
    /// Its visual paints over what it holds in flow (an icon's glyph, over
    /// the markup it came from).
    pub(super) const PAINTS_OVER_FLOW: Self = Self(1 << 9);
    /// `absolute` or `fixed`, by its source style: out of the flow of what
    /// holds it, so a glyph that paints over its flow stops above it.
    pub(super) const OUT_OF_FLOW: Self = Self(1 << 10);

    /// What a record says of a glyph painting over what it holds.
    pub(super) const GLYPH: Self =
        Self(Self::PAINTS_OVER_ALL.0 | Self::PAINTS_OVER_FLOW.0 | Self::OUT_OF_FLOW.0);

    /// What keeps a node from taking what its parent hands a plain child
    /// ([`Self::inherits_plain`]).
    pub(super) const LEAVES_PARENT: Self =
        Self(Self::FIXED.0 | Self::ESCAPES_CLIP.0 | Self::DROPS_PARENT_CLIP.0);

    /// What `node`'s own record makes it: the one definition of every bit.
    /// A record the scene holds has this kept with it ([`KeptNode`]); this
    /// is for asking of one it does not hold yet.
    pub(super) fn of(node: &ExtractedNode) -> Self {
        let mut bits = 0;
        if let Some(paint) = node.widget_paint.as_deref() {
            if paint
                .floating_overlay
                .as_ref()
                .is_some_and(|overlay| overlay.kind == WidgetFloatingOverlayKind::TriggeredSurface)
            {
                bits |= Self::SPLITS_CHILDREN.0;
            }
            if paint.modal_frame.is_some() {
                bits |= Self::STACKING_BOUNDARY.0;
            }
            if paint
                .role
                .contains(nana_ui_runtime::scene_contract::VisualRole::READS_PAGE)
            {
                bits |= Self::ON_PAGE.0;
            }
            if paint
                .role
                .contains(nana_ui_runtime::scene_contract::VisualRole::REPLACES_FLOW_CONTENT)
            {
                bits |= Self::PAINTS_OVER_FLOW.0;
            }
        }
        if node
            .custom_render
            .as_ref()
            .is_some_and(|custom| custom.covers_subtree)
        {
            bits |= Self::PAINTS_OVER_ALL.0;
        }
        if node.source_style.layout.is_out_of_flow() {
            bits |= Self::OUT_OF_FLOW.0;
        }
        if node
            .source_style
            .painter
            .as_ref()
            .is_some_and(|painter| painter.painter().escapes_parent_clip())
        {
            bits |= Self::DROPS_PARENT_CLIP.0;
        }
        if node.source_style.layout.position == nana_ui_core::PositionSpec::Fixed {
            bits |= Self::FIXED.0;
        } else if node
            .extracted_layout
            .is_some_and(|layout| layout.clip_parent != node.parent)
        {
            // A record without a layout result hangs from its parent.
            bits |= Self::ESCAPES_CLIP.0;
        }
        Self(bits)
    }

    /// The bits of `mask` that `node` has.
    #[inline]
    pub(super) fn among(node: &KeptNode, mask: Self) -> Self {
        Self(node.traits.0 & mask.0)
    }

    /// Whether `node` has every bit of `bit`.
    #[inline]
    pub(super) fn has(node: &KeptNode, bit: Self) -> bool {
        node.traits.contains(bit)
    }

    /// Whether every bit of `other` is set.
    pub(super) const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether any bit of `mask` is set.
    pub(super) const fn intersects(self, mask: Self) -> bool {
        self.0 & mask.0 != 0
    }

    /// Whether a node so classified takes what its parent hands a plain
    /// child: it is laid out with it (not `fixed`), its clip chain hangs
    /// from it, and the parent's overflow cuts it.
    ///
    /// Only what its own classification decides: `self` has to say the
    /// node's [`Self::LEAVES_PARENT`] bits. That the node hangs from no
    /// other visual parent and that the parent has an answer to hand down
    /// are each caller's to ask. A triggered menu has none: what it places
    /// hangs from its surface, and its trigger content is folded from its
    /// own chain ([`UiScene::resolve_handed_down`], and the pass that builds
    /// the projection).
    pub(super) const fn inherits_plain(self) -> bool {
        !self.intersects(Self::LEAVES_PARENT)
    }
}

/// A record as the scene holds it: the record and its [`SceneTraits`], which
/// are always that record's ([module docs](self)).
///
/// It reads as the record it wraps. It cannot be written as one: the fields
/// are this module's, [`Self::new`] classifies and [`Self::edit`] classifies
/// again, so no pass can change a record and keep the bits of the old one.
///
/// # What may be read off a kept record's `source_style`
///
/// The Runtime hands a record back only when something the scene reads off
/// it changed. Of the fields only layout resolves, the scene reads off
/// `source_style.layout` exactly these, and the Runtime's list
/// (`record_style_read_differs` in `nana-ui-runtime`'s `world.rs`, and the
/// check beside it, `record_style_read` in `world/extraction.rs`) names
/// the same ones:
///
/// - `position`;
/// - `overflow_x` and `overflow_y`;
/// - whether `display` is `Inline`;
/// - the physical padding: `padding` and its four sides;
/// - of a sticky box, its insets (`offset_*`), its margins (`margin` and its
///   four sides) and its `logical_edges`.
///
/// Every other such field (sizes and their limits, gaps, alignment, flow,
/// grid, writing, `anchor`, the insets and margins of a box that is not
/// sticky) may be, in a kept record, what it was before the last write: the
/// box layout resolved them into is in `layout`, and that is what to read.
/// A pass that comes to read one of them off the record is reading a stale
/// value until the Runtime's list and its check name the field too; the
/// three change together. What paint reads off the style (borders, radii,
/// transforms, filters, opacity, how text breaks and aligns) is not such a
/// field: a write of one hands the node back.
///
/// The reads are not gathered behind one accessor. The scene reads the style
/// in some hundred and fifty places, most of them paint fields, and many
/// pass the whole `LayoutStyle` to a `nana-ui-core` helper
/// (`node_scene_transform`, `sticky_translation`, `overflow_clip_box`), so a
/// narrower view would have to be threaded through those too.
#[derive(Clone, Debug)]
pub(crate) struct KeptNode {
    node: ExtractedNode,
    traits: SceneTraits,
}

impl KeptNode {
    pub(super) fn new(node: ExtractedNode) -> Self {
        let traits = SceneTraits::of(&node);
        Self { node, traits }
    }

    /// The record's classification.
    #[inline]
    pub(super) fn traits(&self) -> SceneTraits {
        self.traits
    }

    /// Changes the record in place and classifies what `edit` left.
    pub(super) fn edit<R>(&mut self, edit: impl FnOnce(&mut ExtractedNode) -> R) -> R {
        let result = edit(&mut self.node);
        self.traits = SceneTraits::of(&self.node);
        result
    }
}

impl std::ops::Deref for KeptNode {
    type Target = ExtractedNode;

    fn deref(&self) -> &ExtractedNode {
        &self.node
    }
}

/// A record with its classification, borrowed: one the scene holds
/// ([`KeptNode::classified`]), or one a delta brings that the scene does not
/// hold yet ([`Self::of`]). A pass that compares two records' bits takes
/// these, so it cannot be handed one record and another's bits.
#[derive(Clone, Copy)]
pub(super) struct Classified<'a> {
    node: &'a ExtractedNode,
    traits: SceneTraits,
}

impl<'a> Classified<'a> {
    /// Classifies a record the scene does not hold.
    pub(super) fn of(node: &'a ExtractedNode) -> Self {
        Self {
            node,
            traits: SceneTraits::of(node),
        }
    }

    /// The record's classification.
    #[inline]
    pub(super) fn traits(self) -> SceneTraits {
        self.traits
    }
}

impl std::ops::Deref for Classified<'_> {
    type Target = ExtractedNode;

    fn deref(&self) -> &ExtractedNode {
        self.node
    }
}
