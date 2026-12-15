use super::*;
use crate::UiScene;
use nana_ui_core::motion::{
    AnimationPlayback, Easing, MotionCurve, MotionTiming, MotionTo, MotionTrack, MotionValue,
};
use nana_ui_core::{LayoutStyle, PaintTransform};
use nana_ui_runtime::{ComputedStyle, LayoutBox, NodeKind, NodeStyle};
use std::sync::Arc;

fn id(value: u64) -> StableNodeId {
    StableNodeId::new(value).unwrap()
}

fn node(value: u64, parent: Option<u64>, children: &[u64]) -> ExtractedNode {
    ExtractedNode {
        extracted_layout: None,
        custom_paint: None,
        chrome_radii: nana_ui_core::ChromeRadii::default(),
        id: id(value),
        kind: Arc::new(NodeKind::Element { tag: "div".into() }),
        parent: parent.map(id),
        visual_parent: None,
        overlay_visual_parent: None,
        children: Arc::new(children.iter().copied().map(id).collect()),
        layout: LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 80.0,
        },
        local_layout: Default::default(),
        layout_frame: nana_ui_runtime::LayoutFrame::Page,
        scroll_offset: nana_ui_runtime::ScrollOffset::default(),
        source_style: NodeStyle::default(),
        style: Arc::new(ComputedStyle {
            background: Some([0.2, 0.3, 0.4, 1.0]),
            ..ComputedStyle::default()
        }),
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

fn opacity_track(
    track: u64,
    target: u64,
    start_ms: u64,
    duration_ms: u64,
    from: f32,
    to: f32,
) -> MotionTrack {
    MotionTrack::transition(
        MotionTrackId::new(track).unwrap(),
        MotionTargetId::new(target).unwrap(),
        AnimatableProperty::Opacity,
        MotionValue::Scalar(from),
        MotionValue::Scalar(to),
        MotionTiming::new(
            Duration::from_millis(start_ms),
            Duration::from_millis(duration_ms),
            Duration::from_millis(16),
        ),
        MotionCurve::Easing(Easing::Linear),
        AnimationPlayback::default(),
    )
}

fn transform_track(
    track: u64,
    target: u64,
    start_ms: u64,
    duration_ms: u64,
    from: PaintTransform,
    to: PaintTransform,
) -> MotionTrack {
    MotionTrack::transition(
        MotionTrackId::new(track).unwrap(),
        MotionTargetId::new(target).unwrap(),
        AnimatableProperty::Transform,
        MotionValue::Transform(from),
        MotionValue::Transform(to),
        MotionTiming::new(
            Duration::from_millis(start_ms),
            Duration::from_millis(duration_ms),
            Duration::from_millis(16),
        ),
        MotionCurve::Easing(Easing::Linear),
        AnimationPlayback::default(),
    )
}

fn width_track(track: u64, target: u64) -> MotionTrack {
    MotionTrack::transition(
        MotionTrackId::new(track).unwrap(),
        MotionTargetId::new(target).unwrap(),
        AnimatableProperty::Width,
        MotionValue::Scalar(10.0),
        MotionValue::Scalar(40.0),
        MotionTiming::new(
            Duration::ZERO,
            Duration::from_millis(100),
            Duration::from_millis(16),
        ),
        MotionCurve::Easing(Easing::Linear),
        AnimationPlayback::default(),
    )
}

#[test]
fn presentation_applies_before_promotion_and_survives_the_handoff() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[])], []);
    let mut store = PresentationStore::new();
    store.insert(
        opacity_track(1, 1, 0, 100, 0.0, 1.0),
        MotionValue::Scalar(1.0),
    );
    store.insert(
        transform_track(
            2,
            1,
            0,
            100,
            PaintTransform {
                e: 20.0,
                ..Default::default()
            },
            PaintTransform::default(),
        ),
        MotionValue::Transform(PaintTransform::default()),
    );
    let primitive_count = scene.primitive_count();
    for ms in [0, 8, 16] {
        let previous_epoch = scene.presentation_revision();
        scene.apply_presentation(&store, Duration::from_millis(ms), None);
        assert_eq!(scene.compositor_layer_count(), usize::from(ms >= 16));
        assert!((scene.compositor_paint_opacity(id(1), 1.0) - ms as f32 / 100.0).abs() < 1e-5);
        assert!(
            (scene.composed_layer_transform(id(1)).0[4] - 20.0 * (1.0 - ms as f32 / 100.0)).abs()
                < 1e-5
        );
        assert!(scene.presentation_revision() > previous_epoch);
        assert_eq!(scene.primitive_count(), primitive_count);
        assert_eq!(scene.nodes[&id(1)].source_style.layout.opacity, None);
    }
}

#[test]
fn subtree_opacity_isolates_before_promotion_without_rebuilding_each_sample() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[2]), node(2, Some(1), &[])], []);
    let mut store = PresentationStore::new();
    let mut track = opacity_track(1, 1, 0, 100, 0.0, 1.0);
    track.playback.fill_mode = nana_ui_core::motion::AnimationFillMode::Forwards;
    store.insert(track, MotionValue::Scalar(1.0));
    scene.apply_presentation(&store, Duration::ZERO, None);
    let revisions: Vec<_> = scene
        .primitives()
        .map(|p| (p.id, scene.draw_primitive(p.id).unwrap().revision))
        .collect();
    assert_eq!(scene.compositor_layer_count(), 0);
    for ms in [0, 8, 16, 25, 50, 75, 100, 125] {
        scene.apply_presentation(&store, Duration::from_millis(ms), None);
        let groups = scene.opacity_groups(id(2));
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].node, id(1));
        assert!((groups[0].opacity - (ms as f32 / 100.0).min(1.0)).abs() < 1e-5);
        assert_eq!(
            scene.compositor_paint_opacity(id(2), 1.0),
            1.0,
            "group alpha must not reach primitives"
        );
        assert_eq!(
            revisions,
            scene
                .primitives()
                .map(|p| (p.id, scene.draw_primitive(p.id).unwrap().revision))
                .collect::<Vec<_>>()
        );
        assert_eq!(scene.nodes[&id(1)].source_style.layout.opacity, None);
    }
    scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(130), None);
    assert!(scene.opacity_groups(id(2)).is_empty());
    assert_eq!(scene.compositor_paint_opacity(id(2), 1.0), 1.0);
}

#[test]
fn cancelling_a_pending_subtree_fade_removes_its_isolation() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[2]), node(2, Some(1), &[])], []);
    let mut store = PresentationStore::new();
    store.insert(
        opacity_track(1, 1, 0, 100, 0.0, 1.0),
        MotionValue::Scalar(1.0),
    );
    scene.apply_presentation(&store, Duration::from_millis(8), None);
    assert_eq!(scene.compositor_layer_count(), 0);
    assert!((scene.opacity_groups(id(2))[0].opacity - 0.08).abs() < 1e-5);
    scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(9), None);
    assert!(scene.opacity_groups(id(2)).is_empty());
    assert_eq!(scene.compositor_paint_opacity(id(2), 1.0), 1.0);
    assert!(!scene.compositor_needs_tick());
}

#[test]
fn pending_parent_and_child_opacity_compose_and_clear_without_a_layer() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[2]), node(2, Some(1), &[])], []);
    let mut store = PresentationStore::new();
    store.insert(
        opacity_track(1, 1, 0, 100, 0.2, 0.8),
        MotionValue::Scalar(1.0),
    );
    store.insert(
        opacity_track(2, 2, 0, 100, 0.0, 1.0),
        MotionValue::Scalar(1.0),
    );
    for ms in [0, 8] {
        scene.apply_presentation(&store, Duration::from_millis(ms), None);
        let progress = ms as f32 / 100.0;
        let expected = (0.2 + 0.6 * progress) * progress;
        let groups = scene.opacity_groups(id(2));
        assert_eq!(groups.len(), 1);
        assert!(
            (scene.compositor_paint_opacity(id(2), 1.0) * groups[0].opacity - expected).abs()
                < 1e-5
        );
        assert!((scene.composed_layer_opacity(id(2)) - expected).abs() < 1e-5);
        assert_eq!(scene.compositor_layer_count(), 0);
    }
    let epoch = scene.presentation_revision();
    scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(9), None);
    assert_eq!(scene.compositor_paint_opacity(id(2), 1.0), 1.0);
    assert_eq!(scene.compositor_layer_count(), 0);
    assert!(!scene.compositor_needs_tick());
    assert!(scene.presentation_revision() > epoch);
}

#[test]
fn pending_transform_updates_visibility_and_is_forgotten_on_removal() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[])], []);
    let viewport = crate::SceneRect {
        x: 0.0,
        y: 0.0,
        width: 150.0,
        height: 100.0,
    };
    assert!(!scene.visible_operations(viewport).unwrap().is_empty());
    let mut store = PresentationStore::new();
    store.insert(
        transform_track(
            1,
            1,
            0,
            100,
            PaintTransform {
                e: 200.0,
                ..Default::default()
            },
            PaintTransform::default(),
        ),
        MotionValue::Transform(PaintTransform::default()),
    );
    scene.apply_presentation(&store, Duration::ZERO, None);
    assert!(scene.visible_operations(viewport).unwrap().is_empty());
    assert_eq!(scene.compositor_layer_count(), 0);
    scene.apply_delta([], [id(1)]);
    scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(8), None);
    assert!(!scene.compositor_needs_tick());
}

/// A painter keys a frame by the scene's instance and its presentation
/// epoch, and plans a frame with motion in it differently from one at
/// rest. Removing the last moving box leaves the scene saying motion is
/// live until the next presentation, which has no box left to look at:
/// that presentation is still a new frame, or the painter keeps the plan
/// it made for a scene in motion.
#[test]
fn the_presentation_after_the_last_moving_box_is_removed_is_a_new_frame() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[])], []);
    let mut store = PresentationStore::new();
    store.insert(
        transform_track(
            1,
            1,
            0,
            100,
            PaintTransform {
                e: 200.0,
                ..Default::default()
            },
            PaintTransform::default(),
        ),
        MotionValue::Transform(PaintTransform::default()),
    );
    scene.apply_presentation(&store, Duration::ZERO, None);
    assert!(scene.compositor_gpu_motion_active());

    scene.apply_delta([], [id(1)]);
    assert!(
        scene.compositor_gpu_motion_active(),
        "a delta samples no motion: the scene still says what the last presentation saw"
    );
    let painted = (scene.instance_id(), scene.presentation_revision());
    scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(8), None);
    assert!(!scene.compositor_gpu_motion_active());
    assert_ne!(
        (scene.instance_id(), scene.presentation_revision()),
        painted,
        "a frame painted before this presentation was planned for a scene in motion"
    );

    // At rest, a presentation with nothing to look at is the same frame.
    let painted = (scene.instance_id(), scene.presentation_revision());
    scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(16), None);
    assert_eq!(
        (scene.instance_id(), scene.presentation_revision()),
        painted
    );
}

#[test]
fn opacity_overlay_promotes_after_hold_and_keeps_logical_style() {
    let mut scene = UiScene::new();
    let mut overlay = node(1, None, &[]);
    overlay.source_style.layout = Arc::new(
        LayoutStyle {
            opacity: Some(1.0),
            ..LayoutStyle::default()
        }
        .background([0.1, 0.2, 0.3, 1.0]),
    );
    scene.apply_delta([overlay.clone()], []);
    let mut store = PresentationStore::new();
    store.insert(
        opacity_track(7, 1, 0, 100, 0.0, 1.0),
        MotionValue::Scalar(1.0),
    );
    scene.apply_presentation(&store, Duration::ZERO, None);
    assert!(
        scene.compositor_layer(id(1)).is_none(),
        "promote hold is {}ms",
        LAYER_PROMOTE_HOLD.as_millis()
    );
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
    let layer = scene
        .compositor_layer(id(1))
        .expect("layer after promote hold");
    assert_eq!(layer.id, CompositorLayerId::from_node(id(1)));
    assert!((layer.opacity - 0.16).abs() > 0.0);
    assert_eq!(
        scene.nodes[&id(1)].source_style.layout.opacity,
        Some(1.0),
        "logical extracted style stays the target"
    );
    match store.applied_value(
        MotionTargetId::new(1).unwrap(),
        AnimatableProperty::Opacity,
        LAYER_PROMOTE_HOLD,
    ) {
        Some(MotionValue::Scalar(value)) => assert!((value - layer.opacity).abs() < 1e-5),
        other => panic!("expected presentation opacity, got {other:?}"),
    }
}

#[test]
fn time_only_frames_keep_layer_identity_and_primitive_cache() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[])], []);
    let mut store = PresentationStore::new();
    store.insert(
        transform_track(
            3,
            1,
            0,
            200,
            PaintTransform::default(),
            PaintTransform {
                e: 40.0,
                ..PaintTransform::default()
            },
        ),
        MotionValue::Transform(PaintTransform::default()),
    );
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
    let first_id = scene.compositor_layer(id(1)).unwrap().id;
    let prims = scene.primitive_count();
    let first_e = scene.compositor_layer(id(1)).unwrap().transform.0[4];
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD + Duration::from_millis(16), None);
    let second = scene.compositor_layer(id(1)).unwrap();
    assert_eq!(second.id, first_id);
    assert_eq!(scene.primitive_count(), prims);
    assert_ne!(first_e, second.transform.0[4]);
}

#[test]
fn short_overlay_does_not_promote_and_gap_reuses_identity() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[])], []);
    let mut store = PresentationStore::new();
    store.insert(
        opacity_track(1, 1, 0, 8, 0.0, 1.0),
        MotionValue::Scalar(1.0),
    );
    scene.apply_presentation(&store, Duration::from_millis(8), None);
    assert!(
        scene.compositor_layer(id(1)).is_none(),
        "overlay shorter than promote hold {}ms must not create a layer",
        LAYER_PROMOTE_HOLD.as_millis()
    );

    store = PresentationStore::new();
    store.insert(
        opacity_track(2, 1, 0, 400, 0.0, 1.0),
        MotionValue::Scalar(1.0),
    );
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
    let identity = scene.compositor_layer(id(1)).unwrap().id;
    store = PresentationStore::new();
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD + Duration::from_millis(50), None);
    assert_eq!(
        scene.compositor_layer(id(1)).unwrap().id,
        identity,
        "first empty apply only starts PendingDemote; identity stays"
    );
    store.insert(
        opacity_track(3, 1, 80, 400, 0.2, 1.0),
        MotionValue::Scalar(1.0),
    );
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD + Duration::from_millis(50), None);
    assert_eq!(scene.compositor_layer(id(1)).unwrap().id, identity);

    scene.apply_presentation(
        &PresentationStore::new(),
        LAYER_PROMOTE_HOLD + Duration::from_millis(51),
        None,
    );
    assert!(scene.compositor_layer(id(1)).is_some());
    scene.apply_presentation(
        &PresentationStore::new(),
        LAYER_PROMOTE_HOLD
            + Duration::from_millis(51)
            + LAYER_DEMOTE_HOLD
            + Duration::from_millis(1),
        None,
    );
    assert!(scene.compositor_layer(id(1)).is_none());
}

#[test]
fn nested_opacity_and_transform_compose() {
    let mut scene = UiScene::new();
    let mut parent = node(1, None, &[2]);
    let mut child = node(2, Some(1), &[]);
    parent.source_style.layout = Arc::new(LayoutStyle {
        opacity: Some(1.0),
        ..LayoutStyle::default()
    });
    child.source_style.layout = Arc::new(LayoutStyle {
        opacity: Some(1.0),
        ..LayoutStyle::default()
    });
    scene.apply_delta([parent, child], []);
    let mut store = PresentationStore::new();
    store.insert(
        opacity_track(1, 1, 0, 200, 0.5, 0.5),
        MotionValue::Scalar(1.0),
    );
    store.insert(
        opacity_track(2, 2, 0, 200, 0.5, 0.5),
        MotionValue::Scalar(1.0),
    );
    store.insert(
        transform_track(
            3,
            1,
            0,
            200,
            PaintTransform {
                e: 10.0,
                ..PaintTransform::default()
            },
            PaintTransform {
                e: 10.0,
                ..PaintTransform::default()
            },
        ),
        MotionValue::Transform(PaintTransform::default()),
    );
    store.insert(
        transform_track(
            4,
            2,
            0,
            200,
            PaintTransform {
                f: 5.0,
                ..PaintTransform::default()
            },
            PaintTransform {
                f: 5.0,
                ..PaintTransform::default()
            },
        ),
        MotionValue::Transform(PaintTransform::default()),
    );
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
    assert!(scene.compositor_layer(id(1)).is_some());
    assert!(scene.compositor_layer(id(2)).is_some());
    assert!((scene.composed_layer_opacity(id(2)) - 0.25).abs() < 1e-5);
    let composed = scene.composed_layer_transform(id(2));
    assert!(
        (composed.0[4] - 10.0).abs() < 1e-3,
        "parent translate X, got {:?}",
        composed.0
    );
    assert!(
        (composed.0[5] - 5.0).abs() < 1e-3,
        "child translate Y, got {:?}",
        composed.0
    );
}

#[test]
fn promoting_an_ancestor_layer_culls_its_descendants_like_a_cold_rebuild() {
    let viewport = crate::SceneRect {
        x: 0.0,
        y: 0.0,
        width: 120.0,
        height: 120.0,
    };
    let translate = |track, target, e| {
        transform_track(
            track,
            target,
            0,
            200,
            PaintTransform {
                e,
                ..PaintTransform::default()
            },
            PaintTransform {
                e,
                ..PaintTransform::default()
            },
        )
    };
    let tree = || [node(1, None, &[2]), node(2, Some(1), &[])];
    // The child is a layer first; the retained index is built with the
    // parent still static, so both backgrounds are on screen.
    let mut scene = UiScene::new();
    scene.apply_delta(tree(), []);
    let mut store = PresentationStore::new();
    store.insert(
        translate(2, 2, 0.0),
        MotionValue::Transform(PaintTransform::default()),
    );
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
    let before = scene.visible_operations(viewport).unwrap();
    assert!(!before.is_empty());
    // Promoting the parent moves both far outside the viewport: the
    // child's own transform is unchanged, only its layer parent is new.
    store.insert(
        translate(1, 1, 500.0),
        MotionValue::Transform(PaintTransform::default()),
    );
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
    let retained = scene.visible_operations(viewport).unwrap();

    let mut cold = UiScene::new();
    cold.apply_delta(tree(), []);
    cold.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
    assert_eq!(retained, cold.visible_operations(viewport).unwrap());
    assert!(
        retained.len() < before.len(),
        "the moved backgrounds must be culled, got {retained:?}"
    );
}

#[test]
fn presentation_changes_move_epoch_and_damage_together_and_keep_the_instance() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[])], []);
    let stream = scene.scene_stream_id();
    let counters = |scene: &UiScene| {
        (
            scene.instance_id(),
            scene.presentation_revision(),
            scene.damage_revision(),
        )
    };
    #[track_caller]
    fn assert_presentation_changed(scene: &UiScene, before: (u64, u64, u64), what: &str) {
        assert_eq!(
            scene.instance_id(),
            before.0,
            "{what}: the content is the same"
        );
        assert_ne!(
            scene.presentation_revision(),
            before.1,
            "{what}: a new epoch"
        );
        assert!(
            scene.damage_revision() > before.2,
            "{what}: a new epoch without damage"
        );
        assert_eq!(
            scene.damage_since(scene.scene_stream_id(), before.2),
            None,
            "{what}: no rect bounds a presentation change"
        );
    }

    let before = counters(&scene);
    scene.set_surface_generation(7);
    assert_presentation_changed(&scene, before, "surface generation");
    let before = counters(&scene);
    scene.set_surface_generation(7);
    assert_eq!(counters(&scene), before, "the surface generation it has");

    let mut store = PresentationStore::new();
    store.insert(
        opacity_track(1, 1, 0, 400, 0.2, 1.0),
        MotionValue::Scalar(1.0),
    );
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
    for tick in 1..=3 {
        let now = LAYER_PROMOTE_HOLD + Duration::from_millis(16 * tick);
        let before = counters(&scene);
        scene.apply_presentation(&store, now, None);
        assert_presentation_changed(&scene, before, "opacity sample");
        let before = counters(&scene);
        scene.apply_presentation(&store, now, None);
        assert_eq!(counters(&scene), before, "the sample it presents");
    }
    assert_eq!(scene.scene_stream_id(), stream);
}

#[test]
fn topology_change_bumps_instance_id_motion_tick_does_not() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[])], []);
    let mut store = PresentationStore::new();
    store.insert(
        opacity_track(1, 1, 0, 400, 0.2, 1.0),
        MotionValue::Scalar(1.0),
    );
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
    let before = scene.instance_id();
    let before_layer = scene.compositor_layer(id(1)).unwrap().id;
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD + Duration::from_millis(32), None);
    assert_eq!(scene.instance_id(), before);
    assert_eq!(scene.compositor_layer(id(1)).unwrap().id, before_layer);

    let child = node(2, Some(1), &[]);
    let mut parent = node(1, None, &[2]);
    parent.compositor.bindings = scene
        .compositor_layer(id(1))
        .unwrap()
        .bindings
        .iter()
        .map(|b| b.track_id)
        .collect();
    scene.apply_delta([parent, child], []);
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD + Duration::from_millis(32), None);
    assert_ne!(
        scene.instance_id(),
        before,
        "adding a child is topology; instance_id must bump"
    );
    let after_topo = scene.instance_id();
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD + Duration::from_millis(48), None);
    assert_eq!(scene.instance_id(), after_topo);
}

#[test]
fn extract_binds_compositor_overlay_without_baking_presentation() {
    use nana_ui_runtime::{AnimationId, AnimationSpec, DocumentId, MutationQueue, UiWorld};
    let mut world = UiWorld::new();
    let node = id(1);
    let mut queue = MutationQueue::new();
    queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
    queue.start_animation(
        AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            node,
            Duration::ZERO,
            Duration::from_millis(100),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_range(
            MotionValue::Scalar(0.0),
            MotionTo::Value(MotionValue::Scalar(1.0)),
        ),
    );
    world.commit(queue).unwrap();
    world.advance_animations(Duration::ZERO);
    let extracted = world.extract_nodes(&[node]);
    assert_eq!(
        extracted[0].source_style.layout.opacity, None,
        "logical style stays the target (unset = 1.0)"
    );
    assert!(!extracted[0].compositor.bindings.is_empty());
    let mut scene = UiScene::new();
    scene.apply_delta(extracted, []);
    scene.apply_presentation(
        world.presentation_store(),
        LAYER_PROMOTE_HOLD,
        Some(world.motion_descriptors()),
    );
    let layer = scene.compositor_layer(node).expect("promoted overlay");
    let expected = world
        .motion_descriptors()
        .handle_for(layer.bindings[0].track_id)
        .unwrap_or(MotionHandle::NULL);
    assert_eq!(layer.bindings[0].generation, expected.generation());
    assert_eq!(layer.bindings[0].index, expected.index());
    assert!(layer.opacity < 1.0);
}

#[test]
fn layout_width_overlay_does_not_promote() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[])], []);
    let mut store = PresentationStore::new();
    store.insert(width_track(9, 1), MotionValue::Scalar(40.0));
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
    assert!(scene.compositor_layer(id(1)).is_none());
}

#[test]
fn surface_generation_is_recorded_on_layers() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[])], []);
    scene.request_compositor_layer(id(1));
    scene.apply_presentation(&PresentationStore::new(), Duration::ZERO, None);
    scene.apply_presentation(&PresentationStore::new(), LAYER_PROMOTE_HOLD, None);
    assert_eq!(scene.compositor_layer(id(1)).unwrap().surface_generation, 0);
    scene.set_surface_generation(7);
    assert_eq!(scene.compositor_layer(id(1)).unwrap().surface_generation, 7);
    assert_eq!(scene.surface_generation(), 7);
}

#[test]
fn hysteresis_locks_16ms_promote_and_120ms_demote() {
    assert_eq!(LAYER_PROMOTE_HOLD, Duration::from_millis(16));
    assert_eq!(LAYER_DEMOTE_HOLD, Duration::from_millis(120));

    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[])], []);
    let mut store = PresentationStore::new();
    store.insert(
        opacity_track(1, 1, 0, 400, 0.0, 1.0),
        MotionValue::Scalar(1.0),
    );
    scene.apply_presentation(&store, Duration::from_millis(15), None);
    assert!(
        scene.compositor_layer(id(1)).is_none(),
        "15ms < 16ms promote hold must not create a layer"
    );
    scene.apply_presentation(&store, Duration::from_millis(16), None);
    let identity = scene
        .compositor_layer(id(1))
        .expect("layer at exactly 16ms")
        .id;

    scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(16), None);
    assert_eq!(scene.compositor_layer(id(1)).unwrap().id, identity);
    scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(18), None);
    assert!(
        scene.compositor_layer(id(1)).is_some(),
        "2ms after empty apply is still inside the 120ms demote hold"
    );
    scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(135), None);
    assert!(
        scene.compositor_layer(id(1)).is_some(),
        "119ms after empty apply must keep the layer; DEMOTE=2ms would have dropped it"
    );
    scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(136), None);
    assert!(
        scene.compositor_layer(id(1)).is_none(),
        "120ms after empty apply must demote"
    );
}

#[test]
fn completed_track_does_not_survive_through_stale_extraction_bindings() {
    let mut scene = UiScene::new();
    let mut extracted = node(1, None, &[]);
    let track = opacity_track(1, 1, 0, 100, 0.0, 1.0);
    extracted.compositor.bindings.push(track.id);
    scene.apply_delta([extracted], []);
    let mut store = PresentationStore::new();
    store.insert(track, MotionValue::Scalar(1.0));
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
    assert!(scene.compositor_needs_tick());
    scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(100), None);
    scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(220), None);
    assert!(!scene.compositor_needs_tick());
    assert_eq!(scene.compositor_layer_count(), 0);
}

#[test]
fn compositor_request_clear_demotes_and_stops_tick() {
    use nana_ui_runtime::{DocumentId, MutationQueue, UiWorld};
    let mut world = UiWorld::new();
    let node = id(1);
    let mut queue = MutationQueue::new();
    queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
    world.commit(queue).unwrap();
    world.request_compositor_layer(node);
    let mut scene = UiScene::new();
    scene.apply_delta(world.extract_nodes(&[node]), []);
    assert!(scene.compositor_layer_requested(node));
    scene.apply_presentation(
        world.presentation_store(),
        Duration::ZERO,
        Some(world.motion_descriptors()),
    );
    scene.apply_presentation(
        world.presentation_store(),
        Duration::from_millis(16),
        Some(world.motion_descriptors()),
    );
    assert!(scene.compositor_layer(node).is_some());

    world.clear_compositor_layer_request(node);
    scene.apply_delta(world.extract_nodes(&[node]), []);
    scene.apply_presentation(
        world.presentation_store(),
        Duration::from_millis(16),
        Some(world.motion_descriptors()),
    );
    assert!(
        !scene.compositor_layer_requested(node),
        "extract with request_layer=false must drop the scene request"
    );
    assert!(
        scene.compositor_layer(node).is_some(),
        "clear starts demote hold; the layer stays through 120ms"
    );
    assert!(scene.compositor_needs_tick());

    scene.apply_presentation(
        world.presentation_store(),
        Duration::from_millis(18),
        Some(world.motion_descriptors()),
    );
    assert!(scene.compositor_layer(node).is_some());
    scene.apply_presentation(
        world.presentation_store(),
        Duration::from_millis(135),
        Some(world.motion_descriptors()),
    );
    assert!(scene.compositor_layer(node).is_some());
    scene.apply_presentation(
        world.presentation_store(),
        Duration::from_millis(136),
        Some(world.motion_descriptors()),
    );
    assert!(scene.compositor_layer(node).is_none());
    assert!(
        !scene.compositor_needs_tick(),
        "requested and phases must drain after demote"
    );
}

/// The packed tables are cached on the store's epoch and capacity, both of
/// which start the same in every store. Re-pointing a scene at another
/// document's motion would otherwise keep serving the first one's slab.
#[test]
fn repointing_a_scene_at_another_store_repacks_the_slab() {
    use nana_ui_runtime::{AnimationId, AnimationSpec, DocumentId, MutationQueue, UiWorld};
    let animated = |to: f32| {
        let node = id(1);
        let mut world = UiWorld::new();
        let mut queue = MutationQueue::new();
        queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
        queue.start_animation(
            AnimationSpec::new(
                AnimationId::new(1).unwrap(),
                node,
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Opacity)
            .with_range(
                MotionValue::Scalar(0.0),
                MotionTo::Value(MotionValue::Scalar(to)),
            ),
        );
        world.commit(queue).unwrap();
        world.advance_animations(Duration::ZERO);
        world
    };
    let first = animated(1.0);
    let second = animated(0.25);
    assert_eq!(
        first.motion_descriptors().structure_epoch(),
        second.motion_descriptors().structure_epoch(),
        "independent documents do reach the same epoch"
    );

    let mut scene = UiScene::new();
    scene.apply_delta(first.extract_nodes(&[id(1)]), []);
    scene.apply_presentation(
        first.presentation_store(),
        Duration::from_millis(16),
        Some(first.motion_descriptors()),
    );
    let packed = scene.motion_gpu_descriptors().to_vec();

    scene.apply_presentation(
        second.presentation_store(),
        Duration::from_millis(16),
        Some(second.motion_descriptors()),
    );
    assert_eq!(
        scene.motion_gpu_source(),
        second.motion_descriptors().source()
    );
    assert_ne!(
        scene.motion_gpu_descriptors(),
        packed.as_slice(),
        "the other store's descriptors must replace the packed slab"
    );
}

#[test]
fn flush_steady_compositor_frames_do_not_rebuild_descriptor_slab() {
    use nana_ui_runtime::{AnimationId, AnimationSpec, DocumentId, MutationQueue, UiWorld};
    let mut world = UiWorld::new();
    let node = id(1);
    let mut queue = MutationQueue::new();
    queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
    queue.start_animation(
        AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            node,
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_range(
            MotionValue::Scalar(0.0),
            MotionTo::Value(MotionValue::Scalar(1.0)),
        ),
    );
    world.commit(queue).unwrap();
    world.advance_animations(Duration::ZERO);
    let mut scene = UiScene::new();
    scene.apply_delta(world.extract_nodes(&[node]), []);
    scene.apply_presentation(
        world.presentation_store(),
        Duration::from_millis(16),
        Some(world.motion_descriptors()),
    );
    let layer = scene.compositor_layer(node).expect("promoted");
    let epoch = world.motion_descriptors().structure_epoch();
    let capacity = world.motion_descriptors().slot_capacity();
    let generation = layer.bindings[0].generation;
    let binding_index = layer.bindings[0].index;
    let identity = layer.id;

    world.advance_animations(Duration::from_millis(32));
    scene.apply_presentation(
        world.presentation_store(),
        world.animation_now(),
        Some(world.motion_descriptors()),
    );
    world.advance_animations(Duration::from_millis(48));
    scene.apply_presentation(
        world.presentation_store(),
        world.animation_now(),
        Some(world.motion_descriptors()),
    );
    let second = scene.compositor_layer(node).expect("steady layer");
    assert_eq!(second.id, identity);
    assert_eq!(second.bindings[0].generation, generation);
    assert_eq!(world.motion_descriptors().structure_epoch(), epoch);
    assert_eq!(world.motion_descriptors().slot_capacity(), capacity);
    assert_eq!(
        scene.motion_gpu_structure_epoch(),
        world.motion_descriptors().structure_epoch()
    );
    let packed = scene.motion_gpu_descriptors();
    assert!(packed[binding_index as usize].is_live());
    scene.apply_presentation(
        world.presentation_store(),
        world.animation_now(),
        Some(world.motion_descriptors()),
    );
    assert_eq!(
        scene.motion_gpu_structure_epoch(),
        world.motion_descriptors().structure_epoch(),
        "steady timestamps must not rebuild the GPU pack"
    );
    let (_, opacity_id) = scene.compositor_gpu_motion_ids(node);
    assert_eq!(opacity_id, binding_index.saturating_add(1));
    let paint = scene.compositor_paint_opacity(node, 1.0);
    let encoded = scene.compositor_gpu_encode_opacity(node, paint);
    let layer = scene.compositor_layer(node).expect("layer");
    assert!((encoded * layer.opacity - paint).abs() < 1e-5);
    assert_eq!(
        layer.bindings[0].handle(),
        MotionHandle::from_parts(binding_index, generation)
    );
}

#[test]
fn text_and_quad_share_ancestor_opacity_isolation() {
    use nana_ui_runtime::{
        AnimationId, AnimationSpec, DocumentId, MutationQueue, TextContent, UiWorld,
    };
    let parent = id(1);
    let child = id(2);
    let mut world = UiWorld::new();
    let mut queue = MutationQueue::new();
    queue.create(parent, DocumentId::new(1).unwrap(), NodeKind::Document);
    queue.create(
        child,
        DocumentId::new(1).unwrap(),
        NodeKind::Element { tag: "span".into() },
    );
    queue.insert(parent, child, None);
    queue.start_animation(
        AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            parent,
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_range(
            MotionValue::Scalar(0.0),
            MotionTo::Value(MotionValue::Scalar(1.0)),
        ),
    );
    world.commit(queue).unwrap();
    world.advance_animations(Duration::ZERO);
    let mut extracted = world.extract_nodes(&[parent, child]);
    for node in &mut extracted {
        if node.id == parent {
            node.source_style.layout =
                Arc::new(LayoutStyle::default().background([1.0, 0.0, 0.0, 1.0]));
            node.style = Arc::new(ComputedStyle {
                background: Some([1.0, 0.0, 0.0, 1.0]),
                ..ComputedStyle::default()
            });
            node.layout = LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 80.0,
                height: 80.0,
            };
        }
        if node.id == child {
            node.text = Some(TextContent { value: "Hi".into() });
            node.style = Arc::new(ComputedStyle::with(|s| {
                s.color = Some([1.0, 1.0, 1.0, 1.0]);
                s.font_size = 16.0;
            }));
            node.layout = LayoutBox {
                x: 8.0,
                y: 8.0,
                width: 64.0,
                height: 24.0,
            };
        }
    }
    let mut scene = UiScene::new();
    scene.apply_delta(extracted, []);
    scene.apply_presentation(
        world.presentation_store(),
        Duration::from_millis(200),
        Some(world.motion_descriptors()),
    );
    let layer = scene.compositor_layer(parent).expect("promoted");
    assert!(
        layer.opacity > 0.2 && layer.opacity < 0.8,
        "mid-run overlay {}",
        layer.opacity
    );

    let mut saw_quad = false;
    let mut saw_text = false;
    for primitive in scene.primitives() {
        let draw = scene.draw_primitive(primitive.id).expect("draw");
        let encode = scene.compositor_paint_encode(
            draw.node,
            &draw.kind,
            draw.transform,
            draw.paint_opacity,
        );
        match &draw.kind {
            crate::ScenePrimitiveKind::Text { .. } => {
                saw_text = true;
                assert!(
                    (encode.opacity - draw.paint_opacity).abs() < 1e-5,
                    "Text grouped under ancestor opacity keeps opacity {}, got {}",
                    draw.paint_opacity,
                    encode.opacity
                );
                assert_eq!(encode.motion_ids, (0, 0));
                assert!(
                    (draw.paint_opacity - 1.0).abs() < 1e-5,
                    "text paints fully inside its ancestor's group: {} (group {})",
                    draw.paint_opacity,
                    layer.opacity
                );
                let group = &scene.opacity_groups(draw.node)[0];
                assert!(
                    group.opacity_motion_id != 0,
                    "the group must own the text fade on GPU"
                );
                assert!(
                    (group.opacity - 1.0).abs() < 1e-5,
                    "GPU-animated opacity group keeps rest opacity 1.0, got {}",
                    group.opacity
                );
            }
            crate::ScenePrimitiveKind::Quad { .. } => {
                saw_quad = true;
                assert_eq!(encode.motion_ids.1, 0, "grouped Quad must not fade twice");
                assert!(
                    (encode.opacity - 1.0).abs() < 1e-5,
                    "Quad paints fully inside the opacity group"
                );
            }
            _ => {}
        }
    }
    assert!(saw_quad && saw_text, "parent quad and child text required");
}

#[test]
fn a_painted_node_follows_its_compositor_animation_like_built_in_paint() {
    use nana_ui_runtime::{
        AnimationId, AnimationSpec, DocumentId, MutationQueue, PaintOp, PaintPath, PaintRecording,
        ResolvedPaint, UiWorld,
    };
    let node = id(1);
    let mut world = UiWorld::new();
    let mut queue = MutationQueue::new();
    queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
    queue.start_animation(
        AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            node,
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_range(
            MotionValue::Scalar(0.0),
            MotionTo::Value(MotionValue::Scalar(1.0)),
        ),
    );
    world.commit(queue).unwrap();
    world.advance_animations(Duration::ZERO);
    let mut extracted = world.extract_nodes(&[node]);
    // A triangle stays a path mesh (a rectangle would be drawn as a quad).
    let mut square = PaintPath::new();
    square
        .move_to(0.0, 0.0)
        .line_to(20.0, 0.0)
        .line_to(0.0, 20.0)
        .close();
    extracted[0].layout = LayoutBox {
        x: 0.0,
        y: 0.0,
        width: 80.0,
        height: 80.0,
    };
    extracted[0].style = Arc::new(ComputedStyle {
        background: Some([1.0, 0.0, 0.0, 1.0]),
        ..ComputedStyle::default()
    });
    extracted[0].custom_paint = Some(Arc::new(PaintRecording {
        behind_children: vec![
            PaintOp::DrawDefault,
            PaintOp::FillPath {
                path: Arc::new(square),
                paint: ResolvedPaint::Solid([0.0, 0.0, 1.0, 1.0]),
            },
        ],
        over_children: Vec::new(),
    }));
    let mut scene = UiScene::new();
    scene.apply_delta(extracted, []);
    scene.apply_presentation(
        world.presentation_store(),
        Duration::from_millis(200),
        Some(world.motion_descriptors()),
    );
    let layer = scene.compositor_layer(node).expect("promoted");
    assert!(layer.opacity > 0.2 && layer.opacity < 0.8);
    let mut saw_path = false;
    for primitive in scene.primitives() {
        let draw = scene.draw_primitive(primitive.id).expect("draw");
        let encode = scene.compositor_paint_encode(
            draw.node,
            &draw.kind,
            draw.transform,
            draw.paint_opacity,
        );
        if let crate::ScenePrimitiveKind::Path { .. } = &draw.kind {
            saw_path = true;
            assert_eq!(
                encode.motion_ids,
                (0, 0),
                "a painted path inside a promoted opacity group defers fade to the group"
            );
            let group = &scene.opacity_groups(node)[0];
            assert_ne!(group.opacity_motion_id, 0);
            assert!(
                (encode.opacity - 1.0).abs() < 1e-5 && (group.opacity - 1.0).abs() < 1e-5,
                "group fade runs on GPU (encode {}, group {})",
                encode.opacity,
                group.opacity
            );
        }
    }
    assert!(saw_path);
}

#[test]
fn opacity_groups_are_not_compositor_layers() {
    let mut scene = UiScene::new();
    let mut parent = node(1, None, &[2]);
    parent.source_style.layout = Arc::new(
        LayoutStyle {
            opacity: Some(0.5),
            ..LayoutStyle::default()
        }
        .background([1.0, 0.0, 0.0, 1.0]),
    );
    scene.apply_delta([parent, node(2, Some(1), &[])], []);
    assert!(!scene.opacity_groups(id(2)).is_empty());
    assert!(scene.compositor_layers().next().is_none());
}

#[test]
fn a_deeper_tree_does_not_change_what_a_group_query_answers() {
    // The memo is what keeps `opacity_groups` off the per-primitive
    // ancestor walk. It may not change the answer, and it must notice when
    // a style below it did.
    let mut scene = UiScene::new();
    let mut chain = Vec::new();
    for level in 1..=12u64 {
        let children: Vec<u64> = if level == 12 { vec![] } else { vec![level + 1] };
        let mut entry = node(level, (level > 1).then(|| level - 1), &children);
        if level == 1 {
            entry.source_style.layout = Arc::new(
                LayoutStyle {
                    opacity: Some(0.5),
                    ..LayoutStyle::default()
                }
                .background([1.0, 0.0, 0.0, 1.0]),
            );
        }
        chain.push(entry);
    }
    scene.apply_delta(chain, []);
    let deep = scene.opacity_groups(id(12));
    assert_eq!(deep.len(), 1, "one translucent ancestor, however deep");
    assert_eq!(deep[0].node, id(1));
    // Asked twice, answered from the memo the second time, and the same.
    assert_eq!(scene.opacity_groups(id(12)).to_vec(), deep.to_vec());
    // The ancestor stops being a group; the memo must not outlive that.
    let mut opaque = node(1, None, &[2]);
    opaque.source_style.layout = Arc::new(LayoutStyle::default().background([1.0, 0.0, 0.0, 1.0]));
    scene.apply_delta([opaque], []);
    assert!(
        scene.opacity_groups(id(12)).is_empty(),
        "a style change upstream has to reach every node under it"
    );
}

#[test]
fn compositor_needs_tick_does_not_require_cpu_frame_interval() {
    use nana_ui_runtime::{AnimationId, AnimationSpec, DocumentId, MutationQueue, UiWorld};
    let mut world = UiWorld::new();
    let node = id(1);
    let mut queue = MutationQueue::new();
    queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
    queue.start_animation(
        AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            node,
            Duration::ZERO,
            Duration::from_millis(400),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_range(
            MotionValue::Scalar(0.0),
            MotionTo::Value(MotionValue::Scalar(1.0)),
        ),
    );
    world.commit(queue).unwrap();
    world.advance_animations(Duration::ZERO);
    let mut scene = UiScene::new();
    scene.apply_delta(world.extract_nodes(&[node]), []);
    scene.apply_presentation(
        world.presentation_store(),
        Duration::from_millis(16),
        Some(world.motion_descriptors()),
    );
    assert!(scene.compositor_needs_tick());
    assert_eq!(
        world.next_animation_deadline(),
        Some(Duration::from_millis(400))
    );
    world.sync_presentation_clock(Duration::from_millis(80));
    scene.apply_presentation(
        world.presentation_store(),
        world.animation_now(),
        Some(world.motion_descriptors()),
    );
    assert!(scene.compositor_needs_tick());
    assert_eq!(
        world.next_animation_deadline(),
        Some(Duration::from_millis(400)),
        "host compositor ticks must not invent CPU frame-interval deadlines"
    );
    assert_eq!(
        world
            .advance_animations(Duration::from_millis(80))
            .animation_deadlines_scanned,
        0
    );
}

/// A fade that holds its end value (chrome faded out and left hidden)
/// keeps showing that value, but nothing about it changes any more: the
/// window must not keep presenting for it. Same for a paused one.
#[test]
fn settled_compositor_motion_stops_ticking() {
    use nana_ui_core::motion::{
        AnimationFillMode, AnimationIteration, AnimationPlayState, AnimationPlayback,
    };
    use nana_ui_runtime::{AnimationId, AnimationSpec, DocumentId, MutationQueue, UiWorld};
    let fade = |animation: u64, node: StableNodeId, playback: AnimationPlayback| {
        AnimationSpec::new(
            AnimationId::new(animation).unwrap(),
            node,
            Duration::ZERO,
            Duration::from_millis(200),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_range(
            MotionValue::Scalar(1.0),
            MotionTo::Value(MotionValue::Scalar(0.0)),
        )
        .with_playback(playback)
    };
    let held = AnimationPlayback::running(
        AnimationIteration::Count(1),
        Default::default(),
        AnimationFillMode::Forwards,
    );
    let run = |playback: AnimationPlayback| {
        let mut world = UiWorld::new();
        let node = id(1);
        let mut queue = MutationQueue::new();
        queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
        queue.start_animation(fade(1, node, playback));
        world.commit(queue).unwrap();
        let mut scene = UiScene::new();
        scene.apply_delta(world.extract_nodes(&[node]), []);
        let mut ticks = Vec::new();
        for millis in [0u64, 50, 100, 150, 400, 800, 1200] {
            let now = Duration::from_millis(millis);
            world.advance_animations(now);
            world.sync_presentation_clock(now);
            scene.apply_presentation(
                world.presentation_store(),
                world.animation_now(),
                Some(world.motion_descriptors()),
            );
            ticks.push(scene.compositor_needs_tick());
        }
        (scene, node, ticks)
    };

    let (scene, node, ticks) = run(held);
    assert!(ticks[1], "a running fade ticks");
    assert!(
        !ticks[ticks.len() - 1],
        "a finished fade that holds its end value must stop ticking: {ticks:?}"
    );
    if let Some(layer) = scene.compositor_layer(node) {
        assert_eq!(layer.opacity, 0.0, "the held value still shows");
    }

    let paused = AnimationPlayback {
        play_state: AnimationPlayState::Paused,
        paused_at: Some(Duration::from_millis(100)),
        ..held
    };
    let (_, _, ticks) = run(paused);
    assert!(
        !ticks[ticks.len() - 1],
        "a paused fade samples the same at every clock: {ticks:?}"
    );
}

/// Three nodes, the middle one carrying a compositor transform animation,
/// so the leaf under it is a retained descendant that moves without ever
/// being re-extracted.
fn animated_subtree(store: &PresentationStore, now: Duration) -> UiScene {
    let mut scene = UiScene::new();
    scene.apply_delta(
        [
            node(1, None, &[2]),
            node(2, Some(1), &[3]),
            node(3, Some(2), &[]),
        ],
        [],
    );
    scene.apply_presentation(store, now, None);
    scene
}

/// Slide `target` down one scene unit per millisecond, so the time a tick
/// names is also the y the subtree is at.
fn slide_down(track: u64, target: u64, distance: f32) -> MotionTrack {
    transform_track(
        track,
        target,
        0,
        distance as u64,
        PaintTransform::default(),
        PaintTransform {
            f: distance,
            ..PaintTransform::default()
        },
    )
}

/// What answers for a viewport band too thin to hold the 80-unit nodes at
/// rest, so its contents are only what the animation carried into it.
fn band(scene: &UiScene, y: f32) -> Vec<crate::RenderOperation> {
    let band = crate::SceneRect {
        x: 0.0,
        y,
        width: 100.0,
        height: 20.0,
    };
    scene.visible_operations(band).expect("index")
}

fn everything(scene: &UiScene) -> Vec<crate::RenderOperation> {
    let all = crate::SceneRect {
        x: 0.0,
        y: 0.0,
        width: 10_000.0,
        height: 10_000.0,
    };
    scene.visible_operations(all).expect("index")
}

/// Whether the scroll fast path's shift is still the last thing to have
/// touched these bounds — false as soon as anything re-derives them.
fn translated(scene: &UiScene) -> bool {
    scene
        .derived_visibility()
        .expect("the index survives a scroll")
        .translated()
}

/// A compositor layer moves its own projection and every retained
/// descendant's, and nothing around it is re-extracted — so the index gets
/// no changed set to refresh from, and no delta to be audited by either.
/// It still has to answer where the animation put the subtree: a bound
/// left behind culls a subtree that is on screen, one left ahead draws one
/// that is not, and a demote drops the whole animation at once.
#[test]
fn an_animated_layer_culls_its_subtree_where_the_animation_put_it() {
    let ms = Duration::from_millis;
    let mut store = PresentationStore::new();
    store.insert(
        slide_down(9, 2, 400.0),
        MotionValue::Transform(PaintTransform::default()),
    );

    // Derived while the subtree is near the top, then animated down into a
    // band it was never derived against.
    let mut scene = animated_subtree(&store, ms(16));
    let plan = scene.frame_plan().expect("plan");
    assert_eq!(everything(&scene).len(), 3);
    assert!(
        band(&scene, 150.0).is_empty(),
        "the band was meant to be empty before the animation reaches it"
    );
    scene.apply_presentation(&store, ms(116), None);
    assert!(
        Arc::ptr_eq(&plan, &scene.frame_plan().expect("plan")),
        "a presentation tick rebuilt the frame plan"
    );

    let arrived = animated_subtree(&store, ms(116));
    assert_eq!(
        band(&arrived, 150.0).len(),
        2,
        "the band was meant to hold the animated node and its leaf"
    );
    assert_eq!(
        band(&scene, 150.0),
        band(&arrived, 150.0),
        "a retained index culled the subtree where the animation left it"
    );
    assert_eq!(everything(&scene), everything(&arrived));

    // An ordinary repaint keeps the index and audits it against a fresh
    // build; mid-animation the two have to agree bit for bit.
    let mut repainted = node(3, Some(2), &[]);
    repainted.style = Arc::new(ComputedStyle {
        background: Some([0.9, 0.1, 0.1, 1.0]),
        ..ComputedStyle::default()
    });
    scene.apply_delta([repainted], []);
    assert!(
        scene.has_visibility_index(),
        "a repaint dropped the visibility index"
    );

    // Past the band: a bound the animation has left must stop answering.
    scene.apply_presentation(&store, ms(316), None);
    assert!(
        band(&scene, 150.0).is_empty(),
        "a retained index drew the subtree where the animation no longer is"
    );

    // A demote drops the presented transform in one step rather than
    // moving it, and the subtree snaps back to its logical box.
    scene.apply_presentation(&store, ms(600), None);
    scene.apply_presentation(&store, ms(600) + LAYER_DEMOTE_HOLD, None);
    assert!(
        scene.compositor_layer(id(2)).is_none(),
        "the layer was meant to demote once the animation ended"
    );
    assert_eq!(
        band(&scene, 0.0).len(),
        3,
        "a demoted layer left its subtree's bounds where the animation was"
    );
    assert!(band(&scene, 150.0).is_empty());
}

/// The refresh follows what a layer *presents*, not the fact that a layer
/// changed at all: an overlay that only fades rewrites its layer every
/// frame and moves no bound, and re-deriving the whole scene for it is the
/// cost the retained index exists to avoid. Promoting and demoting do
/// re-derive — they change *which* transform `resolved_local_transform`
/// answers with, and a node under a closed 3D context is where those two
/// are not the same projection at all — but hysteresis makes them once per
/// animation rather than once per frame.
#[test]
fn the_bounds_refresh_follows_what_a_layer_presents() {
    let scrolled = |y: f32| {
        let mut container = node(1, None, &[2]);
        container.scroll_offset.y = y;
        container
    };
    // Derive the index and scroll it, so `translated` reads true until
    // something re-derives it again.
    let mark = |scene: &mut UiScene, y: f32| {
        everything(scene);
        scene.apply_delta([scrolled(y)], []);
        assert!(translated(scene), "the scroll fast path did not run");
    };
    let mut scene = UiScene::new();
    scene.apply_delta([scrolled(0.0), node(2, Some(1), &[])], []);
    // Opacity only: this layer carries the node's own logical transform,
    // so nothing below is caught by comparing transforms.
    let mut store = PresentationStore::new();
    store.insert(
        opacity_track(4, 1, 0, 400, 0.0, 1.0),
        MotionValue::Scalar(1.0),
    );

    mark(&mut scene, 10.0);
    scene.apply_presentation(&store, Duration::from_millis(16), None);
    assert!(
        scene.compositor_layer(id(1)).is_some(),
        "the fade did not promote a layer"
    );
    assert!(
        !translated(&scene),
        "a promote left the retained bounds alone"
    );

    mark(&mut scene, 20.0);
    for tick in [32, 48, 64] {
        scene.apply_presentation(&store, Duration::from_millis(tick), None);
        assert!(
            translated(&scene),
            "a steady fade re-derived every bound in the scene"
        );
    }

    // The same layer, now moving: that one does owe a re-derivation.
    store.insert(
        slide_down(5, 1, 400.0),
        MotionValue::Transform(PaintTransform::default()),
    );
    scene.apply_presentation(&store, Duration::from_millis(80), None);
    assert!(
        !translated(&scene),
        "a moving layer left the retained bounds where they were"
    );

    // And back off the layer, which is a move of its own.
    mark(&mut scene, 30.0);
    let gone = Duration::from_millis(500);
    scene.apply_presentation(&store, gone, None);
    assert!(
        !translated(&scene),
        "removing an opacity group refreshes its culling boundary immediately"
    );
    scene.apply_presentation(&store, gone + LAYER_DEMOTE_HOLD, None);
    assert!(
        scene.compositor_layer(id(1)).is_none(),
        "the layer did not demote"
    );
    assert!(
        !translated(&scene),
        "a demote left the retained bounds alone"
    );
}

/// `perspective` / `preserve-3d` on an ancestor fails the descendant's
/// `matrix3d` closed — the engine refuses the projection rather than
/// approximating it. A compositor layer must not be a way back in: the
/// snapshot behind it is built from one node, with no view of the
/// ancestors the rule is about, and a fade alone is enough to promote one.
#[test]
fn a_layer_does_not_reopen_a_closed_3d_context() {
    use nana_ui_core::{LayoutStyle, PaintMat4};
    let mut parent = node(1, None, &[2]);
    parent.source_style.layout = Arc::new(LayoutStyle {
        transforms: nana_ui_core::TransformStyle {
            preserve_3d: true,
            ..Default::default()
        }
        .into(),
        ..LayoutStyle::default()
    });
    let mut child = node(2, Some(1), &[]);
    child.source_style.layout = Arc::new(LayoutStyle {
        transforms: nana_ui_core::TransformStyle {
            transform_3d: Some(
                PaintMat4::perspective(800.0)
                    .unwrap()
                    .then(PaintMat4::rotate_y(30_f32.to_radians())),
            ),
            ..Default::default()
        }
        .into(),
        ..LayoutStyle::default()
    });
    let mut scene = UiScene::new();
    scene.apply_delta([parent, child], []);
    let primitive = scene.primitives().find(|p| p.node == id(2)).unwrap().id;
    let closed = scene.draw_primitive(primitive).unwrap().transform;
    assert_eq!(
        closed,
        AffineTransform::IDENTITY,
        "the closed context was meant to refuse the 3D transform outright"
    );

    // An opacity overlay, which carries no transform of its own.
    let mut store = PresentationStore::new();
    store.insert(
        opacity_track(11, 2, 0, 400, 0.0, 1.0),
        MotionValue::Scalar(1.0),
    );
    scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
    assert!(
        scene.compositor_layer(id(2)).is_some(),
        "the fade did not promote a layer"
    );
    assert_eq!(
        scene.draw_primitive(primitive).unwrap().transform,
        closed,
        "a promoted layer reopened a closed 3D context"
    );

    // And one that does carry a transform: refused on the CPU and on the
    // GPU, which applies the overlay in the node's place off these ids
    // alone and would otherwise put the projection back a frame later.
    let sliding = slide_down(12, 2, 400.0);
    let mut descriptors = MotionDescriptorStore::new();
    descriptors.bind(&sliding).expect("descriptor slot");
    store.insert(sliding, MotionValue::Transform(PaintTransform::default()));
    let moving = LAYER_PROMOTE_HOLD + Duration::from_millis(64);
    scene.apply_presentation(&store, moving, Some(&descriptors));
    let draw = scene.draw_primitive(primitive).expect("draw");
    assert!(
        draw.kind.evaluates_compositor_motion_on_gpu(),
        "this node was meant to be one the shader evaluates"
    );
    assert_eq!(
        draw.transform, closed,
        "a presented transform reopened a closed 3D context"
    );
    let encode =
        scene.compositor_paint_encode(draw.node, &draw.kind, draw.transform, draw.paint_opacity);
    assert_eq!(
        encode.motion_ids.0, 0,
        "the shader was handed a transform the closed context refused"
    );
    assert_eq!(encode.transform, closed);

    // A sibling with no `matrix3d` of its own is refused nothing: the rule
    // is about this node's own 3D transform, not about the ancestor.
    let mut plain = node(3, Some(1), &[]);
    plain.source_style.layout = Arc::new(LayoutStyle::default());
    scene.apply_delta([plain], []);
    let sliding_plain = slide_down(13, 3, 400.0);
    descriptors.bind(&sliding_plain).expect("descriptor slot");
    store.insert(
        sliding_plain,
        MotionValue::Transform(PaintTransform::default()),
    );
    scene.apply_presentation(&store, moving, Some(&descriptors));
    assert_ne!(
        scene.compositor_gpu_motion_ids(id(3)).0,
        0,
        "an ordinary node lost its GPU transform to the 3D rule"
    );
}

/// Final opacity of a primitive: its own paint opacity times the groups
/// that composite it.
fn effective_paint_opacity(scene: &UiScene, primitive: crate::PrimitiveId) -> f32 {
    let paint = scene.draw_primitive(primitive).unwrap().paint_opacity;
    scene
        .primitive_opacity_groups(scene.primitive(primitive).unwrap())
        .iter()
        .fold(paint, |opacity, group| opacity * group.opacity)
}

#[test]
fn a_repaint_under_a_scaled_layer_keeps_the_presented_projection() {
    check_repainted_projection(1.0);
}

#[test]
fn a_repaint_under_a_scaled_layer_keeps_the_presented_projection_on_an_opacity_tick() {
    check_repainted_projection(0.5);
}

#[test]
fn a_repaint_without_layers_keeps_the_retained_fast_path() {
    let mut scene = UiScene::new();
    let mut painted = node(1, None, &[]);
    scene.apply_delta([painted.clone()], []);
    let primitive = crate::PrimitiveId {
        node: id(1),
        slot: 0,
    };
    let before = scene.draw_primitive(primitive).unwrap().transform;
    let projection_before = scene.derived_projection();
    Arc::make_mut(&mut painted.style).background = Some([0.8, 0.2, 0.3, 1.0]);
    scene.apply_delta([painted], []);
    assert_eq!(scene.draw_primitive(primitive).unwrap().transform, before);
    assert!(Arc::ptr_eq(&scene.derived_projection(), &projection_before));
}

/// A child repainted under its parent's scale layer, then an unrelated
/// layout change that bumps the attribute epoch: the drawn transform and
/// the visibility answer stay the presented ones throughout.
fn check_repainted_projection(opacity_end: f32) {
    let mut scene = UiScene::new();
    let parent = node(1, None, &[2]);
    let mut child = node(2, Some(1), &[]);
    let mut other = node(3, None, &[]);
    other.layout.x = 400.0;
    // On the page, its local box is its page box.
    other.local_layout = other.layout;
    scene.apply_delta([parent, child.clone(), other.clone()], []);
    let scaled = PaintTransform {
        a: 0.94,
        d: 0.94,
        ..Default::default()
    };
    let mut store = PresentationStore::new();
    store.insert(
        transform_track(1, 1, 0, 400, scaled, scaled),
        MotionValue::Transform(scaled),
    );
    // The leaf fades, the parent only scales: an opacity group on the
    // parent would paint its whole content and hide a clipping error.
    store.insert(
        opacity_track(2, 2, 0, 400, 1.0, opacity_end),
        MotionValue::Scalar(1.0),
    );
    scene.apply_presentation(&store, Duration::from_millis(16), None);
    let primitive = crate::PrimitiveId {
        node: id(2),
        slot: 0,
    };
    let presented = scene.draw_primitive(primitive).unwrap().transform;
    // Between the left edges before and after the scale.
    let viewport = crate::SceneRect {
        x: 0.0,
        y: 20.0,
        width: 1.0,
        height: 10.0,
    };
    let visible = scene.visible_operations(viewport).unwrap();
    assert!(visible.is_empty());
    let plan = scene.frame_plan().unwrap();
    Arc::make_mut(&mut child.style).background = Some([0.8, 0.2, 0.3, 1.0]);
    scene.apply_delta([child], []);
    assert_eq!(
        scene.draw_primitive(primitive).unwrap().transform,
        presented
    );
    assert_eq!(scene.visible_operations(viewport).unwrap(), visible);
    scene.apply_presentation(&store, Duration::from_millis(32), None);
    assert_eq!(
        scene.draw_primitive(primitive).unwrap().transform,
        presented
    );
    other.layout.x += 20.0;
    other.local_layout = other.layout;
    scene.apply_delta([other], []);
    assert_eq!(
        scene.draw_primitive(primitive).unwrap().transform,
        presented
    );
    assert_eq!(scene.visible_operations(viewport).unwrap(), visible);
    assert!(Arc::ptr_eq(&plan, &scene.frame_plan().unwrap()));
    scene.audit_retained_projection();
}

/// Before promotion the CPU presents the subtree; a repaint in that
/// window still draws the current opacity and transform.
#[test]
fn a_repaint_pending_promotion_draws_the_current_opacity_and_transform() {
    let mut scene = UiScene::new();
    let parent = node(1, None, &[2]);
    let mut child = node(2, Some(1), &[]);
    scene.apply_delta([parent, child.clone()], []);
    let primitive = crate::PrimitiveId {
        node: id(2),
        slot: 0,
    };
    let mut store = PresentationStore::new();
    let scaled = PaintTransform {
        a: 0.9,
        d: 0.9,
        ..Default::default()
    };
    store.insert(
        opacity_track(1, 1, 0, 100, 0.0, 1.0),
        MotionValue::Scalar(1.0),
    );
    store.insert(
        transform_track(2, 1, 0, 100, scaled, PaintTransform::default()),
        MotionValue::Transform(PaintTransform::default()),
    );
    scene.apply_presentation(&store, Duration::ZERO, None);
    assert_eq!(scene.compositor_layer_count(), 0);
    let now = Duration::from_millis(8);
    scene.apply_presentation(&store, now, None);
    let MotionValue::Scalar(expected) = store
        .applied_value(
            MotionTargetId::new(1).unwrap(),
            AnimatableProperty::Opacity,
            now,
        )
        .unwrap()
    else {
        panic!("an opacity track samples a scalar")
    };
    let before = scene.draw_primitive(primitive).unwrap().transform;
    assert_eq!(effective_paint_opacity(&scene, primitive), expected);
    assert_eq!(scene.compositor_layer_count(), 0);
    Arc::make_mut(&mut child.style).background = Some([0.8, 0.2, 0.3, 1.0]);
    scene.apply_delta([child], []);
    assert_eq!(scene.draw_primitive(primitive).unwrap().transform, before);
    assert_eq!(effective_paint_opacity(&scene, primitive), expected);
    scene.audit_retained_projection();
}

/// The fade keyed everything under the ancestor when it began, so a box
/// repainting under it before it is a layer enters the order where it
/// already is: the frame plan and the culling index hold what they held.
#[test]
fn a_repaint_pending_promotion_keeps_the_frame_plan_and_the_culling_index() {
    let mut scene = UiScene::new();
    let parent = node(1, None, &[2, 3]);
    let mut child = node(2, Some(1), &[]);
    scene.apply_delta([parent, child.clone(), node(3, Some(1), &[])], []);
    let mut store = PresentationStore::new();
    store.insert(
        opacity_track(1, 1, 0, 100, 0.0, 1.0),
        MotionValue::Scalar(1.0),
    );
    scene.apply_presentation(&store, Duration::ZERO, None);
    scene.apply_presentation(&store, Duration::from_millis(8), None);
    assert_eq!(scene.compositor_layer_count(), 0);
    let visible = everything(&scene);
    let plan = scene.frame_plan().unwrap();

    Arc::make_mut(&mut child.style).background = Some([0.8, 0.2, 0.3, 1.0]);
    scene.apply_delta([child], []);
    assert!(Arc::ptr_eq(&plan, &scene.frame_plan().unwrap()));
    assert!(scene.has_visibility_index());
    assert_eq!(everything(&scene), visible);
    scene.audit_retained_projection();
}

/// Where the shader draws a primitive's origin: the base the painter
/// encodes, carrying the overlay only while its track applies at the
/// GPU's clock, as `motion_compose_projective` does.
fn gpu_drawn_y(scene: &UiScene, descriptors: &MotionDescriptorStore, node: StableNodeId) -> f32 {
    let primitive = crate::PrimitiveId { node, slot: 0 };
    let draw = scene.draw_primitive(primitive).expect("draw");
    let encode =
        scene.compositor_paint_encode(draw.node, &draw.kind, draw.transform, draw.paint_opacity);
    let base = encode.transform;
    if encode.motion_ids.0 == 0 {
        return base.0[5];
    }
    let index = encode.motion_ids.0 - 1;
    let track = scene
        .compositor
        .layers
        .get(&node)
        .and_then(|layer| layer.bindings.iter().find(|binding| binding.index == index))
        .expect("the id is one of the layer's bindings")
        .track_id;
    match descriptors.evaluate_track(track, scene.motion_gpu_now()) {
        Some(sample) if sample.applies => match sample.value {
            MotionValue::Transform(value) => base.0[5] + value.f,
            _ => base.0[5],
        },
        _ => base.0[5],
    }
}

/// A triggered menu's presentation moves its hanging surface and leaves
/// the trigger where layout put it. A box that becomes one while a track
/// moves it, or stops being one, is drawn that way from the delta on:
/// what it projects is derived again, though nothing about where it
/// stands changed.
#[test]
fn a_box_that_turns_into_a_menu_while_it_slides_stops_sliding_its_trigger() {
    use nana_ui_runtime::scene_contract::{
        WidgetFloatingOverlay, WidgetFloatingOverlayKind, WidgetPaintOutput,
    };
    let slide = transform_track(
        7,
        1,
        0,
        100,
        PaintTransform::default(),
        PaintTransform {
            f: 100.0,
            ..PaintTransform::default()
        },
    );
    let host = |places: bool| {
        let mut host = node(1, None, &[]);
        host.compositor.bindings = vec![slide.id];
        host.widget_paint = Some(Arc::new(WidgetPaintOutput {
            floating_overlay: places.then_some(WidgetFloatingOverlay {
                kind: WidgetFloatingOverlayKind::TriggeredSurface,
                overlay_mount: nana_ui_core::OverlayMount::TopLayer,
                trigger_content: None,
            }),
            ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
        }));
        host
    };
    let mut store = PresentationStore::new();
    store.insert(
        slide.clone(),
        MotionValue::Transform(PaintTransform::default()),
    );
    let drawn_y = |scene: &UiScene| scene.draw_node_bounds(id(1)).expect("bounds").y;
    for starts in [true, false] {
        let mut scene = UiScene::new();
        scene.apply_delta([host(!starts)], []);
        scene.apply_presentation(&store, Duration::from_millis(50), None);
        let (slid, put) = if starts { (50.0, 0.0) } else { (0.0, 50.0) };
        assert!((drawn_y(&scene) - slid).abs() < 0.5, "starts: {starts}");

        scene.apply_delta([host(starts)], []);
        assert!(
            (drawn_y(&scene) - put).abs() < 0.5,
            "starts: {starts}, drawn at {}",
            drawn_y(&scene)
        );
    }
}

/// A node resting on a transform of its own (a highlight that slid to
/// its place) keeps it once the slide ends, while the ended track is
/// still bound: the shader, handed the slide's id, would draw the node
/// at its parent's origin instead.
#[test]
fn an_ended_transition_leaves_the_node_on_its_own_transform_on_the_gpu() {
    let mut scene = UiScene::new();
    let mut accent = node(1, None, &[]);
    let rest = PaintTransform {
        f: 100.0,
        ..PaintTransform::default()
    };
    Arc::make_mut(&mut accent.source_style.layout)
        .transforms
        .transform = Some(rest);
    let slide = transform_track(7, 1, 0, 180, PaintTransform::default(), rest);
    // Extracted mid-slide, as the runtime does: the binding outlives the
    // slide until the node extracts again.
    accent.compositor.bindings = vec![slide.id];
    scene.apply_delta([accent], []);
    let mut descriptors = MotionDescriptorStore::new();
    descriptors.bind(&slide).expect("descriptor slot");
    let mut store = PresentationStore::new();
    store.insert(slide, MotionValue::Transform(PaintTransform::default()));

    scene.apply_presentation(&store, Duration::from_millis(90), Some(&descriptors));
    let midway = gpu_drawn_y(&scene, &descriptors, id(1));
    assert!(
        midway > 1.0 && midway < 99.0,
        "midway through the slide: {midway}"
    );

    for after in [180, 200, 260] {
        scene.apply_presentation(&store, Duration::from_millis(after), Some(&descriptors));
        let drawn = gpu_drawn_y(&scene, &descriptors, id(1));
        assert!(
            (drawn - 100.0).abs() < 0.5,
            "{after} ms: drawn at {drawn}, not on its own transform"
        );
    }
}

fn filter_track(
    track: u64,
    target: u64,
    duration_ms: u64,
    from: ColorFilter,
    to: ColorFilter,
) -> MotionTrack {
    let mut track = MotionTrack::transition(
        MotionTrackId::new(track).unwrap(),
        MotionTargetId::new(target).unwrap(),
        AnimatableProperty::Filter,
        MotionValue::Filter(from.into()),
        MotionValue::Filter(to.into()),
        MotionTiming::new(
            Duration::ZERO,
            Duration::from_millis(duration_ms),
            Duration::from_millis(16),
        ),
        MotionCurve::Easing(Easing::Linear),
        AnimationPlayback::default(),
    );
    track.playback.fill_mode = nana_ui_core::motion::AnimationFillMode::Forwards;
    track
}

fn dimmed() -> ColorFilter {
    ColorFilter {
        brightness: 0.5,
        blur_radius: 4.0,
        ..ColorFilter::default()
    }
}

fn quad_filter(scene: &UiScene, node: u64) -> Option<ColorFilter> {
    scene
        .primitives()
        .find_map(|primitive| match &primitive.kind {
            crate::ScenePrimitiveKind::Quad { surface, .. } if primitive.node == id(node) => {
                Some(surface.filter)
            }
            _ => None,
        })
        .flatten()
}

/// Issue #312: a group's filter is the compositor's sample at `now`. Each
/// sample changes the group uniform only: no primitive is rebuilt, the
/// logical style keeps no filter, and removing the track restores it.
#[test]
fn a_presented_filter_isolates_its_group_and_samples_without_rebuilding() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[2]), node(2, Some(1), &[])], []);
    let mut store = PresentationStore::new();
    let track = filter_track(1, 1, 100, ColorFilter::default(), dimmed());
    store.insert(track, MotionValue::Filter(ColorFilter::default().into()));
    scene.apply_presentation(&store, Duration::ZERO, None);
    let revisions: Vec<_> = scene
        .primitives()
        .map(|p| (p.id, scene.draw_primitive(p.id).unwrap().revision))
        .collect();
    let mut epoch = scene.presentation_revision();
    for ms in [8, 16, 50, 100, 140] {
        scene.apply_presentation(&store, Duration::from_millis(ms), None);
        let progress = (ms as f32 / 100.0).min(1.0);
        let groups = scene.opacity_groups(id(2));
        assert_eq!(groups.len(), 1, "{ms} ms");
        assert_eq!(groups[0].node, id(1));
        assert!((groups[0].filter.brightness - (1.0 - 0.5 * progress)).abs() < 1e-5);
        assert!((groups[0].filter.blur_radius - 4.0 * progress).abs() < 1e-5);
        assert_eq!(
            revisions,
            scene
                .primitives()
                .map(|p| (p.id, scene.draw_primitive(p.id).unwrap().revision))
                .collect::<Vec<_>>(),
            "{ms} ms: a sample rebuilt primitives"
        );
        assert_eq!(scene.nodes[&id(1)].source_style.layout.paint.filter, None);
        if ms <= 100 {
            assert!(
                scene.presentation_revision() > epoch,
                "{ms} ms: uniform not new"
            );
        }
        epoch = scene.presentation_revision();
    }
    // The held end samples the same value: nothing left to tick.
    assert!(!scene.compositor_needs_tick());
    scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(400), None);
    assert!(scene.opacity_groups(id(2)).is_empty());
}

/// A leaf's own filter is baked into its quad at extraction. While a
/// track presents the filter, the group composites the sample and the
/// quad draws unfiltered, so the filter applies once.
#[test]
fn a_presented_filter_on_a_leaf_replaces_its_quads_own_filter() {
    let mut leaf = node(1, None, &[]);
    let mut style = (*leaf.source_style.layout).clone();
    style.paint.filter = Some(ColorFilter {
        brightness: 0.8,
        ..ColorFilter::default()
    });
    leaf.source_style.layout = Arc::new(style);
    let mut scene = UiScene::new();
    scene.apply_delta([leaf], []);
    assert_eq!(quad_filter(&scene, 1).map(|f| f.brightness), Some(0.8));
    assert!(scene.opacity_groups(id(1)).is_empty());

    let mut store = PresentationStore::new();
    let logical = ColorFilter {
        brightness: 0.8,
        ..ColorFilter::default()
    };
    store.insert(
        filter_track(1, 1, 100, logical, dimmed()),
        MotionValue::Filter(logical.into()),
    );
    scene.apply_presentation(&store, Duration::from_millis(50), None);
    assert_eq!(quad_filter(&scene, 1), None);
    let groups = scene.opacity_groups(id(1));
    assert_eq!(groups.len(), 1);
    assert!((groups[0].filter.brightness - 0.65).abs() < 1e-5);

    scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(60), None);
    assert!(scene.opacity_groups(id(1)).is_empty());
    assert_eq!(quad_filter(&scene, 1).map(|f| f.brightness), Some(0.8));
}

/// Issue #324: a chain composites at most four non-identity filters. The
/// fifth group keeps its opacity and its subtree but filters nothing,
/// and groups that only fade do not count.
#[test]
fn a_fifth_filter_on_one_ancestor_chain_stays_identity() {
    let filtered = ColorFilter {
        brightness: 0.9,
        ..ColorFilter::default()
    };
    // 1 fades, 2 filters, 3 fades, 4–7 filter; 8 is the leaf.
    let nodes = (1..=8u64).map(|n| {
        let parent = (n > 1).then(|| n - 1);
        let children: Vec<u64> = if n < 8 { vec![n + 1] } else { vec![] };
        let mut extracted = node(n, parent, &children);
        let mut style = (*extracted.source_style.layout).clone();
        match n {
            1 | 3 => style.opacity = Some(0.5),
            2 | 4..=7 => {
                style.paint.filter = Some(filtered);
                if n == 7 {
                    style.opacity = Some(0.5);
                }
            }
            _ => {}
        }
        extracted.source_style.layout = Arc::new(style);
        extracted
    });
    let mut scene = UiScene::new();
    scene.apply_delta(nodes.collect::<Vec<_>>(), []);
    let groups = scene.opacity_groups(id(8));
    let nodes: Vec<_> = groups.iter().map(|group| group.node.get()).collect();
    assert_eq!(nodes, [1, 2, 3, 4, 5, 6, 7], "every group stays");
    let filtering: Vec<_> = groups
        .iter()
        .filter(|group| !group.filter.is_identity())
        .map(|group| group.node.get())
        .collect();
    assert_eq!(filtering, [2, 4, 5, 6]);
    assert_eq!(groups[6].opacity, 0.5, "the fifth keeps its own opacity");
    assert!(groups[0].filter.is_identity() && groups[2].filter.is_identity());
    // Asked again (per primitive, per frame), it is reported once.
    assert!(scene.filter_depth_reported.lock().unwrap().contains(&id(7)));
    let _ = scene.opacity_groups(id(8));
    assert_eq!(scene.filter_depth_reported.lock().unwrap().len(), 1);
}

fn shuttered(shutter: f32) -> ExtractedNode {
    let mut leaf = node(1, None, &[]);
    let mut style = (*leaf.source_style.layout).clone();
    style.paint.motion_shutter = shutter;
    leaf.source_style.layout = Arc::new(style);
    leaf
}

fn streak_at(shutter: f32, track: MotionTrack, interval_ms: u64, now_ms: u64) -> [f32; 2] {
    let mut scene = UiScene::new();
    scene.apply_delta([shuttered(shutter)], []);
    scene.set_presentation_frame_interval(Duration::from_millis(interval_ms));
    let mut store = PresentationStore::new();
    store.insert(track, MotionValue::Transform(PaintTransform::default()));
    scene.apply_presentation(&store, Duration::from_millis(now_ms), None);
    let groups = scene.opacity_groups(id(1));
    groups
        .last()
        .map_or([0.0, 0.0], |group| group.motion_streak)
}

fn slide(duration_ms: u64, to_x: f32) -> MotionTrack {
    let mut track = transform_track(
        1,
        1,
        0,
        duration_ms,
        PaintTransform::default(),
        PaintTransform {
            e: to_x,
            ..PaintTransform::default()
        },
    );
    track.playback.fill_mode = nana_ui_core::motion::AnimationFillMode::Forwards;
    track
}

/// Issue #323: the streak is the group's own transform velocity at `now`
/// times the exposure, which is at most one frame interval; a cut has no
/// velocity, and a streak longer than 64 px is cut to 64.
#[test]
fn a_shutter_streak_follows_velocity_and_stays_bounded() {
    // 200 px/s for a 100 ms frame: 20 px, pointing back where it came from.
    let streak = streak_at(1.0, slide(1_000, 200.0), 100, 500);
    assert!(
        (streak[0] + 20.0).abs() < 0.05 && streak[1].abs() < 1e-3,
        "{streak:?}"
    );
    // Half a shutter, half the streak; past 1, one frame interval.
    let half = streak_at(0.5, slide(1_000, 200.0), 100, 500);
    assert!((half[0] + 10.0).abs() < 0.05, "{half:?}");
    assert_eq!(streak_at(5.0, slide(1_000, 200.0), 100, 500), streak);
    // A closed shutter has no streak, and no group for it.
    assert_eq!(streak_at(0.0, slide(1_000, 200.0), 100, 500), [0.0, 0.0]);
    // A hard cut moves 500 px in no time: velocity 0, no streak.
    assert_eq!(streak_at(1.0, slide(0, 500.0), 100, 50), [0.0, 0.0]);
    // 10 000 px/s would streak 1 000 px: cut to 64.
    let fast = streak_at(1.0, slide(1_000, 10_000.0), 100, 500);
    assert!((fast[0].hypot(fast[1]) - nana_ui_core::MAX_MOTION_STREAK).abs() < 0.05);
}

/// An open shutter isolates its node while a transform applies, and
/// changes nothing the hit index or layout reads.
#[test]
fn an_open_shutter_changes_paint_only() {
    let mut scene = UiScene::new();
    scene.apply_delta([shuttered(1.0)], []);
    let mut store = PresentationStore::new();
    store.insert(
        slide(1_000, 200.0),
        MotionValue::Transform(PaintTransform::default()),
    );
    scene.apply_presentation(&store, Duration::from_millis(500), None);
    assert_eq!(scene.opacity_groups(id(1)).len(), 1);
    assert_eq!(scene.nodes[&id(1)].layout.x, 0.0, "the box is not moved");
    scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(600), None);
    assert!(scene.opacity_groups(id(1)).is_empty());
}

#[test]
fn derived_visibility_shares_arc_and_pure_paint_delta_keeps_the_tables() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[2]), node(2, Some(1), &[])], []);
    let _ = scene
        .visible_operations(crate::SceneRect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        })
        .expect("visibility index");
    let vis_a = scene.derived_visibility().expect("visibility arc");
    let vis_b = scene.derived_visibility().expect("visibility arc");
    assert!(Arc::ptr_eq(&vis_a, &vis_b));
    drop(vis_a);
    drop(vis_b);

    let mark = scene.change_mark();
    let proj_before = scene.derived_projection();

    let mut recolored = node(2, Some(1), &[]);
    Arc::make_mut(&mut recolored.style).background = Some([0.9, 0.1, 0.2, 1.0]);
    scene.apply_delta([recolored], []);

    // Drawn anew, with nothing said that the tables read.
    let told = scene.change_mark().changes_since(&mark);
    assert!(told.intersects(crate::SceneChanges::DRAWN));
    assert!(
        !told
            .set()
            .intersects(super::super::change::reads::PROJECTION_TABLES),
        "{:?}",
        told.set()
    );
    assert!(Arc::ptr_eq(&proj_before, &scene.derived_projection()));
}

#[test]
fn group_membership_change_is_published_once_and_rebuilds_consistent_visibility() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[2]), node(2, Some(1), &[])], []);
    let _ = scene
        .visible_operations(crate::SceneRect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        })
        .expect("visibility index");
    let published = super::super::change::ChangeSet::PRESENTED
        .or(super::super::change::ChangeSet::PRESENTED_PROJECTION);
    let before = (scene.change_revision(), scene.change_mark());

    let mut track = MotionTrack::transition(
        nana_ui_core::motion::MotionTrackId::new(9).unwrap(),
        nana_ui_core::motion::MotionTargetId::new(1).unwrap(),
        AnimatableProperty::Opacity,
        MotionValue::Scalar(1.0),
        MotionValue::Scalar(0.5),
        MotionTiming::new(
            Duration::ZERO,
            Duration::from_millis(100),
            Duration::from_millis(16),
        ),
        MotionCurve::Easing(Easing::Linear),
        AnimationPlayback::default(),
    );
    track.playback.fill_mode = nana_ui_core::motion::AnimationFillMode::Forwards;
    let mut store = PresentationStore::new();
    store.insert(track, MotionValue::Scalar(1.0));

    // Crossing promotion hold while changing opacity group membership.
    scene.apply_presentation(&store, Duration::from_millis(0), None);
    let pending = (scene.change_revision(), scene.change_mark());
    assert_eq!(pending.0, before.0 + 1);
    assert_eq!(pending.1.changes_since(&before.1).set(), published);

    scene.apply_presentation(&store, Duration::from_millis(16), None);
    assert_eq!(scene.change_revision(), pending.0 + 1);
    assert_eq!(
        scene.change_mark().changes_since(&pending.1).set(),
        published
    );
    let vis = scene.derived_visibility().expect("visibility retained");
    assert_eq!(
        vis.visible(crate::SceneRect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        })
        .len(),
        2
    );
}

#[test]
fn compositor_needs_presentation_detects_backward_seek_past_forwards_end() {
    let mut scene = UiScene::new();
    scene.apply_delta([node(1, None, &[])], []);

    let mut track = opacity_track(11, 1, 0, 100, 0.0, 1.0);
    track.playback.fill_mode = nana_ui_core::motion::AnimationFillMode::Forwards;
    let mut store = PresentationStore::new();
    store.insert(track, MotionValue::Scalar(0.0));

    // Sample past t_end so `Forwards` completes at t = 120 ms.
    scene.apply_presentation(&store, Duration::from_millis(120), None);
    assert!(
        !scene.compositor_needs_presentation(&store, Duration::from_millis(120), None),
        "at same timestamp past Forwards t_end, no presentation update is needed"
    );
    // Seeking backward to t = 50 ms must report `true` even though no track is actively running at t=120.
    assert!(
        scene.compositor_needs_presentation(&store, Duration::from_millis(50), None),
        "backward seek must trigger apply_presentation so scene returns to t = 50 ms sample"
    );
}

#[test]
fn fill_mode_none_and_backwards_advance_past_end_and_demote() {
    use nana_ui_core::motion::{AnimationFillMode, MotionDescriptorStore};

    for fill_mode in [AnimationFillMode::None, AnimationFillMode::Backwards] {
        for duration_ms in [100u64, 0u64] {
            // 1) PresentationStore path
            let mut scene = UiScene::new();
            scene.apply_delta([node(1, None, &[])], []);
            let mut track = opacity_track(12, 1, 0, duration_ms, 0.25, 0.75);
            track.playback.fill_mode = fill_mode;
            let mut store = PresentationStore::new();
            store.insert(track.clone(), MotionValue::Scalar(0.25));

            let end = Duration::from_millis(duration_ms);
            scene.apply_presentation(&store, end, None);
            assert!(
                (scene.compositor_paint_opacity(id(1), 1.0) - 0.75).abs() < 1e-4,
                "at now == end, overlay applies ({fill_mode:?}, {duration_ms}ms)"
            );
            assert!(
                scene.compositor_needs_tick(),
                "at now == end, non-forwards track must stay live so now > end clears it ({fill_mode:?}, {duration_ms}ms)"
            );
            assert!(scene.compositor_needs_presentation(
                &store,
                end + Duration::from_millis(1),
                None
            ));

            // Advance past end -> overlay clears and layer demotes.
            scene.apply_presentation(&store, end + Duration::from_millis(1), None);
            assert!(
                (scene.compositor_paint_opacity(id(1), 1.0) - 1.0).abs() < 1e-4,
                "after now > end, overlay must clear to base opacity ({fill_mode:?}, {duration_ms}ms)"
            );
            scene.apply_presentation(
                &store,
                end + Duration::from_millis(1) + LAYER_DEMOTE_HOLD,
                None,
            );
            assert!(
                scene.compositor_layer(id(1)).is_none(),
                "layer must demote after now > end ({fill_mode:?}, {duration_ms}ms)"
            );
            assert!(!scene.compositor_needs_tick());

            // 2) MotionDescriptorStore path (extracted bindings without store overlay)
            let mut desc_scene = UiScene::new();
            let mut n = node(1, None, &[]);
            n.compositor.bindings.push(track.id);
            desc_scene.apply_delta([n], []);
            let mut descriptors = MotionDescriptorStore::new();
            descriptors.bind(&track).unwrap();
            desc_scene.request_compositor_layer(id(1));
            let empty_store = PresentationStore::new();
            // Settle promotion hold before testing `now == end` and `now > end` for non-zero tracks,
            // and verify `motion_live` directly for both 100ms and 0ms tracks.
            desc_scene.apply_presentation(&empty_store, Duration::ZERO, Some(&descriptors));
            if duration_ms >= 20 {
                desc_scene.apply_presentation(&empty_store, LAYER_PROMOTE_HOLD, Some(&descriptors));
            }

            desc_scene.apply_presentation(&empty_store, end, Some(&descriptors));
            assert!(
                desc_scene.compositor.motion_live,
                "descriptor path at now == end must keep motion_live true ({fill_mode:?}, {duration_ms}ms)"
            );
            assert!(desc_scene.compositor_needs_tick());
            desc_scene.apply_presentation(
                &empty_store,
                end + Duration::from_millis(1),
                Some(&descriptors),
            );
            assert_eq!(
                desc_scene.gpu_motion_id_for(id(1), 1),
                0,
                "descriptor binding must drop gpu id once now > end ({fill_mode:?}, {duration_ms}ms)"
            );
            assert!(
                !desc_scene.compositor.motion_live,
                "descriptor path after now > end must clear motion_live ({fill_mode:?}, {duration_ms}ms)"
            );
        }
    }

    // Settled Spring track with default FillMode::None must NOT stay live forever.
    let mut spring_scene = UiScene::new();
    spring_scene.apply_delta([node(1, None, &[])], []);
    let mut spring = MotionTrack::transition(
        MotionTrackId::new(99).unwrap(),
        MotionTargetId::new(1).unwrap(),
        AnimatableProperty::Opacity,
        MotionValue::Scalar(0.0),
        MotionValue::Scalar(1.0),
        MotionTiming::new(
            Duration::ZERO,
            Duration::from_millis(16),
            Duration::from_millis(16),
        ),
        MotionCurve::Spring(nana_ui_core::motion::SpringParams::new(170.0, 26.0, 1.0)),
        AnimationPlayback::default(),
    );
    spring.playback.fill_mode = AnimationFillMode::None;
    let mut store = PresentationStore::new();
    store.insert(spring, MotionValue::Scalar(0.0));
    spring_scene.apply_presentation(&store, Duration::from_secs(10), None);
    assert!(
        !spring_scene.compositor_needs_tick(),
        "settled physics curve must stop ticking even with FillMode::None"
    );
}

#[test]
fn backward_seek_with_live_glyph_or_gpu_payload_bumps_presentation_epoch_and_invalidates_damage() {
    // 1) glyph_live
    let mut glyph_scene = UiScene::new();
    glyph_scene.apply_delta([node(1, None, &[])], []);
    glyph_scene
        .glyph_live
        .insert(id(1), Some(Duration::from_millis(200)));
    let store = PresentationStore::new();
    glyph_scene.apply_presentation(&store, Duration::from_millis(500), None);
    let epoch_at_500 = glyph_scene.presentation_revision();
    let dmg_rev_at_500 = glyph_scene.damage_revision();

    glyph_scene.apply_presentation(&store, Duration::from_millis(100), None);
    assert!(
        glyph_scene.presentation_revision() > epoch_at_500,
        "backward seek onto active glyph_live must bump presentation_epoch"
    );
    assert_eq!(
        glyph_scene.damage_since(glyph_scene.scene_stream_id(), dmg_rev_at_500),
        None,
        "backward seek onto active glyph_live must invalidate_full damage_history"
    );

    // 2) gpu_payload_live
    let mut payload_scene = UiScene::new();
    payload_scene.apply_delta([node(1, None, &[])], []);
    payload_scene
        .gpu_payload_live
        .insert(id(1), Duration::from_millis(200));
    payload_scene.apply_presentation(&store, Duration::from_millis(500), None);
    let payload_epoch = payload_scene.presentation_revision();
    let payload_dmg_rev = payload_scene.damage_revision();

    payload_scene.apply_presentation(&store, Duration::from_millis(100), None);
    assert!(
        payload_scene.presentation_revision() > payload_epoch,
        "backward seek onto active gpu_payload_live must bump presentation_epoch"
    );
    assert_eq!(
        payload_scene.damage_since(payload_scene.scene_stream_id(), payload_dmg_rev),
        None,
        "backward seek onto active gpu_payload_live must invalidate_full damage_history"
    );
}

#[test]
fn settled_forwards_opacity_drops_gpu_motion_and_identity_group() {
    use nana_ui_core::motion::AnimationFillMode;
    use nana_ui_runtime::{AnimationId, AnimationSpec, DocumentId, MutationQueue, UiWorld};

    let check = |target_opacity: f32, expect_identity: bool| {
        let parent = id(1);
        let child = id(2);
        let mut world = UiWorld::new();
        let mut queue = MutationQueue::new();
        queue.create(parent, DocumentId::new(1).unwrap(), NodeKind::Document);
        queue.create(
            child,
            DocumentId::new(1).unwrap(),
            NodeKind::Element { tag: "div".into() },
        );
        queue.insert(parent, child, None);
        let mut spec = AnimationSpec::new(
            AnimationId::new(1).unwrap(),
            parent,
            Duration::ZERO,
            Duration::from_millis(200),
            Duration::from_millis(16),
            Easing::Linear,
        )
        .with_property(AnimatableProperty::Opacity)
        .with_range(
            MotionValue::Scalar(0.0),
            MotionTo::Value(MotionValue::Scalar(target_opacity)),
        );
        spec.playback.fill_mode = AnimationFillMode::Forwards;
        queue.start_animation(spec);
        world.commit(queue).unwrap();
        world.advance_animations(Duration::ZERO);

        let mut scene = UiScene::new();
        scene.apply_delta(world.extract_nodes(&[parent, child]), []);
        scene.apply_presentation(
            world.presentation_store(),
            Duration::from_millis(100),
            Some(world.motion_descriptors()),
        );
        assert!(scene.compositor_gpu_motion_active());
        let running_groups = scene.opacity_groups(child);
        assert_eq!(running_groups.len(), 1);
        assert_ne!(running_groups[0].opacity_motion_id, 0);
        assert!(!running_groups[0].is_identity());

        world.advance_animations(Duration::from_millis(200));
        scene.apply_presentation(
            world.presentation_store(),
            Duration::from_millis(200),
            Some(world.motion_descriptors()),
        );
        assert!(
            !scene.compositor_gpu_motion_active(),
            "settled forwards opacity must stop GPU motion"
        );
        let settled_groups = scene.opacity_groups(child);
        assert_eq!(settled_groups.len(), 1);
        assert_eq!(settled_groups[0].opacity_motion_id, 0);
        assert!(
            (settled_groups[0].opacity - target_opacity).abs() < 1e-5,
            "expected settled opacity {target_opacity}, got {}",
            settled_groups[0].opacity
        );
        assert_eq!(settled_groups[0].is_identity(), expect_identity);
    };

    check(1.0, true);
    check(0.5, false);
}

/// A store that binds a track again, under the id and in the slot it
/// had, as a track of another property: the layer's binding is the one
/// it was, and the slot it names now samples something else. The
/// motion ids the scene answers are the ones a scene derived afresh
/// answers, and the frame is another to a painter.
#[test]
fn a_track_bound_again_as_another_property_is_presented_from_its_slot_as_that() {
    let mut scene = UiScene::new();
    let mut host = node(1, None, &[]);
    let slide = transform_track(
        7,
        1,
        0,
        180,
        PaintTransform::default(),
        PaintTransform {
            f: 100.0,
            ..PaintTransform::default()
        },
    );
    host.compositor.bindings = vec![slide.id];
    scene.apply_delta([host], []);
    let mut descriptors = MotionDescriptorStore::new();
    descriptors.bind(&slide).expect("descriptor slot");
    scene.request_compositor_layer(id(1));
    let store = PresentationStore::new();
    scene.apply_presentation(&store, Duration::from_millis(20), Some(&descriptors));
    scene.apply_presentation(&store, Duration::from_millis(40), Some(&descriptors));
    let bound = scene.compositor_layer(id(1)).unwrap().bindings.clone();
    assert_eq!(scene.compositor_gpu_motion_ids(id(1)), (1, 0));
    let epochs = (
        scene.presentation_revision(),
        scene.change_stamp(crate::SceneChanges::PROJECTION),
    );

    descriptors
        .bind(&opacity_track(7, 1, 0, 180, 0.0, 1.0))
        .expect("the slot it had");
    scene.apply_presentation(&store, Duration::from_millis(40), Some(&descriptors));
    assert_eq!(scene.compositor_layer(id(1)).unwrap().bindings, bound);
    assert_eq!(scene.compositor_gpu_motion_ids(id(1)), (0, 1));
    assert_ne!(scene.presentation_revision(), epochs.0);
    assert_ne!(
        scene.change_stamp(crate::SceneChanges::PROJECTION),
        epochs.1
    );
    let _ = scene.take_derived();
    assert_eq!(scene.compositor_gpu_motion_ids(id(1)), (0, 1));

    // The same store again, as it is: nothing is presented anew.
    let epochs = (
        scene.presentation_revision(),
        scene.change_stamp(crate::SceneChanges::PROJECTION),
    );
    scene.apply_presentation(&store, Duration::from_millis(40), Some(&descriptors));
    assert_eq!(
        (
            scene.presentation_revision(),
            scene.change_stamp(crate::SceneChanges::PROJECTION)
        ),
        epochs
    );
}

/// A store packed again because another track was bound in it, and
/// again because that one was freed, with the layer's own track in the
/// slot it had as the property it was: the scene holds another pack,
/// and what it derived from the one before says the same of this one.
/// Nothing is presented anew and the projection tables are the ones
/// held.
#[test]
fn a_pack_made_again_with_a_layers_track_where_it_was_presents_nothing_anew() {
    let mut scene = UiScene::new();
    let mut host = node(1, None, &[]);
    let slide = transform_track(
        7,
        1,
        0,
        180,
        PaintTransform::default(),
        PaintTransform {
            f: 100.0,
            ..PaintTransform::default()
        },
    );
    host.compositor.bindings = vec![slide.id];
    scene.apply_delta([host], []);
    let mut descriptors = MotionDescriptorStore::new();
    descriptors.bind(&slide).expect("descriptor slot");
    scene.request_compositor_layer(id(1));
    let store = PresentationStore::new();
    scene.apply_presentation(&store, Duration::from_millis(20), Some(&descriptors));
    scene.apply_presentation(&store, Duration::from_millis(40), Some(&descriptors));
    let bound = scene.compositor_layer(id(1)).unwrap().bindings.clone();
    assert_eq!(scene.compositor_gpu_motion_ids(id(1)), (1, 0));
    let tables = scene.derived_projection();
    let epochs = (
        scene.presentation_revision(),
        scene.change_stamp(crate::SceneChanges::PROJECTION),
    );

    // A track of a target the scene holds no layer for.
    let other = opacity_track(8, 2, 0, 180, 0.0, 1.0);
    let handle = descriptors.bind(&other).expect("another slot");
    let mut packs = vec![scene.compositor.gpu.structure_epoch];
    for freed in [false, true] {
        if freed {
            assert!(descriptors.cancel_handle(handle));
        }
        scene.apply_presentation(&store, Duration::from_millis(40), Some(&descriptors));
        packs.push(scene.compositor.gpu.structure_epoch);
        assert_eq!(scene.compositor_layer(id(1)).unwrap().bindings, bound);
        assert_eq!(scene.compositor_gpu_motion_ids(id(1)), (1, 0));
        assert_eq!(
            (
                scene.presentation_revision(),
                scene.change_stamp(crate::SceneChanges::PROJECTION)
            ),
            epochs
        );
        assert!(Arc::ptr_eq(&tables, &scene.derived_projection()));
    }
    // The pack the scene holds was made again each time.
    assert!(packs[0] != packs[1] && packs[1] != packs[2]);
}

#[test]
fn clip_rect_morph_promotes_with_zero_projection_rebuild_on_steady_frames() {
    let mut scene = UiScene::new();
    let mut container = node(1, None, &[2]);
    {
        let layout = Arc::make_mut(&mut container.source_style.layout);
        layout.overflow_x = nana_ui_core::OverflowSpec::Hidden;
        layout.overflow_y = nana_ui_core::OverflowSpec::Hidden;
    }
    container.layout = LayoutBox {
        x: 10.0,
        y: 10.0,
        width: 100.0,
        height: 32.0,
    };
    let mut child = node(2, Some(1), &[]);
    child.layout = LayoutBox {
        x: 20.0,
        y: 20.0,
        width: 100.0,
        height: 40.0,
    };
    scene.apply_delta([container, child], []);

    let from = ClipRectValue::uniform(0.0, 0.0, 300.0, 120.0, 20.0);
    let to = ClipRectValue::uniform(0.0, 0.0, 100.0, 32.0, 16.0);
    let mut store = PresentationStore::new();
    let mut descriptors = MotionDescriptorStore::new();
    let track = MotionTrack::transition(
        MotionTrackId::new(91).unwrap(),
        MotionTargetId::new(1).unwrap(),
        AnimatableProperty::Clip,
        MotionValue::Clip(from),
        MotionValue::Clip(to),
        MotionTiming::new(
            Duration::ZERO,
            Duration::from_millis(200),
            Duration::from_millis(16),
        ),
        MotionCurve::Easing(Easing::Linear),
        AnimationPlayback {
            fill_mode: nana_ui_core::motion::AnimationFillMode::Backwards,
            ..Default::default()
        },
    );
    descriptors.bind(&track).expect("bind clip descriptor");
    store.insert(track.clone(), MotionValue::Clip(to));

    // Pre-promotion frame (`t = 0`): CPU fallback `clip_bounds` and CPU clip region,
    // and resting `overflow: hidden` static clip (`100x32`) must be suppressed.
    scene.apply_presentation(&store, Duration::ZERO, Some(&descriptors));
    let pre_quad = scene
        .primitives()
        .find(|p| p.node == id(1) && matches!(p.kind, crate::ScenePrimitiveKind::Quad { .. }))
        .cloned()
        .unwrap();
    let pre_encode = scene.compositor_paint_encode(
        pre_quad.node,
        &pre_quad.kind,
        pre_quad.transform,
        pre_quad.opacity,
    );
    assert_eq!(pre_encode.bounds_motion_id, 0);
    assert_eq!(pre_encode.clip_bounds, Some(from));
    let pre_child_id = scene.primitives().find(|p| p.node == id(2)).unwrap().id;
    let pre_child_draw = scene.draw_primitive(pre_child_id).unwrap();
    assert!(
        pre_child_draw
            .clips
            .iter()
            .any(|c| c.motion_id == 0 && (c.bounds.width - 300.0).abs() < 1e-3),
        "pre-promotion descendant must inherit CPU fallback ClipRegion"
    );
    assert!(
        !pre_child_draw
            .clips
            .iter()
            .any(|c| c.motion_id == 0 && (c.bounds.width - 100.0).abs() < 1e-3),
        "static resting overflow_clip_region must be suppressed during active ClipRect morph"
    );

    // Promotion frame (`t = 20ms >= LAYER_PROMOTE_HOLD`): GPU descriptor id assigned.
    scene.apply_presentation(&store, Duration::from_millis(20), Some(&descriptors));
    let post_encode = scene.compositor_paint_encode(
        pre_quad.node,
        &pre_quad.kind,
        pre_quad.transform,
        pre_quad.opacity,
    );
    assert_ne!(post_encode.bounds_motion_id, 0);
    assert_eq!(post_encode.clip_bounds, None);
    let post_child = scene
        .primitives()
        .find(|p| p.node == id(2))
        .cloned()
        .unwrap();
    let post_child_draw = scene.draw_primitive(post_child.id).unwrap();
    assert!(
        post_child_draw
            .clips
            .iter()
            .any(|c| c.motion_id == post_encode.bounds_motion_id),
        "promoted descendant must carry container's GPU clip motion_id"
    );
    assert!(
        !post_child_draw
            .clips
            .iter()
            .any(|c| c.motion_id == 0 && (c.bounds.width - 100.0).abs() < 1e-3),
        "static resting overflow_clip_region must remain suppressed while GPU clip morph is active"
    );

    // Steady mid-animation frames must NOT invalidate projection tables.
    let tables = scene.derived_projection();
    let epochs = (
        scene.presentation_revision(),
        scene.change_stamp(crate::SceneChanges::PROJECTION),
    );
    for ms in [36, 52, 84, 120] {
        scene.apply_presentation(&store, Duration::from_millis(ms), Some(&descriptors));
        assert_eq!(
            (
                scene.presentation_revision(),
                scene.change_stamp(crate::SceneChanges::PROJECTION)
            ),
            epochs,
            "steady GPU clip morph frame at {ms}ms must not restart presentation"
        );
        assert!(Arc::ptr_eq(&tables, &scene.derived_projection()));
    }

    // After completion + demotion hold, static `overflow: hidden` clip resumes.
    store = PresentationStore::new();
    scene.apply_presentation(&store, Duration::from_millis(220), Some(&descriptors));
    scene.apply_presentation(&store, Duration::from_millis(450), Some(&descriptors));
    let done_child = scene.primitives().find(|p| p.node == id(2)).unwrap();
    let done_child_draw = scene.draw_primitive(done_child.id).unwrap();
    assert!(
        done_child_draw
            .clips
            .iter()
            .any(|c| c.motion_id == 0 && (c.bounds.width - 100.0).abs() < 1e-3),
        "static overflow_clip_region must resume once ClipRect morph finishes and demotes"
    );

    // Legacy scalar `AnimatableProperty::Clip` stays excluded from GPU clip_bounds.
    let scalar_track = MotionTrack::transition(
        MotionTrackId::new(92).unwrap(),
        MotionTargetId::new(2).unwrap(),
        AnimatableProperty::Clip,
        MotionValue::Scalar(0.0),
        MotionValue::Scalar(1.0),
        MotionTiming::new(
            Duration::ZERO,
            Duration::from_millis(100),
            Duration::from_millis(16),
        ),
        MotionCurve::Easing(Easing::Linear),
        AnimationPlayback::default(),
    );
    descriptors.bind(&scalar_track).expect("bind scalar clip");
    store.insert(scalar_track, MotionValue::Scalar(1.0));
    scene.apply_presentation(&store, Duration::from_millis(20), Some(&descriptors));
    scene.apply_presentation(&store, Duration::from_millis(40), Some(&descriptors));
    let child_encode = scene.compositor_paint_encode(
        post_child.node,
        &post_child.kind,
        post_child.transform,
        post_child.opacity,
    );
    assert_eq!(child_encode.bounds_motion_id, 0);
    assert_eq!(child_encode.clip_bounds, None);
}
