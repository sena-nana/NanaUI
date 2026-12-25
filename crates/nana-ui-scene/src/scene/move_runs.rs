//! Shared parent-relative translations for exact origin-only sibling runs.

use super::*;
use std::sync::{Arc, RwLock};

pub(super) const MAX_PENDING_MOVE_SHIFTS: usize = 8;

#[derive(Debug)]
pub(super) struct MoveRunShared {
    pub(super) id: u64,
    pub(super) container: StableNodeId,
    pub(super) members: Arc<[StableNodeId]>,
    shifts: RwLock<Vec<[f32; 2]>>,
}

impl MoveRunShared {
    fn new(
        id: u64,
        container: StableNodeId,
        members: Arc<[StableNodeId]>,
        delta: [f32; 2],
    ) -> Arc<Self> {
        Arc::new(Self {
            id,
            container,
            members,
            shifts: RwLock::new(vec![delta]),
        })
    }

    fn apply_to(&self, mut layout: LayoutBox) -> LayoutBox {
        let shifts = self
            .shifts
            .read()
            .unwrap_or_else(|error| error.into_inner());
        for [dx, dy] in shifts.iter() {
            layout.x += *dx;
            layout.y += *dy;
        }
        layout
    }

    fn append(&self, delta: [f32; 2]) -> bool {
        let mut shifts = self
            .shifts
            .write()
            .unwrap_or_else(|error| error.into_inner());
        shifts.push(delta);
        shifts.len() >= MAX_PENDING_MOVE_SHIFTS
    }
}

#[derive(Debug, Default)]
pub(super) struct MoveRunTable {
    runs: HashMap<u64, Arc<MoveRunShared>>,
    invalidated: Vec<u64>,
}

impl MoveRunTable {
    pub(super) fn ids(&self) -> impl Iterator<Item = StableNodeId> + '_ {
        self.runs
            .values()
            .flat_map(|run| run.members.iter().copied())
    }

    pub(super) fn contains(&self, id: u64) -> bool {
        self.runs.contains_key(&id)
    }

    pub(super) fn run_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.runs.keys().copied()
    }

    fn get(&self, id: u64) -> Option<&Arc<MoveRunShared>> {
        self.runs.get(&id)
    }

    pub(super) fn shared(&self, id: u64) -> Option<&Arc<MoveRunShared>> {
        self.get(id)
    }

    pub(super) fn has_members(&self, id: u64, members: &[StableNodeId]) -> bool {
        self.get(id).is_some_and(|run| {
            std::ptr::eq(run.members.as_ptr(), members.as_ptr()) || run.members.as_ref() == members
        })
    }

    fn containing(nodes: &SceneNodes, member: StableNodeId) -> Option<u64> {
        nodes.get(&member).and_then(|node| node.origin_run_id())
    }

    fn attach_node(nodes: &mut SceneNodes, id: StableNodeId, run: Arc<MoveRunShared>) {
        let Some(node) = nodes.get_mut(&id) else {
            return;
        };
        let node = Arc::make_mut(node);
        if node.rare.is_none() {
            node.rare = Some(Box::default());
        }
        node.rare.as_mut().expect("rare metadata").origin_run = Some(run);
    }

    fn finish_nodes(nodes: &mut SceneNodes, run: &Arc<MoveRunShared>) {
        for &id in run.members.iter() {
            let Some(node) = nodes.get_mut(&id) else {
                continue;
            };
            if node.origin_run_id().is_some_and(|active| active == run.id) {
                Arc::make_mut(node).finish_origin_run();
            }
        }
    }

    pub(super) fn materialize(&mut self, nodes: &mut SceneNodes, id: u64) {
        let Some(run) = self.runs.remove(&id) else {
            return;
        };
        self.invalidated.push(id);
        Self::finish_nodes(nodes, &run);
    }

    pub(super) fn detach_containing(&mut self, nodes: &mut SceneNodes, member: StableNodeId) {
        if let Some(run) = Self::containing(nodes, member) {
            self.materialize(nodes, run);
        }
    }

    pub(super) fn apply(&mut self, nodes: &mut SceneNodes, run: &ExtractedMoveRun) -> MoveRunApply {
        if let Some(existing) = self.get(run.id).cloned() {
            if existing.members == run.members {
                if existing.append(run.delta) {
                    self.materialize(nodes, run.id);
                    MoveRunApply::Materialized(existing.members.len())
                } else {
                    MoveRunApply::Shared
                }
            } else {
                self.materialize(nodes, run.id);
                self.create(nodes, run)
            }
        } else {
            self.create(nodes, run)
        }
    }

    fn create(&mut self, nodes: &mut SceneNodes, run: &ExtractedMoveRun) -> MoveRunApply {
        for &member in run.members.iter() {
            if let Some(old) = Self::containing(nodes, member)
                && old != run.id
            {
                self.materialize(nodes, old);
            }
        }
        let Some(container) = run
            .members
            .first()
            .and_then(|id| nodes.get(id))
            .and_then(|node| node.parent)
        else {
            return MoveRunApply::Fallback;
        };
        if run.members.len() < 2
            || run.members.iter().any(|id| {
                !nodes.get(id).is_some_and(|node| {
                    node.parent == Some(container) && node.layout_frame == LayoutFrame::Parent
                })
            })
        {
            return MoveRunApply::Fallback;
        }
        let shared = MoveRunShared::new(run.id, container, Arc::clone(&run.members), run.delta);
        for &member in run.members.iter() {
            Self::attach_node(nodes, member, Arc::clone(&shared));
        }
        self.runs.insert(run.id, shared);
        self.invalidated.push(run.id);
        MoveRunApply::Shared
    }

    pub(super) fn take_invalidated(&mut self) -> Vec<u64> {
        let mut ids = std::mem::take(&mut self.invalidated);
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    pub(super) fn clear_invalidated(&mut self) {
        self.invalidated.clear();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MoveRunApply {
    Shared,
    Materialized(usize),
    Fallback,
}

impl SceneNodeMeta {
    #[inline]
    pub(super) fn effective_local_layout(&self) -> LayoutBox {
        self.origin_run()
            .map_or(self.local_layout, |run| run.apply_to(self.local_layout))
    }

    fn origin_run(&self) -> Option<&Arc<MoveRunShared>> {
        self.rare.as_ref().and_then(|rare| rare.origin_run.as_ref())
    }

    pub(super) fn origin_run_id(&self) -> Option<u64> {
        self.origin_run().map(|run| run.id)
    }

    /// Fold every pending addition into the base in the same order reads
    /// replay, then detach this node from its run.
    pub(super) fn finish_origin_run(&mut self) -> bool {
        let Some(run) = self.rare.as_mut().and_then(|rare| rare.origin_run.take()) else {
            return false;
        };
        self.local_layout = run.apply_to(self.local_layout);
        true
    }
}
