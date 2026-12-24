//! Consolidated derived scene snapshot (`SceneDerived`).
//!
//! Replaces the six per-scene `Mutex` caches and three `OnceLock` fields with
//! one `Arc<SceneDerived>` guarded by a single mutex. The projection tables
//! carry no key: the tables the scene holds are the tables of the scene as
//! it is, and a pass that changes something they read sets them aside by
//! name -- a delta by their row of [`super::change::reads`], a presentation
//! where it moves what nodes inherit -- with the rows it made stale. The next
//! reader fills those again ([`super::rows`]). No epoch voids them.

use std::sync::Arc;

use super::ancestors::AncestorState;
use super::groups::{dest_group, empty_opacity_groups, is_opacity_group};
use super::rows::StaleRows;
use super::visibility::VisibilityIndex;
use super::*;

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct NodeGpuMotion {
    pub(super) transform_id: u32,
    pub(super) clip_id: u32,
    pub(super) node_opacity: (u32, Option<f32>),
    pub(super) overlay_opacity: (u32, Option<f32>),
}

/// What each node inherits and where it stands: a row a node, at a place it
/// keeps while the scene holds it ([`super::rows`]).
#[derive(Debug, Clone)]
pub(super) struct SceneProjectionTables {
    pub(super) node_index: NodeMap<usize>,
    /// The node of each row, `None` for one that is free. In no order.
    pub(super) node_ids: Vec<Option<StableNodeId>>,
    pub(super) free: Vec<usize>,
    /// The slot of each row among those being filled, only while they are.
    pub(super) slots: Vec<u32>,
    /// The row of each node's parent.
    pub(super) parents: Vec<u32>,
    /// The nodes each row reads that its ancestors need not include, and
    /// the rows that read each of those.
    pub(super) links: NodeMap<Vec<StableNodeId>>,
    pub(super) linked: NodeMap<Vec<StableNodeId>>,
    /// Whether the origins were summed down the frames, and whether the
    /// groups and what the layers present are in the tables.
    pub(super) placement_live: bool,
    pub(super) grouping: bool,
    pub(super) presenting: bool,
    /// When each row last became what it is: the same number twice exactly
    /// if the row is the same both times ([`super::stamps`]).
    pub(super) row_stamps: Vec<u64>,
    /// The nodes whose row the last fill changed, `None` for all of them;
    /// taken by who asked for the fill.
    pub(super) changed: Option<Vec<StableNodeId>>,
    /// Whether what a node paints is all in its row and its primitives, and
    /// no compositor layer has a part in it.
    pub(super) vouched: Vec<bool>,
    pub(super) placed_origins: Vec<[f32; 2]>,
    pub(super) paint_origins: Vec<[f32; 2]>,
    pub(super) draw_parent_states: Vec<AncestorState>,
    /// Whether that state is one only the node itself has, which nothing it
    /// hands down is folded from.
    pub(super) own_states: Vec<bool>,
    /// Whether the node hands down nothing made of its box.
    pub(super) boxes_apart: Vec<bool>,
    pub(super) node_world_transforms: Vec<AffineTransform>,
    pub(super) hanging_transforms: NodeMap<AffineTransform>,
    pub(super) empty_clips: Arc<[ClipRegion]>,
    pub(super) placed_clips: NodeMap<PlacedClips>,
    pub(super) node_opacity_groups: Vec<Arc<[OpacityGroup]>>,
    pub(super) overlay_opacity_groups: Vec<Option<Arc<[OpacityGroup]>>>,
    pub(super) node_layer_factor: Vec<f32>,
    pub(super) overlay_layer_factor: Vec<f32>,
    pub(super) gpu_motion: Vec<NodeGpuMotion>,
}

/// The clip chains of a node's primitives with clips of their own: the slot,
/// the build the chain was placed for, the chain.
pub(super) type PlacedClips = Vec<(u64, u64, Arc<[ClipRegion]>)>;

/// All derived scene data under `UiScene::derived`.
#[derive(Debug, Clone, Default)]
pub(super) struct SceneDerived {
    pub(super) projection: Option<Arc<SceneProjectionTables>>,
    /// The tables last set aside, until a reader has their stale rows
    /// filled.
    pub(super) retired_projection: Option<Arc<SceneProjectionTables>>,
    /// The rows of the retired tables that are not the scene's any more.
    pub(super) stale_rows: StaleRows,
    pub(super) frame_plan: Option<Arc<FramePlan>>,
    pub(super) visibility: Option<Arc<VisibilityIndex>>,
    pub(super) extended_color: Option<bool>,
}

impl SceneDerived {
    /// Sets the projection tables aside: `stale` of them is not the scene's
    /// any more.
    pub(super) fn retire_projection(&mut self, stale: StaleRows) {
        if let Some(tables) = self.projection.take() {
            self.retired_projection = Some(tables);
            self.stale_rows = stale;
        } else if self.retired_projection.is_some() {
            self.stale_rows.absorb(stale);
        }
        if let Some(retired) = &self.retired_projection
            && self.stale_rows.outgrew(retired.node_index.len())
        {
            self.retired_projection = None;
            self.stale_rows = StaleRows::default();
        }
    }
}

impl SceneProjectionTables {
    /// The first table in which `self` and `fresh` differ, for
    /// [`UiScene::audit_retained_projection`].
    ///
    /// Every field is named here, compared or set aside with its reason: a
    /// table added to the struct and not to this list does not compile.
    ///
    /// A placed clip chain is read only while its primitive is at the build
    /// the chain was placed for (`live_build`), and a primitive with no chain
    /// has one placed as it is drawn: so the chains held for a build no
    /// primitive is at, and the ones not held, are in no draw.
    /// Rows are compared by node: their places are each table's own.
    #[cfg(debug_assertions)]
    pub(super) fn mismatch(
        &self,
        fresh: &Self,
        live_build: impl Fn(PrimitiveId) -> Option<u64>,
    ) -> Option<&'static str> {
        let Self {
            node_index,
            node_ids,
            free,
            slots,
            parents,
            links,
            linked,
            placement_live,
            grouping,
            presenting,
            // When a row became what it is, which a build with no earlier
            // one beside it does not know.
            row_stamps: _,
            changed: _,
            vouched,
            placed_origins,
            paint_origins,
            draw_parent_states,
            own_states,
            boxes_apart,
            node_world_transforms,
            hanging_transforms,
            // The empty chain, the same in every build.
            empty_clips: _,
            placed_clips,
            node_opacity_groups,
            overlay_opacity_groups,
            node_layer_factor,
            overlay_layer_factor,
            gpu_motion,
        } = self;
        let above = |tables: &Self, at: usize| {
            (tables.parents[at] != u32::MAX).then(|| tables.node_ids[tables.parents[at] as usize])
        };
        let sorted = |ids: Option<&Vec<StableNodeId>>| {
            let mut ids = ids.cloned().unwrap_or_default();
            ids.sort_unstable();
            ids
        };
        if node_index.len() != fresh.node_index.len()
            || node_index.len() + free.len() != node_ids.len()
        {
            return Some("node_index");
        }
        if *placement_live != fresh.placement_live
            || *grouping != fresh.grouping
            || *presenting != fresh.presenting
        {
            return Some("what the tables hold");
        }
        if links.len() != fresh.links.len() || linked.len() != fresh.linked.len() {
            return Some("links");
        }
        if *hanging_transforms != fresh.hanging_transforms {
            return Some("hanging_transforms");
        }
        if placed_clips.iter().any(|(&node, chains)| {
            chains.iter().any(|held| {
                live_build(PrimitiveId { node, slot: held.0 }) == Some(held.1)
                    && !fresh
                        .placed_clips
                        .get(&node)
                        .is_some_and(|chains| chains.contains(held))
            })
        }) {
            return Some("placed_clips");
        }
        for (&id, &at) in node_index {
            let Some(&to) = fresh.node_index.get(&id) else {
                return Some("node_index");
            };
            macro_rules! row {
                ($($table:ident),* $(,)?) => {
                    [$((stringify!($table), $table[at] != fresh.$table[to]),)*]
                };
            }
            let motion = |motion: &NodeGpuMotion| {
                let NodeGpuMotion {
                    transform_id,
                    clip_id,
                    node_opacity,
                    overlay_opacity,
                } = *motion;
                (transform_id, clip_id, node_opacity, overlay_opacity)
            };
            // A hanging surface is in the tables while something asks for
            // it, and may stay there when nothing does any more.
            let hangs = !*grouping || fresh.overlay_opacity_groups[to].is_some();
            let differs = row![
                vouched,
                placed_origins,
                paint_origins,
                draw_parent_states,
                own_states,
                boxes_apart,
                node_world_transforms,
            ]
            .into_iter()
            .chain([
                ("node_ids", node_ids[at] != Some(id)),
                ("slots", slots[at] != u32::MAX),
                (
                    "parents",
                    parents[at] != u32::MAX && above(self, at) != above(fresh, to),
                ),
                (
                    "parents",
                    (parents[at] == u32::MAX) != (fresh.parents[to] == u32::MAX),
                ),
                (
                    "links",
                    sorted(links.get(&id)) != sorted(fresh.links.get(&id))
                        || sorted(linked.get(&id)) != sorted(fresh.linked.get(&id)),
                ),
            ])
            .find_map(|(table, differs)| differs.then_some(table));
            if differs.is_some() {
                return differs;
            }
            if *grouping {
                if node_opacity_groups[at] != fresh.node_opacity_groups[to] {
                    return Some("node_opacity_groups");
                }
                if hangs && overlay_opacity_groups[at] != fresh.overlay_opacity_groups[to] {
                    return Some("overlay_opacity_groups");
                }
            }
            if *presenting {
                if node_layer_factor[at] != fresh.node_layer_factor[to]
                    || overlay_layer_factor[at] != fresh.overlay_layer_factor[to]
                {
                    return Some("layer_factor");
                }
                if motion(&gpu_motion[at]) != motion(&fresh.gpu_motion[to]) {
                    return Some("gpu_motion");
                }
            }
        }
        None
    }

    pub(super) fn node_idx(&self, id: StableNodeId) -> Option<usize> {
        self.node_index.get(&id).copied()
    }

    pub(super) fn placed_origin(&self, id: StableNodeId) -> Option<[f32; 2]> {
        self.node_index
            .get(&id)
            .map(|&idx| self.placed_origins[idx])
    }

    pub(super) fn draw_parent_state(&self, id: StableNodeId) -> Option<&AncestorState> {
        self.node_index
            .get(&id)
            .map(|&idx| &self.draw_parent_states[idx])
    }

    pub(super) fn node_world_transform(&self, id: StableNodeId) -> Option<AffineTransform> {
        self.node_index
            .get(&id)
            .map(|&idx| self.node_world_transforms[idx])
    }

    pub(super) fn hanging_transform(&self, id: StableNodeId) -> Option<AffineTransform> {
        self.hanging_transforms.get(&id).copied()
    }

    /// The chain placed for the primitive `id` as `build` left it.
    pub(super) fn placed_chain(&self, id: PrimitiveId, build: u64) -> Option<&Arc<[ClipRegion]>> {
        self.placed_clips
            .get(&id.node)?
            .iter()
            .find(|(slot, of, _)| *slot == id.slot && *of == build)
            .map(|(_, _, chain)| chain)
    }

    pub(super) fn empty_clips(&self) -> &Arc<[ClipRegion]> {
        &self.empty_clips
    }

    pub(super) fn opacity_groups(&self, vn: VisualNode) -> Arc<[OpacityGroup]> {
        if self.node_opacity_groups.is_empty() {
            return empty_opacity_groups();
        }
        match vn {
            VisualNode::Node(id) => self
                .node_index
                .get(&id)
                .map_or_else(empty_opacity_groups, |&idx| {
                    Arc::clone(&self.node_opacity_groups[idx])
                }),
            VisualNode::Overlay(id) => self
                .node_index
                .get(&id)
                .and_then(|&idx| self.overlay_opacity_groups[idx].as_ref())
                .map_or_else(empty_opacity_groups, Arc::clone),
        }
    }

    /// What `vn`'s layers do to the opacity of what it paints: its own
    /// layer's factor over every one above it.
    pub(super) fn layer_factor(&self, vn: VisualNode) -> f32 {
        if self.node_layer_factor.is_empty() {
            return 1.0;
        }
        let Some(&idx) = self.node_index.get(&vn.node_id()) else {
            return 1.0;
        };
        match vn {
            VisualNode::Node(_) => self.node_layer_factor[idx],
            VisualNode::Overlay(_) => self.overlay_layer_factor[idx],
        }
    }

    /// The transform track of `vn`'s own layer, `0` for none.
    pub(super) fn gpu_transform_id(&self, vn: VisualNode) -> u32 {
        match vn {
            VisualNode::Node(id) if !self.gpu_motion.is_empty() => self
                .node_index
                .get(&id)
                .map_or(0, |&idx| self.gpu_motion[idx].transform_id),
            _ => 0,
        }
    }

    pub(super) fn gpu_clip_id(&self, node: StableNodeId) -> u32 {
        if self.gpu_motion.is_empty() {
            return 0;
        }
        let Some(&idx) = self.node_index.get(&node) else {
            return 0;
        };
        self.gpu_motion[idx].clip_id
    }

    /// The opacity track the painter evaluates for what `vn` paints, and
    /// the layer opacity it stands for: `vn`'s own, else the nearest one
    /// above it that no group between them composites.
    pub(super) fn gpu_opacity(&self, vn: VisualNode) -> (u32, Option<f32>) {
        if self.gpu_motion.is_empty() {
            return (0, None);
        }
        let Some(&idx) = self.node_index.get(&vn.node_id()) else {
            return (0, None);
        };
        let entry = self.gpu_motion[idx];
        match vn {
            VisualNode::Node(_) => entry.node_opacity,
            VisualNode::Overlay(_) => entry.overlay_opacity,
        }
    }
}

impl UiScene {
    pub(super) fn take_derived(&mut self) -> Option<SceneDerived> {
        self.derived
            .get_mut()
            .expect("scene derived")
            .take()
            .map(Arc::unwrap_or_clone)
    }

    pub(super) fn store_derived(&mut self, derived: SceneDerived) {
        let keep = derived.projection.is_some()
            || derived.retired_projection.is_some()
            || derived.frame_plan.is_some()
            || derived.visibility.is_some()
            || derived.extended_color.is_some();
        *self.derived.get_mut().expect("scene derived") = keep.then(|| Arc::new(derived));
    }

    pub(super) fn invalidate_derived_all(&mut self) {
        let mut derived = self.take_derived().unwrap_or_default();
        derived.retire_projection(StaleRows::every());
        self.store_derived(SceneDerived {
            retired_projection: derived.retired_projection,
            stale_rows: derived.stale_rows,
            ..SceneDerived::default()
        });
    }

    #[cfg(test)]
    pub(super) fn has_visibility_index(&self) -> bool {
        self.derived
            .lock()
            .expect("scene derived")
            .as_ref()
            .is_some_and(|d| d.visibility.is_some())
    }

    /// The projection tables the scene holds, if it holds any: never built
    /// here, unlike [`Self::derived_projection`].
    #[cfg(debug_assertions)]
    pub(super) fn held_projection(&self) -> Option<Arc<SceneProjectionTables>> {
        self.derived
            .lock()
            .expect("scene derived")
            .as_ref()
            .and_then(|d| d.projection.as_ref())
            .map(Arc::clone)
    }

    /// The tables set aside and which of their rows are stale.
    #[cfg(debug_assertions)]
    pub(super) fn retired_projection(&self) -> Option<(Arc<SceneProjectionTables>, StaleRows)> {
        let guard = self.derived.lock().expect("scene derived");
        let derived = guard.as_ref()?;
        Some((
            Arc::clone(derived.retired_projection.as_ref()?),
            derived.stale_rows.clone(),
        ))
    }

    pub(super) fn derived_frame_plan(&self) -> Option<Arc<FramePlan>> {
        self.derived
            .lock()
            .expect("scene derived")
            .as_ref()
            .and_then(|d| d.frame_plan.clone())
    }

    pub(super) fn set_derived_frame_plan(&self, plan: Arc<FramePlan>) {
        let mut guard = self.derived.lock().expect("scene derived");
        let derived = Arc::make_mut(guard.get_or_insert_with(|| Arc::new(SceneDerived::default())));
        derived.frame_plan = Some(plan);
    }

    pub(super) fn derived_visibility(&self) -> Option<Arc<VisibilityIndex>> {
        self.derived
            .lock()
            .expect("scene derived")
            .as_ref()
            .and_then(|d| d.visibility.as_ref().map(Arc::clone))
    }

    pub(super) fn set_derived_visibility(&self, visibility: Arc<VisibilityIndex>) {
        let mut guard = self.derived.lock().expect("scene derived");
        let derived = Arc::make_mut(guard.get_or_insert_with(|| Arc::new(SceneDerived::default())));
        derived.visibility = Some(visibility);
    }

    pub(super) fn derived_extended_color(&self) -> Option<bool> {
        self.derived
            .lock()
            .expect("scene derived")
            .as_ref()
            .and_then(|d| d.extended_color)
    }

    pub(super) fn set_derived_extended_color(&self, extended: bool) {
        let mut guard = self.derived.lock().expect("scene derived");
        let derived = Arc::make_mut(guard.get_or_insert_with(|| Arc::new(SceneDerived::default())));
        derived.extended_color = Some(extended);
    }

    pub(super) fn derived_projection(&self) -> Arc<SceneProjectionTables> {
        debug_assert!(
            !self.rebuild_scratch.active,
            "primitive rebuild requested a scene projection"
        );
        // Taken, not read: with nobody else holding the retired tables they
        // are filled where they are. Another thread asking meanwhile finds
        // none and builds its own.
        let (retired, stale) = {
            let mut guard = self.derived.lock().expect("scene derived");
            if let Some(tables) = guard.as_ref().and_then(|d| d.projection.as_ref()) {
                return Arc::clone(tables);
            }
            guard.as_mut().map_or_else(Default::default, |derived| {
                let derived = Arc::make_mut(derived);
                (
                    derived.retired_projection.take(),
                    std::mem::take(&mut derived.stale_rows),
                )
            })
        };
        let mut built = self.fill_projection(retired.map(Arc::unwrap_or_clone), stale);
        let changed = built.changed.replace(Vec::new());
        let built = Arc::new(built);
        #[cfg(any(test, feature = "test-counters"))]
        super::derived_counts::projection_built();
        let mut guard = self.derived.lock().expect("scene derived");
        if let Some(existing) = guard.as_ref().and_then(|d| d.projection.as_ref()) {
            return Arc::clone(existing);
        }
        let derived = Arc::make_mut(guard.get_or_insert_with(|| Arc::new(SceneDerived::default())));
        derived.projection = Some(Arc::clone(&built));
        let mut log = self.changed_rows.lock().expect("changed rows");
        match changed {
            Some(changed) => changed.into_iter().for_each(|node| log.push(node)),
            None => log.everything(),
        }
        built
    }

    /// The tables of the scene as it is, from nothing.
    #[cfg(debug_assertions)]
    pub(super) fn build_projection_tables(&self) -> SceneProjectionTables {
        self.fill_projection(None, StaleRows::default())
    }

    /// The group `id` itself is composed as, if it is one: as the tables
    /// hold it, but for where its masks are placed.
    pub(super) fn own_opacity_group(&self, id: StableNodeId) -> Option<OpacityGroup> {
        self.visual_node_own_opacity_group_at(VisualNode::Node(id), [0.0, 0.0])
    }

    pub(super) fn visual_node_own_opacity_group_at(
        &self,
        vn: VisualNode,
        placed_origin: [f32; 2],
    ) -> Option<OpacityGroup> {
        match vn {
            VisualNode::Node(id) => {
                let candidate = self.nodes.get(&id)?;
                is_opacity_group(&self.nodes, candidate).then(|| {
                    let placed = LayoutBox {
                        x: placed_origin[0],
                        y: placed_origin[1],
                        ..candidate.layout
                    };
                    let mut group = dest_group(&self.nodes, id, candidate, placed);
                    let presents = !SceneTraits::has(candidate, SceneTraits::SPLITS_CHILDREN);
                    let filter_motion_id = if presents {
                        self.gpu_motion_id_for(id, 6)
                    } else {
                        0
                    };
                    let opacity_motion_id = if presents {
                        self.gpu_motion_id_for(id, 1)
                    } else {
                        0
                    };
                    group.filter_motion_id = filter_motion_id;
                    group.opacity_motion_id = opacity_motion_id;
                    group.opacity = if opacity_motion_id != 0 {
                        1.0
                    } else {
                        self.resolved_local_opacity(candidate)
                    };
                    if let Some(filter) = self.compositor.effect(id).filter(|_| presents) {
                        group.filter = filter;
                    }
                    group.filter = group.filter.with_blur_cap(ColorFilter::blur_cap(
                        candidate.flags.contains(NodeMetaFlags::WIDE_FILTER_BLUR),
                    ));
                    if let Some(streak) = self.compositor.motion_streak(id).filter(|_| presents) {
                        group.motion_streak = streak;
                    }
                    group
                })
            }
            VisualNode::Overlay(id) => self.visual_node_overlay_opacity_group(id),
        }
    }

    pub(super) fn own_gpu_opacity_pair(
        &self,
        vn: VisualNode,
        node: &SceneNodeMeta,
    ) -> (u32, Option<f32>) {
        let triggered = SceneTraits::has(node, SceneTraits::SPLITS_CHILDREN);
        let id = match vn {
            VisualNode::Node(id) if !triggered => self.gpu_motion_id_for(id, 1),
            VisualNode::Overlay(id) if triggered => self.gpu_motion_id_for(id, 1),
            _ => 0,
        };
        if id == 0 {
            return (0, None);
        }
        let layer_opacity = self.compositor_layer(node.id).map(|l| l.opacity);
        (id, layer_opacity)
    }
}
