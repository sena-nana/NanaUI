mod attributes;
mod composition;
mod compositor;
pub use attributes::SceneDraw;
use compositor::CompositorRegistry;
pub use compositor::{
    CompositorLayer, CompositorLayerId, CompositorLayerKind, CompositorMotionBinding,
    CompositorPaintEncode, LAYER_DEMOTE_HOLD, LAYER_PROMOTE_HOLD,
};
mod sticky;
mod visibility;
pub use composition::FramePlan;
use visibility::VisibilityIndex;
pub(crate) mod custom_paint;
pub use custom_paint::{
    DashPattern, PathMesh, PathVertex, dash_phase_at, normalize_dash_pattern, walk_dashed_segment,
};
mod order;
mod placement;
use placement::{offset_rect, record_on_page};
mod primitives;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use nana_ui_core::{
    BackgroundImage, BorderImageSpec, ClipPath, ColorFilter, DirSpec, FontFeatureSetting,
    FontKerningSpec, FontVariationSetting, HyphensSpec, Icon, LineBreakSpec, LineHeightSpec,
    MixBlendMode, WordBreakSpec, WritingModeSpec, icon_y_on_text_glyph_center,
};
use nana_ui_scene_ir::{
    ComponentElevation, ExtractedMove, ExtractedMoveRun, ExtractedNode, LayoutBox, LayoutFrame,
    NodeMap, NodeSet, RootSurfacePaint, StableNodeId, TextHorizontalAlignment,
    TextVerticalAlignment, VisualRole, WidgetTextInherit, WidgetTextSpans, WidgetTextWriting,
};

use crate::{FramePlanError, RenderOperation};

mod ancestors;
mod audit;
mod bin_hash;
mod change;
mod changes;
mod component_text;
mod damage;
mod delta;
mod derived;
#[cfg(any(test, feature = "test-counters"))]
pub(crate) mod derived_counts;
mod draw_log;
mod geometry;
mod groups;
mod kinds;
mod meta;
use meta::*;
mod paint_order;
mod presentation;
mod retained;
mod rows;
mod slots;
mod stamps;
mod store;
mod text_effects;
mod text_primitives;
mod traits;
use traits::SceneTraits;
mod visual_quads;

use ancestors::*;
use audit::*;
use component_text::*;
use delta::*;
use derived::*;
use geometry::*;
use groups::*;
mod move_runs;
use move_runs::*;
use order::Renumbered;
use paint_order::*;
use slots::*;
use store::PrimitiveStore;
use text_primitives::*;
use visual_quads::*;

pub use changes::{SceneChangeMark, SceneChangeStamp, SceneChanges};
pub use delta::{SceneDelta, SceneDeltaStats};
pub use draw_log::DrawCursor;
pub use geometry::{AffineTransform, ClipRegion, ClipShape, SceneRect};
pub use groups::{EdgeFadeMask, FilterGroup, InsetShadowOverlay, OpacityGroup};
pub use kinds::{
    FallbackTextSpec, LayerMask, LayerMaskMode, NodeMask, QuadSurfacePaint, SceneHostTexture,
    ScenePrimitive, ScenePrimitiveKind, StrokeCap, StrokePattern, retained_text_layout_matches_box,
};
pub use slots::PrimitiveId;
pub use stamps::{DrawStamp, DrawStamps, VisibleDraws};
pub use store::PrimitiveHandle;
pub use text_effects::{
    SceneGlyphPresentation, SceneRichPaint, SceneRichRun, SceneTextEffects, SceneTextOpenType,
    SceneTextSpan, css_text_effects,
};
pub use text_primitives::rich_fill_spans;

/// A primitive plus what the scene needs to keep it in paint order.
#[derive(Debug, Clone)]
struct RetainedPrimitive {
    primitive: ScenePrimitive,
    /// Where this primitive sits in `ordered`. Kept rather than recomputed:
    /// the walk that produces it is the expensive half of touching a
    /// primitive, and removal has to use the key it was filed under.
    key: SceneOrderKey,
    /// The rebuild that last wrote this slot, against the scene's `build`
    /// counter. A slot an ongoing rebuild has not written is one the node no
    /// longer has.
    build: u64,
    /// How many of [`ScenePrimitive::clips`] the node inherited; the rest
    /// are its own, in its own coordinates.
    inherited_clips: usize,
    /// Reprojection recipe so retained primitives update in-place without
    /// retaining [`ExtractedNode`].
    reproject: PrimitiveReproject,
}

#[derive(Debug)]
pub struct UiScene {
    derived: std::sync::Mutex<Option<Arc<SceneDerived>>>,
    changes: changes::ChangeLog,
    /// The nodes whose row of the projection tables became another, as the
    /// rows are filled.
    changed_rows: std::sync::Mutex<draw_log::DrawLog<StableNodeId>>,
    sticky_nodes: nana_ui_scene_ir::StickyDependencies,
    /// Nodes that hang from a clip parent other than their parent (#201): a
    /// scroll above them that they escape must not move their culling bounds.
    /// The index of the kept records classified as escaping, which is what
    /// says so: a scroll walks this instead of every record.
    escaped_nodes: NodeSet,
    /// Set by the first layout move the scene keeps ([`ExtractedMove`]):
    /// from then on a record may stand elsewhere than where it was
    /// extracted, and where it stands is summed down its frame chain
    /// ([`UiScene::placed_origin`]). Until then every record stands at its
    /// [`ExtractedNode::layout`], which a fresh record's frame chain gives to
    /// the bit.
    placement_live: bool,
    /// Nodes whose last build read where they stand -- a transform a painter
    /// applies about the node's corner, an icon centred on the text of a
    /// parent it is not measured from -- and so are built again when they
    /// or a box above them move.
    origin_bound: NodeSet,
    /// Nodes whose last build read their own offset from their parent and
    /// nothing else that a move changes -- an icon centred on its parent's
    /// text, in its parent's coordinates -- and so are built again when they
    /// are the root of a move, not when a box above them moves.
    offset_bound: NodeSet,
    /// Nodes measured from a frame other than their parent, or sticking to
    /// a scroller: what a move of a box above them does not carry along.
    unfollowing: NodeSet,
    /// Shared exact translations applied to origin-only sibling runs. Each
    /// member's retained local box is its base; reads replay this run's
    /// ordered shifts without rewriting every member each frame.
    move_runs: MoveRunTable,
    /// Scratch reused strictly during `&mut self` primitive rebuild passes.
    rebuild_scratch: RebuildScratch,
    /// Inherited parent-clip count for the node currently executing
    /// `build_node_primitives`.
    current_build_parent_clips: Option<(StableNodeId, usize)>,
    nodes: SceneNodes,
    node_order: NodeMap<usize>,
    primitives: PrimitiveStore,
    /// The primitives in paint order, each with where it is held.
    ordered: BTreeMap<SceneOrderKey, PrimitiveHandle>,
    suppressed_primitives: NodeMap<SuppressedNode>,
    suppressed_build_target: Option<StableNodeId>,
    /// The primitives being built are the node's own text
    /// ([`meta::PrimitiveReproject::is_node_text`]).
    emitting_node_text: bool,
    /// The boxes whose back face is not painted, and whether each faced away
    /// when what it holds was last built: all of it is held aside then, and
    /// none of it is extracted again when the box turns.
    turned_away: NodeMap<bool>,
    /// Bumped once per node rebuild and stamped onto every primitive that
    /// rebuild writes. See `rebuild_node_primitives`.
    build: u64,
    /// An extraction changed retained geometry while compositor layers may
    /// still be presenting the previous projection. The compositor pass
    /// clears this after rebasing the visibility index for the current layer.
    compositor_projection_dirty: bool,
    compositor: CompositorRegistry,
    /// Geometry built from each custom-painted node's recording, reused while
    /// the runtime hands back the same recording. Empty unless a node has a
    /// `Painter`.
    custom_paint: NodeMap<custom_paint::BuiltPaint>,
    /// Nodes that [`may_be_dest_group`] admits. Paint asks
    /// [`UiScene::opacity_groups`] once per primitive, and even the memoized
    /// walk behind it has to read a cold `ExtractedNode` and its style for the
    /// queried node itself; a zero here proves no walk can find a group, so no
    /// frame of a scene without isolation pays for it at all.
    dest_group_candidates: usize,
    /// Nodes already reported for a filter past the chain's depth
    /// (Issue #324), so the diagnostic is one per node, not one per frame.
    filter_depth_reported: std::sync::Mutex<NodeSet>,
    /// The document's frame interval, which an open shutter exposes a
    /// fraction of (Issue #323). Set by the host before each
    /// [`UiScene::apply_presentation`].
    presentation_frame_interval: std::time::Duration,
    /// Text nodes presenting per glyph, and until when what they draw keeps
    /// changing (`None`: a looping effect). What keeps frames coming while a
    /// reveal plays and stops them once it has finished.
    glyph_live: NodeMap<Option<std::time::Duration>>,
    /// Charts and inline custom-GPU payloads in motion, by node: until when
    /// their marks or emphasis move.
    gpu_payload_live: NodeMap<std::time::Duration>,
    /// Vector recordings emitted via [`ExtractedNode::widget_paint`], reused per node.
    widget_vector_paint: NodeMap<Arc<[custom_paint::BuiltPaint]>>,
    /// Inline objects of presenting text nodes, as laid out, so each
    /// compositor tick can move, scale and fade them the way the glyphs
    /// around them are (the text shader cannot reach them: they are images).
    glyph_objects: NodeMap<(Arc<SceneGlyphPresentation>, Arc<[GlyphObject]>)>,
    /// Identity that changes on node-changing mutation and on Clone.
    /// In-place [`UiScene::apply_delta`] that updates or removes nodes also
    /// gets a fresh value, because product flush mutates a unique `Arc` in
    /// place after the first paint. Painters key a validated op stream on
    /// this id. Never zero: two freshly created scenes must not share an
    /// identity.
    ///
    /// Written where a stream is created and by
    /// [`UiScene::drawn_content_changed`], nowhere else: a new identity always
    /// comes with the damage that describes it.
    instance: u64,
    /// Stable stream identity preserved across in-place mutations
    /// (`apply_delta_with_moves`, compositor updates) and regenerated on
    /// `new`/`Default`/`Clone` so incremental damage queries never cross
    /// independent scene streams.
    stream_id: u64,
    /// Bounded 32-entry ring of world-space mutation damage rects for this
    /// scene stream.
    ///
    /// Written where a stream is created, by
    /// [`UiScene::drawn_content_changed`] and by
    /// [`UiScene::presentation_changed`], nowhere else: an entry always comes
    /// with the counter that says what kind of change it describes.
    damage_history: nana_ui_core::DamageHistory<SceneRect>,
    /// How every rounded corner of this scene is shaped: the installed
    /// theme's, set by the document that extracts into the scene. See
    /// [`UiScene::corner_shape`].
    corner_shape: nana_ui_core::CornerShape,
    /// The installed theme's focus ring, read when primitives are built. See
    /// [`UiScene::focus_ring`].
    focus_ring: nana_ui_core::FocusRingMetrics,
    /// The installed theme's effect tokens (elevation shadow ramp), read when
    /// primitives resolve [`PaintStyle::elevation`](nana_ui_core::PaintStyle::elevation).
    effects: nana_ui_core::EffectTokens,
}

impl Default for UiScene {
    fn default() -> Self {
        Self {
            derived: std::sync::Mutex::new(None),
            changes: changes::ChangeLog::default(),
            changed_rows: std::sync::Mutex::default(),
            sticky_nodes: nana_ui_scene_ir::StickyDependencies::default(),
            escaped_nodes: NodeSet::default(),
            placement_live: false,
            origin_bound: NodeSet::default(),
            offset_bound: NodeSet::default(),
            unfollowing: NodeSet::default(),
            move_runs: MoveRunTable::default(),
            rebuild_scratch: RebuildScratch::default(),
            current_build_parent_clips: None,
            nodes: SceneNodes::default(),
            node_order: NodeMap::default(),
            primitives: PrimitiveStore::default(),
            ordered: BTreeMap::new(),
            suppressed_primitives: NodeMap::default(),
            suppressed_build_target: None,
            emitting_node_text: false,
            turned_away: NodeMap::default(),
            build: next_primitive_revision(),
            compositor_projection_dirty: false,
            compositor: CompositorRegistry::default(),
            custom_paint: NodeMap::default(),
            widget_vector_paint: NodeMap::default(),
            dest_group_candidates: 0,
            filter_depth_reported: std::sync::Mutex::new(NodeSet::default()),
            presentation_frame_interval: std::time::Duration::from_millis(16),
            glyph_live: NodeMap::default(),
            gpu_payload_live: NodeMap::default(),
            glyph_objects: NodeMap::default(),
            instance: next_scene_instance(),
            stream_id: next_scene_stream(),
            damage_history: nana_ui_core::DamageHistory::new(),
            corner_shape: nana_ui_core::CornerShape::Round,
            focus_ring: nana_ui_core::FOCUS_RING_METRICS,
            effects: nana_ui_core::EffectTokens::DARK,
        }
    }
}

impl Clone for UiScene {
    fn clone(&self) -> Self {
        let mut nodes = self.nodes.clone();
        for id in self.move_runs.ids() {
            if let Some(node) = nodes.get_mut(&id) {
                std::sync::Arc::make_mut(node).finish_origin_run();
            }
        }
        Self {
            derived: std::sync::Mutex::new(self.derived.lock().expect("scene derived").clone()),
            changes: self.changes,
            changed_rows: std::sync::Mutex::default(),
            sticky_nodes: self.sticky_nodes.clone(),
            escaped_nodes: self.escaped_nodes.clone(),
            placement_live: self.placement_live,
            origin_bound: self.origin_bound.clone(),
            offset_bound: self.offset_bound.clone(),
            unfollowing: self.unfollowing.clone(),
            move_runs: MoveRunTable::default(),
            rebuild_scratch: RebuildScratch::default(),
            current_build_parent_clips: None,
            nodes,
            node_order: self.node_order.clone(),
            primitives: self.primitives.clone(),
            ordered: self.ordered.clone(),
            suppressed_primitives: self.suppressed_primitives.clone(),
            suppressed_build_target: self.suppressed_build_target,
            emitting_node_text: self.emitting_node_text,
            turned_away: self.turned_away.clone(),
            build: self.build,
            compositor_projection_dirty: self.compositor_projection_dirty,
            compositor: self.compositor.clone(),
            custom_paint: self.custom_paint.clone(),
            widget_vector_paint: self.widget_vector_paint.clone(),
            dest_group_candidates: self.dest_group_candidates,
            filter_depth_reported: std::sync::Mutex::new(NodeSet::default()),
            presentation_frame_interval: self.presentation_frame_interval,
            glyph_live: self.glyph_live.clone(),
            gpu_payload_live: self.gpu_payload_live.clone(),
            glyph_objects: self.glyph_objects.clone(),
            instance: next_scene_instance(),
            stream_id: next_scene_stream(),
            damage_history: nana_ui_core::DamageHistory::new(),
            corner_shape: self.corner_shape,
            focus_ring: self.focus_ring,
            effects: self.effects,
        }
    }
}

/// Identity for one write of a primitive, unique across every scene in the
/// process. See [`UiScene::build`].
pub(super) fn next_primitive_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn next_scene_instance() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn next_scene_stream() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// How much of the page a change to what the scene draws can have touched.
#[derive(Debug, Clone, Copy)]
enum DrawnExtent {
    /// Nothing outside this world-space rect draws differently: it covers
    /// both what the change drew before and what it draws now.
    Within(SceneRect),
    /// No bound is known, or the change reaches the whole scene.
    Everything,
}

impl UiScene {
    /// Whether an exact origin-only movement run is active and can receive a
    /// steady `ExtractedMoveRun` update without resending its members.
    #[doc(hidden)]
    pub fn move_run_active(&self, id: u64) -> bool {
        self.move_runs.contains(id)
    }

    #[doc(hidden)]
    pub fn move_run_ids(&self) -> Vec<u64> {
        self.move_runs.run_ids().collect()
    }

    /// Effective local box including a node's active shared origin run.
    #[doc(hidden)]
    pub fn node_local_layout(&self, id: StableNodeId) -> Option<LayoutBox> {
        self.nodes
            .get(&id)
            .map(|node| node.effective_local_layout())
    }

    pub fn new() -> Self {
        Self::default()
    }

    /// The content this scene draws changed, within `extent`.
    ///
    /// This is the one place a content change is published, and it publishes
    /// both halves together: a new [`Self::instance_id`], so nothing recorded
    /// or painted from the previous content stands in for this one, and a
    /// damage entry covering the change, so pixels kept from an earlier
    /// revision of this stream are repainted where it landed. Moving only the
    /// identity would let a consumer repaint nothing onto a kept frame;
    /// moving only the damage would let it reuse what it recorded.
    ///
    /// Call it once the mutation is in place. A call known to have changed
    /// nothing skips it, so that an idle flush keeps both counters and caches
    /// of an unchanged scene still hit; a caller that cannot tell publishes.
    /// Creating a scene (`new`, `Default`,
    /// `Clone`) is a new stream with a fresh identity and an empty history,
    /// not a change to this one, and does not come through here. What the
    /// compositor presents over unchanged content goes through
    /// [`Self::presentation_changed`] instead.
    ///
    /// `why` is what changed, as the delta gathered it or as the caller
    /// names it. It is recorded with [`change::ChangeSet::DRAWN`] beside it,
    /// here and nowhere else: a reader told that the scene was drawn anew is
    /// told so exactly when the instance is another.
    fn drawn_content_changed(&mut self, extent: DrawnExtent, why: change::ChangeSet) {
        self.instance = next_scene_instance();
        self.record_changes(why.or(change::ChangeSet::DRAWN));
        match extent {
            DrawnExtent::Within(rect) => self.damage_history.record(Some(rect)),
            DrawnExtent::Everything => self.damage_history.invalidate_full(),
        };
    }

    /// What is presented changed for the nodes [`Self::instance_id`] still
    /// names: a compositor layer's sample, an isolated group gaining or
    /// losing members, a per-glyph or payload presentation reaching its end
    /// or its clock running backwards, the surface generation.
    ///
    /// Records [`SceneChanges::PRESENTATION_RESTARTED`], with `why` beside
    /// it, and invalidates the damage history in full. No rect describes
    /// such a change, so a frame kept from before it is never a base to
    /// repaint onto. The instance is kept on purpose, and
    /// [`SceneChanges::DRAWN`] is not recorded, so that work keyed on which
    /// nodes and resources the scene holds is not redone for a compositor
    /// tick. It does not mean the primitives stood still: a change of group
    /// membership rewrites the ones it reaches. A consumer deciding whether
    /// a painted frame still shows this scene therefore reads both rows.
    fn presentation_changed(&mut self, why: change::ChangeSet) {
        self.presentation_restarted(why);
        self.damage_history.invalidate_full();
    }

    /// As [`Self::presentation_changed`], for the one change that leaves
    /// the damage history standing: whether any motion is still live.
    fn presentation_restarted(&mut self, why: change::ChangeSet) {
        self.record_changes(why.or(change::ChangeSet::PRESENTED));
    }

    /// Mutation-unique identity. Clone and in-place node-changing
    /// [`Self::apply_delta`] both get a fresh value; idle `apply_delta([], [])`
    /// keeps it so unchanged-scene paint caches still hit.
    pub fn instance_id(&self) -> u64 {
        self.instance
    }

    /// Stable stream identity preserved across in-place mutations and
    /// regenerated on `new`, `Default`, and `Clone`.
    pub fn scene_stream_id(&self) -> u64 {
        self.stream_id
    }

    /// Current monotonically increasing damage revision for this scene stream.
    pub fn damage_revision(&self) -> u64 {
        self.damage_history.rev()
    }

    /// Conservative world-space bounding box of all mutations on
    /// `after_stream` strictly after `after_rev`, or `None` when a full-frame
    /// repaint is required (stream mismatch, full invalidation, or ring
    /// overflow). Returns an empty rect when `after_rev == damage_revision()`.
    pub fn damage_since(&self, after_stream: u64, after_rev: u64) -> Option<SceneRect> {
        if after_stream != self.stream_id {
            return None;
        }
        self.damage_history.union_since(
            after_rev,
            damage::EMPTY_SCENE_RECT,
            damage::union_scene_rect,
        )
    }

    /// How every rounded corner in this scene is shaped. Primitives carry
    /// only their radii; a painter reads the shape once per frame.
    pub const fn corner_shape(&self) -> nana_ui_core::CornerShape {
        self.corner_shape
    }

    /// Shape every rounded corner. The document that extracts into the scene
    /// sets its installed theme's shape here. A change is a new
    /// [`Self::instance_id`], so a painter does not reuse a frame it painted
    /// with the old shape.
    pub fn set_corner_shape(&mut self, shape: nana_ui_core::CornerShape) {
        if self.corner_shape != shape {
            self.corner_shape = shape;
            self.drawn_content_changed(DrawnExtent::Everything, change::ChangeSet::SCENE_STYLE);
        }
    }

    /// The focus ring geometry primitives are built with.
    pub const fn focus_ring(&self) -> nana_ui_core::FocusRingMetrics {
        self.focus_ring
    }

    /// Set the focus ring geometry. The document that extracts into the scene
    /// sets its installed theme's ring here before it applies a delta; a
    /// theme install re-extracts every node, so the change reaches every
    /// ring in the same frame. A change is a new [`Self::instance_id`].
    pub fn set_focus_ring(&mut self, ring: nana_ui_core::FocusRingMetrics) {
        if self.focus_ring != ring {
            self.focus_ring = ring;
            self.drawn_content_changed(DrawnExtent::Everything, change::ChangeSet::SCENE_STYLE);
        }
    }

    /// The installed theme's effect tokens (elevation shadow ramp).
    pub const fn effects(&self) -> nana_ui_core::EffectTokens {
        self.effects
    }

    /// Set the effect tokens used to resolve
    /// [`PaintStyle::elevation`](nana_ui_core::PaintStyle::elevation) on quad
    /// primitives. A change is a new [`Self::instance_id`].
    pub fn set_effects(&mut self, effects: nana_ui_core::EffectTokens) {
        if self.effects != effects {
            self.effects = effects;
            self.drawn_content_changed(DrawnExtent::Everything, change::ChangeSet::SCENE_STYLE);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn primitive_count(&self) -> usize {
        self.primitives.len()
    }

    pub fn primitives(&self) -> impl Iterator<Item = &ScenePrimitive> {
        self.placed_primitives().map(|(_, primitive)| primitive)
    }

    /// [`Self::primitives`], each with where it is held.
    pub(crate) fn placed_primitives(
        &self,
    ) -> impl Iterator<Item = (PrimitiveHandle, &ScenePrimitive)> {
        self.ordered
            .values()
            .filter_map(|&handle| Some((handle, &self.primitives.at(handle)?.primitive)))
    }

    /// The resource of every host-texture and custom-render primitive the
    /// scene paints, in paint order: the slots and renderer resources it
    /// needs this frame. A node may paint several (a menu's row pictures),
    /// so a host keeping textures alive reads them here rather than from
    /// each node's own custom render.
    pub fn custom_resources(&self) -> impl Iterator<Item = &str> {
        self.primitives()
            .filter_map(|primitive| match &primitive.kind {
                ScenePrimitiveKind::HostTexture { texture, .. } => Some(texture.slot.as_ref()),
                ScenePrimitiveKind::Custom { node, .. } => Some(node.resource.as_ref()),
                _ => None,
            })
    }

    /// Lightweight reuse hint for `id` so the extraction pass can reuse
    /// intact floating overlay surfaces without retaining [`ExtractedNode`].
    pub fn node_reuse_info(
        &self,
        id: StableNodeId,
    ) -> Option<nana_ui_scene_ir::SceneReuseInfo<'_>> {
        self.nodes
            .get(&id)
            .map(|meta| nana_ui_scene_ir::SceneReuseInfo::from_overlay(meta.reuse_overlay()))
    }

    /// Where `id`'s box stands on the page now, before any scroll or
    /// transform: the same as [`Self::node_layout_bounds`].
    /// [`Self::draw_node_rect`] maps this space to where it is drawn.
    pub fn node_bounds(&self, id: StableNodeId) -> Option<SceneRect> {
        self.node_layout_bounds(id)
    }

    pub fn is_node_in_subtree(&self, root: StableNodeId, candidate: StableNodeId) -> bool {
        ancestor_ids(&self.nodes, candidate).any(|id| id == root)
    }

    pub fn primitive(&self, id: PrimitiveId) -> Option<&ScenePrimitive> {
        self.primitives.get(&id).map(|held| &held.primitive)
    }

    #[cfg(feature = "test-counters")]
    #[doc(hidden)]
    pub fn __exact_primitive_rect(&self, id: PrimitiveId) -> Option<SceneRect> {
        visibility::exact_primitive_rect(self, id)
    }

    #[cfg(feature = "test-counters")]
    #[doc(hidden)]
    pub fn __audit_retained_projection(&self) {
        #[cfg(debug_assertions)]
        self.audit_retained_projection();
    }

    #[cfg(feature = "test-counters")]
    #[doc(hidden)]
    pub fn __widget_vector_block_count(&self, id: StableNodeId) -> Option<usize> {
        self.widget_vector_paint.get(&id).map(|b| b.len())
    }

    #[cfg(feature = "test-counters")]
    #[doc(hidden)]
    pub fn __widget_vector_paint_empty(&self) -> bool {
        self.widget_vector_paint.is_empty()
    }

    /// The primitive, the rebuild that last wrote it ([`SceneDraw::revision`]),
    /// and how many of its clips it inherited.
    fn primitive_placed_at(
        &self,
        handle: PrimitiveHandle,
    ) -> Option<(&ScenePrimitive, u64, usize)> {
        self.primitives
            .at(handle)
            .map(|held| (&held.primitive, held.build, held.inherited_clips))
    }

    /// Rewrite one primitive kind and bump instance identity.
    ///
    /// Painter tests use this to probe stroke variants without a second
    /// Runtime extraction ABI.
    pub fn replace_primitive_kind(&mut self, id: PrimitiveId, kind: ScenePrimitiveKind) -> bool {
        self.build = next_primitive_revision();
        let build = self.build;
        let Some(handle) = self.primitives.handle_of(&id) else {
            return false;
        };
        self.primitives.update(handle, |held| {
            held.primitive.kind = kind;
            // Anyone keeping a resolved copy of this primitive keys it on
            // the rebuild that wrote it, and this is a write.
            held.build = build;
        });
        self.invalidate_derived_all();
        self.drawn_content_changed(
            DrawnExtent::Everything,
            change::ChangeSet::PRIMITIVE_WRITTEN,
        );
        true
    }

    /// Returns `true` when any retained primitive or isolating group in this
    /// scene carries wide-gamut or HDR authoring colors (`< 0` or `> 1` in
    /// linear scRGB) that require a floating-point working target to avoid
    /// hardware `[0, 1]` clamping. Cached across frames until a scene delta
    /// modifies or removes primitives.
    pub fn has_extended_color(&self) -> bool {
        if let Some(extended) = self.derived_extended_color() {
            return extended;
        }
        let extended = self
            .primitives
            .any_with_trait(store::RowTraits::EXTENDED_COLOR)
            || self
                .nodes
                .values()
                .any(|node| node.flags.contains(NodeMetaFlags::HAS_EXTENDED_COLOR_STYLE))
            || self.compositor.presents_extended_filter();
        self.set_derived_extended_color(extended);
        extended
    }
}

/// The scene's nodes.
///
/// `Arc` rather than the node itself: rebuilding a node's primitives needs an
/// owned handle while `&mut self` inserts them, and an `ExtractedNode` is 784
/// bytes. A container style change rebuilds every descendant, so that clone
/// used to be most of a megabyte of memmove per frame.
#[derive(Debug, Clone, Default)]
pub(super) struct SceneNodes {
    retained: NodeMap<Arc<SceneNodeMeta>>,
    /// Presentation isolation is scene metadata, never a logical style write.
    /// Keeping it beside the retained nodes lets ordering, projection and paint
    /// agree on the same boundaries, including before a layer is promoted.
    opacity_motion: NodeSet,
    /// Nodes whose `filter` the compositor presents (Issue #312): each is a
    /// dest group for as long as a filter track applies, whatever its
    /// logical filter, and its group takes the sampled filter.
    filter_motion: NodeSet,
}

impl std::ops::Deref for SceneNodes {
    type Target = NodeMap<Arc<SceneNodeMeta>>;

    fn deref(&self) -> &Self::Target {
        &self.retained
    }
}

impl std::ops::DerefMut for SceneNodes {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.retained
    }
}

#[cfg(test)]
impl FromIterator<(StableNodeId, Arc<ExtractedNode>)> for SceneNodes {
    fn from_iter<T: IntoIterator<Item = (StableNodeId, Arc<ExtractedNode>)>>(iter: T) -> Self {
        Self {
            retained: iter
                .into_iter()
                .map(|(id, node)| (id, Arc::new(SceneNodeMeta::from_extracted(&node))))
                .collect(),
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests;
