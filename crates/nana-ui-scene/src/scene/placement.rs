//! Where a retained record stands now.
//!
//! A record's primitives, its component geometry and the clips it cuts its
//! own content with are in the node's own coordinates: its border box at
//! the origin ([`UiScene::record_box`]). They are drawn at the node's page
//! origin ([`UiScene::paint_origin`]), the same sum down the frame chain the
//! runtime takes. When layout only moves a subtree, the runtime sends its
//! root's new local box ([`ExtractedMove`]) and nothing for what it holds:
//! every record under it is drawn at its new origin, and nothing is rebuilt.
//!
//! A widget visual whose geometry reads the page is the exception: its record
//! is on the page, and the runtime extracts it again whenever it moves.
use super::*;

#[cfg(test)]
thread_local! {
    static UNCACHED_ORIGIN_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn take_uncached_origin_walks() -> usize {
    UNCACHED_ORIGIN_WALKS.with(|walks| walks.replace(0))
}

impl UiScene {
    /// Where `node`'s border box stands on the page now: its frame's origin
    /// plus its local box, summed down from the top one axis at a time, as
    /// the runtime sums them (`UiWorld::layout_box`). For a record extracted
    /// since the last move above it this is its [`ExtractedNode::layout`]
    /// origin to the bit. A frame the scene does not hold leaves the record
    /// where it was extracted.
    pub(super) fn placed_origin(&self, node: &SceneNodeMeta) -> [f32; 2] {
        if !self.placement_live {
            return [node.layout.x, node.layout.y];
        }
        self.derived_projection()
            .placed_origin(node.id)
            .unwrap_or_else(|| placed_origin_uncached(&self.nodes, node))
    }

    /// [`Self::placed_origin`] of `id`, for a caller that holds the scene:
    /// no lock.
    pub(super) fn placed_origin_mut(&mut self, id: StableNodeId) -> Option<[f32; 2]> {
        let node = self.nodes.get(&id)?;
        if !self.placement_live {
            return Some([node.layout.x, node.layout.y]);
        }
        if let Some(origin) = self
            .derived
            .get_mut()
            .expect("scene derived")
            .as_ref()
            .and_then(|d| d.projection.as_ref())
            .and_then(|t| t.placed_origin(id))
        {
            return Some(origin);
        }
        Some(placed_origin_uncached(&self.nodes, node))
    }

    /// `node`'s box where it stands now, at its record's size.
    pub(super) fn placed_layout(&self, node: &SceneNodeMeta) -> LayoutBox {
        self.placed_origin(node).into_layout(node)
    }

    /// Where `node`'s primitives, component geometry and own clips are drawn
    /// from: its page origin, or the page's for a record that is on the page
    /// ([`record_on_page`]).
    pub(super) fn paint_origin(&self, node: &SceneNodeMeta) -> [f32; 2] {
        if SceneTraits::has(node, SceneTraits::ON_PAGE) {
            [0.0, 0.0]
        } else {
            self.placed_origin(node)
        }
    }

    /// [`Self::paint_origin`] by id; the page's for a node the scene does not
    /// hold.
    pub(super) fn paint_origin_of(&self, id: StableNodeId) -> [f32; 2] {
        self.nodes
            .get(&id)
            .map_or([0.0, 0.0], |node| self.paint_origin(node))
    }

    /// `node`'s border box in the space its record is in: at the origin, or
    /// where it was extracted for a record on the page.
    pub(super) fn record_box(node: &SceneNodeMeta) -> LayoutBox {
        if record_on_page(node) {
            node.layout
        } else {
            LayoutBox {
                x: 0.0,
                y: 0.0,
                ..node.layout
            }
        }
    }

    /// Where `id`'s box stands now, before any scroll or transform.
    pub fn node_layout_bounds(&self, id: StableNodeId) -> Option<SceneRect> {
        let node = self.nodes.get(&id)?;
        Some(scene_rect(self.placed_layout(node)))
    }

    /// `rect`, given in the space `primitive`'s node's record is in (any of
    /// its own geometry), where it stands on the page now.
    pub fn place_rect(&self, node: StableNodeId, rect: SceneRect) -> SceneRect {
        let [x, y] = self.paint_origin_of(node);
        offset_rect(rect, [x, y])
    }

    /// `primitive`'s bounds where they stand on the page now, before any
    /// scroll or transform: its [`ScenePrimitive::bounds`] moved to its
    /// node's origin.
    pub fn primitive_layout_bounds(&self, primitive: &ScenePrimitive) -> SceneRect {
        self.place_rect(primitive.node, primitive.bounds)
    }
}

/// `rect` moved by `origin`, one add per axis: the one way a record's
/// geometry is put on the page, so every reader puts it at the same place
/// to the bit.
pub(super) fn offset_rect(rect: SceneRect, [x, y]: [f32; 2]) -> SceneRect {
    SceneRect {
        x: x + rect.x,
        y: y + rect.y,
        ..rect
    }
}

/// Whether `node`'s record -- its component geometry and so its primitives
/// -- is on the page rather than in its own coordinates.
///
/// The record's own answer, for what draws from a record whoever holds it
/// ([`UiScene::record_box`], a component's text); [`SceneTraits::ON_PAGE`]
/// is this, kept.
pub(super) fn record_on_page(node: &SceneNodeMeta) -> bool {
    SceneTraits::has(node, SceneTraits::ON_PAGE)
}

/// Uncached `placed_origin` respecting `placement_live`: returns the
/// extracted `node.layout` origin until the first `ExtractedMove`.
pub(super) fn placed_origin_live(
    nodes: &SceneNodes,
    placement_live: bool,
    node: &SceneNodeMeta,
) -> [f32; 2] {
    if !placement_live {
        [node.layout.x, node.layout.y]
    } else {
        placed_origin_uncached(nodes, node)
    }
}

/// A memo entry is absolute only when its complete chain stayed within the
/// depth bound. `depth` lets a deeper query detect that its own walk would
/// have reached the bound before this entry.
#[derive(Debug, Clone, Copy)]
enum Origin {
    Unknown,
    Visiting,
    Placed { point: [f32; 2], depth: u16 },
}

#[derive(Debug, Default)]
pub(super) struct PlacementMemo {
    origins: NodeMap<Origin>,
    chain: Vec<(StableNodeId, [f32; 2])>,
}

impl PlacementMemo {
    pub(super) fn origin(&mut self, nodes: &SceneNodes, node: &SceneNodeMeta) -> [f32; 2] {
        if is_document(node) {
            return [0.0, 0.0];
        }
        let start = node;
        let mut cursor = node;
        let mut depth = 0usize;
        let mut memo_depth = 0u16;
        let mut origin = loop {
            if depth >= MAX_ANCESTOR_DEPTH {
                return self.unstable(nodes, start);
            }
            match self
                .origins
                .get(&cursor.id)
                .copied()
                .unwrap_or(Origin::Unknown)
            {
                Origin::Placed {
                    point,
                    depth: parent_depth,
                } if depth
                    .checked_add(usize::from(parent_depth))
                    .is_some_and(|total| total < MAX_ANCESTOR_DEPTH) =>
                {
                    memo_depth = parent_depth;
                    break point;
                }
                Origin::Placed { .. } | Origin::Visiting => {
                    return self.unstable(nodes, start);
                }
                Origin::Unknown => {}
            }
            let local_layout = cursor.effective_local_layout();
            let local = [local_layout.x, local_layout.y];
            if is_document(cursor) {
                self.origins.insert(
                    cursor.id,
                    Origin::Placed {
                        point: [0.0, 0.0],
                        depth: 0,
                    },
                );
                break [0.0, 0.0];
            }
            let frame = match cursor.layout_frame {
                LayoutFrame::Parent => cursor.parent,
                LayoutFrame::Block(block) => Some(block),
                LayoutFrame::Page => None,
            };
            let parent = match frame.map(|id| (id, nodes.get(&id))) {
                None => {
                    self.cache_resolved(cursor.id, local, memo_depth);
                    break local;
                }
                Some((_, None)) => {
                    let extracted = [cursor.layout.x, cursor.layout.y];
                    self.cache_resolved(cursor.id, extracted, memo_depth);
                    break extracted;
                }
                Some((_, Some(parent))) if is_document(parent) => {
                    self.cache_resolved(cursor.id, local, memo_depth);
                    break local;
                }
                Some((id, Some(parent))) => (id, parent),
            };
            if parent.0 == cursor.id
                || matches!(
                    self.origins
                        .get(&parent.0)
                        .copied()
                        .unwrap_or(Origin::Unknown),
                    Origin::Visiting
                )
            {
                return self.unstable(nodes, start);
            }
            self.origins.insert(cursor.id, Origin::Visiting);
            self.chain.push((cursor.id, local));
            cursor = parent.1;
            depth += 1;
        };
        while let Some((child, offset)) = self.chain.pop() {
            memo_depth += 1;
            origin = [origin[0] + offset[0], origin[1] + offset[1]];
            self.origins.insert(
                child,
                Origin::Placed {
                    point: origin,
                    depth: memo_depth,
                },
            );
        }
        origin
    }

    fn cache_resolved(&mut self, key: StableNodeId, point: [f32; 2], depth: u16) {
        self.origins.insert(key, Origin::Placed { point, depth });
    }

    /// Depth and cycle fallbacks are relative to the query's starting node.
    /// Drop all provisional entries and reproduce the uncached walk.
    fn unstable(&mut self, nodes: &SceneNodes, node: &SceneNodeMeta) -> [f32; 2] {
        for (id, _) in self.chain.drain(..) {
            self.origins.insert(id, Origin::Unknown);
        }
        placed_origin_uncached_raw(nodes, node)
    }

    pub(super) fn origins_for(
        &mut self,
        nodes: &SceneNodes,
        ancestors: &[&SceneNodeMeta],
        placement_live: bool,
    ) -> (NodeMap<usize>, Vec<[f32; 2]>) {
        let mut index = NodeMap::default();
        index.reserve(ancestors.len());
        let mut origins = Vec::with_capacity(ancestors.len());
        for (slot, ancestor) in ancestors.iter().enumerate() {
            index.insert(ancestor.id, slot);
            origins.push(if placement_live {
                self.origin(nodes, ancestor)
            } else {
                [ancestor.layout.x, ancestor.layout.y]
            });
        }
        (index, origins)
    }
}

impl UiScene {
    pub(super) fn compute_placed_origins(
        &self,
        nodes: &[&SceneNodeMeta],
        index: &NodeMap<usize>,
    ) -> Vec<[f32; 2]> {
        if !self.placement_live {
            return nodes.iter().map(|n| [n.layout.x, n.layout.y]).collect();
        }
        let n = nodes.len();
        let mut origins: Vec<Option<[f32; 2]>> = vec![None; n];
        let mut chain: Vec<usize> = Vec::new();
        for start in 0..n {
            if origins[start].is_some() {
                continue;
            }
            chain.clear();
            let mut cur = start;
            let mut depth = 0usize;
            let mut origin = loop {
                if let Some(resolved) = origins[cur] {
                    break resolved;
                }
                let node = nodes[cur];
                if is_document(node) || depth >= MAX_ANCESTOR_DEPTH {
                    origins[cur] = Some([0.0, 0.0]);
                    break [0.0, 0.0];
                }
                let frame = match node.layout_frame {
                    LayoutFrame::Parent => node.parent,
                    LayoutFrame::Block(block) => Some(block),
                    LayoutFrame::Page => None,
                };
                match frame.and_then(|id| index.get(&id).copied()) {
                    None => {
                        let base = if frame.is_none() {
                            let local = node.effective_local_layout();
                            [local.x, local.y]
                        } else {
                            [node.layout.x, node.layout.y]
                        };
                        origins[cur] = Some(base);
                        break base;
                    }
                    Some(frame_idx) => {
                        let frame_node = nodes[frame_idx];
                        if is_document(frame_node) {
                            let local = node.effective_local_layout();
                            let base = [local.x, local.y];
                            origins[cur] = Some(base);
                            break base;
                        }
                        if frame_idx == cur || chain.contains(&frame_idx) {
                            let local = node.effective_local_layout();
                            let base = [local.x, local.y];
                            origins[cur] = Some(base);
                            break base;
                        }
                        chain.push(cur);
                        cur = frame_idx;
                        depth += 1;
                    }
                }
            };
            for &idx in chain.iter().rev() {
                let node = nodes[idx];
                let local = node.effective_local_layout();
                origin = [origin[0] + local.x, origin[1] + local.y];
                origins[idx] = Some(origin);
            }
        }
        origins
            .into_iter()
            .map(|origin| origin.unwrap_or([0.0, 0.0]))
            .collect()
    }

    /// Called only after the pass has finished writing its records. Never
    /// consult the previous projection or construct the next one here.
    pub(super) fn rebuild_origin(&mut self, node: &SceneNodeMeta) -> [f32; 2] {
        if !self.placement_live {
            return [node.layout.x, node.layout.y];
        }
        if self.rebuild_scratch.active {
            self.rebuild_scratch.placement.origin(&self.nodes, node)
        } else {
            placed_origin_uncached(&self.nodes, node)
        }
    }

    pub(super) fn rebuild_layout(&mut self, node: &SceneNodeMeta) -> LayoutBox {
        self.rebuild_origin(node).into_layout(node)
    }

    pub(super) fn rebuild_paint_origin(&mut self, node: &SceneNodeMeta) -> [f32; 2] {
        if record_on_page(node) {
            [0., 0.]
        } else {
            self.rebuild_origin(node)
        }
    }

    pub(super) fn rebuild_logical_transform(
        &mut self,
        node: &SceneNodeMeta,
        page_layout: LayoutBox,
        blocks_3d: bool,
        parent_perspective: Option<nana_ui_core::ParentPerspective>,
    ) -> AffineTransform {
        if node.position != nana_ui_core::PositionSpec::Sticky || node.sticky_meta().is_none() {
            return self.logical_page_transform_at(
                node,
                page_layout,
                blocks_3d,
                parent_perspective,
                None,
            );
        }
        let mut memo = std::mem::take(&mut self.rebuild_scratch.placement);
        let ancestors: Vec<_> = node
            .parent
            .into_iter()
            .flat_map(|parent| super::ancestors::ancestor_nodes(&self.nodes, parent))
            .map(|(_, ancestor)| ancestor)
            .collect();
        let (index, origins) = memo.origins_for(&self.nodes, &ancestors, self.placement_live);
        drop(ancestors);
        let transform = self.logical_page_transform_at(
            node,
            page_layout,
            blocks_3d,
            parent_perspective,
            Some((&index, &origins)),
        );
        self.rebuild_scratch.placement = memo;
        transform
    }
}

pub(super) fn placed_origin_uncached(nodes: &SceneNodes, node: &SceneNodeMeta) -> [f32; 2] {
    placed_origin_uncached_raw(nodes, node)
}

fn placed_origin_uncached_raw(nodes: &SceneNodes, node: &SceneNodeMeta) -> [f32; 2] {
    #[cfg(test)]
    UNCACHED_ORIGIN_WALKS.with(|walks| walks.set(walks.get() + 1));
    if is_document(node) {
        return [0.0, 0.0];
    }
    let mut chain: Vec<&SceneNodeMeta> = Vec::new();
    let mut cursor = node;
    let mut depth = 0usize;
    let mut origin = loop {
        if depth >= MAX_ANCESTOR_DEPTH {
            let local = cursor.effective_local_layout();
            break [local.x, local.y];
        }
        depth += 1;
        let frame = match cursor.layout_frame {
            LayoutFrame::Parent => cursor.parent,
            LayoutFrame::Block(block) => Some(block),
            LayoutFrame::Page => None,
        };
        match frame {
            None => {
                let local = cursor.effective_local_layout();
                break [local.x, local.y];
            }
            Some(frame) => match nodes.get(&frame) {
                Some(frame) if is_document(frame) => {
                    let local = cursor.effective_local_layout();
                    break [local.x, local.y];
                }
                Some(frame) => {
                    chain.push(cursor);
                    cursor = frame;
                }
                None => break [cursor.layout.x, cursor.layout.y],
            },
        }
    };
    for node in chain.into_iter().rev() {
        let local = node.effective_local_layout();
        origin = [origin[0] + local.x, origin[1] + local.y];
    }
    origin
}

pub(super) fn is_document(node: &SceneNodeMeta) -> bool {
    node.flags.contains(NodeMetaFlags::IS_DOCUMENT)
}
