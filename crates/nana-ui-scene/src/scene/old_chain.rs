//! The comparisons `apply_delta` decided by before the table of
//! [`super::change`] did, kept for one stage as its shadow.
//!
//! A debug build makes each of them where the delta used to, beside the bit
//! that decides now, and holds the two against each other: a record's bits
//! against the old comparisons of the pair ([`OldChain::record`]), and each
//! row of the table against the old chain of booleans that set the artifact
//! aside ([`OldChain::placed`], [`OldChain::ordered`], [`OldChain::voided`]).
//! Nothing here decides anything, and nothing here is compiled into a build
//! without debug assertions. It goes when the table has stood a stage on
//! its own.

use super::change::{ChangeSet as C, reads};
use super::delta::{
    inherited_component_clip, inherited_layout_changed, subtree_inheritance_changed,
};
use super::*;

/// What the old chain accumulated over a delta.
pub(super) struct OldChain {
    placement_changed: bool,
    projection_changed: bool,
    hierarchy_changed: bool,
    custom_paint_changed: bool,
    stacking_changed: bool,
    any_sticky_geometry_changed: bool,
    inherited_geometry_changed: bool,
    order_rebuilt: bool,
    /// Said in the branch that sets [`C::SCROLL_PROJECTIVE`], so the two
    /// cannot disagree: this checks nothing of that bit.
    scrolled_under_projection: bool,
    attribute_entered: u64,
}

/// The table decided `decided` for what the old chain decided `old`.
#[track_caller]
fn same(what: &str, row: C, seen: C, old: bool) {
    assert_eq!(
        seen.intersects(row),
        old,
        "the old chain decided {old} for {what}, which reads {row:?}, of a delta that changed {seen:?}",
    );
}

impl OldChain {
    pub(super) fn entering(scene: &UiScene) -> Self {
        Self {
            placement_changed: false,
            projection_changed: false,
            hierarchy_changed: false,
            custom_paint_changed: false,
            stacking_changed: false,
            any_sticky_geometry_changed: false,
            inherited_geometry_changed: false,
            order_rebuilt: false,
            scrolled_under_projection: false,
            attribute_entered: scene.epochs.attribute,
        }
    }

    /// A record was removed.
    pub(super) fn removed(&mut self, old: &KeptNode) {
        self.placement_changed = true;
        self.projection_changed = true;
        self.hierarchy_changed |= old.parent.is_some() || !old.children.is_empty();
        self.inherited_geometry_changed |= !old.children.is_empty();
    }

    /// The runtime sent where the record `held` moved, and the table gave
    /// the move `set`: the comparisons the delta made of a move, against
    /// the whole set.
    pub(super) fn moved(
        &mut self,
        scene: &UiScene,
        held: &KeptNode,
        moved: &ExtractedMove,
        set: C,
    ) {
        let bits = |layout: &LayoutBox| {
            [layout.x, layout.y, layout.width, layout.height].map(f32::to_bits)
        };
        let same_result = held.extracted_layout == moved.extracted_layout;
        let old = if bits(&held.local_layout) == bits(&moved.local_layout)
            && held.layout_frame == moved.layout_frame
            && same_result
        {
            C::EMPTY
        } else {
            let sticky_geometry = !same_result && scene.sticky_nodes.has_dependents(moved.id);
            // A record of another size or result paints other primitives.
            let resized = held.layout.width.to_bits() != moved.layout.width.to_bits()
                || held.layout.height.to_bits() != moved.layout.height.to_bits()
                || !same_result;
            self.any_sticky_geometry_changed |= sticky_geometry;
            self.placement_changed = true;
            self.projection_changed = true;
            // It was reported moved, clipped again and painted, whatever
            // else: the move and its clips are the two bits of that.
            let mut old = C::MOVED.or(C::CLIP);
            if sticky_geometry {
                old.insert(C::STICKY_GEOMETRY);
            }
            if resized {
                old.insert(C::CONTENT);
            }
            old
        };
        assert_eq!(
            set, old,
            "{:?} (moved): the old chain decided {old:?} where the change set says {set:?}",
            moved.id,
        );
    }

    /// A box scrolled under a projection.
    pub(super) fn scrolled_under_projection(&mut self) {
        self.scrolled_under_projection = true;
    }

    /// A rebuild changed how many primitives a clipping box owns.
    pub(super) fn clip_primitives(&mut self) {
        self.projection_changed = true;
    }

    /// `node` replaces `previous`, and the table gave the pair `set`: every
    /// comparison the delta made of the pair, each against its bit.
    pub(super) fn record(
        &mut self,
        scene: &UiScene,
        previous: Option<&KeptNode>,
        node: &KeptNode,
        set: C,
    ) {
        let agrees = |bit: C, old: bool| {
            assert_eq!(
                set.intersects(bit),
                old,
                "{:?}{}: the old chain decided {old} where the change set says {bit:?} of {set:?}",
                node.id,
                if previous.is_none() { " (added)" } else { "" },
            );
        };
        assert!(
            !set.intersects(C::STAGES),
            "a pair of records says nothing of what a stage finds"
        );
        let has_dependents = scene.sticky_nodes.has_dependents(node.id);
        let rebinds = previous.is_none_or(|old| {
            old.parent != node.parent
                || old.source_style.layout.position != node.source_style.layout.position
                || old.source_style.layout.overflow_x != node.source_style.layout.overflow_x
                || old.source_style.layout.overflow_y != node.source_style.layout.overflow_y
        });
        agrees(C::STICKY_BINDING, rebinds);
        let painter_flipped =
            previous.is_some_and(|old| old.custom_paint.is_some() != node.custom_paint.is_some());
        self.custom_paint_changed |= painter_flipped;
        agrees(C::PAINTER_PRESENCE, painter_flipped);
        let sticky_geometry_changed = has_dependents
            && previous.is_some_and(|old| {
                let facts =
                    |node: &ExtractedNode| node.extracted_layout.map(|layout| layout.sticky_boxes);
                facts(old) != facts(node)
            });
        self.any_sticky_geometry_changed |= sticky_geometry_changed;
        agrees(C::STICKY_GEOMETRY, sticky_geometry_changed);
        // Either side alone gives this answer: `moved_in_place` compares
        // the two records' widget paint, which is where a record says it
        // is on the page, so a pair that gets past it agrees on the bit.
        // Both are read so that neither rests on what that comparison
        // happens to cover.
        let kept_move = previous
            .filter(|old| {
                !SceneTraits::has(old, SceneTraits::ON_PAGE)
                    && !SceneTraits::has(node, SceneTraits::ON_PAGE)
            })
            .is_some_and(|old| moved_in_place(old, node));
        let own_projection_layout_changed = previous.is_some_and(|old| {
            sticky_geometry_changed
                || old.parent != node.parent
                || clip_link(old) != clip_link(node)
                || old.layout != node.layout
                || old.source_style.layout.position != node.source_style.layout.position
                || old.source_style.layout.transforms != node.source_style.layout.transforms
                || transform_pivot_changed(old, node)
                || old.visual_parent != node.visual_parent
                || old.overlay_visual_parent != node.overlay_visual_parent
                || SceneTraits::differ(old, node, SceneTraits::SPLITS_CHILDREN)
                // A record that goes on or off the page is also built
                // again by the paint comparison below (the other read of
                // this pair), which is why dropping either one alone
                // changes no frame. This one moves the node's projection,
                // that one repaints it: each is its own pass's reason.
                || SceneTraits::differ(old, node, SceneTraits::ON_PAGE)
                || sticky_projection_style_changed(old, node, has_dependents)
        });
        let inherited_changed = previous.map_or(!node.children.is_empty(), |old| {
            (!old.children.is_empty() || !node.children.is_empty())
                && (own_projection_layout_changed
                    || subtree_inheritance_changed(old, node.classified()))
        });
        agrees(C::OWN_PROJECTION, own_projection_layout_changed);
        if let Some(old) = previous {
            agrees(
                C::HANDED,
                subtree_inheritance_changed(old, node.classified()),
            );
        }
        agrees(C::HANDS_DOWN, inherited_changed);
        let hands_down_transform = inherited_changed
            && (sticky_geometry_changed
                || (has_dependents && own_projection_layout_changed)
                || previous.is_none_or(|old| inherited_transform_changed(old, node)));
        self.inherited_geometry_changed |= hands_down_transform;
        agrees(C::HANDS_DOWN_TRANSFORM, hands_down_transform);
        // Layout/style can affect inherited clips; consumers resolve the
        // changed attribute roots rather than guessing from paint counts.
        let clip_chain_changed = previous.is_none_or(|old| {
            old.parent != node.parent
                || clip_link(old) != clip_link(node)
                || old.layout != node.layout
                || inherited_layout_changed(&old.source_style.layout, &node.source_style.layout)
                || inherited_component_clip(old) != inherited_component_clip(node)
                || old.focused != node.focused
                || SceneTraits::differ(old, node, SceneTraits::ON_PAGE)
                || SceneTraits::differ(old, node, SceneTraits::DROPS_PARENT_CLIP)
        });
        // Where the clip chain hangs a node is part of the culling
        // index's structure: which scrolls move its bounds (#201).
        let hangs_elsewhere = previous.is_none_or(|old| {
            old.parent != node.parent
                || old.children != node.children
                || old.source_style.layout.position != node.source_style.layout.position
                || clip_link(old) != clip_link(node)
        });
        self.hierarchy_changed |= hangs_elsewhere;
        agrees(C::CLIP, clip_chain_changed);
        agrees(C::HIERARCHY, hangs_elsewhere);
        let scroll_changed = previous.is_some_and(|old| old.scroll_offset != node.scroll_offset);
        // A node's z_index and whether it opens a group are part of every
        // descendant's paint-order key, and descendants do not have to be
        // re-extracted with it, so such a change costs a full reorder.
        let restacked =
            previous.is_some_and(|old| paint_order_facts(old) != paint_order_facts(node));
        self.stacking_changed |= restacked;
        agrees(C::SCROLL, scroll_changed);
        agrees(C::STACKING, restacked);
        let reclassified = previous.is_some_and(|old| {
            SceneTraits::differ(old, node, SceneTraits::SPLITS_CHILDREN)
                || SceneTraits::differ(old, node, SceneTraits::STACKING_BOUNDARY)
        });
        let baked_changed = previous.is_some_and(|old| {
            inherited_opacity(&scene.nodes, old).to_bits()
                != inherited_opacity(&scene.nodes, node).to_bits()
                || old.visual_parent != node.visual_parent
                || old.overlay_visual_parent != node.overlay_visual_parent
        });
        agrees(C::RECLASSIFIED, reclassified);
        agrees(C::BAKED_OPACITY, baked_changed);
        // What it hands its children is derived from the node map, not
        // from its primitives, and its projection is read only to draw
        // primitives of its own: a box that only moved and has none keeps
        // nothing a rebuild would change.
        let paintless_move = scene.node_primitive_count(node.id) == 0
            && previous.is_some_and(|old| moved_only(old, node));
        agrees(C::CONTENT, !paintless_move && !kept_move);
        let candidate = may_be_dest_group(node);
        let placed_elsewhere = previous.is_none_or(|old| {
            old.parent != node.parent
                || old.children != node.children
                || old.layout != node.layout
                || old.local_layout != node.local_layout
                || old.layout_frame != node.layout_frame
                || old.scroll_offset != node.scroll_offset
        });
        if placed_elsewhere {
            self.placement_changed = true;
        }
        let old_has_own_clip = previous.is_some_and(|old| {
            old.source_style.layout.overflow_x.clips()
                || old.source_style.layout.overflow_y.clips()
                || old.source_style.layout.paint.clip_path.is_some()
        });
        let new_has_own_clip = node.source_style.layout.overflow_x.clips()
            || node.source_style.layout.overflow_y.clips()
            || node.source_style.layout.paint.clip_path.is_some();
        let was_dest_group_candidate = previous.is_some_and(|old| may_be_dest_group(old));
        // What the tables hold of the node beside its place, and what a
        // group draws its edge with.
        let projected_changed = previous.is_some_and(|old| {
            old.source_style.layout.opacity.map(f32::to_bits)
                != node.source_style.layout.opacity.map(f32::to_bits)
                || old.focused != node.focused
                // The other read of the pair above: the projection
                // comparison names the same change.
                || SceneTraits::differ(old, node, SceneTraits::ON_PAGE)
                || SceneTraits::differ(old, node, SceneTraits::DROPS_PARENT_CLIP)
                || old.compositor.request_layer != node.compositor.request_layer
                || old.compositor.bindings != node.compositor.bindings
                || old.z_index != node.z_index
                || old.custom_render.is_some() != node.custom_render.is_some()
                || old.widget_paint.is_some() != node.widget_paint.is_some()
                || old.text.as_ref().is_some_and(|t| !t.value.is_empty())
                    != node.text.as_ref().is_some_and(|t| !t.value.is_empty())
                || ((groups::has_scroll_edge_fade(old) || groups::has_scroll_edge_fade(node))
                    && old.extracted_layout.and_then(|l| l.scroll_metrics)
                        != node.extracted_layout.and_then(|l| l.scroll_metrics))
        });
        let group_style_changed = previous.is_some_and(|old| {
            (candidate
                || was_dest_group_candidate
                || scene.nodes.opacity_motion.contains(&node.id)
                || scene.nodes.filter_motion.contains(&node.id))
                && dest_group_style_changed(&old.source_style.layout, &node.source_style.layout)
        });
        agrees(C::PLACEMENT, placed_elsewhere);
        agrees(C::CLIP_PRESENCE, old_has_own_clip != new_has_own_clip);
        agrees(C::GROUP_CANDIDACY, candidate != was_dest_group_candidate);
        agrees(C::GROUP_STYLE, group_style_changed);
        agrees(C::PROJECTED, projected_changed);
        if self.placement_changed
            || own_projection_layout_changed
            || inherited_changed
            || self.custom_paint_changed
            || candidate != was_dest_group_candidate
            || old_has_own_clip != new_has_own_clip
            || projected_changed
            || group_style_changed
        {
            self.projection_changed = true;
        }
    }

    /// Every record is in place, and the table decided whether the
    /// placement epoch moves.
    #[track_caller]
    pub(super) fn placed(&self, seen: C) {
        same(
            "the placement epoch",
            reads::PLACEMENT_EPOCH,
            seen,
            self.placement_changed,
        );
    }

    /// The table decided whether the node order is built again, before it
    /// is: the old chain also read the order as it stood.
    #[track_caller]
    pub(super) fn ordered(&mut self, scene: &UiScene, seen: C, records_changed: bool) {
        self.order_rebuilt = records_changed
            && (self.hierarchy_changed || scene.node_order.len() != scene.nodes.len());
        same(
            "the node order",
            reads::NODE_ORDER,
            seen,
            self.order_rebuilt,
        );
    }

    /// The table decided what to set aside of a delta that changed a
    /// record: each row against the old chain.
    #[track_caller]
    pub(super) fn voided(
        &self,
        scene: &UiScene,
        seen: C,
        rebuilt: bool,
        removed: bool,
        structure_changed: bool,
        sticky_rebound: bool,
    ) {
        let replanned = self.order_rebuilt || self.stacking_changed || removed || structure_changed;
        same(
            "the order of the primitives",
            reads::PAINT_ORDER,
            seen,
            self.order_rebuilt || self.stacking_changed,
        );
        same(
            "the attribute epoch",
            reads::ATTRIBUTE_EPOCH,
            seen,
            scene.epochs.attribute != self.attribute_entered,
        );
        same(
            "the extended-colour answer",
            reads::EXTENDED_COLOR,
            seen,
            rebuilt || removed,
        );
        same("the frame plan", reads::FRAME_PLAN, seen, replanned);
        same(
            "the culling index",
            reads::CULLING_INDEX,
            seen,
            replanned || self.custom_paint_changed || self.scrolled_under_projection,
        );
        same(
            "the projection tables",
            reads::PROJECTION_TABLES,
            seen,
            self.placement_changed
                || self.projection_changed
                || self.order_rebuilt
                || self.stacking_changed
                || sticky_rebound
                || self.any_sticky_geometry_changed
                || self.inherited_geometry_changed,
        );
        same(
            "the sticky bindings",
            C::STICKY_BINDING,
            seen,
            sticky_rebound,
        );
        same(
            "the culling bounds under what hands a transform down",
            C::HANDS_DOWN_TRANSFORM,
            seen,
            self.inherited_geometry_changed,
        );
        same(
            "the sticky boxes",
            C::STICKY_GEOMETRY,
            seen,
            self.any_sticky_geometry_changed,
        );
        same(
            "the painters",
            C::PAINTER_PRESENCE,
            seen,
            self.custom_paint_changed,
        );
        same("the stacking", C::STACKING, seen, self.stacking_changed);
    }
}

/// Whether re-extracting this node can move a *retained descendant's* projected
/// transform, which is the only way one node's change reaches another node's
/// visibility bound.
///
/// `project_ancestor_state` builds that transform from each ancestor's
/// `position` (where the chain starts), its local scene transform, and whether
/// it closes a 3D context — and nothing else. Everything else a style carries
/// still bumps `attribute_epoch`, because the *clip* chain paint reads is wider
/// than this; it just does not move a bound, so it must not cost a pass over
/// every primitive in the scene. A fade is the case that matters: it rewrites
/// one node's style every frame and moves nothing.
///
/// Where the node stands is not part of it either: a descendant's primitives
/// are drawn at the descendant's own origin, and a box that moved carries its
/// subtree's culling bounds with it (`layout_moves`). Where its transform
/// pivots is, and is compared below.
fn inherited_transform_changed(old: &ExtractedNode, node: &ExtractedNode) -> bool {
    let old_t = &old.source_style.layout.transforms;
    let new_t = &node.source_style.layout.transforms;
    if old.parent != node.parent
        || old.source_style.layout.position != node.source_style.layout.position
        || old.source_style.layout.fails_closed_3d_context()
            != node.source_style.layout.fails_closed_3d_context()
        || old_t.css_perspective != new_t.css_perspective
        || old_t.perspective_origin != new_t.perspective_origin
        || old_t.backface_visibility != new_t.backface_visibility
        || ((old_t.css_perspective.is_some() || new_t.css_perspective.is_some())
            && (old.layout != node.layout))
    {
        return true;
    }
    if node.source_style.layout.position == nana_ui_core::PositionSpec::Sticky {
        let before = &old.source_style.layout;
        let after = &node.source_style.layout;
        // `dir` and `writing_mode` are not among the fields a kept record
        // holds fresh ([`KeptNode`]), and need not be: where the box sticks
        // is resolved with `style.writing_context()`, and a write that
        // changes that hands the node back for its computed style. Read here
        // off the two records, a stale one can only answer that the
        // transform changed once more than it did.
        if sticky_edges_differ(before, after)
            || (before.dir, before.writing_mode, old.style.font_size)
                != (after.dir, after.writing_mode, node.style.font_size)
        {
            return true;
        }
    }
    scene_transform_differs(old, node)
}

/// Whether the two records turn their boxes differently, read either way a
/// 3D context can be closed above them.
fn scene_transform_differs(old: &ExtractedNode, node: &ExtractedNode) -> bool {
    [false, true].into_iter().any(|blocks_3d| {
        node_scene_transform(
            old.source_style.layout.as_ref(),
            old.layout,
            blocks_3d,
            None,
        ) != node_scene_transform(
            node.source_style.layout.as_ref(),
            node.layout,
            blocks_3d,
            None,
        )
    })
}

/// Whether a transform written the same over a box of the same size turns it
/// about another point. A transform about the content box pivots on what the
/// border and the padding leave of the box, and neither is in the box or in
/// the transform. Asked of a box with a transform only, so a box without one
/// pays a test of whether it has any.
fn transform_pivot_changed(old: &ExtractedNode, node: &ExtractedNode) -> bool {
    let transforms = &node.source_style.layout.transforms;
    !transforms.is_shared_default()
        && transforms.transform_box.uses_content_box()
        && scene_transform_differs(old, node)
}

/// What a node's own paint style contributes to the paint-order keys of its
/// subtree — the reason a change to it costs a reorder.
///
/// The *value* of `opacity` is not in it: [`is_opacity_group`] only asks
/// whether the node is translucent at all, so fading a container from 0.35 to
/// 0.37 must not re-sort the scene. Neither is an identity filter, which
/// [`dest_filter_applies`] already reads as no filter.
#[derive(PartialEq)]
struct PaintOrderFacts {
    z_index: i32,
    translucent: bool,
    filter: Option<ColorFilter>,
    mix_blend: MixBlendMode,
    stacking_context: bool,
    custom_paint: bool,
    /// A scroll view whose bars can show opens a group for them.
    scrollbar_chrome: bool,
    scroll_edge_fade: bool,
    visual_parent: Option<nana_ui_runtime::scene_contract::VisualParent>,
    overlay_visual_parent: Option<nana_ui_runtime::scene_contract::VisualParent>,
}

/// [`moved_only`], with the same result: what the node paints is in its own
/// coordinates, so it paints the same primitives wherever it stands.
fn moved_in_place(old: &ExtractedNode, new: &ExtractedNode) -> bool {
    old.extracted_layout == new.extracted_layout && moved_only(old, new)
}

/// Whether `new` is `old` moved: the same node in every respect but where
/// its box stands, at the same size, and the result that publishes it.
fn moved_only(old: &ExtractedNode, new: &ExtractedNode) -> bool {
    // A box that stayed is not a move; one that changed size is more than
    // one. Both are settled before the whole node is compared, which reads
    // a wide container's result placement by placement.
    if old.layout == new.layout
        || old.layout.width.to_bits() != new.layout.width.to_bits()
        || old.layout.height.to_bits() != new.layout.height.to_bits()
    {
        return false;
    }
    new.eq_ignoring_placement(old)
}

fn paint_order_facts(node: &ExtractedNode) -> PaintOrderFacts {
    let paint = &node.source_style.layout.paint;
    PaintOrderFacts {
        z_index: node.z_index,
        translucent: is_translucent(node),
        filter: paint.filter.filter(|filter| !filter.is_identity()),
        mix_blend: paint.mix_blend,
        stacking_context: node.source_style.layout.creates_paint_stacking_context(),
        custom_paint: node.custom_paint.is_some(),
        scrollbar_chrome: has_scrollbar_chrome(node),
        scroll_edge_fade: has_scroll_edge_fade(node),
        visual_parent: node.visual_parent,
        overlay_visual_parent: node.overlay_visual_parent,
    }
}

/// Whether the two styles differ in anything a descendant inherits the
/// *projection* of — the transform it sits under, the clips it is cut by,
/// where the fixed boundary is.
///
/// `opacity` is left out. It does reach descendants, but not through the
/// projection: [`inherited_opacity`] decides whether it moved and asks for the
/// subtree to be rebuilt, and a fade that keeps a container a group does not
/// move anything at all. Bumping the attribute epoch for it would make every
/// descendant re-derive its transform and clips on the next frame's draw.
///
/// Every other field is compared as a whole, so a field added later cannot be
/// forgotten here.
fn sticky_projection_style_changed(
    old: &ExtractedNode,
    new: &ExtractedNode,
    has_sticky_dependents: bool,
) -> bool {
    let o = &old.source_style.layout;
    let n = &new.source_style.layout;
    let sticky_self = o.position == nana_ui_core::PositionSpec::Sticky
        || n.position == nana_ui_core::PositionSpec::Sticky;
    if !sticky_self && !has_sticky_dependents {
        return false;
    }
    let sticky_context_changed = old.style.font_size.to_bits() != new.style.font_size.to_bits()
        || old.style.writing_context() != new.style.writing_context();
    if sticky_self && (sticky_context_changed || sticky_edges_differ(o, n)) {
        return true;
    }
    has_sticky_dependents && sticky_context_changed
}

/// Whether two layout styles differ in what places a sticky box that its
/// box does not already say: the insets it sticks at, the margins that keep
/// it from the edges of what holds it, and the logical spellings of both.
/// These are the fields a kept record holds fresh for a sticky box
/// ([`KeptNode`]).
fn sticky_edges_differ(a: &nana_ui_core::LayoutStyle, b: &nana_ui_core::LayoutStyle) -> bool {
    a.offset_top != b.offset_top
        || a.offset_right != b.offset_right
        || a.offset_bottom != b.offset_bottom
        || a.offset_left != b.offset_left
        || a.margin != b.margin
        || a.margin_top != b.margin_top
        || a.margin_right != b.margin_right
        || a.margin_bottom != b.margin_bottom
        || a.margin_left != b.margin_left
        || a.logical_edges != b.logical_edges
}

fn dest_group_style_changed(
    old: &Arc<nana_ui_core::LayoutStyle>,
    new: &Arc<nana_ui_core::LayoutStyle>,
) -> bool {
    if Arc::ptr_eq(old, new) {
        return false;
    }
    old.overflow_x != new.overflow_x
        || old.overflow_y != new.overflow_y
        || old.border_radius.map(f32::to_bits) != new.border_radius.map(f32::to_bits)
        || old.border_width.map(f32::to_bits) != new.border_width.map(f32::to_bits)
        || old.border_sides != new.border_sides
        || old.paint.border_radii != new.paint.border_radii
        || old.paint.filter != new.paint.filter
        || old.paint.wide_filter_blur != new.paint.wide_filter_blur
        || old.paint.mix_blend != new.paint.mix_blend
        || old.paint.clip_path != new.paint.clip_path
        || old.paint.box_shadows != new.paint.box_shadows
        || old.paint.scroll_edge_fade != new.paint.scroll_edge_fade
}
