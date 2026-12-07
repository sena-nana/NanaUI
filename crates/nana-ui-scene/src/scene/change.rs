//! What a delta changed, said once per record as a set of bits, and what each
//! derived artifact of the scene reads of it.
//!
//! [`super::delta`] decides what a delta costs by comparing the record it
//! holds with the one replacing it, field by field, where each consumer
//! stands. This module says the same thing in two tables. A *fact group* is
//! what one consumer reads off a record: two records that agree in it are the
//! same to that consumer. Comparing a pair group by group gives a
//! [`ChangeSet`], and each derived artifact names the bits that void it
//! ([`reads`]).
//!
//! It is a shadow for now: `apply_delta` still decides by its own
//! comparisons, and in a debug build each of them is held against the bit
//! that stands for it ([`Shadow::agrees`], [`Seen::voids`]). Nothing here is
//! compiled into a build without debug assertions.
//!
//! The fact groups read a record through [`Read`] and nothing else, and the
//! records beside it through [`Nodes`], which answers by name and hands no
//! record out. What the two expose is the list of what a delta's
//! classification may depend on; a judgement that needs another field of a
//! record's style needs a read added there first.
//!
//! Four of the reads are wider than a field, each because the comparison it
//! stands for in `apply_delta` was: [`Read::same_style_but_opacity`] and
//! [`Read::same_but_placement`] compare a whole style and a whole record,
//! and [`Read::sticky_writing`] reads `dir` and `writing_mode` as the style
//! writes them, where what a sticky box is placed by is the resolved writing
//! context ([`Read::sticky_context`]). A value they see that no consumer
//! reads sets a bit once more than it had to; none of them can leave a bit
//! unset that a narrower read would set.
//!
//! Three judgements depend on what the scene holds beside the two records
//! ([`Context`]): whether a sticky box is bound under the node, whether the
//! node paints anything, and whether a motion composes it as a group. And a
//! few bits are not about a record at all but about what a later stage of the
//! delta found ([`ChangeSet::STAGES`]).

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
    /// anything.
    HANDED = 2;
    /// The record holds something, and what that inherits changed: its own
    /// projection or what it hands down.
    HANDS_DOWN = 3;
    /// As [`Self::HANDS_DOWN`], and the change is one that moves a
    /// descendant's projected transform, so its culling bounds.
    HANDS_DOWN_TRANSFORM = 4;
    /// What the record's clip chain is made from.
    CLIP = 5;
    /// Whether the record clips at all.
    CLIP_PRESENCE = 6;
    /// Where the record hangs in the document and in the clip chain.
    HIERARCHY = 7;
    /// What the record puts into the paint-order keys under it.
    STACKING = 8;
    /// Which branch the record's children hang from, or whether it bounds
    /// their stacking.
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
    /// What the record's descendants bake into their primitives: the
    /// opacity it hands them, the branch they hang from.
    BAKED_OPACITY = 15;
    /// Whether the record has a painter.
    PAINTER_PRESENCE = 16;
    /// What the projection tables hold of the record beside its place: its
    /// opacity, its layers, what kinds of primitive it owns.
    PROJECTED = 17;
    /// What the record paints.
    CONTENT = 18;
    /// The scene did not hold the record.
    ADDED = 19;
    /// The scene held the record and holds it no more.
    REMOVED = 20;
    /// The record was not extracted again: the runtime sent where it moved.
    MOVED = 21;
    /// Stage: a rebuild changed which primitives there are.
    PRIMITIVE_STRUCTURE = 22;
    /// Stage: a rebuild changed how many primitives a clipping box owns.
    CLIP_PRIMITIVES = 23;
    /// Stage: a box scrolled under a projection, where no offset moves the
    /// bounds of what it holds.
    SCROLL_PROJECTIVE = 24;
    /// Stage: a primitive was built again.
    REBUILT = 25;
}

impl ChangeSet {
    pub(super) const EMPTY: Self = Self(0);

    /// The bits a stage of the delta reports, rather than a pair of records.
    pub(super) const STAGES: Self = Self::PRIMITIVE_STRUCTURE
        .or(Self::CLIP_PRIMITIVES)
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
/// A set names the changes that *drop* the artifact. The culling index is
/// also patched in place by a delta that keeps it, and how is not said here.
/// Nor is the presentation epoch: what advances it tells a painter to draw
/// again, and voids nothing a delta holds.
pub(super) mod reads {
    use super::ChangeSet as C;

    /// The document order of the nodes.
    pub(in super::super) const NODE_ORDER: C = C::HIERARCHY.or(C::ADDED).or(C::REMOVED);
    /// The primitives sorted again as a whole.
    pub(in super::super) const PAINT_ORDER: C = NODE_ORDER.or(C::STACKING);
    /// The placement epoch.
    pub(in super::super) const PLACEMENT_EPOCH: C = C::PLACEMENT.or(C::MOVED).or(C::REMOVED);
    /// The attribute epoch.
    pub(in super::super) const ATTRIBUTE_EPOCH: C = C::HANDS_DOWN.or(C::MOVED).or(C::SCROLL);
    /// The extended-colour answer.
    pub(in super::super) const EXTENDED_COLOR: C = C::REBUILT.or(C::REMOVED);
    /// The frame plan.
    pub(in super::super) const FRAME_PLAN: C = PAINT_ORDER.or(C::PRIMITIVE_STRUCTURE);
    /// The culling index.
    pub(in super::super) const CULLING_INDEX: C =
        FRAME_PLAN.or(C::PAINTER_PRESENCE).or(C::SCROLL_PROJECTIVE);
    /// The projection tables.
    pub(in super::super) const PROJECTION_TABLES: C = PLACEMENT_EPOCH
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
        .or(C::PROJECTED)
        .or(C::CLIP_PRIMITIVES);
}

/// What the scene holds beside the two records, asked once for the node.
pub(super) struct Context<'a> {
    pub(super) nodes: Nodes<'a>,
    /// A sticky box at or under the node is bound to it.
    pub(super) sticky_dependents: bool,
    /// The node owns no primitive.
    pub(super) paints_nothing: bool,
    /// A motion composes the node as a group.
    pub(super) group_motion: bool,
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

    /// The records the scene holds beside the pair, as a fact group may
    /// ask of them: by the reads that take it, never a record.
    #[derive(Clone, Copy)]
    pub(in super::super) struct Nodes<'a> {
        nodes: &'a SceneNodes,
    }

    impl<'a> Nodes<'a> {
        pub(in super::super) fn of(nodes: &'a SceneNodes) -> Self {
            Self { nodes }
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

        pub(in super::super) fn children(self) -> &'a [StableNodeId] {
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

        /// What the compositor is asked of the record.
        pub(in super::super) fn layers(self) -> impl PartialEq + 'a {
            (
                self.node.compositor.request_layer,
                &self.node.compositor.bindings,
            )
        }

        pub(in super::super) fn has(self, bit: SceneTraits) -> bool {
            SceneTraits::has(self.node, bit)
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

        pub(in super::super) fn group_candidate(self) -> bool {
            may_be_dest_group(self.node)
        }

        pub(in super::super) fn edge_fade(self) -> bool {
            has_scroll_edge_fade(self.node)
        }

        /// The opacity the record multiplies into what it holds, which is
        /// none while the scene composes it as a group.
        pub(in super::super) fn handed_opacity(self, nodes: Nodes<'_>) -> u32 {
            inherited_opacity(nodes.nodes, self.node).to_bits()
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

pub(super) use read::{Nodes, Read};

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

    /// What differs between the record the scene holds and the one
    /// replacing it, fact group by fact group.
    pub(super) fn between<'a>(old: Read<'a>, new: Read<'a>, context: &Context<'_>) -> Self {
        let mut set = Self::EMPTY;
        let on_page = |read: Read<'_>| read.has(SceneTraits::ON_PAGE);
        let splits = |read: Read<'_>| read.has(SceneTraits::SPLITS_CHILDREN);

        set.when(
            Self::PLACEMENT,
            (old.parent(), old.children(), old.layout())
                != (new.parent(), new.children(), new.layout())
                || old.local_frame() != new.local_frame()
                || old.scroll_offset() != new.scroll_offset(),
        );
        set.when(
            Self::HIERARCHY,
            (
                old.parent(),
                old.children(),
                old.position(),
                old.clip_link(),
            ) != (
                new.parent(),
                new.children(),
                new.position(),
                new.clip_link(),
            ),
        );
        set.when(
            Self::STICKY_BINDING,
            (old.parent(), old.position()) != (new.parent(), new.position())
                || old.overflow() != new.overflow(),
        );
        let sticky_geometry = context.sticky_dependents && old.sticky_boxes() != new.sticky_boxes();
        set.when(Self::STICKY_GEOMETRY, sticky_geometry);
        set.when(Self::SCROLL, old.scroll_offset() != new.scroll_offset());

        // A sticky box is placed by its edges and by what they resolve
        // against; what is bound under a box, by what that box resolves
        // them against.
        let sticky_self = old.is_sticky() || new.is_sticky();
        let sticky_context = old.sticky_context() != new.sticky_context();
        let sticky_style = (sticky_self
            && (sticky_context || old.sticky_edges() != new.sticky_edges()))
            || (context.sticky_dependents && sticky_context);
        let own_projection = sticky_geometry
            || sticky_style
            || (old.parent(), old.clip_link(), old.layout(), old.position())
                != (new.parent(), new.clip_link(), new.layout(), new.position())
            || old.transforms() != new.transforms()
            || old.content_box_turn() != new.content_box_turn()
            || old.visual_parents() != new.visual_parents()
            || (splits(old), on_page(old)) != (splits(new), on_page(new));
        set.when(Self::OWN_PROJECTION, own_projection);

        let handed = old.layout() != new.layout()
            || !old.same_style_but_opacity(new)
            || old.component_clip() != new.component_clip()
            || old.visual_parents() != new.visual_parents()
            || splits(old) != splits(new);
        set.when(Self::HANDED, handed);
        let hands_down = (old.holds() || new.holds()) && (own_projection || handed);
        set.when(Self::HANDS_DOWN, hands_down);
        // What a descendant's projected transform is built from: where the
        // chain starts, whether it closes a 3D context, the box under a
        // perspective, where a sticky box is put, and the transform itself.
        let transform_handed = (old.parent(), old.position()) != (new.parent(), new.position())
            || old.perspective() != new.perspective()
            || (old.has_perspective().then(|| old.layout())
                != new.has_perspective().then(|| new.layout()))
            || (new.is_sticky()
                && (old.sticky_edges() != new.sticky_edges()
                    || old.sticky_writing() != new.sticky_writing()))
            || old.scene_transforms() != new.scene_transforms();
        set.when(
            Self::HANDS_DOWN_TRANSFORM,
            hands_down
                && (sticky_geometry
                    || (context.sticky_dependents && own_projection)
                    || transform_handed),
        );

        set.when(
            Self::CLIP,
            (old.parent(), old.clip_link(), old.layout(), old.focused())
                != (new.parent(), new.clip_link(), new.layout(), new.focused())
                || !old.same_style_but_opacity(new)
                || old.component_clip() != new.component_clip()
                || on_page(old) != on_page(new)
                || old.has(SceneTraits::DROPS_PARENT_CLIP)
                    != new.has(SceneTraits::DROPS_PARENT_CLIP),
        );
        set.when(Self::CLIP_PRESENCE, old.own_clip() != new.own_clip());

        set.when(
            Self::STACKING,
            (old.z_index(), old.translucent(), old.has_painter())
                != (new.z_index(), new.translucent(), new.has_painter())
                || old.paint_order() != new.paint_order()
                || (old.scrollbar_chrome(), old.edge_fade())
                    != (new.scrollbar_chrome(), new.edge_fade())
                || old.visual_parents() != new.visual_parents(),
        );
        set.when(
            Self::RECLASSIFIED,
            (splits(old), old.has(SceneTraits::STACKING_BOUNDARY))
                != (splits(new), new.has(SceneTraits::STACKING_BOUNDARY)),
        );
        set.when(
            Self::BAKED_OPACITY,
            old.handed_opacity(context.nodes) != new.handed_opacity(context.nodes)
                || old.visual_parents() != new.visual_parents(),
        );
        set.when(
            Self::PAINTER_PRESENCE,
            old.has_painter() != new.has_painter(),
        );

        let candidates = (old.group_candidate(), new.group_candidate());
        set.when(Self::GROUP_CANDIDACY, candidates.0 != candidates.1);
        set.when(
            Self::GROUP_STYLE,
            (candidates.0 || candidates.1 || context.group_motion)
                && old.group_style() != new.group_style(),
        );
        set.when(
            Self::PROJECTED,
            (old.opacity_bits(), old.focused(), old.z_index(), old.owns())
                != (new.opacity_bits(), new.focused(), new.z_index(), new.owns())
                || old.layers() != new.layers()
                || on_page(old) != on_page(new)
                || old.has(SceneTraits::DROPS_PARENT_CLIP)
                    != new.has(SceneTraits::DROPS_PARENT_CLIP)
                || ((old.edge_fade() || new.edge_fade())
                    && old.scroll_metrics() != new.scroll_metrics()),
        );

        // A record that only moved paints what it painted: its primitives
        // are in its own coordinates, unless its record is on the page or
        // the result that publishes it is another. One that paints nothing
        // has nothing to build again whichever result moved it.
        let size = |read: Read<'_>| [read.layout().width, read.layout().height].map(f32::to_bits);
        let moved_only =
            old.layout() != new.layout() && size(old) == size(new) && new.same_but_placement(old);
        let kept_as_moved =
            moved_only && !on_page(old) && !on_page(new) && old.result() == new.result();
        set.when(
            Self::CONTENT,
            !kept_as_moved && !(context.paints_nothing && moved_only),
        );
        set
    }
}

/// What the deltas of this thread said, for tests: each extracted record's
/// set in the order they were applied, and everything the deltas saw, stage
/// bits and all. A delta an audit runs on the scene it builds to compare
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

/// One record's [`ChangeSet`], held against the comparisons `apply_delta`
/// makes of the same pair.
pub(super) struct Shadow {
    id: StableNodeId,
    pub(super) set: ChangeSet,
    added: bool,
}

impl Shadow {
    pub(super) fn of(old: Option<&KeptNode>, new: &KeptNode, context: &Context<'_>) -> Self {
        let set = old.map_or_else(
            || ChangeSet::added(Read::of(new)),
            |old| ChangeSet::between(Read::of(old), Read::of(new), context),
        );
        assert!(
            !set.intersects(ChangeSet::STAGES),
            "a pair of records says nothing of what a stage finds"
        );
        #[cfg(test)]
        say(|said| said.records.push((new.id, set)));
        Self {
            id: new.id,
            set,
            added: old.is_none(),
        }
    }

    /// `apply_delta` decided `decided` where the table says `bit`.
    #[track_caller]
    pub(super) fn agrees(&self, bit: ChangeSet, decided: bool) {
        assert_eq!(
            self.set.intersects(bit),
            decided,
            "{:?}{}: the delta decided {decided} where the change set says {bit:?} of {:?}",
            self.id,
            if self.added { " (added)" } else { "" },
            self.set,
        );
    }
}

/// Everything a delta changed, held against what it did to each derived
/// artifact.
#[derive(Default)]
pub(super) struct Seen(pub(super) ChangeSet);

impl Seen {
    /// The delta is over: what it saw is what it said.
    pub(super) fn said(&self) {
        #[cfg(test)]
        say(|said| said.seen.insert(self.0));
    }

    /// The delta voided `artifact`, or advanced it, exactly if `voided`.
    #[track_caller]
    pub(super) fn voids(&self, artifact: &str, reads: ChangeSet, voided: bool) {
        assert_eq!(
            self.0.intersects(reads),
            voided,
            "the delta decided {voided} for {artifact}, which reads {reads:?}, having changed {:?}",
            self.0,
        );
    }
}
