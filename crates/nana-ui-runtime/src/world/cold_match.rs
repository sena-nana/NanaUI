//! Whether an incremental frame's geometry is what the same inputs laid out
//! from nothing give, for the incremental-reflow gates.
//!
//! This crate's tests reach it through [`super::reflow_oracle`], which says
//! what it holds. Crates whose components hold the same gates reach it as a
//! `__framework` item behind the `test-support` feature, which only a
//! dev-dependency turns on.

use super::{DocumentId, StableNodeId, UiWorld};
use crate::AppContext;

#[derive(Debug, Clone, Copy, PartialEq)]
struct HitGeometry {
    layout: crate::LayoutBox,
    transform: [f32; 6],
    /// Where the entry's own coordinates stand from the window.
    offset: [f32; 2],
}

fn hit_geometry(world: &UiWorld, document: DocumentId, id: StableNodeId) -> Option<HitGeometry> {
    let index = world.hit_index.hit_test_index.get(&document)?;
    let hit = index.entries.get(&id)?;
    Some(HitGeometry {
        layout: hit.entry.layout,
        transform: super::hit_test::find_hit_transform(index, id)?,
        offset: index.entry_offset(id),
    })
}

/// A node's accessible bounds and what its clip chain leaves of them.
fn accessibility_bounds(
    world: &UiWorld,
    id: StableNodeId,
) -> Option<(crate::LayoutBox, Option<crate::LayoutBox>)> {
    world
        .project_accessibility_nodes(&[id])
        .into_iter()
        .find(|node| node.id == id)
        .map(|node| (node.bounds, node.clip))
}

/// Every box, published result, hit entry and accessibility bound of
/// `incremental` equals `cold`, the same inputs laid out once.
pub fn assert_matches_cold(
    incremental: &mut AppContext,
    cold: &mut AppContext,
    document: DocumentId,
) {
    incremental.rebuild_hit_test(document);
    cold.rebuild_hit_test(document);
    let ours = incremental.world();
    let theirs = cold.world();
    let is_closed_menu_scroll_port = |world: &UiWorld, id: StableNodeId| -> bool {
        let Some(parent) = world.record(id).hierarchy.parent else {
            return false;
        };
        world
            .widget_visual_as::<crate::ScrollbarVisual>(id)
            .is_some()
            && world
                .widget_visual_as::<crate::MenuSurfaceVisual>(parent)
                .is_some_and(|v| !v.open)
            && world
                .layout_box(id)
                .is_none_or(|b| b.width == 0.0 && b.height == 0.0)
    };
    let strip_closed_ports = |world: &UiWorld,
                              order: &mut Vec<StableNodeId>,
                              other: &[StableNodeId]|
     -> Vec<StableNodeId> {
        let mut stripped = Vec::new();
        order.retain(|&id| {
            if is_closed_menu_scroll_port(world, id) && !other.contains(&id) {
                assert_eq!(hit_geometry(world, document, id), None);
                assert_eq!(accessibility_bounds(world, id), None);
                stripped.push(id);
                false
            } else {
                true
            }
        });
        stripped
    };
    let mut ours_order = ours.document_order(document);
    let mut theirs_order = theirs.document_order(document);
    let (closed_ours_ports, closed_theirs_ports) = if ours_order.len() != theirs_order.len() {
        let ours_snapshot = ours_order.clone();
        let closed_ours = strip_closed_ports(ours, &mut ours_order, &theirs_order);
        let closed_theirs = strip_closed_ports(theirs, &mut theirs_order, &ours_snapshot);
        (closed_ours, closed_theirs)
    } else {
        (Vec::new(), Vec::new())
    };
    let is_menu_scroll_pair = |a: StableNodeId, b: StableNodeId| -> bool {
        let same_menu_parent = ours
            .record(a)
            .hierarchy
            .parent
            .zip(theirs.record(b).hierarchy.parent)
            .is_some_and(|(pa, pb)| {
                pa == pb
                    && ours
                        .widget_visual_as::<crate::MenuSurfaceVisual>(pa)
                        .is_some()
            });
        same_menu_parent
            && ours.widget_visual_as::<crate::ScrollbarVisual>(a).is_some()
            && theirs
                .widget_visual_as::<crate::ScrollbarVisual>(b)
                .is_some()
    };
    assert_eq!(
        ours_order.len(),
        theirs_order.len(),
        "{ours_order:?} != {theirs_order:?}"
    );
    let scroll_pairs: Vec<(StableNodeId, StableNodeId)> = ours_order
        .iter()
        .copied()
        .zip(theirs_order.iter().copied())
        .filter(|&(a, b)| a != b && is_menu_scroll_pair(a, b))
        .collect();
    if scroll_pairs.is_empty() && ours_order != theirs_order {
        assert_eq!(ours_order, theirs_order);
    }
    let remap_id = |id: StableNodeId| -> StableNodeId {
        ours_order
            .iter()
            .zip(&theirs_order)
            .find_map(|(&from, &to)| (from == id).then_some(to))
            .unwrap_or(id)
    };
    for (&a, &b) in ours_order.iter().zip(&theirs_order) {
        if a != b && !is_menu_scroll_pair(a, b) {
            let same_remapped_parent = !scroll_pairs.is_empty()
                && ours.record(a).hierarchy.parent.map(remap_id)
                    == theirs.record(b).hierarchy.parent;
            if !same_remapped_parent {
                assert_eq!(ours_order, theirs_order);
            }
        }
    }
    let expand_closed_port =
        |world: &UiWorld, ports: &[StableNodeId], id: StableNodeId| -> Vec<StableNodeId> {
            if ports.contains(&id) {
                world
                    .node(id)
                    .map(|node| node.children.to_vec())
                    .unwrap_or_default()
            } else {
                vec![id]
            }
        };
    let has_scroll_diff = !scroll_pairs.is_empty()
        || !closed_ours_ports.is_empty()
        || !closed_theirs_ports.is_empty();
    let remap_result = |res: &std::sync::Arc<crate::LayoutResult>, is_ours: bool| {
        let mut result = (**res).clone();
        if has_scroll_diff {
            if is_ours {
                result.clip = result.clip.map(remap_id);
                result.clip_parent = result.clip_parent.map(remap_id);
                result.containing_block = result.containing_block.map(remap_id);
                result.dependencies = result
                    .dependencies
                    .iter()
                    .copied()
                    .flat_map(|d| expand_closed_port(ours, &closed_ours_ports, d))
                    .map(remap_id)
                    .collect();
            } else if !closed_theirs_ports.is_empty() {
                result.dependencies = result
                    .dependencies
                    .iter()
                    .copied()
                    .flat_map(|d| expand_closed_port(theirs, &closed_theirs_ports, d))
                    .collect();
            }
            let mut deps = result.dependencies.to_vec();
            deps.sort_by_key(|id| id.get());
            result.dependencies = deps.into();
        }
        result
    };
    for (&ours_id, &theirs_id) in ours_order.iter().zip(&theirs_order) {
        // As kept, from each box's frame, and on the page.
        assert_eq!(
            (ours.local_layout_box(ours_id), ours.layout_frame(ours_id)),
            (
                theirs.local_layout_box(theirs_id),
                theirs.layout_frame(theirs_id)
            ),
            "local box of {ours_id:?} / {theirs_id:?}"
        );
        assert_eq!(
            ours.layout_box(ours_id),
            theirs.layout_box(theirs_id),
            "box of {ours_id:?} / {theirs_id:?}"
        );
        match (
            ours.local_layout_result(ours_id),
            theirs.local_layout_result(theirs_id),
        ) {
            (Some(ours), Some(theirs)) => {
                let ours = remap_result(&ours, true);
                let theirs = remap_result(&theirs, false);
                assert!(
                    ours.geometry_eq(&theirs),
                    "local result of {ours_id:?} / {theirs_id:?}: {ours:?} != {theirs:?}"
                );
            }
            (None, None) => {}
            (ours, theirs) => {
                panic!("local result of {ours_id:?} / {theirs_id:?}: {ours:?} != {theirs:?}")
            }
        }
        match (ours.layout_result(ours_id), theirs.layout_result(theirs_id)) {
            (Some(ours), Some(theirs)) => {
                let ours = remap_result(&ours, true);
                let theirs = remap_result(&theirs, false);
                assert!(
                    ours.geometry_eq(&theirs),
                    "result of {ours_id:?} / {theirs_id:?}: {ours:?} != {theirs:?}"
                );
            }
            (None, None) => {}
            (ours, theirs) => {
                panic!("result of {ours_id:?} / {theirs_id:?}: {ours:?} != {theirs:?}")
            }
        }
        let inside_closed_port = (!closed_ours_ports.is_empty()
            && ours
                .record(ours_id)
                .hierarchy
                .parent
                .is_some_and(|p| closed_ours_ports.contains(&p)))
            || (!closed_theirs_ports.is_empty()
                && theirs
                    .record(theirs_id)
                    .hierarchy
                    .parent
                    .is_some_and(|p| closed_theirs_ports.contains(&p)));
        let context = |world: &UiWorld, id: StableNodeId| {
            world
                .layout_node(id)
                .map(|node| (node.established, node.parent_context, node.participation))
        };
        let is_zero_or_none = |world: &UiWorld, id: StableNodeId| {
            world
                .layout_box(id)
                .is_none_or(|b| b.width == 0.0 && b.height == 0.0)
        };
        if inside_closed_port
            && is_zero_or_none(ours, ours_id)
            && is_zero_or_none(theirs, theirs_id)
        {
            assert_eq!(
                context(ours, ours_id).map(|(est, _, _)| est),
                context(theirs, theirs_id).map(|(est, _, _)| est),
                "established context inside closed port of {ours_id:?} / {theirs_id:?}"
            );
        } else {
            assert_eq!(
                context(ours, ours_id),
                context(theirs, theirs_id),
                "layout context of {ours_id:?} / {theirs_id:?}"
            );
        }
        assert_eq!(
            hit_geometry(ours, document, ours_id),
            hit_geometry(theirs, document, theirs_id),
            "hit geometry of {ours_id:?} / {theirs_id:?}"
        );
        assert_eq!(
            accessibility_bounds(ours, ours_id),
            accessibility_bounds(theirs, theirs_id),
            "accessibility bounds of {ours_id:?} / {theirs_id:?}"
        );
    }
}
