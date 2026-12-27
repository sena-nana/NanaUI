//! Walking the index for a point: roots, escaped entries, `open_hit` and
//! painter hit tests.

use super::*;

impl HitIndex {
    pub(super) fn viewport_hit_at(&self, x: f32, y: f32) -> bool {
        (!self.viewport_roots.is_empty()
            && self.root_bounds.visit(x, y, &mut |slot| {
                self.roots[slot].is_some_and(|id| self.viewport_roots.contains(&id))
            }))
            || self.escaped_hit_at(x, y)
    }

    /// Whether an entry that hangs from its clip parent covers `(x, y)`. Its
    /// place among its new siblings is not its paint order, so such a point
    /// is ranked by paint order as a viewport root's is.
    fn escaped_hit_at(&self, x: f32, y: f32) -> bool {
        self.escaped.iter().any(|id| {
            self.entries.get(id).is_some_and(|indexed| {
                indexed.entry.escaped
                    && self
                        .reach_point(*id, x, y)
                        .is_some_and(|(x, y)| indexed.bounds.contains(x, y))
            })
        })
    }

    /// Emits the hits under `x`, `y`, topmost first by tree, until `emit`
    /// says to stop. Whether a box there is out of its place by paint that
    /// way ([`Self::raised`]), so that the hits have to be ranked by paint
    /// order.
    ///
    /// With `tips`, the entries only a tooltip looks for ([`HitEntry::tip`])
    /// are hits too.
    ///
    /// Once stopped, and while the index holds raised entries, the walk looks
    /// on for one that paints over what it left, hit testing nothing: what
    /// opens a stacking context keeps the levels under it, so it is not
    /// entered.
    ///
    /// The open levels are kept on the heap, so a subtree as deep as the tree
    /// allows is walked on any stack, in buffers reused from one query to the
    /// next.
    pub(super) fn visit_roots(
        &self,
        x: f32,
        y: f32,
        tips: bool,
        emit: &mut impl FnMut(StableNodeId) -> bool,
    ) -> bool {
        // A query `emit` starts from inside this one walks its own buffers.
        let mut fresh = HitVisitScratch::default();
        let mut held = self.visit_scratch.try_borrow_mut().ok();
        let scratch = held.as_deref_mut().unwrap_or(&mut fresh);
        scratch.open.clear();
        scratch.children.clear();
        self.root_bounds.visit(x, y, &mut |slot| {
            scratch
                .children
                .push(self.roots[slot].expect("live root bounds"));
            false
        });
        let mut walk = Walk::default();
        let roots = scratch.children.len();
        for next in 1..=roots {
            let root = Siblings {
                start: 0,
                next,
                end: roots,
            };
            self.walk_hits(root, x, y, tips, emit, scratch, &mut walk);
            if walk.ended {
                break;
            }
        }
        scratch.open.clear();
        scratch.children.clear();
        walk.misplaced
    }

    /// Walks the subtree of `root`'s entered root: see [`Self::visit_roots`].
    fn walk_hits(
        &self,
        root: Siblings,
        x: f32,
        y: f32,
        tips: bool,
        emit: &mut impl FnMut(StableNodeId) -> bool,
        scratch: &mut HitVisitScratch,
        walk: &mut Walk,
    ) {
        let HitVisitScratch { open, children } = scratch;
        let Some(level) = self.open_hit(children[root.next - 1], x, y, children) else {
            return;
        };
        open.push(level);
        // Hands a hit over, and ends the walk when nothing is left to learn.
        let mut emit = |id, walk: &mut Walk| {
            if !walk.stopped && emit(id) {
                walk.stopped = true;
                walk.ended = walk.misplaced || self.raised.is_empty();
            }
        };
        while let Some(top) = open.last_mut() {
            if top.children.next < top.children.end {
                let child = children[top.children.next];
                top.children.next += 1;
                if !top.emitted_menu && self.entries[&child].entry.z_index <= top.menu_z {
                    top.emitted_menu = true;
                    emit(top.id, walk);
                    if walk.ended {
                        return;
                    }
                }
                let (child_x, child_y) = top.child_point;
                let holds_levels = top.stacking;
                if walk.stopped {
                    let entry = &self.entries[&child].entry;
                    if entry.stacking {
                        // Its own level is all of it that can still matter.
                        if entry.z_index > 0
                            && !holds_levels
                            && self.is_misplaced(entry.z_index, root, open, children)
                        {
                            walk.misplaced = true;
                            walk.ended = true;
                            return;
                        }
                        continue;
                    }
                }
                if let Some(level) = self.open_hit(child, child_x, child_y, children) {
                    if level.z_index != 0 && !holds_levels && !walk.misplaced {
                        walk.misplaced = self.is_misplaced(level.z_index, root, open, children);
                    }
                    open.push(level);
                }
                continue;
            }
            let done = open.pop().expect("a level is open");
            children.truncate(done.children.start);
            if walk.stopped {
                continue;
            }
            if !done.emitted_menu {
                emit(done.id, walk);
            }
            let node = &self.entries[&done.id].entry;
            if !walk.stopped
                && (node.hittable || (tips && node.tip))
                && transformed_contains(node.layout, node.transform, node.persp, done.x, done.y)
                && painter_accepts(
                    node,
                    node.layout,
                    node.transform,
                    node.persp,
                    done.x,
                    done.y,
                )
            {
                emit(done.id, walk);
            }
            if walk.ended {
                return;
            }
        }
    }

    /// Whether a box at level `z_index`, met under the `open` ones, is out of
    /// its paint order at this point. By paint it stands at its level among
    /// what the nearest stacking context above it holds; by tree it is met
    /// where the boxes in between stand there, all on level 0. So it is met
    /// too late when one of their siblings on a level under its own came
    /// first, or, below 0, too early when one over it is still to come, or
    /// one of those boxes itself.
    ///
    /// Only what the point reaches counts: a full-size layer is in its place
    /// wherever nothing covers the box that holds it.
    fn is_misplaced(
        &self,
        z_index: i32,
        root: Siblings,
        open: &[OpenHit],
        children: &[StableNodeId],
    ) -> bool {
        for (at, holder) in open.iter().enumerate().rev() {
            if holder.stacking {
                return false;
            }
            let place = (z_index, holder.order);
            let siblings = at.checked_sub(1).map_or(root, |above| open[above].children);
            let place_of = |id: &StableNodeId| {
                let entry = &self.entries[id].entry;
                (entry.z_index, entry.order)
            };
            let misplaced = if z_index > 0 {
                children[siblings.start..siblings.next - 1]
                    .iter()
                    .any(|id| place_of(id) < place)
            } else {
                holder.hittable
                    || children[siblings.next..siblings.end]
                        .iter()
                        .any(|id| place_of(id) > place)
            };
            if misplaced {
                return true;
            }
        }
        false
    }

    /// `id` as an open level of [`Self::visit_roots`], its reachable children
    /// pushed onto `children`: `None` when the point misses it or one of its
    /// own clips, so nothing under it is hit.
    fn open_hit(
        &self,
        id: StableNodeId,
        x: f32,
        y: f32,
        children: &mut Vec<StableNodeId>,
    ) -> Option<OpenHit> {
        let indexed = self.entries.get(&id)?;
        if !indexed.bounds.contains(x, y) {
            return None;
        }
        let node = &indexed.entry;
        // Into the entry's own space: everything it holds is measured there.
        let (x, y) = (x - node.origin[0], y - node.origin[1]);
        if !node
            .self_clips
            .iter()
            .all(|(bounds, transform)| transformed_contains(*bounds, *transform, [0.0, 0.0], x, y))
        {
            return None;
        }
        if !path_clips_contain(&node.path_clips, node.transform, node.persp, x, y) {
            return None;
        }
        let menu_hit = node
            .menu
            .is_some_and(|menu| transformed_contains(menu, node.transform, node.persp, x, y));
        let mut children_ok = node
            .child_clips
            .iter()
            .all(|(bounds, transform)| transformed_contains(*bounds, *transform, [0.0, 0.0], x, y));
        // Children held in the entry's own layout coordinates take the
        // point through the inverse of its transform first.
        let child_point = if node.local_children {
            match transformed_point(node.transform, [0.0, 0.0], x, y) {
                Some((x, y)) => (x - indexed.shift[0], y - indexed.shift[1]),
                None => {
                    children_ok = false;
                    (x, y)
                }
            }
        } else {
            (x - indexed.shift[0], y - indexed.shift[1])
        };
        // The children the point can reach, topmost first, as the bounds
        // tree yields them.
        let children_start = children.len();
        if children_ok {
            indexed
                .child_bounds
                .visit(child_point.0, child_point.1, &mut |slot| {
                    children.push(indexed.children[slot].expect("live child bounds"));
                    false
                });
        }
        Some(OpenHit {
            id,
            x,
            y,
            child_point,
            children: Siblings {
                start: children_start,
                next: children_start,
                end: children.len(),
            },
            emitted_menu: !menu_hit,
            menu_z: node.z_index.max(1000),
            z_index: node.z_index,
            order: node.order,
            stacking: node.stacking,
            hittable: node.hittable,
        })
    }
}

/// How far a [`HitIndex::visit_roots`] walk is.
#[derive(Default)]
struct Walk {
    /// `emit` wants no more hits.
    stopped: bool,
    /// A box was met out of its paint order ([`HitIndex::is_misplaced`]).
    misplaced: bool,
    /// Nothing the walk could still meet matters.
    ended: bool,
}

/// One parent's children at the point, topmost first: a range of the walk's
/// shared list, and the next of them to visit.
#[derive(Clone, Copy)]
struct Siblings {
    start: usize,
    next: usize,
    end: usize,
}

/// A node [`HitIndex::visit_roots`] has entered and not yet finished.
pub(super) struct OpenHit {
    pub(super) id: StableNodeId,
    /// The point in this node's space (past its origin), and in its
    /// children's.
    pub(super) x: f32,
    pub(super) y: f32,
    child_point: (f32, f32),
    children: Siblings,
    /// Whether the node's menu, when the point is on it, is emitted yet.
    pub(super) emitted_menu: bool,
    menu_z: i32,
    /// From its [`HitEntry`].
    z_index: i32,
    order: usize,
    stacking: bool,
    hittable: bool,
}

/// Whether a painted node's painter takes a point its box already contains.
pub(super) fn painter_accepts(
    node: &HitEntry,
    layout: LayoutBox,
    transform: [f32; 6],
    persp: [f32; 2],
    x: f32,
    y: f32,
) -> bool {
    let Some(hit) = node.painter.as_deref() else {
        return true;
    };
    let Some((px, py)) = transformed_point(transform, persp, x, y) else {
        return false;
    };
    let local = [px - layout.x, py - layout.y];
    let size = [layout.width, layout.height];
    if let Some(answer) = hit.painter.painter().hit_test(local, size) {
        return answer;
    }
    hit.recording.as_ref().is_none_or(|recording| {
        recording
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(local, size)
    })
}

impl UiWorld {
    pub(super) fn painter_hit(
        &self,
        id: StableNodeId,
        layout: LayoutBox,
    ) -> Option<Arc<PainterHit>> {
        let painter = self.node_painter(id)?;
        let recording = painter
            .painter()
            .hit_painted_outline()
            .then(|| self.shared_recording(id, painter, layout))
            .flatten();
        Some(Arc::new(PainterHit {
            painter: painter.clone(),
            recording,
        }))
    }
}
