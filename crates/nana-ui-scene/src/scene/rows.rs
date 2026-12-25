//! Filling the projection tables: the rows a change reached, and no others.
//!
//! A node's row has a fixed place, given when the scene first holds the node
//! and free again when it does not, so a tree edit numbers nothing anew. What
//! may change a row is said by name ([`StaleRows`]): a delta names the records
//! it wrote, a presentation the nodes whose layers it wrote. The next reader
//! fills those rows, the ones under them, and the ones that read them from
//! outside their subtree -- a box measured from another block, a surface
//! mounted elsewhere -- which the tables keep a register of (`links`).
//!
//! A first build is the same thing with every row to fill, so there is one
//! way a row is made. [`UiScene::audit_retained_projection`] holds what was
//! filled bit by bit to what is filled at once.

use super::ancestors::{AncestorState, MAX_ANCESTOR_DEPTH, clip_link};
use super::change::ChangeSet as C;
use super::derived::{NodeGpuMotion, PlacedClips, SceneProjectionTables};
use super::draw_log::DrawLog;
use super::groups::{
    empty_opacity_groups, inherited_visual_opacity_groups, visual_is_opacity_group,
};
use super::order::collect_preorder_nodes;
use super::placement::is_document;
use super::store::RowTraits;
use super::*;

/// No row: the slot of a place not being filled, the parent of a root.
const NONE: u32 = u32::MAX;

/// The changes of a record that reach what it holds only through its box:
/// where that stands and what it cuts. Whether they do is asked of the box
/// ([`UiScene::holds_apart`]).
const THROUGH_ITS_BOX: C = C::PLACEMENT
    .or(C::OWN_PROJECTION)
    .or(C::HANDED)
    .or(C::HANDS_DOWN)
    .or(C::HIERARCHY)
    .or(C::CONTENT);

/// What changed since the tables were filled.
#[derive(Debug, Clone, Default)]
pub(super) struct StaleRows {
    /// Every row, whichever nodes are named.
    pub(super) all: bool,
    /// The nodes that came, went or were written, and whether what each
    /// holds is to be filled whatever its own row comes to.
    pub(super) nodes: Vec<(StableNodeId, bool)>,
}

impl StaleRows {
    pub(super) fn every() -> Self {
        Self {
            all: true,
            nodes: Vec::new(),
        }
    }

    /// The record of `id` was written, and `set` is what changed.
    #[inline]
    pub(super) fn wrote(&mut self, id: StableNodeId, set: C) {
        if set.intersects(super::change::reads::PROJECTION_TABLES) {
            self.nodes.push((id, !THROUGH_ITS_BOX.covers(set)));
        }
    }

    /// The row of `id` and every one under it.
    #[inline]
    pub(super) fn under(&mut self, id: StableNodeId) {
        self.nodes.push((id, true));
    }

    pub(super) fn absorb(&mut self, other: Self) {
        self.all |= other.all;
        if self.nodes.is_empty() {
            self.nodes = other.nodes;
        } else {
            self.nodes.extend(other.nodes);
        }
    }

    /// Whether more was named than tables nobody asks for are worth.
    pub(super) fn outgrew(&mut self, rows: usize) -> bool {
        let limit = 4 * rows + 1024;
        if self.nodes.len() > limit {
            // The deeper answer of a node sorts last, and is the one kept.
            self.nodes.sort_unstable_by(|a, b| b.cmp(a));
            self.nodes.dedup_by_key(|(id, _)| *id);
        }
        self.nodes.len() > limit
    }
}

/// The nodes a node's row reads that its ancestors do not include for
/// certain, by what names them in its record.
fn links_of(node: &SceneNodeMeta) -> impl Iterator<Item = (StableNodeId, bool)> {
    let visual = |vp: Option<nana_ui_scene_ir::VisualParent>| {
        super::slots::visual_parent_to_node(vp?)
            .map(|vn| (vn.node_id(), matches!(vn, VisualNode::Overlay(_))))
    };
    let frame = match node.layout_frame {
        LayoutFrame::Block(block) => Some((block, false)),
        LayoutFrame::Parent | LayoutFrame::Page => None,
    };
    let (parent, own) = (node.parent, node.id);
    [
        frame,
        visual(node.visual_parent()),
        visual(node.overlay_visual_parent()),
    ]
    .into_iter()
    .flatten()
    .filter(move |&(to, overlay)| to != own && (overlay || Some(to) != parent))
}

/// The rows being filled, parents before what they hold, and what is known
/// of each so far. A row's index here is its *slot*.
struct Filling<'a> {
    places: Vec<usize>,
    nodes: Vec<&'a SceneNodeMeta>,
    /// Whether the row is still what it was.
    same: Vec<bool>,
}

impl SceneProjectionTables {
    /// Tables of nothing.
    pub(super) fn empty() -> Self {
        Self {
            node_index: NodeMap::default(),
            node_ids: Vec::new(),
            free: Vec::new(),
            slots: Vec::new(),
            parents: Vec::new(),
            links: NodeMap::default(),
            linked: NodeMap::default(),
            placement_live: false,
            grouping: false,
            presenting: false,
            row_stamps: Vec::new(),
            changed: None,
            vouched: Vec::new(),
            placed_origins: Vec::new(),
            paint_origins: Vec::new(),
            draw_parent_states: Vec::new(),
            own_states: Vec::new(),
            boxes_apart: Vec::new(),
            node_world_transforms: Vec::new(),
            hanging_transforms: NodeMap::default(),
            empty_clips: Arc::from(Vec::new()),
            placed_clips: NodeMap::default(),
            node_opacity_groups: Vec::new(),
            overlay_opacity_groups: Vec::new(),
            node_layer_factor: Vec::new(),
            overlay_layer_factor: Vec::new(),
            gpu_motion: Vec::new(),
        }
    }

    fn give_place(&mut self, id: StableNodeId) -> usize {
        let place = self.free.pop().unwrap_or_else(|| {
            self.node_ids.push(None);
            self.slots.push(NONE);
            self.parents.push(NONE);
            // A stamp of zero is no row's: the first fill gives one.
            self.row_stamps.push(0);
            self.vouched.push(true);
            self.placed_origins.push([0.0, 0.0]);
            self.paint_origins.push([0.0, 0.0]);
            self.draw_parent_states.push((
                AffineTransform::IDENTITY,
                1.0,
                Arc::clone(&self.empty_clips),
                Default::default(),
            ));
            self.own_states.push(false);
            self.boxes_apart.push(false);
            self.node_world_transforms.push(AffineTransform::IDENTITY);
            if self.grouping {
                self.node_opacity_groups.push(empty_opacity_groups());
                self.overlay_opacity_groups.push(None);
            }
            if self.presenting {
                self.node_layer_factor.push(1.0);
                self.overlay_layer_factor.push(1.0);
                self.gpu_motion.push(NodeGpuMotion::default());
            }
            self.node_ids.len() - 1
        });
        self.node_ids[place] = Some(id);
        self.row_stamps[place] = 0;
        self.parents[place] = NONE;
        self.node_index.insert(id, place);
        place
    }

    /// Frees the row of `id`, if it has one, and says where its parent's was.
    fn take_place(&mut self, id: StableNodeId) -> Option<u32> {
        let place = self.node_index.remove(&id)?;
        self.node_ids[place] = None;
        // What a free row holds on to is dropped with it.
        self.draw_parent_states[place].2 = Arc::clone(&self.empty_clips);
        if self.grouping {
            self.node_opacity_groups[place] = empty_opacity_groups();
            self.overlay_opacity_groups[place] = None;
        }
        if self.presenting {
            self.node_layer_factor[place] = 1.0;
            self.overlay_layer_factor[place] = 1.0;
            self.gpu_motion[place] = NodeGpuMotion::default();
        }
        self.free.push(place);
        self.hanging_transforms.remove(&id);
        self.placed_clips.remove(&id);
        self.link(id, Vec::new());
        Some(self.parents[place])
    }

    /// Writes down which nodes the row of `id` reads.
    fn link(&mut self, id: StableNodeId, to: Vec<StableNodeId>) {
        if to.is_empty() && self.links.is_empty() {
            return;
        }
        if self.links.get(&id).is_some_and(|held| *held == to) {
            return;
        }
        for target in self.links.remove(&id).unwrap_or_default() {
            if let Some(from) = self.linked.get_mut(&target) {
                from.retain(|held| *held != id);
                if from.is_empty() {
                    self.linked.remove(&target);
                }
            }
        }
        if !to.is_empty() {
            for &target in &to {
                let from = self.linked.entry(target).or_default();
                if !from.contains(&id) {
                    from.push(id);
                }
            }
            self.links.insert(id, to);
        }
    }

    /// Takes a table the scene has come to need, filled as for a scene with
    /// none of what it says. One it no longer needs is dropped after the
    /// rows were compared ([`Self::drop_unneeded`]).
    fn take_up(&mut self, grouping: bool, presenting: bool) {
        let rows = self.node_ids.len();
        if grouping && !self.grouping {
            self.node_opacity_groups = vec![empty_opacity_groups(); rows];
            self.overlay_opacity_groups = vec![None; rows];
            self.grouping = true;
        }
        if presenting && !self.presenting {
            self.node_layer_factor = vec![1.0; rows];
            self.overlay_layer_factor = vec![1.0; rows];
            self.gpu_motion = vec![NodeGpuMotion::default(); rows];
            self.presenting = true;
        }
    }

    fn drop_unneeded(&mut self, grouping: bool, presenting: bool) {
        if !grouping && self.grouping {
            self.node_opacity_groups = Vec::new();
            self.overlay_opacity_groups = Vec::new();
            self.grouping = false;
        }
        if !presenting && self.presenting {
            self.node_layer_factor = Vec::new();
            self.overlay_layer_factor = Vec::new();
            self.gpu_motion = Vec::new();
            self.presenting = false;
        }
    }
}

/// The two lists of groups say the same.
fn same_groups(a: &Arc<[OpacityGroup]>, b: &Arc<[OpacityGroup]>) -> bool {
    Arc::ptr_eq(a, b) || a == b
}

fn same_overlay_groups(a: Option<&Arc<[OpacityGroup]>>, b: Option<&Arc<[OpacityGroup]>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same_groups(a, b),
        (Some(only), None) | (None, Some(only)) => only.is_empty(),
        (None, None) => true,
    }
}

impl UiScene {
    /// The tables of the scene as it is, from what `held` was and what
    /// changed since.
    pub(super) fn fill_projection(
        &self,
        held: Option<SceneProjectionTables>,
        stale: StaleRows,
    ) -> SceneProjectionTables {
        // Tables of a page much larger than this one are begun again.
        let held = held.filter(|t| t.node_ids.len() <= 2 * self.nodes.len() + 64);
        let (mut tables, stale) = match held {
            Some(tables) => (tables, stale),
            None => (SceneProjectionTables::empty(), StaleRows::default()),
        };
        self.fill_stale(&mut tables, stale);
        if tables.node_index.len() != self.nodes.len() {
            debug_assert!(false, "a node came or went, and nothing named its row");
            tables = SceneProjectionTables::empty();
            self.fill_stale(&mut tables, StaleRows::default());
        }
        tables
    }

    fn fill_stale(&self, tables: &mut SceneProjectionTables, stale: StaleRows) {
        let grouping = self.dest_group_candidates != 0
            || !self.nodes.opacity_motion.is_empty()
            || !self.nodes.filter_motion.is_empty();
        let presenting = self.compositor.has_presentation();
        let fresh = tables.node_ids.is_empty();
        let all = stale.all
            || fresh
            || tables.placement_live != self.placement_live
            || tables.grouping != grouping
            || tables.presenting != presenting;
        // A primitive outside its own layer has a stamp only while there
        // are neither groups nor layers.
        let mut changed =
            (!fresh && tables.grouping == grouping && tables.presenting == presenting)
                .then(Vec::new);
        tables.take_up(grouping, presenting);
        tables.placement_live = self.placement_live;

        let mut filling = if fresh {
            tables.node_index.reserve(self.nodes.len());
            for id in collect_preorder_nodes(&self.nodes) {
                tables.give_place(id);
            }
            self.every_row(tables)
        } else {
            let reached = self.reach(tables, stale, all);
            if all { self.every_row(tables) } else { reached }
        };
        self.parents_first(tables, &mut filling);
        self.fill_origins(tables, &mut filling);
        self.fill_states(tables, &mut filling);
        self.fill_placed_clips(tables, &filling);
        if tables.grouping || tables.presenting {
            self.fill_visual(tables, &mut filling, grouping, presenting);
        }
        tables.drop_unneeded(grouping, presenting);
        for ((&place, node), same) in filling.places.iter().zip(filling.nodes).zip(filling.same) {
            tables.slots[place] = NONE;
            let vouched = !(presenting
                && (tables.presents(place) || self.compositor.clip(node.id).is_some()));
            let was = std::mem::replace(&mut tables.vouched[place], vouched);
            if !same || was != vouched || tables.row_stamps[place] == 0 {
                tables.row_stamps[place] = next_primitive_revision();
                if let Some(nodes) = &mut changed {
                    nodes.push(node.id);
                    if nodes.len() > DrawLog::<StableNodeId>::HOLDS {
                        changed = None;
                    }
                }
            }
        }
        tables.changed = changed;
    }

    fn every_row(&self, tables: &mut SceneProjectionTables) -> Filling<'_> {
        let places: Vec<usize> = (0..tables.node_ids.len())
            .filter(|&place| tables.node_ids[place].is_some())
            .collect();
        let nodes: Vec<&SceneNodeMeta> = places
            .iter()
            .map(|&place| self.nodes[&tables.node_ids[place].expect("a held row")].as_ref())
            .collect();
        for (slot, (&place, node)) in places.iter().zip(&nodes).enumerate() {
            tables.slots[place] = slot as u32;
            tables.link(node.id, links_of(node).map(|(to, _)| to).collect());
        }
        Filling {
            same: vec![true; places.len()],
            places,
            nodes,
        }
    }

    /// Gives the nodes that came their rows, takes those of the ones that
    /// went, and finds the rows the changes reach. With `all` only the first
    /// two are asked for.
    fn reach(
        &self,
        tables: &mut SceneProjectionTables,
        stale: StaleRows,
        all: bool,
    ) -> Filling<'_> {
        let mut filling = Filling {
            places: Vec::new(),
            nodes: Vec::new(),
            same: Vec::new(),
        };
        let mut open: Vec<(StableNodeId, bool)> = Vec::with_capacity(stale.nodes.len());
        for (id, deep) in stale.nodes {
            match (self.nodes.get(&id), tables.node_index.contains_key(&id)) {
                (Some(_), true) => open.push((id, deep)),
                (Some(node), false) => {
                    tables.give_place(id);
                    open.push((id, true));
                    // Whether a box is a group is also whether it holds
                    // anything the scene has.
                    open.extend(node.parent.map(|parent| (parent, false)));
                }
                (None, true) => {
                    if let Some(from) = tables.linked.get(&id) {
                        open.extend(from.iter().map(|&from| (from, true)));
                    }
                    let parent = tables.take_place(id).filter(|&place| place != NONE);
                    open.extend(
                        parent
                            .and_then(|place| tables.node_ids[place as usize])
                            .map(|parent| (parent, false)),
                    );
                }
                (None, false) => {}
            }
        }
        if all {
            return filling;
        }
        // The rows under which everything has been reached: a row may be
        // found by itself first, and with what it holds later.
        let mut under: Vec<bool> = Vec::new();
        while let Some((id, deep)) = open.pop() {
            let (Some(node), Some(&place)) = (self.nodes.get(&id), tables.node_index.get(&id))
            else {
                continue;
            };
            let deep = deep || !self.holds_apart(tables, place, node);
            let mut slot = tables.slots[place];
            if slot == NONE {
                slot = filling.places.len() as u32;
                tables.slots[place] = slot;
                filling.places.push(place);
                filling.nodes.push(node);
                filling.same.push(true);
                under.push(false);
                let mut links = Vec::new();
                for (to, overlay) in links_of(node) {
                    links.push(to);
                    // The surface it hangs from is in the tables only while
                    // something asks for it.
                    if overlay {
                        open.push((to, false));
                    }
                }
                tables.link(id, links);
            }
            if deep && !std::mem::replace(&mut under[slot as usize], true) {
                open.extend(node.children.iter().map(|&child| (child, true)));
                if let Some(from) = tables.linked.get(&id) {
                    open.extend(from.iter().map(|&from| (from, true)));
                }
            }
        }
        filling
    }

    /// Whether what `node` holds is where it was and cut as it was, though
    /// the box of `node` is another: it was, and is, a box that hands down
    /// nothing but its place, and that is the same.
    fn holds_apart(
        &self,
        tables: &SceneProjectionTables,
        place: usize,
        node: &SceneNodeMeta,
    ) -> bool {
        tables.row_stamps[place] != 0
            && tables.boxes_apart[place]
            && self.box_apart(node)
            && !self.sticky_nodes.has_dependents(node.id)
            && {
                let above = tables.parents[place];
                let was = (above != NONE)
                    .then(|| tables.node_ids[above as usize])
                    .flatten();
                was == node.parent
            }
            && {
                let origin =
                    super::placement::placed_origin_live(&self.nodes, self.placement_live, node);
                origin.map(f32::to_bits) == tables.placed_origins[place].map(f32::to_bits)
            }
    }

    /// Whether a box hands down nothing made of its size: it cuts nothing,
    /// turns nothing, floats nothing and hangs where its parent does.
    fn box_apart(&self, node: &SceneNodeMeta) -> bool {
        const LEAVES: SceneTraits = SceneTraits::LEAVES_PARENT;
        !node.flags.contains(NodeMetaFlags::OWN_CLIP)
            && !node.flags.contains(NodeMetaFlags::CLIPS_DESCENDANTS)
            && node.transforms().is_none()
            && node.widget_meta().is_none_or(|w| w.modal_frame.is_none())
            && !SceneTraits::among(node, LEAVES).intersects(LEAVES)
            && !SceneTraits::has(node, SceneTraits::SPLITS_CHILDREN)
            && !SceneTraits::has(node, SceneTraits::ON_PAGE)
            && node.position != nana_ui_core::PositionSpec::Sticky
            && !may_be_dest_group(node)
            && !self.compositor.presents(node.id)
    }

    /// Finds each row's parent, and puts every row after it.
    fn parents_first(&self, tables: &mut SceneProjectionTables, filling: &mut Filling<'_>) {
        let mut sorted = true;
        for (slot, (&place, node)) in filling.places.iter().zip(&filling.nodes).enumerate() {
            let above = node
                .parent
                .and_then(|parent| tables.node_index.get(&parent))
                .map_or(NONE, |&above| above as u32);
            tables.parents[place] = above;
            if above != NONE {
                let above = tables.slots[above as usize];
                sorted &= above == NONE || (above as usize) < slot;
            }
        }
        if sorted {
            return;
        }
        let mut order = Vec::with_capacity(filling.places.len());
        let mut taken = vec![false; filling.places.len()];
        let mut chain = Vec::new();
        for start in 0..filling.places.len() {
            let mut slot = start;
            while !std::mem::replace(&mut taken[slot], true) {
                chain.push(slot);
                let above = tables.parents[filling.places[slot]];
                if above == NONE || tables.slots[above as usize] == NONE {
                    break;
                }
                slot = tables.slots[above as usize] as usize;
            }
            order.extend(chain.drain(..).rev());
        }
        filling.places = order.iter().map(|&slot| filling.places[slot]).collect();
        filling.nodes = order.iter().map(|&slot| filling.nodes[slot]).collect();
        for (slot, &place) in filling.places.iter().enumerate() {
            tables.slots[place] = slot as u32;
        }
    }

    /// Where each box stands, summed down the frames it is measured from.
    fn fill_origins(&self, tables: &mut SceneProjectionTables, filling: &mut Filling<'_>) {
        let SceneProjectionTables {
            node_index,
            slots,
            placed_origins,
            ..
        } = tables;
        let mut put = |same: &mut Vec<bool>, slot: usize, place: usize, origin: [f32; 2]| {
            same[slot] &= placed_origins[place] == origin;
            placed_origins[place] = origin;
        };
        if !self.placement_live {
            for (slot, (&place, node)) in filling.places.iter().zip(&filling.nodes).enumerate() {
                put(
                    &mut filling.same,
                    slot,
                    place,
                    [node.layout.x, node.layout.y],
                );
            }
            return;
        }
        let mut known: Vec<Option<[f32; 2]>> = vec![None; filling.places.len()];
        let mut chain: Vec<usize> = Vec::new();
        for start in 0..filling.places.len() {
            chain.clear();
            let mut cur = start;
            let mut origin = 'chain: loop {
                if let Some(origin) = known[cur] {
                    break origin;
                }
                let node = filling.nodes[cur];
                let base = 'base: {
                    if is_document(node) || chain.len() >= MAX_ANCESTOR_DEPTH {
                        break 'base [0.0, 0.0];
                    }
                    let frame = match node.layout_frame {
                        LayoutFrame::Parent => node.parent,
                        LayoutFrame::Block(block) => Some(block),
                        LayoutFrame::Page => None,
                    };
                    let local = node.effective_local_layout();
                    let Some(frame) = frame else {
                        break 'base [local.x, local.y];
                    };
                    let Some(&at) = node_index.get(&frame) else {
                        break 'base [node.layout.x, node.layout.y];
                    };
                    let slot = slots[at];
                    if slot == NONE {
                        // Not being filled, so it stands where it stood.
                        if is_document(&self.nodes[&frame]) {
                            break 'base [local.x, local.y];
                        }
                        let [x, y] = placed_origins[at];
                        break 'base [x + local.x, y + local.y];
                    }
                    let slot = slot as usize;
                    if is_document(filling.nodes[slot]) || slot == cur || chain.contains(&slot) {
                        break 'base [local.x, local.y];
                    }
                    chain.push(cur);
                    cur = slot;
                    continue 'chain;
                };
                known[cur] = Some(base);
                break base;
            };
            for &slot in chain.iter().rev() {
                let local = filling.nodes[slot].effective_local_layout();
                origin = [origin[0] + local.x, origin[1] + local.y];
                known[slot] = Some(origin);
            }
        }
        let mut put = |same: &mut Vec<bool>, slot: usize, place: usize, origin: [f32; 2]| {
            same[slot] &= placed_origins[place] == origin;
            placed_origins[place] = origin;
        };
        for (slot, (&place, origin)) in filling.places.iter().zip(known).enumerate() {
            put(
                &mut filling.same,
                slot,
                place,
                origin.expect("every origin found"),
            );
        }
    }

    /// What `node`, whose own state is `state`, hands a plain child.
    ///
    /// As in `resolve_handed_down`: a fixed box never escapes and names no
    /// clip parent, so both arms say it is followed. A node that does escape
    /// has its own state folded from its clip chain, and what it hands down
    /// is folded from that either way.
    fn hand_down(
        &self,
        node: &SceneNodeMeta,
        state: &AncestorState,
        own_state: bool,
        origin: [f32; 2],
        empty_clips: &Arc<[ClipRegion]>,
        precomputed: Option<(&NodeMap<usize>, &[[f32; 2]])>,
    ) -> Option<AncestorState> {
        let fixed = SceneTraits::has(node, SceneTraits::FIXED);
        if SceneTraits::has(node, SceneTraits::SPLITS_CHILDREN)
            || (own_state && !fixed)
            || effective_visual_parent(&self.nodes, node).is_some()
        {
            return None;
        }
        let followed = if fixed {
            clip_link(node).is_none()
        } else {
            !SceneTraits::has(node, SceneTraits::ESCAPES_CLIP)
        };
        if followed {
            self.fold_node_for_child(
                state.clone(),
                node,
                true,
                fixed,
                origin,
                empty_clips,
                precomputed,
            )
        } else {
            self.handed_down_non_following(node, true, precomputed)
        }
    }

    /// The state each node inherits from its ancestors, and what it is
    /// drawn through.
    fn fill_states(&self, tables: &mut SceneProjectionTables, filling: &mut Filling<'_>) {
        let SceneProjectionTables {
            node_index,
            node_ids,
            slots,
            parents,
            placed_origins,
            paint_origins,
            draw_parent_states,
            own_states,
            boxes_apart,
            node_world_transforms,
            hanging_transforms,
            empty_clips,
            ..
        } = tables;
        let node_index: &NodeMap<usize> = node_index;
        let precomputed = Some((node_index, placed_origins.as_slice()));
        let mut handed_down: Vec<Option<AncestorState>> = vec![None; filling.places.len()];
        // What the last parent not being filled hands down: the boxes a
        // change reached mostly share one.
        let mut outside: Option<(usize, Option<AncestorState>)> = None;
        // The last two chains found to be the same: the nodes in one box
        // share theirs.
        let mut same_chains: Option<(*const [ClipRegion], *const [ClipRegion])> = None;

        for (slot, (&place, &node)) in filling.places.iter().zip(&filling.nodes).enumerate() {
            let fixed = SceneTraits::has(node, SceneTraits::FIXED);
            let visual_parent = effective_visual_parent(&self.nodes, node);
            let above = parents[place];
            let plain = above != NONE
                && visual_parent.is_none()
                && SceneTraits::among(node, SceneTraits::LEAVES_PARENT).inherits_plain();
            let handed = plain
                .then(|| {
                    let above = above as usize;
                    if slots[above] != NONE {
                        return handed_down[slots[above] as usize].clone();
                    }
                    if outside.as_ref().is_none_or(|(of, _)| *of != above) {
                        let parent = &self.nodes[&node_ids[above].expect("a held row")];
                        let state = self.hand_down(
                            parent,
                            &draw_parent_states[above],
                            own_states[above],
                            placed_origins[above],
                            empty_clips,
                            precomputed,
                        );
                        outside = Some((above, state));
                    }
                    outside.as_ref().and_then(|(_, state)| state.clone())
                })
                .flatten();
            let (state, own_state) = if let Some(handed) = handed {
                (handed, false)
            } else if node.parent.is_none()
                && !fixed
                && visual_parent.is_none()
                && clip_link(node).is_none()
            {
                (
                    (
                        AffineTransform::IDENTITY,
                        1.0,
                        Arc::clone(empty_clips),
                        Default::default(),
                    ),
                    false,
                )
            } else {
                self.compute_ancestor_state_with_origins(
                    node,
                    true,
                    fixed,
                    node_index,
                    placed_origins,
                )
            };
            if !node.children.is_empty() {
                handed_down[slot] = self.hand_down(
                    node,
                    &state,
                    own_state,
                    placed_origins[place],
                    empty_clips,
                    precomputed,
                );
            }

            let same = &mut filling.same[slot];
            let hanging = SceneTraits::has(node, SceneTraits::SPLITS_CHILDREN)
                .then(|| self.hanging_transform_with(node.id, precomputed))
                .flatten();
            if hanging.is_some() || !hanging_transforms.is_empty() {
                let was = match hanging {
                    Some(hanging) => hanging_transforms.insert(node.id, hanging),
                    None => hanging_transforms.remove(&node.id),
                };
                *same &= was == hanging;
            }
            let origin = if SceneTraits::has(node, SceneTraits::ON_PAGE) {
                [0.0, 0.0]
            } else {
                placed_origins[place]
            };
            let local = self.resolved_local_transform_at(
                node,
                placed_origins[place],
                state.3.blocks_3d,
                state.3.parent_perspective,
                precomputed,
            );
            let world = state.0.then(local);

            *same &= paint_origins[place] == origin && node_world_transforms[place] == world;
            if *same {
                let was = &draw_parent_states[place];
                *same = was.0 == state.0 && was.1 == state.1 && was.3 == state.3 && {
                    let pair = (Arc::as_ptr(&was.2), Arc::as_ptr(&state.2));
                    was.2.is_empty() && state.2.is_empty()
                        || same_chains.is_some_and(|last| {
                            std::ptr::eq(last.0, pair.0) && std::ptr::eq(last.1, pair.1)
                        })
                        || Arc::ptr_eq(&was.2, &state.2)
                        || (was.2 == state.2 && {
                            same_chains = Some(pair);
                            true
                        })
                };
            }
            draw_parent_states[place] = state;
            own_states[place] = own_state;
            boxes_apart[place] = self.box_apart(node);
            node_world_transforms[place] = world;
            paint_origins[place] = origin;
        }
    }

    /// The clip chains of the primitives with clips of their own, where the
    /// node's row moves them.
    fn fill_placed_clips(&self, tables: &mut SceneProjectionTables, filling: &Filling<'_>) {
        // Every row asked for: the few that have any are found in the
        // column that says so, rather than node by node.
        if filling.places.len() * 4 >= tables.node_index.len() {
            let mut last = None;
            let mut cutting: Vec<StableNodeId> = self
                .primitives
                .with_trait(RowTraits::OWN_CLIPS)
                .map(|(_, held)| held.primitive.node)
                .filter(|&node| last.replace(node) != Some(node))
                .collect();
            cutting.sort_unstable();
            cutting.dedup();
            if !tables.placed_clips.is_empty() {
                for node in &filling.nodes {
                    tables.placed_clips.remove(&node.id);
                }
            }
            for node in cutting {
                if let Some(&place) = tables.node_index.get(&node)
                    && tables.slots[place] != NONE
                {
                    self.place_clips_of(tables, node, place);
                }
            }
        } else {
            for (&place, node) in filling.places.iter().zip(&filling.nodes) {
                if !tables.placed_clips.is_empty() {
                    tables.placed_clips.remove(&node.id);
                }
                self.place_clips_of(tables, node.id, place);
            }
        }
    }

    fn place_clips_of(&self, tables: &mut SceneProjectionTables, node: StableNodeId, place: usize) {
        let origin = tables.paint_origins[place];
        let mut chains: PlacedClips = Vec::new();
        for (id, held) in self.primitives.of_node(node) {
            let primitive = &held.primitive;
            let own_from = held.inherited_clips.min(primitive.clips.len());
            let own = &primitive.clips[own_from..];
            if own.is_empty() {
                continue;
            }
            let hangs = super::is_triggered_overlay_surface(primitive.id);
            let world = if hangs {
                tables
                    .hanging_transforms
                    .get(&node)
                    .copied()
                    .unwrap_or(AffineTransform::IDENTITY)
            } else {
                tables.node_world_transforms[place]
            };
            let above: &[ClipRegion] = if hangs {
                &[]
            } else {
                &tables.draw_parent_states[place].2
            };
            if origin == [0.0, 0.0]
                && world == AffineTransform::IDENTITY
                && (hangs || (own_from == above.len() && primitive.clips[..own_from] == above[..]))
            {
                continue;
            }
            let mut chain = above.to_vec();
            chain.extend(own.iter().cloned().map(|mut clip| {
                clip.transform = super::attributes::compose_world_local(world, clip.transform);
                clip.bounds = offset_rect(clip.bounds, origin);
                clip
            }));
            chains.push((id.slot, held.build, chain.into()));
        }
        if !chains.is_empty() {
            tables.placed_clips.insert(node, chains);
        }
    }

    /// The groups each node and each hanging surface is composited in, and
    /// what the layers above them present, down the visual hierarchy.
    fn fill_visual(
        &self,
        tables: &mut SceneProjectionTables,
        filling: &mut Filling<'_>,
        grouping: bool,
        presenting: bool,
    ) {
        let n = filling.places.len();
        if tables.grouping && !grouping {
            for (same, &place) in filling.same.iter_mut().zip(&filling.places) {
                *same &= tables.node_opacity_groups[place].is_empty()
                    && same_overlay_groups(tables.overlay_opacity_groups[place].as_ref(), None);
            }
        }
        if presenting {
            for (&place, &node) in filling.places.iter().zip(&filling.nodes) {
                let splits = SceneTraits::has(node, SceneTraits::SPLITS_CHILDREN);
                tables.gpu_motion[place] = NodeGpuMotion {
                    transform_id: if splits {
                        0
                    } else {
                        self.presented_transform_id(node, &tables.draw_parent_states[place])
                    },
                    clip_id: if splits {
                        0
                    } else {
                        self.gpu_clip_motion_id(node.id)
                    },
                    ..NodeGpuMotion::default()
                };
            }
        }
        // By slot, the nodes and then their hanging surfaces: not yet
        // resolved, on the way up to something that is, resolved.
        const OPEN: u8 = 0;
        const CLIMBING: u8 = 1;
        const DONE: u8 = 2;
        let mut state = vec![OPEN; 2 * n];
        let visual_node = |slot: usize| {
            if slot < n {
                VisualNode::Node(filling.nodes[slot].id)
            } else {
                VisualNode::Overlay(filling.nodes[slot - n].id)
            }
        };
        // Where the tables hold what a visual node hands down, and its slot
        // if it is being filled.
        let find = |tables: &SceneProjectionTables, vn: VisualNode| {
            let place = *tables.node_index.get(&vn.node_id())?;
            let overlay = matches!(vn, VisualNode::Overlay(_));
            let slot = tables.slots[place];
            let slot = (slot != NONE).then(|| slot as usize + if overlay { n } else { 0 });
            Some((vn, place, slot))
        };
        let mut stack = Vec::new();
        for start in 0..2 * n {
            if state[start] == DONE {
                continue;
            }
            // A surface nothing hangs from and nothing presents is not in
            // the tables.
            if start >= n {
                let node = filling.nodes[start - n];
                if !SceneTraits::has(node, SceneTraits::SPLITS_CHILDREN)
                    && !self.hangs_something(tables, node.id)
                    && !self.nodes.opacity_motion.contains(&node.id)
                    && !self.nodes.filter_motion.contains(&node.id)
                    && self.compositor_layer(node.id).is_none()
                {
                    let place = filling.places[start - n];
                    if grouping {
                        let was = tables.overlay_opacity_groups[place].take();
                        filling.same[start - n] &= same_overlay_groups(was.as_ref(), None);
                    }
                    if presenting {
                        tables.overlay_layer_factor[place] = 1.0;
                    }
                    state[start] = DONE;
                    continue;
                }
            }
            stack.clear();
            let mut cursor = Some(start);
            while let Some(slot) = cursor {
                if state[slot] != OPEN || stack.len() >= MAX_ANCESTOR_DEPTH {
                    break;
                }
                state[slot] = CLIMBING;
                let above = super::visual_parent_of(&self.nodes, visual_node(slot))
                    .and_then(|above| find(tables, above));
                stack.push((slot, above));
                cursor = above.and_then(|(_, _, slot)| slot);
            }
            while let Some((slot, above)) = stack.pop() {
                let vn = visual_node(slot);
                let overlay = slot >= n;
                let own = slot % n;
                let place = filling.places[own];
                let node = filling.nodes[own];
                let above = above
                    .filter(|(_, _, slot)| slot.is_none_or(|slot| state[slot] == DONE))
                    .map(|(vn, place, _)| (vn, place, matches!(vn, VisualNode::Overlay(_))));

                if grouping {
                    let base =
                        above.map_or_else(empty_opacity_groups, |(above, place, overlay)| {
                            let groups = if overlay {
                                tables.overlay_opacity_groups[place]
                                    .as_ref()
                                    .map_or_else(empty_opacity_groups, Arc::clone)
                            } else {
                                Arc::clone(&tables.node_opacity_groups[place])
                            };
                            inherited_visual_opacity_groups(&self.nodes, above, vn, groups)
                        });
                    let full = match self
                        .visual_node_own_opacity_group_at(vn, tables.placed_origins[place])
                    {
                        Some(group) => {
                            let mut groups = base.to_vec();
                            groups.push(self.within_filter_depth(&base, group));
                            Arc::from(groups)
                        }
                        None => base,
                    };
                    let same = &mut filling.same[own];
                    if overlay {
                        let was = tables.overlay_opacity_groups[place].replace(Arc::clone(&full));
                        *same &= same_overlay_groups(was.as_ref(), Some(&full));
                    } else {
                        *same &= same_groups(&tables.node_opacity_groups[place], &full);
                        tables.node_opacity_groups[place] = full;
                    }
                }

                if presenting {
                    let (above_factor, above_opacity) =
                        above.map_or((1.0, (0, None)), |(above, place, overlay)| {
                            let motion = &tables.gpu_motion[place];
                            let (factor, opacity) = if overlay {
                                (tables.overlay_layer_factor[place], motion.overlay_opacity)
                            } else {
                                (tables.node_layer_factor[place], motion.node_opacity)
                            };
                            let isolated = visual_is_opacity_group(&self.nodes, above);
                            (factor, if isolated { (0, None) } else { opacity })
                        });
                    let factor = above_factor * self.visual_layer_opacity_factor(vn);
                    let own_opacity = self.own_gpu_opacity_pair(vn, node);
                    let opacity = if visual_is_opacity_group(&self.nodes, vn) {
                        (0, None)
                    } else if own_opacity.0 != 0 {
                        own_opacity
                    } else {
                        above_opacity
                    };
                    if overlay {
                        tables.overlay_layer_factor[place] = factor;
                        tables.gpu_motion[place].overlay_opacity = opacity;
                    } else {
                        tables.node_layer_factor[place] = factor;
                        tables.gpu_motion[place].node_opacity = opacity;
                    }
                }
                state[slot] = DONE;
            }
        }
    }

    /// Whether a node hangs from the surface of `id`, which has none of its
    /// own to say so.
    fn hangs_something(&self, tables: &SceneProjectionTables, id: StableNodeId) -> bool {
        tables.linked.get(&id).is_some_and(|from| {
            from.iter().any(|from| {
                self.nodes
                    .get(from)
                    .is_some_and(|node| links_of(node).any(|link| link == (id, true)))
            })
        })
    }

    /// The transform track the painter evaluates for `node`'s own layer,
    /// `0` where a 3D context has the scene resolve it.
    fn presented_transform_id(&self, node: &SceneNodeMeta, state: &AncestorState) -> u32 {
        let id = self.gpu_motion_id_for(node.id, 0);
        if id == 0 {
            return 0;
        }
        let context = state.3;
        let transforms = node.transforms().map(|t| &t.transforms);
        let turned = transforms.is_some_and(|t| t.transform_3d.is_some());
        let hides_back = transforms
            .is_some_and(|t| t.backface_visibility == nana_ui_core::BackfaceVisibility::Hidden);
        if (context.blocks_3d && turned)
            || context.parent_perspective.is_some()
            || context.backface_hidden
            || hides_back
        {
            return 0;
        }
        id
    }
}
