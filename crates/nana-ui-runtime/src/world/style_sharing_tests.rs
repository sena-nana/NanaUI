use super::*;

#[test]
fn shared_inherited_styles_keep_local_overrides_and_old_snapshots_immutable() {
    let mut world = UiWorld::new();
    let document = DocumentId::new(1).unwrap();
    let id = |value| StableNodeId::new(value).unwrap();
    let mut queue = MutationQueue::new();
    for value in 1..=1000 {
        queue.create(id(value), document, NodeKind::Element { tag: "div".into() });
        if value > 1 {
            queue.insert(id(1), id(value), None);
        }
    }
    queue.set_style(
        id(1),
        NodeStyle {
            layout: Arc::new(LayoutStyle {
                font_size: Some(18.0),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    world.commit(queue).unwrap();
    let work = world.take_system_work();
    world.resolve_styles(&work.style).unwrap();
    let snapshot = Arc::clone(&world.record(id(1)).resolved.0);
    for value in 2..=1000 {
        assert!(Arc::ptr_eq(&snapshot, &world.record(id(value)).resolved.0));
    }
    let mut queue = MutationQueue::new();
    queue.set_style(
        id(2),
        NodeStyle {
            layout: Arc::new(LayoutStyle::default().color([1.0, 0.0, 0.0, 1.0])),
            ..Default::default()
        },
    );
    queue.set_style(
        id(1),
        NodeStyle {
            layout: Arc::new(LayoutStyle {
                font_size: Some(20.0),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    world.commit(queue).unwrap();
    let work = world.take_system_work();
    world.resolve_styles(&work.style).unwrap();
    assert_eq!(snapshot.font_size, 18.0);
    assert_ne!(snapshot.color, Some([1.0, 0.0, 0.0, 1.0]));
    assert_eq!(world.computed_style(id(2)).unwrap().font_size, 20.0);
    assert_eq!(
        world.computed_style(id(2)).unwrap().color,
        Some([1.0, 0.0, 0.0, 1.0])
    );
    assert!(!Arc::ptr_eq(
        &world.record(id(1)).resolved.0,
        &world.record(id(2)).resolved.0
    ));
    for value in 3..=1000 {
        assert!(Arc::ptr_eq(
            &world.record(id(1)).resolved.0,
            &world.record(id(value)).resolved.0
        ));
    }
}

#[test]
fn authoring_paint_metadata_follows_inheritance_priority() {
    let mut world = UiWorld::new();
    let document = DocumentId::new(1).unwrap();
    let parent = StableNodeId::new(1).unwrap();
    let child = StableNodeId::new(2).unwrap();
    let authoring = nana_ui_core::PaintColor::Oklch {
        l: 0.62,
        c: 0.18,
        h: Some(280.0),
        alpha: 1.0,
    };
    let mut queue = MutationQueue::new();
    queue.create(parent, document, NodeKind::Element { tag: "div".into() });
    queue.create(child, document, NodeKind::Element { tag: "span".into() });
    queue.insert(parent, child, None);
    queue.set_style(
        parent,
        NodeStyle {
            layout: Arc::new(LayoutStyle {
                paint_colors: nana_ui_core::PaintColorSlots {
                    color: Some(authoring),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    world.commit(queue).unwrap();
    let work = world.take_system_work();
    world.resolve_styles(&work.style).unwrap();
    assert_eq!(
        world.computed_style(child).unwrap().paint_colors.color,
        Some(authoring)
    );

    let mut queue = MutationQueue::new();
    queue.set_style(
        child,
        NodeStyle {
            layout: Arc::new(LayoutStyle::default().color([1.0, 0.0, 0.0, 1.0])),
            ..Default::default()
        },
    );
    world.commit(queue).unwrap();
    let work = world.take_system_work();
    world.resolve_styles(&work.style).unwrap();
    assert_eq!(
        world.computed_style(child).unwrap().paint_colors.color,
        Some(nana_ui_core::PaintColor::srgb([1.0, 0.0, 0.0, 1.0]))
    );
}

#[cfg(feature = "benchmark")]
#[test]
fn paired_style_control_produces_identical_resolved_values() {
    let mut outputs = Vec::new();
    for shared in [false, true] {
        let mut world = UiWorld::new();
        let document = DocumentId::new(1).unwrap();
        let id = |value| StableNodeId::new(value).unwrap();
        let mut queue = MutationQueue::new();
        for value in 1..=1000 {
            queue.create(id(value), document, NodeKind::Element { tag: "div".into() });
            if value > 1 {
                queue.insert(id(value / 2), id(value), None);
            }
            if value % 7 == 0 {
                queue.set_style(
                    id(value),
                    NodeStyle {
                        layout: Arc::new(LayoutStyle {
                            font_size: Some(18.0),
                            paint_colors: nana_ui_core::PaintColorSlots {
                                color: Some(nana_ui_core::PaintColor::srgb([0.2, 0.3, 0.4, 1.0])),
                                ..Default::default()
                            }
                            .into(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                );
            } else if value % 5 == 0 {
                queue.set_style(
                    id(value),
                    NodeStyle {
                        layout: Arc::new(LayoutStyle {
                            paint_colors: nana_ui_core::PaintColorSlots {
                                background: Some(nana_ui_core::PaintColor::srgb([
                                    0.1, 0.2, 0.3, 1.0,
                                ])),
                                border: Some(nana_ui_core::PaintColor::srgb([0.4, 0.5, 0.6, 1.0])),
                                ..Default::default()
                            }
                            .into(),
                            gap: Some(crate::LengthSpec::Px(8.0)),
                            padding: Some(crate::LengthSpec::Px(12.0)),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                );
            }
        }
        world.commit(queue).unwrap();
        let work = world.take_system_work();
        if shared {
            world.resolve_styles(&work.style).unwrap();
        } else {
            world
                .benchmark_resolve_styles_unshared(&work.style)
                .unwrap();
        }
        outputs.push(
            (1..=1000)
                .map(|value| world.computed_style(id(value)).unwrap().clone())
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(outputs[0], outputs[1]);
}

#[test]
fn plain_subtrees_share_computed_styles_when_sibling_visuals_or_overlays_exist() {
    let mut ctx = crate::AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let root = ctx
        .create_component(document, crate::Stack::column(0.0))
        .unwrap();
    let button = ctx
        .create_detached_component(document, crate::Button::new("Action"))
        .unwrap();
    ctx.append_child(root, button).unwrap();
    let overlay_host = ctx
        .create_detached_component(document, crate::OverlayHost::new())
        .unwrap();
    ctx.append_child(root, overlay_host).unwrap();

    let branch = ctx
        .create_detached_component(document, crate::Stack::column(0.0))
        .unwrap();
    ctx.append_child(root, branch).unwrap();
    let leaf = ctx
        .create_detached_component(document, crate::Text::new("shared"))
        .unwrap();
    ctx.append_child(branch, leaf).unwrap();

    let mut shaper = crate::world::reflow_oracle::bundled_face_shaper();
    crate::world::reflow_oracle::product_frame(
        &mut ctx,
        document,
        crate::LayoutViewport::new(640.0, 480.0),
        &mut shaper,
    );

    assert!(
        Arc::ptr_eq(
            &ctx.world().record(root.stable_id()).resolved.0,
            &ctx.world().record(branch.stable_id()).resolved.0,
        ),
        "plain Stack must share parent's Arc<ComputedStyle> even with Button + OverlayHost in the world"
    );
    assert!(
        Arc::ptr_eq(
            &ctx.world().record(branch.stable_id()).resolved.0,
            &ctx.world().record(leaf.stable_id()).resolved.0,
        ),
        "plain Text must share parent's Arc<ComputedStyle> even with Button + OverlayHost in the world"
    );
}

#[test]
fn children_under_painted_containers_share_inherited_and_unpainted_styles() {
    let mut ctx = crate::AppContext::new();
    let document = DocumentId::new(1).unwrap();
    let root = ctx
        .create_component(document, crate::Stack::column(0.0))
        .unwrap();
    let painted = ctx
        .create_detached_component(
            document,
            crate::Stack::column(6.0)
                .surface(nana_ui_core::SemanticColorRole::Surface)
                .border(nana_ui_core::SemanticColorRole::Border, 1.0)
                .ring(nana_ui_core::SemanticColorRole::Accent, 2.0)
                .padding(12.0)
                .gap(6.0),
        )
        .unwrap();
    ctx.append_child(root, painted).unwrap();

    let row = ctx
        .create_detached_component(
            document,
            crate::Stack::row(8.0).width(crate::LengthSpec::Percent(100.0)),
        )
        .unwrap();
    ctx.append_child(painted, row).unwrap();

    let leaf = ctx
        .create_detached_component(document, crate::Text::new("shared"))
        .unwrap();
    ctx.append_child(row, leaf).unwrap();

    let mut shaper = crate::world::reflow_oracle::bundled_face_shaper();
    crate::world::reflow_oracle::product_frame(
        &mut ctx,
        document,
        crate::LayoutViewport::new(640.0, 480.0),
        &mut shaper,
    );

    let root_style = &ctx.world().record(root.stable_id()).resolved.0;
    let painted_style = &ctx.world().record(painted.stable_id()).resolved.0;
    let row_style = &ctx.world().record(row.stable_id()).resolved.0;
    let leaf_style = &ctx.world().record(leaf.stable_id()).resolved.0;

    assert!(
        Arc::ptr_eq(&root_style.inherited, &painted_style.inherited),
        "painted container must share inherited Arc<InheritedStyle> with unpainted root"
    );
    assert!(
        Arc::ptr_eq(root_style, row_style),
        "unpainted child row under painted container must share unpainted Arc<ComputedStyle> with root"
    );
    assert!(
        Arc::ptr_eq(root_style, leaf_style),
        "leaf Text under painted container must share unpainted Arc<ComputedStyle> with root"
    );
}
