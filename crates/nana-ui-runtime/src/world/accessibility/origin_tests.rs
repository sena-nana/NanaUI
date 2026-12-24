use super::*;
use crate::mutation::LayoutPlacement;
use crate::{AccessibilityState, LayoutBox, LayoutFrame};

const ROWS: u64 = 8;
const SOURCE: u64 = 100;

fn node(value: u64) -> StableNodeId {
    StableNodeId::new(value).unwrap()
}

fn document(value: u64) -> DocumentId {
    DocumentId::new(value).unwrap()
}

fn row_id(index: u64) -> StableNodeId {
    node(3 + index * 2)
}

fn child_id(index: u64) -> StableNodeId {
    node(4 + index * 2)
}

fn label(label: &str) -> AccessibilityState {
    AccessibilityState {
        label: Some(Arc::from(label)),
        ..AccessibilityState::default()
    }
}

fn initial_placements() -> Vec<LayoutPlacement> {
    let parent = LayoutFrame::Parent;
    let mut placements = vec![
        LayoutPlacement {
            id: node(1),
            layout: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 300.0,
                height: 800.0,
            },
            frame: LayoutFrame::Page,
            origin_only: false,
        },
        LayoutPlacement {
            id: node(2),
            layout: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 300.0,
                height: 500.0,
            },
            frame: parent,
            origin_only: false,
        },
        LayoutPlacement {
            id: node(SOURCE),
            layout: LayoutBox {
                x: 0.0,
                y: 300.0,
                width: 100.0,
                height: 20.0,
            },
            frame: parent,
            origin_only: false,
        },
    ];
    for index in 0..ROWS {
        placements.push(LayoutPlacement {
            id: row_id(index),
            layout: LayoutBox {
                x: 0.0,
                y: index as f32 * 20.0,
                width: 300.0,
                height: 20.0,
            },
            frame: parent,
            origin_only: false,
        });
        placements.push(LayoutPlacement {
            id: child_id(index),
            layout: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 80.0,
                height: 10.0,
            },
            frame: parent,
            origin_only: false,
        });
    }
    placements
}

fn world_with_rows(label_source: bool) -> (UiWorld, DocumentId) {
    let document = document(1);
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
    queue.create(
        node(SOURCE),
        document,
        NodeKind::Element { tag: "span".into() },
    );
    queue.insert(node(2), node(SOURCE), None);
    if label_source {
        queue.set_accessibility(node(SOURCE), label("before"));
    }
    for index in 0..ROWS {
        queue.create(
            row_id(index),
            document,
            NodeKind::Element { tag: "row".into() },
        );
        queue.create(
            child_id(index),
            document,
            NodeKind::Element { tag: "cell".into() },
        );
        queue.insert(node(2), row_id(index), None);
        queue.insert(row_id(index), child_id(index), None);
    }
    if label_source {
        queue.set_labelled_by(row_id(1), Some(node(SOURCE)));
    }
    world.commit(queue).unwrap();
    world
        .commit_with_mount_lifecycle(MutationQueue::new(), &initial_placements())
        .unwrap();
    let work = world.take_system_work();
    let _ = world.project_accessibility_delta(&work);
    (world, document)
}

fn move_rows_origin_only(world: &mut UiWorld, rows: &[usize], delta_y: f32) {
    let placements = rows
        .iter()
        .map(|&index| LayoutPlacement {
            id: row_id(index as u64),
            layout: LayoutBox {
                x: 0.0,
                y: index as f32 * 20.0 + delta_y,
                width: 300.0,
                height: 20.0,
            },
            frame: LayoutFrame::Parent,
            origin_only: true,
        })
        .collect::<Vec<_>>();
    world
        .commit_with_mount_lifecycle(MutationQueue::new(), &placements)
        .unwrap();
}

fn tree(
    world: &UiWorld,
    document: DocumentId,
) -> std::collections::BTreeMap<StableNodeId, AccessibilityNode> {
    world
        .project_accessibility(document)
        .into_iter()
        .map(|entry| (entry.id, entry))
        .collect()
}

fn apply_delta(
    mut held: std::collections::BTreeMap<StableNodeId, AccessibilityNode>,
    delta: AccessibilityDelta,
) -> std::collections::BTreeMap<StableNodeId, AccessibilityNode> {
    for id in delta.removed {
        held.remove(&id);
    }
    for entry in delta.updated {
        held.insert(entry.id, entry);
    }
    held
}

#[test]
fn move_only_accessibility_reuses_cached_semantics_and_updates_bounds() {
    let (mut world, _) = world_with_rows(false);
    let cached = world
        .invalidation
        .accessibility_cache
        .borrow()
        .get(&row_id(1))
        .cloned()
        .expect("a parent node on the ordinary translation path is cached");
    let sentinel: Arc<str> = Arc::from("cache-hit-sentinel");
    world
        .invalidation
        .accessibility_cache
        .borrow_mut()
        .get_mut(&row_id(1))
        .unwrap()
        .label = Some(Arc::clone(&sentinel));

    move_rows_origin_only(&mut world, &[1], 2.0);
    let work = world.take_system_work();
    assert!(
        work.hit_origin_only.contains(&row_id(1)),
        "a same-size origin-only placement carries the move evidence"
    );
    let delta = world.project_accessibility_delta(&work);
    let moved = delta
        .updated
        .iter()
        .find(|entry| entry.id == row_id(1))
        .expect("the moved row is projected");
    assert_eq!(moved.label.as_deref(), Some(sentinel.as_ref()));
    assert_eq!(moved.bounds.y, cached.bounds.y + 2.0);
    assert_eq!(moved.bounds.width.to_bits(), cached.bounds.width.to_bits());
    assert_eq!(
        moved.bounds.height.to_bits(),
        cached.bounds.height.to_bits()
    );
}

#[test]
fn incremental_move_delta_matches_a_cold_accessibility_tree() {
    let (mut world, document) = world_with_rows(false);
    let before = tree(&world, document);
    assert!(
        world
            .invalidation
            .accessibility_cache
            .borrow()
            .contains_key(&row_id(1))
    );

    move_rows_origin_only(&mut world, &[1, 2, 3], 2.0);
    let work = world.take_system_work();
    for index in 1..=3 {
        assert!(work.hit_origin_only.contains(&row_id(index)));
    }
    let delta = world.project_accessibility_delta(&work);
    assert_eq!(apply_delta(before, delta), tree(&world, document));
}

#[test]
fn a_label_source_change_is_not_hidden_by_a_same_pass_move() {
    let (mut world, document) = world_with_rows(true);
    assert!(
        !world
            .invalidation
            .accessibility_cache
            .borrow()
            .contains_key(&row_id(1)),
        "a labelled_by target has semantics from another node and is not cached"
    );
    let before = tree(&world, document);
    assert_eq!(before[&row_id(1)].label.as_deref(), Some("before"));

    let mut queue = MutationQueue::new();
    queue.set_accessibility(node(SOURCE), label("after"));
    let placement = LayoutPlacement {
        id: row_id(1),
        layout: LayoutBox {
            x: 0.0,
            y: 22.0,
            width: 300.0,
            height: 20.0,
        },
        frame: LayoutFrame::Parent,
        origin_only: true,
    };
    // A frame may contain semantic writes and the layout pass they trigger
    // before the world drains its dirty set once.
    world.commit(queue).unwrap();
    world
        .commit_with_mount_lifecycle(MutationQueue::new(), &[placement])
        .unwrap();
    let work = world.take_system_work();
    assert!(work.hit_origin_only.contains(&row_id(1)));
    assert!(work.accessibility.contains(&node(SOURCE)));

    let delta = world.project_accessibility_delta(&work);
    let after = apply_delta(before, delta);
    assert_eq!(after[&row_id(1)].label.as_deref(), Some("after"));
    assert_eq!(after, tree(&world, document));
}

#[test]
fn an_own_semantic_edit_survives_a_later_origin_only_move() {
    let (mut world, document) = world_with_rows(false);
    let before = tree(&world, document);
    assert!(
        world
            .invalidation
            .accessibility_cache
            .borrow()
            .contains_key(&row_id(1))
    );

    let mut queue = MutationQueue::new();
    queue.set_accessibility(row_id(1), label("semantic"));
    world.commit(queue).unwrap();
    // The frame's layout pass comes after the semantic mutation but before
    // the world drains either. Its dirty bits have the same shape as a pure
    // move, so the cache entry must already have been revoked by the write.
    move_rows_origin_only(&mut world, &[1], 2.0);
    assert!(
        !world
            .invalidation
            .accessibility_cache
            .borrow()
            .contains_key(&row_id(1))
    );

    let work = world.take_system_work();
    assert!(
        !work.hit_origin_only.contains(&row_id(1)),
        "a semantic write blocks the later layout pass from claiming move-only evidence"
    );
    let delta = world.project_accessibility_delta(&work);
    let after = apply_delta(before, delta);
    assert_eq!(after[&row_id(1)].label.as_deref(), Some("semantic"));
    assert_eq!(after, tree(&world, document));
}

#[test]
fn a_child_semantic_change_evicts_its_cached_parent() {
    let (mut world, document) = world_with_rows(false);
    let before = tree(&world, document);
    assert!(
        world
            .invalidation
            .accessibility_cache
            .borrow()
            .contains_key(&row_id(1))
    );
    let mut hidden = world.accessibility(child_id(1)).unwrap().into_owned();
    hidden.hidden = true;
    let mut queue = MutationQueue::new();
    queue.set_accessibility(child_id(1), hidden);
    world.commit(queue).unwrap();
    assert!(
        !world
            .invalidation
            .accessibility_cache
            .borrow()
            .contains_key(&row_id(1)),
        "a parent's projected child list depends on child semantics"
    );

    move_rows_origin_only(&mut world, &[1], 2.0);
    let work = world.take_system_work();
    let delta = world.project_accessibility_delta(&work);
    let after = apply_delta(before, delta);
    assert!(after[&row_id(1)].children.is_empty());
    assert_eq!(after, tree(&world, document));
}

#[test]
fn a_resize_before_an_origin_only_move_still_blocks_reuse() {
    let (mut world, document) = world_with_rows(false);
    let before = tree(&world, document);
    world
        .commit_with_mount_lifecycle(
            MutationQueue::new(),
            &[LayoutPlacement {
                id: row_id(1),
                layout: LayoutBox {
                    x: 0.0,
                    y: 20.0,
                    width: 300.0,
                    height: 30.0,
                },
                frame: LayoutFrame::Parent,
                origin_only: false,
            }],
        )
        .unwrap();
    assert!(world.invalidation.origin_only_blocked.contains(&row_id(1)));
    assert!(
        !world
            .invalidation
            .accessibility_cache
            .borrow()
            .contains_key(&row_id(1))
    );
    move_rows_origin_only(&mut world, &[1], 2.0);
    let work = world.take_system_work();
    assert!(!work.hit_origin_only.contains(&row_id(1)));
    let delta = world.project_accessibility_delta(&work);
    assert_eq!(apply_delta(before, delta), tree(&world, document));
}

#[test]
fn scroll_metrics_revoke_the_cache_before_a_move_can_claim_it() {
    let (mut world, _) = world_with_rows(false);
    assert!(
        world
            .invalidation
            .accessibility_cache
            .borrow()
            .contains_key(&row_id(1))
    );
    let mut queue = MutationQueue::new();
    queue.set_scroll_metrics(
        row_id(1),
        Some(crate::ScrollMetrics {
            content_width: 300.0,
            content_height: 100.0,
            viewport_width: 300.0,
            viewport_height: 20.0,
            origin_x: 0.0,
            origin_y: 0.0,
        }),
    );
    world.commit(queue).unwrap();
    assert!(
        !world
            .invalidation
            .accessibility_cache
            .borrow()
            .contains_key(&row_id(1))
    );
}

#[test]
fn semantic_edit_evicts_the_cache_and_survives_work_restore() {
    let (mut world, document) = world_with_rows(false);
    assert!(
        world
            .invalidation
            .accessibility_cache
            .borrow()
            .contains_key(&row_id(1))
    );
    let before = tree(&world, document);

    let mut queue = MutationQueue::new();
    queue.set_accessibility(row_id(1), label("renamed"));
    world.commit(queue).unwrap();
    let work = world.take_system_work();
    assert!(
        !world
            .invalidation
            .accessibility_cache
            .borrow()
            .contains_key(&row_id(1)),
        "a semantic edit cannot reuse the previous accessory entry"
    );

    world.restore_system_work(work);
    let restored = world.take_system_work();
    let delta = world.project_accessibility_delta(&restored);
    let after = apply_delta(before, delta);
    assert_eq!(after[&row_id(1)].label.as_deref(), Some("renamed"));
    assert_eq!(after, tree(&world, document));
}

#[test]
fn restored_non_move_work_blocks_a_later_origin_only_move() {
    let (mut world, _) = world_with_rows(false);
    world
        .commit_with_mount_lifecycle(
            MutationQueue::new(),
            &[LayoutPlacement {
                id: row_id(1),
                layout: LayoutBox {
                    x: 0.0,
                    y: 20.0,
                    width: 300.0,
                    height: 30.0,
                },
                frame: LayoutFrame::Parent,
                origin_only: false,
            }],
        )
        .unwrap();
    let failed = world.take_system_work();
    assert!(failed.hit_origin_only.is_empty());
    world.restore_system_work(failed);

    move_rows_origin_only(&mut world, &[1], 2.0);
    let work = world.take_system_work();
    assert!(
        !work.hit_origin_only.contains(&row_id(1)),
        "restored non-origin work remains a monotonic block"
    );
}

#[test]
fn a_later_resize_revokes_move_only_cache_evidence_before_drain() {
    let (mut world, document) = world_with_rows(false);
    let before = tree(&world, document);
    assert!(
        world
            .invalidation
            .accessibility_cache
            .borrow()
            .contains_key(&row_id(1))
    );

    move_rows_origin_only(&mut world, &[1], 2.0);
    assert!(world.invalidation.origin_only_hit.contains(&row_id(1)));
    world
        .commit_with_mount_lifecycle(
            MutationQueue::new(),
            &[LayoutPlacement {
                id: row_id(1),
                layout: LayoutBox {
                    x: 0.0,
                    y: 22.0,
                    width: 300.0,
                    height: 30.0,
                },
                frame: LayoutFrame::Parent,
                origin_only: false,
            }],
        )
        .unwrap();
    let work = world.take_system_work();
    assert!(
        !work.hit_origin_only.contains(&row_id(1)),
        "the non-origin resize supersedes the move-only evidence"
    );
    assert!(
        !world
            .invalidation
            .accessibility_cache
            .borrow()
            .contains_key(&row_id(1)),
        "the cache entry is evicted when its move proof is revoked"
    );

    let delta = world.project_accessibility_delta(&work);
    assert_eq!(apply_delta(before, delta), tree(&world, document));
}

#[test]
fn a_non_parent_frame_is_never_cached_or_reused() {
    let (mut world, _) = world_with_rows(false);
    let sentinel: Arc<str> = Arc::from("must-not-reuse");
    {
        let mut cache = world.invalidation.accessibility_cache.borrow_mut();
        let entry = cache.get_mut(&row_id(1)).unwrap();
        entry.label = Some(sentinel);
    }
    let placement = LayoutPlacement {
        id: row_id(1),
        layout: LayoutBox {
            x: 0.0,
            y: 22.0,
            width: 300.0,
            height: 20.0,
        },
        // Re-framing is not an origin-only move of the same parent frame.
        frame: LayoutFrame::Page,
        origin_only: true,
    };
    world
        .commit_with_mount_lifecycle(MutationQueue::new(), &[placement])
        .unwrap();
    let work = world.take_system_work();
    let delta = world.project_accessibility_delta(&work);
    let refreshed = delta
        .updated
        .iter()
        .find(|entry| entry.id == row_id(1))
        .expect("the re-framed row is projected");
    assert_ne!(refreshed.label.as_deref(), Some("must-not-reuse"));
    assert!(
        !world
            .invalidation
            .accessibility_cache
            .borrow()
            .contains_key(&row_id(1))
    );
}
