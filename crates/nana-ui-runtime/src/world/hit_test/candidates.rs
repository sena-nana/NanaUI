//! World hit queries: paint-order keys, presentation and menu surfaces, the
//! candidate list and the topmost hit.

use super::*;

/// Paint order of one hit candidate: its stacking groups from the root down,
/// each a z-index and the length of the sibling-order path that reaches it.
///
/// Every group's path is a prefix of the one path, so the key is that path
/// plus the group cut points. It is compared as the list of `(z, path
/// prefix)` pairs it stands for, lexicographically. Kept as reusable buffers
/// so picking the topmost of several candidates allocates nothing once warm.
#[derive(Debug, Default, Clone)]
pub(in crate::world) struct HitPaintKey {
    groups: Vec<(i32, usize)>,
    pub(super) path: Vec<usize>,
    pub(super) chain: Vec<StableNodeId>,
    /// The visual parents from the candidate up: each node, whether it
    /// stands for its floating surface, and the level that gives it.
    steps: Vec<(StableNodeId, bool, Option<i32>)>,
}

impl HitPaintKey {
    pub(super) fn clear(&mut self) {
        self.groups.clear();
        self.path.clear();
        self.chain.clear();
        self.steps.clear();
    }
}

impl PartialEq for HitPaintKey {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == std::cmp::Ordering::Equal
    }
}

impl Eq for HitPaintKey {}

impl PartialOrd for HitPaintKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for HitPaintKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        for (&(z, len), &(other_z, other_len)) in self.groups.iter().zip(&other.groups) {
            let order = z
                .cmp(&other_z)
                .then_with(|| self.path[..len].cmp(&other.path[..other_len]));
            if order.is_ne() {
                return order;
            }
        }
        self.groups.len().cmp(&other.groups.len())
    }
}

/// What a node's own state makes of it in paint order.
#[derive(Debug, Clone, Copy)]
struct PaintFacts {
    /// Where it is mounted, when not in its parent.
    mount: Option<crate::VisualParent>,
    /// The `z-index` its style writes.
    style_z: Option<i32>,
    fixed: bool,
    /// Its level in the stacking context around it.
    level: i32,
    /// Whether it keeps the order of what it holds to itself, as Scene's
    /// stacking groups do.
    group: bool,
}

/// The facts of the nodes one query has asked about. The boxes it ranks
/// share their ancestors, so each is worked out once.
type PaintFactsMemo = crate::NodeMap<PaintFacts>;

/// Scratch for [`UiWorld::hit_test`]: the candidates at the point and the
/// best and current paint keys, reused across queries.
#[derive(Debug, Default)]
pub(in crate::world) struct HitScratch {
    pub(super) candidates: Vec<StableNodeId>,
    pub(super) best: HitPaintKey,
    pub(super) current: HitPaintKey,
    facts: PaintFactsMemo,
}

impl UiWorld {
    fn overlay_mount_visual_parent(
        &self,
        id: StableNodeId,
        overlay_surface: bool,
    ) -> Option<crate::VisualParent> {
        if overlay_surface {
            self.widget_visual_ref(id)
                .and_then(crate::WidgetVisualHandle::overlay_mount)
                .or_else(|| self.overlay_mount(id))
                .map(|mount| self.resolve_overlay_mount(id, mount))
        } else if let Some(mount) = self.overlay_mount(id) {
            Some(self.resolve_overlay_mount(id, mount))
        } else {
            self.parent_triggered_overlay_id(id)
                .map(crate::VisualParent::Overlay)
        }
    }

    // Fixed branches are separate spatial roots unless `OverlayMount` mounts
    // them into an enclosing modal, `TopLayer`, or inline under their parent.
    // Hit order uses the same visual parent chain as `UiScene`, so floating
    // overlays match paint stacking inside and outside modals.
    //
    // `at` is the point hit: a target's open menu there ranks at the menu's
    // level. Without one the key is the box's own.
    fn hit_paint_key(
        &self,
        index: &HitIndex,
        target: StableNodeId,
        at: Option<(f32, f32)>,
        facts: &mut PaintFactsMemo,
        key: &mut HitPaintKey,
    ) {
        key.clear();
        let mut dom = Some(target);
        while let Some(id) = dom {
            key.chain.push(id);
            dom = self.parent_id(id);
        }
        for &id in key.chain.iter().rev() {
            key.path
                .push(index.entries.get(&id).map_or(0, |entry| entry.entry.order));
        }
        let dom_len = |id: StableNodeId| -> usize {
            key.chain
                .iter()
                .position(|&dom_id| dom_id == id)
                .map_or(0, |pos| key.chain.len() - pos)
        };
        let triggered_surface = self.overlays_a11y.triggered_overlays.contains(&target)
            && at.is_some_and(|(x, y)| self.hanging_surface_contains(target, x, y));
        let menu_hit = !triggered_surface
            && at.is_some_and(|(x, y)| self.menu_region_contains(index, target, x, y));
        let select_menu = menu_hit && self.overlays_a11y.select_menus.contains(&target);
        let steps = &mut key.steps;
        let mut cursor = Some((target, triggered_surface || select_menu));
        let mut remaining = self.nodes.len().saturating_add(1);
        while let Some((id, overlay_surface)) = cursor {
            if remaining == 0 {
                break;
            }
            remaining -= 1;
            if overlay_surface {
                let base_z = if select_menu && id == target {
                    self.hit_motion_layout(id)
                        .z_index
                        .unwrap_or(0)
                        .max(crate::popover::MENU_OVERLAY_Z_INDEX)
                } else {
                    crate::popover::MENU_OVERLAY_Z_INDEX
                };
                match self
                    .overlay_mount_visual_parent(id, true)
                    .unwrap_or(crate::VisualParent::Root)
                {
                    crate::VisualParent::Root => {
                        steps.push((id, true, Some(base_z)));
                        break;
                    }
                    crate::VisualParent::TopLayer => {
                        steps.push((
                            id,
                            true,
                            Some(base_z.max(crate::popover::TOP_LAYER_Z_INDEX)),
                        ));
                        break;
                    }
                    crate::VisualParent::Modal(modal_id) => {
                        let modal_z = self.hit_motion_layout(modal_id).z_index.unwrap_or(0);
                        steps.push((id, true, Some(modal_z.saturating_add(base_z))));
                        cursor = Some((modal_id, false));
                    }
                    crate::VisualParent::Node(parent_id) => {
                        steps.push((id, true, Some(base_z)));
                        cursor = Some((parent_id, false));
                    }
                    crate::VisualParent::Overlay(menu_id) => {
                        steps.push((id, true, Some(base_z)));
                        cursor = Some((menu_id, true));
                    }
                }
                continue;
            }
            let PaintFacts {
                mount,
                style_z,
                fixed,
                ..
            } = self.paint_facts(id, facts);
            match mount {
                Some(crate::VisualParent::Root) => {
                    steps.push((
                        id,
                        false,
                        Some(
                            style_z
                                .unwrap_or(0)
                                .max(crate::popover::MENU_OVERLAY_Z_INDEX),
                        ),
                    ));
                    break;
                }
                Some(crate::VisualParent::TopLayer) => {
                    steps.push((
                        id,
                        false,
                        Some(style_z.unwrap_or(0).max(crate::popover::TOP_LAYER_Z_INDEX)),
                    ));
                    break;
                }
                Some(crate::VisualParent::Modal(modal_id)) => {
                    let modal_z = self.hit_motion_layout(modal_id).z_index.unwrap_or(0);
                    let z = modal_z.saturating_add(
                        style_z
                            .unwrap_or(0)
                            .max(crate::popover::MENU_OVERLAY_Z_INDEX),
                    );
                    steps.push((id, false, Some(z)));
                    cursor = Some((modal_id, false));
                }
                Some(crate::VisualParent::Node(parent_id)) => {
                    steps.push((id, false, None));
                    cursor = Some((parent_id, false));
                }
                Some(crate::VisualParent::Overlay(menu_id)) => {
                    steps.push((id, false, None));
                    cursor = Some((menu_id, true));
                }
                None => {
                    steps.push((id, false, None));
                    if fixed {
                        break;
                    }
                    cursor = self.parent_id(id).map(|parent| (parent, false));
                }
            }
        }
        let mut level = 0;
        for &(id, overlay_surface, z_override) in steps.iter().rev() {
            let path_len = dom_len(id);
            if overlay_surface {
                level = z_override
                    .unwrap_or(crate::popover::MENU_OVERLAY_Z_INDEX)
                    .max(level);
                key.groups.push((level, path_len));
                continue;
            }
            let facts = self.paint_facts(id, facts);
            level = z_override.unwrap_or(facts.level);
            let group = facts.group;
            if group || id == target {
                let z = if id == target && !group && menu_hit {
                    level.max(crate::popover::MENU_OVERLAY_Z_INDEX)
                } else {
                    level
                };
                key.groups.push((z, path_len));
            }
        }
    }

    /// `id`'s [`PaintFacts`], remembered in `memo`.
    fn paint_facts(&self, id: StableNodeId, memo: &mut PaintFactsMemo) -> PaintFacts {
        if let Some(&known) = memo.get(&id) {
            return known;
        }
        let node = self.record(id);
        let style = self.hit_motion_layout(id);
        // Its own level, as Scene keys it: an ancestor's `z-index` is
        // already in the group above, not this node's.
        let own_z = style.z_index.unwrap_or_else(|| self.own_z_index(id));
        let children = node
            .hierarchy
            .children
            .iter()
            .any(|child| self.is_mounted(*child));
        let opacity = self
            .sampled_compositor_opacity(id)
            .unwrap_or_else(|| style.opacity.unwrap_or(1.0))
            .clamp(0.0, 1.0);
        let filter_group = style
            .paint
            .filter
            .filter(|filter| !filter.is_identity())
            .is_some_and(|filter| {
                filter.blur_radius > 0.0
                    || filter.drop_shadow.is_some()
                    || children
                    || node.has_text
                    || self.nodes.custom_render(id).is_some()
            });
        // A scroll view whose bars can show groups what it holds, so its
        // bars paint over it: hit order cuts there too.
        let scrollbar_chrome = self
            .nodes
            .widget_visual(id)
            .is_some_and(|w| w.is(crate::VisualRole::SCROLLBAR_CHROME));
        let modal_frame = self
            .nodes
            .widget_visual(id)
            .is_some_and(|w| w.is(crate::VisualRole::MODAL_FRAME));
        // A painted node keeps its children between its two paint
        // phases, and an edge fade composites what it holds as one.
        let edge_fade = style.overflow_y.clips()
            && style
                .paint
                .scroll_edge_fade
                .is_some_and(nana_ui_core::ScrollEdgeFade::is_active);
        let group = modal_frame
            || self.node_painter(id).is_some()
            || (children
                && (crate::scene_contract::forms_stacking_context(&style, own_z)
                    || (opacity > 0.0 && opacity < 1.0)
                    || scrollbar_chrome
                    || edge_fade))
            || filter_group
            || !style.paint.mix_blend.is_normal();
        let facts = PaintFacts {
            mount: self.overlay_mount_visual_parent(id, false),
            style_z: style.z_index,
            fixed: style.position == PositionSpec::Fixed,
            level: own_z,
            group,
        };
        memo.insert(id, facts);
        facts
    }

    /// Sorts `boxes` by the paint order of their nodes, the topmost first.
    pub(super) fn sort_front_to_back<T>(&self, index: &HitIndex, boxes: &mut [(StableNodeId, T)]) {
        let mut facts = PaintFactsMemo::default();
        boxes.sort_by_cached_key(|(id, _)| {
            let mut key = HitPaintKey::default();
            self.hit_paint_key(index, *id, None, &mut facts, &mut key);
            std::cmp::Reverse(key)
        });
    }

    /// Whether `target`'s menu region (an open select menu, a hover card's
    /// connector strip) is at the window point `(x, y)`.
    fn menu_region_contains(&self, index: &HitIndex, target: StableNodeId, x: f32, y: f32) -> bool {
        let has_overlay = self
            .document_of(target)
            .is_some_and(|document| self.has_compositor_transform_overlay_for(document));
        index.entries.get(&target).is_some_and(|node| {
            node.entry.menu.is_some_and(|menu| {
                if has_overlay {
                    // The projection maps page coordinates; the menu is in
                    // the entry's own.
                    let at = self.layout_origin(target).unwrap_or_default();
                    let menu = LayoutBox {
                        x: menu.x + at[0],
                        y: menu.y + at[1],
                        ..menu
                    };
                    self.layout_projection_transform(target)
                        .is_some_and(|(transform, persp)| {
                            transformed_contains(menu, transform, persp, x, y)
                        })
                } else {
                    index.own_point(target, x, y).is_some_and(|(x, y)| {
                        transformed_contains(menu, node.entry.transform, node.entry.persp, x, y)
                    })
                }
            })
        })
    }

    /// Whether an open select menu of `index`'s document is at `(x, y)`, so
    /// the hit there is ranked by paint order rather than taken as the tree
    /// walk first meets one.
    fn select_menu_at(&self, index: &HitIndex, document: DocumentId, x: f32, y: f32) -> bool {
        !self.overlays_a11y.select_menus.is_empty()
            && self.overlays_a11y.select_menus.iter().any(|id| {
                self.document_of(*id) == Some(document)
                    && self.menu_region_contains(index, *id, x, y)
            })
    }

    pub(super) fn visit_presentation_roots(
        &self,
        index: &HitIndex,
        x: f32,
        y: f32,
        tips: bool,
        emit: &mut impl FnMut(StableNodeId) -> bool,
    ) -> bool {
        for slot in (0..index.roots.len()).rev() {
            let Some(id) = index.roots[slot] else {
                continue;
            };
            let base = (IDENTITY_AFFINE, [0.0, 0.0]);
            let base = if index
                .entries
                .get(&id)
                .is_some_and(|root| root.entry.escaped)
            {
                self.clip_bridge_transform(id, None, base, true)
            } else {
                base
            };
            if self.visit_presentation_hits(index, id, base, false, None, false, x, y, tips, emit) {
                return true;
            }
        }
        false
    }

    fn visit_presentation_hits(
        &self,
        index: &HitIndex,
        id: StableNodeId,
        parent_hit: ([f32; 6], [f32; 2]),
        parent_blocks_3d: bool,
        parent_persp: Option<nana_ui_core::ParentPerspective>,
        parent_backface_hidden: bool,
        x: f32,
        y: f32,
        tips: bool,
        emit: &mut impl FnMut(StableNodeId) -> bool,
    ) -> bool {
        let Some(indexed) = index.entries.get(&id) else {
            return false;
        };
        if self.motion_blocks_input(id) || self.inline_box_omitted(id) {
            return false;
        }
        if !self.nodes.contains(id) {
            return false;
        }
        let style = self.hit_motion_layout(id);
        let (parent_hit, parent_blocks_3d, parent_persp, parent_backface_hidden) =
            if style.position == PositionSpec::Fixed {
                (self.hanging_branch_transform(id), false, None, false)
            } else {
                (
                    parent_hit,
                    parent_blocks_3d,
                    parent_persp,
                    parent_backface_hidden,
                )
            };
        let Some(layout) = self.component_layout_box(id) else {
            return false;
        };
        let local =
            self.input_local_scene_transform(id, &style, layout, parent_blocks_3d, parent_persp);
        let (transform, persp) = then_hit(parent_hit, self.with_sticky_translation(id, local));
        let self_backface_hidden = parent_backface_hidden
            || (style.transforms.backface_visibility == nana_ui_core::BackfaceVisibility::Hidden
                && nana_ui_core::is_projective_backface(
                    transform,
                    persp,
                    layout.x + layout.width * 0.5,
                    layout.y + layout.height * 0.5,
                ));
        // The entry keeps its clips, menu and box in its own coordinates;
        // these transforms map the page's.
        let to_page = ([1.0, 0.0, 0.0, 1.0, layout.x, layout.y], [0.0, 0.0]);
        let own = then_hit((transform, persp), to_page);
        let parent_own = then_hit(parent_hit, to_page);
        let node = &indexed.entry;
        if !node
            .self_clips
            .iter()
            .all(|(bounds, _)| transformed_contains(*bounds, parent_own.0, parent_own.1, x, y))
        {
            return false;
        }
        if !path_clips_contain(&node.path_clips, own.0, own.1, x, y) {
            return false;
        }
        let menu_hit = !self_backface_hidden
            && node
                .menu
                .is_some_and(|menu| transformed_contains(menu, own.0, own.1, x, y));
        let children_ok = node
            .child_clips
            .iter()
            .all(|(bounds, _)| transformed_contains(*bounds, own.0, own.1, x, y));
        let scroll = self.nodes.scroll_offset(id);
        let child_transform = then_hit(
            (transform, persp),
            ([1.0, 0.0, 0.0, 1.0, -scroll.x, -scroll.y], [0.0, 0.0]),
        );
        let child_blocks_3d = parent_blocks_3d || style.fails_closed_3d_context();
        let child_persp = crate::world::presentation::child_parent_perspective(
            &style,
            layout,
            scroll,
            child_blocks_3d,
        );
        let menu_z = node.z_index.max(1000);
        let mut emitted_menu = !menu_hit;
        if children_ok {
            for slot in (0..indexed.children.len()).rev() {
                let Some(child) = indexed.children[slot] else {
                    continue;
                };
                if !emitted_menu
                    && index
                        .entries
                        .get(&child)
                        .is_some_and(|child| child.entry.z_index <= menu_z)
                {
                    emitted_menu = true;
                    if emit(id) {
                        return true;
                    }
                }
                // An escaped child takes the transforms of the ancestors it
                // passes over, but none of their scroll.
                let (parent_hit, next_persp) = if index
                    .entries
                    .get(&child)
                    .is_some_and(|child| child.entry.escaped)
                {
                    (
                        self.clip_bridge_transform(child, Some(id), child_transform, true),
                        None,
                    )
                } else {
                    (child_transform, child_persp)
                };
                if self.visit_presentation_hits(
                    index,
                    child,
                    parent_hit,
                    child_blocks_3d,
                    next_persp,
                    self_backface_hidden,
                    x,
                    y,
                    tips,
                    emit,
                ) {
                    return true;
                }
            }
        }
        if !emitted_menu && emit(id) {
            return true;
        }
        if (node.hittable || (tips && node.tip))
            && !self_backface_hidden
            && transformed_contains(node.layout, own.0, own.1, x, y)
            && painter_accepts(node, node.layout, own.0, own.1, x, y)
        {
            return emit(id);
        }
        false
    }

    /// Every hit at `(x, y)`, topmost first.
    pub fn hit_test_candidates(&self, document: DocumentId, x: f32, y: f32) -> Vec<StableNodeId> {
        self.count_hit_query();
        self.ranked_candidates(document, x, y, false)
    }

    fn count_hit_query(&self) {
        self.hit_index
            .hit_test_queries
            .set(self.hit_index.hit_test_queries.get() + 1);
    }

    fn ranked_candidates(
        &self,
        document: DocumentId,
        x: f32,
        y: f32,
        tips: bool,
    ) -> Vec<StableNodeId> {
        let mut candidates = Vec::new();
        let Some((forest, ranked)) =
            self.collect_hit_candidates(document, x, y, tips, &mut candidates)
        else {
            return candidates;
        };
        if ranked {
            let mut facts = PaintFactsMemo::default();
            candidates.sort_by_cached_key(|id| {
                let mut key = HitPaintKey::default();
                self.hit_paint_key(forest, *id, Some((x, y)), &mut facts, &mut key);
                std::cmp::Reverse(key)
            });
        }
        candidates
    }

    /// Hits at `(x, y)` in visit order, motion-blocked ones dropped, with
    /// the index and whether paint order ranks them otherwise there. `None`
    /// when the document has no hit index.
    fn collect_hit_candidates(
        &self,
        document: DocumentId,
        x: f32,
        y: f32,
        tips: bool,
        candidates: &mut Vec<StableNodeId>,
    ) -> Option<(&HitIndex, bool)> {
        candidates.clear();
        let forest = self.hit_index.hit_test_index.get(&document)?;
        let mut ranked = if self.has_compositor_transform_overlay_for(document) {
            self.visit_presentation_roots(forest, x, y, tips, &mut |id| {
                candidates.push(id);
                false
            });
            true
        } else {
            forest.visit_roots(x, y, tips, &mut |id| {
                candidates.push(id);
                false
            })
        };
        // An open menu's surface is not in its trigger's branch of the
        // index: it hangs above the page, out of the trigger's clips.
        for id in self.hanging_surfaces_at(document, x, y) {
            ranked = true;
            if !candidates.contains(&id) {
                candidates.push(id);
            }
        }
        candidates.retain(|id| !self.motion_blocks_input(*id));
        ranked =
            ranked || forest.viewport_hit_at(x, y) || self.select_menu_at(forest, document, x, y);
        Some((forest, ranked))
    }

    /// Open triggered menus (Popover, ActionMenu, HoverCard) of `document`
    /// whose surface is at `(x, y)`. The surface paints in the root stacking
    /// context at its content's level, so it takes the pointer there too:
    /// over the page, under its own items.
    fn hanging_surfaces_at(
        &self,
        document: DocumentId,
        x: f32,
        y: f32,
    ) -> impl Iterator<Item = StableNodeId> + '_ {
        self.overlays_a11y
            .triggered_overlays
            .iter()
            .copied()
            .filter(move |id| {
                self.document_of(*id) == Some(document)
                    && self.record(*id).interaction.pointer_events
                    && self.hanging_surface_contains(*id, x, y)
            })
    }

    pub(crate) fn hanging_surface_contains(&self, id: StableNodeId, x: f32, y: f32) -> bool {
        crate::popover::hanging_surface(self, id).is_some_and(|surface| {
            match self.hanging_surface_transform(id) {
                Some((transform, persp)) => transformed_contains(surface, transform, persp, x, y),
                None => surface.contains(x, y),
            }
        })
    }

    /// Hit-test queries answered since the world was created: one per
    /// [`Self::hit_test`] or [`Self::hit_test_candidates`] call. Input routing
    /// is budgeted against it (at most one per uncaptured pointer event).
    pub fn hit_test_queries(&self) -> u64 {
        self.hit_index.hit_test_queries.get()
    }
}

impl UiWorld {
    /// Topmost hit at `(x, y)`.
    ///
    /// Walks the same order as [`Self::hit_test_candidates`] but returns at the
    /// first hit, so pointer dispatch on every move does not collect and then
    /// discard the full candidate list. Only where a box there paints out of
    /// tree order are the candidates ranked.
    pub fn hit_test(&self, document: DocumentId, x: f32, y: f32) -> Option<StableNodeId> {
        self.count_hit_query();
        self.topmost_hit(document, x, y, false)
    }

    /// The box at `(x, y)` that takes no pointer but tells something of its
    /// own accord ([`Self::tells_tip`]), when nothing that takes the
    /// pointer or tells of its own lies over it. For a tooltip alone: who
    /// gets a press, a wheel, a drag or the cursor is [`Self::hit_test`]'s
    /// to say. A document where no such box has text to tell is not searched.
    pub(crate) fn tip_test(&self, document: DocumentId, x: f32, y: f32) -> Option<StableNodeId> {
        let index = self.hit_index.hit_test_index.get(&document)?;
        if !index
            .tips
            .any_told(self.layout_generation(), |id| !self.tip_text(id).is_empty())
        {
            return None;
        }
        self.count_hit_query();
        self.topmost_hit(document, x, y, true)
            .filter(|id| index.entries.get(id).is_some_and(|hit| hit.entry.tip))
    }

    fn topmost_hit(
        &self,
        document: DocumentId,
        x: f32,
        y: f32,
        tips: bool,
    ) -> Option<StableNodeId> {
        if self.motion.closing_surfaces_count != 0
            || self
                .hit_index
                .hit_test_index
                .get(&document)
                .is_some_and(|index| {
                    index.viewport_hit_at(x, y) || self.select_menu_at(index, document, x, y)
                })
            || self.hanging_surfaces_at(document, x, y).next().is_some()
        {
            return self.topmost_candidate(document, x, y, tips);
        }
        let forest = self.hit_index.hit_test_index.get(&document)?;
        let mut found = None;
        let misplaced = if self.has_compositor_transform_overlay_for(document) {
            // That walk does not look for misplaced boxes.
            !forest.raised.is_empty() || {
                self.visit_presentation_roots(forest, x, y, tips, &mut |id| {
                    found = Some(id);
                    true
                });
                false
            }
        } else {
            forest.visit_roots(x, y, tips, &mut |id| {
                found = Some(id);
                true
            })
        };
        if misplaced {
            return self.topmost_candidate(document, x, y, tips);
        }
        found
    }

    /// The one of `ids` in front at the window point `(x, y)`, among those
    /// whose box shows there ([`Self::shows_at`]).
    ///
    /// The nodes need not take the pointer themselves, but what does still
    /// covers them: a node loses the point to a hit painted over it, unless
    /// that hit is in the node's own subtree.
    pub(crate) fn front_most_at(
        &self,
        document: DocumentId,
        ids: impl Iterator<Item = StableNodeId>,
        x: f32,
        y: f32,
    ) -> Option<StableNodeId> {
        let index = self.hit_index.hit_test_index.get(&document)?;
        let mut facts = PaintFactsMemo::default();
        let mut key_of = |id| {
            let mut key = HitPaintKey::default();
            self.hit_paint_key(index, id, Some((x, y)), &mut facts, &mut key);
            key
        };
        let mut shown: Vec<_> = ids
            .filter(|id| self.document_of(*id) == Some(document))
            .filter(|id| self.shows_at(index, *id, x, y))
            .map(|id| (key_of(id), id))
            .collect();
        if shown.is_empty() {
            return None;
        }
        shown.sort_by(|a, b| b.0.cmp(&a.0));
        let Some(hit) = self.topmost_hit(document, x, y, false) else {
            return shown.first().map(|(_, id)| *id);
        };
        let over: HashSet<_> = std::iter::successors(Some(hit), |id| self.parent_id(*id)).collect();
        let hit_key = key_of(hit);
        shown
            .into_iter()
            .find(|(key, id)| over.contains(id) || *key > hit_key)
            .map(|(_, id)| id)
    }

    /// Whether `id`'s box is at the window point `(x, y)`, where it shows:
    /// through the scroll offsets and transforms above it and its own, and
    /// inside every clip that reaches it. Unlike a hit test it does not ask
    /// whether the node takes the pointer.
    fn shows_at(&self, index: &HitIndex, id: StableNodeId, x: f32, y: f32) -> bool {
        let (Some(indexed), Some(layout)) = (index.entries.get(&id), self.component_layout_box(id))
        else {
            return false;
        };
        self.computed_style(id)
            .is_some_and(|style| style.box_visible)
            && !self.is_inert(id)
            && !self.motion_blocks_input(id)
            && indexed.entry.layout.width > 0.0
            && self
                .pointer_layout_position(id, x, y)
                .is_some_and(|(x, y)| layout.contains(x, y))
            && self.point_passes_hit_clips(index, id, x, y)
    }

    /// [`Self::point_passes_hit_clips`] for one entry while a compositor
    /// transform runs in its document: the entry's transforms are those of
    /// the logical layout, so the point goes through the presented ones.
    fn point_passes_presented_clips(
        &self,
        entry: &HitEntry,
        with_child_clips: bool,
        x: f32,
        y: f32,
    ) -> bool {
        let id = entry.id;
        let Some([origin_x, origin_y]) = self.layout_origin(id) else {
            return false;
        };
        let holds = |own: bool, clip: &LayoutBox| {
            self.layout_projection_transform_from(id, own)
                .and_then(|(transform, persp)| transformed_point(transform, persp, x, y))
                .is_some_and(|(x, y)| clip.contains(x - origin_x, y - origin_y))
        };
        entry.self_clips.iter().all(|(clip, _)| holds(false, clip))
            && (!with_child_clips || entry.child_clips.iter().all(|(clip, _)| holds(true, clip)))
            && (entry.path_clips.is_empty()
                || self.layout_projection_transform(id).is_some_and(|own| {
                    let to_page = ([1.0, 0.0, 0.0, 1.0, origin_x, origin_y], [0.0, 0.0]);
                    let (transform, persp) = then_hit(own, to_page);
                    path_clips_contain(&entry.path_clips, transform, persp, x, y)
                }))
    }

    fn point_passes_hit_clips(&self, index: &HitIndex, id: StableNodeId, x: f32, y: f32) -> bool {
        let presented = self
            .document_of(id)
            .is_some_and(|document| self.has_compositor_transform_overlay_for(document));
        let mut cur = Some(id);
        let mut is_self = true;
        while let Some(node_id) = cur {
            let Some(indexed) = index.entries.get(&node_id) else {
                return false;
            };
            let entry = &indexed.entry;
            let check_child_clips = !is_self && !entry.child_clips.is_empty();
            if entry.self_clips.is_empty() && entry.path_clips.is_empty() && !check_child_clips {
                // Nothing of this entry's cuts the point.
            } else if presented {
                if !self.point_passes_presented_clips(entry, check_child_clips, x, y) {
                    return false;
                }
            } else {
                let Some((ox, oy)) = index.own_point(node_id, x, y) else {
                    return false;
                };
                if !entry.self_clips.iter().all(|(bounds, transform)| {
                    transformed_contains(*bounds, *transform, [0.0, 0.0], ox, oy)
                }) {
                    return false;
                }
                if !path_clips_contain(&entry.path_clips, entry.transform, entry.persp, ox, oy) {
                    return false;
                }
                if check_child_clips
                    && !entry.child_clips.iter().all(|(bounds, transform)| {
                        transformed_contains(*bounds, *transform, [0.0, 0.0], ox, oy)
                    })
                {
                    return false;
                }
            }
            is_self = false;
            cur = indexed.parent;
        }
        true
    }

    /// Topmost `pointer-events: none` scroll container in `document` whose
    /// shown scrollbar lane lies under `(x, y)` and paints above `hit`.
    pub(crate) fn topmost_scrollbar_lane_above(
        &self,
        document: DocumentId,
        x: f32,
        y: f32,
        hit: Option<StableNodeId>,
        mut lane_contains: impl FnMut(StableNodeId) -> bool,
    ) -> Option<StableNodeId> {
        if self.scroll.containers.is_empty() {
            return None;
        }
        let index = self.hit_index.hit_test_index.get(&document)?;
        let mut hit_key: Option<HitPaintKey> = None;
        let mut candidate_key = HitPaintKey::default();
        let mut facts = PaintFactsMemo::default();
        let mut best: Option<(StableNodeId, HitPaintKey)> = None;
        for &id in &self.scroll.containers {
            if self.document_of(id) != Some(document) || !self.is_mounted(id) {
                continue;
            }
            let Some(node) = self.nodes.get(id) else {
                continue;
            };
            if !node.interaction.pointer_events || self.is_inert(id) {
                continue;
            }
            if self.used_pointer_events(id).hittable() && node.resolved.0.pointer_events.hittable()
            {
                continue;
            }
            if !self.has_active_scrollbar_chrome(id)
                || !self.scrollbar_subtree_visible(id)
                || !lane_contains(id)
                || !self.point_passes_hit_clips(index, id, x, y)
            {
                continue;
            }
            self.hit_paint_key(index, id, Some((x, y)), &mut facts, &mut candidate_key);
            if let Some(hit_id) = hit {
                let floor = hit_key.get_or_insert_with(|| {
                    let mut key = HitPaintKey::default();
                    self.hit_paint_key(index, hit_id, Some((x, y)), &mut facts, &mut key);
                    key
                });
                if candidate_key <= *floor {
                    continue;
                }
            }
            if best
                .as_ref()
                .is_none_or(|(_, best_key)| candidate_key > *best_key)
            {
                best = Some((id, std::mem::take(&mut candidate_key)));
            }
        }
        best.map(|(id, _)| id)
    }

    /// The first of [`Self::hit_test_candidates`] without collecting or
    /// sorting them: the highest paint key wins, the earliest visited on a
    /// tie (the stable sort's first). Reuses the world's scratch, so a pointer
    /// moving inside a scroll viewport allocates nothing once warm.
    fn topmost_candidate(
        &self,
        document: DocumentId,
        x: f32,
        y: f32,
        tips: bool,
    ) -> Option<StableNodeId> {
        let Ok(mut scratch) = self.hit_index.hit_scratch.try_borrow_mut() else {
            // Only a hit query made from inside another one lands here.
            return self
                .ranked_candidates(document, x, y, tips)
                .into_iter()
                .next();
        };
        let HitScratch {
            candidates,
            best,
            current,
            facts,
        } = &mut *scratch;
        let (forest, ranked) = self.collect_hit_candidates(document, x, y, tips, candidates)?;
        if !ranked {
            return candidates.first().copied();
        }
        facts.clear();
        let mut top = None;
        for &id in candidates.iter() {
            self.hit_paint_key(forest, id, Some((x, y)), facts, current);
            if top.is_none() || *current > *best {
                std::mem::swap(best, current);
                top = Some(id);
            }
        }
        top
    }
}
