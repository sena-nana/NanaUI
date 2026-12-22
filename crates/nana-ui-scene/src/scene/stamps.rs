//! Which primitives draw as they did: the scene says, so a painter does not
//! have to find out.
//!
//! What a primitive draws is made of two things: the primitive, and the row
//! its node has in the projection tables (where it stands, how it is
//! transformed, what cuts it, the groups it is composited in). The scene
//! numbers every write of the first ([`super::store`]) and every change of
//! the second (`row_stamps`, below), from one counter no two events in the
//! process share. A [`DrawStamp`] is the two numbers: a painter that kept
//! what it made of a primitive beside its stamp knows from the stamp alone
//! that the primitive draws the same.
//!
//! The tables are built whole, and a row that comes out as it was keeps its
//! number: moving one card does not make every other one look new.

use super::derived::SceneProjectionTables;
use super::store::RowTraits;
use super::*;

/// What a primitive drew when the scene was asked: equal between two frames,
/// of any scene, only if [`UiScene::draw_primitive_at`], what the compositor
/// encodes for it and the groups it is painted in are all the same in both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawStamp {
    primitive: u64,
    row: u64,
}

/// The operations of a frame and where the primitive of each is held.
#[derive(Debug, Clone, Default)]
pub struct VisibleDraws {
    pub(super) operations: Vec<RenderOperation>,
    pub(super) handles: Vec<PrimitiveHandle>,
}

impl VisibleDraws {
    pub fn operations(&self) -> &[RenderOperation] {
        &self.operations
    }

    /// Where the primitive of each of [`Self::operations`] is held.
    pub fn handles(&self) -> &[PrimitiveHandle] {
        &self.handles
    }
}

/// Reads [`DrawStamp`]s off a scene that does not change meanwhile.
pub struct DrawStamps<'a> {
    scene: &'a UiScene,
    tables: Arc<SceneProjectionTables>,
    presenting: bool,
    grouping: bool,
    /// The last node asked for and its answer: a node's primitives mostly
    /// come one after another.
    last: Option<(StableNodeId, Option<u64>)>,
}

impl DrawStamps<'_> {
    /// The stamp of what is held at `handle`, or `None` for a primitive the
    /// scene does not vouch for: one a compositor layer presents, which is
    /// sampled anew every frame, or one that is not held.
    pub fn get(&mut self, handle: PrimitiveHandle) -> Option<DrawStamp> {
        let store = &self.scene.primitives;
        // A handle from before the scene gave places back.
        if handle.index() >= store.places() {
            return None;
        }
        // Painted in the groups and under the layers of its node's visual
        // parent, which its node's row does not hold.
        if (self.presenting || self.grouping)
            && store.traits_at(handle).has(RowTraits::OUTSIDE_OWN_LAYER)
        {
            return None;
        }
        let node = store.node_at(handle);
        let row = match self.last {
            Some((of, row)) if of == node => row,
            _ => {
                let row = self.row(node);
                self.last = Some((node, row));
                row
            }
        }?;
        let primitive = store.written_at(handle);
        (primitive != 0).then_some(DrawStamp { primitive, row })
    }

    fn row(&self, node: StableNodeId) -> Option<u64> {
        let at = self.tables.node_idx(node)?;
        if self.presenting
            && (self.tables.presents(at) || self.scene.compositor.clip(node).is_some())
        {
            return None;
        }
        Some(self.tables.row_stamps[at])
    }
}

impl UiScene {
    /// What each primitive draws now, to compare with what it drew when a
    /// reader last asked.
    pub fn draw_stamps(&self) -> DrawStamps<'_> {
        let tables = self.derived_projection();
        DrawStamps {
            scene: self,
            presenting: self.compositor.has_presentation(),
            grouping: !tables.node_opacity_groups.is_empty(),
            tables,
            last: None,
        }
    }

    /// How many places the scene holds primitives at: every
    /// [`PrimitiveHandle::index`] is below it.
    pub fn primitive_places(&self) -> usize {
        self.primitives.places()
    }

    /// Gives back the places of a page much larger than this one.
    pub(super) fn compact_primitives(&mut self) {
        self.primitives.compact();
        for (key, handle) in &mut self.ordered {
            *handle = self
                .primitives
                .handle_of(&PrimitiveId {
                    node: key.node,
                    slot: key.slot,
                })
                .expect("an ordered primitive is held");
        }
    }
}

impl SceneProjectionTables {
    /// Numbers each row: as `retired`, the tables these stand in for, did if
    /// the row is the same there, and with a new number otherwise.
    pub(super) fn stamp_rows(&mut self, retired: Option<&Self>) {
        let rows = self.node_ids.len();
        let Some(retired) = retired else {
            self.row_stamps = (0..rows).map(|_| next_primitive_revision()).collect();
            return;
        };
        let mut same = SameRows {
            hanging: !(self.hanging_transforms.is_empty() && retired.hanging_transforms.is_empty()),
            grouping: !(self.node_opacity_groups.is_empty()
                && retired.node_opacity_groups.is_empty()),
            clips: None,
            fresh: self,
            retired,
        };
        let stand = Arc::ptr_eq(&self.node_ids, &retired.node_ids);
        self.row_stamps = (0..rows)
            .map(|at| {
                let id = self.node_ids[at];
                // Where it was, unless the tree changed above it.
                let was = if stand || retired.node_ids.get(at) == Some(&id) {
                    Some(at)
                } else {
                    retired.node_idx(id)
                };
                was.filter(|&was| same.row(at, was))
                    .map_or_else(next_primitive_revision, |was| retired.row_stamps[was])
            })
            .collect();
    }

    /// Whether a compositor layer has a part in what the node at `at`
    /// paints, itself or on its hanging surface.
    fn presents(&self, at: usize) -> bool {
        let neutral = |factors: &[f32]| factors.get(at).is_none_or(|factor| *factor == 1.0);
        !neutral(&self.node_layer_factor)
            || !neutral(&self.overlay_layer_factor)
            || self.gpu_motion.get(at).is_some_and(|motion| {
                motion.transform_id != 0
                    || motion.clip_id != 0
                    || motion.node_opacity.0 != 0
                    || motion.overlay_opacity.0 != 0
            })
    }
}

/// No groups, whether the tables say so with an empty list or by holding no
/// table of them.
fn same_groups(a: Option<&Arc<[OpacityGroup]>>, b: Option<&Arc<[OpacityGroup]>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
        (Some(only), None) | (None, Some(only)) => only.is_empty(),
        (None, None) => true,
    }
}

/// Compares the rows of two builds of the tables: every table a draw reads
/// by its node. A primitive's own chain of clips (`placed_clips`) is made of
/// its node's row and the primitive alone.
struct SameRows<'a> {
    fresh: &'a SceneProjectionTables,
    retired: &'a SceneProjectionTables,
    /// Whether either has a hanging surface, or a group.
    hanging: bool,
    grouping: bool,
    /// The last two chains found to be the same: the nodes in one box share
    /// theirs.
    clips: Option<(*const [ClipRegion], *const [ClipRegion])>,
}

impl SameRows<'_> {
    fn row(&mut self, at: usize, was: usize) -> bool {
        let (fresh, retired) = (self.fresh, self.retired);
        let (state, before) = (
            &fresh.draw_parent_states[at],
            &retired.draw_parent_states[was],
        );
        fresh.paint_origins[at] == retired.paint_origins[was]
            && fresh.placed_origins[at] == retired.placed_origins[was]
            && fresh.node_world_transforms[at] == retired.node_world_transforms[was]
            && state.0 == before.0
            && state.1 == before.1
            && state.3 == before.3
            && self.same_clips(&state.2, &before.2)
            && (!self.hanging || {
                let id = &fresh.node_ids[at];
                fresh.hanging_transforms.get(id) == retired.hanging_transforms.get(id)
            })
            && (!self.grouping
                || same_groups(
                    fresh.node_opacity_groups.get(at),
                    retired.node_opacity_groups.get(was),
                ) && same_groups(
                    fresh
                        .overlay_opacity_groups
                        .get(at)
                        .and_then(Option::as_ref),
                    retired
                        .overlay_opacity_groups
                        .get(was)
                        .and_then(Option::as_ref),
                ))
    }

    fn same_clips(&mut self, a: &Arc<[ClipRegion]>, b: &Arc<[ClipRegion]>) -> bool {
        if a.is_empty() && b.is_empty() {
            return true;
        }
        let pair = (Arc::as_ptr(a), Arc::as_ptr(b));
        if self
            .clips
            .is_some_and(|last| std::ptr::eq(last.0, pair.0) && std::ptr::eq(last.1, pair.1))
        {
            return true;
        }
        let same = Arc::ptr_eq(a, b) || a == b;
        if same {
            self.clips = Some(pair);
        }
        same
    }
}

/// What a stamp promises, checked against everything a painter reads.
#[cfg(test)]
pub(super) mod check {
    use super::*;
    use std::cell::RefCell;

    /// All a painter reads of a primitive, beside its stamp.
    #[derive(PartialEq, Debug, Clone)]
    pub(in super::super) struct Drawn {
        pub(in super::super) stamp: Option<DrawStamp>,
        pub(in super::super) primitive: ScenePrimitive,
        origin: [f32; 2],
        transform: AffineTransform,
        clips: Arc<[ClipRegion]>,
        paint_opacity: f32,
        encode: CompositorPaintEncode,
        groups: Arc<[OpacityGroup]>,
    }

    pub(in super::super) fn drawn(scene: &UiScene) -> Vec<Drawn> {
        let mut stamps = scene.draw_stamps();
        scene
            .placed_primitives()
            .filter_map(|(handle, primitive)| {
                let draw = scene.draw_primitive_at(handle)?;
                assert_eq!(draw.primitive.id, primitive.id);
                // Where a primitive is in the paint order is no draw's business.
                let mut primitive = primitive.clone();
                primitive.document_order = 0;
                Some(Drawn {
                    stamp: stamps.get(handle),
                    origin: draw.origin,
                    transform: draw.transform,
                    paint_opacity: draw.paint_opacity,
                    encode: scene.compositor_primitive_encode(
                        &primitive,
                        draw.transform,
                        draw.paint_opacity,
                    ),
                    clips: draw.clips,
                    groups: scene.primitive_opacity_groups(&primitive),
                    primitive,
                })
            })
            .collect()
    }

    thread_local! {
        /// Every stamp this test has seen, of any scene, and what it stood for.
        static SEEN: RefCell<HashMap<(u64, u64), Drawn>> = RefCell::new(HashMap::new());
    }

    /// Asserts that whatever is stamped as something was before draws as it
    /// did. The scene is left with the artifacts it had.
    pub(in super::super) fn audit(scene: &UiScene) {
        let held = scene.derived.lock().expect("derived").clone();
        let now = drawn(scene);
        *scene.derived.lock().expect("derived") = held;
        SEEN.with_borrow_mut(|seen| {
            for draw in now {
                let Some(stamp) = draw.stamp else { continue };
                match seen.entry((stamp.primitive, stamp.row)) {
                    std::collections::hash_map::Entry::Occupied(was) => {
                        assert_eq!(was.get(), &draw, "stamped as before, and drawn otherwise");
                    }
                    std::collections::hash_map::Entry::Vacant(new) => {
                        new.insert(draw);
                    }
                }
            }
        });
    }
}
