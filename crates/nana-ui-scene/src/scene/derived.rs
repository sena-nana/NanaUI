//! Consolidated derived scene snapshot (`SceneDerived`).
//!
//! Replaces the six per-scene `Mutex` caches and three `OnceLock` fields with
//! one `Arc<SceneDerived>` guarded by a single mutex. Projection tables are
//! populated in one iterative pre-order pass over the node tree (safe up to
//! `MAX_TREE_DEPTH` on small thread stacks). They carry no key: the tables
//! the scene holds are the tables of the scene as it is, and a pass that
//! changes something they read sets them aside by name -- a delta by their
//! row of [`super::change::reads`], a presentation where it moves what
//! nodes inherit. No epoch voids them.

use std::collections::HashMap;
use std::sync::Arc;

use super::ancestors::{Ancestor3d, AncestorState, MAX_ANCESTOR_DEPTH, clip_link};
use super::attributes::compose_world_local;
use super::groups::{
    dest_group, empty_opacity_groups, inherited_visual_opacity_groups, is_opacity_group,
    visual_is_opacity_group,
};
use super::order::collect_preorder_nodes;
use super::visibility::VisibilityIndex;
use super::*;

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct NodeGpuMotion {
    pub(super) transform_id: u32,
    pub(super) clip_id: u32,
    pub(super) node_opacity: (u32, Option<f32>),
    pub(super) overlay_opacity: (u32, Option<f32>),
}

/// Immutable per-node & per-primitive tables derived in one iterative pre-order
/// pass over `UiScene::nodes`.
#[derive(Debug, Clone)]
pub(super) struct SceneProjectionTables {
    /// The row of each node, shared with the tables these stand in for while
    /// the tree is the same.
    pub(super) node_index: Arc<NodeMap<usize>>,
    /// The node of each row: the tree in pre-order.
    pub(super) node_ids: Arc<[StableNodeId]>,
    /// When each row last became what it is: the same number in two builds
    /// exactly if the row is the same in both ([`super::stamps`]).
    pub(super) row_stamps: Vec<u64>,
    pub(super) placed_origins: Vec<[f32; 2]>,
    pub(super) paint_origins: Vec<[f32; 2]>,
    pub(super) draw_parent_states: Vec<AncestorState>,
    pub(super) node_world_transforms: Vec<AffineTransform>,
    pub(super) hanging_transforms: NodeMap<AffineTransform>,
    pub(super) empty_clips: Arc<[ClipRegion]>,
    pub(super) placed_clips: HashMap<PrimitiveId, (u64, Arc<[ClipRegion]>)>,
    pub(super) node_opacity_groups: Vec<Arc<[OpacityGroup]>>,
    pub(super) overlay_opacity_groups: Vec<Option<Arc<[OpacityGroup]>>>,
    pub(super) node_layer_factor: Vec<f32>,
    pub(super) overlay_layer_factor: Vec<f32>,
    pub(super) gpu_motion: Vec<NodeGpuMotion>,
}

/// The node of each row, and the row of each node.
type RowOrder = (Arc<[StableNodeId]>, Arc<NodeMap<usize>>);

/// All derived scene data under `UiScene::derived`.
#[derive(Debug, Clone, Default)]
pub(super) struct SceneDerived {
    pub(super) projection: Option<Arc<SceneProjectionTables>>,
    /// The tables last set aside, until the ones built in their place have
    /// said which rows are the same.
    pub(super) retired_projection: Option<Arc<SceneProjectionTables>>,
    /// Whether the tree changed since the retired tables were built, and
    /// their rows are in another order than the next ones.
    pub(super) rows_reordered: bool,
    pub(super) frame_plan: Option<Arc<FramePlan>>,
    pub(super) visibility: Option<Arc<VisibilityIndex>>,
    pub(super) extended_color: Option<bool>,
}

impl SceneDerived {
    /// Sets the projection tables aside: they are not the scene's any more.
    pub(super) fn retire_projection(&mut self) {
        if let Some(tables) = self.projection.take() {
            self.retired_projection = Some(tables);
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
    #[cfg(debug_assertions)]
    pub(super) fn mismatch(
        &self,
        fresh: &Self,
        live_build: impl Fn(PrimitiveId) -> Option<u64>,
    ) -> Option<&'static str> {
        macro_rules! whole {
            ($($table:ident),* $(,)?) => {{
                let Self {
                    $($table,)*
                    // The empty chain, the same in every build.
                    empty_clips: _,
                    placed_clips,
                    gpu_motion,
                    // When a row became what it is, which a build with no
                    // earlier one beside it does not know.
                    row_stamps: _,
                } = self;
                [
                    $((stringify!($table), *$table != fresh.$table),)*
                    (
                        "placed_clips",
                        placed_clips.iter().any(|(&id, held)| {
                            live_build(id) == Some(held.0)
                                && fresh.placed_clips.get(&id) != Some(held)
                        }),
                    ),
                    (
                        "gpu_motion",
                        gpu_motion.len() != fresh.gpu_motion.len()
                            || gpu_motion.iter().zip(&fresh.gpu_motion).any(|(held, fresh)| {
                                let NodeGpuMotion {
                                    transform_id,
                                    clip_id,
                                    node_opacity,
                                    overlay_opacity,
                                } = *held;
                                (transform_id, clip_id, node_opacity, overlay_opacity)
                                    != (
                                        fresh.transform_id,
                                        fresh.clip_id,
                                        fresh.node_opacity,
                                        fresh.overlay_opacity,
                                    )
                            }),
                    ),
                ]
            }};
        }
        whole![
            node_index,
            node_ids,
            placed_origins,
            paint_origins,
            draw_parent_states,
            node_world_transforms,
            hanging_transforms,
            node_opacity_groups,
            overlay_opacity_groups,
            node_layer_factor,
            overlay_layer_factor,
        ]
        .into_iter()
        .find_map(|(table, differs)| differs.then_some(table))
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
        derived.retire_projection();
        self.store_derived(SceneDerived {
            retired_projection: derived.retired_projection,
            rows_reordered: derived.rows_reordered,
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

    /// The tables of the scene as it is, in place of `retired`, built when
    /// the tree was the same if `rows_stand`.
    fn build_projection_after(
        &self,
        retired: Option<&SceneProjectionTables>,
        rows_stand: bool,
    ) -> SceneProjectionTables {
        let order = retired
            .filter(|_| rows_stand)
            .map(|tables| (Arc::clone(&tables.node_ids), Arc::clone(&tables.node_index)));
        let mut built = self.build_projection_rows(order);
        built.stamp_rows(retired);
        built
    }

    pub(super) fn derived_projection(&self) -> Arc<SceneProjectionTables> {
        debug_assert!(
            !self.rebuild_scratch.active,
            "primitive rebuild requested a scene projection"
        );
        let retired = {
            let guard = self.derived.lock().expect("scene derived");
            if let Some(tables) = guard.as_ref().and_then(|d| d.projection.as_ref()) {
                return Arc::clone(tables);
            }
            guard
                .as_ref()
                .and_then(|d| Some((d.retired_projection.clone()?, !d.rows_reordered)))
        };
        let built = Arc::new(self.build_projection_after(
            retired.as_ref().map(|(tables, _)| tables.as_ref()),
            retired.as_ref().is_some_and(|(_, stand)| *stand),
        ));
        drop(retired);
        #[cfg(any(test, feature = "test-counters"))]
        super::derived_counts::projection_built();
        let mut guard = self.derived.lock().expect("scene derived");
        if let Some(existing) = guard.as_ref().and_then(|d| d.projection.as_ref()) {
            return Arc::clone(existing);
        }
        let derived = Arc::make_mut(guard.get_or_insert_with(|| Arc::new(SceneDerived::default())));
        derived.projection = Some(Arc::clone(&built));
        derived.retired_projection = None;
        derived.rows_reordered = false;
        built
    }

    /// Build all per-node and per-primitive tables in one iterative pre-order pass.
    #[cfg(debug_assertions)]
    pub(super) fn build_projection_tables(&self) -> SceneProjectionTables {
        self.build_projection_rows(None)
    }

    /// The tables, all but their stamps, with the rows in `order` if the
    /// caller has it.
    fn build_projection_rows(&self, order: Option<RowOrder>) -> SceneProjectionTables {
        let (node_ids, node_index) = order.unwrap_or_else(|| {
            let ids = collect_preorder_nodes(&self.nodes);
            let mut index = NodeMap::default();
            index.reserve(ids.len());
            index.extend(ids.iter().enumerate().map(|(at, &id)| (id, at)));
            (ids.into(), Arc::new(index))
        });
        debug_assert_eq!(node_ids.len(), self.nodes.len());
        let nodes_by_idx: Vec<&SceneNodeMeta> =
            node_ids.iter().map(|id| self.nodes[id].as_ref()).collect();

        // 1. Placed origins resolved iteratively along `layout_frame` chains.
        let placed_origins = self.compute_placed_origins(&nodes_by_idx, &node_index);

        // 2. Pre-order draw ancestor states + node world transforms.
        let empty_clips: Arc<[ClipRegion]> = Arc::from(Vec::new());
        let (draw_parent_states, node_world_transforms, paint_origins, hanging_transforms) =
            self.compute_draw_states(&nodes_by_idx, &node_index, &placed_origins, &empty_clips);

        // 3. Forward-composed/offset primitive clip chains (only entries differing from fast paths).
        let placed_clips = self.compute_placed_clips(
            &node_index,
            &paint_origins,
            &draw_parent_states,
            &node_world_transforms,
            &hanging_transforms,
        );

        // 4. Visual-hierarchy passes: opacity groups, compositor layer factors, GPU motion IDs.
        let needs_groups = self.dest_group_candidates != 0
            || !self.nodes.opacity_motion.is_empty()
            || !self.nodes.filter_motion.is_empty();
        let has_presentation = self.compositor.has_presentation();

        let (
            node_opacity_groups,
            overlay_opacity_groups,
            node_layer_factor,
            overlay_layer_factor,
            gpu_motion,
        ) = if needs_groups || has_presentation {
            self.compute_visual_tables(
                &nodes_by_idx,
                &node_index,
                &placed_origins,
                &draw_parent_states,
                needs_groups,
                has_presentation,
            )
        } else {
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new())
        };

        SceneProjectionTables {
            node_index,
            node_ids,
            row_stamps: Vec::new(),
            placed_origins,
            paint_origins,
            draw_parent_states,
            node_world_transforms,
            hanging_transforms,
            empty_clips,
            placed_clips,
            node_opacity_groups,
            overlay_opacity_groups,
            node_layer_factor,
            overlay_layer_factor,
            gpu_motion,
        }
    }

    fn compute_draw_states(
        &self,
        nodes_by_idx: &[&SceneNodeMeta],
        node_index: &NodeMap<usize>,
        placed_origins: &[[f32; 2]],
        empty_clips: &Arc<[ClipRegion]>,
    ) -> (
        Vec<AncestorState>,
        Vec<AffineTransform>,
        Vec<[f32; 2]>,
        NodeMap<AffineTransform>,
    ) {
        let n = nodes_by_idx.len();
        let identity_state = || {
            (
                AffineTransform::IDENTITY,
                1.0,
                Arc::clone(empty_clips),
                Ancestor3d::default(),
            )
        };
        let mut parent_states: Vec<AncestorState> = Vec::with_capacity(n);
        let mut handed_down: Vec<Option<AncestorState>> = vec![None; n];
        let mut world_transforms: Vec<AffineTransform> = Vec::with_capacity(n);
        let mut paint_origins: Vec<[f32; 2]> = Vec::with_capacity(n);
        let mut hanging_transforms: NodeMap<AffineTransform> = NodeMap::default();
        let precomputed = Some((node_index, placed_origins));

        for (idx, &node) in nodes_by_idx.iter().enumerate() {
            let fixed = SceneTraits::has(node, SceneTraits::FIXED);
            let visual_parent = effective_visual_parent(&self.nodes, node);
            let parent_idx = node.parent.and_then(|id| node_index.get(&id).copied());

            // Fast path: plain child inherits its parent's precomputed `handed_down` in O(1).
            let (state, node_dependent) = if let Some(pi) = parent_idx
                && visual_parent.is_none()
                && SceneTraits::among(node, SceneTraits::LEAVES_PARENT).inherits_plain()
                && let Some(handed) = handed_down[pi].as_ref()
            {
                (handed.clone(), false)
            } else if node.parent.is_none()
                && !fixed
                && visual_parent.is_none()
                && clip_link(node).is_none()
            {
                (identity_state(), false)
            } else {
                self.compute_ancestor_state_with_origins(
                    node,
                    true,
                    fixed,
                    node_index,
                    placed_origins,
                )
            };

            // Compute what `node` hands down to its plain children using the shared fold.
            // As in `resolve_handed_down`: a fixed box never escapes and
            // names no clip parent, so both arms say it is followed. A node
            // that does escape has its own state folded from its clip chain
            // above, and what it hands down is folded from that either way.
            let child_follows = if fixed {
                clip_link(node).is_none()
            } else {
                !SceneTraits::has(node, SceneTraits::ESCAPES_CLIP)
            };
            let splits = SceneTraits::has(node, SceneTraits::SPLITS_CHILDREN);
            if visual_parent.is_none() && !splits {
                if !(node_dependent && !fixed) {
                    handed_down[idx] = if child_follows {
                        self.fold_node_for_child(
                            state.clone(),
                            node,
                            true,
                            fixed,
                            placed_origins[idx],
                            empty_clips,
                            precomputed,
                        )
                    } else {
                        self.handed_down_non_following(node, true, precomputed)
                    };
                }
            } else if splits
                && let Some(hanging) = self.hanging_transform_with(node.id, precomputed)
            {
                hanging_transforms.insert(node.id, hanging);
            }

            let origin = if SceneTraits::has(node, SceneTraits::ON_PAGE) {
                [0.0, 0.0]
            } else {
                placed_origins[idx]
            };
            let local = self.resolved_local_transform_at(
                node,
                placed_origins[idx],
                state.3.blocks_3d,
                state.3.parent_perspective,
                precomputed,
            );
            let world = state.0.then(local);

            parent_states.push(state);
            world_transforms.push(world);
            paint_origins.push(origin);
        }

        (
            parent_states,
            world_transforms,
            paint_origins,
            hanging_transforms,
        )
    }

    fn compute_placed_clips(
        &self,
        node_index: &NodeMap<usize>,
        paint_origins: &[[f32; 2]],
        draw_parent_states: &[AncestorState],
        node_world_transforms: &[AffineTransform],
        hanging_transforms: &NodeMap<AffineTransform>,
    ) -> HashMap<PrimitiveId, (u64, Arc<[ClipRegion]>)> {
        let mut clips_map = HashMap::new();
        for (_, held) in self
            .primitives
            .with_trait(super::store::RowTraits::OWN_CLIPS)
        {
            let primitive = &held.primitive;
            let id = primitive.id;
            let own_from = held.inherited_clips.min(primitive.clips.len());
            let own = &primitive.clips[own_from..];
            if own.is_empty() {
                continue;
            }
            let Some(&idx) = node_index.get(&primitive.node) else {
                continue;
            };
            let origin = paint_origins[idx];
            if super::is_triggered_overlay_surface(primitive.id) {
                let world = hanging_transforms
                    .get(&primitive.node)
                    .copied()
                    .unwrap_or(AffineTransform::IDENTITY);
                if origin == [0.0, 0.0] && world == AffineTransform::IDENTITY {
                    continue;
                }
                let chain: Arc<[ClipRegion]> = own
                    .iter()
                    .cloned()
                    .map(|mut clip| {
                        clip.transform = compose_world_local(world, clip.transform);
                        clip.bounds = offset_rect(clip.bounds, origin);
                        clip
                    })
                    .collect();
                clips_map.insert(id, (held.build, chain));
                continue;
            }
            let world = node_world_transforms[idx];
            let parent_clips = &draw_parent_states[idx].2;
            if origin == [0.0, 0.0]
                && world == AffineTransform::IDENTITY
                && own_from == parent_clips.len()
                && primitive.clips[..own_from] == parent_clips[..]
            {
                continue;
            }
            let mut chain = parent_clips.to_vec();
            chain.extend(own.iter().cloned().map(|mut clip| {
                clip.transform = compose_world_local(world, clip.transform);
                clip.bounds = offset_rect(clip.bounds, origin);
                clip
            }));
            clips_map.insert(id, (held.build, chain.into()));
        }
        clips_map
    }

    #[allow(clippy::type_complexity)]
    fn compute_visual_tables(
        &self,
        nodes_by_idx: &[&SceneNodeMeta],
        node_index: &NodeMap<usize>,
        placed_origins: &[[f32; 2]],
        draw_parent_states: &[AncestorState],
        needs_groups: bool,
        has_presentation: bool,
    ) -> (
        Vec<Arc<[OpacityGroup]>>,
        Vec<Option<Arc<[OpacityGroup]>>>,
        Vec<f32>,
        Vec<f32>,
        Vec<NodeGpuMotion>,
    ) {
        let n = nodes_by_idx.len();
        let total = 2 * n;
        let mut state: Vec<u8> = vec![0; total]; // 0 = unvisited, 1 = on stack, 2 = done

        let mut node_groups = if needs_groups {
            vec![empty_opacity_groups(); n]
        } else {
            Vec::new()
        };
        let mut overlay_groups: Vec<Option<Arc<[OpacityGroup]>>> = if needs_groups {
            vec![None; n]
        } else {
            Vec::new()
        };

        let mut node_factor = if has_presentation {
            vec![1.0; n]
        } else {
            Vec::new()
        };
        let mut overlay_factor = if has_presentation {
            vec![1.0; n]
        } else {
            Vec::new()
        };

        let mut gpu_motion = if has_presentation {
            vec![NodeGpuMotion::default(); n]
        } else {
            Vec::new()
        };
        // Propagated active GPU opacity descriptor `(opacity_id, layer_opacity)` per visual slot.
        let mut active_gpu_opacity: Vec<(u32, Option<f32>)> = if has_presentation {
            vec![(0, None); total]
        } else {
            Vec::new()
        };

        let slot_to_vn = |slot: usize| -> VisualNode {
            if slot < n {
                VisualNode::Node(nodes_by_idx[slot].id)
            } else {
                VisualNode::Overlay(nodes_by_idx[slot - n].id)
            }
        };
        let vn_to_slot = |vn: VisualNode| -> Option<usize> {
            let idx = *node_index.get(&vn.node_id())?;
            Some(match vn {
                VisualNode::Node(_) => idx,
                VisualNode::Overlay(_) => idx + n,
            })
        };

        // Precompute `Node` transform IDs directly from `draw_parent_states`.
        if has_presentation {
            for (idx, &node) in nodes_by_idx.iter().enumerate() {
                let mut transform_id = if SceneTraits::has(node, SceneTraits::SPLITS_CHILDREN) {
                    0
                } else {
                    self.gpu_motion_id_for(node.id, 0)
                };
                if transform_id != 0 {
                    let ctx_3d = draw_parent_states[idx].3;
                    let has_3d = node
                        .transforms()
                        .is_some_and(|t| t.transforms.transform_3d.is_some());
                    let backface_hidden = node.transforms().is_some_and(|t| {
                        t.transforms.backface_visibility == nana_ui_core::BackfaceVisibility::Hidden
                    });
                    if (ctx_3d.blocks_3d && has_3d)
                        || ctx_3d.parent_perspective.is_some()
                        || ctx_3d.backface_hidden
                        || backface_hidden
                    {
                        transform_id = 0;
                    }
                }
                gpu_motion[idx].transform_id = transform_id;
                gpu_motion[idx].clip_id = if SceneTraits::has(node, SceneTraits::SPLITS_CHILDREN) {
                    0
                } else {
                    self.gpu_clip_motion_id(node.id)
                };
            }
        }

        // Resolve all `2 * N` visual slots in iterative visual-parent post-order.
        let mut stack: Vec<(usize, Option<usize>)> = Vec::new();
        for start in 0..total {
            if state[start] == 2 {
                continue;
            }
            // Skip `Overlay(idx)` unless triggered menu or referenced by an overlay/opacity motion.
            if start >= n {
                let node = nodes_by_idx[start - n];
                if !SceneTraits::has(node, SceneTraits::SPLITS_CHILDREN)
                    && !self.nodes.opacity_motion.contains(&node.id)
                    && !self.nodes.filter_motion.contains(&node.id)
                    && self.compositor_layer(node.id).is_none()
                {
                    state[start] = 2;
                    continue;
                }
            }
            stack.clear();
            let mut cur = Some(start);
            let mut depth = 0usize;
            while let Some(slot) = cur {
                if state[slot] == 2 {
                    break;
                }
                if state[slot] == 1 || depth >= MAX_ANCESTOR_DEPTH {
                    break;
                }
                state[slot] = 1;
                let vn = slot_to_vn(slot);
                let parent_slot = super::visual_parent_of(&self.nodes, vn).and_then(vn_to_slot);
                stack.push((slot, parent_slot));
                cur = parent_slot.filter(|&ps| state[ps] == 0);
                depth += 1;
            }

            while let Some((slot, parent_slot)) = stack.pop() {
                let vn = slot_to_vn(slot);
                let idx = if slot < n { slot } else { slot - n };
                let node = nodes_by_idx[idx];

                if needs_groups {
                    let base = match parent_slot {
                        Some(ps) if state[ps] == 2 => {
                            let parent_vn = slot_to_vn(ps);
                            let pgroups = if ps < n {
                                Arc::clone(&node_groups[ps])
                            } else {
                                overlay_groups[ps - n]
                                    .as_ref()
                                    .map_or_else(empty_opacity_groups, Arc::clone)
                            };
                            inherited_visual_opacity_groups(&self.nodes, parent_vn, vn, pgroups)
                        }
                        _ => empty_opacity_groups(),
                    };
                    let own = self.visual_node_own_opacity_group_at(vn, placed_origins[idx]);
                    let full = if let Some(own) = own {
                        let mut groups = base.to_vec();
                        groups.push(self.within_filter_depth(&base, own));
                        Arc::from(groups)
                    } else {
                        base
                    };
                    if slot < n {
                        node_groups[idx] = full;
                    } else {
                        overlay_groups[idx] = Some(full);
                    }
                }

                if has_presentation {
                    let inherited_factor = match parent_slot {
                        Some(ps) if state[ps] == 2 => {
                            if ps < n {
                                node_factor[ps]
                            } else {
                                overlay_factor[ps - n]
                            }
                        }
                        _ => 1.0,
                    };
                    let own_factor = self.visual_layer_opacity_factor(vn);
                    let total_factor = inherited_factor * own_factor;
                    if slot < n {
                        node_factor[idx] = total_factor;
                    } else {
                        overlay_factor[idx] = total_factor;
                    }

                    let isolates = visual_is_opacity_group(&self.nodes, vn);
                    let own_op = self.own_gpu_opacity_pair(vn, node);
                    let anc_op = if isolates {
                        (0, None)
                    } else {
                        match parent_slot {
                            Some(ps) if state[ps] == 2 => {
                                let pvn = slot_to_vn(ps);
                                if visual_is_opacity_group(&self.nodes, pvn) {
                                    (0, None)
                                } else {
                                    active_gpu_opacity[ps]
                                }
                            }
                            _ => (0, None),
                        }
                    };
                    let with_own = if isolates {
                        (0, None)
                    } else if own_op.0 != 0 {
                        own_op
                    } else {
                        anc_op
                    };
                    active_gpu_opacity[slot] = with_own;
                    if slot < n {
                        gpu_motion[idx].node_opacity = with_own;
                    } else {
                        gpu_motion[idx].overlay_opacity = with_own;
                    }
                }

                state[slot] = 2;
            }
        }

        (
            node_groups,
            overlay_groups,
            node_factor,
            overlay_factor,
            gpu_motion,
        )
    }

    /// The group `id` itself is composed as, if it is one: as the tables
    /// hold it, but for where its masks are placed.
    pub(super) fn own_opacity_group(&self, id: StableNodeId) -> Option<OpacityGroup> {
        self.visual_node_own_opacity_group_at(VisualNode::Node(id), [0.0, 0.0])
    }

    fn visual_node_own_opacity_group_at(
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

    fn own_gpu_opacity_pair(&self, vn: VisualNode, node: &SceneNodeMeta) -> (u32, Option<f32>) {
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
