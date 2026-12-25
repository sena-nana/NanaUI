//! Runtime `UiWorld` + compositor handoff contract tests moved from `nana-ui-scene`.

use std::sync::Arc;
use std::time::Duration;

use nana_ui::scene::{LAYER_PROMOTE_HOLD, UiScene};
use nana_ui_core::LayoutStyle;
use nana_ui_core::motion::{AnimatableProperty, Easing, MotionHandle, MotionTo, MotionValue};
use nana_ui_runtime::{ComputedStyle, LayoutBox, NodeKind, StableNodeId};

fn id(value: u64) -> StableNodeId {
    StableNodeId::new(value).unwrap()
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
            nana_ui::scene::ScenePrimitiveKind::Text { .. } => {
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
            nana_ui::scene::ScenePrimitiveKind::Quad { .. } => {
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
        if let nana_ui::scene::ScenePrimitiveKind::Path { .. } = &draw.kind {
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
