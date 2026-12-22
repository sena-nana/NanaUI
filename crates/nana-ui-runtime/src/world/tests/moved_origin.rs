use super::*;
use crate::layout_engine::RetainedLayoutCache;
use crate::{LayoutViewport, RuntimeLayoutEngine};

const ROWS: u64 = 16;

fn row_id(index: u64) -> StableNodeId {
    node(3 + index)
}

fn row_style(height: f32) -> NodeStyle {
    NodeStyle {
        layout: Arc::new(LayoutStyle {
            width: Some(LengthSpec::Px(300.0)),
            height: Some(LengthSpec::Px(height)),
            ..LayoutStyle::default()
        }),
        ..NodeStyle::default()
    }
}

fn commit_layout(
    world: &mut UiWorld,
    retained: &RetainedLayoutCache,
    document: DocumentId,
    layouts: Vec<(StableNodeId, LayoutBox)>,
) {
    let placements: Vec<_> = layouts
        .into_iter()
        .map(|(id, layout)| crate::mutation::LayoutPlacement {
            id,
            layout,
            frame: retained.frame(document, id),
            origin_only: retained.is_origin_only(document, id),
        })
        .collect();
    world
        .commit_with_mount_lifecycle(MutationQueue::new(), &placements)
        .unwrap();
}

fn setup_rows() -> (UiWorld, RetainedLayoutCache, DocumentId, LayoutViewport) {
    let document = document(1);
    let viewport = LayoutViewport::new(300.0, 800.0);
    let mut world = UiWorld::new();
    let mut queue = MutationQueue::new();
    queue.create(node(1), document, NodeKind::Document);
    queue.create(
        node(2),
        document,
        NodeKind::Element {
            tag: "column".into(),
        },
    );
    queue.insert(node(1), node(2), None);
    queue.set_style(
        node(2),
        NodeStyle {
            layout: Arc::new(LayoutStyle {
                width: Some(LengthSpec::Px(300.0)),
                direction: Some(nana_ui_core::FlexDirection::Column),
                ..LayoutStyle::default()
            }),
            ..NodeStyle::default()
        },
    );
    for index in 0..ROWS {
        let row = row_id(index);
        queue.create(row, document, NodeKind::Element { tag: "row".into() });
        queue.insert(node(2), row, None);
        queue.set_style(row, row_style(20.0));
    }
    world.commit(queue).unwrap();
    let _ = world.take_system_work();

    let mut retained = RetainedLayoutCache::default();
    let layouts = RuntimeLayoutEngine
        .layout_document_with_frontier_local(&world, document, viewport, &[], &mut retained, true)
        .unwrap();
    commit_layout(&mut world, &retained, document, layouts);
    let _ = world.take_system_work();
    world.rebuild_hit_test(document);
    (world, retained, document, viewport)
}

fn layout_rows(
    world: &mut UiWorld,
    retained: &mut RetainedLayoutCache,
    document: DocumentId,
    viewport: LayoutViewport,
    work: &SystemWork,
) -> SystemWork {
    let layouts = RuntimeLayoutEngine
        .layout_document_with_frontier_local(
            world,
            document,
            viewport,
            &work.layout_frontier_seeds,
            retained,
            false,
        )
        .unwrap();
    commit_layout(world, retained, document, layouts);
    world.take_system_work()
}

fn apply_origin_runs_to_hit(
    world: &mut UiWorld,
    retained: &RetainedLayoutCache,
    document: DocumentId,
    work: SystemWork,
) -> Vec<StableNodeId> {
    let origin_only: Vec<_> = work.hit_origin_only.clone();
    let runs: Vec<nana_ui_scene_ir::ExtractedMoveRun> = retained
        .origin_runs(document)
        .unwrap_or(&[])
        .iter()
        .map(|run| nana_ui_scene_ir::ExtractedMoveRun {
            id: run.id,
            members: Arc::clone(&run.members),
            delta: run.delta,
        })
        .collect();
    let handled = world.apply_hit_origin_runs(document, &runs, &origin_only);
    let mut dirty = work.input_hit_test;
    dirty.retain(|id| handled.binary_search(id).is_err());
    dirty.sort_unstable();
    dirty.dedup();
    if !dirty.is_empty() {
        assert!(world.rebuild_hit_test_scoped_origin_only(document, &dirty, Some(&origin_only)));
    }
    world.prune_hit_origin_runs(document, &dirty);
    handled
}

#[test]
fn a_layout_pass_marks_a_shifted_sibling_suffix_origin_only() {
    let (mut world, mut retained, document, viewport) = setup_rows();
    let before = world.layout_result(row_id(1)).unwrap();

    let mut edit = MutationQueue::new();
    edit.set_style(row_id(0), row_style(22.0));
    world.commit(edit).unwrap();
    let work = world.take_system_work();
    let layouts = RuntimeLayoutEngine
        .layout_document_with_frontier_local(
            &world,
            document,
            viewport,
            &work.layout_frontier_seeds,
            &mut retained,
            false,
        )
        .unwrap();
    assert_eq!(
        retained.origin_runs(document),
        Some(
            [crate::layout_engine::OriginRun {
                id: 1,
                container: node(2),
                members: (1..ROWS).map(row_id).collect::<Vec<_>>().into(),
                delta: [0.0, 2.0],
            }]
            .as_slice()
        )
    );
    assert!(!retained.is_origin_only(document, row_id(0)));
    for index in 1..ROWS {
        assert!(
            retained.is_origin_only(document, row_id(index)),
            "row {index} moved without changing its own layout"
        );
    }
    commit_layout(&mut world, &retained, document, layouts);
    let after = world.layout_result(row_id(1)).unwrap();
    assert_eq!(after.generation, before.generation);
    assert_eq!(after.bounds.y, before.bounds.y + 2.0);

    for index in 0..ROWS {
        let shift = if index > 0 { 2.0 } else { 0.0 };
        let expected = index as f32 * 20.0 + shift;
        assert_eq!(
            world.nodes().local_layout(row_id(index)).y,
            expected,
            "row {index}"
        );
    }
    let work = world.take_system_work();
    assert_eq!(
        work.hit_origin_only,
        (1..ROWS).map(row_id).collect::<Vec<_>>(),
        "only untouched shifted rows carry the move-only hit evidence"
    );
}

#[test]
fn hit_origin_runs_match_a_cold_rebuild_across_repeated_frames() {
    let (mut world, mut retained, document, viewport) = setup_rows();

    for height in [22.0, 20.0, 24.0] {
        let mut edit = MutationQueue::new();
        edit.set_style(row_id(0), row_style(height));
        world.commit(edit).unwrap();
        let work = world.take_system_work();
        let work = layout_rows(&mut world, &mut retained, document, viewport, &work);
        let handled = apply_origin_runs_to_hit(&mut world, &retained, document, work);
        assert_eq!(
            handled,
            (1..ROWS).map(row_id).collect::<Vec<_>>(),
            "the whole shifted suffix is handled as one hit run"
        );
        assert_eq!(world.hit_origin_run_count(document), 1);
        let held_run_id = 1;
        assert_eq!(
            world.hit_origin_run_parent(document, held_run_id),
            Some(node(2))
        );

        let mut y = 0.0;
        for row in 0..ROWS {
            let row_height = if row == 0 { height } else { 20.0 };
            assert_eq!(
                world.hit_test(document, 10.0, y + row_height * 0.5),
                Some(row_id(row)),
                "row {row} at y {y} after setting height to {height}"
            );
            y += row_height;
        }
        world.check_moved_hit_entries_for_test(document, &handled);

        let mut edit = MutationQueue::new();
        edit.set_style(row_id(0), row_style(height));
        world.commit(edit).unwrap();
        let unchanged = world.take_system_work();
        assert!(unchanged.input_hit_test.is_empty());
        world.prune_hit_origin_runs(document, &[]);
        assert_eq!(world.hit_origin_run_count(document), 1);
        assert_eq!(
            world.hit_origin_run_parent(document, held_run_id),
            Some(node(2))
        );
    }
}

#[test]
fn same_run_updates_in_one_frame_apply_in_order_to_the_hit_index() {
    let (mut world, mut retained, document, viewport) = setup_rows();
    let mut edit = MutationQueue::new();
    edit.set_style(row_id(0), row_style(22.0));
    world.commit(edit).unwrap();
    let work = world.take_system_work();
    let _work = layout_rows(&mut world, &mut retained, document, viewport, &work);
    let first: Vec<_> = retained
        .origin_runs(document)
        .unwrap_or(&[])
        .iter()
        .map(|run| nana_ui_scene_ir::ExtractedMoveRun {
            id: run.id,
            members: Arc::clone(&run.members),
            delta: run.delta,
        })
        .collect();
    assert_eq!(first.len(), 1);

    let mut edit = MutationQueue::new();
    edit.set_style(row_id(0), row_style(24.0));
    world.commit(edit).unwrap();
    let work = world.take_system_work();
    let work = layout_rows(&mut world, &mut retained, document, viewport, &work);
    let mut runs = first;
    runs.extend(
        retained
            .origin_runs(document)
            .unwrap_or(&[])
            .iter()
            .map(|run| nana_ui_scene_ir::ExtractedMoveRun {
                id: run.id,
                members: Arc::clone(&run.members),
                delta: run.delta,
            }),
    );
    let origin_only: Vec<_> = work.hit_origin_only.clone();
    let handled = world.apply_hit_origin_runs(document, &runs, &origin_only);
    assert_eq!(handled.len(), (ROWS - 1) as usize);
    assert_eq!(world.hit_origin_run_count(document), 1);
    world.prune_hit_origin_runs(document, &work.input_hit_test);
    world.check_moved_hit_entries_for_test(document, &handled);

    let mut y = 0.0;
    for row in 0..ROWS {
        let height = if row == 0 { 24.0 } else { 20.0 };
        assert_eq!(
            world.hit_test(document, 10.0, y + height * 0.5),
            Some(row_id(row))
        );
        y += height;
    }
}

#[test]
fn one_hit_run_handle_cannot_name_two_member_snapshots() {
    let (mut world, _retained, document, _viewport) = setup_rows();
    let origin_only: Vec<_> = (0..ROWS).map(row_id).collect();
    let first: Arc<[StableNodeId]> = [row_id(0), row_id(1), row_id(2), row_id(3)].into();
    let second: Arc<[StableNodeId]> = [row_id(0), row_id(1), row_id(2), row_id(4)].into();
    let runs = [
        nana_ui_scene_ir::ExtractedMoveRun {
            id: 5,
            members: first,
            delta: [0.0, 4.0],
        },
        nana_ui_scene_ir::ExtractedMoveRun {
            id: 5,
            members: second,
            delta: [0.0, 4.0],
        },
    ];
    let handled = world.apply_hit_origin_runs(document, &runs, &origin_only);
    assert!(handled.is_empty());
    assert_eq!(world.hit_origin_run_count(document), 0);
    assert_eq!(world.hit_test(document, 10.0, 30.0), Some(row_id(1)));

    let overlapping = [
        nana_ui_scene_ir::ExtractedMoveRun {
            id: 6,
            members: [row_id(0), row_id(1), row_id(2), row_id(3)].into(),
            delta: [0.0, 4.0],
        },
        nana_ui_scene_ir::ExtractedMoveRun {
            id: 7,
            members: [row_id(1), row_id(2), row_id(3), row_id(4)].into(),
            delta: [0.0, 4.0],
        },
    ];
    assert!(
        world
            .apply_hit_origin_runs(document, &overlapping, &origin_only)
            .is_empty()
    );
    assert_eq!(world.hit_test(document, 10.0, 30.0), Some(row_id(1)));

    let duplicate = [nana_ui_scene_ir::ExtractedMoveRun {
        id: 8,
        members: [row_id(0), row_id(0), row_id(1), row_id(2)].into(),
        delta: [0.0, 4.0],
    }];
    assert!(
        world
            .apply_hit_origin_runs(document, &duplicate, &origin_only)
            .is_empty()
    );
    assert_eq!(world.hit_origin_run_count(document), 0);
}

#[test]
fn unsorted_run_members_still_match_origin_evidence() {
    let (mut world, _retained, document, _viewport) = setup_rows();
    let origin_only: Vec<_> = (0..ROWS).map(row_id).collect();
    let members: Arc<[StableNodeId]> = [row_id(5), row_id(1), row_id(4), row_id(2)].into();
    let run = nana_ui_scene_ir::ExtractedMoveRun {
        id: 9,
        members,
        delta: [0.0, 0.0],
    };

    let handled = world.apply_hit_origin_runs(document, &[run], &origin_only);
    assert_eq!(handled, [row_id(1), row_id(2), row_id(4), row_id(5)]);
    assert_eq!(world.hit_origin_run_count(document), 1);
}

#[test]
fn ordinary_hit_work_prunes_the_cached_origin_run() {
    let (mut world, mut retained, document, viewport) = setup_rows();
    let mut edit = MutationQueue::new();
    edit.set_style(row_id(0), row_style(22.0));
    world.commit(edit).unwrap();
    let work = world.take_system_work();
    let work = layout_rows(&mut world, &mut retained, document, viewport, &work);
    let handled = apply_origin_runs_to_hit(&mut world, &retained, document, work);
    assert_eq!(world.hit_origin_run_count(document), 1);

    let mut style = row_style(20.0);
    Arc::make_mut(&mut style.layout).z_index = Some(4);
    let mut edit = MutationQueue::new();
    edit.set_style(row_id(1), style);
    world.commit(edit).unwrap();
    let work = world.take_system_work();
    assert!(
        !work.hit_origin_only.contains(&row_id(1)),
        "a z-index change is not move-only hit evidence"
    );
    assert!(work.input_hit_test.contains(&row_id(1)));
    assert!(world.rebuild_hit_test_scoped_origin_only(document, &work.input_hit_test, Some(&[])));
    world.prune_hit_origin_runs(document, &work.input_hit_test);
    assert_eq!(world.hit_origin_run_count(document), 0);
    world.check_moved_hit_entries_for_test(document, &handled);
}

#[test]
fn an_ancestor_transform_prunes_the_cached_origin_run() {
    let (mut world, mut retained, document, viewport) = setup_rows();
    let mut edit = MutationQueue::new();
    edit.set_style(row_id(0), row_style(22.0));
    world.commit(edit).unwrap();
    let work = world.take_system_work();
    let work = layout_rows(&mut world, &mut retained, document, viewport, &work);
    let handled = apply_origin_runs_to_hit(&mut world, &retained, document, work);
    assert_eq!(world.hit_origin_run_count(document), 1);

    let mut edit = MutationQueue::new();
    let mut style = NodeStyle {
        layout: Arc::new(LayoutStyle {
            width: Some(LengthSpec::Px(300.0)),
            direction: Some(nana_ui_core::FlexDirection::Column),
            ..LayoutStyle::default()
        }),
        ..NodeStyle::default()
    };
    Arc::make_mut(&mut style.layout).transforms.transform = Some(nana_ui_core::PaintTransform {
        e: 7.0,
        f: 3.0,
        ..nana_ui_core::PaintTransform::IDENTITY
    });
    edit.set_style(node(2), style);
    world.commit(edit).unwrap();
    let work = world.take_system_work();
    assert!(world.rebuild_hit_test_scoped_origin_only(document, &work.input_hit_test, Some(&[])));
    world.prune_hit_origin_runs(document, &work.input_hit_test);
    assert_eq!(
        world.hit_origin_run_count(document),
        0,
        "an ancestor transform invalidates a run built in its old space"
    );
    world.check_moved_hit_entries_for_test(document, &handled);
}

#[test]
fn origin_runs_only_accumulate_for_a_consuming_frame_owner() {
    let document = document(1);
    let run = crate::layout_engine::OriginRun {
        id: 11,
        container: node(2),
        members: [row_id(0), row_id(1)].into(),
        delta: [0.0, 2.0],
    };
    let mut world = UiWorld::new();
    world.note_origin_runs(document, std::slice::from_ref(&run), &[9]);
    assert!(world.take_scene_origin_runs(document).0.is_empty());

    world.enable_scene_origin_runs();
    world.note_origin_runs(document, std::slice::from_ref(&run), &[9]);
    let (runs, retired) = world.take_scene_origin_runs(document);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].id, 11);
    assert_eq!(retired, [9]);
}

#[test]
fn removing_a_member_prunes_the_cached_origin_run() {
    let (mut world, mut retained, document, viewport) = setup_rows();
    let mut edit = MutationQueue::new();
    edit.set_style(row_id(0), row_style(22.0));
    world.commit(edit).unwrap();
    let work = world.take_system_work();
    let work = layout_rows(&mut world, &mut retained, document, viewport, &work);
    let handled = apply_origin_runs_to_hit(&mut world, &retained, document, work);
    assert_eq!(world.hit_origin_run_count(document), 1);

    let mut edit = MutationQueue::new();
    edit.detach(row_id(1));
    world.commit(edit).unwrap();
    let work = world.take_system_work();
    assert!(world.rebuild_hit_test_scoped_origin_only(document, &work.input_hit_test, Some(&[])));
    world.prune_hit_origin_runs(document, &work.input_hit_test);
    assert_eq!(
        world.hit_origin_run_count(document),
        0,
        "removing a member retires the cached run"
    );
    world.check_moved_hit_entries_for_test(document, &handled);
}

#[test]
fn frame_writeback_commits_a_shared_origin_run_as_one_unit() {
    let document = document(1);
    let viewport = LayoutViewport::new(300.0, 800.0);
    let mut context = crate::AppContext::new();
    let mut queue = MutationQueue::new();
    queue.create(node(1), document, NodeKind::Document);
    queue.create(
        node(2),
        document,
        NodeKind::Element {
            tag: "column".into(),
        },
    );
    queue.insert(node(1), node(2), None);
    queue.set_style(
        node(2),
        NodeStyle {
            layout: Arc::new(LayoutStyle {
                width: Some(LengthSpec::Px(300.0)),
                direction: Some(nana_ui_core::FlexDirection::Column),
                ..LayoutStyle::default()
            }),
            ..NodeStyle::default()
        },
    );
    for index in 0..ROWS {
        let row = row_id(index);
        queue.create(row, document, NodeKind::Element { tag: "row".into() });
        queue.insert(node(2), row, None);
        queue.set_style(row, row_style(20.0));
    }
    context.commit_mutations(queue).unwrap();
    context.layout_document(document, viewport).unwrap();
    let _ = context.take_system_work();

    let mut edit = MutationQueue::new();
    edit.set_style(row_id(0), row_style(22.0));
    context.commit_mutations(edit).unwrap();
    let work = context.take_system_work();
    assert!(!work.layout_frontier_seeds.is_empty());
    context
        .layout_document_with_frontier(document, viewport, &work.layout_frontier_seeds)
        .unwrap();

    let counters = context.last_work_counters();
    assert_eq!(counters.layout_origin_runs_committed, 1);
    assert_eq!(counters.layout_origin_run_members, (ROWS - 1) as usize);
    assert_eq!(
        counters.layout_placement_records_emitted, 3,
        "only the resized row and the auto-sized ancestors that grew are per-box records"
    );
    for index in 0..ROWS {
        let expected = index as f32 * 20.0 + if index > 0 { 2.0 } else { 0.0 };
        let local = context.world().local_layout_box(row_id(index)).unwrap();
        assert_eq!(local.y.to_bits(), expected.to_bits(), "row {index}");
    }
    // A published result rebuilt before the run still places on the moved
    // box: the result is local, its page origin is read live.
    let moved = context.world().layout_result(row_id(1)).unwrap();
    assert_eq!(moved.bounds.y.to_bits(), 22.0f32.to_bits());

    let work = context.take_system_work();
    assert_eq!(
        work.hit_origin_only,
        (1..ROWS).map(row_id).collect::<Vec<_>>(),
        "run members keep the move-only evidence downstream consumers read"
    );
    for index in 1..ROWS {
        assert!(
            work.input_hit_test.contains(&row_id(index)),
            "run member {index} reaches the hit rebuild"
        );
    }
}

#[test]
fn a_shared_run_handles_stable_ids_beyond_the_dense_range() {
    let document = document(1);
    let viewport = LayoutViewport::new(300.0, 800.0);
    let first_row = (1u64 << 62) + 1;
    let high_node = |index: u64| StableNodeId::new(first_row + index).unwrap();
    let mut context = crate::AppContext::new();
    let mut queue = MutationQueue::new();
    queue.create(node(1), document, NodeKind::Document);
    queue.create(
        node(2),
        document,
        NodeKind::Element {
            tag: "column".into(),
        },
    );
    queue.insert(node(1), node(2), None);
    queue.set_style(
        node(2),
        NodeStyle {
            layout: Arc::new(LayoutStyle {
                width: Some(LengthSpec::Px(300.0)),
                direction: Some(nana_ui_core::FlexDirection::Column),
                ..LayoutStyle::default()
            }),
            ..NodeStyle::default()
        },
    );
    for index in 0..ROWS {
        let row = high_node(index);
        queue.create(row, document, NodeKind::Element { tag: "row".into() });
        queue.insert(node(2), row, None);
        queue.set_style(row, row_style(20.0));
    }
    context.commit_mutations(queue).unwrap();
    context.layout_document(document, viewport).unwrap();
    let _ = context.take_system_work();

    let mut edit = MutationQueue::new();
    edit.set_style(high_node(0), row_style(22.0));
    context.commit_mutations(edit).unwrap();
    let work = context.take_system_work();
    context
        .layout_document_with_frontier(document, viewport, &work.layout_frontier_seeds)
        .unwrap();

    let counters = context.last_work_counters();
    assert_eq!(counters.layout_origin_runs_committed, 1);
    assert_eq!(counters.layout_origin_run_members, (ROWS - 1) as usize);
    for index in 0..ROWS {
        let expected = index as f32 * 20.0 + if index > 0 { 2.0 } else { 0.0 };
        let local = context.world().local_layout_box(high_node(index)).unwrap();
        assert_eq!(local.y.to_bits(), expected.to_bits(), "row {index}");
    }
}

#[test]
fn an_invalid_writeback_batch_leaves_the_world_untouched() {
    let (mut world, _retained, _document, _viewport) = setup_rows();
    let _ = world.take_system_work();
    let generation = world.generation();
    let before: Vec<_> = (0..ROWS)
        .map(|index| world.local_layout_box(row_id(index)).unwrap())
        .collect();
    let delta = [0.0, 2.0];
    let duplicate = crate::layout_engine::OriginRun {
        id: 7,
        container: node(2),
        members: Arc::from(vec![row_id(1), row_id(1)]),
        delta,
    };
    let error = world
        .commit_writeback_with_mount_lifecycle(
            MutationQueue::new(),
            &[],
            std::slice::from_ref(&duplicate),
        )
        .unwrap_err();
    assert!(matches!(error, crate::UiWorldError::InvalidLayout(id) if id == row_id(1)));
    let foreign = crate::layout_engine::OriginRun {
        id: 8,
        container: node(1),
        members: (1..=4).map(row_id).collect::<Vec<_>>().into(),
        delta,
    };
    let error = world
        .commit_writeback_with_mount_lifecycle(
            MutationQueue::new(),
            &[],
            std::slice::from_ref(&foreign),
        )
        .unwrap_err();
    assert!(matches!(error, crate::UiWorldError::InvalidLayout(_)));
    let good = crate::layout_engine::OriginRun {
        id: 9,
        container: node(2),
        members: (1..=4).map(row_id).collect::<Vec<_>>().into(),
        delta,
    };
    let placement = crate::mutation::LayoutPlacement {
        id: row_id(2),
        layout: before[2],
        frame: crate::LayoutFrame::Parent,
        origin_only: true,
    };
    let error = world
        .commit_writeback_with_mount_lifecycle(
            MutationQueue::new(),
            &[placement],
            std::slice::from_ref(&good),
        )
        .unwrap_err();
    assert!(matches!(error, crate::UiWorldError::InvalidLayout(id) if id == row_id(2)));

    assert_eq!(world.generation(), generation);
    for index in 0..ROWS {
        let after = world.local_layout_box(row_id(index)).unwrap();
        assert_eq!(after.x.to_bits(), before[index as usize].x.to_bits());
        assert_eq!(after.y.to_bits(), before[index as usize].y.to_bits());
        assert_eq!(
            after.width.to_bits(),
            before[index as usize].width.to_bits()
        );
        assert_eq!(
            after.height.to_bits(),
            before[index as usize].height.to_bits()
        );
    }
    assert!(world.invalidation.origin_only_hit.is_empty());
}

#[test]
fn a_run_demoted_by_a_moved_member_falls_back_to_per_box_placements() {
    let document = document(1);
    let viewport = LayoutViewport::new(300.0, 800.0);
    let mut context = crate::AppContext::new();
    let mut queue = MutationQueue::new();
    queue.create(node(1), document, NodeKind::Document);
    queue.create(
        node(2),
        document,
        NodeKind::Element {
            tag: "column".into(),
        },
    );
    queue.insert(node(1), node(2), None);
    queue.set_style(
        node(2),
        NodeStyle {
            layout: Arc::new(LayoutStyle {
                width: Some(LengthSpec::Px(300.0)),
                direction: Some(nana_ui_core::FlexDirection::Column),
                ..LayoutStyle::default()
            }),
            ..NodeStyle::default()
        },
    );
    for index in 0..ROWS {
        let row = row_id(index);
        queue.create(row, document, NodeKind::Element { tag: "row".into() });
        queue.insert(node(2), row, None);
        queue.set_style(row, row_style(20.0));
    }
    context.commit_mutations(queue).unwrap();
    context.layout_document(document, viewport).unwrap();
    let _ = context.take_system_work();

    // Move one member's live box away from what the retained pass recorded:
    // the run's exact-sum check now fails for it and the whole run falls
    // back to ordinary per-box placements, with every box still landing on
    // the pass's new geometry.
    context
        .world_mut()
        .nodes
        .set_local_origin(row_id(5), [0.0, 101.0]);
    let mut edit = MutationQueue::new();
    edit.set_style(row_id(0), row_style(22.0));
    context.commit_mutations(edit).unwrap();
    let work = context.take_system_work();
    context
        .layout_document_with_frontier(document, viewport, &work.layout_frontier_seeds)
        .unwrap();

    let counters = context.last_work_counters();
    assert_eq!(counters.layout_origin_runs_committed, 0);
    assert_eq!(
        counters.layout_placement_records_emitted,
        ROWS as usize + 2,
        "all rows, including the run's, fall back to per-box records"
    );
    for index in 0..ROWS {
        let expected = index as f32 * 20.0 + if index > 0 { 2.0 } else { 0.0 };
        let local = context.world().local_layout_box(row_id(index)).unwrap();
        assert_eq!(local.y.to_bits(), expected.to_bits(), "row {index}");
    }
}
