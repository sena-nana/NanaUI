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
//! A row that is filled again and comes out as it was keeps its number
//! ([`super::rows`]): moving one card does not make every other one look new.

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
    /// The plan the operations were copied from, and which of its own.
    pub(super) plan: Option<Arc<FramePlan>>,
    pub(super) ranges: Vec<std::ops::Range<usize>>,
    pub(super) spare: Vec<std::ops::Range<usize>>,
    pub(super) version: u64,
}

impl VisibleDraws {
    pub fn operations(&self) -> &[RenderOperation] {
        &self.operations
    }

    /// Another number whenever these are other operations, in this list or
    /// any other. Zero before there are any.
    pub fn version(&self) -> u64 {
        self.version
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
        self.tables.vouched[at].then(|| self.tables.row_stamps[at])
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
            grouping: tables.grouping,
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
    /// Whether a compositor layer has a part in what the node at `at`
    /// paints, itself or on its hanging surface.
    pub(super) fn presents(&self, at: usize) -> bool {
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
