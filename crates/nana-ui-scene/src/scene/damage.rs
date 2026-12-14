//! World-space scene damage helpers and tests.
//!
//! Each in-place mutation (`apply_delta_with_moves`, compositor/presentation
//! updates, or theme-wide setters) records into `UiScene::damage_history`
//! ([`nana_ui_core::DamageHistory<SceneRect>`]).

use super::geometry::SceneRect;

#[cfg(test)]
pub(super) const SCENE_DAMAGE_HISTORY_CAPACITY: usize = nana_ui_core::DAMAGE_HISTORY_CAPACITY;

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
        let style = ComputedStyle {
            background: Some(bg),
            ..Default::default()
        };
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

    /// Instance, damage revision and presentation epoch.
    fn counters(scene: &UiScene) -> (u64, u64, u64) {
        (
            scene.instance_id(),
            scene.damage_revision(),
            scene.presentation_revision(),
        )
    }

    /// A content change is a new instance and damage that describes it, in
    /// one step, and is not a presentation change.
    #[track_caller]
    fn assert_content_changed(scene: &UiScene, before: (u64, u64, u64), what: &str) {
        assert_ne!(scene.instance_id(), before.0, "{what}: a new instance");
        assert!(
            scene.damage_revision() > before.1,
            "{what}: a new instance without damage"
        );
        assert_ne!(
            scene.damage_since(scene.scene_stream_id(), before.1),
            Some(EMPTY_SCENE_RECT),
            "{what}: the damage since must cover the change"
        );
        assert_eq!(
            scene.presentation_revision(),
            before.2,
            "{what}: content, not presentation"
        );
    }

    /// A change no rect describes: whatever was kept from before is
    /// repainted whole.
    #[track_caller]
    fn assert_everything_changed(scene: &UiScene, before: (u64, u64, u64), what: &str) {
        assert_content_changed(scene, before, what);
        assert_eq!(
            scene.damage_since(scene.scene_stream_id(), before.1),
            None,
            "{what}: no rect bounds it"
        );
    }

    #[test]
    fn every_content_entry_point_moves_instance_and_damage_together_or_neither() {
        let child = |x: f32, bg: [f32; 4]| quad_node(2, Some(1), &[], x, 30.0, 60.0, 40.0, bg);
        let mut scene = UiScene::new();

        let before = counters(&scene);
        scene.apply_delta([doc_node(1, &[2]), child(20.0, [1.0, 0.0, 0.0, 1.0])], []);
        assert_everything_changed(&scene, before, "insert");

        let before = counters(&scene);
        scene.apply_delta([], []);
        assert_eq!(counters(&scene), before, "an idle delta");
        scene.apply_delta([], [nid(77)]);
        assert_eq!(
            counters(&scene),
            before,
            "removing a node the scene never held"
        );

        // With a culling index to bound it, a repaint in place is a rect.
        prime_visibility(&scene);
        let before = counters(&scene);
        scene.apply_delta([child(20.0, [0.0, 1.0, 0.0, 1.0])], []);
        assert_content_changed(&scene, before, "bounded repaint");
        assert!(
            scene
                .damage_since(scene.scene_stream_id(), before.1)
                .is_some()
        );

        let moved_box = LayoutBox {
            x: 200.0,
            y: 30.0,
            width: 60.0,
            height: 40.0,
        };
        let moved = || ExtractedMove {
            id: nid(2),
            layout: moved_box,
            local_layout: moved_box,
            layout_frame: LayoutFrame::Page,
            extracted_layout: None,
        };
        let before = counters(&scene);
        scene.apply_delta_with_moves([], [moved()], []);
        assert_content_changed(&scene, before, "layout move");
        let before = counters(&scene);
        scene.apply_delta_with_moves([], [moved()], []);
        assert_eq!(counters(&scene), before, "a move to where the node stands");

        let before = counters(&scene);
        scene.set_corner_shape(CornerShape::SQUIRCLE);
        assert_everything_changed(&scene, before, "corner shape");
        let before = counters(&scene);
        scene.set_corner_shape(CornerShape::SQUIRCLE);
        assert_eq!(counters(&scene), before, "the corner shape it has");

        let ring = FocusRingMetrics {
            width: 3.0,
            ..scene.focus_ring()
        };
        let before = counters(&scene);
        scene.set_focus_ring(ring);
        assert_everything_changed(&scene, before, "focus ring");
        let before = counters(&scene);
        scene.set_focus_ring(ring);
        assert_eq!(counters(&scene), before, "the focus ring it has");

        let before = counters(&scene);
        scene.set_effects(EffectTokens::LIGHT);
        assert_everything_changed(&scene, before, "effect tokens");
        let before = counters(&scene);
        scene.set_effects(EffectTokens::LIGHT);
        assert_eq!(counters(&scene), before, "the effect tokens it has");

        let (primitive, kind) = scene
            .primitives()
            .find(|primitive| primitive.node == nid(2))
            .map(|primitive| (primitive.id, primitive.kind.clone()))
            .expect("the child paints a quad");
        let before = counters(&scene);
        assert!(scene.replace_primitive_kind(primitive, kind.clone()));
        assert_everything_changed(&scene, before, "primitive rewrite");
        let before = counters(&scene);
        let missing = crate::PrimitiveId {
            node: nid(77),
            ..primitive
        };
        assert!(!scene.replace_primitive_kind(missing, kind));
        assert_eq!(counters(&scene), before, "rewriting a primitive it lacks");

        let before = counters(&scene);
        scene.apply_delta([doc_node(1, &[])], [nid(2)]);
        assert_everything_changed(&scene, before, "removal");
    }

    fn test_text_engine() -> nana_text::NativeTextEngine {
        let mut policy = nana_text::font::FallbackPolicy::empty();
        policy.set_generic(nana_text::font::GenericFamily::SansSerif, ["Noto Sans SC"]);
        let mut fonts = nana_text::font::FontSystem::with_policy(policy);
        fonts
            .register_bytes(
                Arc::new(nana_ui_core::fonts::UI_FONT_REGULAR),
                &nana_text::font::FaceDescriptor::default(),
            )
            .expect("bundled font registers");
        nana_text::NativeTextEngine::new(fonts)
    }

    #[allow(clippy::too_many_arguments)]
    fn text_node_with_layout(
        engine: &mut nana_text::NativeTextEngine,
        id: u64,
        parent: Option<u64>,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        content: &str,
        with_layout: bool,
    ) -> ExtractedNode {
        use nana_text::TextEngine as _;
        let mut node = quad_node(id, parent, &[], x, y, width, height, [0.0, 0.0, 0.0, 0.0]);
        node.kind = Arc::new(NodeKind::Text);
        let style = Arc::make_mut(&mut node.style);
        style.background = None;
        style.color = Some([1.0, 1.0, 1.0, 1.0]);
        style.font_size = 16.0;
        node.text = Some(nana_ui_runtime::TextContent::new(content));
        if with_layout {
            let mut counters = nana_text::TextWorkCounters::default();
            let layout = engine.layout(
                nana_text::TextKind::Label,
                &nana_text::TextSource::new(content),
                &nana_text::TextStyle {
                    font_size_px: 16.0,
                    ..nana_text::TextStyle::default()
                },
                &nana_text::TextConstraints {
                    max_width_px: Some(width),
                    ..nana_text::TextConstraints::default()
                },
                &mut counters,
            );
            node.text_layout = Some(nana_ui_runtime::RetainedTextLayout {
                id: layout.id,
                layout,
            });
        }
        node
    }

    #[test]
    fn unclipped_text_with_retained_layout_records_tight_damage_including_shadow_and_decor() {
        use nana_ui_core::{TextDecorationLine, TextShadowSpec, TextStyleExt};

        let mut engine = test_text_engine();
        let mut scene = UiScene::new();
        let stream = scene.scene_stream_id();

        let mut label = text_node_with_layout(
            &mut engine,
            2,
            Some(1),
            40.0,
            50.0,
            600.0,
            24.0,
            "Hello",
            true,
        );
        let mut ls = (*label.source_style.layout).clone();
        ls.paint.text_shadows.push(TextShadowSpec {
            offset_x: 6.0,
            offset_y: 8.0,
            blur_radius: 4.0,
            color: PaintColor::srgb([0.0, 0.0, 0.0, 0.75]),
        });
        ls.text_ext = nana_ui_core::shared::Shared::new(TextStyleExt {
            text_decoration: Some(TextDecorationLine {
                underline: true,
                line_through: false,
                overline: false,
            }),
            ..TextStyleExt::default()
        });
        label.source_style.layout = Arc::new(ls.clone());

        scene.apply_delta([doc_node(1, &[2]), label], []);
        prime_visibility(&scene);
        let rev1 = scene.damage_revision();

        let mut edited = text_node_with_layout(
            &mut engine,
            2,
            Some(1),
            40.0,
            50.0,
            600.0,
            24.0,
            "World!",
            true,
        );
        edited.source_style.layout = Arc::new(ls);
        scene.apply_delta([edited], []);

        let dmg = scene
            .damage_since(stream, rev1)
            .expect("unclipped text with RetainedTextLayout should produce exact damage");
        // Damage must stay tight around the short text (not full 800x600 or even full 600px box).
        assert!(dmg.x <= 40.0 && dmg.y <= 50.0, "dmg={dmg:?}");
        assert!(
            dmg.width < 160.0 && dmg.height < 80.0,
            "expected tight incremental text damage, got {dmg:?}"
        );
        // Must include positive shadow offset + blur outset on right/bottom (6 + 4*1.5 + 2 = 14px).
        let text_right_min = 40.0 + 40.0 + 14.0;
        let text_bottom_min = 50.0 + 20.0 + 14.0;
        assert!(
            dmg.x + dmg.width >= text_right_min,
            "right must include text-shadow outset: {dmg:?}"
        );
        assert!(
            dmg.y + dmg.height >= text_bottom_min,
            "bottom must include text-shadow + underline outset: {dmg:?}"
        );
    }

    #[test]
    fn text_without_retained_layout_fails_closed_unless_self_clipped() {
        use nana_ui_core::OverflowSpec;

        let mut engine = test_text_engine();
        let mut scene = UiScene::new();
        let stream = scene.scene_stream_id();

        let unclipped =
            text_node_with_layout(&mut engine, 2, Some(1), 20.0, 20.0, 120.0, 24.0, "A", false);
        scene.apply_delta([doc_node(1, &[2]), unclipped], []);
        prime_visibility(&scene);
        let rev1 = scene.damage_revision();

        let unclipped2 =
            text_node_with_layout(&mut engine, 2, Some(1), 20.0, 20.0, 120.0, 24.0, "B", false);
        scene.apply_delta([unclipped2], []);
        assert_eq!(
            scene.damage_since(stream, rev1),
            None,
            "unclipped Text without RetainedTextLayout must fail closed"
        );

        // With an explicit self clip, missing RetainedTextLayout still produces bounded clip damage.
        let mut clipped =
            text_node_with_layout(&mut engine, 2, Some(1), 20.0, 20.0, 120.0, 24.0, "A", false);
        let mut ls = (*clipped.source_style.layout).clone();
        ls.overflow_x = OverflowSpec::Hidden;
        ls.overflow_y = OverflowSpec::Hidden;
        clipped.source_style.layout = Arc::new(ls.clone());
        scene.apply_delta([clipped], []);
        prime_visibility(&scene);
        let rev2 = scene.damage_revision();

        let mut clipped2 =
            text_node_with_layout(&mut engine, 2, Some(1), 20.0, 20.0, 120.0, 24.0, "B", false);
        clipped2.source_style.layout = Arc::new(ls);
        scene.apply_delta([clipped2], []);
        let dmg = scene
            .damage_since(stream, rev2)
            .expect("self-clipped Text without layout should bound by self clip");
        assert!(contains_rect(
            dmg,
            SceneRect {
                x: 20.0,
                y: 20.0,
                width: 120.0,
                height: 24.0,
            }
        ));
        assert!(dmg.width < 150.0 && dmg.height < 40.0);
    }

    #[test]
    fn spinner_records_placed_box_damage() {
        use nana_ui_runtime::scene_contract::{
            WidgetGlyph, WidgetIcon, WidgetPaintOp, WidgetPaintOutput,
        };

        let make_spinner = |phase: u8| {
            let mut n = quad_node(2, Some(1), &[], 120.0, 80.0, 24.0, 24.0, [0.0; 4]);
            Arc::make_mut(&mut n.style).background = None;
            let mut paint = WidgetPaintOutput::with_node_text();
            paint.push(
                3,
                WidgetPaintOp::Icon(WidgetIcon {
                    bounds: LayoutBox {
                        x: 0.0,
                        y: 0.0,
                        width: 24.0,
                        height: 24.0,
                    },
                    glyph: WidgetGlyph::Spinner { phase },
                    color: Some([0.9, 0.9, 0.9, 1.0].into()),
                    align_to_adjacent_text: false,
                }),
            );
            n.widget_paint = Some(Arc::new(paint));
            n
        };

        let mut scene = UiScene::new();
        let stream = scene.scene_stream_id();
        scene.apply_delta([doc_node(1, &[2]), make_spinner(0)], []);
        prime_visibility(&scene);
        let rev1 = scene.damage_revision();

        scene.apply_delta([make_spinner(3)], []);
        let dmg = scene
            .damage_since(stream, rev1)
            .expect("spinner phase update must yield placed-box damage");
        assert!(contains_rect(
            dmg,
            SceneRect {
                x: 120.0,
                y: 80.0,
                width: 24.0,
                height: 24.0,
            }
        ));
        assert!(dmg.width < 30.0 && dmg.height < 30.0);
    }

    #[test]
    fn opaque_solid_cover_color_respects_surface_fields() {
        use crate::{QuadSurfacePaint, ScenePrimitiveKind};
        let bg = PaintColor::srgb([0.2, 0.4, 0.6, 1.0]);
        let kind = ScenePrimitiveKind::Quad {
            background: Some(bg),
            border_color: None,
            border_width: 0.0,
            corner_radius: [0.0; 4],
            shadow: None,
            surface: Box::new(QuadSurfacePaint::default()),
        };
        assert_eq!(kind.opaque_solid_cover_color(1.0), Some(bg));
        assert_eq!(kind.opaque_solid_cover_color(0.9), None);

        let mut with_outline = kind.clone();
        if let ScenePrimitiveKind::Quad { surface, .. } = &mut with_outline {
            surface.outline_width = 1.0;
        }
        assert_eq!(with_outline.opaque_solid_cover_color(1.0), None);
    }

    #[test]
    fn a_node_that_starts_cutting_its_children_damages_what_it_holds() {
        use nana_ui_runtime::scene_contract::{WidgetModalFrame, WidgetPaintOutput};
        // The two records differ in nothing but the frame: with it the node
        // cuts each child to its surface. The child is away from the node's
        // box and is not extracted again. The node is a stacking context
        // either way, so that the frame does not also change the order of
        // what it holds.
        let host = |frame: bool| {
            let mut host = quad_node(
                2,
                Some(1),
                &[3],
                20.0,
                30.0,
                60.0,
                40.0,
                [1.0, 0.0, 0.0, 1.0],
            );
            let surface = LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 60.0,
                height: 40.0,
            };
            let layout = Arc::make_mut(&mut host.source_style.layout);
            layout.position = nana_ui_core::PositionSpec::Relative;
            layout.z_index = Some(0);
            host.widget_paint = Some(Arc::new(WidgetPaintOutput {
                modal_frame: frame.then_some(WidgetModalFrame {
                    surface,
                    body: surface,
                    body_root: None,
                    scrim_slot: None,
                }),
                ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
            }));
            host
        };
        let held = SceneRect {
            x: 400.0,
            y: 300.0,
            width: 80.0,
            height: 50.0,
        };
        let mut scene = UiScene::new();
        let stream = scene.scene_stream_id();
        scene.apply_delta(
            [
                doc_node(1, &[2]),
                host(false),
                quad_node(
                    3,
                    Some(2),
                    &[],
                    held.x,
                    held.y,
                    held.width,
                    held.height,
                    [0.0, 0.0, 1.0, 1.0],
                ),
            ],
            [],
        );
        prime_visibility(&scene);
        let before = scene.damage_revision();
        scene.apply_delta([host(true)], []);
        assert!(scene.damage_revision() > before);
        // Everything, or a rectangle that takes in what the node holds.
        if let Some(damage) = scene.damage_since(stream, before) {
            assert!(
                contains_rect(damage, held),
                "{damage:?} leaves out the child at {held:?}"
            );
        }
    }
}
