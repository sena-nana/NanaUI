//! Scene order projection.

use super::*;

/// How far apart document orders are handed out: a node added later takes a
/// number between its neighbours', and theirs stand.
const ORDER_GAP: usize = 1 << 20;

/// The document orders [`UiScene::renumber_document`] changed.
pub(super) enum Renumbered {
    All,
    Nodes(Vec<StableNodeId>),
}

impl UiScene {
    /// Puts every primitive at its place in the paint order. A key that
    /// comes to what it was keeps its entry, so a delta that moved few pays
    /// a comparison for the rest.
    pub(super) fn sort_primitives(&mut self) {
        // Every primitive of a node sits under the same stack, so build it
        // once per node and hand out that `Arc`.
        let mut stacks = PrefixMemo::default();
        // A painted node's primitives split around its children, and a scroll
        // view's bars sit over them, so each takes its own stack from the
        // node's prefix. Prefixes are remembered per visual node, a node's
        // being its visual parent's plus its own entry, so no node walks the
        // chain above it.
        let mut prefixes = PrefixMemo::default();
        let (nodes, node_order, custom_paint) = (&self.nodes, &self.node_order, &self.custom_paint);
        let mut moved: Vec<(SceneOrderKey, SceneOrderKey, PrimitiveHandle)> = Vec::new();
        self.primitives.update_order(|handle, held| {
            let primitive = &held.primitive;
            let vn = primitive_visual_node(nodes, primitive);
            let mut stack_of = || {
                let prefix = group_prefix_memo(nodes, node_order, &mut prefixes, vn);
                order_stack_reusing(nodes, &prefix, vn, primitive, Some(&held.key.stack))
            };
            let stack = if splits_paint(nodes, custom_paint, primitive.node) {
                stack_of()
            } else {
                Arc::clone(stacks.entry(vn).or_insert_with(stack_of))
            };
            let key = SceneOrderKey::at(stack, primitive);
            if key != held.key {
                let old = std::mem::replace(&mut held.key, key.clone());
                moved.push((old, key, handle));
            }
        });
        // Out before any goes in. Past a share of the table, one sorted
        // build costs less than finding each.
        if moved.len() * 4 > self.primitives.len() {
            self.ordered = self
                .primitives
                .iter()
                .map(|(handle, held)| (held.key.clone(), handle))
                .collect();
            return;
        }
        for (old, _, _) in &moved {
            self.ordered.remove(old);
        }
        self.ordered
            .extend(moved.into_iter().map(|(_, key, handle)| (key, handle)));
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
    /// Numbers the nodes by their place in the document. The numbers only
    /// compare, so a node that keeps its place among those that keep theirs
    /// keeps its number, and the rest take the room between.
    pub(super) fn renumber_document(&mut self) -> Renumbered {
        let preorder = collect_preorder_nodes(&self.nodes);
        self.node_order.retain(|id, _| self.nodes.contains_key(id));
        let held: Vec<Option<usize>> = preorder
            .iter()
            .map(|id| self.node_order.get(id).copied())
            .collect();
        if let Some(changed) = numbers_between(&held) {
            let changed = changed
                .into_iter()
                .map(|(at, order)| {
                    self.node_order.insert(preorder[at], order);
                    preorder[at]
                })
                .collect();
            return Renumbered::Nodes(changed);
        }
        let gap = (usize::MAX / (preorder.len() + 2)).min(ORDER_GAP);
        self.node_order.reserve(preorder.len());
        for (at, id) in preorder.into_iter().enumerate() {
            self.node_order.insert(id, (at + 1) * gap);
        }
        Renumbered::All
    }
}

/// The places of `held` that need a number, each with one, for the whole to
/// increase: the longest run of numbers that already does stands. `None`
/// when half or more would change, or when some gap has no room.
fn numbers_between(held: &[Option<usize>]) -> Option<Vec<(usize, usize)>> {
    let mut keep = longest_increasing(held);
    if keep.len() * 2 <= held.len() {
        return None;
    }
    let mut changed = Vec::with_capacity(held.len() - keep.len());
    let mut at = 0;
    let mut below = 0usize;
    // Past the last kept number there is a whole gap for each.
    let last = held[*keep.last()?]?;
    let tail = held.len() - 1 - keep.last()?;
    let end = last.checked_add((tail + 1).checked_mul(ORDER_GAP)?)?;
    keep.push(held.len());
    for kept in keep {
        let above = if kept == held.len() { end } else { held[kept]? };
        let step = (above - below) / (kept - at + 1);
        if step == 0 {
            return None;
        }
        changed.extend((at..kept).map(|place| (place, below + (place - at + 1) * step)));
        below = above;
        at = kept + 1;
    }
    Some(changed)
}

/// The places of a longest strictly increasing run of the numbers in `held`.
fn longest_increasing(held: &[Option<usize>]) -> Vec<usize> {
    // `tails[n]`: where the lowest end of a run of `n + 1` is.
    let mut tails: Vec<usize> = Vec::new();
    let mut before = vec![usize::MAX; held.len()];
    for (at, number) in held.iter().enumerate() {
        if number.is_none() {
            continue;
        }
        let n = match tails.last() {
            Some(&last) if held[last] >= *number => {
                tails.partition_point(|&tail| held[tail] < *number)
            }
            _ => tails.len(),
        };
        if n > 0 {
            before[at] = tails[n - 1];
        }
        if n == tails.len() {
            tails.push(at);
        } else {
            tails[n] = at;
        }
    }
    let mut run = Vec::with_capacity(tails.len());
    let mut at = tails.last().copied();
    while let Some(place) = at {
        run.push(place);
        at = Some(before[place]).filter(|&before| before != usize::MAX);
    }
    run.reverse();
    run
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_fill_the_gaps_and_the_longest_run_stands() {
        let g = ORDER_GAP;
        let some = |numbers: &[usize]| numbers.iter().copied().map(Some).collect::<Vec<_>>();
        // Nothing to number.
        assert_eq!(numbers_between(&some(&[g, 2 * g])), Some(vec![]));
        // One added in the middle, one at each end.
        assert_eq!(
            numbers_between(&[
                None,
                Some(g),
                None,
                Some(2 * g),
                Some(3 * g),
                Some(4 * g),
                None
            ]),
            Some(vec![(0, g / 2), (2, g + g / 2), (6, 5 * g)])
        );
        // The last moved to the front, and the first to the back: it alone.
        assert_eq!(
            numbers_between(&some(&[4 * g, g, 2 * g, 3 * g])),
            Some(vec![(0, g / 2)])
        );
        assert_eq!(
            numbers_between(&some(&[2 * g, 3 * g, 4 * g, g])),
            Some(vec![(3, 5 * g)])
        );
        // No room, and too much to change.
        assert_eq!(numbers_between(&[Some(4), None, Some(5), Some(6)]), None);
        assert_eq!(numbers_between(&[None, None, Some(g)]), None);
        assert_eq!(numbers_between(&[]), None);
    }
}
