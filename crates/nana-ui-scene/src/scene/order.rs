//! Scene order projection.

use super::*;

impl UiScene {
    pub(super) fn sort_primitives(&mut self) {
        // Every primitive of a node sits under the same stack, so build it
        // once per node and hand out that `Arc`.
        let mut stacks: HashMap<VisualNode, GroupPrefix> = HashMap::default();
        // A painted node's primitives split around its children, and a scroll
        // view's bars sit over them, so each takes its own stack from the
        // node's prefix. Prefixes are remembered per visual node, a node's
        // being its visual parent's plus its own entry, so no node walks the
        // chain above it.
        let mut prefixes: HashMap<VisualNode, GroupPrefix> = HashMap::default();
        let keys: Vec<(SceneOrderKey, PrimitiveHandle)> = self
            .primitives
            .iter()
            .map(|(handle, held)| {
                let primitive = &held.primitive;
                let vn = primitive_visual_node(&self.nodes, primitive);
                if self.splits_paint(primitive.node) {
                    let prefix =
                        group_prefix_memo(&self.nodes, &self.node_order, &mut prefixes, vn);
                    let stack = order_stack(&self.nodes, &prefix, vn, primitive);
                    return (SceneOrderKey::at(stack, primitive), handle);
                }
                let stack = stacks.entry(vn).or_insert_with(|| {
                    let prefix =
                        group_prefix_memo(&self.nodes, &self.node_order, &mut prefixes, vn);
                    order_stack(&self.nodes, &prefix, vn, primitive)
                });
                (SceneOrderKey::at(Arc::clone(stack), primitive), handle)
            })
            .collect();
        // Same pass over the same places: the nth key belongs to the nth row.
        let mut nth = keys.iter();
        self.primitives.update_order(|handle, held| {
            let (key, of) = nth.next().expect("a key for each primitive");
            debug_assert_eq!(*of, handle);
            held.key = key.clone();
        });
        self.ordered = keys.into_iter().collect();
    }
}

/// Collect all nodes in iterative parent-before-child pre-order (root order +
/// detached nodes sorted deterministically by `StableNodeId`).
pub(super) fn collect_preorder_nodes(nodes: &SceneNodes) -> Vec<StableNodeId> {
    let mut roots: Vec<StableNodeId> = nodes
        .values()
        .filter(|node| node.parent.is_none_or(|p| !nodes.contains_key(&p)))
        .map(|node| node.id)
        .collect();
    roots.sort_unstable();

    let mut visited = NodeSet::default();
    visited.reserve(nodes.len());
    let mut order = Vec::with_capacity(nodes.len());
    let mut stack = Vec::new();

    for root in roots {
        if visited.insert(root) {
            stack.push(root);
            while let Some(id) = stack.pop() {
                order.push(id);
                if let Some(node) = nodes.get(&id) {
                    for &child in node.children.iter().rev() {
                        if nodes.contains_key(&child) && visited.insert(child) {
                            stack.push(child);
                        }
                    }
                }
            }
        }
    }
    if order.len() < nodes.len() {
        let mut detached: Vec<StableNodeId> = nodes
            .keys()
            .copied()
            .filter(|id| !visited.contains(id))
            .collect();
        detached.sort_unstable();
        for start in detached {
            if visited.insert(start) {
                stack.push(start);
                while let Some(id) = stack.pop() {
                    order.push(id);
                    if let Some(node) = nodes.get(&id) {
                        for &child in node.children.iter().rev() {
                            if nodes.contains_key(&child) && visited.insert(child) {
                                stack.push(child);
                            }
                        }
                    }
                }
            }
        }
    }
    order
}

impl UiScene {
    pub(super) fn rebuild_document_order(&mut self) {
        self.node_order.clear();
        let preorder = collect_preorder_nodes(&self.nodes);
        self.node_order.reserve(preorder.len());
        for (order, id) in preorder.into_iter().enumerate() {
            self.node_order.insert(id, order);
        }
    }
}
