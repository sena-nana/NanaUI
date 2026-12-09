//! What a delta changed, said once per record as a set of bits, and what each
//! derived artifact of the scene reads of it.
//!
//! [`super::delta`] decides what a delta costs from two tables. A *fact
//! group* is what one consumer reads off a record: two records that agree in
//! it are the same to that consumer. Comparing the record the scene holds
//! with the one replacing it, group by group, gives a [`ChangeSet`]
//! ([`ChangeSet::between`]), and each derived artifact names the bits that
//! void it ([`reads`]). The delta gathers the sets of its records and what
//! its stages find, and sets an artifact aside exactly if its row meets what
//! was gathered.
//!
//! The bits are of five kinds, said at each:
//!
//! - a bit a row of [`reads`] names voids an artifact;
//! - a *rebuild-set* bit says which primitives are built again
//!   ([`ChangeSet::CONTENT`], [`ChangeSet::RECLASSIFIED`],
//!   [`ChangeSet::BAKED_OPACITY`]);
//! - an *output* bit goes into what the delta reports
//!   ([`ChangeSet::CLIP`]);
//! - a *stage* bit is not about a record but about what a later stage of
//!   the delta found ([`ChangeSet::STAGES`]);
//! - a *publication* bit is not about a record either, nor set by a pair of
//!   them: it says what the scene published, to whoever outside it keeps
//!   something made from it ([`ChangeSet::DRAWN`] and the bits after it).
//!   No row of the scene's own artifacts names one.
//!
//! What a delta gathered crosses the scene's boundary as it is, with the
//! publication bits beside it ([`super::changes`]): a painter or a host
//! reads the same bits the scene decided by, through rows of its own
//! ([`reads::DRAWN`], [`reads::PRESENTATION_RESTARTED`],
//! [`reads::PROJECTION`]).
//!
//! The rows say when an artifact is *dropped*, and nothing beside them
//! voids one a delta holds: the projection tables carry no key. A
//! condition missing from their row leaves tables that are not the ones a
//! fresh build makes, which the audit of kept tables
//! ([`super::UiScene::audit_retained_projection`]) reads at the end of
//! every delta and presentation.
//!
//! The fact groups read a record through [`Read`] and nothing else, and what
//! the scene holds beside the pair through [`Context`], which answers by
//! name and hands no record out. What the two expose is the list of what a
//! delta's classification may depend on; a judgement that needs another
//! field of a record's style needs a read added there first.
//!
//! Four of the reads are wider than a field, each because the comparison it
//! stands for in `apply_delta` was: [`Read::same_style_but_opacity`] and
//! [`Read::same_but_placement`] compare a whole style and a whole record,
//! and [`Read::sticky_writing`] reads `dir` and `writing_mode` as the style
//! writes them, where what a sticky box is placed by is the resolved writing
//! context ([`Read::sticky_context`]). A value they see that no consumer
//! reads sets a bit once more than it had to; none of them can leave a bit
//! unset that a narrower read would set.

use super::*;

/// What changed ([module docs](self)).
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct ChangeSet(u32);

macro_rules! bits {
    ($($(#[$doc:meta])* $name:ident = $shift:literal;)*) => {
        impl ChangeSet {
            $($(#[$doc])* pub(super) const $name: Self = Self(1 << $shift);)*
            const NAMES: &'static [(Self, &'static str)] =
                &[$((Self::$name, stringify!($name))),*];
        }
    };
}

bits! {
    /// Where the record stands among the others: its parent, its children,
    /// its boxes, the frame they are measured from, its scroll offset.
    PLACEMENT = 0;
    /// What places and projects the record's own primitives.
    OWN_PROJECTION = 1;
    /// What the record hands whatever it holds, whether or not it holds
    /// anything. In no row: it is read through [`Self::HANDS_DOWN`].
    HANDED = 2;
    /// The record holds something, and what that inherits changed: its own
    /// projection or what it hands down.
    HANDS_DOWN = 3;
    /// As [`Self::HANDS_DOWN`], and the change is one that moves a
    /// descendant's projected transform, so its culling bounds.
    HANDS_DOWN_TRANSFORM = 4;
    /// Output bit: what the record's clip chain is made from, which is
    /// what puts it in [`SceneDelta::clips`]. In no row.
    ///
    /// Nothing in this repository reads which records are in that list
    /// but tests: no painter and no host. One tool reads its length:
    /// `perf/micro/stack-depth` prints it, beside the lengths of the
    /// other lists, under `PRINT_COUNTERS`. A record the scene did not
    /// hold is given the bit ([`Self::added`]) because the comparison
    /// before the table put every added record in the list; with no
    /// reader to say whether an added record belongs there, no test holds
    /// that it does.
    CLIP = 5;
    /// Whether the record clips at all.
    CLIP_PRESENCE = 6;
    /// Where the record hangs in the document and in the clip chain.
    HIERARCHY = 7;
    /// What the record puts into the paint-order keys under it.
    ///
    /// [`Self::between`] sets it for one thing more, which is in no key:
    /// a box that fades its scroll edges coming to compose what it holds
    /// at no opacity, or coming back from it
    /// (`Read::fades_what_is_not_shown`). Every bit is taken, so that one
    /// rides here for the row that drops the culling index
    /// ([`reads::CULLING_INDEX`]), and the order is sorted again for it
    /// with nothing to move.
    STACKING = 8;
    /// Rebuild-set bit: which branch the record's children hang from, or
    /// whether it bounds their stacking. What hangs under it is built
    /// again. In no row.
    RECLASSIFIED = 9;
    /// Whether the record may be composed as a group.
    GROUP_CANDIDACY = 10;
    /// What a group draws its edge with, of a record that is or was or is
    /// moved as one.
    GROUP_STYLE = 11;
    /// Which scrollers a sticky box at or under the record is bound to.
    STICKY_BINDING = 12;
    /// The boxes a sticky box under the record sticks within.
    STICKY_GEOMETRY = 13;
    /// The record's scroll offset.
    SCROLL = 14;
    /// Rebuild-set bit: what the record's descendants bake into their
    /// primitives, the opacity it hands them and the branch they hang
    /// from, and whether they have any: a glyph at or above the record
    /// that paints over what it holds. They are built again. In no row.
    BAKED_OPACITY = 15;
    /// Whether the record has a painter.
    ///
    /// [`Self::between`] sets it for one thing more, which is no painter:
    /// the style's transform of a surface that floats changing under a
    /// transform presented for it, which moves the fixed boxes the surface
    /// holds. Every bit is taken, and this one is read for what that
    /// needs and no more: the culling index ([`reads::CULLING_INDEX`]) and
    /// the projection tables are dropped, and the damage is the page.
    PAINTER_PRESENCE = 16;
    /// What the projection tables hold of the record beside its place: its
    /// opacity, what kinds of primitive it owns.
    PROJECTED = 17;
    /// Rebuild-set bit: what the record paints. Its primitives are built
    /// again. In no row: a rebuild says what it changed by the stage bits.
    CONTENT = 18;
    /// The scene did not hold the record.
    ADDED = 19;
    /// The scene held the record and holds it no more.
    REMOVED = 20;
    /// The record was not extracted again: the runtime sent where it moved
    /// ([`Self::moved`]).
    MOVED = 21;
    /// Stage: a rebuild changed which primitives there are.
    PRIMITIVE_STRUCTURE = 22;
    /// Stage: a box scrolled under a projection, where no offset moves the
    /// bounds of what it holds. The culling index is dropped where this is
    /// found as well as by its row. It does not have to be: a record whose
    /// scroll offset changed has already made the damage inexact before
    /// anything is written, so nothing between here and the row reads the
    /// index, and dropping it only there gives every delta of the suite
    /// the same output. It stays where it was.
    SCROLL_PROJECTIVE = 24;
    /// Stage: a primitive was built again.
    REBUILT = 25;
    /// Publication: what every primitive is drawn with changed, with no
    /// record written: the corner shape, the focus ring, the effect tokens.
    SCENE_STYLE = 23;
    /// Publication: a primitive's kind was written from outside a delta.
    PRIMITIVE_WRITTEN = 26;
    /// Publication: presenting the inline objects moved a primitive.
    INLINE_PRESENTED = 27;
    /// Publication: what the scene draws is not what it drew, whatever the
    /// reason beside this bit. Set wherever a new instance is published
    /// ([`UiScene::drawn_content_changed`]) and nowhere else.
    DRAWN = 28;
    /// Publication: what is presented over unchanged content changed in a
    /// way no damage describes ([`UiScene::presentation_changed`]).
    PRESENTED = 29;
    /// Publication: as [`Self::PRESENTED`], and what a layer, a pending
    /// promotion or a group presents moved what the nodes under it inherit.
    PRESENTED_PROJECTION = 30;
    /// Publication: the surface generation is another.
    SURFACE = 31;
}

impl ChangeSet {
    pub(super) const EMPTY: Self = Self(0);
    /// Every bit, named or not: what a reader with nothing to measure from
    /// is told.
    pub(super) const ALL: Self = Self(u32::MAX);
    /// How many bits a set has room for.
    pub(super) const WIDTH: usize = u32::BITS as usize;

    pub(super) const fn bits(self) -> u32 {
        self.0
    }

    pub(super) const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    pub(super) const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The bits a stage of the delta reports, rather than a pair of records.
    pub(super) const STAGES: Self = Self::PRIMITIVE_STRUCTURE
        .or(Self::SCROLL_PROJECTIVE)
        .or(Self::REBUILT);

    pub(super) const fn or(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(super) const fn intersects(self, mask: Self) -> bool {
        self.0 & mask.0 != 0
    }

    pub(super) fn insert(&mut self, bits: Self) {
        self.0 |= bits.0;
    }

    #[inline]
    fn when(&mut self, bit: Self, changed: bool) {
        if changed {
            self.insert(bit);
        }
    }
}

impl std::ops::BitOr for ChangeSet {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        self.or(other)
    }
}

impl std::fmt::Debug for ChangeSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set()
            .entries(
                Self::NAMES
                    .iter()
                    .filter(|(bit, _)| self.intersects(*bit))
                    .map(|(_, name)| name),
            )
            .finish()
    }
}

/// What voids each derived artifact: the bits whose presence in a delta
/// means the artifact the scene held before it is not the one it would build
/// after it.
///
/// A set names the changes that *drop* the artifact, and the delta drops it
/// exactly if the set meets what it changed. The culling index is also
/// patched in place by a delta that keeps it, and how is not said here. Nor
/// is what a presentation publishes: that tells a painter to draw again,
/// and voids nothing a delta holds.
pub(super) mod reads {
    use super::ChangeSet as C;

    /// The document order of the nodes.
    pub(in super::super) const NODE_ORDER: C = C::HIERARCHY.or(C::ADDED).or(C::REMOVED);
    /// The primitives sorted again as a whole.
    pub(in super::super) const PAINT_ORDER: C = NODE_ORDER.or(C::STACKING);
    /// Where records stand: a term of the projection tables' row.
    pub(in super::super) const PLACED: C = C::PLACEMENT.or(C::MOVED).or(C::REMOVED);
    /// The extended-colour answer.
    pub(in super::super) const EXTENDED_COLOR: C = C::REBUILT.or(C::REMOVED);
    /// The frame plan.
    pub(in super::super) const FRAME_PLAN: C = PAINT_ORDER.or(C::PRIMITIVE_STRUCTURE);
    /// The culling index.
    pub(in super::super) const CULLING_INDEX: C =
        FRAME_PLAN.or(C::PAINTER_PRESENCE).or(C::SCROLL_PROJECTIVE);
    /// Read outside the scene: what it draws. A batch recorded from the
    /// scene, pixels painted from it, a list made of what its primitives
    /// name are what they were while nothing here happened.
    pub(in super::super) const DRAWN: C = C::DRAWN;
    /// Read outside the scene: presentation restarted in a way no damage
    /// describes, so pixels kept from before are no base to repaint onto.
    pub(in super::super) const PRESENTATION_RESTARTED: C = C::PRESENTED;
    /// Read outside the scene: an answer made from where its nodes stand,
    /// how they are transformed and what clips them. Every delta that
    /// writes or removes a record is in it, whatever the record changed,
    /// because that is what such an answer was derived again for before
    /// the bits crossed the boundary; a row that names fewer of them is a
    /// narrower promise, to be made one reader at a time.
    pub(in super::super) const PROJECTION: C = C::DRAWN.or(C::PRESENTED_PROJECTION);
    /// The projection tables.
    pub(in super::super) const PROJECTION_TABLES: C = PLACED
        .or(PAINT_ORDER)
        .or(C::OWN_PROJECTION)
        .or(C::HANDS_DOWN)
        .or(C::HANDS_DOWN_TRANSFORM)
        .or(C::CLIP_PRESENCE)
        .or(C::GROUP_CANDIDACY)
        .or(C::GROUP_STYLE)
        .or(C::STICKY_BINDING)
        .or(C::STICKY_GEOMETRY)
        .or(C::PAINTER_PRESENCE)
        .or(C::PROJECTED);
}

mod read {
    use super::super::*;

    /// A record, as the fact groups may read it: the field is private to
    /// this module, so a fact group reads what is listed here and nothing
    /// else of the record's style.
    #[derive(Clone, Copy)]
    pub(in super::super) struct Read<'a> {
        node: &'a KeptNode,
    }

    /// What the scene holds beside the two records, as a fact group may ask
    /// of it: by these names, never a record. Each is asked when a fact
    /// group gets to it.
    pub(in super::super) struct Context<'a> {
        scene: &'a UiScene,
        id: StableNodeId,
        baked_before: bool,
    }

    impl<'a> Context<'a> {
        /// Of the scene as it holds the record `id` is replacing.
        pub(in super::super) fn of(scene: &'a UiScene, id: StableNodeId) -> Self {
            Self {
                scene,
                id,
                baked_before: false,
            }
        }

        /// In a delta that has already replaced a record whose descendants
        /// bake something else for it: the scene holds that record as it
        /// is now, not as it was.
        pub(in super::super) fn after_baking(self, baked_before: bool) -> Self {
            Self {
                baked_before,
                ..self
            }
        }

        /// A record replaced earlier in the delta changed what the boxes
        /// under it bake, so the scene no longer says what a box that then
        /// leaves it was handed.
        pub(in super::super) fn baked_before(&self) -> bool {
            self.baked_before
        }

        /// Whether a glyph above a box that hangs from `parent` paints over
        /// it: a vector drawn as a texture, and an icon over what is in
        /// flow under it. `None` where the parents run out of the records
        /// the scene holds before they reach a root: one was removed, or
        /// is not written yet.
        pub(in super::super) fn glyphs_above(
            &self,
            parent: Option<StableNodeId>,
        ) -> Option<(bool, bool)> {
            glyphs_above(&self.scene.nodes, parent)
        }

        /// A sticky box at or under the node is bound to it.
        pub(in super::super) fn sticky_dependents(&self) -> bool {
            self.scene.sticky_nodes.has_dependents(self.id)
        }

        /// The node owns no primitive.
        pub(in super::super) fn paints_nothing(&self) -> bool {
            self.scene.node_primitive_count(self.id) == 0
        }

        /// Something presents a transform for `surface`, a record that
        /// floats a surface, and it hangs a fixed box under it
        /// ([`UiScene::presents_a_transform_over_a_fixed_box`]).
        pub(in super::super) fn presents_a_transform_over_a_fixed_box(
            &self,
            surface: Read<'_>,
        ) -> bool {
            self.scene
                .presents_a_transform_over_a_fixed_box(self.id, surface.node)
        }

        /// A motion composes the node as a group.
        pub(in super::super) fn group_motion(&self) -> bool {
            self.scene.nodes.opacity_motion.contains(&self.id)
                || self.scene.nodes.filter_motion.contains(&self.id)
        }
    }

    type Visual = Option<nana_ui_runtime::scene_contract::VisualParent>;

    impl<'a> Read<'a> {
        pub(in super::super) fn of(node: &'a KeptNode) -> Self {
            Self { node }
        }

        fn style(self) -> &'a nana_ui_core::LayoutStyle {
            &self.node.source_style.layout
        }

        // The record beside its style.

        pub(in super::super) fn parent(self) -> Option<StableNodeId> {
            self.node.parent
        }

        /// The children, held so that the same list is the same at once.
        pub(in super::super) fn children(self) -> impl PartialEq + 'a {
            &self.node.children
        }

        pub(in super::super) fn holds(self) -> bool {
            !self.node.children.is_empty()
        }

        pub(in super::super) fn layout(self) -> LayoutBox {
            self.node.layout
        }

        /// The local box and the frame it is measured from.
        pub(in super::super) fn local_frame(self) -> impl PartialEq + 'a {
            (self.node.local_layout, self.node.layout_frame)
        }

        /// The layout result that published the record.
        pub(in super::super) fn result(self) -> impl PartialEq + 'a {
            self.node.extracted_layout
        }

        pub(in super::super) fn sticky_boxes(self) -> impl PartialEq + 'a {
            self.node.extracted_layout.map(|layout| layout.sticky_boxes)
        }

        pub(in super::super) fn scroll_metrics(self) -> impl PartialEq + 'a {
            self.node
                .extracted_layout
                .and_then(|layout| layout.scroll_metrics)
        }

        pub(in super::super) fn clip_link(self) -> Option<StableNodeId> {
            clip_link(self.node)
        }

        pub(in super::super) fn scroll_offset(self) -> impl PartialEq + 'a {
            self.node.scroll_offset
        }

        pub(in super::super) fn visual_parents(self) -> (Visual, Visual) {
            (self.node.visual_parent, self.node.overlay_visual_parent)
        }

        pub(in super::super) fn z_index(self) -> i32 {
            self.node.z_index
        }

        pub(in super::super) fn focused(self) -> bool {
            self.node.focused
        }

        pub(in super::super) fn has_painter(self) -> bool {
            self.node.custom_paint.is_some()
        }

        /// Which kinds of primitive the record owns, beside a painter's.
        pub(in super::super) fn owns(self) -> [bool; 3] {
            [
                self.node.custom_render.is_some(),
                self.node.widget_paint.is_some(),
                self.node
                    .text
                    .as_ref()
                    .is_some_and(|text| !text.value.is_empty()),
            ]
        }

        pub(in super::super) fn has(self, bit: SceneTraits) -> bool {
            SceneTraits::has(self.node, bit)
        }

        /// The bits of `mask` the record has.
        pub(in super::super) fn among(self, mask: SceneTraits) -> SceneTraits {
            SceneTraits::among(self.node, mask)
        }

        /// The clip the record's component cuts what it holds to.
        pub(in super::super) fn component_clip(self) -> impl PartialEq + 'a {
            inherited_component_clip(self.node)
        }

        pub(in super::super) fn scrollbar_chrome(self) -> bool {
            has_scrollbar_chrome(self.node)
        }

        /// What a sticky box resolves its edges against, to the bit.
        pub(in super::super) fn sticky_context(self) -> impl PartialEq + 'a {
            (
                self.node.style.font_size.to_bits(),
                self.node.style.writing_context(),
            )
        }

        /// Whether the record stands where the runtime says it moved to,
        /// under the same result: a move that moves nothing.
        pub(in super::super) fn stands_at(self, to: &ExtractedMove) -> bool {
            let bits = |layout: &LayoutBox| {
                [layout.x, layout.y, layout.width, layout.height].map(f32::to_bits)
            };
            bits(&self.node.local_layout) == bits(&to.local_layout)
                && self.node.layout_frame == to.layout_frame
                && self.same_result_as(to)
        }

        /// Whether the result that published the record is the one the
        /// move comes under.
        // Inlined with `UiScene::record_changed`, for the same readings.
        #[inline(always)]
        pub(in super::super) fn same_result_as(self, to: &ExtractedMove) -> bool {
            self.node.extracted_layout == to.extracted_layout
        }

        /// Whether the record's box is the size the move gives it.
        pub(in super::super) fn same_size_as(self, to: &ExtractedMove) -> bool {
            self.node.layout.width.to_bits() == to.layout.width.to_bits()
                && self.node.layout.height.to_bits() == to.layout.height.to_bits()
        }

        /// Whether `self` is `other` in everything but where its box
        /// stands: the whole record, as `moved_in_place` compares it.
        pub(in super::super) fn same_but_placement(self, other: Self) -> bool {
            self.node.eq_ignoring_placement(other.node)
        }

        // The record's style.

        pub(in super::super) fn position(self) -> nana_ui_core::PositionSpec {
            self.style().position
        }

        pub(in super::super) fn is_sticky(self) -> bool {
            self.style().position == nana_ui_core::PositionSpec::Sticky
        }

        pub(in super::super) fn overflow(self) -> impl PartialEq + 'a {
            (self.style().overflow_x, self.style().overflow_y)
        }

        /// Whether the record's own style clips: an overflow or a path.
        pub(in super::super) fn own_clip(self) -> bool {
            let style = self.style();
            style.overflow_x.clips() || style.overflow_y.clips() || style.paint.clip_path.is_some()
        }

        /// The transform as it is written, whole.
        pub(in super::super) fn transforms(self) -> impl PartialEq + 'a {
            &self.style().transforms
        }

        /// What of the written transform opens or closes a 3D context for
        /// what the record holds.
        pub(in super::super) fn perspective(self) -> impl PartialEq + 'a {
            let transforms = &self.style().transforms;
            (
                self.style().fails_closed_3d_context(),
                &transforms.css_perspective,
                &transforms.perspective_origin,
                &transforms.backface_visibility,
            )
        }

        pub(in super::super) fn has_perspective(self) -> bool {
            self.style().transforms.css_perspective.is_some()
        }

        /// The scene transform the record's style and box give, read either
        /// way a 3D context can be closed above it. Everything a transform
        /// turns on that is neither the written transform nor the box (the
        /// border and padding a content-box pivot is inset by, the font size
        /// its lengths resolve against) is in here and nowhere else.
        pub(in super::super) fn scene_transforms(self) -> [AffineTransform; 2] {
            [false, true].map(|blocks_3d| {
                node_scene_transform(self.style(), self.node.layout, blocks_3d, None)
            })
        }

        /// [`Self::scene_transforms`] of a box turned about its content box,
        /// which is the box whose pivot its box does not say.
        pub(in super::super) fn content_box_turn(self) -> Option<[AffineTransform; 2]> {
            let transforms = &self.style().transforms;
            (!transforms.is_shared_default() && transforms.transform_box.uses_content_box())
                .then(|| self.scene_transforms())
        }

        pub(in super::super) fn opacity_bits(self) -> Option<u32> {
            self.style().opacity.map(f32::to_bits)
        }

        pub(in super::super) fn translucent(self) -> bool {
            is_translucent(self.node)
        }

        /// Whether the record fades its scroll edges and composes what it
        /// holds at no opacity. Between that and an opacity of one no
        /// record is translucent, and still the group does more than fade
        /// on one side only: what it holds is culled on the other
        /// ([`OpacityGroup::is_edge_fade_only`]).
        pub(in super::super) fn fades_what_is_not_shown(self) -> bool {
            has_scroll_edge_fade(self.node) && local_opacity(self.node) <= 0.0
        }

        pub(in super::super) fn group_candidate(self) -> bool {
            may_be_dest_group(self.node)
        }

        pub(in super::super) fn edge_fade(self) -> bool {
            has_scroll_edge_fade(self.node)
        }

        /// What the record itself says of a glyph painting over what it
        /// holds: that it is a vector drawn as a texture, and whether an
        /// icon above stops at it, with which answer.
        pub(in super::super) fn paints_over(self) -> (bool, Option<bool>) {
            // Read off the record's classification, where it is defined.
            (
                rasterized_svg_decides(self.node).is_some(),
                icon_visual_decides(self.node),
            )
        }

        /// The opacity the record multiplies into what it holds, which is
        /// none while the scene composes it as a group.
        pub(in super::super) fn handed_opacity(self, context: &Context<'_>) -> u32 {
            inherited_opacity(&context.scene.nodes, self.node).to_bits()
        }

        /// What of the record's paint style is in a paint-order key.
        pub(in super::super) fn paint_order(self) -> impl PartialEq + 'a {
            let paint = &self.style().paint;
            (
                paint.filter.filter(|filter| !filter.is_identity()),
                paint.mix_blend,
                self.style().creates_paint_stacking_context(),
            )
        }

        /// What a group draws its edge with.
        pub(in super::super) fn group_style(self) -> impl PartialEq + 'a {
            let style = self.style();
            let paint = &style.paint;
            (
                (style.overflow_x, style.overflow_y),
                style.border_radius.map(f32::to_bits),
                style.border_width.map(f32::to_bits),
                &style.border_sides,
                &paint.border_radii,
                &paint.filter,
                &paint.wide_filter_blur,
                &paint.mix_blend,
                &paint.clip_path,
                &paint.box_shadows,
                &paint.scroll_edge_fade,
            )
        }

        /// What places a sticky box that its box does not say.
        pub(in super::super) fn sticky_edges(self) -> impl PartialEq + 'a {
            let style = self.style();
            (
                (
                    &style.offset_top,
                    &style.offset_right,
                    &style.offset_bottom,
                    &style.offset_left,
                ),
                (
                    &style.margin,
                    &style.margin_top,
                    &style.margin_right,
                    &style.margin_bottom,
                    &style.margin_left,
                ),
                &style.logical_edges,
            )
        }

        /// What a sticky box's edges are resolved in, as its style writes
        /// it: wider than [`Self::sticky_context`], which is what resolving
        /// them reads.
        pub(in super::super) fn sticky_writing(self) -> impl PartialEq + 'a {
            (
                self.style().dir,
                self.style().writing_mode,
                self.node.style.font_size,
            )
        }

        /// Whether the two styles are the same but for their opacity: the
        /// whole style, as `inherited_layout_changed` compares it.
        pub(in super::super) fn same_style_but_opacity(self, other: Self) -> bool {
            let (a, b) = (
                &self.node.source_style.layout,
                &other.node.source_style.layout,
            );
            Arc::ptr_eq(a, b) || a.eq_ignoring_opacity(b)
        }
    }
}

pub(super) use read::{Context, Read};

impl ChangeSet {
    /// A record the scene did not hold.
    pub(super) fn added(new: Read<'_>) -> Self {
        let mut set = Self::ADDED
            .or(Self::PLACEMENT)
            .or(Self::HIERARCHY)
            .or(Self::STICKY_BINDING)
            .or(Self::CLIP)
            .or(Self::CONTENT);
        set.when(Self::HANDS_DOWN.or(Self::HANDS_DOWN_TRANSFORM), new.holds());
        set.when(Self::CLIP_PRESENCE, new.own_clip());
        set.when(Self::GROUP_CANDIDACY, new.group_candidate());
        set
    }

    /// What the runtime sending where a record moved, in place of the
    /// record, changes of the one the scene holds: nothing, if it stands
    /// there already under the same result.
    ///
    /// The record is the one held but for its box and its result, so the
    /// move says less than a pair of records would. Where it stands is
    /// [`Self::MOVED`], not [`Self::PLACEMENT`]: what it holds moves with
    /// it unextracted, which is why a move also advances the attribute
    /// epoch and a placement does not. Its clip chain is made from its
    /// box, so it is reported ([`Self::CLIP`]). It paints what it painted,
    /// in its own coordinates, unless its size or the result that
    /// publishes it is another ([`Self::CONTENT`]). And what sticks under
    /// it has other boxes to stick within if its result is another: the
    /// whole result is compared, wider than the boxes
    /// [`Self::between`] reads for the same bit.
    ///
    /// A result may also name another clip parent. A move has never said
    /// so ([`Self::HIERARCHY`], [`Self::OWN_PROJECTION`]), and does not
    /// here: the runtime extracts a box again when its result changes, and
    /// no move it sends comes under another.
    pub(super) fn moved(old: Read<'_>, to: &ExtractedMove, context: &Context<'_>) -> Self {
        if old.stands_at(to) {
            return Self::EMPTY;
        }
        let mut set = Self::MOVED.or(Self::CLIP);
        let result = !old.same_result_as(to);
        set.when(Self::STICKY_GEOMETRY, result && context.sticky_dependents());
        set.when(Self::CONTENT, result || !old.same_size_as(to));
        set
    }

    /// Whether a glyph at or above the record paints over what it holds
    /// with another answer than before: asked of the records above, and so
    /// only of a pair that says another thing of it or hangs from another
    /// parent, out of the way of every other pair.
    #[cold]
    #[inline(never)]
    fn painted_over_another(
        old: Read<'_>,
        new: Read<'_>,
        context: &Context<'_>,
        parent: bool,
    ) -> bool {
        let handed = |record: Read<'_>| {
            let own = record.paints_over();
            let (vector, icon) = context.glyphs_above(record.parent())?;
            Some((own.0 || vector, own.1.unwrap_or(icon)))
        };
        let handed = (handed(old), handed(new));
        handed.0.is_none() || handed.0 != handed.1 || (parent && context.baked_before())
    }

    /// What differs between the record the scene holds and the one
    /// replacing it, fact group by fact group.
    ///
    /// What several groups read is compared once, first; each group is then
    /// the comparisons it reads, and a comparison only one group reads is
    /// made where that group gets to it.
    ///
    /// # Where a new term goes
    ///
    /// This runs for every record a delta replaces, and what it costs
    /// follows what is inlined into it. Twice a term written here as a
    /// plain method of [`Context`] cost every edit of the edit benchmarks
    /// about 1% in instructions (+0.8% to +1.2% over four pages) on pages
    /// where the term was never true and its body never ran: a walk of
    /// the ancestors once (`glyphs_above`), and a test of the boxes a
    /// surface holds once
    /// ([`UiScene::presents_a_transform_over_a_fixed_box`]). Both went
    /// away when the body moved to a `#[cold] #[inline(never)]` function
    /// in `ancestors.rs`, with only the cheapest conditions left here to
    /// decide whether to call it. The same body left `#[cold]
    /// #[inline(never)]` beside this function, in this file, did not.
    ///
    /// So a new term keeps here what it reads off the two records (a
    /// trait, a field compared) and puts anything that looks elsewhere
    /// (another node, the compositor, an ancestor) into such a function
    /// there, called last. Then measure: instructions per edit on the
    /// edit pages of `perf/micro/stack-depth`, against the commit before
    /// and against one padded with code that does not run.
    ///
    /// What makes it cost is inferred, not read off the assembly: that
    /// the body inlined here made this function's own code worse.
    /// Adding the same node lookup as one more call site elsewhere was
    /// measured and cost nothing. The measurements are in the Scene
    /// track's 1-4 report (`scene-track-1-4-report.md`, segments M and O)
    /// and the review logs of segment O (`review-logs/O1/`).
    pub(super) fn between<'a>(old: Read<'a>, new: Read<'a>, context: &Context<'_>) -> Self {
        use SceneTraits as T;
        let mut set = Self::EMPTY;
        let parent = old.parent() != new.parent();
        let children = old.children() != new.children();
        let layout = old.layout() != new.layout();
        let position = old.position() != new.position();
        let clip_link = old.clip_link() != new.clip_link();
        let scroll = old.scroll_offset() != new.scroll_offset();
        let visual = old.visual_parents() != new.visual_parents();
        let splits = old.has(T::SPLITS_CHILDREN) != new.has(T::SPLITS_CHILDREN);
        let on_page = (old.has(T::ON_PAGE), new.has(T::ON_PAGE));
        let paged = on_page.0 != on_page.1;
        let unclipped = old.has(T::DROPS_PARENT_CLIP) != new.has(T::DROPS_PARENT_CLIP);
        let focused = old.focused() != new.focused();
        let z_index = old.z_index() != new.z_index();
        let painter = old.has_painter() != new.has_painter();
        let style = !old.same_style_but_opacity(new);
        let component_clip = old.component_clip() != new.component_clip();
        let fades = (old.edge_fade(), new.edge_fade());
        let sticky_dependents = context.sticky_dependents();

        set.when(
            Self::PLACEMENT,
            parent || children || layout || scroll || old.local_frame() != new.local_frame(),
        );
        set.when(Self::HIERARCHY, parent || children || position || clip_link);
        set.when(
            Self::STICKY_BINDING,
            parent || position || old.overflow() != new.overflow(),
        );
        let sticky_geometry = sticky_dependents && old.sticky_boxes() != new.sticky_boxes();
        set.when(Self::STICKY_GEOMETRY, sticky_geometry);
        set.when(Self::SCROLL, scroll);

        // A sticky box is placed by its edges and by what they resolve
        // against; what is bound under a box, by what that box resolves
        // them against.
        let sticky_self = old.is_sticky() || new.is_sticky();
        let sticky_style = (sticky_self || sticky_dependents) && {
            let sticky_context = old.sticky_context() != new.sticky_context();
            (sticky_self && (sticky_context || old.sticky_edges() != new.sticky_edges()))
                || (sticky_dependents && sticky_context)
        };
        let own_projection = sticky_geometry
            || sticky_style
            || parent
            || clip_link
            || layout
            || position
            || visual
            || splits
            || paged
            || old.transforms() != new.transforms()
            || old.content_box_turn() != new.content_box_turn();
        set.when(Self::OWN_PROJECTION, own_projection);

        let handed = layout || style || component_clip || visual || splits;
        set.when(Self::HANDED, handed);
        let hands_down = (old.holds() || new.holds()) && (own_projection || handed);
        set.when(Self::HANDS_DOWN, hands_down);
        // What a descendant's projected transform is built from, which is
        // the only way one record's change reaches another's culling
        // bounds: where the chain starts, whether it closes a 3D context,
        // the box under a perspective, where a sticky box is put, and the
        // transform itself. Everything else a style carries still hands
        // down, because the clip chain paint reads is wider than this; it
        // does not move a bound. Where the record stands is not part of it
        // either: what it holds is drawn at its own origin, and a box that
        // moved carries the bounds under it along.
        set.when(
            Self::HANDS_DOWN_TRANSFORM,
            hands_down
                && (sticky_geometry
                    || (sticky_dependents && own_projection)
                    || parent
                    || position
                    || old.perspective() != new.perspective()
                    || (old.has_perspective().then(|| old.layout())
                        != new.has_perspective().then(|| new.layout()))
                    || (new.is_sticky()
                        && (old.sticky_edges() != new.sticky_edges()
                            || old.sticky_writing() != new.sticky_writing()))
                    || old.scene_transforms() != new.scene_transforms()),
        );

        set.when(
            Self::CLIP,
            parent
                || clip_link
                || layout
                || focused
                || style
                || component_clip
                || paged
                || unclipped,
        );
        set.when(Self::CLIP_PRESENCE, old.own_clip() != new.own_clip());

        // A record's z_index and whether it opens a group are in the
        // paint-order key of everything under it, none of which has to be
        // extracted with it. The value of its opacity is not: only whether
        // it is translucent at all, so a fade re-sorts nothing.
        //
        // One more reading of the opacity rides here, for want of a bit of
        // its own. A box that fades its scroll edges is culled through
        // while the fade is all its group does, and an opacity of nothing
        // ends that without making it translucent. Nothing is sorted
        // otherwise for it; the row that drops the culling index is what
        // it is here for.
        set.when(
            Self::STACKING,
            z_index
                || painter
                || visual
                || fades.0 != fades.1
                || old.translucent() != new.translucent()
                || old.fades_what_is_not_shown() != new.fades_what_is_not_shown()
                || old.scrollbar_chrome() != new.scrollbar_chrome()
                || old.paint_order() != new.paint_order(),
        );
        set.when(
            Self::RECLASSIFIED,
            splits || old.has(T::STACKING_BOUNDARY) != new.has(T::STACKING_BOUNDARY),
        );
        // Whether a glyph paints over what the record holds is read where
        // each of those is built, off the records above it. It is another
        // when the record says another thing of it, or hangs from another
        // parent: asked of the parents only then.
        let says = (old.among(T::GLYPH), new.among(T::GLYPH));
        let painted_over = (parent || says.0 != says.1)
            && (old.holds() || new.holds())
            && Self::painted_over_another(old, new, context, parent);
        set.when(
            Self::BAKED_OPACITY,
            visual || painted_over || old.handed_opacity(context) != new.handed_opacity(context),
        );
        // One more reading rides this bit, for want of one of its own. A
        // surface that floats draws the fixed boxes it holds through the
        // transform presented for it, where that is not its style's
        // (`UiScene::hanging_transform_with`): under one, its style's
        // transform moves them. Nothing else a box is given moves a fixed
        // box it holds, so the culling index files none under the boxes
        // above it and derives none again for them. This bit's row drops
        // the index, and no pair of bounds says the damage. A surface that
        // holds no fixed box moves none, and a box that starts or stops
        // floating a surface is built again with what it holds: neither
        // is given the bit. A fixed box that comes or goes in the same
        // delta drops the index by itself.
        set.when(
            Self::PAINTER_PRESENCE,
            painter
                || (old.has(T::SPLITS_CHILDREN)
                    && new.has(T::SPLITS_CHILDREN)
                    && old.scene_transforms() != new.scene_transforms()
                    && context.presents_a_transform_over_a_fixed_box(new)),
        );

        let candidates = (old.group_candidate(), new.group_candidate());
        set.when(Self::GROUP_CANDIDACY, candidates.0 != candidates.1);
        set.when(
            Self::GROUP_STYLE,
            (candidates.0 || candidates.1 || context.group_motion())
                && old.group_style() != new.group_style(),
        );
        set.when(
            Self::PROJECTED,
            focused
                || z_index
                || paged
                || unclipped
                || old.opacity_bits() != new.opacity_bits()
                || old.owns() != new.owns()
                || ((fades.0 || fades.1) && old.scroll_metrics() != new.scroll_metrics()),
        );

        // A record that only moved paints what it painted: its primitives
        // are in its own coordinates, unless its record is on the page or
        // the result that publishes it is another. One that paints nothing
        // has nothing to build again whichever result moved it.
        let size = |read: Read<'_>| [read.layout().width, read.layout().height].map(f32::to_bits);
        let moved_only = layout && size(old) == size(new) && new.same_but_placement(old);
        let kept_as_moved = moved_only && !on_page.0 && !on_page.1 && old.result() == new.result();
        set.when(
            Self::CONTENT,
            !kept_as_moved && !(moved_only && context.paints_nothing()),
        );
        set
    }
}

/// What the deltas of this thread said, for tests: the set of each record
/// extracted or moved, in the order they were applied, and everything the
/// deltas saw, stage bits and all. A delta an audit runs on the scene it builds to compare
/// against says nothing here.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Said {
    pub(crate) records: Vec<(StableNodeId, ChangeSet)>,
    pub(crate) seen: ChangeSet,
}

#[cfg(test)]
thread_local! {
    static SAID: std::cell::RefCell<Said> = std::cell::RefCell::default();
}

/// What was said since the last call.
#[cfg(test)]
pub(crate) fn take_said() -> Said {
    SAID.with(std::cell::RefCell::take)
}

#[cfg(test)]
fn say(said: impl FnOnce(&mut Said)) {
    if !super::derived_counts::in_audit() {
        SAID.with(|log| said(&mut log.borrow_mut()));
    }
}

/// A delta gave the record of `id` `set`.
#[cfg(test)]
pub(super) fn said_of(id: StableNodeId, set: ChangeSet) {
    say(|said| said.records.push((id, set)));
}

/// A delta is over, having seen `seen`.
#[cfg(test)]
pub(super) fn said(seen: ChangeSet) {
    say(|said| said.seen.insert(seen));
}
