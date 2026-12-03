//! Bounded per-scene mutation damage history for incremental partial repaint.
//!
//! Each in-place mutation (`apply_delta_with_moves`, compositor/presentation
//! updates, or theme-wide setters) appends a monotonically increasing revision
//! carrying either a conservative world-space bounding box (`Some(SceneRect)`)
//! or a full-frame invalidation (`None`).

use std::collections::VecDeque;

use super::geometry::SceneRect;

pub(super) const SCENE_DAMAGE_HISTORY_CAPACITY: usize = 32;

pub(super) const EMPTY_SCENE_RECT: SceneRect = SceneRect {
    x: 0.0,
    y: 0.0,
    width: 0.0,
    height: 0.0,
};

pub(super) fn is_empty_rect(rect: SceneRect) -> bool {
    !(rect.width > 0.0 && rect.height > 0.0)
        || !rect.x.is_finite()
        || !rect.y.is_finite()
        || !rect.width.is_finite()
        || !rect.height.is_finite()
}

pub(super) fn union_scene_rect(a: SceneRect, b: SceneRect) -> SceneRect {
    if is_empty_rect(a) {
        return if is_empty_rect(b) {
            EMPTY_SCENE_RECT
        } else {
            b
        };
    }
    if is_empty_rect(b) {
        return a;
    }
    let left = a.x.min(b.x);
    let top = a.y.min(b.y);
    let right = (a.x + a.width).max(b.x + b.width);
    let bottom = (a.y + a.height).max(b.y + b.height);
    SceneRect {
        x: left,
        y: top,
        width: (right - left).max(0.0),
        height: (bottom - top).max(0.0),
    }
}

/// Bounded ring buffer of world-space scene mutation damage rectangles.
#[derive(Debug, Clone)]
pub(super) struct SceneDamageHistory {
    rev: u64,
    entries: VecDeque<(u64, Option<SceneRect>)>,
}

impl Default for SceneDamageHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl SceneDamageHistory {
    pub(super) fn new() -> Self {
        Self {
            rev: 0,
            entries: VecDeque::with_capacity(SCENE_DAMAGE_HISTORY_CAPACITY),
        }
    }

    pub(super) const fn rev(&self) -> u64 {
        self.rev
    }

    pub(super) fn record(&mut self, rect: Option<SceneRect>) -> u64 {
        self.rev = self.rev.saturating_add(1);
        if self.entries.len() >= SCENE_DAMAGE_HISTORY_CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back((self.rev, rect));
        self.rev
    }

    pub(super) fn invalidate_full(&mut self) -> u64 {
        self.entries.clear();
        self.record(None)
    }

    /// Return the union of all deltas strictly after `after_rev`, or `None` if
    /// any intervening revision was a full invalidation or fell off the ring.
    ///
    /// Returns `Some(EMPTY_SCENE_RECT)` when `after_rev == self.rev`.
    pub(super) fn union_since(&self, after_rev: u64) -> Option<SceneRect> {
        if after_rev == self.rev {
            return Some(EMPTY_SCENE_RECT);
        }
        if after_rev == 0 || after_rev > self.rev {
            return None;
        }
        let earliest = self.entries.front()?.0;
        if after_rev.saturating_add(1) < earliest {
            return None;
        }
        let mut combined = EMPTY_SCENE_RECT;
        for &(rev, rect) in &self.entries {
            if rev > after_rev {
                combined = union_scene_rect(combined, rect?);
            }
        }
        Some(combined)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use nana_ui_core::{
        BackdropFilter, BoxShadowSpec, ColorFilter, CornerShape, EffectTokens, FocusRingMetrics,
        LayoutStyle, PaintColor, PaintMat4,
    };
    use nana_ui_runtime::scene_contract::{ExtractedMove, ExtractedNode};
    use nana_ui_runtime::{
        ComputedStyle, LayoutBox, LayoutFrame, NodeKind, NodeStyle, StableNodeId,
    };

    use super::*;
    use crate::UiScene;

    fn nid(value: u64) -> StableNodeId {
        StableNodeId::new(value).unwrap()
    }

    fn doc_node(id: u64, children: &[u64]) -> ExtractedNode {
        let mut n = quad_node(
            id,
            None,
            children,
            0.0,
            0.0,
            800.0,
            600.0,
            [0.1, 0.1, 0.1, 1.0],
        );
        n.kind = Arc::new(NodeKind::Document);
        n
    }

    #[allow(clippy::too_many_arguments)]
    fn quad_node(
        id: u64,
        parent: Option<u64>,
        children: &[u64],
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        bg: [f32; 4],
    ) -> ExtractedNode {
        let mut style = ComputedStyle::default();
        style.background = Some(bg);
        let layout = LayoutBox {
            x,
            y,
            width,
            height,
        };
        ExtractedNode {
            extracted_layout: None,
            custom_paint: None,
            chrome_radii: nana_ui_core::ChromeRadii::default(),
            id: nid(id),
            kind: Arc::new(NodeKind::Element { tag: "div".into() }),
            parent: parent.map(nid),
            visual_parent: None,
            overlay_visual_parent: None,
            children: Arc::new(children.iter().copied().map(nid).collect()),
            layout,
            local_layout: layout,
            layout_frame: LayoutFrame::Page,
            scroll_offset: nana_ui_runtime::ScrollOffset::default(),
            source_style: NodeStyle::default(),
            style: Arc::new(style),
            text: None,
            text_metrics: None,
            text_layout: None,
            text_preserve_lines: false,
            z_index: 0,
            focused: false,
            editable: false,
            text_spans: Vec::new(),
            widget_paint: None,
            custom_render: None,
            drop_hover: None,
            document_text_selection: Vec::new(),
            document_text_selection_color: [0.0; 4],
            compositor: Default::default(),
            rich_text: None,
            rich_editor: None,
            glyph_presentation: None,
        }
    }

    fn prime_visibility(scene: &UiScene) {
        let _ = scene
            .visible_operations(SceneRect {
                x: 0.0,
                y: 0.0,
                width: 800.0,
                height: 600.0,
            })
            .expect("visible operations");
    }

    fn contains_rect(outer: SceneRect, inner: SceneRect) -> bool {
        outer.x <= inner.x + 1e-3
            && outer.y <= inner.y + 1e-3
            && outer.x + outer.width >= inner.x + inner.width - 1e-3
            && outer.y + outer.height >= inner.y + inner.height - 1e-3
    }

    #[test]
    fn single_node_repaint_records_tight_world_damage() {
        let mut scene = UiScene::new();
        let stream = scene.scene_stream_id();
        scene.apply_delta(
            [
                doc_node(1, &[2, 3]),
                quad_node(
                    2,
                    Some(1),
                    &[],
                    20.0,
                    30.0,
                    60.0,
                    40.0,
                    [1.0, 0.0, 0.0, 1.0],
                ),
                quad_node(
                    3,
                    Some(1),
                    &[],
                    400.0,
                    300.0,
                    80.0,
                    50.0,
                    [0.0, 0.0, 1.0, 1.0],
                ),
            ],
            [],
        );
        prime_visibility(&scene);
        let rev1 = scene.damage_revision();
        assert_eq!(scene.scene_stream_id(), stream);
        assert_eq!(scene.damage_since(stream, rev1), Some(EMPTY_SCENE_RECT));

        // Idle delta does not bump damage revision.
        scene.apply_delta([], []);
        assert_eq!(scene.damage_revision(), rev1);

        // Repaint node 2 only.
        scene.apply_delta(
            [quad_node(
                2,
                Some(1),
                &[],
                20.0,
                30.0,
                60.0,
                40.0,
                [0.0, 1.0, 0.0, 1.0],
            )],
            [],
        );
        let rev2 = scene.damage_revision();
        assert!(rev2 > rev1);
        assert_eq!(scene.scene_stream_id(), stream);
        let dmg = scene
            .damage_since(stream, rev1)
            .expect("exact single-node repaint damage");
        // Quad outset is at least +2px AA margin.
        assert!(contains_rect(
            dmg,
            SceneRect {
                x: 18.0,
                y: 28.0,
                width: 64.0,
                height: 44.0,
            }
        ));
        assert!(dmg.x + dmg.width < 120.0 && dmg.y + dmg.height < 120.0);
    }

    #[test]
    fn move_unions_pre_and_post_bounds_for_delta_and_extracted_move() {
        let mut scene = UiScene::new();
        let stream = scene.scene_stream_id();
        scene.apply_delta(
            [
                doc_node(1, &[2]),
                quad_node(
                    2,
                    Some(1),
                    &[],
                    10.0,
                    20.0,
                    50.0,
                    30.0,
                    [1.0, 0.0, 0.0, 1.0],
                ),
            ],
            [],
        );
        prime_visibility(&scene);
        let rev1 = scene.damage_revision();

        // Move via apply_delta.
        scene.apply_delta(
            [quad_node(
                2,
                Some(1),
                &[],
                200.0,
                100.0,
                50.0,
                30.0,
                [1.0, 0.0, 0.0, 1.0],
            )],
            [],
        );
        let rev2 = scene.damage_revision();
        let dmg = scene.damage_since(stream, rev1).expect("move damage");
        assert!(contains_rect(
            dmg,
            SceneRect {
                x: 10.0,
                y: 20.0,
                width: 240.0,
                height: 110.0,
            }
        ));

        // Move via ExtractedMove (`apply_delta_with_moves`).
        let moved_box = LayoutBox {
            x: 320.0,
            y: 160.0,
            width: 50.0,
            height: 30.0,
        };
        scene.apply_delta_with_moves(
            [],
            [ExtractedMove {
                id: nid(2),
                layout: moved_box,
                local_layout: moved_box,
                layout_frame: LayoutFrame::Page,
                extracted_layout: None,
            }],
            [],
        );
        let dmg_move = scene
            .damage_since(stream, rev2)
            .expect("ExtractedMove pre+post union");
        assert!(contains_rect(
            dmg_move,
            SceneRect {
                x: 200.0,
                y: 100.0,
                width: 170.0,
                height: 90.0,
            }
        ));
    }

    #[test]
    fn shadow_and_outline_expansion_are_captured_in_damage() {
        let mut scene = UiScene::new();
        let stream = scene.scene_stream_id();
        let mut shadowed = quad_node(
            2,
            Some(1),
            &[],
            100.0,
            100.0,
            40.0,
            40.0,
            [0.5, 0.5, 0.5, 1.0],
        );
        let mut layout_style = LayoutStyle::default();
        layout_style.paint.box_shadows.push(BoxShadowSpec {
            offset_x: 4.0,
            offset_y: 6.0,
            blur_radius: 10.0,
            spread_radius: 2.0,
            color: PaintColor::srgb([0.0, 0.0, 0.0, 0.5]),
            inset: false,
        });
        shadowed.source_style.layout = Arc::new(layout_style);
        scene.apply_delta([doc_node(1, &[2]), shadowed.clone()], []);
        prime_visibility(&scene);
        let rev1 = scene.damage_revision();

        // Update color while keeping shadow.
        Arc::make_mut(&mut shadowed.style).background = Some([0.8, 0.2, 0.2, 1.0]);
        scene.apply_delta([shadowed], []);
        let dmg = scene
            .damage_since(stream, rev1)
            .expect("shadowed damage rect");
        // Shadow outset = max(|4|, |6|) + 10*3 + 2 = 38px on each side.
        assert!(dmg.x <= 62.5, "left must include shadow outset: {dmg:?}");
        assert!(dmg.y <= 62.5, "top must include shadow outset: {dmg:?}");
        assert!(
            dmg.x + dmg.width >= 177.5,
            "right must include shadow outset: {dmg:?}"
        );
        assert!(
            dmg.y + dmg.height >= 177.5,
            "bottom must include shadow outset: {dmg:?}"
        );
    }

    #[test]
    fn removal_retains_old_rect_damage() {
        let mut scene = UiScene::new();
        let stream = scene.scene_stream_id();
        scene.apply_delta(
            [
                doc_node(1, &[2, 3]),
                quad_node(
                    2,
                    Some(1),
                    &[],
                    50.0,
                    60.0,
                    70.0,
                    40.0,
                    [1.0, 0.0, 0.0, 1.0],
                ),
                quad_node(
                    3,
                    Some(1),
                    &[],
                    400.0,
                    300.0,
                    80.0,
                    50.0,
                    [0.0, 0.0, 1.0, 1.0],
                ),
            ],
            [],
        );
        prime_visibility(&scene);
        let rev1 = scene.damage_revision();

        // Remove node 2 and update Document's children list.
        scene.apply_delta([doc_node(1, &[3])], [nid(2)]);
        let dmg = scene
            .damage_since(stream, rev1)
            .expect("removal should keep old rect");
        assert!(contains_rect(
            dmg,
            SceneRect {
                x: 50.0,
                y: 60.0,
                width: 70.0,
                height: 40.0,
            }
        ));
        assert!(dmg.x + dmg.width < 160.0 && dmg.y + dmg.height < 140.0);
    }

    #[test]
    fn conservative_none_fallbacks_on_missing_vis_theme_root_projective_group_and_filter() {
        // 1. Missing prior visibility index.
        let mut scene = UiScene::new();
        let stream = scene.scene_stream_id();
        scene.apply_delta(
            [
                doc_node(1, &[2]),
                quad_node(
                    2,
                    Some(1),
                    &[],
                    10.0,
                    10.0,
                    40.0,
                    40.0,
                    [1.0, 0.0, 0.0, 1.0],
                ),
            ],
            [],
        );
        let rev0 = scene.damage_revision();
        scene.apply_delta(
            [quad_node(
                2,
                Some(1),
                &[],
                10.0,
                10.0,
                40.0,
                40.0,
                [0.0, 1.0, 0.0, 1.0],
            )],
            [],
        );
        assert_eq!(scene.damage_since(stream, rev0), None);

        // 2. Theme changes invalidate full.
        prime_visibility(&scene);
        let r = scene.damage_revision();
        scene.set_corner_shape(CornerShape::SQUIRCLE);
        assert_eq!(scene.damage_since(stream, r), None);

        let r = scene.damage_revision();
        scene.set_focus_ring(FocusRingMetrics {
            width: 3.0,
            ..scene.focus_ring()
        });
        assert_eq!(scene.damage_since(stream, r), None);

        let r = scene.damage_revision();
        scene.set_effects(EffectTokens::LIGHT);
        assert_eq!(scene.damage_since(stream, r), None);

        // 3. Document root style change invalidates full.
        prime_visibility(&scene);
        let r = scene.damage_revision();
        let mut root = doc_node(1, &[2]);
        Arc::make_mut(&mut root.style).background = Some([0.2, 0.2, 0.2, 1.0]);
        scene.apply_delta([root], []);
        assert_eq!(scene.damage_since(stream, r), None);

        // 4. Backdrop filter lacks exact bounds -> None.
        let mut filtered = quad_node(
            2,
            Some(1),
            &[],
            10.0,
            10.0,
            40.0,
            40.0,
            [0.5, 0.5, 0.5, 0.5],
        );
        let mut ls = LayoutStyle::default();
        ls.paint.backdrop_filter = Some(BackdropFilter {
            blur_radius: 8.0,
            saturate: 1.0,
        });
        filtered.source_style.layout = Arc::new(ls);
        scene.apply_delta([filtered.clone()], []);
        prime_visibility(&scene);
        let r = scene.damage_revision();
        Arc::make_mut(&mut filtered.style).background = Some([0.4, 0.4, 0.4, 0.5]);
        scene.apply_delta([filtered], []);
        assert_eq!(scene.damage_since(stream, r), None);

        // 5. Non-edge-fade opacity/filter group -> None.
        let mut grouped = quad_node(
            2,
            Some(1),
            &[],
            10.0,
            10.0,
            40.0,
            40.0,
            [0.5, 0.5, 0.5, 1.0],
        );
        let mut ls = LayoutStyle::default();
        ls.paint.filter = Some(ColorFilter {
            blur_radius: 4.0,
            ..ColorFilter::default()
        });
        grouped.source_style.layout = Arc::new(ls);
        scene.apply_delta([grouped.clone()], []);
        prime_visibility(&scene);
        let r = scene.damage_revision();
        Arc::make_mut(&mut grouped.style).background = Some([0.2, 0.5, 0.5, 1.0]);
        scene.apply_delta([grouped], []);
        assert_eq!(scene.damage_since(stream, r), None);

        // 6. Projective transform -> None.
        let mut proj = quad_node(
            2,
            Some(1),
            &[],
            10.0,
            10.0,
            40.0,
            40.0,
            [0.5, 0.5, 0.5, 1.0],
        );
        let mut ls = LayoutStyle::default();
        // Column-major 4x4 with perspective term m[3] != 0.
        let mut mat = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        mat[3] = 0.002;
        ls.transforms.transform_3d = Some(PaintMat4 { m: mat });
        proj.source_style.layout = Arc::new(ls);
        scene.apply_delta([proj.clone()], []);
        prime_visibility(&scene);
        let r = scene.damage_revision();
        Arc::make_mut(&mut proj.style).background = Some([0.7, 0.5, 0.5, 1.0]);
        scene.apply_delta([proj], []);
        assert_eq!(scene.damage_since(stream, r), None);
    }

    #[test]
    fn history_overflow_and_clone_stream_isolation() {
        let mut scene = UiScene::new();
        let stream = scene.scene_stream_id();
        scene.apply_delta(
            [
                doc_node(1, &[2]),
                quad_node(
                    2,
                    Some(1),
                    &[],
                    10.0,
                    10.0,
                    20.0,
                    20.0,
                    [1.0, 0.0, 0.0, 1.0],
                ),
            ],
            [],
        );
        prime_visibility(&scene);
        let base = scene.damage_revision();

        // Push 32 incremental updates: base is still within ring capacity.
        for i in 1..=SCENE_DAMAGE_HISTORY_CAPACITY {
            let c = (i as f32) / 40.0;
            scene.apply_delta(
                [quad_node(
                    2,
                    Some(1),
                    &[],
                    10.0 + i as f32,
                    10.0,
                    20.0,
                    20.0,
                    [c, 0.2, 0.3, 1.0],
                )],
                [],
            );
        }
        let rev_after_32 = scene.damage_revision();
        assert_eq!(rev_after_32, base + SCENE_DAMAGE_HISTORY_CAPACITY as u64);
        assert!(
            scene.damage_since(stream, base).is_some(),
            "exactly 32 deltas stay in ring"
        );

        // One more update pushes base + 1 off the ring.
        scene.apply_delta(
            [quad_node(
                2,
                Some(1),
                &[],
                50.0,
                10.0,
                20.0,
                20.0,
                [0.9, 0.2, 0.3, 1.0],
            )],
            [],
        );
        assert_eq!(scene.damage_since(stream, base), None);
        assert!(scene.damage_since(stream, base + 1).is_some());

        // Clone gets a fresh isolated stream id and empty history.
        let cloned = scene.clone();
        assert_ne!(cloned.scene_stream_id(), stream);
        assert_eq!(cloned.damage_revision(), 0);
        assert_eq!(cloned.damage_since(stream, rev_after_32), None);
        assert_eq!(
            cloned.damage_since(cloned.scene_stream_id(), 0),
            Some(EMPTY_SCENE_RECT)
        );
    }

    #[test]
    fn sticky_geometry_change_invalidates_damage_history() {
        use nana_ui_core::{OverflowSpec, PositionSpec};
        use nana_ui_runtime::StickyBoxes;
        use nana_ui_runtime::scene_contract::ExtractedLayout;

        let mut scene = UiScene::new();
        let stream = scene.scene_stream_id();

        let make_scroll_container = |content_height: f32| {
            let mut container = quad_node(
                2,
                Some(1),
                &[3],
                0.0,
                0.0,
                200.0,
                100.0,
                [0.1, 0.1, 0.1, 1.0],
            );
            let mut ls = (*container.source_style.layout).clone();
            ls.overflow_y = OverflowSpec::Auto;
            container.source_style.layout = Arc::new(ls);
            let content_box = LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: content_height,
            };
            container.extracted_layout = Some(ExtractedLayout {
                generation: 1,
                clip_parent: None,
                scroll_metrics: None,
                atomic_inline: false,
                sticky_boxes: StickyBoxes {
                    padding_box: LayoutBox {
                        x: 0.0,
                        y: 0.0,
                        width: 200.0,
                        height: 100.0,
                    },
                    content_box,
                    scroll_extent: content_box,
                },
            });
            container
        };
        let mut sticky_child = quad_node(
            3,
            Some(2),
            &[],
            10.0,
            10.0,
            100.0,
            24.0,
            [0.8, 0.3, 0.2, 1.0],
        );
        let mut child_ls = (*sticky_child.source_style.layout).clone();
        child_ls.position = PositionSpec::Sticky;
        sticky_child.source_style.layout = Arc::new(child_ls);

        scene.apply_delta(
            [
                doc_node(1, &[2]),
                make_scroll_container(300.0),
                sticky_child,
            ],
            [],
        );
        prime_visibility(&scene);
        let rev_before = scene.damage_revision();

        // Changing `sticky_boxes` on the scroll container without changing its
        // outer `layout` box must conservatively invalidate exact damage (`None`).
        scene.apply_delta([make_scroll_container(450.0)], []);
        assert_eq!(
            scene.damage_since(stream, rev_before),
            None,
            "sticky_geometry_changed must fail closed to full-frame damage"
        );
    }
}
